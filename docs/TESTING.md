# 复测方法

[开发环境与贡献](../CONTRIBUTING.md) · [架构](ARCHITECTURE.md) · [现场清单](HALL.md)

每次保留版本、构建参数、Windows 版本、显卡驱动、屏幕配置、素材规格与是否开录制。结果在测试机的 `target` 或单独报告目录中保存。只向仓库提交合成夹具和脱敏汇总。

## 1. 代码与媒体

```powershell
cargo fmt --all --check
cargo test --locked --release --workspace --all-targets
cargo test --locked --release --workspace --doc
cargo clippy --locked --release --workspace --all-targets -- -D warnings
pwsh -NoProfile -File scripts/check-docs.ps1
pwsh -NoProfile -File scripts/check.ps1 -Hardware
```

最后一条使用 PATH 上的 FFmpeg 和 FFprobe 创建四段 1080p H.264/AAC 短片，覆盖 25、30、30000/1001 和 60000/1001 fps。需要本机 Edge 和 WebView2。`-Hardware` 额外测试 DXGI 与硬件视频路径。没有合适设备可去掉该参数，并注明没有硬件结论。

- 用 `VRUST_FORMAT_DIR` 指定 `src/media.rs` 中 `extended_formats` 所需的 16 个格式样本。`VRUST_PPT` 对应专门的 12 页回归样例，不能替换为任意文稿。
- 用 `VRUST_BATCH_DIR` 指定一组专用素材，单独记录首项可用、整批就绪和完成的时间。可选的 `VRUST_BATCH_PLAYBACK` 指向一段本地视频，导入期间会静音循环播放并记录提交与漏帧。目录中的每个文件都会进入测试，避免使用真实的工作目录。
- `VRUST_EMBEDDED_VIDEO` 指向单独提取的视频文件。`embedded_video_to_end` 验证播放时钟、提交、漏帧和独立音频解码。此测试不验证幻灯片内的视频控件。额外设置 `VRUST_TEST_NATIVE=1` 会接入 D3D11 并在离屏表面逐帧绘制，`VRUST_VIDEO_FRAMES` 可指定已存在的本地目录供每 15 秒回读一张。应用会记录原生帧数与最大落后帧数，实际采用哪条路径以日志为准。
- `VRUST_RENDER_DIR` 指向已经生成的 PNG、FX 和 effects 目录。设置后增加合成与重复加载测试。上述样本未提供时，脚本只跳过对应测试。
- `-Window` 会建立实际输出窗口。只在已隔离的彩排设备使用。交互式 Office 测试也需单独运行，先阅读[演示文稿指南](PRESENTATIONS.md)。同一构建目录中，长时间播放测试与重新链接应顺序执行。

### WPS 或 PowerPoint 单屏回归

使用空闲、隔离的 Windows 交互桌面，只连接主屏，确认没有其他放映。准备两份三页测试文稿，一份静态，另一份第二页在常驻深色文字下依次单击出现两行深色文字。该测试会实际启动已注册的 Office 兼容软件。先确认打开的是哪个软件，再记录结果。

```powershell
Add-Type -AssemblyName System.Windows.Forms
if ([Windows.Forms.Screen]::AllScreens.Count -ne 1 -or (Get-Process wpp,POWERPNT -ErrorAction SilentlyContinue)) {
    throw 'Use an idle single-display test desktop'
}
$env:VRUST_OFFICE_FIXTURE = (Resolve-Path '.\static-three.pptx').Path
$env:VRUST_ANIMATION_FIXTURE = (Resolve-Path '.\two-clicks.pptx').Path
cargo test --locked --release --no-default-features --bin v-rust -- office_smoke --ignored --skip office_smoke_animation --test-threads=1 --nocapture
```

三项分别覆盖静态翻页与跳页、点击计数与实际像素变化、捕获材质切入节目并冻结和黑场。每项都要确认正常停止。单独的 `office_smoke_animation` 需要真实外接屏，`hidden_window_guard` 需要扩展桌面。未触发这两项时保留现场待验。

## 2. 操作界面

```powershell
$env:VRUST_UI_GALLERY = (New-Item -ItemType Directory "target/gallery-$([guid]::NewGuid())").FullName
cargo test --locked --release --bin v-rust -- render_studio_gallery --ignored --test-threads=1
Remove-Item Env:VRUST_UI_GALLERY
```

画廊由 D3D11 离屏绘制，只用内置画面和合成字幕。中英文分别检查 810 × 510 与 1340 × 810，中文另测 2010 × 1215 和 150% 缩放。每组 37 张，共 185 张。检查六个主菜单、输出下拉、转场、素材菜单、排序、全部设置、检查器、节目单及对话框。常规测试另覆盖窗口缩放、文本裁切和指针操作。真机复测仍要检查窗口焦点、系统 DPI、投影机和外接屏。

## 3. 比较两版动画合成

在完整 Git 历史中运行，先确保当前源码与 0.18.6 所需的 Cargo 依赖已经缓存。请使用自有的兼容 PPTX，包含动画与两个以上放映状态。在仓库根目录用 PowerShell 7 生成同一份静态图与动画图层。

```powershell
$env:VR_FILE = (Resolve-Path -LiteralPath '.\example.pptx').Path
$env:VR_DIR = (New-Item -ItemType Directory "target/render-$([guid]::NewGuid())").FullName
$c = "$env:SystemRoot\Microsoft.NET\Framework64\v4.0.30319"
& "$c\csc.exe" /nologo /optimize+ /platform:x64 "/r:$c\WPF\PresentationCore.dll" "/r:$c\WPF\WindowsBase.dll" /r:System.Xaml.dll /r:System.IO.Compression.dll /r:System.IO.Compression.FileSystem.dll "/out:$env:VR_DIR\Presentation.exe" scripts\Presentation.cs scripts\TextLayout.cs scripts\SlideLayers.cs
if ($LASTEXITCODE) { throw 'Cannot build renderer' }
$p = Start-Process "$env:VR_DIR\Presentation.exe" -WindowStyle Hidden -PassThru -Wait
if ($p.ExitCode) { throw 'Cannot render deck' }
./scripts/compare-motion.ps1 -RenderDir $env:VR_DIR -Rounds 6 -Mode Both
```

脚本以 `c20d52dfc4cf1f9b2179018edaed700577e74840` 为 0.18.6，导出独立源码，在其原有测试中插入等价计时循环，保留旧渲染实现。两套发布优化构建分开编译，使用相同的 1600 × 900 输入。`target/motion-ab-*` 下的 `inputs.csv` 为输入哈希，`passes.csv` 为轮次结果，另有每个效果的原始文本。每轮交换先测版本。任何一轮失败、效果数不符或帧数不等都要调查。

| 指标 | 计算方式 | 可回答的问题 |
| --- | --- | --- |
| Full | 每个效果从时间零起，按 60 Hz 采样至终点前一帧。加上动画初始化，累计所有合成耗时。终点由完整静态画面接管 | 同一课件的全部动画合成占用多少 CPU 时间 |
| Sample | 每项取 16 个中间时刻，按耗时排序取第 9 个后求和。另存最慢值与初始化耗时。检查同版本多轮像素校验稳定性，并在 `pixels.csv` 并列两版全尺寸画面联合校验 | 与旧抽样方式对照，识别更改了画面的效果 |
| 六轮合计 | 各自累计六轮耗时，用基准版总耗时除以候选版总耗时 | 同一测试机与批次的合成加速比 |

这是经过时间测量的合成循环，排除了导入、图层解码、GPU 上传、显示、混音与编码。不能将结果直接当作帧率或跨产品性能比较。逐帧对照应保留实际取得的时间戳，每个步骤只拟合一个起始时间，单独报告缺帧、状态改变和随机顺序差异。

## 4. 离线发行包

```powershell
./scripts/build-portable.ps1
$env:VRUST_MEDIA_DIR = (Resolve-Path '.\media-runtime').Path
./scripts/package.ps1
./scripts/installer.ps1 -Compiler (Get-Command makensis.exe).Source
```

`media-runtime` 需要包含同一发行版的 `ffmpeg.exe`、`ffprobe.exe` 和 `FFmpeg-LICENSE.txt`。打包脚本检查动态运行库依赖、文件完整性和离线文档。使用新的输出目录，保留以前的安装包。文档和源码中的版本必须一致。

在全新 Windows x64 环境禁用网络，不预装 VC++ 运行库。先验证外层校验清单，再将两种 ZIP 分别解压到新的含空格和中文的目录，核对包内 SHA-256。启动主程序，检查界面响应，完整包另运行 1080p 播放与录制。Lite 安装媒体工具前后应区分记录。验证安装器的开始菜单、用户目录、卸载与自建文件保留。虚拟 GPU 和四个逻辑处理器的进程限制无法模拟特定独显、老 CPU 或实际屏幕。

在已启用 Windows Sandbox 的机器上，运行 `./scripts/prepare-sandbox.ps1` 生成本次测试专用的 `Verify.wsb`。脚本只准备文件。检查映射目录后启动这个配置，等待 `Results/checks.txt` 中的 `PASS`。如有 `failure.txt`，先保留诊断。脚本默认只映射当次四件发行文件和访客测试脚本，测试包目录只读，空白报告目录可写，网络、剪贴板、音频和视频输入禁用。访客脚本仅在临时沙盒内安装、卸载，验证自建工程不会被删除。不要在宿主机直接运行访客脚本。

最后核对 GitHub 发布附件的名称、字节数和 SHA-256，校验 `main`、标签指向的提交、CI 与最新发布页。
