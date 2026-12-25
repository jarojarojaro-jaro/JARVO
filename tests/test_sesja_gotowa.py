"""Sesja omp gotowa, zanim właściciel naciśnie „Wyślij” (rust/jarvo-logika-instalacji/src/sesje_omp.rs): prośba panelu
`przygotuj` i kolejność poleceń do omp. Prawdziwa skrzynka z zbudowanego `jarvo`, atrapa programu omp."""
from __future__ import annotations

import json
import os
import signal
import subprocess
import sys
import time

import pytest

import atrapa_omp
import atrapy
from skrypty_cli import BIN

pytestmark = pytest.mark.skipif(sys.platform == "win32", reason="skrzynka z sygnałami i blokadą POSIX")


class Skrzynka:
    def __init__(self, tmp_path):
        self.kat, self.omp = tmp_path / "skrzynka", tmp_path / "omp"
        (self.kat / "nowe").mkdir(parents=True)
        (tmp_path / "sesje").mkdir()
        konfig = tmp_path / "dane/jarvo/konfig"
        konfig.mkdir(parents=True)
        (konfig / "sesje.json").write_text(json.dumps({"proba": {"nazwa": "Próba", "skrzynka": str(self.kat), "panel": {
            "zaplecze": "omp", "sesje": str(tmp_path / "sesje"), "sesja": "01a13b13-14db-71be-beb0-1fa2146a74f8",
            "cwd": str(tmp_path)}}}), encoding="utf-8")
        atrapa_omp.zrob(self.omp)
        srod = {**os.environ, "JARVO_ROOT": str(tmp_path), "HOME": str(tmp_path), "ATRAPA_OMP": str(self.omp),
                "PATH": atrapy.sciezka(self.omp)}
        for z in ("JARVO_DATA_DIR", "HERMES_HOME"):
            srod.pop(z, None)
        self.start = lambda: subprocess.Popen([BIN, "sesja", "proba", "skrzynka"], env=srod, cwd=tmp_path, start_new_session=True)

    def polecenia(self):
        plik = self.omp / "rpc.jsonl"
        return [json.loads(w)["type"] for w in plik.read_text(encoding="utf-8").splitlines()] if plik.exists() else []

    def wiadomosc(self, klucz="p_1"):
        dane = {"tekst": "cześć", "czas": "2026-12-24 20:12:20", "zrodlo": "panel", "klucz": klucz}
        (self.kat / f"nowe/panel-{klucz}.json").write_text(json.dumps(dane), encoding="utf-8")


def czekaj(warunek, s=20):
    koniec = time.monotonic() + s
    while not warunek():
        assert time.monotonic() < koniec, "minął czas"
        time.sleep(0.05)


@pytest.fixture
def skrzynka(tmp_path):
    return Skrzynka(tmp_path)


def test_prosba_panelu_uruchamia_proces_bez_wiadomosci(skrzynka):
    # bez prośby i ze starą prośbą nie ma po co wstawać
    assert skrzynka.start().wait(20) == 0
    prosba = skrzynka.kat / "przygotuj"
    prosba.write_text("")
    os.utime(prosba, (time.time() - 600,) * 2)
    assert skrzynka.start().wait(20) == 0
    assert skrzynka.polecenia() == []

    prosba.write_text("")
    p = skrzynka.start()
    try:
        czekaj(lambda: "get_state" in skrzynka.polecenia())
        assert "prompt" not in skrzynka.polecenia() and not prosba.exists()
        skrzynka.wiadomosc()
        czekaj(lambda: list((skrzynka.kat / "zrobione").glob("*.json")))
        assert skrzynka.polecenia().count("prompt") == 1
        starty = [w for w in (skrzynka.omp / "argv.jsonl").read_text().splitlines() if '"--mode"' in w]
        assert len(starty) == 1, "ten sam proces, bez drugiego startu"      # `usage` to odczyt limitów, nie sesja
    finally:
        os.killpg(p.pid, signal.SIGKILL)             # skrzynka razem z atrapą omp
        p.wait(20)


def test_pelny_licznik_nie_wstrzymuje_wiadomosci(skrzynka):
    """24.12: `get_session_stats` przed `prompt` trzymał wiadomość 28 s, bo omp czytał zapisy wszystkich podagentów."""
    (skrzynka.kat / "licznik.json").write_text("{}")
    skrzynka.wiadomosc()
    p = skrzynka.start()
    try:
        czekaj(lambda: list((skrzynka.kat / "zrobione").glob("*.json")))
        time.sleep(1)
        assert "prompt" in skrzynka.polecenia()
        assert "get_session_stats" not in skrzynka.polecenia()
        licznik = json.loads((skrzynka.kat / "licznik.json").read_text())
        assert (licznik["wejscie"], licznik["wyjscie"], licznik["koszt"]) == (100, 10, 0.01), "zużycie z samej odpowiedzi"
        skrzynka.wiadomosc("p_2")
        czekaj(lambda: len(list((skrzynka.kat / "zrobione").glob("*.json"))) == 2)
        time.sleep(1)
        licznik = json.loads((skrzynka.kat / "licznik.json").read_text())
        assert (licznik["wejscie"], licznik["wyjscie"], licznik["koszt"]) == (200, 20, 0.02)
        assert (licznik["kontekst"], licznik["okno"], licznik["procent"]) == (5000, 200000, 2.5)
    finally:
        os.killpg(p.pid, signal.SIGKILL)             # skrzynka razem z atrapą omp
        p.wait(20)
