"""Przypadki i porównanie generatora grafiki strony: site/tools/swiat.py (z px.py i postacie.py).

Przypadek standardowy dla `porownaj.py` to `(etykieta, argv, pliki, stdin)`. Pełne porównanie
wygenerowanych plików (WebP, SVG) i błędów robi `porownaj(oryginal, jarvo)`: oba programy dostają
własne katalogi tymczasowe w bieżącym katalogu (cwd), kopię `site/tools` z wyroczni i cienki styk
`swiat_model.py`, a wyniki (kod, stdout, stderr bez ramek tracebacku, hashe i prawa plików) są
porównywane. Bez sieci i bez zapisu do prawdziwego site/assets.
"""

from __future__ import annotations

import hashlib
import os
import stat
import subprocess
import sys
import tempfile
from pathlib import Path

# Kopia cienkiego styku site/tools/swiat_model.py dla prób (w archiwum próby na flota-03
# nie ma katalogu site/tools z gałęzi Rusta). Treść musi być identyczna z plikiem w repo.
MOST = r'''#!/usr/bin/env python3
"""Cienki styk PIL (Pillow) dla natywnego swiat.rs: odczyt/resize robot-front.png i zapis WebP.

Protokół: linie JSON na stdin (op: stan/robot/save/koniec); przy save surowe RGBA tuż za linią;
odpowiedź na stdout: "ok\\n" (przy robot dodatkowo surowe RGBA) albo "blad\\tTyp\\ttekst\\n".
"""
import json
import sys

o = sys.stdout.buffer
try:
    from PIL import Image
except Exception as e:
    n = type(e)
    typ = n.__name__ if n.__module__ == "builtins" else n.__module__ + "." + n.__name__
    o.write(("blad\t%s\t%s\n" % (typ, e)).encode())
    raise SystemExit(1)

i = sys.stdin.buffer
for linia in iter(i.readline, b""):
    try:
        c = json.loads(linia)
        if c["op"] == "koniec":
            break
        if c["op"] == "robot":
            d = Image.open(c["src"]).convert("RGBA").resize((56, 91), Image.BOX).tobytes()
            o.write(b"ok\n" + d)
        elif c["op"] == "save":
            w, h = c["w"], c["h"]
            d = i.read(w * h * 4)
            if len(d) != w * h * 4:
                raise EOFError("krótkie dane RGBA")
            Image.frombytes("RGBA", (w, h), d).save(c["dst"], format="WEBP", lossless=True, quality=100, method=6)
            o.write(b"ok\n")
        else:
            o.write(b"ok\n")
    except Exception as e:
        n = type(e)
        typ = n.__name__ if n.__module__ == "builtins" else n.__module__ + "." + n.__name__
        o.write(("blad\t%s\t%s\n" % (typ, e)).encode())
    o.flush()
'''.encode("utf-8")


def przypadki():
    """Przypadek dla zbiorczego `porownaj.py`; pełne porównanie plików robi `porownaj` niżej."""
    yield ("swiat: pelny", [], {"site/tools/swiat_model.py": MOST}, b"")


def _normalizuj_traceback(bajty: bytes, korzen: Path) -> bytes:
    tekst = bajty.decode("utf-8", "surrogateescape").replace(str(korzen), "<PROBA>")
    znacznik = "Traceback (most recent call last):"
    if znacznik not in tekst:
        return tekst.encode("utf-8", "surrogateescape")
    linie = tekst.splitlines()
    wynik = []
    i = 0
    while i < len(linie):
        if linie[i].startswith(znacznik):
            wynik.append(znacznik)
            i += 1
            blok = []
            while i < len(linie) and not linie[i].startswith(znacznik):
                blok.append(linie[i])
                i += 1
            niepuste = [x for x in blok if x.strip()]
            if niepuste:
                ostatnia = next((x for x in niepuste if not x[0].isspace()), niepuste[-1])
                wynik.append(ostatnia.lstrip())
        else:
            wynik.append(linie[i])
            i += 1
    return ("\n".join(wynik) + "\n").encode("utf-8", "surrogateescape")


def _pliki(kat: Path) -> dict[str, tuple[int, str]]:
    wynik = {}
    for p in sorted(kat.rglob("*")):
        if not p.is_file() or p.is_symlink():
            continue
        rel = p.relative_to(kat).as_posix()
        dane = p.read_bytes()
        wynik[rel] = (stat.S_IMODE(p.lstat().st_mode), hashlib.sha256(dane).hexdigest())
    return wynik


def _przygotuj(kat: Path, oryginal: Path, scenariusz, argv: list[str]) -> dict[str, str]:
    zrodlo = oryginal / "site" / "tools"
    for nazwa in ("swiat.py", "px.py", "postacie.py", "robot-front.png"):
        p = zrodlo / nazwa
        if not p.is_file():
            raise FileNotFoundError(p)
    for d in ("home", "bin", "tmp", "site/tools"):
        (kat / d).mkdir(parents=True, exist_ok=True)
    for nazwa in ("swiat.py", "px.py", "postacie.py", "robot-front.png"):
        (kat / "site" / "tools" / nazwa).write_bytes((zrodlo / nazwa).read_bytes())
    (kat / "site" / "tools" / "swiat_model.py").write_bytes(MOST)
    scenariusz(kat, argv)
    return dict(
        PATH=str(kat / "bin"),
        HOME=str(kat / "home"),
        TMPDIR=str(kat / "tmp"),
        JARVO_ROOT=str(kat / "root"),
        HERMES_HOME=str(kat / "dane"),
        JARVO_REPO=str(kat),
        JARVO_HERMES_PYTHON=sys.executable,
        LC_ALL="C.UTF-8",
        TZ="UTC",
        COLUMNS="80",
        PYTHONHASHSEED="0",
        PYTHONDONTWRITEBYTECODE="1",
    )


def _uruchom(kat: Path, cmd: list[str], env: dict[str, str]) -> tuple[int, bytes, bytes]:
    proces = subprocess.run(
        cmd,
        cwd=kat,
        env=env,
        stdin=subprocess.DEVNULL,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        timeout=120,
    )
    return proces.returncode, proces.stdout, proces.stderr


def _scenariusz_pelny(kat: Path, _argv: list[str]) -> None:
    (kat / "site" / "assets").mkdir(parents=True, exist_ok=True)
    (kat / "site" / "assets" / "stary.txt").write_bytes(b"stary\n")


def _scenariusz_brak_robota(kat: Path, _argv: list[str]) -> None:
    (kat / "site" / "tools" / "robot-front.png").unlink()


def _scenariusz_zly_robot(kat: Path, _argv: list[str]) -> None:
    (kat / "site" / "tools" / "robot-front.png").write_bytes(b"to nie png\n")


def _scenariusz_assets_plik(kat: Path, _argv: list[str]) -> None:
    (kat / "site" / "assets").write_bytes(b"x")


def porownaj(oryginal: str | Path, jarvo: str | Path) -> int:
    """Porównuje oryginał i Rusta w katalogach tymczasowych w cwd; zwraca 0 albo 1."""
    oryginal = Path(oryginal).resolve()
    jarvo = str(Path(jarvo).resolve())
    scenariusze = (
        ("pelny", [], _scenariusz_pelny),
        ("brak_robota", [], _scenariusz_brak_robota),
        ("zly_robot", [], _scenariusz_zly_robot),
        ("assets_plik", [], _scenariusz_assets_plik),
    )
    bledy = 0
    for etykieta, argv, scenariusz in scenariusze:
        with tempfile.TemporaryDirectory(dir=Path.cwd(), prefix="ilustracje-p-") as a_dir, \
                tempfile.TemporaryDirectory(dir=Path.cwd(), prefix="ilustracje-r-") as b_dir:
            a = Path(a_dir)
            b = Path(b_dir)
            env_a = _przygotuj(a, oryginal, scenariusz, argv)
            env_b = _przygotuj(b, oryginal, scenariusz, argv)
            kod_a, out_a, err_a = _uruchom(
                a, [sys.executable, "-B", str(a / "site" / "tools" / "swiat.py"), *argv], env_a
            )
            kod_b, out_b, err_b = _uruchom(b, [jarvo, "skrypt", "swiat", *argv], env_b)
            out_a = out_a.replace(str(a).encode(), b"<PROBA>")
            out_b = out_b.replace(str(b).encode(), b"<PROBA>")
            err_a = _normalizuj_traceback(err_a, a)
            err_b = _normalizuj_traceback(err_b, b)
            pliki_a = _pliki(a)
            pliki_b = _pliki(b)
            roznice = []
            if kod_a != kod_b:
                roznice.append(f"kod: {kod_a} != {kod_b}")
            if out_a != out_b:
                roznice.append(f"stdout: {out_a!r} != {out_b!r}")
            if err_a != err_b:
                roznice.append(f"stderr: {err_a!r} != {err_b!r}")
            if pliki_a != pliki_b:
                for klucz in sorted(pliki_a.keys() | pliki_b.keys()):
                    if pliki_a.get(klucz) != pliki_b.get(klucz):
                        roznice.append(f"plik {klucz}: {pliki_a.get(klucz)} != {pliki_b.get(klucz)}")
            if roznice:
                bledy += 1
                print(f"ROZNICA {etykieta}:", *roznice, sep="\n  ")
            else:
                print(f"OK {etykieta}: {len(pliki_a)} plikow, kod {kod_a}")
    print(f"RAZEM {len(scenariusze)} scenariuszy, {bledy} roznic")
    return int(bool(bledy))


if __name__ == "__main__":
    if len(sys.argv) != 3:
        print("użycie: ilustracje.py ORYGINAL JARVO", file=sys.stderr)
        raise SystemExit(2)
    raise SystemExit(porownaj(sys.argv[1], sys.argv[2]))
