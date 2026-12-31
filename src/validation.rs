//! Optional local UI integration check. Never sends sound to the output device.
use crate::{Console, Fx, Kind};
use eframe::egui::*;
use std::{fs::File, time::Duration};

impl Console {
    pub fn validate(&mut self, ctx: &Context) {
        if !self.smoke {
            return;
        }
        // Same pace as a real session (see Console::tick); a tighter loop here
        // would inflate the UI cost that the smoke run is supposed to measure.
        if !self.playout.decks[1].playing {
            ctx.request_repaint_after(Duration::from_millis(33));
        }
        if std::env::var_os("VRUST_INSPECT_CHECK").is_some() {
            self.workspace.inspect = true;
        }
        let seconds = std::env::var("VRUST_SAMPLE_SECONDS")
            .ok()
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|s| s.is_finite())
            .unwrap_or(1.4)
            .clamp(1., 86400.);
        let soak = std::env::var_os("VRUST_SOAK").is_some();
        if self.started.elapsed().as_secs_f64() > 40. + seconds {
            panic!(
                "smoke timeout at {} s, playing={}, error={}, frames={}",
                self.playout.decks[1].pos,
                self.playout.decks[1].playing,
                self.playout.decks[1].error,
                self.playout.decks[1].decoded()
            );
        }
        if self.jobs.busy > 0 {
            return;
        }
        if !self.errors.is_empty() {
            panic!("import failed {:?}", self.errors);
        }
        let clip = self
            .catalog
            .loaded()
            .iter()
            .find(|s| s.kind == Kind::Clip)
            .map(|s| s.id);
        if let Some(id) = clip {
            if self.playout.bus.program == 0 {
                if self.playout.bus.preview != id {
                    self.playout.bus.mute();
                    self.cue(id);
                    return;
                }
                if !self.ready() {
                    return;
                }
                assert!(self.playout.bus.silent());
                self.take(Fx::Fade);
                self.playout.decks[1].repeat = soak;
                if self.catalog.is_online(1) {
                    self.cue(1);
                }
                if std::env::var_os("VRUST_WORKSPACE_CHECK").is_some() {
                    if let Some(id) = self
                        .catalog
                        .loaded()
                        .iter()
                        .find(|s| s.id != id && s.kind == Kind::Clip)
                        .map(|s| s.id)
                    {
                        self.cue(id);
                    }
                    self.workspace =
                        serde_json::from_str(r#"{"height":0.53,"mix":0.27,"split":0.42}"#).unwrap();
                    self.input_action(4, crate::controls::Action::Overlay(3));
                }
                if std::env::var_os("VRUST_RECORD_CHECK").is_some() {
                    self.start_encoder(Some("check.mp4".into()));
                } else if std::env::var_os("VRUST_LOCAL_CHECK").is_some() {
                    self.studio.url = "rtmp://127.0.0.1:19355/live/test".into();
                    self.start_encoder(None);
                }
            }
            if std::env::var_os("VRUST_FREEZE_CHECK").is_some() {
                let pos = self.playout.decks[1].pos;
                let freeze = (2.0..5.0).contains(&pos);
                if freeze != self.playout.bus.still() {
                    self.playout.bus.freeze();
                    if freeze {
                        self.input_action(4, crate::controls::Action::Overlay(0));
                        self.pin_program();
                        self.controls.layers[0] = None;
                    } else {
                        self.playout.still = None;
                    }
                }
                if pos > 7. && !self.playout.bus.locked() {
                    self.emergency();
                }
            }
            if (std::env::var_os("VRUST_RECORD_CHECK").is_some()
                || std::env::var_os("VRUST_LOCAL_CHECK").is_some())
                && self.studio.session.is_none()
            {
                assert_eq!(
                    self.studio.result,
                    crate::text::vd_encoder_done(self.prefs.lang)
                );
                if soak {
                    assert!(self.started.elapsed().as_secs_f64() >= seconds);
                }
            }
            if (if soak {
                self.started.elapsed().as_secs_f64()
            } else {
                self.playout.decks[1].pos
            }) < seconds
                || self.playout.transition.is_some()
                || (soak && !self.playout.decks[1].ready())
            {
                return;
            }
            assert_eq!(self.playout.bus.program, id);
            assert!(self.playout.decks[1].ready());
            if let Some(s) = &mut self.studio.session {
                s.finish();
                return;
            }
        } else if std::env::var_os("VRUST_DOC_CHECK").is_some() {
            let ids: Vec<_> = self
                .catalog
                .loaded()
                .iter()
                .filter(|s| s.pages.is_some())
                .map(|s| {
                    assert_eq!(s.pages.as_ref().unwrap().count, 3);
                    s.id
                })
                .collect();
            assert_eq!(ids.len(), 3);
            if self.playout.bus.program == 0 {
                if self.playout.bus.preview != ids[0] {
                    self.cue(ids[0]);
                    return;
                }
                if self.playout.decks[0].page != 1 {
                    self.jump(0, 1, ctx);
                    return;
                }
                self.take(Fx::Cut);
                assert_eq!(self.playout.decks[1].page, 1);
                self.cue(ids[0]);
                assert!(self.ready());
                self.playout.last_take = None; // exercise a second page take independently of the repeat guard
                self.take(Fx::Cut);
                assert_eq!(self.playout.decks[1].page, 0);
                self.cue(ids[1]);
                return;
            }
            if std::env::var_os("VRUST_EVENT_CHECK").is_some() && self.library.sheet_view {
                if self.sheet.live.is_none() {
                    self.cue_go();
                    return;
                }
                assert_eq!(self.playout.bus.program, ids[1]);
                assert_eq!(self.playout.decks[1].page, 2);
                assert_eq!(self.sheet.armed, 2);
                if !self.sheet_allowed() || !self.playout.decks[0].ready() {
                    return;
                }
            }
            if self.playout.decks[1].page != 2 {
                self.jump(1, 2, ctx);
                return;
            }
            if std::env::var_os("VRUST_SETTINGS_CHECK").is_some()
                && !matches!(self.dialog, crate::Dialog::Settings)
            {
                self.dialog = crate::Dialog::Settings;
                return;
            }
        } else if self.started.elapsed().as_secs_f32() < 0.5 {
            return;
        }
        if matches!(self.dialog, crate::Dialog::Settings) && {
            let now = ctx.input(|i| i.time);
            let start =
                ctx.data_mut(|d| *d.get_temp_mut_or_insert_with(Id::new("modal_wait"), || now));
            now - start < 0.4
        } {
            return;
        }
        if std::env::var_os("VRUST_EVENT_CHECK").is_some() && !self.library.sheet_view {
            self.preset(1);
            for s in self.catalog.loaded().iter().filter(|s| s.id >= 5) {
                self.sheet.push(crate::cue::Cue {
                    source: Some(s.id),
                    page: if s.pages.is_some() { 3 } else { 0 },
                    ..Default::default()
                });
            }
            if self.sheet.cues.len() > 1 {
                self.sheet.arm(1);
                self.prepare_row();
            }
            return;
        }
        if std::env::var_os("VRUST_COMPACT_CHECK").is_some() {
            self.preset(2);
        }
        if !self.shot {
            self.shot = true;
            ctx.send_viewport_cmd(ViewportCommand::Screenshot(Default::default()));
        }
        let image = ctx.input(|i| {
            i.events.iter().find_map(|e| match e {
                Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            })
        });
        if let Some(image) = image {
            let small = std::env::var_os("VRUST_SMALL").is_some();
            let file = File::create(if small { "compact.png" } else { "console.png" }).unwrap();
            let mut encoder = png::Encoder::new(file, image.width() as u32, image.height() as u32);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let bytes = image
                .pixels
                .iter()
                .flat_map(|c| c.to_array())
                .collect::<Vec<_>>();
            encoder
                .write_header()
                .unwrap()
                .write_image_data(&bytes)
                .unwrap();
            let d = &self.playout.decks[1];
            let stats = serde_json::json!({
                "render":self.studio.render,"native_video":d.gpu_video,"nv12_upload":d.nv12_upload,"decode_size":d.frame_size,
                "elapsed_ms":self.started.elapsed().as_millis(),"submitted":d.submitted,"first_ms":d.first_ms,"software_retry":d.fallback,"encoder_repeats":self.studio.repeated.load(std::sync::atomic::Ordering::Relaxed),
                "program_seconds":d.pos,"frames_read":d.decoded(),"skipped_frames":d.dropped,
                "audio_output":self.audio.available(),"program_id":self.playout.bus.program,
                "encoder":self.studio.result,"page":d.page,"output_window":self.audience.active(),"pixels":image.size,
                "hardware":crate::hardware::summary()
            });
            let before = self.playout.bus.program;
            self.emergency();
            self.take(Fx::Cut);
            assert!(
                self.playout.bus.silent()
                    && self.playout.bus.dark()
                    && self.playout.bus.program == before
            );
            self.playout.bus.restore();
            assert!(!self.playout.bus.dark());
            std::fs::write("smoke.json", stats.to_string()).unwrap();
            self.close_output();
            self.exit = true;
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
    }
}
