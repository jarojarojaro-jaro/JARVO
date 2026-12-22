#!/usr/bin/env python3
"""Aplikacja Expo z szablonu JARVO: re-eksport z modułu natywnego jarvo_rdzen; logika w Rust
(rust/jarvo-narzedzia/src/profiles_aplikacja.rs, wiązanie rust/jarvo-py/src/profiles_aplikacja.rs)."""

import os as _os, sys as _sys
from pathlib import Path as _Path
_tu = _Path(__file__).resolve()
_app = _os.environ.get("JARVO_REPO")
if _tu.parts[-4:] == ('profiles', 'jarvo-mobile', 'scripts', 'aplikacja.py') and (_tu.parents[3] / "jarvo" / "__init__.py").is_file():
    _app = str(_tu.parents[3])
if _app and _app not in _sys.path:
    _sys.path.append(_app)

_sys.path.insert(0, str(_tu.parent))
import mobile_lib as ml  # noqa: E402, F401
import paczki  # noqa: E402, F401
import zgodnosc  # noqa: E402, F401

import jarvo.jarvo_rdzen.profiles_aplikacja as _rdzen  # noqa: E402
_rdzen.wypelnij(_rdzen, str(_tu))

from jarvo.jarvo_rdzen.profiles_aplikacja import (  # noqa: E402, F401
    BUNDLE_RE,
    DOCTOR,
    EAS,
    HEX_RE,
    KONFIGURACJA,
    MODUL_DO_KLUCZA,
    MODULY,
    SEKRETY,
    SLUG_RE,
    SZABLON,
    TRASY_DOMYSLNE,
    TU,
    WIERSZ_PRZYPOMNIEN,
    WYMAGANE,
    Blad,
    dostosuj,
    eas as _eas,
    eksport,
    expo_go,
    grupa_z_update,
    ikony,
    inicjaly,
    jarvo_app,
    kolory_ts,
    kontrast,
    link_aplikacji,
    link_hq,
    linki_expo_go,
    luminancja,
    main,
    nowa,
    paleta,
    podglad,
    projekt_expo,
    sprawdz,
    sprawdz_konfiguracje,
    strona_expo_go,
    serwer_spa,
    token_z_linku,
    ustaw,
    wczytaj_yaml,
    zasady_jarvo,
    zrzuty,
)

if __name__ == "__main__":
    _sys.exit(main())
