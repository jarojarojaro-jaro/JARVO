"""Flota natywnie: build profili i instalacja floty w układzie instalacji (docs/NATYWNIE.md: S05, S06, S07, E4):
re-eksport z modułu natywnego jarvo_rdzen. Logika i opis: rust/jarvo-rdzen/src/flota.rs, wiązanie z Pythonem:
rust/jarvo-py/src/flota.rs, budowa modułu: rust/README.md.
"""
from __future__ import annotations

import json  # noqa: F401
import re  # noqa: F401
import shutil  # noqa: F401
import subprocess  # noqa: F401
import threading  # noqa: F401
import time  # noqa: F401
from collections import deque  # noqa: F401
from pathlib import Path  # noqa: F401
from typing import Callable  # noqa: F401

from . import przenosne, sciezki, srodowisko  # noqa: F401
from .sciezki import WINDOWS, Uklad  # noqa: F401
from .jarvo_rdzen.flota import (AGENCI_ENV, APP, CISZA, CZAS_BUILDU, CZAS_INSTALACJI, CZAS_PULL,  # noqa: F401
                                KLUCZE_WSZYSTKICH, MODELE_Z_OBRAZEM, NAKLADKA_ENV, OPCJA_BEZ_ZRODLA,
                                OPCJA_SYSTEMU, OPCJA_UKLADU, OPCJE_BUILDU, ORKIESTRATOR, USTAWIENIA_PROFILI,
                                ZNACZNIK_PANELU, BladFloty, _ANSI, _FLAGI, _OPCJA, _SLOWO, _env, _strumien,
                                agenci_buildu, argv_buildu, argv_instalacji, katalog_kodu, kod_floty, nakladka_floty,
                                opcje_buildu, pierwsza_instalacja, plik_powloki, potwierdz_restart_panelu,
                                przygotuj_powloki, python_floty, python_hermesa, system, ustawienia_profili,
                                uslugi_do_restartu, wartosci_tokenow, zainstaluj_flote)
