use gpui::{prelude::*, *};
use rust_embed::RustEmbed;
use std::borrow::Cow;

#[derive(RustEmbed)]
#[folder = "assets/icons/"]
pub struct Assets;

pub fn logo(size: f32, colors: &crate::theme::Colors) -> Div {
    div()
        .flex()
        .items_center()
        .justify_center()
        .size(px(size))
        .flex_none()
        .rounded(px(size * 0.25))
        .bg(rgb(colors.primary.fill))
        .child(icon("tree-palm", size * 0.75, colors.primary.foreground))
}

impl AssetSource for Assets {
    fn list(&self, _: &str) -> anyhow::Result<Vec<SharedString>> {
        Ok(Self::iter().map(|s| s.into_owned().into()).collect())
    }

    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        Ok(Self::get(&format!("{path}.svg")).map(|file| file.data))
    }
}

pub fn icon(name: &'static str, size: f32, color: u32) -> Svg {
    svg()
        .path(name)
        .size(px(size))
        .flex_none()
        .text_color(rgb(color))
}

pub fn file_icon(name: &str) -> &'static str {
    let Some((_, extension)) = name.rsplit_once('.') else {
        return "file";
    };
    match extension.to_ascii_lowercase().as_str() {
        "7z" | "zip" | "rar" | "tar" | "gz" => "file-archive",
        "png" | "jpg" | "jpeg" | "gif" | "svg" | "webp" | "bmp" => "file-image",
        "mp4" | "mov" | "mkv" | "avi" | "webm" => "file-video",
        "mp3" | "wav" | "ogg" | "flac" => "file-music",
        "json" | "js" | "ts" | "rs" | "py" | "html" | "css" | "toml" => "file-code",
        "md" | "txt" | "pdf" | "doc" | "docx" | "log" => "file-text",
        _ => "file",
    }
}
