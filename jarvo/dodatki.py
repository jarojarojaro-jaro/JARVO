"""Dodatki lekkiej instalacji: `jarvo dodatki [nazwa…|--wszystkie]` (docs/INSTALER.md „Lekka instalacja”): re-eksport
z modułu natywnego jarvo_rdzen. Logika: rust/jarvo-rdzen/src/dodatki.rs, wiązanie z Pythonem:
rust/jarvo-py/src/dodatki.rs, budowa modułu: rust/README.md.
"""
from . import instalator, manifest, sciezki, srodowisko  # noqa: F401
from .instalator import Otoczenie  # noqa: F401
from .sciezki import Uklad  # noqa: F401
from .jarvo_rdzen.dodatki import (POLECENIE, _platforma, dodaj_polecenia, miejsce, opis, polecenie,  # noqa: F401
                                  sprawdzenie, stan, wypisz_liste)
