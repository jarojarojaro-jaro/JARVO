"""Przypadki porównania skryptów kontroli: check-models, check-pins i indeks_przewodnikow.

Każdy przypadek to (nazwa skryptu, argv bez nazwy programu, pliki w bieżącym katalogu, stdin).
Bez zewnętrznych usług: check-pins kończy się na pomocy albo błędzie argparse przed sięgnięciem do sieci;
indeks_przewodnikow dostaje lokalną atrapę `bin/git` i klon w bieżącym katalogu, a błąd (zły rev albo
zduplikowane id) zatrzymuje skrypt przed zapisem INDEX.tsv. check-models zawsze pobiera listę modeli
(fleet.yaml ma sędziów evals), więc nie ma dla niego przypadku offline.
"""

from __future__ import annotations

REV_LOCK = "4dd968349e54ca45a05dd5c818fb035c9054b022"
SHA_OBCY = "0123456789abcdef0123456789abcdef01234567"


def _git(sha: str) -> bytes:
    return f"#!/bin/sh\nprintf '%s\\n' '{sha}'\n".encode("utf-8")


def _git_otoczone(sha: str) -> bytes:
    return f"#!/bin/sh\nprintf '  %s  \\n\\n' '{sha}'\n".encode("utf-8")


def przypadki():
    # ------------------------------------------------------------ check-pins.py
    yield ("check-pins: help", ["--help"], {}, b"")
    yield ("check-pins: krotka_pomoc", ["-h"], {}, b"")
    yield ("check-pins: pomoc_po_opcji", ["--node", "22.0.0", "--help"], {}, b"")
    yield ("check-pins: node_bez_wartosci", ["--node"], {}, b"")
    yield ("check-pins: python_bez_wartosci", ["--python"], {}, b"")
    yield ("check-pins: skrot_python_bez_wartosci", ["--p"], {}, b"")
    yield ("check-pins: zla_opcja", ["--zly"], {}, b"")
    yield ("check-pins: nadmiarowy_arg", ["extra"], {}, b"")
    yield ("check-pins: podwojny_myslnik_z_arg", ["--", "extra"], {}, b"")
    yield ("check-pins: skrot_node_i_zla_opcja", ["--no", "22.0.0", "--zly"], {}, b"")
    yield (
        "check-pins: dwie_opcje_i_zla_opcja",
        ["--node", "22.0.0", "--python", "3.13", "--zly"],
        {},
        b"",
    )

    # ------------------------------------------------- indeks_przewodnikow.py
    yield ("indeks_przewodnikow: brak_argumentu", [], {}, b"")
    yield ("indeks_przewodnikow: dwa_argumenty", ["klon", "drugi"], {}, b"")
    yield ("indeks_przewodnikow: trzy_argumenty", ["a", "b", "c"], {}, b"")

    zly_rev = {
        "bin/git": _git(SHA_OBCY),
        "klon/README.md": b"# README\n",
        "klon/skills/modern-web-guidance/guides/ui/dialog.md": b"# Dialog\n\nOpis.\n",
    }
    yield ("indeks_przewodnikow: zly_rev", ["klon"], dict(zly_rev), b"")
    yield ("indeks_przewodnikow: zly_rev_ukosnik", ["klon/"], dict(zly_rev), b"")
    yield (
        "indeks_przewodnikow: zly_rev_otoczony_spacjami",
        ["klon"],
        {
            "bin/git": _git_otoczone(SHA_OBCY),
            "klon/README.md": b"# README\n",
        },
        b"",
    )
    yield (
        "indeks_przewodnikow: unicode_punkt16",
        ["klon"],
        {
            "bin/git": _git(REV_LOCK),
            "klon/README.md": "- **[dialog](https://example.com/dialog)**: Dialog opis\n".encode("utf-8"),
            "klon/skills/modern-web-guidance/guides/ui/dialog.md": (
                "# Dialog\n\n- \x1cLista\u00a0element ⚠️ m² 3½ e\u0301\n\n1.\u00a0Numer\n\nPierwsze zdanie.\n"
            ).encode("utf-8"),
        },
        b"",
    )
    yield (
        "indeks_przewodnikow: duplikaty_id",
        ["klon"],
        {
            "bin/git": _git(REV_LOCK),
            "klon/README.md": b"- **[dialog](https://example.com/dialog)**: Dialog opis\n",
            "klon/skills/modern-web-guidance/guides/ui/dialog.md": b"# Dialog\n\nPierwsze zdanie.\n",
            "klon/skills/modern-web-guidance/guides/forms/dialog.md": b"# Dialog formularza\n\nInne zdanie.\n",
            "klon/skills/modern-web-guidance/guides/ui/popover.md": b"# Popover\n\nOpis.\n",
        },
        b"",
    )
