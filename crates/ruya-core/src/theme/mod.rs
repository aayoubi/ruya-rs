//! Ruya's light and dark palettes and colour contrast (C#: `Ruya.Core/Theme`).

/// Ruya's two palettes; it follows Windows' app mode.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub enum ThemeKind {
    #[default]
    Light,
    Dark,
}

impl ThemeKind {
    /// The theme for Windows' `AppsUseLightTheme` registry value: a DWORD 0 means dark; anything
    /// else, or a missing value (None), means light (Windows' own default for apps).
    pub fn from_apps_use_light_theme(dword: Option<u32>) -> ThemeKind {
        if dword == Some(0) { ThemeKind::Dark } else { ThemeKind::Light }
    }
}

/// A colour as `0xAARRGGBB` (WPF's `#AARRGGBB`; `#RRGGBB` is opaque).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Argb(pub u32);

impl Argb {
    pub const fn opaque(rgb: u32) -> Argb {
        Argb(0xFF00_0000 | rgb)
    }

    pub const fn rgb(self) -> u32 {
        self.0 & 0x00FF_FFFF
    }

    pub const fn alpha(self) -> u8 {
        (self.0 >> 24) as u8
    }
}

/// Ruya's colour tokens (C#: `Theme/Tokens.Light.xaml`, `Tokens.Dark.xaml`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Tokens {
    pub surface: Argb,
    pub card: Argb,
    pub edge: Argb,
    pub text: Argb,
    pub muted: Argb,
    pub header: Argb,
    pub header_text: Argb,
    pub header_icon: Argb,
    pub hover: Argb,
    pub accent: Argb,
    pub on_accent: Argb,
    pub wordmark: Argb,
    pub logo: Argb,
    pub stop_icon: Argb,
    pub error: Argb,
}

const fn o(rgb: u32) -> Argb {
    Argb::opaque(rgb)
}

impl Tokens {
    pub const LIGHT: Tokens = Tokens {
        surface: o(0xF8F6FB),
        card: o(0xFFFFFF),
        edge: o(0xE6E0EE),
        text: o(0x1F1B26),
        muted: o(0x6E6878),
        header: o(0x27232E),
        header_text: o(0xF3F0F7),
        header_icon: o(0xD9D2E6),
        hover: Argb(0x125A_3CA0),
        accent: o(0x6D4AD8),
        on_accent: o(0xFFFFFF),
        wordmark: o(0xD4C8FF),
        logo: o(0xC4B5FD),
        stop_icon: o(0xFF6B7A),
        error: o(0xC4314B),
    };

    pub const DARK: Tokens = Tokens {
        surface: o(0x18161C),
        card: o(0x221F28),
        edge: o(0x332E3B),
        text: o(0xF3F0F7),
        muted: o(0xAEA7B8),
        header: o(0x27232E),
        header_text: o(0xF3F0F7),
        header_icon: o(0xD9D2E6),
        hover: Argb(0x12DC_C8FF),
        accent: o(0xC4B5FD),
        on_accent: o(0x221640),
        wordmark: o(0xD4C8FF),
        logo: o(0xC4B5FD),
        stop_icon: o(0xFF6B7A),
        error: o(0xFF6B7A),
    };

    pub const fn for_theme(kind: ThemeKind) -> &'static Tokens {
        match kind {
            ThemeKind::Light => &Self::LIGHT,
            ThemeKind::Dark => &Self::DARK,
        }
    }
}

/// WCAG 2.x contrast between two colours (0xRRGGBB): 1 (none) to 21 (black on white).
pub fn contrast_ratio(rgb_a: u32, rgb_b: u32) -> f64 {
    let (a, b) = (luminance(rgb_a), luminance(rgb_b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn luminance(rgb: u32) -> f64 {
    0.2126 * channel(rgb >> 16) + 0.7152 * channel(rgb >> 8) + 0.0722 * channel(rgb)
}

fn channel(value: u32) -> f64 {
    let c = (value & 0xFF) as f64 / 255.0;
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_apps_use_light_theme_reads_the_dword() {
        assert_eq!(ThemeKind::Dark, ThemeKind::from_apps_use_light_theme(Some(0)));
        assert_eq!(ThemeKind::Light, ThemeKind::from_apps_use_light_theme(Some(1)));
    }

    #[test]
    fn from_apps_use_light_theme_missing_or_odd_is_light() {
        assert_eq!(ThemeKind::Light, ThemeKind::from_apps_use_light_theme(None));
        assert_eq!(ThemeKind::Light, ThemeKind::from_apps_use_light_theme(Some(7)));
    }

    #[test]
    fn text_meets_wcag_aa_in_both_themes() {
        for kind in [ThemeKind::Light, ThemeKind::Dark] {
            let t = Tokens::for_theme(kind);
            for (what, fg, bg) in [
                ("text on surface", t.text, t.surface),
                ("text on card", t.text, t.card),
                ("muted on surface", t.muted, t.surface),
                ("muted on card", t.muted, t.card),
                ("on-accent on accent", t.on_accent, t.accent),
                ("header text on header", t.header_text, t.header),
            ] {
                let r = contrast_ratio(fg.rgb(), bg.rgb());
                assert!(r >= 4.5, "{kind:?}: {what} is {r:.2}:1");
            }
        }
    }

    #[test]
    fn argb_parts() {
        assert_eq!((0x12, 0x5A3CA0), (Tokens::LIGHT.hover.alpha(), Tokens::LIGHT.hover.rgb()));
        assert_eq!(0xFF, Tokens::DARK.text.alpha());
    }

    #[test]
    fn contrast_black_on_white_is_21_and_symmetric() {
        assert!((contrast_ratio(0x000000, 0xFFFFFF) - 21.0).abs() < 0.01);
        assert!((contrast_ratio(0x6D4AD8, 0xF8F6FB) - contrast_ratio(0xF8F6FB, 0x6D4AD8)).abs() < 1e-6);
        assert!((contrast_ratio(0x777777, 0x777777) - 1.0).abs() < 1e-6);
    }
}
