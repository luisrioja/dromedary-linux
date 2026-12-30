//! Ajustes: servers, appearance, playback and general options.

use super::{column, grid, icon, icon_button, paragraph, row, text, window, With};
use crate::app::{App, app, appearance, omarchy, spawn};
use crate::core::config::{Server, Service, Theme};
use crate::core::i18n::{self, Language, tr};
use crate::core::{format, secrets};
use adw::prelude::*;
use gtk::gdk::RGBA;
use gtk::{gio, glib};
use std::cell::Cell;
use std::rc::Rc;

pub fn present() {
    let Some(parent) = window::current() else { return };
    let dialog = adw::PreferencesDialog::builder().title(tr("Ajustes")).content_width(560).content_height(720).build();
    let page = adw::PreferencesPage::new();
    page.add(&servers(&dialog));
    page.add(&appearance_group());
    page.add(&playback());
    page.add(&general());
    dialog.add(&page);
    dialog.present(Some(&parent));
}

// MARK: Servers

fn servers(dialog: &adw::PreferencesDialog) -> adw::PreferencesGroup {
    let description = tr("Navidrome es obligatorio. Lidarr activa Novedades y Audiobookshelf, los podcasts y sus avisos de episodios nuevos.");
    let group = adw::PreferencesGroup::builder().title(tr("Servidores")).description(description).build();
    for service in Service::ALL {
        let row = adw::ActionRow::builder().title(service.name()).activatable(true).use_markup(false).build();
        row.add_suffix(&icon("dromedary-go-symbolic", &["chevron"]));
        let show = move |row: &adw::ActionRow| {
            let demo = app().demo && service == Service::Navidrome;
            let config = app().config.borrow();
            let server = config.servers.get(&service);
            row.set_subtitle(if demo { crate::app::DEMO_SERVER } else { server.map_or(tr("Sin configurar"), |server| &server.url) });
        };
        show(&row);
        super::watch(&app().bus, "servers", &row, show);
        row.connect_activated(glib::clone!(#[weak] dialog, move |_| {
            let form = server_form(service, glib::clone!(#[weak] dialog, move || {
                dialog.pop_subpage();
            }));
            dialog.push_subpage(&form);
        }));
        group.add(&row);
    }
    group
}

/// Edits one service's address, user and secret, and checks the connection before saving.
pub fn server_form(service: Service, on_done: impl Fn() + 'static) -> adw::NavigationPage {
    let on_done = Rc::new(on_done);
    let url = adw::EntryRow::builder().title("URL").input_purpose(gtk::InputPurpose::Url).build();
    let username = adw::EntryRow::builder().title(tr("Usuario")).build();
    let secret = adw::PasswordEntryRow::builder().title(if service.uses_username() { tr("Contraseña") } else { tr("API Key") }).build();
    let group = adw::PreferencesGroup::builder().title(service.name()).description(tr("https://servidor:puerto")).build();
    group.add(&url);
    if service.uses_username() {
        group.add(&username);
    }
    group.add(&secret);

    let status = row(8);
    let save = gtk::Button::builder().label(tr("Guardar y probar conexión")).css_classes(["pill", "suggested-action"]).halign(gtk::Align::Center).sensitive(false).build();
    let remove = gtk::Button::builder().label(tr("Eliminar")).css_classes(["pill", "destructive-action"]).halign(gtk::Align::Center).build();
    let saved = app().config.borrow().servers.get(&service).cloned();
    remove.set_visible(saved.is_some());
    let content = column(18).with(&group).with(&status).with(&save).with(&remove);
    if secrets::using_file() {
        let note = tr("No hay llavero del sistema: la contraseña se guarda en un archivo que solo tú puedes leer.");
        content.append(&paragraph(note, &["dim-label", "small"], -1));
    }
    content.add_css_class("dialog-content");
    status.set_halign(gtk::Align::Center);

    if let Some(server) = saved {
        url.set_text(&server.url);
        username.set_text(&server.username);
        spawn(glib::clone!(#[weak] secret, async move {
            if let Some(value) = secrets::get(service).await {
                secret.set_text(&value);
            }
        }));
    }
    let validate = glib::clone!(#[weak] url, #[weak] secret, #[weak] save, move || save.set_sensitive(!url.text().trim().is_empty() && !secret.text().is_empty()));
    url.connect_changed(glib::clone!(#[strong] validate, move |_| validate()));
    secret.connect_changed(move |_| validate());

    let show = glib::clone!(#[weak] status, move |symbol: Option<(&str, &str)>, message: &str| {
        while let Some(child) = status.first_child() {
            status.remove(&child);
        }
        match symbol {
            Some((name, class)) => status.append(&row(8).with(&icon(name, &[class])).with(&paragraph(message, &[class], -1))),
            None => {
                status.append(&gtk::Spinner::builder().spinning(true).build());
                status.append(&text(message, &["dim-label"]));
            }
        }
    });
    save.connect_clicked(glib::clone!(#[weak] url, #[weak] username, #[weak] secret, #[weak] remove, #[strong] on_done, move |save| {
        let server = Server { url: url.text().trim().into(), username: username.text().trim().into() };
        let candidates = pasted(&secret.text());
        save.set_sensitive(false);
        show(None, tr("Conectando…"));
        spawn(glib::clone!(#[weak] save, #[weak] remove, #[strong] show, #[strong] on_done, async move {
            let mut saved = Err(String::new());
            for password in candidates {
                saved = match App::test(service, server.clone(), password.clone()).await {
                    Ok(()) => secrets::set(service, Some(&password)).await,
                    Err(error) => Err(error.to_string()),
                };
                if saved.is_ok() {
                    break;
                }
            }
            save.set_sensitive(true);
            match saved {
                Ok(()) => {
                    show(Some(("dromedary-check-circle-symbolic", "success")), tr("Conectado"));
                    app().update_config(|config| drop(config.servers.insert(service, server)));
                    app().reload_clients().await;
                    remove.set_visible(true);
                    glib::timeout_future(std::time::Duration::from_millis(600)).await;
                    on_done();
                }
                Err(error) => show(Some(("dromedary-warning-symbolic", "error")), &error),
            }
        }));
    }));
    secret.connect_entry_activated(glib::clone!(#[weak] save, move |_| {
        if save.is_sensitive() {
            save.emit_clicked();
        }
    }));
    remove.connect_clicked(move |_| {
        app().update_config(|config| drop(config.servers.remove(&service)));
        let on_done = on_done.clone();
        spawn(async move {
            if let Err(error) = secrets::set(service, None).await {
                app().toast(&error);
            }
            app().reload_clients().await;
            on_done();
        });
    });

    let toolbar = adw::ToolbarView::builder().content(&gtk::ScrolledWindow::builder().child(&content).hscrollbar_policy(gtk::PolicyType::Never).build()).build();
    toolbar.add_top_bar(&adw::HeaderBar::new());
    adw::NavigationPage::builder().title(service.name()).child(&toolbar).build()
}

/// What a password may be: copying one often brings along a line break, which the dots hide, or a space,
/// which could be part of it.
fn pasted(text: &str) -> Vec<String> {
    let text: String = text.chars().filter(|character| !character.is_control()).collect();
    let trimmed = text.trim().to_owned();
    if trimmed == text { vec![text] } else { vec![text, trimmed] }
}

/// First launch: ask for the Navidrome server.
pub fn present_onboarding() {
    let Some(parent) = window::current() else { return };
    let dialog = adw::Dialog::builder().title("Navidrome").content_width(460).content_height(520).build();
    let form = server_form(Service::Navidrome, glib::clone!(#[weak] dialog, move || {
        dialog.close();
    }));
    let view = adw::NavigationView::new();
    view.push(&form);
    dialog.set_child(Some(&view));
    dialog.present(Some(&parent));
}

// MARK: Appearance

fn combo(title: &str, options: &[&str], selected: usize, changed: impl Fn(usize) + 'static) -> adw::ComboRow {
    let row = adw::ComboRow::builder().title(title).model(&gtk::StringList::new(options)).selected(selected as u32).build();
    row.connect_selected_notify(move |row| changed(row.selected() as usize));
    row
}

fn appearance_group() -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder().title(tr("Apariencia")).description(tr("El color de acento se usa en botones, enlaces y la canción que suena.")).build();
    let mut themes = vec![(Theme::System, tr("Sistema")), (Theme::Light, tr("Claro")), (Theme::Dark, tr("Oscuro"))];
    if omarchy::is_installed() {
        themes.insert(0, (Theme::Omarchy, tr("Tema de Omarchy")));
    }
    let labels: Vec<&str> = themes.iter().map(|(_, label)| *label).collect();
    let current = app().config.borrow().theme;
    // Without Omarchy its theme means the system's.
    let selected = themes.iter().position(|(theme, _)| *theme == current).unwrap_or(0);

    let accents = accent_row();
    let follows_omarchy = |theme: Theme| theme == Theme::Omarchy && omarchy::palette().is_some();
    accents.set_visible(!follows_omarchy(current));
    group.add(&combo(tr("Tema"), &labels, selected, glib::clone!(#[weak] accents, move |index| {
        let Some((theme, _)) = themes.get(index).copied() else { return };
        app().update_config(|config| config.theme = theme);
        appearance::apply();
        // Omarchy's theme brings its own accent.
        accents.set_visible(!follows_omarchy(theme));
    })));
    group.add(&accents);
    group
}

fn accent_row() -> adw::PreferencesRow {
    let swatches = grid::adaptive(36, 36, 12, 12);
    let custom = gtk::ColorDialogButton::new(Some(gtk::ColorDialog::builder().with_alpha(false).build()));
    let mut buttons: Vec<(gtk::Button, &str)> = Vec::new();
    for (name, color) in appearance::presets() {
        let swatch = gtk::Button::builder().css_classes(["swatch"]).tooltip_text(name).build();
        let provider = format!("swatch-{}", &color[1..]);
        swatch.add_css_class(&provider);
        swatches.append(&swatch);
        buttons.push((swatch, color));
    }
    let buttons = Rc::new(buttons);
    let updating = Rc::new(Cell::new(false));
    let show = glib::clone!(#[weak] custom, #[strong] buttons, #[strong] updating, move || {
        let accent = app().config.borrow().accent.clone();
        for (button, color) in buttons.iter() {
            let selected = accent.eq_ignore_ascii_case(color);
            button.set_child(selected.then(|| icon("dromedary-check-symbolic", &[])).as_ref());
            button.update_state(&[gtk::accessible::State::Selected(Some(selected))]);
        }
        updating.set(true);
        if let Ok(color) = RGBA::parse(accent) {
            custom.set_rgba(&color);
        }
        updating.set(false);
    });
    show();
    let choose = move |accent: String| {
        app().update_config(|config| config.accent = accent);
        appearance::apply();
        show();
    };
    for (button, color) in buttons.iter() {
        let (choose, color) = (choose.clone(), (*color).to_owned());
        button.connect_clicked(move |_| choose(color.clone()));
    }
    custom.connect_rgba_notify(move |button| {
        if !updating.get() {
            let color = button.rgba();
            let byte = |value: f32| (value * 255.0).round() as u8;
            choose(format!("#{:02x}{:02x}{:02x}", byte(color.red()), byte(color.green()), byte(color.blue())));
        }
    });
    let other = text(tr("Otro color…"), &[]);
    other.set_hexpand(true);
    let content = column(12)
        .with(&text(tr("Color de acento"), &[]))
        .with(&swatches)
        .with(&row(12).with(&other).with(&custom));
    content.add_css_class("row-content");
    adw::PreferencesRow::builder().activatable(false).child(&content).build()
}

// MARK: Playback and general

fn playback() -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder().title(tr("Reproducción")).build();
    let rates = [0, 320, 256, 192, 128];
    let labels = [tr("Original (sin pérdida)"), "320 kbps", "256 kbps", "192 kbps", "128 kbps"];
    let selected = rates.iter().position(|rate| *rate == app().config.borrow().max_bit_rate).unwrap_or(0);
    group.add(&combo(tr("Calidad en streaming"), &labels, selected, move |index| {
        app().update_config(|config| config.max_bit_rate = rates[index % rates.len()]);
    }));
    let downloads = adw::ActionRow::builder().title(tr("Descargas")).build();
    downloads.add_suffix(&text(&format::byte_count(app().downloads.total_bytes()), &["dim-label"]));
    group.add(&downloads);
    let keep = adw::SwitchRow::builder()
        .title(tr("Seguir sonando al cerrar la ventana"))
        .active(app().config.borrow().keep_playing_on_close)
        .build();
    keep.connect_active_notify(|row| app().update_config(|config| config.keep_playing_on_close = row.is_active()));
    group.add(&keep);
    devices(&group);
    group
}

fn devices(group: &adw::PreferencesGroup) {
    let supported = app().devices.is_supported();
    let note = if supported {
        tr("Lo que suena aquí se ve en tus otros dispositivos y puedes seguir en ellos. Quien tenga cuenta en tu Navidrome verá también el nombre.")
    } else {
        tr("Con tu versión de Navidrome solo se ven los que están en la misma red.")
    };
    let share = adw::SwitchRow::builder()
        .title(tr("Compartir con mis otros dispositivos"))
        .subtitle(note)
        .active(app().config.borrow().share_with_devices)
        .build();
    let name = adw::EntryRow::builder().title(tr("Nombre de este dispositivo")).show_apply_button(true).build();
    let chosen = app().config.borrow().device_name.clone();
    name.set_text(&if chosen.is_empty() { crate::app::devices::default_name() } else { chosen });
    share.bind_property("active", &name, "visible").sync_create().build();
    share.connect_active_notify(|row| {
        app().devices.retire();
        app().update_config(|config| config.share_with_devices = row.is_active());
        app().devices.settings_changed();
    });
    name.connect_apply(|row| {
        app().devices.retire();
        app().update_config(|config| config.device_name = row.text().trim().into());
        app().devices.settings_changed();
    });
    group.add(&share);
    group.add(&name);
    // Those that can control this one, and be controlled.
    for paired in app().links.paired() {
        let line = adw::ActionRow::builder().title(glib::markup_escape_text(&paired.name)).subtitle(tr("Puede ver y controlar lo que suena aquí")).build();
        let forget = icon_button("dromedary-trash-symbolic", tr("Olvidar"));
        forget.set_valign(gtk::Align::Center);
        forget.connect_clicked(glib::clone!(#[weak] line, move |_| {
            app().links.forget(&paired.key);
            line.set_visible(false);
        }));
        line.add_suffix(&forget);
        share.bind_property("active", &line, "visible").sync_create().build();
        group.add(&line);
    }
}

fn general() -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::new();
    let labels: Vec<&str> = std::iter::once(tr("Sistema")).chain(Language::ALL.map(Language::name)).collect();
    let chosen = Language::from_code(&app().config.borrow().language);
    let selected = Language::ALL.iter().position(|language| Some(*language) == chosen).map_or(0, |index| index + 1);
    group.add(&combo(tr("Idioma"), &labels, selected, |index| {
        let language = index.checked_sub(1).and_then(|index| Language::ALL.get(index)).copied();
        app().update_config(|config| config.language = language.map(Language::code).unwrap_or_default().into());
        i18n::set_language(language);
        // Open screens keep their texts, so build them again.
        app().bus.emit_by_name::<()>("servers", &[]);
        window::retranslate();
    }));
    let version = adw::ActionRow::builder().title(tr("Versión")).build();
    version.add_suffix(&text(env!("CARGO_PKG_VERSION"), &["dim-label"]));
    group.add(&version);
    let source = adw::ActionRow::builder().title("GitHub").activatable(true).build();
    source.add_suffix(&icon("dromedary-go-symbolic", &["chevron"]));
    source.connect_activated(|_| {
        gtk::UriLauncher::new(env!("CARGO_PKG_REPOSITORY")).launch(window::current().as_ref(), gio::Cancellable::NONE, |_| {});
    });
    group.add(&source);
    group
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pasted_password_loses_what_came_along_with_it() {
        assert_eq!(pasted("s3cret"), ["s3cret"]);
        assert_eq!(pasted("s3cret\n"), ["s3cret"]);
        assert_eq!(pasted("s3cret\r\n"), ["s3cret"]);
        // The space may be part of it, so try with it first.
        assert_eq!(pasted(" two words "), [" two words ", "two words"]);
    }
}
