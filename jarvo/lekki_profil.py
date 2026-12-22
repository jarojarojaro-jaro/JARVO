"""Lekki profil Jarva (`profiles/jarvo-lekki`) dla małych modeli lokalnych (odpowiedź w sekundach): re-eksport
z modułu natywnego jarvo_rdzen. Logika i opis: rust/jarvo-logika-instalacji/src/lekki_profil.rs, wiązanie z Pythonem:
rust/jarvo-py/src/lekki_profil.rs, budowa modułu: rust/README.md.
"""
from .jarvo_rdzen.lekki_profil import (CZAS_LADOWANIA_WTYCZKI_S, MAKS_TOKENOW_ODPOWIEDZI, PROFIL, SOUL,  # noqa: F401
                                       WSKAZOWKA_PLATFORMY, WTYCZKA_STYLU, katalog, konfig_dict, konfig_yaml,
                                       wpis_local_ai, zapewnij)
