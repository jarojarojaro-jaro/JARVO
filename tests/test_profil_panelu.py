"""Profil CPU panelu (hq/plugin/profil.py, GET /diag/profil): czas idzie na stos wątku, który liczy, a nie na śpiący."""
from __future__ import annotations

import threading

from conftest import load_script

profil = load_script("hq/plugin/profil.py", "jarvo_test_profil")


def _goraca_petla(stop: threading.Event) -> None:
    while not stop.is_set():
        sum(range(2000))


def _spiacy(stop: threading.Event) -> None:
    stop.wait()


def test_czas_procesora_trafia_na_liczacy_watek_a_nie_na_spiacy():
    stop = threading.Event()
    watki = [threading.Thread(target=f, args=(stop,), name=n, daemon=True)
             for f, n in ((_goraca_petla, "liczy"), (_spiacy, "spi"))]
    for w in watki:
        w.start()
    try:
        wynik = profil.probkuj(1.0, 0.005)
    finally:
        stop.set()
        for w in watki:
            w.join(5)
    ramki = {f["ramka"].split(" ", 1)[1]: f["cpu_proc"] for f in wynik["funkcje"]}
    assert ramki.get("_goraca_petla", 0) > 10, wynik["funkcje"][:5]
    assert wynik["stosy"][0]["watek"] == "liczy" and "test_profil_panelu.py" in wynik["stosy"][0]["stos"][0]
    if wynik["zrodlo"] == "schedstat":      # bez czasu wątków (macOS, Windows) każda próbka waży tyle samo
        assert "_spiacy" not in ramki and "spi" not in {w["nazwa"] for w in wynik["watki"]}
