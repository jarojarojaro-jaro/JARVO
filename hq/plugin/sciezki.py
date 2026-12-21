"""Ścieżki danych floty w HQ (docs/NATYWNIE.md W05, W12; bliźniak przeglądarki: hq/web/src/07-sciezki.js): re-eksport
z modułu natywnego jarvo_rdzen. Logika i opis: rust/jarvo-rdzen/src/hq_sciezki.rs, wiązanie z Pythonem:
rust/jarvo-py/src/hq_sciezki.rs, budowa modułu: rust/README.md.
"""
import os as _os, sys as _sys
from pathlib import Path as _Path
_app = _os.environ.get("JARVO_REPO")
if not _app and _Path(__file__).resolve().parent.parts[-2:] == ("hq", "plugin"):
    _app = str(_Path(__file__).resolve().parents[2])
if _app and _app not in _sys.path:
    _sys.path.append(_app)
from jarvo.jarvo_rdzen.hq_sciezki import (ALIAS, _DYSK, _GIT_BASH, _zrodlo, domyslne_dane, jako_tekst,  # noqa: F401
                                          korzen_danych, na_dysk, wzorzec, z_dyskiem)
