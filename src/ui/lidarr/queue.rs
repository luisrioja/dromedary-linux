//! Lidarr's download queue, refreshed while it's on screen, and its history.

use super::{joined, quality_badge};
use crate::api::lidarr::{HistoryItem, QueueItem};
use crate::app::app;
use crate::core::i18n::{tr, trf};
use crate::core::{background, format};
use crate::ui::artwork::{self, Artwork, Shape};
use crate::ui::loadable::spinner;
use crate::ui::{attempt, cards, column, icon, icon_button, menu, paragraph, row, section_title, text, With};
use adw::prelude::*;
use gtk::glib;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

const REFRESH: Duration = Duration::from_secs(5);

struct Pane {
    root: gtk::Widget,
    queue: gtk::Box,
    history: gtk::Box,
    /// Rows by download id, updated in place so that the list doesn't blink every five seconds.
    rows: RefCell<HashMap<i64, QueueRow>>,
    shown: RefCell<(Option<Vec<QueueItem>>, Vec<HistoryItem>)>,
}

pub fn pane() -> gtk::Widget {
    let queue = column(6).with(&spinner());
    let history = column(6);
    let content = column(24)
        .with(&column(10).with(&section_title(tr("En cola"))).with(&queue))
        .with(&history);
    content.add_css_class("page");
    content.add_css_class("page-margin");
    let scroller = artwork::scroller(&content, false);
    scroller.set_vexpand(true);
    let pane = Rc::new(Pane { root: scroller.clone().upcast(), queue, history, rows: RefCell::default(), shown: RefCell::default() });

    // Poll only while visible.
    let timer: Rc<RefCell<Option<glib::JoinHandle<()>>>> = Rc::default();
    scroller.connect_map(glib::clone!(#[strong] timer, #[strong] pane, move |_| {
        let weak = Rc::downgrade(&pane);
        let handle = glib::spawn_future_local(async move {
            while let Some(pane) = weak.upgrade() {
                pane.refresh().await;
                drop(pane);
                glib::timeout_future(REFRESH).await;
            }
        });
        if let Some(previous) = timer.replace(Some(handle)) {
            previous.abort();
        }
    }));
    scroller.connect_unmap(move |_| {
        if let Some(handle) = timer.take() {
            handle.abort();
        }
    });
    pane.root.clone()
}

impl Pane {
    async fn refresh(self: &Rc<Self>) {
        let Ok(client) = app().lidarr() else { return };
        let (queue, history) = background(async move { tokio::join!(client.queue(100), client.history(30)) }).await;
        match queue {
            Ok(queue) => self.show_queue(queue),
            Err(error) => {
                clear(&self.queue);
                self.rows.borrow_mut().clear();
                self.shown.borrow_mut().0 = None;
                let label = paragraph(&error.to_string(), &["error"], -1);
                self.queue.append(&row(8).with(&icon("dromedary-warning-symbolic", &["error"])).with(&label));
            }
        }
        if let Ok(history) = history
            && self.shown.borrow().1 != history
        {
            clear(&self.history);
            if !history.is_empty() {
                self.history.append(&section_title(tr("Historial")));
                history.iter().for_each(|item| self.history.append(&history_row(item)));
            }
            self.shown.borrow_mut().1 = history;
        }
    }

    fn show_queue(self: &Rc<Self>, queue: Vec<QueueItem>) {
        let previous = self.shown.borrow_mut().0.replace(queue.clone());
        if previous.as_ref() == Some(&queue) {
            return;
        }
        let ids = |queue: &[QueueItem]| queue.iter().map(|item| item.id).collect::<Vec<_>>();
        if previous.as_deref().map(ids) != Some(ids(&queue)) {
            clear(&self.queue);
            self.rows.borrow_mut().clear();
            if queue.is_empty() {
                self.queue.append(&text(tr("No hay descargas en curso"), &["dim-label"]));
            }
            for item in &queue {
                let row = QueueRow::new();
                let remove = icon_button("dromedary-trash-symbolic", tr("Quitar de la cola"));
                remove.connect_clicked(glib::clone!(#[weak(rename_to = pane)] self, #[strong] item, move |_| pane.confirm_removal(&item)));
                row.widget.append(&remove);
                menu::attach(&row.widget, glib::clone!(#[weak(rename_to = pane)] self, #[strong] item, #[upgrade_or_default] move |_| {
                    let item = item.clone();
                    vec![menu::destructive(tr("Quitar de la cola"), "dromedary-trash-symbolic", move || pane.confirm_removal(&item))]
                }));
                self.queue.append(&row.widget);
                self.rows.borrow_mut().insert(item.id, row);
            }
        }
        let rows = self.rows.borrow();
        for item in &queue {
            if let Some(row) = rows.get(&item.id) {
                row.show(item);
            }
        }
    }

    fn confirm_removal(self: &Rc<Self>, item: &QueueItem) {
        let dialog = adw::AlertDialog::new(Some(tr("Quitar descarga")), item.title.as_deref());
        dialog.add_responses(&[("cancel", tr("Cancelar")), ("remove", tr("Quitar y borrar del cliente")), ("block", tr("Quitar y añadir a lista negra"))]);
        dialog.set_response_appearance("remove", adw::ResponseAppearance::Destructive);
        dialog.set_response_appearance("block", adw::ResponseAppearance::Destructive);
        dialog.set_close_response("cancel");
        let (id, pane) = (item.id, Rc::downgrade(self));
        dialog.connect_response(None, move |_, response| {
            let blocklist = match response {
                "remove" => false,
                "block" => true,
                _ => return,
            };
            let pane = pane.clone();
            attempt(async move {
                let client = app().lidarr()?;
                background(async move { client.remove_from_queue(id, blocklist).await }).await?;
                if let Some(pane) = pane.upgrade() {
                    pane.refresh().await;
                }
                Ok(())
            });
        });
        dialog.present(Some(&self.root));
    }
}

fn clear(container: &gtk::Box) {
    while let Some(child) = container.first_child() {
        container.remove(&child);
    }
}

// MARK: Rows

pub struct QueueRow {
    pub widget: gtk::Box,
    artwork: Artwork,
    title: gtk::Label,
    subtitle: gtk::Label,
    bar: gtk::ProgressBar,
    status: gtk::Label,
    quality: adw::Bin,
    problem: gtk::Label,
}

impl QueueRow {
    pub fn new() -> Self {
        let artwork = Artwork::new(Shape::Fixed(52), 6.0, cards::NOTE);
        artwork.set_valign(gtk::Align::Start);
        let (title, subtitle) = (text("", &[]), text("", &["dim-label", "small"]));
        let bar = gtk::ProgressBar::builder().css_classes(["mini"]).build();
        let status = text("", &["small", "numeric"]);
        status.set_hexpand(true);
        let quality = adw::Bin::new();
        let problem = paragraph("", &["warning", "tiny"], 3);
        let texts = column(4)
            .with(&title)
            .with(&subtitle)
            .with(&bar)
            .with(&row(8).with(&status).with(&quality))
            .with(&problem);
        texts.set_hexpand(true);
        let widget = row(12).with(&artwork).with(&texts);
        widget.add_css_class("queue-row");
        QueueRow { widget, artwork, title, subtitle, bar, status, quality, problem }
    }

    pub fn show(&self, item: &QueueItem) {
        let album = item.album.as_ref();
        self.artwork.set_url(album.and_then(cards::lidarr_cover));
        self.title.set_label(album.map(|album| &*album.title).or(item.title.as_deref()).unwrap_or(tr("Descarga")));
        self.subtitle.set_label(item.artist.as_ref().map(|artist| &*artist.artist_name).or(item.download_client.as_deref()).unwrap_or_default());
        self.bar.set_fraction(item.progress());
        self.status.set_label(&status(item));
        let quality = item.quality.as_ref().map(|quality| quality.name()).filter(|name| !name.is_empty());
        self.quality.set_child(quality.map(quality_badge).as_ref());
        let problem = item.problem();
        self.problem.set_visible(problem.is_some());
        self.problem.set_label(problem.as_deref().unwrap_or_default());
        for widget in [self.bar.upcast_ref::<gtk::Widget>(), self.status.upcast_ref()] {
            if item.has_problem() { widget.add_css_class("warning") } else { widget.remove_css_class("warning") }
        }
        if item.has_problem() { self.status.remove_css_class("dim-label") } else { self.status.add_css_class("dim-label") }
    }
}

fn status(item: &QueueItem) -> String {
    let raw = item.status.as_deref().unwrap_or_default();
    let state = match item.tracked_download_state.as_deref().unwrap_or(raw) {
        "downloading" => tr("Descargando"),
        "importPending" => tr("Pendiente de importar"),
        "importing" => tr("Importando"),
        "imported" => tr("Importado"),
        "failedPending" | "failed" => tr("Fallido"),
        "queued" => tr("En cola"),
        "paused" => tr("En pausa"),
        "completed" => tr("Completado"),
        "delay" => tr("Retrasado"),
        _ => raw,
    };
    let left = item.timeleft.as_ref().filter(|_| item.progress() < 1.0).map(|left| trf("quedan %@", &[left]));
    joined([Some(state.to_owned()), Some(format!("{}%", (item.progress() * 100.0) as i64)), left])
}

fn history_row(item: &HistoryItem) -> gtk::Box {
    let event = item.event_type.as_deref().unwrap_or_default();
    let label = match event {
        "grabbed" => tr("Capturado"),
        "downloadImported" | "trackFileImported" => tr("Importado"),
        "downloadFailed" => tr("Falló la descarga"),
        "albumImportIncomplete" => tr("Importación incompleta"),
        "trackFileDeleted" => tr("Eliminado"),
        "trackFileRenamed" => tr("Renombrado"),
        "downloadIgnored" => tr("Ignorado"),
        _ => event,
    };
    let (symbol, class) = match event {
        "grabbed" => ("dromedary-download-symbolic", "accent"),
        "downloadImported" | "trackFileImported" => ("dromedary-check-circle-symbolic", "success"),
        "downloadFailed" | "albumImportIncomplete" => ("dromedary-warning-symbolic", "warning"),
        _ => ("dromedary-clock-symbolic", "dim-label"),
    };
    let title = item.album.as_ref().map(|album| &*album.title).or(item.source_title.as_deref()).unwrap_or_default();
    let details = joined([
        Some(label.to_owned()),
        item.artist.as_ref().map(|artist| artist.artist_name.clone()),
        item.quality.as_ref().map(|quality| quality.name().to_owned()),
    ]);
    let texts = column(2).with(&text(title, &[])).with(&text(&details, &["dim-label", "small"]));
    texts.set_hexpand(true);
    let row = row(12).with(&icon(symbol, &[class])).with(&texts);
    row.add_css_class("queue-row");
    if let Some(date) = item.date.0 {
        let now = glib::DateTime::now_utc().map_or(date, |now| now.to_unix());
        row.append(&text(&format::relative(date, now), &["dim-label", "tiny"]));
    }
    row
}
