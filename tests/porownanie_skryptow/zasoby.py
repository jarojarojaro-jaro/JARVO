"""Przypadki porównania skryptów zasobów: dzwieki.py i kroje.py.

Każdy przypadek to (nazwa, argv bez nazwy skryptu, pliki w bieżącym katalogu, stdin).
Bez sieci i usług zewnętrznych: tylko pliki lokalne, pamięć podręczna w katalogu próby
i atrapy programów w PATH. Polecenia `kroje.py pobierz` nie ma w próbach, bo zapisuje
do katalogu repo; `dzwieki.py pobierz` dostaje pełną pamięć podręczną, więc nic nie pobiera.
"""

from __future__ import annotations

import io
import zipfile

# Paczki Kenney w kolejności DZWIEKI i numery dźwięków Freesound (do pełnej pamięci podręcznej).
_PACZKI = (
    "casino-audio",
    "digital-audio",
    "impact-sounds",
    "interface-sounds",
    "music-jingles",
    "rpg-audio",
    "sci-fi-sounds",
    "ui-audio",
)
_FS_NUMS = (
    60013, 683101, 169867, 632763, 425706, 264777, 234555, 346373, 685256, 561207, 648534, 178555,
    277022, 333404, 182571, 138112, 371562, 191718, 440829, 362206, 397355, 243701, 456965, 700641,
    43404, 511485, 715067, 209578, 184438, 178097, 17502, 343462, 163451, 361346, 144418, 201571,
    430977, 430978, 59540, 348244, 141563, 427592, 427595, 166191, 165394, 36847, 380482, 760369,
    401542, 447910, 170229, 431588, 61059, 447909, 348239, 416777, 511418, 515295, 250104, 332711,
    264935, 9508, 442773, 371274, 137022, 396483, 146932, 104078, 193170, 475094, 182502, 204341,
    110011, 412017, 277058, 163459, 166703, 268500, 194365, 361564, 130388, 275802, 102435, 611113,
    265012, 434878, 22416, 540790, 383240, 618961, 396196, 209771, 221091, 242501, 696111, 512340,
    264081, 671900, 246315, 629150, 561190, 387223, 240376,
)


def _pusty_zip() -> bytes:
    bufor = io.BytesIO()
    with zipfile.ZipFile(bufor, "w"):
        pass
    return bufor.getvalue()


def _zips(bez: str | None = None) -> dict[str, bytes]:
    dane = _pusty_zip()
    return {f"cache/kenney_{paczka}.zip": dane for paczka in _PACZKI if paczka != bez}


def _pelny_cache() -> dict[str, bytes]:
    pliki = {f"cache/kenney_{paczka}.zip": b"x" for paczka in _PACZKI}
    pliki.update({f"cache/fs_{num}.mp3": b"x" for num in _FS_NUMS})
    return pliki


_FFMPEG_BLAD = (
    b"#!/bin/sh\n"
    b"echo 'pierwsza linia' >&2\n"
    b"echo 'ostatnia linia bledu' >&2\n"
    b"exit 1\n"
)
_FFMPEG_OK = b"#!/bin/sh\nexit 0\n"


def przypadki():
    # ------------------------------------------------------------ dzwieki.py
    yield ("dzwieki: help", ["--help"], {}, b"")
    yield ("dzwieki: krotka_pomoc", ["-h"], {}, b"")
    yield ("dzwieki: sprawdz", ["sprawdz"], {}, b"")
    yield ("dzwieki: domyslne", [], {}, b"")
    yield ("dzwieki: zly_cmd", ["zly"], {}, b"")
    yield ("dzwieki: zla_opcja", ["--zly"], {}, b"")
    yield ("dzwieki: brak_wartosci_cache", ["--cache"], {}, b"")
    yield ("dzwieki: nadmiarowy_arg", ["sprawdz", "extra"], {}, b"")
    yield ("dzwieki: podwojny_myslnik", ["--", "sprawdz"], {}, b"")
    yield ("dzwieki: cache_przed_cmd", ["--cache", "cache", "sprawdz"], {}, b"")
    yield (
        "dzwieki: pobierz_pelny_cache",
        ["pobierz", "--cache", "cache"],
        _pelny_cache(),
        b"",
    )
    yield (
        "dzwieki: pobierz_pelny_cache_rowne",
        ["pobierz", "--cache=cache"],
        _pelny_cache(),
        b"",
    )
    yield (
        "dzwieki: pobierz_cache_jako_plik",
        ["pobierz", "--cache", "cache"],
        {"cache": b"x"},
        b"",
    )
    yield ("dzwieki: zbuduj_brak_ffmpeg", ["zbuduj", "--cache", "cache"], {}, b"")
    yield ("dzwieki: zmierz_brak_ffmpeg", ["zmierz"], {}, b"")
    yield (
        "dzwieki: zbuduj_blad_ffmpeg",
        ["zbuduj", "--cache", "cache"],
        {**_zips(), "bin/ffmpeg": _FFMPEG_BLAD},
        b"",
    )
    yield (
        "dzwieki: zbuduj_brak_paczki",
        ["zbuduj", "--cache", "cache"],
        {**_zips(bez="ui-audio"), "bin/ffmpeg": _FFMPEG_OK},
        b"",
    )
    yield (
        "dzwieki: zmierz_blad_ffmpeg",
        ["zmierz"],
        {"bin/ffmpeg": _FFMPEG_BLAD},
        b"",
    )

    # -------------------------------------------------------------- kroje.py
    yield ("kroje: help", ["--help"], {}, b"")
    yield ("kroje: krotka_pomoc", ["-h"], {}, b"")
    yield ("kroje: zly_cmd", ["zmierz"], {}, b"")
    yield ("kroje: pusta_nazwa", [""], {}, b"")
    yield ("kroje: domyslne", [], {}, b"")
    yield ("kroje: sprawdz", ["sprawdz"], {}, b"")
    yield ("kroje: sprawdz_nadmiarowy", ["sprawdz", "extra"], {}, b"")
    yield ("kroje: css", ["css"], {}, b"")
    yield ("kroje: css_nadmiarowy", ["css", "extra"], {}, b"")
