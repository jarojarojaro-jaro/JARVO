#!/usr/bin/env python3
"""Strona firmy → plan aplikacji: treści, dane firmy, sygnały funkcji i funkcje natywne, które dadzą więcej niż strona.

    ze_strony.py analizuj <url> [--strony 12] [--out out/ze-strony/<domena>]

Czyta stronę główną i do `--strony` podstron z menu (ten sam host, robots.txt, pauzy jak w audycie): nazwę, opis,
logo, kolor marki (meta `theme-color`, manifest, CSS), kontakt (telefon, e-mail, adres, godziny z JSON-LD),
media społecznościowe, politykę prywatności, menu strony, formularze i sygnały: rezerwacje, sklep, karta stałego
klienta, menu / cennik z cenami, blog, wydarzenia, dojazd. Z sygnałów robi propozycję funkcji natywnych
(przypomnienia, karta z kodem QR, oferta offline, zadzwoń i nawiguj, Universal Links ze strony…) i ekranów.

Wynik w `--out`:
- `ze-strony.json` (wszystko, z adresem źródła przy każdej informacji);
- `PLAN-ZE-STRONY.md` (dla właściciela i agenta: ekrany, funkcje natywne, ryzyko 4.2, prace dla Weba);
- `aplikacja.yaml` (dla `aplikacja.py nowa`);
- `zgodnosc.yaml` (dla `zgodnosc.py`; powody uprawnień z JARVO-TODO, bo pisze je człowiek albo agent, nie heurystyka);
- `tresci.json` (pozycje oferty z cenami do zasiania ekranów).

Mniej niż 3 funkcje natywne z mocnym sygnałem = ryzyko odrzucenia za „przepakowaną stronę” (Apple 4.2): plan każe
wrócić do `natywna-czy-pwa`. Kod: 0 = OK, 1 = strona nie odpowiada, 3 = robots.txt zabrania.
"""

import os as _os, sys as _sys
from pathlib import Path as _Path
_tu = _Path(__file__).resolve()
_app = _os.environ.get("JARVO_REPO")
if _tu.parts[-4:] == ('profiles', 'jarvo-mobile', 'scripts', 'ze_strony.py') and (_tu.parents[3] / "jarvo" / "__init__.py").is_file():
    _app = str(_tu.parents[3])
if _app and _app not in _sys.path:
    _sys.path.append(_app)

TU = _tu.parent
_sys.path.insert(0, str(_tu.parent))
import mobile_lib as ml  # noqa: E402,F401

from jarvo.jarvo_rdzen.profiles_ze_strony import (  # noqa: E402,F401
    CENA,
    DOMYSLNE_KOLORY,
    EMAIL,
    FUNKCJE,
    GLOWNE_SYGNALY,
    OZDOBNIKI,
    POMIN_LINKI,
    PRIORYTET_LINKOW,
    PROG_MOCNY,
    STREFA_MENU,
    SYGNALY,
    TELEFON,
    WEZWANIA,
    Strona,
    analizuj,
    aplikacja_yaml,
    czytaj,
    czysty_opis,
    kolor_z_css,
    kolor_z_logo,
    main,
    ml_ascii,
    plan_md,
    zgodnosc_yaml,
)

if __name__ == "__main__":
    _sys.exit(main())
