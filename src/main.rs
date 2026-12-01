mod config;
mod fade;

use calloop::{EventLoop, channel};
use fade::Fade;
use glance::{
    display::Display,
    metrics::{self, Collectors, Metrics, Update},
    pulse::{FocusTarget, Pulses},
    render,
    stile::{self, Desktop, FocusGeometry, FocusLookup},
};
use std::{
    collections::BTreeMap,
    error::Error,
    path::PathBuf,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

enum Event {
    Desktop(Desktop),
    Metric(u64, Update),
    Focus(u64, FocusGeometry),
    ReloadConfig,
}

struct App {
    display: Display,
    config_path: Option<PathBuf>,
    config: config::Config,
    files: Option<config::Files>,
    reload_config: bool,
    desktop_state: Desktop,
    focus_lookup: FocusLookup,
    focus_generation: u64,
    pulses: Pulses,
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
            Event::Focus(generation, geometry) => {
                if generation == self.focus_generation
                    && let Some(rect) = self.desktop_state.focus_rect(&geometry)
                {
                    self.pulses.start(
                        FocusTarget {
                            output: geometry.output,
                            rect,
                        },
                        Instant::now(),
                    );
                }
            }
            Event::ReloadConfig => self.reload_config = true,
            Event::Metric(..) => {}
        }
    }

    fn desktop(&mut self, state: Desktop, now: Instant) {
        let panels = state.panels();
        let permitted = state.allows_overlay() && !panels.is_empty();
        let show = state.visible() && permitted;
        if !permitted || state.is_snapshot() || !self.display.effects_available() {
            self.focus_generation += 1;
            self.focus_lookup.cancel();
            self.pulses.clear();
        } else if state.focus_change() {
            self.focus_generation += 1;
            self.pulses.retire(now);
            if let Some(id) = state.focused_window() {
                self.focus_lookup.request(self.focus_generation, id);
            } else {
                self.focus_lookup.cancel();
            }
        }
        self.pulses.retain_outputs(|name| panels.contains_key(name));
        self.desktop_state = state;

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

    fn apply_config(&mut self) {
        let Some(path) = &self.config_path else {
            return;
        };
        match config::read(path) {
            Ok(config) => self.config = config,
            Err(error) => eprintln!("glance: {}: {error}", path.display()),
        }
        if let Some(files) = &mut self.files {
            files.watch(path, &self.config);
        }
        self.pulses.set_duration(Duration::from_millis(
            self.config.focus_effect.duration_ms.get(),
        ));
        self.display.configure_effects(
            self.config.focus_effect.shader.as_deref(),
            self.config.background.as_ref().map(|bg| {
                (
                    bg.shader.as_path(),
                    bg.speed,
                    Duration::from_secs_f64(1.0 / f64::from(bg.max_fps.get())),
                )
            }),
        );
    }

    fn draw(&mut self, now: Instant) -> Result<(), Box<dyn Error>> {
        if std::mem::take(&mut self.reload_config) {
            self.apply_config();
        }
        let animating = self.fade.deadline(now).is_some();
        if !animating && !self.fade.visible() {
            self.panels.clear();
        }
        self.display.update_effects(&self.pulses, now);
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
    let config_path = config::path()?;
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
    let focus_updates = tx.clone();
    let focus_lookup = FocusLookup::new(move |generation, geometry| {
        let _ = focus_updates.send(Event::Focus(generation, geometry));
    });
    let files = config_path.as_ref().and_then(|_| {
        let changes = tx.clone();
        match config::Files::new(move || {
            let _ = changes.send(Event::ReloadConfig);
        }) {
            Ok(files) => Some(files),
            Err(error) => {
                eprintln!("glance: cannot watch config or shaders: {error}");
                None
            }
        }
    });
    let _subscription = stile::subscribe(move |state| tx.send(Event::Desktop(state)).is_ok());
    let mut app = App {
        display,
        config_path,
        config: config::Config::default(),
        files,
        reload_config: true,
        desktop_state: Desktop::default(),
        focus_lookup,
        focus_generation: 0,
        pulses: Pulses::default(),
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
            .chain(app.pulses.deadline(now))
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
