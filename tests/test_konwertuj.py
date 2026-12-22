"""Konwerter plików floty (shared/skills/konwersja-plikow): rozmiary, strony, trasy, polecenia silników, CLI.

Silniki (Pillow, ffmpeg, pandoc…) są tu podstawione: trasy i polecenia sprawdzamy bez narzędzi. Prawdziwe konwersje
na końcu, gdy narzędzie jest na maszynie (w obrazie Jarva są wszystkie poza LibreOffice; natywnie test na żywo
tests/live/natywnie_dokumenty.py na zainstalowanym JARVO_ROOT). Natywnie (docs/NATYWNIE.md E04, E07, E09): programy
pełną ścieżką i bez okna konsoli, exiftool z argumentami w UTF-8 z wejścia, PDFium zamiast Ghostscriptu (w tym
procesie albo w Pythonie venvu OCR), LibreOffice właściciela, przejście do Pythona z Pillow.
"""

from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

import pytest

from conftest import load_script

PIL_WEJ = {"jpg", "png", "webp", "heic", "gif", "tiff"}
PIL_WYJ = {"jpg", "png", "webp", "heic", "gif", "tiff", "pdf", "ico"}
ENKODERY = """ V..... libx264   H.264
 V..... libvpx-vp9  VP9
 A..... libmp3lame  MP3
 A..... libopus     Opus
 A..... aac         AAC
"""
DEKODERY = " V..... librsvg  SVG\n"


WSZYSTKIE = {"pillow", "ffmpeg", "pdfium", "qpdf", "pandoc", "chromium"}      # jak natywnie (bez Ghostscriptu)
OBRAZ = {"pillow", "ffmpeg", "ghostscript", "qpdf", "pandoc", "chromium"}     # obraz Jarva bez venvu OCR


# --------------------------------------------------------------------------- rozmiar, strony, nazwy

# --------------------------------------------------------------------------- trasy

# --------------------------------------------------------------------------- polecenia silników

# --------------------------------------------------------------------------- konwersja i CLI

# --------------------------------------------------------------------------- metadane

# wynik `exiftool -j -G1 -a -s -n` dla zdjęcia z iPhone'a (skrót)
IPHONE = {
    "SourceFile": "/x/IMG_2041.jpg", "System:FileName": "IMG_2041.jpg", "System:FileModifyDate": "2026:10:07 10:00:00",
    "File:FileType": "JPEG", "File:Comment": "tajny komentarz", "IFD0:Make": "Apple", "IFD0:Model": "iPhone 15 Pro",
    "IFD0:Orientation": 6, "IFD0:Software": "18.1", "ExifIFD:DateTimeOriginal": "2026:10:05 14:31:00",
    "ExifIFD:OffsetTimeOriginal": "+02:00", "ExifIFD:LensModel": "iPhone 15 Pro back camera", "ExifIFD:ColorSpace": 65535,
    "GPS:GPSLatitude": 50.0614, "GPS:GPSLongitude": 19.9366, "Composite:GPSLatitude": 50.0614,
    "Composite:GPSLongitude": 19.9366, "Composite:GPSPosition": "50.0614 19.9366", "XMP-dc:Description": "Dom przy Rynku",
    "IPTC:Keywords": ["dom", "rynek"], "IFD0:Artist": "Jan Kowalski", "ExifIFD:ImageUniqueID": "ABC123",
    "IFD1:ThumbnailImage": "(Binary data 3170 bytes, use -b option to extract)", "ICC_Profile:DeviceModel": "Apple",
    "ICC_Profile:ProfileDateTime": "2022:01:01 00:00:00", "ExifIFD:UserComment": "",
}
# film po przepakowaniu przez ffmpeg: zerowe daty w nagłówkach to brak daty
CZYSTY_FILM = {"QuickTime:CreateDate": "0000:00:00 00:00:00", "Track1:TrackCreateDate": "0000:00:00 00:00:00",
               "Track1:HandlerDescription": "VideoHandler", "Track1:VendorID": "FFmpeg", "Composite:Rotation": 270}


# --------------------------------------------------------------------------- prawdziwe narzędzia (obraz Jarva)

def _pil():
    try:
        import PIL  # noqa: F401
        return True
    except ImportError:
        return False


# --------------------------------------------------------------------------- metadane dokumentów

CORE = ('<?xml version="1.0"?><cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/'
        'core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:dcterms="http://purl.org/dc/terms/">'
        '<dc:title>Oferta dla klienta</dc:title><dc:creator>Jan Kowalski</dc:creator>'
        '<cp:lastModifiedBy>Anna Nowak</cp:lastModifiedBy><cp:revision>14</cp:revision>'
        '<dcterms:created>2026-10-05T14:31:00Z</dcterms:created></cp:coreProperties>')
APP = ('<?xml version="1.0"?><Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/extended-properties">'
       '<Template>Normal.dotm</Template><TotalTime>95</TotalTime><Pages>2</Pages><Application>Microsoft Office Word'
       '</Application><Company>Kowalski Sp. z o.o.</Company></Properties>')
CUSTOM = ('<?xml version="1.0"?><Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/custom-properties" '
          'xmlns:vt="http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes"><property name="Klient" '
          'pid="2"><vt:lpwstr>Bank X</vt:lpwstr></property></Properties>')
TRESC = b'<w:document><w:body><w:p><w:ins w:author="Anna Nowak"><w:r><w:t>nowe</w:t></w:r></w:ins></w:p></w:body></w:document>'


def _docx(p: Path, czesci: dict) -> Path:
    import zipfile
    with zipfile.ZipFile(p, "w", zipfile.ZIP_DEFLATED) as z:
        for nazwa, dane in czesci.items():
            z.writestr(zipfile.ZipInfo(nazwa, date_time=(2026, 10, 5, 14, 31, 0)), dane)
        z.comment = b"Jan K."
    return p


# --------------------------------------------------------------------------- natywnie (docs/NATYWNIE.md E04, E07, E09)

def pdf_z_tekstem(p: Path, tekst: str = "Faktura 2026 Zolc", stron: int = 1) -> Path:
    """Najmniejszy poprawny PDF z tekstem Helvetica na każdej stronie (bez narzędzi, z policzoną tablicą xref)."""
    kids = " ".join(f"{3 + 2 * i} 0 R" for i in range(stron))
    obiekty = [b"<< /Type /Catalog /Pages 2 0 R >>", f"<< /Type /Pages /Kids [{kids}] /Count {stron} >>".encode()]
    font = 3 + 2 * stron
    for i in range(stron):
        tresc = f"BT /F1 24 Tf 72 720 Td ({tekst} {i + 1}) Tj ET".encode("latin-1")
        obiekty.append(f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents {4 + 2 * i} 0 R "
                       f"/Resources << /Font << /F1 {font} 0 R >> >> >>".encode())
        obiekty.append(b"<< /Length %d >>\nstream\n" % len(tresc) + tresc + b"\nendstream")
    obiekty.append(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>")
    out, offsety = bytearray(b"%PDF-1.4\n"), []
    for i, o in enumerate(obiekty, 1):
        offsety.append(len(out))
        out += b"%d 0 obj\n" % i + o + b"\nendobj\n"
    xref = len(out)
    out += b"xref\n0 %d\n0000000000 65535 f \n" % (len(obiekty) + 1)
    out += b"".join(b"%010d 00000 n \n" % off for off in offsety)
    out += b"trailer\n<< /Size %d /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n" % (len(obiekty) + 1, xref)
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_bytes(bytes(out))
    return p


def pdf_z_obrazem(p: Path, w: int = 600, h: int = 400) -> Path:
    """PDF A4 z jednym obrazem RGB w Flate (szum: Flate prawie nie zmniejsza, JPEG tak), bez narzędzi."""
    import random
    import zlib
    obraz = zlib.compress(random.Random(2026).randbytes(w * h * 3), 6)
    tresc = b"q 500 0 0 333 40 400 cm /Im0 Do Q"
    obiekty = [b"<< /Type /Catalog /Pages 2 0 R >>", b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
               b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 5 0 R "
               b"/Resources << /XObject << /Im0 4 0 R >> >> >>",
               b"<< /Type /XObject /Subtype /Image /Width %d /Height %d /ColorSpace /DeviceRGB /BitsPerComponent 8 "
               b"/Filter /FlateDecode /Length %d >>\nstream\n" % (w, h, len(obraz)) + obraz + b"\nendstream",
               b"<< /Length %d >>\nstream\n" % len(tresc) + tresc + b"\nendstream"]
    out, offsety = bytearray(b"%PDF-1.4\n"), []
    for i, o in enumerate(obiekty, 1):
        offsety.append(len(out))
        out += b"%d 0 obj\n" % i + o + b"\nendobj\n"
    xref = len(out)
    out += b"xref\n0 %d\n0000000000 65535 f \n" % (len(obiekty) + 1)
    out += b"".join(b"%010d 00000 n \n" % off for off in offsety)
    out += b"trailer\n<< /Size %d /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n" % (len(obiekty) + 1, xref)
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_bytes(bytes(out))
    return p


# --------------------------------------------------------------------------- SVG → PNG przez Chromium (E09, macOS)

def _svg(p: Path, korzen: str, tresc: str = '<rect width="40" height="20" fill="#d4213d"/>') -> Path:
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text(f'<?xml version="1.0"?>\n<!-- logo -->\n<svg xmlns="http://www.w3.org/2000/svg" {korzen}>{tresc}'
                 "</svg>\n", encoding="utf-8")
    return p


# --------------------------------------------------------------------------- pikepdf w Pythonie venvu narzędzi (panel)

def _atrapa_pikepdf(tmp_path: Path, wynik: dict, nazwa: str = "tools-python") -> Path:
    """Python venvu narzędzi: `-c "import pikepdf, PIL"` kończy się kodem 0, zadanie JSON z wejścia → `wynik`."""
    import atrapy
    kod = ("import json, sys\nif '-c' in sys.argv:\n    raise SystemExit(0)\nz = json.loads(sys.stdin.read())\n"
           f"w = {wynik!r}\nw['argv'] = sys.argv[1:]\nw['zadanie'] = z\nprint('log')\nprint(json.dumps(w))\n"
           "raise SystemExit(1 if w.get('blad') else 0)\n")
    return atrapy.program(tmp_path, nazwa, kod)


# --------------------------------------------------------------------------- LibreOffice: snap, graf po instalacji

# --------------------------------------------------------------------------- piaskownica Chromium i ścieżki obrazu

# --------------------------------------------------------------------------- natywnie: prawdziwe programy

# --------------------------------------------------------------------------- test na żywo: tests/live/natywnie_dokumenty.py

def test_test_na_zywo_przegladarka_to_chrome_z_systemu(tmp_path, monkeypatch):
    """Punkt 1 testu na żywo: natywnie CHROME_PATH to Google Chrome z systemu (jarvo/chrome.py, decyzja z 29.11), nie
    kopia w `<program>`; brak Chrome kończy się zdaniem z poleceniem instalacji."""
    import types
    live = load_script("tests/live/natywnie_dokumenty.py", "natywnie_dokumenty_test")
    program = tmp_path / "jarvo" / "program"
    systemowy, kopia = tmp_path / "opt" / "google" / "chrome" / "chrome", program / "narzedzia" / "chs" / "chrome"
    for p in (systemowy, kopia):
        p.parent.mkdir(parents=True)
        p.write_bytes(b"")
    markowy = {"tak": True}
    monkeypatch.setattr(live.chrome, "markowy", lambda p: markowy["tak"])
    inst = object.__new__(live.Instalacja)
    inst.u = types.SimpleNamespace(program=program)

    def blad(chrome_path, proba):
        inst.chrome, inst.env = chrome_path, {live.chrome.ZMIENNA_PROBY: str(proba)}
        return inst.blad_przegladarki()
    assert blad(str(systemowy), systemowy) is None
    assert "brak CHROME_PATH" in blad(None, tmp_path / "nie-ma") and "Brak Google Chrome" in blad(None, systemowy)
    assert "którego nie ma" in blad(str(tmp_path / "nie-ma"), systemowy)
    assert "to nie Google Chrome z systemu" in blad(str(kopia), systemowy)
    assert "z marką Google" in blad(str(kopia), kopia), "kopia przeglądarki w <program> to stan sprzed decyzji"
    markowy["tak"] = False
    assert "z marką Google" in blad(str(systemowy), systemowy), "Chromium bez marki to nie Google Chrome"


# --------------------------------------------------------------------------- jarvo: pack.py natywnie (F05)

