"""Aktualizacja Jarva natywnie: `jarvo update` i pomocnik aktualizacji dla panelu (docs/NATYWNIE.md: N09, c4
„jarvo update”, S09, H16, D07, N15, I30, I40 „wersje obok siebie”). Re-eksport z modułu natywnego jarvo_rdzen;
logika: rust/jarvo-rdzen/src/aktualizacja.rs, wiązanie z Pythonem: rust/jarvo-py/src/aktualizacja.rs, budowa
modułu: rust/README.md.
"""
import contextlib  # noqa: F401
import ctypes  # noqa: F401
import gzip  # noqa: F401
import http.client  # noqa: F401
import json  # noqa: F401
import math  # noqa: F401
import os  # noqa: F401
import re  # noqa: F401
import shutil  # noqa: F401
import signal  # noqa: F401
import sqlite3  # noqa: F401
import stat  # noqa: F401
import subprocess  # noqa: F401
import sys  # noqa: F401
import tarfile  # noqa: F401
import threading  # noqa: F401
import time  # noqa: F401
import traceback  # noqa: F401
import urllib.error  # noqa: F401
import urllib.parse  # noqa: F401
import urllib.request  # noqa: F401
import zlib  # noqa: F401
from pathlib import Path  # noqa: F401
from typing import Callable  # noqa: F401

from . import agenci, instalator, manifest, pobieracz, przenosne, srodowisko, venvy, zmiany_hosta  # noqa: F401
from .instalator import Otoczenie  # noqa: F401
from .odinstalowanie import (MAGAZYN_KLUCZA, Proces, Zaplecze, env_podprocesu, rozmiar,  # noqa: F401
                             uklad_instalacji, usun_drzewo, uzywaja, zawiera_sciezke)
from .sciezki import LINUX, MACOS, WINDOWS, Uklad  # noqa: F401
from .jarvo_rdzen.aktualizacja import (API, CO_ILE_PROSBA, CO_ILE_PULS, CO_ILE_ROZGRZEWKA,  # noqa: F401
                                       CO_ILE_SPRAWDZAC, CO_ILE_STAN, CZEKAJ_NA_KARTY_S, CZAS_DOCTORA,
                                       CZAS_INSTALATORA, CZAS_RDZENIA, CZAS_ROZGRZEWKI, CZAS_STARTU,
                                       FAKE, KOD, KONIEC_PODAGENTA, LOG, LOG_PANELU, MAGAZYN, MAX_PLIKU,
                                       OGON, PLIK_KLUCZA, PLIK_REFU, PLIK_WERSJI, PRACA_SWIEZA_S,
                                       PROBY_ARCHIWUM, PROGRAMY_JARVA, PROSBA_PANELU, PRZEBIEGI_W_TOKU,
                                       PRZEBIEG_SWIEZY_S, REF_DOMYSLNY, REF_PRACY, REPO_GH, STAN, STAN_PANELU,
                                       ZAMEK, ZMIANY_NAJWYZEJ, BladAktualizacji, _Aktualizacja, _GRANICA,
                                       _NIE_CZYTAJ, _POMIN_KOPII, _REF, _RESZTKI, _SHA, _ZLE_ARCHIWUM,
                                       _bez_klucza, _bezpiecznie, _blad_http, _dobry_ref, _json_z, _katalogi_w,
                                       _linie_pliku,
                                       _klucz_dobry, _klucz_pracy, _liczba, _magazyn_polecenie, _magazyn_windows,
                                       _na_stderr, _otworz, _pisz, _pobierz_plik, _przez_stala, _sciezki_w,
                                       _spij, _stan_po_sprawdzeniu, _sygnaly_konca, _usun_prosbe, _w_uzyciu,
                                       _wez_prosbe, _wypisz, aktualizuj, argv_aktualizacji, argv_w_tle,
                                       czytaj_magazyn, do_sprzatniecia, instalator_rada, karty_w_toku,
                                       klucz_github, miejsca_odwolan, niewidoczne, nowe_zmiany, odwolania,
                                       odwolanie_do, opcje_instalacji, opis_liczby_zmian, plik_panelu,
                                       pobierz_kod, podagenci_w_toku, polecenie, pomocnik, praca_poza_panelem,
                                       pierwsze_sprawdzenie, programy_wersji, przerwana_aktualizacja,
                                       rada_odwolania, ref_kodu, regresje, sprzataj, sprawdz_dla_panelu,
                                       stare_archiwa, stare_node_floty, stan, stan_panelu, trwa, ustal_ref,
                                       uzgodnij_wynik,
                                       w_jednostce_jarva, wersja_kodu, wolno_czytac, wyprzedza,
                                       zapamietaj_ref, zapisz_panel, zapisz_stan, zdalna_wersja,
                                       zlec_aktualizacje)
