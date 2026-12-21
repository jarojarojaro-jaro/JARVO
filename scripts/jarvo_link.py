#!/usr/bin/env python3
"""Link do obejrzenia wyniku w przeglądarce użytkownika (serwer podglądu Jarvo HQ, port 9120).

    python3 scripts/jarvo_link.py <plik albo katalog> [...]

Wypisuje adres, który działa w przeglądarce użytkownika: strona HTML z CSS/JS/obrazkami obok, obraz, PDF, wideo, tekst.
Katalog oznacza jego index.html. Tylko pliki z <JARVO_DIR>/{workspaces,missions,knowledge,inbox}.
Link jest ważny 7 dni; ten sam katalog dostaje ten sam link.
Podgląd stron słucha na 127.0.0.1 i, gdy panel jest w sieci Tailscale, także na jego adresie w sieci (wtedy link
ma ten adres). Ekran telefonu pokazuje okno scrcpy na komputerze właściciela (`jarvo android ekran`).
"""
import os as _os, sys as _sys
from pathlib import Path as _Path
_tu = _Path(__file__).resolve()
_app = _os.environ.get("JARVO_REPO")
if _tu.parts[-2:] == ('scripts', 'jarvo_link.py') and (_tu.parents[1] / "jarvo").is_dir():
    _app = str(_tu.parents[1])
if _app and _app not in _sys.path:
    _sys.path.append(_app)

from jarvo.jarvo_rdzen.scripts_jarvo_link import instancja as _instancja  # noqa: E402

_i = _instancja(_tu)
base_url = _i.base_url
link = _i.link
main = _i.main
core = _i.core
del _i

if __name__ == "__main__":
    _sys.exit(main(_sys.argv[1:]))
