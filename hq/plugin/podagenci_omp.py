"""Podagenci sesji omp w panelu (docs/HQ.md „Podagenci omp”); logika: rust/jarvo-logika-panelu/src/hq_podagenci_omp.rs."""
import os as _os, sys as _sys
from pathlib import Path as _Path
_app = _os.environ.get("JARVO_REPO")
if not _app and _Path(__file__).resolve().parent.parts[-2:] == ("hq", "plugin"):
    _app = str(_Path(__file__).resolve().parents[2])
if _app and _app not in _sys.path:
    _sys.path.append(_app)
from jarvo.jarvo_rdzen.hq_podagenci_omp import (BEZ_PROC_S, CISZA_S, GLOWA, GORACE_S, KONIEC, NAZWA_RE,  # noqa: F401
                                                OKNO_MAKS, OKNO_START, POMIN, POMOCNICY_S, PO_KONCU_S, PRZOD,
                                                SPRAWDZ_S, STARY_S, TYL, ZIARNO_S, ZIMNE_OBIEG_S, Czujnik,
                                                Katalog, Podagent)
