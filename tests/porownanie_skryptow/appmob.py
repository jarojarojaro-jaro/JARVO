"""Przypadki zachowania skryptów mobilnych: aplikacja, bramka, ios_ci.

Każdy przypadek to (nazwa skryptu, argv bez nazwy skryptu, pliki w bieżącym katalogu, stdin).
Bez zewnętrznych usług i bez atrap w PATH: tylko pliki lokalne, ścieżki względne i błędy walidacji.
"""

from __future__ import annotations

import json


def _json(wartosc) -> bytes:
    return (json.dumps(wartosc, ensure_ascii=False, indent=2) + "\n").encode("utf-8")


def _yaml(tekst: str) -> bytes:
    return (tekst.strip("\n") + "\n").encode("utf-8")


# ---------------------------------------------------------------- wspólne dane aplikacji

APLIKACJA_YAML = """nazwa: "Salon Ola"
slug: salon-ola
bundle: pl.salonola.app
opis: "Rezerwacje."
kolor_glowny: "#C2185B"
wlasciciel_expo: ""
firma:
  nazwa: "Salon Ola sp. z o.o."
  adres: "ul. Długa 1, 00-001 Warszawa"
  email: "kontakt@salonola.pl"
  telefon: "+48 600 000 000"
  strona: "https://salonola.pl"
  prywatnosc_url: "https://salonola.pl/polityka-prywatnosci"
  usuwanie_konta_url: "https://salonola.pl/usun"
"""

APLIKACJA_BLEDNA_YAML = """nazwa: "Salon Ola"
slug: "Salon Ola"
bundle: com.example.app
opis: "Rezerwacje."
kolor_glowny: red
wlasciciel_expo: ""
firma:
  nazwa: "Salon Ola sp. z o.o."
  email: "kontakt@salonola.pl"
  strona: "http://salonola.pl"
  prywatnosc_url: "https://salonola.pl/polityka-prywatnosci"
  usuwanie_konta_url: ""
"""

APLIKACJA_BEZ_EMAILA_YAML = """nazwa: "Salon Ola"
slug: salon-ola
bundle: pl.salonola.app
opis: "Rezerwacje."
kolor_glowny: "#C2185B"
wlasciciel_expo: ""
firma:
  nazwa: "Salon Ola sp. z o.o."
  email: ""
  strona: "https://salonola.pl"
  prywatnosc_url: "https://salonola.pl/polityka-prywatnosci"
  usuwanie_konta_url: "https://salonola.pl/usun"
"""

APLIKACJA_BEZ_USUWANIA_YAML = """nazwa: "Salon Ola"
slug: salon-ola
bundle: pl.salonola.app
opis: "Rezerwacje."
kolor_glowny: "#C2185B"
wlasciciel_expo: ""
firma:
  nazwa: "Salon Ola sp. z o.o."
  email: "kontakt@salonola.pl"
  strona: "https://salonola.pl"
  prywatnosc_url: "https://salonola.pl/polityka-prywatnosci"
  usuwanie_konta_url: ""
"""

ZGODNOSC_PUSTA = """logowanie: []
platnosci: []
uprawnienia: []
powody: {}
branza: zwykla
"""

ZGODNOSC_BRAK_POWODU = """logowanie: []
uprawnienia: [aparat]
powody: {}
branza: zwykla
"""

ZGODNOSC_OGOLNIK = """uprawnienia: [aparat]
powody:
  aparat: "Aplikacja potrzebuje dostępu do aparatu."
branza: zwykla
"""

ZGODNOSC_KROTKI = """uprawnienia: [aparat]
powody:
  aparat: "Krótki."
branza: zwykla
"""

ZGODNOSC_NIEZNANE = """logowanie: [myspace]
uprawnienia: [telepatia]
branza: kosmos
powody: {}
"""

ZGODNOSC_TLO = """uprawnienia: [lokalizacja-w-tle]
powody:
  lokalizacja-w-tle: "Lokalizacja w tle przypomina o wizycie, gdy jesteś blisko salonu."
branza: zwykla
"""

ZGODNOSC_LOKALIZACJA_I_TLO = """uprawnienia: [lokalizacja, lokalizacja-w-tle]
powody:
  lokalizacja: "Lokalizacja w użyciu pokazuje najbliższy salon i godziny otwarcia."
  lokalizacja-w-tle: "Lokalizacja w tle przypomina o wizycie, gdy jesteś blisko salonu."
branza: zwykla
"""

ZGODNOSC_WTYCZKI = """uprawnienia: [zdjecia, aparat, mikrofon]
powody:
  zdjecia: "Zdjęcia służą do dodania wizerunku klienta do karty stałego klienta."
  aparat: "Aparat służy do zeskanowania kodu QR z karty stałego klienta przy kasie."
  mikrofon: "Mikrofon służy do nagrywania wiadomości głosowej do kierownika salonu."
branza: zwykla
"""

ZGODNOSC_PLATNOSCI = """logowanie: [google]
platnosci: [cyfrowe, uslugi]
tresci_uzytkownikow: true
ai: true
reklamy: true
dzieci: true
branza: zdrowie
konto_google: osobiste
uprawnienia: []
powody: {}
"""

ZGODNOSC_GOOGLE = """logowanie: [google]
platnosci: []
uprawnienia: []
powody: {}
branza: zwykla
"""

WYMAGANE = (
    "src/app/_layout.tsx",
    "src/app/(tabs)/wiecej.tsx",
    "src/app/prywatnosc.tsx",
    "src/app/kontakt.tsx",
    "src/components/BrakSieci.tsx",
    "src/components/BladEkranu.tsx",
    "src/components/Stan.tsx",
    "app.config.ts",
    "jarvo.app.json",
    "eas.json",
    ".gitignore",
    "locales/pl.json",
)


def _app_pliki(jarvo_app=None, package=None, extra=None, pomin=()) -> dict[str, bytes]:
    pliki: dict[str, bytes] = {}
    for rel in WYMAGANE:
        if rel in pomin:
            continue
        if rel == "jarvo.app.json":
            pliki[rel] = _json(
                jarvo_app if jarvo_app is not None else {"funkcje": {"konta": False}, "uprawnienia_ios": {}}
            )
        else:
            pliki[rel] = b""
    pliki["package.json"] = _json(package if package is not None else {"name": "app", "dependencies": {}})
    if extra:
        pliki.update(extra)
    return {f"app/{k}": v for k, v in pliki.items()}


# ---------------------------------------------------------------- bramka

def _bramka_app(**nadpisz) -> dict[str, bytes]:
    pliki = {
        "app/out/jakosc/sprawdz.json": _json(
            {
                "kontrole": [
                    {"id": "TYPY", "ok": True, "opis": ""},
                    {"id": "J-TODO", "ok": True, "ostrz": True, "opis": "1"},
                ]
            }
        ),
        "app/out/zrzuty/zrzuty.json": _json({"wyniki": [{"trasa": "/"}], "bledy_lacznie": 0, "axe_powazne": 0}),
        "app/out/jakosc/wrogie/wrogie.json": _json(
            {
                "wyniki": [
                    {"id": "konsola", "status": "ok"},
                    {"id": "duza-czcionka", "status": "not_run", "dlaczego": "tylko urządzenie"},
                ]
            }
        ),
    }
    pliki.update(nadpisz)
    return pliki


def _ocena(zle: dict[int, str] | None = None) -> dict:
    zle = zle or {}
    return {
        "osie": [
            {
                "os": n,
                "zaliczona": n not in zle,
                "dowod": f"web/iphone-jasny/start.png ({n})",
                "roznica": zle.get(n, ""),
                "poprawka": "zmiana" if n in zle else "",
            }
            for n in range(1, 11)
        ]
    }


def _bramka_ocena(zle: dict[int, str] | None = None, **nadpisz) -> dict[str, bytes]:
    pliki = _bramka_app()
    pliki["app/ocena.json"] = _json(_ocena(zle))
    pliki.update(nadpisz)
    return pliki


# ---------------------------------------------------------------- ios_ci

KLUCZ_TESTOWY = ("sk_" + "live_" + "abcdefghijklmnop1234")


def przypadki():
    # ------------------------------------------------------------ aplikacja: CLI
    yield ("aplikacja", ["konfiguracja"], {}, b"")
    yield ("aplikacja", ["--help"], {}, b"")
    yield ("aplikacja", ["-h"], {}, b"")
    yield ("aplikacja", [], {}, b"")
    yield ("aplikacja", ["nie-ma"], {}, b"")
    yield ("aplikacja", ["nowa", "--help"], {}, b"")
    yield ("aplikacja", ["ustaw", "--help"], {}, b"")
    yield ("aplikacja", ["sprawdz", "--help"], {}, b"")
    yield ("aplikacja", ["eksport", "--help"], {}, b"")
    yield ("aplikacja", ["podglad", "--help"], {}, b"")
    yield ("aplikacja", ["expo-go", "--help"], {}, b"")
    yield ("aplikacja", ["nowa", "app"], {}, b"")
    yield ("aplikacja", ["nowa", "app", "--aplikacja", "a.yaml"], {}, b"")
    yield ("aplikacja", ["ustaw", "app", "--aplikacja", "a.yaml"], {}, b"")
    yield ("aplikacja", ["nowa", "app", "--aplikacja", "a.yaml", "--zgodnosc", "z.yaml", "--zly"], {}, b"")

    pliki_yaml = {"aplikacja.yaml": _yaml(APLIKACJA_YAML), "zgodnosc.yaml": _yaml(ZGODNOSC_PUSTA)}
    # profil zgodności: brak powodu, ogólnik, za krótki powód, nieznane wartości
    yield (
        "aplikacja",
        ["nowa", "app", "--aplikacja", "aplikacja.yaml", "--zgodnosc", "zgodnosc.yaml", "--bez-instalacji"],
        {**pliki_yaml, "zgodnosc.yaml": _yaml(ZGODNOSC_BRAK_POWODU)},
        b"",
    )
    yield (
        "aplikacja",
        ["nowa", "app", "--aplikacja", "aplikacja.yaml", "--zgodnosc", "zgodnosc.yaml", "--bez-instalacji"],
        {**pliki_yaml, "zgodnosc.yaml": _yaml(ZGODNOSC_OGOLNIK)},
        b"",
    )
    yield (
        "aplikacja",
        ["nowa", "app", "--aplikacja", "aplikacja.yaml", "--zgodnosc", "zgodnosc.yaml", "--bez-instalacji"],
        {**pliki_yaml, "zgodnosc.yaml": _yaml(ZGODNOSC_KROTKI)},
        b"",
    )
    yield (
        "aplikacja",
        ["nowa", "app", "--aplikacja", "aplikacja.yaml", "--zgodnosc", "zgodnosc.yaml", "--bez-instalacji"],
        {**pliki_yaml, "zgodnosc.yaml": _yaml(ZGODNOSC_NIEZNANE)},
        b"",
    )
    # poprawny profil uprawnień + zła konfiguracja aplikacji (błąd przed ikonami)
    yield (
        "aplikacja",
        ["nowa", "app", "--aplikacja", "aplikacja.yaml", "--zgodnosc", "zgodnosc.yaml", "--bez-instalacji"],
        {
            "aplikacja.yaml": _yaml(APLIKACJA_BEZ_EMAILA_YAML),
            "zgodnosc.yaml": _yaml(ZGODNOSC_TLO),
        },
        b"",
    )
    yield (
        "aplikacja",
        ["nowa", "app", "--aplikacja", "aplikacja.yaml", "--zgodnosc", "zgodnosc.yaml", "--bez-instalacji"],
        {
            "aplikacja.yaml": _yaml(APLIKACJA_BEZ_EMAILA_YAML),
            "zgodnosc.yaml": _yaml(ZGODNOSC_LOKALIZACJA_I_TLO),
        },
        b"",
    )
    yield (
        "aplikacja",
        ["nowa", "app", "--aplikacja", "aplikacja.yaml", "--zgodnosc", "zgodnosc.yaml", "--bez-instalacji"],
        {
            "aplikacja.yaml": _yaml(APLIKACJA_BEZ_EMAILA_YAML),
            "zgodnosc.yaml": _yaml(ZGODNOSC_WTYCZKI),
        },
        b"",
    )
    yield (
        "aplikacja",
        ["nowa", "app", "--aplikacja", "aplikacja.yaml", "--zgodnosc", "zgodnosc.yaml", "--bez-instalacji"],
        {
            "aplikacja.yaml": _yaml(APLIKACJA_BEZ_EMAILA_YAML),
            "zgodnosc.yaml": _yaml(ZGODNOSC_PLATNOSCI),
        },
        b"",
    )
    yield (
        "aplikacja",
        ["nowa", "app", "--aplikacja", "aplikacja.yaml", "--zgodnosc", "zgodnosc.yaml", "--bez-instalacji"],
        {
            "aplikacja.yaml": _yaml(APLIKACJA_BLEDNA_YAML),
            "zgodnosc.yaml": _yaml(ZGODNOSC_GOOGLE),
        },
        b"",
    )
    yield (
        "aplikacja",
        ["nowa", "app", "--aplikacja", "aplikacja.yaml", "--zgodnosc", "zgodnosc.yaml", "--bez-instalacji"],
        {
            "aplikacja.yaml": _yaml(APLIKACJA_BEZ_USUWANIA_YAML),
            "zgodnosc.yaml": _yaml(ZGODNOSC_GOOGLE),
        },
        b"",
    )
    yield (
        "aplikacja",
        ["nowa", "app", "--aplikacja", "aplikacja.yaml", "--zgodnosc", "zgodnosc.yaml", "--bez-instalacji"],
        {**pliki_yaml, "app/plik": b"x"},
        b"",
    )
    yield (
        "aplikacja",
        ["ustaw", "app", "--aplikacja", "aplikacja.yaml", "--zgodnosc", "zgodnosc.yaml"],
        {
            **pliki_yaml,
            "zgodnosc.yaml": _yaml(ZGODNOSC_BRAK_POWODU),
            "app/plik": b"x",
        },
        b"",
    )

    # aplikacja: sprawdz bez node_modules i bez sieci
    yield (
        "aplikacja",
        ["sprawdz", "app", "--bez-sieci", "--json"],
        _app_pliki(),
        b"",
    )
    yield (
        "aplikacja",
        ["sprawdz", "app", "--bez-sieci"],
        _app_pliki(),
        b"",
    )
    yield (
        "aplikacja",
        ["sprawdz", "app", "--bez-sieci", "--json"],
        _app_pliki(
            jarvo_app={
                "funkcje": {"konta": True},
                "uprawnienia_ios": {
                    "NSCameraUsageDescription": "Aparat służy do skanowania kodu QR w salonie.",
                    "NSMicrophoneUsageDescription": "Mikrofon służy do nagrywania wiadomości głosowej.",
                },
            },
            package={"name": "app", "dependencies": {"expo-notifcations": "1.0.0"}},
            extra={
                "src/lib/skaner.ts": (
                    "import { CameraView } from 'expo-camera';\n"
                    f"const k = '{KLUCZ_TESTOWY}';\n"
                    "const s = process.env.EXPO_PUBLIC_SUPABASE_SERVICE_ROLE;\n"
                ).encode("utf-8")
            },
            pomin=("src/app/prywatnosc.tsx",),
        ),
        b"",
    )
    yield (
        "aplikacja",
        ["sprawdz", "app", "--bez-sieci", "--json"],
        _app_pliki(
            jarvo_app={"funkcje": {"konta": False}, "uprawnienia_ios": {}},
            extra={
                "src/lib/skaner.ts": b"import { CameraView } from 'expo-camera';\n",
            },
        ),
        b"",
    )
    yield (
        "aplikacja",
        ["expo-go", "app"],
        {"app/jarvo.app.json": _json({})},
        b"",
    )
    yield (
        "aplikacja",
        ["expo-go", "app"],
        {"app/jarvo.app.json": _json({"expo_project_id": "pid-1", "nazwa": "Salon Ola"})},
        b"",
    )

    # ------------------------------------------------------------ bramka
    yield ("bramka", ["--help"], {}, b"")
    yield ("bramka", ["-h"], {}, b"")
    yield ("bramka", [], {}, b"")
    yield ("bramka", ["nie-ma"], {}, b"")
    yield ("bramka", ["wrogie", "--help"], {}, b"")
    yield ("bramka", ["ocena-szablon", "--help"], {}, b"")
    yield ("bramka", ["werdykt", "--help"], {}, b"")
    yield ("bramka", ["ocena-szablon"], {}, b"")
    yield ("bramka", ["werdykt", "app"], {}, b"")
    yield ("bramka", ["werdykt", "app", "--runda", "x", "--ocena", "o.json"], {}, b"")
    yield ("bramka", ["werdykt", "app", "--runda", "1"], {}, b"")
    yield ("bramka", ["werdykt", "app", "--runda", "1", "--ocena", "o.json", "--zly"], {}, b"")
    yield ("bramka", ["wrogie", "app"], {}, b"")

    yield (
        "bramka",
        ["werdykt", "app", "--runda", "1", "--ocena", "app/ocena.json", "--json"],
        _bramka_ocena(),
        b"",
    )
    yield (
        "bramka",
        ["werdykt", "app", "--runda", "1", "--ocena", "app/ocena.json"],
        _bramka_ocena(),
        b"",
    )
    yield (
        "bramka",
        ["werdykt", "app", "--runda", "1", "--ocena", "app/ocena.json", "--json"],
        _bramka_ocena({8: "animacja w pętli"}),
        b"",
    )
    yield (
        "bramka",
        ["werdykt", "app", "--runda", "1", "--ocena", "app/ocena.json", "--json"],
        _bramka_ocena({1: "logowanie na start", 7: "biały prostokąt w ciemnym"}),
        b"",
    )
    yield (
        "bramka",
        ["werdykt", "app", "--runda", "1", "--ocena", "app/ocena.json", "--json"],
        _bramka_ocena({1: "a", 2: "b"}),
        b"",
    )
    yield (
        "bramka",
        ["werdykt", "app", "--runda", "1", "--ocena", "app/ocena.json", "--json"],
        _bramka_ocena(
            **{
                "app/out/jakosc/wrogie/wrogie.json": _json(
                    {"wyniki": [{"id": "offline", "status": "blad", "dlaczego": "brak paska"}]}
                )
            }
        ),
        b"",
    )
    yield (
        "bramka",
        ["werdykt", "app", "--runda", "1", "--ocena", "app/ocena.json", "--json"],
        _bramka_ocena(
            **{
                "app/out/jakosc/wrogie-android/wrogie.json": _json(
                    {
                        "wyniki": [
                            {
                                "id": "smierc-procesu",
                                "status": "blad",
                                "dlaczego": "awaria aplikacji (log crash / ReactNativeJS)",
                            }
                        ]
                    }
                )
            }
        ),
        b"",
    )
    yield (
        "bramka",
        ["werdykt", "app", "--runda", "1", "--ocena", "app/ocena.json", "--json"],
        _bramka_ocena(
            **{
                "app/out/jakosc/sprawdz.json": _json(
                    {"kontrole": [{"id": "J-SEKRET", "ok": False, "opis": "sk_live w kodzie"}]}
                )
            }
        ),
        b"",
    )
    pliki_brak = _bramka_app()
    del pliki_brak["app/out/jakosc/sprawdz.json"]
    del pliki_brak["app/out/zrzuty/zrzuty.json"]
    pliki_brak["app/ocena.json"] = _json(_ocena())
    yield (
        "bramka",
        ["werdykt", "app", "--runda", "4", "--ocena", "app/ocena.json", "--json"],
        pliki_brak,
        b"",
    )
    ocena_braki = _ocena({3: "małe cele"})
    ocena_braki["osie"][2]["poprawka"] = ""
    ocena_braki["osie"][0]["dowod"] = ""
    pliki_braki = _bramka_app()
    pliki_braki["app/ocena.json"] = _json(ocena_braki)
    yield (
        "bramka",
        ["werdykt", "app", "--runda", "1", "--ocena", "app/ocena.json", "--json"],
        pliki_braki,
        b"",
    )

    # ------------------------------------------------------------ ios_ci
    yield ("ios_ci", ["--help"], {}, b"")
    yield ("ios_ci", ["-h"], {}, b"")
    yield ("ios_ci", [], {}, b"")
    yield ("ios_ci", ["nie-ma"], {}, b"")
    yield ("ios_ci", ["przygotuj", "--help"], {}, b"")
    yield ("ios_ci", ["wypchnij", "--help"], {}, b"")
    yield ("ios_ci", ["uruchom", "--help"], {}, b"")
    yield ("ios_ci", ["wynik", "--help"], {}, b"")
    yield ("ios_ci", ["przygotuj"], {}, b"")
    yield ("ios_ci", ["wypchnij", "app"], {}, b"")
    yield ("ios_ci", ["uruchom", "app", "--repo", "o/r", "--tryb", "zly"], {}, b"")
    yield ("ios_ci", ["uruchom", "app", "--repo", "o/r", "--czekaj", "x"], {}, b"")
    yield ("ios_ci", ["wynik", "app", "--repo", "o/r"], {}, b"")
    yield ("ios_ci", ["wynik", "app", "--repo", "o/r", "--run", "x"], {}, b"")
    yield ("ios_ci", ["przygotuj", "app"], {}, b"")
    yield ("ios_ci", ["przygotuj", "app"], {"app/plik": b"x"}, b"")
    yield (
        "ios_ci",
        ["przygotuj", "app"],
        {"app/.github/workflows/jarvo-ios.yml": b"stare\n"},
        b"",
    )
    yield ("ios_ci", ["wypchnij", "app", "--repo", "o/r"], {}, b"")
    yield ("ios_ci", ["uruchom", "app", "--repo", "o/r"], {}, b"")
    yield ("ios_ci", ["wynik", "app", "--repo", "o/r", "--run", "77"], {}, b"")
