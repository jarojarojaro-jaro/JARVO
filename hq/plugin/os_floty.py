"""Oś zadań floty (docs/HQ.md „Oś floty”, JARO 28.11): każde zlecenie dowolnego agenta to jeden wpis od chwili zlecenia
do końca, żeby agent widział, co robią inni i które urządzenia są zajęte (28.11 test OLX i SMS Jarva stukały naraz
w telefon `first`), a JARO, co flota zrobiła dziś.

- **Baza** `<dane>/jarvo/state/os-floty.db` (WAL, tryb 0600): tabela `zadania` (kolumny w SCHEMAT) i `stan` (znaczniki
  ostatnio przeczytanego per źródło). Pisze tylko `Zbieracz` w wątku silnika panelu (`runda` co RUNDA_S); trasy,
  `jarvo flota os` i hak „Teraz we flocie” (wiedza/plugin/flota_teraz.py) czytają ją tylko do odczytu. `klucz` wpisu
  (`sesja:<id>`, `karta:<id>`) jak u strażnika telefonu: po nim zasoby i rozróżnienie sesji jednego profilu w haku.
- **Źródła** (agenci niczego nie dopisują): przebiegi panelu (`rozmowy.db`), karty (`kanban.db`), rutyny (`raporty.db`),
  sesje omp (`<skrzynka>/zrobione|bledy/*.json` spoza panelu i tura w toku ze `stan.json`), tury Telegrama Hermesa
  (dzierżawy tur w state.db przez czytnik panelu, tylko od wdrożenia) i zasoby z `<stan>/telefon-zadania.json`
  (strażnik telefonu w zgody/plugin). Brak źródła = pomija je. Tury zwykłej rozmowy panelu (`czat` w payloadzie albo
  we wpisie) nie są zadaniami: nie trafiają do osi ani do haka „Teraz we flocie”.
- **Wpis raz zapisany zostaje** (historia nie znika z rozmową): zbieracz zmienia stan, koniec, wynik i dokłada zasoby;
  pusty tytuł, prompt i wynik źródła nie zeruje zapisanych (np. treść przebiegu zerowana po 90 dniach).
- Tytuł, prompt i wynik przez `utajnij` (ochrona.py); prompt i wynik pełny ≤ 20 000 znaków, tytuł ≤ 120, wynik ≤ 300.
- **Trasy** (`dolacz`, GET tylko z karty panelu jak raporty.py): `GET /flota/os?dzien=RRRR-MM-DD&agent=<a>` →
  {dzien, dni, zadania: [skrót]}, `GET /flota/os?q=<fraza>&agent=<a[,b]>` → szukanie we wszystkich dniach
  (`szukaj`), `GET /flota/os/{id}` → {zadanie}; strumień `flota.os` {zadania: [skrót…]} z wpisami
  zmienionymi w obiegu (najwyżej ZDARZENIE_MAKS najnowszych). Jedyny zapis: `POST /flota/os/{id}/odwolaj` (tylko
  karta `k:t_…`, ochrona CSRF z routera wtyczki): `jarvo flota stop --json` osobnym procesem (`odwolaj_procesem`).
- **Szukanie** (JARO 28.11: „szukać wiadomości wysłanych”): kolumna `szukaj` = `normuj(tytuł, prompt, wynik pełny)`
  (małe litery bez znaków diakrytycznych, „żółw” → „zolw”), pisana przez zbieracz razem z wpisem; baza bez kolumny
  dostaje ją przy otwarciu przez zbieracz i wypełnia w miejscu. Każde słowo frazy musi wystąpić (`instr`), od
  najnowszych, ≤ SZUKAJ_MAKS wpisów z liczbą wszystkich trafień i fragmentem promptu albo wyniku przy trafieniu.
Czysty Python (sqlite3); testy: tests/test_os_floty.py.
"""

import asyncio
import datetime
import importlib.util
import json
import os
import re
import sqlite3
import stat
import subprocess
import sys
import threading
import time
import unicodedata
from pathlib import Path
from typing import Any, Callable, Iterable

RUNDA_S = 5.0
TYTUL_MAKS = 120
WYNIK_MAKS = 300
TEKST_MAKS = 20_000
ZAKLADKA_S = 120.0              # przebiegi i pliki skrzynki: tyle sekund przed znacznikiem czytamy jeszcze raz
WYNIK_WSTECZ_S = 2 * 86400      # odpowiedź Hermesa z state.db tylko dla przebiegów skończonych w tym czasie
ZAJETY_S = 600.0                # jak zgody/plugin _ZAJETY_S: krok na telefonie w tym czasie = telefon zajęty
ZDARZENIE_MAKS = 100
DNI_MAKS = 60
DZIEN_MAKS = 1000
ODCZYT_ZRODLA = ("same-origin", "none")
DZIEN_RE = re.compile(r"^\d{4}-\d{2}-\d{2}$")
AGENT_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9_.:-]{0,63}$")
ID_RE = re.compile(r"^[pkrto]:[A-Za-z0-9_.:@+/-]{1,300}$")
KARTA_RE = re.compile(r"k:(t_[0-9a-f]{4,32})")      # wpis karty; numer zadania jak KARTA w jarvo/sprzatanie_kart.py
POWOD_PANELU = "odwołane przyciskiem w panelu"
ODWOLAJ_S = 180.0               # `jarvo flota stop`: dwa wywołania Hermesa po ≤ 60 s i zatrzymanie procesów zadania
# launcher polecenia `jarvo`: w instalacji wtyczka leży w <dane>/plugins/, a kod Jarva w JARVO_REPO (ustawia nadzorca);
# w repo (testy) dwa katalogi nad wtyczką
START = Path(os.environ.get("JARVO_REPO") or Path(__file__).resolve().parents[2]) / "jarvo" / "start.py"
SZUKAJ_MAKS = 100
FRAZA_MAKS = 200
SLOWA_MAKS = 8
FRAGMENT_PRZED, FRAGMENT_PO = 50, 110
TYTUL_WIDAC = 40                # słowo dalej w tytule (na telefonie ucięte „…”) też dostaje fragment promptu

STANY_OTWARTE = ("w_toku", "pytanie")
STANY_KONCOWE = ("gotowe", "przerwane", "blad")
# przebiegi panelu (rozmowy.py STANY_*) → stan wpisu; `wlaczony` = dopisek w trakcie tury: stan tury, do której doszedł
STAN_PRZEBIEGU = {"kolejka": "w_toku", "wysylanie": "w_toku", "przyjety": "w_toku", "pracuje": "w_toku",
                  "czeka_na_ture": "w_toku", "zatrzymywanie": "w_toku", "dopisany": "w_toku",
                  "czeka_na_zgode": "pytanie", "gotowe": "gotowe", "wlaczony": "gotowe",
                  "zatrzymane": "przerwane", "przerwane": "przerwane", "anulowane": "przerwane",
                  "blad": "blad", "zgubione": "blad"}
# karty kanbana Hermesa: zlecona i nieskończona = w toku; zablokowana czeka na człowieka (needs_input i inne powody)
STAN_KARTY = {"triage": "w_toku", "todo": "w_toku", "ready": "w_toku", "scheduled": "w_toku", "running": "w_toku",
              "review": "w_toku", "blocked": "pytanie", "done": "gotowe", "failed": "blad"}
BLEDY_KARTY = ("crashed", "timed_out", "spawn_failed", "gave_up", "failed")
ZLECIL_KARTY = {"": "JARO", "user": "JARO", "dashboard": "JARO", "cli": "JARO", "operator": "Operator"}
# sesje omp: `zrodlo` wiadomości skrzynki → (zlecił, kanał); brak zrodla = Telegram (jarvo/sesje_omp.py)
ZRODLO_OMP = {"telegram": ("JARO", "telegram"), "terminal": ("JARO", "terminal"), "operator": ("Operator", "terminal"),
              "reczne": ("Operator", "terminal")}

KOLUMNY = ("id", "rodzaj", "agent", "zlecil", "kanal", "tytul", "prompt", "stan", "start_at", "koniec_at", "wynik",
           "wynik_pelny", "wywolania", "zasoby", "rodzic", "watek_id", "klucz")
SKROT = tuple(k for k in KOLUMNY if k not in ("prompt", "wynik_pelny")) + ("zmieniono_at",)

SCHEMAT = """
CREATE TABLE IF NOT EXISTS zadania (
  id TEXT PRIMARY KEY,
  rodzaj TEXT NOT NULL,
  agent TEXT NOT NULL,
  zlecil TEXT NOT NULL,
  kanal TEXT NOT NULL,
  tytul TEXT NOT NULL,
  prompt TEXT NOT NULL DEFAULT '',
  stan TEXT NOT NULL,
  start_at REAL,
  koniec_at REAL,
  wynik TEXT NOT NULL DEFAULT '',
  wynik_pelny TEXT NOT NULL DEFAULT '',
  wywolania INTEGER,
  zasoby TEXT NOT NULL DEFAULT '[]',
  rodzic TEXT,
  watek_id TEXT,
  klucz TEXT,
  zmieniono_at REAL NOT NULL,
  szukaj TEXT NOT NULL DEFAULT ''
);
CREATE INDEX IF NOT EXISTS zadania_start ON zadania(start_at);
CREATE INDEX IF NOT EXISTS zadania_stan ON zadania(stan);
CREATE TABLE IF NOT EXISTS stan (klucz TEXT PRIMARY KEY, wartosc TEXT NOT NULL);
"""
# 28.11 (Main): test OLX i SMS Jarva to były dwie sesje tego samego profilu `jarvo`; hak rozróżnia zadania po kluczu
# strażnika telefonu (zgody/plugin `_klucz_zadania`): `sesja:<session_id>` (przebieg, tura Telegrama) albo
# `karta:<task_id>`; omp i rutyny bez klucza. Baza sprzed tej zmiany dostaje kolumnę przy otwarciu.
INDEKS_KLUCZA = "CREATE INDEX IF NOT EXISTS zadania_klucz ON zadania(klucz)"

# Normalizacja szukania, ta sama w 65-os-floty.js (osfNormuj): małe litery, rozkład NFD bez znaków łączących
# U+0300–U+036F; litery bez rozkładu (ł, đ, ø, ı) wprost. Długość tekstu zostaje (fragment liczy pozycje na oryginale).
_BEZ_ROZKLADU = str.maketrans("łđøı", "ldoi")
_LACZACE = re.compile("[\u0300-\u036f]")


# ----------------------------------------------------------------------------------------------- pomocnicze

def _ro(plik: Path | str) -> sqlite3.Connection:
    conn = sqlite3.connect(Path(plik).resolve().as_uri() + "?mode=ro", uri=True, timeout=2, check_same_thread=False)
    conn.row_factory = sqlite3.Row
    return conn


def _stat_sciezki(p: Path) -> tuple[int, int, int, int] | None:
    """Tani znak zmiany pliku albo katalogu: (st_dev, st_ino, st_mtime_ns, st_size) albo None, gdy brak."""
    try:
        s = p.stat()
        return (s.st_dev, s.st_ino, s.st_mtime_ns, s.st_size)
    except OSError:
        return None


def _json(raw: Any, domyslna: Any) -> Any:
    if not isinstance(raw, str) or not raw:
        return domyslna
    try:
        return json.loads(raw)
    except ValueError:
        return domyslna


def _czy_czat(raw: Any) -> bool:
    """Payload przebiegu albo `dane` wpisu właściciela z `czat: true` (tura zwykłej rozmowy panelu)."""
    d = _json(raw, None)
    return isinstance(d, dict) and d.get("czat") is True


def tytul_z(tekst: str) -> str:
    """Pierwsza niepusta linia, białe znaki zwinięte, ≤ TYTUL_MAKS (z „…”, gdy ucięta)."""
    for linia in str(tekst or "").splitlines():
        linia = " ".join(linia.split())
        if linia:
            return linia if len(linia) <= TYTUL_MAKS else linia[:TYTUL_MAKS - 1].rstrip() + "…"
    return ""


def skrot_wyniku(tekst: str) -> str:
    t = " ".join(str(tekst or "").split())
    return t if len(t) <= WYNIK_MAKS else t[:WYNIK_MAKS - 1].rstrip() + "…"


def _czas_omp(tekst: Any) -> float | None:
    """`czas` wiadomości skrzynki ('%Y-%m-%d %H:%M:%S' albo ISO z 'T'), czas lokalny serwera."""
    try:
        return datetime.datetime.fromisoformat(str(tekst or "")).timestamp()
    except ValueError:
        return None


def _czas_tury(tura: Any) -> float | None:
    """Start tury z jej id (`20261128-190344-3cdc50`, czas lokalny)."""
    try:
        return datetime.datetime.strptime(str(tura or "")[:15], "%Y%m%d-%H%M%S").timestamp()
    except ValueError:
        return None


def _dzis(teraz: float | None = None) -> str:
    return time.strftime("%Y-%m-%d", time.localtime(time.time() if teraz is None else teraz))


def granice_dnia(dzien: str) -> tuple[float, float]:
    """[początek, koniec) dnia w strefie serwera (mktime liczy zmianę czasu)."""
    r, m, d = (int(x) for x in dzien.split("-"))
    return (time.mktime((r, m, d, 0, 0, 0, 0, 0, -1)), time.mktime((r, m, d + 1, 0, 0, 0, 0, 0, -1)))


def _wiersz(r: sqlite3.Row | dict, pola: Iterable[str]) -> dict:
    d = {k: r[k] for k in pola}
    if "zasoby" in d:
        d["zasoby"] = _json(d["zasoby"], [])
    return d


def normuj(*teksty: Any) -> str:
    """Tekst do szukania: małe litery bez znaków diakrytycznych („Żółw” → „zolw”), pola rozdzielone nową linią."""
    t = "\n".join(str(x or "") for x in teksty).lower().translate(_BEZ_ROZKLADU)
    return _LACZACE.sub("", unicodedata.normalize("NFD", t))


def slowa_frazy(fraza: Any) -> list[str]:
    """Znormalizowane słowa frazy bez powtórzeń (≤ SLOWA_MAKS); puste = brak szukania."""
    return list(dict.fromkeys(normuj(str(fraza or "")[:FRAZA_MAKS]).split()))[:SLOWA_MAKS]


def fragment(tekst: str, slowa: list[str]) -> str:
    """Wycinek tekstu wokół pierwszego trafienia któregoś słowa (białe znaki zwinięte, „…” na uciętych końcach)
    albo "" bez trafienia."""
    n, mapa = normuj(tekst), None
    if len(n) != len(tekst):                    # znak rozłożony inaczej (np. „e” i akcent osobno): pozycje znak po znaku
        czesci = [normuj(z) for z in tekst]
        n, mapa = "".join(czesci), [i for i, c in enumerate(czesci) for _ in c]
    pozycje = [i for i in (n.find(s) for s in slowa) if i >= 0]
    if not pozycje:
        return ""
    i = mapa[min(pozycje)] if mapa else min(pozycje)
    od, do = max(0, i - FRAGMENT_PRZED), min(len(tekst), i + FRAGMENT_PO)
    if od > 0:                                   # bez uciętego słowa na brzegach
        od = next((j + 1 for j in range(od, i) if tekst[j].isspace()), od)
    if do < len(tekst):
        do = next((j for j in range(do, max(i, do - 30), -1) if tekst[j].isspace()), do)
    w = " ".join(tekst[od:do].split())
    return ("…" if od > 0 else "") + w + ("…" if do < len(tekst) else "")


# ----------------------------------------------------------------------------------------------- odczyt

def lista(plik: Path | str, dzien: str | None = None, agent: str | None = None, *,
          teraz: float | None = None, q: str | None = None) -> dict:
    """{dzien, dni (z wpisami, malejąco, ≤ DNI_MAKS), zadania: [skrót]}: w toku i pytania na górze (od najstarszego
    startu; dziś wszystkie, inny dzień tylko jego), potem reszta dnia malejąco po starcie. `agent`: jeden albo kilku
    po przecinku. Niepusta fraza `q` zamiast dnia: wynik `szukaj` (wszystkie dni)."""
    if slowa_frazy(q):
        return szukaj(plik, q, agent)
    dzis = _dzis(teraz)
    dzien_ = dzien or dzis
    if not DZIEN_RE.match(dzien_):
        raise ValueError("zły dzień")
    if not Path(plik).is_file():
        return {"dzien": dzien_, "dni": [], "zadania": []}
    od, do = granice_dnia(dzien_)
    start = "COALESCE(start_at, koniec_at, zmieniono_at)"
    agenci = [a for a in (agent or "").split(",") if a]
    warunek, arg = (f"AND agent IN ({', '.join('?' * len(agenci))})", agenci) if agenci else ("", [])
    otwarte = "stan IN ('w_toku', 'pytanie')"
    conn = _ro(plik)
    try:
        dni = [r[0] for r in conn.execute(
            f"SELECT DISTINCT date({start}, 'unixepoch', 'localtime') AS d FROM zadania WHERE 1=1 {warunek} "
            "ORDER BY d DESC LIMIT ?", [*arg, DNI_MAKS]) if r[0]]
        gora = [_wiersz(r, SKROT) for r in conn.execute(
            f"SELECT * FROM zadania WHERE {otwarte} {warunek}"
            + ("" if dzien_ == dzis else f" AND {start} >= ? AND {start} < ?")
            + f" ORDER BY {start}, id", [*arg] + ([] if dzien_ == dzis else [od, do]))]
        reszta = [_wiersz(r, SKROT) for r in conn.execute(
            f"SELECT * FROM zadania WHERE NOT {otwarte} {warunek} AND {start} >= ? AND {start} < ? "
            f"ORDER BY {start} DESC, id DESC LIMIT ?", [*arg, od, do, DZIEN_MAKS])]
    finally:
        conn.close()
    return {"dzien": dzien_, "dni": dni, "zadania": gora + reszta}


def szukaj(plik: Path | str, q: str | None, agent: str | None = None, *, limit: int = SZUKAJ_MAKS) -> dict:
    """{q, trafien, agenci: {agent: trafienia bez filtra agenta}, zadania: [skrót + trafienie]}: wpisy ze wszystkimi
    słowami frazy w tytule, prompcie albo wyniku, ze wszystkich dni, od najnowszego startu, ≤ limit. `trafienie`:
    {pole: prompt|wynik, tekst: fragment} przy słowie spoza pierwszych TYTUL_WIDAC znaków tytułu, inaczej None."""
    slowa = slowa_frazy(q)
    wynik = {"q": str(q or "").strip()[:FRAZA_MAKS], "trafien": 0, "agenci": {}, "zadania": []}
    if not slowa or not Path(plik).is_file():
        return wynik
    agenci = [a for a in (agent or "").split(",") if a]
    conn = _ro(plik)
    try:
        if "szukaj" in {r[1] for r in conn.execute("PRAGMA table_info(zadania)")}:
            pole = "szukaj"
        else:                                    # baza sprzed kolumny (zbieracz jeszcze jej nie otworzył): wolniej
            conn.create_function("normuj", 3, normuj, deterministic=True)
            pole = "normuj(tytul, prompt, wynik_pelny)"
        warunek = " AND ".join(f"instr({pole}, ?) > 0" for _ in slowa)
        wynik["agenci"] = dict(conn.execute(
            f"SELECT agent, COUNT(*) AS n FROM zadania WHERE {warunek} GROUP BY agent ORDER BY n DESC, agent",
            slowa).fetchall())
        if agenci:
            warunek += f" AND agent IN ({', '.join('?' * len(agenci))})"
        start = "COALESCE(start_at, koniec_at, zmieniono_at)"
        wiersze = conn.execute(f"SELECT {', '.join(SKROT)}, prompt, wynik_pelny FROM zadania WHERE {warunek} "
                               f"ORDER BY {start} DESC, id DESC LIMIT ?", [*slowa, *agenci, limit]).fetchall()
    finally:
        conn.close()
    wynik["trafien"] = sum(n for a, n in wynik["agenci"].items() if not agenci or a in agenci)
    for r in wiersze:
        w = _wiersz(r, SKROT)
        w["trafienie"] = None
        tytul = normuj(r["tytul"])
        reszta = [s for s in slowa if not 0 <= tytul.find(s) < TYTUL_WIDAC]
        for nazwa, tekst in (("prompt", r["prompt"]), ("wynik", r["wynik_pelny"] or r["wynik"])):
            f = fragment(tekst or "", reszta) if reszta else ""
            if f:
                w["trafienie"] = {"pole": nazwa, "tekst": f}
                break
        wynik["zadania"].append(w)
    return wynik


def wpis(plik: Path | str, id_: str) -> dict | None:
    """Pełny wpis (z promptem i pełnym wynikiem) albo None."""
    if not Path(plik).is_file():
        return None
    conn = _ro(plik)
    try:
        r = conn.execute("SELECT * FROM zadania WHERE id = ?", (id_,)).fetchone()
    finally:
        conn.close()
    return _wiersz(r, (*KOLUMNY, "zmieniono_at")) if r else None


# ----------------------------------------------------------------------------------------------- zbieracz

def _tylko_wlasciciel(sciezka: Path) -> None:
    """Windows: tryb 0600 z `os.open` niczego tam nie chroni, więc baza dostaje listę dostępu tylko dla właściciela
    (przenosne.tryb_pliku, jak rozmowy.db). To ochrona pomocnicza: jej błąd nie zatrzymuje osi."""
    if os.name != "nt":
        return
    mod = sys.modules.get("jarvo_hq_przenosne")
    try:
        if mod is None:
            spec = importlib.util.spec_from_file_location("jarvo_hq_przenosne", Path(__file__).with_name("przenosne.py"))
            mod = importlib.util.module_from_spec(spec)
            spec.loader.exec_module(mod)
            sys.modules["jarvo_hq_przenosne"] = mod
        mod.tryb_pliku(sciezka, 0o600)
    except OSError:
        pass


class Zbieracz:
    """Zbiera wpisy osi ze źródeł (wołać z jednego wątku naraz: `runda` z pętli silnika). `czytnik`: czytnik.Czytnik
    panelu (tury Telegrama, odpowiedź Hermesa), `omp`: moduł omp_sesje, `agenci()`: profile Hermesa floty."""

    def __init__(self, plik: Path | str, *, dane: Path | str, rozmowy_db: Path | str, kanban_db: Path | str,
                 raporty_db: Path | str, telefony: Path | str, omp=None, czytnik=None,
                 agenci: Callable[[], Iterable[str]] | None = None, dom: Path | str | None = None,
                 utajnij: Callable[[str], str] | None = None, zegar: Callable[[], float] = time.time,
                 log: Callable[[str], None] | None = None):
        self.plik = Path(plik)
        self.dane = Path(dane)
        self.rozmowy_db, self.kanban_db, self.raporty_db = Path(rozmowy_db), Path(kanban_db), Path(raporty_db)
        self.telefony = Path(telefony)
        self.omp, self.czytnik, self.agenci = omp, czytnik, agenci
        self.dom = Path(dom) if dom else None
        self.utajnij = utajnij or (lambda t: t)
        self.zegar = zegar
        self.log = log or (lambda _m: None)
        self._db: sqlite3.Connection | None = None
        self._zrodla_db: dict[Path, tuple[tuple[int, int], int, sqlite3.Connection]] = {}
        self._nr_polaczenia = 0
        self._stan_zrodel: dict[str, Any] = {}
        self._do_zatwierdzenia: list[tuple[str, Any]] = []
        self._runda_wersje: dict[Path, tuple[tuple | None, sqlite3.Connection | None]] = {}
        self._wpisy_omp_syg: Any = None
        self._wpisy_omp_cache: dict = {}
        self._lock = threading.Lock()
        self._runda_at = 0.0
        self._zmienione: dict[str, dict] = {}

    # ---- baza
    def _baza(self) -> sqlite3.Connection:
        if self._db is None:
            self.plik.parent.mkdir(parents=True, exist_ok=True)
            if not self.plik.exists():                     # prompty i wyniki: tylko właściciel
                os.close(os.open(self.plik, os.O_WRONLY | os.O_CREAT, 0o600))
                _tylko_wlasciciel(self.plik)
            db = sqlite3.connect(self.plik, timeout=5, check_same_thread=False)
            db.row_factory = sqlite3.Row
            db.execute("PRAGMA journal_mode=WAL")
            db.execute("PRAGMA synchronous=NORMAL")
            db.executescript(SCHEMAT)
            kolumny = {r[1] for r in db.execute("PRAGMA table_info(zadania)")}
            if "klucz" not in kolumny:
                db.execute("ALTER TABLE zadania ADD COLUMN klucz TEXT")
            db.execute(INDEKS_KLUCZA)
            if "szukaj" not in kolumny:          # baza sprzed szukania: kolumna wypełniona w miejscu, wpisy zostają
                db.execute("ALTER TABLE zadania ADD COLUMN szukaj TEXT NOT NULL DEFAULT ''")
            db.create_function("normuj", 3, normuj, deterministic=True)
            db.execute("UPDATE zadania SET szukaj = normuj(tytul, prompt, wynik_pelny) WHERE szukaj = ''")
            db.commit()
            self._db = db
        return self._db

    def zamknij(self) -> None:
        with self._lock:
            if self._db is not None:
                self._db.close()
                self._db = None
            for _ident, _nr, conn in self._zrodla_db.values():
                try:
                    conn.close()
                except sqlite3.Error:
                    pass
            self._zrodla_db.clear()

    def _zrodlo_db(self, sciezka: Path) -> tuple[tuple | None, sqlite3.Connection | None]:
        """(wersja, połączenie RO) dla bazy źródłowej: stałe połączenie i `PRAGMA data_version` wykrywają zapis innego
        połączenia, a inny (st_dev, st_ino) otwiera połączenie na nowo po podmianie pliku."""
        jest = self._runda_wersje.get(sciezka)
        if jest is not None:
            return jest
        try:
            st = os.stat(sciezka)
        except OSError:
            st = None
        if st is None or not stat.S_ISREG(st.st_mode):
            stare = self._zrodla_db.pop(sciezka, None)
            if stare is not None:
                try:
                    stare[2].close()
                except sqlite3.Error:
                    pass
            wynik: tuple[tuple | None, sqlite3.Connection | None] = (None, None)
            self._runda_wersje[sciezka] = wynik
            return wynik
        ident = (st.st_dev, st.st_ino)
        stare = self._zrodla_db.get(sciezka)
        try:
            if stare is None or stare[0] != ident:
                if stare is not None:
                    try:
                        stare[2].close()
                    except sqlite3.Error:
                        pass
                self._nr_polaczenia += 1
                stare = (ident, self._nr_polaczenia, _ro(sciezka))
                self._zrodla_db[sciezka] = stare
            dv = int(stare[2].execute("PRAGMA data_version").fetchone()[0])
            wynik = ((*ident, stare[1], dv), stare[2])
        except sqlite3.Error:
            stare = self._zrodla_db.pop(sciezka, None)
            if stare is not None:
                try:
                    stare[2].close()
                except sqlite3.Error:
                    pass
            wynik = (None, None)
        self._runda_wersje[sciezka] = wynik
        return wynik

    def _wersja_state_db(self, sciezka: Path) -> tuple | None:
        """Wersja state.db profilu (korzysta z `_wersje` czytnika, żeby nie trzymać drugiego stałego połączenia)."""
        wersje = getattr(self.czytnik, "_wersje", None)
        if wersje is not None:
            return wersje.wersja(sciezka)
        return self._zrodlo_db(sciezka)[0]

    def _znak(self, klucz: str, domyslny: str = "") -> str:
        r = self._baza().execute("SELECT wartosc FROM stan WHERE klucz = ?", (klucz,)).fetchone()
        return r[0] if r else domyslny

    def _ustaw_znak(self, klucz: str, wartosc: Any) -> None:
        self._baza().execute("INSERT INTO stan (klucz, wartosc) VALUES (?, ?) ON CONFLICT(klucz) DO UPDATE SET "
                             "wartosc = excluded.wartosc", (klucz, str(wartosc)))

    def _usun_znak(self, klucz: str) -> None:
        self._baza().execute("DELETE FROM stan WHERE klucz = ?", (klucz,))

    def _stary(self, id_: str) -> dict | None:
        r = self._baza().execute("SELECT * FROM zadania WHERE id = ?", (id_,)).fetchone()
        return dict(r) if r else None

    def _otwarte(self, prefiks: str) -> list[dict]:
        return [dict(r) for r in self._baza().execute(
            "SELECT * FROM zadania WHERE id LIKE ? AND stan IN ('w_toku', 'pytanie')", (prefiks + "%",))]

    def _zapisz(self, nowy: dict, stary: dict | None = None, *, stary_znany: bool = False) -> bool:
        """Wpis do bazy, gdy coś się zmieniło; pustych pól tekstu i braków źródła nie przepisuje na stare."""
        if not stary_znany:
            stary = self._stary(nowy["id"])
        w = {k: nowy.get(k) for k in KOLUMNY}
        for k in ("tytul", "prompt", "wynik", "wynik_pelny"):
            w[k] = str(w[k] or "")
        w["zasoby"] = list(w["zasoby"] or [])
        if stary is not None:
            for k in ("tytul", "prompt", "wynik", "wynik_pelny"):
                if not w[k] and stary[k]:
                    w[k] = stary[k]
            for k in ("start_at", "wywolania", "rodzic", "watek_id", "klucz"):
                if w[k] is None:
                    w[k] = stary[k]
            w["zasoby"] = list(dict.fromkeys([*_json(stary["zasoby"], []), *w["zasoby"]]))
        w["zasoby"] = json.dumps(w["zasoby"], ensure_ascii=False)
        if stary is not None and all(stary[k] == w[k] for k in KOLUMNY):
            return False
        w["zmieniono_at"] = self.zegar()
        w["szukaj"] = normuj(w["tytul"], w["prompt"], w["wynik_pelny"])
        self._baza().execute(f"INSERT OR REPLACE INTO zadania ({', '.join(w)}) VALUES ({', '.join('?' * len(w))})",
                             list(w.values()))
        self._zmienione[w["id"]] = w
        return True

    def _tekst(self, t: Any, maks: int = TEKST_MAKS) -> str:
        return self.utajnij(str(t or ""))[:maks]

    def _wpis(self, *, id_: str, rodzaj: str, agent: str, zlecil: str, kanal: str, prompt: str = "", tytul: str = "",
              stan: str, start_at=None, koniec_at=None, wynik: str = "", wywolania=None, zasoby=(), rodzic=None,
              watek_id=None, klucz=None) -> dict:
        prompt = self._tekst(prompt)
        wynik_pelny = self._tekst(wynik)
        return {"id": id_, "rodzaj": rodzaj, "agent": agent or "?", "zlecil": zlecil, "kanal": kanal,
                "tytul": tytul_z(self.utajnij(tytul)) if tytul else tytul_z(prompt), "prompt": prompt, "stan": stan,
                "start_at": start_at, "koniec_at": koniec_at, "wynik": skrot_wyniku(wynik_pelny),
                "wynik_pelny": wynik_pelny, "wywolania": wywolania, "zasoby": list(zasoby), "rodzic": rodzic,
                "watek_id": watek_id, "klucz": klucz}

    # ---- obieg
    def runda(self) -> list[dict] | None:
        """Wątek silnika (co ~2 s, zbiera co RUNDA_S): skróty wpisów zmienionych w obiegu albo None."""
        teraz = self.zegar()
        if teraz - self._runda_at < RUNDA_S:
            return None
        self._runda_at = teraz
        zmiany = self.zbierz(teraz)
        return zmiany or None

    def zbierz(self, teraz: float | None = None) -> list[dict]:
        """Jeden obieg po wszystkich źródłach; błąd jednego źródła nie zatrzymuje reszty. Zwraca skróty zmienionych
        wpisów (najnowsze ZDARZENIE_MAKS po starcie)."""
        teraz = self.zegar() if teraz is None else teraz
        with self._lock:
            self._zmienione = {}
            self._runda_wersje = {}
            db = self._baza()
            for nazwa, zrodlo in (("przebiegi", self._przebiegi), ("karty", self._karty), ("rutyny", self._rutyny),
                                  ("omp", self._omp), ("telegram", self._telegram), ("zasoby", self._zasoby)):
                self._do_zatwierdzenia = []
                try:
                    zrodlo(teraz)
                    db.commit()
                except Exception as exc:     # brak źródła, zmieniony schemat: reszta osi idzie dalej
                    db.rollback()
                    self.log(f"jarvo-hq: oś floty {nazwa}: {type(exc).__name__}")
                else:
                    for klucz_st, wartosc_st in self._do_zatwierdzenia:
                        self._stan_zrodel[klucz_st] = wartosc_st
            self._runda_wersje = {}
            zmienione = sorted(self._zmienione.values(), key=lambda w: -(w["start_at"] or w["koniec_at"] or 0))
        return [_wiersz(w, SKROT) for w in zmienione[:ZDARZENIE_MAKS]]

    # ---- przebiegi panelu
    def _przebiegi(self, teraz: float) -> None:
        wersja, conn = self._zrodlo_db(self.rozmowy_db)
        if conn is None:
            self._do_zatwierdzenia.append(("przebiegi", None))
            return
        if wersja == self._stan_zrodel.get("przebiegi"):
            return
        znak = float(self._znak("przebiegi", "0") or 0)
        otwarte = [w["id"][2:] for w in self._otwarte("p:")]
        # klucz sesji: sesja przebiegu, a przed jej nadaniem (kolejka, dopisek) sesja członka wątku
        sql = ("SELECT p.*, w.tekst AS wpis_tekst, w.dane AS wpis_dane, c.sesja_id AS sesja_czlonka FROM przebiegi p "
               "LEFT JOIN wpisy w ON w.id = p.wpis_id LEFT JOIN czlonkowie c ON c.watek_id = p.watek_id "
               "AND c.agent = p.agent AND c.rola = p.rola WHERE ")
        wiersze = {r["id"]: r for r in conn.execute(sql + "p.utworzony_at > ? ORDER BY p.utworzony_at",
                                                    (znak - ZAKLADKA_S,)).fetchall()}
        for i in range(0, len(otwarte), 500):
            kawalek = otwarte[i:i + 500]
            wiersze.update({r["id"]: r for r in conn.execute(
                sql + f"p.id IN ({','.join('?' * len(kawalek))})", kawalek).fetchall()})
        cele = {r["dopisany_do"] for r in wiersze.values() if r["dopisany_do"]} - set(wiersze)
        stany_celow = {r[0]: r[1] for r in conn.execute(
            f"SELECT id, stan FROM przebiegi WHERE id IN ({','.join('?' * len(cele))})", list(cele)).fetchall()} if cele else {}
        stany_celow.update({k: r["stan"] for k, r in wiersze.items()})
        przekazy = sorted({r["przekaz_z"] for r in wiersze.values() if r["przekaz_z"]})
        agenci_przekazu = {r[0]: r[1] for r in conn.execute(
            f"SELECT id, agent FROM przebiegi WHERE id IN ({','.join('?' * len(przekazy))})", przekazy).fetchall()} \
            if przekazy else {}
        wpisy_omp: dict | None = None
        nowy_znak = znak
        for r in wiersze.values():
            nowy_znak = max(nowy_znak, float(r["utworzony_at"] or 0))
            if str(r["lancuch_id"] or "").startswith("tura:") and r["zrodlo"] == "system" and not r["wpis_id"]:
                continue          # przebieg, który tylko śledzi turę sesji omp bez wiadomości z panelu, to nie zadanie
            if _czy_czat(r["payload"]) or _czy_czat(r["wpis_dane"]):
                continue          # tura zwykłej rozmowy (docs/HQ.md „Zwykła rozmowa”): nie zadanie floty, nie wraca w osi
            id_ = f"p:{r['id']}"
            stary = self._stary(id_)
            if stary is not None and stary["stan"] in STANY_KONCOWE:
                continue                                  # skończony wpis zostaje, jak był
            stan_p = r["stan"]
            if stan_p == "wlaczony" and r["dopisany_do"]:
                stan_p = stany_celow.get(r["dopisany_do"], "gotowe")
            stan = STAN_PRZEBIEGU.get(stan_p, "w_toku")
            agent = str(r["agent"] or "")
            omp = r["zaplecze"] == "omp" or agent.startswith("s:")
            agent = agent[2:] if agent.startswith("s:") else agent
            payload = _json(r["payload"], {}) or {}
            prompt = r["wpis_tekst"] or (payload.get("prosba") if isinstance(payload, dict) else "") or ""
            koniec = (r["zakonczony_at"] or r["ostatnie_zdarzenie_at"] or r["utworzony_at"]) \
                if stan in STANY_KONCOWE else None
            wynik = ""
            if stan in STANY_KONCOWE:
                if omp and wpisy_omp is None:
                    wpisy_omp = self._wpisy_omp()
                wynik = self._wynik_przebiegu(r, agent, omp, wpisy_omp or {}, teraz)
            kroki = _json(r["kroki"], None)
            zlecil = {"wlasciciel": "JARO", "decyzja": "JARO", "nadzor": "JARO"}.get(r["zrodlo"], agent)
            if zlecil == "JARO" and str(prompt).lstrip().startswith("(Operator"):
                zlecil = "Operator"          # Operator pisze z panelu jak właściciel, ale podpisuje się na początku
            if r["zrodlo"] == "przekaz" and r["przekaz_z"]:
                z = str(agenci_przekazu.get(r["przekaz_z"]) or agent)
                zlecil = z[2:] if z.startswith("s:") else z
            self._zapisz(self._wpis(
                id_=id_, rodzaj="panel", agent=agent, zlecil=zlecil, kanal="panel", prompt=prompt, stan=stan,
                start_at=r["utworzony_at"], koniec_at=koniec, wynik=wynik,
                wywolania=sum(1 for k in kroki if isinstance(k, dict) and k.get("narzedzie"))
                if isinstance(kroki, list) else None,
                rodzic=f"p:{r['dopisany_do'] or r['przekaz_z']}" if (r["dopisany_do"] or r["przekaz_z"]) else None,
                watek_id=r["watek_id"], klucz=None if omp or not (r["sesja_id"] or r["sesja_czlonka"])
                else f"sesja:{r['sesja_id'] or r['sesja_czlonka']}"), stary, stary_znany=True)
        if nowy_znak != znak:
            self._ustaw_znak("przebiegi", repr(nowy_znak))
        self._do_zatwierdzenia.append(("przebiegi", wersja))

    def _wynik_przebiegu(self, r, agent: str, omp: bool, wpisy_omp: dict, teraz: float) -> str:
        blad = _json(r["blad"], None)
        if isinstance(blad, dict) and (blad.get("komunikat") or blad.get("szczegoly")):
            return " ".join(str(blad.get(k) or "") for k in ("komunikat", "szczegoly")).strip()
        if omp:
            w = wpisy_omp.get(agent)
            for gdzie in ("zrobione", "bledy"):
                d = _czytaj_json(w.skrzynka / gdzie / f"panel-{r['id']}.json") if w is not None else None
                if d:
                    return str(d.get("odpowiedz") or d.get("blad") or "")
            return ""
        koniec = r["zakonczony_at"] or r["ostatnie_zdarzenie_at"] or 0
        if self.czytnik is None or not r["sesja_id"] or not r["user_msg_id"] or teraz - float(koniec) > WYNIK_WSTECZ_S:
            return ""
        return self.czytnik.odpowiedz_tury(agent, [r["sesja_id"]], int(r["user_msg_id"]))

    # ---- karty kanbana
    def _karty(self, teraz: float) -> None:
        vk, conn = self._zrodlo_db(self.kanban_db)
        if conn is None:
            self._do_zatwierdzenia.append(("karty", None))
            return
        pop = self._stan_zrodel.get("karty")
        if pop is not None and pop[0] == vk:
            if not pop[2]:
                return
            vr_spr, _ = self._zrodlo_db(self.rozmowy_db)
            if vr_spr == pop[1]:
                return
        znak = int(self._znak("karty_zdarzenie", "0") or 0)
        maks = conn.execute("SELECT COALESCE(MAX(id), 0) FROM task_events").fetchone()[0]
        if znak <= 0 or maks < znak:                 # pierwszy obieg albo nowa tablica: wszystkie karty
            ids = [r[0] for r in conn.execute("SELECT id FROM tasks").fetchall()]
        else:
            ids = [r[0] for r in conn.execute("SELECT DISTINCT task_id FROM task_events WHERE id > ?", (znak,)).fetchall()]
            ids = list(dict.fromkeys([*ids, *(w["id"][2:] for w in self._otwarte("k:"))]))
        karty = []
        for i in range(0, len(ids), 500):
            kawalek = ids[i:i + 500]
            q = ",".join("?" * len(kawalek))
            rodzice = {r[0]: r[1] for r in conn.execute(
                f"SELECT child_id, parent_id FROM task_links WHERE child_id IN ({q})", kawalek).fetchall()}
            biegi: dict[str, dict] = {}
            for r in conn.execute(f"SELECT task_id, outcome, summary, error, ended_at FROM task_runs "
                                  f"WHERE task_id IN ({q}) ORDER BY id", kawalek).fetchall():
                b = biegi.setdefault(r["task_id"], {"outcome": None, "summary": "", "error": "", "ended_at": None})
                b.update(outcome=r["outcome"] or b["outcome"], ended_at=r["ended_at"] or b["ended_at"])
                if r["summary"]:
                    b["summary"] = r["summary"]
                if r["error"]:
                    b["error"] = r["error"]
            ostatnie = {r[0]: r[1] for r in conn.execute(
                f"SELECT task_id, MAX(created_at) FROM task_events WHERE task_id IN ({q}) GROUP BY task_id", kawalek).fetchall()}
            for r in conn.execute(f"SELECT * FROM tasks WHERE id IN ({q})", kawalek).fetchall():
                karty.append((dict(r), rodzice.get(r["id"]), biegi.get(r["id"]) or {}, ostatnie.get(r["id"])))
        powiazania = self._karty_z_rozmow([k[0] for k in karty])
        for t, rodzic, bieg, ostatnie in karty:
            stan = STAN_KARTY.get(t["status"])
            if stan is None:
                if t["status"] == "archived":
                    stan = "gotowe" if t["completed_at"] else ("blad" if bieg.get("outcome") in BLEDY_KARTY else "przerwane")
                else:
                    stan = "w_toku"
            koniec = None
            if stan in STANY_KONCOWE:
                koniec = t["completed_at"] or bieg.get("ended_at") or ostatnie
            wynik = bieg.get("summary") or t.get("result") or ""
            if stan == "blad" and not wynik:
                wynik = bieg.get("error") or t.get("last_failure_error") or ""
            tworca = str(t.get("created_by") or "").strip()
            zlecil = ZLECIL_KARTY.get(tworca.lower(), tworca)
            watek, z_przebiegu = powiazania.get(t["id"], (None, None))
            self._zapisz(self._wpis(
                id_=f"k:{t['id']}", rodzaj="karta", agent=str(t.get("assignee") or ""), zlecil=zlecil, kanal="lista",
                tytul=str(t.get("title") or ""), prompt="\n\n".join(x for x in (t.get("title"), t.get("body")) if x),
                stan=stan, start_at=t["created_at"], koniec_at=koniec, wynik=wynik,
                rodzic=f"k:{rodzic}" if rodzic else (f"p:{z_przebiegu}" if z_przebiegu else None), watek_id=watek,
                klucz=f"karta:{t['id']}"))
        if maks != znak:
            self._ustaw_znak("karty_zdarzenie", maks)
        vr_po, _ = self._zrodlo_db(self.rozmowy_db)
        self._do_zatwierdzenia.append(("karty", (vk, vr_po, bool(self._otwarte("k:")))))

    def _karty_z_rozmow(self, karty: list[dict]) -> dict[str, tuple[str | None, str | None]]:
        """task_id → (wątek panelu z `karty` rozmowy.db, przebieg, w którego sesji karta powstała)."""
        if not karty:
            return {}
        _vr, conn = self._zrodlo_db(self.rozmowy_db)
        if conn is None:
            return {}
        out: dict[str, tuple[str | None, str | None]] = {}
        for t in karty:
            r = conn.execute("SELECT watek_id FROM karty WHERE task_id = ?", (t["id"],)).fetchone()
            p = conn.execute("SELECT id, watek_id FROM przebiegi WHERE sesja_id = ? AND utworzony_at <= ? "
                             "ORDER BY utworzony_at DESC LIMIT 1",
                             (t["session_id"], float(t["created_at"] or 0) + 1)).fetchone() if t.get("session_id") else None
            out[t["id"]] = ((r[0] if r else None) or (p["watek_id"] if p else None), p["id"] if p else None)
        return out

    # ---- rutyny
    def _rutyny(self, teraz: float) -> None:
        vr, conn = self._zrodlo_db(self.raporty_db)
        if conn is None:
            self._do_zatwierdzenia.append(("rutyny", None))
            return
        if vr == self._stan_zrodel.get("rutyny"):
            return
        znak = int(self._znak("rutyny_rowid", "0") or 0)
        nowy_znak = znak
        wiersze = conn.execute("SELECT rowid, * FROM raporty WHERE rowid > ? ORDER BY rowid", (znak,)).fetchall()
        for r in wiersze:
            nowy_znak = max(nowy_znak, int(r["rowid"]))
            self._zapisz(self._wpis(
                id_=f"r:{r['id']}", rodzaj="rutyna", agent=r["profil"], zlecil="rutyna", kanal="cron",
                tytul=r["nazwa"] or r["rodzaj"], stan="blad" if r["blad"] else "gotowe", start_at=r["ts"],
                koniec_at=r["ts"], wynik=r["tekst"]))
        if nowy_znak != znak:
            self._ustaw_znak("rutyny_rowid", nowy_znak)
        self._do_zatwierdzenia.append(("rutyny", vr))

    # ---- sesje omp
    def _wpisy_omp(self) -> dict:
        """Wpisy omp z pamięci; sesje.json czytane ponownie tylko po zmianie (i-węzeł, mtime, rozmiar)."""
        if self.omp is None:
            return {}
        plik = self.dane / "jarvo" / "konfig" / getattr(self.omp, "PLIK_KONFIGURACJI", "sesje.json")
        syg = _stat_sciezki(plik)
        klucz_syg = syg if syg is not None else "brak"
        if klucz_syg != self._wpisy_omp_syg:
            try:
                self._wpisy_omp_cache = {k: w for k, w in self.omp.wpisy(self.dane, self.dom).items()
                                         if not w.blad and w.skrzynka}
                self._wpisy_omp_syg = klucz_syg
            except Exception:
                self._wpisy_omp_cache, self._wpisy_omp_syg = {}, None
        return self._wpisy_omp_cache

    def _omp(self, teraz: float) -> None:
        for klucz, w in self._wpisy_omp().items():
            s_zrobione, s_bledy = _stat_sciezki(w.zrobione), _stat_sciezki(w.bledy)
            widziane: set[str] = set()
            zmiana_kat = False
            znak: float | None = None
            nowy_znak = 0.0
            for gdzie, s_kat in (("zrobione", s_zrobione), ("bledy", s_bledy)):
                klucz_kat = f"omp_kat:{klucz}:{gdzie}"
                if s_kat == self._stan_zrodel.get(klucz_kat):
                    continue
                zmiana_kat = True
                self._do_zatwierdzenia.append((klucz_kat, s_kat))
                katalog = w.skrzynka / gdzie
                if s_kat is None or not katalog.is_dir():
                    continue
                if znak is None:
                    znak = float(self._znak(f"omp:{klucz}", "0") or 0)
                    nowy_znak = znak
                for p in sorted(katalog.glob("*.json")):
                    try:
                        mtime = p.stat().st_mtime
                    except OSError:
                        continue
                    if mtime <= znak - ZAKLADKA_S or p.name.startswith("panel-"):
                        continue
                    d = _czytaj_json(p)
                    if not d or d.get("zrodlo") == "panel":
                        continue
                    nowy_znak = max(nowy_znak, mtime)
                    widziane.add(p.stem)
                    start = _czas_omp(d.get("czas")) or mtime
                    sek = d.get("sekundy")
                    koniec = ((_czas_tury(d.get("tura")) or start) + float(sek)) if isinstance(sek, (int, float)) else mtime
                    self._zapisz(self._wpis_omp(w, p.stem, d, "gotowe" if gdzie == "zrobione" else "blad", start,
                                                koniec, d.get("odpowiedz") if gdzie == "zrobione" else d.get("blad")))
            if znak is not None and nowy_znak != znak:
                self._ustaw_znak(f"omp:{klucz}", repr(nowy_znak))
            s_stan, s_nowe = _stat_sciezki(w.plik_stanu), _stat_sciezki(w.nowe)
            klucz_tok = f"omp_tok:{klucz}"
            pop = self._stan_zrodel.get(klucz_tok)
            if (pop is None or zmiana_kat or s_stan != pop[0] or s_nowe != pop[1]
                    or (pop[2] is not None and (not pop[3] or not self.omp.zyje(pop[2])))):
                aktywny_pid, ma_start = self._omp_w_toku(w, teraz, widziane)
                self._do_zatwierdzenia.append((klucz_tok, (s_stan, s_nowe, aktywny_pid, ma_start)))

    def _wpis_omp(self, w, stem: str, d: dict, stan: str, start, koniec, wynik) -> dict:
        zrodlo = str(d.get("zrodlo") or "telegram")
        zlecil, kanal = ZRODLO_OMP.get(zrodlo, ("rutyna", "cron"))
        if zrodlo == "telegram" and str(d.get("nazwa") or w.nazwa) != w.nazwa:
            zlecil, kanal = "rutyna", "cron"                 # skrypt piszący do skrzynki (czuwanie, wyścigi)
        return self._wpis(id_=f"o:{w.klucz}:{stem}", rodzaj="omp", agent=w.klucz, zlecil=zlecil, kanal=kanal,
                          prompt=str(d.get("tekst") or ""), stan=stan, start_at=start, koniec_at=koniec,
                          wynik=str(wynik or ""))

    def _omp_w_toku(self, w, teraz: float, widziane: set[str]) -> tuple[Any, bool]:
        """Tura skrzynki w toku (`stan.json`, żywy proces): wiadomości spoza panelu z `nowe/` sprzed jej startu."""
        stan = self.omp.czytaj_stan(w)
        tura = stan.get("tura") if isinstance(stan.get("tura"), dict) else None
        w_turze = set()
        aktywny_pid, ma_start = None, False
        if tura and self.omp.zyje(tura.get("pid")):
            aktywny_pid = tura.get("pid")
            ma_start = bool(tura.get("start"))
            start_tury = float(tura.get("start") or teraz)
            for p in sorted(w.nowe.glob("*.json")) if w.nowe.is_dir() else []:
                d = _czytaj_json(p)
                if not d or d.get("zrodlo") == "panel" or p.name.startswith("panel-"):
                    continue
                start = _czas_omp(d.get("czas"))
                if start is None or start > start_tury + 2:
                    continue                                 # czeka na następną turę
                w_turze.add(p.stem)
                self._zapisz(self._wpis_omp(w, p.stem, d, "w_toku", start, None, ""))
        for stary in self._otwarte(f"o:{w.klucz}:"):
            stem = stary["id"].split(":", 2)[2]
            if stem in w_turze or stem in widziane:
                continue
            if (w.zrobione / f"{stem}.json").exists() or (w.bledy / f"{stem}.json").exists() \
                    or (w.nowe / f"{stem}.json").exists():
                continue                                     # zrobione dojdzie w obiegu po znaczniku, nowe czeka
            self._zapisz({**stary, "zasoby": _json(stary["zasoby"], []), "stan": "przerwane", "koniec_at": teraz},
                         stary, stary_znany=True)
        return aktywny_pid, ma_start

    # ---- tury Telegrama (Hermes)
    def _telegram(self, teraz: float) -> None:
        if self.czytnik is None or self.agenci is None:
            return
        ma_state_db = callable(getattr(self.czytnik, "state_db", None))
        pop_tg: dict[str, tuple[Any, list[dict]]] = self._stan_zrodel.get("telegram") or {}
        nowe_tg: dict[str, tuple[Any, list[dict]]] = {}
        trwa = set()
        zmiana_listy = False
        for agent in list(self.agenci()):
            if ma_state_db:
                try:
                    sciezka = self.czytnik.state_db(agent)
                except ValueError:
                    continue
                wersja = self._wersja_state_db(sciezka)
                pop = pop_tg.get(agent)
                if pop is not None and pop[0] == wersja:
                    # state.db bez zmian: wygaśnięcie dzierżawy (do <= teraz) nadal przeliczane co rundę
                    dzierzawy = [d for d in pop[1] if float(d.get("do") or 0) > teraz]
                    nowe_tg[agent] = (wersja, dzierzawy)
                    for d in dzierzawy:
                        trwa.add(f"t:{agent}:{d['sesja_id']}:{int(d.get('od') or 0)}")
                    continue
                zmiana_listy = True
                surowe = [d for d in (self.czytnik.dzierzawy_profilu(agent, teraz) or [])
                          if d.get("platforma") == "telegram"] if wersja is not None else []
                nowe_tg[agent] = (wersja, surowe)
            else:
                zmiana_listy = True
                surowe = [d for d in (self.czytnik.dzierzawy_profilu(agent, teraz) or [])
                          if d.get("platforma") == "telegram"]
            for d in surowe:
                id_ = f"t:{agent}:{d['sesja_id']}:{int(d.get('od') or 0)}"
                trwa.add(id_)
                if self._stary(id_) is not None:
                    continue
                tresc, _rodzaj = self.czytnik.ostatni_uzytkownika(agent, [d["sesja_id"]])
                self._ustaw_znak(f"tg:{id_}", self.czytnik.stan_sesji(agent, [d["sesja_id"]]).get("max_id", 0))
                self._zapisz(self._wpis(id_=id_, rodzaj="telegram", agent=agent, zlecil="JARO", kanal="telegram",
                                        prompt=tresc, stan="w_toku", start_at=d.get("od") or teraz,
                                        klucz=f"sesja:{d['sesja_id']}"))
        pop_otwarte = self._stan_zrodel.get("telegram_otwarte")
        if ma_state_db and not zmiana_listy and pop_otwarte is not None and pop_otwarte <= trwa:
            self._do_zatwierdzenia.append(("telegram", nowe_tg))
            return
        zostalo = set()
        for stary in self._otwarte("t:"):
            if stary["id"] in trwa:
                zostalo.add(stary["id"])
                continue
            _, agent, sesja, _od = stary["id"].split(":", 3)
            po_id = int(self._znak(f"tg:{stary['id']}", "0") or 0)
            wynik = self._tekst(self.czytnik.odpowiedz_tury(agent, [sesja], po_id))
            self._zapisz({**stary, "zasoby": _json(stary["zasoby"], []), "stan": "gotowe", "koniec_at": teraz,
                          "wynik": skrot_wyniku(wynik), "wynik_pelny": wynik}, stary, stary_znany=True)
            self._usun_znak(f"tg:{stary['id']}")
        if ma_state_db:
            self._do_zatwierdzenia.append(("telegram", nowe_tg))
            self._do_zatwierdzenia.append(("telegram_otwarte", frozenset(zostalo)))

    # ---- zasoby
    def _zasoby(self, teraz: float) -> None:
        """Telefon (i pulpit) prowadzący teraz zadanie → zasób wpisów w toku z tym samym kluczem zadania."""
        syg = _stat_sciezki(self.telefony)
        pop = self._stan_zrodel.get("telefony")
        zmiana_pliku = pop is None or pop[0] != syg
        dane = (_czytaj_json(self.telefony) if syg is not None else None) if zmiana_pliku else pop[1]
        if zmiana_pliku:
            self._do_zatwierdzenia.append(("telefony", (syg, dane)))
        if not dane or (not zmiana_pliku and not self._zmienione):
            return
        for nazwa, z in dane.items():
            if not isinstance(z, dict) or not z.get("klucz") or teraz - float(z.get("t") or 0) >= ZAJETY_S:
                continue
            zasob = "pulpit" if nazwa == "pulpit" else f"telefon:{nazwa}"
            for r in self._baza().execute("SELECT * FROM zadania WHERE klucz = ? AND stan IN ('w_toku', 'pytanie')",
                                          (str(z["klucz"]),)).fetchall():
                stary = dict(r)
                if zasob in _json(stary["zasoby"], []):
                    continue
                self._zapisz({**stary, "zasoby": [*_json(stary["zasoby"], []), zasob]}, stary, stary_znany=True)


def _czytaj_json(p: Path) -> dict | None:
    try:
        d = json.loads(Path(p).read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None
    return d if isinstance(d, dict) else None


# ----------------------------------------------------------------------------------------------- trasy

class BladOdwolania(Exception):
    """`jarvo flota stop` nie dało wyniku: brak start.py, błąd uruchomienia, limit czasu albo wyjście bez JSON."""


def odwolaj_procesem(karta: str, *, uruchom: Callable = subprocess.run, start: Path | str | None = None) -> dict:
    """Odwołanie zadania dokładnie jak w terminalu: `jarvo flota stop --json <karta> <POWOD_PANELU>` osobnym procesem
    (ten sam Python, start.py, argv jako lista, bez powłoki). Wtyczka HQ nie ma pakietu jarvo, więc logika zostaje
    w jednym miejscu (jarvo/os_floty_cli.py `odwolaj`). Zwraca słownik polecenia: lista, lista_ok, zatrzymane, zywe,
    kod (kod 1 = żyją procesy albo lista zadań odmówiła archiwum; to też wynik, nie błąd)."""
    start = START if start is None else Path(start)
    if not start.is_file():
        raise BladOdwolania(f"brak {start.name}")
    try:
        r = uruchom([sys.executable, "-I", "-X", "utf8", str(start), "flota", "stop", "--json", karta, POWOD_PANELU],
                    capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=ODWOLAJ_S, cwd=str(start.parent),
                    stdin=subprocess.DEVNULL, env={**os.environ, "PYTHONIOENCODING": "utf-8"},
                    creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
    except (OSError, subprocess.TimeoutExpired) as e:
        raise BladOdwolania(type(e).__name__) from None
    try:
        d = json.loads((r.stdout or "").strip().splitlines()[-1])
    except (ValueError, IndexError):
        d = None
    if not isinstance(d, dict) or r.returncode not in (0, 1):
        raise BladOdwolania(f"kod {r.returncode}")
    return d


def dolacz(router, *, plik: Path | str, log: Callable[[str], None] | None = None,
           odwolaj: Callable[[str], dict] | None = None) -> None:
    """Trasy osi floty na routerze wtyczki: odczyt (GET tylko z karty panelu jak raporty.py) i jeden zapis, odwołanie
    zadania (`odwolaj`: wykonawca numer zadania → wynik, domyślnie `odwolaj_procesem`; testy podają własny)."""
    odwolaj = odwolaj or odwolaj_procesem
    # import tutaj (bez adnotacji Request w chwili importu modułu): FastAPI tylko w procesie panelu
    from fastapi import Request
    from fastapi.responses import JSONResponse

    log = log or (lambda _m: None)

    def blad(status: int, kod: str, pl: str, en: str):
        return JSONResponse({"blad": {"kod": kod, "komunikat": pl, "komunikat_en": en}}, status_code=status)

    def obca(request) -> bool:
        skad = (request.headers.get("sec-fetch-site") or "").strip().lower()
        if skad and skad not in ODCZYT_ZRODLA:
            log(f"jarvo-hq: odczyt odrzucony GET {request.url.path} (sec-fetch-site={skad[:20]})")
            return True
        return False

    @router.get("/flota/os")
    async def os_floty(request: Request, dzien: str | None = None, agent: str | None = None, q: str | None = None):
        if obca(request):
            return blad(403, "csrf", "Odmowa odczytu: żądanie nie przyszło z panelu Jarvo.",
                        "Read refused: the request did not come from the Jarvo dashboard.")
        if ((dzien and not DZIEN_RE.match(dzien)) or (agent and not all(AGENT_RE.match(a) for a in agent.split(",")))
                or (q and len(q) > FRAZA_MAKS)):
            return blad(422, "zle_dane", "Niepoprawny dzień (RRRR-MM-DD), agent albo fraza (≤ 200 znaków).",
                        "Invalid day (YYYY-MM-DD), agent or query (≤ 200 characters).")
        try:
            return await asyncio.to_thread(lista, plik, dzien or None, agent or None, q=q or None)
        except ValueError:
            return blad(422, "zle_dane", "Niepoprawny dzień (RRRR-MM-DD).", "Invalid day (YYYY-MM-DD).")
        except sqlite3.Error as e:
            log(f"jarvo-hq: oś floty: {type(e).__name__}")
            return blad(503, "os_floty", "Oś floty jest niedostępna.", "The fleet timeline is unavailable.")

    @router.get("/flota/os/{id:path}")
    async def zadanie(request: Request, id: str):  # noqa: A002 - nazwa parametru ścieżki
        if obca(request):
            return blad(403, "csrf", "Odmowa odczytu: żądanie nie przyszło z panelu Jarvo.",
                        "Read refused: the request did not come from the Jarvo dashboard.")
        if not ID_RE.match(id):
            return blad(404, "brak", "Nie ma takiego zadania.", "No such task.")
        try:
            w = await asyncio.to_thread(wpis, plik, id)
        except sqlite3.Error as e:
            log(f"jarvo-hq: oś floty: {type(e).__name__}")
            return blad(503, "os_floty", "Oś floty jest niedostępna.", "The fleet timeline is unavailable.")
        if w is None:
            return blad(404, "brak", "Nie ma takiego zadania.", "No such task.")
        return {"zadanie": w}

    w_drodze: set[str] = set()                       # zadania właśnie odwoływane (zmieniane tylko na pętli serwera)

    @router.post("/flota/os/{id}/odwolaj")
    async def odwolaj_zadanie(id: str):  # noqa: A002 - nazwa parametru ścieżki
        """Przycisk „Odwołaj zadanie”: to samo co `jarvo flota stop <zadanie> <powód>` z powodem POWOD_PANELU.
        Zapis: ochronę CSRF daje router wtyczki (ochrona.Trasa), jak każdej trasie zapisu panelu."""
        m = KARTA_RE.fullmatch(id)
        try:
            w = await asyncio.to_thread(wpis, plik, id) if m else None
        except sqlite3.Error as e:
            log(f"jarvo-hq: oś floty: {type(e).__name__}")
            return blad(503, "os_floty", "Oś floty jest niedostępna.", "The fleet timeline is unavailable.")
        if w is None or w.get("rodzaj") != "karta":
            return blad(404, "brak", "Nie ma takiego zadania na liście zadań.", "No such task on the task list.")
        karta = m[1]
        if karta in w_drodze:
            return blad(409, "w_toku", "To zadanie jest właśnie odwoływane.", "This task is already being cancelled.")
        w_drodze.add(karta)
        try:
            wynik = await asyncio.to_thread(odwolaj, karta)
        except BladOdwolania as e:
            log(f"jarvo-hq: odwołanie zadania {karta} nieudane: {e}")
            return blad(502, "odwolanie", "Nie udało się odwołać zadania. Spróbuj jeszcze raz.",
                        "Could not cancel the task. Try again.")
        finally:
            w_drodze.discard(karta)
        zatrzymane = len(wynik.get("zatrzymane") or [])
        zywe = [str(n)[:200] for n in (wynik.get("zywe") or [])][:50]
        log(f"jarvo-hq: zadanie {karta} odwołane przyciskiem (zatrzymane: {zatrzymane}, żywe: {len(zywe)})")
        return {"odwolanie": {"zadanie": id, "ok": wynik.get("kod") == 0, "zatrzymane": zatrzymane, "zywe": zywe,
                              "lista_ok": wynik.get("lista_ok")}}

