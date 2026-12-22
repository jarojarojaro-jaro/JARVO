"""„Edytuj ujęcie” filmu z kodu: `projekt.py z-kodu --strona` zapisuje źródło ujęć (strona, preset, odcinek osi strony
każdego klipu), `popraw-ujecie` bierze je z projektu, trasa /edit/ujecie zapisuje parametry strony i renderuje tylko
odcinek klipu w tle (zadanie z postępem, atrapa html_wideo.py), front liczy ten sam odcinek co edytor.py, a lista
mediów edytora pomija pliki robocze kontroli."""

from __future__ import annotations

import asyncio
import json
import shutil
import subprocess
from pathlib import Path

import pytest

from conftest import REPO, load_script

SKRYPTY = REPO / "profiles" / "jarvo-wideo" / "scripts"
HAS_FF = bool(shutil.which("ffmpeg") and shutil.which("ffprobe"))
POLA = [{"klucz": "tytul1", "typ": "tekst", "etykieta": "Tytuł 1", "wartosc": "PIERWSZE", "czas": [0, 2]},
        {"klucz": "tytul2", "typ": "tekst", "etykieta": "Tytuł 2", "wartosc": "DWANAŚCIE RÓL", "czas": [2, 4]},
        {"klucz": "akcent", "typ": "kolor", "etykieta": "Akcent", "wartosc": "#FF5500"}]

# atrapa html_wideo.py: zielony obraz rozmiaru kadru na --dlugosc, „klatka” na stdout jak prawdziwy przy JARVO_HTML_POSTEP
ATRAPA = r'''
import os, subprocess, sys
a = sys.argv
dl, fps, out = float(a[a.index("--dlugosc") + 1]), float(a[a.index("--fps") + 1]), a[a.index("-o") + 1]
open(out + ".argv", "w").write("\n".join(a[1:]))
if os.environ.get("JARVO_HTML_POSTEP") == "1":
    for _ in range(round(dl * fps)):
        print("klatka", flush=True)
subprocess.run(["ffmpeg", "-v", "error", "-y", "-f", "lavfi", "-i", f"color=c=green:s=320x180:r={fps:g}:d={dl}",
                "-c:v", "libx264", "-pix_fmt", "yuv420p", out], check=True)
'''


def kolor(path: Path, barwa: str, sek: float) -> Path:
    subprocess.run(["ffmpeg", "-v", "error", "-y", "-f", "lavfi", "-i", f"color=c={barwa}:s=320x180:r=30:d={sek}",
                    "-c:v", "libx264", "-pix_fmt", "yuv420p", str(path)], check=True)
    return path


class Req:
    def __init__(self, body):
        self.body = body

    async def json(self):
        return self.body


def _skrypty(tmp_path: Path) -> Path:
    """projekt.py, edytor.py i eksport_nle.py jak w dystrybucji (obok siebie, scripts/build.py) z atrapą html_wideo.py."""
    d = tmp_path / "skrypty"
    d.mkdir()
    shutil.copy(SKRYPTY / "projekt.py", d)
    for plik in ("edytor.py", "eksport_nle.py"):
        shutil.copy(REPO / "hq" / "plugin" / plik, d)
    (d / "html_wideo.py").write_text(ATRAPA, encoding="utf-8")
    return d


def test_edytor_ma_przycisk_ujecia_i_trase():
    src = (REPO / "hq" / "web" / "src" / "45-edytor.js").read_text(encoding="utf-8")
    assert src.count("setUjecie(c.id)") == 2                       # pasek klipu na komputerze i na telefonie
    assert "api.editUjecie(path, ujKlip.id, wartosci)" in src and "await saveNow()" in src
