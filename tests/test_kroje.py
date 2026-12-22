"""Kroje OFL do napisów i typografii: pliki z sumami, kroje.css, lista w edytorze i CSS z data: URL dla renderu."""

import json
import shutil
import subprocess
import sys
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "hq" / "plugin"))

def test_style_css_laduje_kroje_lokalnie():
    css = (ROOT / "hq" / "web" / "style.css").read_text(encoding="utf-8")
    assert '@import url("fonts/kroje/kroje.css");' in css
    assert css.index("fonts/kroje/kroje.css") < css.index("{")    # @import przed pierwszą regułą


def _node(tmp_path: Path, kod: str) -> str:
    """Program node z pliku (nie `node -e`: kod z dwóch plików źródłowych przekracza limit wiersza poleceń Windows,
    WinError 206); wynik ze stdout."""
    plik = tmp_path / "program.cjs"
    plik.write_text(kod, encoding="utf-8")
    return subprocess.run([shutil.which("node"), str(plik)], capture_output=True, text=True, encoding="utf-8",
                          check=True).stdout


# Mapa znaków (cmap) z pliku woff2: tabele są skompresowane Brotli (node ma go w zlib, Python w stdlib nie),
# cmap nie ma transformacji, więc wystarczy katalog tabel i format 4/12. Sam podzbiór latin-ext w nazwie pliku
# nie wystarcza: Lilita One i Fredoka miały latin-ext bez „ą”, „ę”, „ś” (przeglądarka brała krój zastępczy).


@pytest.mark.skipif(not shutil.which("node"), reason="brak node")
def test_napis_bierze_grubosc_z_listy_krojow(tmp_path):
    js = (ROOT / "hq" / "web" / "src" / "44-napisy.js").read_text(encoding="utf-8")
    prog = js + """
const f = (font, bold) => textFont({ font, bold, size: 64 }, 1920, 1080).font.split(" ")[0];
console.log(JSON.stringify([f("'Anton', Impact, sans-serif"), f("'Anton', Impact, sans-serif", false),
  f("'Barlow Condensed', 'Arial Narrow', sans-serif", false), f("'Nowy Krój', serif"), f("'Nowy Krój', serif", false), f(undefined)]));"""
    assert json.loads(_node(tmp_path, prog)) == ["400", "400", "600", "800", "500", "800"]
