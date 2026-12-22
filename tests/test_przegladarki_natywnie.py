"""Przeglądarki i wyszukiwarka natywnie (docs/NATYWNIE.md E5: F02, F03, F04): audit.py i brand_extract.py Weba
zamiast skryptów bash, search_fanout.py Sherlocka z wyszukiwarką „najlepszą dostępną” (I14) i pamięć HTTP oraz
nagranie HAR Łowcy. Narzędzia npm, Node i dembrandt to atrapy (tests/atrapy.py), bez sieci i bez przeglądarki.
"""

from __future__ import annotations

import json
import os
import subprocess
import sys
import types
from pathlib import Path

import pytest

import atrapy
from conftest import load_script

WINDOWS = os.name == "nt"
PYTHON_BAZOWY = Path(sys.base_prefix) / "python.exe" if WINDOWS else Path(sys.executable)


# atrapa node: rozpoznaje skrypt po nazwie (a11y.cjs, screenshots.cjs, bin paczek npm) i pisze to, co prawdziwy
NODE = r'''
import json, os, sys
from pathlib import Path
skrypt, args = Path(sys.argv[1]).name, sys.argv[2:]
with open(os.environ["LOG_NODE"], "a", encoding="utf-8") as f:
    f.write(json.dumps([skrypt, *args], ensure_ascii=False) + "\n")
if skrypt == "a11y.cjs":
    Path(args[1]).write_text(json.dumps({"by_impact": {"serious": 1}}), encoding="utf-8")
elif skrypt == "screenshots.cjs":
    Path(args[1]).mkdir(parents=True, exist_ok=True)
    (Path(args[1]) / "screenshots.json").write_text(json.dumps({"results": [{"width": 375, "horizontal_scroll": True}]}),
                                                     encoding="utf-8")
elif skrypt == "lighthouse.js":
    wyjscie = next(a.split("=", 1)[1] for a in args if a.startswith("--output-path="))
    raport = {"categories": {"performance": {"score": 0.91}}, "audits": {
        "largest-contentful-paint": {"displayValue": "1.2 s"}, "total-byte-weight": {"numericValue": 204800},
        "third-parties-insight": {"details": {"items": [{"entity": {"text": "Google"}, "transferSize": 51200,
                                                          "mainThreadTime": 120}]}}}}
    Path(wyjscie + ".report.json").write_text(json.dumps(raport), encoding="utf-8")
    Path(wyjscie + ".report.html").write_text("<html></html>", encoding="utf-8")
elif skrypt == "linkinator.js":
    print(json.dumps({"links": [{"url": "http://x/", "state": "OK", "status": 200},
                                {"url": "http://x/brak", "state": "BROKEN", "status": 404}]}))
    sys.exit(1)
elif skrypt == "dembrandt.js":
    if "--json-only" in args:
        print(json.dumps({"wcag": {"ok": 3}, "colors": ["#123"]}))
    else:
        d = Path("output") / "x.pl"
        d.mkdir(parents=True, exist_ok=True)
        (d / "DESIGN.md").write_text("# Design", encoding="utf-8")
        (d / "x.tokens.json").write_text("{}", encoding="utf-8")
        with open(os.environ["LOG_NODE"], "a", encoding="utf-8") as f:
            f.write(json.dumps(["env", os.environ.get("BROWSER_CDP_ENDPOINT")]) + "\n")
'''


def paczka(node_modules: Path, nazwa: str, bin_: dict | str, plik: str) -> None:
    katalog = node_modules / nazwa
    (katalog / Path(plik).parent).mkdir(parents=True, exist_ok=True)
    (katalog / plik).write_text("// atrapa", encoding="utf-8")
    (katalog / "package.json").write_text(json.dumps({"name": nazwa, "bin": bin_}), encoding="utf-8")


def wywolania(log: Path) -> list[list[str]]:
    return [json.loads(w) for w in log.read_text(encoding="utf-8").splitlines()] if log.exists() else []


# ------------------------------------------------------------------ Web: audit.py

# ------------------------------------------------------------------ Web: brand_extract.py

# atrapa Google Chrome: z --remote-debugging-port=0 zapisuje DevToolsActivePort w --user-data-dir (jak Chrome) i czeka
# na zakończenie; argumenty startu dopisuje do LOG_NODE
CHROME = r'''
import json, os, sys, time
profil = next(a.split("=", 1)[1] for a in sys.argv[1:] if a.startswith("--user-data-dir="))
with open(os.environ["LOG_NODE"], "a", encoding="utf-8") as f:
    f.write(json.dumps(["chrome", *sys.argv[1:]]) + "\n")
os.makedirs(profil, exist_ok=True)
open(os.path.join(profil, "DevToolsActivePort"), "w").write("45123\n/devtools/browser/x\n")
time.sleep(60)
'''


# ------------------------------------------------------------------ Sherlock: search_fanout.py

class DDGS:
    zapytania: list = []

    def __init__(self, timeout=None):
        pass

    def __enter__(self):
        return self

    def __exit__(self, *a):
        return False

    def text(self, query, region=None, timelimit=None, max_results=None):
        DDGS.zapytania.append(("text", query, region, timelimit))
        return [{"title": "A", "href": "https://www.a.pl/x/?utm_source=q", "body": "opis"},
                {"title": "B", "href": f"https://b.pl/{region}", "body": "b"}]

    def news(self, query, region=None, timelimit=None, max_results=None):
        DDGS.zapytania.append(("news", query, region, timelimit))
        return [{"title": "N", "url": "https://a.pl/x", "body": "news", "date": "2026-10-01", "source": "Rzeczpospolita"}]


# ------------------------------------------------------------------ Łowca: pamięć HTTP i nagranie HAR

def test_lowca_pamiec_w_danych_jarva(tmp_path, monkeypatch):
    skrypty = Path(__file__).resolve().parent.parent / "profiles" / "jarvo-lowca" / "scripts"

    def pamiec():
        # CACHE jest ustalane przy imporcie, więc każdy wariant uruchamiamy osobno.
        return Path(subprocess.check_output([sys.executable, "-B", "-c", "import lowca_lib; print(lowca_lib.CACHE)"],
                                            cwd=skrypty, text=True).strip())

    monkeypatch.delenv("LOWCA_CACHE", raising=False)
    monkeypatch.setenv("JARVO_DATA_DIR", str(tmp_path / "dane" / "jarvo"))
    assert pamiec() == tmp_path / "dane" / "jarvo" / "cache" / "lowca"
    monkeypatch.setenv("LOWCA_CACHE", str(tmp_path / "c"))
    assert pamiec() == tmp_path / "c"
    monkeypatch.delenv("LOWCA_CACHE")
    monkeypatch.delenv("JARVO_DATA_DIR")
    assert pamiec().parts[-2:] == (".cache", "jarvo-lowca")


