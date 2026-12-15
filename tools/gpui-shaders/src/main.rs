//! Compiles gpui_renderer_d3d11's HLSL into the `.cso` files its build script takes from
//! `GPUI_SHADERS_DIR` when building on a non-Windows host (cargo-xwin from WSL).
//! Runs on Windows and uses the in-box d3dcompiler_47.dll, the compiler fxc.exe wraps,
//! with the same entry points and profiles as the crate's build.rs (release flags: /O3).
//!
//! Usage: gpui-shaders.exe <shaders.hlsl> <out dir>   (Windows paths)

use std::path::PathBuf;
use windows::Win32::Graphics::Direct3D::Fxc::{D3DCOMPILE_OPTIMIZATION_LEVEL3, D3DCompile};
use windows::Win32::Graphics::Direct3D::{ID3DBlob, ID3DInclude};
use windows::core::{PCSTR, s};

// Keep in step with gpui_renderer_d3d11's build.rs.
const SHADER_MODULES: [&str; 8] = [
    "quad", "opaque_quad", "shadow", "path_tile", "underline",
    "monochrome_sprite", "subpixel_sprite", "polychrome_sprite",
];
const SHADER_STAGES: [(&str, &str); 2] = [("vertex", "vs"), ("fragment", "ps")];

fn blob_bytes(b: &ID3DBlob) -> &[u8] {
    unsafe { std::slice::from_raw_parts(b.GetBufferPointer() as *const u8, b.GetBufferSize()) }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() != 3 {
        eprintln!("usage: gpui-shaders <shaders.hlsl> <out dir>");
        std::process::exit(2);
    }
    let source = std::fs::read(&args[1]).expect("read HLSL");
    let out = PathBuf::from(&args[2]);
    std::fs::create_dir_all(&out).expect("create out dir");

    for module in SHADER_MODULES {
        for (entry_suffix, file_suffix) in SHADER_STAGES {
            let entry = format!("{module}_{entry_suffix}\0");
            let profile = format!("{file_suffix}_4_1\0");
            let mut code: Option<ID3DBlob> = None;
            let mut errors: Option<ID3DBlob> = None;
            let result = unsafe {
                D3DCompile(
                    source.as_ptr() as *const _,
                    source.len(),
                    s!("shaders.hlsl"),
                    None,
                    None::<&ID3DInclude>,
                    PCSTR(entry.as_ptr()),
                    PCSTR(profile.as_ptr()),
                    D3DCOMPILE_OPTIMIZATION_LEVEL3,
                    0,
                    &mut code,
                    Some(&mut errors),
                )
            };
            let name = format!("{module}_{file_suffix}.cso");
            if let Err(e) = result {
                let msg = errors.as_ref().map(|b| String::from_utf8_lossy(blob_bytes(b)).into_owned()).unwrap_or_default();
                eprintln!("{name}: {e}\n{msg}");
                std::process::exit(1);
            }
            let code = code.expect("compiled blob");
            std::fs::write(out.join(&name), blob_bytes(&code)).expect("write .cso");
            println!("{name}: {} bytes", blob_bytes(&code).len());
        }
    }
}
