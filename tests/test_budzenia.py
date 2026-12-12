"""Wiersze budzenia kanbana (hq/plugin/budzenia.py): szablon z /opt/hermes/locales/en.yaml (sprawdzony w obrazie)."""
from conftest import load_script

bz = load_script("hq/plugin/budzenia.py", "jarvo_test_budzenia")

SZABLON = "[kanban] Task {task_id} {status}.\nTitle: {title}\nAssignee: @{assignee}\nBoard: {board}\n\nCheck the result or decide the next step."


def test_zakonczona_z_wynikiem():
    tekst = SZABLON.format(task_id="t_ab12", status="completed", title="Stopka. Wersja 2", assignee="jarvo-web",
                           board="default") + "\nResult: Stopka gotowa"
    assert bz.czy_budzenie(tekst)
    b = bz.parsuj(tekst)
    assert b == {"task_id": "t_ab12", "status": "completed", "status_pl": "zakończona", "status_en": "completed",
                 "ton": "ok", "tytul": "Stopka. Wersja 2", "wykonawca": "jarvo-web", "tablica": "default",
                 "wynik": "Stopka gotowa"}


def test_statusy_i_nieznany():
    for status, (pl, ton) in bz.STATUSY.items():
        b = bz.parsuj(SZABLON.format(task_id="t_1", status=status, title="X", assignee="a", board="b"))
        assert (b["status_pl"], b["ton"], b["status_en"]) == (pl, ton, bz.STATUSY_EN[status])
    b = bz.parsuj(SZABLON.format(task_id="t_1", status="exploded", title="X", assignee="a", board="b"))
    assert b["status_pl"] == "exploded" and b["ton"] == "info"
    uwagi = SZABLON.format(task_id="t_2", status="review requested changes (BLOCK); implementation is not approved",
                           title="Y", assignee="a", board="b") + "\nReview feedback: brak testów"
    assert bz.parsuj(uwagi)["uwagi"] == "brak testów"


def test_zwykly_tekst_to_nie_budzenie():
    for t in ("[kanban] coś", "Task t_1 completed.", "", None, "  [kanban] Task t_1 completed.\nTitle: x"):
        assert not bz.czy_budzenie(t) and bz.parsuj(t) is None


def test_raport_rutyny():
    """Lustro dostarczenia crona Hermesa w sesji tematu (`[Cron delivery: <nazwa>]\\n<tekst>`)."""
    assert bz.rutyna("[Cron delivery: Patrol floty]\n✅ Misja zamknięta\n") == {"nazwa": "Patrol floty",
                                                                               "tekst": "✅ Misja zamknięta"}
    for t in ("Cron delivery: x", "[kanban] Task t_1 completed.", "", None, " [Cron delivery: x]\ny"):
        assert bz.rutyna(t) is None


def test_formatuj_i_zbierz_budzenia_api_server(tmp_path):
    """Budzenia api_server z kanban.db: format zgodny z parsuj(), filtr platformy i kursory bez dubli."""
    import json
    import sqlite3

    db = tmp_path / "kanban.db"
    conn = sqlite3.connect(db)
    conn.executescript(
        "CREATE TABLE tasks (id TEXT PRIMARY KEY, title TEXT, assignee TEXT, status TEXT, result TEXT, created_at INT);\n"
        "CREATE TABLE task_events (id INTEGER PRIMARY KEY AUTOINCREMENT, task_id TEXT, kind TEXT, payload TEXT, created_at INT);\n"
        "CREATE TABLE kanban_notify_subs (task_id TEXT, platform TEXT, chat_id TEXT, thread_id TEXT DEFAULT '', "
        "notifier_profile TEXT, delivery_mode TEXT, created_at INT, last_event_id INT DEFAULT 0);\n"
    )
    conn.execute("INSERT INTO tasks VALUES ('t_blk', 'Test blokady', 'jarvo-web', 'blocked', '', 100)")
    conn.execute("INSERT INTO tasks VALUES ('t_tg', 'Karta Telegrama', 'jarvo-web', 'done', 'ok', 101)")
    conn.execute("INSERT INTO kanban_notify_subs VALUES ('t_blk', 'api_server', 'jarvo_w1_jarvo', '', 'jarvo', 'notify+wake', 100, 1)")
    conn.execute("INSERT INTO kanban_notify_subs VALUES ('t_tg', 'telegram', '999', '', 'jarvo', 'notify+wake', 101, 0)")
    # zdarzenie id=1 jest sprzed kursora last_event_id=1; id=2 jest nowe
    conn.execute("INSERT INTO task_events (id, task_id, kind, payload, created_at) VALUES (1, 't_blk', 'status', '{}', 101)")
    conn.execute("INSERT INTO task_events (id, task_id, kind, payload, created_at) VALUES (2, 't_blk', 'blocked', ?, 102)",
                 (json.dumps({"reason": "brak dostępu"}),))
    conn.execute("INSERT INTO task_events (id, task_id, kind, payload, created_at) VALUES (3, 't_tg', 'completed', '{}', 103)")
    conn.commit()
    conn.close()

    lista = bz.zbierz_budzenia(db, {})
    assert len(lista) == 1                          # tylko api_server, nie telegram
    b = lista[0]
    assert b["task_id"] == "t_blk" and b["chat_id"] == "jarvo_w1_jarvo" and b["agent"] == "jarvo" and b["kursor"] == 2
    assert bz.czy_budzenie(b["tekst"])
    p = bz.parsuj(b["tekst"])
    assert p is not None and p["task_id"] == "t_blk" and p["status"] == "blocked; needs attention"
    assert p["tytul"] == "Test blokady" and p["wykonawca"] == "jarvo-web"
    # z zapisanym kursorem 2 nic nowego nie wraca
    assert bz.zbierz_budzenia(db, {b["klucz"]: 2}) == []
