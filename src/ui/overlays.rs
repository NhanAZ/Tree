use super::*;
use gpui_component::{Sizable, switch::Switch};

pub(super) fn scrim(c: &Colors) -> Div {
    line()
        .absolute()
        .inset_0()
        .occlude()
        .justify_center()
        .bg(rgba(c.scrim))
}

pub(super) fn panel(c: &Colors) -> Div {
    stack()
        .occlude()
        .rounded(px(14.))
        .border_1()
        .border_color(rgb(c.border))
        .bg(rgb(c.popup))
        .shadow_lg()
        .p(px(20.))
        .gap(px(15.))
}

fn progress(c: &Colors, done: u64, total: u64) -> Div {
    div()
        .h(px(6.))
        .w_full()
        .relative()
        .rounded_full()
        .overflow_hidden()
        .bg(rgb(c.track))
        .when_else(
            total == 0,
            |s| {
                s.child(
                    div()
                        .absolute()
                        .w(relative(0.28))
                        .h_full()
                        .bg(rgb(c.accent))
                        .rounded_full()
                        .with_animation(
                            "indeterminate",
                            Animation::new(Duration::from_millis(1350)).repeat(),
                            |s, t| s.left(relative(1.28 * t - 0.28)),
                        ),
                )
            },
            |s| {
                s.child(
                    div()
                        .w(relative((done as f32 / total as f32).min(1.)))
                        .h_full()
                        .rounded_full()
                        .bg(rgb(c.accent)),
                )
            },
        )
}

impl Tree {
    pub(super) fn scan_state(&self, cx: &mut Context<Self>) -> Div {
        let c = self.colors;
        let done = self.progress.done.load(Relaxed);
        let total = self.progress.total.load(Relaxed);
        let running = self.scanning;
        let cancelled = self.error.as_deref() == Some("Scan cancelled");
        let glyph = if self.admin_ready {
            "shield-check"
        } else if cancelled {
            "circle-stop"
        } else {
            "triangle-alert"
        };
        stack()
            .flex_1()
            .min_h_0()
            .items_center()
            .justify_center()
            .gap(px(16.))
            .when_else(
                running,
                |s| s.child(self.scan_rings()),
                |s| {
                    s.child(
                        line()
                            .justify_center()
                            .size(px(62.))
                            .rounded(px(18.))
                            .bg(rgb(c.selected))
                            .child(icon(glyph, 30., c.link)),
                    )
                },
            )
            .child(
                stack()
                    .items_center()
                    .gap(px(5.))
                    .max_w(relative(0.85))
                    .child(semibold().text_size(px(22.)).child(if running {
                        if self.progress.sorting.load(Relaxed) {
                            "Sorting results"
                        } else if self.progress.mft.load(Relaxed) && total == 0 {
                            "Opening NTFS metadata"
                        } else if self.progress.mft.load(Relaxed) {
                            "Reading the Master File Table"
                        } else {
                            "Scanning storage"
                        }
                    } else if self.admin_ready {
                        "Administrator session ready"
                    } else if cancelled {
                        "Scan cancelled"
                    } else {
                        "Couldn’t scan this location"
                    }))
                    .child(
                        div()
                            .max_w_full()
                            .truncate()
                            .text_color(rgb(c.muted))
                            .child(self.root.display().to_string()),
                    ),
            )
            .when_else(
                running,
                |s| {
                    s.child(
                        stack()
                            .w(px(360.))
                            .gap(px(11.))
                            .my(px(7.))
                            .child(progress(c, done, total))
                            .child(
                                line()
                                    .justify_between()
                                    .text_size(px(12.))
                                    .text_color(rgb(c.muted))
                                    .child(if total == 0 && self.progress.mft.load(Relaxed) {
                                        "Preparing MFT…".to_string()
                                    } else if total == 0 {
                                        format!("{} items found", count(done))
                                    } else {
                                        format!("{} of {} MFT records", count(done), count(total))
                                    })
                                    .child(format!(
                                        "{:.1} s",
                                        self.started.elapsed().as_secs_f32()
                                    )),
                            ),
                    )
                    .child(
                        button("stop-scan", "Cancel scan", c.secondary)
                            .outline()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.cancel_scan(cx);
                            })),
                    )
                },
                |s| {
                    s.when(self.admin_ready, |s| {
                        s.child(div().text_color(rgb(c.muted)).child(
                            "Choose how to scan this location. The regular index stays separate.",
                        ))
                    })
                    .when(!cancelled && !self.admin_ready, |s| {
                        s.child(
                            div()
                                .max_w(relative(0.8))
                                .text_color(rgb(c.danger))
                                .child(self.error.clone().unwrap_or_default()),
                        )
                    })
                    .child(
                        line()
                            .gap(px(10.))
                            .child(
                                button("choose", "Choose folder", c.secondary)
                                    .outline()
                                    .on_click(cx.listener(|this, _, _, cx| this.pick(cx))),
                            )
                            .when(self.elevated && scan::is_drive(&self.root), |s| {
                                s.child(
                                    button("folders-only", "Scan folders", c.secondary)
                                        .outline()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.directory_only = true;
                                            this.start(this.root.clone(), cx)
                                        })),
                                )
                            })
                            .child(
                                button(
                                    "retry",
                                    if self.elevated && scan::is_drive(&self.root) {
                                        "Read MFT"
                                    } else if self.admin_ready {
                                        "Scan folder"
                                    } else {
                                        "Scan again"
                                    },
                                    c.primary.foreground,
                                )
                                .primary()
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.directory_only = false;
                                        this.start(this.root.clone(), cx)
                                    },
                                )),
                            ),
                    )
                },
            )
    }

    fn setting(
        &mut self,
        key: &str,
        on: bool,
        w: &Window,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(
            !self.elevated,
            "Open a regular window to change these settings"
        );
        match key {
            "Cache" => {
                theme::set_preference(key, on)?;
                self.cache_enabled = on;
                if !on {
                    self.cache_write.store(true, Relaxed);
                    index::cache::clear()?;
                } else if !self.scanning
                    && self.error.is_none()
                    && !self.cached
                    && scan::fixed(&self.root)
                {
                    self.save_index(cx);
                }
            }
            "Live" => {
                theme::set_preference(key, on)?;
                self.live = on;
                if !on && self.watching {
                    self.session.store(true, Relaxed);
                    self.progress.cancel.store(true, Relaxed);
                    self.watching = false;
                } else if on && !self.watching && scan::fixed(&self.root) {
                    // The watcher must be attached before enumeration starts.
                    if self.scanning {
                        self.start(self.root.clone(), cx);
                        self.menu = Some(Menu::Settings);
                    } else {
                        self.refreshing = false;
                        self.rescan(cx);
                    }
                }
            }
            "Tray" => {
                anyhow::ensure!(tray::configure(w, on), "Windows tray unavailable");
                self.tray = on;
                theme::set_preference(key, on)?;
                if !on && self.startup {
                    tray::set_startup(false)?;
                    self.startup = false;
                }
            }
            "Startup" => {
                if on && !self.tray {
                    self.setting("Tray", true, w, cx)?;
                }
                tray::set_startup(on)?;
                self.startup = on;
            }
            _ => unreachable!(),
        }
        Ok(())
    }

    fn settings(&self, height: f32, cx: &mut Context<Self>) -> Div {
        let c = self.colors;
        panel(c).w(px(350.)).child(
            stack()
                .id("settings-scroll")
                .gap(px(10.))
                .max_h(px((height - 104.).max(180.)))
                .overflow_y_scroll()
                .child(semibold().text_size(px(15.)).child("Appearance"))
                .child(line().w_full().justify_between().p(px(3.)).rounded(px(9.)).bg(rgb(c.track))
                    .children(theme::Theme::OPTIONS.map(|mode|segment(c,mode.label(),mode.icon(),mode.label(),mode==self.theme)
                        .on_click(cx.listener(move |this,_,window,cx|{
                            this.theme=mode;
                            if let Err(e)=mode.save(){this.notice=Some(format!("Could not save appearance. {e}"));}
                            this.apply_colors(window,cx);
                        })))))
                .child(separator(c))
                .when(self.elevated,|s|s.child(div().text_size(px(12.)).text_color(rgb(c.muted))
                    .child("These preferences apply to regular windows. Administrator scans stay separate and run only in the foreground.")))
                .children([
                    ("Cache","Save index locally", self.cache_enabled,"Open the saved index while Tree checks for changes. Turn off to clear saved indexes."),
                    ("Live","Live updates",self.live,"Follow changes on fixed drives while Tree is running."),
                    ("Tray","Close to system tray",if self.elevated {theme::preference("Tray",false)} else {self.tray},"Keep Tree in memory. Right-click the tray icon to exit."),
                    ("Startup","Start with Windows",self.startup,"Start in the tray at sign-in. This also enables close to tray."),
                ].map(|(key,label,value,hint)|{
                    line().w_full().justify_between().child(label)
                        .child(Switch::new(key).small().checked(value).disabled(self.elevated).tooltip(hint)
                            .on_click(cx.listener(move |this,on:&bool,w,cx|{
                                if let Err(e)=this.setting(key,*on,w,cx){
                                    this.notice=Some(format!("Could not change setting. {e}"));
                                }
                                cx.notify();
                            })))
                }))
                .child(separator(c))
                .child(stack().gap(px(6.)).child(line().gap(px(7.)).child(icon("shield-check",16.,c.secondary)).child(semibold().child("Administrator access")))
                    .child(div().text_size(px(12.5)).text_color(rgb(c.muted)).child(if self.elevated {"Deletion uses administrator permissions. Open Tree normally to use the saved index."} else if self.scanning || self.refreshing {"Finish or stop this scan before switching to administrator mode."}else{"Choose a scan method after approval. Deletion also runs as administrator."})))
                .when_else(self.elevated,|s|s.child(line().gap(px(7.)).text_color(rgb(c.secondary)).child(icon("check",16.,c.good)).child("Running as administrator")),
                    |s|s.child(button("restart","Restart as administrator",c.secondary).outline().disabled(self.scanning || self.refreshing).on_click(cx.listener(|this,_,w,cx|this.restart_as_admin(w,cx)))))
        )
    }

    fn locations(&self, cx: &mut Context<Self>) -> Div {
        let c = self.colors;
        panel(c)
            .p(px(7.))
            .gap(px(4.))
            .w(px(252.))
            .child(
                line()
                    .id("folder-picker")
                    .cursor_pointer()
                    .h(px(42.))
                    .gap(px(10.))
                    .px(px(10.))
                    .rounded(px(7.))
                    .hover(move |s| s.bg(rgb(c.hover)))
                    .child(icon("folder-open", 18., c.accent))
                    .child(semibold().child("Scan folder…"))
                    .on_click(cx.listener(|this, _, _, cx| this.pick(cx))),
            )
            .child(separator(c))
            .child(
                semibold()
                    .text_size(px(12.))
                    .text_color(rgb(c.muted))
                    .px(px(10.))
                    .py(px(5.))
                    .child("Scan drive"),
            )
            .child(
                stack()
                    .id("drives")
                    .max_h(px(248.))
                    .overflow_y_scroll()
                    .when(self.drives.is_empty(), |s| {
                        s.child(
                            div()
                                .p(px(10.))
                                .text_color(rgb(c.muted))
                                .child("No local drives found"),
                        )
                    })
                    .children(self.drives.iter().enumerate().map(|(i, drive)| {
                        let path = PathBuf::from(drive);
                        line()
                            .id(("drive", i))
                            .flex_none()
                            .h(px(38.))
                            .gap(px(10.))
                            .rounded(px(7.))
                            .cursor_pointer()
                            .px(px(10.))
                            .hover(move |s| s.bg(rgb(c.hover)))
                            .child(icon("hard-drive", 17., c.secondary))
                            .child(drive.clone())
                            .child(div().flex_1())
                            .when(path == self.root, |s| s.child(icon("check", 16., c.accent)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.clear(cx);
                                this.directory_only = false;
                                this.view = ViewMode::Tree;
                                this.notice = None;
                                this.start(path.clone(), cx);
                            }))
                    })),
            )
    }

    fn shortcuts(&self, cx: &mut Context<Self>) -> Div {
        let c = self.colors;
        panel(c)
            .w(px(368.))
            .gap(px(12.))
            .child(
                line()
                    .justify_between()
                    .child(semibold().text_size(px(16.)).child("Keyboard shortcuts"))
                    .child(tool("close-keys", "x", "Close").on_click(cx.listener(
                        |this, _, _, cx| {
                            this.menu = None;
                            cx.notify();
                        },
                    ))),
            )
            .children(
                [
                    ("Find files and folders", "Ctrl F"),
                    ("Move selection", "↑  ↓"),
                    ("Expand or collapse", "→  ←"),
                    ("Open folder or reveal item", "Enter"),
                    ("Go up in Treemap", "Backspace"),
                    ("Rescan", "F5"),
                    ("Review move to Recycle Bin", "Del"),
                    ("Review permanent deletion", "Shift Del"),
                    ("Dismiss or clear search", "Esc"),
                ]
                .map(|(label, key)| line().justify_between().child(label).child(kbd(c, key))),
            )
    }

    pub(super) fn menu_panel(
        &self,
        menu: Menu,
        side: f32,
        height: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let c = self.colors;
        let close = div().absolute().inset_0().occlude().on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| {
                this.menu = None;
                cx.stop_propagation();
                cx.notify();
            }),
        );
        let panel = match menu {
            Menu::Settings => div()
                .absolute()
                .right(px(3. * CAPTION_WIDTH + CAPTION_INSET + TOOLBAR_END_GAP))
                .top(px(52.))
                .child(enter("settings-in", self.settings(height, cx))),
            Menu::Drives => div()
                .absolute()
                .left(px(side - 135.))
                .top(px(52.))
                .child(enter("locations-in", self.locations(cx))),
            Menu::Shortcuts => div().child(enter("shortcuts-in", self.shortcuts(cx))),
        };
        line()
            .absolute()
            .inset_0()
            .justify_center()
            .when(menu == Menu::Shortcuts, |s| s.bg(rgba(c.scrim)))
            .child(close)
            .child(panel)
    }

    pub(super) fn toast(&self, message: &str, cx: &mut Context<Self>) -> Div {
        let c = self.colors;
        line()
            .absolute()
            .bottom(px(102.))
            .left_0()
            .right_0()
            .justify_center()
            .child(enter(
                "notice-in",
                line()
                    .occlude()
                    .rounded(px(10.))
                    .shadow_md()
                    .border_1()
                    .border_color(rgb(c.outline))
                    .bg(rgb(c.popup))
                    .gap(px(12.))
                    .py(px(6.))
                    .pl(px(14.))
                    .pr(px(6.))
                    .child(
                        div()
                            .id("notice")
                            .max_h(px(130.))
                            .overflow_y_scroll()
                            .max_w(px(495.))
                            .child(message.to_owned()),
                    )
                    .child(tool("dismiss", "x", "Dismiss").on_click(cx.listener(
                        |this, _, _, cx| {
                            this.notice = None;
                            cx.notify();
                        },
                    ))),
            ))
    }

    pub(super) fn dialog(&self, mode: Mode, cx: &mut Context<Self>) -> Div {
        let c = self.colors;
        let permanent = mode == Mode::Permanent;
        let busy = self.deleting.is_some();
        let Some(id) = self.chosen() else {
            return div();
        };
        let n = self.index.node(id);
        let done = self.progress.done.load(Relaxed);
        let total = self.progress.total.load(Relaxed);
        let title = match (busy, permanent) {
            (true, true) => "Deleting permanently…",
            (true, false) => "Moving to Recycle Bin…",
            (false, true) => "Delete permanently?",
            (false, false) => "Move to Recycle Bin?",
        };
        let details = if n.dir {
            format!(
                "{}  ·  {}  ·  {}",
                bytes(n.bytes),
                quantity(n.files as u64, "file"),
                quantity(n.folders as u64, "subfolder")
            )
        } else {
            bytes(n.bytes)
        };
        let info = if permanent {
            "This bypasses the Recycle Bin. Files already deleted cannot be restored by Tree."
        } else if n.dir {
            "Windows will move the folder and all its current contents, including skipped and newly added items."
        } else {
            "You can restore this file from the Recycle Bin."
        };
        let content = panel(c)
            .w(px(466.))
            .p(px(23.))
            .gap(px(17.))
            .child(
                line()
                    .gap(px(11.))
                    .child(icon(
                        "trash-2",
                        21.,
                        if permanent { c.danger } else { c.link },
                    ))
                    .child(semibold().text_size(px(18.)).child(title)),
            )
            .child(
                stack()
                    .rounded(px(8.))
                    .p(px(12.))
                    .gap(px(6.))
                    .bg(rgb(c.surface))
                    .child(semibold().truncate().child(self.index.name(id).to_owned()))
                    .child(
                        div()
                            .id("target")
                            .max_h(px(89.))
                            .overflow_y_scroll()
                            .text_size(px(12.5))
                            .text_color(rgb(c.secondary))
                            .child(self.index.path(id).display().to_string()),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(c.muted))
                            .child(details),
                    ),
            )
            .when_else(
                busy,
                |s| {
                    s.child(progress(c, done, if permanent { total } else { 0 }))
                        .when(permanent, |s| {
                            s.child(
                                line()
                                    .justify_between()
                                    .child(format!("{} / {} items", count(done), count(total)))
                                    .child(
                                        button("stop-delete", "Stop", c.secondary)
                                            .outline()
                                            .on_click(cx.listener(|this, _, _, _| {
                                                this.progress.cancel.store(true, Relaxed)
                                            })),
                                    ),
                            )
                        })
                },
                |s| {
                    s.child(
                        div()
                            .text_color(rgb(if permanent { c.danger } else { c.secondary }))
                            .child(info),
                    )
                    .child(
                        line()
                            .gap(px(8.))
                            .child(
                                Switch::new("change-mode")
                                    .small()
                                    .checked(permanent)
                                    .label("Delete permanently")
                                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                        this.confirmation = Some(if *checked {
                                            Mode::Permanent
                                        } else {
                                            Mode::Recycle
                                        });
                                        cx.notify();
                                    })),
                            )
                            .child(div().flex_1())
                            .child(button("cancel", "Cancel", c.secondary).outline().on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.confirmation = None;
                                    cx.notify();
                                }),
                            ))
                            .child(
                                button(
                                    "confirm",
                                    if permanent {
                                        "Delete forever"
                                    } else {
                                        "Move to Bin"
                                    },
                                    if permanent {
                                        c.destructive.foreground
                                    } else {
                                        c.primary.foreground
                                    },
                                )
                                .when_else(permanent, |s| s.danger(), |s| s.primary())
                                .on_click(cx.listener(|this, _, _, cx| this.delete(cx))),
                            ),
                    )
                },
            );
        scrim(c).child(enter("confirm-in", content))
    }
}
