"""Rozmówcy panelu w silniku (centrum §1, §3): re-eksport z modułu natywnego jarvo_rdzen.hq_rozmowcy.

Logika: rust/jarvo-rdzen/src/hq_rozmowcy.rs, wiązanie z Pythonem: rust/jarvo-py/src/hq_rozmowcy.rs,
budowa modułu: rust/README.md.
"""
import os as _os, sys as _sys
from pathlib import Path as _Path
_app = _os.environ.get("JARVO_REPO")
if not _app and _Path(__file__).resolve().parent.parts[-2:] == ("hq", "plugin"):
    _app = str(_Path(__file__).resolve().parents[2])
if _app and _app not in _sys.path:
    _sys.path.append(_app)
from jarvo.jarvo_rdzen.hq_rozmowcy import (AKTYWNE, DECYZJA, POWIADOM_PO_S, STANY, SYNCHRONIZUJ_S,  # noqa: F401
                                           TEMAT_S, TYLKO_DECYZJE, Any, Callable, Iterable, Mapping, Path, Serwis,
                                           _BLAD_KLASA, _MODEL_MILCZY, _MYSLNIK_RE, _SLAD_LINIA, do_rozmowy, re,
                                           time, zdanie_bledu)
