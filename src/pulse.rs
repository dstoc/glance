use std::time::{Duration, Instant};

const PULSE: Duration = Duration::from_millis(300);
const TAIL: Duration = Duration::from_millis(40);

/// The window rectangle in logical coordinates relative to its output.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FocusTarget {
    pub output: String,
    pub rect: Rect,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    pub rect: Rect,
    /// Position on the shader's 300 ms timeline, normalized to [0, 1].
    pub age: f32,
    /// Opacity multiplier for retiring a wave from its sampled brightness.
    pub gain: f32,
}

struct Wave {
    target: FocusTarget,
    started: Instant,
}

impl Wave {
    fn sample(&self, now: Instant) -> Sample {
        Sample {
            rect: self.target.rect,
            age: now.duration_since(self.started).as_secs_f32() / PULSE.as_secs_f32(),
            gain: 1.0,
        }
    }
}

struct Tail {
    output: String,
    frozen: Sample,
    expires: Instant,
}

#[derive(Default)]
pub struct Pulses {
    active: Option<Wave>,
    tail: Option<Tail>,
}

impl Pulses {
    pub fn start(&mut self, target: FocusTarget, now: Instant) {
        if self.active.is_some() {
            self.retire(now);
        }
        self.active = Some(Wave {
            target,
            started: now,
        });
    }

    /// Stop outward travel as soon as focus changes, even while the next geometry is pending.
    pub fn retire(&mut self, now: Instant) {
        self.tail = self
            .active
            .take()
            .filter(|w| now < w.started + PULSE)
            .map(|w| Tail {
                frozen: w.sample(now),
                output: w.target.output,
                expires: now + TAIL,
            });
    }

    /// Drop effects tied to a disconnected or disabled output.
    pub fn retain_outputs(&mut self, enabled: impl Fn(&str) -> bool) {
        if self
            .active
            .as_ref()
            .is_some_and(|w| !enabled(&w.target.output))
        {
            self.active = None;
        }
        if self.tail.as_ref().is_some_and(|t| !enabled(&t.output)) {
            self.tail = None;
        }
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn samples(&self, output: &str, now: Instant) -> [Option<Sample>; 2] {
        let tail = self
            .tail
            .as_ref()
            .filter(|t| t.output == output && now < t.expires)
            .map(|t| Sample {
                gain: (t.expires - now).as_secs_f32() / TAIL.as_secs_f32(),
                ..t.frozen
            });
        let active = self
            .active
            .as_ref()
            .filter(|w| w.target.output == output && now < w.started + PULSE)
            .map(|w| w.sample(now));
        [tail, active]
    }

    /// Wake to remove expired surfaces even when a compositor withholds frame callbacks.
    pub fn deadline(&self, now: Instant) -> Option<Instant> {
        [
            self.active.as_ref().map(|w| w.started + PULSE),
            self.tail.as_ref().map(|t| t.expires),
        ]
        .into_iter()
        .flatten()
        .filter(|t| *t > now)
        .min()
    }
}

#[cfg(test)]
#[path = "../tests/pulse/timeline.rs"]
mod tests;
