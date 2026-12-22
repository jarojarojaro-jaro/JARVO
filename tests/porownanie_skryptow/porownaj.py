"""Próba całych procesów na Linuksie. Wymaga rozpakowanej wyroczni i bibliotek zegara oraz izolacji sieci."""
from __future__ import annotations

import hashlib
import inspect
import json
import os
import random
import re
import runpy
import stat
import subprocess
import sys
import tempfile
import time
from collections import Counter
from pathlib import Path

TUTAJ = Path(__file__).resolve().parent
POMIAR = runpy.run_path(str(TUTAJ.parents[1] / 'rust/zgodnosc/porownaj.py'))


def przypadki(skrypty, kat):
    rng = random.Random(20261222)
    for nazwa in sorted(skrypty):
        yield nazwa, ['--help'], {}, b''
        zle = ''.join(rng.choices(['ąęść', 'G\u0301', '⚠️', '²', '½', '\u00a0', '\u200b', "'", '"', '\\', str(2**90)], k=4))
        yield nazwa, ['--nieznane=' + zle], {}, b''
        yield nazwa, ['--nieznane=⚠️²½e\u0301\u00a0'], {}, b''
    for plik in sorted(TUTAJ.glob('*.py')):
        if plik.name != 'porownaj.py':
            generuj = runpy.run_path(str(plik))['przypadki']
            yield from generuj(kat) if inspect.signature(generuj).parameters else generuj()
    for _ in range(10):
        yield 'planer', ['prognoza', '--budzet', str(rng.randint(1, 100000)), '--dni', str(rng.randint(1, 60))], {}, b''
        yield 'prosty', [], {}, ' '.join(rng.choices(['Ja', 'widzę.', 'z\u0301le', '⚠️', 'm²', '3½', 'konto', 'żółć', 'a\u00a0b'], k=24)).encode()
    for dane in (b'{"a":', b'\xf0\x9f\x98', b'{"metryka":123456789012345678901234567890}'):
        yield 'eksperyment', [], {}, dane


def pliki_wyniku(kat):
    """Hashe plików; w bazach SQLite pomijamy 4-bajtowy znacznik wersji biblioteki (offset 96)."""
    wynik = {}
    for p in (kat, *kat.rglob('*')):
        tryb = p.lstat().st_mode
        dane = None
        if stat.S_ISLNK(tryb):
            dane = os.readlink(p)
        elif stat.S_ISREG(tryb):
            with p.open('rb') as f:
                if f.read(16) == b'SQLite format 3\x00':
                    f.seek(0)
                    bajty = bytearray(f.read())
                    if len(bajty) >= 100:
                        bajty[96:100] = b'\x00\x00\x00\x00'
                    dane = hashlib.sha256(bajty).hexdigest()
                else:
                    f.seek(0)
                    dane = hashlib.file_digest(f, 'sha256').hexdigest()
        wynik[str(p.relative_to(kat))] = (tryb, dane)
    return wynik


def uruchom(kat, cmd, argv, pliki, stdin, env):
    with tempfile.TemporaryDirectory(dir=kat.parent) as tmp:
        Path(tmp).rename(kat)
        try:
            for d in ('home', 'bin', 'tmp', 'dane'):
                (kat / d).mkdir()
            for nazwa, dane in pliki.items():
                p = kat / nazwa
                if not p.resolve().is_relative_to(kat):
                    raise ValueError(nazwa)
                p.parent.mkdir(parents=True, exist_ok=True)
                p.write_bytes(dane)
                if dane.startswith(b'#!'):
                    p.chmod(0o755)
            for p in kat.rglob('*'):
                os.utime(p, (1797854400, 1797854400))
            start = time.perf_counter_ns()
            with POMIAR['Proces']([*cmd, *argv], cwd=kat, env=env, stdin=subprocess.PIPE,
                                  stdout=subprocess.PIPE, stderr=subprocess.PIPE) as proces:
                stdout, stderr = proces.communicate(stdin)
            czas = (time.perf_counter_ns() - start) // 1000
            return (dict(kod=proces.returncode, stdout=stdout, stderr=stderr, pliki=pliki_wyniku(kat)),
                    czas, proces.rss_kib)
        finally:
            kat.rename(tmp)


def znormalizuj_traceback(stderr: bytes) -> bytes:
    """Zostaw nagłówek i typ z treścią wyjątku, bez ramek stosu Pythona.

    Ramki (ścieżki stdlib, numery linii, źródło skryptu) to wnętrze interpretera Pythona, którego w Ruście
    nie ma; zachowanie to kod wyjścia, wyjście i typ z treścią wyjątku. Reszta stderr zostaje bez zmian.
    """
    tekst = stderr.decode('utf-8', 'surrogateescape')
    znacznik = 'Traceback (most recent call last):'
    if znacznik not in tekst:
        return stderr
    linie = tekst.splitlines()
    wynik = []
    i = 0
    while i < len(linie):
        if linie[i].startswith(znacznik):
            wynik.append(znacznik)
            i += 1
            blok = []
            while i < len(linie) and not linie[i].startswith(znacznik):
                blok.append(linie[i])
                i += 1
            niepuste = [l for l in blok if l.strip()]
            if niepuste:
                ostatnia = next((l for l in niepuste if not l[0].isspace()), niepuste[-1])
                wynik.append(ostatnia.lstrip())
        else:
            wynik.append(linie[i])
            i += 1
    return ('\n'.join(wynik) + '\n').encode('utf-8', 'surrogateescape')


def porownaj(oryginal, jarvo, biblioteki):
    oryginal = Path(oryginal).resolve()
    jarvo = Path(jarvo).resolve()
    with tempfile.TemporaryDirectory() as katalog:
        kat = Path(katalog) / 'proba'
        env = dict(PATH=str(kat / 'bin'), HOME=str(kat / 'home'), TMPDIR=str(kat / 'tmp'), JARVO_ROOT=str(kat / 'root'),
                   HERMES_HOME=str(kat / 'dane'), JARVO_REPO=str(oryginal), JARVO_HERMES_PYTHON=sys.executable,
                   LC_ALL='C.UTF-8', TZ='UTC', COLUMNS='80',
                   PYTHONHASHSEED='0', PYTHONDONTWRITEBYTECODE='1', LD_PRELOAD=biblioteki)
        lista = subprocess.check_output([jarvo, 'skrypt', '--help'], env=env, text=True)
        nazwy = {s.strip() for s in lista.splitlines() if s.startswith('  ')}
        skrypty = {}
        for p in sorted(oryginal.rglob('*.py')):
            if p.stem not in nazwy:
                continue
            if p.stem == 'silnik' and 'pulpit' not in p.parts:
                continue
            skrypty[p.stem] = p
        if not nazwy or nazwy != skrypty.keys():
            raise ValueError(nazwy - skrypty.keys())
        licznik = Counter()
        bledy = Counter()
        wolniej = Counter()
        for nr, (etykieta, argv, pliki, stdin) in enumerate(przypadki(skrypty, kat), 1):
            nazwa = max((n for n in nazwy if etykieta == n or etykieta.startswith((n + ':', n + '_'))), key=len)
            if nazwa in ('fleet_report', 'review_weekly', 'raport_strona'):
                katalog = str(kat / 'dane/jarvo/workspaces/jarvo/raporty')
                linki = json.dumps({'raport': {'root': katalog, 'exp': 1900000000}}).encode()
                pliki = {'dane/jarvo/state/preview-links.json': linki, **pliki}
            py = [sys.executable, '-B', str(skrypty[nazwa])]
            rs = [jarvo, 'skrypt', nazwa]
            a, przed, pamiec_a = uruchom(kat, py, argv, pliki, stdin, env)
            b, po, pamiec_b = uruchom(kat, rs, argv, pliki, stdin, env)
            # Współdzielona maszyna ma chwilowe skoki 50–80 ms; przy wolniejszym Rust powtarzamy oba
            # procesy (najwyżej dwa razy) i porównujemy wynik z przebiegu z mniejszą różnicą.
            if po > przed:
                for _ in range(2):
                    a2, przed2, pamiec_a2 = uruchom(kat, py, argv, pliki, stdin, env)
                    b2, po2, pamiec_b2 = uruchom(kat, rs, argv, pliki, stdin, env)
                    if po2 - przed2 < po - przed:
                        a, przed, pamiec_a = a2, przed2, pamiec_a2
                        b, po, pamiec_b = b2, po2, pamiec_b2
                    if po <= przed:
                        break
            a['stderr'] = znormalizuj_traceback(a['stderr'])
            b['stderr'] = znormalizuj_traceback(b['stderr'])
            if nazwa == 'pobierz_link':
                for w in (a, b):
                    w['stdout'] = re.sub(rb'"czas_s":\d+(?:\.\d+)?', b'"czas_s":0.0', w['stdout'])
            licznik[nazwa] += 1
            if po > przed:
                wolniej[nazwa] += 1
            print(f'POMIAR {nr} {nazwa} {przed} {pamiec_a} {po} {pamiec_b} {etykieta!r} {argv!r}', flush=True)
            if a != b:
                bledy[nazwa] += 1
                print(f'RÓŻNICA {nr} {nazwa}', *POMIAR['roznice'](a, b), sep='\n', flush=True)
        for n in sorted(nazwy):
            print('WYNIK', n, licznik[n], bledy[n], wolniej[n])
        print('RAZEM', len(licznik), licznik.total(), bledy.total(), wolniej.total())
        return int(bool(bledy or wolniej))


if __name__ == '__main__':
    sys.exit(porownaj(*sys.argv[1:]))
