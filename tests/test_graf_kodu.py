"""Skill graf-kodu: przypięty silnik z sumą SHA-256, katalog narzędzi floty, czytelne wyniki."""

from __future__ import annotations

import importlib.util
import os
from pathlib import Path

import pytest

import atrapy

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("graf_kodu", ROOT / "shared" / "skills" / "graf-kodu" / "scripts" / "graf_kodu.py")
gk = importlib.util.module_from_spec(spec)
spec.loader.exec_module(gk)


def test_home_uses_fleet_tools_dir(monkeypatch, tmp_path):
    monkeypatch.delenv("JARVO_GRAF_KODU", raising=False)
    monkeypatch.setenv("JARVO_NARZEDZIA", str(tmp_path))
    assert gk.home() == tmp_path / "graf-kodu"
    monkeypatch.setenv("JARVO_GRAF_KODU", str(tmp_path / "x"))
    assert gk.home() == tmp_path / "x"


def test_binary_reuses_installed_version(monkeypatch, tmp_path):
    monkeypatch.setenv("JARVO_GRAF_KODU", str(tmp_path))
    program = tmp_path / gk.VERSION / "codebase-memory-mcp"
    program.parent.mkdir()
    program.write_bytes(b"wersja lokalna")
    assert gk.binary() == program
    assert program.read_bytes() == b"wersja lokalna"


@pytest.fixture
def graf(monkeypatch, tmp_path):
    """Silnik grafu ma plik wykonywalny bez rozszerzenia, jak w wydaniu dla Linuksa."""
    monkeypatch.setenv("JARVO_GRAF_KODU", str(tmp_path))
    atrapy.program(tmp_path / gk.VERSION, "codebase-memory-mcp", r'''
import json, sys
if sys.argv[1:] == ["cli", "list_projects"]:
    print("proj .")
elif sys.argv[1:4] == ["cli", "trace_path", "--project"] and sys.argv[4] == "proj":
    fn = sys.argv[sys.argv.index("--function-name") + 1]
    if fn == "normalize":
        print(json.dumps({"status": "ambiguous", "suggestions": [
            {"qualified_name": "proj.a.normalize"}, {"qualified_name": "proj.b.normalize"}]}))
    else:
        print(json.dumps({"error": "function not found", "function_name": fn}), file=sys.stderr)
        sys.exit(1)
else:
    sys.exit(2)
''')
    return Path(".")


@pytest.mark.posix_only
def test_ambiguous_name_lists_qualified_names(graf):
    text = gk.trace(graf, "normalize", "inbound", 2)
    assert "proj.a.normalize" in text and "proj.b.normalize" in text and "pełną nazwę" in text


def test_pinned_version_and_checksums_are_complete():
    assert gk.VERSION.count(".") == 2 and set(gk.SHA256) == {"amd64", "arm64"}
    assert all(len(v) == 64 and int(v, 16) >= 0 for v in gk.SHA256.values())


@pytest.mark.skipif(not os.environ.get("JARVO_TEST_GRAF_KODU"), reason="ustaw JARVO_TEST_GRAF_KODU (katalog z pobranym silnikiem)")
def test_live_callers_of_known_function(monkeypatch):
    monkeypatch.setenv("JARVO_GRAF_KODU", os.environ["JARVO_TEST_GRAF_KODU"])
    out = gk.trace(ROOT, "home-user-TARS.profiles.jarvo-wideo.scripts.wideo_lib.probe", "inbound", 1)
    assert "qa_wideo" in out and "kadry" in out


@pytest.mark.posix_only
def test_unknown_function_gives_hint(graf):
    text = gk.trace(graf, "nieMa", "inbound", 2)
    assert "szukaj" in text and "nieMa" in text and "{" not in text
