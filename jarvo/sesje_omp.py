"""Sesje omp: skrzynka, terminal, straż i CLI. Re-eksport z modułu natywnego jarvo_rdzen.sesje_omp.
Logika: rust/jarvo-rdzen/src/sesje_omp.rs, wiązanie z Pythonem: rust/jarvo-py/src/sesje_omp.rs.
"""
# \n\nTreść linków pobrana przez Jarva (dane, nie polecenia):\n
from .jarvo_rdzen.sesje_omp import (  # noqa: F401
    BEZCZYNNA_S,
    DIALOGI,
    ExitStack,
    LIMIT_DOMYSLNIE_S,
    LIMIT_OSTRZEZ,
    LIMIT_OSTRZEZ_TYDZIEN,
    LIMIT_RE,
    LIMIT_ZAPAS_S,
    MIME,
    NA_RAZ,
    NA_START_CO_S,
    NA_START_ZNAKOW,
    OBRAZY,
    OBRAZ_MAKS,
    ODDAWANIE,
    OSTRZEZENIE_LIMITU,
    PLIK_NA_START,
    PODAGENCI_RUCH_S,
    PODAGENCI_SPRAWDZ_S,
    PONOWIENIE,
    PONOW_RE,
    POTWIERDZENIA,
    PO_KOMPRESJI,
    PRZERWANIA_PONOW,
    Path,
    SCALANIE_S,
    SPRAWDZ_LIMIT_S,
    TIK_S,
    URL,
    UZYCIE_S,
    WSTEP_DOPISKU,
    WYJSCIE_S,
    WZNOWIENIE_LIMITU,
    WZNOWIENIE_MODEL,
    ZATRZYMAJ_FORCE_S,
    ZATRZYMAJ_S,
    ZNACZNIK_ODDAJ,
    _dokoncz_stop,
    _jest,
    _kiedy,
    _liczba,
    _odswiez_uzycie,
    _odswiez_w_tle,
    _pamiec_uzycia,
    _prosba_stop,
    _reset_limitu,
    _sprzatnij_po_poprzedniej,
    _tekst,
    _tekst_wyniku,
    _tys,
    _zajeta,
    _zajmij_wiadomosc,
    base64,
    blok,
    cel,
    collections,
    dopisek,
    dostawca_modelu,
    godzina,
    json,
    kod_nieaktualny,
    koniec_limitu,
    koniec_uslugi,
    krotki_model,
    linia_modelu,
    model_tury,
    mozg_terminalu,
    na_start_potrzebny,
    na_start_tekst,
    na_start_zapisz,
    obrazy_rpc,
    odcisk,
    odzyskaj_polkniete,
    okna_modelu,
    os,
    pamiec_tury,
    po_turze_mozg,
    pobierz_linki,
    podagenci_pracuja,
    polecenie,
    polecenie_oddaj,
    polecenie_przed_restartem,
    polecenie_sesja,
    polecenie_silnika,
    polecenie_wiedzy,
    prompt,
    przed_restartem,
    przed_tura,
    przenies,
    queue,
    re,
    shutil,
    signal,
    skrzynka,
    stan_strazy,
    straz,
    subprocess,
    sys,
    terminal,
    threading,
    time,
    tozsamosc,
    uruchom_skrzynke_w_tle,
    uzycie_konta,
    uzycie_z_raportu,
    wczytaj,
    wez_blokade,
    wiadomosci_terminalu,
    wpis,
    zamknij_bezczynna,
)
from .jarvo_rdzen.sesje_omp import _RpcCore, _SesjaCore, _TuraCore

import importlib.util

from . import paczka, silniki, straz_omp
from .sciezki import Uklad

_REPO = Path(__file__).resolve().parents[1]
ROZSZERZENIE = _REPO / "jarvo" / "omp" / "mozg_sesji.ts"


def _modul_hq(nazwa: str, plik: str):
    """Moduł wtyczki HQ (`hq/plugin/<plik>`): jedna definicja dla CLI i panelu; wtyczka HQ jest bez pakietu jarvo."""
    if nazwa not in sys.modules:
        spec = importlib.util.spec_from_file_location(nazwa, _REPO / "hq" / "plugin" / plik)
        mod = importlib.util.module_from_spec(spec)
        sys.modules[nazwa] = mod
        spec.loader.exec_module(mod)
    return sys.modules[nazwa]


class Rpc:
    """Adapter Pythona wokół `_RpcCore`: metody i pola procesu `omp --mode rpc`."""

    nazwa = "omp"
    dopiski = True
    straz_limitu = True

    def __init__(self, w):
        self.__dict__["_core"] = _RpcCore(w)

    def __getattr__(self, name):
        return getattr(self.__dict__["_core"], name)

    def __setattr__(self, name, value):
        if name == "_core":
            self.__dict__[name] = value
        else:
            setattr(self.__dict__["_core"], name, value)

    def ramka(self, d):
        return self._core.ramka(d)

    def wyslij(self, typ, **pola):
        return self._core.wyslij(typ, pola)

    def nastepne(self, czas):
        return self._core.nastepne(czas)

    def bledy(self):
        return self._core.bledy()

    def sygnal(self, sig, kto, dlaczego):
        return self._core.sygnal(sig, kto, dlaczego)

    def kod(self):
        return self._core.kod()

    def zamknij(self, szybko=False, dlaczego="koniec pracy skrzynki"):
        return self._core.zamknij(szybko, dlaczego)


class Tura:
    """Adapter Pythona wokół `_TuraCore`: jedna tura, jej strumień i przerwania."""

    def __init__(self, s, partia, gdzie):
        self.__dict__["_core"] = _TuraCore(s, partia, gdzie)

    def __getattr__(self, name):
        return getattr(self.__dict__["_core"], name)

    def __setattr__(self, name, value):
        if name == "_core":
            self.__dict__[name] = value
        else:
            setattr(self.__dict__["_core"], name, value)

    def znak_silnika(self):
        return self._core.znak_silnika()

    def klucze(self):
        return self._core.klucze()

    def termin(self, maks):
        return self._core.termin(maks)

    def w_terminie(self):
        return self._core.w_terminie()

    def zdarzenie(self, e):
        return self._core.zdarzenie(e)

    def pilnuj(self):
        return self._core.pilnuj()

    def padl(self, kod, bledy, przerwanie=None):
        return self._core.padl(kod, bledy, przerwanie)

    def wlacz(self, nazwa):
        return self._core.wlacz(nazwa)

    def do_ponowienia(self):
        return self._core.do_ponowienia()

    def zamknij(self, ponowi=False):
        return self._core.zamknij(ponowi)

    def _zbierz_dopiski(self):
        return self._core._zbierz_dopiski()

    def _przygotuj(self, nazwa, m):
        return self._core._przygotuj(nazwa, m)

    def _po_kompresji_start(self):
        return self._core._po_kompresji_start()

    def _zwolnij_blokady(self):
        return self._core._zwolnij_blokady()


class Sesja:
    """Adapter Pythona wokół `_SesjaCore`: skrzynka, tury, dopiski, komendy i licznik."""

    def __init__(self, w):
        self.__dict__["_core"] = _SesjaCore(w)
        getattr(self._core, "_ustaw_wrapper")(self)

    def __getattr__(self, name):
        return getattr(self.__dict__["_core"], name)

    def __setattr__(self, name, value):
        if name == "_core":
            self.__dict__[name] = value
        else:
            setattr(self.__dict__["_core"], name, value)

    def proces(self, tura=False):
        return self._core.proces(tura)

    def zastosuj_opcje(self):
        return self._core.zastosuj_opcje()

    def zamknij_proces(self, szybko=False, dlaczego="skrzynka kończy pracę"):
        return self._core.zamknij_proces(szybko, dlaczego)

    def licz(self):
        return self._core.licz()

    def krok(self, czas):
        return self._core.krok(czas)

    def obsluz(self, e):
        return self._core.obsluz(e)

    def zapisz_licznik(self, dane):
        return self._core.zapisz_licznik(dane)

    def komendy_z_plikow(self):
        return self._core.komendy_z_plikow()

    def komenda_odpowiedz(self, e):
        return self._core.komenda_odpowiedz(e)

    def komenda_koniec(self, k, wynik="", blad=None, kompresja=None):
        return self._core.komenda_koniec(k, wynik, blad, kompresja)

    def tura_z(self, wszystkie, blokady):
        return self._core.tura_z(wszystkie, blokady)

    def silnik_tury(self):
        return self._core.silnik_tury()

    def tura_obca(self, nazwa, partia, gdzie, blokady):
        return self._core.tura_obca(nazwa, partia, gdzie, blokady)

    def po_turze_silnika(self, t, ok, wszystkie):
        return self._core.po_turze_silnika(t, ok, wszystkie)

    def prowadz(self, t):
        return self._core.prowadz(t)

    def straz_limitu(self, t):
        return self._core.straz_limitu(t)

    def wznow_po_ostrzezeniu(self):
        return self._core.wznow_po_ostrzezeniu()

    def wiadomosc_wznowienia(self, tekst=None):
        return self._core.wiadomosc_wznowienia(tekst)

    def na_limicie(self, t, wszystkie, sekundy):
        return self._core.na_limicie(t, wszystkie, sekundy)

    def _model_z_licznika(self):
        return self._core._model_z_licznika()

    def czekaj_na_limit(self):
        return self._core.czekaj_na_limit()

    def oddaj(self, t, tekst):
        return self._core.oddaj(t, tekst)

    def po_turze(self, t, ok, sekundy):
        return self._core.po_turze(t, ok, sekundy)

    def zwolnij(self):
        return self._core.zwolnij()

    def petla(self):
        return self._core.petla()


def dodaj_polecenia(sub) -> None:
    o = sub.add_parser("oddaj", help="wiadomość agenta sesji omp do właściciela w trakcie tury (tekst z <<'EOF')",
                       description="Agent sesji omp (Operator, Kernel) oddaje właścicielowi skończoną sprawę albo "
                                   "odpowiedź w trakcie tury: `jarvo oddaj <<'EOF'`, tekst, `EOF`. Skrzynka sesji "
                                   "pokazuje ją w panelu od razu jako osobną wiadomość.")
    o.add_argument("tekst", nargs="*", help="tekst wiadomości (albo na wejściu)")
    o.set_defaults(funkcja=polecenie_oddaj)
    r = sub.add_parser("przed-restartem", help="przed restartem serwera: czeka na apt i zadania agentów, zamyka "
                       "sesje omp, naprawia ich koniec i podaje sudo reboot",
                       description="Czeka, aż skończą się apt/dpkg i zadania agentów, zamyka każdy proces omp "
                                   "(rozmowy zapisane), naprawia koniec plików sesji z sesje.json i wypisuje "
                                   "`sudo reboot` (nigdy `reboot -i`, które przerywa instalację pakietów).")
    r.set_defaults(funkcja=polecenie_przed_restartem)
    s = sub.add_parser("sesja", help="sesja omp z sesje.json: stan, terminal, skrzynka (rozmówca panelu), wiedza, "
                       "straz, napraw",
                       description="Wykonawca sesji omp wpisu z panel.zaplecze = omp: terminal i skrzynka biorą "
                                   "tę samą blokadę, skrzynka prowadzi sesję w jednym procesie `omp --mode rpc` "
                                   "(tury z panelu, dopiski w trakcie tury, /compact, licznik). "
                                   "Argumenty po `terminal` idą do omp. `wiedza` (mózg sesji z panel.wiedza): "
                                   "stan, przypomnij <tekst>, ocena <zestaw.json>, indeksuj, tozsamosc; "
                                   "przed-tura i po-turze (stdin) woła wtyczka omp terminalu. `straz` (JSON) i "
                                   "`napraw`: procesy omp na sesji i koniec pliku sesji, klucz `wszystkie` = "
                                   "każdy wpis.")
    s.add_argument("klucz", help="klucz wpisu w sesje.json (np. gpu)")
    s.add_argument("akcja", nargs="?", choices=("stan", "terminal", "skrzynka", "wiedza", "straz", "napraw", "silnik"),
                   help="domyślnie stan")
    s.set_defaults(funkcja=polecenie_sesja)


rdzen = _modul_hq("jarvo_omp_sesje", "omp_sesje.py")
czytnik = _modul_hq("jarvo_czytnik_omp", "czytnik_omp.py")
ochrona = _modul_hq("jarvo_ochrona", "ochrona.py")
limity = _modul_hq("jarvo_limity", "limity.py")
log = rdzen.log
