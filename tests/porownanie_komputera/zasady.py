"""Cienki styk testow zasad CDP Komputera z programem Rust (feature `proby`, tryb `proba-zasady`).

Caly rdzen zasad, zasady natywne, sterownik i wejscie sa w Ruszczu (`crate::zasady`,
`jarvo_rdzen::infra_zasady`, `crate::sterownik`, `crate::wejscie`); ten modul tylko przekazuje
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
        [str(binarka), "proba-zasady"],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=None,
        text=True,
        encoding="utf-8",
        bufsize=1,
    )


class _Most:
    """Jeden proces `proba-zasady`: zadania w jedna strone, pytania Rust do Pythona w druga."""

    def __init__(self) -> None:
        self._proces = _uruchom()
        self._zapis = threading.Lock()
        self._stan = threading.Lock()
        self._oczekujace: dict[int, dict] = {}
        self._nastepne_id = 1
        self._zamkniety = False
        self._czytnik = threading.Thread(
            target=self._czytaj, name="proba-zasady-czytnik", daemon=True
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
                oczekiwanie["blad"] = ("RuntimeError", "styk testowy zasad zakonczony")
            oczekiwanie["zdarzenie"].set()

    def zadanie(self, op: str, **argumenty: object) -> object:
        with self._stan:
            if self._zamkniety:
                raise RuntimeError("styk testowy zasad zamkniety")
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
            raise RuntimeError("styk testowy zasad: brak zapisu")
        if not oczekiwanie["zdarzenie"].wait(timeout=120):
            with self._stan:
                self._oczekujace.pop(ident, None)
            raise RuntimeError(f"styk testowy zasad: brak odpowiedzi na {op}")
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
            wynik = _wykonaj_pytanie(wiadomosc)
            odpowiedz = {"typ": "odpowiedz", "id": ident, "wynik": wynik}
        except BaseException as e:  # noqa: BLE001 - blad wraca do Rust jako brak wyniku
            odpowiedz = {
                "typ": "odpowiedz",
                "id": ident,
                "blad": f"{type(e).__name__}: {e}",
            }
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


_ctx_lock = threading.Lock()
_ctx_nastepne = 1
_ctx_obiekty: dict[int, object] = {}


def _zarejestruj_ctx(ctx: object) -> int:
    global _ctx_nastepne
    with _ctx_lock:
        ident = _ctx_nastepne
        _ctx_nastepne += 1
        _ctx_obiekty[ident] = ctx
    return ident


def _wyrejestruj_ctx(ident: int) -> None:
    with _ctx_lock:
        _ctx_obiekty.pop(ident, None)


def _ctx_z_id(ident: int) -> object:
    with _ctx_lock:
        return _ctx_obiekty[ident]


_wejscia_lock = threading.Lock()
_wejscia_obiekty: dict[int, object] = {}


def _zarejestruj_wejscie(ident: int, wej: object) -> None:
    with _wejscia_lock:
        _wejscia_obiekty[ident] = wej


def _wejscie_z_id(ident: int) -> object:
    with _wejscia_lock:
        return _wejscia_obiekty[ident]


def _wykonaj_pytanie_ctx(wiadomosc: dict) -> object:
    ctx = _ctx_z_id(int(wiadomosc["ctx_id"]))
    metoda = wiadomosc.get("metoda")
    if metoda == "wstrzymane":
        return bool(getattr(ctx, "wstrzymane"))
    if metoda == "powod_pauzy":
        return str(getattr(ctx, "powod_pauzy", "") or "")
    if metoda == "zgody":
        funkcja = getattr(ctx, "zgody", None)
        if not callable(funkcja):
            return []
        wynik = funkcja()
        return [] if not wynik else [str(x) for x in wynik]
    if metoda == "cel":
        funkcja = getattr(ctx, "cel", None)
        if not callable(funkcja):
            return None
        return funkcja(wiadomosc.get("nazwa", ""), wiadomosc.get("args"))
    if metoda == "fokus":
        funkcja = getattr(ctx, "fokus", None)
        if not callable(funkcja):
            return None
        return funkcja(wiadomosc.get("args"))
    if metoda == "program":
        funkcja = getattr(ctx, "program", None)
        if not callable(funkcja):
            return ""
        return str(funkcja(int(wiadomosc["pid"])))
    if metoda == "aktywne_okno":
        funkcja = getattr(ctx, "aktywne_okno", None)
        if not callable(funkcja):
            return None
        wynik = funkcja()
        return None if wynik is None else int(wynik)
    if metoda == "pid_okna":
        funkcja = getattr(ctx, "pid_okna", None)
        if not callable(funkcja):
            return None
        wynik = funkcja(int(wiadomosc["okno"]))
        return None if wynik is None else int(wynik)
    if metoda == "weryfikacja":
        funkcja = getattr(ctx, "weryfikacja", None)
        if not callable(funkcja):
            return None
        wynik = funkcja(wiadomosc.get("args"))
        if wynik is None:
            return None
        strona, proby, nieudana = wynik
        return [str(strona), int(proby), bool(nieudana)]
    return None


def _wykonaj_pytanie_sterownik(wiadomosc: dict) -> object:
    wej = _wejscie_z_id(int(wiadomosc["wejscie_id"]))
    sterownik = getattr(wej, "sterownik", None)
    if sterownik is None:
        return None
    metoda = wiadomosc.get("metoda")
    if metoda == "okno":
        okno = sterownik.okno(int(wiadomosc["nr"]))
        if okno is None:
            return None
        return {"url": str(getattr(okno, "url", ""))}
    if metoda == "aktywne_okno":
        wynik = sterownik.aktywne_okno()
        return None if wynik is None else int(wynik)
    if metoda == "jest_wzorzec":
        return bool(sterownik.jest_wzorzec(int(wiadomosc["nr"]), str(wiadomosc["wzorzec"])))
    return None


def _wykonaj_pytanie(wiadomosc: dict) -> object:
    op = wiadomosc.get("op")
    if op == "ctx":
        return _wykonaj_pytanie_ctx(wiadomosc)
    if op == "sterownik":
        return _wykonaj_pytanie_sterownik(wiadomosc)
    return None


class Werdykt:
    def __init__(self, decyzja: str, kod: str = "", powod: str = "", cel: str = "", dane=None) -> None:
        wynik = _most().zadanie(
            "werdykt",
            decyzja=decyzja,
            kod=kod,
            powod=powod,
            cel=cel,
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


def _ocen_z_ctx(op: str, nazwa: str, args: object, ctx: object) -> dict | None:
    ident = _zarejestruj_ctx(ctx)
    try:
        odpowiedz = _most().zadanie(
            op,
            ctx_id=ident,
            nazwa=nazwa,
            args=args,
            proba_weryfikacji=getattr(ctx, "proba_weryfikacji", None),
        )
    finally:
        _wyrejestruj_ctx(ident)
    if "proba_weryfikacji" in odpowiedz:
        nowa = odpowiedz["proba_weryfikacji"]
        if hasattr(ctx, "proba_weryfikacji") or nowa is not None:
            ctx.proba_weryfikacji = nowa
    return odpowiedz.get("werdykt")


class _Sterownik:
    @staticmethod
    def _opis_paska() -> dict:
        return _most().zadanie("opis_paska")


class _ModulSterownika:
    Sterownik = _Sterownik

    def rola_zasad(self, rola_cdp: str, typ: str = "") -> str:
        return str(_most().zadanie("rola_zasad", rola=rola_cdp, typ_pola=typ))

    def adres_z_paska(self, tekst: str) -> str | None:
        return _most().zadanie("adres_z_paska", tekst=tekst)

    def __getattr__(self, nazwa: str) -> object:
        if nazwa == "PASEK":
            return _stale()["PASEK"]
        raise AttributeError(nazwa)


class _ModulZasad:
    Werdykt = Werdykt

    def ocen(self, nazwa: str, args: object, ctx: object) -> Werdykt:
        wynik = _ocen_z_ctx("rdzen_ocen", nazwa, args, ctx)
        return Werdykt._z_odpowiedzi(wynik)

    def wynik_odmowy(self, w: Werdykt) -> dict:
        return _most().zadanie("wynik_odmowy", werdykt=w._dane())

    def __getattr__(self, nazwa: str) -> object:
        if nazwa in ("TAK", "ODMOWA", "CZLOWIEK", "WSTRZYMANE", "PROGRAM_PRZEGLADARKI", "NIEZNANY"):
            return _stale()[nazwa]
        if nazwa == "ROLE_HASLA":
            return frozenset(_stale()["ROLE_HASLA"])
        if nazwa == "ROLE_DZIALANIA":
            return frozenset(_stale()["ROLE_DZIALANIA"])
        raise AttributeError(nazwa)


_ZASADY = _ModulZasad()


class _ModulZasadNatywnych:
    @property
    def zasady(self) -> _ModulZasad:
        return _ZASADY

    def ocen(self, nazwa: str, args: object, ctx: object) -> Werdykt | None:
        wynik = _ocen_z_ctx("natywne_ocen", nazwa, args, ctx)
        return None if wynik is None else Werdykt._z_odpowiedzi(wynik)

    def weryfikacja_czlowieka(self, el: object) -> bool:
        return bool(_most().zadanie("weryfikacja_czlowieka", el=el))

    def nieudana_weryfikacja(self, tekst: str) -> bool:
        return bool(_most().zadanie("nieudana_weryfikacja", tekst=tekst))

    def strona(self, adres: str) -> str:
        return str(_most().zadanie("strona", adres=adres))

    def __getattr__(self, nazwa: str) -> object:
        if nazwa == "WERYFIKACJA_NIEUDANA":
            return _stale()["WERYFIKACJA_NIEUDANA"]
        raise AttributeError(nazwa)


class _KontekstSesji:
    """Domyslny kontekst sesji testowej: weryfikacja przez prawdziwe wejscie w Ruszczu."""

    def __init__(self, sesja_id: int) -> None:
        self._sesja_id = sesja_id
        self.proba_weryfikacji: str | None = None

    def weryfikacja(self, args: dict) -> tuple[str, int, bool]:
        wynik = _most().zadanie("sesja_weryfikacja", sesja_id=self._sesja_id, args=args)
        return (str(wynik[0]), int(wynik[1]), bool(wynik[2]))


class _WejscieNatywne:
    def __init__(self, katalog_danych: Path, token: str,
                 polecenie_uslugi=None, kanban: Path | None = None) -> None:
        self.sterownik = None
        self._id = int(_most().zadanie(
            "wejscie_nowy",
            katalog=str(katalog_danych),
            token=str(token),
            kanban=None if kanban is None else str(kanban),
        ))
        _zarejestruj_wejscie(self._id, self)


class _SesjaNatywna:
    def __init__(self, strumien: object, wej: _WejscieNatywne) -> None:
        self.gniazdo = strumien
        self.wejscie = wej
        self._id = int(_most().zadanie("sesja_nowa", wejscie_id=wej._id))
        self.ctx: object = _KontekstSesji(self._id)

    def _karta(self, params: object) -> None:
        _most().zadanie("sesja_karta", sesja_id=self._id, params=params)

    def _ocen_zasad(self, nazwa: str, args: object) -> Werdykt:
        if isinstance(self.ctx, _KontekstSesji):
            odpowiedz = _most().zadanie(
                "sesja_ocen_zasad",
                sesja_id=self._id,
                nazwa=nazwa,
                args=args,
                ctx_id=None,
                proba_weryfikacji=self.ctx.proba_weryfikacji,
            )
            if "proba_weryfikacji" in odpowiedz:
                self.ctx.proba_weryfikacji = odpowiedz["proba_weryfikacji"]
        else:
            ident = _zarejestruj_ctx(self.ctx)
            try:
                odpowiedz = _most().zadanie(
                    "sesja_ocen_zasad",
                    sesja_id=self._id,
                    nazwa=nazwa,
                    args=args,
                    ctx_id=ident,
                    proba_weryfikacji=getattr(self.ctx, "proba_weryfikacji", None),
                )
            finally:
                _wyrejestruj_ctx(ident)
            if "proba_weryfikacji" in odpowiedz:
                nowa = odpowiedz["proba_weryfikacji"]
                if hasattr(self.ctx, "proba_weryfikacji") or nowa is not None:
                    self.ctx.proba_weryfikacji = nowa
        wynik = odpowiedz.get("werdykt")
        return Werdykt._z_odpowiedzi(wynik)

    def _zapisz(self, nazwa: str, args: object, w: Werdykt) -> None:
        werdykt = w._dane() if hasattr(w, "_dane") else w
        ident = None
        if not isinstance(self.ctx, _KontekstSesji):
            ident = _zarejestruj_ctx(self.ctx)
        try:
            odpowiedz = _most().zadanie(
                "sesja_zapisz",
                sesja_id=self._id,
                nazwa=nazwa,
                args=args,
                werdykt=werdykt,
                ctx_id=ident,
                proba_weryfikacji=getattr(self.ctx, "proba_weryfikacji", None),
            )
        finally:
            if ident is not None:
                _wyrejestruj_ctx(ident)
        nowa = odpowiedz.get("proba_weryfikacji")
        if hasattr(self.ctx, "proba_weryfikacji") or nowa is not None:
            self.ctx.proba_weryfikacji = nowa


class _ModulWejscia:
    WejscieNatywne = _WejscieNatywne
    SesjaNatywna = _SesjaNatywna


sterownik_cdp = _ModulSterownika()
zasady_natywne = _ModulZasadNatywnych()
wejscie_natywne = _ModulWejscia()
