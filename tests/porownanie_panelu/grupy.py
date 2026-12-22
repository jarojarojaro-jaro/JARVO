"""Dane wejściowe pozostałych grup HTTP z instalacji archiwalnej."""
import json
import os
import shutil
import random
import sqlite3
import sys
from contextlib import closing
from urllib.parse import quote


def przygotuj(archiwum, home):
    sys.path.insert(0, str(archiwum / 'hq/plugin'))
    import os_floty
    import raporty
    import rozmowy
    stan = home / 'jarvo/state'
    baza = rozmowy.Rozmowy(stan / 'rozmowy.db')
    baza.migruj()
    baza.zamknij()
    with closing(sqlite3.connect(stan / 'rozmowy.db')) as db, db:
        for i in range(60):
            db.execute('INSERT INTO watki (id, tytul, tytul_szukaj, utworzony_at, aktywnosc_at, przypiety, archiwum, '
                       'usuniety_at) VALUES (?,?,?,?,?,?,?,?)',
                       (f'w_{i:021x}', f'Wątek {i}', f'watek {i}', i, i + 1, i % 4 == 2, i % 10 == 3, 5 if i == 4 else None))
    polecenie = home / 'bin/jarvo'
    polecenie.write_text('''#!/bin/sh
[ "$#" = 5 ] && [ "$1 $2 $3" = "flota stop --json" ] && [ "$4" = t_5b554892 ] &&
[ "$5" = "odwołane przyciskiem w panelu" ] || exit 3
case "$(/bin/cat "$HERMES_HOME/scenariusz")" in
blad) exit 2;;
zywe) echo '{"kod":1,"lista_ok":true,"zatrzymane":["a","b"],"zywe":["a.scope"]}'; exit 1;;
ok) echo '{"kod":0,"lista_ok":true,"zatrzymane":["a","b"],"zywe":[]}';;
*) exit 4;;
esac
''')
    polecenie.chmod(0o700)
    start = home / 'jarvo/start.py'
    if os.name == 'nt':
        polecenie.unlink()
        shutil.copyfile(os.environ['PROGRAM_PROBY'], polecenie.with_suffix('.exe'))
        start.write_text("import os,sys,subprocess\nsys.exit(subprocess.call([os.path.join(os.environ['HERMES_HOME'], "
                         "'bin', 'jarvo.exe'), *sys.argv[1:]]))\n")
    else:
        start.write_text("import os,sys\nos.execvp('jarvo', ['jarvo', *sys.argv[1:]])\n")
    with closing(sqlite3.connect(stan / 'raporty.db')) as db, db:
        db.executescript(raporty.SCHEMAT)
        db.execute('ALTER TABLE raporty ADD COLUMN streszczenie TEXT')
        db.execute('ALTER TABLE raporty ADD COLUMN przeglad TEXT')
        for rodzaj, nazwa, plik, ts, tekst in [('jarvo-daily-brief', 'Poranny brief', 'b1', 500, 'Brief'),
                                              ('jarvo-patrol', 'Patrol floty', 'p1', 400, 'Patrol')]:
            db.execute('INSERT INTO raporty VALUES (?, ?, ?, ?, ?, ?, 0, ?, NULL)',
                       (f'jarvo/{rodzaj}/{plik}', 'jarvo', rodzaj, nazwa, ts, tekst,
                        raporty._zapis_streszczenia(tekst, False)))
    with closing(sqlite3.connect(stan / 'os-floty.db')) as db, db:
        db.executescript(os_floty.SCHEMAT)
        for i, (tid, rodzaj, agent, tytul, prompt) in enumerate([
                ('p:p1', 'panel', 'jarvo', 'Oferty', 'Znajdź 5 ofert OLX na telefonie'),
                ('p:p2', 'panel', 'op', 'Wyślij testowy SMS', 'Wyślij testowy SMS'),
                ('p:p6', 'panel', 'jarvo', 'SMS', 'Wyślij SMS do Michała'),
                ('o:op:20261128-093000-482', 'omp', 'op', 'Sprawdź telefon first', 'test'),
                ('r:jarvo/jarvo-daily-brief/a', 'rutyna', 'jarvo', 'Poranny brief', 'Łódź'),
                ('k:t_5b554892', 'karta', 'jarvo-web', 'Strona OLX', 'Zrób stronę'),
                ('k:t_00ff00ff', 'panel', 'jarvo-web', 'Inny rodzaj', 'próba')]):
            db.execute('INSERT INTO zadania (id, rodzaj, agent, zlecil, kanal, tytul, prompt, stan, start_at, '
                       'zasoby, zmieniono_at, szukaj) VALUES (?,?,?,"JARO","panel",?,?,?,?,?,?,?)',
                       (tid, rodzaj, agent, tytul, prompt, 'w_toku' if i % 2 == 0 else 'gotowe', 1795856400 + i,
                        '["telefon:first"]' if i == 0 else '[]', 1795856600, os_floty.normuj(tytul, prompt, '')))


def raporty(c, p):
    url = p + '/raporty'
    obce = {'Sec-Fetch-Site': 'cross-site'}
    c.get(url)
    for rodzaj in ('jarvo-patrol', 'jarvo', '../x'):
        c.get(url, params={'rodzaj': rodzaj})
    c.get(url, headers=obce)
    for dane in ({'do': 500}, [], {'do': 'jutro'}):
        c.post(url + '/przeczytane', content=json.dumps(dane))
    for do, h in ((86400, {}), (90 * 86400, {}), (86400, obce)):
        c.get(url + '/kalendarz', params={'od': 0, 'do': do}, headers=h)
    c.get(url, params={'od': 450, 'przed': 600})
    przeglad = url + '/przeglad'
    c.get(przeglad, params={'od': 0, 'przed': 86400})
    ids = ['jarvo/jarvo-daily-brief/b1']
    for dane in ({'ids': ids, 'stan': 'gotowe'}, {'ids': ids, 'stan': 'zrobione'}, {'ids': [], 'stan': 'gotowe'},
                 {'ids': 'x', 'stan': 'gotowe'}, {'ids': [1], 'stan': 'gotowe'}, {'ids': ['x'] * 101, 'stan': 'gotowe'},
                 {'stan': 'gotowe'}, []):
        c.post(przeglad, content=json.dumps(dane))
    c.get(przeglad, params={'od': 0, 'przed': 3 * 86400})
    c.get(przeglad, params={'od': 0, 'przed': 86400}, headers=obce)
    for stan in (None, 'pominiete', 'gotowe'):
        c.post(przeglad, json={'ids': ids, 'stan': stan})
        c.get(przeglad, params={'od': 0, 'przed': 86400})
    for q in ('limit=0', 'limit=1', 'limit=1.0', 'limit=1_0', 'limit=1.01', 'limit=999999999999999999999999999999',
              'limit=zle', 'od=x', 'od=1&przed=2'):
        c.get(url + '?' + q)
    for dopisek in ('/przeglad', '/kalendarz'):
        c.get(url + dopisek)
        c.get(url + dopisek + '?od=1&do=0&przed=0')
    for sciezka in (przeglad, url + '/przeczytane'):
        for b in (b'{', b'\xf0\x9f', b'"x"', b'null', b''):
            c.post(sciezka, content=b)
    rng = random.Random(2113)
    for _ in range(30):
        c.get(url, params={'od': rng.randint(-600, 700), 'przed': rng.randint(300, 900), 'limit': rng.randint(-1, 150)})


def os_floty(c, p, home):
    url = p + '/flota/os'
    dzien = {'dzien': '2026-11-28'}
    c.get(url, params=dzien)
    c.get(url, params={**dzien, 'agent': 'jarvo-web'})
    for tid in ('p:p1', 'o:op:20261128-093000-482', 'p:nie-ma', '..%2F..', 'r%3Ajarvo%2Fjarvo-daily-brief%2Fa'):
        c.get(url + '/' + tid)
    c.get(url, params={'dzien': 'jutro'})
    c.get(url, headers={'Sec-Fetch-Site': 'cross-site'})
    for q in ({'q': 'wyslij SMS', 'agent': 'jarvo,op'}, {'q': 'x' * 201}, {'q': 'sms', 'agent': 'jarvo,../x'},
              {'q': '  ', **dzien}, {'dzien': '2026-02-30'}, {}, {'q': 'Łódź'}, {'q': 'z\u0307o\u0301łc\u0301'}):
        c.get(url, params=q)
    for tid in ('p:abc', 'k:t_ZZZZ', 'k:t_12', 'k:t_aaaa1111', 'k:t_00ff00ff', 't_5b554892'):
        c.post(f'{url}/{tid}/odwolaj')
    akcja = url + '/k:t_5b554892/odwolaj'
    for scenariusz, status in (('ok', 200), ('zywe', 200), ('blad', 502)):
        (home / 'scenariusz').write_text(scenariusz)
        odp = c.post(akcja)
        assert odp.status_code == status, (scenariusz, odp.status_code, odp.text)
    (home / 'scenariusz').write_text('ok')
    assert c.post(akcja, headers={'sec-fetch-site': 'cross-site'}).status_code == 403
    r = c.build_request('POST', akcja)
    del r.headers['X-Jarvo-Request']
    assert c.send(r).status_code == 403
    assert c.post(akcja).status_code == 200
    rng = random.Random(2114)
    for _ in range(30):
        q = rng.choices(['wyslij', 'łodz', 'Ż', 'oferty', 'SMS', 'telefon', 'na', 'e\u0301', ''], k=rng.randrange(5))
        c.get(url + '?q=' + quote(' '.join(q)))


def rozmowy(c, p):
    for sciezka in ('/agenci', '/rozmowy', '/rozmowcy', '/rozmowy/zly', '/przebiegi/zly',
                    '/rozmowy/w_' + 'f' * 21, '/przebiegi/p_' + 'f' * 21):
        c.get(p + sciezka)
        c.get(p + sciezka, headers={'sec-fetch-site': 'same-site'})
        c.get(p + sciezka, headers={'x-jarvo-silnik': '0'})
    for filtr in ('rozmowy', 'przypiete', 'archiwum', 'kosz', 'zły'):
        for limit in ('0', '1', '3', '50', '-1', str(2**100), '1.0', 'zły'):
            c.get(p + '/rozmowy', params={'filtr': filtr, 'limit': limit})
    for q in ('watek', 'Wątek 2', 'a', 'Z\u0307', '%' * 202, '\U0001f600', '4'):
        c.get(p + '/rozmowy', params={'q': q})
    for przed in ('zły', '1:a', 'p:2:b', '3.0:w_' + '0' * 21):
        c.get(p + '/rozmowy', params={'przed': przed})
    for sciezka in ('/strumien', '/strumien?klient=foo'):
        c.get(p + sciezka)
    for klient in ('k_123456', 'zly'):
        for dane in ({}, {'watki': ['w_' + 'f' * 21]}, [], {'sesje': 'x'}, {'panele': [1]}):
            c.post(f'{p}/strumien/{klient}/subskrypcje', json=dane)
    w = p + '/rozmowy/w_' + '0' * 20 + '1'
    for sufiks in ('/os', '/os?przed=zly', '/os?po=zly', '/os?limit=1.0', '/krok', '/krok?ref=zly',
                   '/podagenci', '/podagenci/deleg_x/0', '/eksport'):
        c.get(w + sufiks)
        c.get(w + sufiks, headers={'sec-fetch-site': 'cross-site'})
    for q in ('', '?rozmowcy=obcy', '?agenci=obcy', '?pozostale=1'):
        c.get(p + '/eksport/rozmowy' + q)
    for dane in ({'tytul': ' '}, {'tytul': 'a' * 121}, {'przypiety': True}, {'tytul': 'Łódź e\u0301'},
                 {'archiwum': True}, {'archiwum': False}, {'przypiety': False}):
        c.patch(w, json=dane)
    for dane in ({}, {'do_at': -1}, {'do_at': 800}):
        c.post(w + '/przeczytane', json=dane)
    c.delete(w + '?praca=zle')
    c.delete(w)
    c.post(w + '/przywroc')
    for sciezka in (p + '/rozmowy', w + '/wiadomosci', w + '/przeczytane'):
        for dane in (b'{', b'[]', b'null', b'\"\\xf0\\x9f'):
            c.post(sciezka, content=dane, headers={'content-type': 'application/json'})
    c.post(p + '/rozmowy', json={'koordynator': 'obcy'})
    c.patch(p + '/rozmowcy/zly', json={'kolejnosc': 18})
    for url in (w + '/licznik', p + '/rozmowy/zly/licznik', p + '/rozmowy/zly/opcje', p + '/komendy',
                p + '/komendy?watek=zly', p + '/opcje', w + '/opcje'):
        c.get(url)
        c.get(url, headers={'sec-fetch-site': 'cross-site'})
    for dane in ({}, {'tekst': 'x'}, {'tekst': '/model', 'klucz': 'x', 'watek_id': 'zly'}):
        c.post(p + '/komendy', json=dane)
    for pid in ('p_00000000000000000000a', 'zly'):
        for akcja in ('stop', 'zatrzymaj', 'anuluj', 'wyslij', 'wyslij-teraz', 'ponow', 'dopisz', 'zgoda'):
            url = f'{p}/przebiegi/{pid}/{akcja}'
            dane = {'wybor': 'raz', 'request_id': 'a'} if akcja == 'zgoda' else {'tekst': 'Łódź'}
            c.post(url, json=dane)
            c.post(url, json=dane, headers={'sec-fetch-site': 'cross-site'})
            if akcja in ('dopisz', 'zgoda'):
                for body in (b'{', b'null', b'[]', b'{}', b'\xf0\x9f', b'{"tekst":123}', b'{"wybor":true}'):
                    c.post(url, content=body, headers={'content-type': 'application/json'})
