"""Cienki styk testów natywnych Komputera z programem Rust (feature `proby`, tryb `proba-natywny`).

Wszystkie operacje i stan są w prawdziwym Ruście (`crate::sterownik`, `crate::wejscie`, `crate::usluga`,
`crate::bramka`, `crate::zgoda`, `crate::wtyczka`); ten moduł tylko przekazuje wywołania, dane wstrzyknięte
w teście i pytania Rust do Pythona przez protokół JSON Lines na stdin/stdout procesu testowego.
"""
from __future__ import annotations

import ast
import atexit
import importlib.util
import json
import os
import re
import subprocess
import sys
import threading
import time
from pathlib import Path

_REPO = Path(__file__).resolve().parents[2]
if os.environ.get("JARVO_KOMPUTER_PROBY") and not os.environ.get("JARVO_KOMPUTER_BIN", "").strip():
    os.environ["JARVO_KOMPUTER_BIN"] = os.environ["JARVO_KOMPUTER_PROBY"]


def binarka() -> Path:
    sciezka = Path(os.environ["JARVO_KOMPUTER_PROBY"])
    if not os.environ.get("JARVO_KOMPUTER_BIN", "").strip():
        os.environ["JARVO_KOMPUTER_BIN"] = str(sciezka)
    return sciezka


def _uruchom() -> subprocess.Popen[str]:
    return subprocess.Popen(
        [str(binarka()), "proba-natywny"],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=None,
        text=True,
        encoding="utf-8",
        bufsize=1,
    )


class _Most:
    """Jeden proces `proba-natywny`: zadania w jedną stronę, pytania Rust do Pythona w drugą."""

    def __init__(self) -> None:
        self._proces = _uruchom()
        self._zapis = threading.Lock()
        self._stan = threading.Lock()
        self._oczekujace: dict[int, dict] = {}
        self._nastepne_id = 1
        self._zamkniety = False
        self._czytnik = threading.Thread(target=self._czytaj, name="proba-natywny-czytnik", daemon=True)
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
                        threading.Thread(target=self._obsluz_pytanie, args=(wiadomosc,), daemon=True).start()
                    elif typ in ("odpowiedz", "blad"):
                        self._przyjmij_odpowiedz(wiadomosc)
        except (OSError, ValueError):
            pass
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
                oczekiwanie["blad"] = ("RuntimeError", "styk testowy natywny zakończony")
            oczekiwanie["zdarzenie"].set()

    def zadanie(self, op: str, **argumenty: object) -> object:
        with self._stan:
            if self._zamkniety:
                raise RuntimeError("styk testowy natywny zamknięty")
            ident = self._nastepne_id
            self._nastepne_id += 1
            oczekiwanie = {"zdarzenie": threading.Event(), "wynik": None, "blad": None}
            self._oczekujace[ident] = oczekiwanie
        wiadomosc = {"typ": "zadanie", "zadanie_id": ident, "op": op, **argumenty}
        if not self._wyslij(wiadomosc):
            with self._stan:
                self._oczekujace.pop(ident, None)
            raise RuntimeError("styk testowy natywny: brak zapisu")
        if not oczekiwanie["zdarzenie"].wait(timeout=120):
            with self._stan:
                self._oczekujace.pop(ident, None)
            raise RuntimeError(f"styk testowy natywny: brak odpowiedzi na {op}")
        if oczekiwanie["blad"] is not None:
            rodzaj, tekst = oczekiwanie["blad"]
            if rodzaj == "ValueError":
                raise ValueError(tekst)
            if rodzaj == "TypeError":
                raise TypeError(tekst)
            if rodzaj == "OSError":
                raise OSError(tekst)
            if rodzaj == "RozstrzygnietaProsba":
                raise ValueError(tekst)
            if rodzaj == "NieaktualnaProsba":
                raise ValueError(tekst)
            raise RuntimeError(tekst)
        return oczekiwanie["wynik"]

    def _obsluz_pytanie(self, wiadomosc: dict) -> None:
        ident = wiadomosc.get("id")
        try:
            wynik = _wykonaj_pytanie(wiadomosc)
            odpowiedz = {"typ": "odpowiedz", "id": ident, "wynik": wynik}
        except BaseException as e:  # noqa: BLE001 - błąd wraca do Rust jako brak wyniku
            odpowiedz = {"typ": "odpowiedz", "id": ident, "blad": f"{type(e).__name__}: {e}"}
        self._wyslij(odpowiedz)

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

_stale_lock = threading.Lock()
_stale_cache: dict | None = None


def _stale() -> dict:
    global _stale_cache
    if _stale_cache is None:
        with _stale_lock:
            if _stale_cache is None:
                _stale_cache = _most().zadanie("stale")
    return _stale_cache


_rej_lock = threading.Lock()
_wejscia: dict[int, object] = {}
_sterowniki_fake: dict[int, object] = {}
_sterowniki_realne: dict[int, object] = {}
_wtyczki: dict[int, object] = {}
_bramka_aktywna: object | None = None
_wtyczka_aktywna: object | None = None


def _rejestruj(mapa: dict[int, object], ident: int, obj: object) -> None:
    with _rej_lock:
        mapa[ident] = obj


def _z_rejestru(mapa: dict[int, object], ident: int) -> object | None:
    with _rej_lock:
        return mapa.get(ident)


def _wykonaj_pytanie(wiadomosc: dict) -> object:
    op = wiadomosc.get("op")
    if op == "polecenie_uslugi":
        wej = _z_rejestru(_wejscia, int(wiadomosc.get("wejscie_id", 0)))
        funkcja = getattr(wej, "_polecenie_uslugi", None)
        if not callable(funkcja):
            return {"ok": False, "blad": "brak usługi"}
        return funkcja(str(wiadomosc.get("co", "")), wiadomosc.get("p"))
    if op == "sterownik_opis_elementu":
        st = _z_rejestru(_sterowniki_fake, int(wiadomosc.get("sterownik_id", 0)))
        funkcja = getattr(st, "_opis_callback", None)
        if not callable(funkcja):
            return None
        return funkcja(str(wiadomosc.get("sid", "")), int(wiadomosc.get("indeks", 0)))
    if op == "sterownik_wykonaj":
        st = _z_rejestru(_sterowniki_realne, int(wiadomosc.get("sterownik_id", 0)))
        funkcja = getattr(st, "_wykonaj_cb", None)
        if not callable(funkcja):
            return {}
        return funkcja(str(wiadomosc.get("nazwa", "")), wiadomosc.get("args"))
    if op == "bramka_dostepny":
        b = _bramka_aktywna
        if b is None:
            return False
        return bool(b.komputer_dostepny())
    if op == "bramka_uruchom":
        root = str(wiadomosc.get("root") or "")
        cmd = [str(binarka()), "usluga", "--korzen", root]
        r = subprocess.run(cmd, stdin=subprocess.DEVNULL, stdout=sys.stderr, stderr=sys.stderr, timeout=180)
        return getattr(r, "returncode", 1) == 0
    if op == "wtyczka_ster":
        w = _wtyczka_aktywna
        funkcja = getattr(w, "_ster", None)
        if not callable(funkcja):
            return {"ok": False, "blad": "brak"}
        return funkcja(wiadomosc.get("polecenie"), float(wiadomosc.get("czas", 5.0)))
    if op == "wtyczka_obudz":
        w = _wtyczka_aktywna
        funkcja = getattr(w, "_obudz", None)
        if not callable(funkcja):
            return ""
        return str(funkcja())
    return None


class _ModulZgody:
    def zgoda_z_tresci(self, body):
        return frozenset(_most().zadanie("zgoda_z_tresci", body=body))

    def prosba_platnosci(self, tekst):
        return _most().zadanie("prosba_platnosci", tekst=tekst)

    def niezgodna_platnosc(self, kwota, etykieta):
        return bool(_most().zadanie("niezgodna_platnosc", kwota=kwota, etykieta=etykieta))

    def zapisz_zgode_platnosci(self, dane, kwota, odbiorca, *, zrodlo, teraz=None, prosba_at=None,
                               adresat="", odmowa=False):
        return _most().zadanie(
            "zapisz_zgode_platnosci",
            dane=str(dane),
            kwota=kwota,
            odbiorca=odbiorca,
            zrodlo=zrodlo,
            teraz=teraz,
            prosba_at=prosba_at,
            adresat=adresat,
            odmowa=bool(odmowa),
        )

    def zgoda_ze_zrodla(self, dane, zrodlo):
        return _most().zadanie("zgoda_ze_zrodla", dane=str(dane), zrodlo=zrodlo)

    def zgoda_platnosci(self, dane, strona=None, *, teraz=None):
        return _most().zadanie("zgoda_platnosci", dane=str(dane), strona=strona, teraz=teraz)

    def zuzyj_zgode_platnosci(self, dane, ident, *, strona=None, kto="", teraz=None):
        return bool(_most().zadanie(
            "zuzyj_zgode_platnosci", dane=str(dane), ident=ident, strona=strona, kto=kto, teraz=teraz
        ))

    def blokada_sejfu(self, dane, adres, *, teraz=None):
        return bool(_most().zadanie("blokada_sejfu", dane=str(dane), adres=adres, teraz=teraz))

    def utrwal_katalog(self, plik):
        return _most().zadanie("zgoda_utrwal_katalog", plik=str(plik))

    def __getattr__(self, name: str):
        if name in ("WAZNOSC_PLATNOSCI_S", "DOKONCZENIE_PLATNOSCI_S"):
            return _stale()[name]
        if name in ("KARTA", "TABLICA"):
            return re.compile(r"[A-Za-z0-9_-]{1,64}")
        raise AttributeError(name)

    def __setattr__(self, name: str, value: object) -> None:
        if name == "utrwal_katalog":
            nazwa = getattr(value, "__name__", "")
            object.__setattr__(self, "_awaria_utrwal", nazwa != "utrwal_katalog")
            try:
                _most().zadanie("zgoda_awaria_utrwal", awaria=nazwa != "utrwal_katalog")
            except Exception:
                pass
        object.__setattr__(self, name, value)


zgoda_karty = _ModulZgody()


class Sterownik:
    """Atrapa sterownika CDP (dane testowe) albo prawdziwy `crate::sterownik::Sterownik`."""

    def __init__(self, b=None, pobrane=None, **kw):
        if b is None and pobrane is not None:
            object.__setattr__(self, "_realny", True)
            object.__setattr__(self, "_id", int(_most().zadanie("sterownik_realny_nowy", pobrane=str(pobrane))))
            object.__setattr__(self, "_wykonaj_cb", None)
            _rejestruj(_sterowniki_realne, self._id, self)
        else:
            object.__setattr__(self, "_realny", False)
            object.__setattr__(self, "_id", int(_most().zadanie("sterownik_nowy")))
            object.__setattr__(self, "_opis_callback", None)
            object.__setattr__(self, "_zaparkuj_callback", None)
            object.__setattr__(
                self,
                "_atrybuty",
                {"podglad_wlaczony": False, "przy_oknie": False, "wlasciciel_przy_oknie": None},
            )
            _rejestruj(_sterowniki_fake, self._id, self)

    def __getattr__(self, name: str):
        if name in ("_id", "_realny", "_opis_callback", "_zaparkuj_callback", "_atrybuty", "_wykonaj_cb"):
            raise AttributeError(name)
        if self._realny:
            if name == "pid":
                return 4242
            raise AttributeError(name)
        if name in ("podglad_wlaczony", "przy_oknie", "wlasciciel_przy_oknie", "zaparkuj"):
            return self._atrybuty.get(name)
        if name == "pid":
            return 4242
        if name == "wywolania":
            return [(n, a) for n, a in _most().zadanie("sterownik_pole", id=self._id, pole="wywolania")]
        if name == "wywolania_wl":
            return _most().zadanie("sterownik_pole", id=self._id, pole="wywolania_wl")
        if name == "zwolnione":
            return [ast.literal_eval(s) for s in _most().zadanie("sterownik_pole", id=self._id, pole="zwolnione")]
        if name == "okna":
            dane = _most().zadanie("sterownik_pole", id=self._id, pole="okna")
            return {int(k): v for k, v in dane.items()}
        if name == "podglady":
            return [tuple(x) for x in _most().zadanie("sterownik_pole", id=self._id, pole="podglady")]
        if name in ("wlasciciel", "czasy_fokusu", "fokus_pola", "zmiana", "wolny_klik", "koniec_kliku", "n"):
            return _most().zadanie("sterownik_pole", id=self._id, pole=name)
        raise AttributeError(name)

    def __setattr__(self, name: str, value: object) -> None:
        if name.startswith("_") and name not in ("_wpisane_hasla",):
            object.__setattr__(self, name, value)
            return
        if self._realny:
            object.__setattr__(self, name, value)
            return
        if name == "_wpisane_hasla":
            _most().zadanie(
                "sterownik_ustaw",
                id=self._id,
                pole="_wpisane_hasla",
                wartosc=sorted(str(x) for x in value),
            )
            object.__setattr__(self, name, value)
            return
        if name == "fokus_pola":
            _most().zadanie("sterownik_ustaw", id=self._id, pole="fokus_pola", wartosc=value)
            return
        if name == "zmiana":
            _most().zadanie("sterownik_ustaw", id=self._id, pole="zmiana", wartosc=bool(value))
            return
        if name == "wolny_klik":
            _most().zadanie("sterownik_ustaw", id=self._id, pole="wolny_klik", wartosc=float(value))
            return
        if name == "opis_elementu" and callable(value):
            object.__setattr__(self, "_opis_callback", value)
            _most().zadanie("sterownik_ustaw_opis_callback", id=self._id, tak=True)
            return
        if name == "zaparkuj" and callable(value):
            object.__setattr__(self, "_zaparkuj_callback", value)
            return
        if name in ("podglad_wlaczony", "przy_oknie", "wlasciciel_przy_oknie"):
            self._atrybuty[name] = value
            return
        object.__setattr__(self, name, value)

    def opis_elementu(self, sid, indeks):
        if self._realny:
            return None
        return _most().zadanie(
            "sterownik_opis_elementu_fallback", id=self._id, sid=str(sid), indeks=int(indeks)
        )

    def _bez_hasla(self, tekst):
        if self._realny:
            return str(tekst)
        return str(_most().zadanie("sterownik_bez_hasla", id=self._id, tekst=str(tekst)))

    def _bez_hasla_w_strukturze(self, wartosc):
        if self._realny:
            return wartosc
        return _most().zadanie("sterownik_bez_hasla_w_strukturze", id=self._id, wartosc=wartosc)

    def _bez_hasla_w_odpowiedzi(self, odp):
        if self._realny:
            return odp
        return _most().zadanie("sterownik_bez_hasla_w_odpowiedzi", id=self._id, wartosc=odp)

    def wywolaj(self, nazwa, args, konfig, wykonaj=None, wl=None):
        if self._realny:
            object.__setattr__(self, "_wykonaj_cb", wykonaj)
            return _most().zadanie(
                "sterownik_realny_wywolaj",
                id=self._id,
                nazwa=nazwa,
                args=args,
                konfig=konfig,
                ma_wykonaj=callable(wykonaj),
            )
        return {"content": [], "structuredContent": {"ok": True}, "isError": False}

    def _plan_paczki(self, args):
        wynik = _most().zadanie("sterownik_plan_paczki", id=self._id, args=args)
        plan = []
        for k in wynik.get("plan", []):
            entry = {"tool": k.get("tool"), "args": k.get("args") or {}, "czekaj": None, "szukaj": None}
            if k.get("czekaj") is not None:
                entry["czekaj"] = tuple(k["czekaj"])
            if k.get("szukaj") is not None:
                entry["szukaj"] = tuple(k["szukaj"])
            plan.append(entry)
        return plan, wynik.get("obserwacja"), bool(wynik.get("stop"))


class _ModulSterownika:
    Sterownik = Sterownik

    def __getattr__(self, name: str):
        if name in ("CZEKANIE_WARUNKU_MAKS", "OKNOWE", "CUDZE_OKNO", "PASEK"):
            return _stale()[name]
        raise AttributeError(name)


sterownik_cdp = _ModulSterownika()


class _DziennikProxy:
    def __init__(self, wejscie_id: int) -> None:
        self._wejscie_id = wejscie_id

    @property
    def ostatnie(self):
        return _most().zadanie("wejscie_dziennik", wejscie_id=self._wejscie_id)


class _EkranProxy:
    def __init__(self, wejscie_id: int) -> None:
        self._wejscie_id = wejscie_id

    @property
    def pauza(self):
        return _most().zadanie("wejscie_ekran", wejscie_id=self._wejscie_id).get("pauza")

    @property
    def wstrzymane(self) -> bool:
        return bool(_most().zadanie("wejscie_ekran", wejscie_id=self._wejscie_id).get("wstrzymane"))

    def ustaw_pauze(self, tak, powod="", kto="wlasciciel", rozmowa=""):
        _most().zadanie(
            "wejscie_ekran_ustaw_pauze",
            wejscie_id=self._wejscie_id,
            tak=bool(tak),
            powod=powod,
            kto=kto,
            rozmowa=rozmowa,
        )


class _SesjaBaza:
    def __init__(self, wej, info: dict) -> None:
        self.wejscie = wej
        self._info = info
        self._id = int(info["id"])

    def __hash__(self) -> int:
        return hash(self._id)

    def __eq__(self, other: object) -> bool:
        return isinstance(other, _SesjaBaza) and self._id == other._id

    @property
    def nr(self) -> int:
        return self._id

    @property
    def klucz_ekranu(self):
        return self._info.get("klucz")

    @property
    def karta(self):
        return self._info.get("karta")

    @property
    def rozmowa(self):
        return self._info.get("rozmowa")

    def _od_agenta(self, linia) -> None:
        if isinstance(linia, (bytes, bytearray)):
            linia = bytes(linia).decode("utf-8")
        self._info = _most().zadanie("sesja_od_agenta", sesja_id=self._id, linia=str(linia))


class _SesjaProxy(_SesjaBaza):
    pass


class SesjaNatywna(_SesjaBaza):
    def __init__(self, strumien, wej: "WejscieNatywne") -> None:
        info = _most().zadanie("sesja_test_nowa", wejscie_id=wej._id)
        super().__init__(wej, info)
        wej._sesje_cache[self._id] = self


class WejscieNatywne:
    def __init__(self, katalog_danych, token, polecenie_uslugi=None, kanban=None) -> None:
        self._polecenie_uslugi = polecenie_uslugi
        self._sterownik = None
        self._sesje_cache: dict[int, _SesjaBaza] = {}
        self._id = int(_most().zadanie(
            "wejscie_nowy",
            katalog=str(katalog_danych),
            token=str(token),
            kanban=None if kanban is None else str(kanban),
        ))
        _rejestruj(_wejscia, self._id, self)
        self.dziennik = _DziennikProxy(self._id)
        self.ekran = _EkranProxy(self._id)

    @property
    def sterownik(self):
        return self._sterownik

    @sterownik.setter
    def sterownik(self, value) -> None:
        self._sterownik = value
        sid = None if value is None else getattr(value, "_id", None)
        _most().zadanie("wejscie_ustaw_sterownik", wejscie_id=self._id, sterownik_id=sid)

    @property
    def sesje(self):
        dane = _most().zadanie("wejscie_sesje", wejscie_id=self._id)
        wynik = set()
        for info in dane:
            sid = int(info["id"])
            p = self._sesje_cache.get(sid)
            if p is None:
                p = _SesjaProxy(self, info)
                self._sesje_cache[sid] = p
            else:
                p._info = info
            wynik.add(p)
        return wynik

    @property
    def pid_procesu(self) -> int:
        return int(_most().zadanie("pid"))

    def uruchom_serwery(self, root) -> None:
        _most().zadanie("wejscie_serwery_start", wejscie_id=self._id, root=str(root))

    def zamknij_serwery(self) -> None:
        try:
            _most().zadanie("wejscie_serwery_stop", wejscie_id=self._id)
        except Exception:
            pass

    @staticmethod
    def _klucz_tekst(klucz):
        if klucz is None or isinstance(klucz, str):
            return klucz
        return str(klucz)

    def oznacz_bez_klikania(self, klucz, nr, adres) -> None:
        _most().zadanie(
            "wejscie_oznacz_bez_klikania",
            wejscie_id=self._id,
            klucz=self._klucz_tekst(klucz),
            nr=nr,
            adres=adres,
        )

    def karta_bez_klikania(self, klucz, nr, adres) -> bool:
        return bool(_most().zadanie(
            "wejscie_karta_bez_klikania",
            wejscie_id=self._id,
            klucz=self._klucz_tekst(klucz),
            nr=nr,
            adres=adres,
        ))

    def platnosc_w_toku(self, nr) -> bool:
        return bool(_most().zadanie("wejscie_platnosc_w_toku", wejscie_id=self._id, nr=nr))

    def _platnosci(self):
        return _most().zadanie("wejscie_platnosci", wejscie_id=self._id)

    def poprzednia_platnosc(self, strona, tytul):
        return _most().zadanie(
            "wejscie_poprzednia_platnosc", wejscie_id=self._id, strona=strona, tytul=tytul
        )

    def platnosci_strony(self, strona, tytul):
        return _most().zadanie(
            "wejscie_platnosci_strony", wejscie_id=self._id, strona=strona, tytul=tytul
        )

    def zapisz_platnosc(self, strona, tytul, karta="", z_sejfu=False, zadanie="", zgoda=None,
                        polecenie=None) -> None:
        _most().zadanie(
            "wejscie_zapisz_platnosc",
            wejscie_id=self._id,
            strona=strona,
            tytul=tytul,
            karta=karta,
            z_sejfu=bool(z_sejfu),
            zadanie=zadanie,
            zgoda=zgoda,
            polecenie=polecenie,
            awaria_utrwal=bool(getattr(zgoda_karty, "_awaria_utrwal", False)),
        )

    def zgoda_platnosci(self, strona=None):
        return _most().zadanie("wejscie_zgoda_platnosci", wejscie_id=self._id, strona=strona)

    def koniec_sesji(self, sesja) -> None:
        _most().zadanie(
            "wejscie_koniec_sesji",
            wejscie_id=self._id,
            sesja_id=int(getattr(sesja, "_id", 0)),
        )

    def w_uzyciu(self, cisza, teraz=None) -> bool:
        return bool(_most().zadanie(
            "wejscie_w_uzyciu", wejscie_id=self._id, cisza=float(cisza), teraz=teraz
        ))

    def polecenie(self, polecenie, pid=None):
        return _most().zadanie(
            "wejscie_polecenie", wejscie_id=self._id, p=polecenie, pid=pid
        )

    def stan(self):
        return _most().zadanie("wejscie_stan", wejscie_id=self._id)

    def obsluz_ster(self, *_a, **_k):
        raise RuntimeError("kanały uruchamia natywny styk (uruchom_serwery)")

    def obsluz_cua(self, *_a, **_k):
        raise RuntimeError("kanały uruchamia natywny styk (uruchom_serwery)")


class _Wzor:
    def match(self, tekst):
        return bool(_most().zadanie("wzor_grupy", tekst=str(tekst)))


class _ModulWejscia:
    WejscieNatywne = WejscieNatywne
    SesjaNatywna = SesjaNatywna
    KARTA = "notifications/jarvo/karta"
    zasady = None
    wejscie = type("_WejscieModul", (), {"WZOR_GRUPY": _Wzor()})()


wejscie_natywne = _ModulWejscia()


class _PathProxy:
    @staticmethod
    def home():
        return Path.home()


class Usluga:
    def __init__(self, u, *, program, okno, strona_testowa=None, port_panelu=9119, port_proxy=0,
                 zastap=False) -> None:
        dane = {k: str(getattr(u, k)) for k in ("root", "program", "dane", "stan", "logi", "cache", "build")}
        wynik = _most().zadanie("usluga_nowy", u=dane, program=str(program), okno=bool(okno))
        self._id = int(wynik["id"])
        self.k = {k: Path(v) for k, v in wynik["katalogi"].items()}
        self._offset = time.monotonic() - float(wynik["czas"])
        self._sterownik = None
        self._wejscie = None

    @property
    def sterownik(self):
        return self._sterownik

    @sterownik.setter
    def sterownik(self, value) -> None:
        self._sterownik = value

    @property
    def wejscie(self):
        return self._wejscie

    @wejscie.setter
    def wejscie(self, value) -> None:
        self._wejscie = value

    @property
    def postoj(self):
        return _most().zadanie("usluga_pole", id=self._id, pole="postoj")

    def _env_przegladarki(self):
        return _most().zadanie(
            "usluga_env_przegladarki",
            id=self._id,
            env={k: str(v) for k, v in os.environ.items()},
        )

    def _slad_raportow_awarii(self) -> None:
        dom = str(usluga.Path.home())
        _most().zadanie(
            "usluga_slad_raportow",
            id=self._id,
            dom=dom,
            env={k: str(v) for k, v in os.environ.items()},
        )

    def _zapisz_stan(self) -> None:
        pass

    def _postoj(self, teraz) -> None:
        st = self._sterownik
        podglad = bool(getattr(st, "podglad_wlaczony", False)) if st is not None else False
        przy = bool(getattr(st, "przy_oknie", False)) if st is not None else False
        wej_id = getattr(self._wejscie, "_id", None)
        wynik = _most().zadanie(
            "usluga_postoj",
            id=self._id,
            teraz=float(teraz) - self._offset,
            wejscie_id=wej_id,
            podglad_wlaczony=podglad,
            przy_oknie=przy,
        )
        if int(wynik.get("ile", 0)) > 0 and st is not None:
            cb = getattr(st, "_zaparkuj_callback", None)
            if callable(cb):
                cb()


class _ModulUslugi:
    Path = _PathProxy
    Usluga = Usluga

    def __getattr__(self, name: str):
        if name in ("POSTOJ_PO", "CO_ILE_FOKUS", "CISZA_SESJI", "PORT_PANELU"):
            return _stale()[name]
        raise AttributeError(name)


usluga = _ModulUslugi()


class _ModulPrzegladarki:
    def flagi(self, profil, port_proxy=None, okno=False, **kw):
        return _most().zadanie(
            "przegladarka_flagi", profil=str(profil), port_proxy=port_proxy, okno=bool(okno)
        )


przegladarka = _ModulPrzegladarki()


class _BramkaProby:
    def __init__(self) -> None:
        self.komputer_dostepny = lambda: False

    def obudz(self, root) -> bool:
        return bool(_most().zadanie("bramka_obudz", root=str(root)))


def bramka_proby() -> _BramkaProby:
    global _bramka_aktywna
    obj = _BramkaProby()
    _bramka_aktywna = obj
    return obj


_wtyczka_n = 0


def _zaladuj_wtyczke():
    global _wtyczka_n
    _wtyczka_n += 1
    sciezka = _REPO / "komputer" / "plugin" / "__init__.py"
    spec = importlib.util.spec_from_file_location(f"jarvo_test_wtyczka_natywna_{_wtyczka_n}", sciezka)
    modul = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(modul)
    return modul


class _Wtyczka:
    def __init__(self) -> None:
        if not os.environ.get("JARVO_KOMPUTER_BIN", "").strip():
            os.environ["JARVO_KOMPUTER_BIN"] = str(binarka())
        self._id = 1
        self._ster = None
        self._obudz = None
        self._shim = _zaladuj_wtyczke()
        _rejestruj(_wtyczki, self._id, self)

    def __getattr__(self, name: str):
        if name in ("_id", "_ster", "_obudz", "_shim"):
            raise AttributeError(name)
        return getattr(self._shim, name)

    def obsluz(self, args, **kontekst):
        if self._ster is not None or self._obudz is not None:
            global _wtyczka_aktywna
            _wtyczka_aktywna = self
            try:
                wynik = _most().zadanie(
                    "wtyczka_proba_stan",
                    args=args,
                    env={k: str(v) for k, v in os.environ.items()},
                )
            finally:
                _wtyczka_aktywna = None
            return json.dumps(wynik, ensure_ascii=False)
        return self._shim.obsluz(args, **kontekst)


def wtyczka() -> _Wtyczka:
    return _Wtyczka()
