"""Sprzątanie po kartach kanbana (Linux).

Hermes uruchamia pracownika karty w `systemd-run --user --scope` o nazwie
`hermes-worker-kanban-<karta>-run-<przebieg>.scope`. Scope kończy się dopiero z ostatnim procesem, więc serwer,
przeglądarka albo `node` puszczone przez agenta w tle przeżywały kartę (podgląd `http.server` działał 16 h po
końcu karty). Nadzorca co kilka minut woła `sprzataj()`: zatrzymuje scope przebiegu, który baza kanbana zna jako
zakończony (`task_runs.ended_at`) dawniej niż `ZAPAS` sekund. Trwającego przebiegu (bez `ended_at`) i karty, której
nie ma w żadnej bazie, nie dotyka; scope bez numeru przebiegu (`run-missing`) tylko po karcie done/archived.

Zadanie odwołane przez właściciela (`jarvo flota stop`, `odwolaj`): wpis w `<dane>/jarvo/state/odwolane-zadania.json`
i natychmiastowe zatrzymanie wszystkich scope'ów zadania (`zatrzymaj_karte`: SIGTERM, po chwili SIGKILL), także
trwającego przebiegu. 8.12 odwołany zakup dawał kolejne przebiegi, a „stop” zostawiał pracujące procesy.
"""

from __future__ import annotations

import contextlib
import json
import os
import re
import shutil
import sqlite3
import subprocess
import time
from pathlib import Path
from typing import Callable

WZOR_SCOPE = re.compile(r"hermes-worker-kanban-(t_[0-9a-f]+)-run-(\d+|missing)\.scope")
ZAPAS = 120.0                  # sekundy po końcu przebiegu: agent kończy zapisy, Hermes zamyka sesję
STANY_ZAMKNIETE = ("done", "archived")
KARTA = re.compile(r"t_[0-9a-f]{4,32}")
PLIK_ODWOLANYCH = Path("jarvo") / "state" / "odwolane-zadania.json"
CZAS_NA_KONIEC = 4.0           # sekundy na SIGTERM przy odwołaniu, potem SIGKILL całego scope


def bazy_kanbana(dane: Path) -> list[Path]:
    """kanban.db tablicy domyślnej (korzeń danych) i tablic w kanban/boards/<tablica>/."""
    bazy = [dane / "kanban.db", *sorted((dane / "kanban" / "boards").glob("*/kanban.db"))]
    return [b for b in bazy if b.is_file()]


def koniec_przebiegu(bazy: list[Path], karta: str, przebieg: str) -> float | None:
    """Czas końca przebiegu (epoch) albo None: przebieg trwa, karty nie ma albo bazy nie da się odczytać."""
    for baza in bazy:
        try:
            with contextlib.closing(sqlite3.connect(f"{baza.as_uri()}?mode=ro", uri=True, timeout=2)) as c:
                if przebieg == "missing":
                    w = c.execute("SELECT status, completed_at FROM tasks WHERE id = ?", (karta,)).fetchone()
                    if w is None:
                        continue
                    return float(w[1]) if w[0] in STANY_ZAMKNIETE and w[1] else None
                w = c.execute("SELECT ended_at FROM task_runs WHERE id = ? AND task_id = ?",
                              (int(przebieg), karta)).fetchone()
                if w is None:
                    continue
                return float(w[0]) if w[0] else None
        except (sqlite3.Error, ValueError):
            continue
    return None


def _systemctl() -> str | None:
    return shutil.which("systemctl", path="/usr/bin:/bin")


def scope_kart(uruchom: Callable = subprocess.run) -> list[str]:
    """Działające scope'y pracowników kart (nazwy jednostek)."""
    systemctl = _systemctl()
    if systemctl is None:
        return []
    try:
        r = uruchom([systemctl, "--user", "list-units", "--type=scope", "--state=active", "--plain", "--no-legend",
                     "--no-pager", "hermes-worker-kanban-*"], capture_output=True, text=True, timeout=10)
    except (OSError, subprocess.TimeoutExpired):
        return []
    if r.returncode:
        return []
    return [linia.split()[0] for linia in r.stdout.splitlines() if linia.strip()]


def odwolane(dane: Path) -> dict[str, dict]:
    """Zadania odwołane przez właściciela: {numer: {"t": epoch, "powod": str}}."""
    try:
        d = json.loads((Path(dane) / PLIK_ODWOLANYCH).read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return {}
    return {k: v for k, v in d.items() if isinstance(v, dict)} if isinstance(d, dict) else {}


def zapisz_odwolanie(dane: Path, karta: str, powod: str, *, teraz: float | None = None) -> None:
    plik = Path(dane) / PLIK_ODWOLANYCH
    wpisy = odwolane(dane)
    wpisy[karta] = {"t": round(time.time() if teraz is None else teraz, 3), "powod": " ".join(str(powod).split())[:300]}
    plik.parent.mkdir(parents=True, exist_ok=True)
    tymczasowy = plik.with_suffix(".tmp")
    tymczasowy.write_text(json.dumps(dict(list(wpisy.items())[-500:]), ensure_ascii=False, indent=1), encoding="utf-8")
    os.replace(tymczasowy, plik)


def scope_karty(karta: str, uruchom: Callable = subprocess.run) -> list[str]:
    """Działające scope'y pracowników jednego zadania."""
    return [n for n in scope_kart(uruchom) if (m := WZOR_SCOPE.fullmatch(n)) and m[1] == karta]


def zatrzymaj_karte(karta: str, *, czekaj: float = CZAS_NA_KONIEC, uruchom: Callable = subprocess.run,
                    spij: Callable = time.sleep, zegar: Callable = time.monotonic) -> tuple[list[str], list[str]]:
    """Zatrzymuje wszystkie scope'y zadania teraz: SIGTERM (`stop --no-block`), po `czekaj` s SIGKILL całego scope
    i jeszcze `czekaj` s na zniknięcie. Zwraca (zatrzymane, wciąż żywe); druga lista pusta = żaden proces zadania
    nie żyje."""
    systemctl = _systemctl()
    scope = scope_karty(karta, uruchom) if systemctl else []
    if not scope:
        return [], []

    def polecenie(*argumenty: str) -> None:
        with contextlib.suppress(OSError, subprocess.TimeoutExpired):
            uruchom([systemctl, "--user", *argumenty], capture_output=True, text=True, timeout=10)

    def zywe() -> list[str]:
        koniec = zegar() + czekaj
        while True:
            zostaly = [n for n in scope_karty(karta, uruchom) if n in scope]
            if not zostaly or zegar() >= koniec:
                return zostaly
            spij(0.5)

    for n in scope:
        polecenie("stop", "--no-block", n)
    zostaly = zywe()
    for n in zostaly:
        polecenie("kill", "--kill-whom=all", "--signal=SIGKILL", n)
    return scope, zywe() if zostaly else []


def sprzataj(dane: Path, *, teraz: float | None = None, zapas: float = ZAPAS,
             uruchom: Callable = subprocess.run) -> list[tuple[str, float]]:
    """Zatrzymuje (`systemctl --user stop --no-block`) scope'y zakończonych przebiegów kart.
    Zwraca [(nazwa scope, ile sekund po końcu przebiegu)] dla zatrzymanych."""
    bazy = bazy_kanbana(dane)
    systemctl = _systemctl()
    if not bazy or systemctl is None:
        return []
    teraz = time.time() if teraz is None else teraz
    zatrzymane = []
    stop = odwolane(dane)
    for nazwa in scope_kart(uruchom):
        m = WZOR_SCOPE.fullmatch(nazwa)
        if m is None:
            continue
        koniec = koniec_przebiegu(bazy, m[1], m[2])
        if m[1] in stop:                               # odwołane przez właściciela: żaden przebieg nie zostaje
            koniec = min(koniec or teraz, float(stop[m[1]].get("t") or teraz)) - zapas
        if koniec is None or teraz - koniec < zapas:
            continue
        try:
            r = uruchom([systemctl, "--user", "stop", "--no-block", nazwa], capture_output=True, text=True, timeout=10)
        except (OSError, subprocess.TimeoutExpired):
            continue
        if r.returncode == 0:
            zatrzymane.append((nazwa, teraz - koniec))
    return zatrzymane
