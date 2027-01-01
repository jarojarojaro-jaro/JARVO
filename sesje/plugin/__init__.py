"""Wtyczka jarvo-sesje: wsparcie panelu HQ w procesie bramy Hermesa.

- Wczesny import `openai` przy starcie bramy (zapobiega zakleszczeniu importu w wątkach tur).
- `wycisz_budzenia_panelu`: budzenia kanbana sesji panelu (`api_server`) obsługuje panel HQ, nie brama Hermesa.
- `wlacz_strumien_panelu` i `wlacz_argumenty_na_zywo`: delty myślenia, kod pisany w argumentach narzędzi, tempo tury
  i strażnik pętli powtórzeń w `/v1/runs/{id}/events`.
- `zapisz_cele_delegacji`: pełne cele podagentów w `jarvo-cele.json`.
"""

from __future__ import annotations

import asyncio
import itertools
import json
import logging
import os
import re
import threading
import time
from collections import deque
from contextlib import contextmanager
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
    import sqlite3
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
MYSL_KOALESCENCJA_S = 0.032
ARGUMENTY_KOALESCENCJA_S = 0.032     # kod pisany narzędziem: najwyżej ok. 30 paczek na sekundę
TEMPO_ODSTEP_S = 1.0                 # `run.tempo` najwyżej raz na sekundę
TEMPO_OKNO_S = 2.0                   # t/s liczone z kawałków ostatnich 2 s
TEMPO_MIN_S = 0.25                   # t/s z okna co najmniej 0,25 s (dwa kawałki w jednym pakiecie dawały tysiące t/s)
_PETLE_ZAMEK = threading.Lock()
_PETLE_PRZEBIEGOW: dict[str, Any] = {}
_PRZEBIEGI_SESJI: dict[tuple[int, str, str], tuple[Any, Any]] = {}  # właściciel, sesja, przyjęcie do kolejki
_WATEK_STRUMIENIA = threading.local()  # odbiorca kawałków argumentów w wątku, który czyta strumień modelu
_NUMERY_AKUMULATOROW = itertools.count(1)

# Strażnik pętli (12.12, post o Qwen4: powtarzanie tych samych zdań i „Actually…” do końca okna). Hermes sprawdza
# powtórzenia tylko przy ucięciu odpowiedzi (`finish_reason=length`) i przy przerwaniu, a serwer lokalny bez
# `max_tokens` liczy do końca okna (450 tys. tokenów). Myśl i tekst odpowiedzi (nie kod narzędzi: ten bywa słusznie
# powtarzalny) sprawdzane co PETLA_CO znaków na ostatnich PETLA_OKNO znakach tą samą miarą Hermesa
# (`is_runaway_repetition`) i ostrzej: najwyżej PETLA_ROZNE_LINIE różnych linii. Trafienie przerywa turę.
PETLA_OKNO = 8000
PETLA_CO = 2000
PETLA_ROZNE_LINIE = 0.2

KLUCZE_KODU = ("content", "new_string", "patch", "code", "command")   # write_file, patch, execute_code, terminal
KLUCZE_SCIEZKI = ("path", "file_path")
_UCIECZKI = {"n": "\n", "t": "\t", "r": "\r", "b": "\b", "f": "\f"}


class ArgumentyNaZywo:
    """Przyrostowy odczyt argumentów narzędzia, które model pisze jako tekst JSON w kawałkach dowolnej długości.
    `karm(kawalek)` zwraca nowy fragment pierwszej treści z KLUCZE_KODU na najwyższym poziomie obiektu (po zdjęciu
    ucieczek JSON, także par zastępczych \\uD83D\\uDE00 rozdzielonych między kawałki); `sciezka` to wartość klucza
    z KLUCZE_SCIEZKI, gdy jest już domknięta. Bez parsowania całości od nowa: koszt liniowy w długości argumentów."""

    __slots__ = ("glebokosc", "w_napisie", "czeka_klucz", "to_klucz", "bufor_klucza", "klucz", "cel", "ucieczka",
                 "wysoki", "klucz_kodu", "bufor_sciezki", "sciezka")

    def __init__(self) -> None:
        self.glebokosc = 0
        self.w_napisie = False
        self.czeka_klucz = False
        self.to_klucz = False
        self.bufor_klucza: list[str] = []
        self.klucz: str | None = None
        self.cel: str | None = None          # "kod" | "sciezka" | None: dokąd idą znaki bieżącego napisu
        self.ucieczka: str | None = None     # None, "" po odwrotnym ukośniku, "uXXXX" w trakcie \u
        self.wysoki: int | None = None       # pierwsza połowa pary zastępczej
        self.klucz_kodu: str | None = None
        self.bufor_sciezki: list[str] = []
        self.sciezka: str | None = None

    def _znak(self, ch: str, out: list[str]) -> None:
        if self.to_klucz:
            self.bufor_klucza.append(ch)
        elif self.cel == "kod":
            out.append(ch)
        elif self.cel == "sciezka" and len(self.bufor_sciezki) < 1000:
            self.bufor_sciezki.append(ch)

    def karm(self, kawalek: str) -> str:
        out: list[str] = []
        for c in kawalek:
            if self.w_napisie:
                if self.ucieczka is not None:
                    if self.ucieczka == "":
                        if c == "u":
                            self.ucieczka = "u"
                            continue
                        self.ucieczka = None
                        self._para_bez_drugiej(out)
                        self._znak(_UCIECZKI.get(c, c), out)
                        continue
                    self.ucieczka += c
                    if len(self.ucieczka) < 5:
                        continue
                    try:
                        kod = int(self.ucieczka[1:], 16)
                    except ValueError:
                        kod = 0xFFFD
                    self.ucieczka = None
                    if 0xD800 <= kod < 0xDC00:
                        self._para_bez_drugiej(out)
                        self.wysoki = kod
                        continue
                    if 0xDC00 <= kod < 0xE000:
                        ch = chr(0x10000 + ((self.wysoki - 0xD800) << 10) + (kod - 0xDC00)) if self.wysoki else "\ufffd"
                        self.wysoki = None
                    else:
                        self._para_bez_drugiej(out)
                        ch = chr(kod)
                    self._znak(ch, out)
                    continue
                if c == "\\":
                    self.ucieczka = ""
                    continue
                self._para_bez_drugiej(out)
                if c == '"':
                    self.w_napisie = False
                    if self.to_klucz:
                        self.klucz = "".join(self.bufor_klucza)
                        self.to_klucz = False
                    elif self.cel == "sciezka":
                        self.sciezka = "".join(self.bufor_sciezki)
                    self.cel = None
                    continue
                self._znak(c, out)
                continue
            if c == '"':
                self.w_napisie = True
                self.to_klucz = self.glebokosc == 1 and self.czeka_klucz
                if self.to_klucz:
                    self.bufor_klucza = []
                elif self.glebokosc == 1:
                    if self.klucz in KLUCZE_KODU and self.klucz_kodu in (None, self.klucz):
                        self.klucz_kodu = self.klucz
                        self.cel = "kod"
                    elif self.klucz in KLUCZE_SCIEZKI and self.sciezka is None:
                        self.cel = "sciezka"
                        self.bufor_sciezki = []
            elif c in "{[":
                self.glebokosc += 1
                self.czeka_klucz = c == "{" and self.glebokosc == 1
            elif c in "}]":
                self.glebokosc -= 1
            elif self.glebokosc == 1 and c == ":":
                self.czeka_klucz = False
            elif self.glebokosc == 1 and c == ",":
                self.czeka_klucz = True
        return "".join(out)

    def _para_bez_drugiej(self, out: list[str]) -> None:
        if self.wysoki is not None:              # pierwsza połowa pary bez drugiej: znak zastępczy zamiast połowy
            self.wysoki = None
            self._znak("\ufffd", out)


def _miara_petli():
    try:
        from agent.repetition_guard import is_runaway_repetition  # noqa: PLC0415
        return is_runaway_repetition
    except Exception:
        return None


def petla_powtorzen(tekst: str, miara: Any = None) -> bool:
    """Ogon myśli albo odpowiedzi to pętla: miara Hermesa (`is_runaway_repetition`: powtórzone okna 60 znaków pokrywają
    połowę tekstu) i najwyżej PETLA_ROZNE_LINIE różnych linii, gdy linii jest co najmniej 10."""
    miara = miara or _miara_petli()
    if miara is None or len(tekst) < PETLA_OKNO or not miara(tekst):
        return False
    linie = [x.strip() for x in tekst.splitlines() if x.strip()]
    return len(linie) < 10 or len(set(linie)) <= len(linie) * PETLA_ROZNE_LINIE


def _tokeny_sesji(agent: Any) -> int:
    try:
        return int(getattr(agent, "session_completion_tokens", 0) or 0)
    except (TypeError, ValueError):
        return 0


def _podlacz_strumien_przebiegu(adapter: Any, run: Any, agent: Any, loop: Any) -> Any:
    """Podpina `reasoning_callback` i `tool_gen_callback` na agencie `/v1/runs`, żeby kolejka SSE przebiegu
    dostawała delty myślenia (`reasoning.delta`, łączone co MYSL_KOALESCENCJA_S), start generowania argumentów
    narzędzia (`tool.generating`), kod pisany w argumentach (`tool.args`: tekst bez ucieczek JSON, łączony co
    ARGUMENTY_KOALESCENCJA_S, z akumulatora z `wlacz_argumenty_na_zywo`) i tempo tej tury (`run.tempo`: tokeny
    i t/s z własnego strumienia, nie z liczników serwera wspólnych dla wszystkich rozmów).
    Zwraca funkcję `fluszuj` do wywołania w `finally`."""
    run_id = getattr(run, "run_id", None)
    put = getattr(run, "put_event", None)
    if not run_id or not callable(put) or loop is None or agent is None:
        return lambda: None

    zamek = threading.Lock()
    bufor: list[str] = []
    zaplanowane = [False]
    ostatnie_t = [0.0]
    arg_bufor: dict[str, dict[str, Any]] = {}       # slot -> {"tool", "kawalki", "path"}
    arg_zaplanowane = [False]
    arg_ostatnie_t = [0.0]
    parsery: dict[str, ArgumentyNaZywo] = {}
    baza_tokenow = _tokeny_sesji(agent)
    tempo: dict[str, Any] = {"sesja": baza_tokenow, "wywolanie": 0, "okno": deque(), "wyslane": 0.0}
    straz: dict[str, Any] = {"mysl": "", "tekst": "", "od_mysl": 0, "od_tekst": 0, "przerwana": False}

    def _pilnuj_petli(gdzie: str, delta: str) -> None:
        """Myśl albo tekst odpowiedzi: przy pętli powtórzeń jedno zdarzenie `run.petla` i przerwanie tury."""
        with zamek:
            if straz["przerwana"]:
                return
            ogon = (straz[gdzie] + delta)[-PETLA_OKNO:]
            straz[gdzie] = ogon
            straz[f"od_{gdzie}"] += len(delta)
            if straz[f"od_{gdzie}"] < PETLA_CO:
                return
            straz[f"od_{gdzie}"] = 0
        if not petla_powtorzen(ogon):
            return
        przerwij = getattr(agent, "interrupt", None)
        if not callable(przerwij):
            return
        with zamek:
            if straz["przerwana"]:
                return
            straz["przerwana"] = True
        try:                                          # najpierw przerwanie, krok w panelu dopiero, gdy weszło
            przerwij()
        except Exception:
            logger.debug("jarvo-sesje: przerwanie pętli nie weszło", exc_info=True)
            with zamek:
                straz["przerwana"] = False
            return
        logger.warning("jarvo-sesje: pętla powtórzeń w %s przebiegu %s, przerwana tura", gdzie, run_id)
        _fluszuj()
        _wyslij({"event": "run.petla", "run_id": run_id, "timestamp": time.time(), "gdzie": gdzie,
                 "probka": ogon[-200:]})

    def _wyslij(ev: dict[str, Any]) -> None:
        if run_id not in (getattr(adapter, "_run_streams", None) or ()):
            return
        try:
            loop.call_soon_threadsafe(put, ev)
        except Exception:
            pass

    def _fluszuj() -> None:
        with zamek:
            zaplanowane[0] = False
            if not bufor:
                return
            tekst = "".join(bufor)
            bufor.clear()
            ostatnie_t[0] = time.monotonic()
            _wyslij({"event": "reasoning.delta", "run_id": run_id, "timestamp": time.time(), "delta": tekst})

    def _fluszuj_argumenty() -> None:
        # wyjęcie z bufora i zakolejkowanie pod jednym zamkiem: woła i pętla (call_later), i wątek strumienia
        # (przed tool.started), więc bez tego dwie paczki mogłyby dojść do panelu w odwrotnej kolejności
        with zamek:
            arg_zaplanowane[0] = False
            if not arg_bufor:
                return
            paczki = list(arg_bufor.items())
            arg_bufor.clear()
            arg_ostatnie_t[0] = time.monotonic()
            teraz = time.time()
            for slot, b in paczki:
                ev: dict[str, Any] = {"event": "tool.args", "run_id": run_id, "timestamp": teraz, "tool": b["tool"],
                                      "slot": slot, "delta": "".join(b["kawalki"])}
                if b.get("path"):
                    ev["path"] = b["path"]
                _wyslij(ev)

    def _licz(ile: int = 1) -> None:
        """Kawałek strumienia modelu (tekst, myśl albo argument): tokeny tej tury = tokeny zakończonych wywołań
        (`session_completion_tokens` od startu tury) + kawałki bieżącego wywołania; t/s z ostatnich TEMPO_OKNO_S."""
        teraz = time.monotonic()
        sesja = _tokeny_sesji(agent)
        wynik = None
        with zamek:
            if sesja != tempo["sesja"]:                 # skończyło się wywołanie modelu: nowe liczenie i strażnik
                tempo["sesja"], tempo["wywolanie"] = sesja, 0
                straz.update(mysl="", tekst="", od_mysl=0, od_tekst=0)
            tempo["wywolanie"] += ile
            okno = tempo["okno"]
            okno.append(teraz)
            while teraz - okno[0] > TEMPO_OKNO_S:
                okno.popleft()
            if teraz - tempo["wyslane"] >= TEMPO_ODSTEP_S and len(okno) >= 2 and okno[-1] - okno[0] >= TEMPO_MIN_S:
                tempo["wyslane"] = teraz
                wynik = {"tokeny": max(0, sesja - baza_tokenow) + tempo["wywolanie"],
                         "tps": round((len(okno) - 1) / (okno[-1] - okno[0]), 1)}
        if wynik is not None:
            _wyslij({"event": "run.tempo", "run_id": run_id, "timestamp": time.time(), **wynik})

    def _na_argumenty(slot: str, narzedzie: str, kawalek: str) -> None:
        """Kawałek argumentów narzędzia z akumulatora Hermesa (wątek strumienia modelu)."""
        if not isinstance(kawalek, str) or not kawalek:
            return
        _licz()
        with zamek:
            parser = parsery.get(slot)
            if parser is None:
                parser = parsery[slot] = ArgumentyNaZywo()
            znana = parser.sciezka
            kod = parser.karm(kawalek)
            nowa_sciezka = parser.sciezka if parser.sciezka is not None and znana is None else None
            if not kod and nowa_sciezka is None:
                return
            b = arg_bufor.setdefault(slot, {"tool": "", "kawalki": [], "path": None})
            if narzedzie:
                b["tool"] = narzedzie
            if kod:
                b["kawalki"].append(kod)
            if nowa_sciezka:
                b["path"] = nowa_sciezka
            if arg_zaplanowane[0]:
                return
            arg_zaplanowane[0] = True
            zwloka = max(ARGUMENTY_KOALESCENCJA_S - (time.monotonic() - arg_ostatnie_t[0]), 0.0)
        try:
            loop.call_soon_threadsafe(loop.call_later, zwloka, _fluszuj_argumenty)
        except Exception:
            _fluszuj_argumenty()

    orig_reasoning = getattr(agent, "reasoning_callback", None)
    orig_tool_gen = getattr(agent, "tool_gen_callback", None)
    orig_stream = getattr(agent, "stream_delta_callback", None)
    postepy = {}

    def _na_mysl(delta: Any) -> None:
        if callable(orig_reasoning):
            try:
                orig_reasoning(delta)
            except Exception:
                pass
        if not isinstance(delta, str) or not delta:
            return
        _licz()
        _pilnuj_petli("mysl", delta)
        with zamek:
            bufor.append(delta)
            if zaplanowane[0]:
                return
            pozostalo = MYSL_KOALESCENCJA_S - (time.monotonic() - ostatnie_t[0])
            zaplanowane[0] = True
        if pozostalo <= 0:
            _fluszuj()
        else:
            try:
                loop.call_soon_threadsafe(loop.call_later, pozostalo, _fluszuj)
            except Exception:
                _fluszuj()

    def _na_narzedzie(tool_name: Any) -> None:
        nazwa = str(tool_name or "").strip()
        if nazwa:
            _fluszuj()
            _wyslij({"event": "tool.generating", "run_id": run_id, "timestamp": time.time(), "tool": nazwa})
            # Hermes wywołuje callback po feed(). Nazwa i początek kodu mogą przyjść w tej samej delcie.
            pierwszy = getattr(_WATEK_STRUMIENIA, "pierwszy", None)
            if pierwszy is not None:
                _WATEK_STRUMIENIA.pierwszy = None
                _na_argumenty(*pierwszy)
        if callable(orig_tool_gen):
            try:
                orig_tool_gen(tool_name)
            except Exception:
                pass

    def _czyta(dane: dict) -> None:
        ile, razem = dane.get("processed"), dane.get("total")
        if type(ile) is int and type(razem) is int and 0 <= ile <= razem and razem > 0:
            _wyslij({"event": "run.prefill", "run_id": run_id, "timestamp": time.time(),
                     "processed": ile, "total": razem})

    agent.reasoning_callback = _na_mysl
    agent.tool_gen_callback = _na_narzedzie
    agent._jarvo_argumenty = _na_argumenty
    agent._jarvo_czyta = _czyta
    agent._jarvo_przebieg = (run, loop)
    if callable(orig_stream):
        def _tekst_po_mysli(delta: Any) -> Any:
            if delta:
                _licz()
                _fluszuj()
                if isinstance(delta, str):
                    _pilnuj_petli("tekst", delta)
            return orig_stream(delta)
        agent.stream_delta_callback = _tekst_po_mysli
    def _przed_startem(callback):
        def _postep_po_mysli(*a: Any, **kw: Any) -> Any:
            _fluszuj()
            _fluszuj_argumenty()
            return callback(*a, **kw)
        return _postep_po_mysli

    for pole in ("tool_start_callback", "tool_progress_callback"):
        callback = getattr(agent, pole, None)
        if callable(callback):
            postepy[pole] = callback
            setattr(agent, pole, _przed_startem(callback))

    def _odlacz() -> None:
        # Hermes może uruchomić kolejną turę na tym agencie poza panelem.
        agent.reasoning_callback = orig_reasoning
        agent.tool_gen_callback = orig_tool_gen
        if callable(orig_stream):
            agent.stream_delta_callback = orig_stream
        for pole, callback in postepy.items():
            setattr(agent, pole, callback)
        del agent._jarvo_argumenty, agent._jarvo_przebieg, agent._jarvo_czyta
        _fluszuj()
        _fluszuj_argumenty()
    return _odlacz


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
                klucz = f"{numer}.{slot}"
                if nazwa is not None:
                    _WATEK_STRUMIENIA.pierwszy = (klucz, nazwa, kawalek)
                else:
                    odbiorca(klucz, str((wpis.get("function") or {}).get("name") or ""), kawalek)
            except Exception:
                logger.debug("jarvo-sesje: kawałek argumentów narzędzia nie doszedł do panelu", exc_info=True)
            return nazwa

    def _cc_owiniety(self: Any, *a: Any, **kw: Any) -> Any:
        poprzedni = getattr(_WATEK_STRUMIENIA, "odbiorca", None)
        pierwszy = getattr(_WATEK_STRUMIENIA, "pierwszy", None)
        _WATEK_STRUMIENIA.pierwszy = None
        _WATEK_STRUMIENIA.odbiorca = getattr(getattr(self, "agent", None), "_jarvo_argumenty", None)
        try:
            return oryg_cc(self, *a, **kw)
        finally:
            _WATEK_STRUMIENIA.odbiorca = poprzedni
            _WATEK_STRUMIENIA.pierwszy = pierwszy

    pobierz = getattr(wolanie, "_take_chunk", None)
    if callable(pobierz):
        def _paczka(self, diag, chunk, llamacpp):
            # Hermes rozpoznaje ramki postępu po nazwie dostawcy. Local AI ma własną nazwę.
            czyta = getattr(self.agent, "_jarvo_czyta", None)
            extra = getattr(chunk, "model_extra", None)
            if czyta and isinstance(extra, dict) and "prompt_progress" in extra:
                if pobierz(self, diag, chunk, True):
                    czyta(self.prompt_progress["progress"])
                    return True
                return False
            return pobierz(self, diag, chunk, llamacpp)
        wolanie._take_chunk = _paczka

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

    @contextmanager
    def _strumien(agent, para):
        odlacz = None
        if para:
            run, loop, adapter = para
            try:
                odlacz = _podlacz_strumien_przebiegu(adapter, run, agent, loop)
            except Exception:
                logger.warning("jarvo-sesje: nie udało się podłączyć strumienia", exc_info=True)
        try:
            yield
        finally:
            if odlacz is not None:
                try:
                    odlacz()
                except Exception:
                    logger.warning("jarvo-sesje: nie udało się odłączyć strumienia", exc_info=True)

    def _tura_owinieta(self: Any, agent: Any, *args: Any, **kwargs: Any) -> Any:
        para = None
        try:
            wpis = _przebieg_tury(getattr(self, "_approval_owner", None))
            if wpis:
                para = (*wpis, wpis[0].owner)
        except (AttributeError, KeyError, TypeError, ValueError):
            logger.warning("jarvo-sesje: nieznany właściciel tury", exc_info=True)
        with _strumien(agent, para):
            return oryg_tura(self, agent, *args, **kwargs)

    def _sync_owiniety(self: Any, run: Any, agent: Any, *args: Any, **kwargs: Any) -> Any:
        with _PETLE_ZAMEK:
            loop = _PETLE_PRZEBIEGOW.get(getattr(run, "run_id", None))
        with _strumien(agent, (run, loop, self) if loop else None):
            return oryg_sync(self, run, agent, *args, **kwargs)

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

def wlacz_brak_sieci(modul: Any = None) -> bool:
    """Bez sieci Hermes czeka z turą do 6 godzin i mówi o tym tylko w swoim statusie, którego `/v1/runs` nie niesie:
    owija `agent.turn_recovery_autorecover._announce_wait`, żeby panel dostał `run.bez_sieci` bieżącej tury.
    True = nałożono (idempotentne)."""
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
            run, loop = getattr(agent, "_jarvo_przebieg", None) or (None, None)
            if run is not None:
                loop.call_soon_threadsafe(
                    run.put_event, {"event": "run.bez_sieci", "run_id": run.run_id, "timestamp": time.time()})
        except Exception:
            logger.debug("jarvo-sesje: brak sieci nie doszedł do panelu", exc_info=True)
        return oryg(agent, *a, **kw)
    setattr(_owiniete, ZNACZNIK_STRUMIEN, True)
    modul._announce_wait = _owiniete
    return True


PLIK_CELOW_DELEGACJI = "jarvo-cele.json"


def _katalog_delegacji(did: str) -> Path | None:
    if not re.fullmatch(r"deleg_[0-9a-f]{6,32}", did or ""):
        return None
    try:
        from tools.delegation_live_log import live_transcript_root  # noqa: PLC0415
    except Exception:
        return None
    return Path(live_transcript_root()) / did


def zapisz_cele_delegacji(args: Any, result: Any) -> Path | None:
    """Pełne cele i konteksty podagentów w katalogu ich delegacji (`jarvo-cele.json`): manifest Hermesa ucina cel do
    300 znaków, a 12.12 trzy cele Jarva różniły się dopiero dalej, więc panel pokazywał trzy takie same wiersze."""
    try:
        dane = json.loads(result) if isinstance(result, str) else result
        args = json.loads(args) if isinstance(args, str) else args
    except ValueError:
        logger.debug("jarvo-sesje: delegate_task bez czytelnego wyniku albo argumentów")
        return None
    if not isinstance(dane, dict) or not isinstance(args, dict):
        return None
    katalog = _katalog_delegacji(str(dane.get("delegation_id") or ""))
    zadania = args.get("tasks") if isinstance(args.get("tasks"), list) else [args]
    cele = [{"cel": str(t.get("goal") or ""), "kontekst": str(t.get("context") or "")}
            for t in zadania if isinstance(t, dict)]
    if katalog is None or not katalog.is_dir() or not cele:
        return None
    plik = katalog / PLIK_CELOW_DELEGACJI
    tmp = plik.with_suffix(".tmp")
    try:
        tmp.write_text(json.dumps({"zadania": cele}, ensure_ascii=False), encoding="utf-8")
        os.replace(tmp, plik)
    except OSError:
        logger.debug("jarvo-sesje: cele delegacji nie zapisane", exc_info=True)
        return None
    return plik


def hak_po_narzedziu(tool_name: str = "", args: Any = None, result: Any = None, **_kw: Any) -> None:
    if tool_name == "delegate_task":
        zapisz_cele_delegacji(args, result)


def register(ctx) -> None:
    """Zwykła wtyczka hosta bramy: rejestrowana przy starcie bramy."""
    ctx.register_hook("post_tool_call", hak_po_narzedziu)
    if hasattr(ctx, "register_platform_handler"):
        from .dopiski import trasa_dopisku
        ctx.register_platform_handler("api_server", trasa_dopisku)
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
