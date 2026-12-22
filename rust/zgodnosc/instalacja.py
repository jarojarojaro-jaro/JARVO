"""Pełny cykl instalacji w osobnym zadaniu GitHub Actions, bez checkoutu i bez sekretów."""
import hashlib
import json
import os
import shutil
import subprocess
import sys
import tarfile
import tempfile
import time
from pathlib import Path


WINDOWS = os.name == 'nt'
EXE = 'jarvo.exe' if WINDOWS else 'jarvo'
PANEL = 'jarvo-panel.exe' if WINDOWS else 'jarvo-panel'
STARA = 'c69cbc2b2a434521151e503b3b7ae0e2e17ae97a'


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
                if 'python' in plik.name or (katalog / plik.name).is_symlink():
                    continue
                if os.access(plik, os.X_OK) and os.path.isfile(plik):
                    (katalog / plik.name).symlink_to(plik)
        sciezka = str(katalog)
    for nazwa in ('python', 'python3'):
        sprawdz(not shutil.which(nazwa, path=sciezka), f'{nazwa} jest w PATH')
    return sciezka


def przygotuj_wydanie(paczka, temp, sha):
    """Lokalny katalog wydania z prawdziwymi plikami z tego samego biegu, bez publikacji."""
    nowa = temp / 'nowa'
    with tarfile.open(paczka / 'nowa.tar.gz') as tar:
        tar.extractall(nowa, filter='data')
    (nowa / '.jarvo-wersja').write_text(sha + '\n', encoding='ascii')
    skrot, plat = (paczka / 'jarvo_rdzen.skrot').read_text(encoding='ascii').split()
    wydanie = temp / 'wydania' / f'rdzen-{skrot[:12]}'
    wydanie.mkdir(parents=True)
    modul = 'jarvo_rdzen.pyd' if WINDOWS else 'jarvo_rdzen.abi3.so'
    komputer = 'jarvo-komputer.exe' if WINDOWS else 'jarvo-komputer'
    pliki = {
        PANEL: f'jarvo-panel-{plat}{Path(PANEL).suffix}',
        EXE: f'jarvo-{plat}{Path(EXE).suffix}',
        modul: f'jarvo_rdzen-{plat}{Path(modul).suffix}',
        komputer: f'jarvo-komputer-{plat}{Path(komputer).suffix}',
    }
    sumy = []
    for plik, nazwa in pliki.items():
        cel = wydanie / nazwa
        shutil.copyfile(paczka / plik, cel)
        with cel.open('rb') as f:
            sumy.append(f'{hashlib.file_digest(f, "sha256").hexdigest()}  {nazwa}\n')
    (wydanie / 'SUMY.txt').write_text(''.join(sumy), encoding='ascii')
    return nowa, wydanie.parent.as_uri()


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
    skrypt = [sys.executable, '-IB', '-X', 'utf8', str(kontrola / 'tests/live/natywnie_e2e.py')]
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

    def status(dziala, wersja=sha):
        s = uruchom(cli, 'status', '--json', kod=0 if dziala else 1, raport=True)
        sprawdz(s['zainstalowane'] and s['serwis']['dziala'] is dziala and s['wersja'] == wersja[:12],
                f'Nieprawidłowy stan usługi lub wersja: {s["wersja"]}, {s["serwis"]["dziala"]}')
        if wersja == sha:
            sprawdz((root / 'program/app' / wersja[:12] / 'bin' / PANEL).is_file(),
                    f'Brak {PANEL} w katalogu wersji')
        print('Wersja', s['wersja'], 'serwis działa:', dziala, flush=True)

    def doctor():
        d = uruchom(cli, 'doctor', '--json', raport=True)
        pola = {w['nazwa']: w for w in d['wyniki']}
        sprawdz(not d['bledy'], 'Błędy w doctor')
        for nazwa in ('Python', 'SQLite', 'SQLite Hermesa'):
            sprawdz(pola[nazwa]['stan'] == 'ok', pola[nazwa])
            print(nazwa, pola[nazwa]['opis'], flush=True)
        sprawdz('3.55.0 w ' in pola['SQLite']['opis'], 'Doctor nie pochodzi z binarki')
        uruchom(cli, 'wiedza', 'lint', '--strict')

    opcje = ['--bez-autostartu'] if sys.platform == 'linux' else []

    def sprawdz_odmowe():
        with tempfile.TemporaryDirectory(dir=temp) as katalog:
            obcy = Path(katalog)
            dokument = obcy / 'dokument.txt'
            dokument.write_bytes(b'dane')
            for polecenie in ('instaluj', 'up'):
                uruchom(instalator, '--korzen', obcy, polecenie, kod=1)
                sprawdz(list(obcy.iterdir()) == [dokument] and dokument.read_bytes() == b'dane',
                        'Instalator zmienił obcy katalog')
            if not WINDOWS:
                cel = obcy / 'cel'
                cel.mkdir()
                korzen = obcy / 'korzen'
                korzen.mkdir()
                (korzen / 'program').symlink_to(cel, target_is_directory=True)
                uruchom(instalator, '--korzen', korzen, 'instaluj', kod=1)
                sprawdz(not list(cel.iterdir()), 'Zapis przez dowiązanie katalogu programu')

    def migracja():
        nowa, wydania = przygotuj_wydanie(paczka, temp, sha)
        stara = root / 'program/app' / STARA[:12]
        with tarfile.open(paczka / 'kontrola.tar.gz') as tar:
            tar.extractall(stara, filter='data')
        for app in (stara, kontrola):
            (app / '.jarvo-wersja').write_text(STARA + '\n', encoding='ascii')
        uruchom(Path(sys.executable), '-I', '-X', 'utf8', stara / 'jarvo/start.py', 'instaluj', *opcje)
        env['PATH'] = str(cli.parent) + os.pathsep + env['PATH']
        status(True, STARA)
        dane = root / 'dane/próba-migracji.txt'
        dane.write_text('Żółć', encoding='utf-8')
        env['JARVO_RDZEN_WYDANIA'] = wydania
        for cel, katalog in ((sha, nowa), (STARA, kontrola)):
            env['JARVO_FAKE_KOD'] = str(katalog)
            wynik = uruchom(cli, 'update', '--ref', cel, '--json', raport=True)
            sprawdz(wynik['wynik'] == 'zaktualizowano', wynik['wynik'])
            status(True, cel)
            sprawdz(dane.read_text(encoding='utf-8') == 'Żółć', 'Zmienione dane właściciela')
            if cel == sha:
                doctor()
            else:
                d = uruchom(cli, 'doctor', '--json', raport=True)
                sqlite = next(w for w in d['wyniki'] if w['nazwa'] == 'SQLite')
                sprawdz(' w ' not in sqlite['opis'] and not d['bledy'], 'Nie wróciła diagnoza oryginału')
        uruchom(cli, 'down')

    migawka(przed)
    try:
        if sys.argv[1:] == ['migracja']:
            return migracja()
        sprawdz_odmowe()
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
            # Instalacja może się przerwać po zapisie spisu narzędzi, ale przed założeniem polecenia w PATH.
            if cli.is_file() or (root / 'stan/narzedzia.json').is_file():
                if cli.is_file():
                    polecenie = [cli]
                elif sys.argv[1:] == ['migracja']:
                    polecenie = [Path(sys.executable), '-I', '-X', 'utf8', kontrola / 'jarvo/start.py']
                else:
                    polecenie = [root / 'program/app' / sha[:12] / 'bin' / EXE]
                uruchom(*polecenie, 'uninstall', '--all', '--yes')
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
