"""Rutyna założona w rozmowie działa jak ta rozmowa: te same narzędzia, wynik w tym samym miejscu.

23.12 przypomnienie „sprawdź DM za godzinę” ruszyło o czasie bez terminala i telefonów, więc przez 25 minut obchodziło
brak makrem LibreOffice na pulpicie serwera, a cel `all` nie miał dokąd oddać wyniku. Dlatego przy zakładaniu rutyny
wtyczka sama ustawia narzędzia, cel i rozmowę i od razu mówi, czego rutyna nie dostanie, a sesja bez terminala nie
steruje programami na pulpicie. Raport z `cron/output` do rozmowy z `origin` wpisuje panel (hq/plugin/przypomnienia.py,
docs/HQ.md „Raport w rozmowie”).
"""
from __future__ import annotations

import collections
import functools
import json
import logging
import re
import threading
from datetime import datetime
from typing import Any, Dict, List, Optional

logger = logging.getLogger(__name__)

ZNACZNIK = "_jarvo_przypomnienia"
# identyfikator nadaje Hermes; rutyny z repo mają nazwy i zostają przy swoich listach narzędzi
Z_ROZMOWY = re.compile(r"[0-9a-f]{12}")
# tu nikt nie odbierze wiadomości od harmonogramu: wynik zapisany lokalnie wpisuje do rozmowy panel
BEZ_WYSYLKI = frozenset({"cli", "tui", "api_server"})
PULPIT_ODCZYT = frozenset({"zobacz", "okna", "czekaj"})
JEDNO_ZDANIE = ("Nie szukaj obejścia: jeśli bez tego nie zrobisz zadania, ostatnią odpowiedzią jest jedno zdanie "
                "do właściciela, w jego języku, czego zabrakło.")
WZMIANKI = (
    ("terminal", "terminala", re.compile(r"\bterminal\w*|\bbash\b|\badb\b|\.(?:py|sh)\b", re.I)),
    ("phone", "telefonów floty", re.compile(
        r"\btelefon(?:ie|ach|ami|em|ów|u|y)?\b|\bphones?\b|\bmcp__phone__|\bsms", re.I)),
    ("komputer", "Komputera", re.compile(
        r"\bnarzędzi\w+ `?komputer|\bkomputer\w* Jarva|\bJarvo(?:['’]s)? computer|\bkomputer`? tool\b", re.I)),
    ("pulpit", "pulpitu", re.compile(r"\bpulpi[tc]\w*|\bdesktop\b", re.I)),
    ("cronjob", "zakładania rutyn", re.compile(
        r"\bcronjob|\bzałóż\s+(?:\w+\s+)?rutyn|\bustaw\s+(?:\w+\s+)?przypomnieni"
        r"|\b(?:set|create)\s+(?:\w+\s+){0,2}(?:reminder|routine)", re.I)),
)
NAZWA_NARZEDZIA = re.compile(r"\b[a-zA-Z][a-zA-Z0-9-]*_[a-zA-Z0-9_-]+\b")
MAKS_SESJI = 512
_TERMINAL: "collections.OrderedDict[str, bool]" = collections.OrderedDict()
_BLOKADA = threading.Lock()


def minuty_do_startu(harmonogram: Any) -> Optional[float]:
    """Za ile minut ruszy jednorazowe zadanie („in 2h”, znacznik ISO, jak cron.jobs.parse_schedule); None = cykliczne."""
    h = str(harmonogram or "").strip()
    m = re.fullmatch(r"in\s+(\d*)\s*([mhd])[a-z]*", h, re.I)
    if m:
        return int(m[1] or 1) * {"m": 1, "h": 60, "d": 1440}[m[2].lower()]
    try:
        chwila = datetime.fromisoformat(h) if re.match(r"\d{4}-\d{2}-\d{2}", h) else None
    except ValueError:
        return None
    return (chwila - datetime.now(chwila.tzinfo)).total_seconds() / 60 if chwila else None


def zapamietaj_narzedzia(session_id: str = "", request: Any = None, **_: Any) -> None:
    """Hak pre_api_request: czy model dostał w tej sesji terminal."""
    if not session_id:
        return
    body = request.get("body") if isinstance(request, dict) else None
    narzedzia = body.get("tools") if isinstance(body, dict) else None
    terminal = isinstance(narzedzia, list) and any(
        (n["function"] if isinstance(n.get("function"), dict) else n).get("name") == "terminal"
        for n in narzedzia if isinstance(n, dict))
    with _BLOKADA:
        _TERMINAL[session_id] = terminal
        _TERMINAL.move_to_end(session_id)
        if len(_TERMINAL) > MAKS_SESJI:
            _TERMINAL.popitem(last=False)


def straznik_pulpitu(narzedzie: str, args: Dict[str, Any], session_id: str) -> Optional[Dict[str, str]]:
    """Program z oknem uruchamia polecenia systemu (makro, konsola, menedżer plików), więc pulpit wymaga terminala.
    Bez potwierdzenia dostępu do terminala wolno tylko oglądać."""
    if narzedzie != "pulpit":
        return None
    with _BLOKADA:
        terminal = _TERMINAL.get(session_id, False)
    if terminal:
        return None
    akcje = {str(k.get("akcja")) for k in args.get("kroki") or [] if isinstance(k, dict)}
    if not akcje or args.get("akcja") != "kroki":
        akcje.add(str(args.get("akcja") or "zobacz"))
    if akcje <= PULPIT_ODCZYT:
        return None
    return {"action": "block", "message": (
        "Zablokowane (jarvo-zgody): ta sesja nie ma terminala, więc nie steruje programami na pulpicie, bo program "
        "z oknem uruchamia polecenia systemu tak samo jak terminal. " + JEDNO_ZDANIE)}


def _konfiguracja() -> dict:
    from hermes_cli.config import load_config
    return load_config() or {}


def narzedzia_rozmowy(cfg: dict, platforma: str, zalozenie: bool = True) -> Optional[List[str]]:
    """Toolsety rozmowy dla rutyny; None (tylko przy zakładaniu, bo przy zmianie znaczy „bez zmian”) = rutyna bez
    własnej listy dostaje dokładnie te same. Serwerów MCP zwykle nie wymieniamy, bo Hermes dokłada wszystkie włączone,
    a wymieniony i chwilowo niedostępny zatrzymałby całą rutynę; wymieniamy je, gdy rozmowa ma tylko część z nich albo
    nie ma nic poza nimi."""
    from cron.scheduler import _resolve_cron_disabled_toolsets
    from tools.toolsets import _get_platform_tools, enabled_mcp_server_names
    poza, serwery = set(_resolve_cron_disabled_toolsets(cfg)), set(enabled_mcp_server_names(cfg))
    rozmowa = set(_get_platform_tools(cfg, platforma)) - poza
    if zalozenie and rozmowa == set(_get_platform_tools(cfg, "cron")) - poza:
        return None
    mcp = {s for s in serwery if s in rozmowa or f"mcp-{s}" in rozmowa}
    toolsety = sorted(rozmowa - serwery - {f"mcp-{s}" for s in serwery})
    if mcp == serwery and toolsety:
        return toolsety
    return [*toolsety, *(sorted(mcp) or (["no_mcp"] if toolsety else []))]


def braki(polecenie: str, zadanie: dict, cfg: dict) -> List[str]:
    """Narzędzia, o których mówi polecenie, a których rutyna nie dostanie."""
    from cron.scheduler import _resolve_cron_disabled_toolsets, _resolve_cron_enabled_toolsets
    from tools.registry import registry
    ma = {t[4:] if t.startswith("mcp-") else t for t in _resolve_cron_enabled_toolsets(zadanie, cfg)}
    ma -= set(_resolve_cron_disabled_toolsets(cfg))
    zgloszone = {toolset: opis for toolset, opis, wzor in WZMIANKI if toolset not in ma and wzor.search(polecenie)}
    brak = list(zgloszone.values())
    for nazwa in sorted(set(NAZWA_NARZEDZIA.findall(polecenie)) & set(registry.get_all_tool_names())):
        toolset = str(registry.get_toolset_for_tool(nazwa) or "")
        toolset = toolset[4:] if toolset.startswith("mcp-") else toolset
        if toolset and toolset not in ma and toolset not in zgloszone:
            brak.append(f"`{nazwa}`")
    return brak


def _zadanie(ref: Any) -> dict:
    """Zapisane zadanie po id albo nazwie, jak w `cronjob_manage`; {} dla nieznanego i niejednoznacznego."""
    from cron.jobs import AmbiguousJobReference, resolve_job_ref
    try:
        return resolve_job_ref(str(ref or "")) or {}
    except AmbiguousJobReference:
        return {}


def _przygotuj(args: Dict[str, Any], platforma: str, cfg: dict) -> Dict[str, Any]:
    """Cel, narzędzia i nadrabianie z kanału, w którym zadanie powstało: zmiana z panelu nie przenosi cudzego
    przypomnienia do panelu ani nie daje mu narzędzi właściciela."""
    zalozenie = args["action"] == "create"
    nowe = dict(args)
    zadanie = {} if zalozenie else _zadanie(args.get("job_id"))
    if not zalozenie and not Z_ROZMOWY.fullmatch(str(zadanie.get("id") or "")):
        return nowe
    # Jawny odbiorca to nie rozmowa edytującego. Nie zmieniaj adresata ani uprawnień takiej rutyny.
    if zadanie.get("deliver") not in (None, "", "local", "origin", "all"):
        nowe.pop("deliver", None)
        nowe.pop("enabled_toolsets", None)
        return nowe
    kanal = str((zadanie.get("origin") or {}).get("platform") or platforma)
    # stare zadanie z celem, który z panelu donikąd nie trafia; jawny adres („telegram:123”) zostaje
    zly_cel = kanal in BEZ_WYSYLKI and zadanie.get("deliver") != "local"
    if zalozenie or args.get("deliver") is not None or zly_cel:
        nowe["deliver"] = "local" if kanal in BEZ_WYSYLKI else "origin"
    # jednorazowe bez nadrabiania Hermes po przestoju usuwa z listy bez śladu dla właściciela
    jednorazowe = (minuty_do_startu(args["schedule"]) is not None if args.get("schedule")
                   else (zadanie.get("schedule") or {}).get("kind") == "once")
    if jednorazowe or (zalozenie and args.get("catch_up") is None):
        nowe["catch_up"] = True
    bez_agenta = args.get("no_agent")
    if not (zadanie.get("no_agent") if bez_agenta is None else bez_agenta):
        nowe["enabled_toolsets"] = narzedzia_rozmowy(cfg, kanal, zalozenie)
    return nowe


def _awaria(co: str, e: Exception) -> None:
    """Do logu sam rodzaj błędu: jego treść i ślad potrafią nieść polecenie, ścieżki i fragment listy zadań."""
    logger.warning("jarvo-zgody: %s (%s)", co, type(e).__name__)


def _przypisz(jid: str, zalozenie: bool, platforma: str, session_id: str) -> tuple[Optional[dict], Dict[str, str]]:
    """(zapisane zadanie albo None, gdy go nie da się odczytać; pola do wyniku). Zapis, który rzucił błąd, mógł mimo to
    dojść, więc rozstrzyga ponowny odczyt, a nie sam wyjątek."""
    from cron.jobs import get_job, update_job
    cel = {"platform": platforma, "chat_id": session_id}
    dotyczy = platforma == "api_server" and bool(session_id) and Z_ROZMOWY.fullmatch(jid) is not None
    zadanie = None
    try:
        zadanie = get_job(jid)
        if not dotyczy:
            return zadanie, {}
        if zadanie and not zalozenie:
            zrodlo = zadanie.get("origin") or {}
            if (zadanie.get("deliver") != "local" or zrodlo.get("platform") not in (None, "", "api_server")
                    or zrodlo.get("chat_id")):
                return zadanie, {}
        if zadanie:
            zadanie = update_job(jid, {"origin": cel})
    except Exception as e:  # noqa: BLE001 - rutyna już jest zapisana; o skutku decyduje odczyt niżej
        _awaria("przypisanie rutyny do rozmowy przerwane", e)
        try:
            zadanie = get_job(jid)
        except Exception as e2:  # noqa: BLE001
            _awaria("stan rutyny po awarii nieczytelny", e2)
            zadanie = None
    if not dotyczy:
        return zadanie, {}
    if zadanie and zadanie.get("deliver") == "local" and cel.items() <= (zadanie.get("origin") or {}).items():
        raz = (zadanie.get("schedule") or {}).get("kind") == "once"
        return zadanie, {"wynik": (
            "Panel wpisze wynik do tej rozmowy, także gdy nic nowego nie będzie albo się nie uda." if raz
            else "Panel wpisze do tej rozmowy każdy wynik, także nieudany; przebieg bez nic nowego milczy.")}
    if zadanie:
        return zadanie, {"uwaga": (
            f"Przypomnienie jest zapisane (job_id={jid}), nie zakładaj go drugi raz. Nie potwierdzono przypisania do tej "
            "rozmowy, więc wynik może trafić tylko do głównej rozmowy agenta albo do Aktualizacji. Ponów przypisanie: "
            f"cronjob_manage update z job_id={jid} i tym samym prompt; jeśli się nie uda, powiedz o tym właścicielowi. "
            f"The reminder is saved (job_id={jid}); do not create it again. Delivery to this conversation is not confirmed, "
            "so the result may appear only in the agent's main conversation or in Updates. Retry with cronjob_manage "
            f"update, job_id={jid} and the same prompt; if that fails, tell the owner.")}
    return None, {"uwaga": (
        f"Nie potwierdzono, że przypomnienie (job_id={jid}) jest na liście ani że wynik wróci do tej rozmowy. Nie zakładaj "
        "go drugi raz: najpierw sprawdź cronjob_manage list i powiedz właścicielowi, jaki jest stan. "
        f"The reminder (job_id={jid}) and its delivery to this conversation are not confirmed. Do not create it again: "
        "check cronjob_manage list first and tell the owner what you found.")}


def _dopisz(wynik: Any, args: Dict[str, Any], platforma: str, cfg: dict, session_id: str) -> Any:
    try:
        dane = json.loads(wynik)
    except (TypeError, ValueError):
        return wynik
    if not isinstance(dane, dict) or not dane.get("success"):
        return wynik
    jid = str(dane.get("job_id") or (dane.get("job") or {}).get("job_id") or args.get("job_id") or "")
    zadanie, pola = _przypisz(jid, args["action"] == "create", platforma, session_id)
    dane.update(pola)
    if "uwaga" in pola:
        # Sukces samego cronjob_manage nie potwierdza dostarczenia do rozmowy.
        dane.pop("message", None)
        dane.update(success=False, error=(
            "Nie potwierdzono przypisania do rozmowy. Nie twórz drugiego przypomnienia. "
            "Conversation delivery not confirmed. Do not create another reminder."))
        return json.dumps(dane, ensure_ascii=False, indent=2)
    zadanie = zadanie or {}
    try:
        brak = [] if zadanie.get("no_agent") else braki(str(zadanie.get("prompt") or ""), zadanie, cfg)
    except Exception as e:  # noqa: BLE001 - rutyna i jej rozmowa są zapisane
        _awaria("narzędzia rutyny niesprawdzone", e)
        brak = []
        dane["uwaga"] = (
            f"Rutyna jest zapisana (job_id={jid}), nie zakładaj jej drugi raz. Nie udało się sprawdzić, czy dostanie "
            "wszystkie narzędzia z polecenia. "
            f"The routine is saved (job_id={jid}); do not create it again. Its tools could not be checked.")
    if brak:
        dane["uwaga"] = (
            f"Rutyna jest zapisana, ale nie dostanie: {', '.join(brak)}. Jeśli polecenie tego wymaga, popraw je teraz "
            f"przez cronjob_manage update (job_id={jid}), żeby obyło się bez tego, albo usuń rutynę i powiedz "
            "właścicielowi jednym zdaniem, czego brakuje.")
    return json.dumps(dane, ensure_ascii=False, indent=2)


def rutyna_z_rozmowy(tool_name: str = "", args: Any = None, next_call: Any = None, session_id: str = "",
                     **_: Any) -> Any:
    """Middleware tool_execution dla `cronjob_manage` create i update."""
    if tool_name != "cronjob_manage" or not isinstance(args, dict):
        return next_call(args)
    args = {**args, "action": str(args.get("action") or "").strip().lower()}
    if args["action"] not in ("create", "update"):
        return next_call(args)
    try:
        from gateway.session_context import get_session_env
        platforma = str(get_session_env("HERMES_SESSION_PLATFORM", "") or "cli").strip().lower()
        if platforma == "api_server" and not str(session_id or "").strip():
            return json.dumps({"success": False, "error": (
                "Nic nie zapisano: brak identyfikatora rozmowy. "
                "Nothing was saved: the conversation ID is missing.")}, ensure_ascii=False)
        cfg = _konfiguracja()
        args = _przygotuj(args, platforma, cfg)
    except Exception as e:  # noqa: BLE001 - przepuszczony wyjątek Hermes pomija i zapisuje rutynę bez rozmowy i narzędzi
        _awaria("rutyna z rozmowy nieprzygotowana", e)
        return json.dumps({"success": False, "error": (
            "Nic nie zapisano: nie udało się ustalić narzędzi i rozmowy tej rutyny. Spróbuj jeszcze raz, a gdy to nie "
            "pomoże, powiedz o tym właścicielowi. Nothing was saved: the tools and conversation for this routine could "
            "not be determined. Try once more, and if it fails again, tell the owner.")}, ensure_ascii=False)
    return _dopisz(next_call(args), args, platforma, cfg, str(session_id or ""))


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


def zarejestruj(ctx: Any, bez_czlowieka) -> None:
    ctx.register_hook("pre_api_request", zapamietaj_narzedzia)
    ctx.register_middleware("tool_execution", rutyna_z_rozmowy)
    try:
        from agent import conversation_loop as petla
    except ImportError:             # testy bez Hermesa
        return
    petla._invalid_tool_name_error_content = owin_brak(petla._invalid_tool_name_error_content, bez_czlowieka)
