#!/usr/bin/env python3
"""Czyści zapisany system prompt trwających rozmów jednego profilu Hermesa, żeby następna tura zbudowała go od nowa.

27.11: rozmowa, która trwa, bierze prompt zapisany w wierszu sesji przy pierwszej turze (Hermes
agent/conversation_loop.py `_restore_or_build_system_prompt`), więc po wgraniu nowego SOUL.md działała tygodniami na
starym, aż do kompresji. Pusty prompt w wierszu = przebudowa z bieżącego SOUL.md i zapis nowego (jedno pominięcie
cache na rozmowę). Ten sam zapis robi sam Hermes przy zmianie modelu (`update_session_model`).

Uruchamia go install_fleet.py: `python -P odswiez_prompt.py <profil>/state.db`. Wypisuje JSON {"rozmowy": n}.
Trwająca rozmowa to wiersz bez `ended_at` albo zamknięty z powodu, po którym brama ją wznawia (WZNAWIANE, np.
sprzątanie po restarcie bramy). Baza istnieje (nie zakłada nowej). Zapis prosto w SQLite: wiersz bez odcisku promptu
Hermes traktuje jak rozmowę bez zapisanego promptu, a osierocone treści w `system_prompts` sprząta przy swoim zapisie.
"""
from __future__ import annotations

import contextlib
import json
import sqlite3
import sys
from pathlib import Path


# powody zamknięcia, po których brama wznawia rozmowę (Hermes: persistence/sqlite/_state/common.py)
WZNAWIANE = ("agent_close", "ws_orphan_reap", "superseded_by_resume", "startup_orphan_reap")


def odswiez(baza: Path) -> int:
    """Liczba rozmów, którym wyczyszczono zapisany prompt (tylko te, które go miały)."""
    if not baza.is_file():
        raise FileNotFoundError(baza)
    znaki = ", ".join("?" for _ in WZNAWIANE)
    with contextlib.closing(sqlite3.connect(baza, timeout=30)) as db, db:
        return db.execute(
            "UPDATE sessions SET system_prompt_hash = NULL, system_prompt = NULL "
            "WHERE (ended_at IS NULL OR end_reason IN (" + znaki + ")) "
            "AND (system_prompt_hash IS NOT NULL OR system_prompt IS NOT NULL)", WZNAWIANE).rowcount


def main(argv: list[str] | None = None) -> int:
    argv = sys.argv[1:] if argv is None else argv
    if len(argv) != 1:
        print("użycie: odswiez_prompt.py <state.db>", file=sys.stderr)
        return 2
    print(json.dumps({"rozmowy": odswiez(Path(argv[0]))}))
    return 0


if __name__ == "__main__":
    sys.exit(main())
