"""Los dopisku z panelu: brama mówi, czy wiadomość weszła do tury, a gdy nie weszła, oddaje ją i sama już nie wykona.

Hermes trzyma dopisek w buforze agenta, a po końcu tury puszcza resztę jako następną turę albo zostawia ją w buforze
agenta z pamięci podręcznej, skąd wchodzi do kolejnej tury. Sam panel nie odróżni tego od dopisku, który przepadł, więc
wysłałby go drugi raz. Panel wpisuje w treść dopisku swój numer (`czytnik::znak_dopisku`) i pyta o niego tutaj.
"""
from __future__ import annotations

from typing import Any


def _agenci(runner: Any) -> list:
    """Wszyscy agenci w pamięci bramy, z trwających tur i z pamięci podręcznej, każdy raz."""
    from gateway.run_agent_cache import _first_agent
    with runner._agent_cache_lock:
        lista = [_first_agent(w) for w in runner._agent_cache.values()]
    lista += [agent for _, agent in runner._running_agent_items()]
    lista += [agent for _, agent in getattr(runner.session_authority, "adopted", {}).values()]
    return list({id(a): a for a in lista if hasattr(a, "_pending_steer_lock")}.values())


def _wyjmij_z_agenta(agent: Any, znak: str) -> str:
    """Pod blokadą bufora: `wycofany`, gdy dopisek jeszcze czekał, `weszla`, gdy tura go właśnie wzięła."""
    from agent.interrupt_control import _set_steer_parts, _steer_parts
    with agent._pending_steer_lock:
        czesci = _steer_parts(agent)
        reszta = [c for c in czesci if znak not in c.text]
        if len(reszta) < len(czesci):
            _set_steer_parts(agent, reszta)
            return "wycofany"
        wziete = getattr(agent, "_steer_last_drain", None) or (None, None)
        return "weszla" if znak in (wziete[0] or "") else ""


def _wyjmij_z_kolejek(runner: Any, adaptery: list, znak: str) -> bool:
    """Po kilku dopiskach pod rząd Hermes odkłada następny do kolejki tur; stamtąd też wykonałby go sam."""
    ma = lambda zdarzenie: znak in (getattr(zdarzenie, "text", None) or "")
    byl = False
    for adapter in adaptery:
        kolejka = getattr(adapter, "_pending_messages", None) or {}
        for klucz in [k for k, z in kolejka.items() if ma(z)]:
            del kolejka[klucz]
            byl = True
    for stan in list(runner._sessions_map().values()):
        kolejka = stan.conversation.queued_events
        if any(ma(z) for z in kolejka):
            kolejka[:] = [z for z in kolejka if not ma(z)]
            byl = True
    zatrzaski = getattr(runner.session_authority, "pending_steers", {})
    for sesja, (generacja, dopiski) in list(zatrzaski.items()):
        reszta = [d for d in dopiski if znak not in d[0]]
        if len(reszta) < len(dopiski):
            zatrzaski[sesja] = (generacja, reszta)
            byl = True
    return byl


def odbierz(runner: Any, adaptery: list, znak: str) -> str:
    """`weszla`: tura ma dopisek. `wycofany`: czekał i już nie czeka. `brak`: brama go nie ma."""
    losy = [_wyjmij_z_agenta(a, znak) for a in _agenci(runner)]
    if "weszla" in losy:
        return "weszla"
    return "wycofany" if _wyjmij_z_kolejek(runner, adaptery, znak) or "wycofany" in losy else "brak"


def trasa_dopisku(app, adapter):
    """`POST /jarvo/dopisek/odbierz` na bramie: {znak} → {los}."""
    from aiohttp import web

    async def trasa(request):
        if (odmowa := adapter._check_auth(request)) is not None:
            return odmowa
        try:
            znak = str((await request.json())["znak"])
        except (ValueError, KeyError, TypeError):
            return web.Response(status=400)
        if len(znak) < 16:
            return web.Response(status=400)
        runner = adapter.gateway_runner
        return web.json_response({"los": odbierz(runner, [adapter, *runner.adapters.values()], znak)})

    app.router.add_post("/jarvo/dopisek/odbierz", trasa)
