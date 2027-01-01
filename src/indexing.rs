use super::*;
use index::cache;
use watch::Watch;

impl Tree {
    pub fn rescan(&mut self, cx: &mut Context<Self>) {
        if self.deleting.is_some() || self.restarting {
            return;
        }
        if self.scanning || self.error.is_some() {
            self.start(self.root.clone(), cx);
            return;
        }
        // F5 keeps the current view searchable instead of loading an older
        // disk snapshot or discarding expanded rows and selection.
        self.progress.cancel.store(true, Relaxed);
        self.progress = Arc::default();
        self.started = Instant::now();
        self.launch_scan(self.root.clone(), cx);
    }

    pub fn launch_scan(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        self.session.store(true, Relaxed);
        self.session = Arc::default();
        let session = self.session.clone();
        self.cached = !self.scanning;
        self.refreshing = !self.scanning;
        self.watching = false;
        let token = self.progress.clone();
        let local = !self.elevated && scan::fixed(&root);
        let watch = local && self.live;
        let cache_path =
            cache::location(&root).filter(|_| local && self.cache_enabled && self.scanning);
        let mut hint = self.index.capacity_hint();
        if self.scanning {
            self.tick(cx);
        }
        cx.spawn(async move |this, cx| {
            if let Some(path) = cache_path {
                let dir = root.clone();
                let p = token.clone();
                let preview = cx
                    .background_executor()
                    .spawn(async move { cache::load(&dir, &path, &p.cancel).ok() })
                    .await;
                if let Some(index) = preview {
                    hint = index.capacity_hint();
                    let _ = this.update(cx, |this, cx| {
                        if !Arc::ptr_eq(&token, &this.progress) || !this.cache_enabled {
                            return;
                        }
                        this.cached = true;
                        this.refreshing = true;
                        this.scanning = false;
                        this.elapsed = this.started.elapsed();
                        this.index = Arc::new(index);
                        this.search(cx);
                        cx.notify();
                    });
                }
            }
            if session.load(Relaxed) || token.cancel.load(Relaxed) {
                return;
            }
            let p = token.clone();
            let (watcher, result) = cx
                .background_executor()
                .spawn(async move {
                    let watcher = if watch {
                        Watch::new(root.clone()).ok()
                    } else {
                        None
                    };
                    (watcher, scan::scan_with_hint(root, &p, hint))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if !Arc::ptr_eq(&token, &this.progress) {
                    return;
                }
                this.refreshing = false;
                this.elapsed = this.started.elapsed();
                match result {
                    Ok(index) => {
                        this.install_index(index, cx);
                        if local && this.cache_enabled {
                            this.save_index(cx);
                        }
                        if let Some(watcher) = watcher.filter(|_| this.live) {
                            this.watching = true;
                            this.follow(watcher, session, cx);
                        } else if watch && this.live {
                            this.notice =
                                Some("Live updates unavailable. Press F5 to rescan.".into());
                        }
                    }
                    Err(e) if this.cached => {
                        this.notice = Some(format!("Cached index only. Refresh failed. {e}"))
                    }
                    Err(e) => this.error = Some(format!("{e:#}")),
                }
                this.scanning = false;
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn save_index(&mut self, cx: &mut Context<Self>) {
        let Some(path) = cache::location(&self.root) else {
            return;
        };
        self.cache_write.store(true, Relaxed);
        self.cache_write = Arc::default();
        let cancel = self.cache_write.clone();
        let index = self.index.clone();
        cx.spawn(async move |this, cx| {
            let flag = cancel.clone();
            let result = cx
                .background_executor()
                .spawn(async move { cache::save(&index, &path, &flag) })
                .await;
            if result.is_err() && !cancel.load(Relaxed) {
                let _ = this.update(cx, |this, cx| {
                    this.notice = Some("Could not save the index. Scanning still works.".into());
                    cx.notify();
                });
            }
        })
        .detach();
    }

    // IDs are local to one snapshot. Restore the user's context by path and
    // cancel outstanding searches before allowing an updated index to be used.
    fn install_index(&mut self, index: Index, cx: &mut Context<Self>) {
        let first = self.scanning;
        self.scanning = false;
        self.cached = false;
        if first {
            self.index = Arc::new(index);
            self.search(cx);
            return;
        }
        let remap = |id| index.find_path(&self.index.path(id));
        let folder = |id| remap(id).filter(|&next| index.node(next).dir);
        let selected = self.chosen().and_then(remap);
        self.open = self.open.iter().copied().filter_map(folder).collect();
        self.map_root = folder(self.map_root).unwrap_or(0);
        self.hovered = None;
        self.map_hover = None;
        self.index = Arc::new(index);
        if self.mapping() {
            self.map_selection = selected;
        } else if self.flat() {
            self.search_preserving(selected, cx);
        } else {
            self.flatten();
            self.selected = selected.and_then(|id| self.rows.iter().position(|&x| x == id));
        }
    }

    fn follow(&self, watcher: Watch, session: Arc<AtomicBool>, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let mut full = false;
            let mut checkpoint = Instant::now();
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                if session.load(Relaxed) {
                    return;
                }
                let Ok(state) = this.update(cx, |this, cx| {
                    if this.deleting.is_some() || this.confirmation.is_some() {
                        return None;
                    }
                    let batch = watcher.take();
                    if batch.stopped {
                        this.watching = false;
                        this.notice = Some("Live updates stopped. Press F5 to reconnect.".into());
                        cx.notify();
                        session.store(true, Relaxed);
                        return None;
                    }
                    if !full && !batch.overflow && batch.paths.is_empty() {
                        return None;
                    }
                    Some((this.index.clone(), batch, this.progress.clone()))
                }) else {
                    return;
                };
                let Some((index, changes, progress)) = state else {
                    continue;
                };
                let big = index.node(0).files > 250_000;
                let rebuild = full || changes.overflow;
                let token = progress.clone();
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        if rebuild {
                            scan::scan(index.root.clone(), &progress).map(Some)
                        } else {
                            index.refresh(&changes.paths, &changes.replaced, &progress)
                        }
                    })
                    .await;
                if session.load(Relaxed) {
                    return;
                }
                let Ok(again) = this.update(cx, |this, cx| {
                    if !Arc::ptr_eq(&this.progress, &token)
                        || this.deleting.is_some()
                        || this.confirmation.is_some()
                    {
                        return true;
                    }
                    match result {
                        Ok(Some(index)) => {
                            this.install_index(index, cx);
                            if this.cache_enabled
                                && checkpoint.elapsed() >= Duration::from_secs(600)
                            {
                                this.save_index(cx);
                                checkpoint = Instant::now();
                            }
                            cx.notify();
                        }
                        Ok(None) => {}
                        Err(_) if !rebuild => return true,
                        Err(_) => {
                            this.watching = false;
                            this.notice = Some("Live refresh failed. Press F5 to retry.".into());
                            session.store(true, Relaxed);
                            cx.notify();
                        }
                    }
                    false
                }) else {
                    return;
                };
                full = again;
                if big {
                    cx.background_executor()
                        .timer(Duration::from_secs(14))
                        .await;
                }
            }
        })
        .detach();
    }
}
