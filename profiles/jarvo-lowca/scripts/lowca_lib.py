"""Wspólne narzędzia Łowcy: grzeczne HTTP (uczciwy User-Agent, pauza na host, pamięć odpowiedzi), kontakty, JSONL.

Re-eksport z modułu natywnego jarvo_rdzen; logika: rust/jarvo-narzedzia/src/profiles_lowca_lib.rs, wiązanie z Pythonem:
rust/jarvo-py/src/profiles_lowca_lib.rs, budowa modułu: rust/README.md.
"""

import os as _os, sys as _sys
from pathlib import Path as _Path
_tu = _Path(__file__).resolve()
_app = _os.environ.get("JARVO_REPO")
if _tu.parts[-4:] == ('profiles', 'jarvo-lowca', 'scripts', 'lowca_lib.py') and (_tu.parents[3] / "jarvo" / "__init__.py").is_file():
    _app = str(_tu.parents[3])
if _app and _app not in _sys.path:
    _sys.path.append(_app)

from jarvo.jarvo_rdzen.profiles_lowca_lib import (BEZ_SENSU, CACHE, DARMOWE, EMAIL_RE, FORMY,  # noqa: F401
                                                  LICZNIK, OGOLNE, OZNAKI_BLOKADY, PAUZA_S, PAUZY_HOSTOW,
                                                  PHONE_RE, ROLOWE, UA, WOJ, WOJ_KOD, ZASLONY, Blokada,
                                                  czytaj_jsonl, domena, emaile, http, json_z, krotka_nazwa,
                                                  nip, odslon, podsumowanie, telefony, typ_emaila,
                                                  zapisz_jsonl)
