//! The chart and its hit test share the same bounded, three-level layout.
use super::*;
use crate::{index::bytes, shadcn::*};
use gpui_component::plot::shape::{Arc as Ring, ArcData};
use std::{cell::Cell, f32::consts::TAU, rc::Rc};

pub const BRANCHES: usize = 6;
const RADII: [(f32, f32); 3] = [(0.55, 0.768), (0.786, 0.908), (0.925, 1.)];

#[derive(Clone, Copy)]
struct Slice {
    id: Option<Id>,
    start: f32,
    end: f32,
    level: usize,
    color: usize,
}

fn layout(index: &Index) -> Vec<Slice> {
    let mut slices = Vec::new();
    let total = index.node(0).bytes;
    if total == 0 {
        return slices;
    }
    let mut parents = vec![Slice {
        id: Some(0),
        start: 0.,
        end: TAU,
        level: 0,
        color: 0,
    }];
    while let Some(parent) = parents.pop() {
        let id = parent.id.unwrap();
        let mut start = parent.start;
        let children = index.children(id);
        if children.is_empty() {
            continue;
        }
        // Children are already size-sorted. Stop below the display resolution,
        // merging the tail so every byte is still represented.
        for (rank, &child) in children.iter().enumerate() {
            let span = TAU * (index.node(child).bytes as f64 / total as f64) as f32;
            let group = if id == 0 {
                rank >= BRANCHES
            } else {
                span < 0.028 || rank >= 32
            };
            let end = if group {
                parent.end
            } else {
                (start + span).min(parent.end)
            };
            if end - start > 0.0001 {
                let slice = Slice {
                    id: (!group).then_some(child),
                    start,
                    end,
                    level: parent.level,
                    color: if id == 0 { rank } else { parent.color },
                };
                slices.push(slice);
                if !group && parent.level < 2 && span >= 0.028 && index.node(child).dir {
                    parents.push(Slice {
                        level: parent.level + 1,
                        ..slice
                    });
                }
            }
            if group {
                break;
            }
            start = end;
        }
    }
    slices
}

fn hit(slices: &[Slice], center: Point<Pixels>, pos: Point<Pixels>, radius: f32) -> Option<Id> {
    let x = f32::from(pos.x - center.x);
    let y = f32::from(pos.y - center.y);
    let r = x.hypot(y) / radius;
    let angle = x.atan2(-y).rem_euclid(TAU);
    let level = RADII.iter().position(|&(a, b)| r >= a && r <= b)?;
    slices
        .iter()
        .find(|s| s.level == level && s.start <= angle && angle < s.end)?
        .id
}

fn paint(
    bounds: Bounds<Pixels>,
    slices: &[Slice],
    track: u32,
    palette: &[u32],
    active: Option<Id>,
    window: &mut Window,
) {
    let r = f32::from(bounds.size.width) * 0.5;
    let ring = Ring::new();
    let draw = |level: usize, from: f32, to: f32, color: Hsla, window: &mut Window| {
        let (a, b) = RADII[level];
        let gap = if to - from > TAU - 0.001 {
            0.0001
        } else {
            (2.2 / (r * b)).min((to - from) * 0.22)
        };
        ring.paint(
            &ArcData {
                data: &(),
                index: level,
                value: to - from,
                start_angle: from + gap * 0.5,
                end_angle: to - gap * 0.5,
                pad_angle: 0.,
            },
            color,
            Some(a * r),
            Some(b * r),
            &bounds,
            window,
        );
    };
    for level in 0..3 {
        draw(level, 0., TAU, rgb(track).into(), window);
    }
    for s in slices {
        let mut color: Hsla = rgb(palette[s.color]).into();
        color.a = if active.is_some() && active == s.id {
            1.
        } else if active.is_some() {
            0.36
        } else {
            [1., 0.76, 0.5][s.level]
        };
        draw(s.level, s.start, s.end, color, window);
    }
}

impl Tree {
    pub fn scan_rings(&self) -> Div {
        let c = self.colors;
        let elapsed = self.started.elapsed().as_secs_f32();
        line()
            .relative()
            .size(px(112.))
            .justify_center()
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        let rings = [0, 1, 2].map(|level| {
                            let start = (elapsed * [2.6, 1.75, 1.2][level]) % TAU;
                            Slice {
                                id: None,
                                start,
                                end: start + [3.9, 2.85, 2.4][level],
                                level,
                                color: level,
                            }
                        });
                        paint(
                            bounds,
                            &rings,
                            c.track,
                            &[c.accent, c.secondary, c.muted],
                            None,
                            window,
                        );
                    },
                )
                .absolute()
                .inset_0()
                .size_full(),
            )
            .child(crate::icons::logo(36., c))
    }

    pub fn highlight(&mut self, id: Option<Id>, cx: &mut Context<Self>) {
        if self.hovered != id {
            self.hovered = id;
            cx.notify();
        }
    }

    pub fn sunburst(&self, diameter: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.colors;
        let active = self.hovered;
        let id = active.unwrap_or(0);
        let label = if id == 0 {
            "Total size".into()
        } else {
            self.index.name(id).to_owned()
        };
        let size = bytes(self.index.node(id).bytes);
        let (amount, unit) = size.split_once(' ').unwrap();
        let slices = Rc::new(layout(&self.index));
        let center = Rc::new(Cell::new(Point::default()));
        let find = {
            let center = center.clone();
            let slices = slices.clone();
            move |pos| hit(&slices, center.get(), pos, diameter * 0.5)
        };
        let select = find.clone();
        let font = (diameter * 0.117).min(31.);
        line()
            .id("sunburst")
            .relative()
            .justify_center()
            .size(px(diameter))
            .flex_none()
            .when(active.is_some(), |s| s.cursor_pointer())
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                this.highlight(find(event.position), cx);
            }))
            .on_hover(cx.listener(|this, inside: &bool, _, cx| {
                if !inside {
                    this.highlight(None, cx);
                }
            }))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if let Some(target) = select(event.position()) {
                    this.focus.focus(window);
                    this.reveal(target, cx);
                }
            }))
            .child(
                canvas(
                    move |bounds, _, _| center.set(bounds.center()),
                    move |bounds, _, window, _| {
                        paint(bounds, &slices, c.track, &c.storage, active, window)
                    },
                )
                .absolute()
                .inset_0()
                .size_full(),
            )
            .child(
                stack()
                    .items_center()
                    .w(px(diameter * 0.5))
                    .gap(px(2.))
                    .child(
                        div()
                            .truncate()
                            .max_w_full()
                            .text_color(rgb(c.muted))
                            .text_size(px(12.))
                            .child(label),
                    )
                    .child(
                        line()
                            .items_baseline()
                            .gap(px(4.))
                            .child(
                                semibold()
                                    .text_size(px(if amount.len() > 5 { font * 0.8 } else { font }))
                                    .line_height(px(font * 1.2))
                                    .child(amount.to_owned()),
                            )
                            .child(
                                semibold()
                                    .text_size(px(font * 0.5))
                                    .text_color(rgb(c.secondary))
                                    .child(unit.to_owned()),
                            ),
                    ),
            )
            .with_animation(
                "map-enter",
                Animation::new(Duration::from_millis(320)).with_easing(ease_out_quint()),
                |s, t| s.opacity(t),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{Index, hit, layout, point, px};
    #[test]
    fn empty_and_grouped_segments_do_not_select_arbitrary_items() {
        let mut tree = Index::new("C:\\".into());
        assert!(layout(&tree).is_empty());
        for i in 0..40 {
            tree.add(0, &i.to_string(), false, 1);
        }
        tree.finish();
        let slices = layout(&tree);
        assert_eq!(slices.len(), super::BRANCHES + 1);
        assert_eq!(slices.last().unwrap().end, super::TAU);
        assert_eq!(
            hit(
                &slices,
                point(px(0.), px(0.)),
                point(px(-64.), px(0.)),
                100.
            ),
            None
        );
    }
    #[test]
    fn groups_tiny_siblings_and_hits_the_right_depth() {
        let mut tree = Index::new("C:\\".into());
        let a = tree.add(0, "folder", true, 0);
        tree.add(0, "file", false, 1000);
        let child = tree.add(a, "child", false, 1500);
        for i in 0..500 {
            tree.add(a, &i.to_string(), false, 1);
        }
        tree.finish();
        let slices = layout(&tree);
        assert_eq!(slices.len(), 4);
        let at = |x| hit(&slices, point(px(0.), px(0.)), point(px(x), px(0.)), 100.);
        assert_eq!(at(65.), Some(a));
        assert_eq!(at(87.), Some(child));
        assert_eq!(at(0.), None);
        assert_eq!(at(97.), None);
        assert_eq!(at(-60.), Some(2));
    }
}
