#!/usr/bin/env python3
"""Walidacja tego repo dla haka pre-push starszych klonów: `jarvo skrypt validate` (program z JARVO_TEST_BIN,
bin/ tego repo albo z PATH)."""
import os
import shutil
import subprocess
import sys
from pathlib import Path

repo = Path(__file__).resolve().parents[1]
wlasny = repo / "bin" / ("jarvo.exe" if os.name == "nt" else "jarvo")
program = os.environ.get("JARVO_TEST_BIN") or (str(wlasny) if wlasny.is_file() else shutil.which("jarvo"))
if not program:
    sys.exit("brak programu jarvo: zbuduj go (cargo build -p jarvo) i podaj w JARVO_TEST_BIN")
sys.exit(subprocess.run([program, "skrypt", "validate", *sys.argv[1:]], env={**os.environ, "JARVO_REPO": str(repo)}).returncode)
