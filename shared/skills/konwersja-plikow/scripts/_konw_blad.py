"""Błędy konwertera wspólne dla konwertuj.py i jego modułów `_konw_*`."""
from __future__ import annotations


class Blad(Exception):
    """Błąd konwersji z opisem dla człowieka."""


class Nie(Blad):
    """Plik jest dobry, ale ten silnik nie umie takiej odmiany: warto spróbować następnym."""
