"""Hacker: codzienne agregatory radaru (agregatory.py) na danych testowych, bez sieci."""

from __future__ import annotations

import datetime as dt
import json
import sys
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "profiles" / "jarvo-hacker" / "scripts"))
import hackatony  # noqa: E402
import agregatory  # noqa: E402

DZIS = dt.date(2026, 11, 25)
DANE = Path(__file__).resolve().parent / "data" / "agregatory"   # próbki odpowiedzi źródeł z 28.11.2026, przycięte


def probka(nazwa: str) -> str:
    return (DANE / nazwa).read_text(encoding="utf-8")


@pytest.fixture(autouse=True)
def bez_przerw(monkeypatch):
    monkeypatch.setattr(agregatory, "PRZERWA", 0)


@pytest.mark.parametrize("tekst, usd", [
    ("€25,000.00", 27000),
    ("$400k", 400000),
    ("US$4,500 cash (1st $2,500 + M6 Mac Mini; 2nd $1,250)", 4500),
    ("200,000 USDT for apps on Pi", 200000),
    ("$1.5M in prizes", 1500000),
    ("See official page https://lu.ma/293mlhh9", None),
    ("Prizes: See official page", None),
    ("7 500 zł za I miejsce, 4 000 zł za II miejsce", 1875),
    ("$40 000 USD", 40000),
    ("13000 USDC", 13000),
    ("500 USDG", 500),
    ("300 NOS", None),
])
def test_pula_w_usd_z_tekstu_agregatora(tekst, usd):
    assert agregatory.pula_usd(tekst) == usd


@pytest.mark.parametrize("tekst, dzien", [
    ("25 Nov 2026", "2026-11-25"),
    ("In person Prizes: $5,000. Closes Dec 7, 2026.", "2026-12-07"),
    ("2026-11-24 — 2026-11-29", "2026-11-29"),
    ("Varies", None),
])
def test_termin_z_tekstu_agregatora(tekst, dzien):
    assert agregatory.data(tekst) == dzien


def karta(href: str, typ: str, tytul: str, kwota: str, termin: str, opis: str) -> str:
    return (f'<a class="card" href="{href}" data-type="{typ}" data-industries="ai"><div class="card__body">'
            f'<h3 class="card__title">{tytul}</h3><p class="card__summary">{opis}</p><div class="card__facts">'
            f'<div class="fact"><span class="fact__label">Amount</span><span class="fact__value">{kwota}</span></div>'
            f'<div class="fact"><span class="fact__label">Deadline</span><span class="fact__value">{termin}</span></div>'
            f'</div></div></a>')


DGD = "".join([
    karta("/items/a/", "hackathon", "Pi Next Hackathon 2026: 200,000 USDT for apps on Pi", "200,000 USDT", "5 Jan 2027",
          "Online hackathon for AI agent apps."),
    karta("/items/b/", "hackathon", "Smart Buildings Competition 2026 on Kaggle", "$40,000", "15 Jan 2027", "Online, AI for HVAC."),
    karta("/items/c/", "hackathon", "Old Jam 2026", "$9,000", "1 Nov 2026", "Online."),
    karta("/items/d/", "grant", "Some Grant", "$50k", "1 Dec 2026", "Online."),
    karta("/items/e/", "bounty", "Acme bug bounty on Immunefi", "$100k", "31 Dec 2026", "Online program."),
])
HACKLIST = json.dumps({"generated_at": "2026-11-25T08:00:00Z", "items": [
    {"type": "hackathon", "title": "Pi Next Hackathon", "prize": "$200,000", "deadline": "2027-01-05", "format": "Online",
     "apply_url": "https://minepi.com/pi-next", "category": "AI", "description": "Build apps with agents"},
    {"type": "hackathon", "title": "Berlin AI Night", "prize": "€10,000", "deadline": "2026-12-01", "format": "In-person (Berlin)",
     "apply_url": "https://example.com/berlin", "category": "AI", "description": ""},
    {"type": "job", "title": "Engineer", "prize": "", "deadline": "2026-12-01", "format": "Online", "apply_url": "x"},
]})
RSS = ("<rss><channel><item><title><![CDATA[Agents League]]></title><link>https://jams.example/agents/</link>"
       "<description>Online Prizes: $12,000. Closes Dec 10, 2026.</description></item></channel></rss>")


def uruchom(tmp_path: Path, odpowiedzi: dict[str, str], wolania: list[str] | None = None) -> dict:
    baza = tmp_path / "baza" / "h.db"
    (tmp_path / "w.jsonl").write_text(json.dumps({
        "nazwa": "Smart Buildings Competition (NeurIPS 2026)", "platforma": "Kaggle",
        "url": "https://www.kaggle.com/competitions/neurips-2026-smart-buildings", "zrodlo": "https://kaggle.com/rules",
        "zgloszenie_do": "2027-01-15"}) + "\n", encoding="utf-8")
    hackatony.main(["--baza", str(baza), "dodaj", str(tmp_path / "w.jsonl")], teraz=dt.datetime(2026, 11, 25, 8))

    def pobieracz(url: str) -> str:
        (wolania if wolania is not None else []).append(url)
        for klucz, tresc in odpowiedzi.items():
            if klucz in url:
                if isinstance(tresc, Exception):
                    raise tresc
                return tresc
        raise OSError("brak odpowiedzi")

    assert agregatory.main(["--baza", str(baza), "--katalog", str(tmp_path / "out")], dzis=DZIS, pobieracz=pobieracz) == 0
    return json.loads((tmp_path / "out" / "zrodla.json").read_text(encoding="utf-8"))


def test_jedna_okazja_z_kilku_zrodel_bez_bazy_stacjonarnych_i_przeszlych(tmp_path):
    d = uruchom(tmp_path, {"devgrantsdaily": DGD, "hacklist": HACKLIST, "shippedby": RSS})
    nazwy = [p["nazwa"] for p in d["konkursy"]]
    assert nazwy == ["Pi Next Hackathon 2026: 200,000 USDT for apps on Pi", "Agents League"]   # od największej puli
    pi = d["konkursy"][0]
    assert pi["zrodla"] == ["DevGrants Daily", "HackList"] and pi["termin"] == "2027-01-05" and pi["ai"]
    smart = next(p for p in d["wszystkie"] if p["nazwa"].startswith("Smart Buildings"))
    assert smart["w_bazie"] == "smart-buildings-competition-neurips-2026"                      # już w bazie: nie do sprawdzenia
    assert not any("Old Jam" in p["nazwa"] or "Grant" in p["nazwa"] for p in d["wszystkie"])  # po terminie, granty to Bigshort
    assert [p["nazwa"] for p in d["bounty"]] == ["Acme bug bounty on Immunefi"]               # bounty osobno
    md = (tmp_path / "out" / "ZRODLA.md").read_text(encoding="utf-8")
    assert "2 hackathonów i konkursów, z nich o AI 2; do tego 1 stałych programów bounty" in md
    assert "Berlin AI Night" not in md.split("## Źródła")[0]                                    # na miejscu: poza listą


def test_padniete_zrodlo_widac_w_raporcie_a_odczyt_raz_dziennie(tmp_path):
    wolania: list[str] = []
    d = uruchom(tmp_path, {"devgrantsdaily": DGD, "hacklist": OSError("HTTP 503")}, wolania)
    assert d["zrodla"]["HackList"].startswith("błąd: OSError") and d["zrodla"]["DevGrants Daily"] == "4"
    przed = len(wolania)
    uruchom(tmp_path, {"devgrantsdaily": DGD, "hacklist": HACKLIST}, wolania)
    assert not any("devgrantsdaily" in u for u in wolania[przed:])                             # kopia z dziś, bez drugiego odczytu
    assert any("hacklist" in u for u in wolania[przed:])                                      # padnięte źródło próbuje znowu


def test_hackathon_radar_ze_stron_bazy_przez_rsc_bez_api():
    wolania: list[str] = []
    strony = {"&page=1": probka("hackathonradar-1.html"), "&page=2": probka("hackathonradar-2.html")}

    def pobieracz(url: str) -> str:
        wolania.append(url)
        return next(v for k, v in strony.items() if url.endswith(k))

    p = agregatory.hackathonradar(agregatory.radar_strony(agregatory.ZRODLA["Hackathon Radar"][0], pobieracz))
    assert len(wolania) == 2 and all("hackathonradar.com/database?" in u and "/api/" not in u for u in wolania)
    assert [x["nazwa"] for x in p] == ["Kiroween 2026", "promptwaves", "E.ON Future Makers Challenge"]  # bez spotkań
    kiro, prompt, eon = p
    assert (kiro["pula_usd"], kiro["tryb"], kiro["termin"]) == (100000, "online", "2026-12-04")
    assert prompt["pula_tekst"] == "40,000 ₹" and prompt["pula_usd"] == 480                 # UTF-8 z payloadu bez krzaczków
    assert eon["pula_usd"] == 86400 and eon["link"].startswith("https://unstop.com/")


def test_aihackathon_daje_prawa_do_kodu_przy_pozycji():
    p = {x["nazwa"]: x for x in agregatory.aihackathon(probka("aihackathon.html"))}
    assert {n: x["prawa_kodu"] for n, x in p.items()} == {
        "Hacknexus": None, "Heads Up: Even Realities Hackathon": "L4", "Kiroween 2026": "L3", "Codegeist 2026": "L2"}
    kiro = p["Kiroween 2026"]                                                                 # bez prefiksu „Kiro · ”
    assert (kiro["pula_usd"], kiro["termin"], kiro["tryb"]) == (100000, "2026-12-04", "online")
    assert kiro["link"] == "https://aihackathon.app/e/kiroween-2026/" and p["Hacknexus"]["pula_usd"] is None


def test_prawa_do_kodu_widac_w_tabeli_i_w_sekcji(tmp_path):
    d = uruchom(tmp_path, {"&page=1": probka("hackathonradar-1.html"), "&page=2": probka("hackathonradar-2.html"),
                           "aihackathon.app": probka("aihackathon.html")})
    kiro = next(p for p in d["konkursy"] if p["nazwa"] == "Kiroween 2026")
    assert kiro["zrodla"] == ["Hackathon Radar", "AIHackathon.app"] and kiro["prawa_kodu"] == "L3"  # z drugiego źródła
    md = (tmp_path / "out" / "ZRODLA.md").read_text(encoding="utf-8")
    assert "| online | tak | L3 | Hackathon Radar + AIHackathon.app |" in md
    sekcja = md.split("## Prawa do kodu z AIHackathon.app (3, także w bazie)")[1].split("## Źródła")[0]
    assert "- L4: sponsor może budować i sprzedawać produkty z kodu, bez kodu Enigmy." in sekcja
    assert sekcja.index("L2 [Codegeist 2026]") < sekcja.index("L3 [Kiroween 2026]") < sekcja.index("L4 [Heads Up")
    assert d["prawa_kodu"]["L3"] == "kod trzeba wydać jako open source"
    assert d["zrodla"]["Hackathon Radar"] == "3" and d["zrodla"]["AIHackathon.app"] == "4"
    assert "Razem 7 pozycji z 2 źródeł (z 13)." in md


def test_whatdahack_lista_ze_strony_glownej_i_karty_wydarzen():
    wolania: list[str] = []
    strony = {"https://whatdahack.pl/": probka("whatdahack.html"),
              "https://whatdahack.pl/events/bitehack": probka("whatdahack-bitehack.html"),
              "https://whatdahack.pl/events/cassini-hackathons-space-for-peace-and-resilience": probka("whatdahack-cassini.html"),
              "https://whatdahack.pl/events/civil42-2027-suwerennosc-cyfrowa": probka("whatdahack-civil42.html")}
    p = agregatory.whatdahack(agregatory.whatdahack_strony("https://whatdahack.pl/", lambda u: wolania.append(u) or strony[u]))
    assert wolania == list(strony)                                                            # bez sitemap i archiwum
    bite, cassini, civil = p
    assert (bite["nazwa"], bite["tryb"], bite["termin"], bite["pula_usd"]) == ("BITEhack", "online", "2027-01-17", None)
    assert cassini["tryb"] == "na miejscu" and cassini["pula_usd"] == 1875 and cassini["termin"] == "2026-11-29"
    assert cassini["pula_tekst"].startswith("7 500 zł za I miejsce")
    assert (civil["nazwa"], civil["termin"], civil["tryb"]) == ("CIVIL42 2027 | Suwerenność cyfrowa", None, "?")  # bez terminu


def test_zindi_superteam_allhackathons_tatum_z_probek():
    z = agregatory.zindi(probka("zindi.json"))                                               # zamknięty IndabaX pominięty
    assert [(x["nazwa"][:27], x["pula_usd"], x["termin"]) for x in z] == [
        ("GenAI for Good Challenge: C", 40000, "2026-12-13"), ("AI Agents for RAN Challenge", 32400, "2027-02-05")]
    assert z[1]["link"] == "https://zindi.world/competitions/ai-agents-for-ran-challenge" and z[1]["typ"] == "konkurs"
    s = agregatory.superteam(probka("superteam.json"))
    assert [x["pula_usd"] for x in s] == [13000, None, 500] and {x["typ"] for x in s} == {"konkurs"}
    assert s[0]["link"] == "https://superteam.fun/earn/listing/the-raenest-global-bounty-writing-video-and-animation"
    wolania: list[str] = []
    strony = {"?status=open": probka("allhackathons-open.html"), "?status=upcoming": probka("allhackathons-upcoming.html")}
    a = agregatory.allhackathons(agregatory.allhackathons_strony(
        "https://allhackathons.com/hackathons/", lambda u: wolania.append(u) or next(v for k, v in strony.items() if u.endswith(k))))
    assert len(wolania) == 2 and [(x["nazwa"], x["tryb"], x["termin"]) for x in a] == [
        ("Fountain Hackathon 2026", "na miejscu", "2026-11-29"), ("Craftable 3D Website Challenge", "online", "2026-12-31"),
        ("Hoya Hacks 2027", "na miejscu", "2027-01-24")]
    t = agregatory.tatum(probka("tatum.json"))                                               # zakończone i spotkania pominięte
    assert [(x["nazwa"], x["pula_usd"]) for x in t] == [("Kiroween 2026", 100000), ("Hoya Hacks 2027", None)]


def test_tatum_dostaje_naglowki_strony(monkeypatch):
    zadania = []

    class Odp:
        def __enter__(self):
            return self

        def __exit__(self, *a):
            return False

        def read(self):
            return b"{}"

    monkeypatch.setattr(agregatory.urllib.request, "urlopen", lambda req, timeout: zadania.append(req) or Odp())
    agregatory.pobierz(agregatory.ZRODLA["Tatum"][0])
    agregatory.pobierz(agregatory.ZRODLA["Zindi"][0])
    assert zadania[0].get_header("Referer") == "https://apps.tatum.io/hackathons"
    assert zadania[0].get_header("Accept") == "application/json" and zadania[1].get_header("Referer") is None
