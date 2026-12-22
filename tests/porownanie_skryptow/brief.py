"""Przypadki zachowania skryptów briefu: briefy, brief_daily, review_weekly i kopalnia.

Każdy przypadek to `(nazwa, argv, pliki, stdin)`: `argv` bez nazwy skryptu, `pliki` to mapa ścieżek względnych
w bieżącym katalogu na bajty. Pliki są kładzione także pod `dane/`, żeby przypadki działały w układzie
`HERMES_HOME=<cwd>` i `HERMES_HOME=<cwd>/dane/profiles/jarvo` (oba dają `<dane>` równe odpowiednio `cwd` i `cwd/dane`).
Bez zewnętrznych usług i bez prawdziwych danych.
"""

from __future__ import annotations

import datetime as dt
import json
import sqlite3
import tempfile
import time
from pathlib import Path

NOW = 1_800_000_000.0
H = 3600

BRIEF = """☀️ Brief {numer} · Dzień dobry. Stan floty:

**Gotowe od wczoraj:**
- Spacery: research gotowy.

**Czeka na Ciebie (3 decyzji):**
1. Spacery: pilot na 1 mieszkaniu? Rekomenduję tak.
2. Spacery: kupić telefon za 1064,99 zł? Rekomenduję wstrzymać
   do wyniku pilota.
3. Strona: cennik 649 | 849 zł? Rekomenduję tak.

Odpowiedz np. „1 ok, 2 nie”."""


def _bajty(tekst: str) -> bytes:
    return tekst.encode("utf-8")


def _podwoj(sciezka: str, dane: bytes) -> dict[str, bytes]:
    return {sciezka: dane, f"dane/{sciezka}": dane}


def _wyjscie(zadanie: str, czas: str, tresc: str) -> bytes:
    return _bajty(
        f"# Cron Job: x\n\n## Prompt\n\n## Czeka na Ciebie (9 decyzji)\n1. z promptu\n\n"
        f"## Response\n\n{tresc}\n"
    )


def _dane_fleet_report() -> dict:
    tasks = [
        {"id": "t_1", "title": "Audyt", "status": "done", "assignee": "jarvo-web", "completed_at": NOW - 2 * H},
        {"id": "t_2", "title": "Research", "status": "done", "assignee": "jarvo-sherlock", "completed_at": NOW - 5 * H},
        {"id": "t_3", "title": "Stare", "status": "done", "assignee": "jarvo-web", "completed_at": NOW - 50 * H},
        {"id": "t_4", "title": "Czeka", "status": "blocked", "assignee": "jarvo-studio"},
        {"id": "t_5", "title": "W toku", "status": "running", "assignee": "jarvo-web"},
        {"id": "t_6", "title": "Archiwum", "status": "archived", "assignee": "jarvo-web"},
    ]
    shows = {
        "t_1": {"events": [{"kind": "review_requested", "payload": {"implementer": "jarvo-web"}}]},
        "t_2": {
            "events": [
                {"kind": "review_requested", "payload": {"implementer": "jarvo-sherlock"}},
                {"kind": "changes_requested", "payload": {}},
                {"kind": "review_requested", "payload": {"implementer": "jarvo-sherlock"}},
            ]
        },
        "t_4": {"events": [{"kind": "blocked", "payload": {"kind": "needs_input", "reason": "Jaki budżet?"}}]},
    }
    return {
        "tasks": tasks,
        "shows": shows,
        "index": "## Aktywne\n| M-260926-nova | Nova | w toku | t_1 |\n| Z-1 | x | w toku | t_5 |\n",
    }


def _baza_wiadomosci(wiadomosci: list[tuple[str, str, str, float]]) -> bytes:
    with tempfile.TemporaryDirectory() as katalog:
        plik = Path(katalog) / "syntetyczne.sqlite"
        conn = sqlite3.connect(plik)
        conn.execute("CREATE TABLE sessions (id TEXT, source TEXT)")
        conn.execute("CREATE TABLE messages (session_id TEXT, role TEXT, content TEXT, timestamp REAL, tool_calls TEXT)")
        for i, (zrodlo, rola, tresc, ts) in enumerate(wiadomosci):
            conn.execute("INSERT INTO sessions VALUES (?, ?)", (f"s{i}", zrodlo))
            conn.execute("INSERT INTO messages VALUES (?, ?, ?, ?, NULL)", (f"s{i}", rola, tresc, ts))
        conn.commit()
        conn.close()
        return plik.read_bytes()


def przypadki():
    # --- briefy.py: synchronizuj, otwarte, odpowiedz/zrobione, brak notatki, pomoc ---
    brief_12 = BRIEF.format(numer="B-2026-11-12")
    pliki_briefy = {}
    for sciezka, dane in {
        "jarvo/knowledge/LOG.md": _bajty("# Log\n"),
        "profiles/jarvo/cron/output/jarvo-daily-brief/2026-11-12_07-51-33.md": _wyjscie(
            "jarvo-daily-brief", "2026-11-12_07-51-33", brief_12
        ),
        "profiles/jarvo/cron/output/jarvo-daily-brief/2026-11-11_07-50-37.md": _wyjscie(
            "jarvo-daily-brief", "2026-11-11_07-50-37", ""
        ),
        "profiles/jarvo/cron/output/jarvo-weekly-review/2026-11-15_18-50-02.md": _wyjscie(
            "jarvo-weekly-review", "2026-11-15_18-50-02", "[SILENT]"
        ),
    }.items():
        pliki_briefy.update(_podwoj(sciezka, dane))
    yield ("briefy", ["synchronizuj"], pliki_briefy, b"")

    dzis = dt.date.today()
    ostatni = (dzis - dt.timedelta(days=2)).isoformat()
    notatka_otwarta = (
        "---\ntyp: brief\nnumer: B-{d}\n---\n# Poranny brief B-{d}\n\n"
        "| Numer | Decyzja | Odpowiedź właściciela | Kiedy | Co zrobione |\n|---|---|---|---|---|\n"
        "| B-{d}/1 | Sprawa otwarta? Rekomenduję tak. |  |  |  |\n"
        "| B-{d}/2 | Sprawa z odpowiedzią? | ok | {d} | karta t_1 |\n"
    ).format(d=ostatni)
    pliki_otwarte = {}
    for sciezka, dane in {
        f"jarvo/knowledge/briefy/B-{ostatni}.md": _bajty(notatka_otwarta),
    }.items():
        pliki_otwarte.update(_podwoj(sciezka, dane))
    yield ("briefy", ["otwarte"], pliki_otwarte, b"")

    notatka_20 = (
        "---\ntyp: brief\nnumer: B-2026-11-20\n---\n# Poranny brief B-2026-11-20\n\n"
        "| Numer | Decyzja | Odpowiedź właściciela | Kiedy | Co zrobione |\n|---|---|---|---|---|\n"
        "| B-2026-11-20/1 | Monid: konta? |  |  |  |\n"
    )
    pliki_20 = {}
    pliki_20.update(_podwoj("jarvo/knowledge/briefy/B-2026-11-20.md", _bajty(notatka_20)))
    yield ("briefy", ["odpowiedz", "B-2026-11-20/1", "tak, robimy"], pliki_20, b"")
    yield ("briefy", ["zrobione", "B-2026-11-20/1", "karta t_1"], pliki_20, b"")
    yield ("briefy", ["odpowiedz", "B-2026-11-20/9", "tak"], pliki_20, b"")
    yield ("briefy", ["odpowiedz", "B-2026-11-20/1", "tak"], {}, b"")
    yield ("briefy", ["nieznane"], {}, b"")

    # --- brief_daily.py: pomoc, złe argumenty i tryb --fixture (bez usług) ---
    pusty = json.dumps({"tasks": [], "shows": {}, "index": ""}, ensure_ascii=False).encode("utf-8")
    pelny = json.dumps(_dane_fleet_report(), ensure_ascii=False).encode("utf-8")
    yield ("brief_daily", ["--help"], {}, b"")
    yield ("brief_daily", ["--zly"], {}, b"")
    yield (
        "brief_daily",
        ["--fixture", "pusty.json", "--now", str(NOW)],
        {"pusty.json": pusty},
        b"",
    )
    yield (
        "brief_daily",
        ["--fixture", "dane.json", "--now", str(NOW)],
        {"dane.json": pelny},
        b"",
    )
    yield (
        "brief_daily",
        ["--mode", "weekly", "--fixture", "pusty.json", "--now", str(NOW)],
        {"pusty.json": pusty},
        b"",
    )

    # --- review_weekly.py: pomoc, złe argumenty i tryb --fixture ---
    yield ("review_weekly", ["--help"], {}, b"")
    yield ("review_weekly", ["--zly"], {}, b"")
    yield (
        "review_weekly",
        ["--fixture", "pusty.json", "--now", str(NOW)],
        {"pusty.json": pusty},
        b"",
    )
    yield (
        "review_weekly",
        ["--fixture", "dane.json", "--now", str(NOW)],
        {"dane.json": pelny},
        b"",
    )
    yield (
        "review_weekly",
        ["--mode", "daily", "--fixture", "pusty.json", "--now", str(NOW)],
        {"pusty.json": pusty},
        b"",
    )

    # --- kopalnia.py: wiadomości z state.db, notatki, skille i wcześniejsze pomysły ---
    teraz_h = int(time.time() // 86400) * 86400 + 12 * H
    klucz = "sk_live_" + "a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6"
    baza = _baza_wiadomosci(
        [
            ("telegram", "user", f"klucz to {klucz} a hasło: Tajne123!", teraz_h - 5 * H),
            (
                "telegram",
                "user",
                "agent od kerneli ma wiedzieć sam https://x.com/a/status/2121352628915593422",
                teraz_h - 3 * H,
            ),
            ("telegram", "assistant", "odpowiedź Jarva", teraz_h - 3 * H),
            ("kanban", "user", "KONTEKST karty dla pracownika", teraz_h - 2 * H),
            ("telegram", "user", "stara wiadomość sprzed okna", teraz_h - 60 * H),
        ]
    )
    pomysl_dzien = (dzis - dt.timedelta(days=3)).isoformat()
    pomysl_stary = (dzis - dt.timedelta(days=40)).isoformat()
    pliki_kopalnia = {}
    for sciezka, dane in {
        "profiles/jarvo/state.db": baza,
        "profiles/jarvo-wideo/skills/wideo/film/SKILL.md": _bajty(
            "---\nname: film\ndescription: \"Film od zera.\"\nmetadata:\n  jarvo:\n    agent: jarvo-wideo\n---\n# x\n"
        ),
        "profiles/jarvo-wideo/skills/creative/manim-video/SKILL.md": _bajty(
            "---\nname: manim-video\ndescription: \"Hermes.\"\nmetadata:\n  hermes:\n    tags: []\n---\n# x\n"
        ),
        "jarvo/knowledge/flota/instabox.md": _bajty("# InstaBox\n"),
        "jarvo/knowledge/LOG.md": _bajty("# Log\n"),
        "jarvo/knowledge/briefy/B-2026-11-18.md": _bajty("# Brief\n"),
        "jarvo/knowledge/zrodla/jarvo-repo/SOUL.md": _bajty("# SOUL\n"),
        "jarvo/knowledge/fleet/skille/film.md": _bajty("# Film\n"),
        "jarvo/knowledge/flota/_hub-flota.md": _bajty("# Hub\n"),
        f"jarvo/knowledge/briefy/B-{pomysl_dzien}.md": _bajty(
            "| Numer | Decyzja | Odpowiedź właściciela | Kiedy | Co zrobione |\n|---|---|---|---|---|\n"
            "| B-{d}/1 | Publikacja posta? Rekomenduję tak. | ok | {d} | karta t_1 |\n"
            "| B-{d}/2 | 🛠 Zbudować arsenał dla floty: 14.11 prośba o InstaBox. Rekomenduję tak. | nie, za wcześnie "
            "| {d} |  |\n".format(d=pomysl_dzien)
        ),
        f"jarvo/knowledge/briefy/B-{pomysl_stary}.md": _bajty(
            "| B-{d}/1 | 🛠 Zbudować stary pomysł. | | | |\n".format(d=pomysl_stary)
        ),
    }.items():
        pliki_kopalnia.update(_podwoj(sciezka, dane))
    yield ("kopalnia", [], pliki_kopalnia, b"")
    yield ("kopalnia", [], {}, b"")
