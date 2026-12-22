"""Próba współbieżności: Hermes z dostawcą pamięci, panel i połączenia WAL w oddzielnych procesach."""
from contextlib import closing
import multiprocessing as mp
import os
from pathlib import Path
import sqlite3
import sys

from skarbiec import przygotuj

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT))


def hermes(baza, pytania, bariera, ile):
    from agent.memory_manager import MemoryManager
    from wiedza.plugin import SkarbiecProvider, _czat_sesji, _karta_z_bazy

    pamiec = MemoryManager()
    pamiec.add_provider(SkarbiecProvider())
    pamiec.initialize_all('proba', hermes_home=os.environ['HERMES_HOME'], platform='api_server', agent_context='primary')
    try:
        bariera.wait()
        for i in range(ile):
            q, rel = pytania[i % len(pytania)]
            assert rel in pamiec.prefetch_all(q, session_id='proba'), (i, rel)
            assert _czat_sesji('proba', baza / 'jarvo/state') == (True, True)
            assert _karta_z_bazy(baza / 'kanban.db', 't_12345678')['title'] == 'Próba'
    finally:
        pamiec.shutdown_all()
    print('Hermes', os.getpid(), ile, flush=True)


def panel(baza, pytania, bariera, ile):
    sys.path.insert(0, str(ROOT / 'wiedza/plugin/dashboard'))
    from panel import Panel
    p = Panel(baza / 'jarvo/knowledge', baza / 'jarvo/state', baza)
    bariera.wait()
    for i in range(ile):
        q, rel = pytania[i % len(pytania)]
        assert p.search(q)[0]['sciezka'] == rel, (i, rel)
        for plik in (baza / 'kanban.db', baza / 'jarvo/state/rozmowy.db'):
            with closing(sqlite3.connect(plik)) as db:
                db.execute('UPDATE licznik SET n = n + 1')
                db.commit()
    print('Panel', os.getpid(), ile, flush=True)


def proba(baza, ile):
    stan = baza / 'jarvo/state'
    sk = baza / 'jarvo/knowledge'
    home = baza / 'profiles/jarvo'
    home.mkdir(parents=True)
    stan.mkdir(parents=True)
    os.environ.update(HERMES_HOME=str(home), JARVO_KNOWLEDGE_DIR=str(sk), JARVO_STATE_DIR=str(stan))
    pytania = przygotuj(sk)
    pliki = {stan / 'wiedza.db': '', baza / 'kanban.db': '''
        CREATE TABLE tasks(id PRIMARY KEY, title);
        INSERT INTO tasks VALUES ('t_12345678','Próba');''', stan / 'rozmowy.db': '''
        CREATE TABLE sesje(sesja_id, watek_id, agent);
        CREATE TABLE watki(id PRIMARY KEY, czat);
        CREATE TABLE wpisy(id PRIMARY KEY, dane);
        CREATE TABLE przebiegi(sesja_id, watek_id, agent, wpis_id, wyslany_at, payload);
        INSERT INTO sesje VALUES ('proba',1,'jarvo');
        INSERT INTO watki VALUES (1,1);
        INSERT INTO przebiegi VALUES ('proba',1,'jarvo',1,1,'{"czat":true}');'''}
    for plik, schema in pliki.items():
        with closing(sqlite3.connect(plik)) as db:
            assert db.execute('PRAGMA journal_mode=WAL').fetchone() == ('wal',)
            if schema:
                db.executescript('CREATE TABLE licznik(n); INSERT INTO licznik VALUES(0);' + schema)
    ctx = mp.get_context('spawn')
    bariera = ctx.Barrier(2, timeout=30)
    procesy = [ctx.Process(target=f, args=(baza, pytania, bariera, ile)) for f in (hermes, panel)]
    for p in procesy:
        p.start()
    for p in procesy:
        p.join()
    assert all(p.exitcode == 0 for p in procesy), [p.exitcode for p in procesy]
    for plik, schema in pliki.items():
        with closing(sqlite3.connect(plik)) as db:
            assert db.execute('PRAGMA journal_mode').fetchone() == ('wal',)
            assert db.execute('PRAGMA integrity_check').fetchall() == [('ok',)]
            if schema:
                assert db.execute('SELECT n FROM licznik').fetchone() == (ile,)
            print(plik.name, 'WAL integrity_check ok')


if __name__ == '__main__':
    proba(Path(sys.argv[1]).resolve(), int(sys.argv[2]))
