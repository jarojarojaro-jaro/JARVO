"""Warsztat 3D (shared/skills/warsztat-3d): styk build123d, cad_render.cjs, przypięcie silnika w obrazie
i instalacja natywna (venv cad przy pierwszym użyciu, Three.js i playwright-core z narzędzi npm floty: wpis
node-floty w narzedzia.json, docs/NATYWNIE.md E11, P02), sonda Node z katalogu skryptu (`cad_render.cjs --sprawdz`).

Część z prawdziwym silnikiem (build123d) i podglądem idzie tylko tam, gdzie są: kontener Jarva (node + three +
Chromium), instalacja natywna albo JARVO_CAD_PYTHON z CHROME_PATH i NODE_PATH; reszta działa bez nich. Na żywo
w instalacji: tests/live/natywnie_telefon_3d.py i tests/live/natywnie_media.py (punkt narzędzi npm floty).
"""

from __future__ import annotations

import re
import socket
import subprocess
import sys

import yaml

from conftest import REPO, load_script

SKILL = REPO / "shared" / "skills" / "warsztat-3d"
model = load_script("shared/skills/warsztat-3d/scripts/cad_model_biblioteka.py")


def test_cad_model_blokuje_siec():
    kod = (f"import sys; sys.path.insert(0, {str(SKILL / 'scripts')!r}); import cad_model_biblioteka as cad_model, socket\n"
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


def test_skrypty_warsztatu_bez_surowych_tokenow_buildu():
    """build podstawia tokeny (@@PY@@…) tylko w plikach .md skilli wspólnych: w skryptach i komunikatach agent
    zobaczyłby surowy token (kontrola-19)."""
    for p in sorted((SKILL / "scripts").iterdir()):
        if p.suffix in (".py", ".cjs", ".html"):
            assert not re.search(r"@@[A-Z_]+@@", p.read_text(encoding="utf-8")), p.name


# ------------------------------------------------------------------ z prawdziwym silnikiem i przeglądarką


