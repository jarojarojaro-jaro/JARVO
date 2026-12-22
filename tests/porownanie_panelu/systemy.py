"""Próba na maszynach GitHuba. SQLite i zegar takie same w obu procesach."""
import os
from pathlib import Path
import subprocess
import sys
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
        dll = tmp / 'libsqlite3.0.dylib'
        subprocess.run(['cc', '-dynamiclib', *args, c, '-o', dll], check=True)
        env['DYLD_LIBRARY_PATH'] = str(tmp)
    else:
        dll = tmp / 'libsqlite3.so.0'
        subprocess.run(['cc', '-shared', '-fPIC', *args, c, '-o', dll, '-lm', '-ldl', '-pthread'], check=True)
        env['LD_LIBRARY_PATH'] = str(tmp)
    env['PYTHONPATH'] = str(K / 'zegar')
    subprocess.run([sys.executable, '-c', 'import sqlite3; print("SQLite:", sqlite3.sqlite_version)'], env=env, check=True)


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
        main(Path(sys.argv[1]).resolve(), Path(katalog))
