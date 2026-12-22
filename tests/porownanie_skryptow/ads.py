"""Przypadki zachowania skryptów profilu jarvo-ads dla porównania oryginału z Rustem.

Każdy przypadek to (nazwa skryptu, argv bez nazwy programu, pliki w bieżącym katalogu, stdin).
Przypadki pochodzą z tests/test_ads_scripts.py, bez usług zewnętrznych.
"""
from __future__ import annotations

import json


def _json(wartosc) -> bytes:
    return json.dumps(wartosc, ensure_ascii=False).encode("utf-8")


def _meta(**kampania):
    k = {
        "nazwa": "JARVO_meta_leady_261015",
        "cel": "OUTCOME_LEADS",
        "kategorie_specjalne": [],
        "budzet": {"typ": "dzienny", "kwota": 50},
        "od": "2026-10-15",
        "do": "2026-10-28",
    }
    k.update(kampania)
    return {
        "platforma": "meta",
        "kampania": k,
        "zestawy": [
            {
                "nazwa": "szeroko_PL_auto",
                "odbiorcy": {"lokalizacje": ["Polska"], "wiek": [25, 55]},
            }
        ],
        "reklamy": [
            {
                "nazwa": "T01_hook_9x16_v1",
                "zestaw": "szeroko_PL_auto",
                "pliki": ["kreacje/film1.mp4"],
                "tekst": "Ile klientów ucieka Ci w nocy?",
                "naglowek": "Zespół AI dla firmy",
                "cta": "SIGN_UP",
                "url": "https://jarvo.pl/start",
                "utm": {"utm_source": "meta", "utm_medium": "paid"},
            }
        ],
    }


def _pliki_meta(**kampania):
    return {"kampania.json": _json(_meta(**kampania)), "kreacje/film1.mp4": b"x"}


def przypadki():
    # eksperyment: test_winner_clear, test_tie_and_too_early, test_cpa_burn_rule_and_determinism
    yield (
        "eksperyment",
        [],
        {},
        _json(
            {
                "metryka": "hook",
                "dni": 5,
                "warianty": [
                    {"nazwa": "A", "obejrzenia3s": 250, "wyswietlenia": 1500},
                    {"nazwa": "B", "obejrzenia3s": 480, "wyswietlenia": 1500},
                ],
            }
        ),
    )
    remis = {
        "metryka": "ctr",
        "dni": 7,
        "warianty": [
            {"nazwa": "A", "klikniecia": 15, "wyswietlenia": 1500},
            {"nazwa": "B", "klikniecia": 16, "wyswietlenia": 1500},
        ],
    }
    yield ("eksperyment", ["dane.json"], {"dane.json": _json(remis)}, b"")
    yield ("eksperyment", ["--json"], {}, _json({**remis, "dni": 2}))
    yield (
        "eksperyment",
        [],
        {},
        _json(
            {
                "metryka": "cpa",
                "dni": 5,
                "cel_cpa": 30,
                "warianty": [
                    {"nazwa": "A", "konwersje": 0, "wydatek": 70},
                    {"nazwa": "B", "konwersje": 4, "wydatek": 70},
                ],
            }
        ),
    )
    yield ("eksperyment", [], {}, b'{"metryka": "ctr",')

    # planer: test_planer_ladder i przykłady z dokumentacji
    yield (
        "planer",
        ["test", "--metryka", "hook", "--warianty", "5", "--budzet-dzienny", "100", "--dni", "7", "--bazowa", "0.25"],
        {},
        b"",
    )
    yield (
        "planer",
        ["test", "--metryka", "cpa", "--warianty", "4", "--budzet-dzienny", "30", "--dni", "5", "--cpa", "40"],
        {},
        b"",
    )
    yield (
        "planer",
        [
            "test",
            "--metryka",
            "hook",
            "--warianty",
            "5",
            "--budzet-dzienny",
            "100",
            "--dni",
            "7",
            "--bazowa",
            "0.25",
            "--json",
        ],
        {},
        b"",
    )
    yield (
        "planer",
        ["prognoza", "--budzet", "1500", "--dni", "14", "--cpm", "20", "--ctr", "0.012", "--cvr", "0.04"],
        {},
        b"",
    )
    yield (
        "planer",
        ["test", "--metryka", "hook", "--warianty", "1", "--budzet-dzienny", "100", "--dni", "7", "--bazowa", "0.25"],
        {},
        b"",
    )

    # eksport: test_export_meta_pl i test_export_google_title_rows
    meta_csv = (
        "Nazwa reklamy,Wydana kwota (PLN),Wyświetlenia,Kliknięcia linku,Wyniki,3-sekundowe odtworzenia filmu\n"
        'T01_a,"1 234,50",10000,120,6,2500\n'
        "T01_b,99.5,8000,--,0,1200\n"
    ).encode("utf-8")
    yield ("eksport", ["raport.csv"], {"raport.csv": meta_csv}, b"")
    grupuj_csv = (
        "Nazwa reklamy,Nazwa kampanii,Wydana kwota (PLN),Wyświetlenia,Kliknięcia linku,Wyniki\n"
        "T01_a,Kampania A,100,1000,10,1\n"
        "T01_b,Kampania A,50,500,5,0\n"
        "T02_a,Kampania B,25,250,2,1\n"
    ).encode("utf-8")
    yield ("eksport", ["grupuj.csv", "--grupuj", "kampania"], {"grupuj.csv": grupuj_csv}, b"")
    google_csv = (
        "Raport reklam\n"
        '"1 wrz 2026 - 29 wrz 2026"\n'
        "Ad group,Impr.,Clicks,Cost,Conversions\n"
        "Grupa A,5000,100,250.00,5.00\n"
        "Total: Account,5000,100,250.00,5.00\n"
    ).encode("utf-8")
    yield ("eksport", ["google.csv"], {"google.csv": google_csv}, b"")
    yield ("eksport", ["zle.csv"], {"zle.csv": b"kolumna1,kolumna2\nA,B\n"}, b"")

    # paczka: test_paczka_budzet_ponad_zgode_i_bez_daty_konca
    yield ("paczka", ["kampania.json", "--sprawdz", "--limit", "600"], _pliki_meta(), b"")
    yield ("paczka", ["kampania.json", "--sprawdz", "--limit", "700"], _pliki_meta(), b"")
    yield ("paczka", ["kampania.json", "--sprawdz"], _pliki_meta(do=None), b"")

    # test_paczka_meta_bledy_tresci
    spec = _meta()
    reklama = spec["reklamy"][0]
    reklama.update(
        url="http://jarvo.pl",
        cta="KUP",
        naglowek="",
        pliki=["kreacje/brak.mp4"],
        tekst="x" * 200,
    )
    yield ("paczka", ["kampania.json", "--sprawdz"], {"kampania.json": _json(spec)}, b"")

    # test_paczka_google_limity_twarde
    google = {
        "platforma": "google",
        "kampania": {
            "nazwa": "JARVO_google_leady_261015",
            "budzet": {"typ": "dzienny", "kwota": 40},
            "od": "2026-10-15",
            "do": "2026-10-24",
        },
        "zestawy": [
            {
                "nazwa": "asystent",
                "slowa_kluczowe": ["[asystent ai]"],
                "reklama": {
                    "naglowki": ["Asystent AI dla firmy", "x" * 31],
                    "opisy": ["Opis jeden.", "Opis jeden."],
                    "url": "https://jarvo.pl",
                },
            }
        ],
    }
    yield ("paczka", ["kampania.json", "--sprawdz"], {"kampania.json": _json(google)}, b"")

    # test_paczka_buduje_publikacje i błąd budżetu bez katalogu paczki
    yield ("paczka", ["kampania.json", "-o", "paczka", "--limit", "700"], _pliki_meta(), b"")
    yield ("paczka", ["kampania.json", "-o", "p2", "--limit", "500"], _pliki_meta(), b"")
    yield ("paczka", ["kampania.json"], _pliki_meta(), b"")
