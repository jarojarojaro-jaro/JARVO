"""Venvy Jarva z locków z sumami (docs/NATYWNIE.md: c3 krok 6, P01, P03, I31, E10, V01). Re-eksport z modułu
natywnego jarvo_rdzen; logika: rust/jarvo-logika-instalacji/src/venvy.rs, wiązanie z Pythonem: rust/jarvo-py/src/venvy.rs,
budowa modułu: rust/README.md.
"""
from __future__ import annotations

from pathlib import Path
from typing import Callable

from . import przenosne, srodowisko  # noqa: F401
from .sciezki import WINDOWS, Uklad  # noqa: F401
from .jarvo_rdzen.venvy import (CZAS_SPRZATANIA, KATALOG, W_PATH, WSP_CACHE, WSP_VENVU, WZOR, ZAMEK,  # noqa: F401
                                ZAMKI_CACHE, ZMIENNE, ZNACZNIK, BladVenvu, _sha256, _uruchom, _usun,
                                bin_venvu, do_instalacji, env_uv, gotowy, katalog, katalog_dla, miejsce,
                                python_venvu, sprzatnij_cache, sprawdz, wpis_spisu, zainstalowany)
from .jarvo_rdzen.venvy import zainstaluj as _zainstaluj_natywny


def zainstaluj(u: Uklad, app: Path, nazwa: str, wpis: dict, *, uv: Path, python: Path,
               log: Callable[[str], None] = print) -> tuple[dict, bool]:
    """Venv `nazwa` z locka manifestu; zwraca (wpis do narzedzia.json, czy coś zainstalowano)."""
    # Zamek na plik u.stan / ZAMEK bierze kod natywny w rust/jarvo-logika-instalacji/src/venvy.rs.
    return _zainstaluj_natywny(u, app, nazwa, wpis, uv=uv, python=python, log=log)
