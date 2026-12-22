"""Cienki styk testów sterownika CDP i wejścia natywnego z programem Rust (feature `proby`, tryb `proba-cdp`).

Cały sterownik (`rust/jarvo-komputer/src/sterownik/`) i wejście (`rust/jarvo-komputer/src/wejscie/`) są w Ruście;
ten moduł uruchamia jeden trwały proces próby, przekazuje wywołania, dane wstrzyknięte w teście i odpowiedzi przez
protokół JSON Lines na stdin/stdout. Prawdziwy Chromium uruchamia proces Rust.
"""
from __future__ import annotations

import atexit
import base64
import json
import os
import re
import subprocess
import threading
import time
import types
from pathlib import Path
from typing import Any, Callable

try:
    from komputer import cdp as _cdp_py
    BladCDP = _cdp_py.BladCDP
    KoniecCelu = _cdp_py.KoniecCelu
    KoniecPrzegladarki = _cdp_py.KoniecPrzegladarki
except Exception:  # noqa: BLE001 - brak modułu natywnego zgłosi dopiero wywołanie
    class BladCDP(RuntimeError):  # type: ignore[no-redef]
        def __init__(self, metoda="", tekst="", kod=None):
            super().__init__(f"{metoda}: {tekst}")
            self.metoda, self.tekst, self.kod = metoda, tekst, kod

    class KoniecPrzegladarki(BladCDP):  # type: ignore[no-redef]
        pass

    class KoniecCelu(BladCDP):  # type: ignore[no-redef]
        pass


class BladSterownika(RuntimeError):
    def __init__(self, kod: str, tekst: str, **dane: Any):
        super().__init__(tekst)
        self.kod, self.tekst, self.dane = kod, tekst, dane


WERSJA = "0.21.0"
APLIKACJA = "Chromium"
PASEK = "Pasek adresu i wyszukiwania"
GMAIL = "https://mail.google.com/"
RADA_3DS = ("Bank wymaga 3-D Secure. Przy kodzie e-mail użyj przygotowanego okna Gmail w Komputerze, "
            "bez telefonu. Dla SolCard sprawdź najnowszy mail „Transaction Confirmation” dla tej transakcji "
            "i wpisz kod w oknie banku w ciągu 2 minut. Nie podawaj kodu w rozmowie.")
PODGLAD_SPOKOJ = 3.0
CZAS_PRZYGOTOWANIA = 15.0
KOLOR_MASKI_HASLA = (32, 32, 32)
POWOD_ZRZUTU_HASLA = ("Zrzut ekranu pominięty, ponieważ na stronie może być widoczne hasło z sejfu "
                      "i nie udało się ustalić prostokąta pola do zamazania.")
UKRYTA_KARTA = "•••• (karta)"
UKRYTE_HASLO = "•••• (hasło z sejfu)"
DLUGOSC_HASLA = 20
ZNAKI_HASLA = ("abcdefghijkmnopqrstuvwxyz", "ABCDEFGHJKLMNPQRSTUVWXYZ", "23456789", "!#%+=?@_-")
NAZWA_KARTY = re.compile(r"^[a-z0-9][a-z0-9_-]{0,63}$")
CUDZE_OKNO = ("to okno przeglądarki należy do innego zadania agenta (inna rozmowa albo karta kanbana) i z niego nie "
              "korzystasz; Twoje okna pokazuje list_windows, a capture (get_window_state) bez window_id patrzy na "
              "Twoje okno")
OKNOWE = frozenset({"click", "double_click", "right_click", "drag", "scroll", "type_text", "press_key",
                    "hotkey", "set_value", "navigate", "fill_card", "fill_password", "get_window_state",
                    "wait_for", "run_steps", "get_desktop_state", "bring_to_front", "get_screen_size"})


def _uruchom() -> subprocess.Popen[str]:
    binarka = Path(os.environ["JARVO_KOMPUTER_PROBY"])
    return subprocess.Popen(
        [str(binarka), "proba-cdp"],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        encoding="utf-8",
        errors="replace",
        bufsize=1,
    )


def _podnies_blad(msg: dict) -> None:
    rodzaj = msg.get("rodzaj", "RuntimeError")
    tekst = str(msg.get("tekst", "błąd"))
    if rodzaj == "BladSterownika":
        dane = msg.get("dane")
        dane = dane if isinstance(dane, dict) else {}
        raise BladSterownika(str(msg.get("kod") or "blad"), tekst, **dane)
    if rodzaj in ("BladCDP", "KoniecCelu", "KoniecPrzegladarki"):
        dane = msg.get("dane")
        dane = dane if isinstance(dane, dict) else {}
        klasa = {"BladCDP": BladCDP, "KoniecCelu": KoniecCelu,
                 "KoniecPrzegladarki": KoniecPrzegladarki}[rodzaj]
        raise klasa(str(dane.get("metoda") or ""), tekst, dane.get("kod_cdp"))
    if rodzaj == "ValueError":
        raise ValueError(tekst)
    if rodzaj == "TypeError":
        raise TypeError(tekst)
    if rodzaj == "KeyError":
        raise KeyError(tekst)
    if rodzaj == "OSError":
        raise OSError(tekst)
    if rodzaj in ("RozstrzygnietaProsba", "NieaktualnaProsba"):
        raise ValueError(tekst)
    raise RuntimeError(tekst)


class _Most:
    """Jeden proces `proba-cdp`: zadania i pytania w obie strony po jednej linii JSON."""

    def __init__(self) -> None:
        self._proces = _uruchom()
        self._zapis = threading.Lock()
        self._stan = threading.Lock()
        self._oczekujace: dict[int, dict] = {}
        self._nastepne_id = 1
        self._wykonaj: dict[str, Callable[[str, dict], dict]] = {}
        self._wykonaj_n = 0
        self._sesje_out: dict[int, Callable[[bytes], None]] = {}
        self._log_cb: Callable[[str], None] | None = None
        self._zamkniety = False
        threading.Thread(target=self._czytaj_stdout, name="proba-cdp-stdout", daemon=True).start()
        threading.Thread(target=self._czytaj_stderr, name="proba-cdp-stderr", daemon=True).start()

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

    def _czytaj_stderr(self) -> None:
        stderr = self._proces.stderr
        if stderr is None:
            return
        try:
            for linia in stderr:
                linia = linia.rstrip("\r\n")
                if not linia:
                    continue
                with self._stan:
                    cb = self._log_cb
                if cb is not None:
                    try:
                        cb(linia)
                    except Exception:  # noqa: BLE001 - dziennik testu nie może zabić czytnika
                        pass
        except (OSError, ValueError):
            pass

    def _czytaj_stdout(self) -> None:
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
                    if not isinstance(wiadomosc, dict):
                        continue
                    typ = wiadomosc.get("typ")
                    if typ in ("odpowiedz", "blad"):
                        ident = wiadomosc.get("zadanie_id")
                        if isinstance(ident, int) and not isinstance(ident, bool):
                            self._przyjmij_odpowiedz(wiadomosc)
                    elif typ == "pytanie":
                        threading.Thread(target=self._obsluz_pytanie, args=(wiadomosc,),
                                         daemon=True).start()
                    elif typ == "zdarzenie":
                        self._obsluz_zdarzenie(wiadomosc)
        finally:
            self._zamknij_oczekujace()

    def _przyjmij_odpowiedz(self, wiadomosc: dict) -> None:
        ident = wiadomosc.get("zadanie_id")
        with self._stan:
            oczekiwanie = self._oczekujace.pop(ident, None)
        if oczekiwanie is None:
            return
        if wiadomosc.get("typ") == "blad":
            oczekiwanie["blad"] = wiadomosc
        else:
            oczekiwanie["wynik"] = wiadomosc.get("wynik")
        oczekiwanie["zdarzenie"].set()

    def _zamknij_oczekujace(self) -> None:
        with self._stan:
            self._zamkniety = True
            oczekujace = list(self._oczekujace.values())
            self._oczekujace.clear()
        for oczekiwanie in oczekujace:
            if oczekiwanie["blad"] is None and oczekiwanie["wynik"] is None:
                oczekiwanie["blad"] = {"rodzaj": "RuntimeError",
                                       "tekst": "styk testowy CDP zakończony"}
            oczekiwanie["zdarzenie"].set()

    def zadanie(self, op: str, timeout: float = 300.0, **argumenty: object) -> object:
        with self._stan:
            if self._zamkniety:
                raise RuntimeError("styk testowy CDP zamknięty")
            ident = self._nastepne_id
            self._nastepne_id += 1
            oczekiwanie = {"zdarzenie": threading.Event(), "wynik": None, "blad": None}
            self._oczekujace[ident] = oczekiwanie
        wiadomosc = {"typ": "zadanie", "zadanie_id": ident, "op": op, **argumenty}
        if not self._wyslij(wiadomosc):
            with self._stan:
                self._oczekujace.pop(ident, None)
            raise RuntimeError(f"styk testowy CDP: brak zapisu ({op})")
        if not oczekiwanie["zdarzenie"].wait(timeout=timeout):
            with self._stan:
                self._oczekujace.pop(ident, None)
            raise RuntimeError(f"styk testowy CDP: brak odpowiedzi na {op}")
        if oczekiwanie["blad"] is not None:
            _podnies_blad(oczekiwanie["blad"])
        return oczekiwanie["wynik"]

    def _obsluz_pytanie(self, wiadomosc: dict) -> None:
        ident = wiadomosc.get("id")
        try:
            op = wiadomosc.get("op")
            if op == "wykonaj":
                token = str(wiadomosc.get("token") or "")
                with self._stan:
                    cb = self._wykonaj.get(token)
                if cb is None:
                    raise RuntimeError("brak funkcji wykonaj w teście")
                wynik = cb(str(wiadomosc.get("nazwa") or ""),
                           wiadomosc.get("args") if isinstance(wiadomosc.get("args"), dict) else {})
                odpowiedz = {"typ": "odpowiedz", "id": ident, "wynik": wynik}
            else:
                raise RuntimeError(f"nieznane pytanie próby: {op}")
        except BaseException as e:  # noqa: BLE001 - błąd wraca do Rust
            odpowiedz = {"typ": "blad", "id": ident, "rodzaj": "RuntimeError",
                         "tekst": f"{type(e).__name__}: {e}"}
        self._wyslij(odpowiedz)

    def _obsluz_zdarzenie(self, wiadomosc: dict) -> None:
        if wiadomosc.get("op") != "sesja_wyjscie":
            return
        try:
            sid = int(wiadomosc.get("sesja_id"))
        except (TypeError, ValueError):
            return
        with self._stan:
            cb = self._sesje_out.get(sid)
        if cb is None:
            return
        try:
            dane = base64.b64decode(wiadomosc.get("dane") or "")
            cb(dane)
        except Exception:  # noqa: BLE001
            pass

    def zarejestruj_sesje(self, sid: int, cb: Callable[[bytes], None]) -> None:
        with self._stan:
            self._sesje_out[int(sid)] = cb

    def wyrejestruj_sesje(self, sid: int) -> None:
        with self._stan:
            self._sesje_out.pop(int(sid), None)

    def zarejestruj_wykonaj(self, cb: Callable[[str, dict], dict]) -> str:
        with self._stan:
            self._wykonaj_n += 1
            token = f"w{self._wykonaj_n}"
            self._wykonaj[token] = cb
            return token

    def wyrejestruj_wykonaj(self, token: str) -> None:
        with self._stan:
            self._wykonaj.pop(token, None)

    def ustaw_log(self, cb: Callable[[str], None] | None) -> None:
        with self._stan:
            self._log_cb = cb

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
        for strumien in (self._proces.stdout, self._proces.stderr):
            if strumien is not None:
                try:
                    strumien.close()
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


def _wl_str(wl: Any) -> str | None:
    if wl is None:
        return None
    if isinstance(wl, str):
        return wl
    return str(wl)


def _serializuj_klucz(klucz: Any) -> Any:
    if klucz is None:
        return None
    if isinstance(klucz, (str, int)) and not isinstance(klucz, bool):
        return klucz
    if isinstance(klucz, (tuple, list)) and len(klucz) >= 4 and klucz[0] == "grupa":
        return {"grupa": klucz[1], "karta": klucz[2], "rozmowa": klucz[3]}
    return str(klucz)


class _Proces:
    def __init__(self, ident: int) -> None:
        self._id = ident

    def poll(self) -> int | None:
        return _most().zadanie("przegladarka_poll", id=self._id)


class Przegladarka:
    """Prawdziwa przeglądarka w procesie próby (ten sam kontrakt co `komputer.cdp.Przegladarka`)."""

    def __init__(self, program, argumenty=None, *, env=None, log=None, opakowanie=None):
        env_dane = None
        if isinstance(env, dict):
            env_dane = [[str(k), str(v)] for k, v in env.items()]
        elif isinstance(env, (list, tuple)):
            env_dane = [[str(k), str(v)] for k, v in env]
        odp = _most().zadanie(
            "przegladarka_nowy",
            program=str(program),
            argumenty=[str(a) for a in (argumenty or [])],
            env=env_dane,
            log=str(log) if log else None,
            opakowanie=[str(a) for a in (opakowanie or [])],
        )
        self._id = int(odp["id"])
        self._argumenty = [str(a) for a in odp.get("argumenty") or []]
        self.proces = _Proces(self._id)

    @property
    def argumenty(self) -> list[str]:
        return list(self._argumenty)

    @property
    def pid(self) -> int | None:
        return _most().zadanie("przegladarka_pid", id=self._id)

    def start(self) -> None:
        _most().zadanie("przegladarka_start", id=self._id)

    def dziala(self) -> bool:
        return bool(_most().zadanie("przegladarka_dziala", id=self._id))

    def wyslij(self, metoda: str, params: dict | None = None, sesja: str | None = None,
               czas: float | None = None) -> dict:
        return _most().zadanie(
            "przegladarka_wyslij",
            id=self._id,
            metoda=str(metoda),
            params=params if isinstance(params, dict) else {},
            sesja=sesja,
            czas=None if czas is None else float(czas),
        )

    def zamknij(self, czas: float = 5.0) -> None:
        _most().zadanie("przegladarka_zamknij", id=self._id, czas=float(czas))


class Okno:
    def __init__(self, st: "Sterownik", nr: int) -> None:
        self._st = st
        self.nr = int(nr)
        self._info: dict = {}

    def _live(self) -> dict | None:
        info = self._st._okno_info(self.nr)
        if isinstance(info, dict):
            self._info = info
            return info
        return None

    def _pole(self, klucz: str, domyslny: Any = None) -> Any:
        info = self._live()
        if info is not None:
            return info.get(klucz, domyslny)
        return self._info.get(klucz, domyslny)

    @property
    def url(self) -> str:
        return str(self._pole("url", "") or "")

    @property
    def tytul(self) -> str:
        return str(self._pole("tytul", "") or "")

    @property
    def sesja(self) -> str:
        return str(self._pole("sesja", "") or "")

    @property
    def target_id(self) -> str:
        return str(self._pole("target_id", "") or "")

    @property
    def ramki(self) -> dict:
        wartosc = self._pole("ramki", {})
        return dict(wartosc) if isinstance(wartosc, dict) else {}

    @property
    def skala(self) -> float:
        try:
            return float(self._pole("skala", 1.0))
        except (TypeError, ValueError):
            return 1.0

    @property
    def rozmiar(self) -> tuple[float, float]:
        wartosc = self._pole("rozmiar", [0.0, 0.0])
        if isinstance(wartosc, (list, tuple)) and len(wartosc) >= 2:
            return (float(wartosc[0]), float(wartosc[1]))
        return (0.0, 0.0)

    @property
    def pasek(self):
        return self._pole("pasek")

    @property
    def dialog(self):
        return self._pole("dialog")

    @property
    def wybor_pliku(self):
        return self._pole("wybor_pliku")

    @property
    def wybor_wlasciciela(self):
        return self._pole("wybor_wlasciciela")

    @property
    def wlasciciel(self):
        return self._pole("wlasciciel")

    @property
    def gmail_3ds(self):
        return self._pole("gmail_3ds")

    @property
    def gotowe(self) -> bool:
        return bool(self._pole("gotowe", False))

    def __repr__(self) -> str:
        return f"Okno(nr={self.nr})"


class Sterownik:
    """Adapter sterownika: każde wywołanie idzie do prawdziwego Sterownika w procesie próby."""

    def __init__(self, przegl, *, pobrane: Path, w_tle: bool = True, strona_testowa: Path | None = None,
                 log: Callable[[str], None] | None = None, wysylane: Path | None = None,
                 marka: str | None = None, sejf_kart: Path | None = None, sejf_hasel: Path | None = None):
        if not hasattr(przegl, "_id"):
            raise TypeError("Sterownik próby wymaga przeglądarki z procesu próby")
        self.b = przegl
        self.pobrane = Path(pobrane)
        self.w_toku = self.pobrane / ".w-toku"
        self.wysylane = Path(wysylane) if wysylane else self.pobrane.parent / "wysylane"
        self._sejf_kart = Path(sejf_kart) if sejf_kart else None
        self._sejf_hasel = Path(sejf_hasel) if sejf_hasel else None
        self._strona_testowa = Path(strona_testowa) if strona_testowa else None
        self.w_tle = bool(w_tle)
        self.marka = marka
        self._log_cb = log or (lambda _t: None)
        _most().ustaw_log(self._log_cb)
        self._wpisane_hasla: set[str] = set()
        self._okna_cache: dict[int, Okno] = {}
        self._odczyt_args: tuple[dict, dict] | None = None
        odp = _most().zadanie(
            "sterownik_nowy",
            browser_id=self.b._id,
            pobrane=str(self.pobrane),
            w_tle=self.w_tle,
            strona_testowa=None if self._strona_testowa is None else str(self._strona_testowa),
            wysylane=str(self.wysylane),
            marka=marka,
            sejf_kart=None if self._sejf_kart is None else str(self._sejf_kart),
            sejf_hasel=None if self._sejf_hasel is None else str(self._sejf_hasel),
        )
        self._id = int(odp["id"])
        self.wysylane = Path(odp.get("wysylane") or self.wysylane)

    @property
    def log(self) -> Callable[[str], None]:
        return self._log_cb

    @log.setter
    def log(self, value: Callable[[str], None] | None) -> None:
        self._log_cb = value or (lambda _t: None)
        _most().ustaw_log(self._log_cb)

    def start(self) -> None:
        _most().zadanie("sterownik_start", id=self._id)

    @property
    def pid(self) -> int | None:
        return _most().zadanie("sterownik_pid", id=self._id)

    @property
    def statystyki(self) -> dict:
        return _most().zadanie("sterownik_statystyki", id=self._id)

    @property
    def sejf_kart(self) -> Path | None:
        return self._sejf_kart

    @sejf_kart.setter
    def sejf_kart(self, value) -> None:
        self._sejf_kart = Path(value) if value is not None else None
        _most().zadanie("sterownik_ustaw_sciezke", id=self._id, pole="sejf_kart",
                        sciezka=None if value is None else str(value))

    @property
    def sejf_hasel(self) -> Path | None:
        return self._sejf_hasel

    @sejf_hasel.setter
    def sejf_hasel(self, value) -> None:
        self._sejf_hasel = Path(value) if value is not None else None
        _most().zadanie("sterownik_ustaw_sciezke", id=self._id, pole="sejf_hasel",
                        sciezka=None if value is None else str(value))

    @property
    def strona_testowa(self) -> Path | None:
        return self._strona_testowa

    @strona_testowa.setter
    def strona_testowa(self, value) -> None:
        self._strona_testowa = Path(value) if value is not None else None
        _most().zadanie("sterownik_ustaw_sciezke", id=self._id, pole="strona_testowa",
                        sciezka=None if value is None else str(value))

    @property
    def _podglad(self) -> dict:
        return _most().zadanie("sterownik_podglad_stan", id=self._id)

    @property
    def _po_celu(self) -> dict:
        return _most().zadanie("sterownik_po_celu", id=self._id)

    def _bez_maski_aktywny(self) -> bool:
        nadpisane = self.__dict__.get("_bez_karty")
        if nadpisane is not None and getattr(nadpisane, "__func__", None) is not Sterownik._bez_karty:
            return True
        return bez_numeru_karty is not _ORYGINALNY_BEZ_NUMERU

    def _wywolaj_sterownik(self, nazwa: str, args: dict, konfig: dict,
                           wykonaj: Callable[[str, dict], dict] | None = None,
                           wl: Any = None, bez_maski: bool = False) -> dict:
        token = None
        if wykonaj is not None:
            token = _most().zarejestruj_wykonaj(wykonaj)
        try:
            return _most().zadanie(
                "sterownik_wywolaj",
                id=self._id,
                nazwa=str(nazwa),
                args=args if isinstance(args, dict) else {},
                konfig=konfig if isinstance(konfig, dict) else {},
                wl=_wl_str(wl),
                token=token,
                bez_maski=bool(bez_maski),
            )
        finally:
            if token is not None:
                _most().wyrejestruj_wykonaj(token)

    def wywolaj(self, nazwa: str, args: dict, konfig: dict,
                wykonaj: Callable[[str, dict], dict] | None = None, wl: Any = None) -> dict:
        args = args if isinstance(args, dict) else {}
        if nazwa == "get_window_state" and "_odczytaj_elementy" in self.__dict__:
            self._odczyt_args = (args, konfig if isinstance(konfig, dict) else {})
            try:
                okno = self.okno(args.get("window_id")) if args.get("window_id") is not None else self.okno(self.aktywne_okno())
                return self._odczytaj_elementy(okno, True)
            finally:
                self._odczyt_args = None
        return self._wywolaj_sterownik(
            nazwa, args, konfig, wykonaj=wykonaj, wl=wl,
            bez_maski=(nazwa == "get_window_state" and self._bez_maski_aktywny()),
        )

    def _odczytaj_elementy(self, okno, zasloniete: bool = True):
        args, konfig = self._odczyt_args if self._odczyt_args is not None else ({}, {})
        return self._wywolaj_sterownik(
            "get_window_state", args, konfig,
            bez_maski=self._bez_maski_aktywny(),
        )

    def obsluz_mcp(self, msg: dict, konfig: dict,
                   wykonaj: Callable[[str, dict], dict] | None = None, wl: Any = None) -> dict | None:
        token = None
        if wykonaj is not None:
            token = _most().zarejestruj_wykonaj(wykonaj)
        try:
            wynik = _most().zadanie(
                "sterownik_obsluz_mcp",
                id=self._id,
                msg=msg,
                konfig=konfig if isinstance(konfig, dict) else {},
                wl=_wl_str(wl),
                token=token,
            )
            return None if wynik is None else wynik
        finally:
            if token is not None:
                _most().wyrejestruj_wykonaj(token)

    def run_steps(self, args: dict, konfig: dict,
                  wykonaj: Callable[[str, dict], dict], wl: Any = None) -> dict:
        return self.wywolaj("run_steps", args, konfig, wykonaj, wl)

    def _okno_info(self, nr: int) -> dict | None:
        return _most().zadanie("sterownik_okno_info", id=self._id, nr=int(nr))

    def okno(self, nr) -> Okno | None:
        try:
            nr = int(nr)
        except (TypeError, ValueError):
            return None
        info = self._okno_info(nr)
        if not isinstance(info, dict):
            self._okna_cache.pop(nr, None)
            return None
        okno = self._okna_cache.get(nr)
        if okno is None:
            okno = Okno(self, nr)
            self._okna_cache[nr] = okno
        okno._info = info
        return okno

    def okna(self) -> list[Okno]:
        lista = _most().zadanie("sterownik_okna_info", id=self._id) or []
        wynik: list[Okno] = []
        for info in lista:
            if not isinstance(info, dict):
                continue
            nr = int(info["nr"])
            okno = self._okna_cache.get(nr)
            if okno is None:
                okno = Okno(self, nr)
                self._okna_cache[nr] = okno
            okno._info = info
            wynik.append(okno)
        wynik.sort(key=lambda o: o.nr)
        return wynik

    def aktywne_okno(self, wl=None) -> int | None:
        return _most().zadanie("sterownik_aktywne_okno", id=self._id, wl=_wl_str(wl))

    def nalezy(self, nr, wl) -> bool:
        if wl is None:
            return self.okno(nr) is not None
        return bool(_most().zadanie("sterownik_nalezy", id=self._id, nr=int(nr), wl=_wl_str(wl)))

    def okno_dla(self, wl) -> int:
        return int(_most().zadanie("sterownik_okno_dla", id=self._id, wl=_wl_str(wl)))

    def zwolnij_okna(self, wl) -> None:
        _most().zadanie("sterownik_zwolnij_okna", id=self._id, wl=_wl_str(wl))

    def podglad(self, po: int | None = None, czekaj: float = 1.0, jakosc: int | None = None,
                maks: int | None = None, klatki: int | None = None) -> dict | None:
        return _most().zadanie(
            "sterownik_podglad", id=self._id, po=po, czekaj=float(czekaj),
            jakosc=jakosc, maks=maks, klatki=klatki,
        )

    def wejscie_wlasciciela(self, z: dict) -> dict:
        return _most().zadanie("sterownik_wejscie_wlasciciela", id=self._id,
                               z=z if isinstance(z, dict) else {})

    def zatrzymaj_podglad(self) -> None:
        _most().zadanie("sterownik_zatrzymaj_podglad", id=self._id)

    @property
    def podglad_wlaczony(self) -> bool:
        return bool(_most().zadanie("sterownik_podglad_wlaczony", id=self._id))

    def zaparkuj(self) -> int:
        return int(_most().zadanie("sterownik_zaparkuj", id=self._id))

    def wlasciciel_przy_oknie(self) -> bool:
        return bool(_most().zadanie("sterownik_wlasciciel_przy_oknie", id=self._id))

    def opis_elementu(self, sid: str, indeks) -> dict | None:
        try:
            idx = int(indeks)
        except (TypeError, ValueError):
            return None
        wynik = _most().zadanie("sterownik_opis_elementu", id=self._id, sid=str(sid), indeks=idx)
        return wynik if isinstance(wynik, dict) else None

    def opis_w_punkcie(self, nr, x, y) -> dict | None:
        try:
            nr_i = int(nr)
            x_f, y_f = float(x), float(y)
        except (TypeError, ValueError):
            return None
        wynik = _most().zadanie("sterownik_opis_w_punkcie", id=self._id, nr=nr_i, x=x_f, y=y_f)
        return wynik if isinstance(wynik, dict) else None

    def opis_wezla(self, okno: Okno, sesja: str, bid: int, ramka: str | None = None) -> dict | None:
        wynik = _most().zadanie("sterownik_opis_wezla", id=self._id, nr=okno.nr, sesja=sesja,
                                bid=int(bid), ramka=ramka)
        return wynik if isinstance(wynik, dict) else None

    def fokus(self, nr):
        return _most().zadanie("sterownik_fokus", id=self._id, nr=int(nr))

    def jest_wzorzec(self, nr, wzorzec: str) -> bool:
        return bool(_most().zadanie("sterownik_jest_wzorzec", id=self._id,
                                    nr=int(nr), wzorzec=str(wzorzec)))

    def _bez_hasla(self, tekst: str) -> str:
        return str(_most().zadanie("sterownik_bez_hasla", id=self._id, tekst=str(tekst)))

    def _bez_hasla_w_strukturze(self, wartosc: Any) -> Any:
        return _most().zadanie("sterownik_bez_hasla_w_strukturze", id=self._id, wartosc=wartosc)

    def _bez_hasla_w_odpowiedzi(self, odp: dict) -> dict:
        wynik = _most().zadanie("sterownik_bez_hasla_w_odpowiedzi", id=self._id, odp=odp)
        if isinstance(odp, dict) and isinstance(wynik, dict):
            odp.clear()
            odp.update(wynik)
            return odp
        return wynik

    def _bez_karty(self, wartosc: str) -> str:
        return str(_most().zadanie("sterownik_bez_karty", id=self._id, wartosc=str(wartosc)))

    def karta_w_sejfie(self, nazwa) -> bool:
        return bool(_most().zadanie("sterownik_karta_w_sejfie", id=self._id, nazwa=str(nazwa)))

    def karta_floty(self, nazwa) -> bool:
        return bool(_most().zadanie("sterownik_karta_floty", id=self._id, nazwa=str(nazwa)))

    def _domena_hasla(self, url: str) -> str | None:
        return _most().zadanie("sterownik_domena_hasla", id=self._id, url=str(url))

    def _haslo_z_sejfu(self, domena: str, login, *, dlugosc: int = DLUGOSC_HASLA,
                       grupy: tuple[str, ...] = ZNAKI_HASLA):
        wynik = _most().zadanie(
            "sterownik_haslo_z_sejfu", id=self._id, domena=str(domena),
            login=None if login is None else str(login), dlugosc=int(dlugosc),
            grupy=[str(g) for g in grupy],
        )
        return (str(wynik[0]), bool(wynik[1]), str(wynik[2]))

    def _zapisz_haslo(self, plik: Path, dane: dict, domena: str = "") -> None:
        _most().zadanie("sterownik_zapisz_haslo", id=self._id, plik=str(plik),
                        dane=dane, domena=str(domena))

    def _gmail_gotowy(self, okno: Okno, adres: str) -> bool:
        return bool(_most().zadanie("sterownik_gmail_gotowy", id=self._id,
                                    nr=okno.nr, adres=str(adres)))

    def _poczta_3ds(self, sklep: Okno, nazwa: str) -> Okno | None:
        nr = _most().zadanie("sterownik_poczta_3ds", id=self._id, nr=sklep.nr, nazwa=str(nazwa))
        return self.okno(int(nr)) if nr is not None else None

    def _wzorce_fetch(self) -> list[dict]:
        return list(_most().zadanie("sterownik_wzorce_fetch", id=self._id) or [])

    def cel_z_migawki(self, sid: str, indeks) -> tuple[str, int, str | None] | None:
        try:
            idx = int(indeks)
        except (TypeError, ValueError):
            return None
        wynik = _most().zadanie("sterownik_cel_z_migawki", id=self._id, sid=str(sid), idx=idx)
        if isinstance(wynik, list) and len(wynik) >= 2:
            return (str(wynik[0]), int(wynik[1]), wynik[2] if len(wynik) > 2 else None)
        return None

    def cel_z_tokenu(self, token: str) -> tuple[str, int, str | None] | None:
        sid, _, indeks = str(token).rpartition(":")
        if not sid or not indeks:
            return None
        return self.cel_z_migawki(sid, indeks)

    def _sprawdz_fokus_w(self, okno: Okno, cel, opis_override: dict | None = None) -> None:
        if opis_override is None:
            nadpisane = self.__dict__.get("opis_wezla")
            if callable(nadpisane) and getattr(nadpisane, "__func__", None) is not Sterownik.opis_wezla:
                try:
                    opis_override = nadpisane(okno, "s", 0, None)
                except Exception:  # noqa: BLE001
                    opis_override = None
        info = okno._info or {}
        dane = {
            "id": self._id,
            "window_id": okno.nr,
            "target_id": info.get("target_id"),
            "sesja": info.get("sesja"),
            "cel": list(cel) if isinstance(cel, (tuple, list)) else None,
            "opis_override": opis_override if isinstance(opis_override, dict) else None,
        }
        _most().zadanie("sterownik_sprawdz_fokus_w", **dane)

    def _fokus_po_kliknieciu(self, okno: Okno, cel, x: float, y: float) -> None:
        info = okno._info or {}
        _most().zadanie(
            "sterownik_fokus_po_kliknieciu", id=self._id, window_id=okno.nr,
            target_id=info.get("target_id"), sesja=info.get("sesja"),
            cel=list(cel) if isinstance(cel, (tuple, list)) else None,
            x=float(x), y=float(y),
        )

    def opoznienie_pliku_testowego(self, fragment: str, sekundy: float) -> None:
        _most().zadanie("sterownik_opoznienie_testowe", id=self._id,
                        fragment=str(fragment), sekundy=float(sekundy))


def bez_numeru_karty(tekst: str) -> str:
    return str(_most().zadanie("bez_numeru_karty", tekst=str(tekst)))


_ORYGINALNY_BEZ_NUMERU = bez_numeru_karty


def marki_chromium(pelna: str, marka: str | None = None) -> tuple[list[dict], list[dict]]:
    wynik = _most().zadanie("marki_chromium", pelna=str(pelna), marka=marka)
    return (list(wynik[0]), list(wynik[1]))


class _Dziennik:
    def __init__(self, wej: "WejscieNatywne") -> None:
        self._wej = wej

    @property
    def ostatnie(self) -> list[dict]:
        return list(_most().zadanie("wejscie_dziennik", wejscie_id=self._wej._id) or [])

    @property
    def sciezka(self) -> Path:
        return self._wej._katalog / "dziennik.jsonl"


class _CtxSesji:
    def __init__(self) -> None:
        self.karta = None


class SesjaNatywna:
    def __init__(self, strumien, wej: "WejscieNatywne") -> None:
        self._strumien = strumien
        self._wej = wej
        self._zamknieta = False
        self._lock = threading.Lock()
        odp = _most().zadanie("wejscie_sesja_nowa", wejscie_id=wej._id)
        self._id = int(odp["sesja_id"])
        self.nr = int(odp.get("numer", self._id))
        self._klucz = odp.get("klucz_ekranu")
        self.ctx = _CtxSesji()
        _most().zarejestruj_sesje(self._id, self._zapisz_do_strumienia)

    @property
    def klucz_ekranu(self):
        try:
            return _most().zadanie("sesja_klucz", sesja_id=self._id)
        except Exception:  # noqa: sesja mogła się już zamknąć
            return self._klucz

    def _zapisz_do_strumienia(self, dane: bytes) -> None:
        try:
            self._strumien.sendall(dane)
        except (OSError, ValueError):
            pass

    def _od_agenta(self, linia) -> None:
        if isinstance(linia, str):
            linia = linia.encode("utf-8")
        if self._zamknieta:
            return
        _most().zadanie("sesja_dane", sesja_id=self._id,
                        dane=base64.b64encode(bytes(linia)).decode("ascii"))

    def obsluz(self) -> None:
        try:
            while True:
                try:
                    dane = self._strumien.recv(65536)
                except OSError:
                    break
                if not dane:
                    break
                if isinstance(dane, str):
                    dane = dane.encode("utf-8")
                try:
                    _most().zadanie("sesja_dane", sesja_id=self._id,
                                    dane=base64.b64encode(bytes(dane)).decode("ascii"))
                except Exception:  # noqa: BLE001
                    break
        finally:
            self.zamknij()

    def zamknij(self) -> None:
        with self._lock:
            if self._zamknieta:
                return
            self._zamknieta = True
        try:
            _most().zadanie("sesja_zamknij", sesja_id=self._id)
        except Exception:  # noqa: BLE001
            pass
        _most().wyrejestruj_sesje(self._id)
        try:
            self._wej.sesje.discard(self)
        except Exception:  # noqa: BLE001
            pass
        try:
            self._strumien.close()
        except Exception:  # noqa: BLE001
            pass


class WejscieNatywne:
    def __init__(self, katalog_danych: Path, token: str,
                 polecenie_uslugi: Callable[[str, dict], dict] | None = None,
                 kanban: Path | None = None) -> None:
        self._katalog = Path(katalog_danych)
        self._token = token
        odp = _most().zadanie("wejscie_nowy", katalog_danych=str(self._katalog), token=str(token))
        self._id = int(odp["id"])
        self._sterownik = None
        self._kanban = None
        self.sesje: set = set()
        self.dziennik = _Dziennik(self)
        self.polecenie_uslugi = polecenie_uslugi or (lambda _co, _p: {"ok": False, "blad": "brak usługi"})
        if kanban is not None:
            self.kanban = Path(kanban)

    @property
    def sterownik(self):
        return self._sterownik

    @sterownik.setter
    def sterownik(self, st) -> None:
        self._sterownik = st
        _most().zadanie("wejscie_ustaw_sterownik", wejscie_id=self._id,
                        sterownik_id=None if st is None else st._id)

    @property
    def kanban(self) -> Path | None:
        return self._kanban

    @kanban.setter
    def kanban(self, value) -> None:
        self._kanban = None if value is None else Path(value)
        _most().zadanie("wejscie_ustaw_kanban", wejscie_id=self._id,
                        sciezka=None if value is None else str(value))

    def polecenie(self, polecenie: dict, pid: int | None = None) -> dict:
        return _most().zadanie("wejscie_polecenie", wejscie_id=self._id,
                               polecenie=polecenie, pid=pid)

    def _platnosci(self) -> list[dict]:
        return list(_most().zadanie("wejscie_platnosci", wejscie_id=self._id) or [])

    def zapisz_platnosc(self, strona: str, tytul: str, karta: str = "", z_sejfu: bool = False,
                        zadanie: str = "", zgoda: dict | None = None, polecenie: str | None = None) -> None:
        _most().zadanie(
            "wejscie_zapisz_platnosc", wejscie_id=self._id,
            strona=str(strona), tytul=str(tytul), karta=str(karta), z_sejfu=bool(z_sejfu),
            zadanie=str(zadanie), zgoda=zgoda if isinstance(zgoda, dict) else None,
            polecenie=polecenie,
        )

    def karta_bez_klikania(self, klucz, nr, adres: str | None) -> bool:
        return bool(_most().zadanie(
            "wejscie_karta_bez_klikania", wejscie_id=self._id,
            klucz=_serializuj_klucz(klucz), nr=nr, adres="" if adres is None else str(adres),
        ))

    def obsluz_cua(self, strumien) -> None:
        sesja = SesjaNatywna(strumien, self)
        self.sesje.add(sesja)
        try:
            sesja.obsluz()
        finally:
            sesja.zamknij()


class _WejscieStale:
    GRUPA = "notifications/jarvo/grupa"
    KARTA = "notifications/jarvo/karta"
    WEWNETRZNE = "jarvo-wejscie:"
    BEZ_WPISU = ("mysz", "kolko")


wejscie = _WejscieStale()
