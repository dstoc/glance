mod background;
mod effect;

use self::{
    background::Background,
    effect::{Effect, EffectGpu, ShaderFile},
};
use crate::gpu::Gpu;
use std::{
    borrow::Cow, collections::BTreeMap, error::Error, fs::File, io::Write, os::fd::AsFd,
    time::Duration,
};

use calloop::LoopHandle;
use calloop_wayland_source::WaylandSource;
use rustix::fs::{MemfdFlags, memfd_create};
use wayland_client::{
    Connection, Dispatch, QueueHandle, delegate_noop,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_buffer, wl_callback, wl_compositor::WlCompositor, wl_output, wl_region::WlRegion,
        wl_registry, wl_shm, wl_shm_pool::WlShmPool, wl_surface::WlSurface,
    },
};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::{Layer, ZwlrLayerShellV1},
    zwlr_layer_surface_v1::{self as layer, Anchor, KeyboardInteractivity, ZwlrLayerSurfaceV1},
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;
type Size = (u32, u32);

pub struct Display {
    outputs: BTreeMap<u32, Output>,
    gpu: EffectGpu,
    focus_shader: ShaderFile,
    background_shader: ShaderFile,
    background_settings: Option<(f32, Duration)>,
    connection: Connection,
    queue: QueueHandle<Self>,
    compositor: WlCompositor,
    layers: ZwlrLayerShellV1,
    shm: wl_shm::WlShm,
}

struct Output {
    proxy: wl_output::WlOutput,
    name: Option<String>,
    scale: u32,
    refresh: Duration,
    background: Option<Background>,
    background_closed: bool,
    closed: bool,
    panel: Option<Panel>,
    effect: Option<Effect>,
    effect_closed: bool,
}

struct Panel {
    surface: WlSurface,
    role: ZwlrLayerSurfaceV1,
    size: Size,
    configured: bool,
    dirty: bool,
    in_flight: usize,
    frame_pending: bool,
    pixels: Vec<u8>,
    opacity: u8,
}

// ARGB8888 is premultiplied. Fade the color channels along with alpha to
// preserve text antialiasing and transparent edges on any desktop background.
fn with_opacity(pixels: &[u8], opacity: u8) -> Cow<'_, [u8]> {
    match opacity {
        255 => Cow::Borrowed(pixels),
        0 => Cow::Owned(vec![0; pixels.len()]),
        alpha => Cow::Owned(
            pixels
                .iter()
                .map(|&v| ((u16::from(v) * u16::from(alpha) + 127) / 255) as u8)
                .collect(),
        ),
    }
}

impl Panel {
    fn attach(
        &mut self,
        shm: &wl_shm::WlShm,
        queue: &QueueHandle<Display>,
        id: u32,
        scale: u32,
        opacity: u8,
    ) -> Result<()> {
        let scale = i32::try_from(scale)?;
        let width = i32::try_from(i64::from(self.size.0) * i64::from(scale))?;
        let height = i32::try_from(i64::from(self.size.1) * i64::from(scale))?;
        let stride = width.checked_mul(4).ok_or("panel row is too wide")?;
        let len = height
            .checked_mul(stride)
            .filter(|&len| len > 0)
            .ok_or("invalid panel dimensions")?;
        if self.pixels.len() != len as usize {
            return Err("incorrect renderer buffer length".into());
        }

        let mut file = File::from(memfd_create("glance-panel", MemfdFlags::CLOEXEC)?);
        file.write_all(&with_opacity(&self.pixels, opacity))?;
        let pool = shm.create_pool(file.as_fd(), len, queue, ());
        let buffer = pool.create_buffer(
            0,
            width,
            height,
            stride,
            wl_shm::Format::Argb8888,
            queue,
            (id, self.surface.clone()),
        );
        pool.destroy();
        self.surface.set_buffer_scale(scale);
        self.surface.attach(Some(&buffer), 0, 0);
        self.surface
            .damage(0, 0, self.size.0 as i32, self.size.1 as i32);
        self.in_flight += 1;
        self.opacity = opacity;
        Ok(())
    }
}

impl Drop for Panel {
    fn drop(&mut self) {
        self.role.destroy();
        self.surface.destroy();
    }
}

impl Display {
    pub fn connect<S: 'static>(
        handle: &LoopHandle<'_, S>,
        display: fn(&mut S) -> &mut Self,
    ) -> Result<Self> {
        let conn = Connection::connect_to_env()?;
        let (globals, queue) = registry_queue_init::<Self>(&conn)?;
        let qh = queue.handle();
        let mut state = Self {
            connection: conn.clone(),
            gpu: EffectGpu::Starting,
            focus_shader: ShaderFile::default(),
            background_shader: ShaderFile::default(),
            background_settings: None,
            compositor: globals.bind(&qh, 3..=4, ())?,
            layers: globals.bind(&qh, 1..=1, ())?,
            shm: globals.bind(&qh, 1..=1, ())?,
            queue: qh,
            outputs: BTreeMap::new(),
        };
        for global in globals.contents().clone_list() {
            if global.interface == "wl_output" {
                state.add_output(globals.registry(), global.name, global.version);
            }
        }
        handle
            .insert_source(WaylandSource::new(conn, queue), move |_, queue, app| {
                queue.dispatch_pending(display(app))
            })
            .map_err(|e| e.error)?;
        Self::warm_gpu(handle, display)?;
        Ok(state)
    }

    fn add_output(&mut self, registry: &wl_registry::WlRegistry, id: u32, version: u32) {
        // wl_output v4 supplies the connector name used by Stile's subscription.
        if version >= 4 {
            self.outputs.insert(
                id,
                Output {
                    proxy: registry.bind(id, 4, &self.queue, id),
                    name: None,
                    scale: 1,
                    refresh: Duration::from_millis(17),
                    background: None,
                    background_closed: false,
                    closed: false,
                    panel: None,
                    effect: None,
                    effect_closed: false,
                },
            );
        }
    }

    /// Reconcile visibility after dispatch. Only configured, dirty panels call the renderer.
    pub fn update(
        &mut self,
        dirty: bool,
        opacity: u8,
        animating: bool,
        size_for: impl Fn(&str) -> Option<Size>,
        mut render: impl FnMut(&str, u32) -> Result<Vec<u8>>,
    ) -> Result<()> {
        for (&id, output) in &mut self.outputs {
            let Some(name) = &output.name else { continue };
            let Some(size) = size_for(name) else {
                output.panel = None;
                output.closed = false;
                continue;
            };
            if output.closed {
                continue;
            }
            let panel = output.panel.get_or_insert_with(|| {
                let surface = self.compositor.create_surface(&self.queue, ());
                let role = self.layers.get_layer_surface(
                    &surface,
                    Some(&output.proxy),
                    Layer::Overlay,
                    "glance".into(),
                    &self.queue,
                    id,
                );
                role.set_size(size.0, size.1);
                role.set_anchor(Anchor::Bottom | Anchor::Left);
                role.set_margin(0, 0, 12, 12);
                role.set_exclusive_zone(0);
                role.set_keyboard_interactivity(KeyboardInteractivity::None);
                let empty = self.compositor.create_region(&self.queue, ());
                surface.set_input_region(Some(&empty));
                empty.destroy();
                // The compositor must configure a layer before the first buffer is attached.
                surface.commit();
                Panel {
                    surface,
                    role,
                    size,
                    configured: false,
                    dirty: true,
                    in_flight: 0,
                    frame_pending: false,
                    pixels: Vec::new(),
                    opacity: 0,
                }
            });
            if size != panel.size {
                panel.size = size;
                panel.role.set_size(size.0, size.1);
                panel.dirty = true;
            }
            panel.dirty |= dirty;
            if !panel.configured || (animating && panel.frame_pending) || panel.in_flight >= 2 {
                continue;
            }
            if panel.dirty || panel.opacity != opacity {
                if panel.dirty {
                    panel.pixels = render(name, output.scale)?;
                    panel.dirty = false;
                }
                panel.attach(&self.shm, &self.queue, id, output.scale, opacity)?;
            } else if !animating {
                continue;
            }
            if animating {
                // Even if two nearby samples round to the same opacity, request
                // the next frame so the fade keeps advancing.
                panel
                    .surface
                    .frame(&self.queue, (id, panel.surface.clone()));
                panel.frame_pending = true;
            }
            panel.surface.commit();
        }
        Ok(())
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Display {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_registry::Event::Global {
                name,
                interface,
                version,
            } if interface == "wl_output" => {
                state.add_output(registry, name, version);
            }
            wl_registry::Event::GlobalRemove { name } => {
                if let Some(output) = state.outputs.remove(&name) {
                    drop(output.effect);
                    drop(output.background);
                    drop(output.panel);
                    output.proxy.release();
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_output::WlOutput, u32> for Display {
    fn event(
        state: &mut Self,
        _: &wl_output::WlOutput,
        event: wl_output::Event,
        id: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(output) = state.outputs.get_mut(id) else {
            return;
        };
        match event {
            wl_output::Event::Name { name } => output.name = Some(name),
            wl_output::Event::Mode {
                flags: wayland_client::WEnum::Value(flags),
                refresh,
                ..
            } if flags.contains(wl_output::Mode::Current) && refresh > 0 => {
                output.refresh = Duration::from_secs_f64(1000.0 / f64::from(refresh));
            }

            wl_output::Event::Scale { factor } => {
                output.scale = factor.max(1) as u32;
                if let Some(panel) = &mut output.panel {
                    panel.dirty = true;
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwlrLayerSurfaceV1, u32> for Display {
    fn event(
        state: &mut Self,
        role: &ZwlrLayerSurfaceV1,
        event: layer::Event,
        id: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(output) = state.outputs.get_mut(id) else {
            return;
        };
        let background = output
            .background
            .as_mut()
            .filter(|background| &background.layer.role == role);
        let effect = background
            .map(|background| &mut background.layer)
            .or_else(|| output.effect.as_mut().filter(|effect| &effect.role == role));
        if let Some(effect) = effect {
            match event {
                layer::Event::Configure {
                    serial,
                    width,
                    height,
                } => {
                    role.ack_configure(serial);
                    effect.size = (width, height);
                }
                layer::Event::Closed
                    if output
                        .effect
                        .as_ref()
                        .is_some_and(|effect| &effect.role == role) =>
                {
                    output.effect = None;
                    output.effect_closed = true;
                }
                layer::Event::Closed => {
                    output.background = None;
                    output.background_closed = true;
                }
                _ => {}
            }
            return;
        }
        let Some(panel) = output.panel.as_mut().filter(|panel| &panel.role == role) else {
            return;
        };
        match event {
            layer::Event::Configure { serial, .. } => {
                role.ack_configure(serial);
                panel.configured = true;
                panel.dirty = true;
            }
            layer::Event::Closed => {
                output.panel = None;
                output.closed = true;
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_callback::WlCallback, (u32, WlSurface)> for Display {
    fn event(
        state: &mut Self,
        _: &wl_callback::WlCallback,
        event: wl_callback::Event,
        (id, surface): &(u32, WlSurface),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(output) = state.outputs.get_mut(id) else {
            return;
        };
        if let Some(panel) = output.panel.as_mut().filter(|p| &p.surface == surface) {
            panel.frame_pending = false;
        }
        if let Some(effect) = output.effect.as_mut().filter(|e| &e.surface == surface) {
            effect.frame_pending = false;
        }
        if let Some(background) = output
            .background
            .as_mut()
            .filter(|background| &background.layer.surface == surface)
            && let wl_callback::Event::Done { callback_data } = event
        {
            background.layer.frame_pending = false;
            background.callback = Some(callback_data);
        }
    }
}

impl Dispatch<wl_buffer::WlBuffer, (u32, WlSurface)> for Display {
    fn event(
        state: &mut Self,
        buffer: &wl_buffer::WlBuffer,
        event: wl_buffer::Event,
        (id, surface): &(u32, WlSurface),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_buffer::Event::Release = event {
            buffer.destroy();
            if let Some(panel) = state.outputs.get_mut(id).and_then(|o| o.panel.as_mut())
                && &panel.surface == surface
            {
                panel.in_flight -= 1;
            }
        }
    }
}

delegate_noop!(Display: ignore WlCompositor);
delegate_noop!(Display: ignore wl_shm::WlShm);
delegate_noop!(Display: ignore ZwlrLayerShellV1);
delegate_noop!(Display: ignore WlShmPool);
delegate_noop!(Display: ignore WlRegion);
delegate_noop!(Display: ignore WlSurface);

#[cfg(test)]
#[path = "../tests/display/opacity.rs"]
mod tests;
