"""Wspólny styk ABI dla haków ładowanych przez Hermesa."""
from __future__ import annotations

import ctypes as c
import json
import os
import sysconfig
from collections.abc import Callable, Mapping
from pathlib import Path, PurePath
from typing import Any

_odpowiedz = c.CFUNCTYPE(c.c_void_p, c.c_char_p)


def _biblioteka() -> str:
    katalog = Path(__file__).resolve().parent
    if os.name != "nt":
        return str(katalog / "jarvo_rdzen.abi3.so")
    x64 = katalog / "jarvo_rdzen-x64.pyd"        # komputer ARM64 z programami mowy na Pythonie x64
    return str(x64 if sysconfig.get_platform() == "win-amd64" and x64.is_file() else katalog / "jarvo_rdzen.pyd")


_modul = c.CDLL(_biblioteka())
_hak = _modul.jarvo_hak
_hak.argtypes = (c.c_char_p, _odpowiedz)
_hak.restype = c.c_void_p
_zwolnij = _modul.jarvo_zwolnij
_zwolnij.argtypes = (c.c_void_p,)
_zwolnij.restype = None


def _typ(wartosc):
    if isinstance(wartosc, PurePath):
        return str(wartosc)
    if isinstance(wartosc, (set, frozenset)):
        return list(wartosc)
    metoda = getattr(wartosc, "__jarvo_json__", None)
    if metoda is not None:
        return metoda()
    raise TypeError(f"Typ spoza interfejsu wtyczki: {type(wartosc).__name__}")


def _json(wartosc: Any, zamiana=None) -> bytes:
    tekst = json.dumps(wartosc, ensure_ascii=False, separators=(',', ':'), allow_nan=False, default=_typ)
    try:
        dane = tekst.encode('utf-8')
    except UnicodeEncodeError:
        if zamiana is None:
            raise
        # str CPythona może zawierać samotną połówkę pary UTF-16. Na czas
        # wywołania przypisz jej jeden wolny znak prywatny, bez utraty pozycji.
        if any(chr(k) in tekst for k in zamiana):
            raise
        zajete = set(tekst)
        znaki = (i for i in range(0xf0000, 0xffffe) if i not in zamiana and chr(i) not in zajete)
        odwrotna = {v: k for k, v in zamiana.items()}
        for ch in zajete:
            kod = ord(ch)
            if 0xd800 <= kod <= 0xdfff and kod not in odwrotna:
                znak = next(znaki)
                odwrotna[kod] = znak
                zamiana[znak] = kod
        return tekst.translate(odwrotna).encode()
    if zamiana and any(chr(k) in tekst for k in zamiana):
        raise UnicodeError("Kolizja znaków w wywołaniu zwrotnym")
    return dane


def wywolaj(hermes: Mapping[str, Callable], nazwa: str, *args: Any) -> Any:
    # Właścicielem odpowiedzi zwrotnej jest to wywołanie haka. Rust czyta ją
    # synchronicznie, przed następnym wywołaniem zwrotnym na tym samym stosie.
    bufor = blad = None
    zamiana = {}

    def odczytaj(dane):
        return json.loads(dane.decode().translate(zamiana) if zamiana else dane)

    @_odpowiedz
    def funkcja(dane):
        nonlocal bufor, blad
        try:
            operacja, argumenty = odczytaj(dane)
            if operacja == "surogaty":
                tekst = argumenty[0]
                wynik = list(tekst.encode("utf-8", "surrogatepass")) if any(
                    0xd800 <= ord(ch) <= 0xdfff for ch in tekst) else None
            else:
                wynik = hermes[operacja](*argumenty)
            bufor = c.c_char_p(_json(wynik, zamiana))
            return c.cast(bufor, c.c_void_p).value
        except BaseException as e:
            # ctypes nie przenosi wyjątków przez ABI. Wskaźnik NULL to błąd,
            # nie wynik JSON null oznaczający zgodę na kontynuację.
            blad = e
            return None

    adres = _hak(_json((nazwa, args), zamiana), funkcja)
    try:
        if blad is not None and (not adres or not nazwa.startswith(("wiedza.", "pulpit.", "mowa.", "strumien.")) or not isinstance(blad, Exception)):
            raise blad
        if not adres:
            raise RuntimeError(f'Niepowodzenie haka {nazwa}')
        return odczytaj(c.string_at(adres))
    finally:
        if adres:
            _zwolnij(adres)


def _wywolaj_wtyczke(hermes: Mapping[str, Callable], prefiks: str, operacja: str, dane: dict) -> Any:
    ok, wynik = wywolaj(hermes, prefiks + operacja, dane)
    if ok:
        return wynik
    rodzaj, opis = wynik
    blad = {"ValueError": ValueError, "FileNotFoundError": FileNotFoundError, "KeyError": KeyError,
            "AttributeError": AttributeError, "TypeError": TypeError, "IndexError": IndexError,
            "PermissionError": PermissionError, "OSError": OSError,
            "TimeoutError": TimeoutError}.get(rodzaj, RuntimeError)
    raise blad(opis)


def wiedza(hermes: Mapping[str, Callable], operacja: str, /, **dane):
    return _wywolaj_wtyczke(hermes, "wiedza.", operacja, dane)


def pulpit(hermes: Mapping[str, Callable], operacja: str, /, **dane):
    return _wywolaj_wtyczke(hermes, "pulpit.", operacja, dane)


def mowa(operacja: str, /, **dane):
    return _wywolaj_wtyczke({}, "mowa.", operacja, dane)


def strumien(operacja: str, /, **dane):
    return _wywolaj_wtyczke({}, "strumien.", operacja, dane)
