"""Przypadki zachowania skryptów mobilnego pakietu: pakiet, urzadzenie i wydanie.

Każdy przypadek to `(nazwa, argv bez nazwy programu, pliki w bieżącym katalogu, stdin)`.
Bez zewnętrznych usług i bez sieci: pomoc, złe argumenty, aplikacja z `jarvo.app.json`
w bieżącym katalogu, atrapa `node`/`adb` w `bin/` (ścieżki względne w plikach przypadku).
Przypadki pochodzą z tests/test_mobile_sklep.py, tests/test_mobile_wydanie.py i
tests/test_mobile_android.py.
"""

from __future__ import annotations

import json
import sys


def _json(wartosc) -> bytes:
    return json.dumps(wartosc, ensure_ascii=False, indent=2).encode("utf-8")


def _tekst(tekst: str) -> bytes:
    return tekst.encode("utf-8")


def _app_pakiet() -> dict:
    app = {
        "nazwa": "Salon Ola",
        "slug": "salon-ola",
        "scheme": "salonola",
        "wersja": "1.0.0",
        "bundle_ios": "pl.salonola.app",
        "pakiet_android": "pl.salonola.app",
        "wlasciciel_expo": "",
        "expo_project_id": "",
        "tablet": False,
        "opis": "Rezerwuj wizyty i zbieraj pieczątki za każdą usługę.",
        "firma": {
            "nazwa": "Salon Ola sp. z o.o.",
            "adres": "ul. Długa 1, 00-001 Warszawa",
            "email": "kontakt@salonola.pl",
            "telefon": "+48 600 000 000",
            "strona": "https://salonola.pl",
            "prywatnosc_url": "https://salonola.pl/polityka-prywatnosci",
            "usuwanie_konta_url": "https://salonola.pl/usun-konto",
        },
        "funkcje": {"konta": True, "tresci_uzytkownikow": False, "ai": False},
        "kolory": {"glowny": "#C2185B", "tlo_ikony": "#C2185B"},
        "uprawnienia_ios": {"NSCameraUsageDescription": "Aparat służy do zeskanowania kodu QR z karty stałego klienta przy kasie w salonie."},
        "wtyczki": [["expo-camera", {"cameraPermission": "Aparat służy do zeskanowania kodu QR z karty stałego klienta przy kasie w salonie.", "recordAudioAndroid": False, "microphonePermission": False}]],
        "zablokowane_uprawnienia_android": ["android.permission.RECORD_AUDIO"],
    }
    return {
        "app/jarvo.app.json": _json(app),
        "app/src/app/index.tsx": _tekst("export default function Ekran() { return null; }\n"),
        "app/src/app/wiecej.tsx": _tekst("export default function Wiecej() { return null; }\n"),
        "app/src/app/(grup)/oferta.tsx": _tekst("export default function Oferta() { return null; }\n"),
        "app/src/app/prywatnosc.tsx": _tekst("export default function Prywatnosc() { return null; }\n"),
        "app/src/app/usun-konto.tsx": _tekst("export default function Usun() { return null; }\n"),
        "app/src/app/kontakt.tsx": _tekst("export default function Kontakt() { return null; }\n"),
        "app/src/app/_layout.tsx": _tekst("export default function Uklad() { return null; }\n"),
    }


def _scenariusz() -> bytes:
    return _tekst(
        "motyw: jasny\n"
        "kadry:\n"
        "  - trasa: /\n"
        "    naglowek: \"Wizyta w 30 sekund\"\n"
        "  - trasa: /wiecej\n"
        "    naglowek: \"Punkty za wizytę\"\n"
        "    podtytul: \"Zbieraj pieczątki\"\n"
    )


def _fake_node() -> bytes:
    kod = r'''
import json, sys
from pathlib import Path
with open(sys.argv[1], encoding="utf-8") as f:
    zadania = json.load(f)
wyniki = []
for z in zadania:
    cel = Path(z["out"])
    cel.parent.mkdir(parents=True, exist_ok=True)
    cel.write_bytes(b"\x89PNG\r\n\x1a\nfake")
    wyniki.append({"ok": True, "out": z["out"]})
print(json.dumps(wyniki, ensure_ascii=False))
'''
    return f"#!{sys.executable}\n".encode("utf-8") + kod.encode("utf-8")


def _app_wydanie(check: dict | None = None, buildy: dict | None = None) -> dict:
    app = {
        "nazwa": "Salon Ola",
        "slug": "salon-ola",
        "wersja": "1.0.0",
        "bundle_ios": "",
        "pakiet_android": "",
        "expo_project_id": "11111111-2222-3333-4444-555555555555",
        "opis": "Rezerwuj wizyty i zbieraj pieczątki za każdą usługę.",
        "funkcje": {"konta": True, "tresci_uzytkownikow": False, "ai": False},
        "firma": {
            "nazwa": "Salon Ola sp. z o.o.",
            "email": "kontakt@salonola.pl",
            "telefon": "+48 600 000 000",
            "strona": "",
            "prywatnosc_url": "",
            "usuwanie_konta_url": "",
        },
    }
    pliki = {
        "app/jarvo.app.json": _json(app),
        "app/package.json": _json({"dependencies": {}}),
        "app/store.config.json": _json({
            "configVersion": 0,
            "apple": {
                "info": {
                    "pl-PL": {
                        "title": "Salon Ola",
                        "subtitle": "Wizyty w salonie",
                        "description": "Opis aplikacji.",
                        "keywords": ["fryzjer"],
                        "releaseNotes": "Pierwsza wersja aplikacji.",
                        "supportUrl": "",
                        "privacyPolicyUrl": "",
                    }
                },
                "review": {
                    "demoUsername": "review@salonola.pl",
                    "demoRequired": True,
                    "notes": "Konto demo bez SMS.",
                },
            },
        }),
        "app/src/app/index.tsx": _tekst("export default function Ekran() { return null; }\n"),
        "app/out/jakosc/werdykt-runda-2.json": _json({"werdykt": "PASS", "wynik": 94}),
    }
    if check is None:
        check = {"wyniki": [], "buildy": {}}
    pliki["app/out/sklep/check.json"] = _json(check)
    if buildy is not None:
        pliki["app/out/wydanie/buildy.json"] = _json(buildy)
    return pliki


def _fake_adb() -> bytes:
    kod = r'''
import sys
args = sys.argv[1:]
def out(tekst):
    sys.stdout.write(tekst)
if not args:
    raise SystemExit(0)
if args[0] == "start-server":
    raise SystemExit(0)
if args[0] == "devices":
    out("List of devices attached\nemulator-5554\tdevice\n")
    raise SystemExit(0)
if args[0] == "-s":
    reszta = args[2:]
    if reszta[:1] == ["get-state"]:
        out("device\n")
    elif reszta[:1] == ["install"]:
        out("Success\n")
    elif reszta[:1] == ["exec-out"]:
        sys.stdout.buffer.write(b"\x89PNG\r\n\x1a\nfake")
    elif reszta[:1] == ["shell"]:
        polecenie = " ".join(reszta[1:])
        if polecenie == "wm size":
            out("Physical size: 1080x1920\n")
        elif polecenie == "wm density":
            out("Physical density: 420\n")
        elif polecenie == "getprop ro.build.version.release":
            out("14\n")
        elif polecenie == "getprop ro.build.version.sdk":
            out("34\n")
        elif polecenie == "getprop ro.product.model":
            out("Pixel 7\n")
        elif polecenie == "pm list packages host.exp.exponent":
            out("package:host.exp.exponent\n")
        elif polecenie == "getprop ro.kernel.qemu":
            out("0\n")
        elif polecenie == "getprop ro.boot.qemu":
            out("0\n")
        elif polecenie == "logcat -d -v brief *:W":
            out("01-01 00:00:00.000  1  1 I Jarvo: pl.salonola.app start\n01-01 00:00:01.000  2  2 W ReactNativeJS: druga\n01-01 00:00:02.000  3  3 I Inne: trzecia\n")
        elif polecenie.startswith("date "):
            out("1797854400\n")
        elif polecenie.startswith("ping "):
            out("1 packets received\n")
    raise SystemExit(0)
raise SystemExit(0)
'''
    return f"#!{sys.executable}\n".encode("utf-8") + kod.encode("utf-8")


def _urzadzenie_pliki(android_json: dict | None = None, journal: dict | None = None) -> dict:
    pliki = {
        "bin/adb": _fake_adb(),
        "root/program/current.json": b"{}",
        "root/stan/android.json": _json(android_json or {"wlaczony": True, "serial": "emulator-5554"}),
    }
    if journal is not None:
        pliki["root/stan/android-przywroc.json"] = _json(journal)
    return pliki


def przypadki():
    # ------------------------------------------------------------ pakiet.py
    yield ("pakiet: help", ["--help"], {}, b"")
    yield ("pakiet: no_args", [], {}, b"")
    yield ("pakiet: invalid_cmd", ["inny"], {}, b"")
    yield ("pakiet: szkic_help", ["szkic", "--help"], {}, b"")
    yield ("pakiet: grafiki_help", ["grafiki", "--help"], {}, b"")
    yield ("pakiet: zrzuty_help", ["zrzuty", "--help"], {}, b"")
    yield ("pakiet: szkic_missing_app", ["szkic", "app"], {}, b"")
    yield ("pakiet: szkic_missing_value", ["szkic"], {}, b"")
    yield ("pakiet: zrzuty_bad_zrodlo", ["zrzuty", "app", "--zrodlo", "zly"], {}, b"")
    yield ("pakiet: zrzuty_missing_scenariusz_value", ["zrzuty", "app", "--scenariusz"], {}, b"")
    yield ("pakiet: unknown_option", ["szkic", "app", "--zly"], {}, b"")
    yield ("pakiet: szkic_brak_app", ["szkic", "app"], {"app/opis.txt": b"to nie aplikacja\n"}, b"")

    # test_szkic_pakietu_i_blokada_todo
    pliki = _app_pakiet()
    yield ("pakiet: szkic", ["szkic", "app"], pliki, b"")
    pliki_merge = dict(pliki)
    pliki_merge["app/store.config.json"] = _json({
        "configVersion": 0,
        "apple": {"info": {"pl-PL": {"subtitle": "Moje słowa"}}},
    })
    yield ("pakiet: szkic_scala_istniejacy", ["szkic", "app"], pliki_merge, b"")
    yield ("pakiet: szkic_nadpisz", ["szkic", "app", "--nadpisz"], pliki_merge, b"")

    # test_grafiki_i_zrzuty_z_alfa_i_zle_wymiary, test_trasy_i_typografia, test_galeria_pakietu
    pliki_graf = _app_pakiet()
    pliki_graf["app/assets/icon.png"] = b"\x89PNG\r\n\x1a\nfake"
    pliki_graf["bin/node"] = _fake_node()
    yield ("pakiet: grafiki", ["grafiki", "app"], pliki_graf, b"")
    pliki_bez_ikony = _app_pakiet()
    yield ("pakiet: grafiki_brak_ikony", ["grafiki", "app"], pliki_bez_ikony, b"")

    pliki_sc = _app_pakiet()
    pliki_sc["app/out/sklep/zrzuty.yaml"] = _scenariusz()
    yield ("pakiet: zrzuty_brak_scenariusza", ["zrzuty", "app"], _app_pakiet(), b"")
    yield ("pakiet: zrzuty_web_brak_dist", ["zrzuty", "app", "--zrodlo", "web"], pliki_sc, b"")
    yield ("pakiet: zrzuty_ios_brak_artefaktu", ["zrzuty", "app", "--zrodlo", "ios"], pliki_sc, b"")
    yield ("pakiet: zrzuty_android_brak_telefonu", ["zrzuty", "app", "--zrodlo", "android"], pliki_sc, b"")

    # ------------------------------------------------------------ wydanie.py
    yield ("wydanie: help", ["--help"], {}, b"")
    yield ("wydanie: no_args", [], {}, b"")
    yield ("wydanie: invalid_cmd", ["inny"], {}, b"")
    yield ("wydanie: plan_help", ["plan", "--help"], {}, b"")
    yield ("wydanie: status_help", ["status", "--help"], {}, b"")
    yield ("wydanie: build_help", ["build", "--help"], {}, b"")
    yield ("wydanie: wersja_help", ["wersja", "--help"], {}, b"")
    yield ("wydanie: build_missing_zgoda", ["build", "app"], {}, b"")
    yield ("wydanie: wersja_bad_podnies", ["wersja", "app", "--podnies", "zly"], {}, b"")
    yield ("wydanie: plan_missing_app", ["plan", "brak"], {}, b"")
    yield ("wydanie: plan_brak_app", ["plan", "app"], {"app/opis.txt": b"nie aplikacja\n"}, b"")

    pliki_w = _app_wydanie()
    yield ("wydanie: plan", ["plan", "app"], pliki_w, b"")
    yield ("wydanie: wersja_patch", ["wersja", "app", "--podnies", "patch"], pliki_w, b"")
    yield ("wydanie: wersja_minor", ["wersja", "app", "--podnies", "minor"], pliki_w, b"")
    yield ("wydanie: recenzja", ["recenzja", "app"], _app_wydanie(
        check={
            "wyniki": [
                {"nr": 1, "stan": "recznie", "tytul": "Wysyła właściciel", "dowod": "konto organizacji"},
                {"nr": 7, "stan": "?", "tytul": "Wyrównanie 16 KB", "dowod": "brak AAB"},
                {"nr": 4, "stan": "ok", "tytul": "Identyfikatory", "dowod": "pl.salonola.app"},
            ],
            "podsumowanie": "2 ✓, 0 ✗ (0 blokuje), 1 ? do oceny, 1 ☐ dla właściciela",
        },
        buildy={
            "buildy": [
                {"id": "b-ios", "platforma": "IOS", "status": "FINISHED", "numer": "7", "plik": "out/build/app-1.0.0-7.ipa"},
                {"id": "b-and", "platforma": "ANDROID", "status": "FINISHED", "numer": "7", "plik": "out/build/app-1.0.0-7.aab"},
            ]
        },
    ), b"")

    yield ("wydanie: status_brak_buildow", ["status", "app"], pliki_w, b"")
    yield ("wydanie: status_otwarty_bez_tokenu", ["status", "app"], _app_wydanie(
        buildy={"buildy": [{"id": "b-ios", "platforma": "IOS", "status": "NEW", "wersja": "1.0.0"}]},
    ), b"")
    pliki_status = _app_wydanie(
        buildy={
            "buildy": [
                {
                    "id": "b-ios",
                    "platforma": "IOS",
                    "status": "FINISHED",
                    "numer": "7",
                    "wersja": "1.0.0",
                    "plik": "out/build/app-1.0.0-7.ipa",
                }
            ]
        }
    )
    pliki_status["app/out/build/app-1.0.0-7.ipa"] = b"to nie zip"
    yield ("wydanie: status_zly_build", ["status", "app"], pliki_status, b"")
    yield ("wydanie: build_brak_tokenu", ["build", "app", "--zgoda", "tak, zbuduj wersję 1.0.0 na oba sklepy"], pliki_w, b"")
    yield ("wydanie: testy_brak_tokenu", ["testy", "app", "--zgoda", "tak, wgraj do testów"], pliki_w, b"")
    yield ("wydanie: karta_brak_listy", ["karta", "app", "--zgoda", "tak, wyślij kartę do App Store"], {
        k: v for k, v in pliki_w.items() if k != "app/out/sklep/check.json"
    }, b"")
    yield ("wydanie: karta_brak_hasla", ["karta", "app", "--zgoda", "tak, wyślij kartę do App Store"], pliki_w, b"")

    # ------------------------------------------------------------ urzadzenie.py
    yield ("urzadzenie: help", ["--help"], {}, b"")
    yield ("urzadzenie: no_args", [], {}, b"")
    yield ("urzadzenie: invalid_cmd", ["inny"], {}, b"")
    yield ("urzadzenie: status_help", ["status", "--help"], {}, b"")
    yield ("urzadzenie: zainstaluj_help", ["zainstaluj", "--help"], {}, b"")
    yield ("urzadzenie: logi_help", ["logi", "--help"], {}, b"")
    yield ("urzadzenie: wrogie_help", ["wrogie", "--help"], {}, b"")
    yield ("urzadzenie: status_bad_option", ["status", "--zly"], {}, b"")
    yield ("urzadzenie: zainstaluj_missing_apk", ["zainstaluj"], {}, b"")
    yield ("urzadzenie: logi_bad_linie", ["logi", "--linie", "x"], {}, b"")
    yield ("urzadzenie: wrogie_missing_outdir", ["wrogie", "pl.salonola.app"], {}, b"")
    yield ("urzadzenie: status_brak_adb", ["status"], {}, b"")
    yield ("urzadzenie: przywroc_brak_adb", ["przywroc"], {}, b"")
    yield ("urzadzenie: wrogie_brak_adb", ["wrogie", "pl.salonola.app", "out"], {}, b"")

    pliki_u = _urzadzenie_pliki()
    yield ("urzadzenie: status", ["status"], pliki_u, b"")
    yield ("urzadzenie: status_json", ["status", "--json"], pliki_u, b"")
    yield ("urzadzenie: zainstaluj", ["zainstaluj", "app.apk"], pliki_u, b"")
    yield ("urzadzenie: otworz_pakiet", ["otworz", "pl.salonola.app"], pliki_u, b"")
    yield ("urzadzenie: otworz_expo", ["otworz", "exp://127.0.0.1:8081"], pliki_u, b"")
    yield ("urzadzenie: zrzut", ["zrzut", "out/ekran.png"], pliki_u, b"")
    yield ("urzadzenie: logi", ["logi", "--pakiet", "pl.salonola.app", "--linie", "5"], pliki_u, b"")
    yield ("urzadzenie: logi_linie_1", ["logi", "--linie", "1"], pliki_u, b"")
    yield ("urzadzenie: przywroc_pusto", ["przywroc"], pliki_u, b"")
    yield ("urzadzenie: status_wylaczony", ["status"], _urzadzenie_pliki({"wlaczony": False, "serial": "emulator-5554"}), b"")
    yield ("urzadzenie: przywroc_dziennik", ["przywroc"], _urzadzenie_pliki(
        journal={
            "emulator-5554": [
                {
                    "id": "abc",
                    "ustawienie": "demo",
                    "wartosc": "1",
                    "sprawdz": False,
                    "test": "start",
                    "kiedy": "2026-12-22T03:00:00",
                }
            ]
        }
    ), b"")
