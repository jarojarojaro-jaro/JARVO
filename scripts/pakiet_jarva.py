"""Zasoby jednoplikowego instalatora: pliki wydania z gita i moduł wtyczek Hermesa."""
import argparse
import os
import subprocess
import tarfile
from pathlib import Path

import rdzen


# Bez testów, narzędzi budowy Rusta, checkoutu i plików lokalnych operatora.
ZASOBY = ('README.md', 'fleet.yaml', 'branding', 'docs', 'dostawcy', 'evals', 'hq', 'infra', 'jarvo', 'knowledge',
          'komputer', 'profiles', 'pulpit', 'scripts', 'sesje', 'shared', 'styl', 'vendor', 'wiedza', 'zgody')
POMIN = (':(exclude)**/*.env', ':(exclude)**/*.token', ':(exclude)**/auth.json', ':(exclude)**/state.db',
         ':(exclude)**/*keystore*')


def pakuj(cel: Path) -> None:
    repo = rdzen.domyslna_aplikacja()
    if not rdzen.aktualny(repo):
        raise SystemExit('Najpierw zbuduj moduł wtyczek: python scripts/rdzen.py zbuduj')
    with tarfile.open(cel, 'w:gz', compresslevel=3) as pakiet:
        with subprocess.Popen(['git', 'archive', '--format=tar', 'HEAD', '--', *ZASOBY, *POMIN],
                              cwd=repo, stdout=subprocess.PIPE) as git:
            with tarfile.open(fileobj=git.stdout, mode='r|') as zrodlo:
                for wpis in zrodlo:
                    pakiet.addfile(wpis, zrodlo.extractfile(wpis) if wpis.isfile() else None)
            git.stdout.read()  # dopełnienie ostatniego bloku tar
            if git.wait():
                raise SystemExit('Nie udało się przygotować archiwum kodu')
        for plik in (rdzen.plik_modulu(repo), rdzen.plik_skrotu(repo)):
            pakiet.add(plik, arcname=plik.relative_to(repo))
    print(f'Pakiet instalatora: {os.path.getsize(cel)} B')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('cel', type=Path)
    pakuj(parser.parse_args().cel)
