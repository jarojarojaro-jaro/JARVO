"""Wejście dla starszego `jarvo update`: `python -I -X utf8 <app>/jarvo/start.py <polecenie> ...`.

Sprawdza sumy programu i biblioteki wtyczek Hermesa, a polecenie wykonuje program `jarvo`. Ścieżka kodu bez
Path.resolve(): na Windows rozwinąłby krótką nazwę 8.3 (ASCII) do pełnej z polskimi znakami.
"""
import importlib.util
import os
import subprocess
import sys
from pathlib import Path


def _uruchom() -> int:
    if os.name == "nt":
        os.environ["NoDefaultCurrentDirectoryInExePath"] = "1"
    app = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    spec = importlib.util.spec_from_file_location("jarvo_rdzen_dostawa", os.path.join(app, "scripts", "rdzen.py"))
    rdzen = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(rdzen)
    try:
        exe = str(rdzen.program(Path(app)))
        if os.name == "nt":
            return subprocess.call([exe, *sys.argv[1:]])
        os.execv(exe, [exe, *sys.argv[1:]])
    except (OSError, rdzen.BladRdzenia) as e:
        print(f"BŁĄD: {e}", file=sys.stderr)
    return 1


if __name__ == "__main__":
    sys.exit(_uruchom())
