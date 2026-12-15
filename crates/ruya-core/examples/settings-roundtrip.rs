//! `settings-roundtrip <in-dir> <out-dir>`: loads every input fixture (`X.json`, not
//! `X.loaded.json`) with the Rust loader and writes what Rust saves to `<out-dir>/X.json`, for the C#
//! tool's `verify` mode to read back (`make fixtures-verify`).

use std::{env, fs, path::Path, process::ExitCode};

use ruya_core::settings::{AppSettings, from_json, to_json};

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let [input, output] = args.as_slice() else {
        eprintln!("usage: settings-roundtrip <in-dir> <out-dir>");
        return ExitCode::from(2);
    };
    fs::create_dir_all(output).expect("create the output folder");
    let mut n = 0;
    for entry in fs::read_dir(input).expect("read the input folder") {
        let path = entry.expect("list the input folder").path();
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_string();
        if !name.ends_with(".json") || name.ends_with(".loaded.json") {
            continue;
        }
        let text = fs::read_to_string(&path).expect("read a fixture");
        let settings = from_json(&text).unwrap_or_else(|_| AppSettings::default());
        fs::write(Path::new(output).join(&name), to_json(&settings)).expect("write");
        n += 1;
    }
    println!("{n} settings files written by Rust to {output}");
    ExitCode::SUCCESS
}
