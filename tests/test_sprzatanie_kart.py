"""Sprzątanie scope'ów pracowników kart: zatrzymujemy tylko przebiegi zakończone dawniej niż zapas."""

from __future__ import annotations

import sqlite3
import subprocess
import sys
from pathlib import Path

from conftest import REPO

sys.path.insert(0, str(REPO))

TERAZ = 1_800_000_000.0


def _baza(sciezka: Path, karty: list[tuple], przebiegi: list[tuple]) -> None:
    sciezka.parent.mkdir(parents=True, exist_ok=True)
    with sqlite3.connect(sciezka) as c:
        c.execute("CREATE TABLE tasks (id TEXT PRIMARY KEY, status TEXT, completed_at INTEGER)")
        c.execute("CREATE TABLE task_runs (id INTEGER PRIMARY KEY, task_id TEXT, ended_at INTEGER)")
        c.executemany("INSERT INTO tasks VALUES (?, ?, ?)", karty)
        c.executemany("INSERT INTO task_runs VALUES (?, ?, ?)", przebiegi)


class _Systemd:
    """Atrapa `systemctl --user`: list-units zwraca podane scope'y, stop zapisuje nazwę."""

    def __init__(self, scope: list[str]):
        self.scope, self.zatrzymane = scope, []

    def __call__(self, argv, **kw):
        if "list-units" in argv:
            wyjscie = "".join(f"{s} loaded active running [systemd-run] hermes\n" for s in self.scope)
            return subprocess.CompletedProcess(argv, 0, wyjscie, "")
        if "stop" in argv:
            assert "--no-block" in argv            # pętla nadzorcy nie może czekać na SIGKILL po 90 s
            self.zatrzymane.append(argv[-1])
            return subprocess.CompletedProcess(argv, 0, "", "")
        raise AssertionError(argv)


class _SystemdZywy:
    """Atrapa systemd z procesami: `stop` kończy tylko posłuszne scope'y, `kill` z SIGKILL każdy."""

    def __init__(self, scope: list[str], uparte: tuple[str, ...] = ()):
        self.zywe, self.uparte, self.wywolania = list(scope), set(uparte), []

    def __call__(self, argv, **kw):
        self.wywolania.append(argv[2:])
        if "list-units" in argv:
            return subprocess.CompletedProcess(argv, 0, "".join(f"{s} loaded active running x\n" for s in self.zywe), "")
        if "stop" in argv and argv[-1] not in self.uparte:
            self.zywe = [s for s in self.zywe if s != argv[-1]]
        if "kill" in argv:
            assert "--signal=SIGKILL" in argv and "--kill-whom=all" in argv
            self.zywe = [s for s in self.zywe if s != argv[-1]]
        return subprocess.CompletedProcess(argv, 0, "", "")


def test_automat_hermesa_nie_przepisuje_ani_nie_wznawia_zadan():
    """8.12 16:27 auto-decomposer Hermesa przepisał treść odwołanego zadania i puścił je od nowa („specified”,
    „promoted”). Konfiguracja hosta wyłącza go: zadanie „do rozpisania” czeka na Jarva albo właściciela."""
    import yaml
    kanban = yaml.safe_load((REPO / "profiles" / "_host" / "config.yaml").read_text(encoding="utf-8"))["kanban"]
    assert kanban["auto_decompose"] is False
