"""Nadzorca procesów Jarva, polecenie `jarvo serwis` (docs/NATYWNIE.md: H04, H09, H22, c2, I10, N03): re-eksport
z modułu natywnego jarvo_rdzen. Logika: rust/jarvo-rdzen/src/nadzorca.rs, wiązanie z Pythonem:
rust/jarvo-py/src/nadzorca.rs, budowa modułu: rust/README.md.
"""
from __future__ import annotations

import sys  # noqa: F401

from .jarvo_rdzen.nadzorca import (KOD_POSTOJ, KOD_RESTART, KOMPUTER, LIMIT_STOPU_BRAMY, LIMIT_STOPU_KOMPUTERA,  # noqa: F401
                                   LIMIT_STOPU_LLAMA, LIMIT_STOPU_PANELU, LIMIT_STOPU_POMOCNIKA,
                                   LIMIT_STOPU_WEKTOROW, LLAMA, MODEL_WEKTOROW, POMOCNIK, PORT_PANELU,
                                   WATKI_WEKTOROW, WEKTORY, WERSJA_STANU, ZNACZNIK_ZATRZYMANIA, CZAS_ZATRZYMANIA,
                                   LINUX, MACOS, WINDOWS, BladNadzorcy, BladUkladu, Callable, Klient, Nadzorca,
                                   NadzorcaJuzDziala, NadzorcaNieDziala, NadzorcaZatrzymany, Path, Uklad, Usluga,
                                   _CREATE_BREAKAWAY_FROM_JOB, _CREATE_NEW_PROCESS_GROUP, _CREATE_NO_WINDOW,
                                   _Dziennik, _Kanal, _KOD_CTRL_BREAK, _LIMIT_ROZMOWY, _MAKS_GNIAZDA,
                                   _MAKS_WIADOMOSCI, _SEKRETY, _Sluchacz, _Stan, _TAKT_KANALU, _argv_hermesa,
                                   _bez_sekretow, _komunikat_juz_dziala, _komunikat_zatrzymany, _kod_tekst,
                                   _lagodnie, _nazwa_procesu, _odcisk, _odcisk_bsd, _odcisk_ps, _opis_wlasciciela,
                                   _powod_bramy, _port_panelu, _skrot, _ta_sama_sciezka, _zabij_pid, _iso,
                                   adres_kanalu, argparse, brama_gotowa, connection, dataclass, datetime, dzieci,
                                   hashlib, http, http_gotowa, json, komputer_gotowy, main, os,
                                   oznacz_zatrzymanie, panel_gotowy, partial,
                                   polacz, port_api_bramy, potok_bramy, przenosne, queue, re, secrets, shutil,
                                   signal, socket, sprzatanie_kart, srodowisko, stan_z_pliku, stat, struct,
                                   subprocess, threading, tempfile, time, timezone, urllib, usluga_komputera,
                                   usluga_llama, usluga_pomocnika, usluga_wektorow, uslugi_jarva, uklad,
                                   wektory_gotowe, wlasciciel_portu, zatrzymany, zapytaj_brame,
                                   zdejmij_zatrzymanie, zrestartuj_brame)

try:  # Windows: ctypes, msvcrt i wintypes tylko tam
    from .jarvo_rdzen.nadzorca import ctypes, msvcrt, wintypes  # noqa: F401
except ImportError:
    pass

if __name__ == "__main__":
    sys.exit(main())
