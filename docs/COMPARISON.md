# V-Rust 与 vMix 的使用场景

[项目介绍](../README.md) · [操作手册](OPERATOR.md) · [课件兼容与回退](PRESENTATIONS.md) · [复测方法](TESTING.md)

**以课件、视频、背景音乐和一块观众屏为主的校园活动**，可以先用 V-Rust 在离线电脑上编排节目单。遇到关键课件，须实际预监全部点击步骤。**有多机位、远程嘉宾、独立回放或多路信号分发的制作**，优先评估具备对应授权的 vMix 版本。

本页比较 V-Rust 0.18.9 与 vMix 的公开工作流程。vMix 26 和 30 的 PowerPoint 导入行为不同。功能和价格按 2026 年 12 月 30 日访问的[vMix 版本说明](https://www.vmix.com/software/download.aspx)及下列官方资料整理。实际授权范围以使用的版本为准。

## 选择时看什么

| 场景 | V-Rust 0.18.9 | vMix |
| --- | --- | --- |
| 演示文稿 | 内置引擎直接解析 PPTX，支持常见转场、自动开场、点击与路径动画。复杂图层和字体需预监 | [26 的 PowerPoint 输入](https://www.vmix.com/help26/PowerPoint.html)要求安装 PowerPoint。[30 的说明](https://www.vmix.com/help30/PowerPoint.html)提供未安装时的内置导入 |
| 动画、视频与原稿一致性 | 在预监核稿，切到节目时播放开场。视频和音频可作为独立输入。原软件特效可尝试隔离窗口捕获 | [官方动画指南](https://www.vmix.com/knowledgebase/article.aspx/33/powerpoint-animations-and-transitions)将 PowerPoint 输入描述为静态幻灯片。完整动画、转场和视频需单独运行放映并捕获桌面 |
| 节目编排 | 预监、节目、GO、CUT、手动转场。按素材记忆位置，节目单能指定起始页 | [PlayList](https://www.vmix.com/help30/Playlist.html) 可以给每项配置起点、时长、转场及转场时间，支持手动推进 |
| 现场应急 | 应急锁、黑场、冻结、主静音、显示器识别与输出确认。Office 独立直出需单独处理 | 可用[快捷键设置](https://www.vmix.com/help30/Shortcuts.html)编排操作。换软件时要按实际路由重新演练黑场、静音和恢复 |
| 音频 | 节目、背景音乐和主输出。适合简单扩声与主混音录制 | [Audio Mixer](https://www.vmix.com/help30/Mixer.html) 有独立输入和额外总线，适合需要多种混音的场景 |
| 机位和分发 | 本机摄像机、四层画中画、合成节目、录制与 RTMP。左右海报与节目共享一个输出画布 | [版本表](https://www.vmix.com/purchase/)区分摄像机、NDI、SRT、远程通话、录制和回放等配额。复杂制作先确认版本与端口 |
| 费用与交付 | 源码可选 MIT 或 Apache-2.0。便携完整包附带独立的 FFmpeg 工具，也可使用 Lite | [官网美元标价](https://www.vmix.com/purchase/)为 Basic HD 60、HD 350、4K 700、Pro 1,200。MAX 每月 50。Basic HD 限四个输入，按活动需要计入摄像机和媒体素材 |
| 性能诊断 | 记录解码、提交、过期帧、软件回退与编码重复。可运行十秒自测 | [vMix 26 Statistics](https://www.vmix.com/help26/Statistics.html)把信号源丢帧与渲染丢帧分开。对照前先统一指标和统计时间窗 |

## 用同一台电脑做公平的对照

以四核 i7、GT 1030、32 GB 和 1080p 扩展屏为例，先核对驱动、显示器刷新率、功耗策略和硬解支持。vMix 的[硬件建议](https://www.vmix.com/software/supported-hardware.aspx)按实际机位和编码负载区分。显存容量或虚拟 GPU 名称不足以推算可带动的路数。

1. **素材一致。** 两边使用同一份自制 1080p30 H.264、1080p60 HEVC、背景音乐和含字体、静态页、自动开场及路径的 PPTX。固定输出分辨率与帧率。关闭额外低配模式，记录实际解码后端。
2. **分开测量。** 分别做单视频播放、播放中切入 PPT、同画面本地录制三组。静态 PPT 导入与完整动态放映分表。使用窗口捕获时要计入演示软件消耗。保持屏幕隔离，不连接真实直播地址。
3. **轮换顺序。** 热身后六轮交替先后，记录导入首帧、预监可操作时间、输出画面间隔的中位数和 P95、最长停顿、过期帧、音画偏差以及录制重复帧。并列保留宿主 CPU、GPU 占用与编码设置。
4. **看实际输出。** 用独立采集设备核对显示时刻。若一方缺少授权、原生放映软件、采集设备或计数器，不填写无法测量的指标。记录丢屏、暂停、恢复和紧急静音结果后再做现场选择。

[开发机与沙盒的六轮数据](releases/0.18.9.md)只比较 V-Rust 0.18.6 与 0.18.9 的动画合成。没有同机、同负载的 vMix 帧率数据，无法据此判断两者谁更快。
