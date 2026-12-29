"""`jarvo skrypt przyrost`: co przybyło w danych Jarva między dwiema chwilami. Dowód, że test nie zostawił śladu.

Czyta tylko nazwy, identyfikatory, liczby i odciski; niczego nie zapisuje w danych. Treści rozmów, notatek i kart nie
trafiają ani do migawki, ani na ekran (poza tytułami kart i rozmów). Źródło, którego nie da się odczytać, kończy
polecenie błędem: pominięte udawałoby zero przyrostu.

Migawka: {kategoria: {klucz: [odcisk, opis]}}; inny odcisk tego samego klucza = dopisane.
"""
from __future__ import annotations

import contextlib
import hashlib
import json
import os
import sqlite3
import subprocess
import sys
from pathlib import Path
from typing import Callable, Iterator

from . import angielski, przenosne

PRZYROST = 3                      # kod wyjścia: coś przybyło
CZAS_BAZY_S = 10.0
WERSJA = 1

POMOC = """Co przybyło w danych Jarva: sesje, rozmowy, notatki, szkice, wyciągi, pamięć, karty, rutyny, skille, oś floty.

    jarvo skrypt przyrost zapisz PRZED.json       migawka przed testem
    jarvo skrypt przyrost porownaj PRZED.json     co przybyło do teraz (albo do drugiej migawki: PRZED.json PO.json)
    jarvo skrypt przyrost -- polecenie …          migawka, polecenie, porównanie

  --dane KATALOG   inne dane niż tej instalacji
  --json           wynik porównania jako JSON

Kod wyjścia porównania: 0 nic nie przybyło, 3 coś przybyło (przy `-- polecenie`: najpierw kod polecenia, gdy nie 0).
Na żywym Jarvie w tym samym czasie pracują też inni: lista nazywa każdą pozycję, więc widać, co jest z testu.
"""
POMOC_EN = """What was added to Jarvo's data: sessions, chats, notes, drafts, extracts, memory, cards, routines, skills, the timeline.

    jarvo skrypt przyrost zapisz BEFORE.json      snapshot before the test
    jarvo skrypt przyrost porownaj BEFORE.json    what was added until now (or until a second snapshot: BEFORE.json AFTER.json)
    jarvo skrypt przyrost -- command …            snapshot, command, comparison

  --dane FOLDER    other data than this installation's
  --json           the comparison as JSON

Exit code of a comparison: 0 nothing was added, 3 something was (with `-- command`: the command's own code first, when
it is not 0). Others may be working on a live Jarvo at the same time: every item is named, so you can tell yours apart.
"""
KATEGORIE = {"sesje Hermesa": "Hermes sessions", "rozmowy panelu": "panel chats", "notatki": "notes",
             "szkice": "drafts", "wyciągi": "extracts", "bufor wyciągów": "extract buffer",
             "pamięć agentów": "agents' memory", "czeka na zgodę": "waiting for approval", "skille": "skills",
             "karty": "cards", "rutyny": "routines", "aktualizacje": "updates", "oś floty": "timeline",
             "dziennik przypomnień": "recall log", "pliki w inboxie": "inbox files"}

Pozycje = dict[str, list[str]]
Migawka = dict[str, Pozycje]


class BladPrzyrostu(Exception):
    """Komunikat dla człowieka: polski i angielski."""

    def __init__(self, pl: str, en: str):
        super().__init__(pl)
        self.pl, self.en = pl, en

    def __str__(self) -> str:
        return _w_jezyku(self.pl, self.en)


def _w_jezyku(pl: str, en: str) -> str:
    return en if angielski.jezyk() == "en" else pl


# ---------------------------------------------------------------- migawka

def _z_bazy(wynik: Pozycje, baza: Path, przedrostek: str, sql: str) -> None:
    """Dokłada wiersze zapytania `klucz, odcisk, opis`. Brak bazy albo tabeli to brak pozycji."""
    if not baza.is_file():
        return
    try:
        with contextlib.closing(sqlite3.connect(f"{baza.absolute().as_uri()}?mode=ro", uri=True,
                                                timeout=CZAS_BAZY_S)) as db:
            for klucz, odcisk, opis in db.execute(sql):
                wynik[f"{przedrostek}{klucz}"] = [str(odcisk or ""), str(opis or "")]
    except sqlite3.Error as e:
        if "no such table" not in str(e):
            raise BladPrzyrostu(f"nie czytam bazy {baza}: {e}", f"cannot read the database {baza}: {e}") from None


def _katalogi(p: Path) -> list[Path]:
    return sorted(k for k in p.iterdir() if k.is_dir()) if p.is_dir() else []


def _odcisk(p: Path) -> str | None:
    """Skrót treści; None, gdy plik zniknął w trakcie (żywy Jarvo pracuje)."""
    try:
        with p.open("rb") as f:
            return hashlib.file_digest(f, "sha256").hexdigest()[:16]
    except FileNotFoundError:
        return None


def _pliki(korzen: Path) -> Iterator[tuple[str, Path]]:
    """(ścieżka względna, plik) drzewa bez ukrytych wpisów (`.git`) i bez dowiązań."""
    def blad(e: OSError) -> None:
        if not isinstance(e, FileNotFoundError):
            raise e
    for katalog, podkatalogi, nazwy in os.walk(korzen, onerror=blad):
        podkatalogi[:] = [k for k in podkatalogi if not k.startswith(".")]
        for nazwa in nazwy:
            p = Path(katalog, nazwa)
            if not nazwa.startswith(".") and p.is_file() and not p.is_symlink():
                yield p.relative_to(korzen).as_posix(), p


def _z_plikow(wynik: Pozycje, korzen: Path, przedrostek: str = "",
              wybor: Callable[[str], bool] = lambda _rel: True) -> None:
    for rel, p in _pliki(korzen):
        if wybor(rel) and (odcisk := _odcisk(p)) is not None:
            wynik[f"{przedrostek}{rel}"] = [odcisk, ""]


def _rutyny(wynik: Pozycje, plik: Path, przedrostek: str) -> None:
    try:
        zadania = json.loads(przenosne.czytaj_tekst(plik)).get("jobs") or []
    except FileNotFoundError:
        return
    except (ValueError, AttributeError) as e:
        raise BladPrzyrostu(f"nie czytam rutyn {plik}: {e}", f"cannot read the routines {plik}: {e}") from None
    for z in zadania:
        if isinstance(z, dict):
            wynik[f"{przedrostek}{z.get('id') or ''}"] = ["", str(z.get("name") or "")]


SQL_SESJI = ("SELECT id, COALESCE(message_count, 0), "
             "COALESCE(source, '') || ', ' || COALESCE(strftime('%d.%m %H:%M', started_at, 'unixepoch', 'localtime'), '') "
             "FROM sessions")
SQL_KART = "SELECT id, status, COALESCE(assignee, '') || ': ' || title FROM tasks"
SQL_ROZMOW = ("SELECT w.id, (SELECT count(*) FROM wpisy e WHERE e.watek_id = w.id) || '/' || "
              "(SELECT count(*) FROM przebiegi p WHERE p.watek_id = w.id), w.tytul FROM watki w "
              "UNION ALL SELECT 'sesja ' || agent || ' ' || sesja_id, '', 'po usuniętej rozmowie' FROM sesje "
              "WHERE watek_id IS NULL")


def migawka(dane: Path) -> Migawka:
    """Migawka katalogu danych (`<dane>`, HERMES_HOME Jarva)."""
    dane = Path(dane)
    if not (dane / "jarvo").is_dir():
        raise BladPrzyrostu(f"{dane} to nie są dane Jarva", f"{dane} is not Jarvo's data")
    m: Migawka = {k: {} for k in KATEGORIE}
    try:
        for przedrostek, p in [("", dane), *((f"{k.name}/", k) for k in _katalogi(dane / "profiles"))]:
            _z_bazy(m["sesje Hermesa"], p / "state.db", przedrostek, SQL_SESJI)
            _z_plikow(m["pamięć agentów"], p / "memories", przedrostek, lambda rel: rel.endswith(".md"))
            _z_plikow(m["skille"], p / "skills", przedrostek, lambda rel: rel.endswith("SKILL.md"))
            _z_plikow(m["czeka na zgodę"], p / "pending", przedrostek)
            _rutyny(m["rutyny"], p / "cron" / "jobs.json", przedrostek)
        _z_bazy(m["karty"], dane / "kanban.db", "", SQL_KART)
        for tablica in _katalogi(dane / "kanban" / "boards"):
            _z_bazy(m["karty"], tablica / "kanban.db", f"{tablica.name}/", SQL_KART)
        stan = dane / "jarvo" / "state"
        _z_bazy(m["rozmowy panelu"], stan / "rozmowy.db", "", SQL_ROZMOW)
        _z_bazy(m["oś floty"], stan / "os-floty.db", "", "SELECT id, stan, tytul FROM zadania")
        _z_bazy(m["aktualizacje"], stan / "raporty.db", "", "SELECT id, '', nazwa FROM raporty")
        _z_plikow(m["bufor wyciągów"], stan / "wiedza-bufor", wybor=lambda rel: rel.endswith(".json"))
        dziennik = stan / "wiedza-przypomnienia.jsonl"
        if dziennik.is_file():
            with dziennik.open("rb") as f:
                ile = sum(1 for _ in f)
            m["dziennik przypomnień"][dziennik.name] = [str(ile), ""]
        for rel, p in _pliki(dane / "jarvo" / "knowledge"):
            kategoria = ("szkice" if rel.startswith("skrzynka/") else
                         "wyciągi" if rel.startswith(("zrodla/rozmowy/", "zrodla/karty/")) else "notatki")
            if (odcisk := _odcisk(p)) is not None:
                m[kategoria][rel] = [odcisk, ""]
        for rel, _p in _pliki(dane / "jarvo" / "inbox"):
            m["pliki w inboxie"][rel] = ["", ""]
    except OSError as e:
        raise BladPrzyrostu(f"nie czytam danych: {e}", f"cannot read the data: {e}") from None
    return m


# ---------------------------------------------------------------- porównanie

def roznice(przed: Migawka, po: Migawka) -> dict[str, dict]:
    """{kategoria: {"nowe": [[klucz, opis]], "dopisane": [[klucz, opis]], "usuniete": liczba}}."""
    wynik = {}
    for kategoria, teraz in po.items():
        dawniej = przed.get(kategoria) or {}
        wynik[kategoria] = {
            "nowe": [[k, opis] for k, (_o, opis) in teraz.items() if k not in dawniej],
            "dopisane": [[k, opis] for k, (o, opis) in teraz.items() if k in dawniej and dawniej[k][0] != o],
            "usuniete": sum(k not in teraz for k in dawniej)}
    return wynik


def przybylo(r: dict[str, dict]) -> int:
    return sum(len(d["nowe"]) + len(d["dopisane"]) for d in r.values())


def opis(r: dict[str, dict], po: Migawka) -> str:
    en = angielski.jezyk() == "en"
    wiersze = []
    for kategoria, d in r.items():
        nazwa = KATEGORIE.get(kategoria, kategoria) if en else kategoria
        n, dop, us, razem = len(d["nowe"]), len(d["dopisane"]), d["usuniete"], len(po[kategoria])
        wiersze.append(f"{nazwa:<22} new {n:>4}  changed {dop:>4}  removed {us:>4}  now {razem}" if en else
                       f"{nazwa:<22} nowe {n:>4}  dopisane {dop:>4}  usunięte {us:>4}  razem teraz {razem}")
        wiersze += [f"    {znak} {klucz}{'  ' if tekst else ''}{tekst}"
                    for znak, lista in (("+", d["nowe"]), ("~", d["dopisane"])) for klucz, tekst in lista]
    n = przybylo(r)
    wiersze.append(_w_jezyku(f"PRZYBYŁO: {n}", f"ADDED: {n}") if n else
                   _w_jezyku("ZERO PRZYROSTU", "NOTHING ADDED"))
    return "\n".join(wiersze)


def pokaz(przed: Migawka, po: Migawka) -> None:
    print(opis(roznice(przed, po), po), flush=True)


def _z_pliku(p: str) -> Migawka:
    zle = BladPrzyrostu(f"{p} to nie jest migawka przyrostu", f"{p} is not a snapshot of this command")
    try:
        d = json.loads(Path(p).read_text(encoding="utf-8"))
    except OSError as e:
        raise BladPrzyrostu(f"nie czytam {p}: {e.strerror or e}", f"cannot read {p}: {e.strerror or e}") from None
    except ValueError:
        raise zle from None
    m = d.get("kategorie") if isinstance(d, dict) else None
    if not isinstance(m, dict) or not all(
            isinstance(poz, dict) and all(isinstance(w, list) and len(w) == 2 for w in poz.values())
            for poz in m.values()):
        raise zle
    return m


# ---------------------------------------------------------------- polecenie

def _polecenie(argv: list[str]) -> int:
    """Kod polecenia; zabite sygnałem ma kod 128 + sygnał, jak w powłoce."""
    try:
        kod = subprocess.call(argv)
    except OSError as e:
        raise BladPrzyrostu(f"nie uruchomiłem {argv[0]}: {e.strerror or e}",
                            f"could not start {argv[0]}: {e.strerror or e}") from None
    return 128 - kod if kod < 0 else kod


def _wykonaj(argv: list[str], u) -> int:
    opcje, polecenie = (argv[:argv.index("--")], argv[argv.index("--") + 1:]) if "--" in argv else (argv, None)
    dane, jako_json, reszta = u.dane, False, []
    i = iter(opcje)
    for a in i:
        if a in ("-h", "--help"):
            print(_w_jezyku(POMOC, POMOC_EN), end="")
            return 0
        if a == "--dane":
            dane = next(i, None)
            if dane is None:
                raise BladPrzyrostu("--dane: podaj katalog", "--dane: give a folder")
        elif a == "--json":
            jako_json = True
        elif a.startswith("-"):
            raise BladPrzyrostu(f"nieznana opcja {a}", f"unknown option {a}")
        else:
            reszta.append(a)
    dane, kod = Path(dane), 0
    if polecenie is None and reszta[:1] == ["zapisz"] and len(reszta) == 2:
        m = migawka(dane)
        przenosne.zapisz_atomowo(Path(reszta[1]), json.dumps({"wersja": WERSJA, "kategorie": m}, ensure_ascii=False),
                                 tryb=0o600)
        ile = sum(map(len, m.values()))
        print(_w_jezyku(f"{reszta[1]}: {ile} pozycji", f"{reszta[1]}: {ile} items"))
        return 0
    if polecenie is None and reszta[:1] == ["porownaj"] and len(reszta) in (2, 3):
        przed = _z_pliku(reszta[1])
        po = _z_pliku(reszta[2]) if len(reszta) == 3 else migawka(dane)
    elif polecenie and not reszta:
        przed = migawka(dane)
        kod = _polecenie(polecenie)
        po = migawka(dane)
    else:
        print(_w_jezyku(POMOC, POMOC_EN), end="", file=sys.stderr)
        return 2
    r = roznice(przed, po)
    print(json.dumps({"przybylo": przybylo(r), "kategorie": r}, ensure_ascii=False) if jako_json else opis(r, po))
    return kod or (PRZYROST if przybylo(r) else 0)


def uruchom(argv: list[str], u, _ot) -> int:
    try:
        return _wykonaj(argv, u)
    except BladPrzyrostu as e:
        print(f"przyrost: {e}", file=sys.stderr)
        return 2
