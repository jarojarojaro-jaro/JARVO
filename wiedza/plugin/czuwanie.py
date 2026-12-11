"""Czuwanie: komputer właściciela nie zasypia, gdy agent czeka na odpowiedź modelu.

Mac i Windows usypiają się po bezczynności właściciela, a uśpiony komputer zamraża też model lokalny: 11.12 na Macu
(M1, sen po 1 min) poranny brief czytał 35 423 tokeny po 2048 na godzinę w krótkich wybudzeniach i Hermes przerwał go
jako zawieszony dostawcę. Haki `pre_api_request` / `post_api_request` / `api_request_error` trzymają blokadę snu
bezczynności (macOS: `caffeinate -i` do końca procesu Hermesa; Windows: `SetThreadExecutionState` w osobnym wątku)
od pierwszego zapytania do `PO_ZAPYTANIU_S` po ostatnim, żeby narzędzia między zapytaniami też miały czas.
Uśpienie przez właściciela (klapa, menu) działa zawsze. Linux i serwery: bez zmian (nie usypiają się same).
"""
from __future__ import annotations

import logging
import os
import subprocess
import sys
import threading
import time
from typing import Any, Callable, Optional

logger = logging.getLogger(__name__)

PO_ZAPYTANIU_S = 120.0          # narzędzia między zapytaniami jednej tury
NAJDLUZEJ_S = 2 * 3600.0        # zapytanie bez końca (zgubiony hak) nie trzyma komputera dłużej niż tyle
_ES_CONTINUOUS, _ES_SYSTEM_REQUIRED = 0x80000000, 0x00000001


class Czuwanie:
    """Blokada snu bezczynności, trzymana, dopóki trwa choć jedno zapytanie do modelu (i chwilę po nim)."""

    def __init__(self, system: str = sys.platform, zegar: Callable[[], float] = time.monotonic) -> None:
        self._system = system
        self._zegar = zegar
        self._lock = threading.Lock()
        self._zapytania: dict[str, float] = {}
        self._anon: list[float] = []
        self._zwolnienie: Optional[threading.Timer] = None
        self._straznik: Optional[threading.Timer] = None
        self._proc: Optional[subprocess.Popen] = None
        self._chce = False
        self._zmiana = threading.Event()
        self._watek: Optional[threading.Thread] = None

    @property
    def wspierane(self) -> bool:
        return self._system == "darwin" or self._system == "win32"

    @property
    def trzyma(self) -> bool:
        return self._chce

    def _przytnij(self, teraz: float) -> None:
        for klucz in [k for k, t in self._zapytania.items() if teraz - t > NAJDLUZEJ_S]:
            del self._zapytania[klucz]
        if self._anon:
            self._anon = [t for t in self._anon if teraz - t <= NAJDLUZEJ_S]

    def _ma_zapytania(self) -> bool:
        return bool(self._zapytania or self._anon)

    def _anuluj_straznika(self) -> None:
        if self._straznik is not None:
            self._straznik.cancel()
            self._straznik = None

    def _ustaw_straznika(self, teraz: float) -> None:
        """Zapytanie bez końca (zgubiony hak, bez późniejszych wywołań) zwalnia blokadę po NAJDLUZEJ_S."""
        self._anuluj_straznika()
        czasy = [*self._zapytania.values(), *self._anon]
        if not czasy:
            return
        za = max(0.05, min(czasy) + NAJDLUZEJ_S - teraz)
        self._straznik = threading.Timer(za, self._pilnuj_limit)
        self._straznik.daemon = True
        self._straznik.start()

    def _pilnuj_limit(self) -> None:
        with self._lock:
            self._straznik = None
            teraz = self._zegar()
            self._przytnij(teraz)
            if self._ma_zapytania():
                self._ustaw_straznika(teraz)
                return
            if not self._chce:
                return
            if self._zwolnienie is not None:
                self._zwolnienie.cancel()
                self._zwolnienie = None
            self._chce = False
            self._ustaw()

    def start(self, api_request_id: Any = "", **_: Any) -> None:
        """Hak `pre_api_request`."""
        if not self.wspierane:
            return
        with self._lock:
            teraz = self._zegar()
            self._przytnij(teraz)
            ident = "" if api_request_id is None else str(api_request_id)
            if ident:
                self._zapytania[ident] = teraz
            else:
                self._anon.append(teraz)
            if self._zwolnienie is not None:
                self._zwolnienie.cancel()
                self._zwolnienie = None
            padl_mac = self._system == "darwin" and self._proc is not None and self._proc.poll() is not None
            if not self._chce or padl_mac:
                self._chce = True
                if not self._ustaw():
                    self._chce = False
                    self._anuluj_straznika()
                    return
            self._ustaw_straznika(teraz)

    def stop(self, api_request_id: Any = "", **_: Any) -> None:
        """Hak `post_api_request` i `api_request_error`: zwolnienie `PO_ZAPYTANIU_S` po ostatnim zapytaniu."""
        if not self.wspierane:
            return
        with self._lock:
            teraz = self._zegar()
            self._przytnij(teraz)
            ident = "" if api_request_id is None else str(api_request_id)
            if ident:
                self._zapytania.pop(ident, None)
            elif self._anon:
                self._anon.pop(0)
            if self._ma_zapytania() or not self._chce or self._zwolnienie is not None:
                return
            self._anuluj_straznika()
            self._zwolnienie = threading.Timer(PO_ZAPYTANIU_S, self.zwolnij)
            self._zwolnienie.daemon = True
            self._zwolnienie.start()

    def zwolnij(self) -> None:
        with self._lock:
            self._zwolnienie = None
            teraz = self._zegar()
            self._przytnij(teraz)
            if self._ma_zapytania() or not self._chce:
                return
            self._anuluj_straznika()
            self._chce = False
            self._ustaw()

    def _ustaw(self) -> bool:
        try:
            if self._system == "darwin":
                self._mac()
            else:
                self._windows()
            return True
        except Exception as e:                  # czuwanie nigdy nie zatrzymuje pracy agenta
            logger.warning("jarvo: blokada snu niedostępna: %s", e)
            return False

    def _mac(self) -> None:
        if self._chce:
            if self._proc is None or self._proc.poll() is not None:
                # -w: blokada znika sama z procesem Hermesa (nawet po kill -9)
                self._proc = subprocess.Popen(["/usr/bin/caffeinate", "-i", "-w", str(os.getpid())],
                                              stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                                              stderr=subprocess.DEVNULL)
        elif self._proc is not None:
            proc = self._proc
            self._proc = None
            if proc.poll() is None:
                try:
                    proc.terminate()
                    proc.wait(timeout=2)
                except subprocess.TimeoutExpired:
                    try:
                        proc.kill()
                        proc.wait(timeout=1)
                    except (OSError, subprocess.SubprocessError):
                        pass
                except OSError:
                    pass

    def _windows(self) -> None:
        # stan wykonania jest per wątek, a haki przychodzą z różnych wątków: trzyma go jeden stały wątek
        if self._watek is None or not self._watek.is_alive():
            self._watek = threading.Thread(target=self._watek_windows, name="jarvo-czuwanie", daemon=True)
            self._watek.start()
        self._zmiana.set()

    def _watek_windows(self) -> None:
        try:
            import ctypes
            from ctypes import wintypes
            kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
            kernel32.SetThreadExecutionState.argtypes = [wintypes.DWORD]
            kernel32.SetThreadExecutionState.restype = wintypes.DWORD
        except Exception as e:
            logger.warning("jarvo: blokada snu Windows niedostępna: %s", e)
            return
        while True:
            self._zmiana.wait()
            self._zmiana.clear()
            try:
                kernel32.SetThreadExecutionState(_ES_CONTINUOUS | (_ES_SYSTEM_REQUIRED if self._chce else 0))
            except Exception as e:
                logger.warning("jarvo: SetThreadExecutionState: %s", e)


CZUWANIE = Czuwanie()


def przed_zapytaniem(**kwargs: Any) -> None:
    """Hak `pre_api_request`."""
    CZUWANIE.start(**kwargs)


def po_zapytaniu(**kwargs: Any) -> None:
    """Hak `post_api_request` i `api_request_error`."""
    CZUWANIE.stop(**kwargs)


def zarejestruj(ctx: Any) -> None:
    """Haki czuwania w menedżerze wtyczek Hermesa (jarvo-wiedza i jarvo-styl)."""
    for hak, funkcja in (("pre_api_request", przed_zapytaniem), ("post_api_request", po_zapytaniu),
                         ("api_request_error", po_zapytaniu)):
        ctx.register_hook(hak, funkcja)
