//! Optional conversion of a fully composed program on the rendering device.
//! The render thread dispatches a single pass. A failed setup stays on the
//! RGBA path before the writer sees its first picture. Never change a track's
//! format during a recording.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chroma {
    /// Let the existing CPU scale filter do both resize and color conversion.
    Rgba,
    Bilinear,
    Bicubic,
}

pub struct CapturePlan {
    conversion: Option<Conversion>,
}

struct Conversion {
    size: [u32; 2],
    gpu: Device,
    kernel: ID3D11ComputeShader,
    input: ID3D11ShaderResourceView,
    // Never retain a swapchain buffer across Present or ResizeBuffers.
    source: ID3D11Texture2D,
    window: bool,
    packed: ID3D11Texture2D,
    target: ID3D11UnorderedAccessView,
}

impl CapturePlan {
    pub fn new(surface: &Surface, mode: Chroma) -> Self {
        Self {
            conversion: Conversion::new(surface, mode).ok(),
        }
    }

    pub fn capture(&self, surface: &Surface, spare: Option<Readback>) -> Result<Readback> {
        match &self.conversion {
            Some(kernel) => kernel.capture(surface, spare),
            None => surface.enqueue_readback(spare),
        }
    }
}

impl Conversion {
    fn new(surface: &Surface, mode: Chroma) -> Result<Self> {
        let code: &[u8] = match mode {
            Chroma::Rgba => return Err(invalid("capture needs RGBA")),
            Chroma::Bilinear => include_bytes!(concat!(env!("OUT_DIR"), "/bilinear.cso")),
            Chroma::Bicubic => include_bytes!(concat!(env!("OUT_DIR"), "/bicubic.cso")),
        };
        let [w, h] = surface.size;
        if !w.is_multiple_of(4) || !h.is_multiple_of(2) || w > 8192 || h > 4320 {
            return Err(invalid("unsupported NV12 capture dimensions"));
        }
        let gpu = &surface.gpu;
        let window = surface.swap.is_some();
        let source = if window {
            gpu.texture(surface.size, FORMAT, D3D11_BIND_SHADER_RESOURCE)?
        } else {
            surface.buffer.clone().ok_or_else(|| invalid("no frame"))?
        };
        let input = gpu.view(&source, FORMAT)?;
        let packed = gpu.texture(
            [w / 4, h + h / 2],
            DXGI_FORMAT_R32_UINT,
            D3D11_BIND_UNORDERED_ACCESS,
        )?;
        let mut kernel = None;
        let mut target = None;
        // SAFETY: D3D copies the shader bytecode and derives the typed view
        // from the device-local single-mip R32_UINT texture.
        unsafe {
            gpu.dev.CreateComputeShader(code, None, Some(&mut kernel))?;
            gpu.dev
                .CreateUnorderedAccessView(&packed, None, Some(&mut target))?;
        }
        Ok(Self {
            size: surface.size,
            gpu: gpu.clone(),
            kernel: required(kernel)?,
            target: required(target)?,
            input,
            source,
            window,
            packed,
        })
    }

    fn capture(&self, surface: &Surface, spare: Option<Readback>) -> Result<Readback> {
        let [w, h] = self.size;
        if surface.size != self.size
            || surface.gpu.dev != self.gpu.dev
            || surface.swap.is_some() != self.window
        {
            return Err(invalid("changed recording surface"));
        }
        let source = surface.buffer.as_ref().ok_or_else(|| invalid("no frame"))?;
        let ctx = &self.gpu.ctx;
        // SAFETY: surface is composited and unbound before capture. Use this
        // device's protected context and restore all CS bindings immediately.
        // Each dispatch covers a 32x16 tile with explicit edge checks.
        unsafe {
            if self.window {
                ctx.CopyResource(&self.source, source);
            } else if &self.source != source {
                return Err(invalid("replaced offscreen recording surface"));
            }
            ctx.CSSetShader(&self.kernel, None);
            ctx.CSSetShaderResources(0, Some(&[Some(self.input.clone())]));
            ctx.CSSetUnorderedAccessViews(0, 1, Some(&Some(self.target.clone())), None);
            ctx.Dispatch(w.div_ceil(32), h.div_ceil(16), 1);
            ctx.CSSetUnorderedAccessViews(0, 1, Some(&None), None);
            ctx.CSSetShaderResources(0, Some(&[None]));
            ctx.CSSetShader(None, None);
        }
        Readback::snapshot(
            &self.gpu,
            &self.packed,
            self.size,
            ReadbackFormat::Nv12,
            spare,
        )
    }
}

#[cfg(test)]
mod tests;
