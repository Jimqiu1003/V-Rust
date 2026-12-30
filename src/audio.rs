//! Two independent stereo buses. UI replaces receivers, never waits on WASAPI.
use crate::media::{BLOCK, Samples, sound};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use crossbeam_channel::{Receiver, Sender, unbounded};
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, Ordering::Relaxed},
    },
};

type Feed = Option<(Receiver<Samples>, Clock)>;
#[derive(Clone)]
pub struct Clock {
    samples: Arc<std::sync::atomic::AtomicU64>,
    rate: u32,
}
impl Clock {
    pub fn time(&self) -> f64 {
        self.samples.load(Relaxed) as f64 / self.rate as f64
    }
}
#[derive(Default)]
struct Tap {
    gain: AtomicU32,
    paused: AtomicBool,
    peak: [AtomicU32; 2],
}
#[derive(Default)]
struct Reader {
    rx: Option<Receiver<Samples>>,
    clock: Option<Clock>,
    count: u64,
    block: Option<Samples>,
    offset: usize,
}
impl Reader {
    fn next(&mut self) -> [f32; 2] {
        if self.block.is_none() {
            self.block = self.rx.as_ref().and_then(|r| r.try_recv().ok());
            self.offset = 0;
        }
        let Some(block) = &self.block else {
            return [0.; 2];
        };
        self.count += 1;
        let pair = block[self.offset];
        self.offset += 1;
        if self.offset == BLOCK {
            self.block = None;
        }
        pair
    }
}
#[derive(Default)]
struct Shared {
    taps: [Tap; 3],
    fault: AtomicBool,
}
pub struct Audio {
    _stream: Option<cpal::Stream>,
    name: String,
    endpoint: Option<String>,
    tx: Sender<(usize, Feed)>,
    shared: Arc<Shared>,
    pub rate: u32,
    pub tap: Receiver<Vec<f32>>,
    pub enabled: Arc<AtomicBool>,
    pub input_gain: [f32; 2],
    pub levels: [f32; 3],
    pub mute: [bool; 3],
    pub input_mute: [bool; 2],
    pub held: [[f32; 2]; 3],
    hold_until: [[std::time::Instant; 2]; 3],
    pub selected: usize,
    pub peaks: [[f32; 2]; 3],
}
fn feed_for(path: &Path, pos: f64, rate: u32, looping: bool) -> (Receiver<Samples>, Clock) {
    (
        sound(path, pos, rate, looping),
        Clock {
            samples: Default::default(),
            rate,
        },
    )
}
impl Audio {
    pub fn new(target: Option<&str>) -> Self {
        let (tx, rx) = unbounded();
        let shared = Arc::new(Shared::default());
        let (sink, tap) = crossbeam_channel::bounded(32);
        let enabled = Arc::new(AtomicBool::new(false));
        let device = resolve(target);
        let name = device
            .as_ref()
            .and_then(|d| d.description().ok())
            .map(|d| d.name().to_owned())
            .unwrap_or_default();
        let endpoint = device
            .as_ref()
            .and_then(|d| d.id().ok())
            .map(|d| d.to_string());
        let (stream, rate) = device
            .and_then(|d| open(d, rx, shared.clone(), sink, enabled.clone()))
            .map_or((None, 48000), |(s, r)| (Some(s), r));
        Self {
            _stream: stream,
            name,
            endpoint,
            tap,
            enabled,
            tx,
            shared,
            rate,
            input_gain: [1.; 2],
            levels: [0.82, 0.65, 0.85],
            mute: [false; 3],
            input_mute: [false; 2],
            held: [[0.; 2]; 3],
            hold_until: [[std::time::Instant::now(); 2]; 3],
            selected: 2,
            peaks: [[0.; 2]; 3],
        }
    }
    pub fn available(&self) -> bool {
        self._stream.is_some() && !self.shared.fault.load(Relaxed)
    }
    pub fn route(&self, index: usize, source: Option<(&Path, f64, bool)>) -> Option<Clock> {
        if !self.available() {
            return None;
        }
        let feed = source.map(|(p, t, looping)| feed_for(p, t, self.rate, looping));
        let clock = feed.as_ref().map(|(_, c)| c.clone());
        self.tx.send((index, feed)).ok()?;
        clock
    }
    pub fn update(&mut self, paused: [bool; 2], silent: bool) {
        let now = std::time::Instant::now();
        for (i, t) in self.shared.taps.iter().enumerate() {
            let volume =
                if self.mute[i] || self.input_mute.get(i) == Some(&true) || (i == 2 && silent) {
                    0.
                } else {
                    self.levels[i] * self.input_gain.get(i).copied().unwrap_or(1.)
                };
            t.gain.store(volume.to_bits(), Relaxed);
            t.paused
                .store(paused.get(i).copied().unwrap_or(false), Relaxed);
            for (j, peak) in t.peak.iter().enumerate() {
                let v = f32::from_bits(peak.swap(0, Relaxed));
                self.peaks[i][j] = v.max(self.peaks[i][j] * 0.86);
                if v >= self.held[i][j] || now >= self.hold_until[i][j] {
                    self.held[i][j] = v;
                    self.hold_until[i][j] = now + std::time::Duration::from_millis(1200);
                }
            }
        }
    }
}
fn open(
    device: cpal::Device,
    control: Receiver<(usize, Feed)>,
    shared: Arc<Shared>,
    sink: Sender<Vec<f32>>,
    enabled: Arc<AtomicBool>,
) -> Option<(cpal::Stream, u32)> {
    let config = device.default_output_config().ok()?;
    use cpal::SampleFormat::*;
    macro_rules! build {
        ($t:ty) => {
            build::<$t>(device, config, control, shared, sink, enabled)
        };
    }
    match config.sample_format() {
        F32 => build!(f32),
        I16 => build!(i16),
        I32 => build!(i32),
        U16 => build!(u16),
        F64 => build!(f64),
        _ => None,
    }
}
fn build<T: cpal::SizedSample + cpal::FromSample<f32>>(
    device: cpal::Device,
    config: cpal::SupportedStreamConfig,
    control: Receiver<(usize, Feed)>,
    shared: Arc<Shared>,
    sink: Sender<Vec<f32>>,
    enabled: Arc<AtomicBool>,
) -> Option<(cpal::Stream, u32)> {
    let channels = config.channels() as usize;
    let rate = config.sample_rate();
    // In a benchmark the encoder still gets the real mix. Keep the test
    // signal off the physical speakers, including in portable builds.
    let silent_monitor = std::env::args_os()
        .any(|a| (cfg!(feature = "smoke") && a == "--smoke") || a == "--benchmark");
    let mut readers = [Reader::default(), Reader::default()];
    let faults = shared.clone();
    let stream = device
        .build_output_stream(
            config.into(),
            move |data: &mut [T], _| {
                while let Ok((i, rx)) = control.try_recv() {
                    let (stream, clock) = rx.unzip();
                    readers[i] = Reader {
                        rx: stream,
                        clock,
                        ..Default::default()
                    };
                }
                let gain = shared
                    .taps
                    .each_ref()
                    .map(|t| f32::from_bits(t.gain.load(Relaxed)));
                let paused = shared.taps.each_ref().map(|t| t.paused.load(Relaxed));
                if !enabled.load(Relaxed)
                    && readers
                        .iter()
                        .enumerate()
                        .all(|(i, r)| paused[i] || r.rx.is_none())
                {
                    data.fill(T::EQUILIBRIUM);
                    return;
                }
                let mut peaks = [[0_f32; 2]; 3];
                let mut capture = (enabled.load(Relaxed) && !sink.is_full())
                    .then(|| Vec::with_capacity(data.len() / channels * 2));
                for frame in data.chunks_exact_mut(channels) {
                    let mut out = [0_f32; 2];
                    for (i, reader) in readers.iter_mut().enumerate() {
                        if paused[i] || reader.rx.is_none() {
                            continue;
                        }
                        let pair = reader.next();
                        for j in 0..2 {
                            let s = pair[j] * gain[i];
                            peaks[i][j] = peaks[i][j].max(s.abs());
                            out[j] += s;
                        }
                    }
                    frame.fill(T::EQUILIBRIUM);
                    for j in 0..2 {
                        let mixed = out[j] * gain[2];
                        peaks[2][j] = peaks[2][j].max(mixed.abs());
                        out[j] = mixed.clamp(-1., 1.);
                    }
                    if channels == 1 {
                        let mono = (out[0] + out[1]) * 0.5;
                        out.fill(mono);
                        frame[0] = T::from_sample(out[0]);
                    } else {
                        frame[0] = T::from_sample(out[0]);
                        frame[1] = T::from_sample(out[1]);
                    }
                    if let Some(samples) = capture.as_mut() {
                        samples.extend_from_slice(&out);
                    }
                }
                if let Some(samples) = capture {
                    let _ = sink.try_send(samples);
                }
                if silent_monitor {
                    data.fill(T::EQUILIBRIUM);
                }
                for reader in &readers {
                    if let Some(clock) = &reader.clock {
                        clock.samples.store(reader.count, Relaxed);
                    }
                }
                for (tap, pair) in shared.taps.iter().zip(peaks) {
                    for (v, p) in tap.peak.iter().zip(pair) {
                        v.fetch_max(p.to_bits(), Relaxed);
                    }
                }
            },
            move |_| faults.fault.store(true, Relaxed),
            None,
        )
        .ok()?;
    stream.play().ok()?;
    Some((stream, rate))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn starvation_outputs_silence_and_resumes() {
        let (tx, rx) = unbounded();
        let mut reader = Reader {
            rx: Some(rx),
            ..Default::default()
        };
        assert_eq!(reader.next(), [0.; 2]);
        tx.send(Box::new([[0.25, -0.5]; BLOCK])).unwrap();
        for _ in 0..BLOCK {
            assert_eq!(reader.next(), [0.25, -0.5])
        }
        assert_eq!(reader.next(), [0.; 2]);
    }
}

#[test]
#[ignore = "requires VRUST_FIXTURE with a 3 second tone"]
fn repeated_clip_pcm() {
    let file = std::path::PathBuf::from(std::env::var_os("VRUST_FIXTURE").unwrap());
    let (rx, _) = feed_for(&file, 0., 48000, true);
    let mut pcm = rx.into_iter().flat_map(|b| b.into_iter());
    for pass in 0..100 {
        let audible = pcm
            .by_ref()
            .take(3 * 48000)
            .filter(|v| v[0].abs() > 0.01)
            .count();
        assert!(
            audible > 100000,
            "pass {pass} has only {audible} audible samples"
        );
    }
}

fn resolve(target: Option<&str>) -> Option<cpal::Device> {
    let host = cpal::default_host();
    match target {
        None => host.default_output_device(),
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
                if self.decks[i].id != 0 && self.decks[i].pos < self.src(self.decks[i].id).length {
                    self.route(i);
                }
            }
            return;
        }
        if self.audio.available() || self.studio.session.is_some() {
            return;
        }
        ctx.request_repaint_after(Duration::from_secs(1));
        let due = ep
            .retry
            .get_or_insert_with(|| Instant::now() + Duration::from_secs(3));
        if Instant::now() >= *due {
            // Pin even a formerly default endpoint during fault recovery.
            let target = self
                .prefs
                .master_device
                .clone()
                .or_else(|| self.audio.endpoint.clone());
            ep.switch(ctx, target, self.prefs.master_device.is_some());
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
                tr("设备离线 · 请检查接线", "Output offline · check cable"),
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
            self.studio.session.is_none() && ep.opening.is_none() && !self.bus.locked(),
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
fn cumulative_pcm_clock_tracks_a_hundred_video_wraps() {
    use crate::deck::{Deck, Tick};
    let ctx = eframe::egui::Context::default();
    let mut d = Deck::default();
    d.repeat = true;
    d.looped = true;
    d.playing = true;
    let samples = Arc::new(std::sync::atomic::AtomicU64::new(0));
    d.set_clock(Some(Clock {
        samples: samples.clone(),
        rate: 48000,
    }));
    for n in 0..100 {
        assert_eq!(d.tick(&ctx, 3.), Tick::Idle);
        samples.store((n * 3 + 1) * 48000, Relaxed);
        assert_eq!(d.tick(&ctx, 3.), Tick::Idle);
        assert_eq!(d.pos, 1.);
        samples.store((n + 1) * 3 * 48000, Relaxed);
        assert_eq!(d.tick(&ctx, 3.), Tick::Loop);
        assert_eq!(d.pos, 0.);
    }
}
