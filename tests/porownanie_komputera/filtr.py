"""Cienki styk testow filtra Komputera z programem Rust (feature `proby`, tryb `proba-filtr`).

Caly filtr, proxy i samotest sa w `rust/jarvo-komputer/src/{filtr,proxy}.rs`; ten modul tylko przekazuje
wywolania i dane wstrzykniete w tescie przez protokol JSON na stdin/stdout procesu testowego.
"""
from __future__ import annotations

import atexit
import json
import os
import subprocess
import threading
from pathlib import Path


def _uruchom() -> subprocess.Popen[str]:
    binarka = Path(os.environ["JARVO_KOMPUTER_PROBY"])
    return subprocess.Popen(
        [str(binarka), "proba-filtr"],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=None,
        text=True,
        encoding="utf-8",
        bufsize=1,
    )


class _Most:
    """Jeden proces `proba-filtr`: zadania w jedna strone, pytania Rust do Pythona w druga."""

    def __init__(self) -> None:
        self._proces = _uruchom()
        self._zapis = threading.Lock()
        self._stan = threading.Lock()
        self._oczekujace: dict[int, dict] = {}
        self._nastepne_id = 1
        self._rejestr: dict[int, Proxy] = {}
        self._rejestr_lock = threading.Lock()
        self._zamkniety = False
        self._czytnik = threading.Thread(
            target=self._czytaj, name="proba-filtr-czytnik", daemon=True
        )
        self._czytnik.start()

    def nowy_id(self) -> int:
        with self._stan:
            ident = self._nastepne_id
            self._nastepne_id += 1
            return ident

    def zarejestruj_proxy(self, ident: int, proxy: Proxy) -> None:
        with self._rejestr_lock:
            self._rejestr[ident] = proxy

    def wyrejestruj_proxy(self, ident: int) -> None:
        with self._rejestr_lock:
            self._rejestr.pop(ident, None)

    def _wyslij(self, wiadomosc: dict) -> bool:
        tekst = json.dumps(wiadomosc, ensure_ascii=False, separators=(",", ":"))
        with self._zapis:
            stdin = self._proces.stdin
            if stdin is None:
                return False
            try:
                stdin.write(tekst + "\n")
                stdin.flush()
                return True
            except (BrokenPipeError, OSError, ValueError):
                return False

    def _czytaj(self) -> None:
        stdout = self._proces.stdout
        try:
            if stdout is not None:
                for linia in stdout:
                    linia = linia.strip()
                    if not linia:
                        continue
                    try:
                        wiadomosc = json.loads(linia)
                    except ValueError:
                        continue
                    typ = wiadomosc.get("typ")
                    if typ == "pytanie":
                        threading.Thread(
                            target=self._obsluz_pytanie,
                            args=(wiadomosc,),
                            daemon=True,
                        ).start()
                    elif typ in ("odpowiedz", "blad"):
                        self._przyjmij_odpowiedz(wiadomosc)
        finally:
            self._zamknij_oczekujace()

    def _przyjmij_odpowiedz(self, wiadomosc: dict) -> None:
        ident = wiadomosc.get("id")
        with self._stan:
            oczekiwanie = self._oczekujace.pop(ident, None)
        if oczekiwanie is None:
            return
        if wiadomosc.get("typ") == "blad":
            oczekiwanie["blad"] = (
                wiadomosc.get("rodzaj", "RuntimeError"),
                wiadomosc.get("tekst", "błąd"),
            )
        else:
            oczekiwanie["wynik"] = wiadomosc.get("wynik")
        oczekiwanie["zdarzenie"].set()

    def _zamknij_oczekujace(self) -> None:
        with self._stan:
            self._zamkniety = True
            oczekujace = list(self._oczekujace.values())
            self._oczekujace.clear()
        for oczekiwanie in oczekujace:
            if oczekiwanie["blad"] is None:
                oczekiwanie["blad"] = ("RuntimeError", "styk testowy filtra zakończony")
            oczekiwanie["zdarzenie"].set()

    def zadanie(self, op: str, **argumenty: object) -> object:
        with self._stan:
            if self._zamkniety:
                raise RuntimeError("styk testowy filtra zamknięty")
            ident = self._nastepne_id
            self._nastepne_id += 1
            oczekiwanie = {
                "zdarzenie": threading.Event(),
                "wynik": None,
                "blad": None,
            }
            self._oczekujace[ident] = oczekiwanie
        wiadomosc = {"typ": "zadanie", "id": ident, "op": op, **argumenty}
        if not self._wyslij(wiadomosc):
            with self._stan:
                self._oczekujace.pop(ident, None)
            raise RuntimeError("styk testowy filtra: brak zapisu")
        if not oczekiwanie["zdarzenie"].wait(timeout=120):
            with self._stan:
                self._oczekujace.pop(ident, None)
            raise RuntimeError(f"styk testowy filtra: brak odpowiedzi na {op}")
        if oczekiwanie["blad"] is not None:
            rodzaj, tekst = oczekiwanie["blad"]
            if rodzaj == "ValueError":
                raise ValueError(tekst)
            if rodzaj == "TypeError":
                raise TypeError(tekst)
            raise RuntimeError(tekst)
        return oczekiwanie["wynik"]

    def _obsluz_pytanie(self, wiadomosc: dict) -> None:
        ident = wiadomosc.get("id")
        try:
            wynik = self._wykonaj_pytanie(wiadomosc)
            odpowiedz = {"typ": "odpowiedz", "id": ident, "wynik": wynik}
        except BaseException as e:  # noqa: BLE001 - błąd wraca do Rust jako brak wyniku
            odpowiedz = {
                "typ": "odpowiedz",
                "id": ident,
                "blad": f"{type(e).__name__}: {e}",
            }
        self._wyslij(odpowiedz)

    def _wykonaj_pytanie(self, wiadomosc: dict) -> object:
        op = wiadomosc.get("op")
        if op == "zapytaj_przez_proxy":
            funkcja = globals().get("zapytaj_przez_proxy")
            if funkcja is None:
                return None
            wynik = funkcja(
                int(wiadomosc["port_proxy"]),
                wiadomosc["host"],
                int(wiadomosc["port"]),
                sciezka=wiadomosc.get("sciezka"),
            )
            return None if wynik is None else int(wynik)
        ident = int(wiadomosc["proxy_id"])
        with self._rejestr_lock:
            proxy = self._rejestr.get(ident)
        if proxy is None:
            return [] if op == "rozwiaz" else None
        if op == "rozwiaz":
            funkcja = proxy._rozwiaz
            if funkcja is None:
                return []
            return [str(adres) for adres in funkcja(wiadomosc["host"], int(wiadomosc["port"]))]
        if op == "podglad":
            funkcja = proxy._podglad
            if funkcja is None:
                return None
            wynik = funkcja()
            return None if wynik is None else int(wynik)
        if op == "log":
            funkcja = proxy._log
            if funkcja is not None:
                funkcja(wiadomosc.get("tekst", ""))
            return None
        return None

    def zamknij(self) -> None:
        if self._proces.poll() is None:
            try:
                self.zadanie("koniec")
            except Exception:
                pass
        with self._zapis:
            stdin = self._proces.stdin
            if stdin is not None:
                try:
                    stdin.close()
                except OSError:
                    pass
        try:
            self._proces.wait(timeout=5)
        except subprocess.TimeoutExpired:
            self._proces.terminate()
            try:
                self._proces.wait(timeout=2)
            except subprocess.TimeoutExpired:
                self._proces.kill()
        with self._stan:
            self._zamkniety = True
        stdout = self._proces.stdout
        if stdout is not None:
            try:
                stdout.close()
            except OSError:
                pass


_most_lock = threading.Lock()
_most_instancja: _Most | None = None


def _most() -> _Most:
    global _most_instancja
    if _most_instancja is None:
        with _most_lock:
            if _most_instancja is None:
                _most_instancja = _Most()
    return _most_instancja


def _zamknij() -> None:
    global _most_instancja
    most = _most_instancja
    _most_instancja = None
    if most is not None:
        most.zamknij()


atexit.register(_zamknij)


class Filtr:
    def __init__(self, porty_zakazane=None, wlasne=None, wyjatki=None) -> None:
        self.porty_zakazane = (
            None if porty_zakazane is None else frozenset(int(p) for p in porty_zakazane)
        )
        self.wlasne = set() if wlasne is None else {str(x) for x in wlasne}
        self.wyjatki = (
            frozenset()
            if wyjatki is None
            else frozenset((str(host), int(port)) for host, port in wyjatki)
        )

    def _dane(self) -> dict:
        return {
            "porty_zakazane": (
                None
                if self.porty_zakazane is None
                else sorted(int(p) for p in self.porty_zakazane)
            ),
            "wlasne": sorted(str(x) for x in self.wlasne),
            "wyjatki": sorted([str(host), int(port)] for host, port in self.wyjatki),
        }

    def powod(self, ip: str, port: int) -> str | None:
        return _most().zadanie(
            "powod", filtr=self._dane(), ip=str(ip), port=int(port)
        )


def _host_port(tekst: str, domyslny: int) -> tuple[str, int]:
    wynik = _most().zadanie("host_port", tekst=tekst, domyslny=int(domyslny))
    return (wynik[0], int(wynik[1]))


def edytor_panelu(metoda: str, sciezka: str) -> bool:
    return bool(
        _most().zadanie("edytor_panelu", metoda=metoda, sciezka=sciezka)
    )


def cele_samotestu(port_panelu: int = 9119) -> list[tuple[str, int, str]]:
    wynik = _most().zadanie("cele_samotestu", port_panelu=int(port_panelu))
    return [(host, int(port), opis) for host, port, opis in wynik]


def adresy_tego_komputera() -> set[str]:
    return set(_most().zadanie("adresy_tego_komputera"))


def zapytaj_przez_proxy(
    port_proxy: int,
    host: str,
    port: int,
    czas: float = 10.0,
    sciezka: str | None = None,
) -> int | None:
    return _most().zadanie(
        "zapytaj_przez_proxy",
        port_proxy=int(port_proxy),
        host=host,
        port=int(port),
        czas=float(czas),
        sciezka=sciezka,
    )


_ZAPYTAJ_ORYGINALNY = zapytaj_przez_proxy


def samotest(port_proxy: int, port_panelu: int = 9119) -> dict:
    uzyj_python = zapytaj_przez_proxy is not _ZAPYTAJ_ORYGINALNY
    return _most().zadanie(
        "samotest",
        port_proxy=int(port_proxy),
        port_panelu=int(port_panelu),
        uzyj_python=uzyj_python,
    )


class Statystyki:
    def __init__(self, proxy: Proxy) -> None:
        self._proxy = proxy

    def _slownik(self) -> dict:
        return _most().zadanie("proxy_statystyki", proxy_id=self._proxy._id)

    @property
    def przepuszczone(self) -> int:
        return int(self._slownik()["przepuszczone"])

    @property
    def zablokowane(self) -> int:
        return int(self._slownik()["zablokowane"])

    @property
    def ostatnie(self):
        return self._slownik()["ostatnie"]

    def blokada(self, cel: str, powod: str) -> None:
        _most().zadanie(
            "proxy_blokada", proxy_id=self._proxy._id, cel=cel, powod=powod
        )

    def slownik(self) -> dict:
        return self._slownik()


class Proxy:
    def __init__(
        self,
        filtr: Filtr | None = None,
        *,
        host: str = "127.0.0.1",
        port: int = 0,
        log=None,
        rozwiaz=None,
        panel: int | None = None,
        podglad=None,
    ) -> None:
        self.filtr = filtr
        self.host = host
        self.port = int(port)
        self.panel = None if panel is None else int(panel)
        self._rozwiaz = rozwiaz
        self._podglad = podglad
        self._log = log
        self._id = _most().nowy_id()
        self._zatrzymany = False
        self.statystyki = Statystyki(self)
        _most().zarejestruj_proxy(self._id, self)
        try:
            _most().zadanie(
                "proxy_nowy",
                proxy_id=self._id,
                filtr=None if filtr is None else filtr._dane(),
                host=host,
                port=int(port),
                panel=self.panel,
                ma_rozwiaz=rozwiaz is not None,
                ma_podglad=podglad is not None,
                ma_log=log is not None,
            )
        except BaseException:
            _most().wyrejestruj_proxy(self._id)
            raise

    def start(self) -> int:
        port = _most().zadanie("proxy_start", proxy_id=self._id)
        self.port = int(port)
        return self.port

    def zatrzymaj(self) -> None:
        if self._zatrzymany:
            return
        self._zatrzymany = True
        try:
            _most().zadanie("proxy_zatrzymaj", proxy_id=self._id)
        finally:
            _most().wyrejestruj_proxy(self._id)

    def __del__(self) -> None:
        try:
            if not getattr(self, "_zatrzymany", True) and globals().get("_most_instancja") is not None:
                self.zatrzymaj()
        except Exception:
            pass
