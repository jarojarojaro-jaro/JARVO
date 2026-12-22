"""Dodatkowe przypadki pokrycia tras HQ (aplikacje ze stroną, edytor, proste odmowy)."""
from __future__ import annotations

import hashlib
import json
import os
import sqlite3
import sys
from contextlib import closing
from urllib.parse import quote

P = '/api/plugins/jarvo-hq'

STRONA_HTML = ('<!DOCTYPE html><html lang=pl><head><title>Strona</title></head><body>'
               '<script>parent.postMessage({typ:"gotowe"})</script></body></html>')

SKRYPT_STRONY = r'''
import json, os, sys
cmd = sys.argv[1] if len(sys.argv) > 1 else ""
def stan():
    xp = float(open("xp").read()) if os.path.exists("xp") else 10.0
    return {"postac": {"xp": xp}}
if cmd == "stan":
    print(json.dumps(stan()))
elif cmd == "zapisz":
    open("xp", "w").write("25")
    print(json.dumps({"wpisy": [{"opis": "wpis testowy"}], "nierozpoznane": []}))
elif cmd == "cofnij":
    if os.path.exists("xp"):
        os.remove("xp")
    print("cofnięto wpis")
'''

MANIFEST_STRONY = {
    "wersja": 1, "nazwa": "Strona", "ikona": "🌐", "akcent": "#123456",
    "zrodla": {"stan": {"polecenie": ["scripts/app.py", "stan"], "odswiez_s": 60}},
    "akcje": {
        "wpis": {"etykieta": "Wpis", "rodzaj": "polecenie", "pole": True,
                 "polecenie": ["scripts/app.py", "zapisz", "{tekst}"], "odswiez": ["stan"]},
        "cofnij": {"etykieta": "Cofnij", "rodzaj": "polecenie",
                   "polecenie": ["scripts/app.py", "cofnij"], "odswiez": ["stan"]},
    },
    "strona": "index.html",
    "most": {"stan": "stan", "wpis": "wpis", "cofnij": "cofnij"},
}

PROJEKT = {
    "version": 1, "canvas": {"w": 640, "h": 360, "fps": 30},
    "clips": [{"id": "c1", "src": "", "in": 0.0, "out": 1.0}],
    "texts": [], "audio": [], "zmienil": {"kto": "tester", "kiedy": 1795852000},
}

ZMIANA = {
    "id": "z1", "op": "clips", "powod": "Testowa zmiana",
    "od": 0.0, "do": 1.0,
    "przed": {"clips": {"el": {"c1": {"id": "c1", "src": "", "in": 0.0, "out": 1.0}}, "ids": ["c1"]}},
    "po": {"clips": {"el": {"c1": {"id": "c1", "src": "", "in": 0.0, "out": 0.5}}, "ids": ["c1"]}},
    "status": "czeka", "kto": "jarvo-wideo", "kiedy": 1795852000,
}

SRT = "1\n00:00:00,000 --> 00:00:01,000\nCześć świecie\n\n2\n00:00:01,200 --> 00:00:02,000\nDrugi napis\n"

SCHEMA_NAWYKI = '''
CREATE TABLE IF NOT EXISTS meta (klucz TEXT PRIMARY KEY, wartosc TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS podpowiedzi (
  id TEXT PRIMARY KEY, nawyk_id INTEGER, typ TEXT NOT NULL, regula TEXT NOT NULL,
  miejsce TEXT NOT NULL CHECK (miejsce IN ('start','nastepny','automatyzacja')),
  kontekst TEXT, tytul TEXT NOT NULL, powod TEXT NOT NULL, agent TEXT, adresat_jednorazowy INTEGER NOT NULL DEFAULT 0,
  prompt TEXT NOT NULL, slot INTEGER, eksploracja INTEGER NOT NULL DEFAULT 0, propensja REAL,
  wynik REAL, generator_wersja TEXT NOT NULL, hermes_sugestia_id TEXT,
  utworzona_at REAL NOT NULL, wygasa_at REAL, stan TEXT NOT NULL DEFAULT 'aktywna'
);
CREATE UNIQUE INDEX IF NOT EXISTS podpowiedzi_regula ON podpowiedzi (miejsce, regula);
CREATE TABLE IF NOT EXISTS reakcje (
  id INTEGER PRIMARY KEY, podpowiedz_id TEXT NOT NULL REFERENCES podpowiedzi(id),
  rodzaj TEXT NOT NULL CHECK (rodzaj IN ('pokazana','kliknieta','wyslana','ukonczona','nieudana',
                                         'odrzucona','nigdy','pozniej','zignorowana')),
  ts REAL NOT NULL, klucz TEXT UNIQUE, dane TEXT NOT NULL DEFAULT '{}'
);
CREATE INDEX IF NOT EXISTS reakcje_podpowiedz ON reakcje (podpowiedz_id, ts);
CREATE TABLE IF NOT EXISTS typy (typ TEXT PRIMARY KEY, alfa REAL NOT NULL, beta REAL NOT NULL, ekspozycje REAL NOT NULL,
                                 stan TEXT NOT NULL DEFAULT 'aktywny', zmieniony_at REAL NOT NULL);
CREATE TABLE IF NOT EXISTS zakazy (klucz TEXT PRIMARY KEY, typ TEXT NOT NULL, centroid TEXT NOT NULL,
                                   utworzony_at REAL NOT NULL);
'''


def _plik(p, tekst, ts=1795852000):
    p.parent.mkdir(parents=True, exist_ok=True)
    if isinstance(tekst, bytes):
        p.write_bytes(tekst)
    else:
        p.write_text(tekst, encoding='utf-8')
    os.utime(p, (ts, ts))


def przygotuj(archiwum, home):
    # aplikacja z własną stroną i mostem
    profil = home / 'profiles/jarvo-strona'
    (profil / 'scripts').mkdir(parents=True, exist_ok=True)
    (profil / 'app').mkdir(parents=True, exist_ok=True)
    _plik(profil / 'scripts/app.py', SKRYPT_STRONY)
    _plik(profil / 'app/app.json', json.dumps(MANIFEST_STRONY, ensure_ascii=False))
    _plik(profil / 'app/index.html', STRONA_HTML)
    flota = json.loads((home / 'plugins/jarvo-hq/dashboard/fleet.json').read_text())
    if not any(a.get('name') == 'jarvo-strona' for a in flota['agents']):
        flota['agents'].append({'name': 'jarvo-strona', 'handle': 'strona', 'short': 'Strona', 'aliasy': []})
    (home / 'plugins/jarvo-hq/dashboard/fleet.json').write_text(json.dumps(flota, ensure_ascii=False))
    # biblioteka dźwięków i muzyka ze skarbca
    dzwieki = home / 'plugins/jarvo-hq/web/dzwieki'
    _plik(dzwieki / 'test.mp3', b'ID3test-audio')
    _plik(dzwieki / 'katalog.json', json.dumps({
        "kategorie": [{"id": "test", "nazwa": "Test"}], "role": {},
        "dzwieki": [{"id": "test-dzwiek", "nazwa": "Test", "plik": "test.mp3"}],
    }, ensure_ascii=False))
    _plik(home / 'jarvo/knowledge/wideo/muzyka/utwor.mp3', b'ID3muzyka')
    film = home / 'jarvo/workspaces/montaż/klip.mp4'
    src = film.as_posix()
    # maska, napisy, tryb na żywo
    _plik(film.with_name('klip.maska') / 'indeks.json', json.dumps({"klucz": "abc", "fps": 30, "klatki": [0, 2]}))
    _plik(home / 'jarvo/workspaces/raport Łódź/napisy.srt', SRT)
    # dźwięk biblioteki już skopiowany obok filmu (ponowne dodanie nie zmienia mtime)
    _plik(film.parent / 'dzwieki/test.mp3', b'ID3test-audio')
    # wydzielony dźwięk już istnieje z nowszym mtime niż film
    _plik(film.parent / 'dzwieki/klip-dzwiek.m4a', b'ID3wydzielony', ts=1795852500)
    # kopia podglądowa już gotowa (klucz z edytor.proxy_key)
    film_rz = film.resolve()
    st = film_rz.stat()
    klucz = hashlib.sha1(f"{film_rz}|{st.st_size}|{int(st.st_mtime)}".encode()).hexdigest()[:20]
    _plik(home / 'jarvo/state/edytor/proxy' / f'{klucz}.webm', b'webm-proxy')
    # katalog zadania do /edit/nazywo
    ws = home / 'jarvo/workspaces/nazywo'
    _plik(ws / 'klip.mp4', b'\0', ts=1795852000)
    # nawyki: starter w nawyki.db (reakcja z panelu)
    with closing(sqlite3.connect(home / 'jarvo/state/nawyki.db')) as db, db:
        db.executescript(SCHEMA_NAWYKI)
        db.execute("INSERT OR IGNORE INTO podpowiedzi (id, typ, regula, miejsce, tytul, powod, agent, prompt, "
                   "generator_wersja, utworzona_at) VALUES (?,?,?,?,?,?,?,?,?,?)",
                   ('pd_' + 'a' * 21, 'start', 'start:strona', 'start', 'Zrób stronę', 'test', 'jarvo-web',
                    'Zrób stronę: ', 'n0-1', 1795856400.0))
    # atrapa lektora jarvo-tts i modele ONNX (POST /app/glos, /app/glos/przygotuj, funkcje.glos)
    for model in ('matcha-pl/meski/matcha_pl_t2.onnx', 'matcha-pl/damski/matcha_pl_t2.onnx',
                  'paradee/paradee_int8.onnx'):
        _plik(home / 'jarvo/models' / model, b'onnx')
    if os.name == 'nt':
        import shutil
        shutil.copyfile(os.environ['PROGRAM_PROBY'], home / 'bin/jarvo-tts.exe')
    else:
        tts = home / 'bin/jarvo-tts'
        tts.write_text(f'''#!{sys.executable}
import json, pathlib, sys
args = sys.argv[1:]
if args and args[0] == '--wsad':
    for item in json.loads(pathlib.Path(args[1]).read_text(encoding='utf-8')):
        pathlib.Path(item['wyjscie']).write_bytes(b'RIFF' + bytes(60) + b'WAVEfmt ')
    sys.exit(0)
out = pathlib.Path(args[args.index('-o') + 1])
out.write_bytes(b'RIFF' + bytes(60) + b'WAVEfmt ')
''')
        tts.chmod(0o700)
    # atrapa ffmpeg: obraz do stdout, dźwięk do pliku .mp3/.m4a, pozostałe wywołania kodem 1
    ffmpeg = home / 'bin/ffmpeg'
    if os.name == 'nt':
        import shutil
        shutil.copyfile(os.environ['PROGRAM_PROBY'], ffmpeg.with_suffix('.exe'))
    else:
        ffmpeg.write_text(f'''#!{sys.executable}
import os, pathlib, sys
args = sys.argv[1:]
if '-f' in args and 'image2pipe' in args:
    codec = args[args.index('-vcodec') + 1] if '-vcodec' in args else 'png'
    sys.stdout.buffer.write(b'\\xff\\xd8\\xff\\xd9' if codec == 'mjpeg' else b'\\x89PNG\\r\\n\\x1a\\n')
    sys.exit(0)
for suf, ts, data in (('.mp3', None, b'ID3fake-mp3'), ('.m4a', 1795853200, b'ID3fake-m4a')):
    cel = next((pathlib.Path(a) for a in reversed(args) if a.endswith(suf)), None)
    if cel is not None:
        cel.parent.mkdir(parents=True, exist_ok=True)
        cel.write_bytes(data)
        if ts:
            os.utime(cel, (ts, ts))
        sys.exit(0)
sys.exit(1)
''')
        ffmpeg.chmod(0o700)
    # atrapa kolor.py (pomiar, dopasowanie, auto, naucz) i Python narzędzi z numpy
    kolor = home / 'profiles/jarvo-wideo/scripts/kolor.py'
    kolor.parent.mkdir(parents=True, exist_ok=True)
    kolor.write_text('''import json, sys
from pathlib import Path
KLATEK = 12
PROGI = {}
class _Ed:
    @staticmethod
    def kolor_norm(g):
        return g or {}
ed = _Ed()
def _klatki_i_twarze(path, od, do, n):
    return (1, 0, '', '')
def _po(fr, g):
    return {'jasnosc': 0.5}
def pomiar(fr, tw):
    return {'jasnosc': 0.5, 'skora': 0.5, 'przepalenia': 0.0, 'czernie': 0.1}
def dopasuj(wzor, fr, tw, grade, sila):
    return {'grade': grade, 'kroki': [], 'przed': {'jasnosc': 0.5}, 'po': {'jasnosc': 0.5}}
def _write(p, d):
    p = Path(p)
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text(json.dumps(d, ensure_ascii=False), encoding='utf-8')
if __name__ == '__main__':
    args = sys.argv[1:]
    if args and args[0] == 'auto':
        _write(args[args.index('-o') + 1], {'grade': {'jasnosc': 0.1}, 'przed': {'jasnosc': 0.5},
                                            'po': {'jasnosc': 0.6}, 'kroki': [], 'skora_uwaga': None})
        sys.exit(0)
    if args and args[0] == 'naucz':
        nazwa = args[args.index('--nazwa') + 1]
        _write(Path(args[args.index('-o') + 1]) / f'{nazwa}.json', {'grade': {'jasnosc': 0.2}, 'do_czego': 'test'})
        sys.exit(0)
    sys.exit(0)
''')
    if os.name != 'nt':
        xdg = home / 'bin/xdg-open'
        xdg.write_text('#!/bin/sh\nexit 0\n')
        xdg.chmod(0o700)
    # omp: konfiguracja sesji, models.yml i atrapa programu RPC
    _plik(home / 'jarvo/konfig/sesje.json', json.dumps({
        'op': {'nazwa': 'Operator', 'skrzynka': str(home / 'op/skrzynka'),
               'panel': {'zaplecze': 'omp', 'sesje': str(home / 'op/sesje'), 'sesja': 'abcdef-1234'}},
    }, ensure_ascii=False, indent=1) + '\n')
    (home / 'op/sesje').mkdir(parents=True, exist_ok=True)
    (home / 'op/skrzynka').mkdir(parents=True, exist_ok=True)
    _plik(home / 'omp/models.yml', 'providers:\n')
    if os.name == 'nt':
        import shutil
        shutil.copyfile(os.environ['PROGRAM_PROBY'], home / 'bin/omp.exe')
    else:
        omp = home / 'bin/omp'
        omp.write_text(f'''#!{sys.executable}
import json, sys
for line in sys.stdin:
    try:
        r = json.loads(line)
    except ValueError:
        continue
    typ = r.get('type')
    if typ == 'get_login_providers':
        print(json.dumps({{'type': 'response', 'command': 'get_login_providers', 'data': {{'providers': [
            {{'id': 'anthropic', 'name': 'Claude', 'available': True, 'authenticated': False}},
            {{'id': 'openai-codex-device', 'name': 'ChatGPT', 'available': True, 'authenticated': False}},
            {{'id': 'github-copilot', 'name': 'GitHub Copilot', 'available': True, 'authenticated': False}},
        ]}}}}), flush=True)
        sys.exit(0)
    if typ == 'login':
        p = r.get('providerId')
        if p == 'openai-codex-device':
            print(json.dumps({{'type': 'extension_ui_request', 'method': 'open_url', 'url': 'https://example.test/login',
                              'instructions': 'Wpisz kod ABCD-EFGH'}}), flush=True)
        elif p == 'anthropic':
            print(json.dumps({{'type': 'extension_ui_request', 'method': 'input', 'id': 'q1', 'title': 'Wklej kod'}}), flush=True)
        else:
            print(json.dumps({{'type': 'response', 'command': 'login', 'success': False, 'error': 'brak'}}), flush=True)
            sys.exit(0)
    elif typ == 'extension_ui_response':
        print(json.dumps({{'type': 'response', 'command': 'login', 'success': True}}), flush=True)
        sys.exit(0)
''')
        omp.chmod(0o700)
    if os.name != 'nt':
        py = home / 'bin/python-numpy'
        py.write_text(f'''#!{sys.executable}
import os, sys
if sys.argv[1:3] == ['-c', 'import numpy']:
    sys.exit(0)
os.execv(sys.executable, [sys.executable, *sys.argv[1:]])
''')
        py.chmod(0o700)


def serwer_http():
    import threading
    from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
    class Handler(BaseHTTPRequestHandler):
        def do_GET(self):
            dane = json.dumps({'data': [{'id': 'model-test'}]}).encode()
            self.send_response(200)
            self.send_header('Content-Type', 'application/json')
            self.send_header('Content-Length', str(len(dane)))
            self.end_headers()
            self.wfile.write(dane)
        def log_message(self, *a):
            pass
    srv = ThreadingHTTPServer(('127.0.0.1', 0), Handler)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    return srv, srv.server_address[1]


def seria(c, p, home, port_http):
    obce = {'Sec-Fetch-Site': 'cross-site'}
    film = home / 'jarvo/workspaces/montaż/klip.mp4'
    src = film.as_posix()
    projekt = dict(PROJEKT)
    projekt['clips'] = [{"id": "c1", "src": src, "in": 0.0, "out": 1.0}]
    _plik(film.with_name('klip.edycja.json'), json.dumps(projekt, ensure_ascii=False))
    zmiana = dict(ZMIANA)
    zmiana['przed'] = {"clips": {"el": {"c1": {"id": "c1", "src": src, "in": 0.0, "out": 1.0}}, "ids": ["c1"]}}
    zmiana['po'] = {"clips": {"el": {"c1": {"id": "c1", "src": src, "in": 0.0, "out": 0.5}}, "ids": ["c1"]}}
    _plik(film.with_name('klip.zmiany.json'), json.dumps({"wersja": 1, "zmiany": [zmiana]}, ensure_ascii=False))
    # proste odmowy i sukcesy
    c.get(p + '/reactor')
    c.post(p + '/reactor', json={})
    c.post(p + '/host', json={})
    c.put(p + '/update', json={})
    c.post(p + '/update', json={'action': 'cancel'})
    for trasa in ('/edit/dzwieki', '/edit/muzyka', '/edit/kolor-looki'):
        c.post(p + trasa, json={})
    c.get(p + '/aplikacje', headers=obce)
    c.post(p + '/e2e/gotowosc', json={}, headers=obce)
    c.post(p + '/e2e/wersja', json={}, headers=obce)
    # aplikacja z własną stroną i mostem
    c.get(p + '/aplikacje/jarvo-strona/strona')
    c.get(p + '/aplikacje/jarvo-strona/strona', headers=obce)
    c.get(p + '/aplikacje/jarvo-strona/most/stan')
    c.get(p + '/aplikacje/jarvo-strona/most/stan', headers=obce)
    c.post(p + '/aplikacje/jarvo-strona/most/wpis', json={'tekst': 'sauna 15 min'})
    c.post(p + '/aplikacje/jarvo-strona/most/wpis', json={'tekst': '--baza=/x'})
    c.post(p + '/aplikacje/jarvo-strona/most/cofnij', json={})
    c.post(p + '/aplikacje/jarvo-strona/most/cofnij', json={}, headers=obce)
    # edytor: odczyty z gotowych plików
    c.get(p + '/edit/media', params={'path': src})
    c.get(p + '/edit/maska', params={'path': src})
    c.get(p + '/edit/dzwiek-plik', params={'id': 'test-dzwiek'})
    c.get(p + '/edit/dzwiek-plik', params={'id': 'nie-ma'})
    c.post(p + '/edit/dzwiek', json={'path': src, 'id': 'test-dzwiek'})
    c.post(p + '/edit/dzwiek', json={'path': src, 'id': 'nie-ma'})
    c.post(p + '/edit/wyodrebnij', json={'path': src, 'src': src})
    c.get(p + '/edit/stamp', params={'path': src})
    zapis = c.post(p + '/edit/save', json={'path': src, 'project': projekt})
    assert zapis.status_code == 200, zapis.text
    c.post(p + '/edit/save', json={'path': src, 'project': projekt, 'base': 0})
    c.get(p + '/edit/stamp', params={'path': src})
    c.get(p + '/edit/srt', params={'path': (home / 'jarvo/workspaces/raport Łódź/napisy.srt').as_posix()})
    c.get(p + '/edit/srt', params={'path': src})
    c.get(p + '/edit/zmiana', params={'path': src, 'id': 'z1'})
    c.get(p + '/edit/zmiana', params={'path': src, 'id': 'brak'})
    c.post(p + '/edit/zmiana', json={'path': src, 'id': 'z1', 'decyzja': 'zostaw'})
    c.post(p + '/edit/zmiana', json={'path': src, 'id': 'z1', 'decyzja': 'zla'})
    c.get(p + '/edit/rola', params={'path': src})
    c.get(p + '/edit/klucz', params={'path': src})
    c.post(p + '/edit/glos-tlo', json={'src': src, 'in': 0, 'out': 1})
    c.get(p + '/edit/proxy-file', params={'src': src})
    c.get(p + '/edit/proxy-file', params={'src': str(home / 'plik-poza-flota.mp4')})
    # edytor: zadania (analiza mowy i kopia podglądowa z gotowych plików)
    r = c.post(p + '/edit/speech', json={'src': src})
    assert r.status_code == 200, r.text
    jid = r.json()['id']
    c.get(p + '/edit/job/' + jid)
    c.post(p + '/edit/job/' + jid + '/cancel', json={})
    r = c.post(p + '/edit/proxy', json={'src': src})
    assert r.status_code == 200, r.text
    jid = r.json()['id']
    c.get(p + '/edit/job/' + jid)
    c.post(p + '/edit/job/' + jid + '/cancel', json={})
    # edytor: efekt, lektor, odsłuch głosu, nagranie, kolor
    c.post(p + '/edit/efekt', json={'path': src, 'rodzaj': 'whoosh', 'dlugosc': 0.6, 'ziarno': 1})
    c.post(p + '/edit/efekt', json={'path': src, 'rodzaj': 'zly rodzaj'})
    c.post(p + '/edit/lektor', json={'path': src, 'text': 'Dzień dobry'})
    c.post(p + '/edit/lektor', json={'path': src, 'text': '   '})
    c.post(p + '/edit/glos-probka', json={'src': src, 'in': 0, 'out': 1, 'voice': 'sredni'})
    c.post(p + '/edit/glos-probka', json={'src': src, 'in': 0, 'out': 1, 'voice': 'zly'})
    c.post(p + '/edit/nagranie', content=b'nagranie-test', headers={'X-Film-Path': quote(src)})
    c.post(p + '/edit/kolor-klatka', json={'src': src, 't': 0, 'bok': 320})
    c.post(p + '/edit/kolor-scopes', json={'src': src, 't': 0})
    # diagnostyka: /health i profil (pola dynamiczne objęte jawnym wyjątkiem porównania)
    c.get(p + '/diag/profil', params={'sekundy': '1'})
    c.get(p + '/diag/profil', params={'sekundy': 'zle'})
    # podpowiedzi: reakcja na starter z nawyki.db i odmowy
    pid = 'pd_' + 'a' * 21
    c.post(p + '/podpowiedzi/' + pid + '/reakcja', json={'rodzaj': 'pokazana', 'klucz': 'k1'})
    c.post(p + '/podpowiedzi/' + pid + '/reakcja', json={'rodzaj': 'kliknieta', 'klucz': 'k2'})
    c.post(p + '/podpowiedzi/' + pid + '/reakcja', json={'rodzaj': 'zly', 'klucz': 'k3'})
    c.post(p + '/podpowiedzi/pd_' + 'b' * 21 + '/reakcja', json={'rodzaj': 'kliknieta'})
    # reveal (z DISPLAY i xdg-open) i omp (klucz zgodny z OpenAI przez lokalny serwer, logowanie RPC)
    c.post(p + '/reveal', json={'path': str(home / 'jarvo/workspaces/raport Łódź/wynik.txt')})
    c.post(p + '/omp/klucze', json={'sesja': 'op', 'dostawca': 'zgodny', 'klucz': 'sk-test-12345678',
                                     'url': f'http://127.0.0.1:{port_http}/v1', 'nazwa': 'Numes'})
    c.post(p + '/omp/klucze', json={'sesja': 'op', 'dostawca': 'openai', 'klucz': 'zly'})
    c.post(p + '/omp/klucze', json={'sesja': 'brak', 'dostawca': 'openai', 'klucz': 'sk-test-12345678'})
    c.get(p + '/omp/logowania')
    c.get(p + '/omp/logowania', headers=obce)
    c.post(p + '/omp/logowania', json={'dostawca': 'nie-ma'})
    r = c.post(p + '/omp/logowania', json={'dostawca': 'anthropic'})
    assert r.status_code == 200, r.text
    lid = r.json()['id']
    c.get(p + '/omp/logowania/' + lid)
    c.post(p + '/omp/logowania/' + lid + '/kod', json={'kod': 'ABCD'})
    c.delete(p + '/omp/logowania/' + lid)
    c.post(p + '/omp/logowania/brak/kod', json={'kod': 'ABCD'})
    # lokalne (bez instalacji natywnej): odczyt, plan, zły link, brak instalacji, brak serwera
    c.get(p + '/app/lokalne')
    c.get(p + '/app/lokalne/plan')
    c.get(p + '/app/lokalne/hf', params={'link': 'niepoprawny'})
    c.post(p + '/app/lokalne/uruchom', json={})
    c.post(p + '/app/lokalne/zainstaluj', json={})
    c.post(p + '/app/lokalne', json={'adres': 'http://127.0.0.1:9/v1'})
    c.post(p + '/app/lokalne', json={'adres': 'http://example.com/v1'})
    # mózg: brak logowania ChatGPT, zły klucz, nieznany dostawca CLI, narzędzia
    c.post(p + '/app/mozg/chatgpt', json={})
    c.post(p + '/app/mozg/chatgpt', json={}, headers=obce)
    c.post(p + '/app/klucz', json={'klucz': 'zly'})
    c.post(p + '/app/klucz', json={'klucz': 'sk-or-x', 'dostawca': 'nie-ma'})
    c.post(p + '/app/mozg/cli', json={'dostawca': 'nie-ma'})
    c.get(p + '/app/mozg/narzedzia')
    c.get(p + '/app/mozg/narzedzia', headers=obce)
    # czat: poprawna treść bez klucza profilu
    c.post(p + '/chat/jarvo/send', json={'message': 'Dzień dobry'})
    # rozmowy: utworzenie wątku i odczyt (identyfikator z POROWNANIE_LOS)
    r = c.post(p + '/rozmowy', json={'tytul': 'Próba pokrycia'})
    assert r.status_code == 201, r.text
    wid = r.json()['watek']['id']
    c.get(p + '/rozmowy/' + wid)
    c.post(p + '/rozmowy/nie-ma/przywroc')
    # /edit/nazywo: wiersz zadania w kanban.db (ten sam schemat na obu stronach)
    ws = home / 'jarvo/workspaces/nazywo'
    with closing(sqlite3.connect(home / 'kanban.db')) as db, db:
        kolumny = [r[1] for r in db.execute('PRAGMA table_info(tasks)')]
        if 'workspace_path' not in kolumny:
            db.execute('ALTER TABLE tasks ADD COLUMN workspace_path TEXT')
        db.execute("DELETE FROM tasks WHERE id = 't_abc123'")
        db.execute('INSERT INTO tasks (id, title, assignee, status, created_at, started_at, completed_at, '
                   'last_heartbeat_at, current_run_id, result, workspace_path) VALUES (?,?,?,?,?,?,?,?,?,?,?)',
                   ('t_abc123', 'Film testowy', 'jarvo', 'done', 1, 2, 3, 3, None, None, str(ws)))
    c.get(p + '/edit/nazywo', params={'zadanie': 't_abc123'})
    c.get(p + '/edit/nazywo', params={'zadanie': 'zle'})
