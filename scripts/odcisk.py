#!/usr/bin/env python3
"""Odcisk wersji plików, do której przypinamy zgodę A2 (publikacja, wdrożenie, wysyłka, wydatek).

Zgoda człowieka dotyczy dokładnie tej wersji: wykonawca podaje odcisk, prosząc o zgodę, a przed akcją sprawdza,
że pliki się nie zmieniły. Poprawka po zgodzie zmienia odcisk, więc wymaga nowej zgody (za ECC operator-approval-loop).

  python3 scripts/odcisk.py out/do-publikacji out/kalendarz.csv
  python3 scripts/odcisk.py out/site/dist --sprawdz 3f9c0a1b2d4e     # 0 = ta sama wersja, 1 = zmiana

Odcisk = pierwsze 12 znaków SHA-256 z listy (ścieżka względna, zawartość) wszystkich plików, posortowanej.
Pliki systemowe (.DS_Store, __pycache__) nie wchodzą do odcisku.
"""

import os as _os, sys as _sys
from pathlib import Path as _Path
_tu = _Path(__file__).resolve()
_app = _os.environ.get("JARVO_REPO")
if _tu.parts[-2:] == ('scripts', 'odcisk.py') and (_tu.parents[1] / "jarvo").is_dir():
    _app = str(_tu.parents[1])
if _app and _app not in _sys.path:
    _sys.path.append(_app)

from jarvo.jarvo_rdzen.scripts_odcisk import DLUGOSC, POMIN, main, odcisk, pliki  # noqa: F401

if __name__ == "__main__":
    _sys.exit(main())
