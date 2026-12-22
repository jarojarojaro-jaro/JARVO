"""Katalogi Jarva dla rutyn i raportów (docs/NATYWNIE.md H06, F01): ścieżki z HERMES_HOME i zmiennych JARVO_*_DIR.

Cron Hermesa uruchamia skrypt rutyny z HERMES_HOME profilu (`<dane>/profiles/jarvo`), więc `<dane>` leży dwa katalogi
wyżej; JARVO_DATA_DIR to `<dane>/jarvo` (jarvo/srodowisko.py, HQ). Zmienne JARVO_*_DIR wygrywają. Bez HERMES_HOME
i bez zmiennych: domyślny katalog instalacji natywnej.

Moduł pomocniczy (nazwa z „_”): build.py nie liczy go jako skryptu agenta. Skrypty importują go po dopisaniu swojego
katalogu do sys.path (cron i tak zaczyna od katalogu skryptu, testy ładują skrypt po ścieżce).

`sesje_zwyklej_rozmowy`: sesje Hermesa zwykłych rozmów panelu (docs/HQ.md „Zwykła rozmowa”), których brief i przegląd
tygodnia nie czytają jako źródła.

Re-eksport z modułu natywnego jarvo_rdzen; logika: rust/jarvo-narzedzia/src/profiles__sciezki.rs, wiązanie z Pythonem:
rust/jarvo-py/src/profiles__sciezki.rs, budowa modułu: rust/README.md.
"""
import os as _os, sys as _sys
from pathlib import Path as _Path
_tu = _Path(__file__).resolve()
_app = _os.environ.get("JARVO_REPO")
if _tu.parts[-4:] == ('profiles', 'jarvo', 'scripts', '_sciezki.py') and (_tu.parents[3] / "jarvo" / "__init__.py").is_file():
    _app = str(_tu.parents[3])
if _app and _app not in _sys.path:
    _sys.path.append(_app)

from jarvo.jarvo_rdzen.profiles__sciezki import (build, dane, hermes, jarvo, misje, sesje_zwyklej_rozmowy,  # noqa: F401
                                                 skarbiec, stan)
