"""Odinstalowanie Jarva natywnie: `jarvo uninstall [--all] [--yes] [--json]` (docs/NATYWNIE.md: N11, c4
„jarvo uninstall”, D08, T08, etap E13) i narzędzia wspólne z aktualizacją. Re-eksport z modułu natywnego jarvo_rdzen;
logika: rust/jarvo-rdzen/src/odinstalowanie.rs, wiązanie z Pythonem: rust/jarvo-py/src/odinstalowanie.rs, budowa
modułu: rust/README.md.
"""
from __future__ import annotations

import contextlib  # noqa: F401
import hashlib  # noqa: F401
import json  # noqa: F401
import os  # noqa: F401
import re  # noqa: F401
import shutil  # noqa: F401
import signal  # noqa: F401
import stat  # noqa: F401
import subprocess  # noqa: F401
import sys  # noqa: F401
import threading  # noqa: F401
import time  # noqa: F401
from dataclasses import dataclass, field  # noqa: F401
from pathlib import Path  # noqa: F401
from typing import Any, Callable  # noqa: F401

from . import instalator, sciezki, zmiany_hosta  # noqa: F401
from .instalator import Otoczenie  # noqa: F401
from .sciezki import LINUX, MACOS, WINDOWS, Uklad  # noqa: F401
from .jarvo_rdzen.odinstalowanie import (CZAS_KONCA, CZAS_SPRZATANIA, KLUCZ_APLIKACJI, KLUCZ_RUNONCE,  # noqa: F401
                                         MAGAZYN_KLUCZA, NAZWA_APLIKACJI, TAK, ZNACZNIKI_INSTALACJI,
                                         BladOdinstalowania, Proces, Zaplecze, _APOSTROFY, _CUDZYSLOW,
                                         _FLAGA_LINKU, _Odinstalowanie, _cred_windows, _dluga, _klucz,
                                         _krotka, _magazyn_posix, _na_stderr, _plik_polecenia_posix, _postaci,
                                         _ps_napis, _python_w_korzeniu, _tak, _terminal, _usun_wpis_aplikacji,
                                         _wpis_aplikacji, _wypisz, argv_sprzatania, env_podprocesu,
                                         inna_instalacja, klucz_github_jest, odinstaluj, polecenie,
                                         polecenie_runonce, procesy, procesy_jarva, przodkowie, pytaj,
                                         rada_klucza, rozmiar, sesja_procesu, skan_sladow, skrypt_sprzatania,
                                         stan_autostartu, stara_instalacja, strumien, uklad_instalacji,
                                         uruchom_odlaczony, usun_drzewo, usun_klucz_github, uzywaja,
                                         w_katalogu, zainstalowane, zakoncz, zawiera_sciezke, zly_korzen, zyje)
