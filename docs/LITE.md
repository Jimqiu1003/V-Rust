# 在无网络电脑上配置 FFmpeg（Lite 方案）

适用于学校、报告厅等**固定且无网络的工作电脑**：FFmpeg / FFprobe 一次性配置好，以后只更新 V-Rust 本体。

Lite 包只包含 `V-Rust-<版本>.exe`、README、许可证、第三方声明和文档，**不包含 FFmpeg / FFprobe**。完整包仍会内置两者，适合开箱即用。

V-Rust 查找外部工具的顺序：

1. 先找 `V-Rust-*.exe` 所在目录的 `ffmpeg.exe` 与 `ffprobe.exe`；
2. 如果同目录没有，再按 Windows PATH 查找 `ffmpeg.exe` 与 `ffprobe.exe`。

两者必须同时可用，并且来自同一个 FFmpeg 发行版。

## 方案 A（推荐）：固定文件夹 + 同目录 FFmpeg

不需要修改 PATH，不需要管理员权限，也不会因为换 V-Rust 版本而丢失 FFmpeg。

### 第一次配置（约 5 分钟）

1. 在一台能上网的电脑上，从 Release 下载完整包 `V-Rust-<版本>-win64.zip` 并解压。
2. 将以下媒体组件整套复制到 U 盘。
   - `ffmpeg.exe`
   - `ffprobe.exe`
   - `FFmpeg-LICENSE.txt`
   - 0.19.1 完整包还需要 `avcodec-63.dll`、`avdevice-63.dll`、`avfilter-12.dll`、`avformat-63.dll`、`avutil-61.dll`、`swresample-7.dll` 和 `swscale-10.dll`。请使用同一压缩包里的文件。
3. 在学校电脑上建立固定目录，例如 `C:\V-Rust\`（C 盘受限时可用 `D:\V-Rust\`）。
4. 把上述全部文件放进该目录；从同一个包里取出 `V-Rust-<版本>.exe` 也放进去，建议改名为 `V-Rust.exe`（程序版本显示以内部编译版本为准，不依赖文件名）。
5. 在桌面创建 `V-Rust` 快捷方式，指向 `C:\V-Rust\V-Rust.exe`。
6. 可选验证：在 PowerShell 中执行：

```powershell
cd C:\V-Rust
.\ffmpeg.exe -version
.\ffprobe.exe -version
```

两个命令应分别输出 `ffmpeg version ...` 和 `ffprobe version ...`，且版本和发行版一致。再打开 V-Rust 导入一个本地测试视频，确认预览与节目画面正常。

目录结构应类似：

```text
C:\V-Rust\
  V-Rust.exe              ← 以后只替换这个本体
  配套的七个 DLL          ← 共享构建需要，保持不动
  ffmpeg.exe              ← 保持不动
  ffprobe.exe             ← 保持不动
  FFmpeg-LICENSE.txt      ← 保持不动
```

### 以后更新 V-Rust（只更新本体）

1. 在有网电脑下载新版本 Release 的 **`V-Rust-<新版本>-win64-lite.zip`**。
2. 解压后只取出 `V-Rust-<新版本>.exe`，用 U 盘拷到学校电脑。
3. 关闭正在运行的 V-Rust。
4. 把新 exe 改名为 `V-Rust.exe`，覆盖 `C:\V-Rust\V-Rust.exe`（也可以保留版本号文件名，只更新桌面快捷方式）。
5. **不要删除或覆盖**同目录的 `ffmpeg.exe`、`ffprobe.exe`、配套 DLL 和 `FFmpeg-LICENSE.txt`。

建议更新前把旧 `V-Rust.exe` 备份为 `V-Rust-old.exe`；若新版本有问题，改回旧文件名启动即可回滚。

> 注意：不要把新的完整包直接解压覆盖到 `C:\V-Rust\`，否则可能连带替换或覆盖 FFmpeg；更新本体请使用 Lite 包或只复制 exe。

## 方案 A+：同目录 + PATH（两者同时使用）

如果希望 V-Rust 优先使用同目录的 FFmpeg，同时让 PowerShell、其他软件也能直接运行 `ffmpeg` / `ffprobe`，**只需要把同一个 `C:\V-Rust` 目录加入 PATH，不要复制两份 FFmpeg**。

1. 先按方案 A 把 `ffmpeg.exe`、`ffprobe.exe`、配套 DLL、`FFmpeg-LICENSE.txt` 和 `V-Rust.exe` 放在 `C:\V-Rust\`。
2. 把 `C:\V-Rust` 加入当前用户的 PATH（无需管理员权限）：
   - 图形界面：按 `Win + R` 输入 `sysdm.cpl` → 高级 → 环境变量 → 用户变量里的 `Path` → 编辑 → 新建 → 填 `C:\V-Rust` → 连续确定。
   - 或在 PowerShell 中执行（只改当前用户，不覆盖系统 PATH）：

```powershell
$dir = 'C:\V-Rust'
$old = [Environment]::GetEnvironmentVariable('Path', 'User')
if (($old -split ';') -notcontains $dir) {
    $new = if ([string]::IsNullOrWhiteSpace($old)) { $dir } else { $old.TrimEnd(';') + ';' + $dir }
    [Environment]::SetEnvironmentVariable('Path', $new, 'User')
}
```

3. **关闭并重新打开 PowerShell / 资源管理器**，然后验证：

```powershell
where.exe ffmpeg
where.exe ffprobe
ffmpeg -version
ffprobe -version
```

`where.exe` 应能找到 `C:\V-Rust\ffmpeg.exe` 与 `C:\V-Rust\ffprobe.exe`。
如果机房电脑由多个操作员使用不同 Windows 账户，请让管理员把 `C:\V-Rust` 加入**系统变量 Path**（需要管理员权限），或用组策略统一推送。

4. 以后更新仍然只替换 `C:\V-Rust\V-Rust.exe`；同目录的 FFmpeg、PATH 条目都不需要改。**不要移动或改名 `C:\V-Rust` 文件夹**，否则 PATH 会失效。

> 如果 `where.exe ffmpeg` 首先显示另一个旧版本，V-Rust 仍会优先用同目录的版本；若想让命令行也固定用 `C:\V-Rust`，请让管理员调整系统 PATH 顺序，或命令行中直接调用 `C:\V-Rust\ffmpeg.exe`。

## 方案 B：PATH 方式（机房统一管理）

如果多台电脑由管理员统一维护，可以把 FFmpeg 放到固定目录并加入系统 PATH：

1. 把 `ffmpeg.exe`、`ffprobe.exe` 和配套 DLL 放到 `C:\Tools\ffmpeg\bin\`。
2. 在「系统属性 → 环境变量」的 `Path` 中加入 `C:\Tools\ffmpeg\bin`（或由机房管理员用组策略统一推送）。
3. 重新打开 PowerShell，执行 `ffmpeg -version` 与 `ffprobe -version` 确认能找到。
4. Lite 包解压到任意目录运行；以后只替换 V-Rust exe。

同一台电脑同时存在“同目录 FFmpeg”和 PATH 中的 FFmpeg 时，V-Rust 优先使用同目录版本。升级 FFmpeg 时注意不要留下旧版 `ffmpeg.exe`/`ffprobe.exe` 在同目录。

## 常见问题

- **导入视频/文档时报 ffmpeg 或 ffprobe 错误**：确认两个 exe 及其依赖都已放到 V-Rust 同目录，或在 PATH 中；使用 `-version` 检查能否直接运行。
- **从网上下载后无法运行/被 SmartScreen 拦截**：文件可能被 Windows 标记为“来自其他计算机”，在文件「属性 → 常规」勾选「解除锁定」；V-Rust 与 FFmpeg 都可能出现该提示。本包未做代码签名。
- **更新后打开还是旧版本**：桌面快捷方式可能仍指向旧的版本化 exe；改为指向 `C:\V-Rust\V-Rust.exe` 或新文件名。
- **FFmpeg 版本不一致**：`ffmpeg.exe` 与 `ffprobe.exe` 必须来自同一个发行版；不要混用不同目录/不同年份的文件。
- **需要哪些版本**：Windows x64；本仓库完整包使用 Gyan FFmpeg 9.1 full shared build（`--enable-gpl --enable-version3`）。其他 Windows x64 FFmpeg 9.x/兼容版本通常可用，但需自行验证 H.264/AAC、DirectShow、D3D11VA 与你实际使用的格式。

## 许可提醒

本仓库完整包内置的 FFmpeg 来自 Gyan full build，以 **GPLv3** 分发。只在校内固定电脑使用、不对外分发时，仍建议保留 `FFmpeg-LICENSE.txt`；如果要把包含 FFmpeg 的 U 盘/压缩包提供给其他学校或外部单位，请遵守 GPLv3 的源码提供等义务，详见 `THIRD_PARTY_NOTICES.md`。Lite 包本身不包含 FFmpeg 二进制。
