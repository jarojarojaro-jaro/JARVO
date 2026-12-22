#!/usr/bin/env python3
"""Pakiet do sklepów: metadane, grafiki i zrzuty, które sprawdza potem `sklep_check.py`.

    pakiet.py szkic <app> [--nadpisz]               # store.config.json (EAS Metadata), karta Google, scenariusz zrzutów
    pakiet.py grafiki <app>                         # Google: ikona 512×512 i grafika promocyjna 1024×500
    pakiet.py zrzuty <app> [--zrodlo web|android|ios] [--scenariusz out/sklep/zrzuty.yaml]

Szkic wypełnia to, co wiadomo z `jarvo.app.json` (nazwa, opis, firma, adresy, konta), a pola na teksty sprzedażowe
(podtytuł, opis, słowa kluczowe, nagłówki kadrów) zostawia ze znacznikiem `JARVO-TODO`, który blokuje listę kontrolną,
dopóki ich nie napisze agent albo Studio. Istniejących plików nie nadpisuje bez `--nadpisz` (dopisuje brakujące pola).

Zrzuty: scenariusz 2–8 kadrów (trasa + nagłówek z korzyścią) → ekrany aplikacji ze źródła → kompozycja HTML
(kolor marki, nagłówek, ekran w ramce) w dokładnych wymiarach, PNG bez alfy:
- `out/sklep/apple/pl-PL/ios-6.9/NN.png` 1320×2868 (iPhone 6,9″), `ipad-13/NN.png` 2064×2752 przy tablecie;
- `out/sklep/google/pl-PL/images/phoneScreenshots/NN.png` 1080×1920.
Źródła ekranów: `web` (eksport z `aplikacja.py podglad`, przybliżenie do szkicu karty), `android` (telefon testowy
floty przez adb, tryb demo paska stanu, wymaga zainstalowanego builda), `ios` (artefakt `ios_ci.py`: symulator
z paskiem stanu 9:41). Do wysłania: android / ios. Opis kadrów i źródła: `out/sklep/zrzuty.json`.
Galeria do obejrzenia w podglądzie HQ: `out/sklep/index.html` (`jarvo_link.py <app>/out/sklep`; odświeża ją też
`sklep_check.py`).
Kod: 0 = OK, 1 = błąd, 2 = złe wejście.
"""
import os as _os, sys as _sys
from pathlib import Path as _Path
_tu = _Path(__file__).resolve()
_app = _os.environ.get("JARVO_REPO")
if _tu.parts[-4:] == ('profiles', 'jarvo-mobile', 'scripts', 'pakiet.py') and (_tu.parents[3] / "jarvo" / "__init__.py").is_file():
    _app = str(_tu.parents[3])
if _app and _app not in _sys.path:
    _sys.path.append(_app)
if not _sys.path or _sys.path[0] != str(_tu.parent):
    _sys.path.insert(0, str(_tu.parent))
from jarvo.jarvo_rdzen.profiles_pakiet import (  # noqa: E402
    CELE, KONTO_NIE, KONTO_TAK, NOTATKI, POMIN_TRASY, SCENARIUSZ, SIEROTKI, STYL, TODO,
    Blad, bez_sierotek, ekrany_android, ekrany_ios, ekrany_web, galeria, grafiki, html_kadru,
    html_promo, main, szkic, trasy_aplikacji, zrzuty,
)
import jarvo.jarvo_rdzen.profiles_pakiet as _rdzen  # noqa: E402

TU = _tu.parent
_rdzen.TU = TU

if __name__ == "__main__":
    _sys.exit(main())
