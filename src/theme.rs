//! Design tokens from `design/styles.css`. Night is the dark low-chroma tool
//! surface; Paper is the light counterpart. One cyan accent is reserved for
//! live and active state.

use std::sync::atomic::{AtomicU8, Ordering};

use gpui::{App, FontWeight, Hsla, Pixels, Window, px, rgb, rgba};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

const NIGHT: u8 = 0;
const PAPER: u8 = 1;

/// Paper is the default, including before settings are read.
static CURRENT: AtomicU8 = AtomicU8::new(PAPER);

/// The two named looks. Missing or unknown stored values open in Paper.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ThemeId {
    Night,
    #[default]
    Paper,
}

impl ThemeId {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Night => "night",
            Self::Paper => "paper",
        }
    }

    /// `"night"` is Night. `"paper"`, a missing value, and anything else are Paper.
    pub fn parse(value: &str) -> Self {
        match value {
            "night" => Self::Night,
            _ => Self::Paper,
        }
    }
}

impl Serialize for ThemeId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for ThemeId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        Ok(Self::parse(&value))
    }
}

struct Palette {
    bg: u32,
    surface: u32,
    surface_2: u32,
    surface_3: u32,
    line: u32,
    line_soft: u32,
    text: u32,
    text_2: u32,
    text_3: u32,
    accent: u32,
    accent_hover: u32,
    accent_dim: u32,
    accent_ink: u32,
    accent_wash: u32,
    accent_text: u32,
    link_hover: u32,
    ok: u32,
    ok_wash: u32,
    warn: u32,
    warn_text: u32,
    warn_wash: u32,
    danger: u32,
    danger_hover: u32,
    danger_ink: u32,
    danger_wash: u32,
    danger_text: u32,
    backdrop: u32,
    scrollbar_thumb_hover: u32,
}

/// Today's look, kept exactly: ThemeMode::Dark, accent_ink #04222A, cyan
/// translation #9BE6F0.
const NIGHT_PALETTE: Palette = Palette {
    bg: 0x0E1216,
    surface: 0x161B21,
    surface_2: 0x1D242B,
    surface_3: 0x242D36,
    line: 0x2A333C,
    line_soft: 0x202830,
    text: 0xE6EDF3,
    text_2: 0x9AA9B6,
    text_3: 0x8191A1,
    accent: 0x35C8D8,
    accent_hover: 0x4BD8E7,
    accent_dim: 0x1E7F8C,
    accent_ink: 0x04222A,
    accent_wash: 0x12323A,
    accent_text: 0x9BE6F0,
    link_hover: 0x6FE2EF,
    ok: 0x5FBF8B,
    ok_wash: 0x13301F,
    warn: 0xE3A84C,
    warn_text: 0xF0C987,
    warn_wash: 0x3A2C12,
    danger: 0xE8706A,
    danger_hover: 0xF08A85,
    danger_ink: 0x230B0A,
    danger_wash: 0x3A1B1A,
    danger_text: 0xF6A6A2,
    backdrop: 0x04070AAD,
    scrollbar_thumb_hover: 0x33404B,
};

const PAPER_PALETTE: Palette = Palette {
    bg: 0xF4F6F8,
    surface: 0xFFFFFF,
    surface_2: 0xEEF1F4,
    surface_3: 0xE4E9EE,
    line: 0xD0D7DE,
    line_soft: 0xE6EBEF,
    text: 0x1B232B,
    text_2: 0x4A5966,
    text_3: 0x4F5D6A,
    accent: 0x0E7490,
    accent_hover: 0x0C637A,
    accent_dim: 0x3D8A96,
    accent_ink: 0xFFFFFF,
    accent_wash: 0xE5F4F6,
    accent_text: 0x0B5F6C,
    link_hover: 0x0A5360,
    ok: 0x1B6B43,
    ok_wash: 0xE5F5EC,
    warn: 0x8A5A00,
    warn_text: 0x7A5200,
    warn_wash: 0xFBF3D9,
    danger: 0xC23B36,
    danger_hover: 0xA8322E,
    danger_ink: 0xFFFFFF,
    danger_wash: 0xFBEAEA,
    danger_text: 0x9B2C28,
    backdrop: 0x1B232B99,
    scrollbar_thumb_hover: 0xC5CED6,
};

pub fn current() -> ThemeId {
    match CURRENT.load(Ordering::Relaxed) {
        NIGHT => ThemeId::Night,
        _ => ThemeId::Paper,
    }
}

pub fn set_current(id: ThemeId) {
    CURRENT.store(
        match id {
            ThemeId::Night => NIGHT,
            ThemeId::Paper => PAPER,
        },
        Ordering::Relaxed,
    );
}

fn palette() -> &'static Palette {
    match current() {
        ThemeId::Night => &NIGHT_PALETTE,
        ThemeId::Paper => &PAPER_PALETTE,
    }
}

macro_rules! tokens {
    ($($name:ident;)*) => {
        $(
            #[inline]
            pub fn $name() -> Hsla {
                rgb(palette().$name).into()
            }
        )*
    };
}

tokens! {
    bg;
    surface;
    surface_2;
    surface_3;
    line;
    line_soft;
    text;
    text_2;
    text_3;
    accent;
    accent_hover;
    accent_dim;
    accent_ink;
    accent_wash;
    accent_text;
    link_hover;
    ok;
    ok_wash;
    warn;
    warn_text;
    warn_wash;
    danger;
    danger_hover;
    danger_ink;
    danger_wash;
    danger_text;
}

pub fn backdrop() -> Hsla {
    rgba(palette().backdrop).into()
}

pub fn toast_shadow() -> Hsla {
    rgba(0x00000066).into()
}

/// Light ink for empty and loading copy on the dark video well. Same as Night
/// `#9AA9B6` in both themes, so the copy stays readable on `#05080A`.
pub fn stage_muted() -> Hsla {
    rgb(0x9AA9B6).into()
}

// type scale
pub const T_HEAD: Pixels = px(21.);
pub const T_SMALL: Pixels = px(13.);
pub const T_CONTROL: Pixels = px(14.5);

// radii
pub const R_SM: Pixels = px(5.);
pub const R: Pixels = px(7.);
pub const R_LG: Pixels = px(10.);

pub const MONO: &str = "Menlo";

pub fn weight(w: f32) -> FontWeight {
    FontWeight(w)
}

/// Swap the token set, point gpui-component at Light or Dark, and redraw.
pub fn apply(id: ThemeId, window: Option<&mut Window>, cx: &mut App) {
    set_current(id);
    apply_component_theme_in(window, cx);
}

/// Point the gpui-component text inputs and scroll bars at the same tokens so
/// they read as part of this surface rather than a stock theme.
pub fn apply_component_theme(cx: &mut App) {
    apply_component_theme_in(None, cx);
}

fn apply_component_theme_in(window: Option<&mut Window>, cx: &mut App) {
    use gpui_component::scroll::ScrollbarShow;
    use gpui_component::theme::{Theme, ThemeMode};
    let mode = match current() {
        ThemeId::Night => ThemeMode::Dark,
        ThemeId::Paper => ThemeMode::Light,
    };
    Theme::change(mode, window, cx);
    let theme = Theme::global_mut(cx);
    theme.font_size = px(14.5);
    theme.mono_font_family = MONO.into();
    theme.radius = R;
    theme.radius_lg = R_LG;
    theme.shadow = false;
    // The design keeps scroll bars in view rather than following macOS's
    // show-while-scrolling setting.
    theme.scrollbar_show = ScrollbarShow::Always;
    let c = &mut theme.colors;
    c.background = surface();
    c.foreground = text();
    c.muted = surface_2();
    c.muted_foreground = text_3();
    c.input = line();
    c.border = line();
    c.ring = accent();
    c.caret = accent();
    c.selection = match current() {
        ThemeId::Night => Hsla {
            a: 0.55,
            ..accent_dim()
        },
        ThemeId::Paper => accent_wash(),
    };
    c.popover = surface_2();
    c.popover_foreground = text();
    c.scrollbar = gpui::transparent_black();
    c.scrollbar_thumb = surface_3();
    c.scrollbar_thumb_hover = rgb(palette().scrollbar_thumb_hover).into();
    c.accent = surface_3();
    c.accent_foreground = text();
    c.primary = accent();
    c.primary_foreground = accent_ink();
    // Named in both palettes even though gpui-component has no wash slots.
    let _ = (ok_wash(), warn_wash());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_or_unknown_theme_is_paper() {
        assert_eq!(ThemeId::default(), ThemeId::Paper);
        assert_eq!(ThemeId::parse(""), ThemeId::Paper);
        assert_eq!(ThemeId::parse("paper"), ThemeId::Paper);
        assert_eq!(ThemeId::parse("dark"), ThemeId::Paper);
        assert_eq!(ThemeId::parse("light"), ThemeId::Paper);
        assert_eq!(ThemeId::parse("system"), ThemeId::Paper);
        assert_eq!(ThemeId::parse("Night"), ThemeId::Paper);
        assert_eq!(ThemeId::parse("night"), ThemeId::Night);
    }

    #[test]
    fn theme_json_is_night_or_paper() {
        assert_eq!(serde_json::to_string(&ThemeId::Night).unwrap(), "\"night\"");
        assert_eq!(serde_json::to_string(&ThemeId::Paper).unwrap(), "\"paper\"");
        assert_eq!(
            serde_json::from_str::<ThemeId>("\"night\"").unwrap(),
            ThemeId::Night
        );
        assert_eq!(
            serde_json::from_str::<ThemeId>("\"paper\"").unwrap(),
            ThemeId::Paper
        );
        assert_eq!(
            serde_json::from_str::<ThemeId>("\"dark\"").unwrap(),
            ThemeId::Paper
        );
    }

    #[test]
    fn night_tokens_stay_as_they_are_today() {
        let n = &NIGHT_PALETTE;
        assert_eq!(n.bg, 0x0E1216);
        assert_eq!(n.surface, 0x161B21);
        assert_eq!(n.surface_2, 0x1D242B);
        assert_eq!(n.surface_3, 0x242D36);
        assert_eq!(n.line, 0x2A333C);
        assert_eq!(n.line_soft, 0x202830);
        assert_eq!(n.text, 0xE6EDF3);
        assert_eq!(n.text_2, 0x9AA9B6);
        assert_eq!(n.text_3, 0x8191A1);
        assert_eq!(n.accent, 0x35C8D8);
        assert_eq!(n.accent_hover, 0x4BD8E7);
        assert_eq!(n.accent_dim, 0x1E7F8C);
        assert_eq!(n.accent_ink, 0x04222A);
        assert_eq!(n.accent_wash, 0x12323A);
        assert_eq!(n.accent_text, 0x9BE6F0);
        assert_eq!(n.link_hover, 0x6FE2EF);
        assert_eq!(n.ok, 0x5FBF8B);
        assert_eq!(n.warn, 0xE3A84C);
        assert_eq!(n.warn_text, 0xF0C987);
        assert_eq!(n.danger, 0xE8706A);
        assert_eq!(n.danger_hover, 0xF08A85);
        assert_eq!(n.danger_ink, 0x230B0A);
        assert_eq!(n.danger_wash, 0x3A1B1A);
        assert_eq!(n.danger_text, 0xF6A6A2);
        assert_eq!(n.backdrop, 0x04070AAD);
        assert_eq!(n.scrollbar_thumb_hover, 0x33404B);
    }

    #[test]
    fn paper_tokens_match_the_owner_palette() {
        let p = &PAPER_PALETTE;
        assert_eq!(p.bg, 0xF4F6F8);
        assert_eq!(p.surface, 0xFFFFFF);
        assert_eq!(p.surface_2, 0xEEF1F4);
        assert_eq!(p.surface_3, 0xE4E9EE);
        assert_eq!(p.line, 0xD0D7DE);
        assert_eq!(p.line_soft, 0xE6EBEF);
        assert_eq!(p.text, 0x1B232B);
        assert_eq!(p.text_2, 0x4A5966);
        assert_eq!(p.text_3, 0x4F5D6A);
        assert_eq!(p.accent, 0x0E7490);
        assert_eq!(p.accent_hover, 0x0C637A);
        assert_eq!(p.accent_dim, 0x3D8A96);
        assert_eq!(p.accent_ink, 0xFFFFFF);
        assert_eq!(p.accent_wash, 0xE5F4F6);
        assert_eq!(p.accent_text, 0x0B5F6C);
        assert_eq!(p.link_hover, 0x0A5360);
        assert_eq!(p.ok, 0x1B6B43);
        assert_eq!(p.ok_wash, 0xE5F5EC);
        assert_eq!(p.warn, 0x8A5A00);
        assert_eq!(p.warn_text, 0x7A5200);
        assert_eq!(p.warn_wash, 0xFBF3D9);
        assert_eq!(p.danger, 0xC23B36);
        assert_eq!(p.danger_hover, 0xA8322E);
        assert_eq!(p.danger_ink, 0xFFFFFF);
        assert_eq!(p.danger_wash, 0xFBEAEA);
        assert_eq!(p.danger_text, 0x9B2C28);
        assert_eq!(p.backdrop, 0x1B232B99);
        assert_eq!(p.scrollbar_thumb_hover, 0xC5CED6);
        assert_ne!(p.accent_text, NIGHT_PALETTE.accent_text);
        assert_ne!(p.text_3, NIGHT_PALETTE.text_3);
        assert_eq!(current(), ThemeId::Paper);
        let _ = (
            ok_wash(),
            warn_wash(),
            backdrop(),
            toast_shadow(),
            stage_muted(),
        );
    }
}
