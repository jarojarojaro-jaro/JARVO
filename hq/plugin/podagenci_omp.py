"""Podagenci sesji omp rozmówców (Operator, Kernel) na żywo w panelu (docs/HQ.md „Podagenci omp”).

Re-eksport z modułu natywnego jarvo_rdzen; logika: rust/jarvo-rdzen/src/hq_podagenci_omp.rs, wiązanie z Pythonem:
rust/jarvo-py/src/hq_podagenci_omp.rs, budowa modułu: rust/README.md.
"""
import os as _os, sys as _sys
from pathlib import Path as _Path
_app = _os.environ.get("JARVO_REPO")
if not _app and _Path(__file__).resolve().parent.parts[-2:] == ("hq", "plugin"):
    _app = str(_Path(__file__).resolve().parents[2])
if _app and _app not in _sys.path:
    _sys.path.append(_app)
from jarvo.jarvo_rdzen.hq_podagenci_omp import (BEZ_PROC_S, CISZA_S, GLOWA, GORACE_S, KONIEC, NAZWA_RE,  # noqa: F401
                                                OKNO_MAKS, OKNO_START, POMIN, POMOCNICY_S, PO_KONCU_S, PRZOD,
                                                SPRAWDZ_S, STARY_S, TYL, ZIARNO_S, ZIMNE_OBIEG_S, Callable,
                                                Czujnik, Katalog, Path, Podagent, _CZAS, _Inotify, _MODEL,
                                                _NARZ, _POZIOM, _ROLA, _STOP, _TYP, _epoka, _linie, ctypes,
                                                datetime, math, os, re, struct, sys, time)
