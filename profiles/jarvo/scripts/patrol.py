#!/usr/bin/env python3
"""Patrol floty Jarvo: re-eksport z modułu natywnego jarvo_rdzen.

Logika: rust/jarvo-narzedzia/src/profiles_patrol.rs, wiązanie z Pythonem: rust/jarvo-py/src/profiles_patrol.rs,
budowa modułu: rust/README.md.
"""
import os as _os, sys as _sys
from pathlib import Path as _Path

_tu = _Path(__file__).resolve()
_app = _os.environ.get("JARVO_REPO")
if _tu.parts[-4:] == ('profiles', 'jarvo', 'scripts', 'patrol.py') and (_tu.parents[3] / "jarvo" / "__init__.py").is_file():
    _app = str(_tu.parents[3])
if _app and _app not in _sys.path:
    _sys.path.append(_app)

_sys.path.insert(0, str(_tu.parent))
import _sciezki  # noqa: E402, F401

from jarvo.jarvo_rdzen.profiles_patrol import (  # noqa: E402, F401
    CHECK_LOOP_MIN, CHECK_LOOP_ROUNDS, MISSIONS_DIR, READY_STALE_MIN, REALERT_HOURS, REVIEW_STALE_MIN,
    RUNNING_STALE_MIN, STATE_FILE, analyze, check_loop, load_live, ma_raport, main, parse_index, render, select_new,
    update_state,
)

if __name__ == "__main__":
    _sys.exit(main())
