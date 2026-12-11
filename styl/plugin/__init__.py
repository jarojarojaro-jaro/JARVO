"""Wtyczka jarvo-styl: straż stylu i czuwanie w profilu trybu lekkiego (`jarvo-lekki`, mały model lokalny).

Reszta floty ma straż stylu w haku `transform_llm_output` i czuwanie (komputer nie zasypia, gdy agent czeka na
model) w wtyczce jarvo-wiedza, którą Hermes ładuje jako dostawcę pamięci (`memory.provider`). Profil lekki pamięci
nie ma (mały model, krótkie okno), więc jarvo-wiedza się w nim nie ładuje, a model pisał myślniki (11.12 Mac
właściciela). Ta wtyczka to same haki: `styl.py` i `czuwanie.py` z jarvo-wiedza (build kopiuje je obok), włączona
w `plugins.enabled` profilu lekkiego (jarvo/lekki_profil.py).
"""
from __future__ import annotations

import importlib.util
import logging
import sys
from pathlib import Path
from typing import Optional

logger = logging.getLogger(__name__)
_STYL = None


def _czuwanie():
    """Moduł czuwania, ten sam obiekt co w jarvo-wiedza, gdy obie wtyczki są w jednym procesie (jedna blokada snu)."""
    mod = sys.modules.get("jarvo_czuwanie")
    if mod is None:
        spec = importlib.util.spec_from_file_location("jarvo_czuwanie", Path(__file__).resolve().parent / "czuwanie.py")
        mod = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(mod)
        sys.modules["jarvo_czuwanie"] = mod
    return mod


def _styl():
    global _STYL
    if _STYL is None:
        spec = importlib.util.spec_from_file_location("jarvo_styl_lekki", Path(__file__).resolve().parent / "styl.py")
        mod = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(mod)
        _STYL = mod
    return _STYL


def bez_myslnikow(**kwargs) -> Optional[str]:
    """Hak `transform_llm_output`: odpowiedź bez myślników i słowa „karta” (kod w ``` i `…` bez zmian)."""
    tekst = kwargs.get("response_text")
    if not isinstance(tekst, str) or not tekst:
        return None
    try:
        s = _styl()
        wynik = s.bez_karty(s.bez_myslnikow(tekst))
    except Exception as e:
        logger.warning("jarvo-styl: styl odpowiedzi niedostępny: %s", e)
        return None
    return wynik if wynik != tekst else None


def register(ctx) -> None:
    ctx.register_hook("transform_llm_output", bez_myslnikow)
    try:
        _czuwanie().zarejestruj(ctx)
    except Exception as e:
        logger.warning("jarvo-styl: czuwanie niedostępne: %s", e)
