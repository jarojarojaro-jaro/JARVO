"""Strażnik kanału floty: build bez JARVO_TELEGRAM nie zostawia agentom Telegrama (kanałem jest panel).

Używają go tests/test_build.py (flota publiczna) i testy nakładki prywatnej (ta sama kontrola z jej agentami).
- `teksty`: w SOUL, MAPA, AGENTS i SKILL.md zbudowanych profili, w tożsamości skarbca, we wspólnych skillach
  i w promptach rutyn nie ma słowa „Telegram” poza plikami z DOZWOLONE (opis opcji);
- `trasy`: brama ma `platforms.telegram.enabled: false` i zero tras, a każda rutyna cel `local`.
"""
from __future__ import annotations

import os
import re
from pathlib import Path

import pytest

import build
import fleetlib as fl

TEKSTY = ("SOUL.md", "MAPA.md", "AGENTS.md", "SKILL.md")
# pliki (ścieżka względem builda albo repo), które opisują agentowi opcję Telegrama; dziś żaden
DOZWOLONE: frozenset[str] = frozenset()
SLOWO = re.compile("telegram", re.I)


def zbuduj(out: Path) -> Path:
    """build.main całej floty bez sieci, Hermesa i zmiennych JARVO_*/TELEGRAM_* (nakładka z JARVO_NAKLADKA zostaje)."""
    nakladka = os.environ.get(fl.NAKLADKA_ENV)
    with pytest.MonkeyPatch.context() as mp:
        mp.setattr(build, "vendor_skills", lambda *a, **k: None)
        mp.setattr(build, "build_cron", lambda *a, **k: 0)
        for key in list(os.environ):
            if key.startswith(("JARVO_", "TELEGRAM_")):
                mp.delenv(key)
        if nakladka:
            mp.setenv(fl.NAKLADKA_ENV, nakladka)
        assert build.main(["--out", str(out)]) == 0
    return out


def rutyny(fleet: fl.Fleet) -> list[tuple[str, dict]]:
    """(agent, rutyna) z cron/jobs.yaml każdego aktywnego agenta, z tokenami buildu bez Telegrama."""
    env = build.bez_telegrama({"TELEGRAM_OWNER_ID": "111", "TELEGRAM_HQ_CHAT_ID": "-100", "TELEGRAM_TOPIC_UPDATES": "9"})
    out = []
    for a in fleet.active():
        plik = a.dir / "cron" / "jobs.yaml"
        if plik.is_file():
            spec = fl.loads_yaml(build.render_tokens(plik.read_text(encoding="utf-8"),
                                                     build.base_tokens(fleet, a, "/b", env))) or {}
            out += [(a.name, j) for j in spec.get("jobs") or []]
    return out


def teksty(zbudowany: Path, fleet: fl.Fleet) -> list[str]:
    """Wystąpienia słowa „Telegram” w tekstach dla agentów: „<plik>:<linia>: <treść>”."""
    pliki = [(p, p.relative_to(zbudowany).as_posix()) for k in ("profiles", "host", "wiedza/tozsamosc")
             for p in sorted((zbudowany / k).rglob("*")) if p.name in TEKSTY and p.is_file()]
    wspolne = fl.REPO_ROOT / "shared" / "skills"
    pliki += [(p, p.relative_to(fl.REPO_ROOT).as_posix()) for p in sorted(wspolne.rglob("SKILL.md"))]
    zle = [f"{rel}:{nr}: {linia.strip()[:120]}" for p, rel in pliki if rel not in DOZWOLONE
           for nr, linia in enumerate(p.read_text(encoding="utf-8").splitlines(), 1) if SLOWO.search(linia)]
    zle += [f"{agent}: rutyna {j.get('id')}: {pole}" for agent, j in rutyny(fleet)
            for pole in ("name", "prompt", "paused_reason") if SLOWO.search(str(j.get(pole) or ""))]
    return zle


def trasy(zbudowany: Path, fleet: fl.Fleet) -> list[str]:
    """Ślady tras Telegrama w buildzie: brama włączona albo z trasami, rutyna z celem innym niż `local`."""
    cfg = fl.load_yaml(zbudowany / "host" / "config.yaml")
    zle = []
    if cfg["platforms"]["telegram"]["enabled"] is not False:
        zle.append("host/config.yaml: platforms.telegram.enabled nie jest false")
    zle += [f"host/config.yaml: trasa {t.get('name')}" for t in cfg["gateway"]["profile_routes"]]
    zle += [f"{agent}: rutyna {j.get('id')}: deliver {j.get('deliver')!r}" for agent, j in rutyny(fleet)
            if j.get("deliver") != "local"]
    return zle
