"""Uruchomienie skryptu z binarki zbudowanej z bieżącego repo, nigdy z instalacji w PATH."""
import os
import subprocess
from pathlib import Path

REPO = Path(__file__).resolve().parents[1]
BIN = Path(os.environ.get('JARVO_TEST_BIN', REPO / 'rust/target/debug' / ('jarvo.exe' if os.name == 'nt' else 'jarvo')))


def skrypt(*argv, stdin='', kod=0, cwd=None):
    p = subprocess.run([BIN, 'skrypt', *argv], input=stdin, encoding='utf-8', capture_output=True, cwd=cwd)
    assert p.returncode == kod, (p.args, p.returncode, p.stdout, p.stderr)
    return p.stdout
