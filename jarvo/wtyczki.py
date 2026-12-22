"""Wspólny styk ABI dla haków ładowanych przez Hermesa."""
from __future__ import annotations

import ctypes as c
import json
from collections.abc import Callable, Mapping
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


def _json(wartosc: Any) -> bytes:
    return json.dumps(wartosc, ensure_ascii=False, separators=(',', ':'), allow_nan=False).encode('utf-8', 'backslashreplace')


def wywolaj(hermes: Mapping[str, Callable], nazwa: str, *args: Any) -> Any:
    # Właścicielem odpowiedzi zwrotnej jest to wywołanie haka. Rust czyta ją
    # synchronicznie, przed następnym wywołaniem zwrotnym na tym samym stosie.
    bufor = blad = None

    @_odpowiedz
    def funkcja(dane):
        nonlocal bufor, blad
        try:
            operacja, argumenty = json.loads(dane)
            bufor = c.c_char_p(_json(hermes[operacja](*argumenty)))
            return c.cast(bufor, c.c_void_p).value
        except BaseException as e:
            # ctypes nie przenosi wyjątków przez ABI. Wskaźnik NULL to błąd,
            # nie wynik JSON null oznaczający zgodę na kontynuację.
            blad = e
            return None

    adres = _hak(_json((nazwa, args)), funkcja)
    try:
        if blad is not None:
            raise blad
        if not adres:
            raise RuntimeError(f'Niepowodzenie haka {nazwa}')
        return json.loads(c.string_at(adres))
    finally:
        if adres:
            _zwolnij(adres)
