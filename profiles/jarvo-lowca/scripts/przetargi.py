#!/usr/bin/env python3
"""Przetargi jako sygnały Łowcy: re-eksport z jarvo.jarvo_rdzen.profiles_przetargi.

Logika: rust/jarvo-narzedzia/src/profiles_przetargi.rs, wiązanie: rust/jarvo-py/src/profiles_przetargi.rs.
"""
import os as _os, sys as _sys
from pathlib import Path as _Path
_tu = _Path(__file__).resolve()
_app = _os.environ.get("JARVO_REPO")
if _tu.parts[-4:] == ('profiles', 'jarvo-lowca', 'scripts', 'przetargi.py') and (_tu.parents[3] / "jarvo" / "__init__.py").is_file():
    _app = str(_tu.parents[3])
if _app and _app not in _sys.path:
    _sys.path.append(_app)
_sys.path.insert(0, str(_tu.parent))
from jarvo.jarvo_rdzen.profiles_przetargi import (  # noqa: E402,F401
    BZP, BZP_LINK, CZAS_S, MAX_BZP, PAUZA_FRAZY_S, TED, bzp, bzp_sygnaly, cpv_kody, dni, ll, main,
    pasuje_cpv, sprawdz, ted, tekst,
)

if __name__ == "__main__":
    _sys.exit(main())
