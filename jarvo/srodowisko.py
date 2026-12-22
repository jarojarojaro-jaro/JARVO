"""Środowisko procesów Jarva (docs/NATYWNIE.md, S11 i c1): jedno źródło zmiennych dla bramy, panelu, `jarvo chat`
i `jarvo doctor`. Re-eksport z modułu natywnego jarvo_rdzen; logika: rust/jarvo-logika-instalacji/src/srodowisko.rs, wiązanie z
Pythonem: rust/jarvo-py/src/srodowisko.rs, budowa modułu: rust/README.md.
"""
from . import chrome, przenosne  # noqa: F401
from .sciezki import Uklad, krotka_sciezka  # noqa: F401
from .jarvo_rdzen.srodowisko import (ENV_BUILDU, MODELE, NAZWY_PLIKU, OBCE, PLIK_COMMITU_HERMESA,  # noqa: F401
                                     POTRZEBNE_MIMO_NAZWY, PRZEDROSTKI_PLIKU, SEKRET, STALY_KOD, STALY_VENV,
                                     TESSDATA, WINDOWS, ZNACZNIKI_FLOTY, ZNACZNIK_HERMESA, _NAZWA_ZMIENNEJ, _OBCE,
                                     _POTRZEBNE, biezace, commit_hermesa, env_buildu, hermes_python, narzedzia,
                                     proces_floty, przechodzi, srodowisko, stala_sciezka, stala_wersji, stan_pm,
                                     stale_cele, uzgodnij_stale, wczytaj_json, zapisz)
