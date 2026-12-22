#!/usr/bin/env python3
"""Werdykt testu reklam (A/B/C/...): P(najlepszy), oczekiwana strata, przedział, decyzja.

Wejście: JSON (plik albo stdin), np. wynik `eksport.py --json`:
  {"metryka": "ctr", "dni": 5, "min_dni": 4,
   "warianty": [{"nazwa": "A", "wyswietlenia": 3100, "klikniecia": 40, "obejrzenia3s": 900,
                 "konwersje": 3, "wydatek": 62.0}, ...]}

Metryki (im wyżej, tym lepiej; CPA liczymy jako wyniki na złotówkę i odwracamy przy wypisie):
  hook = obejrzenia3s / wyswietlenia     ctr = klikniecia / wyswietlenia
  cvr  = konwersje / klikniecia          cpa = konwersje / wydatek (Gamma-Poisson)

Model: Beta(1,1)-dwumianowy dla wskaźników, Gamma(1, 0)-Poisson dla wyników na złotówkę. Monte Carlo ze stałym
ziarnem (powtarzalny raport). Reguły: zwycięzca przy P(najlepszy) >= 0.95 i stracie < 2% po minimum dni i wolumenu;
przegrany (do wyłączenia) przy P < 0.05 po minimum albo wydatku 2x cel CPA bez konwersji; inaczej „remis” / „za wcześnie”.

  eksperyment.py dane.json            # raport czytelny
  eksperyment.py dane.json --json     # JSON (dla raportów i optymalizacji)
Kod wyjścia: 0 = policzone, 2 = złe dane.
"""
import os as _os, sys as _sys
from pathlib import Path as _Path
_tu = _Path(__file__).resolve()
_app = _os.environ.get("JARVO_REPO")
if _tu.parts[-4:] == ('profiles', 'jarvo-ads', 'scripts', 'eksperyment.py') and (_tu.parents[3] / "jarvo" / "__init__.py").is_file():
    _app = str(_tu.parents[3])
if _app and _app not in _sys.path:
    _sys.path.append(_app)

from jarvo.jarvo_rdzen.profiles_eksperyment import (  # noqa: E402, F401
    METRYKI,
    MIN_MIANOWNIK,
    czytelnie,
    losuj,
    main,
    policz,
)

if __name__ == "__main__":
    raise SystemExit(main())
