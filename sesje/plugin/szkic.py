"""Szukanie w pamięci w czasie pisania (docs/WIEDZA.md §7): trasa bramy dla panelu, szybki model i przerywanie.

Szkic i wybór notatek trzyma `rust/jarvo-wiedza/src/szkic.rs` w pamięci tego procesu; stąd bierze je przypomnienie
dostawcy pamięci `jarvo-wiedza` przed turą. Wtyczka `jarvo-wiedza` ładuje się dopiero z agentem, za późno na trasę bramy.
"""
from __future__ import annotations

import asyncio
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


def _trasa():
    """Szybki model dostawcy podagentów, bez myślenia. Gdy liczą na tym komputerze, nie pytamy wcale, bo model zajmuje tura."""
    from hermes_cli.config import load_config_readonly
    from providers import get_provider_profile
    wpis = load_config_readonly().get("delegation") or {}
    dostawca = wpis.get("provider") or ""
    if dostawca in ("", "local-ai"):
        return None
    # CommandCode pomija samo `thinking: disabled`, a słucha `reasoning_effort: off` (0,7 s zamiast 4–10 s); Hermes
    # nie zna tego poziomu i przy `reasoning_config` wyrzuciłby go z zapytania
    return {"provider": dostawca, "model": getattr(get_provider_profile(dostawca), "default_aux_model", "") or wpis.get("model"),
            **({"extra_body": {"thinking": {"type": "disabled"}, "reasoning_effort": "off"}} if dostawca == "commandcode"
               else {"reasoning_config": {"enabled": False, "effort": "none"}})}


async def _zapytaj(trasa, pytanie):
    """Pytanie wprost do dostawcy podagentów. `async_call_llm` po błędzie podstawia po cichu główny model agenta, a szkic
    niewysłanej wiadomości ma wtedy po prostu przepaść."""
    from agent.auxiliary_client import _build_call_kwargs, _get_cached_client, _validate_llm_response
    dostawca = trasa["provider"]
    klient, model = _get_cached_client(dostawca, trasa["model"], async_mode=True)
    if klient is None:
        raise RuntimeError("dostawca podagentów niedostępny")
    adres = str(getattr(klient, "base_url", "") or "")
    zapytanie = _build_call_kwargs(dostawca, model, [{"role": "user", "content": pytanie}], max_tokens=60,
                                   timeout=CZAS_WYBORU_S, base_url=adres, extra_body=trasa.get("extra_body"),
                                   reasoning_config=trasa.get("reasoning_config"))
    async with asyncio.timeout(CZAS_WYBORU_S):
        odp = await klient.chat.completions.create(**zapytanie)
    odp = await asyncio.to_thread(_validate_llm_response, odp, provider=dostawca, base_url=adres, client=klient)
    numery = (odp.choices[0].message.content or "").strip()
    if not _NUMERY.fullmatch(numery):
        raise ValueError("odpowiedź bez numerów")
    return numery


async def _wybierz(klucz, nr, pytanie):
    if trasa := _trasa():
        wiedza({}, "szkic.wybor", klucz=klucz, nr=nr, odpowiedz=await _zapytaj(trasa, pytanie))


def _szukaj(home, klucz, nr, tekst, watek, sesja):
    poprzednie = rozmowy.poprzednie(wiedza({}, "stan", home=home), watek=watek) if watek and tekst else []
    return wiedza({}, "szkic.nowy", home=home, klucz=klucz, nr=nr, tekst=tekst, poprzednie=poprzednie, sesja=sesja)


async def _szkic(zakres, home, klucz, nr, tekst, watek="", sesja=""):
    """Szybkie szukanie, potem wybór modelem; nowszy szkic tego samego okna przerywa poprzedni."""
    try:
        with zakres:
            pytanie = await asyncio.to_thread(_szukaj, home, klucz, nr, tekst, watek, sesja)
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
    """`POST /jarvo/szkic` na bramie: {profil, klucz, nr, tekst, watek?, sesja?}. Pusty tekst kasuje szkic. `sesja`: klucz
    sesji omp (Operator, Kernel), wtedy notatki są z jej bazy, a z profilu bierze się tylko szybki model.
    `POST /jarvo/szkic/wez`: {sesja, tekst} → {stan, notatki}; gotowy wybór odbiera skrzynka sesji, bo to osobny proces."""
    from aiohttp import web
    zadania = set()

    async def szkic(request):
        if (odmowa := adapter._check_auth(request)) is not None:
            return odmowa
        try:
            d = await request.json()
            profil, klucz, nr, tekst = str(d["profil"]), str(d["klucz"])[:64], int(d["nr"]), str(d["tekst"])
            watek, sesja = str(d.get("watek") or ""), str(d.get("sesja") or "")
        except (ValueError, KeyError, TypeError):
            return web.Response(status=400)
        from hermes_cli.profiles import get_profile_dir
        home = Path(get_profile_dir(profil))
        if not home.is_dir():
            return web.Response(status=404)
        z = asyncio.create_task(_szkic(adapter._profile_scope(profil), str(home), klucz, nr, tekst, watek, sesja))
        zadania.add(z)
        z.add_done_callback(zadania.discard)
        asyncio.get_running_loop().call_later(WAZNOSC_SZKICU_S + 1, wiedza, {}, "szkic.sprzatnij")
        return web.Response(status=204)

    async def wez(request):
        if (odmowa := adapter._check_auth(request)) is not None:
            return odmowa
        try:
            d = await request.json()
            return web.json_response(wiedza({}, "szkic.wez", sesja=str(d["sesja"]), tekst=str(d["tekst"])))
        except (ValueError, KeyError, TypeError):
            return web.Response(status=400)

    app.router.add_post("/jarvo/szkic", szkic)
    app.router.add_post("/jarvo/szkic/wez", wez)
