//! Document helpers are local build assets, never fetched at run time.
//! One bounded expansion per file; no permanent copy in the player heap.
use std::{fs, io, path::Path};

fn write(path: &Path, packed: &[u8]) -> io::Result<()> {
    let bytes = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(packed, 4 * 1024 * 1024)
        .map_err(|_| {
            io::Error::new(io::ErrorKind::InvalidData, "invalid V-Rust document helper")
        })?;
    fs::write(path, bytes)
}

pub fn presentation(path: &Path) -> io::Result<()> {
    write(
        path,
        include_bytes!(concat!(env!("OUT_DIR"), "/Presentation.exe.z")),
    )
}
pub fn live_html(dir: &Path) -> io::Result<()> {
    for (name, bytes) in [
        (
            "LiveHtml.exe",
            include_bytes!(concat!(env!("OUT_DIR"), "/LiveHtml.exe.z")).as_slice(),
        ),
        (
            "WebView2Loader.dll",
            include_bytes!(concat!(env!("OUT_DIR"), "/WebView2Loader.dll.z")).as_slice(),
        ),
        (
            "Microsoft.Web.WebView2.Core.dll",
            include_bytes!(concat!(
                env!("OUT_DIR"),
                "/Microsoft.Web.WebView2.Core.dll.z"
            ))
            .as_slice(),
        ),
    ] {
        write(&dir.join(name), bytes)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn helpers_expand_to_the_original_offline_binaries() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        presentation(&dir.join("Presentation.exe")).unwrap();
        live_html(dir).unwrap();
        for (name, data) in [
            (
                "Presentation.exe",
                include_bytes!(concat!(env!("OUT_DIR"), "/Presentation.exe")).as_slice(),
            ),
            (
                "LiveHtml.exe",
                include_bytes!(concat!(env!("OUT_DIR"), "/LiveHtml.exe")).as_slice(),
            ),
            (
                "WebView2Loader.dll",
                include_bytes!("../vendor/webview2/WebView2Loader.dll").as_slice(),
            ),
            (
                "Microsoft.Web.WebView2.Core.dll",
                include_bytes!("../vendor/webview2/Microsoft.Web.WebView2.Core.dll").as_slice(),
            ),
        ] {
            assert!(fs::read(dir.join(name)).unwrap() == data, "{name}");
        }
        let invalid = dir.join("invalid");
        assert!(write(&invalid, b"bad payload").is_err());
        assert!(!invalid.exists());
    }
}
