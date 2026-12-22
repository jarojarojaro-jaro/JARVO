#!/usr/bin/env python3
"""Wgrywanie stron właściciela na hosting (SEOHost) przez SSH, tylko planu przypiętego do odcisku: re-eksport z modułu
natywnego jarvo_rdzen. Logika: rust/jarvo-narzedzia/src/profiles_wgraj.rs, wiązanie z Pythonem:
rust/jarvo-py/src/profiles_wgraj.rs, budowa modułu: rust/README.md."""
import os as _os, sys as _sys
from pathlib import Path as _Path

_tu = _Path(__file__).resolve()
_app = _os.environ.get("JARVO_REPO")
if _tu.parts[-4:] == ('profiles', 'jarvo', 'scripts', 'wgraj.py') and (_tu.parents[3] / "jarvo" / "__init__.py").is_file():
    _app = str(_tu.parents[3])
if _app and _app not in _sys.path:
    _sys.path.append(_app)

_sys.path.insert(0, str(_tu.parent))
import _sciezki  # noqa: E402, F401

from jarvo.jarvo_rdzen.profiles_wgraj import (  # noqa: E402, F401
    BEZPIECZNA_SCIEZKA, DOMENA, HOST_DOMYSLNY, KLUCZE, KOD_WERYFIKACJI, KOPIA, METADANE, POKAZ_MAX,
    POLECENIA, ROZSZERZENIA_TEKSTU, SUMA, WZ_METADANE, Bloby, Odmowa, Polaczenie, PolaczenieSSH, Wzorzec,
    blokada, cmd_cofnij, cmd_kopie, cmd_plan, cmd_podglad, cmd_sprawdz, cmd_wgraj, cmd_z_buildu, eksportuj,
    git, lista_zdalna, main, odcisk_wersji, pliki_wersji, polaczenie, porownaj, sprawdz,
    wczytaj_konfiguracje, wdroz, wymagane_programy, wzorce_gitignore,
)

if __name__ == "__main__":
    _sys.exit(main())
