use super::*;
use index::cache;
use watch::Watch;

// New requests supersede old ones, but a cancelled native read or sort can
// still be unwinding. Only one large index builder may run at once.
static BUILD: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub fn busy() -> bool {
    BUILD.try_lock().is_err()
}

impl Tree {
    pub fn rescan(&mut self, cx: &mut Context<Self>) {
        if self.deleting.is_some()
            || self.confirmation.is_some()
            || self.restarting
            || self.refreshing
            || self.scanning
        {
            return;
        }
        if self.error.is_some() {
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
        self.journal_used = false;
        self.progress
            .directory_only
            .store(self.directory_only, Relaxed);
        self.progress.mft.store(
            self.elevated && scan::is_drive(&root) && !self.directory_only,
            Relaxed,
        );
        let token = self.progress.clone();
        let local = !self.elevated && scan::fixed(&root);
        let watch = local && self.live;
        let cache_path =
            cache::location(&root).filter(|_| local && self.cache_enabled && self.scanning);
        let mut hint = self.index.capacity_hint();
        self.tick(cx);
        if self.scanning {
            self.show_progressive_results(cx);
        }
        cx.spawn(async move |this, cx| {
            let mut saved = None;
            if let Some(path) = cache_path {
                let dir = root.clone();
                let p = token.clone();
                let preview = cx
                    .background_executor()
                    .spawn(async move {
                        let _work = BUILD.lock().ok()?;
                        if p.cancel.load(Relaxed) {
                            return None;
                        }
                        cache::load(&dir, &path, &p.cancel)
                            .map_err(|error| {
                                if error.is::<cache::MemoryLimit>() {
                                    p.limited.store(true, Relaxed);
                                }
                            })
                            .ok()
                    })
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
                        if this.index.cursor.is_some() {
                            saved = Some(this.index.clone())
                        }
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
                    let Ok(_work) = BUILD.lock() else {
                        return (None, Err(anyhow::anyhow!("Index worker stopped")));
                    };
                    if p.cancel.load(Relaxed) {
                        return (None, Err(anyhow::anyhow!("Cancelled")));
                    }
                    if p.limited.load(Relaxed) {
                        return (None, Err(anyhow::anyhow!(scan::LIMIT)));
                    }
                    let watcher = if watch {
                        Watch::new(root.clone()).ok()
                    } else {
                        None
                    };
                    let result = if let Some(index) = saved {
                        p.journal.store(true, Relaxed);
                        journal::replay(&index, &p).map(|(index, cursor)| (index, Some(cursor)))
                    } else {
                        scan::scan_with_hint(root, &p, hint).map(|index| (Some(index), None))
                    };
                    (watcher, result)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if !Arc::ptr_eq(&token, &this.progress) {
                    return;
                }
                this.refreshing = false;
                this.elapsed = this.started.elapsed();
                match result {
                    Ok((index, cursor)) => {
                        this.journal_used = token.journal.load(Relaxed);
                        if let Some(index) = index {
                            this.install_index(index, cx);
                            if local && this.cache_enabled {
                                this.save_index(cx);
                            }
                        } else {
                            this.cached = false;
                            // With no changed entries, keep the current UI and
                            // ranking. Never clone a large tree just to checkpoint.
                            if let Some(index) = Arc::get_mut(&mut this.index)
                                && index.cursor != cursor
                            {
                                index.cursor = cursor;
                                if local && this.cache_enabled {
                                    this.save_index(cx);
                                }
                            }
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
                        this.notice = Some(format!("Read only. {e}. Press F5 for a full scan."))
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

    // Cached results already cover the entire location. Only publish partial
    // trees while an initial directory walk has no saved result to show.
    fn show_progressive_results(&self, cx: &mut Context<Self>) {
        let token = self.progress.clone();
        cx.spawn(async move |this, cx| {
            let mut delay = Duration::from_secs(2);
            let mut shown = 0;
            loop {
                cx.background_executor().timer(delay).await;
                let current = |tree: &Tree| {
                    Arc::ptr_eq(&tree.progress, &token)
                        && (tree.scanning || (tree.partial && tree.refreshing))
                        && !token.cancel.load(Relaxed)
                };
                let Ok(Some(active)) =
                    this.update(cx, |tree, _| current(tree).then_some(tree.active))
                else {
                    break;
                };
                let count = token.done.load(Relaxed);
                if !active || count <= shown || token.total.load(Relaxed) != 0 {
                    continue;
                }
                let p = token.clone();
                let snapshot = cx
                    .background_executor()
                    .spawn(async move { p.preview() })
                    .await;
                if let Some(index) = snapshot {
                    let _ = this.update(cx, |tree, cx| {
                        if current(tree) {
                            tree.install_index(index, cx);
                            tree.partial = true;
                            tree.cached = true;
                            tree.refreshing = true;
                            cx.notify();
                        }
                    });
                    shown = count;
                    delay = Duration::from_secs(12);
                }
            }
        })
        .detach();
    }

    pub fn cancel_scan(&mut self, cx: &mut Context<Self>) {
        self.progress.cancel.store(true, Relaxed);
        self.session.store(true, Relaxed);
        self.progress = Arc::default();
        self.elapsed = self.started.elapsed();
        self.refreshing = false;
        self.scanning = false;
        if !self.cached {
            self.error = Some("Scan cancelled".into());
        }
        cx.notify();
    }

    pub(crate) fn save_index(&mut self, cx: &mut Context<Self>) {
        if self.cached || self.elevated || !self.cache_enabled {
            return;
        }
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
        self.partial = false;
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
            let mut recover = false;
            let mut deferred = None;
            let mut last_update: Option<Instant> = None;
            let mut checkpoint = Instant::now();
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                if session.load(Relaxed) {
                    return;
                }
                let Ok(state) = this.update(cx, |this, cx| {
                    if this.restarting || this.deleting.is_some() || this.confirmation.is_some() {
                        return None;
                    }
                    // Leave notifications queued. Restoring the window can
                    // shorten an already-running background cooldown.
                    if this.index.node(0).files > 250_000
                        && last_update.is_some_and(|at| {
                            at.elapsed() < Duration::from_secs(if this.active { 3 } else { 15 })
                        })
                    {
                        return None;
                    }
                    let batch = deferred.take().unwrap_or_else(|| watcher.take());
                    if batch.stopped {
                        this.watching = false;
                        this.cached = true;
                        this.notice = Some("Live updates stopped. Press F5 to reconnect.".into());
                        cx.notify();
                        session.store(true, Relaxed);
                        return None;
                    }
                    if !recover && !batch.overflow && batch.paths.is_empty() {
                        return None;
                    }
                    Some((this.index.clone(), batch, this.progress.clone()))
                }) else {
                    return;
                };
                let Some((index, changes, progress)) = state else {
                    continue;
                };
                let replay = recover
                    || changes.overflow
                    || (index.cursor.is_some() && checkpoint.elapsed() >= Duration::from_secs(600));
                let started = Instant::now();
                let token = progress.clone();
                let (result, changes) = cx
                    .background_executor()
                    .spawn(async move {
                        let Ok(_work) = BUILD.lock() else {
                            return (Err(anyhow::anyhow!("Index worker stopped")), changes);
                        };
                        if progress.cancel.load(Relaxed) {
                            return (Err(anyhow::anyhow!("Cancelled")), changes);
                        }
                        let result = if replay {
                            // A burst must never start a loop of full-drive scans.
                            journal::replay(&index, &progress)
                                .map(|(index, cursor)| (index, Some(cursor)))
                        } else {
                            index
                                .refresh(&changes.paths, &changes.replaced, &progress)
                                .map(|index| (index, None))
                        };
                        (result, changes)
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
                        // Don't replace the index behind a deletion dialog.
                        // Retry the same paths against the next stable index.
                        deferred = Some(changes);
                        return replay;
                    }
                    match result {
                        Ok((updated, cursor)) => {
                            let changed = updated.is_some();
                            if let Some(index) = updated {
                                this.install_index(index, cx);
                                cx.notify();
                            } else if let Some(pos) = cursor
                                && let Some(index) = Arc::get_mut(&mut this.index)
                            {
                                index.cursor = Some(pos);
                            }
                            if (changed || replay)
                                && checkpoint.elapsed() >= Duration::from_secs(600)
                            {
                                if this.cache_enabled {
                                    this.save_index(cx);
                                }
                                checkpoint = Instant::now();
                            }
                        }
                        Err(e)
                            if e.is::<cache::MemoryLimit>()
                                || e.downcast_ref::<std::io::Error>().is_some_and(|io| {
                                    io.kind() == std::io::ErrorKind::OutOfMemory
                                }) =>
                        {
                            this.watching = false;
                            this.cached = true;
                            this.notice = Some(scan::LIMIT.into());
                            session.store(true, Relaxed);
                            cx.notify();
                        }
                        Err(_) if !replay => return true,
                        Err(_) => {
                            this.watching = false;
                            this.cached = true;
                            this.notice =
                                Some("Live updates paused. Press F5 for a full scan.".into());
                            session.store(true, Relaxed);
                            cx.notify();
                        }
                    }
                    false
                }) else {
                    return;
                };
                recover = again;
                last_update = Some(Instant::now());
                // Bound background CPU on drives with sustained write bursts.
                let cooldown = started
                    .elapsed()
                    .saturating_mul(2)
                    .min(Duration::from_secs(15));
                if cooldown > Duration::from_secs(1) {
                    cx.background_executor().timer(cooldown).await;
                }
            }
        })
        .detach();
    }
}
