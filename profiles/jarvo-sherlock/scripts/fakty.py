#!/usr/bin/env python3
"""Brief do filmu (`out/fakty.json`): re-eksport z modułu natywnego jarvo_rdzen; logika w Rust
(rust/jarvo-narzedzia/src/profiles_fakty.rs, wiązanie rust/jarvo-py/src/profiles_fakty.rs)."""

import os as _os, sys as _sys
from pathlib import Path as _Path

_tu = _Path(__file__).resolve()
_app = _os.environ.get("JARVO_REPO")
if _tu.parts[-4:] == ('profiles', 'jarvo-sherlock', 'scripts', 'fakty.py') and (_tu.parents[3] / "jarvo" / "__init__.py").is_file():
    _app = str(_tu.parents[3])
if _app and _app not in _sys.path:
    _sys.path.append(_app)

from jarvo.jarvo_rdzen.profiles_fakty import (ANALOGII_CEL, LICZBY_NA_DLUGOSC, MNOZNIKI,  # noqa: E402
                                              SLOWNICZEK_MAX, TIERY, WERSJA, ZNACZNIK, liczby, main, sprawdz,
                                              szablon, wartosc_w_tekscie, zakres_liczb)

if __name__ == "__main__":
    _sys.exit(main())
