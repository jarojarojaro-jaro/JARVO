#!/usr/bin/env python3
"""CEIDG (Hurtownia danych CEIDG i Biznes.gov.pl, API v3, darmowy token): jednoosobowe działalności → sygnały Łowcy.

Re-eksport z modułu natywnego jarvo_rdzen; logika: rust/jarvo-narzedzia/src/profiles_ceidg.rs, wiązanie z Pythonem:
rust/jarvo-py/src/profiles_ceidg.rs, budowa modułu: rust/README.md.
"""
import os as _os, sys as _sys
from pathlib import Path as _Path
_tu = _Path(__file__).resolve()
_app = _os.environ.get("JARVO_REPO")
if _tu.parts[-4:] == ('profiles', 'jarvo-lowca', 'scripts', 'ceidg.py') and (_tu.parents[3] / "jarvo" / "__init__.py").is_file():
    _app = str(_tu.parents[3])
if _app and _app not in _sys.path:
    _sys.path.append(_app)

_sys.path.insert(0, str(_tu.parent))
import lowca_lib as ll  # noqa: E402, F401

from jarvo.jarvo_rdzen.profiles_ceidg import (  # noqa: E402, F401
    API, GDZIE_TOKEN, GUID_RE, MAX_MB, MAX_PAUZA_429_S, NOWA_DNI, ODSTEP_S, PARTIA_IDS, PAUZA_429_S,
    PAUZY_5XX, PKD_RE, PROBY_429, STATUSY, STRONA, TEST_NIP, WPIS, WYSZUKIWARKA, ZGODA, BladTokenu,
    BladZapytania, Klient, bez_tokenu, cmd_firma, cmd_sprawdz, cmd_szukaj, filtry_z, firma, linia, lista,
    main, normalizuj, nowa, parametry, pasuje, szczegoly, sygnal, szukaj, token, wygasa, z_pliku,
)

if __name__ == "__main__":
    _sys.exit(main())
