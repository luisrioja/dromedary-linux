//! Synced lyrics that follow the music. Clicking a line jumps to it.

use super::{artwork, column, paragraph, status_page, watch};
use crate::api::subsonic::Lyrics;
use crate::app::app;
use crate::core::background;
use crate::core::i18n::tr;
use crate::player::item::Source;
use adw::prelude::*;
use gtk::glib;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

struct Panel {
    bin: adw::Bin,
    scroller: gtk::ScrolledWindow,
    lines: gtk::Box,
    /// Start of each line in seconds. Empty when the lyrics aren't synced.
    starts: RefCell<Vec<f64>>,
    active: Cell<Option<usize>>,
    /// Song whose lyrics are loaded or loading.
    song: RefCell<Option<String>>,
    task: RefCell<Option<glib::JoinHandle<()>>>,
    scroll: RefCell<Option<adw::TimedAnimation>>,
}

pub fn build() -> gtk::Widget {
    let lines = column(18);
    lines.add_css_class("lyrics");
    let scroller = artwork::scroller(&lines, false);
    scroller.set_vscrollbar_policy(gtk::PolicyType::External);
    let bin = adw::Bin::builder().vexpand(true).build();
    let panel = Rc::new(Panel {
        bin: bin.clone(),
        scroller,
        lines,
        starts: RefCell::default(),
        active: Cell::default(),
        song: RefCell::default(),
        task: RefCell::default(),
        scroll: RefCell::default(),
    });
    bin.connect_map(glib::clone!(#[weak] panel, move |_| {
        panel.load();
        panel.follow();
    }));
    watch(&app().player, "track", &bin, glib::clone!(#[weak] panel, move |bin| {
        if bin.is_mapped() {
            panel.load();
        }
    }));
    for signal in ["position", "seeked"] {
        watch(&app().player, signal, &bin, glib::clone!(#[weak] panel, move |bin| {
            if bin.is_mapped() {
                panel.follow();
            }
        }));
    }
    let owner = RefCell::new(Some(panel));
    bin.connect_destroy(move |_| {
        if let Some(task) = owner.take().and_then(|panel| panel.task.take()) {
            task.abort();
        }
    });
    bin.upcast()
}

impl Panel {
    fn load(self: &Rc<Self>) {
        let song = app().player.current().filter(|item| item.source == Source::Song).map(|item| item.id.clone());
        if song.is_some() && *self.song.borrow() == song {
            return;
        }
        self.song.replace(song.clone());
        self.starts.take();
        if let Some(task) = self.task.take() {
            task.abort();
        }
        let Some(song) = song else { return self.show_message(tr("Sin letra")) };
        self.show_message(tr("Cargando…"));
        let this = Rc::downgrade(self);
        self.task.replace(Some(glib::spawn_future_local(async move {
            let lyrics = async {
                let client = app().subsonic().ok()?;
                background(async move { client.lyrics(&song).await }).await.ok().flatten()
            };
            let lyrics = lyrics.await.filter(|lyrics| !lyrics.lines.is_empty());
            let Some(this) = this.upgrade() else { return };
            match lyrics {
                Some(lyrics) => this.show(&lyrics),
                None => this.show_message(tr("Sin letra")),
            }
        })));
    }

    fn show_message(&self, message: &str) {
        let page = status_page("dromedary-lyrics-symbolic", message, "");
        self.bin.set_child(Some(&page));
    }

    fn show(&self, lyrics: &Lyrics) {
        while let Some(child) = self.lines.first_child() {
            self.lines.remove(&child);
        }
        for line in &lyrics.lines {
            let label = paragraph(if line.value.is_empty() { "♪" } else { &line.value }, &[], -1);
            let button = gtk::Button::builder().child(&label).css_classes(["lyric"]).build();
            if !lyrics.synced {
                button.add_css_class("active");
            }
            if let Some(start) = line.start {
                button.connect_clicked(move |_| app().player.seek(start as f64 / 1000.0));
            }
            self.lines.append(&button);
        }
        let seconds = |start: Option<i64>| start.unwrap_or(0) as f64 / 1000.0;
        self.starts.replace(if lyrics.synced { lyrics.lines.iter().map(|line| seconds(line.start)).collect() } else { Vec::new() });
        self.active.set(None);
        self.scroller.vadjustment().set_value(0.0);
        self.bin.set_child(Some(&self.scroller));
        self.follow();
    }

    /// Highlights the line being sung and brings it to the middle.
    fn follow(&self) {
        let position = app().player.position();
        let active = self.starts.borrow().iter().rposition(|start| *start <= position);
        if self.starts.borrow().is_empty() || self.active.replace(active) == active {
            return;
        }
        let mut line = self.lines.first_child();
        let mut index = 0;
        while let Some(widget) = line {
            if Some(index) == active {
                widget.add_css_class("active");
                self.scroll_to(&widget);
            } else {
                widget.remove_css_class("active");
            }
            line = widget.next_sibling();
            index += 1;
        }
    }

    fn scroll_to(&self, line: &gtk::Widget) {
        let Some(bounds) = line.compute_bounds(&self.lines).filter(|bounds| bounds.height() > 0.0) else { return };
        let adjustment = self.scroller.vadjustment();
        let middle = f64::from(bounds.y() + bounds.height() / 2.0) - adjustment.page_size() / 2.0;
        let target = middle.clamp(0.0, (adjustment.upper() - adjustment.page_size()).max(0.0));
        let property = adw::PropertyAnimationTarget::new(&adjustment, "value");
        let animation = adw::TimedAnimation::new(&self.scroller, adjustment.value(), target, 400, property);
        animation.set_easing(adw::Easing::EaseInOutCubic);
        animation.play();
        if let Some(previous) = self.scroll.replace(Some(animation)) {
            previous.pause();
        }
    }
}
