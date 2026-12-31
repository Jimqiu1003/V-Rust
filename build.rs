use std::{env, path::PathBuf, process::Command};
fn main() {
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-lib=delayimp");
        for dll in ["mfplat.dll", "mfreadwrite.dll"] {
            println!("cargo:rustc-link-arg-bin=v-rust=/DELAYLOAD:{dll}");
        }
    }
    println!("cargo:rerun-if-changed=docs/assets/vrust.ico");
    println!("cargo:rerun-if-changed=scripts/Presentation.cs");
    println!("cargo:rerun-if-changed=scripts/TextLayout.cs");
    println!("cargo:rerun-if-changed=scripts/SlideLayers.cs");
    tauri_winres::WindowsResource::new()
        .set_icon("docs/assets/vrust.ico")
        .set("FileDescription", "V-Rust")
        .compile()
        .unwrap();
    let csc = PathBuf::from(env::var_os("SystemRoot").unwrap())
        .join(r"Microsoft.NET\Framework64\v4.0.30319\csc.exe");
    println!("cargo:rerun-if-changed=scripts/LiveHtml.cs");
    println!("cargo:rerun-if-changed=vendor/webview2/Microsoft.Web.WebView2.Core.dll");
    println!("cargo:rerun-if-changed=vendor/webview2/WebView2Loader.dll");
    let dir = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let live = dir.join("LiveHtml.exe");
    assert!(
        Command::new(&csc)
            .args([
                "/nologo",
                "/optimize+",
                "/platform:x64",
                r"/r:vendor\webview2\Microsoft.Web.WebView2.Core.dll"
            ])
            .arg(format!("/out:{}", live.display()))
            .arg(r"scripts\LiveHtml.cs")
            .status()
            .unwrap()
            .success()
    );
    let out = dir.join("Presentation.exe");
    assert!(
        Command::new(&csc)
            .arg(format!(
                "/r:{}",
                csc.with_file_name(r"WPF\PresentationCore.dll").display()
            ))
            .arg(format!(
                "/r:{}",
                csc.with_file_name(r"WPF\WindowsBase.dll").display()
            ))
            .args([
                "/nologo",
                "/r:System.Xaml.dll",
                "/optimize+",
                "/platform:x64",
                "/r:System.IO.Compression.dll",
                "/r:System.IO.Compression.FileSystem.dll"
            ])
            .arg(format!("/out:{}", out.display()))
            .arg(r"scripts\Presentation.cs")
            .arg(r"scripts\TextLayout.cs")
            .arg(r"scripts\SlideLayers.cs")
            .status()
            .unwrap()
            .success()
    );
    // Preserve the complete offline helper payloads. Only the selected helper
    // is expanded when opening a document. Validate before embedding.
    for path in [
        out,
        live,
        PathBuf::from("vendor/webview2/WebView2Loader.dll"),
        PathBuf::from("vendor/webview2/Microsoft.Web.WebView2.Core.dll"),
    ] {
        let source = std::fs::read(&path).unwrap();
        let packed = miniz_oxide::deflate::compress_to_vec_zlib(&source, 9);
        assert!(
            miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(&packed, source.len()).unwrap()
                == source,
            "invalid embedded file {}",
            path.display()
        );
        let mut name = path.file_name().unwrap().to_os_string();
        name.push(".z");
        std::fs::write(dir.join(name), packed).unwrap();
    }
}
