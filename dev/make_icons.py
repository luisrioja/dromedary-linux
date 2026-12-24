#!/usr/bin/env python3
"""Rebuilds data/icons from Lucide (ISC license): GTK recolors symbolic icons by filling
paths, so strokes are converted to outlines first.

    npm pack lucide-static && tar xzf lucide-static-*.tgz
    pip install picosvg && dev/make_icons.py package/icons
"""
import pathlib
import re
import sys

from picosvg.svg import SVG

# our name -> (lucide name, filled?)
ICONS = {
    "home": ("house", False), "new": ("layout-grid", True), "radio": ("radio", False),
    "library": ("library-big", False), "search": ("search", False),
    "play": ("play", True), "pause": ("pause", True), "stop": ("square", True),
    "next": ("fast-forward", True), "previous": ("rewind", True),
    "forward-30": ("rotate-cw", False), "back-15": ("rotate-ccw", False),
    "shuffle": ("shuffle", False), "repeat": ("repeat", False), "repeat-one": ("repeat-1", False),
    "star": ("star", False), "star-filled": ("star", True),
    "download": ("circle-arrow-down", False), "check": ("check", False), "check-circle": ("circle-check", False),
    "play-circle": ("circle-play", False), "clock": ("clock", False), "bookmark": ("bookmark", True),
    "bell": ("bell", False), "bell-filled": ("bell-ring", False), "microphone": ("mic-vocal", False),
    "podcast": ("podcast", False), "note": ("music", False), "playlist": ("list-music", False),
    "album": ("disc-3", False), "guitar": ("guitar", False), "queue": ("list", False),
    "lyrics": ("message-square-quote", False), "close-down": ("chevron-down", False), "go": ("chevron-right", False),
    "more": ("ellipsis", False), "pin": ("pin", False), "trash": ("trash-2", False),
    "speaker": ("volume-2", False), "warning": ("triangle-alert", False), "filter": ("list-filter", False),
    "server": ("server", False), "sidebar": ("panel-left", False), "settings": ("settings", False),
    "plus": ("plus", False), "up": ("arrow-up", False), "down": ("arrow-down", False),
    "offline": ("wifi-off", False), "output": ("speaker", False), "upgrade": ("circle-arrow-up", False),
    "waveform": ("audio-lines", False), "refresh": ("refresh-cw", False), "grip": ("grip-vertical", False),
    "sliders": ("sliders-horizontal", False),
}

source = pathlib.Path(sys.argv[1])
target = pathlib.Path(__file__).resolve().parent.parent / "data/icons"
# Lucide has no numbered skip icons, so write the seconds inside the arrows.
DIGITS = {
    "back-15": "M8.2 10.2L9.7 9.2V15M15.4 9.2H12.7L12.4 11.9Q13 11.4 13.8 11.4Q15.7 11.4 15.7 13.2Q15.7 15 13.8 15Q12.7 15 12.1 14.3",
    "forward-30": "M7.7 9.7Q8.3 9.2 9.2 9.2Q10.8 9.2 10.8 10.6Q10.8 12 9.2 12Q11 12 11 13.5Q11 15 9.2 15Q8.1 15 7.5 14.4M14.9 9.2Q16.6 9.2 16.6 12.1Q16.6 15 14.9 15Q13.2 15 13.2 12.1Q13.2 9.2 14.9 9.2Z",
}
target.mkdir(parents=True, exist_ok=True)
for name, (lucide, filled) in ICONS.items():
    svg = (source / f"{lucide}.svg").read_text()
    svg = re.sub(r"<!--.*?-->", "", svg, flags=re.S).replace("currentColor", "#000000")
    if filled:
        svg = svg.replace('fill="none"', 'fill="#000000"', 1)
    svg = re.sub(r'\s*class="[^"]*"', "", svg)
    if name in DIGITS:
        svg = svg.replace("</svg>", f'<path d="{DIGITS[name]}" stroke-width="1.4"/></svg>')
    flat = SVG.fromstring(svg.strip()).topicosvg().round_floats(2)
    paths = re.findall(r'\sd="([^"]+)"', flat.tostring())
    body = "".join(f'<path d="{d}"/>' for d in paths)
    (target / f"dromedary-{name}-symbolic.svg").write_text(
        f'<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 24 24">{body}</svg>\n')
print(len(ICONS), "icons")
