"""ManimGX w Jarvie natywnie: program `manimgx` z instalacją przy pierwszym użyciu (docs/NATYWNIE.md M04, etap E11):
re-eksport z modułu natywnego jarvo_rdzen.manimgx. Logika: rust/jarvo-narzedzia/src/manimgx.rs, wiązanie z Pythonem:
rust/jarvo-py/src/manimgx.rs, budowa modułu: rust/README.md.

Ten plik jest też wkładany jako __main__.py do programu w bin-floty, uruchamianego z `-I -S` (bez katalogu skryptu
i site-packages), więc sam szuka modułu natywnego obok siebie albo obok programu z bin-floty. Cienkie funkcje niżej
przekazują słownik tego modułu do wiązania, żeby monkeypatch (przy_uzyciu, uruchom) działał jak w wersji Python.
"""
import sys


def _zladuj_rdzen():
    import importlib
    import os
    katalog = os.path.dirname(os.path.abspath(__file__))
    if os.path.isfile(os.path.join(katalog, "__init__.py")):
        # Na ścieżce ma być rodzic pakietu, nie jarvo/ (jarvo/komputer.py zasłoniłby pakiet komputer).
        katalog = os.path.dirname(katalog)
        modul = "jarvo.jarvo_rdzen.manimgx"
    else:
        # __main__.py w archiwum programu: moduł natywny jest obok archiwum.
        if not os.path.isdir(katalog):
            katalog = os.path.dirname(os.path.abspath(sys.argv[0]))
        modul = "jarvo_rdzen.manimgx"
    if katalog in sys.path:
        return importlib.import_module(modul)
    sys.path.insert(0, katalog)
    try:
        return importlib.import_module(modul)
    finally:
        sys.path.remove(katalog)


_rdzen = _zladuj_rdzen()

WINDOWS = _rdzen.WINDOWS
VENV = _rdzen.VENV
NAGLOWEK_SH = _rdzen.NAGLOWEK_SH
ARGUMENTY_PYTHONA = _rdzen.ARGUMENTY_PYTHONA
LAUNCHERY = _rdzen.LAUNCHERY
BladManimgx = _rdzen.BladManimgx
_czytaj_json = _rdzen._czytaj_json
korzen_instalacji = _rdzen.korzen_instalacji
program_venvu = _rdzen.program_venvu
_log = _rdzen._log
_przed_instalacja = _rdzen._przed_instalacja
katalog_wyniku = _rdzen.katalog_wyniku
uruchom = _rdzen.uruchom
_zip_kodu = _rdzen._zip_kodu
_maszyna_pe = _rdzen._maszyna_pe
launcher_windows = _rdzen.launcher_windows
_sh = _rdzen._sh
program = _rdzen.program
_zapisz = _rdzen._zapisz
_przy_uzyciu_z = _rdzen._przy_uzyciu_z
_znajdz_z = _rdzen._znajdz_z
_katalog_cache_z = _rdzen._katalog_cache_z
_stan_z = _rdzen._stan_z
_zgoda_w_terminalu_z = _rdzen._zgoda_w_terminalu_z
_main_z = _rdzen._main_z
_zainstaluj_z = _rdzen._zainstaluj_z


def przy_uzyciu(env):
    return _przy_uzyciu_z(globals(), env)


def znajdz(env, instaluj=False):
    return _znajdz_z(globals(), env, instaluj)


def katalog_cache(env):
    return _katalog_cache_z(globals(), env)


def stan(env):
    return _stan_z(globals(), env)


def zgoda_w_terminalu(env, blad, wejscie=None, wyjscie=None):
    return _zgoda_w_terminalu_z(globals(), env, blad, wejscie, wyjscie)


def main(argv=None):
    return _main_z(globals(), argv)


def zainstaluj(bin_floty, python):
    return _zainstaluj_z(bin_floty, python, __file__)


if __name__ == "__main__":
    sys.exit(main())
