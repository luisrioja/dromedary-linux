//! The user's other devices: the bar that says what plays elsewhere or what is being controlled, and the list in the
//! speaker menu. Those on the same network come from `app::links`; the rest, only through Navidrome, from `app::devices`.

use super::{column, icon, icon_button, menu, row, text, watch, With};
use crate::app::devices::Device;
use crate::app::links::Shown;
use crate::app::{app, spawn};
use crate::core::i18n::{tr, trf};
use adw::prelude::*;
use std::cell::Cell;

/// The same device can be seen both ways.
struct Row {
    linked: Option<Shown>,
    far: Option<Device>,
}

impl Row {
    fn name(&self) -> &str {
        self.linked.as_ref().map(|linked| &linked.name).or(self.far.as_ref().map(|far| &far.name)).map_or("", String::as_str)
    }

    fn open(&self) -> Option<&Shown> {
        self.linked.as_ref().filter(|linked| linked.open)
    }

    /// Its connection knows better than the server.
    fn is_playing(&self) -> bool {
        self.open().map_or_else(|| self.far.as_ref().is_some_and(|far| far.playing), |linked| linked.playing)
    }

    fn what(&self) -> Option<String> {
        self.open().map_or_else(|| self.far.as_ref().map(Device::what), |linked| linked.what.clone())
    }

    fn is_controlled(&self) -> bool {
        self.open().is_some_and(|linked| app().deck.target().is_some_and(|(id, _)| id == linked.id))
    }

    fn continue_here(&self) {
        match (self.open(), &self.far) {
            (Some(linked), _) => app().links.continue_here(linked.conn),
            (None, Some(far)) => spawn(app().devices.continue_here(far.clone())),
            (None, None) => {}
        }
    }
}

fn rows() -> Vec<Row> {
    let mut far = app().devices.others();
    let mut rows: Vec<Row> = app().links.shown().into_iter().map(|linked| {
        let same = far.iter().position(|device| device.id.as_ref() == Some(&linked.id));
        Row { far: same.map(|index| far.remove(index)), linked: Some(linked) }
    }).collect();
    rows.extend(far.into_iter().map(|device| Row { linked: None, far: Some(device) }));
    rows.sort_by_key(|row| !row.is_playing());
    rows
}

fn pill(label: &str, main: bool, action: impl Fn() + 'static) -> gtk::Button {
    let button = gtk::Button::builder().label(label).css_classes(["small-pill"]).valign(gtk::Align::Center).build();
    if main {
        button.add_css_class("suggested-action");
    }
    button.connect_clicked(move |button| {
        if let Some(popover) = button.ancestor(gtk::Popover::static_type()).and_downcast::<gtk::Popover>() {
            popover.popdown();
        }
        action();
    });
    button
}

/// Above the mini player. While another device is controlled, a way back; otherwise, what plays on another one.
pub fn bar() -> gtk::Revealer {
    let (title, subtitle) = (text("", &["accent", "small"]), text("", &["dim-label", "tiny"]));
    let texts = column(0).with(&title).with(&subtitle);
    texts.set_valign(gtk::Align::Center);
    texts.set_hexpand(true);
    let first = || rows().into_iter().find(Row::is_playing);
    let connect = pill(tr("Conectar"), false, move || {
        if let Some(linked) = first().and_then(|row| row.linked) {
            app().links.pair(linked.conn);
        }
    });
    let control = pill(tr("Controlar"), false, move || {
        if let Some(conn) = first().and_then(|row| row.open().map(|linked| linked.conn)) {
            app().links.control(conn);
        }
    });
    let go_on = pill(tr("Seguir aquí"), true, move || {
        if let Some(row) = rows().into_iter().find(Row::is_controlled).or_else(first) {
            row.continue_here();
        }
    });
    let back = icon_button("dromedary-close-down-symbolic", tr("Volver a este ordenador"));
    back.connect_clicked(|_| app().deck.release());
    let bar = row(10).with(&icon("dromedary-devices-symbolic", &["accent"])).with(&texts).with(&connect).with(&control).with(&go_on).with(&back);
    bar.add_css_class("elsewhere-bar");
    let revealer = gtk::Revealer::builder().child(&bar).transition_type(gtk::RevealerTransitionType::SlideUp).transition_duration(200).build();

    let show = move |revealer: &gtk::Revealer| {
        let deck = &app().deck;
        let playing = first().filter(|_| !deck.is_playing());
        let target = deck.target();
        revealer.set_reveal_child(target.is_some() || playing.is_some());
        back.set_visible(target.is_some());
        if let Some((_, name)) = target {
            title.set_label(&trf("Controlando %@", &[&name]));
            subtitle.set_visible(false);
            control.set_visible(false);
            connect.set_visible(false);
            go_on.set_visible(deck.current().is_some());
        } else if let Some(row) = playing {
            title.set_label(&trf("Sonando en %@", &[&row.name()]));
            subtitle.set_label(&row.what().unwrap_or_default());
            subtitle.set_visible(true);
            control.set_visible(row.open().is_some());
            connect.set_visible(row.linked.is_some() && row.open().is_none());
            go_on.set_visible(true);
        }
    };
    show(&revealer);
    watch(&app().bus, "devices", &revealer, show.clone());
    for signal in ["target", "track", "state"] {
        watch(&app().deck, signal, &revealer, show.clone());
    }
    revealer
}

/// For the top of the window, while there are others: with nothing playing, the speaker menu can't be reached.
pub fn button() -> gtk::Button {
    let button = icon_button("dromedary-devices-symbolic", tr("Otros dispositivos"));
    button.connect_clicked(|button| {
        let content = list();
        content.add_css_class("filter-content");
        let popover = gtk::Popover::builder().child(&content).width_request(300).build();
        menu::present(&popover, button, None);
    });
    let show = |button: &gtk::Button| button.set_visible(!rows().is_empty());
    show(&button);
    watch(&app().bus, "devices", &button, show);
    button
}

/// For the speaker menu too.
pub fn list() -> gtk::Box {
    let content = column(2);
    let show = |content: &gtk::Box| {
        while let Some(child) = content.first_child() {
            content.remove(&child);
        }
        let rows = rows();
        content.set_visible(!rows.is_empty());
        content.append(&text(tr("Otros dispositivos"), &["heading", "devices-title"]));
        rows.into_iter().for_each(|row| content.append(&device(row)));
    };
    show(&content);
    watch(&app().bus, "devices", &content, show);
    watch(&app().deck, "target", &content, show);
    // The popover may be closed in more than one way, but it always goes away.
    app().devices.list_shown(true);
    let shown = Cell::new(true);
    content.connect_destroy(move |_| {
        if shown.replace(false) {
            app().devices.list_shown(false);
        }
    });
    content
}

fn device(device: Row) -> gtk::Box {
    let (playing, what) = (device.is_playing(), device.what());
    let about = match &what {
        Some(what) if playing => what.clone(),
        Some(what) => format!("{} · {what}", tr("En pausa")),
        None if device.open().is_some() => tr("Conectado").into(),
        None => tr("En la misma red, sin conectar").into(),
    };
    let texts = column(0).with(&text(device.name(), &[])).with(&text(&about, &["dim-label", "tiny"]));
    texts.set_hexpand(true);
    let title = row(10).with(&icon("dromedary-devices-symbolic", &[if playing { "accent" } else { "dim-label" }])).with(&texts);
    let actions = row(6);
    actions.add_css_class("device-actions");
    if let Some(linked) = &device.linked {
        let conn = linked.conn;
        if device.is_controlled() {
            actions.append(&pill(tr("Volver a este ordenador"), true, || app().deck.release()));
        } else if linked.open {
            actions.append(&pill(tr("Controlar"), true, move || app().links.control(conn)));
            if app().player.current().is_some() {
                actions.append(&pill(tr("Enviar allí"), false, move || app().links.send_there(conn)));
            }
        } else {
            actions.append(&pill(tr("Conectar"), true, move || app().links.pair(conn)));
        }
    }
    if what.is_some() {
        actions.append(&pill(tr("Seguir aquí"), false, move || device.continue_here()));
    }
    let content = column(6).with(&title).with(&actions);
    content.add_css_class("device");
    content
}
