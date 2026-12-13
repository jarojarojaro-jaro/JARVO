"""Profil CPU panelu (hq/plugin/profil.py, GET /diag/profil): czas idzie na stos wątku, który liczy, a nie na śpiący."""
from __future__ import annotations

import json
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]

# Osobny proces: w procesie testów wiszą wątki innych testów, a w trybie bez zegarów wątków (macOS, Windows) każdy
# z nich waży tyle samo co wątek liczący.
PROBA = """
import importlib.util, json, sys, threading
spec = importlib.util.spec_from_file_location("profil", sys.argv[1])
profil = importlib.util.module_from_spec(spec)
spec.loader.exec_module(profil)

def _goraca_petla(stop):
    while not stop.is_set():
        sum(range(2000))

def _spiacy(stop):
    stop.wait()

stop = threading.Event()
watki = [threading.Thread(target=f, args=(stop,), name=n, daemon=True)
         for f, n in ((_goraca_petla, "liczy"), (_spiacy, "spi"))]
for w in watki:
    w.start()
try:
    wynik = profil.probkuj(1.0, 0.005)
finally:
    stop.set()
print(json.dumps(wynik))
"""


def test_czas_procesora_trafia_na_liczacy_watek_a_nie_na_spiacy():
    r = subprocess.run([sys.executable, "-c", PROBA, str(ROOT / "hq" / "plugin" / "profil.py")],
                       capture_output=True, text=True, timeout=60)
    assert r.returncode == 0, r.stderr
    wynik = json.loads(r.stdout)
    ramki = {f["ramka"].split(" ", 1)[1]: f["cpu_proc"] for f in wynik["funkcje"]}
    watki = {w["nazwa"] for w in wynik["watki"]}
    assert wynik["probki"] >= 2 and ramki.get("_goraca_petla", 0) > 0 and "liczy" in watki, wynik
    # z zegarami wątków cały zmierzony czas idzie na wątek liczący, ile by go nie dostał na zajętej maszynie;
    # bez nich (macOS, Windows) każda próbka waży tyle samo
    if wynik["zrodlo"] == "zegar-watku":
        assert "_spiacy" not in ramki and "spi" not in watki, wynik
        assert wynik["stosy"][0]["watek"] == "liczy" and "_goraca_petla" in wynik["stosy"][0]["stos"][0], wynik
