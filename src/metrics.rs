mod battery;
pub use battery::Battery;

use std::fs;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;

#[derive(Clone, Debug, PartialEq)]
pub struct Meter {
    pub text: String,
    pub fraction: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Network {
    pub wifi: bool,
    pub speed: Option<String>,
    pub ssid: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Volume {
    pub percent: u32,
    pub muted: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Metrics {
    pub disk: Option<Meter>,
    pub memory: Option<Meter>,
    pub load: Option<Meter>,
    pub battery: Option<Battery>,
    pub network: Option<Network>,
    pub tailscale: Option<bool>,
    pub hostname: Option<String>,
    pub volume: Option<Volume>,
}

#[derive(Debug)]
pub enum Update {
    Disk(Option<Meter>),
    Memory(Option<Meter>),
    Load(Option<Meter>),
    Battery(Option<Battery>),
    Network(Option<Network>),
    Tailscale(Option<bool>),
    Hostname(Option<String>),
    Volume(Option<Volume>),
}

impl Update {
    pub fn apply(self, metrics: &mut Metrics) {
        match self {
            Self::Disk(value) => metrics.disk = value,
            Self::Memory(value) => metrics.memory = value,
            Self::Load(value) => metrics.load = value,
            Self::Battery(value) => metrics.battery = value,
            Self::Network(value) => metrics.network = value,
            Self::Tailscale(value) => metrics.tailscale = value,
            Self::Hostname(value) => metrics.hostname = value,
            Self::Volume(value) => metrics.volume = value,
        }
    }
}

// Each provider sleeps on its own bounded wakeup channel. Rapid hide/reveal
// sequences replace the requested generation, even if a previous probe is slow.
pub struct Collectors {
    generation: Arc<Mutex<Option<u64>>>,
    workers: Vec<mpsc::SyncSender<()>>,
}

impl Collectors {
    pub fn new(notify: impl Fn(u64, Update) + Send + Sync + 'static) -> Self {
        let probes: [fn() -> Update; 8] = [
            || Update::Disk(disk()),
            || {
                Update::Memory(
                    fs::read_to_string("/proc/meminfo")
                        .ok()
                        .and_then(|s| memory(&s)),
                )
            },
            || Update::Load(load()),
            || Update::Battery(battery::read()),
            || Update::Network(network()),
            || Update::Tailscale(tailscale()),
            || {
                let hostname = fs::read_to_string("/proc/sys/kernel/hostname")
                    .ok()
                    .map(|s| s.trim_end().to_owned())
                    .filter(|s| !s.is_empty());
                Update::Hostname(hostname)
            },
            || {
                Update::Volume(
                    command("wpctl", &["get-volume", "@DEFAULT_AUDIO_SINK@"])
                        .and_then(|s| volume(&s)),
                )
            },
        ];
        Self::with_probes(probes, notify)
    }

    fn with_probes(
        probes: impl IntoIterator<Item = impl Fn() -> Update + Send + 'static>,
        notify: impl Fn(u64, Update) + Send + Sync + 'static,
    ) -> Self {
        let generation = Arc::new(Mutex::new(None));
        let notify = Arc::new(notify);
        let mut workers = Vec::new();
        for probe in probes {
            let (sender, receiver) = mpsc::sync_channel(1);
            workers.push(sender);
            let generation = Arc::clone(&generation);
            let notify = Arc::clone(&notify);
            thread::spawn(move || {
                let mut previous = None;
                while receiver.recv().is_ok() {
                    let Some(current) = *generation.lock().unwrap() else {
                        continue;
                    };
                    if previous == Some(current) {
                        continue;
                    }
                    previous = Some(current);
                    let update = probe();
                    if *generation.lock().unwrap() == Some(current) {
                        notify(current, update);
                    }
                }
            });
        }
        Self {
            generation,
            workers,
        }
    }

    pub fn refresh(&self, generation: u64) {
        *self.generation.lock().unwrap() = Some(generation);
        for worker in &self.workers {
            let _ = worker.try_send(());
        }
    }

    pub fn hide(&self) {
        *self.generation.lock().unwrap() = None;
    }
}

impl Drop for Collectors {
    fn drop(&mut self) {
        self.hide();
    }
}

fn command(program: &str, args: &[&str]) -> Option<String> {
    let mut child = Command::new("timeout")
        .args(["-k", "0.25s", "2s", program])
        .args(args)
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut bytes = Vec::new();
    const LIMIT: usize = 128 * 1024;
    let read = child
        .stdout
        .take()?
        .take(LIMIT as u64 + 1)
        .read_to_end(&mut bytes);
    let status = child.wait().ok()?;
    (status.success() && read.is_ok() && bytes.len() <= LIMIT)
        .then(|| String::from_utf8_lossy(&bytes).into_owned())
}

fn space(available: u64, total: u64, bytes_per_unit: u64) -> Option<Meter> {
    if total == 0 || bytes_per_unit == 0 {
        return None;
    }
    let used = total.saturating_sub(available);
    let gib = |units: u64| units as f64 * bytes_per_unit as f64 / (1_u64 << 30) as f64;
    Some(Meter {
        text: format!("{:.0}/{:.0} GiB", gib(used), gib(total)),
        fraction: used as f64 / total as f64,
    })
}

fn disk() -> Option<Meter> {
    let fs = rustix::fs::statvfs("/").ok()?;
    space(fs.f_bfree, fs.f_blocks, fs.f_frsize)
}

fn memory(info: &str) -> Option<Meter> {
    let kib = |key| {
        let field = info.lines().find_map(|line| line.strip_prefix(key))?;
        field.split_whitespace().next()?.parse().ok()
    };
    space(kib("MemAvailable:")?, kib("MemTotal:")?, 1024)
}

fn load() -> Option<Meter> {
    let average = fs::read_to_string("/proc/loadavg")
        .ok()?
        .split_whitespace()
        .next()?
        .parse::<f64>()
        .ok()?;
    let cpus = thread::available_parallelism().ok()?.get();
    Some(Meter {
        text: format!("{average:.2}"),
        fraction: (average / cpus as f64).clamp(0.0, 1.0),
    })
}

fn default_interface(routes: &str, ipv6: bool) -> Option<&str> {
    routes
        .lines()
        .filter_map(|line| {
            let fields: Vec<_> = line.split_whitespace().collect();
            let (iface, metric, flags) = if ipv6 {
                if fields.first()? != &"00000000000000000000000000000000" || fields.get(1)? != &"00"
                {
                    return None;
                }
                (
                    *fields.get(9)?,
                    u32::from_str_radix(fields.get(5)?, 16).ok()?,
                    *fields.get(8)?,
                )
            } else {
                if fields.get(1)? != &"00000000" || fields.get(7)? != &"00000000" {
                    return None;
                }
                (
                    *fields.first()?,
                    fields.get(6)?.parse().ok()?,
                    *fields.get(3)?,
                )
            };
            // Ignore down routes and the IPv6 kernel's loopback reject default.
            let flags = u32::from_str_radix(flags, 16).ok()?;
            (flags & 0x201 == 1).then_some((metric, iface))
        })
        .min_by_key(|&(metric, _)| metric)
        .map(|(_, iface)| iface)
}

fn speed_label(mbps: f64) -> Option<String> {
    if !(mbps.is_finite() && mbps > 0.0 && mbps < u32::MAX as f64) {
        return None;
    }
    let (rate, unit) = if mbps >= 1000.0 {
        (mbps / 1000.0, "Gbit/s")
    } else {
        (mbps, "Mbit/s")
    };
    let rounded = (rate * 10.0).round() / 10.0;
    Some(format!("{rounded} {unit}"))
}

fn wifi_link(report: &str) -> Network {
    let field = |key| {
        report
            .lines()
            .find_map(|line| line.trim().strip_prefix(key))
            .map(str::trim)
    };
    let speed = field("tx bitrate:")
        .or_else(|| field("rx bitrate:"))
        .and_then(|rate| {
            let mut words = rate.split_whitespace();
            let value: f64 = words.next()?.parse().ok()?;
            let mbps = match words.next()? {
                "MBit/s" => value,
                "GBit/s" => value * 1000.0,
                _ => return None,
            };
            speed_label(mbps)
        });
    Network {
        wifi: true,
        speed,
        ssid: field("SSID:")
            .filter(|name| !name.is_empty())
            .map(String::from),
    }
}

fn network() -> Option<Network> {
    let read_route =
        |path, ipv6| default_interface(&fs::read_to_string(path).ok()?, ipv6).map(String::from);
    let iface = read_route("/proc/net/route", false)
        .or_else(|| read_route("/proc/net/ipv6_route", true))?;
    let device = Path::new("/sys/class/net").join(&iface);
    if device.join("wireless").exists() || device.join("phy80211").exists() {
        let link = command("iw", &["dev", &iface, "link"]).unwrap_or_default();
        return Some(wifi_link(&link));
    }
    let speed = fs::read_to_string(device.join("speed"))
        .ok()
        .and_then(|s| speed_label(s.trim().parse().ok()?));
    Some(Network {
        wifi: false,
        ssid: None,
        speed,
    })
}

fn tailscale() -> Option<bool> {
    let report = command("tailscale", &["status", "--json", "--peers=false"])?;
    let state: serde_json::Value = serde_json::from_str(&report).ok()?;
    match state["BackendState"].as_str()? {
        "Running" => Some(true),
        "Stopped" | "Starting" | "NeedsLogin" | "NeedsMachineAuth" | "NoState" => Some(false),
        _ => None,
    }
}

fn volume(report: &str) -> Option<Volume> {
    let mut parts = report.split_whitespace();
    if parts.next()? != "Volume:" {
        return None;
    }
    let gain: f64 = parts.next()?.parse().ok()?;
    if !gain.is_finite() || gain < 0.0 {
        return None;
    }
    Some(Volume {
        percent: (100.0 * gain).round() as u32,
        muted: parts.any(|part| part == "[MUTED]"),
    })
}

pub fn clock() -> (String, String) {
    // time(NULL) supplies the instant; localtime_r initializes our private tm.
    let local = unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut tm = std::mem::MaybeUninit::uninit();
        if libc::localtime_r(&now, tm.as_mut_ptr()).is_null() {
            return ("—".into(), "—".into());
        }
        tm.assume_init()
    };
    let day = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"][local.tm_wday as usize];
    let month = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ][local.tm_mon as usize];
    (
        format!("{:02}:{:02}", local.tm_hour, local.tm_min),
        format!("{day} {} {month}", local.tm_mday),
    )
}

#[cfg(test)]
#[path = "../tests/metrics/cases.rs"]
mod tests;
