//! Every place the app can navigate to, and the frame each page shares.

use super::{detail, icon_button, library, lidarr, radio, window};
use crate::api::subsonic::AlbumList;
use crate::core::i18n::tr;
use adw::prelude::*;

#[derive(Clone)]
pub enum Route {
    Album(String),
    Artist(String),
    Playlist(String),
    Genre(String),
    Albums(String, AlbumList),
    Artists,
    Songs,
    Playlists,
    Genres,
    Downloads,
    Favorites,
    Podcast(String),
    LidarrArtist(Box<crate::api::lidarr::Artist>),
    LidarrAlbum(Box<crate::api::lidarr::Album>),
    /// Album id and title.
    InteractiveSearch(i64, String),
}

/// Pushes a page where the widget is, or in the current tab when it's not in one (the player).
pub fn open(from: &impl IsA<gtk::Widget>, route: Route) {
    let view = from.ancestor(adw::NavigationView::static_type()).and_downcast::<adw::NavigationView>();
    let Some(view) = view.or_else(window::current_navigation) else { return };
    let page = match route {
        Route::Album(id) => detail::album(id),
        Route::Artist(id) => detail::artist(id),
        Route::Playlist(id) => detail::playlist(id),
        Route::Genre(name) => detail::genre(name),
        Route::Albums(title, list) => detail::albums(&title, list),
        Route::Artists => library::artists(),
        Route::Songs => library::songs(),
        Route::Playlists => library::playlists(),
        Route::Genres => library::genres(),
        Route::Downloads => library::downloads(),
        Route::Favorites => library::favorites(),
        Route::Podcast(id) => radio::podcast(id),
        Route::LidarrArtist(artist) => lidarr::artist(*artist),
        Route::LidarrAlbum(album) => lidarr::album(*album),
        Route::InteractiveSearch(id, title) => lidarr::interactive_search(id, &title),
    };
    view.push(&page.page);
}

pub struct Page {
    pub page: adw::NavigationPage,
    pub header: adw::HeaderBar,
}

impl Page {
    /// The title sits at the start of the header, as on the Mac.
    pub fn new(title: &str, content: &impl IsA<gtk::Widget>) -> Page {
        let header = adw::HeaderBar::builder().show_title(false).build();
        let sidebar = icon_button("dromedary-sidebar-symbolic", tr("Barra lateral"));
        sidebar.set_action_name(Some("win.sidebar"));
        window::bind_sidebar_hidden(&sidebar);
        header.pack_start(&sidebar);
        let label = super::text(title, &["page-title"]);
        label.set_accessible_role(gtk::AccessibleRole::Heading);
        header.pack_start(&label);
        let toolbar = adw::ToolbarView::builder().content(content).build();
        toolbar.add_top_bar(&header);
        let page = adw::NavigationPage::builder().title(if title.is_empty() { " " } else { title }).child(&toolbar).build();
        page.bind_property("title", &label, "label").build();
        Page { page, header }
    }

    /// For the root page of each tab: refresh and settings, top right.
    pub fn with_root_buttons(self) -> Page {
        let settings = icon_button("dromedary-settings-symbolic", &format!("{} (Ctrl+,)", tr("Ajustes")));
        settings.connect_clicked(|_| super::settings::present());
        self.header.pack_end(&settings);
        let reload = icon_button("dromedary-refresh-symbolic", &format!("{} (F5)", tr("Actualizar")));
        reload.connect_clicked(|_| window::reload());
        self.header.pack_end(&reload);
        self.header.pack_end(&super::devices::button());
        self
    }
}

/// Sets the title of the page a widget is in, once its content has loaded.
pub fn set_title(widget: &impl IsA<gtk::Widget>, title: &str) {
    let page = widget.ancestor(adw::NavigationPage::static_type()).and_downcast::<adw::NavigationPage>();
    if let Some(page) = page {
        page.set_title(title);
    }
}

/// Makes a widget act as a link.
pub fn link(button: &gtk::Button, route: impl Fn() -> Route + 'static) {
    button.connect_clicked(move |button| open(button, route()));
}
