"""Aktualizacja Jarva natywnie: `jarvo update` i pomocnik aktualizacji dla panelu (docs/NATYWNIE.md: N09, c4
„jarvo update”, S09, H16, D07, N15, I30, I40 „wersje obok siebie”).

  jarvo update [--sprawdz] [--ref REF] [--json]
        1. sprawdzenie wydania: GitHub API `commits/<ref>` (Accept: application/vnd.github.sha) z refem instalacji:
           `--ref` (zapamiętany w `<stan>/aktualizacja.json` dla następnych aktualizacji), JARVO_REF, potem nowszy
           z dwóch: `.jarvo-ref` bieżącego kodu (zapisują go bootstrap i każda aktualizacja) albo zapamiętany --ref,
           inaczej gałąź `stabilna` (wersja wgrana u autorów i zielona w testach trzech systemów; `main` to gałąź
           pracy, wybiera ją `--ref main`); instalacja nowsza od stabilnej się nie cofa; ponowna instalacja z innym
           JARVO_REF wygrywa więc ze starszym --ref. Publiczne
           repo bez niczego; prywatna kopia: JARVO_TOKEN ze zmiennej albo z magazynu systemu (Menedżer poświadczeń
           Windows, pęk kluczy macOS, libsecret na Linuksie, zapasowo plik 0600 `<dane>/jarvo/konfig/github-token`;
           wpis zapisze `jarvo klucz`, N15), tylko w nagłówku do api.github.com (add_unredirected_header: po
           przekierowaniu na codeload już bez niego), nigdy na ekranie, w logu, w update.json ani w otoczeniu
           programów, które stąd startują. Ta sama wersja = koniec bez zmian (poza sprzątaniem starych wersji),
        2. kod nowej wersji do `<program>/app/<sha12>` obok starej: archiwum codeload jak w bootstrapie (prywatna kopia:
           `tarball` przez API), rozpakowane bezpiecznie (jarvo/pobieracz.rozpakuj) do `<sha12>.new`, potem zmiana
           nazwy; `.jarvo-wersja` (pełny SHA) i `.jarvo-ref`. Urwane pobieranie (także IncompleteRead) ponawiamy
           3 razy, a uszkodzone archiwum pobieramy jeszcze raz,
        3. instalator NOWEJ wersji (`python -I -u -X utf8 <nowa>/jarvo/start.py instaluj` z opcjami tej instalacji:
           --bez-path, gdy polecenie nie trafiło do PATH, --bez-autostartu, gdy autostart jest wyłączony,
           --bez-startu, gdy serwis nie działał): narzędzia i venvy po sumach, Hermes przy zmianie pinu, front,
           flota; sam przełącza current.json (poprzedni zostaje jako current.poprzedni.json) i uruchamia serwis od
           nowa przez nadzorcę. Nowy Python przy tym samym pinie Hermesa albo locku venvu też nie przebudowuje
           niczego w miejscu: checkout i venvy tej wersji powstają obok (jarvo/hermes.katalog_dla, venvy.katalog_dla),
           bo z gotowych działa jeszcze serwis poprzedniej wersji, a powrót przy błędzie ich potrzebuje,
        4. `jarvo doctor --json` nowej wersji wobec przebiegu sprzed aktualizacji: błąd w sprawdzeniu, które przed nią
           przechodziło, to regresja, ale dopiero gdy trwa po rozgrzewce (do 120 s, co 10 s: instalator czeka na
           panel, a API bramy wstaje chwilę później; sprawdzone na Windows 11),
        5. przy błędzie instalatora albo regresji: powrót do current.poprzedni.json instalatorem POPRZEDNIEJ wersji
           (z jej katalogu, te same opcje: przywraca też narzędzia, programy floty, polecenie jarvo, autostart
           i serwis); gdy i on zawiedzie, sam current.json sprzed aktualizacji i start serwisu; po powrocie stałe
           ścieżki `<program>/app/current` i `<program>/venvs/narzedzia` znowu wskazują poprzednią wersję
           (srodowisko.uzgodnij_stale, także gdy jej instalator ich nie zna),
        6. po udanej: stare wersje (kod, checkouty Hermesa, front panelu w `<program>/web-dist`, venvy, narzędzia:
           wszystko, czego ścieżek nie ma w current.json ani w narzedzia.json, resztki `.new`, `.stary-*`, `.usun-*`,
           stare archiwa w `<cache>/pobrane`) znikają, gdy żaden proces z nich nie korzysta (program albo wiersz
           polecenia, jarvo/odinstalowanie.uzywaja: to jedyna ochrona, bo na Windows katalog z działającym python.exe
           i załadowanym .dll przechodzi zmianę nazwy; proces ze stałą ścieżką w wierszu polecenia chroni każdą wersję
           za nią, bo nie wiadomo, którą wskazywała przy jego starcie; samych stałych ścieżek sprzątanie nie rusza).
           Kod (`app`) i venv zostają też wtedy, gdy ich ścieżkę ma wpisaną plik poza buildem (odwolania: konfig
           Jarva *.json i *.yaml, pamięć profili, ~/.local/bin, jednostki systemd użytkownika, crontab, LaunchAgents
           na macOS, Autostart i Harmonogram zadań na Windows; nigdy *.env ani pliki o nazwach sekretów): log podaje
           plik i linię i radzi stałą ścieżkę (20.11: sesje.json Kernela z usuniętym venvem, pobieranie linków padało
           całą noc).
           Katalog najpierw dostaje nazwę `<nazwa>.usun-<czas>` (niepełny
           nie wygląda jak gotowa wersja; nie przejdzie jej tylko plik otwarty bez FILE_SHARE_DELETE albo katalog
           bieżący procesu). Na Windows proces w tej samej sesji, którego ścieżki ani wiersza polecenia nie da się
           odczytać (np. `jarvo chat` uruchomiony jako administrator), a ma nazwę programu z wersji Jarva (python.exe,
           node.exe…), wstrzymuje całe sprzątanie. Zajęte zostają do następnej aktualizacji (np. pracownicy kanbana
           kończą kartę na starej wersji, H07).
        Jedna aktualizacja naraz (`<stan>/aktualizacja.lock`), dziennik `<logi>/aktualizacja.log` (ekran to jego kopia:
        zniknięty czytelnik wyjścia, np. przerwany potok, nie przerywa przebiegu), stan bez sekretów w
        `<stan>/aktualizacja.json`: wynik przebiegu zawsze w komplecie (wynik, kiedy, opis, wersja, poprzednia, cel),
        a sprawdzenie, które widzi najnowszą wersję, zastępuje nieaktualny wynik wynikiem „aktualne”. Każdy błąd, także
        nieprzewidziany (np. uszkodzone archiwum), kończy się komunikatem po polsku, powrotem do poprzedniej wersji
        (gdy coś się przełączyło) i stanem „failed” dla panelu. Karta kanbana w toku: odmowa z opisem także w
        update.json (`error`). Kod 0: aktualne, zaktualizowane albo (--sprawdz) sprawdzone; 1: błąd albo wycofanie.
        Limity: JARVO_UPDATE_TIMEOUT (instalator, domyślnie 3600 s), JARVO_UPDATE_ROZGRZEWKA (120 s).

  jarvo update --pomocnik [--raz]
        pomocnik aktualizacji (S09): usługa `aktualizacje` nadzorcy (jarvo/nadzorca.uslugi_jarva, docs/NATYWNIE.md c2)
        dla przycisku w panelu; kontrakt plików z panelem bez zmian (hq/plugin/plugin_api.py). Co 3 s prośba
        `<dane>/jarvo/state/update-request` („check” albo „update”; „Zaktualizuj, gdy skończą” to ta sama prośba,
        którą obserwator panelu zapisuje po 30 s bez pracy), co JARVO_UPDATE_CHECK s (domyślnie 3600: limit API bez
        klucza to 60 zapytań na godzinę) sprawdzenie, co 60 s puls. Pierwsze sprawdzenie od razu, chyba że ostatnie
        udane dla tej wersji było niedawno (restart serwisu nie pyta GitHuba za każdym razem). Stan dla panelu:
        `<dane>/jarvo/state/update.json` (state idle|updating|done|failed, behind, commits, branch, current, latest,
        checked_at, beat, started_at, finished_at, log, error; „failed” zostaje tylko przy wersji starszej niż na
        GitHubie, każde sprawdzenie najnowszej zamienia go na „idle”). „update” uruchamia `jarvo update` jako osobny,
        odłączony proces (w jednostce systemd --user Jarva przez `systemd-run --user --scope`, bo KillMode=mixed
        zabiłby go razem z nadzorcą): instalator nowej wersji zatrzymuje nadzorcę razem z pomocnikiem, a wyjście tego
        procesu idzie do `<logi>/aktualizacja-panel.log`. Stan „updating”, którego żaden `jarvo update` nie trzyma
        (blokada wolna od CZAS_STARTU s: proces zabity albo nie wystartował), pomocnik zamienia na „failed”. Błąd
        jednego obiegu (np. sieci) nie kończy pętli; SIGTERM i Ctrl+Break od nadzorcy kończą ją kodem 0.

Zmienna tylko dla prób: JARVO_FAKE_KOD = katalog z kodem Jarva udający wersję z GitHuba (wersja z jego
`.jarvo-wersja` albo HEAD gita; bez sieci). Testy podmieniają też adresy API i KOD (serwer na 127.0.0.1).
"""
from __future__ import annotations

import contextlib
import gzip
import http.client
import json
import os
import re
import shutil
import signal
import stat
import subprocess
import sys
import tarfile
import threading
import time
import traceback
import urllib.error
import urllib.parse
import urllib.request
import zlib
from pathlib import Path
from typing import Callable

from . import (agenci, angielski, flota, instalator, manifest, pobieracz, proces, przenosne, przy_uzyciu, sciezki,
               sprzatanie_kart, srodowisko, venvy, zmiany_hosta)
from .instalator import Otoczenie
from .odinstalowanie import (MAGAZYN_KLUCZA, Proces, Zaplecze, env_podprocesu, rozmiar, uklad_instalacji, usun_drzewo,
                             uzywaja, zawiera_sciezke)
from .sciezki import LINUX, MACOS, WINDOWS, Uklad

REPO_GH = "jarojarojaro-jaro/JARVO"           # jak $JarvoRepo w jarvo/bootstrap/install.ps1 i REPO_GH w install.sh
API = "https://api.github.com"
KOD = "https://codeload.github.com"
# Gałąź `stabilna`: ostatnia wersja wgrana u autorów i zielona w testach na Windows, macOS i Linuksie (przesuwa ją
# automat po wyniku GitHub Actions). `main` to gałąź pracy: 9.12 trafił na nią na 2 minuty niedokończony commit.
REF_DOMYSLNY = "stabilna"
REF_PRACY = "main"
PLIK_WERSJI = ".jarvo-wersja"                 # w katalogu kodu: pełny SHA (bootstrap i update)
PLIK_REFU = ".jarvo-ref"                      # w katalogu kodu: ref, z którego kod pobrano
STAN = "aktualizacja.json"                    # <stan>: ref, ostatnie sprawdzenie i wynik, bez sekretów
ZAMEK = "aktualizacja.lock"
LOG = "aktualizacja.log"
LOG_PANELU = "aktualizacja-panel.log"         # wyjście `jarvo update` uruchomionego przez pomocnika
STAN_PANELU = Path("state") / "update.json"   # w <dane>/jarvo (hq/plugin/plugin_api.py UPDATE_FILE)
PROSBA_PANELU = Path("state") / "update-request"
MAGAZYN = MAGAZYN_KLUCZA                      # nazwa klucza GitHuba w magazynie systemu (N15): jarvo-github
PLIK_KLUCZA = Path("konfig") / "github-token"  # w <dane>/jarvo: zapas na Linuksie bez libsecret (plik 0600)
CZAS_INSTALATORA = 3600.0                     # s; JARVO_UPDATE_TIMEOUT
CZAS_DOCTORA = 600.0
CZAS_ROZGRZEWKI = 120.0                       # s, przez które regresja doctora może być rozgrzewką usług
CO_ILE_ROZGRZEWKA = 10.0
CO_ILE_SPRAWDZAC = 3600                       # s; JARVO_UPDATE_CHECK
CO_ILE_PULS = 60.0
CO_ILE_PROSBA = 3.0
CO_ILE_STAN = 15.0                            # s między zapisami update.json w trakcie aktualizacji
CZAS_STARTU = 120.0                           # s na wzięcie blokady przez `jarvo update` z panelu (wolny dysk, antywirus)
PROBY_ARCHIWUM = 2                            # pobranie i rozpakowanie kodu: uszkodzone archiwum = jeszcze raz
# programy z wersji Jarva (narzędzia, venvy, Hermes): proces o takiej nazwie bez widocznej ścieżki wstrzymuje sprzątanie
PROGRAMY_JARVA = frozenset({"python.exe", "pythonw.exe", "hermes.exe", "node.exe", "uv.exe", "uvx.exe", "git.exe",
                            "bash.exe", "sh.exe"})
OGON = 40                                     # wierszy logu w update.json
ZMIANY_NAJWYZEJ = 50                          # tyle commitów pytamy o listę zmian (behind > 50 = „50+”)
FAKE = "JARVO_FAKE_KOD"
_SHA = re.compile(r"[0-9a-f]{40}")
_REF = re.compile(r"[A-Za-z0-9][A-Za-z0-9._/+-]{0,199}")
_POMIN_KOPII = shutil.ignore_patterns(".git", "__pycache__", "*.pyc", ".pytest_cache", "node_modules")
_RESZTKI = re.compile(r"\.(?:new|stary-\d+|usun-\d+)$")
_CHECKOUT_HERMESA = re.compile(r"[0-9a-f]{12}(?:\.(?:new|stary-\d+|usun-\d+))?")


class BladAktualizacji(RuntimeError):
    """Aktualizacja się nie udała (komunikat po polsku z radą, bez sekretów)."""


# ---------------------------------------------------------------- wersja, ref, stan

def wersja_kodu(app: Path | str | None) -> str | None:
    """Pełny SHA kodu: `.jarvo-wersja` (bootstrap, update) albo HEAD gita (kopia repo); None, gdy nie wiadomo."""
    if not app:
        return None
    try:
        sha = (Path(app) / PLIK_WERSJI).read_text(encoding="utf-8").split()[0].lower()
    except (OSError, IndexError):
        sha = (instalator.head_gita(Path(app)) or "").lower()
    return sha if _SHA.fullmatch(sha) else None


def ref_kodu(app: Path | str | None) -> str | None:
    try:
        ref = (Path(app) / PLIK_REFU).read_text(encoding="utf-8").strip() if app else ""
    except OSError:
        return None
    return ref if _REF.fullmatch(ref) and ".." not in ref else None


def stan(u: Uklad) -> dict:
    """`<stan>/aktualizacja.json`."""
    return srodowisko.wczytaj_json(u.stan / STAN)


def zapisz_stan(u: Uklad, **pola) -> None:
    dane = {**stan(u), **pola}
    with contextlib.suppress(OSError):
        przenosne.zapisz_atomowo(u.stan / STAN, json.dumps(dane, ensure_ascii=False, indent=2, sort_keys=True) + "\n")


def _dobry_ref(ref: str) -> bool:
    return bool(_REF.fullmatch(ref)) and ".." not in ref


def ustal_ref(u: Uklad, env: dict, jawny: str | None = None) -> str:
    """Ref aktualizacji: --ref, JARVO_REF, potem nowszy z dwóch zapisów: `.jarvo-ref` bieżącego kodu (bootstrap
    i każda aktualizacja; czas zapisu pliku) albo --ref zapamiętany przez zapamietaj_ref (`ref_jawny`, `ref_kiedy`
    w `<stan>/aktualizacja.json`), inaczej gałąź stabilna (`main` zapisany w kodzie przez bootstrap liczy się jak
    brak wyboru; gałąź pracy wybiera `--ref main`). Ref, który tylko przyszedł z kodu albo z domyślnego, nie jest
    zapamiętywany, więc ponowna instalacja bootstrapem z innym JARVO_REF go zmienia. Zły zapis (spacje, „..”) to błąd
    tylko dla jawnego; zapisany pomijamy."""
    for kandydat, zrodlo in ((jawny, "--ref"), (env.get("JARVO_REF"), "JARVO_REF")):
        if kandydat:
            kandydat = kandydat.strip()
            if not _dobry_ref(kandydat):
                raise BladAktualizacji(f"{zrodlo}={kandydat!r}: to nie nazwa gałęzi, tagu ani SHA.")
            return kandydat
    app = srodowisko.biezace(u).get("app")
    z_kodu = ref_kodu(app)
    if z_kodu == REF_PRACY:              # `main` z bootstrapu sprzed gałęzi stabilnej: dawny domyślny, nie wybór
        z_kodu = None
    s = stan(u)
    zapamietany = str(s.get("ref_jawny") or "").strip()
    if not _dobry_ref(zapamietany):
        return z_kodu or REF_DOMYSLNY
    if not z_kodu:
        return zapamietany
    try:
        kiedy_kodu = (Path(str(app)) / PLIK_REFU).stat().st_mtime
        kiedy_jawnego = float(s.get("ref_kiedy") or 0)
    except (OSError, TypeError, ValueError):
        return z_kodu
    return zapamietany if kiedy_jawnego > kiedy_kodu else z_kodu


def zapamietaj_ref(u: Uklad, ref: str) -> None:
    """`jarvo update --ref REF`: REF zostaje refem instalacji także wtedy, gdy wersja się nie zmieniła (wtedy kod nie
    dostaje nowego `.jarvo-ref`) albo aktualizacja wróciła do poprzedniej wersji."""
    zapisz_stan(u, ref_jawny=ref, ref_kiedy=time.time())


# ---------------------------------------------------------------- klucz do prywatnej kopii (N15)

def _klucz_dobry(k: str | None) -> str | None:
    k = (k or "").strip()
    return k if 8 <= len(k) <= 512 and k.isascii() and k.isprintable() and " " not in k else None


def _magazyn_windows() -> str | None:
    """Menedżer poświadczeń Windows: poświadczenie ogólne `jarvo-github` (CredReadW), hasło jako UTF-16 albo UTF-8."""
    import ctypes
    from ctypes import wintypes

    class _Cred(ctypes.Structure):           # CREDENTIALW
        _fields_ = [("Flags", wintypes.DWORD), ("Type", wintypes.DWORD), ("TargetName", wintypes.LPWSTR),
                    ("Comment", wintypes.LPWSTR), ("LastWritten", wintypes.FILETIME),
                    ("CredentialBlobSize", wintypes.DWORD), ("CredentialBlob", ctypes.c_void_p),
                    ("Persist", wintypes.DWORD), ("AttributeCount", wintypes.DWORD),
                    ("Attributes", ctypes.c_void_p), ("TargetAlias", wintypes.LPWSTR),
                    ("UserName", wintypes.LPWSTR)]
    adv = ctypes.WinDLL("advapi32", use_last_error=True)
    adv.CredReadW.argtypes = [wintypes.LPCWSTR, wintypes.DWORD, wintypes.DWORD,
                              ctypes.POINTER(ctypes.POINTER(_Cred))]
    adv.CredReadW.restype = wintypes.BOOL
    adv.CredFree.argtypes = [ctypes.c_void_p]
    wsk = ctypes.POINTER(_Cred)()
    if not adv.CredReadW(MAGAZYN, 1, 0, ctypes.byref(wsk)):           # CRED_TYPE_GENERIC
        return None
    try:
        c = wsk.contents
        dane = ctypes.string_at(c.CredentialBlob, c.CredentialBlobSize) if c.CredentialBlob else b""
    finally:
        adv.CredFree(wsk)
    if len(dane) % 2 == 0 and b"\x00" in dane:
        with contextlib.suppress(UnicodeDecodeError):
            return dane.decode("utf-16-le")
    return dane.decode("utf-8", "replace")


def _magazyn_polecenie(argv: list[str]) -> str | None:
    """Klucz z programu systemu (security na macOS, secret-tool na Linuksie): samo wyjście, bez logowania."""
    if not os.path.isabs(argv[0]) or not os.path.exists(argv[0]):
        return None
    try:
        r = subprocess.run(argv, stdin=subprocess.DEVNULL, capture_output=True, timeout=20)
    except (OSError, subprocess.SubprocessError):
        return None
    return r.stdout.decode("utf-8", "replace").strip() if r.returncode == 0 else None


def czytaj_magazyn(u: Uklad) -> str | None:
    """Klucz GitHuba z magazynu systemu (N15) albo None. Tylko odczyt; zapisze go `jarvo klucz`."""
    try:
        if WINDOWS:
            return _klucz_dobry(_magazyn_windows())
        if MACOS:
            return _klucz_dobry(_magazyn_polecenie(["/usr/bin/security", "find-generic-password", "-s", MAGAZYN,
                                                    "-w"]))
        narzedzie = shutil.which("secret-tool", path="/usr/bin:/bin:/usr/local/bin")
        if narzedzie:
            k = _klucz_dobry(_magazyn_polecenie([narzedzie, "lookup", "service", MAGAZYN]))
            if k:
                return k
        plik = u.jarvo_dane / PLIK_KLUCZA
        if plik.is_file() and (WINDOWS or plik.stat().st_mode & 0o077 == 0):    # tylko plik 0600 właściciela
            return _klucz_dobry(plik.read_text(encoding="utf-8").splitlines()[0] if plik.stat().st_size else "")
    except (OSError, ValueError, IndexError):
        return None
    return None


def klucz_github(u: Uklad, env: dict, magazyn: Callable[[Uklad], str | None] = czytaj_magazyn) -> str | None:
    """JARVO_TOKEN ze zmiennej albo z magazynu systemu; publiczne repo działa bez niego. Próba z JARVO_FAKE_KOD nie
    łączy się z GitHubem, więc magazynu nie czyta."""
    if env.get(FAKE):
        return None
    return _klucz_dobry(env.get("JARVO_TOKEN")) or magazyn(u)


# ---------------------------------------------------------------- GitHub

def _bez_klucza(tekst: str, klucz: str | None) -> str:
    return tekst.replace(klucz, "<ukryty>") if klucz else tekst


def _otworz(url: str, *, klucz: str | None = None, accept: str = "application/vnd.github+json",
            czas: float = 30.0):
    """Odpowiedź HTTP (do użycia w `with`). Tylko https (pętla zwrotna: testy). Klucz tylko w nagłówku do API, jako
    nieprzenoszony przy przekierowaniu (codeload dostaje tymczasowy adres bez nagłówka Authorization)."""
    if not url.startswith(("https://", "http://127.0.0.1:")):
        raise BladAktualizacji(f"tylko adresy https (dostałem {url[:40]}…)")
    zadanie = urllib.request.Request(url, headers={"User-Agent": "jarvo-aktualizacja", "Accept": accept})
    if url.startswith(API + "/"):
        zadanie.add_header("X-GitHub-Api-Version", "2022-11-28")
        if klucz:
            zadanie.add_unredirected_header("Authorization", f"Bearer {klucz}")
    return urllib.request.urlopen(zadanie, timeout=czas)


def _blad_http(e: Exception, co: str, klucz: str | None) -> BladAktualizacji:
    if isinstance(e, urllib.error.HTTPError):
        limit = e.headers.get("X-RateLimit-Remaining") if e.headers else None
        if e.code in (403, 429) and limit == "0":
            return BladAktualizacji(f"{co}: GitHub odmówił, bo skończył się limit zapytań (bez klucza 60 na godzinę "
                                    "z jednego adresu). Spróbuj za godzinę.")
        if e.code == 401:
            return BladAktualizacji(f"{co}: GitHub odrzucił klucz (JARVO_TOKEN albo magazyn systemu: wygasł albo "
                                    "nie ma prawa Contents: read).")
        if e.code == 404:
            return BladAktualizacji(f"{co}: GitHub nie zna tej wersji (HTTP 404). Zły ref albo prywatna kopia repo "
                                    "bez klucza: ustaw JARVO_TOKEN.")
        return BladAktualizacji(f"{co}: HTTP {e.code} od GitHuba.")
    if isinstance(e, http.client.HTTPException):          # IncompleteRead, RemoteDisconnected: urwane w trakcie
        return BladAktualizacji(f"{co}: połączenie z GitHubem urwało się w trakcie ({type(e).__name__}). Spróbuj "
                                "jeszcze raz.")
    powod = getattr(e, "reason", e)
    return BladAktualizacji(_bez_klucza(f"{co}: brak połączenia z GitHubem ({powod}). Sprawdź sieć i spróbuj "
                                        "jeszcze raz.", klucz))


def zdalna_wersja(ref: str, klucz: str | None, env: dict) -> str:
    """Pełny SHA wybranego refu. Brak wersji stabilnej nie jest zgodą na instalację gałęzi pracy."""
    fake = env.get(FAKE)
    if fake:
        sha = wersja_kodu(Path(fake))
        if not sha or not (Path(fake) / "jarvo" / "start.py").is_file():
            raise BladAktualizacji(f"{FAKE}={fake}: to nie katalog kodu Jarva z wersją (.jarvo-wersja albo git).")
        return sha
    if _SHA.fullmatch(ref.lower()):
        return ref.lower()
    adres = f"{API}/repos/{REPO_GH}/commits/{urllib.parse.quote(ref, safe='/')}"
    try:
        with _otworz(adres, klucz=klucz, accept="application/vnd.github.sha") as odp:
            sha = odp.read(200).decode("ascii", "replace").strip().lower()
    except (urllib.error.URLError, OSError, ValueError, http.client.HTTPException) as e:
        if ref == REF_DOMYSLNY and isinstance(e, urllib.error.HTTPError) and e.code in (404, 422):
            raise BladAktualizacji(f"Nie można potwierdzić wersji stabilnej (HTTP {e.code}). "
                                    "Nie zmieniono kanału.") from None
        raise _blad_http(e, f"sprawdzenie wersji {ref}", klucz) from None
    if not _SHA.fullmatch(sha):
        raise BladAktualizacji(f"API GitHuba nie podało SHA dla {ref!r}.")
    return sha


def wyprzedza(obecna: str | None, cel: str, klucz: str | None, env: dict) -> bool:
    """Porównaj cel z zainstalowaną wersją. Przy różnych wersjach tylko `behind` pozwala iść do przodu."""
    if env.get(FAKE) or obecna == cel:
        return False
    if not obecna:
        raise BladAktualizacji("Nieznana wersja instalacji.")
    try:
        with _otworz(f"{API}/repos/{REPO_GH}/compare/{cel}...{obecna}", klucz=klucz) as odp:
            dane = json.loads(odp.read(8 << 20))
    except (urllib.error.URLError, OSError, ValueError, http.client.HTTPException) as e:
        opis = (f"Porównanie niedostępne (HTTP {e.code})."
                if isinstance(e, urllib.error.HTTPError) and e.code in (404, 422)
                else str(_blad_http(e, "porównanie wersji", klucz)))
        raise BladAktualizacji(f"Nie można porównać wersji. {opis}") from None
    status = dane.get("status") if isinstance(dane, dict) else None
    if status not in ("ahead", "behind"):
        raise BladAktualizacji("Nie potwierdzono kolejności wersji.")
    return status == "ahead"


def _sprawdz_cel(ref: str, obecna: str | None, skrot: str, klucz: str | None, env: dict) -> tuple[str, bool, bool]:
    zdalna = zdalna_wersja(ref, klucz, env)
    ta_sama = zdalna == obecna or (obecna is None and skrot == zdalna[:12])
    nowsza = not ta_sama and ref == REF_DOMYSLNY and wyprzedza(obecna, zdalna, klucz, env)
    return zdalna, ta_sama or nowsza, nowsza


def nowe_zmiany(baza: str | None, cel: str, klucz: str | None, env: dict) -> tuple[int, list[dict], bool]:
    """(ile commitów brakuje, do 20 najnowszych {"sha", "subject"}, czy liczba jest pełna) między `baza` a `cel`.
    Bez bazy albo przy błędzie: (1, [], False)."""
    if env.get(FAKE):
        return 1, [{"sha": cel[:7], "subject": f"wersja z {FAKE}"}], True
    if not baza:
        return 1, [], False
    adres = f"{API}/repos/{REPO_GH}/commits?sha={cel}&per_page={ZMIANY_NAJWYZEJ}"
    try:
        with _otworz(adres, klucz=klucz) as odp:
            lista = json.loads(odp.read(8 << 20).decode("utf-8"))
    except (urllib.error.URLError, OSError, ValueError, http.client.HTTPException):
        return 1, [], False
    zmiany = []
    for c in lista if isinstance(lista, list) else []:
        sha = str((c or {}).get("sha") or "")
        if sha == baza:
            return len(zmiany), zmiany[:20], True
        temat = str(((c or {}).get("commit") or {}).get("message") or "").split("\n", 1)[0][:200]
        zmiany.append({"sha": sha[:7], "subject": temat})
    return max(len(zmiany), 1), zmiany[:20], False


_ZLE_ARCHIWUM = (tarfile.TarError, EOFError, zlib.error, gzip.BadGzipFile)


def pobierz_kod(u: Uklad, sha: str, ref: str, klucz: str | None, env: dict, log: Callable[[str], None]) -> Path:
    """Kod wersji `sha` w `<program>/app/<sha12>` (gotowy zostaje). Archiwum commitu z codeload (prywatna kopia:
    `tarball` przez API z kluczem) albo kopia katalogu JARVO_FAKE_KOD; najpierw do `<sha12>.new`. Uszkodzone
    archiwum (urwany gzip, zły tar) pobieramy jeszcze raz, potem BladAktualizacji po polsku."""
    cel = u.program / "app" / sha[:12]
    if (cel / "jarvo" / "start.py").is_file() and wersja_kodu(cel) == sha:
        log(f"kod {sha[:12]}: już jest ({cel})")
        return cel
    nowy = cel.with_name(cel.name + ".new")
    if os.path.lexists(nowy):
        usun_drzewo(nowy)
    fake = env.get(FAKE)
    try:
        if fake:
            log(f"kod {sha[:12]}: kopia z {fake} ({FAKE}, tylko próby)")
            shutil.copytree(fake, nowy, ignore=_POMIN_KOPII, symlinks=not WINDOWS)
        else:
            adres = (f"{API}/repos/{REPO_GH}/tarball/{sha}" if klucz else f"{KOD}/{REPO_GH}/tar.gz/{sha}")
            archiwum = u.cache / "pobrane" / f"jarvo-{sha}.tar.gz"
            for proba in range(1, PROBY_ARCHIWUM + 1):
                log(f"pobieram kod {sha[:12]} ({adres})")
                _pobierz_plik(adres, archiwum, klucz, log)
                try:
                    pobieracz.rozpakuj(archiwum, nowy, "tar.gz", 1)
                    break
                except _ZLE_ARCHIWUM as e:
                    usun_drzewo(nowy)
                    opis = f"{type(e).__name__}: {str(e)[:160]}"
                    if proba == PROBY_ARCHIWUM:
                        raise BladAktualizacji(f"archiwum kodu wersji {sha[:12]} jest uszkodzone ({opis}) także po "
                                               "ponownym pobraniu. Spróbuj później jeszcze raz (jarvo update).") \
                            from None
                    log(f"    archiwum uszkodzone ({opis}): pobieram jeszcze raz")
                finally:
                    archiwum.unlink(missing_ok=True)
        if not (nowy / "jarvo" / "start.py").is_file():
            raise BladAktualizacji(f"w kodzie wersji {sha[:12]} nie ma jarvo/start.py (zły ref?).")
        (nowy / PLIK_WERSJI).write_text(sha + "\n", encoding="utf-8")
        (nowy / PLIK_REFU).write_text(ref + "\n", encoding="utf-8")
        if os.path.lexists(cel):
            usun_drzewo(cel)                      # niepełny katalog po przerwanej próbie
        os.replace(nowy, cel)
    except BaseException:
        with contextlib.suppress(OSError):
            usun_drzewo(nowy)
        raise
    return cel


def _pobierz_plik(adres: str, cel: Path, klucz: str | None, log: Callable[[str], None]) -> None:
    """Archiwum kodu strumieniem do pliku (bez sumy, jak w bootstrapie: HTTPS i SHA z API wystarczą), 3 próby: także
    po urwanym strumieniu (http.client.IncompleteRead, gdy codeload zamknie połączenie przed końcem chunked)."""
    cel.parent.mkdir(parents=True, exist_ok=True)
    czesc = cel.with_name(cel.name + ".czesc")
    ostatni: Exception | None = None
    for proba in range(3):
        try:
            # API `tarball` przyjmuje tylko typy GitHuba (octet-stream = HTTP 415) i przekierowuje na codeload
            accept = "application/vnd.github+json" if adres.startswith(API + "/") else "application/octet-stream"
            with _otworz(adres, klucz=klucz, accept=accept, czas=60) as odp, \
                    open(czesc, "wb") as f:
                razem, nastepny = 0, 10 << 20
                for kawalek in iter(lambda: odp.read(1 << 16), b""):
                    f.write(kawalek)
                    razem += len(kawalek)
                    if razem >= nastepny:
                        log(f"    {razem / 1e6:.0f} MB")
                        nastepny += 10 << 20
            os.replace(czesc, cel)
            return
        except urllib.error.HTTPError as e:
            ostatni = e
            if e.code in (401, 403, 404):
                break
        except (urllib.error.URLError, OSError, TimeoutError, http.client.HTTPException) as e:
            ostatni = e
            log(f"    pobieranie przerwane ({type(e).__name__}), próba {proba + 2} z 3" if proba < 2 else
                f"    pobieranie przerwane ({type(e).__name__})")
        time.sleep(min(2 ** proba, 10))
    czesc.unlink(missing_ok=True)
    raise _blad_http(ostatni or OSError("?"), "pobranie kodu Jarva", klucz)


# ---------------------------------------------------------------- stan dla panelu (kontrakt z HQ)

def plik_panelu(u: Uklad) -> Path:
    return u.jarvo_dane / STAN_PANELU


def stan_panelu(u: Uklad) -> dict:
    return srodowisko.wczytaj_json(plik_panelu(u))


def zapisz_panel(u: Uklad, **pola) -> None:
    """`<dane>/jarvo/state/update.json` dla panelu (pola jak w scripts/updater.py, czasy jako sekundy epoki)."""
    if not u.jarvo_dane.is_dir():
        return
    if "error" in pola:
        pola["error_en"] = angielski.opis(pola["error"], "aktualizacja") if pola["error"] else None
    with contextlib.suppress(OSError), przenosne.Zamek(plik_panelu(u).with_suffix(".lock")):
        # odczyt i zapis razem: pomocnik (sprawdzanie wersji) i `jarvo update` to osobne procesy
        dane = {**stan_panelu(u), **pola, "mode": "natywny", "auto": False}
        przenosne.zapisz_atomowo(plik_panelu(u), json.dumps(dane, ensure_ascii=False) + "\n")


def _stan_po_sprawdzeniu(u: Uklad, aktualne: bool = False) -> str:
    """„done” zostaje do następnej aktualizacji (panel pokazuje „Odśwież”), „failed” tylko przy wersji starszej niż
    na GitHubie: gdy działa już najnowsza, porażka nikogo nie dotyczy (20.11: udana aktualizacja z CLI po przerwanej
    zostawiła w panelu „Aktualizacja nieudana” i „Spróbuj ponownie”). Reszta to „idle”."""
    s = stan_panelu(u).get("state")
    return s if s == "done" or (s == "failed" and not aktualne) else "idle"


def uzgodnij_wynik(u: Uklad, obecna: str, ref: str) -> None:
    """Sprawdzenie pokazało, że działa najnowsza wersja refu: wynik w aktualizacja.json, który mówi o innej wersji
    albo o porażce, już jej nie opisuje (przełączył ją instalator, bootstrap albo przebieg przerwany po przełączeniu),
    więc zastępuje go komplet „aktualne”. Pola z wcześniejszych przebiegów nie zostają."""
    s = stan(u)
    if s.get("wynik") in ("zaktualizowano", "aktualne") and s.get("wersja") == obecna:
        return
    zapisz_stan(u, wynik="aktualne", kiedy=time.strftime("%Y-%m-%dT%H:%M:%S"), wersja=obecna,
                poprzednia=s.get("wersja"), cel=None, opis=f"Działa wersja {obecna}, najnowsza na {ref}.")


# ---------------------------------------------------------------- sprzątanie starych wersji

def _katalogi_w(katalog: Path) -> list[Path]:
    """Podkatalogi bez dowiązań i junction (stałe ścieżki `app/current`, `venvs/narzedzia` nie są wersjami)."""
    try:
        return sorted(Path(e.path) for e in os.scandir(katalog)
                      if e.is_dir(follow_symlinks=False) and not przenosne.jest_dowiazaniem(Path(e.path)))
    except OSError:
        return []


def _przez_stala(link: Path, lista: list[Proces], pomin: set[int]) -> list[Proces]:
    """Procesy, które mają stałą ścieżkę `link` (dosłownie, bez rozwijania dowiązania: odinstalowanie.uzywaja
    rozwinęłoby ją do bieżącej wersji) w programie albo wierszu polecenia, z separatorem, cudzysłowem, spacją albo
    końcem za nią."""
    postaci = {os.path.abspath(link), os.path.join(os.path.realpath(link.parent), link.name)}
    if WINDOWS:
        postaci |= {x.replace("\\", "/") for x in postaci}
    if WINDOWS or MACOS:
        postaci = {x.casefold() for x in postaci}

    def jest(tekst: str) -> bool:
        t = tekst.casefold() if WINDOWS or MACOS else tekst
        for x in postaci:
            i = t.find(x)
            while i >= 0:
                if i + len(x) == len(t) or t[i + len(x)] in "\\/\"' \t":
                    return True
                i = t.find(x, i + 1)
        return False
    return [p for p in lista if p.pid not in pomin and (jest(p.program or "") or jest(p.polecenie or ""))]


def _sciezki_w(dane) -> set[str]:
    """Wszystkie ścieżki bezwzględne z wartości (słowniki i listy w głąb), znormalizowane do porównań."""
    wynik: set[str] = set()
    if isinstance(dane, dict):
        for v in dane.values():
            wynik |= _sciezki_w(v)
    elif isinstance(dane, list):
        for v in dane:
            wynik |= _sciezki_w(v)
    elif isinstance(dane, str) and dane.strip() and os.path.isabs(dane):
        wynik.add(os.path.normcase(os.path.abspath(dane)))
    return wynik


def do_sprzatniecia(u: Uklad) -> list[Path]:
    """Katalogi wersji, których nie używa bieżąca instalacja: kod, checkout Hermesa i front panelu spoza current.json
    (każda ścieżka z niego: app, hermes, web_dist), venvy i wersje narzędzi spoza narzedzia.json (katalog, bin,
    python, program) i spoza usługi modelu lokalnego (`<stan>/llama-server.json`, jarvo/lokalny_instalator.py),
    narzędzia npm floty poza bieżącym i poprzednim lockiem (stare_node_floty) oraz resztki (`.new`, `.stary-*`,
    `.usun-*`). Z `<program>/hermes` tylko checkouty `<commit[:12]>` i resztki po nich: obok leży `installs` menedżera
    Hermesa z działającym środowiskiem Pythona."""
    zostaja = _sciezki_w(srodowisko.biezace(u))
    for wpis in srodowisko.narzedzia(u).values():
        if isinstance(wpis, dict):
            zostaja |= _sciezki_w(wpis)
    zostaja |= _sciezki_w(srodowisko.wczytaj_json(u.stan / "llama-server.json") or {})
    kandydaci: list[Path] = []
    poziomy = [u.program / "app", u.program / "hermes", u.program / "venvs", u.program / "web-dist"]
    poziomy += _katalogi_w(u.program / "narzedzia")             # <program>/narzedzia/<nazwa>/<wersja>
    for poziom in poziomy:
        kandydaci += [k for k in _katalogi_w(poziom) if not _w_uzyciu(k, zostaja)
                      and (poziom.name != "hermes" or _CHECKOUT_HERMESA.fullmatch(k.name))]
    return kandydaci + stare_node_floty(u, zostaja)


def _w_uzyciu(k: Path, zostaja: set[str]) -> bool:
    """Czy katalog `k` albo coś w nim jest wśród ścieżek bieżącej instalacji (`zostaja`, _sciezki_w)."""
    klucz = os.path.normcase(os.path.abspath(str(k)))
    return klucz in zostaja or any(z.startswith(klucz + os.sep) for z in zostaja)


def stare_node_floty(u: Uklad, zostaja: set[str]) -> list[Path]:
    """`<program>/node-floty/<skrót locka>` do usunięcia: każdy nowy lock infra/node to nowy katalog (ok. 0,5 GB),
    a dotąd żaden nie znikał (2026-11-29: 7 katalogów, 2,8 GB). Zostaje bieżący (wpis node-floty w narzedzia.json,
    `zostaja`) i poprzedni (najnowszy z pozostałych według znacznika `.jarvo-lock`), jak przy wersjach kodu: powrót do
    poprzedniej wersji Jarva ma wtedy jej narzędzia npm. Resztki (`.new`, `.usun-*`) idą zawsze; alias node_modules
    to dowiązanie, więc go tu nie ma."""
    wynik, wersje = [], []
    for k in _katalogi_w(u.program / "node-floty"):
        if _RESZTKI.search(k.name):
            wynik.append(k)
        elif re.fullmatch(r"[0-9a-f]{12}", k.name) and not _w_uzyciu(k, zostaja):
            wersje.append(k)

    def czas(k: Path) -> float:
        znacznik = k / ".jarvo-lock"
        try:
            return (znacznik if znacznik.is_file() else k).stat().st_mtime
        except OSError:
            return 0.0
    return wynik + sorted(wersje, key=czas, reverse=True)[1:]


def stare_archiwa(u: Uklad, app: Path, teraz: float | None = None) -> list[Path]:
    """Pliki w `<cache>/pobrane`, których nie zna manifest bieżącej wersji (`<16 znaków sumy>-<nazwa>`), archiwa kodu
    `jarvo-<sha>.tar.gz` i niedokończone `.czesc`, poza młodszymi niż instalator.SWIEZE_S: te może właśnie pobierać
    inny proces."""
    teraz = time.time() if teraz is None else teraz
    try:
        lock = json.loads((Path(app) / manifest.LOCK).read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return []
    sumy = set(re.findall(r'"sha256":\s*"([0-9a-f]{64})"', json.dumps(lock)))
    znane = {s[:16] for s in sumy}
    wynik = []
    katalog = u.cache / "pobrane"
    try:
        wpisy = list(os.scandir(katalog))
    except OSError:
        return []
    for e in wpisy:
        try:
            if not e.is_file(follow_symlinks=False) or teraz - e.stat().st_mtime < instalator.SWIEZE_S:
                continue
        except OSError:                           # zniknął po skanie: pobieranie właśnie nadało mu nazwę
            continue
        m = re.match(r"([0-9a-f]{16})-", e.name)
        if (m and m.group(1) not in znane) or re.fullmatch(r"jarvo-[0-9a-f]{40}\.tar\.gz", e.name) \
                or e.name.endswith(".czesc"):
            wynik.append(Path(e.path))
    return wynik


def programy_wersji(u: Uklad) -> set[str]:
    """Nazwy programów (.exe, bez wielkości liter), które dają wersje Jarva: PROGRAMY_JARVA i pliki .exe z katalogów
    `bin` i z katalogów narzędzi w narzedzia.json (stara wersja ma te same nazwy)."""
    nazwy = set(PROGRAMY_JARVA)
    for wpis in srodowisko.narzedzia(u).values():
        if not isinstance(wpis, dict):
            continue
        for k in [wpis.get("katalog"), *(wpis.get("bin") or [])]:
            if not k:
                continue
            with contextlib.suppress(OSError):
                nazwy |= {e.name.casefold() for e in os.scandir(str(k)) if e.name.casefold().endswith(".exe")}
    return nazwy


def niewidoczne(u: Uklad, lista: list[Proces], z: Zaplecze) -> list[Proces]:
    """Windows: procesy w sesji tego procesu (ten sam pulpit użytkownika, także uruchomione jako administrator),
    których ścieżki programu i wiersza polecenia nie da się odczytać (OpenProcess bez prawa), a nazwa to program
    z wersji Jarva. uzywaja() ich nie widzi, a mogą działać ze starej wersji (np. podniesiony `jarvo chat`). Procesy
    innych sesji (usługi systemu, inni użytkownicy) nie liczą się. Poza Windows pusto (/proc i ps podają ścieżki)."""
    if not WINDOWS:
        return []
    nasza = z.sesja(z.pid)
    if nasza is None:
        return []
    nazwy = programy_wersji(u)
    return [p for p in lista if p.pid != z.pid and not os.path.isabs(p.program) and not p.polecenie
            and p.program.casefold() in nazwy and z.sesja(p.pid) == nasza]


# Odwołania do katalogów wersji poza buildem (20.11: `<dane>/jarvo/konfig/sesje.json` Kernela miał
# `venvs/narzedzia-bcc37257827c/bin/python`, sprzątanie po aktualizacji 19.11 usunęło ten venv i pobieranie linków
# padało całą noc „No such file or directory”). Czytamy tylko zwykłe pliki tekstowe do MAX_PLIKU z tych miejsc; pliki
# *.env, auth.json, *.token i o nazwach sekretów nigdy nie są otwierane, a w logu jest tylko plik, linia i sama ścieżka.
MAX_PLIKU = 1 << 20
_NIE_CZYTAJ = re.compile(r"(^|\.)env$|\.token$|^auth\.json$|credential|sejf|" + srodowisko.SEKRET.pattern, re.I)
_GRANICA = "\"'` \t,;=()[]{}<>"


def wolno_czytac(p: Path) -> bool:
    """Czy skaner odwołań może otworzyć plik o tej nazwie (nigdy .env, *.env, *.token, auth.json, nazwy sekretów)."""
    return not _NIE_CZYTAJ.search(Path(p).name)


def miejsca_odwolan(u: Uklad, dom: Path) -> list[tuple[Path, bool]]:
    """Pliki, w których może stać bezwzględna ścieżka wersji: (plik, tylko czytelne dla innych). Konfig Jarva
    (*.json, *.yaml, *.yml), pamięć profili (memories/*.md), ~/.local/bin (bez plików tylko dla właściciela: tam
    leżą pomocnicy poświadczeń), na Linuksie jednostki systemd użytkownika (*.service, *.timer), na macOS
    ~/Library/LaunchAgents/*.plist, na Windows Autostart (*.cmd, *.bat, *.ps1, *.vbs)."""
    konfig = u.jarvo_dane / "konfig"
    pliki = [(p, False) for wzor in ("*.json", "*.yaml", "*.yml") for p in sorted(konfig.glob(wzor))]
    pliki += [(p, False) for p in sorted(u.dane.glob("profiles/*/memories/*.md"))]
    pliki += [(p, True) for p in sorted((dom / ".local" / "bin").glob("*"))]
    if LINUX:
        jednostki = dom / ".config" / "systemd" / "user"
        pliki += [(p, False) for wzor in ("*.service", "*.timer") for p in sorted(jednostki.glob(wzor))]
    if MACOS:
        pliki += [(p, False) for p in sorted((dom / "Library" / "LaunchAgents").glob("*.plist"))]
    if WINDOWS and os.environ.get("APPDATA"):
        start = Path(os.environ["APPDATA"]) / "Microsoft" / "Windows" / "Start Menu" / "Programs" / "Startup"
        pliki += [(p, False) for wzor in ("*.cmd", "*.bat", "*.ps1", "*.vbs") for p in sorted(start.glob(wzor))]
    return [(p, publiczne) for p, publiczne in pliki if wolno_czytac(p)]


def _linie_pliku(p: Path, publiczne: bool) -> list[str]:
    """Linie zwykłego pliku tekstowego (bez bajtu 0, do MAX_PLIKU); dowiązanie: sam jego cel (bez otwierania).
    OSError, gdy pliku nie da się odczytać."""
    if not wolno_czytac(p):
        return []
    st = os.lstat(p)
    if stat.S_ISLNK(st.st_mode):
        return [os.readlink(p)]
    if not stat.S_ISREG(st.st_mode) or st.st_size > MAX_PLIKU or (publiczne and not WINDOWS
                                                                   and not st.st_mode & 0o044):
        return []
    with open(p, "rb") as f:
        dane = f.read(MAX_PLIKU)
    if b"\0" in dane[:8192]:
        return []
    return dane.decode("utf-8", "replace").splitlines()


def odwolania(u: Uklad, z: Zaplecze, dom: Path | None = None,
              log: Callable[[str], None] = lambda _t: None) -> list[tuple[str, int, str]]:
    """(źródło, numer linii, linia) z miejsc_odwolan i z harmonogramów: `crontab -l` (macOS, Linux) albo
    `schtasks /Query /XML` (Windows). Linii nie zapisujemy w logu (mogą mieć coś poza ścieżką). Plik, którego nie da
    się odczytać, nie wstrzymuje sprzątania: mówi o nim `log`."""
    wynik: list[tuple[str, int, str]] = []
    for p, publiczne in miejsca_odwolan(u, Path.home() if dom is None else dom):
        try:
            wynik += [(str(p), nr, linia) for nr, linia in enumerate(_linie_pliku(p, publiczne), 1)]
        except FileNotFoundError:
            continue                              # zniknął po spisie
        except OSError as e:
            log(f"pomijam {p} przy szukaniu odwołań do starych wersji: {e.strerror or type(e).__name__}")
    for argv, opis in ((["schtasks", "/Query", "/XML"], "Harmonogram zadań"),) if WINDOWS else \
            ((["crontab", "-l"], "crontab"),):
        with contextlib.suppress(Exception):
            kod, tekst = z.wykonaj(argv)
            if kod == 0:
                wynik += [(opis, nr, linia) for nr, linia in enumerate(str(tekst).splitlines(), 1)]
    return wynik


def odwolanie_do(k: Path, linie: list[tuple[str, int, str]]) -> tuple[str, int, str] | None:
    """Pierwsze odwołanie do katalogu `k` (lub czegoś w nim): (źródło, linia, sama ścieżka z linii). Windows: także
    ścieżka z ukośnikami podwojonymi przez JSON."""
    nazwa = k.name.casefold()
    for zrodlo, nr, linia in linie:
        niska = linia.casefold()
        if nazwa not in niska:
            continue
        warianty = (linia, linia.replace("\\\\", "\\")) if "\\\\" in linia else (linia,)
        if any(zawiera_sciezke(w, k) for w in warianty):
            i = niska.index(nazwa)
            a = i
            while a > 0 and linia[a - 1] not in _GRANICA:
                a -= 1
            b = i + len(nazwa)
            while b < len(linia) and linia[b] not in _GRANICA:
                b += 1
            return zrodlo, nr, linia[a:b]
    return None


def rada_odwolania(u: Uklad, k: Path) -> str:
    """Jak naprawić odwołanie do wersji `k`: stała ścieżka (app/current, venvs/narzedzia) albo zmienna venvu."""
    stala = srodowisko.stala_wersji(u, k)
    if stala is not None:
        return f"wpisz tam stałą ścieżkę {stala} zamiast {k}"
    m = re.fullmatch(r"(.+)-[0-9a-f]{12}(?:-[0-9a-f]{8})?", k.name)
    zmienna = venvy.ZMIENNE.get(m.group(1)) if m and k.parent.name == venvy.KATALOG else None
    if zmienna:
        return f"wpisz tam zmienną ${zmienna} procesów Jarva (Python bieżącego venvu) zamiast {k}"
    return "wpisz tam ścieżkę bieżącej wersji z <program>/current.json albo <stan>/narzedzia.json"


def sprzataj(u: Uklad, z: Zaplecze, log: Callable[[str], None], *, app: Path | None = None,
             dom: Path | None = None) -> dict:
    """Usuwa stare wersje (do_sprzatniecia), których żaden proces nie używa, i stare archiwa. Jedyna ochrona to lista
    procesów (uzywaja: program albo wiersz polecenia w katalogu): na Windows katalog z działającym python.exe
    i załadowanym .dll przechodzi zmianę nazwy, więc ta jej nie zastąpi. Katalog najpierw dostaje nazwę
    `<nazwa>.usun-<czas>` (niepełny nie wygląda jak gotowa wersja; nie przejdzie jej tylko plik otwarty bez
    FILE_SHARE_DELETE albo katalog bieżący procesu), potem znika. Proces z niewidoczne() wstrzymuje całe sprzątanie
    katalogów do następnej aktualizacji. Kod i venvy, do których odwołuje się plik spoza buildu (odwolania, `dom` =
    katalog domowy, domyślnie Path.home()), zostają z radą w logu.
    {"usuniete", "w_uzyciu", "bledy", "zwolnione_mb", "wstrzymane"}."""
    wynik: dict = {"usuniete": [], "w_uzyciu": [], "bledy": [], "zwolnione_mb": 0.0, "wstrzymane": []}
    kandydaci = do_sprzatniecia(u)
    if not kandydaci and not u.cache.is_dir():
        return wynik
    lista = z.procesy() if kandydaci else []
    nieznane = niewidoczne(u, lista, z) if kandydaci else []
    if nieznane:
        wynik["wstrzymane"] = [p.opis() for p in nieznane[:5]]
        log(f"stare wersje zostają: działa {', '.join(wynik['wstrzymane'][:3])}, a nie widzę, z którego katalogu "
            "(np. uruchomiony jako administrator); usunie je następna aktualizacja")
        kandydaci = []
    pomin = set()                                 # ten proces też się liczy: jego kod i Python zostają
    zwolnione = 0
    wersje = [k for k in kandydaci if k.parent.name in ("app", venvy.KATALOG) and k.parent.parent == u.program]
    linie = odwolania(u, z, dom, log) if wersje else []
    for k in kandydaci:
        stala = srodowisko.stala_wersji(u, k)
        uzywajacy = uzywaja(k, lista, pomin) or (_przez_stala(stala, lista, pomin) if stala else [])
        if uzywajacy:
            wynik["w_uzyciu"].append({"katalog": str(k), "procesy": [p.opis() for p in uzywajacy[:5]]})
            log(f"zostaje {k} (używa go {', '.join(p.opis() for p in uzywajacy[:3])})")
            continue
        odw = odwolanie_do(k, linie) if k in wersje else None
        if odw is not None:
            zrodlo, nr, sciezka = odw
            wynik["w_uzyciu"].append({"katalog": str(k), "procesy": [], "odwolanie": f"{zrodlo}:{nr}"})
            log(f"zostaje {k}: odwołuje się do niego {zrodlo}:{nr} ({sciezka}); {rada_odwolania(u, k)}, a po poprawce "
                "usunie go następna aktualizacja")
            continue
        bajty = rozmiar(k)
        cel = k if _RESZTKI.search(k.name) else k.with_name(f"{k.name}.usun-{int(time.time())}")
        if cel != k:
            try:
                os.replace(k, cel)
            except OSError as e:
                wynik["w_uzyciu"].append({"katalog": str(k), "procesy": [f"zajęty ({e.strerror or e})"]})
                log(f"zostaje {k}: zajęty ({e.strerror or e})")
                continue
        bledy: list[str] = []
        if usun_drzewo(cel, bledy):
            wynik["usuniete"].append(str(k))
            zwolnione += bajty
            log(f"usunięty {k} ({bajty / 1e6:.0f} MB)")
            if k.parent.name == "web-dist":            # opis frontu `<skrót>.json` obok katalogu (hermes.dist_jarva)
                with contextlib.suppress(OSError):
                    k.with_name(k.name + ".json").unlink()
        else:
            wynik["bledy"] += bledy[:5]
            log(f"nie cały {k}: {'; '.join(bledy[:2])} (dokończy następna aktualizacja)")
    try:
        # ten sam zamek co instalacja narzędzia przy pierwszym użyciu (przy_uzyciu.py), bez czekania
        with przenosne.Zamek(u.stan / przy_uzyciu.ZAMEK, czekaj=False):
            for p in stare_archiwa(u, app or instalator.katalog_aplikacji(u)):
                with contextlib.suppress(OSError):
                    bajty = p.stat().st_size
                    p.unlink()
                    zwolnione += bajty
                    wynik["usuniete"].append(str(p))
    except BlockingIOError:
        log("archiwa w <cache>/pobrane zostają do następnej aktualizacji: trwa instalacja narzędzia przy pierwszym "
            "użyciu")
    wynik["zwolnione_mb"] = round(zwolnione / 1e6, 1)
    return wynik


# ---------------------------------------------------------------- doctor

def _json_z(tekst: str) -> dict | None:
    i = tekst.find("{")
    while i >= 0:
        with contextlib.suppress(ValueError):
            d = json.JSONDecoder().raw_decode(tekst[i:])[0]
            if isinstance(d, dict):
                return d
        i = tekst.find("{", i + 1)
    return None


def opis_liczby_zmian(n: int, pelna: bool = True) -> str:
    """„1 nowa zmiana”, „3 nowe zmiany”, „12 nowych zmian”; niepełna lista: „co najmniej 50 nowych zmian”."""
    if n == 1:
        rzeczownik = "nowa zmiana"
    elif 2 <= n % 10 <= 4 and not 12 <= n % 100 <= 14:
        rzeczownik = "nowe zmiany"
    else:
        rzeczownik = "nowych zmian"
    return f"{'' if pelna else 'co najmniej '}{n} {rzeczownik}"


def wiarygodna_diagnoza(raport: object, kod: int | None = None) -> bool:
    """Aktualizacja i próba instalacji używają tego samego protokołu `doctor --json`."""
    if not isinstance(raport, dict) or not isinstance(wyniki := raport.get("wyniki"), list) or not wyniki:
        return False
    bledy = uwagi = 0
    for w in wyniki:
        if not isinstance(w, dict) or not isinstance(w.get("nazwa"), str) or not w["nazwa"].strip():
            return False
        stan = w.get("stan")
        if stan not in ("ok", "uwaga", "blad", "brak_platformy"):
            return False
        bledy += stan == "blad"
        uwagi += stan == "uwaga"
    return (raport.get("bledy", bledy) == bledy and raport.get("uwagi", uwagi) == uwagi
            and (kod is None or kod == int(bledy > 0)))


def regresje(przed: dict | None, po: dict | None) -> tuple[list[str], list[str]]:
    """Błąd krytyczny blokuje przełączenie także wtedy, gdy już występował. Bez diagnozy sprzed zmiany
    nie ma podstaw, żeby uznać błąd za znany albo za nową, nieobowiązkową kontrolę."""
    if po is None:
        return [], []
    bledy = {w["nazwa"] for w in po["wyniki"] if w["stan"] == "blad"}
    if przed is None:
        return sorted(bledy), []
    krytyczne = {"nadzór bramy", "API bramy", "zadania z listy"}
    znane = {w["nazwa"] for w in przed["wyniki"]}
    stare = {w["nazwa"] for w in przed["wyniki"] if w["stan"] == "blad"}
    # Ta sama nazwa może występować kilka razy, np. dla rutyn różnych profili.
    nowe = bledy - znane - krytyczne
    brak = (znane & krytyczne).difference(w["nazwa"] for w in po["wyniki"])
    return sorted(brak | (bledy - (stare - krytyczne) - nowe)), sorted(nowe)


def _plan_nakladki(u: Uklad, env: dict) -> flota.PlanNakladki | None:
    try:
        if sciezki.nakladka(u, env) is None and not flota.zbudowana_nakladka(u):
            return None
        return flota.plan_nakladki(u, srodowisko.srodowisko(u, env), ZMIANY_NAJWYZEJ)
    except flota.BladFloty as e:
        raise BladAktualizacji(str(e)) from e


# ---------------------------------------------------------------- przebieg aktualizacji

def _pisz(strumien, tekst: str) -> None:
    """Wiersz na ekran. Ekran to tylko kopia dziennika (`<logi>/aktualizacja.log`): gdy czytelnik zniknął (przerwany
    potok `| tail`, zamknięte okno), strumień idzie do os.devnull i przebieg trwa dalej. 20.11 BrokenPipeError
    w diagnozie nowej wersji przerwał `jarvo update` po przełączeniu, bez wyniku w aktualizacja.json, a panel został
    z „Aktualizacja nieudana”. Devnull, a nie samo pominięcie: bufor z niewysłanym wierszem opróżni się przy wyjściu."""
    try:
        print(tekst, file=strumien, flush=True)
    except (OSError, ValueError):             # BrokenPipeError, EIO; ValueError: strumień zamknięty
        with contextlib.suppress(OSError, ValueError, AttributeError):
            devnull = os.open(os.devnull, os.O_WRONLY)
            try:
                os.dup2(devnull, strumien.fileno())
            finally:
                os.close(devnull)


def _pokaz(strumien, tekst: str) -> None:
    if (wiersz := angielski.wiersz(tekst, strumien)) is not None:      # None: szczegół tylko do dziennika
        _pisz(strumien, wiersz)


def _wypisz(tekst: str) -> None:
    _pokaz(sys.stdout, tekst)


def _na_stderr(tekst: str) -> None:
    _pokaz(sys.stderr, tekst)


CZEKAJ_NA_KARTY_S = 30          # `--po-kartach`: odstęp lokalnego sprawdzania tablicy (bez sieci)
_spij = time.sleep              # testy podmieniają (bez prawdziwego czekania)


PRZEBIEGI_W_TOKU = ("kolejka", "wysylanie", "przyjety", "pracuje", "czeka_na_ture", "zatrzymywanie", "dopisany")


def _start_bramy(u: Uklad) -> float:
    try:
        return (u.dane / "gateway.pid").stat().st_mtime
    except FileNotFoundError:
        return 0.0
    except OSError as e:
        raise BladAktualizacji("Nie można sprawdzić pracy agentów: gateway.pid.") from e


def karty_w_toku(u: Uklad) -> list[str]:
    """Praca, którą restart bramy by przerwał: karty kanbana w toku (status `running`), tury rozmów panelu u agentów
    Hermesa (cisza nie oznacza zakończenia; 24.11 wgranie przerwało turę Jarva z odpowiedzią dla
    właściciela) i podagenci w tle `delegate_task` (24.11 13:22 wgranie zabiło trzech podagentów zakładających konta,
    bo tura Jarva już się skończyła). Tury sesji omp (Kernel, operator) nie blokują: biegną we własnych usługach
    systemd i restart bramy ich nie dotyka (24.11 wgranie czekało na 100-minutową turę Kernela). „<id> <agent>:
    <tytuł>”. Brak bazy = []."""
    import sqlite3
    wynik: list[str] = []
    try:
        tablice = sprzatanie_kart.sciezki_tablic(u.dane)
    except OSError as e:
        raise BladAktualizacji(f"Nie można sprawdzić pracy agentów: {e}.") from e
    start = _start_bramy(u)
    koniec = 0.0
    if not start:
        from . import nadzorca
        koniec = nadzorca.potwierdzony_koniec_bramy(u)
    pytanie = "SELECT id, assignee, title FROM tasks WHERE status = 'running' ORDER BY id"
    for db, zapytanie, arg in (
            *((b, pytanie, ()) for b in tablice),
            (u.dane / "jarvo" / "state" / "rozmowy.db",
             f"SELECT id, agent, 'tura rozmowy w panelu' FROM przebiegi WHERE zaplecze = 'hermes' AND stan IN "
             f"({','.join('?' * len(PRZEBIEGI_W_TOKU))}) AND (stan IN ('kolejka','czeka_na_ture','dopisany') "
             "OR COALESCE(ostatnie_zdarzenie_at, utworzony_at) >= ?) ORDER BY id", (*PRZEBIEGI_W_TOKU, start or koniec))):
        try:
            db.stat()
        except FileNotFoundError:
            continue
        except OSError as e:
            raise BladAktualizacji(f"Nie można sprawdzić pracy agentów: {db.name} ({e}).") from e
        try:
            conn = sqlite3.connect(f"{db.as_uri()}?mode=ro", uri=True, timeout=3)
            try:
                tablica = f"{db.parent.name}/" if db.name == "kanban.db" and db.parent != u.dane else ""
                wynik += [f"{tablica}{i} {a or '?'}: {(t or '')[:70]}" for i, a, t in conn.execute(zapytanie, arg)]
            finally:
                conn.close()
        except sqlite3.OperationalError as e:
            if "no such table" in str(e):     # baza jeszcze bez tabel (świeża instalacja): pracy nie ma
                continue
            raise BladAktualizacji(f"Nie można sprawdzić pracy agentów: {db.name} ({e}).") from e
        except sqlite3.Error as e:
            raise BladAktualizacji(f"Nie można sprawdzić pracy agentów: {db.name} ({e}).") from e
    try:
        tury = instalator.tury_panelu(u, koniec_bramy=koniec)
    except (OSError, ValueError) as e:
        raise BladAktualizacji("Nie można sprawdzić pracy agentów: praca.json.") from e
    return wynik + podagenci_w_toku(u, start or koniec) + [f"praca {x}" for x in tury]


def _klucz_pracy(wpis: str) -> str:
    """Stały klucz pracy z `karty_w_toku` („<id> <agent>: <opis>”): opis i liczba podagentów zmieniają się w trakcie,
    więc zgoda `--mimo-kart` na rozpoznaną pracę nie przepada, gdy ta praca tylko postąpi."""
    return wpis.split(":", 1)[0]


KONIEC_PODAGENTA = re.compile(r"^\S+ final\s*\|\s*(?:end )?status=\w+", re.M)


def podagenci_w_toku(u: Uklad, granica: float) -> list[str]:
    """Delegacje Hermesa (`<dane>/profiles/<agent>/cache/delegation/live/<id>`) z zadaniem bez końca w manifeście
    i w dzienniku, zapisane po starcie bramy. Sam brak zdarzeń nie jest dowodem zakończenia."""
    wynik = []
    for manifest in sorted(u.dane.glob("profiles/*/cache/delegation/live/*/manifest.json")):
        for proba in (1, 2):                  # druga próba: manifest akurat zapisywany przez Hermesa
            try:
                ostatni = max([manifest.stat().st_mtime]
                              + [p.stat().st_mtime for p in manifest.parent.glob("task-*.log")])
                if ostatni < granica:
                    zadania = None
                    break
                zadania = json.loads(manifest.read_text(encoding="utf-8"))["tasks"]
                if not isinstance(zadania, list):
                    raise ValueError("brak listy zadań")
                break
            except FileNotFoundError:         # delegacja właśnie się skończyła i Hermes sprzątnął jej katalog
                zadania = None
                break
            except (OSError, ValueError, TypeError, KeyError) as e:
                if proba == 2:
                    raise BladAktualizacji(f"Nie można sprawdzić delegacji {manifest.parent.name}.") from e
                time.sleep(0.5)
        if zadania is None:
            continue
        trwa = 0
        for i, t in enumerate(zadania):
            if not isinstance(t, dict):
                raise BladAktualizacji(f"Nie można sprawdzić delegacji {manifest.parent.name}.")
            if t.get("status") in ("completed", "failed", "error", "interrupted", "cancelled", "timeout", "stopped"):
                continue
            dziennik = manifest.parent / f"task-{t.get('index', i)}.log"
            try:
                with dziennik.open("rb") as plik:
                    plik.seek(max(0, os.fstat(plik.fileno()).st_size - 8192))
                    koniec = KONIEC_PODAGENTA.search(plik.read(8192).decode("utf-8", "replace"))
            except OSError:
                koniec = None
            trwa += koniec is None
        if trwa:
            wynik.append(f"{manifest.parent.name} {manifest.parts[-6]}: podagenci w tle ({trwa} pracuje)")
    return wynik


def opcje_instalacji(u: Uklad, ot: Otoczenie) -> tuple[list[str], bool]:
    """(opcje instalatora jak przy instalacji, czy serwis działał): --bez-path, gdy polecenie jarvo nie trafiło do PATH
    (dziennik zmian hosta), --bez-autostartu, gdy autostart jest wyłączony, --bez-startu, gdy serwis nie działał.
    Biorą je `jarvo update` i `jarvo dodatki` (jarvo/dodatki.py)."""
    wpisy = zmiany_hosta.wpisy(u)
    if WINDOWS:
        w_path = any(w["rodzaj"] == "path-uzytkownika" for w in wpisy)
    else:
        dom = os.path.normcase(str(Path.home() / ".local" / "bin" / "jarvo"))
        w_path = any(w["rodzaj"] == "plik" and os.path.normcase(str(w["szczegoly"].get("sciezka"))) == dom
                     for w in wpisy)
    auto = instalator.stan_autostartu(u, ot)
    dzialal = instalator.stan_serwisu(u, ot)[0] is not None
    opcje = [] if w_path else ["--bez-path"]
    if not (auto.get("wlaczony") and auto.get("nasz")):
        opcje.append("--bez-autostartu")
    if not dzialal:
        opcje.append("--bez-startu")
    return opcje, dzialal


class _Aktualizacja:
    def __init__(self, u: Uklad, ot: Otoczenie, z: Zaplecze, log: Callable[[str], None], *, ref: str | None,
                 tylko_sprawdz: bool, magazyn: Callable[[Uklad], str | None], mimo_kart: bool = False,
                 po_kartach: bool = False):
        self.u, self.ot, self.z, self._log = u, ot, z, log
        self.ref_jawny, self.tylko_sprawdz, self.magazyn, self.mimo_kart = ref, tylko_sprawdz, magazyn, mimo_kart
        self._dopuszczone: set[str] = set()
        self.nakladka: flota.PlanNakladki | None = None
        self.po_kartach = po_kartach
        self.wynik: dict = {"root": str(u.root), "wynik": None, "ref": None, "wersja_przed": None, "wersja_po": None,
                            "zdalna": None, "behind": 0, "zmiany": [], "regresje": [], "nowe_bledy": [],
                            "sprzatanie": None, "opis": "", "czas_s": None}
        self.ogon: list[str] = []
        self.klucz: str | None = None
        self.biez = srodowisko.biezace(u)
        self.dzialal = False                  # serwis działał przed aktualizacją (start po awaryjnym powrocie)
        self.opcje: list[str] = []            # opcje instalatora i migawka plików stanu z _kroki: potrzebne do powrotu
        self.migawka: dict = {}               # także po nieprzewidzianym błędzie (_aktualizuj)
        self.zainstalowana: str | None = None  # wersja, której instalator skończył bez błędu (_przerwana)
        self._stan_powrotu: str | None = None  # ponowne przerwanie nie uruchamia instalatora drugi raz
        self._przerwano_powrot = False
        self.t0 = time.monotonic()
        self._puls_stop = threading.Event()
        self._puls: threading.Thread | None = None

    # -- dziennik: ekran (albo stderr przy --json), <logi>/aktualizacja.log i ogon dla panelu, zawsze bez klucza
    def log(self, tekst: str) -> None:
        tekst = _bez_klucza(tekst, self.klucz)
        self._log(tekst)
        self.ogon = (self.ogon + [tekst])[-OGON:]
        if self.u.logi.is_dir():
            with contextlib.suppress(OSError), open(self.u.logi / LOG, "a", encoding="utf-8") as f:
                f.write(f"{time.strftime('%Y-%m-%d %H:%M:%S')} {tekst}\n")

    def podlog(self, tekst: str) -> None:
        self.log(f"    {tekst}")

    def slad(self) -> None:
        """Pełny ślad nieprzewidzianego błędu tylko do `<logi>/aktualizacja.log` (na ekranie wystarczy komunikat)."""
        if self.u.logi.is_dir():
            with contextlib.suppress(OSError), open(self.u.logi / LOG, "a", encoding="utf-8") as f:
                f.write(_bez_klucza(traceback.format_exc(), self.klucz))

    def _env(self) -> dict:
        return env_podprocesu(self.u, self.ot.env)

    def _argv(self, app: Path, *argumenty: str) -> list[str]:
        return [str(instalator.python_jarva(self.u)), "-I", "-u", "-X", "utf8", str(Path(app) / "jarvo" / "start.py"),
                *instalator.argumenty_korzenia(self.u, self.ot.env), *argumenty]

    # -- przebieg
    def uruchom(self) -> int:
        u = self.u
        app = self.biez.get("app")
        if not app:
            return self._koniec("brak instalacji", f"Jarvo nie jest zainstalowane w {u.root}. "
                                f"{instalator_rada()}", kod=1)
        try:
            ref = ustal_ref(u, self.ot.env, self.ref_jawny)
            self.wynik["ref"] = ref
            self.klucz = klucz_github(u, self.ot.env, self.magazyn)
            przed = wersja_kodu(app)
            self.wynik["wersja_przed"] = (przed or str(self.biez.get("wersja") or "dev"))[:12]
            self.log(f"Jarvo update: {u.root}")
            self.podlog(f"wersja {self.wynik['wersja_przed']} (ref {ref})" + (", klucz do prywatnej kopii: jest"
                                                                             if self.klucz else ""))
            zdalna, aktualne, nowsza = _sprawdz_cel(ref, przed, str(self.biez.get("wersja") or ""), self.klucz, self.ot.env)
            self.nakladka = _plan_nakladki(u, self.ot.env)
        except BladAktualizacji as e:
            zapisz_panel(u, error=str(e)[:300], checked_at=time.time(), state=_stan_po_sprawdzeniu(u),
                         behind=None, latest=None, commits=[])
            return self._koniec("blad", f"BŁĄD: {e}", kod=1)
        if self.ref_jawny:
            zapamietaj_ref(u, ref)
        self.wynik["zdalna"] = zdalna[:12]
        # ta sama wersja kodu, ale nowa prywatna nakładka: instalacja od nowa z kodem, który działa
        nakladka = self.nakladka.zmiany if aktualne and self.nakladka else []
        aktualne = aktualne and not nakladka
        if nakladka:
            behind, zmiany, pelna = len(nakladka), nakladka, True
        else:
            behind, zmiany, pelna = (0, [], True) if aktualne else nowe_zmiany(przed, zdalna, self.klucz, self.ot.env)
        self.wynik.update(behind=behind, zmiany=zmiany)
        zapisz_panel(u, branch=ref, current=self.wynik["wersja_przed"][:7], latest=zdalna[:7], behind=behind,
                     commits=zmiany, checked_at=time.time(), error=None, state=_stan_po_sprawdzeniu(u, aktualne))
        zapisz_stan(u, ref=ref, repo=REPO_GH, sprawdzono=time.strftime("%Y-%m-%dT%H:%M:%S"), zdalna=zdalna)
        if aktualne:
            uzgodnij_wynik(u, self.wynik["wersja_przed"], ref)
        zrodlo = f"{FAKE} (próba)" if self.ot.env.get(FAKE) else "GitHub"
        if aktualne:
            self.podlog(f"{zrodlo}: {ref} = {zdalna[:12]}, " + ("zainstalowana wersja jest nowsza" if nowsza
                                                                 else "to ta sama wersja"))
            if not self.tylko_sprawdz:
                self._sprzatanie()
            if nowsza:
                return self._koniec("aktualne", f"Jarvo ma wersję {self.wynik['wersja_przed']}, nowszą niż stabilna "
                                    f"({zdalna[:12]}): nic do zrobienia.", kod=0)
            return self._koniec("aktualne", f"Jarvo jest aktualne ({zdalna[:12]}, ref {ref}): nic do zrobienia.",
                                kod=0)
        if nakladka:
            opis_zmian = f"{opis_liczby_zmian(behind)} w prywatnej nakładce"
            self.podlog(f"{zrodlo}: {ref} = {zdalna[:12]}, kod bez zmian; {opis_zmian}")
        else:
            opis_zmian = opis_liczby_zmian(behind, pelna) if przed else "inna wersja"
            self.podlog(f"{zrodlo}: {ref} = {zdalna[:12]} ({opis_zmian})")
        for c in zmiany[:10]:
            self.podlog(f"  {c['sha']} {c['subject']}")
        if self.tylko_sprawdz:
            return self._koniec("dostepna", (f"Jest zmiana do instalacji: {opis_zmian}." if nakladka else
                                             f"Jest nowa wersja {zdalna[:12]} ({opis_zmian}).")
                                + " Aktualizacja: jarvo update", kod=0)
        try:
            karty = karty_w_toku(u)
            self._dopuszczone = {_klucz_pracy(k) for k in karty} if self.mimo_kart else set()
            if self.mimo_kart:
                karty = []
            if karty and self.po_kartach:
                self.log(f"Czekam na koniec {len(karty)} kart (tablica lokalnie co {CZEKAJ_NA_KARTY_S} s, bez zapytań "
                         "do GitHuba)")
                while karty:
                    _spij(CZEKAJ_NA_KARTY_S)
                    karty = karty_w_toku(u)
        except BladAktualizacji as e:
            zapisz_panel(u, error=str(e)[:300])
            return self._koniec("blad", f"BŁĄD: {e}", kod=1)
        if karty:
            # 16.11: operator puścił `jarvo update` w trakcie karty Sherlocka; instalator tylko ostrzegł „restart bramy
            # ją przerwie” i zrestartował bramę. Aktualizacja w trakcie karty czeka, aż karta się skończy.
            for k in karty[:5]:
                self.podlog(f"  w toku: {k}")
            # odmowa widoczna także w panelu (prośba z panelu inaczej kończyła się bez śladu, jakby nic nie zlecono)
            odmowa = (f"Aktualizacja nie ruszyła, bo na tablicy pracuje agent ({'; '.join(karty[:3])}). Restart "
                      "przerwałby jego kartę. Wybierz „Zaktualizuj, gdy skończą”, a Jarvo zaktualizuje się sam po "
                      "końcu pracy.")
            zapisz_panel(u, error=odmowa[:300])
            return self._koniec("karty", f"Na tablicy pracuje agent ({len(karty)} kart): aktualizuję po ich końcu, bo "
                                "restart bramy przerywa kartę. Poczekaj na koniec: jarvo update --po-kartach; "
                                "jarvo update --mimo-kart pozwala przerwać wskazane zadania, ale nadal czeka na odpowiedzi bramy.", kod=1)
        # kod nowszy niż wydany zostaje, gdy zmieniła się sama nakładka
        return self._aktualizuj(Path(app), (przed if nakladka else None) or zdalna, ref)

    def _aktualizuj(self, stara: Path, zdalna: str, ref: str) -> int:
        u = self.u
        zapisz_panel(u, state="updating", started_at=time.time(), beat=time.time(), finished_at=None,
                     updater_pid=os.getpid(), log="\n".join(self.ogon), error=None)
        self._start_pulsu()
        try:
            try:
                return self._kroki(stara, zdalna, ref)
            except Exception as e:        # noqa: BLE001 - nieprzewidziany błąd: powrót i „failed”, bez śladu na ekranie
                self.slad()
                return self._nieudana(f"nieprzewidziany błąd ({type(e).__name__}: "
                                      f"{_bez_klucza(str(e), self.klucz)[:200]}; pełny opis w {u.logi / LOG})", stara,
                                      self.opcje, self.migawka)
        except KeyboardInterrupt:         # także w trakcie powrotu do poprzedniej wersji
            self._przerwana(stara)
            raise
        finally:
            self._stop_pulsu()

    def _kroki(self, stara: Path, zdalna: str, ref: str) -> int:
        u = self.u
        opcje, self.dzialal = self._opcje()
        self.opcje = opcje
        self.podlog(f"opcje instalacji: {' '.join(opcje) or 'domyślne'}"
                    + ("" if self.dzialal else " (serwis nie działał: zostaje zatrzymany)"))
        przed_doctor = self._doctor(stara, "przed aktualizacją")
        migawka = {p: p.read_bytes() if p.is_file() else None
                   for p in (u.program / "current.json", u.stan / "narzedzia.json")}
        self.migawka = migawka
        self.log(f"[Kod wersji {zdalna[:12]}]")
        try:
            nowa = pobierz_kod(u, zdalna, ref, self.klucz, self.ot.env, self.podlog)
        except (BladAktualizacji, pobieracz.BladPobierania, OSError) as e:
            return self._nieudana(f"kod nowej wersji: {e}", stara, opcje, migawka, wycofaj=False)
        # Pobieranie i doctor mogą trwać minuty. Zgoda na przerwanie dotyczy tylko rozpoznanej pracy.
        try:
            nowe = [k for k in karty_w_toku(u) if _klucz_pracy(k) not in self._dopuszczone]
            if nowe and self.po_kartach:      # wgranie po kartach: nowa praca w trakcie pobierania też czeka
                self.log(f"W trakcie pobierania ruszyło {len(nowe)} kart: czekam na ich koniec")
                while nowe:
                    _spij(CZEKAJ_NA_KARTY_S)
                    nowe = [k for k in karty_w_toku(u) if _klucz_pracy(k) not in self._dopuszczone]
            if nowe:
                raise BladAktualizacji("Po sprawdzeniu ruszyła nowa praca. Ponów aktualizację po jej zakończeniu.")
        except BladAktualizacji as e:
            return self._nieudana(str(e), stara, opcje, migawka, wycofaj=False)
        self.log(f"[Instalator wersji {zdalna[:12]}]")
        kod = self._instalator(nowa, opcje)
        if kod != 0:
            return self._nieudana(f"instalator nowej wersji zakończył się kodem {kod} (opis wyżej, pełny w "
                                  f"{u.logi / 'instalacja.log'})", stara, opcje, migawka)
        self.biez = srodowisko.biezace(u)
        if not instalator.ten_sam_katalog(str(self.biez.get("app") or ""), nowa):
            return self._nieudana(f"instalator nie przełączył wersji (current.json: {self.biez.get('app')})", stara,
                                  opcje, migawka)
        if self.nakladka and not self._zainstalowano_nakladke(self.nakladka.cel):
            return self._nieudana("Nie potwierdzono wersji prywatnej nakładki.", stara, opcje, migawka)
        self.zainstalowana = zdalna[:12]
        self.log("[Diagnoza nowej wersji]")
        po, reg, nowe = self._doctor_po(nowa, przed_doctor)
        if po is None:
            return self._nieudana("jarvo doctor nowej wersji nie działa", stara, opcje, migawka)
        self.wynik.update(regresje=reg, nowe_bledy=nowe)
        if reg:
            return self._nieudana(f"po aktualizacji nie przechodzi: {', '.join(reg)}",
                                  stara, opcje, migawka)
        if nowe:
            self.podlog(f"uwaga: nowe sprawdzenia z błędem: {', '.join(nowe)} (zobacz jarvo doctor)")
        self.podlog(f"doctor: {po.get('bledy', '?')} błędów, {po.get('uwagi', '?')} uwag")
        wersja_po = _wersja_instalacji(self.biez)
        opis = (f"Gotowe: Jarvo {wersja_po} z nową prywatną nakładką."
                if wersja_po == self.wynik["wersja_przed"] else
                f"Gotowe: Jarvo {wersja_po} (było {self.wynik['wersja_przed']}).")
        self._zapisz_wynik("zaktualizowano", opis, wersja_po, opcje=opcje)
        self.wynik["wersja_po"] = wersja_po  # dopiero po zapisie przerwanie dotyczy samego sprzątania
        self.log("[Sprzątanie starych wersji]")
        self._sprzatanie(app=nowa)
        self._panel_gotowy()
        return self._koniec("zaktualizowano", opis, kod=0)

    def _panel_gotowy(self) -> None:
        self._stop_pulsu()
        zapisz_panel(self.u, state="done", finished_at=time.time(), current=self.wynik["wersja_po"][:7], behind=0,
                     commits=[], latest=self.wynik["zdalna"][:7], log="\n".join(self.ogon), error=None)

    def _opcje(self) -> tuple[list[str], bool]:
        return opcje_instalacji(self.u, self.ot)

    def _zainstalowano_nakladke(self, cel: str) -> bool:
        return (flota.zbudowana_nakladka(self.u) == cel and
                srodowisko.wczytaj_json(self.u.stan / "flota.json").get("nakladka_commit") == cel)

    def _instalator(self, app: Path, opcje: list[str], *, powrot: bool = False) -> int:
        czas = float(self.ot.env.get("JARVO_UPDATE_TIMEOUT") or CZAS_INSTALATORA)
        try:
            env = self._env()
            env.pop(instalator.PRZERWIJ_PRACE, None)
            env.pop(instalator.WERSJA_NAKLADKI, None)
            if self.nakladka:
                if powrot and not self.nakladka.poprzednia:
                    self.podlog("Nieznana poprzednia wersja prywatnej nakładki.")
                    return 1
                env[instalator.WERSJA_NAKLADKI] = ("powrot:" + self.nakladka.poprzednia if powrot else self.nakladka.cel)
            if self._dopuszczone:
                env[instalator.PRZERWIJ_PRACE] = json.dumps(sorted(self._dopuszczone))
            kod = self.z.strumien(self._argv(app, "instaluj", *opcje), env=env, cwd=app, log=self.podlog,
                                  czas=czas)
        except OSError as e:
            self.podlog(f"BŁĄD: instalator się nie uruchomił ({e})")
            return 126
        if kod == 124:
            self.podlog(f"BŁĄD: instalator nie skończył w {proces.opis_czasu(czas)}")
        return kod

    def _doctor(self, app: Path, kiedy: str) -> dict | None:
        kod, tekst = self.z.przechwyc(self._argv(app, "doctor", "--json"), env=self._env(), cwd=app,
                                      czas=CZAS_DOCTORA)
        if kod == 124:
            self.podlog(f"jarvo doctor: brak końca po {proces.opis_czasu(CZAS_DOCTORA)}")
            return None
        d = _json_z(tekst)
        if not wiarygodna_diagnoza(d, kod):
            self.podlog(f"doctor {kiedy}: brak wiarygodnego wyniku (kod {kod})")
            return None
        bledy = [w["nazwa"] for w in d["wyniki"] if w["stan"] == "blad"]
        self.podlog(f"doctor {kiedy}: {len(bledy)} błędów" + (f" ({', '.join(map(str, bledy[:6]))})" if bledy else ""))
        return d

    def _doctor_po(self, app: Path, przed: dict | None) -> tuple[dict | None, list[str], list[str]]:
        """Doctor nowej wersji z rozgrzewką: instalator czeka na panel, a API bramy (i inne usługi) mogą wstać kilka
        sekund później, więc regresję uznajemy dopiero wtedy, gdy trwa jeszcze po CZAS_ROZGRZEWKI sekundach
        (sprawdzenie co CO_ILE_ROZGRZEWKA s). (wynik, regresje, nowe błędy)."""
        koniec = self.ot.zegar() + float(self.ot.env.get("JARVO_UPDATE_ROZGRZEWKA") or CZAS_ROZGRZEWKI)
        while True:
            po = self._doctor(app, "po aktualizacji")
            reg, nowe = regresje(przed, po)
            if po is not None and not reg:
                return po, reg, nowe
            if self.ot.zegar() >= koniec:
                return po, reg, nowe
            self.podlog(f"czekam, aż usługi nowej wersji wstaną ({', '.join(reg) or 'doctor bez wyniku'})…")
            self.ot.czekaj(CO_ILE_ROZGRZEWKA)

    def _nieudana(self, powod: str, stara: Path, opcje: list[str], migawka: dict, *, wycofaj: bool = True) -> int:
        u = self.u
        self.zainstalowana = None
        self.log(f"BŁĄD: {powod}")
        wynik, opis = "blad", f"Aktualizacja się nie udała: {powod}."
        if wycofaj:
            przywrocono, stan = self._powrot(stara, opcje, migawka)
            if self._przerwano_powrot:
                raise KeyboardInterrupt
            if przywrocono:
                wynik = "wycofano"
            opis += " " + stan
        else:
            opis += " Instalator nie wystartował, nic się nie przełączyło."
        wersja = _wersja_instalacji(srodowisko.biezace(u))
        self._zapisz_wynik(wynik, opis, wersja)
        self._stop_pulsu()
        zapisz_panel(u, state="failed", current=wersja[:7], finished_at=time.time(), log="\n".join(self.ogon), error=opis[:500])
        return self._koniec(wynik, opis, kod=1)

    def _przerwana(self, stara: Path) -> None:
        """Przerwanie po zmianie wersji wymaga odtworzenia floty i polecenia, nie tylko current.json."""
        if self.wynik["wersja_po"] and self.zainstalowana:
            # Po udanej diagnozie sprzątanie nie może zmienić wyniku aktualizacji.
            self.log("Aktualizacja zakończona. Sprzątanie dokończy następna aktualizacja.")
            self._panel_gotowy()
            return
        self._stop_pulsu()
        if self.zainstalowana:
            wersja = self.zainstalowana
            opis = f"Przerwano po instalacji wersji {wersja}. Sprawdź ją poleceniem jarvo doctor."
        else:
            wersja = self.wynik["wersja_przed"]
            opis = "Aktualizację przerwano."
            if self.migawka:
                _, stan = self._powrot(stara, self.opcje, self.migawka)
                opis += " " + stan
                wersja = _wersja_instalacji(srodowisko.biezace(self.u))
        self._zapisz_wynik("przerwano", opis, wersja)
        zapisz_panel(self.u, state="failed", current=wersja[:7], finished_at=time.time(), log="\n".join(self.ogon),
                     error=("aktualizację przerwano (Ctrl+C). " + opis)[:500])
        self._koniec("przerwano", opis, kod=130)

    def _zapisz_wynik(self, wynik: str, opis: str, wersja: str, **pola) -> None:
        """Wynik przebiegu w aktualizacja.json zawsze w komplecie (wynik, kiedy, opis, działająca wersja, poprzednia
        i cel), więc nic nie zostaje z wcześniejszego przebiegu (20.11: udana aktualizacja zostawiła obok „wynik:
        zaktualizowano” opis porażki sprzed 5 dni)."""
        zapisz_stan(self.u, wynik=wynik, kiedy=time.strftime("%Y-%m-%dT%H:%M:%S"), opis=opis[:500], wersja=wersja,
                    poprzednia=self.wynik["wersja_przed"], cel=self.wynik["zdalna"], **pola)

    def _powrot(self, stara: Path, opcje: list[str], migawka: dict) -> tuple[bool, str]:
        """Wersję odtwarzamy najwyżej raz, również gdy Ctrl+C trafi w samo odtwarzanie."""
        if self._stan_powrotu is not None:
            return False, self._stan_powrotu
        self._stan_powrotu = "Nie potwierdzono powrotu do poprzedniej wersji. Sprawdź `jarvo doctor` i `jarvo status`."
        try:
            ok, self._stan_powrotu = self._odtworz(stara, opcje, migawka)
        except KeyboardInterrupt:
            self._przerwano_powrot = True
            return False, self._stan_powrotu
        return ok, self._stan_powrotu

    def _odtworz(self, stara: Path, opcje: list[str], migawka: dict) -> tuple[bool, str]:
        """Pełny powrót tylko po udanej instalacji i potwierdzeniu stanu. Brak zmiany wskaźnika nie dowodzi pracy usługi."""
        wersja = self.wynik["wersja_przed"]
        try:
            zmienione = any((p.read_bytes() if p.is_file() else None) != tresc for p, tresc in migawka.items())
        except OSError:
            zmienione = True  # nie potrafimy potwierdzić, że stan pozostał nietknięty
        if self.nakladka and flota.zbudowana_nakladka(self.u) != self.nakladka.poprzednia:
            zmienione = True
        if not zmienione:
            stan = f"Pozostała wersja {wersja} (nic się nie przełączyło)."
            return False, stan + self._wznow_serwis()

        self.log(f"[Powrót do wersji {wersja}]")
        try:
            kod = self._instalator(stara, opcje, powrot=True)
        except (OSError, RuntimeError, ValueError, subprocess.SubprocessError, KeyboardInterrupt) as exc:
            self.podlog(f"BŁĄD: instalator poprzedniej wersji: {type(exc).__name__}")
            kod = 130 if isinstance(exc, KeyboardInterrupt) else 1
        self._przerwano_powrot = kod == 130
        if (kod == 0 and instalator.ten_sam_katalog(str(srodowisko.biezace(self.u).get("app") or ""), stara)
                and (not self.nakladka or self._zainstalowano_nakladke(self.nakladka.poprzednia))):
            sciezki_ok = self._stale_sciezki()
            serwis = self._wznow_serwis()
            if sciezki_ok and not serwis:
                return True, f"Po ponownej instalacji wróciła poprzednia wersja {wersja}."
            return False, f"Nie potwierdzono pełnego powrotu do wersji {wersja}. Sprawdź `jarvo doctor`." + serwis

        # Gdy zawiódł też poprzedni instalator, nie ogłaszaj przywrócenia profili i polecenia startowego.
        try:
            for p, tresc in migawka.items():
                if tresc is not None:
                    przenosne.zapisz_atomowo(p, tresc)
        except OSError as exc:
            self.podlog(f"BŁĄD odtwarzania {p.name}: {type(exc).__name__}")
            return False, "Nie udało się odtworzyć plików stanu. Sprawdź `jarvo doctor` i ponów instalację."
        self._stale_sciezki()
        return False, (f"Instalator poprzedniej wersji też zawiódł (kod {kod}). Odtworzono wskaźniki sprzed aktualizacji, "
                       "nie potwierdzono profili i polecenia jarvo. Sprawdź `jarvo doctor` i ponów instalację."
                       + self._wznow_serwis(restart=True))

    def _wznow_serwis(self, *, restart: bool = False) -> str:
        """Nie uruchamia instalacji, która była wyłączona. Samo otrzymanie PID nie potwierdza powrotu nadzorcy."""
        if not self.dzialal:
            return ""
        try:
            if instalator.stan_serwisu(self.u, self.ot)[0] is not None:
                if not restart and instalator.zatrzymanie(self.u) is None:
                    return ""
                instalator.zatrzymaj_serwis(self.u, self.ot, "powrót do poprzedniej wersji")
            instalator.uruchom_serwis(self.u, self.ot, self.podlog)
            koniec = self.ot.zegar() + instalator.CZAS_NADZORCY
            while True:
                if instalator.stan_serwisu(self.u, self.ot)[0] is not None:
                    return ""
                if self.ot.zegar() >= koniec:
                    break
                self.ot.czekaj(1.0)
        except (OSError, RuntimeError, subprocess.SubprocessError) as exc:
            self.podlog(f"BŁĄD wznowienia serwisu: {type(exc).__name__}")
        return " Nie potwierdzono uruchomienia serwisu. Sprawdź `jarvo status` i `jarvo up`."

    def _stale_sciezki(self) -> bool:
        """Stałe ścieżki (`app/current`, `venvs/narzedzia`) na wersję z current.json i narzedzia.json po powrocie:
        instalator poprzedniej wersji mógł ich nie znać (M5), więc zostałyby na nowej, wycofanej."""
        try:
            zmienione, bledy = srodowisko.uzgodnij_stale(self.u)
        except Exception as e:            # noqa: BLE001 - powrót nie może się wywrócić na dowiązaniu
            zmienione, bledy = [], [f"{type(e).__name__}: {str(e)[:160]}"]
        for opis in zmienione:
            self.podlog(f"stała ścieżka {opis}")
        for blad in bledy:
            self.podlog(f"uwaga: stała ścieżka {blad}")
        return not bledy

    def _sprzatanie(self, app: Path | None = None) -> None:
        """Sprzątanie starych wersji; błąd to tylko uwaga (nigdy powód do wycofania udanej aktualizacji)."""
        try:
            wynik = sprzataj(self.u, self.z, self.podlog, app=app)
        except Exception as e:            # noqa: BLE001 - stare wersje zostają do następnej aktualizacji
            self.slad()
            self.podlog(f"uwaga: sprzątanie starych wersji nie przeszło ({type(e).__name__}: {str(e)[:160]}); "
                        "zostają do następnej aktualizacji")
            self.wynik["sprzatanie"] = {"blad": f"{type(e).__name__}: {str(e)[:160]}"}
            return
        self.wynik["sprzatanie"] = wynik
        if wynik["usuniete"]:
            self.podlog(f"sprzątanie: usunięte {len(wynik['usuniete'])}, zwolnione {wynik['zwolnione_mb']} MB")

    # -- puls dla panelu
    def _start_pulsu(self) -> None:
        def praca() -> None:
            while not self._puls_stop.wait(CO_ILE_STAN):
                zapisz_panel(self.u, state="updating", beat=time.time(), log="\n".join(self.ogon))
        self._puls = threading.Thread(target=praca, daemon=True)
        self._puls.start()

    def _stop_pulsu(self) -> None:
        self._puls_stop.set()
        if self._puls is not None:
            self._puls.join(timeout=5)
            self._puls = None

    def _koniec(self, wynik: str, opis: str, *, kod: int) -> int:
        self.wynik.update(wynik=wynik, opis=_bez_klucza(opis, self.klucz), kod=kod,
                          czas_s=round(time.monotonic() - self.t0, 1))
        self.log(opis)
        return kod


def instalator_rada() -> str:
    from .cli import RADA_INSTALACJI
    return RADA_INSTALACJI


def aktualizuj(u: Uklad, ot: Otoczenie | None = None, *, ref: str | None = None, tylko_sprawdz: bool = False,
               log: Callable[[str], None] | None = None, zaplecze: Zaplecze | None = None,
               magazyn: Callable[[Uklad], str | None] = czytaj_magazyn, mimo_kart: bool = False,
               po_kartach: bool = False) -> tuple[int, dict]:
    """`jarvo update`: (kod wyjścia, raport). Jedna aktualizacja naraz (blokada `<stan>/aktualizacja.lock`)."""
    ot = ot or Otoczenie()
    z = zaplecze or Zaplecze()
    u = instalator.bezwzgledny(uklad_instalacji(u, ot.env))
    przebieg = _Aktualizacja(u, ot, z, log or _wypisz, ref=ref, tylko_sprawdz=tylko_sprawdz, magazyn=magazyn,
                             mimo_kart=mimo_kart, po_kartach=po_kartach)
    if not u.stan.is_dir():
        return _bezpiecznie(przebieg), przebieg.wynik
    zamek = przenosne.Zamek(u.stan / ZAMEK, czekaj=False)
    for proba in range(6):                    # trwa() pomocnika bierze blokadę na chwilę: to jeszcze nie aktualizacja
        try:
            zamek.__enter__()
            break
        except BlockingIOError:
            if proba == 5:
                kod = przebieg._koniec("trwa", "Aktualizacja już trwa (z panelu albo z innego okna): poczekaj na jej "
                                               "koniec (jarvo logs aktualizacja).", kod=1)
                return kod, przebieg.wynik
            time.sleep(0.2)
    try:
        with instalator._katalog_biezacy(u.root), proces.sygnaly_konca():
            return _bezpiecznie(przebieg), przebieg.wynik
    finally:
        zamek.__exit__(None, None, None)


def _wersja_instalacji(biezaca: dict) -> str:
    return (wersja_kodu(biezaca.get("app")) or str(biezaca.get("wersja") or "?"))[:12]


def _bezpiecznie(przebieg: "_Aktualizacja") -> int:
    """Przebieg bez surowego śladu stosu na ekranie: błąd spoza kroków (np. sprawdzenie wersji) = komunikat po polsku,
    ślad w `<logi>/aktualizacja.log`, update.json z błędem (stan „updating” nie zostaje)."""
    try:
        return przebieg.uruchom()
    except Exception as e:                # noqa: BLE001 - patrz docstring
        przebieg.slad()
        tekst = f"{type(e).__name__}: {_bez_klucza(str(e), przebieg.klucz)[:200]}"
        blad = f"nieprzewidziany błąd ({tekst})"[:300]
        if stan_panelu(przebieg.u).get("state") == "updating":
            zapisz_panel(przebieg.u, state="failed", finished_at=time.time(), error=blad, log="\n".join(przebieg.ogon))
            # błąd mógł przyjść po przełączeniu wersji: wynik mówi, która działa (sprawdzenie najnowszej go uzgodni)
            dziala = _wersja_instalacji(srodowisko.biezace(przebieg.u))
            przebieg._zapisz_wynik("blad", f"Aktualizacja przerwana: {blad}. Działa wersja {dziala}.", dziala)
        else:
            zapisz_panel(przebieg.u, error=blad, checked_at=time.time(), state=_stan_po_sprawdzeniu(przebieg.u))
        return przebieg._koniec("blad", f"BŁĄD: nieprzewidziany błąd aktualizacji ({tekst}). Pełny opis: "
                                        f"{przebieg.u.logi / LOG}.", kod=1)


def trwa(u: Uklad) -> bool:
    """Czy działa aktualizacja tej instalacji (blokada zajęta)."""
    if not u.stan.is_dir():
        return False
    try:
        with przenosne.Zamek(u.stan / ZAMEK, czekaj=False):
            return False
    except BlockingIOError:
        return True


# ---------------------------------------------------------------- pomocnik dla panelu (S09)

def _wez_prosbe(u: Uklad) -> str | None:
    """Treść `<dane>/jarvo/state/update-request` („check” albo „update”) albo None; inna treść znika bez skutku."""
    p = u.jarvo_dane / PROSBA_PANELU
    try:
        tekst = p.read_text(encoding="utf-8", errors="replace").strip().split()
    except OSError:
        return None
    slowo = tekst[0] if tekst else ""
    if slowo not in ("check", "update"):
        with contextlib.suppress(OSError):
            p.unlink()
        return None
    return slowo


def _usun_prosbe(u: Uklad) -> None:
    with contextlib.suppress(OSError):
        (u.jarvo_dane / PROSBA_PANELU).unlink()


def sprawdz_dla_panelu(u: Uklad, ot: Otoczenie, magazyn: Callable[[Uklad], str | None] = czytaj_magazyn) -> dict:
    """Sprawdzenie wersji dla panelu (bez aktualizacji): update.json z behind, commits, current, latest, branch."""
    biez = srodowisko.biezace(u)
    przed = wersja_kodu(biez.get("app"))
    obecna = (przed or str(biez.get("wersja") or "dev"))[:12]
    try:
        ref = ustal_ref(u, ot.env)
        klucz = klucz_github(u, ot.env, magazyn)
        zdalna, aktualne, _ = _sprawdz_cel(ref, przed, str(biez.get("wersja") or ""), klucz, ot.env)
        plan = _plan_nakladki(u, ot.env)
    except BladAktualizacji as e:
        zapisz_panel(u, error=str(e)[:300], checked_at=time.time(), state=_stan_po_sprawdzeniu(u),
                     behind=None, latest=None, commits=[], updater_pid=os.getpid())
        return stan_panelu(u)
    nakladka = plan.zmiany if aktualne and plan else []
    aktualne = aktualne and not nakladka
    if nakladka:
        behind, zmiany = len(nakladka), nakladka
    else:
        behind, zmiany, _ = (0, [], True) if aktualne else nowe_zmiany(przed, zdalna, klucz, ot.env)
    zapisz_panel(u, branch=ref, current=obecna[:7], latest=zdalna[:7], behind=behind, commits=zmiany,
                 checked_at=time.time(), error=None, state=_stan_po_sprawdzeniu(u, aktualne), updater_pid=os.getpid())
    zapisz_stan(u, ref=ref, repo=REPO_GH, sprawdzono=time.strftime("%Y-%m-%dT%H:%M:%S"), zdalna=zdalna)
    if aktualne:
        uzgodnij_wynik(u, obecna, ref)
    return stan_panelu(u)


def w_jednostce_jarva(cgroup: str | None = None) -> bool:
    """Linux: czy ten proces działa w jednostce systemd --user Jarva (jarvo.service albo jarvo-<8>.service spod
    JARVO_ROOT, jarvo/autostart.py), czyli w jej grupie cgroup: `/proc/self/cgroup`."""
    if cgroup is None:
        try:
            cgroup = Path("/proc/self/cgroup").read_text(encoding="utf-8", errors="replace")
        except OSError:
            return False
    return bool(re.search(r"/user@\d+\.service/(?:.*/)?jarvo(?:-[0-9a-f]{8})?\.service$", cgroup, re.M))


def argv_aktualizacji(u: Uklad, env: dict) -> list[str]:
    """`jarvo update` tej instalacji do uruchomienia w tle (argv_w_tle)."""
    return argv_w_tle(u, env, "update")


def argv_w_tle(u: Uklad, env: dict, *argumenty: str) -> list[str]:
    """Polecenie jarvo tej instalacji do uruchomienia w tle; w jednostce systemd --user Jarva przez `systemd-run --user
    --scope` (własna grupa cgroup: KillMode=mixed nie zabije go razem z nadzorcą, którego zatrzyma instalator)."""
    argv = instalator.polecenie_jarva(u, *argumenty, env=env)
    if LINUX and w_jednostce_jarva():
        systemd_run = shutil.which("systemd-run", path="/usr/bin:/bin")
        if systemd_run:
            argv = [systemd_run, "--user", "--scope", "--quiet", "--collect", "--", *argv]
    return argv


def _zajeta(u: Uklad) -> bool:
    """Proces z panelu może jeszcze nie mieć blokady. Stary wpis rozlicza przerwana_aktualizacja."""
    if trwa(u):
        return True
    s = stan_panelu(u)
    return s.get("state") == "updating" and time.time() - _liczba(s.get("started_at")) < CZAS_STARTU


def zlec_aktualizacje(u: Uklad, ot: Otoczenie) -> int | None:
    """Prośba „update” z panelu: update.json „updating”, prośba znika, `jarvo update` startuje jako osobny proces
    (wyjście w `<logi>/aktualizacja-panel.log`). PID albo None, gdy aktualizacja już trwa albo start się nie udał."""
    if _zajeta(u):
        _usun_prosbe(u)
        return None
    zapisz_panel(u, state="updating", started_at=time.time(), beat=time.time(), finished_at=None, error=None,
                 log="Uruchamiam jarvo update…", updater_pid=os.getpid())
    _usun_prosbe(u)
    env = env_podprocesu(u, instalator.env_floty(ot.env))
    try:
        pid = ot.uruchom_w_tle(argv_aktualizacji(u, ot.env), env, u.logi / LOG_PANELU)
    except OSError as e:
        zapisz_panel(u, state="failed", finished_at=time.time(), error=f"jarvo update nie wystartował ({e})"[:300])
        return None
    if not trwa(u):                           # `jarvo update` jeszcze nie wziął blokady: PID do update.json
        zapisz_panel(u, updater_pid=pid)
    return pid


def _liczba(wartosc) -> float:
    try:
        return float(wartosc or 0)
    except (TypeError, ValueError):
        return 0.0


def przerwana_aktualizacja(u: Uklad, teraz: float | None = None) -> bool:
    """update.json „updating”, a blokady aktualizacji nikt nie trzyma od CZAS_STARTU s (proces `jarvo update` zabity,
    padł bez wyniku albo nie wystartował): stan „failed” z opisem, żeby panel nie pokazywał „trwa” (i nie odpowiadał
    409) do następnego sprawdzenia. Najpierw blokada, potem stan: `jarvo update` pisze wynik przed jej zwolnieniem,
    więc kończący się przebieg nie zostanie oznaczony jako przerwany."""
    if trwa(u):
        return False
    s = stan_panelu(u)
    teraz = time.time() if teraz is None else teraz
    if s.get("state") != "updating" or teraz - _liczba(s.get("started_at")) < CZAS_STARTU:
        return False
    zapisz_panel(u, state="failed", finished_at=teraz, error="aktualizacja przerwana: proces jarvo update skończył "
                 "się bez wyniku (zobacz jarvo logs aktualizacja i jarvo logs aktualizacja-panel); poprzednia wersja "
                 "działa dalej albo wróci przy następnej aktualizacji")
    return True


def pierwsze_sprawdzenie(u: Uklad, co_ile: float, teraz_wall: float | None = None) -> float:
    """Za ile sekund pierwsze sprawdzenie pomocnika: 0, chyba że update.json ma udane sprawdzenie tej samej wersji
    sprzed mniej niż `co_ile` s (restart serwisu nie pyta GitHuba za każdym razem: 60 zapytań na godzinę bez
    klucza)."""
    s = stan_panelu(u)
    teraz_wall = time.time() if teraz_wall is None else teraz_wall
    minelo = teraz_wall - _liczba(s.get("checked_at"))
    biez = srodowisko.biezace(u)
    obecna = (wersja_kodu(biez.get("app")) or str(biez.get("wersja") or "dev"))[:7]
    if s.get("error") or s.get("current") != obecna or not 0 <= minelo < co_ile:
        return 0.0
    return co_ile - minelo


@contextlib.contextmanager
def _sygnaly_konca(wlacz: bool = True):
    """SIGTERM (nadzorca i systemd na POSIX) i SIGBREAK (Ctrl+Break od nadzorcy na Windows) kończą pętlę pomocnika jak
    Ctrl+C, czyli kodem 0, a nie twardym końcem procesu. Tylko w głównym wątku; poprzednie obsługi wracają."""
    poprzednie = {}
    if wlacz and threading.current_thread() is threading.main_thread():
        def koniec(*_):
            raise KeyboardInterrupt
        for nazwa in ("SIGTERM", "SIGBREAK"):
            numer = getattr(signal, nazwa, None)
            if numer is not None:
                with contextlib.suppress(OSError, ValueError):
                    poprzednie[numer] = signal.signal(numer, koniec)
    try:
        yield
    finally:
        for numer, obsluga in poprzednie.items():
            with contextlib.suppress(OSError, ValueError, TypeError):
                signal.signal(numer, obsluga)


def pomocnik(u: Uklad, ot: Otoczenie | None = None, *, raz: bool = False, log: Callable[[str], None] | None = None,
             magazyn: Callable[[Uklad], str | None] = czytaj_magazyn) -> int:
    """`jarvo update --pomocnik`: pętla pomocnika aktualizacji (docstring modułu), usługa `aktualizacje` nadzorcy.
    `raz`: jeden obieg (testy, próby na żywo)."""
    ot = ot or Otoczenie()
    u = instalator.bezwzgledny(uklad_instalacji(u, ot.env))
    log = log or _wypisz
    co_ile = max(60.0, _liczba(ot.env.get("JARVO_UPDATE_CHECK")) or CO_ILE_SPRAWDZAC)
    za = pierwsze_sprawdzenie(u, co_ile)
    nastepne = ot.zegar() + za
    puls = -1e9
    log(f"pomocnik aktualizacji: {u.root} (sprawdzenie co {int(co_ile)} s, pierwsze "
        + (f"za {int(za)} s: ostatnie było niedawno)" if za else "od razu)"))
    with _sygnaly_konca(not raz):
        while True:
            teraz = ot.zegar()
            try:
                prosba = _wez_prosbe(u)
                if prosba == "update":
                    nastepne = teraz + co_ile
                    pid = zlec_aktualizacje(u, ot)
                    log("aktualizacja z panelu: " + (f"jarvo update w tle (PID {pid})" if pid else "już trwa albo "
                                                     "nie wystartowała"))
                elif (prosba == "check" or teraz >= nastepne) and not _zajeta(u):
                    nastepne = teraz + co_ile     # przed sprawdzeniem: błąd nie powtarza zapytania co 3 s
                    if prosba:
                        _usun_prosbe(u)
                    s = sprawdz_dla_panelu(u, ot, magazyn)
                    log(f"sprawdzenie: {s.get('current')} → {s.get('latest')}, brakuje {s.get('behind')}"
                        + (f", błąd: {s.get('error')}" if s.get("error") else ""))
                    puls = teraz
                if przerwana_aktualizacja(u):
                    log("aktualizacja przerwana: jarvo update skończył się bez wyniku (stan „failed” dla panelu)")
                if agenci.prosba(u) and not _zajeta(u) and agenci.wez_prosbe(u):
                    pid = agenci.uruchom_w_tle(u, ot)
                    log("nowi agenci z panelu: " + (f"jarvo agent wdroz w tle (PID {pid})" if pid
                                                    else "start się nie udał"))
                if teraz - puls >= CO_ILE_PULS and not _zajeta(u):
                    zapisz_panel(u, beat=time.time(), updater_pid=os.getpid())
                    puls = teraz
            except Exception as e:        # noqa: BLE001 - usługa nadzorcy działa dalej, błąd trafia do panelu
                opis = f"{type(e).__name__}: {str(e)[:200]}"
                log(f"pomocnik: błąd obiegu ({opis})")
                with contextlib.suppress(Exception):
                    zapisz_panel(u, error=f"pomocnik aktualizacji: {opis}"[:300], beat=time.time(),
                                 updater_pid=os.getpid())
                puls = teraz
            if raz:
                return 0
            ot.czekaj(CO_ILE_PROSBA)


# ---------------------------------------------------------------- wejście z jarvo/cli.py

def polecenie(u: Uklad, a, ot: Otoczenie, *, zaplecze: Zaplecze | None = None,
              magazyn: Callable[[Uklad], str | None] = czytaj_magazyn) -> int:
    """`jarvo update [--sprawdz] [--ref REF] [--json] | --pomocnik [--raz]`."""
    if getattr(a, "pomocnik", False):
        try:
            return pomocnik(u, ot, raz=bool(getattr(a, "raz", False)), magazyn=magazyn)
        except KeyboardInterrupt:
            return 0
    jako_json = bool(getattr(a, "json", False))
    kod, raport = aktualizuj(u, ot, ref=getattr(a, "ref", None), tylko_sprawdz=bool(getattr(a, "sprawdz", False)),
                             log=_na_stderr if jako_json else _wypisz, zaplecze=zaplecze, magazyn=magazyn,
                             mimo_kart=bool(getattr(a, "mimo_kart", False)),
                             po_kartach=bool(getattr(a, "po_kartach", False)))
    if jako_json:
        _pisz(sys.stdout, json.dumps(raport, ensure_ascii=False, indent=2))
    return kod
