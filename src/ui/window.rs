//! The main window: sidebar, a navigation stack per section, the mini player and the keyboard shortcuts.

use super::nav::Page;
use super::{artwork, column, home, icon, library, lidarr, now_playing, player_bar, radio, row, search, settings, text, watch, With};
use crate::APP_ID;
use crate::app::commands::Screen;
use crate::app::{app, session};
use crate::core::{self, i18n::tr};
use adw::prelude::*;
use gtk::{gdk, gio, glib};
use std::cell::{Cell, OnceCell, RefCell};
use std::rc::Rc;

const TABS: usize = 5;
const SEARCH: usize = 4;

type Select = Rc<dyn Fn(usize)>;

struct Window {
    window: adw::ApplicationWindow,
    split: adw::OverlaySplitView,
    stack: gtk::Stack,
    sidebar: gtk::Box,
    /// The same five sections, along the bottom of narrow windows.
    switcher: gtk::Box,
    buttons: RefCell<Vec<gtk::ToggleButton>>,
    current: Cell<usize>,
    /// Switches the panes of Novedades (1) and Radio (2), once they're built.
    panes: RefCell<[Option<Select>; TABS]>,
    entry: RefCell<Option<gtk::SearchEntry>>,
    toasts: adw::ToastOverlay,
    onboarded: Cell<bool>,
}

thread_local! {
    static WINDOW: OnceCell<Rc<Window>> = const { OnceCell::new() };
}

fn shared() -> Option<Rc<Window>> {
    WINDOW.with(|window| window.get().cloned())
}

/// The window, if it has ever been opened.
pub fn current() -> Option<adw::ApplicationWindow> {
    shared().map(|this| this.window.clone())
}

/// Whether the user can see it: not hidden, and not covered or in another workspace.
pub fn is_on_screen() -> bool {
    shared().is_some_and(|this| this.window.is_visible() && !this.window.is_suspended())
}

pub fn current_navigation() -> Option<adw::NavigationView> {
    let this = shared()?;
    now_playing::close();
    this.stack.visible_child().and_downcast()
}

/// Shows a button only while the sidebar is hidden or can be toggled.
pub fn bind_sidebar_hidden(button: &gtk::Button) {
    if let Some(this) = shared() {
        this.split.bind_property("collapsed", button, "visible").invert_boolean().sync_create().build();
    }
}

/// F5: every screen in view loads again.
pub fn reload() {
    app().bus.emit_by_name::<()>("reload", &[]);
}

/// The sidebar's texts, after the language changes.
pub fn retranslate() {
    if let Some(this) = shared() {
        this.build_tabs();
    }
}

fn tabs() -> [(&'static str, &'static str); TABS] {
    [
        (tr("Inicio"), "dromedary-home-symbolic"),
        (tr("Novedades"), "dromedary-new-symbolic"),
        (tr("Radio"), "dromedary-radio-symbolic"),
        (tr("Biblioteca"), "dromedary-library-symbolic"),
        (tr("Buscar"), "dromedary-search-symbolic"),
    ]
}

/// Opens the window, or brings it to the front.
pub fn present(application: &adw::Application, screen: Option<Screen>) {
    let this = WINDOW.with(|window| window.get_or_init(|| Window::new(application)).clone());
    if this.stack.first_child().is_none() {
        this.rebuild();
    }
    this.window.present();
    if let Some(screen) = screen {
        this.show(screen);
    }
}

impl Window {
    fn new(application: &adw::Application) -> Rc<Self> {
        let (width, height, maximized) = {
            let state = app().state.borrow();
            (state.window_width, state.window_height, state.maximized)
        };
        let stack = gtk::Stack::builder().vexpand(true).hexpand(true).build();
        let sidebar = column(2);
        sidebar.add_css_class("tabs");
        let title = text("Dromedary", &["app-name"]);
        let header = adw::HeaderBar::builder().show_title(false).show_end_title_buttons(false).build();
        header.pack_start(&title);
        let side = adw::ToolbarView::builder().content(&sidebar).build();
        side.add_top_bar(&header);
        let split = adw::OverlaySplitView::builder()
            .sidebar(&side)
            .content(&stack)
            .min_sidebar_width(190.0)
            .max_sidebar_width(230.0)
            .sidebar_width_fraction(0.2)
            .sidebar_width_unit(adw::LengthUnit::Px)
            .vexpand(true)
            .build();
        let switcher = row(0);
        switcher.add_css_class("tab-bar");
        switcher.set_homogeneous(true);
        switcher.set_visible(false);
        let toasts = adw::ToastOverlay::new();
        toasts.set_child(Some(&split));
        toasts.set_vexpand(true);
        let content = column(0).with(&toasts).with(&player_bar::elsewhere()).with(&player_bar::build()).with(&switcher);
        let window = adw::ApplicationWindow::builder()
            .application(application)
            .title("Dromedary")
            .icon_name(APP_ID)
            .default_width(width)
            .default_height(height)
            .maximized(maximized)
            .width_request(360)
            .height_request(420)
            .content(&content)
            .build();
        let narrow = adw::Breakpoint::new(adw::BreakpointCondition::new_length(adw::BreakpointConditionLengthType::MaxWidth, 640.0, adw::LengthUnit::Px));
        narrow.add_setter(&split, "collapsed", Some(&true.to_value()));
        narrow.add_setter(&split, "show-sidebar", Some(&false.to_value()));
        narrow.add_setter(&switcher, "visible", Some(&true.to_value()));
        window.add_breakpoint(narrow);

        let this = Rc::new(Window {
            window,
            split,
            stack,
            sidebar,
            switcher,
            buttons: RefCell::default(),
            current: Cell::new(0),
            panes: RefCell::default(),
            entry: RefCell::default(),
            toasts,
            onboarded: Cell::new(false),
        });
        this.connect();
        this
    }

    fn connect(self: &Rc<Self>) {
        let toggle = gio::SimpleAction::new("sidebar", None);
        toggle.connect_activate(glib::clone!(#[weak(rename_to = this)] self, move |_, _| {
            this.split.set_show_sidebar(!this.split.shows_sidebar());
        }));
        self.window.add_action(&toggle);

        let toasts = self.toasts.downgrade();
        app().bus.connect_local("toast", false, move |values| {
            let message = values[1].get::<String>().unwrap_or_default();
            toasts.upgrade()?.add_toast(adw::Toast::builder().title(glib::markup_escape_text(&message)).timeout(4).build());
            None
        });
        watch(&app().bus, "servers", &self.window, glib::clone!(#[weak(rename_to = this)] self, move |_| {
            // Hidden in the background: `present` will build the sections.
            if this.stack.first_child().is_some() || this.buttons.borrow().is_empty() || this.window.is_visible() {
                this.rebuild();
            }
        }));

        let keys = gtk::EventControllerKey::builder().propagation_phase(gtk::PropagationPhase::Capture).build();
        keys.connect_key_pressed(glib::clone!(#[weak(rename_to = this)] self, #[upgrade_or] glib::Propagation::Proceed, move |_, key, _, state| this.key_pressed(key, state)));
        self.window.add_controller(keys);

        self.window.connect_suspended_notify(|_| app().devices.look());
        self.window.connect_visible_notify(|_| app().devices.look());

        self.window.connect_close_request(glib::clone!(#[weak(rename_to = this)] self, #[upgrade_or] glib::Propagation::Proceed, move |window| {
            this.save_size();
            session::save();
            if app().player.is_playing() && app().config.borrow().keep_playing_on_close {
                // Free the screens: the music goes on without them.
                now_playing::close();
                this.clear();
                window.set_visible(false);
                // Give the memory of the screens and covers back to the system.
                glib::timeout_add_seconds_local_once(2, || {
                    core::RUNTIME.spawn_blocking(|| unsafe { libc::malloc_trim(0) });
                });
            } else if let Some(application) = window.application() {
                application.quit();
            }
            glib::Propagation::Stop
        }));
    }

    fn save_size(&self) {
        app().update_state(|state| {
            state.maximized = self.window.is_maximized();
            if !state.maximized {
                (state.window_width, state.window_height) = self.window.default_size();
            }
        });
    }

    // MARK: Sections

    fn clear(&self) {
        // A focused widget that goes away while the window is hidden would keep the keyboard for itself.
        gtk::prelude::GtkWindowExt::set_focus(&self.window, None::<&gtk::Widget>);
        while let Some(child) = self.stack.first_child() {
            self.stack.remove(&child);
        }
        self.panes.take();
        self.entry.take();
    }

    /// Builds the sections again, for new servers or a new language.
    fn rebuild(self: &Rc<Self>) {
        if !app().is_ready() {
            return self.build_tabs();
        }
        self.clear();
        self.build_tabs();
        self.select(self.current.get());
        if !app().demo && app().config.borrow().servers.is_empty() && !self.onboarded.replace(true) {
            glib::idle_add_local_once(settings::present_onboarding);
        }
    }

    fn build_tabs(self: &Rc<Self>) {
        for container in [&self.sidebar, &self.switcher] {
            while let Some(child) = container.first_child() {
                container.remove(&child);
            }
        }
        let mut buttons: Vec<gtk::ToggleButton> = Vec::with_capacity(TABS * 2);
        for narrow in [false, true] {
            for (index, (title, name)) in tabs().into_iter().enumerate() {
                let content = if narrow { column(2) } else { row(12) };
                let label = text(title, if narrow { &["tiny"] } else { &[] });
                let symbol = icon(name, &[]);
                symbol.set_pixel_size(if narrow { 20 } else { 18 });
                let button = gtk::ToggleButton::builder()
                    .child(&content.with(&symbol).with(&if narrow { super::centered(label) } else { label }))
                    .css_classes(["flat", "tab"])
                    .active(index == self.current.get())
                    .build();
                button.update_property(&[gtk::accessible::Property::Label(title)]);
                button.connect_clicked(glib::clone!(#[weak(rename_to = this)] self, move |_| {
                    // A click on the current section goes back to its first page.
                    if this.current.get() == index && let Some(view) = this.navigation(index) {
                        view.pop_to_tag("root");
                    }
                    this.select(index);
                }));
                if narrow { &self.switcher } else { &self.sidebar }.append(&button);
                buttons.push(button);
            }
        }
        self.buttons.replace(buttons);
    }

    fn navigation(&self, index: usize) -> Option<adw::NavigationView> {
        self.stack.child_by_name(&index.to_string()).and_downcast()
    }

    fn select(self: &Rc<Self>, index: usize) {
        self.current.set(index);
        for (position, button) in self.buttons.borrow().iter().enumerate() {
            button.set_active(position % TABS == index);
        }
        if !app().is_ready() {
            return;
        }
        if self.navigation(index).is_none() {
            let page = self.build(index);
            page.page.set_tag(Some("root"));
            let view = adw::NavigationView::new();
            view.push(&page.page);
            self.stack.add_named(&view, Some(&index.to_string()));
        }
        self.stack.set_visible_child_name(&index.to_string());
        // The stack focuses the first widget: a search field there would take the space bar from the player.
        if index != SEARCH && self.is_typing() {
            gtk::prelude::GtkWindowExt::set_focus(&self.window, None::<&gtk::Widget>);
        }
    }

    fn build(&self, index: usize) -> Page {
        let mut pane = None;
        let page = match index {
            0 => home::page(),
            1 => {
                let (page, select) = lidarr::page();
                pane = Some(select);
                page
            }
            2 => {
                let (page, select) = radio::page();
                pane = Some(select);
                page
            }
            3 => library::page(),
            _ => {
                let (page, entry) = search::page();
                self.entry.replace(Some(entry));
                page
            }
        };
        self.panes.borrow_mut()[index] = pane;
        page
    }

    fn show(self: &Rc<Self>, screen: Screen) {
        let (index, pane) = match screen {
            Screen::NowPlaying => return now_playing::present(),
            Screen::Home => (0, None),
            Screen::New => (1, Some(0)),
            Screen::Downloads => (1, Some(1)),
            Screen::Radio => (2, Some(0)),
            Screen::Podcasts => (2, Some(1)),
            Screen::Library => (3, None),
            Screen::Search => (SEARCH, None),
        };
        now_playing::close();
        self.select(index);
        if let Some(view) = self.navigation(index) {
            view.pop_to_tag("root");
        }
        if let Some(pane) = pane {
            let select = self.panes.borrow()[index].clone();
            if let Some(select) = select {
                select(pane);
            }
        }
        if index == SEARCH && let Some(entry) = &*self.entry.borrow() {
            entry.grab_focus();
        }
    }

    // MARK: Keyboard

    fn is_typing(&self) -> bool {
        gtk::prelude::GtkWindowExt::focus(&self.window).is_some_and(|focus| focus.is::<gtk::Text>() || focus.is::<gtk::TextView>())
    }

    fn key_pressed(self: &Rc<Self>, key: gdk::Key, state: gdk::ModifierType) -> glib::Propagation {
        use gdk::ModifierType as Modifier;
        artwork::poke();
        let player = &app().player;
        let modifiers = state & (Modifier::CONTROL_MASK | Modifier::ALT_MASK | Modifier::SHIFT_MASK | Modifier::SUPER_MASK);
        let typing = self.is_typing();
        let control = modifiers == Modifier::CONTROL_MASK;
        let control_alt = modifiers == Modifier::CONTROL_MASK | Modifier::ALT_MASK;
        match key {
            gdk::Key::space if modifiers.is_empty() && !typing => player.toggle(),
            gdk::Key::F5 if modifiers.is_empty() => reload(),
            gdk::Key::Left if control && !typing => player.backward(),
            gdk::Key::Right if control && !typing => player.forward(),
            gdk::Key::Left if control_alt => player.skip(-15.0),
            gdk::Key::Right if control_alt => player.skip(30.0),
            gdk::Key::Up if control => player.set_volume(player.volume() + 5.0),
            gdk::Key::Down if control => player.set_volume(player.volume() - 5.0),
            gdk::Key::s if control => player.toggle_shuffle(),
            gdk::Key::r if control => player.cycle_repeat(),
            gdk::Key::p if control => now_playing::toggle(),
            gdk::Key::f if control => self.show(Screen::Search),
            gdk::Key::comma if control => settings::present(),
            gdk::Key::b if control => self.split.set_show_sidebar(!self.split.shows_sidebar()),
            gdk::Key::w if control => self.window.close(),
            gdk::Key::q if control => {
                self.save_size();
                session::save();
                if let Some(application) = self.window.application() {
                    application.quit();
                }
            }
            _ => {
                let digit = key.to_unicode().and_then(|key| key.to_digit(10)).unwrap_or(0) as usize;
                if !control || !(1..=TABS).contains(&digit) {
                    return glib::Propagation::Proceed;
                }
                now_playing::close();
                self.select(digit - 1);
            }
        }
        glib::Propagation::Stop
    }
}
