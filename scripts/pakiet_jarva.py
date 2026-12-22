"""Zasoby jednoplikowego instalatora: pliki wydania z gita i moduł wtyczek Hermesa."""
import argparse
import os
import subprocess
import tarfile
from pathlib import Path

import rdzen


# Bez testów, narzędzi budowy Rusta, checkoutu i plików lokalnych operatora.
ZASOBY = ('README.md', 'fleet.yaml', 'branding', 'docs', 'dostawcy', 'evals', 'hq', 'infra', 'jarvo', 'knowledge',
          'komputer', 'profiles', 'pulpit', 'scripts', 'sesje', 'shared', 'site/assets/logo.svg',
          'site/assets/fonts', 'site/style.css', 'styl', 'vendor', 'wiedza', 'zgody')
POMIN = (':(exclude)**/*.env', ':(exclude)**/*.token', ':(exclude)**/auth.json', ':(exclude)**/state.db',
         ':(exclude)**/*keystore*', ':(exclude)jarvo/jarvo-komputer-proby',
         ':(exclude)jarvo/jarvo-komputer-proby.exe')


def pakuj(cel: Path, panel: Path | None = None) -> None:
    repo = rdzen.domyslna_aplikacja()
    if not rdzen.aktualny(repo):
        raise SystemExit('Najpierw zbuduj moduł wtyczek: python scripts/rdzen.py zbuduj')
    if panel is None:
        panel = repo / 'rust' / 'target' / 'release' / ('jarvo-panel.exe' if os.name == 'nt' else 'jarvo-panel')
    if not panel.is_file():
        raise SystemExit(f'Brak {panel}: zbuduj jarvo-panel (cargo build --release -p jarvo-panel) albo podaj --panel')
    nazwa_panelu = 'jarvo-panel.exe' if panel.name.endswith('.exe') else 'jarvo-panel'
    with tarfile.open(cel, 'w:gz', compresslevel=3) as pakiet:
        with subprocess.Popen(['git', 'archive', '--format=tar', 'HEAD', '--', *ZASOBY, *POMIN],
                              cwd=repo, stdout=subprocess.PIPE) as git:
            with tarfile.open(fileobj=git.stdout, mode='r|') as zrodlo:
                for wpis in zrodlo:
                    pakiet.addfile(wpis, zrodlo.extractfile(wpis) if wpis.isfile() else None)
            git.stdout.read()  # dopełnienie ostatniego bloku tar
            if git.wait():
                raise SystemExit('Nie udało się przygotować archiwum kodu')
        for plik in (rdzen.plik_modulu(repo), rdzen.plik_skrotu(repo),
                     rdzen.plik_komputera(repo, rdzen.platforma())):
            pakiet.add(plik, arcname=plik.relative_to(repo))
        katalog = tarfile.TarInfo('bin')
        katalog.type = tarfile.DIRTYPE
        katalog.mode = 0o755
        katalog.mtime = 0
        katalog.uid = katalog.gid = 0
        katalog.uname = katalog.gname = ''
        pakiet.addfile(katalog)
        info = pakiet.gettarinfo(str(panel), arcname=f'bin/{nazwa_panelu}')
        info.mode = 0o755
        info.mtime = 0
        info.uid = info.gid = 0
        info.uname = info.gname = ''
        with panel.open('rb') as zrodlo_panelu:
            pakiet.addfile(info, zrodlo_panelu)
    print(f'Pakiet instalatora: {os.path.getsize(cel)} B')


def archiwa_proby(katalog: Path) -> None:
    for nazwa, ref, dodatek in (('kontrola', 'c69cbc2b', 'tests/live/natywnie_e2e.py'), ('nowa', 'HEAD', 'rust')):
        subprocess.run(['git', 'archive', '--format=tar.gz', '-o', katalog / f'{nazwa}.tar.gz', ref, '--',
                        *ZASOBY, dodatek, *POMIN], cwd=rdzen.domyslna_aplikacja(), check=True)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('cel', type=Path)
    parser.add_argument('--archiwa-proby', action='store_true', help='przygotuj w katalogu dwie wersje do próby update')
    parser.add_argument('--panel', type=Path, help='zbudowana binarka jarvo-panel (domyślnie rust/target/release)')
    args = parser.parse_args()
    if args.archiwa_proby:
        archiwa_proby(args.cel.absolute())
    else:
        pakuj(args.cel, args.panel)
