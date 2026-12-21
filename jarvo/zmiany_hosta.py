"""Dziennik zmian hosta (docs/NATYWNIE.md: D08, N08 i c4 „jarvo uninstall”, krok 4).

Re-eksport z modułu natywnego jarvo_rdzen; logika: rust/jarvo-rdzen/src/zmiany_hosta.rs, wiązanie z Pythonem:
rust/jarvo-py/src/zmiany_hosta.rs, budowa modułu: rust/README.md.
"""
from .przenosne import Zamek, zapisz_atomowo  # noqa: F401
from .sciezki import WINDOWS, Uklad  # noqa: F401
from .srodowisko import SEKRET  # noqa: F401
from .jarvo_rdzen.zmiany_hosta import (ENV, PLIK, REG_EXPAND_SZ, REG_SZ, RODZAJE, WYNIKI, _AUTOSTART,  # noqa: F401
                                       Rejestr, Wykonaj, _cofnij_blok, _cofnij_jeden, _cofnij_katalog,
                                       _cofnij_path, _cofnij_plik, _czytaj_rc, _dekoduj, _jawne, _klucz_path,
                                       _sha, _wiersz, _wzor_bloku, _wzgledne, _zamek, _zapisz, blok_rc, cofnij,
                                       dodaj_blok_rc, dodaj_do_path, dopisz, katalog_przed_zmiana, sciezka,
                                       uruchom_domyslnie, wpisy, zapisz_plik, zapomnij)
