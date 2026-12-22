"""Konwerter plików floty (shared/skills/konwersja-plikow): rozmiary, strony, trasy, polecenia silników, CLI.

Silniki (Pillow, ffmpeg, pandoc…) są tu podstawione: trasy i polecenia sprawdzamy bez narzędzi. Prawdziwe konwersje
na końcu, gdy narzędzie jest na maszynie (w obrazie Jarva są wszystkie poza LibreOffice; natywnie test na żywo
tests/live/natywnie_dokumenty.py na zainstalowanym JARVO_ROOT). Natywnie (docs/NATYWNIE.md E04, E07, E09): programy
pełną ścieżką i bez okna konsoli, exiftool z argumentami w UTF-8 z wejścia, PDFium zamiast Ghostscriptu (w tym
procesie albo w Pythonie venvu OCR), LibreOffice właściciela, przejście do Pythona z Pillow.
"""

from __future__ import annotations

from pathlib import Path


from conftest import load_script


# --------------------------------------------------------------------------- rozmiar, strony, nazwy

# --------------------------------------------------------------------------- trasy

# --------------------------------------------------------------------------- polecenia silników

# --------------------------------------------------------------------------- konwersja i CLI

# --------------------------------------------------------------------------- metadane

# wynik `exiftool -j -G1 -a -s -n` dla zdjęcia z iPhone'a (skrót)
# film po przepakowaniu przez ffmpeg: zerowe daty w nagłówkach to brak daty


# --------------------------------------------------------------------------- prawdziwe narzędzia (obraz Jarva)


# --------------------------------------------------------------------------- metadane dokumentów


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


# --------------------------------------------------------------------------- SVG → PNG przez Chromium (E09, macOS)


# --------------------------------------------------------------------------- pikepdf w Pythonie venvu narzędzi (panel)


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

