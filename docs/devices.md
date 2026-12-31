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
| 2. Control | Play, pause, skip, volume and queue of another device | Same network | In development |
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
and up to 500 after it, in playing order. Two seconds after the song or the queue changes **or the music goes on after
a pause**, since another device may have saved its own in the meantime, and **only while playing**. Navidrome keeps one queue per account, so a device that has just been paused must not overwrite the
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
2. If `changedBy` is the device and the song at `currentIndex` is the one it plays, play the queue from there.
3. If not, and it's a Dromedary that plays, its queue is probably about to be saved: do both steps again after 2.5 seconds.
   The queue can be a song behind, so look for the song from `currentIndex` onwards, and then from the start.
   This time any queue that has the song will do, **whoever saved it**: with a single queue per account, it's often the
   same list, saved by the device that carried on before. Only as a last resort, play just the song. Losing the rest of
   the list is the worst that can happen here, and it spreads: a list of one song becomes the account's queue.
4. Start at `positionMs`, and remember the device's `id` as the one it was continued from.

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

## Phase 2: control on the same network

One direct connection between two devices, over which either can control the other. Test cases and vectors:
[`tests/fixtures/link.json`](../tests/fixtures/link.json).

### Finding each other

Bonjour/mDNS, service `_dromedary._tcp`, only while the feature is on. TXT record: `v` (protocol version, `1`), `id`
(the one of phase 1), `name`, `kind` (`computer`, `phone`, `tablet` or `tv`) and `run`, which is different each time the
device starts to listen. The port is 47533 if it's free.

Everybody listens and everybody calls: whoever finds a device it has no connection with calls it, and again after 5,
10, 20, 40 and then every 60 seconds while it's announced; a new `run` or address means that it has woken up, so it's
called at once. Calling both ways matters: Omarchy's firewall refuses
incoming connections, so only the call from the computer gets through. If both calls succeed, the one made by the
device with the lower `id` stays and the other is closed. A connection from an earlier `run` of the same device is dead:
the new one always replaces it.

### The connection

TCP. Each frame is a 2-byte big-endian length and that many bytes of a
[Noise](https://noiseprotocol.org/noise.html) message, `Noise_XX_25519_ChaChaPoly_SHA256`, with `dromedary/1` as the
prologue and empty handshake payloads. The caller is the initiator. Each device has one static key, made once and
kept where the system keeps secrets; it never leaves the device.

After the handshake, each frame decrypts to one byte, `1` if the message ends in this frame and `0` if it goes on in
the next, followed by a piece of at most 16 KiB of a JSON object in UTF-8. A message can't exceed 1 MiB.

Plain TCP, and not WebSocket, because Noise already does what TLS would and there is no browser to please.

### Trust

Being on the same network, or knowing the Navidrome account, is never enough. Both send `hello` first:

    {"type":"hello","version":1,"id":"a1b2c3","name":"iPhone","kind":"phone","run":"1798…","paired":true}

`paired` says whether the sender already trusts the static key it's talking to. If both do, the connection is open.
Otherwise nothing but the pairing messages is accepted, and the list of devices offers to connect:

1. The device where the user asks sends `pair-request` with `commitment`: the hexadecimal SHA-256 of
   `dromedary-pair` followed by a random nonce of 32 bytes.
2. The other answers with `pair-nonce` and its own random `nonce`, in hexadecimal.
3. The first sends `pair-reveal` with its `nonce`. The other checks it against the commitment, and hangs up if it differs.
4. Both work out the same code: SHA-256 of `dromedary-code`, the Noise handshake hash, the first device's nonce and the
   second's; the first four bytes, big-endian, modulo 1 000 000; shown as `012 345`.
5. Both show it and ask whether the other screen shows the same. Each sends `pair-accept` when the user says yes. With
   both, each keeps the static key of the other, and the connection is open. `pair-reject` drops the request.
   A device whose app isn't on screen rejects on its own. If both ask at once, the one with the lower `id` is the first.

This is the numeric comparison of Bluetooth. The commitment is what keeps someone in the middle from trying keys until
the codes agree: they get one guess in a million, in front of the user. Don't shorten it. From then on the static keys
prove who is who, and no code is needed. Forgetting a device in the settings removes its key.

### What they say

When it opens, and then whenever something changes, each sends its own `state`, and `queue` if it changed:

    {"type":"state","entry":"17","item":{…},"playing":true,"buffering":false,"position":61.2,"duration":215,
     "rate":1,"volume":80,"shuffle":false,"repeat":"off"}
    {"type":"queue","entries":[{"entry":"18","item":{…}}],"previous":[{…}]}

- `position` is the one at the moment of sending; whoever receives it moves it on. `repeat` is `off`, `all` or `one`.
- `entry` names a place in the queue, since a song can be there twice. It only means something to its owner.
- `entries` is what comes after the current item, up to 500, and `previous` the items before it, in order, up to 50.
- Without anything loaded, `item` is missing.
- `item` has `source` (`song`, `podcast` or `radio`), `id` and `title`, and if known `subtitle`, `album`, `albumId`,
  `artistId`, `cover` (Navidrome's), `podcast` (the Audiobookshelf library item of an episode), `duration` and `starred`.
  Ids as the server gives them, and **never URLs, which carry credentials**: each device makes its own.

Orders, for the device that receives them:

| Order | Fields |
|---|---|
| `play`, `pause`, `next`, `previous` | |
| `seek` | `position` |
| `rate`, `volume` | `value` (volume, 0 to 100, is the app's own, not the system's) |
| `shuffle` | `on` |
| `repeat` | `mode` |
| `jump`, `remove` | `entry` |
| `move` | `entry`, `to`: the entry whose place it takes |
| `add` | `items`, `next`: `true` to play them next, `false` for the end of the queue |
| `load` | `items`, `start` (index), `shuffled`, `position`: replaces the queue and plays |

Nothing is answered: the next `state` shows the result. Ignore messages and fields you don't know, so that versions can
differ. Send `state` at least every 10 seconds (`ping` before the connection is open), and drop a connection that has
been silent for 25: that device has gone to sleep. `bye` announces that one is about to.

### Lock screens

A phone that controls another device goes to sleep when it's locked, and its connection with it. For the controls on its
lock screen, a piece of the app that outlives it (on iOS, an extension) may make a connection of its own, with the key of
the device, the `id` followed by `-remote`, and `remote` as its `kind`. Such a connection:

- only controls: it isn't shown as a device, and coexists with the one of the app,
- gets `state` but not `queue`,
- announces itself with the `id` of the device that it wants in `for`, in the TXT record, and the others leave it alone.

Checked on the same iPhone: iOS freezes the extension some 2 seconds after it has nothing to do, cuts its connections
without saying so, and sometimes closes it. It only wakes it up for an order. So the extension:

- connects when there's an order, and stays for some 20 seconds, asking the system for that time, before its `bye`. iOS may
  close it before, without a `bye`: it did 10 seconds after the first order, and started it again 5 seconds later,
- after having been frozen, starts again: a new listener, a new `run` and a new announcement. Getting there takes about a
  second, most of it for the announcement, since a firewall may only let the other device call. After almost 3 minutes
  asleep, the first order took 1.1 s and the next 21, some 35 ms each,
- checks that the connection is still there right after sending, and forgets the orders that a freeze has caught halfway,
- doesn't take a cut for a pause: the music goes on there. The song is brought up to date with the next order.

### In the interface

Choosing a device makes the whole player show it and control it, with a way back in sight. With a connection open:

- "Continue here" takes the item, the whole queue (also `previous`), the position and `repeat` from the connection, so it
  also works with podcasts and radio, and then sends `pause`.
- What plays here can be sent there, with `load` and then `repeat`, and is paused here. Send the previous items too.
- The device is listed for as long as the connection lasts, whatever phase 1 says about it.

Checked on an iPhone 14 with iOS 27: with the screen locked and music playing, the connection stays open and orders from a
Mac work. Nothing special is needed for it, only the background audio that a player already has.

On Apple systems the user has to allow the local network, and until then the listener and the browser say that they're
ready but nothing is announced or found. macOS may ask a second time, for the first call.

What each system allows:

| | Can be controlled | Can control |
|---|---|---|
| iPhone, iPad | While it plays, or with the app on screen. iOS suspends it a little after pausing: before that, it says `bye` | With the app on screen |
| Mac, Linux | While the app is open | Always |
| Apple TV, Android TV | With the app on screen, which is the usual | Always |
| Android | While it plays, with a media session service | Always |

## Phase 3: control from anywhere (design)

A small optional program next to Navidrome that forwards the messages of phase 2 between the devices of an
account. It keeps no accounts: a device signs in with a Subsonic token, which the program checks with its own
Navidrome (`ping`). Messages stay encrypted with the keys from pairing, so it can't read them.
