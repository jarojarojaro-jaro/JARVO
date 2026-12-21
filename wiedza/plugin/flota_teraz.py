"""Blok „Teraz we flocie” przed turą agenta (hak `pre_llm_call` wtyczki jarvo-wiedza, docs/HQ.md „Oś floty”):
re-eksport z modułu natywnego jarvo_rdzen. Logika i opis: rust/jarvo-rdzen/src/wiedza_flota_teraz.rs, wiązanie z
Pythonem: rust/jarvo-py/src/wiedza_flota_teraz.rs, budowa modułu: rust/README.md.
"""
import os as _os, sys as _sys
from pathlib import Path as _Path
_app = _os.environ.get("JARVO_REPO")
if not _app and _Path(__file__).resolve().parent.parts[-2:] == ("wiedza", "plugin"):
    _app = str(_Path(__file__).resolve().parents[2])
if _app and _app not in _sys.path:
    _sys.path.append(_app)
from jarvo.jarvo_rdzen.wiedza_flota_teraz import (MAKS_LINII, NAGLOWEK, OKNO_S, Path, TWOJE, TYTUL_MAKS,  # noqa: F401
                                                   ZAJETY_S, Optional, _godz, _tytul, blok, json, sqlite3,
                                                   time, w_toku, zajete)
