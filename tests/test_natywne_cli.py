"""Styk znaczników pytest z narzędziami systemu w tests/conftest.py."""
import os
import re
import subprocess
import sys

import pytest

from conftest import REPO, uruchom_bash

PS1 = REPO / "jarvo" / "bootstrap" / "install.ps1"


@pytest.mark.wymaga_bash
def test_bootstrap_sh_skladnia_bash():
    r = uruchom_bash("-n", "jarvo/bootstrap/install.sh", cwd=REPO)
    assert r.returncode == 0, r.stderr


@pytest.mark.parametrize("system, znacznik, kod", [
    ("windows", "", pytest.ExitCode.USAGE_ERROR),
    ("windows", "@pytest.mark.posix_only", pytest.ExitCode.OK),
    ("macos", "", pytest.ExitCode.OK),
])
def test_zbieranie_wywolania_posix(tmp_path, system, znacznik, kod):
    """udawany_system sprawdza kod po nałożeniu znaczników przez conftest."""
    proba = tmp_path / "test_system.py"
    proba.write_text(f"""import os, pytest
{znacznik}
def test_uzytkownik():
    assert os.getuid() >= 0
""", encoding="utf-8")
    env = {**os.environ, "PYTHONPATH": str(REPO / "tests"), "JARVO_UDAWANY_SYSTEM": system}
    r = subprocess.run([sys.executable, "-m", "pytest", "-p", "udawany_system", "-p", "conftest",
                        "--collect-only", "-q", proba.name], cwd=tmp_path, env=env,
                       capture_output=True, encoding="utf-8", timeout=30)
    assert r.returncode == kod, r.stdout + r.stderr
    if kod == pytest.ExitCode.USAGE_ERROR:
        assert "test_system.py::test_uzytkownik: os.getuid" in r.stderr


def _kod_rozpakowania() -> str:
    """Kod Pythona z JarvoRozpakujKod (używa go test_ksiega_bledow.py): napis PowerShella w apostrofach."""
    m = re.search(r"function JarvoRozpakujKod\([^\n]*\n\s*\$kod = '((?:[^'\n]|'')*)'\n", PS1.read_text(encoding="ascii"))
    assert m, "install.ps1: JarvoRozpakujKod bez wiersza $kod = '…'"
    kod = m.group(1).replace("''", "'")
    assert '"' not in kod and "\\" not in kod and "$" not in kod and "`" not in kod, kod
    return kod
