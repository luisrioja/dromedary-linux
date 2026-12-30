//! Mini player along the bottom of the window. Clicking it opens the full one. Above it, what plays on another
//! device while nothing plays here.

use super::artwork::{Artwork, Shape};
use super::{cards, column, icon, icon_button, now_playing, row, text, watch, With};
use crate::app::{app, spawn};
use crate::core::i18n::{tr, trf};
use adw::prelude::*;

pub fn build() -> gtk::Revealer {
    let artwork = Artwork::new(Shape::Fixed(36), 6.0, cards::NOTE);
    artwork.set_valign(gtk::Align::Center);
    let (title, subtitle) = (text("", &["player-title"]), text("", &["dim-label", "tiny"]));
    let texts = column(0).with(&title).with(&subtitle);
    texts.set_valign(gtk::Align::Center);
    texts.set_hexpand(true);
    let open = gtk::Button::builder().child(&row(12).with(&artwork).with(&texts)).css_classes(["flat", "player-open"]).hexpand(true).tooltip_text(tr("Abrir el reproductor")).build();
    open.connect_clicked(|_| now_playing::present());
    let toggle = icon_button("dromedary-play-symbolic", "");
    toggle.connect_clicked(|_| app().player.toggle());
    let next = icon_button("dromedary-next-symbolic", "");
    next.connect_clicked(|_| app().player.forward());
    let bar = row(4).with(&open).with(&toggle).with(&next);
    bar.add_css_class("player-bar");
    let revealer = gtk::Revealer::builder().child(&bar).transition_type(gtk::RevealerTransitionType::SlideUp).transition_duration(200).build();

    let show_track = move |revealer: &gtk::Revealer| {
        let current = app().player.current();
        revealer.set_reveal_child(current.is_some());
        let Some(item) = current else { return };
        artwork.set_url(item.artwork_url.clone());
        title.set_label(&item.title);
        subtitle.set_label(&item.subtitle);
        subtitle.set_visible(!item.subtitle.is_empty());
        next.set_sensitive(!item.is_live());
        next.set_icon_name(if item.is_podcast() { "dromedary-forward-30-symbolic" } else { "dromedary-next-symbolic" });
        next.set_tooltip_text(Some(if item.is_podcast() { tr("Avanzar 30 segundos") } else { tr("Siguiente") }));
    };
    let show_state = move |_: &gtk::Revealer| {
        let playing = app().player.is_playing();
        toggle.set_icon_name(if playing { "dromedary-pause-symbolic" } else { "dromedary-play-symbolic" });
        toggle.set_tooltip_text(Some(if playing { tr("Pausa") } else { tr("Reproducir") }));
    };
    show_track(&revealer);
    show_state(&revealer);
    watch(&app().player, "track", &revealer, show_track);
    watch(&app().player, "state", &revealer, show_state);
    revealer
}

/// "Playing on iPhone", with a button to carry on here.
pub fn elsewhere() -> gtk::Revealer {
    let (title, subtitle) = (text("", &["accent", "small"]), text("", &["dim-label", "tiny"]));
    let texts = column(0).with(&title).with(&subtitle);
    texts.set_valign(gtk::Align::Center);
    texts.set_hexpand(true);
    let go_on = gtk::Button::builder().label(tr("Seguir aquí")).css_classes(["small-pill", "suggested-action"]).valign(gtk::Align::Center).build();
    go_on.connect_clicked(|_| {
        if let Some(device) = app().devices.playing() {
            spawn(app().devices.continue_here(device));
        }
    });
    let bar = row(12).with(&icon("dromedary-devices-symbolic", &["accent"])).with(&texts).with(&go_on);
    bar.add_css_class("elsewhere-bar");
    let revealer = gtk::Revealer::builder().child(&bar).transition_type(gtk::RevealerTransitionType::SlideUp).transition_duration(200).build();

    let show = move |revealer: &gtk::Revealer| {
        let device = app().devices.playing().filter(|_| !app().player.is_playing());
        revealer.set_reveal_child(device.is_some());
        let Some(device) = device else { return };
        title.set_label(&trf("Sonando en %@", &[&device.name]));
        subtitle.set_label(&device.what());
    };
    show(&revealer);
    watch(&app().bus, "devices", &revealer, show.clone());
    watch(&app().player, "state", &revealer, show);
    revealer
}
