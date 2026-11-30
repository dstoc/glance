//! Glance follows one ordered CLI stream for all outputs.
mod focus;
pub use focus::{FocusGeometry, FocusLookup};

use serde::Deserialize;
use std::collections::BTreeMap;
use std::io::{self, BufRead, BufReader};
use std::os::unix::process::CommandExt;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
struct Workspace {
    number: u32,
    output: Option<String>,
    visible: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
struct Output {
    name: String,
    enabled: bool,
    position: Option<[i32; 2]>,
    full_rect: Option<Origin>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
struct Origin {
    x: i32,
    y: i32,
}

#[derive(Default, Clone, Debug, PartialEq, Eq)]
enum Change {
    #[default]
    Snapshot,
    Focus,
    Other,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct Desktop {
    #[serde(skip)]
    change: Change,
    instance: Option<String>,
    focused_window: Option<String>,
    workspaces: Vec<Workspace>,
    outputs: Vec<Output>,
    active_modifiers: u32,
    mod_mask: u32,
    locked: bool,
    passthrough: bool,
}

impl Desktop {
    pub fn is_snapshot(&self) -> bool {
        self.change == Change::Snapshot
    }

    pub fn focus_change(&self) -> bool {
        self.change == Change::Focus
    }

    pub fn focused_window(&self) -> Option<&str> {
        self.focused_window.as_deref()
    }

    pub fn visible(&self) -> bool {
        self.active_modifiers & self.mod_mask != 0 && self.allows_overlay()
    }

    pub fn allows_overlay(&self) -> bool {
        !self.locked && !self.passthrough
    }

    /// Active connectors with their allocated workspaces, including visible empty workspaces.
    pub fn panels(&self) -> BTreeMap<String, Vec<(u32, bool)>> {
        let mut panels: BTreeMap<_, Vec<_>> = self
            .outputs
            .iter()
            .filter(|output| output.enabled)
            .map(|output| (output.name.clone(), Vec::new()))
            .collect();
        for ws in &self.workspaces {
            if let Some(rows) = ws.output.as_ref().and_then(|name| panels.get_mut(name)) {
                rows.push((ws.number, ws.visible));
            }
        }
        for rows in panels.values_mut() {
            rows.sort_unstable_by_key(|&(number, _)| number);
        }
        panels
    }
}

#[derive(Deserialize)]
#[serde(tag = "event", content = "data", rename_all = "lowercase")]
enum Event {
    Snapshot(Desktop),
    Focus {
        focused_window: Option<String>,
    },
    Workspace {
        workspaces: Vec<Workspace>,
    },
    Output {
        outputs: Vec<Output>,
    },
    Modifiers {
        active_modifiers: u32,
        mod_mask: u32,
    },
    Lock {
        locked: bool,
    },
    Passthrough {
        passthrough: bool,
    },
}

// Ok means the consumer has stopped. EOF requires a reconnect and a fresh snapshot.
fn follow(input: impl BufRead, mut send: impl FnMut(Desktop) -> bool) -> io::Result<()> {
    let mut state: Option<Desktop> = None;
    for line in input.lines() {
        let event: Event = serde_json::from_str(&line?).map_err(io::Error::other)?;
        if let Some(s) = &mut state {
            s.change = Change::Other;
        }
        match (&mut state, event) {
            (slot, Event::Snapshot(initial)) => *slot = Some(initial),
            (None, _) => return Err(io::Error::other("expected initial Stile snapshot")),
            (Some(s), Event::Focus { focused_window }) => {
                if s.focused_window != focused_window {
                    s.focused_window = focused_window;
                    s.change = Change::Focus;
                }
            }
            (Some(s), Event::Workspace { workspaces }) => s.workspaces = workspaces,
            (Some(s), Event::Output { outputs }) => s.outputs = outputs,
            (
                Some(s),
                Event::Modifiers {
                    active_modifiers,
                    mod_mask,
                },
            ) => {
                s.active_modifiers = active_modifiers;
                s.mod_mask = mod_mask;
            }
            (Some(s), Event::Lock { locked }) => s.locked = locked,
            (Some(s), Event::Passthrough { passthrough }) => s.passthrough = passthrough,
        }
        if !send(state.as_ref().unwrap().clone()) {
            return Ok(());
        }
    }
    Err(io::Error::new(
        io::ErrorKind::UnexpectedEof,
        "Stile disconnected",
    ))
}

type ActiveChild = Arc<Mutex<Option<Child>>>;

fn stile_command() -> Command {
    let mut command = Command::new("stile");
    command.stdin(Stdio::null());
    let parent = std::process::id();
    // An idle subscriber can wait forever on its socket after Glance exits. Set the
    // death signal before exec, then close the race if our parent has already exited.
    // SAFETY: the hook only makes direct system calls and constructs errno-based errors.
    unsafe {
        command.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) < 0 {
                return Err(io::Error::last_os_error());
            }
            if libc::getppid() as u32 != parent {
                return Err(io::Error::from_raw_os_error(libc::ESRCH));
            }
            Ok(())
        });
    }
    command
}

fn connect(child: &mut Option<Child>) -> io::Result<ChildStdout> {
    let mut command = stile_command();
    command
        .args([
            "subscribe",
            "workspace",
            "output",
            "focus",
            "modifiers",
            "lock",
            "passthrough",
        ])
        .stdout(Stdio::piped());
    let running = child.insert(command.spawn()?);
    Ok(running.stdout.take().expect("requested piped stdout"))
}

/// Dropping the subscription interrupts an idle socket read or reconnect delay.
#[must_use]
pub struct Subscription {
    child: ActiveChild,
    cancel: mpsc::Sender<()>,
}

impl Drop for Subscription {
    fn drop(&mut self) {
        let _ = self.cancel.send(());
        if let Some(child) = self.child.lock().unwrap().as_mut() {
            let _ = child.kill();
        }
    }
}

/// The callback runs on the subscription thread; return false when its consumer exits.
pub fn subscribe(send: impl Fn(Desktop) -> bool + Send + 'static) -> Subscription {
    let (cancel, stop) = mpsc::channel();
    let guard = Subscription {
        child: Arc::default(),
        cancel,
    };
    let child = guard.child.clone();
    thread::spawn(move || {
        const INITIAL: Duration = Duration::from_millis(250);
        let mut delay = INITIAL;
        let mut last_error = None;
        loop {
            let input = {
                let mut slot = child.lock().unwrap();
                if stop.try_recv().is_ok() {
                    return;
                }
                connect(&mut slot)
            };
            let result = input.and_then(|stdout| {
                follow(BufReader::new(stdout), |state| {
                    delay = INITIAL;
                    last_error = None;
                    send(state)
                })
            });
            let finished = child.lock().unwrap().take();
            if let Some(mut process) = finished {
                let _ = process.kill();
                let _ = process.wait();
            }
            let Err(error) = result else { return };
            if stop.try_recv().is_ok() || !send(Desktop::default()) {
                return;
            }
            let message = error.to_string();
            if last_error.as_ref() != Some(&message) {
                eprintln!("glance: Stile subscription: {message}; retrying");
                last_error = Some(message);
            }
            if stop.recv_timeout(delay) != Err(mpsc::RecvTimeoutError::Timeout) {
                return;
            }
            delay = (delay * 2).min(Duration::from_secs(4));
        }
    });
    guard
}

#[cfg(test)]
#[path = "../tests/stile/stream.rs"]
mod tests;
