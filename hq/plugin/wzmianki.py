import os as _os, sys as _sys
from pathlib import Path as _Path
_app = _os.environ.get("JARVO_REPO")
if not _app and _Path(__file__).resolve().parent.parts[-2:] == ("hq", "plugin"):
    _app = str(_Path(__file__).resolve().parents[2])
if _app and _app not in _sys.path:
    _sys.path.append(_app)
from jarvo.jarvo_rdzen.hq_wzmianki import (KOORDYNATOR, UCHWYT_RE, WIELU, ZAREZERWOWANE, ZNAK_UCHWYTU,  # noqa: F401
                                           Wynik, _SLOWO, _granica_po, _granica_przed, _nazwa,
                                           _wzmianki_w_tresci, aliasy_agenta, mapa_aliasow, parsuj, zloz)
