"""Bigshort: codzienne trackery finansowania (trackery.py) na danych testowych, bez sieci."""

from __future__ import annotations

import datetime as dt
import json
import sqlite3
import sys
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "profiles" / "jarvo-bigshort" / "scripts"))
import okazje  # noqa: E402
import raport_rano  # noqa: E402
import trackery  # noqa: E402

DZIS = dt.date(2026, 11, 28)
PORTAL = "https://ec.europa.eu/info/funding-tenders/opportunities/portal/screen/opportunities"


def eu(typ: str, tytul: str, terminy: list[str], url: str, status: str = "31094502", **kw) -> dict:
    return {"reference": kw.pop("ref", url), "url": url, "summary": kw.pop("summary", tytul), "metadata": {
        "type": [typ], "title": [tytul], "status": [status], "deadlineDate": [f"{t}T23:59:00.000+0000" for t in terminy],
        "url": [url], **{k: [v] for k, v in kw.items()}}}


EU_1 = json.dumps({"totalResults": 150, "results": [
    eu("1", "EIC Accelerator Open", ["2027-03-10"], f"{PORTAL}/topic-details/HORIZON-EIC-2027-ACC-01",
       identifier="HORIZON-EIC-2027-ACC-01"),
    eu("1", "Carbon farming and soil health", ["2027-02-01"], f"{PORTAL}/topic-details/HORIZON-CL6-2027-01"),
    eu("8", "Parent topic", ["2026-12-15"], f"{PORTAL}/competitive-calls-cs/111", caName="AI Startups Open Call #2",
       identifier="DIGITAL-2026-X", budget="2000000", ref="111COMPETITIVE_CALLen"),
    # drugi nabór kaskadowy tego samego tematu: ten sam link, inny `reference`
    eu("8", "Parent topic", ["2027-01-20"], f"{PORTAL}/competitive-calls-cs/111", caName="Open Source LLM Tools Call",
       identifier="DIGITAL-2026-X", ref="222COMPETITIVE_CALLen"),
    eu("8", "Parent topic", ["2026-06-28"], f"{PORTAL}/competitive-calls-cs/112", caName="Cybersecurity SME Call"),
]})
EU_2 = json.dumps({"totalResults": 150, "results": [
    eu("8", "Parent topic", ["2026-12-02"], f"{PORTAL}/competitive-calls-cs/113",
       caName="Innovation Funding for Estonian AI Software Companies"),
    eu("1", "Generative AI for public services", ["2026-10-01", "2027-04-15"], f"{PORTAL}/topic-details/HORIZON-CL4-2027-AI",
       status="31094501", identifier="HORIZON-CL4-2027-AI"),
]})


def wiersz(nazwa: str, dzien: str | None, meta: str, zrodlo: str, klasa: str = "dl-row") -> str:
    data = f"<b>{dzien}</b><span>Mon</span>" if dzien else "<b>∞</b>"
    return (f'<li class="{klasa}"><div class="dl-date" aria-hidden="true">{data}</div><div class="dl-main"><div class="dl-title">'
            f'<strong>{nazwa}</strong><span class="dl-cohort">· <!-- -->Edycja 1</span></div><div class="dl-meta">{meta}'
            f'<a href="{zrodlo}" target="_blank" rel="noopener nofollow">source</a></div></div><div class="dl-links">'
            f'<a class="dl-apply" href="{zrodlo}apply" target="_blank" rel="noopener nofollow">Apply</a></div></li>')


SPR = "<span> · verified <!-- -->18 Nov 2026<!-- --> · </span>"
CAUSO = "".join([
    "<h2>November<!-- --> <!-- -->2026</h2><ul>",
    wiersz("Old Program", "20", f"<span>Closed</span>{SPR}", "https://old.example/", "dl-row dl-row--passed"),
    wiersz("EU-LAC Digital Accelerator", "30", f"<span>Grants up to €10,500<!-- --> · </span><span>LatAm</span>{SPR}",
           "https://eulac.example/open-call/"),
    "</ul><h2>December<!-- --> <!-- -->2026</h2><ul>",
    wiersz("Innovate UK Smart Grants", "3", f"<span>UK grant</span><span>UK</span>{SPR}", "https://iuk.example/"),
    wiersz("DOE SBIR/STTR", "5", f"<span>US only</span><span>US</span>{SPR}", "https://doe.example/sbir/"),
    "</ul><h2>Rolling: no deadline to miss</h2><ul>",
    wiersz("Antler", None, f"<span>Residency</span>{SPR}", "https://antler.example/"),
    wiersz("Z Fellows", None, f"<span>Year round<!-- --> · </span><span>$10,000 for one week<!-- --> · </span>{SPR}",
           "https://zfellows.example/"),
    '</ul><h2>Runs on a rhythm<!-- --> <span class="dl-caveat">typical cadence</span></h2><ul>',
    wiersz("Rhythm Program", None, f"<span>Twice a year</span>{SPR}", "https://rhythm.example/"),
    "</ul>",
])
MAPA = ("<rss><channel><item><title>Ogłoszono konkurs Startup Booster Poland</title>"
        "<link>https://mapadotacji.gov.pl/2026/11/20/startup-booster/</link><pubDate>Fri, 20 Nov 2026 08:41:05 +0000</pubDate>"
        "<description><![CDATA[Nabór dla startupów]]></description></item>"
        "<item><title>Fundusze Europejskie wspierają inwestycje drogowe</title><link>https://mapadotacji.gov.pl/drogi/</link>"
        "</item></channel></rss>")
PALIWOWNIA = ("<rss><channel><item><title>Neon Postgres dla startupu: do 1000 USD kredytów</title>"
              "<link>https://paliwownia.pl/neon/</link><pubDate>Thu, 26 Nov 2026 08:00:00 +0200</pubDate>"
              "<description>Kredyty bez inwestora.</description></item></channel></rss>")
SITEMAP = ("<urlset><url><loc>https://raisefunding.io/about</loc></url><url><loc>https://raisefunding.io/accelerators/antler-us"
           "</loc></url><url><loc>https://raisefunding.io/accelerators/hf0-residency</loc></url></urlset>")
ODPOWIEDZI = {"pageNumber=1": EU_1, "pageNumber=2": EU_2, "hub.causo.ai": CAUSO, "mapadotacji": MAPA,
              "paliwownia": PALIWOWNIA, "raisefunding": SITEMAP}


def baza(tmp_path: Path) -> Path:
    sciezka = tmp_path / "baza" / "okazje.db"
    wpisy = [
        {"nazwa": "EIC Accelerator Open 2027", "typ": "grant", "url": f"{PORTAL}/topic-details/HORIZON-EIC-2027-ACC-01",
         "zrodlo": "https://eic.ec.europa.eu/", "termin": "2027-03-04"},
        {"nazwa": "Antler (pre-seed, Europa)", "typ": "akcelerator", "url": "https://www.antler.co/apply",
         "zrodlo": "https://www.antler.co/apply", "termin": "rolling"},
        {"nazwa": "SBIR / STTR (America's Seed Fund, USA)", "typ": "grant", "url": "https://www.sbir.gov/",
         "zrodlo": "https://www.sbir.gov/", "termin": "2027-01-01", "status": "nie-pasuje"},
    ]
    plik = tmp_path / "w.jsonl"
    plik.write_text("\n".join(json.dumps(w) for w in wpisy) + "\n", encoding="utf-8")
    okazje.main(["--baza", str(sciezka), "dodaj", str(plik)], dzis=DZIS)
    return sciezka


def uruchom(tmp_path: Path, odpowiedzi: dict, dzis: dt.date = DZIS, wolania: list[str] | None = None) -> dict:
    sciezka = tmp_path / "baza" / "okazje.db"
    if not sciezka.exists():
        baza(tmp_path)

    def pobieracz(url: str, formularz: dict | None) -> str:
        (wolania if wolania is not None else []).append(url)
        assert ("search-api" in url) == (formularz is not None)          # SEARCH API tylko POST z multipart
        tresc = next((t for k, t in odpowiedzi.items() if k in url), OSError("brak odpowiedzi"))
        if isinstance(tresc, Exception):
            raise tresc
        return tresc

    assert trackery.main(["--baza", str(sciezka), "--katalog", str(tmp_path / "out")], dzis=dzis, pobieracz=pobieracz) == 0
    return json.loads((tmp_path / "out" / "trackery-kandydaci.json").read_text(encoding="utf-8"))


def test_kandydaci_ze_zrodlem_bez_bazy_i_bez_listy_zamknietej(tmp_path, capsys):
    d = uruchom(tmp_path, ODPOWIEDZI)
    k = {p["nazwa"]: p for p in d["kandydaci"]}
    assert list(k) == ["EU-LAC Digital Accelerator", "AI Startups Open Call #2", "Open Source LLM Tools Call",
                       "Generative AI for public services",
                       "hf0 residency", "Neon Postgres dla startupu: do 1000 USD kredytów",
                       "Ogłoszono konkurs Startup Booster Poland", "Z Fellows"]
    assert all(p["sprawdzone"] == "2026-11-28" and p["url"].startswith("https://") and p["tracker"] for p in k.values())
    eulac = k["EU-LAC Digital Accelerator"]
    assert (eulac["termin"], eulac["region"], eulac["url"], eulac["w_trackerze"]) == (
        "2026-11-30", "LatAm", "https://eulac.example/open-call/", "2026-11-18")
    kaskada = k["AI Startups Open Call #2"]
    assert (kaskada["termin"], kaskada["kwota"], kaskada["opis"]) == (
        "2026-12-15", "budżet 2 000 000 EUR", "nabór kaskadowy DIGITAL-2026-X, otwarty")
    assert k["Generative AI for public services"]["termin"] == "2027-04-15"      # najbliższy przyszły termin
    assert "zapowiedziany" in k["Generative AI for public services"]["opis"]
    assert (k["Z Fellows"]["termin"], k["Z Fellows"]["kwota"]) == ("rolling", "$10,000 for one week")
    assert k["Ogłoszono konkurs Startup Booster Poland"]["w_trackerze"] == "2026-11-20"
    # po terminie, spoza tematu, sekcja rytmu i wiersz przeszły nie wchodzą; drogi z mapy dotacji to nie nabór
    for nazwa in ("Cybersecurity SME Call", "Carbon farming and soil health", "Rhythm Program", "Old Program",
                  "Fundusze Europejskie wspierają inwestycje drogowe"):
        assert nazwa not in json.dumps(d, ensure_ascii=False)
    # lista zamknięta: nazwa programu albo program dla firm z kraju z listy; SBIR jest w bazie jako nie-pasuje
    assert {(x["nazwa"], x["powod"]) for x in d["pominiete"]} == {
        ("Innovate UK Smart Grants", "UK: Innovate UK"),
        ("Innovation Funding for Estonian AI Software Companies", "lokalny program kraju z listy zamkniętej")}
    assert d["inny_termin"] == [{"id": "eic-accelerator-open-2027", "nazwa": "EIC Accelerator Open 2027",
                                 "termin_baza": "2027-03-04", "termin_tracker": "2027-03-10",
                                 "url": f"{PORTAL}/topic-details/HORIZON-EIC-2027-ACC-01", "tracker": "EU Funding & Tenders"}]
    assert d["zrodla"]["EU Funding & Tenders"]["stan"] == "pozycji: 5 (z 150 otwartych i zapowiedzianych)"
    assert (k["AI Startups Open Call #2"]["ref"], k["Open Source LLM Tools Call"]["ref"]) == (
        "111COMPETITIVE_CALLen", "222COMPETITIVE_CALLen")
    out = capsys.readouterr().out
    assert ("Trackery finansowania: 8 kandydatów spoza bazy, pierwszy raz dziś 8; w bazie z innym "
            "terminem 1; pominięte z listy zamkniętej 2.") in out
    assert "- 2026-11-30 EU-LAC Digital Accelerator (Causo Deadlines)" in out
    md = (tmp_path / "out" / "trackery-kandydaci.md").read_text(encoding="utf-8")
    assert "| Causo Deadlines | https://hub.causo.ai/deadlines | pozycji: 5 |" in md
    assert "## Pominięte: lista zamknięta krajów siedziby" in md
    db = sqlite3.connect(tmp_path / "baza" / "okazje.db")
    assert db.execute("SELECT COUNT(*) FROM okazje").fetchone()[0] == 3                   # do bazy nic nie dopisuje


def test_padniete_zrodlo_widac_a_odczyt_raz_dziennie(tmp_path):
    wolania: list[str] = []
    d = uruchom(tmp_path, {**ODPOWIEDZI, "pageNumber=2": OSError("HTTP 503")}, wolania=wolania)
    assert d["zrodla"]["EU Funding & Tenders"]["stan"].startswith("błąd: OSError")
    assert d["zrodla"]["RaiseFunding"]["stan"] == "pozycji: 2"
    assert not any("Open Call #2" in p["nazwa"] for p in d["kandydaci"])
    przed = len(wolania)
    d = uruchom(tmp_path, ODPOWIEDZI, wolania=wolania)
    nowe = wolania[przed:]
    assert sum("search-api" in u for u in nowe) == 2 and not any("causo" in u or "raisefunding" in u for u in nowe)
    assert any(p["nazwa"] == "AI Startups Open Call #2" for p in d["kandydaci"])


def test_kandydat_pamieta_pierwszy_odczyt(tmp_path, capsys):
    uruchom(tmp_path, ODPOWIEDZI)
    d = uruchom(tmp_path, ODPOWIEDZI, dzis=DZIS + dt.timedelta(days=1))
    assert {p["od"] for p in d["kandydaci"]} == {"2026-11-28"}
    assert "pierwszy raz dziś 0;" in capsys.readouterr().out
    assert not list((tmp_path / "out" / ".trackery").glob("*2026-11-28*"))               # kopie z wczoraj usunięte


@pytest.mark.parametrize("a, b, ta_sama", [
    ("Antler", "Antler (pre-seed, Europa)", True),
    ("Business Finland Sprint Grant", "Business Finland Sprint Grant (Finlandia)", True),
    ("AI Safety Grants", "Nebius AI Builder Program: compute grants", False),
    ("EIC Pre-Accelerator", "EIC Accelerator Open 2027", False),
    ("Snowflake Startup Accelerator", "Together AI Startup Accelerator", False),
    ("Google Cloud for Startups", "Google for Startups Cloud Start", False),
])
def test_ta_sama_okazja_po_nazwie(a, b, ta_sama):
    assert bool(trackery.zgodnosc(trackery.tokeny(a), trackery.tokeny(b))) is ta_sama


@pytest.mark.parametrize("nazwa, powod", [
    ("NIH SBIR Phase I", "USA: SBIR/STTR"),
    ("EXIST Startup Grant", "Niemcy: EXIST"),
    ("Grants for Dutch tech companies", "lokalny program kraju z listy zamkniętej"),
    ("Existing customers programme", None),
    ("NLnet NGI Zero Commons Fund", None),
])
def test_lista_zamknieta_krajow_siedziby(nazwa, powod):
    assert trackery.wykluczenie({"nazwa": nazwa, "opis": None, "url": "https://x.example/"}) == powod


def test_rutyna_po_raporcie_czyta_trackery(tmp_path, monkeypatch):
    monkeypatch.setenv("JARVO_DATA_DIR", str(tmp_path))
    wolania = []
    monkeypatch.setattr(raport_rano.okazje, "main", lambda argv: wolania.append(("okazje", argv)) or 0)
    monkeypatch.setattr(raport_rano.trackery, "main", lambda argv: wolania.append(("trackery", argv)) or 0)
    assert raport_rano.main([]) == 0
    out = str(tmp_path / "workspaces" / "jarvo-bigshort" / "out")
    assert wolania == [("okazje", ["raport", "--katalog", out]), ("trackery", ["--katalog", out])]
