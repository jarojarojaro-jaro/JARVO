"""Typy biblioteki skarbca dla Hermesa i wejście CLI. Indeks jest własnością modułu natywnego."""
from __future__ import annotations

import array
import importlib.util
import os
import re
import sys
from pathlib import Path

_repo = os.environ.get('JARVO_REPO') or str(Path(__file__).resolve().parents[1])
if _repo not in sys.path:
    sys.path.append(_repo)
from jarvo.wtyczki import wiedza


def _sk(op, **args):
    return wiedza({}, 'sk.' + op, **args)


def _ix(op, **args):
    return wiedza({}, 'ix.' + op, **args)


def _stale():
    for nazwa, wartosc in _sk('stale').items():
        if nazwa in ('TYPY', 'STATUSY'):
            wartosc = frozenset(wartosc)
        elif nazwa in ('POZA_WYSZUKIWANIEM', 'SILNIKI', 'KOMPILACJA_NOC', 'KOLEJNOSC_TOZSAMOSCI'):
            wartosc = tuple(wartosc)
        elif nazwa in ('DATA_RE', 'GEN_RE', 'LINK_RE', 'LISTA_RE', 'HUB_AGENTA_RE'):
            wartosc = re.compile(wartosc, re.S if nazwa in ('GEN_RE', 'LISTA_RE') else 0)
        globals()[nazwa] = wartosc


_stale()


def utf8_wyjscie():
    if os.name == 'nt':
        for f in (sys.stdout, sys.stderr):
            if hasattr(f, 'reconfigure'):
                f.reconfigure(encoding='utf-8', errors='replace')


def _wektory(op, klient, **args):
    nazwa = 'osadzacz' if op in ('odswiez_wektory', 'szukaj_wektorami') else 'wektory'
    if klient is None or isinstance(klient, KlientWektorow):
        args[nazwa] = klient
        return _ix(op, **args)

    def osadz(teksty, czas):
        wynik = klient.osadz(teksty) if czas is None else klient.osadz(teksty, czas_s=czas)
        return [list(w) for w in wynik] if wynik is not None else None

    args[nazwa] = {'hermes': True, 'model': klient.model, 'stan': getattr(klient, 'stan', None),
                   'ma_najblizsze': hasattr(klient, 'najblizsze')}
    return wiedza({'wektory_osadz': osadz, 'wektory_najblizsze': lambda *a: klient.najblizsze(*a)}, 'ix.' + op, **args)


class Indeks:
    def __init__(self, sk):
        self.sk = sk
        self._id = _ix('otworz', sk=sk)

    def __jarvo_json__(self):
        return self._id

    def zamknij(self):
        if getattr(self, '_id', None) is not None:
            _ix('zamknij', ix=self._id)
            self._id = None

    __del__ = zamknij

    @property
    def silnik(self):
        return _ix('silnik', ix=self)

    def odswiez(self, pelny=False):
        return _ix('odswiez', ix=self, pelny=pelny)

    def odswiez_przed_tura(self):
        return _ix('odswiez_przed_tura', ix=self)

    def porzadkuj_fts(self):
        return _ix('porzadkuj_fts', ix=self)

    @staticmethod
    def slowa(q):
        return _ix('slowa', q=q)

    @staticmethod
    def zapytanie(q):
        return _ix('zapytanie', q=q)

    def slowa_informacyjne(self, q, n=12):
        return _ix('slowa_informacyjne', ix=self, q=q, n=n)

    def rozszerz(self, q, zakres=()):
        return _ix('rozszerz', ix=self, q=q, zakres=zakres)

    def szukaj_wektorami(self, osadzacz, q, n=30, zakres=()):
        w = _wektory('szukaj_wektorami', osadzacz, ix=self, q=q, n=n, zakres=zakres)
        return None if w is None else list(map(tuple, w))

    def szukaj(self, q, limit=5, folder=None, agent=None, zrodla=False, wektory=None, silnik=None, zakres=()):
        return _wektory('szukaj', wektory, ix=self, q=q, limit=limit, folder=folder, agent=agent,
                        zrodla=zrodla, silnik=silnik, zakres=zakres)

    def odswiez_wektory(self, osadzacz, czas_s=None, przerwa_s=0.0):
        return _wektory('odswiez_wektory', osadzacz, ix=self, czas_s=czas_s, przerwa_s=przerwa_s)

    def notatki(self):
        return _ix('notatki', ix=self)

    def linki(self):
        return _ix('linki', ix=self)

    def wiersz_pliku(self, sciezka):
        return _ix('wiersz_pliku', ix=self, sciezka=sciezka)

    def streszczenia(self):
        return _ix('streszczenia', ix=self)

    def policz(self, tabela):
        return _ix('policz', ix=self, tabela=tabela)

    def graf(self):
        return _ix('graf', ix=self)


class KlientWektorow:
    def __init__(self, stan, czas_s=0.3):
        self._id = _ix('klient.otworz', stan=stan, czas_s=czas_s)
        self.stan = Path(_ix('klient.stan', klient=self._id))

    def __jarvo_json__(self):
        return self._id

    def __del__(self):
        if hasattr(self, '_id'):
            _ix('klient.zamknij', klient=self._id)

    @property
    def model(self):
        return _ix('klient.model', klient=self)

    @model.setter
    def model(self, wartosc):
        _ix('klient.ustaw_model', klient=self, model=wartosc)

    @property
    def blad(self):
        return _ix('klient.blad', klient=self)

    def _ustaw_token(self, wartosc):
        _ix('klient.ustaw_token', klient=self, token=wartosc)

    token = property(fset=_ustaw_token)

    @property
    def dostepny(self):
        return _ix('klient.dostepny', klient=self)

    def zdrowie(self, czas_s=None):
        return _ix('klient.zdrowie', klient=self, czas_s=czas_s)

    def osadz(self, teksty, czas_s=None):
        w = _ix('klient.osadz', klient=self, teksty=teksty, czas_s=czas_s)
        return None if w is None else [array.array('f', a) for a in w]

    def najblizsze(self, teksty, n, zakres=(), czas_s=None):
        w = _ix('klient.najblizsze', klient=self, teksty=teksty, n=n, zakres=zakres, czas_s=czas_s)
        return None if w is None else list(map(tuple, w))

    def _zapytaj(self, metoda, sciezka, cialo=None, czas_s=None):
        return _ix('klient._zapytaj', klient=self, metoda=metoda, sciezka=sciezka, cialo=cialo, czas_s=czas_s)


# Nazwy argumentów biblioteki. Wartości domyślne i walidacja należą do Rusta.


def main(argv=None):
    utf8_wyjscie()
    model = None

    def wywolaj(system, user, max_tokens):
        nonlocal model
        if model is None:
            spec = importlib.util.spec_from_file_location('jarvo_kompilacja', Path(__file__).with_name('kompilacja.py'))
            mod = importlib.util.module_from_spec(spec)
            spec.loader.exec_module(mod)
            model = mod._Hermes(mod.model_profilu(os.environ.get('JARVO_WIEDZA_PROFIL') or 'jarvo', max_tokens))
        return model.wywolaj(system, user, max_tokens)

    return wiedza({'model': wywolaj}, 'main', argv=sys.argv[1:] if argv is None else argv)


if __name__ == '__main__':
    sys.exit(main())
