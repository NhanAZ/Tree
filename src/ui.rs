use super::*;
use crate::{
    chart::BRANCHES,
    icons::{file_icon, icon},
    index::{bytes, count},
    shadcn::*,
    theme::Colors,
};
use gpui_component::{Disableable, Icon, button::ButtonVariants, tooltip::Tooltip};

mod explorer;
mod overlays;
mod tiles;

const CAPTION_WIDTH: f32 = 42.;
const CAPTION_INSET: f32 = 7.;
const TOOLBAR_END_GAP: f32 = 6.;
const TITLE_HEIGHT: f32 = 58.;
const STATUS_HEIGHT: f32 = 38.;
const TOOLS_HEIGHT: f32 = 72.;
const SELECTION_HEIGHT: f32 = 54.;

fn sidebar_width(width: f32) -> f32 {
    (width * 0.276).clamp(252., 348.)
}

fn quantity(n: u64, unit: &str) -> String {
    format!("{} {unit}{}", count(n), if n == 1 { "" } else { "s" })
}

fn caption(
    id: &'static str,
    area: WindowControlArea,
    c: &'static Colors,
    cx: &Context<Tree>,
) -> Stateful<Div> {
    let close = matches!(area, WindowControlArea::Close);
    let ink = if close { c.danger } else { c.text };
    let tint = Hsla::from(rgb(ink));
    let (hover, pressed) = if close {
        (tint.opacity(0.10), tint.opacity(0.18))
    } else {
        (rgb(c.track).into(), rgb(c.border).into())
    };
    // Keep the full title-bar hit target, including the top-right corner.
    // Only the inset button surface responds visually.
    let inset = if close { CAPTION_INSET } else { 0. };
    line()
        .id(id)
        .group(id)
        .flex_none()
        .justify_center()
        .w(px(CAPTION_WIDTH + inset))
        .pr(px(inset))
        .h_full()
        .child(
            line()
                .id((id, 1usize))
                .size(px(32.))
                .rounded(px(7.))
                .justify_center()
                .group_hover(id, |s| s.bg(hover))
                .group_active(id, |s| s.bg(pressed))
                .child(icon(id, 15., c.secondary).group_hover(id, |s| s.text_color(tint))),
        )
        .on_click(cx.listener(move |this, _, window, cx| match area {
            WindowControlArea::Min => window.minimize_window(),
            WindowControlArea::Max => window.zoom_window(),
            WindowControlArea::Close if this.deleting.is_none() => {
                if this.tray && tray::hide(window) {
                    return;
                }
                this.progress.cancel.store(true, Relaxed);
                this.search_token.store(true, Relaxed);
                window.remove_window()
            }
            WindowControlArea::Close => {
                this.notice = Some("Wait for deletion to finish before closing Tree.".into());
                cx.notify();
            }
            _ => {}
        }))
}

impl Tree {
    fn show_menu(&mut self, menu: Menu, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window);
        self.menu = Some(menu);
        if menu == Menu::Drives {
            self.drives = scan::drives();
        }
        cx.notify();
    }

    fn title(&self, side: f32, window: &Window, cx: &mut Context<Self>) -> Div {
        let c = self.colors;
        let drive = scan::is_drive(&self.root);
        let path = self.root.display().to_string();
        let label = if drive {
            format!("Local disk ({})", path.trim_end_matches('\\'))
        } else {
            self.root
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.clone())
        };
        let parent = self
            .root
            .parent()
            .filter(|_| {
                !self.scanning && self.error.is_none() && window.viewport_size().width > px(940.)
            })
            .map(|s| s.display().to_string());
        let copy = path.clone();
        line()
            .flex_none()
            .h(px(TITLE_HEIGHT))
            .border_b_1()
            .border_color(rgb(c.border))
            .child(
                line()
                    .flex_none()
                    .w(px(side))
                    .h_full()
                    .px(px(18.))
                    .gap(px(9.))
                    .when(self.sidebar, |s| {
                        s.bg(rgb(c.surface))
                            .border_r_1()
                            .border_color(rgb(c.border))
                    })
                    .child(
                        line()
                            .flex_1()
                            .gap(px(10.))
                            .h_full()
                            .window_control_area(WindowControlArea::Drag)
                            .child(icons::logo(32., c))
                            .child(semibold().text_size(px(19.)).child("Tree")),
                    )
                    .child(
                        button("new-scan", "New scan", c.primary.foreground)
                            .primary()
                            .icon(
                                Icon::default()
                                    .path("plus")
                                    .text_color(rgb(c.primary.foreground)),
                            )
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.show_menu(Menu::Drives, window, cx)
                            })),
                    ),
            )
            .child(
                line()
                    .pl(px(12.))
                    .pr(px(TOOLBAR_END_GAP))
                    .flex_1()
                    .min_w_0()
                    .gap(px(8.))
                    .h_full()
                    .child(
                        tool("side", "panel-left", "Toggle storage map").on_click(cx.listener(
                            |this, _, _, cx| {
                                this.sidebar = !this.sidebar;
                                this.hovered = None;
                                cx.notify();
                            },
                        )),
                    )
                    .child(div().h(px(18.)).w(px(1.)).mr(px(5.)).bg(rgb(c.border)))
                    .child(icon(
                        if drive { "hard-drive" } else { "folder" },
                        17.,
                        c.muted,
                    ))
                    .child(
                        line()
                            .id("location")
                            .min_w_0()
                            .gap(px(6.))
                            .cursor_pointer()
                            .overflow_hidden()
                            .tooltip(move |w, cx| {
                                Tooltip::new(format!("{path}  ·  Copy path")).build(w, cx)
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                                this.notice = Some("Scan path copied".into());
                                cx.notify();
                            }))
                            .when_some(parent, |s, parent| {
                                s.child(
                                    div()
                                        .max_w(px(235.))
                                        .min_w_0()
                                        .truncate()
                                        .text_color(rgb(c.muted))
                                        .child(parent),
                                )
                                .child(icon(
                                    "chevron-right",
                                    14.,
                                    c.muted,
                                ))
                            })
                            .child(semibold().min_w_0().truncate().child(label)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(26.))
                            .h_full()
                            .window_control_area(WindowControlArea::Drag),
                    )
                    .when(self.scanning || self.error.is_some(), |s| {
                        s.child(self.search_field(false, window, cx).w(relative(0.46)))
                    })
                    .when(
                        !self.admin_ready && !self.scanning && !self.refreshing,
                        |s| {
                            s.child(tool("rescan", "refresh-cw", "Rescan  ·  F5").on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.notice = None;
                                    this.rescan(cx);
                                }),
                            ))
                        },
                    )
                    .child(
                        tool("preferences", "settings-2", "Preferences").on_click(cx.listener(
                            |this, _, window, cx| this.show_menu(Menu::Settings, window, cx),
                        )),
                    ),
            )
            .child(caption("minus", WindowControlArea::Min, c, cx))
            .child(caption(
                if window.is_maximized() {
                    "copy"
                } else {
                    "square"
                },
                WindowControlArea::Max,
                c,
                cx,
            ))
            .child(caption("x", WindowControlArea::Close, c, cx))
    }

    fn overview(&self, side: f32, height: f32, cx: &mut Context<Self>) -> Div {
        let c = self.colors;
        let root = self.index.node(0);
        let top = self.index.children(0);
        let mut remaining = root.bytes;
        let mut legend = Vec::new();
        for (i, &id) in top.iter().take(BRANCHES).enumerate() {
            let size = self.index.node(id).bytes;
            remaining = remaining.saturating_sub(size);
            legend.push((Some(id), self.index.name(id).to_owned(), size, c.storage[i]));
        }
        if top.len() > BRANCHES {
            legend.push((None, "Other items".into(), remaining, c.storage[BRANCHES]));
        }
        let stat = |symbol, label: &'static str, value: u32| {
            stack()
                .items_center()
                .flex_1()
                .gap(px(3.))
                .child(semibold().text_size(px(17.)).child(count(value as u64)))
                .child(
                    line()
                        .gap(px(5.))
                        .text_color(rgb(c.muted))
                        .text_size(px(12.))
                        .child(icon(symbol, 14., c.muted))
                        .child(label),
                )
        };
        let compact = height < 620.;
        let row_height = if compact { 27. } else { 30. };
        let fixed = if compact { 180. } else { 202. };
        let diameter =
            (side - 52.).min((height - fixed - row_height * legend.len() as f32).max(188.));
        let heading = line()
            .w_full()
            .justify_between()
            .flex_none()
            .child(semibold().text_size(px(15.)).child("Storage map"))
            .child(
                line()
                    .id("map-info")
                    .size(px(24.))
                    .justify_center()
                    .rounded(px(5.))
                    .hover(move |s| s.bg(rgb(c.hover)))
                    .tooltip(|w, cx| {
                        Tooltip::new(
                            "Logical sizes by folder depth. Click a segment to reveal the item.",
                        )
                        .build(w, cx)
                    })
                    .child(icon("info", 15., c.muted)),
            );
        let stats = line()
            .w_full()
            .flex_none()
            .pb(px(if compact { 12. } else { 18. }))
            .child(stat("files", "Files", root.files))
            .child(div().h(px(34.)).w(px(1.)).bg(rgb(c.outline)))
            .child(stat("folder", "Folders", root.folders));
        let chart = div()
            .my(px(if compact { 9. } else { 13. }))
            .flex_none()
            .child(self.sunburst(diameter, cx));
        let entries = legend
            .into_iter()
            .enumerate()
            .map(|(i, (id, name, size, shade))| {
                line()
                    .id(("branch", i))
                    .w_full()
                    .flex_none()
                    .rounded(px(6.))
                    .gap(px(10.))
                    .h(px(row_height))
                    .when_some(id, |s, id| {
                        s.cursor_pointer()
                            .hover(move |s| s.bg(rgb(c.hover)))
                            .on_hover(cx.listener(move |this, on: &bool, _, cx| {
                                if *on || this.hovered == Some(id) {
                                    this.highlight(on.then_some(id), cx);
                                }
                            }))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.focus.focus(window);
                                this.reveal(id, cx);
                            }))
                    })
                    .child(
                        div()
                            .size(px(9.))
                            .rounded(px(3.))
                            .bg(rgb(shade))
                            .flex_none(),
                    )
                    .child(div().min_w_0().truncate().flex_1().child(name))
                    .child(
                        div()
                            .flex_none()
                            .text_color(rgb(c.secondary))
                            .text_size(px(12.5))
                            .child(bytes(size)),
                    )
            });
        let list = stack()
            .id("overview")
            .size_full()
            .overflow_y_scroll()
            .px(px(20.))
            .py(px(16.))
            .items_center()
            .child(heading)
            .child(chart)
            .child(stats)
            .child(separator(c))
            .child(
                line()
                    .w_full()
                    .flex_none()
                    .mt(px(14.))
                    .mb(px(7.))
                    .justify_between()
                    .child(semibold().text_size(px(13.)).child("Largest items"))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(c.muted))
                            .child("Size"),
                    ),
            )
            .children(entries)
            .when(top.is_empty(), |s| {
                s.child(div().text_color(rgb(c.muted)).child("No items"))
            });
        stack()
            .flex_none()
            .w(px(side))
            .h_full()
            .bg(rgb(c.surface))
            .border_r_1()
            .border_color(rgb(c.border))
            .child(list)
    }

    fn status(&self, cx: &mut Context<Self>) -> Div {
        let c = self.colors;
        let ready = !self.admin_ready && !self.scanning && self.error.is_none();
        line()
            .flex_none()
            .h(px(STATUS_HEIGHT))
            .border_t_1()
            .border_color(rgb(c.border))
            .bg(rgb(c.surface))
            .text_color(rgb(c.muted))
            .text_size(px(12.))
            .gap(px(10.))
            .px(px(16.))
            .when(ready, |s| {
                s.child(
                    line()
                        .gap(px(6.))
                        .child(icon(
                            if self.cached {
                                "refresh-cw"
                            } else {
                                "circle-check"
                            },
                            15.,
                            c.good,
                        ))
                        .child(if self.partial && self.refreshing {
                            "Partial results · Scanning…"
                        } else if self.partial {
                            "Partial results · Read only"
                        } else if self.refreshing && self.progress.journal.load(Relaxed) {
                            "Checking NTFS changes…"
                        } else if self.refreshing {
                            "Refreshing…"
                        } else if self.cached {
                            "Cached · Offline"
                        } else if self.watching {
                            "Live updates"
                        } else {
                            "Scan complete"
                        }),
                )
                .child(div().w(px(1.)).h(px(13.)).bg(rgb(c.outline)))
                .child(if self.refreshing {
                    if self.progress.journal.load(Relaxed) {
                        format!(
                            "{} journal records",
                            count(self.progress.done.load(Relaxed))
                        )
                    } else if self.progress.mft.load(Relaxed) {
                        "Reading MFT…".to_string()
                    } else {
                        format!("{} items checked", count(self.progress.done.load(Relaxed)))
                    }
                } else if self.journal_used {
                    "NTFS · USN".to_string()
                } else if self.index.mft {
                    "NTFS · MFT".to_string()
                } else {
                    "Directory scan".to_string()
                })
                .child(
                    line()
                        .gap(px(5.))
                        .child(icon("clock-3", 13., c.muted))
                        .child(format!(
                            "{:.2} s",
                            if self.refreshing {
                                self.started.elapsed()
                            } else {
                                self.elapsed
                            }
                            .as_secs_f32()
                        )),
                )
                .when(self.refreshing, |s| {
                    s.child(
                        tool(
                            "stop-refresh",
                            "circle-stop",
                            "Stop scan and keep read-only results",
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.cancel_scan(cx))),
                    )
                })
                .when(!self.refreshing && self.index.skipped > 0, |s| {
                    s.child(format!("{} skipped", count(self.index.skipped)))
                })
            })
            .when(!ready, |s| {
                s.child(if self.admin_ready {
                    "Ready"
                } else if self.scanning && self.progress.mft.load(Relaxed) {
                    "Scanning NTFS · MFT…"
                } else if self.scanning {
                    "Scanning folders…"
                } else {
                    "Scan stopped"
                })
            })
            .child(div().flex_1())
            .when(self.elevated, |s| {
                s.child(icon("shield-check", 15., c.good))
                    .child("Administrator")
            })
            .when(
                !self.elevated
                    && scan::is_drive(&self.root)
                    && !self.index.mft
                    && !self.refreshing
                    && !self.scanning,
                |s| {
                    s.child(
                        line()
                            .id("elevate")
                            .cursor_pointer()
                            .gap(px(6.))
                            .text_color(rgb(c.link))
                            .child(icon("shield-check", 15., c.link))
                            .child("Restart as administrator")
                            .on_click(cx.listener(|this, _, w, cx| this.restart_as_admin(w, cx))),
                    )
                },
            )
            .child(
                tool("keys", "keyboard", "Keyboard shortcuts")
                    .on_click(cx.listener(|this, _, w, cx| this.show_menu(Menu::Shortcuts, w, cx))),
            )
    }
}

impl Render for Tree {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.colors;
        let ready = !self.admin_ready && !self.scanning && self.error.is_none();
        let size = window.viewport_size();
        let width = f32::from(size.width);
        let side = if self.sidebar {
            sidebar_width(width)
        } else {
            238.
        };
        let content = width - if self.sidebar { side } else { 0. };
        stack()
            .size_full()
            .relative()
            .overflow_hidden()
            .font_family("Segoe UI")
            .text_size(px(13.))
            .text_color(rgb(c.text))
            .bg(rgb(c.bg))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_mouse_move(cx.listener(Self::drag_scroll))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.drag = None),
            )
            .child(self.title(side, window, cx))
            .when(ready, |s| {
                s.child(
                    div()
                        .flex()
                        .flex_1()
                        .min_h_0()
                        .when(self.sidebar, |s| {
                            s.child(self.overview(
                                side,
                                f32::from(size.height) - TITLE_HEIGHT - STATUS_HEIGHT,
                                cx,
                            ))
                        })
                        .child(self.explorer(content, window, cx)),
                )
            })
            .when(!ready, |s| s.child(self.scan_state(cx)))
            .child(self.status(cx))
            .when_some(self.notice.as_ref(), |s, msg| s.child(self.toast(msg, cx)))
            .when_some(self.menu, |s, menu| {
                s.child(self.menu_panel(menu, side, f32::from(size.height), cx))
            })
            .when(self.restarting, |s| {
                s.child(
                    overlays::scrim(c)
                        .child(overlays::panel(c).child("Waiting for administrator approval…")),
                )
            })
            .when_some(self.confirmation.or(self.deleting), |s, mode| {
                s.child(self.dialog(mode, cx))
            })
    }
}
