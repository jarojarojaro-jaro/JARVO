"""Styk dostawcy pamięci z Hermesem. Bazy należące do Hermesa czyta tylko sqlite3."""
from __future__ import annotations

import asyncio
import importlib.util
import json
import logging
import os
import sqlite3
import sys
import threading
from pathlib import Path
from typing import Any, Dict, Optional

from agent.memory_provider import MemoryProvider, is_trivial_prompt, spawn_context_thread

if (repo := os.environ.get("JARVO_REPO")) and repo not in sys.path:
    sys.path.append(repo)
from jarvo.wtyczki import wiedza as _rdzen

logger = logging.getLogger(__name__)
_HERE = Path(__file__).resolve().parent
NAZWA = "jarvo-wiedza"
ZADANIE_AUX = "jarvo_wiedza"


def _modul(nazwa: str, plik: str):
    """Moduł skarbca obok wtyczki (kopiowany przy buildzie) albo katalog wyżej (repo); jedna nazwa modułu dla wszystkich profili."""
    mod = sys.modules.get(nazwa)
    if mod is not None:
        return mod
    for kandydat in (_HERE / plik, _HERE.parent / plik):
        if kandydat.exists():
            spec = importlib.util.spec_from_file_location(nazwa, kandydat)
            mod = importlib.util.module_from_spec(spec)
            sys.modules[nazwa] = mod
            try:
                spec.loader.exec_module(mod)
            except BaseException:
                sys.modules.pop(nazwa, None)          # nieudany import nie zostaje w pamięci jako pusty moduł
                raise
            return mod
    raise ImportError(f"jarvo-wiedza: brak {plik} obok wtyczki")


def _dane_bez_hermesa() -> str:
    """Bez HERMES_HOME i bez Hermesa (testy, skrypt): katalog danych w układzie natywnym (JARVO_ROOT,
    %LOCALAPPDATA%/Jarvo, ~/.jarvo, XDG_DATA_HOME/jarvo lub ~/.local/share/jarvo)."""
    if os.environ.get("JARVO_ROOT"):
        return str(Path(os.environ["JARVO_ROOT"]).expanduser() / "dane")
    if os.name == "nt":
        return str(Path(os.environ.get("LOCALAPPDATA") or Path.home() / "AppData" / "Local") / "Jarvo" / "dane")
    if sys.platform == "darwin":
        return str(Path.home() / ".jarvo" / "dane")
    return str(Path(os.environ.get("XDG_DATA_HOME") or Path.home() / ".local" / "share") / "jarvo" / "dane")


def _hermes_home() -> str:
    """HERMES_HOME tego agenta: najpierw nadpisanie z kontekstu Hermesa (brama obsługuje wiele profili w jednym
    procesie, a jej zmienna HERMES_HOME wskazuje korzeń danych), potem zmienna procesu, potem katalog domowy
    Hermesa; poza Hermesem katalog danych w układzie natywnym."""
    try:
        from hermes_constants import get_hermes_home_override
        nadpisanie = get_hermes_home_override()
        if nadpisanie:
            return nadpisanie
    except Exception:
        pass
    if os.environ.get("HERMES_HOME"):
        return os.environ["HERMES_HOME"]
    try:
        from hermes_constants import get_hermes_home
        return str(get_hermes_home())
    except Exception:
        return _dane_bez_hermesa()


def wywolaj_model(system: str, user: str, max_tokens: int = 1200) -> str:
    """Główny model przez zadanie pomocnicze Hermesa (auxiliary.jarvo_wiedza)."""
    return _modul("jarvo_wiedza_model", "model.py").zapytaj(system, user, max_tokens, 0.2)


_SQL_CZATU = (
    "WITH s(watek_id, agent) AS (SELECT watek_id, agent FROM sesje WHERE sesja_id = ? AND watek_id IS NOT NULL "
    "UNION SELECT watek_id, agent FROM przebiegi WHERE sesja_id = ?) "
    "SELECT (SELECT json_array(p.payload, e.dane) FROM przebiegi p LEFT JOIN wpisy e ON e.id = p.wpis_id "
    "WHERE p.watek_id = s.watek_id AND p.agent = s.agent AND p.wyslany_at IS NOT NULL ORDER BY p.wyslany_at DESC LIMIT 1) "
    "FROM s JOIN watki w ON w.id = s.watek_id WHERE w.czat = 1 LIMIT 1")


def _rozmowy_db(stan) -> Optional[sqlite3.Connection]:
    if stan is None:
        stan = _rdzen({}, "stan", home=str(_hermes_home()))
    baza = Path(stan) / "rozmowy.db"
    if not baza.is_file():
        return None
    return sqlite3.connect(baza.absolute().as_uri() + "?mode=ro", uri=True, timeout=2)


def _czat_sesji(sid: str, stan: Optional[Path] = None) -> tuple:
    """(sesja z wątku zwykłej rozmowy, jej ostatnia tura z panelu jest zwykła)."""
    if not sid:
        return False, False
    try:
        conn = _rozmowy_db(stan)
        if conn is None:
            return False, False
        try:
            row = conn.execute(_SQL_CZATU, (sid, sid)).fetchone()
        finally:
            conn.close()
    except sqlite3.Error:
        return False, False
    if row is None:
        return False, False

    def czat_w(tekst: Any) -> bool:
        try:
            d = json.loads(tekst) if isinstance(tekst, str) else None
        except ValueError:
            return False
        return isinstance(d, dict) and d.get("czat") is True

    return True, any(czat_w(t) for t in json.loads(row[0] or "[]"))


def _wiersz_czatu(sid: str, stan: Optional[Path] = None):
    """Surowy wynik fetchone() z rozmowy.db (None, [None] albo [tekst]) dla wspólnego rozbioru pól w Ruście."""
    try:
        conn = _rozmowy_db(stan)
        if conn is None:
            return None
        try:
            row = conn.execute(_SQL_CZATU, (sid, sid)).fetchone()
        finally:
            conn.close()
    except sqlite3.Error:
        return None
    return None if row is None else list(row)


def _sesje_czatu(stan: Optional[Path] = None) -> set:
    """Wszystkie sesje wątków zwykłej rozmowy (rodowód i sesje przebiegów); błąd = pusty zbiór."""
    try:
        conn = _rozmowy_db(stan)
        if conn is None:
            return set()
        try:
            return {x for (x,) in conn.execute(
                "SELECT s.sesja_id FROM sesje s JOIN watki w ON w.id = s.watek_id WHERE w.czat = 1 "
                "UNION SELECT p.sesja_id FROM przebiegi p JOIN watki w ON w.id = p.watek_id "
                "WHERE w.czat = 1 AND p.sesja_id IS NOT NULL")}
        finally:
            conn.close()
    except sqlite3.Error:
        return set()


def _karta_z_bazy(db: Path, task_id: str) -> Dict[str, Any]:
    db = Path(db)
    if not db.exists() or not task_id:
        return {}
    try:   # adres file: z Path.as_uri(): litera dysku, spacje, „#” i polskie znaki w ścieżce danych
        conn = sqlite3.connect(Path(os.path.abspath(db)).as_uri() + "?mode=ro", uri=True, timeout=2)
        conn.row_factory = sqlite3.Row
        try:
            cols = {r[1] for r in conn.execute("PRAGMA table_info(tasks)")}
            chce = [c for c in ("title", "body", "workspace_path", "result", "assignee", "skills", "session_id") if c in cols]
            if not chce:
                return {}
            row = conn.execute(f"SELECT {', '.join(chce)} FROM tasks WHERE id = ?", (task_id,)).fetchone()
            return dict(row) if row else {}
        finally:
            conn.close()
    except sqlite3.Error:
        return {}


def _rodowod_sesji(home: str, sid: str) -> list:
    """Id sesji nadrzędnych (kompresja, podagent) ze state.db profilu, od najbliższej; błąd = pusta lista."""
    baza = Path(home) / "state.db"
    if not sid or not baza.is_file():
        return []
    try:
        conn = sqlite3.connect(baza.absolute().as_uri() + "?mode=ro", uri=True, timeout=2)
        try:
            return [x for (x,) in conn.execute(
                "WITH RECURSIVE r(id, n) AS (SELECT parent_session_id, 1 FROM sessions WHERE id = ? "
                "UNION SELECT s.parent_session_id, r.n + 1 FROM sessions s JOIN r ON s.id = r.id WHERE r.n < 50) "
                "SELECT id FROM r WHERE id IS NOT NULL ORDER BY n", (sid,))]
        finally:
            conn.close()
    except sqlite3.Error:
        return []


def _modele(argumenty):
    return _modul("jarvo_wiedza_model", "model.py").rownolegle(wywolaj_model, argumenty)


_HERMES = {
    "karta_z_bazy": _karta_z_bazy, "rodowod_sesji": _rodowod_sesji, "czat_sesji": _czat_sesji, "wiersz_czatu": _wiersz_czatu,
    "sesje_czatu": lambda stan: list(_sesje_czatu(stan)),
    "zdarzenie_blokady": lambda *a: _modul("jarvo_cisza_tablicy", "cisza_tablicy.py").zdarzenie(*a),
    "is_autonomous_silence_response": lambda t: _modul("jarvo_cisza_tablicy", "cisza_tablicy.py").cisza(t),
    "model": lambda *a: wywolaj_model(*a), "modele": _modele, "debug": logger.debug,
    "flota_teraz_w_toku": lambda *a: _modul("jarvo_flota_teraz", "flota_teraz.py").odczyt(*a),
}


def _hak(nazwa, **args):
    return _rdzen(_HERMES, "hak", home=str(_hermes_home()), nazwa=nazwa, args=args)


globals().update(_rdzen({}, "stale_hakow"))


def prompt_rutyny(tekst):
    return _rdzen({}, "prompt_rutyny", tekst=tekst)


def orzeczenia_obowiazujace(sk, pliki):
    return tuple(_rdzen({}, "orzeczenia_obowiazujace", skarbiec=sk.root, stan=sk.stan, pliki=pliki))


def _dosc_tresci(teksty):
    return _hak("dosc_tresci", teksty=teksty)


def _zapis_rozmowy(messages, agent, od_tury=0, czasy=None):
    return tuple(_hak("zapis_rozmowy", messages=messages, agent=agent, od_tury=od_tury, czasy=czasy))


def _nadawca(tekst):
    return _hak("nadawca", tekst=tekst)


def _kontrola_zasad(wyciag, wiadomosci):
    return _hak("kontrola_zasad", wyciag=wyciag, wiadomosci=wiadomosci)


class SkarbiecProvider(MemoryProvider):
    def __init__(self):
        self._id = None
        self._stop = threading.Event()

    @property
    def name(self):
        return NAZWA

    def is_available(self):
        return True

    def unavailable_reason(self):
        return ""

    def initialize(self, session_id, **kwargs):
        if self._id is not None:
            self.shutdown()
        kontekst = kwargs.get("agent_context") or "primary"
        self._id = _rdzen(_HERMES, "init", home=str(kwargs.get("hermes_home") or _hermes_home()),
                          sid=session_id or "", kontekst=kontekst, platforma=kwargs.get("platform") or "")
        if kontekst == "primary":
            self._stop = threading.Event()
            stop, uchwyt = self._stop, self._id

            def cisza():
                while not stop.wait(60):
                    try:
                        _rdzen(_HERMES, "profil", id=uchwyt, nazwa="krok_ciszy", args={})
                    except Exception as e:
                        logger.warning("jarvo-wiedza: pętla ciszy: %s", e)

            spawn_context_thread(cisza, name="jarvo-wiedza-cisza").start()

    def shutdown(self):
        self._stop.set()
        if self._id is not None:
            _rdzen(_HERMES, "shutdown", id=self._id)
            self._id = None

    def _metoda(self, nazwa, **args):
        return _rdzen(_HERMES, "profil", id=self._id, nazwa=nazwa, args=args)

    def _tekst_zapytania(self, query):
        return tuple(self._metoda("tekst_zapytania", query=query))

    def _obieg_ciszy(self, teraz=None):
        self._metoda("obieg_ciszy", teraz=teraz)

    def _sesje_po_ciszy(self, teraz=None):
        return self._metoda("sesje_po_ciszy", teraz=teraz)

    def _plik_bufora(self, sid):
        plik = self._metoda("plik_bufora", sid=sid)
        return Path(plik) if plik else None

    def on_session_switch(self, new_session_id, **kwargs):
        self._metoda("on_session_switch", new_session_id=new_session_id)

    def system_prompt_block(self):
        return self._metoda("system_prompt_block")

    def on_turn_start(self, turn_number, message, **kwargs):
        self._metoda("on_turn_start", message=message)

    def prefetch(self, query, *, session_id=""):
        if not query or is_trivial_prompt(query):
            return ""
        return self._metoda("prefetch", query=query, session_id=session_id)

    def get_tool_schemas(self):
        if self._id is None:
            return _rdzen(_HERMES, "schemas", home=str(_hermes_home()))
        return self._metoda("get_tool_schemas")

    def handle_tool_call(self, tool_name, args, **kwargs):
        wynik = self._metoda("handle_tool_call", tool_name=tool_name, args=args)
        return json.dumps(wynik, ensure_ascii=False)

    def on_memory_write(self, action, target, content, metadata=None):
        self._metoda("on_memory_write")

    def sync_turn(self, user_content, assistant_content, *, session_id="", messages=None, **kwargs):
        self._metoda("sync_turn", user_content=user_content, assistant_content=assistant_content,
                     session_id=session_id, messages=messages)

    def on_session_end(self, messages):
        self._metoda("on_session_end", messages=messages)

    def on_pre_compress(self, messages):
        return self._metoda("on_pre_compress", messages=messages)


# ---- szukanie w czasie pisania (docs/WIEDZA.md §7): szkic z panelu, tylko w pamięci procesu bramy
CZAS_WYBORU_S = 8
WAZNOSC_SZKICU_S = 60
_PISANIE: Dict[str, asyncio.Task] = {}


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
        _rdzen({}, "szkic.wybor", klucz=klucz, nr=nr, odpowiedz=numery)


async def _szkic(zakres, home, klucz, nr, tekst):
    """Szybkie szukanie, potem wybór modelem; nowszy szkic tego samego okna przerywa poprzedni."""
    try:
        with zakres:
            pytanie = await asyncio.to_thread(_rdzen, {}, "szkic.nowy", home=home, klucz=klucz, nr=nr, tekst=tekst)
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
        logger.debug("jarvo-wiedza: szukanie w czasie pisania: %s", type(e).__name__)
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
        asyncio.get_running_loop().call_later(WAZNOSC_SZKICU_S + 1, _rdzen, {}, "szkic.sprzatnij")
        return web.Response(status=204)

    app.router.add_post("/jarvo/szkic", szkic)


def karta_zamknieta(task_id="", profile_name="", board="", assignee="", run_id=None, summary="", **_):
    _hak("karta_zamknieta", task_id=task_id, profile_name=profile_name, board=board,
         assignee=assignee, run_id=run_id, summary=summary)


def tik_kompilacji(**_):
    spawn_context_thread(lambda: _hak("tik_kompilacji"), name="jarvo-wiedza-kompilacja").start()


def straznik(tool_name="", args=None, task_id="", session_id="", turn_id="", **_):
    return _hak("straznik", tool_name=tool_name, args=args, task_id=task_id, session_id=session_id, turn_id=turn_id)


def blokada_przed_tura(session_id="", turn_id="", user_message=None, **_):
    return _hak("blokada_przed_tura", session_id=session_id, turn_id=turn_id, user_message=user_message)


def odpowiedz_na_brief(user_message=None, conversation_history=None, session_id="", **_):
    return _hak("odpowiedz_na_brief", user_message=user_message, conversation_history=conversation_history,
                session_id=session_id)


def teraz_we_flocie(session_id="", **_):
    return _hak("teraz_we_flocie", session_id=session_id)


def blokada_bez_ciszy(response_text=None, session_id="", turn_id="", **_):
    return _hak("blokada_bez_ciszy", response_text=response_text, session_id=session_id, turn_id=turn_id)


def przypomnienie_bledu(tool_name="", result=None, status="", session_id="", task_id="", **_):
    if isinstance(result, str):
        return _hak("przypomnienie_bledu", tool_name=tool_name, result=result, status=status,
                    session_id=session_id, task_id=task_id)
    return None


def register(ctx) -> None:
    """Wołane przez plugins/memory (aktywacja `memory.provider`) i przez ogólnego menedżera wtyczek (`plugins.enabled`)."""
    ctx.register_memory_provider(SkarbiecProvider())
    try:
        ctx.register_platform_handler("api_server", trasa_szkicu)
    except Exception as e:
        logger.debug("jarvo-wiedza: szukanie w czasie pisania niedostępne: %s", e)
    try:
        ctx.register_hook("kanban_task_completed", karta_zamknieta)
    except Exception as e:
        logger.debug("jarvo-wiedza: hak kanbana nie zarejestrowany: %s", e)
    try:
        ctx.register_hook("on_kanban_dispatch_tick", tik_kompilacji)
    except Exception as e:
        logger.debug("jarvo-wiedza: harmonogram kompilacji nie zarejestrowany: %s", e)
    try:
        ctx.register_hook("pre_tool_call", straznik)
    except Exception as e:
        logger.debug("jarvo-wiedza: strażnik narzędzi nie zarejestrowany: %s", e)
    for hak, funkcja in (("pre_llm_call", blokada_przed_tura), ("pre_llm_call", odpowiedz_na_brief),
                         ("pre_llm_call", teraz_we_flocie), ("transform_llm_output", blokada_bez_ciszy)):
        try:
            ctx.register_hook(hak, funkcja)
        except Exception as e:
            logger.debug("jarvo-wiedza: %s nie zarejestrowany: %s", hak, e)
    try:
        ctx.register_hook("transform_tool_result", przypomnienie_bledu)
    except Exception as e:
        logger.debug("jarvo-wiedza: księga błędów nie zarejestrowana: %s", e)
    try:
        _modul("jarvo_czuwanie", "czuwanie.py").zarejestruj(ctx)
    except Exception as e:
        logger.debug("jarvo-wiedza: czuwanie nie zarejestrowane: %s", e)
    try:
        ctx.register_auxiliary_task(ZADANIE_AUX, display_name="Skarbiec wiedzy", description="wyciągi z rozmów i kompilacja skarbca (główny model)")
    except Exception as e:
        logger.debug("jarvo-wiedza: zadanie pomocnicze: %s", e)
