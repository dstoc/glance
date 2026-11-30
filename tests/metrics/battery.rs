use super::*;

fn battery(fields: &str) -> Pack {
    let uevent: String = std::iter::once("TYPE=Battery")
        .chain(fields.split(';'))
        .map(|s| format!("POWER_SUPPLY_{s}\n"))
        .collect();
    pack(&uevent).unwrap()
}

#[test]
fn ignores_mains_peripherals_and_empty_slots() {
    for report in [
        "",
        "POWER_SUPPLY_TYPE=Mains",
        "POWER_SUPPLY_TYPE=Battery\nPOWER_SUPPLY_SCOPE=Device",
        "POWER_SUPPLY_TYPE=Battery\nPOWER_SUPPLY_PRESENT=0",
    ] {
        assert!(pack(report).is_none());
    }
    assert!(combined(&[]).is_none());
    let partial = battery("PRESENT=1;STATUS=Unknown");
    assert_eq!(
        combined(&[partial]),
        Some(Battery {
            percent: None,
            charging: false,
            minutes: None
        })
    );
}

#[test]
fn hardware_time_takes_priority_and_matches_the_direction() {
    let pack = battery(
        "STATUS=Charging;CAPACITY=78;ENERGY_NOW=39000;ENERGY_FULL=50000;POWER_NOW=10000;TIME_TO_FULL_NOW=12000;TIME_TO_EMPTY_NOW=300",
    );
    assert_eq!(
        pack.battery,
        Battery {
            percent: Some(78),
            charging: true,
            minutes: Some(200)
        }
    );
    let pack =
        battery("STATUS=Discharging;CAPACITY=78;TIME_TO_EMPTY_AVG=12000;TIME_TO_FULL_NOW=120");
    assert_eq!(
        pack.battery,
        Battery {
            percent: Some(78),
            charging: false,
            minutes: Some(200)
        }
    );
}

#[test]
fn uses_compatible_energy_or_charge_units_and_skips_idle_estimates() {
    let discharge = battery("STATUS=Discharging;ENERGY_NOW=30000;ENERGY_FULL=40000;POWER_NOW=9000");
    assert_eq!(discharge.battery.percent, Some(75));
    assert_eq!(discharge.battery.minutes, Some(200));
    let charge = battery("STATUS=Charging;CHARGE_NOW=1000;CHARGE_FULL=5000;CURRENT_NOW=-1200");
    assert_eq!(charge.battery.percent, Some(20));
    assert_eq!(charge.battery.minutes, Some(200));
    let converted = battery(
        "STATUS=Discharging;ENERGY_NOW=30000;ENERGY_FULL=40000;POWER_NOW=0;CURRENT_NOW=900;VOLTAGE_NOW=10000000",
    );
    assert_eq!(converted.battery.minutes, Some(200));
    for fields in [
        "STATUS=Discharging;ENERGY_NOW=30000;ENERGY_FULL=40000;POWER_NOW=-1",
        "STATUS=Discharging;ENERGY_NOW=30000;ENERGY_FULL=40000;CURRENT_NOW=1000",
        "STATUS=Charging;CAPACITY=60;TIME_TO_FULL_NOW=0",
        "STATUS=Discharging;CHARGE_NOW=200;CHARGE_FULL=300;CURRENT_NOW=0",
        "STATUS=Full;CAPACITY=100;TIME_TO_FULL_NOW=1800",
        "STATUS=Not charging;CAPACITY=80;TIME_TO_EMPTY_NOW=1200",
    ] {
        assert_eq!(battery(fields).battery.minutes, None, "{fields}");
    }
}

#[test]
fn combines_unequal_packs_in_energy_units_and_respects_net_flow() {
    let first =
        battery("STATUS=Discharging;ENERGY_NOW=30000000;ENERGY_FULL=60000000;POWER_NOW=10000000");
    let second = battery(
        "STATUS=Charging;CHARGE_NOW=2000000;CHARGE_FULL=8000000;VOLTAGE_NOW=5000000;CURRENT_NOW=1000000",
    );
    // 40 Wh / 100 Wh, with a net draw of 5 W.
    assert_eq!(
        combined(&[first, second]),
        Some(Battery {
            percent: Some(40),
            charging: false,
            minutes: Some(480)
        })
    );
    let percent_only = battery("STATUS=Charging;CAPACITY=80;TIME_TO_FULL_NOW=3600");
    let charge_only = battery("STATUS=Charging;CHARGE_NOW=200;CHARGE_FULL=1000;CURRENT_NOW=50");
    assert_eq!(
        combined(&[percent_only, charge_only]),
        Some(Battery {
            percent: Some(50),
            charging: true,
            minutes: None
        })
    );
}

#[test]
fn reports_a_charging_pack_with_an_unavailable_rate_alongside_a_full_one() {
    let one = battery("STATUS=Charging;CAPACITY=80;POWER_NOW=0");
    let other = battery("STATUS=Full;CAPACITY=100");
    assert_eq!(
        combined(&[one, other]),
        Some(Battery {
            percent: Some(90),
            charging: true,
            minutes: None
        })
    );
}
