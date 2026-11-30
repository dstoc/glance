use super::*;
use serde_json::{Value, json};

fn desktop() -> Desktop {
    serde_json::from_value(json!({
        "instance":"manager","focused_window":"w2","locked":false,"passthrough":false,
        "mod_mask":64,"active_modifiers":0,"workspaces":[],
        "outputs":[{"name":"DP-2","enabled":true,"position":[-1920,1080],"scale":1.5}]
    }))
    .unwrap()
}

fn focused() -> Value {
    json!({"ok":true,"instance":"manager","result":{"output":"DP-2","window":{
        "id":"w2","visible":true,"requested_rect":{"x":-1820,"y":1130,"width":800,"height":450}
    }}})
}

#[test]
fn maps_global_logical_rect_to_the_enabled_connector() {
    let reply = geometry(focused().to_string().as_bytes(), "w2").unwrap();
    let mut desktop = desktop();
    let expected = Some(Rect {
        x: 100,
        y: 50,
        width: 800,
        height: 450,
    });
    assert_eq!(desktop.focus_rect(&reply), expected);
    desktop.outputs[0].position = None;
    assert!(desktop.focus_rect(&reply).is_none());
    desktop.outputs[0].full_rect = Some(crate::stile::Origin { x: -1920, y: 1080 });
    assert_eq!(desktop.focus_rect(&reply), expected);
    desktop.outputs[0].enabled = false;
    assert!(desktop.focus_rect(&reply).is_none());
}

#[test]
fn ignores_raced_or_invalid_queries() {
    let bytes = focused().to_string();
    assert!(geometry(bytes.as_bytes(), "w1").is_none());
    let reply = geometry(bytes.as_bytes(), "w2").unwrap();
    let mut desktop = desktop();
    desktop.focused_window = None;
    assert!(desktop.focus_rect(&reply).is_none());
    desktop.focused_window = Some("w2".into());
    desktop.locked = true;
    assert!(desktop.focus_rect(&reply).is_none());
    desktop.locked = false;
    desktop.instance = Some("replacement".into());
    assert!(desktop.focus_rect(&reply).is_none());
    let mut invisible = focused();
    invisible["result"]["window"]["visible"] = false.into();
    assert!(geometry(invisible.to_string().as_bytes(), "w2").is_none());
}

#[test]
fn replacing_a_stalled_lookup_delivers_the_new_geometry() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let (started, running) = mpsc::sync_channel(1);
    let (notify, result) = mpsc::channel();
    let count = AtomicUsize::new(0);
    let reply = focused().to_string();
    let lookup = FocusLookup::with_command(
        move || {
            if count.fetch_add(1, Ordering::Relaxed) == 0 {
                started.send(()).unwrap();
                // exec keeps the sleeping process in the child slot so cancellation reaps it.
                let mut cmd = Command::new("sh");
                cmd.args(["-c", "exec sleep 10"]);
                cmd
            } else {
                let mut cmd = Command::new("sh");
                cmd.args(["-c", r#"printf %s "$0""#, &reply]);
                cmd
            }
        },
        move |stamp, reply| {
            notify.send((stamp, reply)).unwrap();
        },
    );
    lookup.request(10, "w1");
    running.recv_timeout(Duration::from_secs(3)).unwrap();
    lookup.request(11, "w2");
    let (stamp, reply) = result.recv_timeout(Duration::from_secs(3)).unwrap();
    assert_eq!(stamp, 11);
    assert_eq!(reply.id, "w2");
}
