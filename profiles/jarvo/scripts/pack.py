#!/usr/bin/env python3
"""Składa wyniki kart misji w jeden pakiet.

    python3 pack.py <katalog-misji> --out <katalog-wyjściowy> [--skip zlozenie]

Zbiera <katalog-misji>/<rola>/out/ (każda karta misji ma własny katalog roboczy), kopiuje do
<out>/pakiet/<rola>/, zapisuje MANIFEST.json (pliki, rozmiary, sha256) i tworzy <out>/pakiet.zip.
ZIP zawiera tylko MANIFEST.json i wymienione w nim pliki. Dodatki w pakiet/ (np. INDEX.md
pisany przez agenta po złożeniu) zostają lokalnie. Nie podążamy za dowiązaniami.
"""

from __future__ import annotations

import argparse
import contextlib
import hashlib
import json
import os
import shutil
import stat
import sys
import tempfile
import zipfile
from pathlib import Path


def usun_katalog(p: Path) -> None:
    """shutil.rmtree, który na Windows usuwa też pliki tylko do odczytu (np. obiekty gita w out/ karty): bez zdjęcia
    atrybutu Windows odmawia (PermissionError), a poprzedni pakiet zostałby w połowie."""
    def zdejmij(funkcja, sciezka, *_):
        os.chmod(sciezka, stat.S_IWRITE)
        funkcja(sciezka)
    if sys.version_info >= (3, 12):
        shutil.rmtree(p, onexc=zdejmij)
    else:
        shutil.rmtree(p, onerror=zdejmij)


def sha256(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def _tryb(path: Path) -> int:
    info = path.lstat()
    if stat.S_ISLNK(info.st_mode) or getattr(info, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT:
        raise OSError(f"Dowiązanie w pakiecie misji: {path}")
    return info.st_mode


def _pliki(katalog: Path, kopia: Path | None = None):
    if kopia is not None:
        kopia.mkdir()
    for p in sorted(katalog.iterdir()):
        tryb = _tryb(p)
        cel = kopia / p.name if kopia is not None else None
        if stat.S_ISDIR(tryb):
            yield from _pliki(p, cel)
        elif stat.S_ISREG(tryb):
            if cel is not None:
                shutil.copy2(p, cel)
                yield cel
            else:
                yield p
        else:
            raise OSError(f"Nie jest zwykłym plikiem: {p}")


def _zloz(mission: Path, out: Path, skip: list[str], pack: Path) -> dict:
    manifest = {"mission": mission.name, "roles": {}}
    for role_dir in sorted(mission.iterdir()):
        if role_dir.name.startswith(".") or role_dir.name in skip or role_dir == out.parent:
            continue
        if not stat.S_ISDIR(_tryb(role_dir)):
            continue
        src = role_dir / "out"
        try:
            jest_out = stat.S_ISDIR(_tryb(src))
        except FileNotFoundError:
            jest_out = False
        if not jest_out:
            manifest["roles"][role_dir.name] = {"missing_out": True, "files": []}
            continue
        if src in out.parents:
            raise OSError(f"Katalog docelowy wewnątrz wyników roli: {src}")
        files = []
        for kopia in _pliki(src, pack / role_dir.name):
            files.append({"path": kopia.relative_to(pack).as_posix(), "bytes": kopia.stat().st_size,
                          "sha256": sha256(kopia)})
        manifest["roles"][role_dir.name] = {"missing_out": False, "files": files}

    (pack / "MANIFEST.json").write_text(json.dumps(manifest, ensure_ascii=False, indent=1), encoding="utf-8")
    zip_path = pack.parent / "pakiet.zip"
    # strict_timestamps=False: plik z datą sprzed 1980 (zerowa data z archiwum) dostaje w ZIP-ie 1980-01-01
    with zipfile.ZipFile(zip_path, "w", zipfile.ZIP_DEFLATED, strict_timestamps=False) as zf:
        zf.write(pack / "MANIFEST.json", "pakiet/MANIFEST.json")
        for role in manifest["roles"].values():
            for plik in role["files"]:
                zf.write(pack / plik["path"], "pakiet/" + plik["path"])
    return manifest


def _tylko_kopie(stare: Path) -> bool:
    """Nie kasuj prywatnych dopisków ani plików zmienionych po poprzednim złożeniu."""
    try:
        opis = stare / "MANIFEST.json"
        if not stat.S_ISREG(_tryb(opis)):
            return False
        role = json.loads(opis.read_text(encoding="utf-8"))["roles"]
        for katalog in stare.iterdir():
            if katalog == opis:
                continue
            if not stat.S_ISDIR(_tryb(katalog)):
                return False
            odciski = {f["path"]: f["sha256"] for f in role[katalog.name]["files"]}
            for p in _pliki(katalog):
                if odciski[p.relative_to(stare).as_posix()] != sha256(p):
                    return False
    except (OSError, ValueError, KeyError, TypeError):
        return False
    return True


def _opublikuj(nowe: Path, pack: Path) -> None:
    # Oddzielna kopia poza katalogiem tymczasowym: nawet błąd cofania nie usunie danych.
    stare = Path(tempfile.mkdtemp(prefix=".poprzedni-pakiet-", dir=pack.parent))
    with contextlib.ExitStack() as cofnij:
        cofnij.callback(stare.rmdir)
        for p in list(nowe.iterdir()):
            cel = pack / p.name
            if os.path.lexists(cel):
                poprzedni = cel.rename(stare / p.name)
                cofnij.callback(poprzedni.rename, cel)
            p.rename(cel)
            cofnij.callback(cel.rename, p)
        (nowe.parent / "pakiet.zip").replace(pack.parent / "pakiet.zip")
        cofnij.pop_all()
    try:
        if not any(stare.iterdir()) or _tylko_kopie(stare):
            usun_katalog(stare)
        else:
            print(f"Zachowano poprzednie katalogi z lokalnymi zmianami: {stare}", file=sys.stderr)
    except OSError as e:
        print(f"Pakiet gotowy, nie udało się posprzątać {stare}: {e}", file=sys.stderr)


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("mission_dir")
    ap.add_argument("--out", required=True)
    ap.add_argument("--skip", action="append", default=["zlozenie"], help="role do pominięcia (domyślnie zlozenie)")
    args = ap.parse_args(argv)

    mission = Path(args.mission_dir).resolve()
    out = Path(args.out).resolve()
    pack = out / "pakiet"
    zip_path = out / "pakiet.zip"
    try:
        pack.mkdir(parents=True, exist_ok=True)
        _tryb(pack)
        with tempfile.TemporaryDirectory(dir=out) as tmp:
            nowe = Path(tmp) / "pakiet"
            nowe.mkdir()
            manifest = _zloz(mission, out, args.skip, nowe)
            _opublikuj(nowe, pack)
    except OSError as e:
        print(f"Nie udało się złożyć pakietu: {e}", file=sys.stderr)
        return 1
    total = sum(len(r["files"]) for r in manifest["roles"].values())
    missing = [k for k, v in manifest["roles"].items() if v["missing_out"]]
    print(json.dumps({"pakiet": pack.as_posix(), "zip": zip_path.as_posix(), "plikow": total, "role": list(manifest["roles"]),
                      "brak_out": missing}, ensure_ascii=False, indent=1))
    return 0


if __name__ == "__main__":
    sys.exit(main())
