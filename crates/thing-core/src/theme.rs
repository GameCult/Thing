//! The theme a frame is drawn with: named colours and named text styles, resolved to literals
//! in render so a token never reaches a backend. Where a host's theme comes from is
//! `thing2:follow_up:theme-record-contract`; render takes a `&Theme`.

use std::collections::BTreeMap;

use thing_contract::{Channel, ColorRef, Rgba};

use crate::layout::{FontAxis, FontFeature, FontId};
use crate::render::DropShadow;

/// What a text style token draws as: the colour render emits, and the font and size
/// the text engine reads when it shapes the line.
#[derive(Clone, Debug, PartialEq)]
pub struct TextStyle {
    pub color: Rgba,
    pub font: Option<FontId>,
    pub size: f32,
    pub axes: Vec<FontAxis>,
    pub features: Vec<FontFeature>,
    pub palette: Option<u32>,
    pub shadow: Option<DropShadow>,
    pub underline: bool,
    pub bold: bool,
    pub italic: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    pub colors: BTreeMap<String, Rgba>,
    pub text: BTreeMap<String, TextStyle>,
    /// Scrollbar thickness, logical px.
    pub scrollbar: f32,
}

/// The colour a token the theme does not hold draws as, so the fault is visible.
pub fn fallback() -> Rgba {
    rgba(0xff00ffff)
}

fn ch(v: u8) -> Channel {
    Channel::try_new(v).expect("u8 fits Channel")
}

fn rgba(hex: u32) -> Rgba {
    Rgba {
        r: ch((hex >> 24) as u8),
        g: ch((hex >> 16) as u8),
        b: ch((hex >> 8) as u8),
        a: ch(hex as u8),
    }
}

impl Theme {
    /// `thing.std`'s default: every token render and the fixtures use.
    pub fn std() -> Self {
        let colors = [
            ("thing.surface", 0x1e1e2eff),
            ("thing.error", 0xe5484dff),
            ("thing.placeholder", 0x6e6e80ff),
            ("thing.scrim", 0x00000099),
            ("thing.scrollbar.thumb", 0xffffff66),
            ("thing.control.fill", 0x2c2c3eff),
            ("thing.control.border", 0x4a4a60ff),
            ("thing.control.accent", 0x7c9cffff),
            ("thing.control.text", 0xeeeef4ff),
            ("thing.control.disabled", 0x3a3a48ff),
            ("thing.plot.mark", 0x7c9cffff),
            ("thing.focus", 0xb4befeff),
            ("thing.selection", 0x3b4261ff),
            ("thing.caret", 0xeeeef4cc),
            ("thing.composition", 0x7c9cff55),
            ("thing.tooltip.bg", 0x11131aff),
            ("thing.tooltip.border", 0x3b4261ff),
        ]
        .into_iter()
        .map(|(name, hex)| (name.to_string(), rgba(hex)))
        .collect();
        let style = |hex: u32, size: f32| TextStyle {
            color: rgba(hex),
            font: None,
            size,
            axes: Vec::new(),
            features: Vec::new(),
            palette: None,
            shadow: None,
            underline: false,
            bold: false,
            italic: false,
        };
        let text = [
            ("title", style(0xffffffff, 24.0)),
            ("body", style(0xeeeef4ff, 16.0)),
            ("thing.text", style(0xeeeef4ff, 16.0)),
            ("thing.text.placeholder", style(0x6e6e80ff, 16.0)),
            ("thing.tooltip.text", style(0xeeeef4ff, 12.0)),
        ]
        .into_iter()
        .map(|(name, style)| (name.to_string(), style))
        .collect();
        Self { colors, text, scrollbar: 6.0 }
    }

    /// The literal a colour is: a token the theme holds, or the literal itself. `None` is an
    /// unknown token.
    pub fn resolve(&self, color: &ColorRef) -> Option<Rgba> {
        match color {
            ColorRef::Rgba(literal) => Some(literal.clone()),
            ColorRef::Token(token) => self.colors.get(&token.name).cloned(),
        }
    }

    /// A named colour of the theme's own (render's scrim, error and thumb).
    pub fn color(&self, name: &str) -> Option<Rgba> {
        self.colors.get(name).cloned()
    }
}
