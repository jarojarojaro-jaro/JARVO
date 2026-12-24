"""Wspólne narzędzia testów floty Jarvo: import skryptów po ścieżce, kopia repo do modyfikacji i znaczniki systemów.

Znaczniki (docs/NATYWNIE.md, etap E1): `posix_only` (Linux i macOS), `windows_only`, `linux_only`, `wymaga_bash`
(prawdziwy bash: na Windows tylko Git Bash, nigdy System32\\bash.exe, który uruchamia WSL), `wymaga_symlinku`
(zwykły użytkownik Windows nie tworzy symlinków bez trybu dewelopera). Test na złym systemie jest pomijany z powodem.
"""

from __future__ import annotations

import atexit
import importlib.util
import os
import shutil
import signal
import subprocess
import sys
import tempfile
from functools import lru_cache
from pathlib import Path

import pytest

REPO = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(REPO / "scripts"))
sys.path.insert(0, str(Path(__file__).resolve().parent))      # tests/atrapy.py
sys.path.insert(0, str(Path(__file__).resolve().parent / "live"))      # tests/live/natywnie_wspolne.py
# koder wideo Wideografa i eksportu edytora w testach to x264: polecenia ffmpeg nie zależą od karty graficznej
# komputera, a atrapy subprocess.run nie udają próby karty (edytor.karta_vaapi); wybór kodera sprawdzają testy
# z jawnym JARVO_WIDEO_KODER
os.environ.setdefault("JARVO_WIDEO_KODER", "cpu")
# testy publicznego repo nie widzą nakładki prywatnej z otoczenia (docs/FLEET.md „Agenci biznesowi”): testy nakładki
# ustawiają JARVO_NAKLADKA same (tests/test_nakladka.py)
os.environ.pop("JARVO_NAKLADKA", None)


def pytest_sessionstart(session):
    """Moduł natywny jarvo_rdzen (rust/README.md) zgodny z rust/: bez niego pakiet jarvo się nie importuje, a moduł
    z innego rust/ testowałby stary kod. Jeden czytelny błąd na starcie zamiast tysięcy błędów importu."""
    import rdzen
    try:
        if rdzen.aktualny(REPO) or session.config.option.collectonly and os.environ.get("JARVO_UDAWANY_SYSTEM"):
            return                       # samo zebranie (scripts/testy.py szybko) nie sprawdza kodu z rust/
        stan = "nieaktualny (zbudowany z innego rust/)" if rdzen.plik_modulu(REPO).is_file() else "brak"
    except rdzen.BladRdzenia as e:
        stan = str(e)
    pytest.exit(f"moduł natywny jarvo_rdzen: {stan}; zbuduj moduł: python scripts/rdzen.py zapewnij", returncode=4)


WINDOWS = os.name == "nt"
LINUX = sys.platform.startswith("linux")
ZNACZNIKI = {
    "posix_only": "tylko Linux i macOS (np. skrypty bash instalatora z kontenerem)",
    "windows_only": "tylko Windows",
    "linux_only": "tylko Linux",
    "wymaga_bash": "potrzebny prawdziwy bash (na Windows Git Bash)",
    "wymaga_symlinku": "potrzebne symlinki (Windows bez trybu dewelopera ich nie tworzy)",
}


@lru_cache(maxsize=1)
def bash() -> str | None:
    """Ścieżka prawdziwego basha albo None (na Windows tylko Git Bash, nigdy WSL)."""
    if not WINDOWS:
        return shutil.which("bash")
    git = shutil.which("git")
    kandydaci = [Path(git).resolve().parents[1] / "bin" / "bash.exe"] if git else []
    kandydaci.append(Path(os.environ.get("ProgramFiles", r"C:\Program Files")) / "Git" / "bin" / "bash.exe")
    return next((str(k) for k in kandydaci if k.is_file()), None)


if WINDOWS:
    # Goły `bash` w argv trafia na Windows do System32\bash.exe (CreateProcess szuka w System32 przed PATH), czyli
    # do WSL: u właściciela uruchamiało to Ubuntu ze starą flotą. W testach podmieniamy go na Git Bash, a `wsl`
    # blokujemy. 
    _popen_init = subprocess.Popen.__init__

    def _bez_wsl(self, args, *a, **kw):
        if isinstance(args, (list, tuple)) and args:
            pierwszy = os.path.basename(str(args[0])).lower()
            if pierwszy in ("wsl", "wsl.exe"):
                raise FileNotFoundError("testy nie uruchamiają WSL (docs/NATYWNIE.md f2)")
            if pierwszy in ("bash", "bash.exe") and (os.path.dirname(str(args[0])) == ""
                                                     or "system32" in str(args[0]).lower()):
                b = bash()
                if b is None:
                    raise FileNotFoundError("bash: na Windows tylko Git Bash (System32\\bash.exe to WSL)")
                args = [b, *args[1:]]
        _popen_init(self, args, *a, **kw)

    subprocess.Popen.__init__ = _bez_wsl


@lru_cache(maxsize=1)
def symlinki() -> bool:
    """Czy ten użytkownik może tworzyć symlinki (Windows: tryb dewelopera albo administrator)."""
    if not WINDOWS:
        return True
    with tempfile.TemporaryDirectory() as d:
        try:
            os.symlink(d, os.path.join(d, "proba"), target_is_directory=True)
            return True
        except OSError:
            return False


def pytest_configure(config):
    for nazwa, opis in ZNACZNIKI.items():
        config.addinivalue_line("markers", f"{nazwa}: {opis}")


def pytest_collection_modifyitems(config, items):
    for item in items:
        powod = None
        if "posix_only" in item.keywords and WINDOWS:
            powod = ZNACZNIKI["posix_only"]
        elif "windows_only" in item.keywords and not WINDOWS:
            powod = ZNACZNIKI["windows_only"]
        elif "linux_only" in item.keywords and not LINUX:
            powod = ZNACZNIKI["linux_only"]
        elif "wymaga_bash" in item.keywords and bash() is None:
            powod = ZNACZNIKI["wymaga_bash"]
        elif "wymaga_symlinku" in item.keywords and not symlinki():
            powod = ZNACZNIKI["wymaga_symlinku"]
        if powod:
            item.add_marker(pytest.mark.skip(reason=powod))


def uruchom_bash(*argv: str, **kw) -> subprocess.CompletedProcess:
    """`bash argv...` prawdziwym bashem (test z `wymaga_bash`), domyślnie z przechwyceniem wyjścia w UTF-8."""
    b = bash()
    if b is None:
        pytest.skip(ZNACZNIKI["wymaga_bash"])
    kw.setdefault("capture_output", True)
    kw.setdefault("text", True)
    if kw.get("text"):
        kw.setdefault("encoding", "utf-8")
    return subprocess.run([b, *argv], **kw)


@pytest.fixture
def lokalne_http(monkeypatch):
    """Odpowiedzi HTTP profili na porcie testu, bez połączenia z usługą zewnętrzną."""
    from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
    from threading import Event, Thread

    koniec = Event()
    odpowiedzi, zapytania = {}, []

    class Serwer(BaseHTTPRequestHandler):
        def do_GET(self):
            zapytania.append((self.path, self.headers.get("User-Agent")))
            odpowiedz = odpowiedzi.get(self.path, (404, ""))
            if odpowiedz is None:
                koniec.wait(10)
                return
            kod, tresc = odpowiedz
            self.send_response(kod)
            if kod == 302:
                self.send_header("Location", tresc)
            self.send_header("Content-Type", "text/html; charset=utf-8")
            self.end_headers()
            self.wfile.write(tresc if isinstance(tresc, bytes) else tresc.encode())

    monkeypatch.setenv("no_proxy", "127.0.0.1")
    with ThreadingHTTPServer(("127.0.0.1", 0), Serwer) as serwer:
        watek = Thread(target=serwer.serve_forever, args=(0.02,))
        watek.start()
        try:
            yield f"http://127.0.0.1:{serwer.server_port}", odpowiedzi, zapytania
        finally:
            koniec.set()
            serwer.shutdown()
            watek.join()


_SZABLONY: dict[str, Path] = {}


def z_szablonu(klucz: str, cel: Path, buduj) -> None:
    """Zawartość `cel` z `buduj(katalog)`, liczona raz na proces testów i kopiowana do każdego testu (zasiew skarbca
    z historią git to 1 do 2 s u nas i wielokrotność tego na Windowsie, a test zmienia tylko swoją kopię).
    `buduj` nie może zapisywać w katalogu jego własnej ścieżki ani zależeć od testu, który woła pierwszy."""
    if klucz not in _SZABLONY:
        wzor = Path(tempfile.mkdtemp(prefix="jarvo-szablon-"))
        atexit.register(shutil.rmtree, wzor, ignore_errors=True)
        buduj(wzor)
        _SZABLONY[klucz] = wzor
    shutil.copytree(_SZABLONY[klucz], cel, symlinks=True, dirs_exist_ok=True)


def load_script(rel: str, name: str | None = None):
    """Importuje skrypt (np. profiles/jarvo/scripts/patrol.py) jako moduł, bez uruchamiania main()."""
    path = REPO / rel
    mod_name = name or "jarvo_test_" + rel.replace("/", "_").replace("-", "_").removesuffix(".py")
    spec = importlib.util.spec_from_file_location(mod_name, path)
    module = importlib.util.module_from_spec(spec)
    sys.modules[mod_name] = module
    spec.loader.exec_module(module)
    return module


@pytest.fixture(autouse=True)
def _bez_danych_jarva(monkeypatch):
    """Test nie widzi danych i skarbca żywego Jarva z otoczenia terminala (25.11: `JARVO_KNOWLEDGE_DIR` w powłoce
    operatora i testy skryptów kalendarzy nadpisały notatki kalendarzy w Mózgu danymi testowymi); kto ich potrzebuje,
    ustawia je w teście na `tmp_path`."""
    monkeypatch.delenv("JARVO_DATA_DIR", raising=False)
    monkeypatch.delenv("JARVO_KNOWLEDGE_DIR", raising=False)


# Obsługa sygnałów to stan całego procesu testów: test, który ją zmienia i nie przywraca, psuje wszystkie następne.
# 18.11: zrodlo.main() w teście ustawiało SIGPIPE=SIG_DFL; potem pierwszy zapis do zamkniętego potoku zabijał worker
# xdist bez śladu („node down: Not properly terminated” w losowym teście, ~95% biegów -n 4). SIGKILL i SIGSTOP
# nie mają obsługi.
SYGNALY = sorted(set(signal.valid_signals()) - {getattr(signal, "SIGKILL", None), getattr(signal, "SIGSTOP", None)})


@pytest.fixture(autouse=True)
def _sygnaly_bez_zmian():
    """Test kończy się z tą samą obsługą sygnałów procesu, z którą zaczął; zmienioną przywraca i zgłasza jako błąd
    (kod pod testem ustawia sygnały tylko w `if __name__ == "__main__"` albo przywraca je sam; test: monkeypatch)."""
    przed = {s: signal.getsignal(s) for s in SYGNALY}
    yield
    zmienione = []
    for s, obsluga in przed.items():
        if signal.getsignal(s) != obsluga:
            nazwa = signal.Signals(s).name if s in signal.Signals._value2member_map_ else f"sygnał {s}"
            zmienione.append(f"{nazwa}: {obsluga!r} → {signal.getsignal(s)!r}")
            if obsluga is not None:
                signal.signal(s, obsluga)
    if zmienione:
        pytest.fail("test zmienił obsługę sygnałów procesu testów (przywrócona): " + "; ".join(zmienione),
                    pytrace=False)
