use std::{collections::BTreeMap, error::Error, fs::File, io::Write, os::fd::AsFd};

use calloop::LoopHandle;
use calloop_wayland_source::WaylandSource;
use rustix::fs::{MemfdFlags, memfd_create};
use wayland_client::{
    Connection, Dispatch, QueueHandle, delegate_noop,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_buffer, wl_compositor::WlCompositor, wl_output, wl_region::WlRegion, wl_registry,
        wl_shm, wl_shm_pool::WlShmPool, wl_surface::WlSurface,
    },
};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::{Layer, ZwlrLayerShellV1},
    zwlr_layer_surface_v1::{self as layer, Anchor, KeyboardInteractivity, ZwlrLayerSurfaceV1},
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;
type Size = (u32, u32);

pub struct Display {
    queue: QueueHandle<Self>,
    compositor: WlCompositor,
    layers: ZwlrLayerShellV1,
    shm: wl_shm::WlShm,
    outputs: BTreeMap<u32, Output>,
}

struct Output {
    proxy: wl_output::WlOutput,
    name: Option<String>,
    scale: u32,
    closed: bool,
    panel: Option<Panel>,
}

struct Panel {
    surface: WlSurface,
    role: ZwlrLayerSurfaceV1,
    size: Size,
    configured: bool,
    dirty: bool,
    in_flight: usize,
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
                    closed: false,
                    panel: None,
                },
            );
        }
    }

    /// Reconcile visibility after dispatch. Only configured, dirty panels call the renderer.
    pub fn update(
        &mut self,
        dirty: bool,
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
                }
            });
            if size != panel.size {
                panel.size = size;
                panel.role.set_size(size.0, size.1);
                panel.dirty = true;
            }
            panel.dirty |= dirty;
            if !panel.configured || !panel.dirty || panel.in_flight >= 2 {
                continue;
            }
            let scale = i32::try_from(output.scale)?;
            let width = i32::try_from(i64::from(size.0) * i64::from(scale))?;
            let height = i32::try_from(i64::from(size.1) * i64::from(scale))?;
            let stride = width.checked_mul(4).ok_or("panel row is too wide")?;
            let len = height
                .checked_mul(stride)
                .filter(|&len| len > 0)
                .ok_or("invalid panel dimensions")?;
            let pixels = render(name, output.scale)?;
            if pixels.len() != len as usize {
                return Err("incorrect renderer buffer length".into());
            }

            let mut file = File::from(memfd_create("glance-panel", MemfdFlags::CLOEXEC)?);
            file.write_all(&pixels)?;
            let pool = self.shm.create_pool(file.as_fd(), len, &self.queue, ());
            let buffer = pool.create_buffer(
                0,
                width,
                height,
                stride,
                wl_shm::Format::Argb8888,
                &self.queue,
                (id, panel.surface.clone()),
            );
            pool.destroy();
            panel.surface.set_buffer_scale(scale);
            panel.surface.attach(Some(&buffer), 0, 0);
            panel.surface.damage(0, 0, size.0 as i32, size.1 as i32);
            panel.surface.commit();
            panel.in_flight += 1;
            panel.dirty = false;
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
