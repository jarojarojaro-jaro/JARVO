"""„Czy jest miejsce?”: ciężka praca pyta, zanim ruszy (docs/HQ.md „Miejsce na ciężką pracę”).

`jarvo flota miejsce` odpowiada: wolne (i od razu rezerwacja), zajęte przez kogo i do kiedy mniej więcej, albo idź na
maszynę, która jest wolna. Stan bierze się z obrazu, który panel zapisuje co kilka sekund (`flota-teraz.json`,
flota_obraz.py); bez świeżego obrazu komputer mierzy się sam (flota_zuzycie.py), a gdzie pomiaru nie ma (macOS,
Windows), liczą się rdzenie i rezerwacje. Rezerwacja zajmuje miejsce od razu, więc dwie prace pytające w tej samej
sekundzie nie dostaną tego samego rdzenia, i znika razem z procesem, który ją trzyma.

Pierwszeństwo ma praca, na którą czeka właściciel: nie zatrzymuje jej praca w tle (system i tak oddaje jej procesor),
a praca w tle zostawia jej zapas.

Pliki w `<dane>/jarvo/state`: `flota-teraz.json`, `flota-rezerwacje.json` (z blokadą `.lock`), `flota-zdalne.json`;
maszyny poza serwerem opisuje `<dane>/jarvo/konfig/flota-maszyny.json`. Używa tego panel i CLI (jarvo/os_floty_cli.py).
Czysty Python; testy: tests/test_flota_miejsce.py.
"""

from __future__ import annotations

import contextlib
import importlib.util
import json
import math
import os
import re
import signal
import subprocess
import sys
import tempfile
import time
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any, Callable, Mapping

PLIK_OBRAZU = "flota-teraz.json"
PLIK_REZERWACJI = "flota-rezerwacje.json"
PLIK_MASZYN = "flota-maszyny.json"
PLIK_ZDALNYCH = "flota-zdalne.json"
SERWER = "serwer"
KOD_ZAJETE = 75                 # jak EX_TEMPFAIL: spróbuj później albo gdzie indziej
LIMIT = 0.8                     # tyle komputera wolno zająć pracom floty, gdy konfiguracja nie mówi inaczej
JARVO_CZEKA = 0.15              # od takiej części czasu czekania na procesor Jarvo odpowiada wolniej (na co dzień 0,01–0,03)
SWIEZY_S = 20.0                 # obraz panelu
ROZPED_S = 60.0                 # tyle praca się rozpędza: do tej chwili liczy się rezerwacja, potem prawdziwe zużycie
BEZ_PROCESU_S = 90.0            # rezerwacja bez procesu, który by ją trzymał
ZAPAS_WLASCICIELA = 1.0
SWIEZE_ZDALNE_S = 300.0         # pomiar maszyny młodszy niż tyle jest jej obciążeniem
MILCZY_S = 600.0                # maszyna, która milczy w kolejnych pomiarach dłużej niż tyle, jest niedostępna
TLO_PUSTEGO = 0.25              # tyle limitu może brać tło (panel, usługi, system) na komputerze, na którym nikt nie pracuje
ZDALNE_CO_S = 45.0              # pytanie o wolną maszynę nie mierzy częściej
LIMIT_POMIARU_S = 60.0
OBCIAZA = 0.2                   # praca od tylu rdzeni zajmuje komputer (tak samo liczy blok przed turą)
KONIEC_POMIARU_S = 2.0          # tyle przerwany pomiar ma na oddanie wyjścia
WINDOWS = os.name == "nt"


def _obok(nazwa: str):
    """Moduł z tego samego katalogu pod nazwą wtyczki HQ (`_load` w plugin_api.py), jeden na proces."""
    pelna = f"jarvo_hq_{nazwa}"
    mod = sys.modules.get(pelna)
    if mod is None:
        spec = importlib.util.spec_from_file_location(pelna, Path(__file__).with_name(f"{nazwa}.py"))
        mod = importlib.util.module_from_spec(spec)
        sys.modules[pelna] = mod
        try:
            spec.loader.exec_module(mod)
        except BaseException:
            sys.modules.pop(pelna, None)
            raise
    return mod


def liczba(x: Any, domyslna: float | None = 0.0) -> float | None:
    """Skończona liczba z cudzego JSON-a albo wartość domyślna."""
    return float(x) if isinstance(x, (int, float)) and not isinstance(x, bool) and math.isfinite(x) else domyslna


def czytaj(plik: Path) -> dict:
    try:
        d = json.loads(Path(plik).read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return {}
    return d if isinstance(d, dict) else {}


def lista(d: Any, klucz: str) -> list[dict]:
    v = d.get(klucz) if isinstance(d, Mapping) else None
    return [x for x in v if isinstance(x, dict)] if isinstance(v, list) else []


def zapisz(plik: Path, dane: dict) -> None:
    """Zapis całego pliku naraz, tylko dla właściciela (nazwy i opisy prac)."""
    plik.parent.mkdir(parents=True, exist_ok=True)
    fd, tmp = tempfile.mkstemp(prefix=f".{plik.name}.", suffix=".tmp", dir=str(plik.parent))
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as f:
            json.dump(dane, f, ensure_ascii=False)
        _obok("przenosne").zastap(tmp, plik)
    except BaseException:
        try:
            os.unlink(tmp)
        except OSError:
            pass
        raise


# ----------------------------------------------------------------------------------------------- konfiguracja

@dataclass(frozen=True)
class Maszyna:
    id: str
    nazwa: str
    wzory: tuple[str, ...] = ()
    rdzenie: float = 0.0
    ciezka: bool = False            # przyjmuje ciężką pracę zamiast serwera
    jak: str = ""                   # jak tam pójść: polecenie albo zdanie dla agenta


@dataclass(frozen=True)
class Konfiguracja:
    limit: float = LIMIT
    maszyny: tuple[Maszyna, ...] = ()
    # polecenie, które wypisuje {"<id>": {"stan", "cpu" (%), "rdzenie", "pamiec", "pamiec_razem", "at"}}
    pomiar: tuple[str, ...] = ()

    @classmethod
    def z(cls, d: Mapping) -> "Konfiguracja":
        """Wpis z błędem nie zabiera pozostałych maszyn; powtórzone id liczy się raz."""
        def napisy(v) -> tuple[str, ...]:
            return tuple(x for x in v if isinstance(x, str) and x) if isinstance(v, list) else ()
        maszyny = {}
        for m in lista(d, "maszyny"):
            id_ = m.get("id")
            if isinstance(id_, str) and id_ and id_ != SERWER and id_ not in maszyny:
                maszyny[id_] = Maszyna(id_, str(m.get("nazwa") or id_), napisy(m.get("wzory")),
                                       max(0.0, liczba(m.get("rdzenie"))), m.get("ciezka") is True, str(m.get("jak") or ""))
        limit = liczba(d.get("limit"), LIMIT)
        return cls(limit if 0 < limit <= 1 else LIMIT, tuple(maszyny.values()), napisy(d.get("pomiar")))

    @classmethod
    def wczytaj(cls, konfig: Path) -> "Konfiguracja":
        return cls.z(czytaj(Path(konfig) / PLIK_MASZYN))

    def zdalne(self) -> dict[str, tuple[str, ...]]:
        return {m.id: m.wzory for m in self.maszyny}


def stan_maszyny(zajete: float, rdzenie: float, limit: float) -> str:
    udzial = zajete / max(0.1, rdzenie * limit)
    return "pelna" if udzial >= 0.9 else "zajeta" if udzial >= 0.6 else "wolna"


def serwer_json(o, limit: float) -> dict:
    """Wiersz serwera w obrazie. Pełna para to jeszcze nie przeciążenie: prace w tle ustępują Jarvowi, więc
    przeciążony jest dopiero serwer, na którym żywy Jarvo naprawdę czeka na procesor."""
    stan = stan_maszyny(o.zajete + o.zabrane, o.rdzenie, limit)
    if stan != "wolna" and o.jarvo_czeka is not None and o.jarvo_czeka >= JARVO_CZEKA:
        stan = "przeciazona"
    return {"id": SERWER, "rdzenie": o.rdzenie, "limit": limit, "zajete": round(o.zajete, 2),
            "zabrane": round(o.zabrane, 2), "pamiec_razem": o.pamiec_razem, "pamiec_zajeta": o.pamiec_zajeta,
            "jarvo_czeka": o.jarvo_czeka, "stan": stan}


# ----------------------------------------------------------------------------------------------- rozstrzygnięcie

@dataclass
class Prosba:
    kto: str = ""                       # właściciel w obrazie (`s:op/Nazwa`, `karta:t_…`, `sesja:…`), pusty = nieznany
    nazwa: str = ""
    opis: str = ""
    rdzenie: float = 1.0
    minuty: float | None = None
    wlasciciel: bool | None = None      # czeka na to właściciel; None = rozstrzyga obraz
    pid: int | None = None              # proces, który trzyma rezerwację


@dataclass
class Odpowiedz:
    wynik: str                          # wolne | idz | czekaj
    wolne: float = 0.0
    maszyna: Maszyna | None = None
    zajete: dict = field(default_factory=dict)      # {kto, opis, rdzenie, od, do}
    za_maly: bool = False               # wolne, ale praca prosi o więcej, niż ten komputer ma w limicie
    bez_pomiaru: bool = False           # na tym systemie liczą się tylko rdzenie i rezerwacje


def _nazwana(p: Mapping) -> bool:
    return p.get("rodzaj") not in ("tlo", "system")


def _praca_floty(p: Mapping) -> bool:
    # Usługę można wskazać jako zajmującą serwer, ale nie obiecać, że odda procesor.
    return _nazwana(p) and p.get("rodzaj") != "usluga"


def _czyja(p: Mapping, kto: str) -> bool:
    return bool(kto) and (p.get("id") == kto or kto in (p.get("klucze") or ()))


def _wlasciciela(obraz: Mapping, p: Prosba) -> bool:
    if p.wlasciciel is not None:
        return p.wlasciciel
    return any(_czyja(x, p.kto) and x.get("wlasciciel") is True for x in lista(obraz, "prace"))


def rozstrzygnij(obraz: Mapping, rezerwacje_: list[dict], p: Prosba, konf: Konfiguracja, teraz: float) -> Odpowiedz:
    """Czyste rozstrzygnięcie: obraz floty, żywe rezerwacje i pytanie → odpowiedź."""
    prace = lista(obraz, "prace")
    maszyny = {m.get("id"): m for m in lista(obraz, "maszyny")}
    serwer = maszyny.get(SERWER) or {}
    rdzenie = liczba(serwer.get("rdzenie")) if serwer else float(os.cpu_count() or 0)
    pojemnosc = rdzenie * konf.limit
    at = liczba(obraz.get("at"), None)
    wszystko = liczba(serwer.get("zajete"), -1) if serwer else 0.0
    zabrane = liczba(serwer.get("zabrane", 0), -1)
    wiarygodny = rdzenie > 0 and wszystko >= 0 and zabrane >= 0 and (
        not serwer or (serwer.get("stan") not in ("nieznana", "niedostepna") and at is not None and 0 <= teraz - at < SWIEZY_S))
    pierwszy = _wlasciciela(obraz, p)

    def cpu(x: Mapping) -> float:
        return liczba(x.get("cpu"))

    # Plan bez procesu (także wyjazd na maszynę) trzyma miejsce przez całe BEZ_PROCESU_S.
    # Dopiero pomiar po rozpędzie polecenia zastępuje jego rezerwację. Wspólne CPU sesji
    # można odliczyć tylko raz, nawet jeśli ma kilka poleceń lub kilka kluczy.
    rezerwa = 0.0
    odliczono = {}
    lokalne = [r for r in rezerwacje_ if r.get("maszyna") == SERWER and (not pierwszy or r.get("wlasciciel") is True)]
    for r in lokalne:
        ile = max(0.0, liczba(r.get("rdzenie"), 1.0))
        od = liczba(r.get("od"))
        if r.get("pid") is not None and serwer and wiarygodny and at > od:
            if at - od >= ROZPED_S:
                continue
            x = next((x for x in prace if _czyja(x, str(r.get("kto") or ""))), None)
            if x:
                klucz = x.get("id")
                widac = min(ile, max(0.0, cpu(x) - odliczono.get(klucz, 0.0)))
                odliczono[klucz] = odliczono.get(klucz, 0.0) + widac
                ile -= widac
        rezerwa += ile

    if pierwszy:
        # praca w tle ustępuje: licznikiem jest to, co zostanie, gdy odda procesor
        ustapi = sum(cpu(x) for x in prace if _praca_floty(x) and not x.get("wlasciciel") and not _czyja(x, p.kto))
        zajete = max(0.0, wszystko - ustapi) + zabrane + rezerwa
    else:
        czeka = any(x.get("wlasciciel") and _praca_floty(x) and not _czyja(x, p.kto) for x in prace)
        zajete = wszystko + zabrane + rezerwa + (ZAPAS_WLASCICIELA if czeka else 0.0)
    wolne = pojemnosc - zajete
    # Całego limitu nikt nie dostanie, bo trochę bierze zawsze tło (panel, usługi, system). Na komputerze, na którym nikt
    # z floty nie pracuje, wystarcza więc reszta poza tłem, ile by praca nie prosiła. Obok cudzej pracy musi się zmieścić
    # cała prośba. Rezerwacja i tak zapisuje tyle, o ile prosi.
    pusty = not lokalne and not any(_praca_floty(x) and not _czyja(x, p.kto) and (not pierwszy or x.get("wlasciciel") is True)
                                    and cpu(x) >= OBCIAZA for x in prace)
    potrzeba = _potrzeba(p, pojemnosc, wszystko - sum(cpu(x) for x in prace if _praca_floty(x)), pusty)
    miesci_sie = wiarygodny and wolne >= potrzeba
    if miesci_sie and p.rdzenie <= pojemnosc:
        return Odpowiedz("wolne", wolne=wolne, bez_pomiaru=not serwer)
    kto = _najciezsza(prace, rezerwacje_, p)

    def miejsce_na(m: Maszyna) -> tuple[float, float] | None:
        """(wolne rdzenie maszyny, ile praca ich potrzebuje); None = nie bierze ciężkiej pracy albo nie wiadomo, co z nią."""
        s = maszyny.get(m.id)
        if not m.ciezka or s is None or s.get("stan") not in ("wolna", "zajeta", "pelna", "spi"):
            return None
        pomiar_at = liczba(s.get("pomiar_at"), None)
        ile = liczba(s.get("rdzenie", m.rdzenie))
        if pomiar_at is None or not 0 <= teraz - pomiar_at < SWIEZE_ZDALNE_S or ile <= 0:
            return None
        zmierzone = 0.0 if s["stan"] == "spi" and not s.get("kto") else liczba(s.get("zajete"), -1)
        if zmierzone < 0:
            return None
        zapas = sum(liczba(r.get("rdzenie"), 1.0) for r in rezerwacje_ if r.get("maszyna") == m.id)
        pusta = not s.get("kto") and not zapas and p.rdzenie <= ile
        return ile * konf.limit - zmierzone - zapas, _potrzeba(p, ile * konf.limit, zmierzone, pusta)

    wolne_maszyny = [(m, *w) for m in konf.maszyny if (w := miejsce_na(m)) is not None]
    # najpierw maszyna, na której mieści się cała prośba, potem pusta, na której ruszy tak jak tutaj
    cel = next((m for m, ma, _ile in wolne_maszyny if ma >= p.rdzenie), None)
    if cel is None and miesci_sie:
        return Odpowiedz("wolne", wolne=wolne, za_maly=True, bez_pomiaru=not serwer)
    if cel is None:
        cel = next((m for m, ma, ile in wolne_maszyny if ma >= ile), None)
    return Odpowiedz("idz", maszyna=cel, zajete=kto) if cel else Odpowiedz("czekaj", zajete=kto)


def _potrzeba(p: Prosba, pojemnosc: float, tlo: float, pusty: bool) -> float:
    """Ile wolnych rdzeni wystarcza tej prośbie: cała prośba, a na pustym komputerze ze zwykłym tłem najwyżej to, co
    zostaje poza nim (dziesiąta część limitu to luz na wahania)."""
    tlo = max(0.0, tlo)
    return min(p.rdzenie, pojemnosc * 0.9 - tlo) if pusty and tlo <= pojemnosc * TLO_PUSTEGO else p.rdzenie


def _najciezsza(prace: list[dict], rezerwacje_: list[dict], p: Prosba) -> dict:
    """Kto trzyma serwer: praca z największym zużyciem poza pytającą (z pracami w tle, które sama puściła),
    a przy pustym pomiarze największa rezerwacja."""
    def razem(x: Mapping) -> float:
        ile = liczba(x.get("cpu"))
        if x.get("rodzaj") == "podagent":
            ile += sum(liczba(y.get("cpu")) for y in prace if y.get("rodzic") == x.get("id") and y.get("rodzaj") == "praca")
        return ile
    x = max((x for x in prace if _nazwana(x) and not _czyja(x, p.kto) and razem(x) >= 0.2), key=razem, default=None)
    if x is not None:
        r = next((r for r in rezerwacje_ if _czyja(x, str(r.get("kto") or ""))), {})
        return {"kto": str(x.get("nazwa") or ""), "opis": str(r.get("opis") or x.get("opis") or ""), "rdzenie": razem(x),
                "od": liczba(x.get("od"), None), "do": liczba(r.get("do"), None) or liczba(x.get("do"), None)}
    r = max((r for r in rezerwacje_ if r.get("maszyna") == SERWER),
            key=lambda r: liczba(r.get("rdzenie")), default=None)
    if r is None:
        return {}
    return {"kto": str(r.get("nazwa") or ""), "opis": str(r.get("opis") or ""), "rdzenie": liczba(r.get("rdzenie")),
            "od": liczba(r.get("od"), None), "do": liczba(r.get("do"), None)}


# ----------------------------------------------------------------------------------------------- rezerwacje

def start_procesu(pid: int) -> str | None:
    """Znak konkretnego procesu, żeby numer użyty ponownie nie trzymał cudzej rezerwacji; None = nie działa."""
    if pid <= 0:
        return None
    if sys.platform.startswith("linux"):
        try:
            pola = Path(f"/proc/{pid}/stat").read_text(errors="replace").rpartition(")")[2].split()
            return None if pola[0] in ("Z", "X") else pola[19]
        except (OSError, IndexError):
            return None
    if WINDOWS:
        return _start_windows(pid)
    try:
        r = subprocess.run(["/bin/ps", "-o", "stat=,lstart=", "-p", str(pid)], capture_output=True, text=True, timeout=5,
                           env={"LC_ALL": "C", "TZ": "UTC"})
    except (OSError, subprocess.TimeoutExpired):
        return None
    stan, _, start = r.stdout.strip().partition(" ")
    return start.strip() if start and not stan.startswith("Z") else None


def _start_windows(pid: int) -> str | None:
    import ctypes
    from ctypes import wintypes
    k = ctypes.WinDLL("kernel32", use_last_error=True)
    k.OpenProcess.restype = wintypes.HANDLE
    uchwyt = k.OpenProcess(0x1000, False, pid)               # PROCESS_QUERY_LIMITED_INFORMATION
    if not uchwyt:
        return None
    uchwyt = wintypes.HANDLE(uchwyt)
    try:
        czasy = [wintypes.FILETIME() for _ in range(4)]
        kod = wintypes.DWORD()
        if not k.GetExitCodeProcess(uchwyt, ctypes.byref(kod)) or kod.value != 259 \
                or not k.GetProcessTimes(uchwyt, *(ctypes.byref(c) for c in czasy)):
            return None                                      # 259 = STILL_ACTIVE
        return str(czasy[0].dwHighDateTime << 32 | czasy[0].dwLowDateTime)
    finally:
        k.CloseHandle(uchwyt)


def _zywa(r: Mapping, teraz: float) -> bool:
    pid = r.get("pid")
    if pid is None:
        return teraz - liczba(r.get("od")) < BEZ_PROCESU_S
    return type(pid) is int and bool(r.get("start")) and start_procesu(pid) == r["start"]


def rezerwacje(stan: Path, teraz: float) -> list[dict]:
    """Żywe rezerwacje; do odczytu bez blokady (zapis jest atomowy)."""
    return [r for r in lista(czytaj(Path(stan) / PLIK_REZERWACJI), "lista") if _zywa(r, teraz)]


def zapytaj(stan: Path, konf: Konfiguracja, p: Prosba, *, zegar: Callable[[], float] = time.time) -> Odpowiedz:
    """Zapytaj o miejsce i od razu je zajmij. Odczyt i zapis rezerwacji idą pod jedną blokadą; pomiar pozostałych
    maszyn (do minuty) idzie poza nią, a po nim rozstrzygnięcie zaczyna się od nowa."""
    stan = Path(stan)
    stan.mkdir(parents=True, exist_ok=True)
    obraz, zmierzone = swiezy_obraz(stan, konf, zegar()), not konf.maszyny
    while True:
        with _obok("przenosne").zamek(stan / "flota-rezerwacje.lock"):
            teraz = zegar()
            zajete = _bez_wlasnej(rezerwacje(stan, teraz), p)
            odp = rozstrzygnij(obraz, zajete, p, konf, teraz)
            # za mały komputer też pyta o maszyny: któraś może wziąć całą pracę
            if zmierzone or (odp.wynik == "wolne" and not odp.za_maly):
                maszyna = SERWER if odp.wynik == "wolne" else odp.maszyna.id if odp.maszyna else None
                if maszyna:
                    # na inną maszynę praca dopiero pojedzie: rezerwacja trzyma miejsce przez chwilę, potem widać pomiar
                    pid = p.pid if maszyna == SERWER else None
                    zajete.append({"kto": p.kto, "nazwa": p.nazwa, "opis": p.opis, "maszyna": maszyna, "rdzenie": p.rdzenie,
                                   "od": teraz, "do": teraz + p.minuty * 60 if p.minuty else None, "pid": pid,
                                   "start": start_procesu(pid) if pid else None, "wlasciciel": _wlasciciela(obraz, p)})
                    zapisz(stan / PLIK_REZERWACJI, {"lista": zajete})
                return odp
        # tutaj nie ma miejsca na całą pracę: dokąd iść, mówi świeży stan pozostałych maszyn
        odswiez_zdalne(stan, konf, ZDALNE_CO_S, zegar=zegar)
        obraz, zmierzone = swiezy_obraz(stan, konf, zegar()), True
        doloz_zdalne(stan, konf, obraz, zegar())


def _bez_wlasnej(lista_: list[dict], p: Prosba) -> list[dict]:
    """Rezerwacje innych prac. Polecenie zastępuje rezerwację swojego procesu, a bez niej jedną, którą ta sama praca
    dostała, gdy przedtem tylko zapytała. Samo pytanie niczego nie zastępuje: dwa równoległe z tym samym opisem to
    mogą być dwie prace (drugie dostaje „czekaj”, najdłużej do końca BEZ_PROCESU_S)."""
    if p.pid is None:
        return lista_
    swoja = next((r for r in lista_ if r.get("pid") == p.pid), None) or next(
        (r for r in lista_ if p.kto and p.opis and r.get("pid") is None and r.get("maszyna") == SERWER
         and r.get("kto") == p.kto and r.get("opis") == p.opis and r.get("rdzenie") == p.rdzenie), None)
    return [r for r in lista_ if r is not swoja]


def _nazwa(kto: str, sesje: Mapping) -> str:
    if kto.startswith("j:"):
        kto = re.sub(r"\.(service|scope)$", "", kto)
    if kto.startswith(("s:", "j:jarvo-sesja@")) and "/" not in kto:
        klucz = kto[2:] if kto.startswith("s:") else kto.removeprefix("j:jarvo-sesja@")
        for k, s in sesje.items():
            if str(k).strip().lower() == klucz and isinstance(s, dict) and s.get("nazwa"):
                return str(s["nazwa"])
    return re.split(r"[/:]", kto)[-1]


def _z_pomiaru(kto: str, z, sesje: Mapping) -> dict:
    if kto == "system":
        rodzaj = "system"
    elif kto == "silnik" or not z.procesy:
        rodzaj = "tlo"
    elif kto.startswith("j:"):
        rodzaj = "usluga"
    elif kto.startswith("karta:"):
        rodzaj = "karta"
    elif kto.startswith("s:") and "/" in kto:
        rodzaj = "podagent"
    else:
        rodzaj = "rozmowa"
    # Bez osi chronimy żywą rozmowę Hermesa. Sam profil, karta ani całodzienna sesja omp
    # nie świadczą o tym, że czeka człowiek. Po zakończeniu procesu zostaje tylko średnia CPU.
    return {"id": kto, "nazwa": _nazwa(kto, sesje), "cpu": round(z.cpu, 2), "rodzaj": rodzaj,
            "wlasciciel": rodzaj == "rozmowa" and kto.startswith("sesja:")}


def swiezy_obraz(stan: Path, konf: Konfiguracja, teraz: float) -> dict:
    """Obraz z panelu, a gdy panel nie działa, własny pomiar jednej sekundy (prace bez opisów)."""
    d = czytaj(Path(stan) / PLIK_OBRAZU)
    at = liczba(d.get("at"), None)
    swiezy = at is not None and 0 <= teraz - at < SWIEZY_S
    byl_pomiar = any(m.get("id") == SERWER for m in lista(d, "maszyny"))
    if swiezy and byl_pomiar:
        return d
    zuzycie = _obok("flota_zuzycie")
    maszyny, prace, pomiar = [], lista(d, "prace") if swiezy else [], zuzycie.Pomiar.nowy()
    if pomiar is not None:
        sesje = czytaj(Path(stan).parent / "konfig" / "sesje.json")
        reguly = zuzycie.Reguly(sesje=sesje_omp(sesje, str(Path.home())), zdalne=konf.zdalne())
        pomiar.zmierz(reguly)
        time.sleep(1)
        if (o := pomiar.zmierz(reguly)) is not None:
            maszyny.append(serwer_json(o, konf.limit))
            # Świeża lista bez liczników zna zleceniodawcę i dopiski. CPU wyłącznie z nowego pomiaru.
            for p in prace:
                klucze = p["klucze"] if isinstance(p.get("klucze"), list) else ()
                p["cpu"] = round(sum(z.cpu for k in (p.get("id"), *klucze)
                                     if isinstance(k, str) and (z := o.prace.pop(k, None)) is not None), 2)
            prace.extend(_z_pomiaru(k, z, sesje) for k, z in o.prace.items())
    if not maszyny and (pomiar is not None or byl_pomiar):
        # Brak liczników na tym systemie to co innego niż awaria dotychczasowego pomiaru.
        maszyny.append({"id": SERWER, "stan": "nieznana"})
    return {"at": teraz, "maszyny": maszyny, "prace": prace}


# ----------------------------------------------------------------------------------------------- pozostałe maszyny

def _wyjscie(argv: tuple[str, ...], limit: float) -> str:
    """Wyjście polecenia pomiaru; po limicie czasu ginie razem ze swoimi procesami potomnymi (na Windows Job Object
    z edytor.py). Potomek, który przeszedł do własnej grupy, nie jest ruszany, ale też nikt nie czeka na jego wyjście."""
    kw: dict = {"creationflags": getattr(subprocess, "CREATE_NO_WINDOW", 0)} if WINDOWS else {"start_new_session": True}
    proc = subprocess.Popen(argv, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, **kw)
    if WINDOWS:
        _obok("edytor").przypnij_drzewo(proc)
    try:
        wyjscie = proc.communicate(timeout=limit)[0]
        return wyjscie.decode("utf-8", "replace") if proc.returncode == 0 else ""
    except subprocess.TimeoutExpired:
        if WINDOWS:
            _obok("edytor").zabij_drzewo(proc)
        elif proc.returncode is None:       # nieodebrany proces trzyma swój numer: grupa jest na pewno nasza
            with contextlib.suppress(OSError):
                os.killpg(proc.pid, signal.SIGKILL)
        with contextlib.suppress(subprocess.TimeoutExpired):
            proc.communicate(timeout=KONIEC_POMIARU_S)
            return ""
        if not WINDOWS:                     # na Windows wyjście czyta wątek: zamknięcie czekałoby razem z nim
            proc.stdout.close()
        with contextlib.suppress(subprocess.TimeoutExpired):
            proc.wait(KONIEC_POMIARU_S)
        return ""


def odswiez_zdalne(stan: Path, konf: Konfiguracja, co_s: float, *, limit: float = LIMIT_POMIARU_S,
                   zegar: Callable[[], float] = time.time) -> bool:
    """Obciążenie pozostałych maszyn poleceniem z konfiguracji, gdy ostatnie pytanie jest starsze niż `co_s` sekund.
    Maszyna, o której polecenie teraz milczy, zostaje przy ostatnim pomiarze, dopóki ten jest świeży
    (`SWIEZE_ZDALNE_S`), a po `MILCZY_S` jest niedostępna; pozostałe dostają świeży. Maszyna usunięta z listy znika też stąd.
    Mierzy jeden proces naraz: kto pyta w tym samym czasie, czeka na jego wynik, zamiast uruchamiać swój pomiar."""
    if not konf.pomiar:
        return False
    with _obok("przenosne").zamek(Path(stan) / "flota-zdalne.lock"):
        return _odswiez(Path(stan) / PLIK_ZDALNYCH, konf, co_s, limit, zegar)


def _odswiez(plik: Path, konf: Konfiguracja, co_s: float, limit: float, zegar: Callable[[], float]) -> bool:
    stare = czytaj(plik)
    teraz = zegar()
    if 0 <= teraz - liczba(stare.get("at")) < co_s:
        return False
    try:
        nowe = json.loads(_wyjscie(konf.pomiar, limit) or "{}")
    except (OSError, ValueError):
        nowe = {}
    nowe = nowe if isinstance(nowe, dict) else {}
    byly = stare.get("maszyny") if isinstance(stare.get("maszyny"), dict) else {}
    maszyny = {}
    for m in konf.maszyny:
        if isinstance(nowe.get(m.id), dict):
            z = nowe[m.id]
            z["widziana"] = teraz
            z.pop("milczy_od", None)
        else:
            # Przerwa bez pytań nie jest milczeniem. Nie przesuwaj daty ostatniej odpowiedzi.
            z = byly[m.id] if isinstance(byly.get(m.id), dict) else {}
            z.setdefault("milczy_od", teraz)
        maszyny[m.id] = z
    zapisz(plik, {"at": zegar(), "maszyny": maszyny})
    return True


def doloz_zdalne(stan: Path, konf: Konfiguracja, obraz: dict, teraz: float) -> None:
    """Ostatni pomiar maszyn dołożony do obrazu; maszyna spoza obrazu dostaje swój wiersz. Pomiar starszy niż
    SWIEZE_ZDALNE_S nic nie mówi o teraz: stan jest `nieznana`, a nie sprzed pół godziny. Tak samo maszyna, której pomiar jest ustawiony,
    a jeszcze nie odpowiedziała: brak odpowiedzi nie znaczy, że jest wolna."""
    d = czytaj(Path(stan) / PLIK_ZDALNYCH)
    pomiary = d.get("maszyny") if isinstance(d.get("maszyny"), dict) else {}
    maszyny = obraz.setdefault("maszyny", [])
    poczatki = obraz.get("zajete_od")
    for m in konf.maszyny:
        w = next((x for x in maszyny if x.get("id") == m.id), None)
        if w is None:
            w = {"id": m.id, "nazwa": m.nazwa, "rdzenie": m.rdzenie, "ciezka": m.ciezka, "kto": []}
            maszyny.append(w)
        z = pomiary.get(m.id)
        # Wiersz mógł przyjść z wcześniejszego obrazu panelu. Brak nowej próbki nie jest zerowym CPU.
        w.update(stan="nieznana", zajete=None, pomiar_at=None, pamiec_zajeta=None, pamiec_razem=None)
        if not isinstance(z, dict):
            continue
        widziana = liczba(z.get("widziana"), None)
        at = widziana if z.get("at") is None else liczba(z["at"], None)
        milczy_od = liczba(z.get("milczy_od"), None)
        if milczy_od is not None and liczba(d.get("at")) - milczy_od >= MILCZY_S:
            w["stan"] = "niedostepna"
            continue
        if widziana is None or at is None or not 0 <= teraz - widziana < SWIEZE_ZDALNE_S \
                or not 0 <= teraz - at < SWIEZE_ZDALNE_S:
            continue
        pomiar_at = min(at, widziana)
        if w.get("kto"):
            # Pierwsze polecenie starej pracy lub nowa praca na zajętej maszynie unieważnia stary odczyt.
            od = liczba(poczatki.get(m.id)) if isinstance(poczatki, dict) else 0
            if pomiar_at < od or any(p.get("id") in w["kto"] and liczba(p.get("od")) > pomiar_at
                                    for p in lista(obraz, "prace")):
                continue
        rdzenie = m.rdzenie if z.get("rdzenie") is None else liczba(z["rdzenie"])
        if z.get("stan") in ("suspended", "paused"):
            w["stan"] = "spi"
        elif z.get("stan") == "running":
            cpu = liczba(z.get("cpu"), -1)
            if rdzenie <= 0 or not 0 <= cpu <= 100:
                continue
            w["zajete"] = round(cpu / 100 * rdzenie, 2)
            w["stan"] = stan_maszyny(w["zajete"], rdzenie, konf.limit)
            w.update(pamiec_zajeta=liczba(z.get("pamiec"), None), pamiec_razem=liczba(z.get("pamiec_razem"), None))
        else:
            w["stan"] = "niedostepna"
            continue
        w.update(rdzenie=rdzenie, pomiar_at=pomiar_at)


# ----------------------------------------------------------------------------------------------- kto pyta, zdania

def sesje_omp(sesje: Mapping, dom: str) -> dict[str, str]:
    """Klucz rozmówcy omp → katalog transkryptów z `sesje.json` (z rozwiniętym `~`)."""
    out = {}
    for klucz, s in sesje.items():
        panel = s.get("panel") if isinstance(s, dict) else None
        katalog = panel.get("sesje") if isinstance(panel, dict) else None
        if isinstance(katalog, str) and katalog:
            out[str(klucz).strip().lower()] = dom + katalog[1:] if katalog.startswith("~") else katalog
    return out


def pytajacy(env: Mapping[str, str], sesje: Mapping, obraz: Mapping) -> tuple[str, str]:
    """(właściciel w obrazie, nazwa): podagent i sesja omp z `PI_SESSION_FILE`, zadanie i sesja Hermesa z otoczenia."""
    dom = str(Path.home()) if WINDOWS else env.get("HOME") or str(Path.home())
    kto = ""
    if env.get("PI_SESSION_FILE"):
        kto = _obok("flota_zuzycie").z_pliku_sesji(env["PI_SESSION_FILE"], sesje_omp(sesje, dom)) or ""
    if not kto and env.get("HERMES_KANBAN_TASK"):
        kto = f"karta:{env['HERMES_KANBAN_TASK']}"
    if not kto and env.get("HERMES_SESSION_ID"):
        kto = f"sesja:{env['HERMES_SESSION_ID']}"
    praca = next((x for x in lista(obraz, "prace") if _czyja(x, kto)), None)
    if praca:
        return str(praca.get("id") or kto), str(praca.get("nazwa") or _nazwa(kto, sesje))
    return kto, _nazwa(kto, sesje)


def po_angielsku(user_md: Path) -> bool:
    """Język właściciela z pola „Język” profilu (`user/USER.md`), jak wiedza/plugin/tematy.py `angielski`."""
    try:
        profil = Path(user_md).read_text(encoding="utf-8", errors="replace")[:20000]
    except OSError:
        return False
    return bool(re.search(r"^\s*-?\s*(?:Język|Language):\s*(?:angielski|english|en)\b", profil, re.I | re.M))


def w_json(odp: Odpowiedz) -> dict:
    zajete = {**odp.zajete, "rdzenie": round(liczba(odp.zajete.get("rdzenie")), 2)} if odp.zajete else {}
    if odp.wynik == "wolne":
        if odp.bez_pomiaru:
            return {"wynik": "wolne", "maszyna": SERWER, "pomiar": False, "niezarezerwowane": round(odp.wolne, 2)}
        return {"wynik": "wolne", "maszyna": SERWER, "wolne": round(odp.wolne, 2)}
    if odp.maszyna is not None:
        return {"wynik": "idz", "maszyna": odp.maszyna.id, "jak": odp.maszyna.jak, "zajete": zajete}
    return {"wynik": "czekaj", "zajete": zajete}


def zdanie(odp: Odpowiedz, *, en: bool = False, teraz: float | None = None) -> str:
    """Odpowiedź jednym zdaniem: kto, co, ile, od kiedy, do kiedy i dokąd iść."""
    teraz = time.time() if teraz is None else teraz

    def ile(x: float) -> str:
        return f"{x:.1f}" if en else f"{x:.1f}".replace(".", ",")

    def godz(ts: float) -> str:
        return time.strftime("%H:%M", time.localtime(ts))

    if odp.wynik == "wolne":
        wolne = ile(max(0.0, odp.wolne))
        if odp.bez_pomiaru:
            return f"Reserved on the server without a CPU measurement (unreserved cores before this request: {wolne})." if en \
                else f"Rezerwacja na serwerze bez pomiaru CPU (niezarezerwowane rdzenie przed pytaniem: {wolne})."
        return f"Free: go ahead on the server (free cores: {wolne})." if en \
            else f"Wolne: ruszaj na serwerze (wolne rdzenie: {wolne})."
    if odp.maszyna is not None:
        dokad = ("Go to " if en else "Idź na ") + odp.maszyna.nazwa + (f": {odp.maszyna.jak}" if odp.maszyna.jak else ".")
    else:
        dokad = "No machine is free right now: wait (--czekaj MINUTES) and ask again." if en \
            else "Wolnej maszyny teraz nie ma: poczekaj (--czekaj MINUTY) i zapytaj jeszcze raz."
    z = odp.zajete
    if not z.get("kto"):
        return f"The server is busy. {dokad}" if en else f"Serwer zajęty. {dokad}"
    t = ("The server is busy: " if en else "Serwer zajęty: ") + z["kto"] + (f" ({z['opis']})" if z.get("opis") else "")
    t += f", {ile(liczba(z.get('rdzenie')))} " + ("cores" if en else "rdzenia")
    if z.get("od"):
        t += (", since " if en else ", od ") + godz(z["od"])
    if z.get("do") and z["do"] > teraz:
        t += (", until about " if en else ", do ok. ") + godz(z["do"])
    return f"{t}. {dokad}"
