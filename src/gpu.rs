//! GPU resources shared by both shader effects.
use crate::pulse::Sample;
use raw_window_handle::{
    RawDisplayHandle, RawWindowHandle, WaylandDisplayHandle, WaylandWindowHandle,
};
use std::{
    ptr::NonNull,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use wayland_client::{Connection, Proxy, protocol::wl_surface::WlSurface};
use wgpu::{CompositeAlphaMode, CurrentSurfaceTexture, TextureFormat};

pub(crate) struct Gpu {
    instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
    vertex: wgpu::ShaderModule,
    pub(crate) builtin_focus: Shader,
    uniform: wgpu::Buffer,
    group: wgpu::BindGroup,
    layout: wgpu::PipelineLayout,
    failed: Arc<AtomicBool>,
}

const FOCUS: &str = include_str!("focus-pulse.wgsl");
const BACKGROUND: &str = include_str!("background.wgsl");
const FORMATS: [TextureFormat; 2] = [TextureFormat::Bgra8Unorm, TextureFormat::Rgba8Unorm];

pub(crate) struct Shader([wgpu::RenderPipeline; 2]);

pub(crate) struct Target {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    // Keep the native connection alive until the GPU has released its presentation surface.
    _connection: Connection,
}

impl Gpu {
    pub(crate) fn new() -> Result<Self, String> {
        let instance = wgpu::Instance::default();
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            ..Default::default()
        }))
        .map_err(|e| e.to_string())?;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
            ..Default::default()
        }))
        .map_err(|e| e.to_string())?;
        let failed = Arc::new(AtomicBool::new(false));
        let flag = failed.clone();
        device.on_uncaptured_error(Arc::new(move |error| {
            if !flag.swap(true, Ordering::Relaxed) {
                eprintln!("glance: GPU: {error}");
            }
        }));
        let flag = failed.clone();
        device.set_device_lost_callback(move |_, _| flag.store(true, Ordering::Relaxed));
        let vertex = device.create_shader_module(wgpu::include_wgsl!("fullscreen.wgsl"));
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("shader uniforms"),
            size: 80,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new(80),
                },
                count: None,
            }],
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &group_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            }],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&group_layout)],
            immediate_size: 0,
        });
        let builtin_focus = Self::compile(&device, &layout, &vertex, FOCUS, "focus pulse")?;
        Ok(Self {
            instance,
            adapter,
            device,
            queue,
            vertex,
            builtin_focus,
            uniform,
            group,
            layout,
            failed,
        })
    }

    pub(crate) fn focus_shader(&self, source: &str) -> Result<Shader, String> {
        Self::compile(
            &self.device,
            &self.layout,
            &self.vertex,
            source,
            "focus pulse",
        )
    }

    pub(crate) fn background_shader(&self, source: &str) -> Result<Shader, String> {
        Self::compile(
            &self.device,
            &self.layout,
            &self.vertex,
            &format!("{BACKGROUND}\n{source}"),
            "background",
        )
    }

    fn compile(
        device: &wgpu::Device,
        layout: &wgpu::PipelineLayout,
        vertex: &wgpu::ShaderModule,
        source: &str,
        label: &str,
    ) -> Result<Shader, String> {
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let fragment = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some(label),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        let pipelines = FORMATS.map(|format| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module: vertex,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &fragment,
                    entry_point: Some("fs_main"),
                    compilation_options: Default::default(),
                    targets: &[Some(format.into())],
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        });
        match pollster::block_on(scope.pop()) {
            Some(error) => Err(error.to_string()),
            None => Ok(Shader(pipelines)),
        }
    }

    /// # Safety
    /// The caller must keep the native wl_surface alive (without calling destroy) until the
    /// returned Target is dropped. Target owns a clone of the native display connection.
    pub(crate) unsafe fn target(
        &self,
        conn: &Connection,
        wl: &WlSurface,
        transparent: bool,
    ) -> Result<Target, String> {
        let display = NonNull::new(conn.backend().display_ptr().cast()).ok_or("null display")?;
        let window = NonNull::new(wl.id().as_ptr().cast()).ok_or("null surface")?;
        let raw = wgpu::SurfaceTargetUnsafe::RawHandle {
            raw_display_handle: Some(RawDisplayHandle::Wayland(WaylandDisplayHandle::new(
                display,
            ))),
            raw_window_handle: RawWindowHandle::Wayland(WaylandWindowHandle::new(window)),
        };
        // SAFETY: wl and conn are the live Wayland objects backing this layer. The
        // caller guarantees destruction order and Target retains the connection.
        let surface =
            unsafe { self.instance.create_surface_unsafe(raw) }.map_err(|e| e.to_string())?;
        let mut config = surface
            .get_default_config(&self.adapter, 1, 1)
            .ok_or("GPU cannot present to this output")?;
        let caps = surface.get_capabilities(&self.adapter);
        if transparent {
            config.alpha_mode = [
                CompositeAlphaMode::PreMultiplied,
                CompositeAlphaMode::PostMultiplied,
            ]
            .into_iter()
            .find(|mode| caps.alpha_modes.contains(mode))
            .ok_or("surface lacks transparent presentation")?;
        }
        config.format = FORMATS
            .into_iter()
            .find(|f| caps.formats.contains(f))
            .ok_or("no compatible RGBA format")?;
        config.width = 0; // Configure on the first sized frame.
        Ok(Target {
            surface,
            config,
            _connection: conn.clone(),
        })
    }

    pub(crate) fn draw(
        &self,
        target: &mut Target,
        size: (u32, u32),
        scale: u32,
        shader: &Shader,
        frame_values: impl FnOnce(bool) -> [f32; 20],
    ) -> Result<bool, String> {
        if self.failed.load(Ordering::Relaxed) {
            return Err("GPU unavailable".into());
        }
        let limit = self.device.limits().max_texture_dimension_2d;
        let dim = |logical: u32| {
            logical
                .checked_mul(scale)
                .filter(|&v| v > 0 && v <= limit)
                .ok_or("unsupported output dimensions")
        };
        let (w, h) = (dim(size.0)?, dim(size.1)?);
        if (target.config.width, target.config.height) != (w, h) {
            target.config.width = w;
            target.config.height = h;
            target.surface.configure(&self.device, &target.config);
        }
        let frame = match target.surface.get_current_texture() {
            CurrentSurfaceTexture::Success(frame) | CurrentSurfaceTexture::Suboptimal(frame) => {
                frame
            }
            CurrentSurfaceTexture::Timeout | CurrentSurfaceTexture::Occluded => return Ok(false),
            CurrentSurfaceTexture::Outdated | CurrentSurfaceTexture::Lost => {
                target.config.width = 0;
                return Ok(false);
            }
            CurrentSurfaceTexture::Validation => {
                return Err("could not acquire shader surface".into());
            }
        };
        let view = frame.texture.create_view(&Default::default());
        self.render(
            &view,
            target.config.format,
            shader,
            frame_values(target.config.alpha_mode == CompositeAlphaMode::PostMultiplied),
        );
        frame.present();
        Ok(true)
    }

    pub(crate) fn focus_values(
        size: (u32, u32),
        scale: u32,
        samples: [Option<Sample>; 2],
        straight_alpha: bool,
    ) -> [f32; 20] {
        let mut values = [0.0; 20];
        values[..4].copy_from_slice(&[
            size.0 as f32,
            size.1 as f32,
            scale as f32,
            f32::from(straight_alpha),
        ]);
        for (slot, sample) in values[4..].as_chunks_mut::<8>().0.iter_mut().zip(samples) {
            if let Some(s) = sample {
                let r = s.rect;
                slot[..6].copy_from_slice(&[
                    r.x as f32,
                    r.y as f32,
                    r.width as f32,
                    r.height as f32,
                    s.age,
                    s.gain,
                ]);
            }
        }
        values
    }

    fn render(
        &self,
        view: &wgpu::TextureView,
        format: TextureFormat,
        shader: &Shader,
        values: [f32; 20],
    ) {
        self.queue.write_buffer(
            &self.uniform,
            0,
            values.map(f32::to_ne_bytes).as_flattened(),
        );
        let mut encoder = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Glance shader"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&shader.0[usize::from(format == TextureFormat::Rgba8Unorm)]);
            pass.set_bind_group(0, &self.group, &[]);
            pass.draw(0..3, 0..1);
        }
        self.queue.submit([encoder.finish()]);
    }
}

#[cfg(test)]
#[path = "../tests/gpu/pulse.rs"]
mod tests;
