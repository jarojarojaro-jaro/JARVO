#!/usr/bin/env python3
"""Mapa kodu (graf wywołań) dla dużego, istniejącego repo. Re-eksport z modułu natywnego
jarvo.jarvo_rdzen.shared_graf_kodu; logika: rust/jarvo-narzedzia/src/shared_graf_kodu.rs, wiązanie:
rust/jarvo-py/src/shared_graf_kodu.rs.
"""

import os as _os, sys as _sys
from pathlib import Path as _Path

_tu = _Path(__file__).resolve()
_app = _os.environ.get("JARVO_REPO")
if _tu.parts[-5:] == ('shared', 'skills', 'graf-kodu', 'scripts', 'graf_kodu.py') and (_tu.parents[4] / "jarvo").is_dir():
    _app = str(_tu.parents[4])
if _app and _app not in _sys.path:
    _sys.path.append(_app)

from jarvo.jarvo_rdzen.shared_graf_kodu import (SHA256, URL, VERSION, arch, binary, ensure, env, home, main,
                                                project, run, trace)

if __name__ == "__main__":
    _sys.exit(main())
