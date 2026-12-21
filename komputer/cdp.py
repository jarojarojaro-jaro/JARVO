"""Chrome DevTools Protocol przez potok, bez zależności (Komputer Jarva natywnie, docs/NATYWNIE.md J02).
Re-eksport z modułu natywnego jarvo_rdzen; logika: rust/jarvo-rdzen/src/komputer_cdp.rs, wiązanie z Pythonem:
rust/jarvo-py/src/komputer_cdp.rs, budowa modułu: rust/README.md.
"""
from jarvo.jarvo_rdzen.komputer_cdp import (CZAS_POLECENIA, MAKS_WIADOMOSC, WINDOWS, Any, BladCDP, Callable,  # noqa: F401
                                            KoniecCelu, KoniecPrzegladarki, Oczekiwanie, Przegladarka, _ODLACZONA,
                                            _ProcesPosix, _bez_dziedziczenia, _uruchom_posix, _uruchom_windows, _wyzej,
                                            itertools, json, os, queue, signal, subprocess, threading, time)
