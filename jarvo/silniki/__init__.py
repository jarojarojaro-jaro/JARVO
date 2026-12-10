"""Silniki tury rozmowy panelu: omp (domyślny, `sesje_omp.Rpc`) i silniki jednej tury (grok). Etap 1 projektu
zamiany silnika: obcy silnik udaje obiekt `Rpc` i nadaje zdarzenia we wspólnym słowniku omp."""
from __future__ import annotations


class Silnik:
    """Powierzchnia procesu tury, którą znają `Sesja` i `Tura` (dziś `Rpc`)."""
    nazwa = "?"
    dopiski = False              # steer w trakcie tury
    straz_limitu = False         # `omp usage` ma sens tylko dla omp
    pid: int | None = None
    od: float = 0.0

    def wyslij(self, typ: str, **pola) -> str:
        raise NotImplementedError

    def nastepne(self, czas: float) -> dict | None:
        raise NotImplementedError

    def sygnal(self, sig: int, kto: str, dlaczego: str) -> None:
        raise NotImplementedError

    def kod(self) -> int:
        raise NotImplementedError

    def bledy(self) -> str:
        return ""

    def zamknij(self, szybko: bool = False, dlaczego: str = "") -> None:
        raise NotImplementedError

    def linia_modelu(self) -> str:
        return ""

    def limit(self, blad: str) -> float | None:    # obce silniki w wersji 1: bez samoczynnej pauzy
        return None


def _grok():
    from .grok import Grok
    return Grok


def _agy():
    from .agy import Agy
    return Agy


REJESTR = {"grok": _grok, "agy": _agy}        # nazwa → funkcja dająca klasę (import dopiero przy użyciu)


def rdzen():
    """Moduł hq/plugin/omp_sesje.py w tej samej kopii, którą trzyma sesje_omp."""
    from .. import sesje_omp
    return sesje_omp.rdzen


def wybierz(w, nazwa: str | None = None):
    """Klasa procesu tury: `nazwa` albo wybór skrzynki (silnik.json); omp i nieznany silnik = `sesje_omp.Rpc`."""
    nazwa = nazwa or rdzen().silnik_skrzynki(w)["silnik"]
    if nazwa in REJESTR:
        return REJESTR[nazwa]()
    from .. import sesje_omp
    return sesje_omp.Rpc
