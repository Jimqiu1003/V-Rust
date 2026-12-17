# 架构说明

V-Rust 是单进程的 Windows 原生桌面应用：Rust 2024 负责控制台、状态机、时间线与持久化，egui/eframe（Glow 后端）负责绘制，FFmpeg/FFprobe 作为独立子进程负责解码与编码，CPAL 负责默认输出设备上的混音。项目源码启用 `#![forbid(unsafe_code)]`。

## 运行时边界

```text
媒体文件 / 摄像机
      │  ffprobe（元数据）  ffmpeg（解码为 RGB / PCM）
      ▼
Deck（播放头、解码队列、纹理） ──► Preview / Program / 4 路画中画
      │                                  │
      │                                  ├─► 独立输出窗口（Win32 + Glow）
      │                                  └─► 录制 / RTMP（回读 RGBA + TCP 音频 → ffmpeg）
      ▼
Audio（WASAPI 回调、峰值、BGM/Program/Master 三总线）

Console（Bus、Cue Sheet、Jobs、对话框、快捷键、工程快照）
```

## 模块

| 模块 | 职责 |
|---|---|
| `lib.rs` | 与 UI 无关的 `Bus` 路由、转场层计算与属性测试 |
| `main.rs` | `Console` 状态、TAKE/GO、快捷键、转场、计数器和生命周期 |
| `media.rs` | FFmpeg/FFprobe 探测、保持宽高比的解码帧、音频块、摄像机输入 |
| `deck.rs` | 单个播放头：解码队列、纹理、时钟、循环与页面加载 |
| `audio.rs` | CPAL 回调、三总线混音、峰值保持、音频时钟、编码 tap |
| `encoder.rs` | 节目窗口回读、H.264/AAC 录制与 RTMP 推流、停止封装 |
| `pages.rs` / `slides.rs` | PPT/PDF 静态渲染、Office 原生直出宿主与翻页协议 |
| `project.rs` | 工程快照/原子写、恢复副本轮转、媒体归档、后台任务与事件 |
| `cue.rs` | 节目单、触发方式、结束行为、Follow/Return 状态 |
| `controls.rs` / `library.rs` / `mixer.rs` / `switcher.rs` | 素材池、输入工具、调音台、转场控制 |
| `layout.rs` / `console.rs` / `toolbar.rs` / `auxiliary.rs` | 布局、双监看、底栏、独立输出与对话框 |
| `display.rs` | 画幅、Fit 模式、显示器枚举 |
| `hardware.rs` | 逻辑核数、解码/编码线程预算、硬件加速探测 |
| `text.rs` / `keys.rs` / `theme.rs` / `widgets.rs` / `glyph.rs` | 双语文案、键位、主题与自绘控件 |

## 状态与数据流

- **Bus**：`preview` / `program` 是稳定输入 id；`take(ready)` 只在就绪且未锁定应急时交换两者。黑场、静音、冻结、应急是相互独立的状态，应急优先。
- **Deck**：预览和节目各持有一个 Deck，第三个给 BGM。TAKE 时交换 Deck；淡化/浸黑/擦除保留旧帧纹理做合成。视频循环使用 FFmpeg 进程内 `-stream_loop -1`；音频循环在 `Tick::Loop` 重建 BGM 解码器。
- **Cue Sheet**：节目单只保存素材索引、备注、起始页、触发方式和结束方式；执行成功后推进。结束动作在弹窗、转场、应急、冻结或手动推杆期间延后重试，不丢失。
- **工程**：`.vrust` 是 JSON，只保存素材路径、顺序、字幕、推子、转场时长、工作区与节目单；不保存活动总线。保存使用临时文件 + `sync_all` + 重命名。恢复副本每 20 秒最多三代。
- **线程**：媒体导入 worker 共享有界队列；UI 线程只做状态和绘制，不在音频回调内等待。每个解码/编码子进程由所有者回收。
- **输出确认**：点击显示输出或主动选择显示器时直接进入已武装状态，两秒稳定期内忽略窗口移动/全屏导致的 `monitor_size` 变化；稳定期后若监视器尺寸再次意外变化，才解除武装并显示识别图要求确认。
- **帧率与输出尺寸**：`ffprobe` 的 `avg_frame_rate`/`r_frame_rate` 解析为精确有理数 `Fps { num, den }` 并存入 `Source`；解码滤镜、Deck 时钟/帧索引、逐帧步进、编码器 `-framerate` 与音频采样分配都使用同一有理数。输出/录制帧率默认自动跟随当前节目源，也可手动选择；录制/推流高度固定时宽度按捕获比例计算。
- **低配性能模式**：`Prefs.low_end` 保存到 `ui.json`，通过进程内原子开关将新视频的内部解码包围盒从 1280×720 降到 960×540；输出窗口与录制高度不变，已有 Deck 在重新载入或定位后生效。
- **性能测试**：设置页按钮启动一个带 `--benchmark` 的独立 V-Rust 进程；父进程通过环境变量传递当前输出帧率、录制高度与结果路径，子进程生成 1080p H.264/AAC 临时场景、按正常管线播放并录制 10 秒，写出 `benchmark.json` 后退出并清理测试文件。测试不读取/修改当前工程状态。

## 比例与画幅

视频按源宽高比缩放到 1280×720 包围盒内（例如 4:3 → 960×720，9:16 → 405×720），不拉伸；缩略图和静帧同样保持比例。`Fit` 的填充/适应/拉伸/平铺/居中作用在真实画面尺寸上。PPT/PDF 页面保留渲染结果自身的尺寸。

## Office 与 PDF

- 静态模式：PowerShell 调用 PowerPoint/WPS 导出各页 PNG（PDF 使用 Windows WinRT 渲染器），主程序逐页缓存。
- 原生直出：驻留 PowerShell 进程通过 COM 驱动放映，支持动画与嵌入影音，但不进入 V-Rust 合成、混音、录制或推流。退出未确认时保持告警，需人工核查大屏。
- 文档渲染 240 秒超时使用 `taskkill /T` 回收 PowerShell 及其启动的 Office 子进程。

## 安全边界

- 不加载 WebView/Electron，不联网检查更新，无遥测。
- 工程与素材路径来自本地；打开工程只读取 `.vrust` JSON 并重新探测素材。
- FFmpeg 子进程使用 `-protocol_whitelist file,pipe`；推流地址仅允许 `rtmp://` / `rtmps://`，但 FFmpeg 命令行中的密钥对同机进程可见，README 已说明。
- 发行 EXE 不启用 `smoke` feature；`scripts/check.ps1 -Window` 仅用于开发验证。
