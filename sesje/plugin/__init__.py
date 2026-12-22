"""Wtyczka jarvo-sesje: cienki styk Hermesa z logiką w Ruście (`jarvo-sesje-wtyczka`).

W Pythonie zostaje tylko to, co musi żyć w procesie Hermesa:
- wczesny import `openai` przy starcie bramy (zapobiega zakleszczeniu importu w wątkach tur),
- podmiana funkcji Hermesa (`wycisz_budzenia_panelu`, `wlacz_strumien_panelu`, `wlacz_argumenty_na_zywo`),
- wywołania obiektów Hermesa (`loop.call_soon_threadsafe`, `agent.interrupt`, `sqlite3` na `rozmowy.db`
  zgodnie z zasadą jednego silnika SQLite w procesie, `live_transcript_root`, `is_runaway_repetition`),
- `register`.

Parser `ArgumentyNaZywo`, składanie i dzielenie delt, tempo tury, strażnik pętli powtórzeń, decyzja
`sesja_panelu_kanbana` oraz treść i atomowy zapis `jarvo-cele.json` działają w Ruście pod uchwytem
przebiegu zwalnianym zawsze w `finally` (także przy wyjątku i anulowaniu).
"""

from __future__ import annotations

import asyncio
import ctypes as c
import itertools
import json
import logging
import os
import struct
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

_REPO = os.environ.get("JARVO_REPO") or str(Path(__file__).resolve().parents[2])
if _REPO not in sys.path:
    sys.path.append(_REPO)

from jarvo.wtyczki import sesje as _sesje_hak, sesje_abi as _sesje_abi  # noqa: E402

_ABI = _sesje_abi()
logger = logging.getLogger(__name__)

ZNACZNIK_BUDZEN = "_jarvo_panel_budzenia"
ZNACZNIK_STRUMIEN = "_jarvo_panel_strumien"
MYSL_KOALESCENCJA_S = 0.032
ARGUMENTY_KOALESCENCJA_S = 0.032     # kod pisany narzędziem: najwyżej ok. 30 paczek na sekundę
ARGUMENTY_MIN_ZWLOKA_S = 0.004       # paczka kodu nigdy przed `tool.generating` tego narzędzia (oba idą przez pętlę)
TEMPO_ODSTEP_S = 1.0                 # `run.tempo` najwyżej raz na sekundę
TEMPO_OKNO_S = 2.0                   # t/s liczone z kawałków ostatnich 2 s
TEMPO_MIN_S = 0.25                   # t/s z okna co najmniej 0,25 s (dwa kawałki w jednym pakiecie dawały tysiące t/s)
PETLA_OKNO = 8000
PETLA_CO = 2000
PETLA_ROZNE_LINIE = 0.2
KLUCZE_KODU = ("content", "new_string", "patch", "code")
KLUCZE_SCIEZKI = ("path", "file_path")
PLIK_CELOW_DELEGACJI = "jarvo-cele.json"

# Próg paczki delt trzymanych w cienkim styku podczas otwartego okna koalescencji.
_BATCH_PROG_DELT = 32
_BATCH_PROG_BAJTOW = 16384

_PETLE_ZAMEK = threading.Lock()
_PETLE_PRZEBIEGOW: dict[str, Any] = {}
_WATEK_STRUMIENIA = threading.local()  # odbiorca kawałków argumentów w wątku, który czyta strumień modelu
_NUMERY_AKUMULATOROW = itertools.count(1)

_PACK_U32 = struct.Struct("<I").pack
_PACK_MYSL = struct.Struct("<BddqI").pack
_PACK_ARG = struct.Struct("<Bddq").pack
_PACK_NAZWA = struct.Struct("<BddI").pack
_PACK_CZAS = struct.Struct("<Bdd").pack
_UNPACK_U32 = struct.Struct("<I").unpack_from
_UNPACK_F64 = struct.Struct("<d").unpack_from
_UNPACK_PETLA = struct.Struct("<BddQB").unpack_from
_UNPACK_TEMPO = struct.Struct("<dqd").unpack_from
_UNPACK_LEN = struct.Struct("<I").unpack_from


def _koduj(tekst: str) -> bytes:
    try:
        return tekst.encode("utf-8")
    except UnicodeEncodeError:
        return tekst.encode("utf-8", "surrogatepass")


def _dekoduj(dane: bytes, ma_surogat: bool) -> str:
    return dane.decode("utf-8", "surrogatepass") if ma_surogat else dane.decode("utf-8")


def _pakuj_bajty(b: bytes) -> bytes:
    return _PACK_U32(len(b)) + b


def _sprawdz_rozmowy_db(db_path: str, chat_id: str) -> bool:
    """Zapytanie SQLite do `rozmowy.db` zostaje po stronie Pythona (zasada jednego silnika SQLite w procesie)."""
    import sqlite3
    try:
        conn = sqlite3.connect(Path(db_path).resolve().as_uri() + "?mode=ro", uri=True, timeout=1.0)
        try:
            return bool(conn.execute("SELECT 1 FROM sesje WHERE sesja_id = ? LIMIT 1", (chat_id,)).fetchone())
        finally:
            conn.close()
    except Exception:
        return False


def sesja_panelu_kanbana(platform: Any, sub: Any, dane: Optional[Path] = None) -> bool:
    """Czy subskrypcja kanbana należy do rozmowy panelu HQ (api_server); decyzja w Ruście."""
    plat_str = str(getattr(platform, "value", platform) or "")
    chat_id = str((sub or {}).get("chat_id") or "") if isinstance(sub, dict) else ""
    return bool(_sesje_hak(
        {"sprawdz_db": _sprawdz_rozmowy_db},
        "sesja_panelu_kanbana",
        platform=plat_str,
        chat_id=chat_id,
        dane=None if dane is None else str(dane),
        env_budzenia=os.environ.get("JARVO_PANEL_BUDZENIA", ""),
        env_hermes_home=os.environ.get("HERMES_HOME"),
    ))


def wycisz_budzenia_panelu(modul: Any = None) -> bool:
    """Owija `gateway.kanban_watchers_notifier._adapter_for_subscription` (idempotentne)."""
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


class ArgumentyNaZywo:
    """Przyrostowy odczyt argumentów narzędzia z niepełnego JSON-a (silnik w Ruście pod uchwytem)."""

    __slots__ = ("_u", "_out_buf", "_out_ptr", "_meta", "_meta_ptr", "_karm_do", "_zwolnij_b")
    _BUF_CAP = 4096

    def __init__(self) -> None:
        u = _ABI.jarvo_sesje_arg_utworz()
        if not u:
            raise RuntimeError("nie utworzono uchwytu ArgumentyNaZywo")
        self._u = int(u)
        self._out_buf = (c.c_char * self._BUF_CAP)()
        self._out_ptr = c.cast(self._out_buf, c.c_void_p).value
        self._meta = (c.c_size_t * 2)()
        self._meta_ptr = c.cast(self._meta, c.POINTER(c.c_size_t))
        self._karm_do = _ABI.jarvo_sesje_arg_karm_do
        self._zwolnij_b = _ABI.jarvo_sesje_bajty_zwolnij

    def karm(self, kawalek: str) -> str:
        if not kawalek:
            return ""
        u = self._u
        if not u:
            raise RuntimeError("uchwyt ArgumentyNaZywo został już zwolniony")
        dane = _koduj(kawalek)
        meta = self._meta
        ptr = self._karm_do(u, dane, len(dane), self._out_ptr, self._BUF_CAP, self._meta_ptr)
        n = meta[0]
        flags = meta[1]
        if flags & 2:
            raise RuntimeError("uchwyt ArgumentyNaZywo nie istnieje")
        if n == 0:
            return ""
        if flags & 4:
            try:
                raw = c.string_at(ptr, n)
                return _dekoduj(raw, bool(flags & 1))
            finally:
                if ptr:
                    self._zwolnij_b(ptr, n)
        return _dekoduj(self._out_buf.raw[:n], bool(flags & 1))

    @property
    def sciezka(self) -> str | None:
        u = self._u
        if not u:
            return None
        out_len = c.c_size_t(0)
        out_flags = c.c_uint8(0)
        ptr = _ABI.jarvo_sesje_arg_sciezka(u, c.byref(out_len), c.byref(out_flags))
        try:
            if not (out_flags.value & 2):
                return None
            if not ptr or out_len.value == 0:
                return ""
            raw = c.string_at(ptr, out_len.value)
            return _dekoduj(raw, bool(out_flags.value & 1))
        finally:
            if ptr:
                self._zwolnij_b(ptr, out_len.value)

    def zamknij(self) -> None:
        u = self._u
        if u:
            self._u = 0
            _ABI.jarvo_sesje_arg_zwolnij(u)

    def __del__(self) -> None:
        u = getattr(self, "_u", 0)
        if u:
            self._u = 0
            try:
                _ABI.jarvo_sesje_arg_zwolnij(u)
            except Exception:
                pass


def _miara_petli():
    try:
        from agent.repetition_guard import is_runaway_repetition  # noqa: PLC0415
        return is_runaway_repetition
    except Exception:
        return None


def petla_powtorzen(tekst: str, miara: Any = None) -> bool:
    """Ogon myśli albo odpowiedzi to pętla; logika i dzielenie linii po stronie Rusta."""
    miara = miara or _miara_petli()
    if miara is None:
        return False
    return bool(_sesje_hak(
        {"miara_petli": lambda t: bool(miara(t))},
        "petla_powtorzen",
        tekst=tekst,
        okno=PETLA_OKNO,
        prog_roznych=PETLA_ROZNE_LINIE,
    ))


def _tokeny_sesji(agent: Any) -> int:
    try:
        return int(getattr(agent, "session_completion_tokens", 0) or 0)
    except (TypeError, ValueError):
        return 0


def _czytaj_wynik(buf: bytes, run_id: str):
    """Rozpakowuje wynik binarny z `jarvo_sesje_karm` / `potwierdz_petle` / `zakoncz`."""
    flags = buf[0]
    pos = 1
    zap_mysl = zap_arg = petla = None
    if flags & 1:
        (zap_mysl,) = _UNPACK_F64(buf, pos)
        pos += 8
    if flags & 2:
        (zap_arg,) = _UNPACK_F64(buf, pos)
        pos += 8
    if flags & 4:
        gdzie, mono, wall, zjedzone, ogon_sur = _UNPACK_PETLA(buf, pos)
        pos += 26
        (ogon_len,) = _UNPACK_LEN(buf, pos)
        pos += 4
        ogon_b = buf[pos:pos + ogon_len]
        pos += ogon_len
        petla = (gdzie, mono, wall, zjedzone, ogon_b, bool(ogon_sur))
    (ile,) = _UNPACK_U32(buf, pos)
    pos += 4
    zdarzenia: list[dict[str, Any]] = []
    for _ in range(ile):
        typ = buf[pos]
        pos += 1
        if typ == 1:
            (ts,) = _UNPACK_F64(buf, pos)
            pos += 8
            sur = bool(buf[pos])
            pos += 1
            (dl,) = _UNPACK_LEN(buf, pos)
            pos += 4
            zdarzenia.append({"event": "reasoning.delta", "run_id": run_id, "timestamp": ts,
                              "delta": _dekoduj(buf[pos:pos + dl], sur)})
            pos += dl
        elif typ == 2:
            (ts,) = _UNPACK_F64(buf, pos)
            pos += 8
            sur = bool(buf[pos])
            pos += 1
            (dl,) = _UNPACK_LEN(buf, pos)
            pos += 4
            zdarzenia.append({"event": "tool.generating", "run_id": run_id, "timestamp": ts,
                              "tool": _dekoduj(buf[pos:pos + dl], sur)})
            pos += dl
        elif typ == 3:
            (ts,) = _UNPACK_F64(buf, pos)
            pos += 8
            f = buf[pos]
            pos += 1
            (tl,) = _UNPACK_LEN(buf, pos)
            pos += 4
            tool = _dekoduj(buf[pos:pos + tl], bool(f & 1))
            pos += tl
            (sl,) = _UNPACK_LEN(buf, pos)
            pos += 4
            slot = _dekoduj(buf[pos:pos + sl], bool(f & 2))
            pos += sl
            (dl,) = _UNPACK_LEN(buf, pos)
            pos += 4
            delta = _dekoduj(buf[pos:pos + dl], bool(f & 4))
            pos += dl
            ev: dict[str, Any] = {"event": "tool.args", "run_id": run_id, "timestamp": ts,
                                  "tool": tool, "slot": slot, "delta": delta}
            if f & 8:
                (pl,) = _UNPACK_LEN(buf, pos)
                pos += 4
                ev["path"] = _dekoduj(buf[pos:pos + pl], bool(f & 16))
                pos += pl
            zdarzenia.append(ev)
        elif typ == 4:
            ts, tokeny, tps = _UNPACK_TEMPO(buf, pos)
            pos += 24
            zdarzenia.append({"event": "run.tempo", "run_id": run_id, "timestamp": ts,
                              "tokeny": tokeny, "tps": tps})
        elif typ == 5:
            (ts,) = _UNPACK_F64(buf, pos)
            pos += 8
            gdzie_b = buf[pos]
            sur = bool(buf[pos + 1])
            pos += 2
            (dl,) = _UNPACK_LEN(buf, pos)
            pos += 4
            zdarzenia.append({"event": "run.petla", "run_id": run_id, "timestamp": ts,
                              "gdzie": "mysl" if gdzie_b == 0 else "tekst",
                              "probka": _dekoduj(buf[pos:pos + dl], sur)})
            pos += dl
    return zdarzenia, zap_mysl, zap_arg, petla, bool(flags & 8), bool(flags & 16)


def _konfig_tablica() -> Any:
    return (c.c_double * 9)(
        float(MYSL_KOALESCENCJA_S),
        float(ARGUMENTY_KOALESCENCJA_S),
        float(ARGUMENTY_MIN_ZWLOKA_S),
        float(TEMPO_ODSTEP_S),
        float(TEMPO_OKNO_S),
        float(TEMPO_MIN_S),
        float(PETLA_OKNO),
        float(PETLA_CO),
        float(PETLA_ROZNE_LINIE),
    )


def _podlacz_strumien_przebiegu(adapter: Any, run: Any, agent: Any, loop: Any) -> Any:
    """Podpina callbacki na agencie `/v1/runs`; stan przebiegu żyje w Ruście pod uchwytem, zwalnianym w `finally`."""
    run_id = getattr(run, "run_id", None)
    put = getattr(run, "put_event", None)
    if not run_id or not callable(put) or loop is None or agent is None:
        return lambda: None

    cfg = _konfig_tablica()
    uchwyt = int(_ABI.jarvo_sesje_utworz(_tokeny_sesji(agent), cfg))
    if not uchwyt:
        raise RuntimeError("nie utworzono uchwytu przebiegu jarvo-sesje")

    zamek = threading.Lock()
    kolejka: list[bytes] = []
    kolejka_bajtow = [0]
    zaplanowane_mysl = [False]
    zaplanowane_arg = [False]
    uchwyt_ref = [uchwyt]
    out_len = c.c_size_t(0)

    def _wyslij(ev: dict[str, Any]) -> None:
        if run_id not in (getattr(adapter, "_run_streams", None) or ()):
            return
        try:
            loop.call_soon_threadsafe(put, ev)
        except Exception:
            pass

    def _obsluguj_wynik(ptr: Any, dl: int, wpisy_reszta: list[bytes] | None = None) -> list[bytes]:
        if not ptr or dl == 0:
            return []
        try:
            raw = c.string_at(ptr, dl)
        finally:
            _ABI.jarvo_sesje_bajty_zwolnij(ptr, dl)
        zdarzenia, zap_mysl, zap_arg, petla, mysl_akt, arg_akt = _czytaj_wynik(raw, run_id)
        with zamek:
            zaplanowane_mysl[0] = mysl_akt
            zaplanowane_arg[0] = arg_akt
        for ev in zdarzenia:
            _wyslij(ev)
        if zap_mysl is not None:
            try:
                loop.call_soon_threadsafe(loop.call_later, zap_mysl, _fluszuj)
            except Exception:
                _fluszuj()
        if zap_arg is not None:
            try:
                loop.call_soon_threadsafe(loop.call_later, zap_arg, _fluszuj_argumenty)
            except Exception:
                _fluszuj_argumenty()
        if petla is not None:
            gdzie_b, mono, wall, zjedzone, ogon_b, ogon_sur = petla
            ogon = _dekoduj(ogon_b, ogon_sur)
            wykryto = False
            if petla_powtorzen(ogon):
                przerwij = getattr(agent, "interrupt", None)
                if callable(przerwij):
                    try:
                        przerwij()
                        wykryto = True
                    except Exception:
                        logger.debug("jarvo-sesje: przerwanie pętli nie weszło", exc_info=True)
            if wykryto:
                logger.warning("jarvo-sesje: pętla powtórzeń w %s przebiegu %s, przerwana tura",
                               "mysl" if gdzie_b == 0 else "tekst", run_id)
            u = uchwyt_ref[0]
            if u:
                p2 = _ABI.jarvo_sesje_potwierdz_petle(
                    u, gdzie_b, mono, wall, ogon_b, len(ogon_b), 1 if wykryto else 0, c.byref(out_len),
                )
                if p2 and out_len.value:
                    _obsluguj_wynik(p2, out_len.value)
            if wpisy_reszta is not None:
                return wpisy_reszta[zjedzone:]
        return []

    def _wyslij_paczke(dodatkowe: bytes | None = None, wymus: bool = False) -> None:
        while True:
            with zamek:
                u = uchwyt_ref[0]
                if not u:
                    kolejka.clear()
                    kolejka_bajtow[0] = 0
                    return
                if not wymus and not dodatkowe and len(kolejka) < _BATCH_PROG_DELT and kolejka_bajtow[0] < _BATCH_PROG_BAJTOW:
                    return
                wpisy = kolejka[:]
                kolejka.clear()
                kolejka_bajtow[0] = 0
                if dodatkowe is not None:
                    wpisy.append(dodatkowe)
                    dodatkowe = None
                if not wpisy:
                    return
                paczka = _PACK_U32(len(wpisy)) + b"".join(wpisy)
                ptr = _ABI.jarvo_sesje_karm(u, paczka, len(paczka), c.byref(out_len))
                dl = out_len.value
            reszta = _obsluguj_wynik(ptr, dl, wpisy)
            if not reszta:
                return
            with zamek:
                kolejka[0:0] = reszta
                kolejka_bajtow[0] += sum(len(x) for x in reszta)
            wymus = True

    def _fluszuj() -> None:
        mono, wall = time.monotonic(), time.time()
        with zamek:
            zaplanowane_mysl[0] = False
        _wyslij_paczke(_PACK_CZAS(6, mono, wall), wymus=True)

    def _fluszuj_argumenty() -> None:
        mono, wall = time.monotonic(), time.time()
        with zamek:
            zaplanowane_arg[0] = False
        _wyslij_paczke(_PACK_CZAS(7, mono, wall), wymus=True)

    def _na_argumenty(slot: str, narzedzie: str, kawalek: str) -> None:
        if not isinstance(kawalek, str) or not kawalek:
            return
        mono, wall = time.monotonic(), time.time()
        sesja = _tokeny_sesji(agent)
        sb, nb, kb = _koduj(slot), _koduj(narzedzie), _koduj(kawalek)
        wpis = _PACK_ARG(3, mono, wall, sesja) + _pakuj_bajty(sb) + _pakuj_bajty(nb) + _pakuj_bajty(kb)
        with zamek:
            if not uchwyt_ref[0]:
                return
            kolejka.append(wpis)
            kolejka_bajtow[0] += len(wpis)
            natychmiast = not zaplanowane_arg[0]
        if natychmiast:
            _wyslij_paczke(wymus=True)
        else:
            _wyslij_paczke()

    orig_reasoning = getattr(agent, "reasoning_callback", None)
    orig_tool_gen = getattr(agent, "tool_gen_callback", None)
    orig_stream = getattr(agent, "stream_delta_callback", None)
    orig_progress = getattr(agent, "tool_progress_callback", None)

    def _na_mysl(delta: Any) -> None:
        if callable(orig_reasoning):
            try:
                orig_reasoning(delta)
            except Exception:
                pass
        if not isinstance(delta, str) or not delta:
            return
        mono, wall = time.monotonic(), time.time()
        sesja = _tokeny_sesji(agent)
        db = _koduj(delta)
        wpis = _PACK_MYSL(1, mono, wall, sesja, len(db)) + db
        with zamek:
            if not uchwyt_ref[0]:
                return
            kolejka.append(wpis)
            kolejka_bajtow[0] += len(wpis)
            natychmiast = not zaplanowane_mysl[0]
        if natychmiast:
            _wyslij_paczke(wymus=True)
        else:
            _wyslij_paczke()

    def _na_narzedzie(tool_name: Any) -> None:
        if callable(orig_tool_gen):
            try:
                orig_tool_gen(tool_name)
            except Exception:
                pass
        nazwa = str(tool_name or "").strip()
        if not nazwa:
            return
        mono, wall = time.monotonic(), time.time()
        nb = _koduj(nazwa)
        _wyslij_paczke(_PACK_NAZWA(4, mono, wall, len(nb)) + nb, wymus=True)

    agent.reasoning_callback = _na_mysl
    agent.tool_gen_callback = _na_narzedzie
    agent._jarvo_argumenty = _na_argumenty
    if callable(orig_stream):
        def _tekst_po_mysli(delta: Any) -> Any:
            if delta:
                mono, wall = time.monotonic(), time.time()
                sesja = _tokeny_sesji(agent)
                db = _koduj(delta) if isinstance(delta, str) else b""
                _wyslij_paczke(_PACK_MYSL(2, mono, wall, sesja, len(db)) + db, wymus=True)
            return orig_stream(delta)
        agent.stream_delta_callback = _tekst_po_mysli
    if callable(orig_progress):
        def _postep_po_mysli(*a: Any, **kw: Any) -> Any:
            mono, wall = time.monotonic(), time.time()
            _wyslij_paczke(_PACK_CZAS(5, mono, wall), wymus=True)
            return orig_progress(*a, **kw)
        agent.tool_progress_callback = _postep_po_mysli

    def _zakoncz() -> None:
        try:
            _wyslij_paczke(wymus=True)
        finally:
            mono, wall = time.monotonic(), time.time()
            with zamek:
                u = uchwyt_ref[0]
                uchwyt_ref[0] = 0
                kolejka.clear()
                kolejka_bajtow[0] = 0
                zaplanowane_mysl[0] = False
                zaplanowane_arg[0] = False
            if u:
                ptr = _ABI.jarvo_sesje_zakoncz(u, mono, wall, c.byref(out_len))
                try:
                    if ptr and out_len.value:
                        raw = c.string_at(ptr, out_len.value)
                        zdarzenia, _, _, _, _, _ = _czytaj_wynik(raw, run_id)
                        for ev in zdarzenia:
                            _wyslij(ev)
                finally:
                    if ptr:
                        _ABI.jarvo_sesje_bajty_zwolnij(ptr, out_len.value)

    return _zakoncz


def wlacz_argumenty_na_zywo(modul: Any = None) -> bool:
    """Podmienia `_ToolCallAccumulator` głównej pętli strumienia czatu Hermesa (idempotentne)."""
    if modul is None:
        try:
            from agent import chat_completion_helpers as modul
        except Exception:
            return False
    oryg = getattr(modul, "_ToolCallAccumulator", None)
    wolanie = getattr(modul, "_StreamingCall", None)
    oryg_cc = getattr(wolanie, "_call_chat_completions", None) if wolanie is not None else None
    if not isinstance(oryg, type) or not callable(oryg_cc) or getattr(oryg, ZNACZNIK_STRUMIEN, False):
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
    modul._ToolCallAccumulator = _AkumulatorPanelu
    wolanie._call_chat_completions = _cc_owiniety
    return True


def wlacz_strumien_panelu(modul: Any = None) -> bool:
    """Owija `_execute_run` i `_run_agent_sync` w `gateway.platforms.api_server_runs` (idempotentne)."""
    if modul is None:
        try:
            from gateway.platforms import api_server_runs as modul
        except Exception:
            return False
    oryg_exec = getattr(modul, "_execute_run", None)
    oryg_sync = getattr(modul, "_run_agent_sync", None)
    if not callable(oryg_exec) or not callable(oryg_sync):
        return False
    if getattr(oryg_exec, ZNACZNIK_STRUMIEN, False) and getattr(oryg_sync, ZNACZNIK_STRUMIEN, False):
        return False

    async def _exec_owiniety(self: Any, run: Any, *args: Any, **kwargs: Any) -> Any:
        rid = getattr(run, "run_id", None)
        loop = asyncio.get_running_loop()
        if rid:
            with _PETLE_ZAMEK:
                _PETLE_PRZEBIEGOW[rid] = loop
        try:
            return await oryg_exec(self, run, *args, **kwargs)
        finally:
            if rid:
                with _PETLE_ZAMEK:
                    _PETLE_PRZEBIEGOW.pop(rid, None)

    def _sync_owiniety(self: Any, run: Any, agent: Any, *args: Any, **kwargs: Any) -> Any:
        rid = getattr(run, "run_id", None)
        with _PETLE_ZAMEK:
            loop = _PETLE_PRZEBIEGOW.get(rid) if rid else None
        zakoncz = _podlacz_strumien_przebiegu(self, run, agent, loop)
        try:
            return oryg_sync(self, run, agent, *args, **kwargs)
        finally:
            zakoncz()

    setattr(_exec_owiniety, ZNACZNIK_STRUMIEN, True)
    setattr(_sync_owiniety, ZNACZNIK_STRUMIEN, True)
    modul._execute_run = _exec_owiniety
    modul._run_agent_sync = _sync_owiniety
    return True


def _live_root() -> str:
    try:
        from tools.delegation_live_log import live_transcript_root  # noqa: PLC0415
        return str(live_transcript_root())
    except Exception:
        return ""


def zapisz_cele_delegacji(args: Any, result: Any) -> Path | None:
    """Pełne cele i konteksty podagentów w `jarvo-cele.json`; treść i zapis atomowy w Ruście."""
    try:
        wynik = _sesje_hak({"live_root": _live_root}, "zapisz_cele_delegacji", args=args, result=result)
    except Exception:
        logger.debug("jarvo-sesje: cele delegacji nie zapisane", exc_info=True)
        return None
    return Path(wynik) if wynik else None


def hak_po_narzedziu(tool_name: str = "", args: Any = None, result: Any = None, **_kw: Any) -> None:
    if tool_name == "delegate_task":
        zapisz_cele_delegacji(args, result)


def register(ctx) -> None:
    """Zwykła wtyczka hosta bramy: rejestrowana przy starcie bramy."""
    ctx.register_hook("post_tool_call", hak_po_narzedziu)
    if wycisz_budzenia_panelu():
        logger.info("jarvo-sesje: budzenia kanbana sesji panelu (api_server) oddane panelowi HQ")
    if wlacz_strumien_panelu():
        logger.info("jarvo-sesje: strumień myślenia i argumentów narzędzi w /v1/runs aktywny")
    if wlacz_argumenty_na_zywo():
        logger.info("jarvo-sesje: kod pisany w argumentach narzędzi płynie do panelu na żywo")
    try:
        from hermes_constants import get_hermes_home
        gdzie = Path(get_hermes_home()).name
    except Exception:
        gdzie = "?"
    logger.info("jarvo-sesje: wsparcie panelu aktywne (profil %s)", gdzie)
