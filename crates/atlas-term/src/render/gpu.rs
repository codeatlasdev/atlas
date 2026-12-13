//! The process-wide wgpu device, the GPU-side structs shared with `term.wgsl`, the growable
//! vertex buffer, and the bind-group/pipeline builders used by both `Renderer::new` and the
//! shader-validation test (one definition of the layout, so the test checks the real thing).

use std::sync::LazyLock;
use std::time::{Duration, Instant};

use crate::font::GlyphInst;

pub(super) struct Gpu {
    pub instance: wgpu::Instance,
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
}

/// One device for every terminal in the process.
static GPU: LazyLock<Result<Gpu, String>> = LazyLock::new(|| {
    // Only the Metal backend is compiled in: elsewhere (Linux CI, `cargo test --workspace`)
    // `Instance::new` would panic instead of reporting that there is no adapter.
    if wgpu::Instance::enabled_backend_features().is_empty() {
        return Err("no wgpu backend for this platform (the GPU terminal is macOS only)".into());
    }
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::PRIMARY,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::LowPower,
        ..Default::default()
    }))
    .map_err(|e| e.to_string())?;
    #[cfg(target_os = "linux")]
    if let Some(why) = unsupported_adapter(&adapter.get_info()) {
        return Err(why);
    }
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("atlas-term"),
        // Blocks of 8-64 MB instead of 128-256 MB: a block is only given back to the driver once nothing lives in it,
        // so with large ones a released terminal's atlases kept their block (#254). A terminal's data is one or two
        // allocations of a few MB; the extra `vkAllocateMemory` calls are paid on open and on show, never per frame.
        memory_hints: wgpu::MemoryHints::MemoryUsage,
        ..Default::default()
    }))
    .map_err(|e| e.to_string())?;
    // wgpu's default for an error no scope caught is to panic, and the surface calls that can fail
    // after a display wake (#166, #63) run on the main thread and the render threads: a GPU hiccup
    // must cost a frame, never the app. The calls that can fail are also scoped (`configure_checked`).
    device.on_uncaptured_error(std::sync::Arc::new(|e: wgpu::Error| {
        eprintln!("atlas-term wgpu error (not fatal): {e}");
    }));
    Ok(Gpu {
        instance,
        adapter,
        device,
        queue,
    })
});

pub(super) fn gpu() -> Result<&'static Gpu, String> {
    GPU.as_ref().map_err(Clone::clone)
}

/// Why the Linux native terminal must not run on `info`'s adapter, or `None` when it may. It runs on Vulkan with a
/// Mesa hardware driver (RADV, ANV, NVK). NVIDIA's proprietary driver and software rasterizers stay on xterm.js
/// (docs/terminal-linux-design.md): the first is the stack with the known WebKit/DMA-BUF and Wayland-surface trouble and
/// was not measured; llvmpipe draws slower than the page does.
#[cfg(any(target_os = "linux", test))]
pub(super) fn unsupported_adapter(info: &wgpu::AdapterInfo) -> Option<String> {
    if info.backend != wgpu::Backend::Vulkan {
        return Some(format!(
            "the {:?} backend is not used on Linux (Vulkan only)",
            info.backend
        ));
    }
    if info.device_type == wgpu::DeviceType::Cpu {
        return Some(format!("{} is a software rasterizer", info.name));
    }
    if info.driver.to_ascii_lowercase().contains("nvidia") {
        return Some(format!(
            "{}: the proprietary NVIDIA driver is not supported",
            info.name
        ));
    }
    None
}

/// The composite alpha mode of a surface: opaque when the platform offers it (macOS, a Wayland subsurface), else
/// whatever it lists first. X11 under XWayland lists only `PreMultiplied` and `Inherit`, and a configure with a mode
/// the surface does not list is a validation error (design doc 4.2).
pub(super) fn pick_alpha(modes: &[wgpu::CompositeAlphaMode]) -> wgpu::CompositeAlphaMode {
    if modes.contains(&wgpu::CompositeAlphaMode::Opaque) {
        wgpu::CompositeAlphaMode::Opaque
    } else {
        modes
            .first()
            .copied()
            .unwrap_or(wgpu::CompositeAlphaMode::Auto)
    }
}

/// The color format of a surface: the non-sRGB `Bgra8Unorm` when listed (cell colors are sRGB bytes, written as-is), else
/// the first one it lists. A surface that lists none is not supported by the adapter (a Wayland compositor without
/// linux-dmabuf, such as sway on pixman, gives RADV nothing to present to): that is an `Err` for the caller to report,
/// not a panic on the main thread.
pub(super) fn pick_format(formats: &[wgpu::TextureFormat]) -> Result<wgpu::TextureFormat, String> {
    formats
        .iter()
        .copied()
        .find(|f| *f == wgpu::TextureFormat::Bgra8Unorm)
        .or_else(|| formats.first().copied())
        .ok_or_else(|| {
            "the surface lists no color format: the adapter cannot present to this display".into()
        })
}

/// The surface size wgpu accepts for a requested pixel size: `Surface::configure` panics on a zero side and on one
/// past the device's `max_texture_dimension_2d`, so every configure goes through here.
pub(super) fn surface_extent(width: u32, height: u32, max_side: u32) -> (u32, u32) {
    let side = |v: u32| v.min(max_side).max(1);
    (side(width), side(height))
}

/// `Surface::configure` that reports a validation error instead of panicking (#166: "Failed to
/// wait for GPU to come idle before reconfiguring the Surface" when another terminal submitted
/// during the reconfigure; the device is shared by every tab). Also catches a panic raised by
/// configure itself (e.g. an old `SurfaceTexture` still alive), which would otherwise unwind the
/// main or render thread.
pub(super) fn configure_checked(
    g: &Gpu,
    surface: &wgpu::Surface<'_>,
    config: &wgpu::SurfaceConfiguration,
) -> Result<(), String> {
    let scope = g.device.push_error_scope(wgpu::ErrorFilter::Validation);
    let called = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        surface.configure(&g.device, config)
    }));
    // The scope is popped even when configure panicked (the guard pops on drop otherwise).
    let caught = pollster::block_on(scope.pop());
    if let Err(p) = called {
        let why = p
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| p.downcast_ref::<&str>().copied())
            .unwrap_or("panic");
        return Err(format!("Surface::configure panicked: {why}"));
    }
    match caught {
        Some(e) => Err(e.to_string()),
        None => Ok(()),
    }
}

/// Whether the surface's configuration is in step with what the renderer wants, and when a failed
/// one may be tried again. Pure (the clock is a parameter) so the retry policy is testable without
/// a GPU: a failed configure must leave the renderer alive, skipping frames, and try again later
/// with a growing but bounded delay instead of hammering the device (#166).
#[derive(Debug, Default)]
pub(super) struct Reconfig {
    /// The surface must be configured (again) before it can be drawn into.
    needed: bool,
    /// Consecutive failures since the last success.
    failures: u32,
    /// Not before this instant.
    retry_at: Option<Instant>,
}

/// Delay after the first failure; doubles per consecutive failure up to [`RETRY_MAX`].
const RETRY_BASE: Duration = Duration::from_millis(100);
const RETRY_MAX: Duration = Duration::from_secs(2);

impl Reconfig {
    /// The surface was lost/outdated or its size changed: configure it before the next draw.
    pub(super) fn request(&mut self) {
        self.needed = true;
    }

    /// Should the caller call `configure` now? `false` when nothing is needed, or a failed attempt
    /// is still backing off.
    pub(super) fn should_try(&self, now: Instant) -> bool {
        self.needed && self.retry_at.is_none_or(|t| now >= t)
    }

    /// Is a configure still owed (so the frame must be skipped)?
    pub(super) fn pending(&self) -> bool {
        self.needed
    }

    /// The attempt succeeded.
    pub(super) fn done(&mut self) {
        *self = Self::default();
    }

    /// The attempt failed at `now`: stay pending, back off.
    pub(super) fn failed(&mut self, now: Instant) {
        self.needed = true;
        self.failures = self.failures.saturating_add(1);
        let shift = (self.failures - 1).min(16);
        self.retry_at = Some(now + RETRY_BASE.saturating_mul(1 << shift).min(RETRY_MAX));
    }

    pub(super) fn failures(&self) -> u32 {
        self.failures
    }
}

/// Mirrors the WGSL `U` block (2×vec2 + vec2 + vec2 + u32 + f32, 40 bytes).
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(super) struct Uniforms {
    pub cell: [f32; 2],
    pub viewport: [f32; 2],
    pub atlas: [f32; 2],
    pub color_atlas: [f32; 2],
    pub cols: u32,
    /// Pixel offset added to every y (`grid_origin_y`).
    pub origin_y: f32,
}

/// One decoration bar/wave per cell: position in pixels, thickness, kind, color.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(super) struct DecoInst {
    /// Pixel top-left (not snapped; renderer snaps to nearest px).
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub color: [u8; 4],
    /// 0=ul, 1=double-ul, 2=undercurl, 3=dotted, 4=dashed, 5=strikethrough.
    pub kind: u32,
}

/// One image quad: pixel rect and normalized source rect.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(super) struct ImgInst {
    pub pos: [f32; 2],
    pub size: [f32; 2],
    pub uv0: [f32; 2],
    pub uv1: [f32; 2],
}

/// Capacity policy of a [`VBuf`], separate from the GPU buffer so it is testable without an adapter.
/// Grows to the next power of two at once; shrinks only after `SHRINK_AFTER` consecutive writes that
/// each needed under a quarter of the capacity (hysteresis: a burst does not keep its high-water mark
/// for the life of the tab, and a steady frame size never reallocates).
#[derive(Debug)]
pub(super) struct Sizing {
    cap: u64,
    /// Writes in a row that fit in a quarter of `cap`, and the largest among them.
    quiet: u32,
    peak: u64,
}

/// Smallest (and initial) capacity.
const MIN_CAP: u64 = 64 * 1024;
/// Quiet writes (about 2 s at 60 fps) before a shrink.
const SHRINK_AFTER: u32 = 120;

impl Sizing {
    pub(super) fn new() -> Self {
        Self {
            cap: MIN_CAP,
            quiet: 0,
            peak: 0,
        }
    }

    pub(super) fn cap(&self) -> u64 {
        self.cap
    }

    /// Account for a write of `len` bytes: the new capacity when the buffer must be reallocated.
    pub(super) fn on_write(&mut self, len: u64) -> Option<u64> {
        if len > self.cap {
            self.cap = len.next_power_of_two();
            self.quiet = 0;
            self.peak = 0;
            return Some(self.cap);
        }
        if self.cap > MIN_CAP && len <= self.cap / 4 {
            self.quiet += 1;
            self.peak = self.peak.max(len);
            if self.quiet >= SHRINK_AFTER {
                // Twice the recent peak: room to grow before the next reallocation.
                let next = (self.peak * 2).next_power_of_two().max(MIN_CAP);
                self.quiet = 0;
                self.peak = 0;
                if next < self.cap {
                    self.cap = next;
                    return Some(next);
                }
            }
        } else {
            self.quiet = 0;
            self.peak = 0;
        }
        None
    }
}

/// Growable, shrinkable vertex buffer.
pub(super) struct VBuf {
    pub buf: wgpu::Buffer,
    size: Sizing,
    label: &'static str,
}

impl VBuf {
    pub fn new(d: &wgpu::Device, label: &'static str) -> Self {
        let size = Sizing::new();
        Self {
            buf: Self::alloc(d, label, size.cap()),
            size,
            label,
        }
    }

    fn alloc(d: &wgpu::Device, label: &'static str, size: u64) -> wgpu::Buffer {
        d.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    /// Allocated size in bytes.
    pub fn capacity(&self) -> u64 {
        self.size.cap()
    }

    pub fn write(&mut self, g: &Gpu, bytes: &[u8]) {
        if let Some(cap) = self.size.on_write(bytes.len() as u64) {
            self.buf = Self::alloc(&g.device, self.label, cap);
        }
        g.queue.write_buffer(&self.buf, 0, bytes);
    }
}

/// A texture the glyph/image shaders can sample (`R8`/`Rgba8` atlas or an inline image).
pub(super) fn texture(
    d: &wgpu::Device,
    label: &str,
    (width, height): (u32, u32),
    format: wgpu::TextureFormat,
) -> wgpu::Texture {
    d.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    })
}

/// Bindings 0 (uniforms), 1 (texture), 2 (sampler): shared by every pipeline.
/// `min_uniform_size` lets the validation test pin the block size.
pub(super) fn bind_layout(
    d: &wgpu::Device,
    min_uniform_size: Option<wgpu::BufferSize>,
) -> wgpu::BindGroupLayout {
    let entry = |binding, visibility, ty| wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty,
        count: None,
    };
    d.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: None,
        entries: &[
            entry(
                0,
                wgpu::ShaderStages::VERTEX,
                wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: min_uniform_size,
                },
            ),
            entry(
                1,
                wgpu::ShaderStages::FRAGMENT,
                wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
            ),
            entry(
                2,
                wgpu::ShaderStages::FRAGMENT,
                wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            ),
        ],
    })
}

/// The uniforms plus one texture view and sampler, in `bind_layout`'s order.
pub(super) fn bind_group(
    d: &wgpu::Device,
    label: Option<&str>,
    layout: &wgpu::BindGroupLayout,
    uniforms: &wgpu::Buffer,
    view: &wgpu::TextureView,
    sampler: &wgpu::Sampler,
) -> wgpu::BindGroup {
    d.create_bind_group(&wgpu::BindGroupDescriptor {
        label,
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: uniforms.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(view),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    })
}

const GLYPH_ATTRS: [wgpu::VertexAttribute; 4] = wgpu::vertex_attr_array![
    0 => Float32x2, 1 => Float32x2, 2 => Float32x2, 3 => Unorm8x4
];

/// Per-instance layout of a `GlyphInst` (mono and color glyph pipelines).
pub(super) fn glyph_vertex_layout() -> wgpu::VertexBufferLayout<'static> {
    wgpu::VertexBufferLayout {
        array_stride: size_of::<GlyphInst>() as u64,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &GLYPH_ATTRS,
    }
}

/// An instanced triangle-strip pipeline from `term.wgsl` into a `format` target.
pub(super) fn pipeline(
    d: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
    label: &str,
    (vs, fs): (&str, &str),
    buffer: wgpu::VertexBufferLayout<'_>,
) -> wgpu::RenderPipeline {
    d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some(vs),
            compilation_options: Default::default(),
            buffers: &[Some(buffer)],
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some(fs),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleStrip,
            ..Default::default()
        },
        depth_stencil: None,
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    })
}
