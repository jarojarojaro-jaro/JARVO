#!/usr/bin/env python3
"""Eksport CSV z Meta Ads Managera albo Google Ads → dane reklam (bez API i bez Skarbca).

Rozpoznaje nagłówki PL i EN (np. „Nazwa reklamy”/„Ad name”, „Wydana kwota (PLN)”/„Amount spent (PLN)”,
„Wyświetlenia”/„Impressions”/„Impr.”, „Kliknięcia linku”/„Link clicks”/„Clicks”, „Wyniki”/„Results”/„Conversions”,
„3-sekundowe odtworzenia filmu”/„3-second video plays”). Liczby z przecinkiem dziesiętnym, spacjami i „--” też.

  eksport.py raport.csv                          # tabela: wydatek, CTR, CPC, CPA, hook rate
  eksport.py raport.csv --json --metryka ctr     # wejście dla eksperyment.py (warianty = wiersze)
  eksport.py raport.csv --grupuj kampania        # suma po kampanii / zestawie / reklamie
Kod wyjścia: 0 = ok, 2 = nie rozpoznano kolumn.

Re-eksport z modułu natywnego jarvo_rdzen; logika: rust/jarvo-narzedzia/src/profiles_eksport.rs, wiązanie z Pythonem:
rust/jarvo-py/src/profiles_eksport.rs, budowa modułu: rust/README.md.
"""
import os as _os, sys as _sys
from pathlib import Path as _Path
_tu = _Path(__file__).resolve()
_app = _os.environ.get("JARVO_REPO")
if _tu.parts[-4:] == ('profiles', 'jarvo-ads', 'scripts', 'eksport.py') and (_tu.parents[3] / "jarvo" / "__init__.py").is_file():
    _app = str(_tu.parents[3])
if _app and _app not in _sys.path:
    _sys.path.append(_app)

from jarvo.jarvo_rdzen.profiles_eksport import (  # noqa: E402,F401
    LICZBOWE, POLA, czytaj, grupuj, liczba, main, mapuj, norm, sniff, wskazniki,
)

if __name__ == "__main__":
    raise SystemExit(main())
