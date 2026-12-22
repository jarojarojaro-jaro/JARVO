"""Uruchomienie skryptu z binarki zbudowanej z bieżącego repo, nigdy z instalacji w PATH."""
import atexit
import shutil
import tempfile
import os
import subprocess
from pathlib import Path

REPO = Path(__file__).resolve().parents[1]
BIN = Path(os.environ.get('JARVO_TEST_BIN', REPO / 'rust/target/debug' / ('jarvo.exe' if os.name == 'nt' else 'jarvo')))


def skrypt(*argv, stdin='', kod=0, cwd=None):
    p = subprocess.run([BIN, 'skrypt', *argv], input=stdin, encoding='utf-8', capture_output=True, cwd=cwd)
    assert p.returncode == kod, (p.args, p.returncode, p.stdout, p.stderr)
    return p.stdout


def program_floty(nazwa: str, program: Path | None = None) -> str:
    """Program floty (jarvo-model, jarvo-ekran…): `jarvo` pod jego nazwą w `<program>/bin-floty`, jak w instalacji."""
    if program is None:
        program = Path(tempfile.mkdtemp(prefix='jarvo-program-'))
        atexit.register(shutil.rmtree, program, ignore_errors=True)
        (program / 'current.json').write_text('{}', encoding='utf-8')
    cel = program / 'bin-floty' / (nazwa + BIN.suffix)
    if not cel.exists():
        cel.parent.mkdir(exist_ok=True)
        try:
            os.link(BIN, cel)
        except OSError:
            shutil.copy2(BIN, cel)
    return str(cel)
