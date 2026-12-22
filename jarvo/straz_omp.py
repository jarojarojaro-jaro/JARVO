"""Straż sesji omp: jeden proces na sesję i koniec pliku sesji tam, gdzie skończył ostatni prawdziwy proces.
Re-eksport z modułu natywnego jarvo_rdzen; logika: rust/jarvo-narzedzia/src/straz_omp.rs, wiązanie z Pythonem:
rust/jarvo-py/src/straz_omp.rs, budowa modułu: rust/README.md.
"""
from .jarvo_rdzen.straz_omp import (TERMINALE, TYP_NAPRAWY, ZAMKNIJ_S, _APT, _CZAS, _ID_SESJI, _TYP, _WERSJA,  # noqa: F401
                                    _WPIS, _argumenty, _czytaj, _sciezka, _sesja_terminala, _start_systemu, _stat,
                                    _wersja, apt_pracuje, id_sesji, katalog_sesji, koniec, napraw, procesy,
                                    procesy_sesji, pts, sesja_z_argumentow, zamknij, zyje)
