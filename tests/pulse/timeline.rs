use super::*;

fn target(output: &str, x: i32) -> FocusTarget {
    FocusTarget {
        output: output.into(),
        rect: Rect {
            x,
            y: 20,
            width: 640,
            height: 480,
        },
    }
}

#[test]
fn interrupted_wave_freezes_and_fades_while_new_output_starts() {
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    let mut pulses = Pulses::default();
    pulses.start(target("DP-1", 12), at(0));
    let original = pulses.samples("DP-1", at(90))[1].unwrap();
    pulses.retire(at(90));
    pulses.start(target("eDP-1", 100), at(95));

    let [Some(tail), None] = pulses.samples("DP-1", at(90)) else {
        panic!("expected tail")
    };
    assert_eq!(tail, original);
    let fading = pulses.samples("DP-1", at(110))[0].unwrap();
    assert_eq!(fading.age, original.age);
    assert_eq!(fading.gain, 0.5);
    let fresh = pulses.samples("eDP-1", at(95))[1].unwrap();
    assert_eq!((fresh.age, fresh.gain), (0.0, 1.0));
    assert_eq!(pulses.deadline(at(95)), Some(at(130)));
    assert_eq!(pulses.samples("DP-1", at(130)), [None, None]);
    assert_eq!(pulses.deadline(at(130)), Some(at(395)));
    assert_eq!(pulses.samples("eDP-1", at(395)), [None, None]);
    assert_eq!(pulses.deadline(at(395)), None);
}

#[test]
fn rapid_focus_changes_keep_only_the_latest_two_rectangles() {
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    let mut pulses = Pulses::default();
    for (ms, x) in [(0, 1), (20, 2), (35, 3)] {
        pulses.start(target("DP-1", x), at(ms));
    }
    let [Some(fading), Some(active)] = pulses.samples("DP-1", at(35)) else {
        panic!("expected both waves")
    };
    assert_eq!((fading.rect.x, active.rect.x), (2, 3));
    assert_eq!(pulses.samples("eDP-1", at(35)), [None, None]);
    pulses.clear();
    assert_eq!(pulses.samples("DP-1", at(35)), [None, None]);
    assert_eq!(pulses.deadline(at(35)), None);
}

#[test]
fn retiring_an_expired_wave_does_not_resurrect_it() {
    let start = Instant::now();
    let end = start + DEFAULT_DURATION;
    let mut pulses = Pulses::default();
    pulses.start(target("DP-1", 1), start);
    pulses.retire(end);
    assert_eq!(pulses.samples("DP-1", end), [None, None]);
    assert_eq!(pulses.deadline(end), None);
}

#[test]
fn retired_outputs_cannot_resume_a_pulse_after_hotplug() {
    let start = Instant::now();
    let switched = start + Duration::from_millis(50);
    let mut pulses = Pulses::default();
    pulses.start(target("DP-1", 1), start);
    pulses.start(target("DP-2", 2), switched);
    pulses.retain_outputs(|o| o == "DP-1");
    assert!(pulses.samples("DP-1", switched)[0].is_some());
    assert_eq!(pulses.samples("DP-2", switched), [None, None]);
    pulses.retain_outputs(|o| o == "DP-2");
    assert_eq!(pulses.samples("DP-1", switched), [None, None]);
    assert_eq!(pulses.samples("DP-2", switched), [None, None]);
    assert_eq!(pulses.deadline(switched), None);
}

#[test]
fn configured_duration_applies_to_new_pulses_and_keeps_the_tail_length() {
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    let mut pulses = Pulses::default();
    pulses.set_duration(Duration::from_millis(600));
    pulses.start(target("DP-1", 1), start);
    pulses.set_duration(Duration::from_millis(100));
    assert_eq!(pulses.samples("DP-1", at(300))[1].unwrap().age, 0.5);
    pulses.start(target("DP-1", 2), at(300));
    let [Some(tail), Some(active)] = pulses.samples("DP-1", at(320)) else {
        panic!("expected both pulses")
    };
    assert_eq!((tail.age, tail.gain), (0.5, 0.5));
    assert!((active.age - 0.2).abs() < f32::EPSILON);
    assert_eq!(pulses.deadline(at(340)), Some(at(400)));
    assert_eq!(pulses.samples("DP-1", at(400)), [None; 2]);
    pulses.clear();
    pulses.start(target("DP-1", 3), at(500));
    assert_eq!(pulses.deadline(at(500)), Some(at(600)));
}
