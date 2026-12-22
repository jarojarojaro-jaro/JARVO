#!/usr/bin/env python3
"""Archiwum briefów w skarbcu (profiles/jarvo/scripts/briefy.py): re-eksport z modułu natywnego jarvo_rdzen.
Logika: rust/jarvo-narzedzia/src/profiles_briefy.rs, wiązanie z Pythonem: rust/jarvo-py/src/profiles_briefy.rs,
budowa modułu: rust/README.md."""
import os as _os, sys as _sys
from pathlib import Path as _Path

_tu = _Path(__file__).resolve()
_app = _os.environ.get("JARVO_REPO")
if _tu.parts[-4:] == ('profiles', 'jarvo', 'scripts', 'briefy.py') and (_tu.parents[3] / "jarvo" / "__init__.py").is_file():
    _app = str(_tu.parents[3])
if _app and _app not in _sys.path:
    _sys.path.append(_app)

_sys.path.insert(0, str(_tu.parent))
import _sciezki  # noqa: E402, F401

from jarvo.jarvo_rdzen.profiles_briefy import (  # noqa: E402, F401
    BLOK_RAPORTU, CYTAT, DNI_OTWARTYCH, DNI_USTALONYCH, FOLDER, NAZWA_WYJSCIA, NAGLOWEK_DECYZJI, NIE_SLOWA,
    NUMER_BRIEFU, POZYCJA, POWTORKA, PROG_PODOBNE, RUTYNY, SEGMENT, WIERSZ, decyzje, filtruj_brief, identyfikator,
    juz_ustalona, main, notatka, odpowiedz, odpowiedz_z_wiadomosci, otwarte, podobne, przypisz, synchronizuj,
    tydzien, ustalone, wyjscia_domyslne, zapisz_odpowiedz,
)

if __name__ == "__main__":
    _sys.exit(main())
