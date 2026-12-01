use std::time::{Duration, Instant};

pub const DEFAULT_DURATION: Duration = Duration::from_millis(300);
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
    /// Position on the shader's active timeline, normalized to [0, 1].
    pub age: f32,
    /// Opacity multiplier for retiring a wave from its sampled brightness.
    pub gain: f32,
}

struct Wave {
    target: FocusTarget,
    started: Instant,
    duration: Duration,
}

impl Wave {
    fn sample(&self, now: Instant) -> Sample {
        Sample {
            rect: self.target.rect,
            age: now.duration_since(self.started).as_secs_f32() / self.duration.as_secs_f32(),
            gain: 1.0,
        }
    }
}

struct Tail {
    output: String,
    frozen: Sample,
    expires: Instant,
}

pub struct Pulses {
    duration: Duration,
    active: Option<Wave>,
    tail: Option<Tail>,
}

impl Default for Pulses {
    fn default() -> Self {
        Self {
            duration: DEFAULT_DURATION,
            active: None,
            tail: None,
        }
    }
}

impl Pulses {
    pub fn set_duration(&mut self, duration: Duration) {
        self.duration = duration;
    }

    pub fn start(&mut self, target: FocusTarget, now: Instant) {
        if self.active.is_some() {
            self.retire(now);
        }
        self.active = Some(Wave {
            target,
            started: now,
            duration: self.duration,
        });
    }

    /// Fade from the current brightness while the next focus geometry is pending.
    pub fn retire(&mut self, now: Instant) {
        self.tail = self
            .active
            .take()
            .filter(|w| now.duration_since(w.started) < w.duration)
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
        self.active = None;
        self.tail = None;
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
            .filter(|w| w.target.output == output && now.duration_since(w.started) < w.duration)
            .map(|w| w.sample(now));
        [tail, active]
    }

    /// Wake to remove expired surfaces even when a compositor withholds frame callbacks.
    pub fn deadline(&self, now: Instant) -> Option<Instant> {
        [
            self.active
                .as_ref()
                .and_then(|w| w.started.checked_add(w.duration)),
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
