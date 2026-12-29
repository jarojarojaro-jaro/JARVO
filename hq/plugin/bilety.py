"""Bilety plików (docs/HQ.md „Film, dźwięk i „Pobierz””): `<video>`, zwykłe pobranie i Safari otwarte z ikony na
iPhonie nie wyślą nagłówka z kluczem sesji, a klucza w adresie nie ma. `POST /file/bilet` (za sesją panelu) wydaje
losowy bilet na jeden plik, a GET i HEAD `/file?bilet=…` przechodzą z nim bez sesji: `Wpust` stoi przed
uwierzytelnieniem dashboardu i sam oddaje plik, a Bramka panelu w sieci (siec.py) przepuszcza takie żądanie do niego.
Bilet nic nie mówi o sesji, żyje w pamięci panelu i gaśnie BILET_S po ostatnim użyciu (film pyta o kolejne kawałki,
więc bilet na jedno żądanie by nie wystarczył)."""

from __future__ import annotations

import secrets
import time
from pathlib import Path
from typing import Awaitable, Callable
from urllib.parse import parse_qs

TRASA = "/api/plugins/jarvo-hq/file"
BILET_S = 600.0
BILETOW = 256


class Bilety:
    """Numer biletu → (plik po rozwiązaniu dowiązań, lżejsza wersja albo None, kiedy gaśnie). Wersja jest wybrana raz,
    przy wydaniu: zmiana pliku między kawałkami popsułaby odtwarzanie. `odpowiedz(numer, pobierz)` daje odpowiedź ASGI
    z plikiem i sprawdza go przy każdym odczycie (plugin_api.py)."""

    def __init__(self, zegar: Callable[[], float] = time.monotonic):
        self.zegar = zegar
        self.odpowiedz: Callable[[str, bool], Awaitable] | None = None
        self._wydane: dict[str, tuple[str, Path | None, float]] = {}

    def wydaj(self, sciezka: str, lekka: Path | None = None) -> str:
        teraz = self.zegar()
        self._wydane = {k: b for k, b in self._wydane.items() if b[2] > teraz}
        if len(self._wydane) >= BILETOW:
            del self._wydane[min(self._wydane, key=lambda k: self._wydane[k][2])]
        numer = secrets.token_hex(24)
        self._wydane[numer] = (sciezka, lekka, teraz + BILET_S)
        return numer

    def plik(self, numer: str) -> tuple[str, Path | None] | None:
        """Ścieżka i lżejsza wersja z ważnego biletu; użycie przedłuża bilet."""
        b = self._wydane.get(numer)
        if b is None or b[2] <= self.zegar():
            return None
        self._wydane[numer] = (b[0], b[1], self.zegar() + BILET_S)
        return b[0], b[1]

    def z_zadania(self, scope: dict) -> tuple[str, bool] | None:
        """(ważny numer, czy pobranie) z żądania GET albo HEAD o plik; None = zwykłe żądanie z sesją."""
        if scope.get("type") != "http" or scope.get("method") not in ("GET", "HEAD") or scope.get("path") != TRASA:
            return None
        q = parse_qs((scope.get("query_string") or b"").decode("latin-1"))
        numer = (q.get("bilet") or [""])[0]
        return (numer, (q.get("download") or [""])[0] == "1") if self.plik(numer) else None


class Wpust:
    """ASGI przed uwierzytelnieniem dashboardu: żądanie z ważnym biletem dostaje swój plik, reszta idzie dalej."""

    def __init__(self, app, bilety: Bilety):
        self.app, self.bilety = app, bilety

    async def __call__(self, scope: dict, receive, send) -> None:
        z = self.bilety.z_zadania(scope)
        if z is None:
            await self.app(scope, receive, send)
            return
        await (await self.bilety.odpowiedz(*z))(scope, receive, send)


def podepnij(app, bilety: Bilety, log: Callable[[str], None]) -> Bilety:
    """Dokłada Wpust do aplikacji dashboardu przed jej startem. Wtyczka wczytana drugi raz w tym samym procesie
    dostaje bilety pierwszej, bo to one są w działającym Wpuście."""
    stare = getattr(app.state, "jarvo_bilety", None)
    if stare is not None:
        return stare
    try:
        app.add_middleware(Wpust, bilety=bilety)
    except RuntimeError as e:                    # aplikacja już wystartowała (wtyczka wczytana po starcie)
        log(f"panel: bilety plików niepodpięte ({e})")
        return bilety
    app.state.jarvo_bilety = bilety
    return bilety
