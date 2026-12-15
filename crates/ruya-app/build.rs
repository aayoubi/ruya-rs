fn main() {
    // An 8 MiB main-thread stack: GPUI lays out and paints on it, and debug builds use deep frames.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/STACK:8388608");
    }
}
