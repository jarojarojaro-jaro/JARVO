"""Styk znaczników pytest z narzędziami systemu w tests/conftest.py."""
import pytest

from conftest import REPO, uruchom_bash


@pytest.mark.wymaga_bash
def test_bootstrap_sh_skladnia_bash():
    r = uruchom_bash("-n", "jarvo/bootstrap/install.sh", cwd=REPO)
    assert r.returncode == 0, r.stderr
