#!/usr/bin/env python3
"""Rutyna crona Hermesa: `jarvo skrypt review_weekly`."""
import shutil
import subprocess
import sys

sys.exit(subprocess.call([shutil.which("jarvo") or "jarvo", "skrypt", "review_weekly", *sys.argv[1:]]))
