"""Build dystrybucji: tokeny, SOUL z protokołem, roster, trasy Telegrama, układ kontenera i natywny.

Budowa skilli zewnętrznych i crona wymaga drzewa Hermesa: pełny test uruchamia się tylko przy
JARVO_TEST_HERMES_SRC=/ścieżka/do/hermes-agent (opcjonalnie JARVO_HERMES_PYTHON z zależnościami Hermesa).
Układ natywny (docs/NATYWNIE.md S06) budujemy dla Windows na każdym systemie (ścieżki jako PureWindowsPath).
"""

from __future__ import annotations

import dataclasses
import fnmatch
import json
import os
import re
import shlex
import shutil
from pathlib import Path, PureWindowsPath

import pytest

EMPTY_LOCK = {"sources": {}, "agents": {}}
ENV = {}


def test_straznik_inzyniera_lapie_role_nie_operatory_wyszukiwania():
    import straznik_inzyniera as s
    for zle in ("zlecam Operatorowi linią", "zgłaszasz operatorowi floty", "Operator musi odblokować", "pisze operator."):
        assert s.OPERATOR.search(zle), zle
    for dobrze in ("Używaj operatorów wyszukiwania", "**Operatory:** `site:`", "kooperatora", "operatorzy sieci"):
        assert not s.OPERATOR.search(dobrze), dobrze


HERMES_SRC = os.environ.get("JARVO_TEST_HERMES_SRC")


# ---------------------------------------------------------------- układ natywny (docs/NATYWNIE.md S06)

WIN_DANE = "D:/JarvoTest/proba-build/Michał Żółć/dane"
WIN_PROGRAM = "D:/JarvoTest/proba-build/Michał Żółć/program"
WIN_CHROME = f"{WIN_PROGRAM}/narzedzia/chrome-headless-shell/158.0.8127.36/chrome-headless-shell-win64/chrome-headless-shell.exe"
WIN_OPCJE = ["--uklad", "natywny", "--system", "windows", "--dane", WIN_DANE,
             "--runtime-build-dir", "D:/JarvoTest/proba-build/Michał Żółć/build",
             "--repo-dir", f"{WIN_PROGRAM}/app/0123abcd",
             "--py", f"{WIN_PROGRAM}/venvs/narzedzia/Scripts/python.exe",
             "--node-modules", f"{WIN_PROGRAM}/node-floty/node_modules", "--chrome", WIN_CHROME]


def _zakazany(polecenie: str, deny: list[str]) -> bool:
    """Dopasowanie jak w Hermesie (tools/approval_floors.py:23): fnmatch bez wielkości liter, surowe polecenie."""
    return any(fnmatch.fnmatchcase(polecenie.lower(), w.lower()) for w in deny)


# ---------------------------------------------------------------- dostawcy spoza Hermesa (fleet.yaml models.dostawcy)

NUMES = "deepseek/deepseek-v4.1-flash:free"


