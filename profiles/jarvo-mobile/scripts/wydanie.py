#!/usr/bin/env python3
"""Wydanie aplikacji: od gotowego pakietu do TestFlight, ścieżki wewnętrznej Google i recenzji, zawsze z kont
właściciela i na jego polecenie (A2).

    wydanie.py plan <app>                                   # bramki, jednorazowe przygotowanie kont, kolejne kroki
    wydanie.py wersja <app> --podnies patch|minor|major     # nowa wersja w sklepie („Co nowego” do uzupełnienia)
    wydanie.py build <app> --zgoda "słowa właściciela" [--platforma all|ios|android]      # A2: EAS Build production
    wydanie.py status <app> [--czekaj 40]                   # stan buildów; gotowe pliki do out/build/ + sklep_check
    wydanie.py testy <app> --zgoda "…" [--platforma …]      # A2: TestFlight i ścieżka wewnętrzna Google (szkic)
    wydanie.py karta <app> --zgoda "…"                      # A2: karta App Store (eas metadata:push) + GOOGLE.md
    wydanie.py recenzja <app>                               # lista kroków właściciela: wysłanie do recenzji, wydanie

Każdy krok A2 sprawdza bramki: bramka aplikacji `PASS`, lista kontrolna bez ✗ w punktach automatycznych (przed buildem
punkty buildów mogą być „?”; przed testami lista musi przejść na pobranych AAB i IPA), żadnego `JARVO-TODO`,
projekt EAS w organizacji właściciela i token robota `EXPO_TOKEN`. `--zgoda` to dosłowne słowa polecenia właściciela
(np. „zbuduj wersję 1.2.0 na oba sklepy”); trafiają z datą do `out/wydanie/zgody.json`. Hermes zatwierdza te polecenia
bez pytania (approvals: smart_policy eskaluje tylko płatności i zakupy).

Do recenzji wysyła właściciel jednym kliknięciem w App Store Connect („Dodaj do recenzji”, wydanie ręczne) i Play
Console (z ścieżki wewnętrznej do produkcji, wydanie stopniowe): `wydanie.py recenzja` daje mu listę kroków.
Pliki: `out/wydanie/` (PLAN.md, buildy.json, zgody.json, GOOGLE.md, RECENZJA.md), `out/build/` (AAB, IPA).
Kod: 0 = OK, 1 = bramka nie przeszła albo błąd EAS, 2 = złe wejście, 3 = brak tokenu albo projektu EAS.
"""

import os as _os, sys as _sys
from pathlib import Path as _Path
_tu = _Path(__file__).resolve()
_app = _os.environ.get("JARVO_REPO")
if _tu.parts[-4:] == ('profiles', 'jarvo-mobile', 'scripts', 'wydanie.py') and (_tu.parents[3] / "jarvo" / "__init__.py").is_file():
    _app = str(_tu.parents[3])
if _app and _app not in _sys.path:
    _sys.path.append(_app)
if not _sys.path or _sys.path[0] != str(_tu.parent):
    _sys.path.insert(0, str(_tu.parent))

import mobile_lib as ml  # noqa: E402, F401
from jarvo.jarvo_rdzen import profiles_wydanie as _profiles_wydania  # noqa: E402

from jarvo.jarvo_rdzen.profiles_wydanie import (  # noqa: E402, F401
    EAS,
    GOOGLE_MD,
    PLAN_MD,
    PUNKTY_BUILDU,
    RECENZJA_MD,
    ROZSZERZENIA,
    TU,
    Blad,
    BrakKonta,
    app as _app,
    bramki,
    build,
    eas as _eas,
    jarvo_todo,
    json_z_wyjscia as _json_z_wyjscia,
    karta,
    main,
    ostatni as _ostatni,
    plan,
    pobierz as _pobierz,
    recenzja,
    status,
    testy,
    wersja,
    werdykt_bramki,
    wyd as _wyd,
    zapisz_zgode,
)

TU = _tu.parent


class _ModulWydania(type(_sys)):
    """Moduł skryptu dzieli podmieniane funkcje z modułem natywnym (monkeypatch jak w Pythonie)."""

    def __setattr__(self, nazwa, wartosc):
        super().__setattr__(nazwa, wartosc)
        if hasattr(_profiles_wydania, nazwa):
            setattr(_profiles_wydania, nazwa, wartosc)

    def __delattr__(self, nazwa):
        super().__delattr__(nazwa)
        if hasattr(_profiles_wydania, nazwa):
            delattr(_profiles_wydania, nazwa)


_modul = _sys.modules.get(__name__)
if _modul is not None and __name__ != "__main__":
    _modul.__class__ = _ModulWydania

if __name__ == "__main__":
    _sys.exit(main())
