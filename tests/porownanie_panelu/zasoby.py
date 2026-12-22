"""Trasy bez uruchamiania usług w tle z plugin_api i tymczasowa flota na dysku."""
import ast
import asyncio
import gzip
import importlib.util
import json
from collections.abc import Callable, Iterable, Mapping
from typing import Any
import logging
import os
import re
import sys
import time

import httpx
from pathlib import Path
from types import SimpleNamespace
from urllib.parse import quote


def dolacz(archiwum, router, home, silnik, hub, m):
    import aplikacja
    import animacja as anim
    import glos
    import limity
    import lokalne
    m.lokalne = lokalne
    import mozg
    m.mozg = mozg
    import podpowiedzi
    import prace
    import raporty
    import siec
    import trasy_aplikacji
    m.aplikacja, m.glos, m.podpowiedzi, m.prace = aplikacja, glos, podpowiedzi, prace
    import aplikacje_agentow
    import hq_core
    import mozg_zrodla
    import ochrona
    import przenosne
    import sciezki
    import trasy_rozmow
    from fastapi import HTTPException, Request
    from fastapi.responses import FileResponse, JSONResponse, Response
    plugin = home / 'plugins/jarvo-hq/dashboard'
    p = archiwum / 'hq/plugin/plugin_api.py'
    drzewo = ast.parse(p.read_text(), str(p))
    funkcje = {'file', 'reveal', '_otworz_folder', 'host_info', '_przyjmij', 'upload', '_zasob', 'zasoby',
               '_port_podgladu', '_update_state', '_praca', '_po_pracy', 'update_status', '_blad_update', 'update_request',
               'reactor', 'health', 'diag_profil', '_api_target', '_zdrowie_rozmow', '_read_env', '_sessions',
               '_save_sessions', '_api_error', 'session_id_from', '_pisanie_mlx'}
    funkcje.update({'_hello', '_wersja_paczki', '_log_hq'})
    funkcje.update({'_cached', '_fleet', '_agent', 'chat_send'})
    funkcje.update({'_adres_podgladu', '_klasa_serwera', 'nasluch', '_preview_handler', '_zapisz_info_podgladu',
                    '_start_preview', 'site', 'anim_info'})
    for warunek in drzewo.body:
        if isinstance(warunek, ast.If) and 'JARVO_E2E' in ast.unparse(warunek.test):
            for f in warunek.body:
                if isinstance(f, ast.AsyncFunctionDef):
                    funkcje.add(f.name)
                    drzewo.body.append(f)
    stale = {'ZASOBY', 'ZASOB_WZOR', 'ZASOB_TYPY', 'ZASOB_NAGLOWKI', 'PREVIEW_PORT', 'UPDATE_FILE', 'UPDATE_REQUEST',
             'UPDATER_STALE', 'PRACA_FILE', 'PRACA_STALE', 'RADA_POMOCNIKA'}
    stale.update({'PREVIEW_BIND', 'PREVIEW_CSP'})
    drzewo.body = [n for n in drzewo.body if (isinstance(n, (ast.FunctionDef, ast.AsyncFunctionDef)) and n.name in funkcje)
                   or (isinstance(n, ast.Assign) and getattr(n.targets[0], 'id', '') in stale)]
    spec = importlib.util.spec_from_file_location('jarvo_hq_profil_porownanie', archiwum / 'hq/plugin/profil.py')
    profil_mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(profil_mod)
    zakres = dict(globals(), **locals(), core=hq_core, ROOTS=hq_core.Roots(), HOME=home, _HERE=plugin,
                  _silnik=lambda: silnik, _preview=SimpleNamespace(error=None), HUB=hub, roz=m,
                  _cache={}, FLEET_FILE=plugin / 'fleet.json', _WERSJA_E2E=[], _dziennik_hq=logging.getLogger('jarvo.hq'),
                  API_BASE=os.environ['JARVO_HQ_API_BASE'], AGENCI=silnik.agenci,
                  SESSIONS_FILE=home / 'jarvo/state/hq-sessions.json',
                  REACTOR_URL=os.environ.get('JARVO_REACTOR_URL', 'http://127.0.0.1:18797/json'),
                  REAKTOR_LOKALNY=SimpleNamespace(odczyt=lambda: {'ok': False}),
                  profil=profil_mod, _profil_lock=asyncio.Lock())
    exec(compile(drzewo, str(p), 'exec'), zakres)
    if os.environ.get('PROGRAM_FOLDERU'):
        # Finder zapisuje własne .DS_Store asynchronicznie, już po odpowiedzi.
        # Sprawdź dokładne argumenty na granicy procesu, bez zmieniania routera.
        otworz = zakres['_otworz_folder']
        def uruchom(argv):
            otworz([os.environ['PROGRAM_FOLDERU'], *([argv] if isinstance(argv, str) else argv)])
        zakres['_otworz_folder'] = uruchom
    zakres['_start_preview']()
    mozg_zrodla.dolacz(router, konfig=home / 'jarvo/konfig/mozg.json')
    aplikacje = aplikacje_agentow.Aplikacje(home, home / 'jarvo', silnik.agenci.nazwy, uruchom=przenosne.uruchom)
    aplikacje_agentow.dolacz(router, trasy=trasy_rozmow, ochrona=ochrona, aplikacje=aplikacje)
    stan = home / 'jarvo/state'
    rutyny = aplikacja.Rutyny()
    gotowosc = aplikacja.Gotowosc(home=home, profil=home / 'profiles/jarvo', user_md=home / 'jarvo/knowledge/user/USER.md',
                                 api_base=os.environ['JARVO_HQ_API_BASE'], rutyny=rutyny.dzialaja,
                                 watki_z_odpowiedzia=silnik.db.watki_z_odpowiedzia)
    licznik = raporty.Archiwum(home, stan / 'raporty.db', utajnij=ochrona.utajnij)
    zakres.update(GOTOWOSC=gotowosc, WERSJA=zakres['_wersja_paczki']())
    hub.hello = zakres['_hello']
    trasy_aplikacji.dolacz(router, m=m, trasy=trasy_rozmow, silnik=lambda: silnik, agenci=silnik.agenci,
                           gotowosc=gotowosc, nawyki=podpowiedzi.Nawyki(stan / 'nawyki.db'),
                           stan_aktualizacji=zakres['_update_state'], hello=hub.hello,
                           decyzje=lambda: hq_core.decisions(hq_core.read_board(home / 'kanban.db', time.time())),
                           glos=glos.Glos(stan / 'glos'), rutyny=rutyny, agenci_wlasni=aplikacja.AgenciWlasni(),
                           raporty=licznik.licznik, dostep=lambda: siec.dostep(siec.Sciezki(home / 'jarvo')),
                           aplikacje=aplikacje.lista, lokalne=lokalne.Lokalne(), mozg={'home': home,
                           'flota': lambda: json.loads((plugin / 'fleet.json').read_text()),
                           'stan': stan, 'build_json': None, 'rozdaj': None,
                           'status': lambda _home, _pid: {'polaczony': False}})
    limity.dolacz(router, limity=limity.Limity(flota=lambda: limity.z_floty(home / 'profiles/jarvo', aplikacja.dostawca)))


def przygotuj(archiwum, home):
    plugin = home / 'plugins/jarvo-hq/dashboard'
    raport = home / 'jarvo/workspaces/raport Łódź'
    raport.mkdir(parents=True)
    if sys.platform == 'darwin':
        program = home / 'bin/folder'
        program.write_text('''#!/bin/sh
printf '%s\\n' "$@" > "$HERMES_HOME/folder.argv"
''')
        program.chmod(0o700)
    elif os.name == 'nt':
        import shutil
        shutil.copyfile(os.environ['PROGRAM_PROBY'], home / 'bin/folder.exe')
    for nazwa in ('wynik.txt', 'wynik.html', 'z\u0307aba.md', 'a.png', 'puste.txt'):
        plik = raport / nazwa
        plik.write_bytes('Zażółć gęślą jaźń\n'.encode() if nazwa != 'puste.txt' else b'')
        os.utime(plik, (1795852000, 1795852000))
    (raport / 'poza.txt').symlink_to(plugin / 'fleet.json')
    (raport / 'podgląd #1.html').write_text('<html><body><script>window.__seek=()=>0</script></body></html>')
    (home / 'jarvo/state/preview-links.json').write_text(json.dumps({
        'abcdefgh0123456789ABCDEF': {'root': raport.as_posix(), 'exp': 1796856400.0}}))
    zasoby = plugin / 'dist/zasoby'
    zasoby.mkdir(parents=True)
    js = zasoby / 'app-123456abcdef.js'
    js.write_bytes(b'const x = 1;')
    gz = js.with_suffix('.js.gz')
    gz.write_bytes(gzip.compress(js.read_bytes(), mtime=0))
    for plik in (js, gz):
        os.utime(plik, (1795852000, 1795852000))
    konfig = home / 'jarvo/konfig'
    konfig.mkdir()
    (konfig / 'mozg.json').write_text(json.dumps({'zrodla': [
        {'nazwa': 'Łódź', 'graf': str(konfig / 'graf.json'), 'notatki': str(raport)},
        {'nazwa': 'Łódź', 'graf': str(konfig / 'zly.json')}, {'nazwa': 'Brak', 'graf': str(konfig / 'brak.json')}]}))
    (konfig / 'graf.json').write_text(json.dumps({'nodes': [{'id': 'a/b'}, {'id': 'a/b'}, {'id': 'c', 'we': 2}],
                                                'links': [{'source': 'c', 'target': 'a/b'}, {'source': 'c', 'target': 'c'}]}))
    (konfig / 'zly.json').write_bytes(b'{')
    p = archiwum / 'tests/test_aplikacje_agentow.py'
    drzewo = ast.parse(p.read_text(), str(p))
    drzewo.body = [n for n in drzewo.body if (isinstance(n, ast.FunctionDef) and n.name == 'manifest')
                   or (isinstance(n, ast.Assign) and getattr(n.targets[0], 'id', '') == 'SKRYPT')]
    zakres = {}
    exec(compile(drzewo, str(p), 'exec'), zakres)
    profil = home / 'profiles/jarvo-gra'
    (profil / 'app').mkdir(parents=True)
    (profil / 'scripts').mkdir()
    (profil / 'app/app.json').write_text(json.dumps(zakres['manifest']()))
    (profil / 'scripts/gra.py').write_text(zakres['SKRYPT'])
    flota = json.loads((plugin / 'fleet.json').read_text())
    flota['agents'].append({'name': 'jarvo-gra', 'handle': 'gra', 'short': 'Gra', 'aliasy': []})
    (plugin / 'fleet.json').write_text(json.dumps(flota))


def seria(c, p, home):
    folder = home / 'jarvo/workspaces/raport Łódź'
    for nazwa in ('wynik.txt', 'wynik.html', 'z\u0307aba.md', 'a.png', 'puste.txt', 'brak', 'poza.txt'):
        for download in ('true', 'false'):
            c.get(p + '/file', params={'path': str(folder / nazwa), 'download': download})
    for zakres in ('bytes=0-4', 'bytes=-2', 'bytes=100-102', 'bytes=4-', 'bytes=zly'):
        c.get(p + '/file', params={'path': str(folder / 'wynik.txt')}, headers={'Range': zakres})
    c.post(p + '/chat/nieznany/send', json={})
    c.post(p + '/chat/jarvo/send', json={})
    c.post(p + '/chat/jarvo/send', json={'attachments': ['nie-istnieje']})
    for jezyk in ('pl', 'en', 'zly'):
        c.post(p + '/app/pierwsza-sesja', json={'jezyk': jezyk})
    c.get(p + '/host')
    for url in ('/site', '/anim/info'):
        for nazwa in ('poza.txt', 'brak.html', 'wynik.html', 'podgląd #1.html'):
            odpowiedz = c.post(p + url, json={'path': str(folder / nazwa)})
            if nazwa == 'podgląd #1.html':
                dane = odpowiedz.raise_for_status().json()
                cel = dane.get('podglad', dane)
                podglad = f"http://127.0.0.1:{cel['port']}"
                r = c.build_request('GET', podglad + cel['path'])
                del r.headers['X-Hermes-Session-Token']
                c.send(r).raise_for_status()
    c.post(p + '/reveal', json={'path': str(folder / 'wynik.txt')})
    c.post(p + '/reveal', json={'path': str(folder / 'poza.txt')})
    for nazwa in ('plik.txt', 'plik.txt', 'gęślą.png', '../a.txt', 'pusty'):
        c.post(p + '/upload', headers={'X-File-Name': quote(nazwa)}, content=b'' if nazwa == 'pusty' else b'wynik')
    for nazwa in ('app-123456abcdef.js', 'zle.js', 'app-123456abcdef.css'):
        for kodowanie in ('identity', 'gzip'):
            with c.stream('GET', p + '/zasoby/' + nazwa, headers={'Accept-Encoding': kodowanie}):
                pass  # Rejestrator klienta czyta surową odpowiedź, także gzip.
    for url in ('/mozg/zrodla', '/mozg/lodz', '/mozg/lodz-2', '/mozg/brak', '/mozg/B', '/mozg/obce'):
        c.get(p + url)
        c.get(p + url, headers={'sec-fetch-site': 'cross-site'})
    for nid in ('z\u0307aba', '../poza', '/x', 'a//b', ''):
        c.get(p + '/mozg/lodz/notatka', params={'id': nid})
    for url in ('', '/jarvo-gra', '/obcy', '/JARVO', '/jarvo-gra..', '/..%2Fjarvo-gra', '/jarvo-gra/most/stan',
                '/jarvo-gra/strona', '/jarvo-gra/dane/gra', '/jarvo-gra/dane/obce', '/jarvo-gra/dane/zle'):
        c.get(p + '/aplikacje' + url)
    for tekst in ('', ' ', 'a' * 301, 'Wpis żółć'):
        c.post(p + '/aplikacje/jarvo-gra/akcje/szybko', json={'tekst': tekst})
    c.get(p + '/aplikacje/jarvo-gra/dane/gra')
    for url in ('/app', '/podpowiedzi', '/podpowiedzi?miejsce=inne', '/app/agenci', '/update', '/app/klucz',
                '/omp/logowania/brak', '/app/lokalne/hf', '/limity'):
        c.get(p + url)
        c.get(p + url, headers={'sec-fetch-site': 'cross-site'})
    for url, dane in [('/app/poznanie', {'imie': '   '}), ('/app/poznanie', {'imie': 'Łukasz', 'cele': ['Firma']}),
                      ('/app/agenci', {'nazwa': 'Test', 'rola': 'Próba'}), ('/app/glos', {'tekst': 'Dzień dobry'}),
                      ('/app/glos/przygotuj', {'teksty': ['Dzień dobry']}), ('/update', {'action': 'check'}),
                      ('/podpowiedzi/nieznana/reakcja', {'rodzaj': 'kliknieta'})]:
        c.post(p + url, json=dane)
        for tekst in (b'[]', b'{', b'{}', b'\xf0\x9f'):
            c.post(p + url, content=tekst, headers={'Content-Type': 'application/json'})
    c.get(p + '/app')
    for url in ('/app/klucz', '/app/mozg/cli', '/omp/klucze', '/omp/logowania', '/omp/logowania/brak/kod',
                '/rozmowy/zly/odmowa-platnosci', '/rozmowy/zly/zgoda-platnosci'):
        for tekst in (b'{}', b'null', b'{', b'\xf0\x9f'):
            c.post(p + url, content=tekst, headers={'Content-Type': 'application/json'})
    c.delete(p + '/omp/logowania/brak')
    for limit in (1, 0, 'zły', 50, 51, 3):
        c.post(p + '/e2e/limit', json={'limit': limit})
    for klucz, wartosc in [('gotowosc', {'brama': 'startuje'}), ('wersja', {'wersja': 'próba'}),
                             ('wersja', {'wersja': 'wersja.test'}), ('wersja', {}), ('gotowosc', {})]:
        c.post(p + '/e2e/' + klucz, json=wartosc)
    c.post(p + '/csrf-proba', json={})
    c.post(p + '/csrf-proba', json={}, headers={'sec-fetch-site': 'cross-site'})
    for url in ('/app/lokalne', '/app/lokalne/plan', '/app/lokalne/hf?link=niepoprawny'):
        c.get(p + url, headers={'sec-fetch-site': 'cross-site'})
    for url in ('/app/lokalne', '/app/lokalne/zainstaluj'):
        for tekst in (b'{', b'null', b'\xf0\x9f'):
            c.post(p + url, content=tekst, headers={'Content-Type': 'application/json'})
