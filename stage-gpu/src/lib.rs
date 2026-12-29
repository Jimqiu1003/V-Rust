//! The only Direct3D / Media Foundation boundary. No HWND ownership.
mod bands;
mod blend;
pub use bands::bands;
mod pipeline;
pub use blend::crossfade_reuse;
pub use blend::over;
pub use blend::rotate_slide;
#[cfg(test)]
mod tests;
mod video;
pub use video::{Reader, VideoFrame};
mod transfer;
pub use transfer::{decoder_pipe, expand_rgb};

use egui::{ColorImage, ImageData, TextureId};
use pipeline::{Pipeline, Scene};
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
impl Device {
    fn new(driver: D3D_DRIVER_TYPE) -> Result<Self> {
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
                    None,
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

pub struct Renderer {
    gpu: Device,
    pipeline: Pipeline,
    textures: HashMap<TextureId, Texture>,
    revision: u64,
}
impl Renderer {
    pub fn new() -> Result<Self> {
        Self::with_driver(D3D_DRIVER_TYPE_HARDWARE)
    }
    fn with_driver(driver: D3D_DRIVER_TYPE) -> Result<Self> {
        let gpu = Device::new(driver)?;
        let pipeline = Pipeline::new(&gpu.dev)?;
        Ok(Self {
            gpu,
            pipeline,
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
            let tex = self.gpu.texture(size, FORMAT, D3D11_BIND_SHADER_RESOURCE)?;
            let srv = self.gpu.view(&tex, FORMAT)?;
            self.textures.insert(
                id,
                Texture {
                    image: Image::Rgba(tex, srv, size),
                    revision: 0,
                },
            );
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
        self.textures.insert(
            id,
            Texture {
                image: Image::Video(frame),
                revision: self.revision,
            },
        );
        Ok(())
    }
    pub fn free(&mut self, id: TextureId) {
        self.textures.remove(&id);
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
        if self.gpu.dev != surface.gpu.dev {
            return Err(invalid("surface device mismatch"));
        }
        let scene = Scene::new(ppp, jobs, &self.textures)?;
        if !force && surface.last.as_ref() == Some(&scene) {
            return Ok(false);
        }
        self.pipeline
            .draw(&self.gpu, surface, &scene, &self.textures)?;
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
    swap: Option<IDXGISwapChain1>,
    // The swapchain must be released before its HWND.
    _window: Option<Arc<dyn HasWindowHandle>>,
}
impl Surface {
    pub fn offscreen(gpu: &Device, size: [u32; 2]) -> Result<Self> {
        let mut s = Self {
            gpu: gpu.clone(),
            size: [0, 0],
            target: None,
            buffer: None,
            staging: None,
            last: None,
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
                self.gpu.texture(size, FORMAT, D3D11_BIND_RENDER_TARGET)?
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
