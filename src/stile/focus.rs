use super::{Desktop, stile_command};
use crate::pulse::Rect;
use std::{
    io::{BufReader, Read},
    os::{fd::OwnedFd, unix::net::UnixStream},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::Duration,
};

pub struct FocusGeometry {
    pub output: String,
    instance: String,
    id: String,
    global: Rect,
}

fn geometry(input: impl Read, expected: &str) -> Option<FocusGeometry> {
    let json: serde_json::Value = serde_json::from_reader(input).ok()?;
    let result = &json["result"];
    let window = &result["window"];
    if json["ok"] != true || window["id"] != expected || window["visible"] != true {
        return None;
    }
    let global: Rect = serde_json::from_value(window["requested_rect"].clone()).ok()?;
    if global.width == 0 || global.height == 0 {
        return None;
    }
    Some(FocusGeometry {
        id: expected.to_owned(),
        output: result["output"].as_str()?.to_owned(),
        instance: json["instance"].as_str()?.to_owned(),
        global,
    })
}

impl Desktop {
    pub fn focus_rect(&self, reply: &FocusGeometry) -> Option<Rect> {
        if !self.allows_overlay()
            || self.focused_window() != Some(&reply.id)
            || self.instance.as_deref() != Some(&reply.instance)
        {
            return None;
        }
        let output = self
            .outputs
            .iter()
            .find(|o| o.enabled && o.name == reply.output)?;
        let [x, y] = output
            .position
            .or_else(|| output.full_rect.as_ref().map(|r| [r.x, r.y]))?;
        Some(Rect {
            x: reply.global.x.checked_sub(x)?,
            y: reply.global.y.checked_sub(y)?,
            ..reply.global
        })
    }
}

#[derive(Default)]
struct LookupSlot {
    next: Option<(u64, String)>,
    active: Option<Child>,
}

/// Coalesce queued requests and interrupt obsolete queries. Only one child runs at once.
pub struct FocusLookup {
    slot: Arc<Mutex<LookupSlot>>,
    wake: mpsc::SyncSender<()>,
}

impl FocusLookup {
    pub fn new(notify: impl Fn(u64, FocusGeometry) + Send + 'static) -> Self {
        Self::with_command(stile_command, notify)
    }

    fn with_command(
        command: impl Fn() -> Command + Send + 'static,
        notify: impl Fn(u64, FocusGeometry) + Send + 'static,
    ) -> Self {
        let slot: Arc<Mutex<LookupSlot>> = Arc::default();
        let worker = slot.clone();
        let (wake, rx) = mpsc::sync_channel(1);
        thread::spawn(move || {
            while rx.recv().is_ok() {
                let Some(job) = worker.lock().unwrap().next.clone() else {
                    continue;
                };
                let Ok((reader, out)) = UnixStream::pair() else {
                    continue;
                };
                if reader
                    .set_read_timeout(Some(Duration::from_millis(250)))
                    .is_err()
                {
                    continue;
                }
                let Ok(mut child) = command()
                    .args(["get", "focused"])
                    .stdout(OwnedFd::from(out))
                    .stderr(Stdio::null())
                    .spawn()
                else {
                    continue;
                };
                {
                    let mut slot = worker.lock().unwrap();
                    if slot.next.as_ref() != Some(&job) {
                        drop(slot);
                        let _ = child.kill();
                        let _ = child.wait();
                        continue;
                    }
                    slot.next = None;
                    slot.active = Some(child);
                }
                let (stamp, id) = job;
                let reply = geometry(BufReader::new(reader.take(256 * 1024)), &id);
                let child = worker.lock().unwrap().active.take();
                if let Some(mut child) = child {
                    let _ = child.kill();
                    let _ = child.wait();
                }
                if let Some(reply) = reply {
                    notify(stamp, reply);
                }
            }
        });
        Self { slot, wake }
    }

    pub fn request(&self, generation: u64, id: &str) {
        self.replace(Some((generation, id.to_owned())));
        let _ = self.wake.try_send(());
    }

    pub fn cancel(&self) {
        self.replace(None);
    }

    fn replace(&self, next: Option<(u64, String)>) {
        let mut slot = self.slot.lock().unwrap();
        slot.next = next;
        if let Some(active) = &mut slot.active {
            let _ = active.kill();
        }
    }
}

impl Drop for FocusLookup {
    fn drop(&mut self) {
        self.cancel();
    }
}

#[cfg(test)]
#[path = "../../tests/stile/focus.rs"]
mod tests;
