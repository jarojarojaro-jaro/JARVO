"""Wspólne narzędzia Twórcy aplikacji: grzeczne HTTP, daty, wynik kontroli i zapis raportów. Re-eksport z modułu
natywnego jarvo_rdzen; logika: rust/jarvo-narzedzia/src/profiles_mobile_lib.rs, wiązanie z Pythonem:
rust/jarvo-py/src/profiles_mobile_lib.rs, budowa modułu: rust/README.md.
"""
import os as _os, sys as _sys
from pathlib import Path as _Path
_tu = _Path(__file__).resolve()
_app = _os.environ.get("JARVO_REPO")
if _tu.parts[-4:] == ('profiles', 'jarvo-mobile', 'scripts', 'mobile_lib.py') and (_tu.parents[3] / "jarvo" / "__init__.py").is_file():
    _app = str(_tu.parents[3])
if _app and _app not in _sys.path:
    _sys.path.append(_app)

import datetime as dt

from jarvo.jarvo_rdzen.profiles_mobile_lib import (  # noqa: F401
    CACHE,
    DZIS,
    EAS_CLI,
    LIMITY_ZWALNIAJ,
    LICZNIK,
    MIESIACE_PL,
    OZNAKI_BLOKADY,
    PAUZA_S,
    PAUZY_HOSTOW,
    UA,
    WAGA,
    ZNAK,
    ZNAKI_CMD,
    Blokada,
    Kontrola,
    Odpowiedz,
    bez_wsadu,
    czytaj_json,
    data_iso,
    data_pl,
    dni_temu,
    domena,
    json_z,
    md_komorka,
    obraz,
    pobierz,
    podsumowanie,
    polecenie,
    program,
    strona_glowna,
    wolno,
    zapisz,
)
