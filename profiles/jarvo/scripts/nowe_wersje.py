#!/usr/bin/env python3
"""Rutyna crona Hermesa: `jarvo skrypt nowe_wersje`."""
import shutil
import subprocess
import sys

sys.exit(subprocess.call([shutil.which("jarvo") or "jarvo", "skrypt", "nowe_wersje", *sys.argv[1:]]))
