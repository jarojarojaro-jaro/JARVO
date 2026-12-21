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
import os as _os, sys as _sys
from pathlib import Path as _Path
_tu = _Path(__file__).resolve()
_app = _os.environ.get("JARVO_REPO")
if _tu.parts[-2:] == ('scripts', 'odswiez_prompt.py') and (_tu.parents[1] / "jarvo").is_dir():
    _app = str(_tu.parents[1])
if _app and _app not in _sys.path:
    _sys.path.append(_app)

from jarvo.jarvo_rdzen.scripts_odswiez_prompt import WZNAWIANE, main, odswiez  # noqa: E402,F401

if __name__ == "__main__":
    _sys.exit(main())
