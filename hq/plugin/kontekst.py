"""Przekazanie kontekstu rozmowy agentowi (docs/HQ.md „Rozmowy”): re-eksport z modułu natywnego
jarvo.jarvo_rdzen.hq_kontekst. Logika: rust/jarvo-rdzen/src/hq_kontekst.rs, wiązanie z Pythonem:
rust/jarvo-py/src/hq_kontekst.rs, budowa modułu: rust/README.md.

Znaczniki bloku: `[Jarvo · kontekst rozmowy {kod_bloku}]`, `[koniec kontekstu {kod_bloku}]`,
`[Wiadomość właściciela {kod_bloku}]`.
"""
import os as _os, sys as _sys
from pathlib import Path as _Path
_app = _os.environ.get("JARVO_REPO")
if not _app and _Path(__file__).resolve().parent.parts[-2:] == ("hq", "plugin"):
    _app = str(_Path(__file__).resolve().parents[2])
if _app and _app not in _sys.path:
    _sys.path.append(_app)
from jarvo.jarvo_rdzen import hq_kontekst as _hq_kontekst
_hq_kontekst._zainicjalizuj(_Path(__file__))
from jarvo.jarvo_rdzen.hq_kontekst import (  # noqa: F401
    KOORDYNATOR,
    LIMIT_BLOKU,
    LIMIT_CIAGLOSCI_LEKKI,
    LIMIT_CIAGLOSCI_PELNY,
    LIMIT_SCIEZEK,
    LIMIT_WPISOW,
    LIMIT_WPISU,
    LIMIT_WPISU_CIAGLOSCI,
    NIEWIDOCZNE,
    OTWARCIA,
    PODOBNE,
    POMIJANE,
    SCIEZKA_RE,
    STREFA,
    TRYBY,
    Callable,
    Iterable,
    Mapping,
    Path,
    ZoneInfo,
    _czas_warszawy,
    _czysc,
    _modul,
    _podobny_znacznik,
    _utajnij_domyslnie,
    blok,
    datetime,
    godzina,
    hashlib,
    importlib,
    jedna_linia,
    kod,
    linia_koordynatora,
    nazwa,
    neutralizuj,
    payload_sha,
    projekcja_trwala,
    prosba_wlasciciela,
    przegapione,
    przytnij,
    re,
    rozmowa_do_tej_pory,
    sciezki,
    secrets,
    sys,
    tekst_przebiegu,
    time,
    timedelta,
    timezone,
    unicodedata,
    wpis,
    zloz,
)


class _ModulKontekst(type(_sys)):
    """Moduł wtyczki dzieli podmieniane stałe i funkcje z modułem natywnym (monkeypatch jak w Pythonie)."""

    def __setattr__(self, nazwa, wartosc):
        super().__setattr__(nazwa, wartosc)
        if hasattr(_hq_kontekst, nazwa):
            setattr(_hq_kontekst, nazwa, wartosc)

    def __delattr__(self, nazwa):
        super().__delattr__(nazwa)
        if hasattr(_hq_kontekst, nazwa):
            delattr(_hq_kontekst, nazwa)


_modul_py = _sys.modules.get(__name__)
if _modul_py is not None:
    _modul_py.__class__ = _ModulKontekst
