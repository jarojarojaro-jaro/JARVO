"""Usługa Komputera Jarva natywnie (docs/NATYWNIE.md J01–J13): jeden proces właściciela, bez kluczy floty.

    python -I -X utf8 <app>/komputer/usluga.py [--korzen <root>] [--okno|--w-tle] [--przegladarka <program>]
                                               [--strona-testowa <katalog>] [--zastap]

Bez flag okno albo tło, program przeglądarki i stronę próby usługa bierze z `<stan>/komputer/ustawienia.json`
(zapisuje je `jarvo komputer on|okno`): tak uruchamia ją nadzorca Jarva (usługa `komputer`, jarvo/nadzorca.py), z
`--zastap`: gdy blokadę trzyma usługa uruchomiona wcześniej poza nadzorcą, dostaje `stop` z tokenem właściciela
i nowa czeka do 40 s, aż tamta skończy.

Kolejność startu (każdy krok, który się nie uda, kończy usługę: Komputer bez filtra nie wstaje):
  1. blokada `<stan>/komputer/usluga.lock` (jedna usługa na korzeń), token właściciela `wlasciciel.klucz` (nowy przy
     każdym starcie, tylko dla właściciela);
  2. proxy filtrujące na 127.0.0.1 (port od systemu) i samotest: metadane chmury, panel i API Jarva na pętli
     zwrotnej, sieć lokalna i port 25 muszą dostać 403;
  3. przeglądarka Jarva (Google Chrome z systemu, jarvo/chrome.py; profil `<dane>/jarvo/komputer/profil`, okno
     widoczne albo `--headless=new`) z CDP przez potok, sterownik (sterownik_cdp.py) i samotest przeglądarki: karta
     z adresem panelu Jarva musi pójść przez proxy i zostać odrzucona;
  4. kanały `cua` (MCP dla bramki floty) i `ster` (stan, pauza, wznowienie, dziennik; właściciel: stop, okno,
     wyczyść oraz Ekran w HQ: klatka podglądu, przejmij, wejście właściciela), stan w `<stan>/komputer/usluga.json`.
Pliki, które właściciel wybiera dla strony (pole pliku), HQ kładzie w `<dane>/jarvo/komputer/wysylane`: sterownik
przekazuje stronie tylko pliki z tego katalogu.
Przeglądarka, która padnie, wstaje od nowa z tym samym profilem (przerwa rośnie do 60 s). SIGTERM, SIGINT i Ctrl+Break
(nadzorca Jarva) zatrzymują usługę łagodnie. Na Linuksie bez przestrzeni nazw użytkownika (Ubuntu 24.04 z AppArmor)
przeglądarka startuje drugi raz z `--no-sandbox` i status mówi to wprost (decyzja I41).

Restart: usługa wstaje z każdym restartem Jarva (aktualizacja, `jarvo restart`), bo działa pod jego nadzorcą. Karty ze
stroną http(s) (najwyżej 8) zapisuje przy zatrzymaniu w `<stan>/komputer/karty.json`, a start w ciągu PRZYWROC_DO s
otwiera je z powrotem (profil daje zalogowania), z postojem dopiero po POSTOJ_PO_PRZYWROCENIU s; tak samo po
restarcie przeglądarki z HQ, zmianie okna i pojedynczym padnięciu. Przed każdym startem przeglądarki usługa kończy
procesy z argumentem `--user-data-dir=<profil>` (resztka usługi zabitej bez sprzątania), a po zamknięciu
przeglądarki resztę jej grupy procesów (cdp.Przegladarka.zamknij).

Postój: gdy z ekranu nikt nie korzysta, karty przechodzą na `about:blank` (sterownik_cdp.zaparkuj), bo strona
zostawiona po zadaniu (animacja, skrypty) zajmowała ponad rdzeń procesora godzinami, także w tle. „Nikt” to razem:
żadnej czynnej sesji Jarva (sesja otwarta, ale bez wiadomości od CISZA_SESJI s, liczy się jak zakończona:
Hermes trzyma sterownik otwarty do godziny po turze agenta w bramie), żadnej pauzy (prośba Jarva albo przejęcie
w HQ: strona czeka na właściciela taka, jaka jest), podgląd w HQ wyłączony, a przy oknie widocznym żadna karta nie
ma fokusu (właściciel nie pracuje w oknie sam). Po POSTOJ_PO s takiej ciszy usługa parkuje karty, zapisuje to
w logu, w dzienniku decyzji i w stanie (`postoj`). Profil, ciasteczka i zalogowania zostają, strona jest w historii
karty (Wstecz).
"""
from __future__ import annotations

import argparse
import json
import os
import secrets
import shutil
import signal
import sys
import threading
import time
from datetime import datetime, timezone
from pathlib import Path

_APP = Path(__file__).resolve().parent.parent
if str(_APP) not in sys.path:
    sys.path.insert(0, str(_APP))

from jarvo import chrome, przenosne, sciezki, srodowisko, zmiany_hosta  # noqa: E402
from komputer import cdp, filtr, kanal, przegladarka, sterownik_cdp, wejscie_natywne  # noqa: E402

KOD_BLAD = 1
KOD_FILTR = 3                      # samotest filtra albo przeglądarki nie przeszedł: Komputer nie wstaje
PORT_PANELU = 9119
CZAS_ZASTAPIENIA = 40.0            # s: tyle usługa z --zastap czeka, aż poprzednia odda blokadę (jak CZAS_STOPU off)
POSTOJ_PO = 60.0                   # s bez sesji Jarva, pauzy, podglądu i fokusu okna: karty na about:blank
PRZYWROC_DO = 1800.0               # s od zatrzymania: karty z karty.json wracają, starsze zapisy przepadają
POSTOJ_PO_PRZYWROCENIU = 300.0     # s ciszy przed postojem kart otwartych z powrotem po restarcie
CISZA_SESJI = 900.0                # s bez wiadomości od agenta: otwarta sesja Jarva nie liczy się jako czynna
CO_ILE_FOKUS = 5.0                 # s: przy oknie widocznym co tyle sprawdzamy, czy właściciel pracuje w oknie
ZMIENNE_EKRANU = ("DISPLAY", "WAYLAND_DISPLAY", "XAUTHORITY")   # Linux: ustawienie `ekran` (jarvo komputer on|okno)


def log(*a: object) -> None:
    """Wiersz dziennika usługi na stderr (nadzorca i `jarvo komputer on` kierują go do `<logi>/komputer.log`)."""
    if sys.stderr is not None:                     # pythonw.exe bez przekierowania: bez konsoli, bez dziennika
        print(f"[{datetime.now().strftime('%Y-%m-%d %H:%M:%S')}] [komputer]", *a, file=sys.stderr, flush=True)


def katalogi(u: sciezki.Uklad) -> dict[str, Path]:
    """Katalogi Komputera: dane (profil, pobrane, dziennik, pauza; przeżywają aktualizacje i migrację J16) i stan."""
    dane = u.jarvo_dane / "komputer"
    stan = kanal.katalog_stanu(u.root)
    return {"dane": dane, "profil": dane / "profil", "pobrane": dane / "pobrane", "wysylane": dane / "wysylane",
            "stan": stan, "karty": stan / "karty.json", "sejf_kart": u.jarvo_dane / "konfig" / "karty",
            "sejf_hasel": u.jarvo_dane / "konfig" / "hasla",
            "ustawienia": stan / "ustawienia.json", "usluga": stan / "usluga.json", "token": stan / "wlasciciel.klucz",
            "blokada": stan / "usluga.lock", "log_przegladarki": u.logi / "komputer-przegladarka.log"}


def ustawienia(u: sciezki.Uklad) -> dict:
    return srodowisko.wczytaj_json(katalogi(u)["ustawienia"])


def zapisz_ustawienia(u: sciezki.Uklad, **zmiany) -> dict:
    k = katalogi(u)
    biezace = ustawienia(u)
    biezace.update({x: y for x, y in zmiany.items()})
    przenosne.zapisz_atomowo(k["ustawienia"], json.dumps(biezace, ensure_ascii=False, indent=2) + "\n")
    return biezace


class Usluga:
    def __init__(self, u: sciezki.Uklad, *, program: str, okno: bool, strona_testowa: Path | None = None,
                 port_panelu: int = PORT_PANELU, port_proxy: int = 0, zastap: bool = False):
        self.u = u
        self.k = katalogi(u)
        self.program = program
        self.okno = okno
        self.strona_testowa = strona_testowa
        self.port_panelu = port_panelu
        self.port_proxy = port_proxy
        self.stop = threading.Event()
        self.zadania: list[tuple[str, dict, threading.Event, dict]] = []
        self._lock = threading.Lock()
        self.proxy: filtr.Proxy | None = None
        self.przegl: cdp.Przegladarka | None = None
        self.sterownik: sterownik_cdp.Sterownik | None = None
        self.wejscie: wejscie_natywne.WejscieNatywne | None = None
        self.serwery: list[kanal.Serwer] = []
        self.bez_piaskownicy = False
        self.bez_limitu_cpu = False        # start w jednostce systemd z limitem CPU się nie udał: dalej bez niej
        self.samotest: dict = {}
        self.od = datetime.now(timezone.utc).isoformat(timespec="seconds")
        self.restarty = 0
        self.zastap = zastap
        self.postoj: str | None = None             # od kiedy karty stoją zaparkowane (czas UTC)
        self._wolny_od: float | None = None        # od kiedy nikt nie korzysta z ekranu (zegar monotoniczny)
        self._fokus_sprawdzony = 0.0

    # ------------------------------------------------------------------ przeglądarka

    def _argumenty(self) -> list[str]:
        return przegladarka.flagi(profil=self.k["profil"], port_proxy=self.proxy.port if self.proxy else None,
                                  okno=self.okno, bez_piaskownicy=self.bez_piaskownicy,
                                  emulacja=przegladarka.x64_w_emulacji(self.program), program=self.program)

    def _env_przegladarki(self) -> dict:
        """Środowisko przeglądarki bez kluczy floty i sekretów właściciela (srodowisko.przechodzi). Linux: katalogi
        XDG w katalogu Komputera: Chrome trzyma raporty awarii w domyślnym katalogu danych mimo --user-data-dir,
        a do tego bazę NSS i cache fontconfig (CI natywnie: ~/.config/google-chrome-for-testing, ~/.local/share/pki,
        ~/.cache/fontconfig zostawały po odinstalowaniu). Okno na Linuksie: zmienne pulpitu, których proces nie ma
        (usługa pod nadzorcą z systemd --user), z ustawienia `ekran` zapisanego w terminalu właściciela."""
        env = {k: v for k, v in os.environ.items() if srodowisko.przechodzi(k)
               and not k.upper().startswith(("HERMES_", "JARVO_"))}
        if sciezki.LINUX:
            env["LANGUAGE"] = "pl"                 # Linux: język interfejsu z otoczenia (--lang tam nie działa)
            xdg = self.k["profil"].parent / "xdg"
            env.update({"XDG_CONFIG_HOME": str(xdg / "config"), "XDG_CACHE_HOME": str(xdg / "cache"),
                        "XDG_DATA_HOME": str(xdg / "data")})
            ekran = ustawienia(self.u).get("ekran") if self.okno else None
            for k, v in (ekran.items() if isinstance(ekran, dict) else []):
                if k in ZMIENNE_EKRANU and isinstance(v, str) and v:
                    env.setdefault(k, v)
        return env

    def _slad_raportow_awarii(self) -> None:
        """macOS i Windows: Chrome zakłada domyślny katalog danych dla raportów awarii (Crashpad) mimo
        --user-data-dir (chrome_paths.cc, DIR_CRASH_DUMPS). Gdy go jeszcze nie ma, wpis w dzienniku zmian hosta przed
        startem: `jarvo uninstall` usunie go, jeśli w środku są tylko raporty awarii (cudzego nie rusza)."""
        if sciezki.MACOS:
            cel = Path.home() / "Library" / "Application Support" / "Google" / "Chrome"
            dozwolone = ["Crashpad"]
        elif sciezki.WINDOWS and os.environ.get("LOCALAPPDATA"):
            cel = Path(os.environ["LOCALAPPDATA"]) / "Google" / "Chrome"
            dozwolone = ["User Data/Crashpad"]
        else:
            return
        try:
            zmiany_hosta.katalog_przed_zmiana(self.u, cel, dozwolone)
        except OSError as e:
            log(f"dziennik zmian hosta: nie zapisałem katalogu raportów przeglądarki ({e})")

    def uruchom_przegladarke(self) -> None:
        przegladarka.sprzatnij_osierocone(self.k["profil"], log)
        przegladarka.przygotuj_profil(self.k["profil"], self.k["pobrane"])
        self._slad_raportow_awarii()
        self.k["log_przegladarki"].parent.mkdir(parents=True, exist_ok=True)
        for proba in range(3):
            env = self._env_przegladarki()
            if os.environ.get("XDG_RUNTIME_DIR"):
                env.setdefault("XDG_RUNTIME_DIR", os.environ["XDG_RUNTIME_DIR"])    # systemd-run --user go potrzebuje
            limit = [] if self.bez_limitu_cpu else przegladarka.limit_cpu(env)
            b = cdp.Przegladarka(self.program, self._argumenty(), env=env, log=self.k["log_przegladarki"],
                                 opakowanie=limit)
            b.start()
            try:
                b.wyslij("Browser.getVersion", czas=30)
            except cdp.BladCDP as e:
                b.zamknij(5)
                if sciezki.LINUX and not self.bez_piaskownicy and przegladarka.brak_piaskownicy(
                        self.k["log_przegladarki"]):
                    log("przeglądarka nie wstała z piaskownicą (brak przestrzeni nazw użytkownika): start z "
                        "--no-sandbox; zainstaluj profil AppArmor (docs/NATYWNIE.md I41)")
                    self.bez_piaskownicy = True
                    continue
                if limit:                              # jednostka z limitem CPU nie wstała: start jak dotąd
                    log(f"przeglądarka nie wstała w jednostce z limitem CPU ({e.tekst}): start bez limitu")
                    self.bez_limitu_cpu = True
                    continue
                raise RuntimeError(f"przeglądarka Jarva nie wstała: {e.tekst}") from None
            break
        glowny = przegladarka.ogranicz_cpu(b.pid)
        log("limit CPU przeglądarki: " + (f"strony {przegladarka.LIMIT_CPU} (jednostka {limit[-2]})" if limit
                                          else "brak systemd --user, strony bez limitu")
            + (f", proces główny {przegladarka.LIMIT_CPU_GLOWNY} ({glowny})" if glowny else ""))
        self.k["wysylane"].mkdir(parents=True, exist_ok=True)
        st = sterownik_cdp.Sterownik(b, pobrane=self.k["pobrane"], w_tle=not self.okno,
                                     strona_testowa=self.strona_testowa, log=log, wysylane=self.k["wysylane"],
                                     marka="Google Chrome" if chrome.markowy(self.program) else None,
                                     sejf_kart=self.k["sejf_kart"], sejf_hasel=self.k["sejf_hasel"])
        st.start()
        self.przegl, self.sterownik = b, st
        if self.wejscie is not None:
            self.wejscie.sterownik = st
        log(f"przeglądarka: {st.produkt} (pid {b.pid}), {'okno widoczne' if self.okno else 'w tle'}"
            + (", BEZ piaskownicy" if self.bez_piaskownicy else ""))

    def zatrzymaj_przegladarke(self) -> list[dict]:
        """Koniec przeglądarki; zwraca jej karty ze stroną (adresy z ostatnich zdarzeń, także po padnięciu), żeby
        restart mógł je otworzyć z powrotem."""
        if self.wejscie is not None:
            self.wejscie.sterownik = None
        b, st, self.przegl, self.sterownik = self.przegl, self.sterownik, None, None
        karty = st.karty() if st is not None else []
        if b is not None:
            b.zamknij(10)
        return karty

    def przywroc_karty(self, karty: list[dict], skad: str) -> None:
        """Karty sprzed restartu z powrotem (w tle: usługa jest już gotowa, strony wczytują się same)."""
        st = self.sterownik
        if not karty or st is None:
            return

        def przywroc() -> None:
            try:
                ile = st.przywroc(karty)
            except (cdp.BladCDP, sterownik_cdp.BladSterownika) as e:
                log(f"karty sprzed {skad} nie wróciły: {e}")
                return
            log(f"karty sprzed {skad}: {ile} z {len(karty)} otwarte z powrotem (zalogowania z profilu)")

        threading.Thread(target=przywroc, name="przywroc-karty", daemon=True).start()

    def _zapisz_karty(self, karty: list[dict]) -> None:
        """Karty ze stroną przy zatrzymaniu usługi (restart Jarva, aktualizacja): następny start otwiera je, jeśli
        wstanie w ciągu PRZYWROC_DO s."""
        if not karty:
            return
        try:
            przenosne.zapisz_atomowo(self.k["karty"], json.dumps({"zapisano": time.time(), "karty": karty},
                                                                 ensure_ascii=False) + "\n", tryb=0o600)
        except OSError as e:
            log(f"karty: nie zapisałem kart przed zatrzymaniem ({e})")

    def _karty_sprzed_restartu(self) -> list[dict]:
        plik = self.k["karty"]
        dane = srodowisko.wczytaj_json(plik)
        try:
            plik.unlink()
        except OSError:
            pass
        if not isinstance(dane, dict) or not isinstance(dane.get("karty"), list):
            return []
        if not isinstance(dane.get("zapisano"), (int, float)) or time.time() - dane["zapisano"] > PRZYWROC_DO:
            return []
        return dane["karty"]

    def samotest_przegladarki(self) -> dict:
        """Karta z adresem panelu Jarva (https, więc CONNECT) ma pójść przez proxy i dostać odmowę filtra."""
        przed = self.proxy.statystyki.zablokowane
        cel = self.przegl.wyslij("Target.createTarget", {"url": f"https://127.0.0.1:{self.port_panelu}/jarvo-samotest"})
        koniec = time.monotonic() + 15
        while time.monotonic() < koniec and self.proxy.statystyki.zablokowane == przed:
            time.sleep(0.1)
        try:
            self.przegl.wyslij("Target.closeTarget", {"targetId": cel["targetId"]}, czas=5)
        except cdp.BladCDP:
            pass
        ok = any(c == f"127.0.0.1:{self.port_panelu}" for _, c, _ in list(self.proxy.statystyki.ostatnie))
        return {"ok": ok, "cel": f"https://127.0.0.1:{self.port_panelu}/"}

    # ------------------------------------------------------------------ polecenia właściciela (kanał ster)

    def polecenie(self, co: str, p: dict) -> dict:
        if co == "stan":
            return self.stan()
        if co == "stop":
            self.stop.set()
            return {"ok": True, "stop": True}
        gotowe, wynik = threading.Event(), {}
        with self._lock:
            self.zadania.append((co, p, gotowe, wynik))
        if not gotowe.wait(90):
            return {"ok": False, "blad": f"{co}: usługa nie skończyła w 90 s"}
        return wynik or {"ok": True}

    def _wykonaj(self, co: str, p: dict) -> dict:
        if co == "okno":
            self.okno = bool(p.get("okno"))
            zapisz_ustawienia(self.u, okno=self.okno)
            karty = self.zatrzymaj_przegladarke()
            self.uruchom_przegladarke()
            self.przywroc_karty(karty, "zmiany okna")
            return {"ok": True, "okno": self.okno}
        if co == "restart":
            karty = self.zatrzymaj_przegladarke()
            self.uruchom_przegladarke()
            self.przywroc_karty(karty, "restartu przeglądarki")
            return {"ok": True}
        if co == "wyczysc":
            self.zatrzymaj_przegladarke()
            for nazwa in ("profil", "pobrane", "wysylane"):
                shutil.rmtree(self.k[nazwa], ignore_errors=True)
            self.uruchom_przegladarke()
            return {"ok": True, "wyczyszczone": ["profil", "pobrane", "wysylane"]}
        return {"ok": False, "blad": f"nieznane polecenie {co}"}

    def stan(self) -> dict:
        st = self.sterownik
        return {"pid": os.getpid(), "od": self.od, "okno": self.okno, "program": self.program,
                "przegladarka": getattr(st, "produkt", None), "pid_przegladarki": self.przegl.pid if self.przegl else None,
                "dziala": bool(self.przegl and self.przegl.dziala()), "proxy": self.proxy.port if self.proxy else None,
                "filtr": self.proxy.statystyki.slownik() if self.proxy else {},
                "pobrania": dict(st.statystyki) if st else {}, "okna": len(st.okna()) if st else 0,
                "podglad": st is not None and st.podglad_wlaczony,
                "piaskownica": not self.bez_piaskownicy, "samotest": self.samotest, "restarty": self.restarty,
                "strona_testowa": self.strona_testowa is not None, "postoj": self.postoj}

    def _zapisz_stan(self) -> None:
        dane = {**self.stan(), "cua": kanal.adres(self.u.root, "cua"), "ster": kanal.adres(self.u.root, "ster"),
                "zapisano": datetime.now(timezone.utc).isoformat(timespec="seconds")}
        przenosne.zapisz_atomowo(self.k["usluga"], json.dumps(dane, ensure_ascii=False, indent=2) + "\n")

    # ------------------------------------------------------------------ cykl życia

    def uruchom(self) -> int:
        self.k["stan"].mkdir(parents=True, exist_ok=True)
        try:
            przenosne.chron(self.k["stan"], katalog=True)
        except OSError as e:
            log(f"ochrona katalogu stanu: {e}")
        zamek = przenosne.Zamek(self.k["blokada"], czekaj=False)
        if not self._zajmij(zamek):
            log("usługa Komputera już działa dla tego korzenia")
            return KOD_BLAD
        try:
            return self._uruchom_pod_blokada()
        finally:
            self._sprzatnij()
            zamek.__exit__(None, None, None)

    def _zajmij(self, zamek: przenosne.Zamek) -> bool:
        """Blokada jednej usługi na korzeń. Zajęta: odmowa, a z `zastap` (start pod nadzorcą) usługa, która ją trzyma
        (uruchomiona wcześniej w tle przez `jarvo komputer on`), dostaje `stop` z tokenem właściciela i mamy
        CZAS_ZASTAPIENIA s na jej koniec."""
        try:
            zamek.__enter__()
            return True
        except BlockingIOError:
            if not self.zastap:
                return False
        log("usługa Komputera już działa dla tego korzenia poza nadzorcą: proszę ją o koniec i zastępuję")
        try:
            token = self.k["token"].read_text(encoding="utf-8").strip()
            kanal.zapytaj(kanal.adres(self.u.root, "ster"), {"polecenie": "stop", "token": token}, 10.0,
                          kanal.pid_uslugi(self.u.root))
        except (OSError, ValueError) as e:             # także kanal.BladKanalu: tamta dopiero startuje albo wisi
            log(f"poprzednia usługa nie przyjęła polecenia stop ({e})")
        koniec = time.monotonic() + CZAS_ZASTAPIENIA
        while time.monotonic() < koniec and not self.stop.is_set():
            try:
                zamek.__enter__()
                return True
            except BlockingIOError:
                self.stop.wait(0.5)
        return False

    def _port_podgladu(self) -> int | None:
        """Port podglądu stron HQ z `state/preview.json` (edytor filmów wyświetla w nim ujęcie); brak pliku = None."""
        try:
            port = json.loads((self.u.dane / "jarvo" / "state" / "preview.json").read_text(encoding="utf-8")).get("port")
        except (OSError, ValueError, AttributeError):
            return None
        return port if isinstance(port, int) and port != self.port_panelu else None

    def _uruchom_pod_blokada(self) -> int:
        token = secrets.token_urlsafe(32)
        przenosne.zapisz_atomowo(self.k["token"], token, tryb=0o600)
        przenosne.chron(self.k["token"], katalog=False)
        self.proxy = filtr.Proxy(log=log, port=self.port_proxy, panel=self.port_panelu, podglad=self._port_podgladu)
        port = self.proxy.start()
        test = filtr.samotest(port, self.port_panelu)
        self.samotest = {"filtr": test}
        if not test["ok"]:
            zle = [c["cel"] for c in test["cele"] if c["kod"] != 403]
            log(f"BŁĄD: filtr ruchu przepuścił albo nie odpowiedział dla {', '.join(zle)}: Komputer nie wstaje")
            return KOD_FILTR
        log(f"filtr ruchu: proxy 127.0.0.1:{port}, samotest {len(test['cele'])} adresów zakazanych: odrzucone")
        try:
            self.uruchom_przegladarke()
        except (RuntimeError, OSError) as e:
            log(f"BŁĄD: {e}")
            return KOD_BLAD
        test_b = self.samotest_przegladarki()
        self.samotest["przegladarka"] = test_b
        if not test_b["ok"]:
            log("BŁĄD: przeglądarka nie poszła przez filtr ruchu do panelu Jarva: Komputer nie wstaje")
            return KOD_FILTR
        log("filtr ruchu: przeglądarka idzie przez proxy (adres panelu Jarva odrzucony)")
        self.wejscie = wejscie_natywne.WejscieNatywne(self.k["dane"], token, self.polecenie, kanban=self.u.dane)
        self.wejscie.sterownik = self.sterownik
        for nazwa, obsluga in (("ster", self.wejscie.obsluz_ster), ("cua", self.wejscie.obsluz_cua)):
            self.serwery.append(kanal.Serwer(kanal.adres(self.u.root, nazwa), obsluga, nazwa).start())
        self._zapisz_stan()
        log(f"gotowe: kanały {kanal.adres(self.u.root, 'cua')} i {kanal.adres(self.u.root, 'ster')}, pauza "
            f"{'tak' if self.wejscie.ekran.wstrzymane else 'nie'}")
        karty = self._karty_sprzed_restartu()
        if karty:
            # strony wracają do pracy w toku: postój czeka dłużej, aż sesja agenta wróci po restarcie bramy
            self._wolny_od = time.monotonic() + POSTOJ_PO_PRZYWROCENIU - POSTOJ_PO
            self.przywroc_karty(karty, "zatrzymania usługi")
        return self._petla()

    def _petla(self) -> int:
        przerwa, ostatni_zapis = 2.0, time.monotonic()
        while not self.stop.is_set():
            self.stop.wait(0.25)
            with self._lock:
                zadania, self.zadania = self.zadania, []
            for co, p, gotowe, wynik in zadania:
                try:
                    wynik.update(self._wykonaj(co, p))
                except Exception as e:  # noqa: BLE001 - polecenie właściciela nie zatrzymuje usługi
                    wynik.update(ok=False, blad=f"{co}: {type(e).__name__}: {e}")
                gotowe.set()
                self._zapisz_stan()
            if self.sterownik is not None:
                try:
                    self.sterownik.podglad_bezczynny()          # podgląd bez widza staje (procesor)
                    self._postoj(time.monotonic())              # ekran bez nikogo: karty na pustą stronę (procesor)
                except cdp.BladCDP:
                    pass
            if self.przegl is not None and not self.przegl.dziala() and not self.stop.is_set():
                log(f"przeglądarka Jarva skończyła pracę; start od nowa za {przerwa:g} s")
                powtorna = przerwa > 2.0                      # padła znowu w ciągu ok. 30 s: bez kart, które ją kładą
                self.stop.wait(przerwa)
                przerwa = min(przerwa * 2, 60.0)
                karty = self.zatrzymaj_przegladarke()
                try:
                    self.uruchom_przegladarke()
                    self.restarty += 1
                    if not powtorna:
                        self.przywroc_karty(karty, "padnięcia przeglądarki")
                except (RuntimeError, OSError) as e:
                    log(f"przeglądarka nie wstała: {e}")
                self._zapisz_stan()
            if time.monotonic() - ostatni_zapis > 30:
                przerwa = max(2.0, przerwa / 2)
                self._zapisz_stan()
                ostatni_zapis = time.monotonic()
        log("zatrzymanie")
        return 0

    def _postoj(self, teraz: float) -> None:
        """Postój bezczynnej przeglądarki (docstring modułu); wołane co chwilę z pętli usługi, `teraz` to zegar
        monotoniczny. Karta, której nie udało się zaparkować, dostaje następną próbę po kolejnych POSTOJ_PO s."""
        st, wej = self.sterownik, self.wejscie
        if st is None or wej is None:
            return
        if wej.w_uzyciu(CISZA_SESJI, teraz) or st.podglad_wlaczony:
            self._wolny_od, self.postoj = None, None
            return
        if self._wolny_od is None:
            self._wolny_od = teraz
        if teraz - self._fokus_sprawdzony >= CO_ILE_FOKUS:
            self._fokus_sprawdzony = teraz
            if st.wlasciciel_przy_oknie():
                self._wolny_od, self.postoj = teraz, None
        if teraz - self._wolny_od < POSTOJ_PO:
            return
        self._wolny_od = teraz
        ile = st.zaparkuj()
        if ile:
            self.postoj = datetime.now(timezone.utc).isoformat(timespec="seconds")
            log(f"postój: nikt nie korzysta z ekranu od {POSTOJ_PO:g} s, kart na pustej stronie: {ile} "
                "(zalogowania zostają, strona wraca przez Wstecz)")
            wej.dziennik.zapisz({"narzedzie": "usluga", "decyzja": "postoj", "karty": ile})
            self._zapisz_stan()

    def _sprzatnij(self) -> None:
        for s in self.serwery:
            try:
                s.zamknij()
            except OSError:
                pass
        if self.wejscie is not None:
            for sesja in list(self.wejscie.sesje):
                try:
                    sesja.zamknij()
                except OSError:
                    pass
        self._zapisz_karty(self.zatrzymaj_przegladarke())
        if self.proxy is not None:
            self.proxy.zatrzymaj()
        for nazwa in ("usluga", "token"):
            try:
                self.k[nazwa].unlink()
            except OSError:
                pass


def main(argv: list[str] | None = None) -> int:
    p = argparse.ArgumentParser(prog="komputer-usluga", description="Usługa Komputera Jarva (przeglądarka Jarva).")
    p.add_argument("--korzen", help="korzeń instalacji (jak JARVO_ROOT)")
    tryb = p.add_mutually_exclusive_group()
    tryb.add_argument("--okno", action="store_true", default=None, help="okno przeglądarki widoczne na pulpicie")
    tryb.add_argument("--w-tle", dest="okno", action="store_false", help="przeglądarka w tle (--headless=new)")
    p.add_argument("--strona-testowa", metavar="KATALOG", help="próby: strona z katalogu pod https://*.jarvo.test/")
    p.add_argument("--przegladarka", metavar="PROGRAM", help="program przeglądarki (jarvo komputer on podaje Google "
                   "Chrome z systemu); bez niego zmienna próby albo Chrome z systemu")
    p.add_argument("--zastap", action="store_true", help="zastąp usługę tego korzenia uruchomioną poza nadzorcą")
    p.add_argument("--port-proxy", type=int, default=int(os.environ.get("JARVO_KOMPUTER_PORT_PROXY") or 0),
                   help="port proxy filtrującego na 127.0.0.1 (domyślnie dowolny wolny)")
    a = p.parse_args(argv)
    if a.korzen:
        os.environ["JARVO_ROOT"] = os.path.abspath(a.korzen)
    try:
        u = sciezki.uklad()
    except sciezki.BladUkladu as e:
        log(f"BŁĄD: {e}")
        return KOD_BLAD
    ust = ustawienia(u)
    program = a.przegladarka or przegladarka.program(os.environ, ust)
    if not program or not Path(program).is_file():
        log(f"BŁĄD: nie ma przeglądarki Jarva. {chrome.brak()}")
        return KOD_BLAD
    okno = a.okno if a.okno is not None else bool(ust.get("okno"))
    port = os.environ.get("JARVO_PANEL_PORT") or srodowisko.wczytaj_json(u.stan / "ustawienia.json").get(
        "JARVO_PANEL_PORT") or PORT_PANELU
    strona = a.strona_testowa or ust.get("strona_testowa")
    usluga = Usluga(u, program=program, okno=okno, port_panelu=int(port), port_proxy=a.port_proxy, zastap=a.zastap,
                    strona_testowa=Path(strona).resolve() if strona else None)
    for nazwa in ("SIGTERM", "SIGINT", "SIGBREAK"):
        if hasattr(signal, nazwa):
            signal.signal(getattr(signal, nazwa), lambda *_: usluga.stop.set())
    return usluga.uruchom()


if __name__ == "__main__":
    sys.exit(main())
