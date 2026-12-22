#!/usr/bin/env python3
"""Bramka aplikacji: werdykt z kontroli kodu, zrzutów, testów wrogich (web, Android, iOS) i oceny rubryką.
Re-eksport z modułu natywnego jarvo_rdzen; logika: rust/jarvo-narzedzia/src/profiles_bramka.rs,
wiązanie z Pythonem: rust/jarvo-py/src/profiles_bramka.rs, budowa modułu: rust/README.md.
"""

import os as _os, sys as _sys
from pathlib import Path as _Path

_tu = _Path(__file__).resolve()
_app = _os.environ.get("JARVO_REPO")
if _tu.parts[-4:] == ('profiles', 'jarvo-mobile', 'scripts', 'bramka.py') and (_tu.parents[3] / "jarvo" / "__init__.py").is_file():
    _app = str(_tu.parents[3])
if _app and _app not in _sys.path:
    _sys.path.append(_app)

_sys.path.insert(0, str(_tu.parent))

from jarvo.jarvo_rdzen.profiles_bramka import (  # noqa: E402, F401
    MAKS_RUND,
    OSIE,
    ocena_szablon,
    werdykt,
    werdykt_md,
)
from jarvo.jarvo_rdzen.profiles_bramka import main as _main, wrogie_web as _wrogie_web


def wrogie_web(app, trasy):
    """Warstwa web na eksporcie z dist-web (serwer zrzutów z aplikacja.py, bez HQ)."""
    return _wrogie_web(app, trasy, plik_skryptu=__file__)


def main(argv=None):
    return _main(argv, plik_skryptu=__file__)


if __name__ == "__main__":
    _sys.exit(main())
