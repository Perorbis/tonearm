//! Colours, type and sizes. Dark and light palettes share one structure; the accent follows
//! the cover of what plays (when that's on), so the app takes on each album's colour.

use rune::{Color, TextStyle, oklch, oklcha};

use crate::art::Tint;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Theme {
    pub dark: bool,
    pub bg: Color,
    pub sidebar: Color,
    pub panel: Color,
    pub raised: Color,
    pub field: Color,
    pub hover: Color,
    pub press: Color,
    pub selected: Color,
    pub line: Color,
    pub text: Color,
    pub text2: Color,
    pub text3: Color,
    pub accent: Color,
    /// Text and icons on an accent fill.
    pub on_accent: Color,
    pub accent_soft: Color,
    /// Under selected text in a field: the accent, see-through enough to read the text on it.
    pub selection: Color,
    pub good: Color,
    pub danger: Color,
    pub shadow: Color,
    pub placeholder: Color,
    /// The cover's hue, for gradients under headers.
    pub tint: Option<Tint>,
}

const DEFAULT_ACCENT_H: f32 = 28.0;

impl Theme {
    pub fn new(dark: bool, tint: Option<Tint>) -> Theme {
        // The accent: the cover's hue at a chroma and lightness that read on this background.
        let (h, c) = match tint {
            Some(t) if t.c > 0.03 => (t.h, t.c.clamp(0.09, 0.17)),
            _ => (DEFAULT_ACCENT_H, 0.165),
        };
        let accent = if dark { oklch(0.74, c, h) } else { oklch(0.56, c, h) };
        let on_accent = if dark { oklch(0.18, 0.02, h) } else { Color::WHITE };
        if dark {
            Theme {
                dark,
                bg: oklch(0.165, 0.006, 285.0),
                sidebar: oklch(0.195, 0.007, 285.0),
                panel: oklch(0.185, 0.007, 285.0),
                raised: oklch(0.235, 0.008, 285.0),
                field: oklcha(1.0, 0.0, 0.0, 0.065),
                hover: oklcha(1.0, 0.0, 0.0, 0.06),
                press: oklcha(1.0, 0.0, 0.0, 0.1),
                selected: oklcha(1.0, 0.0, 0.0, 0.085),
                line: oklcha(1.0, 0.0, 0.0, 0.075),
                text: oklch(0.965, 0.003, 285.0),
                text2: oklch(0.74, 0.01, 285.0),
                text3: oklch(0.56, 0.012, 285.0),
                accent,
                on_accent,
                accent_soft: oklcha(0.74, c, h, 0.16),
                selection: oklcha(0.74, c, h, 0.38),
                good: oklch(0.78, 0.15, 150.0),
                danger: oklch(0.68, 0.19, 25.0),
                shadow: oklcha(0.0, 0.0, 0.0, 0.45),
                placeholder: oklch(0.27, 0.01, 285.0),
                tint,
            }
        } else {
            Theme {
                dark,
                bg: oklch(0.99, 0.002, 285.0),
                sidebar: oklch(0.965, 0.004, 285.0),
                panel: oklch(0.975, 0.003, 285.0),
                raised: Color::WHITE,
                field: oklcha(0.0, 0.0, 0.0, 0.05),
                hover: oklcha(0.0, 0.0, 0.0, 0.045),
                press: oklcha(0.0, 0.0, 0.0, 0.08),
                selected: oklcha(0.0, 0.0, 0.0, 0.065),
                line: oklcha(0.0, 0.0, 0.0, 0.085),
                text: oklch(0.2, 0.01, 285.0),
                text2: oklch(0.47, 0.012, 285.0),
                text3: oklch(0.62, 0.012, 285.0),
                accent,
                on_accent,
                accent_soft: oklcha(0.56, c, h, 0.12),
                selection: oklcha(0.62, c, h, 0.3),
                good: oklch(0.6, 0.15, 150.0),
                danger: oklch(0.58, 0.2, 25.0),
                shadow: oklcha(0.0, 0.0, 0.0, 0.18),
                placeholder: oklch(0.91, 0.005, 285.0),
                tint,
            }
        }
    }

    /// A deep wash of the cover's colour for page headers, fading into the background.
    pub fn wash(&self, tint: Option<Tint>, strength: f32) -> Color {
        let (h, c) = match tint {
            Some(t) if t.c > 0.02 => (t.h, (t.c * 0.9).clamp(0.03, 0.14)),
            Some(_) => (285.0, 0.01),
            None => (DEFAULT_ACCENT_H, 0.05),
        };
        if self.dark { oklcha(0.34, c, h, strength) } else { oklcha(0.86, c * 0.7, h, strength) }
    }

    /// A placeholder's colour for a cover not here yet: a hue from its id, so tiles differ.
    pub fn placeholder_for(&self, id: &str) -> Color {
        let h = id.bytes().fold(7u32, |a, b| a.wrapping_mul(31).wrapping_add(b as u32)) % 360;
        if self.dark { oklch(0.28, 0.035, h as f32) } else { oklch(0.9, 0.03, h as f32) }
    }
}

pub mod ty {
    use super::TextStyle;
    pub const HERO: TextStyle = TextStyle::new(40.0, 760.0).tracking(-0.9);
    pub const DISPLAY: TextStyle = TextStyle::new(30.0, 740.0).tracking(-0.6);
    pub const TITLE: TextStyle = TextStyle::new(20.0, 700.0).tracking(-0.3);
    pub const HEADING: TextStyle = TextStyle::new(15.0, 650.0).tracking(-0.1);
    pub const BODY: TextStyle = TextStyle::new(13.0, 450.0);
    pub const BODY_STRONG: TextStyle = TextStyle::new(13.0, 590.0);
    pub const SMALL: TextStyle = TextStyle::new(12.0, 450.0);
    pub const SMALL_STRONG: TextStyle = TextStyle::new(12.0, 600.0);
    pub const CAPTION: TextStyle = TextStyle::new(10.5, 680.0).tracking(0.7);
    pub const BADGE: TextStyle = TextStyle::new(9.5, 720.0).tracking(0.5);
    pub const NUM: TextStyle = TextStyle::new(11.5, 500.0).features("'tnum' 1");
    pub const NUM_BODY: TextStyle = TextStyle::new(13.0, 450.0).features("'tnum' 1");
    pub const NAV: TextStyle = TextStyle::new(13.0, 540.0);
    pub const WORDMARK: TextStyle = TextStyle::new(15.0, 760.0).tracking(-0.2);
}

pub const SIDEBAR_W: f32 = 236.0;
/// The sidebar as a rail of icons, in narrow windows.
pub const RAIL_W: f32 = 68.0;
/// Windows narrower than this get the rail instead of the full sidebar.
pub const COMPACT_W: f32 = 1080.0;
/// The narrowest the page may get beside the queue; narrower, the queue floats over it.
pub const MIN_PAGE_W: f32 = 560.0;
pub const QUEUE_W: f32 = 340.0;
pub const PLAYER_H: f32 = 84.0;
pub const TOPBAR_H: f32 = 52.0;
pub const PAGE_PAD: f32 = 32.0;
pub const TILE_GAP: f32 = 22.0;
pub const ROW_H: f32 = 52.0;
