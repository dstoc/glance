use super::*;
use std::time::{Duration, Instant};

pub(super) struct Background {
    pub(super) layer: Effect,
    pub(super) callback: Option<u32>,
    last_callback: Option<u32>,
    elapsed: Duration,
    presented: Option<Instant>,
    drawn: Option<(u64, Size, u32, f32)>,
}

impl Display {
    pub(super) fn update_backgrounds(&mut self, now: Instant) {
        let (EffectGpu::Ready(gpu), Some(shader), Some((speed, interval))) = (
            &self.gpu,
            &self.background_shader.shader,
            self.background_settings,
        ) else {
            for out in self.outputs.values_mut() {
                out.background = None;
                out.background_closed = false;
            }
            return;
        };
        for (&id, out) in &mut self.outputs {
            if out.background_closed {
                continue;
            }
            let background = out.background.get_or_insert_with(|| Background {
                layer: Effect::new(
                    &self.compositor,
                    &self.layers,
                    &self.queue,
                    &out.proxy,
                    id,
                    Layer::Background,
                    "glance-background",
                ),
                callback: None,
                last_callback: None,
                elapsed: Duration::ZERO,
                presented: None,
                drawn: None,
            });
            let layer = &mut background.layer;
            if layer.frame_pending || !layer.configured() {
                continue;
            }
            if let Some(timestamp) = background.callback.take()
                && let Some(previous) = background.last_callback.replace(timestamp)
                && speed > 0.0
            {
                // Hidden time must not advance the shader. A late callback can
                // advance it by at most one refresh interval.
                let delta = Duration::from_millis(timestamp.wrapping_sub(previous).into());
                background.elapsed += delta.min(out.refresh);
            }
            let layout = (
                self.background_shader.revision,
                layer.size,
                out.scale,
                speed,
            );
            let changed = background.drawn != Some(layout);
            if speed == 0.0 && !changed {
                continue;
            }
            if speed > 0.0 {
                layer.request_frame(&self.queue, id);
            }
            if !changed
                && background
                    .presented
                    .is_some_and(|last| now - last < interval)
            {
                // Arm the next frame without drawing or starting a timer.
                layer.surface.commit();
                continue;
            }
            let mut values = [0.0; 20];
            values[..3].copy_from_slice(&[
                layer.size.0 as f32 * out.scale as f32,
                layer.size.1 as f32 * out.scale as f32,
                (background.elapsed.as_secs_f64() * f64::from(speed)) as f32,
            ]);
            if background.drawn.map(|(_, size, _, _)| size) != Some(layer.size) {
                let region = self.compositor.create_region(&self.queue, ());
                region.add(0, 0, layer.size.0 as i32, layer.size.1 as i32);
                layer.surface.set_opaque_region(Some(&region));
                region.destroy();
            }
            match layer.draw((gpu, &self.connection), shader, out.scale, false, |_| {
                values
            }) {
                Ok(true) => {
                    background.presented = Some(Instant::now());
                    background.drawn = Some(layout);
                    if speed == 0.0 {
                        background.elapsed = Duration::ZERO;
                        background.last_callback = None;
                    }
                }
                Ok(false) => {
                    if !layer.frame_pending {
                        layer.request_frame(&self.queue, id);
                    }
                    layer.surface.commit();
                }
                Err(error) => {
                    eprintln!(
                        "glance: background on {}: {error}",
                        out.name.as_deref().unwrap_or("?")
                    );
                    out.background = None;
                    out.background_closed = true;
                }
            }
        }
    }
}
