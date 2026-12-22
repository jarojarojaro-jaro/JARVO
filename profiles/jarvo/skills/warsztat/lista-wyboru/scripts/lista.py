#!/usr/bin/env python3
"""Lista do wyboru (produkty, oferty, opcje) z planem i sprawdzeniem, zanim trafi do właściciela.

    lista.py start --zlecenie "<słowa właściciela>" --ile 30-40 --kategorie a,b,c --zrodla x,y,inne
                   [--min-zrodel N] [--material bawelna] [--min-procent 95]
    lista.py dodaj --kategoria K --sklep S --model M --link URL --cena C --sklad "95% bawełna, 5% elastan" --rozmiar R
                   [--kolor K] [--widziane]
    lista.py dodaj --z-pliku pozycje.jsonl     # wiele pozycji naraz: w linii obiekt z tymi polami (bez --)
    lista.py pomin --zrodlo X --powod "<dlaczego źródło jest niedostępne>"
    lista.py sprawdz                   # tabela warunków; kod wyjścia 0 tylko, gdy wszystkie przechodzą
    lista.py wynik                     # lista w Markdownie ze stemplem, tylko po udanym `sprawdz` bez zmian po nim

Plan leży w `out/lista-wyboru.json` katalogu pracy (`--plik` zmienia). `start` zapisuje każdą kategorię i każde źródło
z zamówienia; `dodaj` liczy model jeden raz na sklep (kolor i rozmiar to warianty tej samej pozycji, nie nowe pozycje).
Sklepy jednej grupy właścicielskiej (GRUPY: LPP, Inditex, H&M) liczą się jako jeden sklep. `sprawdz` wymaga: liczby
różnych modeli z zamówienia, każdej kategorii, każdego źródła nazwanego w zamówieniu (albo pominięcia z powodem),
co najmniej `--min-zrodel` sklepów albo grup (z „inne” w źródłach co najmniej PODLOGA_INNE), jednej grupy najwyżej na
UDZIAL_GRUPY pozycji, działającego linku każdej pozycji (zapytanie jak przeglądarka; sklep, który odpowiada skryptom
401/403/429/503, przechodzi tylko z pozycją oglądaną w przeglądarce, `--widziane`) i, gdy zamówienie mówi o materiale
(bawełna), składu z procentami co najmniej `--min-procent`, potwierdzonego na stronie produktu albo przeczytanego na
karcie produktu w przeglądarce (`--widziane`). `wynik` kończy się stemplem, który sprawdza panel HQ:
`Lista sprawdzona: N pozycji, M sklepów, kategorie: …`.

Re-eksport z modułu natywnego jarvo_rdzen; logika: rust/jarvo-narzedzia/src/profiles_lista.rs, wiązanie z Pythonem:
rust/jarvo-py/src/profiles_lista.rs, budowa modułu: rust/README.md.
"""
import os as _os, sys as _sys
from pathlib import Path as _Path
_tu = _Path(__file__).resolve()
_app = _os.environ.get("JARVO_REPO")
if (_tu.parts[-7:] == ('profiles', 'jarvo', 'skills', 'warsztat', 'lista-wyboru', 'scripts', 'lista.py')
        and (_tu.parents[6] / "jarvo" / "__init__.py").is_file()):
    _app = str(_tu.parents[6])
if _app and _app not in _sys.path:
    _sys.path.append(_app)

from jarvo.jarvo_rdzen.profiles_lista import (  # noqa: E402, F401
    BLOKUJE, DUZE_ROZMIARY, GRUPY, KOLORY_EN, KOLOR_PL, MATERIAL_W_ZLECENIU, MIN_PROCENT, NAGLOWKI, PLIK,
    PODLOGA_INNE, POLA, POWOD_ZAKAZANY, PROCENT, ROZMIARY, SMIECI_SKLEPU, STEMPEL, STRONA_MAKS, TIMEOUT, UA,
    UDZIAL_GRUPY, WATKI, WLOKNA, ZRODLA_OGOLNE, Blad, bez_ogonkow, dodaj, grupa, kategoria_planu, klucz_modelu,
    klucz_sklepu, lista_z_przecinkow, main, ogolne, opis_grupy, opis_materialu, plasko, po_grupach, podpis, pomin,
    sklad_procenty, sprawdz, start, status_linku, stempel, tekst_strony, wczytaj, wlokno, wynik, zapisz, zakres,
)

if __name__ == "__main__":
    _sys.exit(main())
