#!/usr/bin/env python3
"""Rutyna crona Hermesa: `jarvo skrypt patrol`."""
import shutil
import subprocess
import sys

sys.exit(subprocess.call([shutil.which("jarvo") or "jarvo", "skrypt", "patrol", *sys.argv[1:]]))
