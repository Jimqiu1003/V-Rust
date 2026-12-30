//! Move recording readback off the console thread. A retained staging texture
//! belongs to one picture until the last consumer releases it. Map is only
//! attempted by the writer; the render loop never waits on a fence or a pipe.
use super::*;
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

pub struct Readback {
    gpu: Device,
    tex: ID3D11Texture2D,
    size: [usize; 2],
    // D3D permits one Map per subresource. Also prevents reentrancy if a
    // second consumer asks for a held picture while the first is writing.
    mapped: Mutex<()>,
}

impl Surface {
    /// Snapshot before Present. A staging allocation is reusable only with
    /// exclusive ownership, on this device and at the same resolution.
    pub fn enqueue_readback(&self, spare: Option<Readback>) -> Result<Readback> {
        let size = self.size.map(|v| v as usize);
        let source = self.buffer.as_ref().ok_or_else(|| invalid("no frame"))?;
        let frame = match spare {
            Some(old) if old.size == size && old.gpu.dev == self.gpu.dev => old,
            _ => Readback {
                gpu: self.gpu.clone(),
                tex: self.gpu.texture(self.size, FORMAT, D3D11_BIND_FLAG(0))?,
                size,
                mapped: Mutex::new(()),
            },
        };
        // SAFETY: both resources belong to this device and have equal format
        // and dimensions. No consumer can still hold the recycled texture.
        unsafe { self.gpu.ctx.CopyResource(&frame.tex, source) };
        Ok(frame)
    }
}

struct Mapped<'a>(&'a Readback);
impl Drop for Mapped<'_> {
    fn drop(&mut self) {
        // SAFETY: constructed only after a successful Map under the guard.
        unsafe { self.0.gpu.ctx.Unmap(&self.0.tex, 0) };
    }
}

impl Readback {
    pub fn size(&self) -> [usize; 2] {
        self.size
    }

    /// Use native bytes directly for tightly packed rows. For an aligned
    /// stride, remove only driver padding in the writer's reusable buffer.
    pub fn with_rgba<T>(
        &self,
        scratch: &mut Vec<u8>,
        consume: impl FnOnce(&[u8]) -> T,
    ) -> Result<T> {
        let _lock = self
            .mapped
            .try_lock()
            .map_err(|_| invalid("capture already mapped"))?;
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        let ctx = &self.gpu.ctx;
        let started = Instant::now();
        let mut flushed = false;
        loop {
            // SAFETY: this is a CPU-readable staging texture. Multithread
            // protection is enabled on the immediate context at creation.
            let ready = unsafe {
                ctx.Map(
                    &self.tex,
                    0,
                    D3D11_MAP_READ,
                    D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32,
                    Some(&mut mapped),
                )
            };
            match ready {
                Ok(()) => break,
                Err(e)
                    if e.code() == DXGI_ERROR_WAS_STILL_DRAWING
                        && started.elapsed() < Duration::from_secs(5) =>
                {
                    if !flushed {
                        // Offscreen sessions may have no swapchain Present.
                        // SAFETY: corresponding device's protected context.
                        unsafe { ctx.Flush() };
                        flushed = true;
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
                Err(e) => return Err(e),
            }
        }
        let _guard = Mapped(self);
        let [w, h] = self.size;
        let row = w * 4;
        let pitch = mapped.RowPitch as usize;
        if pitch < row || mapped.pData.is_null() {
            return Err(invalid("invalid staging pitch"));
        }
        // SAFETY: the viewport bounds are checked when creating the texture.
        // Read exactly w * 4 initialized bytes of each row. The callback
        // cannot retain the slice past Unmap, even on an error or unwind.
        unsafe {
            let ptr = mapped.pData.cast::<u8>();
            if pitch == row {
                return Ok(consume(std::slice::from_raw_parts(ptr, row * h)));
            }
            scratch.resize(row * h, 0);
            for (i, dst) in scratch.chunks_exact_mut(row).enumerate() {
                dst.copy_from_slice(std::slice::from_raw_parts(ptr.add(i * pitch), row));
            }
        }
        Ok(consume(scratch))
    }
}
