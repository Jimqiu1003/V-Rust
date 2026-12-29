# 参与 V-Rust 开发

欢迎提交能复现的缺陷、演示文稿兼容样例和聚焦单一问题的改动。先检查[现有 Issue](https://github.com/Jimqiu1003/V-Rust/issues)，安全问题请按[私密报告流程](SECURITY.md)处理。

## 开始

准备 Windows x64、Rust stable MSVC（edition 2024）、Visual Studio C++ 生成工具和 Windows SDK。文稿助手使用系统 x64 .NET Framework 编译器和 WPF。完整多媒体复测需要 PATH 中有 FFmpeg 和 FFprobe，HTML 还需要 Edge 与 WebView2。

```powershell
cargo build --locked --release
cargo fmt --all --check
cargo test --locked --release --workspace --all-targets
cargo test --locked --release --workspace --doc
cargo clippy --locked --release --workspace --all-targets -- -D warnings
pwsh -NoProfile -File scripts/check-docs.ps1
```

按变更内容运行[媒体、菜单、课件与发布包检查](docs/TESTING.md)。[架构](docs/ARCHITECTURE.md)说明图像、音频和播放时钟如何协作。[现场检查](docs/HALL.md)列出需要实机复核的流程。

## 提交改动

- 分支从最新 `main` 建立。说明触发条件、修改理由与回归用例。性能报告要列出构建方式、输入格式、硬件、样本量、计时范围和对照版本。
- 保留旧工程读取、应急锁、冻结、黑场、静音、输出确认和失败时的保画面行为。根 crate 维持 `#![forbid(unsafe_code)]`。Win32 与 COM 的原生边界在 `stage-gpu` 和 `stage-window`。
- 操作员可见的内容同步中英文。界面修复请检查紧凑窗口和高 DPI。调整文档渲染时核对缓存版本与旧项目恢复。
- 使用可再生成或明确获准分发的测试夹具。请勿提交真实活动素材、个人路径、云端密钥、真实投屏画面、录屏或测试输出。
- 同步受影响的指南、README 和 [CHANGELOG](CHANGELOG.md)。PR 说明哪些步骤实际执行、哪些仍需设备或现场确认。

## 发布维护

同步 `Cargo.toml`、`Cargo.lock`、双语首页、横幅、下载文件名、指南和对应的发布记录。验证便携包、安装器、校验清单后，再核对标签、主分支与实际发布附件。仓库中保留合成测试和汇总数据，私人课件及逐帧报告仅保存在本机。

除非另有明确说明，提交给本仓库的贡献按 **MIT OR Apache-2.0** 双许可提供。只提交有权按此许可贡献的代码或文档。
