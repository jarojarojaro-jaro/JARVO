"""Wiersze budzenia kanbana w sesji członka wątku (docs/HQ.md „Rozmowy”): re-eksport z modułu natywnego
jarvo_rdzen. Logika: rust/jarvo-rdzen/src/hq_budzenia.rs, wiązanie z Pythonem: rust/jarvo-py/src/hq_budzenia.rs,
budowa modułu: rust/README.md.
"""
import os as _os, sys as _sys
from pathlib import Path as _Path
_app = _os.environ.get("JARVO_REPO")
if not _app and _Path(__file__).resolve().parent.parts[-2:] == ("hq", "plugin"):
    _app = str(_Path(__file__).resolve().parents[2])
if _app and _app not in _sys.path:
    _sys.path.append(_app)
from jarvo.jarvo_rdzen import hq_budzenia as _hq_budzenia
from jarvo.jarvo_rdzen.hq_budzenia import (OPIS_ZDARZENIA, RUTYNA, STATUSY, STATUSY_EN, WYNIK, WZOR,  # noqa: F401
                                           UWAGI, ZDARZENIA_BUDZENIA, Any, Mapping, Path, _pierwsza_linia,
                                           formatuj_budzenie, json, parsuj, re, rutyna, sqlite3, zbierz_budzenia)


_NAZWY_NATYWNE = frozenset(_hq_budzenia.__dict__)


class _ModulBudzenia(type(_sys)):
    """Moduł wtyczki dzieli podmieniane stałe i funkcje z modułem natywnym (monkeypatch jak w Pythonie)."""

    def __setattr__(self, nazwa, wartosc):
        super().__setattr__(nazwa, wartosc)
        if nazwa in _NAZWY_NATYWNE:
            setattr(_hq_budzenia, nazwa, wartosc)

    def __delattr__(self, nazwa):
        super().__delattr__(nazwa)
        if nazwa in _NAZWY_NATYWNE and hasattr(_hq_budzenia, nazwa):
            delattr(_hq_budzenia, nazwa)


_modul = _sys.modules.get(__name__)
if _modul is not None:
    _modul.__class__ = _ModulBudzenia
