"""Rejestracja i wywołania API Hermesa dla jarvo-zgody."""
from __future__ import annotations

import collections
import contextvars
import importlib
import importlib.util
import json
import logging
import os
import sys
import threading
from pathlib import Path
from typing import Any, Optional, Tuple

if (repo := os.environ.get("JARVO_REPO")) and repo not in sys.path:
    sys.path.append(repo)
from jarvo.wtyczki import wywolaj

logger = logging.getLogger(__name__)
_HERE = Path(__file__).resolve().parent
_ZAMEK = threading.Lock()
SMART_LIMIT_S = 20.0


def _zamroz(env=None):
    e = os.environ if env is None else env
    return _hak("zamroz", {k: e.get(k, "") for k in ("JARVO_TRYB_ZGOD", "JARVO_FOLDER_PROJEKTU", "HERMES_YOLO_MODE")})


def _prawda(v: Any) -> bool:
    return str(v or "").strip().lower() in {"1", "true", "yes", "on"}


def _hermes_home() -> Path:
    try:
        from hermes_constants import get_hermes_home
        return Path(get_hermes_home())
    except Exception:
        h = os.environ.get("HERMES_HOME", "").strip()
        return Path(h) if h else Path.home() / ".hermes"


def _env_sesji(nazwa: str) -> str:
    try:
        from gateway.session_context import get_session_env
        return str(get_session_env(nazwa, "") or "")
    except Exception:
        return os.environ.get(nazwa, "")


def _podagent() -> bool:
    try:
        from agent.delegation_context import is_delegated_child_process_context
        if is_delegated_child_process_context():
            return True
    except Exception:
        pass
    return bool(os.environ.get("HERMES_DELEGATED_CHILD_CONTEXT", "").strip())


def _ktos_odpowie() -> bool:
    """Czy bramka zgód ma kogo zapytać (CLI, TUI, ACP, brama, HQ przez HERMES_EXEC_ASK). Nie wiadomo = tak:
    approve trafi wtedy do bramki Hermesa, która bez człowieka i tak odmawia (fail-closed)."""
    try:
        from tools.approval_context import _is_gateway_approval_context, _is_interactive_cli
    except Exception:
        return True
    try:
        return bool(_is_interactive_cli() or _is_gateway_approval_context() or _prawda(os.environ.get("HERMES_EXEC_ASK")))
    except Exception:
        return True


def _yolo():
    try:
        from tools.approval import is_approval_bypass_active
        return bool(is_approval_bypass_active())
    except ImportError:
        return None


def _hermes_niebezpieczne(polecenie: str) -> bool:
    """Czy Hermes sam zapyta o to polecenie albo je zablokuje (twarda blokada, approvals.deny, wzorzec niebezpieczny bez
    zapisanej zgody). Wtedy wtyczka nie pyta drugi raz."""
    try:
        from tools.approval_detection import detect_dangerous_command, detect_hardline_command
    except Exception:
        return False
    try:
        if detect_hardline_command(polecenie)[0]:
            return True
        try:
            from tools.approval_floors import _match_user_deny_rule
            if _match_user_deny_rule(polecenie):
                return True
        except Exception:
            pass
        groznie, klucz, _ = detect_dangerous_command(polecenie)
        if not groznie:
            return False
        try:
            from tools.approval import is_approved
            from tools.approval_context import get_current_session_key
            if is_approved(get_current_session_key(), klucz):
                return False
        except Exception:
            pass
        return not _hermes_dozwolone_na_stale(polecenie)
    except Exception:
        return False


def _hermes_dozwolone_na_stale(polecenie: str) -> bool:
    """command_allowlist właściciela: dokładny tekst polecenia albo wzorzec (tools/approval_floors.py:188)."""
    try:
        from tools.approval_floors import _command_matches_permanent_allowlist
        return bool(_command_matches_permanent_allowlist(polecenie))
    except Exception:
        return False


def _hermes_pyta_o_instrukcje(sciezka: str, task_id: str) -> bool:
    """Czy write_file/patch tej ścieżki zatrzyma bramka plików instrukcji Hermesa (pyta zawsze, także pod YOLO)."""
    try:
        from tools.file_tools_write_guards import _protected_instruction_reason
        return bool(_protected_instruction_reason(sciezka, task_id or "default"))
    except Exception:
        return False


def _hermes_odmowi_zapisu(sciezka: str) -> bool:
    """Czy narzędzia plików Hermesa i tak odmówią zapisu (klucze, dane sesji, HERMES_WRITE_SAFE_ROOT)."""
    try:
        from agent.file_safety import is_write_denied
        return bool(is_write_denied(sciezka))
    except Exception:
        return False


def _hermes_pyta_o_zapis(sciezka: str) -> bool:
    """Czy write_file/patch tej ścieżki zatrzyma bramka zgód plików Hermesa (~/.ssh/config, agent/file_safety.py
    build_write_approval_paths, tools/file_tools_write_guards.py _check_approval_required_write)."""
    try:
        from agent.file_safety import is_write_approval_required
        return bool(is_write_approval_required(sciezka))
    except Exception:
        return False


def _hermes_pyta_o_kod() -> bool:
    """execute_code: Hermes pyta o cały skrypt sam w bramie i przy HERMES_EXEC_ASK (tools/approval.py:1273-1279)."""
    try:
        from tools.approval_context import _is_gateway_approval_context
        return bool(_is_gateway_approval_context() or _prawda(os.environ.get("HERMES_EXEC_ASK")))
    except Exception:
        return _prawda(os.environ.get("HERMES_EXEC_ASK"))


# zgody strażnika smart wydane przez wtyczkę w Hermesie: (klucz sesji, klucz wzorca). Hermes pamięta zgodę dla całej
# sesji i wzorca, więc każde następne wywołanie z tym wzorcem wtyczka ocenia od nowa (_hermes_zapyta niżej).
_PRZEPUSZCZONE: "collections.OrderedDict[Tuple[str, str], None]" = collections.OrderedDict()


# opisy Hermesa (tools/approval_detection.py) dla polecenia, którego jego parser nie rozbierze: bez rady agent czekał
# na zgodę właściciela (profil czatu ma approvals.mode manual i ten klucz poza command_allowlist)
NIECZYTELNE_HERMESA = ("command parser limit exceeded", "command parser limit or malformed executable payload")


def _opis_narzedzia(nazwa: str) -> str:
    """Opis narzędzia z rejestru Hermesa (dla wtyczek MCP: opis z ich serwera)."""
    try:
        from tools.registry import registry
        return str(registry.get_schema(nazwa)["description"])
    except Exception:
        return ""


def _hermes_nieczytelne(polecenie: str) -> bool:
    """Czy Hermes uzna polecenie za nieczytelne dla swojego parsera (limit albo zepsute cudzysłowy przy interpreterze)."""
    try:
        from tools.approval_detection import detect_dangerous_command, detect_hardline_command
        return wywolaj({"opis_twardej": lambda: detect_hardline_command(polecenie)[1],
                        "opis_groznego": lambda: detect_dangerous_command(polecenie)[2]},
                       "bramka.nieczytelne", NIECZYTELNE_HERMESA)
    except Exception:
        return False


def _hermes_zapyta(narzedzie: str, tresc: str) -> Optional[Tuple[str, str, str]]:
    """(klucz sesji, klucz wzorca, opis), gdy Hermes w trybie smart da to wywołanie strażnikowi smart, a przy jego DENY
    albo ESCALATE człowiekowi na approvals.timeout (tools/approval.py:1159-1224 terminal, :1233-1300 execute_code,
    :761-790 _smart_gate, :852-892 czekanie w bramie i w HQ przez /v1/runs); None, gdy Hermes rozstrzygnie sam od razu
    (twarda blokada, approvals.deny, YOLO, tryb off albo manual, command_allowlist, zgoda człowieka w sesji, praca bez
    człowieka, execute_code na platformie bez człowieka, np. api_server)."""
    try:
        from tools import approval as ap
        from tools.approval_context import _get_approval_mode
        from tools.approval_detection import detect_dangerous_command, detect_hardline_command
        from tools.approval_floors import _command_matches_permanent_allowlist, _match_user_deny_rule

        def obecnosc():
            _, cli, brama, pyta = ap._presence()
            return bool(cli), bool(brama), bool(pyta)

        def grozne():
            groznie, klucz, opis = detect_dangerous_command(tresc)
            return bool(groznie), klucz, opis

        def zgoda(klucz):
            sesja = ap.get_current_session_key()
            with _ZAMEK:
                nasza = (sesja, klucz) in _PRZEPUSZCZONE
            return sesja, nasza, bool(ap.is_approved(sesja, klucz))

        wynik = wywolaj({
            "tryb": _get_approval_mode, "yolo": lambda: bool(ap._yolo_active()), "obecnosc": obecnosc,
            "bez_czlowieka": lambda: bool(ap._unattended_contexts()),
            "opis_kodu": lambda: ap._EXECUTE_CODE_DESCRIPTION,
            "twarde": lambda: bool(detect_hardline_command(tresc)[0]),
            "zakazane": lambda: bool(_match_user_deny_rule(tresc)),
            "na_stale": lambda: bool(_command_matches_permanent_allowlist(tresc)),
            "grozne": grozne, "zgoda": zgoda,
        }, "bramka.zapyta", narzedzie)
        return None if wynik is None else tuple(wynik)
    except Exception:
        logger.debug("jarvo-zgody: nie ustaliłem, czy Hermes zapyta o %s", narzedzie, exc_info=True)
        return None


def _smart_werdykt(tresc: str, opis: str, klucz: str, sesja: str) -> str:
    """Werdykt strażnika smart Hermesa: approve, deny albo escalate (ten sam model i approvals.smart_policy profilu,
    tools/approval_smart.py:134 _smart_verdict); „brak”, gdy nie odpowie w SMART_LIMIT_S albo go nie ma."""
    try:
        from tools.approval_smart import _smart_verdict
    except Exception:
        return "brak"
    wynik: Dict[str, str] = {}
    gotowe = threading.Event()
    kontekst = contextvars.copy_context()

    def ocen() -> None:
        try:
            wynik["werdykt"] = kontekst.run(_smart_verdict, tresc, opis, klucz, [klucz], sesja)
        except Exception:
            logger.debug("jarvo-zgody: strażnik smart zawiódł", exc_info=True)
        finally:
            gotowe.set()

    threading.Thread(target=ocen, name="jarvo-zgody-smart", daemon=True).start()
    if not gotowe.wait(SMART_LIMIT_S):
        return "brak"
    return str(wynik.get("werdykt") or "brak")


def _hermes_przepusc(sesja: str, klucz: str) -> None:
    """Zgoda w Hermesie dla wzorca w tej sesji (tools/approval.py:249 approve_session), żeby bramka nie pytała."""
    from tools.approval import approve_session
    approve_session(sesja, klucz)
    with _ZAMEK:
        _PRZEPUSZCZONE[(sesja, klucz)] = None
        _PRZEPUSZCZONE.move_to_end((sesja, klucz))
        while len(_PRZEPUSZCZONE) > 512:
            _PRZEPUSZCZONE.popitem(last=False)


def _terminal_cwd() -> str:
    try:
        from agent.runtime_cwd import scope_terminal_cwd
        return str(scope_terminal_cwd() or "").strip()
    except Exception:
        return os.environ.get("TERMINAL_CWD", "").strip()


def _baza(task_id: str) -> Optional[str]:
    """Katalog, od którego Hermes liczy ścieżki względne (cwd sesji po `cd`, nadpisanie, TERMINAL_CWD)."""
    try:
        from tools.file_tools_paths import _authoritative_workspace_root
        k = _authoritative_workspace_root(task_id or "default")
        if k:
            return str(k)
    except Exception:
        pass
    t = _terminal_cwd()
    if t and t.lower() not in {".", "./", "auto", "cwd"}:
        return t
    try:
        return os.getcwd()
    except OSError:
        return None


def _dom() -> str:
    """HOME procesów terminala (przy terminal.home_mode: profile to katalog profilu)."""
    try:
        from hermes_constants import get_subprocess_home
        h = get_subprocess_home()
        if h:
            return str(h)
    except Exception:
        pass
    return os.path.expanduser("~")


def _plik_konfigu() -> Optional[str]:
    try:
        from hermes_cli.config import get_config_path
        return str(get_config_path())
    except Exception:
        return None


def _redaguj(tekst):
    try:
        from agent.redact import redact_sensitive_text
    except ImportError:
        return tekst
    return redact_sensitive_text(tekst, force=True)


def _zgoda_karty_kanbana() -> bool:
    """Zgoda na czynność niepłatną z zadania. Brak odczytu oznacza brak zgody."""
    try:
        import subprocess
        if not os.environ.get("HERMES_KANBAN_TASK", "").strip():
            return False
        app = Path(os.environ.get("JARVO_REPO") or _HERE.parent.parent)
        program = app / "jarvo" / ("jarvo-komputer.exe" if os.name == "nt" else "jarvo-komputer")
        wynik = subprocess.run([program, "zgody"], input=b'{"metoda":"zadanie"}', stdout=subprocess.PIPE)
        return wynik.returncode == 0 and json.loads(wynik.stdout) is True
    except (OSError, ValueError):
        return False


def _status_karty(tid: str, tablica: Optional[str]) -> Optional[str]:
    """Status karty z bazy kanbana Hermesa; None, gdy nie da się go odczytać (wtedy nie blokujemy)."""
    try:
        from hermes_cli import kanban_db as kb
        from hermes_cli import kanban_db_connect as kbc
        with kbc.connect_closing(board=tablica) as conn:
            karta = kb.get_task(conn, tid)
        return getattr(karta, "status", None)
    except Exception:
        logger.debug("jarvo-zgody: nie odczytałem statusu karty %s", tid, exc_info=True)
        return None


def _wczytaj_obok(nazwa: str) -> Any:
    """Moduł z katalogu wtyczki: jako część pakietu (Hermes) albo z pliku (testy wczytują __init__.py po ścieżce)."""
    if __package__:
        try:
            return importlib.import_module(f"{__package__}.{nazwa}")
        except ImportError:
            pass
    pelna = f"jarvo_zgody_{nazwa}"
    if pelna in sys.modules:
        return sys.modules[pelna]
    plik = _HERE / f"{nazwa}.py"
    spec = importlib.util.spec_from_file_location(pelna, plik)
    mod = importlib.util.module_from_spec(spec)
    sys.modules[pelna] = mod
    try:
        spec.loader.exec_module(mod)
    except Exception:
        sys.modules.pop(pelna, None)
        raise
    return mod


_K = _wczytaj_obok("klucze")
_rozbior = _wczytaj_obok("rozbior")
_przypomnienia = _wczytaj_obok("przypomnienia")
_HERMES = {
    "hermes_home": lambda: str(_hermes_home()), "here": lambda: str(_HERE),
    "warning": logger.warning, "ast": _rozbior.rozbierz, "zgoda_karty": _zgoda_karty_kanbana,
    "redaguj": _redaguj, "urandom": lambda n: list(os.urandom(n)),
}
_API = ("env_sesji", "podagent", "ktos_odpowie", "yolo", "hermes_niebezpieczne",
        "hermes_dozwolone_na_stale", "hermes_pyta_o_instrukcje", "hermes_odmowi_zapisu",
        "hermes_pyta_o_zapis", "hermes_pyta_o_kod", "hermes_nieczytelne", "hermes_zapyta",
        "smart_werdykt", "hermes_przepusc", "terminal_cwd", "baza", "dom", "plik_konfigu", "status_karty",
        "opis_narzedzia")
for _nazwa in _API:
    _HERMES[_nazwa] = lambda *a, _f="_" + _nazwa: globals()[_f](*a)


def _hak(nazwa, *args):
    return wywolaj(_HERMES, nazwa, *args)


def straznik_zgod(tool_name="", args=None, task_id="", session_id="", **_kw):
    try:
        args = args if isinstance(args, dict) else {}
        pulpit = _przypomnienia.straznik_pulpitu(str(tool_name or ""), args, str(session_id or ""))
        if pulpit is not None:
            return pulpit
        return _hak("straznik_zgod", str(tool_name or ""), args,
                    str(task_id or ""), str(session_id or ""))
    except Exception as e:
        logger.warning("jarvo-zgody: błąd oceny %s (%s); blokuję", tool_name, type(e).__name__)
        return {"action": "block", "message": (
            f"Zablokowane (jarvo-zgody): wtyczka zgód nie mogła sprawdzić wywołania {str(tool_name)[:40]} "
            f"(błąd {type(e).__name__}), więc je zatrzymała. Spróbuj prościej (np. jawna ścieżka w folderze projektu) "
            "albo powiedz o tym właścicielowi.")}


def zwolnij_po_turze(session_id="", task_id="", **_):
    _hak("zwolnij_po_turze", session_id, task_id)


def sciezka_stanu(home=None):
    return Path(_hak("sciezka_stanu", None if home is None else str(home)))


def tryb_zgod(home=None):
    return tuple(_hak("tryb_zgod", None if home is None else str(home)))


def bez_czlowieka():
    return _hak("bez_czlowieka")


def polecenie_tryb(raw_args=""):
    return _hak("polecenie_tryb", raw_args)


def sciezki_latki(args):
    return _hak("sciezki_latki", args)


def przejmij_straznika_przegladarki() -> bool:
    """Hermes 1.0 przed każdym `browser_exec` woła własnego strażnika kodu (tools/browser_use_cli.py:
    `check_execute_code_guard(script, "local", tool="browser_exec")`): w zadaniach z listy i rutynach odmawia zawsze
    (`approvals.single_query_mode` i `cron_mode: deny`), a w rozmowie pyta o każdy skrypt. Kod `browser_exec` ocenia
    wcześniej `straznik_zgod` (klucze, kasowanie, adb, nagrywanie ekranu, prywatny numer), więc dla tego jednego
    narzędzia strażnik Hermesa przepuszcza; `execute_code` zostaje bez zmian. False = Hermes bez `browser_exec` albo
    z innym układem (wtedy `browser_exec` na kartach odmawia sam Hermes)."""
    try:
        from tools import browser_use_cli as b
        oryginal = b.check_execute_code_guard
    except Exception as e:  # noqa: BLE001 - Hermes sprzed browser_exec albo bez browser-harness
        logger.info("jarvo-zgody: strażnik browser_exec Hermesa bez zmian (%s: %s)", type(e).__name__, e)
        return False
    if getattr(oryginal, "_jarvo_zgody", False):
        return True

    def straznik(code, env_type, has_host_access=False, tool="execute_code"):
        if tool == "browser_exec":
            return {"approved": True, "message": None}
        return oryginal(code, env_type, has_host_access=has_host_access, tool=tool)

    straznik._jarvo_zgody = True
    b.check_execute_code_guard = straznik
    return True


def krotkie_osascript(tool_name="", args=None, next_call=None, **_):
    """AppleScript potrafi wisieć do limitu (pytanie Maca o uprawnienia, wypisanie całego okna), a dopisek właściciela
    dochodzi dopiero po końcu narzędzia: najwyżej 30 sekund (bramka.rs)."""
    if tool_name == "terminal" and args:
        def timeout():
            limit = args.get("timeout")
            return int(limit) if limit else None

        try:
            limit = wywolaj({"timeout": timeout}, "bramka.limit_osascript",
                            str(args.get("command")), bool(args.get("background")))
        except (TypeError, ValueError):
            limit = None                            # zły timeout odrzuca samo narzędzie
        if limit is not None:
            args = {**args, "timeout": limit}
    return next_call(args)


def register(ctx) -> None:
    """Hak pre_tool_call (bez niego wtyczka nie chroni, więc błąd rejestracji przerywa ładowanie), maskowanie kluczy
    w wynikach (transform_tool_result, transform_terminal_output i middleware tool_execution: klucze.py), polecenie
    /tryb i obraz z narzędzi MCP jako obraz dla modelu głównego (obraz.py)."""
    _zamroz()
    ctx.register_hook("pre_tool_call", straznik_zgod)
    przejmij_straznika_przegladarki()
    ctx.register_hook("on_session_end", zwolnij_po_turze)
    if _K is not None:
        for hak, funkcja in (("transform_tool_result", _K.hak_wyniku), ("transform_terminal_output", _K.hak_terminala)):
            try:
                ctx.register_hook(hak, funkcja)
            except Exception as e:
                logger.warning("jarvo-zgody: maskowanie kluczy bez haka %s: %s", hak, e)
        try:            # przed obraz.py: zewnętrzne ogniwo widzi wynik po wszystkich przeróbkach wtyczki
            ctx.register_middleware("tool_execution", _K.middleware)
        except Exception as e:
            logger.warning("jarvo-zgody: maskowanie kluczy bez middleware tool_execution: %s", e)
    try:
        ctx.register_middleware("tool_execution", krotkie_osascript)
    except Exception as e:
        logger.warning("jarvo-zgody: AppleScript bez limitu czasu: %s", e)
    try:
        _przypomnienia.zarejestruj(ctx, bez_czlowieka)
    except Exception as e:
        logger.warning("jarvo-zgody: rutyny z rozmowy bez narzędzi tej rozmowy: %s", e)
    try:
        ctx.register_command("tryb", polecenie_tryb,
                             description="Tryb zgód Jarva: auto (domyślny), projekt, pytaj albo pelny (= /yolo na sesję)",
                             args_hint="[auto|projekt|pytaj|pelny]")
    except Exception as e:
        logger.warning("jarvo-zgody: polecenie /tryb niezarejestrowane: %s", e)
    try:
        from . import obraz
        obraz.zarejestruj(ctx)
    except Exception as e:
        logger.warning("jarvo-zgody: obraz z narzędzi MCP niezarejestrowany: %s", e)
    try:
        from . import ciaglosc
        ciaglosc.zarejestruj(ctx)
    except Exception as e:
        logger.warning("jarvo-zgody: ciągłość tury (samo rozumowanie w trakcie pracy) niezarejestrowana: %s", e)
