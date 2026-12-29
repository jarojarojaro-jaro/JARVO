#!/usr/bin/env python3
"""Odcisk wersji plików, do której przypinamy zgodę A2 (publikacja, wdrożenie, wysyłka, wydatek).

Zgoda człowieka dotyczy dokładnie tej wersji: wykonawca podaje odcisk, prosząc o zgodę, a przed akcją sprawdza,
że pliki się nie zmieniły. Poprawka po zgodzie zmienia odcisk, więc wymaga nowej zgody (za ECC operator-approval-loop).

  python3 scripts/odcisk.py out/do-publikacji out/kalendarz.csv
  python3 scripts/odcisk.py out/site/dist --sprawdz 3f9c0a1b2d4e     # 0 = ta sama wersja, 1 = zmiana

Odcisk = pierwsze 12 znaków SHA-256 z listy (ścieżka względna, zawartość) wszystkich plików, posortowanej.
Pliki systemowe (.DS_Store, __pycache__) nie wchodzą do odcisku. Pliki za dowiązaniem do katalogu wchodzą, bo
wdrożenie też je weźmie. Katalogu albo pliku, którego nie da się odczytać, skrypt nie pomija: nie ma wtedy odcisku
(kod 1 i nazwa miejsca), bo zgoda objęłaby coś, czego nikt nie sprawdził.
"""

from __future__ import annotations

import argparse
import hashlib
import os
import stat
import sys
from pathlib import Path

POMIN = {".DS_Store", "__pycache__", "Thumbs.db"}
DLUGOSC = 12


def _nieczytelne(sciezka: Path | str, e: OSError) -> SystemExit:
    return SystemExit(f"✗ nie mogę przeczytać {sciezka} ({e.strerror or e}): bez tego nie ma odcisku ani zgody")


def _z_katalogu(katalog: Path, rel: str, rodzice: tuple[str, ...]) -> list[tuple[str, Path]]:
    """Pliki katalogu z podkatalogami, także za dowiązaniem. `rodzice`: prawdziwe ścieżki katalogów, w których już
    jesteśmy; dowiązanie do jednego z nich nie miałoby końca."""
    prawdziwy = os.path.realpath(katalog)
    if prawdziwy in rodzice:
        raise SystemExit(f"✗ dowiązanie prowadzi w kółko: {katalog}; usuń je i policz odcisk jeszcze raz")
    out = []
    try:
        with os.scandir(katalog) as wpisy:
            nazwy = [w.name for w in wpisy if w.name not in POMIN]
    except OSError as e:
        raise _nieczytelne(katalog, e) from None
    for nazwa in nazwy:
        p, rel_p = katalog / nazwa, f"{rel}/{nazwa}"
        try:
            tryb = p.stat().st_mode
        except FileNotFoundError:
            if p.is_symlink():               # dowiązanie donikąd: nie ma czego wdrożyć
                continue
            raise SystemExit(f"✗ {p} zniknął w trakcie liczenia odcisku: policz jeszcze raz") from None
        except OSError as e:
            raise _nieczytelne(p, e) from None
        if stat.S_ISDIR(tryb):
            out += _z_katalogu(p, rel_p, (*rodzice, prawdziwy))
        elif stat.S_ISREG(tryb):
            out.append((rel_p, p))
    return out


def pliki(sciezki: list[Path]) -> list[tuple[str, Path]]:
    out = []
    for s in sciezki:
        if s.is_file():
            out.append((s.name, s))
        elif s.is_dir():
            out += _z_katalogu(s, s.name, ())
        else:
            raise SystemExit(f"nie ma: {s}")
    return sorted(out)


def odcisk(sciezki: list[Path]) -> tuple[str, int]:
    lista = pliki(sciezki)
    h = hashlib.sha256()
    for rel, p in lista:
        h.update(rel.encode("utf-8", "surrogateescape") + b"\0")
        try:
            h.update(hashlib.sha256(p.read_bytes()).digest())
        except OSError as e:
            raise _nieczytelne(p, e) from None
    return h.hexdigest()[:DLUGOSC], len(lista)


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("sciezki", nargs="+", type=Path, help="pliki albo katalogi objęte zgodą")
    ap.add_argument("--sprawdz", metavar="ODCISK", help="odcisk z zgody: kod 0 = ta sama wersja, 1 = pliki się zmieniły")
    a = ap.parse_args(argv)
    wynik, n = odcisk(a.sciezki)
    if a.sprawdz is not None:
        if wynik == a.sprawdz.strip().lower()[:DLUGOSC]:
            print(f"✓ odcisk {wynik} zgodny ze zgodą ({n} plików)")
            return 0
        if not a.sprawdz.strip():
            print(f"✗ zgoda bez odcisku niczego nie potwierdza: te pliki mają odcisk {wynik}, potrzebna nowa zgoda")
            return 1
        print(f"✗ odcisk {wynik} ≠ {a.sprawdz} ze zgody: pliki zmieniły się po zgodzie, potrzebna nowa zgoda")
        return 1
    print(f"odcisk: {wynik} ({n} plików)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
