"""Wyłącznie trasy edytora z plugin_api, bez startu usług dashboardu i bez renderowania."""
import ast
import asyncio
import json
import math
import os
import re
import shutil
import sys
import threading
import time
from collections.abc import Mapping
from pathlib import Path
from typing import Any


def dolacz(archiwum, router, home):
    import animacja as anim
    import edytor as ed
    import eksport_nle as nle
    import hq_core as core
    import przenosne
    from fastapi import HTTPException, Request
    from fastapi.responses import FileResponse, JSONResponse, Response, StreamingResponse
    p = archiwum / 'hq/plugin/plugin_api.py'
    drzewo = ast.parse(p.read_text(), str(p))
    poczatek = next(i for i, n in enumerate(drzewo.body) if isinstance(n, ast.Assign) and getattr(n.targets[0], 'id', '') == '_edit')
    koniec = next(i for i, n in enumerate(drzewo.body) if isinstance(n, ast.Assign) and getattr(n.targets[0], 'id', '') == 'PREVIEW_PORT')
    drzewo.body = [n for n in drzewo.body[poczatek:koniec] if not (
        isinstance(n, ast.Assign) and getattr(n.targets[0], 'id', '') == 'nle')]
    zakres = dict(globals(), **locals(), ROOTS=core.Roots(), HOME=home, _HERE=home / 'plugins/jarvo-hq/dashboard')
    exec(compile(drzewo, str(p), 'exec'), zakres)


def przygotuj(home):
    film = home / 'jarvo/workspaces/montaż/klip.mp4'
    film.parent.mkdir(parents=True)
    film.write_bytes(b'\0')
    os.utime(film, (1795852000, 1795852000))
    skrypty = home / 'profiles/jarvo-wideo/scripts'
    skrypty.mkdir(parents=True)
    projekt = skrypty / 'projekt.py'
    projekt.write_text(f'''#!{sys.executable}
import json, os, sys, time
from pathlib import Path
def _diag(napis):
    try:
        with open(Path(os.environ['HERMES_HOME']).parent / 'diagnostyka.log', 'a', encoding='utf-8') as f:
            f.write(f'{{time.monotonic():.3f}} projekt {{napis}}\\n')
    except OSError:
        pass
args = sys.argv[1:]
with open(Path(os.environ['HERMES_HOME']) / 'skrypty.log', 'a', encoding='utf-8', newline='\n') as f:
    f.write('projekt\\t' + '\\t'.join(args) + '\\n')
_diag('start')
if args and args[0] == 'efekt':
    film, rodzaj = Path(args[1]), args[2]
    ziarno = int(args[args.index('--ziarno') + 1]) if '--ziarno' in args else 1
    dest = film.parent / 'dzwieki' / f'efekt-{{rodzaj}}-{{ziarno}}.wav'
    dest.parent.mkdir(parents=True, exist_ok=True)
    dest.write_bytes(b'RIFF' + bytes(60) + b'WAVEfmt ')
    os.utime(dest, (1795853000, 1795853000))
    print(json.dumps({{'plik': str(dest), 'szczyt': 0.25}}))
    _diag('koniec')
    sys.exit(0)
if args and args[0] == 'popraw-ujecie':
    sys.exit(0)
sys.exit(0)
''')
    projekt.chmod(0o700)
    film_skrypt = skrypty / 'film.py'
    film_skrypt.write_text(f'''#!{sys.executable}
import os, sys
from pathlib import Path
args = sys.argv[1:]
with open(Path(os.environ['HERMES_HOME']) / 'skrypty.log', 'a', encoding='utf-8', newline='\n') as f:
    f.write('film\\t' + '\\t'.join(args) + '\\n')
if args and args[0] == 'lektor':
    dest = Path(args[args.index('-o') + 1])
    dest.parent.mkdir(parents=True, exist_ok=True)
    dest.write_bytes(b'RIFF' + bytes(60) + b'WAVEfmt ')
    os.utime(dest, (1795853100, 1795853100))
    sys.exit(0)
sys.exit(0)
''')
    film_skrypt.chmod(0o700)
    if os.name != 'nt':
        jarvo = home / 'bin/jarvo'
        jarvo.write_text(f'''#!{sys.executable}
import json, os, sys, time
from pathlib import Path
def _diag(napis):
    try:
        with open(Path(os.environ['HERMES_HOME']).parent / 'diagnostyka.log', 'a', encoding='utf-8') as f:
            f.write(f'{{time.monotonic():.3f}} projekt {{napis}}\\n')
    except OSError:
        pass
args = sys.argv[1:]
if len(args) >= 2 and args[0] == 'skrypt':
    nazwa, reszta = args[1], args[2:]
    with open(Path(os.environ['HERMES_HOME']) / 'skrypty.log', 'a', encoding='utf-8', newline='\n') as f:
        f.write(nazwa + '\\t' + '\\t'.join(reszta) + '\\n')
    if nazwa == 'projekt':
        _diag('start')
        if reszta and reszta[0] == 'efekt':
            film, rodzaj = Path(reszta[1]), reszta[2]
            ziarno = int(reszta[reszta.index('--ziarno') + 1]) if '--ziarno' in reszta else 1
            dest = film.parent / 'dzwieki' / f'efekt-{{rodzaj}}-{{ziarno}}.wav'
            dest.parent.mkdir(parents=True, exist_ok=True)
            dest.write_bytes(b'RIFF' + bytes(60) + b'WAVEfmt ')
            os.utime(dest, (1795853000, 1795853000))
            print(json.dumps({{'plik': str(dest), 'szczyt': 0.25}}))
            _diag('koniec')
            sys.exit(0)
        sys.exit(0)
    if nazwa == 'film':
        if reszta and reszta[0] == 'lektor':
            dest = Path(reszta[reszta.index('-o') + 1])
            dest.parent.mkdir(parents=True, exist_ok=True)
            dest.write_bytes(b'RIFF' + bytes(60) + b'WAVEfmt ')
            os.utime(dest, (1795853100, 1795853100))
            sys.exit(0)
        sys.exit(0)
    if nazwa == 'html_wideo':
        sys.exit(0)
    sys.exit(2)
if args == ['flota', 'stop', '--json', 't_5b554892', 'odwołane przyciskiem w panelu']:
    scenariusz = (Path(os.environ['HERMES_HOME']) / 'scenariusz').read_text(encoding='utf-8').strip()
    if scenariusz == 'blad':
        sys.exit(2)
    if scenariusz == 'zywe':
        print('{{"kod":1,"lista_ok":true,"zatrzymane":["a","b"],"zywe":["a.scope"]}}')
        sys.exit(1)
    if scenariusz == 'ok':
        print('{{"kod":0,"lista_ok":true,"zatrzymane":["a","b"],"zywe":[]}}')
        sys.exit(0)
    sys.exit(4)
sys.exit(3)
''')
        jarvo.chmod(0o700)
    program = home / 'bin/ffprobe'
    program.write_text('''#!/bin/sh
printf '%s\\n' '{"format":{"duration":"1.0"},"streams":[{"codec_type":"video","width":640,"height":360,"codec_name":"h264","r_frame_rate":"30/1"},{"codec_type":"audio","codec_name":"aac"}]}'
''')
    program.chmod(0o700)
    if os.name == 'nt':
        program.unlink()
        shutil.copyfile(os.environ['PROGRAM_PROBY'], program.with_suffix('.exe'))


def seria(c, p, home):
    url = p + '/edit/'
    film = home / 'jarvo/workspaces/montaż/klip.mp4'
    src = str(film)
    # test_edytor_trasy.py: sprawdzenie pliku bez analizy i z analizą oraz dostępności dodatku.
    assert c.get(url + 'speech', params={'src': src}).json() == {'brak': True}
    analiza = {'v': 2, 'duration': 4.0, 'words': [], 'silences': [], 'plan': []}
    film.with_suffix('.mowa.json').write_text(json.dumps(analiza))
    assert c.get(url + 'speech', params={'src': src}).json() == analiza
    assert c.get(url + 'speech', params={'src': '/etc/passwd'}).status_code == 404
    assert not c.get(url + 'info', params={'path': src}).json()['earshot']
    efekt = c.post(url + 'efekt', json={'path': src, 'rodzaj': 'whoosh', 'dlugosc': 0.6, 'ziarno': 1})
    assert efekt.status_code == 503 and 'earshot' in efekt.json()['detail'].lower()
    python = 'Scripts/python.exe' if os.name == 'nt' else 'bin/python'
    for plik in ('venv-earshot/' + python, 'earshot/earshot/forge/sfx.py'):
        f = home / 'jarvo/narzedzia' / plik
        f.parent.mkdir(parents=True)
        if os.name == 'nt' and plik.endswith('python.exe'):
            shutil.copyfile(os.environ['PROGRAM_PROBY'], f)
        else:
            f.touch()
    assert c.get(url + 'info', params={'path': src}).json()['earshot']
    projekt = {'canvas': {'w': 640, 'h': 360, 'fps': 30}, 'clips': [
        {'id': 'c1', 'src': src, 'in': 0.013, 'out': 0.52},
        {'id': 'c2', 'src': src, 'in': 0.51, 'out': 1.0, 'muted': True}],
        'texts': [], 'audio': []}
    assert c.post(url + 'nle', json={'path': src, 'format': 'otio'}).status_code == 404
    assert c.post(url + 'nle', json={'path': src, 'format': 'nieznany'}).status_code == 400
    for fmt in ('fcpxml', 'otio', 'srt', 'vtt', 'rozdzialy', 'folder'):
        odp = c.post(url + 'nle', json={'path': src, 'project': projekt, 'format': fmt, 'kopie': True})
        assert odp.status_code == 200, (fmt, odp.text[:300])
        cel = Path(odp.json()['path'])
        assert cel.parent == film.parent and (cel.is_dir() if fmt == 'folder' else cel.is_file())
    obcy = str(home / 'plik-poza-flota.mp4')
    for trasa in ('info', 'maska', 'media', 'dzwieki', 'dzwiek-plik', 'muzyka', 'kolor-looki', 'klucz', 'rola',
                  'zmiana', 'stamp', 'nazywo', 'srt', 'speech', 'proxy-file', 'job/brak'):
        c.get(url + trasa)
        c.get(url + trasa, params={'path': obcy, 'src': obcy, 'id': 'brak', 'zadanie': 'złe'})
    for trasa in ('dzwiek', 'wyodrebnij', 'kolor-klatka', 'kolor-scopes', 'kolor-przyblizenie', 'kolor-pomiar',
                  'kolor-auto', 'kolor-dopasuj', 'kolor-naucz', 'glos-tlo', 'glos-probka', 'lektor', 'efekt',
                  'nagranie', 'save', 'zmiana', 'napisy', 'speech', 'proxy', 'export', 'job/brak/cancel', 'nle', 'ujecie'):
        c.post(url + trasa, json={'path': obcy, 'src': obcy})
        c.post(url + trasa, json={}, headers={'sec-fetch-site': 'cross-site'})
