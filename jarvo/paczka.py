"""Paczka przejęcia dla obcego silnika, blok powrotny dla omp i zapis obcej tury do `<skrzynka>/obce.jsonl`.
Re-eksport z modułu natywnego jarvo_rdzen; logika: rust/jarvo-rdzen/src/paczka.rs, wiązanie z Pythonem:
rust/jarvo-py/src/paczka.rs, budowa modułu: rust/README.md.
"""
from .jarvo_rdzen.paczka import (BUDZET_HISTORII, BUDZET_POWROTU, KONCE_TURY, KROKI_WYNIKI, NAGLOWEK,  # noqa: F401
                                 STRESZCZENIE_MAKS, WSTEP_POWROTU, WPIS_MAKS, WYNIK_ZNAKOW, ZNACZNIK_TAK, Path,
                                 _so, blok_powrotny, czas_lokalny, datetime, historia, json, pelne_streszczenie,
                                 powrot, przejecie, tekst_wpisu, utnij, zasady_kontekstu, zasady_sesji, zapisz_ture,
                                 zloz)
