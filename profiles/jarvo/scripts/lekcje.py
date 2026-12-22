#!/usr/bin/env python3
"""Księga lekcji floty bez modelu (0 tokenów): re-eksport z modułu natywnego jarvo_rdzen. Logika i opis pól:
rust/jarvo-narzedzia/src/profiles_lekcje.rs, wiązanie z Pythonem: rust/jarvo-py/src/profiles_lekcje.rs, budowa modułu:
rust/README.md.
"""
import os as _os, sys as _sys
from pathlib import Path as _Path
_tu = _Path(__file__).resolve()
_app = _os.environ.get("JARVO_REPO")
if _tu.parts[-4:] == ('profiles', 'jarvo', 'scripts', 'lekcje.py') and (_tu.parents[3] / "jarvo" / "__init__.py").is_file():
    _app = str(_tu.parents[3])
if _app and _app not in _sys.path:
    _sys.path.append(_app)

_sys.path.insert(0, str(_tu.parent))
import _sciezki  # noqa: E402, F401

from jarvo.jarvo_rdzen.profiles_lekcje import (DATA, DNI_WAZNOSCI, PROG, WAGI, WPIS, domyslne, main, ocen,  # noqa: E402,F401
                                               podsumuj, skutek, wczytaj)


if __name__ == "__main__":
    _sys.exit(main())
