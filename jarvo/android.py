"""Telefon testowy Twórcy aplikacji: `jarvo android status|on|off|ekran` (docs/NATYWNIE.md: N12, U04, U05, E13, F08).
Re-eksport z modułu natywnego jarvo_rdzen; logika: rust/jarvo-rdzen/src/android.rs, wiązanie z Pythonem:
rust/jarvo-py/src/android.rs, budowa modułu: rust/README.md. Moduł działa też sam:
`python -I -X utf8 jarvo/android.py status`.
"""
from __future__ import annotations

import argparse  # noqa: F401
import contextlib  # noqa: F401
import hashlib  # noqa: F401
import importlib.util  # noqa: F401
import json  # noqa: F401
import os
import re  # noqa: F401
import subprocess  # noqa: F401
import sys
import tempfile  # noqa: F401
import time  # noqa: F401
from datetime import datetime  # noqa: F401
from pathlib import Path  # noqa: F401

if __package__ in (None, ""):                         # `python jarvo/android.py`: pakiet jarvo z katalogu wyżej
    sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

from jarvo import przenosne, przy_uzyciu, sciezki, srodowisko  # noqa: E402, F401
from jarvo.sciezki import WINDOWS, Uklad  # noqa: E402, F401
from jarvo.srodowisko import proces_floty  # noqa: E402, F401
from jarvo.jarvo_rdzen.android import (ADRES, CO_ZMIENIAJA, CZAS_ADB, JAK_PODLACZYC, KLUCZE_ADB, KOD,  # noqa: E402, F401
                                       LICENCJA_URL, OCZEKUJE, PLATFORM_TOOLS, PODGLAD_HQ, PRZYWROCENIA,
                                       RADY, SCRCPY, SERIAL, STAN, STANY, ZNANE_HOSTY, _android_wersja,
                                       _bez_instalacji, _katalogi_adb, _odmowa_floty, _opis_urzadzenia, _sha,
                                       _teraz, _urzadzenie_floty, _w_korzeniu, _wynik, _zapewnij_adb, adb,
                                       dokoncz_slady, dodaj_polecenia, dom_adb, env_adb, katalog_adb,
                                       katalog_klucza, klucz_wlasciciela, lista_urzadzen, main, opis_stanu,
                                       plik_logu_adb, polecenie_ekran, polecenie_off, polecenie_on,
                                       polecenie_status, przywroc_zalegle, sprawdzenia, stan_androida,
                                       slady_po, slady_przed, scrcpy, tekst_licencji, uruchom_adb, uruchom_okno,
                                       urzadzenia, wersja_adb, wybierz, zalegle_przywrocenia, zapisz_stan,
                                       zgoda_na_licencje)

if __name__ == "__main__":
    sys.exit(main())
