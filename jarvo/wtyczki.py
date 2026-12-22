"""Wspólny styk ABI dla haków ładowanych przez Hermesa."""
from __future__ import annotations

import ctypes as c
import json
from collections.abc import Callable, Mapping
from pathlib import PurePath
from typing import Any

from . import jarvo_rdzen

_odpowiedz = c.CFUNCTYPE(c.c_void_p, c.c_char_p)
_modul = c.CDLL(jarvo_rdzen.__file__)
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
        if blad is not None and (not adres or not (nazwa.startswith("wiedza.") or nazwa.startswith("sesje.") or nazwa.startswith("pulpit.")) or not isinstance(blad, Exception)):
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


def sesje(hermes: Mapping[str, Callable], operacja: str, /, **dane):
    return _wywolaj_wtyczke(hermes, "sesje.", operacja, dane)


def pulpit(hermes: Mapping[str, Callable], operacja: str, /, **dane):
    return _wywolaj_wtyczke(hermes, "pulpit.", operacja, dane)


# Bezpośrednie C ABI dla gorącej ścieżki wtyczki `jarvo-sesje` (bez JSON i bez CFUNCTYPE).
_modul.jarvo_sesje_bajty_zwolnij.argtypes = (c.c_void_p, c.c_size_t)
_modul.jarvo_sesje_bajty_zwolnij.restype = None
_modul.jarvo_sesje_arg_utworz.argtypes = ()
_modul.jarvo_sesje_arg_utworz.restype = c.c_uint64
_modul.jarvo_sesje_arg_karm.argtypes = (c.c_uint64, c.c_char_p, c.c_size_t, c.POINTER(c.c_size_t), c.POINTER(c.c_uint8))
_modul.jarvo_sesje_arg_karm.restype = c.c_void_p
_modul.jarvo_sesje_arg_karm_do.argtypes = (
    c.c_uint64, c.c_char_p, c.c_size_t, c.c_void_p, c.c_size_t, c.POINTER(c.c_size_t),
)
_modul.jarvo_sesje_arg_karm_do.restype = c.c_void_p
_modul.jarvo_sesje_arg_sciezka.argtypes = (c.c_uint64, c.POINTER(c.c_size_t), c.POINTER(c.c_uint8))
_modul.jarvo_sesje_arg_sciezka.restype = c.c_void_p
_modul.jarvo_sesje_arg_zwolnij.argtypes = (c.c_uint64,)
_modul.jarvo_sesje_arg_zwolnij.restype = None
_modul.jarvo_sesje_utworz.argtypes = (c.c_int64, c.POINTER(c.c_double))
_modul.jarvo_sesje_utworz.restype = c.c_uint64
_modul.jarvo_sesje_karm.argtypes = (c.c_uint64, c.c_char_p, c.c_size_t, c.POINTER(c.c_size_t))
_modul.jarvo_sesje_karm.restype = c.c_void_p
_modul.jarvo_sesje_potwierdz_petle.argtypes = (
    c.c_uint64, c.c_uint8, c.c_double, c.c_double, c.c_char_p, c.c_size_t, c.c_uint8, c.POINTER(c.c_size_t),
)
_modul.jarvo_sesje_potwierdz_petle.restype = c.c_void_p
_modul.jarvo_sesje_zakoncz.argtypes = (c.c_uint64, c.c_double, c.c_double, c.POINTER(c.c_size_t))
_modul.jarvo_sesje_zakoncz.restype = c.c_void_p
_modul.jarvo_sesje_zwolnij.argtypes = (c.c_uint64,)
_modul.jarvo_sesje_zwolnij.restype = None
_modul.jarvo_sesje_aktywne.argtypes = (c.POINTER(c.c_size_t), c.POINTER(c.c_size_t))
_modul.jarvo_sesje_aktywne.restype = None


def sesje_abi():
    """Zwraca moduł C ABI z funkcjami `jarvo_sesje_*` dla cienkiego styku `sesje/plugin/__init__.py`."""
    return _modul
