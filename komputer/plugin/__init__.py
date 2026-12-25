"""Wtyczka jarvo-komputer: cienki styk Hermesa z programem `jarvo-komputer wtyczka`.

Cała logika narzędzia `komputer` (akcje, ścieżki, 3DS, kanał `ster`, MCP przez bramkę, schemat i teksty) jest
w Ruście w `rust/jarvo-komputer/src/wtyczka/`. Ten plik tylko zleca Hermesowi hak i narzędzie, uruchamia program
obok `jarvo` (`<app>/jarvo/jarvo-komputer[.exe]`, w próbach `JARVO_KOMPUTER_BIN`) i wymienia z nim żądania JSON
Lines przez prywatny potok stdin/stdout. Bez sekretów w argv i bez uruchamiania Pythona z Rusta.
"""
from __future__ import annotations

import atexit
import itertools
import json
import os
import subprocess
import sys
import threading
from pathlib import Path
from typing import Any, Dict, List, Optional

NAZWA = "jarvo-komputer"
GRUPA_ENV = "JARVO_KOMPUTER_GRUPA"
KARTA_EKRANU_ENV = "JARVO_KOMPUTER_KARTA"
ROZMOWA_ENV = "JARVO_KOMPUTER_ROZMOWA"
ZNACZNIK = "_jarvo_rozmowa"

_ENV_KLUCZE = (
    "JARVO_ROOT", "HERMES_HOME", "HERMES_CUA_DRIVER_CMD", "JARVO_REPO",
    "JARVO_KOMPUTER_GRUPA", "JARVO_KOMPUTER_KARTA", "JARVO_KOMPUTER_ROZMOWA",
    "HERMES_KANBAN_TASK", "HERMES_KANBAN_BOARD",
    "HOME", "USERPROFILE", "PATH", "PATHEXT", "TMPDIR", "TEMP", "TMP", "SystemRoot", "ComSpec",
)
_ENV_LOCK = threading.Lock()


def _env() -> Dict[str, str]:
    with _ENV_LOCK:
        return {k: os.environ[k] for k in _ENV_KLUCZE if k in os.environ}


def _zastosuj_env(zmiany: Any) -> None:
    if not isinstance(zmiany, dict):
        return
    with _ENV_LOCK:
        ustaw = zmiany.get("ustaw")
        if isinstance(ustaw, dict):
            for k, v in ustaw.items():
                if isinstance(k, str) and isinstance(v, str):
                    os.environ[k] = v
        usun = zmiany.get("usun")
        if isinstance(usun, list):
            for k in usun:
                if isinstance(k, str):
                    os.environ.pop(k, None)


def _binarka() -> str:
    proba = os.environ.get("JARVO_KOMPUTER_BIN", "").strip()
    if proba:
        return proba
    app = os.environ.get("JARVO_REPO", "")
    if not app:
        tu = Path(__file__).resolve().parent
        if tu.parts[-2:] == ("komputer", "plugin"):
            app = str(tu.parents[1])
    if app:
        return str(Path(app) / "jarvo" / ("jarvo-komputer.exe" if os.name == "nt" else "jarvo-komputer"))
    return "jarvo-komputer"


class BrakBramki(RuntimeError):
    pass


class _BladMostu(RuntimeError):
    pass


class _Most:
    """Jeden proces `jarvo-komputer wtyczka` i prywatny potok JSON Lines (żądania z `id`, odpowiedzi po `id`)."""

    def __init__(self) -> None:
        self._lock = threading.Lock()
        self._zapis = threading.Lock()
        self._id_lock = threading.Lock()
        self._cv = threading.Condition()
        self._id = itertools.count(1)
        self._p: Optional[subprocess.Popen] = None
        self._odp: Dict[Any, dict] = {}
        self._koniec = False

    def _czytaj(self, p: subprocess.Popen) -> None:
        try:
            for linia in iter(p.stdout.readline, b""):
                try:
                    msg = json.loads(linia)
                except ValueError:
                    continue
                if not isinstance(msg, dict):
                    continue
                with self._cv:
                    if self._p is not p:
                        break
                    self._odp[msg.get("id")] = msg
                    self._cv.notify_all()
        except (OSError, ValueError):
            pass
        finally:
            with self._cv:
                if self._p is p:
                    self._koniec = True
                    self._cv.notify_all()

    def _zamknij_proces(self) -> None:
        p = self._p
        self._p = None
        if p is None:
            return
        try:
            if p.stdin:
                p.stdin.close()
        except (OSError, ValueError):
            pass
        try:
            p.wait(5)
        except subprocess.TimeoutExpired:
            p.kill()
            try:
                p.wait(2)
            except (OSError, subprocess.TimeoutExpired):
                pass
        with self._cv:
            self._koniec = True
            self._cv.notify_all()

    def _start(self) -> None:
        with self._lock:
            if self._p is not None and self._p.poll() is None and not self._koniec:
                return
            self._zamknij_proces()
            p = subprocess.Popen([_binarka(), "wtyczka"], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                 stderr=subprocess.DEVNULL, bufsize=0)
            with self._cv:
                self._p = p
                self._odp = {}
                self._koniec = False
            threading.Thread(target=self._czytaj, args=(p,), daemon=True,
                             name="jarvo-komputer-wtyczka").start()

    def zapytaj(self, op: str, **pola: Any) -> Any:
        with self._id_lock:
            ident = next(self._id)
        req: Dict[str, Any] = {"id": ident, "op": op, "pid": os.getpid(), "env": _env()}
        req.update(pola)
        dane = (json.dumps(req, ensure_ascii=False) + "\n").encode("utf-8", "replace")
        self._start()
        p = self._p
        try:
            with self._zapis:
                p.stdin.write(dane)
                p.stdin.flush()
        except (OSError, ValueError) as e:
            with self._cv:
                if self._p is p:
                    self._koniec = True
                    self._odp.clear()
                    self._cv.notify_all()
            raise _BladMostu(str(e)) from None
        with self._cv:
            while ident not in self._odp and not self._koniec:
                self._cv.wait()
            msg = self._odp.pop(ident, None)
        if msg is None:
            raise _BladMostu("program wtyczki zakończył pracę")
        _zastosuj_env(msg.get("env"))
        if not msg.get("ok"):
            blad = msg.get("blad")
            if msg.get("kod") == "brak_bramki":
                raise BrakBramki(str(blad))
            raise _BladMostu(str(blad or "błąd programu wtyczki"))
        return msg.get("wynik")

    def zamknij_klientow(self) -> None:
        with self._lock:
            p = self._p
        if p is None or p.poll() is not None:
            return
        try:
            self.zapytaj("zamknij_wszystkie")
        except Exception:  # noqa: BLE001 - sprzątanie przy wyjściu
            pass

    def zamknij(self) -> None:
        with self._lock:
            self._zamknij_proces()


_MOST = _Most()


def grupa_ekranu() -> str:
    """Klucz grupy ekranu procesu Hermesa (Rust ustawia go w env odpowiedzi; tu tylko zlecenie)."""
    return _MOST.zapytaj("grupa_ekranu")


def rozmowa_sesji(session_id: Any) -> str:
    return _MOST.zapytaj("rozmowa_sesji", session_id=session_id)


def adres_natywny(root: str) -> str:
    return _MOST.zapytaj("adres_natywny", root=str(root))


def _wywolanie_bramki() -> List[str]:
    return _MOST.zapytaj("wywolanie_bramki")


_CZASY_AKCJE = ("patrz", "idz", "czekaj", "kroki", "odtworz", "autoryzacja")


def obsluz(args: Dict[str, Any], **kontekst: Any) -> str:
    if isinstance(args, dict) and args.get("akcja") in _CZASY_AKCJE:
        grupa_ekranu()                    # klucz w otoczeniu przed startem bramki computer_use
    kon = {k: kontekst[k] for k in ("session_id", "task_id") if k in kontekst}
    return _MOST.zapytaj("obsluz", args=args, kontekst=kon)


def _poczta_zamiast_telefonu(tool_name="", args=None, session_id="", **_):
    try:
        return _MOST.zapytaj("poczta_zamiast_telefonu", tool_name=tool_name, args=args,
                             session_id=session_id)
    except (OSError, _BladMostu):
        return None


def _drzewo(elementy: list) -> List[str]:
    return _MOST.zapytaj("drzewo", elementy=elementy)


def _opis_migawki(sc: Dict[str, Any]) -> List[str]:
    return _MOST.zapytaj("opis_migawki", sc=sc)


def _stan(odp: Dict[str, Any]) -> Dict[str, Any]:
    return _MOST.zapytaj("stan_odp", odp=odp)


def _zamknij_wszystkie() -> None:
    _MOST.zamknij_klientow()


_START: Dict[str, Any] = {}
_START_LOCK = threading.Lock()
_ROZMOWA_WATKU: Dict[int, str] = {}


def zwiaz_computer_use() -> bool:
    """Rozmowa Hermesa w otoczeniu bramek computer_use (JARVO_KOMPUTER_ROZMOWA)."""
    try:
        from tools.computer_use import cua_backend, tool
    except Exception:  # noqa: BLE001 - Hermes bez computer_use albo w innej wersji: klucz bez rozmowy
        return False
    if getattr(tool._get_backend, ZNACZNIK, False):
        return True
    get_backend, child_env = tool._get_backend, cua_backend.cua_driver_child_env

    def _get_backend(session_id: str = ""):
        with _START_LOCK:
            _START.update(rozmowa=rozmowa_sesji(session_id), watek=threading.get_ident())
            try:
                return get_backend(session_id=session_id)
            finally:
                _START.clear()

    def cua_driver_child_env(base_env=None):
        env = child_env(base_env)
        watek = threading.get_ident()
        rozmowa = _START.get("rozmowa")
        if rozmowa is not None and _START.get("watek") != watek:     # pętla bramki startowanej teraz
            if len(_ROZMOWA_WATKU) > 256:
                _ROZMOWA_WATKU.clear()
            _ROZMOWA_WATKU[watek] = rozmowa
        else:
            rozmowa = _ROZMOWA_WATKU.get(watek, "")
        if rozmowa:
            env[ROZMOWA_ENV] = rozmowa
        else:
            env.pop(ROZMOWA_ENV, None)
        return env

    setattr(_get_backend, ZNACZNIK, True)
    setattr(cua_driver_child_env, ZNACZNIK, True)
    tool._get_backend, cua_backend.cua_driver_child_env = _get_backend, cua_driver_child_env
    return True


def ponawiaj_po_zamknieciu() -> bool:
    """Po restarcie Komputera bramka computer_use łączy się od nowa zamiast „Connection closed”."""
    try:
        from mcp.shared.exceptions import MCPError
        from mcp.types import CONNECTION_CLOSED
        from tools.computer_use.cua_backend_session import _CuaDriverSession
    except Exception:  # noqa: BLE001 - inna wersja Hermesa albo mcp: zostaje zachowanie Hermesa
        return False
    stara = _CuaDriverSession._is_closed_session_error
    if getattr(stara, ZNACZNIK, False):
        return True

    def _is_closed_session_error(exc: Exception) -> bool:
        return (isinstance(exc, MCPError) and getattr(getattr(exc, "error", None), "code", None) == CONNECTION_CLOSED
                or stara(exc))

    setattr(_is_closed_session_error, ZNACZNIK, True)
    _CuaDriverSession._is_closed_session_error = staticmethod(_is_closed_session_error)
    return True


def register(ctx) -> None:
    ctx.register_hook("pre_tool_call", _poczta_zamiast_telefonu)
    grupa_ekranu()
    zwiaz_computer_use()
    ponawiaj_po_zamknieciu()
    r = _MOST.zapytaj("rejestracja")
    ctx.register_tool(name=r["name"], toolset=r["toolset"], schema=r["schema"], handler=obsluz,
                      emoji=r["emoji"], description=r["description"])


def _na_wyjscie() -> None:
    _MOST.zamknij_klientow()
    _MOST.zamknij()


atexit.register(_na_wyjscie)


def __getattr__(name: str) -> Any:
    if name == "SCHEMAT":
        return _MOST.zapytaj("schemat")
    if name == "KROK_SCHEMAT":
        return _MOST.zapytaj("krok_schemat")
    if name == "CZASY":
        return _MOST.zapytaj("czasy")
    if name in ("WYLACZONY", "DALEJ"):
        teksty = _MOST.zapytaj("teksty")
        return teksty["wylaczony"] if name == "WYLACZONY" else teksty["dalej"]
    raise AttributeError(name)


if __name__ == "__main__":       # healthcheck toolboxa Jarva: python3 komputer/plugin/__init__.py stan
    akcja = sys.argv[1] if len(sys.argv) > 1 else "stan"
    if akcja not in {"stan", "dziennik"}:       # z wiersza poleceń tylko odczyt, bez prośby do właściciela
        sys.exit("użycie: __init__.py stan|dziennik")
    wynik = json.loads(obsluz({"akcja": akcja}))
    print(json.dumps(wynik, ensure_ascii=False, indent=1))
    sys.exit(0 if wynik.get("ok") else 1)
