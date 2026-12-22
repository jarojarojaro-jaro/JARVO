#!/usr/bin/env python3
"""Planer: czy test albo kampania przy danym budżecie coś rozstrzygnie i co przyniesie: re-eksport z modułu
natywnego jarvo_rdzen. Logika: rust/jarvo-narzedzia/src/profiles_planer.rs, wiązanie z Pythonem:
rust/jarvo-py/src/profiles_planer.rs, budowa modułu: rust/README.md.
"""
import os as _os, sys as _sys
from pathlib import Path as _Path
_tu = _Path(__file__).resolve()
_app = _os.environ.get("JARVO_REPO")
if _tu.parts[-4:] == ('profiles', 'jarvo-ads', 'scripts', 'planer.py') and (_tu.parents[3] / "jarvo" / "__init__.py").is_file():
    _app = str(_tu.parents[3])
if _app and _app not in _sys.path:
    _sys.path.append(_app)

from jarvo.jarvo_rdzen.profiles_planer import METR, Z, main, n_poisson, n_proporcje, prognoza, test  # noqa: F401

if __name__ == "__main__":
    raise SystemExit(main())
