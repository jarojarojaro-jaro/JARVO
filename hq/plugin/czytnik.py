"""Czytnik sesji Hermesa do osi czasu wątku: wiersze jednej sesji z state.db profilu, tylko do odczytu.

- **Główna droga: projekcja Hermesa.** `persistence_assembly.open_persistence_reader(<state.db>)` i
  `store.messages.read_transcript(sid, TranscriptRead(view=TranscriptView.DISPLAY))` (`as_wire_row()`) oraz
  `hermes_cli.web_routers.sessions._project_for_display(rows, home=<profil>)`, czyli to samo, co robi
  `GET /api/sessions/{id}/messages` dashboardu Hermesa: kolejność po id / `display_order` (nigdy po czasie),
  jedna pozycja na pokolenie kompresji i `message_uid`, bez wierszy `model_only`, streszczenia kompresji
  rzutowane, nieoznaczone nieudane tury jako `failed_turn`. `open_persistence_reader`: tylko do odczytu,
  nigdy nie tworzy, nie migruje i nie dopisuje `display_order` (brak zapisu).
- **Zapasowo: surowy SQL tylko do odczytu** (`file:…?mode=ro` z `Path.as_uri()`), gdy Hermesa nie da się
  zaimportować albo jego odczyt się wyłożył. Te same reguły z kolumn: wiersze widoczne (`active = 1 OR
  compacted = 1`) bez `model_only`; przy pełnym indeksie wyświetlania grupy po `display_order` z wierszem
  (active, id) najwyższym; bez indeksu (stare sesje) tożsamość (rola, treść, czas, tool_call_id, tool_calls,
  tool_name) w kolejności pierwszego wystąpienia. Uproszczenia względem Hermesa (opisane w docs/HQ.md „Rozmowy”):
  streszczenia rozpoznawane po początku `[CONTEXT COMPACTION — ` / `[CONTEXT SUMMARY]:`, streszczenie w treści
  listowej zawsze ukryte, komentarze Codex (`codex_message_items`) pomijane, w starych sesjach bez indeksu nośnik
  przekazania użytkownika liczony po surowej treści.
- Obie drogi dają tę samą listę pozycji (`normalizuj`), a `python3 czytnik.py --porownaj <state.db> <sesja>`
  sprawdza to na prawdziwej sesji (i że state.db zostaje bajt w bajt ten sam).
Czysty Python (sqlite3); Hermes tylko w imporcie z osłoną. Testy: tests/test_czytnik.py.
"""

from __future__ import annotations

import hashlib
import json
import os
import re
import sqlite3
import stat
import sys
import threading
import time
from collections import OrderedDict
from contextlib import contextmanager
from pathlib import Path
from typing import Any, Callable, Iterable, Iterator

PREFIKS_JSON = "\x00json:"                    # persistence.conversation.messages.CONTENT_JSON_PREFIX (treść listowa)
PRZEDROSTKI_STRESZCZENIA = ("[CONTEXT COMPACTION — ", "[CONTEXT SUMMARY]:")
GRANICA_SCALENIA = "[END OF PRIOR CONTEXT — COMPACTION SUMMARY BELOW]"
# Kontekst tury (pamięć i `pre_llm_call`) Hermes dopisuje wiadomości z obrazami jako ostatnią część tekstu i utrwala
# go w treści wiersza (turn_context._append_multimodal_context); to nie jest tekst właściciela.
KONTEKST_TURY = "\n<memory-context>"
NAGLOWEK_SCALENIA = "[PRIOR CONTEXT — for reference only; not a new message]"
KONIEC_STRESZCZENIA = "--- END OF CONTEXT SUMMARY — respond to the message below, not the summary above ---"
NIEUDANA_TURA = (                             # agent/turn_failure_copy.py: dokładny tekst, wtedy `failed_turn`
    "Your request was not processed. Send it again if you still want me to carry it out.",
    "This turn did not complete. Some actions may already have run; verify their effects before resending.",
    "An automated delivery was interrupted and was not run again. Some actions may already have run; verify their effects.",
    "Hermes restarted before it finished your last message, so that request was stopped and will not be run again. "
    "It may have partly run: check what it did before you send it again. The conversation is not paused, so your next "
    "message runs normally.",
)
BRAK_SESJI = "brak_sesji"
PROFIL_RE = re.compile(r"^[a-z0-9-]+$")
# kolumny, które czyta aplikacja (spr. raz na profil; brak = schemat Hermesa się zmienił)
SCHEMAT_WYMAGANY = {
    "messages": ("id", "session_id", "role", "content", "tool_calls", "tool_call_id", "tool_name", "timestamp", "active",
                 "compacted", "_compressed_summary", "display_kind", "display_metadata", "display_order"),
    "sessions": ("id", "source", "title", "parent_session_id", "started_at", "last_activity_at", "end_reason"),
    "session_turn_leases": ("conversation_id", "holder", "acquired_at", "expires_at"),
}
_WIDOCZNE = " AND (active = 1 OR compacted = 1)"
_BEZ_MODEL_ONLY = (" AND COALESCE(json_extract(CASE WHEN json_valid(display_metadata) THEN display_metadata "
                   "ELSE json_object() END, '$.model_only'), 0) = 0")


class SchematZmieniony(RuntimeError):
    """state.db profilu nie ma kolumn, które czyta aplikacja (aktualizacja Hermesa): silnik przechodzi na odczyt
    przez bramę profilu, `/health` mówi `schemat_hermesa: "zmieniony"`."""


# ----------------------------------------------------------------------------------------------- wspólne

def uri_tylko_odczyt(state_db: Path | str) -> str:
    """`file:` URI z `mode=ro`; `as_uri()` koduje `?` i `#` w ścieżce (jak sqlite_support.read_only_db_uri)."""
    return Path(state_db).resolve().as_uri() + "?mode=ro"


def _polacz(state_db: Path | str) -> sqlite3.Connection:
    conn = sqlite3.connect(uri_tylko_odczyt(state_db), uri=True, timeout=5, check_same_thread=False)
    conn.row_factory = sqlite3.Row
    conn.execute("PRAGMA query_only = 1")
    return conn


# Pula połączeń tylko do odczytu (proces panelu): otwarcie state.db to parsowanie całego schematu Hermesa (ok. 2–5 ms,
# kilkadziesiąt tabel, indeksów i wyzwalaczy), a obserwator, pętla rozmówców i oś floty pytają setki razy na minutę.
# Połączenie wraca do puli po zapytaniu (bez otwartej transakcji: WAL nie trzyma migawki), inny plik pod tą ścieżką
# (i-węzeł) albo błąd SQLite = nowe połączenie; wolne dłużej niż PULA_BEZCZYNNA_S są zamykane przy następnym użyciu.
PULA_WOLNYCH = 4
PULA_BEZCZYNNA_S = 60.0
PAMIEC_ODCZYTOW = 16             # sesje (i liczniki) w pamięci czytnika, najdawniej użyte wypadają
_PULA: dict[str, dict] = {}
_PULA_BLOKADA = threading.Lock()


def _tozsamosc(sciezka: str) -> tuple | None:
    try:
        st = os.stat(sciezka)
    except OSError:
        return None
    return (st.st_dev, st.st_ino)


def _lstat_syg(sciezka: Path) -> tuple | None:
    try:
        st = os.lstat(sciezka)
    except OSError:
        return None
    return (st.st_mode, st.st_dev, st.st_ino, st.st_mtime_ns, st.st_size)


def _syg_sciezki_profilu(katalog: Path, plik: Path) -> tuple:
    """Znak zmiany katalogu profilu albo pliku/dowiązania state.db bez rozwiązywania ścieżki (`lstat`).
    Dla dowiązania dokłada `stat` celu, żeby wykryć zmianę pośredniego dowiązania."""
    sk, sp = _lstat_syg(katalog), _lstat_syg(plik)
    cel = None
    if (sk is not None and stat.S_ISLNK(sk[0])) or (sp is not None and stat.S_ISLNK(sp[0])):
        try:
            st = os.stat(plik)
            cel = (st.st_mode, st.st_dev, st.st_ino, st.st_mtime_ns, st.st_size)
        except OSError:
            cel = None
    return (sk, sp, cel)


def _zamknij_wszystkie(conns: Iterable[sqlite3.Connection]) -> None:
    for c in conns:
        try:
            c.close()
        except sqlite3.Error:
            pass


@contextmanager
def _odczyt(state_db: Path | str) -> Iterator[sqlite3.Connection]:
    """Połączenie tylko do odczytu z puli procesu (jedno zapytanie albo jedna migawka `BEGIN … ROLLBACK`)."""
    klucz = os.path.abspath(state_db)           # bez resolve (syscalle): tożsamość pliku sprawdza i-węzeł
    ident = _tozsamosc(klucz)
    teraz = time.monotonic()
    conn = None
    stare: list[sqlite3.Connection] = []
    with _PULA_BLOKADA:
        p = _PULA.get(klucz)
        if p is not None and p["id"] != ident:
            stare += [c for c, _t in p["wolne"]]
            p = None
        if p is None:
            p = _PULA[klucz] = {"id": ident, "wolne": []}
        stare += [c for c, t in p["wolne"] if teraz - t > PULA_BEZCZYNNA_S]
        p["wolne"] = [(c, t) for c, t in p["wolne"] if teraz - t <= PULA_BEZCZYNNA_S]
        if p["wolne"]:
            conn = p["wolne"].pop()[0]
    _zamknij_wszystkie(stare)
    if conn is None:
        conn = _polacz(klucz)
    ok = False
    try:
        yield conn
        ok = True
    finally:
        oddaj = ok and ident is not None and not conn.in_transaction
        if oddaj:
            with _PULA_BLOKADA:
                p = _PULA.get(klucz)
                oddaj = p is not None and p["id"] == ident and len(p["wolne"]) < PULA_WOLNYCH
                if oddaj:
                    p["wolne"].append((conn, time.monotonic()))
        if not oddaj:
            _zamknij_wszystkie([conn])


def zamknij_pule() -> None:
    """Zamyka wolne połączenia puli (testy, koniec procesu)."""
    with _PULA_BLOKADA:
        stare = [c for p in _PULA.values() for c, _t in p["wolne"]]
        _PULA.clear()
    _zamknij_wszystkie(stare)


class _Wersje:
    """`PRAGMA data_version` state.db na jednym stałym połączeniu na plik: liczba zmienia się po każdym zapisie innego
    połączenia (bramy Hermesa), więc ta sama liczba = te same wiersze i odczyt z pamięci jest dokładny."""

    def __init__(self):
        self._polaczenia: dict[str, tuple[tuple | None, sqlite3.Connection]] = {}
        self._blokada = threading.Lock()

    def wersja(self, state_db: Path | str) -> tuple | None:
        klucz = os.path.abspath(state_db)
        ident = _tozsamosc(klucz)
        if ident is None:
            return None
        with self._blokada:
            stare = self._polaczenia.get(klucz)
            try:
                if stare is None or stare[0] != ident:
                    if stare is not None:
                        _zamknij_wszystkie([stare[1]])
                    stare = (ident, _polacz(klucz))
                    self._polaczenia[klucz] = stare
                return (*ident, int(stare[1].execute("PRAGMA data_version").fetchone()[0]))
            except sqlite3.Error:
                if klucz in self._polaczenia:
                    _zamknij_wszystkie([self._polaczenia.pop(klucz)[1]])
                return None

    def zamknij(self) -> None:
        with self._blokada:
            stare, self._polaczenia = self._polaczenia, {}
        _zamknij_wszystkie(c for _ident, c in stare.values())


def sprawdz_schemat(state_db: Path | str) -> list[str]:
    """Brakujące kolumny jako `tabela.kolumna` (pusta lista = schemat zgodny)."""
    with _odczyt(state_db) as conn:
        brak = []
        for tabela, kolumny in SCHEMAT_WYMAGANY.items():
            sa = {r[1] for r in conn.execute(f"PRAGMA table_info({tabela})")}
            brak += [f"{tabela}.{k}" for k in kolumny if k not in sa]
        return brak


def tekst_tresci(content: Any) -> str:
    """Treść jako tekst: lista części → teksty i `[screenshot]` za każdy obraz, połączone `\\n` (tak Hermes
    utrwala treść z obrazami, session_persistence._durable_content)."""
    if content is None:
        return ""
    if isinstance(content, str):
        return content
    if isinstance(content, list):
        out = []
        for p in content:
            if isinstance(p, str):
                out.append(p)
            elif isinstance(p, dict):
                if p.get("type") in ("image_url", "input_image", "image"):
                    out.append("[screenshot]")
                elif isinstance(p.get("text"), str):
                    out.append(p["text"])
        return "\n".join(out)
    return str(content)


def _dekoduj_tresc(raw: Any) -> Any:
    """Dekoduje treść listową zapisaną z `PREFIKS_JSON` (jak `_decode_content` w magazynie SQLite Hermesa)."""
    if isinstance(raw, str) and raw.startswith(PREFIKS_JSON):
        return _json(raw[len(PREFIKS_JSON):], raw)
    return raw


def _tekst_czesci(content: Any) -> str:
    """Tylko części tekstowe treści (jak `context_compressor._content_text_for_contains`, bez `[screenshot]`)."""
    if content is None:
        return ""
    if isinstance(content, str):
        return content
    if isinstance(content, list):
        out = []
        for p in content:
            if isinstance(p, str) and p:
                out.append(p)
            elif isinstance(p, dict) and isinstance(p.get("text"), str) and p["text"]:
                out.append(p["text"])
        return "\n".join(out)
    return str(content)


def czy_streszczenie(content: Any) -> bool:
    """Treść jest przekazaniem po kompresji (samodzielnym albo scalonym z poprzednią treścią)."""
    tekst = _tekst_czesci(content).lstrip()
    if GRANICA_SCALENIA in tekst:
        tekst = tekst.split(GRANICA_SCALENIA, 1)[1].lstrip()
    return tekst.startswith(PRZEDROSTKI_STRESZCZENIA)


def _bez_przekazania(content: Any) -> str | None:
    """Prawdziwa treść zachowana w nośniku streszczenia (część przed granicą scalenia albo po znaczniku końca);
    None = samo przekazanie (ukryte). Treść listowa: zawsze None (uproszczenie)."""
    if not isinstance(content, str):
        return None
    if GRANICA_SCALENIA in content:
        przed = content.split(GRANICA_SCALENIA, 1)[0].strip()
        if przed.startswith(NAGLOWEK_SCALENIA):
            przed = przed[len(NAGLOWEK_SCALENIA):].lstrip()
    elif KONIEC_STRESZCZENIA in content:
        przed = content.split(KONIEC_STRESZCZENIA, 1)[1].lstrip()
    else:
        przed = ""
    return przed or None


def _json(raw: Any, domyslna: Any) -> Any:
    try:
        return json.loads(raw)
    except (TypeError, ValueError):
        return domyslna


def _meta(raw: Any) -> dict | None:
    """display_metadata jako słownik (stare wiersze bywają zakodowane dwa razy)."""
    m = raw
    for _ in range(2):
        if isinstance(m, str):
            m = _json(m, None)
    return m if isinstance(m, dict) else None


def rodzaj_wiersza(rola: str, display_kind: Any, meta: dict | None) -> str | None:
    """`display_kind` wiersza albo None dla zwykłej wiadomości. Hermes 1.0 zapisuje każdą prośbę przyjętą przez
    `/v1/runs` jako `internal_notification` z `display_metadata.submission_id` = identyfikator przebiegu (`run_…`;
    gateway/session_ingress.py: `event.internal = True` dla wejścia API), a to jest wiadomość rozmowy, nie komunikat
    Hermesa: bez tej reguły prośba z panelu stałaby na osi jako „Komunikat systemowy”, a odpowiedź osobno."""
    rodzaj = str(display_kind) if display_kind else None
    if (rola == "user" and rodzaj == "internal_notification"
            and str((meta or {}).get("submission_id") or "").startswith("run_")):
        return None
    return rodzaj


def normalizuj(m: dict, sesja_id: str) -> dict:
    """Wiadomość po projekcji (Hermesa albo zapasowej) → pozycja czytnika o stałych polach."""
    tool_calls = m.get("tool_calls")
    if isinstance(tool_calls, str):
        tool_calls = _json(tool_calls, [])
    podsumowanie = bool(m.get("_compressed_summary")) or czy_streszczenie(m.get("content"))
    if podsumowanie:
        tresc = tekst_tresci(m.get("display_content")) if "display_content" in m else ""
    else:
        tresc = tekst_tresci(m.get("content"))
    ts = float(m.get("timestamp") or 0)
    rola = m.get("role") or ""
    if rola == "user":
        tresc = bez_kontekstu_tury(tresc)
    return {
        "id": int(m.get("id") or 0),
        "sesja_id": sesja_id,
        "rola": rola,
        "tresc": tresc,
        "tool_calls": tool_calls if isinstance(tool_calls, list) else [],
        # myśl modelu przy wywołaniu narzędzi (rozwinięty krok w panelu, scalanie.krok_hermesa)
        "mysl": tekst_tresci(m.get("reasoning") or m.get("reasoning_content")) if rola == "assistant" and tool_calls else "",
        "tool_call_id": m.get("tool_call_id"),
        "tool_name": m.get("tool_name"),
        "ts": ts,
        "rodzaj": rodzaj_wiersza(rola, m.get("display_kind"), _meta(m.get("display_metadata"))),
        "meta": _meta(m.get("display_metadata")),
        "podsumowanie": podsumowanie,
        "aktywny": bool(m.get("active", 1)),
        "skompaktowany": bool(m.get("compacted", 0)),
        "klucz": hashlib.sha256(f"{rola}|{ts!r}|{tresc}".encode("utf-8", "surrogatepass")).hexdigest()[:16],
    }


# ----------------------------------------------------------------------------------------------- droga zapasowa

def _klucz_tozsamosci(r: sqlite3.Row) -> tuple:
    return (r["role"], r["content"], r["timestamp"], r["tool_call_id"], r["tool_calls"], r["tool_name"])


def _skrot_tozsamosci(r: sqlite3.Row) -> bytes:
    """Skrót klucza tożsamości wiersza dla starych sesji bez indeksu (do szybkiego wykrywania duplikatów)."""
    return hashlib.sha256(repr(_klucz_tozsamosci(r)).encode("utf-8", "surrogatepass")).digest()


def _skroty_tozsamosci_wiersza(r: sqlite3.Row, *, hermes: bool) -> list[bytes]:
    """Skróty tożsamości widocznego wiersza bez indeksu; w trybie Hermesa dla nośnika kompresji obejmuje też
    rozpakowaną treść użytkownika (`_display_dedupe_key`) albo znacznik czasu dla treści listowej."""
    out = [_skrot_tozsamosci(r)]
    surowa = r["content"]
    tresc = _dekoduj_tresc(surowa) if hermes else surowa
    if hermes and r["role"] == "user" and (r["_compressed_summary"] or czy_streszczenie(tresc)):
        widok = _bez_przekazania(tresc)
        if widok is not None:
            klucz = ("user", widok, r["timestamp"], r["tool_call_id"], r["tool_calls"], r["tool_name"])
            out.append(hashlib.sha256(repr(klucz).encode("utf-8", "surrogatepass")).digest())
        elif isinstance(surowa, str) and surowa.startswith(PREFIKS_JSON):
            out.append(b"ts:" + repr(r["timestamp"]).encode("utf-8"))
    return out


def _model_only_sql(raw: Any) -> bool:
    """Odpowiednik `_BEZ_MODEL_ONLY` w SQL (jedno dekodowanie JSON): podwójnie zakodowany JSON zostaje."""
    if not isinstance(raw, str):
        return False
    d = _json(raw, None)
    return bool(isinstance(d, dict) and d.get("model_only"))


def _ma_pelny_indeks(conn: sqlite3.Connection, sesja_id: str, kolumny: set[str]) -> bool:
    return {"display_order", "display_identity"} <= kolumny and conn.execute(
        "SELECT 1 FROM messages WHERE session_id = ?" + _WIDOCZNE +
        " AND (display_order IS NULL OR display_identity IS NULL) LIMIT 1", (sesja_id,)).fetchone() is None


def _wiersze_widoku(conn: sqlite3.Connection, sesja_id: str,
                    kolumny: set[str] | None = None) -> list[sqlite3.Row]:
    if kolumny is None:
        kolumny = {r[1] for r in conn.execute("PRAGMA table_info(messages)")}
    indeks = _ma_pelny_indeks(conn, sesja_id, kolumny)
    if indeks:     # jak `_display_rows_from_conn`: grupa display_order, w niej (active, id) najwyższe
        return conn.execute(
            f"""WITH page AS (SELECT display_order FROM messages WHERE session_id = ?{_WIDOCZNE}{_BEZ_MODEL_ONLY}
                              GROUP BY display_order)
                SELECT chosen.* FROM page JOIN messages AS chosen ON chosen.id = (
                    SELECT candidate.id FROM messages AS candidate
                    WHERE candidate.session_id = ? AND candidate.display_order = page.display_order
                      AND (candidate.active = 1 OR candidate.compacted = 1){_BEZ_MODEL_ONLY}
                    ORDER BY candidate.active DESC, candidate.id DESC LIMIT 1)
                ORDER BY page.display_order ASC""", (sesja_id, sesja_id)).fetchall()
    # stara sesja bez indeksu (jak `_legacy_display_page`): tożsamość, kolejność pierwszego wystąpienia
    wybrane: dict[tuple, sqlite3.Row] = {}
    for r in conn.execute("SELECT * FROM messages WHERE session_id = ?" + _WIDOCZNE + " ORDER BY id ASC", (sesja_id,)):
        if (_meta(r["display_metadata"]) or {}).get("model_only"):
            continue
        k = _klucz_tozsamosci(r)
        jest = wybrane.get(k)
        if jest is None or (r["active"], r["id"]) > (jest["active"], jest["id"]):
            wybrane[k] = r
    return list(wybrane.values())


def _jak_hermes(r: sqlite3.Row) -> dict:
    """Wiersz jak `TranscriptRow.as_wire_row` (treść i tool_calls zdekodowane, flaga streszczenia)."""
    m = {k: r[k] for k in r.keys() if k not in ("display_identity", "display_order")}
    if m.pop("_compressed_summary", 0):
        m["_compressed_summary"] = True
    m["content"] = _dekoduj_tresc(m.get("content"))
    if m.get("tool_calls"):
        m["tool_calls"] = _json(m["tool_calls"], [])
    if m.get("display_metadata") is not None:
        m["display_metadata"] = _meta(m["display_metadata"])
    return m


def projektuj(m: dict) -> dict:
    """Część `_project_for_display`, której używa oś czasu: `failed_turn` dla nieoznaczonej nieudanej tury,
    streszczenie kompresji z `display_content` (prawdziwa treść z nośnika) albo ukryte."""
    m = dict(m)
    tresc = m.get("content")
    if (not m.get("display_kind") and m.get("role") == "assistant" and isinstance(tresc, str)
            and tresc.strip() in NIEUDANA_TURA):
        m["display_kind"] = "failed_turn"
    if not (m.get("_compressed_summary") or czy_streszczenie(tresc)):
        return m
    widok = _bez_przekazania(tresc)
    if widok is None:
        if not m.get("display_kind"):
            m["display_kind"] = "hidden"
    else:
        m["display_content"] = widok
        m.pop("display_kind", None)
    return m


def czytaj_zapasowo(state_db: Path | str, sesja_id: str) -> list[dict] | None:
    """Pozycje sesji przez surowy SQL tylko do odczytu; None = sesji nie ma (usunięta przez Hermesa)."""
    with _odczyt(state_db) as conn:
        if conn.execute("SELECT 1 FROM sessions WHERE id = ?", (sesja_id,)).fetchone() is None:
            return None
        conn.execute("BEGIN")          # jeden spójny odczyt (WAL: migawka)
        try:
            wiersze = _wiersze_widoku(conn, sesja_id)
        finally:
            conn.execute("ROLLBACK")
    return [normalizuj(projektuj(_jak_hermes(r)), sesja_id) for r in wiersze]


# ----------------------------------------------------------------------------------------------- droga Hermesa

def _hermes():
    """(open_persistence_reader, TranscriptRead, TranscriptView, _project_for_display) albo ImportError."""
    from persistence_assembly import open_persistence_reader                        # noqa: PLC0415
    from persistence.conversation.messages import TranscriptRead, TranscriptView    # noqa: PLC0415
    from hermes_cli.web_routers.sessions import _project_for_display                # noqa: PLC0415
    return open_persistence_reader, TranscriptRead, TranscriptView, _project_for_display


def hermes_dostepny() -> bool:
    try:
        _hermes()
    except Exception:  # ImportError albo błąd przy imporcie modułów Hermesa
        return False
    return True


def _wiersze_hermesa(open_reader, TranscriptRead, TranscriptView, state_db: Path | str, sesja_id: str,
                     *, sprawdz_sesje: bool = False) -> list[dict] | None:
    """Wiersze widoku `DISPLAY` jednej sesji z `open_persistence_reader` (tylko odczyt, bez zapisu)."""
    with open_reader(Path(state_db), record_init_error=False) as store:
        if sprawdz_sesje and store.sessions.get(sesja_id) is None:
            return None
        wiersze = store.messages.read_transcript(sesja_id, TranscriptRead(view=TranscriptView.DISPLAY))
        return [w.as_wire_row() for w in wiersze]


def czytaj_hermes(state_db: Path | str, sesja_id: str, home: Path | str | None = None) -> list[dict] | None:
    """Pozycje sesji przez projekcję Hermesa (`open_persistence_reader`, tylko do odczytu); None = sesji nie ma."""
    open_reader, TranscriptRead, TranscriptView, projekcja = _hermes()
    wiersze = _wiersze_hermesa(open_reader, TranscriptRead, TranscriptView, state_db, sesja_id, sprawdz_sesje=True)
    if wiersze is None:
        return None
    return [normalizuj(m, sesja_id) for m in projekcja(wiersze, home=home)]


# ----------------------------------------------------------------------------------------------- czytnik profili

# OCTET_LENGTH (SQLite >= 3.43) czyta długość z nagłówka rekordu bez dekodowania UTF-8 treści.
_DLUGOSC_SQL = "OCTET_LENGTH" if sqlite3.sqlite_version_info >= (3, 43, 0) else "LENGTH"
_AGREGAT_ORDER_BY = sqlite3.sqlite_version_info >= (3, 44, 0)
_ODCISK_DODATKI = (
    "display_kind", "display_metadata", "reasoning", "reasoning_content", "codex_message_items",
    "message_uid", "absorbed_message_uids",
)
_SQL_ODCISK_CACHE: dict[tuple[frozenset[str], bool], tuple[str, str, str]] = {}


def _pole_net(kolumna: str) -> str:
    """Netstring w SQLite: jednoznacznie rozróżnia NULL ('N'), '' ('0:') i dowolny tekst bez escapowania."""
    return f"CASE WHEN {kolumna} IS NULL THEN 'N' ELSE {_DLUGOSC_SQL}({kolumna}) || ':' || {kolumna} END"


def _ma_trigger_tozsamosci(conn: sqlite3.Connection) -> bool:
    """Czy baza ma trigger Hermesa zerujący `display_identity` przy zmianie treści, roli, czasu lub narzędzi."""
    return conn.execute(
        "SELECT 1 FROM sqlite_master WHERE type = 'trigger' AND name = 'messages_display_identity_update'"
    ).fetchone() is not None


def _sql_odcisku(kolumny: frozenset[str], ma_trigger: bool) -> tuple[str, str, str]:
    """(sql_caly, sql_do, sql_po): deterministyczny (ORDER BY id) odcisk wszystkich istotnych kolumn wierszy sesji.
    Gdy istnieje `display_identity` i trigger Hermesa, wiersze z indeksem nie przesyłają `content` ani `tool_calls`
    do Pythona (reprezentuje je 128-bitowy prefiks SHA-256 `display_identity`); wiersze bez indeksu wchodzą pełne."""
    klucz = (kolumny, ma_trigger)
    jest = _SQL_ODCISK_CACHE.get(klucz)
    if jest is not None:
        return jest
    ufaj_ident = ma_trigger and "display_identity" in kolumny
    ident_sql = "COALESCE(hex(substr(display_identity, 1, 16)), 'N')" if ufaj_ident else "'N'"
    rdzen = (
        "COALESCE(id, 'N') || ',' || COALESCE(active, 'N') || ',' || COALESCE(compacted, 'N') || ',' || "
        f"COALESCE(_compressed_summary, 'N') || ',' || COALESCE(display_order, 'N') || ',' || {ident_sql}"
    )
    dodatki = [k for k in _ODCISK_DODATKI if k in kolumny]
    if dodatki:
        warunek = " OR ".join(f"{k} IS NOT NULL" for k in dodatki)
        wartosci = " || '|' || ".join(_pole_net(k) for k in dodatki)
        czesc_dod = f" || CASE WHEN {warunek} THEN '|' || {wartosci} ELSE '' END"
    else:
        czesc_dod = ""
    tresc_pola = (
        f"'#' || {_pole_net('role')} || '|' || {_pole_net('content')} || '|' || "
        "CASE WHEN timestamp IS NULL THEN 'N' ELSE printf('%.17g', timestamp) END || '|' || "
        f"{_pole_net('tool_call_id')} || '|' || {_pole_net('tool_calls')} || '|' || {_pole_net('tool_name')}"
    )
    czesc_tresc = f" || CASE WHEN display_identity IS NULL THEN {tresc_pola} ELSE '' END" if ufaj_ident else f" || {tresc_pola}"
    wiersz_sql = rdzen + czesc_dod + czesc_tresc
    if _AGREGAT_ORDER_BY:
        agg = f"GROUP_CONCAT({wiersz_sql}, char(30) ORDER BY id)"
        sql_caly = f"SELECT COALESCE(MAX(id), 0), {agg} FROM messages WHERE session_id = ?"
        sql_do = f"SELECT {agg} FROM messages WHERE session_id = ? AND id <= ?"
        sql_po = f"SELECT {agg} FROM messages WHERE session_id = ? AND id > ?"
    else:
        sql_caly = (
            f"SELECT COALESCE(MAX(id), 0), GROUP_CONCAT(r, char(30)) FROM ("
            f"SELECT id, {wiersz_sql} AS r FROM messages WHERE session_id = ? ORDER BY id ASC LIMIT -1)"
        )
        sql_do = (
            f"SELECT GROUP_CONCAT(r, char(30)) FROM ("
            f"SELECT {wiersz_sql} AS r FROM messages WHERE session_id = ? AND id <= ? ORDER BY id ASC LIMIT -1)"
        )
        sql_po = (
            f"SELECT GROUP_CONCAT(r, char(30)) FROM ("
            f"SELECT {wiersz_sql} AS r FROM messages WHERE session_id = ? AND id > ? ORDER BY id ASC LIMIT -1)"
        )
    wynik = (sql_caly, sql_do, sql_po)
    _SQL_ODCISK_CACHE[klucz] = wynik
    return wynik


def _hasz_odcisku(s_stary: str | None, s_nowy: str | None = None) -> tuple[bytes, bytes]:
    """(odcisk_stary, odcisk_caly): strumieniowy SHA-256 tak, że sklejenie części <= id i > id z separatorem
    0x1e daje skrót bit w bit równy pełnemu odczytowi."""
    h = hashlib.sha256()
    if s_stary is not None:
        h.update(s_stary.encode("utf-8", "surrogatepass"))
    odcisk_stary = h.digest()
    if s_nowy is None:
        return odcisk_stary, odcisk_stary
    if s_stary is not None:
        h.update(b"\x1e")
    h.update(s_nowy.encode("utf-8", "surrogatepass"))
    return odcisk_stary, h.digest()


def _odcisk_caly(conn: sqlite3.Connection, sesja_id: str, kolumny: frozenset[str],
                 ma_trigger: bool) -> tuple[bytes, int]:
    """Odcisk wszystkich wierszy sesji (32 B SHA-256) i najwyższe id."""
    sql_caly, _, _ = _sql_odcisku(kolumny, ma_trigger)
    r = conn.execute(sql_caly, (sesja_id,)).fetchone()
    odcisk, _ = _hasz_odcisku(r[1])
    return odcisk, int(r[0])


def _dopisz_nowe(
    nowe: list[sqlite3.Row], stary: dict, *, hermes: bool
) -> tuple[list[sqlite3.Row], int, set[bytes] | None, set[str] | None] | None:
    """Sprawdza, czy nowe wiersze (`id > max_id`) są czystym dopiskiem na koniec sesji. Zwraca (widoczne do
    dodania, nowe max_order, nowe tożsamości, nowe message_uid) albo None, gdy potrzebny jest pełny odczyt."""
    do_dodania: list[sqlite3.Row] = []
    indeks = stary["indeks"]
    max_order = stary["max_order"]
    nowe_toz: set[bytes] | None = set() if not indeks else None
    stare_toz: set[bytes] = stary["tozsamosci"] or set()
    kolumny = stary["kolumny"]
    ma_codex = "codex_message_items" in kolumny
    ma_uid = hermes and "message_uid" in kolumny
    ma_abs = hermes and "absorbed_message_uids" in kolumny
    stare_uids: set[str] = stary.get("uids") or set()
    nowe_uids: set[str] | None = set() if ma_uid else None

    for r in nowe:
        if ma_abs:
            abs_uids = r["absorbed_message_uids"]
            if abs_uids and abs_uids != "[]":
                return None
        if ma_uid:
            uid = r["message_uid"]
            if uid:
                if uid in stare_uids or uid in nowe_uids:
                    return None
                nowe_uids.add(uid)
        if not (r["active"] == 1 or r["compacted"] == 1):
            continue
        if indeks:
            d_ord = r["display_order"]
            if d_ord is None or ("display_identity" in kolumny and r["display_identity"] is None):
                return None
            if d_ord <= max_order:           # kopia lub podmiana istniejącej pozycji
                return None
            if _model_only_sql(r["display_metadata"]):
                continue
            max_order = d_ord
        else:
            if (_meta(r["display_metadata"]) or {}).get("model_only"):
                continue
            skrot = _skrot_tozsamosci(r)
            if skrot in stare_toz or skrot in nowe_toz:
                return None
            if hermes and r["role"] == "user" and (b"ts:" + repr(r["timestamp"]).encode("utf-8")) in stare_toz:
                return None
            nowe_toz.add(skrot)
        if hermes:
            # streszczenia kompresji i komentarze Codex mogą zależeć od kontekstu w _project_for_display
            if r["_compressed_summary"] or czy_streszczenie(_dekoduj_tresc(r["content"])):
                return None
            if ma_codex and r["codex_message_items"]:
                return None
        do_dodania.append(r)
    return do_dodania, max_order, nowe_toz, nowe_uids


def _stan_sesji(sesja_id: str, tryb: str, kolumny: frozenset[str], ma_trigger: bool, indeks: bool, max_id: int,
                max_order: int, odcisk: bytes, tozsamosci: set[bytes] | None, pozycje: list[dict],
                *, uids: set[str] | None = None) -> dict:
    return {
        "sesja_id": sesja_id,
        "tryb": tryb,
        "kolumny": kolumny,
        "ma_trigger": ma_trigger,
        "indeks": indeks,
        "max_id": max_id,
        "max_order": max_order,
        "odcisk": odcisk,
        "tozsamosci": tozsamosci,
        "uids": uids,
        "pozycje": pozycje,
    }


def czytaj_przyrostowo(state_db: Path | str, sesja_id: str, stary: dict | None = None, *, hermes: bool = False,
                       home: Path | str | None = None) -> tuple[list[dict] | None, dict | None, str]:
    """(pozycje, stan, rodzaj): sprawdza lekki odcisk starych wierszy w SQLite i czyta z bazy tylko wiersze o
    `id > max_id`; pełny odczyt robi przy pierwszym czytaniu albo zmianie w istniejących wierszach. None = brak sesji."""
    tryb = "hermes" if hermes else "zapasowy"
    if hermes:
        open_reader, TranscriptRead, TranscriptView, projekcja = _hermes()

    with _odczyt(state_db) as conn:
        if conn.execute("SELECT 1 FROM sessions WHERE id = ?", (sesja_id,)).fetchone() is None:
            return None, None, "brak"
        conn.execute("BEGIN")          # jeden spójny odczyt (WAL: migawka)
        try:
            kolumny_set = {r[1] for r in conn.execute("PRAGMA table_info(messages)")}
            kolumny = frozenset(kolumny_set)
            ma_trigger = _ma_trigger_tozsamosci(conn)
            # Szybka ścieżka przyrostowa, gdy mamy poprzedni stan dla tej samej sesji i niepustej historii
            if (stary is not None and stary.get("sesja_id") == sesja_id and stary.get("tryb") == tryb
                    and stary.get("kolumny") == kolumny and stary.get("ma_trigger") == ma_trigger):
                stary_max = stary["max_id"]
                nowy_max = int(conn.execute(
                    "SELECT COALESCE(MAX(id), 0) FROM messages WHERE session_id = ?", (sesja_id,)
                ).fetchone()[0])
                if nowy_max >= stary_max:
                    _, sql_do, sql_po = _sql_odcisku(kolumny, ma_trigger)
                    s_stary = conn.execute(sql_do, (sesja_id, stary_max)).fetchone()[0] if stary_max > 0 else None
                    odcisk_stary, _ = _hasz_odcisku(s_stary)
                    if nowy_max == stary_max and odcisk_stary == stary["odcisk"]:
                        return stary["pozycje"], stary, "bez_zmian"
                    if stary_max > 0 and nowy_max > stary_max and odcisk_stary == stary["odcisk"]:
                        nowe_wiersze = conn.execute(
                            "SELECT * FROM messages WHERE session_id = ? AND id > ? ORDER BY id ASC",
                            (sesja_id, stary_max),
                        ).fetchall()
                        wynik_dopisku = _dopisz_nowe(nowe_wiersze, stary, hermes=hermes)
                        if wynik_dopisku is not None:
                            do_dodania, max_order, nowe_toz, nowe_uids = wynik_dopisku
                            s_nowy = conn.execute(sql_po, (sesja_id, stary_max)).fetchone()[0]
                            _, odcisk_nowy = _hasz_odcisku(s_stary, s_nowy)
                            uids = ((stary["uids"] | nowe_uids)
                                    if (stary.get("uids") is not None and nowe_uids is not None) else stary.get("uids"))
                            if not do_dodania:
                                nowy_stan = _stan_sesji(sesja_id, tryb, kolumny, ma_trigger, stary["indeks"], nowy_max,
                                                        max_order, odcisk_nowy, stary["tozsamosci"], stary["pozycje"],
                                                        uids=uids)
                                return stary["pozycje"], nowy_stan, "bez_zmian"
                            if hermes:
                                zrzut = list(projekcja([_jak_hermes(r) for r in do_dodania], home=home))
                                nowe_poz = [normalizuj(m, sesja_id) for m in zrzut]
                            else:
                                nowe_poz = [normalizuj(projektuj(_jak_hermes(r)), sesja_id) for r in do_dodania]
                            pozycje = [*stary["pozycje"], *nowe_poz]
                            toz = (stary["tozsamosci"] | nowe_toz) if nowe_toz is not None else None
                            nowy_stan = _stan_sesji(sesja_id, tryb, kolumny, ma_trigger, stary["indeks"], nowy_max,
                                                    max_order, odcisk_nowy, toz, pozycje, uids=uids)
                            return pozycje, nowy_stan, "przyrost"

            # Pełny odczyt (pierwszy raz, zmiana w miejscu, kompresja lub utrata indeksu)
            odcisk, max_id = _odcisk_caly(conn, sesja_id, kolumny, ma_trigger)
            indeks = _ma_pelny_indeks(conn, sesja_id, kolumny_set)
            if not hermes:
                surowe = _wiersze_widoku(conn, sesja_id, kolumny_set)
                max_order = max((r["display_order"] for r in surowe if r["display_order"] is not None), default=0) if indeks else 0
                toz = None if indeks else {s for r in surowe for s in _skroty_tozsamosci_wiersza(r, hermes=False)}
                pozycje = [normalizuj(projektuj(_jak_hermes(r)), sesja_id) for r in surowe]
                stan = _stan_sesji(sesja_id, tryb, kolumny, ma_trigger, indeks, max_id, max_order, odcisk, toz, pozycje)
                return pozycje, stan, "pelny"

            # Metadane dla pełnego odczytu drogi Hermesa zebrane z tej samej migawki przed open_persistence_reader
            if indeks:
                r_max = conn.execute(
                    "SELECT COALESCE(MAX(display_order), 0) FROM messages WHERE session_id = ?"
                    + _WIDOCZNE + _BEZ_MODEL_ONLY, (sesja_id,)
                ).fetchone()
                max_order = int(r_max[0] or 0)
                toz = None
            else:
                max_order = 0
                toz = {s for r in _wiersze_widoku(conn, sesja_id, kolumny_set)
                       for s in _skroty_tozsamosci_wiersza(r, hermes=True)}
            uids = ({
                r[0] for r in conn.execute(
                    "SELECT DISTINCT message_uid FROM messages WHERE session_id = ? "
                    "AND message_uid IS NOT NULL AND message_uid != ''", (sesja_id,)
                )
            } if "message_uid" in kolumny_set else None)
        finally:
            conn.execute("ROLLBACK")

    # Pełny odczyt drogą Hermesa poza transakcją _odczyt (open_persistence_reader otwiera własne połączenie ro)
    wiersze = _wiersze_hermesa(open_reader, TranscriptRead, TranscriptView, state_db, sesja_id, sprawdz_sesje=True)
    if wiersze is None:
        return None, None, "brak"
    pozycje = [normalizuj(m, sesja_id) for m in projekcja(wiersze, home=home)]
    # Gdy między migawką a odczytem Hermesa dopisano nowsze wiersze, nie zapisujemy mylnego odcisku (następny odczyt wyrówna)
    max_z_hermesa = max((p["id"] for p in pozycje), default=0)
    stan = (_stan_sesji(sesja_id, tryb, kolumny, ma_trigger, indeks, max_id, max_order, odcisk, toz, pozycje, uids=uids)
            if max_z_hermesa <= max_id else None)
    return pozycje, stan, "pelny"


class Czytnik:
    """Czyta sesje członków wątku. `profile_root` = /opt/data/profiles, `agenci()` = nazwy profili, które wolno
    czytać (flota + agenci testowi/własni). `tryb`: "auto" (Hermes, gdy się da), "hermes" albo "zapasowy"."""

    # Umowa dla pamięci pozycji osi (scalanie._wydanie): lista wierszy sesji z `sesja` i `linia` nie jest zmieniana
    # w miejscu, a nowa treść to zawsze nowy obiekt listy (`_z_pamieci`); ten sam obiekt = te same wiersze.
    linie_niezmienne = True
    # Umowa dla wznowienia pozycji (scalanie._ogon): słownik wiersza nie jest zmieniany po wydaniu, a po dopisku
    # stare wiersze sesji to te same obiekty na początku nowej listy (`czytaj_przyrostowo`).
    wiersze_niezmienne = True

    def __init__(self, profile_root: Path | str, agenci: Callable[[], Iterable[str]], *, tryb: str = "auto",
                 log: Callable[[str], None] | None = None):
        self.root = Path(profile_root)
        self.agenci = agenci
        self.log = log or (lambda _m: None)
        if tryb not in ("auto", "hermes", "zapasowy"):
            raise ValueError(f"zły tryb czytnika: {tryb}")
        self._tryb = "zapasowy" if tryb == "zapasowy" else ("hermes" if hermes_dostepny() else "zapasowy")
        if tryb == "hermes" and self._tryb != "hermes":
            raise RuntimeError("projekcja Hermesa niedostępna")
        self._schemat: dict[str, list[str]] = {}
        self._wersje = _Wersje()
        self._pamiec: OrderedDict[tuple, tuple] = OrderedDict()
        self._pamiec_blokada = threading.Lock()
        self._przyrosty: OrderedDict[tuple, dict] = OrderedDict()     # stan odczytu przyrostowego sesji (czytaj_przyrostowo)
        self.odczyty: dict[str, int] = {}                             # ile odczytów: bez_zmian, przyrost, pelny, brak
        self._root_r = self.root.resolve()
        self._sciezki: dict[str, tuple[tuple, Path]] = {}             # profil → (syg lstat, rozwiązana ścieżka state.db)
        self._prompty: dict[tuple, tuple] = {}                        # (profil, sesja) → (syg agent.log, tokeny wejścia)

    def _z_pamieci(self, sciezka: Path, klucz: tuple, fn: Callable[[], Any]) -> Any:
        """Wynik `fn` z pamięci, dopóki state.db profilu nie ma nowego zapisu (`_Wersje`): oś długiej rozmowy czytana
        drugi raz bez zmian w bazie nie przelicza projekcji Hermesa (≈ 3000 wierszy, kilkaset ms)."""
        wersja = self._wersje.wersja(sciezka)
        if wersja is not None:
            with self._pamiec_blokada:
                jest = self._pamiec.get(klucz)
                if jest is not None and jest[0] == wersja:
                    self._pamiec.move_to_end(klucz)
                    return jest[1]
        wynik = fn()
        if wersja is not None:
            with self._pamiec_blokada:
                self._pamiec[klucz] = (wersja, wynik)
                self._pamiec.move_to_end(klucz)
                while len(self._pamiec) > PAMIEC_ODCZYTOW:
                    self._pamiec.popitem(last=False)
        return wynik

    def zamknij(self) -> None:
        """Zamyka stałe połączenia `PRAGMA data_version` (koniec silnika); następny odczyt otwiera je od nowa."""
        self._wersje.zamknij()

    @property
    def tryb(self) -> str:
        """`hermes` albo `zapasowy` (dla /health: `czytnik`)."""
        return self._tryb

    def state_db(self, profil: str) -> Path:
        """Ścieżka state.db profilu; nazwa sprawdzona wobec listy agentów, zanim powstanie ścieżka.
        Profil pomocniczy `jarvo-lekki` jest dozwolony, gdy `jarvo` należy do floty. Rozwiązana ścieżka
        zostaje w pamięci do zmiany `lstat` katalogu profilu albo dowiązania `state.db`."""
        znani = set(self.agenci())
        if "jarvo" in znani:
            znani.add("jarvo-lekki")
        if not PROFIL_RE.fullmatch(str(profil or "")) or profil not in znani:
            raise ValueError(f"nieznany profil {profil!r}")
        katalog = self.root / profil
        plik = katalog / "state.db"
        syg = _syg_sciezki_profilu(katalog, plik)
        with self._pamiec_blokada:
            jest = self._sciezki.get(profil)
            if jest is not None and jest[0] == syg:
                return jest[1]
        sciezka = plik.resolve()
        if self._root_r not in sciezka.parents:
            with self._pamiec_blokada:
                self._sciezki.pop(profil, None)
            raise ValueError(f"profil {profil!r} poza katalogiem profili")
        with self._pamiec_blokada:
            self._sciezki[profil] = (syg, sciezka)
        return sciezka

    def prompt_z_logu(self, profil: str, sesja: str) -> int:
        """Prawdziwa liczba tokenów wejścia ostatniego wywołania modelu w sesji (wiersz `API call #N … in=` z
        agent.log profilu): instrukcje, narzędzia, obrazy i historia tak, jak policzył je dostawca. 0, gdy w końcówce
        logu nie ma jeszcze wywołania tej sesji (np. zaraz po kompresji)."""
        if not sesja:
            return 0
        self.state_db(profil)                 # sprawdza nazwę profilu wobec floty, zanim powstanie ścieżka logu
        sciezka = self.root / profil / "logs" / "agent.log"
        try:
            st = sciezka.stat()
        except OSError:
            return 0
        # licznik pyta co 2 s w trakcie pracy: log czytany ponownie tylko po jego zmianie
        klucz = (profil, sesja, st.st_mtime_ns, st.st_size)
        with self._pamiec_blokada:
            jest = self._prompty.get((profil, sesja))
        if jest is not None and jest[0] == klucz:
            return jest[1]
        wynik = prompt_z_logu(sciezka, sesja)
        with self._pamiec_blokada:
            self._prompty[(profil, sesja)] = (klucz, wynik)
        return wynik

    def schemat(self, profil: str) -> list[str]:
        """Brakujące kolumny state.db profilu (sprawdzane raz na profil)."""
        if profil not in self._schemat:
            sciezka = self.state_db(profil)
            self._schemat[profil] = sprawdz_schemat(sciezka) if sciezka.exists() else []
        return self._schemat[profil]

    def sesja(self, profil: str, sesja_id: str) -> list[dict] | None:
        """Pozycje jednej sesji agenta (None = `brak_sesji`). SchematZmieniony, gdy brak wymaganych kolumn.
        Lista z pamięci (te same obiekty przy tej samej wersji state.db): wołający jej nie zmieniają."""
        sciezka = self.state_db(profil)
        if not sciezka.exists():
            return None
        brak = self.schemat(profil)
        if brak:
            raise SchematZmieniony(f"{profil}: brak kolumn {', '.join(brak)}")
        return self._z_pamieci(sciezka, ("sesja", self._tryb, profil, sesja_id),
                               lambda: self._czytaj_sesje(sciezka, sesja_id))

    def _czytaj_sesje(self, sciezka: Path, sesja_id: str) -> list[dict] | None:
        klucz = (str(sciezka), sesja_id)
        with self._pamiec_blokada:
            stary = self._przyrosty.get(klucz)
        wynik = None
        if self._tryb == "hermes":
            try:
                wynik = czytaj_przyrostowo(sciezka, sesja_id, stary, hermes=True, home=sciezka.parent)
            except Exception as exc:  # odczyt Hermesa się wyłożył: od teraz droga zapasowa (zgłasza /health)
                self.log(f"jarvo-hq: czytnik Hermesa zawiódł ({type(exc).__name__}), przechodzę na zapasowy")
                self._tryb = "zapasowy"
        if wynik is None:
            wynik = czytaj_przyrostowo(sciezka, sesja_id, stary)
        pozycje, stan, rodzaj = wynik
        with self._pamiec_blokada:
            self.odczyty[rodzaj] = self.odczyty.get(rodzaj, 0) + 1
            if stan is None:
                self._przyrosty.pop(klucz, None)
            else:
                self._przyrosty[klucz] = stan
                self._przyrosty.move_to_end(klucz)
                while len(self._przyrosty) > PAMIEC_ODCZYTOW:
                    self._przyrosty.popitem(last=False)
        return pozycje

    def linia(self, profil: str, sesje: Iterable[str]) -> list[dict]:
        """Każda sesja rodowodu członka: `{sesja_id, stan: ok|brak_sesji, wiersze}` (oś czasu pokaże lukę)."""
        out = []
        for sid in sesje:
            wiersze = self.sesja(profil, sid)
            out.append({"sesja_id": sid, "stan": BRAK_SESJI if wiersze is None else "ok", "wiersze": wiersze or []})
        return out

    # ---- sondy silnika (rejestr przebiegów, obserwator): krótkie zapytania tylko do odczytu
    def _sonda(self, profil: str, fn: Callable, *arg, domyslna: Any = None):
        try:
            sciezka = self.state_db(profil)
        except ValueError:            # agent zniknął z listy (np. sprzątnięty agent testowy)
            return domyslna
        if not sciezka.exists():
            return domyslna
        try:
            return fn(sciezka, *arg)
        except sqlite3.Error as exc:
            self.log(f"jarvo-hq: sonda state.db {profil} ({type(exc).__name__})")
            return domyslna

    def dzierzawa(self, profil: str, sesje: Iterable[str], teraz: float) -> dict | None:
        """Ważna dzierżawa tury na rodowodzie członka (dowolny posiadacz) albo None."""
        d = self._sonda(profil, dzierzawy, list(sesje), teraz, domyslna=[])
        return d[0] if d else None

    def nasz_wiersz(self, profil: str, sesje: Iterable[str], sha: str, od_ts: float) -> int | None:
        return self._sonda(profil, nasz_wiersz, list(sesje), sha, od_ts)

    def odpowiedz_po(self, profil: str, sesje: Iterable[str], po_id: int) -> bool:
        return bool(self._sonda(profil, odpowiedz_po, list(sesje), po_id, domyslna=False))

    def wiadomosci_po(self, profil: str, sesje: Iterable[str], po_id: int) -> list[tuple[str, str]]:
        return self._sonda(profil, wiadomosci_po, list(sesje), po_id, domyslna=[])

    def odpowiedz_tury(self, profil: str, sesje: Iterable[str], po_id: int) -> str:
        return self._sonda(profil, odpowiedz_tury, list(sesje), po_id, domyslna="") or ""

    def stan_sesji(self, profil: str, sesje: Iterable[str]) -> dict:
        return self._sonda(profil, stan_sesji, list(sesje), domyslna={"max_id": 0, "skompaktowane": 0})

    def dzieci_kompresji(self, profil: str, sesje: Iterable[str]) -> list[tuple[str, str]]:
        return self._sonda(profil, dzieci_kompresji, list(sesje), domyslna=[])

    def steery_po(self, profil: str, sesje: Iterable[str], od_ts: float) -> list[str] | None:
        """None oznacza, że nie można potwierdzić braku dopisku (także po utracie historii)."""
        return self._sonda(profil, steery_po, list(sesje), od_ts)

    def zuzycie(self, profil: str, sesje: Iterable[str]) -> dict:
        sesje = list(sesje)
        try:
            sciezka = self.state_db(profil)
        except ValueError:
            return dict(ZUZYCIE_ZERO)
        if not sciezka.exists():
            return dict(ZUZYCIE_ZERO)
        try:
            return dict(self._z_pamieci(sciezka, ("zuzycie", profil, tuple(sesje)), lambda: zuzycie(sciezka, sesje)))
        except sqlite3.Error as exc:
            self.log(f"jarvo-hq: sonda state.db {profil} ({type(exc).__name__})")
            return dict(ZUZYCIE_ZERO)

    @staticmethod
    def z_przypomnieniem(tekst: str, zlecenie: str, angielski: bool = False) -> str:
        """Dopisek z przypomnieniem trwającego zlecenia (funkcja modułu `z_przypomnieniem`)."""
        return z_przypomnieniem(tekst, zlecenie, angielski)

    @staticmethod
    def tekst_steera(tresc: str) -> str:
        """Tekst dopisku z wiersza `steer` (funkcja modułu `tekst_steera`)."""
        return tekst_steera(tresc)

    @staticmethod
    def dopisek_w_steerze(tresc: str, tekst: str) -> bool:
        """Wiersz `steer` niesie ten dopisek (funkcja modułu `dopisek_w_steerze`)."""
        return dopisek_w_steerze(tresc, tekst)

    def ostatni_uzytkownika(self, profil: str, sesje: Iterable[str]) -> tuple[str, str]:
        return self._sonda(profil, ostatni_uzytkownika, list(sesje), domyslna=("", "")) or ("", "")

    def dzierzawy_profilu(self, profil: str, teraz: float) -> list[dict]:
        return self._sonda(profil, dzierzawy_profilu, teraz, domyslna=[])


# ----------------------------------------------------------------------------------------------- sondy state.db

PLATFORMA_RE = re.compile(r":platform=([^:]+)$")      # turn= też ma dwukropki: kotwica na końcu


def platforma(holder: str) -> str:
    """Platforma tury z posiadacza dzierżawy (`pid=…:turn=…:platform=<p>`)."""
    m = PLATFORMA_RE.search(str(holder or ""))
    return m.group(1) if m else ""


def _w(sesje: list[str]) -> str:
    return ", ".join("?" * len(sesje))


def dzierzawy(state_db: Path | str, sesje: list[str], teraz: float) -> list[dict]:
    """Ważne (`expires_at > teraz`) dzierżawy tury na sesjach rodowodu (klucz = korzeń kompresji, więc pytamy
    o każdy id rodowodu)."""
    if not sesje:
        return []
    with _odczyt(state_db) as conn:
        rows = conn.execute(f"SELECT conversation_id, holder, acquired_at, expires_at FROM session_turn_leases "
                            f"WHERE conversation_id IN ({_w(sesje)}) AND expires_at > ?", (*sesje, teraz)).fetchall()
    return [{"sesja_id": r["conversation_id"], "platforma": platforma(r["holder"]), "od": float(r["acquired_at"]),
             "do": float(r["expires_at"])} for r in rows if _zywy_posiadacz(r["holder"])]


def _zywy_posiadacz(holder: str) -> bool:
    """Po zabiciu bramy w bazie może pozostać jeszcze ważna dzierżawa nieistniejącego procesu. Za martwy uchodzi tylko
    proces, którego system na pewno nie zna; numer z innej przestrzeni procesów (`pidns`, kontener) nic nie mówi."""
    m = re.match(r"pid=(\d+)(?::pidns=(\d+))?(?::|$)", holder or "")
    if not m or not int(m[1]):
        return True
    pid = int(m[1])
    if os.name == "nt":
        return _zywy_windows(pid)
    if m[2]:
        try:
            if f"[{m[2]}]" not in os.readlink("/proc/self/ns/pid"):
                return True
        except OSError:
            return True
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    except (PermissionError, OverflowError):
        pass
    return True


def _zywy_windows(pid: int) -> bool:
    """`os.kill(pid, 0)` to na Windows Ctrl+C. Odmowa dostępu = proces działa (np. brama uruchomiona jako administrator)."""
    import ctypes
    from ctypes import wintypes

    k32 = ctypes.WinDLL("kernel32", use_last_error=True)
    k32.OpenProcess.restype = wintypes.HANDLE
    k32.OpenProcess.argtypes = [wintypes.DWORD, wintypes.BOOL, wintypes.DWORD]
    k32.GetExitCodeProcess.argtypes = [wintypes.HANDLE, ctypes.POINTER(wintypes.DWORD)]
    k32.CloseHandle.argtypes = [wintypes.HANDLE]
    uchwyt = k32.OpenProcess(0x1000, False, pid)            # PROCESS_QUERY_LIMITED_INFORMATION
    if not uchwyt:
        return ctypes.get_last_error() != 87                # ERROR_INVALID_PARAMETER: nie ma takiego procesu
    try:
        kod = wintypes.DWORD()
        return not k32.GetExitCodeProcess(uchwyt, ctypes.byref(kod)) or kod.value == 259       # STILL_ACTIVE
    finally:
        k32.CloseHandle(uchwyt)


def dzierzawy_profilu(state_db: Path | str, teraz: float) -> list[dict]:
    """Wszystkie ważne dzierżawy tur profilu (praca floty do `praca.json`, obce tury na osi floty: `od` = start
    tury, część klucza wpisu osi)."""
    with _odczyt(state_db) as conn:
        rows = conn.execute("SELECT conversation_id, holder, acquired_at, expires_at FROM session_turn_leases "
                            "WHERE expires_at > ?", (teraz,)).fetchall()
    return [{"sesja_id": r["conversation_id"], "platforma": platforma(r["holder"]), "od": float(r["acquired_at"] or 0),
             "do": float(r["expires_at"])} for r in rows if _zywy_posiadacz(r["holder"])]


def bez_kontekstu_tury(tekst: str) -> str:
    """Tekst wiersza użytkownika bez kontekstu tury, który Hermes utrwala w wiadomości z obrazem (KONTEKST_TURY);
    tylko wiersze użytkownika: odpowiedź asystenta może zawierać ten znacznik jako zwykły tekst."""
    return tekst.split(KONTEKST_TURY, 1)[0]


def _tresc_wiersza(raw: Any, uzytkownik: bool = False) -> str:
    if isinstance(raw, str) and raw.startswith(PREFIKS_JSON):
        raw = _json(raw[len(PREFIKS_JSON):], raw)
    tekst = tekst_tresci(raw)
    return bez_kontekstu_tury(tekst) if uzytkownik else tekst


def nasz_wiersz(state_db: Path | str, sesje: list[str], sha: str, od_ts: float) -> int | None:
    """Id wiersza użytkownika naszej tury: treść (trwała projekcja) o skrócie `sha`, czas ≥ `od_ts` (wyslany_at − 2 s).
    Hermes zapisuje go raz, na starcie tury, gdy już trzyma dzierżawę."""
    if not sesje or not sha:
        return None
    with _odczyt(state_db) as conn:
        rows = conn.execute(f"SELECT id, content FROM messages WHERE session_id IN ({_w(sesje)}) AND role = 'user' "
                            f"AND timestamp >= ? ORDER BY id", (*sesje, od_ts)).fetchall()
    for r in rows:
        if hashlib.sha256(_tresc_wiersza(r["content"], True).encode("utf-8", "surrogatepass")).hexdigest() == sha:
            return int(r["id"])
    return None


def odpowiedz_po(state_db: Path | str, sesje: list[str], po_id: int) -> bool:
    """Czy ta tura ma widoczną odpowiedź, także po długiej serii narzędzi."""
    return bool(_tekst_tury(state_db, sesje, po_id, -1, z_bledem=False))


def wiadomosci_po(state_db: Path | str, sesje: list[str], po_id: int) -> list[tuple[str, str]]:
    """(rola, tekst) nowych wierszy po `po_id`, które mogą być wiadomością dla właściciela (licznik nieprzeczytanych
    obserwatora): asystent z tekstem bez `tool_calls` (koniec tury albo `failed_turn`) i zwykły wiersz użytkownika
    (raport rutyny `[Cron delivery: …]` rozpoznaje obserwator). Kroki narzędzi (także tekst przy wywołaniu narzędzia),
    wyniki narzędzi, wiersze ukryte, `model_only` i rodzaje systemowe odpadają; wiersz, który tylko podmienia pozycję
    widoczną już do `po_id` (ten sam `display_order` tej sesji), też."""
    if not sesje:
        return []
    with _odczyt(state_db) as conn:
        rows = conn.execute(f"SELECT session_id, role, content, tool_calls, display_kind, display_metadata, display_order "
                            f"FROM messages WHERE session_id IN ({_w(sesje)}) AND id > ? AND role IN ('assistant', 'user')"
                            f"{_WIDOCZNE} ORDER BY id", (*sesje, po_id)).fetchall()
        out, pozycje = [], set()
        for r in rows:
            meta = _meta(r["display_metadata"]) or {}
            rodzaj = rodzaj_wiersza(r["role"], r["display_kind"], meta) or ""
            if r["role"] == "assistant" and (rodzaj not in ("", "failed_turn") or _json(r["tool_calls"], None)):
                continue
            if (r["role"] == "user" and rodzaj) or meta.get("model_only"):
                continue
            tekst = _tresc_wiersza(r["content"], r["role"] == "user").strip()
            if not tekst:
                continue
            if r["display_order"] is not None:
                poz = (r["session_id"], r["display_order"])
                if poz in pozycje or conn.execute("SELECT 1 FROM messages WHERE session_id = ? AND display_order = ? "
                                                  "AND id <= ? LIMIT 1", (*poz, po_id)).fetchone():
                    continue
                pozycje.add(poz)
            out.append((r["role"], tekst))
        return out


def odpowiedz_tury(state_db: Path | str, sesje: list[str], po_id: int, maks: int = 400) -> str:
    """Ostatni tekst asystenta bez `tool_calls` w turze, która zaczęła się wierszem użytkownika `po_id`: do
    następnego wiersza użytkownika innego niż dopisek (`steer`) i najwyżej `maks` wierszy (wynik wpisu osi floty)."""
    return _tekst_tury(state_db, sesje, po_id, maks, z_bledem=True)


def _tekst_tury(state_db, sesje, po_id, maks, *, z_bledem: bool) -> str:
    if not sesje or po_id <= 0:
        return ""
    wynik = ""
    with _odczyt(state_db) as conn:
        rows = conn.execute(f"SELECT role, content, tool_calls, display_kind, display_metadata FROM messages "
                            f"WHERE session_id IN ({_w(sesje)}) AND id > ? AND role IN ('assistant', 'user')"
                            f"{_WIDOCZNE} ORDER BY id LIMIT ?", (*sesje, po_id, maks))
        for r in rows:
            if (_meta(r["display_metadata"]) or {}).get("model_only"):
                continue
            rodzaj = r["display_kind"] or ""
            if r["role"] == "user":
                if rodzaj != "steer":
                    break
                continue
            if rodzaj == "failed_turn" and not z_bledem:
                return ""
            if rodzaj in ("", "failed_turn") and not _json(r["tool_calls"], None):
                tekst = _tresc_wiersza(r["content"]).strip()
                if tekst and tekst != "[SILENT]":
                    wynik = tekst
    return wynik


def stan_sesji(state_db: Path | str, sesje: list[str]) -> dict:
    """Znak wodny obserwatora: najwyższe id wiadomości i liczba wierszy skompaktowanych (pokolenie kompresji)."""
    if not sesje:
        return {"max_id": 0, "skompaktowane": 0}
    with _odczyt(state_db) as conn:
        r = conn.execute(f"SELECT COALESCE(MAX(id), 0), COALESCE(SUM(compacted = 1), 0) FROM messages "
                         f"WHERE session_id IN ({_w(sesje)})", sesje).fetchone()
    return {"max_id": int(r[0] or 0), "skompaktowane": int(r[1] or 0)}


ZUZYCIE_ZERO = {"wejscie": 0, "wyjscie": 0, "cache_odczyt": 0, "cache_zapis": 0, "koszt": 0.0, "znaki": 0}


LOG_PROMPT_OGON = 400_000                    # bajty końca agent.log czytane przy liczniku kontekstu
API_CALL_IN = re.compile(r"API call #\d+: .*?\bin=(\d+)")


def prompt_z_logu(sciezka: Path | str, sesja: str) -> int:
    """Tokeny wejścia ostatniego wiersza `API call #N … in=` sesji `[sesja]` w końcówce agent.log, 0 gdy brak."""
    try:
        with open(sciezka, "rb") as f:
            f.seek(0, 2)
            f.seek(max(0, f.tell() - LOG_PROMPT_OGON))
            wiersze = f.read().decode("utf-8", "replace").splitlines()
    except OSError:
        return 0
    znak = f"[{sesja}]"
    for w in reversed(wiersze):
        if znak in w and "API call #" in w:
            m = API_CALL_IN.search(w)
            if m:
                return int(m.group(1))
    return 0


def zuzycie(state_db: Path | str, sesje: list[str]) -> dict:
    """Licznik panelu (komendy.py `licznik`): liczniki tokenów i koszt z wierszy `sessions` rodowodu (Hermes zapisuje
    je w trakcie tury) i rozmiar kontekstu najnowszej sesji rodowodu w znakach (wiersze aktywne, nie skompaktowane:
    to, co model dostanie w następnym wywołaniu, bez promptu systemowego i narzędzi)."""
    if not sesje:
        return dict(ZUZYCIE_ZERO)
    with _odczyt(state_db) as conn:
        r = conn.execute(
            "SELECT COALESCE(SUM(input_tokens), 0), COALESCE(SUM(output_tokens), 0), COALESCE(SUM(cache_read_tokens), 0), "
            "COALESCE(SUM(cache_write_tokens), 0), COALESCE(SUM(CASE WHEN actual_cost_usd > 0 THEN actual_cost_usd "
            f"ELSE estimated_cost_usd END), 0) FROM sessions WHERE id IN ({_w(sesje)})", sesje).fetchone()
        z = conn.execute("SELECT COALESCE(SUM(LENGTH(COALESCE(content, '')) + LENGTH(COALESCE(tool_calls, ''))), 0) "
                         "FROM messages WHERE session_id = ? AND active = 1 AND compacted = 0", (sesje[-1],)).fetchone()
    return {"wejscie": int(r[0] or 0), "wyjscie": int(r[1] or 0), "cache_odczyt": int(r[2] or 0),
            "cache_zapis": int(r[3] or 0), "koszt": float(r[4] or 0), "znaki": int(z[0] or 0)}


def dzieci_kompresji(state_db: Path | str, sesje: list[str]) -> list[tuple[str, str]]:
    """(dziecko, rodzic): sesje potomne rodowodu, których rodzic skończył się kompresją z rotacją."""
    if not sesje:
        return []
    with _odczyt(state_db) as conn:
        return [(r[0], r[1]) for r in conn.execute(
            f"SELECT s.id, s.parent_session_id FROM sessions s JOIN sessions p ON p.id = s.parent_session_id "
            f"WHERE s.parent_session_id IN ({_w(sesje)}) AND p.end_reason = 'compression' ORDER BY s.started_at, s.id",
            sesje)]


def ostatni_uzytkownika(state_db: Path | str, sesje: list[str]) -> tuple[str, str]:
    """(treść, display_kind) najnowszego wiersza użytkownika rodowodu (rodzaj obcej tury: `[kanban]` = budzenie,
    `steer` = dopisek w trakcie tury)."""
    if not sesje:
        return "", ""
    with _odczyt(state_db) as conn:
        r = conn.execute(f"SELECT content, display_kind, display_metadata FROM messages "
                         f"WHERE session_id IN ({_w(sesje)}) AND role = 'user' ORDER BY id DESC LIMIT 1",
                         sesje).fetchone()
    if not r:
        return "", ""
    return _tresc_wiersza(r["content"], True), rodzaj_wiersza("user", r["display_kind"], _meta(r["display_metadata"])) or ""


STEER_OTWARCIE = "[OUT-OF-BAND USER MESSAGE"          # agent/prompt_builder.py STEER_MARKER_OPEN (początek)
STEER_ZAMKNIECIE = "[/OUT-OF-BAND USER MESSAGE]"


_ZNAK_DOPISKU = re.compile(r"(?m)^\[Panel: dopisek p_[0-9a-f]{21}\]$")
PRZYPOMNIENIE = ("[Panel: dopisek w trakcie pracy. Odpowiedz właścicielowi krótko i w tej samej turze pracuj dalej nad "
                 "wcześniejszym zleceniem: „{zlecenie}”. Turę kończysz, gdy jest zrobione albo gdy właściciel je odwołał "
                 "lub zmienił.]")
PRZYPOMNIENIE_EN = ("[Panel: follow-up during work. Answer the owner briefly and, in the same turn, keep working on the "
                    "earlier task: “{zlecenie}”. End the turn when it is done or when the owner cancelled or changed it.]")
PRZYPOMNIENIE_MAKS = 300
# linie, które panel dokłada do dopisku (przypomnienie i znak przebiegu): agent je dostaje, rozmowa ich nie pokazuje
_LINIE_PANELU = re.compile(r"(?m)\n*^\[Panel: (?:dopisek p_[0-9a-f]{21}\]|"
                           r"(?:dopisek w trakcie pracy|follow-up during work)\.[^\n]*\])$")


def z_przypomnieniem(tekst: str, zlecenie: str, angielski: bool = False) -> str:
    """Dopisek ze zleceniem, które trwa: bez niego model odpowiada na sam dopisek i kończy turę."""
    zlecenie = " ".join(str(zlecenie or "").split())
    if not zlecenie:
        return tekst
    if len(zlecenie) > PRZYPOMNIENIE_MAKS:
        zlecenie = zlecenie[:PRZYPOMNIENIE_MAKS - 1].rstrip() + "…"
    return f"{tekst}\n\n{(PRZYPOMNIENIE_EN if angielski else PRZYPOMNIENIE).format(zlecenie=zlecenie)}"


def steery_po(state_db: Path | str, sesje: list[str], od_ts: float) -> list[str] | None:
    """Hermes może zapisać dopisek także jako zwykłą wiadomość użytkownika."""
    if not sesje:
        return None
    with _odczyt(state_db) as conn:
        ile = conn.execute(f"SELECT COUNT(*) FROM sessions WHERE id IN ({_w(sesje)})", sesje).fetchone()[0]
        if ile != len(sesje):
            return None
        rows = conn.execute(f"SELECT content, display_kind FROM messages WHERE session_id IN ({_w(sesje)}) "
                            f"AND role = 'user' AND timestamp >= ? ORDER BY id", (*sesje, od_ts)).fetchall()
    out = []
    for r in rows:
        tresc = _tresc_wiersza(r["content"], True)
        if r["display_kind"] == "steer" or tresc.strip().startswith(STEER_OTWARCIE) or _ZNAK_DOPISKU.search(tresc):
            out.append(tresc)
    return out


def tekst_steera(tresc: str) -> str:
    """Tekst dopisku z wiersza `steer` (Hermes owija go znacznikiem: otwarcie w pierwszej linii, zamknięcie w ostatniej);
    bez znacznika: cała treść."""
    t = str(tresc or "").strip()
    if t.startswith(STEER_OTWARCIE) and t.endswith(STEER_ZAMKNIECIE):
        _glowa, _, reszta = t.partition("\n")
        t = reszta[:-len(STEER_ZAMKNIECIE)].strip("\n")
    if "[Panel: " in t:
        t = _LINIE_PANELU.sub("", t).strip("\n")
    return t


def dopisek_w_steerze(tresc: str, tekst: str) -> bool:
    """Wiersz `steer` niesie dopisek `tekst` całymi liniami, po kolei (Hermes skleja kilka dopisków jednej tury
    znakiem nowej linii i obcina spacje z brzegów). Nie podciąg: krótki dopisek „ok” nie ukryje obcego „ok, usuń”."""
    szukane = str(tekst or "").strip().split("\n")
    if szukane == [""]:
        return False
    linie = tekst_steera(tresc).split("\n")
    return any(linie[i:i + len(szukane)] == szukane for i in range(len(linie) - len(szukane) + 1))


# ----------------------------------------------------------------------------------------------- CLI

def _odcisk(sciezka: Path) -> tuple[str, int]:
    return hashlib.sha256(sciezka.read_bytes()).hexdigest(), sciezka.stat().st_mtime_ns


def porownaj(state_db: Path | str, sesja_id: str, home: Path | str | None = None) -> dict:
    """Projekcja Hermesa kontra droga zapasowa na jednej sesji i dowód, że state.db się nie zmienił."""
    sciezka = Path(state_db)
    przed = _odcisk(sciezka)
    zapasowo = czytaj_zapasowo(sciezka, sesja_id)
    try:
        hermes = czytaj_hermes(sciezka, sesja_id, home=home or sciezka.parent)
        blad = None
    except Exception as exc:
        hermes, blad = None, f"{type(exc).__name__}: {exc}"
    po = _odcisk(sciezka)
    roznice = []
    if hermes is not None and zapasowo is not None:
        for i, (a, b) in enumerate(zip(hermes, zapasowo)):
            if a != b:
                roznice.append({"poz": i, "pola": sorted(k for k in a if a[k] != b.get(k))})
        if len(hermes) != len(zapasowo):
            roznice.append({"dlugosc": [len(hermes), len(zapasowo)]})
    return {"sesja": sesja_id, "hermes": None if hermes is None else len(hermes),
            "zapasowo": None if zapasowo is None else len(zapasowo), "blad_hermesa": blad,
            "rowne": blad is None and hermes == zapasowo, "roznice": roznice[:10],
            "state_db_bez_zmian": przed == po}


def main(argv: list[str] | None = None) -> int:
    import argparse

    ap = argparse.ArgumentParser(description="Czytnik sesji Hermesa (tylko do odczytu).")
    ap.add_argument("--porownaj", nargs=2, metavar=("STATE_DB", "SESJA"),
                    help="porównaj projekcję Hermesa z drogą zapasową na jednej sesji")
    ap.add_argument("--zapasowo", nargs=2, metavar=("STATE_DB", "SESJA"), help="wypisz pozycje drogą zapasową")
    ap.add_argument("--schemat", metavar="STATE_DB", help="sprawdź wymagane kolumny")
    a = ap.parse_args(argv)
    if a.porownaj:
        wynik = porownaj(*a.porownaj)
        print(json.dumps(wynik, ensure_ascii=False))
        return 0 if wynik["rowne"] and wynik["state_db_bez_zmian"] else 1
    if a.zapasowo:
        print(json.dumps(czytaj_zapasowo(*a.zapasowo), ensure_ascii=False, indent=1))
        return 0
    if a.schemat:
        brak = sprawdz_schemat(a.schemat)
        print(json.dumps({"brak": brak}))
        return 1 if brak else 0
    ap.print_help()
    return 2


if __name__ == "__main__":
    sys.exit(main())
