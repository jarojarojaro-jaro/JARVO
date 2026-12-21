import os as _os, sys as _sys
from pathlib import Path as _Path
_tu = _Path(__file__).resolve()
_app = _os.environ.get("JARVO_REPO")
if _tu.parts[-3:] == ('infra', 'bin', 'jarvo_tts_pl.py') and (_tu.parents[2] / "jarvo").is_dir():
    _app = str(_tu.parents[2])
if _app and _app not in _sys.path:
    _sys.path.append(_app)
from jarvo.jarvo_rdzen.infra_jarvo_tts_pl import (  # noqa: F401
    JEDNOSTKI, LITERY, MIESIACE, MNOZNIKI, PRZYIMKI_D, PRZYIMKI_MS, SKROTY, SKROTY_KONCOWE,
    SKROTY_PO, SKROTOWCE, ZENSKIE, cyfry, grupa, liczebnik, literuj, normalizuj, odmiana,
    porzadkowy, rzymska,
)
