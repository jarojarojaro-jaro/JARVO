#!/usr/bin/env python3
"""Rozpoznanie nowego publicznego źródła danych (profiles/jarvo-lowca/scripts/zrodlo.py): re-eksport z modułu
natywnego jarvo_rdzen. Logika: rust/jarvo-narzedzia/src/profiles_zrodlo.rs, wiązanie z Pythonem:
rust/jarvo-py/src/profiles_zrodlo.rs, budowa modułu: rust/README.md."""

import os as _os, sys as _sys
from pathlib import Path as _Path
_tu = _Path(__file__).resolve()
_app = _os.environ.get("JARVO_REPO")
if _tu.parts[-4:] == ('profiles', 'jarvo-lowca', 'scripts', 'zrodlo.py') and (_tu.parents[3] / "jarvo" / "__init__.py").is_file():
    _app = str(_tu.parents[3])
if _app and _app not in _sys.path:
    _sys.path.append(_app)

import signal  # noqa: E402,F401
import subprocess  # noqa: E402,F401
_sys.path.insert(0, str(_tu.parent))
import lowca_lib as ll  # noqa: E402,F401
import strona  # noqa: E402,F401

from jarvo.jarvo_rdzen.profiles_zrodlo import (  # noqa: E402,F401
    analiza_har,
    cialo_zadania,
    czy_dane,
    dokumenty_json,
    drukuj_har,
    drukuj_roznice,
    drukuj_schemat,
    ksztalt,
    main,
    nagraj,
    nazwa_typu,
    roznice,
    schemat,
    schemat_zrodel,
    szablon,
    tresc,
    wczytaj_har,
    wpis,
    zaleznosci,
)

if __name__ == "__main__":
    # SIGPIPE tylko jako skrypt; main() wołane w cudzym procesie nie zmienia sygnałów.
    if hasattr(signal, "SIGPIPE"):
        signal.signal(signal.SIGPIPE, signal.SIG_DFL)
    _sys.exit(main())
