"""Porównanie procesów na Linuksie. Wyrocznia: archiwum z archiwum.sh, nie bieżące źródła."""
from __future__ import annotations

import argparse
import difflib
import hashlib
import json
import os
import random
import shutil
import stat
import subprocess
import sys
import tarfile
import tempfile
from pathlib import Path


# Nazwy z c69cbc2b, niezależne od listy poleceń zgłaszanych przez program w Ruście.
POLECENIA = ('instaluj serwis up down status panel chat logs autostart wiedza rutyny android telefon '
             'local-ai oddaj przed-restartem sesja stan flota dodatki agent komputer doctor update '
             'uninstall version wersja help pomoc').split()
PODPOLECENIA = {
    'panel': 'siec klucz', 'panel siec': 'on off status wyloguj https',
    'wiedza': 'kompiluj klucze lint indeksuj status archiwizuj przenies streszczenie napraw-huby pamiec doctor',
    'android': 'status on off ekran', 'telefon': 'status on off przydziel zabierz spis',
    'local-ai': 'status on off zainstaluj', 'flota': 'os stop', 'agent': 'nowy lista wdroz',
    'komputer': 'on off status okno pauza wznow dziennik wyczysc karta hasla',
}


def poczatek(rng):
    # test_natywne_cli: start.py, test_version_i_help, pomoc po polsku i oba zapisy korzenia.
    for nazwa in ('version', 'wersja', '--wersja'):
        yield [nazwa], {}
    yield ['--korzen', 'Michał Żółć', '--wersja'], {}
    yield ['--korzen=~/a b', 'version'], {}
    for dane in (b'{"app":', b'{"app":"\xf0\x9f\x98', b'{"app":null}', b'{"app":"brak"}',
                 b'{"app":"kod"}', b'{"app":1180591620717411303424}'):
        yield ['version'], {'root/program/current.json': dane, 'kod/.jarvo-wersja': b'a' * 40 + b'\n',
                            'kod/jarvo/start.py': b''}
    for argv in (['-h'], ['--help'], ['help'], ['pomoc'], ['pomoc', 'status'], ['help', 'nie-ma'],
                 ['help', 'nie-ma', 'nadmiar'], ['--korzen', 'inne', 'help'], ['--wersja', '--help'],
                 ['autostart', 'wlacz'], ['status', '--nieznana'], ['chat', '--profil', '../x'],
                 ['chat', '--tryb', 'yolo'], ['logs', '-n', 'nie-liczba']):
        yield argv, {}
    for nazwa in POLECENIA:
        yield ['help', nazwa], {}
        yield [nazwa, '--help'], {}
    for nazwa, dzieci in PODPOLECENIA.items():
        for dziecko in dzieci.split():
            yield [*nazwa.split(), dziecko, '--help'], {}
    for _ in range(12):
        temat = ''.join(rng.choices(['ąęść', 'G\u0301', '\u200b', "'", '"', '\n', '\\', str(2**90)], k=4))
        yield ['help', temat], {}


def pliki(kat):
    wynik = {}
    for p in (kat, *kat.rglob('*')):
        tryb = p.lstat().st_mode
        dane = None
        if stat.S_ISLNK(tryb):
            dane = os.readlink(p)
        elif stat.S_ISREG(tryb):
            with p.open('rb') as f:
                dane = hashlib.file_digest(f, 'sha256').hexdigest()
        wynik[str(p.relative_to(kat))] = (tryb, dane)
    return wynik


def przygotuj(kat, pliki_wejsciowe):
    for nazwa in ('home', 'bin', 'tmp'):
        (kat / nazwa).mkdir(parents=True)
    (kat / 'obcy').mkdir()
    (kat / 'obcy' / 'jarvo.py').write_text("raise RuntimeError('cudzy PYTHONPATH')\n")
    for program in ('git', 'tailscale', 'systemctl', 'loginctl', 'lsof', 'ss', 'adb', 'xdg-open'):
        p = kat / 'bin' / program
        p.write_text('#!/bin/sh\nprintf "%s\\n" "$0" "$@" >> "$HOME/procesy"\nexit 1\n')
        p.chmod(0o755)
    for nazwa, dane in pliki_wejsciowe.items():
        p = kat / nazwa
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_bytes(dane)
    for p in kat.rglob('*'):
        os.utime(p, (1797854400, 1797854400))


def uruchom(kat, cmd, argv, zegar, kolumny):
    env = dict(PATH=str(kat / 'bin'), HOME=str(kat / 'home'), TMPDIR=str(kat / 'tmp'),
               JARVO_ROOT=str(kat / 'root'), LC_ALL='C.UTF-8', TZ='UTC', LD_PRELOAD=str(zegar),
               COLUMNS=str(kolumny), PYTHONPATH=str(kat / 'obcy'))
    r = subprocess.run([*cmd, *argv], cwd=kat, env=env, input=b'', capture_output=True, timeout=30)
    return dict(kod=r.returncode, stdout=r.stdout, stderr=r.stderr, pliki=pliki(kat))


def roznice(a, b):
    for pole, wartosc in a.items():
        if wartosc == b[pole]:
            continue
        if pole == 'pliki':
            for k in sorted(wartosc.keys() | b[pole].keys()):
                if wartosc.get(k) != b[pole].get(k):
                    yield f'{k}: {wartosc.get(k)} != {b[pole].get(k)}'
        elif isinstance(wartosc, bytes):
            linie = [x.decode('utf-8', 'backslashreplace').splitlines(keepends=True) for x in (wartosc, b[pole])]
            yield pole + ': ' + ''.join(difflib.unified_diff(*linie, 'c69cbc2b', 'rust', n=1))
        else:
            yield f'{pole}: {wartosc} != {b[pole]}'


def porownaj(baza, polecenia, argv, dane, zegar, kolumny):
    # Dwa niezależne drzewa podstawiane pod tę samą ścieżkę. Żadnej normalizacji ścieżek w wynikach.
    with tempfile.TemporaryDirectory(dir=baza) as tmp:
        d = Path(tmp)
        przygotuj(d / 'python', dane)
        shutil.copytree(baza / 'app', d / 'python' / 'app', symlinks=True)
        shutil.copytree(d / 'python', d / 'rust', symlinks=True)
        wyniki = []
        for nazwa, cmd in polecenia.items():
            (d / nazwa).rename(d / 'proba')
            wyniki.append(uruchom(d / 'proba', cmd, argv, zegar, kolumny))
            (d / 'proba').rename(d / nazwa)
        if b'Traceback (most recent call last)' in wyniki[0]['stderr']:
            raise RuntimeError(wyniki[0]['stderr'].decode(errors='replace'))
        return list(roznice(*wyniki))


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument('archiwum', type=Path)
    ap.add_argument('binarka', type=Path)
    ap.add_argument('--ziarno', type=int, default=20261221)
    ap.add_argument('--kolumny', type=int, default=80)
    args = ap.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        baza = Path(tmp)
        app = baza / 'app'
        with tarfile.open(args.archiwum) as tar:
            tar.extractall(app, filter='data')
        (app / 'bin').mkdir()
        program = app / 'bin' / 'jarvo'
        program.symlink_to(args.binarka.resolve(strict=True))
        polecenia = {'python': [sys.executable, '-I', '-B', '-X', 'utf8', 'app/jarvo/start.py'],
                     'rust': ['./app/bin/jarvo']}
        zegar = baza / 'zegar.so'
        subprocess.run(['cc', '-shared', '-fPIC', '-o', zegar, Path(__file__).with_name('zegar.c')], check=True)
        rozne = 0
        for i, (argv, dane) in enumerate(poczatek(random.Random(args.ziarno)), 1):
            diff = porownaj(baza, polecenia, argv, dane, zegar, args.kolumny)
            if diff:
                rozne += 1
                print(i, json.dumps(argv, ensure_ascii=False), *diff, sep='\n')
        print(f'Przypadki: {i}, różnice: {rozne}, ziarno: {args.ziarno}, kolumny: {args.kolumny}')
        return int(rozne > 0)


if __name__ == '__main__':
    sys.exit(main())
