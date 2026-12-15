//! `ruya-cli --share-region X,Y,W,H`: shares a region with no UI, reading `live`, `freeze`,
//! `cover` and `quit` from stdin. Arrives in M2; for now it only reports that.

fn main() {
    eprintln!("ruya-cli {}: sharing arrives in M2 (see docs/04-implementation-plan.md)", env!("CARGO_PKG_VERSION"));
    std::process::exit(2);
}
