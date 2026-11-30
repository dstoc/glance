use super::*;
use crate::{gpu::Target, pulse::Pulses};
use calloop::channel;
use std::{thread, time::Instant};

pub(super) enum EffectGpu {
    Starting,
    Ready(Gpu),
    Unavailable,
}

pub(super) struct Effect {
    pub(super) surface: WlSurface,
    pub(super) role: ZwlrLayerSurfaceV1,
    pub(super) size: Size,
    pub(super) frame_pending: bool,
    target: Option<Target>,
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
                    channel::Event::Msg(Ok(gpu)) => state.gpu = EffectGpu::Ready(gpu),
                    channel::Event::Msg(Err(e)) => {
                        eprintln!("glance: focus pulse unavailable: {e}");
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

    pub fn update_effects(&mut self, pulses: &Pulses, now: Instant) {
        let EffectGpu::Ready(gpu) = &self.gpu else {
            return;
        };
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
                let surface = self.compositor.create_surface(&self.queue, ());
                let role = self.layers.get_layer_surface(
                    &surface,
                    Some(&out.proxy),
                    Layer::Overlay,
                    "glance-focus".into(),
                    &self.queue,
                    id,
                );
                role.set_size(0, 0);
                role.set_anchor(Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right);
                // Ignore reserved desktop space so shader coordinates cover the whole output.
                role.set_exclusive_zone(-1);
                role.set_keyboard_interactivity(KeyboardInteractivity::None);
                let empty = self.compositor.create_region(&self.queue, ());
                surface.set_input_region(Some(&empty));
                empty.destroy();
                surface.commit();
                Effect {
                    surface,
                    role,
                    size: (0, 0),
                    frame_pending: false,
                    target: None,
                }
            });
            if effect.frame_pending || effect.size.0 == 0 || effect.size.1 == 0 {
                continue;
            }
            let draw = (|| {
                if effect.target.is_none() {
                    // SAFETY: Effect::drop releases the target before destroying this surface.
                    effect.target = Some(unsafe { gpu.target(&self.connection, &effect.surface) }?);
                }
                effect.surface.set_buffer_scale(out.scale as i32);
                // Queue the callback before wgpu presents and commits the native surface.
                effect
                    .surface
                    .frame(&self.queue, (id, effect.surface.clone()));
                effect.frame_pending = true;
                gpu.draw(
                    effect.target.as_mut().unwrap(),
                    effect.size,
                    out.scale,
                    waves,
                )
            })();
            match draw {
                Ok(true) => {}
                Ok(false) => effect.surface.commit(),
                Err(e) => {
                    eprintln!("glance: focus pulse on {name}: {e}");
                    // Unrecoverable presentation failure. Retire all effect surfaces
                    // and let the independent shared-memory status panels continue.
                    for output in self.outputs.values_mut() {
                        output.effect = None;
                    }
                    self.gpu = EffectGpu::Unavailable;
                    return;
                }
            }
        }
    }
}
