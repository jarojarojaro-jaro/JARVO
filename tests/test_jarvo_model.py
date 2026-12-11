"""jarvo-model (infra/bin): agent pyta inny model z kont Jarva bez zmiany własnego (12.12, Hacker i Astra 6.3)."""
from __future__ import annotations

import json
import os
import subprocess
import sys
from pathlib import Path

import pytest

REPO = Path(__file__).resolve().parents[1]
SKRYPT = REPO / "infra" / "bin" / "jarvo-model"
pytestmark = pytest.mark.skipif(os.name == "nt", reason="atrapy hermes/python jako skrypty sh")


@pytest.fixture
def instalacja(tmp_path):
    """<program>/current.json z Hermesem, którego `hermes chat` zapisuje argumenty, a python oddaje listę modeli."""
    venv = tmp_path / "hermes" / ".venv" / "bin"
    venv.mkdir(parents=True)
    (venv / "hermes").write_text('#!/bin/sh\nprintf "%s\\n" "$@" > "$(dirname "$0")/argumenty"\n'
                                 'echo "Warning: Unknown toolsets: none"; echo "Pomysł 1. Pomysł 2."; echo "session_id: 20261212_x" >&2\n')
    lista = {"openai-codex": ["gpt-6.3-astra", "gpt-6.2-sol"], "commandcode": ["deepseek/deepseek-v4.1-flash"]}
    (venv / "python").write_text(f"#!/bin/sh\necho '{json.dumps(lista)}'\n")
    for p in venv.iterdir():
        p.chmod(0o755)
    program = tmp_path / "program"
    program.mkdir()
    (program / "current.json").write_text(json.dumps({"hermes": str(tmp_path / "hermes")}))
    return tmp_path, venv


def uruchom(root: Path, *argv: str) -> subprocess.CompletedProcess:
    env = {**os.environ, "JARVO_ROOT": str(root)}
    return subprocess.run([sys.executable, str(SKRYPT), *argv], capture_output=True, text=True, env=env, timeout=60)


def test_pytanie_do_astry_z_dostawca_z_listy_i_plikiem(instalacja, tmp_path):
    root, venv = instalacja
    plik = tmp_path / "plan.md"
    plik.write_text("aplikacja do nauki słówek", encoding="utf-8")
    r = uruchom(root, "-m", "gpt-6.3-astra", "--effort", "high", "--plik", str(plik), "Wymyśl pomysły")
    assert r.returncode == 0 and r.stdout.strip() == "Pomysł 1. Pomysł 2.", r.stderr
    arg = (venv / "argumenty").read_text().splitlines()
    assert arg[:2] == ["chat", "-Q"] and arg[arg.index("-m") + 1] == "gpt-6.3-astra"
    assert arg[arg.index("--provider") + 1] == "openai-codex" and arg[arg.index("--reasoning") + 1] == "high"
    assert arg[arg.index("-t") + 1] == "none" and "--ignore-rules" in arg
    pytanie = arg[arg.index("-q") + 1:arg.index("-m")]
    assert "Wymyśl pomysły" in pytanie[0] and any("aplikacja do nauki słówek" in x for x in pytanie)


def test_lista_i_model_spoza_kont(instalacja):
    root, _ = instalacja
    r = uruchom(root, "--lista")
    assert r.returncode == 0 and "openai-codex: gpt-6.3-astra, gpt-6.2-sol" in r.stdout
    r = uruchom(root, "-m", "nie-ma-takiego", "x")
    assert r.returncode == 1 and "jarvo-model --lista" in r.stderr
