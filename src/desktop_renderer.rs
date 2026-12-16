//! Native Desktop GPU Renderer powered by `wgpu` (Vulkan & OpenGL backends).
//! Used exclusively by `spine_toolkit_gui` when running on desktop.

use crate::model::RenderBatch;
use serde::Serialize;
use std::borrow::Cow;
use std::future::Future;
use std::mem::{size_of, zeroed};
use std::pin::Pin;
use std::ptr;
use std::sync::Arc;
use std::task::{Context, Poll, RawWaker, RawWakerVTable, Waker};
use std::thread::{self, Thread};

const SHADER_WGSL: &str = r#"
struct ViewportUniform {
  center_x: f32,
  center_y: f32,
  half_w: f32,
  half_h: f32,
  scale: f32,
  _pad0: f32,
  _pad1: f32,
  _pad2: f32,
};

@group(0) @binding(0) var<uniform> u_view: ViewportUniform;
@group(1) @binding(0) var t_diffuse: texture_2d<f32>;
@group(1) @binding(1) var s_diffuse: sampler;

struct VsIn {
  @location(0) pos: vec2<f32>,
  @location(1) uv: vec2<f32>,
  @location(2) color: vec4<f32>,
};

struct VsOut {
  @builtin(position) clip_pos: vec4<f32>,
  @location(0) uv: vec2<f32>,
  @location(1) color: vec4<f32>,
};

@vertex
fn vs_main(in: VsIn) -> VsOut {
  var out: VsOut;
  let nx = (in.pos.x - u_view.center_x) * u_view.scale / max(u_view.half_w, 1.0);
  let ny = (in.pos.y - u_view.center_y) * u_view.scale / max(u_view.half_h, 1.0);
  out.clip_pos = vec4<f32>(nx, ny, 0.0, 1.0);
  out.uv = in.uv;
  out.color = in.color;
  return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
  let tex = textureSample(t_diffuse, s_diffuse, in.uv);
  let a = tex.a * in.color.a;
  return vec4<f32>(tex.rgb * in.color.rgb * a, a);
}
"#;

const UNPREMUL_SHADER_WGSL: &str = r#"
@group(0) @binding(0) var t_premul: texture_2d<f32>;
@group(0) @binding(1) var s_nearest: sampler;

struct FullscreenOut {
  @builtin(position) pos: vec4<f32>,
  @location(0) uv: vec2<f32>,
};

@vertex
fn vs_unpremul(@builtin(vertex_index) idx: u32) -> FullscreenOut {
  let x = f32(i32(idx & 1u) * 4 - 1);
  let y = f32(i32((idx >> 1u) & 1u) * 4 - 1);
  var out: FullscreenOut;
  out.pos = vec4<f32>(x, y, 0.0, 1.0);
  out.uv = vec2<f32>((x + 1.0) * 0.5, (1.0 - y) * 0.5);
  return out;
}

@fragment
fn fs_unpremul(in: FullscreenOut) -> @location(0) vec4<f32> {
  let px = textureSample(t_premul, s_nearest, in.uv);
  if (px.a <= 0.0001) {
    return vec4<f32>(0.0, 0.0, 0.0, 0.0);
  }
  return vec4<f32>(clamp(px.rgb / px.a, vec3<f32>(0.0), vec3<f32>(1.0)), px.a);
}
"#;

#[repr(C)]
#[derive(Clone, Copy)]
struct GpuVertex {
    pos: [f32; 2],
    uv: [f32; 2],
    rgba: [u8; 4],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct ViewportUniform {
    center_x: f32,
    center_y: f32,
    half_w: f32,
    half_h: f32,
    scale: f32,
    _pad: [f32; 3],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DesktopGpuApi {
    Vulkan,
    OpenGl,
}

impl DesktopGpuApi {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Vulkan => "vulkan",
            Self::OpenGl => "opengl",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Vulkan => "Vulkan",
            Self::OpenGl => "OpenGL",
        }
    }

    fn wgpu_backend(self) -> wgpu::Backends {
        match self {
            Self::Vulkan => wgpu::Backends::VULKAN,
            Self::OpenGl => wgpu::Backends::GL,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopRendererInfo {
    pub active_backend: String,
    pub adapter_name: String,
    pub driver_info: String,
    pub device_type: String,
    pub is_hardware_gpu: bool,
    pub warning: Option<String>,
}

struct DrawCmd {
    blend: i32,
    page: i32,
    base_vertex: i32,
    first_index: u32,
    index_count: u32,
}

struct GpuBackendContext {
    api: DesktopGpuApi,
    adapter_name: String,
    driver_info: String,
    device_type: String,
    is_hardware_gpu: bool,
    device: wgpu::Device,
    queue: wgpu::Queue,
    uniform_buffer: wgpu::Buffer,
    uniform_bind_group: wgpu::BindGroup,
    texture_bind_group_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    nearest_sampler: wgpu::Sampler,
    pipelines: [wgpu::RenderPipeline; 4],
    unpremul_pipeline: wgpu::RenderPipeline,
    fallback_bind_group: wgpu::BindGroup,
    cached_page_paths: Vec<String>,
    page_bind_groups: Vec<wgpu::BindGroup>,
    vertex_buffer: Option<wgpu::Buffer>,
    vertex_capacity: usize,
    index_buffer: Option<wgpu::Buffer>,
    index_capacity: usize,
    target_width: u32,
    target_height: u32,
    target_texture: Option<wgpu::Texture>,
    target_view: Option<wgpu::TextureView>,
    target_sample_bind_group: Option<wgpu::BindGroup>,
    output_texture: Option<wgpu::Texture>,
    output_view: Option<wgpu::TextureView>,
    staging_buffer: Option<wgpu::Buffer>,
    staging_capacity: u64,
    scratch_verts: Vec<GpuVertex>,
    scratch_indices: Vec<u16>,
    scratch_cmds: Vec<DrawCmd>,
    scratch_index_pad: Vec<u8>,
    map_result: Arc<std::sync::Mutex<Option<Result<(), wgpu::BufferAsyncError>>>>,
}

#[derive(Default)]
pub struct DesktopRendererState {
    mode_preference: Option<String>,
    ctx: Option<GpuBackendContext>,
    last_warning: Option<String>,
}

fn block_on_future<F: Future>(mut fut: F) -> F::Output {
    fn raw_clone(ptr: *const ()) -> RawWaker {
        let arc = unsafe { Arc::from_raw(ptr as *const Thread) };
        let cloned = Arc::clone(&arc);
        let _ = Arc::into_raw(arc);
        RawWaker::new(Arc::into_raw(cloned) as *const (), &VTABLE)
    }
    fn raw_wake(ptr: *const ()) {
        let arc = unsafe { Arc::from_raw(ptr as *const Thread) };
        arc.unpark();
    }
    fn raw_wake_by_ref(ptr: *const ()) {
        let arc = unsafe { Arc::from_raw(ptr as *const Thread) };
        arc.unpark();
        let _ = Arc::into_raw(arc);
    }
    fn raw_drop(ptr: *const ()) {
        unsafe { drop(Arc::from_raw(ptr as *const Thread)) };
    }
    static VTABLE: RawWakerVTable =
        RawWakerVTable::new(raw_clone, raw_wake, raw_wake_by_ref, raw_drop);

    let thread = Arc::new(thread::current());
    let raw = RawWaker::new(Arc::into_raw(thread) as *const (), &VTABLE);
    let waker = unsafe { Waker::from_raw(raw) };
    let mut cx = Context::from_waker(&waker);
    let mut pinned = unsafe { Pin::new_unchecked(&mut fut) };
    loop {
        match pinned.as_mut().poll(&mut cx) {
            Poll::Ready(val) => return val,
            Poll::Pending => thread::park(),
        }
    }
}

fn as_bytes<T: Copy>(slice: &[T]) -> &[u8] {
    unsafe { std::slice::from_raw_parts(slice.as_ptr() as *const u8, std::mem::size_of_val(slice)) }
}

fn pack_color_rgba8(color: u32) -> [u8; 4] {
    [
        (color & 0xff) as u8,
        ((color >> 8) & 0xff) as u8,
        ((color >> 16) & 0xff) as u8,
        ((color >> 24) & 0xff) as u8,
    ]
}

fn blend_state_for(mode: i32) -> wgpu::BlendState {
    match mode {
        1 => wgpu::BlendState {
            // Additive
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::Zero,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
        },
        2 => wgpu::BlendState {
            // Multiply
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::Dst,
                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                operation: wgpu::BlendOperation::Add,
            },
        },
        3 => wgpu::BlendState {
            // Screen
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::OneMinusSrc,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                operation: wgpu::BlendOperation::Add,
            },
        },
        _ => wgpu::BlendState {
            // Normal (premultiplied)
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                operation: wgpu::BlendOperation::Add,
            },
        },
    }
}

#[allow(clippy::too_many_arguments)]
fn create_rgba_texture_bind_group(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    width: u32,
    height: u32,
    rgba: &[u8],
    label: &str,
) -> wgpu::BindGroup {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: width.max(1),
            height: height.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        wgpu::ImageCopyTexture {
            texture: &tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        rgba,
        wgpu::ImageDataLayout {
            offset: 0,
            bytes_per_row: Some(width.max(1) * 4),
            rows_per_image: Some(height.max(1)),
        },
        wgpu::Extent3d {
            width: width.max(1),
            height: height.max(1),
            depth_or_array_layers: 1,
        },
    );
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some(label),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    })
}

impl GpuBackendContext {
    fn create(api: DesktopGpuApi) -> Result<Self, String> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: api.wgpu_backend(),
            dx12_shader_compiler: Default::default(),
            flags: wgpu::InstanceFlags::empty(),
            gles_minor_version: wgpu::Gles3MinorVersion::Automatic,
        });

        // Prefer the machine's dedicated/high-performance GPU first so heavy
        // viewport rendering & post-processing runs on hardware GPU; fall back
        // to integrated GPU or any available adapter when no dGPU is present.
        let adapter = block_on_future(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
        }))
        .or_else(|| {
            block_on_future(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::LowPower,
                compatible_surface: None,
                force_fallback_adapter: false,
            }))
        })
        .or_else(|| {
            block_on_future(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::None,
                compatible_surface: None,
                force_fallback_adapter: false,
            }))
        })
        .ok_or_else(|| format!("Không tìm thấy adapter hỗ trợ {}", api.display_name()))?;

        let info = adapter.get_info();
        let (device_type, is_hardware_gpu) = match info.device_type {
            wgpu::DeviceType::DiscreteGpu => ("discrete".to_owned(), true),
            wgpu::DeviceType::IntegratedGpu => ("integrated".to_owned(), true),
            wgpu::DeviceType::VirtualGpu => ("virtual".to_owned(), true),
            wgpu::DeviceType::Cpu => ("cpu".to_owned(), false),
            wgpu::DeviceType::Other => ("other".to_owned(), true),
        };
        let (device, queue) = block_on_future(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("Spine Desktop Device"),
                required_features: wgpu::Features::empty(),
                required_limits:
                    wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits()),
            },
            None,
        ))
        .map_err(|e| format!("Không thể khởi tạo device {}: {e}", api.display_name()))?;

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Spine Batch Shader"),
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(SHADER_WGSL)),
        });

        let uniform_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Viewport Uniform BGL"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });

        let texture_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Spine Texture BGL"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        multisampled: false,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Spine Pipeline Layout"),
            bind_group_layouts: &[&uniform_bgl, &texture_bgl],
            push_constant_ranges: &[],
        });

        let vertex_attrs = [
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x2,
                offset: 0,
                shader_location: 0,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x2,
                offset: 8,
                shader_location: 1,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Unorm8x4,
                offset: 16,
                shader_location: 2,
            },
        ];
        let vertex_layout = wgpu::VertexBufferLayout {
            array_stride: size_of::<GpuVertex>() as wgpu::BufferAddress,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &vertex_attrs,
        };

        let make_pipeline = |blend_mode: i32| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("Spine Batch Pipeline"),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: "vs_main",
                    buffers: std::slice::from_ref(&vertex_layout),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    strip_index_format: None,
                    front_face: wgpu::FrontFace::Ccw,
                    cull_mode: None,
                    unclipped_depth: false,
                    polygon_mode: wgpu::PolygonMode::Fill,
                    conservative: false,
                },
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: "fs_main",
                    targets: &[Some(wgpu::ColorTargetState {
                        format: wgpu::TextureFormat::Rgba8Unorm,
                        blend: Some(blend_state_for(blend_mode)),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                }),
                multiview: None,
            })
        };

        let pipelines = [
            make_pipeline(0),
            make_pipeline(1),
            make_pipeline(2),
            make_pipeline(3),
        ];

        let unpremul_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Spine GPU Un-Premultiply Shader"),
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(UNPREMUL_SHADER_WGSL)),
        });
        let unpremul_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Spine Un-Premultiply Layout"),
            bind_group_layouts: &[&texture_bgl],
            push_constant_ranges: &[],
        });
        let unpremul_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Spine GPU Un-Premultiply Pipeline"),
            layout: Some(&unpremul_layout),
            vertex: wgpu::VertexState {
                module: &unpremul_shader,
                entry_point: "vs_unpremul",
                buffers: &[],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                strip_index_format: None,
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: None,
                unclipped_depth: false,
                polygon_mode: wgpu::PolygonMode::Fill,
                conservative: false,
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &unpremul_shader,
                entry_point: "fs_unpremul",
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            multiview: None,
        });

        let init_uniform = unsafe { zeroed::<ViewportUniform>() };
        let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Viewport Uniform Buffer"),
            size: size_of::<ViewportUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(&uniform_buffer, 0, as_bytes(&[init_uniform]));

        let uniform_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Viewport Uniform BG"),
            layout: &uniform_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform_buffer.as_entire_binding(),
            }],
        });

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("Spine Linear Sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Nearest,
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            ..Default::default()
        });
        let nearest_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("Spine Nearest Sampler"),
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            mipmap_filter: wgpu::FilterMode::Nearest,
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            ..Default::default()
        });

        let fallback_bind_group = create_rgba_texture_bind_group(
            &device,
            &queue,
            &texture_bgl,
            &sampler,
            1,
            1,
            &[255, 255, 255, 255],
            "Fallback White 1x1",
        );

        Ok(Self {
            api,
            adapter_name: info.name,
            driver_info: info.driver,
            device_type,
            is_hardware_gpu,
            device,
            queue,
            uniform_buffer,
            uniform_bind_group,
            texture_bind_group_layout: texture_bgl,
            sampler,
            nearest_sampler,
            pipelines,
            unpremul_pipeline,
            fallback_bind_group,
            cached_page_paths: Vec::new(),
            page_bind_groups: Vec::new(),
            vertex_buffer: None,
            vertex_capacity: 0,
            index_buffer: None,
            index_capacity: 0,
            target_width: 0,
            target_height: 0,
            target_texture: None,
            target_view: None,
            target_sample_bind_group: None,
            output_texture: None,
            output_view: None,
            staging_buffer: None,
            staging_capacity: 0,
            scratch_verts: Vec::with_capacity(4096),
            scratch_indices: Vec::with_capacity(8192),
            scratch_cmds: Vec::with_capacity(64),
            scratch_index_pad: Vec::new(),
            map_result: Arc::new(std::sync::Mutex::new(None)),
        })
    }

    fn sync_textures(&mut self, page_paths: &[String]) -> Result<(), String> {
        if self.cached_page_paths == page_paths && self.page_bind_groups.len() == page_paths.len() {
            return Ok(());
        }
        let mut groups = Vec::with_capacity(page_paths.len());
        for (idx, path) in page_paths.iter().enumerate() {
            let img = image::open(path)
                .map_err(|e| format!("Không thể đọc texture {path}: {e}"))?
                .to_rgba8();
            let (w, h) = img.dimensions();
            let label = format!("Spine Page {idx}");
            groups.push(create_rgba_texture_bind_group(
                &self.device,
                &self.queue,
                &self.texture_bind_group_layout,
                &self.sampler,
                w,
                h,
                img.as_raw(),
                &label,
            ));
        }
        self.cached_page_paths = page_paths.to_vec();
        self.page_bind_groups = groups;
        Ok(())
    }

    fn ensure_target(&mut self, width: u32, height: u32) -> (u32, u64) {
        let w = width.clamp(1, 4096);
        let h = height.clamp(1, 4096);
        let unpadded_row = w * 4;
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded_row = unpadded_row.div_ceil(align) * align;
        let needed_staging = u64::from(padded_row) * u64::from(h);

        if self.target_width != w
            || self.target_height != h
            || self.target_texture.is_none()
            || self.output_texture.is_none()
        {
            let tex = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("Desktop Viewport Premul Target"),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
            let sample_bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("Desktop Premul Sample BG"),
                layout: &self.texture_bind_group_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.nearest_sampler),
                    },
                ],
            });
            let out_tex = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("Desktop Viewport Straight Output"),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let out_view = out_tex.create_view(&wgpu::TextureViewDescriptor::default());
            self.target_width = w;
            self.target_height = h;
            self.target_texture = Some(tex);
            self.target_view = Some(view);
            self.target_sample_bind_group = Some(sample_bg);
            self.output_texture = Some(out_tex);
            self.output_view = Some(out_view);
        }

        if self.staging_capacity < needed_staging || self.staging_buffer.is_none() {
            let cap = needed_staging.max(4096);
            self.staging_buffer = Some(self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("Desktop Viewport Staging"),
                size: cap,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            }));
            self.staging_capacity = cap;
        }
        (padded_row, needed_staging)
    }

    #[allow(clippy::too_many_arguments)]
    fn render_rgba(
        &mut self,
        width: u32,
        height: u32,
        center_x: f32,
        center_y: f32,
        scale: f32,
        show_images: bool,
        show_axes: bool,
        batches: &[RenderBatch],
        overlay_batches: &[RenderBatch],
    ) -> Result<(u32, u32, Vec<u8>), String> {
        let w = width.clamp(1, 4096);
        let h = height.clamp(1, 4096);
        let (padded_row, needed_staging) = self.ensure_target(w, h);

        self.scratch_verts.clear();
        self.scratch_indices.clear();
        self.scratch_cmds.clear();

        if show_axes && scale > 0.0 {
            let half_w = w as f32 / (2.0 * scale);
            let half_h = h as f32 / (2.0 * scale);
            let min_x = center_x - half_w;
            let max_x = center_x + half_w;
            let min_y = center_y - half_h;
            let max_y = center_y + half_h;
            let px = 0.5 / scale;
            let rgba = [18, 19, 20, 158];
            let first = self.scratch_indices.len() as u32;
            let verts = &mut self.scratch_verts;
            let indices = &mut self.scratch_indices;
            let mut push_quad = |x0: f32, y0: f32, x1: f32, y1: f32| {
                let Ok(base) = u16::try_from(verts.len()) else {
                    return;
                };
                verts.extend_from_slice(&[
                    GpuVertex {
                        pos: [x0, y0],
                        uv: [0.5, 0.5],
                        rgba,
                    },
                    GpuVertex {
                        pos: [x1, y0],
                        uv: [0.5, 0.5],
                        rgba,
                    },
                    GpuVertex {
                        pos: [x1, y1],
                        uv: [0.5, 0.5],
                        rgba,
                    },
                    GpuVertex {
                        pos: [x0, y1],
                        uv: [0.5, 0.5],
                        rgba,
                    },
                ]);
                indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
            };
            if min_x <= 0.0 && max_x >= 0.0 {
                push_quad(-px, min_y, px, max_y);
            }
            if min_y <= 0.0 && max_y >= 0.0 {
                push_quad(min_x, -px, max_x, px);
            }
            let cnt = self.scratch_indices.len() as u32 - first;
            if cnt > 0 {
                self.scratch_cmds.push(DrawCmd {
                    blend: 0,
                    page: -1,
                    base_vertex: 0,
                    first_index: first,
                    index_count: cnt,
                });
            }
        }

        let mut append_batches = |slice: &[RenderBatch]| {
            let mut cur_base_vertex: usize = 0;
            for batch in slice {
                if batch.vertices.is_empty() || batch.indices.is_empty() {
                    continue;
                }
                let batch_vc = batch.vertices.len();
                if batch_vc > u16::MAX as usize {
                    continue;
                }
                let mut rel_base = self.scratch_verts.len().saturating_sub(cur_base_vertex);
                if rel_base + batch_vc > 60000 {
                    cur_base_vertex = self.scratch_verts.len();
                    rel_base = 0;
                }
                let first = self.scratch_indices.len() as u32;
                for v in &batch.vertices {
                    self.scratch_verts.push(GpuVertex {
                        pos: [v.x, v.y],
                        uv: [v.u, v.v],
                        rgba: pack_color_rgba8(v.color),
                    });
                }
                for &idx in &batch.indices {
                    if (idx as usize) < batch_vc {
                        self.scratch_indices.push((rel_base + idx as usize) as u16);
                    }
                }
                let cnt = self.scratch_indices.len() as u32 - first;
                if cnt > 0 {
                    let blend = batch.blend_mode.clamp(0, 3);
                    let page = batch.page_index;
                    let bv = cur_base_vertex as i32;
                    // Coalesce adjacent draw commands sharing pipeline, texture page, and base_vertex.
                    if let Some(last) = self.scratch_cmds.last_mut() {
                        if last.blend == blend
                            && last.page == page
                            && last.base_vertex == bv
                            && last.first_index + last.index_count == first
                        {
                            last.index_count += cnt;
                            continue;
                        }
                    }
                    self.scratch_cmds.push(DrawCmd {
                        blend,
                        page,
                        base_vertex: bv,
                        first_index: first,
                        index_count: cnt,
                    });
                }
            }
        };

        if show_images {
            append_batches(batches);
        }
        if !overlay_batches.is_empty() {
            append_batches(overlay_batches);
        }

        let uniform = ViewportUniform {
            center_x,
            center_y,
            half_w: w as f32 * 0.5,
            half_h: h as f32 * 0.5,
            scale,
            _pad: [0.0; 3],
        };
        self.queue
            .write_buffer(&self.uniform_buffer, 0, as_bytes(&[uniform]));

        if !self.scratch_verts.is_empty() && !self.scratch_indices.is_empty() {
            let vbytes = as_bytes(&self.scratch_verts);
            if self.vertex_capacity < vbytes.len() || self.vertex_buffer.is_none() {
                let cap = vbytes.len().next_power_of_two().max(4096);
                self.vertex_buffer = Some(self.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("Desktop Vertex Buffer"),
                    size: cap as u64,
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                }));
                self.vertex_capacity = cap;
            }
            let ibytes_raw = as_bytes(&self.scratch_indices);
            let padded_ibytes_len = (ibytes_raw.len() + 3) & !3;
            if self.index_capacity < padded_ibytes_len || self.index_buffer.is_none() {
                let cap = padded_ibytes_len.next_power_of_two().max(2048);
                self.index_buffer = Some(self.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("Desktop Index Buffer"),
                    size: cap as u64,
                    usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                }));
                self.index_capacity = cap;
            }
            if let Some(ref vb) = self.vertex_buffer {
                self.queue.write_buffer(vb, 0, vbytes);
            }
            if let Some(ref ib) = self.index_buffer {
                if ibytes_raw.len() == padded_ibytes_len {
                    self.queue.write_buffer(ib, 0, ibytes_raw);
                } else {
                    self.scratch_index_pad.clear();
                    self.scratch_index_pad.extend_from_slice(ibytes_raw);
                    self.scratch_index_pad.resize(padded_ibytes_len, 0);
                    self.queue.write_buffer(ib, 0, &self.scratch_index_pad);
                }
            }
        }

        let target_view = self.target_view.as_ref().expect("target view");
        let target_sample_bg = self
            .target_sample_bind_group
            .as_ref()
            .expect("target sample bind group");
        let output_tex = self.output_texture.as_ref().expect("output texture");
        let output_view = self.output_view.as_ref().expect("output view");
        let staging = self.staging_buffer.as_ref().expect("staging buffer");

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("Desktop Frame Encoder"),
            });
        // Pass 1: Render Spine batches + axes + GPU overlay geometry (premultiplied alpha)
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Desktop Spine Pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            if !self.scratch_cmds.is_empty() {
                if let (Some(vb), Some(ib)) = (&self.vertex_buffer, &self.index_buffer) {
                    pass.set_vertex_buffer(0, vb.slice(..));
                    pass.set_index_buffer(ib.slice(..), wgpu::IndexFormat::Uint16);
                    pass.set_bind_group(0, &self.uniform_bind_group, &[]);
                    let mut last_pipeline: Option<usize> = None;
                    let mut last_page: Option<i32> = None;
                    for cmd in &self.scratch_cmds {
                        let pipeline_idx = usize::try_from(cmd.blend).unwrap_or(0).min(3);
                        if last_pipeline != Some(pipeline_idx) {
                            pass.set_pipeline(&self.pipelines[pipeline_idx]);
                            last_pipeline = Some(pipeline_idx);
                        }
                        if last_page != Some(cmd.page) {
                            let tex_bg = if cmd.page >= 0 {
                                self.page_bind_groups
                                    .get(cmd.page as usize)
                                    .unwrap_or(&self.fallback_bind_group)
                            } else {
                                &self.fallback_bind_group
                            };
                            pass.set_bind_group(1, tex_bg, &[]);
                            last_page = Some(cmd.page);
                        }
                        pass.draw_indexed(
                            cmd.first_index..(cmd.first_index + cmd.index_count),
                            cmd.base_vertex,
                            0..1,
                        );
                    }
                }
            }
        }

        // Pass 2: Fullscreen GPU un-premultiply pass (offloads ~1M pixel un-premul loop from CPU to GPU)
        {
            let mut up_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Desktop GPU Un-Premultiply Pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: output_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            up_pass.set_pipeline(&self.unpremul_pipeline);
            up_pass.set_bind_group(0, target_sample_bg, &[]);
            up_pass.draw(0..3, 0..1);
        }

        encoder.copy_texture_to_buffer(
            output_tex.as_image_copy(),
            wgpu::ImageCopyBuffer {
                buffer: staging,
                layout: wgpu::ImageDataLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_row),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit(Some(encoder.finish()));

        let slice = staging.slice(0..needed_staging);
        if let Ok(mut slot) = self.map_result.lock() {
            *slot = None;
        }
        let map_slot = Arc::clone(&self.map_result);
        slice.map_async(wgpu::MapMode::Read, move |res| {
            if let Ok(mut slot) = map_slot.lock() {
                *slot = Some(res);
            }
        });
        self.device.poll(wgpu::Maintain::Wait);
        let mapped_res = self
            .map_result
            .lock()
            .map_err(|_| "GPU map lock poisoned".to_owned())?
            .take()
            .ok_or_else(|| "GPU map callback did not complete".to_owned())?;
        mapped_res.map_err(|e| format!("GPU staging map failed: {e}"))?;

        let row_bytes = (w as usize) * 4;
        let total_pixel_bytes = row_bytes * (h as usize);
        let mut out = vec![0u8; 8 + total_pixel_bytes];
        out[0..4].copy_from_slice(&w.to_le_bytes());
        out[4..8].copy_from_slice(&h.to_le_bytes());

        {
            let mapped = slice.get_mapped_range();
            let dst_pixels = &mut out[8..];
            if (padded_row as usize) == row_bytes {
                dst_pixels.copy_from_slice(&mapped[..total_pixel_bytes]);
            } else {
                for y in 0..(h as usize) {
                    let src_start = y * (padded_row as usize);
                    let dst_start = y * row_bytes;
                    dst_pixels[dst_start..dst_start + row_bytes]
                        .copy_from_slice(&mapped[src_start..src_start + row_bytes]);
                }
            }
        }
        staging.unmap();
        let _ = ptr::NonNull::<u8>::dangling();
        Ok((w, h, out))
    }
}

impl DesktopRendererState {
    pub fn init(&mut self, mode: &str) -> Result<DesktopRendererInfo, String> {
        let pref = match mode.trim().to_ascii_lowercase().as_str() {
            "vulkan" => "vulkan",
            "opengl" | "gl" => "opengl",
            _ => "auto",
        };
        if let Some(ref ctx) = self.ctx {
            let match_existing = match pref {
                "vulkan" => ctx.api == DesktopGpuApi::Vulkan,
                "opengl" => ctx.api == DesktopGpuApi::OpenGl,
                _ => true,
            };
            if match_existing && self.mode_preference.as_deref() == Some(pref) {
                return Ok(DesktopRendererInfo {
                    active_backend: ctx.api.as_str().to_owned(),
                    adapter_name: ctx.adapter_name.clone(),
                    driver_info: ctx.driver_info.clone(),
                    device_type: ctx.device_type.clone(),
                    is_hardware_gpu: ctx.is_hardware_gpu,
                    warning: self.last_warning.clone(),
                });
            }
        }

        let order: &[DesktopGpuApi] = match pref {
            "opengl" => &[DesktopGpuApi::OpenGl, DesktopGpuApi::Vulkan],
            _ => &[DesktopGpuApi::Vulkan, DesktopGpuApi::OpenGl],
        };
        let mut errors = Vec::new();
        for &candidate in order {
            match GpuBackendContext::create(candidate) {
                Ok(ctx) => {
                    let warning = if !errors.is_empty() {
                        Some(format!(
                            "{} -> chuyển sang {}.",
                            errors.join(" | "),
                            ctx.api.display_name()
                        ))
                    } else {
                        None
                    };
                    let info = DesktopRendererInfo {
                        active_backend: ctx.api.as_str().to_owned(),
                        adapter_name: ctx.adapter_name.clone(),
                        driver_info: ctx.driver_info.clone(),
                        device_type: ctx.device_type.clone(),
                        is_hardware_gpu: ctx.is_hardware_gpu,
                        warning: warning.clone(),
                    };
                    self.mode_preference = Some(pref.to_owned());
                    self.last_warning = warning;
                    self.ctx = Some(ctx);
                    return Ok(info);
                }
                Err(err) => errors.push(err),
            }
        }
        self.ctx = None;
        Err(format!(
            "Không thể khởi tạo Vulkan hoặc OpenGL: {}",
            errors.join(" | ")
        ))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render_frame(
        &mut self,
        page_paths: &[String],
        width: u32,
        height: u32,
        center_x: f32,
        center_y: f32,
        scale: f32,
        show_images: bool,
        show_axes: bool,
        batches: &[RenderBatch],
    ) -> Result<Vec<u8>, String> {
        self.render_frame_with_overlay(
            page_paths,
            width,
            height,
            center_x,
            center_y,
            scale,
            show_images,
            show_axes,
            batches,
            &[],
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render_frame_with_overlay(
        &mut self,
        page_paths: &[String],
        width: u32,
        height: u32,
        center_x: f32,
        center_y: f32,
        scale: f32,
        show_images: bool,
        show_axes: bool,
        batches: &[RenderBatch],
        overlay_batches: &[RenderBatch],
    ) -> Result<Vec<u8>, String> {
        if self.ctx.is_none() {
            let pref = self
                .mode_preference
                .clone()
                .unwrap_or_else(|| "auto".to_owned());
            self.init(&pref)?;
        }
        let ctx = self
            .ctx
            .as_mut()
            .ok_or_else(|| "Desktop GPU renderer chưa được khởi tạo.".to_owned())?;
        ctx.sync_textures(page_paths)?;
        let (_, _, bytes) = ctx.render_rgba(
            width,
            height,
            center_x,
            center_y,
            scale,
            show_images,
            show_axes,
            batches,
            overlay_batches,
        )?;
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Vertex;

    fn sample_quad_batch() -> RenderBatch {
        RenderBatch {
            page_index: -1,
            blend_mode: 0,
            slot_name: "test".to_owned(),
            attachment_name: "quad".to_owned(),
            is_mesh: false,
            vertices: vec![
                Vertex {
                    x: -20.0,
                    y: 10.0,
                    u: 0.0,
                    v: 0.0,
                    color: 0xff00ff00,
                },
                Vertex {
                    x: 20.0,
                    y: 10.0,
                    u: 1.0,
                    v: 0.0,
                    color: 0xff00ff00,
                },
                Vertex {
                    x: 20.0,
                    y: 30.0,
                    u: 1.0,
                    v: 1.0,
                    color: 0xff00ff00,
                },
                Vertex {
                    x: -20.0,
                    y: 30.0,
                    u: 0.0,
                    v: 1.0,
                    color: 0xff00ff00,
                },
            ],
            indices: vec![0, 1, 2, 0, 2, 3],
        }
    }

    #[test]
    fn vulkan_and_opengl_render_offscreen_quad_top_half() {
        let mut state = DesktopRendererState::default();
        let batch = vec![sample_quad_batch()];
        let mut rendered_modes = 0;

        for mode in ["vulkan", "opengl"] {
            let info = match state.init(mode) {
                Ok(i) => i,
                Err(e)
                    if e.contains("Không tìm thấy adapter hỗ trợ Vulkan")
                        && e.contains("Không tìm thấy adapter hỗ trợ OpenGL") =>
                {
                    eprintln!(
                        "Skipping {mode} offscreen rendering check: this runner has no Vulkan/OpenGL adapter ({e})"
                    );
                    continue;
                }
                Err(e) => panic!("{mode} init failed: {e}"),
            };
            if info.active_backend != mode {
                eprintln!(
                    "Skipping {mode} pixel checks: renderer fell back to {}",
                    info.active_backend
                );
                continue;
            }
            assert_eq!(info.active_backend, mode, "expected {mode}, got {info:?}");
            let bytes = state
                .render_frame(&[], 64, 64, 0.0, 0.0, 1.0, true, true, &batch)
                .expect("render_frame");
            assert_eq!(bytes.len(), 8 + 64 * 64 * 4);
            // Quad is at y in [10, 30] -> upper half (row y in [2..22]) should have non-zero alpha green!
            let mut top_green = 0usize;
            for py in 2..24 {
                for px in 20..44 {
                    let off = 8 + (py * 64 + px) * 4;
                    if bytes[off + 1] > 200 && bytes[off + 3] > 200 {
                        top_green += 1;
                    }
                }
            }
            assert!(
                top_green > 100,
                "{mode} expected green quad in top half, found only {top_green} pixels"
            );

            // Also verify partial alpha un-premultiply LUT & empty transparent skip
            let mut translucent = sample_quad_batch();
            for v in &mut translucent.vertices {
                v.color = 0x8000ff00; // alpha = 128, straight green = 255
            }
            let semi_bytes = state
                .render_frame(&[], 64, 64, 0.0, 0.0, 1.0, true, false, &[translucent])
                .expect("render_frame translucent");
            let mut semi_ok = 0usize;
            for py in 4..20 {
                for px in 22..42 {
                    let off = 8 + (py * 64 + px) * 4;
                    if semi_bytes[off + 1] > 235
                        && semi_bytes[off] < 20
                        && (110..=145).contains(&semi_bytes[off + 3])
                    {
                        semi_ok += 1;
                    }
                }
            }
            assert!(
                semi_ok > 100,
                "{mode} expected unpremultiplied semi-transparent green pixels, got {semi_ok}"
            );
            assert_eq!(&semi_bytes[8..12], &[0, 0, 0, 0]);

            // Verify GPU overlay batch renders alongside main batches in the same pass
            let mut overlay_quad = sample_quad_batch();
            for v in &mut overlay_quad.vertices {
                v.y = -v.y; // bottom half [-30, -10]
                v.color = 0xffff4444; // solid blue-ish/red-ish overlay
            }
            let ov_bytes = state
                .render_frame_with_overlay(
                    &[],
                    64,
                    64,
                    0.0,
                    0.0,
                    1.0,
                    true,
                    false,
                    &batch,
                    &[overlay_quad],
                )
                .expect("render_frame_with_overlay");
            let mut bottom_ov = 0usize;
            for py in 40..62 {
                for px in 20..44 {
                    let off = 8 + (py * 64 + px) * 4;
                    if ov_bytes[off + 2] > 200 && ov_bytes[off + 3] > 200 {
                        bottom_ov += 1;
                    }
                }
            }
            assert!(
                bottom_ov > 100,
                "{mode} expected GPU overlay quad in bottom half, found only {bottom_ov} pixels"
            );
            rendered_modes += 1;
        }
        if rendered_modes == 0 {
            eprintln!("Skipped GPU pixel assertions because no supported adapter is available.");
        }
    }
}
