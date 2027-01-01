use gpui::WindowAppearance;
use windows_registry::CURRENT_USER;

const KEY: &str = r"Software\Tree\Preferences";

pub fn preference(name: &str, default: bool) -> bool {
    CURRENT_USER
        .open(KEY)
        .and_then(|key| key.get_u32(name))
        .map(|v| v != 0)
        .unwrap_or(default)
}

pub fn set_preference(name: &str, value: bool) -> windows_registry::Result<()> {
    CURRENT_USER.create(KEY)?.set_u32(name, value as u32)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Theme {
    System,
    Light,
    Dark,
}

impl Theme {
    pub const OPTIONS: [Self; 3] = [Self::System, Self::Light, Self::Dark];

    pub fn label(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Light => "Light",
            Self::Dark => "Dark",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Self::System => "monitor",
            Self::Light => "sun",
            Self::Dark => "moon",
        }
    }

    pub fn load() -> Self {
        let value = CURRENT_USER
            .open(KEY)
            .and_then(|key| key.get_string("Theme"))
            .ok();
        Self::OPTIONS
            .into_iter()
            .find(|mode| Some(mode.label()) == value.as_deref())
            .unwrap_or(Self::System)
    }

    pub fn save(self) -> windows_registry::Result<()> {
        CURRENT_USER.create(KEY)?.set_string("Theme", self.label())
    }

    pub fn colors(self, system: WindowAppearance) -> &'static Colors {
        match self {
            Self::System
                if matches!(
                    system,
                    WindowAppearance::Dark | WindowAppearance::VibrantDark
                ) =>
            {
                &DARK
            }
            Self::Dark => &DARK,
            _ => &LIGHT,
        }
    }
}

pub struct Colors {
    pub bg: u32,
    pub surface: u32,
    pub popup: u32,
    pub text: u32,
    pub secondary: u32,
    pub muted: u32,
    pub border: u32,
    pub outline: u32,
    pub hover: u32,
    pub selected: u32,
    pub accent: u32,
    pub link: u32,
    pub danger: u32,
    pub good: u32,
    pub primary: ButtonColors,
    pub destructive: ButtonColors,
    pub search: u32,
    pub text_selection: u32,
    pub scrim: u32,
    pub track: u32,
    pub thumb: u32,
    // Shared by the storage map, its legend and the usage bars.
    // The last color represents the combined "Other items" group.
    pub storage: [u32; 7],
    pub branch_ink: [u32; 7],
}

pub struct ButtonColors {
    pub fill: u32,
    pub hover: u32,
    pub foreground: u32,
}

impl Colors {
    pub fn install(&self, cx: &mut gpui::App) {
        use gpui::rgb;
        use gpui_component::{Theme as Kit, ThemeMode};
        Kit::change(
            if self.bg == DARK.bg {
                ThemeMode::Dark
            } else {
                ThemeMode::Light
            },
            None,
            cx,
        );
        let t = Kit::global_mut(cx);
        t.font_family = "Segoe UI".into();
        t.radius = gpui::px(7.);
        t.background = rgb(self.bg).into();
        t.foreground = rgb(self.text).into();
        t.border = rgb(self.outline).into();
        t.primary = rgb(self.primary.fill).into();
        t.primary_hover = rgb(self.primary.hover).into();
        t.primary_active = t.primary_hover;
        t.primary_foreground = rgb(self.primary.foreground).into();
        t.secondary = rgb(self.surface).into();
        t.secondary_hover = rgb(self.hover).into();
        t.secondary_active = rgb(self.selected).into();
        t.secondary_foreground = rgb(self.secondary).into();
        t.danger = rgb(self.destructive.fill).into();
        t.danger_hover = rgb(self.destructive.hover).into();
        t.danger_active = t.danger_hover;
        t.danger_foreground = rgb(self.destructive.foreground).into();
        t.accent = rgb(self.hover).into();
        t.accent_foreground = t.foreground;
        t.muted = rgb(self.surface).into();
        t.muted_foreground = rgb(self.muted).into();
        t.popover = rgb(self.popup).into();
        t.popover_foreground = t.foreground;
        t.ring = rgb(self.accent).into();
        t.caret = t.ring;
        t.link = rgb(self.link).into();
        t.selection = rgb(self.text_selection).into();
        t.switch = rgb(self.muted).into();
        t.switch_thumb = t.primary_foreground;
    }
}

const DELETE: ButtonColors = ButtonColors {
    fill: 0xc62632,
    hover: 0xae1926,
    foreground: 0xffffff,
};

const LIGHT: Colors = Colors {
    bg: 0xffffff,
    surface: 0xfafafa,
    popup: 0xffffff,
    text: 0x0a0a0a,
    secondary: 0x404040,
    muted: 0x636363,
    border: 0xe5e5e5,
    outline: 0xd4d4d4,
    hover: 0xf5f5f5,
    selected: 0xe8e8e8,
    accent: 0x171717,
    link: 0x262626,
    danger: 0xb91c1c,
    good: 0x404040,
    search: 0xffffff,
    text_selection: 0xd4d4d4,
    scrim: 0x00000055,
    track: 0xeeeeee,
    thumb: 0xb0b0b0,
    primary: ButtonColors {
        fill: 0x171717,
        hover: 0x333333,
        foreground: 0xfafafa,
    },
    destructive: DELETE,
    storage: [
        0x4177ea, 0x009584, 0xc66f08, 0x9261e9, 0xe45272, 0x74921c, 0x7786a2,
    ],
    branch_ink: [
        0x262626, 0x656565, 0x454545, 0x727272, 0x505050, 0x696969, 0x767676,
    ],
};

const DARK: Colors = Colors {
    bg: 0x0a0a0a,
    surface: 0x171717,
    popup: 0x1c1c1c,
    text: 0xfafafa,
    secondary: 0xd4d4d4,
    muted: 0xa3a3a3,
    border: 0x292929,
    outline: 0x404040,
    hover: 0x242424,
    selected: 0x303030,
    accent: 0xf5f5f5,
    link: 0xe5e5e5,
    danger: 0xff8585,
    good: 0xd4d4d4,
    search: 0x171717,
    text_selection: 0x484848,
    scrim: 0x000000a6,
    track: 0x262626,
    thumb: 0x525252,
    primary: ButtonColors {
        fill: 0xe5e5e5,
        hover: 0xcfcfcf,
        foreground: 0x171717,
    },
    destructive: DELETE,
    storage: [
        0x689cff, 0x39ceaf, 0xf9b657, 0xb491ff, 0xff7796, 0xb3d967, 0x94a3b8,
    ],
    branch_ink: [
        0xe5e5e5, 0xaaaaaa, 0xcacaca, 0x999999, 0xbcbcbc, 0xa3a3a3, 0x969696,
    ],
};

#[cfg(test)]
mod tests {
    use super::*;
    fn luminance(rgb: u32) -> f64 {
        let channel = |shift: u32| {
            let s = f64::from((rgb >> shift) & 255) / 255.;
            if s <= 0.04045 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            }
        };
        channel(16) * 0.2126 + channel(8) * 0.7152 + channel(0) * 0.0722
    }

    #[test]
    fn storage_bars_are_distinct_and_visible_on_both_tracks() {
        for c in [&LIGHT, &DARK] {
            for (i, &color) in c.storage.iter().enumerate() {
                assert!(!c.storage[..i].contains(&color));
                for track in [c.track, c.bg] {
                    let (a, b) = (luminance(color), luminance(track));
                    assert!(
                        (a.max(b) + 0.05) / (a.min(b) + 0.05) >= 3.,
                        "{color:06x} on {track:06x}"
                    );
                }
            }
        }
    }

    #[test]
    fn icons_stay_visible_on_selected_rows() {
        for c in [&LIGHT, &DARK] {
            for bg in [c.bg, c.surface, c.hover, c.selected] {
                for fg in c.branch_ink.into_iter().chain([c.accent, c.good]) {
                    let (a, b) = (luminance(fg), luminance(bg));
                    assert!(
                        (a.max(b) + 0.05) / (a.min(b) + 0.05) >= 3.,
                        "{fg:06x} on {bg:06x}"
                    );
                }
            }
        }
    }

    #[test]
    fn readable_text_in_both_palettes() {
        let check = |fg, bg| {
            let a = luminance(fg);
            let b = luminance(bg);
            let ratio = (a.max(b) + 0.05) / (a.min(b) + 0.05);
            assert!(ratio >= 4.5, "{fg:06x} on {bg:06x} has contrast {ratio:.2}");
        };
        for c in [&LIGHT, &DARK] {
            for bg in [c.bg, c.surface, c.popup, c.hover, c.search, c.selected] {
                for fg in [c.text, c.secondary, c.muted] {
                    check(fg, bg);
                }
            }
            for button in [&c.primary, &c.destructive] {
                check(button.foreground, button.fill);
                check(button.foreground, button.hover);
            }
            check(c.text, c.text_selection);
            check(c.link, c.surface);
            check(c.danger, c.surface);
        }
    }

    #[test]
    fn system_tracks_windows_but_explicit_themes_stay_fixed() {
        use WindowAppearance::*;
        for os in [Light, VibrantLight, Dark, VibrantDark] {
            assert_eq!(Theme::Light.colors(os).bg, LIGHT.bg);
            assert_eq!(Theme::Dark.colors(os).bg, DARK.bg);
            assert_eq!(
                Theme::System.colors(os).bg,
                if matches!(os, Light | VibrantLight) {
                    LIGHT.bg
                } else {
                    DARK.bg
                }
            );
        }
    }
}
