"""Ścieżki Komputera Jarva: zapamiętane przepływy na stronach (cache przepływów, docs/KOMPUTER.md §7).

Re-eksport z modułu natywnego jarvo_rdzen; logika: rust/jarvo-rdzen/src/komputer_sciezki.rs, wiązanie z Pythonem:
rust/jarvo-py/src/komputer_sciezki.rs, budowa modułu: rust/README.md.
"""
import os as _os, sys as _sys
from pathlib import Path as _Path
_app = _os.environ.get("JARVO_REPO")
if not _app and _Path(__file__).resolve().parent.parts[-2:] == ("komputer", "plugin"):
    _app = str(_Path(__file__).resolve().parents[2])
if _app and _app not in _sys.path:
    _sys.path.append(_app)
from jarvo.jarvo_rdzen.computer_sciezki import (  # noqa: F401
    ALIASY, BANER, BANER_SLOWA, BrakParametru, BladSciezki, CZAS_CELU, CZAS_OPCJI, CZAS_PO, DLUGI_TOKEN, MAKS_KROKOW,
    MAKS_NAGRANIE, MAKS_PACZKA, MAKS_SCIEZEK, NAZWA, NAZWA_PARAMU, NUMERY, OBCE, PARAMY_TAJNE, PLIK, POLE_HASLA,
    POLE_TAJNE, PONOWIENIA, PRZERWA_PONOWIENIA, ROLE_TAJNE, SEKRET_TEKST, WERSJA, ZNACZNIK, Any, Callable, Dict, List,
    Optional, Path, Tuple, _LOCK, _granica, _napisy, _odmiany, _wypelnij_napis, _wyglada_na_token, _zastap, cel_kroku,
    czysty_adres, domena, json, kroki_sciezki, odcinek, opis_kroku, opis_sciezki, opcjonalny, os, parse_qsl, plan, plik,
    quote, quote_plus, re, rozbierz, skrot, sprawdz_bez_sekretow, szablon, threading, time, unquote_plus, urlencode,
    urlsplit, urlunsplit, wczytaj, wpis_kroku, wypelnij, wzor_po, zapisz, zmien, znaczniki, zloz, nowa_sciezka, odtworz)
