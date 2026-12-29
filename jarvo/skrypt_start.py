"""Start skryptu floty dla `jarvo skrypt <nazwa>`: `python skrypt_start.py <nazwa> <plik.py> [argumenty]`.

Skrypt działa jak uruchomiony wprost (`__main__`, `sys.argv`, własny katalog na początku `sys.path`), z jedną różnicą:
polecenia, które podaje w pomocy i komunikatach (`film.py render plan.json`, `python3 $HERMES_HOME/scripts/film.py …`),
mają postać `jarvo skrypt film …`, którą da się uruchomić z każdego katalogu. Zmieniają się tylko napisy w kodzie
skryptu i modułów z jego katalogu, nigdy dane, które skrypt czyta albo wypisuje.

Nazwy skryptów przychodzą w zmiennej JARVO_SKRYPTY (jarvo/skrypty.py). Moduł działa na bibliotece standardowej, bez
pakietu jarvo: uruchamia go Python venvu narzędzi.
"""
import argparse
import ast
import importlib.machinery
import importlib.util
import os
import re
import sys
import types

ZMIENNA = "JARVO_SKRYPTY"


class Poprawki:
    """Polecenia ze skryptami o znanych nazwach w postaci `jarvo skrypt <nazwa>`."""

    def __init__(self, nazwy):
        nazwa = "(" + "|".join(sorted(map(re.escape, nazwy), key=len, reverse=True)) + r")\.py\b"
        self.jest = re.compile(nazwa)
        self.wprost = re.compile(r"(?:\bpython3?|@@PY@@)(?: -\w+)* +([\"']?)(?:[\w$@{}./~-]+/)?" + nazwa + r"\1")
        # sama nazwa pliku to wzmianka; polecenie ma za sobą argument (albo wartość wstawianą przez f-string)
        self.goly = re.compile(r"(?<![\w./\\$\"'{}-])" + nazwa + r"(?= +(?:[\w<\[{\"'$…-]|$))")
        self.znacznik = re.compile(nazwa + r"(?: [\w-]+)?")

    def tekst(self, t):
        # znaczniki, które programy porównują (np. „wiedza.py zasiej” w notatkach), i treść plików generowanych zostają
        return t if self.znacznik.fullmatch(t) or "<!--" in t or "enerowan" in t else self.zawsze(t)

    def zawsze(self, t):
        return self.goly.sub(r"jarvo skrypt \1", self.wprost.sub(r"jarvo skrypt \2", t))

    def kod(self, dane, plik):
        tekst = importlib.util.decode_source(dane)
        if not self.jest.search(tekst):
            return compile(dane, plik, "exec", dont_inherit=True)
        drzewo = ast.parse(dane, plik)
        opis = drzewo.body[0].value if ast.get_docstring(drzewo, clean=False) else None    # pomoc, nie treść pliku
        if opis:
            opis.value = self.zawsze(opis.value)
        for w in ast.walk(drzewo):
            if isinstance(w, ast.Constant) and isinstance(w.value, str):
                w.value = self.tekst(w.value)
        return compile(drzewo, plik, "exec", dont_inherit=True)


def _moduly_skryptu(katalog, poprawki):
    """Moduły z katalogu skryptu (`import narzedzia`) też podają polecenia; ich poprawiony kod nie trafia do
    `__pycache__`, z którego czytają go programy uruchomione wprost."""
    class Modul(importlib.machinery.SourceFileLoader):
        def get_code(self, fullname):
            dane = self.get_data(self.path)
            if not poprawki.jest.search(importlib.util.decode_source(dane)):
                return super().get_code(fullname)
            return poprawki.kod(dane, self.path)

    def hak(sciezka):
        if os.path.realpath(sciezka) != katalog:
            raise ImportError
        return importlib.machinery.FileFinder(sciezka, (Modul, importlib.machinery.SOURCE_SUFFIXES))
    sys.path_hooks.insert(0, hak)
    sys.path_importer_cache.clear()


def _nazwa_w_pomocy(nazwa):
    """`usage: jarvo skrypt film …` także tam, gdzie parser ma wpisaną nazwę pliku."""
    zwykly = argparse.ArgumentParser.__init__

    def init(self, prog=None, *a, **kw):
        if prog is None or re.match(re.escape(nazwa) + r"\.py\b", prog):
            prog = f"jarvo skrypt {nazwa}" + (prog or "").removeprefix(f"{nazwa}.py")
        zwykly(self, prog, *a, **kw)
    argparse.ArgumentParser.__init__ = init


def _ten_sam_start(nazwa, plik, nazwy):
    """Skrypt, który przechodzi do innego Pythona (np. venvu OCR), przechodzi tam razem z tym startem."""
    zwykly = os.execv

    def execv(program, argv):
        argv = list(argv)
        for i, a in enumerate(argv):
            if i and os.path.realpath(a) == os.path.realpath(plik):
                argv[i:i] = [os.path.abspath(__file__), nazwa]
                os.environ[ZMIENNA] = nazwy
                break
        zwykly(program, argv)
    os.execv = execv


def main(nazwa, plik, *argumenty):
    nazwy = os.environ.pop(ZMIENNA, "") or nazwa
    katalog = os.path.realpath(os.path.dirname(plik))
    if sys.path and os.path.realpath(sys.path[0]) == os.path.realpath(os.path.dirname(__file__)):
        del sys.path[0]                          # moduły jarvo/ nie mogą zasłonić modułów skryptu
    sys.path.insert(0, katalog)
    poprawki = Poprawki(nazwy.split(","))
    _moduly_skryptu(katalog, poprawki)
    _nazwa_w_pomocy(nazwa)
    _ten_sam_start(nazwa, plik, nazwy)
    with open(plik, "rb") as f:
        kod = poprawki.kod(f.read(), plik)
    glowny = types.ModuleType("__main__")
    glowny.__file__ = plik
    glowny.__builtins__ = __builtins__
    sys.modules["__main__"] = glowny
    sys.argv = [plik, *argumenty]
    exec(kod, glowny.__dict__)


if __name__ == "__main__":
    main(*sys.argv[1:])
