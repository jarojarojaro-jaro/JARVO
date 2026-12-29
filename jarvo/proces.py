"""Programy uruchamiane przez instalację, aktualizację i wdrożenie floty: wyjście na bieżąco, limit czasu i koniec
całego drzewa procesów (docs/INSTALER.md „Przerwanie i limity”).

- `strumien`: program z wyjściem linia po linii, `przechwyc`: program z wyjściem w całości. Obie funkcje kończą się po
  limicie (`LimitCzasu`), a program, który zostawił w tle proces z odziedziczonym wyjściem, nie wiesza wołającego.
- Każdy program ma na POSIX własną grupę procesów. Koniec (Ctrl+C, SIGTERM, SIGHUP, limit) to SIGTERM dla grupy, chwila
  na posprzątanie i SIGKILL. Program, który sam uruchamia dalsze (instalator, a w nim build i Hermes), kończy je po
  swoim SIGTERM; dostaje na to mniej czasu, niż mu dano (zmienna BUDZET), więc zdąży przed SIGKILL od góry. Windows:
  `taskkill /T /F`.
- Sygnał, który przychodzi, gdy program właśnie startuje, czeka, aż program da się zatrzymać (`_Odlozone`): inaczej
  wołający by się skończył, a program pracował dalej bez nadzoru.
- `sygnaly_konca`: SIGTERM, SIGHUP i Ctrl+Break kończą blok tak jak Ctrl+C (KeyboardInterrupt), więc działa sprzątanie.
  Zignorowany SIGHUP (nohup) zostaje zignorowany.

Czekanie nie budzi procesora częściej niż kilka razy na sekundę.
"""
from __future__ import annotations

import contextlib
import os
import queue
import signal
import subprocess
import threading
import time
from pathlib import Path
from typing import Callable, Iterator

WINDOWS = os.name == "nt"
CZAS_KONCA = 4.0            # s od SIGTERM do SIGKILL
BUDZET = "JARVO_CZAS_KONCA"  # ile s na koniec ma program uruchomiony przez inny program Jarva
CZESC_DLA_DZIECKA = 0.4
RESZTKI_S = 2.0             # program skończył, a jego proces w tle trzyma wyjście: tyle jeszcze czytamy
TAKT = 1.0


def _budzet() -> float:
    """Czas na koniec od programu nad nami; zmienna znika z otoczenia, żeby nie przeszła do usług."""
    try:
        return min(max(float(os.environ.pop(BUDZET, "") or CZAS_KONCA), 0.1), CZAS_KONCA)
    except ValueError:
        return CZAS_KONCA


_moj_budzet = _budzet()
_po_sygnale = False


class LimitCzasu(TimeoutError):
    """Program nie skończył w limicie i został zatrzymany razem z potomkami."""

    def __init__(self, program: str, sekundy: float):
        super().__init__(f"{program}: brak końca po {opis_czasu(sekundy)}")
        self.program, self.sekundy = program, sekundy


def opis_czasu(sekundy: float) -> str:
    return f"{int(sekundy // 60)} min" if sekundy >= 120 and sekundy % 60 == 0 else f"{sekundy:g} s"


# ---------------------------------------------------------------- sygnały

def _glowny_watek() -> bool:
    return threading.current_thread() is threading.main_thread()


def _sygnaly(*nazwy: str) -> list[int]:
    return [getattr(signal, n) for n in nazwy if hasattr(signal, n)]


def _przerwij(_numer, _ramka) -> None:
    global _po_sygnale
    _po_sygnale = True
    raise KeyboardInterrupt


@contextlib.contextmanager
def sygnaly_konca() -> Iterator[None]:
    """SIGTERM, SIGHUP (zamknięte okno) i Ctrl+Break w tym bloku działają jak Ctrl+C. Obsługę ustawioną wyżej
    i sygnał zignorowany zostawia; poza głównym wątkiem nic nie robi (Python obsługuje sygnały tylko w nim)."""
    stare = []
    try:
        if _glowny_watek():
            for numer in _sygnaly("SIGTERM", "SIGHUP", "SIGBREAK"):
                if signal.getsignal(numer) is signal.SIG_DFL:
                    stare.append(numer)
                    signal.signal(numer, _przerwij)
        yield
    finally:
        for numer in stare:
            signal.signal(numer, signal.SIG_DFL)


class _Odlozone:
    """Sygnały końca między `wlacz` i `oddaj` tylko się zapisują; `oddaj` przywraca obsługę i oddaje zapisany."""

    def __init__(self) -> None:
        self._stare: dict[int, object] = {}
        self._sygnal: int | None = None

    def _zapisz(self, numer, _ramka) -> None:
        self._sygnal = numer

    def wlacz(self) -> "_Odlozone":
        if not _glowny_watek():
            return self
        try:
            for numer in _sygnaly("SIGINT", "SIGTERM", "SIGHUP", "SIGBREAK"):
                obecna = signal.getsignal(numer)
                if obecna not in (None, signal.SIG_IGN):
                    self._stare[numer] = obecna
                    signal.signal(numer, self._zapisz)
        except BaseException:
            self.zdejmij()
            raise
        return self

    def zdejmij(self) -> None:
        while self._stare:
            numer, obsluga = self._stare.popitem()
            signal.signal(numer, obsluga)

    def oddaj(self) -> None:
        stare = dict(self._stare)
        self.zdejmij()
        numer, self._sygnal = self._sygnal, None
        if numer is None:
            return
        obsluga = stare.get(numer)
        if callable(obsluga):
            obsluga(numer, None)
        else:
            signal.raise_signal(numer)


# ---------------------------------------------------------------- start i koniec programu

def ma_konsole() -> bool:
    """Czy ten proces ma konsolę (Windows): pythonw i procesy w tle bez okna jej nie mają."""
    if not WINDOWS:
        return False
    try:
        import ctypes
        return bool(ctypes.windll.kernel32.GetConsoleWindow())
    except (AttributeError, OSError):
        return False


def uruchomienie() -> dict:
    """Argumenty Popen: na Windows CREATE_NO_WINDOW tylko bez własnej konsoli (inaczej mignęłoby okno, a z konsolą
    Ctrl+C dociera też do programu); na POSIX nowa sesja, żeby zatrzymać całą grupę procesów (`zakoncz`)."""
    if WINDOWS:
        return {"creationflags": 0 if ma_konsole() else subprocess.CREATE_NO_WINDOW}
    return {"start_new_session": True}


_ZADANIE_LIMITY = 9                      # JobObjectExtendedLimitInformation
_ZADANIE_WYJSCIE = 0x800                 # JOB_OBJECT_LIMIT_BREAKAWAY_OK: serwis Jarva startuje poza zadaniem


def _zadanie(proc: subprocess.Popen) -> int | None:
    """Windows: program zaraz po starcie w nowym Job Object, żeby `zakoncz` znalazł potomków także wtedy, gdy sam
    program już się skończył (taskkill /T idzie tylko od żywego rodzica). None = system odmówił. Zamknięcie uchwytu
    niczego nie zabija: to, co program celowo zostawił w tle, działa dalej."""
    if not WINDOWS:
        return None
    import ctypes
    from ctypes import wintypes
    k = ctypes.WinDLL("kernel32", use_last_error=True)
    k.CreateJobObjectW.restype = wintypes.HANDLE
    k.CreateJobObjectW.argtypes = (ctypes.c_void_p, wintypes.LPCWSTR)
    uchwyt = k.CreateJobObjectW(None, None)
    if not uchwyt:
        return None
    # JOBOBJECT_EXTENDED_LIMIT_INFORMATION: LimitFlags leży za dwoma polami int64, reszta to zera
    limity = (ctypes.c_byte * (144 if ctypes.sizeof(ctypes.c_void_p) == 8 else 112))()
    wintypes.DWORD.from_buffer(limity, 16).value = _ZADANIE_WYJSCIE
    if (k.SetInformationJobObject(wintypes.HANDLE(uchwyt), _ZADANIE_LIMITY, limity, ctypes.sizeof(limity))
            and k.AssignProcessToJobObject(wintypes.HANDLE(uchwyt), wintypes.HANDLE(int(proc._handle)))):
        return uchwyt
    k.CloseHandle(wintypes.HANDLE(uchwyt))
    return None


def _zamknij_zadanie(uchwyt: int | None, zabij: bool) -> None:
    if uchwyt is None:
        return
    import ctypes
    from ctypes import wintypes
    k = ctypes.WinDLL("kernel32", use_last_error=True)
    if zabij:
        k.TerminateJobObject(wintypes.HANDLE(uchwyt), 1)
    k.CloseHandle(wintypes.HANDLE(uchwyt))


def _env_dziecka(env: dict | None) -> dict:
    return {**(os.environ if env is None else env), BUDZET: f"{_moj_budzet * CZESC_DLA_DZIECKA:.3f}"}


def _sygnal_grupy(grupa: int, numer: int) -> bool:
    try:
        os.killpg(grupa, numer)
        return True
    except OSError:                     # nie ma już grupy; macOS przy samym zombie: EPERM
        return False


def zakoncz(proc: subprocess.Popen) -> None:
    """Zatrzymuje program z `uruchomienie()` razem z potomkami. Ctrl+C w tym czasie nie przerywa zatrzymania (zostawiłoby
    program, który nie słucha SIGTERM), tylko działa zaraz po nim. Limit liczy zegar, nie liczba drzemek."""
    odlozone = _Odlozone().wlacz()
    try:
        if WINDOWS:
            taskkill = Path(os.environ.get("SystemRoot") or r"C:\Windows") / "System32" / "taskkill.exe"
            if proc.poll() is None:
                with contextlib.suppress(OSError, subprocess.SubprocessError):
                    subprocess.run([str(taskkill), "/PID", str(proc.pid), "/T", "/F"], stdin=subprocess.DEVNULL,
                                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=60,
                                   creationflags=subprocess.CREATE_NO_WINDOW)
        else:
            start = time.monotonic()
            limit = _moj_budzet if _po_sygnale else CZAS_KONCA
            zyje = _sygnal_grupy(proc.pid, signal.SIGTERM)
            lider = True
            while zyje and time.monotonic() - start < limit:
                time.sleep(0.02)
                if lider and proc.poll() is not None:
                    lider = False               # reszta grupy bez lidera: tyle, ile trzeba na obsługę sygnału
                    limit = min(limit, time.monotonic() - start + 0.5)
                zyje = _sygnal_grupy(proc.pid, 0)
            _sygnal_grupy(proc.pid, signal.SIGKILL)
        with contextlib.suppress(OSError):
            if proc.poll() is None:
                proc.kill()
        with contextlib.suppress(subprocess.SubprocessError):
            proc.wait(timeout=15)
    finally:
        odlozone.oddaj()


@contextlib.contextmanager
def _program(argv: list, *, cwd, env, **potoki) -> Iterator[subprocess.Popen]:
    """Uruchomiony program; wyjątek w bloku (także Ctrl+C z chwili startu) zatrzymuje go z potomkami."""
    with sygnaly_konca():
        odlozone, zadanie = _Odlozone().wlacz(), None
        try:
            proc = subprocess.Popen([str(a) for a in argv], cwd=str(cwd) if cwd else None, env=_env_dziecka(env),
                                    stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, **uruchomienie(), **potoki)
        except BaseException:
            odlozone.oddaj()
            raise
        zabij = True
        try:
            try:
                zadanie = _zadanie(proc)
            finally:
                odlozone.oddaj()
            yield proc
            zabij = False
        except BaseException:
            zakoncz(proc)
            raise
        finally:
            _zamknij_zadanie(zadanie, zabij)


def _nazwa(argv: list) -> str:
    return Path(str(argv[0])).name


def _czekaj(proc: subprocess.Popen, argv: list, start: float, limit: float | None) -> int:
    try:
        return proc.wait(None if limit is None else max(start + limit - time.monotonic(), 0.01))
    except subprocess.TimeoutExpired:
        raise LimitCzasu(_nazwa(argv), limit) from None


def strumien(argv: list, na_linie: Callable[[str], None], *, cwd=None, env: dict | None = None,
             limit: float | None = None, cisza: float | None = None,
             na_cisze: Callable[[int], None] | None = None) -> int:
    """Program bez wejścia; każda linia stdout i stderr (bez końca linii, także kończona samym `\\r`, jak paski postępu)
    idzie do `na_linie`, a po `cisza` sekundach bez wyjścia `na_cisze(sekundy od startu)`. Zwraca kod wyjścia. Po
    `limit` sekundach LimitCzasu. Program, którego nie da się uruchomić: OSError."""
    start = ostatnia = time.monotonic()
    with _program(argv, cwd=cwd, env=env, stderr=subprocess.STDOUT, text=True, encoding="utf-8",
                  errors="replace") as proc:
        linie: queue.SimpleQueue = queue.SimpleQueue()
        odbieraj = True

        def czytaj() -> None:
            with contextlib.suppress(OSError, ValueError), proc.stdout:
                for linia in proc.stdout:
                    if odbieraj:
                        linie.put(linia.rstrip("\n"))
            linie.put(None)

        threading.Thread(target=czytaj, daemon=True).start()
        koniec = start + limit if limit is not None else float("inf")
        kontrola = min(start + TAKT, koniec)
        resztki = None
        try:
            while True:
                teraz = time.monotonic()
                # Potomek może pisać bez przerwy. Sprawdzaj lidera według zegara, nie tylko przy pustej kolejce.
                if resztki is None and teraz >= kontrola:
                    if proc.poll() is not None:
                        resztki = teraz + RESZTKI_S
                    elif teraz >= koniec:
                        raise LimitCzasu(_nazwa(argv), limit)
                    else:
                        kontrola = min(teraz + TAKT, koniec)
                if resztki is not None:
                    if teraz >= resztki and odbieraj:
                        # Powolny odbiorca nadal ma dostać linie zapisane przed końcem programu.
                        # Znacznik ogranicza odczyt nawet wtedy, gdy potomek wciąż pisze.
                        odbieraj = False
                        linie.put(None)
                    do = resztki
                else:
                    do = kontrola
                    if cisza is not None and na_cisze is not None:
                        if teraz - ostatnia >= cisza:
                            ostatnia = teraz
                            na_cisze(int(teraz - start))
                        do = min(do, ostatnia + cisza)
                try:
                    linia = linie.get(timeout=max(do - teraz, 0.01))
                except queue.Empty:
                    continue
                if linia is None:
                    break
                ostatnia = time.monotonic()
                na_linie(linia)
            return _czekaj(proc, argv, start, limit)
        finally:
            odbieraj = False  # usługa w tle może nadal pisać, ale po powrocie nikt już nie odbiera kolejki


def przechwyc(argv: list, *, cwd=None, env: dict | None = None, limit: float) -> subprocess.CompletedProcess:
    """Program bez wejścia z przechwyconym stdout i stderr (tekst UTF-8). Po `limit` sekundach LimitCzasu; program,
    którego nie da się uruchomić: OSError."""
    start = time.monotonic()
    with _program(argv, cwd=cwd, env=env, stderr=subprocess.PIPE) as proc:
        kawalki: dict[str, list[bytes]] = {"stdout": [], "stderr": []}

        def czytaj(nazwa: str) -> None:
            potok = getattr(proc, nazwa)
            with contextlib.suppress(OSError, ValueError), potok:
                while kawalek := potok.read1(1 << 16):
                    if (bufor := kawalki.get(nazwa)) is not None:
                        bufor.append(kawalek)
                        del bufor

        watki = [threading.Thread(target=czytaj, args=(n,), daemon=True) for n in kawalki]
        for w in watki:
            w.start()
        try:
            kod = _czekaj(proc, argv, start, limit)
            koniec = time.monotonic() + RESZTKI_S
            for w in watki:
                w.join(max(koniec - time.monotonic(), 0.0))
            tekst = {n: b"".join(k).decode("utf-8", "replace").replace("\r\n", "\n") for n, k in kawalki.items()}
        finally:
            kawalki.clear()
    return subprocess.CompletedProcess([str(a) for a in argv], kod, tekst["stdout"], tekst["stderr"])
