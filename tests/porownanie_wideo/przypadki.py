"""Przypadki porównania skryptów Wideografa na małych sztucznych plikach.

Każdy przypadek to (nazwa skryptu, argv bez nazwy skryptu, pliki w bieżącym katalogu, stdin).
Filmy i dźwięki powstają z ffmpeg (testsrc2, sine), najwyżej 5 s i 320x180, raz na bieg.
"""
from __future__ import annotations

import json
import os
import subprocess
import tempfile
from functools import lru_cache
from pathlib import Path


@lru_cache(maxsize=1)
def _film() -> bytes:
    with tempfile.TemporaryDirectory() as tmp:
        out = Path(tmp) / "film.mp4"
        subprocess.run(
            [
                "ffmpeg", "-nostdin", "-hide_banner", "-loglevel", "error", "-f", "lavfi",
                "-i", "testsrc2=size=320x180:rate=30:duration=2", "-f", "lavfi", "-i",
                "sine=frequency=440:sample_rate=48000:duration=2", "-c:v", "libx264", "-pix_fmt", "yuv420p",
                "-c:a", "aac", "-shortest", "-movflags", "+faststart", "-f", "mp4", str(out),
            ],
            check=True,
            capture_output=True,
        )
        return out.read_bytes()


@lru_cache(maxsize=1)
def _wav() -> bytes:
    r = subprocess.run(
        [
            "ffmpeg", "-nostdin", "-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i",
            "sine=frequency=440:sample_rate=48000:duration=2", "-c:a", "pcm_s16le", "-f", "wav", "pipe:1",
        ],
        check=True,
        capture_output=True,
    )
    return r.stdout


@lru_cache(maxsize=1)
def _mp3() -> bytes:
    r = subprocess.run(
        [
            "ffmpeg", "-nostdin", "-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i",
            "sine=frequency=440:sample_rate=24000:duration=0.4", "-ac", "1", "-c:a", "libmp3lame",
            "-b:a", "128k", "-f", "mp3", "pipe:1",
        ],
        check=True,
        capture_output=True,
    )
    return r.stdout


@lru_cache(maxsize=1)
def _png(kolor: str) -> bytes:
    r = subprocess.run(
        [
            "ffmpeg", "-nostdin", "-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i",
            f"color=c={kolor}:s=64x64:d=1", "-frames:v", "1", "-f", "image2pipe", "-vcodec", "png", "pipe:1",
        ],
        check=True,
        capture_output=True,
    )
    return r.stdout


def _tts_key(text: str, voice: str, rate: str = "+0%", volume: str = "+0%", pitch: str = "+0Hz") -> str:
    import hashlib
    h = hashlib.sha256()
    for it in ("tts-v1", text, voice, rate, volume, pitch):
        h.update(json.dumps(it, sort_keys=True, ensure_ascii=False, default=str).encode())
        h.update(b"\0")
    return h.hexdigest()[:20]


def _tts_cache(text: str, voice: str, rate: str = "+0%") -> dict[str, bytes]:
    key = _tts_key(text, voice, rate)
    meta = json.dumps({
        "duration": 0.4,
        "words": [
            {"start": 0.0, "end": 0.2, "text": "Cześć,", "podzial": False},
            {"start": 0.2, "end": 0.4, "text": "żółć!", "podzial": True},
        ],
        "text": text,
        "voice": voice,
        "czasy": "zdania",
    }, ensure_ascii=False).encode("utf-8")
    return {
        f"home/.cache/jarvo-wideo/lektor/{key}.mp3": _mp3(),
        f"home/.cache/jarvo-wideo/lektor/{key}.json": meta,
    }


HTML = """<!doctype html><html><head><script>
const tl = gsap.timeline({ paused: true });
window.__timelines["main"] = tl;
const TOTAL = 10.0;
</script></head><body>
<section data-start="0" data-duration="2" data-composition-id="x"></section>
<section data-start="5" data-duration="3"></section>
<audio data-duration="10.0"></audio>
</body></html>
"""

KOTWICE = json.dumps({"kotwice": [[0, 0], [5, 4], [10, 10]], "koniec": 12.5}).encode()
GRADE = json.dumps({"grade": {
    "cienie": [0.0, 0.01, 0.02], "swiatla": [1.05, 1.0, 0.95],
    "krzywe": {"master": [[0, 0.05], [0.5, 0.5], [1, 0.95]]},
    "odcienie": {"zielen": -20}, "gestosc": 8, "vibrance": 12,
}}).encode()
SRT = ("1\n00:00:00,200 --> 00:00:01,200\nDzień dobry wszystkim\n\n"
       "2\n00:00:01,300 --> 00:00:02,000\nTo krótki film\n").encode()
SLOWA = json.dumps([
    {"start": 0.2, "end": 0.8, "text": "Dzień"},
    {"start": 0.8, "end": 1.2, "text": "dobry"},
    {"start": 1.3, "end": 2.0, "text": "film"},
]).encode()
KONTROLA = json.dumps({
    "runda": 2,
    "osie": {o: 9 for o in ["hook", "telefon", "ruch", "roznorodnosc", "kompozycja", "marka", "dzwiek"]},
    "problemy": [],
}, ensure_ascii=False).encode()
KONTROLA_RUB = json.dumps({
    "runda": 3,
    "osie": {o: 9 for o in ["hook", "telefon", "ruch", "roznorodnosc", "kompozycja", "marka", "dzwiek"]},
    "problemy": [],
    "roznice": [{"os": "hook"}, {"os": "dzwiek"}, {"os": "blokujaca"}],
    "wynik": 72, "werdykt": "BLOCK",
}, ensure_ascii=False).encode()
PLAN_FILMU = json.dumps({
    "tytul": "Test", "formaty": ["9:16"],
    "lektor": {"glos": "pl-PL-Matcha-Meski", "plik": "lektor.wav"},
    "sceny": [
        {"tekst": "Dzień dobry wszystkim.", "ujecie": {"plik": "film.mp4"}},
        {"tekst": "To krótki film.", "ujecie": {"kolor": "#112233"}},
    ],
}, ensure_ascii=False).encode()
NARRACJA = "# Rozdział\nDzień dobry wszystkim.\n\nTo krótki film.\n".encode()
MOWA = json.dumps({
    "words": [[0.2, 0.5, "Dzień"], [0.5, 0.9, "dobry"], [1.0, 1.4, "film"]],
    "silences": [], "lines": [], "duration": 2.0,
}, ensure_ascii=False).encode()
PLAN_KLIPY = json.dumps({
    "zrodlo": "film.mp4",
    "rolki": [{"slug": "test", "tytul": "Krótki film", "segmenty": [{"od": 0.0, "do": 2.0}]}],
}, ensure_ascii=False).encode()
SLOWA_EDL = [
    [0.2, 0.5, "Dzień"], [0.5, 0.9, "dobry"], [1.0, 1.4, "To"], [1.4, 1.7, "krótki"], [1.7, 2.0, "film"],
]
CUES = json.dumps({
    "cues": [
        {"sfx": "pop", "t": 1.0},
        {"sfx": "thump", "t": 3.0, "vol": 0.5},
        {"sfx": "chime", "t": 4.0},
    ],
}, ensure_ascii=False).encode()
PROJEKT_TYPO = json.dumps({
    "version": 1, "format": "orig", "canvas": {"w": 320, "h": 180, "fps": 30},
    "clips": [{"id": "c1", "src": "film.mp4", "kind": "video", "in": 0, "out": 2, "speed": 1,
               "volume": 1, "muted": False, "fit": "contain"}],
    "texts": [], "audio": [],
    "typo": {
        "motyw": "czysty",
        "bloki": [
            {"id": "b01", "start": 0.2, "end": 0.98, "uklad": "skos", "x": 0.5, "y": 0.7, "w": 0.5,
             "rot": -5.9, "tilt": 0.0, "rozmiar": 1.0, "warstwa": "przod",
             "slowa": [{"t": 0, "k": 0.3, "tekst": "Dzień", "waga": 3, "linia": 0, "kolor": "#F2C94C", "plyta": True},
                       {"t": 0.3, "k": 0.7, "tekst": "dobry", "waga": 1, "linia": 1}],
             "wyjscie": "ciecie", "z": 0.65},
            {"id": "b02", "start": 1.0, "end": 1.98, "uklad": "kolumna", "x": 0.62, "y": 0.7, "w": 0.5,
             "rot": 0.0, "tilt": 0.0, "rozmiar": 1.0, "warstwa": "przod",
             "slowa": [{"t": 0, "k": 0.4, "tekst": "To", "waga": 0, "linia": 0},
                       {"t": 0.4, "k": 0.7, "tekst": "krótki", "waga": 1, "linia": 0},
                       {"t": 0.7, "k": 0.98, "tekst": "film", "waga": 2, "linia": 1, "kolor": "#B3122E"}],
             "wyjscie": "ciecie", "z": 0.75},
        ],
        "paleta": ["#F2C94C", "#B3122E"],
        "odstep": "tusz",
        "kamera": {"styl": "spokojna", "przyslona": 0.5, "ostrosc": "napis"},
    },
}, ensure_ascii=False).encode()
EDL = json.dumps({
    "v": 1, "zrodlo": "film.mp4", "dlugosc": 2.0, "fps": 30,
    "ustawienia": {"cisza": 0.5, "prog_db": -35.0, "zapas": [0.03, 0.2], "fade": 0.03, "duble": True, "wypelniacze": False},
    "slowa": SLOWA_EDL,
    "cisze": [[0.0, 0.2], [0.9, 1.0]],
    "decyzje": [{"id": 1, "rodzaj": "reczne", "slowa": [2, 2], "od": 0.9, "do": 1.0, "sek": 0.1,
                 "tekst": "To", "powod": "test", "aktywna": True}],
    "segmenty": [[0.0, 0.9], [1.0, 2.0]],
}, ensure_ascii=False).encode()
PROJEKT = json.dumps({
    "version": 1, "format": "orig", "canvas": {"w": 320, "h": 180, "fps": 30},
    "clips": [
        {"id": "c1", "src": "film.mp4", "kind": "video", "in": 0, "out": 2, "speed": 1,
         "volume": 1, "muted": False, "fit": "contain"},
        {"id": "c2", "src": "film.mp4", "kind": "video", "in": 0, "out": 2, "speed": 1,
         "volume": 1, "muted": False, "fit": "contain"},
    ],
    "texts": [], "audio": [],
}).encode()


INSP_VIDEOS = json.dumps([
    {"slug": "whiteboard-how-it-works", "author": "ala", "category": "explainer",
     "prompt": "A whiteboard explainer showing how it works: draw a diagram step by step, with kinetic type labels "
               "and arrows, then reveal the final answer. " * 2,
     "prompt_partial": False, "post_url": "https://x.com/ala/1", "tech_tags": ["canvas", "gsap"]},
    {"slug": "promo-product", "author": "bob", "category": "product",
     "prompt": "Product launch promo for a SaaS app with UI states, features and a landing page reveal, "
               "threejs 3d camera and shaders. " * 2,
     "prompt_partial": False, "post_url": "https://x.com/bob/2", "tech_tags": ["threejs"]},
    {"slug": "partial", "author": "cy", "category": "explainer",
     "prompt": "explainer partial", "prompt_partial": True, "post_url": "", "tech_tags": []},
    {"slug": "long-story", "author": "dee", "category": "stories",
     "prompt": "A short film story about characters in a Pixar style narrative, tale and protagonist. " * 100,
     "prompt_partial": False, "post_url": "https://x.com/dee/3", "tech_tags": []},
    {"slug": "charts-data", "author": "eve", "category": "other",
     "prompt": "An infographic dashboard with bar chart, graphs and statistics, data-driven reveal. " * 3,
     "prompt_partial": False, "post_url": "https://x.com/eve/4", "tech_tags": ["css"]},
], ensure_ascii=False)
INSP_AIM = json.dumps({"cases": [
    {"id": 7, "author": {"handle": "eve"}, "category": "知识讲解",
     "prompt": {"text": "How it works explainer with three.js 3d camera and shaders, whiteboard style. " * 3,
                "status": "original"},
     "source": {"url": "https://x.com/eve/7"}, "titleEn": "Explainer", "summaryEn": "Three.js explainer"},
    {"id": 8, "author": {"handle": "frank"}, "category": "产品宣传",
     "prompt": {"text": "Product promo app launch", "status": "edited"},
     "source": {"url": ""}},
]}, ensure_ascii=False)
INSP_ATH = (
    "label,source_url,primary_path,creator_disclosure\n"
    "Film A,https://x.com/a/1,one-shot,\"First try, then fix\"\n"
    "Film B,https://x.com/b/2,one-shot,Iterated\n"
    "Film C,https://x.com/c/3,storyboard,\"Long, \"\"quoted\"\" text\"\n"
)
INSP_CACHE = {
    "home/.cache/jarvo-wideo/inspiracje/videos-6cdcea6c01a8.json": INSP_VIDEOS.encode(),
    "home/.cache/jarvo-wideo/inspiracje/aim-dff7a79b9da3.json": INSP_AIM.encode(),
    "home/.cache/jarvo-wideo/inspiracje/athemeroy-f0728e6fd1e5.csv": INSP_ATH.encode(),
}

SPEC_GRAM = json.dumps({
    "grammar": "wykresy", "duration": 6, "fps": 30, "width": 1920, "height": 1080,
    "data": {"title": "Firma A wydaje na badania najwięcej", "unit": "nakłady na badania, mln zł",
             "source": "Źródło: dane przykładowe", "badge": "dane przykładowe",
             "chart": "bar", "upDown": "us", "decimals": 0,
             "series": [{"label": "A", "value": 120}, {"label": "B", "value": 86}]},
    "cues": [{"at": 0, "kind": "title"}, {"at": 1, "kind": "bar"},
             {"at": 3.5, "kind": "highlight", "data": {"index": 0}, "text": "najwięcej"}],
}, ensure_ascii=False).encode()
SPEC_GRAM_ZLE = json.dumps({
    "grammar": "nie-ma", "duration": -2, "fps": 0,
    "cues": [{"kind": "title"}, "zły cue", {"at": 9, "kind": "bar", "text": "中文"}],
    "data": {"title": "x" * 100, "series": [{"label": "A", "value": 5}]},
}, ensure_ascii=False).encode()
SPEC_GRAM_OS = json.dumps({
    "grammar": "historyjka", "od": 0, "do": 2.5, "fps": 30, "width": 320, "height": 180,
    "postac": {"skora": "#f0c", "linia": "#111", "wlosy": "#222", "koszulka": "#3af", "spodnie": "#333",
               "buty": "#444"},
    "data": {"title": "Test"},
    "cues": [{"slowo": "Dzień", "kind": "point", "text": "Poprosiłem AI", "sub": "Popraw!"},
             {"slowo": "film*", "nth": 1, "kind": "insert", "text": "40 plików",
              "data": {"hit": 1.2, "app": "Asystent"}},
             {"at": 2.0, "kind": "react"}],
}, ensure_ascii=False).encode()
OS_CZASU = json.dumps({
    "zdania": [{"slowa": [
        {"start": 0.2, "end": 0.5, "tekst": "Dzień"},
        {"start": 0.5, "end": 0.9, "tekst": "dobry"},
        {"start": 1.0, "end": 1.4, "tekst": "film"},
    ]}],
    "chwile": {"u1": 1.2, "r2": 2.0},
    "lektor": "lektor.wav",
}, ensure_ascii=False).encode()
ZS_CFG = json.dumps({
    "canvas": {"preset": "pion", "duration": 8, "fps": 30},
    "theme": {"preset": "jarvo-ciemny", "colors": {"ak": "#123456"}},
    "meta": {"title": "Test schematu"},
    "credit": {"text": "Źródło: dane przykładowe"},
    "machines": [{"id": "serwer", "label": "Serwer"}],
    "nodes": [{"id": "a", "label": "Serwer"}, {"id": "b", "label": "Klient"}],
    "edges": [{"from": "a", "to": "b"}],
}, ensure_ascii=False).encode()
ZS_CFG_BEZ = json.dumps({
    "canvas": {"preset": "nie-ma"},
    "theme": {"preset": "jarvo-jasny", "font": "\"Inter\", \"DejaVu Sans\", sans-serif", "colors": {"ak": "#000"}},
    "nodes": [{"id": "a", "label": "A"}],
}, ensure_ascii=False).encode()
ZS_TPL = (
    "<!doctype html><html><head><meta charset=\"utf-8\"><title>Test</title>\n"
    "<!--LIVE_CONFIG-->\n</head><body><div id=\"stage\"></div></body></html>\n"
).encode()
RYSO_INDEX = (
    "<!doctype html>\n<html><head><title>x</title></head><body><canvas id=\"c\"></canvas>\n"
    "<script type=\"module\">\nconst GLOS = null;   // czasy słów\nwindow.__ready = true;\n"
    "</script></body></html>\n"
).encode()
RYSO_OS = json.dumps({
    "zdania": [
        {"tekst": "Dzień dobry.", "start": 0.2, "koniec": 1.2, "ujecie": "u1",
         "slowa": [{"tekst": "Dzień", "start": 0.2, "koniec": 0.5},
                   {"tekst": "dobry.", "start": 0.5, "koniec": 1.2}]},
        {"tekst": "Krótki film.", "start": 1.3, "koniec": 2.0, "ujecie": "u2",
         "slowa": [{"tekst": "Krótki", "start": 1.3, "koniec": 1.6},
                   {"tekst": "film.", "start": 1.6, "koniec": 2.0}]},
    ],
    "lektor": "lektor.wav",
}, ensure_ascii=False).encode()
RYSO_SLOWA = json.dumps([
    {"start": 0.2, "end": 0.5, "text": "Dzień"},
    {"start": 0.5, "end": 0.9, "text": "dobry."},
    {"start": 1.0, "end": 1.4, "text": "Film"},
    {"start": 1.4, "end": 1.8, "text": "trwa"},
], ensure_ascii=False).encode()


def _png_rgb(w, h, px):
    import struct
    import zlib

    rows = b"".join(b"\x00" + b"".join(bytes(px(x, y)) for x in range(w)) for y in range(h))

    def chunk(t, d):
        return struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d) & 0xFFFFFFFF)

    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress(rows, 6))
        + chunk(b"IEND", b"")
    )


def _zielony_png():
    def px(x, y):
        if 20 <= x < 60 and 15 <= y < 45:
            return (200, 30, 30)
        if 80 <= x < 110 and 30 <= y < 70:
            return (30, 30, 200)
        if 60 <= x < 65 and 20 <= y < 25:
            return (90, 200, 90)
        return (0, 255, 0)

    return _png_rgb(120, 80, px)


def _bialy_png():
    def px(x, y):
        if 15 <= x < 45 and 10 <= y < 50:
            return (20, 20, 20)
        if 70 <= x < 100 and 15 <= y < 60:
            return (80, 40, 160)
        return (255, 255, 255)

    return _png_rgb(120, 70, px)


TTS_STUB = b'''#!/usr/bin/python3
import json, math, struct, sys, wave
plan = json.load(open(sys.argv[2], encoding="utf-8"))
out = []
for job in plan:
    with wave.open(job["wyjscie"], "wb") as w:
        w.setnchannels(1); w.setsampwidth(2); w.setframerate(24000)
        n = int(24000 * 0.6)
        w.writeframes(b"".join(struct.pack("<h", int(6000 * math.sin(2 * math.pi * 440 * i / 24000))) for i in range(n)))
    out.append({"zdania": [[0.0, 0.6, job["tekst"]]]})
print(json.dumps(out, ensure_ascii=False))
'''

STT_STUB = b'''#!/usr/bin/python3
import sys
srt = sys.argv[sys.argv.index("--srt") + 1]
nl = chr(10)
open(srt, "w", encoding="utf-8").write(
    "1" + nl + "00:00:00,000 --> 00:00:00,300" + nl + "Dzie" + chr(324) + "n" + nl + nl +
    "2" + nl + "00:00:00,300 --> 00:00:00,600" + nl + "dobry" + nl + nl)
'''

POMIAR_ZLY = json.dumps({
    "odcisk": "zly",
    "ustawienia": {"dlugosc": 1},
    "pokrycie": {"pelne": False, "tryb": "szybki", "hz": 4},
    "werdykt": {"ok": False, "bledy": 2},
}, ensure_ascii=False).encode()


def _digest(url):
    import hashlib
    return hashlib.sha256((json.dumps(url, sort_keys=True, ensure_ascii=False) + "\0").encode()).hexdigest()[:20]


STOCK_OV_URL = ("https://api.openverse.org/v1/audio/?q=whoosh&license=cc0,pdm&source=freesound"
                "&mature=false&page_size=20&page=1")
STOCK_OV_BY_URL = ("https://api.openverse.org/v1/audio/?q=whoosh&license=cc0,pdm,by&source=freesound"
                   "&mature=false&page_size=20&page=1")
STOCK_OV = json.dumps({"results": [
    {"id": "12345", "title": "Whoosh 1", "duration": 1200, "license": "cc0", "license_version": "1.0",
     "license_url": "https://creativecommons.org/publicdomain/zero/1.0/", "attribution": "Whoosh by Alice",
     "creator": "Alice", "creator_url": "https://freesound.org/people/Alice/",
     "foreign_landing_url": "https://freesound.org/people/Alice/sounds/12345/", "source": "freesound",
     "url": "https://cdn.freesound.org/previews/123/12345_1-hq.mp3",
     "tags": [{"name": "whoosh"}, {"name": "swoosh"}]},
    {"id": "67890", "title": "Long by", "duration": 2500, "license": "by", "license_version": "4.0",
     "license_url": "https://creativecommons.org/licenses/by/4.0/", "attribution": "Long by Bob",
     "creator": "Bob", "creator_url": "https://freesound.org/people/Bob/",
     "foreign_landing_url": "https://freesound.org/people/Bob/sounds/67890/", "source": "freesound",
     "url": "https://cdn.freesound.org/previews/678/67890_1-hq.mp3", "tags": []},
    {"id": "33333", "title": "Ambient", "duration": 30000, "license": "cc0", "license_version": "1.0",
     "license_url": "https://creativecommons.org/publicdomain/zero/1.0/", "attribution": "Ambient by Cy",
     "creator": "Cy", "creator_url": "https://freesound.org/people/Cy/",
     "foreign_landing_url": "https://freesound.org/people/Cy/sounds/33333/", "source": "freesound",
     "url": "https://cdn.freesound.org/previews/333/33333_1-hq.mp3", "tags": [{"name": "ambient"}]},
    {"id": "44444", "title": "Pdm", "duration": 5000, "license": "pdm", "license_version": "",
     "license_url": "https://creativecommons.org/publicdomain/mark/1.0/", "attribution": "Pdm by Dee",
     "creator": "Dee", "creator_url": "https://freesound.org/people/Dee/",
     "foreign_landing_url": "https://freesound.org/people/Dee/sounds/44444/", "source": "freesound",
     "url": "https://cdn.freesound.org/previews/444/44444_1-hq.mp3", "tags": []},
    {"id": "55555", "title": "NC", "duration": 1500, "license": "by-nc", "license_version": "4.0",
     "license_url": "", "attribution": "", "creator": "Eve", "creator_url": "",
     "foreign_landing_url": "https://freesound.org/people/Eve/sounds/55555/", "source": "freesound",
     "url": "https://cdn.freesound.org/previews/555/55555_1-hq.mp3", "tags": []},
], "page_count": 1}, ensure_ascii=False).encode()
STOCK_META = json.dumps({
    "id": "openverse:999", "zrodlo": "openverse", "typ": "dzwiek", "tytul": "Whoosh 1", "sek": 1.2,
    "autor": "Alice", "autor_url": "https://freesound.org/people/Alice/",
    "strona": "https://freesound.org/people/Alice/sounds/999/", "serwis": "freesound",
    "licencja_url": "https://creativecommons.org/publicdomain/zero/1.0/", "atrybucja": "Whoosh by Alice",
    "plik": "openverse-999.mp3", "licencja": "CC0 1.0 (domena publiczna): bez podpisu, także komercyjnie",
    "podpis_wymagany": False, "szczyt": 0.5, "sprawdzono": "2026-12-21",
}, ensure_ascii=False, indent=1).encode()
STOCK_META_BY = json.dumps({
    "id": "openverse:998", "zrodlo": "openverse", "typ": "dzwiek", "tytul": "Long by", "sek": 2.5,
    "autor": "Bob", "autor_url": "https://freesound.org/people/Bob/",
    "strona": "https://freesound.org/people/Bob/sounds/998/", "serwis": "freesound",
    "licencja_url": "https://creativecommons.org/licenses/by/4.0/", "atrybucja": "Long by Bob",
    "plik": "openverse-998.mp3",
    "licencja": "CC BY 4.0: także komercyjnie, podpis autora obowiązkowy (opis posta albo RAPORT/napisy końcowe)",
    "podpis_wymagany": True, "szczyt": None, "sprawdzono": "2026-12-21",
}, ensure_ascii=False, indent=1).encode()
STOCK_CACHE = {
    f"home/.cache/jarvo-wideo/stock/zapytania/{_digest(STOCK_OV_URL)}.json": STOCK_OV,
    f"home/.cache/jarvo-wideo/stock/zapytania/{_digest(STOCK_OV_BY_URL)}.json": STOCK_OV,
    "home/.cache/jarvo-wideo/stock/pliki/openverse-999.mp3": b"ID3fake-mp3-bytes",
    "home/.cache/jarvo-wideo/stock/pliki/openverse-999.json": STOCK_META,
    "home/.cache/jarvo-wideo/stock/pliki/openverse-998.mp3": b"ID3fake-mp3-bytes-2",
    "home/.cache/jarvo-wideo/stock/pliki/openverse-998.json": STOCK_META_BY,
}


def przypadki():
    yield ("narzedzia", [], {}, b"")
    yield ("narzedzia", ["sprawdz"], {}, b"")
    yield ("narzedzia", ["env", "motion"], {}, b"")
    yield ("narzedzia", ["env", "html"], {}, b"")
    yield ("narzedzia", ["uruchom", "motion", "--", "printf", "ok"], {}, b"")
    yield ("narzedzia", ["link", "projekt"], {}, b"")
    yield ("narzedzia", ["instaluj"], {}, b"")
    yield ("narzedzia", ["instaluj", "nie-ma"], {}, b"")
    yield ("narzedzia", ["nieznane"], {}, b"")
    yield ("narzedzia", ["kroje"], {}, b"")
    film = _film()
    yield ("kolor", ["pomiar", "film.mp4", "--bez-twarzy"], {"film.mp4": film}, b"")
    yield ("kolor", ["pomiar", "film.mp4"], {"film.mp4": film}, b"")
    yield ("kolor", ["auto", "film.mp4", "--bez-twarzy"], {"film.mp4": film}, b"")
    yield ("kolor", ["dopasuj", "film.mp4", "film.mp4", "--bez-twarzy"], {"film.mp4": film}, b"")
    yield ("kolor", ["look", "lista"], {}, b"")
    yield ("kolor", ["look", "analog"], {}, b"")
    yield ("kolor", ["look", "nie-ma"], {}, b"")
    yield ("kolor", ["naucz", "film.mp4", "--nazwa", "test", "--bez-twarzy", "-o", "out"], {"film.mp4": film}, b"")
    yield ("kolor", ["lut", "--grade", "g.json", "-o", "lut.cube"], {"g.json": GRADE}, b"")
    yield ("kolor", ["naloz", "film.mp4", "--grade", "g.json", "-o", "out.mp4"], {"film.mp4": film, "g.json": GRADE}, b"")
    yield ("napisy", ["film.mp4", "--srt", "in.srt"], {"film.mp4": film, "in.srt": SRT}, b"")
    yield ("napisy", ["film.mp4", "--slowa", "slowa.json"], {"film.mp4": film, "slowa.json": SLOWA}, b"")
    yield ("napisy", ["sprawdz", "in.srt"], {"in.srt": SRT}, b"")
    yield ("napisy", ["tlumaczenie", "in.srt", "tlum.txt"], {"in.srt": SRT, "tlum.txt": b"Good morning everyone\n\nIt is a short film\n"}, b"")
    proj = {"film.mp4": film, "film.edycja.json": PROJEKT}
    yield ("projekt", ["pokaz", "film.mp4"], proj, b"")
    yield ("projekt", ["pokaz", "film.mp4", "--json"], proj, b"")
    yield ("projekt", ["sprawdz", "film.mp4"], proj, b"")
    yield ("projekt", ["dodaj-tekst", "film.mp4", "Dzień dobry", "--start", "0.2", "--koniec", "1.5"], proj, b"")
    yield ("projekt", ["dodaj-klip", "film.mp4", "--od", "0", "--do", "1", "--pozycja", "0"], proj, b"")
    yield ("projekt", ["dodaj-audio", "dzwiek.wav", "--start", "0.5", "--glosnosc", "0.5"], {**proj, "dzwiek.wav": _wav()}, b"")
    yield ("projekt", ["dzwiek", "film.mp4", "c1", "--glosnosc", "0.5", "--wycisz"], proj, b"")
    yield ("projekt", ["sciszanie", "film.mp4", "--sila", "12"], proj, b"")
    yield ("projekt", ["napisy", "film.mp4", "--srt", "in.srt"], {**proj, "in.srt": SRT}, b"")
    yield ("projekt", ["napisy", "film.mp4", "--slowa", "slowa.json", "--karaoke"], {**proj, "slowa.json": SLOWA}, b"")
    yield ("projekt", ["kadr", "film.mp4", "c1", "--wypelnij", "--fx", "0.4", "--fy", "0.35", "--zoom", "1.15"], proj, b"")
    yield ("projekt", ["kolor", "film.mp4", "c1", "--look", "analog", "--sila", "0.5"], proj, b"")
    yield ("projekt", ["przejscie", "film.mp4", "c1", "--typ", "fade", "--dlugosc", "0.5"], proj, b"")
    yield ("projekt", ["tnij", "film.mp4", "c1", "--w", "1"], proj, b"")
    yield ("projekt", ["wytnij", "film.mp4", "--od", "0.5", "--do", "1.5"], proj, b"")
    yield ("projekt", ["usun", "film.mp4", "c2"], proj, b"")
    yield ("projekt", ["eksport-nle", "film.mp4", "--format", "fcpxml", "-o", "out.fcpxml"], proj, b"")
    yield ("projekt", ["z-kodu", "nowy.mp4", "--obraz", "film.mp4"], {"film.mp4": film}, b"")
    yield ("projekt", ["render", "film.mp4", "--out", "out.mp4"], {"film.mp4": film, "film.edycja.json": json.dumps({
        "version": 1, "format": "orig", "canvas": {"w": 320, "h": 180, "fps": 30},
        "clips": [{"id": "c1", "src": "film.mp4", "kind": "video", "in": 0, "out": 2, "speed": 1,
                   "volume": 1, "muted": False, "fit": "contain"}],
        "texts": [], "audio": [],
    }).encode()}, b"")
    yield ("film", ["sprawdz", "plan.json"], {"plan.json": PLAN_FILMU, "lektor.wav": _wav(), "film.mp4": film}, b"")
    yield ("film", ["sprawdz", "zly.json"], {"zly.json": b"{}"}, b"")
    yield ("film", ["sprawdz", "nie-ma.json"], {}, b"")
    yield ("film", ["narracja", "narracja.txt", "--sprawdz"], {"narracja.txt": NARRACJA}, b"")
    yield ("film", ["cache"], {}, b"")
    yield ("film", ["glosy"], {}, b"")
    yield ("klipy", ["sprawdz", "plan.json"], {"plan.json": PLAN_KLIPY, "film.mp4": film, "film.mowa.json": MOWA}, b"")
    yield ("klipy", ["sprawdz", "zly.json"], {"zly.json": b"{"}, b"")
    yield ("klipy", ["sprawdz", "nie-ma.json"], {}, b"")
    yield ("montaz", ["wytnij", "film.mp4", "-o", "out.mp4", "--zakresy", "0-1"], {"film.mp4": film}, b"")
    yield ("montaz", ["kadr", "film.mp4", "-o", "out.mp4", "--format", "9:16", "--x", "0.5"], {"film.mp4": film}, b"")
    yield ("montaz", ["cisza", "film.mp4", "-o", "out.mp4"], {"film.mp4": film}, b"")
    yield ("montaz", ["glosnosc", "film.mp4", "-o", "out.mp4", "--lufs", "-14"], {"film.mp4": film}, b"")
    yield ("montaz", ["glos", "film.mp4", "-o", "out.mp4", "--poziom", "lekki"], {"film.mp4": film}, b"")
    yield ("montaz", ["napraw", "film.mp4", "-o", "out.mp4", "--fps", "30"], {"film.mp4": film}, b"")
    yield ("montaz", ["zmniejsz", "film.mp4", "-o", "out.mp4", "--mbps", "0.5"], {"film.mp4": film}, b"")
    yield ("montaz", ["wytnij", "film.mp4", "-o", "out.mp4", "--zakresy", "1-0"], {"film.mp4": film}, b"")
    yield ("montaz", ["kadr", "nie-ma.mp4", "-o", "out.mp4"], {}, b"")
    yield ("ciecie", ["plan", "film.mp4", "--slowa", "slowa.json", "-o", "edl.json"],
           {"film.mp4": film, "slowa.json": json.dumps(SLOWA_EDL, ensure_ascii=False).encode()}, b"")
    yield ("ciecie", ["tekst", "edl.json"], {"edl.json": EDL}, b"")
    yield ("ciecie", ["usun", "edl.json", "--slowa", "2-3", "--powod", "test"], {"edl.json": EDL}, b"")
    yield ("ciecie", ["przywroc", "edl.json", "--decyzja", "1"], {"edl.json": EDL}, b"")
    yield ("ciecie", ["zloz", "edl.json", "-o", "out.mp4"], {"edl.json": EDL, "film.mp4": film}, b"")
    yield ("ciecie", ["projekt", "edl.json", "--film", "film.mp4"], {"edl.json": EDL, "film.mp4": film}, b"")
    yield ("ciecie", ["sprawdz", "edl.json", "--film", "film.mp4"], {"edl.json": EDL, "film.mp4": film}, b"")
    typos = {"film.mp4": film, "film.edycja.json": PROJEKT_TYPO}
    yield ("typografia", ["pokaz", "film.mp4"], typos, b"")
    yield ("typografia", ["pokaz", "film.mp4", "--json"], typos, b"")
    yield ("typografia", ["sprawdz", "film.mp4"], typos, b"")
    yield ("typografia", ["usun", "film.mp4"], typos, b"")
    yield ("typografia", ["kamera", "film.mp4", "--styl", "brak"], typos, b"")
    yield ("typografia", ["efekt", "film.mp4", "--blok", "b01", "--rodzaj", "brak"], typos, b"")
    yield ("typografia", ["plan", "film.mp4", "--bez-maski", "--motyw", "czysty", "--ziarno", "0"],
           {"film.mp4": film, "film.edycja.json": PROJEKT, "film.mowa.json": MOWA}, b"")
    yield ("maska", ["model"], {}, b"")
    yield ("qa_wideo", ["film.mp4"], {"film.mp4": film}, b"")
    yield ("qa_wideo", ["film.mp4", "--json"], {"film.mp4": film}, b"")
    yield ("qa_wideo", ["film.mp4", "--platforma", "reels", "--format", "9:16", "--lektor"], {"film.mp4": film}, b"")
    yield ("qa_wideo", ["film.mp4", "--ciecia", "0.5"], {"film.mp4": film}, b"")
    yield ("qa_wideo", ["film.mp4", "--arkusz", "arkusz.jpg"], {"film.mp4": film}, b"")
    yield ("qa_wideo", ["film.mp4", "--kontrola", "kontrola.json"], {"film.mp4": film}, b"")
    yield ("qa_wideo", ["nie-ma.mp4"], {}, b"")
    if os.environ.get("PROBA_WIDEO_MODEL"):
        yield ("twarze", ["model"], {}, b"")
        yield ("twarze", ["wykryj", "film.mp4", "--odcinki", "0-2"], {"film.mp4": film}, b"")
        yield ("twarze", ["ocen", "film.mp4", "--chwile", "0.5,1.0"], {"film.mp4": film}, b"")
    yield ("retime", ["--help"], {}, b"")
    yield ("retime", ["mapuj", "k.json", "1", "6", "-2"], {"k.json": KOTWICE}, b"")
    yield (
        "retime",
        ["index.v1.html", "--kotwice", "k.json", "-o", "index.html"],
        {"index.v1.html": HTML.encode(), "k.json": KOTWICE},
        b"",
    )
    yield (
        "retime",
        ["index.v1.html", "--kotwice", "k.json", "-o", "index.html", "--tempo-animacji", "0.5", "--zakladka", "0.25"],
        {"index.v1.html": HTML.encode(), "k.json": KOTWICE},
        b"",
    )
    zle = json.dumps({"kotwice": [[0, 0], [2, 1], [2, 3]], "koniec": 5}).encode()
    yield (
        "retime",
        ["index.v1.html", "--kotwice", "k.json", "-o", "index.html"],
        {"index.v1.html": HTML.encode(), "k.json": zle},
        b"",
    )
    yield ("retime", ["nie-ma.html", "--kotwice", "k.json", "-o", "x.html"], {"k.json": KOTWICE}, b"")
    yield (
        "retime",
        ["index.html", "--kotwice", "k.json", "-o", "out.html"],
        {"index.html": (HTML + "const ANCH = 1;").encode(), "k.json": KOTWICE},
        b"",
    )
    yield ("retime", [], {}, b"")
    yield ("retime", ["mapuj"], {}, b"")
    yield ("retime", ["--kotwice"], {}, b"")
    yield ("ruchy", ["sprawdz"], {}, b"")
    yield ("ruchy", ["kategorie"], {}, b"")
    yield ("ruchy", ["lista"], {}, b"")
    yield ("ruchy", ["lista", "--kategoria", "przejscie", "--rodzaj", "promo", "--energia", "srednia"], {}, b"")
    yield ("ruchy", ["lista", "--rodzaj", "logo", "--energia", "wysoka", "--szukaj", "cut"], {}, b"")
    yield ("ruchy", ["karta", "oh-live-grid-cold-open"], {}, b"")
    yield ("ruchy", ["karta", "nie-ma"], {}, b"")
    yield ("ruchy", ["losuj", "--rodzaj", "promo", "--sekundy", "12", "--ziarno", "41"], {}, b"")
    yield ("ruchy", ["losuj", "--rodzaj", "pion", "--energia", "spokojna", "--ziarno", "7"], {}, b"")
    yield ("ruchy", ["losuj", "--kategoria", "przejscie", "--ile", "3", "--rodzaj", "promo", "--ziarno", "99"], {}, b"")
    yield ("ruchy", ["losuj", "--rodzaj", "promo", "--ziarno", "5", "--format", "json", "--json", "ruchy.json"], {}, b"")
    yield ("ruchy", ["losuj", "--rodzaj", "promo", "--ziarno", "5", "--bez", "oh-live-grid-cold-open"], {}, b"")
    yield ("ruchy", ["losuj", "--rodzaj", "promo", "--energia", "wysoka", "--ziarno", "1"], {}, b"")
    yield ("ruchy", ["losuj", "--rodzaj", "promo", "--ziarno", "5", "--unikaj", "un.json"],
           {"un.json": b'{"ruchy": [{"id": "oh-live-grid-cold-open"}]}'}, b"")
    yield ("ruchy", ["losuj", "--kategoria", "nie-ma"], {}, b"")
    yield ("ruchy", ["losuj", "--ile", "0", "--ziarno", "1"], {}, b"")
    yield ("ruchy", ["losuj", "--rodzaj", "promo", "--energia", "wysoka", "--kategoria", "otwarcie"], {}, b"")
    yield ("rytm", ["film.mp4"], {"film.mp4": film}, b"")
    yield ("rytm", ["film.mp4", "--json", "rytm.json"], {"film.mp4": film}, b"")
    yield ("rytm", ["--szczyt", "film.mp4"], {"film.mp4": film}, b"")
    yield ("rytm", ["sprawdz", "film.mp4", "--ciecia", "0.5,1.0"], {"film.mp4": film}, b"")
    yield ("rytm", ["sprawdz", "film.mp4", "--ciecia", "0.5", "--json", "sprawdz.json"], {"film.mp4": film}, b"")
    yield ("krytyka", ["martwe", "film.mp4"], {"film.mp4": film}, b"")
    yield ("krytyka", ["puls", "film.mp4"], {"film.mp4": film}, b"")
    yield ("krytyka", ["tempo", "film.mp4"], {"film.mp4": film}, b"")
    yield ("krytyka", ["tempo", "film.mp4", "--mowa", "film.srt"], {"film.mp4": film, "film.srt": SRT}, b"")
    yield ("krytyka", ["petla", "film.mp4"], {"film.mp4": film}, b"")
    yield ("krytyka", ["telefon", "film.mp4"], {"film.mp4": film}, b"")
    yield ("krytyka", ["pasek", "film.mp4", "--t", "1.0", "--klatek", "6"], {"film.mp4": film}, b"")
    yield ("krytyka", ["ocena", "kontrola.json"], {"kontrola.json": KONTROLA}, b"")
    yield ("krytyka", ["ocena", "kontrola.json"], {"kontrola.json": KONTROLA_RUB}, b"")
    yield ("krytyka", ["ciecia", "film.mp4", "--czasy", "0.5", "--slowa", "mowa.json"],
           {"film.mp4": film, "mowa.json": MOWA}, b"")
    yield ("kadry", ["sceny", "film.mp4"], {"film.mp4": film}, b"")
    yield ("kadry", ["sceny", "film.mp4", "--json"], {"film.mp4": film}, b"")
    yield ("kadry", ["arkusz", "film.mp4", "-o", "arkusz.jpg"], {"film.mp4": film}, b"")
    yield ("kadry", ["wzor", "film.mp4", "--bez-ruchu", "-o", "wzor"], {"film.mp4": film}, b"")
    yield ("kadry", ["obejrzyj", "film.mp4", "--bez-mowy", "--bez-qa", "-o", "obejrzyj"], {"film.mp4": film}, b"")
    yield ("muzyka", ["przepisy"], {}, b"")
    yield ("muzyka", ["efekty"], {}, b"")
    yield ("muzyka", ["zrob", "-o", "x.wav", "--dlugosc", "5"], {}, b"")
    yield ("muzyka", ["zrob", "film.mp4", "-o", "x.wav", "--dlugosc", "2"], {"film.mp4": film}, b"")
    yield ("muzyka", ["zrob", "-o", "x.mp4", "--dlugosc", "5"], {}, b"")
    yield ("muzyka", ["zrob", "-o", "x.wav"], {}, b"")
    yield ("muzyka", ["zrob", "-o", "x.wav", "--dlugosc", "5", "--styl", "nie-ma"], {}, b"")
    yield ("muzyka", ["zrob", "-o", "x.wav", "--dlugosc", "5", "--przepis", "polka"], {}, b"")
    yield ("muzyka", ["zrob", "-o", "x.wav", "--dlugosc", "5", "--kulminacja", "7"], {}, b"")
    yield ("muzyka", ["zrob", "-o", "x.wav", "--dlugosc", "5", "--kulminacja", "2", "--koniec", "1.5"], {}, b"")
    yield ("muzyka", ["zrob", "-o", "x.wav", "--dlugosc", "5", "--cues", "cues.json"], {"cues.json": CUES}, b"")
    yield ("muzyka", ["zrob", "-o", "x.wav", "--dlugosc", "5", "--cues", "zly.json"], {"zly.json": b"{"}, b"")
    yield ("muzyka", ["zrob", "-o", "x.wav", "--dlugosc", "5", "--cues", "lista.json"], {"lista.json": b"[1]"}, b"")
    yield ("muzyka", ["zrob", "-o", "x.wav", "--dlugosc", "5", "--cues", "wpis.json"], {"wpis.json": b'[{"sfx": "pop"}]'}, b"")
    yield ("muzyka", ["zrob", "-o", "x.wav", "--dlugosc", "5", "--opcje", "zle"], {}, b"")
    yield ("muzyka", ["zrob", "-o", "x.wav", "--dlugosc", "5", "--opcje", '{"keys": "rhodes"}'], {}, b"")
    yield ("muzyka", ["zrob", "-o", "x.wav", "--dlugosc", "5", "--lektor", "nie-ma.wav"], {}, b"")
    yield ("muzyka", ["zrob", "-o", "x.wav", "--dlugosc", "5", "--lektor", "lektor.wav"], {"lektor.wav": _wav()}, b"")
    yield ("muzyka", ["zrob", "-o", "x.wav", "--dlugosc", "0", "--lektor", "lektor.wav"], {"lektor.wav": _wav()}, b"")
    yield ("muzyka", ["sprawdz", "x.wav"], {}, b"")
    yield ("inspiracje", ["--rodzaje"], {}, b"")
    yield ("inspiracje", ["explainer"], INSP_CACHE, b"")
    yield ("inspiracje", ["explainer", "--ile", "5"], INSP_CACHE, b"")
    yield ("inspiracje", ["explainer", "--tag", "threejs"], INSP_CACHE, b"")
    yield ("inspiracje", ["explainer", "--szukaj", "WHITEBOARD"], INSP_CACHE, b"")
    yield ("inspiracje", ["promo-produktu", "--ile", "2"], INSP_CACHE, b"")
    yield ("inspiracje", ["motion-graphics"], INSP_CACHE, b"")
    yield ("inspiracje", ["typografia"], INSP_CACHE, b"")
    yield ("inspiracje", ["scena-3d"], INSP_CACHE, b"")
    yield ("inspiracje", ["explainer"], {}, b"")
    yield ("inspiracje", ["--drogi"], {}, b"")
    yield ("inspiracje", ["--drogi", "--ile", "1"], INSP_CACHE, b"")
    yield ("inspiracje", ["--pelny", "aim-7"], INSP_CACHE, b"")
    yield ("inspiracje", ["--pelny", "whiteboard-how-it-works"], INSP_CACHE, b"")
    yield ("inspiracje", ["--pelny", "nie-ma"], INSP_CACHE, b"")
    yield ("inspiracje", [], INSP_CACHE, b"")
    yield ("inspiracje", ["nieznany-rodzaj"], INSP_CACHE, b"")
    yield ("inspiracje", ["ujecia"], {}, b"")
    yield ("gramatyka", ["lista"], {}, b"")
    yield ("gramatyka", ["lista", "--json"], {}, b"")
    yield ("gramatyka", ["szablon", "wykresy"], {}, b"")
    yield ("gramatyka", ["szablon", "wykresy", "--format", "9:16", "-o", "spec.json"], {}, b"")
    yield ("gramatyka", ["szablon", "t3_finance_chart", "-o", "s.json"], {}, b"")
    yield ("gramatyka", ["szablon", "nie-ma"], {}, b"")
    yield ("gramatyka", ["szablon", "wykresy", "-o", "jest.json"], {"jest.json": b"{}"}, b"")
    yield ("gramatyka", ["szablon", "wykresy", "-o", "jest.json", "--nadpisz"], {"jest.json": b"{}"}, b"")
    yield ("gramatyka", ["sprawdz", "spec.json"], {"spec.json": SPEC_GRAM}, b"")
    yield ("gramatyka", ["sprawdz", "zle.json"], {"zle.json": SPEC_GRAM_ZLE}, b"")
    yield ("gramatyka", ["sprawdz", "os.json", "--os", "os_czasu.json"],
           {"os.json": SPEC_GRAM_OS, "os_czasu.json": OS_CZASU, "lektor.wav": _wav()}, b"")
    yield ("gramatyka", ["sprawdz", "os.json"],
           {"os.json": SPEC_GRAM_OS, "os_czasu.json": OS_CZASU, "lektor.wav": _wav()}, b"")
    yield ("gramatyka", ["sprawdz", "brak.json"], {}, b"")
    yield ("gramatyka", ["sprawdz", "zly.json"], {"zly.json": b"{nie json"}, b"")
    yield ("gramatyka", ["strona", "spec.json"], {"spec.json": SPEC_GRAM}, b"")
    yield ("gramatyka", ["strona", "os.json"],
           {"os.json": SPEC_GRAM_OS, "os_czasu.json": OS_CZASU, "lektor.wav": _wav()}, b"")
    yield ("gramatyka", ["render", "spec.json"], {"spec.json": SPEC_GRAM}, b"")
    yield ("gramatyka", ["render", "spec.json", "--alfa", "-o", "klip.mp4"], {"spec.json": SPEC_GRAM}, b"")
    yield ("gramatyka", ["wzor", "prowadzacy"], {}, b"")
    yield ("gramatyka", ["wzor", "nie-ma"], {}, b"")
    yield ("zywy_schemat", ["formaty"], {}, b"")
    yield ("zywy_schemat", ["strona", "cfg.json", "--szablon", "tpl.html", "-o", "out.html"],
           {"cfg.json": ZS_CFG, "tpl.html": ZS_TPL}, b"")
    yield ("zywy_schemat", ["strona", "cfg.json", "--szablon", "tpl.html", "-o", "out.html"],
           {"cfg.json": ZS_CFG_BEZ, "tpl.html": ZS_TPL}, b"")
    yield ("zywy_schemat", ["strona", "cfg.json", "--szablon", "tpl.html"],
           {"cfg.json": ZS_CFG, "tpl.html": ZS_TPL}, b"")
    yield ("zywy_schemat", ["strona", "cfg.json", "--szablon", "tpl.html", "-o", "out.html"],
           {"cfg.json": ZS_CFG, "tpl.html": b"<html><body>bez znacznika</body></html>"}, b"")
    yield ("zywy_schemat", ["strona", "zly.json", "--szablon", "tpl.html"],
           {"zly.json": b"{nie json", "tpl.html": ZS_TPL}, b"")
    yield ("zywy_schemat", ["strona", "brak.json", "--szablon", "tpl.html"], {"tpl.html": ZS_TPL}, b"")
    yield ("zywy_schemat", ["strona", "cfg.json"], {"cfg.json": ZS_CFG}, b"")
    yield ("voxel", ["sceny"], {}, b"")
    yield ("voxel", ["sceny", "--"], {}, b"")
    yield ("voxel", ["film", "lighthouse", "-o", "out.mp4", "--surowy", "brak.mp4"], {}, b"")
    yield ("pracownia", ["klatki", "brak.json", "--arkusz", "a.jpg"], {}, b"")
    yield ("pracownia", ["film", "brak.json", "-o", "out.mp4"], {}, b"")
    yield ("pracownia", ["klatki", "obraz.json", "--arkusz", "a.jpg", "--"], {}, b"")
    yield ("rysowany", ["style"], {}, b"")
    yield ("rysowany", ["style", "--json"], {}, b"")
    yield ("rysowany", ["nowy", "out/wideo/src/film", "--styl", "chalk"], {}, b"")
    yield ("rysowany", ["nowy", "out/pion", "--styl", "notebook", "--pion", "--tytul", "Tytuł <test>"], {}, b"")
    yield ("rysowany", ["nowy", "out/film3"], {}, b"")
    yield ("rysowany", ["nowy", "out/zle", "--styl", "nie-ma"], {}, b"")
    yield ("rysowany", ["nowy", "jest", "--styl", "paper"], {"jest/index.html": b"{}"}, b"")
    yield ("rysowany", ["nowy", "jest", "--styl", "paper", "--nadpisz"], {"jest/index.html": b"{}"}, b"")
    yield ("rysowany", ["glos", "film", "os_czasu.json"],
           {"film/index.html": RYSO_INDEX, "os_czasu.json": RYSO_OS, "lektor.wav": _wav(),
            "lektor.slowa.json": b'[{"start": 0.2, "podzial": true}]'}, b"")
    yield ("rysowany", ["glos", "film", "slowa.json", "--lektor", "lektor.wav"],
           {"film/index.html": RYSO_INDEX, "slowa.json": RYSO_SLOWA, "lektor.wav": _wav()}, b"")
    yield ("rysowany", ["glos", "brak", "os_czasu.json"], {"os_czasu.json": RYSO_OS}, b"")
    yield ("rysowany", ["glos", "film", "os_czasu.json"], {"film/index.html": RYSO_INDEX, "os_czasu.json": RYSO_OS}, b"")
    yield ("rysowany", ["glos", "film", "puste.json"],
           {"film/index.html": RYSO_INDEX, "puste.json": b"[]"}, b"")
    yield ("rysowany", ["sprawdz", "brak"], {}, b"")
    yield ("rysowany", ["film", "brak", "-o", "x.mp4"], {}, b"")
    yield ("rysowany", ["wzor", "nie-ma"], {}, b"")
    yield ("rysowany", ["nowy", "x", "--styl", "chalk", "--"], {}, b"")

    # malarz
    yield ("malarz", ["style"], {}, b"")
    yield ("malarz", ["style", "--json"], {}, b"")
    yield ("malarz", ["style", "--szukaj", "noc"], {}, b"")
    yield ("malarz", ["style", "--szukaj", "nie-ma-takiego"], {}, b"")
    yield ("malarz", ["wzor", "nie-ma"], {}, b"")
    yield ("malarz", ["wzor", "09_postimp"], {}, b"")
    yield ("malarz", ["galeria", "--t", "5"], {}, b"")
    yield ("malarz", ["nowy", "out/film", "--styl", "09_postimp"], {}, b"")
    yield ("malarz", ["nowy", "out/film", "--styl", "09_postimp,09_postimp"], {}, b"")
    yield ("malarz", ["nowy", "out/film", "--styl", "nie-ma"], {}, b"")
    yield ("malarz", ["nowy", "out/film", "--styl", "09_postimp", "--osemki", "0"], {}, b"")
    yield ("malarz", ["wytnij", "brak.png", "-o", "out"], {}, b"")
    yield ("malarz", ["potnij", "brak.png", "-o", "x"], {}, b"")
    yield ("malarz", ["wytnij", "arkusz.png", "-o", "sprites"], {"arkusz.png": _zielony_png()}, b"")
    yield ("malarz", ["wytnij", "arkusz.png", "-o", "sprites", "--soft", "20", "--hard", "90", "--pad", "2"],
           {"arkusz.png": _zielony_png()}, b"")
    yield ("malarz", ["potnij", "arkusz.png", "-o", "klatki/chod"], {"arkusz.png": _zielony_png()}, b"")
    yield ("malarz", ["potnij", "arkusz.png", "-o", "klatki/chod", "--pick", "1"], {"arkusz.png": _zielony_png()}, b"")
    yield ("malarz", ["potnij", "papier.png", "-o", "klatki/poza", "--white"], {"papier.png": _bialy_png()}, b"")

    # stock (bez kluczy API: sprawdzenie komunikatów, bez sieci)
    yield ("stock", ["szukaj", "coffee beans"], {}, b"")
    yield ("stock", ["szukaj", "coffee", "--typ", "zdjecie", "--format", "1:1", "--json"], {}, b"")
    yield ("stock", ["szukaj", "whoosh", "--typ", "dzwiek", "--rodzaj", "tlo", "--licencja", "by"], {}, b"")
    yield ("stock", ["szukaj", "whoosh", "--typ", "dzwiek", "--ile", "3", "--json"], {}, b"")
    yield ("stock", ["pobierz", "zly:1"], {}, b"")
    yield ("stock", ["pobierz", "pexels:123"], {}, b"")
    yield ("stock", ["pobierz", "openverse:zly!"], {}, b"")
    yield ("stock", ["pobierz", "openverse:abc123", "--typ", "dzwiek"], {}, b"")

    # assety (bez przeglądarki: walidacja przed startem)
    yield ("assety", ["http://127.0.0.1:1/", "--wycinki", "cta=.btn"], {}, b"")
    yield ("assety", ["http://127.0.0.1:1/", "--wycinki", "zły wycinek=.x"], {}, b"")
    yield ("assety", ["http://127.0.0.1:1/", "--wycinki", "zły wycinek=.x", "--film"], {}, b"")
    yield ("assety", ["http://127.0.0.1:1/"], {}, b"")
    yield ("assety", ["http://127.0.0.1:1/", "--film"], {}, b"")

    # html_wideo (ścieżki bez przeglądarki: aktualny i błędy przed startem)
    yield ("html_wideo", ["aktualny", "index.html", "--raport", "pomiar.json"],
           {"index.html": HTML.encode()}, b"")
    yield ("html_wideo", ["aktualny", "index.html", "--raport", "pomiar.json"],
           {"index.html": HTML.encode(), "pomiar.json": POMIAR_ZLY}, b"")
    yield ("html_wideo", ["klatki", "index.html", "--czasy", "0,1", "--out", "k"],
           {"index.html": HTML.encode()}, b"")
    yield ("html_wideo", ["klatki", "index.html", "--czasy", "zle", "--out", "k"],
           {"index.html": HTML.encode()}, b"")
    yield ("html_wideo", ["wideo", "index.html", "--dlugosc", "1", "-o", "x.mp4"],
           {"index.html": HTML.encode()}, b"")
    yield ("html_wideo", ["pomiar", "index.html", "--dlugosc", "1"], {"index.html": HTML.encode()}, b"")
    yield ("html_wideo", ["pomiar", "http://127.0.0.1:1/", "--dlugosc", "1"], {}, b"")
    yield ("html_wideo", ["lottie", "brak.json"], {}, b"")

    # lektor_linie (atrapa jarvo-tts; bez jarvo-stt nie ma cache z czasem pliku)
    LINIE = json.dumps([
        {"id": "l01", "text": "Dzień dobry", "speed": 0.95},
        {"id": "l02", "text": "Krótki film", "glos": "pl-PL-Matcha-Damski"},
    ], ensure_ascii=False).encode()
    lektor_pliki = {"lines.json": LINIE, "bin/jarvo-tts": TTS_STUB}
    yield ("lektor_linie", ["lines.json", "voices"], lektor_pliki, b"")
    yield ("lektor_linie", ["lines.json", "voices", "--glos", "pl-PL-Matcha-Damski", "--tempo", "+5%"], lektor_pliki, b"")
    yield ("lektor_linie", ["brak.json", "voices"], {"bin/jarvo-tts": TTS_STUB}, b"")
    yield ("lektor_linie", ["lines.json", "voices"], {"lines.json": b"["}, b"")
    yield ("lektor_linie", ["lines.json", "voices"], {"lines.json": LINIE}, b"")
    yield ("lektor_linie", ["lines.json", "voices", "--sprawdz"], lektor_pliki, b"")

    # flota-jarva
    yield ("flota-jarva", ["wynik.json"], {}, b"")
    yield ("flota-jarva", [], {}, b"")

    # stock z cache (bez sieci): filtrowanie, sortowanie, JSON, dostawa z cache
    yield ("stock", ["szukaj", "whoosh", "--typ", "dzwiek"], STOCK_CACHE, b"")
    yield ("stock", ["szukaj", "whoosh", "--typ", "dzwiek", "--json"], STOCK_CACHE, b"")
    yield ("stock", ["szukaj", "whoosh", "--typ", "dzwiek", "--ile", "1"], STOCK_CACHE, b"")
    yield ("stock", ["szukaj", "whoosh", "--typ", "dzwiek", "--rodzaj", "tlo"], STOCK_CACHE, b"")
    yield ("stock", ["szukaj", "whoosh", "--typ", "dzwiek", "--rodzaj", "muzyka", "--ile", "10"], STOCK_CACHE, b"")
    yield ("stock", ["szukaj", "whoosh", "--typ", "dzwiek", "--licencja", "by"], STOCK_CACHE, b"")
    yield ("stock", ["szukaj", "whoosh", "--typ", "dzwiek", "--arkusz", "fale.png"], STOCK_CACHE, b"")
    yield ("stock", ["pobierz", "pixabay:1"], {}, b"")
    yield ("stock", ["pobierz", "openverse:999", "--do", "out"], STOCK_CACHE, b"")
    yield ("stock", ["pobierz", "openverse:998"], STOCK_CACHE, b"")

    # malarz: dodatkowe ścieżki
    yield ("malarz", ["wzor", "zly"], {}, b"")
    yield ("malarz", ["wzor", "99_nie_ma"], {}, b"")
    yield ("malarz", ["nowy", "out/pion", "--styl", "09_postimp,17_ink", "--osemki", "4", "--bpm", "100"], {}, b"")
    yield ("malarz", ["nowy", "jest", "--styl", "09_postimp"], {"jest/index.html": b"{}"}, b"")
    yield ("malarz", ["nowy", "jest", "--styl", "09_postimp", "--nadpisz"], {"jest/index.html": b"{}"}, b"")
    yield ("malarz", ["wytnij", "a.png", "b.png", "-o", "out"],
           {"a.png": _zielony_png(), "b.png": _png_rgb(6, 4, lambda x, y: (0, 255, 0))}, b"")
    yield ("malarz", ["wytnij", "a.png", "-o", "out"],
           {"a.png": _zielony_png(), "out/sprites.json": b'{"stary": {"x": 1}}'}, b"")
    yield ("malarz", ["potnij", "pusty.png", "-o", "out/chod"],
           {"pusty.png": _png_rgb(6, 4, lambda x, y: (0, 255, 0))}, b"")

    # ---- dwa_ekrany ----
    png_a = _png("#224488")
    png_b = _png("#884422")
    de_pliki = {"a.mp4": film, "b.mp4": film, "a.png": png_a, "b.png": png_b}
    yield ("dwa_ekrany", ["brak.mp4", "b.mp4", "-o", "out.mp4"], {"b.mp4": film}, b"")
    yield ("dwa_ekrany", ["a.mp4", "brak.mp4", "-o", "out.mp4"], {"a.mp4": film}, b"")
    yield ("dwa_ekrany", ["audio.wav", "b.mp4", "-o", "out.mp4"], {"audio.wav": _wav(), "b.mp4": film}, b"")
    yield ("dwa_ekrany", ["a.mp4", "b.mp4", "-o", "out.mp4", "--uklad", "zly"], de_pliki, b"")
    yield ("dwa_ekrany", ["a.mp4", "b.mp4", "-o", "out.mp4", "--dzwiek", "zly"], de_pliki, b"")
    yield ("dwa_ekrany", ["a.mp4", "b.mp4", "-o", "out.mp4", "--kadr-a", "zle"], de_pliki, b"")
    yield ("dwa_ekrany", ["a.mp4", "b.mp4", "-o", "out.mp4", "--kadr-b", "0.5,abc"], de_pliki, b"")
    yield ("dwa_ekrany", ["a.mp4", "b.mp4", "-o", "out.mp4", "--uklad", "przed-po", "--kreska", "zle"], de_pliki, b"")
    yield ("dwa_ekrany", ["a.mp4", "b.mp4", "-o", "out.mp4", "--tlo", "nie-hex"], de_pliki, b"")
    yield ("dwa_ekrany", ["a.mp4", "b.mp4", "-o", "out.mp4", "--kolor", "#123"], de_pliki, b"")
    yield ("dwa_ekrany", ["a.mp4", "b.mp4", "-o", "out.mp4", "--format", "zly"], de_pliki, b"")
    yield ("dwa_ekrany", ["a.mp4", "b.mp4", "-o", "out.mp4", "--bez-testu", "--sek", "0.2"], de_pliki, b"")
    yield ("dwa_ekrany", ["a.mp4", "b.mp4", "-o", "out.mp4", "--uklad", "obok", "--format", "16:9",
                          "--podpisy", "Przed żółć", "Po ąęść", "--dzwiek", "oba", "--sek", "0.2",
                          "--kadr-a", "0.2,0.8", "--kadr-b", "0.8,0.2", "--kolor", "#ff0055", "--bez-testu"],
           de_pliki, b"")
    yield ("dwa_ekrany", ["a.mp4", "b.mp4", "-o", "out.mp4", "--uklad", "gora-dol", "--dzwiek", "b",
                          "--sek", "0.2", "--bez-testu"], de_pliki, b"")
    yield ("dwa_ekrany", ["a.mp4", "b.mp4", "-o", "out.mp4", "--uklad", "przed-po",
                          "--kreska", "0=0,0.1=0.5,0.2=1", "--dzwiek", "a", "--sek", "0.2", "--bez-testu"],
           de_pliki, b"")
    yield ("dwa_ekrany", ["a.png", "b.png", "-o", "out.mp4", "--uklad", "telefony", "--tlo", "#101820",
                          "--podpisy", "A", "B", "--dzwiek", "brak", "--sek", "0.2", "--bez-testu"],
           de_pliki, b"")
    yield ("dwa_ekrany", ["a.mp4", "b.mp4", "-o", "out.mp4", "--bez-testu", "--sek", "0.2"],
           {**de_pliki, "bin/ffmpeg": b"#!/bin/sh\necho atrapa ffmpeg >&2\nexit 1\n"}, b"")
    yield ("dwa_ekrany", ["a.png", "b.png", "-o", "out.mp4", "--uklad", "obok", "--sek", "1.6",
                          "--dzwiek", "brak"], de_pliki, b"")

    # ---- demo_strony ----
    ds_brak_url = json.dumps({"kroki": [{"napis": "Start"}]}, ensure_ascii=False).encode("utf-8")
    ds_zle_kroki = json.dumps({
        "url": "https://example.com/",
        "rozmiar": [100, 100],
        "tempo": 5.0,
        "skala": 4.0,
        "domeny": ["example.com"],
        "kroki": [
            {"nieznany": 1},
            {"klik": "  "},
            {"wpisz": "#haslo", "tekst": "sekret"},
            {"wpisz": "#a", "tekst": "x", "tekst_env": "BRAK"},
            {"wpisz": "#b", "tekst_env": "NIE_MA_TAKIEJ_ZMIENNEJ"},
            {"wybierz": "select#plan"},
            {"idz": "https://obca.domena.test/"},
            {"czekaj": 99},
        ],
    }, ensure_ascii=False).encode("utf-8")
    ds_poza_domena = json.dumps({
        "url": "http://127.0.0.1:4321/",
        "domeny": ["nova.pl"],
        "kroki": [{"napis": "Witaj żółć ąęść"}, {"idz": "https://zla.example/"}],
    }, ensure_ascii=False).encode("utf-8")
    ds_ok_html = b"<!doctype html><html><head><title>Strona</title></head><body><button id='go'>Start</button></body></html>"
    yield ("demo_strony", ["proba", "brak.json"], {}, b"")
    yield ("demo_strony", ["proba", "zly.json"], {"zly.json": b"{nie json"}, b"")
    yield ("demo_strony", ["proba", "demo.json"], {"demo.json": ds_brak_url}, b"")
    yield ("demo_strony", ["proba", "demo.json"], {"demo.json": ds_zle_kroki}, b"")
    yield ("demo_strony", ["proba", "demo.json"], {"demo.json": ds_poza_domena}, b"")
    yield ("demo_strony", ["nagraj", "brak.json", "-o", "demo.mp4"], {}, b"")
    yield ("demo_strony", ["nagraj", "zly.json", "-o", "demo.mp4"], {"zly.json": b"{nie json"}, b"")
    yield ("demo_strony", ["nagraj", "demo.json", "-o", "demo.mp4", "--bez-paska"], {"demo.json": ds_zle_kroki}, b"")
    yield ("demo_strony", ["nagraj", "demo.json", "-o", "demo.mp4"], {"demo.json": ds_brak_url}, b"")
    yield ("demo_strony", ["rozpoznaj", "file:///nie-ma-takiego.html"], {}, b"")
    yield ("demo_strony", ["rozpoznaj", "--help"], {}, b"")
    yield ("demo_strony", ["proba", "--help"], {}, b"")
    yield ("demo_strony", ["nagraj", "--help"], {}, b"")
    yield ("demo_strony", ["proba", "demo.json"], {"demo.json": json.dumps(
        {"url": "file:///x.html", "kroki": [{"napis": "x"}]}, ensure_ascii=False
    ).encode("utf-8"), "x.html": ds_ok_html}, b"")

    # ---- maskotka ----
    tekst_pl = "Cześć, żółć ąęść!"
    m_cache = _tts_cache(tekst_pl, "pl-PL-Matcha-Meski", "+0%")
    m_cache_tempo = _tts_cache(tekst_pl, "pl-PL-Matcha-Meski", "+10%")
    yield ("maskotka", ["-o", "m.mp4"], {}, b"")
    yield ("maskotka", ["   ", "-o", "m.mp4"], {}, b"")
    yield ("maskotka", ["--plik", "pusty.txt", "-o", "m.mp4"], {"pusty.txt": b"  \n"}, b"")
    yield ("maskotka", ["--plik", "brak.txt", "-o", "m.mp4"], {}, b"")
    yield ("maskotka", [tekst_pl, "-o", "m.mp4", "--format", "zly"], m_cache, b"")
    yield ("maskotka", [tekst_pl, "-o", "m.mp4", "--tlo", "zly", "--bez-napisow"], m_cache, b"")
    yield ("maskotka", [tekst_pl, "-o", "m.mp4", "--akcent", "zly", "--bez-napisow"], m_cache, b"")
    yield ("maskotka", [tekst_pl, "-o", "m.mp4", "--format", "9x16", "--fps", "10", "--ogon", "0.0",
                        "--bez-napisow"], m_cache, b"")
    yield ("maskotka", [tekst_pl, "-o", "m.mp4", "--format", "1x1", "--fps", "10", "--ogon", "0.0",
                        "--tlo", "#112233", "--akcent", "#ff5500", "--bez-napisow"], m_cache, b"")
    yield ("maskotka", ["--plik", "tekst.txt", "-o", "m.mp4", "--format", "16x9", "--tempo", "+10%",
                        "--fps", "10", "--ogon", "0.0", "--bez-napisow"],
           {**m_cache_tempo, "tekst.txt": tekst_pl.encode("utf-8")}, b"")
    yield ("maskotka", [tekst_pl, "-o", "m.mp4", "--fps", "10", "--ogon", "0.0", "--bez-napisow"],
           {**m_cache, "bin/ffmpeg": b"#!/bin/sh\necho atrapa ffmpeg >&2\nexit 1\n"}, b"")
    yield ("maskotka", [tekst_pl, "-o", "m.mp4", "--format", "1x1", "--fps", "10", "--ogon", "0.0"],
           m_cache, b"")
