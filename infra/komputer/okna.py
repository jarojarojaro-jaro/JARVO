"""Okna X11 pulpitu Komputera Jarva (docs/KOMPUTER.md §6): re-eksport z modułu natywnego jarvo_rdzen. Logika i opis:
rust/jarvo-logika-komputera/src/infra_okna.rs, wiązanie z Pythonem: rust/jarvo-py/src/infra_okna.rs, budowa modułu:
rust/README.md.
"""
import os as _os, sys as _sys
from pathlib import Path as _Path
_tu = _Path(__file__).resolve()
_app = _os.environ.get("JARVO_REPO")
if _tu.parts[-3:] == ('infra', 'komputer', 'okna.py') and (_tu.parents[2] / "jarvo").is_dir():
    _app = str(_tu.parents[2])
if _app and _app not in _sys.path:
    _sys.path.append(_app)
from jarvo.jarvo_rdzen.infra_okna import MAPA_WIDOCZNE, X11  # noqa: F401
