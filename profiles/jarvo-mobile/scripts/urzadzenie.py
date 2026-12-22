#!/usr/bin/env python3
"""Telefon testowy z Androidem przez adb (warstwa 2 bramki aplikacji): instalacja, zrzuty, logi i testy wrogie na
prawdziwym systemie Android (telefon właściciela przez USB albo Wi-Fi albo emulator z Android Studio).

    urzadzenie.py status [--json]                        # czy jest urządzenie, wersja Androida, ekran
    urzadzenie.py zainstaluj <plik.apk>
    urzadzenie.py otworz <pakiet | exp://…>               # aplikacja albo podgląd w Expo Go
    urzadzenie.py zrzut <plik.png>
    urzadzenie.py logi [--pakiet p] [--linie 200]
    urzadzenie.py wrogie <pakiet | exp://…> <outdir> [--tylko duza-czcionka,ciemny,…]
    urzadzenie.py przywroc                                # ustawienia zostawione przez przerwany test

Urządzenie i adb:
- telefon włącza właściciel poleceniem `jarvo android on` (jarvo/android.py: platform-tools przy pierwszym użyciu po
  akceptacji licencji Google). adb z `<stan>/narzedzia.json` (wpis platform-tools; na Linuksie arm64 adb z systemu),
  stan i urządzenie z `<stan>/android.json`; bez wybranego urządzenia bierzemy jedyne gotowe z `adb devices`.
  `jarvo android off` = flota nie używa telefonu (kod 3). Serwer adb startuje z wyjściem do pliku (proces w tle
  dziedziczy uchwyty, potok by nie dostał końca), z ADB_MDNS=0, z logiem serwera w logach Jarva
  (ANDROID_ADB_LOG_PATH z android.json), a na macOS i Linuksie z katalogiem domowym adb w `<stan>/adb-dom` (klucz
  adb Jarva nie trafia do katalogu domowego właściciela) i kluczem adb właściciela w ADB_VENDOR_KEYS (telefon, który
  go zna, nie pyta o zgodę jeszcze raz). `JARVO_ADB` i `JARVO_ANDROID_ADB` z otoczenia wygrywają.

Testy wrogie (każdy: ustawienie → uruchomienie → zrzut → awarie z bufora `crash` i błędy ReactNativeJS → przywrócenie
ustawień): start, duza-czcionka (font_scale 2.0), maly-ekran (720×1280, 320 dpi), ciemny, offline (tryb samolotowy,
Wi-Fi i dane wyłączone; `not_run`, gdy urządzenie nie umie odciąć sieci albo adb idzie do telefonu przez Wi-Fi),
uprawnienia (odebrane wszystkie przyznane, potem oddane), wstecz (dwa razy), smierc-procesu (aplikacja w tle zabita
i przywrócona), swieza-instalacja (dane wyczyszczone; nie dla Expo Go). Wynik: <outdir>/wrogie.json + zrzuty.

Urządzeniem floty bywa prywatny telefon właściciela, więc test zostawia go takim, jakim był:
- przed każdą zmianą ustawienia skrypt odczytuje obecną wartość i zapisuje ją w dzienniku przywróceń na dysku
  (`<stan>/android-przywroc.json`), po teście
  przywraca ją i sprawdza odczytem, także po błędzie adb, przekroczeniu czasu i Ctrl+C. Czego nie przywrócił (telefon
  odłączony w trakcie), przywraca następne polecenie tego skryptu, `urzadzenie.py przywroc` albo `jarvo android off`;
  `wrogie` nie rusza, dopóki takie zaległości są. Dziennik zna tylko ustawienia z listy (USTAWIENIA), a polecenia
  przywrócenia składa kod, nie plik,
- wartości, której nie da się odczytać, na telefonie nie zmienia (test `not_run`); na urządzeniu jednorazowym (emulator
  albo telefon testowy) wraca wtedy do domyślnej,
- nieodwracalne kroki (`pm clear` w swieza-instalacja) tylko na urządzeniu jednorazowym albo na telefonie, który
  właściciel oznaczył jako testowy (`jarvo android on --telefon-testowy`),
- bez śladów: zrzut hierarchii widoku w /data/local/tmp (usuwany od razu), bufor logów bez `logcat -c` (czytany od
  chwili startu testu i tylko dla testowanej aplikacji; na urządzeniu jednorazowym `logcat -c` jak dotąd).
Kody: 0 dobrze, 1 któryś test ma status `blad`, 3 nie ma urządzenia, 4 na telefonie zostały ustawienia zmienione przez
test (lista na stderr i w wrogie.json, `telefon_zmieniony`: powiedz o tym właścicielowi).
"""

from __future__ import annotations

import os as _os, sys as _sys
from pathlib import Path as _Path

_tu = _Path(__file__).resolve()
_app = _os.environ.get("JARVO_REPO")
if _tu.parts[-4:] == ('profiles', 'jarvo-mobile', 'scripts', 'urzadzenie.py') and (_tu.parents[3] / "jarvo" / "__init__.py").is_file():
    _app = str(_tu.parents[3])
if _app and _app not in _sys.path:
    _sys.path.append(_app)

from jarvo.jarvo_rdzen.profiles_urzadzenie import (  # noqa: E402, F401
    AWARIA_RE,
    CZAS_PRZYWROCENIA,
    CZEKAJ_S,
    CZYTAJ,
    DOMYSLNE,
    EXPO_GO,
    NOCNE,
    OPISY,
    PLIK_PRZYWROCEN,
    PRZEZ_SIEC,
    SCENARIUSZE,
    WLACZ,
    WINDOWS,
    ZNIKNAL,
    ZRZUT_UI,
    Adb as _Adb,
    BrakUrzadzenia,
    TelefonZmieniony,
    Zmiany,
    znany as _znany,
    adb_natywny,
    awarie,
    dom_adb,
    env_adb,
    klucz_wlasciciela,
    korzen_natywny,
    main as _main,
    na_wierzchu,
    odczytaj,
    opis,
    otworz,
    plik_przywrocen,
    polecenia_przywrocenia,
    przywroc_zalegle,
    przywroc_wpisy,
    przywrocone,
    scenariusz as _scenariusz,
    stan_natywny,
    status,
    tekst_ekranu,
    urzadzenie_testowe,
    wrogie as _wrogie,
    zalegle_przywrocenia,
    zrzut,
)

Path = _Path


class Adb(_Adb):
    """Cienka warstwa nad adb (podmieniana w testach). Konstruktor wiązania dostaje bieżący `adb_natywny` modułu."""

    def __new__(cls, *args, **kwargs):
        return super().__new__(cls)

    def __init__(self, serial: str | None = None, adb: str | None = None, *, korzen: Path | None = None,
                 env: dict | None = None):
        _Adb.zainicjalizuj(self, serial, adb, korzen=korzen, env=env, adb_natywny=adb_natywny)


def scenariusz(adb: Adb, id_: str, cel: str, outdir: Path, urz: dict | None = None) -> dict:
    return _scenariusz(adb, id_, cel, outdir, urz, czekaj_s=CZEKAJ_S)


def wrogie(adb: Adb, cel: str, outdir: Path, tylko: list[str] | None = None) -> dict:
    return _wrogie(adb, cel, outdir, tylko, czekaj_s=CZEKAJ_S)


def main(argv: list[str] | None = None) -> int:
    return _main(argv, czekaj_s=CZEKAJ_S, klasa_adb=Adb)


if __name__ == "__main__":
    _sys.exit(main())
