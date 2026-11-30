use calloop::{EventLoop, channel};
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
            Event::Desktop(state) => {
                let panels = if state.visible() {
                    state.panels()
                } else {
                    BTreeMap::new()
                };
                if panels == self.panels {
                    return;
                }
                if self.panels.is_empty() && !panels.is_empty() {
                    self.generation += 1;
                    self.collectors.refresh(self.generation);
                    self.update_clock();
                } else if panels.is_empty() {
                    self.collectors.hide();
                    self.next_minute = None;
                    // Keep the battery row at its last known height until the next probe.
                    self.metrics = Metrics {
                        battery: self.metrics.battery,
                        ..Metrics::default()
                    };
                }
                self.panels = panels;
                self.dirty = true;
            }
            Event::Metric(generation, update)
                if generation == self.generation && !self.panels.is_empty() =>
            {
                update.apply(&mut self.metrics);
                self.dirty = true;
            }
            Event::Metric(..) => {}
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

    fn draw(&mut self) -> Result<(), Box<dyn Error>> {
        self.display.update(
            std::mem::take(&mut self.dirty),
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
        collectors,
        panels: BTreeMap::new(),
        metrics: Metrics::default(),
        clock: Default::default(),
        next_minute: None,
        generation: 0,
        dirty: false,
    };
    loop {
        let timeout = app
            .next_minute
            .map(|t| t.saturating_duration_since(Instant::now()));
        events.dispatch(timeout, &mut app)?;
        if app.next_minute.is_some_and(|t| Instant::now() >= t) {
            app.update_clock();
        }
        app.draw()?;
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
