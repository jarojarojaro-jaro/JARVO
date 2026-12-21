"""Lista agentów aplikacji Jarvo: re-eksport z modułu natywnego jarvo_rdzen.hq_agenci.

Logika: rust/jarvo-rdzen/src/hq_agenci.rs, wiązanie z Pythonem: rust/jarvo-py/src/hq_agenci.rs,
budowa modułu: rust/README.md.
"""
import os as _os, sys as _sys
from pathlib import Path as _Path
_app = _os.environ.get("JARVO_REPO")
if not _app and _Path(__file__).resolve().parent.parts[-2:] == ("hq", "plugin"):
    _app = str(_Path(__file__).resolve().parents[2])
if _app and _app not in _sys.path:
    _sys.path.append(_app)
import importlib.util as _importlib_util


def _sciezki():
    mod = _sys.modules.get("jarvo_hq_sciezki")
    if mod is None:
        spec = _importlib_util.spec_from_file_location("jarvo_hq_sciezki", _Path(__file__).with_name("sciezki.py"))
        mod = _importlib_util.module_from_spec(spec)
        _sys.modules["jarvo_hq_sciezki"] = mod
        spec.loader.exec_module(mod)
    return mod


from jarvo.jarvo_rdzen import hq_agenci as _hq_agenci
_hq_agenci._zainicjalizuj(_Path(__file__), _sciezki().korzen_danych)
from jarvo.jarvo_rdzen.hq_agenci import (AGENCI_JSON, FLEET_JSON, HOME, JARVO_DIR, POKOJE, PROFIL_RE,  # noqa: F401
                                          TEST_RE, UCHWYT_RE, Agenci, Callable, Path, _czytaj, e2e, importlib,
                                          json, os, re, rozmowcy_floty, rozmowcy_sesji, sys, testowi, z_floty)
