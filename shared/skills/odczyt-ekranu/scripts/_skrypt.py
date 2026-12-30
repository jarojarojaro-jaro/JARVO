"""Wspólne dla skryptów skilli `konwersja-plikow` i `odczyt-ekranu`: język właściciela i program z limitem czasu.

Ten sam plik leży w obu skillach, bo każdy działa sam (pilnuje tego tests/test_konwertuj_drzewo.py).

`uruchom` to subprocess.run z przechwyconym wyjściem, które po limicie albo przerwaniu kończy program razem ze
wszystkim, co on uruchomił: `soffice` to skrypt, a pracuje jego wnuk `soffice.bin`, więc samo zabicie dziecka zostawia
go w tle i czeka na jego wyjście bez końca. Program ma na POSIX własną grupę procesów (jak w jarvo/proces.py), więc
kończy się cała naraz i nie trzeba do tego spisu procesów komputera. Terminal agenta zatrzymuje grupę skryptu, a nie
programu, dlatego skrypt woła na początku `konczy_po_sygnale`.
"""
from __future__ import annotations

import contextlib
import functools
import os
import re
import signal
import subprocess
from pathlib import Path

WINDOWS = os.name == "nt"
# programy bez okna konsoli: skrypt bywa uruchamiany przez proces, który na Windows nie ma konsoli
BEZ_OKNA = getattr(subprocess, "CREATE_NO_WINDOW", 0) if WINDOWS else 0
CZAS_SPRZATANIA = 5.0           # s na zamknięcie wyjścia po zabiciu programu
_JEZYK = re.compile(r"^\s*-?\s*(?:Język|Language):\s*(?:angielski|english|en)\b", re.I | re.M)


# ---------------------------------------------------------------- język

def _profil_wlasciciela() -> Path | None:
    if skarbiec := os.environ.get("JARVO_KNOWLEDGE_DIR"):
        return Path(skarbiec) / "user" / "USER.md"
    if jarvo := os.environ.get("JARVO_DATA_DIR"):
        return Path(jarvo) / "knowledge" / "user" / "USER.md"
    if dom := os.environ.get("HERMES_HOME"):
        p = Path(dom)
        dane = p.parent.parent if p.parent.name == "profiles" else p
        return dane / "jarvo" / "knowledge" / "user" / "USER.md"
    return None


@functools.lru_cache(maxsize=1)
def _jezyk_profilu(profil: Path, _wersja: tuple) -> bool:
    with profil.open(encoding="utf-8", errors="replace") as plik:
        return bool(_JEZYK.search(plik.read(20000)))


def angielski() -> bool:
    """W długo działającym panelu kolejna konwersja widzi również zmianę języka lub profilu."""
    profil = _profil_wlasciciela()
    if profil is None:
        return False
    try:
        s = profil.stat()
        return _jezyk_profilu(profil, (s.st_ino, s.st_mtime_ns, s.st_ctime_ns, s.st_size))
    except OSError:
        return False


def dw(pl: str, en: str) -> str:
    return en if angielski() else pl


# ---------------------------------------------------------------- program z limitem czasu

def _zabij(p: subprocess.Popen) -> None:
    """Kończy program i wszystko, co uruchomił, także gdy on sam już się skończył, a potomek trzyma jego wyjście."""
    if WINDOWS:
        with contextlib.suppress(OSError, subprocess.SubprocessError):
            subprocess.run(["taskkill", "/T", "/F", "/PID", str(p.pid)], stdin=subprocess.DEVNULL, capture_output=True,
                           timeout=30, creationflags=BEZ_OKNA)
        p.kill()
        return
    with contextlib.suppress(ProcessLookupError, PermissionError):      # macOS przy samych zombie: EPERM
        os.killpg(p.pid, signal.SIGKILL)


def uruchom(cmd: list[str], timeout: float | None = None, input=None, **kw) -> subprocess.CompletedProcess:
    """Jak subprocess.run(capture_output=True): po limicie TimeoutExpired, ale bez programu i jego potomków w tle.
    Bez `input` program nie dostaje wejścia."""
    p = subprocess.Popen(cmd, stdin=subprocess.DEVNULL if input is None else subprocess.PIPE, stdout=subprocess.PIPE,
                         stderr=subprocess.PIPE, creationflags=BEZ_OKNA, start_new_session=not WINDOWS, **kw)
    try:
        wyjscie, bledy = p.communicate(input, timeout=timeout)
    except BaseException:                       # limit, Ctrl+C, SIGTERM (konczy_po_sygnale)
        _zabij(p)
        with contextlib.suppress(OSError, ValueError, subprocess.TimeoutExpired):
            p.communicate(timeout=CZAS_SPRZATANIA)
        raise
    return subprocess.CompletedProcess(cmd, p.returncode, wyjscie, bledy)


def konczy_po_sygnale() -> None:
    """SIGTERM i SIGHUP kończą skrypt wyjątkiem, więc działa sprzątanie: program w tle, pliki tymczasowe. Bez tego
    Python ginie od razu i zostawia oba."""
    def koniec(numer, _ramka):
        raise SystemExit(128 + numer)
    for nazwa in ("SIGTERM", "SIGHUP"):
        numer = getattr(signal, nazwa, None)
        if numer is not None and signal.getsignal(numer) is signal.SIG_DFL:
            signal.signal(numer, koniec)
