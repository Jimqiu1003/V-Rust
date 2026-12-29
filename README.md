<img src="docs/assets/banner.svg" alt="V-Rust — 离线导播台与舞台播控" width="100%">

# V-Rust

**Windows x64 离线导播台与舞台播控台。** 控制台用 Rust 原生构建，动态 HTML 按需使用系统 WebView2，面向校园、报告厅和中小型活动的现场切播、节目单、PPT/PDF、混音与录制。

[![License](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-3b82f6.svg)](#许可证)
[![Rust](https://img.shields.io/badge/Rust-2024-orange.svg)](https://www.rust-lang.org)
[![Platform](https://img.shields.io/badge/platform-Windows%20x64-0078D4.svg)](#系统要求)
[![Release](https://img.shields.io/github/v/release/Jimqiu1003/V-Rust?include_prereleases&label=release)](https://github.com/Jimqiu1003/V-Rust/releases)

> **0.18.6 · Windows x64 离线彩排版**
>
> 完整版解压后运行 `V-Rust-0.18.6.exe`，无需另装 VC++ 运行库。Lite 版仍需自备 FFmpeg 和 FFprobe。本页所列文件为本地 0.18.6 构建，GitHub 公开版暂为 0.18.0。

内置 PPT 自动入场在预监显示静态结果，切到节目后再播放。切走再切回时保留当前页，并重新触发该页的自动开场。

**设置 → 素材播放** 默认记住 PPT 页码，视频和音乐从头开始。可在检查器为单个素材选择「跟随全局」「从头开始」或「记住页码 / 进度」。单素材设置随工程保存，实际位置仅在本次打开工程期间保留。节目单指定页码优先。
> 播放过载时优先保持时间线，过期帧可能被略过，仍计入“跳帧”。若持续音画不同步，请在彩排中排查解码能力及录制负载。
> 适合功能试用、活动彩排和二次开发。正式活动请保留现有播出方案与硬件备用信号；已知边界见[验证与限制](#验证与限制)。

![V-Rust 控制台](docs/assets/screenshot.png)

## 为什么是 V-Rust

- **离线可用**：不需要账号、订阅或联网；启动后直接读取本地素材。
- **原生界面**：Rust 2024 + egui + D3D11 自绘控制台，主程序禁止 unsafe。Win32 输出保护集中在 stage-window。动态网页由独立 WebView2 宿主处理。
- **双监看工作流**：PVW / PGM 分离，Cut / Fade / Dip / Wipe 与手动推杆，输入就绪才允许 TAKE。
- **节目单**：重复素材、备注、起始页、手动 / 跟随上条、保持末帧 / 循环 / 回到首帧 / 返回上一输入。
- **多类型输入**：视频、音乐、图片、字幕、PPT/PPTX/PDF/HTML、DirectShow 摄像机；非 16:9 素材保持比例。
- **三总线音频**：Program、BGM、Master 独立推子与峰值表，支持输入增益、静音、BGM 循环。
- **录制与直播**：独立节目窗口 + 主混音编码为 H.264 30 fps + AAC；支持本地分段 MP4 与 RTMP/RTMPS。
- **为现场设计**：应急锁定、黑场、主静音、冻结帧、独立输出窗口、彩排检查、恢复副本、同名归档保护、可改键、中英双语。

## 快速开始

### 下载

运行 `V-Rust-0.18.6-Setup-x64.exe`，选择新的或空的可写目录，在完成页选择是否创建桌面快捷方式。也可直接运行解压目录中的 `V-Rust-0.18.6.exe`。

**内置放映（预览版）**

- 拖入 PPTX、PPSX、PPTM 或 PPSM 即走内置引擎，无需 Office，不执行宏。先检查预监，Shift + Page Down 在预监逐次点击，TAKE 后用 Page Down 推进节目，Page Up 回退。输入页码可直接跳到该页开场。
- 支持按文字片段继承样式、基本表格、图片裁剪与镜像、部分形状和母版。按文件时长近似播放飞入、淡化、溶解、百叶窗、擦除、向外展开、轮辐和旋转缩放。自动步骤不占用手动点击计数。
- 支持按段落显隐，隐藏段落保留原位置。顶层对象可分别延迟、淡入、飞入和沿直线或三次贝塞尔路径移动。复杂组合、交互触发器、逐字、同一对象同时叠加多个效果和非标准运动路径仍可能偏离原稿。
- 已支持多栏、首行和悬挂缩进、数字编号、字距、上下标、旋转文本框和部分自动缩放。复杂图表、SmartArt、嵌入音视频、缺失字体和特殊排版仍需逐页预监。
- 旧二进制 PPT/PPS 请先另存为 PPTX 或 PDF。默认不启动外部 Office。仅需要旧格式兼容时，可在设置的演示文稿页面手动允许本次运行调用外部 Office。
- WPS、PowerPoint 与 Keynote 导出的 PPTX 走同一内置引擎。兼容 Strict 命名空间、POTX/POTM 模板和内部为 PresentationML 的 DPS/DPT。WPS 专有二进制请导出 PPTX 或 PDF。Keynote 文件仅支持压缩包中自带 QuickLook/Preview.pdf 的静态预览，页数以预览为准。没有 PDF 的 .key 请导出 PPTX 或 PDF。没有安装原字体时可能有字形差异。
- HTML/HTM 默认由系统 Edge 静态预览。支持 UTF-8、内联样式和 data 图片，文件限 32 MiB。导入和恢复工程不会自动执行课件脚本。脚本生成的页面在静态预览中可能为空。
- 拖入 [声与光示例](docs/Live-Show.html)，空闲时单独导入会自动选中并询问，点击「信任并播放动画」。批量导入或正在播出时请选中课件，若显示「HTML 静态」，点预监翻页栏的「动态放映」。仅对可信文件启用。使用系统 WebView2 Runtime 在独立临时配置中运行 CSS、Canvas 和 JavaScript，网页静音。预监确认后 TAKE，Page Up / Down 控制节目，Shift 控制预监。动态放映第一页可点「重播」重新加载原稿，重启片头动画。切回预监后可点「转静态」。选择仅在当前工程会话内沿用，重开工程需再次确认。
- 动态 HTML 渲染尺寸为 1920×1080。低配模式将后台预监取帧目标降到 15 fps，节目和手动转场目标保持 30 fps。实际帧率受硬件、课件复杂度和其他输出任务影响。
- 推荐自包含 16∶9 课件。动态模式允许本地 assets、images、css、js、fonts、media、dist 或同名 _files 子目录中的常用脚本、样式、字体与媒体，每个资源限 32 MiB。远程 CDN、嵌套网页、下载、弹窗、任意目录访问及直接鼠标交互不支持。可识别 Reveal、.slide、[data-slide]、section、.page。自定义脚本需支持左右方向键。脚本独有的碎片步骤、非标准页码与绝对跳页可能不一致。
- PPTX 遇到损坏图片、部分不支持的对象或动画超限，会尝试保留可用内容并在监视器标注降级。缺失字体、复杂图表、文件结构损坏等仍需人工预监。

**批量导入**

导入后，素材池会先显示文件名。点击「等待加载」卡片可让它优先进入对应队列，完成后再手动预监。PPT 和 PDF 的第一页就绪后即可预览，其他页面继续生成。正在播出时会减少后台并发，避免大量上传缩略图。

导入缓存默认保存在 `%LOCALAPPDATA%\V-Rust\import-cache`，包括文件路径、媒体信息、预览图和静态文档页面。目标容量 512 MiB，单项超过 128 MiB 时跳过。源文件仍须可访问。公用电脑处理敏感文件时，启动前设置 `VRUST_NO_IMPORT_CACHE=1` 可禁用磁盘缓存读写。关闭软件后可单独清空该目录。

**PPT 捕获合成（实验性）**

1. 先隔离观众屏，关闭 V-Rust 输出与录制。Office 启动可能短暂全屏，建议先在后台电脑彩排。
2. 导入 PPT，在预监中选好起始页。选择「输出 → PPT 捕获合成 / 停止」，确认后等待「Office 合成 · 仅画面」。保持放映窗口运行，不要最小化或调整尺寸。若焦点仍在 Office，切回 V-Rust。
3. 用 Shift + PageDown 在预监试下一步。确认画面后再开启输出，手动 CUT 或淡化切到节目。PageDown / PageUp 控制节目动画。节目单 GO 在捕获期间暂停使用。
4. 同一菜单停止捕获。正在播出的画面会保留最后一帧，切换到其他输入后释放。首次无画面或出现异常请保持备用信号，检查 Office 窗口后再试。

捕获模式只接入画面。Office 嵌入声音仍会独立播放，V-Rust 无法静音或录制这路声音。请提前移除嵌入音频并单独导入。Ctrl + Shift + P 仍为原生直出或停止，直出不受软件黑场控制。

以下为 0.18.6 的 Windows x64 下载文件。


从 [Releases](https://github.com/Jimqiu1003/V-Rust/releases) 查看已发布版本：

| 文件 | 说明 |
|---|---|
| `V-Rust-0.18.6-Setup-x64.exe` | 完整安装版，内置 FFmpeg/FFprobe，安装到当前用户目录 |
| `V-Rust-0.18.6-win64.zip` | 完整便携版，内置 FFmpeg/FFprobe，解压即用 |
| `V-Rust-0.18.6-win64-lite.zip` | Lite 便携版，仅含 V-Rust 本体与文档，使用已有的 FFmpeg/FFprobe |
| `V-Rust-0.18.6-SHA256SUMS.txt` | 发布包与 zip 的 SHA-256 校验值 |

完整版与 Lite 版二选一。完整包开箱即用；Lite 包面向已经配置好 FFmpeg 的电脑，无网络学校电脑的配置与后续“只更新 V-Rust 本体”的步骤见 [docs/LITE.md](docs/LITE.md)。发布包未做代码签名，首次运行可能出现 SmartScreen 提示；请在 PowerShell 中核对哈希：

```powershell
Get-FileHash .\V-Rust-0.18.6-Setup-x64.exe -Algorithm SHA256
Get-FileHash .\V-Rust-0.18.6-win64.zip -Algorithm SHA256
Get-FileHash .\V-Rust-0.18.6-win64-lite.zip -Algorithm SHA256
```

便携包内另有 `SHA256SUMS.txt`，覆盖目录里的全部载荷文件。

### 系统要求

- Windows 10 1809+ 或 Windows 11，64 位
- 建议使用支持 D3D11 的显卡驱动，Glow 回退路径需要 OpenGL 3.3
- 使用微软雅黑字体与默认音频输出设备
- 可执行文件静态链接 C/C++ 运行库；完整便携包与安装包自带 FFmpeg / FFprobe，无需配置 PATH；Lite 包需已有 FFmpeg / FFprobe（同目录或 PATH）

### 第一次上手

1. 启动后 Program 为黑场。点击「晨曦」或拖入视频，在左侧 PVW 中确认画面。
2. 按 `F9` 直切，`F10` 淡化；`F8` 按当前面板执行 GO。
3. 在「素材 / 节目单」中编排节目单；双击行编辑备注、起始页、触发与结束方式。
4. 按 `F11` 冻结节目帧（声音继续），按 `F12` 进入应急黑场静音并锁定切换。
5. 「显示输出」只允许独立扩展屏。系统主屏与控制台所在屏都不可选。目标丢失或变成控制屏会关闭输出，请重新选屏。输出保护只作用于节目窗口，Win+Tab、虚拟桌面、锁屏及系统安全界面仍需实机彩排。
6. 录制或推流在底栏「录制 / 推流」中确认后启动；未开输出时使用隐藏画布。已开外屏时不要改变尺寸，目标丢失会结束录制。
7. 设置 → 画面与投屏：`输出 / 录制帧率` 默认自动跟随当前节目源，也可手动选择 23.976 / 24 / 25 / 29.97 / 30 / 50 / 59.94 / 60；`录制 / 推流高度` 可选自动、720p、1080p、1440p、2160p（宽度按输出比例自动计算）。
8. 设置 → 性能：查看当前节目源/输出帧率、解码/提交/跳帧/首帧、硬件软解回退状态。老机器卡顿时可勾选「低配性能模式」，将内部解码降到 960×540（新载入或重新定位的视频生效，输出仍按所选帧率/高度）。
9. 设置 → 性能 → 性能测试：点击「开始性能测试（10 秒）」，以当前解码策略、低配模式、输出帧率和录制高度运行 1080p H.264/AAC 测试场景（含本地录制编码）。测试在独立进程中进行，不改动当前工程；完成后显示 A/B/C/D 结论与统计。

完整快捷键与现场流程见应用内「快捷键与操作」面板；也可参考[操作速览](#操作速览)。

## 功能地图

| 区域 | 能力 |
|---|---|
| **输入与素材池** | 拖拽导入、分类筛选、搜索、缩略图/列表、拖拽排序、重复输入、移除仅移出工程、右键重新定位、离线检查 |
| **双监看** | PVW/PGM 独立画面与音频状态；点击刻度条定位；静帧隐藏时间轴；转场期间保留旧帧 |
| **转场与切换** | Cut、Fade、Dip to Black、Wipe；250/500/1000 ms 或自定义 100–3000 ms；手动 T-Bar 拖到末端提交 |
| **节目单** | 重复素材、备注、起始页、手动/跟随、保持末帧/循环/回到首帧/返回上一输入；仅就绪后执行 |
| **文档与演示** | 内置 PPTX/PPSX 逐步合成，HTML 静态或动态放映，PDF 和旧 PPT 静态翻页；Office 原生直出保留动画与嵌入影音（不进入录制/推流/混音） |
| **画中画** | 4 路独立视频画中画，静音播放；与节目/PGM 叠加合成 |
| **音频** | Program / BGM / Master dB 推子、峰值保持、输入增益与静音、BGM 独立播放与循环、独立静音监看 |
| **输出** | 独立输出窗口、显示器枚举与自动投屏、识别图确认、画幅 16:9/4:3/16:10/21:9/9:16、Fill/Contain/Stretch/Tile/Center |
| **录制与直播** | H.264 ultrafast 30 fps + AAC 160k；分段 MP4；RTMP/RTMPS 二次确认；不覆盖同名文件；停止并完成封装 |
| **工作区** | Studio / Event / Compact 预设；可拖动分区、双击复位；宽屏/窄屏/竖屏自适应；面板比例随工程保存 |
| **工程与恢复** | `.vrust` JSON 工程；原子写；每 20 秒最多三代恢复副本；缺失素材重新定位；归档到 `media/`；可改键与界面语言 |
| **帧率与输出尺寸** | 视频按源原生帧率解码调度（25/29.97/59.94 等精确有理数帧率）；输出/录制帧率自动或手动；录制/推流高度可选 720p–2160p，宽度按捕获比例计算 |
| **性能与诊断** | 设置 → 性能页显示解码路径、帧率、解码/提交/跳帧/首帧统计；跳帧时状态栏警示；可选低配性能模式（内部解码 960×540）；内置 10 秒性能测试（按当前设置运行 1080p 场景并给出 A/B/C/D 结论） |

## 操作速览

| 快捷键 | 动作 |
|---|---|
| `F8` | GO：媒体池切到下一项；节目单执行当前行 |
| `F9` / `F10` | 直切 / 淡化到节目 |
| `F11` | 冻结 / 解除冻结当前节目帧（音频继续） |
| `F12` | 应急：黑场、主静音并锁定切换（需确认恢复） |
| `←` / `→` | 按顺序预备上一项 / 下一项 |
| `Shift + Page Up/Down` | 预监翻页；单独 `Page Up/Down` 翻节目页 |
| `Ctrl + O` | 导入媒体文件 |
| `Ctrl + S` | 另存工程 |
| `Ctrl + T` | 启停倒计时（默认 300 秒） |
| `Ctrl + Shift + R` | 打开最近的恢复副本 |
| `Ctrl + Shift + A` | 归档素材到所选目录的 `media/` |
| `Ctrl + Shift + P` | Office 原生直出 / 停止 |

快捷键可在应用内逐项改绑；`F12` 与系统导航键保留为不可占用。

## 从源码构建

环境：Rust stable（MSVC 工具链，edition 2024）、Windows x64；运行 `check.ps1` 需要 `ffmpeg`/`ffprobe` 在 PATH 中；构建内置渲染器需要 Windows .NET Framework 4.x 的 x64 csc.exe，构建安装包需要 NSIS（`makensis.exe`）。

```powershell
git clone https://github.com/Jimqiu1003/V-Rust.git
cd V-Rust

# 开发验证（默认启用 smoke 测试入口）
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\check.ps1
# 追加双窗口 30 秒烟测，写出 console.png / smoke.json
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\check.ps1 -Window

# 正式发行构建（移除 smoke 入口，静态链接 MSVC 运行库）
pwsh -NoProfile -File scripts\build-portable.ps1

# 便携包与 NSIS 安装包
pwsh -NoProfile -File scripts\package.ps1
pwsh -NoProfile -File scripts\installer.ps1
```

`package.ps1` 会生成完整包与 Lite 包两个 zip（使用 .NET `SmallestSize` 最高 Deflate 压缩；Windows PowerShell 5.1 自动回退 `Optimal`，建议用 `pwsh`），并从 `dist` 中最近的旧包复制 FFmpeg/FFprobe 与许可文本；也可用 `VRUST_MEDIA_DIR` 指定运行时目录。Lite 包只含本体、文档与校验清单。`installer.ps1` 接受 `-Compiler` 指定 `makensis.exe`。

### 测试边界

- 默认 `cargo test` 运行不依赖外部素材的单元、属性与文档测试。
- `scripts/check.ps1` 生成 3 秒 1080p H.264/AAC 夹具，运行 FFmpeg 解码、PDF 渲染与全部非 Office 交互测试。
- Office 原生直出测试是显式忽略项，需设置 `VRUST_OFFICE_FIXTURE` 指向静态 3 页演示文稿并单独运行：

```powershell
$env:VRUST_OFFICE_FIXTURE = "C:\path\to\three-slide.pptx"
cargo test --locked --release -- --ignored office_smoke --nocapture
```

- GitHub Actions 的 Windows CI 运行格式、测试、文档测试、Clippy 与无默认 feature 构建；不运行需要本机 Office/FFmpeg 夹具的显式忽略项。
- 复现低端机：可用 `VRUST_CORES=8`（或 4）叠加系统 CPU 亲和性限制，让 V-Rust 的线程预算按学校档位分配；Windows 的 `available_parallelism` 不会自动读取进程亲和性，因此该环境变量用于把 CPU 配额与线程预算对齐。

## 验证与限制

**0.18.6 验证与已知限制** 见 [开发与现场交接](docs/HALL.md)。4K 录制仍有跳帧，正式演出前请在目标设备上彩排。

**历史版本 0.8.2 本地验证**：`scripts/check.ps1` 通过 70 项 Rust 测试 + 1 项文档测试；生成并验证 25fps、29.97fps、59.94fps 夹具，确认解码输出帧数与源帧率一致。独立进程性能测试 10 秒运行通过（25fps / 1080p / 录制编码：读取 253 帧、跳帧 0、1 个编码复用帧，结论 A）。受限复测（4 个现代性能核/8 线程 + Intel 集显 + 硬件解码 + 25fps/1080p 录制编码）：默认低配关闭为 **B · 可用**（丢帧 1.6%–2.0%，编码复用 7 帧）；开启低配性能模式为 **B · 可用**（丢帧 0.79%，编码复用 3 帧）。详情见 [docs/releases/0.8.2.md](docs/releases/0.8.2.md)。`cargo fmt --check`、`cargo clippy -D warnings` 与 release 构建通过。

**尚未完成或未在本次验证中覆盖**：

- 8 小时连续录制/推流 soak、实体采集卡、外部直播平台断线恢复与整场稳定性
- 双屏不同 DPI 热插拔、音频设备掉线、物理大屏与扬声器的现场核对
- Office 原生直出的 WPS 兼容性、动画/嵌入影音全矩阵、宿主卡死接管
- 长时间 4K/高码率多路解码与硬件编码器矩阵
- 代码签名、自动更新与正式生产 SLA

这是一个诚实标注边界的**彩排候选**。关键活动请同时准备独立备用信号与硬件切换方案。

## 架构

```text
媒体文件 / 摄像机
      │ ffprobe（元数据）  ffmpeg（保持比例解码 RGB / PCM）
      ▼
Deck（播放头、解码队列、纹理） ──► PVW / PGM / 4 路画中画
      │                                  │
      │                                  ├─► 独立输出窗口（Win32 + D3D11）
      │                                  └─► 录制 / RTMP（回读 RGBA + TCP 音频 → ffmpeg）
      ▼
Audio（WASAPI 回调、峰值、Program / BGM / Master 三总线）

Console（Bus、Cue Sheet、Jobs、对话框、快捷键、工程快照）
```

更细的模块职责、线程模型与安全边界见 [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)。

## 路线图

后续计划记录在 [docs/ROADMAP.md](docs/ROADMAP.md)。长期专项是**自建 V-Rust 专用精简 FFmpeg 发行版**，目标把完整离线包压到当前体积的几分之一；当前先用完整包 + Lite 包 + 最高压缩 zip 过渡。该专项尚未开始。

## 许可证

V-Rust 源码采用 **MIT OR Apache-2.0** 双许可：

- [LICENSE-MIT](LICENSE-MIT)
- [LICENSE-APACHE](LICENSE-APACHE)

**FFmpeg 注意**：完整发行包内置的 `ffmpeg.exe` / `ffprobe.exe` 来自 Gyan FFmpeg 9.1 full build（`--enable-gpl --enable-version3`），以 **GPLv3** 分发，随包附带 `FFmpeg-LICENSE.txt`。它们作为独立进程调用，不链接进 V-Rust 可执行文件。重新分发带 FFmpeg 的安装包/便携包时，请遵守 GPLv3 的源码提供等义务；Lite 包不包含 FFmpeg 二进制。详见 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。

## 参与贡献

欢迎缺陷报告、可复现的测试与聚焦的 PR。请先阅读 [CONTRIBUTING.md](CONTRIBUTING.md)；安全问题请按 [SECURITY.md](SECURITY.md) 私密报告。

---

<details>
<summary><strong>English summary</strong></summary>

**V-Rust** is an offline, native Windows x64 live production console written in Rust 2024 with egui + D3D11. It provides PVW/PGM switching, transitions, cue sheets, PPT/PDF and Office playback, DirectShow camera input, a three-bus audio mixer, recording and RTMP streaming — without an account or subscription. Optional live HTML uses the system WebView2 runtime.

- **Status**: 0.18.6, open-source preview / rehearsal candidate. Not yet validated for full-show production; keep a backup signal path.
- **Download**: see [Releases](https://github.com/Jimqiu1003/V-Rust/releases). Packages are unsigned; verify SHA-256 before running.
- **Portable build**: `pwsh -NoProfile -File scripts/build-portable.ps1`; see [CONTRIBUTING.md](CONTRIBUTING.md).
- **License**: source is dual-licensed **MIT OR Apache-2.0**. Bundled FFmpeg/FFprobe binaries are GPLv3 (Gyan 9.1 full build) and are invoked as separate processes; see [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

</details>
