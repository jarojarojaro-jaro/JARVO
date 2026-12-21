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
    _czysc,
    blok,
    godzina,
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
    rozmowa_do_tej_pory,
    sciezki,
    tekst_przebiegu,
    wpis,
    zloz,
)
_hq_kontekst._zainicjalizuj(_Path(__file__), globals())
