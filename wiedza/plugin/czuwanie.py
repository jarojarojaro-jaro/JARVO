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


# 12.12 Mac na baterii z zamkniętą klapą: rutyna briefu ruszała w krótkim wybudzeniu w tle (DarkWake), model lokalny
# czytał prompt kawałkami między snami (8 192 z 35 514 tokenów w 1 h), a Hermes po 8 przekroczeniach czasu przerwał
# brief o 10:33. Rutyny na Macu czekają na pełne wybudzenie: w ciemnym wybudzeniu `pmset -g systemstate` nie ma
# zdolności „Graphics”, wtedy harmonogram nie widzi zaległych rutyn i odda je przy pierwszym takcie po otwarciu Maca.
ZNACZNIK_RUTYN = "_jarvo_rutyny_po_wybudzeniu"
STAN_SNU_S = 10.0


class StanSnu:
    """Ciemne wybudzenie macOS z `pmset -g systemstate` (wynik pamiętany STAN_SNU_S); poza macOS zawsze False."""

    def __init__(self, system: str = sys.platform, wykonaj: Callable[[], str] | None = None,
                 zegar: Callable[[], float] = time.monotonic) -> None:
        self._system, self._zegar = system, zegar
        self._wykonaj = wykonaj or self._pmset
        self._t, self._ciemne = -STAN_SNU_S, False
        self._zgloszone = False

    @staticmethod
    def _pmset() -> str:
        return subprocess.run(["/usr/bin/pmset", "-g", "systemstate"], capture_output=True, text=True,
                              timeout=3).stdout or ""

    def ciemne(self) -> bool:
        if self._system != "darwin":
            return False
        teraz = self._zegar()
        if teraz - self._t < STAN_SNU_S:
            return self._ciemne
        self._t = teraz
        try:
            wyjscie = self._wykonaj()
        except Exception:                       # brak pmset albo błąd: rutyny bez zmian
            wyjscie = ""
        linia = next((x for x in wyjscie.splitlines() if "Capabilities" in x), "")
        # ciemne wybudzenie (DarkWake) nie ma ani grafiki, ani dźwięku („CPU Network”); samo wygaszenie ekranu albo
        # Mac bez monitora zostawia dźwięk, więc rutyny wtedy ruszają (12.12 przegląd: brief stałby do wybudzenia ekranu)
        self._ciemne = bool(linia) and "Graphics" not in linia and "Audio" not in linia
        if self._ciemne and not self._zgloszone:
            logger.info("jarvo: Mac w ciemnym wybudzeniu (%s): rutyny czekają na pełne wybudzenie", linia.strip())
        self._zgloszone = self._ciemne
        return self._ciemne


STAN_SNU = StanSnu()


def rutyny_po_wybudzeniu(modul: Any = None, stan: StanSnu | None = None) -> bool:
    """Owija `cron.scheduler.get_due_jobs` (takt harmonogramu Hermesa szuka jej w module przy każdym takcie):
    w ciemnym wybudzeniu Maca zwraca pustą listę, rutyny zostają zaległe bez zmian w jobs.json. True = nałożono."""
    if (stan or STAN_SNU)._system != "darwin":
        return False
    if modul is None:
        try:
            from cron import scheduler as modul
        except Exception:
            return False
    oryg = getattr(modul, "get_due_jobs", None)
    if not callable(oryg) or getattr(oryg, ZNACZNIK_RUTYN, False):
        return False

    def _zalegle(*a: Any, **kw: Any) -> Any:
        if (stan or STAN_SNU).ciemne():
            return []
        return oryg(*a, **kw)

    setattr(_zalegle, ZNACZNIK_RUTYN, True)
    modul.get_due_jobs = _zalegle
    return True


def zarejestruj(ctx: Any) -> None:
    """Haki czuwania w menedżerze wtyczek Hermesa (jarvo-wiedza i jarvo-styl) i rutyny po pełnym wybudzeniu Maca."""
    for hak, funkcja in (("pre_api_request", przed_zapytaniem), ("post_api_request", po_zapytaniu),
                         ("api_request_error", po_zapytaniu)):
        ctx.register_hook(hak, funkcja)
    try:
        if rutyny_po_wybudzeniu():
            logger.info("jarvo: rutyny na Macu ruszają po pełnym wybudzeniu, nie w ciemnym wybudzeniu w tle")
    except Exception as e:                      # rutyny działają jak w Hermesie, gdy owinięcie się nie uda
        logger.debug("jarvo: rutyny po wybudzeniu nieaktywne: %s", e)
