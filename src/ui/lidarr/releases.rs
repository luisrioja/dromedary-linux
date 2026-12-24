//! Lidarr's interactive search: every release the indexers found, with quality, size, peers and rejections.

use super::{joined, quality_badge};
use crate::api::lidarr::{IndexerRelease, ProtocolFilter, ReleaseFilter, ReleaseSort};
use crate::app::{app, spawn};
use crate::core::i18n::{tr, trf};
use crate::core::{background, format};
use crate::ui::list::{List, scrolled};
use crate::ui::loadable::{failure, spinner};
use crate::ui::nav::Page;
use crate::ui::{column, icon, icon_button, menu, paragraph, row, status_page, text, With};
use adw::prelude::*;
use gtk::glib;
use std::cell::RefCell;
use std::collections::{BTreeSet, HashSet};
use std::rc::Rc;

const SEEDERS: [i64; 5] = [0, 1, 5, 10, 25];

struct Search {
    album: i64,
    bin: adw::Bin,
    filter: RefCell<ReleaseFilter>,
    releases: RefCell<Vec<IndexerRelease>>,
    grabbed: RefCell<HashSet<String>>,
    task: RefCell<Option<glib::JoinHandle<()>>>,
}

pub fn interactive_search(album: i64, title: &str) -> Page {
    let bin = adw::Bin::builder().vexpand(true).build();
    let page = Page::new(title, &bin);
    let button = icon_button("dromedary-filter-symbolic", tr("Filtros"));
    page.header.pack_end(&button);
    let search = Rc::new(Search {
        album,
        bin: bin.clone(),
        filter: RefCell::default(),
        releases: RefCell::default(),
        grabbed: RefCell::default(),
        task: RefCell::default(),
    });
    button.connect_clicked(glib::clone!(#[weak] search, move |button| search.show_filters(button)));
    search.load();
    let owner = RefCell::new(Some(search));
    bin.connect_destroy(move |_| {
        if let Some(task) = owner.take().and_then(|search| search.task.take()) {
            task.abort();
        }
    });
    page
}

impl Search {
    fn load(self: &Rc<Self>) {
        let caption = text(tr("Buscando en los indexadores…"), &["dim-label"]);
        let spinner = spinner();
        spinner.set_vexpand(false);
        let waiting = column(12).with(&spinner).with(&crate::ui::centered(caption));
        waiting.set_valign(gtk::Align::Center);
        self.bin.set_child(Some(&waiting));
        let (album, this) = (self.album, Rc::downgrade(self));
        self.task.replace(Some(glib::spawn_future_local(async move {
            let result = async {
                let client = app().lidarr()?;
                background(async move { client.releases(album).await }).await
            };
            let result = result.await;
            let Some(this) = this.upgrade() else { return };
            match result {
                Ok(releases) => {
                    this.releases.replace(releases);
                    this.show();
                }
                Err(error) => {
                    let retry = glib::clone!(#[weak] this, move || this.load());
                    this.bin.set_child(Some(&failure(&error.to_string(), retry)));
                }
            }
        })));
    }

    fn show(self: &Rc<Self>) {
        let releases = self.releases.borrow();
        let visible: Vec<IndexerRelease> = self.filter.borrow().apply(&releases).into_iter().cloned().collect();
        let count = text(&trf("%lld de %lld resultados", &[&visible.len(), &releases.len()]), &["dim-label", "small", "list-caption"]);
        if visible.is_empty() {
            let empty = status_page("dromedary-filter-symbolic", tr("Sin resultados"), tr("Ajusta los filtros o muestra los rechazados."));
            return self.bin.set_child(Some(&column(0).with(&count).with(&empty)));
        }
        let list = List::new(
            || adw::Bin::builder().css_classes(["release-row"]).build(),
            glib::clone!(#[weak(rename_to = this)] self, move |bin: &adw::Bin, release: &IndexerRelease| {
                bin.set_child(Some(&release_row(release, this.grabbed.borrow().contains(&release.guid))));
            }),
            glib::clone!(#[weak(rename_to = this)] self, move |_, release: &IndexerRelease| this.confirm(release)),
        );
        list.set(visible);
        self.bin.set_child(Some(&column(0).with(&count).with(&scrolled(&list.view))));
    }

    fn confirm(self: &Rc<Self>, release: &IndexerRelease) {
        let mut body = release.title.clone();
        if !release.rejections.is_empty() {
            body.push_str(&format!("\n\n{} {}", tr("Rechazos:"), release.rejections.join(", ")));
        }
        let dialog = adw::AlertDialog::new(Some(tr("¿Descargar esta versión?")), Some(&body));
        let download = trf("Descargar %@ · %@", &[&release.quality_name(), &format::byte_count(release.size.unwrap_or(0))]);
        dialog.add_responses(&[("cancel", tr("Cancelar")), ("download", &download)]);
        dialog.set_response_appearance("download", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("download"));
        dialog.set_close_response("cancel");
        let release = release.clone();
        dialog.connect_response(Some("download"), glib::clone!(#[weak(rename_to = this)] self, move |_, _| this.grab(release.clone())));
        dialog.present(Some(&self.bin));
    }

    fn grab(self: &Rc<Self>, release: IndexerRelease) {
        let this = Rc::downgrade(self);
        spawn(async move {
            let guid = release.guid.clone();
            let result = async {
                let client = app().lidarr()?;
                background(async move { client.grab(&release).await }).await
            };
            match result.await {
                Ok(()) => {
                    app().toast(tr("Enviado al cliente de descargas"));
                    if let Some(this) = this.upgrade() {
                        this.grabbed.borrow_mut().insert(guid);
                        this.show();
                    }
                }
                Err(error) => app().toast(&error.to_string()),
            }
        });
    }

    fn change(self: &Rc<Self>, change: impl FnOnce(&mut ReleaseFilter)) {
        change(&mut self.filter.borrow_mut());
        if !self.releases.borrow().is_empty() {
            self.show();
        }
    }

    fn show_filters(self: &Rc<Self>, button: &gtk::Button) {
        let filter = self.filter.borrow().clone();
        let group = adw::PreferencesGroup::new();
        let sorts = [ReleaseSort::Score, ReleaseSort::Size, ReleaseSort::Seeders, ReleaseSort::Age, ReleaseSort::Quality];
        let sort = combo(tr("Ordenar por"), &[tr("Recomendado"), tr("Tamaño"), tr("Seeders"), tr("Antigüedad"), tr("Calidad")], sorts.iter().position(|sort| *sort == filter.sort));
        sort.connect_selected_notify(glib::clone!(#[weak(rename_to = this)] self, move |row| {
            this.change(|filter| filter.sort = sorts[row.selected() as usize % sorts.len()]);
        }));
        let protocols = [ProtocolFilter::All, ProtocolFilter::Torrent, ProtocolFilter::Usenet];
        let protocol = combo(tr("Protocolo"), &[tr("Todos"), "Torrent", "Usenet"], protocols.iter().position(|protocol| *protocol == filter.protocol));
        protocol.connect_selected_notify(glib::clone!(#[weak(rename_to = this)] self, move |row| {
            this.change(|filter| filter.protocol = protocols[row.selected() as usize % protocols.len()]);
        }));
        let labels: Vec<String> = SEEDERS.iter().map(|count| if *count == 0 { tr("Cualquiera").to_owned() } else { trf("≥ %lld", &[count]) }).collect();
        let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
        let seeders = combo(tr("Seeders mínimos"), &labels, SEEDERS.iter().position(|count| *count == filter.min_seeders));
        seeders.connect_selected_notify(glib::clone!(#[weak(rename_to = this)] self, move |row| {
            this.change(|filter| filter.min_seeders = SEEDERS[row.selected() as usize % SEEDERS.len()]);
        }));
        let rejected = adw::SwitchRow::builder().title(tr("Mostrar rechazados")).active(filter.show_rejected).build();
        rejected.connect_active_notify(glib::clone!(#[weak(rename_to = this)] self, move |row| {
            this.change(|filter| filter.show_rejected = row.is_active());
        }));
        group.add(&sort);
        group.add(&protocol);
        group.add(&seeders);
        group.add(&rejected);

        // No quality ticked means all of them.
        let qualities = adw::PreferencesGroup::builder().title(tr("Calidad")).build();
        let names: BTreeSet<String> = self.releases.borrow().iter().map(|release| release.quality_name().to_owned()).filter(|name| !name.is_empty()).collect();
        for name in names {
            let check = gtk::CheckButton::builder().active(filter.qualities.contains(&name)).valign(gtk::Align::Center).build();
            let row = adw::ActionRow::builder().title(glib::markup_escape_text(&name)).activatable_widget(&check).build();
            row.add_prefix(&check);
            check.connect_toggled(glib::clone!(#[weak(rename_to = this)] self, move |check| {
                this.change(|filter| {
                    filter.qualities.retain(|quality| *quality != name);
                    if check.is_active() {
                        filter.qualities.push(name.clone());
                    }
                });
            }));
            qualities.add(&row);
        }
        let content = column(18).with(&group).with(&qualities);
        content.add_css_class("filter-content");
        let scroller = gtk::ScrolledWindow::builder().child(&content).hscrollbar_policy(gtk::PolicyType::Never).propagate_natural_height(true).max_content_height(520).build();
        let popover = gtk::Popover::builder().child(&scroller).width_request(360).build();
        menu::present(&popover, button, None);
    }
}

fn combo(title: &str, options: &[&str], selected: Option<usize>) -> adw::ComboRow {
    adw::ComboRow::builder().title(title).model(&gtk::StringList::new(options)).selected(selected.unwrap_or(0) as u32).build()
}

fn release_row(release: &IndexerRelease, grabbed: bool) -> gtk::Box {
    let title = paragraph(&release.title, if release.rejected { &["dim-label"] } else { &[] }, 2);
    let quality = release.quality_name();
    let numbers = row(8)
        .with(&quality_badge(if quality.is_empty() { "?" } else { quality }))
        .with(&text(&format::byte_count(release.size.unwrap_or(0)), &["dim-label", "small"]));
    if release.is_torrent() {
        let seeders = release.seeders.unwrap_or(0);
        for (name, count, class) in [
            ("dromedary-up-symbolic", seeders, if seeders > 0 { "success" } else { "error" }),
            ("dromedary-down-symbolic", release.leechers.unwrap_or(0), "dim-label"),
        ] {
            numbers.append(&row(2).with(&icon(name, &[class, "tiny-icon"])).with(&text(&count.to_string(), &[class, "small"])));
        }
    } else {
        numbers.append(&text("Usenet", &["dim-label", "small"]));
    }
    if grabbed {
        let done = icon("dromedary-check-circle-symbolic", &["success"]);
        done.set_hexpand(true);
        done.set_halign(gtk::Align::End);
        numbers.append(&done);
    }
    // These two keys start with the separator.
    let age = release.age.map(|age| trf("· %lld días", &[&age]));
    let score = release.custom_format_score.filter(|score| *score != 0).map(|score| trf("· CF %lld", &[&score]));
    let origin = [release.indexer.clone(), age, score].into_iter().flatten().collect::<Vec<_>>().join(" ");
    let content = column(6).with(&title).with(&numbers).with(&text(&origin, &["dim-label", "tiny"]));
    if release.rejected && !release.rejections.is_empty() {
        let reasons = joined(release.rejections.iter().cloned().map(Some));
        content.append(&row(4).with(&icon("dromedary-warning-symbolic", &["warning", "tiny-icon"])).with(&paragraph(&reasons, &["warning", "tiny"], 2)));
    }
    content
}
