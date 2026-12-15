//! C#: `ColorParsing`.

/// "#RRGGBB" or "#AARRGGBB" into straight RGBA 0..1; `fallback` if invalid.
pub fn to_rgba(hex: &str, fallback: [f32; 4]) -> [f32; 4] {
    let digits = match hex.strip_prefix('#') {
        Some(d) if (d.len() == 6 || d.len() == 8) && d.chars().all(|c| c.is_ascii_hexdigit()) => d,
        _ => return fallback,
    };
    let Ok(v) = u32::from_str_radix(digits, 16) else { return fallback };
    let a = if digits.len() == 8 { v >> 24 } else { 0xFF };
    let c = |s: u32| ((v >> s) & 0xFF) as f32 / 255.0;
    [c(16), c(8), c(0), a as f32 / 255.0]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn to_rgba_parses_six_and_eight_digits() {
        assert_eq!(to_rgba("#00FF00", [0.0; 4]), [0.0, 1.0, 0.0, 1.0]);
        assert_eq!(to_rgba("#800000FF", [0.0; 4]), [0.0, 0.0, 1.0, 128.0 / 255.0]);
    }

    #[rstest::rstest]
    #[case("")]
    #[case("00FF00")]
    #[case("#00FF0")]
    #[case("#GG0000")]
    fn to_rgba_invalid_is_the_fallback(#[case] hex: &str) {
        assert_eq!(to_rgba(hex, [0.5; 4]), [0.5; 4]);
    }
}
