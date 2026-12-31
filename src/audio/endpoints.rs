//! Endpoint selection and same-device recovery stay outside the mixer.
//! Never change the physical device during a recording or stream.
use super::Audio;
use cpal::traits::{DeviceTrait, HostTrait};
use crossbeam_channel::Receiver;
use std::sync::atomic::Ordering::Relaxed;

pub(super) fn resolve(target: Option<&str>) -> Option<cpal::Device> {
    let host = cpal::default_host();
    match target {
        None => host.default_output_device(),
        Some("") => None,
        Some(id) => host
            .output_devices()
            .ok()?
            .find(|d| d.id().is_ok_and(|v| v.to_string() == id)),
    }
}
type DeviceList = Vec<(String, String)>;
#[derive(Default)]
pub(crate) struct Endpoints {
    devices: Option<DeviceList>,
    scanning: Option<Receiver<DeviceList>>,
    opening: Option<Receiver<(Option<String>, Audio)>>,
    retry: Option<std::time::Instant>,
    failed: bool,
}
impl Endpoints {
    fn scan(&mut self, ctx: &eframe::egui::Context) {
        let (tx, rx) = crossbeam_channel::bounded(1);
        self.scanning = Some(rx);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let list = cpal::default_host()
                .output_devices()
                .into_iter()
                .flatten()
                .filter_map(|d| {
                    Some((
                        d.id().ok()?.to_string(),
                        d.description().ok()?.name().to_owned(),
                    ))
                })
                .collect();
            let _ = tx.send(list);
            ctx.request_repaint();
        });
    }
    fn switch(&mut self, ctx: &eframe::egui::Context, target: Option<String>, save: bool) {
        let (tx, rx) = crossbeam_channel::bounded(1);
        self.opening = Some(rx);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let audio = Audio::new(target.as_deref());
            let _ = tx.send((if save { target } else { None }, audio));
            ctx.request_repaint();
        });
    }
}

impl crate::Console {
    pub(crate) fn poll_endpoint(&mut self, ctx: &eframe::egui::Context) {
        use std::time::{Duration, Instant};
        let ep = &mut self.endpoints;
        if let Some(rx) = &ep.scanning
            && let Ok(list) = rx.try_recv()
        {
            ep.devices = Some(list);
            ep.scanning = None;
        }
        if let Some(rx) = &ep.opening {
            let Ok((target, mut next)) = rx.try_recv() else {
                return;
            };
            ep.opening = None;
            ep.retry = Some(Instant::now() + Duration::from_secs(4));
            ep.failed = !next.available() || self.studio.session.is_some();
            if ep.failed {
                return;
            }
            if self.prefs.master_device != target {
                self.prefs.master_device = target;
                self.prefs.save();
            }
            next.levels = self.audio.levels;
            next.mute = self.audio.mute;
            next.selected = self.audio.selected;
            next.input_gain = self.audio.input_gain;
            next.input_mute = self.audio.input_mute;
            next.update([true, true], true);
            let old = std::mem::replace(&mut self.audio, next);
            old.shared.taps[2].gain.store(0, Relaxed);
            std::thread::spawn(move || drop(old));
            for i in 1..=2 {
                if self.playout.decks[i].id != 0
                    && self.playout.decks[i].pos
                        < self.catalog.source(self.playout.decks[i].id).length
                {
                    self.route(i);
                }
            }
            return;
        }
        if self.audio.available() || self.studio.session.is_some() {
            return;
        }
        // A missing startup default is not an identity. If the OS chooses a
        // different default later, only the operator can enable that device.
        let Some(target) = self
            .prefs
            .master_device
            .as_ref()
            .or(self.audio.endpoint.as_ref())
            .filter(|id| !id.is_empty())
        else {
            return;
        };
        ctx.request_repaint_after(Duration::from_secs(1));
        let due = ep
            .retry
            .get_or_insert_with(|| Instant::now() + Duration::from_secs(3));
        if Instant::now() >= *due {
            // Pin even a formerly default endpoint during fault recovery.
            ep.switch(
                ctx,
                Some(target.clone()),
                self.prefs.master_device.is_some(),
            );
        }
    }
    pub(crate) fn audio_settings(&mut self, ui: &mut eframe::egui::Ui) {
        use crate::text::tr;
        let ep = &mut self.endpoints;
        crate::widgets::panel_title(
            ui,
            crate::glyph::Icon::Speaker,
            tr("主输出 · HDMI / USB", "Master · HDMI / USB"),
            crate::widgets::BLUE,
        );
        if self.audio.available() {
            ui.colored_label(
                crate::widgets::GREEN,
                format!("{} · {} Hz", self.audio.name, self.audio.rate),
            );
        } else {
            ui.colored_label(
                eframe::egui::Color32::LIGHT_RED,
                tr(
                    "设备离线 · 检查接线并选择设备",
                    "Output offline · check the cable and select a device",
                ),
            );
        }
        ui.small(tr("先接好礼堂音响，再选择对应设备。指定设备失联时不会切到其他扬声器。","Connect the hall system first. A pinned output will never fall back to other speakers."));
        ui.separator();
        if ep.scanning.is_none()
            && (ep.devices.is_none() || ui.button(tr("重新扫描", "Rescan")).clicked())
        {
            ep.scan(ui.ctx());
        }
        if ep.scanning.is_some() || ep.opening.is_some() {
            ui.spinner();
        }
        if self.studio.session.is_some() {
            ui.label(tr(
                "录制或直播结束后可切换和恢复设备",
                "Stop recording or streaming to change or recover the output.",
            ));
        }
        if ep.failed {
            ui.colored_label(
                eframe::egui::Color32::LIGHT_RED,
                tr(
                    "未能切换设备，保留原设置",
                    "Could not switch. Previous settings retained.",
                ),
            );
        }
        let mut choose = None;
        ui.add_enabled_ui(
            self.studio.session.is_none() && ep.opening.is_none() && !self.playout.bus.locked(),
            |ui| {
                if ui
                    .selectable_label(
                        self.prefs.master_device.is_none(),
                        tr("使用当前系统默认设备", "Use current system default"),
                    )
                    .clicked()
                {
                    choose = Some(None);
                }
                for (id, name) in ep.devices.iter().flatten() {
                    if ui
                        .selectable_label(self.prefs.master_device.as_ref() == Some(id), name)
                        .clicked()
                    {
                        choose = Some(Some(id.clone()));
                    }
                }
            },
        );
        if let Some(target) = choose {
            ep.switch(ui.ctx(), target, true);
        }
    }
}
#[test]
fn invalid_endpoint_never_uses_default() {
    assert!(resolve(Some("missing-endpoint-for-test")).is_none());
}

#[test]
fn endpoint_loss_switches_only_the_recording_clock_and_never_opens_a_new_default() {
    let ctx = eframe::egui::Context::default();
    let mut app = crate::Console::new_with_audio(&ctx, Some(Audio::disconnected()));
    app.prefs.master_device = None;
    assert!(!app.audio.software && !app.audio.available());
    // Simulate CPAL's failure notification while an existing capture is active.
    let (tap, input) = super::capture::Tap::new();
    app.audio.capture = Some(tap.clone());
    app.audio.shared.fault.store(true, Relaxed);
    app.check_recording_mix();
    assert!(app.audio.software && !app.audio.available());
    assert!(tap.health.monitor_lost.load(Relaxed));
    let block = input
        .blocks
        .recv_timeout(std::time::Duration::from_secs(2))
        .unwrap();
    assert_eq!(block.pcm[0], [0.; 2]);
    app.end_recording_mix();
    assert!(!app.audio.software && app.audio.capture.is_none());
    app.endpoints.retry = Some(std::time::Instant::now());
    app.poll_endpoint(&ctx);
    assert!(app.endpoints.opening.is_none());
    assert!(!app.audio.available());
}
