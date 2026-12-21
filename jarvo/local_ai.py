"""`jarvo local-ai on|off|status`: własne modele właściciela (serwer zgodny z OpenAI, np. llama-swap na karcie GPU)
jako dostawca „Local AI” w wyborze modelu Jarva i agentów (panel). Re-eksport z modułu natywnego jarvo_rdzen; logika:
rust/jarvo-rdzen/src/local_ai.rs, wiązanie z Pythonem: rust/jarvo-py/src/local_ai.rs, budowa modułu: rust/README.md.
"""
from __future__ import annotations

import json  # noqa: F401
import urllib.request  # noqa: F401

from . import srodowisko  # noqa: F401
from .sciezki import Uklad  # noqa: F401
from .jarvo_rdzen.local_ai import (ADRES, CZAS_S, KLUCZ, KLUCZ_ENV, NAZWA, PLIK, _zapisz,  # noqa: F401
                                   _zapisz_i_ustaw, dodaj_polecenia, klucze, model_zapasowy, modele,
                                   polecenie_off, polecenie_on, polecenie_status, polecenie_zainstaluj,
                                   ustawienie, wlacz, wpis, zapasowy)
