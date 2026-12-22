#!/usr/bin/env python3
"""Rutyna crona Hermesa: `jarvo skrypt swiezosc`."""
import shutil
import subprocess
import sys

sys.exit(subprocess.call([shutil.which("jarvo") or "jarvo", "skrypt", "swiezosc", *sys.argv[1:]]))
