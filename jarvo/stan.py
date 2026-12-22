"""`jarvo stan [temat…]`: stan tej instalacji jednym poleceniem, tylko odczyt i bez modelu (docs/NATYWNIE.md c4).
Re-eksport z modułu natywnego jarvo_rdzen. Logika i opis: rust/jarvo-logika-instalacji/src/stan.rs, wiązanie z Pythonem:
rust/jarvo-py/src/stan.rs, budowa modułu: rust/README.md.
"""
from .sciezki import Uklad  # noqa: F401
from .jarvo_rdzen.stan import (CZESCI, DNI, INNE_NAZWY, NAJWYZEJ_RAPORTOW, NAJWYZEJ_ZADAN, NAZWY_STANOW,  # noqa: F401
                               STANY_OTWARTE, TEMATY, Wolaj, czesc_flota, czesc_poczekalnia, czesc_polecenia,
                               czesc_porty, czesc_raporty, czesc_rutyny, czesc_serwis, czesc_sprzet,
                               czesc_telefony, czesc_wiedza, dodaj_polecenia, katalog_polecen, kiedy, polecenie_stan,
                               raport, rutyny_profili, wolaj, z_yaml, zegary_systemu)
