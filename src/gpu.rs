//! VDP2 composition on a GPU.
//!
//! [`Compositor`] takes the fields a replay renderer captured
//! (`vdp2::capture`) and composes their lines in a fragment program that
//! repeats the software renderer dot for dot (`gpu/vdp2.wgsl`). It is
//! written against `wgpu`, so the same code and the same program run on
//! Metal, Vulkan and Direct3D 12 natively and on WebGPU in a browser.
//!
//! The compositor owns copies of VRAM and color RAM that each field's
//! updates keep current, and two frames: the one the last field completed
//! and the one before it, which double-density interlace needs to show a
//! moving picture. Nothing here is authoritative: the renderer keeps all
//! of the machine's state, and a compositor that fails is dropped and the
//! renderer composes in software again from its next line.
pub mod probe;
#[cfg(target_arch = "wasm32")]
mod web;

pub use wgpu;

use crate::vdp2::capture::{
    FRONT_ROW_BYTES, Field, MEMORY_BYTES, RECORD_WORDS, ROW_INDEX_LIMIT, ROW_PIXELS,
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering},
};

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const MAX_ROWS: usize = 512;
const SLOTS: usize = ROW_INDEX_LIMIT as usize + 1;
/// One uniform block per band, at the largest offset alignment a device
/// may ask for.
const PASS_STRIDE: usize = 256;

struct Frame {
    size: (usize, usize),
    /// `current` holds the last field's frame; the other the one before.
    textures: [wgpu::Texture; 2],
    views: [wgpu::TextureView; 2],
    bindings: wgpu::BindGroup,
    pixels: wgpu::Texture,
}

pub struct Compositor {
    adapter: Option<wgpu::Adapter>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    failed: Arc<AtomicBool>,
    error: Arc<std::sync::Mutex<Option<String>>>,
    /// Fields submitted, and fields the device has finished.
    submitted: u64,
    finished: Arc<AtomicU64>,
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    passes: wgpu::Buffer,
    memory: wgpu::Buffer,
    records: wgpu::Buffer,
    rows: wgpu::Buffer,
    front: wgpu::Buffer,
    staging: wgpu::Buffer,
    staging_bytes: u64,
    frame: Option<Frame>,
    current: usize,
}

/// A result a device callback delivers once, awaited without an executor
/// of its own: the browser's event loop or a native poll runs the callback.
#[derive(Default)]
struct Signal {
    state: std::sync::Mutex<(Option<bool>, Option<std::task::Waker>)>,
}
impl Signal {
    fn set(&self, value: bool) {
        let mut state = self.state.lock().unwrap();
        state.0 = Some(value);
        if let Some(waker) = state.1.take() {
            waker.wake();
        }
    }
}
struct Wait(Arc<Signal>);
impl std::future::Future for Wait {
    type Output = bool;
    fn poll(
        self: std::pin::Pin<&mut Self>,
        context: &mut std::task::Context<'_>,
    ) -> std::task::Poll<bool> {
        let mut state = self.0.state.lock().unwrap();
        match state.0 {
            Some(value) => std::task::Poll::Ready(value),
            None => {
                state.1 = Some(context.waker().clone());
                std::task::Poll::Pending
            }
        }
    }
}

fn words(values: &[u32]) -> &[u8] {
    // SAFETY: any `u32` is four initialized bytes, and `u8` has no
    // alignment requirement.
    unsafe { std::slice::from_raw_parts(values.as_ptr().cast(), values.len() * 4) }
}

impl Compositor {
    /// A compositor on the adapter the platform prefers, or the reason
    /// there is none. `surface` narrows the choice to adapters that can
    /// present to it.
    pub async fn new(
        instance: &wgpu::Instance,
        surface: Option<&wgpu::Surface<'_>>,
    ) -> Result<Self, String> {
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::default(),
                force_fallback_adapter: false,
                compatible_surface: surface,
                ..Default::default()
            })
            .await
            .map_err(|error| error.to_string())?;
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("saturn"),
                ..Default::default()
            })
            .await
            .map_err(|error| error.to_string())?;
        let mut compositor = Self::on(device, queue);
        compositor.adapter = Some(adapter);
        Ok(compositor)
    }

    /// A compositor on a device the caller made.
    pub fn on(device: wgpu::Device, queue: wgpu::Queue) -> Self {
        let failed = Arc::new(AtomicBool::new(false));
        let error = Arc::new(std::sync::Mutex::new(None));
        let (flag, first) = (failed.clone(), error.clone());
        device.on_uncaptured_error(Arc::new(move |error: wgpu::Error| {
            flag.store(true, Ordering::Relaxed);
            first
                .lock()
                .unwrap()
                .get_or_insert_with(|| error.to_string());
        }));
        let (flag, first) = (failed.clone(), error.clone());
        device.set_device_lost_callback(move |_, message| {
            flag.store(true, Ordering::Relaxed);
            first.lock().unwrap().get_or_insert(message);
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("vdp2"),
            source: wgpu::ShaderSource::Wgsl(include_str!("gpu/vdp2.wgsl").into()),
        });
        let storage = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: true },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("vdp2"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: true,
                        min_binding_size: None,
                    },
                    count: None,
                },
                storage(1),
                storage(2),
                storage(3),
                storage(4),
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("vdp2"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("vdp2"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("cover"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("field"),
                compilation_options: Default::default(),
                targets: &[Some(FORMAT.into())],
            }),
            multiview_mask: None,
            cache: None,
        });
        let buffer = |label, size: usize, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: size as u64,
                usage,
                mapped_at_creation: false,
            })
        };
        let table = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST;
        let staging_bytes = 1 << 16;
        Self {
            passes: buffer(
                "passes",
                SLOTS * PASS_STRIDE,
                wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            ),
            memory: buffer("memory", MEMORY_BYTES, table),
            records: buffer("records", SLOTS * RECORD_WORDS * 4, table),
            rows: buffer("rows", MAX_ROWS * 4, table),
            front: buffer("front", SLOTS * FRONT_ROW_BYTES, table),
            staging: buffer(
                "staging",
                staging_bytes as usize,
                wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
            ),
            staging_bytes,
            frame: None,
            current: 0,
            adapter: None,
            failed,
            submitted: 0,
            finished: Arc::new(AtomicU64::new(0)),
            error,
            pipeline,
            layout,
            device,
            queue,
        }
    }

    /// Whether the device reported an error or was lost. The frames of a
    /// failed compositor are not to be shown.
    pub fn failed(&self) -> bool {
        self.failed.load(Ordering::Relaxed)
    }

    /// The first error the device reported.
    pub fn error(&self) -> Option<String> {
        self.error.lock().unwrap().clone()
    }

    pub fn device(&self) -> &wgpu::Device {
        &self.device
    }

    /// A format of `surface` that shows the levels written to it as they
    /// are: one without a transfer function of its own.
    pub fn surface_format(&self, surface: &wgpu::Surface<'_>) -> Option<wgpu::TextureFormat> {
        let formats = surface.get_capabilities(self.adapter.as_ref()?).formats;
        formats.into_iter().find(|format| {
            matches!(
                format,
                wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Rgba8Unorm
            )
        })
    }

    /// The adapter's name, backend and kind, for a person.
    pub fn description(&self) -> String {
        self.adapter.as_ref().map_or_else(
            || "a device of the host's".to_string(),
            |adapter| {
                let info = adapter.get_info();
                format!("{} ({:?}, {:?})", info.name, info.backend, info.device_type)
            },
        )
    }
    /// Whether the adapter is a software one, which composes more slowly
    /// than the software renderer.
    pub fn software_adapter(&self) -> bool {
        self.adapter
            .as_ref()
            .is_some_and(|adapter| adapter.get_info().device_type == wgpu::DeviceType::Cpu)
    }

    pub fn queue(&self) -> &wgpu::Queue {
        &self.queue
    }

    /// Counts the frames the compositor has started; a `Screen` uses it
    /// to notice a frame of another size.
    fn textures(&self) -> Option<(&[wgpu::TextureView; 2], usize, (usize, usize))> {
        self.frame
            .as_ref()
            .map(|frame| (&frame.views, self.current, frame.size))
    }

    fn frame(&mut self, size: (usize, usize)) {
        if self.frame.as_ref().is_some_and(|frame| frame.size == size) {
            return;
        }
        let texture = |label, usage| {
            self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: size.0 as u32,
                    height: size.1 as u32,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: FORMAT,
                usage,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
        };
        let target = wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::COPY_DST;
        let textures = [texture("frame", target), texture("frame", target)];
        let views = [
            textures[0].create_view(&Default::default()),
            textures[1].create_view(&Default::default()),
        ];
        let pixels = texture(
            "pixels",
            wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        );
        let bindings = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("vdp2"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &self.passes,
                        offset: 0,
                        size: wgpu::BufferSize::new(16),
                    }),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: self.memory.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.records.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: self.rows.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: self.front.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(
                        &pixels.create_view(&Default::default()),
                    ),
                },
            ],
        });
        // Each band's block names the frame size and the band.
        let mut passes = vec![0u8; SLOTS * PASS_STRIDE];
        for (band, block) in passes
            .as_chunks_mut::<PASS_STRIDE>()
            .0
            .iter_mut()
            .enumerate()
        {
            block[..12].copy_from_slice(words(&[size.0 as u32, size.1 as u32, band as u32]));
        }
        self.queue.write_buffer(&self.passes, 0, &passes);
        self.frame = Some(Frame {
            size,
            textures,
            views,
            bindings,
            pixels,
        });
        self.current = 0;
    }

    fn write_rows(&self, texture: &wgpu::Texture, width: usize, y: usize, pixels: &[u8]) {
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: 0,
                    y: y as u32,
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            pixels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width as u32 * 4),
                rows_per_image: None,
            },
            wgpu::Extent3d {
                width: width as u32,
                height: (pixels.len() / (width * 4)) as u32,
                depth_or_array_layers: 1,
            },
        );
    }

    /// Compose `field` over the frame of the field before it. Every
    /// captured field must come here, in order.
    /// False for a field that has no frame: `read` still gives the one
    /// before it.
    pub fn compose(&mut self, field: &Field) -> bool {
        let size = field.size;
        if size.0 == 0 || size.1 == 0 || size.1 > MAX_ROWS || field.rows.len() != size.1 {
            // A renderer that has scanned nothing yet has no frame.
            self.apply_updates_only(field);
            return false;
        }
        let known = self.frame.as_ref().is_some_and(|frame| frame.size == size);
        self.frame(size);
        let frame = self.frame.as_ref().unwrap();
        let (from, to) = (self.current, self.current ^ 1);
        match &field.base {
            Some(base) if base.len() == size.0 * size.1 * 4 => {
                self.write_rows(&frame.textures[from], size.0, 0, base);
            }
            _ if !known => {
                // No frame to continue: start as the software frame does.
                let empty = vec![0u8; size.0 * size.1 * 4];
                self.write_rows(&frame.textures[from], size.0, 0, &empty);
            }
            _ => (),
        }
        self.queue.write_buffer(&self.rows, 0, words(&field.rows));
        self.queue
            .write_buffer(&self.records, 0, words(&field.records));
        self.queue.write_buffer(&self.front, 0, &field.front_bytes);
        // Runs of software rows.
        let stride = size.0 * 4;
        let mut run = 0;
        while run < field.pixel_rows.len() {
            let mut end = run + 1;
            while end < field.pixel_rows.len()
                && field.pixel_rows[end] == field.pixel_rows[end - 1] + 1
            {
                end += 1;
            }
            self.write_rows(
                &frame.pixels,
                size.0,
                usize::from(field.pixel_rows[run]),
                &field.pixel_bytes[run * stride..end * stride],
            );
            run = end;
        }
        // The first band's memory is written ahead of the commands; later
        // bands copy theirs between passes.
        let first = field.bands.first().map_or(0, |&end| end as usize);
        for update in &field.updates[..first] {
            self.queue.write_buffer(
                &self.memory,
                u64::from(update.offset),
                &field.update_bytes[update.source as usize..][..update.length as usize],
            );
        }
        let later = field.updates.get(first).map_or(0, |u| u.source as usize);
        let staged = &field.update_bytes[if first < field.updates.len() {
            later
        } else {
            field.update_bytes.len()
        }..];
        if staged.len() as u64 > self.staging_bytes {
            self.staging_bytes = (staged.len() as u64).next_power_of_two();
            self.staging = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("staging"),
                size: self.staging_bytes,
                usage: wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        if !staged.is_empty() {
            self.queue.write_buffer(&self.staging, 0, staged);
        }
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("field"),
            });
        encoder.copy_texture_to_texture(
            frame.textures[from].as_image_copy(),
            frame.textures[to].as_image_copy(),
            wgpu::Extent3d {
                width: size.0 as u32,
                height: size.1 as u32,
                depth_or_array_layers: 1,
            },
        );
        // Rows by band, to draw each band over its own rows only.
        let bands = field.bands.len().max(1);
        let mut spans = vec![(u32::MAX, 0u32); bands];
        for (y, &row) in field.rows.iter().enumerate() {
            if row & 3 != 0 {
                let band = if row & 3 == ROW_PIXELS {
                    0
                } else {
                    (row >> 2 & 0x3FF) as usize
                };
                if let Some(span) = spans.get_mut(band) {
                    span.0 = span.0.min(y as u32);
                    span.1 = span.1.max(y as u32 + 1);
                }
            }
        }
        let mut start = first;
        for (band, &(top, bottom)) in spans.iter().enumerate() {
            if band > 0 {
                let end = field.bands[band] as usize;
                for update in &field.updates[start..end] {
                    encoder.copy_buffer_to_buffer(
                        &self.staging,
                        u64::from(update.source) - later as u64,
                        &self.memory,
                        u64::from(update.offset),
                        Some(u64::from(update.length)),
                    );
                }
                start = end;
            }
            if top >= bottom {
                continue;
            }
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("band"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &frame.views[to],
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &frame.bindings, &[(band * PASS_STRIDE) as u32]);
            pass.set_scissor_rect(0, top, size.0 as u32, bottom - top);
            pass.draw(0..3, 0..1);
        }
        self.queue.submit([encoder.finish()]);
        self.current = to;
        self.submitted += 1;
        let finished = self.finished.clone();
        self.queue.on_submitted_work_done(move || {
            finished.fetch_add(1, Ordering::Relaxed);
        });
        true
    }

    /// Fields submitted that the device has not finished. A device that
    /// keeps up has none or one; one that composes more slowly than the
    /// fields arrive falls further behind with every field.
    pub fn backlog(&self) -> u64 {
        self.submitted - self.finished.load(Ordering::Relaxed)
    }

    /// Keep memory current for a field that has no frame to draw into.
    fn apply_updates_only(&mut self, field: &Field) {
        for update in &field.updates {
            self.queue.write_buffer(
                &self.memory,
                u64::from(update.offset),
                &field.update_bytes[update.source as usize..][..update.length as usize],
            );
        }
        // Later bands may rewrite a page of an earlier one; writes apply
        // in order, so the last contents stay.
        self.queue.submit([]);
    }

    /// The size of the frame the last field completed.
    pub fn size(&self) -> Option<(usize, usize)> {
        self.frame.as_ref().map(|frame| frame.size)
    }

    /// The RGBA dots of the frame the last field completed, as the
    /// software renderer's `framebuffer` gives them.
    pub fn read(&self) -> impl Future<Output = Result<Vec<u8>, String>> + use<> {
        let frame = self
            .frame
            .as_ref()
            .map(|frame| (frame.textures[self.current].clone(), frame.size));
        let (device, queue) = (self.device.clone(), self.queue.clone());
        async move {
            let (texture, size) = frame.ok_or("No frame")?;
            read_texture(device, queue, texture, size).await
        }
    }

    /// The dots of an RGBA or BGRA `texture` of `size`, in its own order.
    pub fn read_texture(
        &self,
        texture: &wgpu::Texture,
        size: (usize, usize),
    ) -> impl Future<Output = Result<Vec<u8>, String>> + use<> {
        read_texture(
            self.device.clone(),
            self.queue.clone(),
            texture.clone(),
            size,
        )
    }
}

async fn read_texture(
    device: wgpu::Device,
    queue: wgpu::Queue,
    texture: wgpu::Texture,
    size: (usize, usize),
) -> Result<Vec<u8>, String> {
    let (width, height) = size;
    let pitch = (width * 4).next_multiple_of(256);
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("read"),
        size: (pitch * height) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("read"),
    });
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(pitch as u32),
                rows_per_image: None,
            },
        },
        wgpu::Extent3d {
            width: width as u32,
            height: height as u32,
            depth_or_array_layers: 1,
        },
    );
    queue.submit([encoder.finish()]);
    let mapped = Arc::new(Signal::default());
    let signal = mapped.clone();
    buffer
        .slice(..)
        .map_async(wgpu::MapMode::Read, move |result| {
            signal.set(result.is_ok())
        });
    // A browser runs the callback from its event loop.
    #[cfg(not(target_arch = "wasm32"))]
    device
        .poll(wgpu::PollType::wait_indefinitely())
        .map_err(|error| error.to_string())?;
    if !Wait(mapped).await {
        return Err("The frame could not be read back".into());
    }
    let mapped = buffer
        .slice(..)
        .get_mapped_range()
        .map_err(|error| error.to_string())?;
    let mut pixels = Vec::with_capacity(width * height * 4);
    for row in mapped.chunks_exact(pitch) {
        pixels.extend_from_slice(&row[..width * 4]);
    }
    Ok(pixels)
}

/// How a developed frame goes to a surface.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Filter {
    /// Dot for dot; the surface has the frame's size.
    Clean,
    /// The television filter of the software player with these weights:
    /// luma blend, chroma blend, largest beam and mask attenuation.
    Television([f32; 4]),
}

/// Frames a `Screen` keeps developed at once: the two fields a player may
/// have outstanding, and the one on the surface.
pub const SHOWN: usize = 3;

struct Developed {
    size: (usize, usize),
    /// Views of the compositor's two frames these groups were made for.
    views: [wgpu::TextureView; 2],
    textures: Vec<wgpu::Texture>,
    targets: Vec<wgpu::TextureView>,
    /// By the index of the compositor's current frame.
    sources: [wgpu::BindGroup; 2],
    shows: Vec<wgpu::BindGroup>,
}

/// Presentation of a compositor's frames: the interlace step of
/// `deinterlace`, then a copy or the television filter onto a surface.
pub struct Screen {
    develop: wgpu::RenderPipeline,
    develop_layout: wgpu::BindGroupLayout,
    show_layout: wgpu::BindGroupLayout,
    shader: wgpu::ShaderModule,
    /// For the surface format they were made for.
    shows: Option<(wgpu::TextureFormat, [wgpu::RenderPipeline; 2])>,
    weaves: wgpu::Buffer,
    settings: wgpu::Buffer,
    sampler: wgpu::Sampler,
    developed: Option<Developed>,
    /// Slots that hold a frame of the present size.
    valid: [bool; SHOWN],
    next: usize,
    /// The size and field number of the frame developed last.
    last: Option<((usize, usize), u64)>,
}

impl Screen {
    pub fn new(compositor: &Compositor) -> Self {
        let device = &compositor.device;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("screen"),
            source: wgpu::ShaderSource::Wgsl(include_str!("gpu/screen.wgsl").into()),
        });
        let uniform = |dynamic| wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: dynamic,
                min_binding_size: None,
            },
            count: None,
        };
        let texture = |binding, filterable| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let develop_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("develop"),
            entries: &[uniform(true), texture(1, false), texture(2, false)],
        });
        let show_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("show"),
            entries: &[
                uniform(false),
                texture(1, true),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let develop = Self::pipeline(device, &shader, &develop_layout, "develop", FORMAT);
        let weaves = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("weaves"),
            size: (3 * PASS_STRIDE) as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut blocks = vec![0u8; 3 * PASS_STRIDE];
        for (fresh, block) in blocks
            .as_chunks_mut::<PASS_STRIDE>()
            .0
            .iter_mut()
            .enumerate()
        {
            block[..4].copy_from_slice(words(&[fresh as u32]));
        }
        compositor.queue.write_buffer(&weaves, 0, &blocks);
        Self {
            develop,
            develop_layout,
            show_layout,
            shows: None,
            weaves,
            settings: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("screen"),
                size: 32,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("dots"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            shader,
            developed: None,
            valid: [false; SHOWN],
            next: 0,
            last: None,
        }
    }

    fn pipeline(
        device: &wgpu::Device,
        shader: &wgpu::ShaderModule,
        layout: &wgpu::BindGroupLayout,
        entry: &str,
        format: wgpu::TextureFormat,
    ) -> wgpu::RenderPipeline {
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some(entry),
            bind_group_layouts: &[Some(layout)],
            immediate_size: 0,
        });
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(entry),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: shader,
                entry_point: Some("cover"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: shader,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                targets: &[Some(format.into())],
            }),
            multiview_mask: None,
            cache: None,
        })
    }

    fn prepare(&mut self, compositor: &Compositor) -> bool {
        let Some((views, _, size)) = compositor.textures() else {
            return false;
        };
        if self
            .developed
            .as_ref()
            .is_some_and(|d| d.size == size && d.views == *views)
        {
            return true;
        }
        let device = &compositor.device;
        let textures: Vec<_> = (0..SHOWN)
            .map(|_| {
                device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("shown"),
                    size: wgpu::Extent3d {
                        width: size.0 as u32,
                        height: size.1 as u32,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: FORMAT,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING
                        | wgpu::TextureUsages::COPY_SRC,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                })
            })
            .collect();
        let targets: Vec<_> = textures
            .iter()
            .map(|texture| texture.create_view(&Default::default()))
            .collect();
        let source = |current: usize| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("develop"),
                layout: &self.develop_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: &self.weaves,
                            offset: 0,
                            size: wgpu::BufferSize::new(16),
                        }),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&views[current]),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(&views[current ^ 1]),
                    },
                ],
            })
        };
        let shows = targets
            .iter()
            .map(|view| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("show"),
                    layout: &self.show_layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: self.settings.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::Sampler(&self.sampler),
                        },
                    ],
                })
            })
            .collect();
        self.developed = Some(Developed {
            size,
            views: views.clone(),
            sources: [source(0), source(1)],
            textures,
            targets,
            shows,
        });
        self.last = None;
        self.valid = [false; SHOWN];
        true
    }

    /// Develop the frame of the compositor's last field, number `field`,
    /// for presentation, as `Renderer::presentation` does: `fresh` is the
    /// parity of the rows that field wrote in double-density interlace.
    /// The result stays in the slot returned until `SHOWN` later frames
    /// were developed.
    pub fn develop(
        &mut self,
        compositor: &Compositor,
        fresh: Option<usize>,
        field: u64,
    ) -> Option<usize> {
        if !self.prepare(compositor) {
            return None;
        }
        let (_, current, size) = compositor.textures()?;
        let developed = self.developed.as_ref()?;
        // The frame before is the reference only if it was developed too.
        let reference =
            size.1 >= 2 && self.last == Some((size, field.wrapping_sub(1))) && field != 0;
        let weave = match fresh {
            Some(fresh) if reference => 1 + (fresh & 1),
            _ => 0,
        };
        self.last = fresh.is_some().then_some((size, field));
        let slot = self.next;
        self.next = (self.next + 1) % SHOWN;
        self.valid[slot] = true;
        let mut encoder =
            compositor
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("develop"),
                });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("develop"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &developed.targets[slot],
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.develop);
            pass.set_bind_group(
                0,
                &developed.sources[current],
                &[(weave * PASS_STRIDE) as u32],
            );
            pass.draw(0..3, 0..1);
        }
        compositor.queue.submit([encoder.finish()]);
        Some(slot)
    }

    /// Start without a frame before: the next one is developed as it is.
    pub fn forget(&mut self) {
        self.last = None;
    }

    /// The size of the developed frames.
    pub fn size(&self) -> Option<(usize, usize)> {
        self.developed.as_ref().map(|developed| developed.size)
    }

    /// Whether `slot` holds a developed frame of the present size.
    pub fn holds(&self, slot: usize) -> bool {
        self.developed.is_some() && self.valid.get(slot) == Some(&true)
    }

    /// The developed frame in `slot`, to read back. A slot developed
    /// before the frame changed size holds nothing.
    pub fn developed(&self, slot: usize) -> Option<&wgpu::Texture> {
        if !self.holds(slot) {
            return None;
        }
        self.developed.as_ref()?.textures.get(slot)
    }

    /// Draw the developed frame in `slot` on `target`, a view of `format`
    /// that is `size` pixels: the frame's size for `Filter::Clean`.
    pub fn show(
        &mut self,
        compositor: &Compositor,
        slot: usize,
        target: &wgpu::TextureView,
        format: wgpu::TextureFormat,
        size: (u32, u32),
        filter: Filter,
    ) -> bool {
        let Some(developed) = &self.developed else {
            return false;
        };
        let Some(bindings) = developed.shows.get(slot) else {
            return false;
        };
        if !self.valid[slot] {
            return false;
        }
        let device = &compositor.device;
        if self.shows.as_ref().is_none_or(|(made, _)| *made != format) {
            self.shows = Some((
                format,
                [
                    Self::pipeline(device, &self.shader, &self.show_layout, "clean", format),
                    Self::pipeline(
                        device,
                        &self.shader,
                        &self.show_layout,
                        "television",
                        format,
                    ),
                ],
            ));
        }
        let pipelines = &self.shows.as_ref().unwrap().1;
        let preset = match filter {
            Filter::Clean => [0.0; 4],
            Filter::Television(preset) => preset,
        };
        let mut settings = [0u8; 32];
        let values = preset.into_iter().chain([size.0 as f32, size.1 as f32]);
        for (bytes, value) in settings.as_chunks_mut::<4>().0.iter_mut().zip(values) {
            *bytes = value.to_ne_bytes();
        }
        compositor.queue.write_buffer(&self.settings, 0, &settings);
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("show"),
        });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("show"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&pipelines[usize::from(filter != Filter::Clean)]);
            pass.set_bind_group(0, bindings, &[]);
            pass.draw(0..3, 0..1);
        }
        compositor.queue.submit([encoder.finish()]);
        true
    }
}
