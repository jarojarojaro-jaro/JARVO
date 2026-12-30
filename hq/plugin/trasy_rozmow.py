"""Trasy rozmów aplikacji Jarvo (docs/HQ.md „Rozmowy”, montowane pod /api/plugins/jarvo-hq/ na routerze wtyczki,
więc każda trasa zapisu dostaje ochronę CSRF z `ochrona.Trasa`).

- Wątki: `GET/POST /rozmowy`, `GET/PATCH/DELETE /rozmowy/{id}`, `POST /rozmowy/{id}/przywroc`, `/przeczytane`.
- Oś czasu: `GET /rozmowy/{id}/os` (scalanie wpisów aplikacji z sesjami członków w state.db, kursor nieprzezroczysty).
- Szczegóły kroku: `GET /rozmowy/{id}/krok?ref=<adres kroku z osi>&wiecej=0|1` (argumenty, myśl, wynik; tylko to, co
  już jest w zapisie sesji: omp z offsetów czytnika, Hermes z linii członka wątku; `ochrona.utajnij_krok`, krok przy
  pliku z poświadczeniami bez wyniku, przycięte jak `scalanie.WIDOK_KROKU`); obcy adres albo krok spoza wątku = 404.
- Eksport: `GET /rozmowy/{id}/eksport` (cała oś jako plik Markdown, przez `ochrona.utajnij`), `GET /eksport/rozmowy`
  (Ustawienia › Eksport: wybrani rozmówcy, agenci i pozostałe rozmowy; jedna = plik .md, więcej = ZIP z pliku
  tymczasowego, plik .md na rozmowę); agenci: `GET /agenci`.
- Podagenci w tle: `GET /rozmowy/{id}/podagenci` (delegacje `deleg_…` z kroków przebiegów wątku z ostatnich 24 h ze
  stanem zadań z manifestów `profiles/<agent>/cache/delegation/live/<id>/`), `GET /rozmowy/{id}/podagenci/{deleg}/{nr}`
  (ostatnie 40 linii `task-<nr>.log` przez `ochrona.utajnij`; delegacja spoza wątku albo plik poza jej katalogiem = 404).
- Wysyłka: `POST /rozmowy/{id}/wiadomosci` (wzmianki, załączniki przez `safe_path`, obrazy sprawdzane po magicznych
  bajtach i limit 7 000 000 bajtów zakodowanych data URL → 413 `za_duze` zanim cokolwiek pójdzie do bramy). Tekst
  będący komendą `/…` (także po wzmiance) = 409 `komenda`: brama nie wykonuje komend, robi to `POST /komendy`
  (komendy.py), więc komenda nigdy nie trafia do modelu jako tekst. `tryb_kolejki: "dopisz"` (panel wysyła tak
  zawsze: Enter w trakcie pracy jak w terminalu): adresat, który pracuje, dostaje wiadomość od razu jako dopisek do
  trwającej tury (`Rejestr.do_dopisania`, Hermes `dopisz`, omp `dopisz_omp`, także z obrazami jako liniami 📎); gdy
  się nie da, wiadomość czeka w kolejce, a odpowiedź niesie `dopisz_niemozliwe:<powód>` (`zgoda`, `zatrzymywanie`,
  `wysylanie`, `terminal`, `odmowa`). Domyślne `czekaj` (inni klienci API) = kolejka jak dotąd.
- Zwykła rozmowa: `POST /rozmowy {czat: true}` zakłada wątek `czat`; jego wiadomość bez wiodącej wzmianki i bez
  `adresaci` idzie do koordynatora jako tura zwykłej rozmowy (`zlec(czat=True)`, wpis `dane.czat`), bez nadzoru;
  wzmianka albo wybór w kompozytorze wołają agenta jak w każdym wątku.
- Rozmowa próbna (proba.py): `POST /rozmowy {proba: true}` zakłada wątek `wp_…`; `DELETE` kasuje go od razu, bez
  kosza, z sesjami, kartami i plikami, które z niej powstały. Gdy coś zostało, wraca 503 `slady`, a rozmowa zostaje na
  liście: usunięcie można powtórzyć, a pisać w niej już nie (409 `usuwanie`).
- Przebiegi: `GET /przebiegi/{id}`, `POST …/stop` (i `…/zatrzymaj`), `…/anuluj`, `…/wyslij` (i `…/wyslij-teraz`),
  `…/zgoda`, `…/dopisz`, `…/ponow`.
- Strumień: `GET /strumien` (SSE, jeden na przeglądarkę), `POST /strumien/{klient}/subskrypcje`.
Treści JSON parsują modele pydantic (`model_validate_json`), a każdy błąd ma kształt
`{"blad": {"kod", "komunikat", "komunikat_en"}}`. Zapisy idą przez wątek silnika (`Silnik.wykonaj`), odczyty listy
i osi przez `asyncio.to_thread` (krótkie połączenia tylko do odczytu).

- **Odczyty tylko z tej strony**: GET tras rozmów, przebiegów i strumienia z `Sec-Fetch-Site` innym niż
  `same-origin`/`none` = 403 `csrf` (strony agentów na innych portach localhost to dla przeglądarki ta sama witryna
  i niosą ciasteczko; bez tego mogłyby trzymać strumienie i zajmować połączenia przeglądarki).
- **Tempo**: 10 wysyłek (wiadomość albo dopisz) na 10 s na ciasteczko logowania, sprawdzane PRZED czytaniem treści
  (pełne okno = 429 `za_szybko` z `ponow_za_s` bez buforowania 7,6 MB; także dla powtórki, bo klucz jest w treści).
  Sprawdzenie od razu rezerwuje miejsce w oknie (równoległe żądania nie przejdą wszystkie), a trasa oddaje je, gdy
  nie powstał nowy wpis (powtórka z tym samym `klucz`, odrzucona wysyłka, błąd); nowe wątki osobno, 30 na minutę.
- **Ten sam `klucz`**: wiadomość i dopisz z kluczem, który jest w drodze albo już zapisany, dostają tę samą odpowiedź
  bez drugiego steera i drugiej wysyłki (rezerwacja klucza na pętli silnika przed pierwszym `await`, osobno dla
  wiadomości i dopisz; „Dopisz” wiadomości z kolejki zapisuje klucz w przebiegu). Klucz innej wiadomości w dopisz =
  409 `klucz_zajety`. Dopisz do pracy w wątku w koszu = 409 `w_koszu`. `POST /rozmowy` z wiadomością: ten sam
  `wiadomosc.klucz` = ten sam wątek (klucz pierwszego wpisu, `jednorazowo` dla żądań naraz), a nieudana pierwsza
  wysyłka usuwa właśnie założony wątek (bez pustych wątków po ponowieniach).
- **Kosz w trakcie wysyłki**: wątek czytany na nowo na pętli silnika przed zapisem obrazów, przed steerem i przed
  wpisem (DELETE mógł przyjść w trakcie sprawdzania w wątku roboczym): kosz = 409 `w_koszu`, usunięty = 404 `brak`,
  bez wpisu, przebiegu i plików obrazów.
- **Walidacja wysyłki** (obrazy, załączniki, adresaci) w wątku roboczym (`asyncio.to_thread`), nie na pętli serwera.
- **Snapshoty**: `seq` w `GET /rozmowy/{id}` brany PRZED odczytem (zdarzenie w trakcie odczytu przyjdzie jeszcze raz,
  zamiast zginąć).
Testy: tests/test_silnik_rozmow.py, tests/test_trasy_rozmow.py.
"""

from __future__ import annotations

import asyncio
import base64
import binascii
import contextlib
import functools
import hashlib
import json
import os
import time
import re
import sqlite3
import sys
import tempfile
import threading
import unicodedata
import weakref
import zipfile
from collections import Counter, deque
from pathlib import Path
from types import SimpleNamespace
from typing import Any, Callable, Literal

from fastapi import Request
from fastapi.responses import JSONResponse, Response, StreamingResponse
from pydantic import BaseModel, ConfigDict, Field, ValidationError

TEKST_MAKS = 400_000     # 12.12: właściciel wkleja długie prompty (test prefillu 50 tys. tokenów = 131 tys. znaków)
DOPISZ_MAKS = 4_000
OBRAZY_MAKS = 4
ZALACZNIKI_MAKS = 8
OBRAZY_BAJTY = 7_000_000           # suma zakodowanych data URL (≈ 5,2 MB obrazów); brama przyjmuje ≤ 10 000 000 bajtów
CIALO_WYSYLKI_MAKS = 7_600_000     # całe żądanie wysyłki (obrazy + tekst + JSON); więcej = 413 za_duze bez parsowania
CIALO_MAKS = 64_000                # inne trasy JSON
TEMPO = (10, 10.0)                 # 10 wysyłek na 10 s na sesję logowania (ciasteczko)
TEMPO_WATKOW = (30, 60.0)          # nowe wątki: 30 na minutę
ODCZYT_ZRODLA = ("same-origin", "none")
KLUCZ_WZOR = r"^[A-Za-z0-9_-]{1,64}$"
DLUGA_WKLEJKA = 5_000              # od tylu znaków porównanie z historią ustępuje innym rozmowom co 0,5 ms


class _Ustepuj:
    """Na czas długiego liczenia Python częściej oddaje procesor innym wątkom. Krótka wiadomość w innej rozmowie
    przechodzi przez kilkadziesiąt zmian wątku i przy domyślnych 5 ms na każdą czekałaby ponad pół sekundy."""

    def __init__(self):
        self.zamek, self.ile, self.przedtem = threading.Lock(), 0, 0.0

    def __enter__(self):
        with self.zamek:
            if not self.ile:
                self.przedtem = sys.getswitchinterval()
                sys.setswitchinterval(0.0005)
            self.ile += 1

    def __exit__(self, *_exc):
        with self.zamek:
            self.ile -= 1
            if not self.ile:
                sys.setswitchinterval(self.przedtem)


USTEPUJ = _Ustepuj()


def zgoda_karty():
    """Moduł `komputer/zgoda_karty.py` (zgoda właściciela na płatność): w instalacji leży obok wtyczki, w repo
    w katalogu `komputer/`."""
    import importlib.util
    import sys
    nazwa = "jarvo_zgoda_karty"
    zk = sys.modules.get(nazwa)
    if zk is None:
        tu = Path(__file__).resolve().parent
        plik = next(p for p in (tu / "zgoda_karty.py", tu.parent.parent / "komputer" / "zgoda_karty.py") if p.is_file())
        spec = importlib.util.spec_from_file_location(nazwa, plik)
        zk = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(zk)
        sys.modules[nazwa] = zk
    return zk


# ----------------------------------------------------------------------------------------------- modele treści

def _tekst_zgody(zgoda: dict) -> str:
    return f"Zgoda na płatność kliknięta w panelu: {zgoda['kwota']}, {zgoda['odbiorca']}."


def _slad_klikniecia(zrodlo: str, adresat: str, kwota: str, odbiorca: str) -> str:
    dane = json.dumps([zrodlo, adresat, kwota, odbiorca]).encode()
    return "klik_platnosci:" + hashlib.sha256(dane).hexdigest()


def odzyskaj_zgody(sil) -> None:
    """Panel padł między zapisem zgody i zatwierdzeniem wiadomości. Zgoda idzie do agenta albo od razu przepada:
    ważna, o której agent nie wie, czekałaby w rejestrze na Komputer."""
    db = sil.db
    try:
        zk = zgoda_karty()
        zgody = zk.zgody_do_przekazania(sil.home)
    except (OSError, ValueError) as exc:
        sil.log(f"jarvo-hq: nie można odczytać zgód płatności: {type(exc).__name__}")
        return
    for z in zgody:
        wid = z["zrodlo"].partition(":")[0]
        slad = _slad_klikniecia(z["zrodlo"], z["adresat"], z["kwota"], z["odbiorca"])
        koniec = db.meta(slad)
        if not koniec or db.wpis_po_kluczu(wid, z["id"]):
            continue
        q = _odtworz_przekazanie(sil, zk, z, wid, slad, koniec)
        if q is not None:
            sil.log(f"jarvo-hq: odzyskano przekazanie zgody {q['id']}")
            continue
        try:
            zk.wycofaj_zgode_platnosci(sil.home, z["id"])
        except (OSError, ValueError) as exc:
            sil.log(f"jarvo-hq: nie wycofano zgody, której agent nie dostał: {type(exc).__name__}")
            continue
        db.usun_meta(slad)
        sil.log("jarvo-hq: wycofano zgodę na płatność, której agent nie dostał: rozmowa się zmieniła")


def _odtworz_przekazanie(sil, zk, z: dict, wid: str, slad: str, koniec: str) -> dict | None:
    """Przebieg z brakującą wiadomością; None, gdy rozmowa, jej adresat albo decyzja zmieniły się od kliknięcia."""
    db = sil.db
    w = db.watek(wid)
    if not w or w.get("usuniety_at") or w.get("usuwanie") or w.get("archiwum"):
        return None
    agent = w.get("koordynator") or "jarvo"
    if w.get("rozmowca"):
        r = db.rozmowca(w["rozmowca"])
        if not r or r.get("usuniety_at"):
            return None
        agent = r["cel"] if r["zaplecze"] == "hermes" else r["klucz"]
    if agent != z["adresat"]:
        return None
    tekst = _tekst_zgody(z)
    with db.zapis_wysylki():
        # Decyzja mogła zostać cofnięta lub użyta od czasu odczytu listy przy starcie.
        if zk.zgoda_platnosci(sil.home, z["odbiorca"]) != z or db.koniec_watku(wid) != koniec:
            return None
        wpis = db.dodaj_wpis(wid, rodzaj="wlasciciel", tekst=tekst, tresc=tekst, adresaci=[agent],
                             klucz=z["id"], at=z["utworzona"])
        db.usun_meta(slad)
        if w.get("zaplecze") != "omp":
            db.zapewnij_czlonka(wid, agent)
        q = sil.rejestr.zlec(watek_id=wid, wpis_id=wpis["id"], agent=agent, prosba=tekst,
                             lancuch_id=wpis["id"], czat=bool(w.get("czat")), po_zapisie=[])
        db.aktywnosc(wid, at=wpis["utworzony_at"], podglad=f"Ty: {tekst}")
    return q


class _Model(BaseModel):
    model_config = ConfigDict(extra="ignore")


class Obraz(_Model):
    nazwa: str = Field("", max_length=200)
    dane: str


class WyslijBody(_Model):
    tekst: str = Field("", max_length=TEKST_MAKS)
    klucz: str = Field(..., pattern=KLUCZ_WZOR)
    zalaczniki: list[str] = Field(default_factory=list, max_length=ZALACZNIKI_MAKS)
    obrazy: list[Obraz] = Field(default_factory=list)
    adresaci: list[str] | None = Field(None, max_length=12)
    tryb_kolejki: Literal["czekaj", "dopisz"] = "czekaj"
    odpowiedz_na: str | None = None


class ModelStartuBody(_Model):
    model: str = Field(..., min_length=1, max_length=200)
    provider: str = Field("", max_length=80)


class NowyWatekBody(_Model):
    tytul: str = Field("", max_length=120)
    koordynator: str = Field("jarvo", max_length=64)
    czat: bool = False                  # zwykła rozmowa: wiadomość bez wzmianki do modelu, bez roli koordynatora
    proba: bool = False                 # rozmowa próbna: nic z niej nie zostaje w pamięci, usunięcie zabiera wszystko
    model: ModelStartuBody | None = None   # model wybrany na starcie: model rozmowy koordynatora od pierwszej tury
    wysilek: str = Field("", max_length=16)
    wiadomosc: WyslijBody | None = None


class ZmianaWatkuBody(_Model):
    tytul: str | None = Field(None, min_length=1, max_length=120)
    przypiety: bool | None = None
    archiwum: bool | None = None
    praca: Literal["zatrzymaj", "zostaw"] | None = None


ROZMOWCA_RE = re.compile(r"^[fs]:[A-Za-z0-9][A-Za-z0-9_-]{0,63}$")


class ZmianaRozmowcyBody(_Model):
    kolejnosc: int | None = Field(None, ge=0, le=999)


class PrzeczytaneBody(_Model):
    do_at: float = Field(..., ge=0, allow_inf_nan=False)


class _Decyzja(_Model):
    model_config = ConfigDict(extra="forbid")


class ZgodaBody(_Decyzja):
    wybor: str = Field(..., min_length=1, max_length=40)
    request_id: str = Field(..., min_length=1, max_length=200)


class ZgodaPlatnosciBody(_Decyzja):
    pozycja: str = Field(..., min_length=1, max_length=512)
    kwota: str = Field(..., min_length=1, max_length=120)   # jak PROSBA_PLATNOSCI w komputer/zgoda_karty.py
    odbiorca: str = Field(..., min_length=4, max_length=253)


class DopiszBody(_Model):
    tekst: str = Field("", max_length=DOPISZ_MAKS)      # pusty: „Wyślij teraz do trwającej pracy” wiadomości z kolejki
    klucz: str | None = Field(None, pattern=KLUCZ_WZOR)


class SubskrypcjeBody(_Model):
    watki: list[str] = Field(default_factory=list, max_length=200)
    panele: list[dict] = Field(default_factory=list, max_length=50)
    sesje: list[dict] = Field(default_factory=list, max_length=50)


# ----------------------------------------------------------------------------------------------- błędy

class BladTrasy(Exception):
    def __init__(self, status: int, kod: str, komunikat: str, komunikat_en: str = "", **dane):
        super().__init__(kod)
        self.status, self.kod, self.komunikat, self.komunikat_en, self.dane = status, kod, komunikat, komunikat_en, dane


def blad(status: int, kod: str, komunikat: str, komunikat_en: str = "", **dane) -> JSONResponse:
    return JSONResponse({"blad": {"kod": kod, "komunikat": komunikat, "komunikat_en": komunikat_en, **dane}},
                        status_code=status)


def usuwana_proba() -> BladTrasy:
    return BladTrasy(409, "usuwanie", "Ta rozmowa próbna jest usuwana. Usuń ją jeszcze raz albo załóż nową.",
                     "This trial conversation is being deleted. Delete it again or start a new one.")


SILNIK = ("Silnik rozmów nie działa: odśwież stronę albo zajrzyj do Ustawienia › Stan.",
          "The conversation engine is not running: reload the page or check Settings › Status.")


async def czytaj_cialo(request: Request, model: type[_Model], *, maks: int = CIALO_MAKS) -> _Model:
    """Treść JSON → model pydantic; za duża = 413 `za_duze`, zła = 422 `zle_dane` (w formacie błędów aplikacji)."""
    typ = request.headers.get("content-type", "").split(";")[0].strip().lower()
    if typ != "application/json":
        raise BladTrasy(415, "zly_typ", "Treść musi być w JSON.", "The body must be JSON.")
    try:
        dlugosc = int(request.headers.get("content-length") or 0)
    except ValueError:
        dlugosc = 0
    za_duze = BladTrasy(413, "za_duze", "Za duża wiadomość: wyślij mniejsze albo mniej obrazów.",
                        "The message is too large: send smaller or fewer images.")
    if dlugosc > maks:
        raise za_duze
    dane = bytearray()
    async for kawalek in request.stream():
        dane += kawalek
        if len(dane) > maks:
            raise za_duze
    try:
        if issubclass(model, _Decyzja):
            # Parser domyślnie bierze ostatnią wartość powtórzonego pola, także przy sprzecznych decyzjach.
            try:
                decyzja = json.loads(dane.decode("utf-8"), object_pairs_hook=zgoda_karty().jednoznaczny_obiekt)
            except (ValueError, RecursionError):
                raise BladTrasy(422, "zle_dane", "Nie można jednoznacznie odczytać decyzji.",
                                "Cannot read an unambiguous decision.") from None
            return model.model_validate(decyzja)
        return model.model_validate_json(bytes(dane) or b"{}")
    except ValidationError as e:
        pierwszy = (e.errors() or [{}])[0]
        pole = "" if pierwszy.get("type") == "extra_forbidden" else ".".join(str(x) for x in pierwszy.get("loc") or ())
        raise BladTrasy(422, "zle_dane", f"Niepoprawne dane ({pole or 'treść'}).", f"Invalid data ({pole or 'body'}).",
                        pole=pole) from None


# ----------------------------------------------------------------------------------------------- eksport

EKSPORT_STRON = 100                # najwyżej 100 stron osi po 200 pozycji (20 000 pozycji)
EKSPORT_KAWALEK = 64 * 1024        # ZIP wielu rozmów idzie do przeglądarki z pliku tymczasowego po tyle bajtów
_ETYKIETY_EKSPORTU = {"system": "", "kompresja": "", "luka": "", "dostawa": "Wynik w tle: ", "budzenie": "Powrót z pracą: ",
                      "dopisano": "Dopisane do trwającej pracy: ", "obca": "Wiadomość spoza aplikacji: ",
                      "blad_tury": "Tura się nie udała: ", "przekazanie": "Przekazanie: "}
_ETYKIETY_EKSPORTU_EN = {"dostawa": "Background result: ", "budzenie": "Resuming work: ",
                         "dopisano": "Added during the run: ", "obca": "Message from outside the app: ",
                         "blad_tury": "Turn failed: ", "przekazanie": "Handoff: "}


def nazwa_pliku_eksportu(tytul: str, *, en: bool = False) -> str:
    """„Strona dla piekarni Złoty Kłos” → „rozmowa-strona-dla-piekarni-zloty-klos.md” (ASCII, do 60 znaków: czytelna
    i bezpieczna na Windows, bez znaków zakazanych i nazw zastrzeżonych, bo zawsze z przedrostkiem „rozmowa”)."""
    s = unicodedata.normalize("NFKD", (tytul or "").replace("ł", "l").replace("Ł", "L"))
    s = "".join(c for c in s if not unicodedata.combining(c)).encode("ascii", "ignore").decode().lower()
    s = "-".join("".join(c if c.isalnum() else " " for c in s).split())[:60].strip("-")
    prefiks = "conversation" if en else "rozmowa"
    return f"{prefiks}-{s}.md" if s else f"{prefiks}.md"


def nazwy_plikow_eksportu(tytuly: list[str], *, en: bool = False) -> list[str]:
    """Nazwy plików archiwum, każda raz (Windows nie odróżnia wielkości liter, a nazwy i tak są małymi): powtórka
    dostaje „-2”, „-3”…"""
    zajete: set[str] = set()
    out = []
    for t in tytuly:
        baza = nazwa_pliku_eksportu(t, en=en)[:-3]
        nazwa, i = f"{baza}.md", 2
        while nazwa in zajete:
            nazwa, i = f"{baza}-{i}.md", i + 1
        zajete.add(nazwa)
        out.append(nazwa)
    return out


def watki_eksportu(db, *, rozmowcy: set[str], agenci: set[str], pozostale: bool) -> list[dict]:
    """Wątki wybrane do eksportu (Ustawienia › Eksport), każdy raz: stałe wątki wybranych rozmówców (klucze
    `rozmowcy`), potem zwykłe wątki (z Archiwum, bez kosza i wątków próbnych): z którymś z `agenci` wśród członków,
    a przy `pozostale` wszystkie. Kolejność: rozmówcy jak w pasku, wątki od najnowszej aktywności."""
    out, byly = [], set()
    for r in db.rozmowcy():
        w = db.watek(r["watek_id"]) if r["klucz"] in rozmowcy and r.get("watek_id") else None
        if w and not w.get("usuniety_at") and w["id"] not in byly:
            byly.add(w["id"])
            out.append(w)
    if not (agenci or pozostale):
        return out
    for filtr in ("rozmowy", "archiwum"):
        przed = None
        while True:
            strona, przed = db.lista(filtr=filtr, limit=50, przed=przed)
            for w in strona:
                if w.get("rozmowca") or w["id"] in byly or not (pozostale or agenci & set(w.get("czlonkowie") or ())):
                    continue
                byly.add(w["id"])
                out.append(w)
            if not przed:
                break
    return out


def eksport_md(tytul: str, pozycje: list[dict], nazwy: dict[str, str], *, teraz: float,
               utajnij: Callable[[str], str] = lambda t: t, czat: bool = False, en: bool = False,
               luka: bool = False, ucieto: bool = False) -> str:
    """Oś czasu wątku jako Markdown: teksty właściciela i agentów, pliki (ścieżki), kroki w jednej linii, notatki
    systemowe kursywą. Całość przez `utajnij` (sekrety z treści i podglądów nie wychodzą w pliku). `czat`: zwykła
    rozmowa (dopisek w nagłówku)."""
    def kiedy(ts: float) -> str:
        return time.strftime("%Y-%m-%d %H:%M", time.localtime(float(ts or 0)))

    etykiety = _ETYKIETY_EKSPORTU_EN if en else _ETYKIETY_EKSPORTU
    czat_nazwa = "Regular chat" if en else "Zwykła rozmowa"
    naglowek = "Jarvo conversation export" if en else "Eksport rozmowy z Jarva"
    if czat:
        naglowek += " · " + czat_nazwa.lower()
    tytul = " ".join(tytul.split()) if tytul else ""
    linie = ["# " + (tytul or ("Conversation" if en else "Rozmowa")), "", f"{naglowek} · {kiedy(teraz)}", ""]
    if luka:
        linie += ["**Incomplete export: part of the conversation history is unavailable.**" if en else
                  "**Niepełny eksport: część historii rozmowy jest niedostępna.**", ""]
    if ucieto:
        linie += [f"**Export limit reached. Only the last {len(pozycje)} entries are included.**" if en else
                  f"**Osiągnięto limit pozycji: {len(pozycje)}. Pominięto starszą część rozmowy.**", ""]
    for p in pozycje:
        rodzaj, tekst = p.get("rodzaj"), (p.get("tekst") or "").strip()
        if rodzaj in ("wlasciciel", "agent", "rutyna"):
            if rodzaj == "wlasciciel":
                kto = "You" if en else "Ty"
            elif p.get("czat"):
                kto = czat_nazwa
            else:
                kto = nazwy.get(p.get("agent") or "", p.get("agent") or "Agent")
            tryb = ""
            if rodzaj == "rutyna":
                tryb = " · " + ((p.get("rutyna") or {}).get("nazwa") or ("routine" if en else "rutyna"))
            elif p.get("tryb") == "bezposrednio":
                tryb = " · direct" if en else " · bezpośrednio"
            linie += ["---", "", f"**{kto}** · {kiedy(p.get('ts'))}{tryb}", ""]
            if tekst:
                linie += [tekst, ""]
            if rodzaj == "wlasciciel":
                linie += [f"📎 {f.get('path')}" for f in p.get("pliki") or [] if f.get("path")]
                if p.get("pliki"):
                    linie.append("")
        elif rodzaj == "kroki":
            kroki = p.get("kroki") or []
            if kroki:
                reszta = ""
                if len(kroki) > 12:
                    reszta = f" and {len(kroki) - 12} more" if en else f" i {len(kroki) - 12} więcej"
                opisy = ((k.get("verb_en") if en else None) or k.get("verb") or k.get("narzedzie") for k in kroki[:12])
                linie += [("_Steps: " if en else "_Kroki: ") + " · ".join(x for x in opisy if x) + reszta + "_", ""]
        elif tekst:
            linie += [f"_{etykiety.get(rodzaj, '')}{' '.join(tekst.split())[:2000]}_", ""]
    return utajnij("\n".join(linie).rstrip() + "\n")


# ----------------------------------------------------------------------------------------------- trasy

def dolacz(router, *, m: SimpleNamespace, silnik: Callable[[], Any], hub, agenci, inbox: Path | str,
           log: Callable[[str], None] | None = None, zegar: Callable[[], float] = time.time) -> list[str]:
    """Rejestruje trasy rozmów na routerze wtyczki. `m`: moduły wtyczki (hq_core, ochrona, rozmowy, przebiegi,
    scalanie, budzenia, kontekst, wzmianki, silnik). Zwraca listę ścieżek (dla testów)."""
    log = log or (lambda _m: None)
    core, ochrona, przebiegi = m.hq_core, m.ochrona, m.przebiegi
    inbox = Path(inbox)
    tempo: dict[str, deque] = {}
    w_drodze: dict[tuple, tuple[asyncio.Future, tuple | None]] = {}  # tylko na pętli silnika
    sciezki: list[str] = []

    def trasa(metoda: str, sciezka: str, **kw):
        sciezki.append(f"{metoda} {sciezka}")
        return router.api_route(sciezka, methods=[metoda], **kw)

    def obsluga(fn):
        """Błędy tras, rejestru i silnika → {"blad": …}."""
        @functools.wraps(fn)
        async def owiniete(*a, **kw):
            try:
                return await fn(*a, **kw)
            except BladTrasy as e:
                return blad(e.status, e.kod, e.komunikat, e.komunikat_en, **e.dane)
            except przebiegi.Blad as e:
                return blad(e.status, e.kod, e.komunikat, e.komunikat_en, **e.dane)
            except m.silnik.SilnikNiedostepny:
                return blad(503, "silnik", *SILNIK)
        return owiniete

    def s():
        sil = silnik()
        if sil is None or not sil.dziala():
            raise BladTrasy(503, "silnik", *SILNIK)
        return sil

    def tylko_ta_strona(request: Request) -> None:
        """GET tylko z karty panelu (albo wpisany adres): strona agenta z innego portu localhost niesie ciasteczko."""
        skad = (request.headers.get("sec-fetch-site") or "").strip().lower()
        if skad and skad not in ODCZYT_ZRODLA:
            ochrona.ODMOWY["razem"] += 1
            log(f"jarvo-hq: odczyt odrzucony GET {request.url.path} (sec-fetch-site={skad[:20]})")
            raise BladTrasy(403, "csrf", "Odmowa odczytu: żądanie nie przyszło z panelu Jarvo.",
                            "Read refused: the request did not come from the Jarvo dashboard.")

    async def jednorazowo(klucz: tuple | None, fn: Callable[[], Any], *, dopisek: tuple | None = None):
        """Na pętli silnika: drugie żądanie z tym samym (wątek, klucz), gdy pierwsze jest w drodze, czeka na jego
        wynik zamiast robić to samo drugi raz (steer, wysyłka). Bez klucza = zwykłe wywołanie."""
        if klucz is None:
            return await fn()
        jest = w_drodze.get(klucz)
        if jest is not None:
            oczekujacy, cel = jest
            if cel != dopisek:
                raise BladTrasy(409, "klucz_zajety", "Ten klucz należy już do innego dopisku.",
                                "This key already belongs to another follow-up.")
            return await asyncio.shield(oczekujacy)
        f = asyncio.get_running_loop().create_future()
        w_drodze[klucz] = f, dopisek
        try:
            wynik = await fn()
        except Exception as e:
            f.set_exception(e)
            f.exception()                            # odebrany: brak ostrzeżenia, gdy nikt nie czekał
            raise
        except BaseException:
            f.cancel()
            raise
        else:
            f.set_result(wynik)
            return wynik
        finally:
            w_drodze.pop(klucz, None)

    def id_watku(wid: str) -> str:
        if not ochrona.WATEK_RE.fullmatch(wid or ""):
            raise BladTrasy(404, "brak", "Nie ma takiej rozmowy.", "No such conversation.")
        return wid

    def id_przebiegu(pid: str) -> str:
        if not ochrona.PRZEBIEG_RE.fullmatch(pid or ""):
            raise BladTrasy(404, "brak", "Nie ma takiej pracy.", "No such run.")
        return pid

    def sprawdz_watek(w: dict | None, *, kosz: bool = True) -> dict:
        """Wątek albo 404 `brak`; `kosz=False`: wątek w koszu = 409 `w_koszu`."""
        if w is None:
            raise BladTrasy(404, "brak", "Nie ma takiej rozmowy.", "No such conversation.")
        if not kosz and w.get("usuwanie"):
            raise usuwana_proba()
        if not kosz and w.get("usuniety_at"):
            raise BladTrasy(409, "w_koszu", "Ta rozmowa jest w koszu: przywróć ją, żeby pisać dalej.",
                            "This conversation is in the trash: restore it to keep writing.")
        return w

    async def watek_lub_404(sil, wid: str, *, kosz: bool = True) -> dict:
        return sprawdz_watek(await asyncio.to_thread(sil.db.watek, id_watku(wid)), kosz=kosz)

    def nazwy() -> dict[str, str]:
        try:
            return agenci.nazwy_wyswietlane()
        except Exception:
            return {}

    def plik(raw: str) -> dict | None:
        p = core.safe_path(str(raw or ""), core.Roots())
        if p is None:
            return None
        try:
            return core.file_entry(p)
        except OSError:
            return None

    def watek_pelny(sil, w: dict) -> dict:
        """Watek (pełny) = WatekKrotki + członkowie z sesjami, aktywne przebiegi, nieudane do ponowienia i karty."""
        db, rej = sil.db, sil.rejestr
        d = przebiegi.watek_krotki(w)
        d.update(utworzony_at=w.get("utworzony_at"), tytul_zrodlo=w.get("tytul_zrodlo"),
                 czlonkowie_pelni=[{k: c.get(k) for k in ("agent", "sesja_id", "sesja_tip", "widzial_at")}
                                   for c in db.czlonkowie(w["id"], rola="rozmowa")],
                 przebiegi_aktywne=[rej.widok(p, tekst=False) for p in db.przebiegi_watku(w["id"], aktywne=True)
                                    if p.get("zrodlo") != "nadzor"],
                 przebiegi_do_ponowienia=[rej.widok(p, tekst=False) for p in db.przebiegi_do_ponowienia(w["id"])],
                 karty=db.karty_watku(w["id"]))
        return d

    # ------------------------------------------------------------------------------------------- wysyłka
    def _okno(request: Request, rodzaj: str) -> tuple[deque, tuple[int, float]]:
        granice = TEMPO_WATKOW if rodzaj == "watek" else TEMPO
        klucz = rodzaj + ":" + hashlib.sha256(request.headers.get("cookie", "").encode()).hexdigest()[:16]
        okno = tempo.setdefault(klucz, deque())
        teraz = time.monotonic()
        while okno and teraz - okno[0] > granice[1]:
            okno.popleft()
        if len(tempo) > 1000:
            for k in [k for k, v in tempo.items() if not v or teraz - v[-1] > TEMPO_WATKOW[1]]:
                tempo.pop(k, None)
            okno = tempo.setdefault(klucz, okno)
        return okno, granice

    def sprawdz_tempo(request: Request, rodzaj: str = "wysylka") -> tuple[deque, float]:
        """Pełne okno = 429; inaczej rezerwuje miejsce w oknie od razu (równoległe żądania jednego ciasteczka nie
        przejdą wszystkie przed pierwszym zapisem). Trasa oddaje rezerwację (`oddaj_tempo`), gdy nie powstał nowy wpis
        ani wątek."""
        okno, granice = _okno(request, rodzaj)
        if len(okno) >= granice[0]:
            za = max(1, int(granice[1] - (time.monotonic() - okno[0])) + 1)     # kiedy zwolni się miejsce w oknie
            if rodzaj == "watek":
                raise BladTrasy(429, "za_szybko", "Za dużo nowych rozmów naraz, poczekaj chwilę.",
                                "Too many new conversations at once, wait a moment.", ponow_za_s=za)
            raise BladTrasy(429, "za_szybko", "Za dużo wiadomości naraz, poczekaj chwilę.",
                            "Too many messages at once, wait a moment.", ponow_za_s=za)
        t = time.monotonic()
        okno.append(t)
        return okno, t

    def oddaj_tempo(rezerwacja: tuple[deque, float] | None) -> None:
        """Powtórka, odrzucona wysyłka albo błąd: miejsce w oknie wraca."""
        if rezerwacja is None:
            return
        okno, t = rezerwacja
        try:
            okno.remove(t)
        except ValueError:
            pass

    def obrazy_z(body: WyslijBody) -> list[tuple[str, bytes, str]]:
        """(nazwa, bajty, mime) każdego obrazu; limity sprawdzane przed dekodowaniem i zanim cokolwiek pójdzie dalej."""
        if len(body.obrazy) > OBRAZY_MAKS:
            raise BladTrasy(422, "za_duzo_obrazow", f"Najwyżej {OBRAZY_MAKS} obrazy w jednej wiadomości.",
                            f"At most {OBRAZY_MAKS} images per message.")
        if sum(len(o.dane) for o in body.obrazy) > OBRAZY_BAJTY:
            raise BladTrasy(413, "za_duze", "Obrazy są za duże: wyślij mniejsze albo mniej.",
                            "The images are too large: send smaller or fewer.")
        out = []
        for o in body.obrazy:
            naglowek, _, b64 = o.dane.partition(",")
            if not naglowek.startswith("data:") or not naglowek.endswith(";base64") or not b64:
                raise BladTrasy(422, "zly_obraz", "Obraz musi przyjść jako data URL (base64).",
                                "An image must be a base64 data URL.")
            try:
                dane = base64.b64decode(b64, validate=True)
            except (binascii.Error, ValueError):
                raise BladTrasy(422, "zly_obraz", "Uszkodzony obraz.", "Corrupted image.") from None
            mime = ochrona.sprawdz_obraz(dane)
            if mime is None:
                raise BladTrasy(415, "zly_obraz", "To nie jest obraz PNG, JPEG, WebP ani GIF.",
                                "This is not a PNG, JPEG, WebP or GIF image.")
            out.append((o.nazwa, dane, mime))
        return out

    def usun_obrazy(obrazy: list[dict]) -> None:
        """Pliki obrazów wiadomości, która nie powstała (błąd, wątek usunięty w trakcie, wyścig tego samego klucza)."""
        for o in obrazy:
            try:
                Path(o["path"]).unlink(missing_ok=True)
            except OSError:
                pass

    def zapisz_obrazy(obrazy: list[tuple[str, bytes, str]]) -> list[dict]:
        """Obrazy do inboxa (nazwa z `upload_target`, rozszerzenie z rozpoznanego typu); do wpisu tylko ścieżki.
        Plik rezerwowany atomowo (`O_EXCL`): dwie równoczesne wysyłki obrazu o tej samej nazwie dostają dwa pliki.
        Błąd przy którymś obrazie usuwa zapisane wcześniej pliki tej wiadomości; błąd dysku = 507 `dysk`."""
        out: list[dict] = []
        teraz = zegar()
        try:
            for nazwa, dane, mime in obrazy:
                rdzen = Path(str(nazwa or "obraz")).stem[:80] or "obraz"
                for _proba in range(100):
                    cel = core.upload_target(inbox, rdzen + ochrona.OBRAZY[mime], teraz)
                    cel.parent.mkdir(parents=True, exist_ok=True)
                    if os.path.lexists(cel):      # Windows: O_EXCL przechodzi przez wiszące dowiązanie i tworzy jego cel
                        continue
                    try:
                        fd = os.open(cel, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
                    except FileExistsError:
                        continue
                    break
                else:
                    raise BladTrasy(409, "zajete", "Nie da się zapisać obrazu, spróbuj jeszcze raz.",
                                    "The image could not be saved, try again.")
                try:
                    with os.fdopen(fd, "wb") as f:
                        f.write(dane)
                except OSError:
                    cel.unlink(missing_ok=True)
                    raise
                out.append({"path": cel.as_posix(), "name": cel.name, "size": len(dane), "mime": mime})
        except OSError:
            usun_obrazy(out)
            raise BladTrasy(507, "dysk", "Nie da się zapisać obrazu na dysku, sprawdź wolne miejsce.",
                            "The image could not be saved to disk, check free space.") from None
        except BaseException:
            usun_obrazy(out)
            raise
        return out

    def znaki_sterujace(tekst: str) -> bool:
        """Znaki sterujące, formatujące i separatory linii (nowa linia, zero-width, odwrócenie kierunku U+202E,
        U+2028/U+2029, które model i `splitlines` biorą za koniec linii) w ścieżce."""
        return any(unicodedata.category(c) in ("Cc", "Cf", "Zl", "Zp") for c in str(tekst))

    def zalaczniki_z(body: WyslijBody) -> list[dict]:
        out = []
        for raw in body.zalaczniki:
            # nazwa pliku idzie linią „📎 <ścieżka>” do części właściciela: nowa linia w nazwie dopisałaby mu prośbę.
            # Sprawdzana też ścieżka po rozwiązaniu dowiązań (to ona trafia do wiadomości): agent może podłożyć czyste
            # dowiązanie do pliku o nazwie z nową linią
            e = None if znaki_sterujace(raw) else plik(raw)
            if e is not None and znaki_sterujace(e.get("path") or ""):
                e = None
            if e is None:
                raise BladTrasy(422, "zla_sciezka", "Nie widzę tego pliku na dysku floty.",
                                "That file is not on the fleet disk.", sciezka=str(raw)[:200])
            out.append({k: e.get(k) for k in ("path", "name", "size", "kind")})
        return out

    def adresaci_z(body: WyslijBody, koordynator: str) -> tuple[list[str], str, list[str], bool]:
        """(adresaci, treść, ostrzeżenia, wskazani): `wskazani` = wiodąca wzmianka albo wybór w kompozytorze."""
        lista = agenci.lista()
        wynik = m.wzmianki.parsuj(body.tekst, m.wzmianki.mapa_aliasow(lista), koordynator=koordynator, nazwy=nazwy())
        ostrzezenia = list(wynik.ostrzezenia)
        adresaci = list(wynik.adresaci)
        if body.adresaci is not None:
            znane = {a["name"] for a in lista}
            nieznani = [a for a in body.adresaci if a not in znane]
            if nieznani or not body.adresaci:
                raise BladTrasy(422, "nieznany_agent", "Nie ma takiego agenta.", "No such agent.",
                                agenci=nieznani[:5])
            adresaci = list(dict.fromkeys(body.adresaci))
        if agenci.agent(koordynator) is None and koordynator in adresaci:
            raise BladTrasy(409, "nieznany_agent", "Agent tej rozmowy nie jest już dostępny.",
                            "This conversation's agent is no longer available.")
        return adresaci, wynik.tresc, ostrzezenia, wynik.wiodace or body.adresaci is not None

    def przygotuj_wysylke(body: WyslijBody, koordynator: str, adresat: str | None = None, *, czat: bool = False) -> dict:
        """Wszystko, co da się sprawdzić bez zapisu: obrazy, załączniki, adresaci, pusta treść (tempo sprawdza
        trasa przed czytaniem treści). Blokujące (dekodowanie do 7 MB obrazów, stat plików): trasa woła przez
        `asyncio.to_thread`. `adresat` = wątek rozmówcy: jedna stała rozmowa, bez wzmianek innych agentów. `czat` =
        zwykła rozmowa: wiadomość bez wskazanego agenta to tura zwykłej rozmowy (`czat` w wyniku)."""
        obrazy = obrazy_z(body)
        zalaczniki = zalaczniki_z(body)
        wskazani = False
        if adresat:
            adresaci, tresc, ostrzezenia = [adresat], body.tekst.strip(), []
        else:
            adresaci, tresc, ostrzezenia, wskazani = adresaci_z(body, koordynator)
        if m.komendy.parsuj(body.tekst) or m.komendy.parsuj(tresc):
            raise BladTrasy(409, "komenda", "To komenda: panel wykonuje ją sam (POST /komendy), nie wysyła jej agentowi.",
                            "This is a command: the panel runs it itself (POST /komendy) instead of sending it to the agent.")
        if not tresc and not obrazy and not zalaczniki:
            raise BladTrasy(409, "pusta_tresc", "Nie ma czego wysłać.", "There is nothing to send.")
        ostrzezenia = [o for o in ostrzezenia if o != "pusta_tresc"]
        return {"obrazy": obrazy, "zalaczniki": zalaczniki, "adresaci": adresaci, "tresc": tresc,
                "ostrzezenia": ostrzezenia, "czat": czat and not adresat and not wskazani, "wskazani": bool(wskazani)}

    def cytaty_z(sil, wid: str | None, tekst: str, tresc: str) -> dict:
        """Wklejone wiadomości agentów: agent dostaje je jako cytat, a pamięć i szukanie biorą słowa właściciela. Woła
        trasa w wątku roboczym, przed zapisem: porównanie długiej wklejki z historią nie zatrzymuje innych rozmów."""
        w = getattr(m, "wklejki", None)
        if w is None:
            return {}
        rozmowca = w.nazwa_rozmowcy(sil.db, wid) if wid else None
        with USTEPUJ if len(tekst) >= DLUGA_WKLEJKA else contextlib.nullcontext():
            od = 0 if tresc == tekst else w.poczatek_tresci(tekst, tresc)
            if od is not None:
                # Wzmianka nie jest częścią cytatu ani dopiskiem do krótkiego wyboru adresata.
                w_tresci = w.rozpoznaj(sil.home, sil.db, tresc, rozmowca)
                if not w_tresci:
                    return {}
                cytaty = [w.Cytat(c.od + od, c.do + od, c.kto, c.kiedy) for c in w_tresci] if od else w_tresci
            else:
                cytaty = w.rozpoznaj(sil.home, sil.db, tekst, rozmowca)
                if not cytaty:
                    return {}
                w_tresci = w.rozpoznaj(sil.home, sil.db, tresc, rozmowca)
        en = sil.angielski()
        return {"dane": w.do_danych(tekst, cytaty), "wlasne": w.bez_cytatow(tresc, w_tresci),
                "dla_agenta": lambda nazwa: w.dla_agenta(tresc, w_tresci, rozmowca or nazwa, en)}

    def odcisk(body: WyslijBody | NowyWatekBody | DopiszBody) -> str:
        # Nie zapisuj ponownie treści obrazów. Klucz identyfikuje też adresatów, pliki i tryb wysyłki.
        # Domyślne pola dodane po wydaniu panelu nie zmieniają odcisku przy ponowieniu starszego żądania.
        pomin = {k for k in ("proba", "wysilek") if not getattr(body, k)} if isinstance(body, NowyWatekBody) else None
        return hashlib.sha256(body.model_dump_json(exclude=pomin).encode()).hexdigest()

    def sprawdz_powtorke(wynik, body: WyslijBody, podpis: str) -> None:
        wpis = wynik["wpis"]
        stary = (wpis.get("dane") or {}).get("odcisk_wysylki")
        zgodny = stary == podpis if stary else wpis["tekst"] == body.tekst
        if not zgodny:
            raise BladTrasy(409, "klucz_zajety", "Pod tym kluczem zapisano inną wiadomość.",
                            "A different message was saved with this key.")

    async def wyslij_na_silniku(sil, wid: str, body: WyslijBody, prz: dict) -> dict:
        """Zapis wpisu i przebiegów (na wątku silnika). Ten sam `klucz` = ta sama odpowiedź, bez drugiej wysyłki
        (także gdy pierwsze żądanie jeszcze trwa). `_nowy` (zdejmuje trasa) = powstał nowy wpis."""
        wynik = await jednorazowo(("wpis", wid, body.klucz), lambda: _wyslij_na_silniku(sil, wid, body, prz))
        if "odcisk" in prz:
            sprawdz_powtorke(wynik, body, prz["odcisk"])
        return wynik

    def powtorka(sil, wid: str, klucz: str | None) -> dict | None:
        if not klucz:
            return None
        db, rej = sil.db, sil.rejestr
        jest = db.wpis_po_kluczu(wid, klucz)
        if jest is None:
            return None
        return {"wpis": jest, "przebiegi": [rej.widok(p, tekst=False) for p in db.przebiegi_watku(wid)
                                            if p.get("wpis_id") == jest["id"]], "ostrzezenia": []}

    def powtorka_watku(sil, klucz: str) -> dict | None:
        """`POST /rozmowy` z wiadomością, której klucz już założył wątek (pierwszy wpis): ten wątek, wpis i przebiegi."""
        w = sil.db.watek_po_kluczu(klucz)
        if w is None:
            return None
        return {"watek": watek_pelny(sil, w), **(powtorka(sil, w["id"], klucz) or {})}

    async def model_startu(sil, agent: str, wybor: ModelStartuBody) -> dict | None:
        """Model wybrany na ekranie startu: ten sam wybór co `/model` w rozmowie (komendy.py, model rozmowy członka,
        nie profilu). {model, provider} albo None, gdy to domyślny model agenta. Wylogowany dostawca = 409
        `brak_logowania` od razu; brama chwilowo bez listy = wybór jak podany (gdy sprawdzanie go nie odrzuca)."""
        sprawdz_fn = getattr(getattr(sil, "rejestr", None), "sprawdz_dostawce", None) or (
            getattr(m.komendy, "sprawdz_dostawce_hermesa", None) if hasattr(m, "komendy") else None)
        if wybor.provider and callable(sprawdz_fn):
            st_w = await asyncio.to_thread(sprawdz_fn, agent, wybor.provider)
            if isinstance(st_w, dict) and st_w.get("dziala") is False:
                pl, en = m.komendy.komunikat_braku_logowania(wybor.provider, st_w.get("sposob") or "oauth")
                raise BladTrasy(409, "brak_logowania", pl, en, dostawca=wybor.provider)
        try:
            opcje = await sil.brama.opcje_modeli(agent)
        except m.brama.BladBramy:
            return {"model": wybor.model, "provider": wybor.provider}
        if wybor.provider:
            sl_w = wybor.provider.strip().lower()
            wiersz_w = next((w for w in (opcje.get("providers") or [])
                             if isinstance(w, dict) and str(w.get("slug") or "").lower() == sl_w), None)
            if isinstance(wiersz_w, dict) and (wiersz_w.get("authenticated") is False
                                              or (not wiersz_w.get("models") and wiersz_w.get("source") == "canonical")):
                sposob = "klucz" if str(wiersz_w.get("auth_type") or "").lower() == "api_key" else "oauth"
                pl, en = m.komendy.komunikat_braku_logowania(wybor.provider, sposob)
                raise BladTrasy(409, "brak_logowania", pl, en, dostawca=wybor.provider)
        cel, _ = m.komendy.znajdz_model(m.komendy.dostawcy_bramy(opcje), wybor.model, wybor.provider)
        if cel is None and (wybor.provider or "").strip().lower().removeprefix("custom:") == "local-ai":
            # lokalny serwer podpięty przed chwilą, gdy brama jeszcze nie wstała na nowo
            return {"model": wybor.model, "provider": "local-ai"}
        if cel is None:
            raise BladTrasy(422, "nieznany_model", "Nie ma takiego modelu u dostawców agenta.",
                            "No such model among the agent's providers.")
        if callable(sprawdz_fn):
            st_c = await asyncio.to_thread(sprawdz_fn, agent, cel["provider"])
            if isinstance(st_c, dict) and st_c.get("dziala") is False:
                pl, en = m.komendy.komunikat_braku_logowania(cel["provider"], st_c.get("sposob") or "oauth")
                raise BladTrasy(409, "brak_logowania", pl, en, dostawca=cel["provider"])
        if cel["model"] == str(opcje.get("model") or "") and cel["provider"] == str(opcje.get("provider") or ""):
            return None
        return {"model": cel["model"], "provider": cel["provider"]}

    async def _wyslij_na_silniku(sil, wid: str, body: WyslijBody, prz: dict) -> dict:
        db, rej = sil.db, sil.rejestr
        # wątek na nowo, na pętli silnika: kosz albo trwałe usunięcie mogły przyjść w trakcie sprawdzania wysyłki
        watek = sprawdz_watek(db.watek(wid), kosz=False)
        jest = powtorka(sil, wid, body.klucz)
        if jest is not None:
            return jest
        koordynator = watek.get("koordynator") or "jarvo"
        adresaci, tresc, ostrzezenia = prz["adresaci"], prz["tresc"], list(prz["ostrzezenia"])
        # W trybie lekkim wzmianka innego agenta (`@web` itd.) ani wywołanie floty (`@jarvo` w czacie)
        # nie uruchamia pracy floty: panel odpowiada jednym zdaniem.
        blokada_floty = False
        if koordynator == "jarvo" and watek.get("zaplecze") != "omp" and hasattr(sil, "tryb_watku"):
            ma_innych = any(a != koordynator for a in adresaci)
            wzmianka_w_czacie = bool(watek.get("czat")) and bool(prz.get("wskazani"))
            if ma_innych or wzmianka_w_czacie:
                st_tryb = await asyncio.to_thread(sil.tryb_watku, wid, koordynator)
                if isinstance(st_tryb, dict) and st_tryb.get("tryb") == "lekki":
                    blokada_floty = True
        obrazy = await asyncio.to_thread(zapisz_obrazy, prz["obrazy"]) if prz["obrazy"] else []
        dopisane: dict[str, dict] = {}
        try:
            if obrazy:                      # zapis obrazów oddał pętlę: DELETE wątku mógł przyjść w tym czasie
                sprawdz_watek(db.watek(wid), kosz=False)
            pliki = [z["path"] for z in prz["zalaczniki"]] + [o["path"] for o in obrazy]
            prosba = core.compose_message(tresc, pliki)
            tryb = "jarvo" if koordynator in adresaci else "bezposrednio"
            n = nazwy()
            przed = {c["agent"] for c in db.czlonkowie(wid, rola="rozmowa")}
            cytaty = prz.get("cytaty") or {}
            wlasne = cytaty.get("wlasne") or tresc
            dane: dict[str, Any] = {**cytaty.get("dane", {})}
            if "odcisk" in prz:
                dane["odcisk_wysylki"] = prz["odcisk"]
            if body.tryb_kolejki == "dopisz" and not blokada_floty:
                for a in adresaci:
                    cel, powod = await rej.do_dopisania(wid, a)
                    if cel is None:
                        if powod:                   # agent pracuje, ale dopisać się nie da: czeka w kolejce z powodem
                            ostrzezenia.append(f"dopisz_niemozliwe:{powod}")
                        continue
                    dopisane[a] = cel
                sprawdz_watek(db.watek(wid), kosz=False)
            if body.odpowiedz_na and ochrona.WPIS_RE.fullmatch(body.odpowiedz_na):
                dane["odpowiedz_na"] = body.odpowiedz_na
            if prz.get("czat"):                     # zwykła rozmowa: do modelu, bez roli koordynatora
                dane["czat"] = True
            nowe, do_ogloszenia, dolaczyli = [], [], []
            zgoda = prz.get("zgoda")                # przekazanie zgody na płatność (przekaz_zgode)
            with db.zapis_wysylki():
                if zgoda:
                    if odmowy[zgoda["prosba"]]:
                        raise blad_zgody(zgoda_karty().RozstrzygnietaProsba(), False)
                    if db.koniec_watku(wid) != zgoda["koniec"]:
                        raise zmiana_rozmowy()
                w = db.dodaj_wpis(wid, rodzaj="wlasciciel", tekst=body.tekst, tresc=tresc, adresaci=adresaci, tryb=tryb,
                                  zalaczniki=prz["zalaczniki"], obrazy=obrazy, dane=dane, klucz=body.klucz)
                if blokada_floty and not w.get("powtorzony"):
                    msg_pl = "Praca floty wymaga trybu pełnego (/tryb pelny) albo modelu w chmurze."
                    msg_en = "Fleet work requires full mode (/tryb pelny) or a cloud model."
                    odmowa = db.dodaj_wpis(wid, rodzaj="system", tekst=msg_pl,
                                            dane={"typ": "tryb_flota", "komunikat": msg_pl, "komunikat_en": msg_en})
                    db.aktywnosc(wid, at=odmowa["utworzony_at"], podglad=msg_pl)
                    db.przeczytane(wid, odmowa["utworzony_at"])
                elif not w.get("powtorzony"):
                    for a in adresaci:
                        if przed and a not in przed:
                            dolaczyli.append(db.dodaj_wpis(wid, rodzaj="system", tekst=f"Dołącza: {n.get(a, a)}",
                                                           dane={"typ": "dolaczyl", "agent": a}))
                        if watek.get("zaplecze") != "omp":
                            db.zapewnij_czlonka(wid, a)
                        prosba_a = core.compose_message(cytaty["dla_agenta"](n.get(a, a)), pliki) if cytaty else prosba
                        tekst_a = m.kontekst.prosba_wlasciciela(prosba_a, inni=[x for x in adresaci if x != a], nazwy=n)
                        lancuch = dopisane[a]["lancuch_id"] if a in dopisane else w["id"]
                        nowe.append(rej.zlec(watek_id=wid, wpis_id=w["id"], agent=a, prosba=tekst_a,
                                             obrazy=obrazy, lancuch_id=lancuch, po_zapisie=do_ogloszenia,
                                             nadzorowany=a != koordynator and not watek.get("czat"),
                                             czat=bool(prz.get("czat"))))
                    if not watek.get("tytul") and watek.get("tytul_zrodlo", "auto") == "auto":
                        tytul = m.rozmowy.tytul_z_tresci(wlasne, obrazy=len(obrazy), at=w["utworzony_at"])
                        if tytul:
                            db.zmien(wid, tytul=tytul, tytul_zrodlo="auto")
                    db.aktywnosc(wid, at=w["utworzony_at"], podglad=f"Ty: {wlasne or (obrazy and 'obraz') or 'plik'}")
                    db.przeczytane(wid, w["utworzony_at"])
                    if zgoda and zgoda["nowa"]:     # na samym końcu: po odrzuconym kliknięciu nie ma jej w rejestrze
                        try:
                            zgoda_karty().dopisz_zgode_platnosci(sil.home, zgoda["nowa"])
                        except (OSError, ValueError) as e:
                            raise blad_zgody(e, False) from e
            if zgoda and nowe:
                zgoda["zapisana"] = True
        except sqlite3.Error as e:
            usun_obrazy(obrazy)
            raise niepotwierdzony_zapis() from e
        except BaseException:
            usun_obrazy(obrazy)
            raise
        if w.get("powtorzony"):              # wyścig dwóch żądań z tym samym kluczem
            usun_obrazy(obrazy)
            return {"wpis": w, "przebiegi": [], "ostrzezenia": []}
        # Publikujemy dopiero po zatwierdzeniu całego zapisu.
        if dopisane:
            for i, q in enumerate(nowe):
                if q["agent"] in dopisane:
                    nowe[i] = await rej.dopisz_zapisany(q, dopisane[q["agent"]])
                    if nowe[i]["stan"] == "kolejka":
                        ostrzezenia.append("dopisz_niemozliwe:odmowa")
            cel_id = next((q["dopisany_do"] for q in nowe if q.get("dopisany_do")), None)
            if cel_id:
                dane["dopisane_do"] = cel_id
                w = db.zmien_dane_wpisu(w["id"], dane) or w
                rej.zaznacz_ciecie(cel_id, w)
            do_ogloszenia = [q for q in nowe if q["stan"] == "kolejka"]
        hub.nadaj("watek.wpis", {"watek_id": wid, "wpis": w}, watek_id=wid)
        if blokada_floty:
            hub.nadaj("watek.wpis", {"watek_id": wid, "wpis": odmowa}, watek_id=wid)
            hub.nadaj("watek.zmiana", {"watek": przebiegi.watek_krotki(db.watek(wid))})
            return {"wpis": w, "przebiegi": [], "ostrzezenia": ostrzezenia, "_nowy": True}
        for s_ in dolaczyli:
            hub.nadaj("watek.wpis", {"watek_id": wid, "wpis": s_}, watek_id=wid)
        if do_ogloszenia:
            rej.oglos_zlecenia(wid, do_ogloszenia)
        # W czasie przekazania dopisku mogła już przyjść odpowiedź albo zostać usunięta rozmowa.
        nowy = db.watek(wid)
        if nowy:
            hub.nadaj("watek.zmiana", {"watek": przebiegi.watek_krotki(nowy)})
        return {"wpis": w, "przebiegi": [rej.widok(p, tekst=False) for p in nowe], "ostrzezenia": ostrzezenia,
                "_nowy": True}

    # ------------------------------------------------------------------------------------------- wątki
    @trasa("GET", "/rozmowy")
    @obsluga
    async def lista_rozmow(request: Request, filtr: str = "rozmowy", q: str = "", limit: int = 50, przed: str = ""):
        tylko_ta_strona(request)
        sil = s()
        if filtr not in ("rozmowy", "przypiete", "archiwum", "kosz"):
            raise BladTrasy(422, "zle_dane", "Nieznany filtr.", "Unknown filter.")
        try:
            watki, dalej = await asyncio.to_thread(sil.db.lista, filtr=filtr, q=q[:200], limit=limit,
                                                   przed=przed or None)
        except ValueError:
            raise BladTrasy(422, "zly_kursor", "Zły kursor listy.", "Bad list cursor.") from None
        return {"watki": [przebiegi.watek_krotki(w) for w in watki], "dalej": m.rozmowy.kursor_tekst(dalej)}

    @trasa("POST", "/rozmowy", status_code=201)
    @obsluga
    async def nowa_rozmowa(request: Request):
        sil = s()
        rez_watek = sprawdz_tempo(request, "watek")
        rez_wpis = None
        nowy_watek = nowy_wpis = False
        try:
            body = await czytaj_cialo(request, NowyWatekBody, maks=CIALO_WYSYLKI_MAKS)
            koord = body.koordynator or "jarvo"
            if not agenci.moze_koordynowac(koord):
                raise BladTrasy(422, "zly_koordynator", "Tej rozmowy nie może prowadzić ten agent.",
                                "This agent cannot lead a conversation.")
            if body.wysilek and body.wysilek not in przebiegi.WYSILKI_HERMESA:
                raise BladTrasy(422, "zly_wysilek", "Nieznany poziom wysiłku myślenia.", "Unknown thinking effort level.")
            if body.wiadomosc:
                rez_wpis = sprawdz_tempo(request)
                podpis = await asyncio.to_thread(odcisk, body)
                jest = await asyncio.to_thread(powtorka_watku, sil, body.wiadomosc.klucz)
                if jest is not None:                # powtórzone żądanie: ten sam wątek, bez walidacji i tempa
                    sprawdz_powtorke(jest, body.wiadomosc, podpis)
                    return JSONResponse(jest, status_code=201)
            prz = (await asyncio.to_thread(przygotuj_wysylke, body.wiadomosc, koord, czat=body.czat)
                   if body.wiadomosc else None)
            if prz:
                prz["cytaty"] = await asyncio.to_thread(cytaty_z, sil, None, body.wiadomosc.tekst, prz["tresc"])

            async def _r():
                if body.wiadomosc:                  # pierwsze żądanie z tym kluczem skończyło się w międzyczasie
                    jest = powtorka_watku(sil, body.wiadomosc.klucz)
                    if jest is not None:
                        return jest
                cel = await model_startu(sil, koord, body.model) if body.model else None
                try:
                    with sil.db.zapis_wysylki():
                        w = sil.db.utworz_watek(tytul=" ".join(body.tytul.split()), koordynator=koord, czat=body.czat,
                                                probna=body.proba,
                                                tytul_zrodlo="wlasciciel" if body.tytul.strip() else None)
                        if cel:
                            sil.db.ustaw_model_czlonka(w["id"], koord, cel)
                        if body.wysilek:
                            przebiegi.ustaw_opcje_czlonka(sil.db, w["id"], koord, wysilek=body.wysilek)
                except sqlite3.Error as e:
                    raise BladTrasy(503, "zapis_wysylki", "Nie potwierdzono zapisu rozmowy. Sprawdź listę rozmów.",
                                    "Conversation storage was not confirmed. Check the conversation list.") from e
                out: dict[str, Any] = {}
                if prz is not None:
                    try:
                        prz["odcisk"] = podpis
                        out = await wyslij_na_silniku(sil, w["id"], body.wiadomosc, prz)
                    except BaseException:
                        # utworzenie i pierwsza wysyłka razem: bez pustego wątku na liście (ponowienie założy nowy)
                        if not sil.db.wpis_po_kluczu(w["id"], body.wiadomosc.klucz):
                            sil.db.usun(w["id"], trwale=True)
                            hub.nadaj("watek.usuniety", {"id": w["id"], "trwale": True})
                        raise
                w = sil.db.watek(w["id"])
                hub.nadaj("watek.zmiana", {"watek": przebiegi.watek_krotki(w)})
                return {"watek": watek_pelny(sil, w), **out, "_nowy_watek": True}

            # dwa żądania z tym samym kluczem naraz: drugie czeka na wynik pierwszego (jeden wątek, jedna wysyłka)
            klucz = ("watek", body.wiadomosc.klucz) if body.wiadomosc else None
            wynik = await sil.wykonaj(jednorazowo(klucz, _r))
            if body.wiadomosc:
                sprawdz_powtorke(wynik, body.wiadomosc, podpis)
            nowy_watek = bool(wynik.pop("_nowy_watek", False))
            nowy_wpis = bool(wynik.pop("_nowy", False))
            return JSONResponse(wynik, status_code=201)
        finally:
            if not nowy_watek:
                oddaj_tempo(rez_watek)
            if not nowy_wpis:
                oddaj_tempo(rez_wpis)

    @trasa("GET", "/rozmowy/{wid}")
    @obsluga
    async def rozmowa(wid: str, request: Request):
        tylko_ta_strona(request)
        sil = s()
        seq = hub.kursor()            # przed odczytem: zdarzenie w trakcie odczytu przyjdzie ze strumienia (nie zginie)
        w = await watek_lub_404(sil, wid)
        return {"watek": await asyncio.to_thread(watek_pelny, sil, w), "seq": seq}

    def praca_trwa(sil, wid: str) -> dict | None:
        akt = [p for p in sil.db.przebiegi_watku(wid, aktywne=True)
               if p["stan"] not in ("kolejka", "dopisany") and
               (p.get("zrodlo") != "nadzor" or m.rozmowy.proba.watek(wid))]
        karty = [k for k in sil.db.karty_watku(wid) if k.get("ostatni_stan") in core.OPEN]
        if not akt and not karty:
            return None
        return {"przebiegi": [{"id": p["id"], "agent": p["agent"], "stan": p["stan"]} for p in akt],
                "karty": [{"task_id": k["task_id"], "stan": k.get("ostatni_stan")} for k in karty]}

    async def porzadek_pracy(sil, wid: str, praca: str | None) -> None:
        """Przed archiwum albo koszem: aktywna praca bez wyboru = 409 (zanim cokolwiek się zmieni); potem kolejka
        anulowana (i dopiski czekające na koniec tury, chyba że praca zostaje), aktywna praca zatrzymana albo
        zostawiona."""
        db, rej = sil.db, sil.rejestr
        trwa = praca_trwa(sil, wid)
        if trwa is not None and praca is None:
            raise BladTrasy(409, "praca_trwa", "W tej rozmowie trwa praca: zatrzymać ją czy zostawić?",
                            "Work is running in this conversation: stop it or leave it?", **trwa)
        if trwa and trwa["karty"] and praca == "zatrzymaj" and not m.rozmowy.proba.watek(wid):   # karty próby kasuje proba.usun
            raise BladTrasy(409, "zadania_w_toku",
                            "Najpierw odwołaj powiązane zadania na Osi floty. Rozmowa pozostaje na miejscu.",
                            "Cancel linked tasks on the fleet timeline first. The conversation has not been moved.",
                            karty=trwa["karty"])
        for p in db.przebiegi_watku(wid, aktywne=True):
            if p["stan"] == "kolejka" or (p["stan"] == "dopisany" and praca != "zostaw"):
                await rej.anuluj(p["id"], dopisany=True)
        if trwa is None:
            return
        if praca == "zatrzymaj":
            for p in trwa["przebiegi"]:
                try:
                    await rej.stop(p["id"])
                except przebiegi.Blad:
                    aktualny = db.przebieg(p["id"])
                    if aktualny and aktualny["stan"] not in przebiegi.STANY_KONCOWE:
                        raise
        else:
            w = db.dodaj_wpis(wid, rodzaj="system", tekst="Praca zostawiona", dane={"typ": "praca_zostawiona"})
            hub.nadaj("watek.wpis", {"watek_id": wid, "wpis": w}, watek_id=wid)

    async def zmien_tytul_sesji(sil, wid: str, tytul: str) -> None:
        n = nazwy()
        for c in sil.db.czlonkowie(wid):
            sid = c.get("sesja_tip") or c.get("sesja_id")
            if not sid:
                continue
            t = f"Jarvo · {tytul[:60]} · {n.get(c['agent'], c['agent'])}{' · nadzór' if c.get('rola') == 'nadzor' else ''}"
            try:
                await sil.brama.zmien_sesje(c["agent"], sid, title=t)
            except sil.m.brama.BladBramy as e:
                log(f"jarvo-hq: tytuł sesji {c['agent']}/{sid} bez zmiany ({e.kod})")

    @trasa("PATCH", "/rozmowy/{wid}")
    @obsluga
    async def zmien_rozmowe(wid: str, request: Request):
        sil = s()
        await watek_lub_404(sil, wid)
        body = await czytaj_cialo(request, ZmianaWatkuBody)

        async def _r():
            pola: dict[str, Any] = {}
            if body.tytul is not None:
                tytul = " ".join(body.tytul.split())
                if not tytul:
                    raise BladTrasy(422, "zle_dane", "Tytuł nie może być pusty.", "The title cannot be empty.")
                pola.update(tytul=tytul, tytul_zrodlo="wlasciciel")
            if body.przypiety is not None:
                pola["przypiety"] = int(body.przypiety)
            if body.archiwum is not None:
                if body.archiwum and (sil.db.watek(wid) or {}).get("rozmowca"):
                    raise BladTrasy(409, "rozmowca", "Rozmowy z rozmówcą nie da się zarchiwizować.",
                                    "A partner conversation cannot be archived.")
                if body.archiwum:
                    await porzadek_pracy(sil, wid, body.praca)
                pola["archiwum"] = int(body.archiwum)
            w = sil.db.zmien(wid, **pola)
            if "tytul" in pola:
                sil.rejestr.zadanie(zmien_tytul_sesji(sil, wid, pola["tytul"]))
            hub.nadaj("watek.zmiana", {"watek": przebiegi.watek_krotki(w)})
            return {"watek": watek_pelny(sil, w)}

        return await sil.wykonaj(_r())

    async def usun_probe(sil, wid: str, praca: str | None) -> None:
        """Na pętli silnika. `usuniety_at` na czas usuwania zatrzymuje wysyłkę, kolejkę i budzenia tego wątku; gdy coś
        zostało, próba wraca na listę."""
        sil.db.usun(wid)
        try:
            await porzadek_pracy(sil, wid, praca)
            await m.rozmowy.proba.usun(sil, wid, inbox)
        except BaseException as e:
            w = sil.db.przywroc(wid)
            if w is not None:
                hub.nadaj("watek.zmiana", {"watek": przebiegi.watek_krotki(w)})
            if not isinstance(e, m.rozmowy.proba.Nieudane):
                raise
            log(f"jarvo-hq: rozmowa próbna {wid} zostaje: {e.kod}")
            raise BladTrasy(503, "slady", "Nie usunięto całej rozmowy próbnej. Spróbuj jeszcze raz za chwilę.",
                            "The trial conversation was not fully deleted. Try again in a moment.") from e
        sil.db.usun(wid, trwale=True)
        hub.nadaj("watek.usuniety", {"id": wid, "trwale": True})

    @trasa("DELETE", "/rozmowy/{wid}", status_code=204)
    @obsluga
    async def usun_rozmowe(wid: str, trwale: int = 0, praca: str = ""):
        sil = s()
        w = await watek_lub_404(sil, wid)
        if w.get("rozmowca"):
            raise BladTrasy(409, "rozmowca", "Rozmowy z rozmówcą nie da się usunąć.", "A partner conversation cannot be deleted.")
        if praca not in ("", "zatrzymaj", "zostaw"):
            raise BladTrasy(422, "zle_dane", "Nieznany wybór pracy.", "Unknown work choice.")
        if m.rozmowy.proba.watek(wid):
            if praca == "zostaw":
                raise BladTrasy(422, "zle_dane", "Rozmowa próbna znika razem ze swoją pracą.",
                                "A trial conversation is deleted together with its work.")
            await sil.wykonaj(jednorazowo(("usun", wid), lambda: usun_probe(sil, wid, praca or None)))
            return Response(status_code=204)

        async def _r():
            await porzadek_pracy(sil, wid, praca or None)
            sesje = sil.db.usun(wid, trwale=bool(trwale))
            if trwale:
                for x in sesje:
                    if x.get("przypieta"):
                        try:
                            await sil.brama.zmien_sesje(x["agent"], x["sesja_id"], pinned=False)
                            sil.db.ustaw_przypieta(x["agent"], x["sesja_id"], False)
                        except sil.m.brama.BladBramy:
                            pass
            hub.nadaj("watek.usuniety", {"id": wid, "trwale": bool(trwale)})

        await sil.wykonaj(_r())
        return Response(status_code=204)

    @trasa("POST", "/rozmowy/{wid}/przywroc")
    @obsluga
    async def przywroc_rozmowe(wid: str):
        sil = s()
        if (await watek_lub_404(sil, wid)).get("proba"):      # próba nie ma kosza
            raise BladTrasy(409, "proba", "Rozmowa próbna nie ma kosza.", "A trial conversation has no trash.")

        async def _r():
            w = sil.db.przywroc(wid)
            hub.nadaj("watek.zmiana", {"watek": przebiegi.watek_krotki(w)})
            return {"watek": watek_pelny(sil, w)}

        return await sil.wykonaj(_r())

    @trasa("POST", "/rozmowy/{wid}/przeczytane", status_code=204)
    @obsluga
    async def przeczytane(wid: str, request: Request):
        sil = s()
        await watek_lub_404(sil, wid)
        body = await czytaj_cialo(request, PrzeczytaneBody)

        async def _r():
            sil.db.przeczytane(wid, min(float(body.do_at), zegar() + 60))
            hub.nadaj("watek.zmiana", {"watek": przebiegi.watek_krotki(sil.db.watek(wid))})

        await sil.wykonaj(_r())
        return Response(status_code=204)

    @trasa("GET", "/rozmowy/{wid}/os")
    @obsluga
    async def os_rozmowy(wid: str, request: Request, przed: str = "", po: str = "", trwa: str = "", limit: int = 80):
        tylko_ta_strona(request)
        sil = s()
        await watek_lub_404(sil, wid)

        def strona() -> bytes | None:
            # oś liczona i kodowana do JSON w wątku puli: pętla panelu nie stoi na kodowaniu całej strony
            try:
                os_ = m.scalanie.os_watku(
                    sil.db, sil.czytnik, wid, przed=przed or None, po=po or None, limit=limit, budzenia=m.budzenia,
                    trwa=[int(n) for n in trwa.split(",") if n.isdecimal()],
                    etykieta=core.tool_label, utajnij=ochrona.utajnij, plik=plik, omp_os=lambda r: omp_os(sil, r))
            except ValueError:
                return None
            m.scalanie.ponowienia_strony(sil.db, wid, os_, lambda p: sil.rejestr.widok(p, tekst=False))
            return json.dumps(os_, ensure_ascii=False, allow_nan=False, separators=(",", ":")).encode("utf-8")

        tresc = await asyncio.to_thread(strona)
        if tresc is None:
            raise BladTrasy(422, "zly_kursor", "Zły kursor osi czasu.", "Bad timeline cursor.")
        return Response(tresc, media_type="application/json")

    @trasa("POST", "/rozmowy/{wid}/odmowa-platnosci")
    @obsluga
    async def odmowa_platnosci(wid: str, request: Request):
        return await decyzja_platnosci(wid, request, odmowa=True)

    @trasa("POST", "/rozmowy/{wid}/zgoda-platnosci")
    @obsluga
    async def zgoda_platnosci(wid: str, request: Request):
        return await decyzja_platnosci(wid, request, odmowa=False)

    async def decyzja_platnosci(wid: str, request: Request, *, odmowa: bool):
        """Kliknięcie właściciela pod prośbą agenta `[[zgoda-platnosc: kwota | domena]]`: jedyna droga zgody na
        płatność (komputer/zgoda_karty.py). Zgodę dostaje tylko prośba, która naprawdę stoi w wiadomości agenta
        w tej rozmowie; jedna prośba to najwyżej jedna zgoda."""
        sil = s()
        await watek_lub_404(sil, wid, kosz=False)
        body = await czytaj_cialo(request, ZgodaPlatnosciBody)
        try:
            return await sil.wykonaj(rozstrzygnij_platnosc(sil, wid, body, odmowa))
        except sqlite3.Error as e:
            raise niepotwierdzony_zapis() from e

    def niepotwierdzony_zapis() -> BladTrasy:
        return BladTrasy(503, "zapis_wysylki", "Nie potwierdzono zapisu wiadomości. Sprawdź rozmowę.",
                         "Message storage was not confirmed. Check the conversation.")

    def blad_zgody(e: Exception, odmowa: bool) -> BladTrasy:
        zk = zgoda_karty()
        if isinstance(e, zk.RozstrzygnietaProsba):
            return BladTrasy(409, "rozstrzygnieta_prosba",
                             "Zgoda została już użyta. Sprawdź wynik płatności." if odmowa else "Ta prośba została odrzucona.",
                             "Approval already used. Check payment status." if odmowa else "This request was declined.")
        if isinstance(e, zk.NieaktualnaProsba):
            return BladTrasy(409, "stara_prosba", "Prośba wygasła. Poproś agenta o aktualną kwotę i sklep.",
                             "Request expired. Ask the agent to confirm the current amount and merchant.")
        return BladTrasy(409, "zapis_zgody", "Nie można potwierdzić zapisu zgody. Nie ponawiaj płatności.",
                         "Cannot confirm approval storage. Do not retry the payment.")

    def zmiana_rozmowy() -> BladTrasy:
        return BladTrasy(409, "zmiana_rozmowy", "Po kliknięciu zmieniła się rozmowa. Nie przekazano zakupu.",
                         "The conversation changed after approval. Purchase not forwarded.")

    zamki_platnosci: weakref.WeakKeyDictionary = weakref.WeakKeyDictionary()     # pętla silnika → zamek decyzji

    odmowy = Counter()

    @contextlib.asynccontextmanager
    async def kolej_decyzji(prosba, odmowa):
        # Zanim odmowa dostanie zamek, trwające przygotowanie musi już widzieć, że nie wolno ogłaszać zgody.
        if odmowa:
            odmowy[prosba] += 1
        try:
            async with zamki_platnosci.setdefault(asyncio.get_running_loop(), asyncio.Lock()):
                yield
        finally:
            if odmowa:
                odmowy[prosba] -= 1
                if not odmowy[prosba]:
                    del odmowy[prosba]

    async def rozstrzygnij_platnosc(sil, wid: str, body: ZgodaPlatnosciBody, odmowa: bool) -> dict:
        """Na pętli silnika, jedna decyzja naraz i do końca także po zerwanym połączeniu."""
        chce = {"kwota": " ".join(body.kwota.split()), "odbiorca": body.odbiorca.strip().lower()}
        prosba = (asyncio.get_running_loop(), wid, body.pozycja, chce["kwota"], chce["odbiorca"])
        async with kolej_decyzji(prosba, odmowa):
            zk = zgoda_karty()
            w = sprawdz_watek(sil.db.watek(wid), kosz=False)
            adresat = adresat_rozmowcy(sil, w) or w.get("koordynator") or "jarvo"
            slad = _slad_klikniecia(f"{wid}:{body.pozycja}", adresat, **chce)
            decyzja = await asyncio.to_thread(zapisz_decyzje, sil, wid, body.pozycja, chce, adresat, slad, odmowa)
            if decyzja is None:
                raise BladTrasy(404, "brak_prosby", "W tej rozmowie nie ma takiej prośby agenta o zgodę na płatność.",
                                "There is no such payment request from the agent in this conversation.")
            zgoda, nowa = decyzja
            if odmowa:
                sil.db.usun_meta(slad)
                msg = WyslijBody(klucz="nie_" + zgoda["id"],
                                 tekst=f"Nie zgadzam się na płatność: {zgoda['kwota']}, {zgoda['odbiorca']}.")
                prz = przygotuj_wysylke(msg, w.get("koordynator") or "jarvo", adresat)
                wynik = await wyslij_na_silniku(sil, wid, msg, prz)
                return {"odmowa": True, "wpis": wynik["wpis"]["id"]}
            przekazanie = {"koniec": "", "nowa": zgoda if nowa else None, "zapisana": False, "prosba": prosba}
            try:
                przekazanie["koniec"] = sil.db.meta(slad) or ""
                wynik = await przekaz_zgode(sil, wid, w, zgoda, adresat, przekazanie)
            except Exception:
                # Wpis w rozmowie znaczy, że agent dostał zgodę. Gdy bazy nie da się o to zapytać, przepada tylko
                # zgoda z tego kliknięcia: wcześniejszą agent zwykle już ma.
                try:
                    agent_dostal = przekazanie["zapisana"] or sil.db.wpis_po_kluczu(wid, zgoda["id"]) is not None
                except sqlite3.Error:
                    agent_dostal = not nowa
                if not agent_dostal:
                    try:
                        await asyncio.to_thread(zk.wycofaj_zgode_platnosci, sil.home, zgoda["id"])
                    except (OSError, ValueError) as e:
                        raise blad_zgody(e, odmowa) from e
                    try:
                        sil.db.usun_meta(slad)
                    except sqlite3.Error as e:      # bez zgody w rejestrze ślad niczego nie odtworzy
                        log(f"jarvo-hq: ślad kliknięcia płatności został w bazie: {type(e).__name__}")
                raise
            sil.db.usun_meta(slad)
            if not wynik["przebiegi"]:
                raise BladTrasy(409, "brak_pracy", "Agent nie dostał zadania. Sprawdź rozmowę przed zakupem.",
                                "The agent did not get the task. Check the conversation before purchasing.")
            return {"zgoda": {k: zgoda.get(k) for k in ("id", "kwota", "odbiorca", "wazna_do", "uzyta_at")},
                    "wpis": wynik["wpis"]["id"], "przebiegi": [p["id"] for p in wynik["przebiegi"]]}

    def zapisz_decyzje(sil, wid: str, pozycja: str, chce: dict, adresat: str, slad: str,
                       odmowa: bool) -> tuple[dict, bool] | None:
        """(decyzja, nowa) albo None, gdy takiej prośby nie ma. Odmowa jest od razu w rejestrze, nowa zgoda jeszcze nie."""
        zk = zgoda_karty()
        # Przed odczytem osi: wiadomość, której ten odczyt nie zobaczy, zmieni koniec i zatrzyma zgodę w zapisie wysyłki.
        koniec = sil.db.koniec_watku(wid)
        os_ = m.scalanie.os_watku(sil.db, sil.czytnik, wid, limit=m.scalanie.LIMIT_MAKS, budzenia=m.budzenia,
                                  etykieta=core.tool_label, utajnij=ochrona.utajnij, plik=plik,
                                  omp_os=lambda r: omp_os(sil, r))
        nowsza_wiadomosc = False
        for poz in reversed(os_["pozycje"]):
            if poz.get("rodzaj") == "agent" and poz.get("id") == pozycja:
                break
            if poz.get("rodzaj") == "wlasciciel":
                nowsza_wiadomosc = True
        else:
            return None
        if zk.prosba_platnosci(poz.get("tekst")) != chce:
            return None
        zrodlo = f"{wid}:{pozycja}"
        pola = {**chce, "zrodlo": zrodlo, "prosba_at": poz.get("ts") or 0, "adresat": adresat}
        if odmowa:
            try:
                return zk.zapisz_zgode_platnosci(sil.home, **pola, odmowa=True), False
            except (OSError, ValueError) as e:
                raise blad_zgody(e, odmowa) from e
        if zk.posrednik(chce["odbiorca"]):
            raise BladTrasy(409, "brak_sprzedawcy",
                            "To domena pośrednika płatności. Agent musi podać domenę sklepu. Nie udzielono zgody.",
                            "This is a payment processor. Request a new approval with the merchant domain. No approval granted.")
        try:
            if zk.zgoda_ze_zrodla(sil.home, zrodlo) is None:
                # Stare okno może nadal pokazywać przycisk po nowszej wiadomości właściciela. Ponowienie zapisanego
                # kliknięcia zwraca dotychczasowy wynik i liczy zmiany od pierwszego.
                if nowsza_wiadomosc:
                    if sil.db.koniec_watku(wid) != koniec:
                        raise zmiana_rozmowy()
                    raise zk.NieaktualnaProsba("Po prośbie wpłynęła wiadomość właściciela")
                sil.db.ustaw_meta(slad, koniec)
            return zk.przygotuj_zgode_platnosci(sil.home, **pola)
        except (zk.RozstrzygnietaProsba, zk.NieaktualnaProsba) as e:
            sil.db.usun_meta(slad)
            raise blad_zgody(e, odmowa) from e
        except (OSError, ValueError, sqlite3.Error) as e:
            raise blad_zgody(e, odmowa) from e

    async def przekaz_zgode(sil, wid: str, w: dict, zgoda: dict, adresat: str, przekazanie: dict) -> dict:
        """Wiadomość ze zgodą i jej przebieg. Ponowienie trafia do tego samego wpisu i przebiegu."""
        wynik = powtorka(sil, wid, zgoda["id"])
        if wynik and wynik["przebiegi"]:
            return wynik
        aktywna = przekazanie["nowa"] is not None or \
            await asyncio.to_thread(zgoda_karty().zgoda_platnosci, sil.home, zgoda["odbiorca"]) == zgoda
        if not aktywna or not zgoda.get("zlecenie") or zgoda["uzyta_at"] is not None or zgoda["wazna_do"] <= time.time():
            raise BladTrasy(409, "zgoda_nieaktywna", "Nie potwierdzono aktywnej zgody. Sprawdź wynik zakupu.",
                            "No active approval confirmed. Check the purchase status.")
        if adresat != zgoda.get("adresat", adresat):
            raise BladTrasy(409, "inny_adresat", "Zmienił się adresat zadania.", "The recipient has changed.")
        msg = WyslijBody(klucz=zgoda["id"], tekst=_tekst_zgody(zgoda))
        prz = przygotuj_wysylke(msg, w.get("koordynator") or "jarvo", adresat)
        prz["czat"] = bool(w.get("czat") and not w.get("rozmowca"))
        if wynik is None:
            return await _wyslij_na_silniku(sil, wid, msg, {**prz, "zgoda": przekazanie})
        # Awaria po INSERT wpisu i przed INSERT przebiegu. Odtwarzamy tylko brakujące zlecenie.
        if odmowy[przekazanie["prosba"]]:
            raise blad_zgody(zgoda_karty().RozstrzygnietaProsba(), False)
        wpis = wynik["wpis"]
        if wpis["tekst"] == msg.tekst and wpis["adresaci"] == prz["adresaci"] and len(prz["adresaci"]) == 1:
            p = sil.rejestr.zlec(watek_id=wid, wpis_id=wpis["id"], agent=prz["adresaci"][0],
                                 prosba=msg.tekst, czat=prz["czat"])
            wynik["przebiegi"] = [p]
        return wynik

    @trasa("GET", "/rozmowy/{wid}/krok")
    @obsluga
    async def krok_rozmowy(wid: str, request: Request, ref: str = "", wiecej: int = 0):
        """Jeden krok osi rozwinięty w panelu: dane czytane dopiero teraz (oś ich nie niesie)."""
        tylko_ta_strona(request)
        sil = s()
        w = await watek_lub_404(sil, wid)
        praca, _, adres = ref[2:].partition("~") if ref.startswith("p:") else ("", "", ref)
        try:
            rodzaj, czesci = m.scalanie.czytaj_ref(adres)
        except ValueError:
            raise BladTrasy(404, "brak", "Nie ma takiego kroku.", "No such step.") from None

        def zbierz() -> dict | None:
            if praca:                              # krok z podglądu podagenta albo osobnego agenta
                zrodlo = zrodlo_pracy(sil, w["id"], praca)
                if rodzaj != "o" or not zrodlo or "sesja" not in zrodlo:
                    return None
                surowy = czytaj_podglad(zrodlo["sesja"], m.czytnik_omp.szczegoly, *czesci)
            elif rodzaj == "o":                    # krok sesji omp rozmówcy tego wątku
                czyt = getattr(m, "czytnik_omp", None)
                r = sil.db.rozmowca_watku(w["id"]) if w.get("zaplecze") == "omp" else None
                plik_ = plik_omp(sil, r)[0] if r and czyt is not None else None
                surowy = czyt.szczegoly(plik_, *czesci) if plik_ else None
            else:                                  # krok członka Hermesa: tylko sesje tego wątku
                agent, rola, wywolanie = czesci
                sesje = [x["sesja_id"] for x in sil.db.sesje_watku(w["id"], agent=agent, rola=rola)]
                if not sesje:
                    return None
                try:
                    linia = sil.czytnik.linia(agent, sesje)
                except (ValueError, RuntimeError, sqlite3.Error):
                    return None
                surowy = m.scalanie.krok_hermesa(linia, wywolanie)
            if surowy is None:
                return None
            return m.scalanie.widok_kroku(surowy, utajnij=ochrona.utajnij_krok, poufny=ochrona.poufny_krok,
                                          wiecej=bool(wiecej))

        krok = await asyncio.to_thread(zbierz)
        if krok is None:
            raise BladTrasy(404, "brak", "Nie ma takiego kroku.", "No such step.")
        return {"krok": {**krok, "ref": ref}}

    podgladany = None                             # tylko ostatnio oglądany transkrypt podagenta
    blokada_podgladu = threading.Lock()

    def czytaj_podglad(plik_, czytaj, *args):
        nonlocal podgladany
        with blokada_podgladu:
            if podgladany is not None and podgladany != plik_:
                m.czytnik_omp.zapomnij(podgladany)
            podgladany = plik_
            return czytaj(plik_, *args)

    def zrodlo_pracy(sil, wid: str, ident: str) -> dict | None:
        r = sil.db.rozmowca_watku(wid)
        czujnik = sil.rozmowcy.podagenci
        return czujnik.zrodlo(r["klucz"], ident) if r and czujnik is not None else None

    def podglad_sesji(ident: str, plik_: str) -> dict:
        """Kroki i wiadomości podagenta w kształcie osi; adres kroku niesie identyfikator wiersza listy."""
        os_ = czytaj_podglad(plik_, m.czytnik_omp.os_sesji)
        pozycje = m.scalanie.pozycje_omp({"klucz": "s:"}, os_, ochrona.utajnij_krok)
        for x in pozycje:
            x.pop("_i", None)
            if x.get("tekst"):
                x["tekst"] = ochrona.utajnij_krok(x["tekst"])
            for k in x.get("kroki") or ():
                if k.get("ref"):
                    k["ref"] = f"p:{ident}~{k['ref']}"
        return {"rodzaj": "sesja", "pozycje": pozycje}

    @trasa("GET", "/rozmowy/{wid}/praca/{ident}")
    @obsluga
    async def podglad_pracy(wid: str, ident: str, request: Request):
        """Otwarty wiersz listy prac rozmówcy omp: kroki agenta albo zlecenie, log i odpowiedź pomocnika."""
        tylko_ta_strona(request)
        sil = s()
        await watek_lub_404(sil, wid)

        def zbierz() -> dict | None:
            zrodlo = zrodlo_pracy(sil, wid, ident)
            if not zrodlo:
                return None
            return podglad_sesji(ident, zrodlo["sesja"]) if "sesja" in zrodlo \
                else m.podagenci_omp.podglad_programu(zrodlo, ochrona.utajnij_krok)

        d = await asyncio.to_thread(zbierz)
        if d is None:
            raise BladTrasy(404, "brak", "Tej pracy nie ma już na liście.", "This job is no longer on the list.")
        return d

    @trasa("POST", "/rozmowy/{wid}/obudz")
    @obsluga
    async def obudz_sesje(wid: str, request: Request):
        """Właściciel otworzył rozmowę z sesją omp albo zaczął w niej pisać: jej proces ma czekać, zanim naciśnie
        „Wyślij”. Brak sesji to nie błąd, bo wiadomość i tak pójdzie, najwyżej wolniej."""
        sil = s()
        await watek_lub_404(sil, wid)

        def obudz() -> bool:
            r = sil.db.rozmowca_watku(wid)
            w = sil.rozmowcy.wpisy_omp().get(r["cel"]) if r and r["zaplecze"] == "omp" else None
            if w is None or w.blad:
                return False
            m.omp_sesje.przygotuj(w)
            return True

        return {"sesja": await asyncio.to_thread(obudz)}

    async def delegacje_watku(sil, wid: str) -> list[dict]:
        """Zarówno lista prac, jak i dziennik wymagają zlecenia z tej rozmowy."""
        przebiegi = await asyncio.to_thread(sil.db.przebiegi_watku_z_podagentami, wid,
                                            zegar() - m.obserwator.PODAGENCI_OKNO_S)
        for p in przebiegi:
            p["kroki"] = sil.rejestr.kroki_delegacji(p)
        return przebiegi

    @trasa("GET", "/rozmowy/{wid}/podagenci")
    @obsluga
    async def podagenci_watku(wid: str, request: Request):
        """Podagenci w tle wątku: delegacje ze stanem każdego zadania (panel odpytuje, dopóki któraś trwa)."""
        tylko_ta_strona(request)
        sil = s()
        await watek_lub_404(sil, wid)
        przeb = await delegacje_watku(sil, wid)
        delegacje = await asyncio.to_thread(m.obserwator.delegacje_przebiegow, sil.home, przeb,
                                            utajnij=ochrona.utajnij)
        for d in delegacje:
            d["watek_id"] = wid
        return {"delegacje": delegacje}

    @trasa("GET", "/rozmowy/{wid}/podagenci/{did}/{nr}")
    @obsluga
    async def dziennik_podagenta(wid: str, did: str, nr: str, request: Request):
        """Koniec dziennika jednego podagenta (`task-<nr>.log`); tylko delegacja z kroków tego wątku."""
        tylko_ta_strona(request)
        sil = s()
        await watek_lub_404(sil, wid)
        nie_ma = BladTrasy(404, "brak", "Nie ma takiego podagenta.", "No such subagent.")
        if not m.obserwator.DELEGACJA.fullmatch(did or "") or not re.fullmatch(r"\d{1,4}", nr or ""):
            raise nie_ma
        agent = next((p["agent"] for p in await delegacje_watku(sil, wid)
                      if did in m.obserwator.DELEGACJA.findall(str(p.get("kroki") or ""))), None)
        katalog = m.obserwator.katalog_delegacji(sil.home, agent or "", did)
        linie = await asyncio.to_thread(m.obserwator.ogon_dziennika, katalog, int(nr)) if katalog else None
        if linie is None:
            raise nie_ma
        return {"linie": ochrona.utajnij("\n".join(linie)).split("\n") if linie else []}

    def md_watku(sil, w: dict, en: bool) -> str:
        """Cała rozmowa jako Markdown (najwyżej EKSPORT_STRON stron osi, z jednego odczytu historii)."""
        stan = {}
        pozycje = m.scalanie.pozycje_eksportu(
            sil.db, sil.czytnik, w["id"], limit=EKSPORT_STRON * m.scalanie.LIMIT_MAKS, budzenia=m.budzenia,
            etykieta=core.tool_label, utajnij=ochrona.utajnij, plik=plik, stan=stan,
            omp_os=lambda r: omp_os(sil, r, eksport=True))
        return eksport_md(w.get("tytul") or "", pozycje, nazwy(), teraz=zegar(), utajnij=ochrona.utajnij,
                          czat=bool(w.get("czat")), en=en, **stan)

    def plik_md(sil, w: dict) -> Response:
        en = sil.angielski()
        tresc = md_watku(sil, w, en)
        return Response(tresc.encode("utf-8"), media_type="text/markdown; charset=utf-8", headers={
            "Content-Disposition": f'attachment; filename="{nazwa_pliku_eksportu(w.get("tytul") or "", en=en)}"',
            "Cache-Control": "no-store", "X-Content-Type-Options": "nosniff"})

    @trasa("GET", "/rozmowy/{wid}/eksport")
    @obsluga
    async def eksport_rozmowy(wid: str, request: Request):
        """Cała rozmowa jako plik Markdown do pobrania."""
        tylko_ta_strona(request)
        sil = s()
        w = await watek_lub_404(sil, wid)
        return await asyncio.to_thread(plik_md, sil, w)

    def archiwum_eksportu(sil, watki: list[dict]):
        """ZIP z plikiem Markdown na rozmowę w pliku tymczasowym (na dysku, nie w pamięci; znika po zamknięciu):
        rozmowa po rozmowie, więc w pamięci jest naraz tylko jedna."""
        plik_zip = tempfile.TemporaryFile()
        try:
            en = sil.angielski()
            with zipfile.ZipFile(plik_zip, "w", zipfile.ZIP_DEFLATED) as z:
                for w, nazwa in zip(watki, nazwy_plikow_eksportu([w.get("tytul") or "" for w in watki], en=en)):
                    z.writestr(nazwa, md_watku(sil, w, en).encode("utf-8"))
            rozmiar = plik_zip.tell()
            plik_zip.seek(0)
            return plik_zip, rozmiar, en
        except BaseException:
            plik_zip.close()
            raise

    def kawalki(plik_zip):
        try:
            while kawalek := plik_zip.read(EKSPORT_KAWALEK):
                yield kawalek
        finally:
            plik_zip.close()

    @trasa("GET", "/eksport/rozmowy")
    @obsluga
    async def eksport_wielu(request: Request):
        """Wybrane rozmowy jednym pobraniem (Ustawienia › Eksport): `rozmowcy=<klucz>,…` (stałe wątki rozmówców),
        `agenci=<profil>,…` (zwykłe wątki z nimi), `pozostale=1` (wszystkie zwykłe wątki). Jedna rozmowa = plik .md
        jak `GET /rozmowy/{id}/eksport`, więcej = ZIP z plikiem .md na rozmowę, wysyłany z pliku tymczasowego kawałkami."""
        tylko_ta_strona(request)
        sil = s()
        q = request.query_params
        lista = lambda k: {x.strip() for x in (q.get(k) or "").split(",") if x.strip()}   # noqa: E731
        osoby, profile, reszta = lista("rozmowcy"), lista("agenci"), q.get("pozostale") == "1"
        if not (osoby or profile or reszta):
            raise BladTrasy(422, "pusto", "Wybierz rozmowy do eksportu.", "Select conversations to export.")
        watki = await asyncio.to_thread(watki_eksportu, sil.db, rozmowcy=osoby, agenci=profile, pozostale=reszta)
        if not watki:
            return Response(status_code=204, headers={"Cache-Control": "no-store"})
        if len(watki) == 1:
            return await asyncio.to_thread(plik_md, sil, watki[0])
        plik_zip, rozmiar, en = await asyncio.to_thread(archiwum_eksportu, sil, watki)
        prefiks = "jarvo-conversations" if en else "rozmowy-jarvo"
        nazwa = f"{prefiks}-{time.strftime('%Y-%m-%d', time.localtime(zegar()))}.zip"
        return StreamingResponse(kawalki(plik_zip), media_type="application/zip", headers={
            "Content-Disposition": f'attachment; filename="{nazwa}"', "Content-Length": str(rozmiar),
            "Cache-Control": "no-store", "X-Content-Type-Options": "nosniff"})

    @trasa("GET", "/agenci")
    @obsluga
    async def lista_agentow(request: Request):
        """Agenci aplikacji (flota, z `JARVO_E2E=1` także testowi): nazwy, uchwyty i aliasy wzmianek, opisy."""
        tylko_ta_strona(request)
        return {"agenci": await asyncio.to_thread(agenci.lista)}

    # ------------------------------------------------------------------------------------------- rozmówcy
    def plik_omp(sil, r: dict) -> tuple[Path | None, Any, str | None]:
        """Plik sesji i jego wpis z tej samej wersji konfiguracji (także dla tur innych silników)."""
        omp = getattr(m, "omp_sesje", None)
        if omp is None:
            return None, None, "brak czytnika"
        w = omp.wpisy(sil.home).get(r["cel"])
        if w is None or w.blad:
            return None, None, (w.blad if w is not None else "brak wpisu")
        plik_ = omp.plik_sesji(w)
        return (plik_, w, None) if plik_ else (None, None, "brak pliku sesji")

    def omp_os(sil, r: dict, *, eksport: bool = False) -> dict:
        """Oś sesji omp rozmówcy (czytnik_omp.os_sesji, tylko odczyt, bez wyników narzędzi)."""
        czyt = getattr(m, "czytnik_omp", None)
        if czyt is None:
            return {"blad": "brak czytnika"}
        plik_, w, blad_ = plik_omp(sil, r)
        if not plik_:
            return {"blad": blad_}
        obce = m.omp_sesje.obce_tury(w) if hasattr(m.omp_sesje, "obce_tury") else []
        if eksport:
            return czyt.os_sesji(plik_, ostatnie=None, obce=obce)
        return czyt.os_sesji(plik_, obce=obce) if obce else czyt.os_sesji(plik_)

    def adresat_rozmowcy(sil, w: dict) -> str | None:
        if not w.get("rozmowca"):
            return None
        r = sil.db.rozmowca(w["rozmowca"])
        if r is None or r.get("usuniety_at"):
            raise BladTrasy(409, "rozmowca", "Tego rozmówcy nie ma już w konfiguracji.", "This partner is no longer configured.")
        return r["cel"] if r["zaplecze"] == "hermes" else r["klucz"]

    @trasa("GET", "/rozmowcy")
    @obsluga
    async def lista_rozmowcow(request: Request):
        """Rozmówcy panelu (centrum §1): kolejność, stan, nieprzeczytane, wątek."""
        tylko_ta_strona(request)
        sil = s()
        return {"rozmowcy": await asyncio.to_thread(sil.rozmowcy.lista)}

    @trasa("PATCH", "/rozmowcy/{klucz}")
    @obsluga
    async def zmien_rozmowce(klucz: str, request: Request):
        """Kolejność rozmówcy."""
        sil = s()
        if not ROZMOWCA_RE.fullmatch(klucz):
            raise BladTrasy(404, "brak", "Nie ma takiego rozmówcy.", "No such partner.")
        body = await czytaj_cialo(request, ZmianaRozmowcyBody)

        async def _r():
            if sil.db.rozmowca(klucz) is None:
                raise BladTrasy(404, "brak", "Nie ma takiego rozmówcy.", "No such partner.")
            sil.db.zmien_rozmowce(klucz, kolejnosc=body.kolejnosc)
            lista = sil.rozmowcy.lista()
            hub.nadaj("rozmowcy.lista", {"rozmowcy": lista})
            return {"rozmowca": next((r for r in lista if r["klucz"] == klucz), None)}

        return await sil.wykonaj(_r())

    @trasa("POST", "/rozmowy/{wid}/wiadomosci", status_code=202)
    @obsluga
    async def wiadomosc(wid: str, request: Request):
        sil = s()
        w = await watek_lub_404(sil, wid, kosz=False)
        rez = sprawdz_tempo(request)                # przed czytaniem treści (do 7,6 MB); miejsce zarezerwowane
        nowy = False
        try:
            body = await czytaj_cialo(request, WyslijBody, maks=CIALO_WYSYLKI_MAKS)
            podpis = await asyncio.to_thread(odcisk, body)
            jest = await asyncio.to_thread(powtorka, sil, wid, body.klucz)
            if jest is not None:                    # powtórzone żądanie: zapisana odpowiedź, bez walidacji i tempa
                sprawdz_powtorke(jest, body, podpis)
                return JSONResponse(jest, status_code=202)
            adresat = await asyncio.to_thread(adresat_rozmowcy, sil, w)
            prz = await asyncio.to_thread(przygotuj_wysylke, body, w.get("koordynator") or "jarvo", adresat,
                                          czat=bool(w.get("czat")))
            prz["odcisk"] = podpis
            prz["cytaty"] = await asyncio.to_thread(cytaty_z, sil, wid, body.tekst, prz["tresc"])
            wynik = await sil.wykonaj(wyslij_na_silniku(sil, wid, body, prz))
            nowy = bool(wynik.pop("_nowy", False))
            return JSONResponse(wynik, status_code=202)
        finally:
            if not nowy:
                oddaj_tempo(rez)

    # ------------------------------------------------------------------------------------------- przebiegi
    async def akcja(pid: str, fn, *, status: int = 200):
        sil = s()
        id_przebiegu(pid)

        async def _r():
            p = await fn(sil)
            return {"przebieg": sil.rejestr.widok(p)}

        wynik = await sil.wykonaj(_r())
        return JSONResponse(wynik, status_code=status) if status != 200 else wynik

    @trasa("GET", "/przebiegi/{pid}")
    @obsluga
    async def przebieg(pid: str, request: Request):
        tylko_ta_strona(request)

        async def _wez(sil):
            p = sil.db.przebieg(pid)
            if p is None:
                raise BladTrasy(404, "brak", "Nie ma takiej pracy.", "No such run.")
            return p
        return await akcja(pid, _wez)

    # karty pracy w wątku (karty.py, docs/HQ.md „Karty pracy”): stan przekazań z tablicy i sesji pracowników
    def _state_db(sil):
        def sciezka(profil: str):
            try:
                p = sil.czytnik.state_db(profil)
            except ValueError:
                return None
            return p if p.is_file() else None
        return sciezka

    @trasa("GET", "/karty")
    @obsluga
    async def karty_pracy(request: Request, id: str = ""):
        tylko_ta_strona(request)
        sil = s()
        stan = await asyncio.to_thread(m.karty.stan_kart, sil.home / "kanban.db", id.split(","),
                                       recenzent=agenci.recenzent(), state_db=_state_db(sil), etykieta=core.tool_label,
                                       utajnij=ochrona.utajnij)
        return {"karty": stan}

    @trasa("GET", "/karty/{tid}")
    @obsluga
    async def karta_pracy(tid: str, request: Request):
        """Rozwinięta karta: stan i przebieg pracy (kroki i wypowiedzi wykonawcy i sędziego)."""
        tylko_ta_strona(request)
        sil = s()
        if not m.karty.poprawne_id([tid]):
            raise BladTrasy(404, "brak", "Nie ma takiej karty.", "No such card.")
        db, sciezki = sil.home / "kanban.db", _state_db(sil)

        def zbierz():
            stan = m.karty.stan_kart(db, [tid], recenzent=agenci.recenzent(), state_db=sciezki, etykieta=core.tool_label,
                                     utajnij=ochrona.utajnij)
            if tid not in stan:
                return None
            return {**stan[tid], "przebieg": m.karty.przebieg(
                db, tid, recenzent=agenci.recenzent(), state_db=sciezki,
                wiadomosci=lambda p, sesja: core.read_session_messages(p, sesja)[1],
                aktywnosc=core.activity_from_messages, utajnij=ochrona.utajnij)}
        karta = await asyncio.to_thread(zbierz)
        if karta is None:
            raise BladTrasy(404, "brak", "Nie ma takiej karty.", "No such card.")
        return {"karta": karta}

    async def _stop(pid: str):
        return await akcja(pid, lambda sil: sil.rejestr.stop(pid), status=202)

    @trasa("POST", "/przebiegi/{pid}/stop", status_code=202)
    @obsluga
    async def stop(pid: str):
        return await _stop(pid)

    @trasa("POST", "/przebiegi/{pid}/zatrzymaj", status_code=202)
    @obsluga
    async def zatrzymaj(pid: str):
        return await _stop(pid)

    @trasa("POST", "/przebiegi/{pid}/anuluj")
    @obsluga
    async def anuluj(pid: str):
        return await akcja(pid, lambda sil: sil.rejestr.anuluj(pid))

    @trasa("POST", "/przebiegi/{pid}/wyslij")
    @obsluga
    async def wyslij_teraz(pid: str):
        return await akcja(pid, lambda sil: sil.rejestr.wyslij_teraz(pid))

    @trasa("POST", "/przebiegi/{pid}/wyslij-teraz")
    @obsluga
    async def wyslij_teraz_alias(pid: str):
        return await akcja(pid, lambda sil: sil.rejestr.wyslij_teraz(pid))

    @trasa("POST", "/przebiegi/{pid}/zgoda")
    @obsluga
    async def zgoda(pid: str, request: Request):
        body = await czytaj_cialo(request, ZgodaBody)
        return await akcja(pid, lambda sil: sil.rejestr.zgoda(pid, body.wybor, body.request_id))

    @trasa("POST", "/przebiegi/{pid}/dopisz")
    @obsluga
    async def dopisz(pid: str, request: Request):
        rez = sprawdz_tempo(request)
        nowy_wpis = []
        try:
            return await _dopisz_trasa(pid, request, nowy_wpis)
        finally:
            if not nowy_wpis:
                oddaj_tempo(rez)

    async def _dopisz_trasa(pid: str, request: Request, nowy_wpis: list) -> dict:
        body = await czytaj_cialo(request, DopiszBody)
        podpis = odcisk(body) if body.klucz and body.tekst else None
        cytaty = {}
        if body.tekst.strip():
            sil_ = s()
            praca_ = await asyncio.to_thread(sil_.db.przebieg, pid)
            if praca_:
                cytaty = await asyncio.to_thread(cytaty_z, sil_, praca_["watek_id"], body.tekst, body.tekst)

        async def _dopisz(sil, p: dict) -> dict:
            db, rej = sil.db, sil.rejestr
            wid = p["watek_id"]
            if body.klucz:                                # powtórzone żądanie (po zerwanym połączeniu): bez steera
                jest = db.wpis_po_kluczu(wid, body.klucz)
                if jest is not None:
                    dane = jest.get("dane") or {}
                    if (dane.get("dopisane_do") != pid or jest["tekst"] != body.tekst
                            or dane.get("odcisk_wysylki", podpis) != podpis):
                        raise BladTrasy(409, "klucz_zajety", "Ten klucz należy już do innej wiadomości.",
                                        "This key already belongs to another message.")
                    return next((q for q in db.przebiegi_watku(wid) if q.get("wpis_id") == jest["id"]), None) or p
            if not body.tekst.strip():
                raise BladTrasy(422, "zle_dane", "Nie ma czego dopisać.", "There is nothing to add.")
            if p["stan"] not in ("pracuje", "czeka_na_ture", "przyjety") or not (p.get("run_id") or p.get("zaplecze") == "omp"):
                raise BladTrasy(409, "nieaktywny", "Agent teraz nie pracuje.", "The agent is not working right now.")
            koord = (db.watek(wid) or {}).get("koordynator") or "jarvo"
            wpis = dict(rodzaj="wlasciciel", tekst=body.tekst, tresc=body.tekst, adresaci=[p["agent"]],
                        tryb="jarvo" if p["agent"] == koord else "bezposrednio",
                        dane={**cytaty.get("dane", {}), "dopisane_do": pid})
            prosba = cytaty["dla_agenta"](nazwy().get(p["agent"], p["agent"])) if cytaty else body.tekst
            if podpis:
                wpis["dane"]["odcisk_wysylki"] = podpis
            do_ogloszenia = []
            try:
                with db.zapis_wysylki():
                    w = db.dodaj_wpis(wid, **wpis, klucz=body.klucz)
                    if w.get("powtorzony"):
                        raise BladTrasy(409, "klucz_zajety", "Klucz innej wiadomości.", "Message key already in use.")
                    q = rej.zlec(watek_id=wid, wpis_id=w["id"], agent=p["agent"], rola=p["rola"],
                                 lancuch_id=p["lancuch_id"], prosba=prosba, po_zapisie=do_ogloszenia)
                    db.aktywnosc(wid, at=w["utworzony_at"], podglad=f"Ty: {cytaty.get('wlasne') or body.tekst}")
                    db.przeczytane(wid, w["utworzony_at"])
            except sqlite3.Error as e:
                raise BladTrasy(503, "zapis_wysylki", "Nie potwierdzono zapisu dopisku. Sprawdź rozmowę.",
                                "Follow-up storage was not confirmed. Check the conversation.") from e
            rej.zaznacz_ciecie(pid, w)
            hub.nadaj("watek.wpis", {"watek_id": wid, "wpis": w}, watek_id=wid)
            rej.oglos_zlecenia(wid, do_ogloszenia)
            nowy_wpis.append(w["id"])
            hub.nadaj("watek.zmiana", {"watek": przebiegi.watek_krotki(db.watek(wid))})
            return await rej.dopisz_zapisany(q, p)

        def _biezacy(sil) -> dict:
            p = sil.db.przebieg(pid)
            if p is None:
                raise BladTrasy(404, "brak", "Nie ma takiej pracy.", "No such run.")
            return p

        async def _dopisz_albo_kolejka(sil) -> dict:
            p = _biezacy(sil)                             # na nowo: mogliśmy czekać na żądanie z tym samym kluczem
            powtorka = body.klucz and (p.get("payload") or {}).get("klucz_dopisz") == body.klucz
            if powtorka or p["stan"] == "kolejka":
                if body.tekst:
                    raise BladTrasy(409, "klucz_zajety" if powtorka else "nieaktywny",
                                    "Wiadomość z kolejki można przekazać tylko bez dodatkowej treści.",
                                    "A queued message can only be forwarded without additional text.")
                return await sil.rejestr.dopisz_kolejke(pid, klucz=body.klucz)
            return await _dopisz(sil, p)

        async def _r(sil):
            p = _biezacy(sil)
            sprawdz_watek(sil.db.watek(p["watek_id"]), kosz=False)
            klucz = ("dopisz", p["watek_id"], body.klucz) if body.klucz else None
            return await jednorazowo(klucz, lambda: _dopisz_albo_kolejka(sil), dopisek=(pid, body.tekst))

        return await akcja(pid, _r)

    @trasa("POST", "/przebiegi/{pid}/ponow", status_code=202)
    @obsluga
    async def ponow(pid: str):
        return await akcja(pid, lambda sil: sil.rejestr.ponow(pid), status=202)

    # ------------------------------------------------------------------------------------------- strumień
    @trasa("GET", "/strumien")
    @obsluga
    async def strumien(request: Request, klient: str = "", watki: str = "", od: str = ""):
        tylko_ta_strona(request)
        if not ochrona.KLIENT_RE.fullmatch(klient or ""):
            raise BladTrasy(422, "zly_klient", "Brak identyfikatora karty przeglądarki.", "Missing browser client id.")
        ws = [w for w in (watki or "").split(",") if ochrona.WATEK_RE.fullmatch(w)][:200]
        kursor = request.headers.get("last-event-id") or od or None
        pol = hub.polacz(klient, ws, kursor)
        return StreamingResponse(pol.strumien(), media_type="text/event-stream",
                                 headers={"Cache-Control": "no-store", "X-Accel-Buffering": "no"})

    @trasa("POST", "/strumien/{klient}/subskrypcje", status_code=204)
    @obsluga
    async def subskrypcje(klient: str, request: Request):
        if not ochrona.KLIENT_RE.fullmatch(klient or ""):
            raise BladTrasy(422, "zly_klient", "Brak identyfikatora karty przeglądarki.", "Missing browser client id.")
        body = await czytaj_cialo(request, SubskrypcjeBody)
        ws = [w for w in body.watki if ochrona.WATEK_RE.fullmatch(w)]
        sesje = [x for x in body.sesje if ochrona.PROFIL_RE.fullmatch(str(x.get("profil", "")))
                 and ochrona.SESJA_RE.fullmatch(str(x.get("id", "")))]
        hub.subskrybuj(klient, watki=ws, panele=body.panele, sesje=sesje)
        return Response(status_code=204)

    return sciezki
