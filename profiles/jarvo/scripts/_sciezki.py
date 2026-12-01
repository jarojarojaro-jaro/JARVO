"""Katalogi Jarva dla rutyn i raportów (docs/NATYWNIE.md H06, F01): ścieżki z HERMES_HOME, a nie /opt na sztywno.

Cron Hermesa uruchamia skrypt rutyny z HERMES_HOME profilu (`<dane>/profiles/jarvo`), więc `<dane>` leży dwa katalogi
wyżej; JARVO_DATA_DIR to `<dane>/jarvo` (jarvo/srodowisko.py, HQ). Zmienne JARVO_*_DIR wygrywają (instalacja natywna
i kontener je ustawiają). Bez HERMES_HOME i bez zmiennych: układ kontenera (/opt/data, /opt/jarvo/build).

Moduł pomocniczy (nazwa z „_”): build.py nie liczy go jako skryptu agenta. Skrypty importują go po dopisaniu swojego
katalogu do sys.path (cron i tak zaczyna od katalogu skryptu, testy ładują skrypt po ścieżce).

`sesje_zwyklej_rozmowy`: sesje Hermesa zwykłych rozmów panelu (docs/HQ.md „Zwykła rozmowa”), których brief i przegląd
tygodnia nie czytają jako źródła.
"""
from __future__ import annotations

import os
import shutil
import sqlite3
from pathlib import Path

KONTENER = Path("/opt/data")


def sesje_zwyklej_rozmowy(dane_: Path, conn: sqlite3.Connection | None = None) -> set[str]:
    """Sesje z wątków `czat` panelu: rodowód `sesje` i sesje przebiegów w `<stan>/rozmowy.db` (tylko odczyt), a z `conn`
    (state.db profilu) także ich dzieci kompresji (`sessions.parent_session_id`). Bez bazy albo w bazie sprzed zwykłej
    rozmowy (bez kolumny `czat`) pusty zbiór."""
    baza = Path(os.environ.get("JARVO_STATE_DIR") or Path(dane_) / "jarvo" / "state") / "rozmowy.db"
    if not baza.is_file():
        return set()
    try:
        r = sqlite3.connect(baza.absolute().as_uri() + "?mode=ro", uri=True, timeout=5)
        try:
            sesje = {x for (x,) in r.execute(
                "SELECT s.sesja_id FROM sesje s JOIN watki w ON w.id = s.watek_id WHERE w.czat = 1 "
                "UNION SELECT p.sesja_id FROM przebiegi p JOIN watki w ON w.id = p.watek_id "
                "WHERE w.czat = 1 AND p.sesja_id IS NOT NULL")}
        finally:
            r.close()
    except sqlite3.Error:
        return set()
    if conn is not None and sesje:
        try:
            nowe = set(sesje)
            while nowe:                                 # dzieci kompresji, wnuki…
                znak = ",".join("?" * len(nowe))
                nowe = {x for (x,) in conn.execute(f"SELECT id FROM sessions WHERE parent_session_id IN ({znak})",
                                                   tuple(nowe))} - sesje
                sesje |= nowe
        except sqlite3.Error:
            pass
    return sesje


def dane() -> Path:
    """`<dane>` = HERMES_HOME Jarva (kanban.db, state.db, profiles/), także z HERMES_HOME profilu."""
    h = os.environ.get("HERMES_HOME")
    if h:
        p = Path(h)
        return p.parent.parent if p.parent.name == "profiles" else p
    j = os.environ.get("JARVO_DATA_DIR")
    return Path(j).parent if j else KONTENER


def jarvo() -> Path:
    """`<dane>/jarvo`: skarbiec, misje, stan, katalogi robocze, evals."""
    return Path(os.environ.get("JARVO_DATA_DIR") or dane() / "jarvo")


def misje() -> Path:
    return Path(os.environ.get("JARVO_MISSIONS_DIR") or jarvo() / "missions")


def stan() -> Path:
    return Path(os.environ.get("JARVO_STATE_DIR") or jarvo() / "state")


def skarbiec() -> Path:
    return Path(os.environ.get("JARVO_KNOWLEDGE_DIR") or jarvo() / "knowledge")


def build() -> Path:
    """Build floty: JARVO_BUILD_DIR, natywnie `<root>/build` obok `<root>/dane` (docs/NATYWNIE.md c1), w kontenerze
    /opt/jarvo/build."""
    if os.environ.get("JARVO_BUILD_DIR"):
        return Path(os.environ["JARVO_BUILD_DIR"])
    d = dane()
    obok = d.parent / "build"
    return obok if d != KONTENER and d.name == "dane" and obok.is_dir() else Path("/opt/jarvo/build")


def hermes() -> str:
    """Polecenie hermes pełną ścieżką: JARVO_HERMES_BIN (natywnie `<checkout>/.venv/Scripts/hermes.exe`) albo z PATH;
    na Windows nakładka bywa plikiem .cmd, którego CreateProcess nie znajdzie po samej nazwie."""
    prog = os.environ.get("JARVO_HERMES_BIN") or "hermes"
    return shutil.which(prog) or prog
