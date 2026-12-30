"""Oś czasu wątku (docs/HQ.md „Rozmowy”): wpisy aplikacji (wiadomości właściciela, notatki systemu) scalone z
wierszami sesji Hermesa każdego członka (czytnik.py: projekcja Hermesa albo zapasowa, cały rodowód sesji).

- **Nasze wiersze** użytkownika są ukryte (wpis właściciela już je pokazuje): id = `user_msg_id` przebiegu, a zanim
  go znamy, skrót trwałej projekcji = `payload_sha` i czas ≥ `wyslany_at − 2 s`. Tak znika też blok kontekstu, który
  agent dostał przed prośbą, i obrazy zapisane jako `[screenshot]`.
- **Reguły** (najpierw `display_kind`): `hidden` pominięty; `steer` naszego „Dopisz” pominięty (pokazuje go wpis;
  dopasowanie całymi liniami po zdjęciu znacznika Hermesa, `czytnik.dopisek_w_steerze`), obcy = `dopisano` (tekst bez
  znacznika); `async_delegation_complete`/`process_complete` = `dostawa`; `failed_turn` = `blad_tury`; inne
  rodzaje = `system`; użytkownik: nasz = ukryty, `[kanban] Task …` = `budzenie`, `[Cron delivery: <rutyna>]` = `rutyna`
  (raport rutyny wpisany przez Hermesa do sesji tematu: wiadomość agenta z nazwą rutyny, `rutyna: {nazwa}`; ta sama
  pozycja z wpisu systemu `{typ: rutyna, agent, nazwa}`, gdy temat nie miał sesji: rozmowcy.raporty),
  streszczenie kompresji = `kompresja`,
  reszta = `obca` (w wątku `import` dymek właściciela); asystent z `tool_calls` = grupa `kroki` przed następnym
  tekstem (czas kroku z zapisanych `kroki` przebiegu), `kanban_create` dodatkowo `przekazanie`; asystent z tekstem =
  `agent`, ale bez linii `[SILENT]` (cicha odpowiedź na budzenie: Hermes jej nie dostarcza, my też nie pokazujemy;
  sama cisza = brak pozycji); `tool` uzupełnia błąd kroku; sesja rodowodu, której już nie ma = `luka`.
- **Szczegóły kroku**: każdy krok z id wywołania ma adres `ref` (`h:<agent>:<rola>:<id>`, w sesji omp
  `o:<wpis>:<id>`); argumenty, myśl i wynik czyta dopiero rozwinięcie kroku (`krok_hermesa`, `widok_kroku`).
- **Tura w toku**: wiersze członka od `user_msg_id` aktywnego przebiegu mają `w_toku: true` i `przebieg_id`
  (klient składa je w żywy dymek); kursor `po` cofa się do nich, więc po końcu przebiegu przyjdą jeszcze raz już bez
  `w_toku` (klient podmienia pozycje po `id`). Tak samo otwarta grupa kroków.
- **Kolejność**: w obrębie członka kolejność Hermesa (id / display_order, nigdy czas), między źródłami scalanie
  k-drożne po czasie następnej pozycji każdego źródła.
- **Kursor** (nieprzezroczysty base64 JSON): pokolenie kompresji `g` (liczba wierszy skompaktowanych) i dla każdego
  źródła (`w` = wpisy, `<agent>:<rola>` = rodowód członka) indeksy `[pierwszy, za ostatnim]` wczytanych wierszy
  w kolejności źródła. Inne `g` = odpowiedź z najnowszą stroną i `pelny: true`.
- `pozycje_kontekstu` daje te same pozycje w kształcie wejścia kontekst.blok.
Czyste funkcje nad (Rozmowy, Czytnik); testy: tests/test_scalanie.py.
"""

from __future__ import annotations

import base64
import bisect
import hashlib
import heapq
import importlib.util
import json
import re
import sqlite3
import sys
import threading
from collections import OrderedDict
from pathlib import Path
from typing import Any, Callable, Iterable, Mapping

LIMIT = 80
LIMIT_MAKS = 200
PODGLAD_KROKU = 300
# Podgląd wyniku kroku liczony tylko dla pozycji zwracanej strony (_gotowa_strona), z redakcją samego początku wyniku
# (PRZED_PODGLADEM znaków; sekret zaczęty w pokazanych 300 znakach mieści się w nim cały, klucz prywatny wzorzec łapie
# do końca tekstu) i pamięcią gotowych podglądów po skrócie tego początku. 20.11: oś wątku Jarva (~500 pozycji, ~700
# wyników narzędzi) liczyła ~1,3 s na każde zapytanie, z czego ~1,2 s to redakcja wyników całej historii.
PRZED_PODGLADEM = 4096
PODGLADY_MAKS = 8192
_podglady: dict[tuple[Callable, str], str] = {}
# Intencje kroków sesji omp (jedna linia do 200 znaków, czytnik_omp.opis_kroku) po redakcji: oś liczy pozycje całego
# okna sesji przy każdym zapytaniu, a redakcja tych samych intencji brała połowę jego czasu.
INTENCJA_KROKU = 140
INTENCJE_MAKS = 32768
_intencje: dict[tuple[Callable, str], str] = {}
OKNO_SHA = 2.0
BLAD_NARZEDZIA = re.compile(r'^\s*(?:\{\s*"(?:error|blad)"|Error\b|ERROR\b|Traceback\b)')
SYSTEMOWE = {"auto_continue": "Automatyczna kontynuacja", "model_switch": "Zmiana modelu",
             "personality_switch": "Zmiana osobowości", "skill_invocation": "Użyto umiejętności",
             "internal_notification": "Komunikat systemowy"}
DOSTAWY = ("async_delegation_complete", "process_complete")
# znacznik cichej odpowiedzi (Hermes cron/scheduler.py SILENT_MARKER): cała linia, także w `…` albo z kropką
CISZA = re.compile(r"^[ \t]*`?\[SILENT\]`?[.!]?[ \t]*$", re.I | re.M)


def bez_ciszy(tekst: str) -> str:
    """Tekst odpowiedzi bez linii `[SILENT]`; pusty, gdy agent odpowiedział samą ciszą."""
    return CISZA.sub("", tekst).strip() if "silent" in tekst.lower() else tekst


def _sha(tekst: str) -> str:
    return hashlib.sha256(str(tekst or "").encode("utf-8", "surrogatepass")).hexdigest()


# Hermes 1.0.8 zapisuje przy obrazie z API linię `[Image attached at: <kopia w cache>]` przed `[screenshot]`, której
# trwała projekcja panelu nie zna: bez niej skrót się nie zgadzał i wiadomość z obrazem stała drugi raz („z Telegrama”)
OBRAZ_HERMESA = re.compile(r"\n\n(?:\[Image attached at: [^\n]*\]\n)+(?=\[screenshot\])")


def _projekcja_wiersza(tresc: str) -> str:
    """Treść wiersza użytkownika w postaci trwałej projekcji panelu (`kontekst.projekcja_trwala`)."""
    return OBRAZ_HERMESA.sub("\n", tresc) if "[Image attached at: " in tresc else tresc


def _raz(pamiec: dict, maks: int, klucz: tuple, licz: Callable[[], str]) -> str:
    """Wartość z pamięci procesu albo policzona teraz; z pełnej pamięci wypada najstarszy wpis."""
    gotowe = pamiec.get(klucz)
    if gotowe is None:
        if len(pamiec) >= maks:                  # trasy liczą oś w kilku wątkach naraz
            try:
                pamiec.pop(next(iter(pamiec)), None)
            except (StopIteration, RuntimeError):
                pass
        gotowe = pamiec[klucz] = licz()
    return gotowe


def _podglad(tresc: str, utajnij: Callable[[str], str] | None) -> str:
    """Początek wyniku narzędzia po redakcji (PODGLAD_KROKU znaków); ten sam początek liczony raz na proces."""
    poczatek = tresc[:PRZED_PODGLADEM]
    if utajnij is None:
        return poczatek[:PODGLAD_KROKU]
    return _raz(_podglady, PODGLADY_MAKS, (utajnij, _sha(poczatek)), lambda: utajnij(poczatek)[:PODGLAD_KROKU])


def _intencja(tekst: str, utajnij: Callable[[str], str] | None) -> str:
    """Intencja kroku sesji omp po redakcji (INTENCJA_KROKU znaków); ta sama intencja liczona raz na proces."""
    if utajnij is None:
        return tekst[:INTENCJA_KROKU]
    return _raz(_intencje, INTENCJE_MAKS, (utajnij, tekst), lambda: utajnij(tekst)[:INTENCJA_KROKU])


def _etykieta_domyslna(nazwa: str | None, args: Any = None) -> dict:
    nazwa = nazwa or "?"
    return {"tool": nazwa, "verb": nazwa.replace("_", " "), "verb_en": nazwa.replace("_", " "), "detail": ""}


def _args(tc: Mapping) -> dict:
    f = tc.get("function") if isinstance(tc.get("function"), dict) else {}
    raw = f.get("arguments") if f else tc.get("arguments")
    if isinstance(raw, dict):
        return raw
    try:
        d = json.loads(raw or "{}")
    except (TypeError, ValueError):
        return {}
    return d if isinstance(d, dict) else {}


def _nazwa_narzedzia(tc: Mapping) -> str:
    f = tc.get("function") if isinstance(tc.get("function"), dict) else {}
    return str((f or {}).get("name") or tc.get("name") or "?")


# ----------------------------------------------------------------------------------------------- kursor

def koduj_kursor(g: int, z: Mapping[str, list[int]]) -> str:
    surowe = json.dumps({"g": g, "z": {k: [int(v[0]), int(v[1])] for k, v in z.items()}}, separators=(",", ":"))
    return base64.urlsafe_b64encode(surowe.encode()).decode().rstrip("=")


def dekoduj_kursor(tekst: str | None) -> dict | None:
    """Kursor osi albo None; zły = ValueError (trasa: 400)."""
    if not tekst:
        return None
    try:
        surowe = base64.urlsafe_b64decode(tekst + "=" * (-len(tekst) % 4))
        d = json.loads(surowe)
        z = {str(k): [int(v[0]), int(v[1])] for k, v in (d.get("z") or {}).items()}
        return {"g": int(d.get("g") or 0), "z": z}
    except (ValueError, TypeError, AttributeError, IndexError, KeyError) as exc:
        raise ValueError("zły kursor osi") from exc


# ----------------------------------------------------------------------------------------------- źródła

def _pozycja(**pola) -> dict:
    p = {"id": "", "rodzaj": "", "kanal": None, "ts": 0.0, "agent": None, "tryb": None, "tekst": "", "kroki": [],
         "pliki": [], "przebieg_id": None, "w_toku": False}
    p.update(pola)
    return p


def _wpisy(wpisy: list[dict]) -> list[dict]:
    """Pozycje wpisów wątku; `pliki` odłożone: krotka ścieżek albo załączników, karty liczy `_gotowa_strona`."""
    out = []
    for i, w in enumerate(wpisy):
        d = w.get("dane") or {}
        if w["rodzaj"] == "system" and d.get("typ") == "rutyna":   # raport rutyny bez lustra Hermesa (rozmowcy.raporty)
            tekst = w.get("tekst") or ""
            out.append(_pozycja(id=w["id"], rodzaj="rutyna", ts=float(w["utworzony_at"]), agent=d.get("agent"),
                                rola="rozmowa", tekst=tekst, rutyna={"nazwa": d.get("nazwa") or ""},
                                pliki=_kandydaci(tekst), wpis=w, _i=i))
            continue
        out.append(_pozycja(id=w["id"], rodzaj=w["rodzaj"], ts=float(w["utworzony_at"]), tekst=w.get("tekst") or "",
                            tryb=w.get("tryb"), pliki=tuple(w.get("zalaczniki") or ()), wpis=w, _i=i))
    return out


class _BezWznowienia(Exception):
    """Ogon dotyka kroku albo karty sprzed granicy wznowienia: trzeba policzyć całość."""


def _czlonek(agent: str, rola: str, linia: list[dict], przebiegi: list[dict], wpisy_id: Mapping[str, dict], *,
             import_: bool, budzenia, etykieta: Callable, utajnij: Callable[[str], str] | None,
             plik: Callable[[str], dict | None] | None, czytnik, zrodlo_obcej: str | None = None,
             wznow: dict | None = None, slad: dict | None = None) -> tuple[list[dict], dict]:
    """Pozycje jednego członka (cały rodowód) i informacje do kursora: `koniec` (liczba wierszy), `od_ponownie`
    (indeks pierwszego wiersza, który trzeba wysłać jeszcze raz: tura w toku albo otwarta grupa kroków),
    `skompaktowane` (pokolenie kompresji)."""
    nasze = [p for p in przebiegi if p["agent"] == agent and (p.get("rola") or "rozmowa") == rola
             and (p.get("wyslany_at") is not None or p.get("user_msg_id") is not None)]
    po_id = {int(p["user_msg_id"]): p for p in nasze if p.get("user_msg_id") is not None}
    po_sha = [p for p in nasze if p.get("payload_sha")]
    dopisane = {str((p.get("payload") or {}).get("prosba") or "").strip() for p in przebiegi
                if p["agent"] == agent and p.get("dopisany_do")}
    dopisane.discard("")
    out: list[dict] = []
    i = 0
    biezacy: dict | None = None
    grupa: dict | None = None
    kroki_wywolan: dict[str, dict] = {}
    licznik_krokow: dict[str, int] = {}
    od_ponownie: int | None = None
    skompaktowane = 0
    ostatni_ts = 0.0
    przekazania: dict[str, dict] = {}
    punkt: tuple | None = None       # stan przed ostatnim wierszem, przed którym nie było otwartej grupy kroków
    dziennik: list[str] = []         # klucze licznik_krokow w kolejności zliczania
    znane: list[str] = []            # identyfikatory wywołań w kolejności kroków
    stare_id: frozenset = frozenset()
    if wznow is not None:            # liczony sam ogon: `out` to pozycje od granicy, reszta jest w pamięci (_ogon)
        i, od_ponownie, skompaktowane, ostatni_ts = wznow["i"], wznow["od_ponownie"], wznow["skompaktowane"], wznow["ts"]
        biezacy = next((p for p in nasze if p["id"] == wznow["biezacy"]), None)
        if wznow["biezacy"] is not None and biezacy is None:
            raise _BezWznowienia
        licznik_krokow, stare_id = dict(wznow["licznik"]), wznow["wywolania"]

    def tryb_biezacego() -> str | None:
        if not biezacy:
            return None
        if biezacy.get("zrodlo") == "przekaz":
            return "przekaz"
        w = wpisy_id.get(biezacy.get("wpis_id") or "")
        return (w or {}).get("tryb")

    def wspolne(m: dict, idx: int) -> dict:
        nonlocal od_ponownie
        w_toku = bool(biezacy and biezacy.get("aktywny"))
        if w_toku and od_ponownie is None:
            od_ponownie = idx
        d = {"ts": float(m["ts"]), "agent": agent, "rola": rola, "przebieg_id": biezacy["id"] if biezacy else None,
             "w_toku": w_toku, "_i": idx}
        # tura zwykłej rozmowy (wpis `dane.czat`): panel podpisuje ją „Zwykła rozmowa”, nie nazwą agenta
        if biezacy and m.get("rola") == "assistant":
            uzycie = biezacy.get("uzycie")
            if isinstance(uzycie, dict) and uzycie.get("wykonawca"):
                d["wykonawca"] = uzycie["wykonawca"]
        if biezacy and ((wpisy_id.get(biezacy.get("wpis_id") or "") or {}).get("dane") or {}).get("czat"):
            d["czat"] = True
        return d

    for si, s in enumerate(linia):
        if wznow is not None and si < wznow["si"]:
            continue
        if s.get("stan") == "brak_sesji":
            out.append(_pozycja(id=f"l:{agent}:{s['sesja_id']}", rodzaj="luka", ts=ostatni_ts, agent=agent, _i=i,
                                tekst="Starsza część rozmowy została usunięta przez Hermesa"))
            i += 1
            continue
        wiersze = s.get("wiersze") or []
        for j in range(wznow["j"] if wznow is not None and si == wznow["si"] else 0, len(wiersze)):
            m = wiersze[j]
            if grupa is None:
                punkt = (si, j, i, len(out), (biezacy or {}).get("id"), od_ponownie, skompaktowane, ostatni_ts,
                         len(dziennik), len(znane))
            idx = i
            i += 1
            ostatni_ts = float(m.get("ts") or ostatni_ts)
            if m.get("skompaktowany"):
                skompaktowane += 1
            rodzaj, rola_m, tresc = m.get("rodzaj"), m.get("rola"), m.get("tresc") or ""
            if rola_m == "assistant":
                tresc = bez_ciszy(tresc)
            klucz = f"m:{agent}:{m['klucz']}" if rola == "rozmowa" else f"m:{agent}.{rola}:{m['klucz']}"
            if rodzaj == "hidden":
                continue
            if rola_m == "tool":
                if (m.get("tool_call_id") or "") in stare_id:      # krok albo karta sprzed granicy: obiekt z pamięci
                    raise _BezWznowienia
                k = kroki_wywolan.get(m.get("tool_call_id") or "")
                if k is not None:
                    k["blad"] = bool(BLAD_NARZEDZIA.match(tresc))
                    k["_wynik"] = tresc[:PRZED_PODGLADEM]   # podgląd (redakcja) dopiero dla strony osi: _gotowa_strona
                    p = przekazania.get(m.get("tool_call_id") or "")
                    if p is not None:
                        try:
                            wynik = json.loads(tresc)
                        except ValueError:
                            wynik = {}
                        if isinstance(wynik, dict) and wynik.get("task_id"):
                            p["karta"] = {**(p.get("karta") or {}), "task_id": str(wynik["task_id"])}
                continue
            if rola_m == "user":
                grupa = None
                # Hermes 1.0.8 zapisuje też dopisek dostarczony między turami jako zwykły wiersz `user` w znaczniku
                # OUT-OF-BAND (bez display_kind `steer`); bez tej reguły stał na osi drugi raz jako „z Telegrama”
                if rodzaj == "steer" or (not rodzaj and czytnik.tekst_steera(tresc) != tresc.strip()):
                    if any(czytnik.dopisek_w_steerze(tresc, d) for d in dopisane):
                        continue
                    out.append(_pozycja(id=klucz, rodzaj="dopisano", **wspolne(m, idx),
                                        tekst=czytnik.tekst_steera(tresc)))
                    continue
                if rodzaj in DOSTAWY:
                    out.append(_pozycja(id=klucz, rodzaj="dostawa", **wspolne(m, idx), tekst=tresc,
                                        dostawa={"rodzaj": rodzaj, "opis": tresc[:300]}))
                    continue
                if rodzaj:
                    out.append(_pozycja(id=klucz, rodzaj="system", **wspolne(m, idx),
                                        tekst=SYSTEMOWE.get(rodzaj, "Komunikat systemowy")))
                    continue
                nasz = po_id.get(int(m.get("id") or 0))
                if nasz is None and po_sha:
                    # bez `user_msg_id` (zanim go znamy) albo kopia naszej prośby w nowej sesji po kompresji w trakcie
                    # tury (25.11: inne id wiersza, więc prośba stała drugi raz, a tura bez `w_toku` dublowała dymek)
                    sha = _sha(_projekcja_wiersza(tresc))
                    pasuja = [p for p in po_sha if p["payload_sha"] == sha
                              and float(m["ts"]) >= float(p.get("wyslany_at") or 0) - OKNO_SHA]
                    nasz = next((p for p in pasuja if p.get("user_msg_id") is None), None) or max(
                        pasuja, key=lambda p: float(p.get("wyslany_at") or 0), default=None)
                if nasz is not None:
                    biezacy = nasz
                    if nasz.get("aktywny") and od_ponownie is None:
                        od_ponownie = idx
                    if budzenia and nasz.get("zrodlo") == "system":
                        b = budzenia.parsuj(tresc)
                        if b:
                            out.append(_pozycja(id=f"b:{agent}:{m['klucz']}", rodzaj="budzenie", **wspolne(m, idx),
                                                tekst=tresc, budzenie=b))
                    continue
                biezacy = None
                b = budzenia.parsuj(tresc) if budzenia else None
                r = budzenia.rutyna(tresc) if budzenia and not b else None
                if b:
                    out.append(_pozycja(id=f"b:{agent}:{m['klucz']}", rodzaj="budzenie", **wspolne(m, idx),
                                        tekst=tresc, budzenie=b))
                elif r:                         # raport rutyny w sesji tematu: mówi agent, nie właściciel
                    out.append(_pozycja(id=klucz, rodzaj="rutyna", **wspolne(m, idx), tekst=r["tekst"],
                                        rutyna={"nazwa": r["nazwa"]}, pliki=_pliki(r["tekst"], plik)))
                elif m.get("podsumowanie"):
                    out.append(_pozycja(id=klucz, rodzaj="kompresja", **wspolne(m, idx),
                                        tekst="Streszczenie wcześniejszej rozmowy"))
                elif import_ or zrodlo_obcej:   # wątek rozmówcy: wiadomość z tematu Telegrama to dymek właściciela 📱
                    poz = _pozycja(id=klucz, rodzaj="wlasciciel", **wspolne(m, idx), tekst=tresc, wpis=None, zrodlo=zrodlo_obcej)
                    if zrodlo_obcej:                 # dymek właściciela, nie agenta (jak dymek z wpisu panelu)
                        poz["agent"] = None
                    out.append(poz)
                else:
                    out.append(_pozycja(id=klucz, rodzaj="obca", **wspolne(m, idx), tekst=tresc))
                continue
            if rola_m != "assistant":
                continue
            if rodzaj == "failed_turn":
                grupa = None
                poz = _pozycja(id=klucz, rodzaj="blad_tury", **wspolne(m, idx), tekst=tresc)
                try:
                    pr = _przebiegi()
                    b = pr.blad_za_duzej_rozmowy(tresc) or pr.blad_uwierzytelnienia(tresc)
                    if b is not None:
                        poz["blad"] = b
                except Exception:
                    pass
                out.append(poz)
                continue
            if rodzaj:
                out.append(_pozycja(id=klucz, rodzaj="system", **wspolne(m, idx),
                                    tekst=SYSTEMOWE.get(rodzaj, "Komunikat systemowy")))
                continue
            if m.get("tool_calls"):
                if grupa is None:
                    grupa = _pozycja(id=klucz, rodzaj="kroki", **wspolne(m, idx))
                    grupa["_otwarta"] = True
                    out.append(grupa)
                zapisane = (biezacy or {}).get("kroki") or []
                for tc in m["tool_calls"]:
                    if not isinstance(tc, dict):
                        continue
                    nazwa, args = _nazwa_narzedzia(tc), _args(tc)
                    e = etykieta(nazwa, args)
                    n = licznik_krokow.get((biezacy or {}).get("id") or "", 0)
                    licznik_krokow[(biezacy or {}).get("id") or ""] = n + 1
                    dziennik.append((biezacy or {}).get("id") or "")
                    czas = None
                    if n < len(zapisane) and isinstance(zapisane[n], dict) and zapisane[n].get("narzedzie") == nazwa:
                        czas = zapisane[n].get("czas_ms")
                    krok = {"ts": float(m["ts"]), "narzedzie": nazwa, "verb": e.get("verb", nazwa),
                            "verb_en": e.get("verb_en", nazwa), "detail": e.get("detail", ""), "czas_ms": czas,
                            "blad": False, "podglad": "", "ref": ref_kroku("h", agent, rola, tc.get("id"))}
                    u = _czytnik_omp().argumenty_urzadzenia(nazwa, args)
                    if u is not None:                 # telefon i Komputer: podgląd na żywo (bez treści argumentów)
                        krok["args"] = u
                    grupa["kroki"].append(krok)
                    if tc.get("id"):
                        kroki_wywolan[str(tc["id"])] = krok
                        znane.append(str(tc["id"]))
                    if nazwa == "kanban_create":
                        p = _pozycja(id=f"{klucz}:p{len(grupa['kroki'])}", rodzaj="przekazanie", **wspolne(m, idx),
                                     tekst=str(args.get("title") or ""),
                                     karta={"task_id": None, "tytul": str(args.get("title") or ""),
                                            "agent": str(args.get("assignee") or "")})
                        out.append(p)
                        if tc.get("id"):
                            przekazania[str(tc["id"])] = p
                if tresc.strip():
                    grupa["_otwarta"] = False
                    grupa = None
                    out.append(_pozycja(id=f"{klucz}:t", rodzaj="agent", **wspolne(m, idx), tekst=tresc,
                                        tryb=tryb_biezacego(), pliki=_pliki(tresc, plik)))
                continue
            if tresc.strip():
                if grupa is not None:
                    grupa["_otwarta"] = False
                    grupa = None
                out.append(_pozycja(id=klucz, rodzaj="agent", **wspolne(m, idx), tekst=tresc, tryb=tryb_biezacego(),
                                    pliki=_pliki(tresc, plik)))
    if grupa is not None and grupa.get("_otwarta"):
        od_ponownie = grupa["_i"] if od_ponownie is None else min(od_ponownie, grupa["_i"])
    if grupa is None:                # koniec danych bez otwartej grupy: granica za ostatnim wierszem (nie za luką)
        punkt = None
        if linia and linia[-1].get("stan") != "brak_sesji":
            punkt = (len(linia) - 1, len(linia[-1].get("wiersze") or []), i, len(out), (biezacy or {}).get("id"),
                     od_ponownie, skompaktowane, ostatni_ts, len(dziennik), len(znane))
    if slad is not None and punkt is not None:
        licznik = dict(wznow["licznik"]) if wznow is not None else {}
        for kl in dziennik[:punkt[8]]:
            licznik[kl] = licznik.get(kl, 0) + 1
        slad.update(si=punkt[0], j=punkt[1], i=punkt[2], out=punkt[3] + (wznow["out"] if wznow is not None else 0),
                    biezacy=punkt[4], od_ponownie=punkt[5], skompaktowane=punkt[6], ts=punkt[7], licznik=licznik,
                    wywolania=stare_id | frozenset(znane[:punkt[9]]))
    for p in out:
        p.pop("_otwarta", None)
    return out, {"koniec": i, "od_ponownie": od_ponownie, "skompaktowane": skompaktowane}


def _obok(nazwa: str):
    """Moduł wtyczki `<nazwa>.py` (załadowany przez plugin_api jako jarvo_hq_<nazwa> albo z pliku obok)."""
    mod = sys.modules.get(f"jarvo_hq_{nazwa}")
    if mod is None:
        spec = importlib.util.spec_from_file_location(f"jarvo_hq_{nazwa}", Path(__file__).with_name(f"{nazwa}.py"))
        mod = importlib.util.module_from_spec(spec)
        sys.modules[f"jarvo_hq_{nazwa}"] = mod
        spec.loader.exec_module(mod)
    return mod


def _sciezki():
    return _obok("sciezki")


def _przebiegi():
    """przebiegi.py wtyczki do rozpoznawania błędów logowania/okna w zapisanych wierszach `failed_turn`."""
    mod = sys.modules.get("jarvo_hq_przebiegi")
    if mod is None:
        spec = importlib.util.spec_from_file_location("jarvo_hq_przebiegi", Path(__file__).with_name("przebiegi.py"))
        mod = importlib.util.module_from_spec(spec)
        sys.modules["jarvo_hq_przebiegi"] = mod
        spec.loader.exec_module(mod)
    return mod


def _czytnik_omp():
    """argumenty_urzadzenia: bezpieczne argumenty kroków telefonu i Komputera (podgląd na żywo)."""
    return _obok("czytnik_omp")


# ścieżki floty w odpowiedzi agenta: /opt/data/… (stare rozmowy) i faktyczny korzeń danych (HERMES_HOME)
SCIEZKA_RE = _sciezki().wzorzec(r"[^\s,;\"'<>()\[\]{}`]+", _sciezki().korzen_danych())


_ODLOZONE = object()        # odłożone sprawdzanie plików: _pliki oddaje same ścieżki, karty liczy _gotowa_strona


def _kandydaci(tekst: str) -> tuple[str, ...]:
    """Ścieżki z tekstu w kolejności i bez powtórzeń, dokładnie te, o które `_pliki` pyta `plik`."""
    out, widziane = [], set()
    for s in SCIEZKA_RE.findall(tekst or ""):
        s = s.rstrip(".,:;!?…*_)")
        if s not in widziane:
            widziane.add(s)
            out.append(s)
    return tuple(out)


def _z_kandydatow(sciezki: Iterable[str], plik: Callable[[str], dict | None] | None) -> list[dict]:
    """Karty plików ze ścieżek `_kandydaci`: ta sama kolejność pytań i ten sam limit 8 co w `_pliki`."""
    if plik is None:
        return []
    out = []
    for s in sciezki:
        e = plik(s)
        if e:
            out.append(e)
        if len(out) >= 8:
            break
    return out


def _pliki(tekst: str, plik: Callable[[str], dict | None] | None) -> list[dict]:
    if plik is None:
        return []
    if plik is _ODLOZONE:           # odłożone sprawdzanie plików: krotka ścieżek zamiast listy kart (_gotowa_strona)
        return _kandydaci(tekst)
    out, byly = [], set()
    for s in SCIEZKA_RE.findall(tekst or ""):
        s = s.rstrip(".,:;!?…*_)")
        if s in byly:
            continue
        byly.add(s)
        e = plik(s)
        if e:
            out.append(e)
        if len(out) >= 8:
            break
    return out


def _czas(v: Any) -> float:
    """Czas wpisu sesji omp (ISO 8601 albo liczba sekund / milisekund) → sekundy epoki."""
    if isinstance(v, (int, float)):
        return float(v) / (1000.0 if v > 1e11 else 1.0)
    try:
        from datetime import datetime
        return datetime.fromisoformat(str(v).replace("Z", "+00:00")).timestamp()
    except (TypeError, ValueError):
        return 0.0


def pozycje_omp(r: Mapping, os_: Mapping, utajnij: Callable[[str], str] | None = None,
                tury: Iterable[tuple[float, float | None, str]] = (),
                dopisane: Mapping[str, str] | None = None) -> list[dict]:
    """Oś sesji omp (czytnik_omp.os_sesji) jako pozycje osi: wiadomości spoza panelu = dymek właściciela ze źródłem
    (📱 telegram, ⌨ terminal; z panelu pokazuje je wpis), asystent = `agent`, narzędzia = `kroki` z nazwą, intencją
    i adresem `ref` (argumenty i wyniki dopiero na żądanie, czytnik_omp.szczegoly), kompresja = `kompresja`.
    Odpowiedź na wiadomości panelu niesie
    `przebieg_id` (ostatni) i `przebiegi` (wszystkie z partii; klucz wiadomości = id przebiegu), więc żywy dymek
    przebiegu znika, gdy oś ma już odpowiedź z pliku sesji (bez dubla). `tury`: tury bez wiadomości z panelu
    (`przebiegi.Rejestr.tura_omp`) jako (start, koniec albo None, id przebiegu); plik sesji nie zaczyna ich wpisem
    użytkownika z kluczem, więc pozycje z czasu takiej tury należą do jej przebiegu (żywy dymek je chowa, a po końcu
    nie doklejają się do odpowiedzi poprzedniej tury), a dopiski z panelu w jej trakcie zostają ostatnim przebiegiem.
    `dopisane`: przebieg dopisku z panelu → przebieg tury, do której go dopisano (wpis z `dane.dopisane_do`); pozycje
    po dopisku niosą w `przebiegi` także przebieg tej tury, jak w turze bez wiadomości z panelu. Panel po przeładowaniu
    nie ma w sklepie przebiegów dopisków (skończone, `wlaczony`), więc bez tego dalsza praca trwającej tury stała na osi
    i drugi raz w odcinkach jej żywego dymka."""
    out, agent, tura, tura_ts = [], r["klucz"], [], 0.0
    slowo = _obok("hq_core").tool_label           # krok słowem („czeka na pracę w tle”), nie nazwą narzędzia sesji
    tla = sorted(tury, key=lambda t: t[0])
    starty = [t[0] for t in tla]
    for i, e in enumerate(os_.get("wpisy") or []):
        # `_i` = stały numer wpisu z czytnika (`n`): okno ostatnich wpisów sesji przesuwa się, a kursor `?po=` ma widzieć
        # nowe wpisy (28.11: indeks w oknie stał w miejscu i `?po=` po turze Operatora wracał pusty)
        wsp = {"id": f"o:{agent}:{e.get('id')}", "ts": _czas(e.get("czas")), "agent": agent, "rola": "rozmowa",
               "_i": int(e["n"]) if isinstance(e.get("n"), int) else i}
        typ = e.get("typ")
        if e.get("silnik"):                          # tura innego silnika (obce.jsonl): nagłówek wiadomości go nazywa
            wsp["silnik"] = " ".join(x for x in (str(e["silnik"]), str(e.get("model") or "")) if x)
        if typ == "uzytkownik":
            tura, tura_ts = [str(k) for k in e.get("klucze") or []], wsp["ts"]
            if dopisane:
                tura = list(dict.fromkeys([*(dopisane[k] for k in tura if k in dopisane), *tura]))
            bloki = e.get("bloki") or [{"zrodlo": e.get("zrodlo"), "tekst": e.get("tekst")}]
            for j, b in enumerate(bloki):
                if b.get("zrodlo") in ("panel", "limit"):  # panel ma osobny wpis, pobudka nie pochodzi od właściciela
                    continue
                out.append(_pozycja(rodzaj="wlasciciel", tekst=str(b.get("tekst") or ""), wpis=None,
                                    zrodlo=str(b.get("zrodlo") or "terminal"),
                                    **{**wsp, "agent": None, "id": wsp["id"] + (f":{j}" if j else "")}))
            continue
        nr = bisect.bisect_right(starty, wsp["ts"]) - 1
        if nr >= 0 and (tla[nr][1] is None or wsp["ts"] <= tla[nr][1]):
            dopiski = tura if tura_ts >= tla[nr][0] else []
            wsp.update(przebieg_id=(dopiski or [tla[nr][2]])[-1], przebiegi=list(dict.fromkeys([tla[nr][2], *dopiski])))
        elif tura:
            wsp.update(przebieg_id=tura[-1], przebiegi=tura)
        if typ == "asystent":
            out.append(_pozycja(rodzaj="agent", tekst=str(e.get("tekst") or ""), czeka_na_tak=bool(e.get("czeka_na_tak")),
                                **({"oddane": True} if e.get("oddane") else {}), **wsp))
        elif typ == "kroki":
            out.append(_pozycja(rodzaj="kroki", kroki=[
                {"ts": _czas(k.get("czas")) or wsp["ts"], "narzedzie": str(k.get("nazwa") or "?"),
                 "verb": (e_ := slowo(str(k.get("nazwa") or "?")))["verb"],
                 "verb_en": e_["verb_en"], "detail": _intencja(str(k.get("intencja") or ""), utajnij),
                 "czas_ms": None,
                 "blad": False, "podglad": "", "ref": ref_kroku("o", k.get("wpis"), k.get("id")),
                 **({"args": dict(k["args"])} if isinstance(k.get("args"), dict) else {})}
                for k in e.get("kroki") or []], **wsp))
        elif typ == "streszczenie":                  # z liczbą tokenów przed i po (/compact w terminalu albo panelu)
            out.append(_pozycja(rodzaj="kompresja", tekst="Streszczenie wcześniejszej rozmowy",
                                tokeny={"przed": int(e.get("przed") or 0), "po": int(e.get("po") or 0)}, **wsp))
    return out


# ----------------------------------------------------------------------------------------------- szczegóły kroku
# Rozwinięty krok w panelu (`GET /rozmowy/{id}/krok?ref=…`, trasy_rozmow.py): krok osi niesie adres `ref`
# (`o:<wpis asystenta>:<id wywołania>` w sesji omp, `h:<agent>:<rola>:<id wywołania>` u członka Hermesa), trasa
# czyta surowe dane (czytnik_omp.szczegoly albo krok_hermesa z linii członka), a widok_kroku redaguje i przycina.

_ID_WYWOLANIA = r"[A-Za-z0-9_.:|+=-]{1,160}"
_REF = {"o": re.compile(rf"o:([A-Za-z0-9_-]{{1,64}}):({_ID_WYWOLANIA})"),
        "h": re.compile(rf"h:([a-z0-9-]{{1,64}}):([a-z0-9_-]{{1,32}}):({_ID_WYWOLANIA})")}
# limity widoku (linie, bajty UTF-8): zwykły i po „Pokaż więcej” (twardy sufit)
WIDOK_KROKU = {False: {"wynik": (60, 4096), "pole": (60, 4096), "mysl": (40, 4096), "zmiana": (80, 6144)},
               True: {"wynik": (2000, 65536), "pole": (1000, 32768), "mysl": (1000, 32768), "zmiana": (2000, 65536)}}
PRZED_REDAKCJA = 262_144                      # tyle znaków najwyżej idzie do redakcji (więcej i tak nie pokażemy)
UKRYTE_ARGUMENTY = {"i", "intent", "_i"}       # intencja jest w nagłówku kroku
UKRYTE_POSWIADCZENIA = "[ukryte: plik z poświadczeniami]"


def ref_kroku(rodzaj: str, *czesci: Any) -> str | None:
    """Adres kroku na osi; None, gdy brak części albo znaki spoza wzorca (krok bez rozwijania)."""
    if rodzaj not in _REF or any(not c for c in czesci):
        return None
    ref = ":".join([rodzaj, *(str(c) for c in czesci)])
    return ref if _REF[rodzaj].fullmatch(ref) else None


def czytaj_ref(ref: str) -> tuple[str, tuple[str, ...]]:
    """(rodzaj, części) adresu kroku; zły adres = ValueError (trasa: 404)."""
    for rodzaj, wzor in _REF.items():
        m = wzor.fullmatch(str(ref or ""))
        if m:
            return rodzaj, m.groups()
    raise ValueError("zły adres kroku")


def krok_hermesa(linia: Iterable[Mapping], wywolanie: str) -> dict | None:
    """Surowe szczegóły kroku członka Hermesa (kształt czytnik_omp.szczegoly) z jego linii (Czytnik.linia): wiersz
    asystenta z tym `tool_calls[].id` (argumenty; myśl = `reasoning` wiersza i jego tekst) i późniejszy wiersz `tool`
    z tym `tool_call_id` (wynik; JSON z `output` jak u narzędzia terminal = sam output i kod wyjścia)."""
    out: dict | None = None
    for s in linia:
        for m in s.get("wiersze") or []:
            if out is None:
                if m.get("rola") != "assistant":
                    continue
                tc = next((t for t in m.get("tool_calls") or []
                           if isinstance(t, dict) and str(t.get("id") or "") == wywolanie), None)
                if tc is None:
                    continue
                mysl = [str(m.get("mysl") or "").strip(), bez_ciszy(str(m.get("tresc") or "")).strip()]
                out = {"narzedzie": _nazwa_narzedzia(tc), "intencja": "", "argumenty": _args(tc),
                       "mysl": "\n\n".join(x for x in mysl if x), "wynik": None, "blad": False, "zmiana": None,
                       "kod": None, "czas_ms": None, "_ts": float(m.get("ts") or 0)}
            elif m.get("rola") == "tool" and str(m.get("tool_call_id") or "") == wywolanie:
                tresc = str(m.get("tresc") or "")
                out["blad"] = bool(BLAD_NARZEDZIA.match(tresc))
                out["wynik"] = tresc
                if tresc.lstrip().startswith("{"):
                    try:
                        d = json.loads(tresc)
                    except ValueError:
                        d = None
                    if isinstance(d, dict) and isinstance(d.get("output"), str):
                        out["wynik"] = d["output"] + (f"\n{d['error']}" if isinstance(d.get("error"), str) and d["error"] else "")
                        if isinstance(d.get("exit_code"), int):
                            out["kod"] = d["exit_code"]
                ts = float(m.get("ts") or 0)
                if ts >= out["_ts"] > 0:
                    out["czas_ms"] = round((ts - out["_ts"]) * 1000)
                out.pop("_ts")
                return out
    if out is not None:
        out.pop("_ts")
    return out


def _przytnij(tekst: str, linie: int, bajty: int) -> tuple[str, bool]:
    wiersze = tekst.split("\n")
    przyciety = len(wiersze) > linie
    if przyciety:
        tekst = "\n".join(wiersze[:linie])
    b = tekst.encode("utf-8", "surrogatepass")
    if len(b) > bajty:
        tekst, przyciety = b[:bajty].decode("utf-8", "ignore"), True
    return tekst, przyciety


def widok_kroku(surowy: Mapping, *, utajnij: Callable[[str], str], poufny: Callable[[str], bool] | None = None,
                wiecej: bool = False) -> dict:
    """Szczegóły kroku do panelu: argumenty `[{klucz, wartosc}]` (bez intencji; nie-tekst jako JSON), myśl, wynik
    i diff po redakcji (`utajnij`, przed przycięciem: sekret nie zostanie w połowie) i przycięte do WIDOK_KROKU
    (`wiecej` = sufit „Pokaż więcej”). Krok dotykający pliku z poświadczeniami (`poufny` na argumentach albo
    intencji): bez wyniku i diffu, wieloliniowe i długie argumenty (treść zapisu) ukryte, `poufny: true`."""
    lim = WIDOK_KROKU[bool(wiecej)]
    przyciete = False

    def pole(tekst: str, rodzaj: str) -> str:
        nonlocal przyciete
        t, cut = _przytnij(utajnij(tekst[:PRZED_REDAKCJA]), *lim[rodzaj])
        przyciete = przyciete or cut
        return t

    args = [(str(k), v if isinstance(v, str) else json.dumps(v, ensure_ascii=False, indent=2))
            for k, v in (surowy.get("argumenty") or {}).items() if str(k) not in UKRYTE_ARGUMENTY]
    intencja = str(surowy.get("intencja") or "")
    tajny = bool(poufny) and any(poufny(t) for t in [intencja, *(v for _k, v in args)])
    argumenty = [{"klucz": k, "wartosc": UKRYTE_POSWIADCZENIA if tajny and ("\n" in v or len(v) > 200)
                  else pole(v, "pole")} for k, v in args]
    wynik, zmiana, mysl = surowy.get("wynik"), surowy.get("zmiana"), str(surowy.get("mysl") or "")
    return {"narzedzie": str(surowy.get("narzedzie") or "?"), "intencja": utajnij(intencja[:400]),
            "argumenty": argumenty, "mysl": pole(mysl, "mysl") if mysl else "",
            "wynik": None if tajny or wynik is None else pole(str(wynik), "wynik"),
            "zmiana": None if tajny or not zmiana else pole(str(zmiana), "zmiana"),
            "linie": 0 if wynik is None else str(wynik).count("\n") + 1, "gotowy": wynik is not None,
            "blad": bool(surowy.get("blad")), "kod": surowy.get("kod"), "czas_ms": surowy.get("czas_ms"),
            "poufny": tajny, "przyciete": przyciete, "wiecej": bool(wiecej)}


# ----------------------------------------------------------------------------------------------- pamięć członka
# Gotowe pozycje członka (wynik _czlonek razem z inf) w procesie panelu: oś głównej rozmowy liczyła je od nowa przy
# każdym zapytaniu (ok. 180 ms na 17 tys. wierszy), choć nic się nie zmieniło. Wpis pamięci trzyma dane wejściowe,
# z których powstał, i jest ważny tylko dla tych samych danych:
# - linia czytnika: te same obiekty list wierszy (umowa `Czytnik.linie_niezmienne`: lista nie jest zmieniana
#   w miejscu, nowa treść to nowy obiekt), ten sam `sesja_id` i `stan`; puste listy równe co do wartości,
# - przebiegi (z `aktywny`) i wpisy wątku: równe co do wartości (porównanie słowników, bez skrótów),
# - budzenia, etykieta i czytnik: te same obiekty; `import_` i `zrodlo_obcej`: te same wartości.
# `utajnij` nie wchodzi do odcisku, bo _czlonek go nie czyta. `plik` też nie: jego wynik zależy od stanu dysku,
# więc pamięć trzyma same ścieżki (_ODLOZONE), a pliki sprawdza dopiero _gotowa_strona.
PAMIEC_CZLONKOW = 8
_czlonkowie: OrderedDict[tuple, dict] = OrderedDict()
_czlonkowie_blokada = threading.Lock()


def _ta_sama_linia(stara: list[tuple], linia: list[dict]) -> bool:
    if len(stara) != len(linia):
        return False
    for (sid, stan, wiersze), s in zip(stara, linia):
        nowe = s.get("wiersze") or ()
        if sid != s.get("sesja_id") or stan != s.get("stan") or not (wiersze is nowe or not (wiersze or nowe)):
            return False
    return True


def _tylko_dopisek(stara: list[tuple], linia: list[dict]) -> bool:
    # te same sesje, a ostatnia (stan ok) ma stare wiersze (te same obiekty) na początku i nowe na końcu
    if not linia or len(stara) != len(linia) or not _ta_sama_linia(stara[:-1], linia[:-1]):
        return False
    (sid, stan, wiersze), s = stara[-1], linia[-1]
    nowe = s.get("wiersze") or ()
    return (sid == s.get("sesja_id") and stan == s.get("stan") == "ok" and len(nowe) > len(wiersze)
            and all(a is b for a, b in zip(wiersze, nowe)))


def _ogon(jest: dict | None, agent: str, rola: str, linia: list[dict], przebiegi: list[dict],
          wpisy_id: Mapping[str, dict], *, wpisy: list[dict], obiekty: tuple, wartosci: tuple, czytnik,
          nadpisz: Mapping[str, Any] | None = None, **kw) -> tuple[list[dict], dict, dict]:
    """(pozycje, inf, ślad wznowienia): sam ogon, gdy linia różni się od zapamiętanej tylko dopiskiem; inaczej całość."""
    w = jest.get("wznow") if jest is not None else None
    if (w and getattr(czytnik, "wiersze_niezmienne", False) is True
            and all(a is b for a, b in zip(jest["obiekty"], obiekty)) and jest["wartosci"] == wartosci
            and jest["przebiegi"] == przebiegi and jest["wpisy"] == wpisy and _tylko_dopisek(jest["linia"], linia)):
        slad: dict = {}
        try:
            ogon, inf = _czlonek(agent, rola, linia, przebiegi, wpisy_id, czytnik=czytnik, plik=_ODLOZONE, wznow=w,
                                 slad=slad, **kw)
            if nadpisz:
                for p in ogon:
                    p.update(nadpisz)
            return [*jest["pozycje"][:w["out"]], *ogon], inf, slad
        except _BezWznowienia:
            pass
    slad = {}
    pozycje, inf = _czlonek(agent, rola, linia, przebiegi, wpisy_id, czytnik=czytnik, plik=_ODLOZONE, slad=slad, **kw)
    if nadpisz:
        for p in pozycje:
            p.update(nadpisz)
    return pozycje, inf, slad


def _rozwiaz_pliki(pliki: Any, plik: Callable[[str], dict | None] | None) -> list[dict]:
    """Zamienia odłożoną krotkę ścieżek (`_kandydaci`) albo załączników wpisu na listę kart plików."""
    if not isinstance(pliki, tuple):
        return list(pliki)
    if not pliki:
        return []
    if isinstance(pliki[0], str):
        return _z_kandydatow(pliki, plik)
    return [(plik(z.get("path", "")) if plik else None) or dict(z) for z in pliki]


def _wydanie(agent: str, rola: str, linia: list[dict], przebiegi: list[dict], wpisy_id: Mapping[str, dict], *,
             wid: str, wpisy: list[dict], czytnik, nadpisz: Mapping[str, Any] | None = None,
             **kw) -> tuple[list[dict], dict]:
    """Wynik `_czlonek`; dla czytnika z umową `linie_niezmienne` z pamięci procesu, gdy dane wejściowe są te same.
    Pozycje są wspólne z pamięcią i mają odłożone `pliki`: wołający ich nie zmienia, a kopie, podglądy i `plik()`
    robi `_gotowa_strona` tylko dla zwracanej strony."""
    if getattr(czytnik, "linie_niezmienne", False) is not True:      # atrapy i obce czytniki: bez pamięci
        pozycje, inf = _czlonek(agent, rola, linia, przebiegi, wpisy_id, czytnik=czytnik, plik=_ODLOZONE, **kw)
        if nadpisz:
            for p in pozycje:
                p.update(nadpisz)
        return pozycje, inf
    slot = (wid, agent, rola)
    obiekty = (czytnik, kw.get("budzenia"), kw.get("etykieta"))
    wartosci = (kw.get("import_"), kw.get("zrodlo_obcej"))
    with _czlonkowie_blokada:
        jest = _czlonkowie.get(slot)
        if jest is not None:
            _czlonkowie.move_to_end(slot)
    if not (jest is not None and all(a is b for a, b in zip(jest["obiekty"], obiekty))
            and jest["wartosci"] == wartosci and _ta_sama_linia(jest["linia"], linia)
            and jest["przebiegi"] == przebiegi and jest["wpisy"] == wpisy):
        pozycje, inf, slad = _ogon(jest, agent, rola, linia, przebiegi, wpisy_id, wpisy=wpisy, obiekty=obiekty,
                                   wartosci=wartosci, czytnik=czytnik, nadpisz=nadpisz, **kw)
        jest = {"obiekty": obiekty, "wartosci": wartosci, "przebiegi": przebiegi, "wpisy": wpisy,
                "linia": [(s.get("sesja_id"), s.get("stan"), s.get("wiersze") or ()) for s in linia],
                "pozycje": pozycje, "inf": inf, "wznow": slad or None}
        with _czlonkowie_blokada:              # trasy liczą oś w kilku wątkach naraz; wpis po zapisie jest stały
            _czlonkowie[slot] = jest
            _czlonkowie.move_to_end(slot)
            while len(_czlonkowie) > PAMIEC_CZLONKOW:
                _czlonkowie.popitem(last=False)
    return jest["pozycje"], jest["inf"]


def zrodla(db, czytnik, wid: str, *, budzenia=None, etykieta: Callable | None = None,
           utajnij: Callable[[str], str] | None = None,
           omp_os: Callable[[Mapping], Mapping] | None = None, limit_eksportu: int = 0) -> dict:
    """{"zrodla": {klucz: [pozycje]}, "info": {klucz: {...}}, "g": pokolenie}. Klucze: `w` i `<agent>:<rola>`.
    Pozycje członków są wspólne z pamięcią procesu (tylko do odczytu), `pliki` odłożone (patrz `_gotowa_strona`)."""
    watek = db.watek(wid) or {}
    # Jeden dodatkowy wpis pozwala odróżnić pełny plik od obciętego, także w wątku bez odpowiedzi.
    wpisy = db.wpisy(wid, limit=max(10_000, limit_eksportu + 1))
    # wąski odczyt (rozmowy.przebiegi_osi): payload tylko w dopiskach, bo _czlonek czyta z niego samo `prosba` dopisku
    przebiegi = (getattr(db, "przebiegi_osi", None) or db.przebiegi_watku)(wid)
    aktywne = {"kolejka", "wysylanie", "przyjety", "pracuje", "czeka_na_ture", "czeka_na_zgode", "zatrzymywanie",
               "dopisany"}
    for p in przebiegi:
        p["aktywny"] = p["stan"] in aktywne
    wpisy_id = {w["id"]: w for w in wpisy}
    out = {"w": _wpisy(wpisy)}
    info = {"w": {"koniec": len(wpisy), "od_ponownie": None, "skompaktowane": 0}}
    g = 0
    bledy: list[dict] = []
    if watek.get("zaplecze") == "omp":          # rozmówca omp: oś z pliku sesji (czytnik_omp), bez członków Hermesa
        r = db.rozmowca_watku(wid)
        os_ = omp_os(r) if (r and omp_os) else {"blad": "brak czytnika"}
        if os_.get("blad"):
            bledy.append({"agent": (r or {}).get("klucz") or "omp", "blad": str(os_["blad"])})
        else:
            if os_.get("luka"):
                bledy.append({"agent": r["klucz"], "blad": "niepełna sesja"})
            # przebiegi tur bez wiadomości z panelu (przebiegi.tura_tla): `lancuch_id` = `tura:<id>`, źródło `system`
            tury = [(float(p.get("przyjety_at") or p["utworzony_at"]), None if p["aktywny"] else p.get("zakonczony_at"),
                     p["id"]) for p in przebiegi if str(p.get("lancuch_id") or "").startswith("tura:")
                    and p.get("zrodlo") == "system" and not p.get("wpis_id")]
            # dopiski z panelu do trwającej tury: wpis z `dane.dopisane_do` (ten sam związek co celWpisu w 15-os.js)
            dopisane = {p["id"]: cel for p in przebiegi
                        if (cel := ((wpisy_id.get(p.get("wpis_id") or "") or {}).get("dane") or {}).get("dopisane_do"))
                        and cel != p["id"]}
            # Skrzynka sama włącza do tury także wiadomość z kolejki bez `dane.dopisane_do`.
            # `wlaczony` potwierdza włączenie. Nie przypisuj zwykłej wiadomości na podstawie samego czasu.
            aktualne = [p for p in przebiegi if p["stan"] in ("pracuje", "czeka_na_zgode", "zatrzymywanie")]
            if len(aktualne) == 1:
                cel = aktualne[0]
                od = cel.get("przyjety_at") or cel["utworzony_at"]
                for p in przebiegi:
                    if (p["stan"] == "wlaczony" and p.get("agent") == cel.get("agent")
                            and (p.get("zakonczony_at") or p["utworzony_at"]) >= od):
                        dopisane.setdefault(p["id"], cel["id"])
            out["omp"] = pozycje_omp(r, os_, utajnij, tury, dopisane)
            ost = (os_.get("wpisy") or [{}])[-1]
            koniec = max((p["_i"] + 1 for p in out["omp"]), default=0)
            # otwarta grupa kroków na końcu (tura w toku) rośnie w miejscu: `?po=` przynosi ją jeszcze raz
            info["omp"] = {"koniec": koniec, "skompaktowane": 0, "pelny": bool(os_.get("pelny")),
                           "od_ponownie": int(ost["n"]) if ost.get("typ") == "kroki" and isinstance(ost.get("n"), int) else None}
        return {"zrodla": out, "info": info, "g": 0, "bledy": bledy}
    for c in db.czlonkowie(wid):
        sesje = [s["sesja_id"] for s in db.sesje_watku(wid, agent=c["agent"], rola=c["rola"])]
        if not sesje:
            continue
        try:
            linia = czytnik.linia(c["agent"], sesje)
        except (ValueError, RuntimeError, sqlite3.Error, OSError) as exc:
            # Na żywej osi agent spoza listy pozostaje ukryty, ale w pliku trzeba zaznaczyć brak historii.
            if limit_eksportu or not isinstance(exc, ValueError):
                bledy.append({"agent": c["agent"], "blad": type(exc).__name__})
            continue
        klucz = f"{c['agent']}:{c['rola']}"
        pozycje, inf = _wydanie(c["agent"], c["rola"], linia, przebiegi, wpisy_id,
                                import_=watek.get("rodzaj") == "import", budzenia=budzenia,
                                etykieta=etykieta or _etykieta_domyslna, utajnij=utajnij, czytnik=czytnik,
                                zrodlo_obcej="telegram" if watek.get("rozmowca") else None, wid=wid, wpisy=wpisy)
        out[klucz] = pozycje
        info[klucz] = inf
        g += inf["skompaktowane"]
    sesje_l = [s["sesja_id"] for s in db.sesje_watku(wid, agent="jarvo-lekki", rola="rozmowa")]
    if sesje_l:
        try:
            linia_l = czytnik.linia("jarvo-lekki", sesje_l)
        except (ValueError, RuntimeError, sqlite3.Error, OSError) as exc:
            if limit_eksportu or not isinstance(exc, ValueError):
                bledy.append({"agent": "jarvo-lekki", "blad": type(exc).__name__})
            linia_l = None
        if linia_l is not None:
            zbior_l = set(sesje_l)
            przeb_l = [{**p, "agent": "jarvo-lekki"} for p in przebiegi
                       if p["agent"] == "jarvo" and (p.get("rola") or "rozmowa") == "rozmowa"
                       and (p.get("sesja_id") in zbior_l or p.get("sesja_id") is None)]
            pozycje_l, inf_l = _wydanie("jarvo-lekki", "rozmowa", linia_l, przeb_l, wpisy_id,
                                        import_=watek.get("rodzaj") == "import", budzenia=budzenia,
                                        etykieta=etykieta or _etykieta_domyslna, utajnij=utajnij,
                                        czytnik=czytnik, zrodlo_obcej=None, wid=wid, wpisy=wpisy,
                                        nadpisz={"agent": "jarvo", "lekki": True})
            out["jarvo-lekki:rozmowa"] = pozycje_l
            info["jarvo-lekki:rozmowa"] = inf_l
            g += inf_l["skompaktowane"]
    return {"zrodla": out, "info": info, "g": g, "bledy": bledy}


def _scal(zr: Mapping[str, list[dict]]) -> list[tuple[str, dict]]:
    return list(heapq.merge(*[[(k, p) for p in v] for k, v in zr.items()], key=lambda x: x[1]["ts"]))


def _gotowa_strona(strona: list[tuple[str, dict]], plik: Callable[[str], dict | None] | None,
                   utajnij: Callable[[str], str] | None) -> list[dict]:
    """Kopie pozycji wyłącznie dla zwracanej strony: zdejmuje klucze wewnętrzne (`_`), rozwiązuje podglądy wyników
    kroków i sprawdza karty plików (`plik()`) bez mutowania pozycji trzymanych w pamięci członka."""
    out = []
    for _s, p in strona:
        poz = {k: v for k, v in p.items() if not k.startswith("_")}
        kroki = []
        for k in poz.get("kroki") or ():
            kd = dict(k)
            if "_wynik" in kd:
                kd["podglad"] = _podglad(kd.pop("_wynik"), utajnij)
            kroki.append(kd)
        poz["kroki"] = kroki
        poz["pliki"] = _rozwiaz_pliki(poz["pliki"], plik)
        out.append(poz)
    return out


def os_watku(db, czytnik, wid: str, *, przed: str | None = None, po: str | None = None, limit: int = LIMIT,
             trwa: Iterable[int] = (), **kw) -> dict:
    """Strona osi czasu: najnowsza (domyślnie), starsza (`przed`) albo nowsza (`po`). `trwa`: `seq` wpisów, które klient
    zna jako trwające komendy. Wynik komendy zmienia jej wpis zamiast dodać nowy, więc skończone wracają na początku
    strony `po`, choć stoją przed kursorem."""
    limit = max(1, min(int(limit or LIMIT), LIMIT_MAKS))
    k = dekoduj_kursor(przed or po)
    plik = kw.pop("plik", None)
    dane = zrodla(db, czytnik, wid, **kw)
    zr, info, g = dane["zrodla"], dane["info"], dane["g"]
    scalone = _scal(zr)
    pelny = bool(k and k["g"] != g)
    if k and not pelny and przed:
        z = k["z"]
        strona = [x for x in scalone if x[0] in z and x[1]["_i"] < z[x[0]][0]][-limit:]
        nowe = {s: list(v) for s, v in z.items()}
    elif k and not pelny and po:
        z = k["z"]
        strona = [x for x in scalone if x[1]["_i"] >= (z[x[0]][1] if x[0] in z else 0)][:limit]
        nowe = {s: list(v) for s, v in z.items()}
        znane = set(trwa)
        skonczone = [("w", p) for p in zr.get("w", ()) if (p.get("wpis") or {}).get("seq") in znane
                     and not (p["wpis"].get("dane") or {}).get("trwa") and p["_i"] < z.get("w", [0, 0])[1]] if znane else []
    else:
        strona = scalone[-limit:]
        nowe = {s: [inf["koniec"], inf["koniec"]] for s, inf in info.items()}
    if not (k and not pelny and po):
        skonczone = []
    for s, p in strona:
        a, b = nowe.get(s, [p["_i"], p["_i"] + 1])
        nowe[s] = [min(a, p["_i"]), max(b, p["_i"] + 1)]
    for s, inf in info.items():                  # tura w toku i otwarta grupa kroków przyjdą jeszcze raz
        if inf.get("od_ponownie") is not None and s in nowe:
            nowe[s][1] = max(nowe[s][0], min(nowe[s][1], inf["od_ponownie"]))
    ma_starsze = any(p["_i"] < nowe.get(s, [0, 0])[0] for s, p in scalone)
    kursor = koduj_kursor(g, nowe)
    wynik = {"pozycje": _gotowa_strona(skonczone + strona, plik, kw.get("utajnij")),
             "przed": kursor if ma_starsze else None, "po": kursor}
    if pelny:
        wynik["pelny"] = True
    if dane["bledy"]:                            # członek nieczytelny (schemat Hermesa): UI pokazuje żółtą linię
        wynik["niedostepni"] = sorted({b["agent"] for b in dane["bledy"]})
    return wynik


def ponowienia_strony(db, wid: str, strona: dict, widok: Callable[[Mapping], dict]) -> dict:
    """Dopisuje do strony osi powody przerwania i prawo do „Ponów” z bazy panelu. Hermes zapisuje w sesji tylko ogólne
    `failed_turn` (a po restarcie bramy i w sesji omp nawet tego nie ma), więc zatrzymana tura po następnej wiadomości
    i odświeżeniu wyglądała na „Odpowiedź się urwała” albo znikała.
    - błąd tury, którą ponowiono, wypada; zatrzymana dostaje `zatrzymany` (widok przebiegu), urwana `stan`, `blad`
      i `mozna_ponowic`,
    - `zatrzymane`: takie tury z tej strony (po wpisie właściciela albo fragmencie odpowiedzi) bez wiersza błędu,
    - `ponowione` i `do_ponowienia`: bieżący stan całego wątku, bo przyrost nie powtarza starych pozycji."""
    ponowione, mozna = db.ponowione(wid), db.do_ponowienia(wid)
    pozycje = [x for x in strona["pozycje"] if x["rodzaj"] != "blad_tury" or x.get("przebieg_id") not in ponowione]
    wpisy = [x["id"] for x in pozycje if x["rodzaj"] == "wlasciciel"]
    tury = {pid for x in pozycje if x["rodzaj"] in ("blad_tury", "agent")
            for pid in (x.get("przebiegi") or [x.get("przebieg_id")]) if pid}
    bledy = {x["przebieg_id"]: x for x in pozycje if x["rodzaj"] == "blad_tury" and x.get("przebieg_id")}
    bez_bledu = []
    for p in db.urwane_tury(wid, wpisy, sorted(tury)) if wpisy or tury else ():
        kod = (p.get("blad") or {}).get("kod") or ""
        if p["stan"] != "zatrzymane" and kod not in ("", "przerwana_restartem"):
            continue
        x = bledy.get(p["id"])
        if x is None:
            bez_bledu.append(widok(p))
        elif p["stan"] == "zatrzymane":
            x["zatrzymany"] = widok(p)
        else:
            x.update(stan=p["stan"], mozna_ponowic=p["id"] in mozna, utworzony_at=p["utworzony_at"],
                     **({"blad": p["blad"]} if kod else {}))
    strona.update(pozycje=pozycje, ponowione=sorted(pid for pid, koniec in ponowione.items() if koniec),
                  do_ponowienia=sorted(mozna))
    if bez_bledu:
        strona["zatrzymane"] = bez_bledu
    return strona


def pozycje_eksportu(db, czytnik, wid: str, *, limit: int, stan: dict | None = None, **kw) -> list[dict]:
    """Ostatnie `limit` pozycji od najstarszej z jednego odczytu historii. `stan`: ostrzeżenia do nagłówka pliku."""
    plik = kw.pop("plik", None)
    limit = max(1, int(limit))
    dane = zrodla(db, czytnik, wid, limit_eksportu=limit, **kw)
    strona = _scal(dane["zrodla"])
    if stan is not None:
        stan.update(ucieto=len(strona) > limit,
                    luka=bool(dane["bledy"]) or any(p["rodzaj"] == "luka" for _, p in strona))
    if len(strona) > limit:
        del strona[:-limit]
    return _gotowa_strona(strona, plik, kw.get("utajnij"))


def pozycje_kontekstu(db, czytnik, wid: str, **kw) -> list[dict]:
    """Pozycje osi w kształcie wejścia kontekst.blok (wpisy właściciela i systemu, odpowiedzi agentów, budzenia)."""
    out = []
    kw.pop("plik", None)             # kontekst czyta same wpisy i teksty, kart plików nie liczy
    for _s, p in _scal(zrodla(db, czytnik, wid, **kw)["zrodla"]):
        r = p["rodzaj"]
        if r == "wlasciciel" and p.get("wpis"):
            w = p["wpis"]
            # Adresat zna dopisek ze swojej sesji. Pozostałym przekazuje go kontekst.przegapione.
            out.append({"ts": p["ts"], "rodzaj": "wlasciciel", "adresaci": w.get("adresaci") or [],
                        "tekst": w.get("tresc") or w.get("tekst") or "",
                        "pliki": [z.get("path") for z in w.get("zalaczniki") or [] if z.get("path")],
                        "obrazy": [o.get("path") for o in w.get("obrazy") or [] if o.get("path")], "wpis_id": w["id"]})
        elif r == "system" and p.get("wpis"):
            if (p["wpis"].get("dane") or {}).get("typ") in ("dolaczyl", "kompresja", "komenda", "tryb_zmiana", "tryb_flota"):
                continue
            out.append({"ts": p["ts"], "rodzaj": "system", "tekst": p.get("tekst") or ""})
        elif r == "rutyna" and p.get("wpis"):     # raport spoza sesji agenta: agent go nie zna, więc linia systemu
            d = p["wpis"].get("dane") or {}
            out.append({"ts": p["ts"], "rodzaj": "system", "tekst": f"raport rutyny „{d.get('nazwa') or ''}”: "
                        f"{p.get('tekst') or ''}", "pliki": [d["plik"]] if d.get("plik") else []})
        elif r == "agent":
            out.append({"ts": p["ts"], "rodzaj": "agent", "agent": p["agent"], "rola": p.get("rola") or "rozmowa",
                        "tekst": p.get("tekst") or "", "lekki": bool(p.get("lekki"))})
        elif r == "budzenie":
            b = p.get("budzenie") or {}
            out.append({"ts": p["ts"], "rodzaj": "budzenie",
                        "karta": {"task_id": b.get("task_id"), "tytul": b.get("tytul"), "agent": b.get("wykonawca"),
                                  "status_pl": b.get("status_pl")}})
    return out


def ostatnia_praca(pozycje: Iterable[Mapping], koordynator: str) -> dict | None:
    """Ostatnia odpowiedź agenta innego niż koordynator (nagłówek bloku koordynatora): {agent, tryb, ts}."""
    for p in reversed(list(pozycje)):
        if p.get("rodzaj") == "agent" and p.get("agent") and p.get("agent") != koordynator:
            return {"agent": p["agent"], "tryb": p.get("tryb") or "bezposrednio", "ts": p["ts"]}
    return None
