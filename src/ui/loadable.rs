//! Content that comes from a server: a spinner, an error with a retry button, or the content.

use super::{status_page, watch};
use crate::app::app;
use crate::core::http::Result;
use crate::core::i18n::tr;
use adw::prelude::*;
use gtk::glib;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

pub fn spinner() -> gtk::Widget {
    let spinner = gtk::Spinner::builder().spinning(true).width_request(32).height_request(32).build();
    spinner.set_halign(gtk::Align::Center);
    spinner.set_valign(gtk::Align::Center);
    spinner.set_vexpand(true);
    spinner.set_hexpand(true);
    spinner.upcast()
}

/// Loads at once, and again with F5 while it's on screen. Leaving the page cancels the request.
pub fn loadable<T, F>(load: impl Fn() -> F + 'static, build: impl Fn(T) -> gtk::Widget + 'static) -> adw::Bin
where
    T: 'static,
    F: Future<Output = Result<T>> + 'static,
{
    let bin = adw::Bin::builder().vexpand(true).hexpand(true).build();
    let task: Rc<RefCell<Option<glib::JoinHandle<()>>>> = Rc::default();
    let start: Rc<dyn Fn(&adw::Bin)> = Rc::new_cyclic(|weak: &std::rc::Weak<_>| {
        let (weak, task, build) = (weak.clone() as std::rc::Weak<dyn Fn(&adw::Bin)>, task.clone(), Rc::new(build));
        move |bin: &adw::Bin| {
            let (future, build, bin, retry) = (load(), build.clone(), bin.downgrade(), weak.clone());
            // Quick answers shouldn't flash a spinner.
            let slow = glib::timeout_add_local_once(Duration::from_millis(150), glib::clone!(
                #[strong] bin,
                move || {
                    if let Some(bin) = bin.upgrade().filter(|bin| bin.child().is_none()) {
                        bin.set_child(Some(&spinner()));
                    }
                }
            ));
            let handle = glib::spawn_future_local(async move {
                let result = future.await;
                if let Some(source) = glib::MainContext::default().find_source_by_id(&slow) {
                    source.destroy();
                }
                let Some(bin) = bin.upgrade() else { return };
                match result {
                    Ok(value) => bin.set_child(Some(&build(value))),
                    Err(error) => bin.set_child(Some(&failure(&error.to_string(), glib::clone!(
                        #[weak] bin,
                        move || {
                            bin.set_child(gtk::Widget::NONE);
                            if let Some(retry) = retry.upgrade() {
                                retry(&bin);
                            }
                        }
                    )))),
                }
            });
            if let Some(previous) = task.replace(Some(handle)) {
                previous.abort();
            }
        }
    });
    start(&bin);
    watch(&app().bus, "reload", &bin, move |bin| {
        if bin.is_mapped() {
            start(bin);
        }
    });
    bin.connect_destroy(move |_| {
        if let Some(task) = task.take() {
            task.abort();
        }
    });
    bin
}

pub fn failure(message: &str, retry: impl Fn() + 'static) -> gtk::Widget {
    let page = status_page("dromedary-offline-symbolic", tr("No se pudo cargar"), message);
    let button = gtk::Button::builder().label(tr("Reintentar")).halign(gtk::Align::Center).css_classes(["pill", "suggested-action"]).build();
    button.connect_clicked(move |_| retry());
    page.append(&button);
    page.upcast()
}
