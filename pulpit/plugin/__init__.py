"""Wtyczka jarvo-pulpit: cienki styk Hermesa z silnikiem `jarvo skrypt silnik` i logiką w Ruście (`jarvo-pulpit`).

W Pythonie zostaje tylko to, co musi żyć w procesie Hermesa:
- uruchamianie podprocesu `<app>/bin/jarvo skrypt silnik <ekran>` (w próbach `JARVO_PULPIT_BIN`),
- rozmowa JSON Lines i sprzątanie bezczynnego procesu (`atexit`),
- wywołania API Hermesa (`tools.computer_use.tool._should_route_through_aux_vision`, `hermes_constants.get_hermes_dir`),
- `register`.

Zamek pulpitu (`zajmij`), `program_z_manifestu` (przez `jarvo_logika_instalacji::przy_uzyciu`), zapis/rotacja zrzutu,
składanie odpowiedzi `wynik`, stałe/schemat i `dostepny()` są w Ruście (`rust/jarvo-pulpit`).
"""
from __future__ import annotations

import atexit
import json
import os
import subprocess
import sys
import threading
import time
from pathlib import Path
from typing import Any, Dict, List, Optional

_REPO = os.environ.get("JARVO_REPO") or str(Path(__file__).resolve().parents[2])
if _REPO not in sys.path:
    sys.path.append(_REPO)

from jarvo.wtyczki import pulpit as _pulpit_hak  # noqa: E402

_ENV_KLUCZE = (
    "JARVO_ROOT", "HERMES_HOME", "HERMES_KANBAN_TASK", "JARVO_PULPIT_DISPLAY",
    "DISPLAY", "JARVO_HERMES_PYTHON", "HOME", "USERPROFILE", "PATH", "TMPDIR", "TEMP", "TMP",
)


def _env() -> Dict[str, str]:
    return {k: os.environ[k] for k in _ENV_KLUCZE if k in os.environ}


_STALE = _pulpit_hak({}, "stale")
NAZWA: str = _STALE["nazwa"]
BEZCZYNNOSC: float = _STALE["bezczynnosc"]
ZAJETE_S: float = _STALE["zajete_s"]
ZRZUTY: int = _STALE["zrzuty"]
CZASY: Dict[str, float] = _STALE["czasy"]
DZIALANIA = frozenset(_STALE["dzialania"])
AKCJE: List[str] = _STALE["akcje"]
Z_MANIFESTU = tuple(_STALE["z_manifestu"])
SCHEMAT: Dict[str, Any] = _STALE["schemat"]


def _binarka() -> str:
    """Znajduje program `jarvo` tej samej wersji (w próbach `JARVO_PULPIT_BIN`, w instalacji `<app>/bin/jarvo`)."""
    proba = os.environ.get("JARVO_PULPIT_BIN", "").strip()
    if proba:
        return proba
    app = os.environ.get("JARVO_REPO", "")
    if not app:
        tu = Path(__file__).resolve().parent
        if tu.parts[-2:] == ("pulpit", "plugin"):
            app = str(tu.parents[1])
    if app:
        return str(Path(app) / "bin" / ("jarvo.exe" if os.name == "nt" else "jarvo"))
    return "jarvo"


# ---------------------------------------------------------------------------------------------- silnik

class _Silnik:
    """Proces `jarvo skrypt silnik <ekran>` z rozmową JSON w wierszach; jedno polecenie naraz."""

    def __init__(self) -> None:
        ekran = os.environ.get("JARVO_PULPIT_DISPLAY") or os.environ.get("DISPLAY") or ":0"
        self.p = subprocess.Popen([_binarka(), "skrypt", "silnik", ekran], stdin=subprocess.PIPE,
                                  stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                                  env={**os.environ, "JARVO_PULPIT_LOGI": str(katalog_stanu())},
                                  text=True, encoding="utf-8", bufsize=1)
        self.ostatnio = time.monotonic()
        self.n = 0
        gotowy = self._linia(30.0)
        if not gotowy.get("gotowy"):
            self.zamknij()
            raise RuntimeError(gotowy.get("blad") or "silnik pulpitu nie wstał")

    def _linia(self, czas: float) -> dict:
        wynik_l: List[str] = []
        w = threading.Thread(target=lambda: wynik_l.append(self.p.stdout.readline()), daemon=True)
        w.start()
        w.join(czas)
        if not wynik_l:
            self.zamknij()
            raise TimeoutError(f"silnik pulpitu nie odpowiedział w {czas:g} s")
        if not wynik_l[0]:
            raise ConnectionError("silnik pulpitu zakończył pracę")
        try:
            return json.loads(wynik_l[0])
        except ValueError:
            return {"ok": False, "blad": "silnik pulpitu odpowiedział nie po JSON-owemu"}

    def zyje(self) -> bool:
        return self.p.poll() is None

    def wywolaj(self, argumenty: dict, czas: float) -> dict:
        self.n += 1
        self.ostatnio = time.monotonic()
        self.p.stdin.write(json.dumps({"id": self.n, "argumenty": argumenty}, ensure_ascii=False) + "\n")
        self.p.stdin.flush()
        odp = self._linia(czas)
        self.ostatnio = time.monotonic()
        return odp

    def zamknij(self) -> None:
        try:
            self.p.stdin.close()
        except OSError:
            pass
        try:
            self.p.wait(timeout=3)
        except subprocess.TimeoutExpired:
            self.p.kill()


_LOCK = threading.Lock()
_STAN: Dict[str, Any] = {"silnik": None, "sprzatacz": None}


def _sprzataj() -> None:
    while True:
        time.sleep(60)
        with _LOCK:
            s = _STAN["silnik"]
            if s is not None and time.monotonic() - s.ostatnio > BEZCZYNNOSC:
                s.zamknij()
                _STAN["silnik"] = None


def _silnik() -> _Silnik:
    s = _STAN["silnik"]
    if s is None or not s.zyje():
        s = _STAN["silnik"] = _Silnik()
        if _STAN["sprzatacz"] is None:
            _STAN["sprzatacz"] = threading.Thread(target=_sprzataj, daemon=True, name="jarvo-pulpit-sprzatanie")
            _STAN["sprzatacz"].start()
    return s


@atexit.register
def _koniec() -> None:
    s = _STAN.get("silnik")
    if s is not None:
        s.zamknij()


# ---------------------------------------------------------------------------------------------- delegacje do Rusta

def katalog_stanu() -> Path:
    return Path(_pulpit_hak({}, "katalog_stanu", env=_env()))


def kto() -> str:
    return str(_pulpit_hak({}, "kto", env=_env()))


def zajmij(klucz: str, teraz: Optional[float] = None) -> Optional[str]:
    return _pulpit_hak({}, "zajmij", klucz=klucz, teraz=teraz, env=_env())


def program_z_manifestu(nazwa: str) -> List[str]:
    return list(_pulpit_hak({}, "program_z_manifestu", nazwa=nazwa, env=_env()))


def _obraz_natywnie() -> bool:
    """Czy model główny dostaje obraz w wyniku narzędzia (ta sama decyzja co `capture` computer_use Hermesa)."""
    try:
        from tools.computer_use.tool import _should_route_through_aux_vision
    except Exception:  # noqa: BLE001 - poza Hermesem (testy, wiersz poleceń): obraz natywnie
        return True
    return not _should_route_through_aux_vision()


def _katalog_cache_obrazow() -> Optional[str]:
    try:
        from hermes_constants import get_hermes_dir
        return str(get_hermes_dir("cache/images", "image_cache"))
    except Exception:  # noqa: BLE001
        return None


def _zapisz_zrzut(b64: str) -> Optional[str]:
    return _pulpit_hak({}, "zapisz_zrzut", b64=b64, cache_dir=_katalog_cache_obrazow(), env=_env())


def wynik(odp: dict) -> Any:
    return _pulpit_hak({}, "wynik", odp=odp, obraz_natywnie=_obraz_natywnie(),
                       cache_dir=_katalog_cache_obrazow(), env=_env())


def obsluz(args: Dict[str, Any], **kontekst: Any) -> Any:
    args = dict(args or {})
    akcja = str(args.get("akcja") or "zobacz")
    if akcja not in AKCJE:
        return "BŁĄD pulpit: akcja " + ", ".join(AKCJE)
    if akcja in DZIALANIA:
        klucz = f"{os.getpid()}:{kontekst.get('session_id') or kontekst.get('task_id') or ''}"
        zajete = zajmij(klucz)
        if zajete:
            return "ODMOWA: " + zajete
    try:
        for k in ([args] if akcja == "uruchom" else []) + [k for k in (args.get("kroki") or [])
                                                            if isinstance(k, dict) and k.get("akcja") == "uruchom"]:
            if str(k.get("program") or "").strip().lower() in Z_MANIFESTU:
                k["polecenie"] = program_z_manifestu(str(k["program"]).strip().lower())
    except (RuntimeError, OSError, subprocess.SubprocessError) as e:
        return f"BŁĄD pulpit: {e}"
    with _LOCK:
        try:
            s = _silnik()
            return wynik(s.wywolaj(args, CZASY.get(akcja, 60.0)))
        except (RuntimeError, ConnectionError, TimeoutError, OSError) as e:
            stary = _STAN.get("silnik")
            if stary is not None:
                stary.zamknij()
            _STAN["silnik"] = None
            return f"BŁĄD pulpit: {e}"


def dostepny() -> bool:
    """Prawdziwy warunek nowego silnika `jarvo skrypt silnik` (bez dotykania ekranu `:0`)."""
    return bool(_pulpit_hak({}, "dostepny", binarka=_binarka(), env=_env()))


def register(ctx) -> None:
    ctx.register_tool(name="pulpit", toolset="pulpit", schema=SCHEMAT, handler=obsluz, check_fn=dostepny, emoji="🖱️",
                      description="Pulpit serwera: programy z oknami (zobacz, klik, pisz, klawisz, okna, uruchom, kroki)")


if __name__ == "__main__":       # próba z wiersza poleceń: python3 pulpit/plugin/__init__.py '{"akcja": "zobacz"}'
    w = obsluz(json.loads(sys.argv[1]) if len(sys.argv) > 1 else {"akcja": "zobacz"})
    print(w if isinstance(w, str) else w["text_summary"])
