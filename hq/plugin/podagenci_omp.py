"""Podagenci sesji omp rozmówców (Operator, Kernel) i ich prace w tle na żywo w panelu (docs/HQ.md „Podagenci omp”).

Ślad omp na dysku (sprawdzony 28.11 na omp 19.2.1): sesja to `<sesje>/<znacznik>_<id>.jsonl`, jej podagenci (narzędzie
`task`, także w tle po końcu wywołania) leżą w katalogu o tej samej nazwie bez `.jsonl`: `<Nazwa>.jsonl` (transkrypt,
omp dopisuje linię przy każdym kroku i trzyma plik otwarty, dopóki podagent żyje), `<Nazwa>.md` (wynik) i pusty
`.<Nazwa>.jsonl.lock.os` (nikt go nie trzyma, zostaje po końcu: to nie jest stan). Stan podagenta wynika z wpisów
transkryptu, czytanych od ostatniego przeczytanego bajtu:

- `session_init` (`task`, `context`, `resolvedModel`) = zlecenie: jedno zdanie o robocie (opis_prac.py);
- `custom` `tool_execution_start` (`data.toolName`) = pracuje, narzędzie w toku (`faza: narzedzie`);
- `message` z rolą `toolResult`, `user`, `developer`, asystent ze `stopReason: toolUse` i `custom_message` (dopisek
  od rodzica) = pracuje, model myśli (`faza: model`);
- asystent ze `stopReason: stop` = gotowe po ostatnim `job_result` dla poleceń w tle (omp czeka ok. 7 min na dopiski, potem
  `session_exit` `dispose`), `aborted` = przerwany, `error` = błąd;
- `custom` `session_exit` (`kind`: normal | signal | process_exit) w trakcie pracy = przerwany (restart omp);
  wznowiony podagent (dopisek, omp po restarcie) dopisuje dalej, więc kolejny wpis pracy = znów pracuje.

Czas, kroki, zużycie i zdanie liczą się od bieżącego zlecenia: nowym jest wiadomość, która budzi podagenta po końcu,
a w trakcie pracy tylko nowa robota od rodzica. Całość od powstania podagenta niesie `razem`.

Proces omp zabity bez `session_exit` (kill -9, brak prądu) zostawiłby „pracuje” na zawsze. Czujnik zna proces, który
trzyma transkrypty otwarte (`/proc/<pid>/fd`): jego koniec widać od razu, a gdy nie jest znany, podagent milczący od
CISZA_S jest sprawdzany najwyżej raz na SPRAWDZ_S na katalog. Bez `/proc` (macOS) przerwany po BEZ_PROC_S ciszy.

Koszt (zmierzony, docs/HQ.md): tik bez zmian to `stat` katalogu podagentów i transkryptów „gorących” (pracuje albo
ruch w ostatnich GORACE_S) plus kawałek pozostałych (cały katalog obchodzony w ZIMNE_OBIEG_S: wznowiony stary
podagent też jest widoczny); nazwy z `scandir` tylko po zmianie mtime katalogu (nowy podagent) i w kolejnych tikach,
dopóki przegląd nie jest o ZIARNO_S późniejszy niż ta zmiana (mtime ma ziarno zegara systemu plików). Zmieniony
transkrypt = odczyt od ostatniego bajtu (pierwszy raz: ostatnie OKNO_START bajtów, a pracujący raz w całości, do
CALY_MAKS, żeby policzyć kroki i koszt). W całości parsowane są tylko odpowiedzi asystenta (zużycie i tekst, nigdy
myślenie), zlecenie i wiadomości od rodzica.

Prace w tle: wpisy `<skrzynka>/w-tle/<pid>.json` (`omp_sesje.pomocnicy`), czyli osobny `omp -p`, pomocnik innym
narzędziem (Gemini przez agy), kolejka, budowa, tunel. Resztę czujnik czyta z drzewa procesów: transkrypt i model
agenta, zlecenie, plik odpowiedzi, log, a przez pidfd koniec i kod wyjścia. Pomocnik uruchomiony przez kolejkę z tej
samej listy jest jej krokiem, a nie osobną pracą.

Końce agentów (nie programów) idą do rozmowy jako wpis systemowy `dane.typ` = `koniec_pracy`, raz: klucz wpisu niesie
sesję, nazwę i czas końca albo identyfikator pracy. `meta` bazy (`konce:<rozmówca>`) pamięta, od kiedy szukać, katalog
sesji i trwających agentów, więc końce z czasu, gdy panel nie działał, dopisze następny start.

Kontrakt dla panelu:

    Katalog(katalog).tik(teraz) -> bool       jeden katalog podagentów; True = widoczna lista się zmieniła
    Katalog.lista() -> list[dict]             [{nazwa, stan: pracuje|gotowe|przerwany|blad, faza: narzedzie|model|"",
                                               narzedzie, od, koniec, model?, poziom?, opis?, kroki?, zuzycie?, razem?,
                                               krok_at?, powtarza?}] pracujący i skończeni w ostatnich PO_KONCU_S
    Czujnik(hub, wpisy, plik_sesji).tik()     wszyscy rozmówcy omp (`s:<wpis>`, agenci.rozmowcy): zmiana listy =
                                               zdarzenie `rozmowca.podagenci` {klucz, podagenci, at}, koniec agenta =
                                               `rozmowca.koniec` {klucz, nazwa, stan, skrot, at}; woła go czujnik
                                               silnika co 0,15 s (silnik._czujnik_omp)
    Czujnik.stan(klucz) -> dict               {podagenci, podagenci_at} do GET /app i GET /rozmowcy (rozmowcy.lista);
                                               praca w tle ma też id, rodzaj: agent|program, teraz?, podglad
    Czujnik.zrodlo(klucz, id) -> dict | None  skąd czytać podgląd wiersza: {sesja} albo {log, jednostka, odpowiedz, …}
"""
from __future__ import annotations

import ctypes
import datetime
import importlib.util
import json
import math
import os
import re
import select
import stat
import struct
import subprocess
import sys
import time
from pathlib import Path
from typing import Callable

GORACE_S = 600.0            # pracuje albo transkrypt ruszony w tylu sekundach: `stat` w każdym tiku
ZIMNE_OBIEG_S = 1.0         # pozostałe transkrypty: kawałek na tik, cały katalog w tym czasie (wznowiony stary podagent)
PO_KONCU_S = 20.0           # skończony podagent zostaje na liście („gotowe”) tyle sekund
POMOCNICY_S = 2.0           # prace w tle (wpisy w-tle skrzynki): odczyt co tyle sekund
STARY_S = 6 * 3600.0        # przy pierwszym spojrzeniu ogon czytany tylko w transkryptach ruszonych w tym czasie
CISZA_S = 120.0             # pracuje, a transkrypt stoi tyle: czy proces omp jeszcze trzyma plik
SPRAWDZ_S = 60.0            # pełny przegląd procesów najwyżej raz na tyle (na katalog)
BEZ_PROC_S = 3 * 3600.0     # bez /proc: tyle ciszy w pracy = przerwany
ZIARNO_S = 2.0              # najgrubsze ziarno mtime katalogu (zegar Windows ok. 16 ms, HFS+ 1 s, FAT 2 s)
OKNO_START = 64 * 1024      # pierwszy odczyt (i po podmianie pliku): koniec transkryptu
OKNO_MAKS = 4 * 1024 * 1024  # najdłuższy odczyt naraz (przyrost większy = od nowa)
CALY_MAKS = 64 << 20        # większego transkryptu nie liczymy od początku: wiersz bez kroków i kosztu
GLOWA = 4096                # nagłówek `session` (czas startu) w pierwszych bajtach
PRZOD, TYL = 1024, 4096     # z linii tylko początek (typ, rola, narzędzie) i koniec (model, poziom)
POWTORZEN = 8               # tyle razy pod rząd to samo polecenie: podagent kręci się w kółko
ZWLOKA_S = 3.0              # przerwana tura, która w tym czasie rusza dalej, nie jest końcem pracy
ZAPAS_S = 600.0             # tyle wstecz od ostatniego zapisanego końca czujnik sprawdza po starcie
PONOW_S = 5.0               # po nieudanym zapisie końca następna próba
WYNIK_MAKS = 200_000        # znaków wyniku we wpisie rozmowy; dłuższy kończy się „…”
MLODA_S = 30.0              # świeża praca dopiero uruchamia swoje programy: drzewo procesów w każdym obiegu
SZUKAJ_CO_S = 10.0          # potem co tyle, dopóki nie znaleziono agenta
NA_KOD_S = 1.5              # kod wyjścia jest znany dopiero, gdy rodzic odbierze proces
NA_TRANSKRYPT_S = 30.0      # trwały błąd odczytu transkryptu nie trzyma skończonej pracy
WYREJESTROWANA_S = 10.0     # wpis zniknął, a proces żyje: tyle czekamy na jego koniec
DRZEWO_MAKS = 64
OGON_LOGU, PODGLAD_LOGU, PODGLAD_LINII = 4096, 256 * 1024, 400
ZLECENIE_MAKS = 20_000
PO_STARCIE_S = (20.0, 70.0)  # druga prośba jest dla skrzynki ze starym kodem, która przy pierwszej dopiero kończy
AGENCI = frozenset({"omp", "claude", "codex", "agy", "agyr", "grok", "jarvo-model"})
NAZWA_RE = re.compile(r"[A-Za-z][A-Za-z0-9_-]{0,63}")
POMIN = frozenset({"changes"})  # `changes.jsonl` w katalogu sesji to dziennik zmian plików, nie podagent
KONIEC = frozenset({"gotowe", "przerwany", "blad"})

_TYP = re.compile(rb'^\{"type": ?"([a-z_]+)"(?:, ?"customType": ?"([A-Za-z_]+)")?')
_ROLA = re.compile(rb'"message": ?\{"role": ?"([A-Za-z]+)"')
_NARZ = re.compile(rb'"toolName": ?"([A-Za-z0-9_.:-]{1,64})"')
_MODEL = re.compile(rb'"model": ?"([A-Za-z0-9_./:@-]{1,80})"')
_POZIOM = re.compile(rb'"thinkingLevel": ?"([a-z]{1,12})"')
_CZAS = re.compile(rb'"(?:timestamp|recordedAt)": ?"(\d{4}-\d\d-\d\dT[0-9:.]+Z?)"')
_OD_RODZICA = (b"Incoming IRC message from agent `Main`:", b'<irc from=\\"parent\\"')


def _obok(nazwa: str):
    """Moduł wtyczki `<nazwa>.py` (załadowany przez plugin_api jako jarvo_hq_<nazwa> albo z pliku obok)."""
    mod = sys.modules.get(f"jarvo_hq_{nazwa}")
    if mod is None:
        spec = importlib.util.spec_from_file_location(f"jarvo_hq_{nazwa}", Path(__file__).with_name(f"{nazwa}.py"))
        mod = importlib.util.module_from_spec(spec)
        sys.modules[f"jarvo_hq_{nazwa}"] = mod
        spec.loader.exec_module(mod)
    return mod


opis_prac = _obok("opis_prac")


def _epoka(surowy: bytes | None) -> float | None:
    if not surowy:
        return None
    try:
        t = datetime.datetime.fromisoformat(surowy.decode("ascii").replace("Z", "+00:00"))
    except ValueError:
        return None
    return (t if t.tzinfo else t.replace(tzinfo=datetime.timezone.utc)).timestamp()


def _kiedy(kawalek: bytes, ruch: float) -> float:
    c = _CZAS.search(kawalek)
    return (_epoka(c.group(1)) if c else None) or ruch


def _tekst(tresc, odstep: str = "\n") -> str:
    if isinstance(tresc, list):
        tresc = odstep.join(x["text"] for x in tresc if isinstance(x, dict) and x.get("type") == "text"
                            and isinstance(x.get("text"), str))
    return tresc.strip() if isinstance(tresc, str) else ""


def _tekst_bledu(blad: str) -> str:
    """Dostawca opakowuje powód w JSON („429 {"error":{"message":…}}”); właściciel ma zobaczyć samo zdanie."""
    i = blad.find("{")
    if i < 0:
        return blad
    try:
        d, _ = json.JSONDecoder().raw_decode(blad[i:])
    except ValueError:
        return blad
    w = d.get("error") if isinstance(d.get("error"), dict) else d
    return f"{blad[:i].strip()} {w['message']}".strip() if isinstance(w.get("message"), str) else blad


class Podagent:
    __slots__ = ("nazwa", "sciezka", "syg", "bajt", "stan", "faza", "narzedzie", "od", "koniec", "ruch", "glowa",
                 "zauwazony", "model", "poziom", "opis", "kroki", "zuzycie", "wynik", "pelny", "dalsze", "krok_at",
                 "polecenie", "konce_od", "konce", "bieg_od", "bieg_ruszyl", "granica", "zadania_tla", "odlozony_wynik",
                 "stan_tla")

    def __init__(self, nazwa: str, sciezka: str, konce_od: float = math.inf):
        self.nazwa, self.sciezka = nazwa, sciezka
        self.syg: tuple | None = None       # (i-węzeł, rozmiar, mtime_ns) z ostatniego odczytu
        self.bajt = 0                       # pozycja po ostatniej pełnej przeczytanej linii
        self.stan: str | None = None        # None = nie wiadomo (stary transkrypt, jeszcze nie czytany)
        self.faza = ""
        self.narzedzie = ""
        self.od: float | None = None        # powstanie podagenta
        self.koniec: float | None = None
        self.ruch = 0.0                     # mtime transkryptu (ostatni zapis omp)
        self.glowa = False                  # nagłówek `session` już przeczytany
        self.zauwazony = 0.0                # martwy proces wykryty po czasie: lista liczy PO_KONCU_S od wykrycia
        self.model = ""                     # ostatni wpis `model_change` (dostawca/model), "" = nieznany
        self.poziom = ""                    # ostatni wpis `thinking_level_change` (poziom myślenia)
        self.opis = ""                      # zdanie z bieżącego zlecenia
        self.kroki = 0
        self.zuzycie: tuple = (0, 0, 0, None)   # tokeny: nowe, odpowiedzi, z pamięci; koszt w cenach API
        self.wynik = ""                     # ostatnia odpowiedź kończąca turę
        self.pelny = True                   # liczniki obejmują transkrypt od początku
        self.dalsze: tuple | None = None    # (od, kroki, zuzycie) z chwili, gdy przyszło bieżące zlecenie
        self.krok_at: float | None = None   # ostatni krok; samo czekanie (`wait`) nim nie jest
        self.polecenie = (0, 0)             # skrót ostatniego polecenia i ile razy przyszło pod rząd
        self.konce_od = konce_od            # zbierane są końce biegów po tej chwili; nieskończoność wyłącza zbieranie
        self.konce: list[dict] = []
        self.bieg_od: float | None = None
        self.bieg_ruszyl = False            # sam nagłówek sesji ani wiadomość rozgłoszeniowa nie są zleceniem
        self.granica = b""                  # ostatnie bajty odczytu, także przed nadpisaniem większym plikiem
        self.zadania_tla: set[str] = set()
        self.odlozony_wynik: str | None = None
        self.stan_tla = "gotowe"

    def linia(self, ln: bytes, ruch: float) -> None:
        """Jeden wpis transkryptu (pełna linia, bez \\n) do stanu i końców biegów."""
        przod = ln[:PRZOD]
        m = _TYP.match(przod)
        if not m:
            return
        typ, rodzaj = m.group(1), m.group(2)
        if typ == b"custom":
            if rodzaj == b"tool_execution_start":
                self._ciag_dalszy(_kiedy(przod, ruch))
                self.kroki += 1
                n = _NARZ.search(przod)
                self._pracuje("narzedzie", n.group(1).decode("ascii") if n else self.narzedzie)
                self.bieg_ruszyl = True
                self._krok(przod, ruch)
                self._powtorka(ln)
            elif rodzaj == b"job_result" and self.zadania_tla:
                self._koniec_tla(ln, ruch)
            elif rodzaj == b"session_exit" and self.stan == "pracuje":
                self._koniec("przerwany", _kiedy(ln if len(ln) <= TYL else przod, ruch))
                if self.bieg_ruszyl:
                    self._zapisz_koniec(self.stan, self.koniec, "")
            return
        if typ == b"custom_message":
            if b'"eval-state-context"' not in przod:
                self._wiadomosc(ln, przod, ruch)
            return
        if typ == b"model_change":
            m = _MODEL.search(ln[-TYL:])
            self.model = m.group(1).decode("ascii") if m else self.model
            return
        if typ == b"thinking_level_change":
            m = _POZIOM.search(ln[-TYL:])
            self.poziom = m.group(1).decode("ascii") if m else self.poziom
            return
        if typ == b"session_init":
            self._zlecenie(ln)
            return
        if typ == b"session":
            if self.od is None:
                c = _CZAS.search(przod)
                self.od = self.bieg_od = _epoka(c.group(1)) if c else None
            self.glowa = True
            if self.stan is None:
                self._pracuje("model")
            return
        if typ != b"message":
            return
        r = _ROLA.search(przod)
        rola = r.group(1) if r else b""
        if rola == b"assistant":
            self._odpowiedz(ln, przod, ruch)
        elif rola == b"user":
            self._wiadomosc(ln, przod, ruch, pierwsza=True)
        elif rola in (b"toolResult", b"developer", b"bashExecution"):
            if rola == b"toolResult":
                self._krok(przod, ruch)
                if b'"async"' in ln:
                    try:
                        msg = json.loads(ln)["message"]
                    except (ValueError, KeyError):
                        return
                    details = msg.get("details")
                    tlo = details.get("async") if isinstance(details, dict) else None
                    ident = msg.get("toolCallId")
                    if isinstance(tlo, dict) and tlo.get("state") == "running" and isinstance(ident, str) and ident:
                        self.zadania_tla.add(ident)
            self._ciag_dalszy(_kiedy(przod, ruch))
            self._pracuje("model")

    def _koniec_tla(self, ln: bytes, ruch: float) -> None:
        """Po automatycznym przejściu narzędzia w tło omp zapisuje wynik już po odpowiedzi podagenta."""
        try:
            wpis = json.loads(ln)
        except ValueError:
            return
        dane = wpis.get("data")
        ident = dane.get("toolCallId") if isinstance(dane, dict) else None
        if not isinstance(ident, str) or ident not in self.zadania_tla:
            return
        wynik = dane.get("result")
        details = wynik.get("details") if isinstance(wynik, dict) else None
        tlo = details.get("async") if isinstance(details, dict) else None
        stan = tlo.get("state") if isinstance(tlo, dict) else None
        blad = isinstance(wynik, dict) and wynik.get("isError")
        if not blad and (not stan or stan == "running"):
            return
        self.zadania_tla.remove(ident)
        if self.odlozony_wynik is None:
            return  # agent nadal pracuje i sam oceni wynik
        if self.stan_tla != "blad" and (stan != "completed" or blad):
            self.stan_tla = "przerwany" if stan in ("cancelled", "canceled", "aborted") else "blad"
        if not self.zadania_tla:
            # Czas jest za danymi wyniku. Mtime zmienia się przy kolejnych dopiskach, a czas identyfikuje powiadomienie.
            czas = wpis.get("timestamp")
            kiedy = (_epoka(czas.encode()) if isinstance(czas, str) else None) or ruch
            tekst = self.odlozony_wynik if self.stan_tla == "gotowe" else ""
            self._koniec(self.stan_tla, kiedy)
            self.wynik = tekst
            self._zapisz_koniec(self.stan, kiedy, tekst)

    def _odpowiedz(self, ln: bytes, przod: bytes, ruch: float) -> None:
        try:
            msg = json.loads(ln)["message"]
        except (ValueError, KeyError, TypeError):
            return
        if not isinstance(msg, dict):
            return
        self._dolicz(msg.get("usage"))
        model = str(msg.get("model") or "")[:80]
        if model and not self.model.endswith(model):
            self.model = model
        kiedy = _kiedy(przod, ruch)
        self._ciag_dalszy(kiedy)
        self.bieg_ruszyl = True
        stop = msg.get("stopReason")
        if stop not in ("stop", "aborted", "error", "length"):
            self._pracuje("model")
            return
        if stop == "stop" and self.zadania_tla:
            self._pracuje("narzedzie")
            self.odlozony_wynik = _tekst(msg.get("content"))
            return
        self._koniec({"stop": "gotowe", "error": "blad"}.get(stop, "przerwany"), kiedy)
        self.wynik = _tekst(msg.get("content"))
        if self.stan == "blad" and not self.wynik:
            self.wynik = _tekst_bledu(str(msg.get("errorMessage") or ""))[:1000]
        self._zapisz_koniec(self.stan, kiedy, self.wynik)

    def _dolicz(self, u) -> None:
        if not isinstance(u, dict):
            return
        def ile(k: str) -> int:
            v = u.get(k)
            return int(v) if type(v) in (int, float) and 0 <= v < 1e15 else 0
        we, wy, pam, koszt = self.zuzycie
        total = u["cost"].get("total") if isinstance(u.get("cost"), dict) else None
        if type(total) in (float, int) and 0 <= total < 1e9:
            koszt = (koszt or 0) + total
        self.zuzycie = (we + ile("input") + ile("cacheWrite"), wy + ile("output"), pam + ile("cacheRead"), koszt)

    def _krok(self, przod: bytes, ruch: float) -> None:
        n = _NARZ.search(przod)
        if not n or n.group(1) != b"wait":
            self.krok_at = _kiedy(przod, ruch)

    def _powtorka(self, ln: bytes) -> None:
        """Długie argumenty transkrypt ucina („…”), więc ich nie da się porównać."""
        if self.narzedzie == "wait":
            return
        i, j = ln.find(b'"args":'), ln.rfind(b'},"id":')
        if i < 0 or j < i or "…".encode() in ln[i:j]:
            self.polecenie = (0, 0)
            return
        skrot = hash((self.narzedzie, ln[i:j]))
        self.polecenie = (skrot, self.polecenie[1] + 1 if self.polecenie[0] == skrot else 1)

    def _zlecenie(self, ln: bytes) -> None:
        """Opis i model ze zlecenia; model tylko, gdy transkrypt nie podał go wcześniej."""
        try:
            v = json.loads(ln)
        except ValueError:
            return
        self.opis = opis_prac.opis_zlecenia(str(v.get("task") or ""), str(v.get("context") or ""))
        if not self.model:
            self.model, _, self.poziom = str(v.get("resolvedModel") or "").partition(":")

    def _wiadomosc(self, ln: bytes, przod: bytes, ruch: float, pierwsza: bool = False) -> None:
        """Wiadomość do podagenta. Od nowa liczy się po końcu pracy, a w jej trakcie tylko przy nowej robocie od
        rodzica: krótka odpowiedź, pytanie o postęp i ogłoszenie do wszystkich zostawiają zlecenie bez zmiany."""
        try:
            v = json.loads(ln)
        except ValueError:
            return
        if isinstance(v.get("details"), dict) and v["details"].get("broadcast") is True:
            return
        kiedy = _kiedy(przod, ruch)
        self._ciag_dalszy(kiedy)
        po_koncu = self.stan in KONIEC
        opis = ""
        tekst = _tekst(v["message"].get("content") if isinstance(v.get("message"), dict) else v.get("content"))
        if any(z in przod for z in _OD_RODZICA):
            tekst = self._od_rodzica(tekst)
            opis = (po_koncu and opis_prac.opis_dalszy(tekst)) or opis_prac.opis_w_trakcie(tekst)
        elif pierwsza and not self.opis and not self.kroki and self.pelny:
            self.opis = opis_prac.opis_zlecenia(tekst)
        if po_koncu or opis:
            self.opis = opis or self.opis
            self.dalsze = (kiedy, self.kroki, self.zuzycie)
            self.krok_at = self.bieg_od = kiedy
            self.polecenie = (0, 0)
        if po_koncu:
            self.narzedzie, self.bieg_ruszyl = "", False
        if pierwsza and tekst:
            self.bieg_ruszyl = True
        self._pracuje("model")

    @staticmethod
    def _od_rodzica(t: str) -> str:
        for znak in ("Incoming IRC message from agent `Main`:", '<irc from="parent"'):
            if znak in t:
                t = t.split(znak, 1)[1].partition("\n")[2]
                break
        for stopka in ("If response expected", "Sent while waiting", "</irc>"):
            t = t.split(stopka, 1)[0]
        return t.strip()

    def _ciag_dalszy(self, kiedy: float) -> None:
        """Tura przerwana albo z błędem, która od razu rusza dalej (omp po restarcie, ponowienie), to ten sam bieg."""
        if self.stan in ("przerwany", "blad") and kiedy - (self.koniec or 0) < ZWLOKA_S:
            if self.konce and self.konce[-1]["koniec"] == self.koniec:
                self.konce.pop()
            self._pracuje("model")

    def _pracuje(self, faza: str, narzedzie: str | None = None) -> None:
        self.odlozony_wynik = None
        self.stan_tla = "gotowe"
        self.stan, self.faza, self.koniec, self.zauwazony = "pracuje", faza, None, 0.0
        self.wynik = ""
        if narzedzie is not None:
            self.narzedzie = narzedzie

    def _koniec(self, stan: str, kiedy: float | None) -> None:
        self.zadania_tla.clear()
        self.odlozony_wynik = None
        self.stan_tla = "gotowe"
        self.stan, self.faza, self.koniec = stan, "", kiedy

    def _zapisz_koniec(self, stan: str, kiedy: float, wynik: str) -> None:
        if kiedy > self.konce_od:
            w = self.widok()
            self.konce.append({"stan": stan, "od": self.bieg_od, "koniec": kiedy, "wynik": wynik,
                               **{k: w[k] for k in ("opis", "model", "poziom", "kroki", "zuzycie") if k in w}})

    def padl(self, teraz: float) -> None:
        """Procesu, który prowadził podagenta, już nie ma."""
        self._koniec("przerwany", self.ruch)
        self.zauwazony = teraz
        if self.bieg_ruszyl:
            self._zapisz_koniec("blad", self.ruch, "")

    def wez_konce(self, teraz: float) -> list[dict]:
        """Końce, których nic już nie cofnie: odpowiedź od razu, przerwanie i błąd po chwili bez dalszej pracy."""
        ile = 0
        while ile < len(self.konce) and (self.konce[ile]["stan"] == "gotowe"
                                         or teraz - self.konce[ile]["koniec"] >= ZWLOKA_S):
            ile += 1
        gotowe, self.konce = self.konce[:ile], self.konce[ile:]
        return gotowe

    def przejmij(self, nowy: Podagent) -> None:
        for pole in self.__slots__:
            setattr(self, pole, getattr(nowy, pole))

    @staticmethod
    def _liczniki(kroki: int, zuzycie: tuple) -> dict:
        we, wy, pam, koszt = zuzycie
        w: dict = {"kroki": kroki} if kroki else {}
        if we or wy or pam or koszt is not None:
            w["zuzycie"] = {"wejscie": we, "wyjscie": wy, "pamiec": pam, "koszt": round(koszt or 0, 6)}
        return w

    def widok(self) -> dict:
        od, kroki, zuzycie = self.od, self.kroki, self.zuzycie
        if self.dalsze:
            od, k0, z0 = self.dalsze
            kroki -= k0
            zuzycie = tuple(a - b for a, b in zip(zuzycie[:3], z0[:3])) + (
                None if zuzycie[3] is None or zuzycie[3] == z0[3] else zuzycie[3] - (z0[3] or 0),)
        w = {"nazwa": self.nazwa, "stan": self.stan, "faza": self.faza, "narzedzie": self.narzedzie,
             "od": round(od, 3) if od else None, "koniec": round(self.koniec, 3) if self.koniec else None}
        if self.pelny:
            w.update(self._liczniki(kroki, zuzycie))
            if self.dalsze:
                w["razem"] = {"od": round(self.od, 3) if self.od else None, **self._liczniki(self.kroki, self.zuzycie)}
        if self.opis:
            w["opis"] = self.opis
        if self.model:                      # model i poziom myślenia tylko, gdy transkrypt je podał
            w["model"] = self.model
            if self.poziom:
                w["poziom"] = self.poziom
        if self.krok_at and self.stan == "pracuje":
            w["krok_at"] = round(self.krok_at, 3)
        if self.polecenie[1] >= POWTORZEN:
            w["powtarza"] = True
        return w


def _linie(dane: bytes, z_przodu: bool) -> tuple[list[bytes], int]:
    """Pełne linie z kawałka i liczba bajtów do nich (z \\n); `z_przodu` = kawałek zaczyna się w środku linii."""
    koniec = dane.rfind(b"\n")
    if koniec < 0:
        return [], 0
    poczatek = 0
    if z_przodu:
        poczatek = dane.find(b"\n") + 1
        if poczatek > koniec:
            return [], koniec + 1
    return [x for x in dane[poczatek:koniec].split(b"\n") if x], koniec + 1


def _sygnatura(s: os.stat_result) -> tuple:
    return s.st_ino, s.st_size, s.st_mtime_ns


def odswiez(p: Podagent) -> bool:
    """Nowe linie transkryptu, gdy plik się zmienił. True = widok podagenta się zmienił; OSError = nic nie przeczytano
    i `p` zostaje bez zmian, więc następne wołanie spróbuje od nowa."""
    s = os.stat(p.sciezka, follow_symlinks=False)
    if not stat.S_ISREG(s.st_mode):
        raise FileNotFoundError(p.sciezka)
    if _sygnatura(s) == p.syg:
        return False
    przed = p.widok()
    with open(p.sciezka, "rb", opener=_zwykly_plik) as f:
        s = os.fstat(f.fileno())
        rozmiar = s.st_size
        dopisany = p.syg is not None and s.st_ino == p.syg[0] and rozmiar > p.syg[1]
        if dopisany and (p.pelny or p.syg[1] > CALY_MAKS) and rozmiar - p.bajt <= OKNO_MAKS:
            f.seek(p.syg[1] - len(p.granica))
            dopisany = f.read(len(p.granica)) == p.granica
        else:
            dopisany = False
        if dopisany:
            if p.bajt != p.syg[1]:
                f.seek(p.bajt)
            nowe = f.read(rozmiar - p.bajt)
            granica = (p.granica + nowe)[-128:] if len(nowe) < 128 and p.bajt == p.syg[1] else nowe[-128:]
            linie, ile = _linie(nowe, False)
            p.ruch = s.st_mtime
            for ln in linie:
                p.linia(ln, p.ruch)
            p.bajt += ile
        else:
            nowy = _od_konca(p, f, rozmiar, s.st_mtime)
            if not nowy.pelny and rozmiar <= CALY_MAKS and (nowy.stan in (None, "pracuje") or nowy.ruch > nowy.konce_od):
                nowy = _od_poczatku(p, f, rozmiar, s.st_mtime)
            if not nowy.glowa and nowy.stan is not None:
                _naglowek(nowy, f)
            nowy.zauwazony = p.zauwazony if nowy.stan == p.stan else 0.0
            f.seek(max(0, rozmiar - 128))
            granica = f.read(min(rozmiar, 128))
            p.przejmij(nowy)
    p.granica = granica
    p.syg = _sygnatura(s)
    return p.widok() != przed


def _od_konca(p: Podagent, f, rozmiar: int, ruch: float) -> Podagent:
    nowy = Podagent(p.nazwa, p.sciezka, p.konce_od)
    nowy.ruch = ruch
    linie, ile, start = [], 0, 0
    for okno in (OKNO_START, OKNO_MAKS):
        start = max(0, rozmiar - okno)
        f.seek(start)
        dane = f.read(rozmiar - start)
        linie, ile = _linie(dane, start > 0)
        # Za długą odpowiedzią może już stać session_exit; sam wycinek z końcem sesji nie rozstrzyga, czy podagent
        # oddał wynik.
        if start == 0 or any(_ROLA.search(ln[:PRZOD]) or b"tool_execution_start" in ln[:PRZOD] for ln in linie):
            break
    nowy.pelny = start == 0
    if start:
        # Sam stop w ogonie nie dowodzi końca. Odtwórz rozpoczęte wcześniej zadania bez zbierania starych powiadomień.
        _wczesniejsze_tlo(nowy, f, start + dane.find(b"\n") + 1)
    for ln in linie:
        nowy.linia(ln, ruch)
    nowy.bajt = start + ile
    return nowy


def _wczesniejsze_tlo(p: Podagent, f, do: int) -> None:
    """Przy pierwszym odczycie szukamy tylko operacji asynchronicznych, nie liczymy całej historii od nowa."""
    f.seek(0)
    # Duży wynik bez żadnego polecenia w tle nie wymaga rozbijania go na linie ani wczytywania w całości.
    znacznik = b'"async"'
    pozycja = poczatek = 0
    ogon = b""
    while pozycja < do:
        blok = f.read(min(256 * 1024, do - pozycja))
        if not blok:
            return
        if znacznik in blok or znacznik in ogon + blok[:len(znacznik)]:
            break
        if (i := blok.rfind(b"\n")) >= 0:
            poczatek = pozycja + i + 1
        ogon = blok[-len(znacznik):]
        pozycja += len(blok)
    else:
        return
    f.seek(poczatek)
    stan = None
    for ln in f:
        poczatek += len(ln)
        if poczatek > do or not ln.endswith(b"\n"):
            break
        if stan is None:
            if b'"toolResult"' not in ln[:PRZOD] or znacznik not in ln:
                continue
            stan = Podagent(p.nazwa, p.sciezka)
        stan.linia(ln, p.ruch)
        if not stan.zadania_tla:
            stan = None
    if stan is not None:
        p.zadania_tla = stan.zadania_tla
        p.odlozony_wynik, p.stan_tla = stan.odlozony_wynik, stan.stan_tla
        p.stan, p.faza, p.bieg_ruszyl = stan.stan, stan.faza, stan.bieg_ruszyl


def _od_poczatku(p: Podagent, f, rozmiar: int, ruch: float) -> Podagent:
    nowy = Podagent(p.nazwa, p.sciezka, p.konce_od)
    nowy.ruch = ruch
    f.seek(0)
    for ln in f:
        if not ln.endswith(b"\n") or nowy.bajt + len(ln) > rozmiar:
            break
        nowy.linia(ln[:-1], ruch)
        nowy.bajt += len(ln)
    return nowy


def _naglowek(p: Podagent, f) -> None:
    """Czas startu z nagłówka `session` i model startowy z `model_change` (pierwsze bajty), gdy przeczytano sam koniec."""
    p.glowa = True
    f.seek(0)
    for ln in _linie(f.read(GLOWA), False)[0]:
        m = _TYP.match(ln[:PRZOD])
        typ = m.group(1) if m else b""
        if typ == b"session":
            c = _CZAS.search(ln[:PRZOD])
            p.od = _epoka(c.group(1)) if c else p.od
        elif typ == b"model_change" and not p.model:
            m = _MODEL.search(ln[-TYL:])
            p.model = m.group(1).decode("ascii") if m else ""


class _Inotify:
    """Zmiany plików jednego katalogu przez inotify (Linux, libc): tik bez zmian to jeden `read` bez czekania."""
    MODIFY, MOVED_FROM, MOVED_TO, CREATE, DELETE = 0x2, 0x40, 0x80, 0x100, 0x200
    DELETE_SELF, MOVE_SELF, Q_OVERFLOW, IGNORED = 0x400, 0x800, 0x4000, 0x8000
    _libc = None

    def __init__(self, katalog: str):
        if _Inotify._libc is None:
            _Inotify._libc = ctypes.CDLL(None, use_errno=True)
        libc = _Inotify._libc
        self.fd = libc.inotify_init1(os.O_NONBLOCK | os.O_CLOEXEC)
        if self.fd < 0:
            raise OSError(ctypes.get_errno(), "inotify_init1")
        maska = (self.MODIFY | self.MOVED_FROM | self.MOVED_TO | self.CREATE | self.DELETE | self.DELETE_SELF
                 | self.MOVE_SELF)
        if libc.inotify_add_watch(self.fd, os.fsencode(katalog), maska) < 0:
            e = ctypes.get_errno()
            os.close(self.fd)
            raise OSError(e, "inotify_add_watch")
        self.gotowosc = select.poll()
        self.gotowosc.register(self.fd, select.POLLIN)

    def czytaj(self) -> tuple[set[str], set[str], set[str], str]:
        """(zmienione, nowe, usunięte) nazwy `*.jsonl` bez rozszerzenia i tryb: "" | "przeglad" (przepełnienie
        kolejki: wszystko od nowa) | "koniec" (katalog usunięty albo przeniesiony)."""
        zm, nowe, usun, tryb = set(), set(), set(), ""
        while True:
            try:
                dane = os.read(self.fd, 65536)
            except BlockingIOError:
                break
            except OSError:
                return zm, nowe, usun, "koniec"
            i = 0
            while i + 16 <= len(dane):
                _wd, maska, _c, n = struct.unpack_from("iIII", dane, i)
                nazwa = dane[i + 16:i + 16 + n].rstrip(b"\0")
                i += 16 + n
                if maska & (self.DELETE_SELF | self.MOVE_SELF | self.IGNORED):
                    tryb = "koniec"
                elif maska & self.Q_OVERFLOW:
                    tryb = tryb or "przeglad"
                elif nazwa.endswith(b".jsonl"):
                    s = os.fsdecode(nazwa[:-6])
                    if maska & (self.DELETE | self.MOVED_FROM):
                        usun.add(s)
                        nowe.discard(s)
                    elif maska & (self.CREATE | self.MOVED_TO):
                        nowe.add(s)
                        zm.add(s)  # MOVED_TO może oznaczać podmianę już znanego pliku
                        usun.discard(s)
                    else:
                        zm.add(s)
        return zm, nowe, usun, tryb

    def zamknij(self) -> None:
        if self.fd >= 0:
            os.close(self.fd)
            self.fd = -1


class Katalog:
    """Podagenci jednej sesji omp: katalog `<plik sesji bez .jsonl>/`. Linux: inotify na katalogu (zapis transkryptu,
    nowy i usunięty plik), inaczej `stat` (gorące w każdym tiku, reszta po kawałku)."""

    def __init__(self, katalog: Path | str, *, proc: Path | str | None = "/proc", inotify: bool = True,
                 konce_od: float = math.inf):
        self.katalog = str(katalog)
        self.konce_od = konce_od              # końce biegów po tej chwili idą do rozmowy
        self.proc = Path(proc) if proc is not None and Path(proc).is_dir() else None
        self._inotify = inotify and sys.platform.startswith("linux")
        self._in: _Inotify | None = None
        self._jest = False                    # katalog istnieje (ostatni tik)
        self._mtime: int | None = None
        self._przeglad_t = 0.0                # czas ostatniego przeglądu nazw (zegar tiku)
        self._podagenci: dict[str, Podagent] = {}
        self._gorace: dict[str, Podagent] = {}      # pracuje albo ruch w GORACE_S (bez inotify: `stat` w każdym tiku)
        self._zimne: list[str] = []                  # reszta (bez inotify: kawałek na tik, cały w ZIMNE_OBIEG_S)
        self._zimne_i = 0
        self._zimne_t: float | None = None
        self._lista: list[dict] = []
        self._wygasa: float | None = None    # najbliższy koniec „gotowe” na liście (zmiana bez zmiany plików)
        self._sprawdzone = -SPRAWDZ_S
        self._ponow: set[str] = set()
        self._pid: int | None = None         # proces omp, który ostatnio trzymał transkrypt podagenta

    @property
    def tryb(self) -> str:
        return "inotify" if self._in is not None else "stat"

    # ------------------------------------------------------------------------------------------------ tik
    def tik(self, teraz: float | None = None) -> bool:
        teraz = time.time() if teraz is None else teraz
        zmiana = self._zdarzenia(teraz) if self._in is not None else self._odpytaj(teraz)
        self._ochlodz(teraz)
        zmiana |= self._martwi(teraz)
        if not zmiana and (self._wygasa is None or teraz < self._wygasa) and self._jest:
            return False
        return self._ustaw_liste(teraz)

    def czeka_zmiana(self, teraz: float) -> bool:
        """Bez czytania transkryptów i bez zabierania zdarzeń wątkowi, który je obsłuży."""
        if self._ponow or (self._wygasa is not None and teraz >= self._wygasa):
            return True
        if self._in is not None:
            return bool(self._in.gotowosc.poll(0))
        if not self._jest:
            return os.path.isdir(self.katalog)
        if self._gorace or self._zimne:
            return True                         # bez inotify zmienia się też zawartość istniejących plików
        try:
            return os.stat(self.katalog).st_mtime_ns != self._mtime or self._przeglad_t - self._mtime / 1e9 < ZIARNO_S
        except OSError:
            return True

    def lista(self) -> list[dict]:
        return self._lista

    def zamknij(self) -> None:
        if self._in is not None:
            self._in.zamknij()
            self._in = None

    def wez_konce(self, teraz: float) -> list[dict]:
        """Nowe końce biegów bezpośrednich podagentów, gotowe do wpisu w rozmowie."""
        sesja, out = os.path.basename(self.katalog), []
        for p in self._gorace.values():
            if not p.konce:
                continue
            gotowe = p.wez_konce(teraz)
            for i, k in enumerate(gotowe):
                if not k["wynik"] and k["stan"] == "gotowe":
                    try:
                        k["wynik"] = _poczatek_pliku(Path(p.sciezka).with_suffix(".md"), WYNIK_MAKS * 4, ponow=True).strip()
                    except OSError:
                        if teraz < k.setdefault("ponow_do", teraz + NA_TRANSKRYPT_S):
                            p.konce[:0] = gotowe[i:]
                            break
                    k.pop("ponow_do", None)
                out.append({"klucz": f"koniec:{sesja}:{p.nazwa}:{int(k['koniec'] * 1000)}", "nazwa": p.nazwa, **k})
        return out

    def najstarszy_ruch(self) -> float:
        """Ostatni zapis najdłużej milczącego podagenta, który jeszcze pracuje."""
        return min((p.ruch for p in self._gorace.values() if p.stan == "pracuje"), default=math.inf)

    # ------------------------------------------------------------------------------------------------ wnętrze
    def _nowy(self, nazwa: str) -> Podagent:
        return Podagent(nazwa, os.path.join(self.katalog, nazwa + ".jsonl"), self.konce_od)

    def _zdarzenia(self, teraz: float) -> bool:
        zm, nowe, usun, tryb = self._in.czytaj()
        zm.update(self._ponow)
        self._ponow.clear()
        if tryb == "koniec":
            self.zamknij()
            return self._odpytaj(teraz)
        if tryb == "przeglad":
            return self._przeglad(teraz) | self._wszystkie(teraz)
        zmiana = False
        for n in usun:
            if self._podagenci.pop(n, None) is not None:
                zmiana |= self._gorace.pop(n, None) is not None
                self._zimne = [x for x in self._zimne if x != n]
        for n in nowe:
            if n in self._podagenci:
                self._podagenci[n].syg = None       # nowy plik może dostać ten sam numer i-węzła po usuniętym
            elif NAZWA_RE.fullmatch(n) and n not in POMIN:
                self._podagenci[n] = self._gorace[n] = self._nowy(n)
        for n in zm:
            p = self._podagenci.get(n)
            if p is not None:
                zmiana |= self._sprawdz(p, teraz)
        return zmiana

    def _wszystkie(self, teraz: float) -> bool:
        zmiana = False
        for p in list(self._podagenci.values()):
            zmiana |= self._sprawdz(p, teraz)
        return zmiana

    def _odpytaj(self, teraz: float) -> bool:
        try:
            mt = os.stat(self.katalog).st_mtime_ns
        except OSError:
            byl = self._jest
            self._podagenci.clear()
            self._gorace.clear()
            self._zimne, self._mtime, self._jest = [], None, False
            return byl
        self._jest = True
        if self._inotify:
            try:
                self._in = _Inotify(self.katalog)
            except (OSError, AttributeError):        # limit instancji inotify, brak libc: zostaje `stat`
                self._inotify = False
            else:                                    # obserwacja od teraz: stan całego katalogu raz, potem zdarzenia
                return self._przeglad(teraz) | self._wszystkie(teraz)
        zmiana = False
        # plik utworzony w tym samym ziarnie mtime co poprzedni przegląd nie zmienia mtime katalogu (Windows: nowy
        # podagent tuż po tiku zostawał niewidoczny do następnej zmiany katalogu), więc przegląd zrobiony wcześniej
        # niż ZIARNO_S po mtime powtarzamy w następnym tiku
        if mt != self._mtime or self._przeglad_t - mt / 1e9 < ZIARNO_S:
            self._mtime, self._przeglad_t = mt, teraz
            zmiana = self._przeglad(teraz)
        for p in list(self._gorace.values()):
            zmiana |= self._sprawdz(p, teraz)
        if self._zimne:
            # pozostałe po kolei, tyle na tik, żeby cały katalog obszedł się w ZIMNE_OBIEG_S (wznowiony stary podagent)
            n = len(self._zimne)
            ile = n if self._zimne_t is None else min(n, math.ceil(n * max(0.0, teraz - self._zimne_t) / ZIMNE_OBIEG_S))
            self._zimne_t = teraz
            for _ in range(ile):
                self._zimne_i %= len(self._zimne)
                p = self._podagenci.get(self._zimne[self._zimne_i])
                self._zimne_i += 1
                if p is not None and p.nazwa not in self._gorace:
                    zmiana |= self._sprawdz(p, teraz)
                if not self._zimne:
                    break
        return zmiana

    def _przeglad(self, teraz: float) -> bool:
        """Nazwy podagentów z katalogu (start obserwacji; bez inotify po zmianie mtime katalogu: nowy plik albo
        usunięty). True = zniknął podagent z listy."""
        nazwy = set()
        try:
            with os.scandir(self.katalog) as it:
                for e in it:
                    n = e.name
                    if n.endswith(".jsonl") and NAZWA_RE.fullmatch(n[:-6]) and n[:-6] not in POMIN:
                        nazwy.add(n[:-6])
        except OSError:
            return False
        zmiana = False
        for n in [n for n in self._podagenci if n not in nazwy]:
            del self._podagenci[n]
            zmiana |= self._gorace.pop(n, None) is not None
        for n in nazwy - self._podagenci.keys():
            p = self._podagenci[n] = self._nowy(n)
            try:
                s = os.stat(p.sciezka)
            except OSError:
                continue
            if teraz - s.st_mtime > STARY_S and s.st_mtime <= self.konce_od:
                # stary transkrypt: tylko zapamiętany koniec; przeczyta go dopiero dopisek po wznowieniu
                p.syg, p.bajt, p.ruch, p.pelny = _sygnatura(s), s.st_size, s.st_mtime, False
            else:
                self._gorace[n] = p
        self._zimne = sorted(n for n in self._podagenci if n not in self._gorace)
        return zmiana

    def _sprawdz(self, p: Podagent, teraz: float) -> bool:
        """`stat` transkryptu; zmieniony = odczyt od ostatniego bajtu. True = widok podagenta się zmienił."""
        syg = p.syg
        try:
            zmiana = odswiez(p)
        except FileNotFoundError:
            return False
        except OSError:
            if self._in is not None:            # po błędzie odczytu kolejnego zdarzenia może już nie być
                self._ponow.add(p.nazwa)
            return False
        if p.syg != syg and p.nazwa not in self._gorace:
            self._gorace[p.nazwa] = p
            self._zimne = [n for n in self._zimne if n != p.nazwa]
        return zmiana

    def _ochlodz(self, teraz: float) -> None:
        for p in [p for p in self._gorace.values() if p.stan != "pracuje" and not p.konce and teraz - p.ruch > GORACE_S]:
            del self._gorace[p.nazwa]
            self._zimne.append(p.nazwa)

    def _martwi(self, teraz: float) -> bool:
        """Podagent bez procesu nie dopisze już nic do transkryptu. Koniec procesu sesji, który trzyma transkrypty,
        widać od razu; gdy go nie znamy, po ciszy."""
        padl = self.proc is not None and self._pid is not None and not (self.proc / str(self._pid)).exists()
        pracuja = [p for p in self._gorace.values() if p.stan == "pracuje"]
        if padl:
            self._pid = None
        elif not pracuja or teraz - self._sprawdzone < SPRAWDZ_S:
            return False
        cisi = pracuja if padl else [p for p in pracuja if teraz - p.ruch > CISZA_S]
        if self.proc is None:
            cisi = [p for p in cisi if teraz - p.ruch > BEZ_PROC_S]
        elif cisi or self._pid is None:
            self._sprawdzone = teraz
            trzymane = self._trzymane({p.sciezka for p in (pracuja if self._pid is None else cisi)})
            cisi = [p for p in cisi if p.sciezka not in trzymane]
        for p in cisi:
            p.padl(teraz)
        return bool(cisi)

    def _fd(self, pid: str, sciezki: set[str]) -> set[str]:
        out = set()
        baza = self.proc / pid / "fd"
        try:
            fds = os.listdir(baza)
        except OSError:
            return out
        for fd in fds:
            try:
                cel = os.readlink(baza / fd)
            except OSError:
                continue
            if cel in sciezki:
                out.add(cel)
        return out

    def _trzymane(self, sciezki: set[str]) -> set[str]:
        """Które z plików trzyma otwarte jakiś proces: najpierw ostatni znany omp, pełny przegląd /proc gdy brakuje.
        Jądro podaje prawdziwą ścieżkę, a katalog sesji może być dowiązaniem."""
        prawdziwe = {os.path.realpath(s): s for s in sciezki}
        szukane = set(prawdziwe)
        out: set[str] = set()
        try:
            pidy = [x for x in os.listdir(self.proc) if x.isdigit()]
        except OSError:
            return sciezki
        if self._pid is not None:
            pidy.insert(0, str(self._pid))
        for pid in pidy:
            jest = self._fd(pid, szukane)
            if jest:
                self._pid = int(pid)
                out |= jest
                if out == szukane:
                    break
        return {prawdziwe[s] for s in out}

    def _ustaw_liste(self, teraz: float) -> bool:
        lista, wygasa = [], None
        for p in self._gorace.values():
            if p.stan is None:
                continue
            if p.stan in KONIEC:
                kiedy = max(p.koniec or p.ruch, p.zauwazony) + PO_KONCU_S
                if kiedy <= teraz:
                    continue
                wygasa = kiedy if wygasa is None else min(wygasa, kiedy)
            lista.append(p.widok())
        lista.sort(key=lambda x: (x["od"] or 0, x["nazwa"]))
        self._wygasa = wygasa
        if lista == self._lista:
            return False
        self._lista = lista
        return True


def konce_dawnej_sesji(katalog: str, od: float, teraz: float) -> list[dict]:
    """Końce z sesji, której proces już nie prowadzi: kto w niej pracował, został zatrzymany."""
    k = Katalog(katalog, proc=None, inotify=False, konce_od=od)
    k.tik(teraz)
    for p in k._gorace.values():
        if p.stan == "pracuje" and p.bieg_ruszyl:
            p._koniec("przerwany", p.ruch)
            p._zapisz_koniec("przerwany", p.ruch, "")
    return k.wez_konce(math.inf)


# ------------------------------------------------------------------------------------------------ prace w tle
def _bezpieczny(plik: Path, poufny) -> bool:
    return (poufny is not None and plik.is_absolute() and not poufny(str(plik)) and not plik.is_symlink()
            and not poufny(str(plik.resolve())) and plik.is_file())


def _zwykly_plik(nazwa, flagi):
    """Podgląd może być otwarty dłużej niż plik. Nie podążaj za podmianą ani nie czekaj na potok."""
    przed = os.stat(nazwa, follow_symlinks=False)
    if not stat.S_ISREG(przed.st_mode):
        raise FileNotFoundError(nazwa)
    fd = os.open(nazwa, flagi | getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_NONBLOCK", 0))
    try:
        if not os.path.samestat(przed, os.fstat(fd)):
            raise FileNotFoundError(nazwa)
        return fd
    except OSError:
        os.close(fd)
        raise


def _poczatek_pliku(plik: Path, bajtow: int, *, ponow=False, poufny=None) -> str:
    try:
        if poufny and (poufny(str(plik)) or poufny(str(plik.resolve()))):
            return ""
        with open(plik, "rb", opener=_zwykly_plik) as f:
            return f.read(bajtow).decode("utf-8", "replace")
    except FileNotFoundError:
        return ""
    except OSError:
        if ponow:
            raise
        return ""


def ogon_logu(plik: Path, bajtow: int, poufny=None) -> list[str]:
    """Ostatnie pełne wiersze pliku bez kodów terminala."""
    try:
        if poufny and not _bezpieczny(plik, poufny):
            return []
        with open(plik, "rb", opener=_zwykly_plik) as f:
            od = max(0, os.fstat(f.fileno()).st_size - bajtow)
            f.seek(od)
            wiersze = opis_prac.wiersze_logu(f.read(bajtow).decode("utf-8", "replace"))
    except OSError:
        return []
    return wiersze[1:] if od and len(wiersze) > 1 else wiersze


def _comm(proc: Path, pid: int) -> str:
    try:
        return (proc / str(pid) / "comm").read_text(errors="replace").strip()
    except OSError:
        return ""


def _polecenie(proc: Path, pid: int) -> list[str]:
    try:
        return [a.decode("utf-8", "replace") for a in (proc / str(pid) / "cmdline").read_bytes().split(b"\0")]
    except OSError:
        return []


def _drzewo(proc: Path, pid: int) -> list[int]:
    """Praca z potomkami, od góry; pod agentem omp nie ma już nic, co mówiłoby o samej pracy."""
    out, i = [pid], 0
    while i < len(out) and len(out) < DRZEWO_MAKS:
        if _comm(proc, out[i]) != "omp":
            for plik in (proc / str(out[i]) / "task").glob("*/children"):
                try:
                    out.extend(d for x in plik.read_text().split() if (d := int(x)) not in out)
                except (OSError, ValueError):
                    continue
        i += 1
    return out[:DRZEWO_MAKS]


def _sesja_omp(proc: Path, pid: int, poufny) -> Path | None:
    """Otwarty plik sesji procesu omp; najkrótsza ścieżka, bo transkrypty jego podagentów leżą w katalogu tej sesji."""
    pliki = []
    try:
        for fd in (proc / str(pid) / "fd").iterdir():
            try:
                p = fd.readlink()
            except OSError:
                continue
            if p.suffix == ".jsonl" and _bezpieczny(p, poufny) \
                    and re.search(r'^\{"type": ?"session"', _poczatek_pliku(p, GLOWA), re.M):
                pliki.append(p)
    except OSError:
        return None
    return min(pliki, key=lambda p: len(str(p)), default=None)


def _plik_wyjscia(proc: Path, pid: int, numery: tuple, poufny, poza: Path | None = None) -> Path | None:
    for nr in numery:
        try:
            p = (proc / str(pid) / "fd" / nr).readlink()
        except OSError:
            continue
        if p != poza and _bezpieczny(p, poufny):
            return p
    return None


def _agent_z_polecenia(argi: list[str]) -> tuple[str, str, str] | None:
    """(model, poziom, narzędzie) z polecenia agenta bez transkryptu; None = to nie agent."""
    narzedzie = next((n for a in argi[:2] if (n := os.path.basename(a)) in AGENCI), None)
    if narzedzie is None:
        return None

    def po(*flagi: str) -> str:
        return next((b[:80] for a, b in zip(argi, argi[1:]) if a in flagi), "")
    return po("--model", "-m"), po("--thinking", "--effort"), narzedzie


def _zlecenie_z_polecenia(argi: list[str]) -> str:
    """Wartość `-p`, a bez niej ostatni argument, gdy jest zdaniem (`codex exec … "…"`)."""
    po = next((b for a, b in zip(argi, argi[1:]) if a in ("-p", "--print", "--prompt")), "")
    ostatni = next((a for a in reversed(argi) if a), "")
    return (po or (ostatni if " " in ostatni else "")).strip()[:ZLECENIE_MAKS]


class _Uchwyt:
    """Jedna instancja procesu, także po ponownym użyciu jej numeru: koniec i kod wyjścia bez bycia rodzicem."""

    def __init__(self, pid: int):
        self.fd = None
        if hasattr(os, "pidfd_open"):
            try:
                self.fd = os.pidfd_open(pid)
            except OSError:
                pass

    def zyje(self) -> bool | None:
        """None = nie wiadomo (system bez pidfd): o końcu mówi wtedy zniknięcie wpisu."""
        if self.fd is None:
            return None
        p = select.poll()
        p.register(self.fd, select.POLLIN)
        return not p.poll(0)

    def kod(self) -> int | None:
        if self.fd is None:
            return None
        # Linux >= 6.15: PIDFD_GET_INFO, maska PIDFD_INFO_EXIT, status jak z waitpid.
        import fcntl
        try:
            info = fcntl.ioctl(self.fd, 0xC040FF0B, struct.pack("=Q56x", 8))
        except OSError:
            return None
        if struct.unpack_from("=Q", info)[0] & 8:
            return os.waitstatus_to_exitcode(struct.unpack_from("=i", info, 60)[0])
        return None

    def zamknij(self) -> None:
        if self.fd is not None:
            os.close(self.fd)
            self.fd = None


class Praca:
    """Jedna praca z rejestru `w-tle`: zgłoszenie (`omp_sesje.pomocnicy`) i to, co widać w jej procesach."""

    def __init__(self, z: dict, teraz: float):
        self.z, self.id, self.od_t = z, z["id"], teraz
        self.glowny = _Uchwyt(z["pid"])
        self.wykonawca: _Uchwyt | None = None    # sam agent, gdy zgłosiła go powłoka nad nim
        self.agent: Podagent | None = None
        self.agent_pid: int | None = None
        self.log: Path | None = None
        self.log_syg = None
        self.teraz = ""
        self.zlecenie = self.polecenie = ""
        self.odpowiedz: tuple[str, Path] | None = None   # (czyja, gdy praca jest kolejką; plik)
        self.biezacy: Praca | None = None         # aktywny krok, jego podgląd ma pierwszeństwo przed poprzednim
        self.kolejka: Praca | None = None        # kolejka, z której ruszył ten pomocnik
        self.powtorka = False                    # ta sama praca zgłosiła się sama: jej wpis jest dokładniejszy
        self.szukaj_t = 0.0
        self.zniknal: float | None = None        # od kiedy nie ma wpisu
        self.koniec: float | None = None

    def zamknij(self) -> None:
        self.glowny.zamknij()
        if self.wykonawca is not None:
            self.wykonawca.zamknij()

    def zgloszenie(self, z: dict) -> None:
        """Zgłoszenie zapisane ponownie; to, co odczytano z procesu, zostaje, gdy zgłoszenie tego nie podaje."""
        self.z = {**z, **{k: z[k] or self.z[k] for k in ("model", "poziom", "narzedzie")}}

    @property
    def jest_agentem(self) -> bool:
        return self.agent is not None or self.z["pomocnik"] or bool(self.z["narzedzie"])

    @property
    def widoczna(self) -> bool:
        return self.zniknal is None and self.koniec is None and not self.powtorka and self.kolejka is None

    def krok(self, teraz: float, proc: Path | None, poufny) -> bool:
        """Jeden obieg; True = praca się skończyła i nic już się o niej nie dowiemy."""
        if self.z["zegar"]:
            return self.zniknal is not None
        zyje = self.glowny.zyje()
        if zyje is None:
            zyje = self.zniknal is None
        if zyje:
            if proc is not None:
                self._sledz(teraz, proc, poufny)
            elif os.name == "posix" and self.z["pomocnik"] and not self.odpowiedz and teraz >= self.szukaj_t:
                self.szukaj_t = teraz if teraz - self.od_t < MLODA_S else teraz + SZUKAJ_CO_S
                self._pomocnik_bez_proc(poufny)
            try:
                self._odswiez(poufny)
            except OSError:
                pass                             # rotacja logu albo chwilowy błąd: następny obieg
            return self.zniknal is not None and teraz - self.zniknal > WYREJESTROWANA_S
        self.koniec = self.koniec or teraz
        if self.glowny.fd is not None and self.glowny.kod() is None and teraz - self.koniec < NA_KOD_S:
            return False
        try:
            self._odswiez(poufny)
        except FileNotFoundError:
            pass
        except OSError:
            return teraz - self.koniec >= NA_TRANSKRYPT_S
        return True

    def _odswiez(self, poufny) -> None:
        if self.agent is not None:
            odswiez(self.agent)
            return
        plik = Path(self.z["log"]) if self.z["log"] else self.log
        if plik is None or not _bezpieczny(plik, poufny) or (self.odpowiedz and plik == self.odpowiedz[1]):
            self.log, self.log_syg, self.teraz = None, None, ""
            return
        self.log = plik
        syg = plik, _sygnatura(plik.stat())
        if syg != self.log_syg:
            self.teraz = opis_prac.postep(ogon_logu(plik, OGON_LOGU, poufny))
            self.log_syg = syg

    def _pomocnik_bez_proc(self, poufny) -> None:
        """macOS: argumenty i stdout tylko zgłoszonego pomocnika lub jego wykonawcy."""
        if poufny is None:
            return
        try:
            import psutil
        except ImportError:
            return
        try:
            glowny = psutil.Process(self.z["pid"])
            if glowny.uids().effective != os.getuid() or glowny.create_time() > self.od_t + 1:
                return
            procesy = [glowny]
            for p in procesy:
                if p.uids().effective != os.getuid():
                    continue
                args = p.cmdline()
                agent = _agent_z_polecenia(args)
                if not agent:
                    if len(procesy) < DRZEWO_MAKS:
                        procesy.extend(p.children()[:DRZEWO_MAKS - len(procesy)])
                    continue
                if self.z["narzedzie"] and self.z["narzedzie"] != agent[2]:
                    continue
                plik = next((Path(f.path) for f in p.open_files() if f.fd == 1), None)
                if plik is not None and _bezpieczny(plik, poufny) and p.is_running() and glowny.is_running():
                    self.zlecenie = _zlecenie_z_polecenia(args)
                    self.odpowiedz = ("", plik)
                    return
        except (OSError, psutil.Error):
            return  # proces zniknął lub system nie udostępnia jego deskryptorów

    def _sledz(self, teraz: float, proc: Path, poufny) -> None:
        if teraz < self.szukaj_t or (self.agent_pid is not None and (proc / str(self.agent_pid)).exists()):
            return
        self.szukaj_t = teraz if teraz - self.od_t < MLODA_S else teraz + SZUKAJ_CO_S
        pidy = _drzewo(proc, self.z["pid"])
        for pid in pidy:
            sesja = _sesja_omp(proc, pid, poufny) if _comm(proc, pid) == "omp" else None
            if sesja is not None:
                self.agent_pid = pid
                if self.agent is None or self.agent.sciezka != str(sesja):
                    self.agent = Podagent("", str(sesja))
                self._wykonuje(pid)
                return
        argi = {pid: _polecenie(proc, pid) for pid in pidy}
        pid = next((p for p, a in argi.items() if _agent_z_polecenia(a)), None)
        if pid is not None:
            for pole, wartosc in zip(("model", "poziom", "narzedzie"), _agent_z_polecenia(argi[pid])):
                self.z[pole] = self.z[pole] or wartosc
            if self.agent is not None and self.agent_pid != pid:
                self.agent = self.agent_pid = None
                self.zlecenie, self.odpowiedz = "", None
            if self.z["pomocnik"] and not self.zlecenie:
                self.zlecenie = _zlecenie_z_polecenia(argi[pid])
                plik = _plik_wyjscia(proc, pid, ("1",), poufny)
                self.odpowiedz = ("", plik) if plik else None
                self._wykonuje(pid)
        if not self.z["pomocnik"] and not self.polecenie:
            # `w-tle` tylko pilnuje polecenia, które dostał
            self.polecenie = next((" ".join(a).strip()[:ZLECENIE_MAKS] for a in argi.values()
                                   if a and not any(os.path.basename(x).startswith("w-tle") for x in a[:2])), "")
        if not self.z["log"]:
            # pomocnik oddaje odpowiedź do pliku swojego agenta, a to nie jest log
            odp = self.odpowiedz[1] if self.odpowiedz else None
            self.log = next((p for pid in (pidy[:1] if self.z["pomocnik"] else pidy)
                             if (p := _plik_wyjscia(proc, pid, ("1", "2"), poufny, odp))), None)

    def _wykonuje(self, pid: int) -> None:
        if self.wykonawca is not None:
            self.wykonawca.zamknij()
        self.wykonawca = _Uchwyt(pid) if pid != self.z["pid"] else None

    def podpis(self) -> tuple[str, str]:
        """„Astra: przegląd panelu” to nazwa i opis; bez dwukropka opisem agenta jest zdanie z jego zlecenia."""
        calosc = self.z["opis"].rsplit("; ", 1)[0] if self.z["zegar"] else self.z["opis"]
        nazwa, dwukropek, opis = calosc.partition(": ")
        if not dwukropek or len(nazwa) > 40 or not opis.strip():
            nazwa, opis = calosc, ""
        if " " not in opis.strip():
            opis = (self.agent.opis if self.agent else opis_prac.opis_zlecenia(self.zlecenie)) or opis
        return nazwa, opis.strip()

    def widok(self) -> dict:
        nazwa, opis = self.podpis()
        w = {"nazwa": nazwa, "id": self.id, "rodzaj": "agent" if self.jest_agentem else "program",
             "stan": "czeka" if self.z["zegar"] else "pracuje", "faza": "narzedzie" if self.z["pomocnik"] else "",
             "narzedzie": self.z["narzedzie"], "od": None if self.z["zegar"] else self.z["od"], "koniec": None}
        w.update({k: self.z[k] for k in ("model", "poziom") if self.z["model"] and self.z[k]})
        if self.agent is not None and self.agent.stan is not None:
            dane = self.agent.widok()
            w.update({k: v for k, v in dane.items() if k not in ("nazwa", "stan", "od", "koniec", "opis")})
            if dane["stan"] != "pracuje":        # po odpowiedzi omp czeka jeszcze na własne prace w tle
                w["faza"] = "czeka"
        elif self.z["zegar"]:
            w["teraz"] = self.z["opis"].partition("; ")[2]
        else:
            w["teraz"] = self.teraz
        if self.biezacy:
            w["teraz"] = self.biezacy.z["opis"]
        w["opis"] = opis
        w["podglad"] = self.zrodlo() is not None
        return {k: v for k, v in w.items() if v != "" or k in ("nazwa", "faza", "narzedzie")}

    def zrodlo(self) -> dict | None:
        if self.biezacy:
            krok = self.biezacy.zrodlo()
            if krok:
                if "sesja" not in krok and self.z["log"] and not krok["log"] and self.log:
                    if not krok["odpowiedz"] or self.log != krok["odpowiedz"][1]:
                        krok["log"] = self.log
                return krok
        if self.agent is not None:
            return {"sesja": self.agent.sciezka}
        if self.z["zegar"] or not (self.log or self.z["jednostka"] or self.odpowiedz):
            return None
        return {"zlecenie": self.zlecenie, "polecenie": self.polecenie, "od": self.z["od"], "log": self.log,
                "jednostka": self.z["jednostka"], "odpowiedz": self.odpowiedz, "pomocnik": self.z["pomocnik"]}

    def koniec_do_rozmowy(self, teraz: float, poufny) -> dict | None:
        """Koniec agenta. Program (budowa, tunel, podgląd), krok kolejki i praca bez nazwy go nie mają."""
        if not self._do_rozmowy() or self.koniec is None:
            return None
        kod = self.wykonawca.kod() if self.wykonawca is not None else None
        kod = self.glowny.kod() if kod is None else kod
        return _koniec_pracy(self.pamiec(), self.agent, kod, self.koniec, poufny, teraz - self.koniec < NA_TRANSKRYPT_S)

    def _do_rozmowy(self) -> bool:
        return self.jest_agentem and bool(self.z["opis"]) and not self.powtorka and self.kolejka is None

    def pamiec(self) -> dict | None:
        """To, z czego po restarcie panelu da się odtworzyć koniec tej pracy."""
        if not self._do_rozmowy() or self.z["zegar"]:
            return None
        nazwa, opis = self.podpis()
        p = {"id": self.id, "nazwa": nazwa, "opis": opis, "od": self.z["od"], "model": self.z["model"],
             "poziom": self.z["poziom"]}
        if self.agent is not None and self.agent.syg:
            p["sesja"] = [self.agent.sciezka, self.agent.syg[0]]
        if self.odpowiedz:
            p["odpowiedz"] = str(self.odpowiedz[1])
        return p


def _koniec_pracy(p: dict, agent: Podagent | None, kod: int | None, kiedy: float, poufny, ponow: bool) -> dict:
    """Stan z transkryptu, gdy agent oddał w nim wynik; inaczej z kodu wyjścia. Sam brak procesu nie jest dowodem
    sukcesu: bez kodu i bez potwierdzenia w transkrypcie stan jest niepotwierdzony (`koniec`)."""
    wynik = agent.wynik if agent else ""
    if not agent and p.get("odpowiedz") and poufny:
        wynik = _poczatek_pliku(Path(p["odpowiedz"]), WYNIK_MAKS * 4, ponow=ponow, poufny=poufny).strip()
    if agent and agent.stan in KONIEC:
        stan = agent.stan
    elif kod == 0 and not agent:
        stan = "gotowe"
    elif kod is None and not agent:
        stan = "koniec"
    elif not kod or kod < 0 or kod in (130, 137, 143):
        stan = "przerwany"
    else:
        stan = "blad"
    # krótki opis mówi, która to z podobnych prac, więc stoi przy nazwie („Astra: przegląd panelu”)
    nazwa, opis = (f"{p['nazwa']}: {p['opis']}", "") if 0 < len(p["opis"]) <= 40 else (p["nazwa"], p["opis"])
    dane = agent.widok() if agent else {}
    return {"klucz": f"koniec:{p['id']}", "nazwa": nazwa, "opis": opis, "stan": stan, "od": p["od"], "koniec": kiedy,
            "wynik": wynik, **({"kod": kod} if kod and kod > 0 and stan == "blad" else {}),
            **{k: v for k in ("model", "poziom", "kroki", "zuzycie") if (v := dane.get(k) or p.get(k))}}


class Prace:
    """Prace w tle jednego rozmówcy."""

    def __init__(self, znane: list[dict]):
        self.prace: dict[str, Praca] = {}
        self.znane = znane                       # agenci z poprzedniego startu, dopóki nie wiadomo, czy pracują
        self.lista: list[dict] = []
        self.kiedy = -math.inf

    def tik(self, wpisy: list[dict], teraz: float, proc: Path | None, poufny) -> list[dict]:
        """Jeden obieg; zwraca nowe końce agentów, a widok zostawia w `lista`."""
        obecne = {z["id"] for z in wpisy}
        for z in wpisy:
            if z["id"] in self.prace:
                self.prace[z["id"]].zgloszenie(z)
            else:
                self.prace[z["id"]] = Praca(z, teraz)
        for p in self.prace.values():
            p.zniknal = None if p.id in obecne else p.zniknal or teraz
        konce = self._poza_panelem(obecne, poufny, teraz)
        if self.prace:
            self._powiaz(proc)
        # pomocnicy przed kolejkami: kolejka, która kończy się w tym samym obiegu, ma już odpowiedź ostatniego z nich
        for p in sorted(self.prace.values(), key=lambda p: p.kolejka is None):
            if p.krok(teraz, proc, poufny):
                if p.kolejka is not None and p.koniec is not None:
                    p.kolejka.agent = p.agent
                    p.kolejka.odpowiedz = (p.z["opis"], p.odpowiedz[1]) if p.odpowiedz else None
                try:
                    k = p.koniec_do_rozmowy(teraz, poufny)
                except OSError:
                    continue                    # wpis i uchwyty zostają do odbioru wyniku
                if k:
                    konce.append(k)
                p.zamknij()
                del self.prace[p.id]
        for k in self.prace.values():
            k.biezacy = next((p for p in self.prace.values() if p.kolejka is k and p.koniec is None), None)
            if k.biezacy:
                p = k.biezacy
                k.agent, k.agent_pid = p.agent, p.agent_pid
                k.odpowiedz = (p.z["opis"], p.odpowiedz[1]) if p.odpowiedz else None
                for pole in ("model", "poziom", "narzedzie"):
                    k.z[pole] = p.z[pole]
        self.lista = [p.widok() for p in sorted(self.prace.values(), key=lambda p: (p.z["od"] or 0, p.z["opis"]))
                      if p.widoczna]
        return konce

    def _poza_panelem(self, obecne: set, poufny, teraz: float) -> list[dict]:
        """Agenci, którzy skończyli, gdy panel nie działał. Kodu wyjścia już nie ma, więc stan mówi transkrypt."""
        znane, self.znane, konce = self.znane, [], []
        for z in znane:
            if z["id"] in obecne:
                continue
            agent, kiedy = None, teraz
            sciezka, ino = z.get("sesja") or (None, None)
            try:
                if sciezka and _bezpieczny(Path(sciezka), poufny) and os.stat(sciezka).st_ino == ino:
                    agent = Podagent("", sciezka)
                    odswiez(agent)
                    kiedy = min(teraz, agent.ruch)
                elif z.get("odpowiedz") and _bezpieczny(Path(z["odpowiedz"]), poufny):
                    kiedy = min(teraz, os.stat(z["odpowiedz"]).st_mtime)
                else:
                    z = {k: v for k, v in z.items() if k != "odpowiedz"}
            except FileNotFoundError:
                agent = None
            except OSError:
                self.znane.append(z)             # chwilowy błąd odczytu: następny obieg
                continue
            try:
                konce.append(_koniec_pracy(z, agent, None, kiedy, poufny, teraz < z.get("ponow_do", math.inf)))
            except OSError:
                z.setdefault("ponow_do", teraz + NA_TRANSKRYPT_S)
                self.znane.append(z)
        return konce

    def _powiaz(self, proc: Path | None) -> None:
        """Czujka jednostki i praca, która w tej jednostce zgłosiła się sama, to jedna praca; pomocnik uruchomiony
        przez kolejkę z tej samej listy jest jej krokiem (27.12: dwa Neony w kolejkach stały jako czterech
        pracujących)."""
        zywe = [p for p in self.prace.values() if p.koniec is None and not p.z["zegar"] and not p.powtorka]
        nowe = {p.z["pid"]: p for p in zywe if p.kolejka is None and not p.z["czujka"]}
        if proc is None:
            if (os.name == "posix" and any(not p.z["pomocnik"] for p in zywe)
                    and any(p.z["pomocnik"] or not p.z["narzedzie"] for p in nowe.values())):
                self._powiaz_bez_proc(zywe, nowe)
            return
        for k in zywe:
            if k.z["pomocnik"] or len(nowe) == (k.z["pid"] in nowe):
                continue
            pod_nia = [nowe[pid] for pid in _drzewo(proc, k.z["pid"]) if pid in nowe and nowe[pid] is not k]
            if k.z["czujka"] and pod_nia:
                k.powtorka = True
                continue
            for p in pod_nia:
                if p.z["pomocnik"]:
                    p.kolejka = k

    @staticmethod
    def _powiaz_bez_proc(zywe: list[Praca], nowe: dict[int, Praca]) -> None:
        """macOS: tylko PID, rodzic i nazwa programu bieżącego użytkownika, bez argumentów ani środowiska."""
        try:
            wynik = subprocess.run(["ps", "-x", "-o", "pid=,ppid=,comm="], capture_output=True, timeout=2,
                                   stdin=subprocess.DEVNULL, text=True, errors="replace", check=True)
        except (OSError, subprocess.SubprocessError):
            return
        rodzice = {}
        for wiersz in wynik.stdout.splitlines():
            pola = wiersz.split(None, 2)
            if len(pola) == 3 and pola[0].isdigit() and pola[1].isdigit():
                rodzice[int(pola[0])] = (int(pola[1]), os.path.basename(pola[2]))
        kolejki = {p.z["pid"]: p for p in zywe if not p.z["pomocnik"]}
        for pid, praca in nowe.items():
            for _ in range(DRZEWO_MAKS):
                if pid not in rodzice:
                    break
                rodzic, program = rodzice[pid]
                if pid == praca.z["pid"] and program in AGENCI and not praca.z["narzedzie"]:
                    praca.z["narzedzie"] = program
                pid = rodzic
                k = kolejki.get(pid)
                if k is not None:
                    if k.z["czujka"]:
                        k.powtorka = True
                    elif praca.z["pomocnik"]:
                        praca.kolejka = k
                    break

    def pamiec(self) -> list[dict]:
        return self.znane + [z for p in self.prace.values() if p.koniec is None and (z := p.pamiec())]

    def zamknij(self) -> None:
        for p in self.prace.values():
            p.zamknij()
        self.prace.clear()


def podglad_programu(z: dict, utajnij: Callable[[str], str]) -> dict:
    """Zlecenie, log i odpowiedź pomocnika, kolejki albo programu (`Czujnik.zrodlo`); kroki z logu układa widok."""
    if z["log"]:
        wiersze = ogon_logu(z["log"], PODGLAD_LOGU, z.get("poufny"))
    elif z["jednostka"]:
        try:
            r = subprocess.run(["journalctl", "--user", "--no-pager", "--output=cat", f"--lines={PODGLAD_LINII}",
                                f"--unit={z['jednostka']}"], capture_output=True, stdin=subprocess.DEVNULL, timeout=5)
            wiersze = opis_prac.wiersze_logu(r.stdout.decode("utf-8", "replace"))
        except (OSError, subprocess.TimeoutExpired):
            wiersze = []
    else:
        wiersze = []
    odp = None
    if z["odpowiedz"]:
        odp = {"nazwa": utajnij(z["odpowiedz"][0]),
               "tekst": utajnij(_poczatek_pliku(z["odpowiedz"][1], WYNIK_MAKS * 4, poufny=z.get("poufny")))}
    elif z["pomocnik"]:
        odp = {"nazwa": "", "tekst": ""}
    return {"rodzaj": "log", "tekst": utajnij("\n".join(wiersze[-PODGLAD_LINII:])), "od": z["od"], "odpowiedz": odp,
            "zlecenie": utajnij(z["zlecenie"]), "polecenie": utajnij(z["polecenie"])}


# ------------------------------------------------------------------------------------------------ czujnik
class _Rozmowca:
    """Stan jednego rozmówcy między tikami."""

    def __init__(self, zapis: dict | None, teraz: float):
        z = zapis or {}
        self.skrzynka = ""
        self.katalog: Katalog | None = None
        self.pliki: tuple | None = None          # (sygnatura katalogu sesji, katalog podagentów)
        self.prace = Prace(z.get("prace") or [])
        self.od = float(z.get("od") or teraz)    # końce sprzed tej chwili są załatwione; bez zapisu liczą się od teraz
        self.dawny: str | None = z.get("katalog")
        self.kolejka: list[dict] = []            # końce, które czekają na wpis w rozmowie
        self.ponow = 0.0
        self.zapisane: dict | None = zapis
        self.widok: list[dict] | None = None

    def zapis(self) -> dict:
        return {"od": self.od, "katalog": self.dawny, "prace": self.prace.pamiec()}

    def zamknij(self) -> None:
        if self.katalog is not None:
            self.katalog.zamknij()
        self.prace.zamknij()


class Czujnik:
    """Podagenci i prace sesji wszystkich rozmówców omp; `tik` woła czujnik silnika (wątek tła, co 0,15 s).

    `pomocnicy(wpis)` daje zgłoszone prace (omp_sesje.pomocnicy), `db` rozmowy.db na końce agentów (bez niej nie idą do
    rozmowy), a `budz(wpis)` prosi skrzynkę o proces na zapas po starcie panelu (omp_sesje.obudz_uzywana)."""

    def __init__(self, hub, wpisy: Callable[[], dict], plik_sesji: Callable, *, zegar: Callable[[], float] = time.time,
                 proc: Path | str | None = "/proc", log: Callable[[str], None] | None = None,
                 pomocnicy: Callable | None = None, db=None, utajnij: Callable[[str], str] = str,
                 poufny: Callable[[str], bool] | None = None, budz: Callable | None = None):
        self.hub, self.wpisy, self.plik_sesji, self.zegar = hub, wpisy, plik_sesji, zegar
        self.proc = Path(proc) if proc is not None and Path(proc).is_dir() else None
        self.log = log or (lambda _m: None)
        self.pomocnicy, self.db, self.utajnij, self.poufny, self.budz = pomocnicy, db, utajnij, poufny, budz
        self._rozmowcy: dict[str, _Rozmowca] = {}
        self._stan: dict[str, dict] = {}         # klucz → {podagenci, podagenci_at} (odczyt z innych wątków)
        self._budzenia: list[float] | None = None
        self._nastepny = -math.inf

    def pora(self) -> bool:
        """W spoczynku bez budzenia puli co 150 ms. Pełny obieg kontroluje też procesy i nieodebrane wyniki."""
        teraz = self.zegar()
        if teraz >= self._nastepny:
            return True
        for r in self._rozmowcy.values():
            if r.katalog is not None and r.katalog.czeka_zmiana(teraz):
                return True
        return False

    def tik(self) -> list[dict]:
        teraz = self.zegar()
        wpisy = {f"s:{w.klucz}": w for w in list((self.wpisy() or {}).values())      # klucz rozmówcy (agenci.rozmowcy)
                 if not getattr(w, "blad", "") and getattr(w, "sesje", None) is not None and getattr(w, "sesja", "")}
        self._obudz(wpisy, teraz)
        zdarzenia = []
        for klucz, w in wpisy.items():
            try:
                r = self._rozmowca(klucz, w, teraz)
                if self._krok(r, w, teraz) or r.widok is None:
                    r.widok = [self._bez_sekretow(p) for p in (r.katalog.lista() if r.katalog else []) + r.prace.lista]
                    zdarzenia.append(self._nadaj(klucz, r.widok, teraz))
                self._oddaj_konce(klucz, r, teraz)
            except Exception as exc:                # podagenci to dodatek: nigdy nie psują czujnika rozmówców
                self.log(f"jarvo-hq: podagenci omp: {type(exc).__name__}")
        for klucz in self._rozmowcy.keys() - wpisy.keys():
            self._rozmowcy.pop(klucz).zamknij()
            zdarzenia.append(self._nadaj(klucz, [], teraz))
        self._nastepny = teraz + POMOCNICY_S
        for r in self._rozmowcy.values():
            if self.pomocnicy is not None:
                self._nastepny = min(self._nastepny, r.prace.kiedy + POMOCNICY_S)
            if r.katalog is not None:
                for p in r.katalog._gorace.values():
                    if p.konce:
                        self._nastepny = min(self._nastepny, p.konce[0]["koniec"] + ZWLOKA_S)
        return [z for z in zdarzenia if z is not None]

    def stan(self, klucz: str) -> dict:
        return self._stan.get(klucz) or {"podagenci": [], "podagenci_at": 0.0}

    def na_start(self) -> dict:
        """Także pusta lista: między GET /app a otwarciem strumienia mogła skończyć się ostatnia praca."""
        return {"prace": self._stan.copy()}

    def zrodlo(self, klucz: str, ident: str) -> dict | None:
        """Skąd czytać podgląd wiersza listy: `p.<nazwa>` to podagent, reszta to praca w tle. Ścieżkę zna tylko serwer."""
        r = self._rozmowcy.get(klucz)
        if r is None:
            return None
        if ident.startswith("p."):
            p = r.katalog._podagenci.get(ident[2:]) if r.katalog else None
            z = {"sesja": p.sciezka} if p else None
        else:
            p = r.prace.prace.get(ident)
            # Po wyrejestrowaniu czekamy jeszcze na kod wyjścia, ale to już nie jest wiersz do podglądu.
            z = p.zrodlo() if p and p.widoczna else None
        if not z:
            return None
        if "sesja" in z:
            return z if _bezpieczny(Path(z["sesja"]), self.poufny) else None
        if z["log"] and not _bezpieczny(z["log"], self.poufny):
            z["log"] = None
        if z["odpowiedz"] and not _bezpieczny(z["odpowiedz"][1], self.poufny):
            z["odpowiedz"] = None
        z["poufny"] = self.poufny
        return z if z["log"] or z["odpowiedz"] or z["jednostka"] else None

    def zamknij(self) -> None:
        for klucz in list(self._rozmowcy):
            self._rozmowcy.pop(klucz).zamknij()

    # ------------------------------------------------------------------------------------------------ wnętrze
    def _obudz(self, wpisy: dict, teraz: float) -> None:
        """Start panelu to zwykle aktualizacja albo restart, po których procesy omp śpią."""
        if self._budzenia is None:
            self._budzenia = [teraz + s for s in PO_STARCIE_S] if self.budz is not None else []
        if not self._budzenia or teraz < self._budzenia[0]:
            return
        self._budzenia.pop(0)
        for klucz, w in wpisy.items():
            try:
                self.budz(w)
            except OSError as exc:
                self.log(f"jarvo-hq: sesja {klucz} na zapas: {type(exc).__name__}")

    def _rozmowca(self, klucz: str, w, teraz: float) -> _Rozmowca:
        r = self._rozmowcy.get(klucz)
        skrzynka = str(getattr(w, "skrzynka", None))
        if r is not None and r.skrzynka != skrzynka:
            self._rozmowcy.pop(klucz).zamknij()
            r = None
        if r is None:
            zapis = None
            if self.db is not None:
                try:
                    zapis = json.loads(self.db.meta(f"konce:{klucz}", "null"))
                except ValueError:
                    pass
            r = self._rozmowcy[klucz] = _Rozmowca(zapis if isinstance(zapis, dict) else None, teraz)
            r.skrzynka = skrzynka
        return r

    def _krok(self, r: _Rozmowca, w, teraz: float) -> bool:
        """Podagenci i prace jednego rozmówcy; True = lista mogła się zmienić."""
        zmiana = False
        if self.pomocnicy is not None and teraz - r.prace.kiedy >= POMOCNICY_S:
            r.prace.kiedy, przed = teraz, r.prace.lista
            r.kolejka += r.prace.tik(self.pomocnicy(w), teraz, self.proc, self.poufny)
            zmiana = r.prace.lista != przed
        katalog = self._katalog(r, w)
        if (r.katalog.katalog if r.katalog else None) != katalog:
            if r.katalog is not None:
                r.katalog.zamknij()
                r.katalog = None
            if katalog:
                if r.dawny and r.dawny != katalog and self.db is not None:
                    r.kolejka += konce_dawnej_sesji(r.dawny, r.od, teraz)
                r.dawny = katalog
                r.katalog = Katalog(katalog, proc=self.proc, konce_od=r.od if self.db is not None else math.inf)
            zmiana = True
        return (r.katalog.tik(teraz) if r.katalog is not None else False) or zmiana

    def _katalog(self, r: _Rozmowca, w) -> str | None:
        """Katalog podagentów sesji wpisu; plik sesji szukany ponownie tylko po zmianie katalogu sesji."""
        try:
            s = os.stat(w.sesje)
            syg = (str(w.sesje), w.sesja, s.st_ino, s.st_mtime_ns)
        except (OSError, TypeError):
            syg = None
        if r.pliki is not None and syg is not None and r.pliki[0] == syg:
            return r.pliki[1]
        plik = self.plik_sesji(w)
        katalog = str(plik)[:-6] if plik is not None and str(plik).endswith(".jsonl") else None
        if katalog and os.path.islink(katalog):
            katalog = None
        r.pliki = (syg, katalog)
        return katalog

    def _bez_sekretow(self, p: dict) -> dict:
        return {k: self.utajnij(v) if k in ("nazwa", "opis", "teraz") and v else v for k, v in p.items()}

    def _oddaj_konce(self, klucz: str, r: _Rozmowca, teraz: float) -> None:
        """Nowe końce do rozmowy i zapis stanu. Koniec, którego nie udało się zapisać, czeka na następną próbę."""
        if self.db is None:
            r.kolejka.clear()
            return
        if r.katalog is not None:
            r.kolejka += r.katalog.wez_konce(teraz)
        if teraz < r.ponow:
            return
        r.kolejka.sort(key=lambda k: k["koniec"])
        r.ponow = teraz + PONOW_S                  # zostaje po błędzie bazy i braku rozmowy
        while r.kolejka:
            if not self._dodaj_koniec(klucz, r.kolejka[0], teraz):
                return
            k = r.kolejka.pop(0)
            # wstecz sięgamy tylko do pracy, która jeszcze trwa albo czeka na wpis; powtórkę odrzuca klucz wpisu
            najstarszy = min([k["koniec"], *(x["koniec"] for x in r.kolejka),
                              r.katalog.najstarszy_ruch() if r.katalog else math.inf])
            r.od = max(r.od, najstarszy - ZAPAS_S)
        zapis = r.zapis()
        if zapis != r.zapisane:
            self.db.ustaw_meta(f"konce:{klucz}", json.dumps(zapis, ensure_ascii=False))
            r.zapisane = zapis
        r.ponow = 0.0

    def _dodaj_koniec(self, klucz: str, k: dict, teraz: float) -> bool:
        """Wpis systemowy w rozmowie; False = rozmówca nie ma jeszcze rozmowy. Ten sam klucz niczego nie dodaje."""
        r = self.db.rozmowca(klucz)
        if not r or r["zaplecze"] != "omp" or r["cel"] != klucz[2:] or r.get("usuniety_at") or not r.get("watek_id"):
            return False
        wid = r["watek_id"]
        wynik = self.utajnij(k["wynik"])
        if len(wynik) > WYNIK_MAKS:
            wynik = wynik[:WYNIK_MAKS] + "…"
        skrot = opis_prac.skrot_wyniku(wynik)
        dane = {**{x: v for x, v in k.items() if x != "klucz"}, "typ": "koniec_pracy", "nazwa": self.utajnij(k["nazwa"]),
                "opis": self.utajnij(k.get("opis") or ""), "wynik": wynik, "skrot": skrot, "linki": opis_prac.linki(wynik)}
        co = {"blad": "padł", "przerwany": "zatrzymany", "koniec": "wynik niepotwierdzony"}.get(k["stan"], "skończył")
        ostatni = self.db.wpisy(wid, limit=1)      # czas rośnie z `seq`: oś scala wpisy po czasie
        at = max([min(k["koniec"], teraz)] + [float(w["utworzony_at"]) for w in ostatni])
        otwarty = wid in self.hub.subskrybowane_watki()
        watek = self.db.dodaj_raport(wid, klucz=k["klucz"], tekst=f"{dane['nazwa']}: {co}. {skrot}".rstrip(), dane=dane,
                                     at=at, podglad=f"{dane['nazwa']}: {co}. {skrot}"[:160], otwarty=otwarty)
        if watek:
            self.hub.nadaj("watek.os", {"watek_id": wid, "agent": klucz}, watek_id=wid)
            zmiana = {x: watek.get(x) for x in ("id", "aktywnosc_at", "nieprzeczytane", "status", "podglad")}
            zmiana["podglad_pracy"] = {x: dane[x] for x in ("nazwa", "stan", "skrot")}
            self.hub.nadaj("watek.zmiana", {"watek": zmiana})
            self.hub.nadaj("rozmowca.koniec", {"klucz": klucz, "nazwa": dane["nazwa"], "stan": k["stan"],
                                               "skrot": skrot or dane["opis"], "at": k["koniec"]})
        return True

    def _nadaj(self, klucz: str, lista: list[dict], teraz: float) -> dict | None:
        stary = self._stan.get(klucz)
        self._stan[klucz] = {"podagenci": lista, "podagenci_at": teraz}
        if stary is None and not lista:            # pierwszy tik bez podagentów: nic do pokazania
            return None
        if stary is not None and stary["podagenci"] == lista:
            return None
        z = {"klucz": klucz, "podagenci": lista, "at": teraz}
        self.hub.nadaj("rozmowca.podagenci", z)
        return z
