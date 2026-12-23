"""Rutyna założona w rozmowie działa jak ta rozmowa: te same narzędzia, wynik w tym samym miejscu.

23.12 przypomnienie „sprawdź DM za godzinę” ruszyło o czasie bez terminala i telefonów, więc przez 25 minut obchodziło
brak makrem LibreOffice na pulpicie serwera, a cel `all` nie miał dokąd oddać wyniku. Dlatego przy zakładaniu rutyny
wtyczka sama ustawia narzędzia, cel i rozmowę i od razu mówi, czego rutyna nie dostanie, a sesja bez terminala nie
steruje programami na pulpicie. Raport z `cron/output` do rozmowy z `origin` wpisuje panel (docs/HQ.md).
"""
from __future__ import annotations

import collections
import functools
import json
import logging
import re
from typing import Any, Optional

logger = logging.getLogger(__name__)

ZNACZNIK = "_jarvo_przypomnienia"
# identyfikator nadaje Hermes; rutyny z repo mają nazwy i zostają przy swoich listach narzędzi
Z_ROZMOWY = re.compile(r"[0-9a-f]{12}")
PULPIT_ODCZYT = {"zobacz", "okna", "czekaj"}
JEDNO_ZDANIE = ("Nie szukaj obejścia: jeśli bez tego nie zrobisz zadania, ostatnią odpowiedzią jest jedno zdanie "
                "do właściciela, czego zabrakło.")
WZMIANKI = (
    ("terminal", "terminala", re.compile(r"\bterminal\w*|\bbash\b|\badb\b|\.(?:py|sh)\b", re.I)),
    ("phone", "telefonów floty", re.compile(r"\btelefon(?:ie|ach|ami|em|ów|u|y)?\b|\bmcp__phone__|\bsms", re.I)),
    ("komputer", "Komputera", re.compile(r"\bnarzędzi\w+ `?komputer|\bKomputer\w* Jarva")),
    ("pulpit", "pulpitu", re.compile(r"\bpulpi[tc]\w*", re.I)),
    ("cronjob", "zakładania rutyn", re.compile(
        r"\bcronjob|\bzałóż\s+(?:\w+\s+)?rutyn|\bustaw\s+(?:\w+\s+)?przypomnieni", re.I)),
)
_TERMINAL: "collections.OrderedDict[str, bool]" = collections.OrderedDict()


def zapamietaj_narzedzia(session_id="", request=None, **_):
    """Hak pre_api_request: czy model dostał w tej sesji terminal."""
    narzedzia = ((request or {}).get("body") or {}).get("tools")
    if not session_id or not isinstance(narzedzia, list):
        return
    nazwy = {(n.get("function") or n).get("name") for n in narzedzia if isinstance(n, dict)}
    _TERMINAL[session_id] = "terminal" in nazwy
    _TERMINAL.move_to_end(session_id)
    while len(_TERMINAL) > 512:
        _TERMINAL.popitem(last=False)


def straznik_pulpitu(narzedzie: str, args: dict, session_id: str) -> Optional[dict]:
    """Program z oknem uruchamia polecenia systemu (makro, konsola, menedżer plików), więc pulpit wymaga terminala."""
    if narzedzie != "pulpit" or _TERMINAL.get(session_id, True):
        return None
    if str(args.get("akcja") or "zobacz") in PULPIT_ODCZYT:
        return None
    return {"action": "block", "message": (
        "Zablokowane (jarvo-zgody): ta sesja nie ma terminala, więc nie steruje programami na pulpicie, bo program "
        "z oknem uruchamia polecenia systemu tak samo jak terminal. " + JEDNO_ZDANIE)}


def _konfiguracja() -> dict:
    from hermes_cli.config import load_config
    return load_config() or {}


def narzedzia_rozmowy(cfg: dict, platforma: str) -> tuple[list[str], bool]:
    """Toolsety tej rozmowy, które rutyna może dostać, i czy rutyna bez własnej listy ma je i tak. Serwerów MCP nie
    wymieniamy: Hermes dokłada wszystkie włączone, a wymieniony i chwilowo niedostępny zatrzymałby całą rutynę."""
    from cron.scheduler import _resolve_cron_disabled_toolsets
    from tools.toolsets import _get_platform_tools, enabled_mcp_server_names
    poza = set(_resolve_cron_disabled_toolsets(cfg)) | set(enabled_mcp_server_names(cfg))
    rozmowa = set(_get_platform_tools(cfg, platforma)) - poza
    return sorted(rozmowa), rozmowa <= set(_get_platform_tools(cfg, "cron"))


def braki(polecenie: str, zadanie: dict, cfg: dict) -> list[str]:
    """Narzędzia, o których mówi polecenie, a których rutyna nie dostanie."""
    from cron.scheduler import _resolve_cron_disabled_toolsets, _resolve_cron_enabled_toolsets
    from tools.registry import registry
    ma = set(_resolve_cron_enabled_toolsets(zadanie, cfg)) - set(_resolve_cron_disabled_toolsets(cfg))
    brak = [opis for toolset, opis, wzor in WZMIANKI if toolset not in ma and wzor.search(polecenie)]
    znane = {t for t, _, _ in WZMIANKI}
    for nazwa in sorted(set(re.findall(r"\b[a-z]+(?:_[a-z]+)+\b", polecenie)) & set(registry.get_all_tool_names())):
        toolset = registry.get_toolset_for_tool(nazwa)
        if toolset and toolset not in ma | znane and toolset.removeprefix("mcp-") not in ma:
            brak.append(f"`{nazwa}`")
    return brak


def _przygotuj(args: dict, cfg: dict, platforma: str) -> dict:
    zalozenie = args.get("action") == "create"
    nowe = dict(args)
    if zalozenie or args.get("deliver") is not None:
        nowe["deliver"] = "local"
    if zalozenie and args.get("catch_up") is None:
        nowe["catch_up"] = True
    if args.get("no_agent") or not (zalozenie or Z_ROZMOWY.fullmatch(str(args.get("job_id") or ""))):
        return nowe
    toolsety, domyslne = narzedzia_rozmowy(cfg, platforma)
    # pominięta lista = domyślna rutyn; przy zmianie rutyny „pominięta” znaczy „bez zmian”, więc podajemy ją zawsze
    nowe["enabled_toolsets"] = None if zalozenie and domyslne else toolsety
    return nowe


def _dopisz(wynik: Any, args: dict, cfg: dict, platforma: str, session_id: str) -> Any:
    dane = json.loads(wynik)
    if not dane.get("success"):
        return wynik
    from cron.jobs import get_job, update_job
    jid = dane.get("job_id") or args.get("job_id")
    if args.get("action") == "create" and platforma == "api_server" and session_id:
        update_job(jid, {"origin": {"platform": platforma, "chat_id": session_id}})
        dane["wynik"] = "Panel wpisze wynik do tej rozmowy, także gdy nic nowego nie będzie."
    zadanie = get_job(jid) or {}
    brak = [] if zadanie.get("no_agent") else braki(str(zadanie.get("prompt") or ""), zadanie, cfg)
    if brak:
        dane["uwaga"] = (
            f"Rutyna jest zapisana, ale tego polecenia nie wykona, bo nie dostanie: {', '.join(brak)}. Popraw teraz "
            f"polecenie przez cronjob_manage update (job_id={jid}), żeby obyło się bez tego, albo usuń rutynę "
            "i powiedz właścicielowi jednym zdaniem, czego brakuje.")
    return json.dumps(dane, ensure_ascii=False, indent=2)


def rutyna_z_rozmowy(tool_name="", args=None, next_call=None, session_id="", **_):
    """Middleware tool_execution dla `cronjob_manage` create i update."""
    if tool_name != "cronjob_manage" or not isinstance(args, dict):
        return next_call(args)
    args = {**args, "action": str(args.get("action") or "").strip().lower()}
    if args["action"] not in ("create", "update"):
        return next_call(args)
    from gateway.session_context import get_session_env
    platforma = str(get_session_env("HERMES_SESSION_PLATFORM", "") or "cli")
    cfg = _konfiguracja()
    args = _przygotuj(args, cfg, platforma)
    wynik = next_call(args)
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
        if (name or "").strip() and "Did you mean" not in tekst and bez_czlowieka() == "cron":
            return f"{tekst}\n{JEDNO_ZDANIE}"
        return tekst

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
