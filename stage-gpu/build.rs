//! Compile and strip the six Direct3D shaders on the build machine. No source
//! compilation or compiler DLL is required on the playback thread.
use std::{env, fs, path::PathBuf};
use windows::Win32::Graphics::Direct3D::{Fxc::*, ID3DBlob};
use windows::core::{PCSTR, s};

fn compile(source: &[u8], entry: PCSTR, profile: PCSTR) -> Vec<u8> {
    let mut code = None;
    let mut errors = None;
    fn bytes(blob: &ID3DBlob) -> &[u8] {
        // SAFETY: the COM blob owns the data until the borrow ends.
        unsafe {
            std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize())
        }
    }
    // SAFETY: static NUL-terminated names. The input bytes, outputs and
    // resulting compiled blob stay live for the duration of each call.
    unsafe {
        D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            None,
            None,
            None,
            entry,
            profile,
            D3DCOMPILE_OPTIMIZATION_LEVEL3,
            0,
            &mut code,
            Some(&mut errors),
        )
        .unwrap_or_else(|e| {
            let msg = errors
                .as_ref()
                .map(|s| String::from_utf8_lossy(bytes(s)))
                .unwrap_or_default();
            panic!("shader compilation failed {e}: {msg}")
        });
        let code = code.expect("D3DCompile returned no bytecode");
        let stripped = D3DStripShader(
            code.GetBufferPointer(),
            code.GetBufferSize(),
            (D3DCOMPILER_STRIP_DEBUG_INFO.0 | D3DCOMPILER_STRIP_REFLECTION_DATA.0) as u32,
        )
        .expect("strip unused HLSL metadata");
        bytes(&stripped).to_vec()
    }
}
fn main() {
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    for file in ["src/composite.hlsl", "src/capture.hlsl"] {
        println!("cargo:rerun-if-changed={file}");
    }
    let quad = &include_bytes!("src/composite.hlsl")[..];
    let capture = &include_bytes!("src/capture.hlsl")[..];
    for (src, name, entry, profile) in [
        (quad, "vertex", s!("vertex"), s!("vs_4_0")),
        (quad, "rgba", s!("rgba"), s!("ps_4_0")),
        (quad, "bt601", s!("bt601"), s!("ps_4_0")),
        (quad, "bt709", s!("bt709"), s!("ps_4_0")),
        (capture, "bilinear", s!("bilinear"), s!("cs_5_0")),
        (capture, "bicubic", s!("bicubic"), s!("cs_5_0")),
    ] {
        fs::write(
            out.join(format!("{name}.cso")),
            compile(src, entry, profile),
        )
        .unwrap();
    }
}
