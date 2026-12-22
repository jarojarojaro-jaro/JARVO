#!/usr/bin/env python3
"""Film z pracy na ekranie Komputera Jarva: krótkie segmenty tylko z kroków, które działają, i film z szybkimi cięciami.

    nagraj.py start "<opis kroku>"     # nagrywa jeden krok (najwyżej MAKS_SEGMENT s); poprzedni segment zamyka
    nagraj.py stop                     # koniec kroku: segment udany (chyba że strażnik już zamknął go jako nieudany)
    nagraj.py stop --nieudany          # koniec kroku, który nie wyszedł: segment nie trafi do filmu
    nagraj.py film [--wyjscie P.mp4]   # film.mp4 tylko z udanych segmentów, każdy przyspieszony do MAKS_UJECIE s
    nagraj.py stan                     # segmenty i ich stan (JSON)
    nagraj.py wyczysc [--z-filmem]     # po wysłaniu filmu: usuwa robocze nagrania (i film z --z-filmem)

Wszystkie polecenia przyjmują `--katalog` (domyślnie `out/nagranie` w bieżącym katalogu) i piszą JSON na stdout;
błąd to `{"ok": false, "blad": …}` i kod wyjścia 1.

Nagrywa tylko ekran, na którym jest okno Komputera Jarva (`jarvo komputer okno on`): na Linuksie pulpit X11 z ustawienia
`ekran` Komputera (`<stan>/komputer/ustawienia.json`, DISPLAY i XAUTHORITY z terminala właściciela), inaczej DISPLAY
procesu; na macOS ekran 0 (avfoundation), na Windows pulpit (gdigrab). Komputer w tle (headless) albo wstrzymany:
odmowa, bo nagranie pokazałoby pulpit bez przeglądarki. ffmpeg z PATH floty (pełny ffmpeg z manifestu narzędzi),
z `nice -n 15` i `-threads 2`.

Każdy segment ma twardy limit ffmpeg `-t MAKS_SEGMENT`, więc kończy się sam, nawet gdy nikt nie wywoła `stop`.
Strażnik segmentu (ten skrypt w tle, polecenie `_pilnuj`) czyta dziennik Komputera (`<dane>/jarvo/komputer/
dziennik.jsonl`) i zamyka segment wcześniej:
- jako nieudany przy odmowie, kroku właściciela albo wstrzymaniu (`decyzja` odmowa, czlowiek, wstrzymane; pauza,
  przejęcie) i przy pauzie Komputera (plik `<dane>/jarvo/komputer/pauza`); nagranie nieudanego segmentu kasuje,
- jako nieudany, gdy przez CISZA s od startu w Komputerze nie było żadnego kroku (praca gdzie indziej, np. telefon),
- jako udany, gdy po krokach Komputer milczy CISZA s (krok skończony, a agent jeszcze nie wywołał `stop`); do filmu
  idzie wtedy tylko czas do ostatniego kroku plus ZAPAS_PO_KROKU s.
"""

import os as _os, sys as _sys
from pathlib import Path as _Path
_tu = _Path(__file__).resolve()
_app = _os.environ.get("JARVO_REPO")
if _tu.parts[-7:] == ('profiles', 'jarvo', 'skills', 'ekran', 'praca-na-ekranie', 'scripts', 'nagraj.py') and (_tu.parents[6] / "jarvo" / "__init__.py").is_file():
    _app = str(_tu.parents[6])
if _app and _app not in _sys.path:
    _sys.path.append(_app)

from jarvo.jarvo_rdzen.profiles_nagraj import (MAKS_SEGMENT, CISZA, MAKS_SEGMENTOW, MAKS_UJECIE,  # noqa: F401
                                               ZAPAS_PO_KROKU, KLATKI, CO_ILE, MARTWY, CZAS_ZAMKNIECIA,
                                               FILM_SZER, FILM_WYS, FILM_KLATKI, NIEUDANE, PRZEJECIE, WINDOWS,
                                               MACOS, PLIK_STANU, PLIK_FILMU, Blad, korzen, dane_komputera,
                                               ustawienia_komputera, wejscie_ekranu, polecenie_ffmpeg, wczytaj,
                                               zapisz, zakoncz_segment, odswiez, zatrzymaj, start, stop,
                                               czytaj_dziennik, pilnuj, polecenie_filmu, film, stan_nagrania,
                                               wyczysc, main)

if __name__ == "__main__":
    _sys.exit(main())
