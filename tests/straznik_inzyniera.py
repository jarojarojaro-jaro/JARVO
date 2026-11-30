"""Strażnik inżyniera floty: publiczny build nie mówi agentom o Operatorze, Claude Code ani pliku zleceń DLA-CLAUDE.md.

Inżynier floty (osoba albo sesja, która zmienia kod floty) to dodatek instalacji: opisuje go prywatna nakładka
w `profiles/<orkiestrator>/MAPA.md`, a jej bloki RDZEN build wstawia do promptu orkiestratora. Bez nakładki agent nie
ma komu zlecać, więc nie może znać tych słów. Używają go tests/test_build.py (flota publiczna) i testy nakładki
prywatnej (reguła o Operatorze stoi w prompcie orkiestratora).
- `teksty`: wystąpienia w SOUL, ZASADY, KRYTYCZNE, MAPA, AGENTS i SKILL.md zbudowanych profili, w tożsamości skarbca,
  we wspólnych skillach i w promptach rutyn, poza plikami z DOZWOLONE;
- `regula_nakladki`: linie promptu orkiestratora, które wymieniają Operatora i plik zleceń.
"""
from __future__ import annotations

import re
from pathlib import Path

import fleetlib as fl
import straznik_kanalu

TEKSTY = ("SOUL.md", "ZASADY.md", "KRYTYCZNE.md", "MAPA.md", "AGENTS.md", "SKILL.md")
PLIK_ZLECEN = "DLA-CLAUDE.md"
# rola „Operator” w liczbie pojedynczej (Operator, Operatora, Operatorowi, Operatorem, Operatorze), także małą literą;
# liczba mnoga („operatorów wyszukiwania” u Sherlocka) to nie rola
OPERATOR = re.compile(r"(?<!\w)operator(?:a|owi|em|ze)?(?!\w)", re.I)
SLOWA = (("Operator", OPERATOR), ("Claude Code", re.compile(r"Claude\s+Code", re.I)),
         ("DLA-CLAUDE", re.compile(r"DLA-CLAUDE", re.I)))
# plik (ścieżka względem builda albo repo) → słowa, które wolno mu mieć, bo nazywają program, nie inżyniera floty
DOZWOLONE: dict[str, frozenset[str]] = {
    # obca instrukcja skilla lemo-wake zakłada program Claude Code na laptopie; skill mówi, co jest inaczej u nas
    "profiles/jarvo-studio/skills/studio/zywy-obraz/SKILL.md": frozenset({"Claude Code"}),
}


def _pliki(zbudowany: Path) -> list[tuple[Path, str]]:
    pliki = [(p, p.relative_to(zbudowany).as_posix()) for k in ("profiles", "host", "wiedza/tozsamosc")
             for p in sorted((zbudowany / k).rglob("*")) if p.name in TEKSTY and p.is_file()]
    wspolne = fl.REPO_ROOT / "shared" / "skills"
    return pliki + [(p, p.relative_to(fl.REPO_ROOT).as_posix()) for p in sorted(wspolne.rglob("SKILL.md"))]


def teksty(zbudowany: Path, fleet: fl.Fleet) -> list[str]:
    """Wystąpienia Operatora, Claude Code i DLA-CLAUDE w tekstach dla agentów: „<plik>:<linia>: <słowo>: <treść>”."""
    zle = [f"{rel}:{nr}: {nazwa}: {linia.strip()[:120]}" for p, rel in _pliki(zbudowany)
           for nr, linia in enumerate(p.read_text(encoding="utf-8").splitlines(), 1)
           for nazwa, wzor in SLOWA if nazwa not in DOZWOLONE.get(rel, ()) and wzor.search(linia)]
    zle += [f"{agent}: rutyna {j.get('id')}: {pole}: {nazwa}" for agent, j in straznik_kanalu.rutyny(fleet)
            for pole in ("name", "prompt", "paused_reason") for nazwa, wzor in SLOWA
            if wzor.search(str(j.get(pole) or ""))]
    return zle


def regula_nakladki(zbudowany: Path, fleet: fl.Fleet) -> list[str]:
    """Linie promptu orkiestratora (zbudowany SOUL.md: postać, zasady i rdzeń mapy), które każą zlecać Operatorowi
    w pliku zleceń; pusta lista = instalacja bez inżyniera floty."""
    prompt = (zbudowany / "profiles" / fleet.orchestrator / "SOUL.md").read_text(encoding="utf-8")
    return [linia.strip() for linia in prompt.splitlines() if OPERATOR.search(linia) and PLIK_ZLECEN in linia]
