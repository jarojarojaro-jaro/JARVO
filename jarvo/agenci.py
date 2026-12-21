"""Agenci właściciela: `jarvo agent nowy|lista|wdroz` i ta sama droga z panelu (Ustawienia › Zespół › Nowy agent,
hq/plugin/trasy_aplikacji.py) i z rozmowy z Jarvem (docs/FLEET.md „Agenci właściciela”). Re-eksport z modułu natywnego
jarvo_rdzen; logika: rust/jarvo-rdzen/src/agenci.rs, wiązanie z Pythonem: rust/jarvo-py/src/agenci.rs, budowa modułu:
rust/README.md.
"""
import json  # noqa: F401
import os  # noqa: F401
import re  # noqa: F401
import sys  # noqa: F401
import time  # noqa: F401
import unicodedata  # noqa: F401
from pathlib import Path  # noqa: F401
from typing import Callable  # noqa: F401

from . import przenosne, srodowisko  # noqa: F401
from .sciezki import Uklad  # noqa: F401
from .jarvo_rdzen.agenci import (INSTRUKCJA_MAKS, KATALOG, LOG, NAGLOWEK, NAZWA_MAKS, PROSBA, ROLA_MAKS, STAN,  # noqa: F401
                                 ZAREZERWOWANE, ZNACZNIK, CZEKAJ_MAKS_S, CZEKAJ_S, BladAgenta, _instrukcja,
                                 _jedna_linia, _zapisz_stan, dodaj_polecenia, katalog, lista, nowy, polecenie_lista,
                                 polecenie_nowy, polecenie_wdroz, prosba, slug, soul, stan, uruchom_w_tle, wdroz,
                                 wez_prosbe, zajete, zlec_wdrozenie, zloz)
