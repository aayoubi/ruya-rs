/// A colour as hue (0–360), saturation and value (0–1), for the panel's colour picker.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Hsv {
    pub h: f64,
    pub s: f64,
    pub v: f64,
}

impl Hsv {
    pub const fn new(h: f64, s: f64, v: f64) -> Self {
        Self { h, s, v }
    }

    pub fn from_rgb(r: u8, g: u8, b: u8) -> Hsv {
        let (r, g, b) = (r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0);
        let max = r.max(g.max(b));
        let min = r.min(g.min(b));
        let d = max - min;
        let h = if d == 0.0 {
            0.0
        } else if max == r {
            60.0 * (((g - b) / d % 6.0 + 6.0) % 6.0)
        } else if max == g {
            60.0 * ((b - r) / d + 2.0)
        } else {
            60.0 * ((r - g) / d + 4.0)
        };
        Hsv::new(h, if max == 0.0 { 0.0 } else { d / max }, max)
    }

    pub fn to_rgb(&self) -> (u8, u8, u8) {
        let h = (self.h % 360.0 + 360.0) % 360.0;
        let s = self.s.clamp(0.0, 1.0);
        let v = self.v.clamp(0.0, 1.0);
        let c = v * s;
        let x = c * (1.0 - (h / 60.0 % 2.0 - 1.0).abs());
        let m = v - c;
        let (r, g, b) = match (h / 60.0) as i32 {
            0 => (c, x, 0.0),
            1 => (x, c, 0.0),
            2 => (0.0, c, x),
            3 => (0.0, x, c),
            4 => (x, 0.0, c),
            _ => (c, 0.0, x),
        };
        // C# Math.Round: halves to even.
        let byte = |d: f64| (d.clamp(0.0, 1.0) * 255.0).round_ties_even() as u8;
        (byte(r + m), byte(g + m), byte(b + m))
    }

    /// #RRGGBB, uppercase.
    pub fn to_hex(&self) -> String {
        let (r, g, b) = self.to_rgb();
        format!("#{r:02X}{g:02X}{b:02X}")
    }

    /// Reads #RRGGBB or RRGGBB (surrounding spaces allowed); anything else is refused.
    pub fn parse_hex(text: &str) -> Option<Hsv> {
        let t = text.trim();
        let t = t.strip_prefix('#').unwrap_or(t);
        if t.len() != 6 || !t.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let rgb = u32::from_str_radix(t, 16).ok()?;
        Some(Hsv::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ink::InkPalette;
    use rstest::rstest;

    #[test]
    fn red_round_trips() {
        let hsv = Hsv::from_rgb(0xFF, 0, 0);
        assert!((hsv.h - 0.0).abs() < 1e-3 && (hsv.s - 1.0).abs() < 1e-3 && (hsv.v - 1.0).abs() < 1e-3);
        assert_eq!("#FF0000", hsv.to_hex());
    }

    #[rstest]
    #[case(120.0, 1.0, 1.0, "#00FF00")]
    #[case(240.0, 1.0, 1.0, "#0000FF")]
    #[case(0.0, 0.0, 1.0, "#FFFFFF")]
    #[case(200.0, 0.5, 0.0, "#000000")]
    #[case(360.0, 1.0, 1.0, "#FF0000")]
    fn to_hex_known(#[case] h: f64, #[case] s: f64, #[case] v: f64, #[case] hex: &str) {
        assert_eq!(hex, Hsv::new(h, s, v).to_hex());
    }

    #[test]
    fn every_palette_colour_round_trips() {
        for hex in InkPalette::hexes() {
            let hsv = Hsv::parse_hex(hex).unwrap_or_else(|| panic!("{hex}"));
            assert_eq!(hex, hsv.to_hex());
        }
    }

    #[test]
    fn try_parse_hex_accepts_without_hash_and_lowercase() {
        assert_eq!("#0A84FF", Hsv::parse_hex("0a84ff").unwrap().to_hex());
        assert!(Hsv::parse_hex("  #34C759 ").is_some());
    }

    #[rstest]
    #[case("#12")]
    #[case("zzz")]
    #[case("")]
    #[case("#GGGGGG")]
    #[case("#1234567")]
    #[case("+12345")]
    fn try_parse_hex_rejects_bad(#[case] text: &str) {
        assert_eq!(None, Hsv::parse_hex(text));
    }
}
