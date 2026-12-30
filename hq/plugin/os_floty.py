"""Oś zadań floty (docs/HQ.md „Oś floty”, JARO 28.11): każde zlecenie dowolnego agenta to jeden wpis od chwili zlecenia
do końca, żeby agent widział, co robią inni i które urządzenia są zajęte (28.11 test OLX i SMS Jarva stukały naraz
w telefon `first`), a JARO, co flota zrobiła dziś.

- **Baza** `<dane>/jarvo/state/os-floty.db` (WAL, tryb 0600): tabela `zadania` (kolumny w SCHEMAT) i `stan` (znaczniki
  ostatnio przeczytanego per źródło). Pisze tylko `Zbieracz` w wątku silnika panelu (`runda` co RUNDA_S); trasy,
  `jarvo flota os` i hak „Teraz we flocie” (wiedza/plugin/flota_teraz.py) czytają ją tylko do odczytu. `klucz` wpisu
  (`sesja:<id>`, `karta:<id>`) jak u strażnika telefonu: po nim zasoby i rozróżnienie sesji jednego profilu w haku.
- **Źródła** (agenci niczego nie dopisują): przebiegi panelu (`rozmowy.db`), karty (`kanban.db`), rutyny (`raporty.db`),
  sesje omp (`<skrzynka>/zrobione|bledy/*.json` spoza panelu i tura w toku ze `stan.json`), obce tury Hermesa
  (dzierżawy tur w state.db przez czytnik panelu, tylko od wdrożenia) i zasoby z `<stan>/telefon-zadania.json`
  (strażnik telefonu w zgody/plugin). Brak źródła = pomija je. Tury zwykłej rozmowy panelu (`czat` w payloadzie albo
  we wpisie) i rozmowy próbnej (wątek `wp_…`) nie są zadaniami: nie trafiają do osi ani do haka „Teraz we flocie”.
- **Kolejka i tura sesji omp:** zadanie odłożone albo nieprzydzielone i wiadomość, której tura jeszcze nie wzięła, mają
  stan `czeka`. Wiadomości dosłane do trwającej tury sesji omp należą do niej: w toku jest ostatnia wiadomość
  właściciela (`TuraOmp`), a wcześniejszą zamyka chwila następnej; meldunek programu niczego nie przejmuje.
- **Podagenci i prace w tle sesji omp** (`a:<sesja>:<nazwa>:<start w ms>`, `b:<sesja>:<id>`): z listy rozmówcy w panelu
  (podagenci_omp.py, `zrodlo_prac`), jeden wpis na bieg. Rutyna dłuższa niż RUTYNA_W_TOKU_S jest w toku od razu
  (`w:<wykonanie>` z `cron/executions.db` profilu), a raport zamyka ten sam wpis.
- **Obraz „teraz”** (flota_obraz.py, `obraz`): kto pracuje, na czym i ile zajmuje; składa go ta sama runda.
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
import zlib
from pathlib import Path
from typing import Any, Callable, Iterable

RUNDA_S = 5.0
TYTUL_MAKS = 120
WYNIK_MAKS = 300
TEKST_MAKS = 20_000
ZAKLADKA_S = 120.0              # pliki skrzynki: tyle sekund przed znacznikiem czytamy jeszcze raz
WYNIK_WSTECZ_S = 2 * 86400      # odpowiedź Hermesa z state.db tylko dla przebiegów skończonych w tym czasie
ZAJETY_S = 600.0                # jak zgody/plugin _ZAJETY_S: krok na telefonie w tym czasie = telefon zajęty
ZDARZENIE_MAKS = 100
DNI_MAKS = 60
DZIEN_MAKS = 1000
ODCZYT_ZRODLA = ("same-origin", "none")
DZIEN_RE = re.compile(r"^\d{4}-\d{2}-\d{2}$")
AGENT_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9_.:-]{0,63}$")
ID_RE = re.compile(r"^[pkrtoabw]:[A-Za-z0-9_.:@+/-]{1,300}$")
KARTA_RE = re.compile(r"k:(t_[0-9a-f]{2,32})")      # wpis karty; numer zadania jak KARTA w jarvo/sprzatanie_kart.py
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

RUTYNA_W_TOKU_S = 300.0         # rutyna, która trwa dłużej, jest na osi, zanim odda raport
PRZEGLAD_RUTYN_S = 60.0         # nowe pliki wykonań (agent dostał pierwszą rutynę) szukane co tyle
RAPORT_S = 120.0                # tyle po końcu wykonania raport ma na zapis i to on zamyka wpis
PRZERWA_W_PRACY_S = 1800.0      # po dłuższej przerwie wiadomość automatu zaczyna własną pracę
TEMAT_OD = 25                   # krótsza wiadomość („dalej”) nie zmienia tego, nad czym sesja pracuje
OPIS_MAKS = 220
PROBNY_WATEK, PROBNA_SESJA = "wp_", "jarvo_wp_"      # rozmowa próbna: nie zostawia śladu na osi

STANY_OTWARTE = ("w_toku", "pytanie", "czeka")
STANY_KONCOWE = ("gotowe", "przerwane", "blad", "nieznany")     # nieznany: program się skończył, wyniku nie ma
# przebiegi panelu (rozmowy.py STANY_*) → stan wpisu; `wlaczony` = dopisek w trakcie tury: stan tury, do której doszedł
STAN_PRZEBIEGU = {"kolejka": "czeka", "wysylanie": "w_toku", "przyjety": "w_toku", "pracuje": "w_toku",
                  "czeka_na_ture": "czeka", "zatrzymywanie": "w_toku", "dopisany": "w_toku",
                  "czeka_na_zgode": "pytanie", "gotowe": "gotowe", "wlaczony": "gotowe",
                  "zatrzymane": "przerwane", "przerwane": "przerwane", "anulowane": "przerwane",
                  "blad": "blad", "zgubione": "blad"}
# karty kanbana Hermesa: nieprzydzielona i odłożona czeka; zablokowana czeka na człowieka (needs_input i inne powody)
STAN_KARTY = {"triage": "czeka", "todo": "czeka", "ready": "czeka", "scheduled": "czeka", "running": "w_toku",
              "review": "w_toku", "blocked": "pytanie", "done": "gotowe", "failed": "blad"}
BLEDY_KARTY = ("crashed", "timed_out", "spawn_failed", "gave_up", "failed")
ZLECIL_KARTY = {"": "JARO", "user": "JARO", "dashboard": "JARO", "cli": "JARO", "operator": "Operator"}
# sesje omp: `zrodlo` wiadomości skrzynki → (zlecił, kanał); brak zrodla = Telegram (jarvo/sesje_omp.py)
ZRODLO_OMP = {"telegram": ("JARO", "telegram"), "terminal": ("JARO", "terminal"), "operator": ("Operator", "terminal"),
              "reczne": ("Operator", "terminal")}

KOLUMNY = ("id", "rodzaj", "agent", "zlecil", "kanal", "tytul", "prompt", "wlasne", "stan", "start_at", "koniec_at", "wynik",
           "wynik_pelny", "wywolania", "zasoby", "rodzic", "watek_id", "klucz")
SKROT = tuple(k for k in KOLUMNY if k not in ("prompt", "wlasne", "wynik_pelny")) + ("zmieniono_at",)
_POLA_BAZY = (*KOLUMNY, "omp")  # zaplecze rozmowy jest niezależne od nadania klucza sesji przez Hermesa

SCHEMAT = """
CREATE TABLE IF NOT EXISTS zadania (
  id TEXT PRIMARY KEY,
  rodzaj TEXT NOT NULL,
  agent TEXT NOT NULL,
  zlecil TEXT NOT NULL,
  kanal TEXT NOT NULL,
  tytul TEXT NOT NULL,
  prompt TEXT NOT NULL DEFAULT '',
  wlasne TEXT NOT NULL DEFAULT '',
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
  omp INTEGER,
  zmieniono_at REAL NOT NULL,
  szukaj TEXT NOT NULL DEFAULT ''
);
CREATE INDEX IF NOT EXISTS zadania_start ON zadania(start_at);
CREATE INDEX IF NOT EXISTS zadania_stan ON zadania(stan);
CREATE TABLE IF NOT EXISTS stan (klucz TEXT PRIMARY KEY, wartosc TEXT NOT NULL);
"""
# 28.11 (Main): test OLX i SMS Jarva to były dwie sesje tego samego profilu `jarvo`; hak rozróżnia zadania po kluczu
# strażnika telefonu (zgody/plugin `_klucz_zadania`): `sesja:<session_id>` (przebieg, obca tura) albo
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


def _obok(nazwa: str):
    """Moduł wtyczki HQ z tego samego katalogu (`_load` w plugin_api.py), jeden na proces."""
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


def automat(tekst: str) -> str | None:
    """Nazwa programu z „[Strażnik CPU serwera, nie właściciel] …” (wzór w omp_sesje.py)."""
    return _obok("omp_sesje").automat(tekst)


def nadawca(tekst: Any) -> str | None:
    """Kto naprawdę napisał wiadomość z pola właściciela: program albo Operator („[Operator] …”, „(Operator, …”)."""
    t = str(tekst or "").lstrip()
    return automat(t) or ("Operator" if t.startswith(("(Operator", "[Operator]", "[Operator,")) else None)


def slowa_wlasciciela(tekst: Any, dane: Any) -> str:
    """Zlecenie z wiadomości: dopisek pod wklejonym cytatem (`dane.wlasne`), a nie cytat. Wiadomość sprzed tego pola
    ma cytat w liniach „>”; sam cytat bez dopisku zostaje cały."""
    d = dane if isinstance(dane, dict) else _json(dane, None)
    wlasne = d.get("wlasne") if isinstance(d, dict) else None
    if isinstance(wlasne, str) and wlasne.strip():
        return wlasne
    tekst = str(tekst or "")
    linie = tekst.splitlines()
    if any(x.lstrip().startswith(">") for x in linie):
        reszta = "\n".join(x for x in linie if not x.lstrip().startswith(">")).strip()
        return reszta or tekst
    return tekst


def krotki_opis(tekst: str) -> str:
    """Słowa zlecenia do dwóch linii: białe znaki zwinięte, ucięte na granicy słowa."""
    t = " ".join(tekst.split())
    if len(t) <= OPIS_MAKS:
        return t
    uciete = t[:OPIS_MAKS]
    return (uciete[:uciete.rfind(" ")] if " " in uciete else uciete) + "…"


def _czas_iso(tekst: Any) -> float | None:
    try:
        return datetime.datetime.fromisoformat(str(tekst or "").replace("Z", "+00:00")).timestamp()
    except ValueError:
        return None


def _bieg_raportu(biegi: dict[str, tuple[float | None, float | None]], ts: float) -> str | None:
    """Numer wykonania {numer: (start, koniec)}, które zapisało raport o czasie `ts`: Hermes zapisuje raport tuż przed
    końcem wykonania. Gdy trwa ich naraz kilka i żadne się jeszcze nie skończyło, nie wiadomo które."""
    zaczete = {nr: koniec for nr, (start, koniec) in biegi.items() if start is not None and start <= ts}
    w_trakcie = {nr: koniec for nr, koniec in zaczete.items() if koniec is None or koniec >= ts}
    skonczone = {nr: koniec for nr, koniec in w_trakcie.items() if koniec is not None}
    if skonczone:
        return min(skonczone, key=skonczone.__getitem__)
    if w_trakcie:
        return next(iter(w_trakcie)) if len(w_trakcie) == 1 else None
    przed_chwila = {nr: koniec for nr, koniec in zaczete.items() if koniec >= ts - RAPORT_S}
    return max(przed_chwila, key=przed_chwila.__getitem__, default=None)


def id_podagenta(klucz: str, nazwa: str, od: float) -> str:
    """Id jednego biegu podagenta: milisekunda startu odróżnia biegi o tej samej nazwie, a nazwa ze znakami spoza ID_RE
    (np. zasłonięty sekret) dostaje swój skrót."""
    czysta = re.sub(r"[^A-Za-z0-9_-]+", "-", nazwa)[:64]
    if czysta != nazwa:
        czysta += f"-{zlib.crc32(nazwa.encode('utf-8')):08x}"
    return f"a:{klucz}:{czysta}:{round(od * 1000)}"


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
    startu; dziś wszystkie, inny dzień tylko jego), potem reszta dnia malejąco po starcie (dziś z całą kolejką, także
    z poprzednich dni). `agent`: jeden albo kilku po przecinku. Niepusta fraza `q` zamiast dnia: wynik `szukaj` (wszystkie dni)."""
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
            f"SELECT * FROM zadania WHERE NOT {otwarte} {warunek} AND ({start} >= ? AND {start} < ?"
            + (" OR stan = 'czeka'" if dzien_ == dzis else "") + ") "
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
    # baza sprzed kolumny `wlasne` dostaje ją dopiero przy starcie panelu
    return _wiersz(r, [k for k in (*KOLUMNY, "zmieniono_at") if k in r.keys()]) if r else None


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
    panelu (odpowiedź Hermesa), `omp`: moduł omp_sesje."""

    def __init__(self, plik: Path | str, *, dane: Path | str, rozmowy_db: Path | str, kanban_db: Path | str,
                 raporty_db: Path | str, telefony: Path | str, omp=None, czytnik=None,
                 dom: Path | str | None = None,
                 utajnij: Callable[[str], str] | None = None, zegar: Callable[[], float] = time.time,
                 log: Callable[[str], None] | None = None):
        self.plik = Path(plik)
        self.dane = Path(dane)
        self.rozmowy_db, self.kanban_db, self.raporty_db = Path(rozmowy_db), Path(kanban_db), Path(raporty_db)
        self.telefony = Path(telefony)
        self.omp, self.czytnik = omp, czytnik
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
        self._klucze_omp: set[str] | None = None  # None: nie było poprawnego odczytu, {} w pliku: usunięto sesje
        self._lock = threading.Lock()
        self._runda_at = 0.0
        self._zmienione: dict[str, dict] = {}
        self._tematy: dict[str, str] = {}               # sesja omp → nad czym pracuje jej trwająca tura
        self._trwaja: dict[str, float | None] = {}      # tytuł → zwykły czas pracy
        # podpina panel (plugin_api.py): lista prac sesji omp po jej kluczu i obraz „teraz” (flota_obraz.Teraz)
        self.zrodlo_prac: Callable[[str], list[dict] | None] | None = None
        self.obraz = None
        self.oddane: Callable[[dict], None] | None = None       # świeżo skończony wpis (lżejsze wersje filmów, plugin_api.py)
        self.prace: dict[str, list[dict]] | None = None     # listy tej rundy; None = lista nieznana, nic nie zamykamy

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
            if "omp" not in kolumny:
                db.execute("ALTER TABLE zadania ADD COLUMN omp INTEGER")
                db.execute("UPDATE zadania SET omp = 1 WHERE rodzaj = 'omp'")
            if "wlasne" not in kolumny:
                db.execute("ALTER TABLE zadania ADD COLUMN wlasne TEXT NOT NULL DEFAULT ''")
            if "szukaj" not in kolumny:          # baza sprzed szukania: kolumna wypełniona w miejscu, wpisy zostają
                db.execute("ALTER TABLE zadania ADD COLUMN szukaj TEXT NOT NULL DEFAULT ''")
            db.create_function("normuj", 3, normuj, deterministic=True)
            db.execute("UPDATE zadania SET szukaj = normuj(tytul, prompt, wynik_pelny) WHERE szukaj = ''")
            if db.execute("SELECT 1 FROM stan WHERE klucz = 'nadawcy'").fetchone() is None:
                # wpisy sprzed rozpoznawania nadawców: zlecił je program albo Operator, a nie właściciel. Raz na bazę.
                for id_, prompt in db.execute("SELECT id, prompt FROM zadania WHERE zlecil = 'JARO'").fetchall():
                    if kto := nadawca(prompt):
                        db.execute("UPDATE zadania SET zlecil = ? WHERE id = ?", (kto, id_))
                db.execute("INSERT INTO stan (klucz, wartosc) VALUES ('nadawcy', '1')")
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

    def _znak(self, klucz: str, domyslny: str = "") -> str:
        r = self._baza().execute("SELECT wartosc FROM stan WHERE klucz = ?", (klucz,)).fetchone()
        return r[0] if r else domyslny

    def _ustaw_znak(self, klucz: str, wartosc: Any) -> None:
        self._baza().execute("INSERT INTO stan (klucz, wartosc) VALUES (?, ?) ON CONFLICT(klucz) DO UPDATE SET "
                             "wartosc = excluded.wartosc", (klucz, str(wartosc)))

    def _stary(self, id_: str) -> dict | None:
        r = self._baza().execute("SELECT * FROM zadania WHERE id = ?", (id_,)).fetchone()
        return dict(r) if r else None

    def _otwarte(self, prefiks: str) -> list[dict]:
        return [dict(r) for r in self._baza().execute(
            "SELECT * FROM zadania WHERE id GLOB ? AND stan IN ('w_toku', 'pytanie', 'czeka')", (prefiks + "*",))]

    def _zapisz(self, nowy: dict, stary: dict | None = None, *, stary_znany: bool = False) -> bool:
        """Wpis do bazy, gdy coś się zmieniło; pustych pól tekstu i braków źródła nie przepisuje na stare."""
        if not stary_znany:
            stary = self._stary(nowy["id"])
        w = {k: nowy.get(k) for k in _POLA_BAZY}
        for k in ("tytul", "prompt", "wlasne", "wynik", "wynik_pelny"):
            w[k] = str(w[k] or "")
        w["zasoby"] = list(w["zasoby"] or [])
        if stary is not None:
            for k in ("tytul", "prompt", "wlasne", "wynik", "wynik_pelny"):
                if not w[k] and stary[k]:
                    w[k] = stary[k]
            for k in ("start_at", "wywolania", "rodzic", "watek_id", "klucz"):
                if w[k] is None:
                    w[k] = stary[k]
            w["zasoby"] = list(dict.fromkeys([*_json(stary["zasoby"], []), *w["zasoby"]]))
        w["zasoby"] = json.dumps(w["zasoby"], ensure_ascii=False)
        if stary is not None and all(stary[k] == w[k] for k in _POLA_BAZY):
            return False
        w["zmieniono_at"] = self.zegar()
        w["szukaj"] = normuj(w["tytul"], w["prompt"], w["wynik_pelny"])
        self._baza().execute(f"INSERT OR REPLACE INTO zadania ({', '.join(w)}) VALUES ({', '.join('?' * len(w))})",
                             list(w.values()))
        if stary and stary["stan"] == "gotowe":
            self._trwaja.pop(stary["tytul"], None)
        if w["stan"] == "gotowe":
            self._trwaja.pop(w["tytul"], None)
        self._zmienione[w["id"]] = w
        if (self.oddane is not None and w["stan"] == "gotowe" and (stary is None or stary["stan"] != "gotowe")
                and self.zegar() - float(w["koniec_at"] or 0) < 3600):
            self.oddane(w)
        return True

    def _zamknij_wpis(self, stary: dict, stan: str, koniec: float, wynik: str = "") -> None:
        nowy = {**stary, "zasoby": _json(stary["zasoby"], []), "stan": stan, "koniec_at": koniec}
        if wynik:
            nowy.update(wynik=skrot_wyniku(wynik), wynik_pelny=wynik)
        self._zapisz(nowy, stary, stary_znany=True)

    def _tekst(self, t: Any, maks: int = TEKST_MAKS) -> str:
        return self.utajnij(str(t or ""))[:maks]

    def _wpis(self, *, id_: str, rodzaj: str, agent: str, zlecil: str, kanal: str, prompt: str = "", tytul: str = "",
              wlasne: str = "",
              stan: str, start_at=None, koniec_at=None, wynik: str = "", wywolania=None, zasoby=(), rodzic=None,
              watek_id=None, klucz=None, omp=None) -> dict:
        prompt, wlasne = self._tekst(prompt), self._tekst(wlasne)
        wynik_pelny = self._tekst(wynik)
        return {"id": id_, "rodzaj": rodzaj, "agent": agent or "?", "zlecil": zlecil, "kanal": kanal,
                "tytul": tytul_z(self.utajnij(tytul)) if tytul else tytul_z(wlasne or prompt),
                "prompt": prompt, "wlasne": wlasne if wlasne != prompt else "", "stan": stan,
                "start_at": start_at, "koniec_at": koniec_at, "wynik": skrot_wyniku(wynik_pelny),
                "wynik_pelny": wynik_pelny, "wywolania": wywolania, "zasoby": list(zasoby), "rodzic": rodzic,
                "watek_id": watek_id, "klucz": klucz, "omp": omp}

    # ---- obieg
    def runda(self) -> list[dict] | None:
        """Wątek silnika (co ~2 s, zbiera co RUNDA_S): skróty wpisów zmienionych w obiegu albo None."""
        teraz = self.zegar()
        if teraz - self._runda_at < RUNDA_S:
            return None
        self._runda_at = teraz
        zmiany = self.zbierz(teraz) if self.obraz is None else self.obraz.runda(self, teraz)
        return zmiany or None

    def zbierz(self, teraz: float | None = None) -> list[dict]:
        """Jeden obieg po wszystkich źródłach; błąd jednego źródła nie zatrzymuje reszty. Zwraca skróty zmienionych
        wpisów (najnowsze ZDARZENIE_MAKS po starcie)."""
        teraz = self.zegar() if teraz is None else teraz
        with self._lock:
            self._zmienione = {}
            self._runda_wersje = {}
            db = self._baza()
            if "t:" not in self._stan_zrodel:
                for stary in self._otwarte("t:"):
                    if stary["stan"] == "w_toku":
                        self._zapisz({**stary, "zasoby": _json(stary["zasoby"], []), "stan": "przerwane",
                                      "koniec_at": teraz}, stary, stary_znany=True)
                        db.execute("DELETE FROM stan WHERE klucz = ?", (f"tg:{stary['id']}",))
                db.commit()
                self._stan_zrodel["t:"] = True
            for nazwa, zrodlo in (("przebiegi", self._przebiegi), ("karty", self._karty),
                                  ("rutyny w toku", self._rutyny_w_toku), ("rutyny", self._rutyny), ("omp", self._omp),
                                  ("podagenci", self._podagenci), ("zasoby", self._zasoby)):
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
        # Czas zlecenia nie jest kolejnością zapisu: także wczorajsze zadanie może trafić do bazy dziś.
        # Po podmianie pliku, VACUUM lub ponownym użyciu ostatniego rowid czytamy od początku.
        plik = wersja[:2]
        kursor = _json(self._znak("przebiegi_kursor"), None)
        znak = 0
        if kursor and tuple(kursor[:2]) == plik:
            if conn.execute("SELECT 1 FROM przebiegi WHERE rowid = ? AND id = ?", kursor[2:]).fetchone():
                znak = kursor[2]
        otwarte_wpisy = {w["id"][2:]: w for w in self._otwarte("p:")}
        otwarte = list(otwarte_wpisy)
        # klucz sesji: sesja przebiegu, a przed jej nadaniem (kolejka, dopisek) sesja członka wątku
        sql = ("SELECT p.rowid AS nr, p.*, w.tekst AS wpis_tekst, w.dane AS wpis_dane, c.sesja_id AS sesja_czlonka FROM przebiegi p "
               "LEFT JOIN wpisy w ON w.id = p.wpis_id LEFT JOIN czlonkowie c ON c.watek_id = p.watek_id "
               "AND c.agent = p.agent AND c.rola = p.rola WHERE ")
        wiersze = {r["id"]: r for r in conn.execute(sql + "p.rowid > ? ORDER BY p.rowid", (znak,))}
        if wiersze:
            ostatni = next(reversed(wiersze.values()))
            self._ustaw_znak("przebiegi_kursor", json.dumps([*plik, ostatni["nr"], ostatni["id"]]))
        for i in range(0, len(otwarte), 500):
            kawalek = otwarte[i:i + 500]
            wiersze.update({r["id"]: r for r in conn.execute(
                sql + f"p.id IN ({','.join('?' * len(kawalek))})", kawalek).fetchall()})
        for pid in otwarte_wpisy.keys() - wiersze.keys():       # usunięty z rozmową na stałe: stanu końcowego nie będzie
            self._zamknij_wpis(otwarte_wpisy[pid], "przerwane", teraz)
        tury = _tury_omp(conn)
        tematy = {a[2:]: krotki_opis(self._tekst(t.temat)) for a, t in tury.items() if t.temat}
        for t in tury.values():
            if t.ostatnia not in wiersze:
                wiersze.update({r["id"]: r for r in conn.execute(sql + "p.id = ?", (t.ostatnia,)).fetchall()})
        # Po włączeniu dopisku powiązanie z turą może zostać tylko we wpisie właściciela.
        dopisane = {r["id"]: cel for r in wiersze.values() if r["stan"] == "wlaczony" and (cel := _cel_dopisku(r))}
        cele = list(set(dopisane.values()) - wiersze.keys())
        rodzice = {}
        for i in range(0, len(cele), 500):
            ids = cele[i:i + 500]
            rodzice.update((r["id"], r) for r in conn.execute(
                f"SELECT id, stan, agent, watek_id, zakonczony_at FROM przebiegi WHERE id IN ({','.join('?' * len(ids))})", ids))
        przekazy = sorted({r["przekaz_z"] for r in wiersze.values() if r["przekaz_z"]})
        agenci_przekazu = {r[0]: r[1] for r in conn.execute(
            f"SELECT id, agent FROM przebiegi WHERE id IN ({','.join('?' * len(przekazy))})", przekazy).fetchall()} \
            if przekazy else {}
        wpisy_omp: dict | None = None
        for r in wiersze.values():
            if str(r["lancuch_id"] or "").startswith("tura:") and r["zrodlo"] == "system" and not r["wpis_id"]:
                continue          # przebieg, który tylko śledzi turę sesji omp bez wiadomości z panelu, to nie zadanie
            if _czy_czat(r["payload"]) or _czy_czat(r["wpis_dane"]):
                continue          # tura zwykłej rozmowy (docs/HQ.md „Zwykła rozmowa”): nie zadanie floty, nie wraca w osi
            if str(r["watek_id"] or "").startswith(PROBNY_WATEK):
                continue
            id_ = f"p:{r['id']}"
            stary = self._stary(id_)
            tura = tury.get(str(r["agent"] or ""))
            if stary is not None and stary["stan"] in STANY_KONCOWE and not (tura and tura.ostatnia == r["id"]):
                continue                                  # skończony wpis zostaje, jak był
            stan_p = r["stan"]
            cel = r["dopisany_do"]
            rodzic = None
            if stan_p == "wlaczony":
                cel = dopisane.get(r["id"])
                rodzic = wiersze.get(cel) or rodzice.get(cel)
                if rodzic and rodzic["agent"] == r["agent"] and rodzic["watek_id"] == r["watek_id"]:
                    stan_p = rodzic["stan"]
                else:
                    rodzic = cel = None
            stan = STAN_PRZEBIEGU.get(stan_p, "w_toku")
            agent = str(r["agent"] or "")
            omp = r["zaplecze"] == "omp" or agent.startswith("s:")
            agent = agent[2:] if agent.startswith("s:") else agent
            koniec_w_turze = None
            if tura is not None:
                stan, koniec_w_turze = tura.stan(r["id"], stan_p, stan)
            elif omp and stan_p == "przyjety" and r["powod"] in ("kolejka", "terminal"):
                stan = "czeka"                            # leży w skrzynce sesji
            if omp and r["stan"] == "wlaczony" and koniec_w_turze is None:
                if rodzic:
                    koniec_w_turze = rodzic["zakonczony_at"]
                elif stan == "gotowe":
                    stan = "nieznany"  # sam odbiór wiadomości nie potwierdza sukcesu
                if not koniec_w_turze and stary and stary["stan"] in STANY_OTWARTE:
                    koniec_w_turze = teraz
            payload = _json(r["payload"], {}) or {}
            prompt = str(r["wpis_tekst"] or (payload.get("prosba") if isinstance(payload, dict) else "") or "")
            wlasne = slowa_wlasciciela(prompt, r["wpis_dane"])      # zlecenie; cytat zostaje w całej wiadomości
            koniec = (koniec_w_turze or r["zakonczony_at"] or r["ostatnie_zdarzenie_at"] or r["utworzony_at"]) \
                if stan in STANY_KONCOWE else None
            wynik = ""
            if stan in STANY_KONCOWE:
                if omp and wpisy_omp is None:
                    wpisy_omp = self._wpisy_omp()
                wynik = self._wynik_przebiegu(r, agent, omp, wpisy_omp or {}, teraz)
            kroki = _json(r["kroki"], None)
            zlecil = {"wlasciciel": "JARO", "decyzja": "JARO", "nadzor": "JARO"}.get(r["zrodlo"], agent)
            if zlecil == "JARO":             # Operator i programy piszą z panelu jak właściciel, ale podpisują się
                zlecil = nadawca(wlasne) or zlecil
            if r["zrodlo"] == "przekaz" and r["przekaz_z"]:
                z = str(agenci_przekazu.get(r["przekaz_z"]) or agent)
                zlecil = z[2:] if z.startswith("s:") else z
            self._zapisz(self._wpis(
                id_=id_, rodzaj="panel", agent=agent, zlecil=zlecil, kanal="panel", prompt=prompt, wlasne=wlasne, stan=stan,
                start_at=r["utworzony_at"], koniec_at=koniec, wynik=wynik,
                wywolania=sum(1 for k in kroki if isinstance(k, dict) and k.get("narzedzie"))
                if isinstance(kroki, list) else None,
                rodzic=f"p:{cel or r['przekaz_z']}" if (cel or r["przekaz_z"]) else None,
                watek_id=r["watek_id"], omp=omp, klucz=None if omp or not (r["sesja_id"] or r["sesja_czlonka"])
                else f"sesja:{r['sesja_id'] or r['sesja_czlonka']}"), stary, stary_znany=True)
        self._tematy = tematy
        self._do_zatwierdzenia.append(("przebiegi", wersja))

    def _angielski(self) -> bool:
        """Język właściciela: w nim są zdania, które oś zapisuje sama."""
        return _obok("flota_miejsce").po_angielsku(self.dane / "jarvo" / "knowledge" / "user" / "USER.md")

    def _wynik_przebiegu(self, r, agent: str, omp: bool, wpisy_omp: dict, teraz: float) -> str:
        blad = _json(r["blad"], None)
        if isinstance(blad, dict) and (blad.get("komunikat") or blad.get("szczegoly")):
            tekst = self._angielski() and blad.get("komunikat_en") or blad.get("komunikat")
            return " ".join(str(x or "") for x in (tekst, blad.get("szczegoly"))).strip()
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
        otwarte = {w["id"][2:]: w for w in self._otwarte("k:")}
        if znak <= 0 or maks < znak:                 # pierwszy obieg albo nowa tablica: wszystkie karty
            ids = [r[0] for r in conn.execute("SELECT id FROM tasks").fetchall()]
        else:
            ids = [r[0] for r in conn.execute("SELECT DISTINCT task_id FROM task_events WHERE id > ?", (znak,)).fetchall()]
            ids.extend(otwarte.keys() - set(ids))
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
            otwarte.pop(t["id"], None)
            if str(t.get("session_id") or "").startswith(PROBNA_SESJA) \
                    or str(powiazania.get(t["id"], ("",))[0] or "").startswith(PROBNY_WATEK):
                continue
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
        for stary in otwarte.values():
            self._zamknij_wpis(stary, "przerwane", teraz)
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
            watek = (r[0] if r else None) or (p["watek_id"] if p else None) or self._watek_sesji(conn, t.get("session_id"))
            out[t["id"]] = (watek, p["id"] if p else None)
        return out

    @staticmethod
    def _watek_sesji(conn: sqlite3.Connection, sesja: Any, profil: str | None = None) -> str | None:
        """Id sesji jest unikalne w obrębie agenta. Bez profilu nie zgaduj między dwiema rozmowami."""
        if not sesja:
            return None
        if profil is not None:
            r = conn.execute("SELECT watek_id FROM sesje WHERE agent = ? AND sesja_id = ?",
                             (profil, str(sesja))).fetchone()
            return r[0] if r else None
        w = conn.execute("SELECT DISTINCT watek_id FROM sesje WHERE sesja_id = ? AND watek_id IS NOT NULL LIMIT 2",
                         (str(sesja),)).fetchall()
        return w[0][0] if len(w) == 1 else None

    # ---- rutyny
    def _zadania_rutyn(self, profil: str) -> dict[str, dict]:
        """Zadania harmonogramu profilu (`cron/jobs.json`) po id."""
        lista_ = (_czytaj_json(self.dane / "profiles" / profil / "cron" / "jobs.json") or {}).get("jobs")
        return {str(j["id"]): j for j in lista_ if isinstance(j, dict) and j.get("id")} if isinstance(lista_, list) else {}

    def _rutyny_w_toku(self, teraz: float) -> None:
        """Rutyny i przypomnienia, które trwają dłużej niż RUTYNA_W_TOKU_S (`w:<wykonanie>`). Wpis zamyka raport
        (`_rutyny`), a gdy raportu nie ma, stan wykonania z księgi harmonogramu. Bez trwającej rutyny runda to sam
        `PRAGMA data_version` na profil."""
        stare = self._stan_zrodel.get("wykonania") or {"at": float("-inf"), "bazy": {}, "otwarte": True}
        nowe = dict(stare)
        if teraz - stare["at"] >= PRZEGLAD_RUTYN_S or teraz < stare["at"]:
            nowe["at"] = teraz
            nowe["bazy"] = {p: stare["bazy"].get(p) for p in (self.dane / "profiles").glob("*/cron/executions.db")}
        trwajace = {}
        for plik, znane in nowe["bazy"].items():
            wersja, conn = self._zrodlo_db(plik)
            if conn is None:
                continue
            if znane is None or znane[0] != wersja:
                znane = wersja, [(w["id"], w["job_id"], _czas_iso(w["start"])) for w in conn.execute(
                    "SELECT id, job_id, COALESCE(started_at, claimed_at) AS start FROM executions "
                    "WHERE status IN ('claimed', 'running')").fetchall()]
            nowe["bazy"] = {**nowe["bazy"], plik: znane}
            trwajace[plik] = conn, [w for w in znane[1] if w[2] is not None and teraz - w[2] >= RUTYNA_W_TOKU_S]
        if stare["otwarte"] or any(dlugie for _c, dlugie in trwajace.values()):
            nowe["otwarte"] = self._wpisy_rutyn(trwajace, teraz)
        self._do_zatwierdzenia.append(("wykonania", nowe))

    def _wpisy_rutyn(self, trwajace: dict[Path, tuple], teraz: float) -> bool:
        """Zakłada wpisy długich rutyn i zamyka skończone; True = coś jest jeszcze w toku."""
        otwarte = {w["id"]: w for w in self._otwarte("w:")}
        for plik, (conn, dlugie) in trwajace.items():
            profil = plik.parent.parent.name
            zadania = None
            for nr, zadanie, start in dlugie:
                id_ = f"w:{nr}"
                if id_ in otwarte or self._stary(id_):     # skończony wpis: raport był przed końcem wykonania
                    continue
                zadania = self._zadania_rutyn(profil) if zadania is None else zadania
                z = zadania.get(zadanie) or {}
                if (not z and re.fullmatch(r"[a-f0-9]{12}", zadanie)) or _obok("przypomnienia").obcy_odbiorca(z):
                    continue
                zrodlo = z.get("origin") if isinstance(z.get("origin"), dict) else {}
                _wr, rozmowy = self._zrodlo_db(self.rozmowy_db)
                watek = self._watek_sesji(rozmowy, zrodlo.get("chat_id"), profil) \
                    if rozmowy is not None and zrodlo.get("platform") == "api_server" else None
                self._zapisz(self._wpis(
                    id_=id_, rodzaj="rutyna", agent=profil, zlecil="rutyna", kanal="cron",
                    tytul=str(z.get("name") or zadanie), prompt=str(z.get("prompt") or ""), stan="w_toku",
                    start_at=start, watek_id=watek, klucz=f"rutyna:{profil}/{zadanie}"))
            for stary in [x for x in otwarte.values() if x["agent"] == profil]:
                w = conn.execute("SELECT status, finished_at FROM executions WHERE id = ?", (stary["id"][2:],)).fetchone()
                koniec = _czas_iso(w["finished_at"]) if w else None
                if w and (w["status"] in ("claimed", "running") or (koniec and teraz - koniec < RAPORT_S)):
                    continue
                stan = {"completed": "gotowe", "cancelled": "przerwane"}.get(w["status"], "blad") if w else "przerwane"
                self._zamknij_wpis(stary, stan, koniec or teraz)
        # Brak połączenia z księgą to nie dowód usunięcia profilu.
        for stary in otwarte.values():
            katalog = self.dane / "profiles" / stary["agent"]
            if katalog / "cron" / "executions.db" not in trwajace:
                try:
                    katalog.stat()
                except FileNotFoundError:
                    self._zamknij_wpis(stary, "przerwane", teraz)
                except OSError:
                    continue
        return bool(self._otwarte("w:"))

    def _w_toku_do_raportu(self, r: sqlite3.Row) -> dict | None:
        """Wpis `w:` wykonania, które napisało ten raport, jeszcze bez wyniku; None = raport ma własny wpis (krótki bieg
        albo nie wiadomo, czyj jest). Raport z numerem wykonania zamiast nazwy pliku należy dokładnie do niego."""
        zadanie, _, znak = str(r["id"]).partition("/")[2].partition("/")
        czekaja = {w["id"][2:]: dict(w) for w in self._baza().execute(
            "SELECT * FROM zadania WHERE klucz = ? AND id LIKE 'w:%' AND wynik = '' AND start_at <= ?",
            (f"rutyna:{r['profil']}/{zadanie}", r["ts"])).fetchall()}
        if not czekaja or znak in czekaja:
            return czekaja.get(znak)
        if znak.startswith(("nie-ruszylo-", "minelo-")):  # termin bez wykonania, nie wynik trwającej pracy
            return None
        # wykonania z księgi harmonogramu, także krótkie, których na osi nie ma; księga usuwa najstarsze
        biegi = {nr: (w["start_at"], w["koniec_at"]) for nr, w in czekaja.items()}
        _wersja, conn = self._zrodlo_db(self.dane / "profiles" / str(r["profil"]) / "cron" / "executions.db")
        if conn is not None:
            biegi.update((w["id"], (_czas_iso(w["start"]), _czas_iso(w["finished_at"]))) for w in conn.execute(
                "SELECT id, COALESCE(started_at, claimed_at) AS start, finished_at FROM executions "
                "WHERE job_id = ? AND status != 'missed'", (zadanie,)).fetchall())
        return czekaja.get(_bieg_raportu(biegi, r["ts"]) or "")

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
            if r["rodzaj"] in ("karta", "praca"):      # koniec pracy z tablicy i sesji omp oś zna z ich własnych baz
                continue
            w_toku = self._w_toku_do_raportu(r)
            stan = "blad" if r["blad"] else "gotowe"
            if w_toku:
                # Późniejsze powiadomienie uzupełnia tylko treść, nie zmienia rozstrzygnięcia księgi.
                if w_toku["stan"] in STANY_KONCOWE:
                    self._zamknij_wpis(w_toku, w_toku["stan"], w_toku["koniec_at"], self._tekst(r["tekst"]))
                else:
                    self._zamknij_wpis(w_toku, stan, r["ts"], self._tekst(r["tekst"]))
                continue
            watek = None
            if "sesja" in r.keys() and r["sesja"]:
                _, rozmowy = self._zrodlo_db(self.rozmowy_db)
                if rozmowy is not None:
                    watek = self._watek_sesji(rozmowy, r["sesja"], r["profil"])
            self._zapisz(self._wpis(
                id_=f"r:{r['id']}", rodzaj="rutyna", agent=r["profil"], zlecil="rutyna", kanal="cron",
                tytul=r["nazwa"] or r["rodzaj"], stan=stan, watek_id=watek,
                start_at=r["ts"], koniec_at=r["ts"], wynik=r["tekst"]))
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
        if syg != self._wpisy_omp_syg:
            self._klucze_omp = None
            self._wpisy_omp_cache = {}
            self._wpisy_omp_syg = None
            # omp.wpisy() zwraca {} także po błędzie odczytu. Rozpoznajemy wpisy z jednego odczytu,
            # osobno: wadliwa sesja nie usuwa swoich prac ani nie blokuje pozostałych.
            dane = _czytaj_json(plik) if syg is not None else None
            if dane is not None:
                self._klucze_omp = set()
                for nazwa, surowy in dane.items():
                    klucz = nazwa.strip().lower()
                    self._klucze_omp.add(klucz)
                    try:
                        w = self.omp.wpis_z(klucz, surowy, self.dom)
                    except (OSError, ValueError, TypeError, OverflowError):
                        continue
                    if w and not w.blad and w.skrzynka:
                        w.konfig = plik
                        self._wpisy_omp_cache[klucz] = w
                self._wpisy_omp_syg = syg
        return self._wpisy_omp_cache

    def _omp(self, teraz: float) -> None:
        wpisy = self._wpisy_omp()
        zmiana_sesji = self._klucze_omp is not None and self._wpisy_omp_syg != self._stan_zrodel.get("sesje_omp")
        if zmiana_sesji:
            for stary in self._otwarte("o:"):
                if stary["agent"] not in self._klucze_omp:
                    self._zamknij_wpis(stary, "przerwane", teraz)
            self._do_zatwierdzenia.append(("sesje_omp", self._wpisy_omp_syg))
        for klucz, w in wpisy.items():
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
                    if mtime <= znak - ZAKLADKA_S:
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
            if (pop is None or zmiana_sesji or zmiana_kat or s_stan != pop[0] or s_nowe != pop[1]
                    or (pop[2] is not None and (not pop[3] or not self.omp.zyje(pop[2])))):
                aktywny_pid, ma_start = self._omp_w_toku(w, teraz, widziane)
                self._do_zatwierdzenia.append((klucz_tok, (s_stan, s_nowe, aktywny_pid, ma_start)))

    def _wpis_omp(self, w, stem: str, d: dict, stan: str, start, koniec, wynik) -> dict:
        zrodlo = str(d.get("zrodlo") or "telegram")
        zlecil, kanal = ZRODLO_OMP.get(zrodlo, ("rutyna", "cron"))
        if zrodlo == "telegram" and str(d.get("nazwa") or w.nazwa) != w.nazwa:
            zlecil, kanal = "rutyna", "cron"                 # skrypt piszący do skrzynki (czuwanie, wyścigi)
        prompt, wlasne = str(d.get("tekst") or ""), ""
        if zlecil == "JARO":
            wlasne = slowa_wlasciciela(prompt, d)
            zlecil = nadawca(wlasne) or zlecil
        elif zlecil == "Operator" and prompt.lstrip().startswith(("Od Jarva", "From Jarvo")):
            zlecil = "jarvo"
        return self._wpis(id_=f"o:{w.klucz}:{stem}", rodzaj="omp", omp=True, agent=w.klucz, zlecil=zlecil, kanal=kanal,
                          prompt=prompt, wlasne=wlasne, stan=stan, start_at=start, koniec_at=koniec,
                          wynik=str(wynik or ""))

    def _omp_w_toku(self, w, teraz: float, widziane: set[str]) -> tuple[Any, bool]:
        """Wiadomości spoza panelu z `nowe/`: pliki wzięte do żywej tury lub do niej dopisane są w toku,
        pozostałe czekają w kolejce."""
        stan = self.omp.czytaj_stan(w)
        tura = stan.get("tura") if isinstance(stan.get("tura"), dict) else None
        obecne = set()
        aktywny_pid, start_tury = None, None
        if tura and self.omp.zyje(tura.get("pid")):
            aktywny_pid = tura.get("pid")
            start_tury = _obok("flota_miejsce").liczba(tura.get("start"), teraz)
        for p in sorted(w.nowe.glob("*.json")) if w.nowe.is_dir() else []:
            d = _czytaj_json(p)
            if not d or d.get("zrodlo") == "panel":
                continue
            try:
                start = _czas_omp(d.get("czas")) or p.stat().st_mtime
            except OSError:
                continue                                     # skrzynka właśnie ją przeniosła
            obecne.add(p.stem)
            w_turze = False
            if start_tury is not None:
                if isinstance(tura.get("pliki"), list):
                    w_turze = p.name in tura["pliki"] or bool(tura.get("id") and d.get("wlaczony") == tura["id"])
                else:  # starsza skrzynka nie podawała listy plików
                    w_turze = start <= start_tury + 2
            self._zapisz(self._wpis_omp(w, p.stem, d, "w_toku" if w_turze else "czeka", start, None, ""))
        for stary in self._otwarte(f"o:{w.klucz}:"):
            stem = stary["id"].split(":", 2)[2]
            if stem in obecne or stem in widziane:
                continue
            if (w.zrobione / f"{stem}.json").exists() or (w.bledy / f"{stem}.json").exists() \
                    or (w.nowe / f"{stem}.json").exists():
                continue                                     # zrobione dojdzie w obiegu po znaczniku, nowe czeka
            self._zamknij_wpis(stary, "przerwane", teraz)
        return aktywny_pid, bool(aktywny_pid and tura.get("start"))

    # ---- podagenci i prace w tle sesji omp
    def _podagenci(self, teraz: float) -> None:
        """Jeden wpis na bieg podagenta (`a:`) i pracy w tle (`b:`), od startu do końca. Zlecenie i odpowiedź zostają
        w rozmowie sesji; na osi jest nazwa, jedno zdanie, model i maszyny."""
        prace, self.prace = self.prace, None
        if prace is None:
            return
        # Brak listy albo awaria odczytu nie jest pustą listą. Usunięta sesja kończy wszystkie swoje prace.
        otwarte = {w["id"]: w for x in ("a:", "b:") for w in self._otwarte(x)
                   if w["agent"] in prace or (self._klucze_omp is not None and w["agent"] not in self._klucze_omp)}
        for klucz, lista_ in prace.items():
            for p in lista_:
                od, w_tle = p.get("od"), bool(p.get("id"))
                if not isinstance(od, (int, float)):
                    continue
                nazwa, opis = str(p.get("nazwa") or ""), p.get("opis")
                id_ = f"b:{klucz}:{p['id']}" if w_tle else id_podagenta(klucz, nazwa, od)
                stary = otwarte.pop(id_, None) or self._stary(id_)
                if stary is None and not w_tle:         # bieg zapisany przed milisekundami w id ma dalej jeden wpis
                    dawny = self._stary(f"a:{klucz}:{nazwa}:{int(od)}")
                    if dawny and dawny["start_at"] is not None and abs(dawny["start_at"] - od) < 0.001:
                        stary, id_ = dawny, dawny["id"]
                        otwarte.pop(id_, None)
                stan = {"gotowe": "gotowe", "przerwany": "przerwane", "blad": "blad", "czeka": "czeka"}.get(p.get("stan"), "w_toku")
                koncowy = stan in STANY_KONCOWE
                if stary and koncowy and stary["stan"] in STANY_KONCOWE:
                    continue
                tytul = tytul_pracy(nazwa, opis)
                if stary and not opis and stary["tytul"].startswith(f"{nazwa}: "):
                    tytul = stary["tytul"]              # lista bez opisu nie kasuje opisu tego samego biegu
                nowy = self._wpis(id_=id_, rodzaj="praca" if w_tle else "podagent", agent=klucz, zlecil=klucz,
                                  kanal="terminal", tytul=tytul, stan=stan, start_at=od,
                                  koniec_at=(p.get("koniec") or teraz) if koncowy else None,
                                  wynik=str(p.get("wynik") or "") if koncowy else "",
                                  wywolania=p.get("kroki") if type(p.get("kroki")) is int else None,
                                  zasoby=[z for z in p.get("zasoby") or [] if isinstance(z, str)])
                if p.get("model"):
                    nowy["zasoby"].append(f"model:{p['model']}")
                # sam licznik kroków nie jest zmianą, o której trzeba mówić co 5 sekund
                if stary and stary["stan"] == stan and stary["tytul"] == nowy["tytul"] \
                        and set(nowy["zasoby"]) <= set(_json(stary["zasoby"], [])):
                    continue
                self._zapisz(nowy, stary, stary_znany=True)
        for stary in otwarte.values():
            # zniknięcie z listy nie jest dowodem powodzenia: agent bez odpowiedzi jest przerwany, a program ma stan
            # `nieznany` i nie wchodzi do czasów udanych biegów (`zwykle_trwa`)
            if stary["rodzaj"] == "podagent" or any(z.startswith("model:") for z in _json(stary["zasoby"], [])):
                self._zamknij_wpis(stary, "przerwane", teraz)
            else:
                self._zamknij_wpis(stary, "nieznany", teraz, "The program ended; its result is unknown." if self._angielski()
                                   else "Program się skończył; jego wyniku nie znam.")

    # ---- dane do obrazu „teraz” (flota_obraz.py)
    def otwarte(self) -> list[dict]:
        """Wpisy w toku i pytania od najstarszego, z `opis` (nad czym to jest, słowami właściciela) i `wlasciciela`
        (czeka na to właściciel: jego wiadomość albo zadanie z jego rozmowy)."""
        out = []
        for r in self._baza().execute(
                "SELECT id, rodzaj, agent, zlecil, tytul, stan, start_at, zasoby, rodzic, watek_id, klucz, omp, "
                "CASE WHEN rodzaj IN ('panel', 'omp') THEN substr(COALESCE(NULLIF(wlasne, ''), prompt), 1, 600) ELSE '' END "
                "AS prompt FROM zadania "
                "WHERE stan IN ('w_toku', 'pytanie') ORDER BY COALESCE(start_at, zmieniono_at), id").fetchall():
            w = _wiersz(r, r.keys())
            prompt = w.pop("prompt")
            w["wlasciciela"], rodzic = w["zlecil"] == "JARO", w["rodzic"]
            for _ in range(5):
                x = self._stary(rodzic) if rodzic and not w["wlasciciela"] else None
                # dopisek do trwającej tury liczy się sam: do tury właściciela potrafi dopisać się automat
                if x is None or (rodzic.startswith("p:") and x["agent"] == w["agent"]):
                    break
                w["wlasciciela"], rodzic = x["zlecil"] == "JARO", x["rodzic"]
            opis = krotki_opis(prompt)
            if automat(prompt):         # meldunek w trakcie pracy nie jest jej opisem
                opis = self._zlecenie_wlasciciela(w["agent"], w["watek_id"], w["start_at"], w["omp"]) or opis
            temat = self._tematy.get(w["agent"]) if w["omp"] else ""
            w["opis"] = temat or opis or w["tytul"]
            out.append(w)
        return out

    def _zlecenie_wlasciciela(self, agent: str, watek: str | None, do_kiedy: float | None, omp: bool) -> str:
        """Ostatnie zlecenie właściciela z tej samej rozmowy sprzed `do_kiedy`: wstecz po meldunkach programów, dopóki
        praca szła bez przerwy. Po przerwie automat zaczyna własną pracę i jej opisem jest jego wiadomość. Wiadomość
        sesji omp spoza panelu nie ma wątku, bo sesja ma jedną rozmowę."""
        if do_kiedy is None:
            return ""
        wiersze = self._baza().execute(
            "SELECT substr(COALESCE(NULLIF(wlasne, ''), prompt), 1, 600) AS prompt, zlecil, start_at, "
            "COALESCE(koniec_at, ?) AS koniec FROM zadania WHERE agent = ? AND rodzaj IN ('panel', 'omp') "
            "AND stan IN ('w_toku', 'pytanie', 'gotowe', 'blad') "
            "AND (omp = ? OR (omp IS NULL AND watek_id = ?)) "
            "AND (watek_id = ? OR watek_id IS NULL OR ? IS NULL) AND start_at >= ? AND start_at < ? ORDER BY start_at",
            (do_kiedy, agent, omp, watek, watek, watek, do_kiedy - 86400, do_kiedy)).fetchall()
        # praca bez przerwy: liczy się koniec najdłuższej z wcześniejszych, a nie ostatniego krótkiego dopisku
        konce, najdalej = [], float("-inf")
        for r in wiersze:
            najdalej = max(najdalej, r["koniec"])
            konce.append(najdalej)
        nastepna = do_kiedy
        for r, koniec in zip(reversed(wiersze), reversed(konce)):
            if nastepna - koniec > PRZERWA_W_PRACY_S:
                return ""
            nastepna = r["start_at"]
            if automat(r["prompt"]):
                continue
            if r["zlecil"] != "JARO":
                return ""
            if opis := krotki_opis(r["prompt"]):
                return opis
        return ""

    def model_pracy(self, w: dict) -> str:
        """Model, na którym idzie ta praca agenta Hermesa, ten sam co pod rozmową; pusty = z ustawień agenta."""
        nr = w["id"].partition(":")[2]
        try:
            if w["rodzaj"] == "panel":
                _wersja, conn = self._zrodlo_db(self.rozmowy_db)
                r = conn.execute("SELECT payload, wyslany_at FROM przebiegi WHERE id = ?", (nr,)).fetchone() if conn else None
                payload = _json(r["payload"], None) if r else None
                wybor = payload.get("model") if isinstance(payload, dict) else None
                if isinstance(wybor, dict) and wybor.get("model"):
                    return str(wybor["model"])
                # wysłana bez wyboru idzie na modelu z ustawień, a jeszcze niewysłana weźmie wybór z rozmowy
                return "" if r is None or r["wyslany_at"] else self._model_watku(conn, w["watek_id"], w["agent"])
            if w["rodzaj"] == "karta":
                _wersja, conn = self._zrodlo_db(self.kanban_db)
                r = conn.execute("SELECT model_override FROM tasks WHERE id = ?", (nr,)).fetchone() if conn else None
                return str(r[0] or "") if r else ""
            if w["rodzaj"] == "rutyna":
                profil, _, zadanie = str(w["klucz"] or "").removeprefix("rutyna:").partition("/")
                return str((self._zadania_rutyn(profil).get(zadanie) or {}).get("model") or "") if zadanie else ""
        except sqlite3.Error:
            pass
        return ""

    @staticmethod
    def _model_watku(conn: sqlite3.Connection, watek: Any, agent: str) -> str:
        r = conn.execute("SELECT wartosc FROM meta WHERE klucz = ?", (f"model:{watek}:{agent}",)).fetchone()
        d = _json(r[0], None) if r else None
        return str(d.get("model") or "") if isinstance(d, dict) else ""

    def model_rozmowcy(self, agent: str, sesja: str = "") -> str:
        """Model następnej tury we własnym wątku sesji albo w stałej rozmowie profilu."""
        try:
            _wersja, conn = self._zrodlo_db(self.rozmowy_db)
            if conn is None:
                return ""
            if sesja:
                watek = self._watek_sesji(conn, sesja, agent)
                if watek:
                    return self._model_watku(conn, watek, agent)
                if not sesja.startswith("jarvo_r_"):
                    return ""
            r = conn.execute("SELECT id FROM watki WHERE rozmowca = ?", (f"f:{agent}",)).fetchone()
            return self._model_watku(conn, r[0], agent) if r else ""
        except sqlite3.Error:
            return ""

    def zwykle_trwa(self, tytul: str) -> float | None:
        """Ile zwykle trwa praca o tym tytule: środkowy z ostatnich udanych biegów (co najmniej dwóch)."""
        tytul = tytul_z(tytul)
        if tytul not in self._trwaja:
            czasy = sorted(r[0] for r in self._baza().execute(
                "SELECT koniec_at - start_at FROM zadania WHERE tytul = ? AND stan = 'gotowe' AND koniec_at > start_at "
                "ORDER BY start_at DESC LIMIT 9", (tytul,)).fetchall())
            if len(self._trwaja) > 300:
                self._trwaja.clear()
            self._trwaja[tytul] = czasy[len(czasy) // 2] if len(czasy) >= 2 else None
        return self._trwaja[tytul]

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


def tytul_pracy(nazwa: str, opis: Any) -> str:
    """Tytuł podagenta albo pracy w tle na osi; po nim szuka się wcześniejszych biegów."""
    return f"{nazwa}: {opis}" if opis else nazwa


def _cel_dopisku(r: sqlite3.Row) -> str | None:
    cel = r["dopisany_do"]
    if not cel:
        dane = _json(r["wpis_dane"], {})
        cel = dane.get("dopisane_do") if isinstance(dane, dict) else None
    return cel if isinstance(cel, str) and cel and cel != r["id"] else None


class TuraOmp:
    """Trwająca tura sesji omp: wiadomości dosłane w trakcie należą do niej, a pracą w toku jest ostatnia z nich.
    24.12 pierwsza wisiała „w toku” od 02:12 cały dzień, a najnowsza, nad którą sesja pracowała, była „gotowa”."""

    def __init__(self):
        self.konce: dict[str, float | None] = {}
        self.ostatnia, self.temat = "", ""

    def stan(self, id_: str, surowy: str, stan: str) -> tuple[str, float | None]:
        """(stan, koniec) wiadomości: starszą zamyka chwila następnej, a meldunek programu jest gotowy od razu;
        wiadomość spoza tury zostaje przy swoim."""
        if id_ == self.ostatnia:
            return "w_toku", None
        if surowy == "przyjety":                         # tura jej nie wzięła: czeka w kolejce sesji
            return "czeka", None
        if id_ in self.konce:
            return "gotowe", self.konce[id_]
        return stan, None


def _tury_omp(conn: sqlite3.Connection) -> dict[str, TuraOmp]:
    """Trwające tury sesji omp po agencie (`s:op`); lista stanów w SQL jak w indeksie `przebiegi_aktywne`."""
    tury: dict[str, TuraOmp] = {}
    for a in conn.execute(
            "SELECT id, agent, watek_id, utworzony_at AS start FROM przebiegi WHERE stan IN ('kolejka','wysylanie',"
            "'przyjety','pracuje','czeka_na_ture','czeka_na_zgode','zatrzymywanie','dopisany') AND stan = 'pracuje' "
            "AND agent LIKE 's:%' ORDER BY utworzony_at DESC, id DESC").fetchall():
        if a["agent"] in tury:
            continue
        tura = TuraOmp()
        for r in conn.execute(
                "SELECT p.id, p.stan, p.dopisany_do, p.utworzony_at, w.tekst, w.dane AS wpis_dane "
                "FROM przebiegi p LEFT JOIN wpisy w ON w.id = p.wpis_id "
                "WHERE p.watek_id = ? AND p.utworzony_at >= ? AND p.agent = ? AND p.stan IN ('pracuje', 'wlaczony') "
                "AND NOT (p.zrodlo = 'system' AND p.wpis_id IS NULL) "
                "ORDER BY p.utworzony_at, w.seq", (a["watek_id"], a["start"], a["agent"])).fetchall():
            if r["id"] != a["id"] and (r["stan"] != "wlaczony" or _cel_dopisku(r) != a["id"]):
                continue
            tekst = slowa_wlasciciela(r["tekst"], r["wpis_dane"])
            meldunek = automat(tekst) is not None
            if meldunek and tura.ostatnia:
                tura.konce[r["id"]] = None
                continue                                 # meldunek programu nie zmienia tego, nad czym sesja pracuje
            if tura.ostatnia:
                tura.konce[tura.ostatnia] = float(r["utworzony_at"] or 0)
            tura.ostatnia = r["id"]
            if not meldunek and (len(tekst) >= TEMAT_OD or not tura.temat):
                tura.temat = tekst
        if tura.ostatnia:
            tury[a["agent"]] = tura
    return tury


def _czytaj_json(p: Path) -> dict | None:
    try:
        d = json.loads(Path(p).read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None
    return d if isinstance(d, dict) else None


# ----------------------------------------------------------------------------------------------- trasy

class BladOdwolania(Exception):
    """`jarvo flota stop` nie dało wyniku: brak start.py, błąd uruchomienia, limit czasu albo wyjście bez JSON."""


def odwolaj_procesem(karta: str, *, uruchom: Callable = subprocess.run, start: Path | str | None = None,
                     user_md: Path | None = None) -> dict:
    """Odwołanie zadania dokładnie jak w terminalu: `jarvo flota stop --json <karta> <POWOD_PANELU>` osobnym procesem
    (ten sam Python, start.py, argv jako lista, bez powłoki). Wtyczka HQ nie ma pakietu jarvo, więc logika zostaje
    w jednym miejscu (jarvo/os_floty_cli.py `odwolaj`). Zwraca słownik polecenia: lista, lista_ok, zatrzymane, zywe,
    kod (kod 1 = żyją procesy albo lista zadań odmówiła archiwum; to też wynik, nie błąd)."""
    start = START if start is None else Path(start)
    if not start.is_file():
        raise BladOdwolania(f"brak {start.name}")
    try:
        en = user_md is not None and _obok("flota_miejsce").po_angielsku(user_md)
        powod = "cancelled from the dashboard" if en else POWOD_PANELU
        r = uruchom([sys.executable, "-I", "-X", "utf8", str(start), "flota", "stop", "--json", karta, powod],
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
    user_md = Path(plik).parent.parent / "knowledge" / "user" / "USER.md"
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
        except (ValueError, OverflowError):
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
            if odwolaj is None:
                wynik = await asyncio.to_thread(odwolaj_procesem, karta, user_md=user_md)
            else:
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
                              "lista_ok": wynik.get("lista_ok"),
                              **({"nieznane": True} if wynik.get("nieznane") else {})}}

