//! What the running black_cat reports about itself, and the lock that keeps it to one copy.
//!
//! The always-running process writes `status.toml` in the runtime directory
//! whenever its state changes, and `log.toml` after each block or tactical
//! pause; the settings window reads both. The runtime directory is cleared at logout.

use std::fs::File;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::config::{Shortcut, format_duration};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Status {
    pub pid: u32,
    pub paused: bool,
    /// Event nodes that could not be opened.
    pub denied: usize,
    pub keyboards: Vec<KeyboardStatus>,
    /// Built-in pointers, blocked together with the built-in keyboard.
    pub touchpads: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KeyboardStatus {
    pub name: String,
    pub built_in: bool,
    pub blocked: bool,
    /// Seconds until the automatic unlock; None while it is off or a key is still held.
    pub unlock_in: Option<u32>,
    /// Critical keys are being dropped (tactical pause).
    pub critical_paused: bool,
}

fn dir() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        // SAFETY: getuid takes no pointer and cannot fail.
        .unwrap_or_else(|| format!("/run/user/{}", unsafe { libc::getuid() }).into())
        .join("black_cat")
}

fn path() -> PathBuf {
    dir().join("status.toml")
}

/// Writes `name` in the runtime directory, renamed into place so the window never reads half a file.
fn write(name: &str, text: String) {
    let (path, tmp) = (dir().join(name), dir().join(format!("{name}.new")));
    if let Err(e) = std::fs::write(&tmp, text).and_then(|()| std::fs::rename(&tmp, &path)) {
        eprintln!("black_cat: cannot write {}: {e}", path.display());
    }
}

impl Status {
    pub fn write(&self) {
        write("status.toml", toml::to_string(self).expect("status serializes"));
    }

    pub fn remove() {
        let _ = std::fs::remove_file(path());
    }

    /// The running black_cat's status, or None when it is not running.
    pub fn read() -> Option<Self> {
        if !is_running() {
            return None;
        }
        toml::from_str(&std::fs::read_to_string(path()).ok()?).ok()
    }

    /// One line for the tray tooltip and menu: what is blocked and when it unlocks.
    pub fn summary(&self, shortcut: &Shortcut) -> String {
        if self.paused {
            return "Paused".into();
        }
        let blocked: Vec<String> = self
            .keyboards
            .iter()
            .filter(|k| k.blocked)
            .map(|k| {
                let what = if k.built_in && !self.touchpads.is_empty() {
                    format!("{} and touchpad", k.name)
                } else {
                    k.name.clone()
                };
                match k.unlock_in {
                    Some(s) => format!("{what} blocked, unlocks in {}", format_duration(s)),
                    None => format!("{what} blocked, {shortcut} unlocks"),
                }
            })
            .collect();
        if blocked.is_empty() {
            let n = self.keyboards.len();
            format!("Watching {n} keyboard{}", if n == 1 { "" } else { "s" })
        } else {
            blocked.join("; ")
        }
    }
}

/// The last blocks and tactical pauses, oldest first.
#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Log {
    #[serde(default)]
    pub event: Vec<Event>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum EventKind {
    Block,
    TacticalPause,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Event {
    /// Unix time, seconds.
    pub at: i64,
    pub keyboard: String,
    pub kind: EventKind,
    pub score: f64,
    pub threshold: f64,
    /// The presses whose terms add up to the score, oldest first.
    pub keys: Vec<Press>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Press {
    /// evdev key code; None unless the settings ask to save keys.
    pub key: Option<u16>,
    /// Milliseconds after the first press.
    pub at_ms: u32,
    /// None while the key was still down.
    pub held_ms: Option<u32>,
}

const LOG_EVENTS: usize = 100;

impl Log {
    /// The log so far; empty when there is none.
    pub fn read() -> Self {
        std::fs::read_to_string(dir().join("log.toml")).ok().and_then(|t| toml::from_str(&t).ok()).unwrap_or_default()
    }

    pub fn push(&mut self, event: Event) {
        self.event.push(event);
        let extra = self.event.len().saturating_sub(LOG_EVENTS);
        self.event.drain(..extra);
    }

    /// Removes the saved keys and returns whether there were any.
    pub fn forget_keys(&mut self) -> bool {
        let mut any = false;
        for press in self.event.iter_mut().flat_map(|e| &mut e.keys) {
            any |= press.key.take().is_some();
        }
        any
    }

    pub fn write(&self) {
        write("log.toml", toml::to_string(self).expect("log serializes"));
    }
}

/// Holds the single-instance lock for as long as the returned file lives,
/// or returns None when another black_cat holds it.
pub fn lock_instance() -> std::io::Result<Option<File>> {
    std::fs::create_dir_all(dir())?;
    let file = File::create(dir().join("lock"))?;
    Ok(file.try_lock().is_ok().then_some(file))
}

fn is_running() -> bool {
    matches!(lock_instance(), Ok(None))
}

/// Stops the running black_cat. Returns false when none is running.
pub fn quit_running() -> bool {
    let Some(status) = Status::read() else { return false };
    // SAFETY: plain signal to a pid that holds our lock.
    unsafe { libc::kill(status.pid as libc::pid_t, libc::SIGTERM) == 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keyboard(name: &str, built_in: bool, blocked: bool, unlock_in: Option<u32>) -> KeyboardStatus {
        KeyboardStatus { name: name.into(), built_in, blocked, unlock_in, critical_paused: false }
    }

    #[test]
    fn summary_names_blocked_devices_and_unlock_time() {
        let shortcut = Shortcut::default();
        let mut status = Status {
            keyboards: vec![keyboard("Laptop", true, true, Some(12)), keyboard("K860", false, false, None)],
            touchpads: vec!["Touchpad".into()],
            ..Status::default()
        };
        assert_eq!(status.summary(&shortcut), "Laptop and touchpad blocked, unlocks in 0:12");
        status.keyboards[0].blocked = false;
        assert_eq!(status.summary(&shortcut), "Watching 2 keyboards");
        status.keyboards[1] = keyboard("K860", false, true, None);
        assert_eq!(status.summary(&shortcut), "K860 blocked, Ctrl+Alt+L unlocks");
        status.paused = true;
        assert_eq!(status.summary(&shortcut), "Paused");
    }

    #[test]
    fn log_keeps_the_last_events_and_reads_back() {
        let mut log = Log::default();
        for at in 0..=LOG_EVENTS as i64 {
            log.push(Event {
                at,
                keyboard: "K860".into(),
                kind: EventKind::TacticalPause,
                score: 2.5,
                threshold: 2.2,
                keys: vec![
                    Press { key: Some(32), at_ms: 0, held_ms: Some(300) },
                    Press { key: None, at_ms: 2, held_ms: None },
                ],
            });
        }
        assert_eq!(log.event.len(), LOG_EVENTS);
        assert_eq!(log.event[0].at, 1);
        assert_eq!(toml::from_str::<Log>(&toml::to_string(&log).unwrap()).unwrap(), log);
        assert!(log.forget_keys());
        assert!(!log.forget_keys());
        assert!(!toml::to_string(&log).unwrap().contains("key ="));
    }
}
