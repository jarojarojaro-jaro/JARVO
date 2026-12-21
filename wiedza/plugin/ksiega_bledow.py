"""Księga błędów pod wynikiem narzędzia (hak `transform_tool_result`, docs/WIEDZA.md §4b): re-eksport z modułu
natywnego jarvo_rdzen. Logika: rust/jarvo-rdzen/src/wiedza_ksiega_bledow.rs, wiązanie z Pythonem:
rust/jarvo-py/src/wiedza_ksiega_bledow.rs, budowa modułu: rust/README.md.
"""
import os as _os, sys as _sys
from pathlib import Path as _Path
_app = _os.environ.get("JARVO_REPO")
if not _app and _Path(__file__).resolve().parent.parts[-2:] == ("wiedza", "plugin"):
    _app = str(_Path(__file__).resolve().parents[2])
if _app and _app not in _sys.path:
    _sys.path.append(_app)
from jarvo.jarvo_rdzen.wiedza_ksiega_bledow import (Any, CZYTAJACE, Callable, Dict, KONIEC_SKAN, KONTROLA_S,  # noqa: F401
                                                     List, MAX_JSON, MAX_SESJI, MAX_SKAN, MAX_TRAFIEN,
                                                     MAX_ZNAKOW_BLOKU, MAX_ZNAKOW_KROKU, NAGLOWEK, PLIK_ZAMKA, Path,
                                                     WLASNE, _ksiegi, _lock, _napisy, _narzedzie_pasuje,
                                                     _pierwszy_raz, _sesje, _skroc, _stempel, _zbinduj, dopasuj,
                                                     dopisek, json, kandydaci, logger, logging, os, policz, tekst_wyniku,
                                                     threading, time, wpisy)
_zbinduj(globals())
