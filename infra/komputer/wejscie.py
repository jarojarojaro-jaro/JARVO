#!/usr/bin/python3 -I
"""Wejście Komputera Jarva (etap K2, docs/KOMPUTER.md §6): jedyna droga floty do sterownika ekranu.

Działa jako użytkownik pulpit (start.sh). Na gnieździe cua.sock każde połączenie to jedna sesja MCP: wejście
uruchamia `cua-driver mcp` dopiero przy pierwszej wiadomości i przepuszcza rozmowę w obie strony, a po drodze:
  - każde tools/call przechodzi przez zasady.ocen (narzędzia, płatności, logowanie, hasła, karty, kody, pauza);
    odmowa wraca do agenta jako wynik narzędzia, sterownik jej nie dostaje,
  - tools/list pokazuje tylko narzędzia dopuszczone, a initialize dopisuje zasady do instrukcji serwera,
  - odpowiedzi tracą sekrety (klucze, tokeny, numery kart) w tekście i w drzewie dostępności,
  - cel kliknięcia i pole z fokusem bierzemy z migawek sterownika i na żywo z AT-SPI (zdarzenia fokusu,
    element w punkcie), nie z deklaracji agenta,
  - działanie na element numerem z migawki idzie dalej dopiero po sprawdzeniu tego numeru w świeżej migawce okna
    (sterownik szuka elementu po numerze w drzewie z chwili działania),
  - ekran ma jedna sesja naraz: patrzeć na stronę (drzewo, zrzut, karty, czekanie na tekst) i ją zmieniać może tylko
    ona (`zajete` przez ZAJETE_S s od jej ostatniego wywołania, z tym, kto ma ekran, kiedy się zwolni i miejscem
    w kolejce: po zwolnieniu ekran dostaje najpierw sesja, która czeka najdłużej); sesje z tą samą grupą ekranu,
    kartą kanbana i rozmową Hermesa (powiadomienie GRUPA od bramki: computer_use i narzędzie `komputer` jednej
    rozmowy) liczą się jak jedna, a sesja, której inna zabrała ekran, najpierw patrzy od nowa.
Na gnieździe ster.sock polecenia JSON: stan, pauza, wznow, dziennik. Pauzę włączy każdy, kto widzi gniazdo
(flota, HQ), wznowić może tylko właściciel: proces pulpitu albo root w tym kontenerze (jarvo komputer wznow),
sprawdzane po SO_PEERCRED, więc agent z terminalem we flocie nie zdejmie sobie pauzy. Dziennik
~/.jarvo/dziennik.jsonl zapisuje każde wywołanie bez treści (narzędzie, decyzja, cel, liczba znaków).
"""

from __future__ import annotations

import json
import math
import os
import re
import signal
import socket
import struct
import subprocess
import sys
import threading
import time
from collections import deque
from datetime import datetime, timezone

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import okna  # noqa: E402
import zasady  # noqa: E402

GNIAZDA = os.environ.get("KOMPUTER_GNIAZDA", "/run/jarvo-komputer")
CUA = os.path.join(GNIAZDA, "cua.sock")
STER = os.path.join(GNIAZDA, "ster.sock")
STAN = os.path.expanduser("~/.jarvo")
DZIENNIK = os.path.join(STAN, "dziennik.jsonl")
PAUZA = os.path.join(STAN, "pauza")
STEROWNIK = ["cua-driver", "mcp"]
METODY = {"initialize", "notifications/initialized", "notifications/cancelled", "ping", "tools/list",
          "tools/call"}
MAKS_ZADANIE = 1 << 20          # 1 MB na wiadomość od agenta (zrzuty idą w drugą stronę)
MAKS_SESJE = 4
LIMIT_DZIALAN = 120             # działań na minutę, ponad to odmowa (zapętlony agent)
MAKS_DZIENNIK = 2 << 20
ROLE_PRZYCISKOW = {"push button", "button"}
PISANIE = {"type_text", "set_value", "press_key", "hotkey"}   # cel tych narzędzi dostaje też przyciski formularza
MAKS_FORMULARZ = 3000           # elementów formularza przeglądanych przy Enterze, gdy AT-SPI nie ma Collection
MAKS_DZIECI = 500               # dzieci jednego elementu w tym samym przeglądzie; więcej = formularz nieznany
MAKS_PRZODKOWIE = 200           # poziomów w górę od pola do dokumentu (szukanie <form>); więcej = formularz nieznany
ROLE_DOKUMENTU = {"document web", "document frame"}
STANY_POLA = {"editable", "multi-line", "single-line"}
BLAD = object()                 # AT-SPI nie odpowiedział albo rzucił wyjątek: cel nieznany, działanie nie przechodzi
ZAJETE_S = 120                  # tyle sekund po ostatnim wywołaniu (patrzenie, działanie) ekran ma sesja, która go użyła
KOLEJKA_S = 30                  # s po podanym czasie zwolnienia: tyle miejsce w kolejce czeka na ponowną próbę sesji
MAKS_KOLEJKA = 16               # sesji czekających na ekran
MAKS_STRACONYCH = 64            # pamiętanych sesji, którym inna zabrała ekran (Ekran.zajmij: `ekran_zmieniony`)
MAKS_POWOD = 300                # znaków powodu pauzy (prośba Jarva do właściciela)
PROBY_TRAFIENIA = 3             # zapytań o element w punkcie: dwa zgodne z rzędu albo cel nieznany
PAUZA_TRAFIENIA = 0.12          # s między nimi: Chromium najpierw zgaduje z drzewa, potem pyta silnik strony
WEWNETRZNE = "jarvo-wejscie:"   # id zapytań wejścia do sterownika (świeża migawka); agentowi zastrzeżone
CZAS_MIGAWKI = 30               # s na świeżą migawkę (sterownik sam kończy przejście drzewa po 25 s)
# Grupa ekranu: sesje jednego zadania agenta (computer_use Hermesa i narzędzie `komputer` Jarva, każde przez
# bramkę jarvo_cua.py) dzielą ekran zamiast odmawiać sobie `zajete`. Bramka wysyła to powiadomienie przed rozmową,
# z kluczem ze zmiennej JARVO_KOMPUTER_GRUPA, którą ustawia wtyczka jarvo-komputer w procesie Hermesa (klucz z PID
# procesu: pracownik karty, który odziedziczył klucz bramy, dostaje własny), z kartą kanbana pracownika
# (HERMES_KANBAN_TASK) i z rozmową Hermesa (JARVO_KOMPUTER_ROZMOWA: skrót id sesji Hermesa, który wtyczka daje
# bramkom computer_use i swoim): sesje różnych kart i różnych rozmów nie dzielą ekranu nawet z tym samym kluczem
# (27.11 dwie rozmowy panelu w jednym procesie bramy sterowały jedną kartą). To nie jest granica bezpieczeństwa:
# każdy krok i tak oceniają twarde zasady, a grupa tylko nie każe czekać 120 s.
GRUPA = "notifications/jarvo/grupa"
WZOR_GRUPY = re.compile(r"^[A-Za-z0-9_-]{16,64}$")
WZOR_KARTY = re.compile(r"^[A-Za-z0-9_-]{1,64}$")


def wolno_wznowic(uid: int) -> bool:
    """Wznowienie po pauzie: tylko właściciel (docker exec jako pulpit albo root), nie uid floty."""
    return uid in (0, os.getuid())


def log(*a: object) -> None:
    print("[wejście]", *a, file=sys.stderr, flush=True)


class Dziennik:
    def __init__(self) -> None:
        self._lock = threading.Lock()
        self.ostatnie: deque = deque(maxlen=200)
        os.makedirs(STAN, mode=0o700, exist_ok=True)
        try:                                        # po restarcie wejścia dziennik pamięta ostatnie wpisy
            with open(DZIENNIK, encoding="utf-8") as f:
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
                if os.path.exists(DZIENNIK) and os.path.getsize(DZIENNIK) > MAKS_DZIENNIK:
                    os.replace(DZIENNIK, DZIENNIK + ".1")
                with open(DZIENNIK, "a", encoding="utf-8") as f:
                    f.write(json.dumps(wpis, ensure_ascii=False) + "\n")
            except OSError as e:
                log("dziennik:", e)


class Dostepnosc:
    """AT-SPI w osobnym wątku z pętlą GLib: fokus klawiatury ze zdarzeń i element w punkcie na żądanie."""

    def __init__(self) -> None:
        self.dziala = False
        self._fokus: dict[int, tuple] = {}            # pid -> (opis, obiekt AT-SPI) ostatniego fokusu
        self._lock = threading.Lock()
        try:
            import gi
            gi.require_version("Atspi", "2.0")
            from gi.repository import Atspi, GLib
        except (ImportError, ValueError) as e:
            log("AT-SPI niedostępne (python3-gi):", e)
            return
        self.Atspi, self.GLib = Atspi, GLib
        gotowe = threading.Event()
        threading.Thread(target=self._petla, args=(gotowe,), daemon=True, name="atspi").start()
        gotowe.wait(10)

    def _petla(self, gotowe: threading.Event) -> None:
        try:
            self.Atspi.init()
            self._sluchacz = self.Atspi.EventListener.new(self._zdarzenie)
            self._sluchacz.register("object:state-changed:focused")
            self.dziala = True
        except Exception as e:  # noqa: BLE001 - brak szyny AT-SPI: wejście działa, zasady fokusu odmawiają
            log("AT-SPI nie wstało:", e)
            return
        finally:
            gotowe.set()
        self.Atspi.event_main()

    def _opis(self, acc, przodkowie: int = 5) -> dict:
        atr = {}
        try:
            atr = {k: v for k, v in (acc.get_attributes() or {}).items()
                   if k in ("tag", "html-input-name", "text-input-type", "autocomplete", "placeholder-text")}
        except Exception:  # noqa: BLE001
            pass
        el = {"rola": acc.get_role_name(), "nazwa": acc.get_name() or "", "atrybuty": atr, "zrodlo": "atspi",
              "przodkowie": []}
        try:
            el["stany"] = sorted(s.value_nick for s in acc.get_state_set().get_states() if s.value_nick in STANY_POLA)
        except Exception:  # noqa: BLE001
            pass
        p = acc
        for _ in range(przodkowie):
            try:
                p = p.get_parent()
            except Exception:  # noqa: BLE001
                break
            if p is None:
                break
            el["przodkowie"].append({"rola": p.get_role_name(), "nazwa": p.get_name() or ""})
        return el

    def _formularz(self, acc) -> dict | None:
        """Formularz (role form), w którym leży element: {"w_formularzu", "formularz": przyciski}. Enter w polu
        wysyła ten formularz. None, gdy tego nie da się ustalić do końca (drzewo za głębokie albo za duże): wtedy
        Enter w tym polu sprawdza właściciel. Formularz nie wychodzi poza swój dokument (ramka iframe ma własny)."""
        p = acc
        for _ in range(MAKS_PRZODKOWIE):
            p = p.get_parent()
            if p is None or p.get_role_name() in ROLE_DOKUMENTU:
                return {"w_formularzu": False, "formularz": []}
            if p.get_role_name() == "form":
                przyciski = self._przyciski(p)
                return None if przyciski is None else {"w_formularzu": True, "formularz": przyciski}
        return None

    def _przyciski(self, forma) -> list[dict] | None:
        """Przyciski z napisem w formularzu: jednym zapytaniem AT-SPI Collection (przegląda most dostępności
        w przeglądarce, bez limitów), a bez niego przeglądem drzewa; ucięty przegląd to None."""
        try:
            Atspi = self.Atspi
            regula = Atspi.MatchRule.new(Atspi.StateSet.new([]), Atspi.CollectionMatchType.ALL, {},
                                         Atspi.CollectionMatchType.ALL, [Atspi.Role.PUSH_BUTTON],
                                         Atspi.CollectionMatchType.ANY, [], Atspi.CollectionMatchType.ALL, False)
            znalezione = forma.get_matches(regula, Atspi.CollectionSortOrder.CANONICAL, 0, True)
        except Exception:  # noqa: BLE001 - brak Collection: przegląd drzewa
            znalezione = None
        if znalezione is not None:
            return [{"rola": e.get_role_name(), "nazwa": e.get_name()} for e in znalezione if e.get_name()]
        wynik, kolejka, widziane = [], deque([forma]), 0
        while kolejka:
            if widziane >= MAKS_FORMULARZ:
                return None
            el = kolejka.popleft()
            widziane += 1
            if el.get_role_name() in ROLE_PRZYCISKOW and el.get_name():
                wynik.append({"rola": el.get_role_name(), "nazwa": el.get_name()})
            n = el.get_child_count()
            if n > MAKS_DZIECI:
                return None
            for i in range(n):
                dziecko = el.get_child_at_index(i)
                if dziecko is not None:
                    kolejka.append(dziecko)
        return wynik

    def _zdarzenie(self, ev) -> None:
        try:
            pid = ev.source.get_process_id()
            if ev.detail1 != 1:                     # element stracił fokus: zapomnij go, jeśli to on był ostatni
                with self._lock:
                    if pid in self._fokus and self._fokus[pid][1] == ev.source:
                        del self._fokus[pid]
                return
            opis = self._opis(ev.source)
        except Exception:  # noqa: BLE001 - element zniknął w trakcie
            return
        with self._lock:
            self._fokus[pid] = (opis, ev.source)

    def _w_glib(self, fn, czas: float = 3.0):
        """Wynik fn() z wątku AT-SPI albo BLAD (brak AT-SPI, wyjątek, brak odpowiedzi w `czas` sekund)."""
        if not self.dziala:
            return BLAD
        wynik: dict = {}
        koniec = threading.Event()

        def zadanie():
            try:
                wynik["w"] = fn()
            except Exception as e:  # noqa: BLE001
                wynik["e"] = e
            koniec.set()
            return False

        self.GLib.idle_add(zadanie, priority=self.GLib.PRIORITY_HIGH)
        if not koniec.wait(czas):
            log(f"AT-SPI nie odpowiedział w {czas:g} s: cel nieznany")
            return BLAD
        if "e" in wynik:
            log("AT-SPI:", repr(wynik["e"])[:200])
            return BLAD
        return wynik.get("w")

    @staticmethod
    def _swieze(app) -> None:
        """libatspi z działającą pętlą zdarzeń trzyma w pamięci drzewo programu (okna, stany) i odświeża je tylko
        zdarzeniami, których wejście nie słucha: nowe okno podręczne albo zmieniony stan nie byłyby widoczne. Przed
        każdym sprawdzeniem pamięć programu idzie do kosza (kilka ms), a odczyty pytają program na żywo."""
        if app is not None:
            app.clear_cache()

    def fokus(self, pid: int | None) -> dict | None:
        """Pole z fokusem klawiatury w programie `pid`: ostatnie zdarzenie fokusu, sprawdzone na żywo (stan
        FOCUSED), z formularzem. None bez znanego fokusu; zasady.NIEZNANY, gdy fokus właśnie przeszedł gdzie indziej
        (np. Tab chwilę temu, zanim doszło zdarzenie) albo AT-SPI nie odpowiedział."""
        with self._lock:
            wpis = self._fokus.get(pid) if pid is not None else None
        if wpis is None:
            return None
        opis, acc = wpis

        def sprawdz():
            self._swieze(acc.get_application())
            if not acc.get_state_set().contains(self.Atspi.StateType.FOCUSED):
                return None
            return self._formularz(acc) or {"formularz": [], "formularz_nieznany": True}

        wynik = self._w_glib(sprawdz)
        if wynik is BLAD or wynik is None:
            return zasady.NIEZNANY
        return {**opis, **wynik}

    def w_punkcie(self, pid: int, x: float, y: float, ramka: tuple, tytul: str = "",
                  formularz: bool = False) -> dict | None:
        """Element w punkcie ekranu, szukany tylko w oknie AT-SPI programu `pid`, które pasuje położeniem
        i rozmiarem do okna X11 celu (`ramka`; przy kilku takich także tytułem). None, gdy takiego okna nie ma albo
        jest ich kilka, i gdy AT-SPI nie odpowiedział."""
        def szukaj():
            Atspi = self.Atspi
            pulpit = Atspi.get_desktop(0)
            pasujace = []
            for i in range(pulpit.get_child_count()):
                app = pulpit.get_child_at_index(i)
                if app is None or app.get_process_id() != pid:
                    continue
                self._swieze(app)
                for j in range(app.get_child_count()):
                    okno = app.get_child_at_index(j)
                    if okno is None or not okno.get_state_set().contains(Atspi.StateType.SHOWING):
                        continue
                    r = okno.get_extents(Atspi.CoordType.SCREEN)
                    if all(abs(a - b) <= 2 for a, b in zip((r.x, r.y, r.width, r.height), ramka)):
                        pasujace.append(okno)
            if len(pasujace) > 1 and tytul:
                pasujace = [o for o in pasujace if (o.get_name() or "") == tytul]
            if len(pasujace) != 1:
                return None
            acc = pasujace[0]
            for _ in range(64):
                nast = acc.get_accessible_at_point(int(x), int(y), Atspi.CoordType.SCREEN)
                if nast is None or nast == acc:
                    break
                acc = nast
            opis = self._opis(acc)
            if formularz:
                opis.update(self._formularz(acc) or {"formularz": [], "formularz_nieznany": True})
            return opis

        wynik = self._w_glib(szukaj)
        return wynik if isinstance(wynik, dict) else None


def czysty_powod(tekst) -> str:
    """Powód pauzy od agenta: jedna linia bez znaków sterujących, najwyżej MAKS_POWOD znaków, bez sekretów."""
    if not isinstance(tekst, str):
        return ""
    tekst = "".join(z if z.isprintable() else " " for z in tekst)
    tekst, _ = zasady.ukryj_sekrety(" ".join(tekst.split()))
    return tekst[:MAKS_POWOD]


class Ekran:
    """Wspólny stan dla zasad: pauza (z powodem), sesja, która ma ekran, AT-SPI, limit działań."""

    def __init__(self, dostepnosc: Dostepnosc) -> None:
        self.dostepnosc = dostepnosc
        self.x11 = okna.X11()
        self.pauza: dict | None = self._wczytaj_pauze()
        self._stan_sesji()

    def _stan_sesji(self) -> None:
        """Sesja przy ekranie i limit działań (także EkranNatywny, który tego __init__ nie woła)."""
        self._dzialania: deque = deque()
        self._zajete: tuple | None = None       # (klucz sesji, czas jej ostatniego wywołania, opis: kto to)
        self._ostatni = None                    # klucz sesji, która miała ekran ostatnio (także po zwolnieniu)
        self._stracili: dict = {}               # klucz sesji, której inna zabrała ekran -> opis tamtej
        self._kolejka: dict = {}                # klucz sesji czekającej na ekran -> termin (zegar monotoniczny)
        self._lock = threading.Lock()

    @staticmethod
    def _wczytaj_pauze() -> dict | None:
        try:
            with open(PAUZA, encoding="utf-8") as f:
                tresc = f.read()
        except FileNotFoundError:
            return None
        except OSError:
            return {"kto": "wlasciciel", "powod": ""}     # nieczytelny plik pauzy: dalej pauza
        try:
            stan = json.loads(tresc)
        except json.JSONDecodeError:
            stan = None
        if not isinstance(stan, dict):                    # stary zapis K2: sama data
            return {"kto": "wlasciciel", "od": tresc.strip(), "powod": ""}
        return {"kto": str(stan.get("kto") or "wlasciciel"), "od": str(stan.get("od") or ""),
                "powod": czysty_powod(stan.get("powod"))}

    @property
    def wstrzymane(self) -> bool:
        return self.pauza is not None

    @property
    def powod_pauzy(self) -> str:
        if self.pauza is None:
            return ""
        if self.pauza["kto"] == "flota":
            return "Jarvo czeka na właściciela: " + (self.pauza["powod"] or "bez opisu")
        return "właściciel zatrzymał Komputer" + (f": {self.pauza['powod']}" if self.pauza["powod"] else "")

    def ustaw_pauze(self, tak: bool, powod: str = "", kto: str = "wlasciciel") -> None:
        if tak:
            stan = {"kto": kto, "od": datetime.now(timezone.utc).isoformat(), "powod": czysty_powod(powod)}
            with open(PAUZA, "w", encoding="utf-8") as f:
                f.write(json.dumps(stan, ensure_ascii=False) + "\n")
            self.pauza = stan
        else:
            try:
                os.unlink(PAUZA)
            except FileNotFoundError:
                pass
            self.pauza = None
            self._po_pauzie()

    def _po_pauzie(self) -> None:
        """Po wznowieniu sesja, która miała ekran przed pauzą (oddała krok właścicielowi), ma go jeszcze ZAJETE_S s:
        wraca do strony po kroku właściciela, zanim weźmie ją inna."""
        with self._lock:
            if self._zajete:
                self._zajete = (self._zajete[0], time.monotonic(), self._zajete[2])

    def zajmij(self, klucz, opis: str = "", widok: bool = True) -> dict | None:
        """Sesja (klucz: grupa ekranu z kartą i rozmową albo sama sesja; opis: kto to, np. „karta t_…”) patrzy na
        stronę albo ją zmienia. None: wolno, ekran jest odtąd jej. Odmowa: {"przez", "temu", "za", "kolejka"}, gdy
        ekran ma inna sesja (opis, sekundy od jej ostatniego wywołania i do zwolnienia; "za" None przy pauzie, bo
        wtedy czas nie płynie; miejsce tej sesji w kolejce), albo gdy ekran jest wolny, ale czeka na niego wcześniej
        odesłana sesja (kolejka: kto pierwszy dostał `zajete`, ten pierwszy dostaje ekran, jeśli spróbuje znowu
        w KOLEJKA_S s po podanym czasie zwolnienia), albo {"zmieniony": opis}, gdy inna sesja zabrała tej ekran,
        a to wywołanie nie pokazuje strony ani nie wczytuje nowej (`widok` False): działałoby na stronie, której
        sesja nie widziała. Ekran zwalnia koniec tamtej sesji (ostatniej z grupy) albo ZAJETE_S bez jej wywołań."""
        teraz = time.monotonic()
        with self._lock:
            for k in [k for k, termin in self._kolejka.items() if termin < teraz and k != klucz]:
                del self._kolejka[k]                # nie wróciła na czas: nie czeka już na ekran
            z = self._zajete
            trzyma = bool(z) and (self.wstrzymane or teraz - z[1] < ZAJETE_S)
            czekajace = list(self._kolejka)
            przed = czekajace[:czekajace.index(klucz)] if klucz in czekajace else czekajace
            if trzyma and z[0] != klucz or not trzyma and przed:
                if trzyma:
                    przez, temu = z[2], teraz - z[1]
                    za = None if self.wstrzymane else ZAJETE_S - temu
                else:                               # ekran wolny, ale czeka na niego sesja odesłana wcześniej
                    przez, temu, za = "sesja Jarva przed Tobą w kolejce", 0.0, self._kolejka[przed[0]] - teraz
                if klucz in self._kolejka or len(self._kolejka) < MAKS_KOLEJKA:
                    self._kolejka[klucz] = max(self._kolejka.get(klucz, 0.0),
                                               teraz + (za if za is not None else ZAJETE_S) + KOLEJKA_S)
                miejsce = list(self._kolejka).index(klucz) + 1 if klucz in self._kolejka else len(self._kolejka) + 1
                return {"przez": przez, "temu": temu, "za": za, "kolejka": miejsce, "wolny": not trzyma}
            self._kolejka.pop(klucz, None)
            if self._ostatni is not None and self._ostatni != klucz:
                self._stracili[self._ostatni] = opis
                while len(self._stracili) > MAKS_STRACONYCH:
                    del self._stracili[next(iter(self._stracili))]
            self._zajete, self._ostatni = (klucz, teraz, opis), klucz
            if widok:
                self._stracili.pop(klucz, None)
            elif klucz in self._stracili:
                return {"zmieniony": self._stracili[klucz]}
            return None

    def zwolnij(self, klucz) -> None:
        """Koniec ostatniej sesji grupy: ekran wolny od razu. Sesje w kolejce znają tylko podany wcześniej czas
        zwolnienia, więc ekran zwolniony przed nim czeka na nie najwyżej KOLEJKA_S s, potem bierze go kto pierwszy."""
        teraz = time.monotonic()
        with self._lock:
            self._kolejka.pop(klucz, None)
            if self._zajete and self._zajete[0] == klucz:
                self._zajete = None
                for k in self._kolejka:
                    self._kolejka[k] = min(self._kolejka[k], teraz + KOLEJKA_S)

    def limit(self) -> bool:
        """True, gdy w ostatniej minucie było już LIMIT_DZIALAN działań."""
        teraz = time.monotonic()
        with self._lock:
            while self._dzialania and teraz - self._dzialania[0] > 60:
                self._dzialania.popleft()
            if len(self._dzialania) >= LIMIT_DZIALAN:
                return True
            self._dzialania.append(teraz)
            return False


class KontekstSesji:
    """zasady.Kontekst dla jednej sesji MCP: migawki tej sesji + AT-SPI całego ekranu."""

    def __init__(self, ekran: Ekran) -> None:
        self.ekran = ekran
        self.migawki: dict[str, dict] = {}            # snapshot_id -> {"okno": (pid, wid), "elementy": {...}, ...}
        self.skale: dict[int, float] = {}              # pid -> skala zrzutu, jak resize_registry sterownika
        self.zakres = "window"                         # capture_scope z set_config tej sesji

    @property
    def wstrzymane(self) -> bool:
        return self.ekran.wstrzymane

    @property
    def powod_pauzy(self) -> str:
        return self.ekran.powod_pauzy

    def zapamietaj(self, nazwa: str, args: dict, sc: dict) -> None:
        if nazwa == "set_config":
            zakres = args.get("value") if args.get("key") == "capture_scope" else args.get("capture_scope")
            if zakres in ("window", "desktop"):
                self.zakres = zakres
        if nazwa == "get_window_state":
            self._skala(args, sc)
        sid = sc.get("snapshot_id")
        elementy = sc.get("elements")
        if not isinstance(sid, str) or not isinstance(elementy, list):
            return
        po_indeksie = {e.get("element_index"): e for e in elementy if isinstance(e, dict)}
        m = {"okno": (sc.get("pid", args.get("pid")), sc.get("window_id", args.get("window_id"))),
             "elementy": po_indeksie, "czas": time.monotonic()}
        self.migawki[sid] = m
        if len(self.migawki) > 8:
            for stary in sorted(self.migawki, key=lambda k: self.migawki[k]["czas"])[:-8]:
                del self.migawki[stary]

    def _skala(self, args: dict, sc: dict) -> None:
        """Skala zrzutu jak w sterowniku (cua-driver 0.21.0, get_window_state): gdy zrzut był zmniejszony
        (max_image_dimension), x i y kliknięć w punkt sterownik mnoży przez szerokość oryginału / szerokość zrzutu,
        osobno dla każdego procesu, aż do następnego zrzutu tego procesu."""
        szer, pid = sc.get("screenshot_width"), sc.get("pid", args.get("pid"))
        if args.get("_observation_only") is True or not isinstance(szer, int) or szer <= 0 or not isinstance(pid, int):
            return
        if self.zakres == "desktop":
            oryginal = (self.ekran.x11.ekran() or (0, 0))[0]
        else:
            try:
                oryginal = (self.ekran.x11.geometria(int(sc.get("window_id", args.get("window_id")))) or (0, 0, 0))[2]
            except (TypeError, ValueError):
                oryginal = 0
        if oryginal > szer:
            self.skale[pid] = oryginal / szer
        else:
            self.skale.pop(pid, None)

    def element_celu(self, args: dict) -> tuple[dict, int] | None:
        """Migawka tej sesji i numer elementu, w który celuje działanie (element_token albo snapshot_id
        z element_index); None, gdy działanie nie celuje elementem z migawki tej sesji."""
        cel = args.get("target") if isinstance(args.get("target"), dict) else {}
        token = args.get("element_token") or cel.get("element_token")
        if token:
            sid, _, indeks = str(token).rpartition(":")
        else:
            sid, indeks = args.get("snapshot_id") or cel.get("snapshot_id"), args.get("element_index",
                                                                                     cel.get("element_index"))
        m = self.migawki.get(sid) if isinstance(sid, str) else None
        try:
            indeks = int(indeks)
        except (TypeError, ValueError):
            return None
        return (m, indeks) if m and indeks in m["elementy"] else None

    @staticmethod
    def ten_sam(stare: dict, nowe: dict, indeks: int) -> bool:
        """Czy pod numerem `indeks` świeżej migawki leży ten sam element co w migawce agenta: rola, napis, głębokość
        i przodkowie pod tymi samymi numerami (tak daleko, jak sięga migawka agenta)."""
        def znak(e: dict) -> tuple:
            return e.get("role"), e.get("label") or "", e.get("depth"), e.get("parent_index")
        a, b = stare.get(indeks), nowe.get(indeks)
        for _ in range(MAKS_PRZODKOWIE):
            if a is None:
                return True                         # dalej migawka agenta nie sięga (query, max_elements)
            if b is None or znak(a) != znak(b):
                return False
            if a.get("parent_index") is None:
                return True
            a, b = stare.get(a["parent_index"]), nowe.get(a["parent_index"])
        return False

    @staticmethod
    def jedyny_taki(stare: dict, nowe: dict, indeks: int) -> int | None:
        """Numer w świeżej migawce jedynego elementu, który jest tym samym co element `indeks` migawki agenta mimo
        przesuniętych numerów: ta sama rola i niepusty napis, a przodkowie mają te same role i napisy (bez numerów,
        tak daleko, jak sięga migawka agenta). Brak takiego albo kilka takich: None (wtedy odmowa)."""
        def lancuch(m: dict, i) -> list[tuple]:
            wynik, e = [], m.get(i)
            while e is not None and len(wynik) < MAKS_PRZODKOWIE:
                wynik.append((e.get("role"), e.get("label") or ""))
                p = e.get("parent_index")
                e = m.get(p) if p is not None else None
            return wynik
        a = stare.get(indeks)
        if not a or not str(a.get("label") or "").strip():
            return None
        wzor = lancuch(stare, indeks)
        tacy = [i for i, e in nowe.items() if (e.get("role"), e.get("label") or "") == wzor[0]
                and lancuch(nowe, i)[:len(wzor)] == wzor]
        return tacy[0] if len(tacy) == 1 else None

    @staticmethod
    def opis_zmiany(stare: dict, nowe: dict, indeks: int) -> str:
        """Zdanie dla agenta, czym element pod numerem `indeks` świeżej migawki różni się od tego z jego migawki
        (rola i napis, a gdy te są takie same, miejsce na stronie: rodzic albo głębokość) i gdzie jest teraz element
        o tej samej roli i napisie, jeśli jest jeden taki."""
        def nazwa(e: dict | None) -> str:
            if not e:
                return "nic"
            tekst, _ = zasady.ukryj_sekrety(f"{e.get('role') or '?'} „{(e.get('label') or '')[:60]}”")
            return tekst

        def znak(e: dict | None) -> tuple:
            return (e or {}).get("role"), (e or {}).get("label") or ""

        a, b = stare.get(indeks), nowe.get(indeks)
        if b is None:
            zdanie = f"elementu numer {indeks} już nie ma (był {nazwa(a)})"
        elif znak(a) != znak(b):
            zdanie = f"pod numerem {indeks} jest teraz {nazwa(b)}, a był {nazwa(a)}"
        else:
            ra, rb = stare.get(a.get("parent_index")), nowe.get(b.get("parent_index"))
            if znak(ra) != znak(rb):
                gdzie = f"w {nazwa(rb)}, a był w {nazwa(ra)}"
            elif a.get("depth") != b.get("depth"):
                gdzie = f"na innym poziomie drzewa ({b.get('depth')} zamiast {a.get('depth')})"
            else:
                gdzie = "pod innym elementem nadrzędnym (strona przesunęła elementy wyżej w drzewie)"
            zdanie = f"pod numerem {indeks} jest {nazwa(b)} o tym samym napisie, ale w innym miejscu strony: {gdzie}"
        if a is not None:
            tacy = [i for i, e in nowe.items() if i != indeks and znak(e) == znak(a)]
            if len(tacy) == 1:
                zdanie += f"; {nazwa(a)} jest teraz pod numerem {tacy[0]}"
            elif tacy:
                zdanie += f"; takich elementów jest teraz {len(tacy)} (numery {', '.join(map(str, sorted(tacy)[:5]))})"
        return zdanie

    def _z_migawki(self, sid: str | None, indeks) -> dict | None:
        m = self.migawki.get(sid or "")
        if not m:
            return None
        try:
            el = m["elementy"].get(int(indeks))
        except (TypeError, ValueError):
            return None
        if not el:
            return None
        wynik = {"rola": el.get("role"), "nazwa": el.get("label") or "", "atrybuty": {}, "zrodlo": "migawka",
                 "przodkowie": []}
        rodzic, formularz, koniec = el.get("parent_index"), None, False
        for krok in range(MAKS_PRZODKOWIE):
            if rodzic is None:
                koniec = True
                break
            p = m["elementy"].get(rodzic)
            if not p:                               # rodzica nie ma w migawce: drzewo niepełne
                break
            if krok < 5:
                wynik["przodkowie"].append({"rola": p.get("role"), "nazwa": p.get("label") or ""})
            if p.get("role") == "form":
                formularz = rodzic
                break
            if p.get("role") in ROLE_DOKUMENTU:
                koniec = True
                break
            rodzic = p.get("parent_index")
        if formularz is not None:
            wynik.update(w_formularzu=True, formularz=self._przyciski_formularza(m, formularz))
        elif koniec:
            wynik.update(w_formularzu=False, formularz=[])
        else:
            wynik.update(formularz=[], formularz_nieznany=True)
        return wynik

    @staticmethod
    def _przyciski_formularza(m: dict, formularz) -> list[dict]:
        wynik = []
        for e in m["elementy"].values():
            if e.get("role") not in ROLE_PRZYCISKOW or not e.get("label"):
                continue
            rodzic = e.get("parent_index")
            for _ in range(12):
                if rodzic is None or rodzic == formularz:
                    break
                rodzic = (m["elementy"].get(rodzic) or {}).get("parent_index")
            if rodzic == formularz:
                wynik.append({"rola": e.get("role"), "nazwa": e.get("label")})
        return wynik

    def _tytul(self, okno: int) -> str:
        _, _, tytul = self._xprop("-id", str(int(okno)), "_NET_WM_NAME").partition(" = ")
        return tytul.strip().removeprefix('"').removesuffix('"')

    def _w_punkcie(self, nazwa: str, args: dict, x, y) -> dict:
        """Element pod kliknięciem w punkt okna: tam, gdzie kliknie sterownik (początek okna na żywo, skala zrzutu),
        tylko gdy kliknięcie w tym punkcie dostanie to okno i AT-SPI dwa razy z rzędu pokazuje ten sam jego element.
        Każda niepewność (punkt pulpitu bez okna, okno innego procesu, punkt poza oknem, inne okno albo okienko
        podręczne nad punktem, brak odpowiedzi AT-SPI, odpowiedzi niezgodne) daje zasady.NIEZNANY, czyli odmowę."""
        if not self.ekran.dostepnosc.dziala or args.get("scope") == "desktop":
            return zasady.NIEZNANY
        pid = args.get("pid")
        try:
            fx, fy, okno = float(x), float(y), int(args.get("window_id"))
        except (TypeError, ValueError):
            return zasady.NIEZNANY
        if not isinstance(pid, int) or self.pid_okna(okno) != pid:
            return zasady.NIEZNANY
        g = self.ekran.x11.geometria(okno)
        if g is None:
            return zasady.NIEZNANY
        skala = self.skale.get(pid, 1.0)
        sx, sy = g[0] + fx * skala, g[1] + fy * skala
        if not (g[0] <= sx < g[0] + g[2] and g[1] <= sy < g[1] + g[3]):
            return zasady.NIEZNANY
        if self.ekran.x11.na_wierzchu(sx, sy, okno) is not True:
            return zasady.NIEZNANY
        # Chromium odpowiada od razu z pamięci ostatniego trafienia albo zgaduje z drzewa (bez warstw z-index
        # i przycięć) i w tle zleca trafienie silnikowi strony; kolejne pytanie w tym punkcie dostaje już jego wynik.
        # Dlatego pytamy, aż dwie odpowiedzi z rzędu są zgodne.
        tytul, poprzedni = self._tytul(okno), None
        for proba in range(PROBY_TRAFIENIA):
            if proba:
                time.sleep(PAUZA_TRAFIENIA)
            wynik = self.ekran.dostepnosc.w_punkcie(pid, sx, sy, g, tytul, formularz=nazwa in PISANIE)
            if wynik is None:
                return zasady.NIEZNANY
            if wynik == poprzedni:
                return wynik
            poprzedni = wynik
        return zasady.NIEZNANY

    def cel(self, nazwa: str, args: dict) -> dict | None:
        """Element pod działaniem: z migawki tej sesji (token, indeks) albo w punkcie okna (_w_punkcie). Czego nie
        da się sprawdzić, to zasady.NIEZNANY (odmowa); None tylko bez wskazanego celu."""
        cel = args.get("target") if isinstance(args.get("target"), dict) else {}
        token = args.get("element_token") or cel.get("element_token")
        if token:
            sid, _, indeks = str(token).rpartition(":")
            return self._z_migawki(sid, indeks) or zasady.NIEZNANY
        indeks = args.get("element_index", cel.get("element_index"))
        if indeks is not None:
            return self._z_migawki(args.get("snapshot_id") or cel.get("snapshot_id"), indeks) or zasady.NIEZNANY
        x, y = args.get("x", cel.get("x")), args.get("y", cel.get("y"))
        if x is not None and y is not None:
            return self._w_punkcie(nazwa, args, x, y)
        return None

    def fokus(self, args: dict) -> dict | None:
        pid = args.get("pid") if isinstance(args.get("pid"), int) else None
        return self.ekran.dostepnosc.fokus(pid)

    def program(self, pid: int) -> str:
        try:
            return os.readlink(f"/proc/{pid}/exe")
        except OSError:
            return ""

    @staticmethod
    def _xprop(*args: str) -> str:
        try:
            return subprocess.run(["xprop", *args], capture_output=True, text=True, encoding="utf-8", timeout=2,
                                  check=False).stdout
        except (OSError, subprocess.TimeoutExpired):
            return ""

    def aktywne_okno(self) -> int | None:
        """Okno z fokusem pulpitu (_NET_ACTIVE_WINDOW z xfwm4); numer jest ten sam co window_id sterownika."""
        _, _, numer = self._xprop("-root", "_NET_ACTIVE_WINDOW").rpartition("#")
        try:
            okno = int(numer.strip().split(",")[0], 16)
        except ValueError:
            return None
        return okno or None

    def pid_okna(self, okno: int) -> int | None:
        _, _, pid = self._xprop("-id", str(int(okno)), "_NET_WM_PID").rpartition("=")
        try:
            return int(pid.strip())
        except ValueError:
            return None


class Sesja:
    """Jedno połączenie z cua.sock: agent ↔ wejście ↔ cua-driver mcp."""

    licznik = 0
    DOSTEPNE = zasady.DOSTEPNE                      # narzędzia, które sesja pokazuje w tools/list i zapamiętuje

    def __init__(self, gniazdo: socket.socket, wejscie: "Wejscie") -> None:
        Sesja.licznik += 1
        self.nr = Sesja.licznik
        self.gniazdo, self.wejscie = gniazdo, wejscie
        self.ctx = KontekstSesji(wejscie.ekran)
        self.sterownik: subprocess.Popen | None = None
        self._czytnik: threading.Thread | None = None
        self._pisz = threading.Lock()
        self._wywolania: dict = {}                    # id żądania -> (narzędzie, args)
        self._koniec = threading.Event()
        self._wewn: dict[str, list] = {}              # id zapytania wejścia -> [zdarzenie, odpowiedź]
        self._wewn_n = 0
        self._wewn_lock = threading.Lock()
        self.grupa: str | None = None                 # grupa ekranu (GRUPA) od bramki, pierwsza wygrywa
        self.karta: str | None = None                 # karta procesu agenta, tylko z GRUPA (razem z kluczem grupy)
        self.rozmowa: str | None = None               # rozmowa Hermesa (skrót id sesji), tylko z GRUPA

    @property
    def klucz_ekranu(self):
        """Kto ma ekran (natywnie: czyje jest okno przeglądarki): grupa ekranu sesji z kartą jej procesu i rozmową
        Hermesa (dwie karty i dwie rozmowy nigdy nie dzielą ekranu, nawet gdy mają ten sam klucz grupy procesu)
        albo sama sesja. Karta tylko z GRUPA: computer_use i `komputer` jednej karty wysyłają ją tak samo
        (JARVO_KOMPUTER_KARTA od wtyczki), a natywne KARTA (zgoda właściciela) dostaje tylko bramka
        z HERMES_KANBAN_TASK, którego Hermes bramce computer_use nie daje."""
        return ("grupa", self.grupa, self.karta, self.rozmowa) if self.grupa else self.nr

    @property
    def opis_ekranu(self) -> str:
        """Kto ma ekran, w odmowie `zajete` dla innej sesji."""
        if self.karta:
            return f"karta {self.karta}"
        if self.rozmowa:
            return f"rozmowa Jarva {self.rozmowa[:8]} bez karty kanbana"
        return f"rozmowa Jarva bez karty kanbana, sesja {self.nr}"

    # --- wysyłanie
    def do_agenta(self, wiadomosc: dict) -> None:
        dane = (json.dumps(wiadomosc, ensure_ascii=False) + "\n").encode()
        with self._pisz:
            try:
                self.gniazdo.sendall(dane)
            except OSError:
                self._koniec.set()

    def do_sterownika(self, wiadomosc: dict) -> None:
        if self.sterownik is None:
            self.sterownik = subprocess.Popen(STEROWNIK, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                              stderr=None, env=self.wejscie.srodowisko, start_new_session=True)
            self._czytnik = threading.Thread(target=self._od_sterownika, daemon=True, name=f"sterownik-{self.nr}")
            self._czytnik.start()
            log(f"sesja {self.nr}: sterownik pid {self.sterownik.pid}")
        try:
            self.sterownik.stdin.write((json.dumps(wiadomosc, ensure_ascii=False) + "\n").encode())
            self.sterownik.stdin.flush()
        except (OSError, ValueError):
            self._koniec.set()

    # --- agent → sterownik
    def obsluz(self) -> None:
        bufor = b""
        try:
            while not self._koniec.is_set():
                kawalek = self.gniazdo.recv(65536)
                if not kawalek:
                    break
                bufor += kawalek
                while b"\n" in bufor:
                    linia, bufor = bufor.split(b"\n", 1)
                    if linia.strip():
                        self._od_agenta(linia)
                if len(bufor) > MAKS_ZADANIE:
                    log(f"sesja {self.nr}: wiadomość ponad {MAKS_ZADANIE} bajtów, koniec sesji")
                    break
        except OSError:
            pass
        finally:
            self.zamknij()

    def _blad_rpc(self, ident, kod: int, tekst: str) -> None:
        if ident is not None:
            self.do_agenta({"jsonrpc": "2.0", "id": ident, "error": {"code": kod, "message": tekst}})

    def _od_agenta(self, linia: bytes) -> None:
        try:
            msg = json.loads(linia)
        except (json.JSONDecodeError, UnicodeDecodeError):
            self.do_agenta({"jsonrpc": "2.0", "id": None, "error": {"code": -32700, "message": "parse error"}})
            return
        if not isinstance(msg, dict):
            self.do_agenta({"jsonrpc": "2.0", "id": None,
                            "error": {"code": -32600, "message": "batch wyłączony w Komputerze Jarva"}})
            return
        metoda, ident = msg.get("method"), msg.get("id")
        if metoda == GRUPA and ident is None:   # powiadomienie bramki: grupa ekranu procesu, karta i rozmowa
            params = msg.get("params") if isinstance(msg.get("params"), dict) else {}
            grupa, karta, rozmowa = params.get("grupa"), params.get("karta"), params.get("rozmowa")
            if self.grupa is None and isinstance(grupa, str) and WZOR_GRUPY.match(grupa):
                self.grupa = grupa
                if self.karta is None and isinstance(karta, str) and WZOR_KARTY.match(karta):
                    self.karta = karta
                if self.rozmowa is None and isinstance(rozmowa, str) and WZOR_KARTY.match(rozmowa):
                    self.rozmowa = rozmowa
            return
        if metoda is None:                      # odpowiedź agenta na żądanie sterownika
            self.do_sterownika(msg)
            return
        if metoda not in METODY:
            self._blad_rpc(ident, -32601, f"metoda {metoda} wyłączona w Komputerze Jarva")
            return
        if ident is not None and ident in self._wywolania:
            # odpowiedź sterownika musi trafić do właściwego wywołania (ukrywanie sekretów, migawki okien)
            self._blad_rpc(ident, -32600, "id żądania jest już w toku")
            return
        if isinstance(ident, str) and ident.startswith(WEWNETRZNE):
            self._blad_rpc(ident, -32600, "id zastrzeżone dla wejścia Komputera")
            return
        if metoda == "tools/call":
            params = msg.get("params") if isinstance(msg.get("params"), dict) else {}
            nazwa, args = str(params.get("name", "")), params.get("arguments") or {}
            if not isinstance(args, dict):
                self._blad_rpc(ident, -32602, "arguments musi być obiektem")
                return
            w = self._ocen(nazwa, args)
            if w.wolno and nazwa in zasady.DZIALANIA:
                w, swieze = self._swiezy_element(nazwa, args, w)
                if swieze is not args:
                    args, msg = swieze, {**msg, "params": {**params, "arguments": swieze}}
            self._zapisz(nazwa, args, w)
            if not w.wolno:
                if ident is not None:
                    self.do_agenta({"jsonrpc": "2.0", "id": ident, "result": zasady.wynik_odmowy(w)})
                return
            if ident is not None:
                self._wywolania[ident] = (nazwa, args)
        elif ident is not None:
            self._wywolania[ident] = (metoda, {})
        self.do_sterownika(msg)

    def _ocen_zasad(self, nazwa: str, args) -> zasady.Werdykt:
        """Same twarde zasady (bez ekranu sesji i limitu działań); błąd zasady to odmowa, nigdy przepuszczenie."""
        try:
            return zasady.ocen(nazwa, args, self.ctx)
        except Exception as e:  # noqa: BLE001 - błąd zasady to odmowa, nigdy przepuszczenie
            log(f"sesja {self.nr}: błąd zasady dla {nazwa}: {e!r}")
            return zasady.Werdykt(zasady.ODMOWA, "blad_zasady", "wewnętrzny błąd zasad; działanie wstrzymane")

    def _ocen(self, nazwa: str, args) -> zasady.Werdykt:
        w = self._ocen_zasad(nazwa, args)
        if w.wolno and nazwa in zasady.EKRAN_SESJI:
            odmowa = self._ekran_sesji(nazwa)
            if odmowa is not None:
                return odmowa
        if w.wolno and nazwa in zasady.DZIALANIA and self.wejscie.ekran.limit():
            return zasady.Werdykt(zasady.ODMOWA, "limit", f"ponad {LIMIT_DZIALAN} działań na minutę; zwolnij")
        return w

    def _ekran_sesji(self, nazwa: str) -> zasady.Werdykt | None:
        """Ekran jednej sesji naraz (Ekran.zajmij): patrzeć na stronę i ją zmieniać może sesja, która ma ekran; inna
        dostaje `zajete` z tym, kto go ma i za ile najpóźniej się zwolni, więc czeka albo odkłada pracę, zamiast
        działać na stronie cudzego zadania. Sesja, której inna zabrała ekran, przed działaniem patrzy od nowa albo
        przechodzi pod adres (`ekran_zmieniony`). `nazwa`: narzędzie albo run_steps (natywnie cała paczka)."""
        z = self.wejscie.ekran.zajmij(self.klucz_ekranu, self.opis_ekranu, nazwa in zasady.WIDOK)
        if z is None:
            return None
        if "zmieniony" in z:
            return zasady.Werdykt(zasady.ODMOWA, "ekran_zmieniony",
                                  f"od Twojego ostatniego wywołania ekranem sterowała inna sesja Jarva "
                                  f"({z['zmieniony']}), więc strona może być inna niż wtedy; najpierw get_window_state "
                                  "(narzędzie `komputer`: patrz) albo navigate (idz), potem działaj")
        za = None if z["za"] is None else math.ceil(z["za"])
        kiedy = (f"zwolni się najpóźniej za {za} s" if za is not None else
                 f"Komputer jest wstrzymany, a ekran czeka na tamtą sesję: zwolni się {ZAJETE_S} s po wznowieniu "
                 "bez jej wywołań")
        if z.get("wolny"):
            opis = (f"ekran właśnie się zwolnił, ale czeka na niego sesja Jarva odesłana przed Tobą; zwolni się dla "
                    f"Ciebie najpóźniej za {za} s, gdy tamta nie wróci")
        else:
            opis = (f"ekran ma teraz inna sesja Jarva ({z['przez']}, ostatnie wywołanie {int(z['temu'])} s temu); "
                    f"{kiedy} albo wcześniej, gdy tamta sesja skończy")
        return zasady.Werdykt(zasady.ODMOWA, "zajete",
                              f"{opis}. Jesteś {z['kolejka']}. w kolejce do ekranu: spróbuj znowu po tym czasie, "
                              "a ekran dostaniesz przed sesjami, które przyszły po Tobie. Do tego czasu nie patrz na "
                              "stronę i nic na niej nie rób albo odłóż pracę na ekranie",
                              dane={"przez": z["przez"], "kolejka": z["kolejka"],
                                    **({"za_s": za} if za is not None else {})})

    def _swiezy_element(self, nazwa: str, args: dict, w: zasady.Werdykt) -> tuple[zasady.Werdykt, dict]:
        """Sterownik szuka elementu po numerze w drzewie z chwili działania, a strona zmieniona od migawki agenta
        (element dodany albo usunięty wcześniej w drzewie) przesuwa numery: działanie trafiłoby w inny element niż
        sprawdzony. Wejście robi więc świeżą migawkę tego okna (bez zrzutu), porównuje element pod tym numerem
        i jego przodków, a sterownik dostaje token świeżej migawki (nowa migawka okna unieważnia starszą). Gdy pod
        numerem jest coś innego, ale ten sam element (rola, napis i przodkowie) jest w świeżej migawce dokładnie raz
        pod innym numerem, działanie idzie w niego po ponownej ocenie twardych zasad (8.12: Stripe Checkout
        i strony z animacją przesuwały numery między widokiem a klikiem, a każda odmowa kosztowała agenta obrót).
        Inny element bez jednoznacznego odpowiednika albo brak odpowiedzi: odmowa `element_zmieniony`."""
        cel = self.ctx.element_celu(args)
        if cel is None:
            if not any(isinstance(d, dict) and (d.get("element_token") or d.get("element_index") is not None)
                       for d in (args, args.get("target"))):
                return w, args
            return zasady.Werdykt(zasady.ODMOWA, "nieznany_cel", "elementu nie ma w migawkach tej sesji; zrób "
                                  "get_window_state i wybierz element z niej", cel=w.cel), args
        m, indeks = cel
        pid, okno = m["okno"]
        zapytanie = {"pid": pid, "window_id": okno, "include_screenshot": False}
        if isinstance(args.get("session"), str):
            zapytanie["session"] = args["session"]
        wynik = (self._zapytaj_sterownik("get_window_state", zapytanie) or {}).get("result")
        sc = wynik.get("structuredContent") if isinstance(wynik, dict) and not wynik.get("isError") else None
        sid = sc.get("snapshot_id") if isinstance(sc, dict) else None
        if not isinstance(sid, str) or not isinstance(sc.get("elements"), list):
            return zasady.Werdykt(zasady.ODMOWA, "element_zmieniony",
                                  "nie udało się sprawdzić elementu w świeżym drzewie okna (okno zniknęło albo "
                                  "sterownik nie odpowiedział); zrób get_window_state jeszcze raz",
                                  cel=w.cel), args
        nowe = {e.get("element_index"): e for e in sc["elements"] if isinstance(e, dict)}
        przeniesiony = None
        if not KontekstSesji.ten_sam(m["elementy"], nowe, indeks):
            przeniesiony = KontekstSesji.jedyny_taki(m["elementy"], nowe, indeks)
            if przeniesiony is None:
                return zasady.Werdykt(zasady.ODMOWA, "element_zmieniony",
                                      f"strona zmieniła się od Twojego widoku, więc nic nie kliknąłem: "
                                      f"{KontekstSesji.opis_zmiany(m['elementy'], nowe, indeks)}. Odśwież widok "
                                      "(get_window_state, w narzędziu `komputer`: patrz) i działaj numerem z nowego "
                                      "widoku", cel=w.cel), args
            indeks = przeniesiony
        token = (nowe[indeks].get("element_token") if isinstance(nowe[indeks].get("element_token"), str)
                 else f"{sid}:{indeks}")
        swieze = dict(args)
        if isinstance(args.get("target"), dict):
            swieze["target"] = dict(args["target"])
        for d in (swieze, swieze.get("target")):
            if isinstance(d, dict):
                if d.get("element_token"):
                    d["element_token"] = token
                if d.get("snapshot_id"):
                    d["snapshot_id"] = sid
                    if przeniesiony is not None and d.get("element_index") is not None:
                        d["element_index"] = przeniesiony
        if przeniesiony is not None:
            # zasady oceniały element z migawki agenta: ten sam element pod nowym numerem oceniają jeszcze raz
            self.ctx.zapamietaj("get_window_state", zapytanie, sc)
            w = self._ocen_zasad(nazwa, swieze)
        return w, swieze

    def _zapytaj_sterownik(self, nazwa: str, args: dict) -> dict | None:
        """Wywołanie narzędzia sterownika przez samo wejście, w tej sesji; agent go nie widzi. Odpowiedź albo None
        (po CZAS_MIGAWKI s albo gdy sesja się kończy)."""
        with self._wewn_lock:
            self._wewn_n += 1
            ident = f"{WEWNETRZNE}{self._wewn_n}"
            gotowe = threading.Event()
            self._wewn[ident] = [gotowe, None]
        self.do_sterownika({"jsonrpc": "2.0", "id": ident, "method": "tools/call",
                            "params": {"name": nazwa, "arguments": args}})
        koniec = time.monotonic() + CZAS_MIGAWKI
        while not gotowe.wait(0.2) and not self._koniec.is_set() and time.monotonic() < koniec:
            pass
        with self._wewn_lock:
            return self._wewn.pop(ident, [None, None])[1]

    def _zapisz(self, nazwa: str, args, w: zasady.Werdykt) -> None:
        if nazwa in zasady.ODCZYT and w.wolno:
            return                                  # odczyty nie zapychają dziennika
        wpis = {"sesja": self.nr, "narzedzie": nazwa, "decyzja": w.decyzja}
        if w.kod:
            wpis["zasada"] = w.kod
        if w.cel:
            wpis["cel"] = w.cel[:100]
        wpis.update(w.dane)
        if w.decyzja not in (zasady.TAK, zasady.WSTRZYMANE):    # powód pauzy to prośba Jarva: tylko w stanie
            wpis["powod"] = w.powod[:200]
        self.wejscie.dziennik.zapisz(wpis)

    # --- sterownik → agent
    def _od_sterownika(self) -> None:
        wyjscie = self.sterownik.stdout
        try:
            for linia in iter(wyjscie.readline, b""):
                if not linia.strip():
                    continue
                try:
                    msg = json.loads(linia)
                except (json.JSONDecodeError, UnicodeDecodeError):
                    continue
                if (isinstance(msg, dict) and isinstance(msg.get("id"), str) and msg["id"].startswith(WEWNETRZNE)
                        and ("result" in msg or "error" in msg)):
                    with self._wewn_lock:                 # odpowiedź na zapytanie wejścia: nie do agenta
                        czeka = self._wewn.get(msg["id"])
                        if czeka is not None:
                            czeka[1] = msg
                            czeka[0].set()
                    continue
                if isinstance(msg, dict) and "id" in msg and ("result" in msg or "error" in msg):
                    msg = self._po_odpowiedzi(msg)
                self.do_agenta(msg)
        except (OSError, ValueError):
            pass
        finally:
            self._koniec.set()
            try:
                self.gniazdo.shutdown(socket.SHUT_RDWR)
            except OSError:
                pass

    def _po_odpowiedzi(self, msg: dict) -> dict:
        nazwa, args = self._wywolania.pop(msg.get("id"), (None, {}))
        wynik, blad = msg.get("result"), msg.get("error")
        if isinstance(blad, dict) and isinstance(blad.get("message"), str):
            blad["message"], _ = zasady.ukryj_sekrety(blad["message"])
        if not isinstance(wynik, dict):
            return msg
        if nazwa == "initialize":
            wynik["instructions"] = str(wynik.get("instructions") or "") + zasady.INSTRUKCJE
        elif nazwa == "tools/list":
            wynik["tools"] = [t for t in wynik.get("tools") or [] if t.get("name") in self.DOSTEPNE]
        else:                                       # każda inna odpowiedź traci sekrety, także bez znanego id
            msg["result"] = self._po_wyniku(nazwa, args, wynik)
        return msg

    def _po_wyniku(self, nazwa: str | None, args: dict, wynik: dict) -> dict:
        """Wynik narzędzia w drodze do agenta: migawka do kontekstu zasad (numery elementów), sekrety ukryte
        w tekście i w drzewie, wpis w dzienniku o ukryciu. Także wynik kroku paczki (wejscie_natywne)."""
        sc = wynik.get("structuredContent")
        if nazwa in self.DOSTEPNE and not wynik.get("isError"):
            self.ctx.zapamietaj(nazwa, args, sc if isinstance(sc, dict) else {})
        ukryte = 0
        for c in wynik.get("content") or []:
            if isinstance(c, dict) and c.get("type") == "text" and isinstance(c.get("text"), str):
                c["text"], n = zasady.ukryj_sekrety(c["text"])
                ukryte += n
        if sc is not None:
            wynik["structuredContent"], n = zasady.ukryj_w_strukturze(sc)
            ukryte += n
        if ukryte:
            self.wejscie.dziennik.zapisz({"sesja": self.nr, "narzedzie": nazwa, "decyzja": "ukryte",
                                          "sekrety": ukryte})
        return wynik

    def zamknij(self) -> None:
        self._koniec.set()
        s = self.sterownik
        if s is not None and s.poll() is None:
            try:
                s.stdin.close()
            except OSError:
                pass
            try:
                s.wait(timeout=5)
            except subprocess.TimeoutExpired:
                try:
                    os.killpg(s.pid, signal.SIGKILL)
                except OSError:
                    pass
        # agent mógł wysłać wszystko i zamknąć swoją stronę: ostatnie odpowiedzi sterownika jeszcze do niego idą
        if self._czytnik is not None and self._czytnik is not threading.current_thread():
            self._czytnik.join(timeout=5)
        try:
            self.gniazdo.close()
        except OSError:
            pass
        self.wejscie.koniec_sesji(self)


class Wejscie:
    def __init__(self) -> None:
        self.dziennik = Dziennik()
        self.ekran = Ekran(Dostepnosc())
        self.sesje: set[Sesja] = set()
        self._lock = threading.Lock()
        self._koniec = threading.Event()
        self.srodowisko = {k: v for k, v in os.environ.items()
                           if k in ("HOME", "USER", "LOGNAME", "PATH", "LANG", "LC_ALL", "TZ", "DISPLAY", "XAUTHORITY",
                                    "XDG_RUNTIME_DIR", "DBUS_SESSION_BUS_ADDRESS")}
        self.srodowisko.update(CUA_DRIVER_RS_TELEMETRY_ENABLED="0", CUA_TELEMETRY_ENABLED="0", CUA_TELEMETRY="0",
                               DO_NOT_TRACK="1", CUA_DRIVER_RS_UPDATE_CHECK="false", RUST_LOG="error")

    def koniec_sesji(self, sesja: Sesja) -> None:
        with self._lock:
            if not any(s is not sesja and s.klucz_ekranu == sesja.klucz_ekranu for s in self.sesje):
                self.ekran.zwolnij(sesja.klucz_ekranu)   # ostatnia sesja grupy: ekran wolny od razu
            if sesja in self.sesje:
                self.sesje.discard(sesja)
                log(f"sesja {sesja.nr}: koniec")

    def _gniazdo(self, sciezka: str) -> socket.socket:
        try:
            os.unlink(sciezka)
        except FileNotFoundError:
            pass
        s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        stara = os.umask(0o117)
        try:
            s.bind(sciezka)
        finally:
            os.umask(stara)
        os.chmod(sciezka, 0o660)
        s.listen(8)
        return s

    def sluchaj_cua(self, s: socket.socket) -> None:
        while True:
            klient, _ = s.accept()
            if self._koniec.is_set():               # połączenie budzące z zamknij()
                klient.close()
                s.close()
                return
            with self._lock:
                if len(self.sesje) >= MAKS_SESJE:
                    klient.close()
                    continue
                sesja = Sesja(klient, self)
                self.sesje.add(sesja)
            threading.Thread(target=sesja.obsluz, daemon=True, name=f"sesja-{sesja.nr}").start()

    def sluchaj_ster(self, s: socket.socket) -> None:
        while True:
            klient, _ = s.accept()
            if self._koniec.is_set():               # połączenie budzące z zamknij()
                klient.close()
                s.close()
                return
            threading.Thread(target=self._sterowanie, args=(klient,), daemon=True).start()

    def zamknij(self) -> None:
        """Koniec nasłuchu na cua.sock i ster.sock (testy; w kontenerze wejście kończy się z procesem): pętla `accept`
        każdego gniazda dostaje połączenie budzące, zamyka gniazdo i wychodzi. Sesje kończy `Sesja.zamknij`."""
        self._koniec.set()
        for sciezka in (CUA, STER):
            with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as k:
                k.connect(sciezka)

    def _sterowanie(self, klient: socket.socket) -> None:
        klient.settimeout(5)
        try:
            dane = b""
            while b"\n" not in dane and len(dane) < 4096:
                k = klient.recv(4096)
                if not k:
                    break
                dane += k
            try:
                polecenie = json.loads(dane.split(b"\n", 1)[0] or b"{}")
            except json.JSONDecodeError:
                polecenie = {}
            co = polecenie.get("polecenie") if isinstance(polecenie, dict) else None
            _, uid, _ = struct.unpack("3i", klient.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED,
                                                               struct.calcsize("3i")))
            if co == "wznow" and not wolno_wznowic(uid):
                self.dziennik.zapisz({"narzedzie": "ster", "decyzja": "odmowa", "zasada": "wznow_z_floty",
                                      "uid": uid})
                klient.sendall((json.dumps({"ok": False, "wstrzymane": self.ekran.wstrzymane,
                                            "blad": "wznowić może tylko właściciel: jarvo komputer wznow"},
                                           ensure_ascii=False) + "\n").encode())
                return
            if co == "pauza":
                # pauza od floty to prośba Jarva do właściciela (powód widać w stanie, nie w dzienniku);
                # pauzy właściciela flota nie nadpisze swoją
                kto = "wlasciciel" if wolno_wznowic(uid) else "flota"
                if not (kto == "flota" and self.ekran.pauza and self.ekran.pauza["kto"] == "wlasciciel"):
                    self.ekran.ustaw_pauze(True, polecenie.get("powod", ""), kto)
                self.dziennik.zapisz({"narzedzie": "ster", "decyzja": "pauza", "kto": kto})
            elif co == "wznow":
                self.ekran.ustaw_pauze(False)
                self.dziennik.zapisz({"narzedzie": "ster", "decyzja": "wznow"})
            if co in {"stan", "pauza", "wznow"}:
                odp = {"ok": True, "wstrzymane": self.ekran.wstrzymane, "sesje": len(self.sesje),
                       "atspi": self.ekran.dostepnosc.dziala}
                if self.ekran.pauza:
                    odp["pauza"] = dict(self.ekran.pauza, opis=self.ekran.powod_pauzy)
            elif co == "dziennik":
                n = polecenie.get("n", 50)
                n = n if isinstance(n, int) and 0 < n <= 200 else 50
                odp = {"ok": True, "wpisy": list(self.dziennik.ostatnie)[-n:]}
            else:
                odp = {"ok": False, "blad": "polecenia: stan, pauza, wznow, dziennik"}
            klient.sendall((json.dumps(odp, ensure_ascii=False) + "\n").encode())
        except OSError:
            pass
        finally:
            klient.close()

    def start(self) -> None:
        cua, ster = self._gniazdo(CUA), self._gniazdo(STER)
        threading.Thread(target=self.sluchaj_ster, args=(ster,), daemon=True, name="ster").start()
        log(f"gotowe: {CUA} i {STER}, AT-SPI {'tak' if self.ekran.dostepnosc.dziala else 'nie'}, "
            f"pauza {'tak' if self.ekran.wstrzymane else 'nie'}")
        self.sluchaj_cua(cua)


def main() -> int:
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(0))
    Wejscie().start()
    return 0


if __name__ == "__main__":
    sys.exit(main())
