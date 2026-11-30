use super::*;

#[test]
fn capacity_labels_show_available_and_total_but_meters_fill_used_space() {
    let blocks_per_gib = (1 << 30) / 4096;
    let disk = space(400 * blocks_per_gib, 512 * blocks_per_gib, 4096).unwrap();
    assert_eq!(disk.text, "400/512 GiB");
    assert_eq!(disk.fraction, 112.0 / 512.0);
    assert_eq!(space(0, 1, 4096).unwrap().fraction, 1.0);
    assert_eq!(space(1, 1, 4096).unwrap().fraction, 0.0);
    assert!(space(0, 0, 4096).is_none());

    let mib_in_kib = 1024;
    let total = 32 * 1024 * mib_in_kib;
    let available = 22 * 1024 * mib_in_kib;
    let report = format!("MemFree: 10 kB\nMemAvailable: {available} kB\nMemTotal: {total} kB");
    let mem = memory(&report).unwrap();
    assert_eq!(mem.text, "22/32 GiB");
    assert_eq!(mem.fraction, 10.0 / 32.0);
    assert!(memory("MemFree: 10 kB").is_none());
}

#[test]
fn routes_ignore_down_reject_and_nondefault_entries() {
    let ipv4 = "a 00000000 00000000 0000 0 0 0 00000000\n\
                b 00000000 00000000 0001 0 0 15 FFFFFF00\n\
                c 00000000 00000000 0001 0 0 35 00000000\n\
                d 00000000 00000000 0003 0 0 20 00000000";
    assert_eq!(default_interface(ipv4, false), Some("d"));
    let prefix = "00000000000000000000000000000000 00";
    let ipv6 = format!(
        "{prefix} 0 00 0 00000001 01 00 00200201 lo\n{prefix} 0 00 0 00000010 01 00 00000001 wlan0"
    );
    assert_eq!(default_interface(&ipv6, true), Some("wlan0"));
}

#[test]
fn wifi_preserves_ssid_and_uses_transmit_rate() {
    let link = wifi_link(
        "Connected to 12:34\n\tSSID: Café 5G\n rx bitrate: 860 MBit/s\n tx bitrate: 1201.0 MBit/s 80MHz",
    );
    assert!(link.wifi);
    assert_eq!(link.ssid.as_deref(), Some("Café 5G"));
    assert_eq!(link.speed.as_deref(), Some("1.2 Gbit/s"));
    assert_eq!(speed_label(1000.).as_deref(), Some("1 Gbit/s"));
    assert_eq!(speed_label(100.).as_deref(), Some("100 Mbit/s"));
    assert!(speed_label(-1.).is_none());
    assert!(speed_label(4294967295.).is_none());
    assert!(wifi_link("Not connected.").speed.is_none());
}

#[test]
fn reads_default_sink_level_and_mute() {
    assert_eq!(
        volume("Volume: 0.45\n"),
        Some(Volume {
            percent: 45,
            muted: false
        })
    );
    assert_eq!(
        volume("Volume: 1.08 [MUTED]\n"),
        Some(Volume {
            percent: 108,
            muted: true
        })
    );
    assert!(volume("Volume: NaN").is_none());
}

#[test]
fn slow_probe_never_blocks_fast_updates_or_replays_a_stale_reveal() {
    use std::time::Duration;

    let (started, waiting) = mpsc::channel();
    let (release, gate) = mpsc::channel();
    let (send, results) = mpsc::channel();
    // These timeouts turn broken synchronization into a readable test failure.
    // The gate, not the relative execution speed, controls the event sequence.
    let deadline = Duration::from_secs(5);
    let probes: [Box<dyn Fn() -> Update + Send>; 2] = [
        Box::new(move || {
            started.send(()).unwrap();
            gate.recv_timeout(deadline).unwrap();
            Update::Tailscale(Some(true))
        }),
        Box::new(|| Update::Volume(None)),
    ];
    let collectors = Collectors::with_probes(probes, move |generation, update| {
        send.send((generation, update)).unwrap();
    });

    collectors.refresh(1);
    waiting.recv_timeout(deadline).unwrap();
    assert!(matches!(
        results.recv_timeout(deadline),
        Ok((1, Update::Volume(None)))
    ));
    collectors.hide();
    collectors.refresh(2);
    assert!(matches!(
        results.recv_timeout(deadline),
        Ok((2, Update::Volume(None)))
    ));
    release.send(()).unwrap();
    waiting.recv_timeout(deadline).unwrap();
    release.send(()).unwrap();
    assert!(matches!(
        results.recv_timeout(deadline),
        Ok((2, Update::Tailscale(Some(true))))
    ));
}
