"""Przypadki porównania skryptów gotowych 1: odcisk, atrapa_modelu, odswiez_prompt, prune_skills.

Każdy przypadek to (etykieta, argv bez nazwy programu, pliki w bieżącym katalogu, stdin).
Bez zewnętrznych usług, ścieżki względne; przypadki pochodzą z testów pytest tych skryptów
oraz z obsługi argumentów i błędów wejścia.
"""

from __future__ import annotations

import hashlib
import sqlite3
import tempfile
from pathlib import Path

JARVO = "metadata:\n  jarvo:\n    agent: jarvo-web\n"
TARS = "metadata:\n  tars:\n    agent: jarvo-web\n"


def _odcisk_wzor(rel_dane: dict[str, bytes]) -> str:
    h = hashlib.sha256()
    for rel, dane in sorted(rel_dane.items()):
        h.update(rel.encode("utf-8") + b"\0")
        h.update(hashlib.sha256(dane).digest())
    return h.hexdigest()[:12]


def _sqlite_db(wiersze: list[tuple]) -> bytes:
    with tempfile.TemporaryDirectory() as katalog:
        plik = Path(katalog) / "state.db"
        db = sqlite3.connect(plik)
        try:
            db.execute(
                "CREATE TABLE sessions (ended_at INTEGER, end_reason TEXT, "
                "system_prompt_hash TEXT, system_prompt TEXT)"
            )
            db.executemany("INSERT INTO sessions VALUES (?, ?, ?, ?)", wiersze)
            db.commit()
        finally:
            db.close()
        return plik.read_bytes()


def _sqlite_ze_sql(sql: list[str]) -> bytes:
    with tempfile.TemporaryDirectory() as katalog:
        plik = Path(katalog) / "state.db"
        db = sqlite3.connect(plik)
        try:
            for polecenie in sql:
                db.execute(polecenie)
            db.commit()
        finally:
            db.close()
        return plik.read_bytes()


def _skill(rel: str, *, front: str = "", vendored: bool = False) -> dict[str, bytes]:
    rel = rel.strip("/")
    nazwa = rel.rsplit("/", 1)[-1]
    pliki = {
        f"{rel}/SKILL.md": (
            f"---\nname: {nazwa}\ndescription: test\n{front}---\n\nTreść\n"
        ).encode("utf-8")
    }
    if vendored:
        pliki[f"{rel}/.vendored.json"] = b"{}"
    return pliki


def _odcisk_cases():
    pliki = {
        "paczka/post-1.txt": b"Nowa kawa z Etiopii.",
        "paczka/grafiki/post-1.png": b"\x89PNG-1",
        "paczka/.DS_Store": b"x",
        "paczka/__pycache__/mod.pyc": b"p",
        "paczka/sub/Thumbs.db": b"t",
        "paczka/sub/ok.txt": b"o",
        "kalendarz.csv": b"data,post\n2026-10-03,1\n",
    }
    wzor = _odcisk_wzor(
        {
            "kalendarz.csv": pliki["kalendarz.csv"],
            "paczka/grafiki/post-1.png": pliki["paczka/grafiki/post-1.png"],
            "paczka/post-1.txt": pliki["paczka/post-1.txt"],
            "paczka/sub/ok.txt": pliki["paczka/sub/ok.txt"],
        }
    )
    yield ("odcisk: katalog_i_plik", ["paczka", "kalendarz.csv"], pliki, b"")
    yield ("odcisk: sprawdz_zgodny", ["paczka", "kalendarz.csv", "--sprawdz", wzor], pliki, b"")
    yield (
        "odcisk: sprawdz_wielkie_litery",
        ["paczka", "kalendarz.csv", "--sprawdz", f"  {wzor.upper()}  "],
        pliki,
        b"",
    )
    yield (
        "odcisk: sprawdz_dluzszy",
        ["paczka", "kalendarz.csv", "--sprawdz", wzor + "dodatek"],
        pliki,
        b"",
    )
    yield (
        "odcisk: sprawdz_zmieniony",
        ["paczka", "kalendarz.csv", "--sprawdz", "000000000000"],
        pliki,
        b"",
    )
    yield ("odcisk: sprawdz_pusty", ["paczka", "kalendarz.csv", "--sprawdz="], pliki, b"")
    yield (
        "odcisk: sprawdz_krotszy",
        ["paczka", "kalendarz.csv", "--sprawdz", wzor[:8]],
        pliki,
        b"",
    )
    yield ("odcisk: skrocona_opcja", ["paczka", "kalendarz.csv", "--spr", wzor], pliki, b"")
    yield (
        "odcisk: dwie_wartosci_sprawdz",
        ["paczka", "kalendarz.csv", "--sprawdz", "abc", "--sprawdz", wzor],
        pliki,
        b"",
    )
    yield ("odcisk: plik_systemowy_wprost", [".DS_Store"], {".DS_Store": b"x"}, b"")
    yield ("odcisk: katalog_pomin_wprost", ["__pycache__"], {"__pycache__/x.txt": b"x"}, b"")
    yield ("odcisk: duplikat", ["kalendarz.csv", "kalendarz.csv"], pliki, b"")
    yield (
        "odcisk: polskie_znaki",
        ["zażółć gęślą jaźń"],
        {"zażółć gęślą jaźń/kawa.txt": "żółć".encode("utf-8")},
        b"",
    )
    yield ("odcisk: brak_sciezki", ["brak"], pliki, b"")
    yield ("odcisk: po_dwukropku", ["--", "-x"], pliki, b"")
    yield ("odcisk: zly_argument", ["--zle", "paczka"], pliki, b"")
    yield ("odcisk: brak_wartosci_sprawdz", ["paczka", "--sprawdz"], pliki, b"")
    yield ("odcisk: zle_h", ["-h=x"], {}, b"")
    yield ("odcisk: krotka_pomoc", ["-h"], {}, b"")
    yield ("odcisk: pomoc_skrocona", ["--he"], {}, b"")


def _atrapa_cases():
    yield ("atrapa_modelu: krotka_pomoc", ["-h"], {}, b"")
    yield ("atrapa_modelu: zle_h", ["-h=x"], {}, b"")
    yield ("atrapa_modelu: pomoc_skrocona", ["--he"], {}, b"")
    yield ("atrapa_modelu: niejednoznaczna_h", ["--h"], {}, b"")
    yield ("atrapa_modelu: niejednoznaczna_rownosc", ["--=x"], {}, b"")
    yield ("atrapa_modelu: port_za_duzy", ["--port", "70000"], {}, b"")
    yield ("atrapa_modelu: port_za_maly", ["--port", "-1"], {}, b"")
    yield (
        "atrapa_modelu: port_wielkie_liczba",
        ["--port", "999999999999999999999999999999999999"],
        {},
        b"",
    )
    yield ("atrapa_modelu: port_nie_liczba", ["--port", "abc"], {}, b"")
    yield ("atrapa_modelu: port_puste", ["--port="], {}, b"")
    yield ("atrapa_modelu: port_hex", ["--port", "0x10"], {}, b"")
    yield ("atrapa_modelu: brak_wartosci_host", ["--host"], {}, b"")
    yield ("atrapa_modelu: host_przed_opcja", ["--host", "--port", "70000"], {}, b"")
    yield ("atrapa_modelu: nieznany_argument", ["x"], {}, b"")
    yield ("atrapa_modelu: dwukropek", ["--"], {}, b"")
    yield ("atrapa_modelu: skrot_hosta", ["--ho", "127.0.0.1", "--port", "70000"], {}, b"")
    yield ("atrapa_modelu: skrot_portu", ["--po", "70000"], {}, b"")
    yield ("atrapa_modelu: skrot_dziennika", ["--d", "x", "--port", "70000"], {}, b"")
    yield ("atrapa_modelu: dziennik_pusty", ["--dziennik", "", "--port", "70000"], {}, b"")
    yield ("atrapa_modelu: odpowiedzi_brak_pliku", ["--odpowiedzi", "brak.json"], {}, b"")
    yield (
        "atrapa_modelu: odpowiedzi_zly_json",
        ["--odpowiedzi", "zle.json"],
        {"zle.json": b"{zle"},
        b"",
    )
    yield (
        "atrapa_modelu: odpowiedzi_bom",
        ["--odpowiedzi", "bom.json"],
        {"bom.json": b'\xef\xbb\xbf{"a": "b"}'},
        b"",
    )
    yield (
        "atrapa_modelu: odpowiedzi_zly_utf8",
        ["--odpowiedzi", "zle.json"],
        {"zle.json": b"\xff"},
        b"",
    )
    yield (
        "atrapa_modelu: odpowiedzi_przed_portem",
        ["--port", "70000", "--odpowiedzi", "brak.json"],
        {},
        b"",
    )
    yield (
        "atrapa_modelu: odpowiedzi_zly_json_przed_portem",
        ["--port", "70000", "--odpowiedzi", "zle.json"],
        {"zle.json": b"{zle"},
        b"",
    )
    yield (
        "atrapa_modelu: odpowiedzi_ok_port_zly",
        ["--port", "70000", "--odpowiedzi", "odp.json"],
        {"odp.json": b'{"fragment": "gotowa odpowiedz", "n": 2}'},
        b"",
    )
    yield (
        "atrapa_modelu: odpowiedzi_lista_port_zly",
        ["--port", "70000", "--odpowiedzi", "lista.json"],
        {"lista.json": b"[1, 2]"},
        b"",
    )
    yield (
        "atrapa_modelu: odpowiedzi_puste_port_zly",
        ["--port", "70000", "--odpowiedzi", ""],
        {},
        b"",
    )


def _odswiez_cases():
    yield ("odswiez_prompt: brak_argumentow", [], {}, b"")
    yield ("odswiez_prompt: za_duzo_argumentow", ["a.db", "b.db"], {}, b"")
    baza = _sqlite_db(
        [
            (None, None, "a", "b"),
            (1, "startup_orphan_reap", None, "c"),
            (1, "done", "d", "e"),
            (None, None, None, None),
            (1, "agent_close", "f", None),
            (None, "done", "g", "h"),
        ]
    )
    yield ("odswiez_prompt: czysci_trwajace", ["state.db"], {"state.db": baza}, b"")
    nic = _sqlite_db(
        [
            (1, "done", "d", "e"),
            (None, None, None, None),
            (1, "ws_orphan_reap", None, None),
        ]
    )
    yield ("odswiez_prompt: nic_do_zmiany", ["state.db"], {"state.db": nic}, b"")
    yield ("odswiez_prompt: brak_pliku", ["brak.db"], {}, b"")
    yield ("odswiez_prompt: katalog", ["katalog"], {"katalog/plik.txt": b"x"}, b"")
    yield ("odswiez_prompt: uszkodzona_baza", ["state.db"], {"state.db": b"nie baza"}, b"")
    yield (
        "odswiez_prompt: brak_tabeli",
        ["state.db"],
        {"state.db": _sqlite_ze_sql(["CREATE TABLE inne (x INTEGER)"])},
        b"",
    )
    yield (
        "odswiez_prompt: ograniczenie_notnull",
        ["state.db"],
        {
            "state.db": _sqlite_ze_sql(
                [
                    "CREATE TABLE sessions (ended_at INTEGER, end_reason TEXT, "
                    "system_prompt_hash TEXT, system_prompt TEXT NOT NULL)",
                    "INSERT INTO sessions VALUES (NULL, NULL, NULL, 'tekst')",
                ]
            )
        },
        b"",
    )


def _prune_cases():
    pliki = {}
    pliki.update(_skill("build/web/audyt-strony", front=JARVO))
    pliki.update(_skill("profile/web/audyt-strony", front=JARVO))
    pliki.update(_skill("profile/web/stary-workflow", front=JARVO))
    pliki.update(_skill("profile/marketing/competitors", vendored=True))
    pliki.update(_skill("profile/moje/wlasny-skill"))
    pliki.update(_skill("profile/.archive/cos", front=JARVO))
    yield ("prune_skills: dry_run", ["build", "profile", "--dry-run"], pliki, b"")
    yield ("prune_skills: usuwa", ["build", "profile"], pliki, b"")

    chronione = {}
    chronione.update(_skill("profile/vendor/stary", vendored=True))
    chronione.update(_skill("profile/vendor/stary/moj"))
    chronione["profile/vendor/stary/moj/notatki.txt"] = "własne".encode("utf-8")
    chronione.update(_skill("profile/vendor/stary/obecny", vendored=True))
    chronione.update(_skill("profile/vendor/inny", vendored=True))
    yield ("prune_skills: brak_buildu", ["build", "profile"], chronione, b"")
    z_pustym = {**chronione, "build/pusty.txt": b""}
    yield ("prune_skills: pusty_build", ["build", "profile"], z_pustym, b"")
    z_buildem = dict(z_pustym)
    z_buildem.update(_skill("build/vendor/stary/obecny", vendored=True))
    yield ("prune_skills: chroni_podkatalogi", ["build", "profile"], z_buildem, b"")

    stare = {}
    stare.update(_skill("build/obecny", front=JARVO))
    stare.update(_skill("profile/stary-tars", front=TARS))
    stare["profile/stary-crlf/SKILL.md"] = (
        b"---\r\nname: x\r\nmetadata:\r\n  jarvo:\r\n---\r\n\r\nTre\xc5\x9b\xc4\x87\r\n"
    )
    yield ("prune_skills: tars_i_crlf", ["build", "profile"], stare, b"")

    yield ("prune_skills: brak_argumentow", [], {}, b"")
    yield ("prune_skills: jeden_argument", ["build"], {}, b"")
    yield ("prune_skills: brak_profilu", ["build", "brak"], {}, b"")
    yield (
        "prune_skills: zrodlo_to_plik",
        ["build/plik.txt", "profile"],
        {"build/plik.txt": b"x", **_skill("profile/x", front=JARVO)},
        b"",
    )


def przypadki():
    yield from _odcisk_cases()
    yield from _atrapa_cases()
    yield from _odswiez_cases()
    yield from _prune_cases()
