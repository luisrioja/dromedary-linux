#!/usr/bin/env python3
"""Generates a music library to try the app with: tones with tags, covers and synced lyrics.

    dev/make_library.py FOLDER [ARTISTS]

Needs ffmpeg and ImageMagick. 40 artists make 2,000 songs.
"""
import colorsys
import concurrent.futures
import pathlib
import random
import subprocess
import sys

GENRES = ["Flamenco", "Rock", "Jazz", "Electrónica", "Folk", "Clásica", "Pop", "Metal", "Ambient", "Hip-Hop"]
FIRST = "Arena Duna Oasis Caravana Luna Sirocco Palmera Espejismo Beduino Zoco Camello Noche Sal Dátil Alba Horizonte".split()
LAST = "Azul Rojo Eléctrico Perdido Sonoro Lento Infinito Salvaje Dorado Nómada Eterno Mudo".split()


def run(*command):
    subprocess.run(command, check=True, stdout=subprocess.DEVNULL)


def album(root, artist, index, seed, base):
    random.seed(seed * 10 + index)
    title = f"{random.choice(FIRST)} {random.choice(LAST)}" + (f" {index}" if index > 1 else "")
    folder = root / artist / title
    folder.mkdir(parents=True, exist_ok=True)
    hue = random.random()
    colors = ["#%02x%02x%02x" % tuple(int(255 * c) for c in colorsys.hsv_to_rgb((hue + shift) % 1, .75, value)) for shift, value in ((0, .95), (.12, .45))]
    run("convert", "-size", "900x900", f"radial-gradient:{colors[0]}-{colors[1]}", "-fill", "rgba(255,255,255,.35)",
        "-draw", f"circle 450,450 450,{random.randint(80, 300)}", "-quality", "88", str(folder / "cover.jpg"))
    genre, year = random.choice(GENRES), random.randint(1968, 2026)
    for track in range(1, 11):
        name = f"{random.choice(FIRST)} de {random.choice(FIRST).lower()} {random.choice(LAST).lower()}"
        path = folder / f"{track:02} {name}.mp3"
        run("ffmpeg", "-loglevel", "error", "-y", "-i", str(random.choice(base)), "-c", "copy", "-id3v2_version", "3",
            "-metadata", f"title={name}", "-metadata", f"artist={artist}", "-metadata", f"album_artist={artist}", "-metadata", f"album={title}",
            "-metadata", f"track={track}/10", "-metadata", f"date={year}", "-metadata", f"genre={genre}", str(path))
        if track == 1:
            lines = [f"[00:{second:02}.00]Verso {second // 2 + 1}: el dromedario cruza la {random.choice(FIRST).lower()}" for second in range(0, 40, 2)]
            path.with_suffix(".lrc").write_text("\n".join(lines) + "\n")


def main():
    root, count = pathlib.Path(sys.argv[1]), int(sys.argv[2]) if len(sys.argv) > 2 else 8
    root.mkdir(parents=True, exist_ok=True)
    base = []
    for note in range(6):
        path = root.parent / f"tone-{note}.mp3"
        run("ffmpeg", "-loglevel", "error", "-y", "-f", "lavfi", "-i", f"sine=frequency={220 * 2 ** (note / 6)}:duration={40 + note * 7}", "-af", "volume=0.2", "-b:a", "64k", str(path))
        base.append(path)
    random.seed(1)
    names = sorted({f"{a} {b}" for a in ["Los", "Las", "El", "La", "DJ", "The"] for b in FIRST})
    artists = random.sample(names, count)
    with concurrent.futures.ThreadPoolExecutor(4) as pool:
        for job in [pool.submit(album, root, artist, index, seed, base) for seed, artist in enumerate(artists) for index in range(1, 6)]:
            job.result()


main()
