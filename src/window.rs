//! The settings window. Settings are saved to the config file, which the
//! running black_cat watches; device state is read from its status file.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, glib};

use crate::config::{Config, Shortcut, format_duration, parse_duration};
use crate::keys;
use crate::status::{Event, EventKind, KeyboardStatus, Log, Status};

const APP_ID: &str = "io.github.pawlenartowicz.BlackCat";

pub fn run() -> glib::ExitCode {
    let app = adw::Application::builder().application_id(APP_ID).build();
    app.connect_activate(|app| match app.active_window() {
        Some(window) => window.present(),
        None => build(app),
    });
    app.run_with_args::<&str>(&[])
}

fn group(title: &str, description: &str) -> adw::PreferencesGroup {
    let g = adw::PreferencesGroup::builder().title(title).build();
    if !description.is_empty() {
        g.set_description(Some(description));
    }
    g
}

/// A row with a slider from `min` to `max`, rounded to `digits` decimals, with a mark at
/// the default; the value is shown, as `format` writes it, only when `format` is given.
fn slider_row(
    title: &str,
    subtitle: &str,
    (min, max, default): (f64, f64, f64),
    digits: i32,
    format: Option<fn(f64) -> String>,
    value: f64,
    on_change: impl Fn(f64) + 'static,
) -> adw::ActionRow {
    let row = adw::ActionRow::builder().title(title).subtitle(subtitle).build();
    let scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, min, max, 10f64.powi(-digits));
    scale.set_width_request(220);
    scale.set_valign(gtk::Align::Center);
    scale.set_round_digits(digits);
    scale.set_digits(digits);
    scale.set_draw_value(format.is_some());
    if let Some(format) = format {
        scale.set_format_value_func(move |_, v| format(v));
    }
    scale.set_value_pos(gtk::PositionType::Right);
    scale.add_mark(default, gtk::PositionType::Bottom, None);
    scale.set_value(value);
    scale.connect_value_changed(move |s| on_change(s.value()));
    row.add_suffix(&scale);
    // Also names the slider for screen readers, after the row title.
    row.set_activatable_widget(Some(&scale));
    row
}

fn build(app: &adw::Application) {
    let cfg = Rc::new(RefCell::new(Config::load()));
    let edit = {
        let cfg = cfg.clone();
        move |f: &dyn Fn(&mut Config)| {
            f(&mut cfg.borrow_mut());
            cfg.borrow().save();
        }
    };
    let page = adw::PreferencesPage::new();

    let logo = gdk::Texture::from_bytes(&glib::Bytes::from_static(include_bytes!("../data/logo.png")))
        .expect("the built-in logo decodes");
    let logo = gtk::Picture::builder().paintable(&logo).can_shrink(true).alternative_text("Black Cat").build();
    let top = adw::PreferencesGroup::new();
    top.add(&adw::Clamp::builder().maximum_size(360).child(&logo).build());
    page.add(&top);

    let detection = group(
        "Detection",
        "Keys are scored in memory and never sent. They are not saved either, unless you turn that on for the log.",
    );
    let e = edit.clone();
    let defaults = Config::default();
    detection.add(&slider_row(
        "Sensitivity",
        "When a keyboard is blocked. Right catches gentler paws; odd typing may set it off",
        (-1.0, 1.0, defaults.sensitivity),
        2,
        None,
        cfg.borrow().sensitivity,
        move |v| e(&|c| c.sensitivity = v),
    ));
    let e = edit.clone();
    detection.add(&slider_row(
        "Critical-key sensitivity",
        "How many times sooner than blocking Enter, Delete, Backspace, Escape, Tab and F-keys pause for 2 seconds. 1 turns this off",
        (1.0, 6.0, defaults.critical_sensitivity),
        1,
        Some(|v| if v <= 1.0 { "Off".into() } else { format!("{v:.1}×") }),
        cfg.borrow().critical_sensitivity,
        move |v| e(&|c| c.critical_sensitivity = v),
    ));
    page.add(&detection);

    let unlock = group("Unlock", "");
    let auto_row = adw::ActionRow::builder()
        .title("Unlock automatically")
        .subtitle("After this long without a key pressed on the blocked keyboard")
        .build();
    let auto = gtk::Switch::builder().active(cfg.borrow().auto_unlock).valign(gtk::Align::Center).build();
    auto_row.add_suffix(&auto);
    auto_row.set_activatable_widget(Some(&auto));
    let e = edit.clone();
    auto.connect_active_notify(move |s| {
        let on = s.is_active();
        e(&|c| c.auto_unlock = on)
    });
    unlock.add(&auto_row);
    let delay_row = adw::ActionRow::builder().title("Time until unlock").subtitle("minutes:seconds").build();
    // Up to an hour; the arrows step 5 seconds, Page Up/Down a minute.
    let delay = gtk::SpinButton::new(Some(&gtk::Adjustment::new(15.0, 1.0, 3600.0, 5.0, 60.0, 0.0)), 5.0, 0);
    delay.set_valign(gtk::Align::Center);
    delay.connect_output(|s| {
        s.set_text(&format_duration(s.value() as u32));
        glib::Propagation::Stop
    });
    delay.connect_input(|s| Some(parse_duration(&s.text()).map(f64::from).ok_or(())));
    delay.set_value(f64::from(cfg.borrow().auto_unlock_seconds));
    delay_row.add_suffix(&delay);
    delay_row.set_activatable_widget(Some(&delay));
    auto.bind_property("active", &delay_row, "sensitive").sync_create().build();
    let e = edit.clone();
    delay.connect_value_changed(move |s| {
        let seconds = s.value() as u32;
        e(&|c| c.auto_unlock_seconds = seconds)
    });
    unlock.add(&delay_row);

    let shortcut_row = adw::ActionRow::builder()
        .title("Unlock shortcut")
        .subtitle("Needs Ctrl, Alt or Super, so a paw cannot press it by accident")
        .build();
    let label = gtk::Label::new(Some(&cfg.borrow().shortcut.to_string()));
    label.set_valign(gtk::Align::Center);
    let change = gtk::Button::builder().label("Change…").valign(gtk::Align::Center).build();
    shortcut_row.add_suffix(&label);
    shortcut_row.add_suffix(&change);
    unlock.add(&shortcut_row);
    page.add(&unlock);

    let log_row = adw::ActionRow::builder()
        .title("Log")
        .subtitle("The last blocks and tactical pauses, until you log out")
        .activatable(true)
        .build();
    log_row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    let log_group = group("", "");
    log_group.add(&log_row);
    let keys_row = adw::ActionRow::builder()
        .title("Save keys in the log")
        .subtitle("Shows which keys set off each block. They can be part of a password, and any program you run can read them")
        .build();
    let save_keys = gtk::Switch::builder().active(cfg.borrow().log_keys).valign(gtk::Align::Center).build();
    keys_row.add_suffix(&save_keys);
    keys_row.set_activatable_widget(Some(&save_keys));
    let e = edit.clone();
    save_keys.connect_active_notify(move |s| {
        let on = s.is_active();
        e(&|c| c.log_keys = on)
    });
    log_group.add(&keys_row);
    page.add(&log_group);

    let banner = gtk::Label::builder().label("black_cat is not running").css_classes(["warning"]).margin_top(6).build();
    page.set_vexpand(true);
    let view = gtk::Box::new(gtk::Orientation::Vertical, 0);
    view.append(&adw::HeaderBar::new());
    view.append(&banner);
    view.append(&page);
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("black_cat")
        .default_width(620)
        .default_height(640)
        .content(&view)
        .build();

    // Recording reads the next key combination typed into this window.
    let recording = Rc::new(Cell::new(false));
    let r = recording.clone();
    change.connect_clicked(move |b| {
        let on = !r.get();
        r.set(on);
        b.set_label(if on { "Press the new shortcut…" } else { "Change…" });
    });
    let keys_in = gtk::EventControllerKey::new();
    keys_in.set_propagation_phase(gtk::PropagationPhase::Capture);
    let r = recording.clone();
    let e = edit.clone();
    keys_in.connect_key_pressed(move |_, keyval, keycode, state| {
        if !r.get() {
            return glib::Propagation::Proceed;
        }
        if keyval == gdk::Key::Escape {
            r.set(false);
            change.set_label("Change…");
            return glib::Propagation::Stop;
        }
        // On Linux, GDK's hardware keycode is the evdev code plus 8.
        let code = keycode.saturating_sub(8) as u16;
        if keys::is_modifier(code) {
            return glib::Propagation::Stop;
        }
        let shortcut = Shortcut {
            ctrl: state.contains(gdk::ModifierType::CONTROL_MASK),
            alt: state.contains(gdk::ModifierType::ALT_MASK),
            shift: state.contains(gdk::ModifierType::SHIFT_MASK),
            super_: state.contains(gdk::ModifierType::SUPER_MASK),
            key: code,
        };
        if shortcut.is_paw_safe() {
            e(&|c| c.shortcut = shortcut);
            label.set_label(&shortcut.to_string());
            r.set(false);
            change.set_label("Change…");
        }
        glib::Propagation::Stop
    });
    window.add_controller(keys_in);
    let w = window.downgrade();
    log_row.connect_activated(move |_| {
        if let Some(window) = w.upgrade() {
            log_window(&window);
        }
    });

    // The device list follows the running black_cat's status file.
    let mut devices = devices_group(None, &cfg.borrow().shortcut);
    page.add(&devices);
    let mut shown: Option<Status> = None;
    let mut refresh = {
        let (window, page, cfg) = (window.downgrade(), page.clone(), cfg.clone());
        move || {
            if window.upgrade().is_none() {
                return glib::ControlFlow::Break;
            }
            let status = Status::read();
            if shown != status {
                banner.set_visible(status.is_none());
                let new = devices_group(status.as_ref(), &cfg.borrow().shortcut);
                page.remove(&devices);
                page.add(&new);
                devices = new;
                shown = status;
            }
            glib::ControlFlow::Continue
        }
    };
    refresh();
    glib::timeout_add_local(std::time::Duration::from_millis(500), refresh);
    window.present();
}

fn devices_group(status: Option<&Status>, shortcut: &Shortcut) -> adw::PreferencesGroup {
    let g =
        group("Devices", "Each keyboard is blocked on its own. The touchpad is blocked with the built-in keyboard.");
    let Some(status) = status else { return g };
    let state = |k: &KeyboardStatus| match k {
        _ if status.paused => "Paused".to_string(),
        KeyboardStatus { blocked: true, unlock_in: Some(s), .. } => {
            format!("Blocked, unlocks in {}", format_duration(*s))
        }
        KeyboardStatus { blocked: true, .. } => format!("Blocked until {shortcut} or the tray menu unlocks it"),
        KeyboardStatus { critical_paused: true, .. } => "Critical keys paused".to_string(),
        _ => "Watching".to_string(),
    };
    for k in &status.keyboards {
        let kind = if k.built_in { "Built-in keyboard" } else { "Keyboard" };
        let row = adw::ActionRow::builder()
            .title(glib::markup_escape_text(&k.name))
            .subtitle(format!("{kind} · {}", state(k)))
            .build();
        row.add_prefix(&gtk::Image::from_icon_name("input-keyboard-symbolic"));
        g.add(&row);
    }
    let built_in_blocked = status.keyboards.iter().any(|k| k.built_in && k.blocked);
    for name in &status.touchpads {
        let state = if built_in_blocked { "Blocked" } else { "Free" };
        let row = adw::ActionRow::builder()
            .title(glib::markup_escape_text(name))
            .subtitle(format!("Touchpad · {state}"))
            .build();
        row.add_prefix(&gtk::Image::from_icon_name("input-touchpad-symbolic"));
        g.add(&row);
    }
    if status.denied > 0 {
        g.add(
            &adw::ActionRow::builder()
                .title("Some input devices cannot be read")
                .subtitle("Run “sudo usermod -aG input $USER”, then log out and back in.")
                .css_classes(["warning"])
                .build(),
        );
    }
    g
}

/// Lists the log, newest first, as it is when opened.
fn log_window(parent: &adw::ApplicationWindow) {
    let log = Log::read();
    let g = group("", if log.event.is_empty() { "Nothing has been blocked since you logged in." } else { "" });
    for event in log.event.iter().rev() {
        g.add(&event_row(event));
    }
    let page = adw::PreferencesPage::new();
    page.add(&g);
    page.set_vexpand(true);
    let view = gtk::Box::new(gtk::Orientation::Vertical, 0);
    view.append(&adw::HeaderBar::new());
    view.append(&page);
    adw::Window::builder()
        .transient_for(parent)
        .modal(true)
        .title("Log")
        .default_width(620)
        .default_height(560)
        .content(&view)
        .build()
        .present();
}

fn event_row(e: &Event) -> adw::ActionRow {
    let time =
        glib::DateTime::from_unix_local(e.at).and_then(|t| t.format("%H:%M:%S")).map_or(String::new(), Into::into);
    let kind = match e.kind {
        EventKind::Block => "Blocked",
        EventKind::TacticalPause => "Tactical pause",
    };
    let keys: Vec<String> = e
        .keys
        .iter()
        .map(|p| {
            let held = p.held_ms.map_or("still held".into(), |ms| format!("held {ms} ms"));
            format!("{} +{} ms ({held})", p.key.map_or("key".into(), keys::key_name), p.at_ms)
        })
        .collect();
    let subtitle = format!("Score {:.1}, threshold {:.1}: {}", e.score, e.threshold, keys.join(" · "));
    // Row titles are read as Pango markup, and device names may hold & or <.
    adw::ActionRow::builder()
        .title(glib::markup_escape_text(&format!("{time} · {kind} · {}", e.keyboard)).as_str())
        .subtitle(glib::markup_escape_text(&subtitle).as_str())
        .build()
}
