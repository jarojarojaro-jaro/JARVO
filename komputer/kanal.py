"""Kanały usługi Komputera Jarva natywnie (docs/NATYWNIE.md J03, J09): MCP sterownika (`cua`) i sterowanie (`ster`).
Re-eksport z modułu natywnego jarvo_rdzen; logika: rust/jarvo-logika-komputera/src/komputer_kanal.rs, wiązanie z Pythonem:
rust/jarvo-py/src/komputer_kanal.rs, budowa modułu: rust/README.md.
"""
from jarvo.jarvo_rdzen.komputer_kanal import (BUFOR, MAKS_GNIAZDA, WINDOWS, BladKanalu, Serwer,  # noqa: F401
                                              _przygotuj_katalog_gniazda, adres, czytaj_wiersz, katalog_stanu,
                                              pid_klienta, pid_uslugi, polacz, skrot, zapytaj)

if WINDOWS:
    from jarvo.jarvo_rdzen.komputer_kanal import (_BLAD_POTOKU, _NIEWAZNY, _UchwytPotoku,  # noqa: F401
                                                  sid_uzytkownika)
