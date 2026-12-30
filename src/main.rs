//! Dromedary for Linux: a native client for Navidrome, Lidarr and Audiobookshelf.

mod api;
mod app;
mod core;
mod link;
mod player;
mod ui;

use adw::prelude::*;
use app::commands::{self, Command, Screen};
use app::{App, app, appearance, podcasts, session, spawn};
use gtk::{gio, glib};
use std::cell::{Cell, RefCell};
use std::process::ExitCode;
use std::rc::Rc;
use std::time::Duration;

pub const APP_ID: &str = "com.luisrioja.Dromedary";
/// How long the app stays around without a window or music, ready for the next command.
const IDLE_MINUTES: u32 = 15;
const PODCAST_CHECK: Duration = Duration::from_secs(300);

fn main() -> ExitCode {
    // Few allocator arenas: the background threads rarely compete, and each arena keeps memory of its own.
    unsafe { libc::mallopt(libc::M_ARENA_MAX, 2) };
    let mut arguments: Vec<String> = std::env::args().skip(1).collect();
    let demo = arguments.iter().position(|argument| argument == "--demo").map(|index| arguments.remove(index)).is_some();
    match arguments.first().map(String::as_str) {
        Some("-h" | "--help") => {
            println!("{}", commands::USAGE);
            return ExitCode::SUCCESS;
        }
        Some("-V" | "--version") => {
            println!("dromedary {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        _ => {}
    }
    if demo {
        core::config::use_demo_paths();
    }
    if arguments.first().is_some_and(|argument| argument == "check-podcasts") {
        return match glib::MainContext::default().block_on(podcasts::check_headless()) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("dromedary: {error}");
                ExitCode::FAILURE
            }
        };
    }
    // Reject typos before starting anything.
    let command = match Command::parse(&arguments) {
        Ok(command) => command,
        Err(error) => {
            eprintln!("dromedary: {error}\nTry 'dromedary --help'.");
            return ExitCode::from(2);
        }
    };

    glib::set_application_name("Dromedary");
    glib::set_prgname(Some(APP_ID));
    // The demo has its own identity, so it can run next to the real app.
    let id = if demo { format!("{APP_ID}.Demo") } else { APP_ID.to_owned() };
    let application = adw::Application::builder().application_id(&id).flags(gio::ApplicationFlags::HANDLES_COMMAND_LINE).build();
    if matches!(command, Command::Status | Command::Pause | Command::Quit) {
        // These only make sense for an app that's already running. Registering to find out would take its place
        // for a moment, and an app opened right then would talk to this one, already leaving, and not start.
        if !is_running(&id) {
            if command == Command::Status {
                println!(r#"{{"playing":false}}"#);
            }
            return ExitCode::SUCCESS;
        }
    }

    let background: Rc<Background> = Rc::default();
    application.connect_startup(glib::clone!(#[strong] background, move |application| startup(application, demo, &background)));
    application.connect_command_line(glib::clone!(#[strong] background, move |application, line| {
        let arguments: Vec<String> = line.arguments().iter().skip(1).map(|argument| argument.to_string_lossy().into_owned()).filter(|argument| argument != "--demo").collect();
        match Command::parse(&arguments) {
            Ok(Command::Show(screen)) => ui::window::present(application, screen),
            Ok(Command::Status) => line.print_literal(&format!("{}\n", commands::status())),
            Ok(Command::Quit) => quit(application),
            Ok(command) => command.run(),
            Err(error) => {
                line.printerr_literal(&format!("dromedary: {error}\n"));
                return glib::ExitCode::new(2);
            }
        }
        background.update(application);
        glib::ExitCode::SUCCESS
    }));
    application.connect_shutdown(move |_| {
        app().devices.leave();
        app().links.leave();
        app().player.stop();
        if demo {
            core::config::remove_demo_paths();
        }
    });
    let program = std::env::args().take(1).chain(demo.then(|| "--demo".to_owned())).chain(arguments);
    application.run_with_args(&program.collect::<Vec<_>>()).into()
}

fn is_running(id: &str) -> bool {
    let ask = || -> Result<bool, glib::Error> {
        let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)?;
        let (service, path) = ("org.freedesktop.DBus", "/org/freedesktop/DBus");
        let reply = bus.call_sync(Some(service), path, service, "NameHasOwner", Some(&(id,).to_variant()), None, gio::DBusCallFlags::NONE, 1000, gio::Cancellable::NONE)?;
        Ok(reply.child_value(0).get().unwrap_or_default())
    };
    ask().unwrap_or_else(|error| {
        eprintln!("dromedary: {error}");
        false
    })
}

fn startup(application: &adw::Application, demo: bool, background: &Rc<Background>) {
    // Icons come from the bundle, so the app looks the same under any icon theme.
    gio::resources_register_include!("dromedary.gresource").expect("bundled resources");
    gtk::Window::set_default_icon_name(APP_ID);
    let shared = App::start(demo);
    if let Some(display) = gtk::gdk::Display::default() {
        gtk::IconTheme::for_display(&display).add_resource_path("/com/luisrioja/Dromedary/icons");
    }
    core::i18n::set_language(core::i18n::Language::from_code(&shared.config.borrow().language));
    appearance::start();
    spawn(async { app().reload_clients().await });

    let actions: [(&str, fn(&adw::Application)); 2] =
        [("podcasts", |application| ui::window::present(application, Some(Screen::Podcasts))), ("quit", quit)];
    for (name, run) in actions {
        let action = gio::SimpleAction::new(name, None);
        action.connect_activate(glib::clone!(#[weak] application, move |_, _| run(&application)));
        application.add_action(&action);
    }

    if let Some(connection) = application.dbus_connection() {
        let raise = glib::clone!(#[weak] application, move || ui::window::present(&application, None));
        let quit = glib::clone!(#[weak] application, move || quit(&application));
        player::mpris::export(&shared.deck, &connection, raise, quit, || session::restore(0));
    }
    for signal in ["track", "state"] {
        shared.player.connect_local(signal, false, glib::clone!(#[weak] application, #[strong] background, #[upgrade_or] None, move |_| {
            background.update(&application);
            None
        }));
    }
    if !demo {
        spawn(glib::clone!(#[weak] application, async move {
            loop {
                app().wait_until_ready().await;
                podcasts::check_and_notify(&application).await;
                glib::timeout_future(PODCAST_CHECK).await;
            }
        }));
    }
    core::RUNTIME.spawn_blocking(ui::artwork::prune);
}

fn quit(application: &adw::Application) {
    session::save();
    application.quit();
}

/// Keeps the app alive while music plays without a window, and for a while after it stops.
#[derive(Default)]
struct Background {
    hold: RefCell<Option<gio::ApplicationHoldGuard>>,
    timer: RefCell<Option<glib::SourceId>>,
    playing: Cell<bool>,
}

impl Background {
    fn update(self: &Rc<Self>, application: &adw::Application) {
        if self.hold.borrow().is_none() {
            self.hold.replace(Some(application.hold()));
        }
        let playing = app().player.is_playing();
        if self.playing.replace(playing) == playing && self.timer.borrow().is_some() != playing {
            return;
        }
        if let Some(timer) = self.timer.take() {
            timer.remove();
        }
        if !playing {
            let timer = glib::timeout_add_seconds_local(IDLE_MINUTES * 60, glib::clone!(#[weak] application, #[upgrade_or] glib::ControlFlow::Break, move || {
                if ui::window::current().is_none_or(|window| !window.is_visible()) {
                    quit(&application);
                }
                glib::ControlFlow::Continue
            }));
            self.timer.replace(Some(timer));
        }
    }
}
