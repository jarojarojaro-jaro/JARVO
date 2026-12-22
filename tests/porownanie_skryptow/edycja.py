"""Przypadki porównania skryptów edycji: wolania.py i komputer_natywny_test.py.

Każdy przypadek to `(etykieta, argv bez nazwy programu, pliki w bieżącym katalogu, stdin)`.
Bez sieci, bez prawdziwego ekranu i bez żywej instalacji Jarva:

* `wolania` czyta kod repo wyroczni (JARVO_REPO); syntetyczny plik i lista znanych metod są zakładane
  na czas prób i sprzątane po nich,
* `komputer_natywny_test` bez gniazda usługi kończy się błędem kanału; drugi przypadek kładzie w miejscu
  gniazda zwykły plik, więc próba połączenia daje ten sam błąd systemowy bez uruchamiania usługi.
"""

from __future__ import annotations

import sys
from pathlib import Path


def _wyrocznia(kat: Path) -> Path:
    kandydaci = []
    if len(sys.argv) > 1:
        kandydaci.append(Path(sys.argv[1]))
    kandydaci.extend([Path.cwd() / "oryginal", kat.parent.parent / "oryginal"])
    for p in kandydaci:
        try:
            r = p.resolve()
        except OSError:
            continue
        if (r / "fleet.yaml").is_file() and (r / "scripts" / "wolania.py").is_file():
            return r
    raise RuntimeError("brak katalogu wyroczni (fleet.yaml i scripts/wolania.py)")


def _komputer_cases():
    yield ("komputer_natywny_test: brak uslugi", [], {}, b"")
    yield (
        "komputer_natywny_test: gniazdo to zwykly plik",
        [],
        {"root/stan/komputer/ster.sock": b"nie gniazdo\n"},
        b"",
    )


def _wolania_cases(kat: Path):
    wyrocznia = _wyrocznia(kat)
    skrypty = wyrocznia / "scripts"
    znane = skrypty / "wolania-znane.txt"
    synt = skrypty / "__proba_edycja_wolania.py"
    mial_znane = znane.exists()
    stare_znane = znane.read_bytes() if mial_znane else None
    try:
        if znane.exists():
            znane.unlink()
        yield ("wolania: brak listy znanych", [], {}, b"")

        znane.write_text("# test\nloads\nznana_proba\n", encoding="utf-8", newline="\n")
        synt.write_text(
            "from . import wolania\n"
            "import json\n"
            "\n"
            "class Przyklad:\n"
            "    def metoda(self, x):\n"
            "        return x.nieznana_proba()\n"
            "\n"
            "def funkcja():\n"
            "    x = Przyklad()\n"
            "    x.metoda()\n"
            "    x.znana_proba()\n"
            "    setattr(x, \"dynamiczna\", 1)\n"
            "    x.dynamiczna()\n"
            "    return wolania.nie_ma_proba(), json.loads(\"{}\")\n",
            encoding="utf-8",
            newline="\n",
        )
        yield ("wolania: syntetyczne wywolania", [], {}, b"")

        znane.write_text(
            "# naglowek\n# drugi\n  stare_1  # komentarz\nstare_2\n",
            encoding="utf-8",
            newline="\n",
        )
        yield (
            "wolania: dopisz",
            ["--dopisz", "nowa_metoda", "zła_metoda", "1zle", "nowa_metoda"],
            {},
            b"",
        )

        znane.write_text("# x\n", encoding="utf-8", newline="\n")
        yield ("wolania: dopisz nic", ["--dopisz", "1zle", "zła-nazwa", ""], {}, b"")
    finally:
        try:
            if synt.exists():
                synt.unlink()
        except OSError:
            pass
        try:
            if mial_znane and stare_znane is not None:
                znane.write_bytes(stare_znane)
            elif znane.exists():
                znane.unlink()
        except OSError:
            pass


def przypadki(kat: Path):
    yield from _komputer_cases()
    yield from _wolania_cases(kat)
