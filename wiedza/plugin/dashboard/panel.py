"""Typy i funkcje API dashboardu Hermesa dla panelu wiedzy."""
from __future__ import annotations

import os
import sys
from pathlib import Path

if (repo := os.environ.get('JARVO_REPO')) and repo not in sys.path:
    sys.path.append(repo)
from jarvo.wtyczki import wiedza


def _zagrozenie(tekst, zakres):
    try:
        from tools.threat_patterns import first_threat_message
    except ImportError:
        return None
    return first_threat_message(tekst, scope=zakres)


_HERMES = {'first_threat_message': _zagrozenie}


def korzen_danych(hermes_home: str) -> Path:
    return Path(wiedza(_HERMES, 'korzen_danych', home=str(hermes_home)))


class BladPamieci(ValueError):
    def __init__(self, wynik):
        super().__init__(wynik['blad'])
        self.status = wynik['status']
        self.kod = wynik['kod']
        self.dane = wynik['dane']

    def jako_json(self):
        return {'blad': {'kod': self.kod, 'opis': str(self), **self.dane}}


class Panel:
    def __init__(self, skarbiec, stan, dane=None):
        self.skarbiec, self.stan = str(skarbiec), str(stan)
        self.dane = str(dane) if dane else None

    def _wywolaj(self, operacja, **args):
        wynik = wiedza(_HERMES, 'panel', skarbiec=self.skarbiec, stan=self.stan,
                       dane=self.dane, operacja=operacja, args=args)
        if isinstance(wynik, dict) and 'blad' in wynik and 'status' in wynik:
            raise BladPamieci(wynik)
        return wynik

    def note(self, sciezka):
        return self._wywolaj('note', sciezka=sciezka)

    def historia(self, sciezka, n=8):
        return self._wywolaj('historia', sciezka=sciezka, n=n)

    def graph(self):
        return self._wywolaj('graph')

    def search(self, q, folder=None, limit=12):
        return self._wywolaj('search', q=q, folder=folder, limit=limit)

    def add_remark(self, sciezka, uwaga):
        return self._wywolaj('add_remark', sciezka=sciezka, uwaga=uwaga)

    def pamiec(self, profil=''):
        return self._wywolaj('pamiec', profil=profil)

    def zapisz_pamiec(self, cel, wpisy, wersja, profil=''):
        return self._wywolaj('zapisz_pamiec', cel=cel, wpisy=wpisy, wersja=wersja, profil=profil)
