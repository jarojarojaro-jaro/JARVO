"""Przypadki porównania silnika pulpitu: `pulpit/plugin/silnik.py` (`jarvo skrypt silnik`).

Każdy przypadek to `(etykieta, argv bez nazwy programu, pliki w bieżącym katalogu, stdin)`.
Bez X11, telefonów, sieci i usług: przy braku `gi` w venv flota-03 oryginał i Rust kończą na tym samym
błędzie startu `pulpit niedostępny: No module named 'gi'` (kod 1), a podane niżej pakiety JSON i pliki
utrwalają kształt protokołu, walidacji akcji oraz atrap procesów. Żaden przypadek nie pomija wyświetlacza
w argumentach, żeby nie sięgnąć domyślnego `:0`.
"""

from __future__ import annotations

import json


def _json(*komendy: dict) -> bytes:
    return "".join(json.dumps(k, ensure_ascii=False) + "\n" for k in komendy).encode("utf-8")


def _atrapy() -> dict[str, bytes]:
    return {
        "bin/gimp": b"#!/bin/sh\necho 'atrapa gimp'\n",
        "bin/firefox": b"#!/bin/sh\necho 'atrapa firefox'\n",
        "bin/kdenlive": b"#!/bin/sh\necho 'atrapa kdenlive'\n",
        "dane/ekran.json": b'{"szer": 1920, "wys": 1080}\n',
        "dane/akcje.json": b'{"akcje": ["zobacz", "klik", "pisz", "klawisz", "okna", "kroki"]}\n',
    }


def przypadki():
    # argparse/help/błędy: silnik.py nie ma argparse, pierwszy argument to nazwa ekranu.
    yield ("silnik: help", ["--help"], {}, b"")
    yield ("silnik: krotka_pomoc", ["-h"], {}, b"")
    yield ("silnik: nieznany_argument", ["--nieznane=x"], {}, b"")
    yield ("silnik: nieznany_argument_unicode", ["--nieznane=żółć"], {}, b"")
    yield ("silnik: wyswietlacz_brak", [":98765"], {}, b"")
    yield ("silnik: wyswietlacz_pusty", [""], {}, b"")
    yield ("silnik: wyswietlacz_spacja", [" "], {}, b"")
    yield ("silnik: wyswietlacz_dlugi", [":99" + "0" * 80], {}, b"")
    yield ("silnik: dodatkowe_argumenty", [":98765", "--help", "x"], {}, b"")

    # syntetyczne dane wejściowe i walidacja akcji (protokół JSON Lines).
    yield ("silnik: stdin_zly_json", [":98765"], {}, b'{"a":')
    yield ("silnik: stdin_pusty_wiersz", [":98765"], {}, b"\n")
    yield ("silnik: akcja_nieznana", [":98765"], {}, _json({"id": 1, "argumenty": {"akcja": "rm"}}))
    yield ("silnik: akcja_brak_argumentow", [":98765"], {}, _json({"id": 2, "argumenty": {}}))
    yield (
        "silnik: walidacja_klik_brak_celu",
        [":98765"],
        {},
        _json({"id": 3, "argumenty": {"akcja": "klik"}}),
    )
    yield (
        "silnik: walidacja_pisz_pusty",
        [":98765"],
        {},
        _json({"id": 4, "argumenty": {"akcja": "pisz", "tekst": ""}}),
    )
    yield (
        "silnik: walidacja_pisz_za_dlugi",
        [":98765"],
        {},
        _json({"id": 5, "argumenty": {"akcja": "pisz", "tekst": "a" * 5001}}),
    )
    yield (
        "silnik: walidacja_kroki_pusta",
        [":98765"],
        {},
        _json({"id": 6, "argumenty": {"akcja": "kroki", "kroki": []}}),
    )
    yield (
        "silnik: walidacja_kroki_za_duzo",
        [":98765"],
        {},
        _json({"id": 7, "argumenty": {"akcja": "kroki", "kroki": [{"akcja": "klik", "numer": i} for i in range(21)]}}),
    )
    yield (
        "silnik: walidacja_kroki_zly_krok",
        [":98765"],
        {},
        _json({"id": 8, "argumenty": {"akcja": "kroki", "kroki": [{"akcja": "zobacz"}]}}),
    )
    yield (
        "silnik: walidacja_uruchom_nieznany",
        [":98765"],
        {},
        _json({"id": 9, "argumenty": {"akcja": "uruchom", "program": "rm"}}),
    )
    yield (
        "silnik: walidacja_uruchom_opcja",
        [":98765"],
        {},
        _json({"id": 10, "argumenty": {"akcja": "uruchom", "program": "gimp", "argumenty": ["-e", "x"]}}),
    )
    yield (
        "silnik: walidacja_obszar_zly",
        [":98765"],
        {},
        _json({"id": 11, "argumenty": {"akcja": "zobacz", "obszar": [1, 2]}}),
    )
    yield (
        "silnik: walidacja_klawisz_zakazany",
        [":98765"],
        {},
        _json({"id": 12, "argumenty": {"akcja": "klawisz", "klawisz": "ctrl+alt+t"}}),
    )
    yield (
        "silnik: walidacja_argumenty_lista",
        [":98765"],
        {},
        _json({"id": 13, "argumenty": [1, 2]}),
    )
    yield (
        "silnik: syntetyczne_akcje",
        [":98765"],
        {},
        _json(
            {"id": 14, "argumenty": {"akcja": "zobacz", "maks": 20}},
            {"id": 15, "argumenty": {"akcja": "klik", "numer": 4}},
            {"id": 16, "argumenty": {"akcja": "pisz", "tekst": "Zażółć gęślą jaźń"}},
            {"id": 17, "argumenty": {"akcja": "klawisz", "klawisz": "ctrl+s"}},
            {"id": 18, "argumenty": {"akcja": "kroki", "kroki": [{"akcja": "czekaj", "sekundy": 0.1}]}},
            {"id": 19, "argumenty": {"akcja": "stan"}},
        ),
    )

    # atrapy procesów i syntetyczne pliki (nie są uruchamiane bez ekranu).
    yield (
        "silnik: atrapy_procesow",
        [":98765"],
        _atrapy(),
        _json(
            {"id": 20, "argumenty": {"akcja": "uruchom", "program": "gimp", "sekundy": 1}},
            {"id": 21, "argumenty": {"akcja": "uruchom", "program": "firefox", "argumenty": ["dane/ekran.json"], "sekundy": 1}},
            {"id": 22, "argumenty": {"akcja": "uruchom", "program": "kdenlive", "polecenie": ["./bin/kdenlive"], "sekundy": 1}},
        ),
    )
    yield ("silnik: syntetyczne_pliki", [":98765"], _atrapy(), b"")
