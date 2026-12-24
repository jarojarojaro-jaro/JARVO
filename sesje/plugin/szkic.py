"""Szukanie w pamięci w czasie pisania (docs/WIEDZA.md §7): trasa bramy dla panelu, szybki model i przerywanie.

Szkic i wybór notatek trzyma `rust/jarvo-wiedza/src/szkic.rs` w pamięci tego procesu; stąd bierze je przypomnienie
dostawcy pamięci `jarvo-wiedza` przed turą. Wtyczka `jarvo-wiedza` ładuje się dopiero z agentem, za późno na trasę bramy.
"""
from __future__ import annotations

import asyncio
import logging
from pathlib import Path

from jarvo.wtyczki import wiedza

logger = logging.getLogger(__name__)
CZAS_WYBORU_S = 8
WAZNOSC_SZKICU_S = 60
_PISANIE: dict[str, asyncio.Task] = {}


def _model_wyboru():
    """(dostawca, model, dodatek do zapytania): szybki model dostawcy podagentów; model na tym komputerze liczy turę,
    więc go nie zajmujemy (None)."""
    from hermes_cli.config import load_config_readonly
    from providers import get_provider_profile
    delegacja = load_config_readonly().get("delegation") or {}
    dostawca, model = delegacja.get("provider") or "", delegacja.get("model") or ""
    if not dostawca or dostawca == "local-ai":
        return None
    model = getattr(get_provider_profile(dostawca), "default_aux_model", "") or model
    # CommandCode pomija `thinking: disabled`, a słucha `reasoning_effort: off` (0,7 s zamiast 4–10 s)
    return dostawca, model, {"reasoning_effort": "off"} if dostawca == "commandcode" else None


async def _wybierz(klucz, nr, pytanie):
    from agent.auxiliary_client import async_call_llm
    trasa = _model_wyboru()
    if trasa is None:
        return
    dostawca, model, dodatek = trasa
    odp = await asyncio.wait_for(async_call_llm(
        provider=dostawca, model=model, messages=[{"role": "user", "content": pytanie}], max_tokens=60,
        timeout=CZAS_WYBORU_S, reasoning_config={"enabled": False, "effort": "none"}, extra_body=dodatek), CZAS_WYBORU_S)
    if numery := odp.choices[0].message.content:
        wiedza({}, "szkic.wybor", klucz=klucz, nr=nr, odpowiedz=numery)


async def _szkic(zakres, home, klucz, nr, tekst):
    """Szybkie szukanie, potem wybór modelem; nowszy szkic tego samego okna przerywa poprzedni."""
    try:
        with zakres:
            pytanie = await asyncio.to_thread(wiedza, {}, "szkic.nowy", home=home, klucz=klucz, nr=nr, tekst=tekst)
            if pytanie is False:
                return
            if stary := _PISANIE.pop(klucz, None):
                stary.cancel()
            if pytanie:
                _PISANIE[klucz] = asyncio.current_task()
                await _wybierz(klucz, nr, pytanie)
    except asyncio.CancelledError:
        raise
    except Exception as e:          # treść szkicu nie trafia do dziennika, sam rodzaj błędu wystarczy
        logger.debug("jarvo-sesje: szukanie w czasie pisania: %s", type(e).__name__)
    finally:
        if _PISANIE.get(klucz) is asyncio.current_task():
            del _PISANIE[klucz]


def trasa_szkicu(app, adapter):
    """`POST /jarvo/szkic` na bramie: {profil, klucz, nr, tekst}. Pusty tekst kasuje szkic."""
    from aiohttp import web
    zadania = set()

    async def szkic(request):
        if (odmowa := adapter._check_auth(request)) is not None:
            return odmowa
        try:
            d = await request.json()
            profil, klucz, nr, tekst = str(d["profil"]), str(d["klucz"])[:64], int(d["nr"]), str(d["tekst"])
        except (ValueError, KeyError, TypeError):
            return web.Response(status=400)
        from hermes_cli.profiles import get_profile_dir
        home = Path(get_profile_dir(profil))
        if not home.is_dir():
            return web.Response(status=404)
        z = asyncio.create_task(_szkic(adapter._profile_scope(profil), str(home), klucz, nr, tekst))
        zadania.add(z)
        z.add_done_callback(zadania.discard)
        asyncio.get_running_loop().call_later(WAZNOSC_SZKICU_S + 1, wiedza, {}, "szkic.sprzatnij")
        return web.Response(status=204)

    app.router.add_post("/jarvo/szkic", szkic)
