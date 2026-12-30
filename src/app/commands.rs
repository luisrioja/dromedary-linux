//! What the terminal (`dromedary next`…), Hyprland binds and the launcher's actions can ask the player to do:
//! the Linux counterpart of the iOS widgets and Control Center buttons.

use super::{app, session, spawn};
use crate::core::background;
use crate::core::http::Error;
use crate::core::i18n::trf;
use crate::player::item::Source;
use crate::player::queue::Repeat;
use serde_json::json;

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// Bring the window up, optionally on a screen.
    Show(Option<Screen>),
    Toggle,
    Play,
    Pause,
    Next,
    Previous,
    Skip(f64),
    Volume(VolumeChange),
    Shuffle,
    Repeat,
    Favorite,
    /// Id or name.
    Playlist { name: String, shuffled: bool },
    Album(String),
    ShuffleLibrary,
    Station(Option<String>),
    /// Carry on with what plays on another device.
    Continue(Option<String>),
    /// Everything that follows is for another device, or for this one again.
    Control(Option<String>),
    Status,
    Quit,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum VolumeChange {
    Set(f64),
    By(f64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    NowPlaying,
    Home,
    New,
    Downloads,
    Radio,
    Podcasts,
    Library,
    Search,
}

pub const USAGE: &str = "\
Usage: dromedary [OPTIONS] [COMMAND]

Commands (they reach the running app, or start it in the background):
  toggle | play | pause     play/pause; with nothing loaded, resumes the last session
  next | previous           next/previous song (±30/15 s in podcasts)
  skip <±seconds>           jump within the current item
  volume <0-100|±n>         set or change the volume
  shuffle | repeat          toggle shuffle / cycle repeat
  favorite                  star or unstar the current song
  playlist <name|id>        play a playlist, by all or part of its name (add --shuffle to mix it)
  album <id>                play an album
  shuffle-library           100 random songs
  station [name|id]         play a radio station (default: the last one)
  continue [device]         carry on here with what plays on another of your devices
  control [device]          send the commands that follow to a connected device; without a name, to this computer
  open <screen>             nowplaying, home, new, downloads, radio, podcasts, library, search
  status                    what is playing, as JSON
  check-podcasts            look for new episodes, notify and exit (for the systemd timer)
  quit

Options:
  --demo                    try the app with Navidrome's public demo server
  -h, --help
  -V, --version";

impl Screen {
    fn parse(name: &str) -> Option<Screen> {
        Some(match name {
            "nowplaying" | "now-playing" => Screen::NowPlaying,
            "home" => Screen::Home,
            "new" => Screen::New,
            "downloads" => Screen::Downloads,
            "radio" => Screen::Radio,
            "podcasts" => Screen::Podcasts,
            "library" => Screen::Library,
            "search" => Screen::Search,
            _ => return None,
        })
    }
}

impl Command {
    pub fn parse(arguments: &[String]) -> Result<Command, String> {
        let shuffled = arguments.iter().any(|argument| argument == "--shuffle");
        let words: Vec<&str> = arguments.iter().map(String::as_str).filter(|word| *word != "--shuffle").collect();
        let Some((&name, rest)) = words.split_first() else { return Ok(Command::Show(None)) };
        let text = rest.join(" ");
        let required = || if text.is_empty() { Err(format!("{name}: missing argument")) } else { Ok(text.clone()) };
        let number = |text: &str| text.parse::<f64>().ok().filter(|n| n.is_finite()).ok_or_else(|| format!("{name}: not a number: {text}"));
        Ok(match name {
            "toggle" => Command::Toggle,
            "play" => Command::Play,
            "pause" => Command::Pause,
            "next" => Command::Next,
            "previous" => Command::Previous,
            "skip" => Command::Skip(number(&required()?)?),
            "volume" => {
                let text = required()?;
                let value = number(&text)?;
                Command::Volume(if text.starts_with(['+', '-']) { VolumeChange::By(value) } else { VolumeChange::Set(value) })
            }
            "shuffle" => Command::Shuffle,
            "repeat" => Command::Repeat,
            "favorite" => Command::Favorite,
            "playlist" => Command::Playlist { name: required()?, shuffled },
            "album" => Command::Album(required()?),
            "shuffle-library" => Command::ShuffleLibrary,
            "station" => Command::Station((!text.is_empty()).then_some(text)),
            "continue" => Command::Continue((!text.is_empty()).then_some(text)),
            "control" => Command::Control((!text.is_empty()).then_some(text)),
            "open" => Command::Show(Some(Screen::parse(&required()?).ok_or_else(|| format!("open: unknown screen: {text}"))?)),
            "status" => Command::Status,
            "quit" => Command::Quit,
            // dromedary://radio, for links from other apps.
            url if url.starts_with("dromedary://") => {
                Command::Show(Screen::parse(url["dromedary://".len()..].trim_end_matches('/')))
            }
            _ => return Err(format!("unknown command: {name}")),
        })
    }

    /// Everything but `Show`, `Status` and `Quit`, which belong to the application.
    pub fn run(self) {
        let player = &app().deck;
        let empty = player.current().is_none();
        match self {
            Command::Toggle | Command::Play | Command::Previous if empty => session::restore(0),
            Command::Next if empty => session::restore(1),
            Command::Toggle => player.toggle(),
            Command::Play => player.resume(),
            Command::Pause => player.pause(),
            Command::Next => player.forward(),
            Command::Previous => player.backward(),
            Command::Skip(seconds) => player.skip(seconds),
            Command::Volume(VolumeChange::Set(volume)) => player.set_volume(volume),
            Command::Volume(VolumeChange::By(change)) => player.set_volume(player.volume() + change),
            Command::Shuffle => player.toggle_shuffle(),
            Command::Repeat => player.cycle_repeat(),
            Command::Favorite => toggle_favorite(),
            Command::Playlist { name, shuffled } => load(async move { play_playlist(&name, shuffled).await }),
            Command::Album(id) => load(async move {
                let client = app().subsonic()?;
                let album = background(async move { client.album(&id).await }).await?;
                app().play(&album.songs, 0, false);
                Ok(())
            }),
            Command::ShuffleLibrary => load(async {
                let client = app().subsonic()?;
                let songs = background(async move { client.random_songs(100).await }).await?;
                app().play(&songs, 0, false);
                Ok(())
            }),
            Command::Station(name) => spawn(async move {
                app().wait_until_ready().await;
                play_station(name).await;
            }),
            Command::Continue(name) => spawn(async move {
                app().wait_until_ready().await;
                if !app().links.continue_from(name.as_deref()) {
                    app().devices.continue_from(name).await;
                }
            }),
            Command::Control(None) => app().deck.release(),
            Command::Control(Some(name)) => {
                if !app().links.control_named(&name) {
                    app().toast(&trf("%@ no está conectado", &[&name]));
                }
            }
            Command::Show(_) | Command::Status | Command::Quit => {}
        }
    }
}

fn load(work: impl Future<Output = Result<(), Error>> + 'static) {
    spawn(async move {
        app().wait_until_ready().await;
        if let Err(error) = work.await {
            eprintln!("dromedary: {error}");
            app().toast(&error.to_string());
        }
    });
}

pub fn toggle_favorite() {
    if let Some(item) = app().deck.current().filter(|item| item.source == Source::Song) {
        app().set_song_starred(item.id.clone(), !app().is_item_starred(&item));
    }
}

/// By id, by name, or by part of the name.
fn find<'a, T>(all: &'a [T], wanted: &str, id: impl Fn(&T) -> &str, name: impl Fn(&T) -> &str) -> Option<&'a T> {
    let lower = wanted.to_lowercase();
    all.iter()
        .find(|item| id(item) == wanted)
        .or_else(|| all.iter().find(|item| name(item).to_lowercase() == lower))
        .or_else(|| all.iter().find(|item| name(item).to_lowercase().contains(&lower)))
}

async fn play_playlist(name: &str, shuffled: bool) -> Result<(), Error> {
    let client = app().subsonic()?;
    let wanted = name.to_owned();
    let playlist = background(async move {
        let all = client.playlists().await?;
        let found = find(&all, &wanted, |playlist| &playlist.id, |playlist| &playlist.name);
        client.playlist(found.map_or(&*wanted, |playlist| &playlist.id)).await
    })
    .await?;
    app().play(&playlist.songs, 0, shuffled);
    Ok(())
}

/// By id or name; otherwise the last one played, or the first there is.
pub async fn play_station(name: Option<String>) {
    let Ok(client) = app().subsonic() else { return };
    match background(async move { client.stations().await }).await {
        Ok(stations) => {
            let last = app().state.borrow().last_station.clone();
            let chosen = match &name {
                Some(name) => find(&stations, name, |station| &station.id, |station| &station.name),
                None => stations.iter().find(|station| station.id == last).or(stations.first()),
            };
            match chosen {
                Some(station) => app().play_station(station),
                None => app().toast(crate::core::i18n::tr("Sin emisoras")),
            }
        }
        Err(error) => app().toast(&error.to_string()),
    }
}

pub fn status() -> String {
    let player = &app().deck;
    let repeat = match player.repeat() {
        Repeat::Off => "off",
        Repeat::All => "all",
        Repeat::One => "one",
    };
    let mut status = json!({
        "playing": player.is_playing(), "shuffle": player.shuffled(), "repeat": repeat,
        "volume": player.volume().round(), "position": player.position().round(), "duration": player.duration().round(),
        "up_next": player.up_next().len(),
    });
    if let Some((_, name)) = player.target() {
        status["device"] = json!(name);
    }
    let others: Vec<_> = app().links.shown().into_iter().filter(|other| other.open).map(|other| json!({ "name": other.name, "playing": other.playing, "what": other.what })).collect();
    if !others.is_empty() {
        status["connected"] = json!(others);
    }
    if let Some(item) = player.current() {
        status["source"] = json!(item.source);
        status["title"] = json!(item.title);
        status["artist"] = json!(item.subtitle);
        status["album"] = json!(item.album_title);
        status["favorite"] = json!(app().is_item_starred(&item));
    }
    status.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(line: &str) -> Result<Command, String> {
        Command::parse(&line.split_whitespace().map(str::to_owned).collect::<Vec<_>>())
    }

    #[test]
    fn parses_commands() {
        assert_eq!(parse(""), Ok(Command::Show(None)));
        assert_eq!(parse("skip -15"), Ok(Command::Skip(-15.0)));
        assert_eq!(parse("volume +5"), Ok(Command::Volume(VolumeChange::By(5.0))));
        assert_eq!(parse("volume 40"), Ok(Command::Volume(VolumeChange::Set(40.0))));
        assert_eq!(parse("playlist Para correr --shuffle"), Ok(Command::Playlist { name: "Para correr".into(), shuffled: true }));
        assert_eq!(parse("station"), Ok(Command::Station(None)));
        assert_eq!(parse("continue"), Ok(Command::Continue(None)));
        assert_eq!(parse("continue iPhone"), Ok(Command::Continue(Some("iPhone".into()))));
        assert_eq!(parse("dromedary://nowplaying"), Ok(Command::Show(Some(Screen::NowPlaying))));
        assert_eq!(parse("open podcasts"), Ok(Command::Show(Some(Screen::Podcasts))));
    }

    #[test]
    fn finds_by_id_name_or_part_of_it() {
        let all = [("1", "Rock del desierto"), ("2", "Rock"), ("rock", "Otra")];
        let find = |wanted| super::find(&all, wanted, |item| item.0, |item| item.1).map(|item| item.0);
        assert_eq!(find("rock"), Some("rock"));
        assert_eq!(find("ROCK"), Some("2"));
        assert_eq!(find("desierto"), Some("1"));
        assert_eq!(find("jazz"), None);
    }

    #[test]
    fn rejects_bad_input() {
        for line in ["skip", "skip mucho", "volume nan", "playlist", "open cocina", "bailar"] {
            assert!(parse(line).is_err(), "{line}");
        }
    }
}
