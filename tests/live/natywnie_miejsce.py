#!/usr/bin/env python3
"""Miejsce na dysku po instalacji natywnej i drugi przebieg bez sieci (docs/NATYWNIE.md).

    python -X utf8 -B tests/live/natywnie_miejsce.py sprawdz   [--korzen R] [--artefakty KATALOG] [--max-gb N]
    python -X utf8 -B tests/live/natywnie_miejsce.py bez-sieci [--korzen R] [--artefakty KATALOG] [-- ARGUMENTY]

sprawdz: cache uv i pixi puste, bez node_modules frontu w Hermesie, źródła skilli zostają (aktualizacja buduje z nich
  flotę), Tesseract zna polski i angielski, `jarvo doctor` podaje zajęte miejsce; z --max-gb górna granica całości.
bez-sieci: `jarvo instaluj` z HTTPS_PROXY na martwy port: kod 0, bez zmian, bez pobierania i sprzątania, a pliki
  <program> i <cache> te same (poza kodem bajtowym Pythona).

Punkty idą do <artefakty>/raport.json (wspólny z natywnie_e2e.py), wyjście instalatora do miejsce-bez-sieci.log.
Kod wyjścia: 0 = wszystkie punkty przeszły, 1 = któryś nie.
"""
from __future__ import annotations

import argparse
import contextlib
import json
import os
import re
import subprocess
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import natywnie_e2e as e2e  # noqa: E402
import natywnie_wspolne as nw  # noqa: E402

ZMIANY_BRAK = "Zmiany w tym przebiegu: brak"
SIEC = ("HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "NO_PROXY")


class Punkty:
    def __init__(self, a, tryb: str):
        env = {**os.environ, **({"JARVO_ROOT": a.korzen} if a.korzen else {})}
        self.u, self.art, self.tryb, self.ile = nw.uklad(env), e2e.katalog_artefaktow(a.artefakty), tryb, 0
        self.rap = e2e.Raport(self.art)
        if not nw.biezace(self.u):
            raise e2e.BladE2E(f"Jarvo nie jest zainstalowane w {self.u.root}")

    def punkt(self, nazwa: str, ok: bool | None, opis: str) -> None:
        self.ile += 1
        self.rap.punkt(f"miejsce-{self.tryb}-{self.ile}", f"miejsce {self.tryb}: {nazwa}", ok, e2e.bez_sekretow(opis))


def uruchom(argv: list, czas: float, env: dict | None = None) -> tuple[int, str, str]:
    try:
        r = subprocess.run([str(x) for x in argv], capture_output=True, text=True, encoding="utf-8", errors="replace",
                           timeout=czas, env=env, creationflags=nw.NO_WINDOW)
        return r.returncode, r.stdout, r.stderr
    except (OSError, subprocess.SubprocessError) as e:
        return -1, "", f"{type(e).__name__}: {e}"


def tryb_sprawdz(a) -> int:
    p = Punkty(a, "sprawdz")
    u = p.u
    for nazwa in ("uv", "pixi"):
        mb = nw.rozmiar(u.cache / nazwa) / nw.MB
        p.punkt(f"cache {nazwa} wyczyszczony", mb < 1, f"{mb:.1f} MB")
    hermes = Path(str(nw.biezace(u).get("hermes")))
    zostaly = [str(k) for k in (hermes / "node_modules", hermes / "web" / "node_modules") if k.exists()]
    p.punkt("node_modules frontu usunięte", hermes.is_dir() and not zostaly, ", ".join(zostaly) or str(hermes))
    if (u.dane / "profiles").is_dir():
        zrodla = list((u.cache / "build").glob("*@*"))
        p.punkt("źródła skilli zostały", bool(zrodla), f"{len(zrodla)} w {u.cache / 'build'}")
    tesseract = nw.narzedzia(u).get("tesseract") or {}
    if tesseract.get("program"):
        kod, out, err = uruchom([tesseract["program"], "--list-langs"], 60, nw.srodowisko(u))
        p.punkt("Tesseract zna polski i angielski", kod == 0 and {"pol", "eng"} <= set(out.split()),
                f"kod {kod}: {(out or err).strip()[:200]}")
    razem = sum(nw.rozmiar(k) for k in {u.root, u.logi, u.cache} if k == u.root or not nw.w_katalogu(str(k), u.root))
    if a.max_gb:
        p.punkt(f"Jarvo zajmuje najwyżej {a.max_gb:g} GB", razem <= a.max_gb * nw.GB, f"{razem / nw.GB:.1f} GB")
    kod, out, err = uruchom(nw.argv_jarva(u, "doctor", "--json"), 600)
    wyniki = (e2e.json_z_wyjscia(out) or {}).get("wyniki") or []
    opis = str(next((w.get("opis") for w in wyniki if w.get("nazwa") == "wolne miejsce"), err[-200:]))
    p.punkt("doctor pokazuje zajęte i wolne miejsce", "Jarvo zajmuje" in opis and "wolne" in opis,
            f"{opis} (na dysku {razem / nw.GB:.1f} GB)")
    return 1 if p.rap.bledy else 0


def migawka(u: nw.Uklad) -> dict[str, int]:
    """{ścieżka: rozmiar} plików <program> i <cache>, bez kodu bajtowego, który Python zapisuje sam przy imporcie."""
    wynik = {}
    for korzen in (u.program, u.cache):
        for katalog, podkatalogi, pliki in os.walk(korzen):
            podkatalogi[:] = [k for k in podkatalogi if k != "__pycache__"]
            for nazwa in pliki:
                if not nazwa.endswith(".pyc"):
                    with contextlib.suppress(OSError):
                        sciezka = os.path.join(katalog, nazwa)
                        wynik[sciezka] = os.lstat(sciezka).st_size
    return wynik


def tryb_bez_sieci(a) -> int:
    p = Punkty(a, "bez-sieci")
    przed = migawka(p.u)
    proxy, lokalne = "http://127.0.0.1:9", "127.0.0.1,localhost"          # port 9 (discard): nikt nie słucha
    env = {k: v for k, v in os.environ.items() if k.upper() not in SIEC}
    env.update({"HTTPS_PROXY": proxy, "https_proxy": proxy, "NO_PROXY": lokalne, "no_proxy": lokalne})
    t0 = time.monotonic()
    kod, out, err = uruchom(nw.argv_jarva(p.u, "instaluj", *a.argumenty), 3600, env)
    tekst = f"{out}\n{err}"
    (p.art / "miejsce-bez-sieci.log").write_text(e2e.bez_sekretow(tekst), encoding="utf-8")
    linie = [x.strip() for x in tekst.splitlines()]
    p.punkt("instalacja bez sieci kończy się kodem 0", kod == 0, f"kod {kod} po {time.monotonic() - t0:.0f} s")
    p.punkt("drugi przebieg niczego nie zmienia", ZMIANY_BRAK in tekst,
            next((x for x in reversed(linie) if "Zmiany w tym przebiegu" in x), "brak wiersza „Zmiany…”"))
    zle = [x for x in linie if re.search(r"\bpobieram\b|\bBŁĄD\b", x) or x.startswith("Sprzątanie:")]
    p.punkt("nic nie pobrane, bez błędów i sprzątania", not zle, "; ".join(zle[:4]) or "tak")
    zmiany = sorted({k for k, _ in set(przed.items()) ^ set(migawka(p.u).items())})
    p.punkt("<program> i <cache> bez zmian", not zmiany, ", ".join(zmiany[:6]) or f"{len(przed)} plików")
    return 1 if p.rap.bledy else 0


def main(argv: list[str] | None = None) -> int:
    for strumien in (sys.stdout, sys.stderr):
        with contextlib.suppress(AttributeError, ValueError):
            strumien.reconfigure(errors="replace")
    argv = list(sys.argv[1:] if argv is None else argv)
    i = argv.index("--") if "--" in argv else len(argv)
    ap = argparse.ArgumentParser(prog="natywnie_miejsce.py", description=__doc__.split("\n\n")[0])
    ap.add_argument("tryb", choices=("sprawdz", "bez-sieci"))
    ap.add_argument("--korzen", help="korzeń instalacji (jak JARVO_ROOT)")
    ap.add_argument("--artefakty", help="katalog raportu i logów (jak natywnie_e2e.py)")
    ap.add_argument("--max-gb", type=float, default=0.0, help="sprawdz: Jarvo zajmuje najwyżej tyle GB")
    a = ap.parse_args(argv[:i])
    a.argumenty = argv[i + 1:]
    try:
        kod = {"sprawdz": tryb_sprawdz, "bez-sieci": tryb_bez_sieci}[a.tryb](a)
    except e2e.BladE2E as e:
        print(f"BŁĄD: {e}", file=sys.stderr)
        kod = 1
    print(json.dumps({"tryb": a.tryb, "kod": kod}), flush=True)
    return kod


if __name__ == "__main__":
    sys.exit(main())
