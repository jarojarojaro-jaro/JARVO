"""Wspólne dla testów natywnie_*.py: katalogi instalacji, jej stan na dysku i procesy. Sama biblioteka standardowa;
wszystko, co robi Jarvo, testy wołają poleceniem `jarvo` tej instalacji."""
from __future__ import annotations

import json
import os
import platform as _platform
import re
import shutil
import socket
import stat
import subprocess
import sys
import time
from dataclasses import dataclass
from pathlib import Path

WINDOWS = os.name == "nt"
MACOS = sys.platform == "darwin"
NO_WINDOW = getattr(subprocess, "CREATE_NO_WINDOW", 0)
EXE = ".exe" if WINDOWS else ""
SEKRET = re.compile(r"TOKEN|KEY|SECRET|PASS|HASLO|KLUCZ|AUTH|COOKIE", re.I)
ZNACZNIK_POLECENIA = "Jarvo natywnie (jarvo instaluj)"
FAKE = "JARVO_FAKE_KOD"
PORT_PANELU = 9119
MB, GB = 2 ** 20, 2 ** 30


@dataclass(frozen=True)
class Uklad:
    root: Path
    program: Path
    dane: Path
    stan: Path
    logi: Path
    cache: Path
    build: Path

    @property
    def jarvo_dane(self) -> Path:
        return self.dane / "jarvo"

    @property
    def bin_floty(self) -> Path:
        return self.program / "bin-floty"


def korzen_domyslny(env: dict) -> Path:
    if WINDOWS:
        return Path(env.get("LOCALAPPDATA") or Path.home() / "AppData" / "Local") / "Jarvo"
    if MACOS:
        return Path.home() / ".jarvo"
    return Path(env.get("XDG_DATA_HOME") or Path.home() / ".local" / "share") / "jarvo"


def uklad(env: dict | None = None) -> Uklad:
    env = dict(os.environ if env is None else env)
    domyslny = korzen_domyslny(env)
    root = Path(env.get("JARVO_ROOT") or domyslny).expanduser().absolute()
    if WINDOWS or MACOS or not ten_sam_katalog(root, domyslny):
        logi, cache = root / "logi", root / "cache"
    else:
        logi = Path(env.get("XDG_STATE_HOME") or Path.home() / ".local" / "state") / "jarvo" / "logi"
        cache = Path(env.get("XDG_CACHE_HOME") or Path.home() / ".cache") / "jarvo"
    return Uklad(root=root, program=root / "program", dane=root / "dane", stan=root / "stan", logi=logi, cache=cache,
                 build=root / "build")


def platforma() -> str:
    arm = (_platform.machine() or "").lower() in ("arm64", "aarch64")
    system = "windows" if WINDOWS else "macos" if MACOS else "linux"
    return f"{system}-{'arm64' if arm else 'x64'}"


# ---------------------------------------------------------------- stan instalacji

def wczytaj_json(p: Path) -> dict:
    try:
        dane = json.loads(Path(p).read_text(encoding="utf-8-sig"))
    except (OSError, ValueError):
        return {}
    return dane if isinstance(dane, dict) else {}


def biezace(u: Uklad) -> dict:
    return wczytaj_json(u.program / "current.json")


def narzedzia(u: Uklad) -> dict:
    return wczytaj_json(u.stan / "narzedzia.json")


def srodowisko(u: Uklad) -> dict[str, str]:
    """Otoczenie procesów Jarva: `<stan>/srodowisko.json` z instalacji na otoczeniu tego procesu bez sekretów."""
    env = {k: v for k, v in os.environ.items() if not SEKRET.search(k)}
    jarva = {k: str(v) for k, v in wczytaj_json(u.stan / "srodowisko.json").items()}
    sciezka = os.pathsep.join(x for x in (jarva.pop("PATH", str(u.bin_floty)), env.get("PATH", "")) if x)
    env.update(jarva)
    env.update({"PATH": sciezka, "JARVO_ROOT": str(u.root), "HERMES_HOME": str(u.dane), "PYTHONUTF8": "1"})
    return env


def hermes_python(u: Uklad) -> Path:
    biez = biezace(u)
    if biez.get("hermes_python"):
        return Path(biez["hermes_python"])
    venv = wczytaj_json(Path(str(biez.get("hermes"))) / ".jarvo-hermes.json").get("srodowisko")
    return Path(str(venv)) / ("Scripts/python.exe" if WINDOWS else "bin/python")


def argv_hermesa(u: Uklad, *argumenty: str) -> list[str]:
    return [str(hermes_python(u)), "-P", "-m", "hermes_cli.main", *argumenty]


def argv_jarva(u: Uklad, *argumenty: str) -> list[str]:
    """Program `jarvo` bieżącej wersji wprost (na Windows aktualizacja podmienia `jarvo.cmd` w trakcie biegu)."""
    return [str(Path(str(biezace(u).get("app"))) / "bin" / f"jarvo{EXE}"), "--korzen", str(u.root), *argumenty]


def wersja_kodu(app: Path | str | None) -> str | None:
    """Pełny SHA wersji: `.jarvo-wersja` albo HEAD kopii repo."""
    if not app:
        return None
    try:
        sha = (Path(app) / ".jarvo-wersja").read_text(encoding="utf-8").strip().lower()
    except OSError:
        r = subprocess.run(["git", "-C", str(app), "rev-parse", "HEAD"], capture_output=True, text=True,
                           creationflags=NO_WINDOW)
        sha = r.stdout.strip().lower()
    return sha if re.fullmatch(r"[0-9a-f]{40}", sha) else None


def ustawienia(u: Uklad) -> dict[str, str]:
    return {k: str(v).strip() for k, v in wczytaj_json(u.stan / "ustawienia.json").items() if str(v or "").strip()}


def port_panelu(env: dict) -> int:
    wartosc = str(env.get("JARVO_PANEL_PORT") or "").strip()
    return int(wartosc) if wartosc.isdigit() else PORT_PANELU


def adres_panelu(env: dict) -> str:
    return f"http://127.0.0.1:{port_panelu(env)}/jarvo"


def usluga(status: dict, nazwa: str) -> dict:
    """Usługa nadzorcy z `jarvo status --json`."""
    stan = (status.get("serwis") or {}).get("stan") or {}
    return (stan.get("uslugi") or {}).get(nazwa) or {}


# ---------------------------------------------------------------- polecenie w PATH

def polecenie_wlasciciela(u: Uklad) -> Path | None:
    """~/.local/bin/jarvo, gdy to polecenie tej instalacji (macOS i Linux)."""
    plik = Path.home() / ".local" / "bin" / "jarvo"
    try:
        tekst = plik.read_text(encoding="utf-8", errors="replace")
    except OSError:
        return None
    if ZNACZNIK_POLECENIA not in tekst:
        return None
    inny = re.search(r"--korzen (\"[^\"]*\"|'[^']*'|\S+)", tekst)
    korzen = inny.group(1).strip("\"'") if inny else korzen_domyslny(dict(os.environ))
    return plik if ten_sam_katalog(korzen, u.root) else None


def systemowy(nazwa: str) -> str | None:
    """Program systemu pełną ścieżką (goła nazwa na Windows szuka najpierw w bieżącym katalogu)."""
    if WINDOWS:
        p = Path(os.environ.get("SystemRoot") or r"C:\Windows") / "System32" / f"{nazwa}.exe"
        return str(p) if p.is_file() else None
    return shutil.which(nazwa, path=os.pathsep.join([os.environ.get("PATH", ""), "/usr/sbin", "/sbin", "/usr/bin",
                                                     "/bin"]))


# ---------------------------------------------------------------- pliki

def ten_sam_katalog(a: Path | str, b: Path | str) -> bool:
    if os.path.normcase(os.path.abspath(a)) == os.path.normcase(os.path.abspath(b)):
        return True
    try:
        return os.path.samefile(a, b)
    except OSError:
        return False


def jest_dowiazaniem(p: Path) -> bool:
    return os.path.islink(p) or bool(getattr(os.path, "isjunction", lambda _p: False)(p))


def cel_dowiazania(p: Path) -> Path | None:
    cel = Path(os.path.realpath(p))
    return cel if jest_dowiazaniem(p) and cel.is_dir() else None


def rozmiar(p: Path) -> int:
    """Bajty katalogu bez wchodzenia w dowiązania; plik z kilkoma nazwami liczony raz."""
    suma, znane = 0, set()
    for katalog, _podkatalogi, pliki in os.walk(p):
        for nazwa in pliki:
            try:
                st = os.lstat(os.path.join(katalog, nazwa))
            except OSError:
                continue
            if (st.st_dev, st.st_ino) not in znane or not st.st_ino:
                znane.add((st.st_dev, st.st_ino))
                suma += st.st_size
    return suma


def usun_drzewo(p: Path) -> None:
    def odblokuj(funkcja, sciezka, _blad):              # pliki tylko do odczytu na Windows
        try:
            os.chmod(sciezka, stat.S_IWRITE | stat.S_IREAD | stat.S_IEXEC)
            funkcja(sciezka)
        except OSError:
            pass
    shutil.rmtree(p, onerror=odblokuj)


def w_katalogu(sciezka: str | None, katalog: Path) -> bool:
    if not sciezka:
        return False
    s, k = (os.path.normcase(os.path.realpath(x)) for x in (sciezka, katalog))
    return s == k or s.startswith(k + os.sep)


def zawiera_sciezke(tekst: str, katalog: Path) -> bool:
    """Ścieżka katalogu w wierszu polecenia, zakończona separatorem, cudzysłowem albo spacją (nie `…/JarvoTest`)."""
    postaci = {str(katalog), os.path.realpath(katalog)}
    return any(re.search(re.escape(k) + r"(?=[\\/\"'\s]|$)", tekst, re.I if WINDOWS or MACOS else 0)
               for k in postaci)


# ---------------------------------------------------------------- procesy i porty

@dataclass(frozen=True)
class Proces:
    pid: int
    rodzic: int
    program: str
    polecenie: str

    def opis(self) -> str:
        return f"{re.split(r'[\\/]', self.program)[-1] or '?'} (PID {self.pid})"


def procesy() -> list[Proces]:
    if WINDOWS:
        r = subprocess.run([systemowy("WindowsPowerShell\\v1.0\\powershell") or "powershell", "-NoProfile", "-Command",
                            "[Console]::OutputEncoding=[Text.Encoding]::UTF8; Get-CimInstance Win32_Process | "
                            "Select-Object ProcessId,ParentProcessId,ExecutablePath,CommandLine | ConvertTo-Json"],
                           capture_output=True, creationflags=NO_WINDOW, check=True)
        return [Proces(p["ProcessId"], p["ParentProcessId"], p["ExecutablePath"] or "", p["CommandLine"] or "")
                for p in json.loads(r.stdout.decode("utf-8", "replace"))]
    wynik = []
    r = subprocess.run(["ps", "-axwwo", "pid=,ppid=,args="], capture_output=True, text=True, errors="replace",
                       check=True)
    for linia in r.stdout.splitlines():
        pid, rodzic, polecenie = (linia.split(None, 2) + [""])[:3]
        try:
            program = os.readlink(f"/proc/{pid}/exe")
        except OSError:
            program = polecenie.split(" ", 1)[0]
        wynik.append(Proces(int(pid), int(rodzic), program, polecenie))
    return wynik


def uzywaja(katalog: Path, lista: list[Proces]) -> list[Proces]:
    """Procesy z programem albo ścieżką z `katalog` w poleceniu, bez tego testu i jego przodków."""
    rodzice = {p.pid: p.rodzic for p in lista}
    pomin, pid = set(), os.getpid()
    while pid and pid not in pomin:
        pomin.add(pid)
        pid = rodzice.get(pid, 0)
    return [p for p in lista if p.pid not in pomin
            and (w_katalogu(p.program, katalog) or zawiera_sciezke(p.polecenie, katalog))]


def port_zajety(port: int) -> bool:
    try:
        with socket.create_connection(("127.0.0.1", port), timeout=0.5):
            return True
    except OSError:
        return False


def uruchom_w_tle(argv: list[str], env: dict, log: Path) -> int:
    """Proces odłączony od tego terminala, na Windows też od zadania (Job) rodzica, gdy ono na to pozwala."""
    log.parent.mkdir(parents=True, exist_ok=True)
    with open(log, "ab") as wyj:
        kw = dict(stdin=subprocess.DEVNULL, stdout=wyj, stderr=subprocess.STDOUT, env=env)
        if not WINDOWS:
            return subprocess.Popen(argv, start_new_session=True, **kw).pid
        flagi = NO_WINDOW | subprocess.CREATE_NEW_PROCESS_GROUP
        try:
            return subprocess.Popen(argv, creationflags=flagi | subprocess.CREATE_BREAKAWAY_FROM_JOB, **kw).pid
        except OSError:
            return subprocess.Popen(argv, creationflags=flagi, **kw).pid


def wpis_aplikacji() -> bool:
    """Wpis „Jarvo” na liście aplikacji Windows (HKCU, Uninstall)."""
    if not WINDOWS:
        return False
    import winreg
    try:
        winreg.CloseKey(winreg.OpenKey(winreg.HKEY_CURRENT_USER,
                                       r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Jarvo"))
        return True
    except OSError:
        return False


def autostart(u: Uklad) -> bool:
    """Czy system ma wpis startu Jarva z tego korzenia (systemd, LaunchAgents, Harmonogram zadań albo Run)."""
    if WINDOWS:
        import winreg
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, r"Software\Microsoft\Windows\CurrentVersion\Run") as k:
            wpisy = [str(winreg.EnumValue(k, i)[1]) for i in range(winreg.QueryInfoKey(k)[1])]
        r = subprocess.run([systemowy("schtasks") or "schtasks", "/Query", "/XML"], capture_output=True,
                           creationflags=NO_WINDOW)
        wpisy.append(r.stdout.decode("utf-16" if r.stdout[:2] == b"\xff\xfe" else "oem", "replace"))
        return any(zawiera_sciezke(w, u.root) for w in wpisy)
    katalog = Path.home() / ("Library/LaunchAgents" if MACOS else ".config/systemd/user")
    return any(zawiera_sciezke(p.read_text("utf-8", "replace"), u.root)
               for p in katalog.glob("*.plist" if MACOS else "*.service") if p.is_file())


# ---------------------------------------------------------------- atrapa modelu

class Atrapa:
    """`jarvo skrypt atrapa_modelu` na 127.0.0.1 z dziennikiem zapytań (JSONL)."""

    def __init__(self, u: Uklad, dziennik: Path, port: int = 0, odpowiedzi: dict[str, str] | None = None):
        if not port:
            with socket.socket() as s:
                s.bind(("127.0.0.1", 0))
                port = s.getsockname()[1]
        self.port, self.dziennik = port, dziennik
        dziennik.parent.mkdir(parents=True, exist_ok=True)
        argv = argv_jarva(u, "skrypt", "atrapa_modelu", "--port", str(port), "--dziennik", str(dziennik))
        if odpowiedzi:
            plik = dziennik.with_name("atrapa-odpowiedzi.json")
            plik.write_text(json.dumps(odpowiedzi, ensure_ascii=False), encoding="utf-8")
            argv += ["--odpowiedzi", str(plik)]
        self.proc = subprocess.Popen(argv, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                                     stderr=subprocess.DEVNULL, creationflags=NO_WINDOW)
        koniec = time.monotonic() + 15
        while not port_zajety(port):
            if self.proc.poll() is not None or time.monotonic() > koniec:
                self.zamknij()
                raise RuntimeError(f"atrapa modelu nie wstała na porcie {port}")
            time.sleep(0.1)

    def adres(self, profil: str) -> str:
        return f"http://127.0.0.1:{self.port}/p/{profil}/v1"

    def zapytania(self, profil: str) -> list[dict]:
        wynik = []
        try:
            linie = self.dziennik.read_text(encoding="utf-8", errors="replace").splitlines()
        except OSError:
            return wynik
        for linia in linie:
            try:
                z = json.loads(linia)
            except ValueError:                          # linia właśnie dopisywana
                continue
            if str(z.get("_sciezka", "")).startswith(f"/p/{profil}/"):
                wynik.append(z)
        return wynik

    def zamknij(self) -> None:
        self.proc.kill()
        self.proc.wait()
