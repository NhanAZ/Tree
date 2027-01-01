//! Native shadcn/ui primitives. Buttons, tooltips and theme state are GPUI Kit's.
//! Layout uses pixels so controls align with the virtual list at every DPI.
use crate::{icons::icon, theme::Colors};
use gpui::{prelude::*, *};
use gpui_component::{
    Icon,
    button::{Button, ButtonVariants},
};

pub fn line() -> Div {
    div().flex().items_center()
}

pub fn stack() -> Div {
    div().flex().flex_col()
}

pub fn semibold() -> Div {
    div().font_weight(FontWeight::SEMIBOLD)
}

pub fn separator(c: &Colors) -> Div {
    div().flex_none().bg(rgb(c.border)).h(px(1.)).w_full()
}

// Keep the label legible when Kit applies its generic hover tint.
pub fn button(id: &'static str, label: &'static str, foreground: u32) -> Button {
    Button::new(id)
        .h(px(34.))
        .px(px(13.))
        .rounded(px(7.))
        .cursor_pointer()
        .child(
            semibold()
                .text_color(rgb(foreground))
                .text_size(px(13.))
                .whitespace_nowrap()
                .child(label),
        )
}

pub fn tool(id: &'static str, glyph: &'static str, hint: &'static str) -> Button {
    Button::new(id)
        .ghost()
        .icon(Icon::default().path(glyph))
        .tooltip(hint)
        .cursor_pointer()
        .size(px(32.))
        .rounded(px(7.))
}

pub fn kbd(c: &Colors, key: &'static str) -> Div {
    line()
        .flex_none()
        .px(px(5.))
        .h(px(20.))
        .rounded(px(4.))
        .border_1()
        .border_color(rgb(c.border))
        .bg(rgb(c.surface))
        .text_color(rgb(c.muted))
        .text_size(px(11.))
        .child(key)
}

pub fn segment(
    c: &'static Colors,
    id: &'static str,
    glyph: &'static str,
    label: &'static str,
    active: bool,
) -> Stateful<Div> {
    line()
        .id(id)
        .flex_none()
        .h(px(30.))
        .rounded(px(6.))
        .px(px(10.))
        .gap(px(7.))
        .cursor_pointer()
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(12.5))
        .when_else(
            active,
            |s| s.bg(rgb(c.bg)).shadow_sm().text_color(rgb(c.text)),
            |s| {
                s.text_color(rgb(c.muted))
                    .hover(move |s| s.text_color(rgb(c.text)).bg(rgb(c.hover)))
            },
        )
        .child(icon(glyph, 15., if active { c.accent } else { c.muted }))
        .when(!label.is_empty(), |s| s.child(label))
}

pub fn enter(id: &'static str, panel: Div) -> impl IntoElement {
    panel.with_animation(
        id,
        Animation::new(std::time::Duration::from_millis(140)).with_easing(ease_out_quint()),
        |s, t| s.opacity(t).mt(px(6. * (1. - t))),
    )
}
