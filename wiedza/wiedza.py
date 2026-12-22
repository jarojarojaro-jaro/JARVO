"""Typy biblioteki skarbca dla Hermesa i wejście CLI. Indeks jest własnością modułu natywnego."""
from __future__ import annotations

import array
import base64
import contextlib
import importlib.util
import os
import re
import subprocess
import sys
from dataclasses import dataclass, field
from pathlib import Path

_repo = os.environ.get('JARVO_REPO') or str(Path(__file__).resolve().parents[1])
if _repo not in sys.path:
    sys.path.append(_repo)
from jarvo.wtyczki import wiedza


def _sk(op, **args):
    return wiedza({}, 'sk.' + op, **args)


def _ix(op, **args):
    return wiedza({}, 'ix.' + op, **args)


def _pm(op, **args):
    skaner = args.get('skaner')
    if skaner is not None:
        args['skaner'] = True
    wynik = wiedza({'first_threat_message': lambda t, zakres: skaner(t, scope=zakres)}, 'pm.' + op, **args)
    if isinstance(wynik, dict) and 'blad' in wynik and 'status' in wynik:
        raise BladPamieci(wynik['kod'], wynik['blad'], wynik['status'], **wynik['dane'])
    return wynik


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


def _domyslny_skarbiec():
    return _sk('_domyslny_skarbiec')


def utf8_wyjscie():
    if os.name == 'nt':
        for f in (sys.stdout, sys.stderr):
            if hasattr(f, 'reconfigure'):
                f.reconfigure(encoding='utf-8', errors='replace')


def dzis():
    return _sk('dzis')


def zadanie_z_zapasem(task, **kw):
    from agent.auxiliary_client import call_llm
    odpowiedz = blad = None

    def wywolaj(nazwa, provider, model):
        nonlocal odpowiedz, blad
        try:
            if provider is None:
                odpowiedz = call_llm(task=nazwa, **kw)
            else:
                odpowiedz = call_llm(task=nazwa, provider=provider, model=model, **kw)
        except Exception as e:
            blad = e
            return {'blad': str(e), 'status_code': getattr(e, 'status_code', None)}

    def konfiguracja(nazwa):
        from hermes_cli.config import load_config_readonly
        c = load_config_readonly()
        return {'glowny': ((c.get('auxiliary') or {}).get(nazwa) or {}).get('provider') or '',
                'fallback_providers': [{k: (w or {}).get(k) for k in ('provider', 'model')}
                                       for w in c.get('fallback_providers') or ()]}

    if not wiedza({'call_llm': wywolaj, 'konfiguracja': konfiguracja}, 'sk.zadanie_z_zapasem', task=task):
        raise blad
    return odpowiedz


def zamien_plik(zrodlo, cel):
    _sk('zamien_plik', zrodlo=zrodlo, cel=cel)


def znacznik_blokady(stan):
    return _pm('znacznik_blokady', stan=stan)


def ostatnia_noc(teraz, pora=None):
    return _pm('ostatnia_noc', teraz=teraz, pora=pora)


def pora_kompilacji(skarbiec, stan, teraz):
    return _pm('pora_kompilacji', skarbiec=skarbiec, stan=stan, teraz=teraz)


class Blokada:
    def __init__(self, stan, czekaj_s=0.0):
        self._id = _pm('Blokada', stan=stan, czekaj_s=czekaj_s)

    @property
    def powod(self):
        return _pm('Blokada.powod', id=self._id)

    def wez(self):
        return _pm('Blokada.wez', id=self._id)

    def zwolnij(self):
        _pm('Blokada.zwolnij', id=self._id)

    def __enter__(self):
        return self.wez()

    def __exit__(self, *_):
        self.zwolnij()

    def __del__(self):
        if hasattr(self, '_id'):
            _pm('Blokada.usun', id=self._id)


@dataclass
class Notatka:
    sciezka: str
    tytul: str
    streszczenie: str
    fm: dict
    tresc: str
    linki: list = field(default_factory=list)
    slowa: int = 0
    mtime: float = 0.0
    rozmiar: int = 0

    def __jarvo_json__(self):
        return vars(self)

    @property
    def folder(self):
        return _sk('folder', n=self)

    @property
    def typ(self):
        return _sk('typ', n=self)

    @property
    def hub(self):
        return _sk('hub', n=self)


class Skarbiec:
    def __init__(self, root, stan=None, pomin=()):
        sk = _sk('Skarbiec', root=root, stan=stan)
        self.root, self.stan = Path(sk['root']), Path(sk['stan'])
        self.pomin = tuple(pomin)

    def __jarvo_json__(self):
        return {'root': str(self.root), 'stan': str(self.stan), 'pomin': list(self.pomin)}

    def plik(self, rel):
        return Path(_sk('plik', sk=self, rel=rel))

    def rel(self, p):
        return _sk('rel', sk=self, p=p)

    def pliki_ze_stanem(self):
        return {k: tuple(v) for k, v in _sk('pliki_ze_stanem', sk=self).items()}

    def pliki(self):
        return _sk('pliki', sk=self)

    def istnieje(self, rel):
        return _sk('istnieje', sk=self, rel=rel)

    def przekierowanie(self, rel):
        return _sk('przekierowanie', sk=self, rel=rel)

    def wczytaj(self, rel):
        n = _sk('wczytaj', sk=self, rel=rel)
        n['linki'] = list(map(tuple, n['linki']))
        return Notatka(**n)

    def mapa(self):
        zbior, znane = _sk('mapa', sk=self)
        return set(zbior), znane

    def rozwiaz(self, cel, znane=None, zbior=None):
        return _sk('rozwiaz', sk=self, cel=cel, znane=znane, zbior=zbior)

    def zapisz_plik(self, rel, text):
        return Path(_sk('zapisz_plik', sk=self, rel=rel, text=text))

    def dopisz_log(self, rodzaj, tresc):
        _sk('dopisz_log', sk=self, rodzaj=rodzaj, tresc=tresc)

    def git(self, *args):
        w = _sk('git', sk=self, args=args)
        return None if w is None else subprocess.CompletedProcess(**w)

    def git_init(self):
        return _sk('git_init', sk=self)

    def punkt_zapisu(self, komunikat):
        return _sk('punkt_zapisu', sk=self, komunikat=komunikat)

    def cofnij(self):
        return _sk('cofnij', sk=self)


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


def wektor_z_bajtow(b):
    return array.array('f', _ix('wektor_z_bajtow', b=base64.b64encode(b).decode('ascii')))


def najblizsze_wektory(wiersze, pytania, n, zakres=()):
    pary = [(s, base64.b64encode(b).decode('ascii')) for s, b in wiersze]
    return list(map(tuple, _ix('najblizsze_wektory', wiersze=pary, pytania=list(map(list, pytania)), n=n, zakres=zakres)))


def trafia(sciezka, wzor):
    return _ix('trafia', sciezka=sciezka, wzor=wzor)


def notatki_przypomnienia(ix, q, limit=5, wektory=None, silnik=None, zakres=(), pomin_tozsamosc=False):
    return _wektory('notatki_przypomnienia', wektory, ix=ix, q=q, limit=limit, silnik=silnik,
                    zakres=zakres, pomin_tozsamosc=pomin_tozsamosc)


def ocena(ix, zestaw, limit=5, wektory=None, silnik=None, pomin_tozsamosc=False, zakres=()):
    return _wektory('ocena', wektory, ix=ix, zestaw=zestaw, limit=limit, silnik=silnik,
                    zakres=zakres, pomin_tozsamosc=pomin_tozsamosc)


class BladPamieci(ValueError):
    def __init__(self, kod, opis, status=400, **dane):
        super().__init__(opis)
        self.kod, self.status, self.dane = kod, status, dane

    def jako_json(self):
        return {'blad': {'kod': self.kod, 'opis': str(self), **self.dane}}


@contextlib.contextmanager
def zamek_pliku(p, czekaj_s=5.0):
    w = _pm('zamek_pliku', p=p, czekaj_s=czekaj_s)
    try:
        yield w['wzieta']
    finally:
        _pm('zamek_pliku_zwolnij', id=w['id'])


@contextlib.contextmanager
def zamek_pamieci(plik, czekaj_s=10.0, *, wymagaj=False):
    ident = _pm('zamek_pamieci', plik=plik, czekaj_s=czekaj_s, wymagaj=wymagaj)
    try:
        yield
    finally:
        _pm('zamek_pamieci_zwolnij', id=ident)


def wpisy_ksiegi(sk):
    wpisy = _sk('wpisy_ksiegi', sk=sk)
    for wpis in wpisy:
        wpis['wzorce'] = [re.compile(s) for s in wpis['wzorce']]
    return wpisy


def _hub_frontmatter(typ, zrodlo='wiedza.py zasiej', **extra):
    return _sk('_hub_frontmatter', typ=typ, zrodlo=zrodlo, extra=extra)


def _funkcja(modul, opis, wynik=None):
    nazwa, *pola = opis.split()

    def wywolaj(*args, **kw):
        if len(args) > len(pola):
            raise TypeError(f'{nazwa}: za dużo argumentów')
        for k, v in zip(pola, args):
            if k in kw:
                raise TypeError(f'{nazwa}: argument {k} podano dwa razy')
            kw[k] = v
        wartosc = modul(nazwa, **kw)
        return wynik(wartosc) if wynik is not None else wartosc

    wywolaj.__name__ = nazwa
    return wywolaj


# Nazwy argumentów biblioteki. Wartości domyślne i walidacja należą do Rusta.
sklej = _funkcja(_sk, 'sklej fm tresc')
zly_naglowek = _funkcja(_sk, 'zly_naglowek text')
nazwa_pliku = _funkcja(_sk, 'nazwa_pliku tytul')
urzadzenie_windows = _funkcja(_sk, 'urzadzenie_windows nazwa')
nieprzenosna = _funkcja(_sk, 'nieprzenosna czesc')
slug_ascii = _funkcja(_sk, 'slug_ascii tytul n')
zawiera_sekret = _funkcja(_sk, 'zawiera_sekret text')
podsumowanie_huba = _funkcja(_sk, 'podsumowanie_huba tresc')
streszczenie_tresci = _funkcja(_sk, 'streszczenie_tresci tresc od')
notatka_do_kluczy = _funkcja(_sk, 'notatka_do_kluczy rel')
czytaj_klucze = _funkcja(_sk, 'czytaj_klucze sk')
zapisz_klucze = _funkcja(_sk, 'zapisz_klucze sk zmiany')
klucze_wpisu = _funkcja(_sk, 'klucze_wpisu pytania slowa')
scal_klucze = _funkcja(_sk, 'scal_klucze nowe stare')
tekst_kluczy = _funkcja(_sk, 'tekst_kluczy wpis')
klucze_z_odpowiedzi = _funkcja(_sk, 'klucze_z_odpowiedzi tekst')
licznik_bledow = _funkcja(_sk, 'licznik_bledow stan')
zasiej_bledy = _funkcja(_sk, 'zasiej_bledy sk katalog')
przenies_notatki = _funkcja(_sk, 'przenies_notatki sk mapa fm_dodaj przekieruj pliki')
zasiej = _funkcja(_sk, 'zasiej sk fleet docs schema repo bledy tozsamosc profile')
zapisz_szkic = _funkcja(_sk, 'zapisz_szkic sk typ tytul tresc zrodlo agent tagi linki skad marka sygnatury_bledu')
linie_orzeczen = _funkcja(_sk, 'linie_orzeczen sk rel')
uchylenia_orzeczen = _funkcja(_sk, 'uchylenia_orzeczen linie')
dodaj_orzeczenie = _funkcja(_sk, 'dodaj_orzeczenie sk kogo tresc zrodlo')
nazwy_nieprzenosne = _funkcja(_sk, 'nazwy_nieprzenosne sk')
_ma_fraze = _funkcja(_ix, '_ma_fraze slowa fraza')
zdania_zapytania = _funkcja(_ix, 'zdania_zapytania q')
hub_agenta_nazwany = _funkcja(_ix, 'hub_agenta_nazwany sciezka slowa_pytania')
tozsamosc_w_prompcie = _funkcja(_ix, 'tozsamosc_w_prompcie sciezka agent')
tozsamosc_obca = _funkcja(_ix, 'tozsamosc_obca sciezka agent slowa_pytania')
w_zakresie = _funkcja(_ix, 'w_zakresie rel zakres')
status = _funkcja(_ix, 'status sk ix')
lint = _funkcja(_ix, 'lint sk ix')
zbuduj_index = _funkcja(_ix, 'zbuduj_index sk ix')
odswiez_listy_hubow = _funkcja(_ix, 'odswiez_listy_hubow sk ix')
opis_wektorow = _funkcja(_ix, 'opis_wektorow w')
stan_wektorow = _funkcja(_ix, 'stan_wektorow sk ix')
stan_kluczy = _funkcja(_ix, 'stan_kluczy ix')
wpisy_z_pamieci = _funkcja(_pm, 'wpisy_z_pamieci surowy')
czytaj_pamiec = _funkcja(_pm, 'czytaj_pamiec plik')
limity_pamieci = _funkcja(_pm, 'limity_pamieci profil')
_zapisz_jak_hermes = _funkcja(_pm, '_zapisz_jak_hermes plik tresc')
meta_agentow = _funkcja(_pm, 'meta_agentow stan')
stan_pamieci = _funkcja(_pm, 'stan_pamieci profil cel meta')
zapisz_pamiec = _funkcja(_pm, 'zapisz_pamiec profil cel wpisy wersja skaner meta')
_dopisz_szkic_pamieci = _funkcja(_pm, '_dopisz_szkic_pamieci sk agent cel wpisy marka')
odchudz_pamiec = _funkcja(_pm, 'odchudz_pamiec profil cel w_skarbcu')
synchronizuj_pamiec = _funkcja(_pm, 'synchronizuj_pamiec sk profil agent marka')

podziel = _funkcja(_sk, 'podziel text', tuple)
adresat_orzeczenia = _funkcja(_sk, 'adresat_orzeczenia sk kogo', tuple)
dodaj_orzeczenie_raz = _funkcja(_sk, 'dodaj_orzeczenie_raz sk kogo tresc zrodlo', tuple)
orzeczenia_w_mocy = _funkcja(_sk, 'orzeczenia_w_mocy sk pliki', tuple)
_slowa_ascii = _funkcja(_ix, '_slowa_ascii s', set)
zakres_marki = _funkcja(_ix, 'zakres_marki marka agent orzeczenia', tuple)
pokrycie_wektorow = _funkcja(_ix, 'pokrycie_wektorow ix model', tuple)
progi_pamieci = _funkcja(_pm, 'progi_pamieci limit', tuple)
plik_pamieci = _funkcja(_pm, 'plik_pamieci profil cel', Path)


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
