# Third-party notices

V-Rust's own source code is licensed under **MIT OR Apache-2.0** (see
`LICENSE-MIT` and `LICENSE-APACHE`). The following components are distributed
under their own terms.

## FFmpeg and FFprobe (full release packages only)

The **full** Windows release packages bundle unmodified binaries from the
[Gyan Doshi FFmpeg build](https://www.gyan.dev/ffmpeg/builds/):

- `ffmpeg.exe` / `ffprobe.exe`: **FFmpeg 9.1-full_build-www.gyan.dev**
- The **Lite** packages do not bundle FFmpeg/FFprobe; users supply their own
  compatible binaries beside the executable or on `PATH` (see `docs/LITE.md`).
- The build is configured with `--enable-gpl --enable-version3`, so the
  binaries are licensed under the **GNU General Public License, version 3**.
- The full license text ships with each full release as `FFmpeg-LICENSE.txt`.
- Corresponding FFmpeg source code and build information are available from
  <https://ffmpeg.org/download.html> and
  <https://www.gyan.dev/ffmpeg/builds/>.
- V-Rust invokes these binaries as separate processes. They are not linked
  into the V-Rust executable.

If you redistribute a full release package, keep `FFmpeg-LICENSE.txt` and the
FFmpeg/FFprobe binaries together and comply with GPLv3, including its
source-offer requirements. If you need a permissively licensed binary
distribution, build a package without FFmpeg or replace it with an LGPL build.

## Rust dependencies

Rust crate dependencies are pinned in `Cargo.lock` and remain under their
respective licenses. The direct dependencies are:

- `eframe` / `egui` — MIT OR Apache-2.0
- `rfd` — MIT
- `cpal` — Apache-2.0
- `crossbeam-channel` — MIT OR Apache-2.0
- `serde`, `serde_json` — MIT OR Apache-2.0
- `png` — MIT OR Apache-2.0
- `tempfile` — MIT OR Apache-2.0
- `image` — MIT OR Apache-2.0
- `proptest` (tests) — MIT OR Apache-2.0

Refer to each crate's `Cargo.toml`/LICENSE files for the full terms.
