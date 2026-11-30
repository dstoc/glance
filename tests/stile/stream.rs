use super::*;
use serde_json::{Value, json};
use std::io::Cursor;

fn snapshot() -> Value {
    json!({"event":"snapshot","revision":8,"data":{
        "locked":false,"passthrough":false,"active_modifiers":64,"mod_mask":64,
        "outputs":[{"name":"DP-1","enabled":true},{"name":"eDP-1","enabled":true}],
        "workspaces":[
            {"number":9,"output":"DP-1","visible":false},
            {"number":2,"output":"eDP-1","visible":true},
            {"number":1,"output":"DP-1","visible":true},
            {"number":5,"output":null,"visible":false}
        ]
    }})
}

fn replay(events: &[Value]) -> (Vec<Desktop>, io::Error) {
    let lines = events
        .iter()
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    let mut states = Vec::new();
    let error = follow(Cursor::new(lines), |state| {
        states.push(state);
        true
    })
    .unwrap_err();
    (states, error)
}

#[test]
fn handles_shared_revisions_parking_and_output_reassignment() {
    let (s, error) = replay(&[
        snapshot(),
        json!({"event":"workspace","revision":9,"data":{"workspaces":[
            {"number":2,"output":"DP-1","visible":true}, {"number":9,"output":"DP-1","visible":false}
        ]}}),
        json!({"event":"output","revision":9,"data":{"outputs":[
            {"name":"DP-1","enabled":true},{"name":"eDP-1","enabled":false}
        ]}}),
    ]);
    assert_eq!(error.kind(), io::ErrorKind::UnexpectedEof);
    assert_eq!(s[0].panels()["DP-1"], [(1, true), (9, false)]);
    assert_eq!(s[0].panels()["eDP-1"], [(2, true)]);
    assert_eq!(
        s[2].panels(),
        [("DP-1".into(), vec![(2, true), (9, false)])].into()
    );
}

#[test]
fn evaluates_held_mod_on_snapshot_lock_passthrough_reload_and_release() {
    let (states, _) = replay(&[
        snapshot(),
        json!({"event":"lock","data":{"locked":true}}),
        json!({"event":"passthrough","data":{"passthrough":true}}),
        json!({"event":"lock","data":{"locked":false}}),
        json!({"event":"passthrough","data":{"passthrough":false}}),
        json!({"event":"modifiers","data":{"active_modifiers":64,"mod_mask":8}}),
        json!({"event":"modifiers","data":{"active_modifiers":8,"mod_mask":8}}),
        json!({"event":"modifiers","data":{"active_modifiers":0,"mod_mask":8}}),
    ]);
    assert_eq!(
        states.iter().map(Desktop::visible).collect::<Vec<_>>(),
        [true, false, false, false, true, false, true, false]
    );
}

#[test]
fn incomplete_streams_cannot_revive_old_state() {
    assert!(!Desktop::default().visible());
    assert!(Desktop::default().panels().is_empty());
    let (states, _) = replay(&[json!({"event":"lock","data":{"locked":false}})]);
    assert!(states.is_empty());
    let mut partial = snapshot();
    partial["data"].as_object_mut().unwrap().remove("locked");
    assert!(replay(&[partial]).0.is_empty());
}

#[test]
fn only_new_focus_events_pulse_and_reconnections_start_from_baseline() {
    let mut initial = snapshot();
    initial["data"]["focused_window"] = "w1".into();
    let focus = |id: Value| json!({"event":"focus","data":{"focused_window":id}});
    let (states, _) = replay(&[
        initial.clone(),
        focus("w1".into()),
        focus("w2".into()),
        json!({"event":"modifiers","data":{"active_modifiers":0,"mod_mask":64}}),
        focus(Value::Null),
        initial,
    ]);
    assert_eq!(
        states
            .iter()
            .map(|s| (s.is_snapshot(), s.focus_change(), s.focused_window()))
            .collect::<Vec<_>>(),
        [
            (true, false, Some("w1")),
            (false, false, Some("w1")),
            (false, true, Some("w2")),
            (false, false, Some("w2")),
            (false, true, None),
            (true, false, Some("w1"))
        ]
    );
    assert!(Desktop::default().is_snapshot());
}
