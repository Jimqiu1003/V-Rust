# 参与贡献

感谢愿意改进 V-Rust。项目目前是 Windows x64 的开源预览版，欢迎缺陷报告、可复现的测试和聚焦的拉取请求。

## 开发环境

- Windows 10 1809+ / Windows 11 x64
- Rust stable（edition 2024，MSVC 工具链）
- FFmpeg / FFprobe 在 `PATH` 中（`scripts/check.ps1` 需要）
- 可选：NSIS（`makensis.exe`，构建安装包）

```powershell
cargo build --release --locked
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\check.ps1
```

`check.ps1` 会生成 3 秒 H.264/AAC 夹具并运行格式、单元/属性、文档、FFmpeg、PDF 和 Clippy 检查；`-Window` 额外启动双窗口约 30 秒并写出 `console.png` / `smoke.json`。需要 Office 原生直出的交互测试是显式忽略项，设置 `VRUST_OFFICE_FIXTURE` 后单独运行：

```powershell
$env:VRUST_OFFICE_FIXTURE = "C:\path\to\three-slide.pptx"
cargo test --locked --release -- --ignored office_smoke --nocapture
```

## 提交前

- `cargo fmt --check`
- `cargo clippy --locked --release --all-targets -- -D warnings`
- `cargo test --locked --release --all-targets`
- 如果改动涉及 FFmpeg/PDF/Office/录制，运行对应夹具或说明未覆盖的实机风险。

## 约束

- 保持 `#![forbid(unsafe_code)]`；需要 Win32/COM 的能力放在独立 PowerShell 桥或独立 crate 中评审。
- 不把真实活动素材、个人路径、账号、推流密钥或未授权的截图/文档提交进仓库。测试夹具应可生成，或明确标注授权来源。
- 用户可见文案保持中英双语成对；新增行为需要同步 README/CHANGELOG。
- 一个 PR 聚焦一个问题，附复现步骤与验证结果。不要混入无关重排或大规模格式化。

## 许可

除非另有明确说明，你有意提交给本项目的贡献将按 **MIT OR Apache-2.0** 双许可提供，与项目现有许可一致。请只提交你有权按此许可贡献的代码或文档。
