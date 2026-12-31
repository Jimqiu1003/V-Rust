# Third-party notices

V-Rust's own source code is licensed under **MIT OR Apache-2.0** (see
`LICENSE-MIT` and `LICENSE-APACHE`). The following components are distributed
under their own terms.

## FFmpeg and FFprobe (full release packages only)

The **full** Windows release packages bundle unmodified binaries from the
[Gyan Doshi FFmpeg build](https://www.gyan.dev/ffmpeg/builds/):

- The 0.19.1 full package uses [Gyan FFmpeg 9.1 full shared](https://github.com/GyanD/codexffmpeg/releases/tag/9.1). It includes `ffmpeg.exe`, `ffprobe.exe`, `avcodec-63.dll`, `avdevice-63.dll`, `avfilter-12.dll`, `avformat-63.dll`, `avutil-61.dll`, `swresample-7.dll` and `swscale-10.dll`.
- The original archive `ffmpeg-9.1-full_build-shared.7z` has [SHA-256](https://www.gyan.dev/ffmpeg/builds/packages/ffmpeg-9.1-full_build-shared.7z.sha256) `6bc6f09cd4379ed914489728044c1e0115861a9d47f7a1c07d71b8bec02708d7`.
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
FFmpeg/FFprobe binaries and their companion libraries together and comply with GPLv3, including its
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


## Microsoft.Web.WebView2 1.0.2903.40

https://www.nuget.org/packages/Microsoft.Web.WebView2/1.0.2903.40

Copyright (C) Microsoft Corporation. All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are
met:

   * Redistributions of source code must retain the above copyright
notice, this list of conditions and the following disclaimer.
   * Redistributions in binary form must reproduce the above
copyright notice, this list of conditions and the following disclaimer
in the documentation and/or other materials provided with the
distribution.
   * The name of Microsoft Corporation, or the names of its contributors
may not be used to endorse or promote products derived from this
software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
"AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT
LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR
A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT
OWNER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT
LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE,
DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY
THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
