"""Odbiór niedostarczonego dopisku, zanim panel wyśle go jako osobną turę."""
from __future__ import annotations

import re

_ZNAK = re.compile(r"\[Panel: dopisek p_[0-9a-f]{21}\]")


def _agenci(runner):
    from gateway.run_agent_cache import _first_agent

    with runner._agent_cache_lock:
        agenci = [_first_agent(wpis) for wpis in runner._agent_cache.values()]
    agenci.extend(agent for _, agent in runner._running_agent_items())
    agenci.extend(agent for _, agent in getattr(runner.session_authority, "adopted", {}).values())
    return {id(a): a for a in agenci if hasattr(a, "_pending_steer_lock")}.values()


def odbierz(runner, adapter, znak: str) -> str:
    """Na pętli bramy, bez await. Nie wyjmuj całego zdarzenia sklejonego z kilku wiadomości."""
    from agent.interrupt_control import _set_steer_parts, _steer_parts

    def nasz(tekst):
        return bool(tekst and tekst.rstrip().endswith(znak) and len(_ZNAK.findall(tekst)) == 1)

    wycofany = wszedl = False
    for agent in _agenci(runner):
        with agent._pending_steer_lock:
            czesci = _steer_parts(agent)
            inne = [c for c in czesci if not nasz(c.text)]
            if len(inne) != len(czesci):
                _set_steer_parts(agent, inne)
                wycofany = True
            wziete = getattr(agent, "_steer_last_drain", None)
            if wziete and znak in (wziete[0] or ""):
                wszedl = True
    for a in (adapter, *runner.adapters.values()):
        bufor = getattr(a, "_pending_messages", None) or {}
        for klucz in [k for k, z in bufor.items() if nasz(z.text)]:
            del bufor[klucz]
            wycofany = True
    for stan in runner._sessions_map().values():
        kolejka = stan.conversation.queued_events
        inne = [z for z in kolejka if not nasz(z.text)]
        if len(inne) != len(kolejka):
            kolejka[:] = inne
            wycofany = True
    oczekujace = getattr(runner.session_authority, "pending_steers", {})
    for sid, (pokolenie, wpisy) in oczekujace.items():
        inne = [w for w in wpisy if not nasz(w[0])]
        if len(inne) != len(wpisy):
            oczekujace[sid] = (pokolenie, inne)
            wycofany = True
    if wszedl:
        return "weszla"
    return "wycofany" if wycofany else "brak"


def trasa_dopisku(app, adapter):
    from aiohttp import web

    async def trasa(request):
        odmowa = adapter._check_auth(request)
        if odmowa is not None:
            return odmowa
        try:
            znak = (await request.json())["znak"]
        except (ValueError, KeyError, TypeError):
            return web.Response(status=400)
        if not isinstance(znak, str) or not _ZNAK.fullmatch(znak):
            return web.Response(status=400)
        return web.json_response({"los": odbierz(adapter.gateway_runner, adapter, znak)})

    app.router.add_post("/jarvo/dopisek/odbierz", trasa)
