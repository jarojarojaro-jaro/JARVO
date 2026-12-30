"""Sesje omp jako rozmówcy panelu (docs/centrum §3.2, krok 1d): wpisy, skrzynka, blokada, dzierżawa, stan, ogon tury.

Sesję omp prowadzi tylko proces skrzynki (`jarvo sesja <klucz> skrzynka`, jarvo/sesje_omp.py) albo terminal
(`jarvo sesja <klucz> terminal`), nigdy dashboard. Dashboard kładzie wiadomość do skrzynki, czyta stan i ogon tury.
Moduł jest samodzielny (sama biblioteka standardowa): ładuje go wtyczka HQ (`_load`) i CLI Jarva (importlib po
ścieżce), więc obie strony mają jedną definicję wpisu, ścieżek i stanu.

Wpis w `<dane>/jarvo/konfig/sesje.json` (klucz = dopisek; rozmówcą jest tylko wpis z `panel.zaplecze = "omp"`):

    {"<klucz>": {"nazwa": "…", "skrzynka": "~/…/skrzynka", "czat": "-100…", "watek": "7",
                 "panel": {"zaplecze": "omp", "sesje": "~/…/sesje", "sesja": "<id sesji>", "cwd": "~/…",
                           "omp_arg": ["--no-context-files", "--append-system-prompt", "~/…/system.md"],
                           "opis": "…", "kolejnosc": 2, "potwierdzenia": false, "zamykaj_bezczynna_min": 30,
                           "pobierz_linki": ["/ścieżka/python", "/ścieżka/pobierz_link.py"],
                           "przed_tura": ["python3", "~/…/kernel.py", "system"],
                           "na_start": ["~/…/stan", "--blok"],
                           "komendy": {"kolejka": {"opis": "…", "polecenie": ["~/…/kolejka", "panel"]}},
                           "wiedza": {"katalog": "~/…/wiki", …}, "tozsamosc": {"soul": "…", "plik": "~/…/system.md", …}}}}

`przed_tura`: polecenie, które skrzynka uruchamia przed każdą turą (np. Kernel składa system.md z arsenałem floty);
gdy zmieni plik podany w `omp_arg` (np. `--append-system-prompt`), skrzynka między turami startuje nowy proces omp.
`na_start`: polecenie, którego wyjście (stan kontroli, otwarte polecenia właściciela) model dostaje w pierwszej turze,
po każdej kompresji kontekstu i co 12 h pracy sesji, bo po kompresji zostaje mu samo streszczenie.
`komendy`: własne komendy rozmowy (`/kolejka`): panel uruchamia polecenie wpisu od razu, także w trakcie tury,
i pokazuje jego wyjście (Markdown); argumentów z panelu polecenie nie dostaje.
`wiedza` i `tozsamosc`: mózg sesji jak u Jarva (przypomnienie przed turą, linki od właściciela w rejestrze, graf Mózgu,
stała część promptu z SOUL, ZASADY i rdzenia mapy); opis pól i obiegu: jarvo/mozg_sesji.py.

Układ skrzynki: `nowe/` (czeka), `wycofane/` (Stop przed startem), `zrobione/`, `bledy/`, `tura/<tura>.jsonl` (strumień tury), `sesja.lock` (flock:
skrzynka i terminal), `stan.json` (`tura {id, pid, start, klucze, sama}` (`sama`: omp ruszył sam, bez wiadomości,
np. po wyniku zadania w tle), `rpc {pid, skrzynka, od}` (proces `omp --mode rpc` skrzynki), `terminal {pid, od}`),
`komendy/<klucz>.json` i `komendy/zrobione/` (komendy panelu, np.
/compact), `licznik.json` (zużycie sesji, skrzynka odświeża je w trakcie tury), `zatrzymaj` (prośba o abort tury),
`zwolnij` (terminal czeka na sesję: proces RPC kończy się po turze), `przygotuj` (właściciel otworzył rozmowę albo
pisze: proces RPC ma wstać przed wiadomością), `nowe/.budzik` (budzi usługę skrzynki: jednostka systemd `.path` patrzy
na `nowe/`).

Kontrakt dla panelu (CentrumUI; wszystko synchroniczne i szybkie, wołać w wątku albo `asyncio.to_thread`):

    wpisy(dane) -> dict[klucz, Wpis]          wpisy omp z sesje.json; zły wpis ma `blad` (np. „niebezpieczna ścieżka”)
    rozmowcy(dane) -> list[dict]              lista do lewej kolumny: klucz, nazwa, opis, kolejnosc, potwierdzenia
    stan(wpis) -> dict                        {stan: pracuje|terminal|kolejka|wolny|offline, czeka, najstarsza_s,
                                               tura, terminal_od, proces_od, powod}; dzierżawa omp w pamięci 2 s;
                                              terminal w tmux bez ekranu i bez ruchu W_TLE_S = wolny („terminal w tle”)
    wyslij(wpis, tekst, klucz, media=()) -> dict
                                              {plik, nowy}; ten sam `klucz` = ten sam plik (idempotencja)
    dopisz(wpis, tekst, klucz, media=()) -> dict
                                              {plik, nowy, tryb: steer|kolejka}: w trakcie tury skrzynka wysyła ją do
                                              tury jako steer (jak Enter w terminalu omp), bez tury = zwykła wiadomość
    przebieg(wpis, klucz) -> dict             {stan: kolejka|pracuje|wlaczony|gotowe|zatrzymane|blad|brak, terminal,
                                              tura, odpowiedz, blad}; `wlaczony` = dopisek doszedł do trwającej tury
                                              `tura`; `zatrzymane` = tura zatrzymana przez właściciela (Stop w panelu)
    ogon(wpis, tura, od=0) -> (zdarzenia, od) zdarzenia tury od bajtu `od`: {typ: delta, tekst} (sklejone do 50 ms) |
                                              {typ: narzedzie, nazwa, id, intencja} | {typ: mysl_d, tekst, od} (myśl
                                              na żywo, `od` = jej start) | {typ: mysl, tekst, od} (cała myśl) |
                                              {typ: wyjscie|narzedzie_koniec, id, nazwa, tekst[, blad]} |
                                              {typ: koniec, ok, kod, odpowiedz[, blad][, ponowi][, zatrzymana]}
                                              (`blad` przy nieudanej; `ponowi`: wiadomości zostały w nowe/ i ruszą
                                              jeszcze raz; `zatrzymana`: Stop właściciela, nie błąd)
    rozmiar_tury(wpis, tura) -> int           rozmiar pliku tury (-1 = brak): tani `stat` przed odczytem ogona
    zatrzymaj(wpis, klucz) -> bool            abort tury zawierającej wiadomość panelu
    zatrzymaj(wpis, id_tury=…) -> bool        abort wskazanej tury bez wiadomości panelu
    sygnal(wpis, pid, sygnał, kto, dlaczego)  każdy sygnał dla omp sesji: najpierw linia w sesja.log, potem os.kill;
                                              nadawca_sygnalu(wpis, pid, od) czyta ją z powrotem (None = z zewnątrz)
    ponow(wpis, klucz) -> dict                ta sama wiadomość jeszcze raz do `nowe/` (nowy klucz `<klucz>-p<n>`)
    komendy_omp(wpis) -> list[dict]           komendy, które skrzynka wykonuje: [{nazwa, opis, aliasy}]
    komenda(wpis, nazwa, argumenty, klucz) -> dict
                                              {plik, nowy}: komenda do skrzynki (compact = compress); w trakcie tury
                                              czeka na jej koniec (compact w omp przerywa trwającą turę)
    wynik_komendy(wpis, klucz) -> dict        {stan: kolejka|pracuje|gotowe|blad|brak, wynik, blad}
    licznik(wpis) -> dict                     {model, kontekst, okno, procent, wejscie, wyjscie, cache_odczyt,
                                              cache_zapis, koszt, koszt_dzis, czas, myslenie, fast, kompresja}: na żywo
                                              od skrzynki, bez niej z pliku sesji (przyrostowo); kompresja, zmiana
                                              myślenia, trybu szybkiego i modelu z terminala też z pliku (kompresja =
                                              {przed, po, czas}); okno bez skrzynki uzupełnia panel z katalogu
                                              `omp models --json` (komendy.py)
    plik_sesji(wpis) -> Path | None           plik *.jsonl sesji (oś: czytnik_omp.os_sesji)
    model_skrzynki(wpis) -> str               model z `/model` w panelu (`<skrzynka>/model.json`), "" = z `omp_arg`
    ustaw_model_skrzynki(wpis, model|None)    zapis albo usunięcie wyboru; argumenty_tury(wpis) wstawia go do tury
    opcje_skrzynki(wpis) -> dict              {myslenie, fast} z `/effort` i `/fast` w panelu (model.json; "" i None =
                                              jak sesja); ustaw_opcje_skrzynki(wpis, myslenie=…, fast=…) zapisuje
    podsumowanie_sesji(wpis) -> dict          model ostatniej odpowiedzi i zużycie sesji (`/model`, `/usage`, licznik)

Wyników i argumentów narzędzi nie ma nigdzie: plik tury ma tylko tekst, nazwę i intencję narzędzia.
"""
from __future__ import annotations

import datetime
import json
import os
import re
import secrets
import shutil
import signal
import subprocess
import sys
import threading
import time
from dataclasses import dataclass, field
from pathlib import Path

try:
    import fcntl
except ImportError:                              # Windows: sesje omp w etapie 1 tylko na POSIX
    fcntl = None

PLIK_KONFIGURACJI = "sesje.json"
STANY = ("pracuje", "terminal", "kolejka", "wolny", "w_tle", "offline")
KLUCZ_RE = re.compile(r"[A-Za-z0-9][A-Za-z0-9_-]{0,63}")
SESJA_RE = re.compile(r"[0-9A-Za-z][0-9A-Za-z-]{5,63}")
TURA_RE = re.compile(r"\d{8}-\d{6}-[0-9a-f]{6}")
DZIERZAWA_S = 2.0
DZIERZAWA_WOLNA_S = 60.0     # wolna sesja z niezmienionym plikiem: tyle żyje odpowiedź „nikt jej nie trzyma”
W_TLE_S = 60.0              # terminal w tmux bez ekranu i bez zapisu w sesji tyle sekund = wolny dla panelu i skrzynki
START_S = 30.0              # wiadomość w wolnej sesji młodsza niż tyle sekund: skrzynka ją właśnie bierze (start tury)
_dzierzawy: dict[str, tuple[float, bool | None, tuple | None]] = {}
PLIK_LICZNIKA, PLIK_ZATRZYMAJ, PLIK_ZWOLNIJ, BUDZIK = "licznik.json", "zatrzymaj", "zwolnij", ".budzik"
PLIK_PRZYGOTUJ = "przygotuj"
PRZYGOTUJ_WAZNE_S = 120.0    # starsza prośba o proces na zapas już nic nie znaczy
# komendy panelu, które skrzynka wykonuje przez RPC omp (jarvo/sesje_omp.py): nazwa → (opis, aliasy)
KOMENDY = {"compact": ("Skompresuj kontekst sesji; po spacji możesz dodać, na czym się skupić", ("compress",))}
LICZNIK_PUSTY = {"model": "", "kontekst": 0, "okno": 0, "procent": 0.0, "wejscie": 0, "wyjscie": 0, "cache_odczyt": 0,
                 "cache_zapis": 0, "koszt": 0.0, "koszt_dzis": 0.0, "czas": None, "myslenie": "", "fast": None,
                 "kompresja": None}
MYSLENIE = ("off", "minimal", "low", "medium", "high", "xhigh", "max")   # ThinkingLevel omp (omp://rpc.md)
# podsumowanie pliku sesji czytane przyrostowo (panel pyta co 2 s, plik ma setki MB i rośnie w trakcie tury):
# ścieżka → {ino, od (bajt po ostatniej pełnej linii), wynik, dni {data: koszt}}
_podsumowania: dict[str, dict] = {}
_podsumowania_lock = threading.Lock()
KAWALEK = 8 * 1024 * 1024


@dataclass
class Wpis:
    klucz: str
    nazwa: str
    skrzynka: Path | None = None
    sesje: Path | None = None
    sesja: str = ""
    cwd: Path | None = None
    omp_arg: list[str] = field(default_factory=list)
    czat: str = ""
    watek: str = ""
    opis: str = ""
    kolejnosc: int = 99
    potwierdzenia: bool = False
    zamykaj_bezczynna_min: float = 0
    pobierz_linki: list[str] = field(default_factory=list)
    przed_tura: list[str] = field(default_factory=list)
    na_start: list[str] = field(default_factory=list)
    komendy_wpisu: dict[str, dict] = field(default_factory=dict)   # własne komendy: nazwa → {opis, polecenie}
    wiedza: dict = field(default_factory=dict)
    tozsamosc: dict = field(default_factory=dict)
    silniki: dict = field(default_factory=dict)   # panel.silniki: nazwa → {program, dom, model, okno, sekrety}
    sekrety: dict[str, Path] = field(default_factory=dict)   # zmienna → plik KEY=wartość (konfig/…) dla procesu omp
    konfig: Path | None = None                    # sesje.json, z którego jest wpis (odswiez_sekrety czyta go na nowo)
    blad: str = ""

    def __getattr__(self, nazwa):                 # katalogi skrzynki: w.nowe, w.zrobione, w.bledy, w.tura, w.komendy
        if nazwa in ("nowe", "zrobione", "bledy", "wycofane", "tura", "komendy") and self.skrzynka is not None:
            return self.skrzynka / nazwa
        raise AttributeError(nazwa)

    @property
    def blokada(self) -> Path:
        return self.skrzynka / "sesja.lock"

    @property
    def plik_stanu(self) -> Path:
        return self.skrzynka / "stan.json"

    def katalogi(self) -> None:
        for k in (self.nowe, self.zrobione, self.bledy, self.tura, self.komendy / "zrobione"):
            k.mkdir(parents=True, exist_ok=True)


# ---------------------------------------------------------------- konfiguracja i ścieżki

def bezpieczna(surowa: str, dom: Path | None = None) -> Path | None:
    """Ścieżka z `~` pod domem użytkownika, bez dowiązań na zewnątrz, istniejąca część należy do użytkownika."""
    dom = (dom or Path.home()).resolve()
    p = Path(os.path.expanduser(str(surowa or "")))
    if not str(surowa or "").strip() or not p.is_absolute():
        return None
    try:
        r = p.resolve()
    except (OSError, RuntimeError):
        return None
    if r != dom and dom not in r.parents:
        return None
    if r.exists() and hasattr(os, "geteuid") and r.stat().st_uid != os.geteuid():
        return None
    return r


def _arg(a: str) -> str:
    return os.path.expanduser(a) if a.startswith("~/") else a


_VENV_HASZ = re.compile(r"^(?P<venvs>.*[/\\]venvs)[/\\]narzedzia-[0-9a-f]{12}(?P<reszta>[/\\].*)$")


def _program_narzedzi(a: str) -> str:
    """Python venvu narzędzi wpisany ze skrótem wersji (`venvs/narzedzia-<12 hex>/bin/python`) po aktualizacji już nie
    istnieje: 20.11 pobieranie linków dla Kernela padło na `narzedzia-bcc37257827c` usuniętym przez sprzątanie.
    Brak pliku → stała ścieżka `venvs/narzedzia/…` (dowiązanie instalatora), a bez niej najnowszy `narzedzia-*`."""
    m = _VENV_HASZ.match(a)
    if not m or os.path.exists(a):
        return a
    venvs = Path(m.group("venvs"))
    stala = str(venvs / "narzedzia") + m.group("reszta")
    if os.path.exists(stala):
        return stala
    kandydaci = sorted(venvs.glob("narzedzia-*"), key=lambda p: p.stat().st_mtime, reverse=True)
    for k in kandydaci:
        if os.path.exists(str(k) + m.group("reszta")):
            return str(k) + m.group("reszta")
    return a


def wpis_z(klucz: str, surowy: dict, dom: Path | None = None) -> Wpis | None:
    """Wpis omp albo None (wpis bez `panel.zaplecze = omp`). Wpis z błędem dostaje `blad` i stan `offline`."""
    panel = surowy.get("panel") if isinstance(surowy, dict) else None
    if not isinstance(panel, dict) or panel.get("zaplecze") != "omp":
        return None
    w = Wpis(klucz=klucz, nazwa=str(surowy.get("nazwa") or klucz), opis=str(panel.get("opis") or ""),
             czat=str(surowy.get("czat") or ""), watek=str(surowy.get("watek") or ""),
             potwierdzenia=bool(panel.get("potwierdzenia")))
    try:
        w.kolejnosc = int(panel.get("kolejnosc", 99))
        w.zamykaj_bezczynna_min = float(panel.get("zamykaj_bezczynna_min") or 0)
    except (TypeError, ValueError):
        w.blad = "zły wpis"
    w.omp_arg = [_arg(str(a)) for a in panel.get("omp_arg") or [] if isinstance(a, (str, int, float))]
    w.pobierz_linki = [_program_narzedzi(_arg(str(a))) for a in panel.get("pobierz_linki") or [] if isinstance(a, str)]
    w.przed_tura = [_arg(str(a)) for a in panel.get("przed_tura") or [] if isinstance(a, str)]
    w.na_start = [_arg(str(a)) for a in panel.get("na_start") or [] if isinstance(a, str)]
    w.komendy_wpisu = {
        str(n).lower(): {"opis": str(d.get("opis") or n)[:200],
                         "polecenie": [_arg(str(a)) for a in d["polecenie"] if isinstance(a, str)]}
        for n, d in (panel.get("komendy") if isinstance(panel.get("komendy"), dict) else {}).items()
        if isinstance(d, dict) and isinstance(d.get("polecenie"), list) and d["polecenie"]
        and _NAZWA_KOMENDY.fullmatch(str(n).lower()) and str(n).lower() not in KOMENDY
        and str(n).lower() not in {a for _o, al in KOMENDY.values() for a in al}}
    w.wiedza = panel["wiedza"] if isinstance(panel.get("wiedza"), dict) else {}
    w.tozsamosc = panel["tozsamosc"] if isinstance(panel.get("tozsamosc"), dict) else {}
    w.silniki = panel["silniki"] if isinstance(panel.get("silniki"), dict) else {}
    w.sekrety = _sekrety_z(panel, dom)
    w.sesja = str(panel.get("sesja") or "")
    if not KLUCZ_RE.fullmatch(klucz):
        w.blad = w.blad or "zły klucz"
    elif not SESJA_RE.fullmatch(w.sesja):
        w.blad = w.blad or "brak sesji"
    w.skrzynka = bezpieczna(surowy.get("skrzynka"), dom)
    w.sesje = bezpieczna(panel.get("sesje"), dom)
    w.cwd = Path(os.path.expanduser(str(panel.get("cwd") or "~")))
    if w.skrzynka is None or w.sesje is None:
        w.blad = w.blad or "niebezpieczna ścieżka"
    return w


_NAZWA_ZMIENNEJ = re.compile(r"[A-Z_][A-Z0-9_]*")
_NAZWA_KOMENDY = re.compile(r"[a-z][a-z0-9-]{1,30}")


def _sekrety_z(panel: dict, dom: Path | None = None) -> dict[str, Path]:
    s = panel.get("sekrety")
    return {k: p for k, a in s.items() if isinstance(a, str) and _NAZWA_ZMIENNEJ.fullmatch(str(k))
            and (p := bezpieczna(a, dom))} if isinstance(s, dict) else {}


def odswiez_sekrety(w: Wpis, dom: Path | None = None) -> None:
    """`panel.sekrety` wpisu jeszcze raz z sesje.json (panel dopisał klucz, hq/plugin/klucze_omp.py): skrzynka woła to
    przed turą; zły albo brakujący plik zostawia to, co było."""
    konfig = getattr(w, "konfig", None)
    if konfig is None:
        return
    try:
        surowe = json.loads(konfig.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return
    wpis = next((v for k, v in surowe.items() if str(k).strip().lower() == w.klucz), None) \
        if isinstance(surowe, dict) else None
    if isinstance(wpis, dict) and isinstance(wpis.get("panel"), dict):
        w.sekrety = _sekrety_z(wpis["panel"], dom)


def odcisk_sekretow(w: Wpis) -> tuple:
    """Zmienne z plikami sekretów, czas zmiany i rozmiar plików (bez czytania wartości): inny odcisk = proces omp
    musi wstać na nowo, żeby dostać nowy klucz w środowisku."""
    wynik = []
    for nazwa, plik in sorted((getattr(w, "sekrety", None) or {}).items()):
        try:
            st = plik.stat()
            wynik.append((nazwa, str(plik), st.st_mtime_ns, st.st_size))
        except OSError:
            wynik.append((nazwa, str(plik), 0, -1))
    return tuple(wynik)


_ZMIENNA_RE = re.compile(r"^\s*(?:export\s+)?([A-Z_][A-Z0-9_]*)\s*=\s*(.*?)\s*$")


def env_sekretow(w: Wpis) -> dict[str, str]:
    """Zmienne z `panel.sekrety` wpisu ({"NUMES_API_KEY": "<plik KEY=wartość>"}) dla procesu omp sesji: agent sesji
    dostaje klucz w środowisku (`$NUMES_API_KEY`), a pliku z kluczem nie otwiera. Z pliku idzie tylko nazwana zmienna
    (reszta pliku, np. e-mail konta, zostaje). Czyta tylko program; wartości nie idą do logów ani błędów."""
    env: dict[str, str] = {}
    for nazwa, plik in (getattr(w, "sekrety", None) or {}).items():
        try:
            linie = plik.read_text(encoding="utf-8").splitlines()
        except (OSError, UnicodeDecodeError):
            continue
        for linia in linie:
            m = _ZMIENNA_RE.match(linia)
            if not m or m.group(1) != nazwa:
                continue
            wartosc = m.group(2)
            if len(wartosc) >= 2 and wartosc[0] == wartosc[-1] and wartosc[0] in "\"'":
                wartosc = wartosc[1:-1]
            env[nazwa] = wartosc
    return env


def wpisy(dane: Path, dom: Path | None = None) -> dict[str, Wpis]:
    plik = Path(dane) / "jarvo" / "konfig" / PLIK_KONFIGURACJI
    try:
        surowe = json.loads(plik.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return {}
    wynik = {}
    for k, v in (surowe if isinstance(surowe, dict) else {}).items():
        w = wpis_z(str(k).strip().lower(), v, dom)
        if w is not None:
            w.konfig = plik
            wynik[w.klucz] = w
    return wynik


def rozmowcy(dane: Path, dom: Path | None = None) -> list[dict]:
    return [{"klucz": w.klucz, "nazwa": w.nazwa, "opis": w.opis, "kolejnosc": w.kolejnosc, "zaplecze": "omp",
             "potwierdzenia": w.potwierdzenia, "czat": w.czat, "watek": w.watek, "blad": w.blad}
            for w in sorted(wpisy(dane, dom).values(), key=lambda w: (w.kolejnosc, w.klucz))]


# ---------------------------------------------------------------- blokada, dzierżawa, stan

def program_omp() -> str | None:
    """omp z JARVO_OMP, z PATH albo z ~/.local/bin (usługa po starcie systemu ma krótszy PATH niż terminal)."""
    zapas = Path.home() / ".local" / "bin" / "omp"
    return os.environ.get("JARVO_OMP") or shutil.which("omp") or (str(zapas) if zapas.is_file() else None)


def blokada_zajeta(w: Wpis) -> bool:
    """Próbny flock (bez czekania): True, gdy trzyma go terminal albo tura skrzynki."""
    if fcntl is None or not w.blokada.exists():
        return False
    with w.blokada.open("a") as f:
        try:
            fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            return True
        fcntl.flock(f, fcntl.LOCK_UN)
    return False


def _slad_sesji(w: Wpis) -> tuple | None:
    """(mtime, rozmiar) pliku sesji: omp, który trzyma sesję i pracuje, dopisuje ten plik."""
    plik = plik_sesji(w)
    try:
        s = plik.stat() if plik else None
    except OSError:
        s = None
    return (s.st_mtime_ns, s.st_size) if s else None


def dzierzawa(w: Wpis, *, pamiec: float = 0.0) -> bool | None:
    """`omp session lease --json -- <sesja>`: True, gdy sesję trzyma działający omp; None, gdy nie wiadomo.
    Z `pamiec` odpowiedź żyje tyle sekund, a „nikt nie trzyma” żyje DZIERZAWA_WOLNA_S, póki plik sesji się nie zmienia
    (13.12: panel w spoczynku uruchamiał omp 15 razy w 40 s, ok. 20% rdzenia). Bez `pamiec` (skrzynka przed turą)
    zawsze świeże pytanie."""
    teraz = time.monotonic()
    slad = _slad_sesji(w)
    jest = _dzierzawy.get(w.sesja)
    if pamiec and jest:
        wiek = teraz - jest[0]
        if wiek < pamiec or (jest[1] is False and jest[2] == slad and wiek < DZIERZAWA_WOLNA_S):
            return jest[1]
    omp = program_omp()
    wynik: bool | None = None
    if omp:
        try:
            r = subprocess.run([omp, "session", "lease", "--json", "--", w.sesja], capture_output=True, text=True,
                               timeout=15)
            held = json.loads(r.stdout or "{}").get("held") or [] if r.returncode == 0 else None
            wynik = None if held is None else any(str(h).startswith(w.sesja) or w.sesja.startswith(str(h))
                                                 for h in held if h)
        except (OSError, ValueError, AttributeError, subprocess.TimeoutExpired):
            wynik = None
    _dzierzawy[w.sesja] = (teraz, wynik, slad)
    return wynik


def czytaj_stan(w: Wpis) -> dict:
    try:
        s = json.loads(w.plik_stanu.read_text(encoding="utf-8"))
        return s if isinstance(s, dict) else {}
    except (OSError, ValueError):
        return {}


def zapisz_stan(w: Wpis, **zmiany) -> dict:
    s = {**czytaj_stan(w), **zmiany}
    zapisz_atomowo(w.plik_stanu, s)
    return s


def zapisz_atomowo(plik: Path, dane: dict) -> None:
    plik.parent.mkdir(parents=True, exist_ok=True)
    tmp = plik.with_name(f".{plik.name}.{os.getpid()}.tmp")
    tmp.write_text(json.dumps(dane, ensure_ascii=False, indent=1) + "\n", encoding="utf-8")
    tmp.replace(plik)


def zyje(pid) -> bool:
    """Czy proces o tym PID-zie działa. Windows: OpenProcess + GetExitCodeProcess (STILL_ACTIVE), nigdy
    `os.kill(pid, 0)`: zero to tam CTRL_C_EVENT, czyli Ctrl+C dla programów w konsoli pytającego (po takim pytaniu
    o własny PID bieg pytest kończył się komunikatem KeyboardInterrupt)."""
    try:
        pid = int(pid)
        if pid <= 0:                # `os.kill(0, 0)` pyta własną grupę procesów i zawsze się udaje
            return False
        if os.name != "nt":
            os.kill(pid, 0)
            return True
    except (OSError, ValueError, TypeError):
        return False
    import ctypes
    from ctypes import wintypes
    k32 = ctypes.WinDLL("kernel32", use_last_error=True)
    k32.OpenProcess.restype = wintypes.HANDLE
    k32.OpenProcess.argtypes = [wintypes.DWORD, wintypes.BOOL, wintypes.DWORD]
    k32.GetExitCodeProcess.argtypes = [wintypes.HANDLE, ctypes.POINTER(wintypes.DWORD)]
    k32.CloseHandle.argtypes = [wintypes.HANDLE]
    uchwyt = k32.OpenProcess(0x1000, False, pid)              # PROCESS_QUERY_LIMITED_INFORMATION
    if not uchwyt:
        return ctypes.get_last_error() == 5                   # odmowa dostępu: proces jest, tylko cudzy
    try:
        kod = wintypes.DWORD()
        return bool(k32.GetExitCodeProcess(uchwyt, ctypes.byref(kod))) and kod.value == 259    # STILL_ACTIVE
    finally:
        k32.CloseHandle(uchwyt)


def log(w: Wpis, tekst: str) -> None:
    """Linia w `<skrzynka>/sesja.log` wpisu (dziennik skrzynki: tury, procesy omp, sygnały)."""
    with (w.skrzynka / "sesja.log").open("a", encoding="utf-8") as f:
        f.write(f"{time.strftime('%Y-%m-%d %H:%M:%S')} {tekst}\n")


def sygnal(w: Wpis, pid, sig: int, kto: str, dlaczego: str, grupa: bool = False) -> bool:
    """Jedyna droga sygnału do procesu omp sesji wpisu: NAJPIERW linia w sesja.log (kto: funkcja i PID wołającego
    z poleceniem, do kogo, dlaczego), potem os.kill. 1.12 Kernel dwa razy dostał SIGTERM bez śladu, kto go wysłał.
    False = sygnał nie poszedł (procesu już nie ma)."""
    nazwa = signal.Signals(sig).name
    wolajacy = " ".join([os.path.basename(sys.executable), *sys.argv])[:160]
    log(w, f"sygnał {nazwa} dla omp {pid} od {kto} (pid {os.getpid()}: {wolajacy}): {dlaczego}")
    try:
        # `grupa`: proces jednej tury obcego silnika jest liderem własnej grupy, sygnał idzie też do potomków
        if grupa and hasattr(os, "killpg") and os.getpgid(int(pid)) == int(pid):
            os.killpg(int(pid), sig)
        else:
            os.kill(int(pid), sig)
        return True
    except (OSError, ValueError, TypeError):
        return False


_SYGNALY_KONCA = tuple(s for s in (getattr(signal, n, None) for n in ("SIGTERM", "SIGKILL", "SIGINT", "SIGHUP",
                                                                      "SIGQUIT")) if s is not None)


def sygnal_konca(kod) -> str | None:
    """Nazwa sygnału, którym skończył się proces (kod -N z Popen albo 128+N, gdy omp sam wyszedł po sygnale)."""
    for s in _SYGNALY_KONCA:
        if kod in (-s, 128 + s):
            return s.name
    return None


def nadawca_sygnalu(w: Wpis, pid, od: float = 0.0) -> str | None:
    """Kto (według sesja.log) wysłał sygnał procesowi omp `pid` od chwili `od`: tekst po „od” z linii `sygnal()`,
    najnowsza; None = nikt z naszego kodu nie zapisał sygnału dla tego procesu, czyli sygnał z zewnątrz."""
    try:
        with (w.skrzynka / "sesja.log").open("rb") as f:
            f.seek(max(0, f.seek(0, os.SEEK_END) - 256 * 1024))
            ogon = f.read().decode("utf-8", errors="replace")
    except OSError:
        return None
    wzor = re.compile(rf"^(\d{{4}}-\d\d-\d\d \d\d:\d\d:\d\d) sygnał (SIG\w+) dla omp {int(pid)} od (.*)$", re.M)
    wynik = None
    for m in wzor.finditer(ogon):
        try:
            czas = time.mktime(time.strptime(m.group(1), "%Y-%m-%d %H:%M:%S"))
        except ValueError:
            continue
        if czas >= int(od):
            wynik = f"{m.group(2)} od {m.group(3)}"
    return wynik


def czekajace(w: Wpis) -> list[Path]:
    return sorted(w.nowe.glob("*.json")) if w.skrzynka is not None and w.nowe.is_dir() else []


def plik_sesji(w: Wpis) -> Path | None:
    if w.sesje is None or not w.sesja:
        return None
    # Skrót identyfikatora wolno rozwinąć tylko jednoznacznie. Fragment w środku nazwy
    # lub prefiks dwóch sesji nie wskazuje właściciela transkryptu.
    pasujace = {}
    for p in w.sesje.glob(f"*{w.sesja}*.jsonl"):
        ident = p.stem.rsplit("_", 1)[-1]
        if ident.startswith(w.sesja) and not p.is_symlink() and p.is_file():
            if ident not in pasujace or p.name > pasujace[ident].name:
                pasujace[ident] = p
    if w.sesja in pasujace:
        return pasujace[w.sesja]
    return next(iter(pasujace.values())) if len(pasujace) == 1 else None


def ostatni_ruch_s(w: Wpis) -> float:
    """Sekundy od ostatniego zapisu w pliku sesji (każdy krok omp go dopisuje); bez pliku: nieskończoność."""
    plik = plik_sesji(w)
    try:
        return time.time() - plik.stat().st_mtime if plik else float("inf")
    except OSError:
        return float("inf")


def _rodzic(pid: int) -> int:
    try:
        s = Path(f"/proc/{pid}/stat").read_text(encoding="utf-8", errors="replace")
        return int(s[s.rfind(")") + 2:].split()[1])
    except (OSError, ValueError, IndexError):
        return 0


def terminal_w_tle(pid) -> bool:
    """Terminal sesji (`jarvo sesja <klucz> terminal`, z `praca`) siedzi w tmux bez podłączonego ekranu: Ctrl+B D albo
    zamknięty Termius. Proces terminala albo jego przodek jest procesem panelu tmux; poza tmux (Herdr, zwykły
    terminal) False. 28.11: właściciel wyszedł z terminala, a panel dalej pokazywał „terminal”."""
    zapas = Path.home() / ".local" / "bin" / "tmux"
    tmux = shutil.which("tmux") or (str(zapas) if zapas.is_file() else None)
    if not tmux or not pid:
        return False
    try:
        r = subprocess.run([tmux, "list-panes", "-a", "-F", "#{pane_pid} #{session_attached}"], capture_output=True,
                           text=True, timeout=2)
    except (OSError, subprocess.TimeoutExpired):
        return False
    panele = {int(a[0]): int(a[1]) for a in (x.split() for x in r.stdout.splitlines())
              if len(a) == 2 and a[0].isdigit() and a[1].isdigit()}
    p = int(pid)
    for _ in range(8):
        if p in panele:
            return panele[p] == 0
        p = _rodzic(p)
        if p <= 1:
            break
    return False


# ---------------------------------------------------------------- model i zużycie (komendy panelu, komendy.py)
# `/model <wzorzec>` w panelu zapisuje wybór w `<skrzynka>/model.json` ({"model": "<dostawca/model>"}); tura skrzynki
# (jarvo/sesje_omp.py) bierze go zamiast `--model` z `omp_arg` wpisu. Terminal zostaje przy `omp_arg` (tam właściciel
# ma własne /model omp). `/model` i `/usage` czytają model i zużycie z pliku sesji (wiadomości asystenta).
# `/effort` i `/fast` (stopka panelu) dopisują w tym samym pliku `myslenie` (ThinkingLevel) i `fast` (bool): skrzynka
# stosuje je w żywym procesie RPC (`set_thinking_level`, `set_fast_mode`) przed turą, bez restartu procesu.
PLIK_MODELU = "model.json"


def _wybor_skrzynki(w: Wpis) -> dict:
    if w.skrzynka is None:
        return {}
    try:
        d = json.loads((w.skrzynka / PLIK_MODELU).read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return {}
    return d if isinstance(d, dict) else {}


def _zapisz_wybor(w: Wpis, d: dict) -> None:
    if w.skrzynka is None:
        raise ValueError("wpis bez skrzynki")
    plik = w.skrzynka / PLIK_MODELU
    d = {k: v for k, v in d.items() if v not in (None, "")}
    if d:
        zapisz_atomowo(plik, d)
    else:
        plik.unlink(missing_ok=True)


def model_skrzynki(w: Wpis) -> str:
    return str(_wybor_skrzynki(w).get("model") or "")


def ustaw_model_skrzynki(w: Wpis, model: str | None) -> None:
    _zapisz_wybor(w, {**_wybor_skrzynki(w), "model": str(model or "")})
    if isinstance(czytaj_stan(w).get("limit"), dict) and w.skrzynka is not None:
        w.katalogi()
        obudz(w)


def opcje_skrzynki(w: Wpis) -> dict:
    """{myslenie: ThinkingLevel albo "", fast: bool albo None}: wybór panelu (None/"" = jak sesja)."""
    d = _wybor_skrzynki(w)
    m = str(d.get("myslenie") or "")
    f = d.get("fast")
    return {"myslenie": m if m in MYSLENIE else "", "fast": f if isinstance(f, bool) else None}


def ustaw_opcje_skrzynki(w: Wpis, **zmiany) -> dict:
    """`myslenie` (poziom z MYSLENIE, "" = jak sesja) i `fast` (True/False, None = jak sesja) w model.json."""
    d = _wybor_skrzynki(w)
    if "myslenie" in zmiany:
        m = str(zmiany["myslenie"] or "")
        if m and m not in MYSLENIE:
            raise ValueError(f"nieznany poziom myślenia: {m}")
        d["myslenie"] = m
    if "fast" in zmiany:
        d["fast"] = zmiany["fast"] if isinstance(zmiany["fast"], bool) else None
    _zapisz_wybor(w, d)
    return opcje_skrzynki(w)


def myslenie_z_argumentow(arg) -> str:
    arg = list(arg)
    for i, a in enumerate(arg):
        if a == "--thinking" and i + 1 < len(arg):
            return arg[i + 1]
        if a.startswith("--thinking="):
            return a.split("=", 1)[1]
    return ""


def argumenty_tury(w: Wpis) -> list[str]:
    """`omp_arg` wpisu dla tury skrzynki: model z panelu zastępuje `--model` wpisu (omp przyjmuje flagę raz)."""
    model = model_skrzynki(w)
    if not model:
        return list(w.omp_arg)
    out, pomin = [], False
    for a in w.omp_arg:
        if pomin:
            pomin = False
        elif a == "--model":
            pomin = True
        elif not a.startswith("--model="):
            out.append(a)
    return out + ["--model", model]


def _podsumowanie_puste() -> dict:
    return {"model": "", "dostawca": "", "odpowiedzi": 0, "wejscie": 0, "wyjscie": 0, "cache_odczyt": 0,
            "cache_zapis": 0, "koszt": 0.0, "kontekst": 0, "myslenie_sesji": "", "myslenie_czas": 0.0,
            "fast_sesji": None, "fast_czas": 0.0, "kompresja": None}


def _epoka(kiedy) -> float:
    try:
        return datetime.datetime.fromisoformat(str(kiedy).replace("Z", "+00:00")).timestamp()
    except ValueError:
        return 0.0


# wpisy sesji, które zmieniają stan bez odpowiedzi modelu (terminal: /compact, /model, Shift+Tab myślenie, /fast);
# krótkie poza kompresją (ta niesie całe streszczenie, ale zdarza się raz na wiele godzin)
_ZMIANY = (b'{"type":"compaction"', b'{"type":"thinking_level_change"', b'{"type":"service_tier_change"',
           b'{"type":"model_change"')


def _zmiana(s: dict, linia: bytes) -> None:
    """Kompresja ustawia kontekst na `tokensAfter` (panel po /compact w terminalu od razu pokazuje mniejszy
    kontekst, 23.11 właściciel: „zrobiłem compact, a w interfejsie się nie zupdatowało”), zmiana myślenia, trybu
    szybkiego (`serviceTier` priority) i modelu zapisuje stan sesji z czasem (licznik waży go z wyborem panelu)."""
    try:
        e = json.loads(linia)
    except ValueError:
        return
    if not isinstance(e, dict):
        return
    w, typ, czas = s["wynik"], e.get("type"), _epoka(e.get("timestamp"))
    if typ == "compaction":
        po, przed = _liczba(e, "tokensAfter"), _liczba(e, "tokensBefore")
        if po:
            w["kontekst"] = po
        w["kompresja"] = {"przed": przed, "po": po, "czas": czas}
        if s["wpis"]:
            s["galaz"][s["wpis"]] = (po, w["kompresja"])
    elif typ == "thinking_level_change" and str(e.get("thinkingLevel") or "") in MYSLENIE:
        w["myslenie_sesji"], w["myslenie_czas"] = str(e["thinkingLevel"]), czas
    elif typ == "service_tier_change":
        w["fast_sesji"], w["fast_czas"] = e.get("serviceTier") == "priority", czas
    elif typ == "model_change" and e.get("model"):
        w["model"], w["dostawca"] = str(e["model"]), ""


_DEKODER = json.JSONDecoder()
_GLOWA = re.compile(rb'\{"type": ?"[^"]+", ?"id": ?"([^"]+)", ?"parentId": ?(?:"([^"]+)"|null)')


def _wpis_drzewa(s: dict, linia: bytes) -> str | None:
    """Id wpisu z linii sesji i jego rodzic w drzewie rozmowy; ostatni wpis z id to bieżący (od niego omp wznawia).
    Odpowiedź i kompresja zaczynają się od type, id, parentId; inne wpisy (`custom` z danymi przed id, w danych bywa
    obce `"id"`) są krótkie: `json.loads`."""
    m = _GLOWA.match(linia)
    if m:
        i, rodzic = m.group(1).decode("ascii", "replace"), m.group(2).decode("ascii", "replace") if m.group(2) else None
    elif linia.startswith(b"{") and not linia.startswith(b'{"type":"message"'):
        try:
            e = json.loads(linia)
        except ValueError:
            return None
        if not isinstance(e, dict) or not isinstance(e.get("id"), str):
            return None
        i, rodzic = e["id"], e["parentId"] if isinstance(e.get("parentId"), str) else None
    else:
        return None
    s["rodzic"][i] = rodzic
    s["lisc"] = i
    return i


def _na_galezi(s: dict) -> None:
    """Kontekst i ostatnia kompresja z gałęzi bieżącego wpisu, nie z ostatniej linii pliku: po powrocie do starszego
    wpisu (navigate_tree, straż końca) porzucona gałąź stoi w pliku niżej (28.11: panel 5% z kompresji porzuconej
    gałęzi, omp 58%). Liczone raz na bieżący wpis."""
    lisc = s["lisc"]
    if lisc is None or s["lisc_policzony"] == lisc:
        return
    kontekst, kompresja, i, ostatni, widziane = 0, None, lisc, lisc, set()
    while i is not None and i not in widziane and not (kontekst and kompresja):
        widziane.add(i)
        z = s["galaz"].get(i)
        if z:
            kontekst = kontekst or z[0]
            kompresja = kompresja or z[1]
        ostatni, i = i, s["rodzic"].get(i)
    if kontekst:
        s["wynik"]["kontekst"] = kontekst
    if kompresja or (i is None and ostatni in s["rodzic"]):   # cała gałąź do korzenia bez kompresji: żadnej
        s["wynik"]["kompresja"] = kompresja
    s["lisc_policzony"] = lisc


def _napis_po(linia: bytes, klucz: bytes, przed: int) -> str:
    """Wartość `"klucz":"…"` najbliżej przed bajtem `przed` (klucze wiadomości stoją tuż przed `usage`)."""
    i = linia.rfind(klucz, 0, przed)
    if i < 0:
        return ""
    i += len(klucz)
    j = linia.find(b'"', i)
    return linia[i:j].decode("utf-8", "replace") if j > i else ""


def _dolicz(s: dict, linia: bytes) -> None:
    """Jedna linia pliku sesji: odpowiedź asystenta (`type: message`, `role: assistant`) dolicza `usage`. omp pisze
    zwarty JSON: wtedy bez parsowania całej linii (treść odpowiedzi bywa duża): `usage` to ostatni taki klucz w linii,
    przed nim `model` i `provider` wiadomości, a `timestamp` wpisu stoi na początku linii (przed `message`). Linia ze
    spacjami po dwukropkach (inny zapis) idzie przez pełny `json.loads`."""
    s["wpis"] = _wpis_drzewa(s, linia)
    if linia.startswith(_ZMIANY):
        _zmiana(s, linia)
        return
    if linia.startswith(b'{"type": "message"'):
        try:
            e = json.loads(linia)
        except ValueError:
            return
        m = e.get("message") if isinstance(e, dict) else None
        if isinstance(m, dict) and m.get("role") == "assistant" and isinstance(m.get("usage"), dict):
            _dolicz_usage(s, m["usage"], str(m.get("model") or ""), str(m.get("provider") or ""), str(e.get("timestamp") or ""))
        return
    if not linia.startswith(b'{"type":"message"'):
        return
    i = linia.rfind(b'"usage":{')
    r = linia.find(b'"role":"assistant"')
    if i < 0 or r < 0 or r > i:
        return
    try:
        u, _k = _DEKODER.raw_decode(linia[i + 8:].decode("utf-8", "replace"))
    except ValueError:
        return
    if not isinstance(u, dict):
        return
    t = linia.find(b'"timestamp":"', 0, 200)
    kiedy = linia[t + 13:t + 37].decode("ascii", "replace").split('"')[0] if t > 0 else ""
    _dolicz_usage(s, u, _napis_po(linia, b'"model":"', i), _napis_po(linia, b'"provider":"', i), kiedy)


def _dolicz_usage(s: dict, u: dict, model: str, dostawca: str, kiedy: str) -> None:
    w = s["wynik"]
    w["odpowiedzi"] += 1
    w["wejscie"] += _liczba(u, "input")
    w["wyjscie"] += _liczba(u, "output")
    w["cache_odczyt"] += _liczba(u, "cacheRead")
    w["cache_zapis"] += _liczba(u, "cacheWrite")
    koszt = u.get("cost").get("total") if isinstance(u.get("cost"), dict) else None
    koszt = float(koszt) if isinstance(koszt, (int, float)) else 0.0
    w["koszt"] += koszt
    kontekst = _liczba(u, "input") + _liczba(u, "cacheRead") + _liczba(u, "cacheWrite")
    w["kontekst"] = kontekst or w["kontekst"]       # odpowiedź z błędem dostawcy ma same zera
    if kontekst and s["wpis"]:
        s["galaz"][s["wpis"]] = (kontekst, None)
    w["model"], w["dostawca"] = model, dostawca
    if kiedy and koszt:
        try:
            dzien = datetime.datetime.fromisoformat(kiedy).astimezone().date().isoformat()
        except ValueError:
            return
        s["dni"][dzien] = s["dni"].get(dzien, 0.0) + koszt


def podsumowanie_sesji(w: Wpis) -> dict:
    """Model ostatniej odpowiedzi i zużycie całej sesji z pliku *.jsonl: {model, dostawca, odpowiedzi, wejscie,
    wyjscie, cache_odczyt, cache_zapis, koszt, koszt_dzis, kontekst}; `koszt` to równoważnik cen API całej sesji,
    `koszt_dzis` odpowiedzi z dzisiaj (czas lokalny). Plik czytany przyrostowo (od ostatniej pełnej linii, kawałkami
    po 8 MB); inny plik albo krótszy niż przeczytano = od nowa. Brak pliku = zera i pusty model."""
    plik = plik_sesji(w)
    if plik is None:
        return {**_podsumowanie_puste(), "koszt_dzis": 0.0}
    klucz = str(plik)
    with _podsumowania_lock:                        # dwa odpytania naraz nie liczą tych samych linii dwa razy
        try:
            st = plik.stat()
            s = _podsumowania.get(klucz)
            if s is None or s["ino"] != st.st_ino or st.st_size < s["od"]:
                s = {"ino": st.st_ino, "od": 0, "wynik": _podsumowanie_puste(), "dni": {}, "rodzic": {}, "galaz": {},
                     "lisc": None, "lisc_policzony": None, "wpis": None}
            if st.st_size > s["od"]:
                with plik.open("rb") as f:
                    f.seek(s["od"])
                    reszta = b""
                    while True:
                        dane = f.read(KAWALEK)
                        if not dane:
                            break
                        dane = reszta + dane
                        koniec = dane.rfind(b"\n") + 1
                        for linia in dane[:koniec].split(b"\n"):
                            _dolicz(s, linia)
                        s["od"] += koniec
                        reszta = dane[koniec:]
            _na_galezi(s)
            _podsumowania[klucz] = s
        except OSError:
            return {**_podsumowanie_puste(), "koszt_dzis": 0.0}
        return {**s["wynik"], "koszt_dzis": s["dni"].get(datetime.date.today().isoformat(), 0.0)}


def _liczba(u: dict, k: str) -> int:
    v = u.get(k)
    return int(v) if isinstance(v, (int, float)) and not isinstance(v, bool) else 0


# Silnik tury (projekt zamiany silnika, etap 1): `<skrzynka>/silnik.json` {silnik, sesja_obca, omp_wie_do}
# i dziennik obcych tur `<skrzynka>/obce.jsonl` (wpisy w kształcie osi plus tura, silnik, model, kotwica)
PLIK_SILNIKA, PLIK_OBCYCH = "silnik.json", "obce.jsonl"
SILNIKI = ("omp", "grok", "agy")
ZMIENNA_SKRZYNKI = "JARVO_SKRZYNKA_SILNIKA"    # środowisko procesu jednej tury: skrzynka, która go uruchomiła


def _znak_skrzynki(pid) -> str:
    """Wartość ZMIENNA_SKRZYNKI procesu (Linux: /proc/<pid>/environ); bez /proc pusty tekst."""
    try:
        for z in Path(f"/proc/{int(pid)}/environ").read_bytes().split(b"\0"):
            if z.startswith(ZMIENNA_SKRZYNKI.encode() + b"="):
                return z.split(b"=", 1)[1].decode(errors="replace")
    except (OSError, ValueError, TypeError):
        pass
    return ""


def silnik_skrzynki(w: Wpis) -> dict:
    """{silnik, sesja_obca (sesja natywna do wznowienia), omp_wie_do (ile wpisów obce.jsonl zna omp)}."""
    wynik = {"silnik": "omp", "sesja_obca": "", "omp_wie_do": 0}
    if w.skrzynka is None:
        return wynik
    try:
        d = json.loads((w.skrzynka / PLIK_SILNIKA).read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return wynik
    if isinstance(d, dict):
        if d.get("silnik") in SILNIKI:
            wynik["silnik"] = d["silnik"]
        wynik["sesja_obca"] = str(d.get("sesja_obca") or "")
        if isinstance(d.get("omp_wie_do"), int) and not isinstance(d.get("omp_wie_do"), bool):
            wynik["omp_wie_do"] = max(0, d["omp_wie_do"])
    return wynik


def zapisz_silnik(w: Wpis, **zmiany) -> dict:
    s = {**silnik_skrzynki(w), **zmiany}
    zapisz_atomowo(w.skrzynka / PLIK_SILNIKA, s)
    return s


def ustaw_silnik(w: Wpis, nazwa: str) -> dict:
    """Silnik następnych tur skrzynki; zmiana kończy serię obcą (następna tura obca dostaje paczkę przejęcia)."""
    n = str(nazwa or "").strip().lower()
    if n not in SILNIKI:
        raise ValueError(f"nieznany silnik: {n or '?'} (znane: {', '.join(SILNIKI)})")
    if w.blad or w.skrzynka is None:
        raise ValueError(w.blad or "wpis bez skrzynki")
    s = silnik_skrzynki(w)
    return s if s["silnik"] == n else zapisz_silnik(w, silnik=n, sesja_obca="")


def obce_tury(w: Wpis) -> list[dict]:
    """Wpisy z obce.jsonl w kolejności zapisu (dla czytnik_omp.os_sesji(…, obce=…)); brak pliku = []."""
    if w.skrzynka is None:
        return []
    try:
        linie = (w.skrzynka / PLIK_OBCYCH).read_text(encoding="utf-8").splitlines()
    except OSError:
        return []
    wynik = []
    for linia in linie:
        try:
            d = json.loads(linia)
        except ValueError:
            continue
        if isinstance(d, dict):
            wynik.append(d)
    return wynik


def konfig_silnika(w: Wpis, nazwa: str) -> dict:
    d = (getattr(w, "silniki", None) or {}).get(nazwa)
    return d if isinstance(d, dict) else {}


def proces_skrzynki(w: Wpis, s: dict | None = None) -> dict | None:
    """`rpc` ze stanu, gdy żyją i skrzynka, i jej proces `omp --mode rpc` (sesję trzyma skrzynka, nie terminal)."""
    r = (czytaj_stan(w) if s is None else s).get("rpc")
    if isinstance(r, dict) and zyje(r.get("skrzynka")) and zyje(r.get("pid")):
        return r
    return None


def stan(w: Wpis) -> dict:
    """Stan rozmówcy dla odznak (wołać co ~2 s; dzierżawa omp w pamięci 2 s). Sesja otwarta w procesie RPC skrzynki
    bez tury to `wolny` albo `kolejka` (wiadomość ruszy od razu), z `proces_od`."""
    wynik = {"klucz": w.klucz, "stan": "offline", "czeka": 0, "najstarsza_s": 0, "tura": None, "terminal_od": None,
             "proces_od": None, "powod": w.blad or None}
    if w.blad:
        return wynik
    if fcntl is None:
        wynik["powod"] = "blokada plików tylko na Linuksie i macOS"
        return wynik
    if not program_omp():
        wynik["powod"] = "brak programu omp"
        return wynik
    nowe = czekajace(w)
    wynik["czeka"] = len(nowe)
    if nowe:
        try:
            wynik["najstarsza_s"] = round(time.time() - nowe[0].stat().st_mtime)
        except OSError:
            pass
    s = czytaj_stan(w)
    tura = s.get("tura") if isinstance(s.get("tura"), dict) else None
    if tura and zyje(tura.get("pid")):
        wynik.update(stan="pracuje", tura={k: tura.get(k) for k in ("id", "pid", "start", "klucze", "sama", "silnik")
                                           if k != "silnik" or tura.get(k)})
        return wynik
    lim = s.get("limit") if isinstance(s.get("limit"), dict) else None
    if lim and float(lim.get("do") or 0) > time.time():   # limit konta modelu: skrzynka czeka do odnowienia
        do = float(lim["do"])
        wynik.update(stan="limit", limit_do=do, powod=f"limit konta do {time.strftime('%H:%M', time.localtime(do))}")
        return wynik
    rpc = proces_skrzynki(w, s)
    if rpc is not None:
        wynik["proces_od"] = rpc.get("od")
    term = s.get("terminal") if isinstance(s.get("terminal"), dict) else None
    term_zyje = bool(term and zyje(term.get("pid")))
    if rpc is None and (blokada_zajeta(w) or dzierzawa(w, pamiec=DZIERZAWA_S)):
        # blokadę trzyma skrzynka, a procesu RPC jeszcze nie ma (hak przed turą, start omp): to praca, nie terminal
        # (25.11: wiadomość z panelu na chwilę pokazała „w terminalu”)
        sk = s.get("skrzynka") if isinstance(s.get("skrzynka"), dict) else None
        if not term_zyje and sk and zyje(sk.get("pid")):
            # bez wiadomości i komendy skrzynka uruchamia proces na zapas (`przygotuj`) albo go zamyka: sesja jest wolna
            wynik["stan"] = "pracuje" if nowe or komendy_czekajace(w) else "wolny"
            return wynik
        if term_zyje and terminal_w_tle(term.get("pid")):
            if ostatni_ruch_s(w) >= W_TLE_S:   # wiadomość z panelu zamknie terminal w tle i weźmie sesję
                wynik.update(stan=_bez_tury(nowe, wynik), powod="terminal w tle")
                return wynik
            wynik["powod"] = "terminal w tle, pracuje"
        wynik["stan"] = "terminal"
        if term_zyje:
            wynik["terminal_od"] = term.get("od")
        return wynik
    wynik["stan"] = _bez_tury(nowe, wynik)
    if wynik["stan"] == "pracuje":
        wynik["powod"] = "start"
    elif wynik["stan"] == "wolny" and (tlo := w_tle(w)):
        wynik.update(stan="w_tle", powod=" · ".join(t["opis"] for t in tlo))
    return wynik


def _bez_tury(nowe: list, wynik: dict) -> str:
    """Wolna sesja: świeża wiadomość to start tury (`pracuje`), a nie kolejka; `kolejka` dopiero, gdy skrzynka jej nie
    bierze dłużej niż START_S (1.12 właściciel: „1 w kolejce” przez dwie sekundy po wysłaniu do wolnej sesji)."""
    if not nowe:
        return "wolny"
    return "pracuje" if wynik.get("najstarsza_s", 0) < START_S else "kolejka"


def _proces_tla(pid, zapis: float) -> str | None:
    """Znacznik startu chroni przed ponownym użyciem PID-u. Zombie już nie pracuje."""
    if type(pid) is not int or not 0 < pid < 2**31 or not zyje(pid):
        return None
    if not sys.platform.startswith("linux"):
        return ""
    try:
        pola = Path(f"/proc/{pid}/stat").read_text(errors="replace").rsplit(")", 1)[1].split()
        start = int(pola[19])
        od = time.time() - time.clock_gettime(time.CLOCK_BOOTTIME) + start / os.sysconf("SC_CLK_TCK")
        return None if pola[0] in ("Z", "X") or od > zapis + 1 else str(start)
    except FileNotFoundError:
        return None
    except OSError:
        return ""


def _wpisy_tla(w: Wpis):
    """Wspólne źródło stanu rozmówcy i paska; `praca` to proces obserwowany przez czujkę `pid`."""
    if w.skrzynka is None or not (k := w.skrzynka / "w-tle").is_dir():
        return
    for p in sorted(k.glob("*.json")):
        if not p.stem.isdigit() or p.is_symlink():
            continue
        try:
            s = p.stat()
            d = json.loads(p.read_text(encoding="utf-8"))
            if not isinstance(d, dict):
                continue
            pid = d.get("pid")
            glowny = d.get("praca", pid)
            znak = _proces_tla(pid, s.st_mtime)
            if znak is not None and glowny != pid:
                znak = _proces_tla(glowny, s.st_mtime)
            if znak is None:
                # Nie usuń nowego wpisu podmienionego przez czujkę podczas odczytu.
                teraz = p.stat()
                if (s.st_ino, s.st_mtime_ns) == (teraz.st_ino, teraz.st_mtime_ns):
                    p.unlink(missing_ok=True)
                continue
        except (OSError, ValueError):
            continue
        yield d, glowny, znak


def w_tle(w: Wpis) -> list[dict]:
    return [{"opis": str(d.get("opis") or "praca w tle")[:120], "od": d.get("od")}
            for d, _, _ in _wpisy_tla(w)]


def pomocnicy(w: Wpis) -> list[dict]:
    """Zgłoszone prace sesji (programy, osobni agenci, pomocnicy innym narzędziem), jedna na proces główny. Kształt dla
    czujnika (podagenci_omp.Praca), nie dla panelu: `pid`, `log` i `jednostka` nie wychodzą poza serwer."""
    prace = {}
    for d, pid, znak in _wpisy_tla(w):
        pom = d.get("pomocnik") if isinstance(d.get("pomocnik"), dict) else {}
        od = d.get("od")
        if type(od) not in (int, float) or not 0 < od < 1e11:
            od = None
        zegar = bool(d.get("zegar"))
        z = {"id": f"p:{pid}:{znak}:{od}", "pid": pid, "od": od, "zegar": zegar, "czujka": "praca" in d or zegar,
             "opis": str(pom.get("nazwa") or d.get("opis") or "").strip()[:200], "pomocnik": bool(pom),
             "log": str(d.get("log") or ""), "jednostka": str(d.get("jednostka") or "")[:200],
             "model": str(pom.get("model") or "")[:80], "poziom": str(pom.get("poziom") or "")[:20],
             "narzedzie": str(pom.get("narzedzie") or "")[:40]}
        # Własny wpis pomocnika wygrywa z obserwującą go czujką.
        if pid not in prace or z["pomocnik"] or (not z["czujka"] and not prace[pid]["pomocnik"]):
            prace[pid] = z
    return sorted(prace.values(), key=lambda x: (x["od"] or 0, x["opis"]))


# ---------------------------------------------------------------- skrzynka: wysyłka, przebieg, ogon
_AUTOMAT = re.compile(r"\s*\[([^\]\n]{1,80}?),?[ \t]+(?:nie (?:JARO|właściciel)|not (?:the )?owner)\]", re.I)


def automat(tekst: str) -> str | None:
    """Nazwa programu, który napisał wiadomość zaczynającą się od „[Strażnik CPU serwera, nie właściciel]”; None = nie
    meldunek programu. Ten sam wzór ma `Os.automat` w panelu."""
    m = _AUTOMAT.match(str(tekst or ""))
    return m.group(1).strip() if m else None


def przygotuj(w: Wpis) -> None:
    """Prośba o proces omp na zapas: skrzynka uruchamia go, zanim przyjdzie wiadomość (sesje_omp.Sesja.przygotuj).
    Sesji, która ma już proces RPC skrzynki, nic nie budzi."""
    if w.blad or w.skrzynka is None or proces_skrzynki(w) is not None:
        return
    w.katalogi()
    (w.skrzynka / PLIK_PRZYGOTUJ).touch()
    obudz(w)


def prosba_przygotuj(w: Wpis, teraz: float | None = None) -> bool:
    """Czy prośba `przygotuj` jest jeszcze świeża; skrzynka kasuje ją, gdy ją weźmie."""
    try:
        kiedy = (w.skrzynka / PLIK_PRZYGOTUJ).stat().st_mtime
    except OSError:
        return False
    return (time.time() if teraz is None else teraz) - kiedy < PRZYGOTUJ_WAZNE_S


def od_konca(f):
    """Niepuste wiersze JSONL od końca, z pamięcią proporcjonalną do pojedynczego wpisu."""
    pozycja = f.seek(0, os.SEEK_END)
    fragmenty = []
    while pozycja:
        ile = min(pozycja, 64 * 1024)
        pozycja -= ile
        f.seek(pozycja)
        blok = f.read(ile)
        koniec = len(blok)
        while (i := blok.rfind(b"\n", 0, koniec)) >= 0:
            fragmenty.append(blok[i + 1:koniec])
            linia = b"".join(reversed(fragmenty))
            fragmenty.clear()
            if linia.strip():
                yield linia
            koniec = i
        fragmenty.append(blok[:koniec])
    linia = b"".join(reversed(fragmenty))
    if linia.strip():
        yield linia


def uzywana_od(w: Wpis, okres: float, teraz: float | None = None) -> bool:
    """Gotowość po rzeczywistej wiadomości, nie po samym utworzeniu skrzynki ani starcie omp."""
    if w.skrzynka is None:
        return False
    granica = (time.time() if teraz is None else teraz) - okres
    try:
        if w.zrobione.stat().st_mtime > granica:
            with os.scandir(w.zrobione) as wpisy:
                for e in wpisy:
                    if e.name.endswith(".json") and e.is_file(follow_symlinks=False) and e.stat().st_mtime > granica:
                        return True
    except OSError:
        pass
    plik = plik_sesji(w)
    try:
        if plik and plik.stat().st_mtime > granica:
            with plik.open("rb") as f:
                for linia in od_konca(f):
                    try:
                        d = json.loads(linia)
                    except ValueError:
                        continue
                    if not isinstance(d, dict) or d.get("type") != "message":
                        continue
                    m = d.get("message")
                    if isinstance(m, dict) and m.get("role") in ("user", "assistant"):
                        return _epoka(d.get("timestamp")) > granica
    except OSError:
        pass
    return False


def obudz_uzywana(w: Wpis) -> None:
    """Po starcie panelu (zwykle aktualizacja albo restart serwera) proces na zapas dostaje tylko sesja, która
    odpowiadała w ostatniej dobie; inne śpią do otwarcia rozmowy."""
    if uzywana_od(w, 86400):
        przygotuj(w)


def _plik_klucza(klucz: str) -> str:
    if not KLUCZ_RE.fullmatch(klucz or ""):
        raise ValueError("zły klucz wiadomości")
    return f"panel-{klucz}.json"


def _znajdz(w: Wpis, nazwa: str) -> tuple[str, Path] | None:
    for gdzie in ("nowe", "zrobione", "bledy", "wycofane"):
        p = getattr(w, gdzie) / nazwa
        if p.exists():
            return gdzie, p
    return None


def wyslij(w: Wpis, tekst: str, klucz: str, media=(), **dodatki) -> dict:
    """Wiadomość z panelu do `nowe/` (zapis atomowy). Ścieżki `media` (obrazy z inbox/) trafiają do pola `media`."""
    if w.blad or w.skrzynka is None:
        raise ValueError(w.blad or "wpis bez skrzynki")
    nazwa = _plik_klucza(klucz)
    w.katalogi()
    juz = _znajdz(w, nazwa)
    if juz:
        return {"plik": str(juz[1]), "nowy": False}
    plik = w.nowe / nazwa
    zapisz_atomowo(plik, {"dopisek": w.klucz, "nazwa": w.nazwa, "tekst": str(tekst or ""),
                          "media": [str(m) for m in media], "czas": time.strftime("%Y-%m-%d %H:%M:%S"),
                          "zrodlo": "panel", "klucz": klucz,
                          "chat_id": w.czat, "watek": w.watek, "odpowiedz_na": "", **dodatki})
    return {"plik": str(plik), "nowy": True}


def _tura_trwa(w: Wpis) -> bool:
    """Tura skrzynki trwa w procesie RPC (przyjmuje dopiski). Tura starej skrzynki (`omp -p`, bez `rpc` w stan.json)
    nie przyjmuje steera: wiadomość wejdzie dopiero po niej."""
    s = czytaj_stan(w)
    t = s.get("tura")
    if isinstance(t, dict) and t.get("silnik"):     # obcy silnik jednej tury nie ma steera: wiadomość czeka
        return False
    return isinstance(t, dict) and zyje(t.get("pid")) and proces_skrzynki(w, s) is not None


def wycofaj(w: Wpis, klucz: str) -> bool:
    """Stop przed startem przenosi wiadomość do `wycofane/`, żeby ponowna dostawa nie uruchomiła jej po awarii.
    False, gdy już weszła do tury (`wlaczony` albo klucz w `stan.json -> tura.klucze`)
    albo jej tam nie ma."""
    p = w.nowe / _plik_klucza(klucz) if w.skrzynka is not None else None
    if p is None or not p.is_file():
        return False
    try:
        with p.open(encoding="utf-8") as f:
            if fcntl is None:
                return False
            fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)
            if not os.path.samefile(f.fileno(), p):
                return False
            d = json.load(f)
            if not isinstance(d, dict) or d.get("wlaczony"):
                return False
            t = czytaj_stan(w).get("tura")
            if isinstance(t, dict) and zyje(t.get("pid")) and klucz in (t.get("klucze") or []):
                return False
            w.wycofane.mkdir(exist_ok=True)
            p.replace(w.wycofane / p.name)
    except (OSError, ValueError):
        return False
    return True


def dopisz(w: Wpis, tekst: str, klucz: str, media=()) -> dict:
    """Wiadomość, którą skrzynka w trakcie tury wysyła do niej jako steer (`steer: true` w `nowe/`); bez tury = zwykła
    wiadomość. `tryb` mówi, co było w chwili zapisu: tura mogła się skończyć tuż potem, wtedy wiadomość rusza jako
    własna tura i przebieg() pokaże kolejka, pracuje, gotowe zamiast wlaczony; tura starej skrzynki = `kolejka`."""
    r = wyslij(w, tekst, klucz, media, steer=True)
    return {**r, "tryb": "steer" if _tura_trwa(w) else "kolejka"}


def przebieg(w: Wpis, klucz: str) -> dict:
    """Gdzie jest wiadomość panelu: kolejka (terminal: True, gdy sesję trzyma terminal), pracuje, wlaczony (dopisek
    doszedł do trwającej tury `tura`; jej odpowiedź jest odpowiedzią i na niego), gotowe, blad."""
    nazwa = _plik_klucza(klucz)
    wynik = {"stan": "brak", "terminal": False, "tura": None, "odpowiedz": None, "blad": None}
    if w.skrzynka is None:
        return wynik
    znal = _znajdz(w, nazwa)
    if not znal:
        return wynik
    gdzie, p = znal
    if gdzie == "wycofane":
        return {**wynik, "stan": "zatrzymane"}
    try:
        d = json.loads(p.read_text(encoding="utf-8"))
        d = d if isinstance(d, dict) else {}
    except (OSError, ValueError):
        d = {}
    if d.get("wlaczony"):
        return {**wynik, "stan": "wlaczony", "tura": d["wlaczony"], "odpowiedz": d.get("odpowiedz"),
                "dopisany_do": d.get("wlaczony_do")}
    if gdzie == "nowe":
        s = stan(w)
        t = s.get("tura") or {}
        if s["stan"] == "pracuje" and klucz in (t.get("klucze") or []):
            return {**wynik, "stan": "pracuje", "tura": t.get("id")}
        return {**wynik, "stan": "kolejka", "terminal": s["stan"] == "terminal",
                "start": s["stan"] == "pracuje" and not s.get("tura")}
    if gdzie == "zrobione":
        return {**wynik, "stan": "zatrzymane" if d.get("zatrzymana") else "gotowe", "tura": d.get("tura"),
                "odpowiedz": d.get("odpowiedz")}
    return {**wynik, "stan": "blad", "tura": d.get("tura"), "blad": str(d.get("blad") or "")[-300:]}


def ogon(w: Wpis, tura: str, od: int = 0) -> tuple[list[dict], int]:
    """Nowe zdarzenia z `tura/<tura>.jsonl` od bajtu `od` (tylko pełne linie); zwraca też nowy `od`."""
    if not TURA_RE.fullmatch(tura or "") or w.skrzynka is None:
        return [], od
    try:
        with (w.tura / f"{tura}.jsonl").open("rb") as f:
            f.seek(od)
            dane = f.read()
    except OSError:
        return [], od
    koniec = dane.rfind(b"\n") + 1
    zdarzenia = []
    for linia in dane[:koniec].splitlines():
        try:
            z = json.loads(linia)
        except ValueError:
            continue
        if isinstance(z, dict) and z.get("typ") in ("delta", "narzedzie", "koniec", "mysl", "mysl_d", "wyjscie",
                                                    "narzedzie_koniec"):
            zdarzenia.append(z)
    return zdarzenia, od + koniec


def rozmiar_tury(w: Wpis, tura: str) -> int:
    """Rozmiar `tura/<tura>.jsonl` w bajtach (-1, gdy go nie ma): panel czyta ogon tylko, gdy plik urósł."""
    if not TURA_RE.fullmatch(tura or "") or w.skrzynka is None:
        return -1
    try:
        return (w.tura / f"{tura}.jsonl").stat().st_size
    except OSError:
        return -1


def proces_tury(w: Wpis, pid, silnik: str = "") -> bool:
    """Czy `pid` to omp z `--session-dir` tego wpisu (Linux: /proc; inaczej `ps`)."""
    try:
        pid = int(pid)
        try:
            argv = Path(f"/proc/{pid}/cmdline").read_bytes().split(b"\0")
            argv = [a.decode(errors="replace") for a in argv if a]
        except OSError:
            r = subprocess.run(["ps", "-o", "command=", "-p", str(pid)], capture_output=True, text=True, timeout=5)
            argv = r.stdout.split()
    except (ValueError, TypeError, OSError, subprocess.TimeoutExpired):
        return False
    tekst = " ".join(argv)
    if silnik and silnik != "omp":                 # proces jednej tury obcego silnika: plik promptu w skrzynce wpisu
        # agy dostaje prompt argumentem: znakiem jest zmienna środowiska od skrzynki (jedna_tura._start)
        return _znak_skrzynki(pid) == str(w.skrzynka) or (
            silnik in tekst and any(a.startswith(str(w.skrzynka) + os.sep) for a in argv))
    return "omp" in tekst and str(w.sesje) in argv and "--session-dir" in argv


def zatrzymaj(w: Wpis, klucz: str | None = None, *, id_tury: str | None = None) -> bool:
    """Stop bieżącej tury: przy żywej skrzynce prośba `zatrzymaj` (skrzynka wysyła RPC `abort`, a gdy omp nie
    odpowie, SIGTERM); bez skrzynki SIGTERM, tylko dla procesu omp z `--session-dir` wpisu."""
    s = czytaj_stan(w)
    tura = s.get("tura") or {}
    # Panel może nadal pokazywać poprzednią turę, choć ten sam proces RPC obsługuje już następną.
    if not isinstance(tura, dict) or not isinstance(tura.get("klucze"), list):
        return False
    ident = str(tura.get("id") or "").strip()
    if not ident:
        return False
    if id_tury is not None:
        if klucz is not None or id_tury != ident:
            return False
    elif not klucz or klucz not in tura["klucze"]:
        return False
    pid = tura.get("pid")
    if not pid or not zyje(pid) or not proces_tury(w, pid, str(tura.get("silnik") or "")):
        return False
    cel = w.skrzynka / PLIK_ZATRZYMAJ
    tmp = cel.with_name(f".{cel.name}.{secrets.token_hex(8)}.tmp")
    try:
        # Po utracie procesu nie wolno wznawiać tej partii ani zatrzymywać kolejnej wiadomości.
        with tmp.open("x", encoding="utf-8") as f:
            json.dump({"id": ident, "pliki": tura.get("pliki", []), "klucze": tura.get("klucze", [])}, f)
            f.flush()
            os.fsync(f.fileno())
        tmp.replace(cel)
    finally:
        tmp.unlink(missing_ok=True)
    if proces_skrzynki(w, s) is not None:
        return True
    return sygnal(w, pid, signal.SIGTERM, "omp_sesje.zatrzymaj (Stop w panelu)",
                  f"Stop tury {tura.get('id') or '?'} z panelu, a skrzynki nie ma, więc nikt nie zrobi abortu")


def nowa_tura() -> str:
    return time.strftime("%Y%m%d-%H%M%S") + "-" + secrets.token_hex(3)


# ---------------------------------------------------------------- komendy panelu i licznik (skrzynka RPC)

def obudz(w: Wpis) -> None:
    """Plik w `nowe/` bez `.json`: jednostka `.path` uruchamia skrzynkę, a nikt nie bierze go za wiadomość."""
    (w.nowe / BUDZIK).write_text(str(time.time()), encoding="utf-8")


def komendy_omp(w: Wpis) -> list[dict]:
    if w.blad:
        return []
    return ([{"nazwa": n, "opis": o, "aliasy": list(a)} for n, (o, a) in KOMENDY.items()]
            + [{"nazwa": n, "opis": d["opis"], "aliasy": []} for n, d in w.komendy_wpisu.items()])


def nazwa_komendy(nazwa: str, w: Wpis | None = None) -> str:
    n = str(nazwa or "").strip().lstrip("/").lower()
    if w is not None and n in w.komendy_wpisu:
        return n
    for k, (_opis, aliasy) in KOMENDY.items():
        if n == k or n in aliasy:
            return k
    raise ValueError("nieznana komenda")


def komenda(w: Wpis, nazwa: str, argumenty, klucz: str) -> dict:
    """Komenda do `komendy/<klucz>.json` (ten sam klucz = ten sam plik) i budzik skrzynki; wykonuje ją skrzynka
    przez RPC omp, także gdy procesu nie ma (uruchamia go). W trakcie tury czeka na jej koniec."""
    if w.blad or w.skrzynka is None:
        raise ValueError(w.blad or "wpis bez skrzynki")
    n = nazwa_komendy(nazwa, w)
    if not KLUCZ_RE.fullmatch(klucz or ""):
        raise ValueError("zły klucz komendy")
    w.katalogi()
    for p in (w.komendy / f"{klucz}.json", w.komendy / "zrobione" / f"{klucz}.json"):
        if p.exists():
            return {"plik": str(p), "nowy": False}
    if n in w.komendy_wpisu:                     # własna komenda wpisu: polecenie rusza od razu, bez skrzynki i bez omp
        try:
            r = subprocess.run(w.komendy_wpisu[n]["polecenie"], capture_output=True, text=True, timeout=60,
                               stdin=subprocess.DEVNULL)
            wynik = (r.stdout or "").strip()[:4000]
            b = None if r.returncode == 0 else ((r.stderr or "").strip()[-300:] or f"kod {r.returncode}")
        except (OSError, subprocess.TimeoutExpired) as e:
            wynik, b = "", str(e)[:300] or type(e).__name__
        plik = w.komendy / "zrobione" / f"{klucz}.json"
        zapisz_atomowo(plik, {"nazwa": n, "klucz": klucz, "stan": "blad" if b else "gotowe", "wynik": wynik, "blad": b,
                              "koniec": time.strftime("%Y-%m-%d %H:%M:%S")})
        return {"plik": str(plik), "nowy": True}
    arg = " ".join(map(str, argumenty)) if isinstance(argumenty, (list, tuple)) else str(argumenty or "")
    plik = w.komendy / f"{klucz}.json"
    zapisz_atomowo(plik, {"nazwa": n, "argumenty": arg.strip()[:4000], "klucz": klucz, "stan": "kolejka",
                          "czas": time.strftime("%Y-%m-%d %H:%M:%S")})
    obudz(w)
    return {"plik": str(plik), "nowy": True}


def komendy_czekajace(w: Wpis) -> list[Path]:
    return sorted(w.komendy.glob("*.json")) if w.skrzynka is not None and w.komendy.is_dir() else []


def wynik_komendy(w: Wpis, klucz: str) -> dict:
    """{stan: kolejka|pracuje|gotowe|blad|brak, wynik, blad}; skończony `/compact` także `kompresja` {przed, po, procent}."""
    if not KLUCZ_RE.fullmatch(klucz or ""):
        raise ValueError("zły klucz komendy")
    wynik = {"stan": "brak", "wynik": "", "blad": None}
    if w.skrzynka is None:
        return wynik
    plik = w.komendy / f"{klucz}.json"
    gotowy = w.komendy / "zrobione" / plik.name
    # Skrzynka zapisuje wynik i dopiero potem usuwa zgłoszenie. Plik mógł przejść między odczytami.
    for p in (gotowy, plik, gotowy):
        try:
            d = json.loads(p.read_text(encoding="utf-8"))
        except FileNotFoundError:
            continue
        if not isinstance(d, dict) or (p == gotowy and "wynik" not in d and not d.get("blad")):
            raise ValueError("Nieczytelny wynik komendy")
        if p == gotowy:
            k = d.get("kompresja")
            return {"stan": "blad" if d.get("blad") else "gotowe", "wynik": str(d.get("wynik") or ""),
                    "blad": str(d["blad"]) if d.get("blad") else None,
                    **({"kompresja": {x: v for x, v in k.items() if x in ("przed", "po", "procent")
                                      and isinstance(v, (int, float))}} if isinstance(k, dict) else {})}
        return {**wynik, "stan": "pracuje" if d.get("stan") == "pracuje" else "kolejka"}
    return wynik


def licznik(w: Wpis) -> dict:
    """Zużycie sesji dla panelu: `licznik.json` skrzynki (get_session_stats RPC, odświeżany po każdej odpowiedzi
    modelu), gdy proces RPC żyje albo plik sesji nie jest od niego nowszy; inaczej z pliku sesji (przyrostowo).
    Okno kontekstu bez skrzynki: z jej zapisu dla tego samego modelu (resztę uzupełnia panel z katalogu modeli omp).
    `koszt_dzis` zawsze z pliku sesji (koszt to
    równoważnik cen API całej, często wielodniowej sesji). Nic nie wiadomo = zera; nigdy wyjątek."""
    wynik = dict(LICZNIK_PUSTY)
    try:
        if w.blad or w.skrzynka is None:
            return wynik
        plik = w.skrzynka / PLIK_LICZNIKA
        try:
            zapis = json.loads(plik.read_text(encoding="utf-8"))
            zapis = {k: zapis[k] for k in LICZNIK_PUSTY if k in zapis} if isinstance(zapis, dict) else {}
            t_zapisu = plik.stat().st_mtime
        except (OSError, ValueError):
            zapis, t_zapisu = {}, 0.0
        sesja = plik_sesji(w)
        t_sesji = sesja.stat().st_mtime if sesja is not None else 0.0
        p = podsumowanie_sesji(w) if sesja is not None else None
        if zapis and (proces_skrzynki(w) is not None or t_sesji <= t_zapisu + 5):
            wynik.update(zapis)
        elif p is not None:
            model = f"{p['dostawca']}/{p['model']}" if p["dostawca"] and p["model"] else p["model"]
            wynik.update(model=model, kontekst=p["kontekst"], wejscie=p["wejscie"], wyjscie=p["wyjscie"],
                         cache_odczyt=p["cache_odczyt"], cache_zapis=p["cache_zapis"], koszt=round(p["koszt"], 6),
                         czas=t_sesji, okno=int(zapis.get("okno") or 0) if zapis.get("model") == model else 0)
        else:
            return wynik
        if p is not None:
            # get_session_stats skrzynki liczy od startu jej procesu RPC, plik sesji całą sesję: większa z liczb,
            # żeby tokeny i koszt nie spadały po restarcie procesu i zgadzały się z `koszt_dzis`
            for k_ in ("wejscie", "wyjscie", "cache_odczyt", "cache_zapis", "koszt"):
                wynik[k_] = max(wynik.get(k_) or 0, round(p[k_], 6) if k_ == "koszt" else p[k_])
            wynik["koszt_dzis"] = round(p["koszt_dzis"], 6)
            k = p["kompresja"]
            if k:
                wynik["kompresja"] = dict(k)
                if k["czas"] > t_zapisu and k["po"]:   # kompresja nowsza niż zapis skrzynki: kontekst z pliku
                    wynik["kontekst"] = p["kontekst"]
        # myślenie i tryb szybki: nowszy z dwóch, wybór panelu (model.json, działa od następnej tury skrzynki) albo
        # zmiana zapisana w sesji (terminal albo skrzynka po zastosowaniu wyboru); potem proces skrzynki i `omp_arg`
        o = opcje_skrzynki(w)
        try:
            t_wyboru = (w.skrzynka / PLIK_MODELU).stat().st_mtime
        except OSError:
            t_wyboru = 0.0
        ms, ms_t = (p["myslenie_sesji"], p["myslenie_czas"]) if p else ("", 0.0)
        fs, fs_t = (p["fast_sesji"], p["fast_czas"]) if p else (None, 0.0)
        wynik["myslenie"] = (o["myslenie"] if o["myslenie"] and (not ms or t_wyboru >= ms_t) else ms) \
            or str(zapis.get("myslenie") or "") or myslenie_z_argumentow(w.omp_arg)
        if o["fast"] is not None and (fs is None or t_wyboru >= fs_t):
            wynik["fast"] = o["fast"]
        elif fs is not None:
            wynik["fast"] = fs
        else:
            wynik["fast"] = zapis.get("fast") if isinstance(zapis.get("fast"), bool) else None
        okno = int(wynik.get("okno") or 0)
        wynik["procent"] = round(int(wynik.get("kontekst") or 0) * 100 / okno, 1) if okno else 0.0
        return wynik
    except Exception:                               # licznik to dodatek: nigdy nie psuje panelu
        return dict(LICZNIK_PUSTY)
