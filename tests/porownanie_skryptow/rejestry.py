"""Przypadki porównania skryptów rejestrów: ceidg, krs i przetargi (bez zewnętrznych usług).

Każdy przypadek to (nazwa, argv bez nazwy skryptu, pliki w bieżącym katalogu, stdin).
Odpowiedzi HTTP są w pamięci `lowca_lib` (`home/.cache/jarvo-lowca/http/...`), więc oba
programy czytają te same pliki zamiast łączyć się z siecią. Ścieżki są względne.
"""

from __future__ import annotations

import copy
import datetime as dt
import hashlib
import json
import urllib.parse

# ---------------------------------------------------------------- wspólne

def _json(wartosc) -> bytes:
    return json.dumps(wartosc, ensure_ascii=False).encode("utf-8")


def _cache(metoda: str, url: str, wartosc, dane=None) -> dict[str, bytes]:
    body = b"" if dane is None else json.dumps(dane).encode("utf-8")
    h = hashlib.sha256(f"{metoda} {url}".encode("utf-8") + body).hexdigest()[:32]
    tresc = json.dumps(wartosc, ensure_ascii=False)
    plik = json.dumps({"kod": 200, "tresc": tresc}, ensure_ascii=False).encode("utf-8")
    return {f"home/.cache/jarvo-lowca/http/{h[:2]}/{h}.json": plik}


def _get(url: str, wartosc) -> dict[str, bytes]:
    return _cache("GET", url, wartosc)


def _post(url: str, dane, wartosc) -> dict[str, bytes]:
    return _cache("POST", url, wartosc, dane)


# ---------------------------------------------------------------- ceidg

CEIDG_API = "https://dane.biznes.gov.pl/api/ceidg/v3"
ID1, ID2, ID3 = (
    "9D2531B1-6DED-4538-95EA-22FF2C7D2E20",
    "6976CDA9-521A-44BE-9216-8EB1B459A68F",
    "31F87519-9395-4FCF-8E19-6D5C0522FA7A",
)


def _adres(miasto="Gliwice"):
    return {
        "ulica": "ul. Prywatna",
        "budynek": "7",
        "lokal": "3",
        "miasto": miasto,
        "wojewodztwo": "ŚLĄSKIE",
        "powiat": "Gliwice",
        "gmina": "Gliwice",
        "kraj": "PL",
        "kod": "44-100",
        "terc": "2466011",
        "simc": "0940139",
    }


def _lista_wpis(id_, nazwa, start):
    return {
        "id": id_,
        "nazwa": nazwa,
        "adresDzialalnosci": _adres(),
        "wlasciciel": {"imie": "Janina", "nazwisko": "Testowa", "nip": "6312345678", "regon": "123456785"},
        "dataRozpoczecia": start,
        "status": "AKTYWNY",
        "link": f"{CEIDG_API}/firma/{id_}",
    }


def _pelny(id_, nazwa, start, kod="4331Z", inne="4334Z", email=None, telefon=None, www=None, nip="5250000251"):
    f = _lista_wpis(id_, nazwa, start)
    f["wlasciciel"] = {"imie": "Janina", "nazwisko": "Testowa", "nip": nip, "regon": "123456785", "pesel": "85010112345"}
    f.update(
        {
            "adresKorespondencyjny": {"ulica": "ul. Domowa", "budynek": "1", "miasto": "Zabrze"},
            "adresyDzialalnosciDodatkowe": [{"ulica": "ul. Domowa", "miasto": "Bytom"}],
            "obywatelstwa": [{"symbol": "UA", "kraj": "Ukraina"}],
            "rokPkd": "2007",
            "pkd": [{"kod": kod, "nazwa": "Tynkowanie"}, {"kod": inne, "nazwa": "Inne roboty"}],
            "pkdGlowny": {"kod": kod, "nazwa": "Tynkowanie"},
            "telefon": telefon,
            "email": email,
            "www": www,
            "adresDoreczenElektronicznych": "AE:PL-12345-67890",
            "innaFormaKonaktu": "signal: 600 700 800",
            "wspolnoscMajatkowa": 1,
            "dataZgonu": None,
            "pesel": "85010112345",
            "zakazy": [{"typ": "zakaz prowadzenia", "opis": "zakaz prowadzenia działalności"}],
            "upadlosci": [{"rodzajInformacji": "upadłość", "imie": "Syndyk", "nazwisko": "Syndyk"}],
            "zarzadcaSukcesyjny": {"imie": "Zarządca", "nazwisko": "Zarządca", "telefon": "600 700 801"},
            "kwalifikacjeZawodowe": [{"zawod": "tynkarz", "wydanyPrzez": "dyplom"}],
        }
    )
    return f


PELNE = {
    ID1.lower(): _pelny(
        ID1,
        "TYNK-MISTRZ USŁUGI REMONTOWE",
        "2026-09-20",
        email="Biuro@Tynk-Mistrz.pl",
        telefon="601-234-567",
        www="WWW.TYNK-MISTRZ.PL",
        nip="5250000251",
    ),
    ID2.lower(): _pelny(
        ID2,
        "MALARZ GLIWICE",
        "2015-03-01",
        kod="4334Z",
        email="malarz.gliwice@gmail.com",
        nip="9510001003",
    ),
    ID3.lower(): _pelny(ID3, "STARE REMONTY", "2009-01-10", inne="4399Z", nip="7792142959"),
}


def _odpowiedz_ceidg() -> dict[str, bytes]:
    return {"odpowiedz.json": _json({"firma": list(PELNE.values())})}


def _planowana_ceidg() -> dict[str, bytes]:
    f = _pelny(ID1, "NOWA FIRMA REMONTOWA", "2026-12-25", email="biuro@nowa.pl", telefon="601 222 333")
    f["status"] = "OCZEKUJE_NA_ROZPOCZECIE_DZIALANOSCI"
    return {"planowana.json": _json({"firma": [f]})}


def _ceidg_cases():
    plik = _odpowiedz_ceidg()
    yield ("ceidg: help", ["--help"], {}, b"")
    yield ("ceidg: krotka_pomoc", ["-h"], {}, b"")
    yield ("ceidg: szukaj_help", ["szukaj", "--help"], {}, b"")
    yield ("ceidg: firma_help", ["firma", "--help"], {}, b"")
    yield ("ceidg: sprawdz_help", ["sprawdz", "--help"], {}, b"")
    yield ("ceidg: brak_polecenia", [], {}, b"")
    yield ("ceidg: zle_polecenie", ["zle"], {}, b"")
    yield ("ceidg: zle_srodowisko", ["szukaj", "--srodowisko", "zle"], {}, b"")
    yield ("ceidg: brak_wartosci_nip", ["firma", "--nip", "--json"], {}, b"")
    yield ("ceidg: nadmiarowe", ["szukaj", "--", "--zly"], {}, b"")
    yield ("ceidg: zly_limit", ["szukaj", "--miasto", "Gliwice", "--limit", "x"], {}, b"")
    yield ("ceidg: limit_zero", ["szukaj", "--miasto", "Gliwice", "--limit", "0"], {}, b"")
    yield ("ceidg: pkd_niepelny", ["szukaj", "--pkd", "43", "--miasto", "Gliwice"], {}, b"")
    yield ("ceidg: status_sam", ["szukaj", "--status", "AKTYWNY"], {}, b"")
    yield ("ceidg: status_zly", ["szukaj", "--miasto", "Gliwice", "--status", "CZYNNY"], {}, b"")
    yield ("ceidg: zla_data", ["szukaj", "--miasto", "Gliwice", "--od-daty", "5.10.2026"], {}, b"")
    yield ("ceidg: zla_woj", ["szukaj", "--miasto", "Gliwice", "--woj", "ZLE"], {}, b"")
    yield ("ceidg: brak_tokenu_szukaj", ["szukaj", "--pkd", "43.31.Z", "--miasto", "Gliwice"], {}, b"")
    yield ("ceidg: brak_tokenu_firma", ["firma", "--nip", "5250000251"], {}, b"")
    yield ("ceidg: brak_tokenu_sprawdz", ["sprawdz"], {}, b"")
    yield ("ceidg: zly_nip", ["firma", "--nip", "5250000252"], {}, b"")
    yield ("ceidg: zly_regon", ["firma", "--regon", "123"], {}, b"")
    yield ("ceidg: zly_id", ["firma", "--id", "../raporty"], {}, b"")
    yield ("ceidg: firma_bez_argumentu", ["firma"], {}, b"")
    yield ("ceidg: z_pliku_szukaj_pkd", ["szukaj", "--z-pliku", "odpowiedz.json", "--pkd", "43.34.Z"], plik, b"")
    yield (
        "ceidg: z_pliku_szukaj_miasto_woj",
        ["szukaj", "--z-pliku", "odpowiedz.json", "--miasto", "gliwice", "--woj", "śląskie"],
        plik,
        b"",
    )
    yield (
        "ceidg: z_pliku_szukaj_status",
        ["szukaj", "--z-pliku", "odpowiedz.json", "--miasto", "Gliwice", "--status", "WYKRESLONY"],
        plik,
        b"",
    )
    yield (
        "ceidg: z_pliku_szukaj_limit_o",
        ["szukaj", "--z-pliku", "odpowiedz.json", "--pkd", "43.34.Z", "--limit", "1", "-o", "sygnaly.jsonl"],
        plik,
        b"",
    )
    yield ("ceidg: z_pliku_firma_json", ["firma", "--z-pliku", "odpowiedz.json", "--json"], plik, b"")
    yield ("ceidg: z_pliku_firma_tekst", ["firma", "--z-pliku", "odpowiedz.json"], plik, b"")
    yield (
        "ceidg: z_pliku_firma_o",
        ["firma", "--z-pliku", "odpowiedz.json", "-o", "firmy.jsonl"],
        plik,
        b"",
    )
    yield (
        "ceidg: z_pliku_planowana",
        [
            "szukaj",
            "--z-pliku",
            "planowana.json",
            "--pkd",
            "43.31.Z",
            "--status",
            "OCZEKUJE_NA_ROZPOCZECIE_DZIALANOSCI",
        ],
        _planowana_ceidg(),
        b"",
    )
    yield ("ceidg: z_pliku_brak", ["szukaj", "--z-pliku", "brak.json", "--miasto", "X"], {}, b"")


# ---------------------------------------------------------------- krs

KRS_API = "https://api-krs.ms.gov.pl/api"
ODPIS = {
    "naglowekA": {
        "numerKRS": "0001269879",
        "dataRejestracjiWKRS": "29.09.2026",
        "dataOstatniegoWpisu": "29.09.2026",
    },
    "dane": {
        "dzial1": {
            "danePodmiotu": {
                "formaPrawna": "SPÓŁKA Z OGRANICZONĄ ODPOWIEDZIALNOŚCIĄ",
                "identyfikatory": {"nip": "9522290390", "regon": "54216"},
                "nazwa": "NORAL SPÓŁKA Z OGRANICZONĄ ODPOWIEDZIALNOŚCIĄ",
            },
            "siedzibaIAdres": {
                "siedziba": {"wojewodztwo": "MAZOWIECKIE", "miejscowosc": "WARSZAWA"},
                "adres": {
                    "ulica": "UL. PROSTA",
                    "nrDomu": "1",
                    "kodPocztowy": "00-001",
                    "poczta": "WARSZAWA",
                },
                "adresPocztyElektronicznej": "BIURO@NORAL.COM.PL",
            },
            "kapital": {"wysokoscKapitaluZakladowego": {"wartosc": "5000,00", "waluta": "PLN"}},
        },
        "dzial2": {
            "reprezentacja": {
                "sklad": [
                    {"nazwisko": {"nazwiskoICzlon": "K***"}, "funkcjaWOrganie": "PREZES ZARZĄDU"}
                ]
            }
        },
        "dzial3": {
            "przedmiotDzialalnosci": {
                "przedmiotPrzewazajacejDzialalnosci": [
                    {
                        "opis": "DZIAŁALNOŚĆ FRYZJERSKA",
                        "kodDzial": "96",
                        "kodKlasa": "21",
                        "kodPodklasa": "Z",
                    }
                ],
                "przedmiotPozostalejDzialalnosci": [
                    {"kodDzial": "47", "kodKlasa": "91", "kodPodklasa": "Z"}
                ],
            }
        },
    },
}


def _odpis(nr, data_rej="29.09.2026"):
    o = copy.deepcopy(ODPIS)
    o["naglowekA"]["numerKRS"] = f"{int(nr):010d}"
    o["naglowekA"]["dataRejestracjiWKRS"] = data_rej
    return o


def _krs_odpis_url(nr, rejestr):
    return f"{KRS_API}/krs/OdpisAktualny/{int(nr):010d}?rejestr={rejestr}&format=json"


def _krs_biuletyn_url(data):
    return f"{KRS_API}/Krs/Biuletyn/{data}"


def _krs_cases():
    yield ("krs: help", ["--help"], {}, b"")
    yield ("krs: odpis_help", ["odpis", "--help"], {}, b"")
    yield ("krs: biuletyn_help", ["biuletyn", "--help"], {}, b"")
    yield ("krs: brak_polecenia", [], {}, b"")
    yield ("krs: zle_polecenie", ["zle"], {}, b"")
    yield ("krs: odpis_brak_krs", ["odpis"], {}, b"")
    yield ("krs: biuletyn_brak_daty", ["biuletyn"], {}, b"")
    yield ("krs: biuletyn_zly_limit", ["biuletyn", "2026-09-29", "--limit", "x"], {}, b"")
    yield ("krs: odpis_nadmiarowe", ["odpis", "1", "--zle"], {}, b"")

    pliki_101 = _get(_krs_odpis_url(101, "P"), {"odpis": _odpis(101)})
    yield ("krs: odpis_tekst", ["odpis", "101"], pliki_101, b"")
    yield ("krs: odpis_json", ["odpis", "101", "--json"], pliki_101, b"")

    pliki_s = {}
    pliki_s.update(_get(_krs_odpis_url(101, "P"), None))
    pliki_s.update(_get(_krs_odpis_url(101, "S"), {"odpis": _odpis(101)}))
    yield ("krs: odpis_z_rejestru_s", ["odpis", "101", "--json"], pliki_s, b"")

    pliki_999 = {}
    pliki_999.update(_get(_krs_odpis_url(999, "P"), None))
    pliki_999.update(_get(_krs_odpis_url(999, "S"), None))
    yield ("krs: odpis_brak_w_rejestrach", ["odpis", "999"], pliki_999, b"")

    pliki_101_102 = {}
    pliki_101_102.update(_get(_krs_odpis_url(101, "P"), {"odpis": _odpis(101)}))
    pliki_101_102.update(_get(_krs_odpis_url(102, "P"), {"odpis": _odpis(102)}))
    yield ("krs: odpis_wiele", ["odpis", "101", "102"], pliki_101_102, b"")

    pliki_b = _get(_krs_biuletyn_url("2026-09-29"), ["100", "101", "102"])
    pliki_b.update(_get(_krs_odpis_url(100, "P"), {"odpis": _odpis(100, "01.01.2020")}))
    pliki_b.update(_get(_krs_odpis_url(101, "P"), {"odpis": _odpis(101)}))
    pliki_b.update(_get(_krs_odpis_url(102, "P"), {"odpis": _odpis(102)}))
    yield ("krs: biuletyn_nowe", ["biuletyn", "2026-09-29", "--nowe", "--limit", "50"], pliki_b, b"")
    yield (
        "krs: biuletyn_filtry",
        ["biuletyn", "2026-09-29", "--pkd", "96", "--woj", "PL14", "--limit", "50"],
        pliki_b,
        b"",
    )
    yield (
        "krs: biuletyn_brak_pkd",
        ["biuletyn", "2026-09-29", "--pkd", "62", "--limit", "50"],
        pliki_b,
        b"",
    )
    yield ("krs: biuletyn_limit", ["biuletyn", "2026-09-29", "--limit", "1"], pliki_b, b"")
    yield (
        "krs: biuletyn_nowe_limit",
        ["biuletyn", "2026-09-29", "--nowe", "--limit", "1"],
        pliki_b,
        b"",
    )
    yield ("krs: biuletyn_plik", ["biuletyn", "2026-09-29", "-o", "sygnaly.jsonl"], pliki_b, b"")
    yield ("krs: biuletyn_pusty", ["biuletyn", "2026-09-29"], _get(_krs_biuletyn_url("2026-09-29"), []), b"")


# ---------------------------------------------------------------- przetargi

BZP = "https://ezamowienia.gov.pl/mo-board/api/v1/notice"
TED = "https://api.ted.europa.eu/v3/notices/search"
MAX_BZP = 500
OGL = {
    "noticeType": "TenderResultNotice",
    "publicationDate": "2026-09-28T03:33:47Z",
    "noticeNumber": "2026/BZP 1/01",
    "orderObject": "Dostawa systemu kinowego",
    "cpvCode": "38652000-0 (Projektory),72000000-5 (Usługi IT)",
    "orderType": "Delivery",
    "organizationName": "Centrum Kultury ZAMEK",
    "organizationNationalId": "7781019907",
    "organizationCity": "Poznań",
    "organizationProvince": "PL30",
    "objectId": "abc",
    "htmlBody": "<p>treść</p>",
    "contractors": [
        {
            "contractorName": "Cine Project Polska sp. z o.o.",
            "contractorNationalId": "NIP: 779-21-42-959",
            "contractorCity": "Przeźmierowo",
            "contractorProvince": "PL30",
        }
    ],
}


def _bzp_url(rodzaj, dzien, nast, woj=None, fraza=None):
    q = (
        f"{BZP}?NoticeType={rodzaj}&PublicationDateFrom={dzien}"
        f"&PublicationDateTo={nast}&PageSize={MAX_BZP}"
    )
    if woj:
        q += f"&OrganizationProvince={woj}"
    if fraza:
        q += f"&OrderObject={urllib.parse.quote(fraza)}"
    return q


def _nast(dzien):
    return (dt.date.fromisoformat(dzien) + dt.timedelta(days=1)).isoformat()


def _ted_dane(od, do, cpv=(), kraj="POL"):
    warunki = [
        f"buyer-country={kraj}",
        f"publication-date>={od.replace('-', '')}",
        f"publication-date<={do.replace('-', '')}",
    ]
    if cpv:
        warunki.append(
            "(" + " OR ".join(f"classification-cpv={p.ljust(8, '0')}" for p in cpv) + ")"
        )
    return {
        "query": " AND ".join(warunki),
        "limit": 250,
        "page": 1,
        "fields": [
            "publication-number",
            "notice-title",
            "buyer-name",
            "publication-date",
            "classification-cpv",
            "notice-type",
            "deadline-receipt-tender-date-lot",
            "links",
        ],
    }


def _przetargi_cases():
    yield ("przetargi: help", ["--help"], {}, b"")
    yield ("przetargi: bzp_help", ["bzp", "--help"], {}, b"")
    yield ("przetargi: ted_help", ["ted", "--help"], {}, b"")
    yield ("przetargi: sprawdz_help", ["sprawdz", "--help"], {}, b"")
    yield ("przetargi: brak_polecenia", [], {}, b"")
    yield ("przetargi: zle_polecenie", ["zle"], {}, b"")
    yield ("przetargi: bzp_brak_od", ["bzp"], {}, b"")
    yield ("przetargi: bzp_zly_czas", ["bzp", "--od", "2026-09-28", "--czas", "x"], {}, b"")
    yield ("przetargi: sprawdz_brak_zrodla", ["sprawdz"], {}, b"")
    yield ("przetargi: sprawdz_zle_zrodlo", ["sprawdz", "zle"], {}, b"")

    dzien = "2026-09-28"
    nast = _nast(dzien)
    pliki_wyniki = _get(
        _bzp_url("TenderResultNotice", dzien, nast),
        [OGL, {**OGL, "publicationDate": "2026-09-29T00:10:00Z"}],
    )
    yield (
        "przetargi: bzp_wyniki",
        ["bzp", "--od", dzien, "--do", dzien, "--wyniki", "--cpv", "72"],
        pliki_wyniki,
        b"",
    )

    pliki_contract = _get(_bzp_url("ContractNotice", dzien, nast), [OGL])
    yield ("przetargi: bzp_ogloszenie", ["bzp", "--od", dzien, "--do", dzien], pliki_contract, b"")
    yield (
        "przetargi: bzp_cpv_nie_pasuje",
        ["bzp", "--od", dzien, "--do", dzien, "--cpv", "45"],
        pliki_contract,
        b"",
    )

    pliki_pelny = _get(
        _bzp_url("ContractNotice", dzien, nast),
        [{"objectId": "x"} for _ in range(MAX_BZP)],
    )
    for kod in (
        "PL02", "PL04", "PL06", "PL08", "PL10", "PL12", "PL14", "PL16",
        "PL18", "PL20", "PL22", "PL24", "PL26", "PL28", "PL30", "PL32",
    ):
        pliki_pelny.update(_get(_bzp_url("ContractNotice", dzien, nast, woj=kod), []))
    yield ("przetargi: bzp_pelny_dzien", ["bzp", "--od", dzien, "--do", dzien], pliki_pelny, b"")

    pliki_frazy = {}
    for d in ("2026-10-20", "2026-10-21", "2026-10-22"):
        nast_d = _nast(d)
        ogloszenie = {
            "objectId": f"o-{d}",
            "publicationDate": f"{d}T08:00:00Z",
            "orderObject": "Wdrożenie chatbota AI",
            "organizationName": "Gmina X",
            "cpvCode": "72000000-5 (Usługi informatyczne)",
        }
        for fraza in ("chatbot", "sztuczna inteligencja"):
            pliki_frazy.update(_get(_bzp_url("ContractNotice", d, nast_d, fraza=fraza), [ogloszenie]))
    yield (
        "przetargi: bzp_frazy",
        [
            "bzp", "--od", "2026-10-20", "--do", "2026-10-22",
            "--szukaj", "chatbot|sztuczna inteligencja",
        ],
        pliki_frazy,
        b"",
    )

    dzien_w = "2026-10-22"
    ogl_w = {
        "objectId": "w-1",
        "publicationDate": f"{dzien_w}T08:00:00Z",
        "orderObject": "Dostawa sprzętu",
        "htmlBody": "<p>System obsługuje <b>chatbot</b> dla klientów</p>",
        "organizationName": "Gmina Y",
    }
    pliki_wtresci = _get(_bzp_url("ContractNotice", dzien_w, _nast(dzien_w)), [ogl_w])
    yield (
        "przetargi: bzp_w_tresci",
        ["bzp", "--od", dzien_w, "--do", dzien_w, "--szukaj", "chatbot", "--w-tresci"],
        pliki_wtresci,
        b"",
    )

    pliki_woj = {}
    for kod, znacznik in (("PL14", "a"), ("PL24", "b")):
        ogl_wj = {
            "objectId": f"woj-{znacznik}",
            "publicationDate": f"{dzien}T08:00:00Z",
            "orderObject": "Usługa",
            "organizationName": f"Gmina {znacznik}",
            "organizationProvince": kod,
        }
        pliki_woj.update(_get(_bzp_url("ContractNotice", dzien, nast, woj=kod), [ogl_wj]))
    yield (
        "przetargi: bzp_woj",
        ["bzp", "--od", dzien, "--do", dzien, "--woj", "PL14,ŚLĄSKIE"],
        pliki_woj,
        b"",
    )

    yield (
        "przetargi: bzp_od_po_do",
        ["bzp", "--od", "2026-10-22", "--do", "2026-10-01"],
        {},
        b"",
    )
    yield (
        "przetargi: bzp_czas_zero",
        ["bzp", "--od", "2026-10-01", "--do", "2026-10-22", "--czas", "0"],
        {},
        b"",
    )
    yield (
        "przetargi: bzp_do_plik",
        ["bzp", "--od", "2026-10-22", "--do", "2026-10-01", "-o", "out.jsonl"],
        {},
        b"",
    )

    notice = {
        "publication-number": "123456-2026",
        "notice-title": {"pol": "Dostawa oprogramowania"},
        "buyer-name": {"pol": ["Gmina Test"]},
        "publication-date": "2026-09-01T10:00:00Z",
        "classification-cpv": ["72000000"],
        "notice-type": "contract",
        "deadline-receipt-tender-date-lot": ["2026-10-01T10:00:00Z"],
        "links": {},
    }
    pliki_ted = _post(
        TED,
        _ted_dane("2026-09-01", "2026-09-01", ["72"], "POL"),
        {"notices": [notice], "totalNoticeCount": 1},
    )
    yield (
        "przetargi: ted",
        ["ted", "--od", "2026-09-01", "--do", "2026-09-01", "--cpv", "72", "--kraj", "POL"],
        pliki_ted,
        b"",
    )
    yield (
        "przetargi: ted_plik",
        [
            "ted", "--od", "2026-09-01", "--do", "2026-09-01", "--cpv", "72",
            "--kraj", "POL", "-o", "ted.jsonl",
        ],
        pliki_ted,
        b"",
    )
    pliki_ted2 = _post(
        TED,
        _ted_dane("2026-09-01", "2026-09-01", [], "POL"),
        {"notices": [], "totalNoticeCount": 0},
    )
    yield (
        "przetargi: ted_brak_cpv",
        ["ted", "--od", "2026-09-01", "--do", "2026-09-01"],
        pliki_ted2,
        b"",
    )


def przypadki():
    yield from _ceidg_cases()
    yield from _krs_cases()
    yield from _przetargi_cases()
