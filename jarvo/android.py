"""Telefon testowy Twórcy aplikacji: `jarvo android status|on|off|ekran` (docs/NATYWNIE.md: N12, U04, U05, E13, F08).

Telefonem testowym jest telefon właściciela z debugowaniem USB albo bezprzewodowym (Android 11+) albo emulator
z Android Studio, przez adb z Android SDK Platform-Tools r37.0.3 (vendor/natywne.yaml, `kiedy: przy-uzyciu`). Ekran
pokazuje scrcpy 5.1 w osobnym oknie na tym komputerze.

  jarvo android on [--akceptuje-licencje] [--wifi ADRES:PORT] [--paruj ADRES:PORT [--kod KOD]] [--urzadzenie SERIAL]
                   [--telefon-testowy | --telefon-prywatny]
        platform-tools przy pierwszym użyciu (licencja Google: akceptacja właściciela przed pierwszym pobraniem,
        zapamiętana w <stan>/android.json), serwer adb z ADB_MDNS=0 (bez szukania telefonów w sieci lokalnej),
        parowanie i połączenie przez Wi-Fi na adres podany wprost, wybór urządzenia. Flota (urzadzenie.py) bierze adb
        z <stan>/narzedzia.json, a stan i numer urządzenia z <stan>/android.json. --telefon-testowy: to urządzenie
        jest do testów (wolno czyścić dane testowanej aplikacji), --telefon-prywatny cofa to oznaczenie
  jarvo android ekran [--urzadzenie SERIAL] [--bez-dzwieku] [--rozmiar PIKSELE]
        okno scrcpy z ekranem telefonu (scrcpy przy pierwszym użyciu, ten sam adb co flota); zamknięcie okna
        kończy podgląd, a `jarvo android off` zamyka je razem z serwerem adb
  jarvo android off [--zostaw-adb]
        flota przestaje używać telefonu: zaległe przywrócenia ustawień z przerwanego testu, znacznik w
        <stan>/android.json, rozłączenie Wi-Fi, zatrzymanie serwera adb
  jarvo android status [--json]
        adb, licencja, stan, urządzenia (serwera adb nie uruchamia, gdy telefon jest wyłączony), scrcpy, podgląd w HQ,
        zaległe przywrócenia ustawień telefonu

`on` i `ekran` (i akceptację licencji Google) robi tylko właściciel w swoim terminalu: wywołane przez proces Jarva
(agent z terminalem, rutyna, karta kanbana; znaczniki jak w jarvo/srodowisko.py) kończą się odmową. `off` i `status` może
każdy. Testy wrogie Twórcy aplikacji zmieniają na chwilę ustawienia telefonu i przywracają je z dziennika przywróceń
(`<stan>/android-przywroc.json`, profiles/jarvo-mobile/scripts/urzadzenie.py); czego test nie zdążył przywrócić,
przywraca `on` i `off` (tym samym kodem urzadzenie.py z aktywnej wersji Jarva).

Integracja z jarvo/cli.py jak jarvo/wiedza_cli.py: `dodaj_polecenia(sub)` dopisuje polecenie `android`,
`sprawdzenia(u, ot)` daje wyniki dla `jarvo doctor` (telefon nie jest wymagany: brak platform-tools to „ok” z opisem).
Moduł działa też sam: `python -I -X utf8 jarvo/android.py status`. Wyjście adb idzie do pliku, nie do potoku: serwer
adb, który polecenie uruchamia w tle, dziedziczy uchwyty, więc potok nie dostałby końca (Windows). Log serwera adb idzie do `<logi>/adb.log` (ANDROID_ADB_LOG_PATH), a nie do katalogu tymczasowego
systemu. Na macOS i Linuksie serwer adb Jarva ma katalog domowy `<stan>/adb-dom` (adb bierze klucz z HOME), więc jego
klucz i plik sparowanych telefonów leżą w katalogu Jarva, a klucz adb właściciela (~/.android/adbkey z katalogu konta,
gdy jest) dostaje przez ADB_VENDOR_KEYS: telefon, który go zna, nie pyta o zgodę jeszcze raz. Na Windows adb bierze
klucz zawsze z profilu konta (SHGetFolderPath, nie USERPROFILE ani HOME): pliki, które tam założy (adbkey, adbkey.pub,
adb_known_hosts.pb), trafiają do dziennika zmian hosta PRZED poleceniem adb (D08), z sumą „oczekuje” do chwili, gdy adb
je zapisze, więc `jarvo uninstall` je usunie.
"""
from __future__ import annotations

import argparse  # noqa: F401
import contextlib  # noqa: F401
import hashlib  # noqa: F401
import importlib.util  # noqa: F401
import json  # noqa: F401
import os
import re  # noqa: F401
import subprocess  # noqa: F401
import sys
import tempfile  # noqa: F401
import time  # noqa: F401
from datetime import datetime  # noqa: F401
from pathlib import Path  # noqa: F401

if __package__ in (None, ""):                         # `python jarvo/android.py`: pakiet jarvo z katalogu wyżej
    sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

from jarvo import przenosne, przy_uzyciu, sciezki, srodowisko  # noqa: E402, F401
from jarvo.sciezki import WINDOWS, Uklad  # noqa: E402, F401
from jarvo.srodowisko import proces_floty  # noqa: E402, F401
from jarvo.jarvo_rdzen.android import (ADRES, CO_ZMIENIAJA, CZAS_ADB, JAK_PODLACZYC, KLUCZE_ADB, KOD,  # noqa: E402, F401
                                       LICENCJA_URL, OCZEKUJE, PLATFORM_TOOLS, PODGLAD_HQ, PRZYWROCENIA,
                                       RADY, SCRCPY, SERIAL, STAN, STANY, ZNANE_HOSTY, _android_wersja,
                                       _bez_instalacji, _katalogi_adb, _odmowa_floty, _opis_urzadzenia, _sha,
                                       _teraz, _urzadzenie_floty, _w_korzeniu, _wynik, _zapewnij_adb, adb,
                                       dokoncz_slady, dodaj_polecenia, dom_adb, env_adb, katalog_adb,
                                       katalog_klucza, klucz_wlasciciela, lista_urzadzen, main, opis_stanu,
                                       plik_logu_adb, polecenie_ekran, polecenie_off, polecenie_on,
                                       polecenie_status, przywroc_zalegle, sprawdzenia, stan_androida,
                                       slady_po, slady_przed, scrcpy, tekst_licencji, uruchom_adb, uruchom_okno,
                                       urzadzenia, wersja_adb, wybierz, zalegle_przywrocenia, zapisz_stan,
                                       zgoda_na_licencje)

if __name__ == "__main__":
    sys.exit(main())
