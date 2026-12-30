"""`jarvo skrypt piaskownica`: polecenie albo cały Jarvo na świeżej, lekkiej kopii danych, która po końcu znika.

Izolacja jest z jądra (bubblewrap), nie z umowy ani ze zmiennej HOME: w piaskownicy cały dysk jest tylko do odczytu,
a na ścieżkach danych i stanu Jarva leży kopia, więc konfiguracja z bezwzględnymi ścieżkami działa bez zmian, a żywe
dane są poza zasięgiem. Procesy z zewnątrz są niewidoczne. Sieć jest odcięta (także porty żywego Jarva i telefony);
wychodzą tylko połączenia HTTPS do dostawców modeli, przez pośrednika na zewnątrz. Telegram, poczta, publikacja
i kanban prawdziwej floty nie mają więc drogi. Gniazda plikowe działających programów (np. stałe połączenie ssh)
są zasłonięte, bo dysk tylko do odczytu nie zabrania się z nimi połączyć.

Plików z poświadczeniami piaskownica nie czyta ani nie kopiuje: podpina żywe pliki w te same miejsca, tylko do
odczytu. Wyjątkiem jest magazyn logowań Hermesa: odnowiony token musi trafić do żywego pliku (pod tą samą blokadą),
bo dostawca unieważnia poprzedni i żywy Jarvo straciłby konto.

Kopia leży w /var/tmp pod blokadą katalogu. Po przerwaniu procesu następne uruchomienie rozpoznaje wyłącznie
własne, oznaczone kopie jednorazowe. Stały wzorzec z --czysto nigdy nie trafia do tego sprzątania.
"""
from __future__ import annotations

import collections
import contextlib
import json
import os
import re
import shutil
import socket
import sqlite3
import stat
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path, PurePosixPath
from typing import Callable, Iterator

from . import angielski, instalator, proces, przenosne, przyrost, srodowisko
from . import piaskownica_srodek as srodek
from .sciezki import LINUX, Uklad

KATALOG = Path("/var/tmp")
PRZEDROSTEK = "jarvo-piaskownica-"
MAKS_PLIK = 50 << 20
POMOC = """Polecenie albo cały Jarvo na świeżej kopii danych, która po końcu znika (też po Ctrl+C). Tylko Linux z bubblewrap.

    jarvo skrypt piaskownica -- jarvo-model -m deepseek/deepseek-v4.1-flash "Ile to 2+2?"
    jarvo skrypt piaskownica --serwis 19119                       cały Jarvo, panel na http://127.0.0.1:19119/jarvo, do Ctrl+C
    jarvo skrypt piaskownica --serwis 19119 -- python3 test.py    to samo, ale kończy się razem z poleceniem

  --serwis PORT     uruchom usługi Jarva i wystaw panel na tym porcie (polecenie czeka, aż panel odpowie)
  --historia        skopiuj też sesje Hermesa i rozmowy panelu (domyślnie historia jest pusta)
  --zapis KATALOG   katalog spoza Jarva, do którego wolno pisać, np. na wyniki (można kilka)
  --host NAZWA      dodatkowy serwer HTTPS dostępny z piaskownicy (można kilka)
  --port PORT       usługa z tego komputera (127.0.0.1:PORT) widoczna w piaskownicy pod tym samym adresem (można kilka)
  --czysto KATALOG  zamiast kopii Twoich danych świeża flota z kodu Jarva, bez Twojego katalogu domowego; KATALOG trzyma
                    ją między uruchomieniami (pierwszy raz i po aktualizacji budowa trwa kilka minut)
  --kontrola        na końcu pokaż, co polecenie zostawiło w kopii danych (jak `jarvo skrypt przyrost`)

W piaskownicy: dysk tylko do odczytu, /tmp puste, pusta tablica kart, żadnych rutyn, sieć tylko do dostawców modeli.
Kod wyjścia jest kodem polecenia.
"""
POMOC_EN = """A command or the whole Jarvo on a fresh copy of the data that disappears at the end (also after Ctrl+C). Linux with bubblewrap only.

    jarvo skrypt piaskownica -- jarvo-model -m deepseek/deepseek-v4.1-flash "What is 2+2?"
    jarvo skrypt piaskownica --serwis 19119                       the whole Jarvo, panel at http://127.0.0.1:19119/jarvo, until Ctrl+C
    jarvo skrypt piaskownica --serwis 19119 -- python3 test.py    the same, but it ends together with the command

  --serwis PORT     start Jarvo's services and show the panel on this port (the command waits until the panel answers)
  --historia        copy the Hermes sessions and panel chats too (by default the history is empty)
  --zapis FOLDER    a folder outside Jarvo that may be written to, e.g. for results (repeatable)
  --host NAME       one more HTTPS server reachable from the sandbox (repeatable)
  --port PORT       a service of this computer (127.0.0.1:PORT) visible in the sandbox at the same address (repeatable)
  --czysto FOLDER   a fresh team built from Jarvo's code instead of a copy of your data, without your home folder; FOLDER
                    keeps it between runs (the first run and the first one after an update build for a few minutes)
  --kontrola        at the end show what the command left in the copy of the data (like `jarvo skrypt przyrost`)

In the sandbox: read-only disk, empty /tmp, empty card board, no routines, network only to model providers.
The exit code is the command's exit code.
"""

# Dostawcy modeli: nazwa albo jej poddomeny. `googleapis.com` tylko z adresami modeli, bo tam jest też Gmail.
DOSTAWCY = ("ai-gateway.vercel.sh", "aiplatform.googleapis.com", "anthropic.com", "auth.openai.com", "chatgpt.com",
            "claude.ai", "cloudcode-pa.googleapis.com", "commandcode.ai", "dashscope.aliyuncs.com", "deepinfra.com",
            "deepseek.com", "fireworks.ai", "generativelanguage.googleapis.com", "groq.com",
            "integrate.api.nvidia.com", "minimax.io", "mistral.ai", "models.dev", "moonshot.ai", "nousresearch.com",
            "oauth2.googleapis.com", "openai.com", "opencode.ai", "openrouter.ai", "router.huggingface.co", "x.ai",
            "z.ai")
# Katalogi korzenia danych i każdego profilu, które w kopii są puste: cache, dzienniki, praca, kolejki, rutyny
# i tablica kart prawdziwej floty
PUSTE_PROFILU = frozenset((
    "audio_cache", "backups", "cache", "cron", "gateway", "home", "hook_outputs", "image_cache", "kanban", "logs",
    "lsp", "pairing", "pending", "pending_messages", "platforms", "przegladarka", "runtime", "sandboxes", "sessions",
    "state", "terminal-sessions", "vault", "worker-outboxes", "workspace"))
# To samo w `<dane>/jarvo`; `state/…` to praca w toku, której kopia nie powinna podjąć
PUSTE_JARVO = frozenset((
    "cache", "inbox", "komputer", "konfig", "missions", "muzyka", "state/edytor", "state/ostrozna",
    "state/wiedza-bufor", "tmp", "trash", "wejscie", "workspaces"))
PODPIETE_JARVO = frozenset(("models", "narzedzia"))        # duże, tylko do odczytu, bez kopiowania
# Bazy z historią i kolejkami: kopia zaczyna od pustych, a sesje i rozmowy dokłada `--historia`
BAZY_HISTORII = frozenset(("state.db", "rozmowy.db"))
BAZY_KOLEJEK = frozenset(("kanban.db", "response_store.db", "runs_idempotency.db"))
STANY_KONCOWE = ("gotowe", "blad", "zatrzymane", "przerwane", "zgubione", "anulowane", "wlaczony")   # hq/plugin/przebiegi.py
LOGOWANIA = frozenset(("auth.json", "auth.lock"))
KLUCZE = frozenset((".env", ".jarvo-shared-keys.json", "body_token", "adbkey"))
KLUCZ = re.compile(r"\.(?:env|token|pem|key|klucz|jks|keystore|p12|pfx)$", re.I)
# kopie kluczy (`.env.bak-…`), pliki boczne baz, blokady i znaczniki żywych procesów
ZBEDNE = re.compile(r"^(?:\.env|auth\.json|\.jarvo-shared-keys\.json).|\.bak|\.tmp|-wal|-shm|\.pid|\.lock|\.zamek$")
CHWILOWE = frozenset((".disk_reserve", "processes.json", "gateway_state.json"))
# stan nadzorcy opisuje żywe procesy, jego klucz otwiera żywe gniazdo, a znacznik `jarvo down` zatrzymałby kopię
STAN_ZYWY = ("nadzorca", "gateway-locks", "telefon-zadania", "zatrzymany", "komputer")
# zmienne, przez które polecenie byłoby dalszym ciągiem sesji albo karty, z której je uruchomiono, albo dostałoby
# drogę do żywych usług
ZMIENNE_SESJI = ("HERMES_KANBAN_", "HERMES_SESSION_", "JARVO_SKRZYNKA_", "PI_TOOL_BRIDGE", "DBUS_", "SSH_AUTH",
                 "INVOCATION_ID", "NOTIFY_SOCKET", "LISTEN_")


class BladPiaskownicy(Exception):
    def __init__(self, pl: str, en: str):
        super().__init__(pl)
        self.pl, self.en = pl, en

    def __str__(self) -> str:
        return _w_jezyku(self.pl, self.en)


def _w_jezyku(pl: str, en: str) -> str:
    return en if angielski.jezyk() == "en" else pl


def _powiedz(pl: str, en: str) -> None:
    print("piaskownica: " + _w_jezyku(pl, en), file=sys.stderr, flush=True)


# ---------------------------------------------------------------- opcje

class Opcje:
    def __init__(self, argv: list[str]):
        self.historia = self.kontrola = self.pomoc = False
        self.serwis: int | None = None
        self.hosty: list[str] = []
        self.porty: list[int] = []
        self.zapis: list[Path] = []
        self.czysto: Path | None = None
        self.polecenie: list[str] = []
        i = iter(argv)

        def wartosc(a: str) -> str:
            w = next(i, None)
            if w is None:
                raise BladPiaskownicy(f"{a}: brak wartości", f"{a}: a value is missing")
            return w

        def port(a: str, od: int) -> int:
            w = wartosc(a)
            if not (w.isascii() and w.isdigit() and od <= int(w) <= 65535):
                raise BladPiaskownicy(f"{a} {w}: potrzebny numer portu od {od} do 65535",
                                      f"{a} {w}: a port number from {od} to 65535 is needed")
            return int(w)

        for a in i:
            if a in ("-h", "--help"):
                self.pomoc = True
                return
            if a == "--historia":
                self.historia = True
            elif a == "--kontrola":
                self.kontrola = True
            elif a == "--serwis":
                self.serwis = port(a, 1024)
            elif a == "--port":
                self.porty.append(port(a, 1))
            elif a == "--host":
                self.hosty.append(wartosc(a).lower())
            elif a == "--czysto":
                self.czysto = Path(os.path.abspath(wartosc(a)))
            elif a == "--zapis":
                w = wartosc(a)
                p = Path(os.path.realpath(w))
                if not p.is_dir():
                    raise BladPiaskownicy(f"--zapis {w}: nie ma takiego katalogu", f"--zapis {w}: there is no such folder")
                self.zapis.append(p)
            elif a == "--":
                self.polecenie = list(i)
            else:
                raise BladPiaskownicy(f"nieznana opcja {a} (polecenie podaj po --)",
                                      f"unknown option {a} (give the command after --)")
        if not self.polecenie and self.serwis is None:
            raise BladPiaskownicy("podaj polecenie po -- albo --serwis PORT (--help)",
                                  "give a command after -- or --serwis PORT (--help)")
        zajete = {srodek.PORT_WYJSCIA}
        for p in (*self.porty, *([self.serwis] if self.serwis else [])):
            if p in zajete:
                raise BladPiaskownicy(f"port {p} jest już zajęty w piaskownicy", f"port {p} is already used in the sandbox")
            zajete.add(p)


def _bez_zywych(o: Opcje, u: Uklad) -> None:
    for p in o.zapis:
        _poza_instalacja(u, p, "--zapis")


def _poza_instalacja(u: Uklad, p: Path, opcja: str) -> None:
    p = Path(os.path.realpath(p))
    for k in (u.root, u.dane, u.stan, u.logi, u.cache, u.program, u.build):
        k = Path(os.path.realpath(k))
        if p.is_relative_to(k) or k.is_relative_to(p):
            raise BladPiaskownicy(f"{opcja} {p}: ten katalog zawiera pliki Jarva ({k}); podaj inny",
                                  f"{opcja} {p}: this folder holds Jarvo's files ({k}); give another one")


# ---------------------------------------------------------------- kopia danych

KOPIUJ, BAZA, PUSTY, PODEPNIJ, KLUCZ_RO, KLUCZ_RW, POMIN = (
    "kopiuj", "baza", "pusty", "podepnij", "klucz", "logowanie", "pomin")


def los(rel: PurePosixPath, katalog: bool, historia: bool) -> str:
    """Co zrobić ze ścieżką `rel` (względem `<dane>`)."""
    czesci = rel.parts
    if katalog:
        w_profilu = czesci[2:] if czesci[0] == "profiles" else czesci
        w_jarvo = "/".join(czesci[1:]) if czesci[0] == "jarvo" else ""
        if czesci[0] == "profiles" and len(czesci) == 2 and rel.name.startswith("."):
            return POMIN                                  # `.usuniete`: profile w koszu
        if len(w_profilu) == 1 and w_profilu[0] in PUSTE_PROFILU or w_jarvo in PUSTE_JARVO:
            return PUSTY
        return PODEPNIJ if w_jarvo in PODPIETE_JARVO else KOPIUJ
    nazwa = rel.name
    if nazwa in LOGOWANIA:
        return KLUCZ_RW
    if nazwa in KLUCZE or KLUCZ.search(nazwa):
        return KLUCZ_RO
    if nazwa in CHWILOWE or ZBEDNE.search(nazwa):
        return POMIN
    if nazwa.endswith((".db", ".sqlite", ".sqlite3")):
        return POMIN if nazwa in BAZY_KOLEJEK or (not historia and nazwa in BAZY_HISTORII) else BAZA
    return KOPIUJ


def los_stanu(rel: PurePosixPath, _katalog: bool) -> str:
    """`<stan>`: ustawienia instalacji bez żywych procesów i bez kluczy."""
    zbedny = rel.parts[0].startswith(STAN_ZYWY) or ".lock" in rel.name or rel.name in KLUCZE or KLUCZ.search(rel.name)
    return POMIN if zbedny else KOPIUJ


class Kopia:
    def __init__(self) -> None:
        self.bajty = self.pliki = 0
        self.za_duze: list[str] = []
        self.podpiecia: list[tuple[Path, PurePosixPath, bool]] = []   # żywa ścieżka, miejsce w <dane>, z zapisem


def _kopiuj_baze(z: Path, na: Path) -> None:
    """Spójna kopia razem z WAL, bez żadnego zapisu w żywej bazie."""
    try:
        with contextlib.closing(sqlite3.connect(f"{z.absolute().as_uri()}?mode=ro", uri=True, timeout=10)) as zrodlo, \
                contextlib.closing(sqlite3.connect(na)) as cel:
            zrodlo.backup(cel)
    except sqlite3.Error as e:
        raise BladPiaskownicy(f"nie kopiuję bazy {z}: {e}", f"cannot copy the database {z}: {e}") from None


def _sqlite(p: Path) -> bool:
    with p.open("rb") as f:
        return f.read(16) == b"SQLite format 3\0"


def kopiuj(z: Path, na: Path, k: Kopia, co: Callable[[PurePosixPath, bool], str],
           rel: PurePosixPath = PurePosixPath()) -> None:
    """Kopiuje drzewo `z` do `na` według `co`. Plik, który zniknął w trakcie (żywy Jarvo pracuje), pomija."""
    na.mkdir(mode=0o700, parents=True, exist_ok=True)
    with os.scandir(z) as it:
        wpisy = list(it)
    for e in wpisy:
        zrodlo, cel, r = Path(e.path), na / e.name, rel / e.name
        try:
            meta = e.stat(follow_symlinks=False)
            katalog = e.is_dir()                          # dowiązanie do katalogu ma los katalogu
            wybor = co(r, katalog)
            if wybor == POMIN:
                continue
            if wybor == PUSTY:
                cel.mkdir(mode=0o700)
            elif stat.S_ISLNK(meta.st_mode):
                cel.symlink_to(os.readlink(zrodlo))       # klucz za dowiązaniem zostaje tam, gdzie leży
            elif katalog and wybor == KOPIUJ:
                kopiuj(zrodlo, cel, k, co, r)
            elif katalog:
                cel.mkdir(mode=0o700)
                k.podpiecia.append((zrodlo, r, False))
            elif not stat.S_ISREG(meta.st_mode):
                continue                                  # gniazda i kolejki żywych programów
            elif wybor in (KLUCZ_RO, KLUCZ_RW):
                cel.touch(mode=0o600)
                k.podpiecia.append((zrodlo, r, wybor == KLUCZ_RW))
            elif meta.st_size > MAKS_PLIK and e.name not in BAZY_HISTORII:
                k.za_duze.append(str(r))
            else:
                if wybor == BAZA and _sqlite(zrodlo):
                    _kopiuj_baze(zrodlo, cel)
                else:                                     # z czasem pliku: indeks i lustro pamięci po nim poznają zmianę
                    shutil.copy2(zrodlo, cel)
                k.pliki += 1
                k.bajty += meta.st_size
        except FileNotFoundError:
            continue


def przerwij_tury(rozmowy: Path) -> None:
    """Tury, które w chwili kopii trwały u żywego Jarva, w kopii są przerwane: piaskownica nie wykona ich drugi raz."""
    if not rozmowy.is_file():
        return
    try:
        with contextlib.closing(sqlite3.connect(rozmowy)) as db, db:
            db.execute("UPDATE przebiegi SET stan = 'przerwane' WHERE stan NOT IN "
                       f"({', '.join('?' * len(STANY_KONCOWE))})", STANY_KONCOWE)
    except sqlite3.Error as e:
        raise BladPiaskownicy(f"kopia {rozmowy.name}: {e}", f"the copy of {rozmowy.name}: {e}") from None


# ---------------------------------------------------------------- miejsce kopii

def _skasuj(p: Path) -> None:
    """Ponawia, bo ostatnie procesy piaskownicy mogły jeszcze dopisać plik, a katalog bez praw dostaje je po drodze."""
    def odblokuj(_funkcja, sciezka, _blad):
        for s in (os.path.dirname(sciezka), sciezka):
            with contextlib.suppress(OSError):
                if Path(s).is_relative_to(p) and not os.path.islink(s):
                    os.chmod(s, 0o700)
    for _ in range(20):
        with contextlib.suppress(OSError):
            shutil.rmtree(p, onexc=odblokuj)
        if not os.path.lexists(p):
            return
        time.sleep(0.1)
    _powiedz(f"nie skasowałem {p}; zrobi to następne uruchomienie", f"could not delete {p}; the next run will")


@contextlib.contextmanager
def _blokada(katalog: Path, rodzaj: str, *, czekaj: bool = False) -> Iterator[Path]:
    """Linux: blokada samego katalogu, także przy oglądaniu cudzych plików nic nie tworzymy."""
    import fcntl

    fd = os.open(katalog, os.O_DIRECTORY | os.O_NOFOLLOW | os.O_RDONLY)
    try:
        meta = os.fstat(fd)
        if meta.st_uid != os.geteuid() or meta.st_mode & 0o022:
            raise PermissionError(katalog)
        fcntl.flock(fd, fcntl.LOCK_EX | (0 if czekaj else fcntl.LOCK_NB))
        if not os.path.samestat(meta, katalog.lstat()):
            raise FileNotFoundError(katalog)
        yield katalog / f".jarvo-{rodzaj}-v1-{meta.st_dev}-{meta.st_ino}"
    finally:
        os.close(fd)


def _oznaczony(znak: Path) -> bool:
    try:
        kat = znak.parent.lstat()
        if not stat.S_ISDIR(kat.st_mode) or not znak.name.endswith(f"-{kat.st_dev}-{kat.st_ino}"):
            return False
        meta = znak.lstat()
    except FileNotFoundError:
        return False
    return stat.S_ISREG(meta.st_mode) and meta.st_uid == os.geteuid() and meta.st_nlink == 1 and meta.st_size == 0


@contextlib.contextmanager
def _miejsce() -> Iterator[Path]:
    katalog = Path(tempfile.mkdtemp(prefix=PRZEDROSTEK, dir=KATALOG))
    with _blokada(katalog, "kopia", czekaj=True) as znak:
        znak.touch(mode=0o600, exist_ok=False)
        try:
            yield katalog
        finally:
            if _oznaczony(znak):
                _skasuj(katalog)


def posprzataj_porzucone() -> None:
    """Sama nazwa, plik zamka ani jego brak nie dowodzą, że to nasza tymczasowa kopia."""
    for p in KATALOG.glob(f"{PRZEDROSTEK}*"):
        with contextlib.suppress(OSError):  # obcy, zajęty lub przeniesiony katalog
            with _blokada(p, "kopia") as znak:
                if _oznaczony(znak):
                    _skasuj(p)


# ---------------------------------------------------------------- sieć

def dozwolony(host: str, dodatkowe: list[str]) -> bool:
    host = host.rstrip(".").lower()
    return any(host == d or host.endswith(f".{d}") for d in (*DOSTAWCY, *dodatkowe) if d)


def wyjscie(klient: socket.socket, dodatkowe: list[str], odmowy: collections.Counter, zamek: threading.Lock) -> None:
    """Jedno połączenie pośrednika: `CONNECT host:443` do dostawcy modeli, wszystko inne 403."""
    naglowek = b""
    try:
        klient.settimeout(30)
        while not naglowek.endswith(b"\r\n\r\n"):        # po bajcie: dalej idzie już TLS klienta
            bajt = klient.recv(1)
            if not bajt or len(naglowek) > 16_384:
                klient.close()
                return
            naglowek += bajt
        metoda, adres = (naglowek.decode("latin-1").split() + ["", ""])[:2]
        host, _, port = adres.rpartition(":")
        if metoda != "CONNECT" or port != "443" or not dozwolony(host, dodatkowe):
            with zamek:
                odmowy[adres.split("://")[-1].split("/")[0]] += 1
            klient.sendall(b"HTTP/1.1 403 Piaskownica\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            klient.close()
            return
        try:
            serwer = socket.create_connection((host, 443), timeout=30)
        except OSError:
            klient.sendall(b"HTTP/1.1 502 Brak polaczenia\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            klient.close()
            return
        serwer.settimeout(None)
        klient.settimeout(None)
        klient.sendall(b"HTTP/1.1 200 OK\r\n\r\n")
    except OSError:
        klient.close()
        return
    srodek.polacz(klient, serwer)


# ---------------------------------------------------------------- bubblewrap

def _bwrap() -> str:
    program = shutil.which("bwrap")
    if program is None:
        raise BladPiaskownicy("brak programu bwrap (pakiet bubblewrap)", "bwrap is missing (package bubblewrap)")
    return program


def _nakladka_programu(bwrap: str, program: Path) -> list[str]:
    """Programy bez kopiowania; to, co proces do nich dopisze, zostaje w pamięci piaskownicy. Bubblewrap sprzed 0.11
    nie ma nakładek: tam programy są tylko do odczytu."""
    opcje = subprocess.run([bwrap, "--help"], capture_output=True, text=True, errors="replace", timeout=30)
    if "--tmp-overlay" in opcje.stdout + opcje.stderr:
        return ["--overlay-src", str(program), "--tmp-overlay", str(program)]
    return ["--ro-bind", str(program), str(program)]


def _python(u: Uklad, zasloniete: list[Path]) -> tuple[str, list[str]]:
    """Python tego polecenia bez venvu i podpięcie jego katalogu, gdy piaskownica go zasłania."""
    program, katalog = os.path.realpath(sys.executable), Path(os.path.realpath(sys.base_prefix))
    w_programie = katalog.is_relative_to(os.path.realpath(u.program))
    if not w_programie and any(katalog.is_relative_to(z) for z in zasloniete):
        return program, ["--ro-bind", str(katalog), str(katalog)]
    return program, []


def gniazda_zywe(zasloniete: list[Path]) -> list[str]:
    """Gniazda plikowe działających programów poza `zasloniete`, z którymi dałoby się połączyć mimo dysku tylko do
    odczytu (jądro nie liczy tego za zapis, a odcięta sieć obejmuje tylko gniazda bez pliku)."""
    wynik = set()
    for linia in Path("/proc/net/unix").read_text(encoding="utf-8", errors="surrogateescape").splitlines()[1:]:
        pola = linia.split(maxsplit=7)
        if len(pola) == 8 and pola[7].startswith("/"):
            p = os.path.realpath(pola[7])
            with contextlib.suppress(OSError):
                if stat.S_ISSOCK(os.stat(p).st_mode) and os.access(p, os.W_OK) \
                        and not any(Path(p).is_relative_to(z) for z in zasloniete):
                    wynik.add(p)
    return sorted(wynik)


def _zaslon_dom(u: Uklad) -> list[Path]:
    """Czysta piaskownica nie widzi żadnego pliku użytkownika: katalog domowy i korzeń instalacji są puste."""
    dom, root = Path(os.path.realpath(Path.home())), Path(os.path.realpath(u.root))
    return [dom] if root.is_relative_to(dom) else [dom, root]


def argumenty_bwrap(bwrap: str, u: Uklad, m: Path, kopia: Kopia, o: Opcje, baza: Uklad | None) -> list[str]:
    def cel(p: Path) -> str:                             # podpięcie na dowiązaniu trafiłoby poza piaskownicę
        return os.path.realpath(p)
    puste = [Path("/tmp"), Path("/var/tmp"), Path("/run")]
    a = ["--ro-bind", "/", "/", "--dev", "/dev", "--proc", "/proc"]
    for p in puste:
        a += ["--tmpfs", str(p)]
    a += ["--perms", "0700", "--dir", f"/run/user/{os.getuid()}"]
    zasloniete = puste + (_zaslon_dom(u) if baza else [])
    for p in zasloniete[len(puste):]:
        a += ["--tmpfs", str(p)]
    kopie = [(m / nazwa, k) for nazwa, k in (("dane", u.dane), ("stan", u.stan), ("logi", u.logi), ("cache", u.cache))
             if k.is_dir() or baza]
    if baza:
        a += ["--ro-bind", str(baza.build), cel(u.build)]
    if u.program.is_dir():
        a += _nakladka_programu(bwrap, Path(cel(u.program)))
    python, podpiecie = _python(u, zasloniete)
    a += podpiecie
    for z, k in kopie:
        a += ["--bind", str(z), cel(k)]
    for p, r, zapis in kopia.podpiecia:
        a += ["--bind" if zapis else "--ro-bind", str(p), str(Path(cel(u.dane)) / r)]
    for p in o.zapis:
        a += ["--bind", str(p), str(p)]
    a += ["--bind", str(m / "gniazda"), str(m / "gniazda")]
    for p in gniazda_zywe([*zasloniete, *(Path(cel(k)) for _z, k in kopie)]):
        a += ["--ro-bind", "/dev/null", p]
    a += ["--unshare-net", "--unshare-pid", "--unshare-ipc", "--die-with-parent", "--"]
    plan = {"gniazda": str(m / "gniazda"), "porty": o.porty, "panel": o.serwis,
            "serwis": instalator.polecenie_jarva(u, "serwis", "--wznow"),
            "napisy": {"koniec": _w_jezyku("usługi Jarva zakończyły się przy starcie (kod {kod})",
                                           "Jarvo's services stopped while starting (code {kod})"),
                       "cisza": _w_jezyku("panel nie odpowiedział w {s} s", "the panel did not answer within {s} s")}}
    return [*a, python, "-I", "-X", "utf8", str(m / "gniazda" / "srodek.py"), json.dumps(plan), *o.polecenie]


def _env_czyste(u: Uklad) -> dict[str, str]:
    """Ze środowiska właściciela zostają tylko nazwy, bez których programy nie działają, a zmienne Jarva są
    z instalacji."""
    env = {n: os.environ[n] for n in ("HOME", "PATH", "LANG", "LC_ALL", "TERM", "TZ", "USER", "JARVO_JEZYK")
           if n in os.environ}
    jarva = srodowisko.wczytaj_json(u.stan / "srodowisko.json")
    return {**env, **{k: v for k, v in jarva.items() if k != "PATH" and isinstance(v, str)}, "JARVO_ROOT": str(u.root)}


def _env_piaskownicy(u: Uklad, env: dict[str, str]) -> dict[str, str]:
    env = {k: v for k, v in env.items() if not k.startswith(ZMIENNE_SESJI)}
    posrednik = f"http://127.0.0.1:{srodek.PORT_WYJSCIA}"
    for nazwa in ("HTTPS_PROXY", "HTTP_PROXY", "ALL_PROXY"):
        env[nazwa] = env[nazwa.lower()] = posrednik
    env["NO_PROXY"] = env["no_proxy"] = "127.0.0.1,localhost,::1"
    env["PATH"] = os.pathsep.join([str(u.bin_floty), env.get("PATH") or os.defpath])
    return {**env, "TMPDIR": "/tmp", "PYTHONDONTWRITEBYTECODE": "1", "JARVO_PIASKOWNICA": "1"}


def _wykonaj(argv: list[str], env: dict[str, str], **kw) -> int:
    """Kod programu; przerwany (Ctrl+C, SIGTERM, zamknięty terminal) kończy się razem z całą piaskownicą."""
    p = subprocess.Popen(argv, env=env, **kw)
    try:
        kod = p.wait()
    finally:
        if p.poll() is None:
            p.kill()
            p.wait()
    return 128 - kod if kod < 0 else kod


# ---------------------------------------------------------------- czysta flota

def czysta_baza(u: Uklad, katalog: Path) -> Uklad:
    """Świeża flota z kodu instalacji w `katalog` (dane, stan, build): budowana raz na wersję kodu tymi samymi krokami
    co instalator (`jarvo agent wdroz`), na pustych danych i bez nakładki właściciela."""
    _poza_instalacja(u, katalog, "--czysto")
    katalogi = {n: katalog / n for n in ("dane", "stan", "logi", "cache", "build")}
    baza = Uklad(root=katalog, program=u.program, **katalogi)
    app = instalator.katalog_aplikacji(u)
    wersja = os.path.basename(os.path.realpath(app))
    def obcy() -> BladPiaskownicy:
        return BladPiaskownicy(f"--czysto {katalog}: w tym katalogu są już inne pliki. Podaj pusty albo nowy katalog.",
                               f"--czysto {katalog}: this folder already has other files in it. Give an empty or a new one.")

    if os.path.lexists(katalog) and (katalog.is_symlink() or not katalog.is_dir() or katalog.stat().st_mode & 0o022):
        raise obcy()
    katalog.mkdir(mode=0o700, parents=True, exist_ok=True)
    gotowe = katalog / "gotowe"
    with _blokada(katalog, "wzorzec", czekaj=True) as znak:
        if not any(katalog.iterdir()):
            znak.touch(mode=0o600, exist_ok=False)
        elif not _oznaczony(znak):
            raise obcy()
        for p in katalog.iterdir():
            if p == znak:
                continue
            if p.name in katalogi:
                if p.is_symlink() or not p.is_dir() or p.is_mount():
                    raise obcy()
            elif p.name not in ("gotowe", "budowa.log") or not p.is_file() or p.is_symlink() or p.stat().st_nlink != 1:
                raise obcy()
        if gotowe.is_file() and gotowe.read_text(encoding="utf-8") == wersja:
            return baza
        _powiedz(f"buduję czystą flotę z kodu {wersja} w {katalog}", f"building a fresh team from code {wersja} in {katalog}")
        gotowe.unlink(missing_ok=True)
        for n in ("dane", "stan", "build"):
            if katalogi[n].is_dir():
                _skasuj(katalogi[n])
        for p in katalogi.values():
            p.mkdir(mode=0o700, exist_ok=True)
        # ścieżki programów i pobrane źródła skilli są z tej instalacji; bez kluczy i ustawień właściciela
        for nazwa in ("narzedzia.json", "srodowisko.json"):
            shutil.copy2(u.stan / nazwa, baza.stan / nazwa)
        for z, na in ((u.stan / "hermes-pm", baza.stan / "hermes-pm"), (u.cache / "build", baza.cache / "build")):
            if z.is_dir() and not na.is_dir():
                kopiuj(z, na, Kopia(), lambda rel, _katalog: POMIN if ".lock" in rel.name else KOPIUJ)
        bwrap, zasloniete = _bwrap(), [Path("/tmp"), *_zaslon_dom(u)]
        argv = ["--ro-bind", "/", "/", "--dev", "/dev", "--proc", "/proc"]
        for p in zasloniete:
            argv += ["--tmpfs", str(p)]
        argv += _nakladka_programu(bwrap, Path(os.path.realpath(u.program))) + _python(u, zasloniete)[1]
        for n, p in katalogi.items():
            argv += ["--bind", str(p), os.path.realpath(getattr(u, n))]
        argv += ["--unshare-pid", "--unshare-ipc", "--die-with-parent", "--",
                 *instalator.polecenie_jarva(u, "agent", "wdroz")]
        dziennik = katalog / "budowa.log"
        with dziennik.open("wb") as f:
            kod = _wykonaj([bwrap, *argv], _env_czyste(u), stdin=subprocess.DEVNULL, stdout=f, stderr=f)
        if kod:
            raise BladPiaskownicy(f"czysta flota nie powstała (kod {kod}), dziennik: {dziennik}",
                                  f"the fresh team was not built (code {kod}), log: {dziennik}")
        przenosne.zapisz_atomowo(gotowe, wersja)
    return baza


# ---------------------------------------------------------------- przebieg

def _w_kopii(o: Opcje, u: Uklad) -> int:
    baza = czysta_baza(u, o.czysto) if o.czysto else None
    zrodlo, start = baza or u, time.monotonic()
    with _miejsce() as m:
        for nazwa in ("gniazda", "logi", "cache"):
            (m / nazwa).mkdir(mode=0o700)
        shutil.copyfile(srodek.__file__, m / "gniazda" / "srodek.py")
        kopia, dane = Kopia(), m / "dane"

        def co(rel: PurePosixPath, katalog: bool) -> str:
            wybor = los(rel, katalog, o.historia)
            # klucze czystej floty są jej własne, wymyślone przy budowie
            return KOPIUJ if baza and wybor in (KLUCZ_RO, KLUCZ_RW) else wybor
        kopiuj(zrodlo.dane, dane, kopia, co)
        przerwij_tury(dane / "jarvo" / "state" / "rozmowy.db")
        if zrodlo.stan.is_dir():
            kopiuj(zrodlo.stan, m / "stan", kopia, los_stanu)
        ile, mb, s = kopia.pliki, kopia.bajty >> 20, time.monotonic() - start
        duze = len(kopia.za_duze)
        _powiedz(f"kopia {mb} MB, {ile} plików, {s:.1f} s" + (f"; bez plików ponad {MAKS_PLIK >> 20} MB: {duze}" if duze else ""),
                 f"copied {mb} MB, {ile} files, {s:.1f} s" + (f"; without files over {MAKS_PLIK >> 20} MB: {duze}" if duze else ""))
        przed = przyrost.migawka(dane) if o.kontrola else None
        odmowy, zamek = collections.Counter(), threading.Lock()
        srodek.sluchaj_unix(m / "gniazda" / "wyjscie", lambda k: wyjscie(k, o.hosty, odmowy, zamek))
        try:
            if o.serwis:
                srodek.sluchaj_tcp(o.serwis, srodek.do_unix(m / "gniazda" / "panel"))
        except OSError as e:
            raise BladPiaskownicy(f"port {o.serwis}: {e.strerror}", f"port {o.serwis}: {e.strerror}") from None
        for port in o.porty:
            srodek.sluchaj_unix(m / "gniazda" / f"port-{port}", srodek.do_tcp(port))
        bwrap = _bwrap()
        env = _env_piaskownicy(u, _env_czyste(u) if baza else dict(os.environ))
        kod = _wykonaj([bwrap, *argumenty_bwrap(bwrap, u, m, kopia, o, baza)], env)
        with zamek:
            lista = ", ".join(f"{h} ({n}×)" for h, n in sorted(odmowy.items()))
        if lista:
            _powiedz(f"zatrzymane połączenia: {lista}", f"stopped connections: {lista}")
        if przed is not None:
            przyrost.pokaz(przed, przyrost.migawka(dane))
        return kod


def uruchom(argv: list[str], u: Uklad, _ot) -> int:
    try:
        o = Opcje(argv)
        if o.pomoc:
            print(_w_jezyku(POMOC, POMOC_EN), end="")
            return 0
        if not LINUX:
            raise BladPiaskownicy("działa tylko na Linuksie (bubblewrap)", "works only on Linux (bubblewrap)")
        if not u.jarvo_dane.is_dir():
            raise BladPiaskownicy(f"nie ma instalacji Jarva w {u.root}", f"Jarvo is not installed in {u.root}")
        _bez_zywych(o, u)
        with proces.sygnaly_konca():
            posprzataj_porzucone()
            return _w_kopii(o, u)
    except KeyboardInterrupt:
        return 130
    except (BladPiaskownicy, przyrost.BladPrzyrostu, OSError) as e:
        print(f"piaskownica: {e}", file=sys.stderr)
        return 2
