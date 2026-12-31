# 复测方法

[开发环境与贡献](../CONTRIBUTING.md) · [架构](ARCHITECTURE.md) · [现场清单](HALL.md)

每次保留版本、构建参数、Windows 版本、显卡驱动、屏幕配置、素材规格与是否开录制。结果在测试机的 `target` 或单独报告目录中保存。只向仓库提交合成夹具和脱敏汇总。

## 工程与主页

运行 `cargo test --locked --release --no-default-features --bin v-rust project::tests::documents::`。默认只用临时目录与公开示例。覆盖拖放、文件选择回调、启动参数分流、混选、重新定位、外部写入冲突、取消、恢复、格式校验和相对路径。检查 [v1 规范](PROJECTS.md) 与两个随包示例。离屏画廊要实际点击并验证菜单项、面板开关和主页入口数量。

需要独立复测时，在隔离的测试账户设置 `VRUST_TEST_PROJECT` 为可信的本地测试工程绝对路径，使用含完整输入设置、内置 PPTX、音视频的示例。设置 `VRUST_NO_IMPORT_CACHE=1`，配置 FFmpeg 与 FFprobe，再在上面命令末尾追加 ` -- --include-ignored --test-threads=1 --nocapture`。两项可选测试会读取工程与引用媒体，另存到临时目录，检查输入在线、文档首尾页、节目单、另存再读与原件字节。不要上传测试工程、缓存和本地路径。

## 1. 代码与媒体

```powershell
cargo fmt --all --check
cargo test --locked --release --workspace --all-targets
cargo test --locked --release --workspace --doc
cargo clippy --locked --release --workspace --all-targets -- -D warnings
pwsh -NoProfile -File scripts/check-docs.ps1
pwsh -NoProfile -File scripts/check.ps1 -Hardware
```

最后一条使用 PATH 上的 FFmpeg 和 FFprobe 创建四段 1080p H.264/AAC 短片，覆盖 25、30、30000/1001 和 60000/1001 fps。需要本机 Edge 和 WebView2。`-Hardware` 再生成一段 BT.709 素材，串行测试 DXGI、硬解和 CPU 解码后的 NV12 上传。用原始 30 fps 短片与 BT.709 短片各核对 90 帧全尺寸像素、跳转、循环和不支持尺寸的回退，并比较 32 张不同 1080p 图片的显存驻留与重新读取。大图测试需要约 180 MiB 临时空间。没有合适设备可去掉该参数，并注明没有硬件结论。

- 单测录制与应急时运行 `pwsh -NoProfile -File scripts/check-offscreen.ps1`。在临时配置目录内离屏渲染节目，使用 Python 和 FFmpeg 检查 MP4 的黑场、帧数、时长与音轨。脚本不启动观众窗口。再单独验证真实显示器和音响。
- 用 `pwsh -NoProfile -File scripts/check-offscreen.ps1 -LoopCheck` 单独检查 120 秒循环录制。自动生成 3 秒的 1080p30 素材，检查 40 轮成片、两路提示音和闪光。`loop-dxgi.json` 每五秒记录运行秒数、本地和非本地显存字节数，查询不可用时记为零。普通媒体测试另覆盖从 2.65 秒跳入第二个 GOP，连续跨过片尾时 RGB、NV12 和两种采样率下的节拍。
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

画廊由 D3D11 离屏绘制，只用内置画面和合成字幕。中英文分别检查 810 × 510 与 1340 × 810，中文另测 2010 × 1215 和 150% 缩放。每组 58 张，共 290 张。需要更新中英文速查图时，保留完整的画廊路径，运行 `pwsh -File scripts/render-control-reference.ps1 -Gallery <画廊目录> -Destination <新的预览目录>`，检查中文与英文成品，再替换文档图。检查六个主菜单、输出下拉、转场、素材菜单、排序、全部设置、检查器、节目单及对话框。逐步模拟输出开关、选屏与静音悬停，按住黑场后拖出取消，执行键悬停与按下、时长边界、首帧等待、推杆取消和提交、静音、黑场、应急与恢复。节目输出、预监输出、待确认三张只模拟控制台状态，不调用投屏入口。常规测试另覆盖窗口缩放、文本裁切和指针操作。真机复测仍要检查窗口焦点、系统 DPI、投影机和外接屏。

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
./scripts/compare-motion.ps1 -RenderDir $env:VR_DIR -Rounds 6 -Mode Draw
```

脚本以 `c20d52dfc4cf1f9b2179018edaed700577e74840` 为 0.18.6，导出独立源码，在其原有测试中插入等价计时循环，保留旧渲染实现。两套发布优化构建分开编译，使用相同的 1600 × 900 输入。`target/motion-ab-*` 下的 `inputs.csv` 为输入哈希，`passes.csv` 为轮次结果，另有每个效果的原始文本。每轮交换先测版本。任何一轮失败、效果数不符或帧数不等都要调查。

| 指标 | 计算方式 | 可回答的问题 |
| --- | --- | --- |
| Full | 每个效果从时间零起，按 60 Hz 采样至终点前一帧。加上动画初始化，累计所有合成耗时。终点由完整静态画面接管 | 同一课件的全部动画合成占用多少 CPU 时间 |
| Sample | 每项取 16 个中间时刻，按耗时排序取第 9 个后求和。另存最慢值与初始化耗时。检查同版本多轮像素校验稳定性，并在 `pixels.csv` 并列两版全尺寸画面联合校验 | 与旧抽样方式对照，识别更改了画面的效果 |
| Draw | 从基准版和当前提交分别构建，使用同一系统适配器。除 CPU 合成外还测纹理发布、上传、egui 绘制、D3D11 离屏合成与每个效果结束时一次读回。检查 `power.csv` 和末帧校验值 | 从动画初始化到离屏绘制需要多少时间 |
| 六轮合计 | 各自累计六轮耗时，用基准版总耗时除以候选版总耗时 | 同一测试机与批次的合成加速比 |

Full 和 Sample 排除了 GPU 上传。所有模式均排除导入、页面图层解码、真实显示器呈现、混音与编码。不能将结果直接当作帧率或跨产品性能比较。逐帧对照应保留实际取得的时间戳，每个步骤只拟合一个起始时间，单独报告缺帧、状态改变和随机顺序差异。

## 4. 本机定长播放与录制

用同一份非保密的测试片，在同一台电脑上依次运行两个程序。保留播放时钟、分辨率、帧率、音轨、显卡与电源状态，记录其他进程造成的负载。先核对素材 SHA-256。现场输出、推流和低配模式均保持关闭。以下示例使用解压后的 0.19.2 程序和至少 25 秒的 1080p29.97 测试片。在 PowerShell 新窗口中执行，退出后环境变量随窗口消失。

```powershell
$exe = (Resolve-Path '.\V-Rust-0.19.2.exe').Path
$env:VRUST_BENCH_MEDIA = (Resolve-Path '.\sample.mp4').Path
$job = New-Item -ItemType Directory -Path (Join-Path $env:TEMP ([guid]::NewGuid()))
$env:TMP = $env:TEMP = $env:APPDATA = $env:LOCALAPPDATA = $job.FullName
$env:VRUST_BENCH_FPS = '30000/1001'
$env:VRUST_BENCH_HEIGHT = '1080'
$env:VRUST_BENCH_SECONDS = '24'
$env:VRUST_BENCH_PLAYBACK_ONLY = '1'
$env:VRUST_BENCH_RESULT = Join-Path $job.FullName 'playback.json'
Start-Process -FilePath $exe -ArgumentList '--benchmark' -WorkingDirectory $job.FullName -Wait
Get-Content -LiteralPath $env:VRUST_BENCH_RESULT -Raw | ConvertFrom-Json
```

- `VRUST_BENCH_MEDIA` 指向本地文件。使用自选片时，报告路径必须是新文件。没有此参数时仍会生成内置测试片。设置页的自测使用内置片，测试时监听静音，录制仍取实际混音。
- 仅播放模式不启动编码器，报告中 `playback_only=true` 与 `encoder_ok=false` 可以同时出现。每个 `samples` 样本依次为已经过毫秒、媒体位置毫秒、累计提交帧和累计丢弃帧。提交计数不代表外接屏已经显示。
- 自 0.19.1 起，`seconds` 指定录制测试从第一张有效采集画面开始的时长。目标帧数按时长乘以精确帧率四舍五入，至少一帧。要求 `requested_frames`、`written_frames` 与目标一致。举例来说，8 秒 30 fps 需要正好 240 帧。独立用 FFprobe 复核成片。`measured_ms` 和 `samples` 仍按启动测试阶段的墙钟计时，包含画面准备与 UI 唤醒延迟。仅播放模式从 TAKE 后计时。
- `render.stage_elapsed_us` 保存测量期内每次节目画布实际完成绘制提交时距 TAKE 的微秒数。相邻项之差用于统计间隔，按从小到大第 `ceil(0.95 × n)` 项取 P95。D3D11 提交时间不包含显示器刷新。用 `render.scheduled_stage_draws` 对照 `stage_elapsed_us` 的长度，核对记录时处于 Windows Playback 线程调度模式的提交数。`multimedia_scheduling` 表示报告生成瞬间的状态，收尾时可能已关闭。`stage_geometry_reuses` 是复用顶点与索引且仍重新绘制纹理的次数，`reused` 则是画面未变、整次绘制省下的次数。
- 测试本地录制时另设新的报告路径，把 `VRUST_BENCH_PLAYBACK_ONLY` 改为 `0`，设置 `VRUST_BENCH_KEEP_RECORDING=1`，使用带连续非静音测试音的素材。结束后在临时目录找到 `*.record.mp4`，用 FFprobe 核对帧率、分辨率、AAC 声道和时长，用 FFmpeg 加 `-xerror` 完整解码，再检查音频中断。保留测试文件会占用磁盘。`recording.backlog.interruption` 若为 `QueueFull` 或 `Storage`，表示排队已满或临时存储失败。即使部分文件可以播放，也按不完整录制处理。对异常中断的文件，比较实际解出的画面和两声道声音末端，不能只看容器标记的时长。
- 混合显卡电脑可用进程环境变量 `VRUST_GPU=high` 优先尝试高性能适配器，`VRUST_GPU=system` 采用系统选择。检查报告中的 `render.adapter`。不同显卡的使用百分比不能直接相加或换算成速度。
- 与 vMix 对照时只在空白测试工程使用其本机 API，逐轮交替先后，使用操作系统进程树计数器。将时间轴进度、占用、现场输出是否完整分开记录。详细口径见[同机对照](COMPARISON.md)。

### 进程树资源对照

`scripts/measure-resources.py` 依赖 Windows x64、Python 3.10+ 和可用的本机性能计数器。它在独立的不可见桌面启动两个版本的 `--benchmark`，每轮建立临时配置，指定不存在的监听设备，关闭观众输出。使用包含不同运动图案且长度超过 12 秒的合成片。下面的两个目录均指已解压的完整包。

```powershell
$work = Join-Path $env:TEMP ("vrust-ab-" + [guid]::NewGuid())
python -B scripts/measure-resources.py --old '.\A\V-Rust-0.18.9.exe' --new '.\B\V-Rust-0.19.2.exe' --work $work --media '.\motion30.mp4' --order ABBAAB --seconds 10
```

- 轮换 `ABBAAB` 和 `BAABBA`，每个场景用新目录。默认亲和掩码 `0x55`，只在有对应逻辑处理器的主机使用。四核四线程机器可用 `--mask 0xF --cores 4`，不限亲和性用 `--mask 0` 并按实设置 `--cores`。
- `--fps 60` 配 60 fps 测试片。`--decode Software` 单测软件解码。`--record` 保留 MP4，先用无声源对比画面成本，再用有声源核对 AAC。检查 `recording.audio` 内实收样本、缺口和软时钟，并独立解码成片。记录有声场景旧版漏音的情况，避免误判。
- `config.json` 保存输入参数与文件哈希。每轮的 `report.json` 来自应用，`metrics.json` 来自 Windows。`tree_cpu_s` 是从进程启动到退出、包含已退出子进程的累计 CPU 秒，`peak_tree_private` 是 Job 的峰值私有提交量。工作集、线程、独立和共享显存、GPU 分引擎利用率是抽样值。先逐轮核对提交数、漏帧、录制重复和计数器错误，再按场景分别汇总。不同 GPU 引擎的百分比不能相加。
- `host_cpu_percent` 是本轮整机 CPU 平均使用率，包含测试进程与其他负载，仅辅助解释差异。`ac_start` 和 `ac_end` 记录供电状态。线程数包含操作系统、驱动与等待任务。估算稳定时段平均使用了多少个逻辑核，可用两次抽样的进程树 CPU 秒差除以同一时段的墙钟秒差。
- 同一个 0.19.2 EXE 同时传给 `--old` 和 `--new`，并指定 `--record --rgba-a`，只有 A 组会设置 `VRUST_RECORD_RGBA=1`。核对 B 组 `render.nv12_readbacks` 和 `render.readback_payload_bytes`。缩放或不支持的画幅会保留 RGBA。`render.stage_elapsed_us` 表示画布提交时刻，不能代替实屏呈现时间。

### 成片音画同步

使用空白试验目录。将完整包路径和处理器掩码换成本机适用的值。用同一套 FFmpeg 和 FFprobe 先检查源片，再检查录制成片。脚本不会播放声音或打开观众输出。

```powershell
$exe = (Resolve-Path '.\B\V-Rust-0.19.2.exe').Path
$root = Join-Path $env:TEMP ("vrust-sync-" + [guid]::NewGuid())
New-Item -ItemType Directory -Path $root | Out-Null
foreach ($fps in 30,60) {
    $media = "$root\sync-$fps.mp4"
    $work = "$root\record-$fps"
    python -B scripts/check-sync.py $media --generate --seconds 63 --fps $fps --report "$root\input-$fps.json"
    if ($LASTEXITCODE) { throw "Invalid test pattern" }
    python -B scripts/measure-resources.py --old $exe --new $exe --work $work --media $media --order B --record --seconds 60 --fps $fps
    if ($LASTEXITCODE) { throw "Recording failed" }
    $mp4 = Get-Item -Path "$work\B1\*.record.mp4"
    python -B scripts/check-sync.py $mp4.FullName --seconds 60 --fps $fps --report "$root\output-$fps.json"
    if ($LASTEXITCODE) { throw "Check frame timestamps, tones and offsets" }
}
```

每秒的 200 到 400 ms，中心方块变亮，左声道发出 440 Hz 短音，右声道发出 997 Hz 短音。解码后对照视频显示时间戳和每 1 ms 音频块的电平变化，验证每个脉冲的声道频率和幅度。偏差正数表示声音落后。检查总帧数、闪光和脉冲次数、所有边沿的最大偏差是否在一帧加 2 ms 以内。允许封装造成少量整体平移。此项只测文件内部对齐，现场仍需核对声卡时钟、投影机和扩声延迟。

### 录制积压

- 先运行 `cargo test --offline --locked --release --no-default-features --bin v-rust encoder::backlog::`。检查 105 幅画面的磁盘顺序、重复帧的引用、临时文件释放、损坏的像素、内存与文件上限以及推流短队列。在隔离目录以只读句柄模拟写入失败，验证内存短时接替、超限中断、之前已收画面完整和警告语。使用有 2 GiB 以上空余的本地临时目录。
- 用隔离测试程序模拟本地 MP4 管道读端暂停。正式程序和系统工具不要替换。测试目录使用独立配置和成片路径，关闭观众输出。以 1080p30 验证 225 ms 停顿时是否无需临时文件。再以 1080p30 和 1080p60 验证 3.5 秒停顿，另测 5.5 秒和 7.6 秒的超限停顿。比较写入次数、实写帧和录音尾部，独立核对每一次失败。
- 核对 `recording.backlog` 中的 `saved_frames`、`file_peak_bytes`、`replaced_updates`、`launch_ms`、`save_max_us` 和 `write_max_ms`。另查 `memory_frames`、`memory_peak_bytes`、`rescued_frames` 和 `first_issue`，分别记录内存成功保留的新画面数、同时保留的有效字节峰值、临时盘错误后保住的画面数和首次暂存异常。单次暂存耗时也可能包含 GPU 回读、锁与调度等待。检查 `recording.audio` 的每种缺口、编码重复和成片的两路脉冲。超限必须报告失败，保留可用的部分文件并检查残留进程。`queued_peak` 是发送时的估算峰值，`file_peak_bytes` 是文件逻辑长度，不含操作系统缓存。

## 5. 离线发行包

```powershell
./scripts/build-portable.ps1
$env:VRUST_MEDIA_DIR = (Resolve-Path '.\media-runtime').Path
$env:VRUST_DIST_DIR = (New-Item -ItemType Directory ("dist-" + [guid]::NewGuid())).FullName
./scripts/package.ps1
./scripts/installer.ps1 -Compiler (Get-Command makensis.exe).Source
```

`VRUST_MEDIA_DIR` 指向 Gyan 9.1 full shared 解压后的 `bin`，上一级保留 `LICENSE`。也可以使用已校验的完整包目录，其中含两个工具、七个配套 DLL 和 `FFmpeg-LICENSE.txt`。共享版逐项校对 `scripts/ffmpeg-9.1-shared.sha256`。旧的独立静态工具对和许可证仍可打包，体积口径须单列。`VRUST_DIST_DIR` 可选择其他盘的空目录，默认仍为仓库的 `dist`。打包脚本检查动态运行库依赖、文件完整性和离线文档。使用新的输出目录，保留以前的安装包。文档和源码中的版本必须一致。

在全新 Windows x64 环境禁用网络，不预装 VC++ 运行库。先验证外层校验清单，再将两种 ZIP 分别解压到新的含空格和中文的目录，核对包内 SHA-256。启动主程序，检查界面响应，完整包另运行 1080p 播放与录制。Lite 安装媒体工具前后应区分记录。验证安装器的开始菜单、用户目录、卸载与自建文件保留。虚拟 GPU 和四个逻辑处理器的进程限制无法模拟特定独显、老 CPU 或实际屏幕。

在已启用 Windows Sandbox 的机器上，运行 `./scripts/prepare-sandbox.ps1` 生成本次测试专用的 `Verify.wsb`。脚本只准备文件。检查映射目录后启动这个配置，等待 `Results/checks.txt` 中的 `PASS`。如有 `failure.txt`，先保留诊断。脚本默认只映射当次四件发行文件和访客测试脚本，测试包目录只读，空白报告目录可写，网络、剪贴板、音频和视频输入禁用。访客脚本仅在临时沙盒内安装、卸载，验证自建工程不会被删除。不要在宿主机直接运行访客脚本。

最后核对 GitHub 发布附件的名称、字节数和 SHA-256，校验 `main`、标签指向的提交、CI 与最新发布页。

## 突然切黑与恢复

以下两项分别验证 OpenGL 的发送状态和真实 FFmpeg 的压缩成片。第二项需要带 libx264 和 AAC 的 FFmpeg。测试只使用合成图和临时文件。

```powershell
cargo test --locked --offline --release --bin v-rust -- encoder::regression::glow_maintains_black_until_a_program_picture_is_accepted --exact
cargo test --locked --offline --release --bin v-rust -- encoder::regression::recording_keeps_mid_gop_blackouts_black_and_recovers --exact --ignored --test-threads=1 --nocapture
```

在 60 帧移动彩色图中插入 6 组各 3 帧黑场。检查 18 张黑场帧解码后的每个 RGB 通道都为零，并确认其他帧有画面。用实际主控和独立监看分别按 F12 时，还要复核锁、静音、画面和恢复流程。模拟键盘、单屏和离屏录制均不能代替现场演练。
