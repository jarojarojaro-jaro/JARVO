"""Styl odpowiedzi floty: bez myślników, zadania z listy nazywamy zadaniami, a karty płatnicze kartami.
Re-eksport z modułu natywnego jarvo_rdzen; logika: rust/jarvo-logika-wiedzy/src/wiedza_styl.rs, wiązanie z Pythonem:
rust/jarvo-py/src/wiedza_styl.rs, budowa modułu: rust/README.md.
"""
import os as _os, sys as _sys
from pathlib import Path as _Path
_app = _os.environ.get("JARVO_REPO")
if not _app and _Path(__file__).resolve().parent.parts[-2:] == ("wiedza", "plugin"):
    _app = str(_Path(__file__).resolve().parents[2])
if not _app and _Path(__file__).resolve().parent.parts[-2:] in (("plugins", "jarvo-styl"), ("styl", "plugin")):
    _app = str(_Path(__file__).resolve().parents[2])
if _app and _app not in _sys.path:
    _sys.path.append(_app)
from jarvo.jarvo_rdzen.wiedza_styl import (  # noqa: E402,F401
    bez_karty, bez_myslnikow, powitanie_bez_imienia)
