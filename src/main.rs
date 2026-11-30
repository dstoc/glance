mod fade;

use calloop::{EventLoop, channel};
use fade::Fade;
use glance::{
    display::Display,
    metrics::{self, Collectors, Metrics, Update},
    render,
    stile::{self, Desktop},
};
use std::{
    collections::BTreeMap,
    error::Error,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

enum Event {
    Desktop(Desktop),
    Metric(u64, Update),
}

struct App {
    display: Display,
    fade: Fade,
    panels: BTreeMap<String, Vec<(u32, bool)>>,
    metrics: Metrics,
    clock: (String, String),
    next_minute: Option<Instant>,
    collectors: Collectors,
    generation: u64,
    dirty: bool,
}

impl App {
    fn event(&mut self, event: Event) {
        match event {
            Event::Desktop(state) => self.desktop(state, Instant::now()),
            Event::Metric(generation, update)
                if generation == self.generation && self.fade.visible() =>
            {
                update.apply(&mut self.metrics);
                self.dirty = true;
            }
            Event::Metric(..) => {}
        }
    }

    fn desktop(&mut self, state: Desktop, now: Instant) {
        let panels = state.panels();
        let permitted = state.allows_overlay() && !panels.is_empty();
        let show = state.visible() && permitted;

        if show != self.fade.visible() {
            if show {
                if self.fade.deadline(now).is_none() {
                    // Keep the last known panel height until the new battery reading arrives.
                    self.metrics = Metrics {
                        battery: self.metrics.battery,
                        ..Metrics::default()
                    };
                }
                self.generation += 1;
                self.collectors.refresh(self.generation);
                self.update_clock();
            } else {
                self.collectors.hide();
                self.next_minute = None;
            }
            self.fade.set_visible(show, now);
        }

        if !permitted {
            // A lock, passthrough or subscription loss clears even an in-progress fade.
            self.fade = Fade::default();
            self.panels.clear();
        } else if show {
            if self.panels != panels {
                self.panels = panels;
                self.dirty = true;
            }
        } else {
            // Freeze the last visible contents on release, but drop removed outputs.
            self.panels.retain(|name, _| panels.contains_key(name));
        }
    }

    fn update_clock(&mut self) {
        self.clock = metrics::clock();
        let since_epoch = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        let into_minute = Duration::new(since_epoch.as_secs() % 60, since_epoch.subsec_nanos());
        self.next_minute = Some(Instant::now() + (Duration::from_secs(60) - into_minute));
        self.dirty = true;
    }

    fn draw(&mut self, now: Instant) -> Result<(), Box<dyn Error>> {
        let animating = self.fade.deadline(now).is_some();
        if !animating && !self.fade.visible() {
            self.panels.clear();
        }
        self.display.update(
            std::mem::take(&mut self.dirty),
            self.fade.opacity(now),
            animating,
            |name| {
                self.panels
                    .get(name)
                    .map(|ws| render::size(ws, self.metrics.battery.is_some()))
            },
            |name, scale| {
                render::pixels(
                    &self.panels[name],
                    &self.metrics,
                    &self.clock.0,
                    &self.clock.1,
                    scale,
                )
            },
        )
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    let mut events = EventLoop::<App>::try_new()?;
    let handle = events.handle();
    let display = Display::connect(&handle, |app| &mut app.display)?;
    let (tx, rx) = channel::channel();
    handle
        .insert_source(rx, |event, _, app| {
            if let channel::Event::Msg(message) = event {
                app.event(message);
            }
        })
        .map_err(|e| e.error)?;
    let updates = tx.clone();
    let collectors = Collectors::new(move |generation, update| {
        let _ = updates.send(Event::Metric(generation, update));
    });
    let _subscription = stile::subscribe(move |state| tx.send(Event::Desktop(state)).is_ok());
    let mut app = App {
        display,
        fade: Fade::default(),
        collectors,
        panels: BTreeMap::new(),
        metrics: Metrics::default(),
        clock: Default::default(),
        next_minute: None,
        generation: 0,
        dirty: false,
    };
    loop {
        let now = Instant::now();
        if app.next_minute.is_some_and(|t| now >= t) {
            app.update_clock();
        }
        app.draw(now)?;
        // Frame callbacks wake the loop during a fade. Its deadline also fires
        // when an obscured output receives no callbacks.
        let next = app
            .next_minute
            .into_iter()
            .chain(app.fade.deadline(now))
            .min();
        let timeout = next.map(|t| t.saturating_duration_since(Instant::now()));
        events.dispatch(timeout, &mut app)?;
    }
}

fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("glance: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}
