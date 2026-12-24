//! Lists that only build the rows near the screen, however long they are.

use super::artwork::{self, Artwork, Shape};
use super::song_row::SongRow;
use super::{column, icon, row, text};
use crate::api::subsonic::Song;
use crate::app::app;
use adw::prelude::*;
use gtk::gio;
use gtk::glib::{self, BoxedAnyObject};
use gtk::subclass::prelude::*;
use std::cell::{OnceCell, RefCell};
use std::rc::Rc;

// MARK: Rows with artwork

mod imp {
    use super::*;

    pub struct Parts {
        pub artwork: Artwork,
        pub title: gtk::Label,
        pub subtitle: gtk::Label,
        pub trailing: gtk::Box,
    }

    #[derive(Default)]
    pub struct MediaRow {
        pub parts: OnceCell<Parts>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MediaRow {
        const NAME: &'static str = "DromedaryMediaRow";
        type Type = super::MediaRow;
        type ParentType = gtk::Box;
    }

    impl ObjectImpl for MediaRow {}
    impl WidgetImpl for MediaRow {}
    impl BoxImpl for MediaRow {}
}

glib::wrapper! {
    /// Artwork, two lines of text and room for something at the end.
    pub struct MediaRow(ObjectSubclass<imp::MediaRow>)
        @extends gtk::Box, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::Orientable;
}

impl MediaRow {
    pub fn new(size: i32, radius: f32, placeholder: &'static str) -> Self {
        let this: Self = glib::Object::builder().property("spacing", 12).build();
        this.add_css_class("media-row");
        let artwork = Artwork::new(Shape::Fixed(size), radius, placeholder);
        artwork.set_valign(gtk::Align::Center);
        artwork.set_visible(size > 0);
        let (title, subtitle) = (text("", &[]), text("", &["dim-label", "small"]));
        let texts = column(2);
        texts.set_valign(gtk::Align::Center);
        texts.set_hexpand(true);
        texts.append(&title);
        texts.append(&subtitle);
        let trailing = row(8);
        trailing.set_valign(gtk::Align::Center);
        this.append(&artwork);
        this.append(&texts);
        this.append(&trailing);
        let _ = this.imp().parts.set(imp::Parts { artwork, title, subtitle, trailing });
        this
    }

    fn parts(&self) -> &imp::Parts {
        self.imp().parts.get().expect("set in new")
    }

    pub fn set(&self, title: &str, subtitle: &str, url: Option<String>) {
        let parts = self.parts();
        parts.title.set_label(title);
        parts.subtitle.set_label(subtitle);
        parts.subtitle.set_visible(!subtitle.is_empty());
        parts.artwork.set_url(url);
    }

    pub fn trailing(&self) -> &gtk::Box {
        &self.parts().trailing
    }

    pub fn texts(&self) -> Option<gtk::Box> {
        self.parts().title.parent().and_downcast()
    }

    pub fn with(self, title: &str, subtitle: &str, url: Option<String>) -> Self {
        self.set(title, subtitle, url);
        self
    }

    pub fn with_chevron(self) -> Self {
        self.append(&icon("dromedary-go-symbolic", &["chevron"]));
        self
    }
}

/// A row that does something when clicked, for short lists that aren't virtualized.
pub fn clickable(child: &impl IsA<gtk::Widget>, action: impl Fn(&gtk::Button) + 'static) -> gtk::Button {
    let button = gtk::Button::builder().child(child).css_classes(["flat", "row-button"]).build();
    button.connect_clicked(action);
    button
}

// MARK: Generic virtualized list

pub struct List<T> {
    pub view: gtk::ListView,
    store: gio::ListStore,
    marker: std::marker::PhantomData<T>,
}

impl<T: 'static> List<T> {
    pub fn new<W: IsA<gtk::Widget>>(
        create: impl Fn() -> W + 'static,
        bind: impl Fn(&W, &T) + 'static,
        activate: impl Fn(&gtk::ListView, &T) + 'static,
    ) -> Self {
        let store = gio::ListStore::new::<BoxedAnyObject>();
        let factory = gtk::SignalListItemFactory::new();
        factory.connect_setup(move |_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().expect("list item");
            item.set_child(Some(&create()));
        });
        factory.connect_bind(move |_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().expect("list item");
            if let (Some(widget), Some(object)) = (item.child().and_downcast::<W>(), item.item().and_downcast::<BoxedAnyObject>()) {
                bind(&widget, &object.borrow::<T>());
            }
        });
        let view = view(&store, &factory);
        view.connect_activate(move |view, position| {
            if let Some(object) = view.model().and_then(|model| model.item(position)).and_downcast::<BoxedAnyObject>() {
                activate(view, &object.borrow::<T>());
            }
        });
        List { view, store, marker: std::marker::PhantomData }
    }

    pub fn set(&self, items: impl IntoIterator<Item = T>) {
        let objects: Vec<BoxedAnyObject> = items.into_iter().map(BoxedAnyObject::new).collect();
        self.store.splice(0, self.store.n_items(), &objects);
    }

    /// Replaces the contents touching only what changed, so the list keeps its scroll position.
    pub fn update(&self, items: Vec<T>, same: impl Fn(&T, &T) -> bool) {
        let old = self.store.n_items() as usize;
        let matches = |old: usize, new: &T| {
            let object = self.store.item(old as u32).and_downcast::<BoxedAnyObject>().expect("boxed");
            let result = same(&object.borrow::<T>(), new);
            result
        };
        let shortest = old.min(items.len());
        let start = (0..shortest).take_while(|&i| matches(i, &items[i])).count();
        let end = (0..shortest - start).take_while(|&i| matches(old - 1 - i, &items[items.len() - 1 - i])).count();
        let count = items.len() - start - end;
        let objects: Vec<BoxedAnyObject> = items.into_iter().skip(start).take(count).map(BoxedAnyObject::new).collect();
        if old - start - end > 0 || count > 0 {
            self.store.splice(start as u32, (old - start - end) as u32, &objects);
        }
    }
}

fn view(store: &gio::ListStore, factory: &gtk::SignalListItemFactory) -> gtk::ListView {
    let view = gtk::ListView::new(Some(gtk::NoSelection::new(Some(store.clone()))), Some(factory.clone()));
    view.set_single_click_activate(true);
    view.add_css_class("app-list");
    view
}

/// A list inside a scrolled window.
pub fn scrolled(view: &gtk::ListView) -> gtk::ScrolledWindow {
    let scroller = artwork::scroller(view, false);
    scroller.set_vexpand(true);
    scroller
}

// MARK: Songs

enum Row {
    Widget(gtk::Widget),
    Song(usize, Song),
}

/// Songs mixed with any other widgets: headers, footers, disc titles.
pub struct SongList {
    pub view: gtk::ListView,
    store: gio::ListStore,
    songs: Rc<RefCell<Vec<Song>>>,
}

impl SongList {
    /// Clicking a song plays the whole list from there.
    pub fn new(numbered: bool) -> Self {
        let songs: Rc<RefCell<Vec<Song>>> = Rc::default();
        let store = gio::ListStore::new::<BoxedAnyObject>();
        let factory = gtk::SignalListItemFactory::new();
        factory.connect_bind(move |_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().expect("list item");
            let Some(object) = item.item().and_downcast::<BoxedAnyObject>() else { return };
            let is_song = match &*object.borrow::<Row>() {
                Row::Widget(widget) => {
                    // It may still be the child of a row that is about to be recycled.
                    if widget.parent().is_some() {
                        widget.unparent();
                    }
                    item.set_child(Some(widget));
                    false
                }
                Row::Song(_, song) => {
                    let row = item.child().and_downcast::<SongRow>().unwrap_or_else(|| {
                        let row = SongRow::new(numbered);
                        item.set_child(Some(&row));
                        row
                    });
                    row.set_song(song);
                    true
                }
            };
            item.set_activatable(is_song);
            item.set_focusable(is_song);
        });
        let view = view(&store, &factory);
        view.connect_activate(glib::clone!(
            #[strong] songs,
            move |view, position| {
                if let Some(object) = view.model().and_then(|model| model.item(position)).and_downcast::<BoxedAnyObject>()
                    && let Row::Song(index, _) = &*object.borrow::<Row>()
                {
                    app().play(songs.borrow().iter(), *index, false);
                }
            }
        ));
        SongList { view, store, songs }
    }

    pub fn songs(&self) -> Rc<RefCell<Vec<Song>>> {
        self.songs.clone()
    }

    pub fn push(&self, widget: &impl IsA<gtk::Widget>) {
        self.store.append(&BoxedAnyObject::new(Row::Widget(widget.clone().upcast())));
    }

    pub fn push_songs(&self, songs: impl IntoIterator<Item = Song>) {
        let mut all = self.songs.borrow_mut();
        let rows: Vec<BoxedAnyObject> = songs
            .into_iter()
            .map(|song| {
                all.push(song.clone());
                BoxedAnyObject::new(Row::Song(all.len() - 1, song))
            })
            .collect();
        drop(all);
        self.store.extend_from_slice(&rows);
    }

    pub fn play(&self, shuffled: bool) {
        app().play(self.songs.borrow().iter(), 0, shuffled);
    }

    /// Calls back when a row this close to the end comes near the screen.
    pub fn on_near_end(&self, scroller: &gtk::ScrolledWindow, callback: impl Fn() + 'static) {
        let adjustment = scroller.vadjustment();
        let check = move |adjustment: &gtk::Adjustment| {
            if adjustment.upper() - adjustment.value() - adjustment.page_size() < adjustment.page_size() * 2.0 {
                callback();
            }
        };
        let check = Rc::new(check);
        adjustment.connect_value_changed(glib::clone!(#[strong] check, move |adjustment| check(adjustment)));
        adjustment.connect_changed(move |adjustment| check(adjustment));
    }
}
