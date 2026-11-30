use super::*;
use crate::metrics::{Network, Volume};
use std::{fs, path::PathBuf};

fn station(wifi: bool) -> Metrics {
    let meter = |text: &str, fraction| {
        Some(Meter {
            text: text.into(),
            fraction,
        })
    };
    Metrics {
        disk: meter("400/512 GiB", 400.0 / 512.0),
        memory: meter("22/32 GiB", 22.0 / 32.0),
        load: meter("0.82", 0.44),
        battery: None,
        network: Some(Network {
            wifi,
            speed: Some(if wifi { "1.2 Gbit/s" } else { "1 Gbit/s" }.into()),
            ssid: wifi.then(|| "Home-5G".into()),
        }),
        tailscale: Some(!wifi),
        hostname: Some(if wifi { "sl4" } else { "ld" }.into()),
        volume: Some(Volume {
            percent: 45,
            muted: false,
        }),
    }
}

fn check_panel(name: &str, workspaces: &[(u32, bool)], m: &Metrics, scale: u32) {
    let mut image = surface(workspaces, m, "10:37", "Mon 30 Nov", scale).unwrap();
    let (w, h) = size(workspaces, m.battery.is_some());
    let header_extra = h - base_height(m.battery.is_some());
    let stride = image.stride() as usize;
    assert_eq!(image.width() as u32, w * scale);
    assert_eq!(image.height() as u32, h * scale);
    let frame = pixels(workspaces, m, "10:37", "Mon 30 Nov", scale).unwrap();
    assert_eq!(frame.as_slice(), image.data().unwrap().as_ref());
    let sample = |x: u32, y: u32| {
        let index = (y * scale) as usize * stride + (x * scale * 4) as usize;
        u32::from_ne_bytes(frame[index..index + 4].try_into().unwrap())
    };
    assert_eq!(sample(0, 0), 0, "transparent outer corner");
    for (_, selected, x, row, width) in workspace_tiles(workspaces) {
        assert!(x + width <= 305.0, "workspace overlaps the clock");
        assert!(
            33 + row * 36 + 17 < header_extra + 62,
            "workspace overlaps the divider"
        );
        assert_eq!(sample(x as u32 + 7, 20 + row * 36) == 0xfff0f0f2, selected);
    }
    for (value, y, tint) in [
        (&m.disk, 92, GREEN),
        (&m.memory, 126, BLUE),
        (&m.load, 160, PURPLE),
    ] {
        let fraction = value.as_ref().map_or(0.0, |v| v.fraction);
        // Sample across the meter's centerline, including either side of the fixture fills.
        for x in [264, 311, 319, 347, 355, 361, 369, 390] {
            let expected = if f64::from(x - 251) / 146.0 < fraction {
                tint
            } else {
                0x3d424c
            };
            assert_eq!(
                sample(x, y + header_extra),
                0xff000000 | expected,
                "{name}: meter at {x},{y}"
            );
        }
    }
    if let Some(battery) = &m.battery {
        let fraction = f64::from(battery.percent.unwrap_or(0)) / 100.0;
        if battery.charging {
            // The bolt crosses the center, with open space to its left.
            assert_eq!(sample(30, 194 + header_extra), 0xff000000 | LIME);
            assert_eq!(
                sample(26, 194 + header_extra),
                sample(45, 194 + header_extra)
            );
        } else if fraction > 0.5 {
            assert_eq!(sample(26, 194 + header_extra), 0xff000000 | WHITE);
        }
        for x in [264, 356, 375, 390] {
            let expected = if f64::from(x - 251) / 146.0 < fraction {
                LIME
            } else {
                0x3d424c
            };
            assert_eq!(
                sample(x, 194 + header_extra),
                0xff000000 | expected,
                "{name}: battery meter"
            );
        }
    }
    let icon_pixel = |x, y| sample(x, y + h - HEIGHT) & 0xffffff;
    if let Some(connected) = m.tailscale {
        let dots = [
            [MUTED_DOT, MUTED_DOT, MUTED_DOT],
            [WHITE, WHITE, WHITE],
            [MUTED_DOT, WHITE, MUTED_DOT],
        ];
        for (row, y) in [201, 207, 214].into_iter().enumerate() {
            for (col, x) in [187, 193, 200].into_iter().enumerate() {
                if connected || row + col != 2 {
                    assert_eq!(icon_pixel(x, y), dots[row][col], "{name}: dot at {x},{y}");
                }
            }
        }
    } else {
        assert!(
            (200..215).any(|y| (187..197).all(|x| icon_pixel(x, y) != icon_pixel(181, y))),
            "{name}: missing dash"
        );
    }
    // Sample across the entire diagonal, including the gaps between dots.
    for x in 185..202 {
        assert_eq!(
            icon_pixel(x, 400 - x) == RED,
            m.tailscale == Some(false),
            "{name}: slash at {x}"
        );
    }

    if let Some(dir) = std::env::var_os("GLANCE_SCREENSHOT_DIR") {
        let dir = PathBuf::from(dir);
        fs::create_dir_all(&dir).unwrap();
        let mut out = fs::File::create(dir.join(format!("{name}-{scale}x.png"))).unwrap();
        image.write_to_png(&mut out).unwrap();
    }
}

#[test]
fn ethernet_and_wifi_reference_panels_at_both_scales() {
    let workspaces = [(1, false), (2, true), (3, false), (4, false), (5, false)];
    for scale in [1, 2] {
        check_panel(
            "ethernet-connected-DP-1",
            &workspaces,
            &station(false),
            scale,
        );
        check_panel(
            "wifi-disconnected-eDP-1",
            &workspaces,
            &station(true),
            scale,
        );
    }
}

#[test]
fn separate_outputs_preserve_visible_empty_workspace_and_wrap_without_collisions() {
    let mut m = station(true);
    m.network.as_mut().unwrap().ssid = Some("A very long wireless network name".into());
    m.volume.as_mut().unwrap().muted = true;
    m.hostname = Some("upstairs-workstation".into());
    let workspaces: Vec<_> = [1, 2, 4, 5, 8, 11, 14, 18, 135, u32::MAX]
        .into_iter()
        .map(|n| (n, n == u32::MAX))
        .collect();
    assert!(size(&workspaces, false).1 > HEIGHT);
    check_panel("long-ssid-many-workspaces-DP-1", &workspaces, &m, 1);
    check_panel(
        "empty-workspace-missing-status-HDMI-A-1",
        &[(3, true)],
        &Metrics::default(),
        1,
    );
}

#[test]
fn hostname_label_is_independent_of_tailscale_state() {
    let mut metrics = Metrics::default();
    let label = |m: &Metrics| {
        let frame = pixels(&[], m, "10:37", "Mon 30 Nov", 1).unwrap();
        let mut text = Vec::new();
        for y in 193..220 {
            let row = y * WIDTH as usize;
            text.extend_from_slice(&frame[(row + 212) * 4..(row + 299) * 4]);
        }
        text
    };
    let unavailable = label(&metrics);
    metrics.hostname = Some("desk".into());
    let desk = label(&metrics);
    assert_ne!(desk, unavailable);
    for state in [true, false] {
        metrics.tailscale = Some(state);
        assert_eq!(desk, label(&metrics));
    }
    metrics.hostname = Some("laptop".into());
    assert_ne!(desk, label(&metrics));
}

#[test]
fn charging_and_discharging_battery_panels() {
    let workspaces = [(1, false), (2, true), (3, false), (4, false), (5, false)];
    assert_eq!(size(&workspaces, false), (420, 264));
    assert_eq!(size(&workspaces, true), (420, 298));
    let mut m = station(true);
    m.tailscale = Some(true);
    for (case, charging) in [
        ("battery-charging-eDP-1", true),
        ("battery-discharging-eDP-1", false),
    ] {
        m.battery = Some(Battery {
            percent: Some(78),
            charging,
            minutes: Some(200),
        });
        for scale in [1, 2] {
            check_panel(case, &workspaces, &m, scale);
        }
    }
    let wrapped: Vec<_> = (1..=15).map(|n| (n, n == 2)).collect();
    m.battery = Some(Battery {
        percent: Some(100),
        charging: false,
        minutes: Some(779),
    });
    assert!(size(&wrapped, true).1 > 298);
    check_panel("full-battery-long-estimate-wrapped-DP-1", &wrapped, &m, 1);
}

#[test]
fn battery_values_display_available_readings() {
    let mut b = Battery {
        percent: Some(78),
        charging: false,
        minutes: Some(200),
    };
    assert_eq!(battery_text(&b), "78% · 3h 20m");
    b.minutes = None;
    assert_eq!(battery_text(&b), "78%");
    b.percent = None;
    assert_eq!(battery_text(&b), "—");
    b.minutes = Some(15);
    assert_eq!(battery_text(&b), "15m");
    b.minutes = Some(120);
    assert_eq!(battery_text(&b), "2h");
}
