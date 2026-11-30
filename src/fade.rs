use std::time::{Duration, Instant};

const DURATION: Duration = Duration::from_millis(200);

#[derive(Default)]
pub(crate) struct Fade {
    visible: bool,
    end: Option<Instant>,
}

impl Fade {
    pub(crate) fn visible(&self) -> bool {
        self.visible
    }

    pub(crate) fn deadline(&self, now: Instant) -> Option<Instant> {
        self.end.filter(|end| *end > now)
    }

    fn remaining(&self, now: Instant) -> Duration {
        self.end
            .map_or(Duration::ZERO, |end| end.saturating_duration_since(now))
    }

    pub(crate) fn set_visible(&mut self, visible: bool, now: Instant) {
        if visible != self.visible {
            // Reversing retraces only the part of the timeline already traveled.
            let travel = DURATION - self.remaining(now);
            self.end = Some(now + travel);
            self.visible = visible;
        }
    }

    pub(crate) fn opacity(&self, now: Instant) -> u8 {
        let remaining = self.remaining(now).as_secs_f64() / DURATION.as_secs_f64();
        // Cubic ease-out from hidden to visible; playing it backward eases in.
        let distance_from_visible = if self.visible {
            remaining
        } else {
            1.0 - remaining
        };
        (255.0 * (1.0 - distance_from_visible.powi(3))).round() as u8
    }
}

#[cfg(test)]
#[path = "../tests/fade/timeline.rs"]
mod tests;
