#!/usr/bin/env python3
"""Strona firmy: kontakt, który firma sama opublikowała, kariera, technologia i odcisk strony (do wykrywania zmian).

Re-eksport z modułu natywnego jarvo_rdzen; logika: rust/jarvo-narzedzia/src/profiles_strona.rs, wiązanie z Pythonem:
rust/jarvo-py/src/profiles_strona.rs, budowa modułu: rust/README.md.
"""

import os as _os, sys as _sys
from pathlib import Path as _Path
_tu = _Path(__file__).resolve()
_app = _os.environ.get("JARVO_REPO")
if _tu.parts[-4:] == ('profiles', 'jarvo-lowca', 'scripts', 'strona.py') and (_tu.parents[3] / "jarvo" / "__init__.py").is_file():
    _app = str(_tu.parents[3])
if _app and _app not in _sys.path:
    _sys.path.append(_app)

_sys.path.insert(0, str(_tu.parent))
import lowca_lib as ll  # noqa: E402,F401

from jarvo.jarvo_rdzen.profiles_strona import (  # noqa: E402,F401
    BLOKI,
    FORMULARZ,
    IDENTYFIKATORY,
    INLINE,
    KARIERA,
    K_NIP,
    K_TEL,
    K_TEKST,
    ODSTEP,
    PODSTRONY,
    RSC,
    SKRYPT,
    SOCIAL,
    TECH,
    TYPY_NIE_FIRMA,
    Czytnik,
    czytaj,
    dolacz_ukryte,
    kontakt,
    kontekst,
    ladunki,
    main,
    odcisk,
    robots,
    zbierz_ukryte,
)

if __name__ == "__main__":
    _sys.exit(main())
