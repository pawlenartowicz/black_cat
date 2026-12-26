//! Cat or human: a likelihood ratio over one keyboard's keys from the last 10 seconds.
//!
//! `score = log P(keys | cat) − log P(keys | human)`, written as a sum of one
//! term per key press. Both models are set by hand from how cats and people
//! press keys; only the letter pairs come from data (dictionaries, built by
//! `tools/make_letter_pairs.py`).
//!
//! Cat: one key or several neighbouring keys at once (a paw), held long, or
//! pressed in repeated chunks. Human: words, shortcuts, brief holds and a
//! typing rhythm. Long series of the same keys are not modelled and score as
//! cat; games are what black_cat is paused for.

use std::collections::VecDeque;
use std::sync::OnceLock;

use crate::config::Config;
use crate::keys;

/// Seconds a key press counts for; a key still held counts until released.
const WINDOW: f64 = 10.0;
/// Presses closer together than this (seconds) land as one paw.
const PAW_GAP: f64 = 0.06;
/// Seconds critical keys stay blocked after a tactical pause starts.
const CRITICAL_PAUSE: f64 = 2.0;
/// Letter pairs are not independent and the dictionaries count each word once
/// rather than by how often it is typed, so their log ratio is damped.
const PAIR_WEIGHT: f64 = 0.5;
const PAIR_LIMIT: f64 = 1.5;
/// A modifier held with one other key: very likely a person.
const SHORTCUT: f64 = -2.0;
/// A press 0.05–1.5 s after the previous one, the gap people type at.
const RHYTHM: f64 = -0.2;

/// Score at which a keyboard is blocked, for sensitivity -1 (lowest) to 1 (highest).
/// Over 958 hours of real typing (the `dataset_typing` test) the ends and the middle
/// give about 0.4, 1.7 and 33 false blocks per 100 hours.
fn block_threshold(sensitivity: f64) -> f64 {
    5.5 - 2.0 * sensitivity
}

/// Score above which a critical key is dropped: the block threshold divided by the
/// critical-key sensitivity, 1 to 6. A sensitivity of 1 turns the tactical pause off.
fn critical_threshold(sensitivity: f64, critical_sensitivity: f64) -> f64 {
    if critical_sensitivity <= 1.0 {
        return f64::INFINITY;
    }
    block_threshold(sensitivity) / critical_sensitivity
}

#[derive(Clone, Copy, Debug)]
pub struct Press {
    pub code: u16,
    /// Seconds, on the engine's clock.
    pub down: f64,
    pub up: Option<f64>,
}

#[derive(Debug, Default)]
pub struct Detector {
    presses: VecDeque<Press>,
    /// Index of the first press of the run that gave the last score.
    from: usize,
}

impl Detector {
    pub fn press(&mut self, code: u16, now: f64) {
        self.presses.push_back(Press { code, down: now, up: None });
    }

    pub fn release(&mut self, code: u16, now: f64) {
        if let Some(p) = self.presses.iter_mut().rev().find(|p| p.code == code && p.up.is_none()) {
            p.up = Some(now);
        }
    }

    pub fn reset(&mut self) {
        self.presses.clear();
    }

    fn holding(&self) -> bool {
        self.presses.iter().any(|p| p.up.is_none())
    }

    /// The highest sum of terms over the presses from some point up to the
    /// newest, never below 0. Summing from the oldest press instead would let
    /// a minute of typing bank enough human evidence to hide a cat.
    pub fn score(&mut self, now: f64) -> f64 {
        self.presses.retain(|p| p.up.is_none() || p.down >= now - WINDOW);
        let presses = self.presses.make_contiguous();
        let mut run = 0.0f64;
        for i in 0..presses.len() {
            if run <= 0.0 {
                run = 0.0;
                self.from = i;
            }
            run += term(presses, i, now);
        }
        run.max(0.0)
    }

    /// The presses of the run that gave the last score, oldest first.
    fn run(&self) -> Vec<Press> {
        self.presses.iter().skip(self.from).copied().collect()
    }
}

/// What press `i` looks like, apart from how long it is held.
struct Features {
    /// A modifier pressed on purpose before this key (not with it, as a paw
    /// would) and not left lying on for long, with no other key down.
    shortcut: bool,
    /// Seconds since the previous non-modifier press.
    gap: Option<f64>,
    /// The previous key and this one, when both are letters typed within 2 s.
    pair: Option<(u16, u16)>,
    /// Size of the group of touching keys that landed together with this one.
    paw: usize,
    /// Other non-modifier keys down when this one went down.
    others_down: usize,
    repeats_chunk: bool,
}

/// None for modifiers: they only count as neighbours inside other keys' paws.
fn features(p: &[Press], i: usize) -> Option<Features> {
    let key = p[i];
    if keys::is_modifier(key.code) {
        return None;
    }
    let down: Vec<Press> = p[..i].iter().copied().filter(|q| q.up.is_none_or(|up| up > key.down)).collect();
    let others_down = down.iter().filter(|q| !keys::is_modifier(q.code)).count();
    let shortcut = others_down == 0
        && down.iter().any(|q| keys::is_shortcut_modifier(q.code) && (PAW_GAP..5.0).contains(&(key.down - q.down)));
    let previous = p[..i].iter().rev().find(|q| !keys::is_modifier(q.code));
    let gap = previous.map(|q| key.down - q.down);
    let pair = previous
        .filter(|q| key.down - q.down < 2.0 && keys::letter(q.code).is_some() && keys::letter(key.code).is_some())
        .map(|q| (q.code, key.code));
    let together: Vec<u16> = down.iter().filter(|q| key.down - q.down <= PAW_GAP).map(|q| q.code).collect();
    Some(Features {
        shortcut,
        gap,
        pair,
        paw: paw_size(key.code, &together),
        others_down,
        repeats_chunk: repeated_chunk(p, i),
    })
}

/// The log-likelihood ratio contributed by press `i`.
fn term(p: &[Press], i: usize, now: f64) -> f64 {
    let Some(f) = features(p, i) else { return 0.0 };
    if f.shortcut {
        return SHORTCUT;
    }
    let key = p[i];
    let mut llr = 0.0;
    if !keys::holds_long(key.code) {
        llr += hold(key.up.map(|up| up - key.down), now - key.down);
    }
    if f.gap.is_some_and(|gap| (0.05..1.5).contains(&gap)) {
        llr += RHYTHM;
    }
    if let Some((a, b)) = f.pair {
        llr += pair(a, b);
    }
    llr += match f.paw {
        0 | 1 => 0.0,
        2 => 1.0,
        g => 1.0 + 2.5 * (g - 2) as f64,
    };
    // Four or more keys down at once, wherever they are: a cat lying down.
    if f.others_down >= 3 {
        llr += 1.5 * (f.others_down - 2) as f64;
    }
    if f.repeats_chunk {
        llr += 2.0;
    }
    llr
}

/// Hold term: brief holds are human, holds past half a second are cat.
/// `released` is the hold time once the key is up; `so_far` the time since it went down.
fn hold(released: Option<f64>, so_far: f64) -> f64 {
    match released {
        Some(d) if d < 0.25 => -0.3,
        _ => (6.0 * (released.unwrap_or(so_far) - 0.5)).clamp(0.0, 20.0),
    }
}

/// Size of the group of touching keys that `code` forms with `others`.
fn paw_size(code: u16, others: &[u16]) -> usize {
    let mut group = vec![code];
    let mut left: Vec<u16> = others.to_vec();
    let mut i = 0;
    while i < group.len() {
        let (near, far): (Vec<u16>, Vec<u16>) = left.iter().partition(|&&c| keys::neighbours(group[i], c));
        group.extend(near);
        left = far;
        i += 1;
    }
    group.len()
}

/// A chunk of two or more keys pressed together that repeats an earlier
/// chunk (sharing at least two keys): a paw kneading the same spot.
fn repeated_chunk(p: &[Press], i: usize) -> bool {
    let mut earlier = p[..=i].chunk_by(|a, b| b.down - a.down <= PAW_GAP);
    let Some(chunk) = earlier.next_back() else { return false };
    let shared = |a: &[Press], b: &[Press]| a.iter().filter(|q| b.iter().any(|r| r.code == q.code)).count();
    let repeats = |chunk: &[Press]| chunk.len() >= 2 && earlier.clone().any(|c| shared(c, chunk) >= 2);
    // Scored once per chunk: when it first matches.
    repeats(chunk) && !repeats(&chunk[..chunk.len() - 1])
}

/// Letter pair term: `ln P_cat(b | a) − ln P_human(b | a)`, damped and limited.
/// The cat steps to `a` itself or a neighbour half the time and anywhere the
/// other half; the human probability is the dictionary pair likelihood.
fn pair(a: u16, b: u16) -> f64 {
    let near = |c: u16| c == a || keys::neighbours(a, c);
    let letters = (0..=255u16).filter(|&c| keys::letter(c).is_some());
    let n = letters.filter(|&c| near(c)).count() as f64;
    let cat = if near(b) { 0.5 / n } else { 0.0 } + 0.5 / 26.0;
    let (la, lb) = (keys::letter(a).expect("a letter"), keys::letter(b).expect("a letter"));
    let human = 10f64.powf(pairs()[usize::from(la - b'a')][usize::from(lb - b'a')]);
    (PAIR_WEIGHT * (cat / human).ln()).clamp(-PAIR_LIMIT, PAIR_LIMIT)
}

/// log10 of the chance that the second letter follows the first, Polish or
/// English, whichever is higher.
fn pairs() -> &'static [[f64; 26]; 26] {
    static PAIRS: OnceLock<[[f64; 26]; 26]> = OnceLock::new();
    PAIRS.get_or_init(|| {
        let mut table = [[f64::NAN; 26]; 26];
        // A flat JSON object, {"aa": -2.81, ...}, written by tools/make_letter_pairs.py.
        let text = include_str!("../data/letter_pairs.json");
        for item in text.trim().trim_start_matches('{').trim_end_matches('}').split(',') {
            let (pair, value) = item.split_once(':').expect("\"ab\": number");
            let pair = pair.trim().trim_matches('"').as_bytes();
            table[usize::from(pair[0] - b'a')][usize::from(pair[1] - b'a')] = value.trim().parse().expect("number");
        }
        table
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Forward,
    Drop,
    /// A tactical pause starts with this key, which is dropped.
    Pause,
    /// The keyboard is now blocked; this key is dropped.
    Block,
}

/// One keyboard's detector, block and tactical pause.
#[derive(Debug)]
pub struct Guard {
    detector: Detector,
    blocked: bool,
    critical_until: f64,
    last_press: f64,
    pub block_at: f64,
    pub pause_at: f64,
    /// The last score computed.
    score: f64,
}

impl Guard {
    pub fn new(cfg: &Config) -> Self {
        let mut guard = Self {
            detector: Detector::default(),
            blocked: false,
            critical_until: 0.0,
            last_press: 0.0,
            block_at: 0.0,
            pause_at: 0.0,
            score: 0.0,
        };
        guard.configure(cfg);
        guard
    }

    pub fn configure(&mut self, cfg: &Config) {
        self.block_at = block_threshold(cfg.sensitivity);
        self.pause_at = critical_threshold(cfg.sensitivity, cfg.critical_sensitivity);
    }

    pub fn blocked(&self) -> bool {
        self.blocked
    }

    /// A key went down. Releases go to `release`; repeats need no decision.
    pub fn press(&mut self, code: u16, now: f64) -> Verdict {
        self.last_press = now;
        if self.blocked {
            return Verdict::Drop;
        }
        self.detector.press(code, now);
        let score = self.detector.score(now);
        self.score = score;
        if score >= self.block_at {
            self.blocked = true;
            return Verdict::Block;
        }
        if keys::is_critical(code) {
            // Each suspicious critical key starts the pause again.
            let paused = now < self.critical_until;
            if score >= self.pause_at {
                self.critical_until = now + CRITICAL_PAUSE;
                return if paused { Verdict::Drop } else { Verdict::Pause };
            }
            if paused {
                return Verdict::Drop;
            }
        }
        Verdict::Forward
    }

    pub fn release(&mut self, code: u16, now: f64) {
        self.detector.release(code, now);
    }

    /// Checks keys held with no new press. Returns true when it just blocked.
    pub fn tick(&mut self, now: f64) -> bool {
        if self.blocked || !self.detector.holding() {
            return false;
        }
        self.score = self.detector.score(now);
        self.blocked = self.score >= self.block_at;
        self.blocked
    }

    /// The last score and the presses that add up to it.
    pub fn evidence(&self) -> (f64, Vec<Press>) {
        (self.score, self.detector.run())
    }

    pub fn critical_paused(&self, now: f64) -> bool {
        !self.blocked && now < self.critical_until
    }

    /// Seconds left until the automatic unlock after `after` seconds without a
    /// key press, or None while a key is still held.
    pub fn unlock_in(&self, now: f64, after: f64, holding: bool) -> Option<f64> {
        (!holding).then(|| (after - (now - self.last_press)).max(0.0))
    }

    /// Ends a block or a tactical pause and forgets the keys seen so far.
    pub fn unblock(&mut self) {
        self.blocked = false;
        self.critical_until = 0.0;
        self.detector.reset();
    }
}

#[cfg(test)]
mod tests {
    use evdev::KeyCode as K;

    use super::*;

    fn code(c: char) -> u16 {
        match c {
            ' ' => K::KEY_SPACE.0,
            c => (0..=255u16).find(|&k| keys::letter(k) == Some(c as u8)).expect("a letter"),
        }
    }

    /// Highest score while typing `text`: one key every `gap` seconds, each held `held`.
    fn typing(text: &str, gap: f64, held: f64) -> f64 {
        let mut events: Vec<(f64, u16, bool)> = Vec::new();
        for (i, c) in text.chars().enumerate() {
            let t = 100.0 + i as f64 * gap;
            events.push((t, code(c), true));
            events.push((t + held, code(c), false));
        }
        replay(events)
    }

    fn replay(mut events: Vec<(f64, u16, bool)>) -> f64 {
        events.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut d = Detector::default();
        let mut best = 0.0f64;
        for (t, code, down) in events {
            if down {
                d.press(code, t)
            } else {
                d.release(code, t)
            }
            best = best.max(d.score(t));
        }
        best
    }

    /// Keys pressed together (2 ms apart) at `at`, all held for `held`.
    fn paw(events: &mut Vec<(f64, u16, bool)>, at: f64, keys: &[K], held: f64) {
        for (i, k) in keys.iter().enumerate() {
            events.push((at + 0.002 * i as f64, k.0, true));
            events.push((at + held, k.0, false));
        }
    }

    const DEFAULT_BLOCK: f64 = 5.5;
    const DEFAULT_CRITICAL: f64 = 2.2;

    #[test]
    fn defaults_match_the_thresholds_tested_here() {
        let cfg = Config::default();
        assert_eq!(block_threshold(cfg.sensitivity), DEFAULT_BLOCK);
        assert_eq!(critical_threshold(cfg.sensitivity, cfg.critical_sensitivity), DEFAULT_CRITICAL);
    }

    #[test]
    fn letter_pairs_are_complete() {
        assert!(pairs().iter().flatten().all(|v| v.is_finite() && *v < 0.0));
    }

    #[test]
    fn people_typing_score_as_human() {
        let texts = [
            "the quick brown fox jumps over the lazy dog",
            "were there feet",
            "systemctl restart kubectl xdg",
            "zolty przeszczep wrzeszczy",
            "bezwzglednie chrzaszcz brzmi w trzcinie",
            "pozdrawiam serdecznie",
        ];
        for text in texts {
            // Ordinary, fast with keys overlapping, slow hunt-and-peck, and long holds:
            // below the critical-key threshold, so Enter after it is never dropped.
            for (gap, held) in [(0.18, 0.1), (0.08, 0.12), (0.5, 0.15), (0.12, 0.2)] {
                let score = typing(text, gap, held);
                assert!(score < DEFAULT_CRITICAL, "{text:?} at {gap}s scored {score:.2}");
            }
            // A key every 50 ms: may pause critical keys, but never blocks.
            let score = typing(text, 0.05, 0.1);
            assert!(score < DEFAULT_BLOCK, "{text:?} at 0.05s scored {score:.2}");
        }
    }

    #[test]
    fn shortcuts_score_as_human() {
        let mut events = Vec::new();
        for (i, k) in [K::KEY_C, K::KEY_V, K::KEY_Z, K::KEY_S, K::KEY_X, K::KEY_A].iter().enumerate() {
            let t = 100.0 + i as f64 * 0.6;
            events.push((t, K::KEY_LEFTCTRL.0, true));
            events.push((t + 0.15, k.0, true));
            events.push((t + 0.25, k.0, false));
            events.push((t + 0.35, K::KEY_LEFTCTRL.0, false));
        }
        assert_eq!(replay(events), 0.0);
    }

    #[test]
    fn a_held_letter_scores_as_cat() {
        let mut d = Detector::default();
        d.press(K::KEY_G.0, 100.0);
        assert!(d.score(100.5) < 1.0);
        assert!(d.score(102.0) >= DEFAULT_BLOCK);
    }

    #[test]
    fn holding_a_key_made_to_be_held_is_human() {
        for key in
            [K::KEY_BACKSPACE, K::KEY_LEFTSHIFT, K::KEY_PAGEUP, K::KEY_PAGEDOWN, K::KEY_VOLUMEUP, K::KEY_VOLUMEDOWN]
        {
            let mut d = Detector::default();
            d.press(key.0, 100.0);
            assert_eq!(d.score(105.0), 0.0, "{key:?}");
        }
    }

    #[test]
    fn paws_score_as_cat() {
        let mut events = Vec::new();
        paw(&mut events, 100.0, &[K::KEY_S, K::KEY_D, K::KEY_F, K::KEY_E], 0.3);
        assert!(replay(events) >= DEFAULT_BLOCK);
        // Three keys, then three more a step later.
        let mut events = Vec::new();
        paw(&mut events, 100.0, &[K::KEY_J, K::KEY_K, K::KEY_I], 0.3);
        paw(&mut events, 100.6, &[K::KEY_L, K::KEY_O, K::KEY_SEMICOLON], 0.3);
        assert!(replay(events) >= DEFAULT_BLOCK);
        // Digits and punctuation count too.
        let mut events = Vec::new();
        paw(&mut events, 100.0, &[K::KEY_7, K::KEY_8, K::KEY_9, K::KEY_0], 0.3);
        assert!(replay(events) >= DEFAULT_BLOCK);
    }

    #[test]
    fn four_far_apart_keys_at_once_are_not_a_paw() {
        let mut events = Vec::new();
        paw(&mut events, 100.0, &[K::KEY_A, K::KEY_P, K::KEY_Z, K::KEY_M], 0.1);
        assert!(replay(events) < DEFAULT_BLOCK);
    }

    #[test]
    fn repeated_chunks_score_as_cat() {
        let mut events = Vec::new();
        for i in 0..4 {
            paw(&mut events, 100.0 + i as f64 * 0.7, &[K::KEY_D, K::KEY_F], 0.3);
        }
        assert!(replay(events) >= DEFAULT_BLOCK);
    }

    #[test]
    fn a_walk_across_letters_scores_as_cat() {
        assert!(typing("asdfgfdsa", 0.3, 0.35) >= DEFAULT_BLOCK);
    }

    #[test]
    fn old_keys_drop_out() {
        let mut d = Detector::default();
        for (i, k) in [K::KEY_D, K::KEY_F].iter().enumerate() {
            d.press(k.0, 100.0 + 0.002 * i as f64);
        }
        d.release(K::KEY_D.0, 100.3);
        d.release(K::KEY_F.0, 100.3);
        assert!(d.score(100.3) > 0.0);
        assert_eq!(d.score(111.0), 0.0);
    }

    fn guard() -> Guard {
        Guard::new(&Config::default())
    }

    /// Presses and releases `keys` together at `at`, through the guard.
    fn tap(g: &mut Guard, at: f64, keys: &[K]) -> Vec<Verdict> {
        let verdicts = keys.iter().enumerate().map(|(i, k)| g.press(k.0, at + 0.002 * i as f64)).collect();
        for k in keys {
            g.release(k.0, at + 0.3);
        }
        verdicts
    }

    #[test]
    fn tactical_pause_drops_critical_keys_for_two_seconds() {
        // Critical threshold 2.0, block threshold 5.5.
        let mut g = Guard::new(&Config { critical_sensitivity: 2.75, ..Config::default() });
        // A two-key paw scores 2.5: suspicious, not blocking.
        tap(&mut g, 100.0, &[K::KEY_D, K::KEY_F]);
        assert_eq!(g.press(K::KEY_ENTER.0, 100.8), Verdict::Pause);
        g.release(K::KEY_ENTER.0, 100.85);
        assert_eq!(g.press(K::KEY_ENTER.0, 100.9), Verdict::Drop);
        g.release(K::KEY_ENTER.0, 100.95);
        assert!(g.critical_paused(101.0));
        // Other keys pass, critical keys stay blocked.
        assert_eq!(g.press(K::KEY_SPACE.0, 101.0), Verdict::Forward);
        g.release(K::KEY_SPACE.0, 101.05);
        assert!(!g.blocked());
        // After the pause, with the score back to neutral, Enter works.
        assert!(!g.critical_paused(103.0));
        assert_eq!(g.press(K::KEY_ENTER.0, 111.0), Verdict::Forward);
    }

    #[test]
    fn critical_sensitivity_one_turns_the_tactical_pause_off() {
        let mut g = Guard::new(&Config { critical_sensitivity: 1.0, ..Config::default() });
        tap(&mut g, 100.0, &[K::KEY_D, K::KEY_F]);
        assert_eq!(g.press(K::KEY_ENTER.0, 100.8), Verdict::Forward);
        assert!(!g.critical_paused(101.0));
    }

    #[test]
    fn critical_keys_pass_while_typing() {
        let mut g = guard();
        let mut t = 100.0;
        for c in "pozdrawiam serdecznie".chars() {
            assert_eq!(g.press(code(c), t), Verdict::Forward);
            g.release(code(c), t + 0.1);
            t += 0.18;
        }
        assert_eq!(g.press(K::KEY_ENTER.0, t), Verdict::Forward);
    }

    #[test]
    fn guard_blocks_on_a_paw_and_unlocks_after_quiet() {
        let mut g = guard();
        let verdicts = tap(&mut g, 100.0, &[K::KEY_S, K::KEY_D, K::KEY_F, K::KEY_E]);
        assert!(verdicts.contains(&Verdict::Block));
        assert!(g.blocked());
        assert_eq!(g.press(K::KEY_A.0, 103.0), Verdict::Drop);
        assert_eq!(g.unlock_in(110.0, 15.0, false), Some(8.0));
        assert_eq!(g.unlock_in(110.0, 15.0, true), None);
        g.unblock();
        assert_eq!(g.press(K::KEY_A.0, 120.0), Verdict::Forward);
    }

    #[test]
    fn evidence_is_the_paw_not_the_typing_before_it() {
        let mut g = guard();
        let mut t = 100.0;
        for c in "pozdrawiam".chars() {
            g.press(code(c), t);
            g.release(code(c), t + 0.1);
            t += 0.18;
        }
        let paw = [K::KEY_S, K::KEY_D, K::KEY_F, K::KEY_E];
        assert!(tap(&mut g, t + 1.0, &paw).contains(&Verdict::Block));
        let (score, presses) = g.evidence();
        assert!(score >= DEFAULT_BLOCK);
        let keys: Vec<u16> = presses.iter().map(|p| p.code).collect();
        assert!(keys.len() >= 2);
        assert!(keys.iter().all(|k| paw.iter().any(|p| p.0 == *k)));
    }

    #[test]
    fn guard_blocks_on_a_held_key_without_new_presses() {
        let mut g = guard();
        assert_eq!(g.press(K::KEY_G.0, 100.0), Verdict::Forward);
        assert!(!g.tick(100.5));
        assert!(g.tick(102.0));
        assert!(g.blocked());
    }

    /// Replays real typing from the 136M Keystrokes dataset (Dhakal, Feit,
    /// Kristensson, Oulasvirta, CHI 2018), exported by `tools/export_keystrokes.py`,
    /// and prints how often each feature occurs, how many false blocks per 100
    /// hours of typing each block threshold gives, and what share of critical
    /// keys each critical threshold drops. The thresholds were chosen from it.
    /// Run with `BLACK_CAT_KEYSTROKES=<export> cargo test --release -- --ignored --nocapture dataset`.
    #[test]
    #[ignore]
    fn dataset_typing() {
        let path = std::env::var("BLACK_CAT_KEYSTROKES").expect("BLACK_CAT_KEYSTROKES names the export");
        let text = std::fs::read_to_string(path).expect("readable export");
        let lines: Vec<&str> = text.lines().collect();
        let workers = std::thread::available_parallelism().map_or(1, |n| n.get());
        let parts: Vec<Replay> = std::thread::scope(|s| {
            let handles: Vec<_> =
                lines.chunks(lines.len().div_ceil(workers)).map(|chunk| s.spawn(|| replay_sentences(chunk))).collect();
            handles.into_iter().map(|h| h.join().expect("worker")).collect()
        });
        let mut all = Replay::default();
        for part in parts {
            all.maxima.extend(part.maxima);
            all.critical.extend(part.critical);
            all.hours += part.hours;
            all.features.iter_mut().zip(part.features).for_each(|(a, b)| *a += b);
        }
        let names = [
            "presses",
            "shortcut",
            "hold < 0.25 s",
            "hold 0.25-0.5 s",
            "hold >= 0.5 s",
            "gap 0.05-1.5 s",
            "paw of 2",
            "paw of 3+",
            "3+ others down",
            "repeated chunk",
        ];
        eprintln!("{} sentences, {:.0} hours of typing", all.maxima.len(), all.hours);
        for (name, count) in names.iter().zip(all.features) {
            eprintln!("  {name}: {count} ({:.5} of presses)", count as f64 / all.features[0] as f64);
        }
        let mut t = 1.0;
        while t <= 14.0 {
            let blocks = all.maxima.iter().filter(|&&v| v >= t).count();
            let drops = all.critical.iter().filter(|&&v| v >= t).count();
            eprintln!(
                "  threshold {t:4.1}: {blocks} sentences ({:.2} per 100 h), {drops} of {} critical keys ({:.5})",
                100.0 * blocks as f64 / all.hours,
                all.critical.len(),
                drops as f64 / all.critical.len() as f64
            );
            t += 0.25;
        }
        let blocks = all.maxima.iter().filter(|&&v| v >= DEFAULT_BLOCK).count();
        let drops = all.critical.iter().filter(|&&v| v >= DEFAULT_CRITICAL).count();
        assert!(100.0 * blocks as f64 / all.hours < 2.5, "{blocks} false blocks in {:.0} hours", all.hours);
        assert!((drops as f64) < 0.001 * all.critical.len() as f64, "{drops} critical keys dropped");
    }

    #[derive(Default)]
    struct Replay {
        maxima: Vec<f64>,
        critical: Vec<f64>,
        hours: f64,
        features: [usize; 10],
    }

    /// Each line is one sentence of `code,press_ms,release_ms` keys.
    fn replay_sentences(lines: &[&str]) -> Replay {
        let mut out = Replay::default();
        for line in lines {
            let presses: Vec<Press> = line
                .split(' ')
                .map(|key| {
                    let f: Vec<&str> = key.split(',').collect();
                    let s = |x: &str| x.parse::<f64>().expect("ms") / 1000.0;
                    Press { code: f[0].parse().expect("code"), down: s(f[1]), up: Some(s(f[2])) }
                })
                .collect();
            let mut events: Vec<(f64, u16, bool)> = Vec::new();
            for p in &presses {
                events.push((p.down, p.code, true));
                events.push((p.up.expect("released"), p.code, false));
            }
            events.sort_by(|a, b| a.0.total_cmp(&b.0));
            out.hours += (events[events.len() - 1].0 - events[0].0) / 3600.0;
            let mut d = Detector::default();
            let mut best = 0.0f64;
            for (t, code, down) in events {
                if down {
                    d.press(code, t);
                    let score = d.score(t);
                    if keys::is_critical(code) {
                        out.critical.push(score);
                    }
                    best = best.max(score);
                } else {
                    // Just before the release, as the engine's tick sees a key still held.
                    best = best.max(d.score(t - 0.001));
                    d.release(code, t);
                    best = best.max(d.score(t));
                }
            }
            out.maxima.push(best);
            let n = &mut out.features;
            for (i, key) in presses.iter().enumerate() {
                let Some(f) = features(&presses, i) else { continue };
                n[0] += 1;
                if f.shortcut {
                    n[1] += 1;
                    continue;
                }
                if !keys::holds_long(key.code) {
                    let held = key.up.expect("released") - key.down;
                    n[if held < 0.25 {
                        2
                    } else if held < 0.5 {
                        3
                    } else {
                        4
                    }] += 1;
                }
                n[5] += usize::from(f.gap.is_some_and(|gap| (0.05..1.5).contains(&gap)));
                n[6] += usize::from(f.paw == 2);
                n[7] += usize::from(f.paw >= 3);
                n[8] += usize::from(f.others_down >= 3);
                n[9] += usize::from(f.repeats_chunk);
            }
        }
        out
    }
}
