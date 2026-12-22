"""Oś czasu wątku (docs/HQ.md „Rozmowy”): re-eksport z modułu natywnego jarvo_rdzen.

Logika: rust/jarvo-logika-panelu/src/hq_scalanie.rs, wiązanie z Pythonem: rust/jarvo-py/src/hq_scalanie.rs,
budowa modułu: rust/README.md.
"""
import os as _os, sys as _sys
from pathlib import Path as _Path
_app = _os.environ.get("JARVO_REPO")
if not _app and _Path(__file__).resolve().parent.parts[-2:] == ("hq", "plugin"):
    _app = str(_Path(__file__).resolve().parents[2])
if _app and _app not in _sys.path:
    _sys.path.append(_app)
from jarvo.jarvo_rdzen import hq_scalanie as _hq_scalanie
from jarvo.jarvo_rdzen.hq_scalanie import (BLAD_NARZEDZIA, CISZA, DOSTAWY, INTENCJE_MAKS,  # noqa: F401
                                          INTENCJA_KROKU, LIMIT, LIMIT_MAKS, OKNO_SHA,
                                          PAMIEC_CZLONKOW, PODGLADY_MAKS, PODGLAD_KROKU,
                                          PRZED_PODGLADEM, PRZED_REDAKCJA, SYSTEMOWE,
                                          UKRYTE_ARGUMENTY, UKRYTE_POSWIADCZENIA, WIDOK_KROKU,
                                          bez_ciszy, czytaj_ref, dekoduj_kursor, krok_hermesa,
                                          koduj_kursor, ostatnia_praca, os_watku,
                                          pozycje_eksportu, pozycje_kontekstu, pozycje_omp,
                                          ref_kroku, widok_kroku, zrodla)
_hq_scalanie.powiaz_wtyczke(globals())
