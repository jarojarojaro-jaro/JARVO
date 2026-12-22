#!/usr/bin/env python3
"""Składa wyniki kart misji w jeden pakiet.

    python3 pack.py <katalog-misji> --out <katalog-wyjściowy> [--skip zlozenie]

Zbiera <katalog-misji>/<rola>/out/ (każda karta misji ma własny katalog roboczy), kopiuje do
<out>/pakiet/<rola>/, zapisuje MANIFEST.json (pliki, rozmiary, sha256) i tworzy <out>/pakiet.zip.
Nie zmienia treści plików. INDEX.md pisze agent (skill zlozenie-pakietu).
"""
import os as _os, sys as _sys
from pathlib import Path as _Path
_tu = _Path(__file__).resolve()
_app = _os.environ.get("JARVO_REPO")
if _tu.parts[-4:] == ('profiles', 'jarvo', 'scripts', 'pack.py') and (_tu.parents[3] / "jarvo" / "__init__.py").is_file():
    _app = str(_tu.parents[3])
if _app and _app not in _sys.path:
    _sys.path.append(_app)
from jarvo.jarvo_rdzen.profiles_pack import main, sha256, usun_katalog  # noqa: E402,F401

if __name__ == "__main__":
    _sys.exit(main())
