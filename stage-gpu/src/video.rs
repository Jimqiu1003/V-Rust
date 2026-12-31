//! Media Foundation produces DXGI-backed samples on the compositor device.
//! A GPU-only copy releases the decoder's array slice immediately. The pool
//! never recycles a texture still referenced by a frozen frame or transition.
use super::*;
use std::{
    os::windows::ffi::OsStrExt,
    path::Path,
    sync::mpsc::{Receiver, SyncSender, sync_channel},
};
use windows::{
    Win32::{
        Media::MediaFoundation::*,
        System::{
            Com::{
                COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize,
                StructuredStorage::PROPVARIANT,
            },
            LibraryLoader::{LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
        },
    },
    core::{GUID, PCWSTR, w},
};

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
struct Runtime(std::marker::PhantomData<std::rc::Rc<()>>);
impl Runtime {
    fn start() -> Result<Self> {
        static AVAILABLE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        // SAFETY: load only system DLLs, once per process. With delay loading a
        // Windows N installation without Media Pack can still use FFmpeg.
        if !*AVAILABLE.get_or_init(|| unsafe {
            [w!("mfplat.dll"), w!("mfreadwrite.dll")]
                .into_iter()
                .all(|name| LoadLibraryExW(name, None, LOAD_LIBRARY_SEARCH_SYSTEM32).is_ok())
        }) {
            return Err(invalid("Media Foundation unavailable"));
        }
        // SAFETY: this !Send guard is the last Reader field dropped.
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            if let Err(e) = MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET) {
                CoUninitialize();
                return Err(e);
            }
        }
        Ok(Self(Default::default()))
    }
}
impl Drop for Runtime {
    fn drop(&mut self) {
        // SAFETY: balance this worker's successful MF and COM initializations.
        unsafe {
            let _ = MFShutdown();
            CoUninitialize();
        }
    }
}

pub(super) struct Planes {
    texture: ID3D11Texture2D,
    pub(super) y: ID3D11ShaderResourceView,
    pub(super) uv: ID3D11ShaderResourceView,
}
struct Lease {
    data: Option<Planes>,
    pool: SyncSender<Planes>,
    device: ID3D11Device,
}
impl Drop for Lease {
    fn drop(&mut self) {
        if let Some(data) = self.data.take() {
            let _ = self.pool.try_send(data);
        }
    }
}
#[derive(Clone)]
pub struct VideoFrame {
    lease: Arc<Lease>,
    pub timestamp: i64,
    pub(super) hd: bool,
}
impl VideoFrame {
    pub(super) fn planes(&self) -> &Planes {
        self.lease.data.as_ref().unwrap()
    }
    pub(super) fn device(&self) -> &ID3D11Device {
        &self.lease.device
    }
}

/// Share the exact same Y/UV views and shader between MF surfaces and a
/// CPU-decoded, tightly packed NV12 upload. A live lease is never reused.
pub struct Nv12 {
    gpu: Device,
    size: [u32; 2],
    hd: bool,
    pool: SyncSender<Planes>,
    free: Receiver<Planes>,
}

impl Nv12 {
    pub fn new(gpu: &Device, size: [u32; 2], hd: bool) -> Result<Self> {
        if size
            .iter()
            .any(|v| *v == 0 || *v > 8192 || !v.is_multiple_of(2))
        {
            return Err(invalid("invalid NV12 dimensions"));
        }
        let (pool, free) = sync_channel(5);
        Ok(Self {
            gpu: gpu.clone(),
            size,
            hd,
            pool,
            free,
        })
    }
    fn acquire(&self) -> Result<Planes> {
        if let Ok(data) = self.free.try_recv() {
            return Ok(data);
        }
        let texture = self
            .gpu
            .texture(self.size, DXGI_FORMAT_NV12, D3D11_BIND_SHADER_RESOURCE)?;
        Ok(Planes {
            y: self.gpu.view(&texture, DXGI_FORMAT_R8_UNORM)?,
            uv: self.gpu.view(&texture, DXGI_FORMAT_R8G8_UNORM)?,
            texture,
        })
    }
    fn lease(&self, data: Planes, timestamp: i64) -> VideoFrame {
        VideoFrame {
            lease: Arc::new(Lease {
                data: Some(data),
                pool: self.pool.clone(),
                device: self.gpu.dev.clone(),
            }),
            timestamp,
            hd: self.hd,
        }
    }

    /// Tightly packed Y rows followed by the interleaved UV rows, both
    /// with the same byte pitch. Decoding itself does not require DXVA.
    pub fn upload(&mut self, bytes: &[u8], timestamp: i64) -> Result<VideoFrame> {
        let [w, h] = self.size;
        if bytes.len() != (w * h * 3 / 2) as usize {
            return Err(invalid("invalid NV12 length"));
        }
        let data = self.acquire()?;
        // SAFETY: a full, even-sized NV12 subresource with the verified byte
        // count and pitch above. UpdateSubresource consumes the bytes before
        // returning. The shared immediate context is multithread protected.
        unsafe {
            self.gpu
                .ctx
                .UpdateSubresource(&data.texture, 0, None, bytes.as_ptr().cast(), w, 0);
        }
        Ok(self.lease(data, timestamp))
    }
}

pub struct Reader {
    reader: IMFSourceReader,
    nv12: Nv12,
    _runtime: Runtime,
}

impl Reader {
    pub fn open(gpu: &Device, path: &Path, size: [u32; 2], default_bt709: bool) -> Result<Self> {
        let [w, h] = size;
        if !path.is_absolute()
            || w == 0
            || h == 0
            || w % 2 != 0
            || h % 2 != 0
            || w > 8192
            || h > 8192
        {
            return Err(invalid("unsupported video size or path"));
        }
        let runtime = Runtime::start()?;
        let name: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        // SAFETY: run on the owning MTA thread. Only open file byte streams;
        // COM objects returned here remain referenced while the reader uses them.
        unsafe {
            let mut token = 0;
            let mut manager = None;
            MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
            let manager = required(manager)?;
            manager.ResetDevice(&gpu.dev, token)?;
            let mut attrs = None;
            MFCreateAttributes(&mut attrs, 3)?;
            let attrs = required(attrs)?;
            attrs.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, &manager)?;
            attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
            attrs.SetUINT32(&MF_SOURCE_READER_DISABLE_DXVA, 0)?;
            let file = MFCreateFile(
                MF_ACCESSMODE_READ,
                MF_OPENMODE_FAIL_IF_NOT_EXIST,
                MF_FILEFLAGS_NONE,
                PCWSTR(name.as_ptr()),
            )?;
            let reader = MFCreateSourceReaderFromByteStream(&file, &attrs)?;
            reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
            reader.SetStreamSelection(VIDEO, true)?;
            let src = reader.GetNativeMediaType(VIDEO, 0)?;
            let codec = src.GetGUID(&MF_MT_SUBTYPE)?;
            if ![MFVideoFormat_H264, MFVideoFormat_HEVC].contains(&codec)
                || src.GetUINT32(&MF_MT_VIDEO_ROTATION).unwrap_or_default() != 0
                || src.GetUINT64(&MF_MT_FRAME_SIZE)? != (u64::from(w) << 32) | u64::from(h)
            {
                return Err(invalid("use FFmpeg for this stream"));
            }
            let ty = MFCreateMediaType()?;
            ty.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            ty.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
            reader.SetCurrentMediaType(VIDEO, None, &ty)?;
            let out = reader.GetCurrentMediaType(VIDEO)?;
            let attr = |key: &GUID| {
                src.GetUINT32(key)
                    .or_else(|_| out.GetUINT32(key))
                    .unwrap_or_default()
            };
            if !matches!(attr(&MF_MT_INTERLACE_MODE), 0 | 2 | 7)
                || !matches!(attr(&MF_MT_VIDEO_NOMINAL_RANGE), 0 | 2)
                || out.GetGUID(&MF_MT_SUBTYPE)? != MFVideoFormat_NV12
            {
                return Err(invalid(&format!(
                    "unsupported video format interlace={} range={} format={:?}",
                    attr(&MF_MT_INTERLACE_MODE),
                    attr(&MF_MT_VIDEO_NOMINAL_RANGE),
                    out.GetGUID(&MF_MT_SUBTYPE)?
                )));
            }
            let hd = match attr(&MF_MT_YUV_MATRIX) {
                0 => default_bt709,
                1 => true,
                2 => false,
                _ => return Err(invalid("unsupported YUV matrix")),
            };
            Ok(Self {
                reader,
                nv12: Nv12::new(gpu, size, hd)?,
                _runtime: runtime,
            })
        }
    }

    pub fn seek(&self, ticks: i64) -> Result<()> {
        // SAFETY: GUID_NULL and VT_I8 denote 100 ns presentation units.
        unsafe {
            self.reader
                .SetCurrentPosition(&GUID::zeroed(), &PROPVARIANT::from(ticks.max(0)))
        }
    }

    pub fn read(&mut self) -> Result<Option<VideoFrame>> {
        // SAFETY: synchronous ReadSample, owning thread only. The COM sample
        // remains alive until CopySubresourceRegion has been issued.
        unsafe {
            for _ in 0..64 {
                let mut flags = 0;
                let mut pts = 0;
                let mut sample = None;
                self.reader.ReadSample(
                    VIDEO,
                    0,
                    None,
                    Some(&mut flags),
                    Some(&mut pts),
                    Some(&mut sample),
                )?;
                if flags
                    & (MF_SOURCE_READERF_ERROR.0 | MF_SOURCE_READERF_NATIVEMEDIATYPECHANGED.0)
                        as u32
                    != 0
                {
                    return Err(invalid("source format changed"));
                }
                if flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32 != 0 {
                    // The first sample can renegotiate a macroblock-aligned
                    // surface, e.g. 1920x1088 for 1080 visible lines.
                    let ty = self.reader.GetCurrentMediaType(VIDEO)?;
                    let size = ty.GetUINT64(&MF_MT_FRAME_SIZE)?;
                    let [w, h] = self.nv12.size;
                    if ty.GetGUID(&MF_MT_SUBTYPE)? != MFVideoFormat_NV12
                        || !(w..=w.next_multiple_of(64)).contains(&((size >> 32) as u32))
                        || !(h..=h.next_multiple_of(64)).contains(&(size as u32))
                        || !matches!(
                            ty.GetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE).unwrap_or_default(),
                            0 | 2
                        )
                    {
                        return Err(invalid("decoder format changed"));
                    }
                    self.nv12.hd = match ty.GetUINT32(&MF_MT_YUV_MATRIX).unwrap_or_default() {
                        0 => self.nv12.hd,
                        1 => true,
                        2 => false,
                        _ => return Err(invalid("YUV matrix changed")),
                    };
                }
                if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                    return Ok(None);
                }
                let Some(sample) = sample else { continue };
                // Some H.264 MFTs describe even progressive tracks as Mixed.
                if sample
                    .GetUINT32(&MFSampleExtension_Interlaced)
                    .unwrap_or_default()
                    != 0
                {
                    return Err(invalid("interlaced sample"));
                }
                let buffer: IMFDXGIBuffer = sample.GetBufferByIndex(0)?.cast()?;
                let mut ptr = std::ptr::null_mut();
                buffer.GetResource(&ID3D11Texture2D::IID, &mut ptr)?;
                if ptr.is_null() {
                    return Err(invalid("empty DXGI surface"));
                }
                let tex = ID3D11Texture2D::from_raw(ptr);
                let sub = buffer.GetSubresourceIndex()?;
                let mut desc = D3D11_TEXTURE2D_DESC::default();
                tex.GetDesc(&mut desc);
                let [w, h] = self.nv12.size;
                if desc.Format != DXGI_FORMAT_NV12
                    || desc.Width < w
                    || desc.Height < h
                    || desc.MipLevels != 1
                    || sub >= desc.ArraySize
                    || tex.GetDevice()? != self.nv12.gpu.dev
                {
                    return Err(invalid("unsupported decoder surface"));
                }
                let data = self.nv12.acquire()?;
                let area = D3D11_BOX {
                    right: w,
                    bottom: h,
                    back: 1,
                    ..Default::default()
                };
                self.nv12.gpu.ctx.CopySubresourceRegion(
                    &data.texture,
                    0,
                    0,
                    0,
                    0,
                    &tex,
                    sub,
                    Some(&area),
                );
                return Ok(Some(self.nv12.lease(data, pts)));
            }
        }
        Err(invalid("empty video samples"))
    }
}
