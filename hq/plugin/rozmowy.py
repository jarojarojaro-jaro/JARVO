"""Magazyn rozmów aplikacji Jarvo: `<dane>/jarvo/state/rozmowy.db` (SQLite, tryb 0600).

Wątki (rozmowy z paska bocznego), ich członkowie (agent + jego sesja Hermesa, tworzona leniwie), rodowód sesji
(rotacje po kompresji, import, przejęcie), wpisy wątku (wiadomości właściciela i notatki systemu: tekstu agentów tu
nie kopiujemy, czytamy go z state.db profilu), przebiegi (jedna tura agenta zlecona przez aplikację = jedno
`POST /v1/runs`), przekazania i karty kanbana wątku. Opis schematu i zasad: docs/HQ.md „Rozmowy”.

- Jedno połączenie piszące (wątek silnika), WAL, synchronous=NORMAL, foreign_keys, busy_timeout 5 s; każdy zapis
  w jednej transakcji (BEGIN IMMEDIATE). Odczyty z innych wątków otwierają krótkie połączenia tylko do odczytu.
- Migracje numerowane (`PRAGMA user_version`, każda w jednej transakcji, dziennik w tabeli `migracje`); przed
  przejściem na nową wersję kopia `rozmowy.db.bak-v<stara>` przez `sqlite3 .backup` (zostają dwie ostatnie).
- Import starych rozmów Bazy (`hq-sessions.json`, docs/HQ.md „Rozmowy”): `migruj_hq_sessions`, idempotentny
  per sesja przez tabelę `sesje`.
Czysty Python (sqlite3), bez Hermesa i FastAPI: testy na hoście (tests/test_rozmowy_db.py).
"""

from __future__ import annotations

import importlib.util
import json
import os
import re
import secrets
import sqlite3
import sys
import threading
import time
import unicodedata
from contextlib import contextmanager
from pathlib import Path
from typing import Any, Callable, Iterable, Iterator, Mapping

def _sciezki():
    mod = sys.modules.get("jarvo_hq_sciezki")
    if mod is None:
        spec = importlib.util.spec_from_file_location("jarvo_hq_sciezki", Path(__file__).with_name("sciezki.py"))
        mod = importlib.util.module_from_spec(spec)
        sys.modules["jarvo_hq_sciezki"] = mod
        spec.loader.exec_module(mod)
    return mod


def _proba():
    mod = sys.modules.get("jarvo_hq_proba")
    if mod is None:
        spec = importlib.util.spec_from_file_location("jarvo_hq_proba", Path(__file__).with_name("proba.py"))
        mod = importlib.util.module_from_spec(spec)
        sys.modules["jarvo_hq_proba"] = mod
        spec.loader.exec_module(mod)
    return mod


proba = _proba()                       # rozmowa próbna: wątek `wp_…` (proba.py)
HOME = _sciezki().korzen_danych()      # jak hq_core.HOME: korzeń danych Hermesa
JARVO_DIR = Path(os.environ.get("JARVO_DATA_DIR", str(HOME / "jarvo")))
SCIEZKA = JARVO_DIR / "state" / "rozmowy.db"
HQ_SESJE = JARVO_DIR / "state" / "hq-sessions.json"      # stare rozmowy Bazy: {agent: id sesji}
PROFILE = HOME / "profiles"

KOSZ_DNI = 30              # wątek w koszu tyle dni, potem usunięty na stałe (sesje i karty zostają jako nagrobki)
PAYLOAD_DNI = 90           # treść wysłana agentowi (payload) zerowana tyle dni po końcu przebiegu
PODGLAD_MAX = 140
TYTUL_MAX = 120
TYTUL_AUTO = 60
OSTATNI_MAX = 2
KOPIE_MIGRACJI = 2
PULA_ODCZYTU = 4          # wolne połączenia odczytu innych wątków (otwarcie z PRAGMA to kilka zapytań na każdy odczyt)
_MODEL = "model:"         # klucz `meta` modelu członka z `/model` w panelu: model:<wątek>:<agent>

STANY_AKTYWNE = ("kolejka", "wysylanie", "przyjety", "pracuje", "czeka_na_ture", "czeka_na_zgode", "zatrzymywanie",
                 "dopisany")
# Warunek wpisany w SQL wprost, w kolejności z WHERE indeksu `przebiegi_aktywne`: SQLite bierze częściowy indeks tylko
# przy warunku identycznym z jego WHERE, a przy parametrach `?` czyta całą historię przebiegów (13.12: 2521 przebiegów,
# 4,5 ms zamiast 0,09 ms na zapytanie, które obserwator i kontrola zadają kilka razy na sekundę).
SQL_AKTYWNE = "stan IN (" + ",".join(f"'{s}'" for s in STANY_AKTYWNE) + ")"
# Po Stop, przerwaniu albo zgubieniu tury dopisek do niej i anulowana wiadomość nie odbierają jej „Ponów”; dla
# pozostałych błędów każda późniejsza praca agenta w wątku tak.
SQL_OSTATNIA_TURA = (
    "NOT EXISTS (SELECT 1 FROM przebiegi n WHERE n.watek_id = p.watek_id AND n.agent = p.agent AND n.rola = 'rozmowa' "
    "AND n.utworzony_at > p.utworzony_at AND ((n.stan NOT IN ('wlaczony', 'anulowane') AND n.dopisany_do IS NOT p.id) "
    "OR NOT (p.stan = 'zatrzymane' OR (p.stan IN ('przerwane', 'zgubione') AND COALESCE(CASE WHEN json_valid(p.blad) "
    "THEN json_extract(p.blad, '$.kod') END, '') IN ('', 'przerwana_restartem')))))")
STANY_KONCOWE = ("gotowe", "blad", "zatrzymane", "przerwane", "zgubione", "anulowane", "wlaczony")
# stany, które zajmują miejsce w limicie przebiegów (lokalnym i bramy): od wysłania do zatrzymywania
STANY_W_LIMICIE = ("wysylanie", "przyjety", "pracuje", "czeka_na_ture", "czeka_na_zgode", "zatrzymywanie")

# ----------------------------------------------------------------------------------------------- schemat

MIGRACJA_1 = """
CREATE TABLE watki (
  id              TEXT PRIMARY KEY,
  tytul           TEXT NOT NULL DEFAULT '',
  tytul_zrodlo    TEXT NOT NULL DEFAULT 'auto' CHECK (tytul_zrodlo IN ('auto','wlasciciel','import')),
  tytul_szukaj    TEXT NOT NULL DEFAULT '',
  rodzaj          TEXT NOT NULL DEFAULT 'zwykly' CHECK (rodzaj IN ('zwykly','import','decyzje','kontynuacja','test')),
  przypiety       INTEGER NOT NULL DEFAULT 0,
  archiwum        INTEGER NOT NULL DEFAULT 0,
  usuniety_at     REAL,
  koordynator     TEXT NOT NULL DEFAULT 'jarvo',
  kanal           TEXT,
  utworzony_at    REAL NOT NULL,
  aktywnosc_at    REAL NOT NULL,
  przeczytane_at  REAL NOT NULL DEFAULT 0,
  nieprzeczytane  INTEGER NOT NULL DEFAULT 0,
  status          TEXT NOT NULL DEFAULT 'cisza' CHECK (status IN ('cisza','pracuje','czeka','blad')),
  podglad         TEXT NOT NULL DEFAULT '',
  ostatni_agenci  TEXT NOT NULL DEFAULT '[]'
);
CREATE INDEX watki_lista ON watki (usuniety_at, archiwum, przypiety DESC, aktywnosc_at DESC);

CREATE TABLE czlonkowie (
  watek_id    TEXT NOT NULL REFERENCES watki(id) ON DELETE CASCADE,
  agent       TEXT NOT NULL,
  rola        TEXT NOT NULL DEFAULT 'rozmowa' CHECK (rola IN ('rozmowa','nadzor')),
  sesja_id    TEXT,
  sesja_tip   TEXT,
  widzial_at  REAL NOT NULL DEFAULT 0,
  odczyt_id   INTEGER NOT NULL DEFAULT 0,
  tury        INTEGER NOT NULL DEFAULT 0,
  dodany_at   REAL NOT NULL,
  PRIMARY KEY (watek_id, agent, rola)
);

CREATE TABLE sesje (
  agent       TEXT NOT NULL,
  sesja_id    TEXT NOT NULL,
  watek_id    TEXT REFERENCES watki(id) ON DELETE SET NULL,
  rola        TEXT NOT NULL DEFAULT 'rozmowa',
  rodzic_id   TEXT,
  powod       TEXT NOT NULL DEFAULT 'start' CHECK (powod IN ('start','kompresja','import','przejecie','rotacja')),
  przypieta   INTEGER NOT NULL DEFAULT 0,
  dodana_at   REAL NOT NULL,
  PRIMARY KEY (agent, sesja_id)
);
CREATE INDEX sesje_watek ON sesje (watek_id);

CREATE TABLE wpisy (
  id            TEXT PRIMARY KEY,
  watek_id      TEXT NOT NULL REFERENCES watki(id) ON DELETE CASCADE,
  seq           INTEGER NOT NULL,
  rodzaj        TEXT NOT NULL CHECK (rodzaj IN ('wlasciciel','system')),
  tekst         TEXT NOT NULL DEFAULT '',
  tresc         TEXT NOT NULL DEFAULT '',
  szukaj        TEXT NOT NULL DEFAULT '',
  adresaci      TEXT NOT NULL DEFAULT '[]',
  tryb          TEXT NOT NULL DEFAULT 'jarvo' CHECK (tryb IN ('jarvo','bezposrednio')),
  zalaczniki    TEXT NOT NULL DEFAULT '[]',
  obrazy        TEXT NOT NULL DEFAULT '[]',
  dane          TEXT NOT NULL DEFAULT '{}',
  klucz         TEXT,
  utworzony_at  REAL NOT NULL,
  UNIQUE (watek_id, seq),
  UNIQUE (watek_id, klucz)
);
CREATE INDEX wpisy_czas ON wpisy (watek_id, utworzony_at);

CREATE TABLE przebiegi (
  id                     TEXT PRIMARY KEY,
  watek_id               TEXT NOT NULL REFERENCES watki(id) ON DELETE CASCADE,
  wpis_id                TEXT REFERENCES wpisy(id) ON DELETE SET NULL,
  agent                  TEXT NOT NULL,
  rola                   TEXT NOT NULL DEFAULT 'rozmowa',
  zrodlo                 TEXT NOT NULL DEFAULT 'wlasciciel'
                           CHECK (zrodlo IN ('wlasciciel','przekaz','nadzor','decyzja','system')),
  lancuch_id             TEXT NOT NULL,
  lancuch_zrodlo         TEXT NOT NULL DEFAULT 'wpis' CHECK (lancuch_zrodlo IN ('wpis','budzenie','obca')),
  hop                    INTEGER NOT NULL DEFAULT 0,
  przekaz_z              TEXT REFERENCES przebiegi(id),
  nadzorowany            INTEGER NOT NULL DEFAULT 0,
  nadzor_stan            TEXT CHECK (nadzor_stan IN ('czeka','sprawdza','ok','uwagi','przekazano','pytanie','w_rozmowie',
                           'pominiety','blad')),
  nadzor_przez           TEXT REFERENCES przebiegi(id),
  nadzor_zgoda           TEXT CHECK (nadzor_zgoda IN ('czeka','sprawdza','ok','uwaga','pominiety')),
  nadzor_zgoda_przez     TEXT REFERENCES przebiegi(id),
  nadzor_dla             TEXT,
  sesja_id               TEXT,
  run_id                 TEXT,
  stan                   TEXT NOT NULL CHECK (stan IN ('kolejka','wysylanie','przyjety','pracuje','czeka_na_ture',
                           'czeka_na_zgode','zatrzymywanie','dopisany','gotowe','blad','zatrzymane','przerwane','zgubione',
                           'anulowane','wlaczony')),
  powod                  TEXT NOT NULL DEFAULT '',
  odlaczony              INTEGER NOT NULL DEFAULT 0,
  stop_lokalny           INTEGER NOT NULL DEFAULT 0,
  dopisany_do            TEXT REFERENCES przebiegi(id),
  user_msg_id            INTEGER,
  cialo_sha              TEXT,
  kroki                  TEXT,
  proby                  INTEGER NOT NULL DEFAULT 0,
  nastepna_proba_at      REAL,
  utworzony_at           REAL NOT NULL,
  wyslany_at             REAL, przyjety_at REAL, zakonczony_at REAL,
  ostatnie_zdarzenie_at  REAL,
  ostatnie_zdarzenie     TEXT,
  zgoda                  TEXT,
  blad                   TEXT,
  uzycie                 TEXT,
  payload                TEXT,
  payload_sha            TEXT,
  autor                  TEXT,
  idem                   TEXT NOT NULL UNIQUE,
  ponowienie_z           TEXT REFERENCES przebiegi(id)
);
CREATE INDEX przebiegi_aktywne ON przebiegi (stan)
  WHERE stan IN ('kolejka','wysylanie','przyjety','pracuje','czeka_na_ture','czeka_na_zgode','zatrzymywanie','dopisany');
CREATE INDEX przebiegi_watek ON przebiegi (watek_id, utworzony_at);
CREATE INDEX przebiegi_sha ON przebiegi (payload_sha);
CREATE INDEX przebiegi_lancuch ON przebiegi (lancuch_id);

CREATE TABLE karty (
  task_id        TEXT PRIMARY KEY,
  watek_id       TEXT REFERENCES watki(id) ON DELETE SET NULL,
  agent_zrodlo   TEXT NOT NULL,
  rodzic_task_id TEXT,
  utworzona_at   REAL NOT NULL,
  ostatni_stan   TEXT,
  zmieniona_at   REAL
);
CREATE INDEX karty_watek ON karty (watek_id, utworzona_at);

CREATE TABLE meta (klucz TEXT PRIMARY KEY, wartosc TEXT NOT NULL);

CREATE TABLE migracje (wersja INTEGER PRIMARY KEY, at REAL NOT NULL);
"""

# Migracja 2 (centrum, krok 1b): rozmówcy. Wątek rozmówcy to zwykły wątek z `rozmowca = <klucz>` (unikalny; CHECK
# na `rodzaj` zostaje bez zmian, bo SQLite nie zmienia CHECK bez przebudowy tabeli). `zaplecze` wątku i przebiegu:
# hermes albo omp. `lustro_at` i `lustro`: historyczne kolumny schematu, zostają dla istniejących baz.
MIGRACJA_2 = """
ALTER TABLE watki ADD COLUMN rozmowca TEXT;
ALTER TABLE watki ADD COLUMN zaplecze TEXT NOT NULL DEFAULT 'hermes' CHECK (zaplecze IN ('hermes','omp'));
CREATE UNIQUE INDEX watki_rozmowca ON watki (rozmowca) WHERE rozmowca IS NOT NULL;
ALTER TABLE przebiegi ADD COLUMN zaplecze TEXT NOT NULL DEFAULT 'hermes' CHECK (zaplecze IN ('hermes','omp'));
ALTER TABLE przebiegi ADD COLUMN lustro_at REAL;
ALTER TABLE przebiegi ADD COLUMN lustro TEXT;
CREATE TABLE rozmowcy (
  klucz          TEXT PRIMARY KEY,
  zrodlo         TEXT NOT NULL CHECK (zrodlo IN ('flota','nakladka','sesje')),
  nazwa          TEXT NOT NULL,
  nazwa_en       TEXT NOT NULL DEFAULT '',
  zaplecze       TEXT NOT NULL CHECK (zaplecze IN ('hermes','omp')),
  cel            TEXT NOT NULL,
  czat           TEXT,
  watek_tg       TEXT,
  stan           TEXT NOT NULL DEFAULT 'wolny',
  stan_od        REAL,
  lustro         INTEGER NOT NULL DEFAULT 1,
  kolejnosc      INTEGER NOT NULL DEFAULT 0,
  kolejnosc_wlasna INTEGER,
  watek_id       TEXT REFERENCES watki(id) ON DELETE SET NULL,
  usuniety_at    REAL
);
"""

# Migracja 3: zwykła rozmowa (docs/HQ.md „Zwykła rozmowa”): wiadomość bez wzmianki idzie do modelu właściciela bez
# roli koordynatora (przebiegi.py: `payload.czat`, instrukcja CZAT w ciele `/v1/runs`).
MIGRACJA_3 = """
ALTER TABLE watki ADD COLUMN czat INTEGER NOT NULL DEFAULT 0;
"""

MIGRACJE: tuple[str, ...] = (MIGRACJA_1, MIGRACJA_2, MIGRACJA_3)   # migracja n = MIGRACJE[n - 1]; nowe tylko na końcu

# kolumny JSON i logiczne każdej tabeli (dekodowane przy odczycie, kodowane przy zapisie)
JSON_POLA = {
    "watki": {"ostatni_agenci": []},
    "wpisy": {"adresaci": [], "zalaczniki": [], "obrazy": [], "dane": {}},
    "przebiegi": {"payload": None, "autor": None, "zgoda": None, "blad": None, "uzycie": None, "kroki": None,
                  "nadzor_dla": None},
}
BOOL_POLA = {
    "watki": ("przypiety", "archiwum", "czat"),
    "przebiegi": ("nadzorowany", "odlaczony", "stop_lokalny"),
    "sesje": ("przypieta",),
    "rozmowcy": ("lustro",),
}
POLA_PRZEBIEGU = frozenset({
    "watek_id", "wpis_id", "agent", "rola", "zrodlo", "lancuch_id", "lancuch_zrodlo", "hop", "przekaz_z",
    "nadzorowany", "nadzor_stan", "nadzor_przez", "nadzor_zgoda", "nadzor_zgoda_przez", "nadzor_dla", "sesja_id",
    "run_id", "stan", "powod", "odlaczony", "stop_lokalny", "dopisany_do", "user_msg_id", "cialo_sha", "kroki",
    "proby", "nastepna_proba_at", "wyslany_at", "przyjety_at", "zakonczony_at", "ostatnie_zdarzenie_at",
    "ostatnie_zdarzenie", "zgoda", "blad", "uzycie", "payload", "payload_sha", "autor", "ponowienie_z", "zaplecze",
    "lustro_at", "lustro",
})
POLA_WATKU_ZMIANA = frozenset({"tytul", "tytul_zrodlo", "przypiety", "archiwum", "status", "podglad", "kanal"})
PROFIL_RE = re.compile(r"^[a-z0-9-]+$")


# ----------------------------------------------------------------------------------------------- pomocnicze

def zloz(s: str) -> str:
    """Tekst do wyszukiwania: NFKD bez znaków łączących, ł→l, małe litery (jak wzmianki.zloz)."""
    s = unicodedata.normalize("NFKD", str(s or ""))
    s = "".join(c for c in s if not unicodedata.category(c).startswith("M"))
    return s.replace("ł", "l").replace("Ł", "L").lower()


def nowe_id(prefiks: str, teraz: float) -> str:
    """`w_<13 hex ms><8 hex losowo>` (tak samo e_, p_, k_): rośnie z czasem, nie da się zgadnąć."""
    return f"{prefiks}_{int(teraz * 1000):013x}{secrets.token_hex(4)}"


def tytul_z_tresci(tresc: str, *, obrazy: int = 0, at: float | None = None, maks: int = TYTUL_AUTO) -> str:
    """Tytuł z pierwszej wiadomości: białe znaki złożone, cięcie na granicy słowa do `maks` znaków z „…”.
    Sam obraz bez tekstu: „Obraz z <data>”."""
    tekst = " ".join(str(tresc or "").split())
    if not tekst:
        if obrazy:
            return "Obraz z " + time.strftime("%Y-%m-%d", time.localtime(at or time.time()))
        return ""
    if len(tekst) <= maks:
        return tekst
    ciecie = tekst[:maks - 1]
    if " " in ciecie and not tekst[maks - 1].isspace():
        ciecie = ciecie.rsplit(" ", 1)[0]
    return ciecie.rstrip(" ,.;:-") + "…"


def podglad_z(tekst: str, maks: int = PODGLAD_MAX) -> str:
    tekst = " ".join(str(tekst or "").split())
    return tekst if len(tekst) <= maks else tekst[:maks - 1].rstrip() + "…"


def _json(v: Any) -> str | None:
    return None if v is None else json.dumps(v, ensure_ascii=False, separators=(",", ":"))


def _z_json(raw: Any, domyslna: Any) -> Any:
    if raw is None:
        return domyslna if domyslna is None else type(domyslna)()
    if raw == "[]":
        return []
    if raw == "{}":
        return {}
    try:
        return json.loads(raw)
    except (TypeError, ValueError):
        return domyslna if domyslna is None else type(domyslna)()


def _wiersz(tabela: str, row: sqlite3.Row | None) -> dict | None:
    if row is None:
        return None
    d = dict(row)
    for pole, domyslna in JSON_POLA.get(tabela, {}).items():
        if pole in d:
            d[pole] = _z_json(d[pole], domyslna)
    for pole in BOOL_POLA.get(tabela, ()):
        if pole in d and d[pole] is not None:
            d[pole] = bool(d[pole])
    return d


def _do_bazy(tabela: str, pola: Mapping[str, Any]) -> dict:
    out = {}
    for k, v in pola.items():
        if k in JSON_POLA.get(tabela, {}) and not (v is None or isinstance(v, str)):
            v = _json(v)
        elif isinstance(v, bool):
            v = int(v)
        out[k] = v
    return out


def _like(q: str) -> str:
    return "%" + zloz(q).replace("\\", "\\\\").replace("%", "\\%").replace("_", "\\_") + "%"


# ----------------------------------------------------------------------------------------------- magazyn

def _przenosne():
    """przenosne.py wtyczki (załadowany przez plugin_api jako jarvo_hq_przenosne albo z pliku obok)."""
    mod = sys.modules.get("jarvo_hq_przenosne")
    if mod is None:
        spec = importlib.util.spec_from_file_location("jarvo_hq_przenosne", Path(__file__).with_name("przenosne.py"))
        mod = importlib.util.module_from_spec(spec)
        sys.modules["jarvo_hq_przenosne"] = mod
        spec.loader.exec_module(mod)
    return mod


def _tryb_0600(sciezka: Path) -> None:
    """Plik tylko dla właściciela: chmod 0600, na Windows ACL (przenosne.tryb_pliku)."""
    _przenosne().tryb_pliku(sciezka, 0o600)


def _plik_0600(sciezka: Path) -> None:
    """Pusty plik z trybem 0600, zanim sqlite go otworzy (bez okna z trybem z umask); istniejący zostaje."""
    try:
        os.close(os.open(sciezka, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600))
    except FileExistsError:
        return
    except OSError:
        pass
    try:
        _tryb_0600(sciezka)
    except OSError:
        pass


class Rozmowy:
    """Repozytorium rozmowy.db. Tworzy je wątek silnika (jedno połączenie piszące, chronione blokadą); metody
    odczytu wołane z innego wątku biorą połączenie tylko do odczytu z małej puli (WAL: nie czekają na zapis;
    połączenie wraca bez otwartej transakcji, więc nie trzyma starej migawki)."""

    def __init__(self, sciezka: Path | str = SCIEZKA, zegar: Callable[[], float] = time.time):
        self.sciezka = Path(sciezka)
        self.zegar = zegar
        self._blokada = threading.RLock()
        self._watek = threading.get_ident()
        self._pisze: int | None = None
        self.sciezka.parent.mkdir(parents=True, exist_ok=True)
        _plik_0600(self.sciezka)            # treści właściciela: plik od początku 0600 (sqlite nie zmienia trybu)
        self._conn = self._polacz()
        self._zapisy = 0
        self._wolne: list[sqlite3.Connection] = []          # pula połączeń odczytu innych wątków (trasy, pętle tła)
        self._wolne_blokada = threading.Lock()
        self._wersja_pol: tuple[tuple[int, int], sqlite3.Connection] | None = None
        self._wersja_blokada = threading.Lock()
        self._pamiec_osi: dict[str, tuple[tuple, tuple, list[dict]]] = {}
        self._pamiec_osi_blokada = threading.Lock()
        self._pamiec_wpisow: dict[tuple[str, int], tuple[tuple, tuple, list[dict]]] = {}
        self._pamiec_wpisow_blokada = threading.Lock()

    # ---- połączenia
    def _polacz(self, tylko_odczyt: bool = False) -> sqlite3.Connection:
        conn = sqlite3.connect(str(self.sciezka), timeout=5, isolation_level=None, check_same_thread=False)
        conn.row_factory = sqlite3.Row
        conn.execute("PRAGMA busy_timeout = 5000")
        conn.execute("PRAGMA foreign_keys = ON")
        if tylko_odczyt:
            conn.execute("PRAGMA query_only = 1")
        else:
            conn.execute("PRAGMA journal_mode = WAL")
            conn.execute("PRAGMA synchronous = NORMAL")
        return conn

    def zamknij(self) -> None:
        with self._wolne_blokada:
            wolne, self._wolne = self._wolne, []
        for c in wolne:
            c.close()
        with self._wersja_blokada:
            pol, self._wersja_pol = self._wersja_pol, None
        if pol is not None:
            pol[1].close()
        with self._blokada:
            self._conn.close()

    @contextmanager
    def zapis_wysylki(self) -> Iterator[None]:
        """Wpis i zlecenia wszystkich adresatów. Tylko synchronicznie na pętli silnika, bez await."""
        if threading.get_ident() != self._watek or self._w_transakcji():
            raise RuntimeError("Wysyłka wymaga osobnej transakcji na wątku silnika")
        with self._tx():
            yield

    @contextmanager
    def _tx(self) -> Iterator[sqlite3.Connection]:
        """Zapisy wewnątrz wysyłki dołączają do jej transakcji. Wyjątek wycofuje całą wysyłkę."""
        with self._blokada:
            c = self._conn
            if self._w_transakcji():
                yield c
                return
            c.execute("BEGIN IMMEDIATE")
            self._pisze = threading.get_ident()
            try:
                yield c
                c.execute("COMMIT")
                self._zapisy += 1
            except BaseException:
                if c.in_transaction:
                    c.execute("ROLLBACK")
                raise
            finally:
                self._pisze = None

    @contextmanager
    def _odczyt(self) -> Iterator[sqlite3.Connection]:
        if threading.get_ident() == self._watek or self._w_transakcji():
            with self._blokada:
                yield self._conn
            return
        with self._wolne_blokada:
            conn = self._wolne.pop() if self._wolne else None
        if conn is None:
            conn = self._polacz(tylko_odczyt=True)
        ok = False
        try:
            yield conn
            ok = True
        finally:
            oddaj = ok and not conn.in_transaction
            if oddaj:
                with self._wolne_blokada:
                    oddaj = len(self._wolne) < PULA_ODCZYTU
                    if oddaj:
                        self._wolne.append(conn)
            if not oddaj:
                conn.close()

    # ---- migracje
    def _w_transakcji(self) -> bool:
        """Czy bieżący wątek ma otwartą, niezatwierdzoną transakcję na połączeniu piszącym."""
        return self._pisze == threading.get_ident()

    def wersja_danych(self) -> tuple[int, int, int, int, int] | None:
        """Znak zmiany zawartości bazy: i-węzeł pliku, `PRAGMA data_version` na stałym połączeniu tylko do odczytu
        (wykrywa zapisy tego obiektu, drugiego połączenia i innych procesów) oraz licznik zapisów."""
        try:
            st = os.stat(self.sciezka)
            ident = (st.st_dev, st.st_ino)
        except OSError:
            return None
        with self._wersja_blokada:
            pol = self._wersja_pol
            try:
                if pol is None or pol[0] != ident:
                    if pol is not None:
                        pol[1].close()
                    pol = (ident, self._polacz(tylko_odczyt=True))
                    self._wersja_pol = pol
                dv = int(pol[1].execute("PRAGMA data_version").fetchone()[0])
                return (*ident, id(pol[1]), dv, self._zapisy)
            except sqlite3.Error:
                if self._wersja_pol is not None:
                    try:
                        self._wersja_pol[1].close()
                    except sqlite3.Error:
                        pass
                    self._wersja_pol = None
                return None

    def wersja(self) -> int:
        with self._odczyt() as c:
            return int(c.execute("PRAGMA user_version").fetchone()[0])

    def migruj(self) -> int:
        """Numerowane migracje, każda w jednej transakcji; przed zmianą istniejącej bazy kopia `.bak-v<stara>`."""
        with self._blokada:
            c = self._conn
            stara = int(c.execute("PRAGMA user_version").fetchone()[0])
            if stara > len(MIGRACJE):
                raise RuntimeError(f"rozmowy.db ma wersję {stara}, nowszą niż ten kod ({len(MIGRACJE)})")
            # usuwanie próby przerwane razem z panelem: próba nie ma kosza, wraca na listę i można ją usunąć jeszcze raz
            if stara > 0 and c.execute("UPDATE watki SET usuniety_at = NULL WHERE usuniety_at IS NOT NULL AND "
                                       "substr(id, 1, 3) = 'wp_'").rowcount:
                self._zapisy += 1
            if stara == len(MIGRACJE):
                return stara
            if stara > 0:
                self._kopia(stara)
            for nr in range(stara + 1, len(MIGRACJE) + 1):
                teraz = self.zegar()
                skrypt = (f"BEGIN IMMEDIATE;\n{MIGRACJE[nr - 1]}\n"
                          f"INSERT INTO migracje (wersja, at) VALUES ({nr}, {teraz!r});\n"
                          f"INSERT OR IGNORE INTO meta (klucz, wartosc) VALUES ('utworzono', '{teraz!r}');\n"
                          f"PRAGMA user_version = {nr};\nCOMMIT;")
                try:
                    c.executescript(skrypt)
                except BaseException:
                    if c.in_transaction:
                        c.execute("ROLLBACK")
                    raise
                self._zapisy += 1
            return len(MIGRACJE)

    def _kopia(self, wersja: int) -> Path:
        cel = self.sciezka.with_name(f"{self.sciezka.name}.bak-v{wersja}")
        cel.unlink(missing_ok=True)
        _plik_0600(cel)
        dst = sqlite3.connect(str(cel))
        try:
            self._conn.backup(dst)
        finally:
            dst.close()
        try:
            _tryb_0600(cel)
        except OSError:
            pass
        kopie = sorted(self.sciezka.parent.glob(self.sciezka.name + ".bak-v*"),
                       key=lambda p: int(p.name.rsplit("-v", 1)[-1]) if p.name.rsplit("-v", 1)[-1].isdigit() else -1)
        for stara in kopie[:-KOPIE_MIGRACJI]:
            stara.unlink(missing_ok=True)
        return cel

    # ------------------------------------------------------------------------------------------- wątki
    _WATEK_SQL = ("SELECT w.*, (SELECT json_group_array(agent) FROM (SELECT agent FROM czlonkowie c "
                  "WHERE c.watek_id = w.id AND c.rola = 'rozmowa' ORDER BY c.dodany_at, c.agent)) AS czlonkowie_json "
                  "FROM watki w")

    def _watek_z(self, row: sqlite3.Row | None) -> dict | None:
        d = _wiersz("watki", row)
        if d is None:
            return None
        d["czlonkowie"] = _z_json(d.pop("czlonkowie_json", None), [])
        d.pop("tytul_szukaj", None)
        if proba.watek(d["id"]):
            d["proba"] = True
        return d

    def utworz_watek(self, *, tytul: str = "", rodzaj: str = "zwykly", koordynator: str = "jarvo",
                     kanal: str | None = None, tytul_zrodlo: str | None = None, at: float | None = None,
                     czat: bool = False, probna: bool = False) -> dict:
        teraz = self.zegar() if at is None else at
        tytul = str(tytul or "")[:TYTUL_MAX]
        wid = nowe_id(proba.PREFIKS if probna else "w", teraz)
        zrodlo = tytul_zrodlo or ("import" if rodzaj == "import" else "auto")
        with self._tx() as c:
            c.execute("INSERT INTO watki (id, tytul, tytul_zrodlo, tytul_szukaj, rodzaj, koordynator, kanal, "
                      "utworzony_at, aktywnosc_at, przeczytane_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                      (wid, tytul, zrodlo, zloz(tytul), rodzaj, koordynator, kanal, teraz, teraz, teraz))
            if czat:                        # kolumna z migracji 3 (zwykła rozmowa)
                c.execute("UPDATE watki SET czat = 1 WHERE id = ?", (wid,))
        return self.watek(wid)

    def watek(self, wid: str) -> dict | None:
        with self._odczyt() as c:
            w = self._watek_z(c.execute(self._WATEK_SQL + " WHERE w.id = ?", (wid,)).fetchone())
            if w and w.get("proba") and (w["usuniety_at"] is not None or self.meta(proba.META + wid)):
                w["usuwanie"] = True
            return w

    def lista(self, *, filtr: str = "rozmowy", q: str = "", limit: int = 50,
              przed: tuple | None = None) -> tuple[list[dict], tuple | None]:
        """Strona listy wątków (najnowsza aktywność najpierw; w „rozmowy” przypięte na górze). Filtry: rozmowy,
        przypiete, archiwum, kosz; wątki `test` (próba agenta) nigdy na liście. Kursor `przed`/`dalej` =
        (aktywnosc_at, id, przypiety); trasa podaje go klientowi jako nieprzezroczysty tekst (`kursor_tekst`)."""
        limit = max(1, min(int(limit or 50), 50))
        warunki, arg = [], []
        if filtr == "kosz":
            warunki.append("w.usuniety_at IS NOT NULL AND substr(w.id, 1, 3) != 'wp_'")
        else:
            warunki.append("w.usuniety_at IS NULL AND w.rodzaj != 'test'")
            if filtr == "archiwum":
                warunki.append("w.archiwum = 1")
            elif filtr == "przypiete":
                warunki.append("w.przypiety = 1 AND w.archiwum = 0 AND w.rozmowca IS NULL")
            else:                                  # wątki rozmówców mają swoją sekcję (GET /rozmowcy)
                warunki.append("w.archiwum = 0 AND w.rozmowca IS NULL")
        if q.strip():
            warunki.append("(w.tytul_szukaj LIKE ? ESCAPE '\\' OR EXISTS (SELECT 1 FROM wpisy e WHERE e.watek_id = w.id "
                           "AND e.rodzaj = 'wlasciciel' AND e.szukaj LIKE ? ESCAPE '\\'))")
            arg += [_like(q), _like(q)]
        z_przypietymi = filtr == "rozmowy"
        if przed:
            ts, id_, strefa = _kursor(przed)
            if z_przypietymi:
                warunki.append("(w.przypiety < ? OR (w.przypiety = ? AND (w.aktywnosc_at < ? OR "
                               "(w.aktywnosc_at = ? AND w.id < ?))))")
                arg += [strefa, strefa, ts, ts, id_]
            else:
                warunki.append("(w.aktywnosc_at < ? OR (w.aktywnosc_at = ? AND w.id < ?))")
                arg += [ts, ts, id_]
        porzadek = ("w.przypiety DESC, " if z_przypietymi else "") + "w.aktywnosc_at DESC, w.id DESC"
        sql = f"{self._WATEK_SQL} WHERE {' AND '.join(warunki)} ORDER BY {porzadek} LIMIT ?"
        with self._odczyt() as c:
            rows = c.execute(sql, (*arg, limit + 1)).fetchall()
        watki = [self._watek_z(r) for r in rows[:limit]]
        dalej = None
        if len(rows) > limit:
            ost = watki[-1]
            dalej = (ost["aktywnosc_at"], ost["id"], int(bool(z_przypietymi and ost["przypiety"])))
        return watki, dalej

    def zmien(self, wid: str, **pola) -> dict:
        nieznane = set(pola) - POLA_WATKU_ZMIANA
        if nieznane:
            raise ValueError(f"nieznane pola wątku: {sorted(nieznane)}")
        if "tytul" in pola:
            tytul = " ".join(str(pola["tytul"] or "").split())[:TYTUL_MAX]
            pola["tytul"] = tytul
            pola["tytul_szukaj"] = zloz(tytul)
            pola.setdefault("tytul_zrodlo", "wlasciciel")
        if "podglad" in pola:
            pola["podglad"] = podglad_z(pola["podglad"])
        if pola:
            dane = _do_bazy("watki", pola)
            with self._tx() as c:
                c.execute(f"UPDATE watki SET {', '.join(f'{k} = ?' for k in dane)} WHERE id = ?", (*dane.values(), wid))
        return self.watek(wid)

    def usun(self, wid: str, *, trwale: bool = False) -> list[dict]:
        """Do kosza (`usuniety_at`) albo na stałe. Sesje Hermesa nigdy nie są usuwane: rodowód w `sesje` i karty
        zostają z `watek_id = NULL` (nagrobek). Zwraca sesje wątku (silnik odpina przypięte po trwałym usunięciu)."""
        with self._tx() as c:
            sesje = [_wiersz("sesje", r) for r in c.execute("SELECT * FROM sesje WHERE watek_id = ?", (wid,))]
            if trwale and proba.watek(wid):        # próba nie zostawia nagrobków (jej sesje skasował proba.usun)
                c.execute("DELETE FROM sesje WHERE watek_id = ?", (wid,))
                c.execute("DELETE FROM karty WHERE watek_id = ?", (wid,))
                c.execute("DELETE FROM meta WHERE instr(klucz, ?)", (wid,))
            if trwale:
                c.execute("DELETE FROM watki WHERE id = ?", (wid,))
                c.execute("DELETE FROM meta WHERE substr(klucz, 1, ?) = ?", (len(_MODEL + wid) + 1, f"{_MODEL}{wid}:"))
            else:
                c.execute("UPDATE watki SET usuniety_at = ? WHERE id = ? AND usuniety_at IS NULL", (self.zegar(), wid))
        return sesje

    def sesje_proby(self, wid: str) -> set[tuple[str, str]]:
        """Sesje panelu mają stałe id, więc są tu także przy przerwaniu przed zapisem sesji."""
        with self._odczyt() as c:
            sesje = {(r[0], r[1]) for r in c.execute(
                "SELECT agent, sesja_id FROM sesje WHERE watek_id = ? AND powod NOT IN ('import', 'przejecie') "
                "UNION SELECT agent, sesja_id FROM przebiegi WHERE watek_id = ? AND sesja_id LIKE 'jarvo\\_wp\\_%' ESCAPE '\\'",
                (wid, wid))}
            sesje |= {(r["agent"], f"jarvo_{wid}_{'nadzor' if r['rola'] == 'nadzor' else r['agent']}")
                      for r in c.execute("SELECT agent, rola FROM czlonkowie WHERE watek_id = ?", (wid,))}
        return sesje

    def usun_pliki_proby(self, wid: str, inbox: Path, od: float) -> None:
        """Między odczytem współużytkowników i usunięciem nie może pojawić się odsyłacz z innej rozmowy.
        Nigdy nie korzystaj z wykazu sprzed awarii: w międzyczasie plik mógł trafić do innego wątku."""
        if not proba.watek(wid):
            raise ValueError('to nie jest rozmowa próbna')
        with self._tx() as c:
            pliki: dict[str, bool] = {}
            for r in c.execute("SELECT zalaczniki, obrazy FROM wpisy WHERE watek_id = ?", (wid,)).fetchall():
                for kolumna, obraz in (("zalaczniki", False), ("obrazy", True)):
                    pliki.update((p["path"], obraz) for p in _z_json(r[kolumna], []) if isinstance(p, dict) and p.get("path"))
            for sciezka in list(pliki):
                w_json = _json(sciezka)[1:-1]
                if c.execute("SELECT 1 FROM wpisy WHERE watek_id != ? AND (instr(zalaczniki, ?) OR instr(obrazy, ?) "
                             "OR instr(tekst, ?)) LIMIT 1", (wid, w_json, w_json, sciezka)).fetchone():
                    del pliki[sciezka]
            proba.usun_pliki(inbox, pliki, od)

    def przywroc(self, wid: str) -> dict | None:
        with self._tx() as c:
            c.execute("UPDATE watki SET usuniety_at = NULL WHERE id = ?", (wid,))
        return self.watek(wid)

    def przeczytane(self, wid: str, do_at: float) -> None:
        with self._tx() as c:
            c.execute("UPDATE watki SET przeczytane_at = max(przeczytane_at, ?), "
                      "nieprzeczytane = CASE WHEN ? >= aktywnosc_at THEN 0 ELSE nieprzeczytane END WHERE id = ?",
                      (do_at, do_at, wid))

    def aktywnosc(self, wid: str, *, at: float, podglad: str | None = None, nieprzeczytane_plus: int = 0,
                  status: str | None = None, agent: str | None = None) -> dict | None:
        """Nowa aktywność w wątku: sortowanie, podgląd, licznik nieprzeczytanych, status; wątek z archiwum wraca na
        listę (archiwum = „nic się tu nie dzieje”). `agent`: ostatnia praca (≤ 2 agentów, najnowszy pierwszy)."""
        with self._tx() as c:
            row = c.execute("SELECT ostatni_agenci FROM watki WHERE id = ?", (wid,)).fetchone()
            if row is None:
                return None
            ostatni = _z_json(row["ostatni_agenci"], [])
            if agent:
                ostatni = [agent] + [a for a in ostatni if a != agent]
            sql = ["aktywnosc_at = max(aktywnosc_at, ?)", "nieprzeczytane = nieprzeczytane + ?", "archiwum = 0",
                   "ostatni_agenci = ?"]
            arg: list[Any] = [at, nieprzeczytane_plus, _json(ostatni[:OSTATNI_MAX])]
            if podglad is not None:
                sql.append("podglad = ?")
                arg.append(podglad_z(podglad))
            if status is not None:
                sql.append("status = ?")
                arg.append(status)
            c.execute(f"UPDATE watki SET {', '.join(sql)} WHERE id = ?", (*arg, wid))
        return self.watek(wid)

    # ------------------------------------------------------------------------------------------- rozmówcy
    def rozmowcy(self, *, z_usunietymi: bool = False) -> list[dict]:
        """Rozmówcy w kolejności (własna z PATCH, inaczej z konfiguracji), bez usuniętych z konfiguracji."""
        sql = "SELECT * FROM rozmowcy" + ("" if z_usunietymi else " WHERE usuniety_at IS NULL")
        with self._odczyt() as c:
            out = [_wiersz("rozmowcy", r) for r in c.execute(sql)]
        return sorted(out, key=lambda r: (r["kolejnosc_wlasna"] if r["kolejnosc_wlasna"] is not None else r["kolejnosc"],
                                          r["klucz"]))

    def rozmowca(self, klucz: str) -> dict | None:
        with self._odczyt() as c:
            return _wiersz("rozmowcy", c.execute("SELECT * FROM rozmowcy WHERE klucz = ?", (klucz,)).fetchone())

    def rozmowca_watku(self, wid: str) -> dict | None:
        with self._odczyt() as c:
            return _wiersz("rozmowcy", c.execute("SELECT r.* FROM rozmowcy r JOIN watki w ON w.rozmowca = r.klucz "
                                                 "WHERE w.id = ?", (wid,)).fetchone())

    def zsynchronizuj_rozmowcow(self, lista: Iterable[Mapping]) -> dict:
        """Rozmówcy z konfiguracji (agenci.rozmowcy) → tabela `rozmowcy` i ich stałe wątki (idempotentnie). Wpis,
        który zniknął z konfiguracji: wątek do Archiwum z linią systemu, historia zostaje; powrót wpisu = powrót
        wątku. Zwraca {"nowe": [klucze], "usuniete": [klucze]}."""
        teraz = self.zegar()
        obecne = {str(r["klucz"]): dict(r) for r in lista}
        nowe, usuniete = [], []
        with self._tx() as c:
            stare = {r["klucz"]: _wiersz("rozmowcy", r) for r in c.execute("SELECT * FROM rozmowcy")}
            for klucz, r in obecne.items():
                zaplecze = "omp" if r.get("zaplecze") == "omp" else "hermes"
                cel = str(r.get("profil") or r.get("wpis") or klucz)
                byl = stare.get(klucz)
                wid = (byl or {}).get("watek_id")
                if wid is None or c.execute("SELECT 1 FROM watki WHERE id = ?", (wid,)).fetchone() is None:
                    row = c.execute("SELECT id FROM watki WHERE rozmowca = ?", (klucz,)).fetchone()
                    if row is not None:
                        wid = row["id"]
                    else:
                        wid = nowe_id("w", teraz)
                        tytul = str(r.get("nazwa") or klucz)[:TYTUL_MAX]
                        c.execute("INSERT INTO watki (id, tytul, tytul_zrodlo, tytul_szukaj, koordynator, utworzony_at, "
                                  "aktywnosc_at, przeczytane_at, rozmowca, zaplecze) VALUES (?, ?, 'import', ?, ?, ?, ?, ?, ?, ?)",
                                  (wid, tytul, zloz(tytul), cel if zaplecze == "hermes" else klucz, teraz, teraz, teraz,
                                   klucz, zaplecze))
                        nowe.append(klucz)
                c.execute("UPDATE watki SET archiwum = 0, usuniety_at = NULL, zaplecze = ?, tytul = ?, tytul_szukaj = ? "
                          "WHERE id = ?", (zaplecze, str(r.get("nazwa") or klucz)[:TYTUL_MAX], zloz(str(r.get("nazwa") or klucz)), wid))
                pola = (str(r.get("zrodlo") or "flota"), str(r.get("nazwa") or klucz), str(r.get("nazwa_en") or ""),
                        zaplecze, cel, r.get("czat") or None, r.get("watek_tg") or None, int(r.get("kolejnosc") or 0), wid)
                if byl is None:
                    c.execute("INSERT INTO rozmowcy (zrodlo, nazwa, nazwa_en, zaplecze, cel, czat, watek_tg, kolejnosc, "
                              "watek_id, klucz, stan_od) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)", (*pola, klucz, teraz))
                else:
                    c.execute("UPDATE rozmowcy SET zrodlo = ?, nazwa = ?, nazwa_en = ?, zaplecze = ?, cel = ?, czat = ?, "
                              "watek_tg = ?, kolejnosc = ?, watek_id = ?, usuniety_at = NULL WHERE klucz = ?", (*pola, klucz))
            for klucz, byl in stare.items():
                if klucz in obecne or byl.get("usuniety_at"):
                    continue
                c.execute("UPDATE rozmowcy SET usuniety_at = ? WHERE klucz = ?", (teraz, klucz))
                if byl.get("watek_id"):
                    c.execute("UPDATE watki SET archiwum = 1 WHERE id = ?", (byl["watek_id"],))
                usuniete.append((klucz, byl.get("watek_id")))
        for klucz, wid in usuniete:
            if wid:
                self.dodaj_wpis(wid, rodzaj="system", tekst="Rozmówca usunięty z konfiguracji",
                                dane={"typ": "rozmowca_usuniety"}, klucz=f"usuniety:{klucz}:{int(teraz)}")
        return {"nowe": nowe, "usuniete": [k for k, _w in usuniete]}

    def zmien_rozmowce(self, klucz: str, *, kolejnosc: int | None = None,
                       stan: str | None = None) -> dict | None:
        sql, arg = [], []
        if kolejnosc is not None:
            sql.append("kolejnosc_wlasna = ?")
            arg.append(int(kolejnosc))
        if stan is not None:
            sql.append("stan_od = CASE WHEN stan = ? THEN stan_od ELSE ? END")
            sql.append("stan = ?")
            arg += [stan, self.zegar(), stan]
        if sql:
            with self._tx() as c:
                c.execute(f"UPDATE rozmowcy SET {', '.join(sql)} WHERE klucz = ?", (*arg, klucz))
        return self.rozmowca(klucz)

    # ------------------------------------------------------------------------------------------- członkowie i sesje
    def czlonek(self, wid: str, agent: str, rola: str = "rozmowa") -> dict | None:
        with self._odczyt() as c:
            return _wiersz("czlonkowie", c.execute("SELECT * FROM czlonkowie WHERE watek_id = ? AND agent = ? AND rola = ?",
                                                   (wid, agent, rola)).fetchone())

    def czlonkowie(self, wid: str, *, rola: str | None = None) -> list[dict]:
        sql, arg = "SELECT * FROM czlonkowie WHERE watek_id = ?", [wid]
        if rola:
            sql += " AND rola = ?"
            arg.append(rola)
        with self._odczyt() as c:
            return [_wiersz("czlonkowie", r) for r in c.execute(sql + " ORDER BY dodany_at, agent", arg)]

    def zapewnij_czlonka(self, wid: str, agent: str, rola: str = "rozmowa") -> dict:
        """Członek wątku (tworzony przy pierwszym zwróceniu się do agenta); rola `nadzor` = osobna sesja nadzoru
        koordynatora. Sesja Hermesa powstaje później (dyspozytor, `ustaw_sesje`)."""
        with self._tx() as c:
            c.execute("INSERT OR IGNORE INTO czlonkowie (watek_id, agent, rola, dodany_at) VALUES (?, ?, ?, ?)",
                      (wid, agent, rola, self.zegar()))
        return self.czlonek(wid, agent, rola)

    def ustaw_sesje(self, wid: str, agent: str, sesja_id: str, *, rola: str = "rozmowa", powod: str = "start",
                    rodzic: str | None = None, przypieta: bool = False) -> dict:
        """Sesja Hermesa członka: pierwsza zostaje w `sesja_id`, każda nowa (kompresja, rotacja nadzoru) staje się
        `sesja_tip`; wpis w rodowodzie `sesje`. Sesja należy najwyżej do jednego wątku (ValueError przy próbie
        przypięcia cudzej)."""
        teraz = self.zegar()
        with self._tx() as c:
            obca = c.execute("SELECT watek_id FROM sesje WHERE agent = ? AND sesja_id = ?", (agent, sesja_id)).fetchone()
            if obca is not None and obca["watek_id"] != wid:
                raise ValueError(f"sesja {agent}/{sesja_id} należy już do innego wątku")
            c.execute("INSERT OR IGNORE INTO czlonkowie (watek_id, agent, rola, dodany_at) VALUES (?, ?, ?, ?)",
                      (wid, agent, rola, teraz))
            c.execute("INSERT OR IGNORE INTO sesje (agent, sesja_id, watek_id, rola, rodzic_id, powod, przypieta, dodana_at) "
                      "VALUES (?, ?, ?, ?, ?, ?, ?, ?)", (agent, sesja_id, wid, rola, rodzic, powod, int(przypieta), teraz))
            c.execute("UPDATE czlonkowie SET sesja_id = COALESCE(sesja_id, ?), sesja_tip = ?, "
                      "tury = CASE WHEN ? = 'rotacja' THEN 0 ELSE tury END "
                      "WHERE watek_id = ? AND agent = ? AND rola = ?", (sesja_id, sesja_id, powod, wid, agent, rola))
        return self.czlonek(wid, agent, rola)

    def dodaj_sesje_profilu(self, wid: str, profil: str, sesja_id: str, *, rola: str = "rozmowa",
                            powod: str = "start", rodzic: str | None = None, przypieta: bool = False) -> None:
        """Zapis sesji pomocniczego profilu (np. `jarvo-lekki`) w tabeli `sesje` bez dopisywania go do `czlonkowie`."""
        teraz = self.zegar()
        with self._tx() as c:
            obca = c.execute("SELECT watek_id FROM sesje WHERE agent = ? AND sesja_id = ?", (profil, sesja_id)).fetchone()
            if obca is not None and obca["watek_id"] != wid:
                raise ValueError(f"sesja {profil}/{sesja_id} należy już do innego wątku")
            c.execute("INSERT OR IGNORE INTO sesje (agent, sesja_id, watek_id, rola, rodzic_id, powod, przypieta, dodana_at) "
                      "VALUES (?, ?, ?, ?, ?, ?, ?, ?)", (profil, sesja_id, wid, rola, rodzic, powod, int(przypieta), teraz))

    def zmien_czlonka(self, wid: str, agent: str, rola: str = "rozmowa", *, widzial_at: float | None = None,
                      odczyt_id: int | None = None, tury_plus: int = 0) -> dict | None:
        """Znacznik „widział do” (blok kontekstu), znak wodny obserwatora (`odczyt_id`) i licznik tur nadzoru."""
        with self._tx() as c:
            c.execute("UPDATE czlonkowie SET widzial_at = max(widzial_at, COALESCE(?, widzial_at)), "
                      "odczyt_id = max(odczyt_id, COALESCE(?, odczyt_id)), tury = tury + ? "
                      "WHERE watek_id = ? AND agent = ? AND rola = ?", (widzial_at, odczyt_id, tury_plus, wid, agent, rola))
        return self.czlonek(wid, agent, rola)

    def ustaw_przypieta(self, agent: str, sesja_id: str, przypieta: bool) -> None:
        with self._tx() as c:
            c.execute("UPDATE sesje SET przypieta = ? WHERE agent = ? AND sesja_id = ?", (int(przypieta), agent, sesja_id))

    def watek_sesji(self, agent: str, sesja_id: str) -> tuple[str, str] | None:
        """(watek_id, rola) dla sesji Hermesa agenta; None dla obcej sesji albo nagrobka po usuniętym wątku."""
        with self._odczyt() as c:
            r = c.execute("SELECT watek_id, rola FROM sesje WHERE agent = ? AND sesja_id = ?", (agent, sesja_id)).fetchone()
        return (r["watek_id"], r["rola"]) if r and r["watek_id"] else None

    def sesje_watku(self, wid: str, *, agent: str | None = None, rola: str | None = None) -> list[dict]:
        """Rodowód sesji wątku w kolejności dodania (oś czasu czyta każdą sesję rodowodu)."""
        sql, arg = "SELECT * FROM sesje WHERE watek_id = ?", [wid]
        for pole, v in (("agent", agent), ("rola", rola)):
            if v:
                sql += f" AND {pole} = ?"
                arg.append(v)
        with self._odczyt() as c:
            return [_wiersz("sesje", r) for r in c.execute(sql + " ORDER BY dodana_at, sesja_id", arg)]

    def sesje_czlonkow(self, agent: str | None = None, *, nieprzypiete: bool = False) -> list[dict]:
        """Wszystkie sesje znane aplikacji (z nagrobkami): obserwator, wykluczenie z listy wszystkiego, ponowne
        przypinanie (`nieprzypiete=True`: tylko sesje żywych wątków jeszcze nieprzypięte w Hermesie)."""
        sql, arg = "SELECT * FROM sesje WHERE 1 = 1", []
        if agent:
            sql += " AND agent = ?"
            arg.append(agent)
        if nieprzypiete:
            sql += " AND przypieta = 0 AND watek_id IS NOT NULL"
        with self._odczyt() as c:
            return [_wiersz("sesje", r) for r in c.execute(sql + " ORDER BY dodana_at", arg)]

    # ------------------------------------------------------------------------------------------- wpisy
    def dodaj_wpis(self, wid: str, *, rodzaj: str, tekst: str = "", tresc: str = "", adresaci: Iterable[str] = (),
                   tryb: str = "jarvo", zalaczniki: Iterable[Mapping] = (), obrazy: Iterable[Mapping] = (),
                   dane: Mapping | None = None, klucz: str | None = None, at: float | None = None) -> dict:
        """Wpis wątku z kolejnym `seq`. Idempotentny po (wątek, klucz): ten sam klucz zwraca istniejący wpis
        z polem `powtorzony: True` (podwójne kliknięcie, ponowione żądanie). Obrazy tylko jako ścieżki inboxa."""
        obrazy = [dict(o) for o in obrazy]
        if any(str(o.get("path", "")).startswith("data:") or "dane" in o for o in obrazy):
            raise ValueError("obrazy w rozmowy.db tylko jako ścieżki inboxa, nigdy data URL")
        teraz = self.zegar() if at is None else at
        eid = nowe_id("e", teraz)
        try:
            with self._tx() as c:
                if klucz is not None:
                    jest = c.execute("SELECT * FROM wpisy WHERE watek_id = ? AND klucz = ?", (wid, klucz)).fetchone()
                    if jest is not None:
                        return {**_wiersz("wpisy", jest), "powtorzony": True}
                seq = c.execute("SELECT COALESCE(MAX(seq), 0) + 1 FROM wpisy WHERE watek_id = ?", (wid,)).fetchone()[0]
                c.execute("INSERT INTO wpisy (id, watek_id, seq, rodzaj, tekst, tresc, szukaj, adresaci, tryb, zalaczniki, "
                          "obrazy, dane, klucz, utworzony_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                          (eid, wid, seq, rodzaj, tekst, tresc, zloz(tekst) if rodzaj == "wlasciciel" else "",
                           _json(list(adresaci)), tryb, _json([dict(z) for z in zalaczniki]), _json(obrazy),
                           _json(dict(dane or {})), klucz, teraz))
        except sqlite3.IntegrityError:
            jest = self.wpis_po_kluczu(wid, klucz) if klucz is not None else None
            if jest is None:
                raise
            return {**jest, "powtorzony": True}
        return {**self.wpis(eid), "powtorzony": False}

    def dodaj_raport(self, wid: str, *, klucz: str, tekst: str, dane: dict, at: float,
                     podglad: str, otwarty: bool) -> dict | None:
        """Raport i licznik są jednym zapisem, także na wątku zbierającym raporty."""
        with self._tx():
            wpis = self.dodaj_wpis(wid, rodzaj="system", tekst=tekst, klucz=klucz, at=at, dane=dane)
            if wpis.get("powtorzony"):
                return None
            return self.aktywnosc(wid, at=at, nieprzeczytane_plus=0 if otwarty else 1, podglad=podglad)

    def podglad_pracy(self, wid: str, podglad: str) -> dict | None:
        """Tłumaczymy stan tylko gdy podgląd pochodzi z ostatniego raportu. Bez pobierania treści całej pracy."""
        with self._odczyt() as c:
            r = c.execute(
                "SELECT substr(tekst,1,160), json_extract(dane,'$.nazwa'), json_extract(dane,'$.stan'), "
                "substr(json_extract(dane,'$.skrot'),1,?) FROM "
                "(SELECT rodzaj, tekst, dane FROM wpisy WHERE watek_id=? ORDER BY seq DESC LIMIT 1) "
                "WHERE rodzaj='system' AND CASE WHEN json_valid(dane) THEN json_extract(dane,'$.typ')='koniec_pracy' END",
                (PODGLAD_MAX, wid)).fetchone()
        if r and r[1] and r[2] and podglad_z(r[0]) == podglad:
            return {"nazwa": r[1], "stan": r[2], "skrot": r[3] or ""}
        return None

    def wpis(self, eid: str) -> dict | None:
        with self._odczyt() as c:
            return _wiersz("wpisy", c.execute("SELECT * FROM wpisy WHERE id = ?", (eid,)).fetchone())

    def zmien_dane_wpisu(self, eid: str, dane: Mapping) -> dict | None:
        """Nowe `dane` wpisu (wynik komendy omp, która skończyła się po odpowiedzi trasy, zastępuje jej „trwa”)."""
        with self._tx() as c:
            c.execute("UPDATE wpisy SET dane = ? WHERE id = ?", (_json(dict(dane)), eid))
        return self.wpis(eid)

    def wpis_po_kluczu(self, wid: str, klucz: str) -> dict | None:
        with self._odczyt() as c:
            return _wiersz("wpisy", c.execute("SELECT * FROM wpisy WHERE watek_id = ? AND klucz = ?", (wid, klucz)).fetchone())

    def trwajace_komendy(self, wid: str) -> list[dict]:
        """Wznowienie odbioru po restarcie nie zależy od liczby nowszych wiadomości w rozmowie."""
        with self._odczyt() as c:
            return [_wiersz("wpisy", w) for w in c.execute(
                "SELECT klucz, dane FROM wpisy WHERE watek_id = ? AND rodzaj = 'system' AND klucz IS NOT NULL "
                "AND CASE WHEN json_valid(dane) THEN json_extract(dane, '$.typ') = 'komenda' "
                "AND json_extract(dane, '$.trwa') = 1 END ORDER BY seq", (wid,))]

    def watek_po_kluczu(self, klucz: str) -> dict | None:
        """Wątek, którego pierwszy wpis (seq 1, właściciel) ma ten klucz: `POST /rozmowy` z wiadomością powtórzone po
        zerwanym połączeniu dostaje ten sam wątek. Bez osobnego indeksu: pętla po wątkach (CROSS JOIN ustala kolejność),
        a w każdym indeks UNIQUE (watek_id, klucz)."""
        with self._odczyt() as c:
            r = c.execute("SELECT w.id FROM watki w CROSS JOIN wpisy e ON e.watek_id = w.id AND e.klucz = ? "
                          "WHERE e.seq = 1 AND e.rodzaj = 'wlasciciel' ORDER BY w.utworzony_at LIMIT 1", (klucz,)).fetchone()
        return self.watek(r[0]) if r else None

    def teksty_wpisow(self, po: float) -> list[tuple[float, bool, str]]:
        """(chwila, czy agenta, tekst) wpisów nowszych niż `po`: wiadomości właściciela bez wklejek (`dane.wlasne`),
        raporty i komunikaty. Bez rozmów próbnych (wklejki.py)."""
        with self._odczyt() as c:
            return [(r[0], bool(r[1]), r[2]) for r in c.execute(
                "SELECT utworzony_at, rodzaj = 'system', COALESCE(json_extract(dane, '$.wlasne'), tekst) FROM wpisy "
                "WHERE utworzony_at > ? AND substr(watek_id, 1, 3) != 'wp_' ORDER BY utworzony_at", (po,))]

    def wpisy(self, wid: str, *, przed_at: float | None = None, po_at: float | None = None, limit: int = 200) -> list[dict]:
        """Wpisy wątku po `seq` rosnąco; `przed_at` = najnowsze `limit` przed tą chwilą, `po_at` = po niej.
        Dla odczytu bez granic czasu (`przed_at` i `po_at` to None) w spoczynku wynik wraca z pamięci po sprawdzeniu
        `wersja_danych()` bez zapytań SQL i dekodowania JSON."""
        lim = max(1, int(limit))
        if przed_at is None and po_at is None:
            klucz = (wid, lim)
            wersja = None if self._w_transakcji() else self.wersja_danych()
            if wersja is not None:
                with self._pamiec_wpisow_blokada:
                    jest = self._pamiec_wpisow.get(klucz)
                if jest is not None and jest[0] == wersja:
                    return [dict(w) for w in jest[2]]
            else:
                jest = None
            with self._odczyt() as c:
                wiersze = c.execute(
                    "SELECT * FROM wpisy WHERE watek_id = ? ORDER BY seq DESC LIMIT ?", (wid, lim)
                ).fetchall()
            if wersja is None:
                return [_wiersz("wpisy", r) for r in reversed(wiersze)]
            surowe = tuple(tuple(r) for r in wiersze)
            if jest is not None and jest[1] == surowe:
                nowy = (wersja, jest[1], jest[2])
            else:
                nowy = (wersja, surowe, [_wiersz("wpisy", r) for r in reversed(wiersze)])
            with self._pamiec_wpisow_blokada:
                self._pamiec_wpisow.pop(klucz, None)
                self._pamiec_wpisow[klucz] = nowy
                while len(self._pamiec_wpisow) > 8:
                    self._pamiec_wpisow.pop(next(iter(self._pamiec_wpisow)))
            return [dict(w) for w in nowy[2]]
        sql, arg = "SELECT * FROM wpisy WHERE watek_id = ?", [wid]
        if przed_at is not None:
            sql += " AND utworzony_at < ?"
            arg.append(przed_at)
        if po_at is not None:
            sql += " AND utworzony_at > ?"
            arg.append(po_at)
        sql += " ORDER BY seq DESC LIMIT ?" if po_at is None else " ORDER BY seq ASC LIMIT ?"
        with self._odczyt() as c:
            rows = [_wiersz("wpisy", r) for r in c.execute(sql, (*arg, lim))]
        return rows if po_at is not None else rows[::-1]

    # ------------------------------------------------------------------------------------------- przebiegi
    def dodaj_przebieg(self, *, kursor_budzenia: tuple[str, str, int] | None = None, **pola) -> dict:
        """Nowy przebieg (domyślnie `kolejka(start)`); `idem` = `jarvo-<id>` (Idempotency-Key bramy),
        `lancuch_id` domyślnie = wpis, który go zaczął."""
        nieznane = set(pola) - POLA_PRZEBIEGU - {"id", "utworzony_at"}
        if nieznane:
            raise ValueError(f"nieznane pola przebiegu: {sorted(nieznane)}")
        teraz = pola.pop("utworzony_at", None) or self.zegar()
        pid = pola.pop("id", None) or nowe_id("p", teraz)
        pola.setdefault("stan", "kolejka")
        pola.setdefault("powod", "start" if pola["stan"] == "kolejka" else "")
        if not pola.get("lancuch_id"):
            if not pola.get("wpis_id"):
                raise ValueError("przebieg bez łańcucha: podaj lancuch_id albo wpis_id")
            pola["lancuch_id"] = pola["wpis_id"]
        dane = _do_bazy("przebiegi", {**pola, "id": pid, "idem": f"jarvo-{pid}", "utworzony_at": teraz})
        with self._tx() as c:
            c.execute(f"INSERT INTO przebiegi ({', '.join(dane)}) VALUES ({', '.join('?' * len(dane))})", tuple(dane.values()))
            if kursor_budzenia is not None:
                self._przesun_kursor(c, *kursor_budzenia)
        return self.przebieg(pid)

    def usun_nagrobki(self, agent: str) -> int:
        """Nagrobki sesji (`watek_id IS NULL`) jednego profilu: sprzątanie po usuniętym profilu (agenci testowi E2E)."""
        with self._tx() as c:
            return c.execute("DELETE FROM sesje WHERE agent = ? AND watek_id IS NULL", (agent,)).rowcount

    def przebieg(self, pid: str) -> dict | None:
        with self._odczyt() as c:
            return _wiersz("przebiegi", c.execute("SELECT * FROM przebiegi WHERE id = ?", (pid,)).fetchone())

    def przebieg_strumienia(self, pid: str) -> dict | None:
        """Bieżący stan i adres zdarzeń, bez treści żądania, kroków i wyniku."""
        with self._odczyt() as c:
            r = c.execute("SELECT id, stan, watek_id, agent, zrodlo, lancuch_id, wpis_id FROM przebiegi WHERE id = ?",
                          (pid,)).fetchone()
            return dict(r) if r is not None else None

    def zapisz_zdarzenie(self, pid: str, ts: float, typ: str) -> None:
        with self._tx() as c:
            c.execute("UPDATE przebiegi SET ostatnie_zdarzenie_at = ?, ostatnie_zdarzenie = ? WHERE id = ?",
                      (ts, typ, pid))

    def zmien_przebieg(self, pid: str, **pola) -> dict:
        nieznane = set(pola) - POLA_PRZEBIEGU
        if nieznane:
            raise ValueError(f"nieznane pola przebiegu: {sorted(nieznane)}")
        if pola:
            dane = _do_bazy("przebiegi", pola)
            with self._tx() as c:
                c.execute(f"UPDATE przebiegi SET {', '.join(f'{k} = ?' for k in dane)} WHERE id = ?", (*dane.values(), pid))
        return self.przebieg(pid)

    def _przebiegi(self, gdzie: str, arg: Iterable[Any] = ()) -> list[dict]:
        with self._odczyt() as c:
            return [_wiersz("przebiegi", r) for r in
                    c.execute(f"SELECT * FROM przebiegi WHERE {gdzie} ORDER BY utworzony_at, id", tuple(arg))]

    def rozmowy_w_pracy(self, agent: str, stany: Iterable[str]) -> int:
        """W ilu rozmowach agent ma teraz przebieg w jednym ze stanów."""
        with self._odczyt() as c:
            return c.execute(f"SELECT COUNT(DISTINCT watek_id) FROM przebiegi WHERE {SQL_AKTYWNE} AND agent = ? "
                             "AND zrodlo != 'nadzor' AND stan IN (SELECT value FROM json_each(?))",
                             (agent, _json(list(stany)))).fetchone()[0]

    def przebiegi_aktywne(self) -> list[dict]:
        """Nieskończone przebiegi wszystkich wątków (FIFO po czasie zlecenia): dyspozytor, odzyskiwanie po restarcie."""
        return self._przebiegi(SQL_AKTYWNE)

    def uzycie_watku(self, wid: str, agent: str) -> list[dict]:
        """Do licznika nie pobieramy historii kroków, obrazów ani treści zleceń."""
        with self._odczyt() as c:
            return [dict(sesja_id=sid, uzycie=_z_json(tekst, None)) for sid, tekst in c.execute(
                "SELECT sesja_id, uzycie FROM przebiegi WHERE watek_id = ? AND agent = ? "
                "AND rola IN ('rozmowa', '') AND uzycie IS NOT NULL", (wid, agent))]

    def przebiegi_watku(self, wid: str, *, aktywne: bool = False) -> list[dict]:
        if aktywne:
            return self._przebiegi(f"watek_id = ? AND {SQL_AKTYWNE}", (wid,))
        return self._przebiegi("watek_id = ?", (wid,))

    @staticmethod
    def _sql_przebiegow_osi(kolumny: Iterable[str]) -> str | None:
        """SELECT przebiegów wątku dla osi czasu: wszystkie kolumny w kolejności tabeli, ale `payload` tylko w dopiskach
        (`dopisany_do`), bo scalanie czyta z niego samo `prosba` dopisku; w pozostałych wierszach pusty obiekt JSON.
        None = tabela nie ma potrzebnych kolumn (wtedy pełny odczyt)."""
        kolumny = list(kolumny)
        if not {"id", "watek_id", "utworzony_at", "dopisany_do", "payload"} <= set(kolumny):
            return None
        waski = "CASE WHEN dopisany_do IS NOT NULL THEN payload ELSE '{}' END AS payload"
        pola = ", ".join(waski if k == "payload" else f'"{k}"' for k in kolumny)
        return f"SELECT {pola} FROM przebiegi WHERE watek_id = ? ORDER BY utworzony_at, id"

    def przebiegi_osi(self, wid: str) -> list[dict]:
        """Przebiegi wątku jak `przebiegi_watku(wid)`, ale bez dekodowania `payload` poza dopiskami (oś czasu).
        W spoczynku wynik wraca z pamięci bez zapytań SQL po sprawdzeniu `wersja_danych()`; zapis innego wątku
        lub procesu unieważnia wersję, a porównanie surowych wierszy pomija dekodowanie JSON przy niezmienionych
        przebiegach tego wątku. Płytkie kopie słowników pozwalają wołającemu dopisywać pola (`aktywny`)."""
        wersja = None if self._w_transakcji() else self.wersja_danych()
        if wersja is not None:
            with self._pamiec_osi_blokada:
                jest = self._pamiec_osi.get(wid)
            if jest is not None and jest[0] == wersja:
                return [dict(p) for p in jest[2]]
        else:
            jest = None
        with self._odczyt() as c:
            sql = self._sql_przebiegow_osi(r[1] for r in c.execute("PRAGMA table_info(przebiegi)"))
            if sql is None:
                return self.przebiegi_watku(wid)
            wiersze = c.execute(sql, (wid,)).fetchall()
        if wersja is None:
            return [_wiersz("przebiegi", r) for r in wiersze]
        surowe = tuple(tuple(r) for r in wiersze)
        if jest is not None and jest[1] == surowe:
            nowy = (wersja, jest[1], jest[2])
        else:
            nowy = (wersja, surowe, [_wiersz("przebiegi", r) for r in wiersze])
        with self._pamiec_osi_blokada:
            self._pamiec_osi.pop(wid, None)
            self._pamiec_osi[wid] = nowy
            while len(self._pamiec_osi) > 8:
                self._pamiec_osi.pop(next(iter(self._pamiec_osi)))
        return [dict(p) for p in nowy[2]]

    def do_ponowienia(self, wid: str, pid: str | None = None) -> set[str]:
        """Tury zatrzymane, przerwane i zgubione, które właściciel może jeszcze ponowić: zapisana prośba, nie tura sesji
        omp bez wiadomości z panelu i ostatnia praca tego agenta w wątku."""
        with self._odczyt() as c:
            return {r[0] for r in c.execute(
                "SELECT p.id FROM przebiegi p WHERE p.watek_id = ? AND (? IS NULL OR p.id = ?) AND p.rola = 'rozmowa' "
                "AND p.zrodlo != 'nadzor' AND p.stan IN ('zatrzymane', 'przerwane', 'zgubione') "
                "AND COALESCE(p.payload, '') NOT IN ('', '{}', 'null') "
                "AND NOT (p.zrodlo = 'system' AND p.wpis_id IS NULL AND substr(p.lancuch_id, 1, 5) = 'tura:') "
                f"AND {SQL_OSTATNIA_TURA}", (wid, pid, pid))}

    def ponowione(self, wid: str) -> dict[str, bool]:
        """Tury z ponowieniem (poza anulowanym): id → czy ponowienie już się skończyło. Trwające można jeszcze anulować."""
        with self._odczyt() as c:
            return {r[0]: bool(r[1]) for r in c.execute(
                f"SELECT ponowienie_z, MAX(NOT ({SQL_AKTYWNE})) FROM przebiegi WHERE watek_id = ? "
                "AND ponowienie_z IS NOT NULL AND stan != 'anulowane' GROUP BY ponowienie_z", (wid,))}

    def urwane_tury(self, wid: str, wpisy: Iterable[str], ids: Iterable[str]) -> list[dict]:
        """Zatrzymane, przerwane i zgubione tury rozmowy z tych wpisów właściciela albo o tych id, bez ponowionych."""
        return self._przebiegi(
            "watek_id = ? AND rola = 'rozmowa' AND zrodlo != 'nadzor' AND stan IN ('zatrzymane', 'przerwane', 'zgubione') "
            "AND (wpis_id IN (SELECT value FROM json_each(?)) OR id IN (SELECT value FROM json_each(?))) "
            "AND id NOT IN (SELECT ponowienie_z FROM przebiegi WHERE watek_id = ? AND ponowienie_z IS NOT NULL "
            "AND stan != 'anulowane')", (wid, _json(list(wpisy)), _json(list(ids)), wid))

    def przebiegi_do_ponowienia(self, wid: str, *, limit: int = 5) -> list[dict]:
        """Nieudane, przerwane, zgubione i zatrzymane przebiegi rozmowy wątku, po których ten agent nie pracował już
        w tym wątku (ta sama zasada co „Czeka na Ciebie”): migawka wątku niesie je, żeby karta z „Ponów” przetrwała
        przeładowanie strony. Najnowsze, najwyżej `limit`."""
        return self._przebiegi(
            "id IN (SELECT p.id FROM przebiegi p WHERE p.watek_id = ? AND p.rola = 'rozmowa' AND COALESCE(p.zrodlo, '') != 'nadzor' "
            f"AND p.stan IN ('blad', 'przerwane', 'zgubione', 'zatrzymane') AND {SQL_OSTATNIA_TURA} "
            "ORDER BY p.utworzony_at DESC LIMIT ?)", (wid, max(1, min(int(limit), 20))))

    def przebiegi_lancucha(self, lancuch_id: str) -> list[dict]:
        return self._przebiegi("lancuch_id = ?", (lancuch_id,))

    def przebiegi_z_podagentami(self, od: float) -> list[dict]:
        """Zakończone od `od` przebiegi, których kroki niosą identyfikator delegacji `deleg_…` (podagenci w tle):
        obserwator budzi agenta, gdy jego podagenci skończą (Hermes przez api_server nie budzi sam)."""
        return self._przebiegi("zakonczony_at >= ? AND kroki LIKE '%deleg\\_%' ESCAPE '\\' AND "
                               "(substr(watek_id, 1, 3) != 'wp_' OR ("
                               "EXISTS (SELECT 1 FROM watki WHERE id = przebiegi.watek_id AND usuniety_at IS NULL) "
                               "AND NOT EXISTS (SELECT 1 FROM meta WHERE klucz = ? || przebiegi.watek_id)))",
                               (od, proba.META))

    def przebiegi_watku_z_podagentami(self, wid: str, od: float) -> list[dict]:
        """Kandydaci do odczytu delegacji. Trwający przebieg może mieć kroki tylko w dzienniku bramy."""
        return self._przebiegi(f"watek_id = ? AND utworzony_at >= ? AND ({SQL_AKTYWNE} OR "
                               "kroki LIKE '%deleg\\_%' ESCAPE '\\')", (wid, od))

    # ------------------------------------------------------------------------------------------- karty, meta
    def karty_watku(self, wid: str) -> list[dict]:
        with self._odczyt() as c:
            return [dict(r) for r in c.execute("SELECT * FROM karty WHERE watek_id = ? ORDER BY utworzona_at, task_id", (wid,))]

    def meta(self, klucz: str, domyslna: str | None = None) -> str | None:
        with self._odczyt() as c:
            r = c.execute("SELECT wartosc FROM meta WHERE klucz = ?", (klucz,)).fetchone()
        return r["wartosc"] if r else domyslna

    @staticmethod
    def _zapisz_meta(c: sqlite3.Connection, klucz: str, wartosc: str) -> None:
        c.execute("INSERT INTO meta (klucz, wartosc) VALUES (?, ?) ON CONFLICT(klucz) DO UPDATE SET wartosc = excluded.wartosc",
                  (klucz, str(wartosc)))

    def ustaw_meta(self, klucz: str, wartosc: str) -> None:
        with self._tx() as c:
            self._zapisz_meta(c, klucz, wartosc)

    def odpowiedzi_omp(self, klucz: str, wid: str, plik: str, ino: int, n: int, *, at: float,
                       otwarty: bool) -> tuple[bool, dict | None]:
        """Kursor i nieprzeczytane w jednej transakcji, także przy dwóch obserwatorach i restarcie."""
        meta = f"odpowiedzi:{klucz}"
        with self._tx() as c:
            poprzedni = json.loads(self.meta(meta, "null"))
            teraz = [plik, ino, n]
            if poprzedni == teraz:
                return True, None
            nowe = n - poprzedni[2] if poprzedni and poprzedni[:2] == teraz[:2] else 0
            self._zapisz_meta(c, meta, json.dumps(teraz))
            watek = self.aktywnosc(wid, at=at, nieprzeczytane_plus=0 if otwarty else nowe) if nowe > 0 else None
            return poprzedni is not None, watek

    def koniec_watku(self, wid: str) -> str:
        """Ostatni wpis rozmowy: po nim widać, czy od kliknięcia zgody na płatność coś w niej przybyło."""
        with self._odczyt() as c:
            r = c.execute("SELECT id FROM wpisy WHERE watek_id = ? ORDER BY seq DESC LIMIT 1", (wid,)).fetchone()
        return "wpis:" + (r[0] if r else "")

    def _przesun_kursor(self, c: sqlite3.Connection, meta: str, klucz: str, numer: int) -> None:
        # Pod BEGIN IMMEDIATE także drugi obserwator widzi ostatni zatwierdzony kursor.
        r = c.execute("SELECT wartosc FROM meta WHERE klucz=?", (meta,)).fetchone()
        kursory = json.loads(r[0] or "{}") if r else {}       # jak `_wczytaj_kursory_kanbana`: pusty napis = brak
        if not isinstance(kursory, dict) or type(kursory.get(klucz, 0)) is not int:
            raise ValueError("Nieprawidłowe kursory budzenia")
        if numer <= kursory.get(klucz, 0):
            raise ValueError("Kursor budzenia został już przesunięty")
        kursory[klucz] = numer
        self._zapisz_meta(c, meta, json.dumps(kursory, sort_keys=True))

    def pomin_budzenie(self, meta: str, klucz: str, numer: int) -> None:
        with self._tx() as c:
            self._przesun_kursor(c, meta, klucz, numer)

    def usun_meta(self, klucz: str) -> bool:
        with self._tx() as c:
            return c.execute("DELETE FROM meta WHERE klucz = ?", (klucz,)).rowcount == 1

    # model sesji członka z `/model` w panelu (komendy.py): {model, provider} w `meta` pod `model:<wątek>:<agent>`
    # (bez migracji schematu); przebieg zapisuje go w payload przed pierwszym POST (przebiegi._wyslij)
    def model_czlonka(self, wid: str, agent: str) -> dict | None:
        try:
            d = json.loads(self.meta(f"{_MODEL}{wid}:{agent}") or "null")
        except ValueError:
            return None
        if not isinstance(d, dict) or not d.get("model"):
            return None
        return {"model": str(d["model"]), "provider": str(d.get("provider") or "")}

    def ustaw_model_czlonka(self, wid: str, agent: str, model: Mapping | None) -> None:
        if model and model.get("model"):
            self.ustaw_meta(f"{_MODEL}{wid}:{agent}", json.dumps(
                {"model": str(model["model"]), "provider": str(model.get("provider") or "")}, ensure_ascii=False))
        else:
            self.usun_meta(f"{_MODEL}{wid}:{agent}")

    def czeka_na_wlasciciela(self, *, limit: int = 4, od: float | None = None) -> list[dict]:
        """„Czeka na Ciebie” na ekranie startu (docs/HQ.md „Ekran startu”): zgody w toku i nieudane przebiegi z ostatniej
        doby, po których ten agent nie pracował już w tym wątku (Ponów zakłada nowy przebieg), tylko z wątków na
        liście (bez archiwum, kosza i prób agenta). Zgody najpierw, potem najnowsze. Bez treści rozmowy."""
        od = self.zegar() - 86400 if od is None else od
        with self._odczyt() as c:
            rows = c.execute(
                "SELECT p.id, p.agent, p.stan, p.watek_id, w.tytul, "
                "COALESCE(p.zakonczony_at, p.ostatnie_zdarzenie_at, p.utworzony_at) AS at FROM przebiegi p "
                "JOIN watki w ON w.id = p.watek_id "
                "WHERE w.usuniety_at IS NULL AND w.archiwum = 0 AND w.rodzaj != 'test' AND substr(w.id, 1, 3) != 'wp_' "
                "AND p.rola = 'rozmowa' AND ("
                "p.stan = 'czeka_na_zgode' OR (p.stan = 'blad' AND COALESCE(p.zakonczony_at, p.utworzony_at) >= ? "
                "AND NOT EXISTS (SELECT 1 FROM przebiegi n WHERE n.watek_id = p.watek_id AND n.agent = p.agent "
                "AND n.rola = 'rozmowa' AND n.utworzony_at > p.utworzony_at))) "
                "ORDER BY p.stan = 'czeka_na_zgode' DESC, at DESC LIMIT ?", (od, max(1, min(int(limit), 20)))).fetchall()
        return [{"rodzaj": "zgoda" if r["stan"] == "czeka_na_zgode" else "blad", "przebieg": r["id"], "agent": r["agent"],
                 "watek": r["watek_id"], "tytul": r["tytul"], "at": r["at"]} for r in rows]

    def watki_z_odpowiedzia(self, *, przed: float, ile: int) -> int:
        """Ile wątków (najwyżej `ile`, bez prób agenta i zwykłych rozmów) założonych przed `przed` ma choć jedną
        skończoną turę agenta (`gotowe`): instalacja z historią pracy nie dostaje zachęt pierwszej sesji
        (aplikacja.Gotowosc.historia)."""
        with self._odczyt() as c:
            return int(c.execute(
                "SELECT count(*) FROM (SELECT 1 FROM watki w WHERE w.rodzaj != 'test' AND w.czat = 0 "
                "AND substr(w.id, 1, 3) != 'wp_' AND w.utworzony_at < ? "
                "AND EXISTS (SELECT 1 FROM przebiegi p WHERE p.watek_id = w.id AND p.stan = 'gotowe') LIMIT ?)",
                (przed, max(1, int(ile)))).fetchone()[0])

    # ------------------------------------------------------------------------------------------- sprzątanie, zdrowie
    def sprzataj(self) -> dict:
        """Codziennie: wątki w koszu dłużej niż 30 dni usunięte na stałe (sesje i karty zostają jako nagrobki,
        silnik odpina przypięte sesje z wyniku i woła `ustaw_przypieta(..., False)`), `payload` wyzerowany
        90 dni po końcu przebiegu."""
        teraz = self.zegar()
        with self._tx() as c:
            stare = [r["id"] for r in c.execute("SELECT id FROM watki WHERE usuniety_at IS NOT NULL AND usuniety_at < ?",
                                                (teraz - KOSZ_DNI * 86400,))]
            do_odpiecia = [dict(agent=r["agent"], sesja_id=r["sesja_id"]) for r in c.execute(
                f"SELECT agent, sesja_id FROM sesje WHERE przypieta = 1 AND watek_id IN ({', '.join('?' * len(stare))})", stare)]
            for wid in stare:
                c.execute("DELETE FROM watki WHERE id = ?", (wid,))
                c.execute("DELETE FROM meta WHERE substr(klucz, 1, ?) = ?", (len(_MODEL + wid) + 1, f"{_MODEL}{wid}:"))
            zerowane = c.execute(
                f"UPDATE przebiegi SET payload = NULL WHERE payload IS NOT NULL AND zakonczony_at IS NOT NULL "
                f"AND zakonczony_at < ? AND stan IN ({', '.join('?' * len(STANY_KONCOWE))})",
                (teraz - PAYLOAD_DNI * 86400, *STANY_KONCOWE)).rowcount
        return {"usuniete": stare, "do_odpiecia": do_odpiecia, "payload_wyzerowane": zerowane}

    def zdrowie(self) -> dict:
        """Liczby do /health (bez treści): stan bazy, wątki, przebiegi aktywne i w kolejce, sesje do przypięcia."""
        try:
            with self._odczyt() as c:
                ok = c.execute("PRAGMA quick_check").fetchone()[0] == "ok"
                watki = c.execute("SELECT count(*) FROM watki WHERE usuniety_at IS NULL").fetchone()[0]
                aktywne = c.execute(f"SELECT count(*) FROM przebiegi WHERE {SQL_AKTYWNE} AND stan IN "
                                    f"({', '.join('?' * len(STANY_W_LIMICIE))})", STANY_W_LIMICIE).fetchone()[0]
                kolejka = c.execute(f"SELECT count(*) FROM przebiegi WHERE {SQL_AKTYWNE} AND stan = 'kolejka'").fetchone()[0]
                nieprzypiete = c.execute("SELECT count(*) FROM sesje WHERE przypieta = 0 AND watek_id IS NOT NULL").fetchone()[0]
                wersja = c.execute("PRAGMA user_version").fetchone()[0]
        except sqlite3.Error:
            return {"db_ok": False}
        return {"db_ok": ok, "wersja": wersja, "watki": watki, "przebiegi_aktywne": aktywne, "kolejka": kolejka,
                "sesje_nieprzypiete": nieprzypiete}

    # ------------------------------------------------------------------------------------------- import
    def importuj_sesje(self, agent: str, sesja_id: str, *, tytul: str, aktywnosc_at: float) -> dict | None:
        """Jedna stara rozmowa Bazy jako wątek `import` (jedna transakcja: wątek, członek, rodowód). None, gdy ta
        sesja już należy do jakiegoś wątku (import idempotentny per sesja)."""
        teraz = self.zegar()
        wid = nowe_id("w", teraz)
        with self._tx() as c:
            if c.execute("SELECT 1 FROM sesje WHERE agent = ? AND sesja_id = ?", (agent, sesja_id)).fetchone():
                return None
            c.execute("INSERT INTO watki (id, tytul, tytul_zrodlo, tytul_szukaj, rodzaj, utworzony_at, aktywnosc_at, "
                      "przeczytane_at) VALUES (?, ?, 'import', ?, 'import', ?, ?, ?)",
                      (wid, tytul, zloz(tytul), teraz, aktywnosc_at, aktywnosc_at))
            c.execute("INSERT INTO czlonkowie (watek_id, agent, rola, sesja_id, sesja_tip, widzial_at, dodany_at) "
                      "VALUES (?, ?, 'rozmowa', ?, ?, ?, ?)", (wid, agent, sesja_id, sesja_id, aktywnosc_at, teraz))
            c.execute("INSERT INTO sesje (agent, sesja_id, watek_id, rola, powod, dodana_at) VALUES (?, ?, ?, 'rozmowa', 'import', ?)",
                      (agent, sesja_id, wid, teraz))
        return self.watek(wid)


def _kursor(przed: tuple | list | str) -> tuple[float, str, int]:
    """Kursor listy → (aktywnosc_at, id, strefa przypiętych 1/0); przyjmuje krotkę albo tekst z `kursor_tekst`.
    Zły kursor = ValueError (trasa odpowiada 400)."""
    if isinstance(przed, str):
        strefa_t = przed.startswith("p:")
        czesci = (przed[2:] if strefa_t else przed).split(":")
        if len(czesci) != 2:
            raise ValueError("zły kursor listy")
        przed = (czesci[0], czesci[1], int(strefa_t))
    if len(przed) not in (2, 3):
        raise ValueError("zły kursor listy")
    ts, id_ = float(przed[0]), str(przed[1])
    strefa = int(przed[2]) if len(przed) == 3 else 0
    if not id_ or strefa not in (0, 1):
        raise ValueError("zły kursor listy")
    return ts, id_, strefa


def kursor_tekst(kursor: tuple | None) -> str | None:
    """Kursor listy dla klienta (`?przed=`): `<ts>:<id>`, w strefie przypiętych `p:<ts>:<id>` (id to `w_<hex>`)."""
    if kursor is None:
        return None
    ts, id_, strefa = _kursor(kursor)
    return ("p:" if strefa else "") + f"{ts!r}:{id_}"


# ----------------------------------------------------------------------------------------------- import Bazy

def agenci_z_fleet_json(sciezka: Path | str) -> dict[str, str]:
    """{profil: nazwa wyświetlana} z fleet.json pluginu (`short`, inaczej `title`, inaczej nazwa profilu)."""
    try:
        dane = json.loads(Path(sciezka).read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return {}
    return {a["name"]: a.get("short") or a.get("title") or a["name"]
            for a in dane.get("agents", []) if isinstance(a, dict) and a.get("name")}


def _sesja_w_profilu(state_db: Path, sesja_id: str) -> dict | None:
    """Sesja z state.db profilu (tylko odczyt, `mode=ro` przez `as_uri()`): czas ostatniej aktywności i liczba
    wiadomości właściciela; None, gdy sesji nie ma."""
    if not state_db.is_file():
        return None
    conn = sqlite3.connect(state_db.resolve().as_uri() + "?mode=ro", uri=True, timeout=2)
    try:
        r = conn.execute("SELECT COALESCE(last_activity_at, started_at) FROM sessions WHERE id = ?", (sesja_id,)).fetchone()
        if r is None:
            return None
        uzytkownika = conn.execute("SELECT count(*) FROM messages WHERE session_id = ? AND role = 'user'",
                                   (sesja_id,)).fetchone()[0]
        return {"aktywnosc_at": float(r[0] or 0), "uzytkownika": int(uzytkownika)}
    finally:
        conn.close()


_ZALOGOWANI: set[str] = set()


def migruj_hq_sessions(db: Rozmowy, plik: Path | str = HQ_SESJE, profile_root: Path | str = PROFILE, *,
                       agenci: Mapping[str, str] | None = None, fleet_json: Path | str | None = None,
                       log: Callable[[str], None] | None = None) -> dict:
    """Stare rozmowy czatu HQ (`hq-sessions.json` = {agent: id sesji}) jako wątki `import`. Uruchamiane przy każdym
    starcie silnika (trasa `/chat/<agent>/send` edytora dalej pisze ten plik), idempotentne per sesja. Pomijane: puste i „None” (stary kod
    tak zapisywał), agenci spoza floty (`agenci` = {profil: nazwa wyświetlana}, domyślnie z `fleet_json`; zapis
    w dzienniku raz na proces), sesje bez wiersza w state.db profilu albo bez żadnej wiadomości właściciela. Sesji
    w Hermesie nie przemianowujemy. Plik zostaje bez zmian."""
    log = log or (lambda _m: None)
    if agenci is None:
        agenci = agenci_z_fleet_json(fleet_json or Path(__file__).with_name("fleet.json"))
    wynik: dict[str, Any] = {"zaimportowane": [], "pominiete": {}}
    try:
        dane = json.loads(Path(plik).read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return wynik
    if not isinstance(dane, dict):
        return wynik
    root = Path(profile_root).resolve()
    for agent, sid in sorted(dane.items()):
        sid = str(sid or "").strip()
        if not sid or sid == "None":
            wynik["pominiete"][agent] = "brak_sesji"
            continue
        if not PROFIL_RE.fullmatch(str(agent)) or agent not in agenci:
            wynik["pominiete"][agent] = "nieznany_agent"
            if agent not in _ZALOGOWANI:
                _ZALOGOWANI.add(agent)
                log(f"jarvo-hq: import hq-sessions.json pomija agenta spoza floty {agent!r}")
            continue
        if db.watek_sesji(agent, sid) is not None or any(s["sesja_id"] == sid for s in db.sesje_czlonkow(agent)):
            wynik["pominiete"][agent] = "juz_zaimportowana"
            continue
        state_db = (root / agent / "state.db").resolve()
        if root not in state_db.parents:
            wynik["pominiete"][agent] = "zla_sciezka"
            continue
        try:
            sesja = _sesja_w_profilu(state_db, sid)
        except sqlite3.Error:
            sesja = None
        if sesja is None or sesja["uzytkownika"] == 0:
            wynik["pominiete"][agent] = "pusta_sesja"
            continue
        watek = db.importuj_sesje(agent, sid, tytul=f"Rozmowa z {agenci[agent]} (Baza)", aktywnosc_at=sesja["aktywnosc_at"])
        if watek is None:
            wynik["pominiete"][agent] = "juz_zaimportowana"
        else:
            wynik["zaimportowane"].append(watek["id"])
    return wynik
