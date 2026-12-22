"""Próba na maszynach GitHuba. SQLite i zegar takie same w obu procesach."""
import os
from pathlib import Path
import subprocess
import sys
import sysconfig
import tempfile
import tomllib

K = Path(__file__).resolve().parent
RUST = K.parents[1] / 'rust'
WINDOWS = sys.platform == 'win32'


def sqlite(tmp, env):
    with (RUST / 'Cargo.lock').open('rb') as f:
        pakiety = tomllib.load(f)['package']
    wersja, = (p['version'] for p in pakiety if p['name'] == 'libsqlite3-sys')
    cargo = Path(os.environ.get('CARGO_HOME', Path.home() / '.cargo'))
    c = next((cargo / 'registry/src').glob(f'*/libsqlite3-sys-{wersja}/sqlite3/sqlite3.c'))
    args = ['-DSQLITE_ENABLE_COLUMN_METADATA', '-DSQLITE_ENABLE_FTS5', '-DSQLITE_ENABLE_RTREE']
    if WINDOWS:
        dll = tmp / 'sqlite3.dll'
        subprocess.run(['gcc', '-shared', '-DSQLITE_API=__declspec(dllexport)', *args, c, '-o', dll], check=True)
        env['SQLITE_PROBY'] = str(dll)
    elif sys.platform == 'darwin':
        # Python z python.org ma statyczny SQLite. Zbuduj ten sam moduł z tą samą
        # amalgamacją co rusqlite, bez zmian w zainstalowanym interpreterze.
        include = Path(sysconfig.get_path('include'))
        modul = tmp / ('_sqlite3' + sysconfig.get_config_var('EXT_SUFFIX'))
        zrodla = sorted((RUST.parent / 'cpython/Modules/_sqlite').glob('*.c'))
        assert zrodla and sys.version_info[:3] == (3, 13, 17)
        subprocess.run(['cc', '-bundle', '-undefined', 'dynamic_lookup', '-DPy_BUILD_CORE_MODULE',
                        '-I', include, '-I', include / 'internal', '-I', c.parent, *args,
                        *zrodla, c, '-o', modul], check=True)
    else:
        dll = tmp / 'libsqlite3.so.0'
        subprocess.run(['cc', '-shared', '-fPIC', *args, c, '-o', dll, '-lm', '-ldl', '-pthread'], check=True)
        env['LD_LIBRARY_PATH'] = str(tmp)
    env['PYTHONPATH'] = os.pathsep.join((str(tmp), str(K / 'zegar')))
    subprocess.run([sys.executable, '-c', 'import sqlite3; print("SQLite:", sqlite3.sqlite_version)'], env=env, check=True)


def porcja_hermesa(archiwum, korzen, tmp):
    """Wyłącznie kod przypiętej wyroczni, sztuczny profil i koła z jej blokady."""
    nazwy = set('ruamel-yaml requests python-dotenv charset-normalizer urllib3 rich markdown-it-py mdurl jinja2 '
                'markupsafe tomli-w platformdirs prompt-toolkit wcwidth croniter python-dateutil six truststore '
                'distro typing-inspection'.split())
    wymagania = tmp / 'wymagania.txt'
    with wymagania.open('w') as f:
        for p in tomllib.loads((korzen / 'uv.lock').read_text())['package']:
            if p['name'] in nazwy and p.get('wheels'):
                print(f"{p['name']}=={p['version']}", *('--hash=' + w['hash'] for w in p['wheels']), file=f)
    pakiety = tmp / 'pakiety'
    subprocess.run([sys.executable, '-m', 'pip', 'install', '--target', pakiety, '--no-deps', '--require-hashes',
                    '--only-binary=:all:', '-r', wymagania], check=True)
    dom = tmp / 'dom'
    dom.mkdir()
    dane = tmp / 'hermes.jsonl'
    env = dict(os.environ, HOME=str(dom), USERPROFILE=str(dom), HERMES_HOME=str(dom),
               PYTHONPATH=str(pakiety), PYTHONDONTWRITEBYTECODE='1')
    subprocess.run([sys.executable, K / 'hermes.py', archiwum, korzen, dane], cwd=dom, env=env, check=True)
    subprocess.run(['cargo', 'test', '--locked', '-p', 'jarvo-panel', 'porcja_hermesa_roznicowy', '--',
                    '--nocapture'], cwd=RUST, check=True, env=dict(os.environ, JARVO_PORCJA_HERMESA=str(dane)))


def main(archiwum, tmp):
    env = dict(os.environ, PYTHONUTF8='1', PYTHONDONTWRITEBYTECODE='1', TZ='UTC')
    panel = RUST / 'target/debug' / ('jarvo-panel.exe' if WINDOWS else 'jarvo-panel')
    if WINDOWS:
        program = tmp / 'program.exe'
        subprocess.run(['rustc', '--edition=2024', K / 'program.rs', '-o', program], check=True)
        env['PROGRAM_PROBY'] = str(program)
    sqlite(tmp, env)
    env['ZEGAR_PROBY'] = '1'
    dostep = tmp / 'dostep.jsonl'
    subprocess.run([sys.executable, K / 'dostep.py', archiwum, dostep], env=env, check=True)
    cargo = ['cargo', 'test', '--locked', '-p', 'jarvo-panel', '--features', 'zegar-porownania']
    subprocess.run([*cargo, 'porcja_dostepu_roznicowy', '--', '--nocapture'], cwd=RUST, check=True,
                   env=dict(os.environ, JARVO_PORCJA_DOSTEPU=str(dostep)))
    subprocess.run(['cargo', 'build', '--locked', '-p', 'jarvo-panel', '--features', 'zegar-porownania'],
                   cwd=RUST, check=True)
    del env['ZEGAR_PROBY']
    subprocess.run([sys.executable, K / 'porownaj.py', archiwum, panel], check=True, env=env)


if __name__ == '__main__':
    with tempfile.TemporaryDirectory() as katalog:
        archiwum = Path(sys.argv[1]).resolve()
        if len(sys.argv) == 3:
            porcja_hermesa(archiwum, Path(sys.argv[2]).resolve(), Path(katalog))
        else:
            main(archiwum, Path(katalog))
