use super::*;

#[test]
fn fades_reach_their_endpoints_in_200ms() {
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    let mut fade = Fade::default();
    assert!(!fade.visible());
    assert_eq!(fade.opacity(start), 0);
    assert_eq!(fade.deadline(start), None);

    fade.set_visible(true, start);
    assert!(fade.visible());
    assert_eq!(fade.deadline(start), Some(at(200)));
    assert_eq!(fade.opacity(start), 0);
    assert_eq!(fade.opacity(at(100)), 223);
    assert_eq!(fade.opacity(at(200)), 255);
    assert_eq!(fade.deadline(at(200)), None);

    fade.set_visible(false, at(250));
    assert!(!fade.visible());
    assert_eq!(fade.opacity(at(250)), 255);
    assert_eq!(fade.opacity(at(350)), 223);
    assert_eq!(fade.opacity(at(450)), 0);
    assert_eq!(fade.deadline(at(450)), None);
    assert_eq!(fade.opacity(at(1000)), 0);
}

#[test]
fn interrupted_fades_retrace_without_jumps_or_restarts() {
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    let mut fade = Fade::default();
    fade.set_visible(true, start);
    let halfway = fade.opacity(at(100));
    fade.set_visible(true, at(100));
    assert_eq!(fade.deadline(at(100)), Some(at(200)));
    fade.set_visible(false, at(100));
    assert_eq!(fade.opacity(at(100)), halfway);
    assert_eq!(fade.deadline(at(100)), Some(at(200)));

    let reversing = fade.opacity(at(160));
    assert!(reversing < halfway);
    fade.set_visible(true, at(160));
    assert_eq!(fade.opacity(at(160)), reversing);
    assert_eq!(fade.opacity(at(220)), halfway);
    assert_eq!(fade.deadline(at(160)), Some(at(320)));
}

#[test]
fn press_and_release_in_one_dispatch_settle_without_a_wakeup() {
    let now = Instant::now();
    let mut fade = Fade::default();
    fade.set_visible(true, now);
    fade.set_visible(false, now);
    assert_eq!(fade.opacity(now), 0);
    assert_eq!(fade.deadline(now), None);
}
