# V-Rust

[简体中文](README.md) · [Pre-release 0.19.1](https://github.com/Jimqiu1003/V-Rust/releases/tag/v0.19.1) · [Control reference](docs/assets/controls-en.png) · [Change history](CHANGELOG.md) · [Report a problem](https://github.com/Jimqiu1003/V-Rust/issues/new/choose)

**Run a school assembly, lecture or small stage show from a Windows PC.** Check the next input in Preview, take it to Program, mix audio and record locally. You can work offline without an account. The console uses Rust, egui and Direct3D 11, with an OpenGL fallback.

![English console with dual monitors, transition controls, media pool and audio mixer](docs/assets/console-en.png)

## 0.19.1 pre-release

For offline rehearsals and manual testing. Back up settings and work with a copy of each show. Keep [stable version 0.18.9](https://github.com/Jimqiu1003/V-Rust/releases/tag/v0.18.9) and an independent recorder available.

- F12 works from the console and its separate monitor. H.264 scene detection reduces residual pixels after a cut to black. Recording, streaming and finalization guard the active show. A temporary dialog can delay a clip-end action. A manual switch or emergency cancels the pending action.
- Recording uses a software mix if the selected monitor is offline. Check the venue speakers separately and review the delivery report before trusting a recording.
- Local recording buffers brief stalls in memory before spilling to disk. If recording stops under sustained pressure, check the partial file.
- D3D11 queues track frame size. Large image libraries keep thumbnails in the media pool and load full frames on demand.

[Release notes](docs/releases/0.19.1.md) · [Venue checklist](docs/HALL.md)

## Windows x64 downloads for 0.19.1 pre-release

| Download | When to use it |
| --- | --- |
| [Full portable ZIP](https://github.com/Jimqiu1003/V-Rust/releases/download/v0.19.1/V-Rust-0.19.1-win64.zip) | First use and offline PCs. Keep FFmpeg, FFprobe and all seven shared DLLs together. |
| [Installer](https://github.com/Jimqiu1003/V-Rust/releases/download/v0.19.1/V-Rust-0.19.1-Setup-x64.exe) | Per-user installation in a new or empty directory. |
| [Lite ZIP](https://github.com/Jimqiu1003/V-Rust/releases/download/v0.19.1/V-Rust-0.19.1-win64-lite.zip) | Bring compatible FFmpeg and FFprobe binaries alongside the app or on PATH. |
| [SHA-256 manifest](https://github.com/Jimqiu1003/V-Rust/releases/download/v0.19.1/V-Rust-0.19.1-SHA256SUMS.txt) | Compare the checksum of your download before opening it. |

Target Windows 10 1809+ or Windows 11 x64. The application statically links the MSVC runtime. Releases are unsigned. Use `Get-FileHash .\V-Rust-0.19.1-win64.zip` in PowerShell and compare it with the manifest. Extract the entire ZIP to a writable folder and start `V-Rust-0.19.1.exe`. In the Chinese interface, open **帮助 → 快捷键 → English** to switch languages.

## First rehearsal

1. Drag a video, still, song, PPTX or PDF into the media pool. To practice offline, use **View → Add built-in visuals**.
2. Select a source in Preview (PVW). Use `Shift + Page Up / Down` on preview slides. `F9` cuts to Program (PGM), `F10` fades and `F8` runs GO for the active pool or cue sheet.
3. Check the projected picture and sound before the audience enters. Use a separate extended display, identify it and verify the output. Use `Page Up / Down` to advance Program.
4. `F11` freezes the picture while audio continues. `F12` blacks out and mutes Program, then locks switching until confirmed recovery. **Direct Office output bypasses this mixer.** Verify external video and audio separately.
5. Use **Record & live** for H.264/AAC recording or streaming. A recording can use the internal canvas with external output off. Keep your stream key private.

Use the arrow next to **Show output** for routing and screen identification. **Panic** locks both the picture and master mute. Confirming **Restore** preserves any manual blackout or mute already in effect. For a manual fade, drag the T-bar with the primary mouse button, then release at 96% or above to take. Release earlier or press `Esc` to cancel.

## Slides and playback

Built-in PPTX playback requires no Office installation. Auto-entrances run on take. By default PowerPoint inputs remember the current slide, while video and audio restart. Use **Settings → Input playback** for the default or override it in **Input settings**. A cue's explicit start page wins. Positions last for the current session.

The renderer approximates PowerPoint effects. Fonts, anti-aliasing, random transitions, complex triggers and motion paths can differ. Import embedded audio or video as separate inputs for reliable controls. Legacy conversion uses an optional installed Office host. Live HTML uses the system WebView2 runtime and requires an explicit trust decision.

The 0.18.9 release includes the intervening development revisions after 0.18.0, with improved typography, picture effects, animation compositing, offline packaging and menu navigation. This is a rehearsal build. Keep a backup signal and validate the actual display, speakers, GPU, recording and full show duration on site.

Recording now pairs each video frame with its PCM samples in a single FFmpeg input. The render thread hands off a GPU snapshot to the writer. Full and Lite share this path. Lite still requires FFmpeg and FFprobe. For compatibility, start with `VRUST_GPU=system` to keep the system's adapter choice.

See the [workflow comparison and local playback measurements](docs/COMPARISON.md) (Chinese) for the scope of the vMix 26 tests and PowerPoint import differences across versions.

## Development

Use a stable Rust MSVC toolchain, Visual Studio C++ build tools and the x64 .NET Framework compiler. The media checks also require FFmpeg and FFprobe.

```powershell
cargo test --locked --release --workspace --all-targets
pwsh -NoProfile -File scripts\check.ps1
pwsh -NoProfile -File scripts\build-portable.ps1
```

See [contributing](CONTRIBUTING.md), [testing](docs/TESTING.md) and [architecture](docs/ARCHITECTURE.md). V-Rust source is available under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE). Bundled FFmpeg and FFprobe are separate programs with their own license. See [third-party notices](THIRD_PARTY_NOTICES.md) and [security reporting](SECURITY.md).
