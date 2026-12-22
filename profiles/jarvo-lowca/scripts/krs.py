#!/usr/bin/env python3
"""KRS (API Ministerstwa Sprawiedliwości, bez klucza): odpisy firm i dzienny biuletyn wpisów → sygnały Łowcy.

    krs.py odpis 0000019193 [1269896 …] [--json]           # dane firmy: NIP, PKD, adres, województwo, kapitał, e-mail, www
    krs.py biuletyn 2026-09-29 [--nowe] [--pkd 62,63.1] [--woj MAZOWIECKIE,PL12] [--limit 800] [-o sygnaly.jsonl]

`biuletyn`: podmioty z wpisem danego dnia (kilka tysięcy). Każdy odpis to jedno zapytanie (pauza LOWCA_PAUZA,
pamięć odpowiedzi), więc filtry i `--limit` trzymają koszt w ryzach. `--nowe`: tylko firmy zarejestrowane tego dnia
(numery KRS od najwyższych; koniec po 40 kolejnych starszych). Sygnały: `krs-nowa-firma` albo `krs-wpis`.
Nazwiska zarządu API maskuje: w odpisie są tylko funkcje. E-mail z KRS dostaje typ (ogólny, rolowy, osobowy).
"""
import os as _os, sys as _sys
from pathlib import Path as _Path
_tu = _Path(__file__).resolve()
_app = _os.environ.get("JARVO_REPO")
if _tu.parts[-4:] == ('profiles', 'jarvo-lowca', 'scripts', 'krs.py') and (_tu.parents[3] / "jarvo" / "__init__.py").is_file():
    _app = str(_tu.parents[3])
if _app and _app not in _sys.path:
    _sys.path.append(_app)

_sys.path.insert(0, str(_tu.parent))
import lowca_lib as ll  # noqa: E402,F401

from jarvo.jarvo_rdzen.profiles_krs import (API, KONIEC_NOWYCH, biuletyn, lista, main, normalizuj,  # noqa: E402,F401
                                           odpis, pasuje, sygnal, url_odpisu)

if __name__ == "__main__":
    _sys.exit(main())
