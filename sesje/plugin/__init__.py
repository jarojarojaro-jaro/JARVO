"""Wtyczka jarvo-sesje: wsparcie panelu HQ w procesie bramy Hermesa.

- Wczesny import `openai` przy starcie bramy (zapobiega zakleszczeniu importu w wątkach tur).
- `wycisz_budzenia_panelu`: budzenia kanbana sesji panelu (`api_server`) obsługuje panel HQ, nie brama Hermesa.
- `wlacz_strumien_panelu` i `wlacz_argumenty_na_zywo`: delty myślenia, kod pisany w argumentach narzędzi, tempo tury
  i strażnik pętli powtórzeń w `/v1/runs/{id}/events`.
- `szkic.trasa_szkicu`: szkic pisanej wiadomości z panelu, z którego powstaje wybór notatek przed turą.
- `dopiski.trasa_dopisku`: czy dopisek z panelu wszedł do tury; gdy nie, brama go oddaje i sama nie wykona.
- `hak_po_narzedziu`: pełne cele podagentów w `jarvo-cele.json`.
"""

from __future__ import annotations

import asyncio
import itertools
import json
import logging
import os
import sqlite3
import sys
import threading
import time
from pathlib import Path
from typing import Any, Optional

# 12.12: pierwsza tura po restarcie bramy padła na „deadlock detected by _ModuleLock('openai.types.chat')”: Hermes
# importuje bibliotekę OpenAI leniwie w wątkach tur i klienta pomocniczego, a dwa wątki naraz zakleszczyły import.
# Ta wtyczka ładuje się przy starcie bramy, przed pierwszą turą, więc import tutaj kończy się raz, w jednym wątku.
try:
    import openai  # noqa: F401
    import openai.types.chat  # noqa: F401
except Exception:  # noqa: BLE001 - bez biblioteki (inne środowisko) wtyczka działa jak dotąd
    pass

if (_repo := os.environ.get("JARVO_REPO") or str(Path(__file__).resolve().parents[2])) not in sys.path:
    sys.path.append(_repo)
from jarvo.wtyczki import strumien  # noqa: E402

logger = logging.getLogger(__name__)


def _dane() -> Optional[Path]:
    h = os.environ.get("HERMES_HOME")
    if not h:
        return None
    p = Path(h)
    return p.parent.parent if p.parent.name == "profiles" else p



ZNACZNIK_BUDZEN = "_jarvo_panel_budzenia"


def sesja_panelu_kanbana(platform: Any, sub: Any, dane: Optional[Path] = None) -> bool:
    """Czy subskrypcja kanbana należy do rozmowy panelu HQ (api_server): takie budzenia prowadzi panel HQ jako swój
    przebieg (wybrany model rozmowy, Stop, pierwszeństwo właściciela, Reactor), a nie brama Hermesa."""
    if str(getattr(platform, "value", platform) or "").lower() != "api_server":
        return False
    if os.environ.get("JARVO_PANEL_BUDZENIA", "").strip().lower() in ("0", "false", "no", "off"):
        return False
    chat_id = str((sub or {}).get("chat_id") or "").strip() if isinstance(sub, dict) else ""
    if not chat_id:
        return False
    if chat_id.startswith("jarvo_"):
        return True
    korzen = dane or _dane()
    db = (korzen / "jarvo" / "state" / "rozmowy.db") if korzen else None
    if not db or not db.is_file():
        return False
    try:
        conn = sqlite3.connect(db.resolve().as_uri() + "?mode=ro", uri=True, timeout=1.0)
        try:
            return bool(conn.execute("SELECT 1 FROM sesje WHERE sesja_id = ? LIMIT 1", (chat_id,)).fetchone())
        finally:
            conn.close()
    except Exception:
        return False


def wycisz_budzenia_panelu(modul: Any = None) -> bool:
    """Instalacja natywna (checkout Hermesa bez łatek plików, S12): przy starcie bramy owija
    `gateway.kanban_watchers_notifier._adapter_for_subscription`, żeby brama nie uruchamiała samodzielnych tur
    api_server dla rozmów panelu (robi to panel HQ). Zwraca True, gdy nałożono owinięcie (idempotentne)."""
    if modul is None:
        try:
            from gateway import kanban_watchers_notifier as modul
        except Exception:
            return False
    oryg = getattr(modul, "_adapter_for_subscription", None)
    if not callable(oryg) or getattr(oryg, ZNACZNIK_BUDZEN, False):
        return False
    if hasattr(modul, "_jarvo_sesja_panelu"):
        return False

    def _owiniety(runner: Any, platform: Any, sub: dict, owner_profile: Optional[str]) -> Any:
        if sesja_panelu_kanbana(platform, sub):
            return None
        return oryg(runner, platform, sub, owner_profile)

    setattr(_owiniety, ZNACZNIK_BUDZEN, True)
    modul._adapter_for_subscription = _owiniety
    return True


ZNACZNIK_STRUMIEN = "_jarvo_panel_strumien"
_PETLE_ZAMEK = threading.Lock()
_PETLE_PRZEBIEGOW: dict[str, Any] = {}
# Jedna sesja może mieć kilka tur w kolejce. Tylko wykonująca się tura dostaje strumień agenta.
_PRZEBIEGI_SESJI: dict[tuple[int, str, str], tuple[Any, Any]] = {}  # (właściciel, sesja, admission_id) -> (run, loop)
_WATEK_STRUMIENIA = threading.local()  # odbiorca kawałków argumentów w wątku, który czyta strumień modelu
_NUMERY_AKUMULATOROW = itertools.count(1)


def _miara_petli():
    try:
        from agent.repetition_guard import is_runaway_repetition  # noqa: PLC0415
        return is_runaway_repetition
    except Exception:
        return None


def _tokeny_sesji(agent: Any) -> int:
    try:
        return int(getattr(agent, "session_completion_tokens", 0) or 0)
    except (TypeError, ValueError):
        return 0


def _podlacz_strumien_przebiegu(adapter: Any, run: Any, agent: Any, loop: Any) -> Any:
    """Podpina wywołania zwrotne agenta `/v1/runs` do strumienia panelu (`jarvo-wtyczki/src/strumien.rs`): myśl, kod
    pisany w argumentach narzędzi, tempo i strażnik pętli. Zwraca funkcję do wywołania w `finally`."""
    run_id = getattr(run, "run_id", None)
    put = getattr(run, "put_event", None)
    if not run_id or not callable(put) or loop is None or agent is None:
        return lambda: None
    zamek = threading.Lock()                # odpowiedź Rusta i wysyłka razem: zdarzenia z dwóch wątków w kolejności

    def _krok(op: str, **dane: Any) -> None:
        petla = None
        try:
            with zamek:
                zdarzenia, za, petla = strumien(op, run=run_id, **dane)
                if run_id in (getattr(adapter, "_run_streams", None) or ()):
                    for ev in zdarzenia:
                        loop.call_soon_threadsafe(put, ev)
                if za is not None:
                    loop.call_soon_threadsafe(loop.call_later, za, _krok, "fluszuj")
        except Exception:
            logger.debug("jarvo-sesje: strumień przebiegu %s", run_id, exc_info=True)
        if petla:
            _przerwij_petle(op, petla)

    def _przerwij_petle(gdzie: str, ogon: str) -> None:
        miara, przerwij = _miara_petli(), getattr(agent, "interrupt", None)
        if miara is None or not callable(przerwij) or not miara(ogon):
            return
        try:                                # najpierw przerwanie, krok w panelu dopiero, gdy weszło
            przerwij()
        except Exception:
            logger.debug("jarvo-sesje: przerwanie pętli nie weszło", exc_info=True)
            return
        logger.warning("jarvo-sesje: pętla powtórzeń w %s przebiegu %s, przerwana tura", gdzie, run_id)
        _krok("petla", gdzie=gdzie, ogon=ogon)

    poprzednie = {}

    def _owin(nazwa: str, przed: Any) -> None:
        oryg = poprzednie[nazwa] = getattr(agent, nazwa, None)

        def _owiniety(*a: Any, **kw: Any) -> Any:
            przed(*a)
            return oryg(*a, **kw) if callable(oryg) else None
        setattr(agent, nazwa, _owiniety)

    def _kawalek(op: str) -> Any:
        def _przed(delta: Any = None, *_a: Any) -> None:
            if isinstance(delta, str) and delta:
                _krok(op, delta=delta, tokeny=_tokeny_sesji(agent))
        return _przed

    strumien("otworz", run=run_id, tokeny=_tokeny_sesji(agent))
    _owin("reasoning_callback", _kawalek("mysl"))
    _owin("tool_gen_callback", lambda nazwa=None, *_: _krok("generuje", narzedzie=str(nazwa)) if nazwa else None)
    if callable(getattr(agent, "stream_delta_callback", None)):
        _owin("stream_delta_callback", _kawalek("tekst"))
    # Tura kanoniczna publikuje tool.started z tool_start_callback, bezpośrednia z tool_progress_callback.
    start = "tool_start_callback" if getattr(run, "admission", None) else "tool_progress_callback"
    if callable(getattr(agent, start, None)):
        _owin(start, lambda *_: _krok("fluszuj"))
    agent._jarvo_argumenty = lambda slot, narzedzie, delta: _krok(
        "argumenty", slot=slot, narzedzie=narzedzie, delta=delta, tokeny=_tokeny_sesji(agent))
    agent._jarvo_przebieg = (run, loop)

    def _odlacz() -> None:
        # Hermes używa tego samego agenta w kolejnych turach, także spoza panelu.
        del agent._jarvo_argumenty, agent._jarvo_przebieg
        for nazwa, oryg in poprzednie.items():
            setattr(agent, nazwa, oryg)
        _krok("zamknij")
    return _odlacz


def wlacz_brak_sieci(modul: Any = None) -> bool:
    """Bez sieci Hermes czeka z turą do 6 godzin i mówi o tym tylko w swoim statusie, którego `/v1/runs` nie niesie:
    owija `agent.turn_recovery_autorecover._announce_wait`, żeby panel dostał `run.bez_sieci` bieżącej tury."""
    if modul is None:
        try:
            from agent import turn_recovery_autorecover as modul
        except Exception:
            return False
    oryg = getattr(modul, "_announce_wait", None)
    if not callable(oryg) or getattr(oryg, ZNACZNIK_STRUMIEN, False):
        return False

    def _owiniete(agent: Any, *a: Any, **kw: Any) -> Any:
        try:
            run, loop = getattr(agent, "_jarvo_przebieg", (None, None))
            if run is not None:
                loop.call_soon_threadsafe(
                    run.put_event, {"event": "run.bez_sieci", "run_id": run.run_id, "timestamp": time.time()})
        except Exception:
            logger.debug("jarvo-sesje: brak sieci nie doszedł do panelu", exc_info=True)
        return oryg(agent, *a, **kw)
    setattr(_owiniete, ZNACZNIK_STRUMIEN, True)
    modul._announce_wait = _owiniete
    return True


def wlacz_argumenty_na_zywo(modul: Any = None, klasy: Any = None) -> bool:
    """Instalacja natywna: podmienia `_ToolCallAccumulator` w module `klasy`
    (`agent.chat_completion_helpers_tool_calls`; `_StreamingCall._call_chat_completions` z `modul` importuje ją stamtąd
    przy każdym wywołaniu) na podklasę, która każdy kawałek argumentów narzędzia oddaje odbiorcy agenta `/v1/runs`
    (`agent._jarvo_argumenty`, ustawiany w `_podlacz_strumien_przebiegu`). Kopia odpowiedzi Relay jest zaimportowana
    przed podmianą, więc ma oryginalny akumulator i kawałek idzie do panelu raz. Inne kanały i agenci bez odbiorcy:
    bez zmian. True = nałożono (idempotentne)."""
    if modul is None:
        try:
            from agent import chat_completion_helpers as modul
            from agent import chat_completion_helpers_relay  # noqa: F401
            from agent import chat_completion_helpers_tool_calls as klasy
        except Exception:
            logger.warning("jarvo-sesje: panel nie pokaże kodu na żywo, Hermes zmienił moduły strumienia", exc_info=True)
            return False
    oryg = getattr(klasy, "_ToolCallAccumulator", None)
    if getattr(oryg, ZNACZNIK_STRUMIEN, False):
        return False
    wolanie = getattr(modul, "_StreamingCall", None)
    oryg_cc = getattr(wolanie, "_call_chat_completions", None) if wolanie is not None else None
    if not isinstance(oryg, type) or not callable(oryg_cc):
        logger.warning("jarvo-sesje: panel nie pokaże kodu na żywo, Hermes zmienił klasy strumienia")
        return False

    class _AkumulatorPanelu(oryg):
        def feed(self, tc_delta):
            nazwa = super().feed(tc_delta)
            odbiorca = getattr(_WATEK_STRUMIENIA, "odbiorca", None)
            if odbiorca is None:
                return nazwa
            fn = getattr(tc_delta, "function", None)
            kawalek = getattr(fn, "arguments", None) if fn is not None else None
            if not isinstance(kawalek, str) or not kawalek:
                return nazwa
            surowy = getattr(tc_delta, "index", None)
            surowy = 0 if surowy is None else surowy
            slot = (getattr(self, "_active_slot_by_idx", None) or {}).get(surowy, surowy)
            numer = self.__dict__.get("_jarvo_nr")
            if numer is None:
                numer = self.__dict__["_jarvo_nr"] = next(_NUMERY_AKUMULATOROW)
            wpis = (getattr(self, "acc", None) or {}).get(slot) or {}
            try:
                odbiorca(f"{numer}.{slot}", str((wpis.get("function") or {}).get("name") or ""), kawalek)
            except Exception:
                logger.debug("jarvo-sesje: kawałek argumentów narzędzia nie doszedł do panelu", exc_info=True)
            return nazwa

    def _cc_owiniety(self: Any, *a: Any, **kw: Any) -> Any:
        poprzedni = getattr(_WATEK_STRUMIENIA, "odbiorca", None)
        _WATEK_STRUMIENIA.odbiorca = getattr(getattr(self, "agent", None), "_jarvo_argumenty", None)
        try:
            return oryg_cc(self, *a, **kw)
        finally:
            _WATEK_STRUMIENIA.odbiorca = poprzedni

    _AkumulatorPanelu.__name__ = _AkumulatorPanelu.__qualname__ = oryg.__name__
    setattr(_AkumulatorPanelu, ZNACZNIK_STRUMIEN, True)
    klasy._ToolCallAccumulator = _AkumulatorPanelu
    wolanie._call_chat_completions = _cc_owiniety
    return True


def _przebieg_tury(owner: Any) -> Any:
    """Klucz jak w gateway.session_api_turn._api_observers, z kontrolą generacji właściciela."""
    if owner is None:
        return None
    authority, sesja, generacja = owner
    live = authority.sessions.get(sesja)
    wykonanie = live.event_stream.execution if live else None
    if not wykonanie or wykonanie.get("execution_generation") != generacja:
        return None
    with _PETLE_ZAMEK:
        return _PRZEBIEGI_SESJI.get((id(authority), sesja, wykonanie["admission_id"]))


def wlacz_strumien_panelu(modul: Any = None, tura: Any = None) -> bool:
    """`_execute_run` obserwuje turę z kolejki albo prowadzi ją sam. Podpinamy agenta tylko na czas rozmowy,
    po ustawieniu przez Hermesa callbacków danej tury, przed zamknięciem jej kolejki SSE."""
    if modul is None:
        try:
            from gateway.platforms import api_server_runs as modul
        except Exception:
            logger.warning("jarvo-sesje: nie można podłączyć strumienia panelu", exc_info=True)
            return False
        try:
            from gateway.run_turn_runner import TurnRunner as tura
        except Exception:
            logger.warning("jarvo-sesje: brak TurnRunner, tylko bezpośredni strumień panelu", exc_info=True)
    oryg_exec = getattr(modul, "_execute_run", None)
    oryg_sync = getattr(modul, "_run_agent_sync", None)
    oryg_tura = getattr(tura, "_run_conversation_with_approval", None)
    if not callable(oryg_exec) or getattr(oryg_exec, ZNACZNIK_STRUMIEN, False):
        return False

    async def _exec_owiniety(self: Any, run: Any, *args: Any, **kwargs: Any) -> Any:
        loop = asyncio.get_running_loop()
        rid, klucz = getattr(run, "run_id", None), None
        try:                                # podgląd w panelu nigdy nie zatrzymuje przebiegu
            przyjecie = getattr(run, "admission", None)
            with _PETLE_ZAMEK:
                if przyjecie is not None:
                    authority, ref, wpis = przyjecie
                    klucz = (id(authority), ref.session_id, wpis["admission_id"])
                    _PRZEBIEGI_SESJI[klucz] = (run, loop)
                elif rid:
                    _PETLE_PRZEBIEGOW[rid] = loop
        except Exception:
            logger.warning("jarvo-sesje: przebieg bez strumienia panelu", exc_info=True)
        try:
            return await oryg_exec(self, run, *args, **kwargs)
        finally:
            with _PETLE_ZAMEK:
                if klucz is None:
                    _PETLE_PRZEBIEGOW.pop(rid, None)
                elif (_PRZEBIEGI_SESJI.get(klucz) or (None,))[0] is run:
                    del _PRZEBIEGI_SESJI[klucz]

    def _tura_owinieta(self: Any, agent: Any, *args: Any, **kwargs: Any) -> Any:
        odlacz = None
        try:                                # podgląd w panelu nigdy nie zatrzymuje tury agenta
            para = _przebieg_tury(getattr(self, "_approval_owner", None))
            if para:
                odlacz = _podlacz_strumien_przebiegu(para[0].owner, para[0], agent, para[1])
        except Exception:
            logger.warning("jarvo-sesje: strumień panelu niepodłączony do tury", exc_info=True)
        try:
            return oryg_tura(self, agent, *args, **kwargs)
        finally:
            if odlacz is not None:
                try:
                    odlacz()
                except Exception:
                    logger.warning("jarvo-sesje: strumień panelu nieodłączony po turze", exc_info=True)

    def _sync_owiniety(self: Any, run: Any, agent: Any, *args: Any, **kwargs: Any) -> Any:
        rid = getattr(run, "run_id", None)
        with _PETLE_ZAMEK:
            loop = _PETLE_PRZEBIEGOW.get(rid) if rid else None
        odlacz = None
        try:                                # podgląd w panelu nigdy nie zatrzymuje tury agenta
            odlacz = _podlacz_strumien_przebiegu(self, run, agent, loop)
        except Exception:
            logger.warning("jarvo-sesje: strumień panelu niepodłączony do tury", exc_info=True)
        try:
            return oryg_sync(self, run, agent, *args, **kwargs)
        finally:
            if odlacz is not None:
                try:
                    odlacz()
                except Exception:
                    logger.warning("jarvo-sesje: strumień panelu nieodłączony po turze", exc_info=True)

    setattr(_exec_owiniety, ZNACZNIK_STRUMIEN, True)
    modul._execute_run = _exec_owiniety
    if callable(oryg_sync):
        modul._run_agent_sync = _sync_owiniety
    if callable(oryg_tura):
        if not getattr(oryg_tura, ZNACZNIK_STRUMIEN, False):    # ta sama klasa tury przy drugim module: jedno owinięcie
            setattr(_tura_owinieta, ZNACZNIK_STRUMIEN, True)
            tura._run_conversation_with_approval = _tura_owinieta
    elif tura is not None:
        logger.warning("jarvo-sesje: Hermes zmienił drogę tury kanonicznej, sprawdź TurnRunner")
    return True


def hak_po_narzedziu(tool_name: str = "", args: Any = None, result: Any = None, **_kw: Any) -> None:
    """Pełne cele podagentów obok manifestu ich delegacji (panel robi z nich nazwy wierszy)."""
    if tool_name == "delegate_task":
        from tools.delegation_live_log import live_transcript_root  # noqa: PLC0415
        strumien("cele", katalog=str(live_transcript_root()), args=args, wynik=result)


def register(ctx) -> None:
    """Zwykła wtyczka hosta bramy: rejestrowana przy starcie bramy."""
    ctx.register_hook("post_tool_call", hak_po_narzedziu)
    try:
        from .szkic import trasa_szkicu
        ctx.register_platform_handler("api_server", trasa_szkicu)
    except Exception as e:  # noqa: BLE001 - bez trasy panel wysyła wiadomości jak dotąd
        logger.warning("jarvo-sesje: szukanie w czasie pisania niedostępne: %s", e)
    try:
        from .dopiski import trasa_dopisku
        ctx.register_platform_handler("api_server", trasa_dopisku)
    except Exception as e:  # noqa: BLE001 - bez trasy dopisek z końca tury czeka na decyzję właściciela
        logger.warning("jarvo-sesje: los dopisków niedostępny: %s", e)
    if wycisz_budzenia_panelu():
        logger.info("jarvo-sesje: budzenia kanbana sesji panelu (api_server) oddane panelowi HQ")
    if wlacz_strumien_panelu():
        logger.info("jarvo-sesje: strumień myślenia i argumentów narzędzi w /v1/runs aktywny")
    if wlacz_brak_sieci():
        logger.info("jarvo-sesje: panel wie, gdy tura czeka na sieć")
    if wlacz_argumenty_na_zywo():
        logger.info("jarvo-sesje: kod pisany w argumentach narzędzi płynie do panelu na żywo")
    try:                                      # zakres menedżera wtyczek: host (<dane>) albo profil (ładowany przy 1. wiadomości)
        from hermes_constants import get_hermes_home
        gdzie = Path(get_hermes_home()).name
    except Exception:
        gdzie = "?"
    logger.info("jarvo-sesje: wsparcie panelu aktywne (profil %s)", gdzie)
