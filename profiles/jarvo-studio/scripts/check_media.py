#!/usr/bin/env python3
"""Kontrola plików mediów względem specyfikacji platform (ffprobe; bez dodatkowych bibliotek). Re-eksport z modułu
natywnego jarvo_rdzen; logika: rust/jarvo-narzedzia/src/profiles_check_media.rs, wiązanie z Pythonem:
rust/jarvo-py/src/profiles_check_media.rs, budowa modułu: rust/README.md.
"""
from __future__ import annotations

import os as _os, sys as _sys
from pathlib import Path as _Path
_tu = _Path(__file__).resolve()
_app = _os.environ.get("JARVO_REPO")
if _tu.parts[-4:] == ('profiles', 'jarvo-studio', 'scripts', 'check_media.py') and (_tu.parents[3] / "jarvo" / "__init__.py").is_file():
    _app = str(_tu.parents[3])
if _app and _app not in _sys.path:
    _sys.path.append(_app)

from jarvo.jarvo_rdzen.profiles_check_media import MEDIA_EXT, SPECS, match_spec, probe  # noqa: E402,F401
from jarvo.jarvo_rdzen.profiles_check_media import check_file as _check_file, main as _main  # noqa: E402

Path = _Path


def check_file(path: Path, spec: str | None, auto: bool, max_mb: float) -> dict:
    return _check_file(path, spec, auto, max_mb, probe=probe)


def main(argv: list[str] | None = None) -> int:
    return _main(argv, probe=probe)


if __name__ == "__main__":
    _sys.exit(main())
