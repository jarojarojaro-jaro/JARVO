"""Cienki styk testow starego wejscia Komputera z programem Rust (feature `proby`, tryb `proba-wejscie`).

Caly stan (ekran, dziennik, sesja MCP, kontekst migawek, AT-SPI, X11) jest w Ruszczu
(`rust/jarvo-komputer/src/{wejscie,proby/wejscie}/`); ten modul tylko przekazuje wywolania, dane wstrzykniete
w tescie i atrapy testowe (sterownik, AT-SPI, GLib, X11) przez protokol JSON na stdin/stdout procesu testowego.
"""
from __future__ import annotations

import atexit
import base64
import json
import os
import re
import signal
import socket
import subprocess
import sys
import threading
import time
from typing import Any

STAN = os.path.expanduser("~/.jarvo")
DZIENNIK = os.path.join(STAN, "dziennik.jsonl")
PAUZA = os.path.join(STAN, "pauza")
METODY = {"initialize", "notifications/initialized", "notifications/cancelled", "ping", "tools/list",
          "tools/call"}
MAKS_ZADANIE = 1 << 20
LIMIT_DZIALAN = 120
MAKS_DZIENNIK = 2 << 20
ROLE_PRZYCISKOW = {"push button", "button"}
PISANIE = {"type_text", "set_value", "press_key", "hotkey"}
MAKS_FORMULARZ = 3000
MAKS_DZIECI = 500
MAKS_PRZODKOWIE = 200
ROLE_DOKUMENTU = {"document web", "document frame"}
STANY_POLA = {"editable", "multi-line", "single-line"}
ZAJETE_S = 120
KOLEJKA_S = 30
MAKS_KOLEJKA = 16
MAKS_STRACONYCH = 64
MAKS_POWOD = 300
PROBY_TRAFIENIA = 3
PAUZA_TRAFIENIA = 0.12
WEWNETRZNE = "jarvo-wejscie:"
CZAS_MIGAWKI = 30
GRUPA = "notifications/jarvo/grupa"
WZOR_GRUPY = re.compile(r"^[A-Za-z0-9_-]{16,64}$")
WZOR_KARTY = re.compile(r"^[A-Za-z0-9_-]{1,64}$")

BLAD = object()
_NIEUSTAWIONE = object()


def _uruchom() -> subprocess.Popen[str]:
    binarka = os.environ["JARVO_KOMPUTER_PROBY"]
    return subprocess.Popen(
        [binarka, "proba-wejscie"],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=None,
        text=True,
        encoding="utf-8",
        bufsize=1,
    )


class _Most:
    """Jeden proces `proba-wejscie`: zadania w jedna strone, pytania Rust do Pythona w druga."""

    def __init__(self) -> None:
        self._proces = _uruchom()
        self._zapis = threading.Lock()
        self._stan = threading.Lock()
        self._oczekujace: dict[int, dict] = {}
        self._nastepne_id = 1
        self._zamkniety = False
        self._czytnik = threading.Thread(
            target=self._czytaj, name="proba-wejscie-czytnik", daemon=True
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
                wiadomosc.get("tekst", "blad"),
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
                oczekiwanie["blad"] = ("RuntimeError", "styk testowy wejscia zakonczony")
            oczekiwanie["zdarzenie"].set()

    def zadanie(self, op: str, timeout: float = 120.0, **argumenty: object) -> object:
        with self._stan:
            if self._zamkniety:
                raise RuntimeError("styk testowy wejscia zamkniety")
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
            raise RuntimeError("styk testowy wejscia: brak zapisu")
        if not oczekiwanie["zdarzenie"].wait(timeout=timeout):
            with self._stan:
                self._oczekujace.pop(ident, None)
            raise RuntimeError(f"styk testowy wejscia: brak odpowiedzi na {op}")
        if oczekiwanie["blad"] is not None:
            rodzaj, tekst = oczekiwanie["blad"]
            if rodzaj == "ValueError":
                raise ValueError(tekst)
            if rodzaj == "TypeError":
                raise TypeError(tekst)
            if rodzaj == "KeyError":
                raise KeyError(tekst)
            if rodzaj == "OSError":
                raise OSError(tekst)
            raise RuntimeError(tekst)
        return oczekiwanie["wynik"]

    def _obsluz_pytanie(self, wiadomosc: dict) -> None:
        ident = wiadomosc.get("id")
        try:
            wynik = self._wykonaj_pytanie(wiadomosc)
            odpowiedz = {"typ": "odpowiedz", "id": ident, "wynik": wynik}
        except BaseException as e:  # noqa: BLE001 - blad wraca do Rust jako brak wyniku
            odpowiedz = {
                "typ": "blad",
                "id": ident,
                "rodzaj": "RuntimeError",
                "tekst": f"{type(e).__name__}: {e}",
            }
        self._wyslij(odpowiedz)

    def _wykonaj_pytanie(self, wiadomosc: dict) -> object:
        op = wiadomosc.get("op")
        if op == "acc_rola":
            return _obiekt(wiadomosc["obj"]).get_role_name()
        if op == "acc_nazwa":
            return _obiekt(wiadomosc["obj"]).get_name()
        if op == "acc_rodzic":
            rodzic = _obiekt(wiadomosc["obj"]).get_parent()
            return None if rodzic is None else _token_obiektu(rodzic)
        if op == "acc_dzieci_count":
            return int(_obiekt(wiadomosc["obj"]).get_child_count())
        if op == "acc_dziecko":
            dziecko = _obiekt(wiadomosc["obj"]).get_child_at_index(int(wiadomosc["i"]))
            return None if dziecko is None else _token_obiektu(dziecko)
        if op == "acc_stany":
            try:
                return [getattr(s, "value_nick", None) for s in _obiekt(wiadomosc["obj"]).get_state_set().get_states()]
            except Exception:  # noqa: BLE001 - brak stanow to brak klucza w opisie
                return None
        if op == "acc_stan":
            d = _dostepnosc_obj(wiadomosc["d_id"])
            wartosc = getattr(d.Atspi.StateType, str(wiadomosc["stan"]))
            return bool(_obiekt(wiadomosc["obj"]).get_state_set().contains(wartosc))
        if op == "acc_atrybuty":
            try:
                return dict(_obiekt(wiadomosc["obj"]).get_attributes() or {})
            except Exception:  # noqa: BLE001 - atrybuty opcjonalne
                return None
        if op == "acc_pid":
            return int(_obiekt(wiadomosc["obj"]).get_process_id())
        if op == "acc_ramka":
            d = _dostepnosc_obj(wiadomosc["d_id"])
            r = _obiekt(wiadomosc["obj"]).get_extents(d.Atspi.CoordType.SCREEN)
            return [r.x, r.y, r.width, r.height]
        if op == "acc_w_punkcie":
            d = _dostepnosc_obj(wiadomosc["d_id"])
            nast = _obiekt(wiadomosc["obj"]).get_accessible_at_point(
                int(wiadomosc["x"]), int(wiadomosc["y"]), d.Atspi.CoordType.SCREEN
            )
            return None if nast is None else _token_obiektu(nast)
        if op == "acc_aplikacja":
            app = _obiekt(wiadomosc["obj"]).get_application()
            return None if app is None else _token_obiektu(app)
        if op == "acc_wyczysc":
            _obiekt(wiadomosc["obj"]).clear_cache()
            return None
        if op == "atspi_desktop":
            d = _dostepnosc_obj(wiadomosc["d_id"])
            pulpit = d.Atspi.get_desktop(0)
            return None if pulpit is None else _token_obiektu(pulpit)
        if op == "atspi_collection":
            d = _dostepnosc_obj(wiadomosc["d_id"])
            forma = _obiekt(wiadomosc["obj"])
            try:
                Atspi = d.Atspi
                regula = Atspi.MatchRule.new(
                    Atspi.StateSet.new([]), Atspi.CollectionMatchType.ALL, {},
                    Atspi.CollectionMatchType.ALL, [Atspi.Role.PUSH_BUTTON],
                    Atspi.CollectionMatchType.ANY, [], Atspi.CollectionMatchType.ALL, False,
                )
                znalezione = forma.get_matches(
                    regula, Atspi.CollectionSortOrder.CANONICAL, 0, True
                )
            except Exception:  # noqa: BLE001 - brak Collection: przeglad drzewa w Rust
                return None
            if znalezione is None:
                return None
            return [_token_obiektu(e) for e in znalezione]
        if op == "glib_idle_add":
            d = _dostepnosc_obj(wiadomosc["d_id"])
            fn_token = wiadomosc.get("fn")
            fn = None if fn_token is None else _obiekt(fn_token)
            wynik: dict[str, object] = {}
            wywolane = {"tak": False}

            def zadanie() -> bool:
                wywolane["tak"] = True
                if fn is None:
                    return False
                try:
                    wynik["w"] = fn()
                except Exception as e:  # noqa: BLE001 - blad funkcji wraca do Rust
                    wynik["blad"] = f"{type(e).__name__}: {e}"
                return False

            d.GLib.idle_add(zadanie, priority=d.GLib.PRIORITY_HIGH)
            odp: dict[str, object] = {"wywolane": bool(wywolane["tak"])}
            if "blad" in wynik:
                odp["blad"] = wynik["blad"]
            if "w" in wynik:
                odp["wynik"] = wynik["w"]
            return odp
        if op == "dostepnosc_dziala":
            return bool(getattr(_dostepnosc_obj(wiadomosc["d_id"]), "dziala", False))
        if op == "ekran_atrybut":
            return getattr(_obiekt(wiadomosc["ekran"]), str(wiadomosc["nazwa"]), None)
        if op == "ekran_dostepnosc_dziala":
            ekran = _obiekt(wiadomosc["ekran"])
            return bool(getattr(ekran.dostepnosc, "dziala", False))
        if op == "ekran_dostepnosc_fokus":
            ekran = _obiekt(wiadomosc["ekran"])
            return ekran.dostepnosc.fokus(wiadomosc.get("pid"))
        if op == "ekran_dostepnosc_w_punkcie":
            ekran = _obiekt(wiadomosc["ekran"])
            return ekran.dostepnosc.w_punkcie(
                int(wiadomosc["pid"]), float(wiadomosc["x"]), float(wiadomosc["y"]),
                tuple(wiadomosc.get("ramka") or ()), str(wiadomosc.get("tytul") or ""),
                formularz=bool(wiadomosc.get("formularz", False)),
            )
        if op == "ekran_x11":
            ekran = _obiekt(wiadomosc["ekran"])
            x11 = getattr(ekran, "x11", None)
            if x11 is None:
                return None
            metoda = wiadomosc.get("metoda")
            args = wiadomosc.get("args") or []
            if metoda == "ekran":
                return x11.ekran()
            if metoda == "geometria":
                return x11.geometria(int(args[0]))
            if metoda == "na_wierzchu":
                return x11.na_wierzchu(float(args[0]), float(args[1]), int(args[2]))
            return None
        if op == "ctx_metoda":
            ctx = _kontekst_obj(wiadomosc["ctx_id"])
            funkcja = ctx.__dict__.get(str(wiadomosc.get("metoda")))
            if not callable(funkcja):
                return {"nadpisane": False}
            try:
                return {"nadpisane": True, "wynik": funkcja(*(wiadomosc.get("args") or []))}
            except Exception as e:  # noqa: BLE001 - blad wraca do Rust
                return {"nadpisane": True, "blad": f"{type(e).__name__}: {e}"}
        if op == "time_sleep":
            time.sleep(float(wiadomosc.get("sekundy", 0.0)))
            return None
        if op == "sesja_do_sterownika":
            _sesja_obj(wiadomosc["sesja_id"]).do_sterownika(wiadomosc.get("msg"))
            return None
        if op == "sesja_do_agenta":
            _sesja_obj(wiadomosc["sesja_id"]).do_agenta(wiadomosc.get("msg"))
            return None
        raise RuntimeError(f"nieznane pytanie proby: {op}")

    def zamknij(self) -> None:
        if self._proces.poll() is None:
            try:
                self.zadanie("koniec", timeout=5.0)
            except Exception:  # noqa: BLE001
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


# --- rejestry obiektow i stale z Rusta


_obiekty_lock = threading.Lock()
_obiekty: dict[int, object] = {}
_tokeny: dict[int, int] = {}
_nastepny_token = 1


def _token_obiektu(obj: object) -> int | None:
    global _nastepny_token
    if obj is None:
        return None
    with _obiekty_lock:
        ident = id(obj)
        if ident in _tokeny:
            return _tokeny[ident]
        token = _nastepny_token
        _nastepny_token += 1
        _obiekty[token] = obj
        _tokeny[ident] = token
        return token


def _obiekt(token: object) -> object:
    with _obiekty_lock:
        return _obiekty[int(token)]


_dostepnosci_lock = threading.Lock()
_dostepnosci: dict[int, object] = {}
_sesje_lock = threading.Lock()
_sesje: dict[int, object] = {}
_konteksty_lock = threading.Lock()
_konteksty: dict[int, object] = {}


def _zarejestruj_dostepnosc(ident: int, obj: object) -> None:
    with _dostepnosci_lock:
        _dostepnosci[ident] = obj


def _dostepnosc_obj(ident: object) -> object:
    with _dostepnosci_lock:
        return _dostepnosci[int(ident)]


def _zarejestruj_sesje(ident: int, obj: object) -> None:
    with _sesje_lock:
        _sesje[ident] = obj


def _wyrejestruj_sesje(ident: int) -> None:
    with _sesje_lock:
        _sesje.pop(ident, None)


def _sesja_obj(ident: object) -> object:
    with _sesje_lock:
        return _sesje[int(ident)]


def _zarejestruj_kontekst(ident: int, obj: object) -> None:
    with _konteksty_lock:
        _konteksty[ident] = obj


def _kontekst_obj(ident: object) -> object:
    with _konteksty_lock:
        return _konteksty[int(ident)]


_stale_lock = threading.Lock()
_stale_cache: dict | None = None
_nieznany_cache: dict | None = None


def _stale() -> dict:
    global _stale_cache
    if _stale_cache is None:
        with _stale_lock:
            if _stale_cache is None:
                _stale_cache = _most().zadanie("stale")
    return _stale_cache


def _nieznany() -> dict:
    global _nieznany_cache
    if _nieznany_cache is None:
        _nieznany_cache = _stale()["NIEZNANY"]
    return _nieznany_cache


def _z_nieznany(wynik: object) -> object:
    if isinstance(wynik, dict) and wynik.get("__proba__") == "nieznany":
        return _nieznany()
    return wynik


def _z_blad(wynik: object) -> object:
    if isinstance(wynik, dict) and wynik.get("__proba__") == "blad":
        return BLAD
    return wynik


def _stale_biezace() -> dict:
    return {
        "limit_dzialan": int(LIMIT_DZIALAN),
        "zajete_s": float(ZAJETE_S),
        "czas_migawki": float(CZAS_MIGAWKI),
    }


def _klucz_json(klucz: object) -> object:
    if isinstance(klucz, int) and not isinstance(klucz, bool):
        return int(klucz)
    if isinstance(klucz, (tuple, list)) and len(klucz) >= 4 and klucz[0] == "grupa":
        return {"grupa": klucz[1], "karta": klucz[2], "rozmowa": klucz[3]}
    return klucz


# --- werdykty i zasady


class Werdykt:
    def __init__(self, decyzja: str, kod: str = "", powod: str = "", cel: str = "", dane=None) -> None:
        wynik = _most().zadanie(
            "werdykt",
            decyzja=str(decyzja),
            kod=str(kod),
            powod=str(powod),
            cel=str(cel),
            dane=dane,
        )
        self._przyjmij(wynik)

    def _przyjmij(self, wynik: dict) -> None:
        self.decyzja = str(wynik["decyzja"])
        self.kod = str(wynik["kod"])
        self.powod = str(wynik["powod"])
        self.cel = str(wynik["cel"])
        self.dane = wynik["dane"]
        self.wolno = bool(wynik["wolno"])

    @classmethod
    def _z_odpowiedzi(cls, wynik: dict) -> "Werdykt":
        obiekt = cls.__new__(cls)
        obiekt._przyjmij(wynik)
        return obiekt

    def _dane(self) -> dict:
        return {
            "decyzja": self.decyzja,
            "kod": self.kod,
            "powod": self.powod,
            "cel": self.cel,
            "dane": self.dane,
        }


def _ocen(nazwa: str, args: object, ctx: object) -> Werdykt:
    ctx_id = getattr(ctx, "_id", None)
    if ctx_id is None:
        raise TypeError("ctx musi byc KontekstemSesji proby")
    wynik = _most().zadanie(
        "zasady_ocen",
        ctx_id=int(ctx_id),
        nazwa=str(nazwa),
        args=args if isinstance(args, dict) else {},
    )
    return Werdykt._z_odpowiedzi(wynik["werdykt"])


def _wynik_odmowy(w: object) -> dict:
    dane = w._dane() if hasattr(w, "_dane") else w
    return _most().zadanie("wynik_odmowy", werdykt=dane)


class _ModulZasad:
    def __getattr__(self, nazwa: str) -> object:
        if nazwa == "Werdykt":
            return Werdykt
        if nazwa == "ocen":
            return _ocen
        if nazwa == "wynik_odmowy":
            return _wynik_odmowy
        if nazwa == "NIEZNANY":
            return _nieznany()
        stale = _stale()
        if nazwa in stale:
            wartosc = stale[nazwa]
            if nazwa in ("DOSTEPNE", "DZIALANIA", "ODCZYT", "WIDOK", "EKRAN_SESJI"):
                return frozenset(wartosc)
            return wartosc
        raise AttributeError(nazwa)


zasady = _ModulZasad()


class _X11:
    @staticmethod
    def _ma_display() -> bool:
        return bool(os.environ.get("DISPLAY"))

    def ekran(self) -> object:
        if not self._ma_display():
            return None
        return _most().zadanie("okna_x11_ekran")

    def geometria(self, okno: object) -> object:
        if not self._ma_display():
            return None
        return _most().zadanie("okna_x11_geometria", okno=int(okno))

    def na_wierzchu(self, px: float, py: float, okno: object) -> object:
        if not self._ma_display():
            return None
        return _most().zadanie(
            "okna_x11_na_wierzchu", x=float(px), y=float(py), okno=int(okno)
        )


class _ModulOkna:
    X11 = _X11
    MAPA_WIDOCZNE = 2


okna = _ModulOkna()


# --- dziennik


class Dziennik:
    def __init__(self) -> None:
        self._id = int(_most().zadanie("dziennik_nowy", sciezka=str(DZIENNIK)))

    def zapisz(self, wpis: dict) -> None:
        _most().zadanie("dziennik_zapisz", dziennik_id=self._id, wpis=wpis)

    @property
    def ostatnie(self) -> list:
        return list(_most().zadanie("dziennik_ostatnie", dziennik_id=self._id))


# --- ekran


class Ekran:
    def __new__(cls, *args, **kwargs):
        obj = super().__new__(cls)
        obj._id = None
        obj._pauza_override = _NIEUSTAWIONE
        obj.dostepnosc = None
        obj.x11 = None
        return obj

    def __init__(self, dostepnosc: object) -> None:
        self.dostepnosc = dostepnosc
        self.x11 = _X11()
        self._id = int(
            _most().zadanie(
                "ekran_nowy",
                plik_pauzy=str(PAUZA),
                zajete_s=float(ZAJETE_S),
                limit_dzialan=int(LIMIT_DZIALAN),
                czytaj_pauze=True,
            )
        )

    def _stan_sesji(self) -> None:
        czytaj = self._pauza_override is _NIEUSTAWIONE
        self._id = int(
            _most().zadanie(
                "ekran_nowy",
                plik_pauzy=str(PAUZA),
                zajete_s=float(ZAJETE_S),
                limit_dzialan=int(LIMIT_DZIALAN),
                czytaj_pauze=czytaj,
            )
        )

    @property
    def pauza(self) -> dict | None:
        if self._pauza_override is not _NIEUSTAWIONE:
            return self._pauza_override
        if self._id is None:
            return None
        return _most().zadanie("ekran_pauza", ekran_id=self._id)

    @pauza.setter
    def pauza(self, wartosc: object) -> None:
        self._pauza_override = wartosc

    @property
    def wstrzymane(self) -> bool:
        if self._pauza_override is not _NIEUSTAWIONE:
            return self._pauza_override is not None
        if self._id is None:
            return False
        return bool(_most().zadanie("ekran_wstrzymane", ekran_id=self._id))

    @property
    def powod_pauzy(self) -> str:
        if self._pauza_override is not _NIEUSTAWIONE:
            p = self._pauza_override
            if not p:
                return ""
            if p.get("kto") == "flota":
                return "Jarvo czeka na właściciela: " + (p.get("powod") or "bez opisu")
            return "właściciel zatrzymał Komputer" + (f": {p['powod']}" if p.get("powod") else "")
        if self._id is None:
            return ""
        return str(_most().zadanie("ekran_powod_pauzy", ekran_id=self._id))

    def ustaw_pauze(self, tak: bool, powod: str = "", kto: str = "wlasciciel") -> None:
        self._pauza_override = _NIEUSTAWIONE
        _most().zadanie(
            "ekran_ustaw_pauze",
            ekran_id=self._id,
            tak=bool(tak),
            powod=powod,
            kto=str(kto),
        )

    def zajmij(self, klucz: object, opis: str = "", widok: bool = True) -> dict | None:
        return _most().zadanie(
            "ekran_zajmij",
            ekran_id=self._id,
            klucz=_klucz_json(klucz),
            opis=str(opis),
            widok=bool(widok),
            zajete_s=float(ZAJETE_S),
            limit_dzialan=int(LIMIT_DZIALAN),
        )

    def zwolnij(self, klucz: object) -> None:
        _most().zadanie("ekran_zwolnij", ekran_id=self._id, klucz=_klucz_json(klucz))

    def limit(self) -> bool:
        return bool(
            _most().zadanie(
                "ekran_limit",
                ekran_id=self._id,
                zajete_s=float(ZAJETE_S),
                limit_dzialan=int(LIMIT_DZIALAN),
            )
        )


# --- dostepnosc (AT-SPI na atrapach)


class _FokusProxy:
    def __init__(self, dostepnosc_id: int) -> None:
        self._id = dostepnosc_id

    def __setitem__(self, pid: object, wartosc: tuple) -> None:
        opis, acc = wartosc
        _most().zadanie(
            "dostepnosc_ustaw_fokus",
            dostepnosc_id=self._id,
            pid=int(pid),
            opis=opis,
            acc=_token_obiektu(acc),
        )

    def __delitem__(self, pid: object) -> None:
        _most().zadanie("dostepnosc_usun_fokus", dostepnosc_id=self._id, pid=int(pid))


class Dostepnosc:
    def __new__(cls, *args, **kwargs):
        obj = super().__new__(cls)
        obj._id = int(_most().zadanie("dostepnosc_nowy"))
        obj.dziala = False
        obj._fokus_proxy = _FokusProxy(obj._id)
        _zarejestruj_dostepnosc(obj._id, obj)
        return obj

    def __init__(self) -> None:
        pass

    @property
    def _fokus(self) -> _FokusProxy:
        return self._fokus_proxy

    @_fokus.setter
    def _fokus(self, wartosc: object) -> None:
        _most().zadanie("dostepnosc_wyczysc_fokus", dostepnosc_id=self._id)
        if isinstance(wartosc, dict):
            for pid, para in wartosc.items():
                opis, acc = para
                _most().zadanie(
                    "dostepnosc_ustaw_fokus",
                    dostepnosc_id=self._id,
                    pid=int(pid),
                    opis=opis,
                    acc=_token_obiektu(acc),
                )

    def _limity(self) -> dict:
        return {
            "maks_przodkow": int(MAKS_PRZODKOWIE),
            "maks_formularz": int(MAKS_FORMULARZ),
            "maks_dzieci": int(MAKS_DZIECI),
        }

    def _opis(self, acc: object) -> dict:
        return _most().zadanie(
            "dostepnosc_opis", dostepnosc_id=self._id, obj=_token_obiektu(acc)
        )

    def _formularz(self, acc: object) -> dict | None:
        return _most().zadanie(
            "dostepnosc_formularz",
            dostepnosc_id=self._id,
            obj=_token_obiektu(acc),
            **self._limity(),
        )

    def fokus(self, pid: int | None) -> dict | None:
        wynik = _most().zadanie(
            "dostepnosc_fokus",
            dostepnosc_id=self._id,
            pid=None if pid is None else int(pid),
            **self._limity(),
        )
        return _z_nieznany(wynik)

    def _w_glib(self, fn, czas: float = 3.0):
        wynik = _most().zadanie(
            "dostepnosc_w_glib",
            dostepnosc_id=self._id,
            fn=_token_obiektu(fn),
            czas=float(czas),
        )
        return _z_blad(wynik)

    def _zdarzenie(self, ev: object) -> None:
        _most().zadanie(
            "dostepnosc_zdarzenie",
            dostepnosc_id=self._id,
            detail1=int(ev.detail1),
            source=_token_obiektu(ev.source),
        )

    def w_punkcie(self, pid: int, x: float, y: float, ramka: tuple, tytul: str = "",
                  formularz: bool = False) -> dict | None:
        return _most().zadanie(
            "dostepnosc_w_punkcie",
            dostepnosc_id=self._id,
            pid=int(pid),
            x=float(x),
            y=float(y),
            ramka=[float(v) for v in ramka],
            tytul=str(tytul),
            formularz=bool(formularz),
            **self._limity(),
        )


# --- kontekst sesji


class KontekstSesji:
    def __init__(self, ekran: object) -> None:
        self.ekran = ekran
        ekran_id = getattr(ekran, "_id", None) if ekran is not None else None
        ekran_token = _token_obiektu(ekran) if ekran is not None else None
        self._id = int(
            _most().zadanie(
                "kontekst_nowy", ekran_id=ekran_id, ekran_token=ekran_token
            )
        )
        _zarejestruj_kontekst(self._id, self)

    @property
    def wstrzymane(self) -> bool:
        return bool(_most().zadanie("kontekst_wstrzymane", ctx_id=self._id))

    @property
    def powod_pauzy(self) -> str:
        return str(_most().zadanie("kontekst_powod_pauzy", ctx_id=self._id))

    def zapamietaj(self, nazwa: str, args: dict, sc: dict) -> None:
        _most().zadanie(
            "kontekst_zapamietaj",
            ctx_id=self._id,
            nazwa=str(nazwa),
            args=args if isinstance(args, dict) else {},
            sc=sc if isinstance(sc, dict) else {},
        )

    def cel(self, nazwa: str, args: dict) -> dict | None:
        wynik = _most().zadanie(
            "kontekst_cel",
            ctx_id=self._id,
            nazwa=str(nazwa),
            args=args if isinstance(args, dict) else {},
        )
        return _z_nieznany(wynik)

    def fokus(self, args: dict) -> dict | None:
        wynik = _most().zadanie(
            "kontekst_fokus",
            ctx_id=self._id,
            args=args if isinstance(args, dict) else {},
        )
        return _z_nieznany(wynik)

    def pid_okna(self, okno: int) -> int | None:
        return _most().zadanie("kontekst_pid_okna", ctx_id=self._id, okno=int(okno))

    def _tytul(self, okno: int) -> str:
        return str(_most().zadanie("kontekst_tytul", ctx_id=self._id, okno=int(okno)))

    def aktywne_okno(self) -> int | None:
        return _most().zadanie("kontekst_aktywne_okno", ctx_id=self._id)

    def program(self, pid: int) -> str:
        return str(_most().zadanie("kontekst_program", ctx_id=self._id, pid=int(pid)))

    @staticmethod
    def ten_sam(stare: dict, nowe: dict, indeks: int) -> bool:
        return bool(
            _most().zadanie(
                "kontekst_ten_sam", stare=stare, nowe=nowe, indeks=int(indeks)
            )
        )

    @staticmethod
    def jedyny_taki(stare: dict, nowe: dict, indeks: int) -> int | None:
        wynik = _most().zadanie(
            "kontekst_jedyny_taki", stare=stare, nowe=nowe, indeks=int(indeks)
        )
        return None if wynik is None else int(wynik)

    @staticmethod
    def opis_zmiany(stare: dict, nowe: dict, indeks: int) -> str:
        return str(
            _most().zadanie(
                "kontekst_opis_zmiany", stare=stare, nowe=nowe, indeks=int(indeks)
            )
        )


# --- sesja MCP


class Sesja:
    licznik = 0

    def __init__(self, gniazdo: socket.socket, wejscie: Any) -> None:
        self.gniazdo, self.wejscie = gniazdo, wejscie
        self.sterownik = None
        self._czytnik = None
        self._pisz = threading.Lock()
        self._koniec = threading.Event()
        self._zamknieta = False
        self._zamknij_lock = threading.Lock()
        ekran = getattr(wejscie, "ekran", None)
        self.ctx = KontekstSesji(ekran)
        dziennik = getattr(wejscie, "dziennik", None)
        dane = _most().zadanie(
            "sesja_nowy",
            ctx_id=self.ctx._id,
            ekran_id=getattr(ekran, "_id", None) if ekran is not None else None,
            dziennik_id=getattr(dziennik, "_id", None) if dziennik is not None else None,
        )
        self._id = int(dane["sesja_id"])
        self.nr = int(dane["nr"])
        _zarejestruj_sesje(self._id, self)

    @property
    def klucz_ekranu(self):
        wynik = _most().zadanie("sesja_klucz", sesja_id=self._id)
        if isinstance(wynik, list) and len(wynik) >= 4 and wynik[0] == "grupa":
            return ("grupa", wynik[1], wynik[2], wynik[3])
        return wynik

    @property
    def opis_ekranu(self) -> str:
        return str(_most().zadanie("sesja_opis_ekranu", sesja_id=self._id))

    def do_agenta(self, wiadomosc: dict) -> None:
        dane = (json.dumps(wiadomosc, ensure_ascii=False) + "\n").encode()
        with self._pisz:
            try:
                self.gniazdo.sendall(dane)
            except OSError:
                self._koniec.set()

    def do_sterownika(self, wiadomosc: dict) -> None:
        raise NotImplementedError(
            "Sesja wymaga podklasy dostarczajacej sterownik (wejscie_natywne.SesjaNatywna)"
        )

    def obsluz(self) -> None:
        bufor = b""
        try:
            while not self._koniec.is_set():
                kawalek = self.gniazdo.recv(65536)
                if not kawalek:
                    break
                bufor += kawalek
                linie: list[str] = []
                while b"\n" in bufor:
                    linia, bufor = bufor.split(b"\n", 1)
                    if linia.strip():
                        linie.append(base64.b64encode(linia).decode("ascii"))
                if linie:
                    _most().zadanie(
                        "sesja_od_agenta_wiele",
                        sesja_id=self._id,
                        linie=linie,
                        stale=_stale_biezace(),
                    )
                if len(bufor) > MAKS_ZADANIE:
                    print(
                        f"sesja {self.nr}: wiadomość ponad {MAKS_ZADANIE} bajtów, koniec sesji",
                        file=sys.stderr,
                        flush=True,
                    )
                    break
        except OSError:
            pass
        finally:
            self.zamknij()

    def _od_agenta(self, linia: bytes | str) -> None:
        if isinstance(linia, str):
            linia = linia.encode("utf-8")
        else:
            linia = bytes(linia)
        _most().zadanie(
            "sesja_od_agenta",
            sesja_id=self._id,
            linia=base64.b64encode(linia).decode("ascii"),
            stale=_stale_biezace(),
        )

    def _od_sterownika(self) -> None:
        wyjscie = self.sterownik.stdout
        try:
            for linia in iter(wyjscie.readline, b""):
                if not linia.strip():
                    continue
                if getattr(self, "_id", None) is None:
                    continue
                _most().zadanie(
                    "sesja_od_sterownika",
                    sesja_id=self._id,
                    linia=base64.b64encode(linia).decode("ascii"),
                )
        except (OSError, ValueError):
            pass
        finally:
            self._koniec.set()
            try:
                self.gniazdo_shutdown()
            except OSError:
                pass

    def gniazdo_shutdown(self) -> None:
        self.gniazdo.shutdown(socket.SHUT_RDWR)

    def _ekran_sesji(self, nazwa: str) -> Werdykt | None:
        wynik = _most().zadanie(
            "sesja_ekran_sesji",
            sesja_id=self._id,
            nazwa=str(nazwa),
            zajete_s=float(ZAJETE_S),
            limit_dzialan=int(LIMIT_DZIALAN),
        )
        return None if wynik is None else Werdykt._z_odpowiedzi(wynik)

    def _swiezy_element(self, nazwa: str, args: dict, w: Werdykt) -> tuple[Werdykt, dict]:
        ctx = getattr(self, "ctx", None)
        ctx_id = getattr(ctx, "_id", None) if ctx is not None else None
        dane = w._dane() if hasattr(w, "_dane") else w
        wynik = _most().zadanie(
            "swiezy_element",
            sesja_id=getattr(self, "_id", None),
            ctx_id=ctx_id,
            nazwa=str(nazwa),
            args=args if isinstance(args, dict) else {},
            werdykt=dane,
            czas_migawki=float(CZAS_MIGAWKI),
        )
        if wynik.get("bez_zmian"):
            return (w, wynik.get("args"))
        return (Werdykt._z_odpowiedzi(wynik["werdykt"]), wynik["args"])

    def zamknij(self) -> None:
        with self._zamknij_lock:
            if self._zamknieta:
                return
            self._zamknieta = True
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
                    if hasattr(os, "killpg"):
                        os.killpg(s.pid, signal.SIGKILL)
                except OSError:
                    pass
        if self._czytnik is not None and self._czytnik is not threading.current_thread():
            self._czytnik.join(timeout=5)
        try:
            self.gniazdo_close()
        except OSError:
            pass
        sid = getattr(self, "_id", None)
        if sid is not None:
            try:
                _most().zadanie("sesja_zamknij", sesja_id=sid)
            except Exception:  # noqa: BLE001
                pass
        try:
            self.wejscie.koniec_sesji(self)
        except Exception:  # noqa: BLE001
            pass
        if sid is not None:
            _wyrejestruj_sesje(sid)

    def gniazdo_close(self) -> None:
        self.gniazdo.close()


# `time` z old wejscia: test podmienia `wejscie.time.sleep`
time = time
