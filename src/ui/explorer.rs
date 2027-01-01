use super::*;

#[derive(Clone, Copy)]
struct Columns {
    counts: bool,
    bar: f32,
    depth: usize,
}
impl Columns {
    fn new(width: f32, largest: bool) -> Self {
        let counts = width >= 693. && !largest;
        let bar = (width * 0.225).clamp(136., 266.);
        let room = width - bar - if counts { 310. } else { 142. };
        Self {
            counts,
            bar,
            depth: ((room - 145.) / 18.).clamp(2., 16.) as usize,
        }
    }
}

fn col(w: f32) -> Div {
    line().flex_none().justify_end().w(px(w))
}

impl Tree {
    pub(super) fn search_field(
        &self,
        show_hint: bool,
        window: &Window,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let c = self.colors;
        let input = self.input.clone();
        let focused = input.focus_handle(cx).is_focused(window);
        line()
            .id("search")
            .min_w_0()
            .w_full()
            .max_w(px(340.))
            .h(px(36.))
            .rounded(px(8.))
            .gap(px(8.))
            .px(px(10.))
            .border_1()
            .bg(rgb(c.search))
            .border_color(rgb(if focused { c.accent } else { c.outline }))
            .cursor_text()
            .on_click(move |_, window, cx| input.focus_handle(cx).focus(window))
            .child(icon("search", 16., c.muted))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .child(self.input.clone()),
            )
            .when(self.query.is_empty() && !focused && show_hint, |s| {
                s.child(kbd(c, "Ctrl F"))
            })
            .when(!self.query.is_empty(), |s| {
                s.child(
                    line()
                        .id("clear-query")
                        .size(px(20.))
                        .rounded(px(5.))
                        .justify_center()
                        .cursor_pointer()
                        .hover(move |s| s.bg(rgb(c.hover)))
                        .child(icon("x", 14., c.secondary))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.clear(cx);
                            this.search(cx);
                            cx.notify();
                        })),
                )
            })
    }

    fn toolbar(&self, width: f32, window: &Window, cx: &mut Context<Self>) -> Div {
        let c = self.colors;
        let choices = [
            (ViewMode::Tree, "list-tree", "Tree view", "Tree view"),
            (
                ViewMode::Treemap,
                "panels-top-left",
                "Treemap",
                "Treemap · Area shows size",
            ),
            (
                ViewMode::Largest,
                "arrow-down-wide-narrow",
                "Largest files",
                "100 largest files",
            ),
        ];
        line()
            .flex_none()
            .h(px(TOOLS_HEIGHT))
            .px(px(20.))
            .gap(px(10.))
            .child(
                line()
                    .flex_none()
                    .p(px(3.))
                    .bg(rgb(c.track))
                    .rounded(px(9.))
                    .children(choices.map(|(mode, glyph, label, hint)| {
                        segment(
                            c,
                            label,
                            glyph,
                            if width < 674. && self.view != mode {
                                ""
                            } else {
                                label
                            },
                            self.view == mode,
                        )
                        .tooltip(move |w, cx| Tooltip::new(hint).build(w, cx))
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.focus.focus(window);
                                this.change_view(mode, cx);
                            },
                        ))
                    })),
            )
            .child(div().flex_grow().min_w_0())
            .child(self.search_field(width > 777., window, cx))
            .when(self.view == ViewMode::Tree, |s| {
                s.child(
                    tool("collapse", "chevrons-down-up", "Collapse all folders")
                        .disabled(self.flat() || self.open.is_empty())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.focus.focus(window);
                            this.open.clear();
                            this.search(cx);
                            cx.notify();
                        })),
                )
            })
    }

    fn header(&self, cols: Columns) -> Div {
        let c = self.colors;
        let label = if self.searching {
            "Searching…".into()
        } else if !self.query.is_empty() {
            format!("Results ({})", count(self.rows.len() as u64))
        } else if self.view == ViewMode::Largest {
            format!("Top {} files", self.rows.len())
        } else {
            "Name".into()
        };
        line()
            .flex_none()
            .h(px(35.))
            .px(px(23.))
            .text_color(rgb(c.muted))
            .text_size(px(12.))
            .font_weight(FontWeight::SEMIBOLD)
            .bg(rgb(c.surface))
            .border_y_1()
            .border_color(rgb(c.border))
            .child(div().flex_1().min_w_0().truncate().child(label))
            .child(
                col(96.)
                    .gap(px(4.))
                    .child("Size")
                    .child(icon("arrow-down", 13., c.muted)),
            )
            .child(col(cols.bar).child("Share of parent"))
            .when(cols.counts, |s| {
                s.child(col(86.).child("Files"))
                    .child(col(82.).child("Folders"))
            })
    }

    fn row(&self, at: usize, cols: Columns, cx: &mut Context<Self>) -> Stateful<Div> {
        let c = self.colors;
        let tree = &self.index;
        let id = self.rows[at];
        let node = tree.node(id);
        let mut branch = id;
        let mut depth = 0;
        while tree.node(branch).parent != 0 {
            branch = tree.node(branch).parent;
            depth += 1;
        }
        let rank = tree
            .children(0)
            .iter()
            .take(BRANCHES)
            .position(|&x| x == branch)
            .unwrap_or(BRANCHES);
        let color = c.storage[rank];
        let expanded = self.open.contains(&id) && !self.flat();
        let share = node.bytes as f32 / tree.node(node.parent).bytes.max(1) as f32;
        let percent = if share > 0. && share < 0.001 {
            "<0.1%".into()
        } else {
            format!("{:.1}%", share * 100.)
        };
        let chosen = self.selected == Some(at);
        let glyph = if node.dir {
            if expanded { "folder-open" } else { "folder" }
        } else {
            file_icon(tree.name(id))
        };
        let name = tree.name(id).to_owned();
        let hint = if node.dir {
            format!(
                "{}  ·  {}  ·  {}",
                name,
                quantity(node.files as u64, "file"),
                quantity(node.folders as u64, "folder")
            )
        } else {
            name.clone()
        };
        line()
            .id(("item", id as usize))
            .relative()
            .w_full()
            .h(px(if self.flat() { 56. } else { 41. }))
            .pl(px(17.))
            .pr(px(23.))
            .overflow_hidden()
            .border_b_1()
            .border_color(rgb(c.track))
            .when_else(
                chosen,
                |s| {
                    s.bg(rgb(c.selected)).child(
                        div()
                            .absolute()
                            .left_0()
                            .top(px(6.))
                            .bottom(px(6.))
                            .w(px(3.))
                            .rounded_r(px(3.))
                            .bg(rgb(c.accent)),
                    )
                },
                |s| {
                    s.hover(move |s| s.bg(rgb(c.hover)))
                        .when(self.hovered == Some(id), |s| s.bg(rgb(c.hover)))
                },
            )
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.focus.focus(window);
                this.notice = None;
                this.selected = Some(at);
                this.scroll.scroll_to_item(at, ScrollStrategy::Center);
                if event.click_count() == 2 {
                    this.activate(at, cx);
                }
                cx.notify();
            }))
            .child(
                line()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .when(!self.flat(), |s| {
                        s.children((0..depth.min(cols.depth)).map(|_| {
                            line()
                                .flex_none()
                                .w(px(18.))
                                .justify_center()
                                .h_full()
                                .child(div().h_full().w(px(1.)).bg(rgb(c.outline)))
                        }))
                        .child(
                            line()
                                .id(("expand", at))
                                .size(px(22.))
                                .flex_none()
                                .justify_center()
                                .mr(px(5.))
                                .rounded(px(5.))
                                .when(!tree.children(id).is_empty(), |s| {
                                    s.cursor_pointer()
                                        .hover(move |s| s.bg(rgb(c.outline)))
                                        .child(icon(
                                            if expanded {
                                                "chevron-down"
                                            } else {
                                                "chevron-right"
                                            },
                                            15.,
                                            c.secondary,
                                        ))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            cx.stop_propagation();
                                            this.focus.focus(window);
                                            this.activate(at, cx);
                                        }))
                                }),
                        )
                    })
                    .child(icon(
                        glyph,
                        18.,
                        if node.dir || self.flat() {
                            c.branch_ink[rank]
                        } else {
                            c.muted
                        },
                    ))
                    .child(
                        stack()
                            .id(("filename", at))
                            .ml(px(9.))
                            .flex_1()
                            .min_w_0()
                            .gap(px(1.))
                            .tooltip(move |w, cx| Tooltip::new(hint.clone()).build(w, cx))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(13.5))
                                    .when(node.dir && depth == 0, |s| {
                                        s.font_weight(FontWeight::SEMIBOLD)
                                    })
                                    .child(name),
                            )
                            .when(self.flat(), |s| {
                                s.child(
                                    div()
                                        .truncate()
                                        .text_color(rgb(c.muted))
                                        .text_size(px(11.5))
                                        .child(tree.path(node.parent).display().to_string()),
                                )
                            }),
                    ),
            )
            .child(
                col(96.)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(bytes(node.bytes)),
            )
            .child(
                col(cols.bar)
                    .pl(px(22.))
                    .child(
                        div()
                            .flex_1()
                            .rounded_full()
                            .h(px(6.))
                            .bg(rgb(if chosen { c.bg } else { c.track }))
                            .child(
                                div()
                                    .h_full()
                                    .rounded_full()
                                    .bg(rgb(color))
                                    .w(relative(share))
                                    .when(share > 0., |s| s.min_w(px(2.))),
                            ),
                    )
                    .child(
                        col(56.)
                            .text_size(px(12.))
                            .text_color(rgb(c.secondary))
                            .child(percent),
                    ),
            )
            .when(cols.counts, |s| {
                s.child(col(86.).text_color(rgb(c.secondary)).child(if node.dir {
                    count(node.files as u64)
                } else {
                    "–".into()
                }))
                .child(col(82.).text_color(rgb(c.secondary)).child(if node.dir {
                    count(node.folders as u64)
                } else {
                    "–".into()
                }))
            })
    }

    pub(super) fn selection(&self, id: Id, cx: &mut Context<Self>) -> Div {
        let c = self.colors;
        let path = self.index.path(id);
        let value = path.display().to_string();
        let hint = value.clone();
        line()
            .h(px(SELECTION_HEIGHT))
            .flex_none()
            .px(px(14.))
            .border_t_1()
            .border_color(rgb(c.border))
            .gap(px(6.))
            .child(
                div()
                    .id("full-path")
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.))
                    .text_color(rgb(c.secondary))
                    .tooltip(move |w, cx| Tooltip::new(hint.clone()).build(w, cx))
                    .child(value.clone()),
            )
            .when(self.mapping() && self.index.node(id).dir, |s| {
                s.child(
                    button("open-map", "Open", c.secondary)
                        .outline()
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.focus.focus(w);
                            this.open_map(id, cx);
                        })),
                )
            })
            .when(self.flat() || self.mapping(), |s| {
                s.child(
                    tool("reveal", "list-tree", "Reveal in tree").on_click(cx.listener(
                        move |this, _, w, cx| {
                            this.focus.focus(w);
                            this.reveal(id, cx);
                        },
                    )),
                )
            })
            .child(tool("copy-path", "copy", "Copy path").on_click(cx.listener(
                move |this, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(value.clone()));
                    this.notice = Some("Path copied".into());
                    cx.notify();
                },
            )))
            .child(
                tool("explorer", "folder-open", "Show in File Explorer")
                    .on_click(move |_, _, cx| cx.reveal_path(&path)),
            )
            .child(
                button("remove", "Delete", c.secondary)
                    .outline()
                    .disabled(self.cached)
                    .icon(Icon::default().path("trash-2"))
                    .tooltip("Review deletion  ·  Del")
                    .on_click(cx.listener(|this, _, w, cx| this.ask(Mode::Recycle, w, cx))),
            )
    }

    pub(super) fn explorer(&self, width: f32, window: &Window, cx: &mut Context<Self>) -> Div {
        let c = self.colors;
        let cols = Columns::new(width, self.view == ViewMode::Largest);
        let pane = stack()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(self.toolbar(width, window, cx));
        if self.mapping() {
            return pane.child(self.treemap(window, cx));
        }
        pane.child(self.header(cols))
            .when_else(
                self.rows.is_empty(),
                |s| {
                    s.child(
                        stack()
                            .flex_1()
                            .items_center()
                            .justify_center()
                            .gap(px(9.))
                            .child(icon("folder-search", 28., c.muted))
                            .child(semibold().text_size(px(16.)).child(if self.searching {
                                "Searching…"
                            } else if !self.query.is_empty() {
                                "No matches"
                            } else if self.view == ViewMode::Largest {
                                "No files found"
                            } else {
                                "This folder is empty"
                            }))
                            .when(!self.query.is_empty() && !self.searching, |s| {
                                s.child(
                                    button("reset", "Clear search", c.secondary)
                                        .outline()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.clear(cx);
                                            this.search(cx);
                                            cx.notify();
                                        })),
                                )
                            }),
                    )
                },
                |s| {
                    s.child(
                        uniform_list(
                            if self.flat() { "results" } else { "tree" },
                            self.rows.len(),
                            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                                range.map(|i| this.row(i, cols, cx)).collect()
                            }),
                        )
                        .track_scroll(self.scroll.clone())
                        .with_decoration(scrollbar::Scrollbar(cx.weak_entity(), c))
                        .flex_1()
                        .min_h_0()
                        .w_full(),
                    )
                },
            )
            .when_some(self.chosen(), |s, id| {
                s.child(enter("selection-in", self.selection(id, cx)))
            })
    }
}
