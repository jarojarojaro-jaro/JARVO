"""Silnik rozmów aplikacji Jarvo w procesie dashboardu (docs/HQ.md „Rozmowy”): jeden wątek tła z własną pętlą
asyncio, startowany przy imporcie wtyczki (aplikacja dashboardu ma lifespan, więc `on_startup` routera wtyczki nigdy
się nie wykona, a czekanie na pierwsze żądanie zostawiłoby kolejkę bez ruchu po restarcie).

Wątek ma: połączenie piszące `rozmowy.db` (wszystkie zapisy idą tędy), klienta httpx bramy, `Rejestr` przebiegów,
`Obserwator` plików i nadawanie do `Hub`. Trasy wołają go przez `wykonaj(coro)` (`run_coroutine_threadsafe` +
`wrap_future` pod `asyncio.shield`: rozłączony klient nie przerywa operacji w połowie, np. po steerze, a przed zapisem),
odczyty listy i osi idą przez `asyncio.to_thread` (krótkie połączenia tylko do odczytu).

- **Jeden na proces**: strażnik w `sys.modules` (drugi import wtyczki w tym samym procesie dostaje ten sam silnik).
- **Awaria widoczna**: wyjątek w wątku = do 3 restartów z odstępem 2, 4, 8 s, potem `stan = "awaria"` (`/health`,
  `hello` strumienia; aplikacja pokazuje baner „Odśwież”).
- **Szybki restart dashboardu**: `zahacz_uvicorn` owija `uvicorn.Server.handle_exit` (jak sse-starlette), żeby
  sygnał zamknięcia od razu kończył otwarte strumienie SSE (`Hub.zamknij_wszystkie`); uvicorn czeka na otwarte
  odpowiedzi bez limitu. Wtyczki ładują się przy imporcie web_server, przed `capture_signals`, więc owinięta metoda
  trafia do `signal.signal`.
- **Dziennik** `jarvo.hq`: stdout dashboardu (plik logu panelu u nadzorcy) i
  `<HERMES_HOME>/logs/jarvo-hq.log` (5 × 2 MB, tryb 0600, na Windows ACL właściciela i rotacja przez
  ConcurrentRotatingFileHandler); linie bez treści rozmów: wyjątki tylko nazwą typu, także nieodebrane wyjątki zadań
  pętli (własna obsługa `loop.set_exception_handler` zamiast domyślnej, która wypisuje pełny tekst i ślad).
Wyłączenie (testy, diagnoza): `JARVO_HQ_SILNIK=0`.
"""

from __future__ import annotations

import asyncio
import importlib.util
import logging
import logging.handlers
import os
import re
import sys
import threading
import time
import types
from collections.abc import Iterable
from pathlib import Path
from typing import Any, Callable

STRAZNIK = "jarvo_hq_silnik_instancja"
RESTARTY = (2.0, 4.0, 8.0)
RAPORTY_WSTECZ_S = 86400.0       # po starcie: raporty rutyn tej doby do wątków rozmówców (rozmowcy.raporty)
DZIENNIK_MAKS = 2 * 1024 * 1024
DZIENNIK_KOPIE = 4
RUNDA_PELNA_S = 2.0              # raporty, oś floty i runda stanów bez budzenia
RUNDA_MIN_S = 0.15               # najwyżej jedna runda stanów rozmówców na tyle (budzenia w serii)
CZUJNIK_OMP_S = 0.15             # `stat` plików skrzynek i sesji omp w pętli silnika (zmiana = runda stanów od razu)


LOG_OGON = 200_000               # bajty końca agent.log czytane przy pytaniu, czy Hermes właśnie streszcza historię


def streszczanie_w_logu(sciezka: Path, sesje: Iterable[str]) -> bool:
    """Hermes właśnie streszcza historię jednej z sesji: ostatni wpis agent.log o jej kompresji to start bez końca.
    Okno modelu z subskrypcji (np. ChatGPT 272 tys.) zna tylko Hermes po zalogowaniu, więc panel czyta fakt z logu."""
    sesje = [s for s in sesje if s]
    try:
        with open(sciezka, "rb") as f:
            f.seek(0, 2)
            f.seek(max(0, f.tell() - LOG_OGON))
            wiersze = f.read().decode("utf-8", "replace").splitlines()
    except OSError:
        return False
    for w in reversed(wiersze):
        if not any(f"session={s} " in w + " " or f'"session_id":"{s}"' in w for s in sesje):
            continue
        if "context compression started:" in w:
            return True
        if "context compression done:" in w or "compression_attempt" in w or "Turn ended:" in w:
            return False
    return False


class SilnikNiedostepny(RuntimeError):
    """Silnik nie działa (wyłączony, startuje albo padł)."""


class _Stdout(logging.StreamHandler):
    """Strumień = bieżące `sys.stdout` (dziennik panelu; testy podmieniają stdout)."""

    @property
    def stream(self):
        return sys.stdout

    @stream.setter
    def stream(self, _wartosc):
        pass


def _przenosne():
    """przenosne.py wtyczki (załadowany przez plugin_api jako jarvo_hq_przenosne albo z pliku obok)."""
    mod = sys.modules.get("jarvo_hq_przenosne")
    if mod is None:
        spec = importlib.util.spec_from_file_location("jarvo_hq_przenosne", Path(__file__).with_name("przenosne.py"))
        mod = importlib.util.module_from_spec(spec)
        sys.modules["jarvo_hq_przenosne"] = mod
        spec.loader.exec_module(mod)
    return mod


def _klasa_dziennika():
    """Rotacja dziennika (docs/NATYWNIE.md W14): na Windows ConcurrentRotatingFileHandler z zależności Hermesa
    (concurrent-log-handler, tylko win32, jak hermes_logging.py), bo zwykły os.rename przy rotacji pada na WinError 32,
    gdy plik trzyma inny proces (`jarvo logs -f`, antywirus); bez tej paczki (i na POSIX) zwykły RotatingFileHandler."""
    if os.name == "nt":
        try:
            from concurrent_log_handler import ConcurrentRotatingFileHandler  # noqa: PLC0415
            return ConcurrentRotatingFileHandler
        except ImportError:
            pass
    return logging.handlers.RotatingFileHandler


def ustaw_dziennik(plik: Path | str | None) -> logging.Logger:
    """Logger `jarvo.hq`: stdout i plik rotowany (5 × 2 MB, 0600). Bez pliku, gdy katalogu nie da się utworzyć."""
    log = logging.getLogger("jarvo.hq")
    if getattr(log, "_jarvo_gotowy", False):
        return log
    log.setLevel(logging.INFO)
    log.propagate = False
    fmt = logging.Formatter("%(asctime)s %(message)s", "%Y-%m-%dT%H:%M:%S")
    h = _Stdout()
    h.setFormatter(fmt)
    log.addHandler(h)
    if plik:
        try:
            p = Path(plik)
            p.parent.mkdir(parents=True, exist_ok=True)
            if not p.exists():
                fd = os.open(p, os.O_WRONLY | os.O_CREAT | os.O_APPEND, 0o600)
                os.close(fd)
            _przenosne().tryb_pliku(p, 0o600)            # na Windows ACL tylko dla właściciela
            fh = _klasa_dziennika()(p, maxBytes=DZIENNIK_MAKS, backupCount=DZIENNIK_KOPIE, encoding="utf-8")
            fh.setFormatter(fmt)
            log.addHandler(fh)
        except OSError as exc:
            log.info(f"jarvo-hq: dziennik w pliku niedostępny ({exc.__class__.__name__})")
    log._jarvo_gotowy = True
    return log


def zahacz_uvicorn(zamknij: Callable[[], None]) -> bool:
    """`uvicorn.Server.handle_exit` woła najpierw `zamknij` (koniec strumieni SSE). True = hak założony."""
    try:
        import uvicorn  # noqa: PLC0415
    except ImportError:
        return False
    Server = uvicorn.Server
    Server._jarvo_zamknij = staticmethod(zamknij)
    if getattr(Server.handle_exit, "_jarvo", False):
        return True
    oryginal = Server.handle_exit

    def handle_exit(self, sig, frame):
        try:
            Server._jarvo_zamknij()
        except Exception:  # zamykanie nie może zablokować wyjścia
            pass
        return oryginal(self, sig, frame)

    handle_exit._jarvo = True
    Server.handle_exit = handle_exit
    return True


class Silnik:
    """Wątek silnika. `moduly`: przestrzeń z modułami wtyczki (rozmowy, brama, przebiegi, strumien, scalanie,
    budzenia, kontekst, czytnik, agenci, obserwator, prace, ochrona, hq_core); ścieżki i bramę podaje wtyczka."""

    def __init__(self, *, moduly: types.SimpleNamespace, home: Path | str, jarvo_dir: Path | str, api_base: str,
                 agenci, hub, log: Callable[[str], None] | None = None, limit: int | None = None,
                 sciezka_db: Path | str | None = None, stan_aktualizacji: Callable[[], dict] | None = None,
                 obserwator: bool = True, http=None, odstep_odpytania: float | None = None,
                 plik: Callable[[str], dict | None] | None = None, raporty=None, os_floty=None, lokalne=None, mozg=None):
        self.m = moduly
        self.home = Path(home)
        self.jarvo_dir = Path(jarvo_dir)
        self.api_base = api_base
        self.agenci = agenci
        self.hub = hub
        self.log = log or (lambda _m: None)
        zadany = str(limit or os.environ.get("JARVO_HQ_MAX_PRZEBIEGOW") or "").strip()   # zła wartość = domyślny
        # tylko cyfry ASCII: `isdigit` przepuszcza „²” i inne cyfry Unicode, których `int` nie czyta
        self.limit = max(1, min(32, int(zadany))) if zadany.isascii() and zadany.isdigit() else moduly.przebiegi.LIMIT
        self.sciezka_db = Path(sciezka_db or self.jarvo_dir / "state" / "rozmowy.db")
        self.stan_aktualizacji = stan_aktualizacji or (lambda: {})
        self.z_obserwatorem = obserwator
        self._http = http
        self.odstep_odpytania = odstep_odpytania
        self.plik = plik
        self.raporty = raporty            # archiwum raportów rutyn (raporty.Archiwum, kanał Aktualizacje)
        self.lokalne = lokalne            # lokalne.Lokalne: sprawdzanie serwerów na tym komputerze przed turą
        self._raporty_po_starcie = False
        self.mozg = mozg                  # czujnik skarbca wiedzy (mozg_zrodla.Zmiany): zdarzenie `mozg.zmiana`
        self.stan = "start"
        self.blad: str | None = None
        self.start_at = time.time()
        self.loop: asyncio.AbstractEventLoop | None = None
        self.watek: threading.Thread | None = None
        self.db = self.brama = self.rejestr = self.obserwator = self.czytnik = self.rozmowcy = None
        self._gotowy = threading.Event()
        self._koniec: asyncio.Event | None = None
        self._budzik_rozmowcow: asyncio.Event | None = None
        self._budzenie_pelne = False      # budzenie zmianą przebiegu (wszyscy rozmówcy), nie samym czujnikiem omp
        self.czytnik = moduly.czytnik.Czytnik(self.home / "profiles", agenci.nazwy, log=self.log)
        self.os_floty = os_floty          # zbieracz osi zadań floty (os_floty.Zbieracz): czyta state.db tym czytnikiem
        if os_floty is not None and os_floty.czytnik is None:
            os_floty.czytnik = self.czytnik

    # ------------------------------------------------------------------------------------------- start
    def start(self, czekaj: float = 10.0) -> "Silnik":
        self.watek = threading.Thread(target=self._watek, name="jarvo-silnik", daemon=True)
        self.watek.start()
        self._gotowy.wait(czekaj)
        return self

    def _watek(self) -> None:
        for proba in range(len(RESTARTY) + 1):
            loop = asyncio.new_event_loop()
            asyncio.set_event_loop(loop)
            self.loop = loop
            try:
                loop.run_until_complete(self._glowna())
                return                                      # zwykłe zamknięcie
            except Exception as exc:
                self.blad = type(exc).__name__          # bez tekstu wyjątku (może nieść treść)
                self.log(f"jarvo-hq: silnik padł ({self.blad})"
                         + (f", restart {proba + 1}/{len(RESTARTY)}" if proba < len(RESTARTY) else ""))
            finally:
                try:
                    loop.run_until_complete(loop.shutdown_asyncgens())
                except Exception:
                    pass
                loop.close()
            if proba < len(RESTARTY):
                self.stan = "start"
                time.sleep(RESTARTY[proba])
        self.stan = "awaria"
        self._gotowy.set()
        self.log("jarvo-hq: silnik rozmów nie działa po 3 restartach")

    async def _glowna(self) -> None:
        import httpx  # noqa: PLC0415

        m = self.m
        self._koniec = asyncio.Event()
        if self.db is None or self.db._watek != threading.get_ident():
            self.db = m.rozmowy.Rozmowy(self.sciezka_db)
        self.db.migruj()
        try:
            wynik = m.rozmowy.migruj_hq_sessions(self.db, self.jarvo_dir / "state" / "hq-sessions.json",
                                                 self.home / "profiles", agenci=self.agenci.nazwy_wyswietlane(),
                                                 log=self.log)
            if wynik.get("zaimportowane"):
                self.log(f"jarvo-hq: zaimportowane stare rozmowy: {len(wynik['zaimportowane'])}")
        except Exception as exc:
            self.log(f"jarvo-hq: import hq-sessions.json: {type(exc).__name__}")
        asyncio.get_running_loop().set_exception_handler(self._wyjatek_petli)
        http = self._http or m.brama.klient_http(timeout=m.brama.CZAS,
                                                 limits=httpx.Limits(max_connections=40, max_keepalive_connections=20))
        self._klucze = m.brama.Klucze(self.home)
        self.brama = m.brama.KlientBramy(self.api_base, self._klucze, http)
        kw = {}
        if self.odstep_odpytania is not None:
            kw["odstep_odpytania"] = self.odstep_odpytania
        komendy_mod = getattr(m, "komendy", None)
        aplikacja_mod = getattr(m, "aplikacja", None)
        sprawdz_dost = (lambda agent, slug: komendy_mod.sprawdz_dostawce_hermesa(agent, slug, lokalne=self.lokalne)) \
            if komendy_mod is not None and hasattr(komendy_mod, "sprawdz_dostawce_hermesa") else None
        dost_prof = (lambda agent: aplikacja_mod.dostawca(self.home / "profiles" / agent)[0]) \
            if aplikacja_mod is not None and hasattr(aplikacja_mod, "dostawca") else None
        okno_mod = getattr(komendy_mod, "okno_modelu", None)

        def rozmiar_rozmowy(agent: str, rodowod: list, wybrany) -> dict | None:
            """Rozmiar historii rozmowy i okno modelu tej tury (jak licznik pod rozmową)."""
            if okno_mod is None:
                return None
            znaki = int(self.czytnik.zuzycie(agent, rodowod).get("znaki") or 0)
            prompt = getattr(self.czytnik, "prompt_z_logu", None)
            prawdziwy = int(prompt(agent, rodowod[-1]) or 0) if prompt and rodowod else 0
            return {"kontekst": prawdziwy or (znaki + 3) // 4, "okno": int(okno_mod(agent, wybrany).get("okno") or 0),
                    "streszcza": streszczanie_w_logu(self.home / "profiles" / agent / "logs" / "agent.log", rodowod)}

        self.rejestr = m.przebiegi.Rejestr(
            self.db, self.brama, self.hub, czytnik=self.czytnik, agenci=self.agenci, kontekst=m.kontekst,
            scalanie=m.scalanie, budzenia=m.budzenia, cialo=m.brama.cialo, cialo_sha=m.brama.cialo_sha,
            blad_bramy=m.brama.BladBramy, utajnij=m.ochrona.utajnij, etykieta=m.hq_core.tool_label, limit=self.limit,
            log=self.log, czas_zgody=self._czas_zgody, aktualizacja=self._aktualizacja, brama_mloda=self._brama_mloda,
            obrazy_wprost=self._obrazy_wprost, plik=self.plik, sprawdz_dostawce=sprawdz_dost,
            dostawca_profilu=dost_prof, adres_lokalny=self._adres_lokalny if self.lokalne is not None else None,
            model_lokalny=self._model_lokalny if self.lokalne is not None else None,
            samonapraw_lokalny=self._samonapraw_lokalny if self.lokalne is not None else None,
            przerwij_lokalny=self.lokalne.przerwij_czytanie_w_tle if self.lokalne is not None else None,
            rozmiar_rozmowy=rozmiar_rozmowy,
            wybierz_tryb=self._wybierz_tryb,
            zapewnij_lekki=self._zapewnij_lekki,
            metryki_lokalne=self.lokalne.metryki_generowania if self.lokalne is not None else None, **kw)
        # centrum (krok 1b/1d): rozmówcy (stałe wątki, stan), zaplecze omp
        omp = getattr(m, "omp_sesje", None)
        self.rejestr.omp, self.rejestr.omp_dane = omp, self.home
        self.rejestr.po_zmianie = self._po_zmianie_przebiegu
        self.rejestr.po_koncu = getattr(m, "po_koncu", None)          # lżejsza wersja oddanego filmu (plugin_api.py)
        # pierwsza sesja po odmowie modelu rusza jeszcze raz sama (pierwsza_sesja.py)
        if getattr(m, "pierwsza_sesja", None) is not None:
            self.rejestr.pierwsza = m.pierwsza_sesja.Pilnuj(self.jarvo_dir / "state" / "pierwsza-sesja.json")
        self.rejestr.angielski = self.angielski
        self.rozmowcy = m.rozmowcy.Serwis(db=self.db, agenci=self.agenci, hub=self.hub, dane=self.home,
                                          omp=omp, czytnik=self.czytnik,
                                          czytnik_omp=getattr(m, "czytnik_omp", None), log=self.log)
        # podagenci sesji omp rozmówców (podagenci_omp.py): tik w czujniku omp, zmiana = zdarzenie `rozmowca.podagenci`
        if getattr(m, "podagenci_omp", None) is not None and omp is not None:
            self.rozmowcy.podagenci = m.podagenci_omp.Czujnik(self.hub, self.rozmowcy.wpisy_omp, omp.plik_sesji,
                                                              log=self.log, pomocnicy=omp.pomocnicy, db=self.db,
                                                              utajnij=m.ochrona.utajnij_krok, poufny=m.ochrona.poufny_krok,
                                                              budz=omp.obudz_uzywana)
            self.hub.na_start = self.rozmowcy.podagenci.na_start
        try:
            self.rozmowcy.synchronizuj()
        except Exception as exc:                    # zła konfiguracja nie zatrzymuje silnika; pętla spróbuje znowu
            self.log(f"jarvo-hq: rozmówcy: {type(exc).__name__}")
        if getattr(m, "odzyskaj_zgody", None):
            m.odzyskaj_zgody(self)
        await self.rejestr.uruchom()
        petla_rozmowcow = asyncio.get_running_loop().create_task(self._petla_rozmowcow())
        if getattr(m, "wklejki", None):            # teksty z ostatnich dni czekają na pierwszą wklejkę właściciela
            self._rozgrzewka = asyncio.get_running_loop().create_task(asyncio.to_thread(m.wklejki.rozgrzej, self.home, self.db))
        if self.z_obserwatorem:
            self.obserwator = m.obserwator.Obserwator(
                db=self.db, czytnik=self.czytnik, rejestr=self.rejestr, hub=self.hub, agenci=self.agenci,
                home=self.home, jarvo_dir=self.jarvo_dir, prace=m.prace, budzenia=m.budzenia, scalanie=m.scalanie,
                log=self.log, stan_aktualizacji=self.stan_aktualizacji)
            obs = asyncio.get_running_loop().create_task(self.obserwator.petla())
        else:
            obs = None
        self.stan = "ok"
        self.blad = None
        self._gotowy.set()
        self.log(f"jarvo-hq: silnik rozmów działa (limit {self.limit}, czytnik {self.czytnik.tryb})")
        try:
            await self._koniec.wait()
        finally:
            # obserwator i jego porządki (przypinanie, sprzątanie) kończą się przed pętlami rejestru i klientem HTTP
            zadania = [t for t in (obs, petla_rozmowcow, getattr(self.obserwator, "_porzadki", None)) if t is not None]
            for t in zadania:
                t.cancel()
            await asyncio.gather(*zadania, return_exceptions=True)
            await self.rejestr.zatrzymaj_petle()
            if self._http is None:
                await http.aclose()
            # rundy w wątkach `asyncio.to_thread` kończą się, zanim silnik zamknie swoje połączenia: rozmowy.db,
            # stałe połączenia czytnika i wolne połączenia puli state.db procesu (czytnik.zamknij_pule)
            await asyncio.get_running_loop().shutdown_default_executor()
            if self.rozmowcy is not None and getattr(self.rozmowcy, "podagenci", None) is not None:
                self.rozmowcy.podagenci.zamknij()          # ostatni odczyt zakończony, można zamknąć inotify
            self.czytnik.zamknij()
            m.czytnik.zamknij_pule()
            self.db.zamknij()

    def _wyjatek_petli(self, _loop, kontekst: dict) -> None:
        exc = kontekst.get("exception")
        self.log(f"jarvo-hq: pętla silnika: {type(exc).__name__ if exc else 'błąd'}"
                 f"{' (' + str(kontekst.get('message'))[:80] + ')' if not exc and kontekst.get('message') else ''}")

    async def _petla_rozmowcow(self) -> None:
        """Stan rozmówców (`rozmowca.stan`) i oś omp (`watek.os`): runda co 2 s i od razu po budzeniu (zmiana stanu
        przebiegu w wątku rozmówcy, zmiana plików omp z czujnika), najwyżej jedna na RUNDA_MIN_S. Budzenie samym
        czujnikiem omp liczy tylko rozmówców omp (krok tury omp nie zmienia stanu Hermesa, a ich sondy state.db były
        większością kosztu rundy). Co 2 s także nowe raporty rutyn
        (archiwum Aktualizacji zbiera co 30 s, nowe idą zdarzeniem `raporty.nowe` i do wątków rozmówców:
        `rozmowcy.raporty`) i oś zadań floty (zbiera co 5 s, zmienione wpisy idą zdarzeniem `flota.os`), wszystko
        w wątku tła. Po rundzie stanów trwająca tura sesji omp bez wiadomości z panelu dostaje przebieg (`_tury_omp`)."""
        self._budzik_rozmowcow = budzik = asyncio.Event()
        czujnik = asyncio.get_running_loop().create_task(self._czujnik_omp())
        pelna_at = -RUNDA_PELNA_S
        try:
            while True:
                budzik.clear()          # przed rundą: budzenie w trakcie rundy nie ginie
                start = time.monotonic()
                pelna = start - pelna_at >= RUNDA_PELNA_S
                tylko_omp = not pelna and not self._budzenie_pelne
                self._budzenie_pelne = False
                if pelna:
                    pelna_at = start
                for zadanie in ((self.rozmowcy.stany, self._raporty, self._os_floty, self._mozg) if pelna
                                else (lambda: self.rozmowcy.stany(tylko_omp=tylko_omp),)):
                    try:
                        await asyncio.to_thread(zadanie)
                    except asyncio.CancelledError:
                        raise
                    except Exception as exc:
                        self.log(f"jarvo-hq: rozmówcy: {type(exc).__name__}")
                self._tury_omp()
                try:
                    await asyncio.wait_for(budzik.wait(), timeout=max(0.0, pelna_at + RUNDA_PELNA_S - time.monotonic()))
                except asyncio.TimeoutError:
                    pass
                reszta = RUNDA_MIN_S - (time.monotonic() - start)
                if reszta > 0:
                    await asyncio.sleep(reszta)
        finally:
            czujnik.cancel()
            await asyncio.gather(czujnik, return_exceptions=True)

    def _tury_omp(self) -> None:
        """Trwające tury sesji omp z ostatniej rundy stanów: tura, której nie prowadzi przebieg panelu (omp ruszył sam,
        wiadomość spoza panelu), dostaje przebieg śledzący jej plik (`Rejestr.tura_omp`), więc rozmowa pokazuje kroki
        i czas na żywo. Na pętli silnika (rejestr)."""
        for t in self.rozmowcy.tury_omp():
            try:
                self.rejestr.tura_omp(watek_id=t["watek_id"], agent=t["agent"], tura=t["tura"])
            except Exception as exc:
                self.log(f"jarvo-hq: tura sesji omp: {type(exc).__name__}")

    def _budz_rozmowcow(self, pelne: bool = True) -> None:
        if self._budzik_rozmowcow is not None:
            self._budzenie_pelne = self._budzenie_pelne or pelne
            self._budzik_rozmowcow.set()

    def _po_zmianie_przebiegu(self, p: dict) -> None:
        """Licznik „w innej rozmowie” obejmuje też pracę poza stałym wątkiem rozmówcy."""
        if self.rozmowcy is not None and (p.get("watek_id") in self.rozmowcy.watki
                                          or (p.get("zaplecze") != "omp" and p.get("zrodlo") != "nadzor")):
            self._budz_rozmowcow()

    async def _czujnik_omp(self) -> None:
        """Co CZUJNIK_OMP_S sam `stat` plików omp rozmówców (`Serwis.sygnatura_omp`); zmiana budzi rundę stanów
        rozmówców omp, więc koniec tury z terminala albo panelu i każdy krok w pliku sesji są w panelu bez
        czekania 2 s. Tik biegnie wprost w pętli silnika (kilkanaście `stat`): wątek puli na każdy tik budził
        procesor 13 razy na sekundę także w spoczynku."""
        poprzednia = odczyt = None
        zmiana = False
        try:
            while True:
                await asyncio.sleep(CZUJNIK_OMP_S)
                try:
                    syg = self._tik_czujnika()
                    if syg != poprzednia:
                        if poprzednia is not None:
                            self._budz_rozmowcow(pelne=False)
                        poprzednia, zmiana = syg, True
                    # Jeden czytelnik transkryptów. Nawet przy długim odczycie czujnik rozmów działa dalej.
                    if odczyt is not None:
                        if not odczyt.done():
                            continue
                        zakonczony, odczyt = odczyt, None
                        zakonczony.result()
                    podagenci = getattr(self.rozmowcy, "podagenci", None)
                    if podagenci is not None and (zmiana or podagenci.pora()):
                        zmiana = False
                        odczyt = asyncio.create_task(asyncio.to_thread(podagenci.tik))
                except Exception as exc:
                    self.log(f"jarvo-hq: czujnik omp: {type(exc).__name__}")
        finally:
            if odczyt is not None:
                await asyncio.gather(odczyt, return_exceptions=True)

    def _tik_czujnika(self) -> tuple:
        """Na pętli tylko sygnatura plików. Podagenci poza pętlą sami nadają zmianę."""
        return self.rozmowcy.sygnatura_omp()

    def _raporty(self) -> None:
        if self.raporty is None:
            return
        if not self._raporty_po_starcie:     # raporty z ostatniej doby zebrane przed startem (klucz wpisu: bez dubla)
            self._raporty_po_starcie = True
            doba = self.raporty.dla_rozmow_od(self.raporty.zegar() - RAPORTY_WSTECZ_S)
            # przypomnienie oddane w swojej rozmowie, potem usuniętej, wróciłoby po restarcie do głównej; niedoręczone
            # i tak ponawia `runda`
            self._raporty_do_rozmow([r for r in doba if not r.get("sesja")])
        nowe = self.raporty.runda(po_nowych=self._raporty_do_rozmow)
        if nowe:
            self.hub.nadaj("raporty.nowe", nowe)

    def _os_floty(self) -> None:
        if self.os_floty is None:
            return
        zmiany = self.os_floty.runda()
        if zmiany:
            self.hub.nadaj("flota.os", {"zadania": zmiany})

    def _mozg(self) -> None:
        """Otwarty Mózg pyta o graf od nowa po zmianie w skarbcu. Bez otwartej karty czujnik śpi, a zmianę z tego czasu
        zobaczy pierwsza runda po jej powrocie."""
        if self.mozg is not None and self.hub.liczba_polaczen() and self.mozg.runda():
            self.hub.nadaj("mozg.zmiana", {})

    def _raporty_do_rozmow(self, raporty: list[dict]) -> bool:
        """Raport rozmówcy bez lustra Hermesa do jego wątku; błąd nie wstrzymuje kanału Aktualizacje."""
        try:
            self.rozmowcy.raporty(raporty)
            return True
        except Exception as exc:
            self.log(f"jarvo-hq: raporty w rozmowach: {type(exc).__name__}")
            return False

    def zamknij(self, czekaj: float = 5.0) -> None:
        """Koniec wątku i jego połączeń (testy); w dashboardzie wątek kończy się z procesem."""
        if self.loop is not None and self._koniec is not None and not self.loop.is_closed():
            self.loop.call_soon_threadsafe(self._koniec.set)
        if self.watek is not None:
            self.watek.join(czekaj)
        self.stan = "zamkniety"

    # ------------------------------------------------------------------------------------------- most dla tras
    def dziala(self) -> bool:
        return self.stan == "ok" and self.loop is not None and not self.loop.is_closed()

    def wykonaj(self, coro) -> "asyncio.Future":
        """Korutyna na pętli silnika; wynik jako awaitable pętli wołającego. Anulowanie wołającego (klient się
        rozłączył, zamykanie) nie anuluje operacji silnika: ta kończy się, wynik przepada."""
        if not self.dziala():
            coro.close()
            raise SilnikNiedostepny(self.stan)
        fut = asyncio.wrap_future(asyncio.run_coroutine_threadsafe(coro, self.loop))
        fut.add_done_callback(lambda f: f.cancelled() or f.exception())     # wynik porzucony bez ostrzeżenia
        return asyncio.shield(fut)

    def wykonaj_fn(self, fn: Callable, *arg, **kw):
        """Zwykła funkcja (zapis do rozmowy.db) na wątku silnika."""
        async def _f():
            return fn(*arg, **kw)
        return self.wykonaj(_f())

    # ------------------------------------------------------------------------------------------- ustawienia
    def _adres_lokalny(self) -> str:
        """Adres podpiętego serwera modelu na tym komputerze (`<stan>/local-ai.json`) do błędu tury; pusto bez niego."""
        d = self.lokalne.ustawienie() if self.lokalne is not None else {}
        return str(d.get("adres") or "") if d.get("wlaczony") else ""

    def _model_lokalny(self, chciany: str = "") -> dict | None:
        """Model, który podpięty lokalny serwer (`local-ai`) naprawdę ma: `chciany`, gdy go ma, inaczej wybrany
        w ustawieniach, inaczej pierwszy z serwera; None, gdy serwer wyłączony albo nie odpowiada."""
        if self.lokalne is None:
            return None
        d = self.lokalne.ustawienie()
        if not d.get("wlaczony"):
            return None
        try:
            modele = self.lokalne.sprawdz_podlaczony()
        except Exception:
            modele = {}
        if not modele:
            return None
        wyb = str(d.get("model") or "")
        model = chciany if chciany in modele else wyb if wyb in modele else next(iter(modele))
        return {"provider": "local-ai", "model": model}

    def _samonapraw_lokalny(self, powod: str = "") -> None:
        if self.lokalne is not None:
            try:
                self.lokalne.samonapraw_w_tle(powod)
            except Exception:
                pass

    def _model_z_profilu(self, agent: str) -> tuple[str, str]:
        """(provider, default_model) z config.yaml profilu; ("", "") gdy brak."""
        apl = getattr(self.m, "aplikacja", None)
        if apl is not None and hasattr(apl, "_config"):
            try:
                m = apl._config(self.home / "profiles" / agent).get("model")
                if isinstance(m, dict):
                    return str(m.get("provider") or "").strip().lower(), str(m.get("default") or "").strip()
            except Exception:
                pass
        return "", ""

    def _zapewnij_lekki(self) -> None:
        """Tworzy/aktualizuje `<dane>/profiles/jarvo-lekki` (gdy instalacja ma kod Jarva) i czyści pamięć klucza."""
        if self.lokalne is None or not getattr(self.lokalne, "dostepne", False):
            return
        try:
            _mod, u = self.lokalne._modul()
            from jarvo import lekki_profil
            wynik = lekki_profil.zapewnij(u)
            if wynik.get("zmieniony") and getattr(self, "_klucze", None) is not None:
                self._klucze.zapomnij(lekki_profil.PROFIL)
        except Exception:
            pass

    def _wybierz_tryb(self, wid: str, agent: str, model: dict | None = None) -> dict:
        """Decyzja trybu (lekki / pelny) dla tury koordynatora `jarvo` w wątku `wid`."""
        wybor = self.m.przebiegi.tryb_czlonka(self.db, wid, agent) if self.db is not None else ""
        dost = str((model or {}).get("provider") or "").strip().lower().removeprefix("custom:")
        nazwa_m = str((model or {}).get("model") or "").strip()
        if not dost or not nazwa_m:
            p_dost, p_mod = self._model_z_profilu(agent)
            dost = dost or p_dost.removeprefix("custom:")
            nazwa_m = nazwa_m or p_mod
        # gdy główny dostawca profilu nie jest zalogowany i brak ręcznego wyboru dostawcy, uwzględnij zapasowy local-ai
        if dost and dost != "local-ai" and not (model or {}).get("provider") and self.lokalne is not None:
            komendy_mod = getattr(self.m, "komendy", None)
            sp = getattr(komendy_mod, "sprawdz_dostawce_hermesa", None)
            if callable(sp):
                try:
                    st_d = sp(agent, dost, lokalne=self.lokalne)
                except Exception:
                    st_d = None
                if isinstance(st_d, dict) and st_d.get("dziala") is False:
                    zast = self._model_lokalny()
                    if isinstance(zast, dict) and zast.get("provider") == "local-ai":
                        dost = "local-ai"
                        nazwa_m = str(zast.get("model") or nazwa_m)
        if self.lokalne is not None and hasattr(self.lokalne, "tryb_dla"):
            return self.lokalne.tryb_dla(nazwa_m, dost, wybor)
        lok_mod = getattr(self.m, "lokalne", None)
        if lok_mod is not None and hasattr(lok_mod, "tryb_dla"):
            return lok_mod.tryb_dla(nazwa_m, dost, wybor)
        return {"tryb": wybor or "pelny", "wybor": wybor or "auto", "zrodlo": "reczny" if wybor else "auto",
                "powod_kod": "brak", "powod": "Tryb lekki" if wybor == "lekki" else "Pełny Jarvo",
                "powod_en": "Light mode" if wybor == "lekki" else "Full Jarvo",
                "parametry_mld": None, "aktywne_mld": None, "okno": None, "szacunek": False,
                "nieznany_rozmiar": False, "lokalny": dost == "local-ai"}

    def tryb_watku(self, wid: str, agent: str = "jarvo") -> dict:
        """Bieżący efektywny tryb (lekki / pelny) dla wątku (do tras, `/tryb`, blokady `@agent` i stopki)."""
        if agent != "jarvo" or self.db is None:
            return {"tryb": "pelny", "wybor": "auto", "zrodlo": "auto", "powod_kod": "nie_jarvo",
                    "powod": "Pełny Jarvo", "powod_en": "Full Jarvo",
                    "parametry_mld": None, "aktywne_mld": None, "okno": None, "szacunek": False,
                    "nieznany_rozmiar": False, "lokalny": False}
        model = self.m.przebiegi.wybor_czlonka(self.db, wid, agent)
        return self._wybierz_tryb(wid, agent, model)

    def angielski(self) -> bool:
        """Właściciel używa Jarva po angielsku (`Język` w USER.md, jak wiedza/plugin/tematy.py)."""
        try:
            skarbiec = Path(os.environ.get("JARVO_KNOWLEDGE_DIR") or self.jarvo_dir / "knowledge")
            profil = (skarbiec / "user" / "USER.md").read_text(encoding="utf-8", errors="replace")
        except OSError:
            return False
        return bool(re.search(r"^[ \t]*-?[ \t]*(?:Język|Language):[ \t]*(?:angielski|english|en(?:_[a-z]{2})?)\b",
                              profil[:20000].replace("**", ""), re.I | re.M))

    def _czas_zgody(self, agent: str) -> float:
        cfg = (self.home / "config.yaml") if agent in ("", "default") else (self.home / "profiles" / agent / "config.yaml")
        return self.m.przebiegi.czas_zgody_z_configu(cfg)

    def _aktualizacja(self) -> bool:
        st = self.stan_aktualizacji() or {}
        return bool(st.get("online") and st.get("state") == "updating")

    def _brama_mloda(self) -> bool:
        """Silnik albo brama wstała mniej niż 2 min temu (ostatni start w `gateway-starts.log`, aplikacja.py)."""
        if time.time() - self.start_at < 120:
            return True
        apl = getattr(self.m, "aplikacja", None)
        return bool(apl and apl.brama_mloda(self.home))

    def _obrazy_wprost(self) -> bool:
        if os.environ.get("JARVO_HQ_OBRAZY_WPROST") == "0":
            return False
        return (self.db.meta("obrazy_wprost", "1") if self.db else "1") != "0"

    # ------------------------------------------------------------------------------------------- zdrowie
    def zdrowie(self) -> dict:
        out: dict[str, Any] = {"silnik": "ok" if self.dziala() else ("awaria" if self.stan == "awaria" else self.stan),
                               "pid": os.getpid(), "czytnik": self.czytnik.tryb if self.czytnik else None,
                               "strumien": {"polaczenia": self.hub.liczba_polaczen()}}
        if self.blad:
            out["silnik_blad"] = self.blad
        if self.obserwator is not None:
            out["obserwator"] = self.obserwator.zdrowie()
        if self.rejestr is not None:
            out["rejestr"] = self.rejestr.zdrowie()
        return out


def instancja() -> Silnik | None:
    mod = sys.modules.get(STRAZNIK)
    return getattr(mod, "silnik", None) if mod else None


def zarejestruj(s: Silnik) -> Silnik:
    """Jeden silnik na proces: pierwszy zarejestrowany wygrywa."""
    mod = sys.modules.get(STRAZNIK)
    if mod is None:
        mod = types.ModuleType(STRAZNIK)
        mod.silnik = None
        sys.modules[STRAZNIK] = mod
    if mod.silnik is None:
        mod.silnik = s
    return mod.silnik
