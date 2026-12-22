"""Przypadki zachowania warsztatu 3D: cad.py (bez usług zewnętrznych).

Każdy przypadek to (nazwa skryptu, argv bez nazwy programu, pliki w bieżącym katalogu, stdin).
Przeniesione z tests/test_cad.py: walidacja zadania modelu, opcji widoku, obrotu, stanu i instalacji
przy pierwszym użyciu; ścieżki względne, pliki modelu/GLB w bieżącym katalogu, bez prawdziwego silnika CAD.
"""
from __future__ import annotations

MODEL = {"uchwyt.py": b"wynik = None\n"}
GLB = {"m.glb": b"glTF"}
NATYWNIE = {"root/program/current.json": b'{"app": ""}\n'}
NODE = {"bin/node": b"#!/bin/sh\nexit 0\n"}


def przypadki():
    yield ("cad: help", ["--help"], {}, b"")
    yield ("cad: krotka_pomoc", ["-h"], {}, b"")
    yield ("cad: no_args", [], {}, b"")
    yield ("cad: zly_cmd", ["zly"], {}, b"")
    yield ("cad: zbuduj_help", ["zbuduj", "--help"], {}, b"")
    yield ("cad: podglad_help", ["podglad", "--help"], {}, b"")
    yield ("cad: obrot_help", ["obrot", "--help"], {}, b"")
    yield ("cad: stan_help", ["stan", "--help"], {}, b"")
    yield ("cad: zainstaluj_help", ["zainstaluj", "--help"], {}, b"")

    # test_zadanie_modelu_formaty_material_nazwa: walidacja przed silnikiem
    yield ("cad: zbuduj_brak_argumentow", ["zbuduj"], {}, b"")
    yield ("cad: zbuduj_brak_out", ["zbuduj", "uchwyt.py"], MODEL, b"")
    yield (
        "cad: zbuduj_zly_format",
        ["zbuduj", "uchwyt.py", "-o", "out", "--formaty", "obj"],
        MODEL,
        b"",
    )
    yield (
        "cad: zbuduj_pusty_format",
        ["zbuduj", "uchwyt.py", "-o", "out", "--formaty", ","],
        MODEL,
        b"",
    )
    yield (
        "cad: zbuduj_zla_nazwa",
        ["zbuduj", "uchwyt.py", "-o", "out", "--nazwa", "zła nazwa"],
        MODEL,
        b"",
    )
    yield (
        "cad: zbuduj_nazwa_kropka",
        ["zbuduj", "uchwyt.py", "-o", "out", "--nazwa", "x."],
        MODEL,
        b"",
    )
    yield (
        "cad: zbuduj_gestosc",
        ["zbuduj", "uchwyt.py", "-o", "out", "--gestosc", "99"],
        MODEL,
        b"",
    )
    yield (
        "cad: zbuduj_dokladnosc",
        ["zbuduj", "uchwyt.py", "-o", "out", "--dokladnosc", "0"],
        MODEL,
        b"",
    )
    yield ("cad: zbuduj_brak_modelu", ["zbuduj", "brak.py", "-o", "out"], {}, b"")
    yield (
        "cad: zbuduj_katalog_jako_model",
        ["zbuduj", "katalog", "-o", "out"],
        {"katalog/plik": b"x"},
        b"",
    )
    yield (
        "cad: zbuduj_podglad_bez_glb",
        ["zbuduj", "uchwyt.py", "-o", "out", "--formaty", "stl", "--podglad"],
        MODEL,
        b"",
    )
    yield (
        "cad: zbuduj_material_zly",
        ["zbuduj", "uchwyt.py", "-o", "out", "--material", "plastik"],
        MODEL,
        b"",
    )
    yield (
        "cad: zbuduj_limit_zly",
        ["zbuduj", "uchwyt.py", "-o", "out", "--limit", "x"],
        MODEL,
        b"",
    )
    yield (
        "cad: zbuduj_dokladnosc_zly",
        ["zbuduj", "uchwyt.py", "-o", "out", "--dokladnosc", "x"],
        MODEL,
        b"",
    )

    # test_brak_silnika_ma_jasny_blad
    yield ("cad: zbuduj_brak_silnika", ["zbuduj", "uchwyt.py", "-o", "out"], MODEL, b"")
    yield (
        "cad: zbuduj_brak_silnika_json",
        ["zbuduj", "uchwyt.py", "-o", "out", "--json"],
        MODEL,
        b"",
    )
    yield ("cad: zainstaluj", ["zainstaluj"], {}, b"")
    yield ("cad: zainstaluj_json", ["zainstaluj", "--json"], {}, b"")

    # test_opcje_widoku_i_walidacja oraz test_obrot_bez_przezroczystosci_i_ffmpeg
    yield ("cad: podglad_brak_glb", ["podglad", "brak.glb", "-o", "o.png"], {}, b"")
    yield (
        "cad: podglad_gltf",
        ["podglad", "m.gltf", "-o", "o.png"],
        {"m.gltf": b"{}"},
        b"",
    )
    yield (
        "cad: podglad_rozmiar_maly",
        ["podglad", "m.glb", "-o", "o.png", "--rozmiar", "10x10"],
        GLB,
        b"",
    )
    yield (
        "cad: podglad_rozmiar_duzy",
        ["podglad", "m.glb", "-o", "o.png", "--rozmiar", "5000x100"],
        GLB,
        b"",
    )
    yield (
        "cad: podglad_kolor",
        ["podglad", "m.glb", "-o", "o.png", "--kolor", "red"],
        GLB,
        b"",
    )
    yield (
        "cad: podglad_tlo",
        ["podglad", "m.glb", "-o", "o.png", "--tlo", "#fff"],
        GLB,
        b"",
    )
    yield (
        "cad: podglad_tlo_przezroczyste",
        ["podglad", "m.glb", "-o", "o.png", "--tlo", "#ffffff", "--przezroczyste"],
        GLB,
        b"",
    )
    yield (
        "cad: podglad_wysokosc",
        ["podglad", "m.glb", "-o", "o.png", "--wysokosc", "90"],
        GLB,
        b"",
    )
    yield (
        "cad: podglad_skala",
        ["podglad", "m.glb", "-o", "o.png", "--skala", "5"],
        GLB,
        b"",
    )
    yield ("cad: podglad_brak_node", ["podglad", "m.glb", "-o", "o.png"], GLB, b"")
    yield (
        "cad: podglad_brak_node_przezroczysty",
        ["podglad", "m.glb", "-o", "o.png", "--przezroczyste"],
        GLB,
        b"",
    )
    yield (
        "cad: podglad_node_brak_chrome",
        ["podglad", "m.glb", "-o", "o.png"],
        {**GLB, **NODE},
        b"",
    )
    yield (
        "cad: obrot_przezroczyste",
        ["obrot", "m.glb", "-o", "o.mp4", "--przezroczyste"],
        GLB,
        b"",
    )
    yield ("cad: obrot_brak_ffmpeg", ["obrot", "m.glb", "-o", "o.mp4"], GLB, b"")
    yield (
        "cad: obrot_sekundy",
        ["obrot", "m.glb", "-o", "o.mp4", "--sekundy", "0.5"],
        GLB,
        b"",
    )
    yield (
        "cad: obrot_fps",
        ["obrot", "m.glb", "-o", "o.mp4", "--fps", "5"],
        GLB,
        b"",
    )

    # test_stan_mowi_co_pobierze_pierwsze_uzycie i test_przy_uzyciu_tylko_w_instalacji_natywnej
    yield ("cad: stan", [], {}, b"")
    yield ("cad: stan_json", ["stan", "--json"], {}, b"")
    yield ("cad: stan_natywnie", [], NATYWNIE, b"")
    yield ("cad: stan_natywnie_json", ["stan", "--json"], NATYWNIE, b"")
    yield ("cad: stan_node", [], NODE, b"")
    yield ("cad: stan_node_json", ["stan", "--json"], NODE, b"")
    yield (
        "cad: zainstaluj_natywnie_brak_narzedzi",
        ["zainstaluj"],
        NATYWNIE,
        b"",
    )
