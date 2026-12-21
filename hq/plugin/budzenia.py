"""Wiersze budzenia kanbana w sesji członka wątku (docs/HQ.md „Rozmowy”): re-eksport z modułu natywnego
jarvo_rdzen. Logika: rust/jarvo-rdzen/src/hq_budzenia.rs, wiązanie z Pythonem: rust/jarvo-py/src/hq_budzenia.rs,
budowa modułu: rust/README.md.
"""
import os as _os, sys as _sys
from pathlib import Path as _Path
_app = _os.environ.get("JARVO_REPO")
if not _app and _Path(__file__).resolve().parent.parts[-2:] == ("hq", "plugin"):
    _app = str(_Path(__file__).resolve().parents[2])
if _app and _app not in _sys.path:
    _sys.path.append(_app)
from jarvo.jarvo_rdzen.hq_budzenia import (OPIS_ZDARZENIA, RUTYNA, STATUSY, STATUSY_EN, WYNIK, WZOR,  # noqa: F401
                                           UWAGI, ZDARZENIA_BUDZENIA, Any, Mapping, Path, _pierwsza_linia,
                                           formatuj_budzenie, json, parsuj, re, rutyna, sqlite3, zbierz_budzenia)
