"""Klient i próbny serwer kanału Komputera dla testów: gniazdo unix albo potok nazwany, jeden wiersz JSON w obie strony.
Adres liczy się tak samo jak w rust/jarvo-logika-komputera/src/komputer_kanal.rs."""
from __future__ import annotations

import hashlib
import json
import os
import socket
import tempfile
import threading
from pathlib import Path

MAKS_GNIAZDA = 100


def katalog_stanu(root: Path) -> Path:
    return Path(root) / "stan" / "komputer"


def adres(root: Path, nazwa: str) -> str:
    skrot = hashlib.sha256(os.path.normcase(os.path.realpath(root)).encode()).hexdigest()[:16]
    if os.name == "nt":
        return rf"\\.\pipe\jarvo-komputer-{nazwa}-{skrot}"
    kandydaci = [katalog_stanu(root)] + [Path(baza) / f"jarvo-{os.getuid()}-{skrot}-k"
                                         for baza in (tempfile.gettempdir(), "/tmp")]
    return next(str(k / f"{nazwa}.sock") for k in kandydaci if len(os.fsencode(k / f"{nazwa}.sock")) <= MAKS_GNIAZDA)


class _Potok:
    def __init__(self, sciezka: str):
        self.plik = open(sciezka, "r+b", buffering=0)

    def settimeout(self, _czas):
        pass

    def recv(self, n: int) -> bytes:
        return self.plik.read(n) or b""

    def sendall(self, dane: bytes) -> None:
        self.plik.write(dane)

    def close(self) -> None:
        self.plik.close()


def polacz(gdzie: str, czas: float = 5.0):
    if os.name == "nt":
        return _Potok(gdzie)
    s = socket.socket(socket.AF_UNIX)
    s.settimeout(czas)
    s.connect(gdzie)
    return s


def czytaj_wiersz(s, maks: int = 1 << 20) -> bytes:
    dane = b""
    while b"\n" not in dane and len(dane) < maks:
        porcja = s.recv(65536)
        if not porcja:
            break
        dane += porcja
    return dane.split(b"\n", 1)[0]


def zapytaj(gdzie: str, polecenie: dict, czas: float = 5.0) -> dict:
    s = polacz(gdzie, czas)
    try:
        s.sendall(json.dumps(polecenie).encode() + b"\n")
        return json.loads(czytaj_wiersz(s) or b"{}")
    finally:
        s.close()


class Serwer:
    """Próbna usługa na gnieździe unix: każde połączenie dostaje `obsluga(gniazdo)` we własnym wątku."""

    def __init__(self, gdzie: str, obsluga, nazwa: str):
        self.adres, self.obsluga, self.nazwa = gdzie, obsluga, nazwa

    def start(self) -> "Serwer":
        Path(self.adres).parent.mkdir(parents=True, exist_ok=True)
        self.gniazdo = socket.socket(socket.AF_UNIX)
        self.gniazdo.bind(self.adres)
        self.gniazdo.listen()
        threading.Thread(target=self._petla, daemon=True).start()
        return self

    def _petla(self) -> None:
        while True:
            try:
                klient, _ = self.gniazdo.accept()
            except OSError:
                return
            threading.Thread(target=self.obsluga, args=(klient,), daemon=True).start()

    def zamknij(self) -> None:
        self.gniazdo.close()
        Path(self.adres).unlink(missing_ok=True)
