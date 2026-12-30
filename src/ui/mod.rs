//! GTK widgets and screens.

pub mod artwork;
pub mod cards;
pub mod detail;
pub mod grid;
pub mod devices;
pub mod home;
pub mod library;
pub mod lidarr;
pub mod list;
pub mod loadable;
pub mod lyrics;
pub mod menu;
pub mod nav;
pub mod now_playing;
pub mod pairing;
pub mod player_bar;
pub mod radio;
pub mod search;
pub mod settings;
pub mod song_row;
pub mod window;

use crate::app::{app, spawn};
use crate::core::http::Error;
use crate::core::i18n::tr;
use adw::prelude::*;
use gtk::glib;
use gtk::pango;
use std::cell::Cell;

// MARK: Small constructors

/// A single line that gets an ellipsis when it doesn't fit.
pub fn text(content: &str, classes: &[&str]) -> gtk::Label {
    gtk::Label::builder().label(content).xalign(0.0).ellipsize(pango::EllipsizeMode::End).css_classes(classes).build()
}

/// Wrapping text, cut after `lines` lines (-1 for no limit).
pub fn paragraph(content: &str, classes: &[&str], lines: i32) -> gtk::Label {
    let label = text(content, classes);
    label.set_wrap(true);
    label.set_wrap_mode(pango::WrapMode::WordChar);
    label.set_lines(lines);
    if lines < 0 {
        label.set_ellipsize(pango::EllipsizeMode::None);
    }
    label
}

pub fn centered(label: gtk::Label) -> gtk::Label {
    label.set_xalign(0.5);
    label.set_justify(gtk::Justification::Center);
    label
}

pub fn column(spacing: i32) -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Vertical, spacing)
}

pub fn row(spacing: i32) -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Horizontal, spacing)
}

pub trait With: Sized {
    fn with(self, child: &impl IsA<gtk::Widget>) -> Self;
    fn with_all<W: IsA<gtk::Widget>>(self, children: impl IntoIterator<Item = W>) -> Self {
        children.into_iter().fold(self, |this, child| this.with(&child))
    }
}

impl With for gtk::Box {
    fn with(self, child: &impl IsA<gtk::Widget>) -> Self {
        self.append(child);
        self
    }
}

pub fn icon(name: &str, classes: &[&str]) -> gtk::Image {
    gtk::Image::builder().icon_name(name).css_classes(classes).build()
}

pub fn icon_button(name: &str, tooltip: &str) -> gtk::Button {
    gtk::Button::builder().icon_name(name).tooltip_text(tooltip).css_classes(["flat", "circular"]).valign(gtk::Align::Center).build()
}

/// An icon followed by a label, for wide buttons.
pub fn button_content(name: &str, title: &str) -> gtk::Box {
    let content = row(8).with(&icon(name, &[])).with(&text(title, &[]));
    content.set_halign(gtk::Align::Center);
    content
}

pub fn wide_button(name: &str, title: &str, classes: &[&str]) -> gtk::Button {
    let button = gtk::Button::builder().child(&button_content(name, title)).hexpand(true).build();
    button.add_css_class("wide");
    classes.iter().for_each(|class| button.add_css_class(class));
    button
}

/// "Reproducir" and "Aleatorio", side by side.
pub fn play_shuffle_buttons(play: impl Fn(bool) + Clone + 'static) -> gtk::Box {
    let buttons = row(14);
    buttons.set_homogeneous(true);
    for (name, title, shuffled) in [("dromedary-play-symbolic", tr("Reproducir"), false), ("dromedary-shuffle-symbolic", tr("Aleatorio"), true)] {
        let button = wide_button(name, title, &["tinted"]);
        let play = play.clone();
        button.connect_clicked(move |_| play(shuffled));
        buttons.append(&button);
    }
    buttons
}

pub fn section_title(title: &str) -> gtk::Label {
    let label = text(title, &["section-title"]);
    label.set_accessible_role(gtk::AccessibleRole::Heading);
    label
}

/// Fills a screen that has nothing to show. A button can be appended to it.
pub fn status_page(symbol: &str, title: &str, description: &str) -> gtk::Box {
    let page = column(12);
    page.add_css_class("status-page");
    page.set_valign(gtk::Align::Center);
    page.set_vexpand(true);
    page.set_hexpand(true);
    page.append(&icon(symbol, &["status-icon"]));
    for (content, class, width) in [(title, "status-title", 36), (description, "dim-label", 52)] {
        if !content.is_empty() {
            let label = centered(paragraph(content, &[class], -1));
            label.set_max_width_chars(width);
            page.append(&label);
        }
    }
    page
}

pub fn not_configured(service: &str) -> gtk::Widget {
    let title = crate::core::i18n::trf("%@ no está configurado", &[&service]);
    let page = status_page("dromedary-server-symbolic", &title, tr("Añade el servidor en Ajustes."));
    let button = gtk::Button::builder().label(tr("Ajustes")).halign(gtk::Align::Center).css_classes(["pill", "suggested-action"]).build();
    button.connect_clicked(|_| settings::present());
    page.append(&button);
    page.upcast()
}

pub fn no_results(query: &str) -> gtk::Widget {
    status_page("dromedary-search-symbolic", tr("Sin resultados"), query).upcast()
}

// MARK: Behavior

/// Calls back on a signal of a long-lived object for as long as the widget exists.
pub fn watch<W: IsA<gtk::Widget>>(source: &impl IsA<glib::Object>, signal: &str, widget: &W, callback: impl Fn(&W) + 'static) {
    let weak = widget.downgrade();
    let handler = source.connect_local(signal, false, move |_| {
        if let Some(widget) = weak.upgrade() {
            callback(&widget);
        }
        None
    });
    let (source, handler) = (source.downgrade(), Cell::new(Some(handler)));
    widget.connect_destroy(move |_| {
        if let (Some(source), Some(handler)) = (source.upgrade(), handler.take()) {
            source.disconnect(handler);
        }
    });
}

/// Runs an action started by a button, showing its error if it fails.
pub fn attempt(work: impl Future<Output = Result<(), Error>> + 'static) {
    spawn(async move {
        if let Err(error) = work.await {
            app().toast(&error.to_string());
        }
    });
}
