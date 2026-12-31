<img src="docs/assets/banner.svg" alt="V-Rust 离线导播台与舞台播控" width="100%">

# V-Rust

[English](README.en.md) · [下载预发布版 0.19.2](https://github.com/Jimqiu1003/V-Rust/releases/tag/v0.19.2) · [操作手册](docs/OPERATOR.md) · [按键速查](docs/assets/controls-zh.png) · [版本记录](CHANGELOG.md) · [反馈问题](https://github.com/Jimqiu1003/V-Rust/issues/new/choose)

**在一台 Windows 电脑上，预监下一项、切换大屏、混音并录制节目。** V-Rust 面向校园活动、报告厅和小型演出。可以按节目单走完整场，也可以临时从素材库切入一页 PPT、一段视频或一张字幕。日常导播与本地录制可离线使用，无需登录。

![V-Rust 深色控制台，左侧预监、中间转场、右侧节目，下方为素材库与三路调音台](docs/assets/screenshot.png)

## 0.19.2 预发布版

供离线彩排和人工测试。请先备份设置，用工程副本试用。正式活动请保留[上一稳定版 0.18.9](https://github.com/Jimqiu1003/V-Rust/releases/tag/v0.18.9)和独立备录。

- 单独拖入 `.vrust` 或在「添加输入」中选择它，即可打开工程。已有工程可直接用「文件 → 打开工程」。旧工程无需转换。混选工程与媒体会提示分开操作。
- `Ctrl + S` 保存当前工程，`Ctrl + Shift + S` 另存副本。移动工程目录时可保留相对路径。详见[工程规范与恢复](docs/PROJECTS.md)。
- 主页保留一处素材区。工程命令和设置在「文件」，调音台和检查器在「视图」。双击素材调整输入设置。输出、黑场、主静音与 F12 保持可见。
- 完整包中的 FFmpeg、FFprobe 和七个 DLL 必须放在一起。录制前核对实际扬声器，结束后检查声音完整性并回放。

[查看 0.19.2 的改动与复测范围](docs/releases/0.19.2.md) · [现场清单](docs/HALL.md)

## Windows x64 下载 · 0.19.2 预发布版

首次使用或准备离线电脑，建议下载完整便携包。把整个 ZIP 解压到可写目录，双击 `V-Rust-0.19.2.exe`。完整包附带 FFmpeg、FFprobe，主程序静态链接 MSVC 运行库。

| 下载 | 适用场景 |
| --- | --- |
| [完整便携包 · ZIP](https://github.com/Jimqiu1003/V-Rust/releases/download/v0.19.2/V-Rust-0.19.2-win64.zip) | U 盘转移、无管理员权限、离线彩排 |
| [当前用户安装器 · EXE](https://github.com/Jimqiu1003/V-Rust/releases/download/v0.19.2/V-Rust-0.19.2-Setup-x64.exe) | 固定导播机，需要开始菜单快捷方式 |
| [Lite 便携包 · ZIP](https://github.com/Jimqiu1003/V-Rust/releases/download/v0.19.2/V-Rust-0.19.2-win64-lite.zip) | 已有可用的 FFmpeg 和 FFprobe，见 [Lite 配置](docs/LITE.md) |
| [SHA-256 清单](https://github.com/Jimqiu1003/V-Rust/releases/download/v0.19.2/V-Rust-0.19.2-SHA256SUMS.txt) | 校验上面三个文件 |

目标为 Windows 10 1809 及以上或 Windows 11 x64，推荐 Direct3D 11。演示文稿原字体、动态 HTML 用的 WebView2 和可选 Office 功能各有独立要求。发布包未签名，请先[核对文件与运行条件](docs/OPERATOR.md#安装与验证)。

## 第一次彩排

1. **准备。** 拖入图片、视频、音乐、PPTX 或 PDF。也可以在「视图」中添加内置画面，离线练习。
2. **预监。** 单击素材，在左侧 PVW 查看。用 `Shift + Page Down` 试翻预监，再按 `F9` 直切或 `F10` 淡化到右侧 PGM。
3. **播出。** 确认扩展屏和信号路径后，再选择输出屏并核对识别图。`Page Up / Down` 控制节目。编排节目单后，`F8` 执行当前条目。
4. **应急。** `F11` 冻结节目画面，声音继续。`F12` 立即黑场、主静音并锁定切换。恢复需要确认。外部 Office 直出需要另外核对大屏和声音。

## 上一版 0.18.9 更新重点

- **演示文稿**　PPT 默认记住页码，音乐和视频默认从头开始。设置可改全局行为，单个输入可覆盖。自动入场在切到节目时播放，再次切入可重播。
- **画面与动画**　修正中英混排基线、渐变、透明色、阴影和倒影，改进路径、加减速、轮辐与旋转缩放。移动照片时复用静止区域。保留专用视频、音乐输入的控制能力。
- **现场操作**　输出开关与选屏分开，转场区突出执行键，手动推杆可按 Esc 取消。六个主菜单分别排版。八页设置支持搜索，紧凑窗口可滚动操作。通过「帮助 → 快捷键」切换界面语言。
- **播放与录制**　按视频时钟更新画面。录制采用异步回读，音频和画面通过同一条管道交给 FFmpeg。修复 Lite 使用外部媒体工具时出现的音频管道中断。

0.18.9 汇总了 0.18.0 之后的开发版本。[阅读发布说明与验证边界](docs/releases/0.18.9.md)。

## 按需查阅

| 想做什么 | 从这里开始 |
| --- | --- |
| 配置离线电脑、音频、录制和直播 | [操作手册](docs/OPERATOR.md) · [Lite 配置](docs/LITE.md) |
| 播放课件、处理字体或动画差异 | [演示文稿指南](docs/PRESENTATIONS.md) · [HTML 示例](docs/Live-Show.html) |
| 上台前确认设备、备用信号和风险 | [现场检查与交接](docs/HALL.md) |
| 构建、测试或提交修复 | [参与贡献](CONTRIBUTING.md) · [架构](docs/ARCHITECTURE.md) · [复测方法](docs/TESTING.md) |
| 选择校园播控或多机位方案 | [V-Rust 与 vMix 工作流及同机测试](docs/COMPARISON.md) |
| 了解计划与历史 | [路线图](docs/ROADMAP.md) · [全部版本](https://github.com/Jimqiu1003/V-Rust/releases) |

当前为**开源彩排版**。复杂课件需逐页预监。内嵌影音建议单独导入。开发机和虚拟机测试无法替代目标显卡、扩展屏、音响和整场时长的验收。正式活动请准备独立备用信号。

源码可按 [MIT](LICENSE-MIT) 或 [Apache-2.0](LICENSE-APACHE) 使用。完整包中的 FFmpeg 和 FFprobe 为独立程序，许可见 [第三方说明](THIRD_PARTY_NOTICES.md)。安全问题请按 [SECURITY.md](SECURITY.md) 私密报告。
