"""Instalator natywny kompletny (docs/NATYWNIE.md: c3, c4, H05, S01, S11, F12, E05; etap E4): narzędzia, venvy,
modele, Tesseract z pixi, programy floty, klucz API bramy, środowisko procesów i flota po jednym poleceniu.

Na atrapach programów (tests/atrapy.py: uv, pixi) i plikach z serwera na 127.0.0.1 (porty 19100–19199): kolejność
narzędzi z manifestu dla każdej platformy, venv z locka z sumą (uv venv + uv pip install --require-hashes --no-deps,
--torch-backend z manifestu), drugi przebieg bez uv i bez sieci, modele z JARVO-ZRODLO.txt i znacznikiem, Tesseract
z pixi.lock (konfiguracje obok języków z modelu, języki paczki usunięte), koło programów floty odtwarzalne bajt w bajt,
trampoliny uv kopiowane do bin-floty (Windows) albo skrypty sh z exec (POSIX), wejście programów floty (skrypt
infra/bin aktywnej wersji, zmienne z srodowisko.json bez nadpisywania), środowisko z buildu i narzędzi (JARVO_HERMES_BIN
tylko z plikiem), klucze configu profili z install_fleet.py --ustawienia-profili bez zmian w drugim przebiegu, klucz
i port API w <dane>/.env oraz doctor bramy. Pełny przebieg instalatora z gitem i Node z manifestu, venvem, modelem
i Tesseractem na atrapach modułów, z restartem usług przez nadzorcę, gdy zmieniła się tylko flota.

Miejsce (c3 pkt 11, Z31): potrzeba liczona z manifestu (rozmiary plików, pobranie_mb i venv_mb, pixi.lock, modele;
Hermes i flota ze stałych) tylko dla brakujących części, bilans na każdym dysku, odmowa przed zapisaniem czegokolwiek
z innymi dyskami i gotowym poleceniem (PowerShell i bash); system plików: polecane tylko dyski z ochroną dostępu
(punkty montowania Linuksa i macOS bez FAT, exFAT, NTFS i noowners, dyski stałe Windows z NTFS), a korzeń na
woluminie bez niej = odmowa w kroku 1 (działająca instalacja: uwaga); sprzątanie po udanej instalacji (archiwa tego
przebiegu i stare, świeże pliki innych procesów zostają, cache uv przez `uv cache clean`, cache pixi, stare wersje
narzędzi, node_modules frontu zaraz po budowie, bez wchodzenia w junction workspace'u npm) pod zamkami instalatorów
trzymanymi przez drugi proces, i drugi przebieg bez sieci bez zmian; zajęte miejsce bez liczenia dowiązań dwa razy.
"""
from __future__ import annotations

import contextlib
import hashlib
import inspect
import json
import os
import re
import stat
import subprocess
import sys
import threading
import time
import zipfile
from functools import partial
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

import pytest

import atrapy
from conftest import REPO, WINDOWS

sys.path.insert(0, str(REPO))

import test_natywne_cli as tc  # noqa: E402  (atrapy modułów i stanowisko instalatora)
import test_natywne_hermes as th  # noqa: E402  (atrapy git, uv i npm dla frontu Hermesa)

LOCK = json.loads((REPO / "vendor" / "natywne.lock.json").read_text(encoding="utf-8"))
stanowisko = tc.stanowisko                                       # fixture z testów instalatora
serwer = tc.serwer
atrapa = th.atrapa                                               # fixture z testów Hermesa


def _sha(b: bytes) -> str:
    return hashlib.sha256(b).hexdigest()


# ---------------------------------------------------------------- narzędzia z manifestu

# ---------------------------------------------------------------- venvy

ATRAPA_UV = r'''
import json, os, sys, zipfile
from pathlib import Path
a = sys.argv[1:]
with open(os.environ["ATRAPA_UV_LOG"], "a", encoding="utf-8") as f:
    f.write(json.dumps(a) + "\n")
if a[0] == "venv":
    kat = Path(a[-1])
    py = kat / ("Scripts/python.exe" if os.name == "nt" else "bin/python")
    py.parent.mkdir(parents=True, exist_ok=True)
    py.write_bytes(b"atrapa pythona")
    (kat / "pyvenv.cfg").write_text("home = atrapa\n", encoding="utf-8")
elif a[:2] == ["pip", "install"]:
    if os.environ.get("ATRAPA_UV_KOD"):
        print("error: Hash mismatch for `numpy`")
        sys.exit(int(os.environ["ATRAPA_UV_KOD"]))
    plik = a[-1]
    if plik.endswith(".whl"):                    # koło programów floty: trampoliny jak uv (Scripts/<nazwa>.exe)
        py = Path(a[a.index("--python") + 1])
        with zipfile.ZipFile(plik) as z:
            punkty = next(n for n in z.namelist() if n.endswith("entry_points.txt"))
            for linia in z.read(punkty).decode().splitlines():
                if " = " in linia:
                    nazwa = linia.split(" = ")[0]
                    if nazwa in ("python", "python3", "pythonw"):            # jak uv 0.12.13
                        print(f"Caused by: Scripts must not use the reserved name `{nazwa}`, got: `{nazwa}`")
                        sys.exit(2)
                    (py.parent / (nazwa + (".exe" if os.name == "nt" else ""))).write_bytes(
                        b"MZ trampolina " + nazwa.encode() + b" " + str(py).encode())
    print("Installed 1 package")
'''


@pytest.fixture
def uv(tmp_path, monkeypatch):
    log = tmp_path / "uv.log"
    monkeypatch.setenv("ATRAPA_UV_LOG", str(log))
    monkeypatch.delenv("ATRAPA_UV_KOD", raising=False)
    program = atrapy.program(tmp_path / "uv-bin", "uv", ATRAPA_UV)

    def wywolania() -> list[list[str]]:
        return [json.loads(x) for x in log.read_text(encoding="utf-8").splitlines()] if log.is_file() else []
    return program, wywolania


def _lock(app: Path, tresc: str = "numpy==2.5.4 --hash=sha256:" + "a" * 64 + "\n") -> dict:
    p = app / "infra" / "python" / "natywne" / "narzedzia.lock"
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text(tresc, encoding="utf-8")
    return {"python": "python312", "lock": "infra/python/natywne/narzedzia.lock", "sha256": _sha(p.read_bytes()),
            "paczek": 1, "kiedy": "instalacja"}


# ---------------------------------------------------------------- modele

# ---------------------------------------------------------------- Tesseract z pixi

ATRAPA_PIXI = r'''
import json, os, sys
from pathlib import Path
a = sys.argv[1:]
with open(os.environ["ATRAPA_PIXI_LOG"], "a", encoding="utf-8") as f:
    f.write(json.dumps({"argv": a, "env": {k: os.environ.get(k) for k in (
        "PIXI_NO_TELEMETRY", "PIXI_NO_CONFIG", "PIXI_CACHE_DIR", "PIXI_HOME")}}) + "\n")
kat = Path(a[a.index("--manifest-path") + 1]).parent
env = kat / ".pixi" / "envs" / "default"
if os.name == "nt":        # jak conda-forge tesseract 5.5.3 na Windows: konfiguracje i języki w dwóch katalogach
    tess, konfig, jezyki = (env / "Library" / "bin" / "tesseract.exe", env / "Library" / "share" / "tessdata",
                            env / "share" / "tessdata")
else:
    tess, konfig, jezyki = env / "bin" / "tesseract", env / "share" / "tessdata", env / "share" / "tessdata"
tess.parent.mkdir(parents=True, exist_ok=True)
tess.write_bytes(b"atrapa tesseracta")
(konfig / "configs").mkdir(parents=True, exist_ok=True)
(konfig / "configs" / "tsv").write_text("tessedit_create_tsv 1\n", encoding="utf-8")
(konfig / "pdf.ttf").write_bytes(b"kroj")
jezyki.mkdir(parents=True, exist_ok=True)
for j in ("pol", "eng", "deu", "san"):
    (jezyki / f"{j}.traineddata").write_bytes(b"j" * 1000)
print("The default environment has been installed.")
'''


# ---------------------------------------------------------------- programy floty

def _instalacja_programow(tmp_path: Path) -> Path:
    """<program> z current.json, kod Jarva ze skryptem infra/bin/jarvo-tts i <stan>/srodowisko.json."""
    root = tmp_path / "Jarvo"
    program = root / "program"
    app = program / "app" / "abc"
    skrypt = app / "infra" / "bin" / "jarvo-tts"
    skrypt.parent.mkdir(parents=True)
    skrypt.write_text("import json, os, sys\nfrom pathlib import Path\n"
                      "Path(os.environ['ATRAPA_WYNIK']).write_text(json.dumps({'argv': sys.argv, 'plik': __file__, "
                      "'model': os.environ.get('JARVO_TTS_MODEL_DIR'), 'stary': os.environ.get('STARA')}))\n"
                      "sys.exit(3)\n", encoding="utf-8")
    (program / "current.json").write_text(json.dumps({"app": str(app)}), encoding="utf-8")
    (root / "stan").mkdir()
    (root / "stan" / "srodowisko.json").write_text(json.dumps({
        "JARVO_TTS_MODEL_DIR": str(root / "dane" / "jarvo" / "models" / "paradee"), "STARA": "z pliku",
        "PATH": str(program / "bin-floty")}), encoding="utf-8")
    (program / "bin-floty").mkdir()
    return program


# ---------------------------------------------------------------- środowisko procesów

# ---------------------------------------------------------------- install_fleet.py: klucze configu profili

# ---------------------------------------------------------------- klucz i port API bramy

# ---------------------------------------------------------------- pełny przebieg instalatora na atrapach modułów

def test_instalacja_bez_venvu_narzedzi_pomija_programy_floty(tmp_path, stanowisko):
    s = stanowisko
    app = tc._aplikacja(tmp_path, s["adres"], s["www"])
    assert tc._instaluj(s, app) == 0
    assert "    ta wersja nie ma venvu narzędzi: programy floty pominięte" in s["log"]


def test_blad_floty_konczy_instalacje_czytelnie(tmp_path, stanowisko):
    s = stanowisko
    s["flota"].blad = "build floty nie przeszedł (kod 3)"
    app = tc._aplikacja(tmp_path, s["adres"], s["www"])
    assert tc._instaluj(s, app) == 1
    assert any("BŁĄD w kroku „Flota”: build floty nie przeszedł (kod 3)" in x for x in s["log"])


def test_ten_sam_port_panelu_i_api_odmowa(tmp_path, stanowisko):
    s = stanowisko
    s["env"] = {"JARVO_API_PORT": "19199"}                                  # _ot: JARVO_PANEL_PORT=19199
    app = tc._aplikacja(tmp_path, s["adres"], s["www"])
    assert tc._instaluj(s, app) == 1
    assert any("panel i API bramy nie mogą mieć tego samego portu" in x for x in s["log"])


# ---------------------------------------------------------------- miejsce: potrzeba z manifestu, dyski, sprzątanie

def _dyski_atrapa(tmp_path: Path, wolne: dict[str, int]) -> dict:
    """Atrapa dysków Otoczenia: każdy klucz `wolne` poza „korzen” to katalog tmp_path/<nazwa> na osobnym dysku
    z tyle wolnego, a reszta (korzeń instalacji) to dysk „korzen”."""
    def ktory(p) -> str:
        p = Path(os.path.abspath(p))
        return next((n for n in wolne if n != "korzen" and (tmp_path / n) in (p, *p.parents)), "korzen")
    return {"dysk": ktory, "wolne_miejsce": lambda p: wolne[ktory(p)],
            "dyski": lambda: [tmp_path / n for n in wolne if n != "korzen"]}


def _dowiazanie_katalogu(cel: Path, link: Path) -> None:
    """Junction na Windows (tak npm linkuje workspace'y, a install_fleet.py wtyczki), symlink na POSIX."""
    link.parent.mkdir(parents=True, exist_ok=True)
    if WINDOWS:
        import _winapi
        _winapi.CreateJunction(str(cel), str(link))
    else:
        os.symlink(cel, link, target_is_directory=True)


ATRAPA_UV_CACHE = r'''
import json, os, shutil, sys
with open(os.environ["ATRAPA_UV_LOG"], "a", encoding="utf-8") as f:
    f.write(json.dumps({"argv": sys.argv[1:], "cache": os.environ.get("UV_CACHE_DIR"),
                        "python": os.environ.get("UV_PYTHON")}) + "\n")
if os.environ.get("ATRAPA_UV_KOD"):
    print("error: cache in use", file=sys.stderr)
    sys.exit(int(os.environ["ATRAPA_UV_KOD"]))
shutil.rmtree(os.environ["UV_CACHE_DIR"])
print("Clearing cache at: " + os.environ["UV_CACHE_DIR"])
print("Removed 2 files (2.0MiB)")
'''


# ---------------------------------------------------------------- narzędzia npm floty i ManimGX w programach floty

ATRAPA_NPM = r'''
import json, os, sys
from pathlib import Path
with open(os.environ["ATRAPA_NPM_LOG"], "a", encoding="utf-8") as f:
    f.write(json.dumps({"argv": sys.argv[1:], "cwd": os.getcwd(), "cache": os.environ.get("npm_config_cache")}) + "\n")
siec = os.environ.get("ATRAPA_NPM_SIEC")             # plik z liczbą npm ci, które jeszcze przerwie sieć
if siec and int(Path(siec).read_text()) > 0:
    Path(siec).write_text(str(int(Path(siec).read_text()) - 1))
    sys.exit("npm error code ECONNRESET\nnpm error network aborted")
Path(os.environ["npm_config_cache"], "_cacache").mkdir(parents=True, exist_ok=True)
Path(os.environ["npm_config_cache"], "_cacache", "paczki.bin").write_bytes(b"t" * 3000)       # paczki z rejestru
for p in ("hyperframes", "inspo-mcp", "lighthouse", "playwright-core", "sharp", "three"):
    Path("node_modules", p).mkdir(parents=True, exist_ok=True)
    Path("node_modules", p, "package.json").write_text("{}", encoding="utf-8")
Path("node_modules", ".bin").mkdir(exist_ok=True)
for n in ("hyperframes", "hyperframes.cmd"):
    Path("node_modules", ".bin", n).write_text("atrapa", encoding="utf-8")
'''


