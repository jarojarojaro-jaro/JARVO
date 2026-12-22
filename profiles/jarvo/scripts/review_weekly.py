#!/usr/bin/env python3
"""Wrapper crona: dane do przeglądu tygodnia (fleet_report.py --mode weekly).

Re-eksport z modułu natywnego jarvo.jarvo_rdzen.profiles_review_weekly. Logika:
rust/jarvo-narzedzia/src/profiles_review_weekly.rs, wiązanie z Pythonem: rust/jarvo-py/src/profiles_review_weekly.rs.
"""
import os as _os, sys as _sys
from pathlib import Path as _Path
_tu = _Path(__file__).resolve()
_app = _os.environ.get("JARVO_REPO")
if _tu.parts[-4:] == ('profiles', 'jarvo', 'scripts', 'review_weekly.py') and (_tu.parents[3] / "jarvo" / "__init__.py").is_file():
    _app = str(_tu.parents[3])
if _app and _app not in _sys.path:
    _sys.path.append(_app)

_sys.path.insert(0, str(_tu.parent))
import fleet_report  # noqa: E402, F401

from jarvo.jarvo_rdzen.profiles_review_weekly import main  # noqa: E402, F401

if __name__ == "__main__":
    _sys.exit(main())
