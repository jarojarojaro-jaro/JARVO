"""Jarvo HQ: logika pluginu bez FastAPI i bez importów Hermesa (da się ją testować).

Źródła danych (wszystko tylko do odczytu):
  - tablica kanban: $HERMES_HOME/kanban.db (SQLite, tryb ro): pytania zespołu dla aplikacji,
  - transkrypcje pracowników: $HERMES_HOME/profiles/<agent>/state.db (SQLite, tryb ro),
  - pliki floty w katalogach z PREVIEW_ROOTS (podgląd, „Odpal”, edytor).

Zapisów tu nie ma. Rozmowy idą przez API gatewaya (plugin_api.py), decyzje przez Jarva.
"""

from __future__ import annotations

import importlib.util
import json
import os
import re
import sqlite3
import sys
import time
from dataclasses import dataclass
from pathlib import Path
from typing import Any, Iterable


def _modul(nazwa: str):
    """Moduł wtyczki obok (sciezki.py, przenosne.py): załadowany przez plugin_api jako jarvo_hq_<nazwa> albo z pliku
    obok (scripts/jarvo_link.py i testy ładują sam hq_core.py)."""
    klucz = f"jarvo_hq_{nazwa}"
    mod = sys.modules.get(klucz)
    if mod is None:
        spec = importlib.util.spec_from_file_location(klucz, Path(__file__).with_name(f"{nazwa}.py"))
        mod = importlib.util.module_from_spec(spec)
        sys.modules[klucz] = mod
        spec.loader.exec_module(mod)
    return mod


sciezki = _modul("sciezki")
przenosne = _modul("przenosne")


def _hermes_root(home: str) -> Path:
    """Korzeń danych Hermesa. Wykonawca karty działa z HERMES_HOME profilu (`<root>/profiles/<agent>`), a dane floty
    leżą w `<root>/jarvo`: bez tego jarvo_link.py uruchomiony przez agenta szukałby ich w katalogu profilu."""
    return sciezki.korzen_danych(home)


HOME = _hermes_root(os.environ.get("HERMES_HOME", "/opt/data"))
JARVO_DIR = Path(os.environ.get("JARVO_DATA_DIR", str(HOME / "jarvo")))


def natywnie(env: dict | None = None) -> bool:
    """Instalacja natywna (docs/NATYWNIE.md): procesy Jarva mają JARVO_ROOT z jarvo/srodowisko.py; kontener go nie ma."""
    return bool(str((os.environ if env is None else env).get("JARVO_ROOT") or "").strip())

OPEN = {"triage", "todo", "ready", "running", "blocked", "review", "scheduled"}
ACTIVITY_LIMIT = 40

# Pliki, które GUI może pokazać (podgląd wyników agentów). Wszystko inne jest poza zasięgiem.
PREVIEW_ROOTS = ("workspaces", "missions", "knowledge", "inbox")   # inbox: pliki wysłane w czacie HQ
# katalogi kart kanbana obok katalogu Jarva: załączniki (<dane>/kanban/attachments: wyniki agentów, które Jarvo wysyła
# w czacie; 24.11 plik paczki z karty pokazywał „Nie udało się wczytać pliku”) i katalogi robocze zadań
# (<dane>/kanban/workspaces/<id>: film Wideografa w podglądzie na żywo i edytorze, 4.12)
PREVIEW_KANBAN = (("kanban", "attachments"), ("kanban", "workspaces"))

KIND_BY_EXT = {
    **{e: "image" for e in (".png", ".jpg", ".jpeg", ".webp", ".avif", ".gif", ".svg")},
    **{e: "video" for e in (".mp4", ".webm", ".mov")},
    **{e: "audio" for e in (".mp3", ".wav", ".m4a", ".aac", ".ogg", ".flac", ".opus")},
    ".pdf": "pdf", ".md": "text", ".txt": "text", ".csv": "text", ".json": "text", ".srt": "text",
    ".html": "html", ".htm": "html", ".zip": "archive", ".docx": "doc", ".xlsx": "doc", ".pptx": "doc",
}


# ----------------------------------------------------------------------------- fleet

def load_fleet(path: Path) -> list[dict]:
    """fleet.json generowany przez scripts/build.py (kolejność = kolejność we fleet.yaml)."""
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return []
    return [a for a in data.get("agents", []) if a.get("name")]


# ------------------------------------------------------------------------- sqlite

def _connect_ro(path: Path) -> sqlite3.Connection | None:
    if not path.exists():
        return None
    # `as_uri()` koduje `?`, `#`, `%` i spacje w ścieżce (katalog `x#mode=rw` nie zdejmie trybu ro) i daje
    # file:///C:/… na Windows
    conn = sqlite3.connect(path.resolve().as_uri() + "?mode=ro", uri=True, timeout=2)
    conn.row_factory = sqlite3.Row
    return conn


def _columns(conn: sqlite3.Connection, table: str) -> set[str]:
    return {r["name"] for r in conn.execute(f"PRAGMA table_info({table})")}


def _payload(raw: Any) -> dict:
    if isinstance(raw, dict):
        return raw
    try:
        val = json.loads(raw) if raw else {}
        return val if isinstance(val, dict) else {"value": val}
    except (TypeError, ValueError):
        return {"text": str(raw)}


TASK_COLS = ("id", "title", "body", "assignee", "status", "priority", "created_at", "started_at",
             "completed_at", "workspace_path", "result", "last_heartbeat_at", "current_run_id",
             "session_id", "block_kind", "skills", "last_failure_error")


def read_board(db_path: Path, now: float, window_s: int = 7 * 86400) -> dict:
    """Karty otwarte + zakończone w oknie czasu, zdarzenia, profil i start bieżącego runu, ostatnia blokada
    każdej zablokowanej karty (bez względu na wiek)."""
    conn = _connect_ro(db_path)
    if conn is None:
        return {"tasks": [], "events": [], "ok": False}
    try:
        cols = _columns(conn, "tasks")
        sel = ", ".join(c for c in TASK_COLS if c in cols)
        since = int(now - window_s)
        rows = conn.execute(
            f"SELECT {sel} FROM tasks WHERE status IN ({','.join('?' * len(OPEN))}) "
            f"OR COALESCE(completed_at, created_at) >= ?", (*OPEN, since)).fetchall()
        tasks = [dict(r) for r in rows]
        runs: dict[int, dict] = {}
        run_ids = [t["current_run_id"] for t in tasks if t.get("current_run_id")]
        if run_ids and "task_runs" in _tables(conn):
            q = f"SELECT id, profile, started_at FROM task_runs WHERE id IN ({','.join('?' * len(run_ids))})"
            runs = {r["id"]: dict(r) for r in conn.execute(q, run_ids)}
        for t in tasks:
            run = runs.get(t.get("current_run_id")) or {}
            t["worker"] = run.get("profile") or None
            t["run_started_at"] = run.get("started_at")
        events = [dict(r) for r in conn.execute(
            "SELECT task_id, kind, payload, created_at FROM task_events WHERE created_at >= ? "
            "ORDER BY created_at DESC, id DESC LIMIT 400", (since,))]
        blocked = [t["id"] for t in tasks if t.get("status") == "blocked"]
        if blocked:
            seen_blocked = {e["task_id"] for e in events if e["kind"] == "blocked"}
            missing = [b for b in blocked if b not in seen_blocked]
            if missing:                                # jedno przejście po zdarzeniach zamiast zapytania na kartę
                latest: dict[str, dict] = {}
                q = ("SELECT id, task_id, kind, payload, created_at FROM task_events WHERE kind = 'blocked' "
                     f"AND task_id IN ({','.join('?' * len(missing))})")
                for r in conn.execute(q, missing):
                    cur = latest.get(r["task_id"])
                    if cur is None or (r["created_at"], r["id"]) > (cur["created_at"], cur["id"]):
                        latest[r["task_id"]] = dict(r)
                for tid in missing:
                    if tid in latest:
                        row = latest[tid]
                        row.pop("id")
                        events.append(row)
        for e in events:
            e["payload"] = _payload(e.get("payload"))
        return {"tasks": tasks, "events": events, "ok": True}
    finally:
        conn.close()


def _tables(conn: sqlite3.Connection) -> set[str]:
    return {r["name"] for r in conn.execute("SELECT name FROM sqlite_master WHERE type='table'")}


# ------------------------------------------------------------------------ activity

TOOL_LABELS = {
    # nazwa narzędzia → (ikona, czasownik); ikony mapuje frontend
    "web_search": ("search", "szuka"), "web_extract": ("page", "czyta stronę"), "web_crawl": ("page", "przegląda stronę"),
    "terminal": ("terminal", "terminal"), "execute_code": ("terminal", "liczy w Pythonie"),
    "read_file": ("file", "czyta"), "write_file": ("write", "pisze"), "patch": ("write", "poprawia"),
    "search_files": ("search", "przeszukuje pliki"),
    "browser_exec": ("browser", "w przeglądarce"),
    "browser_vault": ("browser", "sejf przeglądarki"),
    "browser_vault_new_login": ("browser", "zakłada konto w sejfie"),
    "vision_analyze": ("eye", "ogląda obraz"), "image_generate": ("image", "generuje obraz"), "video_generate": ("video", "generuje wideo"),
    "text_to_speech": ("audio", "nagrywa głos"),
    "skill_view": ("book", "czyta skill"), "skills_list": ("book", "przegląda skille"),
    "memory": ("memory", "zapisuje w pamięci"), "session_search": ("memory", "szuka w historii"),
    "todo": ("check", "planuje kroki"), "clarify": ("question", "dopytuje"),
    "delegate_task": ("team", "deleguje podzadanie"),
    "kanban_create": ("card", "zakłada kartę"), "kanban_comment": ("card", "komentuje kartę"),
    "kanban_complete": ("done", "zamyka kartę"), "kanban_block": ("block", "blokuje kartę"),
    "kanban_request_review": ("review", "oddaje do oceny"), "kanban_request_changes": ("review", "odsyła do poprawki"),
    "kanban_list": ("card", "przegląda tablicę"), "kanban_show": ("card", "czyta kartę"),
    "cronjob": ("clock", "ustawia rutynę"),
    # narzędzia sesji omp (Operator, Kernel): sesja podaje samą nazwę (20.12 właściciel: „jest wait, rozwijam i nic nie ma”)
    "bash": ("terminal", "terminal"), "read": ("file", "czyta"), "edit": ("write", "poprawia plik"),
    "ast_edit": ("write", "poprawia plik"), "write": ("write", "pisze plik"), "grep": ("search", "szuka w plikach"),
    "glob": ("search", "szuka plików"), "eval": ("terminal", "uruchamia kod"), "task": ("team", "zleca podagentowi"),
    "wait": ("clock", "czeka na pracę w tle"),
}


# te same czasowniki po angielsku (HQ po angielsku, gdy dashboard ma inny język niż polski)
TOOL_VERBS_EN = {
    "web_search": "searching", "web_extract": "reading page", "web_crawl": "browsing site", "terminal": "terminal",
    "execute_code": "running Python", "read_file": "reading", "write_file": "writing", "patch": "editing",
    "search_files": "searching files", "browser_exec": "in browser", "browser_vault": "browser vault",
    "browser_vault_new_login": "saving new login",
    "vision_analyze": "looking at image", "image_generate": "generating image", "video_generate": "generating video",
    "text_to_speech": "recording voice", "skill_view": "reading skill", "skills_list": "browsing skills",
    "memory": "saving to memory", "session_search": "searching history", "todo": "planning steps", "clarify": "asking",
    "delegate_task": "delegating subtask", "kanban_create": "creating card", "kanban_comment": "commenting on card",
    "kanban_complete": "closing card", "kanban_block": "blocking card", "kanban_request_review": "sending for review",
    "kanban_request_changes": "requesting changes", "kanban_list": "checking the board", "kanban_show": "reading card",
    "cronjob": "setting a routine",
    "bash": "terminal", "read": "reading", "edit": "editing a file", "ast_edit": "editing a file", "write": "writing a file",
    "grep": "searching files", "glob": "finding files", "eval": "running code", "task": "delegating to a subagent",
    "wait": "waiting for background work",
}


def tool_label(name: str | None, args: Any = None) -> dict:
    """Czytelny opis wywołania narzędzia: ikona, czasownik i krótki szczegół z argumentów."""
    name = name or "?"
    icon, verb = TOOL_LABELS.get(name, ("tool", name.replace("_", " ")))
    verb_en = TOOL_VERBS_EN.get(name, name.replace("_", " "))
    if name.startswith("kanban_") and name not in TOOL_LABELS:
        icon, verb = "card", "kanban: " + name[7:].replace("_", " ")
        verb_en = verb
    if name.startswith("browser_") and name not in TOOL_LABELS:
        icon = "browser"
    args = _payload(args) if not isinstance(args, dict) else args
    detail = ""
    if name == "browser_exec" and isinstance(args.get("code"), str):
        first = args["code"].lstrip().splitlines()[0].strip() if args["code"].strip() else ""
        if first.startswith("#"):
            detail = first.lstrip("#").strip()
    if not detail:
        for key in ("query", "url", "path", "command", "code", "prompt", "title", "name", "summary", "reason", "goal", "text"):
            val = args.get(key)
            if isinstance(val, str) and val.strip():
                detail = " ".join(val.split())
                break
    if len(detail) > 140:
        detail = detail[:137] + "…"
    return {"tool": name, "icon": icon, "verb": verb, "verb_en": verb_en, "detail": detail}


def activity_from_messages(messages: Iterable[dict], limit: int = ACTIVITY_LIMIT) -> list[dict]:
    """Wiadomości sesji (format Hermesa/OpenAI) → oś zdarzeń „co agent robi” (najnowsze na końcu)."""
    items: list[dict] = []
    pending: dict[str, dict] = {}
    for m in messages:
        role = m.get("role")
        ts = m.get("timestamp")
        if role == "assistant":
            calls = m.get("tool_calls")
            if isinstance(calls, str):
                try:
                    calls = json.loads(calls)
                except ValueError:
                    calls = []
            text = (m.get("content") or "").strip() if isinstance(m.get("content"), str) else ""
            if text:
                items.append({"ts": ts, "kind": "say", "text": _clip(text, 600)})
            for c in calls or []:
                fn = c.get("function") or {}
                item = {"ts": ts, "kind": "tool", **tool_label(fn.get("name") or c.get("name"), fn.get("arguments")),
                        "status": "running"}
                items.append(item)
                if c.get("id"):
                    pending[c["id"]] = item
        elif role == "tool":
            item = pending.get(m.get("tool_call_id") or "")
            content = m.get("content") if isinstance(m.get("content"), str) else json.dumps(m.get("content"))
            failed = bool(re.match(r'^\s*(\{"error"|error:|BLOCKED:)', content or "", re.I))
            if item is not None:
                item["status"] = "error" if failed else "done"
                item["result"] = _clip(content or "", 240)
            else:
                items.append({"ts": ts, "kind": "tool", **tool_label(m.get("tool_name")),
                              "status": "error" if failed else "done", "result": _clip(content or "", 240)})
        elif role == "user" and isinstance(m.get("content"), str) and m.get("display_kind") != "hidden":
            items.append({"ts": ts, "kind": "brief", "text": _clip(m["content"], 400)})
    return items[-limit:]


def _clip(text: str, n: int) -> str:
    text = text.strip()
    return text if len(text) <= n else text[: n - 1] + "…"


def read_session_messages(state_db: Path, session_id: str | None, since: float | None = None,
                          limit: int = 120) -> tuple[str | None, list[dict]]:
    """Ostatnie wiadomości sesji pracownika. Bez session_id: najnowsza sesja rozpoczęta po `since`."""
    conn = _connect_ro(state_db)
    if conn is None:
        return None, []
    try:
        tables = _tables(conn)
        if "messages" not in tables:
            return None, []
        if not session_id and "sessions" in tables and since:
            scols = _columns(conn, "sessions")
            if "started_at" in scols:
                # tylko sesje pracowników: bez rozmów (API/HQ, Telegram) i rutyn crona
                src = " AND COALESCE(source, '') NOT IN ('api_server', 'jarvo-hq', 'telegram', 'cron')" \
                    if "source" in scols else ""
                row = conn.execute(f"SELECT id FROM sessions WHERE started_at >= ?{src} ORDER BY started_at DESC LIMIT 1",
                                   (since - 5,)).fetchone()
                session_id = row["id"] if row else None
        if not session_id:
            return None, []
        mcols = _columns(conn, "messages")
        want = [c for c in ("role", "content", "tool_calls", "tool_call_id", "tool_name", "timestamp", "display_kind")
                if c in mcols]
        where = "session_id = ?" + (" AND active = 1" if "active" in mcols else "")
        rows = conn.execute(f"SELECT {', '.join(want)} FROM messages WHERE {where} ORDER BY id DESC LIMIT ?",
                            (session_id, limit)).fetchall()
        return session_id, [dict(r) for r in reversed(rows)]
    except sqlite3.Error:
        return session_id, []
    finally:
        conn.close()


# ------------------------------------------------------------------------ decyzje

def _last_event(events: list[dict], task_id: str, kind: str) -> dict | None:
    return next((e for e in events if e["task_id"] == task_id and e["kind"] == kind), None)


def decisions(board: dict) -> list[dict]:
    """Pytania zespołu z tablicy (read_board): zablokowane karty czekające na właściciela i karty porzucone po
    błędach (`kind: failed`), od najstarszej. Aplikacja pokazuje je w „Czeka na Ciebie”."""
    tasks, events = board.get("tasks", []), board.get("events", [])
    decisions = []
    for t in tasks:
        if t.get("status") != "blocked":
            continue
        # karta porzucona po błędach (pracownik padał): pokazujemy przyczynę i „Ponów”, nie pytanie
        gave = _last_event(events, t["id"], "gave_up")
        blk = _last_event(events, t["id"], "blocked")
        if gave and (not blk or (gave.get("created_at") or 0) >= (blk.get("created_at") or 0)):
            gp = gave.get("payload", {})
            err = str(gp.get("error") or "").strip().splitlines()
            decisions.append({"task_id": t["id"], "title": t.get("title"), "assignee": t.get("assignee"),
                              "kind": "failed", "failures": gp.get("failures"),
                              "reason": (err[-1] if err else "")[:300],
                              "since": gave.get("created_at") or t.get("created_at")})
            continue
        if t.get("block_kind") in (None, "", "needs_input"):
            ev = blk or {}
            p = ev.get("payload", {})
            if p.get("kind") not in (None, "needs_input"):
                continue
            decisions.append({"task_id": t["id"], "title": t.get("title"), "assignee": t.get("assignee"),
                              "reason": p.get("reason") or "", "since": ev.get("created_at") or t.get("created_at")})
    decisions.sort(key=lambda d: d.get("since") or 0)
    return decisions


# --------------------------------------------------------------------------- outputs

@dataclass
class Roots:
    jarvo_dir: Path = JARVO_DIR
    korzen: Path = HOME           # korzeń danych: stare ścieżki /opt/data/… wskazują pod niego (sciezki.na_dysk)

    def allowed(self) -> list[Path]:
        return [(self.jarvo_dir / r).resolve() for r in PREVIEW_ROOTS] + [self.jarvo_dir.parent.joinpath(*k).resolve() for k in PREVIEW_KANBAN]


def safe_path(raw: str, roots: Roots) -> Path | None:
    """Ścieżka pliku do podglądu, tylko wewnątrz dozwolonych katalogów (bez ../ i symlinków na zewnątrz). Przyjmuje
    też alias /opt/data/… starych rozmów i zapis Git Bash /c/… (sciezki.na_dysk); sprawdzana jest ścieżka po zamianie.
    Plik z poświadczeniami (.env, auth.json, *.token, klucze: ochrona.poufny_krok) nie wychodzi z żadnego korzenia."""
    if not raw or "\x00" in raw:
        return None
    try:
        p = Path(sciezki.na_dysk(raw, getattr(roots, "korzen", HOME))).resolve(strict=True)
    except (OSError, RuntimeError):
        return None
    for root in roots.allowed():
        try:
            p.relative_to(root)
        except ValueError:
            continue
        return p if p.is_file() and not _modul("ochrona").poufny_krok(p.as_posix()) else None
    return None


def _within(p: Path, root: Path) -> bool:
    try:
        p.relative_to(root)
        return True
    except ValueError:
        return False


# ------------------------------------------------------------------------- załączniki czatu
ATTACH_MARK = "📎 "            # linia wiadomości ze ścieżką załącznika (czytelna dla agenta i dla GUI)
UPLOAD_MAX = 50 * 1024 * 1024


# nazwy urządzeń Windows (docs/NATYWNIE.md W18): „CON”, „nul.txt” czy „COM1.tar.gz” nie dają się zapisać jako plik
ZAREZERWOWANE = frozenset({"con", "prn", "aux", "nul", *(f"{p}{n}" for p in ("com", "lpt") for n in "0123456789¹²³")})


def safe_upload_name(raw: str | None) -> str:
    """Nazwa pliku z przeglądarki → bezpieczna nazwa w inbox (bez katalogów, ukrycia i znaków innych niż litery, cyfry,
    „._-”), w NFC (macOS podaje litery z ogonkami rozłożone) i z „_” przed nazwą urządzenia Windows (W18). Ta sama
    nazwa na każdym systemie: plik z inbox przenosi się między komputerami."""
    import unicodedata

    name = Path(unicodedata.normalize("NFC", str(raw or "")).replace("\\", "/")).name
    stem, dot, ext = name.rpartition(".")
    if not dot:
        stem, ext = name, ""
    stem = re.sub(r"[^\w.-]+", "_", stem, flags=re.UNICODE).strip("._-")[:80] or "plik"
    if stem.split(".", 1)[0].lower() in ZAREZERWOWANE:   # Windows patrzy na nazwę przed pierwszą kropką
        stem = f"_{stem}"
    ext = re.sub(r"[^A-Za-z0-9]", "", ext)[:8].lower()
    return f"{stem}.{ext}" if ext else stem


def upload_target(inbox: Path, raw_name: str | None, now: float) -> Path:
    """Wolna ścieżka w inbox/<data>/ (plik.png, plik-2.png…). Wiszące dowiązanie też zajmuje nazwę (`lexists`):
    `exists()` widzi je jako wolne, a `open(O_CREAT | O_EXCL)` i tak go nie otworzy, więc każda próba wracałaby
    do tej samej nazwy."""
    day = inbox / time.strftime("%Y-%m-%d", time.localtime(now))
    name = safe_upload_name(raw_name)
    stem, dot, ext = name.rpartition(".")
    if not dot:
        stem, ext = name, ""
    p, n = day / name, 1
    while os.path.lexists(p):
        n += 1
        p = day / (f"{stem}-{n}.{ext}" if ext else f"{stem}-{n}")
    return p


# ------------------------------------------------------------------------- wpis pliku (załącznik, plik w rozmowie)


def file_entry(p: Path, base: Path | None = None) -> dict:
    st = p.stat()
    return {"path": p.as_posix(), "name": p.name, "rel": p.relative_to(base).as_posix() if base else p.name,
            "size": st.st_size, "mtime": st.st_mtime, "kind": KIND_BY_EXT.get(p.suffix.lower(), "other")}


# wspólne biblioteki animacji (three, gsap) z katalogu narzędzi Wideografa: ten sam /_lib/ co w html_wideo.py
LIB_ROOT = Path(os.environ.get("JARVO_NARZEDZIA", str(JARVO_DIR / "narzedzia"))) / "node" / "node_modules"
# /_lib/jarvo/… = moduły Wideografa (ruch.js, kreska.js, morph.js, crt.js, plotno.js, piksel.js, os_czasu.js, huashu_pl.js…), kopia z narzedzia.py sync_jarvo_js (instaluj html, każdy html_wideo.py)
JARVO_JS_ROOT = LIB_ROOT.parent.parent / "jarvo-js"
# /_lib/kroje/… = kroje OFL z polskimi znakami, te same pliki co edytor HQ (animacja: <link href="/_lib/kroje/kroje.css">)
_TU = Path(__file__).resolve().parent
KROJE_ROOT = next((d for d in (_TU / "dist" / "fonts" / "kroje", _TU.parent / "web" / "fonts" / "kroje")
                   if (d / "kroje.css").is_file()), _TU / "dist" / "fonts" / "kroje")
# /_lib/huashu/… = silnik huashu-art-motion (style malarskie, gramatyki explainera), instalacja narzedzia.py instaluj huashu
HUASHU_ROOT = LIB_ROOT.parent.parent / "huashu-art-motion" / "scripts" / "engine"
# /_lib/silnikjava/… = silnik rysowanych filmów (src/, kroje stylów), /_lib/malarz/… = jego malarz (pracownia), bez
# kropki w adresie (.claude/skills/malarz); instalacja narzedzia.py instaluj silnikjava
SILNIKJAVA_ROOT = LIB_ROOT.parent.parent / "silnikjava"
MALARZ_ROOT = SILNIKJAVA_ROOT / ".claude" / "skills" / "malarz"


def lib_file(rel: str, root: Path | None = None, jarvo_root: Path | None = None,
             kroje_root: Path | None = None, huashu_root: Path | None = None,
             silnikjava_root: Path | None = None, malarz_root: Path | None = None) -> Path | None:
    """Plik biblioteki spod node_modules narzędzi, `jarvo/…` z modułów Wideografa, `kroje/…` z krojów edytora,
    `huashu/…` z silnika huashu-art-motion, `silnikjava/…` z silnika rysowanych filmów albo `malarz/…` z jego
    malarza (bez ukrytych, bez wyjścia poza katalog, także symlinkiem)."""
    root = (root or LIB_ROOT)
    parts = [x for x in rel.split("/") if x]
    if not parts or any(x.startswith(".") or "\x00" in x or "\\" in x for x in parts):
        return None
    if parts[0] in ("jarvo", "kroje", "huashu", "silnikjava", "malarz"):
        root = {"jarvo": jarvo_root or JARVO_JS_ROOT, "kroje": kroje_root or KROJE_ROOT,
                "huashu": huashu_root or HUASHU_ROOT, "silnikjava": silnikjava_root or SILNIKJAVA_ROOT,
                "malarz": malarz_root or MALARZ_ROOT}[parts[0]]
        parts = parts[1:]
        if not parts:
            return None
    try:
        base = root.resolve(strict=True)
        p = base.joinpath(*parts).resolve(strict=True)
    except (OSError, RuntimeError):
        return None
    return p if p.is_file() and _within(p, base) else None


def compose_message(text: str, attachments: list[str]) -> str:
    """Wiadomość do agenta: tekst + ścieżki załączników (agent czyta pliki swoimi narzędziami)."""
    text = (text or "").strip()
    if not attachments:
        return text
    lines = "\n".join(ATTACH_MARK + a for a in attachments)
    head = text or "(bez komentarza)"
    return f"{head}\n\nZałączniki (pliki na dysku floty):\n{lines}"


# ------------------------------------------------------------------------ „Odpal” (podgląd stron)
# Katalogi, od których liczymy stronę: ścieżki absolutne (/assets/…) w zbudowanym serwisie działają.
SITE_DIRS = {"out", "dist", "build", "public", "site", "_site", "www"}


def site_root(file: Path, roots: Roots) -> Path:
    """Katalog serwowany jako strona dla pliku: najbliższy przodek o nazwie z SITE_DIRS (do 4 poziomów
    w górę, nie wyżej niż dozwolone katalogi), inaczej katalog pliku."""
    allowed = roots.allowed()
    for d in list(file.parents)[:4]:
        if not any(_within(d, r) and d != r for r in allowed):
            break
        if d.name.lower() in SITE_DIRS:
            return d
    return file.parent


# Linki podglądu wspólne dla dashboardu („▶ Odpal”) i agentów (scripts/jarvo_link.py): token → katalog strony.
LINKS_FILE = JARVO_DIR / "state" / "preview-links.json"
LINK_TTL = 7 * 86400
LINKS_MAX = 500
# ten sam plik trzyma też linki do ekranu telefonu testowego (proxy :9122); znacznik zamiast katalogu, krótszy termin
SCREEN_ROOT = Path("@android-ekran")
SCREEN_TTL = 12 * 3600


def links_load(path: Path) -> dict:
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
        return data if isinstance(data, dict) else {}
    except (OSError, ValueError):
        return {}


def link_for(path: Path, root: Path, now: float, ttl: float = LINK_TTL) -> str:
    """Token dla katalogu strony (ten sam, póki ważny jeszcze co najmniej pół terminu). Zapis pod blokadą
    (przenosne.zamek: fcntl albo msvcrt), bo dashboard i agenci dopisują do tego samego pliku; katalog zapisany z „/”."""
    import secrets

    path.parent.mkdir(parents=True, exist_ok=True)
    with przenosne.zamek(path.with_suffix(".lock")):
        data = {t: v for t, v in links_load(path).items()
                if isinstance(v, dict) and float(v.get("exp", 0)) > now}
        for tok, v in data.items():
            if v.get("root") == root.as_posix() and float(v["exp"]) - now > ttl / 2:
                return tok
        tok = secrets.token_urlsafe(18)
        data[tok] = {"root": root.as_posix(), "exp": now + ttl}
        if len(data) > LINKS_MAX:   # najstarsze wypadają
            data = dict(sorted(data.items(), key=lambda kv: kv[1]["exp"])[-LINKS_MAX:])
        tmp = path.with_suffix(".tmp")
        tmp.write_text(json.dumps(data), encoding="utf-8")
        przenosne.zastap(tmp, path)          # serwer podglądu czyta ten plik przy każdym żądaniu
    return tok


def link_root(path: Path, token: str, now: float) -> Path | None:
    v = links_load(path).get(token) if token else None
    if not isinstance(v, dict) or float(v.get("exp", 0)) <= now:
        return None
    return Path(v["root"])


def site_file(root: Path, rel: str, roots: Roots) -> Path | None:
    """Plik strony pod `root` dla ścieżki z adresu (katalog → index.html). Bez plików ukrytych,
    bez wyjścia poza `root` i poza dozwolone katalogi (także przez symlinki)."""
    parts = [p for p in rel.split("/") if p]
    if any(p.startswith(".") or "\x00" in p or "\\" in p for p in parts):
        return None
    try:
        p = root.joinpath(*parts).resolve(strict=True)
        if p.is_dir():
            p = (p / "index.html").resolve(strict=True)
    except (OSError, RuntimeError):
        return None
    if not _within(p, root.resolve()) or not p.is_file():
        return None
    return p if safe_path(str(p), roots) else None


# Typy plików serwera podglądu (docs/NATYWNIE.md W10): jawna mapa, bo mimetypes na Windows czyta rejestr, a tam
# program właściciela potrafi przypisać .js „text/plain” (moduły ES wtedy nie ruszają) albo .svg nic. Reszta:
# mimetypes, na końcu application/octet-stream.
TYPY_MIME = {
    ".html": "text/html", ".htm": "text/html", ".js": "text/javascript", ".mjs": "text/javascript",
    ".css": "text/css", ".json": "application/json", ".map": "application/json", ".txt": "text/plain",
    ".md": "text/markdown", ".csv": "text/csv", ".xml": "application/xml", ".svg": "image/svg+xml",
    ".png": "image/png", ".jpg": "image/jpeg", ".jpeg": "image/jpeg", ".gif": "image/gif", ".webp": "image/webp",
    ".avif": "image/avif", ".ico": "image/x-icon", ".bmp": "image/bmp", ".woff": "font/woff", ".woff2": "font/woff2",
    ".ttf": "font/ttf", ".otf": "font/otf", ".mp4": "video/mp4", ".webm": "video/webm", ".mov": "video/quicktime",
    ".mp3": "audio/mpeg", ".wav": "audio/wav", ".ogg": "audio/ogg", ".oga": "audio/ogg", ".m4a": "audio/mp4",
    ".aac": "audio/aac", ".flac": "audio/flac", ".opus": "audio/opus", ".pdf": "application/pdf",
    ".wasm": "application/wasm", ".glb": "model/gltf-binary", ".gltf": "model/gltf+json", ".zip": "application/zip",
}
TEKSTOWE = ("application/javascript", "application/json", "application/xml", "image/svg+xml", "model/gltf+json")


def typ_pliku(nazwa: str) -> str:
    """Content-Type pliku strony: z TYPY_MIME, potem mimetypes; tekst z `; charset=utf-8`."""
    import mimetypes

    typ = TYPY_MIME.get(Path(nazwa).suffix.lower()) or mimetypes.guess_type(nazwa)[0] or "application/octet-stream"
    return f"{typ}; charset=utf-8" if typ.startswith("text/") or typ in TEKSTOWE else typ


def polecenie_folderu(plik: Path | str, *, system: str | None = None, env: dict | None = None,
                      which=None) -> list[str] | str | None:
    """„Pokaż w folderze” natywnie (docs/NATYWNIE.md W13), wołane z procesu dashboardu: Windows `explorer.exe
    /select,"<plik>"` (napis linii poleceń: Eksplorator sam dzieli argumenty, a ścieżka Windows nie ma cudzysłowu),
    macOS `open -R <plik>` (Finder z zaznaczonym plikiem), Linux `xdg-open <katalog>` tylko na pulpicie (DISPLAY albo
    WAYLAND_DISPLAY). None = tu się nie da (serwer bez pulpitu, brak programu, znak, którego nie przekażemy)."""
    import shutil

    system = sys.platform if system is None else system
    env = os.environ if env is None else env
    which = which or shutil.which
    s = str(plik)
    if not s or any(c in s for c in '"\r\n\x00'):
        return None
    if system.startswith("win"):
        explorer = str(env.get("SystemRoot") or env.get("SYSTEMROOT") or r"C:\Windows").rstrip("\\/") + r"\explorer.exe"
        sciezka = s.replace("/", "\\")
        return f'"{explorer}" /select,"{sciezka}"'
    if system == "darwin":
        return ["/usr/bin/open", "-R", s]
    if not (env.get("DISPLAY") or env.get("WAYLAND_DISPLAY")):
        return None
    xdg = which("xdg-open")
    return [xdg, str(Path(s).parent)] if xdg else None


