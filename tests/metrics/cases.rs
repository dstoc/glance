use super::*;

#[test]
fn space_meters_use_available_capacity() {
    let mib_in_kib = 1024;
    let total = 32 * 1024 * mib_in_kib;
    let available = 22 * 1024 * mib_in_kib;
    let report = format!("MemFree: 10 kB\nMemAvailable: {available} kB\nMemTotal: {total} kB");
    let mem = memory(&report).unwrap();
    assert_eq!(mem.text, "22 GiB free");
    assert_eq!(mem.fraction, 22.0 / 32.0);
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
