"""Rozmowa próbna po stronie agenta (docs/HQ.md „Rozmowa próbna”, hq/plugin/proba.py): kto pracuje w próbie i czego nie
wolno mu zostawić.

Sesja panelu ma próbę w id (`jarvo_wp_…`). Sesja po kompresji i podagent mają własne id, więc zapamiętujemy je
w procesie od rodzica (`on_session_switch`, `initialize`, hak `subagent_start`), a po restarcie bramy poznajemy po wątku
z rozmowy.db. Pracownika karty poznajemy po sesji, w której karta powstała. Moduł nie otwiera żadnego pliku: potrzebne
powiązania dostaje od wtyczki.
"""
from __future__ import annotations

import collections
import re
import threading
from typing import Any, Callable, Dict, Optional

# kartę kanbana wolno założyć: znika razem z próbą
ZAPISY_PROBY = frozenset({"memory", "wiedza_zapisz", "wiedza_orzeczenie", "cronjob_manage", "skill_manage"})
# narzędzia, które zmieniają kartę albo jej powiązania, i pola z numerem karty
KARTY = {n: ("task_id",) for n in (
    "kanban_complete", "kanban_block", "kanban_unblock", "kanban_schedule", "kanban_request_review",
    "kanban_request_changes", "kanban_heartbeat", "kanban_comment", "kanban_attach", "kanban_attach_url")}
KARTY.update(kanban_create=("parents",), kanban_link=("parent_id", "child_id"))
ODMOWA_PROBY = ("To rozmowa próbna (test): trwały zapis jest celowo wyłączony i nic nie zapisano. Nie twierdź, że zapisano "
                "dane, i nie szukaj innej drogi zapisu. / Trial conversation: permanent writes are turned off on purpose "
                "and nothing was saved. Do not claim a save succeeded and do not look for another way to save.")
ODMOWA_KARTY = ("To rozmowa próbna: możesz zakładać własne karty i zmieniać tylko karty z tej próby. Prawdziwych zadań nie "
                "zmieniaj ani nie łącz z próbą. / Trial conversation: create your own cards and change only cards from "
                "this trial. Do not change real tasks or link them to the trial.")
MAKS_SESJI = 4096
_WATEK = re.compile(r"jarvo_(wp_[0-9a-f]{21})_")
_ZNANE: "collections.OrderedDict[str, str]" = collections.OrderedDict()      # sesja → wątek próby
_BLOKADA = threading.Lock()


def zapamietaj(sid: str, watek: str) -> str:
    with _BLOKADA:
        _ZNANE[sid] = watek
        _ZNANE.move_to_end(sid)
        if len(_ZNANE) > MAKS_SESJI:
            _ZNANE.popitem(last=False)
    return watek


def watek_proby(sid: Any, *, rodzic: Any = "", karta_sesja: Any = "",
                watek_sesji: Optional[Callable[[str], Optional[str]]] = None) -> str:
    """Id wątku próby (`wp_…`), do której należy sesja, albo "". `rodzic`: sesja nadrzędna (kompresja, podagent);
    `karta_sesja`: `tasks.session_id` karty, którą sesja wykonuje; `watek_sesji`: id wątku panelu dla id sesji
    (rozmowy.db) albo None. Raz poznana sesja zostaje próbna do końca procesu, także gdy rozmowy już nie ma."""
    wlasna = str(sid or "")
    for s in (wlasna, str(rodzic or ""), str(karta_sesja or "")):
        if not s:
            continue
        m = _WATEK.match(s)
        watek = m[1] if m else _ZNANE.get(s) or (watek_sesji(s) if watek_sesji is not None else "") or ""
        if watek.startswith("wp_"):
            return zapamietaj(wlasna, watek) if wlasna else watek
    return ""


def start_podagenta(parent_session_id: str = "", child_session_id: str = "", **_: Any) -> None:
    """Hak `subagent_start`: podagent próby też jest próbą."""
    if child_session_id:
        watek_proby(child_session_id, rodzic=parent_session_id)


def odmowa(tool_name: str, args: Optional[Dict[str, Any]], watek: str, watek_karty: Callable[[str, str], str]) -> str:
    """Powód odmowy narzędzia w próbie `watek` albo "". `watek_karty(task_id, board)`: wątek próby, z której powstała
    karta, albo "" dla karty prawdziwej, cudzej i nieznanej. Bez numeru karty Hermes bierze kartę pracownika, a ta
    należy do próby."""
    if tool_name in ZAPISY_PROBY:
        return ODMOWA_PROBY
    args = args if isinstance(args, dict) else {}
    for pole in KARTY.get(tool_name, ()):
        numery = args.get(pole)
        for numer in numery if isinstance(numery, (list, tuple)) else [numery]:
            if numer and watek_karty(str(numer).strip(), str(args.get("board") or "")) != watek:
                return ODMOWA_KARTY
    return ""
