#!/usr/bin/env python3
"""Paczka npm przed `npx expo install`: re-eksport z modułu natywnego jarvo_rdzen; logika w Rust
(rust/jarvo-narzedzia/src/profiles_paczki.rs, wiązanie rust/jarvo-py/src/profiles_paczki.rs)."""

import os as _os, sys as _sys
from pathlib import Path as _Path
_tu = _Path(__file__).resolve()
_app = _os.environ.get("JARVO_REPO")
if _tu.parts[-4:] == ('profiles', 'jarvo-mobile', 'scripts', 'paczki.py') and (_tu.parents[3] / "jarvo" / "__init__.py").is_file():
    _app = str(_tu.parents[3])
if _app and _app not in _sys.path:
    _sys.path.append(_app)

_sys.path.insert(0, str(_tu.parent))
import mobile_lib as ml  # noqa: E402, F401
import zgodnosc  # noqa: E402, F401

from jarvo.jarvo_rdzen.profiles_paczki import (  # noqa: E402, F401
    NAZWA_RE,
    POPULARNE,
    SKRYPTY,
    SZABLON,
    TU,
    main,
    nazwa_paczki,
    ocen,
    odleglosc1,
    podszycie,
    rejestr,
    zaleznosci,
    zaufane,
)

if __name__ == "__main__":
    _sys.exit(main())
