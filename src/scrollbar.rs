use super::*;

pub struct Scrollbar(pub WeakEntity<Tree>, pub &'static theme::Colors);

pub struct Drag {
    origin: Pixels,
    scale: f32,
    max: Pixels,
}

impl Tree {
    fn drag_to(&mut self, y: Pixels, cx: &mut Context<Self>) {
        if let Some(drag) = &self.drag {
            let offset = ((y - drag.origin) * drag.scale).clamp(px(0.), drag.max);
            self.scroll
                .0
                .borrow()
                .base_handle
                .set_offset(point(px(0.), -offset));
            cx.notify();
        }
    }

    pub fn drag_scroll(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if event.pressed_button == Some(MouseButton::Left) {
            self.drag_to(event.position.y, cx);
        } else {
            self.drag = None;
        }
    }
}

impl UniformListDecoration for Scrollbar {
    fn compute(
        &self,
        _: std::ops::Range<usize>,
        bounds: Bounds<Pixels>,
        offset: Point<Pixels>,
        height: Pixels,
        count: usize,
        _: &mut Window,
        _: &mut App,
    ) -> AnyElement {
        let view = bounds.size.height;
        let content = height * count;
        if view >= content || view <= px(30.) {
            return div().into_any_element();
        }
        let thumb = (view * (view / content)).max(px(30.));
        let max = content - view;
        let scale = max / (view - thumb);
        let top = -offset.y / scale;
        let start = bounds.top() - offset.y;
        let owner = self.0.clone();
        // Decorations use the scrolled list origin, so counteract its vertical offset.
        div()
            .size_full()
            .relative()
            .child(
                div()
                    .id("track")
                    .absolute()
                    .occlude()
                    .top(-offset.y)
                    .right_0()
                    .w(px(13.))
                    .h(view)
                    .on_mouse_down(MouseButton::Left, move |event, _, cx| {
                        let y = event.position.y;
                        let pos = y - start - top;
                        let grab = if pos >= px(0.) && pos <= thumb {
                            pos
                        } else {
                            thumb / 2.
                        };
                        let _ = owner.update(cx, |this, cx| {
                            this.drag = Some(Drag {
                                origin: start + grab,
                                scale,
                                max,
                            });
                            this.drag_to(y, cx);
                        });
                        cx.stop_propagation();
                    })
                    .child(
                        div()
                            .id("thumb")
                            .absolute()
                            .top(top)
                            .right(px(3.))
                            .w(px(6.))
                            .h(thumb)
                            .rounded_full()
                            .bg(rgb(self.1.thumb))
                            .hover(|s| s.bg(rgb(self.1.muted))),
                    ),
            )
            .into_any_element()
    }
}
