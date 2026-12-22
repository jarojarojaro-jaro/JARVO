"""Obraz z narzędzi MCP do modelu głównego jako obraz (middleware `tool_execution` wtyczki jarvo-zgody).

Hermes zamienia blok obrazu z wyniku narzędzia MCP (np. `shot` telefonu z PhoneUse) na tekst `MEDIA:<ścieżka>`
(`tools/mcp_tool_content.py`), więc model widział tylko ścieżkę i oglądał piksele dopiero osobnym `vision_analyze`.
Ten moduł oddaje taki wynik jako koperta `_multimodal` (tekst wyniku bez zmian + JPEG o dłuższym boku najwyżej
DLUZSZY_BOK), czyli tym samym mechanizmem co `capture` z `computer_use` i `pulpit`. Decyzję, czy model główny
przyjmuje obraz, bierze ta sama bramka co `computer_use` (`_should_route_through_aux_vision`; wpisy modeli
w `jarvo/flota.py` MODELE_Z_OBRAZEM). Gdy w turze pracuje model bez obrazu (zapas), Hermes sam zamienia kopertę na
`text_summary` (`_tool_result_content_for_active_model`), a stare obrazy w kontekście przycina sam
(`evict_stale_outbound_tool_images`, `_retire_stale_tool_result_images`). Każdy błąd oddaje wynik bez zmian.
"""
from __future__ import annotations

import base64
import io
import logging
from pathlib import Path
from typing import Any, Callable

logger = logging.getLogger(__name__)

from jarvo.wtyczki import wywolaj


def obraz_natywny() -> bool:
    """Ta sama bramka co zrzut `computer_use` (False = model główny dostaje opis z modelu pomocniczego)."""
    try:
        from tools.computer_use.tool import _should_route_through_aux_vision
        return not _should_route_through_aux_vision()
    except Exception as e:  # noqa: BLE001 - bez Hermesa (testy) albo po zmianie jego API: zostaje tekst
        logger.debug("jarvo-zgody: bramka obrazu niedostępna: %s", e)
        return False


def _jpeg(sciezka: str, dluzszy_bok: int, jakosc: int) -> str | None:
    try:
        surowe = Path(sciezka).read_bytes()
        from PIL import Image
        with Image.open(io.BytesIO(surowe)) as img:
            img.load()
            if img.format == "JPEG" and max(img.size) <= dluzszy_bok:
                dane = surowe                       # zrzut telefonu (JPEG 360x800) idzie bez przekodowania
            else:
                obraz = img.convert("RGB")
                if max(obraz.size) > dluzszy_bok:
                    obraz.thumbnail((dluzszy_bok, dluzszy_bok), Image.LANCZOS)
                bufor = io.BytesIO()
                obraz.save(bufor, format="JPEG", quality=jakosc, optimize=True)
                dane = bufor.getvalue()
        return "data:image/jpeg;base64," + base64.b64encode(dane).decode("ascii")
    except Exception as e:  # noqa: BLE001 - uszkodzony albo nieznany plik: zostaje ścieżka w tekście
        logger.debug("jarvo-zgody: obraz %s nieczytelny: %s", sciezka, e)
        return None


def _hermes():
    return {"jpeg": _jpeg, "obraz_natywny": obraz_natywny}


def koperta(wynik: Any) -> dict | None:
    return wywolaj(_hermes(), "koperta", wynik) if isinstance(wynik, str) else None


def obraz_mcp(*, tool_name: str = "", args: Any = None, next_call: Callable[..., Any], **_: Any) -> Any:
    wynik = next_call(args)
    if not isinstance(wynik, str):
        return wynik
    return wywolaj(_hermes(), "obraz_mcp", str(tool_name), wynik) or wynik


def zarejestruj(ctx) -> None:
    """Rejestracja w register() wtyczki; błąd nie przerywa ładowania strażnika zgód."""
    try:
        ctx.register_middleware("tool_execution", obraz_mcp)
    except Exception as e:  # noqa: BLE001 - starszy Hermes bez middleware: zostaje tekst MEDIA:
        logger.warning("jarvo-zgody: obraz z narzędzi MCP bez middleware (%s)", e)
