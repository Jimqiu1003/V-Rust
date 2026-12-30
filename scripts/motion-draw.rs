// Included in temporary copies of the two test binaries by compare-motion.ps1.
// Exercise the live publish path at every authoring timestamp without a monitor.
use eframe::egui::{self, ColorImage, Context, TextureHandle};

pub(super) struct Stage {
    ctx: Context,
    renderer: stage_gpu::Renderer,
    surface: stage_gpu::Surface,
    rect: egui::Rect,
}

impl Stage {
    pub(super) fn new([w, h]: [usize; 2]) -> Self {
        let renderer = stage_gpu::Renderer::new().unwrap();
        let surface =
            stage_gpu::Surface::offscreen(&renderer.device(), [w as u32, h as u32]).unwrap();
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w as f32, h as f32));
        println!("ADAPTER {}", renderer.device().name().unwrap());
        let mut stage = Self {
            ctx: Context::default(),
            renderer,
            surface,
            rect,
        };
        // Initialise fonts, shaders and staging resources before either timer starts.
        let warm = crate::media::texture(&stage.ctx, ColorImage::new([w, h], egui::Color32::BLACK));
        stage.draw(&warm);
        assert_eq!(stage.surface.read().unwrap().size, [w, h]);
        stage
    }

    fn draw(&mut self, tex: &TextureHandle) {
        let out = self.ctx.run(
            egui::RawInput {
                screen_rect: Some(self.rect),
                ..Default::default()
            },
            |ctx| {
                ctx.layer_painter(egui::LayerId::background()).image(
                    tex.id(),
                    self.rect,
                    egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
                    egui::Color32::WHITE,
                );
            },
        );
        assert!(out.textures_delta.set.iter().any(|(id, _)| *id == tex.id()));
        for (id, delta) in out.textures_delta.set {
            self.renderer.upload(id, &delta).unwrap();
        }
        let jobs = self.ctx.tessellate(out.shapes, out.pixels_per_point);
        assert!(!jobs.is_empty());
        assert!(
            self.renderer
                .draw(&mut self.surface, out.pixels_per_point, jobs, true)
                .unwrap()
        );
        for id in out.textures_delta.free {
            self.renderer.free(id);
        }
    }

    pub(super) fn measure(
        &mut self,
        duration: u32,
        mut publish: impl FnMut(f32, &Context, &mut Option<TextureHandle>),
    ) -> (u32, u128, u64) {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let frames = (duration * 60).div_ceil(1000);
        assert!(frames > 0);
        let mut texture = None;
        let clock = std::time::Instant::now();
        for i in 0..frames {
            let t = (i * 1000) as f32 / (duration * 60) as f32;
            publish(t, &self.ctx, &mut texture);
            self.draw(texture.as_ref().unwrap());
        }
        // Synchronise once per effect, never charge hashing to the renderer.
        let final_frame = self.surface.read().unwrap();
        let ns = clock.elapsed().as_nanos();
        assert_eq!(final_frame.size, texture.unwrap().size());
        let mut hash = DefaultHasher::new();
        final_frame.pixels.hash(&mut hash);
        (frames, ns, hash.finish())
    }
}
