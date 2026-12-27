"""Rutyna założona w rozmowie działa jak ta rozmowa: te same narzędzia, wynik w tym samym miejscu.

23.12 przypomnienie „sprawdź DM za godzinę” ruszyło o czasie bez terminala i telefonów, więc przez 25 minut obchodziło
brak makrem LibreOffice na pulpicie serwera, a cel `all` nie miał dokąd oddać wyniku. Dlatego przy zakładaniu rutyny
wtyczka sama ustawia narzędzia, cel i rozmowę i od razu mówi, czego rutyna nie dostanie, a sesja bez terminala nie
steruje programami na pulpicie. Raport z `cron/output` do rozmowy z `origin` wpisuje panel (docs/HQ.md).
Decyzje i teksty: rust/jarvo-zgody/src/przypomnienia.rs. Konfiguracja, zadanie i argumenty zostają po tej stronie.
"""
from __future__ import annotations

import functools
import json
import logging
from typing import Any, Optional

from jarvo.wtyczki import wywolaj

logger = logging.getLogger(__name__)

ZNACZNIK = "_jarvo_przypomnienia"
JEDNO_ZDANIE = wywolaj({}, "przypomnienia.jedno_zdanie")


def zapamietaj_narzedzia(session_id="", request=None, **_):
    """Hak pre_api_request: czy model dostał w tej sesji terminal."""
    narzedzia = ((request or {}).get("body") or {}).get("tools")
    if session_id and isinstance(narzedzia, list):
        wywolaj({}, "przypomnienia.zapamietaj", session_id,
                [(n.get("function") or n).get("name") for n in narzedzia if isinstance(n, dict)])


def straznik_pulpitu(narzedzie: str, args: dict, session_id: str) -> Optional[dict]:
    if narzedzie != "pulpit":
        return None
    return wywolaj({}, "przypomnienia.pulpit", str(args.get("akcja") or ""), session_id)


def _konfiguracja() -> dict:
    from hermes_cli.config import load_config
    return load_config() or {}


def _przygotuj(args: dict) -> tuple[dict, Optional[str], dict]:
    """Argumenty dla Hermesa, platforma rozmowy (None = nie create ani update) i wczytana konfiguracja."""
    cfg: dict = {}

    def rozmowa():
        nonlocal cfg
        from gateway.session_context import get_session_env
        platforma = str(get_session_env("HERMES_SESSION_PLATFORM", "") or "")
        cfg = _konfiguracja()
        return platforma

    def toolsety(platforma):
        from cron.scheduler import _resolve_cron_disabled_toolsets
        from tools.toolsets import _get_platform_tools, enabled_mcp_server_names
        return [list(_resolve_cron_disabled_toolsets(cfg)), list(enabled_mcp_server_names(cfg)),
                list(_get_platform_tools(cfg, platforma)), list(_get_platform_tools(cfg, "cron"))]

    zmiany, platforma = wywolaj(
        {"rozmowa": rozmowa, "toolsety": toolsety}, "przypomnienia.przygotuj", str(args.get("action") or ""),
        args.get("deliver") is not None, args.get("catch_up") is not None, bool(args.get("no_agent")),
        str(args.get("job_id") or ""))
    return {**args, **zmiany}, platforma, cfg


def _dopisz(wynik: Any, args: dict, cfg: dict, platforma: str, session_id: str) -> Any:
    dane = json.loads(wynik)
    if not dane.get("success"):
        return wynik
    from cron.jobs import get_job, update_job
    jid = dane.get("job_id") or args.get("job_id")
    zapisane: dict = {}

    def zmien_zadanie(zmiany):
        update_job(jid, zmiany)

    def zadanie():
        nonlocal zapisane
        zapisane = get_job(jid) or {}
        return bool(zapisane.get("no_agent")), str(zapisane.get("prompt") or "")

    def narzedzia(nazwy):
        from cron.scheduler import _resolve_cron_disabled_toolsets, _resolve_cron_enabled_toolsets
        from tools.registry import registry
        wlaczone, wylaczone = _resolve_cron_enabled_toolsets(zapisane, cfg), _resolve_cron_disabled_toolsets(cfg)
        znane = set(registry.get_all_tool_names())
        return list(wlaczone), list(wylaczone), [(n, registry.get_toolset_for_tool(n)) for n in nazwy if n in znane]

    pola = wywolaj({"zmien_zadanie": zmien_zadanie, "zadanie": zadanie, "narzedzia": narzedzia},
                   "przypomnienia.dopisz", args["action"], platforma, session_id or "", str(jid))
    return json.dumps({**dane, **pola}, ensure_ascii=False, indent=2)


def rutyna_z_rozmowy(tool_name="", args=None, next_call=None, session_id="", **_):
    """Middleware tool_execution dla `cronjob_manage` create i update."""
    if tool_name != "cronjob_manage" or not isinstance(args, dict):
        return next_call(args)
    args, platforma, cfg = _przygotuj(args)
    wynik = next_call(args)
    if platforma is None:
        return wynik
    try:
        return _dopisz(wynik, args, cfg, platforma, session_id)
    except Exception:  # noqa: BLE001 - rutyna już jest zapisana, wynik Hermesa zostaje bez dopisku
        logger.warning("jarvo-zgody: rutyna zapisana, ale bez rozmowy albo kontroli narzędzi", exc_info=True)
        return wynik


def owin_brak(oryginal, bez_czlowieka):
    """Odpowiedź Hermesa na wywołanie narzędzia, którego sesja nie ma: rutyna słyszy od razu, jak ma skończyć."""
    if getattr(oryginal, ZNACZNIK, False):
        return oryginal

    @functools.wraps(oryginal)
    def _invalid_tool_name_error_content(name, valid_tool_names):
        tekst = oryginal(name, valid_tool_names)
        dopisek = wywolaj({"bez_czlowieka": bez_czlowieka}, "przypomnienia.brak_narzedzia", name or "", tekst)
        return tekst + dopisek if dopisek else tekst

    setattr(_invalid_tool_name_error_content, ZNACZNIK, True)
    return _invalid_tool_name_error_content


def zarejestruj(ctx, bez_czlowieka) -> None:
    ctx.register_hook("pre_api_request", zapamietaj_narzedzia)
    ctx.register_middleware("tool_execution", rutyna_z_rozmowy)
    try:
        from agent import conversation_loop as petla
    except ImportError:             # testy bez Hermesa
        return
    petla._invalid_tool_name_error_content = owin_brak(petla._invalid_tool_name_error_content, bez_czlowieka)
