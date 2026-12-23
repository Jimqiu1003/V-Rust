# V-Rust 0.17 播放节拍修复 · 交接与验收说明

日期：2026-12-21 · 分支：`lead/0.17-playback-smoothness`（基于 `codex/stage-reliability`）

## 本机验收更新

已在本地将 dd10def 快进合并至 codex/stage-reliability，未修改 main。12 秒静音复测《传奇》提交 363 帧，跳帧 0，未开外屏或录制。下文为合并前交接快照，现场验收仍待完成。

## 合并前的分支状态

- `137b5af`：接手 codex 未提交的 0.16.0 全部工作，原样提交为基线（含输出保护、PPT/Web 兼容、PPT 字体溢出修复、HTML 1080p 等；未做改动）。
- 本分支后续提交：播放节拍修复（仅 `src/deck.rs` 与文档）。
- `codex/stage-reliability` 仍停在 `cb5039f`，未动；0.9.0～0.16.0 的工作只在本分支的基线提交里。
- **验收通过后合并命令**：`git switch codex/stage-reliability && git merge lead/0.17-playback-smoothness`（确认后再决定是否进 `main`）。
- `捕获.PNG` 是用户截图，保持未跟踪，未提交。

## 从 codex 对话提取的待解决问题

最后一条用户问题：“怎么我的电脑放视频也有卡顿”，截图 V-Rust 0.15.0 状态栏显示 **跳帧 147**。codex 只做到 `--smoke` 复现和读 `deck.rs`/`media.rs`，因额度耗尽中断。更早的 0.16.0 需求（输出保护、PPT 换行溢出、WPS/微软/Keynote 格式适配、HTML）在基线提交中已完成，本次未改。

## 根因

1. 播放位置 `pos` 直接采用 WASAPI 采样计数，每 10～20 ms 才跳一次，帧边界判定被时钟块量化。
2. `deadline_ms` 把等待时间下限钳到 `0.93 × 帧时长`；若帧边界只差几毫秒，也会睡过头，错过一帧。
3. `tick` 追赶音频时钟时，只要 `wanted > shown + 1` 就丢掉队列中除最新帧外的所有帧并计入 `dropped`。输出窗口、录制或 UI 抖动让回调晚几十毫秒时，就出现“跳帧”和短暂闪跳。

## 修复（`src/deck.rs`）

- 新增 `follow_clock`：帧间按墙钟推进平滑播放头，以 8% 增益、每 tick ±4 ms 限幅缓慢贴回音频时钟；偏差 >0.25 s 直接对齐，音频停顿 >0.6 s 回落墙钟，末尾/循环逻辑不变。
- `deadline_ms` 按下一帧边界精确等待（2 ms～帧时长；已落后则 6 ms 重试），不再因 0.93 帧下限错过边界。
- 新增 `frame_target`：短暂迟到时每 tick 只读一帧按序补上（不丢弃、不闪帧）；仅当积压 >3 帧（30 fps 下约 100 ms）或实时摄像机输入才直接跳到最新帧。`dropped` 现在只统计真正的积压丢帧。

## 验证结果

- `cargo fmt --all`、`cargo clippy --offline --locked --release --bin v-rust -- -D warnings` 通过。
- `cargo test --offline --locked --release --bin v-rust deck::`：4 项通过，含新增：
  - `smooth_clock_keeps_frame_cadence_with_block_audio_updates`：30 Hz / 60 Hz tick、10 ms 块状音频时钟下，5 秒 150 帧间隔全部在 32.5～34.2 ms。
  - `brief_lateness_shows_queued_frames_before_skipping`：迟到 1～3 帧只补不丢，>3 帧才追到最新帧。
- 未开输出窗口、未录制，`--smoke` 播放用户样片《展演二 歌曲 传奇.mp4》10 秒：`frames_read=302`、`submitted=302`、`skipped_frames=0`、`first_ms=231`（修复前同机 0.15 截图累计 147 次跳帧；修复前带录制冒烟 20 秒最高 72 次）。
- 未覆盖：按用户要求“禁止启用 v-rust 输出”，本轮**没有**打开扩展屏输出窗口复测；录制路径、学校 GT 1030 / 礼堂大屏仍未验收。若 UI 刷新本身不锁 vsync（例如约 55 Hz tick），30 fps 在非整数倍刷新下仍会有少量 33 ms/50 ms 交替，属于显示刷新量化。

## 人工验收步骤

1. 运行 `D:\01_MyProjects\V-Rust\target\release\v-rust.exe`（0.16.0 本地验收构建，已含修复）。
2. 按平时方式打开外屏输出，播放《展演二 歌曲 传奇.mp4》及一份学校实际课件，观察画面流畅度与状态栏“跳帧”。
3. 再测一次录制中播放。
4. 满意后按上面的命令合并本分支；未合并前 `codex/stage-reliability` 不变。
