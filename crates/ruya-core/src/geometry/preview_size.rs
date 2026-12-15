use super::SizeI;

/// The panel's audience preview: the output scaled down to fit a small box, aspect kept.
pub struct PreviewSize;

impl PreviewSize {
    /// The Sharing card's inner width, at 16:9.
    pub const MAX: SizeI = SizeI::new(288, 162);

    /// The largest size within `max` with the source's aspect ratio, never upscaled, at least 1 × 1.
    pub fn fit(source: SizeI, max: SizeI) -> SizeI {
        if source.width <= 0 || source.height <= 0 {
            return SizeI::new(1, 1);
        }
        let scale = 1f64.min((max.width as f64 / source.width as f64).min(max.height as f64 / source.height as f64));
        // C# Math.Round: halves to even.
        SizeI::new(
            1.max((source.width as f64 * scale).round_ties_even() as i32),
            1.max((source.height as f64 * scale).round_ties_even() as i32),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;

    #[rstest]
    #[case(1920, 1080, 288, 162)]
    #[case(3840, 1080, 288, 81)]
    #[case(1080, 1920, 91, 162)]
    #[case(100, 50, 100, 50)]
    #[case(5000, 1, 288, 1)]
    #[case(0, 0, 1, 1)]
    fn fit(#[case] sw: i32, #[case] sh: i32, #[case] w: i32, #[case] h: i32) {
        assert_eq!(SizeI::new(w, h), PreviewSize::fit(SizeI::new(sw, sh), PreviewSize::MAX));
    }
}
