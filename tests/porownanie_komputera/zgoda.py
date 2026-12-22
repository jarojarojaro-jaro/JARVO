"""Cienki styk testów zgód Komputera z programem Rust (feature `proby`, tryb `proba-zgoda`).

Cała logika zgód i bramki jest w `rust/jarvo-komputer/src/{zgoda,bramka}.rs`; ten moduł tylko przekazuje
wywołania, dane wstrzyknięte w teście (czas, otoczenie, awaria zapisu) i odpowiedzi przez protokół JSON na
stdin/stdout procesu testowego.
"""
from __future__ import annotations

import atexit
import json
import os as _os
import subprocess
import threading
from pathlib import Path


class RozstrzygnietaProsba(ValueError):
    """Odmowy nie można zmienić w zgodę, a wykorzystanej zgody nie można już cofnąć."""


class NieaktualnaProsba(ValueError):
    """Przekroczony czas na pierwsze zatwierdzenie prośby."""


_ORYGINALNY_REPLACE = _os.replace


class _Os:
    replace = staticmethod(_os.replace)


os = _Os()


class _Zegar:
    @staticmethod
    def time():
        return None


time = _Zegar()


_ENV_KLUCZE = (
    "HERMES_KANBAN_DB",
    "HERMES_KANBAN_HOME",
    "HERMES_HOME",
    "HERMES_KANBAN_BOARD",
    "HERMES_KANBAN_TASK",
)


def _uruchom() -> subprocess.Popen[str]:
    binarka = Path(_os.environ["JARVO_KOMPUTER_PROBY"])
    return subprocess.Popen(
        [str(binarka), "proba-zgoda"],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=None,
        text=True,
        encoding="utf-8",
        bufsize=1,
    )


class _Most:
    """Jeden proces `proba-zgoda`: zadania i odpowiedzi w obie strony po jednej linii JSON."""

    def __init__(self) -> None:
        self._proces = _uruchom()
        self._zapis = threading.Lock()
        self._stan = threading.Lock()
        self._oczekujace: dict[int, dict] = {}
        self._nastepne_id = 1
        self._zamkniety = False
        self._czytnik = threading.Thread(
            target=self._czytaj, name="proba-zgoda-czytnik", daemon=True
        )
        self._czytnik.start()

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
                    if wiadomosc.get("typ") in ("odpowiedz", "blad"):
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
                oczekiwanie["blad"] = ("RuntimeError", "styk testowy zgody zakończony")
            oczekiwanie["zdarzenie"].set()

    def zadanie(self, op: str, **argumenty: object) -> object:
        with self._stan:
            if self._zamkniety:
                raise RuntimeError("styk testowy zgody zamknięty")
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
            raise RuntimeError("styk testowy zgody: brak zapisu")
        if not oczekiwanie["zdarzenie"].wait(timeout=120):
            with self._stan:
                self._oczekujace.pop(ident, None)
            raise RuntimeError(f"styk testowy zgody: brak odpowiedzi na {op}")
        if oczekiwanie["blad"] is not None:
            rodzaj, tekst = oczekiwanie["blad"]
            if rodzaj == "RozstrzygnietaProsba":
                raise RozstrzygnietaProsba(tekst)
            if rodzaj == "NieaktualnaProsba":
                raise NieaktualnaProsba(tekst)
            if rodzaj == "ValueError":
                raise ValueError(tekst)
            if rodzaj == "TypeError":
                raise TypeError(tekst)
            if rodzaj == "OSError":
                raise OSError(tekst)
            raise RuntimeError(tekst)
        return oczekiwanie["wynik"]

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


def _sciezka(wartosc) -> str | None:
    return None if wartosc is None else str(wartosc)


def _czas_z_testu():
    funkcja = time.time
    if not callable(funkcja):
        return None
    try:
        wartosc = funkcja()
    except Exception:
        return None
    if isinstance(wartosc, bool) or not isinstance(wartosc, (int, float)):
        return None
    return wartosc


def _wybierz_czas(teraz):
    if teraz is not None:
        return teraz
    return _czas_z_testu()


def _awaria_zapisu_z_testu() -> bool:
    return os.replace is not _ORYGINALNY_REPLACE


def _env() -> dict[str, str]:
    return {
        klucz: _os.environ[klucz]
        for klucz in _ENV_KLUCZE
        if klucz in _os.environ
    }


def zgoda_z_tresci(body: str | None) -> frozenset[str]:
    return frozenset(_most().zadanie("zgoda_z_tresci", body=body))


def prosba_platnosci(tekst: str | None) -> dict | None:
    return _most().zadanie("prosba_platnosci", tekst=tekst)


def niezgodna_platnosc(kwota: str, etykieta: str) -> bool:
    return bool(
        _most().zadanie("niezgodna_platnosc", kwota=kwota, etykieta=etykieta)
    )


def zapisz_zgode_platnosci(
    dane,
    kwota,
    odbiorca,
    *,
    zrodlo,
    teraz=None,
    prosba_at=None,
    adresat="",
    odmowa=False,
):
    return _most().zadanie(
        "zapisz_zgode_platnosci",
        dane=_sciezka(dane),
        kwota=kwota,
        odbiorca=odbiorca,
        zrodlo=zrodlo,
        teraz=_wybierz_czas(teraz),
        prosba_at=prosba_at,
        adresat=adresat,
        odmowa=bool(odmowa),
        awaria_zapisu=_awaria_zapisu_z_testu(),
    )


def zgoda_platnosci(dane, strona=None, *, teraz=None):
    return _most().zadanie(
        "zgoda_platnosci",
        dane=_sciezka(dane),
        strona=strona,
        teraz=_wybierz_czas(teraz),
    )


def zuzyj_zgode_platnosci(dane, ident, *, strona=None, kto="", teraz=None) -> bool:
    return bool(
        _most().zadanie(
            "zuzyj_zgode_platnosci",
            dane=_sciezka(dane),
            ident=ident,
            strona=strona,
            kto=kto,
            teraz=_wybierz_czas(teraz),
        )
    )


def zgoda_ze_zrodla(dane, zrodlo):
    return _most().zadanie(
        "zgoda_ze_zrodla",
        dane=_sciezka(dane),
        zrodlo=zrodlo,
    )


def blokada_sejfu(dane, adres) -> bool:
    return bool(
        _most().zadanie(
            "blokada_sejfu",
            dane=_sciezka(dane),
            adres=adres,
            teraz=_czas_z_testu(),
        )
    )


def zgody_do_przekazania(dane):
    return _most().zadanie(
        "zgody_do_przekazania",
        dane=_sciezka(dane),
        teraz=_czas_z_testu(),
    )


def sciezka_kanbana(dane, tablica=None) -> Path | None:
    wynik = _most().zadanie(
        "sciezka_kanbana",
        dane=_sciezka(dane),
        tablica=tablica,
    )
    return None if wynik is None else Path(wynik)


def tresc_karty(task_id, baza=None):
    return _most().zadanie(
        "tresc_karty",
        task_id=task_id,
        baza=_sciezka(baza),
        env=_env(),
    )


def polecenie_rozmowy(dane, rozmowa):
    return _most().zadanie("polecenie_rozmowy", dane=str(dane), rozmowa=rozmowa)


def powiadomienie_karty() -> bytes:
    return bytes(_most().zadanie("powiadomienie_karty", env=_env()))


_STALE_CACHE: dict[str, object] | None = None


def _stale() -> dict[str, object]:
    global _STALE_CACHE
    if _STALE_CACHE is None:
        _STALE_CACHE = _most().zadanie("stale")
    return _STALE_CACHE


def __getattr__(name: str) -> object:
    if name == "POSREDNICY":
        return tuple(_stale()[name])
    if name in ("WAZNOSC_PLATNOSCI_S", "DOKONCZENIE_PLATNOSCI_S", "PLIK_PLATNOSCI"):
        wartosc = _stale()[name]
        if name == "PLIK_PLATNOSCI":
            wartosc = Path(wartosc)
        else:
            wartosc = float(wartosc)
        globals()[name] = wartosc
        return wartosc
    raise AttributeError(f"module {__name__!r} has no attribute {name!r}")
