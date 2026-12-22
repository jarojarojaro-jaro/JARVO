#!/usr/bin/env python3
"""Test instalacji natywnej na żywo: pełna macierz CI (.github/workflows/natywnie.yml) i próba ręczna na komputerze
z instalacją natywną (docs/NATYWNIE.md: T08, T14, T18, etapy E3, E4 i E13, (l) „Kiedy całość jest gotowa”).

Instalację robi workflow dokładnie poleceniem z README (bootstrap z commitu pod testem, JARVO_REF = SHA); ten
skrypt sprawdza ją z zewnątrz, tak jak właściciel: przez polecenie `jarvo`, panel w przeglądarce i API bramy.
Działa na samej bibliotece standardowej (dowolny Python 3.11+); układ katalogów i środowisko procesów Jarva bierze
z pakietu jarvo/ tego repo, YAML profili testowych pisze Pythonem Hermesa z instalacji.

Podpolecenia (każde dopisuje punkty do <artefakty>/raport.json; kod 1 = któryś punkt nie przeszedł):

  migawka --wyjscie PLIK   stan komputera poza katalogiem Jarva, tylko odczyt: nazwy plików i katalogów w katalogu
                           domowym i katalogach aplikacji (do ustalonej głębokości), treść plików startowych powłoki,
                           LaunchAgentów i jednostek systemd, odciski katalogów cache, których Jarvo nie może ruszać
                           (uv, npm, pip, Hugging Face, Playwright, ~/.hermes), Windows: zmienne użytkownika
                           (HKCU\\Environment; PATH wprost, reszta jako skrót, sekrety tylko „jest”), Run, RunOnce,
                           wpis w „Aplikacje”; zadania Harmonogramu, LaunchAgenty i jednostki systemd z „jarvo” albo
                           „hermes” w nazwie; korzeń Jarva
  roznica PRZED PO         różnica dwóch migawek; pusta poza wyjątkami (WYJATKI: szum systemu i runnera z powodem,
                           --wyjatek "WZÓR[=kiedy]|POWÓD"), inaczej kod 1; wynik w <artefakty>/roznica.json
  sprawdz                  po instalacji: `jarvo doctor --json` (zielony poza --dopusc), `jarvo status --json`
                           (serwis, który nie działa, to błąd; potem `jarvo up`, żeby sprawdzić resztę), panel (/,
                           /api/status z hermes_home = <dane>, /jarvo przy wtyczce HQ), flota z fleet.yaml;
                           bez --tylko-odczyt także: atrapa modelu (jarvo skrypt atrapa_modelu, port od
                           systemu), profile testowe, `jarvo chat -q` (odpowiedź), /v1/runs bramy (odpowiedź, prośba
                           o zgodę wtyczki jarvo-zgody, zgoda „raz”, odmowa) i karta kanbana dla specjalisty
                           (pracownik bramy na atrapie woła kanban_complete); na końcu profile testowe znikają
  drugi-przebieg LOG       log drugiego przebiegu polecenia instalacji: „Zmiany w tym przebiegu: brak.”, nic nie
                           pobrane ponownie, „Gotowe”
  prawdziwy-model          (opcjonalnie) jedna tura z prawdziwym modelem przez OpenRouter; klucz tylko
                           z JARVO_TEST_OPENROUTER_KEY, nigdy na ekranie ani w artefaktach; bez klucza: pominięte
  zbierz-logi              logi nadzorcy, usług, Hermesa i pracowników kanbana oraz pliki stanu do artefaktów (przed
                           odinstalowaniem); znane sekrety z plików .env zamaskowane (ich obecność to błąd), skróty
                           sekretów (sha256, nie wartości) obok katalogu artefaktów dla skanu
  odinstaluj               `jarvo uninstall --all --yes`; potem procesy Jarva, porty, korzeń i polecenie jarvo znikają
  skan KATALOG             sekrety w artefaktach przed wysyłką: wzorce kluczy i tokenów, skróty znanych sekretów,
                           wartości zmiennych z --z-otoczenia; plik z trafieniem znika (zostaje opis bez sekretu),
                           kod 1; `gotowe=tak` w $GITHUB_OUTPUT dopiero po przejrzeniu całego katalogu
  podsumowanie             tabela punktów, doctor, różnica migawek i skan w $GITHUB_STEP_SUMMARY (albo na ekranie)

Zasady: porty tylko na 127.0.0.1 (atrapa na porcie od systemu, brama i panel z instalacji); żadnych sekretów na
ekranie (każdy cytowany fragment wyjścia przechodzi przez `bez_sekretow`); profile testowe `test-e2e-*` tworzy
i usuwa sam test (bez aliasów w ~/.local/bin); polecenia Hermesa zawsze z `-p default` w środowisku Jarva.
Zrzuty panelu (obszar e6) kładzie się do <artefakty>/zrzuty: skan pomija pliki binarne, wysyłka bierze cały katalog.

    python -X utf8 -B tests/live/natywnie_e2e.py migawka --wyjscie przed.json
    python -X utf8 -B tests/live/natywnie_e2e.py sprawdz --dopusc "wolne miejsce=uwaga:mały dysk runnera"
    python -X utf8 -B tests/live/natywnie_e2e.py sprawdz --tylko-odczyt     # na działającej instalacji właściciela
"""
from __future__ import annotations

import argparse
import contextlib
import fnmatch
import hashlib
import importlib.util
import json
import os
import re
import secrets
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
from dataclasses import dataclass
from pathlib import Path
from typing import Any, Callable, Iterable

REPO = Path(__file__).resolve().parents[2]
if str(REPO) not in sys.path:
    sys.path.insert(0, str(REPO))
import natywnie_wspolne as nw  # noqa: E402

WINDOWS = os.name == "nt"
MACOS = sys.platform == "darwin"
LINUX = sys.platform.startswith("linux")
NO_WINDOW = getattr(subprocess, "CREATE_NO_WINDOW", 0)

PROFIL_CZAT = "test-e2e-czat"          # rozmowa i zgody (wtyczka jarvo-zgody, tryb „pytaj”)
PROFIL_SPEC = "test-e2e-spec"          # specjalista: pracownik kanbana na atrapie
PROFIL_PRZEGL = "test-e2e-przegl"      # agent z przeglądarką: zgody jak we flocie (smart, bez człowieka: deny)
MODEL_PRZEGL = "atrapa-przegl"         # po tej nazwie modelu atrapa każe pracownikowi karty użyć browser_exec
KOD_PRZEGL = "print(6 * 7)"            # kod browser_exec z testu: wynik 42 bez otwierania strony
PROFIL_OR = "test-e2e-or"              # prawdziwy model przez OpenRouter (opcjonalny krok)
WTYCZKA_ZGOD = "jarvo-zgody"
PORT_API = 8642                        # API bramy Hermesa (H05); inny: API_SERVER_PORT
STATUSY_KONCOWE = {"completed", "failed", "cancelled", "interrupted"}
ZMIANY_BRAK = "Zmiany w tym przebiegu: brak"
BEZ_CZLOWIEKA = re.compile(r"runs without a user present")
