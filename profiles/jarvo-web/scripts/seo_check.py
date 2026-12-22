#!/usr/bin/env python3
"""Kontrola SEO on-page, „head” i widoczności: jedna strona albo cały build (tylko biblioteka standardowa).
Re-eksport z modułu natywnego jarvo_rdzen; logika: rust/jarvo-narzedzia/src/profiles_seo_check.rs, wiązanie z
Pythonem: rust/jarvo-py/src/profiles_seo_check.rs, budowa modułu: rust/README.md.
"""
from __future__ import annotations

import os as _os, sys as _sys
from pathlib import Path as _Path
_tu = _Path(__file__).resolve()
_app = _os.environ.get("JARVO_REPO")
if _tu.parts[-4:] == ('profiles', 'jarvo-web', 'scripts', 'seo_check.py') and (_tu.parents[3] / "jarvo" / "__init__.py").is_file():
    _app = str(_tu.parents[3])
if _app and _app not in _sys.path:
    _sys.path.append(_app)

from jarvo.jarvo_rdzen.profiles_seo_check import (  # noqa: E402,F401
    ALT_OGOLNE,
    BEZ_SIECI,
    LANDMARKI,
    OG_ROZMIAR,
    POZIOM,
    SEKCJE,
    UA,
    Odpowiedz,
    PageParser,
    bezwzgledny,
    canonical_of,
    check_dir,
    has_link,
    jest_mapa,
    meta_content,
    ocen_llms,
    ocen_obraz_og,
    ocen_robots,
    opis,
    pobierz,
    podsumuj,
    wymiary_obrazu,
)
from jarvo.jarvo_rdzen.profiles_seo_check import (  # noqa: E402
    analizuj as _analizuj,
    check as _check,
    crawl_siec as _crawl_siec,
    main as _main,
)


def analizuj(html: str, url: str | None, *, podglad: bool = False,
             strona_404: bool = False) -> tuple[dict, PageParser]:
    return _analizuj(html, url, podglad=podglad, strona_404=strona_404, pobierz=pobierz)


def crawl_siec(origin: str, c: dict) -> None:
    return _crawl_siec(origin, c, pobierz=pobierz)


def check(html: str, url: str | None, *, podglad: bool = False,
          strona_404: bool = False) -> dict:
    return _check(html, url, podglad=podglad, strona_404=strona_404, pobierz=pobierz)


def main(argv: list[str] | None = None) -> int:
    return _main(argv, pobierz=pobierz)


if __name__ == "__main__":
    _sys.exit(main())
