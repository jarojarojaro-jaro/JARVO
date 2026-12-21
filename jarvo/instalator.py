"""Instalator Jarva natywnie: `jarvo instaluj` po bootstrapie (docs/NATYWNIE.md, c3, c1, c4, N01, L01–L03, H05,
S01, S11, F12; etapy E3 i E4): re-eksport z modułu natywnego jarvo_rdzen. Logika i opis:
rust/jarvo-rdzen/src/instalator.rs, wiązanie z Pythonem: rust/jarvo-py/src/instalator.rs, budowa modułu:
rust/README.md.
"""
from __future__ import annotations

import contextlib  # noqa: F401
import importlib  # noqa: F401
import dataclasses  # noqa: F401
import http  # noqa: F401
import inspect  # noqa: F401
import json  # noqa: F401
import os  # noqa: F401
import re  # noqa: F401
import secrets  # noqa: F401
import shlex  # noqa: F401
import shutil  # noqa: F401
import socket  # noqa: F401
import stat  # noqa: F401
import subprocess  # noqa: F401
import sys  # noqa: F401
import time  # noqa: F401
import traceback  # noqa: F401
import urllib  # noqa: F401
from dataclasses import dataclass, field  # noqa: F401
from pathlib import Path  # noqa: F401
from typing import Any, Callable  # noqa: F401

from . import chrome, manifest, pobieracz, przenosne, sciezki, srodowisko  # noqa: F401
from .sciezki import MACOS, WINDOWS, Uklad  # noqa: F401
from .jarvo_rdzen.instalator import (  # noqa: F401
    APP, BEZ_UPRAWNIEN, BladInstalacji, BrakMiejsca, CZAS_NADZORCY, CZAS_PANELU, CZAS_STOPU, CZAS_TUR, CZESCI,
    DyskBezOchrony, FILE_PERSISTENT_ACLS, FLOTA_MB, GB, HERMES_MB, KATALOGI_HYPERFRAMES, LOG_STARTU, LOKALNE_FS,
    MAKS_LOGU_STARTU, MACOS_FS, MB, MECHANIZMY_STARTU, MIN_WOLNEGO_GB, NODE_FLOTY_MB, OPISY, ODSWIEZ_PATH_PS,
    Otoczenie, PATH_RC, PIERWSZE, PORTY_USTAWIEN, PORT_API, PORT_PANELU, PROG_SPRZATANIA, PRZYKLAD_KORZENIA,
    Potrzeba, Profil, ROZPAKOWANIE, SCIEZKA_PANELU, SEKCJE_CZESCI, SWIEZE_S, SYSTEM, USTAWIENIA, WINDOWS_FS,
    WSZYSTKIE_DODATKI, W_KORZENIU, Wolumin, ZALECANE_WOLNE_GB, ZAPAS, ZAPAS_MB, ZATRZYMANIE, ZMIENNA_DODATKOW,
    ZMIENNA_LEKKA, ZNACZNIK, _Instalacja, _LINIA_ENV, _MOUNT_MACOS, _TYPY_NAPEDU, _bez_ucieczek, _do_instalacji,
    _dyski_windows, _funkcja_nadzorcy, _gdzie_indziej, _json, _katalog_biezacy, _kernel32, _klucz, _nadzorca_zyje,
    _pasek, _sluchacz_proc, _tekst_pliku, _tesseract_w_kodzie, _uruchom, _w_korzeniu, _woluminy, _zapisz_jesli_inne,
    adres_panelu, aktywne_tury, argumenty_korzenia, bez_ochrony, bezwzgledny, bilans_dyskow, bledy_autostartu,
    braki_dodatkow, czekaj_na_panel, czekaj_na_tury, czytaj_env, dysk, dyski_lokalne, env_floty, gb, head_gita,
    inne_dyski, instaluj, istniejacy, jest_lekka, katalog_aliasow, katalog_aplikacji, kiedy_dziala_path,
    klucz_api_dobry, klucze_czesci, komunikat_braku_miejsca, komunikat_dysku_bez_ochrony, korzen_domyslny,
    korzen_nieosobny, korzen_polecenia, kto_slucha, lista_dodatkow, miejsce_przy_uzyciu, modul, modul_kodu,
    modul_node_floty, narzedzia_instalacji, obca_instalacja, opis_obcego_portu, opis_zajetego, oznacz_zatrzymanie,
    plik_rc, polecany, polecenie_instalacji, polecenie_jarva, port_api, port_panelu, port_poprawny, port_zajety,
    potrzebne_miejsce, profil_instalacji, program_bezwzgledny, przytnij_log, punkt_dysku, python_jarva,
    rada_autostartu, rozmiar_katalogu, rozpakowane, sluchacz, sprawdz_miejsce, sprzatnij_pobrane, stan_autostartu,
    stan_panelu, stan_serwisu, systemowy, ten_sam_katalog, tresc_jarvo_cmd, tresc_jarvo_sh, uruchom_serwis,
    uruchom_w_tle, usluga_nadzorcy, ustaw_w_env, ustawienia, usun_drzewo, usun_zawartosc, wartosc_ustawienia,
    wersja_aplikacji, wolne_miejsce, wolumin, wolumin_posix, wolumin_windows, woluminy_linux, woluminy_macos,
    wywolaj, wypisz, zajete_miejsce, zapytaj_http, zatrzymaj_serwis, zatrzymanie, zdejmij_zatrzymanie,
)
