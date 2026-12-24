//! Context menus and "…" buttons. Menus are built when opened, so rows and cards stay light.

use super::{column, icon, row, text, With};
use crate::core::i18n::tr;
use adw::prelude::*;
use gtk::gdk;
use gtk::glib;
use std::rc::Rc;

pub enum Entry {
    Action { label: String, icon: &'static str, destructive: bool, run: Box<dyn Fn()> },
    Separator,
}

pub fn action(label: &str, icon: &'static str, run: impl Fn() + 'static) -> Entry {
    Entry::Action { label: label.into(), icon, destructive: false, run: Box::new(run) }
}

pub fn destructive(label: &str, icon: &'static str, run: impl Fn() + 'static) -> Entry {
    Entry::Action { label: label.into(), icon, destructive: true, run: Box::new(run) }
}

type Entries = Rc<dyn Fn(&gtk::Widget) -> Vec<Entry>>;

/// Opens on right click, long press or the Menu key. The closure gets the widget the menu is for.
pub fn attach(widget: &impl IsA<gtk::Widget>, entries: impl Fn(&gtk::Widget) -> Vec<Entry> + 'static) {
    let entries: Entries = Rc::new(entries);
    let click = gtk::GestureClick::builder().button(gdk::BUTTON_SECONDARY).build();
    click.connect_pressed(glib::clone!(
        #[strong] entries,
        move |gesture, _, x, y| {
            gesture.set_state(gtk::EventSequenceState::Claimed);
            if let Some(widget) = gesture.widget() {
                popup(&widget, Some((x, y)), entries(&widget));
            }
        }
    ));
    widget.add_controller(click);
    let press = gtk::GestureLongPress::builder().touch_only(true).build();
    press.connect_pressed(glib::clone!(
        #[strong] entries,
        move |gesture, x, y| {
            gesture.set_state(gtk::EventSequenceState::Claimed);
            if let Some(widget) = gesture.widget() {
                popup(&widget, Some((x, y)), entries(&widget));
            }
        }
    ));
    widget.add_controller(press);
    let keys = gtk::EventControllerKey::new();
    keys.connect_key_pressed(move |controller, key, _, modifiers| {
        let shift = modifiers.contains(gdk::ModifierType::SHIFT_MASK);
        if key == gdk::Key::Menu || (key == gdk::Key::F10 && shift) {
            if let Some(widget) = controller.widget() {
                popup(&widget, None, entries(&widget));
            }
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    widget.add_controller(keys);
}

/// A "…" button.
pub fn button(entries: impl Fn(&gtk::Widget) -> Vec<Entry> + 'static) -> gtk::Button {
    let button = super::icon_button("dromedary-more-symbolic", tr("Más opciones"));
    button.connect_clicked(move |button| popup(button, None, entries(button.upcast_ref())));
    button
}

pub fn popup(anchor: &impl IsA<gtk::Widget>, at: Option<(f64, f64)>, entries: Vec<Entry>) {
    let content = column(0);
    let popover = gtk::Popover::builder().child(&content).css_classes(["menu", "app-menu"]).has_arrow(false).build();
    for entry in entries {
        match entry {
            Entry::Separator => content.append(&gtk::Separator::new(gtk::Orientation::Horizontal)),
            Entry::Action { label, icon: name, destructive, run } => {
                let label = text(&label, &[]);
                label.set_hexpand(true);
                label.set_ellipsize(gtk::pango::EllipsizeMode::None);
                let button = gtk::Button::builder().child(&row(10).with(&icon(name, &[])).with(&label)).css_classes(["flat", "menu-item"]).build();
                button.set_accessible_role(gtk::AccessibleRole::MenuItem);
                if destructive {
                    button.add_css_class("error");
                }
                button.connect_clicked(glib::clone!(
                    #[weak] popover,
                    move |_| {
                        popover.popdown();
                        run();
                    }
                ));
                content.append(&button);
            }
        }
    }
    present(&popover, anchor, at);
}

/// Shows a popover that exists only while it's open.
pub fn present(popover: &gtk::Popover, anchor: &impl IsA<gtk::Widget>, at: Option<(f64, f64)>) {
    popover.set_parent(anchor);
    // The anchor can go away first, when the screen behind the menu reloads.
    anchor.connect_destroy(glib::clone!(#[weak] popover, move |_| {
        if popover.parent().is_some() {
            popover.unparent();
        }
    }));
    if let Some((x, y)) = at {
        popover.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
        popover.set_halign(gtk::Align::Start);
    }
    popover.connect_closed(|popover| {
        // Not right now: the click that closed it is still being handled.
        glib::idle_add_local_once(glib::clone!(#[weak] popover, move || {
            if popover.parent().is_some() {
                popover.unparent();
            }
        }));
    });
    popover.popup();
}
