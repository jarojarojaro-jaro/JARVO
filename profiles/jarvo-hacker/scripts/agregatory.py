#!/usr/bin/env python3
"""Codzienne źródła radaru Hackera: pobiera agregatory hackathonów i konkursów, łączy powtórki, porównuje z bazą
i wypisuje, co jest do sprawdzenia (online albo hybryda, spoza bazy, pula od progu).

    agregatory.py [--katalog out] [--min-pula 5000]

Źródła (publiczne, bez logowania, jeden odczyt dziennie, kopia w `<katalog>/.zrodla/`): DevGrants Daily (`/all/`,
karty hackathon i bounty), HackList (`/api/opportunities`), Hackathon Hub (`/llms-full.txt`), BuildJams (RSS),
advance.to (RSS, kategoria konkursów), make.fun (`/api/competitions`), Hackathon Radar (strona `/database`, dane
z payloadu RSC, trwające i nadchodzące po 100 na stronę; `/api/` zabrania robots), AIHackathon.app (karty `/`
z prawami do kodu L1 do L4), WhatDaHack.pl (lista nadchodzących ze strony głównej i karty `/events/`), Zindi
(`api.zindi.world/v1/competitions`, z którego czyta strona), Superteam Earn (`/api/listings`), AllHackathons
(`/hackathons/` otwarte i nadchodzące), Tatum (`/hackathons/api/hackathons`, lista Web3 z kilku katalogów).
Kilka stron jednego źródła czyta po kolei z przerwą. Granty, akceleratory i stypendia pomija (to Bigshort). Wynik:
`<katalog>/ZRODLA.md` i `<katalog>/zrodla.json`, a na wyjściu te same liczby i lista. Pula w USD jest przybliżona
(kursy stałe, do progu); termin z agregatora bywa terminem wejścia albo datą wydarzenia, termin zgłoszenia zawsze
ze strony zasad. Prawa do kodu (L1 do L4 z AIHackathon.app) są przy pozycji w tabeli i w osobnej sekcji. Skrypt
niczego nie dopisuje do bazy.
"""

from __future__ import annotations

import argparse
import datetime as dt
import html
import json
import re
import sqlite3
import sys
import time
import unicodedata
import urllib.parse
import urllib.request
from pathlib import Path
from typing import Callable

sys.path.insert(0, str(Path(__file__).resolve().parent))
import hackatony  # noqa: E402

UA = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36"
KURS = {"$": 1.0, "US$": 1.0, "USD": 1.0, "USDT": 1.0, "USDC": 1.0, "USDG": 1.0, "€": 1.08, "EUR": 1.08, "£": 1.27,
        "GBP": 1.27, "PLN": 0.25, "ZŁ": 0.25, "₹": 0.012, "INR": 0.012}
WALUTA = r"US\$|\$|€|£|₹|USDT|USDC|USDG|USD|EUR|GBP|PLN|zł|INR"
MNOZNIK = {"k": 1e3, "thousand": 1e3, "m": 1e6, "mln": 1e6, "million": 1e6}
KWOTA = re.compile(rf"(?P<w1>{WALUTA})\s?(?P<l1>\d[\d,.]*)\s?(?P<m1>k|m|mln|million|thousand)?\b"
                   rf"|(?P<l2>\d[\d,.]*)\s?(?P<m2>k|m|mln|million|thousand)?\s?(?P<w2>{WALUTA})(?![A-Za-z])", re.I)
MIESIACE = {m: i + 1 for i, m in enumerate(("jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"))}
AI = re.compile(r"\b(ai|llms?|agents?|agentic|gpt|gemini|claude|genai|generative|machine learning|ml|rag|"
                r"deep learning|neural|kaggle|artificial intelligence)\b", re.I)
PRAWA_KODU = {"L1": "kod zostaje u autora, sponsor tylko ocenia", "L2": "sponsor używa nazwiska i wizerunku w promocji",
              "L3": "kod trzeba wydać jako open source",
              "L4": "sponsor może budować i sprzedawać produkty z kodu, bez kodu Enigmy"}
PRZERWA = 1.0   # sekundy między stronami jednego źródła (jedno zapytanie naraz)
NAGLOWKI = {"apps.tatum.io": {"Accept": "application/json", "Referer": "https://apps.tatum.io/hackathons"}}
POMIJANE = {"hackathon", "hackathons", "hack", "the", "a", "an", "of", "and", "for", "on", "in", "with", "to", "by", "x",
            "edition", "global", "ai", "agent", "agents", "build", "builder", "challenge", "competition", "contest", "jam",
            "game", "online", "open", "program", "prize", "prizes", "cash", "usd", "usdt", "usdc", "up", "season", "k", "m",
            "bug", "bounty", "bounties", "reward", "rewards", "security", "contract", "contracts", "immunefi",
            "sherlock", "hackerone", "cantina", "hackenproof", "bugcrowd", "intigriti", "yeswehack", "kaggle", "devpost",
            "dorahacks", "unstop", "lablab"}
OGOLNE_NA_POCZATKU = {"one", "new", "first", "best", "your", "our", "my", "world", "international", "national", "european",
                      "student", "students", "university", "community", "creative", "future", "data", "web", "code",
                      "dev", "developer", "developers", "tech", "health", "healthcare", "climate", "green", "smart",
                      "digital", "cyber", "space", "robot", "robotics", "machine", "deep", "quantum", "crypto",
                      "blockchain", "defi", "summer", "winter", "spring", "autumn", "fall", "hacking", "make",
                      "sum", "promote", "roast", "funniest", "most", "all", "how", "what", "why", "google", "microsoft",
                      "apple", "amazon", "aws", "meta", "openai", "nvidia", "solana", "base", "ethereum", "create",
                      "lovable", "cursor", "start", "big", "claude", "codex", "grok", "day", "physical", "dawn", "build"}


def pobierz(url: str) -> str:
    req = urllib.request.Request(url, headers={"User-Agent": UA, "Accept-Encoding": "identity",
                                               **NAGLOWKI.get(urllib.parse.urlsplit(url).hostname or "", {})})
    with urllib.request.urlopen(req, timeout=40) as r:
        return r.read().decode("utf-8", "ignore")


def tekst(s: str) -> str:
    s = re.sub(r"<!\[CDATA\[(.*?)\]\]>", r"\1", s or "", flags=re.S)
    return html.unescape(re.sub(r"\s+", " ", re.sub(r"<[^>]+>", " ", s))).strip()


def liczba(s: str) -> float | None:
    s = s.rstrip(".,")
    if "," in s and "." in s:
        s = s.replace(".", "").replace(",", ".") if s.rfind(",") > s.rfind(".") else s.replace(",", "")
    elif "," in s:
        s = s.replace(",", "") if len(s.split(",")[-1]) == 3 else s.replace(",", ".")
    elif s.count(".") > 1 or (s.count(".") == 1 and len(s.split(".")[-1]) == 3):
        s = s.replace(".", "")
    try:
        return float(s)
    except ValueError:
        return None


def pula_usd(s: str) -> int | None:
    """Największa kwota z walutą w tekście, w USD; linki i daty nie są kwotami, spacja dzieli tysiące („7 500 zł”)."""
    s = re.sub(r"https?://\S+|\b\d{4}-\d{2}-\d{2}\b", " ", s or "")
    s = re.sub(r"(?<=\d)[ \u00a0\u202f](?=\d{3}(?!\d))", "", s)
    best = None
    for m in KWOTA.finditer(s):
        v = liczba(m["l1"] or m["l2"])
        if v is None:
            continue
        v *= MNOZNIK.get((m["m1"] or m["m2"] or "").lower(), 1) * KURS[(m["w1"] or m["w2"]).upper()]
        best = max(best or 0, int(v))
    return best


def data(s: str) -> str | None:
    """Ostatnia data w tekście jako RRRR-MM-DD (ISO, „25 Nov 2026”, „Nov 25, 2026”)."""
    s = s or ""
    iso = re.findall(r"\b(\d{4})-(\d{2})-(\d{2})", s)
    if iso:
        return "-".join(iso[-1])
    for d, m, r in reversed(re.findall(r"\b(\d{1,2})\s+([A-Za-z]{3})[a-z]*\.?,?\s+(\d{4})", s)):
        if m.lower() in MIESIACE:
            return f"{r}-{MIESIACE[m.lower()]:02d}-{int(d):02d}"
    for m, d, r in reversed(re.findall(r"\b([A-Za-z]{3})[a-z]*\.?\s+(\d{1,2}),?\s+(\d{4})", s)):
        if m.lower() in MIESIACE:
            return f"{r}-{MIESIACE[m.lower()]:02d}-{int(d):02d}"
    return None


def tryb(s: str) -> str:
    s = (s or "").lower()
    if "hybrid" in s:
        return "hybryda"
    if re.search(r"in[- ]person|onsite|on-site|offline", s):
        return "na miejscu"
    if re.search(r"online|remote|virtual", s):
        return "online"
    return "?"


def pozycja(nazwa: str, link: str, zrodlo: str, typ: str, pula: str, termin: str | None, tryb_: str, opis: str,
            prawa_kodu: str | None = None) -> dict:
    return {"nazwa": nazwa.strip(), "link": link, "zrodla": [zrodlo], "typ": typ, "pula_tekst": pula.strip(),
            "pula_usd": pula_usd(pula), "termin": termin, "tryb": tryb_, "ai": bool(AI.search(f"{nazwa} {opis}")),
            "prawa_kodu": prawa_kodu}


def dgd(h: str) -> list[dict]:
    out = []
    for href, typ, body in re.findall(r'<a class="card" href="(/items/[^"]+)"[^>]*data-type="([^"]*)"[^>]*>(.*?)</a>', h, re.S):
        if typ not in ("hackathon", "bounty"):
            continue
        fakty = {tekst(k): tekst(v) for k, v in re.findall(r'fact__label">(.*?)</span><span class="fact__value">(.*?)</span>', body, re.S)}
        tytul = re.search(r'card__title">(.*?)</h3>', body, re.S)
        opis = tekst((re.search(r'card__summary">(.*?)</p>', body, re.S) or [None, ""])[1])
        out.append(pozycja(tekst(tytul[1]) if tytul else href, "https://devgrantsdaily.com" + href, "DevGrants Daily", typ,
                           fakty.get("Amount", ""), data(fakty.get("Deadline", "")), tryb(opis), opis))
    return out


def hacklist(x: str) -> list[dict]:
    d = json.loads(x)
    return [pozycja(i.get("title") or "", i.get("apply_url") or i.get("url") or "", "HackList", i["type"],
                    i.get("prize") or "", data(i.get("deadline") or i.get("deadline_text") or ""), tryb(i.get("format") or ""),
                    f"{i.get('category') or ''} {i.get('description') or ''}")
            for i in d.get("items", []) if i.get("type") in ("hackathon", "bounty")]


def hackathonhub(x: str) -> list[dict]:
    out = []
    for blok in re.split(r"\n(?=## )", x):
        if not blok.startswith("## "):
            continue
        pola = {k.lower(): v.strip() for k, v in re.findall(r"- \*\*(.+?):\*\*\s*(.+)", blok)}
        if pola.get("type") not in ("hackathon", "competition", "challenge"):
            continue
        out.append(pozycja(blok.split("\n", 1)[0][3:], pola.get("url", ""), "Hackathon Hub", pola["type"], pola.get("prize", ""),
                           data(pola.get("date", "")), tryb(pola.get("format", "")), f"{pola.get('tags', '')} {blok[:600]}"))
    return out


def rss(x: str, zrodlo: str, kategoria: str | None = None) -> list[dict]:
    out = []
    for it in re.findall(r"<item>(.*?)</item>", x, re.S):
        pole = lambda t: tekst((re.search(rf"<{t}[^>]*>(.*?)</{t}>", it, re.S) or [None, ""])[1])  # noqa: E731
        if kategoria and kategoria not in pole("category"):
            continue
        opis = pole("description")
        nagrody = re.search(r"Prizes?:\s*([^.]*(?:\.\d[^.]*)*)", opis)
        zamyka = re.search(r"(?:Closes?|Deadline)[:\s]+(.+)", opis)
        nazwa = re.sub(r"\s*·\s*deadline.*$", "", pole("title"), flags=re.I)
        out.append(pozycja(nazwa, pole("link"), zrodlo, "hackathon" if zrodlo == "BuildJams" else "konkurs",
                           nagrody[1] if nagrody else opis, data(zamyka[1]) if zamyka else None, tryb(opis), opis))
    return out


def makefun(x: str) -> list[dict]:
    return [pozycja(i.get("title") or "", "https://make.fun" + (i.get("url") or ""), "make.fun", "konkurs",
                    f"${i['rewardAmount']}" if i.get("rewardAmount") else "", data(i.get("deadline") or ""), "online",
                    f"{i.get('category') or ''} {i.get('description') or ''}")
            for i in json.loads(x).get("items", [])]


def rsc(h: str, klucz: str) -> dict:
    """Obiekt spod `"klucz":` w payloadzie RSC strony Next.js (fragmenty `self.__next_f.push([1,"…"])` sklejone)."""
    t = "".join(json.loads(f'"{f}"') for f in re.findall(r'self\.__next_f\.push\(\[1,"((?:[^"\\]|\\.)*)"\]\)', h))
    i = t.find(f'"{klucz}":')
    if i < 0:
        raise ValueError(f"brak {klucz} w payloadzie RSC")
    return json.JSONDecoder().raw_decode(t, i + len(klucz) + 3)[0]


def radar_strony(url: str, pobieracz: Callable[[str], str]) -> str:
    """Hackathon Radar: kolejne strony `/database` aż do ostatniej (najwyżej 20), do kopii idzie samo `data`."""
    wszystkie: list[dict] = []
    for strona in range(1, 21):
        d = rsc(pobieracz(f"{url}&page={strona}"), "hackathonsData")
        wszystkie += d.get("data") or []
        if not (d.get("pagination") or {}).get("hasNext"):
            break
        time.sleep(PRZERWA)
    return json.dumps({"data": wszystkie}, ensure_ascii=False)


def hackathonradar(x: str) -> list[dict]:
    out = []
    for i in json.loads(x)["data"]:
        if i.get("listing_kind") not in ("hackathon", None) or i.get("is_deleted"):
            continue
        usd, pula = i.get("prize_pool_usd"), i.get("prize_pool")
        tekst_puli = (f"{round(usd):,} USD" if usd else
                      f"{pula:,} {(i.get('prize_currency') or '').replace('$$', 'USD')}" if pula else "")
        out.append(pozycja(i.get("title") or "", i.get("website_url") or i.get("registration_url") or "", "Hackathon Radar",
                           "hackathon", tekst_puli, data(i.get("end_at") or i.get("start_at") or ""), tryb(i.get("type") or ""),
                           f"{' '.join(i.get('categories') or [])} {i.get('description') or ''}"))
    return out


def aihackathon(h: str) -> list[dict]:
    """Karty biletów AIHackathon.app: nagroda, prawa do kodu (L1 do L4), termin zapisów; serwis zbiera hackathony online."""
    out = []
    for b in re.findall(r'<article class="tk-item"[^>]*>(.*?)</article>', h, re.S):
        link = re.search(r'class="tk-link" href="([^"]+)"[^>]*>(.*?)</a>', b, re.S)
        if not link:
            continue
        fakty = {tekst(k): tekst(v) for k, v in
                 re.findall(r'<span class="label">(.*?)<span class="sep">.*?</span></span>(.*?)</div>', b, re.S)}
        kiedy = re.search(r'class="tk-when" datetime="([^"]+)"', b)
        notki = " ".join(tekst(n) for n in re.findall(r'<p class="tk-note">(.*?)</p>', b, re.S))
        prawa = re.match(r"L[1-4]\b", fakty.get("Code rights", ""))
        klasa = tekst((re.search(r'class="tk-class">(.*?)</span>', b, re.S) or [None, ""])[1])
        przez = tekst((re.search(r'class="tk-by">(.*?)</p>', b, re.S) or [None, ""])[1])
        org, _, nazwa = tekst(link[2]).partition(" · ")   # „Kiro · Kiroween 2026”: organizator z „By Kiro (AWS)” odpada
        nazwa = nazwa if nazwa and org in przez else tekst(link[2])
        out.append(pozycja(nazwa, "https://aihackathon.app" + link[1], "AIHackathon.app",
                           "hackathon", fakty.get("Cash prize", ""), data(kiedy[1]) if kiedy else None,
                           tryb(notki) if tryb(notki) != "?" else "online", f"AI {klasa} {notki}",
                           prawa[0] if prawa else None))
    return out


def jsonld(h: str) -> list[dict]:
    return [json.loads(s) for s in re.findall(r'<script type="application/ld\+json"[^>]*>(.*?)</script>', h, re.S)]


def whatdahack_strony(url: str, pobieracz: Callable[[str], str]) -> str:
    """WhatDaHack.pl: lista nadchodzących z JSON-LD strony głównej (sitemap ma też archiwum), potem karta każdego
    wydarzenia: JSON-LD `Event` i pole „Pula” (najwyżej 60 kart); karta bez ogłoszonego terminu nie ma `Event`,
    zostaje wtedy nazwa i adres z listy."""
    lista = next((d["mainEntity"]["itemListElement"] for d in jsonld(pobieracz(url))
                  if d.get("@type") == "CollectionPage"), [])
    karty = []
    for el in lista[:60]:
        time.sleep(PRZERWA)
        h = pobieracz(el["url"])
        ev = next((d for d in jsonld(h) if d.get("@type") == "Event"), {"name": el.get("name"), "url": el["url"]})
        pula = re.search(r">Pula</span>(.*?)</div>", h, re.S)
        karty.append({**ev, "pula": tekst(pula[1]) if pula else ""})
    return json.dumps(karty, ensure_ascii=False)


def whatdahack(x: str) -> list[dict]:
    tryby = {"Online": "online", "Offline": "na miejscu", "Mixed": "hybryda"}
    return [pozycja(e.get("name") or "", e.get("url") or "", "WhatDaHack.pl", "hackathon", e.get("pula") or "",
                    data(e.get("endDate") or e.get("startDate") or ""),
                    tryby.get(re.sub(r".*/|EventAttendanceMode$", "", e.get("eventAttendanceMode") or ""), "?"),
                    e.get("description") or "")
            for e in json.loads(x)]


def zindi(x: str) -> list[dict]:
    return [pozycja(i.get("title") or "", f"https://zindi.world/competitions/{i['id']}", "Zindi",
                    "hackathon" if i.get("kind") == "hackathon" else "konkurs", i.get("reward") or "",
                    data(i.get("entries_close_at") or i.get("end_time") or ""), "online",
                    f"{i.get('organization') or ''} machine learning")
            for i in json.loads(x).get("data", [])
            if i.get("open") and not i.get("is_access_restricted") and not i.get("secret_code_required")]


def superteam(x: str) -> list[dict]:
    """Superteam Earn: jednorazowe bounty i hackathony z terminem (to konkursy, nie stałe programy); `project` to zlecenia."""
    return [pozycja(i.get("title") or "", f"https://superteam.fun/earn/listing/{i.get('slug')}", "Superteam Earn",
                    "hackathon" if i.get("type") == "hackathon" else "konkurs",
                    f"{i['rewardAmount']} {i.get('token') or ''}" if i.get("rewardAmount") else "",
                    data(i.get("deadline") or ""), "online", i.get("title") or "")
            for i in json.loads(x) if i.get("type") in ("bounty", "hackathon") and i.get("status") == "OPEN"]


def allhackathons_strony(url: str, pobieracz: Callable[[str], str]) -> str:
    strony = []
    for i, status in enumerate(("open", "upcoming")):
        if i:
            time.sleep(PRZERWA)
        strony.append(pobieracz(f"{url}?status={status}"))
    return "\n".join(strony)


def allhackathons(h: str) -> list[dict]:
    out = []
    for blok in re.split(r'<div class="row align-items-center', h)[1:]:
        link = re.search(r'<a href="(/hackathon/[^"]+)" class="h5[^"]*">(.*?)</a>\s*<p>(.*?)</p>\s*<div>(.*?)</div>', blok, re.S)
        if not link or tekst(link[4]) == "Ended":
            continue
        znaczek = tekst((re.search(r'<span class="badge[^"]*">(.*?)</span>', blok, re.S) or [None, ""])[1])
        tematy = " ".join(tekst(t) for t in re.findall(r'<a href="/themes/[^"]*">(.*?)</a>', blok, re.S))
        out.append(pozycja(tekst(link[2]), "https://allhackathons.com" + link[1], "AllHackathons", "hackathon", "",
                           data(tekst(link[3])), tryb(znaczek), f"{tematy} {tekst(blok)[:400]}"))
    return out


def tatum(x: str) -> list[dict]:
    """Tatum: katalog Web3 zebrany z AllHackathons, Luma, DoraHacks, ETHGlobal, Devpost, Devfolio, TAIKAI i Unstop."""
    return [pozycja(i.get("name") or "", i.get("url") or "", "Tatum", "hackathon",
                    f"${i['prizeUsd']:,}" if i.get("prizeUsd") else "", data(i.get("endsAt") or i.get("startsAt") or ""),
                    tryb(i.get("format") or ""), f"{i.get('summary') or ''} {' '.join(i.get('blockchains') or [])}")
            for i in json.loads(x).get("hackathons", []) if i.get("eventType") == "hackathon" and i.get("status") != "ended"]


ZRODLA: dict[str, tuple[str, Callable[[str], list[dict]]]] = {
    "DevGrants Daily": ("https://devgrantsdaily.com/all/", dgd),
    "HackList": ("https://hacklist.io/api/opportunities", hacklist),
    "Hackathon Hub": ("https://hackathonhub.eu/llms-full.txt", hackathonhub),
    "BuildJams": ("https://jams.shippedby.app/feed.xml", lambda x: rss(x, "BuildJams")),
    "advance.to": ("https://advance.to/feed.xml", lambda x: rss(x, "advance.to", "Competitions")),
    "make.fun": ("https://make.fun/api/competitions?status=open", makefun),
    "Hackathon Radar": ("https://www.hackathonradar.com/database?active=true&limit=100", hackathonradar),
    "AIHackathon.app": ("https://aihackathon.app/", aihackathon),
    "WhatDaHack.pl": ("https://whatdahack.pl/", whatdahack),
    "Zindi": ("https://api.zindi.world/v1/competitions?page=0&per_page=50&active=true", zindi),
    "Superteam Earn": ("https://superteam.fun/api/listings", superteam),
    "AllHackathons": ("https://allhackathons.com/hackathons/", allhackathons),
    "Tatum": ("https://apps.tatum.io/hackathons/api/hackathons", tatum),
}
# Źródła czytane w kilku zapytaniach (po kolei, z przerwą); pozostałe to jedno zapytanie pod adres z ZRODLA.
ODCZYT: dict[str, Callable[[str, Callable[[str], str]], str]] = {
    "Hackathon Radar": radar_strony, "WhatDaHack.pl": whatdahack_strony, "AllHackathons": allhackathons_strony}


def tokeny(nazwa: str) -> tuple[str, ...]:
    """Znaczące słowa nazwy w kolejności (bez lat, liczb i słów, które ma prawie każdy konkurs)."""
    t = unicodedata.normalize("NFKD", nazwa.lower().replace("ł", "l")).encode("ascii", "ignore").decode()
    return tuple(dict.fromkeys(s for s in re.findall(r"[a-z0-9]+", t) if not s.isdigit() and s not in POMIJANE))


def podobne(a: tuple[str, ...], b: tuple[str, ...]) -> bool:
    """Ta sama okazja: krótsza nazwa prawie cała w dłuższej („Pi Next Hackathon (Pi Network)” = „Pi Next Hackathon
    2026: 200,000 USDT for apps on Pi”) albo krótka nazwa to marka z początku dłuższej („QNX Global Hackathon” =
    „QNX Global Hackathon 2026”, „Kiroween 2026” = „Kiroween 2026: Kiro hackathon”)."""
    if not a or not b:
        return False
    wspolne, krotsza = set(a) & set(b), min(len(a), len(b))
    if len(wspolne) >= 2 and len(wspolne) / krotsza >= 0.6:
        return True
    return (krotsza <= 2 and len(wspolne) / krotsza >= 0.5 and a[0] == b[0] and len(a[0]) >= 3
            and a[0] not in OGOLNE_NA_POCZATKU)


def scal(pozycje: list[dict]) -> list[dict]:
    """Ta sama okazja z kilku źródeł = jeden wiersz (źródła razem, największa znana pula, najwcześniejszy termin);
    nazwę porównuje z każdą nazwą, pod którą wiersz już wystąpił."""
    wynik: list[dict] = []
    for p in pozycje:
        t = tokeny(p["nazwa"])
        jest = next((w for w in wynik if any(podobne(t, x) for x in w["_t"])), None)
        if not jest:
            wynik.append({**p, "_t": [t], "_linki": [p["link"].rstrip("/")]})
            continue
        jest["_t"].append(t)
        jest["_linki"].append(p["link"].rstrip("/"))
        jest["zrodla"] += [z for z in p["zrodla"] if z not in jest["zrodla"]]
        if (p["pula_usd"] or 0) > (jest["pula_usd"] or 0):
            jest["pula_usd"], jest["pula_tekst"] = p["pula_usd"], p["pula_tekst"]
        if p["termin"] and (not jest["termin"] or p["termin"] < jest["termin"]):
            jest["termin"] = p["termin"]
        jest["ai"] |= p["ai"]
        jest["tryb"] = jest["tryb"] if jest["tryb"] != "?" else p["tryb"]
        jest["prawa_kodu"] = jest["prawa_kodu"] or p["prawa_kodu"]
    return wynik


def w_bazie(sciezka: Path) -> list[tuple[str, tuple[str, ...], str]]:
    if not sciezka.exists():
        return []
    db = sqlite3.connect(f"file:{sciezka}?mode=ro", uri=True)
    try:
        return [(r[0], tokeny(r[1]), (r[2] or "").rstrip("/")) for r in db.execute("SELECT id, nazwa, url FROM hackatony")]
    finally:
        db.close()


def zbierz(katalog: Path, dzis: dt.date, pobieracz: Callable[[str], str] = pobierz) -> tuple[list[dict], dict[str, str]]:
    kopia = katalog / ".zrodla"
    kopia.mkdir(parents=True, exist_ok=True)
    pozycje, stan = [], {}
    for nazwa, (url, parser) in ZRODLA.items():
        plik = kopia / f"{re.sub(r'[^a-z0-9]+', '-', nazwa.lower())}-{dzis}.txt"
        try:
            if not plik.exists():
                plik.write_text(ODCZYT[nazwa](url, pobieracz) if nazwa in ODCZYT else pobieracz(url), encoding="utf-8")
            z = parser(plik.read_text(encoding="utf-8"))
            stan[nazwa] = str(len(z))
            pozycje += z
        except Exception as e:  # jedno padnięte źródło nie zatrzymuje reszty; błąd widać w raporcie
            plik.unlink(missing_ok=True)
            stan[nazwa] = f"błąd: {type(e).__name__}: {str(e)[:80]}"
    for stary in kopia.glob("*.txt"):
        if not stary.stem.endswith(str(dzis)):
            stary.unlink()
    return pozycje, stan


def raport(pozycje: list[dict], stan: dict[str, str], baza: list[tuple[str, tuple[str, ...], str]], dzis: dt.date,
           min_pula: int) -> tuple[list[str], dict]:
    otwarte = scal([p for p in pozycje if p["nazwa"] and (not p["termin"] or p["termin"] >= str(dzis))])
    for p in otwarte:
        nazwy, linki = p.pop("_t"), p.pop("_linki")
        p["w_bazie"] = next((hid for hid, bt, url in baza if any(podobne(t, bt) for t in nazwy) or (url and url in linki)), None)
    zdalne = [p for p in otwarte if p["tryb"] != "na miejscu"]
    nowe = [p for p in zdalne if not p["w_bazie"]]
    od_progu = sorted((p for p in nowe if (p["pula_usd"] or 0) >= min_pula), key=lambda p: -(p["pula_usd"] or 0))
    konkursy = [p for p in od_progu if p["typ"] != "bounty"]
    bounty = [p for p in od_progu if p["typ"] == "bounty"]
    bez_puli = [p for p in nowe if p["pula_usd"] is None and p["ai"] and p["typ"] != "bounty"]
    kw = lambda n: format(n, ",d").replace(",", " ")  # noqa: E731
    tabela = lambda lista: ["| # | Nazwa | Pula USD | Termin w źródle | Tryb | AI | Prawa do kodu | Źródła |",  # noqa: E731
                            "|---|---|---|---|---|---|---|---|"] + [
        f"| {i} | [{p['nazwa'][:70]}]({p['link']}) | {kw(p['pula_usd'])} | {p['termin'] or '?'} | {p['tryb']} | "
        f"{'tak' if p['ai'] else ''} | {p['prawa_kodu'] or ''} | {' + '.join(p['zrodla'])} |" for i, p in enumerate(lista, 1)]
    z_prawami = sorted((p for p in otwarte if p["prawa_kodu"]), key=lambda p: (p["prawa_kodu"], p["termin"] or ""))
    md = [f"# Źródła radaru, {dzis}", "",
          f"Otwarte dziś: {len(otwarte)} hackathonów, konkursów i bounty (powtórki z kilku źródeł liczone raz); online "
          f"albo hybryda: {len(zdalne)}; z nich w bazie: {len(zdalne) - len(nowe)}.",
          f"Do sprawdzenia (online albo hybryda, spoza bazy, pula od {kw(min_pula)} USD): {len(konkursy)} hackathonów "
          f"i konkursów, z nich o AI {sum(p['ai'] for p in konkursy)}; do tego {len(bounty)} stałych programów bounty.", ""]
    if konkursy:
        md += ["## Hackathony i konkursy do sprawdzenia", ""] + tabela(konkursy)
    if bez_puli:
        md += ["", f"## Online o AI spoza bazy, pula nieznana ({len(bez_puli)})", ""]
        md += [f"- [{p['nazwa'][:80]}]({p['link']}), termin {p['termin'] or '?'}, {' + '.join(p['zrodla'])}"
               + (f", prawa do kodu {p['prawa_kodu']}" if p["prawa_kodu"] else "") for p in bez_puli]
    if bounty:
        md += ["", "## Bounty spoza bazy (programy stałe)", ""] + tabela(bounty)
    if z_prawami:
        md += ["", f"## Prawa do kodu z AIHackathon.app ({len(z_prawami)}, także w bazie)", ""]
        md += [f"- {k}: {v}." for k, v in PRAWA_KODU.items()] + [""]
        md += [f"- {p['prawa_kodu']} [{p['nazwa'][:80]}]({p['link']}), termin {p['termin'] or '?'}"
               + (f", w bazie: `{p['w_bazie']}`" if p["w_bazie"] else "") for p in z_prawami]
    ok = [int(s) for s in stan.values() if s.isdigit()]
    md += ["", "## Źródła", "", f"Razem {sum(ok)} pozycji z {len(ok)} źródeł (z {len(stan)}).", "",
           "| Źródło | Pozycji |", "|---|---|"] + [f"| {z} | {s} |" for z, s in stan.items()]
    dane = {"dzien": str(dzis), "zrodla": stan, "otwarte": len(otwarte), "online_lub_hybryda": len(zdalne),
            "prawa_kodu": PRAWA_KODU, "konkursy": konkursy, "bounty": bounty, "ai_bez_puli": bez_puli, "wszystkie": otwarte}
    return md, dane


def main(argv: list[str] | None = None, dzis: dt.date | None = None, pobieracz: Callable[[str], str] = pobierz) -> int:
    domyslny = Path(hackatony.domyslna_baza())
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--baza", default=str(domyslny))
    ap.add_argument("--katalog", default=str(domyslny.resolve().parents[1] / "out"))
    ap.add_argument("--min-pula", type=int, default=5000)
    a = ap.parse_args(argv)
    dzis = dzis or dt.datetime.now(dt.timezone.utc).date()
    katalog = Path(a.katalog)
    pozycje, stan = zbierz(katalog, dzis, pobieracz)
    md, dane = raport(pozycje, stan, w_bazie(Path(a.baza)), dzis, a.min_pula)
    (katalog / "ZRODLA.md").write_text("\n".join(md) + "\n", encoding="utf-8")
    (katalog / "zrodla.json").write_text(json.dumps(dane, ensure_ascii=False, indent=1), encoding="utf-8")
    print("\n".join(md))
    print(f"\nPełna lista: {katalog / 'ZRODLA.md'}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
