//! Command line (C#: `App` startup arguments).

use ruya_core::geometry::RectI;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Args {
    /// Nothing excluded from capture, so screenshots and recordings show Ruya's own UI.
    pub demo: bool,
    /// Checks the shell starts correctly, prints PASS/FAIL lines and exits (M0 exit check).
    pub self_test: bool,
    /// With `--self-test`: also the checks that click, drag and type (`make test-input`), which
    /// take the foreground. Never while someone is using the machine.
    pub input: bool,
    /// Starts sharing this region (physical px) at once.
    pub share_region: Option<RectI>,
}

/// "X,Y,W,H" with W and H positive (C#: `App.TryParseRegionArg`).
pub fn parse_region(s: &str) -> Option<RectI> {
    let n: Vec<i32> = s.split(',').map(|p| p.trim().parse().ok()).collect::<Option<_>>()?;
    let [x, y, w, h] = n[..] else { return None };
    (w > 0 && h > 0).then_some(RectI::new(x, y, w, h))
}

impl Args {
    pub fn parse(args: impl IntoIterator<Item = String>) -> Self {
        let mut a = Args::default();
        let mut it = args.into_iter();
        while let Some(arg) = it.next() {
            match arg.as_str() {
                "--demo" => a.demo = true,
                "--self-test" => a.self_test = true,
                "--input" => a.input = true,
                "--share-region" => match it.next().as_deref().and_then(parse_region) {
                    Some(r) => a.share_region = Some(r),
                    None => tracing::warn!("--share-region needs X,Y,W,H with W,H > 0; ignored"),
                },
                other => tracing::warn!("unknown argument {other:?} ignored"),
            }
        }
        a
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(a: &[&str]) -> Args {
        Args::parse(a.iter().map(|s| s.to_string()))
    }

    #[test]
    fn parse_reads_demo_self_test_and_region() {
        let a = parse(&["--demo", "--share-region", "10,20,300,200", "--self-test"]);
        assert!(a.demo && a.self_test);
        assert_eq!(a.share_region, Some(RectI::new(10, 20, 300, 200)));
    }

    #[test]
    fn parse_ignores_a_bad_region_and_unknown_arguments() {
        assert_eq!(parse(&["--share-region", "10,20,0,5", "--what"]), Args::default());
        assert_eq!(parse(&["--share-region"]), Args::default());
    }
}
