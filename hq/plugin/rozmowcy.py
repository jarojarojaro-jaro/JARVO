"""Rozmówcy panelu w silniku (centrum §1, §3): lista z konfiguracji, stałe wątki i stan na bieżąco.

- **Lista**: `agenci.rozmowcy` (koordynator, agenci prywatni i biznesowi, wpisy sesje.json z `panel.zaplecze = omp`
  przez `omp_sesje.rozmowcy`). `synchronizuj` zapisuje ją w rozmowy.db (`zsynchronizuj_rozmowcow`: wątek na rozmówcę,
  zniknięty = Archiwum) przy starcie i co minutę.
- **Stan** (wspólny słownik): `pracuje | czeka | wolny | terminal | kolejka | offline`. Hermes z przebiegów wątku
  (zgoda albo pytanie `[[czeka-na-tak]]` = czeka); omp z `omp_sesje.stan` (blokada, dzierżawa, skrzynka). Zmiana
  idzie zdarzeniem `rozmowca.stan` w strumieniu (bez odpytywania przeglądarki); `czeka`/`kolejka` dłużej niż 2 min
  (D2: „nigdy ciche czekanie”) dostaje w zdarzeniu `powiadom: true` raz. Rundę `stany` silnik woła co 2 s i od razu
  po zmianie stanu przebiegu w wątku rozmówcy (`watki`) albo plików omp (`sygnatura_omp`: sam `stat` stan.json,
  `nowe/`, `zrobione/`, `bledy/` skrzynki i pliku sesji); wpisy sesje.json czytane ponownie tylko po zmianie pliku.
  Trwające tury sesji omp z ostatniej rundy daje `tury_omp` (silnik zakłada przebieg turze bez wiadomości z panelu:
  `Rejestr.tura_omp`).
- **Raporty rutyn** (`raporty`, z archiwum Aktualizacji): raport rozmówcy floty idzie do jego wątku jako
  wpis systemu `{typ: rutyna, agent, nazwa}` (oś: `rutyna`), raz na raport (klucz `raport:<id>`),
  z aktywnością i nieprzeczytanymi jak odpowiedź agenta. Patrol (`TYLKO_DECYZJE`) zostaje w Aktualizacjach, a do wątku
  idzie tylko jego linia „Do decyzji: …” (`do_rozmowy`). Przypomnienie założone w rozmowie (`sesja` raportu,
  przypomnienia.py) wraca do niej, także agenta spoza listy rozmówców, a po jej usunięciu do głównej rozmowy agenta.
Testy: tests/test_raporty_w_rozmowach.py, tests/test_przypomnienia.py.
"""

from __future__ import annotations

import re
import time
from pathlib import Path
from typing import Any, Callable, Iterable, Mapping

STANY = ("pracuje", "czeka", "wolny", "w_tle", "terminal", "kolejka", "offline", "limit")
AKTYWNE = ("wysylanie", "przyjety", "pracuje", "czeka_na_ture", "zatrzymywanie")
POWIADOM_PO_S = 120.0
SYNCHRONIZUJ_S = 60.0
TEMAT_S = 10.0
# Rutyny, których raport zostaje w „Aktualizacjach”, a do rozmowy agenta idzie tylko decyzja właściciela (1.12: patrol
# co 30 min wpisywał do rozmowy z Jarvem listę zablokowanych zadań z żargonem): linia „Do decyzji: …” odpowiedzi
# (profiles/jarvo/cron/jobs.yaml, skill `patrol`); bez niej nic nie idzie do rozmowy.
TYLKO_DECYZJE = frozenset({"jarvo-patrol"})
DECYZJA = re.compile(r"^[\s>*_-]*(?:do decyzji|decision needed)[*_]*\s*:[*_]*\s*(.+?)\s*$", re.I | re.M)


_BLAD_KLASA = re.compile(r"^\s*(?:[\w.]+(?:Error|Exception|Timeout|Interrupt)):\s*")
_MODEL_MILCZY = re.compile(r"unresponsive|no response|timed? ?out|stale", re.I)
_SLAD_LINIA = re.compile(r'^(?:Traceback\b|File\s+")', re.I)
_MYSLNIK_RE = re.compile(r"\s*[\u2014\u2013]\s*")
# błąd przypomnienia (raport z rozmowy albo jednorazowy) w języku jego polecenia: (model milczy, powód, bez powodu, potem)
_BLAD_PRZYPOMNIENIA = {
    "pl": ("nie zrobiłem tego, bo model nie odpowiadał.", "nie zrobiłem tego ({}).", "nie zrobiłem tego.",
           " Spróbuję przy następnym terminie."),
    "en": ("not done, because the model did not respond.", "not done ({}).", "not done.",
           " I will try again at the next scheduled time."),
}


def zdanie_bledu(rap: Mapping) -> str:
    """Błąd rutyny jednym zdaniem zamiast śladu stosu Pythona (11.12 Mac właściciela: w rozmowie Jarva stał
    „Traceback … cron/scheduler.py …”); pełny tekst zostaje w pliku raportu (`dane.plik`, „Szczegóły”)."""
    przypomnienie = bool(rap.get("sesja") or rap.get("jednorazowa"))
    en = przypomnienie and rap.get("jezyk") == "en"
    nazwa = str(rap.get("nazwa") or ("Reminder" if en else "Przypomnienie" if przypomnienie else "Rutyna"))
    tekst = str(rap.get("tekst") or "").strip()
    if przypomnienie and rap.get("gotowe_zdanie"):
        return tekst
    if przypomnienie:
        tekst = tekst.removeprefix(f"{nazwa}: ")
    linie = [x.strip() for x in tekst.splitlines() if x.strip()]
    i = next((j for j in range(len(linie) - 1, -1, -1) if _BLAD_KLASA.match(linie[j])), len(linie) - 1)
    ostatnia = _BLAD_KLASA.sub("", " ".join(linie[i:])) if linie else ""
    if _SLAD_LINIA.match(ostatnia):
        ostatnia = ""
    ostatnia = _MYSLNIK_RE.sub(": ", ostatnia).strip()
    if przypomnienie:
        milczy, z_powodem, bez, potem = _BLAD_PRZYPOMNIENIA["en" if en else "pl"]
        if _MODEL_MILCZY.search(ostatnia):
            return f"{nazwa}: {milczy}{'' if rap.get('jednorazowa') else potem}"
        return f"{nazwa}: {z_powodem.format(ostatnia[:160].rstrip('. ')) if ostatnia else bez}"
    if _MODEL_MILCZY.search(ostatnia):
        return f"{nazwa}: nie zrobiłem jej, bo model nie odpowiadał. Spróbuję przy następnym terminie."
    return f"{nazwa}: nie zrobiłem jej ({ostatnia[:160].rstrip('. ')})." if ostatnia else f"{nazwa}: nie zrobiłem jej."


def do_rozmowy(rap: Mapping) -> str:
    """Tekst raportu rutyny do wątku rozmówcy: cały raport (błąd jednym zdaniem), a przy rutynie z TYLKO_DECYZJE samo
    zdanie z linii „Do decyzji:” (pusto, gdy jej nie ma albo raport to błąd rutyny: ten zostaje w Aktualizacjach)."""
    tekst = str(rap.get("tekst") or "")
    if rap.get("rodzaj") not in TYLKO_DECYZJE:
        return zdanie_bledu(rap) if rap.get("blad") else tekst
    m = None if rap.get("blad") else DECYZJA.search(tekst)
    return m.group(1).strip() if m else ""


class Serwis:
    def __init__(self, *, db, agenci, hub, dane: Path | str, omp=None, czytnik=None, czytnik_omp=None,
                 log: Callable[[str], None] | None = None, zegar: Callable[[], float] = time.time):
        self.db, self.agenci, self.hub = db, agenci, hub
        self.dane = Path(dane)
        self.omp, self.czytnik, self.czytnik_omp = omp, czytnik, czytnik_omp
        self._pliki: dict[str, tuple] = {}             # klucz → (sygnatura pliku sesji omp, odpowiedzi w nim)
        self.log = log or (lambda _m: None)
        self.zegar = zegar
        self._lista: list[dict] = []
        self._stany: dict[str, dict] = {}
        self._powiadomione: set[str] = set()
        self._sync_at = 0.0
        self._wpisy: dict[str, Any] = {}
        self._wpisy_syg: tuple | None = None
        self._cele_omp: list[str] = []                   # cele rozmówców omp z ostatniej rundy (czujnik plików)
        self._sesje_pliki: dict[str, tuple] = {}        # klucz wpisu → (sygnatura katalogu sesji, plik sesji)
        self.watki: frozenset[str] = frozenset()        # wątki rozmówców (silnik: budzenie po zmianie przebiegu)
        self._tury: dict[str, dict] = {}                 # klucz rozmówcy omp → {watek_id, agent, tura} trwającej tury
        self.podagenci = None                            # podagenci_omp.Czujnik (silnik): podagenci sesji omp rozmówców

    # ------------------------------------------------------------------------------------------- lista
    def konfiguracja(self) -> list[dict]:
        wpisy = []
        if self.omp is not None:
            try:
                wpisy = self.omp.rozmowcy(self.dane)
            except Exception as exc:                 # zły sesje.json nie psuje floty
                self.log(f"jarvo-hq: rozmówcy omp: {type(exc).__name__}")
        lista = self.agenci.rozmowcy(wpisy)
        for r in lista:
            r["czat"], r["watek_tg"] = "", ""
        return lista

    def synchronizuj(self) -> dict:
        lista = self.konfiguracja()
        wynik = self.db.zsynchronizuj_rozmowcow(lista)
        self._lista = lista
        self._sync_at = self.zegar()
        if wynik["nowe"] or wynik["usuniete"]:
            self.log(f"jarvo-hq: rozmówcy: nowi {len(wynik['nowe'])}, usunięci {len(wynik['usuniete'])}")
            self.hub.nadaj("rozmowcy.lista", {"rozmowcy": self.lista()})
        return wynik

    def lista(self) -> list[dict]:
        """Rozmówcy dla aplikacji (GET /rozmowcy, GET /app): konfiguracja + zapis w bazie + stan."""
        konfig = {r["klucz"]: r for r in self._lista}
        out = []
        for r in self.db.rozmowcy():
            k = konfig.get(r["klucz"], {})
            w = self.db.watek(r["watek_id"]) if r.get("watek_id") else None
            st = self._stany.get(r["klucz"], {})
            out.append({"klucz": r["klucz"], "nazwa": r["nazwa"], "nazwa_en": r["nazwa_en"] or r["nazwa"],
                        "opis": k.get("opis", ""), "opis_en": k.get("opis_en", ""), "zaplecze": r["zaplecze"],
                        "cel": r["cel"], "pokoj": k.get("pokoj", ""), "temat": False,
                        "kolejnosc": r["kolejnosc_wlasna"] if r["kolejnosc_wlasna"] is not None
                        else r["kolejnosc"], "potwierdzenia": bool(k.get("potwierdzenia")), "watek_id": r.get("watek_id"),
                        "stan": r["stan"], "stan_od": r.get("stan_od"), "czeka": st.get("czeka", 0), "inne": st.get("inne", 0),
                        "powod": st.get("powod") or k.get("blad") or "", "terminal_od": st.get("terminal_od"),
                        "limit_do": st.get("limit_do"),
                        "nieprzeczytane": (w or {}).get("nieprzeczytane", 0), "podglad": (w or {}).get("podglad", ""),
                        "aktywnosc_at": (w or {}).get("aktywnosc_at"),
                        **(self.podagenci.stan(r["klucz"]) if self.podagenci is not None and r["zaplecze"] == "omp" else {})})
            if r["zaplecze"] == "omp" and w and w.get("podglad"):
                if koniec := self.db.podglad_pracy(w["id"], w["podglad"]):
                    out[-1]["podglad_pracy"] = koniec
        return out

    # ------------------------------------------------------------------------------------------- raporty rutyn
    def _rozmowa_raportu(self, rap: Mapping, r: Mapping | None) -> str | None:
        """Rozmowa, w której powstało przypomnienie; po usunięciu albo w koszu główna rozmowa agenta, a gdy agent jej
        nie ma (spoza listy rozmówców), główna rozmowa koordynatora. Sesja, której panel nigdy nie prowadził, należy do
        kogoś innego: taki wynik nie wchodzi do żadnej rozmowy."""
        if rap.get("sesja"):
            agent = str(r["cel"] if r else rap.get("profil"))
            z_sesji = self.db.watek_sesji(agent, str(rap["sesja"]))
            w = self.db.watek(z_sesji[0]) if z_sesji else None
            if w and not w.get("usuniety_at"):
                return w["id"]
            if not any(s["sesja_id"] == rap["sesja"] for s in self.db.sesje_czlonkow(agent)):
                self.log(f"jarvo-hq: raport {rap.get('id')}: sesja spoza panelu, bez wpisu w rozmowie")
                return None
            if not r or not r.get("watek_id") or r.get("usuniety_at"):
                k = next((k for k in self._lista if k.get("zrodlo") == "flota" and k.get("kolejnosc") == 1), None)
                r = self.db.rozmowca(k["klucz"]) if k else None
        return r["watek_id"] if r and not r.get("usuniety_at") else None

    def raporty(self, raporty: Iterable[Mapping]) -> int:
        """Raporty rutyn (raporty.Archiwum: {id, profil, rodzaj, nazwa, ts, tekst, blad}) do wątków rozmówców floty.
        Zwraca liczbę dodanych wpisów. Rutyny z TYLKO_DECYZJE (patrol) zostają w Aktualizacjach; do wątku idzie samo
        zdanie z linii „Do decyzji:”. Przed pierwszą udaną synchronizacją nie wiadomo, czyje to rozmowy: wyjątek
        zostawia raporty w kolejce archiwum do następnej rundy."""
        if not self._sync_at:
            raise RuntimeError("lista rozmówców jeszcze niezsynchronizowana")
        rozmowcy = {r["profil"]: r for r in self._lista if r.get("zaplecze") == "hermes" and r.get("profil")}
        dodane = 0
        for rap in sorted(raporty, key=lambda x: float(x["ts"])):
            k = rozmowcy.get(rap.get("profil"))
            r = self.db.rozmowca(k["klucz"]) if k else None
            wid = self._rozmowa_raportu(rap, r)
            tekst = do_rozmowy(rap) if wid else ""
            if not tekst:
                continue
            agent, nazwa = (r["cel"], r["nazwa"]) if r else (rap["profil"], rap["profil"])
            ostatni = self.db.wpisy(wid, limit=1)            # czas rośnie z `seq`: oś scala wpisy po czasie
            at = max([float(rap["ts"])] + [float(w["utworzony_at"]) for w in ostatni])
            # raport zapisany w trakcie tury agenta, a wpisany po niej: późniejszy niż „widział do”, inaczej agent
            # nie dostałby go w bloku kontekstu następnej wiadomości
            widzial = max((float(c.get("widzial_at") or 0) for c in self.db.czlonkowie(wid)), default=0.0)
            if widzial >= at:
                at = widzial + 0.001
            profil, zadanie, stem = str(rap["id"]).split("/", 2)
            plik = self.dane / "profiles" / profil / "cron" / "output" / zadanie / f"{stem}.md"
            w = self.db.dodaj_raport(
                wid, tekst=tekst, klucz=f"raport:{rap['id']}", at=at, otwarty=wid in self.hub.subskrybowane_watki(),
                podglad=f"{nazwa} · {rap['nazwa']}: {' '.join(tekst.split())[:120]}",
                dane={"typ": "rutyna", "agent": agent, "nazwa": rap["nazwa"], "blad": bool(rap.get("blad")),
                      **({"plik": str(plik)} if plik.is_file() else {})})   # brak startu nie zostawia zapisu
            if not w:
                continue
            dodane += 1
            self.hub.nadaj("watek.os", {"watek_id": wid, "agent": agent}, watek_id=wid)
            self.hub.nadaj("watek.zmiana", {"watek": {k: w.get(k) for k in (
                "id", "aktywnosc_at", "nieprzeczytane", "status", "podglad")}})
        if dodane:
            self.log(f"jarvo-hq: raporty rutyn w wątkach rozmówców: {dodane}")
        return dodane

    # ------------------------------------------------------------------------------------------- stan
    def _stan_hermes(self, r: dict) -> dict:
        przebiegi = self.db.przebiegi_watku(r["watek_id"], aktywne=True) if r.get("watek_id") else []
        if any(p["stan"] == "czeka_na_zgode" for p in przebiegi):
            return {"stan": "czeka"}
        if any(p["stan"] in AKTYWNE for p in przebiegi):
            return {"stan": "pracuje"}
        if przebiegi:
            return {"stan": "kolejka", "czeka": len(przebiegi)}
        # obca tura spoza panelu: ta sama sesja jest trzymana przez bramę = pracuje (stan niezależny
        # od kanału, z którego przyszło zlecenie)
        if self.czytnik is not None and r.get("watek_id"):
            rodowod = [s["sesja_id"] for s in self.db.sesje_watku(r["watek_id"], agent=r["cel"])]
            try:
                if rodowod and self.czytnik.dzierzawa(r["cel"], rodowod, self.zegar()):
                    return {"stan": "pracuje"}
            except (ValueError, RuntimeError):
                pass
        w = self.db.watek(r["watek_id"]) if r.get("watek_id") else None
        if (w or {}).get("status") == "czeka":
            return {"stan": "czeka"}
        # tu jest wolny, ale może pracować w innych rozmowach (`inne`: w ilu)
        return {"stan": "wolny", "inne": self.db.rozmowy_w_pracy(r["cel"], AKTYWNE)}

    def _stan_omp(self, r: dict, wpisy: dict) -> dict:
        self._tury.pop(r["klucz"], None)
        w = wpisy.get(r["cel"])
        if w is None:
            return {"stan": "offline", "powod": "brak wpisu"}
        try:
            st = self.omp.stan(w)
        except Exception as exc:
            return {"stan": "offline", "powod": type(exc).__name__}
        # Po końcu tury mogą nadal pracować podagenci bez osobnego wpisu procesu w skrzynce.
        if st.get("stan") == "wolny" and self.podagenci is not None:
            prace = self.podagenci.stan(r["klucz"])["podagenci"]
            if any(p["stan"] == "pracuje" and p.get("rodzaj") != "program" for p in prace):
                st = {**st, "stan": "w_tle"}
        tura = st.get("tura") if st.get("stan") == "pracuje" and isinstance(st.get("tura"), dict) else None
        if tura and tura.get("id") and r.get("watek_id"):
            self._tury[r["klucz"]] = {"watek_id": r["watek_id"], "agent": r["klucz"], "tura": dict(tura)}
        return {"stan": st.get("stan") if st.get("stan") in STANY else "offline", "czeka": int(st.get("czeka") or 0),
                "powod": st.get("powod") or "", "terminal_od": st.get("terminal_od"), "limit_do": st.get("limit_do")}

    def na_start(self) -> dict:
        """Stan z ostatniej rundy, bez odczytu bazy pod blokadą strumienia i bez ponawiania powiadomień."""
        stany = self._stany.copy()
        klucze = (f"s:{cel}" for cel in self._cele_omp)
        return {**self.podagenci.na_start(), "stany_omp": {k: stany[k] for k in klucze if k in stany}}

    def tury_omp(self) -> list[dict]:
        """Trwające tury sesji omp rozmówców z ostatniej rundy stanów: [{watek_id, agent, tura {id, start, klucze, sama}}]."""
        return list(self._tury.values())

    def wpisy_omp(self) -> dict:
        """`omp.wpisy` z pamięci; sesje.json czytany ponownie tylko po zmianie (i-węzeł, mtime, rozmiar)."""
        if self.omp is None:
            return {}
        plik = self.dane / "jarvo" / "konfig" / getattr(self.omp, "PLIK_KONFIGURACJI", "sesje.json")
        try:
            s = plik.stat()
            syg = (s.st_ino, s.st_mtime_ns, s.st_size)
        except OSError:
            syg = None
        if syg is None or syg != self._wpisy_syg:
            try:
                self._wpisy = self.omp.wpisy(self.dane)
            except Exception:
                self._wpisy, syg = {}, None
            self._wpisy_syg = syg
        return self._wpisy

    def _plik_sesji(self, w) -> Path | None:
        """Plik sesji omp wpisu; katalog sesji przeszukiwany ponownie tylko po jego zmianie (nowy plik)."""
        katalog = getattr(w, "sesje", None)
        if katalog is None:
            return self.omp.plik_sesji(w)
        try:
            s = katalog.stat()
        except OSError:
            s = None
        syg = (str(katalog), s.st_ino, s.st_mtime_ns) if s else None
        stary = self._sesje_pliki.get(w.klucz)
        if stary is not None and syg is not None and stary[0] == syg:
            return stary[1]
        plik = self.omp.plik_sesji(w)
        self._sesje_pliki[w.klucz] = (syg, plik)
        return plik

    def sygnatura_omp(self) -> tuple:
        """Sam `stat` (mtime, rozmiar) plików, których zmiana zmienia stan albo oś rozmówców omp: stan.json skrzynki,
        katalogi `nowe/`, `zrobione/`, `bledy/` i plik sesji. Czujnik silnika porównuje kolejne sygnatury."""
        wpisy = self.wpisy_omp()
        out = []
        for cel in self._cele_omp:
            w = wpisy.get(cel)
            if w is None or getattr(w, "blad", "") or w.skrzynka is None:
                continue
            for p in (w.plik_stanu, w.nowe, w.zrobione, w.bledy, self._plik_sesji(w)):
                if p is None:
                    continue
                try:
                    s = p.stat()
                    out.append((str(p), s.st_mtime_ns, s.st_size))
                except OSError:
                    out.append((str(p), None, None))
        return tuple(out)

    def stany(self, tylko_omp: bool = False) -> list[dict]:
        """Jedna runda stanów (wątek tła silnika: co 2 s i po budzeniu); zmiany idą zdarzeniem `rozmowca.stan`.
        `tylko_omp`: budzenie samym czujnikiem plików omp (krok tury, koniec tury) liczy tylko rozmówców omp; stan
        rozmówców Hermesa zmienia przebieg (on budzi pełną rundę) albo dzierżawa obcej tury (runda co 2 s)."""
        teraz = self.zegar()
        if teraz - self._sync_at >= SYNCHRONIZUJ_S:
            self.synchronizuj()
        wpisy = self.wpisy_omp()
        zmienione = []
        rozmowcy = self.db.rozmowcy()
        self.watki = frozenset(r["watek_id"] for r in rozmowcy if r.get("watek_id"))
        self._cele_omp = [r["cel"] for r in rozmowcy if r["zaplecze"] == "omp"]
        for r in rozmowcy:
            if tylko_omp and r["zaplecze"] != "omp":
                continue
            st = self._stan_omp(r, wpisy) if r["zaplecze"] == "omp" else self._stan_hermes(r)
            if r["zaplecze"] == "omp" and r.get("watek_id") and r["cel"] in wpisy:
                self._os_omp(r, wpisy[r["cel"]])
            stary = self._stany.get(r["klucz"])
            if r["stan"] != st["stan"]:
                r = self.db.zmien_rozmowce(r["klucz"], stan=st["stan"])
                self._powiadomione.discard(r["klucz"])
            st["stan_od"] = r.get("stan_od")
            self._stany[r["klucz"]] = st
            powiadom = False
            if st["stan"] in ("czeka", "kolejka") and r["klucz"] not in self._powiadomione \
                    and teraz - float(r.get("stan_od") or teraz) >= POWIADOM_PO_S:
                self._powiadomione.add(r["klucz"])
                powiadom = True
            if stary != st or powiadom:
                zdarzenie = {"klucz": r["klucz"], "stan": st["stan"], "stan_od": r.get("stan_od"),
                             "czeka": st.get("czeka", 0), "powod": st.get("powod") or "",
                             "inne": st.get("inne", 0),
                             "limit_do": st.get("limit_do"),
                             "terminal_od": st.get("terminal_od"), "powiadom": powiadom}
                self.hub.nadaj("rozmowca.stan", zdarzenie)
                zmienione.append(zdarzenie)
        return zmienione

    def _os_omp(self, r: dict, w) -> None:
        """Plik sesji omp urósł (tura z terminala, panelu albo innego kanału, także każdy krok narzędzia): oś wątku na żywo
        (`watek.os`). Aktywność i nieprzeczytane tylko o nowe odpowiedzi kończące turę spoza panelu
        (`czytnik_omp.odpowiedzi`; turę z panelu liczy koniec przebiegu), więc tura z dwudziestoma krokami to jedna
        wiadomość. Licznik z ostatniego odczytu stoi w `meta`, więc odpowiedź z czasu, gdy panel nie działał, liczy się po
        starcie; bez niego i przy nowym pliku sesji (inna ścieżka albo i-węzeł) odczyt tylko zapamiętuje stan."""
        try:
            plik = self._plik_sesji(w)
            s = plik.stat() if plik else None
        except OSError:
            s = None
        syg = (str(plik), s.st_ino, s.st_mtime_ns, s.st_size) if s else None
        stara = self._pliki.get(r["klucz"])
        if stara is not None and stara[0] == syg:
            return
        n = self.czytnik_omp.odpowiedzi(plik) if syg and self.czytnik_omp is not None else None
        if syg is None or n is None:
            # Otwarta rozmowa mogła dotąd być pusta. Pojawienie się pliku musi odświeżyć oś,
            # ale przejściowa odmowa nie może skasować odczytanej wcześniej pozycji.
            self._pliki.setdefault(r["klucz"], (None, None))
            return
        wid, znany, w_ = r["watek_id"], stara is not None, None
        if stara is None or stara[0] is None or stara[0][:2] != syg[:2] or stara[1] != n:
            zapisany, w_ = self.db.odpowiedzi_omp(r["klucz"], wid, *syg[:2], n, at=s.st_mtime_ns / 1e9,
                                                  otwarty=wid in self.hub.subskrybowane_watki())
            znany = znany or zapisany
        self._pliki[r["klucz"]] = (syg, n)
        if znany:
            self.hub.nadaj("watek.os", {"watek_id": wid, "agent": r["klucz"]}, watek_id=wid)
        if w_:
            self.hub.nadaj("watek.zmiana", {"watek": {k: w_.get(k) for k in ("id", "aktywnosc_at", "nieprzeczytane",
                                                                               "status", "podglad")}})
