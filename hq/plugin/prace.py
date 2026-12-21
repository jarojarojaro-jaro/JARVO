"""Praca floty widziana z aplikacji Jarvo (docs/HQ.md „Rozmowy”): re-eksport z modułu natywnego
jarvo.jarvo_rdzen.hq_prace. Logika: rust/jarvo-rdzen/src/hq_prace.rs, wiązanie z Pythonem:
rust/jarvo-py/src/hq_prace.rs, budowa modułu: rust/README.md.
"""
import os as _os, sys as _sys
from pathlib import Path as _Path
_app = _os.environ.get("JARVO_REPO")
if not _app and _Path(__file__).resolve().parent.parts[-2:] == ("hq", "plugin"):
    _app = str(_Path(__file__).resolve().parents[2])
if _app and _app not in _sys.path:
    _sys.path.append(_app)
from jarvo.jarvo_rdzen.hq_prace import (  # noqa: F401
    OPIS_MAKS,
    Iterable,
    Mapping,
    Path,
    json,
    karty_w_toku,
    os,
    praca,
    sqlite3,
    time,
    zapisz,
)
