"""Styk schematów: obiekty Path i krotki oraz odpowiedź narzędzia Hermesa."""
import json
from pathlib import Path

from jarvo.wtyczki import wiedza


def _schemat(nazwa, **args):
    return wiedza({}, 'schemat.' + nazwa, **args)


SCHEMA, MAX_ZNAKOW = _schemat('schema')


def rozmiar(svg):
    return tuple(_schemat('rozmiar', svg=svg))


def wymiary(svg):
    return tuple(_schemat('wymiary', svg=svg))


def strona(svg, w, h):
    return _schemat('strona', svg=svg, w=w, h=h)


def slug(tekst):
    return _schemat('slug', tekst=tekst)


def chromium():
    return _schemat('chromium')


def renderuj(svg, tytul, katalog, przegladarka=None):
    return Path(_schemat('renderuj', svg=svg, tytul=tytul, katalog=str(katalog), przegladarka=przegladarka))


def _pelny_png(plik):
    return _schemat('pelny_png', plik=str(plik))


def katalog_schematow(hermes_home=None):
    return Path(_schemat('katalog', home=str(hermes_home) if hermes_home else None))


def obsluz(args, hermes_home=None, **_):
    wynik = wiedza({}, 'schemat', home=str(hermes_home or ''), args=args)
    return json.dumps(wynik, ensure_ascii=False)
