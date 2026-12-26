//! User settings, saved as TOML in `~/.config/black_cat/config.toml`.

use std::fmt;
use std::path::PathBuf;

use evdev::KeyCode as K;
use serde::{Deserialize, Serialize};

use crate::keys;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// -1 (lowest) to 1 (highest): moves the score at which a keyboard is blocked.
    pub sensitivity: f64,
    /// 1 to 6: how many times lower than the block score critical keys are paused at; 1 is off.
    pub critical_sensitivity: f64,
    pub auto_unlock: bool,
    /// Counted from the last key pressed on the blocked keyboard.
    pub auto_unlock_seconds: u32,
    pub shortcut: Shortcut,
    /// Save which keys set off each block. Off by default: they can be part of a password.
    pub log_keys: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            sensitivity: 0.0,
            critical_sensitivity: 2.5,
            auto_unlock: true,
            auto_unlock_seconds: 15,
            shortcut: Shortcut::default(),
            log_keys: false,
        }
    }
}

impl Config {
    pub fn dir() -> PathBuf {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|dir| dir.is_absolute())
            .unwrap_or_else(|| std::env::home_dir().unwrap_or_default().join(".config"))
            .join("black_cat")
    }

    fn path() -> PathBuf {
        Self::dir().join("config.toml")
    }

    /// Loads the saved config; a missing or invalid file gives the defaults, so
    /// a hand-edit mistake never stops black_cat from working.
    pub fn load() -> Self {
        let mut cfg = match std::fs::read_to_string(Self::path()) {
            Ok(text) => toml::from_str(&text).unwrap_or_else(|e| {
                eprintln!("black_cat: ignoring invalid {}: {e}", Self::path().display());
                Config::default()
            }),
            Err(_) => Config::default(),
        };
        let default = Config::default();
        // A hand-written nan would otherwise pass the clamp and never block.
        cfg.sensitivity = if cfg.sensitivity.is_nan() { default.sensitivity } else { cfg.sensitivity.clamp(-1.0, 1.0) };
        cfg.critical_sensitivity = if cfg.critical_sensitivity.is_nan() {
            default.critical_sensitivity
        } else {
            cfg.critical_sensitivity.clamp(1.0, 6.0)
        };
        cfg
    }

    #[allow(dead_code, reason = "only the settings program saves")]
    pub fn save(&self) {
        let result = std::fs::create_dir_all(Self::dir())
            .and_then(|()| std::fs::write(Self::path(), toml::to_string_pretty(self).expect("config serializes")));
        if let Err(e) = result {
            eprintln!("black_cat: cannot save {}: {e}", Self::path().display());
        }
    }
}

/// A modifier chord plus one key, matched against physical key state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shortcut {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub super_: bool,
    pub key: u16,
}

impl Default for Shortcut {
    fn default() -> Self {
        Self { ctrl: true, alt: true, shift: false, super_: false, key: K::KEY_L.0 }
    }
}

impl Shortcut {
    /// Builds a shortcut from the keys currently held, or None when a paw
    /// could press it.
    pub fn from_held(held: &std::collections::HashSet<u16>, key: u16) -> Option<Self> {
        let has = |a: K, b: K| held.contains(&a.0) || held.contains(&b.0);
        let s = Self {
            ctrl: has(K::KEY_LEFTCTRL, K::KEY_RIGHTCTRL),
            alt: has(K::KEY_LEFTALT, K::KEY_RIGHTALT),
            shift: has(K::KEY_LEFTSHIFT, K::KEY_RIGHTSHIFT),
            super_: has(K::KEY_LEFTMETA, K::KEY_RIGHTMETA),
            key,
        };
        s.is_paw_safe().then_some(s)
    }

    /// A shortcut needs Ctrl, Alt or Super: a bare key or Shift+key is something a paw can press.
    pub fn is_paw_safe(&self) -> bool {
        self.ctrl || self.alt || self.super_
    }

    /// True only when exactly this chord is down: a cat lying on the keyboard
    /// holds the right keys plus many others, which must not count.
    pub fn matches(&self, held: &std::collections::HashSet<u16>, pressed: u16) -> bool {
        pressed == self.key
            && Self::from_held(held, pressed).as_ref() == Some(self)
            && held.iter().all(|&c| c == self.key || keys::is_modifier(c))
    }
}

impl fmt::Display for Shortcut {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        for (on, m) in [(self.ctrl, "Ctrl+"), (self.alt, "Alt+"), (self.shift, "Shift+"), (self.super_, "Super+")] {
            if on {
                f.write_str(m)?;
            }
        }
        f.write_str(&keys::key_name(self.key))
    }
}

impl Serialize for Shortcut {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Shortcut {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = String::deserialize(d)?;
        let mut s = Shortcut { ctrl: false, alt: false, shift: false, super_: false, key: 0 };
        for part in text.split('+') {
            match part.to_ascii_lowercase().as_str() {
                "ctrl" => s.ctrl = true,
                "alt" => s.alt = true,
                "shift" => s.shift = true,
                "super" => s.super_ = true,
                key => {
                    s.key = format!("KEY_{}", key.to_ascii_uppercase())
                        .parse::<K>()
                        .map_err(|_| serde::de::Error::custom(format!("unknown key {key:?}")))?
                        .0
                }
            }
        }
        if s.key == 0 || !s.is_paw_safe() {
            return Err(serde::de::Error::custom("shortcut needs Ctrl, Alt or Super plus a key"));
        }
        Ok(s)
    }
}

/// Seconds as "m:ss", the way the automatic unlock time is shown.
pub fn format_duration(seconds: u32) -> String {
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

/// Reads "m:ss" or plain seconds, as typed into the automatic unlock row.
#[allow(dead_code, reason = "only the settings program reads typed times")]
pub fn parse_duration(text: &str) -> Option<u32> {
    match text.trim().split_once(':') {
        Some((m, s)) => {
            let seconds = s.trim().parse().ok().filter(|&s| s < 60)?;
            m.trim().parse::<u32>().ok()?.checked_mul(60)?.checked_add(seconds)
        }
        None => text.trim().parse().ok(),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn durations_read_back_as_shown() {
        assert_eq!(format_duration(15), "0:15");
        assert_eq!(format_duration(605), "10:05");
        assert_eq!(parse_duration("0:15"), Some(15));
        assert_eq!(parse_duration(" 10:05 "), Some(605));
        assert_eq!(parse_duration("90"), Some(90));
        assert_eq!(parse_duration("1:75"), None);
        assert_eq!(parse_duration("abc"), None);
        assert_eq!(parse_duration("71582789:00"), None);
        assert_eq!(parse_duration("71582788:16"), None);
    }

    #[test]
    fn config_round_trips_through_toml() {
        let cfg = Config::default();
        let text = toml::to_string_pretty(&cfg).unwrap();
        assert!(text.contains("shortcut = \"Ctrl+Alt+L\""));
        assert_eq!(toml::from_str::<Config>(&text).unwrap(), cfg);
    }

    #[test]
    fn partial_config_keeps_defaults() {
        let cfg: Config = toml::from_str("shortcut = \"Super+Shift+F12\"\nsensitivity = 0.5\n").unwrap();
        assert_eq!(cfg.shortcut.to_string(), "Shift+Super+F12");
        assert_eq!(cfg.sensitivity, 0.5);
        assert_eq!(cfg.auto_unlock_seconds, 15);
    }

    #[test]
    fn shortcut_needs_exactly_its_chord() {
        let s = Shortcut::default();
        let held = |codes: &[K]| codes.iter().map(|k| k.0).collect::<HashSet<_>>();
        assert!(s.matches(&held(&[K::KEY_LEFTCTRL, K::KEY_RIGHTALT, K::KEY_L]), K::KEY_L.0));
        assert!(!s.matches(&held(&[K::KEY_LEFTCTRL, K::KEY_L]), K::KEY_L.0));
        assert!(!s.matches(&held(&[K::KEY_LEFTCTRL, K::KEY_LEFTALT, K::KEY_K, K::KEY_L]), K::KEY_L.0));
        assert!(!s.matches(&held(&[K::KEY_LEFTCTRL, K::KEY_LEFTALT, K::KEY_LEFTSHIFT, K::KEY_L]), K::KEY_L.0));
        assert_eq!(Shortcut::from_held(&held(&[K::KEY_LEFTSHIFT, K::KEY_L]), K::KEY_L.0), None);
    }
}
