#!/usr/bin/env python3
"""Moduł natywny jarvo_rdzen (rust/README.md): skrót treści rust/, pobranie z wydania GitHuba, budowa lokalna.

    python scripts/rdzen.py skrot                skrót SHA-256 treści rust/ (klucz paczki)
    python scripts/rdzen.py pobierz [--czekaj S] moduł tej platformy z wydania rdzen-<skrót12>, suma z SUMY.txt;
                                                 --czekaj: brak wydania to ponowna próba co 15 s przez S sekund (CI
                                                 czeka na workflow rdzen, który buduje wydanie z tego samego pushu)
    python scripts/rdzen.py zbuduj [-- ARG ...]  budowa lokalna (cargo); ARG idą do `cargo build`
    python scripts/rdzen.py do-testow KATALOG    moduł do jarvo/, a `jarvo` i jarvo-komputer ze stykami prób do KATALOG
                                                 (ci); wypisuje zmienne otoczenia testów
    python scripts/rdzen.py zapewnij             moduł jest i pasuje do skrótu: nic; inaczej pobierz, a gdy wydania
                                                 nie ma i jest cargo, zbuduj
    --app KATALOG                                drzewo aplikacji (domyślnie katalog nad scripts/)
    --platforma P (pobierz, zapewnij)            moduł innej platformy niż ten Python, tylko z wydania

Moduł leży w pakiecie: `jarvo/jarvo_rdzen.abi3.so` (Windows `jarvo/jarvo_rdzen.pyd`), obok `jarvo/jarvo_rdzen.skrot`
ze skrótem, z którego powstał, i jego platformą w drugim wierszu (oba ignorowane przez git). Skrót to SHA-256 listy
wierszy `<sha256 pliku>  <ścieżka>` posortowanej po ścieżce, dla śledzonych plików pod rust/: w checkoucie gita
`git ls-files`, w drzewie z archiwum wersji wszystkie pliki poza rust/target/ (archiwum ma dokładnie pliki
śledzone). Commit, który nie rusza rust/, używa więc tej samej paczki. Wydania buduje i publikuje
.github/workflows/rdzen.yml.

Sama biblioteka standardowa (Python od 3.8) i bez importu jarvo.*: działa,
zanim moduł istnieje (aktualizacja, jarvo/start.py, CI).

Zmienne: JARVO_RDZEN_WYDANIA (adres wydań, domyślnie https://github.com/<repo>/releases/download; próby:
http://127.0.0.1:… albo file://…), JARVO_TOKEN (prywatna kopia repo: pobranie przez API GitHuba, klucz tylko
w nagłówku do api.github.com, bez przenoszenia przy przekierowaniu).
"""
from __future__ import annotations

import argparse
import contextlib
import hashlib
import http.client
import json
import os
import platform
import shutil
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request
from pathlib import Path
from typing import Callable, Mapping

REPO_GH = "jarojarojaro-jaro/JARVO"        
API = "https://api.github.com"
WYDANIA = f"https://github.com/{REPO_GH}/releases/download"
PLATFORMY = ("windows-x64", "windows-arm64", "macos-arm64", "linux-x64", "linux-arm64")
SUMY = "SUMY.txt"
PROBY = 3
CO_ILE_CZEKAJ_S = 15
CZAS_S = 60
RADA_BUDOWY = "zainstaluj Rusta (https://rustup.rs), wtedy moduł zbuduje się na miejscu"


class BladRdzenia(Exception):
    """Błąd po polsku dla właściciela (bez śladu stosu)."""


class BrakWydania(BladRdzenia):
    """Wydania rdzen-<skrót12> (albo jego pliku) nie ma na GitHubie."""


def domyslna_aplikacja() -> Path:
    """Katalog nad scripts/ (bez Path.resolve: na Windows rozwinąłby krótką nazwę 8.3, jak w jarvo/start.py)."""
    return Path(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))


def _maszyna() -> str:
    """Architektura komputera; na Windowsie z rejestru, bo Python x64 na ARM64 podaje swoją."""
    if sys.platform != "win32":
        return platform.machine()
    import winreg
    with winreg.OpenKey(winreg.HKEY_LOCAL_MACHINE,
                        r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment") as klucz:
        return winreg.QueryValueEx(klucz, "PROCESSOR_ARCHITECTURE")[0]


def platforma() -> str:
    """Platforma komputera w nazwach wydania."""
    system = {"win32": "windows", "darwin": "macos"}.get(sys.platform, sys.platform)
    arch = {"x86_64": "x64", "amd64": "x64", "aarch64": "arm64", "arm64": "arm64"}.get(_maszyna().lower())
    nazwa = f"{system}-{arch}"
    if nazwa not in PLATFORMY:
        raise BladRdzenia(f"Jarvo nie ma programu dla tego komputera ({sys.platform}, {_maszyna()}); "
                          f"są: {', '.join(PLATFORMY)}")
    return nazwa


def plik_modulu(app: Path, windows: bool = os.name == "nt") -> Path:
    return app / "jarvo" / ("jarvo_rdzen.pyd" if windows else "jarvo_rdzen.abi3.so")


def plik_komputera(app: Path, plat: str) -> Path:
    return app / "jarvo" / ("jarvo-komputer.exe" if plat.startswith("windows") else "jarvo-komputer")


def paczka_komputera(plat: str) -> str:
    return f"jarvo-komputer-{plat}" + (".exe" if plat.startswith("windows") else "")


def plik_skrotu(app: Path) -> Path:
    return app / "jarvo" / "jarvo_rdzen.skrot"


def nazwa_wydania(skrot_rust: str) -> str:
    return f"rdzen-{skrot_rust[:12]}"


def nazwa_paczki(plat: str) -> str:
    return f"jarvo_rdzen-{plat}{'.pyd' if plat.startswith('windows') else '.so'}"


def nazwa_prob(plat: str) -> str:
    """jarvo-komputer ze stykami prób (cecha `proby`): tylko dla testów, instalacja go nie pobiera."""
    return f"jarvo-komputer-proby-{plat}{'.exe' if plat.startswith('windows') else ''}"


def nazwa_panelu(plat: str) -> str:
    return f"jarvo-panel-{plat}{'.exe' if plat.startswith('windows') else ''}"


def suma(dane: bytes) -> str:
    return hashlib.sha256(dane).hexdigest()


def pliki_rust(app: Path) -> list[str]:
    """Ścieżki (względem `app`, z „/”) plików, z których liczy się skrót."""
    rust = app / "rust"
    if not rust.is_dir():
        raise BladRdzenia(f"{app} nie ma katalogu rust/: to nie jest drzewo Jarva z modułem natywnym")
    if (app / ".git").exists() and shutil.which("git"):
        r = subprocess.run(["git", "-C", str(app), "ls-files", "-z", "--", "rust"], stdin=subprocess.DEVNULL,
                           capture_output=True)
        if r.returncode == 0:
            return sorted(p for p in r.stdout.decode("utf-8").split("\0") if p and (app / p).is_file())
    wynik = []
    for katalog, podkatalogi, pliki in os.walk(rust):
        if Path(katalog) == rust and "target" in podkatalogi:
            podkatalogi.remove("target")
        wynik += [(Path(katalog) / p).relative_to(app).as_posix() for p in pliki]
    return sorted(wynik)


def skrot(app: Path) -> str:
    """Klucz paczki: SHA-256 posortowanej listy `<sha256 pliku>  <ścieżka>` plików pod rust/."""
    h = hashlib.sha256()
    for p in pliki_rust(app):
        h.update(f"{suma((app / p).read_bytes())}  {p}\n".encode("utf-8"))
    return h.hexdigest()


def _czytaj(p: Path) -> str | None:
    try:
        return p.read_text(encoding="utf-8").strip()
    except OSError:
        return None


def _otworz(url: str, *, accept: str | None = None, klucz: str | None = None):
    if not url.startswith(("https://", "http://127.0.0.1:", "file:")):
        raise BladRdzenia(f"tylko adresy https (dostałem {url[:60]})")
    zadanie = urllib.request.Request(url, headers={"User-Agent": "jarvo-rdzen"})
    if accept:
        zadanie.add_header("Accept", accept)
    if klucz and url.startswith(API + "/"):
        zadanie.add_header("X-GitHub-Api-Version", "2022-11-28")
        zadanie.add_unredirected_header("Authorization", f"Bearer {klucz}")
    return urllib.request.urlopen(zadanie, timeout=CZAS_S)


def _pobierz(url: str, co: str, *, accept: str | None = None, klucz: str | None = None) -> bytes:
    """Treść spod adresu; 404 (albo brak pliku przy file://) to BrakWydania, inne błędy po 3 próbach BladRdzenia."""
    for proba in range(1, PROBY + 1):
        try:
            with _otworz(url, accept=accept, klucz=klucz) as odp:
                return odp.read()
        except urllib.error.HTTPError as e:
            if e.code == 404:
                raise BrakWydania(f"{co}: nie ma go (HTTP 404, {url})") from None
            if e.code < 500 or proba == PROBY:
                raise BladRdzenia(f"{co}: HTTP {e.code} ({url})") from None
        except urllib.error.URLError as e:
            if isinstance(e.reason, FileNotFoundError):
                raise BrakWydania(f"{co}: nie ma go ({url})") from None
            if proba == PROBY:
                raise BladRdzenia(f"{co}: brak połączenia ({e.reason}). Sprawdź sieć i spróbuj jeszcze raz.") from None
        except (OSError, http.client.HTTPException) as e:
            if proba == PROBY:
                raise BladRdzenia(f"{co}: połączenie urwało się ({type(e).__name__}: {e}). Spróbuj jeszcze raz.") \
                    from None
        time.sleep(2 * proba)
    raise AssertionError("nieosiągalne")


def _adresy(wydanie: str, nazwy: list[str], env: Mapping[str, str]) -> tuple[dict[str, str], str | None, str | None]:
    """Adresy plików wydania, nagłówek Accept i klucz. Prywatna kopia (JARVO_TOKEN): pliki przez API GitHuba."""
    baza = env.get("JARVO_RDZEN_WYDANIA")
    klucz = env.get("JARVO_TOKEN") or None
    if baza or not klucz:
        baza = (baza or WYDANIA).rstrip("/")
        return {n: f"{baza}/{wydanie}/{n}" for n in nazwy}, None, None
    opis = json.loads(_pobierz(f"{API}/repos/{REPO_GH}/releases/tags/{wydanie}", f"wydanie {wydanie}",
                               accept="application/vnd.github+json", klucz=klucz))
    pliki = {a.get("name"): a.get("url") for a in opis.get("assets") or []}
    brak = [n for n in nazwy if not pliki.get(n)]
    if brak:
        raise BrakWydania(f"wydanie {wydanie}: nie ma plików {', '.join(brak)}")
    return {n: pliki[n] for n in nazwy}, "application/octet-stream", klucz


def _zapisz_atomowo(cel: Path, dane: bytes, tryb: int) -> None:
    fd, tymczasowy = tempfile.mkstemp(dir=str(cel.parent), prefix=cel.name + ".", suffix=".tmp")
    try:
        with os.fdopen(fd, "wb") as f:
            f.write(dane)
            f.flush()
            os.fsync(f.fileno())
        os.chmod(tymczasowy, tryb)
        os.replace(tymczasowy, cel)
    except BaseException:
        with contextlib.suppress(OSError):
            os.unlink(tymczasowy)
        raise


def poloz(app: Path, dane: bytes, skrot_rust: str, plat: str, komputer: bytes) -> None:
    """Moduł platformy `plat` i plik skrótu (wiersz skrótu, wiersz platformy) w jarvo/, każdy atomowo; skrót po
    module (urwane w środku = pobranie od nowa)."""
    modul = plik_modulu(app, plat.startswith("windows"))
    try:
        _zapisz_atomowo(plik_komputera(app, plat), komputer, 0o755)
        _zapisz_atomowo(modul, dane, 0o755)
        _zapisz_atomowo(plik_skrotu(app), f"{skrot_rust}\n{plat}\n".encode("utf-8"), 0o644)
    except PermissionError as e:
        raise BladRdzenia(f"nie podmienię {modul} ({e}): moduł jest w użyciu (zamknij procesy Jarva z tego "
                          "katalogu) albo katalog jest tylko do odczytu") from None


def _z_wydania(wydanie: str, paczka: str, plat: str, env: Mapping[str, str], log: Callable[[str], None]) -> bytes:
    try:
        adresy, accept, klucz = _adresy(wydanie, [SUMY, paczka], env)
        log(f"pobieram {paczka} z wydania {wydanie}")
        sumy_wydania = {}
        for wiersz in _pobierz(adresy[SUMY], f"{SUMY} wydania {wydanie}", accept=accept,
                               klucz=klucz).decode("utf-8").splitlines():
            czesci = wiersz.split()
            if len(czesci) == 2:
                sumy_wydania[czesci[1].lstrip("*")] = czesci[0].lower()
        if paczka not in sumy_wydania:
            raise BrakWydania(f"{SUMY} wydania {wydanie} nie ma pliku {paczka}")
        dane = _pobierz(adresy[paczka], f"{paczka} z wydania {wydanie}", accept=accept, klucz=klucz)
    except BrakWydania as e:
        raise BrakWydania(f"brak wydania {wydanie} z modułem jarvo_rdzen dla {plat} ({e})") from None
    if suma(dane) != sumy_wydania[paczka]:
        raise BladRdzenia(f"suma {paczka} z wydania {wydanie} się nie zgadza (plik {suma(dane)[:16]}…, {SUMY} "
                          f"{sumy_wydania[paczka][:16]}…): moduł zostaje bez zmian. Spróbuj jeszcze raz.")
    return dane


def program(app: Path, env: Mapping[str, str] = os.environ) -> Path:
    """Wejście dla aktualizacji ze starszego Jarva: publikujemy binarkę dopiero po weryfikacji wszystkich plików
    (moduł, jarvo-komputer, jarvo-panel i jarvo)."""
    plat = platforma()
    rozszerzenie = ".exe" if plat.startswith("windows") else ""
    katalog = app / "bin"
    cel = katalog / f"jarvo{rozszerzenie}"
    cel_panelu = katalog / f"jarvo-panel{rozszerzenie}"
    for sciezka in (katalog, cel, cel_panelu):
        if sciezka.is_symlink() or (hasattr(sciezka, "is_junction") and sciezka.is_junction()):
            raise BladRdzenia(f"odmawiam instalacji przez dowiązanie: {sciezka}")
    skrot_rust = skrot(app)
    zgodny = aktualny(app, skrot_rust, plat)
    if cel.is_file() and cel_panelu.is_file() and zgodny:
        return cel

    def log(tekst: str) -> None:
        print(tekst, file=sys.stderr, flush=True)

    wydanie = nazwa_wydania(skrot_rust)
    dane = _z_wydania(wydanie, f"jarvo-{plat}{rozszerzenie}", plat, env, log)
    dane_panelu = _z_wydania(wydanie, nazwa_panelu(plat), plat, env, log)
    if not zgodny:
        pobierz(app, skrot_rust, env, log, plat)
    katalog.mkdir(exist_ok=True)
    _zapisz_atomowo(cel_panelu, dane_panelu, 0o755)
    _zapisz_atomowo(cel, dane, 0o755)
    return cel


def pobierz_do_testow(app: Path, cel: Path, env: Mapping[str, str] = os.environ,
                      log: Callable[[str], None] = print) -> dict[str, str]:
    """Moduł w `app` i programy testów w `cel` z jednego wydania; zwraca otoczenie testów."""
    plat, wydanie = platforma(), nazwa_wydania(skrot(app))
    x = ".exe" if plat.startswith("windows") else ""
    pobierz(app, None, env, log, plat)
    cel.mkdir(exist_ok=True)
    wynik = {}
    for zmienna, paczka, nazwa in (("JARVO_TEST_BIN", f"jarvo-{plat}{x}", f"jarvo{x}"),
                                   ("JARVO_KOMPUTER_PROBY", nazwa_prob(plat), f"jarvo-komputer-proby{x}")):
        _zapisz_atomowo(cel / nazwa, _z_wydania(wydanie, paczka, plat, env, log), 0o755)
        wynik[zmienna] = str(cel / nazwa)
    return wynik


def pobierz(app: Path, skrot_rust: str | None = None, env: Mapping[str, str] = os.environ,
            log: Callable[[str], None] = print, plat: str | None = None) -> None:
    """Moduł platformy `plat` (domyślnie tego Pythona) z wydania rdzen-<skrót12>; suma pliku musi się zgadzać
    z SUMY.txt, inaczej stary plik zostaje bez zmian."""
    skrot_rust = skrot_rust or skrot(app)
    plat, wydanie = plat or platforma(), nazwa_wydania(skrot_rust)
    paczka = nazwa_paczki(plat)
    program = paczka_komputera(plat)
    try:
        # Windows ARM64: Hermes działa na Pythonie arm64, a programy mowy na Pythonie x64
        druga = nazwa_paczki("windows-x64") if plat == "windows-arm64" else None
        adresy, accept, klucz = _adresy(wydanie, [SUMY, paczka, program, *([druga] if druga else [])], env)
        log(f"moduł jarvo_rdzen: pobieram {paczka} z wydania {wydanie}")
        sumy_wydania = {}
        for wiersz in _pobierz(adresy[SUMY], f"{SUMY} wydania {wydanie}", accept=accept,
                               klucz=klucz).decode("utf-8").splitlines():
            czesci = wiersz.split()
            if len(czesci) == 2:
                sumy_wydania[czesci[1].lstrip("*")] = czesci[0].lower()
        def sprawdzona(nazwa: str) -> bytes:
            if nazwa not in sumy_wydania:
                raise BrakWydania(f"{SUMY} wydania {wydanie} nie ma pliku {nazwa}")
            plik = _pobierz(adresy[nazwa], f"{nazwa} z wydania {wydanie}", accept=accept, klucz=klucz)
            skrot_pliku = suma(plik)
            if skrot_pliku != sumy_wydania[nazwa]:
                raise BladRdzenia(f"suma {nazwa} z wydania {wydanie} się nie zgadza (plik {skrot_pliku[:16]}…, "
                                  f"{SUMY} {sumy_wydania[nazwa][:16]}…): moduł zostaje bez zmian. Spróbuj jeszcze raz.")
            return plik

        dane = sprawdzona(paczka)
        komputer = sprawdzona(program)
        if druga:
            _zapisz_atomowo(app / "jarvo" / "jarvo_rdzen-x64.pyd", sprawdzona(druga), 0o755)
    except BrakWydania as e:
        raise BrakWydania(f"brak wydania {wydanie} z modułem jarvo_rdzen dla {plat} ({e})") from None
    poloz(app, dane, skrot_rust, plat, komputer)
    log(f"moduł jarvo_rdzen: {plik_modulu(app, plat.startswith('windows'))} ({len(dane)} B, {plat}, suma zgodna)")


def z_czekaniem(pobranie: Callable, ile_s: float, log: Callable[[str], None]):
    """Wynik `pobranie()`; brak wydania to ponowna próba co 15 s przez `ile_s` sekund."""
    koniec = time.monotonic() + ile_s
    while True:
        try:
            return pobranie()
        except BrakWydania as e:
            if time.monotonic() + CO_ILE_CZEKAJ_S > koniec:
                raise
            log(f"{e}: czekam {CO_ILE_CZEKAJ_S} s na wydanie (workflow rdzen)")
            time.sleep(CO_ILE_CZEKAJ_S)


def _cargo() -> str | None:
    """cargo z PATH albo z domyślnego miejsca rustup (`$CARGO_HOME/bin`, `~/.cargo/bin`)."""
    znaleziony = shutil.which("cargo")
    if znaleziony:
        return znaleziony
    dom = Path(os.environ.get("CARGO_HOME") or Path.home() / ".cargo") / "bin" / ("cargo.exe" if os.name == "nt"
                                                                                   else "cargo")
    return str(dom) if dom.is_file() else None


def zbuduj(app: Path, argumenty: list[str] | None = None, log: Callable[[str], None] = print) -> None:
    """`cargo build --release` w rust/ (wersję Rusta wybiera rust/rust-toolchain.toml): biblioteka i jarvo-komputer."""
    cargo = _cargo()
    if not cargo:
        raise BladRdzenia(f"budowa lokalna potrzebuje cargo: {RADA_BUDOWY}")
    skrot_rust = skrot(app)
    env = dict(os.environ)
    env["PATH"] = os.path.dirname(cargo) + os.pathsep + env.get("PATH", "")
    argv = [cargo, "build", "--release", "-p", "jarvo-wtyczki", "-p", "jarvo-komputer",
            "--config=build.rustflags=['--cap-lints=warn']", "--message-format=json-render-diagnostics", *(argumenty or [])]
    log(f"moduł jarvo_rdzen: buduję lokalnie ({' '.join(argv[1:])})")
    wynik = subprocess.run(argv, cwd=app / "rust", env=env, stdout=subprocess.PIPE, stdin=subprocess.DEVNULL)
    if wynik.returncode:
        raise BladRdzenia(f"cargo build zakończył się kodem {wynik.returncode} (opis wyżej)")
    pliki = {}
    for w in map(json.loads, wynik.stdout.splitlines()):
        if w.get("reason") == "compiler-artifact" and w["target"]["name"] in ("jarvo_rdzen", "jarvo-komputer"):
            pliki[w["target"]["name"]] = w.get("executable") or next(
                p for p in w["filenames"] if p.endswith((".so", ".dylib", ".dll")))
    if len(pliki) != 2:
        raise BladRdzenia(f"budowa dała tylko: {', '.join(pliki) or 'nic'}")
    if skrot(app) != skrot_rust:
        raise BladRdzenia("rust/ zmienił się w trakcie budowy: uruchom polecenie jeszcze raz")
    dane = Path(pliki["jarvo_rdzen"]).read_bytes()
    poloz(app, dane, skrot_rust, platforma(), Path(pliki["jarvo-komputer"]).read_bytes())
    log(f"moduł jarvo_rdzen: {plik_modulu(app)} ({len(dane)} B, zbudowany lokalnie)")


def zapisany(app: Path) -> tuple[str | None, str | None]:
    """Skrót i platforma z jarvo/jarvo_rdzen.skrot (None, gdy pliku albo wiersza brak)."""
    wiersze = (_czytaj(plik_skrotu(app)) or "").split()
    return (wiersze[0] if wiersze else None), (wiersze[1] if len(wiersze) > 1 else None)


def aktualny(app: Path, skrot_rust: str | None = None, plat: str | None = None) -> bool:
    """Moduł platformy `plat` (domyślnie tego Pythona) jest, a jego skrót pasuje do rust/ tego drzewa."""
    plat = plat or platforma()
    return (plik_modulu(app, plat.startswith("windows")).is_file() and plik_komputera(app, plat).is_file()
            and zapisany(app) == (skrot_rust or skrot(app), plat))


def zapewnij(app: Path, env: Mapping[str, str] = os.environ, log: Callable[[str], None] = print,
             plat: str | None = None) -> str:
    """Moduł zgodny z rust/: „aktualny”, „pobrany” albo „zbudowany”; inaczej BladRdzenia z nazwą wydania i radą.
    Inna platforma niż ten Python (`plat`, np. Linux kontenera na hoście z Dockerem) tylko z wydania."""
    skrot_rust = skrot(app)
    if plat is None:
        plat, obca = platforma(), False
    else:
        try:
            obca = plat != platforma()
        except BladRdzenia:
            obca = True
    if aktualny(app, skrot_rust, plat):
        log(f"moduł jarvo_rdzen: aktualny ({nazwa_wydania(skrot_rust)}, {plat})")
        return "aktualny"
    try:
        pobierz(app, skrot_rust, env, log, plat)
        return "pobrany"
    except BrakWydania as e:
        if obca or not _cargo():
            rada = "" if obca else f"; albo {RADA_BUDOWY}"
            raise BladRdzenia(f"{e}. Rada: poczekaj, aż GitHub Actions (workflow rdzen) opublikuje wydanie "
                              f"{nazwa_wydania(skrot_rust)} (kilkanaście minut po pushu), i uruchom polecenie "
                              f"jeszcze raz{rada}.") from None
        log(f"{e}: jest cargo, więc buduję lokalnie")
    zbuduj(app, log=log)
    return "zbudowany"


def main(argv: list[str] | None = None) -> int:
    for wyjscie in (sys.stdout, sys.stderr):         # konsola Windows z cp1252 nie zna polskich liter
        if hasattr(wyjscie, "reconfigure"):
            wyjscie.reconfigure(encoding="utf-8", errors="replace")
    wspolne = argparse.ArgumentParser(add_help=False)
    wspolne.add_argument("--app", type=Path, default=argparse.SUPPRESS,
                         help="drzewo aplikacji (domyślnie katalog nad scripts/)")
    ap = argparse.ArgumentParser(prog="rdzen.py", parents=[wspolne],
                                 description="Moduł natywny jarvo_rdzen: skrót, pobranie, budowa (rust/README.md).")
    pod = ap.add_subparsers(dest="polecenie", required=True)
    pod.add_parser("skrot", parents=[wspolne], help="skrót SHA-256 treści rust/")
    pb = pod.add_parser("pobierz", parents=[wspolne], help="moduł z wydania rdzen-<skrót12> dla tej platformy")
    pb.add_argument("--czekaj", type=float, default=0.0, metavar="S",
                    help="brak wydania: ponawiaj co 15 s przez S sekund")
    pb.add_argument("--platforma", choices=PLATFORMY, help="moduł dla innej platformy niż ten Python")
    zb = pod.add_parser("zbuduj", parents=[wspolne], help="budowa lokalna (cargo)")
    zb.add_argument("argumenty", nargs=argparse.REMAINDER, help="argumenty dla cargo build (po --)")
    za = pod.add_parser("zapewnij", parents=[wspolne], help="aktualny: nic; inaczej pobierz albo zbuduj")
    za.add_argument("--platforma", choices=PLATFORMY,
                    help="moduł dla innej platformy niż ten Python (tylko z wydania), np. Linux kontenera")
    dt = pod.add_parser("do-testow", parents=[wspolne], help="programy testów z wydania; wypisuje ich zmienne otoczenia")
    dt.add_argument("cel", type=Path)
    dt.add_argument("--czekaj", type=float, default=0.0, metavar="S", help="jak w `pobierz`")
    a = ap.parse_args(argv)
    app = getattr(a, "app", None) or domyslna_aplikacja()

    def log(tekst: str) -> None:
        print(tekst, flush=True)

    try:
        if a.polecenie == "skrot":
            print(skrot(app))
        elif a.polecenie == "do-testow":
            def na_stderr(tekst: str) -> None:           # stdout to otoczenie dla $GITHUB_ENV
                print(tekst, file=sys.stderr, flush=True)
            for zmienna, wartosc in z_czekaniem(
                    lambda: pobierz_do_testow(app, Path(os.path.abspath(a.cel)), log=na_stderr), a.czekaj, na_stderr).items():
                print(f"{zmienna}={wartosc}")
        elif a.polecenie == "pobierz":
            z_czekaniem(lambda: pobierz(app, log=log, plat=a.platforma), a.czekaj, log)
        elif a.polecenie == "zbuduj":
            zbuduj(app, a.argumenty[1:] if a.argumenty[:1] == ["--"] else a.argumenty, log=log)
        else:
            zapewnij(app, log=log, plat=a.platforma)
    except BladRdzenia as e:
        print(f"BŁĄD: {e}", file=sys.stderr, flush=True)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
