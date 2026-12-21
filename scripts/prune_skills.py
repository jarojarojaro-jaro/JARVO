#!/usr/bin/env python3
"""Usuwa z profilu skille zarządzane przez repo, których nie ma już w buildzie.

    python prune_skills.py <build/profiles/x/skills> <profil/skills> [--dry-run]

Skill jest „zarządzany”, gdy ma `.vendored.json` (skill zewnętrzny) albo `metadata.jarvo` we frontmatterze
(skill własny floty). Skille utworzone przez agenta (bez tych znaczników) i skille wbudowane Hermesa
nie są ruszane. Aktualizacja dystrybucji Hermesa scala katalogi, ale nie kasuje usuniętych skilli,
a ten skrypt domyka tę lukę.
"""
import os as _os, sys as _sys
from pathlib import Path as _Path
_tu = _Path(__file__).resolve()
_app = _os.environ.get("JARVO_REPO")
if _tu.parts[-2:] == ('scripts', 'prune_skills.py') and (_tu.parents[1] / "jarvo").is_dir():
    _app = str(_tu.parents[1])
if _app and _app not in _sys.path:
    _sys.path.append(_app)

from jarvo.jarvo_rdzen.scripts_prune_skills import main, managed  # noqa: F401

if __name__ == "__main__":
    _sys.exit(main(_sys.argv[1:]))
