"""Porównanie po HTTP: porownaj.py <git archive c69cbc2b> <jarvo-panel> <zegar.so>."""
import ast
import hashlib
import http.client
import io
import zipfile
import json
import os
import random
import secrets
import select
import shutil
import socket
import sqlite3
import subprocess
import sys
import tempfile
import time
from statistics import median
from collections import Counter
from contextlib import closing, contextmanager
from pathlib import Path
from types import SimpleNamespace
from urllib.parse import quote

import httpx
import dodatki
import grupy
import montaz
import pokrycie
import wiedza
import zdarzenia
import wejscie
import zasoby

P = '/api/plugins/jarvo-hq'


def funkcja(archiwum, plik, nazwa, **otoczenie):
    """Wykonujemy ciało wskazanego testu bez ładowania conftestu ani żywej instalacji."""
    p = archiwum / 'tests' / plik
    drzewo = ast.parse(p.read_text(), str(p))
    f = next(n for n in drzewo.body if isinstance(n, ast.FunctionDef) and n.name == nazwa)
    f.decorator_list.clear()
    exec(compile(ast.Module(body=[f], type_ignores=[]), str(p), 'exec'), otoczenie)
    return otoczenie[nazwa]


def instalacja(home):
    (home / 'jarvo/state').mkdir(parents=True)
    plugin = home / 'plugins/jarvo-hq/dashboard'
    plugin.mkdir(parents=True)
    (plugin / 'fleet.json').write_text(json.dumps({'agents': [{'name': 'jarvo', 'handle': 'jarvo',
                                                               'aliasy': ['jarvo'], 'short': 'Jarvo'}]}))
    (home / 'jarvo/state/agenci.json').write_text(json.dumps({
        'test-e2e-a': {'handle': 'teste2ea', 'nazwa': 'Test A', 'test': True},
        'test-e2e-b': {'handle': 'teste2eb', 'nazwa': 'Test B', 'test': True}}))
    (home / 'bin').mkdir()


def losuj_zadania(home, klient):
    rng = random.Random(2112)
    ids = [f't_{n:04x}' for n in range(49)]
    teksty = ['Zażółć gęślą jaźń', 'z\u0307o\u0301łc\u0301', 'a' * 1599 + '\U0001f600',
              ' \n\t' + 'ę' * 402, str(2**100), '4111 1111 1111 1111', '']
    with closing(sqlite3.connect(home / 'kanban.db')) as db, db:
        for n, tid in enumerate(ids, 3):
            t = rng.choice(teksty)
            status = rng.choice(['running', 'review', 'done', 'archived', 'blocked', 'ready'])
            db.execute('INSERT INTO tasks VALUES (?,?,?,?,?,?,?,?,?,?)',
                       (tid, t, 'test-e2e-a', status, 1, 2, 2**60, 4, n, None))
            meta = rng.choice(['{', '[]', 'null', json.dumps({'artifacts': ['wynik/ł.txt', 'x/', 'wynik/ł.txt']})])
            db.execute('INSERT INTO task_runs VALUES (?,?,?,?,?,?,?,?,?)',
                       (n, tid, 'test-e2e-a', status, 1, None, None, t, meta))
            db.execute('INSERT INTO task_events VALUES (NULL,?,?,?,?,?)',
                       (tid, n, rng.choice(['heartbeat', 'gave_up', 'blocked']), json.dumps({'note': t, 'reason': t}), 3))
    for tid in ids:
        klient.get(f'{P}/karty/{tid}')
    for n in (0, 1, 39, 40, 41, len(ids)):
        klient.get(f'{P}/karty', params={'id': ','.join(ids[:n])})
    for _ in range(65):
        mix = rng.choices(ids + teksty + [' t_0000abcd ', 't_fff', 't_' + '1' * 33], k=rng.randrange(50))
        klient.get(f'{P}/karty', params={'id': ','.join(mix)})
    for sufiks in ('', '?id=t_0000&id=t_0001', '?id=t_0000%2Ct_0000', '/t_0000%20', '/%74_0000',
                   '/%F0%9F%98', '?id=%F0%9F%98,t_0001', '/' + quote('żółć'), '/t_0000abcd', '/t_0000%2Fx'):
        klient.get(f'{P}/karty{sufiks}')
    for wartosc in ('same-origin', 'none', 'SAME-ORIGIN', 'same-site', 'cross-site', 'null', ''):
        for url in ('/karty', '/karty/zle', '/karty/t_0001'):
            klient.get(P + url, headers={'sec-fetch-site': wartosc})
    for url in ('/karty', '/karty/t_0000abcd', '/karty/nie/ma'):
        for metoda in ('POST', 'HEAD', 'DELETE'):
            klient.request(metoda, P + url)
    for url in ('/karty', '/karty/zle'):
        klient.get(P + url, headers={'x-jarvo-silnik': '0'})
        klient.get(P + url, headers={'x-jarvo-silnik': '0', 'sec-fetch-site': 'cross-site'})
        klient.request('GET', P + url, content=b'{"id":"\xf0\x9f', headers={'content-type': 'application/json'})


def pliki(home):
    def dane(p):
        if p.is_symlink():
            return os.readlink(p)
        if p.is_file():
            with p.open('rb') as f:
                return hashlib.file_digest(f, 'sha256').hexdigest()
    return {str(p.relative_to(home)): (p.lstat().st_mode, dane(p)) for p in home.rglob('*')}


def roznica(a, b):
    if isinstance(a, bytes) and isinstance(b, bytes):
        i = next((i for i, (x, y) in enumerate(zip(a, b)) if x != y), min(len(a), len(b)))
        start = max(i - 55, 0)
        return f'bajt {i}, rozmiary {len(a)}, {len(b)}: {a[start:i+95]!r} / {b[start:i+95]!r}'
    return f'{str(a)[:500]} / {str(b)[:500]}'


def odpowiedz(r):
    return r.status_code, sorted((k.lower(), v) for k, v in r.headers.raw), r.content


def porownaj_wyjatek(req, a, b, wyjatki):
    """Jawne wyjątki porównania dla pól zależnych od procesu (raportowane w POKRYCIE-TRAS.md).
    Zwraca True, gdy poza wymienionym polem odpowiedzi są identyczne."""
    if req.url.path == '/api/plugins/jarvo-hq/app/mozg/narzedzia':
        if a[0] != b[0]:
            return False
        ha = [(k, v) for k, v in a[1] if k not in (b'content-length', 'content-length')]
        hb = [(k, v) for k, v in b[1] if k not in (b'content-length', 'content-length')]
        if ha != hb:
            return False
        try:
            ja, jb = json.loads(a[2]), json.loads(b[2])
        except ValueError:
            return False
        if not isinstance(ja, dict) or not isinstance(jb, dict):
            return False
        ja.pop('sprawdzam', None)
        jb.pop('sprawdzam', None)
        if ja == jb:
            wyjatki.append((req.method, req.url.path, 'sprawdzam (wyścig wątku prób narzędzi)'))
            return True
    if req.url.path == '/api/plugins/jarvo-hq/health':
        if a[0] != b[0]:
            return False
        ha = [(k, v) for k, v in a[1] if k not in (b'content-length', 'content-length')]
        hb = [(k, v) for k, v in b[1] if k not in (b'content-length', 'content-length')]
        if ha != hb:
            return False
        try:
            ja, jb = json.loads(a[2]), json.loads(b[2])
        except ValueError:
            return False
        if not isinstance(ja, dict) or not isinstance(jb, dict):
            return False
        for pole in ('pid', 'czytnik', 'schemat_hermesa'):
            if pole in ja and pole in jb:
                ja.pop(pole)
                jb.pop(pole)
        if ja == jb:
            wyjatki.append((req.method, req.url.path, 'pid/czytnik/schemat_hermesa (pola procesu wyroczni)'))
            return True
    if req.url.path == '/api/plugins/jarvo-hq/diag/profil' and req.method == 'GET':
        if a[0] != b[0] or a[0] != 200:
            return False
        ha = [(k, v) for k, v in a[1] if k not in (b'content-length', 'content-length')]
        hb = [(k, v) for k, v in b[1] if k not in (b'content-length', 'content-length')]
        if ha != hb:
            return False
        try:
            ja, jb = json.loads(a[2]), json.loads(b[2])
        except ValueError:
            return False
        if not isinstance(ja, dict) or not isinstance(jb, dict) or set(ja) != set(jb):
            return False
        if all(isinstance(ja.get(k), list) and isinstance(jb.get(k), list) for k in ('watki', 'stosy', 'funkcje')) \
                and isinstance(ja.get('probki'), (int, float)) and isinstance(jb.get('probki'), (int, float)):
            wyjatki.append((req.method, req.url.path, 'probki i czasy CPU (dynamiczny profil)'))
            return True
    return False


@contextmanager
def serwer(program, env, katalog, skutki=None, home=None):
    wyniki = []
    ostatni = None
    with tempfile.TemporaryFile(dir=katalog) as dziennik, subprocess.Popen(
            program, env=env, cwd=katalog, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=dziennik) as proces:
        try:
            adres = proces.stdout.readline()
            if adres != f"127.0.0.1:{env['JARVO_PANEL_PORT']}\n".encode():
                raise RuntimeError(adres, proces.communicate(timeout=5))
            def przed(r):
                nonlocal ostatni
                przed.czas = time.monotonic()
                przed.zadanie = (r.method, r.url.path)
                if skutki is not None and home is not None:
                    ostatni = pliki(home)
            def nagraj(r):
                nonlocal ostatni
                if r.headers.get('content-type', '').startswith('text/event-stream'):
                    return
                czas = time.monotonic() - getattr(przed, 'czas', time.monotonic())
                if czas > 2:
                    print(f'  wolne żądanie {przed.zadanie[0]} {przed.zadanie[1]}: {czas:.1f}s', file=sys.stderr)
                if 'content-encoding' in r.headers:
                    wyniki.append((r.request, (r.status_code, sorted((k.lower(), v) for k, v in r.headers.raw),
                                                b''.join(r.iter_raw()))))
                else:
                    r.read()
                    wyniki.append((r.request, odpowiedz(r)))
                if ostatni is not None:
                    nowy = pliki(home)
                    zmienione = sorted(p for p in ostatni.keys() | nowy.keys() if ostatni.get(p) != nowy.get(p))
                    skutki.append((r.request.method, r.request.url.raw_path, zmienione))
                    ostatni = nowy
            with httpx.Client(base_url='http://' + adres.decode().strip(), trust_env=False, timeout=180.0,
                              headers={'X-Hermes-Session-Token': env['JARVO_PANEL_KEY'], 'X-Jarvo-Request': '1'},
                              event_hooks={'request': [przed], 'response': [nagraj]}) as klient:
                klient.pid_serwera = proces.pid
                yield klient, wyniki
        finally:
            out, _ = proces.communicate(timeout=10)
            dziennik.seek(0)
            err = dziennik.read()
            wyniki.append((None, (proces.returncode, adres + out, err)))
            diagnostyka = katalog / 'diagnostyka.log'
            if diagnostyka.is_file():
                print('DIAGNOSTYKA:\n' + diagnostyka.read_text(encoding='utf-8'), file=sys.stderr)
                diagnostyka.unlink()
            if sys.exc_info()[0]:
                print('Błąd po', len(wyniki) - 1, 'żądaniach:', program[0], proces.returncode, err[-3000:], file=sys.stderr)


def pamiec_kib(pid):
    if sys.platform == 'darwin':
        return int(subprocess.check_output(['ps', '-o', 'rss=', '-p', str(pid)]))
    if os.name == 'nt':
        import ctypes as c
        from ctypes import wintypes as w
        kernel = c.WinDLL('kernel32', use_last_error=True)
        kernel.OpenProcess.restype = w.HANDLE
        uchwyt = w.HANDLE(kernel.OpenProcess(0x410, False, pid))
        try:
            class Liczniki(c.Structure):
                _fields_ = [('cb', w.DWORD), ('faults', w.DWORD), ('peak', c.c_size_t),
                            ('rss', c.c_size_t), ('reszta', c.c_size_t * 6)]
            dane = Liczniki()
            if not c.WinDLL('psapi').GetProcessMemoryInfo(uchwyt, c.byref(dane), c.sizeof(dane)):
                raise c.WinError()
            return dane.rss // 1024
        finally:
            kernel.CloseHandle(uchwyt)
    stat = Path(f'/proc/{pid}/status').read_text()
    return int(next(line.split()[1] for line in stat.splitlines() if line.startswith('VmRSS:')))


def pomiar(klient, proces, nazwa):
    # To samo połączenie co w porównaniu. Odpowiedzi pomiaru także podlegają kontroli.
    for url in ('/karty', '/raporty', '/flota/os?dzien=2026-11-28', '/rozmowy',
                '/rozmowy/w_' + '0' * 20 + '1/os', '/rozmowy/w_' + '0' * 20 + '1/licznik',
                '/aplikacje', '/host', '/mozg/zrodla', '/edit/dzwieki', '/app'):
        czasy = []
        for _ in range(11):
            start = time.perf_counter_ns()
            r = klient.get(P + url)
            czasy.append(time.perf_counter_ns() - start)
            r.raise_for_status()
        rss = pamiec_kib(proces)
        print(f'{nazwa} {url}: mediana {median(czasy)/1e6:.3f} ms, RSS {rss} KiB')


def dzielony_post(port, klucz, wyniki):
    # Po odrzuceniu zapisu drugie żądanie musi przejść po tym samym połączeniu,
    # nawet gdy ciało pierwszego dociera osobnym pakietem.
    with closing(http.client.HTTPConnection('127.0.0.1', port, timeout=5)) as pol:
        pol.connect()
        gniazdo = pol.sock
        for metoda, adres, status in (('POST', '/edit/nle', 403), ('GET', '/karty', 200)):
            naglowki = {'X-Hermes-Session-Token': klucz, 'Accept-Encoding': 'identity'}
            if metoda == 'POST':
                naglowki.update({'Sec-Fetch-Site': 'cross-site', 'Content-Type': 'application/json'})
            req = httpx.Request(metoda, f'http://127.0.0.1:{port}{P}{adres}', headers=naglowki,
                                content=b'{}' if metoda == 'POST' else None)
            pol.putrequest(metoda, P + adres, skip_host=True, skip_accept_encoding=True)
            for k, v in req.headers.items():
                pol.putheader(k, v)
            pol.endheaders()
            if req.content:
                select.select([gniazdo], [], [], 0.05)
                pol.send(req.content)
            odp = pol.getresponse()
            dane = odp.read()
            assert odp.status == status and pol.sock is gniazdo
            wyniki.append((req, (odp.status, sorted((k.lower(), v) for k, v in odp.getheaders()), dane)))


def zrodla_mozgu(archiwum, home, klient):
    """Oryginalne testy zmieniają konfigurację i graf pomiędzy zapytaniami."""
    import mozg_zrodla
    plik = 'test_mozg_zrodla.py'
    konfig = home / 'jarvo/konfig/mozg.json'
    pierwotny = konfig.read_bytes()
    graf = funkcja(archiwum, plik, '_graf_operatora', json=json)
    def get(adres, **opcje):
        return klient.get(P + adres, **opcje)
    def pobierz_graf(klucz):
        return get('/mozg/' + klucz).raise_for_status().json()
    wejscie = (SimpleNamespace(get=get), konfig, SimpleNamespace(graf=pobierz_graf))
    for nazwa in ('bez_konfiguracji_tylko_skarbiec', 'zrodlo_z_konfiguracji_bez_sciezki_w_odpowiedzi',
                  'czesci_mozgu_z_konfiguracji', 'zly_brakujacy_i_zmieniony_plik', 'odczyt_tylko_z_panelu',
                  'pelna_tresc_notatki_tylko_z_katalogu_zrodla'):
        konfig.unlink(missing_ok=True)
        test = funkcja(archiwum, plik, 'test_' + nazwa, json=json, MZ=mozg_zrodla, _graf_operatora=graf)
        if 'tmp_path' in test.__code__.co_varnames:
            tmp = home / nazwa
            tmp.mkdir()
            test(wejscie, tmp)
        else:
            test(wejscie)
    konfig.write_bytes(pierwotny)


def walidacja_rozmow(archiwum, panel, oryginal, env, katalog):
    # Osobna, początkowo pusta instalacja jak w teście tras. Brak bramy i działających agentów.
    env = dict(env)
    env.pop('POROWNANIE_LOS', None)
    dom = katalog / 'walidacja'
    instalacja(dom)
    zasoby.przygotuj(archiwum, dom)
    import rozmowy
    baza = rozmowy.Rozmowy(dom / 'jarvo/state/rozmowy.db')
    baza.migruj()
    baza.zamknij()
    shutil.copytree(dom, katalog / 'walidacja-py', symlinks=True)
    env = dict(env, HERMES_HOME=str(dom), JARVO_REPO=str(dom), PATH=str(dom / 'bin'))
    test = funkcja(archiwum, 'test_silnik_rozmow.py', 'test_trasy_bledy_i_walidacja', P=P)
    with serwer([str(panel)], env, katalog) as (k, rust):
        def wyslij(wid, tekst, **kw):
            return k.post(f'{P}/rozmowy/{wid}/wiadomosci', json={'tekst': tekst, 'klucz': secrets.token_hex(6), **kw})
        test(SimpleNamespace(k=k, wyslij=wyslij))
    utworzony, = [json.loads(dane[2])['watek']['id'] for req, dane in rust if req and dane[0] == 201]
    po_rust = pliki(dom)
    dom.rename(katalog / 'walidacja-rs')
    (katalog / 'walidacja-py').rename(dom)
    with serwer(oryginal, dict(env, POROWNANIE_LOS=utworzony[-8:]), katalog) as (k, python):
        for req, _ in rust[:-1]:
            k.send(req)
    for i, ((_, a), (_, b)) in enumerate(zip(python, rust, strict=True)):
        assert a == b, (i, str(a)[:500], str(b)[:500])
    assert po_rust == pliki(dom)
    assert rust[-1][1][0] == 0
    print(f'Walidacja i cykl rozmowy: {len(rust)-1} żądań z pytest, różnice HTTP/proces i plików: 0')


def rozruch(panel, env, katalog):
    home = katalog / 'silnik'
    instalacja(home)
    osobne = dict(env, HERMES_HOME=str(home), JARVO_REPO=str(home), PATH=str(home / 'bin'),
                  JARVO_E2E='0', JARVO_PANEL_OBSERWATOR='1', JARVO_PREVIEW_PORT='0')
    with serwer([str(panel)], osobne, katalog) as (k, wyniki):
        stan = k.get(P + '/health').raise_for_status().json()
        assert stan['pid'] == k.pid_serwera and stan['silnik'] == 'ok'
        # Synchronizacja zakłada stały wątek Jarva, poza listą zwykłych rozmów.
        assert stan['rozmowy']['db_ok'] and stan['rozmowy']['watki'] == 1, stan
        assert stan['rozmowy']['limit'] == 3 and stan['obserwator']['bledy'] == 0
        assert k.post(P + '/e2e/limit', json={'limit': 1}).status_code == 404
        assert k.get(P + '/rozmowy').raise_for_status().json()['watki'] == []
        assert k.post(P + '/rozmowy', json={'tytul': 'Żółć'}).status_code == 201
        assert k.get(P + '/health').raise_for_status().json()['rozmowy']['watki'] == 2
    assert wyniki[-1][1][0] == 0 and b'panicked' not in wyniki[-1][1][2]
    with serwer([str(panel)], osobne, katalog) as (k, wyniki):
        watki = k.get(P + '/rozmowy').raise_for_status().json()['watki']
        assert [w['tytul'] for w in watki] == ['Żółć']
    assert wyniki[-1][1][0] == 0 and b'panicked' not in wyniki[-1][1][2]
    print('Silnik i obserwator: rozruch, zapis pustej rozmowy, zamknięcie i odczyt po restarcie OK')


def proba(archiwum, panel, zegar, katalog):
    home = katalog / 'dane'
    instalacja(home)
    grupy.przygotuj(archiwum, home)
    zasoby.przygotuj(archiwum, home)
    montaz.przygotuj(home)
    wiedza.przygotuj(home)
    dodatki.przygotuj(archiwum, home)
    shutil.copytree(home, katalog / 'drugi', symlinks=True)
    with socket.socket() as gniazdo:
        gniazdo.bind(('127.0.0.1', 0))
        port = gniazdo.getsockname()[1]
        with socket.socket() as podglad:
            podglad.bind(('127.0.0.1', 0))
            port_podgladu = podglad.getsockname()[1]
    pythonpath = os.pathsep.join(x for x in (str(Path(__file__).with_name('zegar')), os.environ.get('PYTHONPATH', '')) if x)
    jarvo_bin = home / 'bin' / ('jarvo.exe' if os.name == 'nt' else 'jarvo')
    env = dict(PATH=str(home / 'bin'), HOME=str(katalog), HERMES_HOME=str(home), JARVO_PANEL_PORT=str(port),
               JARVO_PANEL_KEY=secrets.token_hex(32), JARVO_REPO=str(home), JARVO_BIN=str(jarvo_bin),
               JARVO_LOOKI=str(archiwum / 'profiles/jarvo-wideo/scripts/looki'),
               JARVO_E2E='1', TZ='UTC', PYTHONUTF8='1',
               LANG='C.UTF-8', PYTHONDONTWRITEBYTECODE='1', LD_LIBRARY_PATH=os.environ.get('LD_LIBRARY_PATH', ''),
               PYTHONPATH=pythonpath, ZEGAR_PROBY='1', JARVO_HERMES_PYTHON=sys.executable,
               JARVO_HQ_API_BASE='http://127.0.0.1:1', JARVO_HQ_MAX_PRZEBIEGOW='3',
               JARVO_NARZEDZIA=str(home / 'jarvo/narzedzia'), JARVO_PREVIEW_PORT=str(port_podgladu),
               JARVO_REACTOR_URL='http://127.0.0.1:1/json',
               JARVO_TOOLS_PYTHON=sys.executable if os.name == 'nt' else str(home / 'bin/python-numpy'),
               PI_CODING_AGENT_DIR=str(home / 'omp'), DISPLAY=':0', POROWNANIE_EPOKA='123456',
               POROWNANIE_LOS='aaaaaaaa,bbbbbbbb,cccccccc,dddddddd,eeeeeeee,ffffffff,11111111,22222222')
    if zegar:
        env['LD_PRELOAD'] = str(zegar)
    else:
        env['ZEGAR_PROBY'] = '1'
        for nazwa in ('DYLD_LIBRARY_PATH', 'SQLITE_PROBY', 'SYSTEMROOT', 'PATHEXT', 'WINDIR'):
            if nazwa in os.environ:
                env[nazwa] = os.environ[nazwa]
        if os.name == 'nt':
            env.update(USERPROFILE=str(katalog), TEMP=str(katalog), TMP=str(katalog))
            env['PROGRAM_FOLDERU'] = str(home / 'bin/folder.exe')
        if sys.platform == 'darwin':
            env['PROGRAM_FOLDERU'] = str(home / 'bin/folder')
    test = funkcja(archiwum, 'test_silnik_rozmow.py', 'test_karty_pracy_z_tablicy', P=P)
    oryginal = [sys.executable, str(Path(__file__).with_name('fastapi_hq.py').resolve()), str(archiwum)]
    skutki = []
    srv_http, port_http = dodatki.serwer_http()
    for program in (oryginal, [str(panel)]):
        with serwer(program, env, katalog, skutki if program is oryginal else None,
                    home if program is oryginal else None) as (klient, wyniki):
            # Wyrocznia ma jedną pętlę ASGI. Zamknij osobne gniazdo przed otwarciem puli HTTPX.
            dzielony_post(port, env['JARVO_PANEL_KEY'], wyniki)
            klient.get(P + '/karty?id=t_0000')
            klient.get(P + '/karty/t_0000')
            if program is oryginal:
                przed_testem = len(wyniki)
                test(SimpleNamespace(home=home, k=klient))
                nagrane = [r for r, _ in wyniki[przed_testem:]]
                shutil.copy2(home / 'kanban.db', katalog / 'kanban.poczatkowy')
            else:
                (katalog / 'kanban.poczatkowy').rename(home / 'kanban.db')
                for r in nagrane:
                    klient.send(r)
            losuj_zadania(home, klient)
            grupy.raporty(klient, P)
            grupy.os_floty(klient, P, home)
            grupy.rozmowy(klient, P)
            zasoby.seria(klient, P, home)
            montaz.seria(klient, P, home)
            wiedza.seria(klient)
            dodatki.seria(klient, P, home, port_http)
            zrodla_mozgu(archiwum, home, klient)
            pomiar(klient, klient.pid_serwera, 'FastAPI' if program is oryginal else 'Axum')
        if program is oryginal:
            wzor = wyniki
            dysk = pliki(home)
            home.rename(katalog / 'pierwszy')
            (katalog / 'drugi').rename(home)
            skutki_wzor = list(skutki)
    srv_http.shutdown()
    srv_http.server_close()
    wyjatki = []
    roznice = 0
    for n, ((req, a), (req_b, b)) in enumerate(zip(wzor, wyniki, strict=True)):
        if req and (req.method, req.url, req.headers, req.content) != (req_b.method, req_b.url, req_b.headers, req_b.content):
            print(n, 'różne żądania', req.method, req.url.path, req_b.method, req_b.url.path)
            roznice += 1
        if a != b and req and porownaj_wyjatek(req, a, b, wyjatki):
            continue
        if a != b:
            roznice += 1
            if roznice <= 15:
                print(n, f'{req.method} {str(req.url)[:100]}' if req else 'proces')
                if req and a[2].startswith(b'PK\x03\x04') and b[2].startswith(b'PK\x03\x04'):
                    with zipfile.ZipFile(io.BytesIO(a[2])) as z1, zipfile.ZipFile(io.BytesIO(b[2])) as z2:
                        for i, (x, y) in enumerate(zip(z1.infolist(), z2.infolist())):
                            if x.compress_size != y.compress_size or x.CRC != y.CRC or x.filename != y.filename:
                                print('ZIP', i, 'te same dane:', z1.read(x) == z2.read(y), 'te same nazwy:',
                                      x.filename == y.filename, 'długości:', x.compress_size, y.compress_size)
                for pole, stare, nowe in zip(('status', 'nagłówki', 'ciało') if req else ('kod', 'stdout', 'stderr'), a, b):
                    if stare != nowe:
                        print(pole, roznica(stare, nowe))
    if 'PROGRAM_FOLDERU' in env:
        plik = home / 'jarvo/workspaces/raport Łódź/wynik.txt'
        if os.name == 'nt':
            explorer = Path(env['SYSTEMROOT']) / 'explorer.exe'
            assert (home / 'folder.argv').read_text() == f'"{explorer}" /select,"{plik}"'
        else:
            assert (home / 'folder.argv').read_text().splitlines() == ['/usr/bin/open', '-R', str(plik)]
    drugi = pliki(home)
    zmiany = [p for p in dysk.keys() | drugi.keys() if dysk.get(p) != drugi.get(p)]
    for p in zmiany:
        if p in dysk and p in drugi and not p.endswith('.db'):
            print(p, 'tryby', oct(dysk[p][0]), oct(drugi[p][0]))
            if Path(p).suffix in {'.fcpxml', '.otio', '.srt', '.vtt'} and not (home / p).is_symlink():
                print(roznica((katalog / 'pierwszy' / p).read_bytes(), (home / p).read_bytes()))
        if p == 'jarvo/workspaces/montaż/klip.otio' and p in dysk and p in drugi:
            from difflib import unified_diff
            a = (katalog / 'pierwszy' / p).read_text().splitlines()
            b = (home / p).read_text().splitlines()
            print('\n'.join(unified_diff(a, b, 'FastAPI', 'Axum', n=1, lineterm=''))[:3000])
        if p.endswith('.db') and p in dysk and p in drugi:
            a = (katalog / 'pierwszy' / p).read_bytes()
            b = (home / p).read_bytes()
            inne = [i for i, (x, y) in enumerate(zip(a, b)) if x != y]
            print(p, 'rozmiary', len(a), len(b), 'różne bajty', len(inne), inne[:16],
                  'SQLite', int.from_bytes(a[96:100]), int.from_bytes(b[96:100]))
            if inne:
                i = inne[0]
                print('  A', repr(a[max(0, i-80):i+140]))
                print('  B', repr(b[max(0, i-80):i+140]))
                for j in inne[1:]:
                    if j > i + 40:
                        print('  A2', repr(a[max(0, j-40):j+80]))
                        print('  B2', repr(b[max(0, j-40):j+80]))
                        break
                try:
                    dane = []
                    for lbl, plik in (('A', katalog / 'pierwszy' / p), ('B', home / p)):
                        con = sqlite3.connect(f'file:{plik}?mode=ro', uri=True)
                        dane.append({r[0]: r[1:] for r in con.execute('select sciezka, mtime, rozmiar, slowa from pliki').fetchall()})
                        con.close()
                    for k in sorted(dane[0]):
                        if dane[0][k] != dane[1].get(k):
                            print('  PLIKI', k, dane[0][k], dane[1].get(k))
                except Exception as exc:
                    print('  dbg', type(exc).__name__, exc)
    if 'skrypty.log' in zmiany:
        a = (katalog / 'pierwszy' / 'skrypty.log').read_text(encoding='utf-8') if (katalog / 'pierwszy' / 'skrypty.log').is_file() else ''
        b = (home / 'skrypty.log').read_text(encoding='utf-8') if (home / 'skrypty.log').is_file() else ''
        print('SKRYPTY.LOG RÓŻNICE:\n  PY:', repr(a), '\n  RS:', repr(b))
    skrypty_log = home / 'skrypty.log'
    assert skrypty_log.is_file(), 'brak skrypty.log: atrapa jarvo/projekt/film nie została uruchomiona'
    skrypty_tresc = skrypty_log.read_text(encoding='utf-8')
    assert 'projekt\tefekt\t' in skrypty_tresc and 'film\tlektor\t' in skrypty_tresc, skrypty_tresc
    print(f'HTTP: {len(wzor)-1}, zadania z pytest: {len(nagrane)}, statusy: {Counter(x[0] for _, x in wzor[:-1])}, '
          f'różnice HTTP/proces: {roznice}, różnice plików: {zmiany}')
    if wyjatki:
        print('WYJĄTKI POLA:', sorted(set(wyjatki)))
    pokrycie.raport(archiwum, wzor, skutki_wzor,
                    Path(os.environ['JARVO_POKRYCIE']) if os.environ.get('JARVO_POKRYCIE') else None)
    bledy_http = roznice or zmiany or wzor[-1][1][0]

    # Nowy start: losową epokę z hello podajemy wyroczni, nie zmieniamy ani bajtu w odpowiedziach.
    with serwer([str(panel)], env, katalog) as (klient, rust):
        epoka = zdarzenia.seria(klient, P, rust)
    po_rust = pliki(home)
    home.rename(katalog / 'drugi')
    (katalog / 'pierwszy').rename(home)
    with serwer([*oryginal, epoka], env, katalog) as (klient, python):
        zdarzenia.seria(klient, P, python)
    for n, ((req, a), (req_b, b)) in enumerate(zip(python, rust, strict=True)):
        if req:
            assert (req.method, req.url, req.headers, req.content) == (req_b.method, req_b.url, req_b.headers, req_b.content)
        assert a == b, (n, a, b)
    assert po_rust == pliki(home)
    print(f'SSE i wznowienia: {len(rust)-1} żądań, różnice HTTP/proces i plików: 0')
    wejscie.sprawdz(serwer, panel, env, katalog, archiwum)
    walidacja_rozmow(archiwum, panel, oryginal, env, katalog)
    rozruch(panel, env, katalog)
    if bledy_http:
        raise SystemExit(1)


if __name__ == '__main__':
    with tempfile.TemporaryDirectory() as tmp:
        proba(Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve(),
              Path(sys.argv[3]).resolve() if len(sys.argv) > 3 else None, Path(tmp).resolve())
