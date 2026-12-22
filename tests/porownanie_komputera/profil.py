"""Cienki styk testów przeglądarki Komputera z programem Rust (feature `proby`, tryb `proba-profil`).

Cały kod flag, profilu, pobranych plików, marek, drogi myszy i sterownika jest w
`rust/jarvo-komputer/src/{przegladarka,sterownik}.rs`; ten moduł tylko przekazuje wywołania, dane
wstrzyknięte w teście (LINUX, gpu_linux, los, atrapa CDP) i odpowiedzi przez protokół JSON na stdin/stdout.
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
        [str(binarka), "proba-profil"],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=None,
        text=True,
        encoding="utf-8",
        bufsize=1,
    )


class _Most:
    """Jeden proces `proba-profil`: zadania i odpowiedzi po jednej linii JSON."""

    def __init__(self) -> None:
        self._proces = _uruchom()
        self._zapis = threading.Lock()
        self._stan = threading.Lock()
        self._oczekujace: dict[int, dict] = {}
        self._nastepne_id = 1
        self._zamkniety = False
        self._czytnik = threading.Thread(
            target=self._czytaj, name="proba-profil-czytnik", daemon=True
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
                oczekiwanie["blad"] = ("RuntimeError", "styk testowy przeglądarki zakończony")
            oczekiwanie["zdarzenie"].set()

    def zadanie(self, op: str, **argumenty: object) -> object:
        with self._stan:
            if self._zamkniety:
                raise RuntimeError("styk testowy przeglądarki zamknięty")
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
            raise RuntimeError("styk testowy przeglądarki: brak zapisu")
        if not oczekiwanie["zdarzenie"].wait(timeout=120):
            with self._stan:
                self._oczekujace.pop(ident, None)
            raise RuntimeError(f"styk testowy przeglądarki: brak odpowiedzi na {op}")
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


_STALE_CACHE: dict[str, object] | None = None


def _stale() -> dict[str, object]:
    global _STALE_CACHE
    if _STALE_CACHE is None:
        _STALE_CACHE = _most().zadanie("stale")
    return _STALE_CACHE


class _Random:
    def __init__(self, seed: int = 0) -> None:
        self._stan = int(seed) & ((1 << 64) - 1)


class _RandomModul:
    Random = _Random


class _Okno:
    def __init__(self, nr: int, target_id: str, sesja: str) -> None:
        self.nr = int(nr)
        self.target_id = str(target_id)
        self.sesja = str(sesja)
        self.mysz: tuple[float, float] | None = None


class _Przegladarka:
    def __getattr__(self, nazwa: str) -> object:
        if nazwa in ("LINUX", "WINDOWS", "MACOS", "MYSZ_W_TLE", "EKRAN"):
            wartosc = _stale()[nazwa]
            if nazwa == "EKRAN":
                wartosc = (float(wartosc[0]), float(wartosc[1]))
            setattr(self, nazwa, wartosc)
            return wartosc
        raise AttributeError(f"moduł {__name__!r} nie ma atrybutu {nazwa!r}")

    def brak_piaskownicy(self, log):
        return _most().zadanie("brak_piaskownicy", log=str(log))

    def limit_cpu(self, otoczenie=None, *, znajdz=None):
        return _most().zadanie("limit_cpu", env=otoczenie, bez_systemd=znajdz is not None and not znajdz("systemd-run"))

    def ogranicz_cpu(self, pid):
        return _most().zadanie("ogranicz_cpu", pid=pid)

    def gpu_linux(self) -> bool:
        return bool(_most().zadanie("gpu_linux"))

    def flagi(
        self,
        *,
        profil,
        port_proxy,
        okno: bool,
        ekran=None,
        bez_piaskownicy: bool = False,
        jezyk: str = "pl",
        emulacja: bool = False,
        program=None,
    ) -> list[str]:
        return list(
            _most().zadanie(
                "flagi",
                profil=str(profil),
                port_proxy=None if port_proxy is None else int(port_proxy),
                okno=bool(okno),
                ekran=None if ekran is None else [int(ekran[0]), int(ekran[1])],
                bez_piaskownicy=bool(bez_piaskownicy),
                jezyk=str(jezyk),
                emulacja=bool(emulacja),
                program=None if program is None else str(program),
                linux=bool(self.LINUX),
                gpu=bool(self.gpu_linux()),
            )
        )

    def user_agent(self, program) -> str | None:
        wynik = _most().zadanie(
            "user_agent", program=None if program is None else str(program)
        )
        return None if wynik is None else str(wynik)

    def przygotuj_profil(self, profil, pobrane) -> None:
        _most().zadanie(
            "przygotuj_profil", profil=str(profil), pobrane=str(pobrane)
        )

    def wykonywalny(self, nazwa: str) -> bool:
        return bool(_most().zadanie("wykonywalny", nazwa=str(nazwa)))

    def bezpieczna_nazwa(self, nazwa: str, katalog) -> str:
        return str(
            _most().zadanie(
                "bezpieczna_nazwa", nazwa=str(nazwa), katalog=str(katalog)
            )
        )

    def program(self, env=None, ustawienia=None) -> str | None:
        env_dane = (
            None
            if env is None
            else {str(k): ("" if v is None else str(v)) for k, v in env.items()}
        )
        ustawienia_dane = None if ustawienia is None else dict(ustawienia)
        wynik = _most().zadanie(
            "program", env=env_dane, ustawienia=ustawienia_dane
        )
        return None if wynik is None else str(wynik)

    def x64_w_emulacji(self, program, maszyna: str = "") -> bool:
        return bool(
            _most().zadanie(
                "x64_w_emulacji", program=str(program), maszyna=str(maszyna)
            )
        )


class _Sterownik:
    def __init__(self, b, *, pobrane, **kwargs) -> None:
        self._b = b
        self.pobrane = Path(pobrane)
        self.w_tle = kwargs.get("w_tle", True)
        self.strona_testowa = kwargs.get("strona_testowa")
        self.log = kwargs.get("log")
        self.wysylane = kwargs.get("wysylane")
        self.marka = kwargs.get("marka")
        self.sejf_kart = kwargs.get("sejf_kart")
        self.sejf_hasel = kwargs.get("sejf_hasel")

    def _mysz(
        self,
        okno,
        x: float,
        y: float,
        przycisk: str = "left",
        klikniecia: int = 1,
        mody: int = 0,
        cel=None,
    ) -> None:
        mysz = (
            None
            if okno.mysz is None
            else [float(okno.mysz[0]), float(okno.mysz[1])]
        )
        wynik = _most().zadanie(
            "sterownik_mysz",
            pobrane=str(self.pobrane),
            okno={
                "nr": int(okno.nr),
                "target_id": str(okno.target_id),
                "sesja": str(okno.sesja),
                "mysz": mysz,
            },
            x=float(x),
            y=float(y),
            przycisk=str(przycisk),
            klikniecia=int(klikniecia),
            mody=int(mody),
            cel=(
                None
                if cel is None
                else [
                    str(cel[0]),
                    int(cel[1]),
                    None if cel[2] is None else str(cel[2]),
                ]
            ),
        )
        okno.mysz = (
            None
            if wynik["mysz"] is None
            else (float(wynik["mysz"][0]), float(wynik["mysz"][1]))
        )
        zdarzenia = [
            (str(z[0]), float(z[1]), float(z[2]))
            for z in wynik.get("zdarzenia", [])
        ]
        if isinstance(getattr(self._b, "zdarzenia", None), list):
            self._b.zdarzenia[:] = zdarzenia
        else:
            self._b.zdarzenia = zdarzenia


class _SterownikCdp:
    random = _RandomModul()
    Okno = _Okno
    Sterownik = _Sterownik

    def __getattr__(self, nazwa: str) -> object:
        if nazwa == "CZAS_RUCHU":
            wartosc = float(_stale()["CZAS_RUCHU"])
            setattr(self, nazwa, wartosc)
            return wartosc
        raise AttributeError(f"moduł {__name__!r} nie ma atrybutu {nazwa!r}")

    def marki_chromium(self, pelna: str, marka: str | None = None):
        wynik = _most().zadanie(
            "marki_chromium",
            pelna=str(pelna),
            marka=None if marka is None else str(marka),
        )
        return (list(wynik[0]), list(wynik[1]))

    def droga_myszy(self, a, b, los=None):
        seed = None
        if los is not None:
            if isinstance(los, _Random):
                seed = int(los._stan)
            else:
                seed = int(getattr(los, "_stan", los))
        wynik = _most().zadanie(
            "droga_myszy",
            a=[float(a[0]), float(a[1])],
            b=[float(b[0]), float(b[1])],
            seed=seed,
        )
        if isinstance(los, _Random) and wynik.get("stan") is not None:
            los._stan = int(wynik["stan"])
        return [
            (float(x), float(y), float(p))
            for x, y, p in wynik["punkty"]
        ]


przegladarka = _Przegladarka()
sterownik_cdp = _SterownikCdp()
