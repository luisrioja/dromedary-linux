//! Quality and placement options before sending an artist or album to Lidarr.

use super::quality_badge;
use crate::api::lidarr::{AddOptions, Album, Artist, MetadataProfile, Monitor, QualityProfile, RootFolder};
use crate::app::{app, spawn};
use crate::core::i18n::{tr, trf};
use crate::core::{background, format};
use crate::ui::list::MediaRow;
use crate::ui::{cards, column, grid, icon, paragraph, row, text, With};
use adw::prelude::*;
use gtk::glib;
use std::cell::RefCell;
use std::rc::Rc;

pub enum Target {
    Artist(Artist),
    Album(Album),
}

struct Options {
    quality: Vec<QualityProfile>,
    metadata: Vec<MetadataProfile>,
    roots: Vec<RootFolder>,
}

pub fn present(parent: &impl IsA<gtk::Widget>, target: Target, search_now: bool, on_added: impl Fn(Target) + 'static) {
    let is_artist = matches!(target, Target::Artist(_));
    let summary = match &target {
        Target::Artist(artist) => MediaRow::new(56, f32::MAX, cards::MICROPHONE).with(&artist.artist_name, tr("Artista"), cards::lidarr_poster(artist)),
        Target::Album(album) => {
            let title = format!("{} — {}", album.title, album.artist_name());
            MediaRow::new(56, 6.0, cards::NOTE).with(&title, tr("Álbum"), cards::lidarr_cover(album))
        }
    };
    let quality = adw::ComboRow::builder().title(tr("Perfil de calidad")).build();
    let badges = adw::PreferencesRow::builder().activatable(false).build();
    let metadata = adw::ComboRow::builder().title(tr("Perfil de metadatos")).build();
    let root = adw::ComboRow::builder().title(tr("Carpeta raíz")).build();
    let placement = adw::PreferencesGroup::builder().title(tr("Calidad y destino")).build();
    placement.add(&quality);
    placement.add(&badges);
    placement.add(&metadata);
    placement.add(&root);

    let behavior = adw::PreferencesGroup::new();
    let labels: Vec<&str> = Monitor::ALL.iter().map(|monitor| monitor.label()).collect();
    let monitor = adw::ComboRow::builder().title(tr("Monitorizar")).model(&gtk::StringList::new(&labels)).build();
    if is_artist {
        behavior.add(&monitor);
    }
    let title = if is_artist { tr("Buscar álbumes que faltan ahora") } else { tr("Buscar y descargar ahora") };
    let search = adw::SwitchRow::builder().title(title).active(search_now).build();
    behavior.add(&search);
    let error = paragraph("", &["error", "small"], -1);
    error.set_visible(false);

    let content = column(18).with(&summary).with(&placement).with(&behavior).with(&error);
    content.add_css_class("dialog-content");
    let cancel = gtk::Button::with_label(tr("Cancelar"));
    let confirm = gtk::Button::builder().label(tr("Añadir")).css_classes(["suggested-action"]).sensitive(false).build();
    let header = adw::HeaderBar::builder().show_start_title_buttons(false).show_end_title_buttons(false).build();
    header.pack_start(&cancel);
    header.pack_end(&confirm);
    let toolbar = adw::ToolbarView::builder().content(&gtk::ScrolledWindow::builder().child(&content).propagate_natural_height(true).build()).build();
    toolbar.add_top_bar(&header);
    let dialog = adw::Dialog::builder().title(tr("Añadir a Lidarr")).child(&toolbar).content_width(480).build();
    cancel.connect_clicked(glib::clone!(#[weak] dialog, move |_| {
        dialog.close();
    }));

    let options: Rc<RefCell<Option<Options>>> = Rc::default();
    quality.connect_selected_notify(glib::clone!(#[weak] badges, #[strong] options, move |quality| {
        let profile = options.borrow().as_ref().and_then(|options| options.quality.get(quality.selected() as usize).cloned());
        badges.set_visible(profile.is_some());
        if let Some(profile) = profile {
            badges.set_child(Some(&profile_summary(&profile)));
        }
    }));

    spawn(glib::clone!(#[weak] quality, #[weak] metadata, #[weak] root, #[weak] error, #[weak] confirm, #[strong] options, async move {
        let loaded = async {
            let client = app().lidarr()?;
            background(async move { tokio::try_join!(client.quality_profiles(), client.metadata_profiles(), client.root_folders()) }).await
        };
        let (profiles, metadata_profiles, roots) = match loaded.await {
            Ok(loaded) => loaded,
            Err(problem) => {
                error.set_label(&problem.to_string());
                return error.set_visible(true);
            }
        };
        let (last_quality, last_metadata, last_root) = {
            let state = app().state.borrow();
            (state.lidarr_quality, state.lidarr_metadata, state.lidarr_root.clone())
        };
        let folder = roots.iter().position(|folder| folder.path == last_root).unwrap_or(0);
        let defaults = roots.get(folder).map(|folder| (folder.default_quality_profile_id, folder.default_metadata_profile_id)).unwrap_or_default();
        // What was used last time, else the folder's default, else the first.
        let pick = |remembered: i64, fallback: Option<i64>, ids: Vec<i64>| {
            let find = |wanted: i64| ids.iter().position(|id| *id == wanted);
            find(remembered).or_else(|| fallback.and_then(find)).unwrap_or(0) as u32
        };
        let chosen_quality = pick(last_quality, defaults.0, profiles.iter().map(|profile| profile.id).collect());
        let chosen_metadata = pick(last_metadata, defaults.1, metadata_profiles.iter().map(|profile| profile.id).collect());
        let names = |names: Vec<String>| gtk::StringList::new(&names.iter().map(String::as_str).collect::<Vec<_>>());
        let quality_names = names(profiles.iter().map(|profile| profile.name.clone()).collect());
        let metadata_names = names(metadata_profiles.iter().map(|profile| profile.name.clone()).collect());
        let root_names = names(roots.iter().map(|folder| match folder.free_space {
            Some(space) => trf("%@ (%@ libres)", &[&folder.path, &format::byte_count(space)]),
            None => folder.path.clone(),
        }).collect());
        confirm.set_sensitive(!roots.is_empty());
        options.replace(Some(Options { quality: profiles, metadata: metadata_profiles, roots }));
        quality.set_model(Some(&quality_names));
        quality.set_selected(chosen_quality);
        quality.notify("selected");
        metadata.set_model(Some(&metadata_names));
        metadata.set_selected(chosen_metadata);
        root.set_model(Some(&root_names));
        root.set_selected(folder as u32);
    }));

    let on_added = Rc::new(on_added);
    confirm.connect_clicked(glib::clone!(#[weak] dialog, #[weak] quality, #[weak] metadata, #[weak] root, #[weak] monitor, #[weak] search, #[weak] error, move |confirm| {
        let options = options.borrow();
        let Some(options) = &*options else { return };
        let Some(folder) = options.roots.get(root.selected() as usize) else { return };
        let chosen = AddOptions {
            quality_profile: options.quality.get(quality.selected() as usize).map_or(0, |profile| profile.id),
            metadata_profile: options.metadata.get(metadata.selected() as usize).map_or(0, |profile| profile.id),
            root_folder: folder.path.clone(),
            monitor: Monitor::ALL.get(monitor.selected() as usize).copied().unwrap_or(Monitor::All),
            search_now: search.is_active(),
        };
        app().update_state(|state| {
            state.lidarr_quality = chosen.quality_profile;
            state.lidarr_metadata = chosen.metadata_profile;
            state.lidarr_root.clone_from(&chosen.root_folder);
        });
        let id = match &target {
            Target::Artist(artist) => artist.foreign_artist_id.clone(),
            Target::Album(album) => album.foreign_album_id.clone(),
        };
        confirm.set_sensitive(false);
        confirm.set_label(tr("Añadiendo…"));
        spawn(glib::clone!(#[weak] confirm, #[weak] dialog, #[weak] error, #[strong] on_added, async move {
            let result = async {
                let client = app().lidarr()?;
                background(async move {
                    if is_artist {
                        client.add_artist(&id, &chosen).await.map(Target::Artist)
                    } else {
                        client.add_album(&id, &chosen).await.map(Target::Album)
                    }
                })
                .await
            };
            match result.await {
                Ok(added) => {
                    dialog.close();
                    on_added(added);
                }
                Err(problem) => {
                    error.set_label(&problem.to_string());
                    error.set_visible(true);
                    confirm.set_sensitive(true);
                    confirm.set_label(tr("Añadir"));
                }
            }
        }));
    }));
    dialog.present(Some(parent));
}

fn profile_summary(profile: &QualityProfile) -> gtk::Box {
    let badges = adw::Clamp::builder().maximum_size(440).child(&wrap(profile.allowed_qualities().iter().map(|name| quality_badge(name)))).build();
    let summary = column(8).with(&badges);
    if profile.upgrade_allowed {
        summary.append(&row(6).with(&icon("dromedary-upgrade-symbolic", &["dim-label"])).with(&text(tr("Actualiza automáticamente a mejor calidad"), &["dim-label", "small"])));
    }
    summary.add_css_class("row-content");
    summary
}

fn wrap(badges: impl Iterator<Item = gtk::Label>) -> gtk::Box {
    grid::adaptive(88, 88, 6, 6).with_all(badges.map(crate::ui::centered))
}
