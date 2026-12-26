//! Input engine: owns the keyboards, the virtual keyboard and each keyboard's block.
//!
//! Every physical keyboard is grabbed for as long as black_cat runs and its
//! events are re-sent through one virtual keyboard. Blocking a keyboard just
//! stops forwarding its keys, and a tactical pause drops single critical keys.
//! If the process dies, the kernel drops the grabs and the keyboards work
//! directly again.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, bail, ensure};
use evdev::{BusType, Device, EventStream, EventType, InputEvent, KeyCode as K};
use inotify::{Inotify, WatchMask};
use ksni::TrayMethods;
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::mpsc;
use tokio::time::MissedTickBehavior;
use tokio_stream::{StreamExt, StreamMap};

use crate::access::{Seat, is_setgid, with_input_group};
use crate::config::Config;
use crate::detect::{Guard, Verdict};
use crate::status::{Event, EventKind, KeyboardStatus, Log, Press, Status};
use crate::tray::{Action, IconState, Tray};
use crate::uinput::{self, VirtualKeyboard};

enum Kind {
    Keyboard {
        built_in: bool,
    },
    /// The laptop's own touchpad or pointing stick.
    BuiltInPointer,
    Other,
}

fn classify(dev: &Device) -> Kind {
    let bus = dev.input_id().bus_type();
    if bus == BusType::BUS_VIRTUAL || dev.name() == Some(uinput::NAME) {
        return Kind::Other;
    }
    let Some(keys) = dev.supported_keys() else { return Kind::Other };
    if keys.contains(K::KEY_A) && keys.contains(K::KEY_SPACE) {
        return Kind::Keyboard { built_in: bus == BusType::BUS_I8042 };
    }
    let pointer = keys.contains(K::BTN_TOUCH) || keys.contains(K::BTN_LEFT);
    if pointer && (bus == BusType::BUS_I8042 || bus == BusType::BUS_I2C) {
        return Kind::BuiltInPointer;
    }
    Kind::Other
}

struct Keyboard {
    name: String,
    built_in: bool,
    guard: Guard,
    /// Keys down on this keyboard, forwarded or not.
    held: HashSet<u16>,
    /// Keys of this keyboard that are down on the virtual keyboard.
    forwarded: HashSet<u16>,
}

impl Keyboard {
    /// Seconds until the automatic unlock; None while it is off, a key is held or nothing is blocked.
    fn unlock_in(&self, now: f64, cfg: &Config) -> Option<f64> {
        if !cfg.auto_unlock || !self.guard.blocked() {
            return None;
        }
        self.guard.unlock_in(now, f64::from(cfg.auto_unlock_seconds), !self.held.is_empty())
    }
}

struct Engine {
    cfg: Config,
    virt: VirtualKeyboard,
    streams: StreamMap<PathBuf, EventStream>,
    keyboards: HashMap<PathBuf, Keyboard>,
    pointers: HashMap<PathBuf, Device>,
    pointers_grabbed: bool,
    denied: HashSet<PathBuf>,
    /// Our user's session is in front; without that the keyboards are left alone.
    active: bool,
    pending: Vec<(u16, u16, i32)>,
    leds: HashMap<u16, i32>,
    paused: bool,
    /// The keyboard of the last forwarded key press (or the last block): the tray icon shows its state.
    last_used: Option<PathBuf>,
    started: Instant,
    tray: Option<ksni::Handle<Tray>>,
    shown: Option<(Status, IconState)>,
    log: Log,
    /// The log has events not yet written.
    log_unsaved: bool,
}

pub async fn run() -> anyhow::Result<()> {
    let seat = async {
        let seat = Seat::connect().await?;
        let ours = seat.is_ours().await?;
        zbus::Result::Ok((seat, ours))
    };
    let (seat, active) = match seat.await {
        Ok((seat, ours)) => (Some(seat), ours),
        Err(e) if is_setgid() => {
            return Err(e).context("cannot ask the login service who is using this computer");
        }
        Err(e) => {
            eprintln!("black_cat: cannot follow user switching ({e})");
            (None, true)
        }
    };
    ensure!(active || !is_setgid(), "only the user sitting at this computer can start black_cat");
    let mut switches = match &seat {
        Some(seat) => Some(seat.switches().await),
        None => None,
    };

    let virt = VirtualKeyboard::create().context(
        "cannot create the virtual keyboard: /dev/uinput must be writable by the 'input' group \
         (restart the computer; if you installed the tarball, first add the udev rule from the README)",
    )?;
    let inotify = Inotify::init().context("cannot watch /dev/input")?;
    inotify.watches().add("/dev/input", WatchMask::CREATE | WatchMask::ATTRIB | WatchMask::DELETE)?;
    let mut hotplug = inotify.into_event_stream([0u8; 4096])?;

    std::fs::create_dir_all(Config::dir())?;
    let config_watch = Inotify::init().context("cannot watch the config directory")?;
    config_watch.watches().add(Config::dir(), WatchMask::CLOSE_WRITE | WatchMask::MOVED_TO)?;
    let mut config_changes = config_watch.into_event_stream([0u8; 1024])?;

    let mut terminate = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;

    let mut engine = Engine::new(Config::load(), virt, Log::read());
    engine.forget_keys();

    engine.active = active;

    let nodes = if active { event_nodes()? } else { Vec::new() };
    for path in &nodes {
        ready_to_grab(path).await;
    }
    for path in nodes {
        engine.add(path);
    }
    if engine.keyboards.is_empty() && !engine.denied.is_empty() {
        bail!(
            "cannot read /dev/input/event*: your user must be in the 'input' group \
             (sudo usermod -aG input $USER, then log out and back in)"
        );
    }

    let (actions_tx, mut actions) = mpsc::unbounded_channel();
    let tray = Tray { icon: IconState::Watching, summary: String::new(), any_blocked: false, tx: actions_tx };
    // Without a tray host yet (the AppIndicator extension still loading), the
    // icon registers as soon as one appears.
    match tray.assume_sni_available(true).spawn().await {
        Ok(handle) => engine.tray = Some(handle),
        Err(e) => eprintln!("black_cat: no tray icon ({e}); the unlock shortcut and automatic unlock still work"),
    }
    engine.publish();

    let (ready_tx, mut ready) = mpsc::unbounded_channel();
    let mut tick = tokio::time::interval(Duration::from_millis(50));
    // The timer rests while nothing needs it; the default would then make up for every tick it missed.
    tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            Some((path, result)) = engine.streams.next() => match result {
                Ok(ev) => engine.handle(&path, ev),
                Err(_) => engine.remove(&path),
            },
            leds = engine.virt.read_leds() => engine.mirror_leds(leds?),
            Some(Ok(change)) = hotplug.next() => {
                let Some(name) = change.name else { continue };
                let path = Path::new("/dev/input").join(name);
                if !is_event_node(&path) {
                    continue;
                }
                if change.mask.contains(inotify::EventMask::DELETE) {
                    engine.remove(&path);
                } else if engine.active {
                    add_when_ready(path, &ready_tx);
                }
            },
            Some(_) = async {
                match &mut switches {
                    Some(switches) => switches.next().await,
                    None => std::future::pending().await,
                }
            } => {
                let ours = match &seat {
                    Some(seat) => seat.is_ours().await.unwrap_or(false),
                    None => true,
                };
                if ours && !engine.active {
                    event_nodes()?.into_iter().for_each(|path| add_when_ready(path, &ready_tx));
                }
                engine.set_active(ours);
            },
            Some(path) = ready.recv() => engine.add(path),
            Some(Ok(change)) = config_changes.next() => {
                if change.name.is_some_and(|n| n == "config.toml") {
                    engine.reload();
                }
            },
            Some(action) = actions.recv() => match action {
                Action::UnlockAll => engine.unlock_all(),
                Action::SetPaused(on) => engine.set_paused(on),
                Action::Quit => break,
            },
            _ = terminate.recv() => break,
            _ = interrupt.recv() => break,
            _ = tick.tick(), if engine.needs_tick() => engine.tick(),
        }
        engine.publish();
    }
    Status::remove();
    Ok(())
}

fn is_event_node(path: &Path) -> bool {
    path.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("event"))
}

fn event_nodes() -> std::io::Result<Vec<PathBuf>> {
    let mut nodes: Vec<PathBuf> = std::fs::read_dir("/dev/input")?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| is_event_node(p))
        .collect();
    nodes.sort();
    Ok(nodes)
}

/// Sends `path` once its device can be added. Waits on its own task: the other keyboards' keys
/// pass through the engine's loop.
fn add_when_ready(path: PathBuf, ready: &mpsc::UnboundedSender<PathBuf>) {
    let ready = ready.clone();
    tokio::spawn(async move {
        ready_to_grab(&path).await;
        let _ = ready.send(path);
    });
}

/// Waits, for at most 2 seconds, until no key is down on the keyboard at `path` and nobody else
/// holds it. Grabbing it while a key is down (the Enter that started us) would leave that key stuck
/// down in the compositor, and after switching users the other user's black_cat may still be letting go.
async fn ready_to_grab(path: &Path) {
    let Ok(mut dev) = with_input_group(|| Device::open(path)) else { return };
    if !matches!(classify(&dev), Kind::Keyboard { .. }) {
        return;
    }
    for _ in 0..40 {
        // The trial grab ends when `dev` is dropped.
        if dev.get_key_state().map_or(true, |keys| keys.iter().next().is_none()) && dev.grab().is_ok() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

impl Engine {
    fn new(cfg: Config, virt: VirtualKeyboard, log: Log) -> Self {
        Self {
            cfg,
            virt,
            streams: StreamMap::new(),
            keyboards: HashMap::new(),
            pointers: HashMap::new(),
            pointers_grabbed: false,
            denied: HashSet::new(),
            active: true,
            pending: Vec::new(),
            leds: HashMap::new(),
            paused: false,
            last_used: None,
            started: Instant::now(),
            tray: None,
            shown: None,
            log,
            log_unsaved: false,
        }
    }

    fn now(&self) -> f64 {
        self.started.elapsed().as_secs_f64()
    }

    fn add(&mut self, path: PathBuf) {
        if !self.active || self.keyboards.contains_key(&path) || self.pointers.contains_key(&path) {
            return;
        }
        let mut dev = match with_input_group(|| Device::open(&path)) {
            Ok(dev) => dev,
            Err(e) => {
                if e.kind() == std::io::ErrorKind::PermissionDenied {
                    self.denied.insert(path);
                }
                return;
            }
        };
        self.denied.remove(&path);
        match classify(&dev) {
            Kind::Keyboard { built_in } => {
                let name = dev.name().unwrap_or("Keyboard").split_whitespace().collect::<Vec<_>>().join(" ");
                if let Err(e) = dev.grab() {
                    eprintln!("black_cat: cannot grab {name} ({e}); is another keyboard blocker running?");
                    return;
                }
                let leds: Vec<InputEvent> =
                    self.leds.iter().map(|(&code, &value)| InputEvent::new(EventType::LED.0, code, value)).collect();
                let _ = dev.send_events(&leds);
                if let Ok(stream) = dev.into_event_stream() {
                    eprintln!("black_cat: watching {name}");
                    self.streams.insert(path.clone(), stream);
                    let keyboard = Keyboard {
                        name,
                        built_in,
                        guard: Guard::new(&self.cfg),
                        held: HashSet::new(),
                        forwarded: HashSet::new(),
                    };
                    self.keyboards.insert(path, keyboard);
                }
            }
            Kind::BuiltInPointer => {
                if self.pointers_grabbed {
                    let _ = dev.grab();
                }
                self.pointers.insert(path, dev);
            }
            Kind::Other => {}
        }
    }

    fn remove(&mut self, path: &Path) {
        self.streams.remove(path);
        self.pointers.remove(path);
        self.denied.remove(path);
        if let Some(kb) = self.keyboards.remove(path) {
            eprintln!("black_cat: lost {}", kb.name);
            // Keys it had down would otherwise stay down on the virtual keyboard.
            self.release(kb.forwarded);
            self.sync_pointers();
        }
    }

    /// Lets go of every device when another user's session comes to the front.
    fn set_active(&mut self, active: bool) {
        self.active = active;
        if !active {
            let paths: Vec<PathBuf> = self.keyboards.keys().cloned().collect();
            paths.iter().for_each(|path| self.remove(path));
            self.pointers.clear();
        }
    }

    /// Drops the key names from the log unless the settings ask to keep them.
    fn forget_keys(&mut self) {
        if !self.cfg.log_keys {
            self.log_unsaved |= self.log.forget_keys();
        }
    }

    /// Sends the events waiting for the end of their report.
    fn flush(&mut self) {
        if !self.pending.is_empty() {
            let _ = self.virt.emit(&self.pending);
            self.pending.clear();
        }
    }

    fn release(&mut self, keys: HashSet<u16>) {
        // A press still waiting would arrive after its release and stay down.
        self.flush();
        let release: Vec<_> = keys.into_iter().map(|code| (EventType::KEY.0, code, 0)).collect();
        if !release.is_empty() {
            let _ = self.virt.emit(&release);
        }
    }

    fn mirror_leds(&mut self, leds: Vec<(u16, i32)>) {
        for (code, value) in leds {
            self.leds.insert(code, value);
            let ev = InputEvent::new(EventType::LED.0, code, value);
            for (_, stream) in self.streams.iter_mut() {
                let _ = stream.device_mut().send_events(&[ev]);
            }
        }
    }

    fn handle(&mut self, path: &Path, ev: InputEvent) {
        let Some(blocked) = self.keyboards.get(path).map(|k| k.guard.blocked()) else { return };
        match ev.event_type() {
            EventType::SYNCHRONIZATION if ev.code() == 0 => self.flush(),
            EventType::MISC if !blocked => self.pending.push((EventType::MISC.0, ev.code(), ev.value())),
            EventType::KEY => self.key(path, ev.code(), ev.value()),
            // LED events are our own writes echoed back; forwarding them loops.
            _ => {}
        }
    }

    fn key(&mut self, path: &Path, code: u16, value: i32) {
        let now = self.now();
        let any_blocked = self.keyboards.values().any(|k| k.guard.blocked());
        let paused = self.paused;
        let Some(kb) = self.keyboards.get_mut(path) else { return };
        match value {
            1 => kb.held.insert(code),
            0 => kb.held.remove(&code),
            _ => false,
        };
        // Matched on this keyboard's own keys, so a cat on another keyboard cannot spoil it.
        if value == 1 && any_blocked && self.cfg.shortcut.matches(&kb.held, code) {
            self.unlock_all();
            return;
        }
        // Releases and repeats follow their press: forwarded only if it was.
        let forward = match value {
            1 => match if paused { Verdict::Forward } else { kb.guard.press(code, now) } {
                Verdict::Forward => kb.forwarded.insert(code) || true,
                Verdict::Drop => false,
                Verdict::Pause => {
                    self.record(path, EventKind::TacticalPause);
                    false
                }
                Verdict::Block => {
                    self.block(path);
                    false
                }
            },
            0 => {
                kb.guard.release(code, now);
                kb.forwarded.remove(&code)
            }
            _ => kb.forwarded.contains(&code),
        };
        if forward {
            self.pending.push((EventType::KEY.0, code, value));
            if value == 1 {
                self.last_used = Some(path.to_path_buf());
            }
        }
    }

    /// True while time alone can change something: a held key's score, an unlock countdown or
    /// the end of a tactical pause that is still shown.
    fn needs_tick(&self) -> bool {
        self.keyboards.values().any(|k| k.guard.blocked() || !k.held.is_empty())
            || self.shown.as_ref().is_some_and(|(status, _)| status.keyboards.iter().any(|k| k.critical_paused))
    }

    fn tick(&mut self) {
        let now = self.now();
        let mut block = Vec::new();
        let mut unlock = Vec::new();
        for (path, kb) in &mut self.keyboards {
            if kb.guard.blocked() {
                if kb.unlock_in(now, &self.cfg) == Some(0.0) {
                    unlock.push(path.clone());
                }
            } else if !self.paused && kb.guard.tick(now) {
                block.push(path.clone());
            }
        }
        block.iter().for_each(|path| self.block(path));
        unlock.iter().for_each(|path| self.unlock(path));
    }

    /// Called once the guard has blocked: releases what this keyboard holds
    /// down, or the focused app auto-repeats it forever.
    fn block(&mut self, path: &Path) {
        let Some(kb) = self.keyboards.get_mut(path) else { return };
        eprintln!("black_cat: blocked {}", kb.name);
        let held = std::mem::take(&mut kb.forwarded);
        self.release(held);
        self.record(path, EventKind::Block);
        self.last_used = Some(path.to_path_buf());
        self.sync_pointers();
    }

    /// Adds a block or tactical pause of this keyboard, and the presses behind it, to the log.
    fn record(&mut self, path: &Path, kind: EventKind) {
        let Some(kb) = self.keyboards.get(path) else { return };
        let (score, presses) = kb.guard.evidence();
        let first = presses.first().map_or(0.0, |p| p.down);
        let ms = |seconds: f64| (seconds * 1000.0).round() as u32;
        let threshold = match kind {
            EventKind::Block => kb.guard.block_at,
            EventKind::TacticalPause => kb.guard.pause_at,
        };
        let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        let keys = presses
            .iter()
            .map(|p| Press {
                key: self.cfg.log_keys.then_some(p.code),
                at_ms: ms(p.down - first),
                held_ms: p.up.map(|up| ms(up - p.down)),
            })
            .collect();
        self.log.push(Event { at, keyboard: kb.name.clone(), kind, score, threshold, keys });
        self.log_unsaved = true;
    }

    fn unlock(&mut self, path: &Path) {
        let Some(kb) = self.keyboards.get_mut(path) else { return };
        if kb.guard.blocked() {
            eprintln!("black_cat: unlocked {}", kb.name);
        }
        kb.guard.unblock();
        self.sync_pointers();
    }

    fn unlock_all(&mut self) {
        let paths: Vec<PathBuf> = self.keyboards.keys().cloned().collect();
        paths.iter().for_each(|path| self.unlock(path));
    }

    fn set_paused(&mut self, on: bool) {
        self.unlock_all();
        self.paused = on;
    }

    fn reload(&mut self) {
        self.cfg = Config::load();
        self.forget_keys();
        for kb in self.keyboards.values_mut() {
            kb.guard.configure(&self.cfg);
        }
    }

    /// The built-in pointers are grabbed exactly while a built-in keyboard is blocked.
    fn sync_pointers(&mut self) {
        let want = self.keyboards.values().any(|k| k.built_in && k.guard.blocked());
        if want == self.pointers_grabbed {
            return;
        }
        for dev in self.pointers.values_mut() {
            let _ = if want { dev.grab() } else { dev.ungrab() };
        }
        self.pointers_grabbed = want;
    }

    fn status(&self) -> (Status, IconState) {
        let now = self.now();
        let mut keyboards: Vec<KeyboardStatus> = self
            .keyboards
            .values()
            .map(|k| KeyboardStatus {
                name: k.name.clone(),
                built_in: k.built_in,
                blocked: k.guard.blocked(),
                unlock_in: k.unlock_in(now, &self.cfg).map(|s| s.ceil() as u32),
                critical_paused: k.guard.critical_paused(now),
            })
            .collect();
        keyboards.sort_by(|a, b| a.name.cmp(&b.name));
        let mut touchpads: Vec<String> =
            self.pointers.values().map(|d| d.name().unwrap_or("Touchpad").trim().to_string()).collect();
        touchpads.sort();
        let status =
            Status { pid: std::process::id(), paused: self.paused, denied: self.denied.len(), keyboards, touchpads };
        let last_blocked =
            self.last_used.as_ref().and_then(|p| self.keyboards.get(p)).is_some_and(|k| k.guard.blocked());
        let icon = match (self.paused, last_blocked) {
            (true, _) => IconState::Paused,
            (false, true) => IconState::Blocked,
            (false, false) => IconState::Watching,
        };
        (status, icon)
    }

    /// Writes the log and the status file, and updates the tray, when anything they show changed.
    fn publish(&mut self) {
        if std::mem::take(&mut self.log_unsaved) {
            self.log.write();
        }
        let shown = self.status();
        if self.shown.as_ref() == Some(&shown) {
            return;
        }
        let (status, icon) = &shown;
        status.write();
        if let Some(handle) = self.tray.clone() {
            let (icon, summary) = (*icon, status.summary(&self.cfg.shortcut));
            let any_blocked = status.keyboards.iter().any(|k| k.blocked);
            tokio::spawn(async move {
                handle
                    .update(move |t: &mut Tray| {
                        t.icon = icon;
                        t.summary = summary;
                        t.any_blocked = any_blocked;
                    })
                    .await;
            });
        }
        self.shown = Some(shown);
    }
}

#[cfg(test)]
mod tests {
    use evdev::uinput::VirtualDevice;
    use evdev::{AttributeSet, KeyEvent};

    use super::*;

    /// Key values (1 press, 0 release) a reader has seen since the last call.
    fn seen(dev: &mut Device) -> Vec<i32> {
        match dev.fetch_events() {
            Ok(events) => events.filter(|e| e.event_type() == EventType::KEY).map(|e| e.value()).collect(),
            Err(_) => Vec::new(),
        }
    }

    fn virtual_keyboards() -> Vec<PathBuf> {
        evdev::enumerate().filter(|(_, d)| d.name() == Some(uinput::NAME)).map(|(path, _)| path).collect()
    }

    fn reader(path: &Path) -> Device {
        let dev = Device::open(path).expect("open reader");
        dev.set_nonblocking(true).expect("nonblocking");
        dev
    }

    /// Sends one report with the same value for all `keys` and lets the engine handle it.
    async fn send(engine: &mut Engine, source: &mut VirtualDevice, keys: &[K], value: i32) {
        let events: Vec<InputEvent> = keys.iter().map(|&k| *KeyEvent::new(k, value)).collect();
        source.emit(&events).expect("emit");
        loop {
            let (path, ev) = engine.streams.next().await.expect("an event");
            let ev = ev.expect("readable");
            engine.handle(&path, ev);
            if ev.event_type() == EventType::SYNCHRONIZATION {
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    /// A grabbed keyboard reaches the desktop only through the virtual keyboard,
    /// held keys are released when it is blocked, nothing passes while blocked,
    /// and keys pass again after unlocking. A block in the middle of a report leaves
    /// no key down. KEY_UNKNOWN and the macro keys type nothing in the desktop.
    /// Needs /dev/uinput: `cargo test -- --ignored`.
    #[tokio::test(flavor = "current_thread")]
    #[ignore]
    async fn grab_block_and_unlock_on_a_test_keyboard() {
        // A running black_cat has one too.
        let others = virtual_keyboards();
        let virt = VirtualKeyboard::create().expect("virtual keyboard");
        let one = [K::KEY_UNKNOWN];
        // KEY_MACRO27 to KEY_MACRO30.
        let paw = [K(0x2aa), K(0x2ab), K(0x2ac), K(0x2ad)];
        let mut source = VirtualDevice::builder()
            .expect("uinput")
            .name("black_cat test")
            .with_keys(&AttributeSet::from_iter(one.into_iter().chain(paw)))
            .expect("keys")
            .build()
            .expect("test keyboard");
        let node = source.enumerate_dev_nodes_blocking().expect("nodes").flatten().next().expect("a node");
        // udev sets the permissions.
        tokio::time::sleep(Duration::from_secs(1)).await;
        let virt_node = virtual_keyboards().into_iter().find(|p| !others.contains(p)).expect("virtual keyboard node");
        let mut desktop_source = reader(&node);
        let mut desktop = reader(&virt_node);

        let mut dev = Device::open(&node).expect("open");
        dev.grab().expect("grab");
        let mut engine = Engine::new(Config::default(), virt, Log::default());
        engine.streams.insert(node.clone(), dev.into_event_stream().expect("stream"));
        let keyboard = Keyboard {
            name: "black_cat test".into(),
            built_in: false,
            guard: Guard::new(&engine.cfg),
            held: HashSet::new(),
            forwarded: HashSet::new(),
        };
        engine.keyboards.insert(node.clone(), keyboard);

        // Held down: forwarded through the virtual keyboard only.
        send(&mut engine, &mut source, &one, 1).await;
        assert_eq!(seen(&mut desktop_source), Vec::<i32>::new());
        assert_eq!(seen(&mut desktop), vec![1]);

        // Held long enough to look like a cat: blocked, and the key is released.
        tokio::time::sleep(Duration::from_millis(1800)).await;
        engine.tick();
        assert!(engine.keyboards[&node].guard.blocked());
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(seen(&mut desktop), vec![0]);

        // Nothing passes while blocked, not even the real release.
        send(&mut engine, &mut source, &one, 0).await;
        send(&mut engine, &mut source, &one, 1).await;
        send(&mut engine, &mut source, &one, 0).await;
        assert_eq!(seen(&mut desktop), Vec::<i32>::new());

        engine.unlock_all();
        send(&mut engine, &mut source, &one, 1).await;
        send(&mut engine, &mut source, &one, 0).await;
        assert_eq!(seen(&mut desktop), vec![1, 0]);

        // Four keys in one report, the last of which blocks: the first three are released again.
        let eager = Config { sensitivity: 2.5, ..Config::default() };
        engine.keyboards.get_mut(&node).expect("the test keyboard").guard.configure(&eager);
        send(&mut engine, &mut source, &paw, 1).await;
        assert!(engine.keyboards[&node].guard.blocked());
        assert_eq!(seen(&mut desktop), vec![1, 1, 1, 0, 0, 0]);

        // Another user's session in front: the keyboard is free again and reaches the desktop directly.
        engine.set_active(false);
        source.emit(&[*KeyEvent::new(one[0], 1), *KeyEvent::new(one[0], 0)]).expect("emit");
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(seen(&mut desktop_source), vec![1, 0]);
        assert_eq!(seen(&mut desktop), Vec::<i32>::new());
    }
}
