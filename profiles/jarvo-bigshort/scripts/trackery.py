#!/usr/bin/env python3
"""Codzienny odczyt trackerów finansowania Bigshorta: pobiera publiczne trackery naborów, odrzuca programy z listy
zamkniętej krajów siedziby, porównuje resztę z bazą okazji i wypisuje kandydatów spoza bazy oraz wpisy z bazy,
którym tracker podaje inny termin.

    trackery.py [--baza baza/okazje.db] [--katalog out]

Źródła (bez logowania i klucza, jedno zapytanie naraz z przerwą, kopia z dnia w `<katalog>/.trackery/`):
EU Funding & Tenders SEARCH API (otwarte i zapowiedziane tematy oraz nabory kaskadowe, filtr tematyczny po tytule),
mapadotacji.gov.pl (RSS, wpisy o naborach), paliwownia.pl (RSS, programy kredytów dla startupów),
hub.causo.ai/deadlines (kalendarz terminów z linkiem do strony programu), raisefunding.io (sitemap akceleratorów).
Wynik: `<katalog>/trackery-kandydaci.json` i `.md`, przy każdym kandydacie tracker, link i data sprawdzenia; na wyjściu
krótkie podsumowanie. Kandydat to trop: kwotę, warunki i termin bierze się ze strony programu, zanim wpis trafi do
bazy przez `okazje.py dodaj`. Skrypt niczego nie dopisuje do bazy.
"""

from __future__ import annotations

import argparse
import calendar
import datetime as dt
import email.utils
import html
import json
import re
import sqlite3
import sys
import time
import unicodedata
import urllib.request
from pathlib import Path
from typing import Callable

sys.path.insert(0, str(Path(__file__).resolve().parent))
import okazje  # noqa: E402

UA = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36"
PRZERWA = 1.0                      # sekundy przed każdym zapytaniem (jedno naraz)
EU_API = "https://api.tech.ec.europa.eu/search-api/prod/rest/search?apiKey=SEDIA&text=***&pageSize=100&pageNumber={}"
EU_STRONY = 30                     # bezpiecznik stronicowania (100 wyników na stronę)
EU_STATUS = {"31094501": "zapowiedziany", "31094502": "otwarty"}
EU_FORMULARZ = {        # GET i filtr w JSON-ie body nie działają; filtr i pola idą w multipart jak z portalu
    "query": json.dumps({"bool": {"must": [{"terms": {"type": ["1", "8"]}}, {"terms": {"status": list(EU_STATUS)}}]}}),
    "languages": '["en"]',
    "sort": '{"field":"identifier","order":"ASC"}',     # sortStatus ma remisy i strony gubią ok. 6% wyników
    "displayFields": json.dumps(["type", "identifier", "title", "callTitle", "caName", "status", "deadlineDate",
                                 "budget", "url"]),
}
EU_TEMAT = re.compile(r"\b(ai|artificial intelligence|machine learning|llms?|large language|generative|genai|foundation "
                      r"models?|deep learning|neural|start-?ups?|smes?|entrepreneur\w*|eic|accelerators?|"
                      r"deep[- ]?tech|open[- ]source|software|cloud|hpc|supercomput\w*|computing|compute|gpu|"
                      r"semiconductors?|chips?|data spaces?|digital)\b", re.I)
CAUSO_REGIONY = {"US", "UK", "Europe", "Global", "Asia", "LatAm", "Oceania", "Middle East", "Africa", "Canada", "MENA"}
NABOR_PL = re.compile(r"nab[oó]r|konkurs|ogłosz|dotacj|grant|startup|dofinansowan", re.I)
MIESIAC = {m: i for i, m in enumerate(calendar.month_name) if m} | {m: i for i, m in enumerate(calendar.month_abbr) if m}
ZAMKNIETA = [           # lista zamknięta 26.11: odpadają na kraju siedziby, wracają tylko po decyzji o relokacji
    (r"\bSBIR\b|\bSTTR\b|America's Seed Fund", "USA: SBIR/STTR"),
    (r"I-Corps", "USA: NSF I-Corps"),
    (r"Arch Grants", "USA: Arch Grants"),
    (r"\bIRAP\b", "Kanada: NRC IRAP"),
    (r"\bSR&ED\b|\bSRED\b|Scientific Research and Experimental Development", "Kanada: SR&ED"),
    (r"Israel Innovation Authority|\bIIA\b", "Izrael: IIA"),
    (r"Prototype Fund", "Niemcy: Prototype Fund"),
    (r"\bEXIST\b|(?i:exist gr[üu]ndung)", "Niemcy: EXIST"),
    (r"(?i:bourse french tech|bpifrance)", "Francja: Bpifrance Bourse French Tech"),
    (r"(?i:innosuisse)", "Szwajcaria: Innosuisse"),
    (r"Business Finland", "Finlandia: Business Finland"),
    (r"\bWBSO\b", "Holandia: WBSO"),
    (r"Enterprise Ireland", "Irlandia: Enterprise Ireland"),
    (r"\bEIS\b|Estonian Business and Innovation Agency|Enterprise Estonia", "Estonia: EIS"),
    (r"(?i:vinnova)", "Szwecja: Vinnova"),
    (r"NEOTEC|\bCDTI\b", "Hiszpania: CDTI NEOTEC"),
    (r"Innovate UK", "UK: Innovate UK"),
    (r"(?i:tamkeen)", "Bahrajn: Tamkeen"),
    (r"\b(?:US|U\.S\.|American|Canadian|Israeli|German|French|Swiss|Finnish|Dutch|Irish|Estonian|Swedish|Spanish|"
     r"British|UK|Bahraini)\s+(?:[\w-]+\s+){0,3}?(?i:companies|company|SMEs?|start-?ups|firms|businesses|residents|"
     r"entities)\b", "lokalny program kraju z listy zamkniętej"),
]
ZAMKNIETA_RE = [(re.compile(w), opis) for w, opis in ZAMKNIETA]
POMIJANE = {"the", "a", "an", "of", "and", "for", "in", "on", "to", "by", "with", "dla", "w", "na", "do", "oraz"}
OGOLNE = {     # słowa wielu programów: same nie odróżniają okazji (marki wielkich firm też, bo mają ich po kilka)
    "ai", "eic", "horizon", "google", "microsoft", "amazon", "aws", "meta", "nvidia", "openai", "startup", "startups",
    "start", "up", "open", "digital", "european", "europe", "eu", "global", "international", "national", "innovation",
    "innovative", "venture", "ventures", "founders", "founder", "tech", "technology", "fundusz", "fundusze", "program",
    "programme", "programy", "programow", "parp", "ncbr", "grant", "grants", "granty", "fund", "funding", "foundation",
    "capital", "accelerator", "akcelerator", "fellowship", "fellows", "residency", "rezydencja", "studio", "cloud",
    "credits", "kredyty", "kredytow", "kohorta", "runda", "edycja", "nabor", "call", "competition", "konkurs",
    "challenge", "prize", "award", "scholarship", "stypendium", "usd", "eur", "pln", "batch", "cohort", "seed",
    "support", "financial", "third", "parties", "sme", "smes", "research", "network", "initiative"}

Pobieracz = Callable[[str, "dict[str, str] | None"], str]


def pobierz(url: str, formularz: dict[str, str] | None = None) -> str:
    time.sleep(PRZERWA)
    dane, naglowki = None, {"User-Agent": UA, "Accept-Encoding": "identity"}
    if formularz is not None:
        granica = "jarvo-trackery"
        dane = "".join(f'--{granica}\r\nContent-Disposition: form-data; name="{k}"\r\nContent-Type: application/json'
                       f"\r\n\r\n{v}\r\n" for k, v in formularz.items()) + f"--{granica}--\r\n"
        dane = dane.encode("utf-8")
        naglowki["Content-Type"] = f"multipart/form-data; boundary={granica}"
    req = urllib.request.Request(url, data=dane, headers=naglowki, method="POST" if dane else "GET")
    with urllib.request.urlopen(req, timeout=60) as r:
        return r.read().decode("utf-8", "ignore")


def tekst(s: str | None) -> str:
    s = re.sub(r"<!\[CDATA\[(.*?)\]\]>", r"\1", s or "", flags=re.S)
    return html.unescape(re.sub(r"\s+", " ", re.sub(r"<!--.*?-->|<[^>]+>", " ", s, flags=re.S))).strip()


def pozycja(tracker: str, nazwa: str, url: str, **kw) -> dict:
    return {"nazwa": nazwa, "url": url, "termin": None, "kwota": None, "region": None, "opis": None, "tracker": tracker,
            "w_trackerze": None, **kw}


def pierwszy(m: dict, pole: str) -> str | None:
    w = m.get(pole) or []
    return w[0] if w else None


def eu_strona(tresc: str, dzis: dt.date) -> tuple[int, list[dict]]:
    """Jedna strona SEARCH API: (totalResults, pozycje z najbliższym przyszłym terminem); status otwarty bywa przy
    naborze kaskadowym po terminie, więc rozstrzyga `deadlineDate`."""
    d = json.loads(tresc)
    wynik = []
    for r in d.get("results") or []:
        m = r.get("metadata") or {}
        kaskada = pierwszy(m, "type") == "8"
        nazwa = (pierwszy(m, "caName") or r.get("summary") or "") if kaskada else (pierwszy(m, "title") or "")
        nazwa = tekst(nazwa)
        temat = " ".join(filter(None, [nazwa, pierwszy(m, "title"), pierwszy(m, "callTitle")]))
        terminy = sorted(t[:10] for t in m.get("deadlineDate") or [] if t[:10] >= str(dzis))
        if not nazwa or not terminy or not EU_TEMAT.search(temat):
            continue
        budzet = pierwszy(m, "budget")
        wynik.append(pozycja(     # nabory kaskadowe jednego tematu mają wspólny link, więc odróżnia je `ref`
            "EU Funding & Tenders", nazwa, pierwszy(m, "url") or r.get("url") or "", termin=terminy[0],
            kwota=f"budżet {int(float(budzet)):,} EUR".replace(",", " ") if budzet and budzet.replace(".", "").isdigit() else None,
            region="UE", opis=f"{'nabór kaskadowy' if kaskada else 'temat'} {pierwszy(m, 'identifier') or ''}, "
                              f"{EU_STATUS.get(pierwszy(m, 'status') or '', 'status ?')}".replace(" ,", ","),
            ref=r.get("reference"), _wspolny_link=kaskada))
    return int(d.get("totalResults") or 0), wynik


def rss(tresc: str, tracker: str, filtr: re.Pattern | None = None) -> list[dict]:
    wynik = []
    for item in re.findall(r"<item>(.*?)</item>", tresc, re.S):
        pole = lambda n: tekst((re.search(rf"<{n}>(.*?)</{n}>", item, re.S) or [None, ""])[1])  # noqa: E731
        nazwa, link = pole("title"), pole("link")
        if not nazwa or not link or (filtr and not filtr.search(nazwa)):
            continue
        try:
            kiedy = email.utils.parsedate_to_datetime(pole("pubDate")).date().isoformat()
        except (TypeError, ValueError):
            kiedy = None
        wynik.append(pozycja(tracker, nazwa, link, opis=pole("description")[:200] or None, w_trackerze=kiedy))
    return wynik


def causo(tresc: str, dzis: dt.date) -> list[dict]:
    """hub.causo.ai/deadlines: sekcje miesięcy (`<h2>November 2026</h2>` + dzień w wierszu) i „Rolling”; sekcje
    „Runs on a rhythm” (rytm z przeszłych edycji) i „Next cohort not yet announced” to nie terminy, więc koniec."""
    wynik, miesiac, rolling = [], None, False
    for m in re.finditer(r'<h2[^>]*>(.*?)</h2>|<li class="(dl-row[^"]*)">(.*?)</li>', tresc, re.S):
        if m.group(1) is not None:
            naglowek = tekst(m.group(1))
            if naglowek.startswith("Rolling"):
                miesiac, rolling = None, True
                continue
            mm = re.fullmatch(r"([A-Z][a-z]+) (\d{4})", naglowek)
            if not mm or mm.group(1) not in MIESIAC:
                if miesiac or rolling:
                    break
                continue
            miesiac, rolling = (int(mm.group(2)), MIESIAC[mm.group(1)]), False
            continue
        if "dl-row--passed" in m.group(2) or not (miesiac or rolling):
            continue
        w = m.group(3)
        nazwa = tekst((re.search(r"<strong>(.*?)</strong>", w, re.S) or [None, ""])[1])
        if not nazwa:
            continue
        termin = "rolling"
        if miesiac:
            dzien = re.search(r"<b>(\d{1,2})</b>", w)
            try:
                termin = dt.date(*miesiac, int(dzien.group(1))).isoformat() if dzien else None
            except ValueError:
                termin = None
            if not termin or termin < str(dzis):
                continue
        meta = re.search(r'<div class="dl-meta">(.*?)</div>', w, re.S)
        czesci = [tekst(s).strip(" ·") for s in re.findall(r"<span>(.*?)</span>", meta.group(1) if meta else "", re.S)]
        spr = next((re.sub(r"^verified ", "", c) for c in czesci if c.startswith("verified ")), None)
        czesci = [c for c in czesci if c and not c.startswith("verified ")]
        region = next((c for c in czesci[1:] if c in CAUSO_REGIONY), None)
        kwota = next((c for c in czesci[1:] if c != region and re.search(r"[\d$€£]", c)), None)
        zrodlo = re.search(r'<a href="([^"]+)"[^>]*>source</a>', w)
        zglos = re.search(r'class="dl-apply" href="([^"]+)"', w)
        edycja = tekst((re.search(r'<span class="dl-cohort">(.*?)</span>', w, re.S) or [None, ""])[1]).strip(" ·")
        try:
            spr = dt.datetime.strptime(spr, "%d %b %Y").date().isoformat() if spr else None
        except ValueError:
            pass
        wynik.append(pozycja("Causo Deadlines", nazwa, html.unescape((zrodlo or zglos).group(1)) if (zrodlo or zglos) else
                             "https://hub.causo.ai/deadlines", termin=termin, kwota=kwota, region=region,
                             opis="; ".join(filter(None, [edycja, czesci[0] if czesci else None])) or None,
                             w_trackerze=spr, zglos=html.unescape(zglos.group(1)) if zglos else None))
    return wynik


def raisefunding(tresc: str) -> list[dict]:
    return [pozycja("RaiseFunding", s.replace("-", " "), f"https://raisefunding.io/accelerators/{s}", termin=None)
            for s in dict.fromkeys(re.findall(r"<loc>https://raisefunding\.io/accelerators/([a-z0-9-]+)/?</loc>", tresc))]


ZRODLA: dict[str, tuple[str, Callable[[str, dt.date], list[dict]]]] = {
    "mapadotacji.gov.pl": ("https://mapadotacji.gov.pl/feed/", lambda t, d: rss(t, "mapadotacji.gov.pl", NABOR_PL)),
    "paliwownia.pl": ("https://paliwownia.pl/rss.xml", lambda t, d: rss(t, "paliwownia.pl")),
    "Causo Deadlines": ("https://hub.causo.ai/deadlines", causo),
    "RaiseFunding": ("https://raisefunding.io/sitemap.xml", lambda t, d: raisefunding(t)),
}


def z_kopii(plik: Path, pobierz_: Callable[[], str]) -> str:
    if not plik.exists():
        plik.write_text(pobierz_(), encoding="utf-8")
    return plik.read_text(encoding="utf-8")


def zbierz(katalog: Path, dzis: dt.date, pobieracz: Pobieracz = pobierz) -> tuple[list[dict], dict[str, dict]]:
    kopia = katalog / ".trackery"
    kopia.mkdir(parents=True, exist_ok=True)
    pozycje, stan = [], {}
    try:
        eu: list[dict] = []
        for strona in range(1, EU_STRONY + 1):
            url = EU_API.format(strona)
            calosc, z = eu_strona(z_kopii(kopia / f"eu-{dzis}-{strona}.txt", lambda: pobieracz(url, EU_FORMULARZ)), dzis)
            eu += z
            if strona * 100 >= calosc:
                break
        eu = list({klucz(p): p for p in eu}.values())
        stan["EU Funding & Tenders"] = {"url": EU_API.split("?")[0],
                                        "stan": f"pozycji: {len(eu)} (z {calosc} otwartych i zapowiedzianych)"}
        pozycje += eu
    except Exception as e:  # jedno padnięte źródło nie zatrzymuje reszty; błąd widać w raporcie
        for p in kopia.glob(f"eu-{dzis}-*.txt"):
            p.unlink()
        stan["EU Funding & Tenders"] = {"url": EU_API.split("?")[0], "stan": f"błąd: {type(e).__name__}: {str(e)[:80]}"}
    for nazwa, (url, parser) in ZRODLA.items():
        plik = kopia / f"{re.sub(r'[^a-z0-9]+', '-', nazwa.lower())}-{dzis}.txt"
        try:
            z = parser(z_kopii(plik, lambda: pobieracz(url, None)), dzis)
            stan[nazwa] = {"url": url, "stan": f"pozycji: {len(z)}"}
            pozycje += z
        except Exception as e:
            plik.unlink(missing_ok=True)
            stan[nazwa] = {"url": url, "stan": f"błąd: {type(e).__name__}: {str(e)[:80]}"}
    for stary in kopia.glob("*.txt"):
        if str(dzis) not in stary.name:
            stary.unlink()
    return pozycje, stan


def link(url: str | None) -> str:
    u = re.sub(r"^https?://(www\.)?", "", (url or "").strip().lower()).split("#")[0]
    return re.sub(r"[?&]utm_[^&]*", "", u).rstrip("/?")


def klucz(p: dict) -> str:
    """Ta sama pozycja trackera: `ref` z EU SEARCH API, inaczej link."""
    return p.get("ref") or link(p["url"])


def tokeny(nazwa: str) -> tuple[str, ...]:
    """Słowa nazwy bez dopisków w nawiasach (baza ma tam kraj albo wyjaśnienie po polsku), lat i liczb."""
    t = re.sub(r"\([^)]*\)", " ", nazwa.lower().replace("ł", "l"))
    t = unicodedata.normalize("NFKD", t).encode("ascii", "ignore").decode()
    return tuple(dict.fromkeys(s for s in re.findall(r"[a-z0-9]+", t)
                               if len(s) > 1 and not s.isdigit() and s not in POMIJANE))


def zgodnosc(a: tuple[str, ...], b: tuple[str, ...]) -> float:
    """0, gdy to różne okazje; inaczej udział wspólnych słów znaczących (bez `OGOLNE`). Ta sama okazja: większość
    słów znaczących krótszej nazwy jest w dłuższej, a gdy krótsza ma jedno takie słowo, obie od niego się zaczynają
    („Antler” = „Antler (pre-seed)”, ale „AI Safety Grants” ≠ „Nebius AI Builder compute grants”); nazwy z samych
    słów ogólnych muszą być równe."""
    za, zb = [s for s in a if s not in OGOLNE], [s for s in b if s not in OGOLNE]
    if not za or not zb:
        return 1.0 if a and set(a) == set(b) else 0.0
    wspolne, krotsza = set(za) & set(zb), min(len(za), len(zb))
    if len(wspolne) / krotsza < 0.6 or (krotsza == 1 and za[0] != zb[0]):
        return 0.0
    return len(wspolne) / len(set(za) | set(zb))


def baza(sciezka: Path) -> list[dict]:
    if not sciezka.exists():
        return []
    db = sqlite3.connect(f"file:{sciezka}?mode=ro", uri=True)
    db.row_factory = sqlite3.Row
    try:
        return [{**dict(r), "_t": tokeny(r["nazwa"]), "_l": {link(r["url"]), link(r["zrodlo"])} - {""}}
                for r in db.execute("SELECT id, nazwa, url, zrodlo, termin, status FROM okazje")]
    finally:
        db.close()


def wykluczenie(p: dict) -> str | None:
    tresc = " ".join(filter(None, [p["nazwa"], p["opis"], p["url"]]))
    return next((opis for wzor, opis in ZAMKNIETA_RE if wzor.search(tresc)), None)


def porownaj(pozycje: list[dict], wpisy: list[dict], dzis: dt.date, poprzednie: dict[str, str]) -> dict:
    """Kandydaci spoza bazy (bez listy zamkniętej) i wpisy z bazy, którym tracker podaje inny termin; inny termin
    tylko przy dopasowaniu po linku albo gdy jeden wpis bazy pasuje do jednej pozycji trackera (ogólny wpis
    „Techstars” nie dostaje terminu każdego programu Techstars)."""
    kandydaci, pominiete, trafienia, widziane = [], [], {}, set()
    for p in pozycje:
        k = klucz(p)
        if k in widziane:
            continue
        widziane.add(k)
        t = tokeny(p["nazwa"])
        linki = set() if p.get("_wspolny_link") else {link(p["url"]), link(p.get("zglos"))} - {""}
        jest, po_linku = next((w for w in wpisy if linki & w["_l"]), None), True
        if jest is None:
            ocena, jest = max(((zgodnosc(t, w["_t"]), w) for w in wpisy), key=lambda x: x[0], default=(0.0, None))
            jest, po_linku = (jest if ocena else None), False
        if jest:
            trafienia.setdefault(jest["id"], []).append((p, po_linku, jest))
            continue
        powod = wykluczenie(p)
        if powod:
            pominiete.append({"nazwa": p["nazwa"], "url": p["url"], "tracker": p["tracker"], "powod": powod})
            continue
        kandydaci.append({**{x: v for x, v in p.items() if not x.startswith("_")}, "sprawdzone": str(dzis),
                          "od": poprzednie.get(k, str(dzis))})
    inny_termin = []
    for lista in trafienia.values():
        for p, po_linku, jest in lista:
            if ((po_linku or len(lista) == 1) and p["termin"] and jest["termin"] and p["termin"] != jest["termin"]
                    and jest["status"] in okazje.OTWARTE):
                inny_termin.append({"id": jest["id"], "nazwa": jest["nazwa"], "termin_baza": jest["termin"],
                                    "termin_tracker": p["termin"], "url": p["url"], "tracker": p["tracker"]})
    kandydaci.sort(key=lambda p: (p["termin"] in (None, "rolling"), p["termin"] or "", p["nazwa"].lower()))
    return {"kandydaci": kandydaci, "inny_termin": inny_termin, "pominiete": pominiete,
            "w_bazie": sum(map(len, trafienia.values()))}


def komorka(s: str | None, ile: int = 90) -> str:
    s = (s or "").replace("|", "/").replace("\n", " ")
    return s if len(s) <= ile else s[:ile - 1] + "…"


def raport(wynik: dict, stan: dict[str, dict], dzis: dt.date) -> list[str]:
    k = wynik["kandydaci"]
    z_terminem = [p for p in k if p["termin"] not in (None, "rolling")]
    reszta = [p for p in k if p["termin"] in (None, "rolling")]
    nowe = sum(p["od"] == str(dzis) for p in k)
    md = [f"# Trackery finansowania, {dzis}", "",
          f"Kandydaci spoza bazy: {len(k)} (z terminem {len(z_terminem)}, rolling albo bez terminu {len(reszta)}), "
          f"pierwszy raz dziś: {nowe}; w bazie już {wynik['w_bazie']}, z innym terminem w trackerze "
          f"{len(wynik['inny_termin'])}; pominięte z listy zamkniętej krajów siedziby: {len(wynik['pominiete'])}.",
          "Kandydat to trop: kwotę, warunki i termin sprawdzam na stronie programu, zanim wpis trafi do bazy "
          "(`okazje.py dodaj`).", ""]
    if z_terminem:
        md += ["## Z terminem", "", "| Termin | Nazwa | Kwota | Region | Opis | Tracker | Od |", "|---|---|---|---|---|---|---|"]
        md += [f"| {p['termin']} | [{komorka(p['nazwa'], 80)}]({p['url']}) | {komorka(p['kwota'], 40)} | "
               f"{komorka(p['region'], 20)} | {komorka(p['opis'])} | {p['tracker']} | {p['od']} |" for p in z_terminem]
    if reszta:
        md += ["", "## Rolling albo bez terminu", "", "| Termin | Nazwa | Kwota | Opis | Tracker | Od |", "|---|---|---|---|---|---|"]
        md += [f"| {p['termin'] or '?'} | [{komorka(p['nazwa'], 80)}]({p['url']}) | {komorka(p['kwota'], 40)} | "
               f"{komorka(p['opis'])} | {p['tracker']} | {p['od']} |" for p in reszta]
    if wynik["inny_termin"]:
        md += ["", "## W bazie, inny termin w trackerze", ""]
        md += [f"- `{x['id']}`: baza {x['termin_baza']}, {x['tracker']} {x['termin_tracker']} ([strona]({x['url']}))"
               for x in wynik["inny_termin"]]
    if wynik["pominiete"]:
        md += ["", "## Pominięte: lista zamknięta krajów siedziby", ""]
        md += [f"- [{komorka(x['nazwa'], 80)}]({x['url']}), {x['tracker']}: {x['powod']}" for x in wynik["pominiete"]]
    md += ["", f"## Źródła (sprawdzone {dzis})", "", "| Tracker | Adres | Stan |", "|---|---|---|"]
    md += [f"| {n} | {s['url']} | {s['stan']} |" for n, s in stan.items()]
    return md


def podsumowanie(wynik: dict, stan: dict[str, dict], dzis: dt.date, plik: Path) -> list[str]:
    k = wynik["kandydaci"]
    nowe = [p for p in k if p["od"] == str(dzis)]
    linie = [f"Trackery finansowania: {len(k)} kandydatów spoza bazy, pierwszy raz dziś {len(nowe)}; "
             f"w bazie z innym terminem {len(wynik['inny_termin'])}; pominięte z listy zamkniętej {len(wynik['pominiete'])}."]
    blisko = [p for p in nowe if p["termin"] not in (None, "rolling")][:5]
    linie += [f"- {p['termin']} {komorka(p['nazwa'], 70)} ({p['tracker']})" for p in blisko]
    linie += [f"- inny termin: {x['id']} baza {x['termin_baza']}, tracker {x['termin_tracker']}" for x in wynik["inny_termin"][:3]]
    bledy = [f"{n} ({s['stan']})" for n, s in stan.items() if s["stan"].startswith("błąd")]
    if bledy:
        linie.append("Nie odczytane: " + "; ".join(bledy))
    linie.append(f"Pełna lista: {plik}")
    return linie


def main(argv: list[str] | None = None, dzis: dt.date | None = None, pobieracz: Pobieracz = pobierz) -> int:
    domyslna = Path(okazje.domyslna_baza())
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--baza", default=str(domyslna))
    ap.add_argument("--katalog", default=str(domyslna.resolve().parents[1] / "out"))
    a = ap.parse_args(argv)
    dzis = dzis or dt.datetime.now(dt.timezone.utc).date()
    katalog = Path(a.katalog)
    plik_json, plik_md = katalog / "trackery-kandydaci.json", katalog / "trackery-kandydaci.md"
    poprzednie: dict[str, str] = {}
    if plik_json.exists():
        try:
            poprzednie = {klucz(p): p["od"] for p in json.loads(plik_json.read_text(encoding="utf-8"))["kandydaci"]}
        except (ValueError, KeyError, TypeError):
            poprzednie = {}
    pozycje, stan = zbierz(katalog, dzis, pobieracz)
    wynik = porownaj(pozycje, baza(Path(a.baza)), dzis, poprzednie)
    plik_md.write_text("\n".join(raport(wynik, stan, dzis)) + "\n", encoding="utf-8")
    plik_json.write_text(json.dumps({"dzien": str(dzis), "zrodla": stan, **wynik}, ensure_ascii=False, indent=1),
                         encoding="utf-8")
    print("\n".join(podsumowanie(wynik, stan, dzis, plik_md)))
    return 0


if __name__ == "__main__":
    sys.exit(main())
