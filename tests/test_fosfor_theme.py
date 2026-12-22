"""Motywy Fosfor: jeden kolor → pełny motyw dashboardu Hermesa."""

import importlib.util
from pathlib import Path

import yaml

REPO = Path(__file__).resolve().parents[1]


def test_fonts_are_bundled():
    css = (REPO / "branding" / "fonts" / "fosfor.css").read_text(encoding="utf-8")
    for name in ("VT323", "IBM Plex Mono"):
        assert name in css
    for ref in [l.split("url(")[1].split(")")[0] for l in css.splitlines() if "url(" in l]:
        assert (REPO / "branding" / "fonts" / ref).is_file()
