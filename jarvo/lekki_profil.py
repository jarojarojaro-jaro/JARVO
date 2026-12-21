"""Lekki profil Jarva (`profiles/jarvo-lekki`) dla małych modeli lokalnych (odpowiedź w sekundach): re-eksport
z modułu natywnego jarvo_rdzen. Logika i opis: rust/jarvo-rdzen/src/lekki_profil.rs, wiązanie z Pythonem:
rust/jarvo-py/src/lekki_profil.rs, budowa modułu: rust/README.md.
"""
from __future__ import annotations

import json  # noqa: F401
import os  # noqa: F401
import re  # noqa: F401
import secrets  # noqa: F401
from pathlib import Path  # noqa: F401
from typing import Any  # noqa: F401

from . import przenosne  # noqa: F401
from .sciezki import Uklad  # noqa: F401
from .jarvo_rdzen.lekki_profil import (CZAS_LADOWANIA_WTYCZKI_S, MAKS_TOKENOW_ODPOWIEDZI, PROFIL, SOUL,  # noqa: F401
                                       WSKAZOWKA_PLATFORMY, WTYCZKA_STYLU, _KLUCZ_API_RE, _LOCAL_KEY_RE,
                                       _PROSTY_KLUCZ, _yaml_klucz, _yaml_linie, _yaml_skalar, _zapisz_jesli_inny,
                                       _zapewnij_env, katalog, konfig_dict, konfig_yaml, wpis_local_ai, zapewnij)


def __getattr__(name: str):
    if name == "local_ai":
        from . import local_ai
        return local_ai
    raise AttributeError(f"module {__name__!r} has no attribute {name!r}")
