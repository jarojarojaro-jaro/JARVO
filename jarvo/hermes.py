"""Hermes natywnie z przypięcia (docs/NATYWNIE.md: H01, H02, H03, H13, H16, H23, H24, I13; c3 punkt 5, c4).

Hermesa stawiamy jego własnym menedżerem (`pm`, katalog pm/ w repo Hermesa; decyzja właściciela 20.12.2026), a nie
jego instalatorami (scripts/install.ps1 i install.sh ustawiają HERMES_HOME i PATH użytkownika). Pin (repo, tag,
commit, wersja, dodatki) jest w jednym miejscu: vendor/natywne.yaml, czytany przez `manifest.hermes(app)`.

`zainstaluj`  `git clone --filter=blob:none --no-checkout` do `<program>/hermes/<commit[:12]>.new`, potem
              `git -c core.longpaths=true -c core.autocrlf=false checkout <commit>` i kontrola `rev-parse HEAD`;
              dopiero zgodny checkout dostaje nazwę `<commit[:12]>` (przerwany klon nie udaje gotowego), już bez .git,
              website i tests (ODCHUDZANIE: commit w `.hermes_build_sha`, jak w obrazie Hermesa). Potem kroki pm
              (_zaleznosci), każdy z otoczeniem bez zmiennych właściciela (_env_pm):
              1. pieczęć `install-stamp.json` skryptem Hermesa (scripts/write_install_stamp.py): wersja i commit dla
                 checkoutu bez .git, aktualizacje poza Hermesem (`--update-mechanism external`) i sklep narzędzi
                 `<program>/hermes-store` (`--runtime-dir`), wspólny dla wersji Hermesa;
              2. `<python> -m pm.cli install --without chromium --without cua-driver`: narzędzia (Python
                 środowiska, uv, node, pnpm, ffmpeg, ripgrep) z sumami z pm/lock.json i zależności z uv.lock;
                 przeglądarkę Jarvo ma z systemu (jarvo/chrome.py), sterownik pulpitu z manifestu;
              3. `pm install --extra <dodatek>…` dla dodatków z pinu ([all] pm instaluje zawsze);
              4. plik `jarvo_hermes.pth` w paczkach środowiska: checkout pierwszy w sys.path (bez niego Python
                 środowiska importuje kopię kodu, z której pm je budował, bez pieczęci).
              Dom pm to rodzic checkoutu (`HERMES_HOME=<program>/hermes`): stan w `installs/<klucz>/facts.json`,
              środowisko w `installs/<klucz>/environments/<id>/venv`; proces Hermesa z HERMES_HOME danych Jarva
              znajduje je przez rodzica checkoutu. Domu pm w checkoucie ani HERMES_INSTALL_STATE_DIR nie używamy
              (doctor Hermesa: „install out of sync”). `python` z manifestu tylko uruchamia pm. Błąd sumy albo locka
              kończy instalację wyjątkiem, bez instalacji w zastępstwie. Znacznik `.jarvo-hermes.json` (commit,
              dodatki, Python uruchamiający pm, katalog środowiska) sprawia, że drugi przebieg nic nie robi, i z niego
              bierze Pythona działający serwis (srodowisko.hermes_python). Inne dodatki przy tym samym commicie to
              same kroki pm w tym samym checkoucie: pm buduje nowe środowisko obok, a znacznik zmienia się dopiero
              po udanej budowie.
`web_dist`    Front dashboardu z web/: node i pnpm ze sklepu pm (`pm env`), `pnpm install --frozen-lockfile
              --filter web...` (pnpm-lock.yaml z sumami) i `pnpm --filter web build` do hermes_cli/web_dist; sklep
              paczek i cache pnpm w `<cache>/pnpm`. Po zbudowaniu node_modules znikają pod zamkiem hermes.lock:
              znacznik ZNACZNIK_WEB sprawia, że kolejny przebieg frontu nie buduje. Resztki node_modules przy gotowym
              froncie usuwamy bez czekania na zamek (trzyma go drugi instalator: zostają do następnego przebiegu).
              Gdy na zamek czekaliśmy, a front zbudował w tym czasie drugi instalator, dostajemy i tak kopię
              z łatkami Jarva (dist_jarva), nie gołego dista.
              Potem `dist_jarva`: kopia w <program>/web-dist/<skrót> z łatkami Jarva (branding/patch_dashboard.py
              --web --natywnie: tytuł i marka, powłoka /jarvo z przekierowaniem z „/”, polski, bez przycisku
              „Update Hermes” i bez sprawdzania aktualizacji, H16) i to ją web_dist zwraca (HERMES_WEB_DIST panelu,
              S12). hermes_cli/web_dist w checkoucie zostaje bez zmian, pliki Pythona Hermesa też. Skrót liczymy
              z treści dista i plików brandingu: nowa wersja Jarva albo Hermesa = nowy katalog obok, a stary zostaje
              dla działającego panelu do przełączenia current.json (c4). Łatka, która nie pasuje do dista (nowy układ
              plików Hermesa), to ostrzeżenie i front bez brandingu: ścisłe wzory zatrzymują CI (test E2E panelu),
              nie instalację u właściciela (S12).
`konfiguracja_bezpieczna`  config.yaml w HERMES_HOME Jarva przez CLI Hermesa (`config get --json` i `config set`,
              hermes_cli/config.py:3479 i :3603). Klucze z f97608f (I13):
              - security.tirith_enabled: false (domyślne true, config_defaults.py:1753; czyta
                tools/tirith_security.py:53): tirith pobiera binarkę z releases/latest bez sumy (H23).
              - security.allow_lazy_installs: false (config_defaults.py:1765; tools/lazy_deps.py:325): blokuje
                doinstalowywanie paczek z PyPI w locie zawsze; samo HERMES_DISABLE_LAZY_INSTALLS=1 blokuje tylko
                bez trwałego katalogu docelowego (lazy_deps.py:335) (H03).
              - auth.adopt_external_logins: false (config_defaults.py:1724; agent/credential_sources.py:32):
                Jarvo nie pożycza logowań Codex CLI i Claude Code właściciela (H15).
              - updates.check: false (config_defaults.py:2314; hermes_cli/banner.py:388-391 zwraca wtedy None):
                bez pytania GitHuba i bez „Update available … run 'hermes update'” w `--version`
                (_startup_fast.py:214-219), w banerze CLI (banner.py:1011-1017) i w TUI (tui_gateway/server.py:86).
                Panel sam pyta /api/hermes/update/check na stronie System: to ukrywa powłoka Jarva (H16).
              - terminal.home_mode: profile, jeśli ta wersja go zna (config_defaults.py:315; czyta
                hermes_constants.py:1003 przez TERMINAL_HOME_MODE z gateway/run.py:1995 i cli_config_load.py:87).
                Działa tylko, gdy istnieje <HERMES_HOME>/home (hermes_constants.py:941-947), więc go zakładamy (H24).
              - terminal.auto_source_bashrc: false (config_defaults.py:327, domyślnie true): migawka powłoki agenta
                nie wczytuje ~/.profile, ~/.bash_profile i ~/.bashrc właściciela z prawdziwego HOME procesu bramy
                (tools/environments/local.py:707-739 i :942), np. wyeksportowanych tokenów. Wymagany na macOS
                i Linuksie; na Windows f97608f nie czyta tych plików nigdy (local.py:729), więc tam bez przymusu.
              - Windows: terminal.shell_init_files: [<stan>/powloka/<profil>.sh] (config_defaults.py:321;
                local.py:721-748 i :942: Git Bash czyta te pliki przed migawką środowiska terminala). Plik ustawia
                USERPROFILE, APPDATA, LOCALAPPDATA, XDG_CONFIG_HOME, GH_CONFIG_DIR, CODEX_HOME
                i NPM_CONFIG_USERCONFIG w katalogu domowym profilu, bo home_mode przestawia tylko HOME, które czytają
                git i ssh z Git Bash, a programy Windows (gh, codex, npm, python) biorą katalogi z tych zmiennych
                (H24, sekcja d). Leży w <stan>, poza HERMES_WRITE_SAFE_ROOT, więc narzędzia plików agenta go nie
                zmienią; instalacja pisze go od nowa.
              Każde wywołanie ma `-p default` (albo `-p <profil>`): bez niego lepki <HERMES_HOME>/active_profile
              przekierowałby zapis do profilu (hermes_cli/main.py:593). Klucz, którego dana wersja Hermesa nie zna,
              CLI zgłasza jako „Config key not set” (config.py:3626): tirith i home_mode wtedy pomijamy, a brak
              pozostałych zatrzymuje instalację (nowa wersja wymaga przeglądu, czym je zastąpiono).
`wersja`, `argv_hermesa`  `<python środowiska pm> -P -m hermes_cli.main …` (H13): bez polecenia `hermes` w PATH i bez zmiennych
              użytkownika; HERMES_HOME tylko w środowisku procesu. `-P` (Python 3.11+): bieżący katalog nie trafia do
              sys.path, więc json.py podrzucony w katalogu roboczym (HERMES_HOME, do którego piszą agenci, albo folder
              projektu `jarvo chat`) nie podmieni modułu; korzeń checkoutu daje plik jarvo_hermes.pth. Nigdy
              `hermes update` (H16).

Programy (git, python, pnpm) bierzemy tylko po pełnej ścieżce: podanej albo znalezionej w katalogach bezwzględnych z PATH
lub z narzedzia.json, nigdy w bieżącym katalogu. Na Windows shutil.which (Python 3.12+) dokłada bieżący katalog przed
każdą ścieżką, chyba że proces ma NoDefaultCurrentDirectoryInExePath: ustawiamy ją na czas szukania i w środowisku
każdego wywołania (cmd.exe w pnpm i git też nie szuka wtedy w bieżącym katalogu). Programy uruchamiamy na Windows bez
okna konsoli tylko wtedy, gdy sami jej nie mamy (pythonw, przycisk w panelu), żeby Ctrl+C docierało do nich z konsoli;
na POSIX we własnej grupie procesów. Po przerwaniu albo limicie czasu zatrzymujemy całe drzewo procesów, zanim zwolnimy
zamek hermes.lock.
"""
from __future__ import annotations

import contextlib
import hashlib
import json
import os
import re
import shutil
import signal
import stat
import subprocess
import sys
import threading
import time
import urllib.parse
from collections import deque
from datetime import datetime
from pathlib import Path
from typing import Callable, Iterable

from . import przenosne, srodowisko
from .sciezki import WINDOWS, Uklad

ZNACZNIK = srodowisko.ZNACZNIK_HERMESA   # w checkoucie: commit, dodatki, Python uruchamiający pm i katalog środowiska
PIECZEC = "install-stamp.json"           # w checkoucie: wersja i commit dla Hermesa bez .git (pisze jego skrypt)
PLIK_PTH = "jarvo_hermes.pth"            # w paczkach środowiska: checkout pierwszy w sys.path (_dopisz_sciezke)
# narzędzia pm, których Jarvo nie bierze: przeglądarkę ma z systemu (jarvo/chrome.py), sterownik pulpitu z manifestu
BEZ_NARZEDZI_PM = ("chromium", "cua-driver")
_STAN_PM = ("from pm.environments import install_state_dir; from pm.paths import repo_root; "
            "print(install_state_dir(repo_root()))")
ZNACZNIK_WEB = ".jarvo-web-dist.json"    # w checkoucie: commit, z którego zbudowano hermes_cli/web_dist
_BEZ_WSPARCIA = re.compile(r"extras \[([^\]]*)\] are not supported by this Python/platform")
# Checkout bez tego, czego Hermes w pracy nie czyta (jak obraz Hermesa, który nie ma .git): historia gita (.git, ok.
# 0,24 GB), strona dokumentacji (website, 29 MB; czyta ją tylko `hermes update`, którego Jarvo nie woła, H16) i testy
# Pythona (tests, 54 MB). Commit zostaje w `.hermes_build_sha`: z niego Hermes bierze wersję kodu (build_info.py),
# a Jarvo kontrolę pinu (doctor, ponowny przebieg). Zostają tests-js i apps: to workspace'y pnpm z package.json
# korzenia, bez nich `pnpm install` frontu (także `--web-lokalnie`) nie przejdzie.
ODCHUDZANIE = (".git", "website", "tests")
# pnpm install frontu przerwany przez sieć (2.12 natywnie macOS: EIDLETIMEOUT registry.npmjs.org po 7 min) dostaje
# kolejną próbę; pobrane już paczki leżą w sklepie pnpm, więc następna idzie szybciej. Inne błędy kończą krok od razu.
SIEC_PNPM = re.compile(r"\b(EIDLETIMEOUT|ETIMEDOUT|ESOCKETTIMEDOUT|ECONNRESET|ECONNREFUSED|EAI_AGAIN|ENOTFOUND|"
                       r"ENETUNREACH|EPIPE|ERR_PNPM_META_FETCH_FAIL|ERR_PNPM_FETCH_\w+)\b|socket hang up")
PROBY_PNPM = 3
PRZERWA_PNPM_S = 10.0                   # przed próbą n czekamy (n-1) × tyle
# git clone, fetch i checkout kodu Hermesa przerwane przez sieć (14.12 natywnie macOS: „RPC failed; curl 28 Operation
# too slow” przy klonie zatrzymało całą instalację) dostają kolejną próbę. Inne błędy gita kończą krok od razu.
SIEC_GIT = re.compile(r"RPC failed|\bcurl \d+\b|early EOF|expected 'packfile'|unexpected disconnect|Could not resolve host|"
                      r"Connection (?:reset|timed out|refused)|Operation (?:timed out|too slow)|returned error: 5\d\d|TLS connection", re.I)
PROBY_GIT = 3
PRZERWA_GIT_S = 10.0                    # przed próbą n czekamy (n-1) × tyle
# kod tej wersji Jarva (branding/ z łatkami dista); bez resolve(), jak instalator: krótka nazwa 8.3 zostaje ASCII
APP = Path(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
# pliki brandingu, od których zależy łatana kopia dista (patch_dashboard.py --web --natywnie); zmiana = nowy katalog
PLIKI_BRANDINGU = ("patch_dashboard.py", "powloka.json", "powloka.js", "i18n/pl.json", "favicon.ico", "favicon.svg")
# git: długie ścieżki i LF z repo na Windows; bez gc i maintenance w tle (trzymałyby pliki przy zmianie nazwy);
# lowSpeed zrywa zastygłe pobieranie także w fetch i w leniwym dociąganiu blobów przy checkoucie (dzieci gita
# dziedziczą -c przez GIT_CONFIG_PARAMETERS)
GIT_C = ("-c", "core.longpaths=true", "-c", "core.autocrlf=false", "-c", "gc.auto=0",
         "-c", "maintenance.auto=false", "-c", "advice.detachedHead=false",
         "-c", "http.lowSpeedLimit=1000", "-c", "http.lowSpeedTime=120")
# zmienne UV_* z otoczenia, które zostają: dotyczą sieci, nie tego, co i skąd instalujemy
UV_ZOSTAJE = ("UV_NATIVE_TLS", "UV_HTTP_TIMEOUT")
CZAS_CLI = 180                          # s na jedno wywołanie CLI Hermesa (config, --version)

# (klucz, wartość dla `config set`, wartość z `config get --json`, czy wymagany w każdej wersji); na Windows
# dochodzi terminal.shell_init_files z plikiem profilu (_klucze_profilu)
BEZPIECZNE = (
    ("security.tirith_enabled", "false", False, False),
    ("security.allow_lazy_installs", "false", False, True),
    ("auth.adopt_external_logins", "false", False, True),
    ("updates.check", "false", False, True),
    ("terminal.home_mode", "profile", "profile", False),
    ("terminal.auto_source_bashrc", "false", False, not WINDOWS),
)

_SHA = re.compile(r"[0-9a-f]{40}")
_DODATEK = re.compile(r"[a-z0-9][a-z0-9._-]*")
_PROFIL = re.compile(r"[a-z0-9][a-z0-9_-]{0,63}")      # jak hermes_cli/main.py (_PROFILE_NAME_RE)
_POSTEP = re.compile(r"\d{1,3}%")
_ANSI = re.compile(r"\x1b\[[0-9;?]*[A-Za-z]")             # kolory i czyszczenie linii (vite, npm) poza logiem
_URL_Z_HASLEM = re.compile(r"(\w+://)[^/\s@]+@")          # https://ktoś:token@… i https://token@…
_WERSJA = re.compile(r"Hermes Agent v(\d[\w.+-]*)")
_BEZ_CWD = "NoDefaultCurrentDirectoryInExePath"
_ZAMEK_WHICH = threading.Lock()                         # os.environ jest wspólne dla wątków


class BladHermesa(RuntimeError):
    """Instalacja albo konfiguracja Hermesa się nie udała (komunikat po polsku, bez sekretów)."""


def argv_hermesa(checkout: Path, *argumenty: str) -> list[str]:
    """Polecenie CLI Hermesa: python venvu checkoutu + `-P -m hermes_cli.main` + argumenty (H13). `-P`: bez
    bieżącego katalogu w sys.path, więc katalog roboczy nie podmieni modułów (docstring modułu)."""
    return [str(srodowisko.hermes_python(Path(checkout))), "-P", "-m", "hermes_cli.main",
            *(str(a) for a in argumenty)]


def katalog_checkoutu(u: Uklad, commit: str) -> Path:
    """`<program>/hermes/<commit[:12]>`: wersje obok siebie, `jarvo update` robi nowy katalog (H16, c4)."""
    return u.program / "hermes" / commit[:12]


def skrot_srodowiska(python, *reszta: str) -> str:
    """8 znaków sha256 Pythona (ścieżka jak w _ta_sama) i reszty konfiguracji środowiska (backend torch): przyrostek
    katalogu venvu obok gotowego (venvy.katalog_dla)."""
    tekst = "\0".join([os.path.normcase(os.path.abspath(str(python))), *map(str, reszta)])
    return hashlib.sha256(tekst.encode("utf-8")).hexdigest()[:8]


# --- pomocnicze ---------------------------------------------------------------------------------------------------

def _bez_sekretow(tekst: str) -> str:
    """Hasło albo token w adresie (https://ktoś:token@…, https://token@…) nie trafia do logu."""
    return _URL_Z_HASLEM.sub(r"\1***@", tekst)


def _ustaw(env: dict[str, str], klucz: str, wartosc: str) -> None:
    """Ustawia zmienną; na Windows usuwa najpierw tę samą nazwę inną wielkością liter (os.environ ma wielkie)."""
    if WINDOWS:
        for k in [k for k in env if k.upper() == klucz.upper()]:
            del env[k]
    env[klucz] = wartosc


def _bez(env: dict[str, str], *przedrostki: str, zostaw: Iterable[str] = ()) -> dict[str, str]:
    zostaw = {z.upper() for z in zostaw}
    return {k: v for k, v in env.items() if not k.upper().startswith(przedrostki) or k.upper() in zostaw}


def _jawne(katalogi: Iterable[str]) -> list[str]:
    """Same katalogi bezwzględne (bez cudzysłowów z PATH Windows): pusty wpis, `.` albo `bin` to bieżący katalog."""
    wynik = []
    for k in katalogi:
        k = str(k).strip().strip('"')
        if k and Path(k).is_absolute() and k not in wynik:
            wynik.append(k)
    return wynik


def _katalogi_path() -> list[str]:
    return _jawne((os.environ.get("PATH") or "").split(os.pathsep))


def _baza() -> dict[str, str]:
    """os.environ bez zmiennych, które przestawiłyby narzędzia na cudzy Python, venv albo Hermesa (srodowisko.OBCE);
    PATH tylko z katalogów bezwzględnych, a na Windows z NoDefaultCurrentDirectoryInExePath: programy, które
    uruchamiają git, uv i npm (cmd.exe, node, python), też nie biorą niczego z bieżącego katalogu."""
    obce = {o.upper() for o in srodowisko.OBCE}
    env = {k: v for k, v in os.environ.items() if k.upper() not in obce}
    for k in [k for k in env if k.upper() == "PATH"]:
        env[k] = os.pathsep.join(_jawne(env[k].split(os.pathsep)))
    if WINDOWS:
        _ustaw(env, _BEZ_CWD, "1")
    return env


def _szukaj(nazwa: str, katalogi: Iterable[str]) -> str | None:
    """Pełna ścieżka programu `nazwa` z podanych katalogów bezwzględnych albo None. shutil.which zna PATHEXT (.exe,
    .cmd); NoDefaultCurrentDirectoryInExePath w procesie na czas szukania nie pozwala mu zajrzeć do bieżącego
    katalogu (Python 3.12+ robi to na Windows także przy jawnym `path`). Wynik spoza tych katalogów odrzucamy."""
    jawne = _jawne(katalogi)
    if not jawne or not nazwa or os.path.dirname(nazwa):
        return None
    with _ZAMEK_WHICH:
        przed = os.environ.get(_BEZ_CWD)
        if WINDOWS:
            os.environ[_BEZ_CWD] = "1"
        try:
            wynik = shutil.which(nazwa, path=os.pathsep.join(jawne))
        finally:
            if WINDOWS:
                if przed is None:
                    os.environ.pop(_BEZ_CWD, None)
                else:
                    os.environ[_BEZ_CWD] = przed
    if not wynik or not Path(wynik).is_absolute():
        return None
    return wynik if any(_ta_sama(Path(wynik).parent, k) for k in jawne) else None


def _program(sciezka: str | os.PathLike | None, nazwa: str) -> str:
    """Pełna ścieżka programu: podana ścieżka bezwzględna istniejącego pliku albo goła nazwa szukana tylko
    w katalogach bezwzględnych z PATH (shutil.which zna .exe i .cmd na Windows), nigdy w bieżącym katalogu."""
    if sciezka:
        tekst = str(sciezka)
        if os.path.dirname(tekst):
            if not Path(tekst).is_absolute():
                raise BladHermesa(f"Program {nazwa}: potrzebna pełna ścieżka, a jest względna ({tekst}).")
            if Path(tekst).is_file():
                return tekst
        else:
            znaleziony = _szukaj(tekst, _katalogi_path())
            if znaleziony:
                return znaleziony
    raise BladHermesa(f"Nie znalazłem programu {nazwa}" + (f" ({sciezka})." if sciezka else "."))


def _teraz() -> str:
    return datetime.now().astimezone().isoformat(timespec="seconds")


def _ta_sama(a, b) -> bool:
    if not a or not b:
        return False
    return os.path.normcase(os.path.abspath(str(a))) == os.path.normcase(os.path.abspath(str(b)))


def _ma_konsole() -> bool:
    """Czy ten proces ma konsolę (Windows): pythonw i procesy w tle bez okna jej nie mają."""
    if not WINDOWS:
        return False
    try:
        import ctypes
        return bool(ctypes.windll.kernel32.GetConsoleWindow())
    except (AttributeError, OSError):
        return False


def _uruchomienie() -> dict:
    """Argumenty Popen: na Windows CREATE_NO_WINDOW tylko bez własnej konsoli (inaczej mignęłoby okno, a z konsolą
    Ctrl+C dociera też do programu); na POSIX nowa sesja, żeby zatrzymać całą grupę procesów (_zakoncz)."""
    if WINDOWS:
        return {"creationflags": 0 if _ma_konsole() else subprocess.CREATE_NO_WINDOW}
    return {"start_new_session": True}


def _zakoncz(proc: subprocess.Popen) -> None:
    """Zatrzymuje program razem z jego procesami potomnymi (git, uv i npm mają własne) po Ctrl+C albo limicie czasu,
    żeby nic nie pisało dalej w checkoucie ani nie trzymało jego plików, gdy zwalniamy hermes.lock."""
    if proc.poll() is None:
        try:
            if WINDOWS:
                taskkill = Path(os.environ.get("SystemRoot") or r"C:\Windows") / "System32" / "taskkill.exe"
                subprocess.run([str(taskkill), "/PID", str(proc.pid), "/T", "/F"], stdin=subprocess.DEVNULL,
                               stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=60,
                               creationflags=subprocess.CREATE_NO_WINDOW)
            else:
                os.killpg(proc.pid, signal.SIGTERM)
                try:
                    proc.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    pass
                os.killpg(proc.pid, signal.SIGKILL)
        except (OSError, subprocess.SubprocessError):
            pass
        try:
            proc.kill()
        except OSError:
            pass
    try:
        proc.communicate(timeout=15)          # domyka potoki (i wątki czytające communicate na Windows)
    except (OSError, ValueError, subprocess.SubprocessError):
        pass


def _strumien(argv: list, *, cwd: Path, env: dict, log: Callable[[str], None],
              przemilcz: Callable[[str], bool] | None = None) -> tuple[int, list[str]]:
    """Uruchamia program, a jego wyjście (stdout i stderr) przekazuje do `log` linia po linii; paski postępu co 5 s.
    Zwraca kod wyjścia i ostatnie linie (do komunikatu błędu). Wyjątek w trakcie (Ctrl+C) zatrzymuje drzewo procesów."""
    ogon: deque[str] = deque(maxlen=40)
    try:
        proc = subprocess.Popen([str(a) for a in argv], cwd=str(cwd), env=env, stdin=subprocess.DEVNULL,
                                stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, encoding="utf-8",
                                errors="replace", **_uruchomienie())
    except OSError as e:
        raise BladHermesa(f"Nie uruchomię {Path(str(argv[0])).name}: {e}") from None
    ostatni_postep = 0.0
    with proc:
        try:
            for surowa in proc.stdout:
                linia = _bez_sekretow(_ANSI.sub("", surowa).rstrip())
                if not linia.strip():
                    continue
                ogon.append(linia)
                if przemilcz and przemilcz(linia):
                    continue
                if _POSTEP.search(linia) and "100%" not in linia:
                    teraz = time.monotonic()
                    if teraz - ostatni_postep < 5:
                        continue
                    ostatni_postep = teraz
                log(f"    {linia}")
            kod = proc.wait()
        except BaseException:
            _zakoncz(proc)
            raise
    return kod, list(ogon)


def _wywolaj(argv: list, *, env: dict, cwd: Path, opis: str, czas: int = CZAS_CLI) -> subprocess.CompletedProcess:
    """Krótkie wywołanie z przechwyconym wyjściem i limitem czasu (stdin zamknięty: nic nie czeka na człowieka)."""
    argv = [str(a) for a in argv]
    try:
        proc = subprocess.Popen(argv, cwd=str(cwd), env=env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                                stderr=subprocess.PIPE, text=True, encoding="utf-8", errors="replace",
                                **_uruchomienie())
    except OSError as e:
        raise BladHermesa(f"{opis}: nie uruchomię {Path(argv[0]).name}: {e}") from None
    with proc:
        try:
            wyjscie, bledy = proc.communicate(timeout=czas)
        except subprocess.TimeoutExpired:
            _zakoncz(proc)
            raise BladHermesa(f"{opis}: brak odpowiedzi po {czas} s.") from None
        except BaseException:
            _zakoncz(proc)
            raise
    return subprocess.CompletedProcess(argv, proc.returncode, wyjscie, bledy)


def _koncowka(*teksty: str, linie: int = 8) -> str:
    wszystkie = [_bez_sekretow(x) for t in teksty if t for x in t.splitlines() if x.strip()]
    return "\n".join(f"    {x}" for x in wszystkie[-linie:])


def _usun_drzewo(p: Path) -> None:
    """rmtree, który radzi sobie z plikami tylko do odczytu (paczki gita na Windows); onexc dopiero od 3.12."""
    def odblokuj(funkcja, sciezka, _blad):
        os.chmod(sciezka, stat.S_IWRITE)
        funkcja(sciezka)
    if sys.version_info >= (3, 12):
        shutil.rmtree(p, onexc=odblokuj)
    else:
        shutil.rmtree(p, onerror=odblokuj)


def _przenies(z: Path, do: Path, proby: int = 40) -> None:
    """Zmiana nazwy katalogu; na Windows ponawia, gdy plik chwilowo trzyma antywirus albo indeksowanie."""
    for i in range(proby):
        try:
            os.replace(z, do)
            return
        except PermissionError as e:
            if not WINDOWS or i == proby - 1:
                raise BladHermesa(f"Nie mogę zmienić nazwy {z} na {do.name}: {e}. Zamknij programy, które "
                                  "mogą trzymać pliki w tym katalogu, i uruchom instalację jeszcze raz.") from None
            time.sleep(0.25)


def _wyklucz(checkout: Path, *nazwy: str) -> None:
    """Znaczniki Jarva w `.git/info/exclude`: `git status` checkoutu zostaje czysty (doctor może to sprawdzać)."""
    info = checkout / ".git" / "info"
    if not (checkout / ".git").is_dir():
        return
    plik = info / "exclude"
    try:
        tresc = plik.read_text(encoding="utf-8")
    except FileNotFoundError:
        tresc = ""
    brak = [f"/{n}" for n in nazwy if f"/{n}" not in tresc.splitlines()]
    if brak:
        if tresc and not tresc.endswith("\n"):
            tresc += "\n"
        przenosne.zapisz_atomowo(plik, tresc + "".join(f"{b}\n" for b in brak))


# --- git --------------------------------------------------------------------------------------------------------

def _env_git(sufit: Path) -> dict[str, str]:
    """Bez GIT_* z otoczenia (GIT_DIR, GIT_WORK_TREE, GIT_CONFIG_PARAMETERS, GIT_ASKPASS…) i bez okien z pytaniem
    o hasło; GIT_CEILING_DIRECTORIES nie pozwala wejść do repo nad katalogiem Jarva."""
    env = _bez(_baza(), "GIT_")
    env.pop("SSH_ASKPASS", None)
    _ustaw(env, "GIT_TERMINAL_PROMPT", "0")
    _ustaw(env, "GCM_INTERACTIVE", "never")
    _ustaw(env, "GIT_CEILING_DIRECTORIES", str(sufit))
    return env


def _head(git: str, katalog: Path, env: dict) -> str | None:
    if not (katalog / ".git").exists():
        return None
    w = _wywolaj([git, *GIT_C, "rev-parse", "HEAD"], env=env, cwd=katalog, opis="git rev-parse")
    return w.stdout.strip().lower() if w.returncode == 0 else None


def _odchudz(katalog: Path, commit: str) -> None:
    """Commit w `.hermes_build_sha`, potem bez ODCHUDZANIE (opis przy stałej): plik commitu najpierw, więc przerwane
    usuwanie zostawia checkout, który kolejny przebieg rozpozna."""
    przenosne.zapisz_atomowo(katalog / srodowisko.PLIK_COMMITU_HERMESA, commit + "\n")
    for nazwa in ODCHUDZANIE:
        if (katalog / nazwa).exists():
            _usun_drzewo(katalog / nazwa)


def _git_z_sieci(argv: list, *, cwd: Path, env: dict, log, co: str,
                 przed_proba: Callable[[], None] | None = None) -> tuple[int, list[str]]:
    """Polecenie gita, które idzie do sieci (`co`: nazwa do logu). Przerwane przez sieć (SIEC_GIT) dostaje do
    PROBY_GIT prób z przerwą; `przed_proba` sprząta resztki nieudanej próby. Zwraca kod i końcówkę ostatniej próby."""
    for proba in range(1, PROBY_GIT + 1):
        kod, ogon = _strumien(argv, cwd=cwd, env=env, log=log)
        if not kod or proba == PROBY_GIT or not any(SIEC_GIT.search(x) for x in ogon):
            break
        log(f"Hermes: {co} przerwany przez sieć, próba {proba + 1} z {PROBY_GIT} za {PRZERWA_GIT_S * proba:.0f} s…")
        time.sleep(PRZERWA_GIT_S * proba)
        if przed_proba is not None:
            przed_proba()
    return kod, ogon


def _checkout(repo: str, commit: str, docelowy: Path, *, git: str, log) -> None:
    env = _env_git(docelowy.parent)
    if docelowy.exists():
        head = _head(git, docelowy, env) or srodowisko.commit_hermesa(docelowy)
        if head is None:
            raise BladHermesa(f"{docelowy} istnieje, ale nie jest checkoutem gita. Usuń ten katalog i uruchom "
                              "instalację jeszcze raz.")
        if head != commit:
            raise BladHermesa(f"{docelowy} ma commit {head[:12]}, a przypięty jest {commit[:12]}. Usuń ten katalog "
                              "i uruchom instalację jeszcze raz (nie poprawiam cudzych zmian w kodzie Hermesa).")
        _wyklucz(docelowy, ZNACZNIK, ZNACZNIK_WEB)
        return
    nowy = docelowy.with_name(docelowy.name + ".new")
    if nowy.exists():
        try:
            _usun_drzewo(nowy)
        except OSError as e:
            raise BladHermesa(f"Nie mogę usunąć {nowy} (resztki przerwanej instalacji): {e}. Zamknij programy, które "
                              "mogą trzymać pliki w tym katalogu, i uruchom instalację jeszcze raz.") from None
    nowy.parent.mkdir(parents=True, exist_ok=True)
    log(f"Hermes: pobieram kod z {_bez_sekretow(repo)} (git clone bez blobów historii)…")
    kod, ogon = _git_z_sieci([git, *GIT_C, "clone", "--filter=blob:none", "--no-checkout", "--progress",
                              "-c", "core.longpaths=true", "-c", "core.autocrlf=false", repo, str(nowy)],
                             cwd=nowy.parent, env=env, log=log, co="git clone",
                             przed_proba=lambda: _usun_drzewo(nowy) if nowy.exists() else None)
    if kod:
        raise BladHermesa(f"git clone {_bez_sekretow(repo)} nie przeszedł (kod {kod}):\n" + _koncowka(*ogon))
    w = _wywolaj([git, *GIT_C, "cat-file", "-t", commit], env=env, cwd=nowy, opis="git cat-file")
    if w.returncode or w.stdout.strip() != "commit":
        log(f"Hermes: commitu {commit[:12]} nie ma w gałęziach repo, pobieram go wprost…")
        kod, ogon = _git_z_sieci([git, *GIT_C, "fetch", "--filter=blob:none", "origin", commit], cwd=nowy, env=env,
                                 log=log, co="git fetch")
        if kod:
            raise BladHermesa(f"Commitu {commit[:12]} nie ma w {_bez_sekretow(repo)} (git fetch: kod {kod}):\n"
                              + _koncowka(*ogon))
    log(f"Hermes: checkout {commit[:12]} (git dociąga pliki tego commitu, bez paska postępu)…")
    kod, ogon = _git_z_sieci([git, *GIT_C, "checkout", commit], cwd=nowy, env=env, log=log, co="git checkout")
    if kod:
        raise BladHermesa(f"git checkout {commit[:12]} nie przeszedł (kod {kod}):\n" + _koncowka(*ogon))
    head = _head(git, nowy, env)
    if head != commit:
        raise BladHermesa(f"Po checkoucie HEAD to {head or 'nic'}, a przypięty jest {commit}: nie instaluję kodu "
                          "innego niż przypięty.")
    _odchudz(nowy, commit)
    _przenies(nowy, docelowy)


# --- menedżer Hermesa (pm) ----------------------------------------------------------------------------------------

def dom_pm(checkout: Path) -> Path:
    """Katalog stanu pm dla checkoutu: jego rodzic (`<program>/hermes`). pm trzyma tam `installs/<klucz>` ze
    środowiskiem każdego checkoutu, a proces Hermesa z innym HERMES_HOME (dane Jarva) znajduje środowisko właśnie
    przez rodzica checkoutu (pm/environments.py owning_home_root)."""
    return Path(checkout).parent


def sklep_pm(u: Uklad) -> Path:
    """Sklep narzędzi pm (Python, uv, node, pnpm, ffmpeg, ripgrep), wspólny dla wersji Hermesa."""
    return u.program / "hermes-store"


def _env_pm(checkout: Path) -> dict[str, str]:
    """Otoczenie pm: bez zmiennych właściciela, które przestawiłyby uv, npm, pnpm albo Hermesa; HERMES_HOME to dom pm."""
    env = _bez(_baza(), "UV_", "HERMES_", "NPM_", "PNPM_", "PYTHON", zostaw=UV_ZOSTAJE)
    _ustaw(env, "HERMES_HOME", str(dom_pm(checkout)))
    # Windows ARM64: pm buduje OpenSSL przez vcpkg, który domyślnie zapisuje archiwa paczek w %LOCALAPPDATA%\vcpkg
    # właściciela i przepisuje je przy każdym jarvo update; bez cache archiwów vcpkg nie zapisuje nic poza drzewem
    # instalacji OpenSSL, które Hermes i tak trzyma i używa ponownie (scripts/windows-build-deps.ps1)
    _ustaw(env, "VCPKG_BINARY_SOURCES", "clear")
    _ustaw(env, "PYTHONUTF8", "1")                      # wyjście pm w UTF-8 także na Windows (konsola cp1252)
    _ustaw(env, "PYTHONIOENCODING", "utf-8")
    return env


ZAMKI_PNPM = ("pnpm-dir-locks", "pnpm-store-operation-locks")


@contextlib.contextmanager
def _zamki_pnpm():
    """pnpm na Windows zakłada w %LOCALAPPDATA% właściciela katalogi zamków (ZAMKI_PNPM) i bierze to miejsce z systemu,
    nie ze zmiennej procesu, więc katalog zamków, którego przed naszym wywołaniem nie było, po nim usuwamy: komputer
    po odinstalowaniu Jarva jest jak przed instalacją. Katalog z czymkolwiek poza plikami `.lock` zostaje."""
    baza = Path(os.environ.get("LOCALAPPDATA") or "") if WINDOWS else None
    nowe = [baza / n for n in ZAMKI_PNPM if not (baza / n).exists()] if baza and baza.is_dir() else []
    try:
        yield
    finally:
        for k in nowe:
            try:
                if k.is_dir() and all(p.is_file() and p.suffix == ".lock" for p in k.iterdir()):
                    shutil.rmtree(k)
            except OSError:
                pass                                    # zamek trzyma jeszcze inny pnpm właściciela: zostaje


def _pm(python: str, argumenty: list[str], *, opis: str, checkout: Path, env: dict, log) -> None:
    with _zamki_pnpm():
        kod, ogon = _strumien([python, "-m", "pm.cli", *argumenty], cwd=checkout, env=env, log=log)
    if kod:
        raise BladHermesa(f"Hermes: `{opis}` nie przeszedł (kod {kod}). Menedżer Hermesa sprawdza sumy z pm/lock.json "
                          "i uv.lock i niczego nie instaluje w zastępstwie. Ostatnie linie:\n" + _koncowka(*ogon))


def _pieczec(checkout: Path, commit: str, wersja: str, *, python: str, sklep: Path, env: dict) -> None:
    """`install-stamp.json` skryptem Hermesa (scripts/write_install_stamp.py): wersja i commit checkoutu bez .git,
    aktualizacje poza Hermesem (`external`) i katalog sklepu narzędzi pm."""
    if not re.fullmatch(r"\d+\.\d+\.\d+", wersja):
        raise BladHermesa(f"Pin Hermesa: wersja ma postać X.Y.Z (jest {wersja!r}); trafia do install-stamp.json.")
    w = _wywolaj([python, "-I", checkout / "scripts" / "write_install_stamp.py", "--output",
                  checkout / PIECZEC, "--commit", commit, "--base-version", wersja, "--distance", "0",
                  "--source", "jarvo", "--update-mechanism", "external", "--runtime-dir", sklep],
                 env=env, cwd=checkout, opis="pieczęć instalacji Hermesa")
    if w.returncode or not (checkout / PIECZEC).is_file():
        raise BladHermesa(f"Hermes: pieczęć instalacji ({PIECZEC}) nie powstała (kod {w.returncode}):\n"
                          + _koncowka(w.stdout, w.stderr))


def _srodowisko_pm(checkout: Path, *, python: str, env: dict) -> Path:
    """Katalog środowiska (venv), które pm zbudował dla tego checkoutu: z jego zapisu stanu."""
    w = _wywolaj([python, "-c", _STAN_PM], env=env, cwd=checkout, opis="stan pm")
    stan = Path((w.stdout.strip().splitlines() or [""])[-1])
    venv = ((srodowisko.wczytaj_json(stan / "facts.json").get("packages") or {}).get("venv") or {}).get("environment")
    if w.returncode or not venv:
        raise BladHermesa(f"Hermes: pm skończył bez błędu, ale w {stan / 'facts.json'} nie ma środowiska:\n"
                          + _koncowka(w.stdout, w.stderr))
    return Path(venv)


def _dopisz_sciezke(checkout: Path, venv_python: Path, env: dict) -> None:
    """Plik .pth w środowisku: checkout pierwszy w sys.path. Bez niego Python środowiska importuje kopię kodu, z której
    pm je budował (`workspace`, bez pieczęci), a z nim `python -P -m hermes_cli.main` działa bez PYTHONPATH."""
    w = _wywolaj([venv_python, "-I", "-c", "import sysconfig; print(sysconfig.get_paths()['purelib'])"], env=env,
                 cwd=checkout, opis="katalog paczek środowiska Hermesa")
    paczki = Path((w.stdout.strip().splitlines() or [""])[-1])
    if w.returncode or not paczki.is_dir():
        raise BladHermesa(f"Hermes: nie znalazłem katalogu paczek środowiska ({venv_python}):\n"
                          + _koncowka(w.stdout, w.stderr))
    przenosne.zapisz_atomowo(paczki / PLIK_PTH, f"import sys; sys.path.insert(0, {str(checkout)!r})\n")


def _zaleznosci(u: Uklad, docelowy: Path, commit: str, wersja: str, dodatki: list[str], *, python: str, log) -> Path:
    """Kroki pm z docstringu modułu; zwraca katalog środowiska (do znacznika)."""
    env = _env_pm(docelowy)
    _pieczec(docelowy, commit, wersja, python=python, sklep=sklep_pm(u), env=env)
    log("Hermes: narzędzia i zależności menedżerem Hermesa (pm install; sumy z pm/lock.json i uv.lock)…")
    _pm(python, ["install", *(x for n in BEZ_NARZEDZI_PM for x in ("--without", n))], opis="pm install",
        checkout=docelowy, env=env, log=log)
    reszta = [d for d in dodatki if d != "all"]                               # [all] pm instaluje zawsze
    if reszta:
        log(f"Hermes: dodatki ({', '.join(reszta)})…")
        try:
            _pm(python, ["install", *(x for d in reszta for x in ("--extra", d))], opis="pm install --extra",
                checkout=docelowy, env=env, log=log)
        except BladHermesa as e:
            # dodatek bez paczek na ten system (google-chat na Windows ARM): pm odmawia całego polecenia i niczego
            # nie zmienia, więc instalujemy pozostałe
            m = _BEZ_WSPARCIA.search(str(e))
            brak = {x.strip(" '\"") for x in m.group(1).split(",")} if m else set()
            wspierane = [d for d in reszta if d not in brak]
            if not brak or len(wspierane) == len(reszta):
                raise
            log(f"Hermes: dodatki bez paczek na ten system pominięte ({', '.join(sorted(brak & set(reszta)))})")
            if wspierane:
                _pm(python, ["install", *(x for d in wspierane for x in ("--extra", d))], opis="pm install --extra",
                    checkout=docelowy, env=env, log=log)
    venv = _srodowisko_pm(docelowy, python=python, env=env)
    venv_python = venv / ("Scripts/python.exe" if WINDOWS else "bin/python")
    if not venv_python.is_file():
        raise BladHermesa(f"pm skończył bez błędu, ale nie ma {venv_python}.")
    _dopisz_sciezke(docelowy, venv_python, env)
    _usun_zbedne_srodowiska(docelowy, venv, log)
    return venv


def _usun_zbedne_srodowiska(checkout: Path, venv: Path, log) -> None:
    """Środowiska pm tego checkoutu, których nikt nie użyje: każdy krok `pm install` buduje nowe obok (pierwsze bez
    dodatków zostaje po drugim: ok. 0,5 GB). Zostają nowe i to ze znacznika (z niego może jeszcze działać serwis do
    przełączenia wersji); plik zajęty zostawia katalog do następnej instalacji."""
    stare = srodowisko.wczytaj_json(checkout / ZNACZNIK).get("srodowisko")
    zostaja = {Path(venv).parent.resolve()} | ({Path(stare).parent.resolve()} if isinstance(stare, str) and stare else set())
    try:
        katalogi = [k for k in Path(venv).parent.parent.iterdir() if k.is_dir() and not k.is_symlink()]
    except OSError:
        return
    for katalog in katalogi:
        if katalog.resolve() in zostaja:
            continue
        mb = _bajty(katalog) / 1e6
        try:
            _usun_drzewo(katalog)
        except OSError as e:
            log(f"Hermes: {katalog} zostaje do następnej instalacji ({e})")
            continue
        log(f"Hermes: usunięte zbędne środowisko pm {katalog.name} ({mb:.0f} MB)")


def _dowiaz_srodowisko(checkout: Path, log) -> None:
    """`<checkout>/venv` wskazuje środowisko ze znacznika. Proces Hermesa z nazwanym katalogiem stanu
    (HERMES_INSTALL_STATE_DIR) nie czyta zapisu pm o wybranym środowisku i bierze `<checkout>/venv`
    (pm.environments.selected_venv): stamtąd rutyny crona uruchamiają swój skrypt (`dependency environment
    interpreter is missing` bez dowiązania). Windows wybiera Pythona rutyn inaczej, więc brak prawa do dowiązań
    nie zatrzymuje instalacji."""
    venv = srodowisko.wczytaj_json(checkout / ZNACZNIK).get("srodowisko")
    if not isinstance(venv, str) or not venv:
        return
    link = checkout / "venv"
    try:
        if link.is_symlink():
            if Path(os.readlink(link)) == Path(venv):
                return
            link.unlink()
        elif link.exists():
            return                                            # własne środowisko w checkoucie: zostaje
        link.symlink_to(venv, target_is_directory=True)
    except OSError as e:
        log(f"Hermes: bez dowiązania {link} ({e}); rutyny ze skryptem mogą nie znaleźć Pythona środowiska")


def _gotowy(checkout: Path, commit: str, dodatki: list[str]) -> bool:
    """Znacznik z tym commitem i dodatkami oraz Python środowiska na miejscu. Python, który uruchamiał pm, nie ma
    znaczenia: środowisko stoi na Pythonie ze sklepu pm."""
    z = srodowisko.wczytaj_json(checkout / ZNACZNIK)
    return (z.get("commit") == commit and sorted(z.get("dodatki") or []) == sorted(dodatki)
            and bool(z.get("srodowisko")) and srodowisko.hermes_python(checkout).is_file())


def _pin(pin: dict) -> tuple[str, str, list[str], str]:
    commit = str(pin.get("commit") or "").lower()
    repo = str(pin.get("repo") or "")
    dodatki = pin.get("dodatki") or []
    if not _SHA.fullmatch(commit):
        raise BladHermesa(f"Pin Hermesa: commit musi być pełnym SHA (40 znaków), jest {commit[:44]!r}.")
    if not repo.startswith("https://"):
        raise BladHermesa(f"Pin Hermesa: repo tylko przez https (jest {_bez_sekretow(repo)[:60]!r}).")
    try:
        czesci = urllib.parse.urlsplit(repo)
        z_logowaniem = "@" in czesci.netloc or czesci.username is not None or czesci.password is not None
    except ValueError:
        z_logowaniem = True
    if z_logowaniem:
        # git zapisałby pełny adres w <checkout>/.git/config, a token trafiłby też do znacznika i logów
        raise BladHermesa("Pin Hermesa: adres repo bez loginu i tokenu (jest "
                          f"{_bez_sekretow(repo)[:60]!r}); dostęp do prywatnej kopii idzie przez magazyn kluczy.")
    if not isinstance(dodatki, list) or not all(isinstance(d, str) and _DODATEK.fullmatch(d) for d in dodatki):
        raise BladHermesa(f"Pin Hermesa: dodatki to lista nazw extras z pyproject.toml (jest {dodatki!r}).")
    return commit, repo, list(dodatki), str(pin.get("tag") or commit[:12])


def zainstaluj(u: Uklad, pin: dict, *, git, python, log: Callable[[str], None] = print) -> Path:
    """Checkout przypiętego commitu Hermesa i środowisko z jego menedżera (pm) z dodatkami z pinu; zwraca katalog
    checkoutu. `git`, `python`: pełne ścieżki programów (albo nazwy szukane tylko w PATH); `python` tylko uruchamia
    pm, który stawia własny Python środowiska. Gotowa instalacja (znacznik z tym samym commitem i dodatkami) = bez
    żadnego wywołania. Inne dodatki przy tym samym commicie to same kroki pm w tym samym checkoucie: pm buduje nowe
    środowisko obok dotychczasowego, a znacznik (z niego bierze Pythona działający serwis) zmienia się dopiero po
    udanej budowie. Każdy błąd to BladHermesa po polsku."""
    commit, repo, dodatki, tag = _pin(pin)
    python = _program(python, "python")
    docelowy = katalog_checkoutu(u, commit)
    if _gotowy(docelowy, commit, dodatki):
        _dowiaz_srodowisko(docelowy, log)                     # instalacja sprzed dowiązania dostaje je tutaj
        log(f"Hermes {tag} ({commit[:12]}): już zainstalowany w {docelowy}")
        return docelowy
    git = _program(git, "git")
    with przenosne.Zamek(u.stan / "hermes.lock"):
        if _gotowy(docelowy, commit, dodatki):                # drugi instalator mógł skończyć, gdy czekaliśmy
            return docelowy
        _checkout(repo, commit, docelowy, git=git, log=log)
        venv = _zaleznosci(u, docelowy, commit, str(pin.get("wersja") or ""), dodatki, python=python, log=log)
        przenosne.zapisz_atomowo(docelowy / ZNACZNIK, json.dumps({
            "commit": commit, "tag": pin.get("tag"), "wersja": pin.get("wersja"), "repo": _bez_sekretow(repo),
            "dodatki": dodatki, "python": python, "srodowisko": str(venv), "zainstalowano": _teraz(),
        }, ensure_ascii=False, indent=2) + "\n")
        _dowiaz_srodowisko(docelowy, log)
    log(f"Hermes {tag} ({commit[:12]}): gotowy w {docelowy}")
    return docelowy


# --- front dashboardu ---------------------------------------------------------------------------------------------

def _env_pnpm(u: Uklad, checkout: Path) -> tuple[str, dict[str, str]]:
    """(pnpm, otoczenie) z narzędzi pm tego checkoutu (`pm env`: node i pnpm ze sklepu pm, przypięte w pm/lock.json).
    Sklep paczek i cache pnpm leżą w `<cache>/pnpm`, nie w katalogu domowym właściciela."""
    python = srodowisko.hermes_python(checkout)
    w = _wywolaj([python, "-m", "pm.cli", "env"], env=_env_pm(checkout), cwd=checkout, opis="pm env")
    try:
        zmienne = json.loads(w.stdout) if w.returncode == 0 else None
    except ValueError:
        zmienne = None
    if not isinstance(zmienne, dict) or not isinstance(zmienne.get("PATH"), str):
        raise BladHermesa("Hermes: `pm env` nie podał narzędzi do budowy frontu:\n" + _koncowka(w.stdout, w.stderr))
    env = {k: v for k, v in _bez(_baza(), "NPM_", "PNPM_").items() if k.upper() != "NODE_ENV"}
    stara = next((v for k, v in env.items() if k.upper() == "PATH"), "")
    for klucz, wartosc in zmienne.items():
        if isinstance(wartosc, str) and klucz.upper() != "PATH":
            _ustaw(env, klucz, wartosc)
    _ustaw(env, "PATH", os.pathsep.join([zmienne["PATH"], stara]).rstrip(os.pathsep))
    for klucz, katalog in (("XDG_DATA_HOME", "dane"), ("XDG_CACHE_HOME", "cache"), ("XDG_STATE_HOME", "stan")):
        _ustaw(env, klucz, str(u.cache / "pnpm" / katalog))
    _ustaw(env, "NO_COLOR", "1")
    _ustaw(env, "CI", "1")                              # bez pytań pnpm (np. o usunięcie node_modules)
    pnpm = _szukaj("pnpm", _jawne(zmienne["PATH"].split(os.pathsep)))
    if not pnpm:
        raise BladHermesa("Hermes: w narzędziach pm nie ma pnpm (`pm env`: " + zmienne["PATH"] + ").")
    return pnpm, env


def _linia_vite(linia: str) -> bool:
    return bool(re.search(r"web_dist[\\/]", linia))


def _web_gotowy(checkout: Path, dist: Path, commit: str) -> bool:
    return (srodowisko.wczytaj_json(checkout / ZNACZNIK_WEB).get("commit") == commit
            and (dist / "index.html").is_file())


def _bajty(katalog: Path) -> int:
    """Rozmiar plików drzewa bez wchodzenia w dowiązania i punkty połączenia (npm linkuje nimi workspace'y)."""
    razem, stos = 0, [str(katalog)]
    while stos:
        try:
            with os.scandir(stos.pop()) as it:
                wpisy = list(it)
        except OSError:
            continue
        for e in wpisy:
            try:
                if e.is_symlink() or (hasattr(e, "is_junction") and e.is_junction()):
                    continue
                if e.is_dir(follow_symlinks=False):
                    stos.append(e.path)
                else:
                    razem += e.stat(follow_symlinks=False).st_size
            except OSError:
                continue
    return razem


def _usun_node_modules(checkout: Path, log: Callable[[str], None]) -> None:
    """node_modules po zbudowaniu frontu (docstring modułu: korzeń checkoutu i web/). rmtree nie wchodzi w punkty
    połączenia (node_modules/web → web), więc źródła frontu zostają. Plik zajęty (antywirus na Windows) zostawia
    katalog do następnej instalacji, bez błędu."""
    for katalog in (checkout / "node_modules", checkout / "web" / "node_modules"):
        if not katalog.is_dir() or katalog.is_symlink():
            continue
        mb = _bajty(katalog) / 1e6
        try:
            _usun_drzewo(katalog)
        except OSError as e:
            log(f"Hermes: {katalog} zostaje do następnej instalacji ({e})")
            continue
        log(f"Hermes: usunięte {katalog.relative_to(checkout).as_posix()} ({mb:.0f} MB): front jest zbudowany")


def web_dist(u: Uklad, checkout: Path, *, log: Callable[[str], None] = print, jarva: bool = True) -> Path:
    """Buduje front dashboardu z `web/` do `hermes_cli/web_dist` i zwraca katalog dla HERMES_WEB_DIST panelu: kopię
    z łatkami Jarva (`dist_jarva`), a bez nich (`jarva=False` albo łatka nie pasuje) sam front Hermesa. Zbudowany
    front dla tego commitu (znacznik) = bez wywołań pnpm."""
    checkout = Path(checkout)
    dist = checkout / "hermes_cli" / "web_dist"
    commit = srodowisko.wczytaj_json(checkout / ZNACZNIK).get("commit")
    if not commit:
        raise BladHermesa(f"{checkout}: brak znacznika instalacji Hermesa ({ZNACZNIK}); najpierw zainstaluj().")
    if _web_gotowy(checkout, dist, commit):
        log(f"Hermes: front dashboardu już zbudowany ({dist})")
        if any((k / "node_modules").is_dir() for k in (checkout, checkout / "web")):   # z wersji przed sprzątaniem
            try:                    # bez czekania: drugi instalator, który trzyma zamek, usunie je sam po budowie
                with przenosne.Zamek(u.stan / "hermes.lock", czekaj=False):
                    if _web_gotowy(checkout, dist, commit):
                        _usun_node_modules(checkout, log)
            except BlockingIOError:
                log("Hermes: node_modules zostają do następnego przebiegu (drugi instalator właśnie używa checkoutu)")
        return dist_jarva(u, dist, log=log) if jarva else dist
    web = checkout / "web"
    if not (web / "package.json").is_file():
        raise BladHermesa(f"{checkout}: brak web/package.json, nie ma z czego zbudować frontu.")
    with contextlib.ExitStack() as zamek:
        zamek.enter_context(przenosne.Zamek(u.stan / "hermes.lock"))
        if _web_gotowy(checkout, dist, commit):         # drugi instalator zbudował front, gdy czekaliśmy
            zamek.close()                               # dist_jarva bierze ten sam zamek
            return dist_jarva(u, dist, log=log) if jarva else dist
        (checkout / ZNACZNIK_WEB).unlink(missing_ok=True)
        zamek.enter_context(_zamki_pnpm())
        pnpm, env = _env_pnpm(u, checkout)
        log("Hermes: zależności frontu (pnpm install z pnpm-lock.yaml, bez skryptów instalacyjnych)…")
        for proba in range(1, PROBY_PNPM + 1):
            kod, ogon = _strumien([pnpm, "install", "--frozen-lockfile", "--ignore-scripts", "--filter", "web...",
                                   "--store-dir", u.cache / "pnpm" / "sklep"], cwd=checkout, env=env, log=log)
            if not kod or proba == PROBY_PNPM or not any(SIEC_PNPM.search(x) for x in ogon):
                break
            log(f"Hermes: pnpm install przerwany przez sieć, próba {proba + 1} z {PROBY_PNPM} za "
                f"{PRZERWA_PNPM_S * proba:.0f} s…")
            time.sleep(PRZERWA_PNPM_S * proba)
        if kod:
            raise BladHermesa(f"pnpm install w {checkout} nie przeszedł (kod {kod}):\n" + _koncowka(*ogon))
        log("Hermes: budowa frontu (pnpm --filter web build)…")
        kod, ogon = _strumien([pnpm, "--filter", "web", "build"], cwd=checkout, env=env, log=log,
                              przemilcz=_linia_vite)
        if kod:
            raise BladHermesa(f"pnpm --filter web build w {checkout} nie przeszedł (kod {kod}):\n" + _koncowka(*ogon))
        if not (dist / "index.html").is_file():
            raise BladHermesa(f"pnpm --filter web build skończył się bez błędu, ale nie ma {dist / 'index.html'}.")
        _wyklucz(checkout, ZNACZNIK, ZNACZNIK_WEB)
        przenosne.zapisz_atomowo(checkout / ZNACZNIK_WEB, json.dumps(
            {"commit": commit, "zbudowano": _teraz()}, indent=2) + "\n")
        _usun_node_modules(checkout, log)
    log(f"Hermes: front dashboardu gotowy ({dist})")
    return dist_jarva(u, dist, log=log) if jarva else dist


def _skrot_dista(dist: Path, brand: Path) -> str:
    """sha256 treści dista (ścieżki względne z „/” i skróty plików, w stałej kolejności) i plików brandingu."""
    h = hashlib.sha256(b"jarvo-dist/1\0")
    pliki = sorted((p for p in dist.rglob("*") if p.is_file()), key=lambda p: p.relative_to(dist).as_posix())
    for p in pliki:
        h.update(p.relative_to(dist).as_posix().encode("utf-8") + b"\0" + hashlib.sha256(p.read_bytes()).digest())
    for nazwa in PLIKI_BRANDINGU:
        p = brand / nazwa
        h.update(f"branding/{nazwa}\0".encode("utf-8") + (hashlib.sha256(p.read_bytes()).digest() if p.is_file() else b"-"))
    return h.hexdigest()


def _linia_latki(linia: str) -> bool:
    """Wiersze „✓ …” i „· …” łatki zostają w ogonie (do komunikatu błędu), ale nie zasypują logu instalacji."""
    return linia.lstrip().startswith(("✓", "·"))


def dist_jarva(u: Uklad, dist: Path, *, brand: Path | None = None, log: Callable[[str], None] = print) -> Path:
    """Kopia frontu `dist` z łatkami Jarva w `<program>/web-dist/<skrót>` (S12, H16; docstring modułu) i jej katalog;
    obok `<skrót>.json` z opisem (poza katalogiem dista: dashboard podaje każdy plik dista pod `/`). Gotowa kopia
    = bez łatania. Łatka, której nie ma albo która nie pasuje do dista = ostrzeżenie w logu i `dist` bez zmian."""
    dist = Path(dist)
    brand = Path(brand) if brand else APP / "branding"
    latka = brand / "patch_dashboard.py"
    if not latka.is_file():
        log(f"Hermes: UWAGA: nie ma {latka}, więc panel dostaje front Hermesa bez brandingu Jarva.")
        return dist
    skrot = _skrot_dista(dist, brand)
    katalog = u.program / "web-dist"
    docelowy, opis = katalog / skrot[:16], katalog / f"{skrot[:16]}.json"

    def gotowy() -> bool:
        return (docelowy / "index.html").is_file() and srodowisko.wczytaj_json(opis).get("skrot") == skrot

    if gotowy():
        log(f"Hermes: front z łatkami Jarva już jest ({docelowy})")
        return docelowy
    with przenosne.Zamek(u.stan / "hermes.lock"):
        if gotowy():                                   # drugi instalator skończył, gdy czekaliśmy
            return docelowy
        nowy = katalog / f"{skrot[:16]}.new"
        for stary in (nowy, docelowy):                 # resztki przerwanej łatki albo kopia bez opisu: od nowa
            if stary.exists():
                _usun_drzewo(stary)
        katalog.mkdir(parents=True, exist_ok=True)
        shutil.copytree(dist, nowy)
        log("Hermes: łatki Jarva we froncie panelu (powłoka /jarvo, marka, polski, bez „Update Hermes”)…")
        argv = [sys.executable, "-I", "-X", "utf8", str(latka), str(brand), "--web", str(nowy), "--natywnie"]
        try:
            kod, ogon = _strumien(argv, cwd=brand, env=_baza(), log=log, przemilcz=_linia_latki)
        except BladHermesa as e:
            kod, ogon = -1, [str(e)]
        if kod:
            try:
                _usun_drzewo(nowy)
            except OSError:
                pass
            log(f"Hermes: UWAGA: łatki Jarva nie pasują do frontu tej wersji Hermesa (kod {kod}). Panel działa z "
                "frontem Hermesa bez brandingu, a jego przycisku „Update Hermes” nie używaj (zrywa przypiętą wersję; "
                "Jarvo aktualizuje `jarvo update`). Ostatnie linie:\n" + _koncowka(*ogon))
            return dist
        _przenies(nowy, docelowy)
        przenosne.zapisz_atomowo(opis, json.dumps({"skrot": skrot, "zrodlo": str(dist), "branding": str(brand),
                                                   "zbudowano": _teraz()}, ensure_ascii=False, indent=2) + "\n")
    log(f"Hermes: front z łatkami Jarva gotowy ({docelowy})")
    return docelowy


# --- konfiguracja ---------------------------------------------------------------------------------------------------

def _env_cli(env: dict, hermes_home: str, u: Uklad | None = None) -> dict[str, str]:
    """Środowisko CLI Hermesa: `env` bez zmiennych obcych (inny Hermes, PYTHONPATH, PYTHONHOME…), HERMES_HOME
    Jarva, wyjście w UTF-8 (chyba że wywołujący ustawił inaczej) i na Windows bez szukania w bieżącym katalogu.
    Z `u` także nazwany katalog stanu pm (srodowisko.stan_pm): bez niego pierwsze polecenie Hermesa z HERMES_HOME
    Jarva dobudowuje drugie środowisko Pythona w `<dane>/installs` (ok. 0,5 GB z sieci)."""
    obce = {o.upper() for o in srodowisko.OBCE}
    wynik = {str(k): str(v) for k, v in dict(env).items() if str(k).upper() not in obce}
    for klucz, wartosc in (("PYTHONUTF8", "1"), ("PYTHONIOENCODING", "utf-8")):
        if not any(k.upper() == klucz for k in wynik):
            wynik[klucz] = wartosc
    _ustaw(wynik, "HERMES_HOME", str(hermes_home))
    if u is not None:
        _ustaw(wynik, "HERMES_INSTALL_STATE_DIR", str(srodowisko.stan_pm(u)))
    if WINDOWS:
        _ustaw(wynik, _BEZ_CWD, "1")
    return wynik


def _cytat_bash(tekst: str) -> str:
    return "'" + tekst.replace("'", "'\\''") + "'"


def _dom_windows(dom: Path) -> dict[str, Path]:
    """Katalogi użytkownika dla programów Windows w terminalu agenta, wszystkie w katalogu domowym profilu `dom`
    (H24): USERPROFILE (~ w Pythonie, os.homedir w Node), APPDATA, LOCALAPPDATA, XDG_CONFIG_HOME oraz konfiguracja
    gh, Codex CLI i npm."""
    appdata = dom / "AppData" / "Roaming"
    return {
        "USERPROFILE": dom,
        "APPDATA": appdata,
        "LOCALAPPDATA": dom / "AppData" / "Local",
        "XDG_CONFIG_HOME": dom / ".config",
        "GH_CONFIG_DIR": appdata / "GitHub CLI",
        "CODEX_HOME": dom / ".codex",
        "NPM_CONFIG_USERCONFIG": dom / ".npmrc",
    }


def _powloka_windows(dom: Path) -> str:
    """Treść pliku terminal.shell_init_files dla Windows: eksporty z _dom_windows w formie Windows (Git Bash
    przekazuje je programom natywnym bez zmian), LF, każda wartość w apostrofach basha."""
    linie = ["# Jarvo (docs/NATYWNIE.md, H24 i sekcja d): plik zapisuje jarvo/hermes.py przy każdej instalacji.",
             "# Git Bash czyta go przed migawką środowiska terminala agenta (terminal.shell_init_files), więc",
             "# programy Windows widzą katalog domowy profilu, a nie katalogi właściciela."]
    linie += [f"export {k}={_cytat_bash(str(v))}" for k, v in _dom_windows(dom).items()]
    return "\n".join(linie) + "\n"


def _przygotuj_powloke(u: Uklad, profil: str, dom: Path) -> Path:
    """`<stan>/powloka/<profil>.sh` i katalogi, na które wskazuje (Codex CLI odmawia pracy, gdy CODEX_HOME nie
    istnieje). Ta sama treść = bez zapisu."""
    katalogi = _dom_windows(dom)
    for k in ("USERPROFILE", "APPDATA", "LOCALAPPDATA", "XDG_CONFIG_HOME", "CODEX_HOME"):
        katalogi[k].mkdir(parents=True, exist_ok=True)
    plik = u.stan / "powloka" / f"{profil}.sh"
    tresc = _powloka_windows(dom)
    try:
        jest = plik.read_text(encoding="utf-8")
    except OSError:
        jest = None
    if jest != tresc:
        przenosne.zapisz_atomowo(plik, tresc)
    return plik


def _klucze_profilu(u: Uklad, profil: str, home: Path) -> list[tuple[str, str, object, bool]]:
    """BEZPIECZNE i, na Windows, terminal.shell_init_files z plikiem tego profilu (H24)."""
    klucze = list(BEZPIECZNE)
    if WINDOWS:
        plik = str(_przygotuj_powloke(u, profil, home / "home"))
        klucze.append(("terminal.shell_init_files", json.dumps([plik]), [plik], True))
    return klucze


def _config_get(checkout: Path, env: dict, profil: str, klucz: str) -> tuple[bool, object]:
    """(czy ta wersja zna klucz, wartość z config.yaml albo domyślna) przez `config get --json`."""
    w = _wywolaj(argv_hermesa(checkout, "-p", profil, "config", "get", klucz, "--json"), env=env, cwd=checkout,
                 opis=f"hermes config get {klucz}")
    if w.returncode:
        if "config key not set" in f"{w.stderr}\n{w.stdout}".lower():
            return False, None
        raise BladHermesa(f"hermes -p {profil} config get {klucz}: kod {w.returncode}:\n"
                          + _koncowka(w.stdout, w.stderr))
    linie = [x for x in w.stdout.splitlines() if x.strip()]
    try:
        return True, json.loads(linie[-1])
    except (IndexError, ValueError):
        raise BladHermesa(f"hermes config get {klucz} --json: nie rozumiem odpowiedzi:\n"
                          + _koncowka(w.stdout)) from None


def konfiguracja_bezpieczna(u: Uklad, checkout: Path, env: dict, log: Callable[[str], None] = print, *,
                            profile: Iterable[str] = ()) -> None:
    """Bezpieczne wartości w config.yaml HERMES_HOME Jarva (lista BEZPIECZNE, na Windows także shell_init_files;
    źródła w docstringu modułu) przez `hermes config set`; potem odczyt kontrolny. `profile`: nazwy zainstalowanych
    profili floty do ustawienia tak samo (I13: we wszystkich profilach). Wartość już zgodna = bez zapisu. Brak
    wymaganego klucza w tej wersji albo profilu = BladHermesa."""
    checkout = Path(checkout)
    env = _env_cli(env, str(u.dane), u)
    u.dane.mkdir(parents=True, exist_ok=True)
    profile = list(profile)
    for p in profile:
        if not _PROFIL.fullmatch(p) or p == "default":
            raise BladHermesa(f"Zła nazwa profilu Hermesa: {p!r}.")
        if not (u.dane / "profiles" / p).is_dir():   # bez pustych katalogów profilu z plików powłoki (Windows)
            raise BladHermesa(f"Nie ma profilu {p} ({u.dane / 'profiles' / p}): najpierw go zainstaluj, potem "
                              "konfiguracja.")
    for profil in ["default", *profile]:
        home = u.dane if profil == "default" else u.dane / "profiles" / profil
        gdzie = "" if profil == "default" else f" (profil {profil})"
        for klucz, tekst, oczekiwana, wymagany in _klucze_profilu(u, profil, home):
            jest, obecna = _config_get(checkout, env, profil, klucz)
            if not jest:
                if wymagany:
                    raise BladHermesa(f"Ta wersja Hermesa nie zna klucza {klucz}. Zanim ją przypniesz, sprawdź w jej "
                                      "kodzie, czym go zastąpiono (docs/NATYWNIE.md, I13).")
                log(f"Hermes{gdzie}: tej wersji nie dotyczy {klucz} (nie ma takiego klucza), pomijam")
                continue
            if obecna != oczekiwana:
                w = _wywolaj(argv_hermesa(checkout, "-p", profil, "config", "set", klucz, tekst), env=env,
                             cwd=checkout, opis=f"hermes config set {klucz}")
                if w.returncode:
                    raise BladHermesa(f"hermes -p {profil} config set {klucz} {tekst}: kod {w.returncode}:\n"
                                      + _koncowka(w.stdout, w.stderr))
                jest, obecna = _config_get(checkout, env, profil, klucz)
                if obecna != oczekiwana:
                    raise BladHermesa(f"{klucz}{gdzie}: po zapisie Hermes podaje {obecna!r}, a ma być {oczekiwana!r}.")
                log(f"Hermes{gdzie}: {klucz} = {tekst}")
            if klucz == "terminal.home_mode":
                (home / "home").mkdir(parents=True, exist_ok=True)   # bez katalogu Hermes zostawia HOME właściciela


def _zmienna(env: dict, nazwa: str) -> str:
    """Wartość zmiennej z `env` bez względu na wielkość liter nazwy (Windows) albo ""."""
    return next((str(v) for k, v in env.items() if str(k).upper() == nazwa and v), "")


def wersja(checkout: Path, env: dict, *, u: Uklad | None = None) -> str:
    """Wersja Hermesa z `hermes -p default --version` (np. "0.21.5"), zawsze w HERMES_HOME Jarva: `u.dane`, a bez
    `u` HERMES_HOME z `env` od srodowisko.srodowisko(u), czyli `<JARVO_ROOT>/dane`. Inny katalog (np. prywatny Hermes
    właściciela, gdzie Hermes czyta config i zapisuje .update_check) = BladHermesa bez uruchamiania. `-p default`
    omija lepki active_profile. Po konfiguracja_bezpieczna() bez pytania GitHuba."""
    env = dict(env)
    if u is not None:
        dom = str(u.dane)
    else:
        dom, korzen = _zmienna(env, "HERMES_HOME"), _zmienna(env, "JARVO_ROOT")
        if not dom or not korzen or not _ta_sama(dom, Path(korzen) / "dane"):
            raise BladHermesa("wersja(): HERMES_HOME spoza Jarva (ma być <JARVO_ROOT>/dane); użyj "
                              "srodowisko.srodowisko(u) albo podaj u=.")
    w = _wywolaj(argv_hermesa(checkout, "-p", "default", "--version"), env=_env_cli(env, dom, u), cwd=Path(checkout),
                 opis="hermes --version")
    m = _WERSJA.search(w.stdout or "")
    if w.returncode or not m:
        raise BladHermesa(f"hermes --version: kod {w.returncode}, brak wersji w odpowiedzi:\n"
                          + _koncowka(w.stdout, w.stderr))
    return m.group(1)
