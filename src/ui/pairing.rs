//! "Do both screens show this number?", the first time two devices connect.

use super::window;
use crate::app::app;
use crate::core::i18n::{tr, trf};
use crate::link::net::Conn;
use adw::prelude::*;
use gtk::glib;
use std::cell::RefCell;

thread_local! {
    static OPEN: RefCell<glib::WeakRef<adw::AlertDialog>> = RefCell::default();
}

fn open() -> Option<adw::AlertDialog> {
    OPEN.with_borrow(glib::WeakRef::upgrade)
}

pub fn is_open() -> bool {
    open().is_some()
}

/// Because the other device has answered, or is gone.
pub fn close() {
    if let Some(dialog) = open() {
        OPEN.with_borrow(|open| open.set(None));
        dialog.force_close();
    }
}

pub fn present(conn: Conn, name: &str, code: &str) {
    let Some(parent) = window::current() else { return };
    close();
    // It has to be read whole: never shortened, like the rest of the texts.
    let number = gtk::Label::builder().label(code).css_classes(["pairing-code", "numeric"]).halign(gtk::Align::Center).build();
    let dialog = adw::AlertDialog::builder()
        .heading(trf("¿Conectar con %@?", &[&name]))
        .body(tr("Comprueba que en su pantalla sale el mismo número. A partir de ahora cada uno podrá ver y controlar lo que suena en el otro."))
        .extra_child(&number)
        .close_response("no")
        .default_response("yes")
        .build();
    dialog.add_responses(&[("no", tr("No es el mismo")), ("yes", tr("Conectar"))]);
    dialog.set_response_appearance("yes", adw::ResponseAppearance::Suggested);
    OPEN.with_borrow(|open| open.set(Some(&dialog)));
    dialog.connect_response(None, move |dialog, response| {
        // Closed from the code, not by the user.
        if open().as_ref() == Some(dialog) {
            OPEN.with_borrow(|open| open.set(None));
            app().links.answer(conn, response == "yes");
        }
    });
    dialog.present(Some(&parent));
}
