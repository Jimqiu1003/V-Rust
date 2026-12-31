//! The only Direct3D / Media Foundation boundary. No HWND ownership.
mod bands;
mod blend;
pub use bands::{bands, core_budget};
mod capture;
pub use capture::{CapturePlan, Chroma};
mod pipeline;
mod playback;
pub use playback::PlaybackTask;
mod readback;
pub use blend::crossfade_reuse;
pub use blend::over;
pub use blend::rotate_slide;
pub use readback::{Readback, ReadbackFormat};
#[cfg(test)]
mod tests;
mod video;
pub use video::{Nv12, Reader, VideoFrame};
mod transfer;
pub use transfer::{decoder_pipe, expand_rgb};

use egui::{ColorImage, ImageData, TextureId};
use pipeline::{Change, Geometry, Pipeline, Scene};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{collections::HashMap, sync::Arc};
use windows::{
    Win32::{
        Foundation::{E_FAIL, HMODULE, HWND, RECT},
        Graphics::{
            Direct3D::*,
            Direct3D11::*,
            Dxgi::{Common::*, *},
        },
    },
    core::{Error, Interface, Result},
};

fn invalid(message: &str) -> Error {
    Error::new(E_FAIL, message)
}
fn required<T>(p: Option<T>) -> Result<T> {
    p.ok_or_else(|| invalid("missing D3D resource"))
}
const FORMAT: DXGI_FORMAT = DXGI_FORMAT_R8G8B8A8_UNORM;

#[derive(Clone)]
pub struct Device {
    dev: ID3D11Device,
    ctx: ID3D11DeviceContext,
}

/// Per-process DXGI accounting on the actual rendering adapter, in bytes.
/// A local segment on an integrated adapter can be backed by system memory.
#[derive(Clone, Copy, Debug, Default)]
pub struct VideoMemory {
    pub local: u64,
    pub nonlocal: u64,
    pub budget: u64,
}
fn prefer_high_performance(setting: Option<&str>, plugged_in: bool) -> bool {
    match setting {
        Some("high") => true,
        Some("system") => false,
        _ => plugged_in,
    }
}

fn preferred_adapter() -> Result<IDXGIAdapter> {
    use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    let mut power = SYSTEM_POWER_STATUS::default();
    // SAFETY: the power status is an owned, initialized output. Query the
    // DXGI 1.6 interface at runtime so older Windows builds can fall back.
    unsafe {
        let plugged_in = GetSystemPowerStatus(&mut power).is_ok()
            && power.ACLineStatus == 1
            && power.SystemStatusFlag == 0;
        if !prefer_high_performance(std::env::var("VRUST_GPU").ok().as_deref(), plugged_in) {
            return Err(invalid("system GPU preference"));
        }
        let factory: IDXGIFactory6 = CreateDXGIFactory1()?;
        let adapter: IDXGIAdapter1 =
            factory.EnumAdapterByGpuPreference(0, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE)?;
        if adapter.GetDesc1()?.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
            return Err(invalid("software adapter"));
        }
        adapter.cast()
    }
}

impl Device {
    fn new(driver: D3D_DRIVER_TYPE, adapter: Option<&IDXGIAdapter>) -> Result<Self> {
        let mut dev = None;
        let mut ctx = None;
        // SAFETY: device and context are paired COM outputs. Enable D3D's critical
        // section before sharing the immediate context with Media Foundation.
        unsafe {
            let mut outcome = Err(Error::new(E_FAIL, "no D3D11 device"));
            // Media Foundation requires VIDEO_SUPPORT; WARP and some remote
            // adapters do not provide it, so keep a plain rendering fallback.
            for flags in [
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            ] {
                dev = None;
                ctx = None;
                outcome = D3D11CreateDevice(
                    adapter,
                    driver,
                    HMODULE::default(),
                    flags,
                    Some(&[D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0]),
                    D3D11_SDK_VERSION,
                    Some(&mut dev),
                    None,
                    Some(&mut ctx),
                );
                if outcome.is_ok() {
                    break;
                }
            }
            outcome?;
            let ctx = required(ctx)?;
            let lock: ID3D11Multithread = ctx.cast()?;
            let _ = lock.SetMultithreadProtected(true);
            Ok(Self {
                dev: required(dev)?,
                ctx,
            })
        }
    }
    fn texture(
        &self,
        [w, h]: [u32; 2],
        format: DXGI_FORMAT,
        bind: D3D11_BIND_FLAG,
    ) -> Result<ID3D11Texture2D> {
        if w == 0 || h == 0 || w > 16384 || h > 16384 {
            return Err(invalid("invalid texture extent"));
        }
        let staging = bind.0 == 0;
        let desc = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: if staging {
                D3D11_USAGE_STAGING
            } else {
                D3D11_USAGE_DEFAULT
            },
            BindFlags: bind.0 as u32,
            CPUAccessFlags: if staging {
                D3D11_CPU_ACCESS_READ.0 as u32
            } else {
                0
            },
            ..Default::default()
        };
        let mut t = None;
        // SAFETY: D3D allocates the backing store from a complete descriptor.
        unsafe { self.dev.CreateTexture2D(&desc, None, Some(&mut t))? }
        required(t)
    }
    fn view(&self, tex: &ID3D11Texture2D, format: DXGI_FORMAT) -> Result<ID3D11ShaderResourceView> {
        let desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
            Format: format,
            ViewDimension: D3D_SRV_DIMENSION_TEXTURE2D,
            Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
                Texture2D: D3D11_TEX2D_SRV {
                    MostDetailedMip: 0,
                    MipLevels: 1,
                },
            },
        };
        let mut srv = None;
        // SAFETY: union field agrees with ViewDimension. NV12 uses R8 and RG8.
        unsafe {
            self.dev
                .CreateShaderResourceView(tex, Some(&desc), Some(&mut srv))?
        }
        required(srv)
    }
    /// Optional on WARP and older drivers. Never reserve or evict memory.
    pub fn video_memory(&self) -> Option<VideoMemory> {
        let dxgi = self.dev.cast::<IDXGIDevice>().ok()?;
        // SAFETY: query node zero of our own D3D11 device. Both temporary
        // structures live through their respective synchronous calls.
        unsafe {
            let adapter = dxgi.GetAdapter().ok()?.cast::<IDXGIAdapter3>().ok()?;
            let mut local = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
            let mut shared = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
            adapter
                .QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut local)
                .ok()?;
            adapter
                .QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL, &mut shared)
                .ok()?;
            Some(VideoMemory {
                local: local.CurrentUsage,
                nonlocal: shared.CurrentUsage,
                budget: local.Budget,
            })
        }
    }

    pub fn name(&self) -> Result<String> {
        // SAFETY: adapter description is returned by value.
        let name = unsafe {
            self.dev
                .cast::<IDXGIDevice>()?
                .GetAdapter()?
                .GetDesc()?
                .Description
        };
        Ok(String::from_utf16_lossy(
            &name[..name.iter().position(|c| *c == 0).unwrap_or(name.len())],
        ))
    }
}

struct Texture {
    image: Image,
    revision: u64,
}
enum Image {
    Rgba(ID3D11Texture2D, ID3D11ShaderResourceView, [u32; 2]),
    Video(VideoFrame),
}

/// A freed texture is no longer reachable by any active egui handle.
/// Holding one app-owned allocation briefly avoids driver allocation churn
/// when a still or slide is replaced by a different ID at the same size.
struct Spare {
    image: Image,
    parked: std::time::Instant,
}

const RETIRED_LIMIT: u64 = 32 * 1024 * 1024;

pub struct Renderer {
    gpu: Device,
    pipeline: Pipeline,
    spare: Scene,
    spare_rgba: Option<Spare>,
    retired_bytes: u64,
    textures: HashMap<TextureId, Texture>,
    revision: u64,
}
impl Renderer {
    pub fn new() -> Result<Self> {
        // Try a complete renderer, not just the adapter. A failed shader or
        // feature-level check must leave the original hardware path available.
        if let Ok(adapter) = preferred_adapter()
            && let Ok(renderer) =
                Device::new(D3D_DRIVER_TYPE_UNKNOWN, Some(&adapter)).and_then(Self::with_device)
        {
            return Ok(renderer);
        }
        Self::with_driver(D3D_DRIVER_TYPE_HARDWARE)
    }
    fn with_driver(driver: D3D_DRIVER_TYPE) -> Result<Self> {
        Self::with_device(Device::new(driver, None)?)
    }
    fn with_device(gpu: Device) -> Result<Self> {
        let pipeline = Pipeline::new(&gpu.dev)?;
        Ok(Self {
            gpu,
            pipeline,
            spare: Scene::default(),
            spare_rgba: None,
            retired_bytes: 0,
            textures: HashMap::new(),
            revision: 0,
        })
    }
    pub fn device(&self) -> Device {
        self.gpu.clone()
    }
    pub fn upload(&mut self, id: TextureId, delta: &egui::epaint::ImageDelta) -> Result<()> {
        let [w, h] = delta.image.size();
        if w == 0 || h == 0 || w > 16384 || h > 16384 {
            return Err(invalid("invalid upload"));
        }
        let size = [w as u32, h as u32];
        let font;
        let pixels = match &delta.image {
            ImageData::Color(c) => c.pixels.as_slice(),
            ImageData::Font(f) => {
                font = f.srgba_pixels(None).collect::<Vec<_>>();
                font.as_slice()
            }
        };
        if pixels.len() != w * h {
            return Err(invalid("invalid pixel count"));
        }
        let [x, y] = delta.pos.unwrap_or_default();
        if x > 16384 || y > 16384 {
            return Err(invalid("invalid upload position"));
        }
        let x = x as u32;
        let y = y as u32;
        if delta.pos.is_none()
            && !matches!(self.textures.get(&id).map(|t| &t.image),Some(Image::Rgba(_,_,s)) if *s==size)
        {
            // Only a complete, validated upload can reuse an allocation.
            // D3D11 orders UpdateSubresource after earlier draws and copies.
            let image = if let Some(spare) = self
                .spare_rgba
                .take_if(|s| matches!(s.image,Image::Rgba(_,_,old) if old==size))
            {
                spare.image
            } else {
                let tex = self.gpu.texture(size, FORMAT, D3D11_BIND_SHADER_RESOURCE)?;
                let srv = self.gpu.view(&tex, FORMAT)?;
                Image::Rgba(tex, srv, size)
            };
            self.replace(id, Texture { image, revision: 0 });
        }
        let t = self
            .textures
            .get_mut(&id)
            .ok_or_else(|| invalid("missing upload target"))?;
        let Image::Rgba(tex, _, [width, height]) = &t.image else {
            return Err(invalid("invalid upload target"));
        };
        let area = D3D11_BOX {
            left: x,
            top: y,
            front: 0,
            right: x + size[0],
            bottom: y + size[1],
            back: 1,
        };
        if area.right > *width || area.bottom > *height {
            return Err(invalid("upload out of bounds"));
        }
        // SAFETY: w*h RGBA pixels verified above, full region is inside the texture.
        unsafe {
            self.gpu.ctx.UpdateSubresource(
                tex,
                0,
                Some(&area),
                pixels.as_ptr().cast(),
                size[0] * 4,
                0,
            )
        }
        self.revision += 1;
        t.revision = self.revision;
        Ok(())
    }
    pub fn bind_video(&mut self, id: TextureId, frame: VideoFrame) -> Result<()> {
        if frame.device() != &self.gpu.dev {
            return Err(invalid("video device mismatch"));
        }
        self.revision += 1;
        self.replace(
            id,
            Texture {
                image: Image::Video(frame),
                revision: self.revision,
            },
        );
        Ok(())
    }
    /// Draw calls in the most recent submitted view (unchanged views reuse it).
    pub fn batch_count(&self) -> usize {
        self.pipeline.batch_count()
    }
    fn replace(&mut self, id: TextureId, texture: Texture) {
        if let Some(old) = self.textures.insert(id, texture) {
            self.retire(old.image);
        }
    }

    fn retire(&mut self, image: Image) {
        let Image::Rgba(_, _, [w, h]) = image else {
            return;
        };
        drop(image);
        // The immediate context can defer resource destruction, especially
        // offscreen without Present. Batch submissions by actual texture bytes,
        // never flush for every video frame, and never wait for GPU completion.
        self.retired_bytes += u64::from(w) * u64::from(h) * 4;
        if self.retired_bytes >= RETIRED_LIMIT {
            // SAFETY: this renderer owns the multithread-protected context.
            // All draw/upload operations have ended and no buffer is mapped here.
            unsafe { self.gpu.ctx.Flush() };
            self.retired_bytes = 0;
        }
    }
    pub fn free(&mut self, id: TextureId) {
        let Some(Texture { image, .. }) = self.textures.remove(&id) else {
            return;
        };
        if matches!(image,Image::Rgba(_,_,[w,h]) if (256*256..=2_100_000).contains(&(w*h))) {
            if let Some(old) = self.spare_rgba.replace(Spare {
                image,
                parked: std::time::Instant::now(),
            }) {
                self.retire(old.image);
            }
        } else {
            self.retire(image);
        }
    }
    /// Equality includes every vertex, clip, texture id and content revision.
    /// The retained front buffer is valid until the scene or surface changes.
    pub fn draw(
        &mut self,
        surface: &mut Surface,
        ppp: f32,
        jobs: Vec<egui::ClippedPrimitive>,
        force: bool,
    ) -> Result<bool> {
        if let Some(old) = self
            .spare_rgba
            .take_if(|s| s.parked.elapsed().as_secs() >= 2)
        {
            self.retire(old.image);
        }
        if self.gpu.dev != surface.gpu.dev {
            return Err(invalid("surface device mismatch"));
        }
        let scene = std::mem::take(&mut self.spare).prepare(ppp, jobs, &self.textures)?;
        let change = scene.change_from(surface.last.as_ref());
        if !force && change == Change::Unchanged {
            self.spare = scene.recycle();
            return Ok(false);
        }
        // A failed buffer update must not validate a stale geometry cache.
        self.spare = surface.last.take().unwrap_or_default().recycle();
        self.pipeline
            .draw(&self.gpu, surface, change, &scene, &self.textures)?;
        surface.last = Some(scene);
        Ok(true)
    }
}

pub struct Surface {
    gpu: Device,
    size: [u32; 2],
    target: Option<ID3D11RenderTargetView>,
    buffer: Option<ID3D11Texture2D>,
    staging: Option<ID3D11Texture2D>,
    last: Option<Scene>,
    geometry: Geometry,
    swap: Option<IDXGISwapChain1>,
    // The swapchain must be released before its HWND.
    _window: Option<Arc<dyn HasWindowHandle>>,
}
impl Surface {
    /// Last submitted draw, excluding unchanged scenes which were skipped.
    pub fn reused_geometry(&self) -> bool {
        self.geometry.reused
    }
    pub fn offscreen(gpu: &Device, size: [u32; 2]) -> Result<Self> {
        let mut s = Self {
            gpu: gpu.clone(),
            size: [0, 0],
            target: None,
            buffer: None,
            staging: None,
            last: None,
            geometry: Geometry::new(),
            swap: None,
            _window: None,
        };
        s.resize(size)?;
        Ok(s)
    }
    pub fn window(gpu: &Device, window: Arc<dyn HasWindowHandle>, size: [u32; 2]) -> Result<Self> {
        let RawWindowHandle::Win32(handle) = window
            .window_handle()
            .map_err(|_| invalid("no window"))?
            .as_raw()
        else {
            return Err(invalid("not Win32"));
        };
        let hwnd = HWND(handle.hwnd.get() as _);
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: size[0],
            Height: size[1],
            Format: FORMAT,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
            AlphaMode: DXGI_ALPHA_MODE_IGNORE,
            ..Default::default()
        };
        // SAFETY: the window handle stays alive in _window. Never request exclusive
        // fullscreen or allow DXGI to bypass the separate stage-window guard.
        let swap = unsafe {
            let factory: IDXGIFactory2 =
                gpu.dev.cast::<IDXGIDevice>()?.GetAdapter()?.GetParent()?;
            let chain = factory.CreateSwapChainForHwnd(&gpu.dev, hwnd, &desc, None, None)?;
            factory
                .MakeWindowAssociation(hwnd, DXGI_MWA_NO_ALT_ENTER | DXGI_MWA_NO_WINDOW_CHANGES)?;
            chain
        };
        let mut s = Self {
            gpu: gpu.clone(),
            size: [0, 0],
            target: None,
            buffer: None,
            staging: None,
            last: None,
            geometry: Geometry::new(),
            swap: Some(swap),
            _window: Some(window),
        };
        s.resize(size)?;
        Ok(s)
    }
    pub fn resize(&mut self, size: [u32; 2]) -> Result<()> {
        if size == self.size && self.target.is_some() {
            return Ok(());
        }
        if size.contains(&0) || size.iter().any(|&n| n > 16384) {
            return Err(invalid("invalid viewport"));
        }
        self.target = None;
        self.buffer = None;
        self.staging = None;
        self.last = None;
        // SAFETY: no outstanding RTV or context bindings when resizing.
        unsafe {
            let buffer = if let Some(swap) = &self.swap {
                if self.size != [0, 0] {
                    swap.ResizeBuffers(
                        0,
                        size[0],
                        size[1],
                        DXGI_FORMAT_UNKNOWN,
                        DXGI_SWAP_CHAIN_FLAG(0),
                    )?;
                }
                swap.GetBuffer::<ID3D11Texture2D>(0)?
            } else {
                self.gpu.texture(
                    size,
                    FORMAT,
                    D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE,
                )?
            };
            self.gpu
                .dev
                .CreateRenderTargetView(&buffer, None, Some(&mut self.target))?;
            self.buffer = Some(buffer);
        }
        self.size = size;
        Ok(())
    }
    pub fn present(&mut self) -> Result<()> {
        if let Some(swap) = &self.swap {
            // SAFETY: invoked on the UI thread after all render targets were unbound.
            let hr = unsafe { swap.Present(0, DXGI_PRESENT(0)) };
            if hr != windows::core::HRESULT(0) {
                self.last = None;
            }
            hr.ok()?;
        }
        Ok(())
    }
    /// Read only on explicit screenshot / encoder demand, always before Present.
    pub fn read(&mut self) -> Result<ColorImage> {
        let mut image = ColorImage::default();
        self.read_into(&mut image)?;
        Ok(image)
    }
    /// Reuse exclusively owned pixels. Never mutate a frame held by the encoder.
    pub fn read_into(&mut self, image: &mut ColorImage) -> Result<()> {
        let [w, h] = self.size;
        let source = self.buffer.as_ref().ok_or_else(|| invalid("no frame"))?;
        if self.staging.is_none() {
            self.staging = Some(self.gpu.texture(self.size, FORMAT, D3D11_BIND_FLAG(0))?)
        }
        let staging = self.staging.as_ref().unwrap();
        let ctx = &self.gpu.ctx;
        let size = [w as usize, h as usize];
        if image.size != size || image.pixels.len() != size[0] * size[1] {
            *image = ColorImage::new(size, egui::Color32::BLACK);
        }
        // SAFETY: same-format, same-size staging resource. RowPitch can include
        // padding and the mapped bytes cannot outlive Unmap.
        unsafe {
            ctx.CopyResource(staging, source);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            ctx.Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            if mapped.RowPitch as usize == size[0] * 4 {
                std::ptr::copy_nonoverlapping(
                    mapped.pData.cast::<u8>(),
                    image.pixels.as_mut_ptr().cast(),
                    image.pixels.len() * 4,
                );
            } else {
                for (y, row) in image.pixels.chunks_exact_mut(size[0]).enumerate() {
                    std::ptr::copy_nonoverlapping(
                        mapped.pData.cast::<u8>().add(y * mapped.RowPitch as usize),
                        row.as_mut_ptr().cast(),
                        size[0] * 4,
                    );
                }
            }
            ctx.Unmap(staging, 0);
        }
        Ok(())
    }
}
