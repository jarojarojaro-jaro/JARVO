"""`jarvo flota os`: oś zadań floty z `<dane>/jarvo/state/os-floty.db` (docs/HQ.md „Oś floty”), tylko do odczytu,
i `jarvo flota stop`. Re-eksport z modułu natywnego jarvo_rdzen; logika: rust/jarvo-logika-instalacji/src/os_floty_cli.rs,
wiązanie z Pythonem: rust/jarvo-py/src/os_floty_cli.rs, budowa modułu: rust/README.md.
"""
from .sciezki import Uklad  # noqa: F401
from .jarvo_rdzen.os_floty_cli import (STANY, dodaj_polecenia, linia, odwolaj, plik_bazy, polecenie_flota,  # noqa: F401
                                       polecenie_stop, tekst_dnia, tekst_szukania, tekst_wpisu)
