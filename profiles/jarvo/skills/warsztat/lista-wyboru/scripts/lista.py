#!/usr/bin/env python3
"""Lista do wyboru (produkty, oferty, opcje) z planem i sprawdzeniem, zanim trafi do właściciela.

    lista.py start --zlecenie "<słowa właściciela>" --ile 30-40 --kategorie a,b,c --zrodla x,y,inne
                   [--min-zrodel N] [--material bawelna] [--min-procent 95]
    lista.py dodaj --kategoria K --sklep S --model M --link URL --cena C --sklad "95% bawełna, 5% elastan" --rozmiar R
                   [--kolor K] [--widziane]
    lista.py dodaj --z-pliku pozycje.jsonl     # wiele pozycji naraz: w linii obiekt z tymi polami (bez --)
    lista.py pomin --zrodlo X --powod "<dlaczego źródło jest niedostępne>"
    lista.py sprawdz                   # tabela warunków; kod wyjścia 0 tylko, gdy wszystkie przechodzą
    lista.py wynik                     # lista w Markdownie ze stemplem, tylko po udanym `sprawdz` bez zmian po nim

Plan leży w `out/lista-wyboru.json` katalogu pracy (`--plik` zmienia). `start` zapisuje każdą kategorię i każde źródło
z zamówienia; `dodaj` liczy model jeden raz na sklep (kolor i rozmiar to warianty tej samej pozycji, nie nowe pozycje).
Ten sam model dodany jeszcze raz z innym składem dostaje nowy skład, a `--widziane` starego składu już się nie liczy.
Sklepy jednej grupy właścicielskiej (GRUPY: LPP, Inditex, H&M) liczą się jako jeden sklep. `sprawdz` wymaga: liczby
różnych modeli z zamówienia, każdej kategorii, każdego źródła nazwanego w zamówieniu (albo pominięcia z powodem),
co najmniej `--min-zrodel` sklepów albo grup (z „inne” w źródłach co najmniej PODLOGA_INNE), jednej grupy najwyżej na
UDZIAL_GRUPY pozycji, działającego linku każdej pozycji (zapytanie jak przeglądarka; sklep, który odpowiada skryptom
401/403/429/503, przechodzi tylko z pozycją oglądaną w przeglądarce, `--widziane`) i, gdy zamówienie mówi o materiale
(bawełna), składu z procentami co najmniej `--min-procent`, potwierdzonego na stronie produktu albo przeczytanego na
karcie produktu w przeglądarce (`--widziane`). `wynik` kończy się stemplem, który sprawdza panel HQ:
`Lista sprawdzona: N pozycji, M sklepów, kategorie: …`.
"""

from __future__ import annotations

import argparse
import hashlib
import html
import json
import re
import sys
import unicodedata
import urllib.error
import urllib.parse
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime, timezone
from pathlib import Path

PLIK = Path("out") / "lista-wyboru.json"
TIMEOUT = 8.0                 # s na jeden link
WATKI = 6                     # linki sprawdzane naraz
STRONA_MAKS = 3_000_000       # bajtów strony produktu do szukania składu
UDZIAL_GRUPY = 0.25           # jeden sklep albo jedna grupa najwyżej na takiej części pozycji
PODLOGA_INNE = 15             # „inne sklepy” w zamówieniu: co najmniej tyle różnych sklepów albo grup
MIN_PROCENT = 95              # domyślny próg materiału z zamówienia („basic z bawełny”)
STEMPEL = "Lista sprawdzona"
UA = ("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) "
      "Chrome/131.0.0.0 Safari/537.36")
NAGLOWKI = {"User-Agent": UA, "Accept": "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
            "Accept-Language": "pl-PL,pl;q=0.9,en;q=0.8"}
BLOKUJE = {401, 403, 429, 503}    # odpowiedź ochrony przed botami: link sprawdza dopiero przeglądarka
ZRODLA_OGOLNE = {"inne", "inne sklepy", "pozostale", "pozostale sklepy", "other", "others", "itp", "etc", "wiecej"}
SMIECI_SKLEPU = {"www", "pl", "com", "eu", "net", "shop", "sklep", "store", "outlet"}
# grupy właścicielskie (tylko pewne przynależności): sklepy jednej grupy to jeden sklep do liczby sklepów i udziału
GRUPY = {
    "LPP": {"reserved", "house", "house brand", "cropp", "mohito", "sinsay"},
    "Inditex": {"zara", "pull bear", "pull and bear", "pullandbear", "bershka", "massimo dutti", "stradivarius"},
    "H&M": {"h m", "hm", "h and m", "handm", "cos", "weekday", "other stories", "and other stories", "arket"},
}
KOLORY_EN = {"black", "white", "grey", "gray", "navy", "blue", "red", "green", "beige", "brown", "pink", "purple",
             "orange", "yellow", "olive", "cream", "charcoal", "khaki", "ecru", "camel", "lila", "jasno", "ciemno"}
KOLOR_PL = re.compile(r"^(?:jasno|ciemno)?(?:czarn|bial|szar|grafit|antracyt|granat|niebiesk|blekit|czerwon|bordow|"
                      r"burgund|zielon|oliwk|zolt|musztard|bezow|kremow|brazow|rozow|fiolet|pomarancz|turkus|mietow|"
                      r"melanz)\w*$")
ROZMIARY = {"xxs", "xs", "s", "m", "l", "xl", "xxl", "xxxl", "2xl", "3xl", "rozmiar", "rozm"}
# włókno → (wzorzec słowa bez polskich znaków, dopełniacz do tabeli)
WLOKNA = {
    "bawelna": (r"bawel\w*|cotton|coton|baumwolle|algodon", "bawełny"),
    "poliester": (r"poliester\w*|polyester\w*", "poliestru"),
    "elastan": (r"elastan\w*|elastane|spandex|lycra", "elastanu"),
    "wiskoza": (r"wiskoz\w*|viscose|rayon", "wiskozy"),
    "modal": (r"modal\w*", "modalu"),
    "len": (r"len|lnu|lniany|lniana|linen", "lnu"),
    "welna": (r"weln\w*|wool", "wełny"),
    "poliamid": (r"poliamid\w*|polyamide|nylon", "poliamidu"),
    "akryl": (r"akryl\w*|acrylic", "akrylu"),
    "lyocell": (r"lyocell|tencel", "lyocellu"),
}
MATERIAL_W_ZLECENIU = re.compile(r"bawel|cotton")
PROCENT = re.compile(r"(?<![\d.,])(\d{1,3}(?:[.,]\d+)?)\s*%")
# „liczba kroków nigdy nie jest powodem” (ZASADY Jarva): pominięcie źródła z takim powodem nie przechodzi
POWOD_ZAKAZANY = re.compile(r"\bkrok|\bczasu?\b|zajel|zajmie|dlugo|token|duzo pracy|zbyt wiel|za wiel|pracochlon")
# linie i kroje na duże rozmiary (29.11: „Men Plus … up to 8 XL, stomach fit” jako zwykłe L): tylko gdy zamówienie o nie prosi
DUZE_ROZMIARY = re.compile(r"\bmen plus\b|\bplus ?size\b|\bbig (?:and|&)? ?tall\b|\bkingsize\b|\bking size\b|\bbig size\b|"
                           r"\bup to \d+ ?xl\b|\bstomach fit\b|\bduze rozmiary\b|\bdla puszystych\b|\bplus\s+\d+xl\b")


class Blad(Exception):
    pass


def bez_ogonkow(tekst: str) -> str:
    """Małe litery bez polskich znaków, reszta znaków bez zmian."""
    t = unicodedata.normalize("NFKD", str(tekst or "").lower().replace("ł", "l"))
    return "".join(c for c in t if not unicodedata.combining(c))


def plasko(tekst: str) -> str:
    """Małe litery bez polskich znaków, wszystko poza literami i cyframi jako pojedyncza spacja."""
    return " ".join(re.sub(r"[^a-z0-9]+", " ", bez_ogonkow(tekst)).split())


def klucz_sklepu(sklep: str) -> str:
    slowa = [s for s in plasko(sklep).split() if s not in SMIECI_SKLEPU]
    return " ".join(slowa) or plasko(sklep)


def grupa(sklep: str) -> str:
    """Nazwa grupy właścicielskiej sklepu (GRUPY) albo klucz samego sklepu."""
    k = klucz_sklepu(sklep)
    return next((g for g, sklepy in GRUPY.items() if k in sklepy), k)


def klucz_modelu(model: str, kolor: str = "") -> str:
    """Nazwa modelu bez koloru i rozmiaru: „Koszulka basic czarna L” i „Koszulka basic biała” to ten sam model."""
    pomin = set(plasko(kolor).split())
    slowa = [s for s in plasko(model).split()
             if s not in pomin and s not in KOLORY_EN and s not in ROZMIARY and not KOLOR_PL.match(s)]
    return " ".join(slowa)


def wlokno(slowo: str) -> str:
    return next((k for k, (wzor, _) in WLOKNA.items() if re.fullmatch(wzor, slowo)), "")


def sklad_procenty(tekst: str) -> dict[str, set[float]]:
    """Pary procent + włókno z tekstu składu albo strony („95% bawełna, 5% elastan”, „Bawełna 100%”, „cotton: 60 %”).
    Kierunek zapisu (włókno po liczbie albo przed nią) wybiera ten, który rozpoznaje więcej włókien w całym tekście,
    bo „bawełna 60% poliester 40%” czytane w złą stronę przypisałoby 60% poliestrowi."""
    t = bez_ogonkow(tekst)
    po: list[tuple[str, float]] = []
    przed: list[tuple[str, float]] = []
    for m in PROCENT.finditer(t):
        procent = float(m.group(1).replace(",", "."))
        if not 0 < procent <= 100:
            continue
        za = re.match(r"\s*(?:of\s+)?([a-z]+)", t[m.end():m.end() + 40])
        if za and wlokno(za.group(1)):
            po.append((wlokno(za.group(1)), procent))
        przd = re.search(r"([a-z]+)\s*[:\-]?\s*$", t[max(0, m.start() - 40):m.start()])
        if przd and wlokno(przd.group(1)):
            przed.append((wlokno(przd.group(1)), procent))
    wynik: dict[str, set[float]] = {}
    for w, procent in po if len(po) >= len(przed) else przed:
        wynik.setdefault(w, set()).add(procent)
    return wynik


def tekst_strony(surowy: str) -> str:
    """Strona bez znaczników HTML, z encjami i ucieczkami \\uXXXX z JSON-a na znaki (skład bywa w danych strony)."""
    t = re.sub(r"\\u([0-9a-fA-F]{4})", lambda m: chr(int(m.group(1), 16)), surowy)
    return html.unescape(re.sub(r"<[^>]+>", " ", t))


def ogolne(zrodlo: str) -> bool:
    k = plasko(zrodlo)
    return k in ZRODLA_OGOLNE or k.startswith("inne ")


def zakres(tekst: str) -> tuple[int, int | None]:
    m = re.fullmatch(r"\s*(\d{1,4})\s*(?:[-–/]|do)?\s*(\d{1,4})?\s*", str(tekst or ""))
    if not m:
        raise Blad(f"--ile: {tekst!r} to nie liczba ani zakres (np. 30-40)")
    od, do = int(m.group(1)), int(m.group(2)) if m.group(2) else None
    if od < 1 or (do is not None and do < od):
        raise Blad(f"--ile: zły zakres {tekst!r}")
    return od, do


def lista_z_przecinkow(tekst: str) -> list[str]:
    wynik: list[str] = []
    for x in re.split(r"[,;\n]", str(tekst or "")):
        x = " ".join(x.split())
        if x and plasko(x) not in {plasko(y) for y in wynik}:
            wynik.append(x)
    return wynik


def po_grupach(pozycje: list[dict]) -> dict[str, list[dict]]:
    wynik: dict[str, list[dict]] = {}
    for p in pozycje:
        wynik.setdefault(grupa(p["sklep"]), []).append(p)
    return wynik


def opis_grupy(g: str, pozycje: list[dict]) -> str:
    """„LPP (Reserved, House) 6” dla grupy, „Zalando 3” dla sklepu spoza grup."""
    sklepy: list[str] = []
    for p in pozycje:
        if p["sklep"] not in sklepy:
            sklepy.append(p["sklep"])
    nazwa = f"{g} ({', '.join(sklepy)})" if g in GRUPY else sklepy[0]
    return f"{nazwa} {len(pozycje)}"


# ------------------------------------------------------------------------------------------------ plan na dysku
def wczytaj(plik: Path) -> dict:
    try:
        return json.loads(plik.read_text(encoding="utf-8"))
    except FileNotFoundError:
        raise Blad(f"brak planu {plik}: najpierw `lista.py start`") from None
    except ValueError as e:
        raise Blad(f"plan {plik} nie jest poprawnym JSON: {e}") from None


def zapisz(plik: Path, plan: dict) -> None:
    plik.parent.mkdir(parents=True, exist_ok=True)
    tmp = plik.with_suffix(".tmp")
    tmp.write_text(json.dumps(plan, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    tmp.replace(plik)


def podpis(plan: dict) -> str:
    """Odcisk planu i pozycji: `wynik` działa tylko na tym, co przeszło `sprawdz`."""
    tresc = {k: plan.get(k) for k in ("ile", "kategorie", "zrodla", "min_zrodel", "material", "pozycje", "pominiete")}
    return hashlib.sha256(json.dumps(tresc, ensure_ascii=False, sort_keys=True).encode("utf-8")).hexdigest()[:16]


def kategoria_planu(plan: dict, kategoria: str) -> str:
    k = plasko(kategoria)
    if not k:
        raise Blad("--kategoria jest pusta")
    pasuje = []
    for nazwa in plan["kategorie"]:
        n = plasko(nazwa)
        wspolny = max(4, min(len(n), len(k)) - 2)
        if n == k or (len(n) >= wspolny and len(k) >= wspolny and n[:wspolny] == k[:wspolny]):
            pasuje.append(nazwa)
    if len(pasuje) != 1:
        raise Blad(f"kategoria {kategoria!r} nie pasuje do planu; kategorie z zamówienia: {', '.join(plan['kategorie'])}")
    return pasuje[0]


def opis_materialu(m: dict) -> str:
    return f"co najmniej {m['min']:g}% {WLOKNA[m['wlokno']][1]}"


# ------------------------------------------------------------------------------------------------ polecenia
def start(a) -> str:
    if a.plik.exists() and not a.od_nowa:
        stary = wczytaj(a.plik)
        if stary.get("pozycje"):
            raise Blad(f"plan {a.plik} ma już {len(stary['pozycje'])} pozycji; nowa lista: `start --od-nowa`")
    kategorie, zrodla = lista_z_przecinkow(a.kategorie), lista_z_przecinkow(a.zrodla)
    if not a.zlecenie.strip():
        raise Blad("--zlecenie: wpisz słowa właściciela (zamówienie)")
    if not kategorie:
        raise Blad("--kategorie: wypisz każdą kategorię z zamówienia")
    if not zrodla:
        raise Blad("--zrodla: wypisz każde źródło z zamówienia (sklepy z nazwy, a gdy właściciel chce więcej: inne)")
    nazwane = [z for z in zrodla if not ogolne(z)]
    podloga = max(PODLOGA_INNE if len(nazwane) < len(zrodla) else 3, len(nazwane))
    min_zrodel = a.min_zrodel if a.min_zrodel is not None else podloga
    if min_zrodel < len(nazwane):
        raise Blad(f"--min-zrodel {min_zrodel} mniej niż źródeł nazwanych w zamówieniu ({len(nazwane)})")
    if len(nazwane) < len(zrodla) and min_zrodel < PODLOGA_INNE:
        raise Blad(f"--min-zrodel {min_zrodel}: „inne” w zamówieniu znaczy co najmniej {PODLOGA_INNE} różnych sklepów "
                   "albo grup (sklepy jednej grupy, np. LPP, to jeden sklep)")
    material = None
    if a.material:
        w = wlokno(plasko(a.material))
        if not w:
            raise Blad(f"--material {a.material!r}: znane włókna: {', '.join(WLOKNA)}")
        material = {"wlokno": w, "min": float(a.min_procent if a.min_procent is not None else MIN_PROCENT)}
    elif MATERIAL_W_ZLECENIU.search(plasko(a.zlecenie)):
        material = {"wlokno": "bawelna", "min": float(a.min_procent if a.min_procent is not None else MIN_PROCENT)}
    if material and not 0 < material["min"] <= 100:
        raise Blad("--min-procent: liczba od 1 do 100")
    od, do = zakres(a.ile)
    plan = {"zlecenie": a.zlecenie.strip(), "ile": [od, do], "kategorie": kategorie, "zrodla": zrodla,
            "min_zrodel": min_zrodel, "material": material, "pozycje": [], "pominiete": {}, "sprawdzone": None,
            "utworzono": datetime.now(timezone.utc).isoformat(timespec="seconds")}
    zapisz(a.plik, plan)
    ile = f"{od}-{do}" if do else f"co najmniej {od}"
    linie = [f"Plan zapisany: {a.plik}", f"Pozycji: {ile} różnych modeli", f"Kategorie: {', '.join(kategorie)}",
             f"Źródła: {', '.join(zrodla)} (różnych sklepów co najmniej {min_zrodel}; jedna grupa, np. LPP, to jeden "
             f"sklep i najwyżej {UDZIAL_GRUPY:.0%} pozycji)"]
    if material:
        linie.append(f"Materiał: {opis_materialu(material)}; skład z procentami czytasz z karty produktu")
    linie.append("Dalej: najpierw lista sklepów z różnych grup, potem każdy sklep w przeglądarce (filtry: rozmiar, "
                 "materiał, kategoria) i każdy model `lista.py dodaj`.")
    return "\n".join(linie)


POLA = ("kategoria", "sklep", "model", "link", "cena", "sklad", "rozmiar")


def _dodaj_jedna(plan: dict, poz: dict) -> str:
    """Jedna pozycja do planu w pamięci: nowy model albo kolor i link dopisane do tego samego modelu z tego sklepu."""
    for pole in POLA:
        if not str(poz.get(pole) or "").strip():
            raise Blad(f"--{pole} jest puste")
    kategoria = kategoria_planu(plan, poz["kategoria"])
    link, sklep, model = str(poz["link"]).strip(), " ".join(str(poz["sklep"]).split()), " ".join(str(poz["model"]).split())
    if urllib.parse.urlsplit(link).scheme not in ("http", "https") or not urllib.parse.urlsplit(link).netloc:
        raise Blad(f"--link {link!r} to nie adres http(s)")
    if DUZE_ROZMIARY.search(plasko(f"{model} {link.replace('-', ' ')}")) and not DUZE_ROZMIARY.search(plasko(plan["zlecenie"])):
        raise Blad(f"{model!r} to linia na duże rozmiary (plus size), a zamówienie jej nie chce: rozmiar L ma być zwykłym L")
    material = plan.get("material")
    if material:
        sklad = sklad_procenty(str(poz["sklad"]))
        if not sklad:
            raise Blad(f"--sklad {poz['sklad']!r} bez procentów: przepisz skład z karty produktu, np. "
                       "„95% bawełna, 5% elastan”")
        ile = max(sklad.get(material["wlokno"], {0.0}))
        if ile < material["min"]:
            raise Blad(f"{model}: {ile:g}% {WLOKNA[material['wlokno']][1]}, zamówienie wymaga {opis_materialu(material)}")
    kolor = " ".join(str(poz.get("kolor") or "").split())
    km = klucz_modelu(model, kolor)
    if not km:
        raise Blad(f"--model {model!r} to sam kolor albo rozmiar; podaj nazwę modelu")
    ks, nowy_sklad = klucz_sklepu(sklep), str(poz["sklad"]).strip()
    for i, p in enumerate(plan["pozycje"], 1):
        if klucz_sklepu(p["sklep"]) == ks and klucz_modelu(p["model"], " ".join(p["kolory"])) == km:
            nowe = []
            if kolor and plasko(kolor) not in {plasko(k) for k in p["kolory"]}:
                p["kolory"].append(kolor)
                nowe.append(f"kolor {kolor}")
            if link not in p["linki"]:
                p["linki"].append(link)
            if nowy_sklad != p["sklad"]:
                p["sklad"] = nowy_sklad
                nowe.append(f"skład {nowy_sklad}")
                p["widziane"] = False                    # potwierdzenie z przeglądarki dotyczyło poprzedniego składu
            p["widziane"] = bool(p.get("widziane") or poz.get("widziane"))
            co = ", ".join(nowe) if nowe else "nic nowego"
            return f"Ten sam model co pozycja #{i} ({p['sklep']}: {p['model']}): dopisane {co}. Pozycji dalej {len(plan['pozycje'])}."
        if link in p["linki"]:
            raise Blad(f"link {link} ma już pozycja #{i} ({p['sklep']}: {p['model']}); jeden link to jeden model")
    plan["pozycje"].append({"kategoria": kategoria, "sklep": sklep, "model": model, "link": link, "linki": [link],
                            "cena": str(poz["cena"]).strip(), "sklad": nowy_sklad,
                            "rozmiar": str(poz["rozmiar"]).strip(), "kolory": [kolor] if kolor else [],
                            "widziane": bool(poz.get("widziane"))})
    n = len(plan["pozycje"])
    od, do = plan["ile"]
    return f"Pozycja #{n} ({kategoria}, {sklep}): {model}. Pozycji {n} z {od}{'-' + str(do) if do else '+'}."


def dodaj(a) -> tuple[str, int]:
    """Jedna pozycja z flag albo wiele z pliku JSONL (`--z-pliku`, jeden obiekt z polami POLA, `kolor` i `widziane`
    w linii): poprawne linie wchodzą, błędne wracają z numerem linii."""
    plan = wczytaj(a.plik)
    if a.z_pliku:
        try:
            linie = a.z_pliku.read_text(encoding="utf-8").splitlines()
        except OSError as e:
            raise Blad(f"--z-pliku: {e}") from None
        wyniki, bledy = [], 0
        for nr, linia in enumerate(linie, 1):
            if not linia.strip():
                continue
            try:
                poz = json.loads(linia)
                if not isinstance(poz, dict):
                    raise Blad("linia to nie obiekt JSON")
                wyniki.append(_dodaj_jedna(plan, poz))
            except (Blad, ValueError) as e:
                bledy += 1
                wyniki.append(f"Linia {nr}: błąd: {e}")
    else:
        brak = [f"--{p}" for p in POLA if getattr(a, p) is None]
        if brak:
            raise Blad(f"brak {', '.join(brak)} (albo `--z-pliku`)")
        wyniki, bledy = [_dodaj_jedna(plan, {p: getattr(a, p) for p in (*POLA, "kolor", "widziane")})], 0
    plan["sprawdzone"] = None
    zapisz(a.plik, plan)
    return "\n".join(wyniki), 1 if bledy else 0


def pomin(a) -> str:
    plan = wczytaj(a.plik)
    k = klucz_sklepu(a.zrodlo)
    zrodlo = next((z for z in plan["zrodla"] if klucz_sklepu(z) == k and not ogolne(z)), None)
    if zrodlo is None:
        raise Blad(f"{a.zrodlo!r} nie jest źródłem nazwanym w planie: {', '.join(plan['zrodla'])}")
    powod = " ".join(a.powod.split())
    if len(powod) < 15:
        raise Blad("--powod: jedno zdanie, co blokuje źródło (np. wymaga zaproszenia, strona nie działa)")
    if POWOD_ZAKAZANY.search(plasko(powod)):
        raise Blad("liczba kroków, czas ani długość pracy nie są powodem pominięcia źródła; przejrzyj je w przeglądarce")
    plan["pominiete"][zrodlo] = powod
    plan["sprawdzone"] = None
    zapisz(a.plik, plan)
    return f"Źródło {zrodlo} pominięte: {powod}. Właściciel zobaczy to w wyniku."


def status_linku(url: str, timeout: float = TIMEOUT) -> tuple[str, str, str]:
    """(`ok` | `martwy` | `blokuje`, opis, tekst strony): GET jak przeglądarka, z pierwszymi STRONA_MAKS bajtami strony
    (skład produktu); przekierowania śledzi, a przekierowanie produktu na stronę główną to produktu już nie ma."""
    req = urllib.request.Request(url, headers=NAGLOWKI, method="GET")
    tresc = ""
    try:
        with urllib.request.urlopen(req, timeout=timeout) as odp:
            kod, koniec = int(getattr(odp, "status", 200)), odp.geturl()
            naglowki = getattr(odp, "headers", None)
            kodowanie = (naglowki.get_content_charset() if naglowki is not None else None) or "utf-8"
            try:
                tresc = odp.read(STRONA_MAKS).decode(kodowanie, errors="replace")
            except (OSError, LookupError, TimeoutError):
                tresc = ""
    except urllib.error.HTTPError as e:
        kod, koniec = int(e.code), url
    except (urllib.error.URLError, TimeoutError, OSError, ValueError) as e:
        powod = getattr(e, "reason", None) or e
        return "martwy", f"nie odpowiada ({type(powod).__name__ if not isinstance(powod, str) else powod})", ""
    if 200 <= kod < 400:
        if urllib.parse.urlsplit(koniec).path in ("", "/") and urllib.parse.urlsplit(url).path not in ("", "/"):
            return "martwy", "przekierowuje na stronę główną (produktu nie ma)", ""
        return "ok", f"HTTP {kod}", tresc
    if kod in BLOKUJE:
        return "blokuje", f"HTTP {kod} (sklep blokuje skrypty)", ""
    return "martwy", f"HTTP {kod}", ""


def _sklad_pozycji(p: dict, material: dict, strona: str) -> tuple[str, str]:
    """(`potwierdzony` | `widziane` | `ponizej` | `niezgodny` | `niepotwierdzony`, opis) składu jednej pozycji."""
    w, prog = material["wlokno"], material["min"]
    deklaracja = max(sklad_procenty(p["sklad"]).get(w, {0.0}))
    if deklaracja < prog:
        return "ponizej", f"{deklaracja:g}% {WLOKNA[w][1]} (próg {prog:g}%)"
    na_stronie = sklad_procenty(tekst_strony(strona)) if strona else {}
    if na_stronie:
        if any(abs(deklaracja - x) < 0.5 for x in na_stronie.get(w, ())):
            return "potwierdzony", ""
        znalezione = ", ".join(f"{x:g}% {k}" for k, v in na_stronie.items() for x in sorted(v, reverse=True))
        return "niezgodny", f"wpisane {p['sklad']}, a strona pokazuje {znalezione}"
    if p.get("widziane"):
        return "widziane", ""
    return "niepotwierdzony", "składu nie ma w kodzie strony"


def _ocena(plan: dict) -> tuple[list[tuple[str, bool, str]], list[str]]:
    poz = plan["pozycje"]
    n = len(poz)
    od, do = plan["ile"]
    wiersze: list[tuple[str, bool, str]] = []
    uwagi: list[str] = []
    zakres_txt = f"{od}-{do}" if do else f"co najmniej {od}"
    wiersze.append((f"Różne modele: {zakres_txt}", od <= n and (do is None or n <= do),
                    f"{n}" + (f" (brakuje {od - n})" if n < od else f" (o {n - do} za dużo)" if do and n > do else "")))
    na_kat = {k: sum(1 for p in poz if p["kategoria"] == k) for k in plan["kategorie"]}
    brak_kat = [k for k, c in na_kat.items() if c == 0]
    wiersze.append(("Każda kategoria z zamówienia", not brak_kat,
                    ", ".join(f"{k} {c}" for k, c in na_kat.items()) + (f"; brak: {', '.join(brak_kat)}" if brak_kat else "")))
    sklepy = {klucz_sklepu(p["sklep"]) for p in poz}
    nazwane = [z for z in plan["zrodla"] if not ogolne(z)]
    brak_zr = [z for z in nazwane if klucz_sklepu(z) not in sklepy and z not in plan["pominiete"]]
    opis_zr = ", ".join(f"{z} {sum(1 for p in poz if klucz_sklepu(p['sklep']) == klucz_sklepu(z))}"
                        + (" (pominięte)" if z in plan["pominiete"] else "") for z in nazwane) or "bez nazwanych"
    wiersze.append(("Każde źródło z zamówienia", not brak_zr, opis_zr + (f"; brak: {', '.join(brak_zr)}" if brak_zr else "")))
    grupy = po_grupach(poz)
    wiersze.append((f"Różne sklepy (grupa to jeden): co najmniej {plan['min_zrodel']}", len(grupy) >= plan["min_zrodel"],
                    f"{len(grupy)}: " + ", ".join(opis_grupy(g, v) for g, v in grupy.items())))
    najwieksza = max(grupy.items(), key=lambda gv: len(gv[1])) if grupy else None
    limit = max(1, int(n * UDZIAL_GRUPY))
    wiersze.append((f"Jedna grupa najwyżej na {UDZIAL_GRUPY:.0%} pozycji",
                    not n or len(najwieksza[1]) <= limit,
                    f"{opis_grupy(*najwieksza)} z {n} (limit {limit})" if najwieksza else "brak pozycji"))
    with ThreadPoolExecutor(max_workers=WATKI) as pula:
        stany = list(pula.map(status_linku, [p["link"] for p in poz])) if poz else []
    martwe, bez_okna = [], []
    for i, (p, (stan, opis, _)) in enumerate(zip(poz, stany), 1):
        if stan == "martwy":
            martwe.append(i)
            uwagi.append(f"#{i} {p['sklep']}: {p['model']}: {opis}: {p['link']}")
        elif stan == "blokuje" and not p.get("widziane"):
            bez_okna.append(i)
            uwagi.append(f"#{i} {p['sklep']}: {p['model']}: {opis}; otwórz link w przeglądarce i dodaj pozycję jeszcze "
                         f"raz z `--widziane`: {p['link']}")
    blokuje_ok = sum(1 for p, (s, _, _) in zip(poz, stany) if s == "blokuje" and p.get("widziane"))
    opis_l = f"{n - len(martwe) - len(bez_okna)} z {n} działa"
    if blokuje_ok:
        opis_l += f" ({blokuje_ok} sprawdzone w przeglądarce)"
    if martwe:
        opis_l += f"; nie działa: {', '.join(f'#{i}' for i in martwe)}"
    if bez_okna:
        opis_l += f"; sklep blokuje skrypt, brak `--widziane`: {', '.join(f'#{i}' for i in bez_okna)}"
    wiersze.append(("Działający link każdej pozycji", bool(poz) and not martwe and not bez_okna, opis_l))
    material = plan.get("material")
    if material:
        wyniki = {"potwierdzony": [], "widziane": [], "ponizej": [], "niezgodny": [], "niepotwierdzony": []}
        for i, (p, (_, _, strona)) in enumerate(zip(poz, stany), 1):
            stan, opis = _sklad_pozycji(p, material, strona)
            wyniki[stan].append(i)
            if stan == "ponizej":
                uwagi.append(f"#{i} {p['sklep']}: {p['model']}: skład poniżej progu: {opis}; usuń tę pozycję z listy")
            elif stan == "niezgodny":
                uwagi.append(f"#{i} {p['sklep']}: {p['model']}: skład nie zgadza się ze stroną: {opis}: {p['link']}")
            elif stan == "niepotwierdzony":
                uwagi.append(f"#{i} {p['sklep']}: {p['model']}: {opis}; przeczytaj skład na karcie produktu "
                             f"w przeglądarce i dodaj pozycję jeszcze raz z poprawnym `--sklad` i `--widziane`: {p['link']}")
        opis_s = f"{len(wyniki['potwierdzony'])} potwierdzone na stronie, {len(wyniki['widziane'])} z przeglądarki"
        for stan, nazwa in (("ponizej", "poniżej progu"), ("niezgodny", "skład nie zgadza się ze stroną"),
                            ("niepotwierdzony", "niepotwierdzony")):
            if wyniki[stan]:
                opis_s += f"; {nazwa}: {', '.join(f'#{i}' for i in wyniki[stan])}"
        wiersze.append((f"Skład: {opis_materialu(material)}, potwierdzony",
                        bool(poz) and not (wyniki["ponizej"] or wyniki["niezgodny"] or wyniki["niepotwierdzony"]), opis_s))
    return wiersze, uwagi


def sprawdz(a) -> tuple[str, int]:
    plan = wczytaj(a.plik)
    wiersze, uwagi = _ocena(plan)
    ok = all(w[1] for w in wiersze)
    plan["sprawdzone"] = {"podpis": podpis(plan), "at": datetime.now(timezone.utc).isoformat(timespec="seconds")} if ok else None
    zapisz(a.plik, plan)
    linie = ["| Warunek | Wynik | Szczegóły |", "|---|---|---|"]
    linie += [f"| {w} | {'OK' if o else 'BRAK'} | {s} |" for w, o, s in wiersze]
    if uwagi:
        linie += ["", "Do poprawy:", *(f"- {u}" for u in uwagi)]
    if plan["pominiete"]:
        linie += ["", "Pominięte źródła:", *(f"- {z}: {p}" for z, p in plan["pominiete"].items())]
    linie += ["", "Wynik: PRZESZŁA, teraz `lista.py wynik`." if ok else
              "Wynik: NIE PRZESZŁA. Popraw braki (`dodaj`, `pomin` tylko dla źródła naprawdę niedostępnego) i `sprawdz` jeszcze raz."]
    return "\n".join(linie), 0 if ok else 1


def stempel(plan: dict) -> str:
    poz = plan["pozycje"]
    kat = ", ".join(f"{k} {sum(1 for p in poz if p['kategoria'] == k)}" for k in plan["kategorie"])
    return f"{STEMPEL}: {len(poz)} pozycji, {len(po_grupach(poz))} sklepów, kategorie: {kat}."


def wynik(a) -> str:
    plan = wczytaj(a.plik)
    spr = plan.get("sprawdzone")
    if not spr or spr.get("podpis") != podpis(plan):
        raise Blad("lista nie przeszła `lista.py sprawdz` albo zmieniła się po nim; najpierw `sprawdz`")
    linie = [f"Zamówienie: {plan['zlecenie']}", ""]
    nr = 0
    for k in plan["kategorie"]:
        poz = [p for p in plan["pozycje"] if p["kategoria"] == k]
        linie.append(f"### {k} ({len(poz)})")
        for p in poz:
            nr += 1
            kolory = f" · kolory: {', '.join(p['kolory'])}" if p["kolory"] else ""
            linie.append(f"{nr}. **{p['model']}** · {p['sklep']} · {p['cena']} · {p['sklad']} · {p['rozmiar']}{kolory} · {p['link']}")
        linie.append("")
    linie.append("Sklepy: " + ", ".join(opis_grupy(g, v) for g, v in po_grupach(plan["pozycje"]).items()) + ".")
    if plan.get("material"):
        linie.append(f"Skład: {opis_materialu(plan['material'])}, sprawdzony na stronie produktu albo na karcie produktu.")
    if plan["pominiete"]:
        linie.append("Pominięte źródła: " + "; ".join(f"{z}: {p}" for z, p in plan["pominiete"].items()) + ".")
    linie.append(stempel(plan))
    return "\n".join(linie)


def main(argv: list[str] | None = None) -> int:
    for strumien in (sys.stdout, sys.stderr):
        try:
            strumien.reconfigure(encoding="utf-8")
        except (AttributeError, ValueError):
            pass
    ap = argparse.ArgumentParser(description="Lista do wyboru: plan, pozycje, sprawdzenie, wynik ze stemplem.")
    ap.add_argument("--plik", type=Path, default=PLIK, help=f"plan listy (domyślnie {PLIK})")
    sub = ap.add_subparsers(dest="polecenie", required=True)
    s = sub.add_parser("start", help="plan z zamówienia")
    s.add_argument("--zlecenie", required=True)
    s.add_argument("--ile", required=True, help="liczba albo zakres różnych modeli, np. 30-40")
    s.add_argument("--kategorie", required=True, help="każda kategoria z zamówienia, po przecinku")
    s.add_argument("--zrodla", required=True, help="każde źródło z zamówienia, po przecinku; „inne”, gdy właściciel chce więcej")
    s.add_argument("--min-zrodel", type=int, default=None,
                   help=f"najmniej różnych sklepów albo grup (domyślnie: nazwane, co najmniej 3; z „inne” {PODLOGA_INNE})")
    s.add_argument("--material", help="włókno z zamówienia (domyślnie bawełna, gdy zamówienie o niej mówi)")
    s.add_argument("--min-procent", type=float, default=None, help=f"najmniej procent włókna (domyślnie {MIN_PROCENT})")
    s.add_argument("--od-nowa", action="store_true", help="zastąp plan z pozycjami")
    d = sub.add_parser("dodaj", help="jeden model z jednego sklepu albo wiele z pliku JSONL")
    for pole in POLA:
        d.add_argument(f"--{pole}")
    d.add_argument("--kolor", default="")
    d.add_argument("--widziane", action="store_true",
                   help="pozycja i jej skład przeczytane na karcie produktu w przeglądarce")
    d.add_argument("--z-pliku", type=Path, help="plik JSONL: w linii obiekt z polami jak flagi (bez --)")
    p = sub.add_parser("pomin", help="źródło z zamówienia naprawdę niedostępne")
    p.add_argument("--zrodlo", required=True)
    p.add_argument("--powod", required=True)
    sub.add_parser("sprawdz", help="tabela warunków listy")
    sub.add_parser("wynik", help="lista ze stemplem po udanym sprawdzeniu")
    a = ap.parse_args(argv)
    try:
        if a.polecenie in ("sprawdz", "dodaj"):
            tekst, kod = (sprawdz if a.polecenie == "sprawdz" else dodaj)(a)
            print(tekst)
            return kod
        print({"start": start, "pomin": pomin, "wynik": wynik}[a.polecenie](a))
        return 0
    except Blad as e:
        print(f"Błąd: {e}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
