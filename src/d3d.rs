//! Direct3D 11 renderer for this player's egui mesh and linear RGBA textures.
use anyhow::{Context, Result, ensure};
use egui::{
    TextureId,
    epaint::{ClippedPrimitive, ImageData, ImageDelta, Primitive},
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::collections::HashMap;
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{
            Direct3D::*,
            Direct3D11::*,
            Dxgi::{Common::*, *},
        },
    },
    core::s,
};
use winit::window::Window;

const VS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/vs.cso"));
const PS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/ps.cso"));
const FORMAT: DXGI_FORMAT = DXGI_FORMAT_R8G8B8A8_UNORM;

// Leave room for animated geometry without rounding a large mesh up to 2x.
fn stream_capacity(bytes: u32) -> Option<u32> {
    let padded = bytes
        .checked_add(bytes / 4)?
        .checked_next_multiple_of(16384)?;
    Some(padded.min(bytes.checked_next_power_of_two()?))
}
#[test]
fn stream_growth_is_bounded() {
    assert_eq!(stream_capacity(1), Some(1));
    assert_eq!(stream_capacity(1024 * 1024 + 1), Some(1296 * 1024));
    assert_eq!(stream_capacity(u32::MAX), None);
    assert_eq!(stream_capacity(65536), Some(65536));
}
#[derive(Default)]
struct Stream {
    buffer: Option<ID3D11Buffer>,
    capacity: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Vertex {
    pos: [f32; 2],
    uv: [f32; 2],
    color: [u8; 4],
}
const _: () = assert!(size_of::<Vertex>() == 20);

impl Stream {
    // All callers pass initialized, padding-free vertices or u32 indices.
    fn upload<T: Copy>(
        &mut self,
        device: &ID3D11Device,
        ctx: &ID3D11DeviceContext,
        bind: D3D11_BIND_FLAG,
        count: usize,
        fill: impl FnOnce(&mut [std::mem::MaybeUninit<T>]),
    ) -> Result<()> {
        let bytes = u32::try_from(count.checked_mul(size_of::<T>()).context("mesh overflow")?)?;
        ensure!(bytes > 0);
        // SAFETY: the mapped range is exclusively held until Unmap. ByteWidth
        // covers the full input, and no pointer is retained across frames.
        unsafe {
            if self.capacity < bytes {
                let desc = D3D11_BUFFER_DESC {
                    ByteWidth: stream_capacity(bytes).context("mesh size")?,
                    Usage: D3D11_USAGE_DYNAMIC,
                    BindFlags: bind.0 as _,
                    CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as _,
                    ..Default::default()
                };
                let mut next = None;
                device.CreateBuffer(&desc, None, Some(&mut next))?;
                self.buffer = next;
                self.capacity = desc.ByteWidth;
            }
            let buf = self.buffer.as_ref().context("vertex buffer")?;
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            ctx.Map(buf, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))?;
            // Write directly to the driver allocation. Vertex and u32 are
            // 4-byte aligned. Never read from write-combined memory.
            fill(std::slice::from_raw_parts_mut(mapped.pData.cast(), count));
            ctx.Unmap(buf, 0);
        }
        Ok(())
    }
}

struct Texture {
    image: ID3D11Texture2D,
    view: ID3D11ShaderResourceView,
    size: [u32; 2],
}
pub struct Painter {
    ctx: ID3D11DeviceContext,
    device: ID3D11Device,
    chain: IDXGISwapChain,
    target: Option<ID3D11RenderTargetView>,
    size: [u32; 2],
    textures: HashMap<TextureId, Texture>,
    vb: Stream,
    ib: Stream,
}
impl Painter {
    pub fn new(window: &Window) -> Result<Self> {
        let RawWindowHandle::Win32(handle) = window.window_handle()?.as_raw() else {
            anyhow::bail!("Win32 window required")
        };
        let hwnd = HWND(handle.hwnd.get() as _);
        let desc = DXGI_SWAP_CHAIN_DESC {
            BufferDesc: DXGI_MODE_DESC {
                Format: FORMAT,
                ..Default::default()
            },
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            OutputWindow: hwnd,
            Windowed: true.into(),
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
            ..Default::default()
        };
        let (mut dev, mut context, mut swap) = (None, None, None);
        // SAFETY: the window outlives the swapchain. COM outputs use owned
        // handles and all context operations stay on the window thread.
        unsafe {
            let driver = D3D_DRIVER_TYPE_HARDWARE;
            let flags = D3D11_CREATE_DEVICE_SINGLETHREADED
                | D3D11_CREATE_DEVICE_PREVENT_INTERNAL_THREADING_OPTIMIZATIONS;
            #[cfg(feature = "playback-bench")]
            let (driver, flags) = match std::env::var("SC_D3D_PROBE").as_deref() {
                Ok("base") if crate::bench::isolate() => {
                    (driver, D3D11_CREATE_DEVICE_SINGLETHREADED)
                }
                Ok("warp") if crate::bench::isolate() => {
                    (D3D_DRIVER_TYPE_WARP, D3D11_CREATE_DEVICE_SINGLETHREADED)
                }
                _ => (driver, flags),
            };
            D3D11CreateDeviceAndSwapChain(
                None,
                driver,
                HMODULE::default(),
                flags,
                None,
                D3D11_SDK_VERSION,
                Some(&desc),
                Some(&mut swap),
                Some(&mut dev),
                None,
                Some(&mut context),
            )?;
            let device = dev.context("device")?;
            let ctx = context.context("context")?;
            let chain = swap.context("swap chain")?;
            let factory: IDXGIFactory = chain.GetParent()?;
            factory.MakeWindowAssociation(hwnd, DXGI_MWA_NO_ALT_ENTER)?;
            let (mut vs, mut ps, mut layout) = (None, None, None);
            device.CreateVertexShader(VS, None, Some(&mut vs))?;
            device.CreatePixelShader(PS, None, Some(&mut ps))?;
            let element = |name, format, offset| D3D11_INPUT_ELEMENT_DESC {
                SemanticName: name,
                Format: format,
                AlignedByteOffset: offset,
                ..Default::default()
            };
            device.CreateInputLayout(
                &[
                    element(s!("POSITION"), DXGI_FORMAT_R32G32_FLOAT, 0),
                    element(s!("TEXCOORD"), DXGI_FORMAT_R32G32_FLOAT, 8),
                    element(s!("COLOR"), FORMAT, 16),
                ],
                VS,
                Some(&mut layout),
            )?;
            ctx.IASetInputLayout(layout.as_ref());
            ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx.VSSetShader(vs.as_ref(), None);
            ctx.PSSetShader(ps.as_ref(), None);
            let mut blend = None;
            let mut bd = D3D11_BLEND_DESC::default();
            bd.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
                BlendEnable: true.into(),
                SrcBlend: D3D11_BLEND_ONE,
                DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOp: D3D11_BLEND_OP_ADD,
                SrcBlendAlpha: D3D11_BLEND_ONE,
                DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOpAlpha: D3D11_BLEND_OP_ADD,
                RenderTargetWriteMask: 15,
            };
            device.CreateBlendState(&bd, Some(&mut blend))?;
            ctx.OMSetBlendState(blend.as_ref(), None, u32::MAX);
            let mut raster = None;
            device.CreateRasterizerState(
                &D3D11_RASTERIZER_DESC {
                    FillMode: D3D11_FILL_SOLID,
                    CullMode: D3D11_CULL_NONE,
                    ScissorEnable: true.into(),
                    DepthClipEnable: true.into(),
                    ..Default::default()
                },
                Some(&mut raster),
            )?;
            ctx.RSSetState(raster.as_ref());
            let mut sampler = None;
            let clamp = D3D11_TEXTURE_ADDRESS_CLAMP;
            device.CreateSamplerState(
                &D3D11_SAMPLER_DESC {
                    Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
                    AddressU: clamp,
                    AddressV: clamp,
                    AddressW: clamp,
                    MaxAnisotropy: 1,
                    ComparisonFunc: D3D11_COMPARISON_NEVER,
                    ..Default::default()
                },
                Some(&mut sampler),
            )?;
            ctx.PSSetSamplers(0, Some(&[sampler]));
            Ok(Self {
                ctx,
                device,
                chain,
                target: None,
                size: [0, 0],
                textures: Default::default(),
                vb: Default::default(),
                ib: Default::default(),
            })
        }
    }

    // Only the eight covers still referenced by ImageCache are needed.
    // The font atlas already lives in egui. New uploads remain in its delta.
    pub fn snapshot(&self, ids: impl Iterator<Item = TextureId>) -> Result<egui::TexturesDelta> {
        let mut saved = egui::TexturesDelta::default();
        for id in ids {
            let Some(t) = self.textures.get(&id) else {
                continue;
            };
            let [w, h] = t.size;
            ensure!(w <= 160 && h <= 160 && saved.set.len() < 8);
            let desc = D3D11_TEXTURE2D_DESC {
                Width: w,
                Height: h,
                MipLevels: 1,
                ArraySize: 1,
                Format: FORMAT,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_STAGING,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as _,
                ..Default::default()
            };
            let mut image =
                egui::ColorImage::filled([w as usize, h as usize], egui::Color32::TRANSPARENT);
            // SAFETY: identical single-level RGBA8 layouts. Map waits for the
            // copy. Each row skips padding and is consumed before Unmap.
            unsafe {
                let mut staging = None;
                self.device
                    .CreateTexture2D(&desc, None, Some(&mut staging))?;
                let staging = staging.context("cover staging")?;
                self.ctx.CopyResource(&staging, &t.image);
                let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                self.ctx
                    .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
                for (i, row) in image.pixels.chunks_exact_mut(w as usize).enumerate() {
                    let ptr = mapped.pData.cast::<u8>().add(i * mapped.RowPitch as usize);
                    std::ptr::copy_nonoverlapping(ptr, row.as_mut_ptr().cast(), row.len() * 4);
                }
                self.ctx.Unmap(&staging, 0);
            }
            saved
                .set
                .entry(id)
                .or_default()
                .push(ImageDelta::full(image, egui::TextureOptions::LINEAR));
        }
        Ok(saved)
    }

    fn texture(&mut self, id: TextureId, delta: ImageDelta) -> Result<()> {
        let ImageData::Color(img) = delta.image;
        let [w, h] = img.size;
        ensure!(w > 0 && h > 0 && w <= 16384 && h <= 16384 && img.pixels.len() == w * h);
        let [x, y] = delta.pos.unwrap_or_default();
        let size = [w as u32, h as u32];
        // SAFETY: all uploads are bounded by the validated RGBA pixel count
        // and destination extent. UpdateSubresource copies before returning.
        unsafe {
            if delta.pos.is_none() {
                let desc = D3D11_TEXTURE2D_DESC {
                    Width: size[0],
                    Height: size[1],
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: FORMAT,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as _,
                    ..Default::default()
                };
                let mut image = None;
                self.device.CreateTexture2D(&desc, None, Some(&mut image))?;
                let image = image.context("texture")?;
                let mut view = None;
                self.device
                    .CreateShaderResourceView(&image, None, Some(&mut view))?;
                self.textures.insert(
                    id,
                    Texture {
                        image,
                        view: view.context("texture view")?,
                        size,
                    },
                );
            }
            let tex = self.textures.get(&id).context("missing atlas")?;
            ensure!(
                x.saturating_add(w) <= tex.size[0] as usize
                    && y.saturating_add(h) <= tex.size[1] as usize
            );
            let area = D3D11_BOX {
                left: x as _,
                top: y as _,
                front: 0,
                right: (x + w) as _,
                bottom: (y + h) as _,
                back: 1,
            };
            self.ctx.UpdateSubresource(
                &tex.image,
                0,
                Some(&area),
                img.pixels.as_ptr().cast(),
                size[0] * 4,
                0,
            );
        }
        Ok(())
    }

    fn resize(&mut self, size: [u32; 2]) -> Result<()> {
        if size == self.size {
            return Ok(());
        }
        // SAFETY: unbind and release all references to the previous buffer first.
        unsafe {
            self.ctx.OMSetRenderTargets(None, None);
            self.target = None;
            self.chain
                .ResizeBuffers(0, size[0], size[1], FORMAT, DXGI_SWAP_CHAIN_FLAG(0))?;
            let buffer: ID3D11Texture2D = self.chain.GetBuffer(0)?;
            self.device
                .CreateRenderTargetView(&buffer, None, Some(&mut self.target))?;
            self.ctx.RSSetViewports(Some(&[D3D11_VIEWPORT {
                Width: size[0] as _,
                Height: size[1] as _,
                MaxDepth: 1.,
                ..Default::default()
            }]));
            self.size = size;
        }
        Ok(())
    }

    pub fn draw(
        &mut self,
        size: [u32; 2],
        ppp: f32,
        jobs: &[ClippedPrimitive],
        mut delta: egui::TexturesDelta,
    ) -> Result<()> {
        for (id, update) in delta.set.drain() {
            for change in update {
                self.texture(id, change)?;
            }
        }
        if !size.contains(&0) {
            self.resize(size)?;
            self.paint(ppp, jobs)?;
        }
        for id in delta.free.drain() {
            self.textures.remove(&id);
        }
        Ok(())
    }

    fn paint(&mut self, ppp: f32, jobs: &[ClippedPrimitive]) -> Result<()> {
        let [w, h] = self.size.map(|n| n as f32);
        let (mut vertices, mut indices) = (0usize, 0usize);
        for job in jobs {
            let Primitive::Mesh(mesh) = &job.primitive else {
                anyhow::bail!("unsupported paint callback")
            };
            vertices = vertices
                .checked_add(mesh.vertices.len())
                .context("vertex count")?;
            indices = indices
                .checked_add(mesh.indices.len())
                .context("index count")?;
        }
        let ctx = &self.ctx;
        // SAFETY: both buffers are sized from these exact meshes. The input
        // layout matches Vertex and DrawIndexed uses each local vertex base.
        unsafe {
            ctx.OMSetRenderTargets(Some(std::slice::from_ref(&self.target)), None);
            ctx.ClearRenderTargetView(
                self.target.as_ref().context("missing target")?,
                &[0., 0., 0., 1.],
            );
            if indices != 0 {
                self.vb.upload::<Vertex>(
                    &self.device,
                    ctx,
                    D3D11_BIND_VERTEX_BUFFER,
                    vertices,
                    |dst| {
                        let mut at = 0;
                        for job in jobs {
                            if let Primitive::Mesh(mesh) = &job.primitive {
                                for v in &mesh.vertices {
                                    dst[at].write(Vertex {
                                        pos: [
                                            v.pos.x * (2. * ppp / w) - 1.,
                                            1. - v.pos.y * (2. * ppp / h),
                                        ],
                                        uv: v.uv.into(),
                                        color: v.color.to_array(),
                                    });
                                    at += 1;
                                }
                            }
                        }
                    },
                )?;
                self.ib.upload::<u32>(
                    &self.device,
                    ctx,
                    D3D11_BIND_INDEX_BUFFER,
                    indices,
                    |dst| {
                        let mut at = 0;
                        for job in jobs {
                            if let Primitive::Mesh(mesh) = &job.primitive {
                                let end = at + mesh.indices.len();
                                dst[at..end].write_copy_of_slice(&mesh.indices);
                                at = end;
                            }
                        }
                    },
                )?;
                ctx.IASetVertexBuffers(
                    0,
                    1,
                    Some(&self.vb.buffer),
                    Some(&(size_of::<Vertex>() as u32)),
                    Some(&0),
                );
                ctx.IASetIndexBuffer(self.ib.buffer.as_ref(), DXGI_FORMAT_R32_UINT, 0);
                let (mut base, mut start) = (0, 0);
                for job in jobs {
                    let Primitive::Mesh(mesh) = &job.primitive else {
                        continue;
                    };
                    let clip = job.clip_rect;
                    let x = |n: f32| (ppp * n).round().clamp(0., w) as i32;
                    let y = |n: f32| (ppp * n).round().clamp(0., h) as i32;
                    let scissor = RECT {
                        left: x(clip.left()),
                        top: y(clip.top()),
                        right: x(clip.right()),
                        bottom: y(clip.bottom()),
                    };
                    if scissor.right > scissor.left
                        && scissor.bottom > scissor.top
                        && !mesh.indices.is_empty()
                    {
                        let tex = self
                            .textures
                            .get(&mesh.texture_id)
                            .context("texture missing")?;
                        ctx.RSSetScissorRects(Some(&[scissor]));
                        ctx.PSSetShaderResources(0, Some(&[Some(tex.view.clone())]));
                        ctx.DrawIndexed(mesh.indices.len() as _, start, base);
                    }
                    base += mesh.vertices.len() as i32;
                    start += mesh.indices.len() as u32;
                }
                ctx.PSSetShaderResources(0, Some(&[None]));
            }
            self.chain.Present(1, DXGI_PRESENT(0)).ok()?;
        }
        Ok(())
    }
}
