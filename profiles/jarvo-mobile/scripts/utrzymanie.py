#!/usr/bin/env python3
"""Utrzymanie aplikacji po wydaniu: re-eksport z modułu natywnego jarvo_rdzen. Logika i opis: rust/jarvo-narzedzia/src/
profiles_utrzymanie.rs, wiązanie z Pythonem: rust/jarvo-py/src/profiles_utrzymanie.rs, budowa modułu: rust/README.md.
"""
import os as _os, sys as _sys
from pathlib import Path as _Path
_tu = _Path(__file__).resolve()
_app = _os.environ.get("JARVO_REPO")
if _tu.parts[-4:] == ('profiles', 'jarvo-mobile', 'scripts', 'utrzymanie.py') and (_tu.parents[3] / "jarvo" / "__init__.py").is_file():
    _app = str(_tu.parents[3])
if _app and _app not in _sys.path:
    _sys.path.append(_app)

_sys.path.insert(0, str(_tu.parent))
import mobile_lib as ml  # noqa: E402,F401
import wydanie  # noqa: E402,F401

from jarvo.jarvo_rdzen.profiles_utrzymanie import (  # noqa: E402,F401
    OGOLNIKI,
    TARGET_SDK_2026,
    TU,
    XCODE_2026,
    aktualizacja,
    ics,
    kalendarz,
    main,
    runtime,
    sdk,
    sdk_z_npm,
    stan,
    terminy,
)

if __name__ == "__main__":
    _sys.exit(main())
