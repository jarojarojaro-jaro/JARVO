"""Dziennik zmian hosta (docs/NATYWNIE.md: D08, N08 i c4 „jarvo uninstall”, krok 4).

Re-eksport z modułu natywnego jarvo_rdzen; logika: rust/jarvo-logika-instalacji/src/zmiany_hosta.rs, wiązanie z Pythonem:
rust/jarvo-py/src/zmiany_hosta.rs, budowa modułu: rust/README.md.
"""
from .jarvo_rdzen.zmiany_hosta import (ENV, REG_EXPAND_SZ, REG_SZ, RODZAJE, Rejestr,  # noqa: F401
                                       cofnij, dekoduj as _dekoduj, dodaj_blok_rc, dodaj_do_path, dopisz,
                                       katalog_przed_zmiana, klucz_path as _klucz_path, sciezka, sha as _sha,
                                       uruchom_domyslnie, wpisy, zapisz_plik, zapomnij)
