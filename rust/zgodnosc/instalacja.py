"""Pełny cykl instalacji w osobnym zadaniu GitHub Actions, bez checkoutu i bez sekretów."""
import json
import os
import shutil
import subprocess
import sys
import tarfile
import time
from pathlib import Path


WINDOWS = os.name == 'nt'
EXE = 'jarvo.exe' if WINDOWS else 'jarvo'


def sprawdz(warunek, powod):
    if not warunek:
        raise RuntimeError(powod)


def sciezka_bez_pythona(katalog):
    # /usr/bin zawiera zarówno git, jak i Python. Zachowujemy polecenia systemowe potrzebne instalatorowi.
    if WINDOWS:
        sciezka = os.pathsep.join(p for p in os.get_exec_path() if p and not any(
            (Path(p) / nazwa).exists() for nazwa in ('python.exe', 'python3.exe', 'py.exe')))
    else:
        katalog.mkdir()
        for p in os.get_exec_path():
            if p not in ('/bin', '/usr/bin', '/sbin', '/usr/sbin', '/usr/local/bin', '/opt/homebrew/bin'):
                continue
            for plik in Path(p).iterdir() if Path(p).is_dir() else ():
                if 'python' not in plik.name and not (katalog / plik.name).is_symlink() and plik.is_file():
                    (katalog / plik.name).symlink_to(plik)
        sciezka = str(katalog)
    for nazwa in ('python', 'python3'):
        sprawdz(not shutil.which(nazwa, path=sciezka), f'{nazwa} jest w PATH')
    return sciezka


def proba():
    sprawdz(os.environ.get('GITHUB_ACTIONS') == 'true' and os.environ.get('RUNNER_ENVIRONMENT') == 'github-hosted',
            'Wyłącznie na czystej maszynie GitHuba')
    temp = Path(os.environ['RUNNER_TEMP'])
    sha = os.environ['GITHUB_SHA']
    root = temp / 'jarvo-proba'
    sprawdz(not root.exists(), 'Korzeń nie jest pusty')
    paczka = Path(__file__).parent
    kontrola = temp / 'kontrola'
    with tarfile.open(paczka / 'kontrola.tar.gz') as tar:
        tar.extractall(kontrola, filter='data')
    skrypt = [sys.executable, '-IB', str(kontrola / 'tests/live/natywnie_e2e.py')]
    start = temp / 'start'
    start.mkdir()
    instalator = start / EXE
    shutil.copyfile(paczka / EXE, instalator)
    instalator.chmod(0o755)
    cli = root / 'bin/jarvo.cmd' if WINDOWS else Path.home() / '.local/bin/jarvo'
    sprawdz(not cli.exists(), 'Na maszynie jest inne polecenie jarvo')
    env = {k: v for k, v in os.environ.items() if not k.startswith(('GITHUB_', 'ACTIONS_', 'JARVO_', 'PYTHON'))}
    env['JARVO_ROOT'] = str(root)
    env['PATH'] = sciezka_bez_pythona(temp / 'polecenia')
    przed, po = temp / 'przed.json', temp / 'po.json'

    def migawka(plik):
        subprocess.run([*skrypt, 'migawka', '--korzen', root, '--wyjscie', plik], check=True)

    def uruchom(program, *argumenty, kod=0, raport=False):
        print('>>>', program.name, *argumenty, flush=True)
        wynik = subprocess.run([program, *argumenty], cwd=start, env=env, stdin=subprocess.DEVNULL,
                               stdout=subprocess.PIPE if raport else None)
        if raport and wynik.returncode != kod:
            print(wynik.stdout.decode('utf-8', 'replace')[-3500:])
        sprawdz(wynik.returncode == kod, f'{argumenty}: kod {wynik.returncode}, oczekiwano {kod}')
        if raport:
            return json.loads(wynik.stdout)

    def status(dziala):
        s = uruchom(cli, 'status', '--json', kod=0 if dziala else 1, raport=True)
        sprawdz(s['zainstalowane'] and s['serwis']['dziala'] is dziala and s['wersja'] == sha[:12],
                f'Nieprawidłowy stan usługi lub wersja: {s["wersja"]}, {s["serwis"]["dziala"]}')
        print('Wersja', s['wersja'], 'serwis działa:', dziala, flush=True)

    def doctor():
        d = uruchom(cli, 'doctor', '--json', raport=True)
        pola = {w['nazwa']: w for w in d['wyniki']}
        sprawdz(not d['bledy'], 'Błędy w doctor')
        for nazwa in ('Python', 'SQLite', 'SQLite Hermesa'):
            sprawdz(pola[nazwa]['stan'] == 'ok', pola[nazwa])
            print(nazwa, pola[nazwa]['opis'], flush=True)
        sprawdz('3.55.0 w ' in pola['SQLite']['opis'], 'Doctor nie pochodzi z binarki')

    opcje = ['--bez-autostartu'] if sys.platform == 'linux' else []
    migawka(przed)
    try:
        uruchom(instalator, 'instaluj', *opcje)
        instalator.unlink()
        env['PATH'] = str(cli.parent) + os.pathsep + env['PATH']
        status(True)
        doctor()
        uruchom(cli, 'up')
        uruchom(cli, 'down')
        status(False)
        wynik = uruchom(cli, 'update', '--ref', sha, '--json', raport=True)
        sprawdz(wynik['wynik'] == 'aktualne', wynik['wynik'])
        status(False)
        uruchom(cli, 'up')
        status(True)
        uruchom(cli, 'down')
    finally:
        try:
            if cli.is_file():
                uruchom(cli, 'uninstall', '--all', '--yes')
                if WINDOWS:
                    # Proces sprzątający czeka na zwolnienie jarvo.exe i jarvo.cmd.
                    koniec = time.monotonic() + 120
                    while root.exists() and time.monotonic() < koniec:
                        time.sleep(0.5)
                sprawdz(not root.exists() and not cli.exists(), 'Został korzeń lub polecenie')
        finally:
            migawka(po)
            subprocess.run([*skrypt, 'roznica', przed, po, '--artefakty', temp / 'porownanie'], check=True)


if __name__ == '__main__':
    proba()
