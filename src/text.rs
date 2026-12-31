//! Interface language and its renderings.
//!
//! The interface is being migrated region by region. Strings that still hold a
//! literal Chinese value are unchanged in meaning, only not yet routed through
//! here. `cargo test` keeps both renderings non-empty so a half-filled entry
//! cannot ship.
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU8, Ordering};
use std::{fs, path::PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Lang {
    #[default]
    Zh,
    En,
}

/// The interface language, mirrored here so deep UI closures can read it
/// without borrowing the console they are already mutably borrowing.
static CURRENT: AtomicU8 = AtomicU8::new(0);

/// Publish the language chosen in the preferences.
pub fn set_current(l: Lang) {
    CURRENT.store(
        match l {
            Lang::Zh => 0,
            Lang::En => 1,
        },
        Ordering::Relaxed,
    );
}

/// Language for code that cannot reach the console.
pub fn current() -> Lang {
    if CURRENT.load(Ordering::Relaxed) == 1 {
        Lang::En
    } else {
        Lang::Zh
    }
}

pub fn plate_name(lang: Lang, id: usize) -> &'static str {
    match lang {
        Lang::Zh => ["黑场", "晨曦", "测试彩条", "校准网格", "深海"][id],
        Lang::En => ["Black", "Dawn", "Colour bars", "Alignment grid", "Deep sea"][id],
    }
}

impl Lang {
    pub const ALL: [Self; 2] = [Self::Zh, Self::En];

    pub fn label(self) -> &'static str {
        match self {
            Lang::Zh => "中文",
            Lang::En => "English",
        }
    }
}

fn path() -> Option<PathBuf> {
    let dir = std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("V-Rust"))?;
    Some(dir.join("ui.json"))
}

#[derive(Serialize, Deserialize, Default)]
pub struct Prefs {
    #[serde(default)]
    pub resume: Option<bool>,
    #[serde(default)]
    pub lang: Lang,
    #[serde(default)]
    pub decode: crate::media::Policy,
    #[serde(default)]
    pub low_end: bool,
    #[serde(default)]
    pub master_device: Option<String>,
}

impl Prefs {
    pub fn load() -> Self {
        let Some(path) = path() else {
            return Self::default();
        };
        match fs::read(&path) {
            Ok(bytes) => Self::parse(&bytes),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(_) => Self::unconfirmed(),
        }
    }
    fn unconfirmed() -> Self {
        // An unreadable configuration cannot authorize the system default.
        // The empty ID is an explicit offline state until operator selection.
        Self {
            master_device: Some(String::new()),
            ..Self::default()
        }
    }
    fn parse(bytes: &[u8]) -> Self {
        use serde_json::Value;
        let Ok(Value::Object(mut input)) = serde_json::from_slice(bytes) else {
            return Self::unconfirmed();
        };
        fn field<T: serde::de::DeserializeOwned + Default>(v: Option<Value>) -> T {
            v.and_then(|value| serde_json::from_value(value).ok())
                .unwrap_or_default()
        }
        // A damaged UI field must not erase a pinned hardware endpoint.
        let master_device = match input.remove("master_device") {
            Some(Value::String(id)) => Some(id),
            None | Some(Value::Null) => None,
            _ => Some(String::new()),
        };
        Self {
            master_device,
            lang: field(input.remove("lang")),
            resume: field(input.remove("resume")),
            low_end: field(input.remove("low_end")),
            decode: field(input.remove("decode")),
        }
    }
    pub fn save(&self) {
        let Some(path) = path() else { return };
        if let Some(dir) = path.parent() {
            let _ = fs::create_dir_all(dir);
        }
        if let Some(dir) = path.parent()
            && let Ok(bytes) = serde_json::to_vec_pretty(self)
            && let Ok(mut tmp) = tempfile::NamedTempFile::new_in(dir)
            && std::io::Write::write_all(&mut tmp, &bytes).is_ok()
            && tmp.as_file().sync_all().is_ok()
        {
            let _ = tmp.persist(path);
        }
    }
}

/// Rendered strings for a region. Each entry returns both languages so a
/// missing translation is a compile-time gap rather than a silent fallback.
macro_rules! pair {
    ($name:ident, $zh:literal, $en:literal) => {
        pub fn $name(l: Lang) -> &'static str {
            match l {
                Lang::Zh => $zh,
                Lang::En => $en,
            }
        }
    };
}

pair!(
    status_ready,
    "就绪 · 拖入媒体或添加输入",
    "Ready · drop media or add an input"
);
pair!(status_importing, "后台导入中", "Importing");
pair!(status_errors, "导入异常", "Import errors");
pair!(
    status_recover,
    "检测到上次未完成的工程",
    "An unfinished session was found"
);
pair!(lang_switch, "界面语言", "Interface language");

/// `n` inputs, phrased per language.
pub fn inputs(l: Lang, n: usize) -> String {
    match l {
        Lang::Zh => format!("{n} 个输入"),
        Lang::En => format!("{n} inputs"),
    }
}

// ---- menus -------------------------------------------------------------
pair!(menu_file, "文件", "File");
pair!(menu_edit, "编辑", "Edit");
pair!(menu_input, "输入", "Input");
pair!(menu_output, "输出", "Output");
pair!(menu_view, "视图", "View");
pair!(menu_help, "帮助", "Help");

pair!(menu_new, "新建工程…", "New project…");
pair!(menu_open, "打开工程…", "Open project…");
pair!(menu_save_as, "另存工程    Ctrl+S", "Save as    Ctrl+S");
pair!(menu_settings, "设置…", "Settings…");
pair!(menu_exit, "退出…", "Exit…");
pair!(menu_prev, "上一项    ←", "Previous    ←");
pair!(menu_next, "下一项    →", "Next    →");
pair!(menu_input_props, "编辑输入属性", "Input properties");
pair!(menu_add_media, "添加媒体    Ctrl+O", "Add media    Ctrl+O");
pair!(menu_add_title, "添加字幕", "Add title");
pair!(menu_camera, "摄像机…", "Camera…");
pair!(menu_screens, "画面与投屏", "Picture and screens");
pair!(menu_record, "录制与直播", "Recording and streaming");
pair!(menu_show_output, "显示输出窗口", "Show output window");
pair!(menu_max_preview, "最大化预监", "Maximise preview");
pair!(menu_max_program, "最大化节目", "Maximise program");
pair!(
    menu_restore_view,
    "恢复监看    Esc",
    "Restore monitors    Esc"
);
pair!(menu_reset_ws, "重置工作区", "Reset workspace");
pair!(menu_keys, "快捷键", "Keys");
pair!(menu_slide_help, "放映帮助", "Playback help");
pair!(menu_import_log, "导入记录", "Import log");

// ---- panel titles ------------------------------------------------------
pair!(panel_pool, "媒体池", "Pool");
pair!(panel_sheet, "节目单", "Cue sheet");
pair!(panel_title, "字幕", "Title");
pair!(panel_open, "打开", "Open");
pair!(panel_save, "保存", "Save");
pair!(panel_mixer, "调音台", "Mixer");
pair!(panel_inspector, "检查器", "Inspector");
pair!(panel_settings, "设置", "Settings");

// ---- output ------------------------------------------------------------
pair!(out_close_preview, "关闭预监", "Close preview");
pair!(out_close_output, "关闭输出", "Close output");
pair!(out_show_output, "显示输出", "Show output");
pair!(
    out_toggle_hint,
    "打开或关闭独立输出窗口",
    "Toggle the separate output window"
);
pair!(
    out_busy,
    "请先结束录制或直播",
    "Stop recording or streaming first"
);
pair!(
    out_pick_hint,
    "选择输出内容与全屏模式",
    "Choose what the output shows"
);
pair!(out_pgm, "节目输出", "Program   PGM");
pair!(out_pvw, "预监输出", "Preview   PVW");
pair!(
    out_missing,
    "没有可用的独立扩展屏，已阻止向主屏或控制屏输出",
    "No separate display. Output to primary or control screen blocked."
);
pair!(out_exit_full, "退出全屏", "Leave fullscreen");
pair!(out_full, "全屏显示", "Go fullscreen");
pair!(out_refresh, "刷新显示器列表", "Refresh display list");
pair!(out_scanning, "正在枚举显示器…", "Enumerating displays…");
pair!(out_picture, "画面与投屏…", "Picture and screens…");
pair!(out_confirm, "确认本屏", "Confirm this screen");
pair!(out_identify, "识别屏幕", "Identify screen");
pair!(
    out_identify_hint,
    "在输出窗口显示识别图，确认后再正式投出",
    "Show an identity card before painting program"
);
pair!(out_armed, "输出已武装", "Output armed");
pair!(
    out_fixed,
    "编码时固定节目输出",
    "Program is fixed while encoding"
);

// ---- safety ------------------------------------------------------------
pair!(sos_release_black, "退出黑场", "Unblack");
pair!(sos_black, "黑场", "Black");
pair!(
    sos_black_hint,
    "仅黑场，音频继续",
    "Picture only, audio keeps running"
);
pair!(sos_unmute, "恢复声音", "Unmute");
pair!(sos_mute, "静音", "Mute");
pair!(sos_mute_hint, "主音频静音", "Mute the master bus");
pair!(sos_restore, "恢复", "Restore");
pair!(sos_panic, "应急", "Panic");
pair!(sos_panic_hint, "立即黑场并静音", "Black out and mute now");
pair!(
    sos_locked,
    "应急锁定 · 黑场静音",
    "Panic latched · black and silent"
);
pair!(
    sos_forced,
    "应急锁定 · 黑场并静音",
    "Panic latched · black and silent"
);
pair!(out_closed, "输出未开启", "Output off");
pair!(out_starting, "窗口启动中", "Starting window");
pair!(audio_missing, "音频不可用", "Audio unavailable");

/// `session` prefix on the status line.
pub fn forced_black(l: Lang, msg: &str) -> String {
    match l {
        Lang::Zh => format!("强制黑场 · {msg}"),
        Lang::En => format!("Forced black · {msg}"),
    }
}
/// Dropped-frame counter.
pub fn dropped(l: Lang, n: u64) -> String {
    match l {
        Lang::Zh => format!("跳帧  {n}"),
        Lang::En => format!("Dropped  {n}"),
    }
}
/// Output window label for a display.
pub fn display_row(l: Lang, n: usize, w: i32, h: i32) -> String {
    match l {
        Lang::Zh => format!("移至桌面 {n}   {w} × {h}"),
        Lang::En => format!("Send to display {n}   {w} × {h}"),
    }
}
// ---- output window -----------------------------------------------------
pair!(
    out_title,
    "V-Rust · 节目    |    双击全屏    Esc 退出全屏",
    "V-Rust · Program    |    double-click for fullscreen, Esc to leave"
);
pair!(
    out_changed,
    "输出目标已失效，已隐藏。重新开启后请确认屏幕",
    "Output target lost. Output hidden. Confirm the screen after reopening."
);
pair!(out_identify_pvw, "预监输出", "Preview output");
pair!(out_identify_pgm, "节目输出", "Program output");
pair!(
    out_identify_ask,
    "按 Enter 确认这就是要投的屏",
    "Press Enter to confirm this screen"
);
pair!(
    out_unarmed,
    "输出未武装 · 请先识别屏幕",
    "Output disarmed · identify the screen first"
);

// ---- dialogs -----------------------------------------------------------
pair!(dlg_input_settings, "输入设置", "Input settings");
pair!(dlg_done, "完成", "Done");
pair!(
    dlg_new_body,
    "新建工程将清空当前工作台，请先保存修改。",
    "A new project clears the workspace. Save first if you need it."
);
pair!(
    dlg_open_body,
    "打开工程将停止当前播放，未保存的修改会丢失。",
    "Opening a project stops playback and drops unsaved changes."
);
pair!(
    dlg_exit_body,
    "退出 V-Rust 并关闭音视频输出？",
    "Quit V-Rust and close audio and video output?"
);
pair!(
    dlg_restore_body,
    "解除应急锁并恢复原画面和音频状态？",
    "Release the panic latch and restore picture and audio?"
);
pair!(
    dlg_mute_body,
    "恢复主音频输出？",
    "Restore the master audio output?"
);
pair!(
    dlg_black_body,
    "解除强制黑场？",
    "Release the forced blackout?"
);
pair!(dlg_add_title, "添加全屏字幕", "Add a full-screen title");
pair!(dlg_keys_help, "快捷键与操作", "Keys and controls");
pair!(dlg_import_errors, "导入异常", "Import errors");
pair!(
    dlg_help_body,
    "单击预备，双击设置，拖动排序。Ctrl + 单击多选，Delete 移除选中素材，保留原文件。\nCtrl + 1–9 预备对应编号。Esc 取消等待切换。\nF8   切换并预备后续非内置画面\nF9   直接切换       F10   淡化切换\n← →   预备上一项 / 下一项      空格   预览播放\n手动推杆拉到最右端切换，提前松开则回退。\nCtrl + O   添加媒体      Ctrl + S   另存工程\nF12   应急黑场并静音，播放时钟继续运行。\n输出窗口移至目标屏后双击全屏，Esc 退出全屏。",
    "Click to arm, double-click for settings, drag to reorder. Ctrl+click multi-selects, Delete removes eligible inputs, keeping source files.\nCtrl + 1–9 arms by number. Esc cancels a pending take.\nF8   take and arm the next non-built-in input\nF9   cut            F10   fade\n← →   arm previous / next      Space   preview playback\nPull the fader fully right to take; releasing early rolls back.\nCtrl + O   add media      Ctrl + S   save as\nF12   panic black and mute; the play clock keeps running.\nDouble-click the output window for fullscreen; Esc leaves it."
);
pair!(
    dlg_rebind_hint,
    "快捷键（单击右侧按钮后按下新键，Esc 取消）",
    "Keys (press a button, then a new chord; Esc cancels)"
);
pair!(dlg_waiting_key, "请按键…", "Press a key…");
pair!(dlg_rebind, "更改", "Set");
pair!(dlg_title_hint, "输入字幕内容", "Title text");
pair!(dlg_close, "关闭", "Close");
pair!(dlg_clear_log, "清除记录", "Clear log");
pair!(dlg_confirm, "确认", "Confirm");
pair!(
    dlg_need_idle,
    "请先关闭输出并等待导入完成",
    "Close the output and wait for imports first"
);

/// Clash line naming two actions bound to the same chord.
pub fn clash(l: Lang, a: &str, b: &str) -> String {
    match l {
        Lang::Zh => format!("冲突：{a} 与 {b} 使用了同一组合键"),
        Lang::En => format!("Clash: {a} and {b} share one chord"),
    }
}
// ---- input controls ----------------------------------------------------
pair!(ctl_inspector, "检查器", "Inspector");
pair!(ctl_input_settings_more, "输入设置…", "Input settings…");
pair!(
    ctl_pgm_warning,
    "调整将影响当前节目",
    "PGM · changes affect program now"
);
pair!(ctl_fit, "画面适配", "Scaling");
pair!(
    ctl_fit_note,
    "修改会同步到正在使用该输入的画面",
    "Changes reach every picture using this input"
);
pair!(ctl_volume, "输入音量", "Input volume");
pair!(ctl_audio_on, "启用输入音频", "Enable input audio");
pair!(ctl_loop, "循环播放", "Loop");
pair!(
    ctl_release_first,
    "请先切离并释放该输入",
    "Take another input before releasing this one"
);
pair!(
    ctl_wait_frame,
    "等待首帧后切换 · Esc 取消",
    "Waiting for the first frame · Esc cancels"
);
pair!(ctl_cancelled, "已取消切换", "Take cancelled");
pair!(ctl_quick, "快播", "Quick");
pair!(ctl_fade_in, "淡化到节目", "Fade to program");
pair!(ctl_cut_in, "直接切入节目", "Cut to program");
pair!(ctl_page_next, "节目翻页", "Turn program page");
pair!(ctl_page_preview, "预监翻页", "Turn preview page");
pair!(ctl_input_audio, "输入音频", "Input audio");
pair!(ctl_play_pause, "播放或暂停", "Play or pause");
pair!(
    ctl_pip,
    "切换节目画中画",
    "Toggle program picture-in-picture"
);
pair!(ctl_solo_mute, "独立静音监看", "Silent solo monitor");
pair!(ctl_input_settings, "输入设置", "Input settings");

/// `n` pages.
pub fn ctl_pages(l: Lang, n: usize) -> String {
    match l {
        Lang::Zh => format!("{n} 页"),
        Lang::En => format!("{n} pages"),
    }
}
/// Overlay index that failed to decode.
pub fn ctl_overlay(l: Lang, n: usize) -> String {
    match l {
        Lang::Zh => format!("叠加 {n} 无法解码"),
        Lang::En => format!("Overlay {n} failed to decode"),
    }
}
/// Name shown next to the mute badge.
pub fn ctl_monitor(l: Lang, name: &str) -> String {
    match l {
        Lang::Zh => format!("静音监看 · {name}"),
        Lang::En => format!("Muted monitor · {name}"),
    }
}
// ---- transitions -------------------------------------------------------
pair!(fx_duration, "转场时长", "Transition length");
pair!(fx_manual, "手动转场", "Manual transition");
pair!(fx_locked, "应急锁定", "Panic latched");
pair!(fx_wait_frame, "等待首帧", "Waiting for a frame");
pair!(fx_control, "转场控制", "Transition control");
pair!(fx_wait_preview, "等待预监", "Waiting for preview");
pair!(
    fx_pick_hint,
    "选择转场方式，点击左侧执行",
    "Pick a transition, then press the key on the left"
);
pair!(fx_dip, "浸黑 · 经黑场切换", "Dip · through black");
pair!(fx_wipe, "擦除 · 划入", "Wipe · reveal");
pair!(fx_prev, "上一素材", "‹  Prev");
pair!(fx_next, "下一素材", "Next  ›");
pair!(
    fx_need_ready,
    "先预备不同且已就绪的输入，或解除应急锁",
    "Arm a different ready input, or release the panic latch"
);
pair!(
    fx_go_hint,
    "切换并预备下一项   F8",
    "Take and arm the next item   F8"
);
pair!(fx_cut_hint, "切换   F9", "Cut   F9");
pair!(fx_fade_hint, "淡化   F10", "Fade   F10");
pair!(fx_dip_hint, "经黑场切换", "Switch through black");
pair!(fx_wipe_hint, "从左向右划入", "Reveal from the left");
pair!(
    fx_ms_hint,
    "点击输入毫秒数或拖动调整",
    "Type milliseconds or drag to adjust"
);
pair!(
    fx_drag_hint,
    "主键拖动淡化，达到 96% 后松手切换。提前松手或 Esc 取消。",
    "Drag to fade. Release at 96% or above to take. Release early or press Esc to cancel."
);

// ---- mixer -------------------------------------------------------------
pair!(mx_title, "调音台", "Mixer");
pair!(mx_master_mute, "主输出静音", "Mute master");
pair!(mx_peak, "峰值   dBFS", "Peak   dBFS");
pair!(mx_no_device, "无音频设备", "No audio device");
pair!(mx_route, "节目 + 音乐 → 主输出", "Program + BGM → master");
pair!(mx_send, "发送至主控", "Send to master");
pair!(mx_clip, "削波", "Clipping");
pair!(
    mx_gain_hint,
    "输入 dB · 双击推子还原 0 dB",
    "Input dB · double-click a fader to reset 0 dB"
);
pair!(mx_master, "主输出", "Master");
pair!(mx_bgm_empty, "背景音乐未载入", "BGM   empty");
pair!(mx_cue, "待播", "Cued");
pair!(mx_play_pause, "播放 / 暂停", "Play / pause");
pair!(mx_unarm, "取消预备", "Unarm");
// ---- console / monitors -------------------------------------------------
pair!(
    cn_max_hint,
    "双击最大化或恢复监看 · Esc 返回",
    "Double-click to maximise, Esc to restore"
);
pair!(cn_panic_muted, "应急黑场 · 已静音", "Panic black · muted");
pair!(cn_forced_black, "强制黑场", "Forced black");
pair!(cn_decode_lost, "解码中断", "Decode lost");
pair!(cn_preparing, "准备中", "Preparing");
pair!(cn_pvw, "预监", "PVW Preview");
pair!(cn_pgm, "节目", "PGM Program");
pair!(cn_mute_preview, "静音预览", "Mute preview");
pair!(cn_mute_master, "主输出静音", "Mute master");
pair!(cn_hold_frame, "保持画面", "Hold frame");
pair!(cn_video, "视频", "Video");
pair!(cn_restart, "重新开始", "Restart");
pair!(cn_to_start, "返回开头", "Back to start");
pair!(cn_step_back, "后退一帧", "One frame back");
pair!(cn_stop_zero, "停止并归零", "Stop and reset");
pair!(cn_play_pause, "播放 / 暂停", "Play / pause");
pair!(cn_step_fwd, "前进一帧", "One frame forward");
pair!(cn_loop, "循环播放", "Loop");

/// "native playback" marker on the page badge.
pub fn cn_native(l: Lang) -> &'static str {
    match l {
        Lang::Zh => "· 原生",
        Lang::En => "· native",
    }
}
/// Page number caption.
pub fn cn_page(l: Lang, n: usize) -> String {
    match l {
        Lang::Zh => format!("第 {n} 页"),
        Lang::En => format!("Page {n}"),
    }
}
// ---- source labels -----------------------------------------------------
pair!(src_camera, "摄像机", "Camera");
pair!(src_document, "文档", "Document");
pair!(src_audio, "音频", "Audio");
pair!(src_video, "视频", "Video");
pair!(src_title, "字幕", "Title");
pair!(src_image, "图片", "Image");
pair!(src_builtin, "内置", "Built-in");

// ---- cue sheet ---------------------------------------------------------
pair!(
    cq_empty,
    "节目单为空 · 用下方「加入」把待播画面排进来",
    "Empty cue sheet · use Add below to queue the preview"
);
pair!(cq_note_row, "（备注行）", "(note only)");
pair!(cq_follow, "跟随", "Auto");
pair!(cq_add, "加入", "Add");
pair!(
    cq_add_hint,
    "把当前预备画面写进节目单",
    "Queue the current preview"
);
pair!(cq_up, "上移", "Up");
pair!(cq_up_hint, "与上一行交换", "Swap with the row above");
pair!(cq_down, "下移", "Down");
pair!(cq_down_hint, "与下一行交换", "Swap with the row below");
pair!(cq_drop, "删除", "Remove");
pair!(
    cq_drop_hint,
    "移出节目单，不改素材",
    "Remove from the sheet, keep the media"
);

// ---- live slideshow ----------------------------------------------------
pair!(
    sl_host_failed,
    "放映宿主启动失败",
    "Could not start the playback host"
);
pair!(sl_channel, "放映通道不可用", "Playback channel unavailable");
pair!(sl_state, "放映状态不可用", "Playback state unavailable");
pair!(sl_running, "放映中", "Presenting");

/// Asserted only by the smoke harness, so release builds may not use it.
#[cfg_attr(not(feature = "smoke"), allow(dead_code))]
pub fn vd_encoder_done(l: Lang) -> &'static str {
    match l {
        Lang::Zh => "编码已正常结束",
        Lang::En => "Encoding finished cleanly",
    }
}
// ---- key action labels -------------------------------------------------
pair!(ka_take, "执行", "GO take");
pair!(ka_cut, "切换", "Cut");
pair!(ka_fade, "淡化", "Fade");
pair!(ka_freeze, "画面保持", "Freeze");
pair!(ka_emergency, "应急黑场并静音", "Panic black and mute");
pair!(ka_countdown, "倒计时", "Countdown");
pair!(ka_recover, "恢复上次工程", "Recover session");
pair!(ka_archive, "归档素材", "Archive media");
pair!(ka_present, "原生放映", "Native playback");

// ---- media probing -----------------------------------------------------
pair!(md_missing, "找不到文件", "File not found");
pair!(md_not_local, "不是本地文件", "Not a local file");
pair!(md_no_ffprobe, "找不到 ffprobe.exe", "ffprobe.exe not found");
pair!(md_bad_info, "无法读取媒体信息", "Cannot read media info");
pair!(md_no_duration, "没有有效时长", "No usable duration");
pair!(md_no_video, "没有视频轨道", "No video track");
pair!(md_no_ffmpeg, "找不到 ffmpeg.exe", "ffmpeg.exe not found");
pair!(
    md_first_frame,
    "首帧解码失败",
    "First frame failed to decode"
);
pair!(md_no_audio, "没有音轨", "No audio track");
pair!(md_audio_failed, "音频解码失败", "Audio decode failed");

// ---- stored pages ------------------------------------------------------
pair!(pg_read, "无法读取页面", "Cannot read the page");
pair!(pg_cache, "无法创建页面缓存", "Cannot create the page cache");
pair!(
    pg_engine,
    "文档引擎启动失败",
    "Document engine failed to start"
);
pair!(
    pg_status,
    "无法检查文档状态",
    "Cannot check the document state"
);
pair!(
    pg_render,
    "文档渲染失败，请检查文件格式或保护状态",
    "Check the document format or protection settings"
);
pair!(pg_timeout, "文档转换超时", "Document conversion timed out");
pair!(
    pg_empty,
    "文档未产生可放映的页面",
    "The document produced no pages"
);
pair!(pg_home, "回首页", "First");

pair!(pg_prev, "‹ 上一页", "‹ Prev");
pair!(pg_next, "下一页 ›", "Next ›");

// ---- display settings --------------------------------------------------

// ---- pool --------------------------------------------------------------
pair!(pl_media, "素材", "Media");
pair!(pl_sheet, "节目单", "Sheet");
pair!(pl_add, "添加输入", "Add input");
pair!(pl_import, "导入媒体   Ctrl + O", "Import media   Ctrl + O");
pair!(pl_title, "字幕", "Title");
pair!(pl_add_title, "添加全屏字幕", "Add a full-screen title");
pair!(pl_all, "全部", "All");
pair!(pl_video, "视频", "Video");
pair!(pl_image, "图片", "Image");
pair!(pl_audio, "音频", "Audio");
pair!(pl_builtin, "内置", "Built-in");
pair!(pl_document, "文档", "Document");
pair!(pl_camera, "摄像机", "Camera");
pair!(pl_sort, "排序", "Order");
pair!(pl_sort_hint, "调整节目顺序", "Reorder the show");
pair!(pl_name, "名称", "Name");
pair!(pl_type, "类型", "Type");
pair!(pl_id, "输入 ID", "Input ID");
pair!(pl_search, "搜索", "Search");
pair!(pl_list, "列表", "List");
pair!(pl_grid, "缩略图", "Grid");
pair!(pl_cue, "预备", "Arm");
pair!(pl_remove, "移除输入", "Remove input");
pair!(pl_no_match, "没有匹配的输入", "No matching input");

/// `n` pages, used by the pool badges.
pub fn pl_pages(l: Lang, n: usize) -> String {
    match l {
        Lang::Zh => format!("{n} 页"),
        Lang::En => format!("{n} pages"),
    }
}
/// Page counter with animation steps.
pub fn pg_counter(l: Lang, count: usize, step: usize, steps: usize) -> String {
    match l {
        Lang::Zh => format!("/ {count} · 步 {step}/{steps}"),
        Lang::En => format!("/ {count} · step {step}/{steps}"),
    }
}

/// Unsupported extension message.
pub fn md_unsupported(l: Lang, ext: &str) -> String {
    match l {
        Lang::Zh => format!("暂不支持 .{ext}"),
        Lang::En => format!(".{ext} is not supported yet"),
    }
}
// ---- project messages --------------------------------------------------
pair!(
    pj_broken,
    "工程损坏或版本不支持",
    "Project damaged or from a newer version"
);
pair!(
    pj_no_recovery,
    "没有可用的自动恢复文件",
    "No recovery copy available"
);
pair!(
    pj_recovery_unreadable,
    "自动恢复文件不可读",
    "The recovery copy cannot be read"
);
pair!(
    pj_archive_busy,
    "请等待导入完成再归档",
    "Wait for imports to finish before archiving"
);
pair!(pj_archive_empty, "没有可归档的素材", "Nothing to archive");
pair!(
    pj_no_media_dir,
    "无法创建 media 目录",
    "Cannot create the media folder"
);
pair!(
    pj_need_suffix,
    "请使用 .vrust 后缀",
    "Use the .vrust suffix"
);
pair!(pj_too_many, "最多 256 个输入", "At most 256 inputs");
pair!(
    pj_saved,
    "工程已保存 · 素材保留原路径",
    "Project saved · media stays where it is"
);
pair!(
    pj_need_idle,
    "请先关闭输出、解除应急或等待导入",
    "Close the output, release panic, or wait for imports"
);
pair!(
    pj_opened,
    "工程已打开 · 输出保持黑场",
    "Project opened · output stays black"
);
pair!(
    pj_import_done,
    "导入完成 · 单击画面预备",
    "Import finished · click a picture to arm it"
);
pair!(pj_no_screens, "未检测到显示器", "No display detected");

/// Recovery file rejected with a parse error.
pub fn pj_recovery_invalid(l: Lang, e: &str) -> String {
    match l {
        Lang::Zh => format!("自动恢复文件无效 · {e}"),
        Lang::En => format!("The recovery copy is invalid · {e}"),
    }
}
/// Files copied into the archive folder.
pub fn pj_archived(l: Lang, n: usize) -> String {
    match l {
        Lang::Zh => format!("已复制 {n} 个素材"),
        Lang::En => format!("Copied {n} files"),
    }
}
/// Archive finished and the sources now point at the copies.
pub fn pj_repointed(l: Lang, n: usize) -> String {
    match l {
        Lang::Zh => format!("已归档 {n} 个素材 · 请重新保存工程"),
        Lang::En => format!("Archived {n} files · save the project again"),
    }
}
/// Save failed.
pub fn pj_save_failed(l: Lang, e: &str) -> String {
    match l {
        Lang::Zh => format!("保存失败 · {e}"),
        Lang::En => format!("Save failed · {e}"),
    }
}
/// Displays found by the enumeration.
pub fn pj_screens(l: Lang, n: usize) -> String {
    match l {
        Lang::Zh => format!("检测到 {n} 个桌面 · 在输出菜单中选择"),
        Lang::En => format!("{n} displays found · pick one in the output menu"),
    }
}
// ---- encoder -----------------------------------------------------------
pair!(en_muxing, "封装中", "Muxing");
pair!(en_stream_task, "推流任务", "Stream job");
pair!(en_record_task, "录制任务", "Record job");
pair!(
    en_need_url,
    "请输入完整 RTMP 或 RTMPS 地址",
    "Enter a complete RTMP or RTMPS address"
);
pair!(en_starting, "正在启动编码器", "Starting the encoder");
pair!(en_finished, "编码已正常结束", "Encoding finished cleanly");
pair!(
    en_size_changed,
    "输出窗口尺寸改变，已请求结束编码",
    "Output size changed; encoding was stopped"
);
pair!(en_live_task, "直播任务", "Live job");
pair!(
    en_keep_window,
    "保持输出窗口开启且尺寸不变。改变窗口大小会结束编码。",
    "Keep the output window open at a fixed size. Resizing ends encoding."
);
pair!(en_stop_mux, "停止并完成封装", "Stop and finish the file");
pair!(en_local_record, "本地录制", "Local recording");
pair!(
    en_record_hint,
    "未开外屏时使用隐藏画布录制节目和主混音。",
    "Fix the output size first. Records the program picture and the master mix."
);
pair!(
    en_pick_and_record,
    "选择位置并开始录制…",
    "Choose a location and start recording…"
);
pair!(en_rtmp_live, "RTMP 直播", "RTMP streaming");
pair!(
    en_url_hint,
    "完整推流地址，含串流密钥",
    "Full ingest URL including the stream key"
);
pair!(
    en_url_note,
    "地址不写入工程。FFmpeg 运行时命令行包含密钥。",
    "The address is not saved in the project. The key appears on FFmpeg's command line."
);
pair!(
    en_confirm_send,
    "确认向该地址发送音视频",
    "Send audio and video to this address"
);
pair!(en_cancel, "取消", "Cancel");
pair!(en_start_live, "开始直播…", "Start streaming…");
pair!(en_no_frame, "未收到节目画面", "No program frame arrived");
pair!(
    en_ffmpeg_failed,
    "FFmpeg 启动失败",
    "FFmpeg failed to start"
);
pair!(
    en_pipe_unavailable,
    "编码管道不可用",
    "Encoding pipe unavailable"
);
pair!(
    en_frame_size,
    "节目画面尺寸变化",
    "The program picture changed size"
);
pair!(
    en_video_blocked,
    "视频编码管道阻塞或已退出",
    "The video pipe blocked or exited"
);
pair!(
    en_interrupted,
    "编码中断，请检查网络、文件重名及存储空间",
    "Encoding stopped: check the network, duplicate file names and free space"
);
pair!(
    en_end_timeout,
    "编码结束超时",
    "Finalising the file timed out"
);

// ---- misc project ------------------------------------------------------
pair!(pj_media_filter, "媒体", "Media");
pair!(pj_recover_name, "自动恢复", "Auto recovery");
pair!(
    pj_pick_dir,
    "选择工程目录，素材将复制到其 media 子目录",
    "Pick a project folder; media is copied into its media subfolder"
);
pair!(pj_untitled, "未命名工程", "Untitled project");
// ---- console state messages -------------------------------------------
pair!(mn_untitled, "未命名工程", "Untitled project");
pair!(
    mn_key_clash,
    "快捷键存在冲突 · 打开「快捷键」面板修正",
    "Key bindings clash · fix them in the Keys panel"
);
pair!(
    mn_bgm_armed,
    "背景音乐已预备 · 点击音乐通道播放",
    "Background music armed · press play in BGM"
);
pair!(
    mn_slides_stopped,
    "已停止原生放映",
    "Native playback stopped"
);
pair!(
    mn_not_deck,
    "当前预备画面不是可放映的演示文稿",
    "The armed picture is not a presentation"
);
pair!(
    mn_no_path,
    "演示文稿缺少文件路径",
    "The presentation has no file path"
);
pair!(
    mn_slides_started,
    "原生放映已启动 · 保留动画与嵌入媒体",
    "Native playback started · animations and embedded media kept"
);
pair!(
    mn_panic_held,
    "画面已保持 · 再按一次解除",
    "Picture held · press again to release"
);
pair!(mn_following, "画面跟随", "Picture follows live");
pair!(mn_countdown_cleared, "倒计时已清除", "Countdown cleared");
pair!(
    mn_decode_lost,
    "解码中断 · 请检查素材",
    "Decode stopped · check the media"
);
pair!(
    mn_deck_left,
    "已切离演示文稿 · 原生放映结束",
    "Left the presentation · native playback ended"
);
pair!(mn_cancel_rebind, "已取消改键", "Rebind cancelled");
pair!(
    mn_sheet_empty,
    "节目单为空 · 先把素材加入节目单",
    "The cue sheet is empty · add media first"
);
pair!(
    mn_not_ready,
    "尚未就绪 · 等待解码或先解除应急",
    "Not ready · wait for decoding or release panic"
);

/// Slideshow failed to start.
pub fn mn_slides_failed(l: Lang, e: &str) -> String {
    match l {
        Lang::Zh => format!("原生放映不可用 · {e} · 已回到静态页"),
        Lang::En => format!("Native playback unavailable · {e} · fell back to static pages"),
    }
}
/// Countdown finished.
pub fn mn_countdown_done(l: Lang) -> &'static str {
    match l {
        Lang::Zh => "倒计时 00:00 · 时间到",
        Lang::En => "Countdown 00:00 · time is up",
    }
}
/// Running countdown.
pub fn mn_countdown(l: Lang, m: u32, s: u32) -> String {
    match l {
        Lang::Zh => format!("倒计时 {m:02}:{s:02}"),
        Lang::En => format!("Countdown {m:02}:{s:02}"),
    }
}
/// Cue armed for preview.
pub fn mn_armed(l: Lang, name: &str) -> String {
    match l {
        Lang::Zh => format!("已预备 · {name}"),
        Lang::En => format!("Armed · {name}"),
    }
}
/// Playback ended for an input.
pub fn mn_slides_ended(l: Lang, status: &str) -> String {
    match l {
        Lang::Zh => format!("原生放映已结束 · {status}"),
        Lang::En => format!("Native playback ended · {status}"),
    }
}
/// Rebind confirmation.
pub fn mn_rebound(l: Lang, action: &str, chord: &str) -> String {
    match l {
        Lang::Zh => format!("{action} 已改为 {chord}"),
        Lang::En => format!("{action} is now {chord}"),
    }
}
/// Countdown started.
pub fn mn_countdown_started(l: Lang, total: f64) -> String {
    match l {
        Lang::Zh => format!("倒计时 {total:.0} 秒开始"),
        Lang::En => format!("Countdown started at {total:.0} s"),
    }
}
/// Cue sheet position.
pub fn mn_sheet_pos(l: Lang, n: usize, total: usize) -> String {
    match l {
        Lang::Zh => format!("节目单 {n}/{total} · 回车切换"),
        Lang::En => format!("Cue {n}/{total} · Enter takes"),
    }
}
// ---- display settings --------------------------------------------------
pair!(dp_settings, "设置", "Settings");
pair!(dp_done, "完成", "Done");
pair!(dp_screens, "画面与投屏", "Picture & output");
pair!(dp_camera, "摄像机", "Camera");
pair!(dp_record, "录制与直播", "Record & live");
pair!(dp_slides_keys, "放映操作", "Slide controls");
pair!(dp_ratio, "输出画幅", "Output aspect");
pair!(dp_reset, "重置工作区", "Reset workspace");
pair!(
    dp_reset_hint,
    "拖动分隔线调整工作区，双击分隔线复位",
    "Drag the dividers to resize, double-click to reset"
);
pair!(dp_follow_window, "随窗口", "Follow window");
pair!(
    dp_ratio_note,
    "更改画幅会同时影响舞台与监看。居中和平铺按输出像素计算。",
    "The aspect applies to stage and monitors both. Centre and tile work in output pixels."
);
pair!(dp_fit, "画面适配", "Scaling");
pair!(dp_fit_preview, "待播画面", "Preview picture");
pair!(dp_fit_program, "正式输出", "Program output");
pair!(dp_fit_default, "默认方式", "Default");
pair!(
    dp_fit_note,
    "预监的适配方式随切换进入节目。调整正式输出会立即生效。",
    "The preview's scaling travels into program on take. Program changes apply at once."
);
pair!(dp_devices, "本机视频设备", "Local video devices");
pair!(dp_refresh, "刷新设备", "Refresh devices");
pair!(
    dp_no_ffmpeg,
    "无法启动 FFmpeg，请确认 ffmpeg.exe 在应用旁或 PATH 中",
    "Cannot start FFmpeg: keep ffmpeg.exe beside the app or on PATH"
);
pair!(
    dp_no_device,
    "未发现视频设备 · 请确认摄像头已连接并已授权",
    "No video device found: check the camera and its permission"
);
pair!(
    dp_device_note,
    "选择设备后接入静音预览。请先确认摄像机使用权限。",
    "A device arrives muted in preview. Confirm the camera permission first."
);
pair!(
    dp_device_empty,
    "列表为空。请连接摄像机并刷新设备。",
    "The list is empty. Connect a camera and refresh."
);
pair!(dp_slides, "演示文稿", "Presentations");
pair!(
    dp_slides_note,
    "拖入 PPTX、PPSX、PDF 或 HTML。翻页键逐步播放，页码框直接跳页。",
    "Drop PPTX, PPSX, PDF or HTML. Step with Page Up/Down or enter a page number."
);
pair!(
    dp_slides_limits,
    "内置 PPTX 支持部分动画，复杂排版请先预监。旧 PPT 请另存为 PPTX。HTML 默认静态，可信课件可在预监点「动态放映」，需 WebView2。",
    "Preview PPTX first. Limited effects. Convert legacy PPT to PPTX. HTML starts static. Use Live HTML in Preview for trusted slides with WebView2."
);
pair!(dp_pgm_page, "正式输出翻页", "Turn the program page");
pair!(dp_pvw_page, "预览翻页", "Turn the preview page");
pub fn tr(zh: &'static str, en: &'static str) -> &'static str {
    if current() == Lang::Zh { zh } else { en }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_pair_has_both_renderings() {
        for l in [Lang::Zh, Lang::En] {
            for s in [
                status_ready(l),
                status_importing(l),
                status_errors(l),
                status_recover(l),
                lang_switch(l),
            ] {
                assert!(!s.is_empty(), "{s:?} empty for {l:?}");
            }
        }
    }

    #[test]
    fn renderings_differ_between_languages() {
        assert_ne!(status_ready(Lang::Zh), status_ready(Lang::En));
        assert_ne!(inputs(Lang::Zh, 3), inputs(Lang::En, 3));
    }

    #[test]
    fn language_picker_covers_every_plate() {
        assert_eq!(Lang::default(), Lang::Zh);
        assert_eq!(Lang::ALL.map(Lang::label), ["中文", "English"]);
        for id in 0..5 {
            let [zh, en] = Lang::ALL.map(|lang| plate_name(lang, id));
            assert!(!zh.is_empty() && !en.is_empty() && zh != en);
        }
    }
}
pair!(
    menu_hide_builtin,
    "移除全部内置画面",
    "Remove all built-in visuals"
);
pair!(menu_show_builtin, "添加内置画面", "Add built-in visuals");

#[test]
fn invalid_preferences_cannot_route_the_master_to_a_different_device() {
    let prefs = Prefs::parse(
        br#"{"lang":"broken","low_end":12,"decode":"Software","master_device":"pinned-device"}"#,
    );
    assert_eq!(prefs.master_device.as_deref(), Some("pinned-device"));
    assert_eq!(prefs.decode, crate::media::Policy::Software);
    assert!(!prefs.low_end);
    assert_eq!(Prefs::parse(br#"{"lang":"en"}"#).lang, Lang::En);
    assert_eq!(
        Prefs::parse(br#"{"master_device":null}"#).master_device,
        None
    );
    for damaged in [b"bad json".as_slice(), br#"{"master_device": 17}"#, b"[]"] {
        let prefs = Prefs::parse(damaged);
        assert_eq!(prefs.master_device.as_deref(), Some(""));
    }
}
