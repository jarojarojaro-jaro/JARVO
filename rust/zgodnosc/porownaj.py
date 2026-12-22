"""Porównanie procesów na Linuksie. Wyrocznia: archiwum z archiwum.sh, nie bieżące źródła."""
from __future__ import annotations

import argparse
import difflib
import hashlib
import json
import os
import random
import re
import sqlite3
import select
import signal
import shutil
import stat
import subprocess
import sys
import tarfile
import tempfile
import time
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
        if nazwa in ('checkout/.venv/bin/python', 'home/.local/bin/jarvo') or nazwa.endswith('/uv') or dane.startswith(b'#!/'):
            p.chmod(0o755)
    for p in kat.rglob('*'):
        os.utime(p, (1797854400, 1797854400))


class Proces(subprocess.Popen):
    """Linux: wait4 przypisuje szczyt RSS do tej jednej próby, nie do całej grupy dzieci."""

    def _try_wait(self, flags):
        pid, status, statystyki = os.wait4(self.pid, flags)
        if pid:
            self.rss_kib = statystyki.ru_maxrss
        return pid, status


def sledz(kat, cmd, env):
    # Dopiero po kompletnym wierszu zmieniamy log; nie zgadujemy czasu startu procesu.
    p = kat / 'root/logi/panel.log'
    with Proces(cmd, cwd=kat, env=env, stdin=subprocess.DEVNULL,
                stdout=subprocess.PIPE, stderr=subprocess.PIPE) as proces:
        dane = bytearray()

        def odbierz(tekst):
            while tekst not in dane:
                if not select.select([proces.stdout], [], [], 5)[0]:
                    raise TimeoutError(f'{cmd}: nie otrzymano {tekst!r}, odebrano {dane!r}')
                blok = os.read(proces.stdout.fileno(), 4096)
                if not blok:
                    raise RuntimeError(f'{cmd}: koniec przed {tekst!r}')
                dane.extend(blok)

        try:
            odbierz('żółć gotowe\n'.encode())
            with p.open('ab') as f:
                f.write('nowy 1\npół'.encode())
            odbierz(b'nowy 1\n')
            p.write_bytes(b'po rotacji\n')
            odbierz(b'po rotacji\n')
            proces.send_signal(signal.SIGINT)
            koniec, bledy = proces.communicate(timeout=5)
            return proces, bytes(dane) + koniec, bledy
        finally:
            if proces.poll() is None:
                proces.kill()


# Część wydań CPythona pobiera entropię bez przejścia przez libc. Podajemy tę samą
# świeżą próbkę na granicy systemowej, przed importem Jarva. Nie zmieniamy token_hex.
PROBA_LOSOWANIA = '''
import os, runpy, sys
fd = int(os.environ["PROBA_JARVO_LOSOWANIE_FD"])
systemowe = os.urandom
def probka(n):
    if n != 32:
        return systemowe(n)
    os.urandom = systemowe
    return os.pread(fd, n, 0)
os.urandom = probka
sys.argv.pop(0)
runpy.run_path(sys.argv[0], run_name="__main__")
'''


def uruchom(kat, cmd, argv, zegar, kolumny, losowanie, obciazenie):
    env = dict(PATH=str(kat / 'bin'), HOME=str(kat / 'home'), TMPDIR=str(kat / 'tmp'),
               JARVO_ROOT=str(kat / 'root'), LC_ALL='C.UTF-8', TZ='UTC', LD_PRELOAD=str(zegar),
               COLUMNS=str(kolumny), PYTHONPATH=str(kat / 'obcy'))
    if obciazenie:
        env['PROBA_JARVO_OBCIAZENIE'] = obciazenie
    if argv[:2] == ['komputer', 'on']:
        env['JARVO_CHROME_PROBA'] = str(kat / 'nie-ma')
    deskryptory = ()
    if losowanie is not None:
        deskryptory = (losowanie,)
        env['PROBA_JARVO_LOSOWANIE_FD'] = str(losowanie)
        if cmd[0] == sys.executable:
            cmd = [*cmd[:-1], '-c', PROBA_LOSOWANIA, cmd[-1]]
    start = time.perf_counter_ns()
    if argv[:1] == ['logs'] and '-f' in argv:
        r, stdout, stderr = sledz(kat, [*cmd, *argv], env)
    else:
        with Proces([*cmd, *argv], cwd=kat, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                    stderr=subprocess.PIPE, pass_fds=deskryptory) as r:
            try:
                stdout, stderr = r.communicate(input=b'', timeout=30)
            except subprocess.TimeoutExpired:
                r.kill()
                raise
    czas_us = (time.perf_counter_ns() - start) // 1000
    return dict(kod=r.returncode, stdout=stdout, stderr=stderr, pliki=pliki(kat)), (czas_us, r.rss_kib)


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


def oczekiwane(stdout, argv, proba, binarka, lock):
    """Decyzja 31: zmieniamy tylko dokładnie znane pola wyroczni, nigdy odpowiedź binarki."""
    wersja = sys.version.split()[0]
    if argv[:1] in (['instaluj'], ['up']) and (proba / 'root/dokument.docx').exists():
        pin = lock['narzedzia']['python313']['wersja'].split('+')[0]
        przed = f'    platforma linux-x64, Python {wersja}\n'.encode()
        if stdout.count(przed) != 1:
            raise ValueError('brak jednoznacznego nagłówka instalacji w wyroczni')
        return stdout.replace(przed, f'    platforma linux-x64, Python {pin}\n'.encode())
    if argv not in (['doctor'], ['doctor', '--json']) and argv[2:] != ['doctor', '--json']:
        return stdout
    hermes = proba / 'root/program/hermes' / lock['hermes']['commit'][:12] / '.venv'
    py = hermes / 'bin/python'
    if not py.is_file():
        stan, opis = 'blad', 'brak interpretera Hermesa'
        rada = 'Uruchom instalację (jarvo instaluj): zainstaluje Pythona 3.13 z narzędzi instalacji i środowisko Hermesa.'
    elif (hermes / 'pyvenv.cfg').is_file():
        stan, opis, rada = 'ok', f'3.13.17 ({py})', ''
    else:
        stan, opis = 'uwaga', f'nie da się ustalić wersji interpretera: {py}'
        rada = 'Uruchom instalację ponownie (jarvo instaluj): odtworzy środowisko z metadanymi wersji.'
    python = f'{wersja} ({sys.executable})'
    sqlite = f'{sqlite3.sqlite_version} z FTS5 (remove_diacritics)'
    nowy_sqlite = f'3.55.0 w {binarka} z FTS5 (remove_diacritics)'
    blad, uwaga = int(stan == 'blad'), int(stan == 'uwaga')
    if '--json' in argv:
        d = json.loads(stdout)
        if (json.dumps(d, ensure_ascii=False, indent=2) + '\n').encode() != stdout:
            raise ValueError('nieznany format doctor w wyroczni')
        pola = {w['nazwa']: w for w in d['wyniki']}
        for nazwa, tresc in [('Python', python), ('SQLite', sqlite)]:
            if pola[nazwa] != dict(nazwa=nazwa, stan='ok', opis=tresc, rada=''):
                raise ValueError(f'nieznany wynik wyroczni: {pola[nazwa]}')
        pola['Python'].update(stan=stan, opis=opis, rada=rada)
        pola['SQLite']['opis'] = nowy_sqlite
        d['bledy'] += blad
        d['uwagi'] += uwaga
        return (json.dumps(d, ensure_ascii=False, indent=2) + '\n').encode()
    tekst = stdout.decode()
    przed = f'  [ok]    Python: {python}\n  [ok]    SQLite: {sqlite}\n'
    suma = re.search(r'Wynik: (\d+) ok, (\d+) uwag, (\d+) błędów\.\n\Z', tekst)
    if tekst.count(przed) != 1 or not suma or stan != 'blad':
        raise ValueError('nieznany format tekstowy doctor w wyroczni')
    ok, uwagi, bledy = map(int, suma.groups())
    po = f'  [błąd]  Python: {opis}\n          rada: {rada}\n  [ok]    SQLite: {nowy_sqlite}\n'
    return (tekst[:suma.start()].replace(przed, po) + f'Wynik: {ok-1} ok, {uwagi} uwag, {bledy+1} błędów.\n').encode()


def porownaj(baza, polecenia, argv, dane, zegar, kolumny):
    # Dwa niezależne drzewa podstawiane pod tę samą ścieżkę. Żadnej normalizacji ścieżek w wynikach.
    with tempfile.TemporaryDirectory(dir=baza) as tmp:
        d = Path(tmp)
        przygotuj(d / 'python', dane(d / 'proba') if callable(dane) else dane)
        shutil.copytree(baza / 'app', d / 'python' / 'app', symlinks=True)
        shutil.copytree(d / 'python', d / 'rust', symlinks=True)
        wyniki = []
        obciazenie = ' '.join(str(round(x * 65536)) for x in os.getloadavg()) if argv[:1] == ['stan'] else None
        # Założenie profilu lekkiego losuje 32 bajty. Ta sama próbka systemowa dla obu pustych drzew.
        losowanie = os.memfd_create('proba-jarvo') if argv == ['local-ai', 'off'] else None
        try:
            if losowanie is not None:
                os.write(losowanie, os.urandom(32))
            for nazwa, cmd in polecenia.items():
                (d / nazwa).rename(d / 'proba')
                wyniki.append(uruchom(d / 'proba', cmd, argv, zegar, kolumny, losowanie, obciazenie))
                (d / 'proba').rename(d / nazwa)
        finally:
            if losowanie is not None:
                os.close(losowanie)
        (oryginal, pomiar_py), (rust, pomiar_rs) = wyniki
        if b'Traceback (most recent call last)' in oryginal['stderr']:
            raise RuntimeError(oryginal['stderr'].decode(errors='replace'))
        if 'doctor' in argv or argv[:1] in (['instaluj'], ['up']):
            lock = json.loads((baza / 'app/vendor/natywne.lock.json').read_bytes())
            # Ścieżki w wyniku są sprzed przemianowania drzewa na „python”.
            (d / 'python').rename(d / 'proba')
            oryginal['stdout'] = oczekiwane(oryginal['stdout'], argv, d / 'proba',
                                            (baza / 'app/bin/jarvo').resolve(), lock)
        return list(roznice(oryginal, rust)), pomiar_py, pomiar_rs


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument('archiwum', type=Path)
    ap.add_argument('binarka', type=Path)
    ap.add_argument('--ziarno', type=int, default=20261221)
    ap.add_argument('--grupa', choices=('poczatek', 'odczyt', 'serwis', 'program', 'wszystkie'), default='wszystkie')
    ap.add_argument('--kolumny', type=int, default=80)
    ap.add_argument('--pomiar', action='store_true', help='wypisz czasy w µs i szczyt RSS w KiB przed i po')
    args = ap.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        baza = Path(tmp)
        app = baza / 'app'
        with tarfile.open(args.archiwum) as tar:
            tar.extractall(app, filter='data')
        (app / 'bin').mkdir()
        program = app / 'bin' / 'jarvo'
        program.symlink_to(args.binarka.resolve(strict=True))
        polecenia = {'python': [sys.executable, '-I', '-B', '-u', '-X', 'utf8', 'app/jarvo/start.py'],
                     'rust': ['./app/bin/jarvo']}
        zegar = baza / 'zegar.so'
        subprocess.run(['cc', '-shared', '-fPIC', '-o', zegar, Path(__file__).with_name('zegar.c')], check=True)

        def przypadki():
            if args.grupa in ('poczatek', 'wszystkie'):
                yield from poczatek(random.Random(args.ziarno))
            if args.grupa in ('odczyt', 'wszystkie'):
                import odczyt
                yield from odczyt.przypadki(app, random.Random(args.ziarno))
            if args.grupa in ('serwis', 'wszystkie'):
                import serwis
                yield from serwis.przypadki()
            if args.grupa in ('program', 'wszystkie'):
                import program as pozostale
                yield from pozostale.przypadki()

        rozne = 0
        for i, (argv, dane) in enumerate(przypadki(), 1):
            diff, py, rs = porownaj(baza, polecenia, argv, dane, zegar, args.kolumny)
            if args.pomiar:
                print('pomiar', i, *py, *rs, json.dumps(argv, ensure_ascii=False), sep='\t')
            if diff:
                rozne += 1
                print(i, json.dumps(argv, ensure_ascii=False), *diff, sep='\n')
        print(f'Przypadki: {i}, różnice: {rozne}, ziarno: {args.ziarno}, kolumny: {args.kolumny}')
        return int(rozne > 0)


if __name__ == '__main__':
    sys.exit(main())
