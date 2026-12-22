#!/usr/bin/env python3
"""Dokumenty i OCR na żywo (docs/NATYWNIE.md etap E8: E01–E07, E09, E10, F05): instalacja natywna.

    python -X utf8 -B tests/live/natywnie_dokumenty.py --wyniki <katalog> [--korzen <JARVO_ROOT>] [--zostaw]
        [--punkty 1,2,7]

Sprawdza skrypty floty tak, jak wołają je agenci na zainstalowanym korzeniu (--korzen, JARVO_ROOT
albo domyślny katalog systemu, jak polecenie jarvo): kopie z profilu jarvo w `<dane>/profiles/jarvo` (skille
`pliki/konwersja-plikow` i `pliki/odczyt-ekranu`, skrypt `pack.py`), uruchamiane Pythonem skryptów
floty (@@PY@@ = Python venvu narzędzi z `<stan>/narzedzia.json`) w środowisku procesów Jarva (`<stan>/srodowisko.json`: PATH
z bin-floty i programami z instalacji, CHROME_PATH, JARVO_OCR_PYTHON, JARVO_TOOLS_PYTHON, TESSDATA_PREFIX…). Pliki
próby leżą w `<dane>/jarvo/workspaces/test-dokumenty-<czas>/Michał Żółć/`.
Pliki próby znikają po teście, także po błędzie (--zostaw: zostają). Skrypt działa na samej bibliotece standardowej
(dowolny Python 3.11+).

Punkty:
  1. programy i silniki: pandoc, qpdf, exiftool, ffmpeg, ffprobe, tesseract (bin-floty) są w `<program>`
     (nie z PATH właściciela), a CHROME_PATH to Google Chrome z systemu, nie kopia w `<program>`; `konwertuj.py --formaty` ma pillow, ffmpeg,
     pdfium, pikepdf, qpdf, pandoc i chromium, a PDFium i pikepdf biegną w Pythonie skryptów (venv narzędzi);
     `ocr.py --stan`: Indra z modelami, Tesseract z językiem pol, strony PDF dla Tesseracta przez pypdfium2
  2. md → pdf (pandoc + Chromium) z polskim tekstem i tabelą; ten PDF → txt (PDFium) ma „Zażółć gęślą jaźń”
  3. docx → pdf: DOCX z pandoca, potem PDF trasą pandoc → Chromium (bez LibreOffice), a z LibreOffice jego trasą;
     tekst PDF z polskimi znakami
  5. metadane zdjęcia w „Michał Żółć”: JPG z GPS i telefonem (exiftool), `--metadane` je pokazuje, `--usun-metadane`
     daje plik bez nich (sprawdzone też samym exiftoolem), a zamiana PNG → JPG (Pillow) wychodzi bez metadanych
  6. PDF: qpdf --linearize i --check-linearization, `--polacz` (liczba stron), PDF → PNG stron (PDFium); mniejszy PDF
     (`--na pdf --jakosc 40`) ze zdjęciem 1600×1200 w środku: wynik mniejszy, natywnie przez pikepdf
  7. OCR: zrzut ekranu (Chromium) z polskim tekstem i przyciskiem „Zapisz zmiany”: Indra i Tesseract czytają polskie
     litery, `--szukaj Zapisz` daje środek napisu; „faktura_październik.png” w „Michał Żółć”: oba silniki czytają
     fakturę; PDF z punktu 2: Indra z warstwy tekstu, Tesseract ze strony wyrenderowanej przez pypdfium2; ten sam PDF
     z „\\r\\n\\r\\n” przed nagłówkiem (jak z poczty) czytają oba silniki
  8. pack.py: pakiet misji z polskimi nazwami, MANIFEST.json ze ścieżkami z „/”, pakiet.zip z nazwami UTF-8
 10. SVG → PNG (E09): `konwertuj.py logo.svg --na png` w wymiarach SVG i z `--rozmiar 50%` (FFmpeg z librsvg albo
     Chromium, gdzie librsvg brak, np. macOS), a do tego silnik Chromium wprost: PNG z przezroczystym tłem
Wynik: kod 0 = wszystkie wybrane punkty przeszły, 1 = któryś nie przeszedł albo nie ma instalacji, 2 = złe argumenty.
Raport JSON na stdout i w <wyniki>/raport.json: punkty z wynikiem albo błędem i czasem (`sek`), czas całości,
tryb, system i Python skryptów; postęp linia po linii na stderr. Na komputerze z instalacją natywną trwa ok. 1–2 min
"""
from __future__ import annotations

import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
if str(REPO) not in sys.path:
    sys.path.insert(0, str(REPO))

import natywnie_wspolne as nw  # noqa: E402

WINDOWS = os.name == "nt"
BEZ_OKNA = getattr(subprocess, "CREATE_NO_WINDOW", 0) if WINDOWS else 0
PNG = b"\x89PNG\r\n\x1a\n"
PIASKOWNICA_BLAD = re.compile(r"sandbox|namespace|zygote", re.I)


class Niepowodzenie(Exception):
    pass


def musi(warunek, opis: str) -> None:
    if not warunek:
        raise Niepowodzenie(opis)


# ----------------------------------------------------------------------------------------------- instalacja

class Srodowisko:
    """Wspólne: programy z PATH tego środowiska, skrypty floty jak w terminalu agenta, exiftool w UTF-8."""
    env: dict
    py: str
    chrome: str | None
    konwertuj: Path
    ocr: Path
    pack: Path

    def program(self, nazwa: str) -> str | None:
        return shutil.which(nazwa, path=self.env.get("PATH", ""))

    def uruchom(self, argv: list, cwd: Path, czas: float = 600, wejscie: bytes | None = None
                ) -> subprocess.CompletedProcess:
        """Program jak w terminalu agenta: to środowisko, katalog roboczy próby, bez okna konsoli."""
        argv = [str(x) for x in argv]
        if not os.path.dirname(argv[0]):
            argv[0] = self.program(argv[0]) or argv[0]
        r = subprocess.run(argv, cwd=str(cwd), env=self.env, capture_output=True, timeout=czas, creationflags=BEZ_OKNA,
                           input=wejscie, stdin=None if wejscie is not None else subprocess.DEVNULL)
        r.stdout = r.stdout.decode("utf-8", "replace")
        r.stderr = r.stderr.decode("utf-8", "replace")
        return r

    def skrypt(self, skrypt: str, *argumenty, cwd: Path, czas: float = 600, ok: bool = True
               ) -> subprocess.CompletedProcess:
        r = self.uruchom([*nw.argv_jarva(self.u, "skrypt", skrypt), *argumenty], cwd, czas)
        if ok:
            musi(r.returncode == 0, f"{skrypt} {' '.join(map(str, argumenty))[:160]}: kod {r.returncode}: "
                                    f"{(r.stderr or r.stdout).strip()[-600:]}")
        return r

    def json(self, skrypt: str, *argumenty, cwd: Path, czas: float = 600):
        r = self.skrypt(skrypt, *argumenty, cwd=cwd, czas=czas)
        try:
            return json.loads(r.stdout)
        except ValueError:
            raise Niepowodzenie(f"{skrypt}: wynik to nie JSON: {r.stdout[:300]!r}") from None

    def exiftool(self, argumenty: list[str], cwd: Path) -> subprocess.CompletedProcess:
        """exiftool z argumentami z wejścia w UTF-8 (jak konwertuj.py: wiersz poleceń Perla na Windows jest w ANSI)."""
        wejscie = "\n".join(["-charset", "filename=utf8", *argumenty]) + "\n"
        return self.uruchom(["exiftool", "-@", "-"], cwd, 300, wejscie.encode("utf-8"))


def zrzut(i: Srodowisko, html: str, cel: Path, tmp: Path, szer: int = 1200, wys: int = 500) -> Path:
    """Zrzut ekranu strony z dysku przez przeglądarkę Jarva (jak agent: `"$CHROME_PATH" --headless --screenshot`);
    na Linuksie, gdzie piaskownica nie rusza, druga próba bez niej."""
    strona = tmp / f"strona-{cel.stem}.html"
    strona.write_text(html, encoding="utf-8")
    bez = False
    for _ in range(2):
        with tempfile.TemporaryDirectory(prefix="zrzut-", ignore_cleanup_errors=True) as profil:
            r = i.uruchom([i.chrome, "--headless", *(["--no-sandbox"] if bez else []), "--disable-gpu",
                           "--no-first-run", "--hide-scrollbars", f"--user-data-dir={profil}",
                           f"--window-size={szer},{wys}", f"--screenshot={cel}", strona.resolve().as_uri()], tmp, 120)
        if cel.is_file() or bez or not sys.platform.startswith("linux") or not PIASKOWNICA_BLAD.search(r.stderr):
            break
        bez = True
    musi(cel.is_file() and cel.read_bytes()[:8] == PNG,
         f"Chromium nie zrobił zrzutu {cel.name}: kod {r.returncode}: {r.stderr.strip()[-300:]}")
    return cel


# ----------------------------------------------------------------------------------------------- punkty


SVG = ('<?xml version="1.0" encoding="UTF-8"?>\n<svg xmlns="http://www.w3.org/2000/svg" width="400" height="200" '
       'viewBox="0 0 400 200"><rect x="20" y="20" width="360" height="160" rx="24" fill="#d4213d"/>'
       '<text x="200" y="118" font-size="40" text-anchor="middle" fill="#fff" font-family="DejaVu Sans,Arial">'
       'Żółć</text></svg>\n')


