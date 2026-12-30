"""Rozmowa próbna (hq/plugin/proba.py, trasy_rozmow.py, wiedza/plugin/proba.py): znacznik, usunięcie ze wszystkimi
śladami jednej próby i niczym więcej, przerwane usunięcie, które kończy następne kliknięcie, oraz granice agenta w próbie.

Prawdziwy silnik, trasy, bazy SQLite i pliki. Brama to atrapa z usuwaniem jak Hermes 1.0.8 (podagenci giną z rodzicem,
sesje po kompresji zostają bez rodzica, trwająca tura = 409). Kanban: z `JARVO_TEST_HERMES=<katalog Hermesa>` te same
testy idą na prawdziwym `hermes_cli.kanban_db`, bez niego na jego odpowiedniku z tym samym układem plików."""
from __future__ import annotations

import contextlib
import json
import os
import re
import secrets
import socket
import sqlite3
import sys
import threading
import time
import types
from pathlib import Path

import pytest

pytest.importorskip("fastapi")
httpx = pytest.importorskip("httpx")

import atrapa_bramy  # noqa: E402
import test_silnik_rozmow as T  # noqa: E402
from conftest import load_script  # noqa: E402

M, P = T.M, T.P
PROBA = M.rozmowy.proba
HERMES = os.environ.get("JARVO_TEST_HERMES", "")
DZIEN = 86400.0


# ----------------------------------------------------------------------------------------------- świat

class Brama(atrapa_bramy.AtrapaBramy):
    """`GET` i `DELETE /api/sessions` Hermesa 1.0.8. `odmawia`: {sesja: ile razy} (błąd 500)."""

    def __init__(self, *a, **kw):
        super().__init__(*a, **kw)
        self.odmawia: dict[str, int] = {}
        self.usuniete: list[tuple[str, str]] = []

    async def obsluz(self, request):
        m = re.fullmatch(r"/p/([a-z0-9-]+)/api/sessions(?:/([^/]+))?", request.url.path)
        if not m or request.method not in ("GET", "DELETE"):
            return await super().obsluz(request)
        if self.niedostepna:
            raise httpx.ConnectError("brama wyłączona", request=request)
        assert request.headers["authorization"] == f"Bearer {self.klucze[m[1]]}"
        q = dict(request.url.params)

        async def _r():
            return self._lista(m[1], q) if request.method == "GET" else self._usun(m[1], m[2])
        status, odp = await self._na_atrapie(_r())
        return httpx.Response(status, json=odp)

    def _lista(self, agent, q):
        assert q["include_children"] == "true"
        with contextlib.closing(sqlite3.connect(self.state_db(agent))) as c:
            c.row_factory = sqlite3.Row
            w = [dict(r) for r in c.execute(
                "SELECT s.id, s.source, s.parent_session_id, s.started_at, s.pinned, "
                "COALESCE((SELECT max(timestamp) FROM messages WHERE session_id = s.id), s.started_at) AS last_active, "
                "substr((SELECT content FROM messages WHERE session_id = s.id AND role = 'user' ORDER BY id LIMIT 1), 1, 60) "
                "AS preview FROM sessions s ORDER BY last_active DESC, s.id")]
        limit, od = int(q["limit"]), int(q["offset"])
        strona = w[od:od + limit]
        dane = strona + [x for x in w if x["pinned"] and x not in strona]      # przypięte wracają na każdej stronie
        return 200, {"data": dane, "has_more": sum(not x["pinned"] for x in dane) >= limit}

    def _usun(self, agent, sid):
        if not self.sesja(agent, sid):
            return 404, {"error": {"code": "session_not_found", "message": sid}}
        if self.odmawia.get(sid):
            self.odmawia[sid] -= 1
            return 500, {"error": {"code": "", "message": "session_busy"}}
        with contextlib.closing(sqlite3.connect(self.state_db(agent), timeout=5)) as c:
            ids, nowe = [sid], [sid]
            while nowe:
                nowe = [r[0] for r in c.execute(
                    f"SELECT id FROM sessions WHERE parent_session_id IN ({','.join('?' * len(nowe))}) AND "
                    "json_extract(model_config, '$._delegate_from') IS NOT NULL", nowe)]
                ids += nowe
            znaki = ",".join("?" * len(ids))
            if c.execute(f"SELECT 1 FROM session_turn_leases WHERE conversation_id IN ({znaki}) AND expires_at > ?",
                         (*ids, time.time())).fetchone():
                return 409, {"error": {"code": "session_active_turn", "message": sid}}
            c.execute(f"UPDATE sessions SET parent_session_id = NULL WHERE parent_session_id IN ({znaki})", ids)
            c.execute(f"DELETE FROM messages WHERE session_id IN ({znaki})", ids)
            c.execute(f"DELETE FROM sessions WHERE id IN ({znaki})", ids)
            c.commit()
        self.usuniete += [(agent, x) for x in ids]
        return 200, {"deleted": True, "id": sid}

    def zaloz(self, agent, sid, *, rodzic=None, podagent=False, zrodlo="api_server", tekst="praca", kiedy=None,
              przypieta=False):
        kiedy = kiedy or time.time()
        self._zapisz(agent, "INSERT INTO sessions (id, source, parent_session_id, model_config, started_at, "
                     "last_activity_at, pinned) VALUES (?, ?, ?, ?, ?, ?, ?)",
                     (sid, zrodlo, rodzic, json.dumps({"_delegate_from": rodzic} if podagent else {}), kiedy, kiedy,
                      int(przypieta)))
        self._wiersz(agent, sid, "user", tekst, timestamp=kiedy)
        return sid

    def sesje_profilu(self, agent) -> set[str]:
        with contextlib.closing(sqlite3.connect(self.state_db(agent))) as c:
            return {r[0] for r in c.execute("SELECT id FROM sessions")}


SCHEMAT_KART = """
CREATE TABLE IF NOT EXISTS tasks (id TEXT PRIMARY KEY, title TEXT NOT NULL, assignee TEXT, status TEXT NOT NULL,
  created_at INTEGER, started_at INTEGER, completed_at INTEGER, workspace_kind TEXT, workspace_path TEXT, session_id TEXT);
CREATE TABLE IF NOT EXISTS task_runs (id INTEGER PRIMARY KEY, task_id TEXT, profile TEXT, status TEXT, started_at INTEGER,
  metadata TEXT);
CREATE TABLE IF NOT EXISTS task_attachments (id INTEGER PRIMARY KEY, task_id TEXT, filename TEXT, stored_path TEXT,
  created_at INTEGER);
"""


def _odpowiednik_hermesa(home: Path):
    """`hermes_cli.kanban_db`: te same nazwy, tablice i katalogi, archiwum przed trwałym usunięciem."""
    kb, polaczenia = types.ModuleType("hermes_cli.kanban_db"), types.ModuleType("hermes_cli.kanban_db_connect")
    kb.dom = home

    def miejsce(board, *cz):
        return (kb.dom / "kanban" if board in (None, "default") else kb.dom / "kanban" / "boards" / board).joinpath(*cz)

    kb.kanban_db_path = lambda board=None: (kb.dom if board in (None, "default") else miejsce(board)) / "kanban.db"
    kb.task_attachments_dir = lambda karta, board=None: miejsce(board, "attachments", karta)
    kb.workspaces_root = lambda board=None: miejsce(board, "workspaces")
    kb.worker_log_path = lambda karta, *, board=None: miejsce(board, "logs", f"{karta}.log")

    def archive_task(conn, karta):
        return conn.execute("UPDATE tasks SET status = 'archived' WHERE id = ? AND status != 'archived'", (karta,)).rowcount == 1

    def delete_archived_task(conn, karta):
        jest = conn.execute("DELETE FROM tasks WHERE id = ? AND status = 'archived'", (karta,)).rowcount == 1
        if jest:
            conn.execute("DELETE FROM task_runs WHERE task_id = ?", (karta,))
        return jest

    @contextlib.contextmanager
    def connect_closing(db_path=None, *, board=None):
        conn = sqlite3.connect(kb.kanban_db_path(board), isolation_level=None)
        conn.row_factory = sqlite3.Row
        conn.executescript(SCHEMAT_KART)
        try:
            yield conn
        finally:
            conn.close()

    @contextlib.contextmanager
    def write_txn(conn):
        conn.execute("BEGIN IMMEDIATE")
        yield
        conn.execute("COMMIT")

    kb.archive_task, kb.delete_archived_task = archive_task, delete_archived_task
    polaczenia.connect_closing, polaczenia.write_txn = connect_closing, write_txn
    pakiet = types.ModuleType("hermes_cli")
    pakiet.__path__ = []
    pakiet.kanban_db, pakiet.kanban_db_connect = kb, polaczenia
    return {"hermes_cli": pakiet, "hermes_cli.kanban_db": kb, "hermes_cli.kanban_db_connect": polaczenia}


@pytest.fixture
def swiat(tmp_path, monkeypatch):
    monkeypatch.setattr(atrapa_bramy, "AtrapaBramy", Brama)
    monkeypatch.setattr(PROBA, "ODSTEP", 0.05)
    monkeypatch.setattr(PROBA, "CZEKAJ_NA_TURY", 3.0)
    monkeypatch.setattr(PROBA, "CZAS", 4.0)
    home = tmp_path / "data"
    monkeypatch.setenv("HERMES_HOME", str(home))
    if HERMES:
        monkeypatch.syspath_prepend(HERMES)
    else:
        for nazwa, modul in _odpowiednik_hermesa(home).items():
            monkeypatch.setitem(sys.modules, nazwa, modul)
    s = T.Swiat(tmp_path)
    korzenie = M.hq_core.Roots
    monkeypatch.setattr(M.hq_core, "Roots", lambda: korzenie(jarvo_dir=s.jarvo))
    yield s
    s.zamknij()


def karta(swiat, tytul, sesja, *, tablica="default", profil="test-e2e-b", stan="ready", praca=None) -> str:
    """Karta z załącznikiem, katalogiem roboczym, dziennikiem i jednym przebiegiem."""
    kb, polaczenie, tx = PROBA._hermes()
    if HERMES:
        from hermes_cli.kanban_db_boards import create_board
        kb.init_db(board=tablica) if tablica == "default" else create_board(tablica)
    else:
        kb.kanban_db_path(tablica).parent.mkdir(parents=True, exist_ok=True)
    with polaczenie(board=tablica) as conn:
        if HERMES:
            kid = kb.create_task(conn, title=tytul, assignee=profil, session_id=sesja, board=tablica)
            with tx(conn):
                conn.execute("UPDATE tasks SET status = ?, workspace_kind = 'scratch', workspace_path = ? WHERE id = ?",
                             (stan, str(praca) if praca else None, kid))
                conn.execute("INSERT INTO task_runs (task_id, profile, status, started_at) VALUES (?, ?, 'done', ?)",
                             (kid, profil, int(time.time())))
                conn.execute("INSERT INTO task_attachments (task_id, filename, stored_path, created_at) VALUES (?, 'a', 'a', 1)",
                             (kid,))
        else:
            kid = "t_" + secrets.token_hex(4)
            conn.execute("INSERT INTO tasks (id, title, assignee, status, session_id, workspace_path) VALUES (?, ?, ?, ?, ?, ?)",
                         (kid, tytul, profil, stan, sesja, str(praca) if praca else None))
            conn.execute("INSERT INTO task_runs (task_id, profile, status) VALUES (?, ?, 'done')", (kid, profil))
            conn.execute("INSERT INTO task_attachments (task_id, filename) VALUES (?, 'a')", (kid,))
    for plik in (kb.task_attachments_dir(kid, tablica) / "a.txt", kb.workspaces_root(tablica) / kid / "out" / "r.md",
                 kb.worker_log_path(kid, board=tablica)):
        plik.parent.mkdir(parents=True, exist_ok=True)
        plik.write_text(kid, encoding="utf-8")
    return kid


def pracownik(swiat, kid, sid, **kw):
    return swiat.brama.zaloz("test-e2e-b", sid, zrodlo="kanban", tekst=f"work kanban task {kid}", **kw)


def rozmowa(swiat, tekst="@teste2ea ala", *, proba=True, **wiad) -> tuple[str, str]:
    r = swiat.k.post(f"{P}/rozmowy", json={"proba": proba, "wiadomosc": {"tekst": tekst, "klucz": secrets.token_hex(6), **wiad}})
    assert r.status_code == 201, r.text
    return r.json()["watek"]["id"], r.json()["przebiegi"][0]["id"]


def gotowa(swiat, tekst="@teste2ea ala", **kw) -> str:
    wid, pid = rozmowa(swiat, tekst, **kw)
    swiat.do_stanu(pid, "gotowe")
    return wid


def usun(swiat, wid, praca="zatrzymaj"):
    return swiat.k.delete(f"{P}/rozmowy/{wid}", params={"praca": praca} if praca else {})


def lista(swiat, filtr="rozmowy") -> dict[str, dict]:
    return {w["id"]: w for w in swiat.k.get(f"{P}/rozmowy", params={"filtr": filtr}).json()["watki"]}


def slady_w_bazie(swiat, *szukane) -> list[str]:
    """Tabele rozmowy.db, w których dalej stoi któryś z napisów."""
    out = []
    with contextlib.closing(sqlite3.connect(swiat.sil.sciezka_db)) as c:
        for (t,) in c.execute("SELECT name FROM sqlite_master WHERE type = 'table'").fetchall():
            tresc = json.dumps([list(map(str, r)) for r in c.execute(f"SELECT * FROM {t}")], ensure_ascii=False)
            out += [f"{t}: {s}" for s in szukane if s in tresc]
    return out


def karty_na_tablicy(swiat) -> set[str]:
    out = set()
    for _t, baza in PROBA.tablice(swiat.home):
        with contextlib.closing(sqlite3.connect(baza)) as c:
            out |= {r[0] for r in c.execute("SELECT id FROM tasks")} | {r[0] for r in c.execute("SELECT task_id FROM task_attachments")}
    return out


def pliki(korzen: Path) -> dict[str, bytes]:
    """Pliki poza bazami (te zmieniają bajty bez zmiany treści)."""
    return {str(p.relative_to(korzen)): p.read_bytes() for p in korzen.rglob("*")
            if p.is_file() and ".db" not in p.name and p.name != "praca.json"}


# ----------------------------------------------------------------------------------------------- znacznik

def test_proba_ma_znacznik_od_poczatku_a_zwykla_rozmowa_bez_zmian(swiat):
    wid = gotowa(swiat)
    zwykla = swiat.nowy("@teste2ea zwykła")["watek"]
    assert re.fullmatch(r"wp_[0-9a-f]{21}", wid) and re.fullmatch(r"w_[0-9a-f]{21}", zwykla["id"])
    assert "proba" not in zwykla
    na_liscie = lista(swiat)
    assert na_liscie[wid]["proba"] is True and "proba" not in na_liscie[zwykla["id"]]
    assert swiat.k.get(f"{P}/rozmowy/{wid}").json()["watek"]["proba"] is True
    # każda zmiana ze strumienia zastępuje wiersz listy w panelu, więc każda niesie znacznik
    zmiany = [d["watek"] for _t, d in swiat.ramki("watek.zmiana") if d["watek"]["id"] == wid]
    assert zmiany and all(w.get("proba") is True for w in zmiany)
    assert swiat.brama.runs("test-e2e-a")[0]["cialo"]["session_id"] == f"jarvo_{wid}_test-e2e-a"
    for metoda, reszta in (("GET", ""), ("GET", "/os"), ("GET", "/eksport")):
        assert swiat.k.request(metoda, f"{P}/rozmowy/{wid}{reszta}").status_code == 200, reszta


def test_proba_nie_wraca_w_zachetach_ani_w_czeka_na_ciebie(tmp_path):
    db = M.rozmowy.Rozmowy(tmp_path / "r.db")
    db.migruj()
    for probna in (True, False):
        w = db.utworz_watek(tytul="x", probna=probna, at=1000.0)
        for stan in ("gotowe", "czeka_na_zgode"):
            db.dodaj_przebieg(watek_id=w["id"], agent="jarvo", stan=stan, lancuch_id="x", lancuch_zrodlo="budzenie")
    assert db.watki_z_odpowiedzia(przed=time.time(), ile=5) == 1
    assert [x["watek"][:2] for x in db.czeka_na_wlasciciela()] == ["w_"]
    db.zamknij()


# ----------------------------------------------------------------------------------------------- usunięcie

def _pelna_proba(swiat):
    """Próba ze wszystkim, co może z niej powstać, i sąsiedzi, którzy mają zostać co do bajtu."""
    inbox = swiat.jarvo / "inbox"
    inbox.mkdir()
    for nazwa in ("probny.pdf", "wspolny.pdf", "dawny.pdf"):
        (inbox / nazwa).write_bytes(nazwa.encode())
    os.utime(inbox / "dawny.pdf", (time.time() - 9 * DZIEN,) * 2)
    obraz = {"nazwa": "foto.png", "dane": "data:image/png;base64," + T.base64.b64encode(T.PNG).decode()}
    wid = gotowa(swiat, zalaczniki=[str(inbox / n) for n in ("probny.pdf", "wspolny.pdf", "dawny.pdf")], obrazy=[obraz])
    zwykla = gotowa(swiat, "@teste2ea zwykła", proba=False, zalaczniki=[str(inbox / "wspolny.pdf")])
    b, glowna, sasiad = swiat.brama, f"jarvo_{wid}_test-e2e-a", f"jarvo_{zwykla}_test-e2e-a"
    b.zaloz("test-e2e-a", "po-kompresji", rodzic=glowna)                       # panel jej jeszcze nie zna
    b.zaloz("test-e2e-a", "podagent", rodzic="po-kompresji", podagent=True)
    b.zaloz("test-e2e-a", "wnuk", rodzic="podagent", podagent=True)
    k1 = karta(swiat, "Karta próby", "po-kompresji", stan="running")
    k2 = karta(swiat, "Karta z podagenta", "wnuk", tablica="reklamy")
    pracownik(swiat, k1, "pracownik")
    b.zaloz("test-e2e-b", "pracownik-2", rodzic="pracownik", zrodlo="kanban")
    pracownik(swiat, k2, "pracownik-reklam", przypieta=True)
    # sąsiedzi
    b.zaloz("test-e2e-a", "obca-kompresja", rodzic=sasiad)
    b.zaloz("test-e2e-a", "dawna", kiedy=time.time() - 40 * DZIEN, przypieta=True)
    k3 = karta(swiat, f"Dokończ {k1}", sasiad)
    k4 = karta(swiat, "Z terminala", None, tablica="reklamy")
    pracownik(swiat, k3, "obcy-pracownik")
    b.zaloz("test-e2e-b", "rozmowa-o-karcie", tekst=f"Co z work kanban task {k1}?")
    b.zaloz("test-e2e-b", "podobny-numer", zrodlo="kanban", tekst=f"work kanban task {k1}0")
    return wid, zwykla, {k1, k2}, {k3, k4}


def test_usuniecie_zabiera_cala_probe_i_nic_wiecej(swiat):
    wid, zwykla, swoje, obce = _pelna_proba(swiat)
    kb = PROBA._hermes()[0]
    przed = pliki(swiat.home)
    sasiedzi = {a: swiat.brama.sesje_profilu(a) for a in ("test-e2e-a", "test-e2e-b")}
    r = usun(swiat, wid)
    assert r.status_code == 204, r.text + "\n".join(swiat.logi[-5:])
    assert sasiedzi["test-e2e-a"] - swiat.brama.sesje_profilu("test-e2e-a") == \
        {f"jarvo_{wid}_test-e2e-a", "po-kompresji", "podagent", "wnuk"}
    assert sasiedzi["test-e2e-b"] - swiat.brama.sesje_profilu("test-e2e-b") == {"pracownik", "pracownik-2", "pracownik-reklam"}
    assert karty_na_tablicy(swiat) == obce
    znikly = {n for n in przed if n not in pliki(swiat.home)}
    assert {n for n in znikly if not any(k in n for k in swoje)} == \
        {n for n in przed if n.startswith("jarvo/inbox/") and ("probny" in n or "foto" in n)}
    for k in swoje:
        for t in ("default", "reklamy"):
            assert not (kb.workspaces_root(t) / k).exists() and not kb.task_attachments_dir(k, t).exists()
    assert {k: v for k, v in pliki(swiat.home).items()} == {k: v for k, v in przed.items() if k not in znikly}
    # w bazie panelu nie zostaje nawet wzmianka, a kosz i „Cofnij” nie istnieją
    assert slady_w_bazie(swiat, wid, "po-kompresji", *swoje) == []
    assert set(lista(swiat)) == {zwykla} and lista(swiat, "kosz") == {}
    assert swiat.k.get(f"{P}/rozmowy/{wid}").status_code == 404
    assert [d for _t, d in swiat.ramki("watek.usuniety")] == [{"id": wid, "trwale": True}]
    assert not any(d["watek"].get("usuniety_at") for _t, d in swiat.ramki("watek.zmiana"))


def test_katalog_roboczy_uzywany_przez_prawdziwa_karte_zostaje(swiat):
    wid = gotowa(swiat)
    k1 = karta(swiat, "Karta próby", f"jarvo_{wid}_test-e2e-a")
    katalog = PROBA._hermes()[0].workspaces_root("default") / k1
    k2 = karta(swiat, "Prawdziwa", None, praca=katalog / "out")
    assert usun(swiat, wid).status_code == 204
    assert karty_na_tablicy(swiat) == {k2} and (katalog / "out" / "r.md").read_text(encoding="utf-8") == k1


def test_dowiazanie_z_innej_tablicy_chroni_prawdziwe_pliki(swiat, tmp_path):
    wid = gotowa(swiat)
    k1 = karta(swiat, "Próba", f"jarvo_{wid}_test-e2e-a")
    katalog = PROBA._hermes()[0].workspaces_root("default") / k1
    skrot = tmp_path / "inna-nazwa"
    try:
        skrot.symlink_to(katalog, target_is_directory=True)
    except OSError:
        if os.name != "nt":
            raise
        pytest.skip("Windows bez prawa tworzenia dowiązań")
    k2 = karta(swiat, "Prawdziwa", None, tablica="reklamy", praca=skrot / "out")
    assert usun(swiat, wid).status_code == 204
    assert karty_na_tablicy(swiat) == {k2}
    assert (skrot / "out" / "r.md").read_text(encoding="utf-8") == k1


def test_pelna_strona_samych_przypietych_nie_konczy_rodowodu(swiat, monkeypatch):
    wid = gotowa(swiat)
    monkeypatch.setattr(PROBA, "STRONA", 2)
    b = swiat.brama
    b.zaloz("test-e2e-a", "dziecko", rodzic=f"jarvo_{wid}_test-e2e-a")
    for i in range(6):
        b.zaloz("test-e2e-a", f"obca-{i}", przypieta=i < 4, kiedy=time.time() + 10 + i)
    assert usun(swiat, wid).status_code == 204
    assert b.sesje_profilu("test-e2e-a") == {f"obca-{i}" for i in range(6)}


@pytest.mark.parametrize("odmowa", [True, False])
def test_zadanie_powstale_podczas_usuwania_tez_znika(swiat, odmowa):
    wid = gotowa(swiat)
    sid = f"jarvo_{wid}_test-e2e-a"
    brama = swiat.brama
    usuwanie = brama._usun
    pozne = []

    def w_ostatniej_chwili(agent, sesja):
        if sesja == sid and not pozne:
            pozne.append(karta(swiat, "Jeszcze jedna", sid))
            pracownik(swiat, pozne[0], "pozny-pracownik")
            if odmowa:
                return 409, {"error": {"code": "session_active_turn", "message": sesja}}
        return usuwanie(agent, sesja)

    brama._usun = w_ostatniej_chwili
    assert usun(swiat, wid).status_code == 204
    assert pozne and not karty_na_tablicy(swiat)
    assert not brama.sesje_profilu("test-e2e-b")


@pytest.mark.parametrize("sesja", ["", "   ", "inna-rozmowa"])
def test_ponowienie_nie_usunie_cudzej_karty_z_dawnego_dziennika(swiat, sesja):
    wid = gotowa(swiat)
    swoja = karta(swiat, "Próba", f"jarvo_{wid}_test-e2e-a")
    obca = karta(swiat, "Niezależna praca", sesja)
    kb, polaczenie, tx = PROBA._hermes()
    with polaczenie(board="default") as conn, tx(conn):
        conn.execute("UPDATE tasks SET session_id = ? WHERE id = ?", (sesja, obca))
    dziennik = {"sesje": [["test-e2e-a", sesja]] if not sesja.strip() else [],
                "karty": [["default", obca]] if sesja.strip() else []}
    T.asyncio.run_coroutine_threadsafe(
        _na_silniku(swiat.sil.db.ustaw_meta, PROBA.META + wid, json.dumps(dziennik)), swiat.sil.loop).result(5)
    assert usun(swiat, wid).status_code == 204
    assert karty_na_tablicy(swiat) == {obca}
    assert (kb.workspaces_root("default") / obca / "out" / "r.md").read_text(encoding="utf-8") == obca
    assert not (kb.workspaces_root("default") / swoja).exists()


def test_nieprawidlowy_wykonawca_proby_nie_przeszkadza_w_usuwaniu(swiat):
    wid = gotowa(swiat)
    k = karta(swiat, "Bez wykonawcy", f"jarvo_{wid}_test-e2e-a")
    _, polaczenie, tx = PROBA._hermes()
    with polaczenie(board="default") as conn, tx(conn):
        conn.execute("UPDATE tasks SET assignee = '..' WHERE id = ?", (k,))
        conn.execute("UPDATE task_runs SET profile = '' WHERE task_id = ?", (k,))
    assert usun(swiat, wid).status_code == 204
    assert not karty_na_tablicy(swiat)


def test_wiele_stron_sesji_z_przypietymi(swiat, monkeypatch):
    """Przypięte sesje wracają na każdej stronie bramy, więc `has_more` kłamie: rodowód i tak jest pełny."""
    wid = gotowa(swiat)
    monkeypatch.setattr(PROBA, "STRONA", 3)
    for i in range(12):
        swiat.brama.zaloz("test-e2e-a", f"inna-{i}", przypieta=i % 2 == 0, kiedy=time.time() + 5 + i)
    swiat.brama.zaloz("test-e2e-a", "po-kompresji", rodzic=f"jarvo_{wid}_test-e2e-a")
    assert usun(swiat, wid).status_code == 204
    zostaly = swiat.brama.sesje_profilu("test-e2e-a")
    assert "po-kompresji" not in zostaly and len([s for s in zostaly if s.startswith("inna-")]) == 12


# ----------------------------------------------------------------------------------------------- błędy

def test_niedostepna_brama_niczego_nie_rusza_a_ponowienie_konczy(swiat):
    wid, zwykla, swoje, obce = _pelna_proba(swiat)
    pliki_przed, sesje = pliki(swiat.home), swiat.brama.sesje_profilu("test-e2e-a")
    swiat.brama.niedostepna = True
    r = usun(swiat, wid)
    assert r.status_code == 503 and r.json()["blad"]["kod"] == "slady"
    assert r.json()["blad"]["komunikat_en"].startswith("The trial conversation was not fully deleted")
    assert lista(swiat)[wid]["proba"] is True and lista(swiat, "kosz") == {}      # zostaje na liście, nie w koszu
    assert karty_na_tablicy(swiat) == swoje | obce and pliki(swiat.home) == pliki_przed
    assert swiat.brama.sesje_profilu("test-e2e-a") == sesje
    swiat.brama.niedostepna = False
    assert usun(swiat, wid).status_code == 204
    assert karty_na_tablicy(swiat) == obce and slady_w_bazie(swiat, wid) == []


def test_przerwane_w_polowie_konczy_sie_za_drugim_razem_mimo_utraty_rodowodu(swiat):
    """Główna sesja już skasowana, więc jej dziecko straciło rodzica, a karta znana jest tylko przez to dziecko:
    drugie usunięcie zna je z zapisanej listy śladów."""
    wid, zwykla, _swoje, obce = _pelna_proba(swiat)
    swiat.brama.odmawia["pracownik"] = 10 ** 6
    r = usun(swiat, wid)
    assert r.status_code == 503 and "pracownik" in swiat.brama.sesje_profilu("test-e2e-b")
    assert f"jarvo_{wid}_test-e2e-a" not in swiat.brama.sesje_profilu("test-e2e-a")
    # sesje już znikły, więc w próbie nie da się pisać, a zwykła rozmowa działa dalej
    r = swiat.wyslij(wid, "@teste2ea jeszcze coś")
    assert (r.status_code, r.json()["blad"]["kod"]) == (409, "usuwanie")
    dalej = swiat.wyslij(zwykla, "@teste2ea dalej")
    assert dalej.status_code == 202 and swiat.do_stanu(dalej.json()["przebiegi"][0]["id"], "gotowe")
    zachowaj = swiat.jarvo / 'inbox' / 'probny.pdf'
    gotowa(swiat, '@teste2ea dokument', proba=False, zalaczniki=[str(zachowaj)])
    swiat.restart()                                                   # panel też mógł paść w tym miejscu
    swiat.brama.odmawia.clear()
    assert usun(swiat, wid).status_code == 204
    assert "pracownik" not in swiat.brama.sesje_profilu("test-e2e-b")
    assert karty_na_tablicy(swiat) == obce and slady_w_bazie(swiat, wid) == []
    assert zachowaj.read_bytes() == b'probny.pdf'


def test_po_czesciowym_usunieciu_ponow_nie_odtwarza_sesji(swiat, monkeypatch):
    wid, pid = rozmowa(swiat, "@teste2ea [przerwij] próba")
    swiat.do_stanu(pid, "przerwane")
    swiat.brama.zaloz("test-e2e-a", "pozostala", rodzic=f"jarvo_{wid}_test-e2e-a")
    swiat.brama.odmawia["pozostala"] = 1
    with monkeypatch.context() as m:
        m.setattr(PROBA, "CZAS", 0)
        assert usun(swiat, wid).status_code == 503
    assert swiat.brama.sesje_profilu("test-e2e-a") == {"pozostala"}
    r = swiat.k.post(f"{P}/przebiegi/{pid}/ponow")
    assert (r.status_code, r.json()["blad"]["kod"]) == (409, "usuwanie")
    assert r.json()["blad"]["komunikat_en"].startswith("This trial conversation")
    assert len(swiat.brama.runs("test-e2e-a")) == 1
    assert usun(swiat, wid).status_code == 204


def test_panel_zamkniety_w_trakcie_usuwania_oddaje_probe_na_liste(swiat):
    wid = gotowa(swiat)
    T.asyncio.run_coroutine_threadsafe(_na_silniku(swiat.sil.db.usun, wid), swiat.sil.loop).result(5)
    assert wid not in lista(swiat) and wid not in lista(swiat, "kosz")
    r = swiat.wyslij(wid, "@teste2ea x")
    assert (r.status_code, r.json()["blad"]["kod"]) == (409, "usuwanie")
    swiat.restart()
    assert lista(swiat)[wid]["proba"] is True and lista(swiat, "kosz") == {}


async def _na_silniku(fn, *arg):
    return fn(*arg)


def test_tablica_innej_instalacji_zostaje_nietknieta(swiat, monkeypatch, tmp_path):
    """Hermes w procesie panelu wskazuje inną tablicę niż ta, z której czytamy: lepiej nie usunąć nic."""
    wid = gotowa(swiat)
    k = karta(swiat, "Karta próby", f"jarvo_{wid}_test-e2e-a")
    kb = PROBA._hermes()[0]
    monkeypatch.setattr(kb, "kanban_db_path", lambda board=None: tmp_path / "inny" / "kanban.db")
    assert usun(swiat, wid).status_code == 503
    assert karty_na_tablicy(swiat) == {k} and not (tmp_path / "inny").exists()


@pytest.mark.skipif(not HERMES, reason="JARVO_TEST_HERMES: katalog Hermesa z jego bibliotekami")
def test_na_prawdziwej_bramie_i_kanbanie_hermesa(tmp_path, monkeypatch):
    """Założenia o Hermesie, których atrapa nie sprawdzi: lista z potomnymi i podglądem, los sesji po kompresji
    i podagentów przy `DELETE`, blokada trwającej tury i archiwum kart."""
    monkeypatch.setenv("HERMES_HOME", str(tmp_path))
    monkeypatch.syspath_prepend(HERMES)
    monkeypatch.setattr(PROBA, "ODSTEP", 0.2)
    from gateway.config import PlatformConfig
    from gateway.platforms.api_server import APIServerAdapter
    from hermes_state import SessionDB
    db = M.rozmowy.Rozmowy(tmp_path / "jarvo" / "state" / "rozmowy.db")
    db.migruj()
    wid = db.utworz_watek(probna=True)["id"]
    glowna, zwykla = f"jarvo_{wid}_default", "jarvo_w_001a1ea6a581b8ccb70c1_default"
    db.ustaw_sesje(wid, "default", glowna)
    h = SessionDB(db_path=tmp_path / "state.db")
    kb, polaczenie, _tx = PROBA._hermes()
    kb.init_db(board="default")

    def sesja(sid, zrodlo="api_server", tekst="praca", **kw):
        h.create_session(sid, zrodlo, **kw)
        h.append_message(sid, "user", tekst)
    sesja(glowna)
    sesja(zwykla)
    h.end_session(glowna, "compression")
    sesja("po-kompresji", parent_session_id=glowna)
    sesja("podagent", parent_session_id="po-kompresji", model_config={"_delegate_from": "po-kompresji"})
    with polaczenie(board="default") as conn:
        swoja = kb.create_task(conn, title="Karta próby", assignee="default", session_id="podagent")
        obca = kb.create_task(conn, title=f"Po {swoja}", assignee="default", session_id=zwykla)
    sesja("pracownik", "kanban", f"work kanban task {swoja}")
    sesja("obcy-pracownik", "kanban", f"work kanban task {obca}")

    async def main():
        with socket.socket() as g:
            g.bind(("127.0.0.1", 0))
            port = g.getsockname()[1]
        klucz = secrets.token_hex(16)
        serwer = APIServerAdapter(PlatformConfig(enabled=True, extra={"host": "127.0.0.1", "port": port, "key": klucz}))
        assert await serwer.connect()
        brama = M.brama.KlientBramy(f"http://127.0.0.1:{port}", {"default": klucz}.get)
        try:
            await PROBA.usun(types.SimpleNamespace(db=db, brama=brama, home=tmp_path, m=M), wid, tmp_path / "jarvo" / "inbox")
            return {w["id"] for w in (await brama.sesje("default", limit=200, offset=0))["data"]}
        finally:
            await brama.zamknij()
            await serwer.disconnect()
    assert T.asyncio.run(main()) == {zwykla, "obcy-pracownik"}
    with polaczenie(board="default") as conn:
        assert [r["id"] for r in conn.execute("SELECT id FROM tasks")] == [obca]
    h.close()
    db.zamknij()


# ----------------------------------------------------------------------------------------------- praca w toku

def test_trwajaca_praca_pyta_a_potem_znika_razem_z_rozmowa(swiat):
    wid, pid = rozmowa(swiat, "@teste2ea [wolno:30] praca")
    swiat.do_stanu(pid, "pracuje")
    for praca, status, kod in ((None, 409, "praca_trwa"), ("zostaw", 422, "zle_dane")):
        r = usun(swiat, wid, praca)
        assert (r.status_code, r.json()["blad"]["kod"]) == (status, kod)
        assert swiat.p(pid)["stan"] == "pracuje" and wid in lista(swiat)
    # tura oddaje sesję dopiero po chwili, a w tym czasie kompresja zakłada następną
    sid = f"jarvo_{wid}_test-e2e-a"
    prawdziwe, licznik = swiat.brama._usun, []

    def z_opoznieniem(agent, s):
        if s == sid and len(licznik) < 3:
            licznik.append(1)
            if len(licznik) == 2:
                swiat.brama.zaloz(agent, "z-ostatniej-chwili", rodzic=sid)
            return 409, {"error": {"code": "session_active_turn", "message": s}}
        return prawdziwe(agent, s)
    swiat.brama._usun = z_opoznieniem
    assert usun(swiat, wid).status_code == 204
    assert swiat.brama.sesje_profilu("test-e2e-a") == set() and len(licznik) == 3


def test_stop_przed_przyjeciem_tury_nie_pozwala_usunac_proby(swiat, monkeypatch):
    wid = gotowa(swiat)
    sid = f"jarvo_{wid}_test-e2e-a"
    kid = karta(swiat, "Zachowaj do zatrzymania", sid)
    brama = swiat.brama
    zadanie = brama._zadanie
    w_drodze = threading.Event()
    przyjmij = T.asyncio.Event()

    async def opoznione(metoda, sciezka, *args):
        if metoda == "POST" and sciezka == "/v1/runs":
            w_drodze.set()
            await przyjmij.wait()
        return await zadanie(metoda, sciezka, *args)

    monkeypatch.setattr(brama, "_zadanie", opoznione)
    monkeypatch.setattr(PROBA, "CZEKAJ_NA_TURY", 0)
    try:
        odp = swiat.wyslij(wid, "@teste2ea [wolno:30] zapis")
        assert odp.status_code == 202 and w_drodze.wait(5)
        pid = odp.json()["przebiegi"][0]["id"]
        assert swiat.p(pid)["stan"] == "wysylanie"
        r = usun(swiat, wid)
        assert r.status_code == 503 and r.json()["blad"]["kod"] == "slady"
        assert wid in lista(swiat) and not swiat.ramki("watek.usuniety")
        assert karty_na_tablicy(swiat) == {kid} and not brama.usuniete
        assert sid in brama.sesje_profilu("test-e2e-a")
    finally:
        brama.loop.call_soon_threadsafe(przyjmij.set)
    swiat.do_stanu(pid, "zatrzymane")
    assert usun(swiat, wid).status_code == 204
    assert not karty_na_tablicy(swiat) and not brama.sesje_profilu("test-e2e-a")
    assert len(swiat.ramki("watek.usuniety")) == 1


def test_sam_nadzor_w_probie_wymaga_zatrzymania(swiat):
    wid, pid = rozmowa(swiat, "@teste2ea [wolno:30] nadzór")
    run = swiat.do_stanu(pid, "pracuje")["run_id"]
    swiat.sil.db.zmien_przebieg(pid, zrodlo="nadzor")
    r = usun(swiat, wid, None)
    assert r.status_code == 409 and r.json()["blad"]["kod"] == "praca_trwa"
    assert swiat.p(pid)["stan"] == "pracuje" and wid in lista(swiat)
    assert usun(swiat, wid).status_code == 204
    assert swiat.brama.przebiegi[run].status == "cancelled"
    assert not swiat.brama.sesje_profilu("test-e2e-a") and wid not in lista(swiat)


def test_dwa_klikniecia_naraz_to_jedno_usuniecie(swiat):
    wid = gotowa(swiat)
    kody = []
    watki = [threading.Thread(target=lambda: kody.append(usun(swiat, wid).status_code)) for _ in range(3)]
    for w in watki:
        w.start()
    for w in watki:
        w.join(20)
    assert set(kody) <= {204, 404} and 204 in kody
    assert swiat.brama.usuniete == [("test-e2e-a", f"jarvo_{wid}_test-e2e-a")]
    assert len(swiat.ramki("watek.usuniety")) == 1


def test_zwykla_rozmowa_dalej_idzie_do_kosza_i_wraca(swiat):
    wid = gotowa(swiat, proba=False)
    sesje = swiat.brama.sesje_profilu("test-e2e-a")
    assert usun(swiat, wid, None).status_code == 204
    assert wid in lista(swiat, "kosz") and swiat.k.post(f"{P}/rozmowy/{wid}/przywroc").status_code == 200
    assert swiat.k.delete(f"{P}/rozmowy/{wid}", params={"trwale": 1}).status_code == 204
    assert swiat.brama.sesje_profilu("test-e2e-a") == sesje and swiat.brama.usuniete == []
    with pytest.raises(ValueError):                                   # moduł sam odmawia zwykłej rozmowie
        T.asyncio.run(PROBA.usun(swiat.sil, wid, swiat.jarvo / "inbox"))


# ----------------------------------------------------------------------------------------------- agent w próbie

@pytest.fixture
def agent():
    m = load_script("wiedza/plugin/proba.py", "jarvo_test_wiedza_proba")
    m._ZNANE.clear()
    return m


W1, W2 = "wp_001a1ea6a581b8ccb70c1", "wp_001a1ea6a581b8ccb70c2"


def test_kompresja_podagent_i_pracownik_karty_sa_proba_takze_po_jej_usunieciu(agent):
    glowna, zwykla = f"jarvo_{W1}_jarvo", "jarvo_w_001a1ea6a581b8ccb70c1_jarvo"
    assert agent.watek_proby(glowna) == W1 and agent.watek_proby(f"jarvo_{W1}_jarvo-lekki-v1") == W1
    for nie in (zwykla, "20261116_cb", "", None, "jarvo_wp_krotkie_jarvo", "wpis"):
        assert agent.watek_proby(nie) == ""
    assert agent.watek_proby("po-kompresji", rodzic=glowna) == W1
    agent.start_podagenta(parent_session_id="po-kompresji", child_session_id="podagent", child_goal="x")
    agent.start_podagenta(parent_session_id=zwykla, child_session_id="obcy")
    assert agent.watek_proby("podagent") == W1 and agent.watek_proby("obcy") == ""
    # po restarcie bramy: wątek z rozmowy.db, a pracownik karty przez sesję, w której karta powstała
    agent._ZNANE.clear()
    baza = {"po-kompresji": W1, "inna": "w_001a1ea6a581b8ccb70c1"}.get
    assert agent.watek_proby("po-kompresji", watek_sesji=baza) == W1 and agent.watek_proby("inna", watek_sesji=baza) == ""
    assert agent.watek_proby("pracownik", karta_sesja="po-kompresji", watek_sesji=baza) == W1
    assert agent.watek_proby("po-kompresji") == agent.watek_proby("pracownik") == W1      # rozmowy już nie ma w bazie


def test_proba_nie_zapisuje_i_nie_rusza_prawdziwych_kart(agent):
    karty = {"t_swoja": W1, "t_inna_proba": W2}
    def odmowa(narzedzie, **args):
        return agent.odmowa(narzedzie, args, W1, lambda k, b: karty.get(k, ""))
    for narzedzie in ("memory", "wiedza_zapisz", "wiedza_orzeczenie", "cronjob_manage", "skill_manage"):
        powod = odmowa(narzedzie)
        assert "Nie twierdź, że zapisano dane" in powod and "Do not claim a save succeeded" in powod
    for narzedzie in ("wiedza_szukaj", "kanban_show", "terminal"):
        assert not odmowa(narzedzie, task_id="t_prawdziwa")
    assert not odmowa("kanban_create", title="x") and not odmowa("kanban_create", parents=["t_swoja"])
    assert odmowa("kanban_create", parents=["t_swoja", "t_prawdziwa"]) and odmowa("kanban_create", parents="t_prawdziwa")
    assert not odmowa("kanban_link", parent_id="t_swoja", child_id="t_swoja")
    for para in (("t_swoja", "t_prawdziwa"), ("t_prawdziwa", "t_swoja"), ("t_swoja", "t_inna_proba")):
        assert odmowa("kanban_link", parent_id=para[0], child_id=para[1])
    for narzedzie in ("kanban_complete", "kanban_block", "kanban_unblock", "kanban_comment", "kanban_attach_url"):
        assert odmowa(narzedzie, task_id="t_prawdziwa") and not odmowa(narzedzie, task_id="t_swoja")
    assert not odmowa("kanban_complete", summary="gotowe")            # własna karta pracownika próby


def test_izolacja_trwa_po_przerwaniu_i_usunieciu_proby(agent):
    """Karty i rozmowy nie ma już w żadnej bazie, a proces agenta jeszcze kończy turę: dalej nie zapisuje i nie rusza
    prawdziwych kart. Sąsiednia zwykła sesja w tym samym procesie bramy zapisuje jak zawsze."""
    baza = {"po-kompresji": W1}.get
    agent.watek_proby("po-kompresji", watek_sesji=baza)
    agent.watek_proby("pracownik", karta_sesja="po-kompresji", watek_sesji=baza)
    nic = lambda *_: ""                                               # noqa: E731 - bazy po usunięciu
    for sid in (f"jarvo_{W1}_jarvo", "po-kompresji", "pracownik"):
        watek = agent.watek_proby(sid, watek_sesji=nic)
        assert watek == W1 and agent.odmowa("memory", {}, watek, nic)
        assert agent.odmowa("kanban_complete", {"task_id": "t_prawdziwa"}, watek, nic)
    agent.start_podagenta(parent_session_id="pracownik", child_session_id="spozniony-podagent")
    assert agent.watek_proby("spozniony-podagent", watek_sesji=nic) == W1
    assert agent.watek_proby("zwykla", rodzic="inna-zwykla", watek_sesji=nic) == ""


def test_wylaczone_z_przegladow_rozmow(tmp_path, monkeypatch):
    monkeypatch.delenv("JARVO_STATE_DIR", raising=False)
    db = M.rozmowy.Rozmowy(tmp_path / "jarvo" / "state" / "rozmowy.db")
    db.migruj()
    ids = [db.utworz_watek(probna=p)["id"] for p in (True, False)]
    for wid in ids:
        db.ustaw_sesje(wid, "jarvo", f"jarvo_{wid}_jarvo")
    db.zamknij()
    sciezki = load_script("profiles/jarvo/scripts/_sciezki.py", "jarvo_test_proba_sciezki")
    assert sciezki.sesje_zwyklej_rozmowy(tmp_path) == {f"jarvo_{ids[0]}_jarvo"}
