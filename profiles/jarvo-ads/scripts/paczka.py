#!/usr/bin/env python3
"""Paczka kampanii do ręcznej publikacji: re-eksport z modułu natywnego jarvo_rdzen.profiles_paczka.
Logika: rust/jarvo-narzedzia/src/profiles_paczka.rs, wiązanie z Pythonem: rust/jarvo-py/src/profiles_paczka.rs,
budowa modułu: rust/README.md.
"""
import os as _os, sys as _sys
from pathlib import Path as _Path
_tu = _Path(__file__).resolve()
_app = _os.environ.get("JARVO_REPO")
if _tu.parts[-4:] == ('profiles', 'jarvo-ads', 'scripts', 'paczka.py') and (_tu.parents[3] / "jarvo" / "__init__.py").is_file():
    _app = str(_tu.parents[3])
if _app and _app not in _sys.path:
    _sys.path.append(_app)
from jarvo.jarvo_rdzen.profiles_paczka import (  # noqa: E402, F401
    GOOGLE_ILE, GOOGLE_TWARDE, GOOGLE_TYPY, MAX_MB, META_CELE, META_CTA, META_ZALECANE, NAZWA_KAMPANII,
    OBRAZ, PROPORCJE, WIDEO, Wynik, blok, budzet, data, kroki_google, kroki_meta, lista_kontrolna, main,
    nazwa_kreacji, pl_en, probe, proporcja, sprawdz, sprawdz_google, sprawdz_meta, sprawdz_plik, teksty_google,
    teksty_meta, url_z_utm, zbuduj,
)
if __name__ == "__main__":
    _sys.exit(main())
