//! Command line (C#: `App` startup arguments). `--share-region` arrives with the session (M5).

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Args {
    /// Nothing excluded from capture, so screenshots and recordings show Ruya's own UI.
    pub demo: bool,
    /// Checks the shell starts correctly, prints PASS/FAIL lines and exits (M0 exit check).
    pub self_test: bool,
}

impl Args {
    pub fn parse(args: impl IntoIterator<Item = String>) -> Self {
        let mut a = Args::default();
        for arg in args {
            match arg.as_str() {
                "--demo" => a.demo = true,
                "--self-test" => a.self_test = true,
                other => tracing::warn!("unknown argument {other:?} ignored"),
            }
        }
        a
    }
}
