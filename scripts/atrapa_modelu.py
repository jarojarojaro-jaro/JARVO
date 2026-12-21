#!/usr/bin/env python3
"""Atrapa modelu: serwer zgodny z OpenAI Chat Completions do testów aplikacji Jarvo bez klucza dostawcy:
re-eksport z modułu natywnego jarvo_rdzen.scripts_atrapa_modelu. Logika: rust/jarvo-rdzen/src/scripts_atrapa_modelu.rs,
wiązanie z Pythonem: rust/jarvo-py/src/scripts_atrapa_modelu.rs, budowa modułu: rust/README.md.
"""
import os as _os, sys as _sys
from pathlib import Path as _Path
_tu = _Path(__file__).resolve()
_app = _os.environ.get("JARVO_REPO")
if _tu.parts[-2:] == ('scripts', 'atrapa_modelu.py') and (_tu.parents[1] / "jarvo").is_dir():
    _app = str(_tu.parents[1])
if _app and _app not in _sys.path:
    _sys.path.append(_app)
from jarvo.jarvo_rdzen import scripts_atrapa_modelu as _rdzen
from jarvo.jarvo_rdzen.scripts_atrapa_modelu import (DLUGI_TEKST, GOTOWE, POLECENIE, POLECENIE_NARZEDZIA,  # noqa: F401
                                                     POLECENIE_PLIK, POLECENIE_WOLNO, WOLNO_MAKS, Obsluga, Serwer,
                                                     kawalki, main, odpowiedz)
Obsluga.__module__ = __name__
if __name__ == "__main__":
    main()
elif __name__ == "atrapa_modelu":
    _sys.modules[__name__] = _rdzen
