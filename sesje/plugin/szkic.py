"""Szukanie w pamięci w czasie pisania (docs/WIEDZA.md §7): trasa bramy dla panelu, szybki model i przerywanie.

Szkic i wybór notatek trzyma `rust/jarvo-wiedza/src/szkic.rs` w pamięci tego procesu; stąd bierze je przypomnienie
dostawcy pamięci `jarvo-wiedza` przed turą. Wtyczka `jarvo-wiedza` ładuje się dopiero z agentem, za późno na trasę bramy.
"""
from __future__ import annotations

import asyncio
import contextlib
import logging
import re
from pathlib import Path

from jarvo import rozmowy
from jarvo.wtyczki import wiedza

logger = logging.getLogger(__name__)
CZAS_WYBORU_S = 8
WAZNOSC_SZKICU_S = 60
_PISANIE: dict[str, asyncio.Task] = {}
_NUMERY = re.compile(r"\d{1,2}(?:[\s,.;]+\d{1,2})*[.,]?")


def _trasy():
    """Szybkie modele dwóch różnych dostawców: podagentów i pierwszego zapasowego. Jeden bywa wolny, dwa naraz rzadko.
    Gdy podagenci liczą na tym komputerze, nie pytamy wcale, bo model zajmuje wtedy tura."""
    from hermes_cli.config import load_config_readonly
    from providers import get_provider_profile
    c = load_config_readonly()
    trasy = {}
    for wpis in (c.get("delegation") or {}, *(c.get("fallback_providers") or ())):
        dostawca = wpis.get("provider") or ""
        if dostawca == "local-ai" or not dostawca:
            if not trasy:
                return []
            continue
        if dostawca in trasy:
            continue
        model = getattr(get_provider_profile(dostawca), "default_aux_model", "") or wpis.get("model")
        # CommandCode pomija samo `thinking: disabled`, a słucha `reasoning_effort: off` (0,7 s zamiast 4–10 s); Hermes
        # nie zna tego poziomu i przy `reasoning_config` wyrzuciłby go z zapytania
        trasy[dostawca] = {"provider": dostawca, "model": model, **(
            {"extra_body": {"thinking": {"type": "disabled"}, "reasoning_effort": "off"}} if dostawca == "commandcode"
            else {"reasoning_config": {"enabled": False, "effort": "none"}})}
        if len(trasy) == 2:
            break
    return list(trasy.values())


async def _zapytaj(trasa, pytanie):
    from agent.auxiliary_client import async_call_llm
    odp = await async_call_llm(messages=[{"role": "user", "content": pytanie}], max_tokens=60, timeout=CZAS_WYBORU_S, **trasa)
    numery = (odp.choices[0].message.content or "").strip()
    if not _NUMERY.fullmatch(numery):
        raise ValueError("odpowiedź bez numerów")
    return numery


async def _wybierz(klucz, nr, pytanie):
    """Dwaj dostawcy naraz: bierzemy pierwszą poprawną odpowiedź, drugą przerywamy."""
    zadania = [asyncio.create_task(_zapytaj(t, pytanie)) for t in _trasy()]
    try:
        for z in asyncio.as_completed(zadania, timeout=CZAS_WYBORU_S):
            with contextlib.suppress(Exception):
                wiedza({}, "szkic.wybor", klucz=klucz, nr=nr, odpowiedz=await z)
                return
    finally:
        for z in zadania:
            z.cancel()


def _szukaj(home, klucz, nr, tekst, watek):
    poprzednie = rozmowy.poprzednie(wiedza({}, "stan", home=home), watek=watek) if watek and tekst else []
    return wiedza({}, "szkic.nowy", home=home, klucz=klucz, nr=nr, tekst=tekst, poprzednie=poprzednie)


async def _szkic(zakres, home, klucz, nr, tekst, watek=""):
    """Szybkie szukanie, potem wybór modelem; nowszy szkic tego samego okna przerywa poprzedni."""
    try:
        with zakres:
            pytanie = await asyncio.to_thread(_szukaj, home, klucz, nr, tekst, watek)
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
    """`POST /jarvo/szkic` na bramie: {profil, klucz, nr, tekst, watek?}. Pusty tekst kasuje szkic."""
    from aiohttp import web
    zadania = set()

    async def szkic(request):
        if (odmowa := adapter._check_auth(request)) is not None:
            return odmowa
        try:
            d = await request.json()
            profil, klucz, nr, tekst = str(d["profil"]), str(d["klucz"])[:64], int(d["nr"]), str(d["tekst"])
            watek = str(d.get("watek") or "")
        except (ValueError, KeyError, TypeError):
            return web.Response(status=400)
        from hermes_cli.profiles import get_profile_dir
        home = Path(get_profile_dir(profil))
        if not home.is_dir():
            return web.Response(status=404)
        z = asyncio.create_task(_szkic(adapter._profile_scope(profil), str(home), klucz, nr, tekst, watek))
        zadania.add(z)
        z.add_done_callback(zadania.discard)
        asyncio.get_running_loop().call_later(WAZNOSC_SZKICU_S + 1, wiedza, {}, "szkic.sprzatnij")
        return web.Response(status=204)

    app.router.add_post("/jarvo/szkic", szkic)
