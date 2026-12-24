#!/usr/bin/env python3
"""Pretends to be Lidarr (port 8686, API key "clave") and Audiobookshelf (port 13378, user demo/demo).

    dev/mock_servers.py AUDIO.mp3 COVER.jpg

Downloads advance on their own, and grabbed or added music ends up in the queue. Writes go to stderr.
"""
import json
import pathlib
import re
import sys
import threading
import time
from datetime import datetime, timedelta, timezone
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, urlparse

AUDIO, COVER = pathlib.Path(sys.argv[1]).read_bytes(), pathlib.Path(sys.argv[2]).read_bytes()
START = time.time()


def ago(**delta):
    return (datetime.now(timezone.utc) - timedelta(**delta)).strftime("%Y-%m-%dT%H:%M:%SZ")


def quality(name, id):
    return {"quality": {"id": id, "name": name}}


IMAGES = [{"coverType": "cover", "url": "/cover.jpg?lastWrite=1"}, {"coverType": "poster", "url": "/cover.jpg"}]
ARTISTS = [{"id": 1 if n == 0 else 0, "artistName": name, "foreignArtistId": f"artist-{n}", "artistType": "Group", "genres": ["Rock", "Desierto"], "images": IMAGES,
            "overview": f"{name} mezclan guitarras del Sáhara con sintetizadores. " * 12} for n, name in enumerate(["Tinariwen del Sur", "Caravana Eléctrica", "Oasis Nocturno"])]
ALBUMS = [{"id": n + 1 if n < 8 else 0, "title": f"{kind} de prueba {n + 1}", "foreignAlbumId": f"album-{n}", "albumType": kind, "releaseDate": f"{2026 - n}-03-1{n % 9}T00:00:00Z",
           "images": IMAGES, "monitored": n % 3 != 2, "artist": ARTISTS[n % 3], "duration": 2400000 + n * 60000, "overview": "Un disco grabado en directo entre las dunas. " * 4,
           "statistics": {"totalTrackCount": 10, "percentOfTracks": 100 if n % 4 == 0 else 30 * (n % 3)},
           "releases": [{"title": "Edición estándar", "format": "CD", "trackCount": 10, "country": ["Spain"], "label": ["Duna Records"]},
                        {"title": "Vinilo", "format": "2xVinyl", "trackCount": 12, "country": ["Germany"], "label": ["Duna Records"]}]}
          for n, kind in enumerate(["Album", "Album", "EP", "Album", "Single", "Album", "Single", "Broadcast", "Album", "EP", "Raro", "Album"])]
QUEUE = [{"id": 1, "title": "Album.de.prueba.2-FLAC", "status": "downloading", "trackedDownloadStatus": "ok", "trackedDownloadState": "downloading", "size": 4e8, "speed": 4e6, "downloadClient": "qBittorrent", "quality": quality("FLAC", 6), "album": ALBUMS[1], "artist": ALBUMS[1]["artist"]},
         {"id": 2, "title": "EP.de.prueba.3-MP3", "status": "downloading", "trackedDownloadStatus": "ok", "trackedDownloadState": "downloading", "size": 9e7, "speed": 3e5, "downloadClient": "SABnzbd", "quality": quality("MP3-320", 4), "album": ALBUMS[2], "artist": ALBUMS[2]["artist"]},
         {"id": 3, "title": "Atascado", "status": "completed", "trackedDownloadStatus": "warning", "trackedDownloadState": "importPending", "size": 1e8, "speed": 1e9, "downloadClient": "qBittorrent", "quality": quality("MP3-V2", 3), "album": ALBUMS[3], "artist": ALBUMS[3]["artist"],
          "statusMessages": [{"title": "x", "messages": ["No files found are eligible for import"]}]}]
HISTORY = [{"id": n, "eventType": ["downloadImported", "grabbed", "downloadFailed", "trackFileImported", "trackFileRenamed"][n % 5], "date": ago(hours=n * 5), "sourceTitle": f"Origen {n}", "quality": quality("FLAC", 6), "album": ALBUMS[n % 8], "artist": ALBUMS[n % 8]["artist"]} for n in range(20)]
RELEASES = [{"guid": f"release-{n}", "title": f"Tinariwen del Sur - Album de prueba ({2000 + n}) [{q}] WEB-DUNA", "quality": quality(q, id), "size": 400000000 - n * 9000000, "seeders": n * 3, "leechers": n,
             "protocol": "usenet" if n % 4 == 3 else "torrent", "indexer": "Indexador", "indexerId": 1, "age": n * 3, "ageHours": n * 72.0, "approved": n % 5 != 4, "rejected": n % 5 == 4,
             "rejections": ["Quality profile does not allow this quality"] if n % 5 == 4 else [], "customFormatScore": n % 3} for n, (q, id) in enumerate([("FLAC", 6), ("FLAC 24bit", 7), ("MP3-320", 4), ("MP3-V0", 3), ("AAC-256", 9)] * 8)]
PROFILES = [{"id": n + 1, "name": name, "upgradeAllowed": n == 0, "items": [{"quality": {"id": 4, "name": "MP3-320"}, "items": [], "allowed": n > 0},
            {"name": "Lossless", "allowed": True, "items": [{"quality": {"id": 6, "name": "FLAC"}, "items": [], "allowed": True}, {"quality": {"id": 7, "name": "FLAC 24bit"}, "items": [], "allowed": True}]}]} for n, name in enumerate(["Lossless", "Cualquiera"])]


def podcast(n, detail=False):
    title = ["Historias del desierto", "Camellos y código", "Radio Oasis"][n]
    metadata = {"title": title, "author": "Equipo Duna", "description": "<p>Un podcast sobre <b>dunas</b> y caminos.</p>" * 6}
    episodes = [{"id": f"ep-{n}-{e}", "libraryItemId": f"pod-{n}", "title": f"{title}, episodio {12 - e}: una travesía bastante larga", "subtitle": "Hablamos de rutas & pozos", "description": "<p>Notas</p>",
                 "publishedAt": int((time.time() - (e * 3 + n) * 86400) * 1000), "duration": 1800 + e * 60, "audioFile": {"ino": "9", "duration": 1800}, "podcast": {"metadata": metadata}} for e in range(12)]
    return {"id": f"pod-{n}", "media": {"metadata": metadata, "episodes": episodes if detail else None}}


PROGRESS = {("pod-0", "ep-0-1"): {"currentTime": 600, "isFinished": False}, ("pod-1", "ep-1-0"): {"currentTime": 1800, "isFinished": True}}


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *_):
        pass

    def reply(self, value, status=200, kind="application/json"):
        data = value if isinstance(value, bytes) else json.dumps(value).encode()
        wanted = re.match(r"bytes=(\d+)-(\d*)", self.headers.get("Range", "")) if kind.startswith("audio") else None
        self.send_response(206 if wanted else status)
        if wanted:
            first, last = int(wanted[1]), int(wanted[2] or len(data) - 1)
            self.send_header("Content-Range", f"bytes {first}-{last}/{len(data)}")
            data = data[first:last + 1]
        self.send_header("Content-Type", kind)
        self.send_header("Accept-Ranges", "bytes")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        try:
            self.wfile.write(data)
        except (BrokenPipeError, ConnectionResetError):
            pass

    def handle_request(self):
        url = urlparse(self.path)
        query = {key: values[0] for key, values in parse_qs(url.query).items()}
        body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
        body = json.loads(body) if body else None
        if self.command != "GET":
            print(self.command, self.path, json.dumps(body, ensure_ascii=False)[:300], file=sys.stderr, flush=True)
        self.route(url.path, query, body)

    do_GET = do_POST = do_PUT = do_PATCH = do_DELETE = handle_request


class Lidarr(Handler):
    def route(self, path, query, body):
        if "clave" not in (self.headers.get("X-Api-Key"), query.get("apikey")):
            return self.reply({"error": "Unauthorized"}, 401)
        if path == "/cover.jpg":
            return self.reply(COVER, kind="image/jpeg")
        path = path.removeprefix("/api/v1/")
        term = query.get("term", "").removeprefix("lidarr:").lower()
        if path == "search":
            return self.reply([] if term == "nada" else [{"artist": artist} for artist in ARTISTS] + [{"album": album} for album in ALBUMS])
        if path == "artist/lookup":
            return self.reply([artist for artist in ARTISTS if artist["foreignArtistId"] == term])
        if path == "album/lookup":
            return self.reply([album for album in ALBUMS if term in (album["foreignAlbumId"], album["artist"]["artistName"].lower())])
        if path in ("artist", "album") and self.command == "POST":
            known = next(item for item in (ARTISTS if path == "artist" else ALBUMS) if item.get("foreignArtistId" if path == "artist" else "foreignAlbumId") == body.get("foreignArtistId" if path == "artist" else "foreignAlbumId"))
            known.update(id=100 + len(QUEUE), monitored=True)
            return self.reply(known, 201)
        if path == "album/monitor" or path == "command":
            return self.reply({}, 202)
        if path == "release" and self.command == "POST":
            QUEUE.append({**QUEUE[0], "id": len(QUEUE) + 10, "started": time.time(), "title": body["guid"]})
            return self.reply({})
        if path == "release":
            time.sleep(1.5)
            return self.reply(RELEASES)
        if path == "queue":
            records = []
            for item in QUEUE:
                left = max(0, item["size"] - (time.time() - item.get("started", START)) * item["speed"])
                records.append({**item, "sizeleft": left, "timeleft": time.strftime("%H:%M:%S", time.gmtime(left / item["speed"]))})
            return self.reply({"records": records})
        if path.startswith("queue/"):
            QUEUE[:] = [item for item in QUEUE if str(item["id"]) != path.split("/")[1]]
            return self.reply({})
        if re.fullmatch(r"album/\d+", path):
            return self.reply(next((album for album in ALBUMS if str(album["id"]) == path.split("/")[1]), {}))
        answers = {
            "system/status": {"version": "2"}, "artist": [ARTISTS[0]], "album": ALBUMS, "qualityprofile": PROFILES, "metadataprofile": [{"id": 1, "name": "Standard"}],
            "rootfolder": [{"path": "/music", "freeSpace": 512000000000, "defaultQualityProfileId": 2, "defaultMetadataProfileId": 1}], "history": {"records": HISTORY}, "wanted/missing": {"records": ALBUMS[3:9]},
        }
        self.reply(answers[path]) if path in answers else self.reply({"message": "NotFound"}, 404)


class Audiobookshelf(Handler):
    def route(self, path, query, body):
        if path == "/login":
            return self.reply({"user": {"token": "ficha"}}) if body == {"username": "demo", "password": "demo"} else self.reply({"error": "Unauthorized"}, 401)
        if "ficha" not in (self.headers.get("Authorization", "").removeprefix("Bearer "), query.get("token")):
            return self.reply({"error": "Unauthorized"}, 401)
        if path.endswith("/cover"):
            return self.reply(COVER, kind="image/jpeg")
        if "/file/" in path:
            return self.reply(AUDIO, kind="audio/mpeg")
        if path.startswith("/api/me/progress/"):
            podcast_id, episode = path.split("/")[4:6]
            PROGRESS[podcast_id, episode] = {**PROGRESS.get((podcast_id, episode), {}), **body}
            return self.reply({})
        if path.endswith("/recent-episodes"):
            episodes = [episode for n in range(3) for episode in podcast(n, True)["media"]["episodes"]]
            return self.reply({"episodes": sorted(episodes, key=lambda episode: -episode["publishedAt"])[:int(query["limit"])]})
        if path.startswith("/api/items/"):
            return self.reply(podcast(int(path[-1]), True))
        answers = {"/api/libraries": {"libraries": [{"id": "books", "mediaType": "book"}, {"id": "pods", "mediaType": "podcast"}]}, "/api/libraries/pods/items": {"results": [podcast(n) for n in range(3)]},
                   "/api/me": {"mediaProgress": [{"libraryItemId": key[0], "episodeId": key[1], **value} for key, value in PROGRESS.items()]}}
        self.reply(answers[path]) if path in answers else self.reply({"error": "NotFound"}, 404)


if __name__ == "__main__":
    threading.Thread(target=ThreadingHTTPServer(("127.0.0.1", 8686), Lidarr).serve_forever, daemon=True).start()
    ThreadingHTTPServer(("127.0.0.1", 13378), Audiobookshelf).serve_forever()
