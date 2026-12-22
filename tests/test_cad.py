"""Warsztat 3D (shared/skills/warsztat-3d): cad.py, cad_model.py, cad_render.cjs, przypięcie silnika w obrazie
i instalacja natywna (venv cad przy pierwszym użyciu, Three.js i playwright-core z narzędzi npm floty: wpis
node-floty w narzedzia.json, docs/NATYWNIE.md E11, P02), sonda Node z katalogu skryptu (`cad_render.cjs --sprawdz`).

Część z prawdziwym silnikiem (build123d) i podglądem idzie tylko tam, gdzie są: kontener Jarva (node + three +
Chromium), instalacja natywna albo JARVO_CAD_PYTHON z CHROME_PATH i NODE_PATH; reszta działa bez nich. Na żywo
w instalacji: tests/live/natywnie_telefon_3d.py i tests/live/natywnie_media.py (punkt narzędzi npm floty).
"""

from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import socket
import subprocess
import sys
from pathlib import Path

import atrapy
import pytest
import yaml

from conftest import REPO, load_script

SKILL = REPO / "shared" / "skills" / "warsztat-3d"
model = load_script("shared/skills/warsztat-3d/scripts/cad_model.py")


def args(**kw):
    baza = dict(model=None, out=None, nazwa=None, formaty="step,stl,glb,3mf", dokladnosc=0.05, material="pla",
                gestosc=None, mimo_bledow=False)
    return argparse.Namespace(**(baza | kw))


def widok(**kw):
    baza = dict(rozmiar="1600x1200", kat=35, wysokosc=25, kolor=None, tlo=None, przezroczyste=False, siatka=False,
                bez_krawedzi=False, skala=1)
    return argparse.Namespace(**(baza | kw))


def _falszywy_python(tmp_path: Path, raport: dict | None, stderr: str = "") -> str:
    """Atrapa pythona z venvu CAD (tests/atrapy.py): ignoruje argumenty i wypisuje raport (albo błąd)."""
    kod = "import sys\n"
    if stderr:
        kod += f"print({stderr!r}, file=sys.stderr)\n"
    if raport is not None:
        kod += "print('Fontconfig warning: cos')\n" + f"print({json.dumps(raport)!r})\n"
    kod += "sys.exit(1)\n" if stderr else "sys.exit(0)\n"
    return str(atrapy.program(tmp_path, "fake-python", kod))


def test_uwagi_i_nazwy_czesci():
    ok = {"poprawny": True, "bryly": 1, "objetosc_mm3": 100.0, "wymiary_mm": [10, 10, 10]}
    assert model.uwagi(ok) == ([], [])
    b, o = model.uwagi(ok | {"poprawny": False, "bryly": 2})
    assert any("niepoprawny" in t for t in b) and any("2 osobne bryły" in t for t in o)
    assert model.uwagi(ok | {"bryly": 2, "czesci": [{}, {}]})[1] == []       # zestaw części: bez ostrzeżenia
    assert any("brak bryły" in t for t in model.uwagi(ok | {"bryly": 0, "wymiary_mm": [0, 0, 0]})[0])
    assert model.uwagi(ok | {"bryly": 0, "wymiary_mm": [0, 0, 0]})[1] == []  # puste: bez uwagi o milimetrach
    assert any("milimetrach" in t for t in model.uwagi(ok | {"wymiary_mm": [0.06, 0.04, 0.03]})[1])
    assert any("> 5 m" in t for t in model.uwagi(ok | {"wymiary_mm": [6000, 10, 10]})[1])

    class C:
        def __init__(self, label=""):
            self.label = label
    assert model.nazwy_czesci([C("dno"), C("Pokrywa górna"), C()]) == ["dno", "Pokrywa-g-rna", "czesc3"]
    assert model.nazwy_czesci([C("noga"), C("noga")]) == ["noga-1", "noga-2"]


def test_cad_model_blokuje_siec():
    kod = (f"import sys; sys.path.insert(0, {str(SKILL / 'scripts')!r}); import cad_model, socket\n"
           "cad_model.zablokuj_siec()\n"
           "for f in (lambda: socket.create_connection(('example.com', 443)), lambda: socket.getaddrinfo('example.com', 80),\n"
           "          lambda: socket.socket().connect(('127.0.0.1', 9))):\n"
           "    try:\n        f(); print('POLACZONO')\n    except PermissionError as e:\n        print('BLOK', e)\n")
    # -X utf8: -I pomija PYTHONUTF8, a na Windows potok miałby stronę kodową ANSI (komunikat ma polskie litery)
    p = subprocess.run([sys.executable, "-I", "-X", "utf8", "-c", kod], capture_output=True, text=True, encoding="utf-8",
                       timeout=30)
    assert p.stdout.count("BLOK") == 3 and "POLACZONO" not in p.stdout, p.stderr
    assert socket.create_connection is not model._odmow                          # w tym procesie bez zmian


def test_skill_przyklady_i_strona_podgladu():
    tekst = (SKILL / "SKILL.md").read_text(encoding="utf-8")
    meta = yaml.safe_load(tekst.split("---")[1])
    assert meta["name"] == "warsztat-3d" and meta["metadata"]["jarvo"]["autonomy"] == "A0"
    for ref in re.findall(r"`((?:references|assets)/[^`]+)`", tekst):
        assert (SKILL / ref).exists(), ref
    for przyklad in (SKILL / "assets" / "przyklady").glob("*.py"):
        kod = przyklad.read_text(encoding="utf-8")
        assert re.search(r"^wynik = ", kod, re.M) and "requests" not in kod and "pcbway" not in kod, przyklad.name
    html = (SKILL / "scripts" / "cad_podglad.html").read_text(encoding="utf-8")
    assert "https://" not in html and "http://" not in html                   # bez CDN: three z /three/ (page.route)
    assert "window.__ustaw" in html and "window.__ready = true" in html
    cjs = (SKILL / "scripts" / "cad_render.cjs").read_text(encoding="utf-8")
    assert "route.abort()" in cjs and "cad.jarvo" in cjs
    lock = yaml.safe_load((REPO / "vendor" / "skills.lock.yaml").read_text(encoding="utf-8"))
    for agent in ("jarvo-web", "jarvo-wideo", "jarvo-mobile"):
        assert {"source": "jarvo", "path": "shared/skills/warsztat-3d", "dest": "design/warsztat-3d"} in lock["agents"][agent]
        tb = yaml.safe_load((REPO / "profiles" / agent / "toolbox.yaml").read_text(encoding="utf-8"))
        assert {"build123d", "three"} <= {t["name"] for t in tb["tools"]}


# ------------------------------------------------------------------ instalacja natywna (E11): silnik i Three.js przy użyciu

def _paczka_three(k: Path) -> Path:
    for rel in ("build/three.module.js", "examples/jsm/loaders/GLTFLoader.js"):
        (k / rel).parent.mkdir(parents=True, exist_ok=True)
        (k / rel).write_text("//", encoding="utf-8")
    return k


class AtrapaPrzyUzyciu:
    """Atrapa jarvo/przy_uzyciu.py: venv cad „instalowany” do katalogu tymczasowego, a Three.js w narzędziach npm floty
    z instalacji (wpis node-floty w narzedzia.json z NODE_PATH, jak z kroku instalatora „Narzędzia npm floty”)."""

    class BladPrzyUzyciu(RuntimeError):
        pass

    def __init__(self, tmp: Path, *, venv: bool = False, three: bool = False, blad: str = ""):
        self.tmp, self.blad = tmp, blad
        self.wywolania: list[str] = []
        self.python = tmp / "venvs" / "cad-abc" / "python.exe"
        self.node_modules = tmp / "program" / "node-floty" / "b5a1f4c9e3b8" / "node_modules"
        self.three = self.node_modules / "three"
        if venv:
            self._venv()
        if three:
            _paczka_three(self.three)

    def _venv(self):
        self.python.parent.mkdir(parents=True, exist_ok=True)
        self.python.write_bytes(b"")

    def gotowy_venv(self, _u, nazwa):
        assert nazwa == "cad"
        return {"python": str(self.python), "katalog": str(self.python.parent)} if self.python.is_file() else None

    def venv(self, _u, nazwa, log=print):
        self.wywolania.append(f"venv {nazwa}")
        if self.blad:
            raise self.BladPrzyUzyciu(self.blad)
        log("venv cad: pierwsze użycie")
        self._venv()
        return self.gotowy_venv(_u, nazwa)

    def narzedzie(self, _u, nazwa, log=print):            # Three.js nie pobiera się już przy pierwszym użyciu
        pytest.fail(f"cad.py nie pobiera narzędzia {nazwa}: three przychodzi z narzędziami npm floty")

    def wpis(self, _u, nazwa):
        if nazwa == "node-floty" and self.node_modules.is_dir():
            return {"katalog": str(self.node_modules.parent), "bin": [str(self.node_modules / ".bin")],
                    "env": {"NODE_PATH": str(self.node_modules)}}
        return None

    def opis_venvu(self, _u, nazwa):
        return {"venv": nazwa, "pobranie_mb": 215, "venv_mb": 597, "paczek": 56}


def _paczka_npm(nm: Path, nazwa: str, glowny: str) -> None:
    (nm / nazwa / Path(glowny).parent).mkdir(parents=True, exist_ok=True)
    (nm / nazwa / glowny).write_text("module.exports = {};\n", encoding="utf-8")
    (nm / nazwa / "package.json").write_text(json.dumps({"name": nazwa, "version": "1.0.0", "main": glowny}),
                                             encoding="utf-8")


def test_skrypty_warsztatu_bez_surowych_tokenow_buildu():
    """build podstawia tokeny (@@PY@@…) tylko w plikach .md skilli wspólnych: w skryptach i komunikatach agent
    zobaczyłby surowy token (kontrola-19)."""
    for p in sorted((SKILL / "scripts").iterdir()):
        if p.suffix in (".py", ".cjs", ".html"):
            assert not re.search(r"@@[A-Z_]+@@", p.read_text(encoding="utf-8")), p.name


# ------------------------------------------------------------------ z prawdziwym silnikiem i przeglądarką

def _silnik() -> str | None:
    k = os.environ.get("JARVO_CAD_PYTHON")
    return k if k and Path(k).exists() else None


