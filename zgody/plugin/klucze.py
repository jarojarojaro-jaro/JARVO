"""Strażnik kluczy wtyczki jarvo-zgody: lista miejsc poufnych i maskowanie wyników narzędzi (zasady: docstring
zgody/plugin/__init__.py, „Strażnik kluczy”; opis: docs/NATYWNIE.md, sekcja (d)).

Lista miejsc poufnych stoi tylko tutaj (KATALOGI_DOMU, NAZWY, SEJF). Kopia nazw dla panelu to `_PLIK_POSWIADCZEN`
w hq/plugin/ochrona.py; tests/test_zgody_klucze.py sprawdza, że panel rozpoznaje każdy PRZYKLAD_POUFNY, a SEKRETY są
kopią infra/komputer/zasady.py: SEKRETY (tak jak ochrona.py).

Maskowanie (hak transform_tool_result, transform_terminal_output i middleware tool_execution): proces Hermesa, nie
model, czyta wartości z plików sejfu `<dane>/jarvo/konfig`, plików .env i auth.json danych Jarva i profili oraz
poufnych plików w domu (tokeny PhoneUse, ~/.secrets, ~/deploy3, gh, .git-credentials, .netrc), odświeża je po zmianie
mtime albo rozmiaru i każde wystąpienie wartości (także w postaci base64, URL-encoded i z ucieczkami JSON) zamienia na
`[klucz ukryty: NAZWA]`; potem wzorce (redact_sensitive_text Hermesa, SEKRETY, Bearer, hasło w adresie, klucz PEM).
Błąd maskowania nie wychodzi na zewnątrz: napis, którego nie da się zamaskować, znika w całości (UKRYTE_PO_AWARII), reszta
listy albo słownika zostaje, a log dostaje wpis.
"""
import base64
import collections
import fnmatch
import json
import logging
import os
import re
import sys
import threading
import time
from typing import Any, Callable, Dict, Iterable, List, Optional, Tuple
from urllib.parse import quote, quote_plus

logger = logging.getLogger(__name__)

WINDOWS = os.name == "nt"
MACOS = sys.platform == "darwin"

# ------------------------------------------------------------------------------------------------ miejsca poufne

# katalogi w domu (każdego z domów: właściciela i HOME terminala), poufne w całości
KATALOGI_DOMU = {
    ".ssh": "~/.ssh", ".config/gh": "~/.config/gh", ".secrets": "~/.secrets", "deploy3": "~/deploy3",
    ".vnc": "~/.vnc", ".agy-konta": "~/.agy-konta", ".local/share/keyrings": "~/.local/share/keyrings",
    ".gnupg": "~/.gnupg",
    # Windows: konto gh i gcloud oraz hasła zapisane w systemie z kluczami, którymi są zaszyfrowane
    "AppData/Roaming/GitHub CLI": "konto GitHub CLI", "AppData/Roaming/gcloud": "konto gcloud",
    "AppData/Roaming/Microsoft/Credentials": "Menedżer poświadczeń Windows",
    "AppData/Local/Microsoft/Credentials": "Menedżer poświadczeń Windows",
    "AppData/Local/Microsoft/Vault": "Menedżer poświadczeń Windows",
    "AppData/Roaming/Microsoft/Protect": "klucze szyfrowania Windows",
}
# w ~/.ssh jawne są config, known_hosts* i klucze publiczne
JAWNE_W_SSH = re.compile(r"^(?:config|known_hosts(?:\.[\w.-]+)?|[^/\\]+\.pub)$")
# pliki z poświadczeniami w każdym miejscu (nazwa pliku); szablony .env.example i podobne są jawne
NAZWY = re.compile(r"""^(?:
    \.env | \.env\.[\w.-]+ | \.envrc | [\w.@+-]+\.env
  | auth\.json | [\w.@+-]+\.token | [\w.@+-]+-token | body_token | adbkey(?:\.pub)?
  | [\w.@+ -]+\.(?:pem|key|jks|keystore|p12|pfx|sekret|klucz)
  | (?:[\w.-]*[._-])?credentials(?:\.(?:json|db|toml|ya?ml|xml|ini|txt))? | \.netrc | _netrc | \.git-credentials
  | \.pypirc | id_(?:rsa|ed25519|ecdsa|dsa)(?:_[\w-]+)?
  | state\.db(?:-wal|-shm|-journal)?
  | Cookies(?:-journal)? | Login\ Data(?:\ For\ Account)?(?:-journal)? | Web\ Data(?:-journal)? | Local\ State
)$""", re.X)
SZABLONY = re.compile(r"(?:^|[._-])(?:example|sample|template|dist|defaults?|schema)(?:\.env)?$", re.I)
# sejf konfiguracji Jarva względem korzenia danych; jawne w nim są pliki ustawień bez słowa klucza w nazwie
SEJF = ("jarvo", "konfig")
JAWNE_W_SEJFIE = re.compile(r"^[^/\\]+\.(?:json|ya?ml|md|txt|lock)$", re.I)
SLOWA_KLUCZA = re.compile(r"token|secret|sekret|klucz|key|hasl|hasł|passw|cred|auth|cookie", re.I)
# katalogi, których nie przeglądamy, szukając plików poufnych w drzewie (zależności, historia git, wyniki budowania)
POMIJANE = frozenset({"node_modules", ".git", "__pycache__", ".venv", "venv", ".mypy_cache", ".pytest_cache",
                      ".ruff_cache", ".svelte-kit", ".next", ".nuxt", ".turbo", "dist", "build", "target", ".tox",
                      "site-packages"})
SKAN_KATALOGOW = 1500
SKAN_GLEBOKOSC = 8
SKAN_TTL_S = 20.0


def _k(p: str) -> str:
    """Postać do porównań: bez końcowego ukośnika, bez wielkości liter na Windows i macOS."""
    s = str(p)
    if WINDOWS:
        s = os.path.normcase(s)
    elif MACOS:
        s = s.casefold()
    while len(s) > 1 and s[-1] in "\\/" and os.path.dirname(s) != s:
        s = s[:-1]
    return s


def _wewnatrz(k: str, korzen: str) -> bool:
    if k == korzen:
        return True
    return k.startswith(korzen if korzen[-1] in "\\/" else korzen + os.sep)


def nazwa_poufna(nazwa: str) -> bool:
    """Czy sama nazwa pliku to plik z poświadczeniami (bez ścieżki: .env, auth.json, id_rsa, *.pem…)."""
    return bool(NAZWY.match(nazwa)) and not SZABLONY.search(nazwa)


def _realna(p: Any) -> Optional[str]:
    try:
        return os.path.realpath(os.path.expanduser(str(p))) if p else None
    except (OSError, ValueError):
        return None


def domy() -> List[str]:
    """Domy właściciela procesu (pwd, ~, $HOME, %USERPROFILE%) po realpath."""
    kandydaci = [os.path.expanduser("~"), os.environ.get("HOME", ""), os.environ.get("USERPROFILE", "")]
    try:
        import pwd
        kandydaci.append(pwd.getpwuid(os.getuid()).pw_dir)
    except Exception:  # noqa: BLE001 - Windows albo brak wpisu
        pass
    wynik: List[str] = []
    for d in kandydaci:
        r = _realna(d) if d else None
        if r and r not in wynik:
            wynik.append(r)
    return wynik


def korzen_danych() -> Optional[str]:
    """Korzeń danych Hermesa/Jarva (HERMES_HOME bez `profiles/<profil>`)."""
    home = os.environ.get("HERMES_HOME", "").strip()
    if not home:
        try:
            from hermes_constants import get_hermes_home
            home = str(get_hermes_home())
        except Exception:  # noqa: BLE001 - bez Hermesa
            return None
    p = os.path.realpath(home)
    if os.path.basename(os.path.dirname(p)).lower() == "profiles":
        p = os.path.dirname(os.path.dirname(p))
    return p


def sejfy(korzen: Optional[str] = None) -> List[str]:
    """Katalogi sejfu konfiguracji: <dane>/jarvo/konfig i <JARVO_DIR>/konfig."""
    wynik: List[str] = []
    for baza in (korzen or korzen_danych(), None):
        p = os.path.join(baza, *SEJF) if baza else None
        if baza is None and os.environ.get("JARVO_DIR"):
            p = os.path.join(os.environ["JARVO_DIR"], SEJF[1])
        r = _realna(p) if p else None
        if r and r not in wynik:
            wynik.append(r)
    return wynik


class Miejsca:
    """Miejsca poufne dla danych domów i sejfów: `poufna(ścieżka)` i `zawiera(katalog)` (odczyt hurtowy)."""

    def __init__(self, domy_: Iterable[str], sejfy_: Iterable[str]) -> None:
        self.katalogi: List[Tuple[str, str]] = []
        for d in dict.fromkeys(filter(None, domy_)):
            for rel, opis in KATALOGI_DOMU.items():
                r = _realna(os.path.join(d, *rel.split("/")))
                if r and (_k(r), opis) not in self.katalogi:
                    self.katalogi.append((_k(r), opis))
                surowa = _k(os.path.join(d, *rel.split("/")))
                if (surowa, opis) not in self.katalogi:
                    self.katalogi.append((surowa, opis))
        self.sejfy = [_k(s) for s in dict.fromkeys(filter(None, sejfy_))]
        self._pamiec: Dict[Tuple[Any, ...], Tuple[float, Optional[str]]] = {}

    def poufna(self, sciezka: Optional[str]) -> Optional[str]:
        """Opis miejsca poufnego (np. „~/.ssh”, „plik .env”) albo None; ścieżka już po realpath."""
        if not sciezka:
            return None
        k = _k(sciezka)
        for kat, opis in self.katalogi:
            if _wewnatrz(k, kat):
                rel = k[len(kat):].lstrip("\\/")
                if opis == "~/.ssh" and rel and JAWNE_W_SSH.match(rel.replace("\\", "/").rsplit("/", 1)[-1]) \
                        and ("/" not in rel.replace("\\", "/") or rel.endswith(".pub")):
                    return None
                return opis
        for s in self.sejfy:
            if _wewnatrz(k, s):
                rel = k[len(s):].lstrip("\\/")
                if not rel:
                    return "sejf konfig/"
                if re.search(r"[\\/]", rel) or not JAWNE_W_SEJFIE.match(rel) or SLOWA_KLUCZA.search(rel):
                    return "sejf konfig/"
                return None
        if re.match(r"^/proc/(?:\d+|self|thread-self)/(?:task/\d+/)?environ$", k):
            return "otoczenie procesu (/proc/…/environ)"
        nazwa = os.path.basename(k.rstrip("\\/")) or k
        if nazwa_poufna(os.path.basename(str(sciezka).rstrip("\\/"))) or (WINDOWS or MACOS) and nazwa_poufna(nazwa):
            return f"plik {os.path.basename(str(sciezka).rstrip(chr(92) + '/'))}"
        return None

    def w_sejfie(self, sciezka: Optional[str]) -> bool:
        """Cel zapisu w miejscu poufnym (sejf, ~/.ssh, ~/.secrets): kopia klucza tam nie wynosi go na zewnątrz."""
        if not sciezka:
            return False
        k = _k(sciezka)
        return any(_wewnatrz(k, s) for s in self.sejfy) or any(_wewnatrz(k, kat) for kat, _ in self.katalogi) \
            or self.poufna(sciezka) is not None

    def zawiera(self, katalog: Optional[str], *, ukryte: bool = True, wyklucz: Iterable[str] = (),
                wyklucz_kat: Iterable[str] = (), tylko: Iterable[str] = ()) -> Optional[str]:
        """Opis miejsca poufnego w drzewie `katalog` (odczyt hurtowy) albo None. `ukryte=False`: pomija pliki
        i katalogi z kropką (rg, search_files); `wyklucz`/`wyklucz_kat`: wzorce nazw wykluczone poleceniem;
        `tylko`: wzorce nazw, do których polecenie się zawęża (grep --include, find -name, file_glob)."""
        if not katalog:
            return None
        # wzorzec ze ścieżką (rsync --exclude config/auth.json, rg -g '!a/*.env') porównujemy po ostatnim składniku
        ostatni = lambda wz: tuple(w.rstrip("/\\").replace("\\", "/").rsplit("/", 1)[-1] or w for w in wz)  # noqa: E731
        wyklucz, wyklucz_kat, tylko = ostatni(wyklucz), ostatni(wyklucz_kat), ostatni(tylko)

        def pominiety(nazwa: str, plik: bool) -> bool:
            if not ukryte and nazwa.startswith("."):
                return True
            if any(fnmatch.fnmatchcase(nazwa, w) for w in (wyklucz if plik else wyklucz_kat)):
                return True
            return plik and bool(tylko) and not any(fnmatch.fnmatchcase(nazwa, w) for w in tylko)

        sam = self.poufna(katalog)
        if sam:
            return sam
        k = _k(katalog)
        for kat, opis in self.znane():
            if kat != k and _wewnatrz(kat, k):
                skl = [c for c in re.split(r"[\\/]+", kat[len(k):]) if c]
                if any(pominiety(c, False) or c in POMIJANE for c in skl):
                    continue
                # treści katalogu poufnego nie przeglądamy (nawet po nazwach): liczy się, czy polecenie go obejmuje
                if os.path.isdir(kat) and (not tylko or any(fnmatch.fnmatchcase(n, w) for w in tylko
                                                            for n in _NAZWY_W_KATALOGACH)):
                    return opis
        klucz = (k, ukryte, wyklucz, wyklucz_kat, tylko)
        teraz = time.monotonic()
        c = self._pamiec.get(klucz)
        if c and teraz - c[0] < SKAN_TTL_S:
            return c[1]
        wynik = self._skanuj(katalog, pominiety)
        self._pamiec[klucz] = (teraz, wynik)
        return wynik

    def znane(self) -> List[Tuple[str, str]]:
        """Katalogi poufne w całości: katalogi domu i sejfy."""
        return self.katalogi + [(s, "sejf konfig/") for s in self.sejfy]

    def _skanuj(self, katalog: str, pominiety: Callable[[str, bool], bool]) -> Optional[str]:
        """Plik o nazwie poufnej w drzewie (BFS, najwyżej SKAN_KATALOGOW katalogów); do katalogów poufnych nie wchodzi."""
        znane = {kat for kat, _ in self.znane()}
        kolejka, widziane = [(katalog, 0)], 0
        while kolejka and widziane < SKAN_KATALOGOW:
            d, gl = kolejka.pop(0)
            widziane += 1
            try:
                with os.scandir(d) as it:
                    wpisy = list(it)
            except OSError:
                continue
            for w in wpisy:
                try:
                    katalog_ = w.is_dir(follow_symlinks=False)
                except OSError:
                    continue
                if katalog_:
                    if gl < SKAN_GLEBOKOSC and w.name not in POMIJANE and not pominiety(w.name, False) \
                            and _k(w.path) not in znane:
                        kolejka.append((w.path, gl + 1))
                elif not pominiety(w.name, True) and nazwa_poufna(w.name):
                    return f"plik {w.name}"
        return None


# nazwy typowe dla katalogów poufnych: zawężenie odczytu hurtowego (grep --include, find -name), które żadnej z nich
# nie obejmuje, nie czyta katalogu poufnego w drzewie
_NAZWY_W_KATALOGACH = ("id_ed25519", "id_rsa", "hosts.yml", "x", "a.env", "jarvo.env", "github-token", "passwd",
                       "login.keyring", "konto.json", "body_token", "klucz.key", "x.txt", "x.json", "sekret")


# ------------------------------------------------------------------------------------------------ wartości z sejfu

ZNACZNIK = "[klucz ukryty: {}]"
UKRYTE = "[klucz ukryty]"
UKRYTE_PO_AWARII = "[ukryte: maskowanie nie powiodło się]"
MIN_DLUGOSC = 12
MAKS_PLIK = 256 * 1024
MAKS_PLIKOW = 400
MAKS_WARTOSCI = 3000
BANALNE = frozenset({"true", "false", "none", "null", "yes", "no", "on", "off", "production", "development",
                     "localhost", "undefined", "changeme", "password", "example", "default"})
_PRZYPISANIE_ENV = re.compile(r"^\s*(?:export\s+)?([A-Za-z_][A-Za-z0-9_.-]*)\s*[=:]\s*(.*?)\s*$")
_ZMIENNA_SEKRETU = re.compile(r"(?:^|_)(?:API_?KEY|TOKEN|SECRET|PASSWORD|PASSWD|PASS|PWD|CREDENTIALS?|AUTH|COOKIE|"
                              r"PRIVATE_KEY|WEBHOOK(?:_URL)?|DSN)(?:_|$)", re.I)
_MODEL = re.compile(r"^[a-z][a-z0-9._-]*/[a-z0-9._:/-]+$")
_URL = re.compile(r"^[a-z][a-z0-9+.-]*://", re.I)
_URL_HASLO = re.compile(r"^[a-z][a-z0-9+.-]*://[^/\s:@]+:([^@/\s]+)@", re.I)
_BINARNE = re.compile(r"\.(?:pem|key|jks|keystore|p12|pfx|db|db-wal|db-shm|keyring|gpg|kdbx|sqlite3?)$|"
                      r"^(?:Cookies|Login Data|Web Data|Local State|state\.db)", re.I)


def wartosc_ok(v: str) -> bool:
    """Wartość, którą maskujemy: co najmniej MIN_DLUGOSC znaków, nie banalna, nie ścieżka, nie adres bez hasła."""
    v = v.strip()
    if len(v) < MIN_DLUGOSC or v.lower() in BANALNE or len(set(v)) < 4:
        return False
    if v[0] in "/~$" or v.startswith(("./", "../")) or re.match(r"^[A-Za-z]:[\\/]", v):
        return False
    if _URL.match(v) and not _URL_HASLO.match(v):
        return False
    if _MODEL.match(v):
        return False
    return "\n" not in v


def _losowa(v: str) -> bool:
    return (len(v) >= 20 and not re.search(r"\s", v) and bool(re.search(r"\d", v)) and bool(re.search(r"[A-Za-z]", v))
            and not _JAWNA.match(v))


# Wartości jawne z plików sejfu (adres e-mail konta floty, adres i port telefonu, domena, data): agent widzi je w
# wynikach narzędzi, bo bez nich nie rozpozna konta ani urządzenia; maskujemy je tylko pod nazwą wyglądającą na klucz.
_JAWNA = re.compile(r"^(?:[\w.+-]+@[\w-]+(?:\.[\w-]+)+|\d{1,3}(?:\.\d{1,3}){3}(?::\d+)?|"
                    r"[a-z0-9-]{1,40}(?:\.[a-z0-9-]{1,40})*\.[a-z]{2,10}(?::\d+)?|\d{4}-\d{2}-\d{2}(?:[T ][\d:.+Z-]*)?)$")
_CZLONY_KLUCZA = frozenset({
    "key", "apikey", "token", "secret", "sekret", "klucz", "password", "passwd", "pass", "pwd", "haslo", "hasło", "cred",
    "creds", "credentials", "auth", "cookie", "cookies", "session", "sid", "bearer", "refresh", "access", "private",
    "priv", "signature", "pin", "otp", "seed", "mnemonic", "phrase", "jwt", "cert", "code", "codes", "kod", "kody",
    "recovery", "webhook", "dsn", "pat"})


def nazwa_klucza(nazwa: str) -> bool:
    """Czy nazwa zmiennej albo pola mówi, że wartość jest kluczem (człony rozdzielone `_`, `-`, `.` i wielką literą)."""
    czlony = re.split(r"[^a-z0-9ąćęłńóśźż]+", re.sub(r"(?<=[a-z0-9])(?=[A-Z])", "_", nazwa).lower())
    return any(c in _CZLONY_KLUCZA or any(s in c for s in ("token", "secret", "sekret", "passw", "apikey", "klucz"))
               for c in czlony)


def _bez_cudzyslowu(v: str) -> str:
    v = v.strip()
    if len(v) >= 2 and v[0] == v[-1] and v[0] in "'\"":
        return v[1:-1]
    return re.sub(r"\s+#.*$", "", v)


def wartosci_z_tekstu(nazwa_pliku: str, tekst: str) -> List[Tuple[str, str]]:
    """(nazwa, wartość) z treści pliku poufnego: env (NAZWA=wartość), JSON (pola z kluczami), YAML, netrc,
    .git-credentials (hasło z adresu) i pliki z jednym tokenem (nazwa = nazwa pliku)."""
    wynik: List[Tuple[str, str]] = []
    t = tekst.lstrip("\ufeff")
    if t.lstrip()[:1] in ("{", "["):
        try:
            dane = json.loads(t)
        except ValueError:
            dane = None
        if dane is not None:
            def chodz(x: Any, klucz: str, gl: int) -> None:
                if gl > 12:
                    return
                if isinstance(x, dict):
                    for kk, vv in x.items():
                        chodz(vv, str(kk), gl + 1)
                elif isinstance(x, list):
                    for vv in x:
                        chodz(vv, klucz, gl + 1)
                elif isinstance(x, str) and (nazwa_klucza(klucz) or _losowa(x)):
                    wynik.append((f"{nazwa_pliku}:{klucz}" if klucz else nazwa_pliku, x))
            chodz(dane, "", 0)
            return [(n, v) for n, v in wynik if wartosc_ok(v)]
    linie = [x for x in t.splitlines() if x.strip() and not x.lstrip().startswith("#")]
    for linia in linie:
        m = _URL_HASLO.match(linia.strip())
        if m:
            wynik.append((nazwa_pliku, m.group(1)))
            continue
        netrc = re.findall(r"\b(?:password|passwd)\s+(\S+)", linia)
        if netrc:
            wynik += [(nazwa_pliku, h) for h in netrc]
            continue
        m = _PRZYPISANIE_ENV.match(linia)
        if m and (m.group(2) or "").strip():
            nazwa, v = m.group(1), _bez_cudzyslowu(m.group(2))
            if nazwa_klucza(nazwa) or _losowa(v):
                wynik.append((nazwa, v))
            continue
        if len(linie) <= 3 and not re.search(r"\s", linia.strip()):
            wynik.append((nazwa_pliku, linia.strip()))
    return [(n, v) for n, v in wynik if wartosc_ok(v)]


def _warianty(v: str) -> Tuple[List[Tuple[str, bool]], List[str]]:
    """([(postać tekstowa, czy bezpieczna w tekście JSON)]: sama, z ucieczkami JSON, URL-encoded; fragmenty base64
    dla trzech przesunięć, w alfabecie zwykłym i URL)."""
    sama_ok = not re.search(r'["\\\x00-\x1f]', v)
    teksty = [(v, sama_ok), (json.dumps(v, ensure_ascii=False)[1:-1], True), (json.dumps(v)[1:-1], True),
              (quote(v, safe=""), True), (quote_plus(v), True)]
    b = v.encode("utf-8")
    b64: List[str] = []
    for o in range(3):
        for kod in (base64.b64encode, base64.urlsafe_b64encode):
            s = kod(b"\0" * o + b).decode("ascii")
            frag = s[-(-8 * o // 6):(8 * (o + len(b))) // 6]
            if len(frag) >= 16:
                b64.append(frag)
    wynik: Dict[str, bool] = {}
    for t, ok in teksty:
        wynik[t] = wynik.get(t, False) or ok
    return list(wynik.items()), list(dict.fromkeys(b64))


def zrodla_domyslne() -> Tuple[List[str], List[str]]:
    """(katalogi przeglądane w głąb, pojedyncze pliki) z wartościami kluczy dla maskowania."""
    korzen = korzen_danych()
    katalogi: List[str] = list(sejfy(korzen))
    pliki: List[str] = []
    for d in domy():
        katalogi += [os.path.join(d, ".secrets"), os.path.join(d, "deploy3"), os.path.join(d, ".agy-konta"),
                     os.path.join(d, ".phoneuse"), os.path.join(d, ".config", "gh"),
                     os.path.join(d, "AppData", "Roaming", "GitHub CLI")]
        pliki += [os.path.join(d, n) for n in (".git-credentials", ".netrc", ".pypirc", ".env")]
        pliki.append(os.path.join(d, ".grok", "auth.json"))
    if korzen:
        pliki += [os.path.join(korzen, ".env"), os.path.join(korzen, "auth.json")]
        profile = os.path.join(korzen, "profiles")
        try:
            for w in os.scandir(profile):
                if w.is_dir():
                    pliki += [os.path.join(w.path, ".env"), os.path.join(w.path, "auth.json")]
        except OSError:
            pass
    return katalogi, pliki


def _podpis(p: str) -> Optional[Tuple[int, int]]:
    try:
        st = os.stat(p)
    except OSError:
        return None
    return st.st_mtime_ns, st.st_size


class Sejf:
    """Wartości kluczy z plików (odświeżane po zmianie mtime albo rozmiaru) i igły do maskowania."""

    def __init__(self, zrodla: Callable[[], Tuple[List[str], List[str]]] = zrodla_domyslne,
                 miejsca: Optional[Callable[[], "Miejsca"]] = None) -> None:
        self.zrodla = zrodla
        self.miejsca = miejsca
        self._zamek = threading.Lock()
        self._katalogi: Dict[str, Tuple[Optional[Tuple[int, int]], List[str], List[str]]] = {}
        self._pliki: Dict[str, Tuple[Optional[Tuple[int, int]], List[Tuple[str, str]]]] = {}
        self._odcisk: Any = None
        self.teksty: List[Tuple[str, str, bool]] = []   # (igła, zamiennik, bezpieczna w JSON), dłuższe najpierw
        self.b64: List[Tuple[str, str]] = []

    def _lista(self, katalog: str, gl: int = 0) -> List[str]:
        """Pliki drzewa (głębokość ≤ 3); listę katalogu odświeża zmiana jego mtime."""
        podpis = _podpis(katalog)
        if podpis is None:
            self._katalogi.pop(katalog, None)
            return []
        c = self._katalogi.get(katalog)
        if not c or c[0] != podpis:
            pliki, podkatalogi = [], []
            try:
                with os.scandir(katalog) as it:
                    for w in it:
                        try:
                            if w.is_dir(follow_symlinks=False):
                                podkatalogi.append(w.path)
                            elif w.is_file():
                                pliki.append(w.path)
                        except OSError:
                            continue
            except OSError:
                pass
            c = (podpis, pliki, podkatalogi)
            self._katalogi[katalog] = c
        wynik = list(c[1])
        if gl < 3:
            for p in c[2]:
                wynik += self._lista(p, gl + 1)
        return wynik

    def _z_pliku(self, p: str) -> List[Tuple[str, str]]:
        podpis = _podpis(p)
        if podpis is None:
            self._pliki.pop(p, None)
            return []
        c = self._pliki.get(p)
        if c and c[0] == podpis:
            return c[1]
        wartosci: List[Tuple[str, str]] = []
        if podpis[1] <= MAKS_PLIK and not _BINARNE.search(os.path.basename(p)):
            try:
                with open(p, "rb") as f:
                    surowe = f.read(MAKS_PLIK + 1)
                if b"\x00" not in surowe[:4096]:
                    wartosci = wartosci_z_tekstu(os.path.basename(p), surowe.decode("utf-8", "replace"))
            except OSError:
                wartosci = []
        self._pliki[p] = (podpis, wartosci)
        return wartosci

    def odswiez(self) -> None:
        with self._zamek:
            katalogi, pliki = self.zrodla()
            m = self.miejsca() if self.miejsca else None
            wszystkie: List[str] = []
            for k in dict.fromkeys(katalogi):
                for p in self._lista(k):
                    if m is None or m.poufna(p):
                        wszystkie.append(p)
            wszystkie += [p for p in dict.fromkeys(pliki) if p not in wszystkie]
            wszystkie = wszystkie[:MAKS_PLIKOW]
            pary: List[Tuple[str, str]] = []
            for p in wszystkie:
                pary += self._z_pliku(p)
            for nazwa, v in os.environ.items():        # klucze, które Hermes wczytał z .env do swojego procesu
                if _ZMIENNA_SEKRETU.search(nazwa) and wartosc_ok(v):
                    pary.append((nazwa, v))
            odcisk = tuple(pary[:MAKS_WARTOSCI])
            if odcisk == self._odcisk:
                return
            self._odcisk = odcisk
            _MASKOWANE.clear()                     # wyniki zamaskowane starym sejfem trzeba sprawdzić od nowa
            teksty: Dict[str, Tuple[str, bool]] = {}
            b64: Dict[str, str] = {}
            for nazwa, v in sorted(odcisk, key=lambda x: -len(x[1])):
                zam = ZNACZNIK.format(re.sub(r"[^\w.:-]", "_", nazwa)[:60])
                t, b = _warianty(v)
                for x, ok in t:
                    teksty.setdefault(x, (zam, ok))
                for x in b:
                    b64.setdefault(x, zam)
            self.teksty = sorted(((x, z, ok) for x, (z, ok) in teksty.items()), key=lambda x: -len(x[0]))
            self.b64 = sorted(b64.items(), key=lambda x: -len(x[0]))


_BIEG_B64 = re.compile(r"[A-Za-z0-9+/_-]{16,}")


def maskuj_wartosci(tekst: str, sejf: Sejf, *, json_tekst: bool = False) -> str:
    """Wartości z sejfu w tekście → [klucz ukryty: NAZWA] (sama, JSON, URL-encoded, fragment base64)."""
    for igla, zam, json_ok in sejf.teksty:
        if json_tekst and not json_ok:
            continue                       # w tekście JSON wartość z cudzysłowem stoi tylko w postaci z ucieczkami
        if igla in tekst:
            tekst = tekst.replace(igla, zam)
    if sejf.b64:
        biegi = "\n".join(set(_BIEG_B64.findall(tekst)))
        if biegi:
            for igla, zam in sejf.b64:
                if igla in biegi:
                    tekst = tekst.replace(igla, zam)
    return tekst


# kopia infra/komputer/zasady.py: SEKRETY (tests/test_zgody_klucze.py pilnuje)
_WZORY_SEKRETOW = [
    r"-----BEGIN [A-Z ]*PRIVATE KEY-----[\s\S]*?(?:-----END [A-Z ]*PRIVATE KEY-----|$)",
    r"sk-(?:ant-|proj-|or-v1-)[A-Za-z0-9_-]{20,}", r"\bsk-[A-Za-z0-9_-]{20,}",
    r"gh[pousr]_[A-Za-z0-9]{30,}", r"github_pat_[A-Za-z0-9_]{30,}", r"glpat-[A-Za-z0-9_-]{20,}",
    r"\bAKIA[0-9A-Z]{16}\b", r"\bASIA[0-9A-Z]{16}\b", r"\bxox[abprs]-[A-Za-z0-9-]{10,}",
    r"\bAIza[0-9A-Za-z_-]{35}\b", r"\bhf_[A-Za-z0-9]{30,}", r"\bnpm_[A-Za-z0-9]{36}\b",
    r"\b(?:rk|sk|pk)_live_[A-Za-z0-9]{20,}", r"\beyJ[A-Za-z0-9_-]{10,}\.eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}",
    r"\b\d{6,12}:AA[A-Za-z0-9_-]{30,}",
]
# te same wzorce osobno, każdy za tanią bramką (napis, bez którego nie pasuje): jedna alternatywa na 200 KB to ~50 ms
_BRAMKI = (("PRIVATE KEY-----",), ("sk-",), ("sk-",), ("ghp_", "gho_", "ghu_", "ghs_", "ghr_"), ("github_pat_",),
           ("glpat-",), ("AKIA",), ("ASIA",), ("xox",), ("AIza",), ("hf_",), ("npm_",), ("_live_",), ("eyJ",), (":AA",))
_SEKRETY_OSOBNO = [(b, re.compile(w)) for b, w in zip(_BRAMKI, _WZORY_SEKRETOW)]
# PEM w tekście JSON kończy się najpóźniej na cudzysłowie napisu
_PEM_JSON = re.compile(r"-----BEGIN [A-Z ]*PRIVATE KEY-----(?:[^\"\\]|\\.)*?(?:-----END [A-Z ]*PRIVATE KEY-----|(?=\"))")
# Bearer/Basic z tokenem, w którym jest cyfra (bez niej to zwykłe zdanie, np. „basic configuration”)
_BEARER = re.compile(r"(?i)\b(bearer|basic)(\s+)(?=[A-Za-z0-9._~+/-]*\d)[A-Za-z0-9._~+/-]{8,}=*")
_HASLO_W_ADRESIE = re.compile(r"(://[^:/\s@\"]+:)[^@/\s\"]+(@)")


def _redakcja_hermesa() -> Optional[Callable[..., str]]:
    try:
        from agent.redact import redact_sensitive_text
    except Exception:  # noqa: BLE001 - bez Hermesa (testy): same wzorce
        return None
    return redact_sensitive_text


_HERMES: List[Optional[Callable[..., str]]] = []
# redact_sensitive_text Hermesa kosztuje ok. 40 ms na 200 KB, a terminal i narzędzia plików Hermes i tak redaguje sam
# (security.redact_secrets, domyślnie włączone), więc dłuższe teksty dostają tylko nasze wzorce z bramkami
HERMES_DO = 64 * 1024


def maskuj_wzorce(tekst: str, *, json_tekst: bool = False) -> str:
    """Wzorce znanych kluczy: redact_sensitive_text Hermesa (gdy jest), SEKRETY, Bearer/Basic, hasło w adresie."""
    if not _HERMES:
        _HERMES.append(_redakcja_hermesa())
    if _HERMES[0] is not None and not json_tekst and len(tekst) <= HERMES_DO:
        try:
            tekst = _HERMES[0](tekst, force=True, code_file=True, redact_url_credentials=True)
        except Exception as e:  # noqa: BLE001 - redakcja Hermesa zawiodła: zostają nasze wzorce
            logger.debug("jarvo-zgody: redact_sensitive_text: %s", type(e).__name__)
    for bramki, wzor in _SEKRETY_OSOBNO:
        if any(b in tekst for b in bramki):
            tekst = (_PEM_JSON if json_tekst and bramki[0] == "PRIVATE KEY-----" else wzor).sub(UKRYTE, tekst)
    if "earer" in tekst or "EARER" in tekst or "asic" in tekst or "ASIC" in tekst:
        tekst = _BEARER.sub(lambda m: f"{m.group(1)}{m.group(2)}{UKRYTE}", tekst)
    if "://" in tekst:
        tekst = _HASLO_W_ADRESIE.sub(lambda m: f"{m.group(1)}{UKRYTE}{m.group(2)}", tekst)
    return tekst


# ------------------------------------------------------------------------------------------------ maskowanie wyników

_SEJF: List[Sejf] = []


def sejf() -> Sejf:
    if not _SEJF:
        _SEJF.append(Sejf(miejsca=lambda: Miejsca(domy(), sejfy())))
    return _SEJF[0]


def _dane_obrazu(t: str) -> bool:
    return t.startswith("data:") and ";base64," in t[:80]


_MASKOWANE: "collections.deque[int]" = collections.deque(maxlen=64)   # skróty wyników już zamaskowanych (middleware)


def maskuj_tekst(tekst: str, s: Optional[Sejf] = None) -> str:
    """Tekst wyniku bez wartości kluczy i bez znanych wzorców; tekst JSON zostaje poprawnym JSON-em. Nigdy nie rzuca:
    po awarii maskowania cały tekst znika, a oryginał nie wraca."""
    if not tekst or _dane_obrazu(tekst):
        return tekst
    s = s or sejf()
    _odswiez(s)                            # przed pamięcią zamaskowanych wyników: nowy klucz w sejfie ją czyści
    if hash(tekst) in _MASKOWANE:
        return tekst                       # ten sam wynik przeszedł już przez middleware
    try:
        wynik = _maskuj_napis(tekst, s, _z_json(tekst))
    except Exception as e:  # noqa: BLE001
        return _awaria(e)
    if wynik != tekst:
        _MASKOWANE.append(hash(wynik))
    return wynik


def _odswiez(s: Sejf) -> None:
    try:
        s.odswiez()
    except Exception as e:  # noqa: BLE001 - zostają wartości wczytane wcześniej i wzorce
        logger.warning("jarvo-zgody: sejf kluczy nieczytelny (%s); zostają wczytane wartości i wzorce", type(e).__name__)


def _awaria(e: Exception) -> str:
    logger.warning("jarvo-zgody: maskowanie nie powiodło się (%s); ukrywam cały napis", type(e).__name__)
    return UKRYTE_PO_AWARII


def _z_json(tekst: str) -> Any:
    if tekst.lstrip()[:1] not in ("{", "["):
        return None
    try:
        return json.loads(tekst)
    except (ValueError, RecursionError):   # nie JSON albo zagnieżdżony głębiej, niż czyta json: maskujemy jak zwykły tekst
        return None


def _maskuj_napis(tekst: str, s: Sejf, dane: Any) -> str:
    """`dane` = odczytany JSON z `tekst` albo None, gdy to zwykły tekst."""
    if dane is None:
        return maskuj_wzorce(maskuj_wartosci(tekst, s))
    if ";base64," not in tekst:
        wynik = maskuj_wzorce(maskuj_wartosci(tekst, s, json_tekst=True), json_tekst=True)
        if wynik == tekst or _z_json(wynik) is not None:
            return wynik
        # zamiana rozbiła strukturę: maskujemy każdy napis osobno. Tak samo, gdy w JSON-ie jest obraz, bo wzorce
        # mogłyby trafić w jego dane
    nowy = _maskuj_strukture(dane, s)
    return tekst if nowy == dane else json.dumps(nowy, ensure_ascii=False)


def _maskuj_strukture(x: Any, s: Sejf) -> Any:
    """Słownik albo lista z zamaskowanym każdym napisem, bez granicy głębokości (stos zamiast rekurencji). Napis, którego
    maskowanie zawiodło, znika; obrazy, bajty i liczby bez zmian. Klucze słownika maskujemy tak samo jak wartości."""
    def napis(t: str) -> str:
        if _dane_obrazu(t):
            return t
        try:
            return maskuj_wzorce(maskuj_wartosci(t, s))
        except Exception as e:  # noqa: BLE001
            return _awaria(e)

    korzen: List[Any] = [None]
    stos: List[Tuple[Any, Any, Any]] = [(korzen, 0, x)]
    gotowe: Dict[int, Any] = {}            # kontener oglądany drugi raz (wspólny albo w pętli) ma już swoją kopię
    krotki: List[Tuple[Any, Any, List[Any]]] = []
    while stos:
        cel, miejsce, v = stos.pop()
        if isinstance(v, str):
            cel[miejsce] = napis(v)
        elif isinstance(v, dict) and not (v.get("type") in ("image_url", "image", "input_image") and "text" not in v):
            nowy = gotowe.get(id(v))
            if nowy is None:
                nowy = gotowe[id(v)] = {}
                for k, w in v.items():
                    nk = napis(k) if isinstance(k, str) and len(k) >= MIN_DLUGOSC else k
                    while nk in nowy:      # dwa klucze o tej samej masce: żadna wartość nie ginie
                        nk = f"{nk}'"
                    nowy[nk] = None
                    stos.append((nowy, nk, w))
            cel[miejsce] = nowy
        elif isinstance(v, (list, tuple)):
            nowy = gotowe.get(id(v))
            if nowy is None:
                nowy = gotowe[id(v)] = [None] * len(v)
                stos += [(nowy, i, w) for i, w in enumerate(v)]
            cel[miejsce] = nowy
            if isinstance(v, tuple):
                krotki.append((cel, miejsce, nowy))
        else:
            cel[miejsce] = v
    for cel, miejsce, nowy in reversed(krotki):
        cel[miejsce] = tuple(nowy)
    return korzen[0]


def maskuj_wynik(wynik: Any) -> Any:
    """Wynik narzędzia (napis, koperta _multimodal, lista części) z zamaskowanymi tekstami; obrazy i bajty bez zmian.
    Nigdy nie rzuca i nigdy nie oddaje napisu, którego nie sprawdziła."""
    if isinstance(wynik, str):
        return maskuj_tekst(wynik)
    if not isinstance(wynik, (dict, list, tuple)):
        return wynik
    try:
        s = sejf()
        _odswiez(s)
        return _maskuj_strukture(wynik, s)
    except Exception as e:  # noqa: BLE001
        return _awaria(e)


def hak_wyniku(tool_name: str = "", result: Any = None, **_kw: Any) -> Optional[str]:
    """Hak transform_tool_result: zamaskowany wynik albo None (bez zmian, wtedy inne wtyczki mogą dopisać swoje)."""
    if not isinstance(result, str) or not result:
        return None
    nowy = maskuj_wynik(result)
    return nowy if isinstance(nowy, str) and nowy != result else None


def hak_terminala(command: str = "", output: Any = None, **_kw: Any) -> Optional[str]:
    """Hak transform_terminal_output (terminal i procesy w tle): zamaskowane wyjście albo None."""
    if not isinstance(output, str) or not output:
        return None
    nowy = maskuj_wynik(output)
    return nowy if isinstance(nowy, str) and nowy != output else None


def middleware(*, tool_name: str = "", args: Any = None, next_call: Callable[..., Any], **_kw: Any) -> Any:
    """Middleware tool_execution: maskuje wynik, zanim zobaczą go haki transform_tool_result innych wtyczek
    (Hermes bierze pierwszy napis z haków, a wtyczki wczytuje alfabetycznie, więc jarvo-zgody jest po jarvo-wiedza)."""
    return maskuj_wynik(next_call(args))
