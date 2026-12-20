"""Podagenci sesji omp rozmówców (Operator, Kernel) na żywo w panelu (docs/HQ.md „Podagenci omp”).

Ślad omp na dysku (sprawdzony 28.11 na omp 19.2.1): sesja to `<sesje>/<znacznik>_<id>.jsonl`, jej podagenci (narzędzie
`task`, także w tle po końcu wywołania) leżą w katalogu o tej samej nazwie bez `.jsonl`: `<Nazwa>.jsonl` (transkrypt,
omp dopisuje linię przy każdym kroku i trzyma plik otwarty, dopóki podagent żyje), `<Nazwa>.md` (wynik) i pusty
`.<Nazwa>.jsonl.lock.os` (nikt go nie trzyma, zostaje po końcu: to nie jest stan). Stan podagenta wynika z ostatnich
wpisów transkryptu, czytanych od ostatniego przeczytanego bajtu:

- `custom` `tool_execution_start` (`data.toolName`) = pracuje, narzędzie w toku (`faza: narzedzie`);
- `message` z rolą `toolResult`, `user`, `developer`, asystent ze `stopReason: toolUse` i `custom_message` (dopisek
  od rodzica) = pracuje, model myśli (`faza: model`);
- asystent ze `stopReason: stop` = gotowe (oddał wynik; omp trzyma go jeszcze ok. 7 min na dopiski, potem
  `session_exit` `dispose`), `aborted` = przerwany, `error` = błąd;
- `custom` `session_exit` (`kind`: normal | signal | process_exit) w trakcie pracy = przerwany (restart omp);
  wznowiony podagent (dopisek, omp po restarcie) dopisuje dalej, więc kolejny wpis pracy = znów pracuje.

Proces omp zabity bez `session_exit` (kill -9, brak prądu) zostawiłby „pracuje” na zawsze: podagent, który pracuje,
a transkrypt stoi CISZA_S, jest sprawdzany (najwyżej raz na SPRAWDZ_S na katalog), czy jakiś proces trzyma jego plik
otwarty (`/proc/<pid>/fd`, najpierw ostatni znany proces omp, pełny przegląd tylko gdy go nie ma); nikt = przerwany.
Bez `/proc` (macOS) przerwany po BEZ_PROC_S ciszy.

Koszt (zmierzony, docs/HQ.md): tik bez zmian to `stat` katalogu podagentów i transkryptów „gorących” (pracuje albo
ruch w ostatnich GORACE_S) plus kawałek pozostałych (cały katalog obchodzony w ZIMNE_OBIEG_S: wznowiony stary
podagent też jest widoczny); nazwy z `scandir` tylko po zmianie mtime katalogu (nowy podagent) i w kolejnych tikach,
dopóki przegląd nie jest o ZIARNO_S późniejszy niż ta zmiana (mtime ma ziarno zegara systemu plików). Zmieniony
transkrypt = odczyt od ostatniego bajtu (pierwszy raz: ostatnie OKNO_START bajtów), z linii tylko początek i koniec
(typ, rola, narzędzie, `stopReason`), bez parsowania JSON i bez treści.

Kontrakt dla panelu:

    Katalog(katalog).tik(teraz) -> bool       jeden katalog podagentów; True = widoczna lista się zmieniła
    Katalog.lista() -> list[dict]             [{nazwa, stan: pracuje|gotowe|przerwany|blad, faza: narzedzie|model|"",
                                               narzedzie, od, koniec, model?, poziom?}] pracujący i skończeni w ostatnich PO_KONCU_S,
                                               po czasie startu
    Czujnik(hub, wpisy, plik_sesji).tik()     wszyscy rozmówcy omp (`s:<wpis>`, agenci.rozmowcy): zmiana listy =
                                               zdarzenie `rozmowca.podagenci` {klucz, podagenci, at}; woła go czujnik
                                               silnika co 0,15 s (silnik._czujnik_omp)
    Czujnik.stan(klucz) -> dict               {podagenci, podagenci_at} do GET /app i GET /rozmowcy (rozmowcy.lista)

Pomocnicy z innych narzędzi (model uruchomiony poleceniem spoza omp, np. Gemini przez agy) stoją na tej samej liście:
`Czujnik(pomocnicy=omp_sesje.pomocnicy)` dokleja wpisy `<skrzynka>/w-tle/<pid>.json` z polem `pomocnik`.
"""
from __future__ import annotations

import ctypes
import datetime
import math
import os
import re
import struct
import sys
import time
from pathlib import Path
from typing import Callable

GORACE_S = 600.0            # pracuje albo transkrypt ruszony w tylu sekundach: `stat` w każdym tiku
ZIMNE_OBIEG_S = 1.0         # pozostałe transkrypty: kawałek na tik, cały katalog w tym czasie (wznowiony stary podagent)
PO_KONCU_S = 20.0           # skończony podagent zostaje na liście („gotowe”) tyle sekund
POMOCNICY_S = 2.0           # pomocnicy z innych narzędzi (wpisy w-tle skrzynki): odczyt co tyle sekund
STARY_S = 6 * 3600.0        # przy pierwszym spojrzeniu ogon czytany tylko w transkryptach ruszonych w tym czasie
CISZA_S = 120.0             # pracuje, a transkrypt stoi tyle: czy proces omp jeszcze trzyma plik
SPRAWDZ_S = 60.0            # sprawdzenie procesów najwyżej raz na tyle (na katalog)
BEZ_PROC_S = 3 * 3600.0     # bez /proc: tyle ciszy w pracy = przerwany
ZIARNO_S = 2.0              # najgrubsze ziarno mtime katalogu (zegar Windows ok. 16 ms, HFS+ 1 s, FAT 2 s)
OKNO_START = 64 * 1024      # pierwszy odczyt (i po podmianie pliku): koniec transkryptu
OKNO_MAKS = 4 * 1024 * 1024  # najdłuższy odczyt naraz (przyrost większy = sam koniec)
GLOWA = 4096                # nagłówek `session` (czas startu) w pierwszych bajtach
PRZOD, TYL = 1024, 4096     # z linii tylko początek (typ, rola, narzędzie) i koniec (stopReason)
NAZWA_RE = re.compile(r"[A-Za-z][A-Za-z0-9_-]{0,63}")
POMIN = frozenset({"changes"})  # `changes.jsonl` w katalogu sesji to dziennik zmian plików, nie podagent
KONIEC = frozenset({"gotowe", "przerwany", "blad"})

_TYP = re.compile(rb'^\{"type": ?"([a-z_]+)"(?:, ?"customType": ?"([A-Za-z_]+)")?')
_ROLA = re.compile(rb'"message": ?\{"role": ?"([A-Za-z]+)"')
_STOP = re.compile(rb'"stopReason": ?"([A-Za-z]+)"')
_NARZ = re.compile(rb'"toolName": ?"([A-Za-z0-9_.:-]{1,64})"')
_MODEL = re.compile(rb'"model": ?"([A-Za-z0-9_./:@-]{1,80})"')
_POZIOM = re.compile(rb'"thinkingLevel": ?"([a-z]{1,12})"')
_CZAS = re.compile(rb'"(?:timestamp|recordedAt)": ?"(\d{4}-\d\d-\d\dT[0-9:.]+Z?)"')


def _epoka(surowy: bytes | None) -> float | None:
    if not surowy:
        return None
    try:
        t = datetime.datetime.fromisoformat(surowy.decode("ascii").replace("Z", "+00:00"))
    except ValueError:
        return None
    return (t if t.tzinfo else t.replace(tzinfo=datetime.timezone.utc)).timestamp()


class Podagent:
    __slots__ = ("nazwa", "sciezka", "syg", "bajt", "stan", "faza", "narzedzie", "od", "koniec", "ruch", "glowa",
                 "zauwazony", "model", "poziom")

    def __init__(self, nazwa: str, sciezka: str):
        self.nazwa, self.sciezka = nazwa, sciezka
        self.syg: tuple | None = None       # (i-węzeł, rozmiar, mtime_ns) z ostatniego `stat`
        self.bajt = 0                       # pozycja po ostatniej pełnej przeczytanej linii
        self.stan: str | None = None        # None = nie wiadomo (stary transkrypt, jeszcze nie czytany)
        self.faza = ""
        self.narzedzie = ""
        self.od: float | None = None
        self.koniec: float | None = None
        self.ruch = 0.0                     # mtime transkryptu (ostatni zapis omp)
        self.glowa = False                  # nagłówek `session` już przeczytany
        self.zauwazony = 0.0                # martwy proces wykryty po czasie: lista liczy PO_KONCU_S od wykrycia
        self.model = ""                     # ostatni wpis `model_change` (dostawca/model), "" = nieznany
        self.poziom = ""                    # ostatni wpis `thinking_level_change` (poziom myślenia)

    def linia(self, ln: bytes, ruch: float) -> None:
        """Jeden wpis transkryptu (pełna linia, bez \\n) do stanu: tylko początek i koniec linii."""
        przod = ln[:PRZOD]
        m = _TYP.match(przod)
        if not m:
            return
        typ, rodzaj = m.group(1), m.group(2)
        if typ == b"custom":
            if rodzaj == b"tool_execution_start":
                n = _NARZ.search(przod)
                self._pracuje("narzedzie", n.group(1).decode("ascii") if n else self.narzedzie)
            elif rodzaj == b"session_exit" and self.stan == "pracuje":
                c = _CZAS.search(ln if len(ln) <= TYL else przod)
                self._koniec("przerwany", _epoka(c.group(1)) if c else ruch)
            return
        if typ == b"custom_message":
            self._pracuje("model")
            return
        if typ == b"model_change":
            self.ustaw_model(ln)
            return
        if typ == b"thinking_level_change":
            m = _POZIOM.search(ln[-TYL:])
            self.poziom = m.group(1).decode("ascii") if m else self.poziom
            return
        if typ == b"session":
            if self.od is None:
                c = _CZAS.search(przod)
                self.od = _epoka(c.group(1)) if c else None
            self.glowa = True
            if self.stan is None:
                self._pracuje("model")
            return
        if typ != b"message":
            return
        r = _ROLA.search(przod)
        rola = r.group(1) if r else b""
        if rola != b"assistant":
            if rola in (b"toolResult", b"user", b"developer", b"bashExecution"):
                self._pracuje("model")
            return
        s = None
        for s in _STOP.finditer(ln[-TYL:]):
            pass
        stop = s.group(1) if s else b""
        if stop in (b"stop", b"aborted", b"error"):
            c = _CZAS.search(przod)
            self._koniec({b"stop": "gotowe", b"aborted": "przerwany"}.get(stop, "blad"), _epoka(c.group(1)) if c else ruch)
        else:
            self._pracuje("model")

    def ustaw_model(self, ln: bytes) -> None:
        m = _MODEL.search(ln[-TYL:])
        self.model = m.group(1).decode("ascii") if m else self.model

    def _pracuje(self, faza: str, narzedzie: str | None = None) -> None:
        self.stan, self.faza, self.koniec, self.zauwazony = "pracuje", faza, None, 0.0
        if narzedzie is not None:
            self.narzedzie = narzedzie

    def _koniec(self, stan: str, kiedy: float | None) -> None:
        self.stan, self.faza, self.koniec = stan, "", kiedy

    def widok(self) -> dict:
        w = {"nazwa": self.nazwa, "stan": self.stan, "faza": self.faza, "narzedzie": self.narzedzie,
             "od": round(self.od, 3) if self.od else None, "koniec": round(self.koniec, 3) if self.koniec else None}
        if self.model:                      # model i poziom myślenia tylko, gdy transkrypt je podał
            w["model"] = self.model
            if self.poziom:
                w["poziom"] = self.poziom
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

    def __init__(self, katalog: Path | str, *, proc: Path | str | None = "/proc", inotify: bool = True):
        self.katalog = str(katalog)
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

    def lista(self) -> list[dict]:
        return self._lista

    def zamknij(self) -> None:
        if self._in is not None:
            self._in.zamknij()
            self._in = None

    # ------------------------------------------------------------------------------------------------ wnętrze
    def _zdarzenia(self, teraz: float) -> bool:
        zm, nowe, usun, tryb = self._in.czytaj()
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
            if n not in self._podagenci and NAZWA_RE.fullmatch(n) and n not in POMIN:
                self._podagenci[n] = self._gorace[n] = Podagent(n, os.path.join(self.katalog, n + ".jsonl"))
                zm.add(n)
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
            p = self._podagenci[n] = Podagent(n, os.path.join(self.katalog, n + ".jsonl"))
            try:
                s = os.stat(p.sciezka)
            except OSError:
                continue
            if teraz - s.st_mtime > STARY_S:
                # stary transkrypt: tylko zapamiętany koniec; dopisek po wznowieniu przeczyta się od tego miejsca
                p.syg, p.bajt, p.ruch = (s.st_ino, s.st_size, s.st_mtime_ns), s.st_size, s.st_mtime
            else:
                self._gorace[n] = p
        self._zimne = sorted(n for n in self._podagenci if n not in self._gorace)
        return zmiana

    def _sprawdz(self, p: Podagent, teraz: float) -> bool:
        """`stat` transkryptu; zmieniony = odczyt od ostatniego bajtu. True = widok podagenta się zmienił."""
        try:
            s = os.stat(p.sciezka)
        except OSError:
            return False
        syg = (s.st_ino, s.st_size, s.st_mtime_ns)
        if syg == p.syg:
            return False
        przed = p.widok()
        if p.syg is None or syg[0] != p.syg[0] or s.st_size < p.bajt:
            p.bajt, p.stan, p.faza, p.koniec = -1, None, "", None     # nowy albo podmieniony plik: od końca
        p.syg, p.ruch = syg, s.st_mtime
        if p.nazwa not in self._gorace:
            self._gorace[p.nazwa] = p
            self._zimne = [n for n in self._zimne if n != p.nazwa]
        self._czytaj(p, s.st_size)
        if not p.glowa and p.stan is not None:
            self._glowa(p)
        return p.widok() != przed

    def _czytaj(self, p: Podagent, rozmiar: int) -> None:
        try:
            with open(p.sciezka, "rb") as f:
                if 0 <= p.bajt and rozmiar - p.bajt <= OKNO_MAKS:
                    f.seek(p.bajt)
                    linie, ile = _linie(f.read(rozmiar - p.bajt), False)
                    start = p.bajt
                else:
                    linie, ile, start = [], 0, 0
                    for okno in (OKNO_START, OKNO_MAKS):
                        start = max(0, rozmiar - okno)
                        f.seek(start)
                        linie, ile = _linie(f.read(rozmiar - start), start > 0)
                        if linie or start == 0:
                            break
        except OSError:
            return
        for ln in linie:
            p.linia(ln, p.ruch)
        if ile:
            p.bajt = start + ile
        elif p.bajt < 0:
            p.bajt = rozmiar

    def _glowa(self, p: Podagent) -> None:
        """Czas startu z nagłówka `session` i model startowy z `model_change` (pierwsze bajty), raz na podagenta;
        późniejsze zmiany modelu przychodzą z końca transkryptu (`linia`)."""
        p.glowa = True
        try:
            with open(p.sciezka, "rb") as f:
                dane = f.read(GLOWA)
        except OSError:
            return
        for ln in dane.split(b"\n")[:-1] if len(dane) == GLOWA else dane.split(b"\n"):
            m = _TYP.match(ln[:PRZOD])
            typ = m.group(1) if m else b""
            if typ == b"session":
                c = _CZAS.search(ln[:PRZOD])
                p.od = _epoka(c.group(1)) if c else p.od
            elif typ == b"model_change" and not p.model:
                p.ustaw_model(ln)
        if p.stan == "pracuje":
            self._model_ze_srodka(p)

    @staticmethod
    def _model_ze_srodka(p: Podagent) -> None:
        """Model i poziom myślenia zmienione w trakcie pracy, zanim panel zaczął patrzeć: ostatnie wpisy
        `model_change` i `thinking_level_change` szukane od końca pliku kawałkami po 1 MB, raz na pracującego
        podagenta (koniec transkryptu, który `linia` już przeczytała, ma pierwszeństwo)."""
        brak = {b'\n{"type":"model_change"': "model"}       # ostatni w pliku wygrywa także z modelem z nagłówka
        if not p.poziom:
            brak[b'\n{"type":"thinking_level_change"'] = "poziom"
        kawalek, zakladka = 1 << 20, 4096
        try:
            with open(p.sciezka, "rb") as f:
                koniec = os.fstat(f.fileno()).st_size
                dno = max(0, koniec - (64 << 20))
                while brak and koniec > dno:
                    start = max(dno, koniec - kawalek)
                    f.seek(start)
                    dane = f.read(koniec - start + zakladka)
                    for z, pole in list(brak.items()):
                        i = dane.rfind(z)
                        if i < 0:
                            continue
                        ln = dane[i + 1:dane.find(b"\n", i + 1) if dane.find(b"\n", i + 1) > 0 else len(dane)]
                        m = (_MODEL if pole == "model" else _POZIOM).search(ln[-TYL:])
                        if m:
                            setattr(p, pole, m.group(1).decode("ascii"))
                        del brak[z]
                    koniec = start
        except OSError:
            return

    def _ochlodz(self, teraz: float) -> None:
        for p in [p for p in self._gorace.values() if p.stan != "pracuje" and teraz - p.ruch > GORACE_S]:
            del self._gorace[p.nazwa]
            self._zimne.append(p.nazwa)

    def _martwi(self, teraz: float) -> bool:
        """Pracuje, a transkrypt stoi CISZA_S: proces omp, który go trzymał, mógł paść bez `session_exit`."""
        cisi = [p for p in self._gorace.values() if p.stan == "pracuje" and teraz - p.ruch > CISZA_S]
        if not cisi or teraz - self._sprawdzone < SPRAWDZ_S:
            return False
        self._sprawdzone = teraz
        zmiana = False
        if self.proc is None:
            for p in cisi:
                if teraz - p.ruch > BEZ_PROC_S:
                    p._koniec("przerwany", p.ruch)
                    p.zauwazony, zmiana = teraz, True
            return zmiana
        trzymane = self._trzymane({p.sciezka for p in cisi})
        for p in cisi:
            if p.sciezka not in trzymane:
                p._koniec("przerwany", p.ruch)
                p.zauwazony, zmiana = teraz, True
        return zmiana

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
        """Które z plików trzyma otwarte jakiś proces: najpierw ostatni znany omp, pełny przegląd /proc gdy brakuje."""
        if self._pid is not None:
            out = self._fd(str(self._pid), sciezki)
            if out == sciezki:
                return out
        out = set()
        try:
            pidy = [x for x in os.listdir(self.proc) if x.isdigit()]
        except OSError:
            return sciezki
        for pid in pidy:
            jest = self._fd(pid, sciezki)
            if jest:
                self._pid = int(pid)
                out |= jest
                if out == sciezki:
                    break
        return out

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


class Czujnik:
    """Podagenci sesji wszystkich rozmówców omp; `tik` woła czujnik silnika (wątek tła, co 0,15 s)."""

    def __init__(self, hub, wpisy: Callable[[], dict], plik_sesji: Callable, *, zegar: Callable[[], float] = time.time,
                 proc: Path | str | None = "/proc", log: Callable[[str], None] | None = None,
                 pomocnicy: Callable | None = None):
        self.hub, self.wpisy, self.plik_sesji, self.zegar, self.proc = hub, wpisy, plik_sesji, zegar, proc
        self.log = log or (lambda _m: None)
        self.pomocnicy = pomocnicy               # omp_sesje.pomocnicy: modele z innych narzędzi na tej samej liście
        self._pomocnicy: dict[str, tuple[float, list[dict]]] = {}   # klucz → (kiedy czytane, lista)
        self._katalogi: dict[str, Katalog] = {}
        self._pliki: dict[str, tuple] = {}       # klucz → (sygnatura katalogu sesji, katalog podagentów)
        self._stan: dict[str, dict] = {}         # klucz → {podagenci, podagenci_at} (odczyt z innych wątków)

    def _katalog(self, klucz: str, w) -> str | None:
        """Katalog podagentów sesji wpisu; plik sesji szukany ponownie tylko po zmianie katalogu sesji."""
        try:
            s = os.stat(w.sesje)
            syg = (str(w.sesje), w.sesja, s.st_ino, s.st_mtime_ns)
        except (OSError, TypeError):
            syg = None
        stary = self._pliki.get(klucz)
        if stary is not None and syg is not None and stary[0] == syg:
            return stary[1]
        plik = self.plik_sesji(w)
        katalog = str(plik)[:-6] if plik is not None and str(plik).endswith(".jsonl") else None
        self._pliki[klucz] = (syg, katalog)
        return katalog

    def tik(self) -> list[dict]:
        teraz = self.zegar()
        zdarzenia, widziane = [], set()
        for w in list((self.wpisy() or {}).values()):
            if getattr(w, "blad", "") or getattr(w, "sesje", None) is None or not getattr(w, "sesja", ""):
                continue
            klucz = f"s:{w.klucz}"                 # klucz rozmówcy omp (agenci.rozmowcy: `s:<wpis>`)
            widziane.add(klucz)
            katalog = self._katalog(klucz, w)
            k = self._katalogi.get(klucz)
            try:
                inni, zmiana = self._inni(klucz, w, teraz)
                if katalog is None:
                    if k is not None:
                        self._katalogi.pop(klucz).zamknij()
                        zmiana = True
                    if zmiana:
                        zdarzenia.append(self._nadaj(klucz, inni, teraz))
                    continue
                if k is None or k.katalog != katalog:
                    if k is not None:
                        k.zamknij()
                    k = self._katalogi[klucz] = Katalog(katalog, proc=self.proc)
                if k.tik(teraz) or zmiana or klucz not in self._stan:
                    zdarzenia.append(self._nadaj(klucz, k.lista() + inni, teraz))
            except Exception as exc:                # podagenci to dodatek: nigdy nie psują czujnika rozmówców
                self.log(f"jarvo-hq: podagenci omp: {type(exc).__name__}")
        for klucz in [k for k in set(self._katalogi) | set(self._pomocnicy) if k not in widziane]:
            if klucz in self._katalogi:
                self._katalogi.pop(klucz).zamknij()
            self._pomocnicy.pop(klucz, None)
            zdarzenia.append(self._nadaj(klucz, [], teraz))
        return [z for z in zdarzenia if z is not None]

    def _inni(self, klucz: str, w, teraz: float) -> tuple[list[dict], bool]:
        """(pomocnicy z innych narzędzi, czy lista się zmieniła); skrzynka czytana najwyżej co POMOCNICY_S."""
        if self.pomocnicy is None:
            return [], False
        kiedy, lista = self._pomocnicy.get(klucz, (0.0, []))
        if teraz - kiedy < POMOCNICY_S:
            return lista, False
        nowa = self.pomocnicy(w)
        self._pomocnicy[klucz] = (teraz, nowa)
        return nowa, nowa != lista

    def zamknij(self) -> None:
        for k in self._katalogi.values():
            k.zamknij()
        self._katalogi.clear()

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

    def stan(self, klucz: str) -> dict:
        return self._stan.get(klucz) or {"podagenci": [], "podagenci_at": 0.0}
