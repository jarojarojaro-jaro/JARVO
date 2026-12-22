"""Przypadki zachowania skryptów Twórcy aplikacji: sklep_check.py i utrzymanie.py.

Każdy przypadek to `(nazwa, argv bez nazwy programu, pliki w bieżącym katalogu, stdin)`.
Bez zewnętrznych usług: profil zgodności i wyuczone kontrole są w plikach, a polecenia npm/npx
w przypadkach utrzymania obsługują lokalne skrypty w `bin/`. Przypadki pochodzą z testów
`tests/test_mobile_sklep.py` i `tests/test_mobile_utrzymanie.py` (ścieżki względne, bez sieci).
"""

from __future__ import annotations

import json


def _json_bytes(wartosc) -> bytes:
    return (json.dumps(wartosc, ensure_ascii=False, indent=2) + "\n").encode("utf-8")


APP = {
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
    "funkcje": {"konta": False, "tresci_uzytkownikow": False, "ai": False},
    "kolory": {"glowny": "#C2185B", "tlo_ikony": "#C2185B"},
    "uprawnienia_ios": {},
    "wtyczki": [],
    "zablokowane_uprawnienia_android": [],
}

STORE = {
    "configVersion": 0,
    "apple": {
        "info": {
            "pl-PL": {
                "title": "Salon Ola",
                "subtitle": "Wizyty i pieczątki w salonie",
                "description": "Umów wizytę w salonie bez dzwonienia i zbieraj pieczątki za każdą usługę.",
                "keywords": ["fryzjer", "kosmetyczka", "wizyta", "rezerwacja", "manicure"],
                "releaseNotes": "Pierwsza wersja aplikacji.",
                "supportUrl": "https://salonola.pl",
                "privacyPolicyUrl": "https://salonola.pl/polityka-prywatnosci",
            }
        },
        "review": {
            "demoUsername": "review@salonola.pl",
            "demoRequired": True,
            "notes": "Open the app to see services and hours. Sign in with the demo account from the App Review Information fields (no SMS code, no 2FA).",
        },
    },
}

POWOD_APARAT = "Aparat służy do zeskanowania kodu QR z karty stałego klienta przy kasie w salonie."

ZGODNOSC_YAML = """# Profil zgodności aplikacji
logowanie: []
platnosci: ["fizyczne"]
tresci_uzytkownikow: false
ai: false
uprawnienia: ["aparat"]
powody:
  aparat: "Aparat służy do zeskanowania kodu QR z karty stałego klienta przy kasie w salonie."
branza: zwykla
tablet: false
""".encode("utf-8")

NAUKA_YAML = """# Kontrole wyuczone z odrzuceń
kontrole:
- id: N1
  data: '2026-10-02'
  wytyczna: '2.1'
  opis: 'Testowa kontrola z odrzucenia'
  poprawka: 'Popraw kod i metadane'
  wzorzec: 'ZAKAZANY_WZORZEC'
  gdzie: src
  zrodlo: ''
- id: N2
  data: '2026-10-02'
  wytyczna: '2.3'
  opis: 'Kontrola bez trafienia'
  poprawka: 'Uzupełnij opis'
  wzorzec: 'NIE_MA_TAKIEGO'
  gdzie: oba
  zrodlo: ''
""".encode("utf-8")


def _app_files(extra: dict[str, bytes] | None = None, **zmiany) -> dict[str, bytes]:
    app = json.loads(json.dumps(APP))
    app.update(zmiany)
    pliki = {
        "app/jarvo.app.json": _json_bytes(app),
        "app/package.json": _json_bytes({"dependencies": {"expo": "~57.0.26", "react-native": "0.81.0"}}),
        "app/store.config.json": _json_bytes(STORE),
        "app/src/app/index.tsx": b"export default function Index() {\n  return null;\n}\n",
    }
    if extra:
        pliki.update(extra)
    return pliki


def _profil_files() -> dict[str, bytes]:
    app = json.loads(json.dumps(APP))
    app["uprawnienia_ios"] = {"NSCameraUsageDescription": POWOD_APARAT}
    app["wtyczki"] = [["expo-camera", {"cameraPermission": POWOD_APARAT, "recordAudioAndroid": False}]]
    app["zablokowane_uprawnienia_android"] = ["android.permission.RECORD_AUDIO"]
    return {
        "app/jarvo.app.json": _json_bytes(app),
        "app/package.json": _json_bytes(
            {"dependencies": {"expo": "~57.0.26", "expo-camera": "~57.0.0", "react-native": "0.81.0"}}
        ),
        "app/store.config.json": _json_bytes(STORE),
        "app/src/app/index.tsx": b"export default function Index() {\n  return null;\n}\n",
        "app/src/lib/skaner.ts": b"import { CameraView } from 'expo-camera';\nexport const S = CameraView;\n",
        "app/out/zgodnosc.yaml": ZGODNOSC_YAML,
    }


def _utrzymanie_app(extra: dict[str, bytes] | None = None) -> dict[str, bytes]:
    pliki = {
        "app/jarvo.app.json": _json_bytes(
            {
                "nazwa": "Salon Ola",
                "wersja": "1.0.0",
                "bundle_ios": "pl.salonola.app",
                "expo_project_id": "11111111-2222-3333-4444-555555555555",
            }
        ),
        "app/package.json": _json_bytes({"dependencies": {"expo": "~57.0.26", "react-native": "0.81.0"}}),
        "app/src/app/index.tsx": b"export default function Index() {\n  return null;\n}\n",
    }
    if extra:
        pliki.update(extra)
    return pliki


BUILDY = _json_bytes(
    {
        "buildy": [
            {"id": "b-ios", "platforma": "IOS", "status": "FINISHED", "wersja": "1.0.0", "numer": "7", "runtime": "fp-1"},
            {"id": "b-and", "platforma": "ANDROID", "status": "FINISHED", "wersja": "1.0.0", "numer": "7", "runtime": "fp-1"},
        ]
    }
)

NPM = (
    "#!/bin/sh\n"
    "printf '%s\\n' '{\"latest\":\"58.0.3\",\"next\":null,\"sdk\":[56,57,58]}'\n"
).encode("utf-8")

NPX = (
    "#!/bin/sh\n"
    "case \"$*\" in\n"
    "  *runtimeversion:resolve*) printf '%s\\n' '{\"runtimeVersion\":\"fp-1\"}' ;;\n"
    "  *) printf 'ok\\n' ;;\n"
    "esac\n"
).encode("utf-8")


def przypadki():
    # ------------------------------------------------------------ sklep_check.py
    yield ("sklep_check: help", ["--help"], {}, b"")
    yield ("sklep_check: no_args", [], {}, b"")
    yield ("sklep_check: unknown_option", ["--nieznane=x"], {}, b"")
    yield ("sklep_check: potwierdz_help", ["potwierdz", "--help"], {}, b"")
    yield (
        "sklep_check: potwierdz_bad_nr",
        ["potwierdz", "app", "99", "--kto", "właściciel", "--uwaga", "punkt sprawdzony ręcznie"],
        _app_files(),
        b"",
    )
    yield (
        "sklep_check: potwierdz_reczny",
        ["potwierdz", "app", "1", "--kto", "właściciel", "--uwaga", "konto organizacji Salon Ola, agent w zespole jako Developer"],
        _app_files(),
        b"",
    )
    yield (
        "sklep_check: potwierdz_auto",
        ["potwierdz", "app", "4", "--kto", "właściciel", "--uwaga", "punkt automatyczny"],
        _app_files(),
        b"",
    )
    yield ("sklep_check: brak_aplikacji", ["nie-ma", "--bez-sieci"], {}, b"")
    yield (
        "sklep_check: minimal_bez_sieci_json",
        ["app", "--bez-sieci", "--json"],
        _app_files(),
        b"",
    )
    yield (
        "sklep_check: profil_zgodnosci_yaml",
        ["app", "--bez-sieci", "--json"],
        _profil_files(),
        b"",
    )
    nauka = _app_files(
        {
            "app/src/app/index.tsx": b"export const X = 'ZAKAZANY_WZORZEC';\nexport default function Index() {\n  return null;\n}\n",
            "_nauka/odrzucenia.yaml": NAUKA_YAML,
        }
    )
    yield ("sklep_check: wyuczone_kontrole", ["app", "--bez-sieci", "--json"], nauka, b"")

    # ------------------------------------------------------------ utrzymanie.py
    yield ("utrzymanie: help", ["--help"], {}, b"")
    yield ("utrzymanie: no_args", [], {}, b"")
    yield ("utrzymanie: bad_cmd", ["nie-ma"], {}, b"")
    yield ("utrzymanie: kalendarz_help", ["kalendarz", "--help"], {}, b"")
    yield ("utrzymanie: aktualizacja_help", ["aktualizacja", "--help"], {}, b"")
    yield ("utrzymanie: kalendarz", ["kalendarz", "app"], _utrzymanie_app(), b"")
    yield (
        "utrzymanie: stan_bez_sieci",
        ["stan", "app", "--bez-sieci"],
        _utrzymanie_app({"app/out/wydanie/buildy.json": BUILDY}),
        b"",
    )
    yield ("utrzymanie: sdk", ["sdk", "app"], _utrzymanie_app({"bin/npm": NPM}), b"")
    yield (
        "utrzymanie: aktualizacja_bramki",
        [
            "aktualizacja",
            "app",
            "--wiadomosc",
            "Poprawione godziny otwarcia na ekranie Kontakt",
            "--zgoda",
            "tak, wypuść poprawkę godzin otwarcia",
        ],
        _utrzymanie_app({"app/out/wydanie/buildy.json": BUILDY, "bin/npx": NPX}),
        b"",
    )
    yield (
        "utrzymanie: aktualizacja_brak_aplikacji",
        [
            "aktualizacja",
            "nie-ma",
            "--wiadomosc",
            "Poprawione godziny otwarcia na ekranie Kontakt",
            "--zgoda",
            "tak, wypuść poprawkę godzin otwarcia",
        ],
        {},
        b"",
    )
