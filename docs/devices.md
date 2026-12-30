# Dromedary across devices

How the apps (Linux, iPhone, iPad, Mac, and later Apple TV, Android and Android TV) see each other, carry on
with each other's music and control each other. This is the contract: an app that follows it works with all the
others. The decisions that are easy to get wrong have test cases in
[`tests/fixtures/devices.json`](../tests/fixtures/devices.json), which every app runs.

- **No Dromedary accounts or servers.** Devices belong together when they use the same account of the same
  Navidrome. Nothing depends on anyone else's infrastructure.
- **No credentials between devices.** Only song ids and titles travel. Each device asks its own server for the audio.
- **A device that can't be reached isn't there.** Nothing shows devices that are asleep or closed.

| Phase | What it adds | Works | State |
|---|---|---|---|
| 1. See and continue | What plays on the others, and a button to carry on here | Anywhere | Linux and Apple |
| 2. Control | Play, pause, skip, volume and queue of another device | Same network | Design below |
| 3. Relay | The same as 2 | Anywhere | Design below |

## Phase 1: see and continue

Everything goes through Navidrome's Subsonic API. It needs the OpenSubsonic extensions `playbackReport` and
`indexBasedQueue`; ask `getOpenSubsonicExtensions` once per server, and without them keep the feature hidden and
go on announcing songs with `scrobble` (`submission=false`). Checked against Navidrome 0.66.

### Who a device is

Navidrome tells players apart by the client name (`c`) and the user agent. The calls about playback
(`reportPlayback`, `savePlayQueueByIndex`, `scrobble`) use this one, and the rest keep `Dromedary`:

    Dromedary: <name> #<id>

- `id`: six lowercase hexadecimal digits, random, created once per installation.
- `name`: what the user sees, at most 40 characters. The user can change it. Everyone with an account on the
  server can see it in "now playing", so the default must not contain a person's name: "iPhone", "Mac", the host name.

Send these calls one at a time and in order. Two at once from a device that the server doesn't know yet make it
register the device twice. And wait for the answer about the extensions before introducing the device: a first song
announced as plain `Dromedary` looks like one more device.

A name that doesn't match is another Subsonic app: show it as it comes. A device recognizes itself by `id`, not
by the whole name, because entries from before a rename or an update last for a while.

The feature can be turned off. Then the device neither announces itself by name nor looks at the others.
Never use it on Navidrome's public demo server, where everybody shares one account.

### Saying what plays

`reportPlayback` with `mediaType=song`, `mediaId`, `positionMs`, `playbackRate`, `ignoreScrobble=true` (the apps
count plays themselves) and `state`:

| When | `state` |
|---|---|
| A song starts, resumes, jumps, changes speed or goes on after waiting for data | `playing` |
| Paused | `paused` |
| Stopped, queue finished, app closed, or something that isn't a song starts | `stopped` |

No heartbeat: the server moves `positionMs` on by itself, and drops an entry some seconds after its song should
have ended. Wait a moment (0.5 s) before each report, so that skipping five songs sends one.

Only songs. Podcasts live in Audiobookshelf, which already remembers the position, and radio has nothing to
continue. Both arrive with phase 2.

### Saving the queue

`savePlayQueueByIndex` as a form POST (a long queue doesn't fit in a URL): the current song, up to 50 before it
and up to 500 after it, in playing order. Two seconds after the song or the queue changes, and **only while
playing**. Navidrome keeps one queue per account, so a device that has just been paused must not overwrite the
queue of the one that carries on.

### Seeing the others

`getNowPlaying`, keeping the entries of the same `username`, one per name, and leaving out one's own `id`. What
plays goes first. Navidrome keeps paused entries for a long time, so leave out those with `minutesAgo` over 30: that
device is asleep. Test cases: `others`. How often to look:

| Situation | Every | On a metered connection |
|---|---|---|
| The list of devices is open | 4 s | 4 s |
| The app is on screen | 6 s | 15 s |
| A song plays here, in the background | 10 s | 60 s |
| Otherwise | Never | Never |

### Continue here

1. Ask again for `getNowPlaying` and `getPlayQueueByIndex`: the position is only good fresh.
2. If `changedBy` is the device and its queue has the song, play the queue from there. The queue can be a song
   behind, so look for the song from `currentIndex` onwards, and then from the start. If not, play just the song.
3. Start at `positionMs`, and remember the device's `id` as the one it was continued from.

Test cases: `continue`.

### The other one pauses by itself

Phase 1 has no way to send orders, so a device works out that its music went on elsewhere. While playing, each
time it looks at the others, it pauses if one of them:

- is a Dromedary, and is playing the same song,
- at the same point, give or take 5 seconds,
- and isn't the device this one was continued from.

That last rule keeps both from pausing. Forget the device it was continued from as soon as it is seen not
playing, so the music can go back and forth. Test cases: `takeover`.

Other Subsonic apps don't do this: tell the user that it's still playing there.

## Phase 2: control on the same network (design)

One connection between two devices, over which either can control the other.

- **Discovery:** Bonjour/mDNS, service `_dromedary._tcp`, with `id`, `name` and protocol version `v` in the TXT record.
- **Transport:** WebSocket with JSON messages. Any device can listen and any can call. Both sides must accept
  either role: Omarchy's firewall refuses incoming connections, so there the computer has to be the one that calls.
- **Trust:** the first time, both screens show the same short code and the user accepts. That exchange leaves a
  key on each device, and later connections are encrypted with it and need no code. Being on the same network, or
  knowing the Navidrome user name, is never enough. Use an existing password-authenticated key exchange and an
  existing encrypted transport; don't invent one.
- **Messages:** `state` (the item, position and when it was measured, playing, rate, volume, shuffle, repeat), `queue`
  (entries with their own ids, since a song can be there twice), and orders: `play`, `pause`, `next`, `previous`,
  `seek`, `volume`, `shuffle`, `repeat`, `jump`, `remove`, `move`, `add`, `load`. Send the state when it changes, not
  on a timer. Ignore unknown messages and fields, so that versions can differ.
- **Items:** `source` (`song`, `podcast`, `radio`) and ids, never URLs, which carry credentials.
- With a connection open, "continue here" pauses the other one directly instead of waiting for it to notice.

What each system allows:

| | Can be controlled | Can control |
|---|---|---|
| iPhone, iPad | While it plays, or with the app on screen. iOS suspends it a little after pausing: it leaves the list | With the app on screen |
| Mac, Linux | While the app is open | Always |
| Apple TV, Android TV | With the app on screen, which is the usual | Always |
| Android | While it plays, with a media session service | Always |

First thing to check, on a real iPhone: that the connection survives with the screen locked while music plays.

## Phase 3: control from anywhere (design)

A small optional program next to Navidrome that forwards the messages of phase 2 between the devices of an
account. It keeps no accounts: a device signs in with a Subsonic token, which the program checks with its own
Navidrome (`ping`). Messages stay encrypted with the keys from pairing, so it can't read them.
