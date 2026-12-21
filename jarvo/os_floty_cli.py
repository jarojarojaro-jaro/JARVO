"""`jarvo flota os`: oś zadań floty z `<dane>/jarvo/state/os-floty.db` (docs/HQ.md „Oś floty”), tylko do odczytu,
i `jarvo flota stop`. Re-eksport z modułu natywnego jarvo_rdzen; logika: rust/jarvo-rdzen/src/os_floty_cli.rs,
wiązanie z Pythonem: rust/jarvo-py/src/os_floty_cli.rs, budowa modułu: rust/README.md.
"""
import importlib.util  # noqa: F401
import json  # noqa: F401
import subprocess  # noqa: F401
import sys  # noqa: F401
import time  # noqa: F401
from pathlib import Path  # noqa: F401

from .sciezki import Uklad  # noqa: F401
from .jarvo_rdzen.os_floty_cli import (STANY, _REPO, _data, _godz, _os_floty, _srodowisko, _trafien,  # noqa: F401
                                       dodaj_polecenia, linia, odwolaj, plik_bazy, polecenie_flota, polecenie_stop,
                                       tekst_dnia, tekst_szukania, tekst_wpisu)
