"""Wejście Komputera natywnie (docs/NATYWNIE.md J04, J09): jedyna droga floty do przeglądarki Jarva.

Rdzeń wspólnych klas pochodzi z `infra/komputer/wejscie.py` (sesja MCP, kontrola protokołu, migawki tej sesji,
świeża migawka przed działaniem na element, ukrywanie sekretów, dziennik bez treści, limit działań), a twarde
zasady z `infra/komputer/zasady.py` z zasadami natywnymi przed nimi (`zasady_natywne.py`). Główne cechy:
  - każde zadanie agenta (klucz ekranu sesji: rozmowa Hermesa, karta kanbana albo sama sesja) ma własne okno
    przeglądarki (`sterownik_cdp.okno_dla`): sterownik dostaje każde wywołanie z kluczem zadania, zasady oceniają
    kartę tego zadania, `window_id` cudzej karty to odmowa `cudze_okno`, a koniec ostatniej sesji zadania zwalnia
    jego karty; dwa zadania pracują naraz i żadne nie widzi strony drugiego;
  - kontekst zasad to KontekstCDP: element, punkt i fokus opisuje na żywo sterownik CDP;
  - sterownik działa w tym samym procesie (`sterownik_cdp.Sterownik`), więc wiadomość MCP po ocenie idzie do niego
    przez kolejkę sesji, a odpowiedź wraca tą samą drogą (ukrywanie sekretów, migawki);
  - kanały to potok nazwany z DACL właściciela albo gniazdo 0600 (komputer/kanal.py), a wznowienie po pauzie
    i polecenia usługi (stop, okno, wyczyść) wymagają tokenu właściciela z `<stan>/komputer/wlasciciel.klucz`
    (`jarvo komputer wznow`, HQ po zalogowaniu). Token przeczyta każdy proces właściciela, także agent z pełnym
    terminalem: to granica wobec agenta i stron, nie wobec właściciela.
  - zgoda właściciela na płatność: jego kliknięcie w panelu pod prośbą agenta, zapisane w
    `<dane>/jarvo/state/zgody-platnosci.json` (zgoda_karty.py); strona, treść zadania i argumenty modelu zgody nie
    dają. Bramka podaje pierwszą wiadomością sesji kartę agenta (`notifications/jarvo/karta`: HERMES_KANBAN_TASK
    i HERMES_KANBAN_BOARD pracownika Hermesa): po niej Komputer rozpoznaje zadanie (okno, próby, płatności).
Działanie agenta zasady oceniają dopiero, gdy sterownik skończył poprzednie wywołanie tej sesji (wiadomości wysłane
jedna za drugą bez czekania na wynik nie ocenią fokusu sprzed kliknięcia, które jeszcze czeka w kolejce).
Paczka `run_steps` (do 20 kroków) nie omija zasad: sterownik woła przed każdym krokiem `SesjaNatywna._krok`, czyli
tę samą ocenę co dla pojedynczego wywołania (z limitem działań liczonym na krok), i kończy paczkę na pierwszej
odmowie albo kroku dla właściciela. Paczek JSON-RPC (lista wiadomości) wejście dalej nie przyjmuje.

Ekran w HQ (J10), polecenia kanału `ster` z tokenem właściciela:
  klatka    ostatnia klatka podglądu aktywnej karty (Page.startScreencast, JPEG w base64); `po` = numer klatki,
            którą HQ już ma (czeka do `czekaj` s na nowszą), `jakosc`, `maks` (px dłuższego boku)
  przejmij  pauza właściciela „przejął ekran w HQ”: agent patrzy, ale nie działa
  wejscie   działanie właściciela w aktywnej karcie przez CDP Input.* (sterownik_cdp.wejscie_wlasciciela), bez
            twardych zasad; tylko przy pauzie właściciela (po `przejmij` albo `jarvo komputer pauza`)
  wznow     „Oddaj” w HQ: zdejmuje pauzę, agent zaczyna od nowego stanu okna
W dzienniku zostaje przejęcie, oddanie i rodzaj każdego działania właściciela (bez tekstu, adres tylko z nazwą
serwera); ruchy myszy i kółko bez wpisów.
"""
from __future__ import annotations

import hmac
import json
import os
import queue
import re
import sys
import threading
import time
from collections import deque
from datetime import datetime, timezone
from pathlib import Path
from typing import Callable
from urllib.parse import urlsplit

_INFRA = Path(__file__).resolve().parent.parent / "infra" / "komputer"
if str(_INFRA) not in sys.path:
    sys.path.insert(0, str(_INFRA))
import wejscie  # noqa: E402  (infra/komputer/wejscie.py: rdzeń sesji bez zmian)
import zasady  # noqa: E402

from . import kanal, sterownik_cdp, zasady_natywne, zgoda_karty  # noqa: E402

class _KoniecTury(ValueError):
    """Tura właściciela skończyła się albo została zatrzymana między oceną a kliknięciem płatności."""


class _BezZgody(ValueError):
    """Zgody na płatność nie ma, nie dała się zużyć albo odczytać: kliknięcia nie ma, także w płatności na polecenie."""


MAKS_DZIENNIK = 2 << 20
MAKS_SESJE = 8                    # sesji naraz: dwa połączenia na zadanie (computer_use i `komputer`), kilka zadań
CZAS_KOLEJKI = 60.0               # s czekania na koniec poprzedniego wywołania sesji, zanim zasady ocenią następne
TYLKO_WLASCICIEL = ("wznow", "stop", "okno", "wyczysc", "restart", "klatka", "przejmij", "wejscie")
# Bramka (jarvo_cua.py) podaje przed rozmową kartę kanbana, nad którą pracuje agent (HERMES_KANBAN_TASK i tablica
# HERMES_KANBAN_BOARD z otoczenia pracownika Hermesa): zgodę właściciela z tej karty wejście czyta samo z kanban.db.
# Pierwsze powiadomienie sesji wygrywa; model go nie wyśle (rozmawia przez narzędzia, nie wiadomościami MCP).
KARTA = "notifications/jarvo/karta"
POWOD_PRZEJECIA = "przejął ekran w HQ"
BEZ_WPISU = ("mysz", "kolko")     # działania właściciela bez wpisu w dzienniku (ruch myszy, przewijanie)
# „To już było” (8.12: pracownik 3 razy z rzędu navigate higgsfield.ai → klik „Account menu” → navigate…, a Komputer
# znał tylko limit 120 działań na minutę): ten sam ciąg działań z przejściem pod adres, powtórzony pod rząd,
# dostaje ostrzeżenie w wyniku, a dalsze powtórzenie odmowę `petla`. Klucz działania: narzędzie i cel z dziennika
# (dla navigate serwer, dla kliknięcia rola i napis), liczony na klucz ekranu (karta, rozmowa), więc także po
# ponownym połączeniu tego samego zadania.
PETLA_OSTRZEZENIE = 3
PETLA_ODMOWA = 5
MAKS_CYKL = 6                     # działań w jednym powtarzanym ciągu
# Płatność idempotentna: klik przycisku płatności w karcie, w której wpisano dane karty (pole karty albo fill_card),
# Komputer zapisuje w `<dane>/jarvo/komputer/platnosci.json`. Odstęp dotyczy tylko dawnych wpisów bez stanu.
# Nawigacja nie rezerwuje próby. Cała etykieta, żeby „wybierz i zapłać” pozostało zakupem.
_WYBOR = re.compile(
    r"(?:(?:wybierz|zmień|edytuj) (?:dostawę (?:i|oraz) )?(?:(?:metodę|sposób|formę) )?płatnoś(?:ć|ci)"
    r"|przejdź do (?:kasy|płatności|dostawy i płatności)|dokończ (?:płatność|zakup|zamówienie)|opłać zamówienie"
    r"|(?:complete|continue to) (?:payment|checkout)"
    r"|(?:select|choose|change|edit) (?:shipping and )?payment(?: method)?|proceed to (?:checkout|payment))"
    r"[ ›»→]*", re.I)
_WYBOR_CALY = frozenset({"kup", "kup teraz", "buy now", "checkout", "blik", "przelew"})


def _to_wybor(etykieta: str) -> bool:
    """Przycisk prowadzi do kasy albo wybiera sposób płatności, ale jeszcze nie płaci."""
    return bool(_WYBOR.fullmatch(etykieta)) or etykieta.casefold() in _WYBOR_CALY


_POTWIERDZENIE = re.compile(r"(?:potwierdź|potwierdzam) (?:płatność|zapłatę)|confirm (?:the )?payment", re.I)
PLATNOSC_ODSTEP = 24 * 3600.0
OKNO_PLATNOSCI = 3600.0           # s: tyle karta przeglądarki z wpisanymi danymi karty liczy się jako płatność w toku
WYPELNIJ_KARTE = "fill_card"
WPISZ_HASLO = "fill_password"                # hasło konta z sejfu haseł (nowe: wygenerowane i zapisane)
WLASNE = frozenset({WYPELNIJ_KARTE, WPISZ_HASLO})   # działania sterownika spoza zasad rdzenia, z własną oceną


class Powtorki:
    """Ostatnie działania każdego zadania (klucz ekranu) i liczba powtórzeń ciągu na końcu historii."""

    def __init__(self) -> None:
        self._lock = threading.Lock()
        self._historia: dict = {}

    @staticmethod
    def ile(historia: list) -> int:
        """Ile razy pod rząd na końcu `historia` powtarza się ciąg (1 do MAKS_CYKL działań) z przejściem pod adres."""
        najwiecej = 1
        for d in range(1, MAKS_CYKL + 1):
            cykl = historia[-d:]
            if len(cykl) < d or not any(z[0] == "navigate" for z in cykl):
                continue
            n = 1
            while len(historia) >= (n + 1) * d and historia[-(n + 1) * d:-n * d] == cykl:
                n += 1
            najwiecej = max(najwiecej, n)
        return najwiecej

    def gdyby(self, klucz, znak: tuple) -> int:
        with self._lock:
            return self.ile(list(self._historia.get(klucz, ())) + [znak])

    def dodaj(self, klucz, znak: tuple) -> int:
        with self._lock:
            if klucz not in self._historia and len(self._historia) >= 256:
                self._historia.pop(next(iter(self._historia)))
            h = self._historia.setdefault(klucz, deque(maxlen=MAKS_CYKL * (PETLA_ODMOWA + 1)))
            h.append(znak)
            return self.ile(list(h))


def log(*a: object) -> None:
    if sys.stderr is not None:
        print(f"[{datetime.now().strftime('%H:%M:%S')}] [wejście]", *a, file=sys.stderr, flush=True)


wejscie.log = log                                 # komunikaty rdzenia w tym samym dzienniku usługi


class DziennikNatywny:
    """Dziennik decyzji (`<dane>/jarvo/komputer/dziennik.jsonl`, 2 MB i jedna kopia), ten sam format co w kontenerze."""

    def __init__(self, sciezka: Path) -> None:
        self.sciezka = Path(sciezka)
        self._lock = threading.Lock()
        self.ostatnie: deque = deque(maxlen=200)
        self.sciezka.parent.mkdir(parents=True, exist_ok=True)
        try:
            with open(self.sciezka, encoding="utf-8") as f:
                for linia in deque(f, maxlen=200):
                    try:
                        self.ostatnie.append(json.loads(linia))
                    except json.JSONDecodeError:
                        pass
        except OSError:
            pass

    def zapisz(self, wpis: dict) -> None:
        wpis = {"t": datetime.now(timezone.utc).isoformat(timespec="seconds"), **wpis}
        with self._lock:
            self.ostatnie.append(wpis)
            try:
                if self.sciezka.exists() and self.sciezka.stat().st_size > MAKS_DZIENNIK:
                    os.replace(self.sciezka, self.sciezka.with_name(self.sciezka.name + ".1"))
                with open(self.sciezka, "a", encoding="utf-8") as f:
                    f.write(json.dumps(wpis, ensure_ascii=False) + "\n")
            except OSError as e:
                log("dziennik:", e)


class _Dostepnosc:
    """Zastępstwo AT-SPI z kontenera: drzewo dostępności daje przeglądarka (CDP), więc „działa”, gdy ona działa."""

    def __init__(self, wej: "WejscieNatywne") -> None:
        self._wej = wej

    @property
    def dziala(self) -> bool:
        s = self._wej.sterownik
        return bool(s is not None and s.b.dziala())


class EkranNatywny(wejscie.Ekran):
    """Pauza (z autorem i powodem), sesja przy ekranie i limit działań; pauza w `<dane>/jarvo/komputer/pauza`."""

    def __init__(self, wej: "WejscieNatywne", plik_pauzy: Path) -> None:
        self.dostepnosc = _Dostepnosc(wej)
        self.x11 = None
        self.plik_pauzy = Path(plik_pauzy)
        self.pauza = self._wczytaj()
        self._stan_sesji()

    def _wczytaj(self) -> dict | None:
        try:
            tresc = self.plik_pauzy.read_text(encoding="utf-8")
        except FileNotFoundError:
            return None
        except OSError:
            return {"kto": "wlasciciel", "powod": ""}     # nieczytelny plik pauzy: dalej pauza
        try:
            stan = json.loads(tresc)
        except json.JSONDecodeError:
            stan = None
        if not isinstance(stan, dict):
            return {"kto": "wlasciciel", "od": tresc.strip()[:40], "powod": ""}
        return {"kto": str(stan.get("kto") or "wlasciciel"), "od": str(stan.get("od") or ""),
                "powod": wejscie.czysty_powod(stan.get("powod"))}

    def wstrzymane_dla(self, rozmowa) -> bool:
        pauza = self.pauza
        return bool(pauza and (not rozmowa or not pauza.get("rozmowa") or pauza["rozmowa"] == rozmowa))

    def ustaw_pauze(self, tak: bool, powod: str = "", kto: str = "wlasciciel", rozmowa: str = "") -> None:
        if tak:
            # time.time(), ten sam zegar co czas wiadomości w rozmowy.db (na Windows datetime.now bywa o kilkanaście ms starszy)
            stan = {"kto": kto, "od": datetime.fromtimestamp(time.time(), timezone.utc).isoformat(),
                    "powod": wejscie.czysty_powod(powod)}
            self.plik_pauzy.parent.mkdir(parents=True, exist_ok=True)
            tmp = self.plik_pauzy.with_name(self.plik_pauzy.name + ".tmp")
            tmp.write_text(json.dumps(stan, ensure_ascii=False) + "\n", encoding="utf-8")
            os.replace(tmp, self.plik_pauzy)
            # Po restarcie nie mamy już mapy właścicieli okien, więc zapisana pauza jest globalna.
            if kto == "flota" and rozmowa:
                stan["rozmowa"] = rozmowa
            self.pauza = stan
        else:
            try:
                self.plik_pauzy.unlink()
            except FileNotFoundError:
                pass
            self.pauza = None
            self._po_pauzie()


class _Ocena(threading.local):
    """Ustalenia oceny jednego wywołania, czytane przy jego zapisie. Ocena i zapis idą w jednym wątku (agent albo krok
    paczki w wątku sterownika), więc odczyt, który przyszedł w trakcie paczki, nie wyzeruje kliknięciu płatności strony,
    zgody ani wpisu w historii."""

    proba_weryfikacji: str | None = None              # strona dozwolonej próby okienka „jestem człowiekiem”
    adres_dzialania = ""                              # adres karty przeglądarki, w której idzie oceniane działanie
    okno_dzialania = None
    zgoda_kliku: dict | None = None
    polecenie: str | None = None
    platnosc: tuple[str, str] | None = None           # płatność, którą to działanie wysyła (strona, tytuł karty)
    fokus: dict | None | bool = False                 # pole z fokusem, które oceniły zasady (False: nie pytały)


def _z_oceny(nazwa: str) -> property:
    return property(lambda ctx: getattr(ctx.ocena, nazwa), lambda ctx, wartosc: setattr(ctx.ocena, nazwa, wartosc))


class KontekstCDP(wejscie.KontekstSesji):
    """zasady.Kontekst jednej sesji MCP: migawki tej sesji (rdzeń) + opis celu, punktu i fokusu na żywo z CDP."""

    proba_weryfikacji = _z_oceny("proba_weryfikacji")
    adres_dzialania = _z_oceny("adres_dzialania")
    okno_dzialania = _z_oceny("okno_dzialania")
    zgoda_kliku = _z_oceny("zgoda_kliku")
    polecenie = _z_oceny("polecenie")

    def __init__(self, ekran: EkranNatywny, wej: "WejscieNatywne") -> None:
        super().__init__(ekran)
        self._wej = wej
        self.ocena = _Ocena()
        self.karta: tuple[str, str] | None = None     # (numer karty, tablica) od bramki (KARTA), pierwsza wygrywa
        self.sesja = 0                                # numer sesji (klucz prób weryfikacji bez karty)
        self.zadanie: Callable[[], object] = lambda: None   # klucz zadania agenta (SesjaNatywna.klucz_ekranu)

    @property
    def wstrzymane(self) -> bool:
        klucz = self.zadanie()
        rozmowa = klucz[3] if isinstance(klucz, tuple) and len(klucz) == 4 else None
        return self.ekran.wstrzymane_dla(rozmowa) and not self._wej.wznow_po_wiadomosci(rozmowa)

    @property
    def klucz_weryfikacji(self) -> tuple:
        """Próby okienka „jestem człowiekiem” liczy się na kartę (wszystkie jej sesje), bez karty na sesję."""
        return ("karta", *self.karta) if self.karta else ("sesja", self.sesja)

    def weryfikacja(self, args: dict) -> tuple[str, int, bool]:
        """(strona karty, w którą celuje działanie, liczba prób okienka „jestem człowiekiem” na niej w tej karcie,
        czy strona pokazuje nieudaną weryfikację: napisy ostatniej migawki tego okna albo tekst ramek na żywo)."""
        cel = self.element_celu(args)
        nr = cel[0]["okno"][1] if cel else self._nr_okna(args)
        s = self.sterownik
        okno = s.okno(nr) if s is not None and nr is not None else None
        adres = zasady_natywne.strona(okno.url) if okno is not None else ""
        nieudana = False
        migawki = [m for m in self.migawki.values() if m["okno"][1] == nr]
        if migawki:
            ostatnia = max(migawki, key=lambda m: m["czas"])
            nieudana = any(zasady_natywne.nieudana_weryfikacja(str(e.get("label") or ""))
                           for e in ostatnia["elementy"].values())
        if not nieudana and okno is not None:
            nieudana = s.jest_wzorzec(nr, zasady_natywne.WERYFIKACJA_NIEUDANA)
        if nieudana:
            self._wej.zapisz_weryfikacje(self.klucz_weryfikacji, adres)   # zostaje, choć napis zniknie
        return adres, self._wej.proby_weryfikacji(self.klucz_weryfikacji, adres), nieudana

    def tura_wlasciciela(self) -> str | None:
        klucz = self.zadanie()
        if self.karta or not isinstance(klucz, tuple) or klucz[2]:
            return None
        return zgoda_karty.polecenie_rozmowy(self._wej.kanban, klucz[3])

    def zgody(self) -> frozenset:
        """Zgody właściciela (zasady.Kontekst.zgody): `platnosc` po jego kliknięciu w panelu, w zadaniu i w rozmowie,
        albo gdy to zadanie właśnie wpisało kartę z sejfu na polecenie właściciela (przycisk płatności po niej)."""
        if self.adres_dzialania.startswith("https://"):
            self.polecenie = self.tura_wlasciciela()
            if self.polecenie:
                return frozenset({"platnosc"})
        self.zgoda_kliku = self._wej.zgoda_platnosci(self.adres_dzialania) if self.adres_dzialania else None
        if self.zgoda_kliku or self._wej.karta_bez_klikania(self.zadanie(), self.okno_dzialania, self.adres_dzialania):
            return frozenset({"platnosc"})
        return frozenset()

    @property
    def sterownik(self):
        return self._wej.sterownik

    def _skala(self, args: dict, sc: dict) -> None:
        """Skalę zrzutu zna sterownik (ta sama dla zasad i kliknięcia), więc kontekst jej nie liczy."""

    def _nr_okna(self, args: dict):
        """Karta, na której działa wywołanie: `window_id` albo aktywna karta zadania tej sesji (sterownik daje ją
        zadaniu przy pierwszym wywołaniu, więc zasady oceniają tę samą kartę, na której sterownik zadziała)."""
        nr = args.get("window_id")
        s, zadanie = self.sterownik, self.zadanie()
        if nr is not None or s is None or zadanie is None:
            return nr if nr is not None or s is None else s.aktywne_okno()
        try:
            return s.okno_dla(zadanie)
        except Exception as e:  # noqa: BLE001 - bez karty cel nieznany: zasady odmówią, nigdy nie przepuszczą
            log(f"sesja {self.sesja}: karta zadania: {e!r}")
            return None

    def cel(self, nazwa: str, args: dict) -> dict | None:
        s = self.sterownik
        if s is None:
            return zasady.NIEZNANY
        cel = args.get("target") if isinstance(args.get("target"), dict) else {}
        token = args.get("element_token") or cel.get("element_token")
        if token:
            sid, _, indeks = str(token).rpartition(":")
            return s.opis_elementu(sid, indeks) or zasady.NIEZNANY
        indeks = args.get("element_index", cel.get("element_index"))
        if indeks is not None:
            return s.opis_elementu(str(args.get("snapshot_id") or cel.get("snapshot_id") or ""), indeks) \
                or zasady.NIEZNANY
        x, y = args.get("x", cel.get("x")), args.get("y", cel.get("y"))
        if x is not None and y is not None:
            if args.get("scope") == "desktop":
                return zasady.NIEZNANY
            pid = args.get("pid")
            if pid is not None and pid != s.pid:
                return zasady.NIEZNANY
            return s.opis_w_punkcie(self._nr_okna(args), x, y) or zasady.NIEZNANY
        return None

    def fokus(self, args: dict) -> dict | None:
        s = self.sterownik
        if s is None:
            return zasady.NIEZNANY
        wynik = s.fokus(self._nr_okna(args))
        self.ocena.fokus = zasady.NIEZNANY if wynik is False else wynik
        return self.ocena.fokus

    def oceniony(self, nazwa: str, args: dict) -> dict | None:
        """Element, który przed chwilą oceniły zasady: cel działania albo pole z fokusem. Drugie pytanie o fokus
        przesunęłoby w sterowniku pole, z którym porównuje fokus tuż przed klawiszem."""
        if zasady._celowane(args):
            return self.cel(nazwa, args)
        return self.fokus(args) if self.ocena.fokus is False else self.ocena.fokus

    def program(self, pid: int) -> str:
        return zasady.PROGRAM_PRZEGLADARKI if self.sterownik is not None and pid == self.sterownik.pid else ""

    def aktywne_okno(self) -> int | None:
        return self.sterownik.aktywne_okno(self.zadanie()) if self.sterownik is not None else None

    def pid_okna(self, okno: int) -> int | None:
        s = self.sterownik
        return s.pid if s is not None and s.nalezy(okno, self.zadanie()) else None


class SesjaNatywna(wejscie.Sesja):
    """Jedno połączenie z kanałem `cua`: agent ↔ zasady (rdzeń z kontenera) ↔ sterownik CDP w tym procesie.

    Paczka `run_steps` (sterownik_cdp.run_steps) przechodzi tu jako jedno wywołanie, ale sterownik wykonuje każdy
    jej krok przez `_krok`: tę samą drogę co pojedyncze wywołanie od agenta (twarde zasady z pauzą, oknem zadania
    i limitem działań na minutę, świeży element, wpis w dzienniku, migawki sesji, ukrywanie sekretów), na
    stronie po poprzednim kroku. Odmowa kroku wraca jako jego wynik, sterownik go nie wykonuje i kończy paczkę.
    Paczki JSON-RPC (lista wiadomości) rdzeń dalej odrzuca. Każde wywołanie idzie do sterownika z kluczem zadania
    (`klucz_ekranu`), więc działa tylko na kartach tego zadania (sterownik_cdp: okno zadania agenta)."""

    DOSTEPNE = zasady.DOSTEPNE | {"run_steps"} | WLASNE

    def __init__(self, strumien, wej: "WejscieNatywne") -> None:
        super().__init__(strumien, wej)
        self.ctx = KontekstCDP(wej.ekran, wej)
        self.ctx.sesja = self.nr
        self.ctx.zadanie = lambda: self.klucz_ekranu
        self._kolejka: queue.Queue = queue.Queue()
        self._pracownik: threading.Thread | None = None
        self._konfig: dict = {"capture_scope": "window", "capture_mode": "som", "max_image_dimension": None}
        self._w_toku = 0                              # wiadomości w kolejce sterownika i ta w obsłudze
        self._bezczynny = threading.Condition()
        self.ostatnio = time.monotonic()              # ostatnia wiadomość od agenta (postój: WejscieNatywne.w_uzyciu)
        self._pierwsza = True                         # karta (KARTA) tylko jako pierwsza wiadomość sesji
        self._uwagi: list[str] = []                   # „to już było” i płatność: dopisek do wyniku działania
        self._bank_po_kliku = None
        self._wpis_sejfu = None

    def _od_agenta(self, linia: bytes) -> None:
        self.ostatnio = time.monotonic()
        pierwsza, self._pierwsza = self._pierwsza, False
        if KARTA.encode() in linia:
            try:
                msg = json.loads(linia)
            except (json.JSONDecodeError, UnicodeDecodeError):
                msg = None
            if isinstance(msg, dict) and msg.get("method") == KARTA and msg.get("id") is None:
                if pierwsza:
                    self._karta(msg.get("params"))
                return
        super()._od_agenta(linia)

    def _karta(self, params) -> None:
        """Powiadomienie bramki z kartą agenta (pierwsza wiadomość sesji): numer i tablica sprawdzone wzorcem."""
        params = params if isinstance(params, dict) else {}
        karta, tablica = params.get("karta"), params.get("tablica") or "default"
        if isinstance(karta, str) and zgoda_karty.KARTA.match(karta) \
                and isinstance(tablica, str) and zgoda_karty.TABLICA.match(tablica):
            self.ctx.karta = (karta, tablica)         # zgoda właściciela; klucz ekranu bierze kartę tylko z GRUPA
            log(f"sesja {self.nr}: karta {karta} (tablica {tablica})")

    @property
    def opis_ekranu(self) -> str:
        if not self.karta and self.ctx.karta:         # bramka bez klucza grupy (bez wtyczki), ale z kartą
            return f"karta {self.ctx.karta[0]}"
        return super().opis_ekranu

    def do_sterownika(self, wiadomosc: dict) -> None:
        if self._pracownik is None:
            self._pracownik = threading.Thread(target=self._pracuj, daemon=True, name=f"sterownik-{self.nr}")
            self._pracownik.start()
        with self._bezczynny:
            self._w_toku += 1
        self._kolejka.put(wiadomosc)

    def _pracuj(self) -> None:
        while True:
            msg = self._kolejka.get()
            if msg is None:
                return
            sterownik = self.wejscie.sterownik
            try:
                if sterownik is None:
                    raise RuntimeError("przeglądarka Jarva właśnie startuje")
                odp = sterownik.obsluz_mcp(msg, self._konfig, self._krok, self.klucz_ekranu)
            except Exception as e:  # noqa: BLE001 - błąd sterownika to błąd wywołania, nie koniec sesji
                odp = None if msg.get("id") is None else {
                    "jsonrpc": "2.0", "id": msg.get("id"),
                    "error": {"code": -32603, "message": f"sterownik Komputera: {type(e).__name__}: {str(e)[:200]}"}}
            try:
                if odp is not None:
                    self._z_sterownika(odp)
            finally:
                with self._bezczynny:
                    self._w_toku -= 1
                    self._bezczynny.notify_all()

    def _czekaj_na_sterownik(self) -> bool:
        """Czeka, aż sterownik skończy wszystko, co ta sesja już mu wysłała (False po CZAS_KOLEJKI s)."""
        with self._bezczynny:
            return self._bezczynny.wait_for(lambda: self._w_toku <= 0, CZAS_KOLEJKI)

    def _z_sterownika(self, msg: dict) -> None:
        """Odpowiedź sterownika: zapytanie wejścia (świeża migawka) do niego, reszta przez ukrywanie do agenta."""
        if isinstance(msg.get("id"), str) and msg["id"].startswith(wejscie.WEWNETRZNE) and (
                "result" in msg or "error" in msg):
            with self._wewn_lock:
                czeka = self._wewn.get(msg["id"])
                if czeka is not None:
                    czeka[1] = msg
                    czeka[0].set()
            return
        if "id" in msg and ("result" in msg or "error" in msg):
            msg = self._po_odpowiedzi(msg)
        self.do_agenta(msg)

    def _w_pracowniku(self) -> bool:
        """Wywołanie z wątku sterownika tej sesji, czyli krok paczki run_steps w toku."""
        return threading.current_thread() is self._pracownik

    def _ocen(self, nazwa: str, args) -> zasady.Werdykt:
        self.ctx.proba_weryfikacji = None
        self.ctx.ocena.platnosc = None
        self.ctx.ocena.fokus = False
        odmowa = self._cudze_okno(nazwa, args)
        if odmowa is not None:
            return odmowa
        if nazwa == "run_steps":
            return self._ocen_paczke(args)
        self.ctx.adres_dzialania = ""
        self.ctx.zgoda_kliku = None
        self.ctx.polecenie = None
        # zasady patrzą na stronę po poprzednim działaniu, a nie przed nim (np. klik w pole hasła jeszcze w kolejce);
        # krok paczki ocenia się w wątku sterownika, kiedy poprzedni krok już się skończył
        if nazwa in zasady.DZIALANIA | WLASNE and not self._w_pracowniku() \
                and not self._czekaj_na_sterownik():
            return zasady.Werdykt(zasady.ODMOWA, "zajete", "poprzednie działanie jeszcze trwa; poczekaj na jego "
                                  "wynik i spróbuj znowu")
        if nazwa in WLASNE:
            w = self._ocen_karty(args) if nazwa == WYPELNIJ_KARTE else self._ocen_hasla()
            if w.wolno and self.wejscie.ekran.limit():
                return zasady.Werdykt(zasady.ODMOWA, "limit", f"ponad {wejscie.LIMIT_DZIALAN} działań na minutę; "
                                                              "zwolnij")
        else:
            s = self.wejscie.sterownik
            if nazwa in ("click", "double_click", "type_text", "set_value", "press_key") and s is not None:
                self.ctx.okno_dzialania = self._okno_dzialania(args)
                okno = s.okno(self.ctx.okno_dzialania)
                self.ctx.adres_dzialania = okno.url if okno is not None else ""
            w = super()._ocen(nazwa, args)
        if not w.wolno or nazwa not in zasady.DZIALANIA | WLASNE:
            return w
        if self.wejscie.powtorki.gdyby(self.klucz_ekranu, (nazwa, w.cel or "")) >= PETLA_ODMOWA:
            return zasady.Werdykt(zasady.ODMOWA, "petla", f"to już było: ten ciąg działań (ostatnie: {nazwa} "
                                  f"{w.cel or ''}) powtarzasz pod rząd {PETLA_ODMOWA}. raz, a strona prowadzi w to "
                                  "samo miejsce. Nie powtarzaj go: sprawdź stan sprawy inną drogą (np. czy usługa "
                                  "nie jest już opłacona: konto w serwisie, historia karty płatniczej), zmień sposób "
                                  "albo zakończ z opisem tego, co widzisz", cel=w.cel)
        odmowa = self._druga_platnosc(nazwa, args)
        if odmowa is None:
            self._platnosc_klawiszem(nazwa, args, w)
        return odmowa or w

    def _platnosc_klawiszem(self, nazwa: str, args: dict, w: zasady.Werdykt) -> None:
        """W płatności na polecenie właściciela Enter i spacja też wysyłają płatność, więc próba trafia do historii jak po
        kliknięciu. Bez polecenia płatność klawiszem odrzuca `_ocen_zasad`."""
        if nazwa == "press_key":
            skrot = zasady_natywne._skrot(args, nazwa)
            aktywuje, sam = bool(skrot) and skrot[-1] in zasady.KLAWISZE_AKTYWUJACE, len(skrot) == 1
        else:
            aktywuje, sam = nazwa == "type_text" and any(c in str(args.get("text") or "") for c in "\r\n"), True
        if not aktywuje or w.dane.get("zgoda") != "platnosc" or not self.ctx.polecenie:
            return
        el = self.ctx.oceniony(nazwa, args)
        if sam and zasady.wieloliniowe(el):
            return                                    # nowa linia w uwagach do zamówienia niczego nie wysyła
        przycisk = zasady.przycisk_wrazliwy(el)
        przyciski = [przycisk[0]] if przycisk else [
            t for t in (zasady._etykieta(p) for p in (el or {}).get("formularz") or []) if zasady.kategoria(t)]
        if przyciski and all(map(_to_wybor, przyciski)):
            return
        okno = self.wejscie.sterownik.okno(self.ctx.okno_dzialania)
        if okno is not None:
            self.ctx.ocena.platnosc = (zasady_natywne.strona(okno.url), okno.tytul)

    def _ocen_zasad(self, nazwa: str, args) -> zasady.Werdykt:
        """Zasady natywne przed zasadami rdzenia (także przy ponownej ocenie elementu pod nowym numerem)."""
        maskuj = getattr(self.wejscie.sterownik, "_bez_hasla", None)
        token = zasady.ustaw_maske_hasel(maskuj if callable(maskuj) else None)
        try:
            try:
                w = zasady_natywne.ocen(nazwa, args, self.ctx)
            except Exception as e:  # noqa: BLE001 - błąd zasady to odmowa, nigdy przepuszczenie
                log(f"sesja {self.nr}: błąd zasady natywnej dla {nazwa}: {e!r}")
                return zasady.Werdykt(zasady.ODMOWA, "blad_zasady", "wewnętrzny błąd zasad; działanie wstrzymane")
            if w is not None:
                return w
            w = super()._ocen_zasad(nazwa, args)
            # Tylko klik przechodzi przez kontrolę ceny i trwałą rezerwację próby; na polecenie właściciela także Enter.
            if (w.wolno and w.dane.get("zgoda") == "platnosc" and not getattr(self.ctx, "polecenie", None)
                    and nazwa not in ("click", "double_click", "set_value")):
                if nazwa != "type_text" or any(c in str(args.get("text") or "") for c in "\r\n"):
                    return zasady_natywne.odmowa_skrotu_platnosci()
            return w
        finally:
            zasady.przywroc_maske_hasel(token)

    def _ocen_hasla(self) -> zasady.Werdykt:
        """fill_password: hasło konta wpisuje Komputer z sejfu (rejestracja i logowanie robi agent sam), bez pauzy."""
        if self.ctx.wstrzymane:
            powod = self.ctx.powod_pauzy or "właściciel zatrzymał Komputer"
            return zasady.Werdykt(zasady.WSTRZYMANE, "wstrzymane", f"{powod}; patrzeć wolno, działać nie")
        return zasady.Werdykt(zasady.TAK, cel="hasło z sejfu")

    def _ocen_karty(self, args: dict) -> zasady.Werdykt:
        """fill_card: karta z sejfu od razu na polecenie właściciela; wpis z `bez_zgody: false` tylko przy ważnej
        zgodzie właściciela na płatność (kliknięcie w panelu), która obejmuje domenę tej strony; zawsze bez pauzy."""
        if self.ctx.wstrzymane:
            powod = self.ctx.powod_pauzy or "właściciel zatrzymał Komputer"
            return zasady.Werdykt(zasady.WSTRZYMANE, "wstrzymane", f"{powod}; patrzeć wolno, działać nie")
        nazwa = args.get("card")
        if not isinstance(nazwa, str) or not sterownik_cdp.NAZWA_KARTY.fullmatch(nazwa):
            return zasady.Werdykt(zasady.ODMOWA, "karta", "card: nazwa wpisu karty w sejfie (małe litery, cyfry, "
                                                          "- i _)")
        cel = f"karta z sejfu „{nazwa}”"
        s = self.wejscie.sterownik
        if s is not None and not s.karta_w_sejfie(nazwa):    # najpierw brak karty, nie prośba o zgodę
            return zasady.Werdykt(zasady.ODMOWA, "karta", f"w sejfie nie ma karty „{nazwa}”: zapisz ją z pliku sejfu "
                                  f"konfiguracji z jej danymi poleceniem `jarvo komputer karta {nazwa} --z-pliku "
                                  "<plik>` albo czterema liniami na wejście tego polecenia")
        okno = s.okno(self._okno_dzialania(args)) if s is not None else None
        adres = okno.url if okno is not None else ""
        if adres.startswith("https://") and s.karta_floty(nazwa) and self.ctx.tura_wlasciciela():
            return zasady.Werdykt(zasady.TAK, cel=cel)
        if not adres or not zgoda_karty.obejmuje(zasady_natywne.strona(adres), adres):
            return zasady.Werdykt(zasady.ODMOWA, "platnosc_odbiorca",
                                  "Nie potwierdzono sklepu. Sam adres pośrednika nie wystarcza. Nie wpisano danych.", cel)
        if s.karta_floty(nazwa):
            if self.wejscie.kanban is not None and zgoda_karty.blokada_sejfu(self.wejscie.kanban, adres):
                return zasady.Werdykt(zasady.ODMOWA, "platnosc_wstrzymana",
                                      "Decyzja nie pozwala na kolejną płatność albo nie można jej odczytać. Nie wpisano danych.", cel)
            return zasady.Werdykt(zasady.TAK, cel=f"karta z sejfu „{nazwa}” na polecenie właściciela")
        if self.wejscie.zgoda_platnosci(adres) is None:
            inna = self.wejscie.zgoda_platnosci()
            powod = (f"zgoda właściciela jest na płatność w {inna['odbiorca']}, a ta strona to "
                     f"{zasady_natywne.strona(okno.url) if okno is not None else '?'}" if inna
                     else zasady._bez_zgody("platnosc"))
            return zasady.Werdykt(zasady.CZLOWIEK, "pole_wrazliwe", f"wpisanie karty płatniczej ({powod})", cel,
                                  {"kategoria": "platnosc"})
        return zasady.Werdykt(zasady.TAK, cel=cel)

    def _okno_dzialania(self, args: dict):
        cel = self.ctx.element_celu(args)
        return cel[0]["okno"][1] if cel else self.ctx._nr_okna(args)

    def _druga_platnosc(self, nazwa: str, args: dict) -> zasady.Werdykt | None:
        """Przy nierozliczonej próbie ponowienie wymaga nowej zgody. Rezerwacja następuje w `_zapisz`."""
        s = self.wejscie.sterownik
        if nazwa not in ("click", "double_click") or s is None or not zasady._celowane(args):
            return None
        nr = self._okno_dzialania(args)
        if not self.ctx.polecenie and not self.wejscie.platnosc_w_toku(nr) and self.ctx.zgoda_kliku is None:
            return None
        cel = self.ctx.cel("click", args)
        przycisk = zasady.przycisk_wrazliwy(cel)
        okno = s.okno(nr)
        if not przycisk or przycisk[1] != "platnosc":
            return None
        if self.ctx.polecenie and okno is not None:
            # Decyzja JARO 19.12: na jego polecenie zakupu Komputer nie blokuje żadnego kliknięcia płatności
            # (kolejna próba, kwota, strona); przejście do kasy przechodzi bez wpisu, zapłata tylko z zapisem w historii.
            if not _to_wybor(przycisk[0]):
                self.ctx.ocena.platnosc = (zasady_natywne.strona(okno.url), okno.tytul)
            return None
        if okno is None or not okno.url or okno.url != self.ctx.adres_dzialania:
            return zasady.Werdykt(zasady.ODMOWA, "platnosc_odbiorca", "Strona płatności uległa zmianie. Nie kliknięto.")
        # Fokus w polu kodu nie wysyła formularza, nawet jeśli jego etykieta zawiera „płatność”.
        if (cel.get("rola") in ("entry", "password text")
                and cel.get("atrybuty", {}).get("autocomplete") == "one-time-code"
                and not any(p.get("rola") in zasady.ROLE_DZIALANIA for p in cel.get("przodkowie", []))):
            return None
        if nazwa == "double_click":
            return zasady.Werdykt(zasady.ODMOWA, "platnosc_podwojna", "Płatność wymaga pojedynczego kliknięcia.")
        if _WYBOR.fullmatch(przycisk[0]):
            return None
        swieza = self.ctx.zgoda_kliku
        if swieza and zgoda_karty.niezgodna_platnosc(swieza["kwota"], przycisk[0]):
            return zasady.Werdykt(zasady.ODMOWA, "platnosc_kwota",
                                  "Nie potwierdzono kwoty, waluty lub okresu płatności na przycisku. Nie kliknięto.")
        strona = zasady_natywne.strona(okno.url)
        maskuj = getattr(s, "_bez_hasla", None)
        tytul = maskuj(okno.tytul) if callable(maskuj) else okno.tytul
        try:
            byla = self.wejscie.poprzednia_platnosc(strona, tytul)
        except (OSError, ValueError):
            return zasady.Werdykt(zasady.ODMOWA, "platnosc_odczyt", "Nie można odczytać historii prób płatności.")
        if byla and self.ctx.polecenie and byla.get("polecenie") != self.ctx.polecenie:
            # Historia domeny operatora obejmuje też inne zakupy. Unikalność polecenia sprawdza zapis pod blokadą.
            byla = None
        if byla and swieza and swieza["utworzona"] > byla["t"] and swieza["uzyta_at"] is None:
            byla = None
        if byla and self.ctx.polecenie and byla.get("polecenie") == self.ctx.polecenie \
                and _POTWIERDZENIE.fullmatch(przycisk[0].strip()):
            return None     # ta sama płatność w tej turze: potwierdzenie CVV po 3-D Secure, nie nowa zapłata
        if byla is not None:
            try:
                kiedy = datetime.fromtimestamp(byla["t"]).strftime("%d.%m.%Y %H:%M")
            except (OSError, OverflowError, ValueError):
                return zasady.Werdykt(zasady.ODMOWA, "platnosc_odczyt", "Nieprawidłowa data poprzedniej próby płatności.")
            etykieta = maskuj(przycisk[0]) if callable(maskuj) else przycisk[0]
            return zasady.Werdykt(zasady.CZLOWIEK, "platnosc_byla",
                                  f"Zapisano próbę płatności w {strona} ({kiedy}). Wynik nieznany. "
                                  "Sprawdź historię karty płatniczej i zamówienie w serwisie. "
                                  "Nie ponawiaj przy braku potwierdzenia lub oczekiwaniu na bank. "
                                  "Dopiero po potwierdzonej odmowie poproś właściciela o nową zgodę "
                                  "`[[zgoda-platnosc: <kwota> | <domena>]]`.",
                                  f"„{etykieta[:60]}”", {"kategoria": "platnosc"})
        self.ctx.ocena.platnosc = (strona, tytul)
        return None

    def _zapisz(self, nazwa: str, args, w: zasady.Werdykt) -> None:
        """Wpis w dzienniku z ostatecznym werdyktem (po świeżym elemencie); dozwolona próba okienka „jestem
        człowiekiem” liczy się dopiero tu, więc odmowa `element_zmieniony` albo `zajete` nie zjada jedynej próby.
        Działanie, które pójdzie do sterownika, liczy się w powtórkach zadania i w płatnościach."""
        adres, self.ctx.proba_weryfikacji = self.ctx.proba_weryfikacji, None
        if adres is not None and w.wolno:
            self.wejscie.zapisz_weryfikacje(self.ctx.klucz_weryfikacji, adres)
        platnosc, self.ctx.ocena.platnosc = self.ctx.ocena.platnosc, None
        zapisana = True
        if w.wolno and platnosc is not None:
            try:
                self._zarezerwuj_platnosc(*platnosc)
            except (OSError, ValueError) as e:
                zapisana = False
                log(f"Nie zapisano próby płatności: {type(e).__name__}")
                if isinstance(e, _BezZgody):
                    w.decyzja, w.kod = zasady.ODMOWA, "platnosc_zgoda"
                    w.powod = ("Zgoda na tę płatność jest użyta, wygasła, została cofnięta albo nie da się jej odczytać. Nie "
                               "kliknięto. Nie ponawiaj: sprawdź historię płatności i zamówienie w serwisie, a gdy płatność "
                               "nie doszła, poproś właściciela o nową zgodę `[[zgoda-platnosc: <kwota> | <domena>]]`")
                    try:
                        self.wejscie.zapisz_odrzucona_platnosc(*platnosc, zadanie=str(self.klucz_ekranu),
                                                               polecenie=self.ctx.polecenie)
                    except (OSError, ValueError) as blad:
                        log(f"Nie zapisano odrzuconej próby płatności: {type(blad).__name__}")
                # Na polecenie właściciela brak wpisu w historii nie zatrzymuje kliknięcia, chyba że tura się skończyła.
                elif not self.ctx.polecenie or isinstance(e, _KoniecTury):
                    # Oba wejścia (pojedyncze i paczka) sprawdzają ten sam werdykt przed wysłaniem do sterownika.
                    w.decyzja, w.kod = zasady.ODMOWA, "platnosc_zapis"
                    w.powod = "Nie można zarezerwować tej płatności. Nie kliknięto. Sprawdź zgodę i historię prób."
        s = self.wejscie.sterownik
        maskuj = getattr(s, "_bez_hasla", None)
        maskuj_str = getattr(s, "_bez_hasla_w_strukturze", None)
        if callable(maskuj):
            dane = maskuj_str(w.dane) if callable(maskuj_str) else w.dane
            w = zasady.Werdykt(w.decyzja, w.kod, maskuj(w.powod), maskuj(w.cel), dane)
        super()._zapisz(nazwa, args, w)
        if not w.wolno or nazwa not in zasady.DZIALANIA | WLASNE or not isinstance(args, dict):
            return
        n = self.wejscie.powtorki.dodaj(self.klucz_ekranu, (nazwa, w.cel or ""))
        if n >= PETLA_OSTRZEZENIE:
            self._uwagi.append(f"To już było: ten sam ciąg działań z przejściem pod adres powtarzasz pod rząd {n}. "
                               f"raz, a strona prowadzi w to samo miejsce. Zatrzymaj się i sprawdź stan sprawy inną "
                               f"drogą (np. czy usługa nie jest już opłacona: konto w serwisie, historia karty), zmień "
                               f"sposób albo zakończ z opisem tego, co widzisz; {PETLA_ODMOWA}. powtórzenie Komputer "
                               "odrzuci.")
        if nazwa == WYPELNIJ_KARTE:
            nr = self._okno_dzialania(args)
            s = self.wejscie.sterownik
            okno = s.okno(nr) if s is not None else None
            self._wpis_sejfu = (nr, okno.url) if okno and s.karta_floty(args.get("card")) else None
            self.wejscie.oznacz_bez_klikania(self.klucz_ekranu, None, "")
        elif nazwa in ("type_text", "set_value", "press_key"):
            pole = self.ctx.oceniony(nazwa, args)
            if zasady.pole_platnosci(pole) and not (pole or {}).get("nieznany"):
                self.wejscie.oznacz_platnosc(self._okno_dzialania(args))
        if platnosc is not None:
            okno = s.okno(self.ctx.okno_dzialania)
            if okno and getattr(okno, "gmail_3ds", None):
                self._bank_po_kliku = okno.nr
            zapis = "Zapisano próbę płatności." if zapisana else "Nie udało się zapisać próby płatności w historii prób."
            self._uwagi.append(f"{zapis} Wynik nieznany. Sprawdź historię płatności i konto w serwisie.")

    def _zarezerwuj_platnosc(self, strona: str, tytul: str) -> None:
        zgoda = self.ctx.zgoda_kliku
        karta = self.ctx.karta[0] if self.ctx.karta else ""
        z_sejfu = self.wejscie.karta_bez_klikania(self.klucz_ekranu, self.ctx.okno_dzialania, self.ctx.adres_dzialania)
        polecenie = self.ctx.polecenie
        if polecenie and not self.ctx.tura_wlasciciela():
            raise _KoniecTury("Tura właściciela zakończona")

        def zuzyj(ident: str, adres: str | None) -> None:
            try:
                zuzyta = zgoda_karty.zuzyj_zgode_platnosci(self.wejscie.kanban, ident, strona=adres,
                                                           kto=karta or f"sesja {self.nr}")
            except (OSError, ValueError) as e:
                raise _BezZgody("Nie można odczytać zgody") from e
            if not zuzyta:
                raise _BezZgody("Zgoda użyta lub wygasła")

        if not zgoda and not z_sejfu and not polecenie:
            raise _BezZgody("Brak uprawnienia do płatności")
        if polecenie and polecenie.startswith("zp_"):
            zuzyj(polecenie, None)     # na polecenie klik idzie także bez wpisu w historii, więc zgoda gaśnie przed nim
        self.wejscie.zapisz_platnosc(strona, tytul, karta=karta, zgoda=zgoda,
                                     z_sejfu=z_sejfu, polecenie=polecenie,
                                     zadanie=str(self.klucz_ekranu) if self.klucz_ekranu is not None else "",
                                     zuzyj_zgode=(lambda: zuzyj(zgoda["id"], self.ctx.adres_dzialania)) if zgoda else None)

    def do_agenta(self, wiadomosc: dict) -> None:
        s = self.wejscie.sterownik
        if s is not None and isinstance(wiadomosc, dict):
            maskuj_odp = getattr(s, "_bez_hasla_w_odpowiedzi", None)
            if callable(maskuj_odp) and isinstance(wiadomosc.get("result"), dict):
                maskuj_odp(wiadomosc["result"])
            maskuj = getattr(s, "_bez_hasla", None)
            blad = wiadomosc.get("error")
            if callable(maskuj) and isinstance(blad, dict) and isinstance(blad.get("message"), str):
                blad["message"] = maskuj(blad["message"])
        super().do_agenta(wiadomosc)

    def _po_wyniku(self, nazwa: str | None, args: dict, wynik: dict) -> dict:
        if nazwa == WYPELNIJ_KARTE:
            wpis, self._wpis_sejfu = self._wpis_sejfu, None
            if not wynik.get("isError") and (wynik.get("structuredContent") or {}).get("ok"):
                nr = self._okno_dzialania(args)
                self.wejscie.oznacz_platnosc(nr)
                if wpis and wpis[0] == nr:
                    self.wejscie.oznacz_bez_klikania(self.klucz_ekranu, *wpis)
        wynik = super()._po_wyniku(nazwa, args, wynik)
        if nazwa in ("click", "press_key", "type_text"):
            bank, self._bank_po_kliku = self._bank_po_kliku, None
            if bank is not None and not wynik.get("isError") and isinstance(wynik.get("structuredContent"), dict):
                wynik["structuredContent"]["bank_po_kliku"] = bank
        uwagi, self._uwagi = self._uwagi, []
        if uwagi and isinstance(wynik, dict):
            tekst = " ".join(uwagi)
            wynik.setdefault("content", []).append({"type": "text", "text": tekst})
            sc = wynik.get("structuredContent")
            if isinstance(sc, dict):
                sc["warning"] = tekst
                if isinstance(sc.get("message"), str):
                    sc["message"] += f" {tekst}"
        maskuj_odp = getattr(self.wejscie.sterownik, "_bez_hasla_w_odpowiedzi", None)
        return maskuj_odp(wynik) if callable(maskuj_odp) else wynik

    def _ekran_sesji(self, nazwa: str) -> zasady.Werdykt | None:
        """Natywnie każde zadanie agenta ma własne okno przeglądarki (sterownik_cdp.okno_dla), więc sesje różnych
        zadań nie czekają na siebie (`zajete` z rdzenia jest dla ekranu kontenera, który widać w całości)."""
        return None

    def _cudze_okno(self, nazwa: str, args) -> zasady.Werdykt | None:
        """`window_id` karty innego zadania agenta: odmowa przed zasadami (zasady nie opisują cudzej strony)."""
        s = self.wejscie.sterownik
        nr = args.get("window_id") if isinstance(args, dict) else None
        if s is None or nr is None or nazwa not in sterownik_cdp.OKNOWE or s.okno(nr) is None \
                or s.nalezy(nr, self.klucz_ekranu):
            return None
        return zasady.Werdykt(zasady.ODMOWA, "cudze_okno", sterownik_cdp.CUDZE_OKNO, cel=f"okno {nr}")

    def _ocen_paczke(self, args: dict) -> zasady.Werdykt:
        """Sama paczka: przy pauzie nie idzie wcale; inaczej przechodzi do sterownika, a każdy jej krok ocenia `_krok`
        przed wykonaniem (paczka bez wejścia nie działa: sterownik bez `wykonaj` odmawia)."""
        if self.ctx.wstrzymane:
            powod = self.ctx.powod_pauzy or "właściciel zatrzymał Komputer"
            return zasady.Werdykt(zasady.WSTRZYMANE, "wstrzymane", f"{powod}; patrzeć wolno, działać nie")
        kroki = args.get("steps")
        return zasady.Werdykt(zasady.TAK, cel=f"{len(kroki) if isinstance(kroki, list) else 0} kroków")

    def _krok(self, nazwa: str, args: dict) -> dict:
        """Jeden krok paczki (także migawka do celu napisem i obserwacja), wołany przez sterownik w jego wątku przed
        każdym krokiem: ocena zasad (okno zadania, pauza, limit działań), świeży element, dziennik, sterownik,
        migawka w kontekście sesji i sekrety ukryte. Odmowa: wynik odmowy, sterownik kroku nie dostaje."""
        if nazwa not in self.DOSTEPNE or nazwa == "run_steps":   # paczka w paczce i narzędzia spoza listy
            w = zasady.Werdykt(zasady.ODMOWA, "narzedzie", f"{nazwa} nie może być krokiem paczki")
        else:
            w = self._ocen(nazwa, args)
            if w.wolno and nazwa in zasady.DZIALANIA:
                w, args = self._swiezy_element(nazwa, args, w)
        self._zapisz(nazwa, args, w)
        if not w.wolno:
            return zasady.wynik_odmowy(w)
        sterownik = self.wejscie.sterownik
        if sterownik is None:
            return zasady.wynik_odmowy(zasady.Werdykt(zasady.ODMOWA, "przegladarka", "przeglądarka Jarva właśnie "
                                                                                     "startuje"))
        return self._po_wyniku(nazwa, args, sterownik.wywolaj(nazwa, args, self._konfig, wl=self.klucz_ekranu))

    def _zapytaj_sterownik(self, nazwa: str, args: dict) -> dict | None:
        # krok paczki: sterownik wykonuje paczkę w tym samym wątku, więc świeża migawka idzie do niego wprost
        # (przez kolejkę czekałaby na koniec paczki)
        if self._w_pracowniku():
            sterownik = self.wejscie.sterownik
            return None if sterownik is None else {"result": sterownik.wywolaj(nazwa, args, self._konfig,
                                                                               wl=self.klucz_ekranu)}
        return super()._zapytaj_sterownik(nazwa, args)

    def zamknij(self) -> None:
        # agent mógł wysłać wszystko i zamknąć swoją stronę: odpowiedzi na wiadomości w kolejce jeszcze do niego idą
        self._kolejka.put(None)
        if self._pracownik is not None and self._pracownik is not threading.current_thread():
            self._pracownik.join(timeout=30)
        super().zamknij()


class WejscieNatywne:
    """Kanały `cua` (sesje MCP) i `ster` (stan, pauza, wznowienie, dziennik, polecenia usługi)."""

    def __init__(self, katalog_danych: Path, token: str,
                 polecenie_uslugi: Callable[[str, dict], dict] | None = None, kanban: Path | None = None) -> None:
        self.sterownik = None                      # ustawia usługa po starcie (i po restarcie) przeglądarki
        self.dziennik = DziennikNatywny(Path(katalog_danych) / "dziennik.jsonl")
        self.ekran = EkranNatywny(self, Path(katalog_danych) / "pauza")
        self.sesje: set = set()
        self._lock = threading.Lock()
        self.srodowisko: dict = {}
        self._token = token
        self.polecenie_uslugi = polecenie_uslugi or (lambda _co, _p: {"ok": False, "blad": "brak usługi"})
        self.kanban = Path(kanban) if kanban is not None else None   # `<dane>` Hermesa (None: bez zgód na płatność)
        self._weryfikacje: dict[tuple, dict[str, int]] = {}   # karta albo sesja -> strona -> próby „jestem człowiekiem”
        self.powtorki = Powtorki()                 # „to już było”: ostatnie działania każdego zadania
        self._plik_platnosci = Path(katalog_danych) / "platnosci.json"
        self._okna_platnosci: dict = {}            # karta przeglądarki -> chwila wpisania danych karty (monotonic)
        self._bez_klikania: dict = {}              # zadanie -> chwila wpisania karty z sejfu bez kliknięcia (monotonic)

    def oznacz_platnosc(self, nr) -> None:
        """W karcie przeglądarki `nr` wpisano dane karty płatniczej: następny klik płatności w niej to płatność."""
        if nr is not None:
            with self._lock:
                self._okna_platnosci[nr] = time.monotonic()

    def oznacz_bez_klikania(self, klucz, nr, adres: str) -> None:
        """Tylko formularz, w którym sterownik zakończył wpisywanie z sejfu z powodzeniem."""
        if klucz is None:
            return
        with self._lock:
            if nr is None or not adres:
                self._bez_klikania.pop(klucz, None)
            else:
                self._bez_klikania[klucz] = (time.monotonic(), nr, adres)

    def karta_bez_klikania(self, klucz, nr, adres: str | None) -> bool:
        if klucz is None or nr is None or not adres:
            return False
        with self._lock:
            wpis = self._bez_klikania.get(klucz)
        return (wpis is not None and time.monotonic() - wpis[0] < OKNO_PLATNOSCI
                and wpis[1] == nr and wpis[2] == adres
                and (self.kanban is None or not zgoda_karty.blokada_sejfu(self.kanban, adres)))

    def platnosc_w_toku(self, nr) -> bool:
        with self._lock:
            t = self._okna_platnosci.get(nr)
        return t is not None and time.monotonic() - t < OKNO_PLATNOSCI

    def _platnosci(self) -> list[dict]:
        try:
            wpisy = json.loads(self._plik_platnosci.read_text(encoding="utf-8"),
                               object_pairs_hook=zgoda_karty.jednoznaczny_obiekt)
        except FileNotFoundError:
            return []
        if not isinstance(wpisy, list) or not all(
                isinstance(w, dict) and type(w.get("t")) in (int, float) and 0 < w["t"] < 1e12
                and isinstance(w.get("strona"), str) and w["strona"] and isinstance(w.get("tytul"), str)
                and ("stan" not in w or w["stan"] == "wynik_nieznany")
                for w in wpisy):
            raise ValueError("Niepoprawna historia prób płatności")
        return wpisy

    @staticmethod
    def _ta_sama_proba(w: dict, strona: str, tytul: str, teraz: float) -> bool:
        if w["strona"] != strona or w.get("odrzucona"):
            return False
        # Zmiana tytułu po przejściu do banku ani upływ doby nie są dowodem odmowy.
        if w.get("stan") == "wynik_nieznany":
            return True
        return w["tytul"] == tytul[:120] and teraz - w["t"] < PLATNOSC_ODSTEP

    def poprzednia_platnosc(self, strona: str, tytul: str) -> dict | None:
        """Ostatnia nierozliczona próba w sklepie lub zgodny historyczny wpis z ostatniej doby."""
        wpisy = self.platnosci_strony(strona, tytul)
        return wpisy[-1] if wpisy else None

    def platnosci_strony(self, strona: str, tytul: str) -> list[dict]:
        """Nierozliczone próby i zgodne historyczne wpisy z ostatniej doby, od najstarszego."""
        with self._lock:
            teraz = time.time()
            return [w for w in self._platnosci() if self._ta_sama_proba(w, strona, tytul, teraz)]

    def _podmien_platnosci(self, wpisy: list[dict]) -> None:
        from jarvo.przenosne import zapisz_atomowo
        zapisz_atomowo(self._plik_platnosci, json.dumps(wpisy, ensure_ascii=False), tryb=0o600)
        zgoda_karty.utrwal_katalog(self._plik_platnosci)

    def zapisz_odrzucona_platnosc(self, strona: str, tytul: str, zadanie: str = "",
                                  polecenie: str | None = None) -> None:
        """Próba zatrzymana przed kliknięciem, bo zgoda nie dała się zużyć. Zostaje w historii, ale nie liczy się jako
        płatność o nieznanym wyniku."""
        from jarvo.przenosne import Zamek
        with self._lock, Zamek(self._plik_platnosci.with_suffix(".lock")):
            self._podmien_platnosci(self._platnosci() + [
                {"t": time.time(), "strona": strona, "tytul": tytul[:120], "zadanie": zadanie, "polecenie": polecenie,
                 "odrzucona": True}])

    def zapisz_platnosc(self, strona: str, tytul: str, karta: str = "", z_sejfu: bool = False,
                        zadanie: str = "", zgoda: dict | None = None, polecenie: str | None = None,
                        zuzyj_zgode: Callable[[], None] | None = None) -> None:
        """Trwała rezerwacja przed wywołaniem sterownika. Dwie sesje mogły równolegle przejść ocenę. `zuzyj_zgode` rusza
        na końcu, pod blokadą historii i po jej zapisie: gdy próby nie da się zapisać, jednorazowa zgoda właściciela
        zostaje nieużyta, a gdy to zgoda nie da się zużyć, próba znika z historii (kliknięcia nie ma)."""
        from jarvo.przenosne import Zamek
        if not strona:
            raise ValueError("Brak strony płatności")
        with self._lock, Zamek(self._plik_platnosci.with_suffix(".lock")):
            wpisy = self._platnosci()
            teraz = time.time()
            if not polecenie and any(self._ta_sama_proba(x, strona, tytul, teraz) and
                   (not zgoda or x["t"] >= zgoda["utworzona"]) for x in reversed(wpisy)):
                raise ValueError("Istnieje już próba tej płatności")
            wpisy.append({"t": teraz, "strona": strona, "tytul": tytul[:120], "karta": karta,
                          "z_sejfu": bool(z_sejfu), "zadanie": zadanie, "zgoda": zgoda["id"] if zgoda else None,
                          "stan": "wynik_nieznany", "polecenie": polecenie})
            self._podmien_platnosci(wpisy)
            if zuzyj_zgode is not None:
                try:
                    zuzyj_zgode()
                except ValueError:
                    self._podmien_platnosci(wpisy[:-1])
                    raise
        self.dziennik.zapisz({"narzedzie": "platnosc", "decyzja": "zapisana", "cel": f"{strona} „{tytul[:60]}”"})

    def proby_weryfikacji(self, klucz: tuple, strona: str) -> int:
        with self._lock:
            return self._weryfikacje.get(klucz, {}).get(strona, 0)

    def zapisz_weryfikacje(self, klucz: tuple, strona: str) -> None:
        """Próba okienka „jestem człowiekiem” (albo nieudana weryfikacja) na stronie, na kartę albo sesję; pamięć
        usługi Komputera (do restartu), najwyżej 256 kart i sesji."""
        with self._lock:
            if klucz not in self._weryfikacje and len(self._weryfikacje) >= 256:
                self._weryfikacje.pop(next(iter(self._weryfikacje)))
            strony = self._weryfikacje.setdefault(klucz, {})
            strony[strona] = strony.get(strona, 0) + 1

    def zgoda_platnosci(self, strona: str | None = None) -> dict | None:
        """Ważna zgoda właściciela na płatność (kliknięcie w panelu, zgoda_karty.zgoda_platnosci), czytana za każdym
        razem; `strona`: adres karty przeglądarki, na której ma pójść płatność (zgoda musi ją obejmować)."""
        return zgoda_karty.zgoda_platnosci(self.kanban, strona) if self.kanban is not None else None

    def koniec_sesji(self, sesja) -> None:
        with self._lock:
            ostatnia = not any(s is not sesja and s.klucz_ekranu == sesja.klucz_ekranu for s in self.sesje)
            if ostatnia:
                # Po wznowieniu zadanie może odzyskać ten sam numer okna i adres, ale już inny formularz.
                self._bez_klikania.pop(sesja.klucz_ekranu, None)
                self.ekran.zwolnij(sesja.klucz_ekranu)   # ostatnia sesja grupy ekranu: ekran wolny od razu
            if sesja in self.sesje:
                self.sesje.discard(sesja)
                log(f"sesja {sesja.nr}: koniec")
        s = self.sterownik
        if ostatnia and s is not None:
            try:
                s.zwolnij_okna(sesja.klucz_ekranu)     # koniec zadania: jego karty wolne (najstarsze zamknięte)
            except Exception as e:  # noqa: BLE001 - przeglądarka mogła właśnie paść; karty wróci restart
                log(f"sesja {sesja.nr}: zwolnienie kart zadania: {e!r}")

    def w_uzyciu(self, cisza: float, teraz: float | None = None) -> bool:
        """Czy ktoś korzysta z ekranu albo ekran na kogoś czeka (usługa nie parkuje wtedy kart): pauza (prośba
        Jarva do właściciela albo przejęcie w HQ: strona ma zostać taka, jaka jest) albo sesja Jarva, od
        której przyszła wiadomość w ostatnich `cisza` s. Sesja otwarta, ale milcząca dłużej, nie liczy się: Hermes
        trzyma sterownik otwarty do godziny po turze agenta w bramie. `teraz`: zegar monotoniczny."""
        if self.ekran.wstrzymane:
            return True
        teraz = time.monotonic() if teraz is None else teraz
        with self._lock:
            return any(teraz - s.ostatnio < cisza for s in self.sesje)

    def obsluz_cua(self, strumien) -> None:
        with self._lock:
            if len(self.sesje) >= MAKS_SESJE:
                strumien.close()
                return
            sesja = SesjaNatywna(strumien, self)
            self.sesje.add(sesja)
        log(f"sesja {sesja.nr}: start (PID klienta {kanal.pid_klienta(strumien)})")
        sesja.obsluz()

    def wlasciciel(self, polecenie: dict) -> bool:
        token = polecenie.get("token")
        return isinstance(token, str) and bool(self._token) and hmac.compare_digest(token, self._token)

    def stan(self) -> dict:
        odp = {"ok": True, "wstrzymane": self.ekran.wstrzymane, "sesje": len(self.sesje),
               "atspi": self.ekran.dostepnosc.dziala, "cdp": self.ekran.dostepnosc.dziala}
        if self.ekran.pauza:
            odp["pauza"] = dict(self.ekran.pauza, opis=self.ekran.powod_pauzy)
            odp["przejete"] = self.ekran.pauza.get("kto") == "wlasciciel" and \
                self.ekran.pauza.get("powod") == POWOD_PRZEJECIA
        return odp

    def obsluz_ster(self, strumien) -> None:
        try:
            strumien.settimeout(5)
            try:
                polecenie = json.loads(kanal.czytaj_wiersz(strumien, 1 << 16) or b"{}")
            except (json.JSONDecodeError, UnicodeDecodeError):
                polecenie = {}
            polecenie = polecenie if isinstance(polecenie, dict) else {}
            odp = self.polecenie(polecenie, kanal.pid_klienta(strumien))
            strumien.sendall((json.dumps(odp, ensure_ascii=False) + "\n").encode("utf-8"))
        except OSError:
            pass
        finally:
            strumien.close()

    def wznow_po_wiadomosci(self, rozmowa) -> bool:
        """Prośbę Jarva o przejęcie okna (pauza floty) zdejmuje nowa wiadomość właściciela w tej rozmowie (18.12:
        nowe polecenie stawało na „Komputer wstrzymany, kliknij Wznów”); przejęcie przez właściciela zostaje."""
        pauza = self.ekran.pauza
        if not pauza or pauza.get("kto") != "flota" or self.kanban is None:
            return False
        try:
            # zapis `od` zaokrągla czas do mikrosekundy, także w dół: wiadomość z tego samego tyknięcia zegara
            # (Windows: co ok. 15 ms) wyglądałaby na późniejszą niż pauza
            od = datetime.fromisoformat(str(pauza.get("od") or "")).timestamp() + 1e-6
        except ValueError:
            return False
        if not zgoda_karty.wiadomosc_wlasciciela_po(self.kanban, rozmowa, od):
            return False
        with self._lock:
            if self.ekran.pauza is not pauza:
                return False                           # pauza ustawiona w trakcie sprawdzania jest nowsza: zostaje
            self.ekran.ustaw_pauze(False)
        self.dziennik.zapisz({"narzedzie": "ster", "decyzja": "wznow", "kto": "wiadomosc_wlasciciela"})
        return True

    def polecenie(self, polecenie: dict, pid: int | None = None) -> dict:
        co = polecenie.get("polecenie")
        wlasciciel = self.wlasciciel(polecenie)
        if co in TYLKO_WLASCICIEL and not wlasciciel:
            if co != "klatka":                        # podgląd pyta co chwilę: bez zapychania dziennika
                self.dziennik.zapisz({"narzedzie": "ster", "decyzja": "odmowa", "zasada": f"{co}_bez_tokenu",
                                      "pid": pid})
            return {"ok": False, "wstrzymane": self.ekran.wstrzymane,
                    "blad": "to polecenie wydaje tylko właściciel: jarvo komputer " + str(co)
                    if co not in ("klatka", "przejmij", "wejscie") else
                    f"{co}: tylko właściciel (Ekran w HQ po zalogowaniu)"}
        if co == "pauza":
            # pauza od floty to prośba Jarva do właściciela; pauzy właściciela flota nie nadpisze swoją
            kto = "wlasciciel" if wlasciciel else "flota"
            with self._lock:
                rozmowa = polecenie.get("rozmowa")
                if not isinstance(rozmowa, str) or not any(s.rozmowa == rozmowa for s in self.sesje):
                    rozmowa = ""
                if kto == "flota" and self.ekran.pauza:
                    if not self.ekran.wstrzymane_dla(rozmowa):
                        return {"ok": False, "blad": "Inna rozmowa już czeka na przejęcie. Nie oddano okna."}
                else:
                    self.ekran.ustaw_pauze(True, polecenie.get("powod", ""), kto, rozmowa)
            self.dziennik.zapisz({"narzedzie": "ster", "decyzja": "pauza", "kto": kto})
            return self.stan()
        if co == "wznow":
            with self._lock:
                self.ekran.ustaw_pauze(False)
            self.dziennik.zapisz({"narzedzie": "ster", "decyzja": "wznow"})
            return self.stan()
        if co == "przejmij":
            # prośbę Jarva (pauza floty) przejęcie zastępuje: teraz ekran ma właściciel, a wraca „Oddaj” (wznow)
            with self._lock:
                self.ekran.ustaw_pauze(True, POWOD_PRZEJECIA, "wlasciciel")
            self.dziennik.zapisz({"narzedzie": "ster", "decyzja": "przejmij", "kto": "wlasciciel"})
            return self.stan()
        if co == "klatka":
            return self._klatka(polecenie)
        if co == "wejscie":
            return self._wejscie_wlasciciela(polecenie)
        if co == "stan":
            self.wznow_po_wiadomosci(polecenie.get("rozmowa"))
            odp = self.stan()
            if zgoda_karty.polecenie_rozmowy(self.kanban, polecenie.get("rozmowa")):
                odp["platnosci_na_polecenie"] = True
            if not wlasciciel and not self.ekran.wstrzymane_dla(polecenie.get("rozmowa")):
                odp["wstrzymane"] = False
                odp.pop("pauza", None)
                odp.pop("przejete", None)
            try:
                odp["usluga"] = self.polecenie_uslugi("stan", polecenie)
            except Exception:  # noqa: BLE001 - stan usługi to dodatek; stan wejścia odpowiada zawsze
                pass
            return odp
        if co == "dziennik":
            n = polecenie.get("n", 50)
            n = n if isinstance(n, int) and not isinstance(n, bool) and 0 < n <= 200 else 50
            return {"ok": True, "wpisy": list(self.dziennik.ostatnie)[-n:]}
        if co in ("stop", "okno", "wyczysc", "restart"):
            self.dziennik.zapisz({"narzedzie": "ster", "decyzja": co})
            return self.polecenie_uslugi(co, polecenie)
        return {"ok": False, "blad": "polecenia: stan, pauza, wznow, dziennik (właściciel: stop, okno, wyczysc, "
                                     "klatka, przejmij, wejscie)"}

    @staticmethod
    def _liczba(wartosc, domyslna=None):
        return wartosc if isinstance(wartosc, (int, float)) and not isinstance(wartosc, bool) else domyslna

    def _klatka(self, p: dict) -> dict:
        s = self.sterownik
        if s is None:
            return {"ok": False, "blad": "przeglądarka Jarva właśnie startuje"}
        po = p.get("po") if isinstance(p.get("po"), int) and not isinstance(p.get("po"), bool) else None
        jakosc, maks, klatki = p.get("jakosc"), p.get("maks"), p.get("klatki")
        k = s.podglad(po=po, czekaj=self._liczba(p.get("czekaj"), 1.0),
                      jakosc=jakosc if isinstance(jakosc, int) and not isinstance(jakosc, bool) else None,
                      maks=maks if isinstance(maks, int) and not isinstance(maks, bool) else None,
                      klatki=klatki if isinstance(klatki, int) and not isinstance(klatki, bool) else None)
        if k is None:
            return {"ok": False, "blad": "przeglądarka nie ma otwartej karty albo nie dała obrazu"}
        return {"ok": True, "klatka": k, "wstrzymane": self.ekran.wstrzymane,
                "przejete": bool(self.ekran.pauza and self.ekran.pauza.get("kto") == "wlasciciel")}

    def _wejscie_wlasciciela(self, p: dict) -> dict:
        """Działanie właściciela w aktywnej karcie (HQ, „Przejmij”): tylko przy jego pauzie, żeby agent i właściciel
        nie klikali naraz. W dzienniku rodzaj działania bez treści (adres tylko z nazwą serwera)."""
        if not (self.ekran.pauza and self.ekran.pauza.get("kto") == "wlasciciel"):
            return {"ok": False, "wstrzymane": self.ekran.wstrzymane,
                    "blad": "najpierw przejmij ekran (polecenie przejmij albo jarvo komputer pauza): agent i "
                            "właściciel nie działają naraz"}
        s = self.sterownik
        if s is None:
            return {"ok": False, "blad": "przeglądarka Jarva właśnie startuje"}
        z = p.get("zdarzenie") if isinstance(p.get("zdarzenie"), dict) else {}
        wynik = s.wejscie_wlasciciela(z)
        typ = str(z.get("typ") or "")
        if typ not in BEZ_WPISU:
            wpis = {"narzedzie": "wlasciciel", "decyzja": "wejscie" if wynik.get("ok") else "blad", "typ": typ[:20]}
            if typ == "adres":
                wpis["cel"] = (urlsplit(str(z.get("url") or "")).hostname or "")[:100]
            elif typ == "tekst":
                wpis["znaki"] = len(str(z.get("tekst") or ""))
            elif typ == "klawisz":
                # pojedynczy znak bez Ctrl, Alt i Cmd to pisanie (np. hasło znak po znaku): w dzienniku tylko „znak”
                mody = [str(m).strip().lower()[:10] for m in (z.get("modyfikatory") or [])][:4]
                klawisz = str(z.get("klawisz") or "")
                skrot = set(mody) & {"ctrl", "control", "alt", "option", "cmd", "command", "meta", "super", "win"}
                wpis["klawisze"] = "znak" if len(klawisz) == 1 and not skrot else "+".join([*mody, klawisz[:20]])
            self.dziennik.zapisz(wpis)
        return wynik
