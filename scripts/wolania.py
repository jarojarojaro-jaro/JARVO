#!/usr/bin/env python3
"""Wołania nazw, których nie ma (plan naprawy 1.4): sama analiza składni, bez importów, ten sam wynik na każdym systemie.

8.12 commit wołał `gotowosc.zapomnij_model()`, metodę, której nikt nie napisał; testy miały atrapę obiektu, więc
przeszły, a błąd wyszedł u właściciela. Dwie kontrole:

1. Moduły: `modul.nazwa`, gdzie `modul` to zaimportowany plik repo, a w tym pliku nie ma `nazwa` (def, class,
   przypisanie, import na poziomie modułu). Moduły dynamiczne (`__getattr__`, `import *`, globals()) pomijamy.
2. Metody: `x.nazwa(...)`, gdzie `nazwa` nie jest zdefiniowana nigdzie w repo (def, class, przypisanie, parametr,
   argument nazwany, napis-identyfikator, metoda wystawiona przez PyO3) ani nie stoi w `scripts/wolania-znane.txt` (metody bibliotek i typów
   wbudowanych, lista zamiast `dir()`, żeby wynik nie zależał od wersji Pythona). Nowa metoda biblioteki: `python scripts/wolania.py --dopisz nazwa`; własnej nazwy nie dopisujemy,
   tylko ją definiujemy.

    python scripts/wolania.py            kontrola (kod 1 przy błędach)
    python scripts/wolania.py --dopisz N [N ...]   dopisuje metody bibliotek do listy znanych
"""
from __future__ import annotations

import ast
import re
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
ZNANE = Path(__file__).resolve().with_name("wolania-znane.txt")
POMIN = frozenset({".git", ".claude", ".venv", "build", "node_modules", "__pycache__", ".pytest_cache", "vendor"})


def pliki_pythona(korzen: Path = REPO) -> list[Path]:
    """Pliki `.py` repo i skrypty bez rozszerzenia z `#!…python` w `infra/bin` i `bin`."""
    pliki = [p for p in sorted(korzen.rglob("*.py")) if not any(c in POMIN for c in p.relative_to(korzen).parts)]
    for katalog in (korzen / "infra" / "bin", korzen / "bin"):
        for p in sorted(katalog.glob("*")) if katalog.is_dir() else ():
            if p.is_file() and not p.suffix:
                try:
                    if "python" in p.read_bytes()[:80].split(b"\n", 1)[0].decode("ascii", "replace"):
                        pliki.append(p)
                except OSError:
                    pass
    return pliki


def _drzewo(plik: Path) -> ast.Module | None:
    try:
        return ast.parse(plik.read_text(encoding="utf-8"))
    except (SyntaxError, OSError, UnicodeDecodeError):
        return None


def nazwy_modulu(drzewo: ast.Module, wezly: list[ast.AST]) -> tuple[set[str], bool]:
    """Nazwy dostępne jako atrybuty modułu (def, class, przypisania, importy, także w if/try/with/for na poziomie
    modułu) i czy moduł jest dynamiczny (`__getattr__`, `from x import *`, globals(), setattr)."""
    nazwy: set[str] = set()
    dynamiczny = False

    def cel(t: ast.AST) -> None:
        if isinstance(t, ast.Name):
            nazwy.add(t.id)
        elif isinstance(t, (ast.Tuple, ast.List)):
            for e in t.elts:
                cel(e)
        elif isinstance(t, ast.Starred):
            cel(t.value)

    def blok(instrukcje: list[ast.stmt]) -> None:
        nonlocal dynamiczny
        for s in instrukcje:
            if isinstance(s, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)):
                nazwy.add(s.name)
                dynamiczny = dynamiczny or s.name == "__getattr__"
            elif isinstance(s, ast.Assign):
                for t in s.targets:
                    cel(t)
            elif isinstance(s, (ast.AnnAssign, ast.AugAssign)):
                cel(s.target)
            elif isinstance(s, ast.Import):
                nazwy.update((a.asname or a.name).split(".")[0] for a in s.names)
            elif isinstance(s, ast.ImportFrom):
                dynamiczny = dynamiczny or any(a.name == "*" for a in s.names)
                nazwy.update(a.asname or a.name for a in s.names)
            elif isinstance(s, (ast.If, ast.While)):
                blok(s.body)
                blok(s.orelse)
            elif isinstance(s, (ast.For, ast.AsyncFor)):
                cel(s.target)
                blok(s.body)
                blok(s.orelse)
            elif isinstance(s, (ast.With, ast.AsyncWith)):
                for pozycja in s.items:
                    if pozycja.optional_vars is not None:
                        cel(pozycja.optional_vars)
                blok(s.body)
            elif isinstance(s, ast.Try):
                for czesc in (s.body, s.orelse, s.finalbody, *(h.body for h in s.handlers)):
                    blok(czesc)

    blok(drzewo.body)
    for w in wezly:
        if isinstance(w, ast.Call) and isinstance(w.func, ast.Name) and w.func.id in ("globals", "setattr"):
            dynamiczny = True
        elif isinstance(w, ast.NamedExpr) and isinstance(w.target, ast.Name):
            nazwy.add(w.target.id)
        elif isinstance(w, ast.Global):
            nazwy.update(w.names)
    return nazwy, dynamiczny


def plik_modulu(plik: Path, poziom: int, modul: str | None, nazwa: str | None, korzen: Path) -> Path | None:
    """Plik repo dla importu: `from . import x`, `from .a import x` (x to moduł), `import x`, `from pakiet import x`."""
    if poziom:
        baza = plik.parent
        for _ in range(poziom - 1):
            baza = baza.parent
        if modul:
            baza = baza.joinpath(*modul.split("."))
    else:
        if not modul:
            return None
        baza = next((k for k in (start.joinpath(*modul.split(".")) for start in (korzen, plik.parent))
                     if k.is_dir() or k.with_suffix(".py").is_file()), None)
        if baza is None:
            return None
    k = baza if nazwa is None else baza / nazwa
    if k.with_suffix(".py").is_file():
        return k.with_suffix(".py")
    return k / "__init__.py" if (k / "__init__.py").is_file() else None


class _Pliki:
    """Drzewa składni plików, czytane raz."""

    def __init__(self) -> None:
        self._d: dict[Path, tuple[ast.Module, list[ast.AST]] | None] = {}
        self._nazwy: dict[Path, tuple[set[str], bool]] = {}

    def wezly(self, plik: Path) -> tuple[ast.Module, list[ast.AST]] | None:
        if plik not in self._d:
            drzewo = _drzewo(plik)
            self._d[plik] = None if drzewo is None else (drzewo, list(ast.walk(drzewo)))
        return self._d[plik]

    def nazwy(self, plik: Path) -> tuple[set[str], bool]:
        if plik not in self._nazwy:
            d = self.wezly(plik)
            self._nazwy[plik] = (set(), True) if d is None else nazwy_modulu(*d)
        return self._nazwy[plik]


def sprawdz_moduly(korzen: Path, pliki: list[Path], zrodla: _Pliki | None = None) -> list[str]:
    """`modul.nazwa`, gdzie `modul` to import pliku repo, a `nazwa` w nim nie istnieje. Nazwę przesłoniętą w pliku
    (przypisanie, parametr, def) albo importowaną z dwóch różnych miejsc pomijamy."""
    zrodla = zrodla or _Pliki()
    bledy = []
    for plik in pliki:
        d = zrodla.wezly(plik)
        if d is None:
            continue
        _, wezly = d
        cele: dict[str, set[Path | None]] = {}
        przesloniete: set[str] = set()
        for w in wezly:
            if isinstance(w, ast.ImportFrom):
                for a in w.names:
                    if a.name != "*":
                        cele.setdefault(a.asname or a.name, set()).add(plik_modulu(plik, w.level, w.module, a.name, korzen))
            elif isinstance(w, ast.Import):
                for a in w.names:
                    if a.asname or "." not in a.name:
                        cele.setdefault(a.asname or a.name, set()).add(plik_modulu(plik, 0, a.name, None, korzen))
            elif isinstance(w, ast.arg):
                przesloniete.add(w.arg)
            elif isinstance(w, ast.Name) and isinstance(w.ctx, (ast.Store, ast.Del)):
                przesloniete.add(w.id)
            elif isinstance(w, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)):
                przesloniete.add(w.name)
            elif isinstance(w, ast.ExceptHandler) and w.name:
                przesloniete.add(w.name)
        lokalne = {n: next(iter(c)) for n, c in cele.items() if len(c) == 1 and n not in przesloniete}
        lokalne = {n: c for n, c in lokalne.items() if c is not None and c != plik}
        if not lokalne:
            continue
        for w in wezly:
            if not (isinstance(w, ast.Attribute) and isinstance(w.value, ast.Name) and isinstance(w.ctx, ast.Load)):
                continue
            cel = lokalne.get(w.value.id)
            if cel is None or w.attr.startswith("__"):
                continue
            znane, dynamiczny = zrodla.nazwy(cel)
            if dynamiczny or w.attr in znane:
                continue
            if cel.name == "__init__.py" and plik_modulu(cel, 1, None, w.attr, korzen):
                continue                                   # podmoduł pakietu
            bledy.append(f"{plik.relative_to(korzen).as_posix()}:{w.lineno}: `{w.value.id}.{w.attr}` nie istnieje "
                         f"w {cel.relative_to(korzen).as_posix()}")
    return bledy


def znane_metody() -> set[str]:
    """Nazwy z listy `wolania-znane.txt` (jedna na linię, `#` zaczyna komentarz): metody typów wbudowanych
    i bibliotek. Bez `dir()` typów: ich zawartość zależy od wersji Pythona (3.14 ma `bytearray.resize`, 3.13 nie)."""
    try:
        linie = ZNANE.read_text(encoding="utf-8").splitlines()
    except OSError:
        return set()
    return {n for n in (linia.split("#", 1)[0].strip() for linia in linie) if n}


def metody_wiazania(korzen: Path) -> set[str]:
    """Metody PyO3 i klas Pythona osadzonych w wiązaniu, bez importowania biblioteki."""
    blok = re.compile(r"^#\[pymethods\]\s+impl [^{\n]+\{\n(.*?)^}", re.M | re.S)
    metoda = re.compile(r"^((?:    #\[[^\n]+\]\n)*)    (?:pub(?:\(crate\))? )?(?:async )?fn (?:r#)?(\w+)", re.M)
    nazwy = set()
    for plik in (korzen / "rust/jarvo-py/src").rglob("*.rs"):
        if plik.is_symlink():
            continue
        tekst = plik.read_text(encoding="utf-8").partition("#[cfg(test)]")[0]
        for impl in blok.finditer(tekst):
            metody = metoda.findall(impl[1])
            # Właściwość może udostępniać funkcję przekazaną do konstruktora, jak w klasie Pythona.
            parametry = set()
            for atrybuty, _ in metody:
                if "#[new]" in atrybuty:
                    for sygnatura in re.findall(r"\bsignature\s*=\s*\((.*)\)", atrybuty):
                        parametry.update(re.findall(r"(?:^|,)\s*(\w+)", sygnatura))
            for atrybuty, nazwa in metody:
                if re.search(r"#\[getter\b", atrybuty):
                    if nazwa in parametry:
                        nazwy.add(nazwa)
                    continue
                if re.search(r"#\[(?:new|setter|classattr)\b", atrybuty):
                    continue
                alias = re.search(r'#\[pyo3\([^\n]*?\bname\s*=\s*"(\w+)"', atrybuty)
                nazwy.add(alias[1] if alias else nazwa)
        for klasy in re.finditer(r'^const \w*KLAS: &str = r#"(.*?)^"#;', tekst, re.M | re.S):
            for w in ast.walk(ast.parse(klasy[1], filename=str(plik))):
                if isinstance(w, (ast.FunctionDef, ast.AsyncFunctionDef)):
                    nazwy.add(w.name)
                elif isinstance(w, ast.Constant) and isinstance(w.value, str) and w.value.isidentifier():
                    nazwy.add(w.value)  # metody nadawane przez setattr jak w plikach .py
        for funkcja in re.finditer(
            r"^#\[pyfunction[^\n]*\]\n((?:[ \t]*(?:///[^\n]*|#\[[^\n]*\])\n)*)"
            r"[ \t]*(?:pub(?:\(crate\))?\s+)?(?:async\s+)?fn\s+(?:r#)?(\w+)",
            tekst,
            re.M,
        ):
            alias = re.search(r'#\[pyo3\([^\n]*?\bname\s*=\s*"(\w+)"', funkcja[1])
            nazwy.add(alias[1] if alias else funkcja[2])
    return nazwy


def nieznane_metody(pliki: list[Path], korzen: Path = REPO, zrodla: _Pliki | None = None) -> dict[str, list[str]]:
    """{nazwa: [plik:linia, …]} dla wołań `x.nazwa(...)`, których nazwy nie definiuje repo ani lista znanych."""
    zrodla = zrodla or _Pliki()
    zdefiniowane = metody_wiazania(korzen)
    wolane: dict[str, list[str]] = {}
    for plik in pliki:
        d = zrodla.wezly(plik)
        if d is None:
            continue
        for w in d[1]:
            if isinstance(w, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)):
                zdefiniowane.add(w.name)
            elif isinstance(w, ast.Name) and isinstance(w.ctx, ast.Store):
                zdefiniowane.add(w.id)
            elif isinstance(w, ast.Attribute) and isinstance(w.ctx, ast.Store):
                zdefiniowane.add(w.attr)
            elif isinstance(w, ast.arg):
                zdefiniowane.add(w.arg)
            elif isinstance(w, ast.keyword) and w.arg:
                zdefiniowane.add(w.arg)
            elif isinstance(w, ast.alias):
                zdefiniowane.add((w.asname or w.name).split(".")[-1])
            elif isinstance(w, ast.Constant) and isinstance(w.value, str) and w.value.isidentifier():
                zdefiniowane.add(w.value)                 # setattr, SimpleNamespace(**…), namedtuple, monkeypatch
            if isinstance(w, ast.Call) and isinstance(w.func, ast.Attribute):
                wolane.setdefault(w.func.attr, []).append(f"{plik.relative_to(korzen).as_posix()}:{w.lineno}")
    znane = znane_metody()
    return {n: m for n, m in sorted(wolane.items()) if n not in zdefiniowane and n not in znane}


def sprawdz(korzen: Path = REPO) -> list[str]:
    """Błędy obu kontroli, gotowe do wypisania."""
    pliki, zrodla = pliki_pythona(korzen), _Pliki()
    bledy = sprawdz_moduly(korzen, pliki, zrodla)
    for nazwa, miejsca in nieznane_metody(pliki, korzen, zrodla).items():
        bledy.append(f"{miejsca[0]}: wołana metoda `{nazwa}` nie istnieje w repo ani na liście scripts/wolania-znane.txt"
                     + (f" (i {len(miejsca) - 1} inne miejsca)" if len(miejsca) > 1 else "")
                     + "; własną zdefiniuj, metodę biblioteki dopisz: python scripts/wolania.py --dopisz " + nazwa)
    return bledy


def main(argv: list[str] | None = None) -> int:
    argv = sys.argv[1:] if argv is None else argv
    if argv[:1] == ["--dopisz"]:
        nowe = [n for n in argv[1:] if n.isidentifier()]
        stare = ZNANE.read_text(encoding="utf-8").splitlines() if ZNANE.is_file() else []
        naglowek = [l for l in stare if l.startswith("#")]
        nazwy = sorted({l.strip() for l in stare if l.strip() and not l.startswith("#")} | set(nowe))
        ZNANE.write_text("\n".join([*naglowek, *nazwy]) + "\n", encoding="utf-8", newline="\n")
        print(f"dopisane: {', '.join(nowe) or 'nic'} (razem {len(nazwy)})")
        return 0
    bledy = sprawdz()
    for b in bledy:
        print(f"  ✗ {b}")
    print(f"Wołania: {len(bledy)} błędów")
    return 1 if bledy else 0


if __name__ == "__main__":
    sys.exit(main())
