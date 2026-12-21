"""Oś czasu wątku (docs/HQ.md „Rozmowy”): re-eksport z modułu natywnego jarvo_rdzen.

Logika: rust/jarvo-rdzen/src/hq_scalanie.rs, wiązanie z Pythonem: rust/jarvo-py/src/hq_scalanie.rs,
budowa modułu: rust/README.md.
"""
import os as _os, sys as _sys
from pathlib import Path as _Path
_app = _os.environ.get("JARVO_REPO")
if not _app and _Path(__file__).resolve().parent.parts[-2:] == ("hq", "plugin"):
    _app = str(_Path(__file__).resolve().parents[2])
if _app and _app not in _sys.path:
    _sys.path.append(_app)
from jarvo.jarvo_rdzen import hq_scalanie as _hq_scalanie
from jarvo.jarvo_rdzen.hq_scalanie import (BLAD_NARZEDZIA, CISZA, DOSTAWY, INTENCJE_MAKS,  # noqa: F401
                                          INTENCJA_KROKU, LIMIT, LIMIT_MAKS, OKNO_SHA,
                                          PAMIEC_CZLONKOW, PODGLADY_MAKS, PODGLAD_KROKU,
                                          PRZED_PODGLADEM, PRZED_REDAKCJA, SCIEZKA_RE,
                                          SYSTEMOWE, UKRYTE_ARGUMENTY, UKRYTE_POSWIADCZENIA,
                                          WIDOK_KROKU, _BezWznowienia, _ID_WYWOLANIA,
                                          _ODLOZONE, _REF, _args, _czlonek, _czlonkowie,
                                          _czlonkowie_blokada, _czas, _czytnik_omp,
                                          _etykieta_domyslna, _gotowa_strona, _intencja,
                                          _intencje, _kandydaci, _nazwa_narzedzia, _obok,
                                          _ogon, _pliki, _podglad, _podglady, _pozycja,
                                          _przebiegi, _przytnij, _raz, _rozwiaz_pliki,
                                          _scal, _sciezki, _sha, _ta_sama_linia,
                                          _tylko_dopisek, _wpisy, _wydanie, _z_kandydatow,
                                          bez_ciszy, czytaj_ref, koduj_kursor, krok_hermesa,
                                          ostatnia_praca, os_watku, pozycje_eksportu,
                                          pozycje_kontekstu, pozycje_omp, ref_kroku,
                                          widok_kroku, zrodla, dekoduj_kursor,
                                          Any, Callable, Iterable, Mapping, OrderedDict,
                                          Path, base64, bisect, hashlib, heapq, importlib,
                                          json, re, sqlite3, sys, threading)

_hq_scalanie._zainicjalizuj(_Path(__file__), _sys.modules.get(__name__))

_NAZWY_NATYWNE = frozenset(_hq_scalanie.__dict__)


class _ModulScalanie(type(_sys)):
    """Moduł wtyczki dzieli podmieniane stałe i funkcje z modułem natywnym (monkeypatch jak w Pythonie)."""

    def __setattr__(self, nazwa, wartosc):
        super().__setattr__(nazwa, wartosc)
        if nazwa in _NAZWY_NATYWNE:
            setattr(_hq_scalanie, nazwa, wartosc)

    def __delattr__(self, nazwa):
        super().__delattr__(nazwa)
        if nazwa in _NAZWY_NATYWNE and hasattr(_hq_scalanie, nazwa):
            delattr(_hq_scalanie, nazwa)


_modul = _sys.modules.get(__name__)
if _modul is not None:
    _modul.__class__ = _ModulScalanie
