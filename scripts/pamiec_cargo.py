#!/usr/bin/env python3
"""Pamięć podręczna cargo między przebiegami GitHub Actions (rdzen.yml): kompiluje się tylko to, co się zmieniło.

    python scripts/pamiec_cargo.py odtworz    po odtworzeniu rust/target: pliki bez zmian dostają dawny czas
    python scripts/pamiec_cargo.py zapisz     przed zapisaniem rust/target: spis treści plików, z których powstał

Cargo poznaje zmianę po czasie pliku, a checkout daje każdemu plikowi bieżący, więc bez tego nasze skrzynie kompilowały
się za każdym razem od nowa. Spis (skrót git każdego śledzonego pliku) mówi, które pliki mają tę samą treść co przy
zapisie: tylko one dostają dawny czas, reszta (zmienione i nowe) zostaje z bieżącym i cargo ją przebuduje.
"""
from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
TARGET = REPO / "rust" / "target"
SPIS = TARGET / "pliki-repo.json"
DAWNO = 1_000_000_000        # 2001 r.: starsze niż każdy wynik kompilacji
LIMIT_B = 6 << 30            # po tylu bajtach zaczynamy od zera: wyniki dawnych wersji bibliotek same nie znikają


def skroty() -> dict[str, str]:
    """Ścieżka → skrót git treści w HEAD (checkout w CI nie ma zmian poza nim)."""
    r = subprocess.run(["git", "-C", str(REPO), "ls-tree", "-r", "-z", "HEAD"], capture_output=True, check=True)
    return {sciezka: opis.split()[2] for opis, sciezka in
            (w.split("\t", 1) for w in r.stdout.decode("utf-8").split("\0") if w)}


def odtworz() -> None:
    if not SPIS.is_file():
        print("bez spisu: wszystkie skrzynie kompilują się od nowa")
        return
    rozmiar = sum(e.stat().st_size for k, _, pliki in os.walk(TARGET) for p in pliki
                  if not (e := Path(k, p)).is_symlink())
    if rozmiar > LIMIT_B:
        print(f"rust/target ma {rozmiar >> 20} MB: zaczynam od zera")
        shutil.rmtree(TARGET)
        return
    dawne, teraz = json.loads(SPIS.read_text(encoding="utf-8")), skroty()
    bez_zmian = [p for p, s in teraz.items() if dawne.get(p) == s and (REPO / p).is_file()]
    for p in bez_zmian:
        os.utime(REPO / p, (DAWNO, DAWNO))
    print(f"rust/target {rozmiar >> 20} MB; bez zmian {len(bez_zmian)} z {len(teraz)} plików, w rust/ zmienione: "
          + (", ".join(p for p, s in teraz.items() if p.startswith("rust/") and dawne.get(p) != s)[:1500] or "nic"))


def zapisz() -> None:
    SPIS.write_text(json.dumps(skroty()), encoding="utf-8")


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8")
    {"odtworz": odtworz, "zapisz": zapisz}[sys.argv[1]]()
