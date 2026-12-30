//! The full player: cover, scrubber, transport, lyrics and queue over a blurred backdrop.

use super::artwork::{self, Artwork, Shape};
use super::list::{List, MediaRow, scrolled};
use super::{cards, column, icon, icon_button, lyrics, menu, row, text, watch, window, With};
use crate::app::{app, spawn};
use crate::core::format::playback_time;
use crate::core::i18n::{tr, trf};
use crate::player::queue::{Entry, Repeat};
use adw::prelude::*;
use adw::subclass::prelude::*;
use gtk::{gdk, glib, graphene, gsk};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

// MARK: Backdrop

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Backdrop {
        pub url: RefCell<Option<String>>,
        pub texture: RefCell<Option<gdk::Texture>>,
        pub previous: RefCell<Option<gdk::Texture>>,
        pub progress: Cell<f64>,
        pub animation: RefCell<Option<adw::TimedAnimation>>,
        pub task: RefCell<Option<glib::JoinHandle<()>>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Backdrop {
        const NAME: &'static str = "DromedaryBackdrop";
        type Type = super::Backdrop;
        type ParentType = adw::Bin;
    }

    impl ObjectImpl for Backdrop {}

    impl WidgetImpl for Backdrop {
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let (width, height) = (self.obj().width() as f32, self.obj().height() as f32);
            let bounds = graphene::Rect::new(0.0, 0.0, width, height);
            snapshot.append_color(&gdk::RGBA::new(0.2, 0.2, 0.21, 1.0), &bounds);
            snapshot.push_clip(&bounds);
            let progress = self.progress.get();
            for (texture, opacity) in [(&self.previous, if progress < 1.0 { 0.9 } else { 0.0 }), (&self.texture, 0.9 * progress)] {
                let texture = texture.borrow();
                let Some(texture) = texture.as_ref().filter(|_| opacity > 0.0) else { continue };
                // Larger than the player, so that only the middle of the cover shows, out of focus.
                let side = width.max(height) * 1.4;
                let image = graphene::Rect::new((width - side) / 2.0, (height - side) / 2.0, side, side);
                snapshot.push_opacity(opacity);
                snapshot.append_scaled_texture(texture, gsk::ScalingFilter::Linear, &image);
                snapshot.pop();
            }
            snapshot.append_color(&gdk::RGBA::new(0.0, 0.0, 0.0, 0.28), &bounds);
            snapshot.pop();
            self.parent_snapshot(snapshot);
        }
    }

    impl BinImpl for Backdrop {}
}

glib::wrapper! {
    pub struct Backdrop(ObjectSubclass<imp::Backdrop>)
        @extends adw::Bin, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Backdrop {
    fn set_url(&self, url: Option<String>) {
        let imp = self.imp();
        if *imp.url.borrow() == url {
            return;
        }
        imp.url.replace(url.clone());
        if let Some(task) = imp.task.take() {
            task.abort();
        }
        let handle = glib::spawn_future_local(glib::clone!(#[weak(rename_to = this)] self, async move {
            let texture = match &url {
                Some(url) => artwork::backdrop(url).await,
                None => None,
            };
            let imp = this.imp();
            imp.previous.replace(imp.texture.replace(texture));
            let target = adw::CallbackAnimationTarget::new(glib::clone!(#[weak] this, move |value| {
                this.imp().progress.set(value);
                this.queue_draw();
            }));
            let animation = adw::TimedAnimation::new(&this, 0.0, 1.0, 400, target);
            animation.play();
            imp.animation.replace(Some(animation));
        }));
        imp.task.replace(Some(handle));
    }
}

// MARK: Player

struct NowPlaying {
    dialog: adw::Dialog,
    backdrop: Backdrop,
    cover: Artwork,
    small_cover: Artwork,
    titles: [gtk::Label; 2],
    subtitles: [gtk::Label; 2],
    live: gtk::Label,
    scrubber: gtk::Stack,
    scale: gtk::Scale,
    elapsed: gtk::Label,
    remaining: gtk::Label,
    /// Where the user is dragging to.
    scrubbing: Cell<Option<f64>>,
    pressed: Cell<bool>,
    back: gtk::Button,
    toggle: gtk::Button,
    forward: gtk::Button,
    rate: gtk::Button,
}

thread_local! {
    static OPEN: RefCell<Weak<NowPlaying>> = const { RefCell::new(Weak::new()) };
}

fn large_button(name: &str, size: i32) -> gtk::Button {
    let image = icon(name, &[]);
    image.set_pixel_size(size);
    gtk::Button::builder().child(&image).css_classes(["flat", "circular", "transport"]).valign(gtk::Align::Center).build()
}

fn set_icon(button: &gtk::Button, name: &str, tooltip: &str) {
    if let Some(image) = button.child().and_downcast::<gtk::Image>() {
        image.set_icon_name(Some(name));
    }
    button.set_tooltip_text(Some(tooltip));
}

pub fn close() {
    if let Some(open) = OPEN.with_borrow(Weak::upgrade) {
        open.dialog.close();
    }
}

pub fn toggle() {
    if OPEN.with_borrow(Weak::upgrade).is_some() { close() } else { present() }
}

pub fn present() {
    let Some(parent) = window::current() else { return };
    if app().player.current().is_none() || OPEN.with_borrow(Weak::upgrade).is_some() {
        return;
    }
    let cover = Artwork::new(Shape::Fit, 12.0, cards::NOTE).with_shadow();
    cover.set_vexpand(true);
    cover.set_hexpand(true);
    let label = |classes: &[&str]| text("", classes);
    let titles = [label(&["np-title"]), label(&["heading"])];
    let subtitles = [label(&["np-subtitle"]), label(&["np-dim"])];
    let live = text(tr("EN DIRECTO"), &["live-badge"]);
    live.set_valign(gtk::Align::Center);
    let texts = column(2).with(&titles[0]).with(&subtitles[0]);
    texts.set_hexpand(true);
    let artwork_panel = column(24).with(&cover).with(&row(12).with(&texts).with(&live));

    let small_cover = Artwork::new(Shape::Fixed(64), 6.0, cards::NOTE);
    let texts = column(2).with(&titles[1]).with(&subtitles[1]);
    texts.set_valign(gtk::Align::Center);
    texts.set_hexpand(true);
    let compact = row(12).with(&small_cover).with(&texts);
    let panels = gtk::Stack::builder().transition_type(gtk::StackTransitionType::Crossfade).transition_duration(150).vexpand(true).build();
    let side = gtk::Stack::builder().vexpand(true).build();
    panels.add_named(&artwork_panel, Some("artwork"));
    panels.add_named(&column(16).with(&compact).with(&side), Some("side"));

    let scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 1.0, 5.0);
    scale.set_draw_value(false);
    scale.add_css_class("scrubber");
    let (elapsed, remaining) = (label(&["numeric", "np-time"]), label(&["numeric", "np-time"]));
    remaining.set_hexpand(true);
    remaining.set_xalign(1.0);
    let line = gtk::Box::builder().css_classes(["live-line"]).valign(gtk::Align::Center).build();
    let scrubber = gtk::Stack::new();
    scrubber.add_named(&column(0).with(&scale).with(&row(0).with(&elapsed).with(&remaining)), Some("scale"));
    scrubber.add_named(&line, Some("live"));

    let (back, toggle, forward) = (large_button("dromedary-previous-symbolic", 34), large_button("dromedary-play-symbolic", 46), large_button("dromedary-next-symbolic", 34));
    let transport = row(0).with(&back).with(&toggle).with(&forward);
    transport.set_homogeneous(true);
    [&back, &toggle, &forward].iter().for_each(|button| button.set_halign(gtk::Align::Center));

    let lyrics_button = gtk::ToggleButton::builder().icon_name("dromedary-lyrics-symbolic").tooltip_text(tr("Letra")).css_classes(["flat", "np-panel"]).build();
    let queue_button = gtk::ToggleButton::builder().icon_name("dromedary-queue-symbolic").tooltip_text(tr("A continuación")).css_classes(["flat", "np-panel"]).build();
    let output = gtk::Button::builder().icon_name("dromedary-output-symbolic").tooltip_text(tr("Volumen y salida de audio")).css_classes(["flat", "np-panel"]).build();
    output.connect_clicked(show_output);
    let rate = gtk::Button::builder().css_classes(["flat", "np-panel", "heading"]).tooltip_text(tr("Velocidad")).build();
    let middle = row(12).with(&output).with(&rate);
    let bottom = gtk::CenterBox::builder().start_widget(&lyrics_button).center_widget(&middle).end_widget(&queue_button).build();

    // The two panels are built the first time they're opened.
    for (button, other, name, build) in [
        (&lyrics_button, &queue_button, "lyrics", lyrics::build as fn() -> gtk::Widget),
        (&queue_button, &lyrics_button, "queue", queue_panel),
    ] {
        button.connect_toggled(glib::clone!(#[weak] panels, #[weak] side, #[weak] other, move |button| {
            if button.is_active() {
                other.set_active(false);
                if side.child_by_name(name).is_none() {
                    side.add_named(&build(), Some(name));
                }
                side.set_visible_child_name(name);
                panels.set_visible_child_name("side");
            } else if !other.is_active() {
                panels.set_visible_child_name("artwork");
            }
        }));
    }

    let dismiss = icon_button("dromedary-close-down-symbolic", tr("Cerrar"));
    dismiss.set_halign(gtk::Align::Start);
    dismiss.connect_clicked(|_| close());
    let content = column(18).with(&dismiss).with(&panels).with(&scrubber).with(&transport).with(&bottom);
    content.add_css_class("now-playing");
    let backdrop: Backdrop = glib::Object::new();
    backdrop.set_child(Some(&content));
    let dialog = adw::Dialog::builder().title(tr("Reproduciendo")).child(&backdrop).content_width(440).content_height(760).css_classes(["now-playing-dialog"]).build();

    let this = Rc::new(NowPlaying {
        dialog: dialog.clone(),
        backdrop: backdrop.clone(),
        cover,
        small_cover,
        titles,
        subtitles,
        live,
        scrubber,
        scale,
        elapsed,
        remaining,
        scrubbing: Cell::default(),
        pressed: Cell::default(),
        back,
        toggle,
        forward,
        rate,
    });
    this.connect();
    this.show_track();
    this.show_state();
    this.show_position();
    OPEN.set(Rc::downgrade(&this));
    // Smooth enough for the scrubber and the lyrics; the rest of the time once a second does.
    app().player.set_position_step(0.2);
    let owner = RefCell::new(Some(this));
    dialog.connect_closed(move |_| {
        app().player.set_position_step(1.0);
        OPEN.set(Weak::new());
        drop(owner.take());
    });
    dialog.present(Some(&parent));
    // Space should play and pause, not press whatever got the focus.
    dialog.set_focus(gtk::Widget::NONE);
}

impl NowPlaying {
    fn connect(self: &Rc<Self>) {
        let player = &app().player;
        let on = |signal: &str, action: fn(&Rc<Self>)| {
            watch(player, signal, &self.backdrop, glib::clone!(#[weak(rename_to = this)] self, move |_| action(&this)));
        };
        on("track", |this| {
            this.scrubbing.set(None);
            this.show_track();
            this.show_state();
            this.show_position();
        });
        on("state", Self::show_state);
        on("position", Self::show_position);
        on("seeked", Self::show_position);
        self.back.connect_clicked(|_| app().player.backward());
        self.toggle.connect_clicked(|_| app().player.toggle());
        self.forward.connect_clicked(|_| app().player.forward());
        self.rate.connect_clicked(|button| {
            let entries = [0.75, 1.0, 1.25, 1.5, 2.0].map(|rate| {
                let mark = if app().player.rate() == rate { "dromedary-check-symbolic" } else { "" };
                menu::action(&rate_label(rate), mark, move || app().player.set_rate(rate))
            });
            menu::popup(button, None, entries.into());
        });

        // While dragging, only the labels follow; the seek happens on release.
        self.scale.connect_change_value(glib::clone!(#[weak(rename_to = this)] self, #[upgrade_or] glib::Propagation::Proceed, move |scale, _, value| {
            let value = value.clamp(0.0, scale.adjustment().upper());
            if this.pressed.get() {
                this.scrubbing.set(Some(value));
                this.show_position();
            } else {
                app().player.seek(value);
            }
            glib::Propagation::Proceed
        }));
        let events = gtk::EventControllerLegacy::builder().propagation_phase(gtk::PropagationPhase::Capture).build();
        events.connect_event(glib::clone!(#[weak(rename_to = this)] self, #[upgrade_or] glib::Propagation::Proceed, move |_, event| {
            match event.event_type() {
                gdk::EventType::ButtonPress | gdk::EventType::TouchBegin => this.pressed.set(true),
                gdk::EventType::ButtonRelease | gdk::EventType::TouchEnd | gdk::EventType::TouchCancel => {
                    this.pressed.set(false);
                    if let Some(value) = this.scrubbing.take() {
                        app().player.seek(value);
                    }
                }
                _ => {}
            }
            glib::Propagation::Proceed
        }));
        self.scale.add_controller(events);
    }

    fn show_track(self: &Rc<Self>) {
        let Some(item) = app().player.current() else {
            self.dialog.close();
            return;
        };
        self.backdrop.set_url(item.artwork_url.clone());
        self.cover.set_url(item.artwork_url.clone());
        self.small_cover.set_url(item.artwork_url.clone());
        self.titles.iter().for_each(|label| label.set_label(&item.title));
        self.subtitles.iter().for_each(|label| label.set_label(&item.subtitle));
        self.live.set_visible(item.is_live());
        self.scrubber.set_visible_child_name(if item.is_live() { "live" } else { "scale" });
        self.back.set_sensitive(!item.is_live());
        self.forward.set_sensitive(!item.is_live());
        self.rate.set_visible(item.is_podcast());
        if item.is_podcast() {
            set_icon(&self.back, "dromedary-back-15-symbolic", tr("Retroceder 15 segundos"));
            set_icon(&self.forward, "dromedary-forward-30-symbolic", tr("Avanzar 30 segundos"));
        } else {
            set_icon(&self.back, "dromedary-previous-symbolic", tr("Anterior"));
            set_icon(&self.forward, "dromedary-next-symbolic", tr("Siguiente"));
        }
    }

    fn show_state(self: &Rc<Self>) {
        let player = &app().player;
        let live = player.current().is_some_and(|item| item.is_live());
        if player.is_playing() {
            set_icon(&self.toggle, if live { "dromedary-stop-symbolic" } else { "dromedary-pause-symbolic" }, tr("Pausa"));
        } else {
            set_icon(&self.toggle, "dromedary-play-symbolic", tr("Reproducir"));
        }
        self.cover.spring_to(if player.is_playing() { 1.0 } else { 0.82 });
        self.rate.set_label(&rate_label(player.rate()));
    }

    fn show_position(self: &Rc<Self>) {
        let player = &app().player;
        let position = self.scrubbing.get().unwrap_or(player.position());
        let duration = player.duration();
        self.scale.set_range(0.0, duration.max(1.0));
        if self.scrubbing.get().is_none() {
            self.scale.set_value(position);
        }
        self.elapsed.set_label(&playback_time(position));
        self.remaining.set_label(&format!("-{}", playback_time((duration - position).max(0.0))));
    }
}

fn rate_label(rate: f64) -> String {
    format!("{rate}×")
}

/// Volume and audio outputs, the counterpart of the AirPlay button.
fn show_output(button: &gtk::Button) {
    let player = &app().player;
    let volume = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 100.0, 5.0);
    volume.set_value(player.volume());
    volume.set_hexpand(true);
    volume.set_draw_value(false);
    volume.connect_value_changed(|scale| app().player.set_volume(scale.value()));
    let content = column(6).with(&row(8).with(&icon("dromedary-speaker-symbolic", &[])).with(&volume));
    let devices = player.devices();
    if !devices.is_empty() {
        content.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    }
    let mut group: Option<gtk::CheckButton> = None;
    let selected = player.device();
    for device in devices {
        let label = if device.name == "auto" { tr("Salida del sistema") } else { &device.description };
        let check = gtk::CheckButton::builder().child(&text(label, &[])).active(device.name == selected).css_classes(["output-device"]).build();
        check.set_group(group.as_ref());
        group.get_or_insert_with(|| check.clone());
        check.connect_toggled(move |check| {
            if check.is_active() {
                app().player.set_device(&device.name);
            }
        });
        content.append(&check);
    }
    let elsewhere = other_devices();
    content.append(&elsewhere);
    content.add_css_class("filter-content");
    let popover = gtk::Popover::builder().child(&content).width_request(300).position(gtk::PositionType::Top).build();
    menu::present(&popover, button, None);
}

/// What plays on the user's other devices. Choosing one carries on with it here.
fn other_devices() -> gtk::Box {
    let content = column(2);
    let show = |content: &gtk::Box| {
        while let Some(child) = content.first_child() {
            content.remove(&child);
        }
        let devices = app().devices.others();
        content.set_visible(!devices.is_empty());
        content.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        content.append(&text(tr("Otros dispositivos"), &["heading", "devices-title"]));
        for device in devices {
            let title = trf(if device.playing { "Sonando en %@" } else { "En pausa en %@" }, &[&device.name]);
            let texts = column(0).with(&text(&title, &[])).with(&text(&device.what(), &["dim-label", "tiny"]));
            texts.set_hexpand(true);
            let line = row(10).with(&icon("dromedary-devices-symbolic", &[if device.playing { "accent" } else { "dim-label" }])).with(&texts);
            let button = gtk::Button::builder().child(&line).css_classes(["flat", "device"]).tooltip_text(tr("Seguir aquí")).build();
            button.connect_clicked(move |button| {
                if let Some(popover) = button.ancestor(gtk::Popover::static_type()).and_downcast::<gtk::Popover>() {
                    popover.popdown();
                }
                spawn(app().devices.continue_here(device.clone()));
            });
            content.append(&button);
        }
    };
    show(&content);
    watch(&app().bus, "devices", &content, show);
    let shown = Rc::new(Cell::new(false));
    // The popover may be closed in more than one way, but it always goes away.
    app().devices.list_shown(true);
    shown.set(true);
    content.connect_destroy(move |_| {
        if shown.replace(false) {
            app().devices.list_shown(false);
        }
    });
    content
}

// MARK: Queue

fn queue_panel() -> gtk::Widget {
    let title = text(tr("A continuación"), &["heading"]);
    title.set_hexpand(true);
    let shuffle = gtk::Button::builder().icon_name("dromedary-shuffle-symbolic").css_classes(["np-panel", "chip"]).build();
    shuffle.connect_clicked(|_| app().player.toggle_shuffle());
    let repeat = gtk::Button::builder().css_classes(["np-panel", "chip"]).tooltip_text(tr("Cambiar repetición")).build();
    repeat.connect_clicked(|_| app().player.cycle_repeat());

    let list = Rc::new(List::new(
        queue_row,
        |row: &MediaRow, entry: &Entry| {
            row.set(&entry.item.title, &entry.item.subtitle, entry.item.artwork_url.clone());
            row.set_widget_name(&entry.uid.to_string());
        },
        |_, entry| {
            // Not now: it changes the list while the list is calling us.
            let uid = entry.uid;
            glib::idle_add_local_once(move || app().player.jump(uid));
        },
    ));
    let scroller = scrolled(&list.view);
    let content = column(8).with(&row(8).with(&title).with(&shuffle).with(&repeat)).with(&scroller);

    let show = glib::clone!(#[strong] list, move |_: &gtk::Box| list.update(app().player.up_next(), |a, b| a.uid == b.uid));
    show(&content);
    watch(&app().player, "queue", &content, show);
    let state = move |_: &gtk::Box| {
        let player = &app().player;
        let on = |button: &gtk::Button, on: bool| if on { button.add_css_class("on") } else { button.remove_css_class("on") };
        on(&shuffle, player.shuffled());
        shuffle.set_tooltip_text(Some(if player.shuffled() { tr("Desactivar aleatorio") } else { tr("Activar aleatorio") }));
        on(&repeat, player.repeat() != Repeat::Off);
        repeat.set_icon_name(if player.repeat() == Repeat::One { "dromedary-repeat-one-symbolic" } else { "dromedary-repeat-symbolic" });
    };
    state(&content);
    watch(&app().player, "state", &content, state);
    content.upcast()
}

/// The widget name carries the queue entry the recycled row is showing.
fn queue_row() -> MediaRow {
    let row = MediaRow::new(40, 4.0, cards::NOTE);
    let uid = |row: &MediaRow| row.widget_name().parse::<u64>().unwrap_or(0);
    let remove = icon_button("dromedary-trash-symbolic", tr("Quitar"));
    remove.add_css_class("np-dim");
    remove.connect_clicked(glib::clone!(#[weak] row, move |_| {
        let uid = uid(&row);
        glib::idle_add_local_once(move || app().player.remove_from_up_next(uid));
    }));
    row.trailing().append(&remove);
    row.trailing().append(&icon("dromedary-grip-symbolic", &["np-dim"]));

    let drag = gtk::DragSource::builder().actions(gdk::DragAction::MOVE).build();
    drag.connect_prepare(move |source, x, y| {
        let row = source.widget().and_downcast::<MediaRow>()?;
        source.set_icon(Some(&gtk::WidgetPaintable::new(Some(&row))), x as i32, y as i32);
        Some(gdk::ContentProvider::for_value(&uid(&row).to_value()))
    });
    row.add_controller(drag);
    let drop = gtk::DropTarget::new(u64::static_type(), gdk::DragAction::MOVE);
    drop.connect_drop(move |target, value, _, _| {
        let (Some(row), Ok(moved)) = (target.widget().and_downcast::<MediaRow>(), value.get::<u64>()) else { return false };
        let target = uid(&row);
        glib::idle_add_local_once(move || app().player.move_in_up_next(moved, target));
        true
    });
    row.add_controller(drop);
    row
}
