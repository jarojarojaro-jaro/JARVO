"""Wtyczka pytest: pliki testów widzą Windows albo macOS, chociaż biegną na Linuksie (`scripts/testy.py szybko`).

    JARVO_UDAWANY_SYSTEM=windows python -m pytest -p udawany_system --collect-only tests

Udawanie dotyczy tylko kodu z tests/: `os.name`, `sys.platform`, `platform.system()`, moduły, których system nie ma
(fcntl, pwd…), i atrybuty `signal` i `os`, których Windows nie ma (SIGKILL, geteuid…). Biblioteka standardowa,
pytest i moduł natywny widzą prawdziwy system. Zebranie testów wykonuje cały kod modułów i parametry testów, więc
błąd, który na Windowsie przerywa cały bieg, wychodzi tu w kilka sekund. Znaczniki systemów (conftest) działają jak
na tym systemie; test bez znacznika, który w swoim ciele woła atrybut nieobecny na Windowsie, to też błąd.
"""
from __future__ import annotations

import builtins
import dis
import os
import platform
import signal
import sys
from functools import lru_cache
from pathlib import Path
from types import ModuleType

import pytest

_ramka = sys._getframe
TESTY = str(Path(__file__).resolve().parent) + os.sep
SYSTEM = os.environ.get("JARVO_UDAWANY_SYSTEM", "")
OPIS = {"windows": {"os": "nt", "sys": "win32", "platform": "Windows"},
        "macos": {"os": "posix", "sys": "darwin", "platform": "Darwin"}}
BEZ_MODULOW = {"windows": {"fcntl", "grp", "posix", "pty", "pwd", "readline", "resource", "syslog", "termios", "tty"},
               "macos": {"msvcrt", "winreg"}}
# signal: na Windowsie są tylko te (dokumentacja modułu signal); os: funkcje z dostępnością „Unix”, których używa się
# w testach
SYGNALY_WINDOWS = {"SIGABRT", "SIGFPE", "SIGILL", "SIGINT", "SIGSEGV", "SIGTERM", "SIG_DFL", "SIG_IGN"}
OS_BEZ_WINDOWS = {"chown", "chroot", "fork", "forkpty", "getegid", "geteuid", "getgid", "getgroups", "getpgid",
                  "getpgrp", "getsid", "getuid", "killpg", "lchown", "mkfifo", "mknod", "nice", "openpty", "setpgid",
                  "setsid", "statvfs", "sysconf", "ttyname", "uname", "wait3", "wait4", "O_NOFOLLOW", "WNOHANG",
                  "sched_getaffinity"}


def brak_na_windowsie(modul: str, nazwa: str) -> bool:
    if modul == "signal":
        return nazwa.startswith("SIG") and nazwa not in SYGNALY_WINDOWS or nazwa in ("alarm", "setitimer", "pause")
    return modul == "os" and nazwa in OS_BEZ_WINDOWS


def _z_testow(poziom: int = 2) -> bool:
    return _ramka(poziom).f_code.co_filename.startswith(TESTY)


class _Udawany(ModuleType):
    def __getattribute__(self, nazwa):
        modul = ModuleType.__getattribute__(self, "__name__")
        if _z_testow():
            if SYSTEM == "windows" and brak_na_windowsie(modul, nazwa):
                raise AttributeError(f"module {modul!r} has no attribute {nazwa!r} (na Windowsie)")
            if (modul, nazwa) in (("os", "name"), ("sys", "platform")):
                return OPIS[SYSTEM][modul]
            if (modul, nazwa) == ("platform", "system"):
                return lambda: OPIS[SYSTEM]["platform"]
        return ModuleType.__getattribute__(self, nazwa)


_import = builtins.__import__


def _import_systemu(nazwa, *a, **kw):
    if nazwa in BEZ_MODULOW[SYSTEM] and _z_testow():
        raise ModuleNotFoundError(f"No module named {nazwa!r} ({SYSTEM})", name=nazwa)
    return _import(nazwa, *a, **kw)


@lru_cache(maxsize=None)
def _wywolania(funkcja) -> frozenset[str]:
    """`signal.X` i `os.X` w ciele testu, których nie ma na Windowsie."""
    nazwy = set(funkcja.__code__.co_names)
    if not any(brak_na_windowsie(m, n) for m in nazwy & {"signal", "os"} for n in nazwy):
        return frozenset()
    wynik, poprzednia = set(), None
    for i in dis.get_instructions(funkcja):
        if i.opname in ("LOAD_ATTR", "LOAD_METHOD") and poprzednia in ("signal", "os") \
                and brak_na_windowsie(poprzednia, i.argval):
            wynik.add(f"{poprzednia}.{i.argval}")
        poprzednia = i.argval if i.opname in ("LOAD_GLOBAL", "LOAD_NAME", "LOAD_FAST", "LOAD_DEREF") else None
    return frozenset(wynik)


@pytest.hookimpl(trylast=True)
def pytest_collection_modifyitems(config, items):
    if SYSTEM != "windows":
        return
    zle = {}
    for item in items:
        funkcja = getattr(item, "function", None)
        if funkcja is None or any(True for _ in item.iter_markers("skip")):
            continue
        if any(m.args and m.args[0] is True for m in item.iter_markers("skipif")):
            continue
        for nazwa in _wywolania(funkcja):
            zle.setdefault(f"{item.location[0]}::{funkcja.__name__}: {nazwa}", None)
    if zle:
        raise pytest.UsageError("testy wołają to, czego Windows nie ma (znacznik posix_only albo getattr):\n  "
                                + "\n  ".join(zle))


if SYSTEM:
    if SYSTEM not in OPIS:
        raise SystemExit(f"JARVO_UDAWANY_SYSTEM: {SYSTEM!r}, są: {', '.join(OPIS)}")
    for _modul in (os, sys, signal, platform):
        _modul.__class__ = _Udawany
    builtins.__import__ = _import_systemu
