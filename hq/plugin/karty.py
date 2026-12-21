"""Karty pracy w wątku (docs/HQ.md „Rozmowy”, „Karty pracy”): re-eksport z modułu natywnego jarvo_rdzen.
Logika: rust/jarvo-rdzen/src/hq_karty.rs, wiązanie z Pythonem: rust/jarvo-py/src/hq_karty.rs, budowa: rust/README.md.
"""
import os as _os, sys as _sys
from pathlib import Path as _Path
_app = _os.environ.get("JARVO_REPO")
if not _app and _Path(__file__).resolve().parent.parts[-2:] == ("hq", "plugin"):
    _app = str(_Path(__file__).resolve().parents[2])
if _app and _app not in _sys.path:
    _sys.path.append(_app)

from jarvo.jarvo_rdzen.hq_karty import (ID_RE, NAJWIECEJ, OKNO_SESJI, KROKI_PRZEBIEGU, NOTATKA_MAKS,  # noqa: F401
                                        PODSUMOWANIE_MAKS, Any, Callable, Iterable, Path, _etap, _json, _ostatni_krok,
                                        _pliki, _polacz, _przytnij, _sesja_przebiegu, json, poprawne_id, przebieg, re,
                                        sqlite3, stan_kart)
