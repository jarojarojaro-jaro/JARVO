"""Rozbiór wyrażeń w wersji Pythona Hermesa, bez wykonywania kodu agenta."""
from __future__ import annotations

import ast
import os
import re
import shlex
import tempfile
from typing import Any, Dict, List, Optional, Tuple

_ZMIENNE_ZNANE = re.compile(r"^(?:HERMES_\w+|JARVO_\w+|TERMINAL_CWD)$")
_PY_SCIEZKI = frozenset({"Path", "PurePath", "PosixPath", "WindowsPath", "PurePosixPath", "PureWindowsPath", "fspath",
                         "str", "abspath", "realpath", "normpath", "expanduser", "join"})
_PY_METODY = frozenset({"expanduser", "resolve", "absolute", "as_posix", "__fspath__", "__str__"})


def _py_nazwa(n: Any) -> str:
    """Nazwa z kropkami (os.path.join, shutil.rmtree); "" gdy u podstawy nie stoi nazwa."""
    czesci: List[str] = []
    while isinstance(n, ast.Attribute):
        czesci.append(n.attr)
        n = n.value
    if not isinstance(n, ast.Name):
        return ""
    czesci.append(n.id)
    return ".".join(reversed(czesci))


class _PyWartosci:
    """Wartości napisów w kodzie Pythona bez jego uruchamiania: stałe, f-napisy ze znanymi zmiennymi, Path(…) / „x”,
    os.path.join, expanduser, Path.home(), os.environ["HOME"], tempfile.mkdtemp(). Reszta = None (nie wiadomo)."""

    def __init__(self, cwd: Optional[str], dom: str, tmp: list[str]) -> None:
        self.cwd, self.dom = cwd, dom
        self.tmp = os.path.join(tmp[0] if tmp else tempfile.gettempdir(), "jarvo-zgody-tmp")
        self.zm: Dict[str, Optional[str]] = {}

    def _env(self, nazwa: Optional[str]) -> Optional[str]:
        if nazwa in ("HOME", "USERPROFILE"):
            return self.dom
        if nazwa in ("TMPDIR", "TEMP", "TMP"):
            return self.tmp
        if nazwa == "PWD":
            return self.cwd
        return os.environ.get(nazwa) if nazwa and _ZMIENNE_ZNANE.match(nazwa) else None

    def zbierz(self, drzewo: Any) -> None:
        """Przypisania w kolejności z kodu; nazwa przypisana dwa razy różnie, w pętli albo jako parametr = None."""
        wiazania: List[Tuple[int, int, str, Any, bool]] = []      # (linia, kolumna, nazwa, wyrażenie, tymczasowy)

        def nazwy(cel: Any) -> List[str]:
            return [w.id for w in ast.walk(cel) if isinstance(w, ast.Name)]

        for w in ast.walk(drzewo):
            poz = (getattr(w, "lineno", 0), getattr(w, "col_offset", 0))
            if isinstance(w, ast.Assign):
                for cel in w.targets:
                    for nz in nazwy(cel):
                        wiazania.append((*poz, nz, w.value if isinstance(cel, ast.Name) else None, False))
            elif isinstance(w, (ast.AnnAssign, ast.NamedExpr)) and isinstance(w.target, ast.Name):
                wiazania.append((*poz, w.target.id, w.value, False))
            elif isinstance(w, (ast.AugAssign, ast.For, ast.AsyncFor, ast.comprehension)):
                for nz in nazwy(w.target):
                    wiazania.append((*poz, nz, None, False))
            elif isinstance(w, ast.withitem) and w.optional_vars is not None:
                tymczasowy = isinstance(w.context_expr, ast.Call) and \
                    _py_nazwa(w.context_expr.func).endswith("TemporaryDirectory")
                for nz in nazwy(w.optional_vars):
                    wiazania.append((getattr(w.context_expr, "lineno", 0), 0, nz, None, tymczasowy))
            elif isinstance(w, (ast.FunctionDef, ast.AsyncFunctionDef, ast.Lambda)):
                for a in w.args.args + w.args.posonlyargs + w.args.kwonlyargs + \
                        [x for x in (w.args.vararg, w.args.kwarg) if x]:
                    wiazania.append((*poz, a.arg, None, False))
            elif isinstance(w, ast.ExceptHandler) and w.name:
                wiazania.append((*poz, w.name, None, False))
        for _, _, nz, wyr, tymczasowy in sorted(wiazania, key=lambda x: (x[0], x[1])):
            wartosc = self.tmp if tymczasowy else (self.wartosc(wyr) if wyr is not None else None)
            self.zm[nz] = wartosc if (nz not in self.zm or self.zm[nz] == wartosc) else None

    def wartosc(self, n: Any, gl: int = 0) -> Optional[str]:
        if n is None or gl > 30:
            return None
        w = lambda x: self.wartosc(x, gl + 1)          # noqa: E731
        if isinstance(n, ast.Constant):
            return n.value if isinstance(n.value, str) else None
        if isinstance(n, ast.JoinedStr):
            czesci = []
            for v in n.values:
                x = str(v.value) if isinstance(v, ast.Constant) else (w(v.value) if isinstance(v, ast.FormattedValue)
                                                                       else None)
                if x is None:
                    return None
                czesci.append(x)
            return "".join(czesci)
        if isinstance(n, ast.Name):
            return self.zm.get(n.id)
        if isinstance(n, ast.BinOp) and isinstance(n.op, (ast.Div, ast.Add)):
            a, b = w(n.left), w(n.right)
            if a is None or b is None:
                return None
            return os.path.join(a, b) if isinstance(n.op, ast.Div) else a + b
        if isinstance(n, ast.Subscript) and _py_nazwa(n.value) in ("os.environ", "environ"):
            return self._env(w(n.slice))
        if isinstance(n, ast.Attribute) and n.attr == "parent":
            x = w(n.value)
            return os.path.dirname(x.rstrip("/\\")) if x else None
        if not isinstance(n, ast.Call):
            return None
        f, pelna = n.func, _py_nazwa(n.func)
        argi = [w(a) for a in n.args]
        if isinstance(f, ast.Attribute) and f.attr in _PY_METODY and not n.args:
            return w(f.value)                           # Path(…).expanduser(), p.resolve()
        if isinstance(f, ast.Attribute) and f.attr == "joinpath":
            baza = w(f.value)
            return None if baza is None or None in argi else os.path.join(baza, *argi)
        if pelna in ("Path.home", "pathlib.Path.home"):
            return self.dom
        if pelna in ("Path.cwd", "pathlib.Path.cwd", "os.getcwd"):
            return self.cwd
        if pelna in ("os.environ.get", "environ.get", "os.getenv", "getenv") and argi:
            return self._env(argi[0]) or (argi[1] if len(argi) > 1 else None)
        if pelna.rsplit(".", 1)[-1] in ("mkdtemp", "gettempdir") and pelna.startswith(("tempfile.", "mkdtemp",
                                                                                         "gettempdir")):
            return self.tmp
        ostatnia = pelna.rsplit(".", 1)[-1] if pelna else ""
        if ostatnia in _PY_SCIEZKI:
            if not n.args:
                return self.cwd if ostatnia.endswith("Path") else None
            return None if None in argi else os.path.join(*argi)
        return None

    def polecenie(self, n: Any) -> Optional[str]:
        """Polecenie powłoki z os.system(…)/subprocess.run(…): napis albo lista (nieznany element → $(:))."""
        if isinstance(n, (ast.List, ast.Tuple)):
            czesci = [self.wartosc(e) for e in n.elts]
            return " ".join(shlex.quote(c) if c is not None else "$(:)" for c in czesci) if czesci else None
        return self.wartosc(n)


def _py_pid(n: Any, *, grupa: bool = False) -> Optional[int]:
    """PID z os.kill(…)/os.killpg(…) w kodzie Pythona: stała liczba (killpg: grupa, czyli ujemny); None = nie wiadomo."""
    znak = 1
    if isinstance(n, ast.UnaryOp) and isinstance(n.op, ast.USub):
        znak, n = -1, n.operand
    if not (isinstance(n, ast.Constant) and isinstance(n.value, int) and not isinstance(n.value, bool)):
        return None
    pid = znak * n.value
    return -pid if grupa and pid > 0 else pid


def rozbierz(kod: str, cwd: str | None, dom: str, tmp: list[str]) -> dict | None:
    try:
        drzewo = ast.parse(kod)
    except (SyntaxError, ValueError, RecursionError, MemoryError):
        return None
    ocena = _PyWartosci(cwd, dom, tmp)
    ocena.zbierz(drzewo)
    calls, strings = [], []
    for w in ast.walk(drzewo):
        if isinstance(w, ast.Constant) and isinstance(w.value, str):
            strings.append(w.value)
        if not isinstance(w, ast.Call):
            continue
        f = w.func
        attr = isinstance(f, ast.Attribute)
        last = f.attr if attr else f.id if isinstance(f, ast.Name) else ""
        delete = w.args[0] if w.args else next(
            (k.value for k in w.keywords if k.arg in ("path", "name", "args", "cmd")), None)
        read = w.args[0] if w.args else next(
            (k.value for k in w.keywords if k.arg in ("file", "path", "name", "filename", "src")), None)
        args = [ocena.wartosc(a) for a in w.args]
        kw = {}
        for k in w.keywords:
            if k.arg is not None:
                kw.setdefault(k.arg, ocena.wartosc(k.value))
        shell = ocena.polecenie(delete)
        calls.append(dict(full=_py_nazwa(f), last=last, attr=attr,
                          receiver=ocena.wartosc(f.value) if attr else None, args=args, kw=kw,
                          delete=args[0] if args else ocena.wartosc(delete),
                          read=args[0] if args else ocena.wartosc(read), has_delete=delete is not None,
                          show=ast.unparse(delete) if delete is not None else "?",
                          pid=_py_pid(delete, grupa=last == "killpg"), shell_delete=shell,
                          shell_read=shell if read is delete else ocena.polecenie(read)))
    return {"calls": calls, "strings": strings}
