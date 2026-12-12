"""Wiersze budzenia kanbana w sesji członka wątku (docs/HQ.md „Rozmowy”): Hermes po zmianie karty utworzonej
w sesji api_server zaczyna turę w tej sesji wiadomością użytkownika według szablonu (po angielsku w każdym języku,
`/opt/hermes/locales/en.yaml`):

    [kanban] Task {task_id} {status}.
    Title: {title}
    Assignee: @{assignee}
    Board: {board}

    Check the result or decide the next step.

czasem z `Result: {summary}` (przekazanie) albo `Review feedback: {reason}` (ocena). Oś czasu pokazuje taki wiersz
jako kartę systemową „Karta „…” · Web · zakończona · Jarvo sprawdza”; wzmianek w nim nie szukamy. Nieznany status
zostaje po angielsku z tonem `info`.

Druga obca tura systemu: **raport rutyny** (cron z `attach_to_session`, Hermes `cron/scheduler_delivery.py`
`_cron_mirror_message`) wpisany do sesji tematu jako wiadomość użytkownika `[Cron delivery: <nazwa rutyny>]\\n<tekst>`.
`rutyna` rozpoznaje go; oś pokazuje go jako wiadomość agenta z nazwą rutyny (nie dymek właściciela).
Czysty Python; testy: tests/test_budzenia.py.
"""

from __future__ import annotations

import json
import re
import sqlite3
from pathlib import Path
from typing import Any, Mapping

ZDARZENIA_BUDZENIA = (
    "completed",
    "gave_up",
    "crashed",
    "timed_out",
    "blocked",
    "review_requested",
    "changes_requested",
    "block_loop_detected",
)
OPIS_ZDARZENIA = {
    "completed": "completed",
    "gave_up": "gave up (retries exhausted)",
    "crashed": "crashed (worker exited); dispatcher will retry",
    "timed_out": "timed out; dispatcher will retry",
    "blocked": "blocked; needs attention",
    "review_requested": "handed off for review; the implementation is done",
    "changes_requested": "review requested changes (BLOCK); implementation is not approved",
    "block_loop_detected": "routed to triage after repeated blocks; orchestration attention needed",
}

WZOR = re.compile(r"^\[kanban\] Task (\S+) (.+?)\.\nTitle: (.*)\nAssignee: @(\S+)\nBoard: (\S+)", re.S)
WYNIK = re.compile(r"^Result: (.*)$", re.M)
UWAGI = re.compile(r"^Review feedback: (.*)$", re.M)
STATUSY = {
    "completed": ("zakończona", "ok"),
    "gave up (retries exhausted)": ("porzucona po próbach", "blad"),
    "crashed (worker exited); dispatcher will retry": ("pracownik padł, ponowi", "ostrzezenie"),
    "timed out; dispatcher will retry": ("przekroczony czas, ponowi", "ostrzezenie"),
    "blocked; needs attention": ("zablokowana, wymaga uwagi", "ostrzezenie"),
    "handed off for review; the implementation is done": ("oddana do oceny", "info"),
    "review requested changes (BLOCK); implementation is not approved": ("ocena: do poprawy", "ostrzezenie"),
    "routed to triage after repeated blocks; orchestration attention needed": ("do rozpisania po blokadach", "ostrzezenie"),
    "status changed": ("zmiana statusu", "info"),
}
STATUSY_EN = {
    "completed": "completed",
    "gave up (retries exhausted)": "gave up after retries",
    "crashed (worker exited); dispatcher will retry": "worker crashed, will retry",
    "timed out; dispatcher will retry": "timed out, will retry",
    "blocked; needs attention": "blocked, needs attention",
    "handed off for review; the implementation is done": "handed off for review",
    "review requested changes (BLOCK); implementation is not approved": "review: changes requested",
    "routed to triage after repeated blocks; orchestration attention needed": "routed to triage after blocks",
    "status changed": "status changed",
}


def czy_budzenie(tekst: str) -> bool:
    return bool(WZOR.match(str(tekst or "")))


def parsuj(tekst: str) -> dict | None:
    """{task_id, status, status_pl, status_en, ton, tytul, wykonawca, tablica, wynik?, uwagi?} albo None."""
    tekst = str(tekst or "")
    m = WZOR.match(tekst)
    if not m:
        return None
    task_id, status, tytul, wykonawca, tablica = m.groups()
    status_pl, ton = STATUSY.get(status, (status, "info"))
    out = {"task_id": task_id, "status": status, "status_pl": status_pl, "status_en": STATUSY_EN.get(status, status),
           "ton": ton, "tytul": tytul.strip(), "wykonawca": wykonawca, "tablica": tablica}
    w = WYNIK.search(tekst, m.end())
    if w:
        out["wynik"] = w.group(1).strip()
    u = UWAGI.search(tekst, m.end())
    if u:
        out["uwagi"] = u.group(1).strip()
    return out


RUTYNA = re.compile(r"^\[Cron delivery: ([^\]\n]{1,200})\]\n?")


def rutyna(tekst: str) -> dict | None:
    """Raport rutyny w sesji (lustro dostarczenia crona): {nazwa, tekst} albo None."""
    m = RUTYNA.match(str(tekst or ""))
    if not m:
        return None
    return {"nazwa": m.group(1).strip(), "tekst": str(tekst)[m.end():].strip()}


def _pierwsza_linia(tekst: str, limit: int = 200) -> str:
    linie = str(tekst or "").strip().splitlines()
    return linie[0][:limit] if linie else str(tekst or "")[:limit]


def formatuj_budzenie(
    task_id: str,
    zdarzenia: list[dict[str, Any]],
    *,
    title: str = "",
    assignee: str = "",
    board: str = "default",
    task_result: str = "",
) -> str:
    """Tekst budzenia zgodny z szablonem Hermesa (`gateway.kanban.wake.message`), rozpoznawany przez `parsuj()`."""
    rodzaje = {str(e.get("kind") or "") for e in zdarzenia if str(e.get("kind") or "") in OPIS_ZDARZENIA}
    status = "; ".join(OPIS_ZDARZENIA[k] for k in ZDARZENIA_BUDZENIA if k in rodzaje) or "status changed"
    wynik = ""
    uwagi = ""
    for e in zdarzenia:
        payload = e.get("payload") if isinstance(e.get("payload"), dict) else {}
        kind = str(e.get("kind") or "")
        if kind in ("completed", "review_requested"):
            podsumowanie = payload.get("summary")
            if podsumowanie:
                wynik = _pierwsza_linia(str(podsumowanie), 200)
            elif kind == "completed" and task_result:
                wynik = _pierwsza_linia(task_result, 160)
        elif kind == "changes_requested":
            powod = payload.get("reason")
            if powod:
                uwagi = " ".join(str(powod).split())[:160]
    tytul = (str(title or task_id).strip() or str(task_id))[:120]
    wykonawca = str(assignee or "").strip() or "unassigned"
    linie = [
        f"[kanban] Task {task_id} {status}.",
        f"Title: {tytul}",
        f"Assignee: @{wykonawca}",
        f"Board: {board or 'default'}",
    ]
    if wynik:
        linie.append(f"Result: {wynik}")
    if uwagi:
        linie.append(f"Review feedback: {uwagi}")
    linie += ["", "Check the result or decide the next step."]
    return "\n".join(linie)


def zbierz_budzenia(
    kanban_db: Path | str,
    kursory: Mapping[str, int] | None = None,
    *,
    board: str = "default",
) -> list[dict[str, Any]]:
    """Nowe zdarzenia budzenia kanbana dla subskrypcji `api_server` (tylko odczyt `kanban.db`).

    Dla każdej subskrypcji `platform = 'api_server'` z `delivery_mode IN ('notify+wake', 'wake')` bierze zdarzenia
    z `task_events` o `id > max(sub.last_event_id, kursory[klucz])` i `kind IN ZDARZENIA_BUDZENIA`.
    Zwraca listę `{klucz, board, task_id, chat_id, agent, kursor, tekst, zdarzenia}`.
    """
    p = Path(kanban_db)
    if not p.is_file():
        return []
    kursory = kursory or {}
    try:
        conn = sqlite3.connect(p.resolve().as_uri() + "?mode=ro", uri=True, timeout=2.0)
        conn.row_factory = sqlite3.Row
    except sqlite3.Error:
        return []
    out: list[dict[str, Any]] = []
    try:
        try:
            subs = conn.execute(
                "SELECT task_id, chat_id, thread_id, notifier_profile, delivery_mode, last_event_id "
                "FROM kanban_notify_subs "
                "WHERE LOWER(platform) = 'api_server' AND delivery_mode IN ('notify+wake', 'wake') "
                "ORDER BY created_at ASC, task_id ASC"
            ).fetchall()
        except sqlite3.OperationalError:
            return []
        if not subs:
            return []
        miejsca = ",".join("?" * len(ZDARZENIA_BUDZENIA))
        for sub in subs:
            task_id = str(sub["task_id"] or "")
            chat_id = str(sub["chat_id"] or "")
            if not task_id or not chat_id:
                continue
            klucz = f"{board}:{task_id}:{chat_id}"
            kursor_od = max(int(sub["last_event_id"] or 0), int(kursory.get(klucz) or 0))
            rows = conn.execute(
                f"SELECT id, kind, payload FROM task_events "
                f"WHERE task_id = ? AND id > ? AND kind IN ({miejsca}) ORDER BY id ASC",
                (task_id, kursor_od, *ZDARZENIA_BUDZENIA),
            ).fetchall()
            if not rows:
                continue
            zdarzenia: list[dict[str, Any]] = []
            max_id = kursor_od
            for r in rows:
                eid = int(r["id"])
                if eid > max_id:
                    max_id = eid
                surowy = r["payload"]
                payload = {}
                if surowy:
                    try:
                        d = json.loads(surowy) if isinstance(surowy, str) else surowy
                        if isinstance(d, dict):
                            payload = d
                    except ValueError:
                        payload = {}
                zdarzenia.append({"id": eid, "kind": str(r["kind"] or ""), "payload": payload})
            zad = conn.execute("SELECT title, assignee, result FROM tasks WHERE id = ?", (task_id,)).fetchone()
            tekst = formatuj_budzenie(
                task_id,
                zdarzenia,
                title=str(zad["title"] or "") if zad else "",
                assignee=str(zad["assignee"] or "") if zad else "",
                board=board,
                task_result=str(zad["result"] or "") if zad else "",
            )
            out.append({
                "klucz": klucz,
                "board": board,
                "task_id": task_id,
                "chat_id": chat_id,
                "agent": str(sub["notifier_profile"] or "").strip(),
                "kursor": max_id,
                "tekst": tekst,
                "zdarzenia": [e["kind"] for e in zdarzenia],
            })
    except sqlite3.Error:
        return []
    finally:
        conn.close()
    return out
