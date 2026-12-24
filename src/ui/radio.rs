//! Radio: Navidrome's internet radio stations and Audiobookshelf's podcasts.

use super::artwork::{Artwork, Shape};
use super::list::SongList;
use super::loadable::loadable;
use super::nav::{self, Page, Route};
use super::{cards, centered, column, detail, grid, icon, list, not_configured, paragraph, row, search, section_title, status_page, text, watch, wide_button, With};
use crate::api::audiobookshelf::{Episode, Podcast, Progress};
use crate::api::subsonic::Station;
use crate::app::{app, spawn};
use crate::core::config::Service;
use crate::core::i18n::{tr, trf};
use crate::core::{background, format};
use crate::player::item::Source;
use adw::prelude::*;
use gtk::glib;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// Builds the page and the function that switches between its two panes.
pub fn page() -> (Page, Rc<dyn Fn(usize)>) {
    let (stack, switcher, select) = panes([(tr("Emisoras"), stations as fn() -> gtk::Widget), (tr("Podcasts"), podcasts)]);
    let content = column(0).with(&switcher).with(&stack);
    (Page::new(tr("Radio"), &content).with_root_buttons(), select)
}

/// A segmented control over panes that are built the first time they're shown.
pub fn panes(panes: [(&str, fn() -> gtk::Widget); 2]) -> (gtk::Stack, gtk::Box, Rc<dyn Fn(usize)>) {
    let stack = gtk::Stack::builder().vexpand(true).transition_type(gtk::StackTransitionType::Crossfade).transition_duration(120).build();
    let switcher = row(0);
    switcher.add_css_class("segmented");
    switcher.set_halign(gtk::Align::Center);
    switcher.set_homogeneous(true);
    let mut buttons: Vec<gtk::ToggleButton> = Vec::new();
    for (index, (title, build)) in panes.into_iter().enumerate() {
        let holder = adw::Bin::new();
        stack.add_named(&holder, Some(&index.to_string()));
        let button = gtk::ToggleButton::builder().label(title).build();
        button.set_group(buttons.first());
        button.connect_toggled(glib::clone!(
            #[weak] stack, #[weak] holder,
            move |button| {
                if button.is_active() {
                    if holder.child().is_none() {
                        holder.set_child(Some(&build()));
                    }
                    stack.set_visible_child(&holder);
                }
            }
        ));
        switcher.append(&button);
        buttons.push(button);
    }
    buttons[0].set_active(true);
    let weak: Vec<_> = buttons.iter().map(ObjectExt::downgrade).collect();
    let select = Rc::new(move |index: usize| {
        if let Some(button) = weak.get(index).and_then(glib::WeakRef::upgrade) {
            button.set_active(true);
        }
    });
    (stack, switcher, select)
}

// MARK: Stations

fn stations() -> gtk::Widget {
    if !app().has(Service::Navidrome) {
        return not_configured("Navidrome");
    }
    loadable(
        || async {
            let client = app().subsonic()?;
            background(async move { client.stations().await }).await
        },
        |stations: Vec<Station>| {
            if stations.is_empty() {
                let description = tr("Añade emisoras de radio en la interfaz web de Navidrome.");
                return status_page("dromedary-radio-symbolic", tr("Sin emisoras"), description).upcast();
            }
            let tiles = stations.into_iter().enumerate().map(|(index, station)| station_tile(index, station));
            cards::page([cards::margins(&grid::adaptive(160, i32::MAX, 14, 14).with_all(tiles))])
        },
    )
    .upcast()
}

fn station_tile(index: usize, station: Station) -> gtk::Button {
    let host = station.stream_url.parse::<reqwest::Url>().ok().and_then(|url| url.host_str().map(str::to_owned)).unwrap_or_default();
    let symbol = icon("dromedary-radio-symbolic", &[]);
    symbol.set_pixel_size(24);
    symbol.set_halign(gtk::Align::Start);
    symbol.set_hexpand(true);
    let playing = icon("dromedary-waveform-symbolic", &[]);
    playing.set_pixel_size(20);
    let top = row(0).with(&symbol).with(&playing);
    top.set_vexpand(true);
    top.set_valign(gtk::Align::Start);
    let name = paragraph(&station.name, &["tile-name"], 2);
    let subtitle = text(&host, &["tile-subtitle"]);
    for label in [&name, &subtitle] {
        label.set_max_width_chars(1);
        label.set_hexpand(true);
    }
    let content = column(2).with(&top).with(&name).with(&subtitle);
    let tile = gtk::Button::builder().child(&content).css_classes(["tile", "station", &search::color_class(index)]).build();
    let id = station.id.clone();
    let refresh = move |_: &gtk::Button| {
        let player = &app().player;
        let current = player.current().is_some_and(|item| item.source == Source::Radio && item.id == id);
        playing.set_visible(current && player.is_playing());
    };
    refresh(&tile);
    watch(&app().player, "track", &tile, refresh.clone());
    watch(&app().player, "state", &tile, refresh);
    tile.connect_clicked(move |_| app().play_station(&station));
    tile
}

// MARK: Podcasts

type ProgressMap = HashMap<String, Progress>;

fn by_episode(progress: Vec<Progress>) -> ProgressMap {
    progress.into_iter().filter_map(|progress| progress.episode_id.clone().map(|id| (id, progress))).collect()
}

fn podcasts() -> gtk::Widget {
    if !app().has(Service::Audiobookshelf) {
        return not_configured("Audiobookshelf");
    }
    loadable(
        || async {
            let client = app().audiobookshelf()?;
            background(async move {
                let (podcasts, recent, progress) = tokio::join!(client.podcasts(), client.recent_episodes(30), client.progress());
                Ok((podcasts?, recent.unwrap_or_default(), by_episode(progress.unwrap_or_default())))
            })
            .await
        },
        |(podcasts, recent, progress): (Vec<Podcast>, Vec<Episode>, ProgressMap)| {
            let started = recent.iter().filter(|episode| progress.get(&episode.id).is_some_and(|progress| progress.resume_at() > 0.0));
            let cards = |episodes: Vec<&Episode>| episodes.into_iter().map(|episode| episode_card(episode, progress.get(&episode.id))).collect::<Vec<_>>();
            let shelves = [
                cards::shelf(tr("Continuar escuchando"), None, cards(started.collect())),
                cards::shelf(tr("Nuevos episodios"), None, cards(recent.iter().take(15).collect())),
            ];
            let all = grid::adaptive(150, i32::MAX, 14, 18).with_all(podcasts.iter().map(podcast_card));
            let all = cards::margins(&column(10).with(&section_title(tr("Tus podcasts"))).with(&all));
            cards::page(shelves.into_iter().flatten().map(Cast::upcast).chain([all]))
        },
    )
    .upcast()
}

fn podcast_cover(id: &str) -> Option<String> {
    app().audiobookshelf().ok()?.cover_url(id)
}

fn podcast_card(podcast: &Podcast) -> gtk::Button {
    let artwork = Artwork::new(Shape::Square, 8.0, cards::MICROPHONE).with_url(podcast_cover(&podcast.id));
    let bell = icon("dromedary-bell-filled-symbolic", &["osd", "badge"]);
    bell.set_halign(gtk::Align::End);
    bell.set_valign(gtk::Align::Start);
    let overlay = gtk::Overlay::builder().child(&artwork).build();
    overlay.add_overlay(&bell);
    let title = text(podcast.title(), &["caption-text"]);
    let author = text(podcast.media.metadata.author.as_deref().unwrap_or_default(), &["caption-text", "dim-label"]);
    title.set_max_width_chars(1);
    author.set_max_width_chars(1);
    title.set_hexpand(true);
    let button = gtk::Button::builder()
        .child(&column(4).with(&overlay).with(&title).with(&author))
        .css_classes(["card-button"])
        .valign(gtk::Align::Start)
        .build();
    let id = podcast.id.clone();
    let refresh = move |_: &gtk::Button| bell.set_visible(app().notifies(&id));
    refresh(&button);
    watch(&app().bus, "notifications", &button, refresh);
    let id = podcast.id.clone();
    nav::link(&button, move || Route::Podcast(id.clone()));
    button
}

fn episode_card(episode: &Episode, progress: Option<&Progress>) -> gtk::Button {
    let podcast = episode.library_item_id.clone().unwrap_or_default();
    let artwork = Artwork::new(Shape::Fixed(84), 8.0, cards::MICROPHONE).with_url(podcast_cover(&podcast));
    let title = episode.podcast_title().unwrap_or_default().to_owned();
    let texts = column(4)
        .with(&text(&published(episode), &["overline", "dim-label"]))
        .with(&paragraph(&episode.title, &["episode-title"], 2))
        .with(&text(&title, &["dim-label", "small"]))
        .with(&progress_label(episode, progress));
    texts.set_hexpand(true);
    texts.set_valign(gtk::Align::Center);
    // Every card is as wide, whatever its texts would like.
    let content = adw::Clamp::builder().maximum_size(280).tightening_threshold(280).child(&row(12).with(&artwork).with(&texts)).build();
    let button = gtk::Button::builder().child(&content).css_classes(["episode-card"]).width_request(300).build();
    button.set_hexpand(false);
    let resume = progress.map_or(0.0, Progress::resume_at);
    play_on_click(&button, episode, podcast, title, resume);
    button
}

fn play_on_click(button: &gtk::Button, episode: &Episode, podcast: String, title: String, resume: f64) {
    let episode = episode.clone();
    button.connect_clicked(move |_| {
        let (episode, podcast, title) = (episode.clone(), podcast.clone(), title.clone());
        spawn(async move { app().play_episode(episode, podcast, title, resume).await });
    });
}

fn published(episode: &Episode) -> String {
    episode.published_at.0.map(|date| format::short_date(date).to_uppercase()).unwrap_or_default()
}

fn progress_label(episode: &Episode, progress: Option<&Progress>) -> gtk::Box {
    let duration = episode.total_duration();
    let finished = progress.is_some_and(|progress| progress.is_finished);
    let position = progress.map_or(0.0, Progress::resume_at);
    let label = row(6);
    label.add_css_class("small");
    label.append(&icon(if finished { "dromedary-check-circle-symbolic" } else { "dromedary-play-circle-symbolic" }, &["accent"]));
    let caption = if finished {
        tr("Reproducido").to_owned()
    } else if position > 0.0 {
        let bar = gtk::ProgressBar::builder().fraction((position / duration.max(1.0)).min(1.0)).width_request(40).valign(gtk::Align::Center).css_classes(["mini"]).build();
        label.append(&bar);
        trf("quedan %@", &[&format::playback_time((duration - position).max(0.0))])
    } else {
        format::playback_time(duration)
    };
    label.append(&text(&caption, &["dim-label"]));
    label
}

// MARK: One podcast

pub fn podcast(id: String) -> Page {
    let anchor: Rc<RefCell<Option<glib::WeakRef<adw::HeaderBar>>>> = Rc::default();
    let content = loadable(
        {
            let id = id.clone();
            move || {
                let id = id.clone();
                async move {
                    let client = app().audiobookshelf()?;
                    background(async move {
                        let (podcast, progress) = tokio::join!(client.podcast(&id), client.progress());
                        Ok((podcast?, by_episode(progress.unwrap_or_default())))
                    })
                    .await
                }
            }
        },
        glib::clone!(#[strong] anchor, move |(podcast, progress): (Podcast, ProgressMap)| {
            if let Some(header) = anchor.borrow().as_ref().and_then(glib::WeakRef::upgrade) {
                nav::set_title(&header, podcast.title());
            }
            podcast_content(&podcast, &progress)
        }),
    );
    let page = Page::new("", &content);
    anchor.replace(Some(page.header.downgrade()));
    let bell = super::icon_button("dromedary-bell-symbolic", "");
    let show = {
        let id = id.clone();
        move |bell: &gtk::Button| {
            let on = app().notifies(&id);
            bell.set_icon_name(if on { "dromedary-bell-filled-symbolic" } else { "dromedary-bell-symbolic" });
            bell.set_tooltip_text(Some(if on { tr("Desactivar avisos de nuevos episodios") } else { tr("Avisarme de nuevos episodios") }));
            if on { bell.add_css_class("accent") } else { bell.remove_css_class("accent") }
        }
    };
    show(&bell);
    watch(&app().bus, "notifications", &bell, show);
    bell.connect_clicked(move |_| app().toggle_notifications(&id));
    page.header.pack_end(&bell);
    page
}

fn podcast_content(podcast: &Podcast, progress: &ProgressMap) -> gtk::Widget {
    // Episodes are plain widgets in the same recycled list the songs use.
    let list = SongList::new(false);
    let metadata = &podcast.media.metadata;
    let header = column(8)
        .with(&detail::big_cover(240, cards::MICROPHONE, podcast_cover(&podcast.id)))
        .with(&centered(paragraph(podcast.title(), &["title-text"], 3)))
        .with(&centered(text(metadata.author.as_deref().unwrap_or_default(), &["accent"])));
    header.add_css_class("detail-header");
    let play = |button: &gtk::Button, episode: &Episode| {
        let resume = progress.get(&episode.id).map_or(0.0, Progress::resume_at);
        play_on_click(button, episode, podcast.id.clone(), podcast.title().to_owned(), resume);
    };
    if let Some(latest) = podcast.media.episodes.first() {
        let button = wide_button("dromedary-play-symbolic", tr("Último episodio"), &["suggested-action"]);
        play(&button, latest);
        header.append(&button);
    }
    if let Some(description) = &metadata.description {
        header.append(&paragraph(&format::strip_html(description), &["dim-label", "small"], 4));
    }
    list.push(&header);
    let title = section_title(tr("Episodios"));
    title.add_css_class("list-title");
    list.push(&title);
    for episode in &podcast.media.episodes {
        let content = column(4)
            .with(&text(&published(episode), &["overline", "dim-label"]))
            .with(&paragraph(&episode.title, &["episode-title"], 2));
        if let Some(description) = episode.subtitle.as_ref().or(episode.description.as_ref()) {
            let description = format::strip_html(description);
            if !description.is_empty() {
                content.append(&paragraph(&description, &["dim-label", "small"], 2));
            }
        }
        content.append(&progress_label(episode, progress.get(&episode.id)));
        let button = gtk::Button::builder().child(&content).css_classes(["flat", "row-button", "episode-row"]).build();
        play(&button, episode);
        list.push(&button);
    }
    list::scrolled(&list.view).upcast()
}
