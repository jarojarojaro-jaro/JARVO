"""Właściciel wkleja wiadomości agentów i dopisuje pod nimi, czasem w tej samej linii, swoje zdanie. Ten moduł mówi, które
kawałki wiadomości są kopią wcześniejszych słów z rozmów, a co właściciel napisał teraz sam, układa z tego tekst dla
agenta i wyjmuje z takiego tekstu same słowa właściciela. Bez modelu.

- Porównanie idzie po samych literach i cyfrach, więc przeżywa utracone pogrubienia, punktory, tabele i podziały linii.
- Teksty z ostatnich dni (odpowiedzi agentów Hermesa, rozmówców omp i wpisy panelu) leżą w pamięci panelu, a każda
  wiadomość dokłada tylko nowe. Czytanie ma własny zamek, porównanie idzie poza nim. Rozmowa próbna nie jest źródłem.
- Czas porównania rośnie liniowo z długością wiadomości, także gdy wklejka to powtarzalny log: każde okno liter
  sprawdza się w jednym źródle najwyżej raz.
- Zapis we wpisie (`do_danych`): `cytaty: [{od, do, kto, kiedy}]` z miejscami w jednostkach JavaScriptu i `wlasne`,
  czyli same słowa właściciela.
"""
from __future__ import annotations

import bisect
import heapq
import importlib.util
import json
import re
import sqlite3
import sys
import threading
import time
from collections import defaultdict
from contextlib import closing
from dataclasses import dataclass
from datetime import datetime
from pathlib import Path
from typing import Any, Iterable, Mapping, Sequence

MIN_CYTAT = 32            # tyle liter i cyfr (ok. 40 znaków) ma najkrótszy cytat; krótszy musi być całą linią przy innym
MIN_SLOW = 3
PRZERWA = 24              # tyle liter przerwy łączy kawałki tego samego tekstu, między którymi stoi zmienione słowo
ZIARNO = 16               # długość kawałka, od którego zaczyna się dopasowanie
KROK = 8                  # co tyle liter przeglądamy źródło; okno ZIARNO trafia w każdy cytat od MIN_CYTAT
OGON_SLOW, OGON_LITER = 3, 18   # ogon za końcem zdania: do tylu słów i liter to przypadkowa zgodność z właścicielem
MIN_LINIA = 12            # cała linia agenta przy cytacie z innej wiadomości; przy tej samej wystarczy każda długość
MIN_SAMA_LINIA = 20       # cała linia agenta, która stoi sama
MIN_SLOW_LINII = 4
MIN_SLOW_DOPISKU, MAX_LINII_DOPISKU, MAX_ZNAKOW_DOPISKU = 3, 2, 160   # dopisek między skopiowanymi dymkami
MAX_WYBORU = 300          # najdłuższa wiadomość z samej wklejki, którą bierzemy za wybór właściciela
MAKS_TRAFOW = 1000        # tyle najdłuższych dopasowań porównujemy ze sobą
# początki linii, które panel pisze pod dymkami, po polsku i angielsku
PANEL = ("Czeka w kolejce", "trwająca praca:", "Dopisana do trwającej", "Queued", "work in progress:", "Added to the work")

SLOWO, ZDANIE, LINIA = 1, 2, 4      # co stoi przed literą: nowe słowo, zdanie, linia
ZADANIE = "\x01"          # „Karta” i „zadanie”: panel zamienia jedno na drugie w wiadomościach agentów

_KAWALEK = re.compile(r"([^\W_]+)|\]\([^)]*(?=\))")   # słowo albo adres linku markdown (do schowka trafia sam opis)
_KONIEC = re.compile(r"[.!?:;…]")
_KONIEC_I_ODSTEP = re.compile(r"[.!?:;…].*\s", re.S)
_ZADANIE = re.compile(r"kart|karci|zadan")
_NUMER = re.compile(r"[0-9]{1,2}")
_NUMER_LINII = re.compile(r"\s*(?:([0-9]{1,2}[.)])(?= ))?")
_LITERA = re.compile(r"[^\W_]")
_LITERA_LUB_ODSTEP = re.compile(r"[^\W_]|\s")
_SLOWA_WLASNE = re.compile(r"[^\W_]|[?!]")
_CZAS = re.compile(r"[0-9:]*")
_KROKI = re.compile(r"[0-9]+ (?:krok|kroki|kroków|step|steps)(?: · [0-9:]*)?")
_POZA_BMP = re.compile("[\U00010000-\U0010ffff]")


class _Miejsca:
    """Pozycje w oryginale bez krotki na każdą literę: ich masowe tworzenie uruchamia GC także dla innych rozmów.
    Tylko słowo zastąpione jednym znakiem ma koniec inny niż początek + 1."""

    def __init__(self):
        self.poczatki: list[int] = []
        self.konce_slow: dict[int, int] = {}

    def koniec(self, do: int) -> int:
        od = self.poczatki[do - 1]
        return self.konce_slow.get(od, od + 1)


def _znaki(tekst: str, gdzie: _Miejsca | None = None) -> tuple[str, bytearray, list[int]]:
    """Litery i cyfry tekstu bez wielkości, dla każdej to, co stoi przed nią, i początki linii. Do `gdzie` trafia miejsce
    każdej litery w tekście (początek, koniec)."""
    out: list[str] = []
    przed_litera = bytearray()
    linie: list[int] = []
    przed, koniec_zdania, i = SLOWO | ZDANIE | LINIA, False, 0
    for m in _KAWALEK.finditer(tekst):
        od, do = m.span()
        if od > i:
            luka = tekst[i:od]
            przed |= SLOWO
            if luka == " ":
                if koniec_zdania:
                    przed |= ZDANIE
            elif "\n" in luka:
                przed |= ZDANIE | LINIA
                koniec_zdania = _KONIEC.search(luka, luka.rindex("\n")) is not None
            else:
                if _KONIEC_I_ODSTEP.search(luka) or koniec_zdania and any(map(str.isspace, luka)):
                    przed |= ZDANIE
                koniec_zdania = koniec_zdania or _KONIEC.search(luka) is not None
        i = do
        slowo = m[1]
        if slowo is None:
            przed |= SLOWO
            continue
        # numer punktu na początku linii: zaznaczenie w przeglądarce raz go ma, raz nie
        if przed & LINIA and _NUMER.fullmatch(slowo) and tekst[do:do + 1] in (".", ")") and tekst[do + 1:do + 2] == " ":
            i = do + 1
            continue
        male = slowo.lower()
        if len(male) != len(slowo):
            male = "".join(z.lower()[0] for z in slowo)
        jedna = slowo[0] in "kKzZ" and len(slowo) <= 12 and _ZADANIE.match(male) is not None
        if jedna:
            male = ZADANIE
        if przed & LINIA:
            linie.append(len(przed_litera))
        out.append(male)
        przed_litera.append(przed)
        przed_litera.extend(bytes(len(male) - 1))
        if gdzie is not None:
            if jedna:
                gdzie.poczatki.append(od)
                gdzie.konce_slow[od] = do
            else:
                gdzie.poczatki.extend(range(od, do))
        przed, koniec_zdania = 0, False
    return "".join(out), przed_litera, linie


class Zrodlo:
    """Wcześniejszy tekst z rozmów: agenta albo samego właściciela (`kto` = None)."""
    __slots__ = ("kto", "kiedy", "litery", "przed", "linie")

    def __init__(self, kto: str | None, kiedy: float, tekst: str):
        self.kto, self.kiedy = kto, float(kiedy)
        self.litery, self.przed, self.linie = _znaki(tekst)


class Zbior:
    """Źródła od najstarszego i ich całe linie. Dokładanie nie psuje porównania, które właśnie trwa: lista źródeł jest
    nowa, a w spisie linii podmieniają się krotki."""

    def __init__(self, zrodla: Iterable[Zrodlo] = ()):
        self.zrodla = sorted(zrodla, key=lambda z: z.kiedy)
        self.linie: dict[str, tuple[Zrodlo, ...]] = {}
        self.dlugosci: set[int] = set()
        for z in self.zrodla:
            self._spisz(z)

    def _spisz(self, z: Zrodlo) -> None:
        for od, do in zip(z.linie, [*z.linie[1:], len(z.litery)]):
            linia = z.litery[od:do]
            jest = self.linie.get(linia, ())
            if not jest or jest[-1] is not z:
                self.linie[linia] = (*jest, z)
                self.dlugosci.add(do - od)

    def z_nowymi(self, nowe: list[Zrodlo], od: float) -> Zbior:
        if self.zrodla and self.zrodla[0].kiedy < od:      # najstarsze wypadają: spis linii od nowa
            return Zbior(z for z in [*self.zrodla, *nowe] if z.kiedy >= od)
        zbior = Zbior()
        zbior.linie, zbior.dlugosci = self.linie, self.dlugosci
        nowe = [z for z in nowe if z.kiedy >= od]
        for z in nowe:
            zbior._spisz(z)
        zbior.zrodla = sorted([*self.zrodla, *nowe], key=lambda z: z.kiedy)
        return zbior


@dataclass(slots=True)
class Cytat:
    """Kawałek wiadomości przepisany z wcześniejszego tekstu. `kto` = None: wcześniejsze słowa właściciela albo nagłówek
    dymka, skopiowane z rozmowy razem z odpowiedzią."""
    od: int
    do: int
    kto: str | None
    kiedy: float


@dataclass(slots=True)
class _Traf:
    """Dopasowanie w literach: wiadomość `[a, b)`, źródło od `z`. `caly`: zaczyna albo kończy się tam, gdzie zdanie
    agenta; bez tego liczy się tylko jako dalszy ciąg innego cytatu."""
    a: int
    b: int
    zrodlo: Zrodlo
    z: int
    caly: bool = False


def _wspolny_poczatek(x: str, i: int, y: str, j: int) -> int:
    maks = min(len(x) - i, len(y) - j)
    ile, krok = 0, 32
    while ile < maks:
        n = min(krok, maks - ile)
        if x[i + ile:i + ile + n] == y[j + ile:j + ile + n]:
            ile += n
            krok *= 2
        elif n == 1:
            break
        else:
            krok = n // 2
    return ile


def _wspolny_koniec(x: str, i: int, y: str, j: int) -> int:
    """Ile liter przed `i` w `x` i przed `j` w `y` jest takich samych."""
    maks = min(i, j)
    ile, krok = 0, 32
    while ile < maks:
        n = min(krok, maks - ile)
        if x[i - ile - n:i - ile] == y[j - ile - n:j - ile]:
            ile += n
            krok *= 2
        elif n == 1:
            break
        else:
            krok = n // 2
    return ile


def _trafienia(w: str, zrodla: Sequence[Zrodlo], skopiowane_dymki: bool) -> list[_Traf]:
    if len(w) < ZIARNO:
        return []
    ziarna: dict[str, list[int]] = defaultdict(list)
    out: list[_Traf] = []

    def jedno(zr: Zrodlo) -> None:
        t = zr.litery
        if len(t) < ZIARNO:
            return
        if t == w:
            # Pierwsze okno pokrywa całość. Nadal porównujemy pozostałe źródła, bo liczy się autor i czas.
            out.append(_Traf(0, len(w), zr, 0))
            return
        if not ziarna:
            for i in range(len(w) - ZIARNO + 1):
                ziarna[w[i:i + ZIARNO]].append(i)
        if not any(t[z:z + ZIARNO] in ziarna for z in range(0, len(t) - ZIARNO + 1, KROK)):
            return
        # od którego miejsca wiadomości okno jest już pokryte dopasowaniem z tego źródła (rozłączne przedziały po końcach)
        poczatki: list[int] = []
        konce: list[int] = []
        gotowe: set[str] = set()
        for z in range(len(t) - ZIARNO + 1):
            g = t[z:z + ZIARNO]
            if g in gotowe or g not in ziarna:
                continue
            gotowe.add(g)
            for i in ziarna[g]:
                k = bisect.bisect_right(poczatki, i) - 1
                if k >= 0 and konce[k] >= i + ZIARNO:
                    continue
                wstecz = _wspolny_koniec(w, i, t, z)
                a, z0 = i - wstecz, z - wstecz
                b = i + ZIARNO + _wspolny_poczatek(w, i + ZIARNO, t, z + ZIARNO)
                out.append(_Traf(a, b, zr, z0))
                # scal z pokrytymi, które nachodzą albo stykają się na długość okna
                od = bisect.bisect_left(konce, a)
                do = bisect.bisect_right(poczatki, a)
                if od < do and konce[od] >= b:
                    continue
                n = bisect.bisect_left(poczatki, a)
                while n < len(poczatki) and konce[n] <= b:
                    del poczatki[n], konce[n]
                if n == 0 or konce[n - 1] < b:
                    poczatki.insert(n, a)
                    konce.insert(n, b)

    # Bez nagłówków dymków dawne słowa właściciela służą wyłącznie do odrzucania cytatów agentów. Jeśli żaden agent nie
    # pasuje, nie trzeba ich porównywać.
    for zr in zrodla:
        if zr.kto is not None:
            jedno(zr)
    if out or skopiowane_dymki:
        for zr in zrodla:
            if zr.kto is None:
                jedno(zr)
    return out


def _przytnij(t: _Traf, w_przed: bytearray) -> None:
    """Granice dopasowania na granicach słów i zdań: przypadkowo zgodny ogon to już słowa właściciela."""
    zr, d = t.zrodlo.przed, t.z - t.a
    nw, nz = len(w_przed), len(zr)
    a, b = t.a, t.b

    def nowe(przed: bytearray, n: int, i: int, co: int) -> bool:
        return i >= n or bool(przed[i] & co)

    # słowo urwane w połowie zostaje, gdy tak zaczyna albo kończy się zaznaczenie; słowo właściciela odpada
    while b > a and (not nowe(zr, nz, b + d, SLOWO) and not nowe(w_przed, nw, b, LINIA)
                     or b < t.b and not w_przed[b] & SLOWO):
        b -= 1
    while a < b and (not zr[a + d] & SLOWO and not w_przed[a] & LINIA or a > t.a and not w_przed[a] & SLOWO):
        a += 1

    def malo_slow(x: int, y: int) -> bool:
        return y - x <= OGON_LITER and sum(p & SLOWO for p in w_przed[x:y]) <= OGON_SLOW

    if not nowe(w_przed, nw, b, LINIA) and not nowe(zr, nz, b + d, ZDANIE):
        i = next((i for i in range(b - 1, max(a, b - OGON_LITER - 1), -1) if zr[i + d] & ZDANIE), None)
        if i is not None and w_przed[i] & SLOWO and malo_slow(i, b):
            b = i
    if a < b and not w_przed[a] & LINIA and not zr[a + d] & ZDANIE:
        i = next((i for i in range(a + 1, min(b, a + OGON_LITER + 1)) if zr[i + d] & ZDANIE), None)
        if i is not None and w_przed[i] & SLOWO and malo_slow(a, i):
            a = i
    linia_a = nowe(w_przed, nw, a, LINIA)
    cale_a = linia_a or nowe(zr, nz, a + d, ZDANIE)
    cale_b = nowe(w_przed, nw, b, LINIA) or nowe(zr, nz, b + d, ZDANIE)
    t.caly = linia_a or cale_a and cale_b or (cale_a or cale_b) and b - a >= 2 * MIN_CYTAT
    t.z += a - t.a
    t.a, t.b = a, b


def _zamienione_slowo(w_przed: bytearray, a: _Traf, b: _Traf) -> bool:
    """Czy między dwoma kawałkami tego samego źródła stoi w wiadomości inne słowo zamiast słowa agenta. Gdy w źródle nic
    między nimi nie ma, to, co stoi w wiadomości, dopisał właściciel."""
    return (a.zrodlo is b.zrodlo and a.b <= b.a <= a.b + PRZERWA and 0 < b.z - (a.z + a.b - a.a) <= PRZERWA
            and sum(p & SLOWO for p in w_przed[a.b:b.a + 1]) <= 2
            and not w_przed[a.b] & ZDANIE and not w_przed[b.a] & ZDANIE)


def _dalsze_ciagi(w_przed: bytearray, wziete: list[_Traf], urwane: list[_Traf]) -> list[_Traf]:
    """Kawałki tego samego tekstu przed cytatem i za nim, rozdzielone jednym zamienionym słowem, razem z tym słowem.
    Wzięte kawałki się nie nakładają i są dłuższe niż PRZERWA, więc w grę wchodzą tylko dwaj sąsiedzi."""
    wziete.sort(key=lambda t: t.a)
    while urwane:
        zostaly = []
        for u in urwane:
            i = bisect.bisect_right(wziete, u.a, key=lambda t: t.a)
            przed, za = wziete[i - 1] if i else None, wziete[i] if i < len(wziete) else None
            if przed and przed.b > u.a or za and za.a < u.b:
                continue
            if przed and _zamienione_slowo(w_przed, przed, u):
                przed.b = u.b
            elif za and _zamienione_slowo(w_przed, u, za):
                za.a, za.z = u.a, u.z
            else:
                zostaly.append(u)
        if len(zostaly) == len(urwane):
            break
        urwane = zostaly
    out: list[_Traf] = []
    for t in wziete:
        if out and _zamienione_slowo(w_przed, out[-1], t):
            out[-1].b = t.b
        else:
            out.append(t)
    return out


def moze_miec_cytat(wiadomosc: str) -> bool:
    """Krótsza wiadomość nie ma czego cytować."""
    return len(wiadomosc) > MIN_SAMA_LINIA and len(_znaki(wiadomosc[:4000])[0]) > MIN_SAMA_LINIA


def rozpoznaj_w(wiadomosc: str, zbior: Zbior, nazwy: Sequence[str]) -> list[Cytat]:
    """Cytaty w wiadomości, od początku, bez nakładania. `nazwy` to nazwy agentów, które panel pisze nad dymkami."""
    gdzie = _Miejsca()
    w, w_przed, _ = _znaki(wiadomosc, gdzie)
    skopiowane_dymki = any(":" in li and "," in li and _naglowek_dymka(li, nazwy) for li in wiadomosc.splitlines())
    trafy = []
    for t in _trafienia(w, zbior.zrodla, skopiowane_dymki):
        _przytnij(t, w_przed)
        # sam adres albo ścieżka pada u obu stron bez wklejania
        if t.b > t.a and len(wiadomosc[gdzie.poczatki[t.a]:gdzie.koniec(t.b)].split(None, MIN_SLOW)) >= MIN_SLOW:
            trafy.append(t)
    urwane = [t for t in trafy if not t.caly or t.b < t.a + MIN_CYTAT]
    trafy = sorted((t for t in trafy if t.caly and t.b >= t.a + MIN_CYTAT), key=lambda t: t.a - t.b)
    wlasne = [t for t in trafy if t.zrodlo.kto is None][:MAKS_TRAFOW]
    agenta = [t for t in trafy if t.zrodlo.kto is not None][:MAKS_TRAFOW]

    def powtorzone(t: _Traf) -> bool:
        """Słowa, które właściciel napisał pierwszy, a agent tylko powtórzył, zostają słowami właściciela."""
        pierwszy = min(x.zrodlo.kiedy for x in agenta if x.a <= t.a and x.b >= t.b)
        return any(o.zrodlo.kiedy < pierwszy and (min(o.b, t.b) - max(o.a, t.a)) * 10 >= (t.b - t.a) * 9 for o in wlasne)

    if wlasne:
        agenta = [t for t in agenta if not powtorzone(t)]
    agenta.sort(key=lambda t: (t.a - t.b, -t.zrodlo.kiedy))
    wziete: list[_Traf] = []
    for t in agenta:
        for p in wziete:
            if p.a <= t.a < p.b:
                o = min(p.b, t.b) - t.a
                t.a, t.z = t.a + o, t.z + o
            if p.a < t.b <= p.b:
                t.b = max(p.a, t.a)
        if t.b >= t.a + MIN_CYTAT and not any(t.a < p.b and p.a < t.b for p in wziete):
            wziete.append(t)
    cytaty = [Cytat(gdzie.poczatki[t.a], gdzie.koniec(t.b), t.zrodlo.kto, t.zrodlo.kiedy)
              for t in _dalsze_ciagi(w_przed, wziete, urwane)]
    dawne = [Cytat(gdzie.poczatki[t.a], gdzie.koniec(t.b), None, t.zrodlo.kiedy) for t in wlasne]
    _Linie(wiadomosc, w, w_przed, gdzie, zbior, nazwy, skopiowane_dymki).dolacz(cytaty, dawne)
    return _scal(wiadomosc, cytaty)


def bez_wyboru(wiadomosc: str, cytaty: list[Cytat], adresat: str | None) -> list[Cytat]:
    """Sama krótka wklejka słów adresata, bez dopisku, to wybór właściciela („biorę tę opcję”), a nie cytat: wtedy lista
    wraca pusta. Wklejone słowa kogoś innego zostają cytatem, bo adresat ma je dopiero przeczytać."""
    wybor = (len(cytaty) == 1 and adresat is not None and cytaty[0].kto == adresat and len(wiadomosc) <= MAX_WYBORU
             and not bez_cytatow(wiadomosc, cytaty))
    return [] if wybor else cytaty


class _Linie:
    """Krótkie linie przy cytacie: nagłówki, punkty i wiersze tabel agenta, a przy skopiowanych dymkach także ich
    nagłówki i wcześniejsze słowa właściciela."""

    def __init__(self, tekst: str, w: str, w_przed: bytearray, gdzie: _Miejsca, zbior: Zbior,
                 nazwy: Sequence[str], skopiowane_dymki: bool):
        self.tekst, self.w, self.w_przed, self.gdzie, self.zbior = tekst, w, w_przed, gdzie, zbior
        self.skopiowane_dymki = skopiowane_dymki
        self.linie: list[tuple[int, int]] = []           # niepuste linie bez znaku końca
        od = 0
        for li in tekst.split("\n"):
            if li.strip():
                self.linie.append((od, od + len(li.rstrip("\r"))))
            od += len(li) + 1
        self.od_linii = [r[0] for r in self.linie]
        self.dymki = [_naglowek_dymka(tekst[a:b], nazwy) for a, b in self.linie] if skopiowane_dymki else []

    def _litery(self, od: int, do: int) -> tuple[int, int]:
        """Numery liter leżących w znakach `[od, do)`."""
        poczatki = self.gdzie.poczatki
        return bisect.bisect_left(poczatki, od), bisect.bisect_left(poczatki, do)

    def _przy_liniach(self, cytaty: Iterable[Cytat]) -> list[list[Cytat]]:
        """Dla każdej linii cytaty, które na nią zachodzą."""
        out: list[list[Cytat]] = [[] for _ in self.linie]
        for c in cytaty:
            j = max(0, bisect.bisect_right(self.od_linii, c.od) - 1)
            while j < len(self.linie) and self.linie[j][0] < c.do:
                if c.od < self.linie[j][1]:
                    out[j].append(c)
                j += 1
        return out

    def _cale_linie(self, od: int, do: int) -> list[tuple[int, Zrodlo]]:
        """(ile liter, źródło): źródła, których cała linia stoi na początku liter `[od, do)`; każde z najdłuższą swoją,
        od najdłuższych, a w remisie od najstarszych. Reszta to dopisek właściciela w tej samej linii."""
        out: list[tuple[int, Zrodlo]] = []
        znane: set[int] = set()
        for ile in range(do - od, 0, -1):
            if ile not in self.zbior.dlugosci or od + ile < do and not self.w_przed[od + ile] & SLOWO:
                continue
            for z in sorted(self.zbior.linie.get(self.w[od:od + ile], ()), key=lambda z: z.kiedy):
                if id(z) not in znane:
                    znane.add(id(z))
                    out.append((ile, z))
        return out

    def dolacz(self, cytaty: list[Cytat], dawne: list[Cytat]) -> None:
        if self.skopiowane_dymki:
            self._dymki(cytaty, dawne)
        przy = [c[0] if c else None for c in self._przy_liniach(cytaty)]
        calosci: dict[int, list[tuple[int, Zrodlo]]] = {}
        kolejka = list(range(len(self.linie)))      # po nowym cytacie wracają tylko sąsiednie linie, od pierwszej
        while kolejka:
            i = heapq.heappop(kolejka)
            c = None if przy[i] is not None else self._linia(i, przy, calosci)
            if c is None:
                continue
            przy[i] = c
            cytaty.append(c)
            for j in (i - 1, i + 1):
                if 0 <= j < len(self.linie) and przy[j] is None:
                    heapq.heappush(kolejka, j)
        cytaty.sort(key=lambda c: c.od)

    def _linia(self, i: int, przy: list[Cytat | None], calosci: dict[int, list[tuple[int, Zrodlo]]]) -> Cytat | None:
        od, do = self._litery(*self.linie[i])
        if od == do:
            return None
        # sąsiednia linia musi być cytatem aż do tej: nad nią do końca, pod nią od początku
        nad = przy[i - 1] if i else None
        if nad and self._litery(nad.od, nad.do)[1] < self._litery(*self.linie[i - 1])[1]:
            nad = None
        pod = przy[i + 1] if i + 1 < len(self.linie) else None
        if pod and self._litery(pod.od, pod.do)[0] > self._litery(*self.linie[i + 1])[0]:
            pod = None
        sasiad, n = nad or pod, do - od

        def pasuje(ile: int, z: Zrodlo) -> bool:
            if sasiad is not None:
                return (ile >= MIN_LINIA or z.kiedy == sasiad.kiedy and ile == n) and (ile == n or nad is not None)
            return ile >= MIN_SAMA_LINIA and sum(p & SLOWO for p in self.w_przed[od:od + ile]) >= MIN_SLOW_LINII

        if i not in calosci:
            calosci[i] = self._cale_linie(od, do)
        # wcześniejsze słowa właściciela tylko jako cała linia: „wyślij to do Anny, ale bez ceny” to nowe polecenie
        traf = next(((ile, z) for ile, z in calosci[i]
                     if (z.kto is not None or self.skopiowane_dymki and ile == n) and pasuje(ile, z)), None)
        if traf is None:
            return None
        ile, z = traf
        if z.kto is not None and sasiad is None and any(
                o.kto is None and o.kiedy < z.kiedy and m >= ile for m, o in calosci[i]):
            return None
        poczatek, koniec = self.linie[i][0], self.gdzie.koniec(od + ile)
        # sam adres pada u obu stron bez wklejania
        if sasiad is None and len(self.tekst[poczatek:koniec].split(None, MIN_SLOW_LINII)) < MIN_SLOW_LINII:
            return None
        return Cytat(poczatek, koniec, z.kto, z.kiedy)

    def _dymki(self, cytaty: list[Cytat], dawne: list[Cytat]) -> None:
        """Między nagłówkami stoi treść cudzych dymków; sama godzina lub nazwa agenta otwiera i zamyka zakres tylko przy
        cytacie albo nagłówku."""
        linie, dymki, n = self.linie, self.dymki, len(self.linie)
        przy = self._przy_liniach([*cytaty, *dawne])

        def cytat_do_konca(j: int) -> bool:
            koniec = self._litery(*linie[j])[1]
            return any(self._litery(c.od, c.do)[1] >= koniec for c in przy[j])

        def cytat_od_poczatku(j: int) -> bool:
            poczatek = self._litery(*linie[j])[0]
            return any(self._litery(c.od, c.do)[0] <= poczatek for c in przy[j])

        def poczatek_dymka(j: int) -> bool:
            if dymki[j] is not False:
                return dymki[j] is True
            while j + 1 < n and dymki[j] is False:
                j += 1
            return dymki[j] is True or cytat_od_poczatku(j)

        def koniec_dymka(j: int) -> bool:
            if dymki[j] is not False:
                return dymki[j] is True
            while j > 0 and dymki[j] is False:
                j -= 1
            return dymki[j] is True or cytat_do_konca(j)

        a = next((j for j in range(n) if poczatek_dymka(j)), None)
        b = next((j for j in range(n - 1, -1, -1) if koniec_dymka(j)), None)
        zakres = range(0) if a is None or b is None else range(a, b + 1)
        # Dopisek właściciela pod treścią dymka, przed następnym nagłówkiem: zdanie, którego nie ma w żadnym źródle, stoi
        # zaraz za rozpoznaną treścią. Linie panelu bez źródła („3 kroki · 0:12”) stoją pod nagłówkiem i nie są zdaniem.
        dopiski = [False] * n
        for j in zakres[1:]:
            od, do = self._litery(*linie[j])
            # cała linia ze źródła; sam początek („tak” przed dopiskiem „tak, cena zostaje”) to za mało
            ze_zrodla = bool(przy[j]) or od < do and self.w[od:do] in self.zbior.linie
            slow = sum(sum(map(str.isalpha, s)) >= 2 for s in self.tekst[slice(*linie[j])].split())
            dopiski[j] = (dymki[j] is None and not ze_zrodla and slow >= MIN_SLOW_DOPISKU
                          and (dopiski[j - 1] or cytat_do_konca(j - 1)))
        # Dopisek to najwyżej dwie krótkie linie zaraz nad nagłówkiem następnego dymka. Dłuższy nierozpoznany kawałek
        # (wynik narzędzia, cytowana strona, stara wiadomość) zostaje cytatem, bo cudze słowa wzięte za słowa
        # właściciela szkodzą bardziej niż pominięty dopisek.
        j = 0
        while j < n:
            koniec = next((k for k in range(j, n) if not dopiski[k]), n)
            if koniec > j and (koniec - j > MAX_LINII_DOPISKU or koniec == n or dymki[koniec] is not True
                               or any(do - od > MAX_ZNAKOW_DOPISKU for od, do in linie[j:koniec])):
                dopiski[j:koniec] = [False] * (koniec - j)
            j = koniec + 1
        zajete = sorted((c.od, c.do) for c in cytaty)
        for c in [*(Cytat(*linie[j], None, 0.0) for j in zakres if not dopiski[j]), *dawne]:
            i = bisect.bisect_left(zajete, (c.od, c.do))
            if i and zajete[i - 1][1] > c.od or i < len(zajete) and zajete[i][0] < c.do:
                continue
            zajete.insert(i, (c.od, c.do))
            cytaty.append(c)


def _naglowek_dymka(linia: str, nazwy: Sequence[str]) -> bool | None:
    """Linia, którą przy dymku pisze sam panel: True dla pełnego nagłówka i stanu pracy, False dla samej godziny albo
    samej nazwy agenta."""
    li = linia.strip()
    if li.startswith(PANEL) or _KROKI.fullmatch(li):       # „1 krok”, „5 kroków · 3:05”, „2 steps · 0:02”
        return True
    m = re.search(r"[0-9]", li)
    i = m.start() if m else len(li)
    przed, godzina = li[:i].strip(), li[i:]
    kto = przed.rstrip(",")
    agent = kto in nazwy
    czas = ":" in godzina and len(godzina) <= 10 and _CZAS.fullmatch(godzina) is not None
    if (agent or kto in ("Ty", "You")) and czas:
        return True
    return False if not przed and czas or agent and not godzina else None


def _scal(t: str, cytaty: list[Cytat]) -> list[Cytat]:
    """Sąsiednie cytaty tego samego tekstu w jeden, z przestankowymi znakami i pustymi liniami między nimi i na brzegach."""
    def bez_liter(a: int, b: int) -> bool:
        return a >= b or _LITERA.search(t, a, b) is None

    out: list[Cytat] = []
    for c in cytaty:
        # znaki przed pierwszą literą linii (punktor, numer, cudzysłów) i za ostatnią należą do cytatu
        linia = t.rfind("\n", 0, c.od) + 1
        numer = _NUMER_LINII.match(t, linia)
        if bez_liter(linia, c.od) or numer[1] and numer.end() <= c.od and bez_liter(numer.end(), c.od):
            c.od = linia
        za = _LITERA_LUB_ODSTEP.search(t, c.do)
        c.do = za.start() if za else len(t)
        p = out[-1] if out else None
        if p and (p.do >= c.od or bez_liter(p.do, c.od) and (p.kto == c.kto or c.kiedy == 0 or p.kiedy == 0)):
            if p.kiedy == 0:
                p.kto, p.kiedy = c.kto, c.kiedy
            p.do = max(p.do, c.do)
        else:
            out.append(c)
    return out


# ------------------------------------------------------------------------------------------------ tekst dla agenta
# Napisy czytają też `slowa_wlasciciela` i `tresc_cytatow`, więc zmiana dotyczy obu stron.
NAPISY = (
    {"twoja": "> cytat Twojej wiadomości z ", "czyja": "> cytat wiadomości, którą napisał ",
     "rozmowa": "> cytat z wcześniejszej rozmowy:", "napisal": "Właściciel napisał:", "dopisal": "Właściciel dopisał:",
     "bez_dopisku": "(właściciel wkleił to bez dopisku)"},
    {"twoja": "> quote of your message from ", "czyja": "> quote of a message written by ",
     "rozmowa": "> quote from an earlier conversation:", "napisal": "The owner wrote:", "dopisal": "The owner added:",
     "bez_dopisku": "(the owner pasted this without a comment)"},
)
_POCZATKI = tuple(n[k] for n in NAPISY for k in ("twoja", "czyja"))
_ROZMOWY = tuple(n["rozmowa"] for n in NAPISY)
_PODPISY = tuple(n[k] for n in NAPISY for k in ("napisal", "dopisal", "bez_dopisku"))


def _wlasne(tekst: str, cytaty: Sequence[Cytat]) -> list[tuple[int, int]]:
    """Kawałki między cytatami; bez liter i cyfr to resztki wklejki, nie słowa."""
    pary = zip([0, *(c.do for c in cytaty)], [*(c.od for c in cytaty), len(tekst)])
    return [(a, b) for a, b in pary if a < b and _SLOWA_WLASNE.search(tekst, a, b)]


def bez_cytatow(tekst: str, cytaty: Sequence[Cytat]) -> str:
    """Same słowa właściciela: wiadomość bez cytatów."""
    return "\n".join(t for a, b in _wlasne(tekst, cytaty) if (t := tekst[a:b].strip()))


def _chwila(kiedy: float) -> str:
    d = datetime.fromtimestamp(kiedy)
    return d.strftime("%H:%M" if d.date() == datetime.now().date() else "%d.%m, %H:%M")


def dla_agenta(tekst: str, cytaty: Sequence[Cytat], adresat: str | None, angielski: bool = False) -> str:
    """Wiadomość dla agenta `adresat` (nazwa rozmówcy): wklejone kawałki jako cytaty z autorem i chwilą, a pod nimi słowa
    właściciela. Bez cytatów tekst wraca bez zmian."""
    if not cytaty:
        return tekst
    n = NAPISY[bool(angielski)]
    bloki = []
    for c in cytaty:
        if c.kto is None:
            naglowek = n["rozmowa"]
        elif c.kto == adresat:
            naglowek = f"{n['twoja']}{_chwila(c.kiedy)}:"
        else:
            naglowek = f"{n['czyja']}{c.kto}, {_chwila(c.kiedy)}:"
        bloki.append((c.od, naglowek + "".join(f"\n> {li.rstrip()}" for li in tekst[c.od:c.do].strip().splitlines())))
    wlasne = _wlasne(tekst, cytaty)
    if not wlasne:
        bloki.append((len(tekst), n["bez_dopisku"]))
    for a, b in wlasne:
        # „>” na początku linii oznacza w tym układzie cytat
        tresc = tekst[a:b].strip().replace("\n>", "\n >")
        bloki.append((a, f"{n['napisal' if a < cytaty[0].od else 'dopisal']}\n{' ' if tresc.startswith('>') else ''}{tresc}"))
    return "\n\n".join(b for _, b in sorted(bloki, key=lambda b: b[0]))


def _naglowek_cytatu(linia: str) -> bool:
    return linia.endswith(":") and (linia.startswith(_POCZATKI) or linia in _ROZMOWY)


def slowa_wlasciciela(tekst: str) -> str:
    """Słowa właściciela z tekstu ułożonego przez `dla_agenta`; każdy inny tekst wraca bez zmian."""
    linie = tekst.splitlines()
    if not any(map(_naglowek_cytatu, linie)):
        return tekst
    out: list[str] = []
    for li in linie:
        if li.startswith(">") or li in _PODPISY:
            continue
        if li or out and out[-1]:         # puste linie po wyjętych cytatach nie rozdzielają słów właściciela
            out.append(li)
    return "\n".join(out).strip()


def tresc_cytatow(tekst: str) -> str:
    """Treść cytatów z tekstu ułożonego przez `dla_agenta`: kontekst słów właściciela, pusta bez cytatów."""
    linie = tekst.splitlines()
    if not any(map(_naglowek_cytatu, linie)):
        return ""
    return "\n".join(li[2:] for li in linie if li.startswith("> ") and not _naglowek_cytatu(li))


def z_krotszymi_cytatami(tekst: str, limit: int) -> str:
    """Tekst ułożony przez `dla_agenta` z cytatami przyciętymi łącznie do `limit` znaków. Nagłówki cytatów i słowa
    właściciela zostają całe: długa wklejka nie może wypchnąć tego, co dopisał pod nią."""
    out = []
    for li in tekst.splitlines():
        if li.startswith(">") and not _naglowek_cytatu(li):
            li, limit = li[:max(limit, 0)], limit - len(li)
            if not li:
                continue
        out.append(li)
    return "\n".join(out)


_WSTEP = re.compile(r"\s*(?:@[\w-]+(?::[\s,]*|[\s,]+))*")


def poczatek_tresci(tekst: str, tresc: str) -> int | None:
    """Przesunięcie tylko przy niezmienionej treści po wiodących wzmiankach i przycięciu brzegów."""
    koniec = len(tekst)
    while koniec and tekst[koniec - 1].isspace():
        koniec -= 1
    od = koniec - len(tresc)
    if tresc and od >= 0 and tekst.startswith(tresc, od) and _WSTEP.fullmatch(tekst, 0, od):
        return od
    return None


def do_danych(tekst: str, cytaty: Sequence[Cytat]) -> dict[str, Any]:
    """Pola `dane` wpisu: cytaty z miejscem w jednostkach JavaScriptu (dla panelu) i same słowa właściciela (dla pamięci)."""
    podwojne = [m.start() for m in _POZA_BMP.finditer(tekst)]
    utf16 = lambda i: i + bisect.bisect_left(podwojne, i)      # noqa: E731
    return {"cytaty": [{"od": utf16(c.od), "do": utf16(c.do), "kto": c.kto, "kiedy": c.kiedy} for c in cytaty],
            "wlasne": bez_cytatow(tekst, cytaty)}


# -------------------------------------------------------------------------------------------- teksty z ostatnich dni
OKNO_S = 7 * 86_400.0
OGON_SESJI = 32 << 20            # przy pierwszym czytaniu sesji omp tyle jej końca
WIERSZY_TEKSTOW = 20_000         # przy pierwszym czytaniu bazy agenta tyle ostatnich wierszy
POCZATEK_LINII = 600             # rola stoi na początku linii sesji; megabajtowych wyników narzędzi nie trzeba parsować
ROLA = b'"role":"assistant"'
PROFIL_RE = re.compile(r"[a-z0-9][a-z0-9_-]*")
PROFIL_LEKKI = "jarvo-lekki"     # tryb lekki Jarva odpowiada z osobnego profilu


def _modul(nazwa: str):
    """Moduł wtyczki załadowany przez plugin_api (`jarvo_hq_<nazwa>` w sys.modules) albo z pliku obok."""
    mod = sys.modules.get(f"jarvo_hq_{nazwa}")
    if mod is None:
        spec = importlib.util.spec_from_file_location(f"jarvo_hq_{nazwa}", Path(__file__).with_name(f"{nazwa}.py"))
        mod = importlib.util.module_from_spec(spec)
        sys.modules[f"jarvo_hq_{nazwa}"] = mod
        spec.loader.exec_module(mod)
    return mod


class Pamiec:
    """Teksty z ostatnich dni. `odswiez` dokłada to, co przybyło; niedostępne źródło nic nie dokłada, więc wiadomość idzie
    wtedy bez cytatu."""

    def __init__(self):
        self.zamek = threading.Lock()
        self.zbior = Zbior()
        self.hermes: dict[str, int] = {}      # ostatni przeczytany wiersz `messages` agenta
        self.omp: dict[Path, int] = {}        # miejsce, do którego przeczytana jest sesja omp
        self.wpisy = 0.0                      # najnowszy przeczytany wpis panelu

    def odswiez(self, home: Path, db, *, teraz: float, przerwa: float = 0.0) -> tuple[Zbior, list[str]]:
        """`przerwa`: tyle sekund oddechu dla reszty panelu co kilkadziesiąt tekstów (pierwsze czytanie w tle)."""
        od = teraz - OKNO_S
        rozmowcy = db.rozmowcy()
        nazwy = [n for r in rozmowcy for n in (r.get("nazwa"), r.get("nazwa_en")) if n]
        with self.zamek:
            nowe: list[Zrodlo] = []
            for r in rozmowcy:
                for kiedy, tekst in self._rozmowca(home, r, od):
                    nowe.append(Zrodlo(r["nazwa"], kiedy, tekst))
                    if przerwa and len(nowe) % 50 == 0:
                        time.sleep(przerwa)
            for kiedy, agenta, tekst in db.teksty_wpisow(max(self.wpisy, od)):
                self.wpisy = max(self.wpisy, kiedy)
                nowe.append(Zrodlo("Jarvo" if agenta else None, kiedy, tekst))
            if nowe:
                self.zbior = self.zbior.z_nowymi(nowe, od)
            return self.zbior, nazwy

    def _rozmowca(self, home: Path, r: Mapping, od: float) -> Iterable[tuple[float, str]]:
        cel = str(r.get("cel") or "")
        try:
            if r.get("zaplecze") == "omp":
                omp = _modul("omp_sesje")
                w = omp.wpisy(home).get(cel)
                plik = omp.plik_sesji(w) if w else None
                return self._sesja_omp(plik, od) if plik else []
            profile = [cel, PROFIL_LEKKI] if cel == "jarvo" else [cel]
            return [t for p in profile if PROFIL_RE.fullmatch(p) for t in self._baza(home, p, od)]
        except (OSError, sqlite3.Error, ValueError):
            return []

    def _baza(self, home: Path, profil: str, od: float) -> list[tuple[float, str]]:
        """Co agent napisał we wszystkich swoich sesjach, także w rutynach, od ostatnio przeczytanego wiersza."""
        plik = Path(home) / "profiles" / profil / "state.db"
        if not plik.exists():
            return []
        cz = _modul("czytnik")
        with closing(sqlite3.connect(f"{plik.resolve().as_uri()}?mode=ro", uri=True, timeout=2)) as c:
            ostatni = c.execute("SELECT COALESCE(MAX(id), 0) FROM messages").fetchone()[0]
            po = self.hermes.get(profil)
            if po is None or po > ostatni:        # numeracja mogła zacząć się od nowa po naprawie bazy
                po = ostatni - WIERSZY_TEKSTOW
            wiersze = c.execute(
                "SELECT timestamp, content FROM messages WHERE id > ? AND id <= ? AND role = 'assistant' AND timestamp >= ? "
                "AND session_id NOT LIKE 'jarvo\\_wp\\_%' ESCAPE '\\'", (po, ostatni, od)).fetchall()
        self.hermes[profil] = ostatni
        return [(kiedy, tekst) for kiedy, tresc in wiersze if (tekst := cz.tekst_tresci(cz._dekoduj_tresc(tresc))).strip()]

    def _sesja_omp(self, plik: Path, od: float) -> list[tuple[float, str]]:
        rozmiar = plik.stat().st_size
        start = self.omp.get(plik)
        if start is None or start > rozmiar:
            start = max(0, rozmiar - OGON_SESJI)
        if start == rozmiar:
            return []
        out = []
        with plik.open("rb") as f:
            f.seek(start)
            for linia in f:
                if not linia.endswith(b"\n"):
                    break                         # linia jeszcze się pisze
                start += len(linia)
                if ROLA not in linia[:POCZATEK_LINII]:
                    continue
                try:
                    w = json.loads(linia)
                    kiedy = datetime.fromisoformat(w["timestamp"].replace("Z", "+00:00")).timestamp()
                    czesci = w["message"]["content"]
                except (ValueError, KeyError, TypeError, AttributeError):
                    continue
                for c in czesci if kiedy >= od and isinstance(czesci, list) else ():
                    if c.get("type") == "text":
                        out.append((kiedy, str(c.get("text") or "")))
                    elif c.get("type") == "toolCall":
                        out += [(kiedy, t) for t in _modul("czytnik_omp").teksty_oddania(c.get("name") or "", c.get("arguments"))]
        self.omp[plik] = start
        return out


_PAMIEC = Pamiec()


def rozgrzej(home: Path, db) -> None:
    """Czyta teksty z ostatnich dni po starcie panelu, żeby pierwsza wiadomość na to nie czekała."""
    try:
        _PAMIEC.odswiez(Path(home), db, teraz=time.time(), przerwa=0.005)
    except Exception as exc:                      # noqa: BLE001  przeczyta je pierwsza wiadomość
        print(f"jarvo-hq: teksty do cytatów: {type(exc).__name__}: {exc}", file=sys.stderr)


def rozpoznaj(home: Path, db, tekst: str, adresat: str | None = None, *, pamiec: Pamiec | None = None) -> list[Cytat]:
    """Wklejone kawałki tekstu, który właściciel właśnie wysyła. `adresat`: nazwa rozmówcy, do którego idzie wiadomość;
    sama krótka wklejka jego słów to wybór właściciela, a nie cytat. Błąd czytania rozmów nie zatrzymuje wysyłki:
    wiadomość idzie wtedy bez cytatów."""
    if not moze_miec_cytat(tekst):
        return []
    try:
        zbior, nazwy = (pamiec or _PAMIEC).odswiez(Path(home), db, teraz=time.time())
        return bez_wyboru(tekst, rozpoznaj_w(tekst, zbior, nazwy), adresat)
    except Exception as exc:                      # noqa: BLE001  wiadomość właściciela jest ważniejsza niż podpis cytatu
        print(f"jarvo-hq: cytaty we wklejce: {type(exc).__name__}: {exc}", file=sys.stderr)
        return []


def nazwa_rozmowcy(db, wid: str) -> str | None:
    """Nazwa rozmówcy wątku: agent dostaje swoje wklejone słowa jako „Twoje”."""
    r = db.rozmowca_watku(wid)
    return (r or {}).get("nazwa") or None
