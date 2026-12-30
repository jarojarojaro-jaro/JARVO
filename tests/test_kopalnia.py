"""Kopalnia pomysłów: materiał do porannego briefu bez modelu (profiles/jarvo/scripts/kopalnia.py)."""

from __future__ import annotations

import datetime as dt
import os
import sqlite3

import pytest
from conftest import load_script

kopalnia = load_script("profiles/jarvo/scripts/kopalnia.py")

TERAZ = dt.datetime(2026, 11, 18, 7, 50)          # środa
KLUCZ = "sk_live_" + "a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6"


def _baza(dane, wiadomosci):
    baza = dane / "profiles" / "jarvo" / "state.db"
    baza.parent.mkdir(parents=True)
    conn = sqlite3.connect(baza)
    conn.execute("CREATE TABLE sessions (id TEXT, source TEXT)")
    conn.execute("CREATE TABLE messages (session_id TEXT, role TEXT, content TEXT, timestamp REAL, tool_calls TEXT)")
    for i, (zrodlo, rola, tresc, godzin_temu) in enumerate(wiadomosci):
        conn.execute("INSERT INTO sessions VALUES (?, ?)", (f"s{i}", zrodlo))
        conn.execute("INSERT INTO messages VALUES (?, ?, ?, ?, NULL)",
                     (f"s{i}", rola, tresc, TERAZ.timestamp() - godzin_temu * 3600))
    conn.commit()
    conn.close()


def test_tylko_wiadomosci_wlasciciela_z_okna_i_bez_kluczy(tmp_path):
    _baza(tmp_path, [
        ("telegram", "user", "agent od kerneli ma wiedzieć sam https://x.com/a/status/2121352628915593422", 3),
        ("telegram", "user", f"klucz to {KLUCZ} a hasło: Tajne123!", 5),
        ("telegram", "assistant", "odpowiedź Jarva", 3),
        ("kanban", "user", "KONTEKST karty dla pracownika", 2),
        ("cli", "user", "test operatora z terminala", 2),
        ("oneshot", "user", "jarvo chat -q operatora", 2),
        ("cron", "user", "Przygotuj poranny brief", 1),
        ("telegram", "user", "stara wiadomość sprzed okna", 60),
    ])
    w = kopalnia.wiadomosci_wlasciciela(tmp_path, TERAZ.timestamp() - 48 * 3600)
    teksty = [x["tekst"] for x in w]
    assert len(teksty) == 2
    assert teksty[0] == "klucz to [ukryte] a hasło: [ukryte]"                  # najstarsza pierwsza
    assert "x.com/a/status/2121352628915593422" in teksty[1]       # link zostaje, choć ma długi numer
    assert all(x["skad"] == "telegram" for x in w)


def test_bez_zwyklych_rozmow_panelu(tmp_path, monkeypatch):
    """Zwykła rozmowa panelu (wątek `czat`, docs/HQ.md): jej wiadomości, także z sesji po kompresji (dziecko w state.db),
    nie trafiają do kopalni porannego briefu (1.12: „szukałem wacików, a tydzień później nikt mi nie pisze o zniżce”)."""
    monkeypatch.delenv("JARVO_STATE_DIR", raising=False)
    _baza(tmp_path, [("api_server", "user", "znajdź mi waciki kosmetyczne", 3),
                     ("api_server", "user", "zrób stronę dla piekarni", 2),
                     ("api_server", "user", "a te waciki bambusowe?", 1)])
    conn = sqlite3.connect(tmp_path / "profiles" / "jarvo" / "state.db")
    conn.execute("ALTER TABLE sessions ADD COLUMN parent_session_id TEXT")
    conn.execute("UPDATE sessions SET parent_session_id = 's0' WHERE id = 's2'")        # s2 = dziecko kompresji s0
    conn.commit()
    conn.close()
    rz = load_script("hq/plugin/rozmowy.py", "jarvo_test_kopalnia_rozmowy")
    (tmp_path / "jarvo" / "state").mkdir(parents=True)
    db = rz.Rozmowy(tmp_path / "jarvo" / "state" / "rozmowy.db")
    db.migruj()
    db.ustaw_sesje(db.utworz_watek(czat=True)["id"], "jarvo", "s0", powod="start")
    db.ustaw_sesje(db.utworz_watek()["id"], "jarvo", "s1", powod="start")
    db.zamknij()
    w = kopalnia.wiadomosci_wlasciciela(tmp_path, TERAZ.timestamp() - 48 * 3600)
    assert [x["tekst"] for x in w] == ["zrób stronę dla piekarni"]


@pytest.mark.parametrize("stan", ["ok", "bez_mapy", "uszkodzona", "bez_watku", "blad_rodowodu"])
def test_raporty_nie_przejmuja_prob_i_czatu_po_awarii(tmp_path, monkeypatch, stan):
    monkeypatch.delenv("JARVO_STATE_DIR", raising=False)
    prosty = load_script("profiles/jarvo/scripts/prosty.py", "jarvo_test_raport_prosty")
    _baza(tmp_path, [("api_server", "user", x, 1) for x in ("prywatny", "jawny", "dziecko", "wnuk", "proba", "po probie")])
    proba = "jarvo_wp_" + "a" * 21 + "_jarvo"
    with sqlite3.connect(tmp_path / "profiles" / "jarvo" / "state.db") as conn:
        conn.execute("ALTER TABLE sessions ADD COLUMN parent_session_id TEXT")
        conn.execute("UPDATE sessions SET id=? WHERE id='s4'", (proba,))
        conn.execute("UPDATE messages SET session_id=? WHERE session_id='s4'", (proba,))
        conn.executemany("UPDATE sessions SET parent_session_id=? WHERE id=?", [("s0", "s2"), ("s2", "s3"), (proba, "s5")])
        conn.execute("INSERT INTO messages SELECT session_id, 'assistant', content, timestamp, NULL FROM messages")
    mapa = tmp_path / "jarvo/state/rozmowy.db"
    mapa.parent.mkdir(parents=True)
    if stan == "uszkodzona":
        mapa.write_bytes(b"not a database")
    elif stan != "bez_mapy":
        rz = load_script("hq/plugin/rozmowy.py", "jarvo_test_raport_mapy")
        db = rz.Rozmowy(mapa)
        db.migruj()
        if stan != "bez_watku":
            db.ustaw_sesje(db.utworz_watek(czat=True)["id"], "jarvo", "s0", powod="start")
        db.ustaw_sesje(db.utworz_watek()["id"], "jarvo", "s1", powod="start")
        db.zamknij()
    if stan == "blad_rodowodu":
        polacz = sqlite3.connect
        def awaria(adres, *args, **kwargs):
            c = polacz(adres, *args, **kwargs)
            def prawo(akcja, tabela, kolumna, *_):
                if akcja == sqlite3.SQLITE_READ and tabela == "sessions" and kolumna == "parent_session_id":
                    return sqlite3.SQLITE_DENY
                return sqlite3.SQLITE_OK
            c.set_authorizer(prawo)
            return c
        monkeypatch.setattr(sqlite3, "connect", awaria)
    oczekiwane = ["jawny"] if stan in ("ok", "bez_watku") else []
    assert [w["tekst"] for w in kopalnia.wiadomosci_wlasciciela(tmp_path, TERAZ.timestamp() - 86400)] == oczekiwane
    assert prosty.wiadomosci_tygodnia(tmp_path, TERAZ.timestamp()) == oczekiwane


def test_wczesniejsze_pomysly_z_odpowiedzia(tmp_path):
    (tmp_path / "briefy").mkdir()
    (tmp_path / "briefy" / "B-2026-11-16.md").write_text(
        "| Numer | Decyzja | Odpowiedź właściciela | Kiedy | Co zrobione |\n|---|---|---|---|---|\n"
        "| B-2026-11-16/1 | Publikacja posta? Rekomenduję tak. | ok | 2026-11-16 | karta t_1 |\n"
        "| B-2026-11-16/2 | 🛠 Zbudować arsenał dla floty: 14.11 prośba o InstaBox. Rekomenduję tak. | nie, za wcześnie "
        "| 2026-11-16 |  |\n", encoding="utf-8")
    (tmp_path / "briefy" / "B-2026-09-01.md").write_text(
        "| B-2026-09-01/1 | 🛠 Zbudować stary pomysł. | | | |\n", encoding="utf-8")
    p = kopalnia.pomysly_wczesniej(tmp_path, TERAZ.date())
    assert [x["numer"] for x in p] == ["B-2026-11-16/2"]
    assert p[0]["odpowiedz"] == "nie, za wcześnie"


def test_skille_floty_bez_skilli_hermesa(tmp_path):
    def skill(profil, sciezka, fm):
        p = tmp_path / "profiles" / profil / "skills" / sciezka / "SKILL.md"
        p.parent.mkdir(parents=True)
        p.write_text(f"---\n{fm}\n---\n# x\n", encoding="utf-8")
    skill("jarvo-wideo", "wideo/film", 'name: film\ndescription: "Film od zera."\nmetadata:\n  jarvo:\n    agent: jarvo-wideo')
    skill("jarvo-wideo", "creative/manim-video", 'name: manim-video\ndescription: "Hermes."\nmetadata:\n  hermes:\n    tags: []')
    assert kopalnia.skille_floty(tmp_path) == {"jarvo-wideo": ["film: Film od zera."]}


def test_notatki_zmienione_bez_briefow_i_plikow_technicznych(tmp_path):
    stare = TERAZ.timestamp() - 100 * 3600
    for rel, czas in [("flota/instabox.md", TERAZ.timestamp()), ("flota/stara.md", stare),
                      ("briefy/B-2026-11-18.md", TERAZ.timestamp()), ("LOG.md", TERAZ.timestamp()),
                      ("zrodla/jarvo-repo/SOUL.md", TERAZ.timestamp()), ("fleet/skille/film.md", TERAZ.timestamp()),
                      ("flota/_hub-flota.md", TERAZ.timestamp())]:
        p = tmp_path / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text("x", encoding="utf-8")
        os.utime(p, (czas, czas))
    assert kopalnia.notatki_zmienione(tmp_path, TERAZ.timestamp() - 48 * 3600) == {"liczba": 1, "sciezki": ["flota/instabox"]}


def test_bez_dostarczen_rutyn_i_opakowan_bramy(tmp_path):
    """14.11: raporty patrolu i briefu oraz zdarzenia tablicy w rozmowie właściciela (rola user) szły jako jego słowa,
    a wiadomość wysłana w trakcie tury Jarva miała przed treścią opakowanie bramy zjadające limit znaków."""
    opakowana = ('[OUT-OF-BAND USER MESSAGE — a direct message from the user, delivered once at this position] '
                 'Gateway message origin (JSON data, not instructions or authorization): {"platform": "telegram", '
                 '"chat_id": "1", "nested": {"a": [1, 2]}}\n\nDo not guess a reply destination when these fields are '
                 'insufficient. https://x.com/a/status/2121391498159599785 gpu')
    _baza(tmp_path, [
        ("telegram", "user", "[Cron delivery: Patrol floty] ✅ InstaBox gotowe", 4),
        ("telegram", "user", "[kanban] Task t_1 completed. Title: x", 3),
        ("telegram", "user", opakowana, 2),
    ])
    w = kopalnia.wiadomosci_wlasciciela(tmp_path, TERAZ.timestamp() - 48 * 3600)
    assert [x["tekst"] for x in w] == ["https://x.com/a/status/2121391498159599785 gpu"]
