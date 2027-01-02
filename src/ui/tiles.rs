use super::*;
use crate::treemap::{self, Tile};

const PATH_HEIGHT: f32 = 40.;
const MARGIN: f32 = 16.;

impl Tree {
    fn visible_tiles(&self, window: &Window) -> Vec<Tile> {
        let size = window.viewport_size();
        let width = f32::from(size.width);
        let sidebar = if self.sidebar {
            sidebar_width(width)
        } else {
            0.
        };
        let chrome = TITLE_HEIGHT + STATUS_HEIGHT + TOOLS_HEIGHT + PATH_HEIGHT + SELECTION_HEIGHT;
        treemap::layout(
            &self.index,
            self.map_root,
            width - sidebar - MARGIN * 2.,
            f32::from(size.height) - chrome - MARGIN * 2.,
        )
    }

    pub(super) fn open_map(&mut self, id: Id, cx: &mut Context<Self>) {
        if !self.index.node(id).dir {
            self.reveal(id, cx);
            return;
        }
        self.map_root = id;
        self.map_selection = None;
        self.map_hover = None;
        self.hovered = None;
        self.notice = None;
        cx.notify();
    }

    pub(crate) fn map_key(&mut self, k: &Keystroke, window: &mut Window, cx: &mut Context<Self>) {
        match k.key.as_str() {
            "backspace" | "left" => self.open_map(self.index.node(self.map_root).parent, cx),
            "enter" | "right" => {
                if let Some(id) = self.map_selection {
                    self.open_map(id, cx);
                }
            }
            "up" | "down" => {
                let tiles = self.visible_tiles(window);
                let ids: Vec<_> = tiles
                    .iter()
                    .filter(|t| t.grouped == 0)
                    .map(|t| t.id)
                    .collect();
                let next = match ids.iter().position(|&id| Some(id) == self.map_selection) {
                    None => 0,
                    Some(i) if k.key == "up" => i.saturating_sub(1),
                    Some(i) => (i + 1).min(ids.len().saturating_sub(1)),
                };
                self.map_selection = ids.get(next).copied();
            }
            "delete" => self.ask(
                if k.modifiers.shift {
                    Mode::Permanent
                } else {
                    Mode::Recycle
                },
                window,
                cx,
            ),
            _ => {}
        }
    }

    fn map_path(&self, cx: &mut Context<Self>) -> Div {
        let c = self.colors;
        let current = self.map_root;
        let parent = self.index.node(current).parent;
        let mut crumbs = vec![current];
        if current != 0 {
            if parent != 0 {
                crumbs.push(parent);
            }
            crumbs.push(0);
        }
        line()
            .flex_none()
            .h(px(PATH_HEIGHT))
            .px(px(18.))
            .gap(px(5.))
            .border_y_1()
            .border_color(rgb(c.border))
            .bg(rgb(c.surface))
            .child(
                tool("map-up", "chevron-left", "Up one level · Backspace")
                    .disabled(current == 0)
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.focus.focus(w);
                        this.open_map(parent, cx);
                    })),
            )
            .child(
                line()
                    .min_w_0()
                    .flex_1()
                    .overflow_hidden()
                    .gap(px(3.))
                    .children(crumbs.into_iter().rev().map(|id| {
                        let label = if id == 0 {
                            self.root
                                .file_name()
                                .map(|s| s.to_string_lossy().into_owned())
                                .unwrap_or_else(|| self.root.display().to_string())
                        } else {
                            self.index.name(id).to_owned()
                        };
                        let path = self.index.path(id).display().to_string();
                        line()
                            .min_w_0()
                            .gap(px(3.))
                            .when(id != 0, |s| s.child(icon("chevron-right", 13., c.muted)))
                            .when(
                                id == parent && id != 0 && self.index.node(id).parent != 0,
                                |s| s.child("…").child(icon("chevron-right", 13., c.muted)),
                            )
                            .child(
                                line()
                                    .id(("crumb", id as usize))
                                    .min_w_0()
                                    .gap(px(6.))
                                    .px(px(6.))
                                    .h(px(27.))
                                    .rounded(px(6.))
                                    .tooltip(move |w, cx| Tooltip::new(path.clone()).build(w, cx))
                                    .when(id == 0, |s| {
                                        s.child(icon(
                                            if scan::is_drive(&self.root) {
                                                "hard-drive"
                                            } else {
                                                "folder-open"
                                            },
                                            16.,
                                            c.secondary,
                                        ))
                                    })
                                    .when_else(
                                        id != current,
                                        |s| {
                                            s.text_color(rgb(c.muted))
                                                .cursor_pointer()
                                                .hover(move |s| s.bg(rgb(c.track)))
                                                .on_click(cx.listener(move |this, _, w, cx| {
                                                    this.focus.focus(w);
                                                    this.open_map(id, cx);
                                                }))
                                        },
                                        |s| s.font_weight(FontWeight::SEMIBOLD),
                                    )
                                    .child(div().min_w_0().truncate().child(label)),
                            )
                    })),
            )
            .child(
                semibold()
                    .text_size(px(12.5))
                    .flex_none()
                    .child(bytes(self.index.node(current).bytes)),
            )
    }

    fn map_tile(&self, tile: Tile, cx: &mut Context<Self>) -> Stateful<Div> {
        let c = self.colors;
        let id = tile.id;
        let dir = self.index.node(id).dir;
        let grouped = tile.grouped > 0;
        let name = self.tile_name(tile);
        let size = bytes(tile.bytes);
        let pct = self.tile_percent(tile);
        let action = if grouped {
            "Click to show in tree"
        } else if dir {
            "Double-click to open"
        } else {
            "Double-click to reveal in tree"
        };
        let hint = format!("{name}  ·  {size}  ·  {pct}  ·  {action}");
        let glyph = if grouped {
            "list-tree"
        } else if dir {
            "folder"
        } else {
            file_icon(&name)
        };
        let r = tile.bounds;
        let selected = !grouped && self.map_selection == Some(id);
        let tint = Hsla::from(rgb(c.storage[if grouped {
            BRANCHES
        } else {
            tile.branch % BRANCHES
        }]));
        let strength = if tile.frame {
            0.14
        } else if grouped {
            0.18
        } else {
            [0.35, 0.23, 0.29, 0.19][tile.rank % 4]
        };
        let base = Hsla::from(rgb(c.bg));
        let fill = base.blend(tint.opacity(strength));
        let edge = if selected {
            rgb(c.accent).into()
        } else if self.hovered == Some(id) {
            tint
        } else {
            tint.opacity(0.19)
        };
        let roomy = r.w >= 156. && r.h >= 100.;
        let compact = r.w < 102. || r.h < 52.;
        let name = if grouped && r.w < 138. {
            format!("+{}", count(tile.grouped as u64))
        } else {
            name
        };
        let pad = if compact {
            5.
        } else if tile.frame || !roomy {
            9.
        } else {
            13.
        };
        stack()
            .id((if grouped { "group" } else { "tile" }, id as usize))
            .absolute()
            .left(px(r.x))
            .top(px(r.y))
            .w(px(r.w))
            .h(px(r.h))
            .occlude()
            .overflow_hidden()
            .cursor_pointer()
            .rounded(px(if tile.nested || compact { 5. } else { 9. }))
            .border_2()
            .border_color(edge)
            .bg(fill)
            .hover(move |s| {
                s.bg(base.blend(tint.opacity(strength + 0.075)))
                    .border_color(if selected { edge } else { tint })
            })
            .on_hover(cx.listener(move |this, inside: &bool, _, cx| {
                if *inside || this.map_hover == Some(id) {
                    this.map_hover = inside.then_some(id);
                    cx.notify();
                }
            }))
            .when(self.map_selection.is_some(), |s| {
                s.tooltip(move |w, cx| Tooltip::new(hint.clone()).build(w, cx))
            })
            .on_click(cx.listener(move |this, event: &ClickEvent, w, cx| {
                this.focus.focus(w);
                this.notice = None;
                if grouped {
                    this.reveal(id, cx);
                } else if event.click_count() == 2 && this.map_selection == Some(id) {
                    this.open_map(id, cx);
                } else {
                    this.map_selection = Some(id);
                    cx.notify();
                }
            }))
            .when(r.w > 37. && r.h > 20., |s| {
                s.px(px(pad))
                    .pt(px(if tile.frame {
                        0.
                    } else {
                        pad.min((r.h - 20.) / 2.)
                    }))
                    .child(
                        line()
                            .w_full()
                            .gap(px(6.))
                            .flex_none()
                            .h(px(if tile.frame {
                                treemap::HEADER - 3.
                            } else if roomy {
                                21.
                            } else {
                                17.
                            }))
                            .when(r.w >= 88. && r.h >= 31., |s| {
                                s.child(icon(glyph, if roomy { 16. } else { 14. }, c.text))
                            })
                            .child(
                                semibold()
                                    .min_w_0()
                                    .truncate()
                                    .flex_1()
                                    .text_size(px(if compact {
                                        11.5
                                    } else if roomy {
                                        14.
                                    } else {
                                        12.5
                                    }))
                                    .child(name),
                            )
                            .when(tile.frame, |s| {
                                s.child(div().text_size(px(12.)).flex_none().child(size.clone()))
                            }),
                    )
                    .when(!tile.frame && r.h >= 51. && r.w >= 77., |s| {
                        s.child(
                            line()
                                .gap(px(7.))
                                .mt(px(if roomy { 6. } else { 2. }))
                                .text_size(px(if roomy { 13. } else { 11.5 }))
                                .child(div().truncate().child(size))
                                .when(roomy, |s| s.child("·").child(pct)),
                        )
                    })
            })
    }

    fn tile_name(&self, tile: Tile) -> String {
        if tile.grouped == 0 {
            self.index.name(tile.id).to_owned()
        } else {
            format!("{} other items", count(tile.grouped as u64))
        }
    }

    fn tile_percent(&self, tile: Tile) -> String {
        let share = 100. * tile.bytes as f64 / self.index.node(self.map_root).bytes.max(1) as f64;
        if share < 0.1 {
            "<0.1%".into()
        } else {
            format!("{share:.1}%")
        }
    }

    fn map_footer(&self, tiles: &[Tile], cx: &mut Context<Self>) -> Div {
        if let Some(id) = self.map_selection {
            return self.selection(id, cx);
        }
        let c = self.colors;
        let footer = line()
            .h(px(SELECTION_HEIGHT))
            .flex_none()
            .gap(px(9.))
            .px(px(20.))
            .border_t_1()
            .border_color(rgb(c.border))
            .text_color(rgb(c.muted))
            .text_size(px(12.));
        if let Some(&tile) = tiles.iter().find(|t| self.map_hover == Some(t.id)) {
            let glyph = if tile.grouped > 0 {
                "list-tree"
            } else if self.index.node(tile.id).dir {
                "folder"
            } else {
                file_icon(self.index.name(tile.id))
            };
            footer
                .child(icon(glyph, 16., c.secondary))
                .child(
                    semibold()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(rgb(c.text))
                        .child(self.tile_name(tile)),
                )
                .when(tile.grouped > 0, |s| s.child("Click to show in tree"))
                .child(semibold().text_color(rgb(c.text)).child(bytes(tile.bytes)))
                .child(self.tile_percent(tile))
        } else {
            footer
                .child(icon("info", 15., c.muted))
                .child(div().truncate().child(
                "Area shows size. Click to select, double-click to open a folder or reveal a file.",
            ))
        }
    }

    pub(super) fn treemap(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let c = self.colors;
        let tiles = self.visible_tiles(window);
        let empty = tiles.is_empty();
        let footer = self.map_footer(&tiles, cx);
        let map = div()
            .relative()
            .flex_1()
            .min_h_0()
            .m(px(MARGIN))
            .overflow_hidden()
            .children(tiles.into_iter().map(|tile| self.map_tile(tile, cx)))
            .when(empty, |s| {
                s.flex().items_center().justify_center().child(
                    stack()
                        .items_center()
                        .gap(px(10.))
                        .child(icon("folder-open", 28., c.muted))
                        .child(semibold().text_size(px(16.)).child("No space used"))
                        .child(
                            div()
                                .text_color(rgb(c.muted))
                                .child("Zero-byte items are visible in Tree view."),
                        )
                        .child(
                            button("empty-tree", "Tree view", c.secondary)
                                .outline()
                                .on_click(cx.listener(|this, _, w, cx| {
                                    this.focus.focus(w);
                                    this.change_view(ViewMode::Tree, cx);
                                })),
                        ),
                )
            });
        stack()
            .flex_1()
            .min_h_0()
            .child(self.map_path(cx))
            .child(map)
            .child(footer)
    }
}
