"""Kroje OFL do napisów i typografii: pliki z sumami, kroje.css, lista w edytorze i CSS z data: URL dla renderu."""

import importlib.util
import json
import re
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
CMAP_JS = r"""
const fs = require("fs"), zlib = require("zlib");
function cmap(buf) {
  let o = 12; const n = buf.readUInt16BE(o); o = 48;
  const b128 = () => { let v = 0; for (let i = 0; i < 5; i++) { const x = buf[o++]; v = v * 128 + (x & 127); if (!(x & 128)) return v; } };
  const dir = [];
  for (let i = 0; i < n; i++) {
    const f = buf[o++], tag = f & 63, ver = f >> 6;
    if (tag === 63) o += 4;
    const orig = b128(), tr = (tag === 10 || tag === 11) ? ver === 0 : ver !== 0;
    dir.push({ tag, len: tr ? b128() : orig });
  }
  const data = zlib.brotliDecompressSync(buf.subarray(o, o + buf.readUInt32BE(20)));
  let p = 0, t = null;
  for (const d of dir) { if (d.tag === 0) t = data.subarray(p, p + d.len); p += d.len; }
  const out = new Set(), recs = t.readUInt16BE(2);
  for (let r = 0; r < recs; r++) {
    const s = t.subarray(t.readUInt32BE(4 + r * 8 + 4)), fmt = s.readUInt16BE(0);
    if (fmt === 4) {
      const seg = s.readUInt16BE(6) / 2;
      for (let i = 0; i < seg; i++) {
        const end = s.readUInt16BE(14 + i * 2), start = s.readUInt16BE(16 + seg * 2 + i * 2);
        const delta = s.readInt16BE(16 + seg * 4 + i * 2), roOff = 16 + seg * 6 + i * 2, ro = s.readUInt16BE(roOff);
        for (let c = start; c <= end && c !== 0xffff; c++) {
          const g = ro ? s.readUInt16BE(roOff + ro + (c - start) * 2) : (c + delta) & 0xffff;
          if (g) out.add(c);
        }
      }
    } else if (fmt === 12) {
      for (let i = 0, k = s.readUInt32BE(12); i < k; i++) for (let c = s.readUInt32BE(16 + i * 12); c <= s.readUInt32BE(20 + i * 12); c++) out.add(c);
    }
  }
  return [...out];
}
const wynik = {};
for (const f of process.argv.slice(1)) wynik[f] = cmap(fs.readFileSync(f));
console.log(JSON.stringify(wynik));
"""


@pytest.mark.skipif(not shutil.which("node"), reason="brak node")
def test_napis_bierze_grubosc_z_listy_krojow(tmp_path):
    js = (ROOT / "hq" / "web" / "src" / "44-napisy.js").read_text(encoding="utf-8")
    prog = js + """
const f = (font, bold) => textFont({ font, bold, size: 64 }, 1920, 1080).font.split(" ")[0];
console.log(JSON.stringify([f("'Anton', Impact, sans-serif"), f("'Anton', Impact, sans-serif", false),
  f("'Barlow Condensed', 'Arial Narrow', sans-serif", false), f("'Nowy Krój', serif"), f("'Nowy Krój', serif", false), f(undefined)]));"""
    assert json.loads(_node(tmp_path, prog)) == ["400", "400", "600", "800", "500", "800"]
