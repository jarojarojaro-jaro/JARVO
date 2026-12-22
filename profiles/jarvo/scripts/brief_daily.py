#!/usr/bin/env python3
"""Rutyna crona Hermesa: `jarvo skrypt brief_daily`."""
import shutil
import subprocess
import sys

sys.exit(subprocess.call([shutil.which("jarvo") or "jarvo", "skrypt", "brief_daily", *sys.argv[1:]]))
