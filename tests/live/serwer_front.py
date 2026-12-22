#!/usr/bin/env python3
"""Porównanie frontu panelu Jarva (Python c69cbc2b i Rust z tego drzewa) na tym samym katalogu danych.

Podkomendy:
  dane --wyjscie KATALOG          wygeneruj deterministyczny katalog danych (HERMES_HOME): rozmowy z jedną
                                  długą sesją (>= 20 tys. wiadomości/kroków), zadania, raporty, skarbiec,
                                  aplikacje agentów i dodatkowe wątki do ekranów.
  front --korzen KORZEN --etykieta python|rust --wyniki KATALOG --dane KATALOG
                                  skopiuj dane do instalacji, ustaw model na atrapę, uruchom usługi,
                                  przeklikaj ekrany i scenariusze w Chrome (Playwright/CDP), zapisz zrzuty,
                                  żądania, treść ekranów i czasy.
  porownaj --python KATALOG --rust KATALOG --wyniki KATALOG
                                  porównaj wyniki obu wersji: zero błędów konsoli/5xx, te same żądania
                                  (po normalizacji identyfikatorów) i treść ekranów, Rust nie wolniejszy.

Skrypt uruchamiany jest Pythonem z Playwrightem (venv narzędzi instalacji) w zadaniu GitHub `front`.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import shutil
import socket
import sqlite3
import subprocess
import sys
import time
import urllib.error
import urllib.request
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
if str(REPO) not in sys.path:
    sys.path.insert(0, str(REPO))
LIVE = REPO / "tests" / "live"
if str(LIVE) not in sys.path:
    sys.path.insert(0, str(LIVE))

PANEL = "http://127.0.0.1:9119"
P = "/api/plugins/jarvo-hq"
TOKEN = re.compile(r'window\.__HERMES_SESSION_TOKEN__="([^"]+)"')


def musi(warunek, opis):
    if not warunek:
        raise RuntimeError(opis)


def json_zapis(p: Path, dane) -> None:
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text(json.dumps(dane, ensure_ascii=False, indent=1), encoding="utf-8")


def wolny_port() -> int:
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return int(s.getsockname()[1])


def token_sesji(base: str = PANEL) -> str:
    with urllib.request.urlopen(base + "/", timeout=20) as r:
        html = r.read().decode("utf-8", "replace")
    m = TOKEN.search(html)
    musi(m, "index.html bez tokenu sesji (panel nie działa lokalnie?)")
    return m.group(1)


def zadanie(metoda: str, sciezka: str, token: str, cialo=None, base: str = PANEL, czas: float = 30):
    dane = None if cialo is None else json.dumps(cialo).encode("utf-8")
    req = urllib.request.Request(base + sciezka, data=dane, method=metoda, headers={
        "X-Hermes-Session-Token": token, "X-Jarvo-Request": "1", "Content-Type": "application/json"})
    try:
        with urllib.request.urlopen(req, timeout=czas) as r:
            tresc, status = r.read(), r.status
    except urllib.error.HTTPError as e:
        tresc, status = e.read(), e.code
    try:
        return status, json.loads(tresc or b"null")
    except ValueError:
        return status, tresc[:500].decode("utf-8", "replace")


# ----------------------------------------------------------------------------------------------- dane

def _kanban(path: Path) -> None:
    now = int(time.time())
    conn = sqlite3.connect(path)
    conn.executescript("""
    CREATE TABLE tasks (id TEXT PRIMARY KEY, title TEXT NOT NULL, body TEXT, assignee TEXT, status TEXT NOT NULL,
      priority INTEGER DEFAULT 0, created_by TEXT, created_at INTEGER NOT NULL, started_at INTEGER, completed_at INTEGER,
      workspace_kind TEXT NOT NULL DEFAULT 'scratch', workspace_path TEXT, result TEXT, last_heartbeat_at INTEGER,
      current_run_id INTEGER, session_id TEXT, block_kind TEXT, skills TEXT, last_failure_error TEXT);
    CREATE TABLE task_links (parent_id TEXT NOT NULL, child_id TEXT NOT NULL, PRIMARY KEY (parent_id, child_id));
    CREATE TABLE task_comments (id INTEGER PRIMARY KEY AUTOINCREMENT, task_id TEXT NOT NULL, author TEXT NOT NULL,
      body TEXT NOT NULL, created_at INTEGER NOT NULL);
    CREATE TABLE task_events (id INTEGER PRIMARY KEY AUTOINCREMENT, task_id TEXT NOT NULL, run_id INTEGER,
      kind TEXT NOT NULL, payload TEXT, created_at INTEGER NOT NULL);
    CREATE TABLE task_runs (id INTEGER PRIMARY KEY AUTOINCREMENT, task_id TEXT NOT NULL, profile TEXT, status TEXT NOT NULL,
      started_at INTEGER NOT NULL);
    """)
    tasks = [
        ("t_a1", "Research konkurencji", "jarvo-sherlock", "running", now - 3600, now - 600, None, now - 20, 1, "sess-sher", None),
        ("t_a2", "Landing Ziarno", "jarvo-web", "review", now - 3600, now - 1200, None, now - 400, 2, None, None),
        ("t_a3", "Grafiki IG", "jarvo-studio", "blocked", now - 3600, None, None, None, None, None, "needs_input"),
        ("t_a4", "Film Reels", "jarvo-studio", "ready", now - 3600, None, None, None, None, None, None),
        ("t_a5", "Rolka na otwarcie", "jarvo-wideo", "todo", now - 3600, None, None, None, None, None, None),
        ("t_a6", "Film z cennikiem", "jarvo-wideo", "done", now - 9000, now - 8000, now - 7000, None, None, None, None),
        ("t_a7", "Stara karta", "jarvo-wideo", "done", now - 30 * 86400, None, now - 29 * 86400, None, None, None, None),
        ("t_a8", "Dostęp do Cloudflare", "jarvo-web", "blocked", now - 3600, None, None, None, None, None, "capability"),
    ]
    conn.executemany("""INSERT INTO tasks (id, title, assignee, status, created_at, started_at, completed_at,
        last_heartbeat_at, current_run_id, session_id, block_kind) VALUES (?,?,?,?,?,?,?,?,?,?,?)""", tasks)
    conn.executemany("INSERT INTO task_runs (id, task_id, profile, status, started_at) VALUES (?,?,?,?,?)",
                     [(1, "t_a1", "jarvo-sherlock", "running", now - 600), (2, "t_a2", "jarvo", "running", now - 60)])
    events = [
        ("t_a1", "created", {}, now - 3600), ("t_a1", "spawned", {}, now - 600),
        ("t_a2", "review_requested", {"implementer": "jarvo-web"}, now - 400),
        ("t_a3", "blocked", {"kind": "needs_input", "reason": "Która data otwarcia: 12 czy 19?"}, now - 900),
        ("t_a8", "blocked", {"kind": "capability", "reason": "brak tokenu Cloudflare"}, now - 800),
        ("t_a6", "completed", {}, now - 7000), ("t_a6", "changes_requested", {}, now - 7500),
        ("t_a1", "commented", {}, now - 100),
    ]
    conn.executemany("INSERT INTO task_events (task_id, kind, payload, created_at) VALUES (?,?,?,?)",
                     [(t, k, json.dumps(p), c) for t, k, p, c in events])
    conn.execute("INSERT INTO task_comments (task_id, author, body, created_at) VALUES ('t_a1', 'jarvo', 'Skup się na Kazimierzu', ?)",
                 (now - 100,))
    conn.execute("INSERT INTO task_links VALUES ('t_a3', 't_a4')")
    conn.commit()
    conn.close()


def _raporty(path: Path) -> None:
    now = time.time()
    path.parent.mkdir(parents=True, exist_ok=True)
    conn = sqlite3.connect(path)
    conn.executescript("""
    CREATE TABLE IF NOT EXISTS raporty (
      id TEXT PRIMARY KEY, profil TEXT NOT NULL, rodzaj TEXT NOT NULL, nazwa TEXT NOT NULL, ts REAL NOT NULL,
      tekst TEXT NOT NULL, blad INTEGER NOT NULL DEFAULT 0);
    CREATE INDEX IF NOT EXISTS raporty_ts ON raporty (ts DESC);
    CREATE TABLE IF NOT EXISTS widziane (id TEXT PRIMARY KEY);
    CREATE TABLE IF NOT EXISTS do_rozmow (id TEXT PRIMARY KEY);
    CREATE TABLE IF NOT EXISTS stan (klucz TEXT PRIMARY KEY, wartosc TEXT NOT NULL);
    """)
    # Najnowszy raport jest Jarva (pierwszy widoczny w Historii ma przycisk „Odpowiedz”).
    rodzaje = [("jarvo-web", "jarvo-web", "WEB", "Audyt strony zakończony, 2 poprawki wdrożone."),
               ("jarvo-sherlock", "jarvo-sherlock", "SHERLOCK", "Research rynku gotowy."),
               ("jarvo-studio", "jarvo-studio", "STUDIO", "Nowe grafiki czekają na przegląd."),
               ("jarvo-wideo", "jarvo-wideo", "WIDEO", "Film z cennikiem wyrenderowany."),
               ("jarvo", "jarvo-daily-brief", "PORANNY BRIEF", "Brief dnia: 3 zadania czekają na decyzję."),
               ("jarvo", "jarvo-patrol", "JARVO", "Patrol floty: wszystko działa.")]
    for i in range(18):
        profil, rodzaj, nazwa, tekst = rodzaje[i % len(rodzaje)]
        ts = now - (18 - i) * 3600.0
        rid = f"{profil}/{rodzaj}/2026-12-{22 - i // 4:02d}_{7 + i % 4:02d}-{10 + i:02d}-00"
        conn.execute("INSERT OR REPLACE INTO raporty (id, profil, rodzaj, nazwa, ts, tekst, blad) VALUES (?,?,?,?,?,?,?)",
                     (rid, profil, rodzaj, nazwa, ts, f"{tekst}\n\nData testowa {i + 1}.", 0))
    conn.commit()
    conn.close()


def _skarbiec(root: Path) -> None:
    root.mkdir(parents=True, exist_ok=True)
    schema = REPO / "wiedza" / "SCHEMA.md"
    if schema.is_file():
        shutil.copyfile(schema, root / "SCHEMA.md")
    for folder in ("fakty", "projekty", "user", "pojecia", "jarvo", "agenci"):
        (root / folder).mkdir(parents=True, exist_ok=True)
    notatki = [
        ("_hub-skarbiec", "Skarbiec wiedzy", "Wszystkie notatki testowe skarbca.",
         ["fakty/jarvo-panel-dziala", "projekty/porownanie-frontu", "user/styl-jaro", "pojecia/serwer-panelu"]),
        ("fakty/jarvo-panel-dziala", "Jarvo panel działa", "Panel Jarva działa na serwerze Rust.",
         ["fakty/_hub-fakty", "projekty/porownanie-frontu"]),
        ("projekty/porownanie-frontu", "Porównanie frontu", "Porównujemy panel w Pythonie i w Ruście na tych samych danych.",
         ["projekty/_hub-projekty", "fakty/jarvo-panel-dziala"]),
        ("user/styl-jaro", "Styl JARO", "JARO pisze krótko i konkretnie.", ["user/_hub-ty"]),
        ("pojecia/serwer-panelu", "Serwer panelu", "Panel jest osobnym procesem Axum.", ["pojecia/_hub-pojecia"]),
    ]
    for rel, tytul, tresc, linki in notatki:
        p = root / f"{rel}.md"
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(
            "---\n"
            f"tytul: {tytul}\n"
            "typ: fakt\n"
            "tagi: [test, panel]\n"
            "utworzono: 2026-12-01\n"
            "zmieniono: 2026-12-22\n"
            "status: aktualna\n"
            "zrodlo: dane testowe\n"
            "---\n\n"
            f"# {tytul}\n\n**{tresc}**\n\n## Powiązane\n" + "".join(f"- [[{x}]]\n" for x in linki),
            encoding="utf-8")
    (root / "user" / "USER.md").write_text("# JARO\n\nWłaściciel testowy.\n", encoding="utf-8")


def _aplikacje(dane: Path, agenci: list[str]) -> None:
    skrypt = (
        "import json, sys\n"
        "print(json.dumps({'postac': {'xp': 12.0, 'poziom': 3, 'tytul': 'Tester'}}))\n"
    )
    manifest = {
        "wersja": 1, "nazwa": "Gra testowa", "ikona": "🎮", "akcent": "#FF6A2B",
        "opis": "Aplikacja testowa do porównania ekranów.",
        "zrodla": {"gra": {"polecenie": ["scripts/gra.py", "dane"], "odswiez_s": 60}},
        "akcje": {},
        "naglowek": [{"typ": "poziom", "dane": "gra.postac"}],
        "widoki": [{"id": "postac", "tytul": "Postać", "sekcje": [
            {"typ": "poziom", "dane": "gra.postac", "szeroka": True}]}],
    }
    for agent in agenci:
        profil = dane / "profiles" / agent
        (profil / "scripts").mkdir(parents=True, exist_ok=True)
        (profil / "app").mkdir(parents=True, exist_ok=True)
        (profil / "scripts" / "gra.py").write_text(skrypt, encoding="utf-8")
        (profil / "app" / "app.json").write_text(json.dumps(manifest, ensure_ascii=False), encoding="utf-8")


def zbuduj_dane(wyjscie: Path) -> None:
    import pomiar_osi

    if wyjscie.exists():
        shutil.rmtree(wyjscie)
    tmp = wyjscie.parent / (wyjscie.name + ".tmp")
    if tmp.exists():
        shutil.rmtree(tmp)
    rozmowy = pomiar_osi._zaladuj("rozmowy")
    # 645 tur * (1 + 2*15 + 1) + 5 = 20 645 wierszy w głównej sesji, w tym 9675 kroków narzędzi.
    dom, _state_db, db, wid = pomiar_osi._zbuduj_dom(
        tmp, rozmowy, tury=645, kroki_na_ture=15, innych_sesji=8)
    extra_ids = []
    oryg = rozmowy.nowe_id
    licznik = [100000]

    def det_id(prefiks: str, _ts=None):
        licznik[0] += 1
        return f"{prefiks}_{licznik[0]:021x}"
    rozmowy.nowe_id = det_id
    try:
        for i in range(30):
            w = db.utworz_watek(tytul=f"Rozmowa testowa {i + 1:02d}", rodzaj="zwykly")
            extra_ids.append(w["id"])
    finally:
        rozmowy.nowe_id = oryg
        db.zamknij()
    shutil.move(str(dom), str(wyjscie))
    # Hermes 1.0.8 czyta schemat 35; starszy licznik z pomiar_osi wywołałby migracje na pełnym schemacie.
    conn = sqlite3.connect(wyjscie / "profiles" / "jarvo" / "state.db")
    conn.execute("UPDATE schema_version SET version = 35")
    conn.commit()
    conn.close()
    _kanban(wyjscie / "kanban.db")
    _raporty(wyjscie / "jarvo" / "state" / "raporty.db")
    _skarbiec(wyjscie / "jarvo" / "knowledge")
    agenci = ["jarvo", "jarvo-sherlock", "jarvo-web", "jarvo-studio", "jarvo-wideo",
              "jarvo-ads", "jarvo-lowca", "jarvo-mobile"]
    _aplikacje(wyjscie, agenci)
    # metadane szablonu (nie trafiają do instalacji jako plik danych)
    meta = {"wid": wid, "extra_ids": extra_ids, "agenci": agenci,
            "wiadomosci_glownej": 645 * 32 + 5, "krokow_narzedzi": 645 * 15}
    json_zapis(wyjscie.parent / "dane-meta.json", meta)
    print(json.dumps({"dane": str(wyjscie), **meta}, ensure_ascii=False))


# ----------------------------------------------------------------------------------------------- instalacja i usługi

def _skopiuj_dane(zrodlo: Path, root: Path) -> None:
    dane = root / "dane"
    for rel in ("kanban.db", "jarvo/state/rozmowy.db", "jarvo/state/raporty.db", "profiles/jarvo/state.db"):
        cel = dane / rel
        cel.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(zrodlo / rel, cel)
        for suf in ("-wal", "-shm"):
            p = cel.with_name(cel.name + suf)
            if p.exists():
                p.unlink()
    shutil.copytree(zrodlo / "jarvo" / "knowledge", dane / "jarvo" / "knowledge", dirs_exist_ok=True)
    shutil.copytree(zrodlo / "jarvo" / "workspaces", dane / "jarvo" / "workspaces", dirs_exist_ok=True)
    # profile agentów potrzebne do aplikacji (config zostaje z instalacji)
    for agent in ("jarvo-sherlock", "jarvo-web", "jarvo-studio", "jarvo-wideo",
                  "jarvo-ads", "jarvo-lowca", "jarvo-mobile"):
        src = zrodlo / "profiles" / agent
        if src.is_dir():
            shutil.copytree(src, dane / "profiles" / agent, dirs_exist_ok=True)


def _hermes_env(inst):
    env = inst.env_jarva()
    env["NO_PROXY"] = "127.0.0.1,localhost"
    return env


def _hermes_config(inst, klucz: str, wartosc: str) -> None:
    from jarvo import hermes as jhermes
    from jarvo import srodowisko
    checkout = Path(inst.biez.get("hermes") or "")
    musi(checkout.is_dir(), f"brak Hermesa w {inst.u.program}/current.json")
    argv = jhermes.argv_hermesa(checkout, "-p", "jarvo", "config", "set", klucz, wartosc)
    r = subprocess.run(argv, env=_hermes_env(inst), cwd=str(inst.u.dane), stdin=subprocess.DEVNULL,
                       capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=120)
    musi(r.returncode == 0, f"hermes config set {klucz}: kod {r.returncode}: {r.stderr[-300:]}")


def _atrapa(port: int, katalog: Path) -> subprocess.Popen:
    katalog.mkdir(parents=True, exist_ok=True)
    dziennik = katalog / "atrapa.jsonl"
    odp = katalog / "atrapa-odpowiedzi.json"
    odp.write_text(json.dumps({"[Pierwsza sesja]": "Pierwsza sesja gotowa."}, ensure_ascii=False), encoding="utf-8")
    proc = subprocess.Popen(
        [sys.executable, "-I", "-X", "utf8", str(REPO / "scripts" / "atrapa_modelu.py"), "--port", str(port),
         "--dziennik", str(dziennik), "--odpowiedzi", str(odp)],
        stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    for _ in range(100):
        try:
            with urllib.request.urlopen(f"http://127.0.0.1:{port}/v1/models", timeout=1):
                return proc
        except OSError:
            time.sleep(0.1)
    proc.kill()
    raise RuntimeError("atrapa modelu nie wstała")


def _czekaj_panel(czas: float = 120.0) -> None:
    koniec = time.monotonic() + czas
    ostatni = ""
    while time.monotonic() < koniec:
        try:
            with urllib.request.urlopen(PANEL + "/api/status", timeout=3) as r:
                if r.status == 200:
                    return
        except OSError as e:
            ostatni = str(e)
        time.sleep(1.0)
    raise RuntimeError(f"panel na {PANEL} nie wstał: {ostatni}")


def _instalacja(korzen: Path):
    from natywnie_e2e import Instalacja
    cli = korzen / "bin" / "jarvo"
    if not cli.is_file():
        cli = Path.home() / ".local" / "bin" / "jarvo"
    return Instalacja(str(korzen), str(cli) if cli.is_file() else None)


def _znajdz_chrome(root: Path | None) -> str:
    for zmienna in ("JARVO_E2E_PRZEGLADARKA", "CHROME_PATH"):
        if os.environ.get(zmienna) and Path(os.environ[zmienna]).is_file():
            return os.environ[zmienna]
    if root is not None:
        try:
            from jarvo import sciezki, srodowisko
            u = sciezki.uklad(dict(os.environ, JARVO_ROOT=str(root)))
            for wpis in srodowisko.narzedzia(u).values():
                sc = ((wpis or {}).get("env") or {}).get("CHROME_PATH") if isinstance(wpis, dict) else None
                if sc and Path(sc).is_file():
                    return sc
        except Exception:
            pass
        for nazwa in ("chrome-headless-shell", "chrome"):
            for p in (root / "narzedzia").glob(f"**/{nazwa}"):
                if p.is_file() and os.access(p, os.X_OK):
                    return str(p)
    for nazwa in ("google-chrome-stable", "google-chrome", "chromium", "chromium-browser"):
        p = shutil.which(nazwa)
        if p:
            return p
    raise RuntimeError("brak Chrome/Chromium do testu frontu")


def _znajdz_ffmpeg(root: Path) -> str:
    if os.environ.get("OBCHOD_FFMPEG") and Path(os.environ["OBCHOD_FFMPEG"]).is_file():
        return os.environ["OBCHOD_FFMPEG"]
    for baza in (root / "program" / "narzedzia", root / "narzedzia"):
        if not baza.is_dir():
            continue
        for p in baza.glob("**/ffmpeg*"):
            if p.is_file() and p.name in ("ffmpeg", "ffmpeg.exe") and os.access(p, os.X_OK):
                return str(p)
    p = shutil.which("ffmpeg")
    if p:
        return p
    raise RuntimeError("brak ffmpeg do wygenerowania klipu edytora")


# ----------------------------------------------------------------------------------------------- ekrany i scenariusze

def _normalizuj_tekst(t: str, root: Path | None = None) -> str:
    if root is not None:
        t = t.replace(str(root), "<root>")
    t = re.sub(r"root-(?:python|rust)", "root-<x>", t)
    t = re.sub(r"front(?:-scenariusz)?-\d+", "front-<t>", t)
    t = re.sub(r"\s+", " ", t).strip()
    # Pasek „nowa wersja”, znacznik i stan aktualizacji zależą od wersji serwera, nie od frontu.
    t = re.sub(r"(?:⬆\uFE0F?\s*\d+\s*)?Jest nowa wersja: \d+ zmian[ay]?\.\s*", "", t)
    t = re.sub(r"⬆\uFE0F?\s*\d+\s*", "", t)
    t = re.sub(r"AKTUALIZACJA .*? KONTO", "AKTUALIZACJA <stan> KONTO", t)
    t = re.sub(r"(Wersja Jarva Przyda się, gdy zgłaszasz problem\. )\S+", r"\1<wersja>", t)
    t = re.sub(r"\b[0-9a-f]{21}\b", "<id>", t)
    t = re.sub(r"\b[0-9a-f]{12}\b", "<sha>", t)
    t = re.sub(r"\b\d{1,2}:\d{2}\b", "<hh:mm>", t)
    t = re.sub(r"\b\d{1,2}\.\d{1,2}\.\d{4}\b", "<data>", t)
    t = re.sub(r"\b\d{4}-\d{2}-\d{2}\b", "<data>", t)
    t = re.sub(r"\b\d+ (?:ms|s|min|godz|h)\b", "<czas>", t)
    t = re.sub(r"\b\d+ (?:min|godz|godzin|dni|dzień|tyg|mies|miesięcy|lat|rok|lata) temu\b", "<temu>", t)
    return t


def _normalizuj_trase(t: str, root: Path | None = None) -> str:
    if root is not None:
        t = t.replace(str(root), "<root>")
    t = re.sub(r"root-(?:python|rust)", "root-<x>", t)
    return re.sub(r"front(?:-scenariusz)?-\d+", "front-<t>", t)


def _normalizuj_sciezke(p: str) -> str:
    p = re.sub(r"root-(?:python|rust)", "root-<x>", p)
    p = re.sub(r"front(?:-scenariusz)?-\d+", "front-<t>", p)
    p = re.sub(r"/strumien/[^/]+/subskrypcje", "/strumien/<klient>/subskrypcje", p)
    p = re.sub(r"/(?:w|p|k|r)_[0-9a-f]{21}", "/<id>", p)
    p = re.sub(r"/[0-9a-f]{12}(?=/|$)", "/<sha>", p)
    p = re.sub(r"([?&])(?:od|po|przed)=[^&]*", r"\1", p)
    p = re.sub(r"[?&]+$", "", p)
    p = re.sub(r"&&+", "&", p).replace("?&", "?")
    p = re.sub(r"([?&])(klient|watki|p|plik|sciezka|path|src)=[^&]*", r"\1\2=<x>", p)
    return p


def _lista_ekranow(pg, root: Path, meta: dict) -> list[tuple[str, str]]:
    import klik_panelu as K
    lista, z_podagentami = K.trasy(pg, root)
    film = K.film(root, f"front-{int(time.time())}")
    wymagane = [("#/", "spotkanie")] + [(t, "") for t in lista]
    wymagane += [(K.ROZMOWA, "menu"), ("#/nowa", "model"), ("#/nowa", "Do"), ("#/nowa", "tekst"),
                 ("#/nowa", "załącznik"), (K.ROZMOWA, "licznik")]
    if "#/o/s:gpu" in lista:
        wymagane.append(("#/o/s:gpu", "Reaktor"))
    wymagane += [(trasa, "podagenci") for trasa in z_podagentami]
    wymagane += [("#/mozg", "notatka"), ("#/aktualizacje", "odpowiedź")]
    wymagane += [(f"#/r/{meta['wid']}", "")]
    wymagane += [(film, f"edytor:{i}") for i in range(5)]
    dodatkowe = [(f"#/r/{wid}", "") for wid in meta.get("extra_ids", [])]
    # 62 ekrany: wszystkie wymagane (obchod + długa rozmowa + edytor), dopełnione dodatkowymi wątkami.
    if len(wymagane) < 62:
        wymagane += dodatkowe[:62 - len(wymagane)]
    if len(wymagane) < 62:
        raise RuntimeError(f"brak ekranów do 62: {len(wymagane)} (dodatkowych wątków {len(dodatkowe)})")
    return wymagane[:62]


def _otworz(pg, trasa: str, stan: str) -> None:
    import klik_panelu as K
    if stan == "spotkanie":
        pg.evaluate("h => { location.hash = h }", "#/")
        try:
            pg.wait_for_selector(".j-poz .j-poz-pomin", timeout=5000)
        except Exception:  # noqa: BLE001 - instalacja z pominiętym pierwszym spotkaniem
            pass
        pomin = pg.locator(".j-poz .j-poz-pomin")
        if pomin.count():
            pomin.first.click()
            pg.wait_for_timeout(500)
        return
    K.otworz(pg, trasa, stan)


def _zbierz_ekran(pg, root: Path, wynik: Path, meta: dict, chrome: str) -> dict:
    from playwright.sync_api import sync_playwright
    import klik_panelu as K

    os.environ.setdefault("PANEL", PANEL + "/jarvo")
    ekrany_wynik = []
    with sync_playwright() as p:
        browser = p.chromium.launch(executable_path=chrome, headless=True, args=["--no-sandbox", "--disable-dev-shm-usage"])
        ctx = browser.new_context(viewport={"width": 1366, "height": 900}, locale="pl-PL", color_scheme="dark")
        ctx.add_init_script(K.START)
        pg = ctx.new_page()
        pg.set_default_timeout(8000)
        bledy, zadania, odpowiedzi = [], [], []
        pg.on("pageerror", lambda e: bledy.append("JS " + str(e)[:300]))
        pg.on("console", lambda m: m.type == "error" and bledy.append("konsola " + m.text[:300]))
        def zapisz_odp(r):
            if not r.url.startswith(("http://", "https://")):
                return
            odpowiedzi.append({"m": r.request.method, "p": _normalizuj_sciezke(r.url.partition("://")[2].partition("/")[2]),
                               "s": r.status})
            if r.status >= 500:
                bledy.append(f"HTTP {r.status} {r.request.method} {r.url}")
        def zapisz_zad(r):
            if r.url.startswith(("http://", "https://")):
                zadania.append({"m": r.method,
                                "p": _normalizuj_sciezke(r.url.partition("://")[2].partition("/")[2])})
        pg.on("response", zapisz_odp)
        pg.on("request", zapisz_zad)
        os.environ["OBCHOD_FFMPEG"] = _znajdz_ffmpeg(root)
        ostatni = None
        for proba in range(3):
            try:
                pg.goto(PANEL + "/jarvo#/", timeout=60000)
                pg.wait_for_selector(".j-uklad, .j-poz-pomin", timeout=30000)
                pomin = pg.locator(".j-poz .j-poz-pomin")
                if pomin.count():
                    pomin.first.click()
                pg.wait_for_selector(".j-uklad", timeout=30000)
                ostatni = None
                break
            except Exception as e:  # noqa: BLE001 - wolny start ukrytego dashboardu
                ostatni = e
                if proba < 2:
                    pg.wait_for_timeout(3000)
        if ostatni is not None:
            try:
                pg.screenshot(path=str(wynik / "start-blad.jpg"), quality=75)
                tekst = pg.locator("body").inner_text()[:500]
            except Exception:  # noqa: BLE001
                tekst = ""
            raise RuntimeError(f"start panelu: {ostatni}; url={pg.url}; tekst={tekst!r}")
        dluga = _pomiar_dlugiej(pg, meta)
        ekrany = _lista_ekranow(pg, root, meta)
        for nr, (trasa, stan) in enumerate(ekrany):
            nazwa = stan or trasa
            zrzut = f"{nr:02d}-{re.sub(r'[^A-Za-z0-9_.-]+', '_', nazwa)[:60]}.jpg"
            bledy.clear()
            wpis = {"nr": nr, "trasa": _normalizuj_trase(trasa, root), "stan": stan, "zrzut": zrzut, "bledy": []}
            try:
                if nr:
                    pg.keyboard.press("Escape")
                    if stan.startswith("edytor:"):
                        _otworz(pg, K.ROZMOWA, "")
                        pg.wait_for_timeout(300)
                    else:
                        pg.goto(PANEL + "/jarvo" + trasa, wait_until="domcontentloaded", timeout=30000)
                        pg.wait_for_selector(".j-uklad", timeout=15000)
                        pg.wait_for_timeout(150)
                _otworz(pg, trasa, stan)
                if stan == "" and trasa.startswith("#/r/"):
                    pg.wait_for_selector("[data-kompozytor]", timeout=15000)
                pg.wait_for_timeout(450)
                pg.screenshot(path=str(wynik / zrzut), quality=75)
                tekst = pg.evaluate("() => document.body.innerText")
                widok = pg.evaluate("""() => ({tekst: document.body.innerText.length,
                  nadmiar: document.scrollingElement.scrollWidth - innerWidth,
                  arkusze: [...document.styleSheets].filter(s => s.href && s.href.includes('/app-')).length})""")
                wpis.update(tekst=_normalizuj_tekst(tekst, root)[:20000], widok=widok, bledy=list(bledy))
                if widok["nadmiar"] > 2:
                    wpis["bledy"].append(f"przelewanie w bok: {widok['nadmiar']}")
            except Exception as e:  # noqa: BLE001
                wpis["bledy"].append("wyjątek: " + str(e).splitlines()[0][:240])
                try:
                    pg.screenshot(path=str(wynik / zrzut), quality=75)
                except Exception:
                    pass
            ekrany_wynik.append(wpis)
        # scenariusze: wiadomość, dopisek, strumień, stop, zgoda, wgranie pliku, edytor
        token = token_sesji(PANEL)
        scenariusze = {}
        try:
            scenariusze = _scenariusze(pg, root, wynik, meta, token)
        except Exception as e:  # noqa: BLE001
            scenariusze = {"blad": str(e)[:500]}
            try:
                pg.screenshot(path=str(wynik / "scenariusze-blad.jpg"), quality=75)
            except Exception:
                pass
        ctx.close()
        browser.close()
    return {"ekrany": ekrany_wynik, "scenariusze": scenariusze,
            "zadania": zadania, "odpowiedzi": odpowiedzi, "bledy": bledy,
            "dluga_rozmowa_ms": dluga}


def _pomiar_dlugiej(pg, meta: dict) -> float:
    import statistics
    czasy = []
    przeczytane = []
    def _przeczytane(r):
        if r.request.method == "POST" and "/rozmowy/" in r.url and r.url.endswith("/przeczytane"):
            przeczytane.append(r)
    pg.on("response", _przeczytane)
    for proba in range(3):
        przeczytane.clear()
        pg.goto("about:blank")
        t0 = time.perf_counter()
        pg.goto(PANEL + "/jarvo#/r/" + meta["wid"], wait_until="domcontentloaded", timeout=60000)
        pg.wait_for_selector(".j-msg", timeout=120000)
        czasy.append((time.perf_counter() - t0) * 1000.0)
        if proba == 0:
            koniec = time.monotonic() + 3.0
            while not przeczytane and time.monotonic() < koniec:
                pg.wait_for_timeout(50)
    return round(statistics.median(czasy), 1)


def _zgodny_z_prompt_id(korzen: Path) -> None:
    """Hermes 1.0.8 wysyła zgody kanoniczne z `prompt_id`; stary panel c69cbc2b czyta `request_id`."""
    for p in korzen.rglob("przebiegi.py"):
        tekst = p.read_text(encoding="utf-8")
        if 'prompt_id' in tekst:
            continue
        nowy = tekst.replace('ev.get("request_id")', '(ev.get("request_id") or ev.get("prompt_id"))')
        nowy = nowy.replace('a.get("request_id")', '(a.get("request_id") or a.get("prompt_id"))')
        if nowy != tekst:
            p.write_text(nowy, encoding="utf-8")


def _scenariusze(pg, root: Path, wynik: Path, meta: dict, token: str) -> dict:
    import klik_panelu as K
    out = {}

    def nowy_watek() -> str:
        pg.evaluate("h => { location.hash = h }", "#/nowa")
        pg.wait_for_selector("[data-kompozytor]", timeout=15000)
        pg.wait_for_timeout(300)
        return ""

    def wyslij(tekst: str) -> float:
        pole = pg.locator(K.POLE).first
        pole.fill(tekst)
        t0 = time.perf_counter()
        pole.press("Enter")
        return t0

    def czekaj_tekst(fragment: str, czas: float = 90.0) -> None:
        koniec = time.monotonic() + czas
        while time.monotonic() < koniec:
            if fragment in pg.locator("body").inner_text():
                return
            pg.wait_for_timeout(100)
        raise RuntimeError(f"brak tekstu {fragment!r} na ekranie")

    # 1. wiadomość + strumień + pierwszy krok odpowiedzi
    nowy_watek()
    t0 = wyslij("Test wiadomości [wolno:2]")
    pierwszy = None
    koniec = time.monotonic() + 60
    while time.monotonic() < koniec:
        if pg.locator(".j-msg-ag").count():
            pierwszy = (time.perf_counter() - t0) * 1000
            break
        pg.wait_for_timeout(50)
    musi(pierwszy is not None, "brak pierwszego kroku odpowiedzi")
    czekaj_tekst("Atrapa (atrapa): Test wiadomości", 60)
    out["wiadomosc"] = {"pierwszy_krok_ms": round(pierwszy, 1),
                        "ekran": _normalizuj_tekst(pg.locator("body").inner_text())[:6000]}

    # 2. dopisek w trakcie (nowy wątek, wolny strumień, dopisek)
    nowy_watek()
    wyslij("Pierwsza [wolno:6]")
    pg.wait_for_selector(".j-zywo", timeout=15000)
    pole = pg.locator(K.POLE).first
    pole.fill("Dopisek w trakcie")
    pole.press("Enter")
    pg.wait_for_timeout(1000)
    czekaj_tekst("Dopisek w trakcie", 30)
    out["dopisek"] = {"ok": True, "ekran": _normalizuj_tekst(pg.locator("body").inner_text())[:3000]}

    # 3. stop
    nowy_watek()
    wyslij("Do zatrzymania [wolno:20]")
    pg.wait_for_selector(".j-zywo .j-btn", timeout=15000)
    pg.locator(".j-zywo .j-btn").first.click()
    koniec = time.monotonic() + 30
    while time.monotonic() < koniec:
        if "Zatrzymane" in pg.locator("body").inner_text() or not pg.locator(".j-zywo").count():
            break
        pg.wait_for_timeout(200)
    pg.wait_for_timeout(500)
    out["stop"] = {"ok": True, "ekran": _normalizuj_tekst(pg.locator("body").inner_text())[:3000]}

    # 4. zgoda (terminal w trybie manual)
    nowy_watek()
    zgoda_dbg = []
    def _zgoda_req(r):
        if r.method == "POST" and "/zgoda" in r.url:
            zgoda_dbg.append({"post": (r.post_data or "")[:500]})
    def _zgoda_resp(r):
        if r.request.method == "POST" and "/zgoda" in r.url:
            zgoda_dbg.append({"status": r.status})
    pg.on("request", _zgoda_req)
    pg.on("response", _zgoda_resp)
    wyslij('[narzedzie:terminal {"command": "python3 -c \\"print(1)\\""}]')
    try:
        pg.wait_for_selector(".j-zgoda:not(.is-wygasla)", timeout=45000)
        karta = pg.locator(".j-zgoda:not(.is-wygasla)").first
        przyciski = karta.locator(".j-zgoda-b .j-btn").all_inner_texts()
        karta.locator(".j-zgoda-b .j-btn").filter(has_text="Odmów").first.click()
        pg.wait_for_selector(".j-zgoda:not(.is-wygasla)", state="detached", timeout=15000)
        out["zgoda"] = {"ok": True, "przyciski": przyciski, "debug": zgoda_dbg,
                        "ekran": _normalizuj_tekst(pg.locator("body").inner_text())[:3000]}
    except Exception as e:  # noqa: BLE001
        out["zgoda"] = {"ok": False, "blad": str(e)[:300], "przyciski": [], "debug": zgoda_dbg,
                        "ekran": _normalizuj_tekst(pg.locator("body").inner_text())[:3000]}

    # 5. wgranie pliku
    nowy_watek()
    plik = wynik / "proba-upload.txt"
    plik_tresc = "Załącznik testowy Jarvo.\n"
    plik.write_text(plik_tresc, encoding="utf-8")
    pole_plik = pg.locator(".j-komp input[type=file]").first
    pole_plik.set_input_files(str(plik))
    pg.wait_for_selector(".j-zal-p", timeout=10000)
    out["upload"] = {"ok": True, "chipy": pg.locator(".j-zal-p .j-zal-n").all_inner_texts(),
                     "ekran": _normalizuj_tekst(pg.locator("body").inner_text())[:2500]}

    # 6. edytor (otwarcie klipu i zakładki)
    ffmpeg = _znajdz_ffmpeg(root)
    os.environ["OBCHOD_FFMPEG"] = ffmpeg
    film_url = K.film(root, f"front-scenariusz-{int(time.time())}")
    pg.evaluate("h => { location.hash = h }", K.ROZMOWA)
    pg.wait_for_timeout(200)
    pg.goto(PANEL + "/jarvo" + film_url, timeout=30000)
    pg.locator(".thq-ed .thq-ed-item.is-clip").first.wait_for(timeout=20000)
    pg.screenshot(path=str(wynik / "edytor.jpg"), quality=75)
    zakladki = pg.locator(".thq-ed-tabs button,.thq-ed-nav:not(.is-ctx) button").all_inner_texts()
    out["edytor"] = {"ok": True, "zakladki": zakladki,
                     "ekran": _normalizuj_tekst(pg.locator("body").inner_text())[:3000]}
    return out


def front(korzen: Path, etykieta: str, wyniki: Path, dane: Path) -> None:
    wyniki.mkdir(parents=True, exist_ok=True)
    zrzuty = wyniki / "zrzuty"
    zrzuty.mkdir(parents=True, exist_ok=True)
    inst = _instalacja(korzen)
    meta = json.loads((dane.parent / "dane-meta.json").read_text(encoding="utf-8"))
    # Instalator zostawił uruchomiony serwis i otwarte state.db; zatrzymujemy przed podmianą danych.
    inst.jarvo_cmd("down", czas=120)
    _skopiuj_dane(dane, korzen)
    os.environ["JARVO_KNOWLEDGE_DIR"] = str((dane / "jarvo" / "knowledge").resolve())
    # atrapa i model profilu jarvo
    port = wolny_port()
    atrapa = _atrapa(port, wyniki / "atrapa")
    try:
        base_url = f"http://127.0.0.1:{port}/p/jarvo/v1"
        _hermes_config(inst, "model.provider", "custom")
        _hermes_config(inst, "model.base_url", base_url)
        _hermes_config(inst, "model.default", "atrapa")
        inst.scal_config(inst.u.dane / "profiles" / "jarvo" / "config.yaml", {"approvals": {"mode": "manual"}})
        if etykieta == "python":
            _zgodny_z_prompt_id(korzen)
        r = inst.jarvo_cmd("up", czas=300)
        musi(r.kod == 0, f"jarvo up: kod {r.kod}: {r.err[-500:]}")
        _czekaj_panel(180)
        token = token_sesji(PANEL)
        # pewność, że to nasz panel i nasze dane
        st, body = zadanie("GET", P + "/app", token)
        musi(st == 200 and isinstance(body, dict), f"GET /app: {st} {str(body)[:300]}")
        chrome = _znajdz_chrome(korzen)
        wynik = _zbierz_ekran(None, korzen, zrzuty, meta, chrome)
        wynik["etykieta"] = etykieta
        wynik["wersja"] = (korzen / "program" / "app" / "current").resolve().name if (korzen / "program" / "app" / "current").exists() else ""
        wynik["ekrany_ile"] = len(wynik["ekrany"])
        wynik["meta"] = meta
        json_zapis(wyniki / "wynik.json", wynik)
        print(json.dumps({"etykieta": etykieta, "ekrany": len(wynik["ekrany"]),
                          "bledy": sum(len(e["bledy"]) for e in wynik["ekrany"]),
                          "scenariusze": list(wynik["scenariusze"])}, ensure_ascii=False))
    finally:
        try:
            inst.jarvo_cmd("down", czas=180)
        except Exception:
            pass
        if atrapa.poll() is None:
            atrapa.terminate()
            try:
                atrapa.wait(timeout=10)
            except subprocess.TimeoutExpired:
                atrapa.kill()


def porownaj(katalog_py: Path, katalog_rs: Path, wyniki: Path) -> None:
    py = json.loads((katalog_py / "wynik.json").read_text(encoding="utf-8"))
    rs = json.loads((katalog_rs / "wynik.json").read_text(encoding="utf-8"))
    raport = {"ekrany_py": len(py["ekrany"]), "ekrany_rs": len(rs["ekrany"]), "problemy": []}
    if len(py["ekrany"]) != len(rs["ekrany"]):
        raport["problemy"].append(f"inna liczba ekranów: {len(py['ekrany'])} / {len(rs['ekrany'])}")
    if len(py["ekrany"]) < 62:
        raport["problemy"].append(f"ekranów mniej niż 62: {len(py['ekrany'])}")
    for etykieta, w in (("python", py), ("rust", rs)):
        for e in w["ekrany"]:
            if e["bledy"]:
                raport["problemy"].append(f"{etykieta} ekran {e['nr']} {e['trasa']} {e['stan']}: {e['bledy'][:3]}")
        if w.get("bledy"):
            raport["problemy"].append(f"{etykieta} błędy strony: {w['bledy'][:5]}")
        for s, d in (w.get("scenariusze") or {}).items():
            if isinstance(d, dict) and d.get("ok") is False:
                raport["problemy"].append(f"{etykieta} scenariusz {s}: {d.get('blad')}")
        if "blad" in (w.get("scenariusze") or {}):
            raport["problemy"].append(f"{etykieta} scenariusze: {w['scenariusze']['blad']}")
    for a, b in zip(py["ekrany"], rs["ekrany"]):
        if a["trasa"] != b["trasa"] or a["stan"] != b["stan"]:
            raport["problemy"].append(f"kolejność ekranów: {a['trasa']} vs {b['trasa']}")
            continue
        if a.get("tekst") != b.get("tekst"):
            pa, pb = a.get("tekst", ""), b.get("tekst", "")
            poz = next((i for i, (x, y) in enumerate(zip(pa, pb)) if x != y), min(len(pa), len(pb)))
            raport["problemy"].append(f"treść ekranu {a['nr']} {a['trasa']} {a['stan']} różni się od {poz}: "
                                      f"{pa[max(0, poz-60):poz+120]!r} vs {pb[max(0, poz-60):poz+120]!r}")
    # żądania i odpowiedzi: porównaj zbiory (kolejność może się różnić przez równoległe fetch)
    def zbiór(w):
        return sorted({(x["m"], x["p"]) for x in w.get("zadania", [])})
    if zbiór(py) != zbiór(rs):
        tylko_py = [x for x in zbiór(py) if x not in zbiór(rs)]
        tylko_rs = [x for x in zbiór(rs) if x not in zbiór(py)]
        raport["problemy"].append(f"różne żądania: tylko python {tylko_py[:8]}, tylko rust {tylko_rs[:8]}")
    # czasy: Rust nigdy wolniej (mediana z pierwszego kroku)
    pp = py.get("scenariusze", {}).get("wiadomosc", {}).get("pierwszy_krok_ms")
    rp = rs.get("scenariusze", {}).get("wiadomosc", {}).get("pierwszy_krok_ms")
    raport["pierwszy_krok_ms"] = {"python": pp, "rust": rp}
    if pp is not None and rp is not None and rp > pp:
        raport["problemy"].append(f"pierwszy krok odpowiedzi Rust wolniejszy: {rp} ms > {pp} ms")
    # długość otwarcia długiej rozmowy mierzymy w osobnym kroku w wynikach
    otw = {"python": py.get("dluga_rozmowa_ms"), "rust": rs.get("dluga_rozmowa_ms")}
    raport["dluga_rozmowa_ms"] = otw
    if otw["python"] is not None and otw["rust"] is not None and otw["rust"] > otw["python"]:
        raport["problemy"].append(f"otwarcie długiej rozmowy Rust wolniejsze: {otw['rust']} > {otw['python']}")
    raport["ok"] = not raport["problemy"]
    json_zapis(wyniki / "porownanie.json", raport)
    print(json.dumps(raport, ensure_ascii=False, indent=1))
    if raport["problemy"]:
        raise SystemExit(1)


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    pod = ap.add_subparsers(dest="cmd", required=True)
    d = pod.add_parser("dane")
    d.add_argument("--wyjscie", required=True)
    f = pod.add_parser("front")
    f.add_argument("--korzen", required=True)
    f.add_argument("--etykieta", required=True, choices=("python", "rust"))
    f.add_argument("--wyniki", required=True)
    f.add_argument("--dane", required=True)
    p = pod.add_parser("porownaj")
    p.add_argument("--python", required=True)
    p.add_argument("--rust", required=True)
    p.add_argument("--wyniki", required=True)
    a = ap.parse_args(argv)
    if a.cmd == "dane":
        zbuduj_dane(Path(a.wyjscie))
    elif a.cmd == "front":
        front(Path(a.korzen), a.etykieta, Path(a.wyniki), Path(a.dane))
    elif a.cmd == "porownaj":
        porownaj(Path(a.python), Path(a.rust), Path(a.wyniki))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
