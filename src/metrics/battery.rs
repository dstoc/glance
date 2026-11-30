use std::{collections::HashMap, fs};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Battery {
    pub percent: Option<u8>,
    pub charging: bool,
    pub minutes: Option<u32>,
}

struct Pack {
    battery: Battery,
    discharging: bool,
    energy: Option<(f64, f64)>, // remaining and full in µWh
    power: Option<f64>,         // signed µW, positive while charging
}

fn minutes(hours: f64) -> Option<u32> {
    let minutes = (hours * 60.0).round();
    (minutes >= 0.0 && minutes <= f64::from(u32::MAX)).then_some(minutes as u32)
}

fn pack(uevent: &str) -> Option<Pack> {
    let fields: HashMap<_, _> = uevent
        .lines()
        .filter_map(|line| line.strip_prefix("POWER_SUPPLY_")?.split_once('='))
        .collect();
    let field = |name: &str| fields.get(name).copied();
    if field("TYPE") != Some("Battery")
        || field("SCOPE") == Some("Device")
        || field("PRESENT") == Some("0")
    {
        return None;
    }
    let number = |name| field(name)?.parse::<i64>().ok().map(|v| v as f64);
    let positive = |name| number(name).filter(|&v| v > 0.0);
    let percent = number("CAPACITY").filter(|v| (0.0..=100.0).contains(v));
    let level = |now, full| {
        let full = positive(full)?;
        let now = number(now)
            .filter(|&v| v >= 0.0)
            .or_else(|| Some(full * percent? / 100.0))?;
        Some((now.min(full), full))
    };
    let charge = level("CHARGE_NOW", "CHARGE_FULL");
    let volts = positive("VOLTAGE_NOW")
        .or_else(|| positive("VOLTAGE_MIN_DESIGN"))
        .map(|v| v / 1e6);
    let energy = level("ENERGY_NOW", "ENERGY_FULL").or_else(|| {
        let (now, full) = charge?;
        let volts = volts?;
        Some((now * volts, full * volts))
    });
    // Some drivers use a negative current for discharge. A -1 or zero reading
    // cannot provide a useful estimate for a system battery.
    let rate = |name| {
        number(name)
            .filter(|&v| v != -1.0 && v != 0.0)
            .map(f64::abs)
    };
    let current = rate("CURRENT_NOW");
    let power = rate("POWER_NOW").or_else(|| Some(current? * volts?));
    let status = field("STATUS");
    let charging = status == Some("Charging");
    let hours = match status {
        Some("Charging" | "Discharging") => {
            let (now_key, avg_key) = if charging {
                ("TIME_TO_FULL_NOW", "TIME_TO_FULL_AVG")
            } else {
                ("TIME_TO_EMPTY_NOW", "TIME_TO_EMPTY_AVG")
            };
            let estimate = |(now, full), rate| {
                let remaining: f64 = if charging { full - now } else { now };
                Some(remaining / rate)
            };
            positive(now_key)
                .or_else(|| positive(avg_key))
                .map(|s| s / 3600.0)
                .or_else(|| estimate(energy?, power?))
                .or_else(|| estimate(charge?, current?))
        }
        _ => None,
    };
    Some(Pack {
        battery: Battery {
            percent: percent
                .or_else(|| {
                    let (now, full) = energy.or(charge)?;
                    Some(100.0 * now / full)
                })
                .map(|v| v.round() as u8),
            charging,
            minutes: hours.and_then(minutes),
        },
        discharging: status == Some("Discharging"),
        energy,
        power: match status {
            Some("Charging") => power,
            Some("Discharging") => power.map(|v| -v),
            Some("Full" | "Not charging") => Some(0.0),
            _ => None,
        },
    })
}

fn combined(packs: &[Pack]) -> Option<Battery> {
    let first = packs.first()?;
    if packs.len() == 1 {
        return Some(first.battery);
    }
    let energy = packs.iter().try_fold((0.0, 0.0), |(now, full), p| {
        let (n, f) = p.energy?;
        Some((now + n, full + f))
    });
    let power: Option<f64> = packs.iter().map(|p| p.power).sum();
    let percent = energy.map(|(now, full)| 100.0 * now / full).or_else(|| {
        // Devices exposing only percentages provide no weights for a combined level.
        let total: Option<f64> = packs.iter().map(|p| p.battery.percent.map(f64::from)).sum();
        Some(total? / packs.len() as f64)
    });
    Some(Battery {
        percent: percent.map(|v| v.round() as u8),
        charging: match power {
            Some(p) if p != 0.0 => p > 0.0,
            _ => packs.iter().any(|p| p.battery.charging) && !packs.iter().any(|p| p.discharging),
        },
        minutes: energy.zip(power).and_then(|((now, full), power)| {
            let remaining = if power > 0.0 { full - now } else { now };
            minutes(remaining / power.abs())
        }),
    })
}

pub(super) fn read() -> Option<Battery> {
    let supplies = fs::read_dir("/sys/class/power_supply").ok()?;
    let packs: Vec<_> = supplies
        .flatten()
        .filter_map(|s| pack(&fs::read_to_string(s.path().join("uevent")).ok()?))
        .collect();
    combined(&packs)
}

#[cfg(test)]
#[path = "../../tests/metrics/battery.rs"]
mod tests;
