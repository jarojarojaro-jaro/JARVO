"""Modele z manifestu do `<dane>/jarvo/models` (docs/NATYWNIE.md: V02, V03, V07, V10, D06, I39; c3 krok 8): re-eksport
z modułu natywnego jarvo_rdzen. Logika: rust/jarvo-logika-instalacji/src/modele.rs, wiązanie z Pythonem:
rust/jarvo-py/src/modele.rs, budowa modułu: rust/README.md.
"""
from .jarvo_rdzen.modele import (ZNACZNIK, ZRODLO, ZMIENNE, BladModelu, do_instalacji, gotowy, katalog,  # noqa: F401
                                 opis as _opis, wpis_spisu, zainstaluj)
