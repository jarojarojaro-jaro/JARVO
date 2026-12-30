"""Flota natywnie: build profili i instalacja floty w układzie instalacji (docs/NATYWNIE.md: S05, S06, S07, E4).

`zainstaluj_flote(u, env, *, log=print, pierwsza=None, wznow_rutyny=False) -> dict`
  1. scripts/build.py Pythonem venvu Hermesa (checkout z `<program>/current.json`, H13; ma ruamel, PyYAML i API
     crona) do `<root>/build`: --hermes-src <checkout>, --out i --runtime-build-dir `<root>/build`, --cache
     `<cache>/build` (klony źródeł skilli przeżywają kolejne buildy, a build zostaje odtwarzalny), --wybor-modelu
     `<dane>/jarvo/state/dostawca-modeli.json` (dostawca z pierwszego spotkania), --env-file
     `<dane>/jarvo/konfig/jarvo.env`, gdy jest (D02), i opcje ścieżek z kontraktu tokenów E4 (OPCJE_BUILDU: --dane
     i reszta), o ile ta wersja build.py je zna (`build.py --help`). Opcja, której build.py nie zna, to ostrzeżenie
     w logu i w wyniku (`build.bez_opcji`): ten token zostaje w buildzie z wartością kontenerową.
  2. scripts/install_fleet.py tym samym Pythonem: --dane, --build, --repo (kod tej wersji), --narzedzia
     `<program>/narzedzia-floty`, --hermes-python, --podsumowanie `<stan>/flota.json`; sekrety z
     `<dane>/jarvo/konfig` (host.env i <agent>.env), gdy jest tam host.env, inaczej --bez-sekretow (klucze są
     wtedy od razu w .env w `<dane>`, a do agentów idą przez share_keys.py); --first-run przy pierwszej
     instalacji (bez profilu Jarva z distribution.yaml, albo `pierwsza=True`), --resume-cron z `wznow_rutyny`;
     --ustawienia-profili `<stan>/flota-ustawienia.json`: klucze configu profili, których build nie zna, bo zależą
     od instalacji (I13, H24): `updates.check: false` w każdym profilu (bez pytania GitHuba o wersję Hermesa), a na
     Windows `terminal.shell_init_files` z plikiem `<stan>/powloka/<agent>.sh` (USERPROFILE, APPDATA… w katalogu
     domowym profilu, jarvo/hermes.py), a po `jarvo telefon on` serwer MCP phone (PHONEUSE) w jarvo i u agentów
     z przydziałem telefonu (jarvo/telefon.py klucze_profili). install_fleet.py ustawia je w tym samym zapisie co
     config z buildu, więc drugi przebieg niczego nie zmienia; plik powłoki i katalogi pisze potem
     ten moduł.
  3. Wynik: podsumowanie install_fleet.py (agenci, wtyczki, dowiązania, zmiany, `restart_bramy`, `restart_panelu`,
     skarbiec, lint, ostrzeżenia, bez sekretów) i `build` (katalog, użyte opcje, czas).

Restartu nie robimy: robi go nadzorca. `uslugi_do_restartu(wynik)` daje nazwy usług nadzorcy ("brama", "panel")
dla `nadzorca.polacz(u).restart(nazwa)`, a po restarcie albo pierwszym starcie panelu ten, kto go zrobił, woła
`potwierdz_restart_panelu(u, wynik["odcisk_panelu"])`: następna instalacja nie zleci wtedy restartu panelu bez zmian
we wtyczkach.

Środowisko obu kroków to `env` (zwykle srodowisko.srodowisko(u)) bez zmiennych obcych (PYTHONPATH, cudzy venv,
HERMES_YOLO_MODE…), z HERMES_HOME = `<dane>`, JARVO_HERMES_PYTHON (build crona) i wyjściem w UTF-8. Polecenia
dostają listę argumentów (bez powłoki) i `-P`, więc katalog bieżący nie trafia do sys.path. Moduł działa na bibliotece
standardowej (Python Jarva), YAML czytają dopiero skrypty w Pythonie Hermesa.
"""
from __future__ import annotations

import contextlib
import json
import re
import shutil
import subprocess
import tempfile
import time
from collections import deque
from pathlib import Path
from typing import Callable, NamedTuple

from . import proces, przenosne, sciezki, srodowisko
from .sciezki import WINDOWS, Uklad

APP = Path(__file__).resolve().parent.parent          # kod tej wersji Jarva (zawiera scripts/ i jarvo/)
ORKIESTRATOR = "jarvo"                                # jak install_fleet.py: jego profil = flota już zainstalowana
ZNACZNIK_PANELU = ".odcisk-panelu"                    # <dane>/plugins: odcisk wtyczek panelu po jego restarcie
USTAWIENIA_PROFILI = "flota-ustawienia.json"          # <stan>: klucze configu profili zależne od instalacji
# compression (27.11 decyzja właściciela): modele DeepSeek (okno 1M) kompresują rozmowę przy 700 tys. tokenów, bez
# kompresji po przerwie; klucze są jawne, bo instalacja dopisuje wartości i nie usuwa starych.
# Oczy (27.11): Hermes nie zna katalogu models.dev dla commandcode, więc bez wpisu modelu traktuje każdy model jako
# tekstowy, a zrzut (computer_use, pulpit, shot telefonu, vision_analyze) idzie przez osobne wywołanie opisu obrazu.
# Próba na żywo 27.11 (obraz w wyniku narzędzia): V4.1 Flash, V4 Flash i Kimi K2.6 czytają napis, V4 Pro gubi obraz
# bez błędu.
# vision_analyze przez model pomocniczy zostaje tylko zapasem dla modelu bez obrazu: krótki limit, małe rozumowanie.
# tool_search wyłączony: narzędzia telefonu (MCP), ekranu i pulpitu są w tablicy narzędzi od razu, bez mostka
# tool_search → tool_describe → tool_call (34 błędy formatu w 7 dni; odłożonych było 3 do 13 narzędzi).
# Przycinanie starych wyników narzędzi wyłączone (0): z przycinaniem od 80 tys. tokenów T1 (OLX na telefonie) dwa razy
# stanął na limicie 200 wywołań (3 i 4 oferty z 5), bez niego 28.11 dał 5 ofert z linkami w 52 min (A/B za zgodą
# JARO). Próg kompresji 700k bez zmian.
# Prośba o zgodę (dziś tylko płatność i zakup) czeka na JARO dobę zamiast 300 s: panel pokazuje ją przy agencie jako
# pulsujące PYTANIE (26.11 prośba specjalisty wygasła po 300 s, zanim JARO ją zobaczył).
MODELE_Z_OBRAZEM = {"commandcode": {"deepseek/deepseek-v4.1-flash": True, "deepseek/deepseek-v4-flash": True,
                                    "moonshotai/Kimi-K2.6": True, "deepseek/deepseek-v4-pro": False}}
KLUCZE_WSZYSTKICH = {"updates.check": False,          # jak hermes.BEZPIECZNE dla hosta (build ich nie ustawia)
                     "compression.model_thresholds.deepseek": 0.7, "compression.threshold_tokens": 700000,
                     "compression.idle_compact_after_seconds": 0,
                     "compression.proactive_prune_tokens": 0,
                     **{f"providers.{dostawca}.models": {m: {"supports_vision": v} for m, v in modele.items()}
                        for dostawca, modele in MODELE_Z_OBRAZEM.items()},
                     "auxiliary.vision.timeout": 45, "auxiliary.vision.reasoning_effort": "low",
                     "tools.tool_search.enabled": "off", "approvals.timeout": 86400}
CZAS_BUILDU = 3600.0             # pierwszy build klonuje rzadko 34 repo skilli (ok. 0,1 GB), kolejne biorą je z cache
CZAS_INSTALACJI = 3600.0         # profile update kopiuje skille 10 profili, zasiew skarbca, lint
# Tokeny ścieżek E4 (wspólny kontrakt build.py, install_fleet.py i skilli; docs/NATYWNIE.md S06, F12, F14, F17)
# → opcje build.py, które je ustawiają; pierwsza nazwa znana tej wersji build.py wygrywa. JARVO_DIR, KNOWLEDGE_DIR,
# MISSIONS_DIR, WORKSPACES_DIR i INBOX_DIR build liczy z --dane, BUILD_DIR to --runtime-build-dir.
OPCJE_BUILDU = (
    ("DATA_DIR", ("--dane",)),
    ("REPO_DIR", ("--repo-dir", "--repo")),
    ("TOOLS_DIR", ("--tools-dir", "--narzedzia-dir", "--narzedzia")),
    ("BIN_DIR", ("--bin-dir", "--bin-floty", "--bin")),
    ("PY", ("--py", "--python-floty")),
)
# układ natywny (bez niego build.py zostaje przy ścieżkach kontenera i odrzuca ścieżki Windows) i system docelowy:
# wartości per system z S06 (silnik przeglądarki, wyszukiwarka, polecenia STT i TTS, zakazy)
OPCJA_UKLADU = ("--uklad", "natywny")
OPCJA_SYSTEMU = "--system"
OPCJA_BEZ_ZRODLA = "--bez-zrodla"  # lekka instalacja: bez skilli z tych źródeł (build.py zna ją od wersji z lekką)
_OPCJA = re.compile(r"^\s+(?:-\w(?: \S+)?, )?(--[a-z][a-z0-9-]*)")
_ANSI = re.compile(r"\x1b\[[0-9;?]*[A-Za-z]")
_SLOWO = re.compile(r"[A-Za-z0-9_./:@%+=,-]+")              # słowo polecenia powłoki, które nie wymaga cudzysłowu


class BladFloty(RuntimeError):
    """Build albo instalacja floty się nie udały (komunikat po polsku, bez sekretów)."""


# --- środowisko i procesy -------------------------------------------------------------------------------------------

def _env(u: Uklad, env: dict, python: Path) -> dict[str, str]:
    """`env` bez zmiennych obcych (srodowisko.OBCE: PYTHONPATH, cudzy venv, HERMES_YOLO_MODE…) + HERMES_HOME Jarva,
    Python Hermesa dla budowy crona i wyjście w UTF-8. Na Windows nazwy zmiennych nie rozróżniają wielkości liter."""
    obce = {o.upper() for o in srodowisko.OBCE}
    wynik = {str(k): str(v) for k, v in dict(env).items() if str(k).upper() not in obce}
    for klucz, wartosc in (("HERMES_HOME", str(u.dane)), ("JARVO_HERMES_PYTHON", str(python)),
                           ("HERMES_INSTALL_STATE_DIR", str(srodowisko.stan_pm(u))),
                           ("PYTHONUTF8", "1"), ("PYTHONIOENCODING", "utf-8"), ("NO_COLOR", "1")):
        for k in [k for k in wynik if k.upper() == klucz.upper()]:
            del wynik[k]
        wynik[klucz] = wartosc
    return wynik


CISZA = 30.0                     # s bez wyjścia programu, po których log dostaje znak życia (build klonuje po cichu)


def _strumien(argv: list, *, cwd: Path, env: dict, log: Callable[[str], None], czas: float, co: str,
              wciecie: str = "    ", opis_ciszy: str = "") -> tuple[int, list[str]]:
    """Program bez wejścia i bez okna konsoli; jego wyjście linia po linii do `log`, a po CISZA s bez wyjścia znak
    życia („… nadal pracuję”, z `opis_ciszy`). Zwraca kod wyjścia i ostatnie linie. Po `czas` sekundach zatrzymany
    z potomkami: BladFloty z `co` (co się nie skończyło)."""
    ogon: deque[str] = deque(maxlen=12)

    def na_linie(surowa: str) -> None:
        linia = _ANSI.sub("", surowa).rstrip()
        if linia.strip():
            ogon.append(linia)
            log(wciecie + linia)

    def na_cisze(sekundy: int) -> None:
        log(f"{wciecie}… nadal pracuję ({sekundy} s{', ' + opis_ciszy if opis_ciszy else ''})")

    try:
        kod = proces.strumien(argv, na_linie, cwd=cwd, env=env, limit=czas, cisza=CISZA, na_cisze=na_cisze)
    except proces.LimitCzasu:
        raise BladFloty(f"{co}: brak końca po {proces.opis_czasu(czas)}. Ostatnie linie:\n"
                        + "\n".join(f"    {x}" for x in list(ogon)[-6:])) from None
    except OSError as e:
        raise BladFloty(f"Nie uruchomię {Path(str(argv[0])).name}: {e}") from None
    return kod, list(ogon)


def opcje_buildu(python: Path, build_py: Path, env: dict, cwd: Path) -> set[str]:
    """Opcje, które zna ta wersja build.py (z `--help`; tylko lista opcji, nie opis w docstringu)."""
    try:
        w = proces.przechwyc([python, "-P", build_py, "--help"], cwd=cwd, env=env, limit=180)
    except OSError as e:                              # także proces.LimitCzasu
        raise BladFloty(f"build.py --help: {e}") from None
    if w.returncode:
        koniec = " / ".join(x for x in (w.stdout + w.stderr).splitlines()[-3:] if x.strip())
        raise BladFloty(f"build.py --help: kod {w.returncode}: {koniec}")
    return {m.group(1) for linia in w.stdout.splitlines() if (m := _OPCJA.match(linia))}


# --- układ ------------------------------------------------------------------------------------------------------

def katalog_kodu(u: Uklad) -> Path:
    """Kod aktywnej wersji Jarva (`app` z current.json), a bez instalacji katalog, z którego działa ten moduł."""
    app = srodowisko.biezace(u).get("app")
    return Path(app) if app and (Path(app) / "scripts" / "build.py").is_file() else APP


def python_hermesa(u: Uklad) -> tuple[Path, Path]:
    """(checkout Hermesa, Python jego venvu) z current.json; BladFloty, gdy Hermesa nie ma."""
    hermes = srodowisko.biezace(u).get("hermes")
    if not hermes:
        raise BladFloty(f"Nie ma zainstalowanego Hermesa: {u.program / 'current.json'} nie wskazuje checkoutu. "
                        "Uruchom najpierw instalację Jarva (`jarvo instaluj`).")
    checkout = Path(hermes)
    python = srodowisko.hermes_python(checkout)
    if not python.is_file():
        raise BladFloty(f"Brak Pythona Hermesa ({python}): instalacja jest niepełna. Uruchom `jarvo instaluj` "
                        "jeszcze raz.")
    return checkout, python


def python_floty(u: Uklad, hermes_py: Path) -> Path:
    """Python skryptów floty (token @@PY@@, F12): venv narzędzi z `<stan>/narzedzia.json` (wpis `venv-narzedzia`,
    pole `python`) przez stałą ścieżkę `<program>/venvs/narzedzia` (srodowisko.stala_sciezka, M5), a do czasu jego
    instalacji Python Hermesa, jak `python3` w kontenerze."""
    wpis = srodowisko.narzedzia(u).get("venv-narzedzia")
    py = (wpis or {}).get("python") if isinstance(wpis, dict) else None
    return srodowisko.stala_sciezka(u, py) if py and Path(py).is_file() else hermes_py


def kod_floty(u: Uklad, app: Path) -> Path:
    """Kod Jarva widziany przez flotę (token @@REPO_DIR@@): `<program>/app/current`, gdy wskazuje `app`, inaczej sam
    `app` (M5: prompty i skille bez skrótu wersji)."""
    return srodowisko.stala_sciezka(u, app)


def wartosci_tokenow(u: Uklad, app: Path, py: Path) -> dict[str, str]:
    """Wartości tokenów ścieżek tej instalacji, zawsze z „/” (Path.as_posix()). @@PY@@ to słowo polecenia w skillach:
    w cudzysłowie, gdy ścieżka ma spację albo inny znak spoza bezpiecznych (np. polskie litery w nazwie użytkownika);
    opcji build.py idzie ścieżka bez cudzysłowu (cudzysłów dokłada build)."""
    jd = u.jarvo_dane
    py_tekst = py.as_posix()
    return {
        "DATA_DIR": u.dane.as_posix(),
        "JARVO_DIR": jd.as_posix(),
        "KNOWLEDGE_DIR": (jd / "knowledge").as_posix(),
        "MISSIONS_DIR": (jd / "missions").as_posix(),
        "WORKSPACES_DIR": (jd / "workspaces").as_posix(),
        "INBOX_DIR": (jd / "inbox").as_posix(),
        "REPO_DIR": kod_floty(u, app).as_posix(),
        "BUILD_DIR": u.build.as_posix(),
        "TOOLS_DIR": (u.program / "narzedzia-floty").as_posix(),
        "BIN_DIR": u.bin_floty.as_posix(),
        "PY": py_tekst if _SLOWO.fullmatch(py_tekst) else f'"{py_tekst}"',
    }


def argv_buildu(u: Uklad, app: Path, checkout: Path, python: Path, py_floty: Path, znane: set[str]) \
        -> tuple[list[str], dict[str, str], list[str]]:
    """(argv build.py, {token: użyta opcja}, tokeny bez opcji w tej wersji build.py)."""
    jd = u.jarvo_dane
    argv = [str(python), "-P", str(Path(app) / "scripts" / "build.py"), "--hermes-src", str(checkout),
            "--out", str(u.build), "--cache", str(u.cache / "build"), "--runtime-build-dir", u.build.as_posix(),
            "--wybor-modelu", str(jd / WYBOR_MOZGU)]
    konfig = jd / "konfig" / "jarvo.env"
    if konfig.is_file():
        argv += ["--env-file", str(konfig)]
    if OPCJA_UKLADU[0] in znane:
        argv += list(OPCJA_UKLADU)
    if OPCJA_SYSTEMU in znane:
        argv += [OPCJA_SYSTEMU, system()]
    sciezki_opcji = {"DATA_DIR": u.dane.as_posix(), "REPO_DIR": kod_floty(u, app).as_posix(),
                     "TOOLS_DIR": (u.program / "narzedzia-floty").as_posix(), "BIN_DIR": u.bin_floty.as_posix(),
                     "PY": py_floty.as_posix()}
    uzyte: dict[str, str] = {}
    brak: list[str] = []
    for token, nazwy in OPCJE_BUILDU:
        opcja = next((n for n in nazwy if n in znane), None)
        if opcja is None:
            brak.append(token)
            continue
        argv += [opcja, sciezki_opcji[token]]
        uzyte[token] = opcja
    return argv, uzyte, brak


def system() -> str:
    """System tej instalacji w nazwach build.py (--system): windows, macos albo linux."""
    return "windows" if WINDOWS else "macos" if sciezki.MACOS else "linux"


def argv_instalacji(u: Uklad, app: Path, python: Path, *, pierwsza: bool, wznow_rutyny: bool,
                    ustawienia: Path | None = None, podsumowanie: Path | None = None) -> list[str]:
    konfig = u.jarvo_dane / "konfig"                   # źródłowe sekrety (D02), gdy właściciel je tam trzyma
    sekrety = ["--sekrety", str(konfig)] if (konfig / "host.env").is_file() else ["--bez-sekretow"]
    return [str(python), "-P", str(Path(app) / "scripts" / "install_fleet.py"), "--dane", str(u.dane),
            "--build", str(u.build), "--repo", str(app), "--narzedzia", str(u.program / "narzedzia-floty"),
            "--hermes-python", str(python), "--podsumowanie", str(podsumowanie or u.stan / "flota.json"), *sekrety,
            *(["--ustawienia-profili", str(ustawienia)] if ustawienia else []),
            *(["--first-run"] if pierwsza else []), *(["--resume-cron"] if wznow_rutyny else [])]


def pierwsza_instalacja(u: Uklad) -> bool:
    """Flota jeszcze niezainstalowana: profil Jarva bez distribution.yaml (wtedy model floty trafia do hosta)."""
    return not (u.dane / "profiles" / ORKIESTRATOR / "distribution.yaml").is_file()


def agenci_buildu(u: Uklad) -> list[str]:
    """Agenci z `<root>/build/BUILD.json` (pusta lista, gdy plik nieczytelny)."""
    dane = srodowisko.wczytaj_json(u.build / "BUILD.json")
    return [str(a["agent"]) for a in dane.get("agents") or [] if isinstance(a, dict) and a.get("agent")]


def plik_powloki(u: Uklad, agent: str) -> Path:
    """`<stan>/powloka/<agent>.sh`: plik terminal.shell_init_files profilu na Windows (ten sam co w jarvo/hermes.py)."""
    return u.stan / "powloka" / f"{agent}.sh"


def ustawienia_profili(u: Uklad, agenci: list[str]) -> dict:
    """Klucze configu profili zależne od instalacji (dla install_fleet.py --ustawienia-profili); z włączonym
    `jarvo telefon` także serwer MCP phone w jarvo i u agentów z przydziałem telefonu (wzór w jarvo/telefon.py),
    a z `jarvo local-ai` dostawca Local AI we wszystkich profilach (jarvo/local_ai.py)."""
    profile: dict[str, dict] = {}
    if WINDOWS:
        profile = {a: {"terminal.shell_init_files": [str(plik_powloki(u, a))]} for a in agenci}
    from . import local_ai, telefon
    for agent, klucze in telefon.klucze_profili(u, agenci).items():
        profile.setdefault(agent, {}).update(klucze)
    return {"wersja": 1, "wszystkie": {**KLUCZE_WSZYSTKICH, **local_ai.klucze(u)}, "profile": profile}


def przygotuj_powloki(u: Uklad, agenci: list[str]) -> None:
    """Windows: pliki powłoki profili i katalogi, na które wskazują (Codex CLI odmawia pracy bez CODEX_HOME); ta sama
    treść = bez zapisu. Moduł jarvo/hermes.py zna treść (H24)."""
    if not WINDOWS:
        return
    from .hermes import _przygotuj_powloke
    for agent in agenci:
        home = u.dane / "profiles" / agent
        if home.is_dir():
            _przygotuj_powloke(u, agent, home / "home")


# --- przebieg -----------------------------------------------------------------------------------------------------

NAKLADKA_ENV = "JARVO_NAKLADKA"                      # jak scripts/fleetlib.py
WYBOR_MOZGU = Path("state") / "dostawca-modeli.json"   # w <dane>/jarvo
AGENCI_ENV = "JARVO_AGENCI"                          # jak scripts/fleetlib.py (agenci właściciela, jarvo/agenci.py)
CZAS_PULL = 120.0


def _git_nakladki(git: str, n: Path, env: dict, *argumenty: str) -> subprocess.CompletedProcess:
    """`git -C <nakładka> …` bez pytań o hasło (przy instalacji nikt na nie nie odpowie), najwyżej CZAS_PULL s."""
    return proces.przechwyc([git, "-C", n, *argumenty], limit=CZAS_PULL,
                            env={**env, "GIT_TERMINAL_PROMPT": "0", "GCM_INTERACTIVE": "never",
                                 "SSH_ASKPASS_REQUIRE": "never"})


class PlanNakladki(NamedTuple):
    poprzednia: str
    cel: str
    zmiany: list[dict]


def _git(n: Path, env: dict, *args: str) -> str:
    git = shutil.which("git", path=env.get("PATH"))
    if not git:
        raise BladFloty("Do sprawdzenia prywatnej nakładki potrzebny jest Git.")
    try:
        w = _git_nakladki(git, n, env, *args)
    except OSError as e:
        raise BladFloty(f"Nie można sprawdzić prywatnej nakładki: git {args[0]}.") from e
    if w.returncode:
        # Git może umieścić dane logowania w opisie zdalnego adresu. Nie kopiuj wyjścia do panelu.
        raise BladFloty(f"Nie można sprawdzić prywatnej nakładki: git {args[0]}.")
    return w.stdout.strip()


def zbudowana_nakladka(u: Uklad) -> str:
    dane = srodowisko.wczytaj_json(u.build / "BUILD.json").get("nakladka")
    return str(dane.get("commit") or "") if isinstance(dane, dict) else ""


def _czysta_wersja(n: Path, env: dict) -> str:
    if _git(n, env, "status", "--porcelain"):
        raise BladFloty("Prywatna nakładka ma lokalne zmiany. Zapisz je przed aktualizacją.")
    return _git(n, env, "rev-parse", "--verify", "HEAD")


def _cel_nakladki(n: Path, env: dict) -> str:
    glowa = _czysta_wersja(n, env)
    if not _git(n, env, "remote"):
        return glowa
    galaz = _git(n, env, "symbolic-ref", "HEAD")
    zrodlo = _git(n, env, "for-each-ref", "--format=%(upstream:remotename) %(upstream:remoteref)", galaz).split()
    if len(zrodlo) != 2:
        raise BladFloty("Nie ustalono zdalnej gałęzi prywatnej nakładki.")
    # Pytamy o tę gałąź wprost. Dawny wpis @{upstream} może zostać po usunięciu gałęzi na serwerze.
    _git(n, env, "fetch", "--quiet", "--no-tags", "--", *zrodlo)
    cel = _git(n, env, "rev-parse", "--verify", "FETCH_HEAD")
    if glowa == cel:
        return cel
    wspolny = _git(n, env, "merge-base", glowa, cel)
    if wspolny == cel:
        return glowa
    if wspolny != glowa:
        raise BladFloty("Historie prywatnej nakładki rozeszły się. Nie zmieniono plików.")
    return cel


def plan_nakladki(u: Uklad, env: dict, limit: int) -> PlanNakladki | None:
    """Ustal obie rewizje przed instalacją. Sprawdzenie nie zmienia plików roboczych."""
    n = sciezki.nakladka(u, env)
    budowa = zbudowana_nakladka(u)
    odebrana = srodowisko.wczytaj_json(u.stan / "flota.json").get("nakladka_commit")
    stara = odebrana if odebrana is not None else budowa
    if n is None or not (n / ".git").exists():
        if stara or (n is not None and not n.is_dir()):
            raise BladFloty("Nie znaleziono źródła prywatnej nakładki.")
        return None
    if not isinstance(stara, str) or (stara and not re.fullmatch(r"[0-9a-f]{40}(?:[0-9a-f]{24})?", stara)):
        raise BladFloty("Nieznana poprzednia wersja prywatnej nakładki.")
    cel = _cel_nakladki(n, env)
    if cel == stara:
        zmiany = [] if cel == odebrana == budowa else [{"sha": cel[:7], "subject": ""}]
        return PlanNakladki(stara, cel, zmiany)
    if stara:
        _git(n, env, "merge-base", "--is-ancestor", stara, cel)
    zakres = [f"{stara}..{cel}"] if stara else ["-1", cel]
    wpisy = _git(n, env, "log", "-n", str(limit), "--format=%h %s", *zakres)
    zmiany = [{"sha": sha, "subject": temat} for sha, _, temat in (x.partition(" ") for x in wpisy.splitlines())]
    return PlanNakladki(stara, cel, zmiany)


@contextlib.contextmanager
def _nakladka_budowy(u: Uklad, env: dict, log: Callable[[str], None], cel: str | None, powrot: bool):
    n = sciezki.nakladka(u, env)
    if n is None or not (n / ".git").exists():
        if cel:
            raise BladFloty("Nie znaleziono źródła prywatnej nakładki.")
        yield n, ""
        return
    log(f"Nakładka prywatna: {n}")
    cel = cel or _cel_nakladki(n, env)
    if not re.fullmatch(r"[0-9a-f]{40}(?:[0-9a-f]{24})?", cel):
        raise BladFloty("Nieznana wersja prywatnej nakładki.")
    if powrot:
        # Nigdy nie cofamy gałęzi ani niezapisanej pracy właściciela. Powrót nie wymaga sieci.
        with tempfile.TemporaryDirectory(dir=u.cache, prefix="powrot-nakladki-") as tmp:
            kopia = Path(tmp) / "wersja"
            _git(n, env, "worktree", "add", "--quiet", "--detach", str(kopia), cel)
            try:
                yield kopia, cel
            finally:
                _git(n, env, "worktree", "remove", str(kopia))
        return
    if _czysta_wersja(n, env) != cel:
        _git(n, env, "merge", "--ff-only", "--quiet", cel)
        if _czysta_wersja(n, env) != cel:
            raise BladFloty("Nie potwierdzono wersji prywatnej nakładki.")
    yield n, cel


def _wybor_mozgu(u: Uklad) -> bytes | None:
    """Mózg wybrany w panelu (hq/plugin/mozg.py zapisz_wybor); build bierze go z `--wybor-modelu`."""
    try:
        return (u.jarvo_dane / WYBOR_MOZGU).read_bytes()
    except OSError:
        return None


def zainstaluj_flote(u: Uklad, env: dict, *, log: Callable[[str], None] = print, pierwsza: bool | None = None,
                     wznow_rutyny: bool = False, bez_zrodel: list[str] | tuple[str, ...] = (),
                     wersja_nakladki: str | None = None, powrot: bool = False) -> dict:
    """Build profili do `<root>/build` i instalacja floty w `<dane>` (opis w docstringu modułu). Zwraca podsumowanie
    install_fleet.py z polem `build`; BladFloty, gdy któryś krok się nie uda. `bez_zrodel`: źródła skilli, których
    lekka instalacja nie pobiera (`build.py --bez-zrodla`, jarvo/instalator.py Profil.bez_zrodel)."""
    app = katalog_kodu(u)
    checkout, python = python_hermesa(u)
    for k in (u.build, u.cache, u.stan, u.dane):
        k.mkdir(parents=True, exist_ok=True)
    e = _env(u, env, python)
    with _nakladka_budowy(u, e, log, wersja_nakladki, powrot) as (n, cel):
        if n is not None:
            e[NAKLADKA_ENV] = str(n)
        return _buduj_i_instaluj(u, app, checkout, python, e, log, pierwsza, wznow_rutyny, bez_zrodel, cel)


def _buduj_i_instaluj(u: Uklad, app: Path, checkout: Path, python: Path, e: dict, log: Callable[[str], None],
                      pierwsza: bool | None, wznow_rutyny: bool, bez_zrodel: list[str] | tuple[str, ...], cel: str) -> dict:
    if (u.jarvo_dane / "agenci" / "fleet.yaml").is_file():   # agenci właściciela (jarvo/agenci.py, fleetlib.wlasni_agenci)
        e[AGENCI_ENV] = str(u.jarvo_dane / "agenci")
    py_floty = python_floty(u, python)
    build_py = app / "scripts" / "build.py"
    if not build_py.is_file() or not (app / "scripts" / "install_fleet.py").is_file():
        raise BladFloty(f"{app} nie ma scripts/build.py i scripts/install_fleet.py: to nie jest kod Jarva.")

    log(f"Build floty: {u.build}")
    znane = opcje_buildu(python, build_py, e, app)
    argv, uzyte, brak = argv_buildu(u, app, checkout, python, py_floty, znane)
    if brak:
        log(f"  ! ta wersja build.py nie zna opcji dla tokenów {', '.join(brak)}: w buildzie zostają ich wartości "
            "kontenerowe (np. /opt/data)")
    if bez_zrodel and OPCJA_BEZ_ZRODLA in znane:
        argv += [x for z in bez_zrodel for x in (OPCJA_BEZ_ZRODLA, z)]
    elif bez_zrodel:
        log(f"  ! ta wersja build.py nie zna {OPCJA_BEZ_ZRODLA}: buduję wszystkie skille")
    start = time.monotonic()
    mozg_budowy = _wybor_mozgu(u)
    kod, ogon = _strumien(argv, cwd=app, env=e, log=log, czas=CZAS_BUILDU, co="budowa floty",
                          opis_ciszy="pierwszy build pobiera źródła skilli, ok. 0,1 GB")
    czas_buildu = round(time.monotonic() - start, 1)
    if kod or not (u.build / "BUILD.json").is_file():
        raise BladFloty(f"build floty nie przeszedł (kod {kod}):\n" + "\n".join(f"    {x}" for x in ogon[-6:]))

    if cel and (zbudowana_nakladka(u) != cel or _czysta_wersja(Path(e[NAKLADKA_ENV]), e) != cel):
        raise BladFloty("Nie potwierdzono wersji prywatnej nakładki.")
    pierwsza = pierwsza_instalacja(u) if pierwsza is None else pierwsza
    log("Instalacja floty" + (" (pierwsza)" if pierwsza else ""))
    agenci = agenci_buildu(u)
    ustawienia = u.stan / USTAWIENIA_PROFILI
    tresc = json.dumps(ustawienia_profili(u, agenci), ensure_ascii=False, indent=2, sort_keys=True) + "\n"
    if not ustawienia.is_file() or ustawienia.read_text(encoding="utf-8") != tresc:
        przenosne.zapisz_atomowo(ustawienia, tresc)
    start = time.monotonic()
    # Stary dowód pozostaje ważny do zakończenia całej instalacji, również po przerwaniu procesu.
    with tempfile.TemporaryDirectory(dir=u.stan, prefix="flota-") as tmp:
        podsumowanie = Path(tmp) / "flota.json"
        argv = argv_instalacji(u, app, python, pierwsza=pierwsza, wznow_rutyny=wznow_rutyny,
                               ustawienia=ustawienia, podsumowanie=podsumowanie)
        kod, ogon = _strumien(argv, cwd=u.dane, env=e, log=log, czas=CZAS_INSTALACJI, co="instalacja floty", wciecie="  ")
        wynik = srodowisko.wczytaj_json(podsumowanie)
    if kod or not wynik:
        raise BladFloty(f"instalacja floty nie przeszła (kod {kod}):\n" + "\n".join(f"    {x}" for x in ogon[-6:]))
    if _wybor_mozgu(u) != mozg_budowy:
        # profile są z budowy sprzed zmiany: delegację, model wiedzy i zapas nowego mózgu założy dopiero następna
        from . import agenci as wlasni
        wlasni.zlec_przebudowe(u)
        log("  mózg zmienił się w trakcie wdrożenia: flota przebuduje się jeszcze raz")
    przygotuj_powloki(u, [str(a) for a in wynik.get("agenci") or agenci])
    from . import lekki_profil
    lekki = lekki_profil.zapewnij(u)
    if lekki.get("zmieniony"):
        log(f"  + profil lekki: {lekki['profil']}")
    if cel:
        if zbudowana_nakladka(u) != cel or _czysta_wersja(Path(e[NAKLADKA_ENV]), e) != cel:
            raise BladFloty("Nie potwierdzono wersji prywatnej nakładki.")
        wynik["nakladka_commit"] = cel
    przenosne.zapisz_atomowo(u.stan / "flota.json", json.dumps(wynik, ensure_ascii=False) + "\n")
    wynik["build"] = {"katalog": u.build.as_posix(), "opcje": uzyte, "bez_opcji": brak, "czas_s": czas_buildu,
                      "tokeny": wartosci_tokenow(u, app, py_floty)}
    wynik["czas_instalacji_s"] = round(time.monotonic() - start, 1)
    wynik["pierwsza"] = pierwsza
    return wynik


def uslugi_do_restartu(wynik: dict) -> list[str]:
    """Nazwy usług nadzorcy do restartu po instalacji floty (kolejność startu nadzorcy: brama, potem panel)."""
    return [nazwa for nazwa, pole in (("brama", "restart_bramy"), ("panel", "restart_panelu")) if wynik.get(pole)]


def potwierdz_restart_panelu(u: Uklad, odcisk: str) -> bool:
    """Po restarcie (albo pierwszym starcie) panelu: zapis odcisku wtyczek, z którymi wstał (`<dane>/plugins/
    .odcisk-panelu`). True = zapisano; pusty odcisk (brak wtyczek panelu) niczego nie zapisuje."""
    odcisk = str(odcisk or "").strip()
    if not re.fullmatch(r"[0-9a-f]{16}", odcisk):
        return False
    cel = u.dane / "plugins" / ZNACZNIK_PANELU
    try:
        if cel.read_text(encoding="utf-8").strip() == odcisk:
            return False
    except OSError:
        pass
    przenosne.zapisz_atomowo(cel, odcisk + "\n")
    return True

