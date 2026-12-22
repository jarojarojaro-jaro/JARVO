"""Cienki styk testów bramki i redakcji Komputera z programem Rust (feature `proby`, tryb `proba-bramka`).

Cała logika bramki i sterownika jest w `rust/jarvo-komputer/src/{bramka.rs,sterownik/*}`; ten moduł tylko przekazuje
wywołania, dane wstrzyknięte w teście (odpowiedzi CDP, okna, maski, wywołanie `wykonaj`) i odpowiedzi przez protokół
JSON na stdin/stdout procesu testowego.
"""
from __future__ import annotations

import atexit
import base64
import json
import os
import subprocess
import threading
from pathlib import Path


def _uruchom() -> subprocess.Popen[str]:
    binarka = Path(os.environ["JARVO_KOMPUTER_PROBY"])
    return subprocess.Popen(
        [str(binarka), "proba-bramka"],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=None,
        text=True,
        encoding="utf-8",
        bufsize=1,
    )


class _Most:
    """Jeden proces `proba-bramka`: zadania i odpowiedzi w obie strony po jednej linii JSON."""

    def __init__(self) -> None:
        self._proces = _uruchom()
        self._zapis = threading.Lock()
        self._stan = threading.Lock()
        self._oczekujace: dict[int, dict] = {}
        self._nastepne_id = 1
        self._zamkniety = False
        self._callback_lock = threading.Lock()
        self._callbacki: dict[int, object] = {}
        self._nastepny_token = 1
        self._czytnik = threading.Thread(
            target=self._czytaj, name="proba-bramka-czytnik", daemon=True
        )
        self._czytnik.start()

    def zarejestruj_callback(self, funkcja) -> int:
        with self._callback_lock:
            token = self._nastepny_token
            self._nastepny_token += 1
            self._callbacki[token] = funkcja
            return token

    def wyrejestruj_callback(self, token: int) -> None:
        with self._callback_lock:
            self._callbacki.pop(token, None)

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

    def _obsluz_pytanie(self, wiadomosc: dict) -> None:
        ident = wiadomosc.get("id")
        try:
            wynik = self._wykonaj_pytanie(wiadomosc)
            odpowiedz = {"typ": "odpowiedz", "id": ident, "wynik": wynik}
        except BaseException:  # noqa: BLE001 - błąd wraca do Rust jako brak wyniku
            odpowiedz = {
                "typ": "odpowiedz",
                "id": ident,
                "blad": "blad wykonaj",
            }
        self._wyslij(odpowiedz)

    def _wykonaj_pytanie(self, wiadomosc: dict) -> object:
        if wiadomosc.get("op") != "wykonaj":
            return None
        token = wiadomosc.get("token")
        with self._callback_lock:
            funkcja = self._callbacki.get(token)
        if funkcja is None:
            return None
        return funkcja(wiadomosc.get("nazwa", ""), wiadomosc.get("args"))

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
                oczekiwanie["blad"] = ("RuntimeError", "styk testowy bramki zakończony")
            oczekiwanie["zdarzenie"].set()

    def zadanie(self, op: str, **argumenty: object) -> object:
        with self._stan:
            if self._zamkniety:
                raise RuntimeError("styk testowy bramki zamknięty")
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
            raise RuntimeError("styk testowy bramki: brak zapisu")
        if not oczekiwanie["zdarzenie"].wait(timeout=120):
            with self._stan:
                self._oczekujace.pop(ident, None)
            raise RuntimeError(f"styk testowy bramki: brak odpowiedzi na {op}")
        if oczekiwanie["blad"] is not None:
            rodzaj, tekst = oczekiwanie["blad"]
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


_STALE: dict | None = None
_STALE_KLUCZE = frozenset({
    "WERSJA_STEROWNIKA",
    "KOD_ODMOWY",
    "KOD_BRAK_KOMPUTERA",
    "UKRYTA_KARTA",
    "UKRYTE_HASLO",
    "KOLOR_MASKI_HASLA",
    "KROKI_PACZKI",
    "POWOD_ZRZUTU_HASLA",
})


def _stale() -> dict:
    global _STALE
    if _STALE is None:
        _STALE = _most().zadanie("stale")
    return _STALE


def __getattr__(name: str) -> object:
    if name in _STALE_KLUCZE:
        wartosc = _stale()[name]
        if name == "KOLOR_MASKI_HASLA":
            wartosc = tuple(int(x) for x in wartosc)
        elif name == "KROKI_PACZKI":
            wartosc = frozenset(wartosc)
        globals()[name] = wartosc
        return wartosc
    raise AttributeError(f"module {__name__!r} has no attribute {name!r}")


def uruchom(*args: str, root: str | Path | None = None) -> subprocess.CompletedProcess:
    wynik = _most().zadanie(
        "uruchom",
        args=[str(a) for a in args],
        root=None if root is None else str(root),
    )
    return subprocess.CompletedProcess(
        list(args),
        int(wynik["returncode"]),
        wynik.get("stdout", ""),
        wynik.get("stderr", ""),
    )


def bez_numeru_karty(tekst: str) -> str:
    return str(_most().zadanie("bez_numeru_karty", tekst=tekst))


def zamaz_prostokaty_png(dane: bytes, prostokaty) -> bytes | None:
    wynik = _most().zadanie(
        "zamaz_prostokaty_png",
        dane=base64.b64encode(dane).decode("ascii"),
        prostokaty=[[int(x) for x in pr] for pr in prostokaty],
    )
    return None if wynik is None else base64.b64decode(wynik)


def _blad(kod: str, tekst: str, **sc: object) -> dict:
    return _most().zadanie("blad", kod=kod, tekst=tekst, sc=sc)


class CDP:
    """Dane podstawionej przeglądarki CDP w teście: odpowiedzi metod i pid."""

    def __init__(self, odpowiedzi: dict | None = None, pid: int | None = None) -> None:
        self.odpowiedzi = dict(odpowiedzi or {})
        self.pid = pid


class Okno:
    """Karta przeglądarki przekazywana do sterownika w Rust."""

    def __init__(self, nr: int, target_id: str, sesja: str) -> None:
        self.nr = int(nr)
        self.target_id = str(target_id)
        self.sesja = str(sesja)
        self.tytul = ""
        self.url = ""
        self.dialog = None
        self.gmail_3ds = None
        self.wybor_pliku = None
        self.wybor_wlasciciela = None
        self.fokus_oceniony = None
        self.pasek = None
        self.ramki = {}
        self.skala = 1.0
        self.rozmiar = None
        self.zmierzone = False
        self.swiaty = {}
        self.stan = None
        self.przed = {}
        self.gotowe = False
        self.wlasciciel = None
        self.byly = None
        self.zwolniona = 0.0
        self.okno_przegl = None
        self.mysz = None
        self.siec = {}
        self.niewczytane = set()

    def _dane(self) -> dict:
        return {
            "nr": self.nr,
            "target_id": self.target_id,
            "sesja": self.sesja,
            "tytul": self.tytul,
            "url": self.url,
            "dialog": self.dialog,
            "gmail_3ds": self.gmail_3ds,
            "wybor_pliku": self.wybor_pliku,
            "wybor_wlasciciela": self.wybor_wlasciciela,
            "pasek": self.pasek,
            "skala": self.skala,
            "rozmiar": None
            if self.rozmiar is None
            else [float(self.rozmiar[0]), float(self.rozmiar[1])],
            "zmierzone": self.zmierzone,
            "stan": self.stan,
            "przed": self.przed,
            "gotowe": self.gotowe,
            "wlasciciel": self.wlasciciel,
            "byly": self.byly,
            "zwolniona": self.zwolniona,
            "okno_przegl": self.okno_przegl,
            "mysz": self.mysz,
            "siec": self.siec,
            "niewczytane": [],
        }


class Sterownik:
    """Sterownik testowy: trzyma dane wstrzyknięte w teście i przekazuje wywołania do Rusta."""

    def __new__(cls, *args, **kwargs):
        obj = super().__new__(cls)
        obj._wpisane_hasla = set()
        obj._wpisane_karty = set()
        obj._aktywne = None
        obj._pobrania_start = 0
        obj._okna = []
        obj._migawki = {}
        obj._lock = None
        obj.b = None
        return obj

    def __init__(self) -> None:
        pass

    def _spec(self) -> dict:
        cdp = dict(self.b.odpowiedzi) if isinstance(self.b, CDP) else {}
        return {
            "hasla": list(self._wpisane_hasla or ()),
            "karty": list(self._wpisane_karty or ()),
            "aktywne": None if self._aktywne is None else int(self._aktywne),
            "pobrania_start": int(self._pobrania_start or 0),
            "okna": [o._dane() for o in self._okna if isinstance(o, Okno)],
            "cdp": cdp,
        }

    def _bez_hasla(self, tekst: str) -> str:
        return str(_most().zadanie("bez_hasla", spec=self._spec(), tekst=tekst))

    def _bez_karty(self, wartosc: str) -> str:
        return str(_most().zadanie("bez_karty", spec=self._spec(), wartosc=wartosc))

    def _element_paska(self, okno: Okno) -> dict:
        return _most().zadanie("element_paska", spec=self._spec(), okno=okno._dane())

    def _elementy(self, okno: Okno, zasloniete: bool = True):
        wynik = _most().zadanie(
            "elementy",
            spec=self._spec(),
            okno=okno._dane(),
            zasloniete=bool(zasloniete),
        )
        return (wynik.get("elementy", []), {}, wynik.get("info", {}))

    def _paragon(self, okno: Okno, tekst: str):
        wynik = _most().zadanie(
            "paragon", spec=self._spec(), okno=okno._dane(), tekst=tekst
        )
        return (wynik[0], wynik[1])

    def wywolaj(self, nazwa, args, konfig, wykonaj=None, wl=None):
        most = _most()
        token = most.zarejestruj_callback(wykonaj) if wykonaj is not None else None
        try:
            return most.zadanie(
                "wywolaj",
                spec=self._spec(),
                nazwa=nazwa,
                args=args,
                konfig=konfig,
                wl=wl,
                wykonaj_id=token,
            )
        finally:
            if token is not None:
                most.wyrejestruj_callback(token)
