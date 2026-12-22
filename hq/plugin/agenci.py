"""Lista agentów aplikacji Jarvo: re-eksport z modułu natywnego jarvo_rdzen.hq_agenci.

Logika: rust/jarvo-logika-panelu/src/hq_agenci.rs, wiązanie z Pythonem: rust/jarvo-py/src/hq_agenci.rs,
budowa modułu: rust/README.md.
"""
import os as _os, sys as _sys
from pathlib import Path as _Path
_app = _os.environ.get("JARVO_REPO")
if not _app and _Path(__file__).resolve().parent.parts[-2:] == ("hq", "plugin"):
    _app = str(_Path(__file__).resolve().parents[2])
if _app and _app not in _sys.path:
    _sys.path.append(_app)
from jarvo.jarvo_rdzen.hq_agenci import (Agenci, POKOJE, PROFIL_RE, TEST_RE, UCHWYT_RE, e2e,  # noqa: F401
                                          powiaz_wtyczke, rozmowcy_floty, rozmowcy_sesji, testowi, z_floty)
powiaz_wtyczke(globals())
