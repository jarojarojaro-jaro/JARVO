"""Narzędzie `pobierz_link` (skill Jarva `skrzynka-linkow`): link od właściciela → treść do analizy, bez terminala.

Re-eksport z modułu natywnego jarvo_rdzen. Logika: rust/jarvo-rdzen/src/wiedza_linki.rs, wiązanie z Pythonem:
rust/jarvo-py/src/wiedza_linki.rs, budowa modułu: rust/README.md.
"""
from __future__ import annotations
import os as _os, sys as _sys
from pathlib import Path as _Path
_app = _os.environ.get("JARVO_REPO")
if not _app and _Path(__file__).resolve().parent.parts[-2:] == ("wiedza", "plugin"):
    _app = str(_Path(__file__).resolve().parents[2])
if _app and _app not in _sys.path:
    _sys.path.append(_app)

_HERE = _Path(__file__).resolve().parent

from jarvo.jarvo_rdzen.wiedza_linki import (CZAS, CZAS_FILMU, MAX_LINKOW, MAX_WYNIKU, Path, SCHEMA, SKRYPT,  # noqa: F401
                                            _blad, _klucz_linku, _korzen, _zbinduj, json, obsluz, os,
                                            python_narzedzi, re, skrypt, subprocess, sys, znane)
_zbinduj(globals())
