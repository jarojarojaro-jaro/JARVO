"""Katalogi instalacji natywnej na Windows, macOS i Linuksie (docs/NATYWNIE.md, sekcja c1): re-eksport z modułu
natywnego jarvo_rdzen. Logika i opis katalogów: rust/jarvo-fundament/src/sciezki.rs, wiązanie z Pythonem:
rust/jarvo-py/src/sciezki.rs, budowa modułu: rust/README.md.
"""
from .jarvo_rdzen.sciezki import (KLUCZ_ARCHITEKTURY, LINUX, MACOS, PLATFORMY, WINDOWS, BladUkladu, Uklad,  # noqa: F401
                                  _korzen, krotka_sciezka, maszyna_windows, nakladka, platforma, uklad)
