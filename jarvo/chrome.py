"""Google Chrome stable z systemu: jedyna przeglądarka Chromium Jarva natywnie (decyzja właściciela 29.11). Re-eksport
z modułu natywnego jarvo_rdzen; kolejność szukania, zmienna próby JARVO_CHROME_PROBA, zdanie braku, wersja i marka:
rust/jarvo-logika-instalacji/src/chrome.rs, wiązanie z Pythonem: rust/jarvo-py/src/chrome.rs, budowa modułu: rust/README.md.
"""
from .jarvo_rdzen.chrome import (DEB, STRONA, ZMIENNA_BRAKU, ZMIENNA_PROBY, ZMIENNE_FLOTY, brak, env_floty,  # noqa: F401
                                 kandydaci, markowy, wersja, znajdz)
