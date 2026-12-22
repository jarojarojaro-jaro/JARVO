"""Przenośne prymitywy dla Windows, macOS i Linuksa (docs/NATYWNIE.md, sekcja e, punkt 3): zapis atomowy, odczyt
z ponawianiem, zamek między procesami, ochrona dostępu, szukanie programu, flagi procesu w tle i stałe ścieżki.
Re-eksport z modułu natywnego jarvo_rdzen; logika: rust/jarvo-fundament/src/przenosne.rs, wiązanie z Pythonem:
rust/jarvo-py/src/przenosne.rs, budowa modułu: rust/README.md.
"""
from .jarvo_rdzen.przenosne import (WINDOWS, Zamek, _usun_dowiazanie, cel_dowiazania, chron, czytaj_tekst,  # noqa: F401
                                    flagi_tla, jest_dowiazaniem, program, ustaw_dowiazanie, zapisz_atomowo)
