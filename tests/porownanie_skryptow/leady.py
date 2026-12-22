"""Przypadki porównania skryptów leadów: leady i nowe_wersje (bez zewnętrznych usług).

Każdy przypadek to (nazwa, argv bez nazwy skryptu, pliki w bieżącym katalogu, stdin).
Przypadki przeniesione z tests/test_lowca.py, tests/test_ceidg.py i tests/test_nowe_wersje.py;
daty sygnałów są przesunięte tak, by przy stałym zegarze próby (2026-12-21) odpowiadały
świeżości z testów. Ścieżki są względne, sieć nie jest używana.
"""

from __future__ import annotations

import json


def _json(wartosc) -> bytes:
    return json.dumps(wartosc, ensure_ascii=False).encode("utf-8")


def _jsonl(wiersze) -> bytes:
    return "".join(json.dumps(w, ensure_ascii=False) + "\n" for w in wiersze).encode("utf-8")


# ---------------------------------------------------------------- leady.py

ICP_TEST = """nazwa: Test
dopasowanie:
  woj: [MAZOWIECKIE]
  wyklucz_formy: [FUNDACJA]
  prog: 1.0
sygnaly:
  krs-nowa-firma: {waga: 3, okno: 30}
"""

ICP_PRZYKLAD = """nazwa: "Strony www dla nowych spółek (Mazowsze)"
oferta: "Strona firmowa w 7 dni dla nowo założonych spółek"
dopasowanie:
  pkd: ["62", "70", "73"]          # prefiksy PKD (bez kropek też działa)
  woj: [MAZOWIECKIE]               # nazwy albo kody PL14
  cpv: ["72", "79341"]             # tylko przy przetargach
  slowa: ["strona", "sklep internetowy"]   # w przedmiocie przetargu albo opisie sygnału (nie w samym wpisie KRS); po rdzeniu
  wyklucz_slowa: ["likwidacji"]
  wyklucz_formy: [FUNDACJA, STOWARZYSZENIE]
  prog: 1.0
sygnaly:                           # waga 0–3, okno świeżości w dniach (reszta: wartości domyślne leady.py)
  krs-nowa-firma: {waga: 3, okno: 30}
  przetarg-ogloszenie: {waga: 3, okno: 14}
  rekrutacja: {waga: 2, okno: 30}
"""

ICP_KONTAKTY = """nazwa: Kontakty
dopasowanie:
  prog: 0
sygnaly:
  krs-nowa-firma: {waga: 3, okno: 30}
"""

ZRODLO_KRS = "https://api-krs.ms.gov.pl/api/krs/OdpisAktualny/0001269879?rejestr=P&format=json"
OPIS_KRS = "zarejestrowana w KRS 2026-12-20 (sp. z o.o.): działalność fryzjerska (PKD 96.21.Z)"
FIRMA_NORAL = {
    "nazwa": "NORAL SPÓŁKA Z OGRANICZONĄ ODPOWIEDZIALNOŚCIĄ",
    "nip": "9522290390",
    "krs": "0001269879",
    "regon": "54216",
    "woj": "MAZOWIECKIE",
    "miejscowosc": "WARSZAWA",
    "adres": "UL. PROSTA 1 00-001 WARSZAWA",
    "pkd": "96.21.Z",
    "www": None,
}
S1 = {
    "typ": "krs-nowa-firma",
    "data": "2026-12-20",
    "zrodlo": ZRODLO_KRS,
    "opis": OPIS_KRS,
    "firma": FIRMA_NORAL,
    "kontakty": [
        {"typ": "email", "wartosc": "biuro@noral.com.pl", "rodzaj": "ogolny", "zrodlo": ZRODLO_KRS}
    ],
    "szczegoly": {
        "forma": "SPÓŁKA Z OGRANICZONĄ ODPOWIEDZIALNOŚCIĄ",
        "kapital": "5000,00 PLN",
        "data_rejestracji": "2026-12-20",
        "zarzad_funkcje": ["PREZES ZARZĄDU"],
        "pkd_opis": "DZIAŁALNOŚĆ FRYZJERSKA",
    },
}
S2 = {
    "typ": "rekrutacja",
    "data": "2026-12-16",
    "zrodlo": "https://firma.pl/kariera",
    "opis": "szuka specjalisty ds. marketingu",
    "firma": {"nazwa": FIRMA_NORAL["nazwa"], "nip": "952-229-03-90", "woj": "MAZOWIECKIE"},
}
FUND = {
    **S1,
    "firma": {**FIRMA_NORAL, "nip": "5250000251", "nazwa": "FUNDACJA X"},
    "szczegoly": {**S1["szczegoly"], "forma": "FUNDACJA"},
}
SLASK = {**S1, "firma": {**FIRMA_NORAL, "nip": "7792142959", "woj": "ŚLĄSKIE"}}
S2B = {**S2, "zrodlo": "https://firma.pl/praca"}


def _klucz(sygnal, klucz):
    return {**sygnal, "_klucz": klucz}


def _po_dodaj():
    return [
        _klucz(S1, "nip:9522290390"),
        _klucz(S2, "nip:9522290390"),
        _klucz(FUND, "nip:5250000251"),
        _klucz(SLASK, "nip:7792142959"),
    ]


def _po_drugim_dodaj():
    return [*_po_dodaj(), _klucz(S2B, "nip:9522290390")]


def _ocena_icp_zkresy():
    return {
        "data": "2026-12-20",
        "zrodlo": "https://ezamowienia.gov.pl/mo-board/api/v1/notice/abc",
        "opis": "przetarg: Wykonanie strony internetowej gminy",
        "firma": {
            "nazwa": "Gmina Test",
            "nip": "5250000251",
            "miejscowosc": "WARSZAWA",
            "woj": "MAZOWIECKIE",
        },
        "kontakty": [],
        "szczegoly": {
            "numer": "2026/BZP 1/01",
            "cpv": ["72413000"],
            "rodzaj": "Services",
            "termin_ofert": None,
            "zamawiajacy": "Gmina Test",
            "przedmiot": "Wykonanie strony internetowej gminy",
            "forma": None,
        },
    }


def _ocena_icp_muzeum():
    return {
        "typ": "przetarg-ogloszenie",
        "data": "2026-12-18",
        "zrodlo": "https://ezamowienia.gov.pl/mo-board/api/v1/notice/muz",
        "opis": "przetarg: Sklep internetowy dla muzeum",
        "firma": {
            "nazwa": "Muzeum Test",
            "nip": "7792142959",
            "miejscowosc": "KRAKÓW",
            "woj": "MAZOWIECKIE",
        },
        "kontakty": [],
        "szczegoly": {
            "numer": "2026/BZP 2/02",
            "cpv": ["72212224"],
            "rodzaj": "Services",
            "termin_ofert": None,
            "zamawiajacy": "Muzeum Test",
            "przedmiot": "Sklep internetowy dla muzeum",
            "forma": None,
        },
    }


def _leady_cases():
    icp_test = {"proj/ICP.yaml": ICP_TEST.encode("utf-8")}
    sygnaly_a = _jsonl([S1, S2, FUND, SLASK, S1])
    sygnaly_b = _jsonl([*_po_dodaj(), S2, S2B])
    sygnaly_5 = _jsonl(_po_drugim_dodaj())

    yield ("leady: help", ["--help"], {}, b"")
    yield ("leady: krotka_pomoc", ["-h"], {}, b"")
    yield ("leady: help_dodaj", ["dodaj", "--help"], {}, b"")
    yield ("leady: help_kontakt", ["kontakt", "--help"], {}, b"")
    yield ("leady: help_powod", ["powod", "--help"], {}, b"")
    yield ("leady: help_ocen", ["ocen", "--help"], {}, b"")
    yield ("leady: brak_polecenia", [], {}, b"")
    yield ("leady: zle_polecenie", ["xyz"], {}, b"")
    yield ("leady: dodaj_brak_argumentow", ["dodaj"], {}, b"")
    yield ("leady: dodaj_tylko_projekt", ["dodaj", "proj"], {}, b"")
    yield ("leady: ocen_zly_top", ["ocen", "proj", "--top", "x"], {}, b"")
    yield ("leady: ocen_nieznana_opcja", ["ocen", "proj", "--zle"], {}, b"")
    yield ("leady: ocen_brak_icp", ["ocen", "proj"], {}, b"")

    yield (
        "leady: dodaj",
        ["dodaj", "proj", "s.jsonl"],
        {**icp_test, "s.jsonl": sygnaly_a},
        b"",
    )
    yield (
        "leady: dodaj_deduplikacja_i_surowe",
        ["dodaj", "proj", "proj/sygnaly.jsonl"],
        {**icp_test, "proj/sygnaly.jsonl": sygnaly_b},
        b"",
    )
    yield (
        "leady: dodaj_ten_sam_plik",
        ["dodaj", "proj", "s.jsonl", "proj/sygnaly.jsonl"],
        {**icp_test, "s.jsonl": sygnaly_a},
        b"",
    )
    yield (
        "leady: dodaj_pomija_brak_typu_i_firmy",
        ["dodaj", "proj", "s.jsonl"],
        {
            **icp_test,
            "s.jsonl": _jsonl(
                [
                    {"data": "2026-12-20", "firma": {"nazwa": "BEZ TYPU"}},
                    {"typ": "news", "data": "2026-12-20"},
                    {"typ": "news", "data": "2026-12-20", "firma": {}},
                    {"typ": "news", "data": "2026-12-20", "firma": {"nazwa": "OK"}},
                ]
            ),
        },
        b"",
    )
    yield (
        "leady: dodaj_klucze_krs_www_nazwa",
        ["dodaj", "proj", "s.jsonl"],
        {
            **icp_test,
            "s.jsonl": _jsonl(
                [
                    {"typ": "krs-wpis", "firma": {"krs": "0000123456"}},
                    {"typ": "news", "firma": {"www": "https://www.Firma.PL/kontakt"}},
                    {"typ": "news", "firma": {"nazwa": "Żółć & Spółka!!"}},
                    {"typ": "news", "firma": {"nazwa": "A" * 70}},
                ]
            ),
        },
        b"",
    )
    yield (
        "leady: ocen_monitoring_pierwszy",
        ["ocen", "proj", "--top", "10", "--monitoring"],
        {**icp_test, "proj/sygnaly.jsonl": sygnaly_5},
        b"",
    )
    yield (
        "leady: ocen_monitoring_kolejny",
        ["ocen", "proj", "--top", "10", "--monitoring"],
        {
            **icp_test,
            "proj/sygnaly.jsonl": sygnaly_5,
            "proj/baza.json": _json({"nip:9522290390": "2026-12-20"}),
            "proj/powody.json": _json({"nip:9522290390": "nowa firma bez strony, szuka marketingowca"}),
        },
        b"",
    )
    yield (
        "leady: ocen_bez_monitoringu_z_baza",
        ["ocen", "proj", "--top", "10"],
        {
            **icp_test,
            "proj/sygnaly.jsonl": sygnaly_5,
            "proj/baza.json": _json({"nip:9522290390": "2026-12-20"}),
        },
        b"",
    )
    yield (
        "leady: ocen_poza_oknem",
        ["ocen", "proj", "--top", "10"],
        {
            **icp_test,
            "proj/sygnaly.jsonl": _jsonl(
                [
                    _klucz({**S1, "data": "2026-09-29"}, "nip:9522290390"),
                    _klucz({**S2, "data": "2026-09-25"}, "nip:9522290390"),
                    _klucz({**FUND, "data": "2026-09-29"}, "nip:5250000251"),
                    _klucz({**SLASK, "data": "2026-09-29"}, "nip:7792142959"),
                ]
            ),
        },
        b"",
    )
    yield (
        "leady: ocen_brak_sygnalow",
        ["ocen", "proj"],
        icp_test,
        b"",
    )
    yield (
        "leady: powod",
        ["powod", "proj", "nip:9522290390", "  nowa firma bez strony, szuka marketingowca \n"],
        {"proj/powody.json": _json({"inny": "stary"})},
        b"",
    )
    yield (
        "leady: kontakt",
        ["kontakt", "proj", "strona.json"],
        {
            "strona.json": _json(
                {
                    "domena": "firma.pl",
                    "url": "https://firma.pl",
                    "emaile": [{"email": "biuro@firma.pl", "rodzaj": "ogolny", "zrodlo": "https://firma.pl/kontakt"}],
                    "telefony": [{"numer": "+48 221 234 567", "zrodlo": "https://firma.pl/kontakt"}],
                    "formularz": "https://firma.pl/formularz",
                    "kariera": None,
                    "technologie": ["next"],
                    "nip": ["9522290390", "5250000251"],
                    "social": {"linkedin": "https://linkedin.com/company/firma"},
                    "adres": {"tekst": "ul. Prosta 1, 00-001 Warszawa"},
                    "odcisk": "abc123",
                    "pominiete": "x",
                }
            )
        },
        b"",
    )
    yield (
        "leady: kontakt_scala",
        ["kontakt", "proj", "strona.json"],
        {
            "proj/kontakty.json": _json(
                {"www:inna.pl": {"domena": "inna.pl", "url": "https://inna.pl", "email": None}}
            ),
            "strona.json": _json(
                {
                    "domena": "firma.pl",
                    "url": "https://firma.pl",
                    "emaile": [],
                    "telefony": [],
                    "formularz": None,
                    "kariera": None,
                    "technologie": [],
                    "nip": ["9522290390"],
                    "social": {},
                    "adres": None,
                    "odcisk": "abc",
                }
            ),
        },
        b"",
    )

    # test_leads_scoring_dedupe_and_monitoring: kontakty z kontakty.json, sortowanie, www z domeny
    s_alfa = {
        "typ": "krs-nowa-firma",
        "data": "2026-12-20",
        "zrodlo": "https://api-krs.ms.gov.pl/api/krs/OdpisAktualny/0000000001?rejestr=P&format=json",
        "opis": "zarejestrowana w KRS 2026-12-20 (sp. z o.o.): doradztwo",
        "firma": {
            "nazwa": "ALFA SPÓŁKA AKCYJNA",
            "nip": "9522290390",
            "woj": "MAZOWIECKIE",
            "miejscowosc": "KRAKÓW",
            "www": "https://www.alfa.pl",
        },
        "kontakty": [
            {"typ": "email", "wartosc": "anna@alfa.pl", "rodzaj": "osobowy", "zrodlo": "s1"},
            {"typ": "email", "wartosc": "sprzedaz@alfa.pl", "rodzaj": "rolowy", "zrodlo": "s2"},
            {"typ": "email", "wartosc": "biuro@alfa.pl", "rodzaj": "ogolny", "zrodlo": "s3"},
        ],
        "szczegoly": {"forma": "SPÓŁKA AKCYJNA"},
    }
    s_beta = {
        "typ": "krs-nowa-firma",
        "data": "2026-12-20",
        "zrodlo": "https://api-krs.ms.gov.pl/api/krs/OdpisAktualny/0000000002?rejestr=P&format=json",
        "opis": "zarejestrowana w KRS 2026-12-20 (sp. z o.o.): handel",
        "firma": {
            "nazwa": "BETA SPÓŁKA Z OGRANICZONĄ ODPOWIEDZIALNOŚCIĄ",
            "nip": "5250000251",
            "woj": "MAZOWIECKIE",
            "miejscowosc": "RADOM",
        },
        "kontakty": [],
        "szczegoly": {"forma": "SPÓŁKA Z OGRANICZONĄ ODPOWIEDZIALNOŚCIĄ"},
    }
    s_gamma = {
        "typ": "krs-nowa-firma",
        "data": "2026-12-20",
        "zrodlo": "https://api-krs.ms.gov.pl/api/krs/OdpisAktualny/0000000003?rejestr=P&format=json",
        "opis": "zarejestrowana w KRS 2026-12-20 (sp. z o.o.): usługi",
        "firma": {
            "nazwa": "GAMMA SPÓŁKA Z OGRANICZONĄ ODPOWIEDZIALNOŚCIĄ",
            "nip": "7792142959",
            "woj": "MAZOWIECKIE",
            "miejscowosc": "PŁOCK",
            "www": "https://www.gamma.pl",
        },
        "kontakty": [{"typ": "telefon", "wartosc": "+48 601 234 567", "zrodlo": "s4"}],
        "szczegoly": {"forma": "SPÓŁKA Z OGRANICZONĄ ODPOWIEDZIALNOŚCIĄ"},
    }
    yield (
        "leady: ocen_kontakty_i_sortowanie",
        ["ocen", "proj", "--top", "10"],
        {
            "proj/ICP.yaml": ICP_KONTAKTY.encode("utf-8"),
            "proj/sygnaly.jsonl": _jsonl(
                [
                    _klucz(s_alfa, "nip:9522290390"),
                    _klucz(s_beta, "nip:5250000251"),
                    _klucz(s_gamma, "nip:7792142959"),
                ]
            ),
            "proj/kontakty.json": _json(
                {
                    "www:alfa.pl": {
                        "domena": "alfa.pl",
                        "emaile": [{"email": "anna@alfa.pl", "rodzaj": "osobowy", "zrodlo": "kt"}],
                        "telefony": [{"numer": "+48 221 234 567", "zrodlo": "kt"}],
                        "formularz": "https://alfa.pl/formularz",
                    }
                }
            ),
        },
        b"",
    )
    s_delta = {
        "typ": "krs-nowa-firma",
        "data": "2026-12-20",
        "zrodlo": "https://api-krs.ms.gov.pl/api/krs/OdpisAktualny/0000000005?rejestr=P&format=json",
        "opis": "zarejestrowana w KRS 2026-12-20 (sp. z o.o.): usługi",
        "firma": {
            "nazwa": "DELTA SPÓŁKA Z OGRANICZONĄ ODPOWIEDZIALNOŚCIĄ",
            "nip": "7010001453",
            "woj": "MAZOWIECKIE",
            "miejscowosc": "GDAŃSK",
        },
        "kontakty": [],
        "szczegoly": {"forma": "SPÓŁKA Z OGRANICZONĄ ODPOWIEDZIALNOŚCIĄ"},
    }
    yield (
        "leady: ocen_www_i_formularz_z_kontaktow",
        ["ocen", "proj", "--top", "10"],
        {
            "proj/ICP.yaml": ICP_KONTAKTY.encode("utf-8"),
            "proj/sygnaly.jsonl": _jsonl([_klucz(s_delta, "nip:7010001453")]),
            "proj/kontakty.json": _json(
                {
                    "nip:7010001453": {
                        "domena": "delta.pl",
                        "formularz": "https://delta.pl/form",
                    }
                }
            ),
        },
        b"",
    )

    # test_icp_counts_only_checkable_criteria i test_icp_example_end_to_end_keeps_best_leads
    krs_it = {
        "typ": "krs-nowa-firma",
        "data": "2026-12-20",
        "zrodlo": "https://api-krs.ms.gov.pl/api/krs/OdpisAktualny/0001269879?rejestr=P&format=json",
        "opis": "zarejestrowana w KRS 2026-12-20 (sp. z o.o.): działalność programistyczna (PKD 62.01.Z)",
        "firma": {
            "nazwa": "NOWA IT SPÓŁKA Z OGRANICZONĄ ODPOWIEDZIALNOŚCIĄ",
            "nip": "9522290390",
            "krs": "0001269879",
            "woj": "MAZOWIECKIE",
            "miejscowosc": "WARSZAWA",
            "pkd": "62.01.Z",
            "pkd_inne": [],
        },
        "kontakty": [],
        "szczegoly": {
            "forma": "SPÓŁKA Z OGRANICZONĄ ODPOWIEDZIALNOŚCIĄ",
            "pkd_opis": "DZIAŁALNOŚĆ PROGRAMISTYCZNA",
        },
    }
    krs_likwidacja = {
        "typ": "krs-wpis",
        "data": "2026-12-20",
        "zrodlo": "https://api-krs.ms.gov.pl/api/krs/OdpisAktualny/0000000004?rejestr=P&format=json",
        "opis": "spółka w likwidacji",
        "firma": {
            "nazwa": "LIKWIDATOR SPÓŁKA Z OGRANICZONĄ ODPOWIEDZIALNOŚCIĄ",
            "nip": "6340001450",
            "woj": "MAZOWIECKIE",
            "pkd": "62.01.Z",
            "pkd_inne": [],
        },
        "kontakty": [],
        "szczegoly": {"forma": "SPÓŁKA Z OGRANICZONĄ ODPOWIEDZIALNOŚCIĄ"},
    }
    przetarg_gmina = _ocena_icp_zkresy()
    przetarg_gmina["typ"] = "przetarg-ogloszenie"
    przetarg_muzeum = _ocena_icp_muzeum()
    pliki_icp = {
        "proj/ICP.yaml": ICP_PRZYKLAD.encode("utf-8"),
        "proj/sygnaly.jsonl": _jsonl(
            [
                _klucz(krs_it, "nip:9522290390"),
                _klucz(przetarg_gmina, "nip:5250000251"),
                _klucz(przetarg_muzeum, "nip:7792142959"),
                _klucz(krs_likwidacja, "nip:6340001450"),
            ]
        ),
    }
    yield ("leady: ocen_przykladowy_icp", ["ocen", "proj", "--top", "10"], pliki_icp, b"")
    yield ("leady: ocen_przykladowy_icp_top1", ["ocen", "proj", "--top", "1"], pliki_icp, b"")
    yield ("leady: ocen_przykladowy_icp_top_ujemny", ["ocen", "proj", "--top", "-1"], pliki_icp, b"")


# ----------------------------------------------------------- nowe_wersje.py

MANIFEST = """hermes:
  repo: https://github.com/NousResearch/hermes-agent
  tag: v2026.9.24
narzedzia:
  agent-browser:
    wersja: 0.43.0
    pliki:
      linux-x64:
        url: https://github.com/vercel-labs/agent-browser/releases/download/v0.43.0/agent-browser-linux-x64
  ffmpeg:
    wersja: 9.0.2
    pliki:
      linux-x64:
        url: https://github.com/BtbN/FFmpeg-Builds/releases/download/autobuild-2026-09-30-13-08/f
  chrome-komputer:
    wersja: 156.0.8078.47
    pliki:
      linux-x64:
        url: https://storage.googleapis.com/chrome-for-testing-public/156.0.8078.47/linux64/c.zip
"""

ZLECENIA = "# Zlecenia dla Claude Code\n\n- [x] 2026-11-14 · stare · po co · plik\n"


def _nowe_cases():
    yield ("nowe_wersje: help", ["--help"], {}, b"")
    yield ("nowe_wersje: krotka_pomoc", ["-h"], {}, b"")
    yield ("nowe_wersje: brak_wartosci_repo", ["--repo"], {}, b"")
    yield ("nowe_wersje: repo_nie_istnieje", ["--repo", "brak", "--pokaz"], {}, b"")
    yield (
        "nowe_wersje: brak_manifestu",
        ["--repo", "repo", "--pokaz"],
        {"repo/vendor/opis.txt": b"to nie manifest\n"},
        b"",
    )
    yield (
        "nowe_wersje: manifest_bez_zlecen",
        ["--repo", "repo", "--pokaz"],
        {
            "repo/vendor/natywne.yaml": MANIFEST.encode("utf-8"),
            "repo/infra/node/package.json": _json({"dependencies": {"sharp": "0.35.4"}}),
        },
        b"",
    )
    yield (
        "nowe_wersje: zlecenia_bez_manifestu",
        ["--repo", "repo", "--pokaz"],
        {"dane/jarvo/missions/DLA-CLAUDE.md": ZLECENIA.encode("utf-8")},
        b"",
    )
    puste = {
        "repo/vendor/natywne.yaml": b"narzedzia: {}\n",
        "dane/jarvo/missions/DLA-CLAUDE.md": ZLECENIA.encode("utf-8"),
    }
    yield ("nowe_wersje: puste_narzedzia_pokaz", ["--repo", "repo", "--pokaz"], puste, b"")
    yield ("nowe_wersje: puste_narzedzia_cisza", ["--repo", "repo"], puste, b"")
    yield (
        "nowe_wersje: stan_uszkodzony",
        ["--repo", "repo", "--pokaz"],
        {**puste, "dane/jarvo/state/nowe-wersje.json": b'{"zgloszone":'},
        b"",
    )
    yield (
        "nowe_wersje: stan_z_zgloszonymi",
        ["--repo", "repo", "--pokaz"],
        {
            **puste,
            "dane/jarvo/state/nowe-wersje.json": _json(
                {
                    "sprawdzone": "2026-12-20T10:00:00",
                    "zgloszone": {"agent-browser": "0.44.0", "hermes": "v2026.9.24"},
                    "dodatkowe": 1,
                }
            ),
        },
        b"",
    )
    yield (
        "nowe_wersje: manifest_z_narzedziami_bez_zlecen",
        ["--repo", "repo", "--pokaz"],
        {"repo/vendor/natywne.yaml": MANIFEST.encode("utf-8")},
        b"",
    )


def przypadki():
    yield from _leady_cases()
    yield from _nowe_cases()
