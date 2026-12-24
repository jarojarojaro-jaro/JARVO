#!/usr/bin/env python3
"""Testy Jarva: co biegnie dla której zmiany i szybka kontrola przed wypchnięciem.

    python scripts/testy.py szybko [--od REF]       do 60 s przed każdym pushem: nazwy plików, zebranie testów tak, jak
                                                    zrobi to Windows i macOS, testy zmienionych części, testy skryptów
                                                    powłoki jak na angielskim Macu i `jarvo skrypt validate`
    python scripts/testy.py plan ci|natywnie        (GitHub Actions) nogi do uruchomienia: macierz w $GITHUB_OUTPUT
                                 [--zakres zmiany|pelny]
    python scripts/testy.py komplet SHA [--czekaj S]  czy każda noga obu przebiegów jest zielona dla kodu, który jej
                                 [--przebieg P]     dotyczy: kod 0 = commit może iść do ludzi
    python scripts/testy.py ponow BIEG              zadania, dla których GitHub nie znalazł maszyny, jeszcze raz

Zasada: noga biegnie, gdy od jej ostatniego zielonego przebiegu zmienił się plik, który jej dotyczy (NOGI, CZESCI).
Czerwona, przerwana i nigdy nieuruchomiona noga nie liczy się jako sprawdzona, więc następny commit ją powtórzy, nawet
gdy sam zmienia tylko opis. Plik, którego nie zna żaden wzór, dotyczy wszystkich systemów. Dlatego zielony przebieg
`natywnie` commita znaczy: na każdym z pięciu systemów pełna instalacja przeszła dla kodu, który tego systemu dotyczy.

Sama biblioteka standardowa i `gh` (plan, komplet); `szybko` potrzebuje pytest z requirements-dev.txt.
"""
from __future__ import annotations

import argparse
import contextlib
import json
import os
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import time
from datetime import datetime
from fnmatch import fnmatchcase
from pathlib import Path

import rdzen

REPO = Path(__file__).resolve().parent.parent
REPO_GH = os.environ.get("GITHUB_REPOSITORY") or rdzen.REPO_GH

# ---------------------------------------------------------------- części repo i nogi, których dotyczą

# Pierwszy pasujący wzór (fnmatch, `*` obejmuje też „/”); bez wzoru: „instalacja”.
CZESCI = (
    ("panel", "hq/* tests/live/natywnie_panel.py tests/live/klik_panelu.py"),
    ("zywe", "tests/live/*"),
    ("testy", "tests/* pytest.ini requirements-dev.txt scripts/testy.py scripts/validate.py scripts/hooks/* "
              ".github/workflows/ci.yml .github/actions/*"),
    ("opisy", "docs/* site/* README.md CLAUDE.md AGENTS.md Makefile .gitignore scripts/deploy-site.sh "
              ".github/workflows/rdzen.yml .github/workflows/installer.yml .github/workflows/ponow.yml"),
    ("windows", "install.ps1 jarvo/bootstrap/install.ps1"),
    ("posix", "install.sh jarvo/bootstrap/install.sh"),
    ("skille", "profiles/*.md profiles/*.yaml shared/*.md shared/*.yaml wiedza/*.md knowledge/* evals/* security/*"),
    # programy skilli, które `natywnie` uruchamia na każdym systemie (media, dokumenty, 3D)
    ("instalacja", "profiles/jarvo-studio/scripts/render_html.cjs profiles/jarvo-wideo/scripts/* "
                   "shared/skills/warsztat-3d/* shared/skills/konwersja-plikow/* shared/skills/odczyt-ekranu/*"),
    ("skrypty", "profiles/* shared/*"),
)
SYSTEMY = {"W64": "windows-2025", "WARM": "windows-11-arm", "MARM": "macos-15", "L64": "ubuntu-24.04",
           "LARM": "ubuntu-24.04-arm"}
WINDOWS = ("W64", "WARM")
KROKI = "sprawdz panel komputer media dokumenty miejsce telefon drugi aktualizacja bez-sieci"
# Windows ma trzy instalacje obok siebie (jedna po drugiej trwały 57 do 79 min): od zera dokładnie jak u ludzi (na ARM64
# sama trwa do 31 min), a dwie pozostałe na dysku D: runnera, który zapisuje małe pliki 3 do 6 razy szybciej niż C:
CZESCI_WINDOWS = {"od-zera": "sprawdz komputer", "funkcje": "media dokumenty miejsce panel telefon drugi",
                  "aktualizacja": "aktualizacja bez-sieci"}
SZYBKA = "L64 szybka"        # instalacja i tylko te kroki, których dotyczy zmiana panelu, skilla albo testu na żywo
KROKI_SZYBKIEJ = (("sprawdz", "profiles/* shared/* wiedza/* knowledge/* evals/* security/* tests/live/natywnie_e2e.py "
                              "tests/live/natywnie_wspolne.py"),
                  ("panel", "hq/* tests/live/natywnie_panel.py tests/live/klik_panelu.py tests/live/natywnie_wspolne.py"),
                  ("media", "tests/live/natywnie_media.py"), ("dokumenty", "tests/live/natywnie_dokumenty.py"),
                  ("miejsce", "tests/live/natywnie_miejsce.py"), ("telefon", "tests/live/natywnie_telefon_3d.py"),
                  ("aktualizacja", "tests/live/natywnie_update.py"))
# noga = jedno zadanie GitHuba: „W64 od-zera”, „L64 wszystko”, „L64 szybka”
NOGI = {
    "natywnie": {**{f"{s} {c}": {"instalacja", "windows" if s in WINDOWS else "posix"} for s in SYSTEMY
                    for c in (CZESCI_WINDOWS if s in WINDOWS else ("wszystko",))},
                 SZYBKA: {"panel", "skille", "skrypty", "zywe"}},
    "ci": {"windows": {"instalacja", "windows", "posix", "panel", "skille", "skrypty", "zywe", "testy"},
           "macos": {"instalacja", "posix", "skrypty", "zywe", "testy"}},
}
CI_OS = {"windows": "windows-2025", "macos": "macos-15"}
# jawne wyjątki doctora i funkcji na runnerach (NAZWA=stan:powód; …), docs/NATYWNIE.md (g)
DOPUSC = ("wolne miejsce=uwaga:dysk runnera bywa mniejszy niż 10 GB wolnego; "
          "rutyny=uwaga:świeża instalacja bez mózgu, rutyny czekają na jego podłączenie (włączają się wtedy same)")
DOPUSC_LINUX = "; autostart=uwaga:runner bez user busa systemd, instalacja z JARVO_NO_AUTOSTART=1"
DOPUSC_E11 = {"W64": "manimgx=render ManimGX na runnerze bez GPU niesprawdzony (docs/NATYWNIE.md M04)",
              "WARM": "manimgx=render ManimGX na Windows arm64 (koło x64 w emulacji) niesprawdzony",
              "MARM": "manimgx=render ManimGX przez Metal na runnerze macOS niesprawdzony"}


def czesc(plik: str) -> str:
    return next((nazwa for nazwa, wzory in CZESCI if any(fnmatchcase(plik, w) for w in wzory.split())), "instalacja")


def dotyczace(przebieg: str, noga: str, pliki: list[str]) -> list[str]:
    """Pliki zmiany, które dotyczą nogi."""
    return [p for p in pliki if czesc(p) in NOGI[przebieg][noga]]


def kroki_szybkiej(pliki: list[str]) -> str:
    return " ".join(k for k, wzory in KROKI_SZYBKIEJ
                    if any(fnmatchcase(p, w) for p in pliki for w in wzory.split())) or "sprawdz"


def zadanie(przebieg: str, noga: str, pliki: list[str] = ()) -> dict:
    """Wiersz macierzy nogi; `nazwa` to nazwa zadania na GitHubie, po niej `komplet` je rozpoznaje."""
    if przebieg == "ci":
        return {"nazwa": f"testy ({CI_OS[noga]})", "os": CI_OS[noga]}
    system, czesc_nogi = noga.split()
    kroki = kroki_szybkiej(pliki) if noga == SZYBKA else CZESCI_WINDOWS.get(czesc_nogi, KROKI)
    linux = system in ("L64", "LARM")
    return {"nazwa": f"{noga} ({SYSTEMY[system]})", "noga": system, "czesc": czesc_nogi, "os": SYSTEMY[system],
            "kroki": kroki, "korzen": "D:\\Jarvo" if czesc_nogi in ("funkcje", "aktualizacja") else "",
            "bez_autostartu": "1" if linux else "", "dopusc": DOPUSC + (DOPUSC_LINUX if linux else ""),
            "dopusc_media": "", "dopusc_e11": DOPUSC_E11.get(system, "")}


# ---------------------------------------------------------------- GitHub: co jest sprawdzone

def git(*argv: str, kod: bool = False):
    r = subprocess.run(["git", "-C", str(REPO), *argv], stdin=subprocess.DEVNULL, capture_output=True)
    if kod:
        return r.returncode == 0
    if r.returncode:
        raise SystemExit(f"git {' '.join(argv[:3])}: {r.stderr.decode('utf-8', 'replace').strip()[-300:]}")
    return r.stdout.decode("utf-8")


def zmienione(od: str, do: str) -> list[str]:
    return [p for p in git("diff", "--name-only", "--no-renames", "-z", od, do).split("\0") if p]


def api(sciezka: str, metoda: str = "GET") -> dict:
    for proba in range(3):
        r = subprocess.run(["gh", "api", "-X", metoda, f"repos/{REPO_GH}/{sciezka}"], capture_output=True, encoding="utf-8")
        if r.returncode == 0:
            return json.loads(r.stdout or "{}")
        time.sleep(5 * (proba + 1))
    raise SystemExit(f"API GitHuba ({sciezka}): {r.stderr.strip()[-300:]}")


PROBY_MASZYNY = 4            # GitHub od grudnia 2026 nie ma dość maszyn macOS: zadanie czeka 15 min i jest anulowane
BEZ_MASZYNY = "bez maszyny"  # anulowane, zanim ruszyło: `ponow` puści je jeszcze raz, gdy cały przebieg się skończy
CZAS_NA_PONOWIENIE = 600     # s od końca przebiegu, w których ponow.yml powinien ruszyć


def zadania_biegu(bieg: dict, pamiec: dict) -> dict[str, str | None]:
    """Zadanie → wynik (None = jeszcze trwa, BEZ_MASZYNY = ponowi je `ponow`). Zadania skończonego przebiegu czytamy
    z API raz (`pamiec`): czekanie nie zużywa limitu zapytań."""
    skonczony = bieg["status"] == "completed"
    klucz = (bieg["id"], bieg["run_attempt"])
    zadania = pamiec.get(klucz) or api(f"actions/runs/{bieg['id']}/jobs?per_page=60")["jobs"]
    if skonczony:
        pamiec[klucz] = zadania
    od_konca = time.time() - datetime.fromisoformat(bieg["updated_at"].replace("Z", "+00:00")).timestamp()
    ponowi = bieg["run_attempt"] < PROBY_MASZYNY and (not skonczony or od_konca < CZAS_NA_PONOWIENIE)
    return {z["name"]: BEZ_MASZYNY if ponowi and z["conclusion"] == "cancelled" and not z["steps"] else z["conclusion"]
            for z in zadania}


def stan_nogi(przebieg: str, noga: str, zadania: dict[str, str | None]) -> str | None:
    """„zielona”, „trwa”, BEZ_MASZYNY, „czerwona” albo None (nie biegła). Pełna noga L64 sprawdza też wszystko, co
    sprawdza szybka."""
    nazwa = zadanie(przebieg, noga)["nazwa"]
    if nazwa not in zadania:
        return stan_nogi(przebieg, "L64 wszystko", zadania) if noga == SZYBKA else None
    return {"success": "zielona", None: "trwa", BEZ_MASZYNY: BEZ_MASZYNY}.get(zadania[nazwa], "czerwona")


def podstawy(przebieg: str, sha: str, stany: tuple[str, ...] = ("zielona",),
             pamiec: dict | None = None) -> dict[str, tuple[str, str]]:
    """Noga → (commit, stan): najnowszy przodek `sha` (albo on sam), na którym noga ma jeden ze `stany`. Noga, która
    w tym samym przebiegu nie dostała maszyny, nie ma na co czekać: `ponow` ruszy dopiero po jego końcu."""
    pamiec = {} if pamiec is None else pamiec
    wlasny = os.environ.get("GITHUB_RUN_ID")
    bez_czekania: set[str] = set()
    wynik: dict[str, tuple[str, str]] = {}
    biegi = api(f"actions/workflows/{przebieg}.yml/runs?per_page=60")["workflow_runs"]
    for b in sorted(biegi, key=lambda b: str(b["id"]) != wlasny):          # własny pierwszy, reszta od najnowszego
        if len(wynik) == len(NOGI[przebieg]):
            break
        if b["head_sha"] != sha and not git("merge-base", "--is-ancestor", b["head_sha"], sha, kod=True):
            continue
        zadania = zadania_biegu(b, pamiec)
        for noga in NOGI[przebieg]:
            stan = stan_nogi(przebieg, noga, zadania)
            if stan == BEZ_MASZYNY and str(b["id"]) == wlasny:
                bez_czekania.add(noga)
            if stan in stany and not (stan == BEZ_MASZYNY and noga in bez_czekania):
                wynik.setdefault(noga, (b["head_sha"], stan))
    return wynik


def do_uruchomienia(przebieg: str, sha: str, baza: dict[str, tuple[str, str]]) -> dict[str, list[str]]:
    """Noga → pliki, przez które ma pobiec (noga bez sprawdzonej podstawy: ["(nigdy nie była zielona)"])."""
    wynik = {}
    for noga in NOGI[przebieg]:
        if noga not in baza:
            wynik[noga] = ["(nigdy nie była zielona)"]
        elif pliki := dotyczace(przebieg, noga, zmienione(baza[noga][0], sha)):
            wynik[noga] = pliki
    return wynik


PLATFORMY = {"W64": "windows-x64", "WARM": "windows-arm64", "MARM": "macos-arm64", "L64": "linux-x64", "LARM": "linux-arm64"}


def drzewo_rust(sha: str) -> str | None:
    """Skrót drzewa rust/ commita: te same pliki to to samo wydanie (None: tego commita nie ma w repo)."""
    try:
        return git("rev-parse", f"{sha}:rust").strip()
    except SystemExit:
        return None


def budowa_przepadla(biegi: list[dict]) -> bool:
    """Żaden z przebiegów rdzen nie odda już wydania: w każdym, który trwa (a gdy nie trwa żaden, w najnowszym), jakieś
    zadanie jest czerwone. Anulowane bez maszyny wraca samo (`ponow`), a zielony przebieg bez wydania znaczy, że właściciel
    składa je z Maciem spoza GitHuba (macos_osobno): w obu wypadkach czekamy."""
    zywe = [b for b in biegi if b["status"] != "completed"] or biegi[:1]
    return bool(zywe) and all(any(z["conclusion"] in ("failure", "timed_out") for z in
                                  api(f"actions/runs/{b['id']}/jobs?per_page=60")["jobs"]) for b in zywe)


def czekaj_na_rdzen(sha: str, nogi: set[str], limit: float) -> None:
    """Wydanie programów Jarva dla rust/ tego kodu, z plikami systemów z macierzy. Buduje je przebieg rdzen dowolnego
    commita z tym samym rust/. Gdy nikt go już nie buduje, koniec od razu: wcześniej każda noga stała na nim 50 min,
    a potem sprawdzała instalację, której nie było."""
    wydanie, start, rust = rdzen.nazwa_wydania(rdzen.skrot(REPO)), time.monotonic(), drzewo_rust(sha)
    while True:
        try:
            sumy = rdzen._pobierz(f"{rdzen.WYDANIA}/{wydanie}/{rdzen.SUMY}", f"wydanie {wydanie}").decode("utf-8")
            brak = sorted(p for n, p in PLATFORMY.items() if n in nogi and f"jarvo-panel-{p}" not in sumy)
        except rdzen.BrakWydania:
            brak = ["całego wydania"]
        if not brak:
            print(f"wydanie {wydanie}: jest", flush=True)
            return
        czeka = time.monotonic() - start
        biegi = [b for b in api("actions/workflows/rdzen.yml/runs?per_page=30")["workflow_runs"]
                 if b["head_sha"] == sha or drzewo_rust(b["head_sha"]) == rust]
        powod = (f"nie oddał go w {limit / 60:.0f} min" if czeka > limit else
                 "nie ma przebiegu dla tego rust/" if not biegi and czeka > 300 else
                 "skończył się błędem" if budowa_przepadla(biegi) else "")
        if powod:
            raise SystemExit(f"wydanie {wydanie}: brak {', '.join(brak)}, a workflow rdzen {powod}"
                             + (f" ({biegi[0]['html_url']})" if biegi else ": gh workflow run rdzen.yml --ref <gałąź>"))
        print(f"czekam na wydanie {wydanie} (brak {', '.join(brak)})", flush=True)
        time.sleep(30)


def polecenie_plan(a) -> int:
    sha = a.sha or git("rev-parse", "HEAD").strip()
    if a.zakres == "pelny":
        nogi = {n: ["(pełny komplet)"] for n in NOGI[a.przebieg] if n != SZYBKA}
    else:
        # `ci` jest krótkie, więc nie opiera się na przebiegu, który jeszcze trwa; w `natywnie` pilnuje go `komplet`
        nogi = do_uruchomienia(a.przebieg, sha, podstawy(
            a.przebieg, sha, ("zielona", "trwa") if a.przebieg == "natywnie" else ("zielona",)))
        if "L64 wszystko" in nogi:
            nogi.pop(SZYBKA, None)
    macierz = [zadanie(a.przebieg, noga, pliki) for noga, pliki in nogi.items()]
    opis = [f"- **{noga}**: {', '.join(pliki[:6])}" + (f" i {len(pliki) - 6} innych" if len(pliki) > 6 else "")
            for noga, pliki in nogi.items()] or ["Zmiana nie dotyczy żadnej nogi: wszystko jest już sprawdzone."]
    print("\n".join(opis), flush=True)
    for zmienna, tekst in (("GITHUB_STEP_SUMMARY", "\n".join(opis) + "\n"),
                           ("GITHUB_OUTPUT", f"macierz={json.dumps(macierz, ensure_ascii=False)}\n")):
        if os.environ.get(zmienna):
            with open(os.environ[zmienna], "a", encoding="utf-8") as f:
                f.write(tekst)
    if a.przebieg == "natywnie" and macierz:
        czekaj_na_rdzen(sha, {z["noga"] for z in macierz}, 3300)
    return 0


def polecenie_komplet(a) -> int:
    sha, koniec, pamiec = git("rev-list", "-1", a.sha).strip(), time.monotonic() + a.czekaj, {}
    for przebieg in (a.przebieg,) if a.przebieg else tuple(NOGI):
        while brakuje := do_uruchomienia(przebieg, sha, podstawy(przebieg, sha, pamiec=pamiec)):
            # nogi, których nie sprawdzi nawet to, co jeszcze trwa albo wróci po ponowieniu
            przepadly = do_uruchomienia(przebieg, sha, podstawy(przebieg, sha, ("zielona", "trwa", BEZ_MASZYNY), pamiec))
            if przepadly or time.monotonic() >= koniec:
                for noga, pliki in brakuje.items():
                    print(f"{przebieg} {noga}: bez zielonego przebiegu dla {', '.join(pliki[:5])}"
                          + ("" if noga in przepadly else " (jeszcze trwa)"))
                return 1
            print(f"{przebieg}: czekam na {', '.join(brakuje)} z innego przebiegu", flush=True)
            time.sleep(60)
        print(f"{przebieg}: każda noga zielona dla kodu, który jej dotyczy ({sha[:12]})", flush=True)
    return 0


def polecenie_ponow(a) -> int:
    """Zadania, dla których GitHub nie znalazł maszyny (anulowane, zanim ruszyły), jeszcze raz; to nie wynik testów."""
    bieg = api(f"actions/runs/{a.bieg}")
    if bieg["status"] != "completed" or bieg["run_attempt"] >= PROBY_MASZYNY:
        print(f"bez ponowienia: {bieg['status']}, próba {bieg['run_attempt']}")
        return 0
    zadania = api(f"actions/runs/{a.bieg}/jobs?per_page=60")["jobs"]
    bez_maszyny = [z for z in zadania if z["conclusion"] == "cancelled" and not z["steps"]]
    if not bez_maszyny:
        print("bez ponowienia: każde zadanie miało maszynę")
        return 0
    print("bez maszyny: " + ", ".join(z["name"] for z in bez_maszyny))
    if len(bez_maszyny) > 1 and not any(z["conclusion"] == "failure" for z in zadania):
        api(f"actions/runs/{a.bieg}/rerun-failed-jobs", "POST")
    else:                                          # czerwone testy zostają: powtarzamy samo zadanie bez maszyny
        api(f"actions/jobs/{bez_maszyny[0]['id']}/rerun", "POST")
    return 0


# ---------------------------------------------------------------- szybka kontrola przed wypchnięciem

LIMIT_S = 58                 # całość do 60 s: testy, które nie zdążą, robi ci
NAZWY_WINDOWS = re.compile(r'[<>:"|?*\\\x00-\x1f]|[ .](/|$)|(^|/)(con|prn|aux|nul|com\d|lpt\d)(\.[^/]*)?(/|$)', re.I)


def zle_nazwy(pliki: list[str]) -> list[str]:
    """Ścieżki, których Windows nie zapisze albo które zleją się w jedną na Windowsie i macOS (wielkość liter)."""
    zle = [f"{p}: nazwa niedozwolona na Windowsie" for p in pliki if NAZWY_WINDOWS.search(p)]
    zle += [f"{p}: {len(p)} znaków, w katalogu instalacji przekroczy limit 260 Windowsa" for p in pliki if len(p) > 180]
    male: dict[str, str] = {}
    for p in pliki:
        if (inny := male.setdefault(p.casefold(), p)) != p:
            zle.append(f"{p} i {inny}: ten sam plik na Windowsie i macOS")
    return zle


def testy_zmiany(pliki: list[str]) -> list[str]:
    """Pliki testów zmiany: zmienione, potem te, które wymieniają zmieniony plik (ścieżka albo nazwa) albo jego katalog
    do dwóch poziomów, a gdy takich nie ma, te od katalogu głównego."""
    testy = {p.relative_to(REPO).as_posix(): p.read_text(encoding="utf-8") for p in sorted((REPO / "tests").glob("test_*.py"))}
    wynik = [p for p in pliki if p in testy]
    for p in pliki:
        if p in testy or czesc(p) == "opisy" or p.startswith("rust/"):
            continue
        czesci = p.split("/")
        katalog = ["/".join(czesci[:2]), '" / "'.join(czesci[:2])] if len(czesci) > 2 else []
        for zestaw in ([p, czesci[-1], Path(p).stem if p.endswith(".py") else p, *katalog], [czesci[0]]):
            trafione = [t for t, tekst in testy.items()
                        if any(re.search(rf"(?<![\w-]){re.escape(s)}(?![\w-])", tekst) for s in zestaw)]
            if trafione:
                wynik += trafione
                break
    return list(dict.fromkeys(wynik))


def python_testow() -> str:
    """Python z pytest: ten, który działa, albo .venv głównego drzewa repo."""
    glowne = Path(git("rev-parse", "--path-format=absolute", "--git-common-dir").strip()).parent
    for p in (sys.executable, *(str(d / ".venv" / w) for d in (REPO, glowne) for w in ("bin/python", "Scripts/python.exe"))):
        if shutil.which(p) and subprocess.run([p, "-c", "import pytest, yaml"], capture_output=True).returncode == 0:
            return p
    raise SystemExit("brak pytest: python -m pip install -r requirements-dev.txt")


def programy() -> tuple[dict[str, str], str | None]:
    """Otoczenie testów z programami tego rust/ (JARVO_TEST_BIN, JARVO_KOMPUTER_PROBY) i uwaga, gdy ich nie ma."""
    env, x, target = {}, ".exe" if os.name == "nt" else "", REPO / "rust" / "target"
    proby = os.environ.get("JARVO_KOMPUTER_PROBY") or str(target / f"jarvo-komputer-proby{x}")
    if Path(proby).is_file():
        env["JARVO_KOMPUTER_PROBY"] = proby
    try:
        return {**env, "JARVO_TEST_BIN": str(rdzen.program(REPO))}, None
    except rdzen.BrakWydania:
        swoj = target / "debug" / f"jarvo{x}"
        if swoj.is_file() and rdzen.aktualny(REPO):
            return {**env, "JARVO_TEST_BIN": str(swoj)}, f"programy z {swoj.parent}: wydania tego rust/ jeszcze nie ma"
        return env, ("testy bez uruchomienia: rust/ zmieniony, a wydania ani budowy nie ma (python scripts/rdzen.py "
                     "zbuduj && cd rust && cargo build --locked -p jarvo)")


def _mac(kat: Path) -> str:
    """PATH, w którym skrypt powłoki widzi angielskiego Maca (uname, defaults, sysctl)."""
    for nazwa, tresc in (("uname", 'case "${1:-}" in -m) echo arm64;; -r) echo 24.6.0;; *) echo Darwin;; esac'),
                         ("defaults", "printf '(\\n    \"en-US\"\\n)\\n'"), ("sysctl", "echo 1")):
        (kat / nazwa).write_text(f"#!/bin/sh\n{tresc}\n", encoding="utf-8")
        (kat / nazwa).chmod(0o755)
    return f"{kat}{os.pathsep}{os.environ.get('PATH', '')}"


class Kontrola:
    def __init__(self) -> None:
        self.t0, self.bledy, self.uwagi, self.blokada = time.monotonic(), [], [], threading.Lock()

    def uruchom(self, nazwa: str, argv: list[str], env: dict[str, str], *, przerywalne: bool = False,
                blad: str = r"^(FAILED|ERROR) ") -> None:
        """Jeden krok; `przerywalne` kończy po limicie bez błędu (resztę robi ci), pozostałe muszą dobiec. `blad`: wzór
        wiersza, który jest błędem zmiany; inne niepowodzenie z własnym wzorem to uwaga."""
        t = time.monotonic()
        with tempfile.TemporaryFile() as wyjscie:
            if przerywalne and shutil.which("nice"):            # kontrola stałej długości (validate) ma pierwszeństwo
                argv = ["nice", "-n", "10", *argv]
            p = subprocess.Popen(argv, cwd=REPO, env={**os.environ, **env}, stdin=subprocess.DEVNULL, stdout=wyjscie,
                                 stderr=subprocess.STDOUT)
            przerwane = False
            try:
                p.wait(max(5.0, LIMIT_S - (t - self.t0)) if przerywalne else 300)
            except subprocess.TimeoutExpired:
                przerwane = True
                p.send_signal(signal.SIGINT if os.name != "nt" else signal.SIGTERM)
                with contextlib.suppress(subprocess.TimeoutExpired):
                    p.wait(4)
                p.kill()
                p.wait()
            wyjscie.seek(0)
            tekst = wyjscie.read().decode("utf-8", "replace")
        padly = re.search(blad, tekst, re.M)
        if p.returncode and not padly and blad != r"^(FAILED|ERROR) ":
            with self.blokada:
                self.uwagi.append(f"{nazwa}: niesprawdzone, bo moduł jarvo_rdzen jest z innego rust/")
            return
        ostatni = next((w for w in reversed(tekst.splitlines()) if w.strip()), "")[:160]
        with self.blokada:
            if padly or p.returncode not in (0, 5) and not (przerwane and przerywalne):
                self.bledy.append(nazwa)
                opis = [w[:240] for w in tekst.splitlines() if not re.fullmatch(r"\S+\.py: \d+|", w)]
                print(f"✗ {nazwa} ({time.monotonic() - t:.0f} s)\n" + "\n".join("    " + w for w in opis)[-6000:])
            elif przerwane:
                self.uwagi.append(f"{nazwa}: nie wszystkie zdążyły w {LIMIT_S} s, resztę zrobi ci")
            else:
                print(f"✓ {nazwa} ({time.monotonic() - t:.0f} s)" + ("" if "::" in ostatni or ".py: " in ostatni else f": {ostatni}"))


def polecenie_szybko(a) -> int:
    k = Kontrola()
    od = a.od or git("merge-base", "HEAD", "origin/main").strip()
    pliki = [p for p in git("diff", "--name-only", "--no-renames", "-z", od).split("\0") if p]
    pliki += [p for p in git("ls-files", "-z", "--others", "--exclude-standard").split("\0") if p]
    if zle := zle_nazwy([p for p in git("ls-files", "-z", "--cached", "--others", "--exclude-standard").split("\0") if p]):
        k.bledy.append("nazwy plików")
        print("✗ nazwy plików\n    " + "\n    ".join(zle[:20]))
    python = python_testow()
    env, uwaga = programy()
    if uwaga:
        k.uwagi.append(uwaga)
    env = {**env, "PYTHONUTF8": "1", "PYTHONPATH": str(REPO / "tests"), "LC_ALL": "C.UTF-8"}      # język jak na runnerach
    pytest = [python, "-m", "pytest", "-p", "no:cacheprovider"]
    testy = [t for t in testy_zmiany(pliki) if (REPO / t).is_file()]
    # testy Komputera uruchamiają program prób już przy imporcie
    bez = [] if "JARVO_KOMPUTER_PROBY" in env else sorted(
        p.relative_to(REPO).as_posix() for p in (REPO / "tests").glob("test_*.py")
        if "porownanie_komputera" in p.read_text(encoding="utf-8"))
    if bez:
        testy = [t for t in testy if t not in bez]
        k.uwagi.append(f"bez {len(bez)} plików testów Komputera: potrzebny program prób (rust/README.md, JARVO_KOMPUTER_PROBY)")
    powloka = [t for t in testy if "wymaga_bash" in (REPO / t).read_text(encoding="utf-8")]
    with tempfile.TemporaryDirectory(prefix="jarvo-mac-") as kat:
        tory: list[list[tuple]] = [[], []]
        # moduł sprzed zmiany rust/ wystarcza do zebrania; błędem jest wtedy tylko to, czego nie ma udawany system
        blad = r"^(FAILED|ERROR) " if rdzen.aktualny(REPO) else r"\((na Windowsie|windows|macos)\)|czego Windows nie ma"
        jarvo = env.get("JARVO_TEST_BIN") or shutil.which("jarvo")
        for system in ("windows", "macos"):
            tory[0].append((f"zebranie testów jak {system}", [*pytest, "-qq", "-p", "udawany_system", "--collect-only",
                                                              *(f"--ignore={t}" for t in bez), "tests"],
                            {"JARVO_TEST_BIN": jarvo or "jarvo", **env, "JARVO_UDAWANY_SYSTEM": system}, False, blad))
        if jarvo:
            tory[1].append(("validate", [jarvo, "skrypt", "validate"], {"JARVO_REPO": str(REPO)}))
        else:
            k.uwagi.append("bez validate: brak programu jarvo")
        if testy and "JARVO_TEST_BIN" in env:
            if powloka and os.name != "nt":
                tory[0].append(("skrypty powłoki jak na angielskim Macu", [*pytest, "-q", "-p", "udawany_system", "-m", "wymaga_bash", *powloka],
                                {**env, "JARVO_UDAWANY_SYSTEM": "macos", "PATH": _mac(Path(kat))}, True))
            tory[1].append((f"testy zmiany ({len(testy)} plików)", [*pytest, "-q", *testy], env, True))
        watki = [threading.Thread(target=lambda tor=tor: [k.uruchom(*x[:3], **dict(zip(("przerywalne", "blad"), x[3:]))) for x in tor])
                 for tor in tory]
        for w in watki:
            w.start()
        for w in watki:
            w.join()
    if any(p.startswith("rust/") for p in pliki):
        skrzynie = sorted({p.split("/")[1] for p in pliki if p.startswith("rust/jarvo") and p.count("/") > 1})
        k.uwagi.append("Rust poza tą kontrolą: cd rust && cargo test " + (" ".join(f"-p {s}" for s in skrzynie) or "--workspace"))
    for u in k.uwagi:
        print("! " + u)
    print(f"{'NIE WYPYCHAJ: ' + ', '.join(k.bledy) if k.bledy else 'dobrze'} ({time.monotonic() - k.t0:.0f} s, "
          f"{len(pliki)} zmienionych plików od {od[:8]})")
    return 1 if k.bledy else 0


def main(argv: list[str] | None = None) -> int:
    p = argparse.ArgumentParser(description=__doc__.split("\n", 1)[0])
    s = p.add_subparsers(dest="polecenie", required=True)
    x = s.add_parser("szybko", help="kontrola przed wypchnięciem, do 60 s")
    x.add_argument("--od", help="commit, od którego liczy się zmiana (domyślnie wspólny przodek z origin/main)")
    x.set_defaults(f=polecenie_szybko)
    x = s.add_parser("plan", help="nogi do uruchomienia (GitHub Actions)")
    x.add_argument("przebieg", choices=tuple(NOGI))
    x.add_argument("--zakres", choices=("zmiany", "pelny"), default="zmiany")
    x.add_argument("--sha")
    x.set_defaults(f=polecenie_plan)
    x = s.add_parser("komplet", help="czy commit może iść do ludzi")
    x.add_argument("sha")
    x.add_argument("--czekaj", type=float, default=0, help="sekundy na nogi, które jeszcze trwają")
    x.add_argument("--przebieg", choices=tuple(NOGI))
    x.set_defaults(f=polecenie_komplet)
    x = s.add_parser("ponow", help="zadania bez maszyny GitHuba jeszcze raz (ponow.yml)")
    x.add_argument("bieg")
    x.set_defaults(f=polecenie_ponow)
    a = p.parse_args(argv)
    for strumien in (sys.stdout, sys.stderr):
        strumien.reconfigure(encoding="utf-8")
    return a.f(a)


if __name__ == "__main__":
    sys.exit(main())
