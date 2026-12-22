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

import json
import os
import sys
import zipfile
from pathlib import Path

import pytest

import atrapy
from conftest import REPO

sys.path.insert(0, str(REPO))

import test_natywne_cli as tc  # noqa: E402  (atrapy modułów i stanowisko instalatora)
import test_natywne_hermes as th  # noqa: E402  (atrapy git, uv i npm dla frontu Hermesa)

stanowisko = tc.stanowisko                                       # fixture z testów instalatora
atrapa = th.atrapa                                               # fixture z testów Hermesa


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


# ---------------------------------------------------------------- modele

# ---------------------------------------------------------------- Tesseract z pixi


# ---------------------------------------------------------------- programy floty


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


# ---------------------------------------------------------------- narzędzia npm floty i ManimGX w programach floty


