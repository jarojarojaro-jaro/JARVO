"""Wejścia poleceń odczytu na prywatnych danych próby, bez dostępu do instalacji właściciela."""
import ast
import json
import sqlite3
from contextlib import closing
from datetime import datetime, timezone


def os_floty(app):
    # Dokładny schemat z archiwum, bez importowania w procesie harnessu wtyczki z repo.
    drzewo = ast.parse((app / 'hq/plugin/os_floty.py').read_text(encoding='utf-8'))
    schemat = next(ast.literal_eval(n.value) for n in drzewo.body if isinstance(n, ast.Assign)
                   and isinstance(n.targets[0], ast.Name) and n.targets[0].id == 'SCHEMAT')
    with closing(sqlite3.connect(':memory:')) as db:
        db.executescript(schemat)
        kiedy = datetime(2026, 11, 28, 12, tzinfo=timezone.utc).timestamp()
        for i, (klucz, agent, tytul, prompt, stan) in enumerate([
                ('p:p1', 'jarvo', 'Wyślij testowy SMS', 'Znajdź 5 ofert OLX na telefonie\nszczegóły niżej', 'gotowe'),
                ('k:t1', 'jarvo-web', 'Strona OLX', 'Oferta', 'w_toku'),
                ('t:z1', 'jarvo', 'Treść', 'Znajdź żółwia', 'gotowe'),
                ('t:z2', 'op', 'Żółw', 'test', 'pytanie'),
                ('t:z3', 'jarvo', 'Żółw', 'G\u0301ęś', 'blad')]):
            ts = kiedy - i * 86400 if i >= 2 else kiedy + i
            db.execute('''INSERT INTO zadania
                        (id,rodzaj,agent,zlecil,kanal,tytul,prompt,stan,start_at,zmieniono_at,zasoby,szukaj)
                        VALUES (?,?,?,?,?,?,?,?,?,?,?,?)''',
                       (klucz, 'panel', agent, 'jarvo', 'panel', tytul, prompt, stan, ts, ts,
                        '["telefon:first"]' if i == 0 else '["pulpit"]', 'zolw' if i >= 2 else 'olx'))
        db.commit()
        return {'root/dane/jarvo/state/os-floty.db': db.serialize()}


def instalacja(app):
    """Układ plików z test_natywne_cli._zainstalowane, bez importowania Jarva lub instalowania usług."""
    lock = json.loads((app / 'vendor/natywne.lock.json').read_bytes())
    pin = lock['hermes']['commit']
    uv = lock['narzedzia']['uv']['wersja']

    def pliki(kat):
        checkout = f'root/program/hermes/{pin[:12]}'
        katalog = f'root/program/narzedzia/uv/{uv}'
        narzedzia = {'uv': {'wersja': uv, 'katalog': str(kat / katalog), 'bin': [str(kat / katalog)], 'env': {}}}
        current = {'app': str(kat / 'app'), 'hermes': str(kat / checkout), 'wersja': 'abc123def456'}
        return {
            f'{checkout}/.git/HEAD': (pin + '\n').encode(),
            f'{checkout}/.venv/bin/python': b'',
            f'{katalog}/uv': f'#!/bin/sh\necho "uv {uv} (atrapa 2026-10-01)"\n'.encode(),
            'home/.local/bin/jarvo': b'#!/bin/sh\n',
            'root/stan/narzedzia.json': json.dumps(narzedzia).encode(),
            'root/program/current.json': json.dumps(current).encode(),
            'root/dane/profiles/jarvo/config.yaml': b'{}',
        }
    return pliki


def przypadki(app, rng):
    for cmd in ('status', 'doctor', 'wiedza status', 'wiedza doctor', 'rutyny status', 'panel siec status'):
        yield cmd.split(), {}
        yield [*cmd.split(), '--json'], {}
    for argv in (['--korzen', 'wzgledny', 'status', '--json'], ['--korzen=trzeci', 'status', '--json'],
                 ['--korzen', 'Michał Żółć', 'status'], ['--korzen', 'Michał Żółć', 'doctor', '--json'],
                 ['panel', 'siec'], ['logs'], ['stan'], ['stan', 'Zadania', 'flota', 'kopia'],
                 ['stan', 'nieznany'], ['stan', 'porty', 'wiedza', 'flota'], ['flota', 'os'],
                 ['flota', 'os', '--json'], ['autostart', 'status']):
        yield argv, {}
    zainstalowana = instalacja(app)
    for argv in (['status'], ['status', '--json'], ['doctor', '--json']):
        yield argv, zainstalowana
    def z_hermesem(kat):
        pliki = zainstalowana(kat)
        python = next(n for n in pliki if n.endswith('/.venv/bin/python'))
        pliki[python] = b'#!/bin/sh\necho 3.53.1\n'
        pliki[python.removesuffix('bin/python') + 'pyvenv.cfg'] = b'version_info = 3.13.17.final.0\n'
        return pliki
    yield ['doctor', '--json'], z_hermesem
    yield ['--korzen', 'inny', 'status', '--json'], {}
    yield ['--korzen', 'nieznany', 'nieznane-polecenie'], {}
    for temat in 'serwis rutyny raporty wiedza flota poczekalnia telefony sprzet porty polecenia'.split():
        yield ['stan', temat], {}
    yield ['stan', 'poczekalnia'], {'root/dane/profiles/jarvo/pending/skills/ab12.json': json.dumps({
        'id': 'ab12', 'subsystem': 'skills', 'summary': 'patch on\nposty', 'created_at': 1797850800}).encode()}
    baza = os_floty(app)
    for opcje in (['--dzien', '2026-11-28'], ['--pelne', 'p:p1'], ['--dzien', '2026-11-28', '--agent', 'op', '--json'],
                  ['--pelne', 'p:nie-ma'], ['--szukaj', 'ZOLW'], ['--szukaj', 'zolw', '--agent', 'op', '--json'],
                  ['--szukaj', '  '], ['--dzien', '2026-02-31'], ['--szukaj', 'Zo\u0301łw']):
        yield ['flota', 'os', *opcje], baza
    logi = {'root/logi/brama.log': ''.join(f'brama {i}\n' for i in range(200)).encode(),
            'root/logi/panel.log': 'panel start\nżółć gotowe\n'.encode(),
            'root/dane/logs/gateway.log': b'hermes brama\n'}
    for opcje in ([], ['brama', '-n', '2'], ['hermes'], ['nieznany'], ['panel', '-n0'], ['-n', '-1'],
                  ['-n', str(2**90)], ['-n', '३'], ['--wiersze=1_0'], ['-n', '2', 'b']):
        yield ['logs', *opcje], logi
    yield ['logs', 'panel', '-f'], logi
    for _ in range(8):
        tekst = ''.join(rng.choices(['ą', '\n', '\r\n', 'G\u0301', '\u2028', '\x85', '\x1c', '\r'], k=40))
        yield ['logs', 'info', '-n', str(rng.randint(1, 25))], {'root/logi/info.log': tekst.encode() + b'\xf0\x9f\x98'}
    for stan in (b'{', b'{"uslugi": {"brama": {"stan":"stop", "kod": 1}}}', b'null'):
        pliki = {'root/stan/nadzorca.json': stan, 'root/stan/ustawienia.json': b'{"JARVO_PANEL_PORT":"19199"}',
                 'root/stan/zatrzymany.json': b'{"wersja":1,"kiedy":"2026-10-25T10:00:00","powod":"jarvo down"}'}
        yield ['status', '--json'], pliki
        yield ['status'], pliki
