"""Wzmianki w rozmowie aplikacji Jarvo: re-eksport z modułu natywnego jarvo_rdzen; logika:
rust/jarvo-rdzen/src/hq_wzmianki.rs, wiązanie z Pythonem: rust/jarvo-py/src/hq_wzmianki.rs."""
import os as _os, sys as _sys
from pathlib import Path as _Path
_app = _os.environ.get("JARVO_REPO")
if not _app and _Path(__file__).resolve().parent.parts[-2:] == ("hq", "plugin"):
    _app = str(_Path(__file__).resolve().parents[2])
if _app and _app not in _sys.path:
    _sys.path.append(_app)
from jarvo.jarvo_rdzen import hq_wzmianki as _hq_wzmianki
from jarvo.jarvo_rdzen.hq_wzmianki import (KOORDYNATOR, UCHWYT_RE, WIELU, ZAREZERWOWANE, ZNAK_UCHWYTU,  # noqa: F401
                                           Wynik, _SLOWO, _granica_po, _granica_przed, _nazwa,
                                           _wzmianki_w_tresci, aliasy_agenta, dataclass, Iterable, mapa_aliasow,
                                           Mapping, parsuj, re, unicodedata, zloz)


_NAZWY_NATYWNE = frozenset(_hq_wzmianki.__dict__)


class _ModulWzmianki(type(_sys)):
    """Moduł wtyczki dzieli podmieniane stałe i funkcje z modułem natywnym (monkeypatch jak w Pythonie)."""

    def __setattr__(self, nazwa, wartosc):
        super().__setattr__(nazwa, wartosc)
        if nazwa in _NAZWY_NATYWNE:
            setattr(_hq_wzmianki, nazwa, wartosc)

    def __delattr__(self, nazwa):
        super().__delattr__(nazwa)
        if nazwa in _NAZWY_NATYWNE and hasattr(_hq_wzmianki, nazwa):
            delattr(_hq_wzmianki, nazwa)


_modul = _sys.modules.get(__name__)
if _modul is not None:
    _modul.__class__ = _ModulWzmianki
