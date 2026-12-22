"""Przypadki zachowania skryptów mediów: check_media.py, pack.py, nagraj.py, lista.py.

Każdy przypadek to (nazwa, argv bez nazwy skryptu, pliki w bieżącym katalogu, stdin).
Bez zewnętrznych usług i bez atrap w PATH: tylko pliki lokalne i ścieżki względne.
"""

from __future__ import annotations

import hashlib
import json


def _plan(**nadpisz):
    plan = {
        "zlecenie": "30/40 opcji, męskie L, basic z bawełny",
        "ile": [2, 3],
        "kategorie": ["longsleeve", "koszulka"],
        "zrodla": ["Zalando", "Reserved"],
        "min_zrodel": 2,
        "material": {"wlokno": "bawelna", "min": 95.0},
        "pozycje": [],
        "pominiete": {},
        "sprawdzone": None,
        "utworzono": "2026-12-21T18:00:00+00:00",
    }
    plan.update(nadpisz)
    return plan


def _podpis(plan):
    tresc = {
        k: plan.get(k)
        for k in ("ile", "kategorie", "zrodla", "min_zrodel", "material", "pozycje", "pominiete")
    }
    return hashlib.sha256(
        json.dumps(tresc, ensure_ascii=False, sort_keys=True).encode("utf-8")
    ).hexdigest()[:16]


def _plan_po_sprawdzeniu(**nadpisz):
    plan = _plan(**nadpisz)
    plan["sprawdzone"] = {"podpis": _podpis(plan), "at": "2026-12-21T18:00:00+00:00"}
    return plan


def _pozycja(**nadpisz):
    poz = {
        "kategoria": "longsleeve",
        "sklep": "Zalando",
        "model": "Model A",
        "link": "https://z.example/a",
        "linki": ["https://z.example/a"],
        "cena": "59,90 zł",
        "sklad": "100% bawełna",
        "rozmiar": "L",
        "kolory": [],
        "widziane": False,
    }
    poz.update(nadpisz)
    return poz


def _json_plan(plan):
    return (json.dumps(plan, ensure_ascii=False, indent=2) + "\n").encode("utf-8")


def _stan_nagraj(segmenty):
    return (
        json.dumps({"segmenty": segmenty}, ensure_ascii=False, indent=1) + "\n"
    ).encode("utf-8")


def przypadki():
    # ------------------------------------------------------------ check_media.py
    yield ("check_media_help", ["--help"], {}, b"")
    yield ("check_media_no_args", [], {}, b"")
    yield ("check_media_bad_spec", ["plik.png", "--spec", "zly"], {}, b"")
    yield ("check_media_bad_max_mb", ["plik.png", "--max-mb", "x"], {}, b"")
    yield ("check_media_empty_dir", ["katalog"], {"katalog/opis.txt": b"nie media\n"}, b"")
    yield ("check_media_missing_target", ["nie-ma"], {}, b"")
    yield ("check_media_json_empty", ["katalog", "--json"], {"katalog/opis.txt": b""}, b"")
    yield (
        "check_media_broken_media_text",
        ["katalog"],
        {"katalog/zly.png": b"to nie png"},
        b"",
    )
    yield (
        "check_media_broken_media_json",
        ["katalog", "--auto", "--json"],
        {"katalog/zly.png": b"to nie png"},
        b"",
    )

    # ----------------------------------------------------------------- pack.py
    yield ("pack_help", ["--help"], {}, b"")
    yield ("pack_no_args", [], {}, b"")
    yield ("pack_missing_out", ["misja"], {}, b"")
    yield ("pack_bad_option", ["misja", "--out", "wynik", "--inny"], {}, b"")
    yield ("pack_missing_value", ["misja", "--out"], {}, b"")
    yield (
        "pack_collects_outputs_and_reports_gaps",
        ["M-260926-nova", "--out", "M-260926-nova/zlozenie/out"],
        {
            "M-260926-nova/rynek/out/RAPORT.md": b"# Raport\n",
            "M-260926-nova/landing/out/strona/index.html": b"<h1>x</h1>",
            "M-260926-nova/grafiki/README": b"",
            "M-260926-nova/zlozenie/out/INDEX.md": b"index\n",
            "M-260926-nova/.ukryta/out/tajne.txt": b"x",
        },
        b"",
    )
    yield (
        "pack_skip_role_and_replace_old",
        ["misja", "--out", "wynik", "--skip", "landing"],
        {
            "misja/rynek/out/a.txt": b"nowe",
            "misja/landing/out/b.txt": b"b",
            "wynik/pakiet/rynek/stary.txt": b"stary",
        },
        b"",
    )
    yield (
        "pack_unicode_names",
        ["misja", "--out", "wynik"],
        {"misja/rynek/out/RAPORT_źródła.md": "zażółć gęślą jaźń\n".encode("utf-8")},
        b"",
    )

    # --------------------------------------------------------------- nagraj.py
    yield ("nagraj_help", ["--help"], {}, b"")
    yield ("nagraj_no_args", [], {}, b"")
    yield ("nagraj_bad_command", ["x"], {}, b"")
    yield ("nagraj_stan_empty", ["stan", "--katalog", "out/nagranie"], {}, b"")
    yield (
        "nagraj_stan_segments",
        ["stan", "--katalog", "nagranie"],
        {
            "nagranie/stan.json": _stan_nagraj(
                [
                    {
                        "nr": 1,
                        "opis": "Krok 1",
                        "plik": "seg-01.mkv",
                        "status": "ok",
                        "powod": "stop",
                        "start": "2026-12-21T18:00:00+00:00",
                        "koniec": "2026-12-21T18:00:10+00:00",
                        "dlugosc_s": 10.0,
                        "kroki_komputera": 2,
                    },
                    {
                        "nr": 2,
                        "opis": "Krok 2",
                        "plik": "seg-02.mkv",
                        "status": "nieudany",
                        "powod": "stop --nieudany",
                        "start": "2026-12-21T18:01:00+00:00",
                        "koniec": "2026-12-21T18:01:05+00:00",
                        "dlugosc_s": 5.0,
                        "kroki_komputera": 0,
                    },
                ]
            ),
            "nagranie/film.mp4": b"mp4",
        },
        b"",
    )
    yield ("nagraj_stop_nothing", ["stop", "--katalog", "nagranie"], {}, b"")
    _zakonczony = _stan_nagraj(
        [
            {
                "nr": 1,
                "opis": "Krok 1",
                "plik": "seg-01.mkv",
                "status": "ok",
                "start_ts": 0,
                "dlugosc_s": 10.0,
                "kroki_komputera": 1,
            }
        ]
    )
    yield (
        "nagraj_stop_last_done",
        ["stop", "--katalog", "nagranie"],
        {"nagranie/stan.json": _zakonczony},
        b"",
    )
    yield (
        "nagraj_stop_last_failed_flag",
        ["stop", "--nieudany", "--katalog", "nagranie"],
        {"nagranie/stan.json": _zakonczony},
        b"",
    )
    yield (
        "nagraj_film_no_ok",
        ["film", "--katalog", "nagranie"],
        {
            "nagranie/stan.json": _stan_nagraj(
                [
                    {
                        "nr": 1,
                        "opis": "Krok 1",
                        "plik": "seg-01.mkv",
                        "status": "nieudany",
                        "start_ts": 0,
                    }
                ]
            )
        },
        b"",
    )
    _do_wyczyszczenia = {
        "nagranie/stan.json": _zakonczony,
        "nagranie/seg-01.mkv": b"segment",
        "nagranie/straz.log": b"log",
        "nagranie/film.mp4": b"mp4",
    }
    yield (
        "nagraj_wyczysc",
        ["wyczysc", "--katalog", "nagranie"],
        dict(_do_wyczyszczenia),
        b"",
    )
    yield (
        "nagraj_wyczysc_z_filmem",
        ["wyczysc", "--katalog", "nagranie", "--z-filmem"],
        dict(_do_wyczyszczenia),
        b"",
    )
    yield (
        "nagraj_wyczysc_podczas_nagrywania",
        ["wyczysc", "--katalog", "nagranie"],
        {
            "nagranie/stan.json": _stan_nagraj(
                [
                    {
                        "nr": 1,
                        "opis": "Krok 1",
                        "plik": "seg-01.mkv",
                        "status": "nagrywa",
                        "start_ts": 9999999999.0,
                    }
                ]
            )
        },
        b"",
    )
    yield (
        "nagraj_pilnuj_brak_segmentu",
        ["_pilnuj", "--katalog", "nagranie", "--nr", "1"],
        {},
        b"",
    )
    yield (
        "nagraj_pilnuj_bez_nr",
        ["_pilnuj", "--katalog", "nagranie"],
        {},
        b"",
    )
    yield ("nagraj_katalog_bez_wartosci", ["stan", "--katalog"], {}, b"")

    # ---------------------------------------------------------------- lista.py
    yield ("lista_help", ["--help"], {}, b"")
    yield ("lista_no_args", [], {}, b"")
    yield ("lista_brak_planu", ["sprawdz"], {}, b"")
    yield (
        "lista_bad_plan_json",
        ["sprawdz"],
        {"out/lista-wyboru.json": b"{zly json"},
        b"",
    )
    yield (
        "lista_plik_option",
        ["--plik", "inny.json", "sprawdz"],
        {},
        b"",
    )
    yield (
        "lista_start_min_zrodel_error",
        [
            "start",
            "--zlecenie",
            "lista",
            "--ile",
            "30-40",
            "--kategorie",
            "koszulka",
            "--zrodla",
            "Zalando,Zalando Lounge,Reserved",
            "--min-zrodel",
            "2",
        ],
        {},
        b"",
    )
    yield (
        "lista_start_inne_floor_error",
        [
            "start",
            "--zlecenie",
            "lista",
            "--ile",
            "30-40",
            "--kategorie",
            "koszulka",
            "--zrodla",
            "Zalando,Zalando Lounge,inne",
            "--min-zrodel",
            "5",
        ],
        {},
        b"",
    )
    yield (
        "lista_start_material_unknown",
        [
            "start",
            "--zlecenie",
            "x",
            "--ile",
            "5",
            "--kategorie",
            "a",
            "--zrodla",
            "b",
            "--material",
            "skora",
        ],
        {},
        b"",
    )
    yield (
        "lista_start_ok",
        [
            "start",
            "--zlecenie",
            "30/40 opcji, męskie L, basic z bawełny",
            "--ile",
            "16-20",
            "--kategorie",
            "longsleeve,koszulka,bluza,spodenki,spodnie",
            "--zrodla",
            "Zalando,Zalando Lounge,inne",
        ],
        {},
        b"",
    )
    _plan_z_pozycja = _plan(
        kategorie=["longsleeve", "koszulka"],
        pozycje=[
            _pozycja(
                kategoria="koszulka",
                model="T-shirt A",
                link="https://z.example/t",
                linki=["https://z.example/t"],
            )
        ],
    )
    yield (
        "lista_start_juz_ma_pozycje",
        [
            "start",
            "--zlecenie",
            "x",
            "--ile",
            "5",
            "--kategorie",
            "a",
            "--zrodla",
            "b",
        ],
        {"out/lista-wyboru.json": _json_plan(_plan_z_pozycja)},
        b"",
    )
    _plan_do_dodania = _plan()
    yield (
        "lista_dodaj_ok",
        [
            "dodaj",
            "--kategoria",
            "koszulka",
            "--sklep",
            "Zalando",
            "--model",
            "T-shirt A",
            "--link",
            "https://z.example/t",
            "--cena",
            "59,90 zł",
            "--sklad",
            "Bawełna 96%, elastan 4%",
            "--rozmiar",
            "L",
        ],
        {"out/lista-wyboru.json": _json_plan(_plan_do_dodania)},
        b"",
    )
    yield (
        "lista_dodaj_bez_materialu",
        [
            "dodaj",
            "--kategoria",
            "buty",
            "--sklep",
            "Zalando",
            "--model",
            "But A",
            "--link",
            "https://z.example/b",
            "--cena",
            "199 zł",
            "--sklad",
            "skóra",
            "--rozmiar",
            "42",
        ],
        {
            "out/lista-wyboru.json": _json_plan(
                _plan(
                    zlecenie="20 ofert butów",
                    ile=[1, 1],
                    kategorie=["buty"],
                    zrodla=["Zalando"],
                    min_zrodel=1,
                    material=None,
                )
            )
        },
        b"",
    )
    yield (
        "lista_dodaj_kolory",
        [
            "dodaj",
            "--kategoria",
            "longsleeve",
            "--sklep",
            "sinsay.com",
            "--model",
            "Longsleeve basic biały",
            "--link",
            "https://s.example/b",
            "--cena",
            "59,90 zł",
            "--sklad",
            "100% bawełna",
            "--rozmiar",
            "L",
            "--kolor",
            "biały",
        ],
        {
            "out/lista-wyboru.json": _json_plan(
                _plan(
                    kategorie=["longsleeve"],
                    pozycje=[
                        _pozycja(
                            sklep="Sinsay",
                            model="Longsleeve basic",
                            link="https://s.example/a",
                            linki=["https://s.example/a"],
                            kolory=["czarny"],
                        )
                    ],
                )
            )
        },
        b"",
    )
    _plan_dla_bledow = _plan()
    _plan_dla_bledow_bytes = _json_plan(_plan_dla_bledow)
    for nazwa, dodaj_argv in (
        (
            "lista_dodaj_zla_kategoria",
            [
                "dodaj",
                "--kategoria",
                "kurtka",
                "--sklep",
                "Zalando",
                "--model",
                "Kurtka",
                "--link",
                "https://z.example/k",
                "--cena",
                "199 zł",
                "--sklad",
                "100% bawełna",
                "--rozmiar",
                "L",
            ],
        ),
        (
            "lista_dodaj_zly_link",
            [
                "dodaj",
                "--kategoria",
                "koszulka",
                "--sklep",
                "Zalando",
                "--model",
                "T-shirt",
                "--link",
                "zalando.pl/t",
                "--cena",
                "59,90 zł",
                "--sklad",
                "100% bawełna",
                "--rozmiar",
                "L",
            ],
        ),
        (
            "lista_dodaj_sam_kolor",
            [
                "dodaj",
                "--kategoria",
                "koszulka",
                "--sklep",
                "Zalando",
                "--model",
                "czarny XL",
                "--link",
                "https://z.example/t",
                "--cena",
                "59,90 zł",
                "--sklad",
                "100% bawełna",
                "--rozmiar",
                "L",
            ],
        ),
        (
            "lista_dodaj_sklad_bez_procentow",
            [
                "dodaj",
                "--kategoria",
                "koszulka",
                "--sklep",
                "Zalando",
                "--model",
                "T-shirt",
                "--link",
                "https://z.example/t",
                "--cena",
                "59,90 zł",
                "--sklad",
                "bawełna",
                "--rozmiar",
                "L",
            ],
        ),
        (
            "lista_dodaj_sklad_ponizej_progu",
            [
                "dodaj",
                "--kategoria",
                "koszulka",
                "--sklep",
                "Zalando",
                "--model",
                "T-shirt",
                "--link",
                "https://z.example/t",
                "--cena",
                "59,90 zł",
                "--sklad",
                "60% bawełna, 40% poliester",
                "--rozmiar",
                "L",
            ],
        ),
    ):
        yield (
            nazwa,
            dodaj_argv,
            {"out/lista-wyboru.json": _plan_dla_bledow_bytes},
            b"",
        )
    yield (
        "lista_dodaj_brak_flag",
        ["dodaj", "--kategoria", "koszulka"],
        {"out/lista-wyboru.json": _plan_dla_bledow_bytes},
        b"",
    )
    yield (
        "lista_dodaj_duplikat_linku",
        [
            "dodaj",
            "--kategoria",
            "koszulka",
            "--sklep",
            "Zalando",
            "--model",
            "T-shirt B",
            "--link",
            "https://z.example/t",
            "--cena",
            "59,90 zł",
            "--sklad",
            "100% bawełna",
            "--rozmiar",
            "L",
        ],
        {"out/lista-wyboru.json": _json_plan(_plan_z_pozycja)},
        b"",
    )
    _jsonl = "\n".join(
        [
            json.dumps(
                {
                    "kategoria": "koszulka",
                    "sklep": "Zalando",
                    "model": "Tee A",
                    "link": "https://z.example/a",
                    "cena": "49 zł",
                    "sklad": "100% bawełna",
                    "rozmiar": "L",
                    "kolor": "czarny",
                },
                ensure_ascii=False,
            ),
            json.dumps(
                {
                    "kategoria": "koszulka",
                    "sklep": "Zalando",
                    "model": "Tee A biały",
                    "link": "https://z.example/a2",
                    "cena": "49 zł",
                    "sklad": "100% bawełna",
                    "rozmiar": "L",
                    "kolor": "biały",
                    "widziane": True,
                },
                ensure_ascii=False,
            ),
            json.dumps(
                {
                    "kategoria": "kurtka",
                    "sklep": "Zalando",
                    "model": "Kurtka",
                    "link": "https://z.example/k",
                    "cena": "199 zł",
                    "sklad": "100% bawełna",
                    "rozmiar": "L",
                },
                ensure_ascii=False,
            ),
            "to nie json",
        ]
    ) + "\n"
    yield (
        "lista_dodaj_jsonl",
        ["dodaj", "--z-pliku", "zalando.jsonl"],
        {
            "out/lista-wyboru.json": _plan_dla_bledow_bytes,
            "zalando.jsonl": _jsonl.encode("utf-8"),
        },
        b"",
    )
    yield (
        "lista_pomin_zakazany_powod",
        [
            "pomin",
            "--zrodlo",
            "Zalando",
            "--powod",
            "zajęłoby dziesiątki kroków w przeglądarce",
        ],
        {"out/lista-wyboru.json": _plan_dla_bledow_bytes},
        b"",
    )
    yield (
        "lista_pomin_nie_nazwane",
        [
            "pomin",
            "--zrodlo",
            "Reserved",
            "--powod",
            "sklep nie działa od rana, błąd 500",
        ],
        {
            "out/lista-wyboru.json": _json_plan(
                _plan(zrodla=["Zalando", "Zalando Lounge", "inne"], min_zrodel=15)
            )
        },
        b"",
    )
    yield (
        "lista_pomin_ok",
        [
            "pomin",
            "--zrodlo",
            "zalando lounge",
            "--powod",
            "wymaga zaproszenia, konta nie ma",
        ],
        {
            "out/lista-wyboru.json": _json_plan(
                _plan(zrodla=["Zalando", "Zalando Lounge", "inne"], min_zrodel=15)
            )
        },
        b"",
    )
    yield (
        "lista_sprawdz_pusta_lista_bez_materialu",
        ["sprawdz"],
        {
            "out/lista-wyboru.json": _json_plan(
                _plan(material=None)
            )
        },
        b"",
    )
    yield (
        "lista_sprawdz_pusta_lista_z_materialem",
        ["sprawdz"],
        {
            "out/lista-wyboru.json": _json_plan(
                _plan(
                    ile=[1, 1],
                    kategorie=["koszulka"],
                    zrodla=["Zalando"],
                    min_zrodel=1,
                )
            )
        },
        b"",
    )
    _plan_wyniku = _plan_po_sprawdzeniu(
        ile=[2, 2],
        pozycje=[
            _pozycja(
                kategoria="longsleeve",
                sklep="Zalando",
                model="Model A",
                link="https://z.example/a",
                linki=["https://z.example/a"],
                kolory=["czarny"],
                widziane=True,
            ),
            _pozycja(
                kategoria="koszulka",
                sklep="Reserved",
                model="Model B",
                link="https://r.example/b",
                linki=["https://r.example/b"],
            ),
        ],
        pominiete={"Zalando Lounge": "wymaga zaproszenia, konta nie ma"},
    )
    yield (
        "lista_wynik_ok",
        ["wynik"],
        {"out/lista-wyboru.json": _json_plan(_plan_wyniku)},
        b"",
    )
    yield (
        "lista_wynik_bez_sprawdzenia",
        ["wynik"],
        {"out/lista-wyboru.json": _plan_dla_bledow_bytes},
        b"",
    )
    yield (
        "lista_dodaj_duze_rozmiary",
        [
            "dodaj",
            "--kategoria",
            "spodnie",
            "--sklep",
            "Zalando",
            "--model",
            "Men Plus Spodnie dresowe",
            "--link",
            "https://www.zalando.pl/men-plus-spodnie-m8n22e01t-k11.html",
            "--cena",
            "99 zł",
            "--sklad",
            "100% bawełna",
            "--rozmiar",
            "L",
        ],
        {
            "out/lista-wyboru.json": _json_plan(
                _plan(kategorie=["spodnie"], material=None)
            )
        },
        b"",
    )
