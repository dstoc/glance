use notify::{EventKindMask, RecommendedWatcher, RecursiveMode, Watcher};
use serde::Deserialize;
use std::{
    collections::HashSet,
    env,
    error::Error,
    fs, io,
    num::{NonZeroU32, NonZeroU64},
    path::{Path, PathBuf},
};

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Config {
    pub background: Option<Background>,
    pub focus_effect: Focus,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Background {
    pub shader: PathBuf,
    #[serde(default = "default_fps")]
    pub max_fps: NonZeroU32,
    #[serde(default = "default_speed")]
    pub speed: f32,
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Focus {
    pub shader: Option<PathBuf>,
    pub duration_ms: NonZeroU64,
}

impl Default for Focus {
    fn default() -> Self {
        Self {
            shader: None,
            duration_ms: NonZeroU64::new(glance::pulse::DEFAULT_DURATION.as_millis() as u64)
                .unwrap(),
        }
    }
}

fn default_fps() -> NonZeroU32 {
    NonZeroU32::new(20).unwrap()
}

fn default_speed() -> f32 {
    0.1
}

pub(crate) fn path() -> Result<Option<PathBuf>, Box<dyn Error>> {
    let mut args = env::args_os().skip(1);
    if let Some(flag) = args.next() {
        if flag == "--config"
            && let Some(path) = args.next()
            && args.next().is_none()
        {
            return Ok(Some(std::path::absolute(path)?));
        }
        return Err("usage: glance [--config PATH]".into());
    }
    Ok(env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .map(|dir| dir.join("glance/config.toml")))
}

pub(crate) fn read(path: &Path) -> Result<Config, Box<dyn Error>> {
    let mut config: Config = match fs::read_to_string(path) {
        Ok(text) => toml::from_str(&text)?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Config::default()),
        Err(error) => return Err(error.into()),
    };
    if let Some(background) = &mut config.background {
        if !background.speed.is_finite() || background.speed < 0.0 {
            return Err("background.speed must be finite and nonnegative".into());
        }
        background.shader = path.with_file_name(&background.shader);
    }
    if let Some(shader) = &mut config.focus_effect.shader {
        *shader = path.with_file_name(&*shader);
    }
    Ok(config)
}

pub(crate) struct Files {
    watcher: RecommendedWatcher,
    directories: HashSet<PathBuf>,
}

impl Files {
    pub fn new(changed: impl Fn() + Send + 'static) -> notify::Result<Self> {
        // On Linux, ACCESS_CLOSE watches writes through close without reading a
        // file between truncation and the completed save.
        let events = EventKindMask::CREATE
            | EventKindMask::REMOVE
            | EventKindMask::MODIFY_NAME
            | EventKindMask::ACCESS_CLOSE;
        let watcher = RecommendedWatcher::new(
            move |event: notify::Result<notify::Event>| match event {
                Ok(_) => changed(),
                Err(error) => eprintln!("glance: shader file watch: {error}"),
            },
            notify::Config::default().with_event_kinds(events),
        )?;
        Ok(Self {
            watcher,
            directories: HashSet::new(),
        })
    }

    pub fn watch(&mut self, config_path: &Path, config: &Config) {
        // Watch directories so atomic saves and files created after startup are visible.
        let paths = [
            Some(config_path),
            config.background.as_ref().map(|bg| bg.shader.as_path()),
            config.focus_effect.shader.as_deref(),
        ];
        let wanted: HashSet<_> = paths
            .into_iter()
            .flatten()
            .filter_map(|path| path.ancestors().skip(1).find(|dir| dir.is_dir()))
            .map(Path::to_path_buf)
            .collect();
        self.directories.retain(|dir| {
            if wanted.contains(dir) {
                return true;
            }
            let _ = self.watcher.unwatch(dir);
            false
        });
        for dir in wanted
            .difference(&self.directories)
            .cloned()
            .collect::<Vec<_>>()
        {
            match self.watcher.watch(&dir, RecursiveMode::NonRecursive) {
                Ok(()) => {
                    self.directories.insert(dir);
                }
                Err(error) => eprintln!("glance: watch {}: {error}", dir.display()),
            }
        }
    }
}
