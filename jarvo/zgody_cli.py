"""Sprawdzenie `jarvo doctor` dla wtyczki zgód (docs/NATYWNIE.md, sekcja (d) i ryzyko Z39).

Bez kontenera zgody są główną ochroną, więc każdy profil, który obsługuje brama Jarva (host i profile w
`<dane>/profiles`), ma mieć jarvo-zgody: włączoną w `plugins.enabled` swojego config.yaml i leżącą w swoim
`plugins/jarvo-zgody`. Hermes trzyma menedżera wtyczek osobno dla każdego katalogu profilu i wypełnia go, gdy
działająca brama zobaczy profil, więc wtyczka dodana później działa w bramie dopiero po jej restarcie (do tego czasu
zapisy w tym profilu idą bez pytania). Config czyta Python Hermesa (PyYAML), jednym procesem dla wszystkich profili.

Wynik: profil floty albo host bez wtyczki = blad (instalacja dodaje ją każdemu profilowi floty), inny profil bez
wtyczki = uwaga, wtyczka nowsza niż start działającej bramy = uwaga z radą `jarvo serwis --restart brama`.
"""
from __future__ import annotations

import datetime as dt
import json
import os
import re
import subprocess
from pathlib import Path
from typing import Callable

from . import flota, instalator, lekki_profil, nadzorca, srodowisko
from .sciezki import Uklad

NAZWA = "jarvo-zgody"
SPRAWDZENIE = "zgody w profilach"
LADOWANIE = "wtyczki bramy"
# Hermes pomija wtyczkę, której import i register() nie skończyły się w `plugins.load_timeout_seconds`, i pracuje dalej
# bez niej do restartu. Liczą się tylko wtyczki Jarva (`jarvo-…`), także z opcjonalnym identyfikatorem `[sesja]` i
# komunikatami skipped / not loaded / has no register() function.
CZAS_LINII = re.compile(r"^(\d{4}-\d\d-\d\d \d\d:\d\d:\d\d),(\d{3})\b", re.M)
NIEZALADOWANA = re.compile(
    r"^(\d{4}-\d\d-\d\d \d\d:\d\d:\d\d),(\d{3}) \S+(?: \[[^\]]+\])? hermes_cli\.plugins: "
    r"(?:Failed to load plugin '(jarvo-[^']+)'"
    r"|Plugin '(jarvo-[^']+)'[^\n]*(?:\bskipped\b|\bnot loaded\b|has no register\(\) function))",
    re.M,
)
OGON_LOGU = 3 * 1024 * 1024  # Hermes obraca errors.log przy 2 MiB; limit powyżej progu rotacji mieści cały plik
TOLERANCJA_STARTU = 1.0      # s tolerancji dla zapisu startu bramy zaokrąglonego do pełnych sekund
# Python Hermesa: dla hosta i każdego profilu z config.yaml {profil, wlaczona, jest, wtyczka_od, blad}; wtyczka_od =
# czas powstania dowiązania wtyczki (profile floty mają dowiązanie do <dane>/plugins, a jego mtime to chwila dodania).
# Kopia katalogu (host) nie mówi, kiedy doszła: mtime katalogu wtyczki zmienia import (__pycache__), a mtime plugins/
# podmiana innej wtyczki (np. samego panelu bez restartu bramy); CI natywnie: fałszywe uwagi dla hosta. Bez configu.
SKRYPT = r"""
import json, os, sys
from pathlib import Path
try:
    import hermes_yaml as yaml          # Hermes 1.0: ruamel; PyYAML-a w jego środowisku nie ma
except ImportError:
    import yaml
dane, nazwa = Path(sys.argv[1]), sys.argv[2]
domy = [("host", dane)] + sorted((p.name, p) for p in (dane / "profiles").glob("*") if (p / "config.yaml").is_file())
wynik = []
for imie, dom in domy:
    wl, blad = [], None
    try:
        cfg = yaml.safe_load((dom / "config.yaml").read_text(encoding="utf-8")) or {}
        wl = (cfg.get("plugins") or {}).get("enabled") or [] if isinstance(cfg, dict) else []
    except Exception as e:
        blad = type(e).__name__
    wt = dom / "plugins" / nazwa
    lacze = os.path.islink(wt) or getattr(os.path, "isjunction", lambda _p: False)(wt)   # Windows: junction
    od = os.lstat(wt).st_mtime if lacze else None
    wynik.append({"profil": imie, "wlaczona": isinstance(wl, list) and nazwa in [str(x) for x in wl],
                  "jest": (wt / "plugin.yaml").is_file() and (wt / "__init__.py").is_file(), "wtyczka_od": od, "blad": blad})
print(json.dumps(wynik))
"""


def _wynik(stan: str, opis: str, rada: str = "") -> dict:
    return {"nazwa": SPRAWDZENIE, "stan": stan, "opis": opis, "rada": rada}


def _python_hermesa(u: Uklad) -> Path | None:
    c = srodowisko.biezace(u).get("hermes")
    p = srodowisko.hermes_python(Path(c)) if c else None
    return p if p and p.is_file() else None


def _lokalna_strefa() -> dt.tzinfo:
    return dt.datetime.now().astimezone().tzinfo or dt.timezone.utc


def dzialajaca_brama(u: Uklad) -> tuple[int, float] | None:
    """(pid, start_epoka_utc) działającej bramy z `<stan>/nadzorca.json` po weryfikacji procesu; None, gdy nie działa."""
    stan = nadzorca.stan_z_pliku(u)
    brama = (stan.get("uslugi") or {}).get("brama") or {}
    pid, odcisk = brama.get("pid"), brama.get("odcisk")
    if (not stan.get("dziala") or brama.get("stan") != "dziala" or not brama.get("od")
            or not isinstance(pid, int) or pid <= 0 or not isinstance(odcisk, str) or not odcisk
            or nadzorca._odcisk(pid) != odcisk):
        return None
    try:
        od = dt.datetime.fromisoformat(str(brama["od"]))
    except ValueError:
        return None
    if od.tzinfo is None:
        od = od.replace(tzinfo=_lokalna_strefa())
    return pid, od.astimezone(dt.timezone.utc).timestamp()


def start_bramy(u: Uklad) -> float | None:
    """Kiedy wystartowała działająca brama (epoka, z `<stan>/nadzorca.json`); None, gdy brama nie działa."""
    info = dzialajaca_brama(u)
    return info[1] if info else None


def _domy_bramy(u: Uklad) -> list[tuple[str, Path]]:
    """Host i aktywne profile bramy (z `config.yaml`, bez profilu trybu lekkiego)."""
    return [("host", u.dane)] + sorted(
        (p.name, p) for p in (u.dane / "profiles").glob("*")
        if p.is_dir() and p.name != lekki_profil.PROFIL and (p / "config.yaml").is_file())


def _czytaj_log(sciezka: Path) -> tuple[str | None, bool]:
    """Czyta końcówkę pliku logu (do `OGON_LOGU` bajtów). Zwraca `(tekst, obciety)` albo `(None, False)` przy błędzie."""
    try:
        with sciezka.open("rb") as f:
            rozmiar = f.seek(0, os.SEEK_END)
            obciety = rozmiar > OGON_LOGU
            f.seek(rozmiar - OGON_LOGU if obciety else 0)
            return f.read().decode("utf-8", "replace"), obciety
    except OSError:
        return None, False


def _czas_z_linii(data: str, ms: str, strefa: dt.tzinfo) -> float | None:
    """Konwertuje znacznik czasu z logu Hermesa (z milisekundami) w danej strefie na epokę UTC."""
    try:
        chwila = dt.datetime.strptime(data, "%Y-%m-%d %H:%M:%S").replace(microsecond=int(ms) * 1000, tzinfo=strefa)
        return chwila.astimezone(dt.timezone.utc).timestamp()
    except ValueError:
        return None


def _strefa_pliku(sciezka: Path, tekst: str, domyslna: dt.tzinfo) -> dt.tzinfo:
    """Wyznacza strefę czasu wpisów w pliku logu z różnicy między jego ostatnim znacznikiem a `st_mtime` (UTC).
    Gdy plik ma syntetyczną datę niepasującą do `st_mtime`, wraca do `domyslna`."""
    ostatni = None
    for m in CZAS_LINII.finditer(tekst):
        ostatni = m
    if ostatni is None:
        return domyslna
    naiwny_utc = _czas_z_linii(ostatni[1], ostatni[2], dt.timezone.utc)
    if naiwny_utc is None:
        return domyslna
    try:
        mtime = sciezka.stat().st_mtime
    except OSError:
        return domyslna
    roznica = naiwny_utc - mtime
    przesuniecie = round(roznica / 900) * 900
    if -12 * 3600 <= przesuniecie <= 14 * 3600 and abs(roznica - przesuniecie) <= 120:
        return dt.timezone(dt.timedelta(seconds=przesuniecie))
    return domyslna


def skanuj_ladowanie(u: Uklad, start: float, *, strefa: dt.tzinfo | None = None) -> tuple[list[tuple[str, str]], list[str]]:
    """Skanuje `logs/errors.log.1` i `logs/errors.log` hosta i aktywnych profili od `start` (epoka UTC).
    Porównuje czasy w jednej strefie (UTC) z tolerancją `TOLERANCJA_STARTU` (1 s).
    Zwraca `(braki, niepelne)`: listę `(profil, wtyczka)` z błędem ładowania oraz profile z brakiem lub
    niepełnym odczytem logu od startu bramy."""
    braki: list[tuple[str, str]] = []
    niepelne: list[str] = []
    domyslna = strefa or _lokalna_strefa()
    prog = start - TOLERANCJA_STARTU
    for imie, dom in _domy_bramy(u):
        log = dom / "logs" / "errors.log"
        kopia = dom / "logs" / "errors.log.1"
        ma_kopie = kopia.exists()
        if not log.is_file() and not ma_kopie:
            continue
        czesci: list[tuple[str, dt.tzinfo]] = []
        niepelny = False
        obciety_caly = False
        for p in ([kopia, log] if ma_kopie else [log]):
            tekst, obciety = _czytaj_log(p)
            if tekst is None:
                niepelny = True
                continue
            tz = strefa or _strefa_pliku(p, tekst, domyslna)
            czesci.append((tekst, tz))
            obciety_caly = obciety_caly or obciety
        najstarszy: float | None = None
        for tekst, tz in czesci:
            if najstarszy is None:
                m0 = CZAS_LINII.search(tekst)
                if m0:
                    najstarszy = _czas_z_linii(m0[1], m0[2], tz)
            for m in NIEZALADOWANA.finditer(tekst):
                kiedy = _czas_z_linii(m[1], m[2], tz)
                wtyczka = m[3] or m[4]
                if kiedy is not None and kiedy >= prog and (imie, wtyczka) not in braki:
                    braki.append((imie, wtyczka))
        if niepelny or ((ma_kopie or obciety_caly) and (najstarszy is None or najstarszy > prog)):
            niepelne.append(imie)
    return braki, niepelne


def niezaladowane(u: Uklad, start: float) -> list[tuple[str, str]]:
    """(profil, wtyczka), których ładowanie nie powiodło się w `logs/errors.log(.1)` hosta i aktywnych profili
    od `start` (epoka)."""
    return skanuj_ladowanie(u, start)[0]


def sprawdzenie_ladowania(u: Uklad, *, start: float | None = ..., pid: int | None = None) -> dict:
    """Jeden wiersz doctora: błędy ładowania wtyczek Jarva od startu działającej bramy.
    Zwraca najwyżej `uwaga` (nigdy `blad`), bo `errors.log` jest wspólny z innymi wywołaniami Hermesa; log, który
    nie sięga startu bramy (obrót pliku) albo nie daje się odczytać, daje `uwaga`, nie `ok`."""
    if start is ...:
        info = dzialajaca_brama(u)
        if info is None:
            return {"nazwa": LADOWANIE, "stan": "ok", "opis": "brama nie działa, sprawdzę po jej starcie", "rada": ""}
        pid, start = info
    if start is None:
        return {"nazwa": LADOWANIE, "stan": "ok", "opis": "brama nie działa, sprawdzę po jej starcie", "rada": ""}
    braki, niepelne = skanuj_ladowanie(u, start)
    et = f" (PID {pid})" if pid is not None else ""
    if braki:
        dodatek = f"; niepełny log w: {', '.join(niepelne)}" if niepelne else ""
        return {"nazwa": LADOWANIE, "stan": "uwaga",
                "opis": f"od startu bramy{et} w logach są błędy ładowania wtyczek (mogą też pochodzić z innego "
                        f"wywołania Hermesa): " + ", ".join(f"{p}: {w}" for p, w in braki) + dodatek,
                "rada": "jarvo serwis --restart brama"}
    if niepelne:
        return {"nazwa": LADOWANIE, "stan": "uwaga",
                "opis": f"brak pełnego dowodu ładowania wtyczek bramy{et} (errors.log nie sięga startu bramy w: "
                        f"{', '.join(niepelne)})",
                "rada": ""}
    return {"nazwa": LADOWANIE, "stan": "ok", "opis": f"w logach od startu bramy{et} brak błędów ładowania wtyczek",
            "rada": ""}


def profile(u: Uklad, uruchom: Callable | None = None) -> list[dict] | str:
    """Stan wtyczki w hoście i każdym profilu (lista) albo opis, czemu nie dało się sprawdzić (napis)."""
    python = _python_hermesa(u)
    if python is None:
        return "brak środowiska Hermesa"
    try:
        r = (uruchom or instalator._uruchom)([python, "-I", "-X", "utf8", "-c", SKRYPT, str(u.dane), NAZWA])
        wynik = json.loads((r.stdout or "").strip() or "null")
    except (OSError, subprocess.SubprocessError, ValueError) as e:
        return f"Python Hermesa: {type(e).__name__}"
    return wynik if isinstance(wynik, list) else "Python Hermesa nie odpowiedział"


def sprawdzenie(u: Uklad, *, uruchom: Callable | None = None, flota_agenci: list[str] | None = None,
                start: float | None = ...) -> dict:
    """Instalacja i konfiguracja wtyczki. To nie jest potwierdzenie załadowania w procesie bramy."""
    if not (u.dane / "config.yaml").is_file():
        return _wynik("uwaga", "nie sprawdzone (brak <dane>/config.yaml: Jarvo nie jest zainstalowane)")
    stan = profile(u, uruchom)
    if isinstance(stan, str):
        return _wynik("uwaga", f"nie sprawdzone ({stan})", "Uruchom instalację ponownie.")
    oczekiwane = flota.agenci_buildu(u) if flota_agenci is None else flota_agenci
    if flota_agenci is None and not oczekiwane:
        return _wynik("uwaga", "nie można ustalić listy profili floty z BUILD.json", "Sprawdź instalację floty.")
    floty = set(oczekiwane) | {"host"}
    brakujace = floty - {p.get("profil") for p in stan if isinstance(p, dict)} - {lekki_profil.PROFIL}
    if brakujace:
        return _wynik("blad", "brak profilu lub konfiguracji: " + ", ".join(sorted(brakujace)),
                      "Sprawdź instalację profili i ich config.yaml.")
    start = start_bramy(u) if start is ... else start
    bez_floty, bez_innych, po_starcie = [], [], []
    for p in stan:
        if not isinstance(p, dict):
            continue
        imie = str(p.get("profil"))
        if imie == lekki_profil.PROFIL:          # profil pomocniczy trybu lekkiego: zero narzędzi, nic nie zapisze
            continue
        if not (p.get("wlaczona") and p.get("jest")):
            (bez_floty if imie in floty else bez_innych).append(imie)
        elif start is not None and isinstance(p.get("wtyczka_od"), (int, float)) and p["wtyczka_od"] > start + 1:
            po_starcie.append(imie)
    if bez_floty:
        return _wynik("blad", f"bez {NAZWA}: {', '.join(bez_floty)} (zapisy plików i polecenia bez pytania)",
                      "Uruchom instalację ponownie: instalator dodaje wtyczkę zgód hostowi i każdemu profilowi floty.")
    if po_starcie:
        return _wynik("uwaga", f"brama nie widzi jeszcze wtyczki zgód w: {', '.join(po_starcie)} (doszła po jej starcie; "
                               "Hermes wczytuje wtyczki profilu raz)", "jarvo serwis --restart brama")
    if bez_innych:
        return _wynik("uwaga", f"profile spoza floty bez {NAZWA}: {', '.join(bez_innych)} (tam zapisy bez pytania)",
                      "Usuń taki profil albo skopiuj do niego wtyczkę z <dane>/plugins i włącz ją w jego config.yaml; "
                      "potem jarvo serwis --restart brama.")
    profili = sum(1 for p in stan if isinstance(p, dict) and p.get("profil") not in ("host", lekki_profil.PROFIL))
    return _wynik("ok", f"host i {profili} profili z {NAZWA}: pliki i konfiguracja")
