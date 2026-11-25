//! Candela's palette, applied onto the component library's semantic tokens.
//!
//! The values come from the Flutter app's `colors.dart`, which itself came from
//! the web dashboard's `globals.css`. Keeping them in one struct means a page
//! never names a hex value: it asks the theme for `background` or `danger` and
//! light mode follows for free.

use gpui_kit::component::{ActiveTheme as _, Theme, ThemeMode};
use gpui_kit::*;

/// A colour set, light or dark.
///
/// Stored as `0xRRGGBB` so the table reads like the design tokens it mirrors.
#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub bg_primary: u32,
    pub bg_secondary: u32,
    pub bg_tertiary: u32,
    pub bg_elevated: u32,
    pub bg_hover: u32,
    pub text_primary: u32,
    pub text_secondary: u32,
    pub text_muted: u32,
    pub border: u32,
    pub border_subtle: u32,
    pub accent: u32,
    pub accent_hover: u32,
    pub success: u32,
    pub warning: u32,
    pub error: u32,
    pub info: u32,
    /// Metric colours for the charts: cost, tokens, calls.
    pub chart_cost: u32,
    pub chart_tokens: u32,
    pub chart_calls: u32,
}

pub const DARK: Palette = Palette {
    bg_primary: 0x0a0a0f,
    bg_secondary: 0x12121a,
    bg_tertiary: 0x1a1a2e,
    bg_elevated: 0x1e1e32,
    bg_hover: 0x252540,
    text_primary: 0xe8e8f0,
    text_secondary: 0x9898b0,
    text_muted: 0x606078,
    border: 0x2a2a40,
    border_subtle: 0x1e1e30,
    accent: 0xf0a030,
    accent_hover: 0xf5b848,
    success: 0x34d399,
    warning: 0xfbbf24,
    error: 0xf87171,
    info: 0x60a5fa,
    chart_cost: 0x4ade80,
    chart_tokens: 0x60a5fa,
    chart_calls: 0xa78bfa,
};

pub const LIGHT: Palette = Palette {
    bg_primary: 0xf8f8fa,
    bg_secondary: 0xffffff,
    bg_tertiary: 0xf0f0f5,
    bg_elevated: 0xe8e8ee,
    bg_hover: 0xeeeef4,
    text_primary: 0x1a1a2e,
    text_secondary: 0x606078,
    text_muted: 0x9898b0,
    border: 0xd8d8e0,
    border_subtle: 0xe8e8ee,
    // The brand amber is too pale on white for text, so light mode darkens it
    // one step and keeps the hue.
    accent: 0xc57a10,
    accent_hover: 0xa86510,
    success: 0x059669,
    warning: 0xb45309,
    error: 0xdc2626,
    info: 0x2563eb,
    chart_cost: 0x16a34a,
    chart_tokens: 0x2563eb,
    chart_calls: 0x7c3aed,
};

impl Palette {
    pub fn for_mode(mode: ThemeMode) -> &'static Self {
        match mode {
            ThemeMode::Light => &LIGHT,
            _ => &DARK,
        }
    }

    /// Reads a token by name. Used by the palette test, not by rendering code.
    pub fn get(self, token: Token) -> u32 {
        match token {
            Token::Background => self.bg_primary,
            Token::Border => self.border,
            Token::Accent => self.accent,
            Token::TextPrimary => self.text_primary,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Token {
    Background,
    Border,
    Accent,
    TextPrimary,
}

pub fn color(hex: u32) -> Hsla {
    rgb(hex).into()
}

/// Switches the application theme and paints Candela's tokens over it.
///
/// Only the semantic slots are overwritten. Anything the component library
/// derives (chart series, syntax highlight colours) keeps its own defaults, so
/// a future library update improves those without touching this file.
pub fn apply(mode: ThemeMode, cx: &mut App) {
    Theme::change(mode, None, cx);
    let palette = Palette::for_mode(mode);

    let theme = Theme::global_mut(cx);
    let colors = &mut theme.colors;

    colors.background = color(palette.bg_primary);
    colors.foreground = color(palette.text_primary);
    colors.border = color(palette.border);
    colors.ring = color(palette.accent);

    colors.primary = color(palette.accent);
    colors.primary_hover = color(palette.accent_hover);
    colors.primary_active = color(palette.accent_hover);
    colors.primary_foreground = color(palette.bg_primary);

    colors.secondary = color(palette.bg_tertiary);
    colors.secondary_hover = color(palette.bg_hover);
    colors.secondary_active = color(palette.bg_hover);
    colors.secondary_foreground = color(palette.text_primary);

    // `accent` in this design system means "hover fill", not "brand colour".
    colors.accent = color(palette.bg_hover);
    colors.accent_foreground = color(palette.text_primary);

    colors.muted = color(palette.bg_tertiary);
    colors.muted_foreground = color(palette.text_muted);

    colors.popover = color(palette.bg_secondary);
    colors.popover_foreground = color(palette.text_primary);

    colors.success = color(palette.success);
    colors.warning = color(palette.warning);
    colors.danger = color(palette.error);
    colors.info = color(palette.info);

    colors.sidebar = color(palette.bg_secondary);
    colors.sidebar_foreground = color(palette.text_secondary);
    colors.sidebar_accent = color(palette.bg_hover);
    colors.sidebar_accent_foreground = color(palette.text_primary);
    colors.sidebar_border = color(palette.border_subtle);
    colors.sidebar_primary = color(palette.accent);

    colors.title_bar = color(palette.bg_primary);
    colors.title_bar_border = color(palette.border_subtle);
    colors.status_bar = color(palette.bg_secondary);
    colors.status_bar_border = color(palette.border_subtle);

    colors.table = color(palette.bg_primary);
    colors.table_head = color(palette.bg_secondary);
    colors.table_head_foreground = color(palette.text_secondary);
    colors.table_even = color(palette.bg_primary);
    colors.table_hover = color(palette.bg_hover);
    colors.table_active = color(palette.bg_tertiary);
    colors.table_row_border = color(palette.border_subtle);

    colors.input = color(palette.bg_tertiary);
    colors.button = color(palette.bg_tertiary);
    colors.button_hover = color(palette.bg_hover);
    colors.button_active = color(palette.bg_hover);
    colors.button_foreground = color(palette.text_primary);

    // Buttons resolve their variants from their own tokens first and only fall
    // back to `primary`, so overriding `primary` alone leaves a primary button
    // painted in the library's blue.
    colors.button_primary = color(palette.accent);
    colors.button_primary_hover = color(palette.accent_hover);
    colors.button_primary_active = color(palette.accent_hover);
    colors.button_primary_foreground = color(palette.bg_primary);

    colors.progress_bar = color(palette.accent);
    colors.slider_bar = color(palette.accent);
    colors.slider_thumb = color(palette.accent);
    // `switch` is the *unchecked* track, not the accent. Painting it with the
    // brand colour made every switch read as on, whatever its state: the checked
    // fill comes from `primary`.
    colors.switch = color(palette.bg_hover);
    colors.switch_thumb = color(palette.text_primary);
    colors.list_active = color(palette.bg_hover);
    colors.list_active_border = color(palette.accent);
    colors.tab_active = color(palette.bg_hover);
    colors.tab_active_foreground = color(palette.text_primary);

    colors.scrollbar = color(palette.bg_secondary);
    colors.scrollbar_thumb = color(palette.border);
    colors.scrollbar_thumb_hover = color(palette.bg_hover);

    colors.overlay = Hsla {
        a: 0.55,
        ..color(palette.bg_primary)
    };

    // Components read the resolved `tokens`, not `colors`, so a colour set only
    // on `colors` still paints in the library's blue. Rebuilding the tokens from
    // the colours keeps the two halves of the theme agreeing.
    theme.tokens = theme.colors.into();
}

/// The app's secondary surface, the band behind page headers.
///
/// This is the theme's `sidebar` colour rather than a separate palette entry:
/// in this design system that token already means "surface behind the page", and
/// two names for one surface is how a header and a sidebar drift apart.
pub fn surface(app: &App) -> Hsla {
    app.theme().colors.sidebar
}

/// The palette a reader sees, for tests that assert the theme is actually dark.
pub fn current_background(cx: &App) -> Hsla {
    cx.theme().colors.background
}

#[cfg(test)]
mod tests {
    // Only the palette: `use super::*` would re-import GPUI's `test` macro over
    // the builtin attribute, because this module globs `gpui_kit::*`.
    use super::{DARK, LIGHT, Palette, Token};
    use gpui_kit::component::ThemeMode;

    #[test]
    fn dark_background_is_the_apps_near_black() {
        assert_eq!(DARK.get(Token::Background), 0x0a0a0f);
    }

    #[test]
    fn light_mode_keeps_the_hue_but_darkens_the_brand_for_contrast() {
        let dark = DARK.accent;
        let light = LIGHT.accent;
        // Same family of warm orange: red channeldominant, blue smallest, in both.
        for value in [dark, light] {
            let r = (value >> 16) & 0xff;
            let g = (value >> 8) & 0xff;
            let b = value & 0xff;
            assert!(r > g && g > b, "{value:#08x} is not warm");
        }
        assert!(light < dark, "light mode accent should be darker");
    }

    #[test]
    fn every_palette_defines_every_token() {
        for palette in [DARK, LIGHT] {
            for token in [
                Token::Background,
                Token::Border,
                Token::Accent,
                Token::TextPrimary,
            ] {
                assert_ne!(palette.get(token), 0, "{token:?} is unset");
            }
        }
    }

    #[test]
    fn mode_selects_the_matching_palette() {
        assert_eq!(
            Palette::for_mode(ThemeMode::Dark).get(Token::Background),
            0x0a0a0f
        );
        assert_eq!(
            Palette::for_mode(ThemeMode::Light).get(Token::Background),
            0xf8f8fa
        );
    }
}
