"""Przypadki zachowania skryptów raportu: fleet_report, liczby, patrol, brief_daily, review_weekly.

Każdy przypadek to `(nazwa, argv bez nazwy skryptu, pliki w bieżącym katalogu, stdin)`.
Bez zewnętrznych usług: tylko pliki lokalne, ścieżki względne i SQLite budowany w pamięci.
"""

from __future__ import annotations

import json
import sqlite3
import tempfile
from pathlib import Path

NOW = 1_800_000_000.0
D = 86400
H = 3600
MIN = 60


def _json(obj) -> bytes:
    return json.dumps(obj, ensure_ascii=False).encode("utf-8")


def _sqlite_bytes(zbuduj) -> bytes:
    with tempfile.TemporaryDirectory() as katalog:
        plik = Path(katalog) / "baza.db"
        conn = sqlite3.connect(plik)
        try:
            zbuduj(conn)
            conn.commit()
        finally:
            conn.close()
        return plik.read_bytes()


def _kanban_bytes() -> bytes:
    def zbuduj(c):
        c.executescript(
            """
            CREATE TABLE tasks (id TEXT PRIMARY KEY, title TEXT, body TEXT, assignee TEXT, status TEXT, priority INTEGER,
                created_at INTEGER, started_at INTEGER, completed_at INTEGER, workspace_path TEXT, result TEXT,
                last_heartbeat_at INTEGER, current_run_id INTEGER, session_id TEXT, block_kind TEXT, skills TEXT,
                last_failure_error TEXT);
            CREATE TABLE task_events (id INTEGER PRIMARY KEY AUTOINCREMENT, task_id TEXT, run_id INTEGER, kind TEXT,
                payload TEXT, created_at INTEGER);
            CREATE TABLE task_runs (id INTEGER PRIMARY KEY AUTOINCREMENT, task_id TEXT, profile TEXT, status TEXT,
                started_at INTEGER, ended_at INTEGER, last_heartbeat_at INTEGER, outcome TEXT);
            """
        )
        c.executemany(
            "INSERT INTO tasks (id, title, assignee, status, created_at, completed_at) VALUES (?,?,?,?,?,?)",
            [
                ("t_web", "Strona", "jarvo-web", "done", NOW - 20 * D, NOW - D),
                ("t_sh", "Research", "jarvo-sherlock", "done", NOW - 2 * D, NOW - D),
                ("t_sam", "Samodzielna", "jarvo-lowca", "done", NOW - 2 * D, NOW - D),
                ("t_blk", "Czeka", "jarvo-studio", "blocked", NOW - D, None),
                ("t_run", "Cisza", "jarvo-wideo", "running", NOW - D, None),
            ],
        )
        ev = [
            ("t_web", "review_requested", {"implementer": "jarvo-web"}, NOW - 15 * D),
            ("t_web", "changes_requested", {"reason": "Runda 1: brak  zrzutu 375 px"}, NOW - 14 * D),
            ("t_web", "review_requested", {"implementer": "jarvo-web"}, NOW - 2 * D),
            ("t_sh", "review_requested", {"implementer": "jarvo-sherlock"}, NOW - D),
            ("t_blk", "blocked", {"kind": "needs_input", "reason": ""}, NOW - D),
            ("t_x", "blocked", {"kind": "capability", "reason": "to dla jarvo-ads"}, NOW - D),
            ("t_x", "gave_up", {"failures": 2}, NOW - D),
        ]
        c.executemany(
            "INSERT INTO task_events (task_id, kind, payload, created_at) VALUES (?,?,?,?)",
            [(t, k, json.dumps(p), at) for t, k, p, at in ev],
        )
        c.executemany(
            "INSERT INTO task_runs (task_id, profile, status, started_at, ended_at, last_heartbeat_at, outcome) "
            "VALUES (?,?,?,?,?,?,?)",
            [
                ("t_web", "jarvo-web", "done", NOW - 3 * D, NOW - 3 * D, None, "crashed"),
                ("t_web", "jarvo-web", "done", NOW - 2 * D, NOW - 2 * D, None, "review_requested"),
                ("t_run", "jarvo-wideo", "running", NOW - 3 * H, None, NOW - 2 * H, None),
            ],
        )

    return _sqlite_bytes(zbuduj)


def _sesje_bytes(wiersze) -> bytes:
    def zbuduj(c):
        c.execute(
            "CREATE TABLE sessions (id TEXT, started_at REAL, input_tokens INT, output_tokens INT, "
            "cache_read_tokens INT, cache_write_tokens INT, reasoning_tokens INT)"
        )
        c.executemany("INSERT INTO sessions VALUES (?,?,?,?,?,?,?)", wiersze)

    return _sqlite_bytes(zbuduj)


def _pliki_liczb() -> dict[str, bytes]:
    return {
        "dane/kanban.db": _kanban_bytes(),
        "dane/profiles/jarvo-web/state.db": _sesje_bytes(
            [
                ("a", NOW - D, 1000, 200, 5000, 0, 50),
                ("stara", NOW - 30 * D, 9, 9, 9, 9, 9),
                ("karta", NOW - 2 * D + 5, 300, 100, 2000, 0, 0),
            ]
        ),
    }


# ---------------------------------------------------------------- fleet_report.py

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


def _fleet_report_cases():
    pusty = {"tasks": [], "shows": {}, "index": ""}
    pelny = _dane_fleet_report()
    pliki_pusty = {"pusty.json": _json(pusty)}
    pliki_pelny = {"dane.json": _json(pelny)}

    yield ("fleet_report: help", ["--help"], {}, b"")
    yield ("fleet_report: krotka_pomoc", ["-h"], {}, b"")
    yield ("fleet_report: zly_arg", ["--zly"], {}, b"")
    yield ("fleet_report: zly_tryb", ["--mode", "zly"], {}, b"")
    yield ("fleet_report: zly_now", ["--now", "x"], {}, b"")
    yield (
        "fleet_report: pusty_dzien",
        ["--mode", "daily", "--fixture", "pusty.json", "--now", str(NOW)],
        pliki_pusty,
        b"",
    )
    yield (
        "fleet_report: pusty_tydzien",
        ["--mode", "weekly", "--fixture", "pusty.json", "--now", str(NOW)],
        pliki_pusty,
        b"",
    )
    yield (
        "fleet_report: dzien_z_praca",
        ["--mode", "daily", "--fixture", "dane.json", "--now", str(NOW)],
        pliki_pelny,
        b"",
    )
    yield (
        "fleet_report: tydzien_z_praca",
        ["--mode", "weekly", "--fixture", "dane.json", "--now", str(NOW)],
        pliki_pelny,
        b"",
    )
    yield (
        "fleet_report: domyslny_daily",
        ["--fixture", "dane.json", "--now", str(NOW)],
        pliki_pelny,
        b"",
    )
    yield (
        "fleet_report: rowne_opcje",
        ["--mode=daily", "--fixture=dane.json", "--now=1800000000"],
        pliki_pelny,
        b"",
    )
    yield (
        "fleet_report: skroty_opcji",
        ["--m", "weekly", "--f", "pusty.json", "--n", str(NOW)],
        pliki_pusty,
        b"",
    )
    yield (
        "fleet_report: zly_json",
        ["--fixture", "zly.json", "--now", str(NOW)],
        {"zly.json": b"{"},
        b"",
    )
    yield (
        "fleet_report: brak_fixture",
        ["--fixture", "brak.json", "--now", str(NOW)],
        {},
        b"",
    )


# ---------------------------------------------------------------- brief_daily.py / review_weekly.py

def _brief_cases():
    pusty = {"tasks": [], "shows": {}, "index": ""}
    pelny = _dane_fleet_report()
    pliki_pusty = {"pusty.json": _json(pusty)}
    pliki_pelny = {"dane.json": _json(pelny)}

    for skrypt in ("brief_daily", "review_weekly"):
        yield (f"{skrypt}: help", ["--help"], {}, b"")
        yield (f"{skrypt}: zly_arg", ["--zly"], {}, b"")
        yield (
            f"{skrypt}: pusty",
            ["--fixture", "pusty.json", "--now", str(NOW)],
            pliki_pusty,
            b"",
        )
        yield (
            f"{skrypt}: pelny",
            ["--fixture", "dane.json", "--now", str(NOW)],
            pliki_pelny,
            b"",
        )
        yield (
            f"{skrypt}: tryb_weekly",
            ["--mode", "weekly", "--fixture", "pusty.json", "--now", str(NOW)],
            pliki_pusty,
            b"",
        )
        yield (
            f"{skrypt}: tryb_daily",
            ["--mode", "daily", "--fixture", "pusty.json", "--now", str(NOW)],
            pliki_pusty,
            b"",
        )


# ---------------------------------------------------------------- liczby.py

def _liczby_cases():
    pliki = _pliki_liczb()

    yield ("liczby: help", ["--help"], {}, b"")
    yield ("liczby: krotka_pomoc", ["-h"], {}, b"")
    yield ("liczby: zly_arg", ["--zly"], {}, b"")
    yield ("liczby: zly_dni", ["--dni", "x"], {}, b"")
    yield ("liczby: brak_wartosci", ["--dane"], {}, b"")
    yield (
        "liczby: dane_i_tekst",
        ["--dane", "dane", "--teraz", str(NOW)],
        pliki,
        b"",
    )
    yield (
        "liczby: dane_i_json",
        ["--dane", "dane", "--teraz", str(NOW), "--json"],
        pliki,
        b"",
    )
    yield (
        "liczby: rowne_opcje",
        ["--dane=dane", "--teraz=1800000000", "--json"],
        pliki,
        b"",
    )
    yield (
        "liczby: krotsze_okno",
        ["--dane", "dane", "--dni", "1", "--teraz", str(NOW)],
        pliki,
        b"",
    )
    yield (
        "liczby: brak_tablicy",
        ["--dane", "puste", "--teraz", str(NOW)],
        {"puste/opis.txt": b"x"},
        b"",
    )
    yield (
        "liczby: polskie_znaki_hash",
        ["--dane", "Michał Żółć #1", "--teraz", str(NOW), "--json"],
        {
            "Michał Żółć #1/kanban.db": _kanban_bytes(),
            "Michał Żółć #1/profiles/jarvo-web/state.db": _sesje_bytes(
                [
                    ("a", NOW - D, 1000, 200, 5000, 0, 50),
                    ("stara", NOW - 30 * D, 9, 9, 9, 9, 9),
                    ("karta", NOW - 2 * D + 5, 300, 100, 2000, 0, 0),
                ]
            ),
        },
        b"",
    )


# ---------------------------------------------------------------- patrol.py

PATROL_INDEX = """# Misje Jarvo

## Aktywne
| ID | Tytuł | Status | Karty |
|---|---|---|---|
| M-260926-nova | Launch serum Nova | w toku | t_aa01, t_aa02 |
| M-260926-done | Stara misja | w toku | t_bb01 |
| Z-260926-szybkie | Szybkie pytanie | w toku | t_cc01, t_dead |

## Zamknięte
| M-260901-old | Archiwum | zamknięta | t_zz99 |
"""


def _board(**overrides):
    tasks = [
        {"id": "t_aa01", "title": "Research rynku", "status": "blocked", "assignee": "jarvo-sherlock",
         "created_at": NOW - 90 * MIN},
        {"id": "t_aa02", "title": "Landing", "status": "ready", "assignee": "jarvo-web", "created_at": NOW - 45 * MIN},
        {"id": "t_bb01", "title": "Stary raport", "status": "done", "assignee": "jarvo-lowca", "created_at": NOW - 900 * MIN},
        {"id": "t_cc01", "title": "Szybka odpowiedź", "status": "review", "assignee": "jarvo-lowca",
         "created_at": NOW - 200 * MIN},
        {"id": "t_ee01", "title": "Pętla", "status": "triage", "assignee": "jarvo-studio", "created_at": NOW - 5 * MIN},
        {"id": "t_ff01", "title": "Długi render", "status": "running", "assignee": "jarvo-studio",
         "started_at": NOW - 300 * MIN, "created_at": NOW - 310 * MIN},
        {"id": "t_gg01", "title": "Świeża karta", "status": "ready", "assignee": "jarvo-web", "created_at": NOW - 2 * MIN},
    ]
    events = {
        "t_aa01": [{"kind": "blocked", "created_at": NOW - 30 * MIN,
                    "payload": {"kind": "needs_input", "reason": "Który rynek: PL czy UE?"}}],
        "t_cc01": [{"kind": "review_requested", "created_at": NOW - 100 * MIN, "payload": {"implementer": "jarvo-lowca"}}],
    }
    data = {"tasks": tasks, "events": events, "diagnostics": [], "index": PATROL_INDEX}
    data.update(overrides)
    return data


def _board_ready():
    return {
        "tasks": [
            {"id": "t_aa02", "title": "Landing", "status": "ready", "assignee": "jarvo-web", "created_at": NOW - 45 * MIN}
        ],
        "events": {},
        "diagnostics": [],
        "index": "",
    }


def _notes(*texts, start=NOW - 20 * MIN):
    return [
        {"kind": "heartbeat", "created_at": start + i * 4 * MIN, "payload": {"note": text}}
        for i, text in enumerate(texts)
    ]


def _board_running(minutes, notes):
    return {
        "tasks": [
            {"id": "t_hh01", "title": "Rejestracja", "status": "running", "assignee": "jarvo",
             "started_at": NOW - minutes * MIN, "created_at": NOW - minutes * MIN}
        ],
        "events": {"t_hh01": notes},
        "diagnostics": [],
        "index": "",
    }


def _patrol_cases():
    yield ("patrol: help", ["--help"], {}, b"")
    yield ("patrol: krotka_pomoc", ["-h"], {}, b"")
    yield ("patrol: zly_arg", ["--zly"], {}, b"")
    yield ("patrol: zly_now", ["--now", "abc"], {}, b"")
    yield (
        "patrol: cicha_tablica",
        ["--fixture", "board.json", "--now", str(NOW), "--state", "stan.json"],
        {"board.json": _json({"tasks": [], "events": {}, "diagnostics": [], "index": ""})},
        b"",
    )
    yield (
        "patrol: pelna_tablica",
        ["--fixture", "board.json", "--now", str(NOW), "--state", "stan.json"],
        {"board.json": _json(_board())},
        b"",
    )
    yield (
        "patrol: stan_cisza",
        ["--fixture", "board.json", "--now", str(NOW), "--state", "stan.json"],
        {"board.json": _json(_board_ready()), "stan.json": _json({"ready:t_aa02": NOW})},
        b"",
    )
    yield (
        "patrol: stan_realert",
        ["--fixture", "board.json", "--now", str(NOW + 13 * H), "--state", "stan.json"],
        {"board.json": _json(_board_ready()), "stan.json": _json({"ready:t_aa02": NOW})},
        b"",
    )
    yield (
        "patrol: brak_indeksu",
        ["--fixture", "board.json", "--now", str(NOW), "--state", "stan.json"],
        {"board.json": _json({"tasks": [], "events": {}, "diagnostics": [], "index": "",
                              "index_brak": "/x/missions/INDEX.md"})},
        b"",
    )
    yield (
        "patrol: petla_kontroli",
        ["--fixture", "board.json", "--now", str(NOW), "--state", "stan.json"],
        {"board.json": _json(_board_running(26, _notes(
            "KONTROLA turnstile: NIE — Weryfikacja negatywna",
            "KONTROLA Turnstile: NIE — Weryfikacja negatywna",
            "KONTROLA turnstile: NIE — We couldn't verify you're human",
        )))},
        b"",
    )
    yield (
        "patrol: petla_bez_formatu",
        ["--fixture", "board.json", "--now", str(NOW), "--state", "stan.json"],
        {"board.json": _json(_board_running(30, _notes(*["Cloudflare znowu odrzuca"] * 3)))},
        b"",
    )
    yield (
        "patrol: postep_nie_petla",
        ["--fixture", "board.json", "--now", str(NOW), "--state", "stan.json"],
        {"board.json": _json(_board_running(30, _notes(
            "KONTROLA build: NIE — błąd",
            "KONTROLA testy: NIE — błąd",
            "KONTROLA build: NIE — błąd",
        )))},
        b"",
    )
    yield (
        "patrol: krotki_bieg",
        ["--fixture", "board.json", "--now", str(NOW), "--state", "stan.json"],
        {"board.json": _json(_board_running(4, _notes(*["KONTROLA build: NIE — x"] * 3, start=NOW - 3 * MIN)))},
        b"",
    )
    yield (
        "patrol: uszkodzona_fixture",
        ["--fixture", "brak.json", "--now", str(NOW), "--state", "stan.json"],
        {},
        b"",
    )
    yield (
        "patrol: zly_json",
        ["--fixture", "zly.json", "--now", str(NOW), "--state", "stan.json"],
        {"zly.json": b"{"},
        b"",
    )


def przypadki():
    yield from _fleet_report_cases()
    yield from _brief_cases()
    yield from _liczby_cases()
    yield from _patrol_cases()
