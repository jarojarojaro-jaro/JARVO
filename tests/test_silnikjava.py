"""silnikjava we flocie: przypięcie w locku i narzedzia.py, strony rysowany.py i pracownia.py, lektor pod oś silnika,
cięcia, kroje stylów, serwowanie /_lib/silnikjava/ i /_lib/malarz/, zgodność zasad rysownika z silnikiem oraz testy
samego silnika (node --test, unittest voxel), gdy klon na przypiętym commicie jest pod ręką (`narzedzia.py instaluj
silnikjava` albo JARVO_SILNIKJAVA_SRC)."""

from __future__ import annotations

import array
import importlib
import os
import re
import shutil
import subprocess
import sys
import urllib.request
from pathlib import Path

import pytest

REPO = Path(__file__).resolve().parents[1]
SKRYPTY = REPO / "profiles" / "jarvo-wideo" / "scripts"
sys.path.insert(0, str(SKRYPTY))
sys.path.insert(0, str(REPO / "scripts"))

class _Fonty:
    """Atrapa google/fonts: Kalam (ofl, statyczne), Special Elite (apache), Nima (brak)."""
    def __init__(self, ttf: bytes):
        self.ttf, self.pobrane = ttf, []

    def pliki(self, rodzina, licencja="ofl"):
        return {("kalam", "ofl"): ["Kalam-Regular.ttf", "OFL.txt"],
                ("specialelite", "apache"): ["SpecialElite-Regular.ttf", "LICENSE.txt"]}.get((rodzina, licencja), [])

    def plik(self, rodzina, nazwa, licencja="ofl"):
        self.pobrane.append(nazwa)
        return self.ttf if nazwa.endswith(".ttf") else b"licencja"


def test_hq_lib_file_silnikjava(tmp_path):
    sys.path.insert(0, str(REPO / "hq" / "plugin"))
    core = importlib.import_module("hq_core")
    sj = tmp_path / "sj"
    (sj / "src").mkdir(parents=True)
    (sj / "src" / "index.js").write_text("x", encoding="utf-8")
    mal = sj / ".claude" / "skills" / "malarz" / "lib"
    mal.mkdir(parents=True)
    (mal / "pedzel.js").write_text("x", encoding="utf-8")
    nm = tmp_path / "nm"
    nm.mkdir()
    assert core.lib_file("silnikjava/src/index.js", nm, silnikjava_root=sj) == (sj / "src" / "index.js").resolve()
    assert core.lib_file("malarz/lib/pedzel.js", nm, malarz_root=sj / ".claude" / "skills" / "malarz") == \
        (mal / "pedzel.js").resolve()
    assert core.lib_file("silnikjava/.claude/skills/malarz/lib/pedzel.js", nm, silnikjava_root=sj) is None
    assert core.MALARZ_ROOT.parts[-4:] == ("silnikjava", ".claude", "skills", "malarz")


