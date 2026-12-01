use super::*;
use crate::{
    gpu::{Shader, Target},
    pulse::Pulses,
};
use calloop::channel;
use std::{
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

pub(super) enum EffectGpu {
    Starting,
    Ready(Box<Gpu>),
    Unavailable,
}

#[derive(Default)]
pub(super) struct ShaderFile {
    source: Option<(PathBuf, std::result::Result<String, String>)>,
    dirty: bool,
    pub(super) shader: Option<Shader>,
    pub(super) revision: u64,
}

impl ShaderFile {
    fn read(&mut self, path: Option<&Path>) {
        let source = path.map(|path| {
            (
                path.to_owned(),
                std::fs::read_to_string(path).map_err(|error| error.to_string()),
            )
        });
        if source != self.source {
            self.source = source;
            self.dirty = true;
        }
    }

    fn compile(&mut self, compile: impl FnOnce(&str) -> std::result::Result<Shader, String>) {
        if !std::mem::take(&mut self.dirty) {
            return;
        }
        self.shader = match &self.source {
            None => None,
            Some((path, source)) => {
                match source.as_deref().map_err(Clone::clone).and_then(compile) {
                    Ok(shader) => Some(shader),
                    Err(error) => {
                        eprintln!("glance: {}: {error}", path.display());
                        return;
                    }
                }
            }
        };
        self.revision = self.revision.wrapping_add(1);
    }
}

pub(super) struct Effect {
    pub(super) surface: WlSurface,
    pub(super) role: ZwlrLayerSurfaceV1,
    pub(super) size: Size,
    pub(super) frame_pending: bool,
    target: Option<Target>,
}

impl Effect {
    pub(super) fn new(
        compositor: &WlCompositor,
        layers: &ZwlrLayerShellV1,
        queue: &QueueHandle<Display>,
        proxy: &wl_output::WlOutput,
        id: u32,
        layer: Layer,
        name: &str,
    ) -> Self {
        let surface = compositor.create_surface(queue, ());
        let role = layers.get_layer_surface(&surface, Some(proxy), layer, name.into(), queue, id);
        role.set_size(0, 0);
        role.set_anchor(Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right);
        role.set_exclusive_zone(-1);
        role.set_keyboard_interactivity(KeyboardInteractivity::None);
        let empty = compositor.create_region(queue, ());
        surface.set_input_region(Some(&empty));
        empty.destroy();
        surface.commit();
        Self {
            surface,
            role,
            size: (0, 0),
            frame_pending: false,
            target: None,
        }
    }

    pub(super) fn configured(&self) -> bool {
        self.size.0 > 0 && self.size.1 > 0
    }

    pub(super) fn request_frame(&mut self, queue: &QueueHandle<Display>, id: u32) {
        self.surface.frame(queue, (id, self.surface.clone()));
        self.frame_pending = true;
    }

    pub(super) fn draw(
        &mut self,
        context: (&Gpu, &Connection),
        shader: &Shader,
        scale: u32,
        transparent: bool,
        values: impl FnOnce(bool) -> [f32; 20],
    ) -> std::result::Result<bool, String> {
        let (gpu, connection) = context;
        if self.target.is_none() {
            // SAFETY: Effect::drop releases the target before destroying the native surface.
            self.target = Some(unsafe { gpu.target(connection, &self.surface, transparent) }?);
        }
        self.surface.set_buffer_scale(scale as i32);
        gpu.draw(
            self.target.as_mut().unwrap(),
            self.size,
            scale,
            shader,
            values,
        )
    }
}

impl Drop for Effect {
    fn drop(&mut self) {
        // Release the GPU swapchain while its native wl_surface is still valid.
        drop(self.target.take());
        self.role.destroy();
        self.surface.destroy();
    }
}

impl Display {
    pub(super) fn warm_gpu<S: 'static>(
        handle: &LoopHandle<'_, S>,
        display: fn(&mut S) -> &mut Self,
    ) -> Result<()> {
        let (send, ready) = channel::channel();
        handle
            .insert_source(ready, move |msg, _, app| {
                let state = display(app);
                match msg {
                    channel::Event::Msg(Ok(gpu)) => state.gpu = EffectGpu::Ready(Box::new(gpu)),
                    channel::Event::Msg(Err(e)) => {
                        eprintln!("glance: shader effects unavailable: {e}");
                        state.gpu = EffectGpu::Unavailable;
                    }
                    channel::Event::Closed if matches!(state.gpu, EffectGpu::Starting) => {
                        state.gpu = EffectGpu::Unavailable;
                    }
                    channel::Event::Closed => {}
                }
            })
            .map_err(|e| e.error)?;
        thread::spawn(move || {
            let _ = send.send(Gpu::new());
        });
        Ok(())
    }

    pub fn effects_available(&self) -> bool {
        !matches!(self.gpu, EffectGpu::Unavailable)
    }

    pub fn configure_effects(
        &mut self,
        focus: Option<&Path>,
        background: Option<(&Path, f32, Duration)>,
    ) {
        self.focus_shader.read(focus);
        self.background_shader
            .read(background.map(|(path, ..)| path));
        self.background_settings = background.map(|(_, speed, interval)| (speed, interval));
    }

    pub fn update_effects(&mut self, pulses: &Pulses, now: Instant) {
        let EffectGpu::Ready(gpu) = &self.gpu else {
            return;
        };
        self.focus_shader.compile(|source| gpu.focus_shader(source));
        self.background_shader
            .compile(|source| gpu.background_shader(source));

        for (&id, out) in &mut self.outputs {
            let Some(name) = &out.name else { continue };
            let waves = pulses.samples(name, now);
            if waves.iter().all(Option::is_none) {
                out.effect = None;
                out.effect_closed = false;
                continue;
            }
            if out.effect_closed {
                continue;
            }
            let effect = out.effect.get_or_insert_with(|| {
                Effect::new(
                    &self.compositor,
                    &self.layers,
                    &self.queue,
                    &out.proxy,
                    id,
                    Layer::Overlay,
                    "glance-focus",
                )
            });
            if effect.frame_pending || !effect.configured() {
                continue;
            }
            effect.request_frame(&self.queue, id);
            let size = effect.size;
            let shader = self
                .focus_shader
                .shader
                .as_ref()
                .unwrap_or(&gpu.builtin_focus);
            match effect.draw((gpu, &self.connection), shader, out.scale, true, |alpha| {
                Gpu::focus_values(size, out.scale, waves, alpha)
            }) {
                Ok(true) => {}
                Ok(false) => effect.surface.commit(),
                Err(e) => {
                    eprintln!("glance: focus pulse on {name}: {e}");
                    out.effect = None;
                    out.effect_closed = true;
                }
            }
        }

        self.update_backgrounds(now);
    }
}
