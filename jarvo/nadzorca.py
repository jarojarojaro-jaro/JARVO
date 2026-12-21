"""Nadzorca procesów Jarva, polecenie `jarvo serwis` (docs/NATYWNIE.md: H04, H09, H22, c2, I10, N03): re-eksport
z modułu natywnego jarvo_rdzen. Logika: rust/jarvo-rdzen/src/nadzorca.rs, wiązanie z Pythonem:
rust/jarvo-py/src/nadzorca.rs, budowa modułu: rust/README.md.
"""
from __future__ import annotations

import subprocess  # noqa: F401
import sys

from . import przenosne, sprzatanie_kart, srodowisko  # noqa: F401
from .jarvo_rdzen.nadzorca import (KOD_POSTOJ, KOD_RESTART, KOMPUTER, LIMIT_STOPU_BRAMY, LIMIT_STOPU_KOMPUTERA,  # noqa: F401
                                   LIMIT_STOPU_LLAMA, LIMIT_STOPU_PANELU, LIMIT_STOPU_POMOCNIKA,
                                   LIMIT_STOPU_WEKTOROW, LLAMA, MODEL_WEKTOROW, POMOCNIK, PORT_PANELU,
                                   WATKI_WEKTOROW, WEKTORY, WERSJA_STANU, ZNACZNIK_ZATRZYMANIA, CZAS_ZATRZYMANIA,
                                   BladNadzorcy, Klient, Nadzorca, NadzorcaJuzDziala, NadzorcaNieDziala,
                                   NadzorcaZatrzymany, Usluga, _Dziennik, _Kanal, _Sluchacz, _Stan, _lagodnie,
                                   _nazwa_procesu, _odcisk, _odcisk_bsd, _odcisk_ps, _skrot, _zabij_pid,
                                   adres_kanalu, brama_gotowa, dzieci, http_gotowa, komputer_gotowy, main,
                                   oznacz_zatrzymanie, panel_gotowy, polacz, port_api_bramy, potok_bramy,
                                   stan_z_pliku, usluga_komputera, usluga_llama, usluga_pomocnika, usluga_wektorow,
                                   uslugi_jarva, wektory_gotowe, wlasciciel_portu, zapytaj_brame, zatrzymany,
                                   zdejmij_zatrzymanie, zrestartuj_brame)
from .sciezki import LINUX, MACOS, WINDOWS, BladUkladu, Uklad, uklad  # noqa: F401

if WINDOWS:
    from .jarvo_rdzen.nadzorca import _sid_uzytkownika  # noqa: F401

if __name__ == "__main__":
    sys.exit(main())
