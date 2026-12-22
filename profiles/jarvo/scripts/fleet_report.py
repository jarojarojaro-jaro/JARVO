#!/usr/bin/env python3
"""Zbiera dane do porannego briefu (--mode daily) i przeglądu tygodnia (--mode weekly).

Skrypt przed turą crona: wypisuje zwięzły kontekst (bez modelu), a ostatnia linia to JSON
dla schedulera. Brief budzi Jarva zawsze, gdy jest cokolwiek do powiedzenia; pusty dzień → cisza.

Sekcja `agenci_biznesowi` (oba tryby, bez modelu): agenci z `marka` w state/wiedza-agenci.json, ich lejek
(workspaces/<agent>/lejek/lejek.json), rutyny (profiles/<agent>/cron/jobs.json), telefon (`profile` w <stan>/telefon.json
instalacji), brand kit (knowledge/brands/<marka>/BRAND.md) i linia zewnętrznej sesji Kernel (JARVO_KERNEL_STAN, domyślnie
~/kernel/stan.json; bez pliku bez linii). Braki opisuje jedną linią, nigdy nie przerywa raportu.

Tryb testowy: --fixture plik.json z {"tasks": [...], "shows": {id: show_json}, "index": "..."}.

Re-eksport z modułu natywnego jarvo.jarvo_rdzen.profiles_fleet_report. Logika:
rust/jarvo-narzedzia/src/profiles_fleet_report.rs, wiązanie z Pythonem: rust/jarvo-py/src/profiles_fleet_report.rs.
"""
import os as _os, sys as _sys
from pathlib import Path as _Path

_tu = _Path(__file__).resolve()
_app = _os.environ.get("JARVO_REPO")
if _tu.parts[-4:] == ('profiles', 'jarvo', 'scripts', 'fleet_report.py') and (_tu.parents[3] / "jarvo" / "__init__.py").is_file():
    _app = str(_tu.parents[3])
if _app and _app not in _sys.path:
    _sys.path.append(_app)

_sys.path.insert(0, str(_tu.parent))
import _sciezki  # noqa: E402,F401
import briefy  # noqa: E402,F401
import kopalnia  # noqa: E402,F401
import lekcje  # noqa: E402,F401
import liczby  # noqa: E402,F401
import poczekalnia  # noqa: E402,F401
import prosty  # noqa: E402,F401
import raport_strona  # noqa: E402,F401

from jarvo.jarvo_rdzen import profiles_fleet_report as _rdzen  # noqa: E402
from jarvo.jarvo_rdzen.profiles_fleet_report import (DAY, MISSIONS_DIR, agenci_biznesowi, load_live,  # noqa: E402,F401
                                                     pusto, summarize)

_ORYGINALY = {
    "liczby_policz": liczby.policz,
    "briefy_synchronizuj": briefy.synchronizuj,
    "briefy_otwarte": briefy.otwarte,
    "briefy_tydzien": briefy.tydzien,
    "prosty_tydzien": prosty.tydzien,
    "raport_strona_zapisz": raport_strona.zapisz,
}


def main(argv=None):
    return _rdzen.main(argv, modul=_sys.modules[__name__], oryginaly=_ORYGINALY)


if __name__ == "__main__":
    _sys.exit(main())
