"""VPS: spójne kopie SQLite i niezależny od odtworzonych plików spis źródeł."""
from __future__ import annotations

import hashlib
import json
import os
import sqlite3
import sys
from contextlib import closing
from pathlib import Path


ROZMOWY = Path("jarvo/state/rozmowy.db")


def _blad(exc):
    raise exc


def _bazy(root: Path) -> set[Path]:
    bazy = set()
    for katalog, _, pliki in os.walk(root, onerror=_blad):
        for nazwa in pliki:
            if nazwa.endswith(".db"):
                p = Path(katalog) / nazwa
                if p.is_symlink() or not p.is_file() or not p.stat().st_size:
                    raise ValueError(f"Nieprawidłowa baza: {p.relative_to(root)}")
                bazy.add(p.relative_to(root))
    if not bazy:
        raise ValueError("Nie znaleziono żadnej bazy SQLite")
    return bazy


def _suma(plik: Path) -> str:
    h = hashlib.sha256()
    with plik.open("rb") as f:
        for blok in iter(lambda: f.read(1024 * 1024), b""):
            h.update(blok)
    return h.hexdigest()


def _odczyt(plik: Path):
    return closing(sqlite3.connect(plik.absolute().as_uri() + "?mode=ro", uri=True))


def przygotuj(dane: Path, etap: Path) -> None:
    zrodla = _bazy(dane)
    spis = {}
    for rel in sorted(zrodla):
        cel = etap / "sqlite" / rel
        cel.parent.mkdir(parents=True, exist_ok=True)
        with _odczyt(dane / rel) as baza, closing(sqlite3.connect(cel)) as kopia:
            baza.backup(kopia)
        spis[rel.as_posix()] = _suma(cel)
    if zrodla != _bazy(dane):
        raise ValueError("Zestaw baz zmienił się w czasie kopiowania")
    (etap / "bazy.json").write_text(json.dumps(spis, sort_keys=True), encoding="utf-8")


def sprawdz(etap: Path) -> int:
    spis = json.loads((etap / "bazy.json").read_text(encoding="utf-8"))
    katalog = etap / "sqlite"
    bazy = _bazy(katalog)
    if not isinstance(spis, dict) or set(spis) != {p.as_posix() for p in bazy}:
        raise ValueError("Zestaw odtworzonych baz różni się od spisu źródeł")
    for rel in sorted(bazy):
        plik = katalog / rel
        if _suma(plik) != spis[rel.as_posix()]:
            raise ValueError(f"Niezgodna suma: {rel}")
        with _odczyt(plik) as db:
            if db.execute("PRAGMA integrity_check").fetchall() != [("ok",)]:
                raise ValueError(f"Niespójna baza: {rel}")
            if rel == ROZMOWY:
                db.execute("SELECT w.id, e.watek_id FROM watki w LEFT JOIN wpisy e ON e.watek_id=w.id LIMIT 1").fetchone()
    return len(bazy)


if __name__ == "__main__":
    if sys.argv[1] == "przygotuj":
        przygotuj(Path(sys.argv[2]), Path(sys.argv[3]))
    elif sys.argv[1] == "sprawdz":
        print(f"Sprawdzone bazy: {sprawdz(Path(sys.argv[2]))}")
    else:
        sys.exit("Polecenie: przygotuj albo sprawdz")
