# Dromedary for Linux

[Español](README.es.md)

A native music player for your [Navidrome](https://www.navidrome.org) server, with [Lidarr](https://lidarr.audio) to
add new music and [Audiobookshelf](https://www.audiobookshelf.org) for podcasts. Gapless playback, synced lyrics,
downloads and internet radio.

It's written in Rust with GTK 4, libadwaita and libmpv. It's made for [Omarchy](https://omarchy.org), and works on any
Linux with GTK 4.14 and libadwaita 1.5 or later. In English, Spanish, German and Dutch.

![Home](docs/home.png)

| Synced lyrics | Library | Lidarr |
| --- | --- | --- |
| ![Player with lyrics](docs/player.png) | ![Library](docs/library.png) | ![New music](docs/new.png) |

## Install

### Arch

The packages are signed. Tell pacman to trust their key, once:

```bash
curl -fsS https://raw.githubusercontent.com/luisrioja/dromedary-linux/main/packaging/dromedary.asc | sudo pacman-key --add -
```

```bash
sudo pacman-key --lsign-key 17051AE727ABC224EA9BF6E5120EA388860A9FC9
```

Then add the repository to `/etc/pacman.conf`:

```bash
sudo tee -a /etc/pacman.conf <<'EOF'

[dromedary]
SigLevel = Required
Server = https://github.com/luisrioja/dromedary-linux/releases/latest/download
EOF
```

And install the app. From now on it updates with the rest of the system:

```bash
sudo pacman -Syu dromedary
```

GitHub builds the packages from each version's code, and they're signed afterwards on the maintainer's computer, with a
key that isn't on GitHub. Pacman refuses anything signed with another key, or not signed.

### Omarchy

Tell pacman to trust the key of the packages, once:

```bash
curl -fsS https://raw.githubusercontent.com/luisrioja/dromedary-linux/main/packaging/dromedary.asc | sudo pacman-key --add -
```

```bash
sudo pacman-key --lsign-key 17051AE727ABC224EA9BF6E5120EA388860A9FC9
```

Then add the repository. Omarchy writes `/etc/pacman.conf` again when you change its channel, so use the hook it has for
this:

```bash
sudo tee -a /etc/pacman.d/custom-repos.conf <<'EOF'
[dromedary]
SigLevel = Required
Server = https://github.com/luisrioja/dromedary-linux/releases/latest/download
EOF
```

```bash
cp ~/.config/omarchy/hooks/pre-refresh-pacman.d/add-custom-repo{.sample,} && bash ~/.config/omarchy/hooks/pre-refresh-pacman.d/add-custom-repo
```

Omarchy stops `pacman -Syu`, so update with its own command and then install the app. From now on `omarchy update`
updates it too:

```bash
omarchy update
```

```bash
sudo pacman -S dromedary
```

### Any other distribution

For your user only and without root (`--uninstall` removes it):

```bash
./install.sh
```

It needs Rust 1.92 or later and the headers of GTK 4, libadwaita, libmpv and libsecret. If something is missing, the
script says which packages to install.

### From the code, as an Arch package

```bash
cd packaging/git && makepkg -si
```

`dromedary --demo` opens the app with Navidrome's public demo server, without touching your settings.

## Omarchy and Hyprland

- **Theme**: the app takes its colors from Omarchy's theme and changes with it at once. Settings → Theme also offers
  the system's, light or dark, with your own accent color.
- **Media keys**: they work without any setup, through MPRIS. So do the controls in the bar.
- **Key binding**: `SUPER + SHIFT + M` opens Spotify by default. To open Dromedary instead, in
  `~/.config/hypr/bindings.lua`:

  ```lua
  hl.unbind("SUPER + SHIFT + M")
  o.bind("SUPER + SHIFT + M", "Music", "omarchy-launch-or-focus com.luisrioja.Dromedary dromedary")
  ```

  With Hyprland's classic configuration (`.conf`):

  ```
  bindd = SUPER SHIFT, M, Music, exec, dromedary
  ```

## Terminal

The `dromedary` command controls everything too, for key bindings and bars. If the app isn't open, the commands that
play something start it without a window.

| Command | What it does |
| --- | --- |
| `dromedary` | Opens the window |
| `dromedary toggle` · `play` · `pause` | Plays or pauses; with nothing loaded, picks up where you left off |
| `dromedary next` · `previous` · `skip ±30` | Next or previous song, or jump some seconds |
| `dromedary volume 60` · `volume +5` | The app's volume |
| `dromedary shuffle` · `repeat` · `favorite` | Shuffle, repeat, star |
| `dromedary playlist "Desert" --shuffle` | Plays a playlist |
| `dromedary shuffle-library` | 100 random songs |
| `dromedary station "Radio 3"` | Plays a radio station |
| `dromedary open search` | Opens a screen: `nowplaying`, `home`, `new`, `downloads`, `radio`, `podcasts`, `library`, `search` |
| `dromedary continue [device]` | Carry on here with what plays on another of your devices |
| `dromedary control [device]` | Send the commands that follow to a connected device; without a name, to this computer again |
| `dromedary status` | What's playing, as JSON |

## Keyboard

| Key | Action |
| --- | --- |
| `Space` | Play or pause |
| `Ctrl` + `←` / `→` | Previous / next |
| `Ctrl` + `Alt` + `←` / `→` | −15 s / +30 s |
| `Ctrl` + `↑` / `↓` | Volume |
| `Ctrl` + `S` / `R` | Shuffle / repeat |
| `Ctrl` + `P` | Open or close the player |
| `Ctrl` + `1`…`5` | Home, New, Radio, Library, Search |
| `Ctrl` + `F` | Search |
| `Ctrl` + `B` | Sidebar |
| `Ctrl` + `,` | Settings |
| `F5` | Reload |
| `Ctrl` + `W` | Close the window; the music goes on |
| `Ctrl` + `Q` | Quit |

## Your other devices

Dromedary on another computer, an iPhone or a Mac, with the same Navidrome account, shows up here while it plays:
"Playing on iPhone", with a button to continue here, at the same second and with the same queue. The other one pauses by
itself a few seconds later. It works from anywhere, with no more accounts or servers than your Navidrome (a recent
version: checked with 0.66).

Anyone with an account on your Navidrome can see what you play and the name of the device. The name can be changed,
and the feature turned off, in Settings → Playback.

### On the same network

Dromedary finds your other devices by itself. Connect with each one once: both screens show the same number, and you accept
on both. From then on, choose it in the devices menu and the whole player shows and controls it: play, pause, skip, volume,
queue, podcasts and radio, also from the media keys and the terminal (`dromedary control iphone`, then `dromedary next`).
You can also send there what plays here, or bring it here.

- Connections are direct and encrypted, only between devices you have accepted. Nothing goes through anybody's server.
- An iPhone can be controlled while it plays, or with Dromedary on screen. Otherwise iOS puts it to sleep, and it leaves the
  list.
- Two computers whose firewalls refuse incoming connections, as Omarchy's does, can't reach each other. Open the port on one:

  ```bash
  sudo ufw allow from 192.168.0.0/16 to any port 47533 proto tcp
  ```

How it works, and what is planned next, is in [`docs/devices.md`](docs/devices.md).

## Podcast notifications

While it's open, the app tells you about new episodes of the shows whose bell is on. To be told with the app closed
too:

```bash
systemctl --user enable --now dromedary-podcasts.timer
```

## Where things are

- Settings: `~/.config/dromedary/config.toml`
- Passwords: in the system keyring (gnome-keyring, KWallet or KeePassXC). Without one, in
  `~/.local/share/dromedary/secrets.toml`, which only your user can read.
- Downloaded songs: `~/.local/share/dromedary/downloads`
- Cover art: `~/.cache/dromedary`, with a size limit

The app talks only to the servers you set up. It has no telemetry.

## Development

```bash
cargo run
```

```bash
cargo test
```

- `src/api/`: clients for Navidrome, Lidarr and Audiobookshelf.
- `src/player/`: libmpv, queue, lyrics and MPRIS.
- `src/app/`: state, favorites, downloads, session, theme and commands.
- `src/ui/`: window and screens. Lists and grids only build the rows in view.
- `docs/devices.md`: how the apps see and continue each other's music. `tests/fixtures/devices.json` and `link.json` have the cases that all
  of them have to pass.
- `i18n/strings.json`: the texts. The key is the Spanish text, and the tests fail if a translation is missing.
- `dev/make_library.py` makes a music library to test with a local Navidrome, and `dev/mock_servers.py` stands in for
  Lidarr and Audiobookshelf.

### Publishing a version

1. Change `version` in `Cargo.toml` and add the version to `data/com.luisrioja.Dromedary.metainfo.xml`.
2. Push a tag with the same number, such as `v1.1.0`.
3. When GitHub has finished, sign it with `packaging/sign.sh 1.1.0`. Until then it's a draft that nobody sees.

GitHub runs the tests, builds the package in a clean Arch and drafts the release, which is also the pacman repository. The key that signs
it is only on the maintainer's computer.

With the `AUR_SSH_KEY` secret it publishes to the AUR too. It holds the private half of a key pair made only for this;
the public half goes in the AUR account.

## License

[GPL-3.0 or later](LICENSE). The icons are from [Lucide](https://lucide.dev), under the
[ISC license](data/icons/LICENSE.lucide). The files in `packaging/aur` are under [0BSD](packaging/aur/LICENSE), as Arch
asks.
