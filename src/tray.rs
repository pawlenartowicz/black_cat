//! Tray icon (StatusNotifierItem). GNOME shows it through the AppIndicator
//! extension; KDE and most other desktops show it natively.

use std::process::Command;

use ksni::menu::{CheckmarkItem, StandardItem};
use ksni::{Icon, MenuItem, ToolTip};
use tokio::sync::mpsc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IconState {
    Watching,
    Paused,
    Blocked,
}

#[derive(Clone, Copy, Debug)]
pub enum Action {
    UnlockAll,
    SetPaused(bool),
    Quit,
}

pub struct Tray {
    pub icon: IconState,
    /// What is blocked and when it unlocks, from `Status::summary`.
    pub summary: String,
    pub any_blocked: bool,
    pub tx: mpsc::UnboundedSender<Action>,
}

impl ksni::Tray for Tray {
    fn id(&self) -> String {
        "black_cat".into()
    }

    fn title(&self) -> String {
        "black_cat".into()
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        vec![draw(self.icon)]
    }

    fn tool_tip(&self) -> ToolTip {
        ToolTip { title: "black_cat".into(), description: self.summary.clone(), ..Default::default() }
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        vec![
            StandardItem { label: self.summary.clone(), enabled: false, ..Default::default() }.into(),
            MenuItem::Separator,
            StandardItem {
                label: "Unlock".into(),
                enabled: self.any_blocked,
                activate: Box::new(|t: &mut Self| {
                    let _ = t.tx.send(Action::UnlockAll);
                }),
                ..Default::default()
            }
            .into(),
            CheckmarkItem {
                label: "Pause".into(),
                checked: self.icon == IconState::Paused,
                activate: Box::new(|t: &mut Self| {
                    let _ = t.tx.send(Action::SetPaused(t.icon != IconState::Paused));
                }),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem { label: "Settings…".into(), activate: Box::new(|_| open_settings()), ..Default::default() }
                .into(),
            StandardItem {
                label: "Quit".into(),
                activate: Box::new(|t: &mut Self| {
                    let _ = t.tx.send(Action::Quit);
                }),
                ..Default::default()
            }
            .into(),
        ]
    }
}

/// Runs the settings window, a program of its own installed next to this one.
pub fn settings_command() -> Command {
    Command::new(std::env::current_exe().unwrap_or_default().with_file_name("black_cat-settings"))
}

fn open_settings() {
    match settings_command().spawn() {
        // Waited for on a thread so the finished window leaves no zombie.
        Ok(mut child) => drop(std::thread::spawn(move || child.wait())),
        Err(e) => eprintln!("black_cat: cannot open the settings: {e}"),
    }
}

/// The 16×16 cat: B outline, O fur, eyes in rows 6–8 at columns 4–5 and 10–11.
const FACE: [&[u8; 16]; 16] = [
    b"................",
    b"..BB........BB..",
    b"..BOB......BOB..",
    b"..BOOB....BOOB..",
    b"..BOOOBBBBOOOB..",
    b".BOOOOOOOOOOOOB.",
    b".BOOOOOOOOOOOOB.",
    b".BOOOOOOOOOOOOB.",
    b".BOOOOOOOOOOOOB.",
    b".BOOOOOBBOOOOOB.",
    b".BOOOOBOOBOOOOB.",
    b"..BOOOOBBOOOOB..",
    b"...BOOOOOOOOB...",
    b"....BBBBBBBB....",
    b"................",
    b"................",
];

fn draw(state: IconState) -> Icon {
    // Left and right eye, rows 6, 7 and 8; K is the yellow eye colour.
    let eyes: [&[u8; 2]; 6] = match state {
        IconState::Watching => [b"OO", b"OO", b"KK", b"KK", b"KK", b"KK"],
        IconState::Paused => [b"OO", b"OO", b"OO", b"OO", b"BB", b"BB"],
        IconState::Blocked => [b"KO", b"OK", b"OK", b"KO", b"KO", b"OK"],
    };
    let colour = |c: u8| match (state, c) {
        (IconState::Paused, b'O') => [140, 140, 140],
        (IconState::Paused, _) => [60, 60, 60],
        (_, b'B') => [120, 120, 128],
        (_, b'O') => [65, 65, 72],
        _ => [245, 205, 40],
    };
    let mut data = Vec::with_capacity(16 * 16 * 4);
    for (y, row) in FACE.iter().enumerate() {
        for (x, &c) in row.iter().enumerate() {
            let c = match (y, x) {
                (6..=8, 4 | 5) => eyes[(y - 6) * 2][x - 4],
                (6..=8, 10 | 11) => eyes[(y - 6) * 2 + 1][x - 10],
                _ => c,
            };
            // ARGB32 in network byte order.
            match c {
                b'.' => data.extend([0, 0, 0, 0]),
                c => {
                    data.push(255);
                    data.extend(colour(c));
                }
            }
        }
    }
    Icon { width: 16, height: 16, data }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_are_16_px_and_differ_by_state() {
        let [w, p, b] = [IconState::Watching, IconState::Paused, IconState::Blocked].map(draw);
        assert_eq!(w.data.len(), 16 * 16 * 4);
        assert_ne!(w.data, p.data);
        assert_ne!(w.data, b.data);
        // Pixel (4, 7) is a yellow eye while watching.
        let px = (7 * 16 + 4) * 4;
        assert_eq!(&w.data[px..px + 4], &[255, 245, 205, 40]);
    }
}
