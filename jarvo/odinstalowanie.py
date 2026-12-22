"""Odinstalowanie Jarva natywnie: `jarvo uninstall [--all] [--yes] [--json]` (docs/NATYWNIE.md: N11, c4
„jarvo uninstall”, D08, T08, etap E13) i narzędzia wspólne z aktualizacją. Re-eksport z modułu natywnego jarvo_rdzen;
logika: rust/jarvo-logika-instalacji/src/odinstalowanie.rs, wiązanie z Pythonem: rust/jarvo-py/src/odinstalowanie.rs, budowa
modułu: rust/README.md.
"""
from __future__ import annotations

from .jarvo_rdzen.odinstalowanie import (CZAS_KONCA, CZAS_SPRZATANIA, KLUCZ_APLIKACJI, KLUCZ_RUNONCE,  # noqa: F401
                                         LINUX, MACOS, MAGAZYN_KLUCZA, NAZWA_APLIKACJI, TAK, WINDOWS,
                                         ZNACZNIKI_INSTALACJI, BladOdinstalowania, Proces, Zaplecze,
                                         _plik_polecenia_posix, _ps_napis, _python_w_korzeniu,
                                         _wpis_aplikacji, argv_sprzatania, env_podprocesu,
                                         inna_instalacja, klucz_github_jest, odinstaluj, polecenie,
                                         polecenie_runonce, procesy, procesy_jarva, przodkowie, pytaj,
                                         rada_klucza, rozmiar, sesja_procesu, skan_sladow, skrypt_sprzatania,
                                         stan_autostartu, stara_instalacja, strumien, uklad_instalacji,
                                         uruchom_odlaczony, usun_drzewo, usun_klucz_github, uzywaja,
                                         w_katalogu, zainstalowane, zakoncz, zawiera_sciezke, zly_korzen, zyje)
