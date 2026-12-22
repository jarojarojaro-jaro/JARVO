#!/usr/bin/env python3
"""Prosty polski bez modelu (profiles/jarvo/scripts/prosty.py): re-eksport z modułu natywnego jarvo_rdzen.
Logika: rust/jarvo-narzedzia/src/profiles_prosty.rs, wiązanie z Pythonem: rust/jarvo-py/src/profiles_prosty.rs,
budowa modułu: rust/README.md."""
import os as _os, sys as _sys
from pathlib import Path as _Path
_tu = _Path(__file__).resolve()
_app = _os.environ.get("JARVO_REPO")
if _tu.parts[-4:] == ('profiles', 'jarvo', 'scripts', 'prosty.py') and (_tu.parents[3] / "jarvo" / "__init__.py").is_file():
    _app = str(_tu.parents[3])
if _app and _app not in _sys.path:
    _sys.path.append(_app)

_sys.path.insert(0, str(_tu.parent))
import _sciezki  # noqa: E402, F401

SLOWNIK_MD = _tu.parent.parent / "skills" / "fleet" / "prosty-polski" / "references" / "slownik.md"

from jarvo.jarvo_rdzen.profiles_prosty import (AKAPIT_MAX, BIERNA, KONIEC, LANCUCH_MAX, LISTA, POMIJAJ,  # noqa: E402, F401
                                               POMIJANE_ZRODLA, RZECZOWNIK, SKROTY, akapity,
                                               wiadomosci_tygodnia, zdania)
from jarvo.jarvo_rdzen.profiles_prosty import main as _main, slownik as _slownik, sprawdz as _sprawdz  # noqa: E402
from jarvo.jarvo_rdzen.profiles_prosty import tydzien as _tydzien  # noqa: E402


def slownik(md=SLOWNIK_MD):
    return _slownik(md, plik_skryptu=__file__)


def sprawdz(tekst, slow=None):
    return _sprawdz(tekst, slow, plik_skryptu=__file__)


def tydzien(dane, now, dni=7):
    return _tydzien(dane, now, dni, plik_skryptu=__file__)


def main(argv=None):
    return _main(argv, plik_skryptu=__file__)


if __name__ == "__main__":
    _sys.exit(main())
