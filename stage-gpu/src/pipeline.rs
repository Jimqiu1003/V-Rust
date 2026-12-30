//! One D3D11 pipeline for the operator UI, every program layer and capture.
use super::*;
use egui::epaint::{Mesh, Vertex};
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::core::{PCSTR, s};

fn shader(entry: PCSTR, profile: PCSTR) -> Result<Vec<u8>> {
    const HLSL: &[u8] = include_bytes!("composite.hlsl");
    let mut code = None;
    let mut errors = None;
    // SAFETY: source and names are static; the blob stays alive through to_vec.
    unsafe {
        let result = D3DCompile(
            HLSL.as_ptr().cast(),
            HLSL.len(),
            None,
            None,
            None,
            entry,
            profile,
            0,
            0,
            &mut code,
            Some(&mut errors),
        );
        let bytes = |b: ID3DBlob| {
            std::slice::from_raw_parts(b.GetBufferPointer().cast::<u8>(), b.GetBufferSize())
                .to_vec()
        };
        if let Err(e) = result {
            if let Some(log) = errors {
                return Err(Error::new(
                    e.code(),
                    String::from_utf8_lossy(&bytes(log)).trim_end_matches('\0'),
                ));
            }
            return Err(e);
        }
        Ok(bytes(required(code)?))
    }
}

struct Stream {
    bind: D3D11_BIND_FLAG,
    capacity: usize,
    buffer: Option<ID3D11Buffer>,
}
impl Stream {
    fn new(bind: D3D11_BIND_FLAG) -> Self {
        Self {
            bind,
            capacity: 0,
            buffer: None,
        }
    }
    fn upload(&mut self, gpu: &Device, bytes: &[u8]) -> Result<()> {
        if bytes.is_empty() || bytes.len() > 128 * 1024 * 1024 {
            return Err(invalid("invalid stream size"));
        }
        // SAFETY: the dynamic buffer is always at least bytes.len() bytes.
        // Discard lets the driver keep the previous draw in flight.
        unsafe {
            if self.capacity < bytes.len() {
                let size = bytes.len().next_power_of_two().max(256);
                let mut buffer = None;
                gpu.dev.CreateBuffer(
                    &D3D11_BUFFER_DESC {
                        ByteWidth: size as u32,
                        Usage: D3D11_USAGE_DYNAMIC,
                        BindFlags: self.bind.0 as u32,
                        CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
                        ..Default::default()
                    },
                    None,
                    Some(&mut buffer),
                )?;
                self.buffer = Some(required(buffer)?);
                self.capacity = size;
            }
            let buf = self.buffer.as_ref().unwrap();
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            gpu.ctx
                .Map(buf, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))?;
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), mapped.pData.cast(), bytes.len());
            gpu.ctx.Unmap(buf, 0);
        }
        Ok(())
    }
}

/// Adjacent egui meshes often use separate label clip rectangles despite
/// every glyph lying inside them. Collapse redundant scissors only after
/// checking the geometry in physical pixels. Preserve blend order exactly.
struct Batch {
    rect: RECT,
    texture: TextureId,
    start: u32,
    count: u32,
    base: i32,
}

fn scissor(clip: egui::Rect, mesh: &Mesh, ppp: f32, [w, h]: [u32; 2]) -> RECT {
    let edge = |x: f32, max: u32| (x * ppp).round().clamp(0., max as f32) as i32;
    let rect = RECT {
        left: edge(clip.min.x, w),
        top: edge(clip.min.y, h),
        right: edge(clip.max.x, w),
        bottom: edge(clip.max.y, h),
    };
    let full = RECT {
        left: 0,
        top: 0,
        right: w as i32,
        bottom: h as i32,
    };
    if rect == full || rect.right <= rect.left || rect.bottom <= rect.top {
        return rect;
    }
    // Leave room for D3D subpixel rounding. Ambiguous, clipped or non-finite
    // bounds always keep their original scissor.
    let inside = mesh.vertices.iter().all(|v| {
        let x = v.pos.x * ppp;
        let y = v.pos.y * ppp;
        x >= rect.left as f32 + 0.25
            && x <= rect.right as f32 - 0.25
            && y >= rect.top as f32 + 0.25
            && y <= rect.bottom as f32 - 0.25
    });
    if inside { full } else { rect }
}

// Vertex/index buffers and clip batches belong to the surface they describe.
// The operator window, audience surface and offscreen recorder can interleave.
// No sampled texture, decoder frame, or swap-chain image is retained here.
pub(super) struct Geometry {
    indices: Stream,
    vertices: Stream,
    view: Stream,
    batches: Vec<Batch>,
    pub(super) reused: bool,
}

impl Geometry {
    pub(super) fn new() -> Self {
        Self {
            indices: Stream::new(D3D11_BIND_INDEX_BUFFER),
            vertices: Stream::new(D3D11_BIND_VERTEX_BUFFER),
            view: Stream::new(D3D11_BIND_CONSTANT_BUFFER),
            batches: Vec::new(),
            reused: false,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Change {
    Unchanged,
    Textures,
    Layout,
}

pub(super) struct Pipeline {
    layout: ID3D11InputLayout,
    vs: ID3D11VertexShader,
    rgba: ID3D11PixelShader,
    bt709: ID3D11PixelShader,
    bt601: ID3D11PixelShader,
    blend: ID3D11BlendState,
    raster: ID3D11RasterizerState,
    sampler: ID3D11SamplerState,
    batch_count: usize,
    vb: Vec<Vertex>,
    ib: Vec<u32>,
}

impl Pipeline {
    pub(super) fn batch_count(&self) -> usize {
        self.batch_count
    }
    pub(super) fn new(dev: &ID3D11Device) -> Result<Self> {
        let code = shader(s!("vertex"), s!("vs_4_0"))?;
        let mut vs = None;
        let mut layout = None;
        let mut blend = None;
        let mut sampler = None;
        let mut raster = None;
        let element = |name, format, offset| D3D11_INPUT_ELEMENT_DESC {
            SemanticName: name,
            Format: format,
            AlignedByteOffset: offset as u32,
            ..Default::default()
        };
        let elements = [
            element(
                s!("POSITION"),
                DXGI_FORMAT_R32G32_FLOAT,
                std::mem::offset_of!(Vertex, pos),
            ),
            element(
                s!("TEXCOORD"),
                DXGI_FORMAT_R32G32_FLOAT,
                std::mem::offset_of!(Vertex, uv),
            ),
            element(
                s!("COLOR"),
                DXGI_FORMAT_R8G8B8A8_UNORM,
                std::mem::offset_of!(Vertex, color),
            ),
        ];
        // SAFETY: D3D copies each complete descriptor and shader during creation.
        unsafe {
            dev.CreateVertexShader(&code, None, Some(&mut vs))?;
            dev.CreateInputLayout(&elements, &code, Some(&mut layout))?;
            let pixel = |entry| {
                let mut ps = None;
                dev.CreatePixelShader(&shader(entry, s!("ps_4_0"))?, None, Some(&mut ps))?;
                required(ps)
            };
            let mut desc = D3D11_BLEND_DESC::default();
            desc.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
                BlendEnable: true.into(),
                SrcBlend: D3D11_BLEND_ONE,
                DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOp: D3D11_BLEND_OP_ADD,
                SrcBlendAlpha: D3D11_BLEND_ONE,
                DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOpAlpha: D3D11_BLEND_OP_ADD,
                RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
            };
            dev.CreateBlendState(&desc, Some(&mut blend))?;
            dev.CreateRasterizerState(
                &D3D11_RASTERIZER_DESC {
                    FillMode: D3D11_FILL_SOLID,
                    CullMode: D3D11_CULL_NONE,
                    ScissorEnable: true.into(),
                    DepthClipEnable: true.into(),
                    ..Default::default()
                },
                Some(&mut raster),
            )?;
            dev.CreateSamplerState(
                &D3D11_SAMPLER_DESC {
                    Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
                    AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                    AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                    AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                    ComparisonFunc: D3D11_COMPARISON_NEVER,
                    MaxAnisotropy: 1,
                    ..Default::default()
                },
                Some(&mut sampler),
            )?;
            Ok(Self {
                vs: required(vs)?,
                layout: required(layout)?,
                blend: required(blend)?,
                raster: required(raster)?,
                sampler: required(sampler)?,
                rgba: pixel(s!("rgba"))?,
                bt709: pixel(s!("bt709"))?,
                bt601: pixel(s!("bt601"))?,
                batch_count: 0,
                vb: Vec::new(),
                ib: Vec::new(),
            })
        }
    }

    pub(super) fn draw(
        &mut self,
        gpu: &Device,
        surface: &mut Surface,
        change: Change,
        scene: &Scene,
        textures: &HashMap<TextureId, Texture>,
    ) -> Result<()> {
        let ctx = &gpu.ctx;
        let [w, h] = surface.size;
        let ppp = scene.ppp;
        let buffers = &mut surface.geometry;
        buffers.reused = change != Change::Layout;
        if !buffers.reused {
            self.vb.clear();
            self.ib.clear();
            buffers.batches.clear();
            for (clip, mesh, _) in &scene.draws {
                let rect = scissor(*clip, mesh, ppp, [w, h]);
                if rect.right <= rect.left || rect.bottom <= rect.top {
                    continue;
                }
                let base = self.vb.len() as i32;
                let count = mesh.indices.len() as u32;
                self.vb.extend_from_slice(&mesh.vertices);
                if let Some(prev) = buffers.batches.last_mut()
                    && prev.texture == mesh.texture_id
                    && prev.rect == rect
                    && prev.count.is_multiple_of(3)
                    && count.is_multiple_of(3)
                {
                    let offset = (base - prev.base) as u32;
                    self.ib.extend(mesh.indices.iter().map(|&i| i + offset));
                    prev.count += count;
                } else {
                    buffers.batches.push(Batch {
                        rect,
                        texture: mesh.texture_id,
                        start: self.ib.len() as u32,
                        count,
                        base,
                    });
                    self.ib.extend_from_slice(&mesh.indices);
                }
            }
            if !buffers.batches.is_empty() {
                buffers.view.upload(
                    gpu,
                    bytemuck::cast_slice(&[2. * ppp / w as f32, -2. * ppp / h as f32, -1., 1.]),
                )?;
                buffers
                    .vertices
                    .upload(gpu, bytemuck::cast_slice(&self.vb))?;
                buffers
                    .indices
                    .upload(gpu, bytemuck::cast_slice(&self.ib))?;
            }
        }
        self.batch_count = buffers.batches.len();
        let target = surface
            .target
            .as_ref()
            .ok_or_else(|| invalid("missing render target"))?;
        // SAFETY: buffers have exactly the Vertex / u32 layout described above,
        // meshes are checked in Scene::new. Every draw uses its own base vertex.
        unsafe {
            ctx.ClearRenderTargetView(target, &[0., 0., 0., 1.]);
            if buffers.batches.is_empty() {
                return Ok(());
            }
            ctx.OMSetRenderTargets(Some(std::slice::from_ref(&surface.target)), None);
            ctx.OMSetBlendState(&self.blend, None, u32::MAX);
            ctx.RSSetState(&self.raster);
            ctx.RSSetViewports(Some(&[D3D11_VIEWPORT {
                Width: w as f32,
                Height: h as f32,
                MaxDepth: 1.,
                ..Default::default()
            }]));
            ctx.IASetInputLayout(&self.layout);
            ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx.IASetVertexBuffers(
                0,
                1,
                Some(&buffers.vertices.buffer),
                Some(&(size_of::<Vertex>() as u32)),
                Some(&0),
            );
            ctx.IASetIndexBuffer(buffers.indices.buffer.as_ref(), DXGI_FORMAT_R32_UINT, 0);
            ctx.VSSetShader(&self.vs, None);
            ctx.VSSetConstantBuffers(0, Some(std::slice::from_ref(&buffers.view.buffer)));
            ctx.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
            let mut bound = None;
            let mut scissor = None;
            for batch in &buffers.batches {
                if bound != Some(batch.texture) {
                    let t = &textures[&batch.texture];
                    let (shader, views) = match &t.image {
                        Image::Rgba(_, srv, _) => (&self.rgba, [Some(srv.clone()), None]),
                        Image::Video(frame) => {
                            let planes = frame.planes();
                            (
                                if frame.hd { &self.bt709 } else { &self.bt601 },
                                [Some(planes.y.clone()), Some(planes.uv.clone())],
                            )
                        }
                    };
                    ctx.PSSetShader(shader, None);
                    ctx.PSSetShaderResources(0, Some(&views));
                    bound = Some(batch.texture);
                }
                if scissor != Some(batch.rect) {
                    ctx.RSSetScissorRects(Some(&[batch.rect]));
                    scissor = Some(batch.rect);
                }
                ctx.DrawIndexed(batch.count, batch.start, batch.base);
            }
            ctx.PSSetShaderResources(0, Some(&[None, None]));
            ctx.OMSetRenderTargets(None, None);
        }
        Ok(())
    }
}

pub(super) struct Scene {
    ppp: f32,
    draws: Vec<(egui::Rect, Mesh, u64)>,
}
impl Scene {
    // Compare geometry once. A byte-for-byte match is sufficient on all
    // scales. Revisions still decide whether the new pixels must be drawn.
    pub(super) fn change_from(&self, previous: Option<&Self>) -> Change {
        let Some(old) = previous else {
            return Change::Layout;
        };
        if self.ppp != old.ppp || self.draws.len() != old.draws.len() {
            return Change::Layout;
        }
        let mut change = Change::Unchanged;
        for ((clip, mesh, rev), (old_clip, old_mesh, old_rev)) in self.draws.iter().zip(&old.draws)
        {
            if clip != old_clip
                || mesh.texture_id != old_mesh.texture_id
                || mesh.indices != old_mesh.indices
                || bytemuck::cast_slice::<Vertex, u8>(&mesh.vertices)
                    != bytemuck::cast_slice::<Vertex, u8>(&old_mesh.vertices)
            {
                return Change::Layout;
            }
            if rev != old_rev {
                change = Change::Textures;
            }
        }
        change
    }

    pub(super) fn new(
        ppp: f32,
        jobs: Vec<egui::ClippedPrimitive>,
        textures: &HashMap<TextureId, Texture>,
    ) -> Result<Self> {
        if !(ppp.is_finite() && ppp > 0.) {
            return Err(invalid("invalid DPI"));
        }
        let mut draws = Vec::with_capacity(jobs.len());
        for job in jobs {
            let egui::epaint::Primitive::Mesh(mesh) = job.primitive else {
                return Err(invalid("unsupported draw callback"));
            };
            if mesh.indices.is_empty() {
                continue;
            }
            let revision = textures
                .get(&mesh.texture_id)
                .ok_or_else(|| invalid("missing scene texture"))?
                .revision;
            if !mesh.is_valid() {
                return Err(invalid("invalid mesh"));
            }
            draws.push((job.clip_rect, mesh, revision));
        }
        Ok(Self { ppp, draws })
    }
}
