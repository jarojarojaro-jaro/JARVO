"""Obserwator plików silnika rozmów (docs/HQ.md „Rozmowy”): pętla co 1 s (co 0,5 s, gdy jakiś przebieg pracuje),
same `os.stat`, SQL tylko dla ścieżek, które się zmieniły. Etap 2:

- **state.db profili członków** (i `-wal`): (1) przedłużenie rodowodu: sesja potomna, której rodzic skończył się
  kompresją z rotacją, dostaje wiersz `sesje` (`kompresja`) i staje się `sesja_tip`; (2) nowe wiersze sesji członka
  (`max(id)` > `odczyt_id`) spoza naszej tury = `watek.os` (podpowiedź do pobrania osi); nieprzeczytane i podgląd
  (budzenie kanbana: „Karta „…” · zakończona”) tylko o wiadomości agenta wśród nich (`czytnik.wiadomosci_po`:
  odpowiedź kończąca turę bez `[SILENT]`, raport rutyny), nigdy o kroki narzędzi; wiersze naszej tury tego nie robią
  (pokazuje je żywy dymek, a koniec przebiegu sam podbija licznik o jeden);
  (3) kompresja w miejscu (zmiana liczby wierszy skompaktowanych) = `watek.os {pelny: true}` i notka systemu;
  (4) budzik dyspozytora (dzierżawa mogła się zwolnić, nasz wiersz mógł się pojawić).
- **agenci.json** = `agenci.zmiana`; **update.json** = `aktualizacja`.
- Co minutę ponowne przypięcie sesji członków w Hermesie (`sesje.przypieta = 0`), raz na dobę `sprzataj`
  (kosz po 30 dniach; sesje usuniętych wątków odpinane): osobnym zadaniem, najwyżej jednym naraz, żeby wolna brama
  nie zatrzymała patrzenia na pliki; `praca.json` przy każdej zmianie i co minutę.
- **Aktualizacja po pracy** („Zaktualizuj, gdy skończą”, docs/HQ.md „Aktualizacja”): przy meta
  `aktualizacja_po_pracy` w rozmowy.db plik `update-request` powstaje dopiero po 30 s bez pracy (N = 0 w praca.json);
  potem meta znika i idzie zdarzenie `aktualizacja`. Gdy aktualizacja już trwa, prośby nie piszemy.
- Nasz dopisek (`steer`) w state.db to nie „wiadomość spoza aplikacji”: Hermes zapisuje go jako wiersz `steer` owinięty
  znacznikiem, więc porównujemy całe linie tekstu z dopiskami członka w wątku, nie skrót.
Obserwator kanbana (karty wątku, decyzje), indeks sesji listy i spool przekazań przyjdą w etapach 4, 4b i 6.
Asyncio na pętli wątku silnika; testy: tests/test_silnik_rozmow.py.
"""

from __future__ import annotations

import asyncio
import contextlib
import hashlib
import json
import re
import sqlite3
import threading
import time
from pathlib import Path
from typing import Callable

PRZYPINANIE_S = 60.0
SPRZATANIE_S = 86400.0
PRACA_ODSWIEZ_S = 60.0
DZIERZAWY_S = 10.0
PO_PRACY_CISZA_S = 30.0
PODAGENCI_S = 15.0
PODAGENCI_OKNO_S = 86400.0
BUDZENIA_KANBANA_META = "kanban_budzenie_kursory"
BUDZENIA_PO_BLEDZIE_S = 10.0          # s przerwy w budzeniach kanbana po błędzie odczytu
DELEGACJA = re.compile(r"deleg_[0-9a-f]{6,32}")
KONCOWE_PODAGENTA = {"completed", "failed", "error", "interrupted", "cancelled", "timeout", "stopped"}
KONIEC_W_DZIENNIKU = re.compile(r"^\S+ final\s*\|\s*(?:end )?status=(\w+)", re.M)


def _koniec_z_dziennika(plik: Path) -> str:
    """Stan końcowy podagenta z jego dziennika (`final | status=…`, ostatnie 8 KiB); pusty napis, gdy go nie ma."""
    try:
        with open(plik, "rb") as f:
            f.seek(max(0, f.seek(0, 2) - 8192))
            tekst = f.read().decode("utf-8", errors="replace")
    except OSError:
        return ""
    stany = KONIEC_W_DZIENNIKU.findall(tekst)
    return stany[-1] if stany else ""


# postęp podagenta z jego dziennika (12.12 właściciel o liście podagentów: „to jest tragedia”: trzy wiersze z tym samym
# celem, bez śladu, co który robi): linie `HH:MM:SS rodzaj | treść`, plik tylko rośnie, więc czytamy od ostatniej pozycji
LINIA_PODAGENTA = re.compile(r"^\d{2}:\d{2}:\d{2} (\w+)\s*\| ?(.*)$")
WYWOLANIE_PODAGENTA = re.compile(r"^->\s*([\w.:-]+)\((.*)\)\s*$", re.S)
CZYNNOSC_MAKS = 160
WYNIK_PODAGENTA_MAKS = 600
SUROWE_MAKS = 4000                  # surowa czynność i wynik w pamięci: `utajnij` przed przycięciem (klucz nie zostaje
_DZIENNIKI_PODAGENTOW: dict[str, dict] = {}   # ucięty w pół, więc nie umyka wzorcom)
_DZIENNIKI_MAKS = 256
_DZIENNIKI_ZAMEK = threading.Lock()  # trasy liczą delegacje w kilku wątkach naraz


def _linia_podagenta(st: dict, linia: str) -> None:
    m = LINIA_PODAGENTA.match(linia)
    if not m:
        return
    rodzaj, tresc = m[1], " ".join(m[2].split())
    if rodzaj == "tool":
        st["narzedzia"] += 1
        w = WYWOLANIE_PODAGENTA.match(tresc)
        st["czynnosc"] = (f"{w[1]}: {w[2]}" if w else tresc.removeprefix("-> "))[:SUROWE_MAKS]
    elif rodzaj == "result":
        if re.match(r"^\S+ ERROR\b", tresc):
            st["bledy"] += 1
    elif rodzaj in ("think", "assistant") and tresc:
        st["czynnosc"] = tresc.replace("**", "")[:SUROWE_MAKS]
    elif rodzaj == "final":
        naglowek, _, podsumowanie = tresc.partition("summary:")
        czas = re.search(r"\bduration=(\d+(?:\.\d+)?)s\b", naglowek)
        if czas:
            st["czas_s"] = round(float(czas[1]), 1)
        if podsumowanie:
            st["wynik"] = podsumowanie.strip().replace("**", "")[:SUROWE_MAKS]


def postep_podagenta(dziennik: Path) -> dict:
    """{czynnosc, narzedzia, bledy, wynik, czas_s} z dziennika podagenta: ostatnie wywołanie narzędzia albo myśl,
    liczba wywołań i błędów narzędzi, podsumowanie i czas z linii `final`; czyta tylko nowe pełne linie."""
    klucz = str(dziennik)
    with _DZIENNIKI_ZAMEK:
        st = _DZIENNIKI_PODAGENTOW.get(klucz)
        try:
            s = dziennik.stat()
        except OSError:
            _DZIENNIKI_PODAGENTOW.pop(klucz, None)
            return {"czynnosc": "", "narzedzia": 0, "bledy": 0, "wynik": "", "czas_s": None}
        rozmiar = s.st_size
        if (st is None or st["ino"] != s.st_ino or rozmiar < st["rozmiar"]
                or rozmiar == st["rozmiar"] and s.st_mtime_ns != st["mtime"]):
            st = {"poz": 0, "czynnosc": "", "narzedzia": 0, "bledy": 0, "wynik": "", "czas_s": None}
        st.update(ino=s.st_ino, rozmiar=rozmiar, mtime=s.st_mtime_ns)
        if rozmiar > st["poz"]:
            try:
                with dziennik.open("rb") as f:
                    f.seek(st["poz"])
                    dane = f.read(rozmiar - st["poz"])
            except OSError:
                dane = b""
            koniec = dane.rfind(b"\n")
            if koniec >= 0:
                st["poz"] += koniec + 1
                for linia in dane[:koniec].decode("utf-8", errors="replace").replace("\r", "").split("\n"):
                    _linia_podagenta(st, linia)
        if klucz not in _DZIENNIKI_PODAGENTOW and len(_DZIENNIKI_PODAGENTOW) >= _DZIENNIKI_MAKS:
            _DZIENNIKI_PODAGENTOW.pop(next(iter(_DZIENNIKI_PODAGENTOW)), None)
        _DZIENNIKI_PODAGENTOW[klucz] = st
        return {k: st[k] for k in ("czynnosc", "narzedzia", "bledy", "wynik", "czas_s")}


def wyrozniki_celow(cele: list[str]) -> tuple[str, list[str]]:
    """Wspólny początek celów delegacji i to, czym każdy cel się od reszty różni (bez wspólnego początku i końca,
    po całych słowach, do CZYNNOSC_MAKS znaków); jeden cel albo identyczne: wyróżniki puste."""
    slowa = [c.split() for c in cele]
    if len(slowa) < 2:
        return "", [""] * len(slowa)
    krotszy = min(len(x) for x in slowa)
    przod = 0
    while przod < krotszy and len({x[przod] for x in slowa}) == 1:
        przod += 1
    tyl = 0
    while tyl < krotszy - przod and len({x[-1 - tyl] for x in slowa}) == 1:
        tyl += 1
    wyrozniki = [" ".join(x[przod:len(x) - tyl])[:CZYNNOSC_MAKS] for x in slowa]
    wspolny = " ".join(slowa[0][:przod])
    if tyl and any(wyrozniki):                        # wspólny koniec celów też należy do wspólnego celu
        wspolny = f"{wspolny} … {' '.join(slowa[0][len(slowa[0]) - tyl:])}".strip()
    return wspolny, wyrozniki


def _etykiety_delegacji(katalog: Path, cele_manifestu: list[str]) -> tuple[str, list[str]]:
    """Wspólny cel i wyróżniki: z pełnych celów `jarvo-cele.json` (wtyczka jarvo-sesje, hak po delegate_task), a gdy
    cele są takie same, z kontekstów; bez pliku z celów manifestu (ucięte przez Hermesa do 300 znaków)."""
    try:
        pelne = json.loads((katalog / "jarvo-cele.json").read_text(encoding="utf-8")).get("zadania") or []
    except (OSError, ValueError, AttributeError):
        pelne = []
    pelne = [x for x in pelne if isinstance(x, dict)]
    if len(pelne) != len(cele_manifestu):
        return wyrozniki_celow(cele_manifestu)
    wspolny, wyrozniki = wyrozniki_celow([str(x.get("cel") or "") for x in pelne])
    if not any(wyrozniki):
        wyrozniki = wyrozniki_celow([str(x.get("kontekst") or "") for x in pelne])[1]
    return wspolny, wyrozniki


def _start_manifestu(dane: dict) -> float | None:
    for k in ("started_at", "created_at"):
        if isinstance(dane.get(k), (int, float)) and not isinstance(dane.get(k), bool):
            return float(dane[k])
    try:                                              # Hermes: "started": "2026-12-12 14:57:57" (czas lokalny)
        return time.mktime(time.strptime(str(dane.get("started") or ""), "%Y-%m-%d %H:%M:%S"))
    except ValueError:
        return None


def stan_delegacji(katalog: Path, start_bramy: float | None = None) -> dict | None:
    """Manifest podagentów w tle (Hermes `cache/delegation/live/<id>/manifest.json`): {id, zadania [{nr, cel, stan}],
    gotowe, razem, koniec, przerwana, start, mtime}; None bez manifestu albo zadań. `nr` to `index` zadania (plik
    `task-<nr>.log`). Hermes nie dopisuje końca do manifestu, gdy restart bramy zabije podagentów (24.11 wgranie
    o 13:22 przerwało trzech, a panel pokazywał „0 z 3” bez końca), więc stan bierzemy też z dziennika zadania, a zadanie
    bez końca, którego ostatni zapis jest starszy niż start bramy (`<dane>/gateway.pid`), ma stan „interrupted”.
    `mtime` to ostatni zapis delegacji (manifest albo dziennik)."""
    plik = katalog / "manifest.json"
    try:
        dane = json.loads(plik.read_text(encoding="utf-8"))
        mtime = plik.stat().st_mtime
    except (OSError, ValueError):
        return None
    if not isinstance(dane, dict):
        return None
    if start_bramy is None:
        try:
            start_bramy = (katalog.parents[5] / "gateway.pid").stat().st_mtime    # <dane>/profiles/<a>/cache/delegation/live/<id>
        except (OSError, IndexError):
            start_bramy = 0.0
    zadania, przerwana = [], False
    for i, t in enumerate(dane.get("tasks") or []):
        if not isinstance(t, dict):
            continue
        nr = int(t["index"]) if str(t.get("index", "")).isdigit() else i
        stan = str(t.get("status") or "")
        dziennik = katalog / f"task-{nr}.log"
        with contextlib.suppress(OSError):
            mtime = max(mtime, dziennik.stat().st_mtime)
        if stan not in KONCOWE_PODAGENTA:
            stan = _koniec_z_dziennika(dziennik) or stan
        zadania.append({"nr": nr, "cel": str(t.get("goal") or "")[:300], "stan": stan, **postep_podagenta(dziennik)})
    if not zadania:
        return None
    if start_bramy > mtime and any(z["stan"] not in KONCOWE_PODAGENTA for z in zadania):
        przerwana = True                       # brama wstała po ostatnim zapisie: tych podagentów już nie ma
        for z in zadania:
            if z["stan"] not in KONCOWE_PODAGENTA:
                z["stan"] = "interrupted"
    przerwana = przerwana or any(z["stan"] == "interrupted" for z in zadania)
    gotowe = sum(z["stan"] in KONCOWE_PODAGENTA for z in zadania)
    start = _start_manifestu(dane)
    wspolny, wyrozniki = _etykiety_delegacji(katalog, [z["cel"] for z in zadania])
    for z, w in zip(zadania, wyrozniki):
        z["etykieta"] = w
    return {"id": str(dane.get("delegation_id") or katalog.name), "zadania": zadania, "gotowe": gotowe,
            "cel_wspolny": wspolny,
            "razem": len(zadania), "koniec": gotowe == len(zadania), "przerwana": przerwana, "start": start,
            "mtime": mtime, "katalog": str(katalog)}


def katalog_delegacji(home: Path | str, agent: str, did: str) -> Path | None:
    """Katalog `<dane>/profiles/<agent>/cache/delegation/live/<did>`; None dla złego id albo katalogu, który po
    rozwiązaniu dowiązań wychodzi poza `live` tego agenta."""
    if not DELEGACJA.fullmatch(did or "") or not re.fullmatch(r"[a-z0-9-]+", agent or ""):
        return None
    live = Path(home) / "profiles" / agent / "cache" / "delegation" / "live"
    k = live / did
    try:
        if k.resolve().parent != live.resolve():
            return None
    except OSError:
        return None
    return k


def delegacje_przebiegow(home: Path | str, przebiegi: list[dict], *,
                         utajnij: Callable[[str], str] = lambda t: t) -> list[dict]:
    """Podagenci w tle z kroków przebiegów (`deleg_…`) ze stanem z manifestów: [{id, agent, przebieg_id, start,
    gotowe, razem, koniec, zadania [{nr, cel, stan, koniec}]}] w kolejności przebiegów; bez manifestu = pominięta."""
    wynik, byly = [], set()
    for p in przebiegi:
        for did in sorted(set(DELEGACJA.findall(json.dumps(p.get("kroki") or [], ensure_ascii=False)))):
            if did in byly:
                continue
            byly.add(did)
            k = katalog_delegacji(home, p.get("agent") or "", did)
            d = stan_delegacji(k) if k is not None else None
            if d is None:
                continue
            wynik.append({"id": did, "agent": p["agent"], "przebieg_id": p["id"],
                          "start": d["start"] or p.get("utworzony_at"), "gotowe": d["gotowe"], "razem": d["razem"],
                          "koniec": d["koniec"], "mtime": d["mtime"], "cel_wspolny": utajnij(d["cel_wspolny"]),
                          "zadania": [{"nr": z["nr"], "cel": utajnij(z["cel"]), "stan": z["stan"],
                                       "koniec": z["stan"] in KONCOWE_PODAGENTA, "etykieta": utajnij(z["etykieta"]),
                                       "czynnosc": utajnij(z["czynnosc"])[:CZYNNOSC_MAKS], "narzedzia": z["narzedzia"],
                                       "bledy": z["bledy"], "wynik": utajnij(z["wynik"])[:WYNIK_PODAGENTA_MAKS],
                                       "czas_s": z["czas_s"]}
                                      for z in d["zadania"]]})
    return wynik


def ogon_dziennika(katalog: Path, nr: int, *, linie: int = 40, bajty: int = 65536) -> list[str] | None:
    """Ostatnie `linie` linii `task-<nr>.log` z katalogu delegacji (czytane tylko ostatnie `bajty`); None, gdy plik
    po rozwiązaniu dowiązań nie leży wprost w tym katalogu; [] bez pliku."""
    plik = katalog / f"task-{int(nr)}.log"
    try:
        if plik.resolve().parent != katalog.resolve():
            return None
        if not plik.is_file():
            return []
        with plik.open("rb") as f:
            f.seek(0, 2)
            rozmiar = f.tell()
            f.seek(max(0, rozmiar - bajty))
            dane = f.read()
    except OSError:
        return []
    tekst = dane.decode("utf-8", errors="replace").replace("\r\n", "\n")     # Windows: dziennik pisany z CRLF
    if rozmiar > bajty:                              # pierwsza linia urwana w środku
        tekst = tekst.split("\n", 1)[-1]
    return tekst.rstrip("\n").split("\n")[-linie:] if tekst.strip() else []


def tekst_budzenia_podagentow(d: dict) -> str:
    """Wiadomość, którą obserwator budzi agenta, gdy jego podagenci w tle skończyli albo restart bramy ich przerwał."""
    linie = [f"[podagenci] Delegacja {d['id']}: {d['gotowe']} z {d['razem']} skończonych."]
    linie += [f"- {z['cel'][:140]} ({z['stan']})" for z in d["zadania"]]
    linie += ["", f"Wyniki i dzienniki podagentów: {d['katalog']}/ (task-<n>.log, ostatnie linie to podsumowanie)."]
    if d.get("przerwana"):
        linie.append("Restart bramy przerwał podagentów oznaczonych interrupted: z dzienników ustal, co już zrobili, "
                     "przerwane części daj od nowa podagentom delegate_task i powiedz właścicielowi jednym zdaniem, "
                     "że praca była przerwana i ruszyła dalej.")
    else:
        linie.append("Sprawdź je i dokończ zadanie właściciela jednym raportem.")
    return "\n".join(linie)


def _zapisz_prosbe(plik: Path) -> None:
    plik.parent.mkdir(parents=True, exist_ok=True)
    tmp = plik.with_name(plik.name + ".tmp")
    tmp.write_text("update", encoding="utf-8")
    tmp.replace(plik)


def _syg(p: Path) -> tuple:
    out = []
    for q in (p, p.with_name(p.name + "-wal")):
        try:
            st = q.stat()
            out.append((st.st_mtime_ns, st.st_size))
        except OSError:
            out.append(None)
    return tuple(out)


class Obserwator:
    def __init__(self, *, db, czytnik, rejestr, hub, agenci, home: Path | str, jarvo_dir: Path | str, prace=None,
                 budzenia=None, scalanie=None, log: Callable[[str], None] | None = None,
                 zegar: Callable[[], float] = time.time, stan_aktualizacji: Callable[[], dict] | None = None):
        self.db, self.czytnik, self.rejestr, self.hub, self.agenci = db, czytnik, rejestr, hub, agenci
        self.prace, self.budzenia, self.scalanie = prace, budzenia, scalanie
        self.home, self.jarvo_dir = Path(home), Path(jarvo_dir)
        self.log = log or (lambda _m: None)
        self.zegar = zegar
        self.stan_aktualizacji = stan_aktualizacji or (lambda: {})
        self.pliki = {"agenci": self.jarvo_dir / "state" / "agenci.json",
                      "aktualizacja": self.jarvo_dir / "state" / "update.json",
                      "kanban": self.home / "kanban.db"}
        self.praca_json = self.jarvo_dir / "state" / "praca.json"
        self._syg_plikow: dict[str, tuple] = {k: _syg(v) for k, v in self.pliki.items()}
        self._syg_profili: dict[str, tuple] = {}
        self._czlonkowie: dict[tuple, dict] = {}
        self._karty: list[dict] = []
        self._karty_syg: tuple | None = None
        self._dzierzawy: list[dict] = []
        self._dzierzawy_at = 0.0
        self._praca: tuple | None = None
        self._praca_at = 0.0
        self._zero_od: float | None = None
        self.ostatnia_praca: dict = {"aktywne": 0, "opis": []}
        self._przypinanie_at = 0.0
        self._porzadki: asyncio.Task | None = None
        self.cykl_ms = 0
        self.bledy = 0
        self._podagenci_at = 0.0
        self._obudzone: set[tuple[str, str]] = set()
        self._budzenia_syg: tuple | None = None
        self._budzenia_ponow_at = 0.0
        self._budzenia_blad_do = 0.0
        self._sesje_wersja: tuple | None = None
        self._sesje_lista: list[dict] = []
        self._sesje_grupy: dict[str, dict[tuple, list[str]]] = {}
        self._sesje_nasze: set[tuple[str, str]] = set()

    # ------------------------------------------------------------------------------------------- pętla
    async def petla(self) -> None:
        while True:
            t0 = time.monotonic()
            try:
                await self.cykl()
            except asyncio.CancelledError:
                raise
            except Exception as exc:
                self.bledy += 1
                self.log(f"jarvo-hq: obserwator: {type(exc).__name__}")
            self.cykl_ms = int((time.monotonic() - t0) * 1000)
            await asyncio.sleep(0.5 if self.rejestr.aktywne_liczba() else 1.0)

    async def cykl(self) -> None:
        teraz = self.zegar()
        zmienione_profile = await self._profile()
        for nazwa, typ in (("agenci", "agenci.zmiana"), ("aktualizacja", "aktualizacja")):
            s = _syg(self.pliki[nazwa])
            if s != self._syg_plikow.get(nazwa):
                self._syg_plikow[nazwa] = s
                self.hub.nadaj(typ, self.stan_aktualizacji() if nazwa == "aktualizacja" else {})
        await self._praca_floty(teraz, bool(zmienione_profile))
        if teraz >= self._budzenia_blad_do:
            try:
                await self._budzenia_kanbana(teraz)
            except (sqlite3.Error, OSError, ValueError) as exc:
                self.bledy += 1
                self._budzenia_blad_do = teraz + BUDZENIA_PO_BLEDZIE_S   # trwały błąd nie zalewa logu co obieg
                self.log(f"jarvo-hq: budzenia kanbana, ponowię odczyt za {BUDZENIA_PO_BLEDZIE_S:.0f} s: "
                         f"{type(exc).__name__}")
        await self._podagenci(teraz)
        if teraz - self._przypinanie_at >= PRZYPINANIE_S and (self._porzadki is None or self._porzadki.done()):
            # osobne zadanie (najwyżej jedno naraz): wolna brama (do 15 s na wywołanie) nie zatrzymuje patrzenia na pliki
            self._przypinanie_at = teraz
            self._porzadki = asyncio.get_running_loop().create_task(self._porzadki_co_minute(teraz))

    async def _porzadki_co_minute(self, teraz: float) -> None:
        try:
            await self._przypnij()
            await self._sprzataj(teraz)
        except asyncio.CancelledError:
            raise
        except Exception as exc:
            self.bledy += 1
            self.log(f"jarvo-hq: obserwator, przypinanie i sprzątanie: {type(exc).__name__}")

    # ------------------------------------------------------------------------------------------- budzenia kanbana
    def _wczytaj_kursory_kanbana(self) -> dict[str, int]:
        surowe = json.loads(self.db.meta(BUDZENIA_KANBANA_META) or "{}")
        if not isinstance(surowe, dict) or any(type(v) is not int or v < 0 for v in surowe.values()):
            raise ValueError("Nieprawidłowe kursory budzenia kanbana")
        return surowe

    def _rozstrzygnij_sesje_budzenia(self, agent: str, chat_id: str) -> tuple[str, str, str] | None:
        """(watek_id, agent, rola) dla sesji `api_server` z `kanban_notify_subs`, albo None."""
        if agent:
            para = self.db.watek_sesji(agent, chat_id)
            if para is not None:
                return para[0], agent, para[1]
        for s in self._sesje_czlonkow():
            if s.get("sesja_id") == chat_id and s.get("watek_id"):
                return str(s["watek_id"]), str(s["agent"]), str(s.get("rola") or "rozmowa")
        return None

    async def _budzenia_kanbana(self, teraz: float) -> None:
        """12.12: zdarzenia kanbana subskrybowane przez sesje `api_server` rozmów panelu idą przez panel HQ jako jego
        przebieg (wybrany model rozmowy, widoczny z przyciskiem Stop, pierwszeństwo wiadomości właściciela, Reactor)."""
        if self.budzenia is None or not hasattr(self.budzenia, "zbierz_budzenia"):
            return
        s = _syg(self.pliki["kanban"])
        if not any(s) or (s == self._budzenia_syg and teraz < self._budzenia_ponow_at):
            return
        self._budzenia_syg = None
        kursory = self._wczytaj_kursory_kanbana()
        do_budzenia = await asyncio.to_thread(self.budzenia.zbierz_budzenia, self.pliki["kanban"], kursory)
        ponow_at = float("inf")
        for b in do_budzenia:
            klucz, numer = b["klucz"], int(b["kursor"])
            if numer <= kursory.get(klucz, 0):
                continue
            cel = self._rozstrzygnij_sesje_budzenia(b.get("agent") or "", b.get("chat_id") or "")
            if cel is None:
                ponow_at = teraz + 30
                continue
            wid, agent, rola = cel
            watek = self.db.watek(wid)
            kursor = (BUDZENIA_KANBANA_META, klucz, numer)
            kursory[klucz] = numer
            if watek is None or watek.get("usuniety_at") or watek.get("usuwanie"):
                self.db.pomin_budzenie(*kursor)
                continue
            self.rejestr.zlec(
                watek_id=wid,
                wpis_id=None,
                agent=agent,
                rola=rola,
                zrodlo="system",
                lancuch_id=f"kanban:{b['board']}:{b['task_id']}:{b['kursor']}",
                lancuch_zrodlo="budzenie",
                kursor_budzenia=kursor,
                prosba=b["tekst"],
                tekst=b["tekst"],
            )
            self.log(f"jarvo-hq: budzenie kanbana {b['task_id']} ({','.join(b['zdarzenia'])}) → {agent} w {wid}")
        self._budzenia_syg = s
        self._budzenia_ponow_at = ponow_at

    # ------------------------------------------------------------------------------------------- podagenci w tle
    async def _podagenci(self, teraz: float) -> None:
        """24.11: Jarvo dał pracę 3 podagentom `delegate_task` i skończył turę; Hermes przez api_server zapisuje ich
        wynik bez budzenia modelu, więc agent nie wracał. Gdy wszyscy podagenci delegacji z kroków zakończonego
        przebiegu skończą, a agent w tym wątku nie pracował od tej chwili, zlecamy mu turę systemu z ich wynikiem."""
        if teraz - self._podagenci_at < PODAGENCI_S or not hasattr(self.db, "przebiegi_z_podagentami"):
            return
        self._podagenci_at = teraz
        for p in self.db.przebiegi_z_podagentami(teraz - PODAGENCI_OKNO_S):
            if p.get("stop_lokalny") or p.get("stan") in ("zatrzymane", "anulowane"):
                continue
            for did in sorted(set(DELEGACJA.findall(json.dumps(p.get("kroki") or [], ensure_ascii=False)))):
                cel = (p["agent"], did)
                if cel in self._obudzone:
                    continue
                d = stan_delegacji(self.home / "profiles" / p["agent"] / "cache" / "delegation" / "live" / did)
                if d is None or not d["koniec"]:
                    continue
                if any(q["agent"] == p["agent"] and q["id"] != p["id"]
                       and float(q.get("utworzony_at") or 0) >= d["mtime"]
                       and q.get("zrodlo") != "system"
                       and q.get("stan") not in ("blad", "przerwane", "zgubione")
                       for q in self.db.przebiegi_watku(p["watek_id"])):
                    self._obudzone.add(cel)
                    continue
                wid = p["watek_id"]
                tekst = (f"Podagenci przerwani restartem: {d['gotowe']} z {d['razem']} skończonych"
                         if d["przerwana"] else f"Podagenci skończyli: {d['gotowe']} z {d['razem']}")
                prosba = tekst_budzenia_podagentow(d)
                nowe = []
                with self.db.zapis_wysylki():
                    w = self.db.dodaj_wpis(wid, rodzaj="system", klucz=f"podagenci:{p['agent']}:{did}",
                                           tekst=tekst, dane={"typ": "podagenci", "agent": p["agent"], "delegacja": did})
                    if not w.get("powtorzony"):
                        self.rejestr.zlec(watek_id=wid, wpis_id=w["id"], agent=p["agent"], zrodlo="system",
                                          prosba=prosba, lancuch_id=p.get("lancuch_id"), po_zapisie=nowe)
                self._obudzone.add(cel)
                if w.get("powtorzony"):
                    continue
                self.hub.nadaj("watek.wpis", {"watek_id": wid, "wpis": w}, watek_id=wid)
                self.rejestr.oglos_zlecenia(wid, nowe)
                self.log(f"jarvo-hq: podagenci {did} skończyli: budzę {p['agent']} w {p['watek_id']}")

    # ------------------------------------------------------------------------------------------- profile
    def _sesje_czlonkow(self) -> list[dict]:
        """Sesje członków z pamięci, odświeżane tylko po zmianie `rozmowy.db` (`wersja_danych`)."""
        wersja = self.db.wersja_danych() if hasattr(self.db, "wersja_danych") else None
        if wersja is not None and wersja == self._sesje_wersja:
            return self._sesje_lista
        lista = self.db.sesje_czlonkow()
        grupy: dict[str, dict[tuple, list[str]]] = {}
        nasze: set[tuple[str, str]] = set()
        for s in lista:
            nasze.add((s["agent"], s["sesja_id"]))
            if s.get("watek_id"):
                grupy.setdefault(s["agent"], {}).setdefault((s["watek_id"], s["rola"]), []).append(s["sesja_id"])
        self._sesje_lista = lista
        self._sesje_grupy = grupy
        self._sesje_nasze = nasze
        self._sesje_wersja = wersja
        return lista

    async def _profile(self) -> set[str]:
        """Profile członków z nową sygnaturą state.db; dla każdego rodowody, nowe wiersze i kompresje."""
        self._sesje_czlonkow()
        zmienione = set()
        for agent, czlonkowie in list(self._sesje_grupy.items()):
            try:
                sciezka = self.czytnik.state_db(agent)
            except ValueError:
                continue
            s = _syg(sciezka)
            if s == self._syg_profili.get(agent):
                continue
            self._syg_profili[agent] = s
            zmienione.add(agent)
            await self._czlonkowie_profilu(agent, czlonkowie)
            self.rejestr.zmiana_stanu(agent)
        return zmienione

    def _blad_czlonka(self, agent: str, wid: str, exc: BaseException) -> None:
        self.bledy += 1
        self.log(f"jarvo-hq: obserwator {agent}/{wid}: {type(exc).__name__}")

    @staticmethod
    def _kazdy(fn: Callable, agent: str, rodowody: list[list[str]]) -> list:
        """`fn(agent, rodowód)` dla każdego rodowodu w jednym wątku tła (wynik albo wyjątek na pozycji)."""
        out = []
        for r in rodowody:
            try:
                out.append(fn(agent, r))
            except Exception as exc:
                out.append(exc)
        return out

    async def _czlonkowie_profilu(self, agent: str, czlonkowie: dict[tuple, list[str]]) -> None:
        """Wszyscy członkowie profilu po zmianie jego state.db: zapytania o kompresje i znaki wodne idą w dwóch
        wątkach tła na cały profil (a nie dwa na członka), połączenia z puli czytnika. Błąd członka pomija tylko jego."""
        lista = list(czlonkowie.items())
        dzieci = await asyncio.to_thread(self._kazdy, self.czytnik.dzieci_kompresji, agent, [r for _k, r in lista])
        rodowody: list[tuple[str, str, list[str]]] = []
        for ((wid, rola), rodowod), d in zip(lista, dzieci):
            if isinstance(d, Exception):
                self._blad_czlonka(agent, wid, d)
                continue
            try:
                rodowody.append((wid, rola, self._przedluz(agent, wid, rola, rodowod, d)))
            except Exception as exc:
                self._blad_czlonka(agent, wid, exc)
        stany = await asyncio.to_thread(self._kazdy, self.czytnik.stan_sesji, agent, [r for _w, _r, r in rodowody])
        for (wid, rola, rodowod), st in zip(rodowody, stany):
            if isinstance(st, Exception):
                self._blad_czlonka(agent, wid, st)
                continue
            try:
                await self._czlonek(agent, wid, rola, rodowod, st)
            except asyncio.CancelledError:
                raise
            except Exception as exc:
                self._blad_czlonka(agent, wid, exc)

    def _przedluz(self, agent: str, wid: str, rola: str, rodowod: list[str], dzieci: list[tuple[str, str]]) -> list[str]:
        """Rodowód przedłużony o sesje potomne po kompresji z rotacją (wiersz `sesje`, notka systemu)."""
        znane = set(rodowod)
        for dziecko, rodzic in dzieci:
            if dziecko in znane:
                continue
            try:
                self.db.ustaw_sesje(wid, agent, dziecko, rola=rola, powod="kompresja", rodzic=rodzic)
            except ValueError:
                continue
            znane.add(dziecko)
            rodowod = rodowod + [dziecko]
            self.log(f"jarvo-hq: wątek {wid}: rodowód {agent} przedłużony po kompresji")
            self._notka_kompresji(wid, agent)
        return rodowod

    async def _czlonek(self, agent: str, wid: str, rola: str, rodowod: list[str], st: dict) -> None:
        klucz = (wid, agent, rola)
        poprzedni = self._czlonkowie.get(klucz)
        self._czlonkowie[klucz] = st
        czl = self.db.czlonek(wid, agent, rola) or {}
        odczyt = int(czl.get("odczyt_id") or 0)
        if st["max_id"] > odczyt:
            tresc, rodzaj = await asyncio.to_thread(self.czytnik.ostatni_uzytkownika, agent, rodowod)
            if not self._nasza_tura(wid, agent, rola, tresc, rodzaj):
                nowe = await asyncio.to_thread(self.czytnik.wiadomosci_po, agent, rodowod, odczyt)
                self._nowe_wiersze(wid, agent, rola, tresc, self._wiadomosci(nowe))
            self.db.zmien_czlonka(wid, agent, rola, odczyt_id=st["max_id"])
        if poprzedni is not None and st["skompaktowane"] != poprzedni["skompaktowane"]:
            self.hub.nadaj("watek.os", {"watek_id": wid, "agent": agent, "pelny": True}, watek_id=wid)
            if st["skompaktowane"] > poprzedni["skompaktowane"]:
                self._notka_kompresji(wid, agent)

    def _nasza_tura(self, wid: str, agent: str, rola: str, tresc: str, rodzaj: str = "") -> bool:
        """Najnowszy wiersz użytkownika rodowodu należy do naszego przebiegu (jego wiersze pokazuje żywy dymek,
        a koniec przebiegu sam podbija wątek). Wiersz `steer` jest nasz, gdy niesie (całymi liniami) tekst któregoś
        naszego dopisku tego członka: Hermes owija go znacznikiem, więc skrót `payload_sha` nie pasuje."""
        if not tresc:
            return True
        przebiegi = self.db.przebiegi_watku(wid)
        # Dopisek trafia do profilu tury docelowej, sam nie przechodzi wyboru trybu.
        cele = {p["id"]: p for p in przebiegi} if any(p.get("dopisany_do") for p in przebiegi) else {}
        przebiegi = [p for p in przebiegi if (p.get("rola") or "rozmowa") == rola
                     and self.rejestr._profil_bramy(cele.get(p.get("dopisany_do"), p)) == agent]
        # dopisek z końca tury Hermes puszcza jako następną zwykłym wierszem, bez rodzaju `steer`
        dopisek = rodzaj == "steer" or self.czytnik.tekst_steera(tresc) != tresc.strip()
        if dopisek and any(p.get("dopisany_do") and self.czytnik.dopisek_w_steerze(
                tresc, (p.get("payload") or {}).get("prosba") or "") for p in przebiegi):
            return True
        sha = hashlib.sha256(tresc.encode("utf-8", "surrogatepass")).hexdigest()
        return any(p.get("payload_sha") == sha for p in przebiegi)

    def _wiadomosci(self, nowe: list[tuple[str, str]]) -> int:
        """Ile nowych wierszy to wiadomości agenta dla właściciela: odpowiedź kończąca turę (bez samej ciszy
        `[SILENT]`) albo raport rutyny; kroki narzędzi, wiadomość właściciela spoza panelu i budzenie nie."""
        n = 0
        for rola, tekst in nowe:
            if rola == "assistant":
                n += bool(self.scalanie.bez_ciszy(tekst) if self.scalanie else tekst)
            elif self.budzenia and self.budzenia.rutyna(tekst):
                n += 1
        return n

    def _nowe_wiersze(self, wid: str, agent: str, rola: str, tresc: str, wiadomosci: int) -> None:
        """Nowe wiersze spoza naszej tury: zawsze podpowiedź osi (kroki widać na żywo); aktywność, podgląd
        i nieprzeczytane tylko o `wiadomosci` (tura z dwudziestoma krokami = jedna odpowiedź = 1)."""
        self.hub.nadaj("watek.os", {"watek_id": wid, "agent": agent}, watek_id=wid)
        if rola == "nadzor" or wiadomosci <= 0:
            return
        b = self.budzenia.parsuj(tresc) if self.budzenia else None
        r = self.budzenia.rutyna(tresc) if self.budzenia and not b else None
        nazwy = self.agenci.nazwy_wyswietlane()
        if b:
            podglad = f"Karta „{b['tytul']}” · {nazwy.get(b['wykonawca'], b['wykonawca'])} · {b['status_pl']}"
        elif r:                                      # raport rutyny wpisany przez Hermesa do sesji tematu
            podglad = f"{nazwy.get(agent, agent)} · {r['nazwa']}: {' '.join(r['tekst'].split())[:120]}"
        else:
            podglad = f"{nazwy.get(agent, agent)}: wiadomość spoza aplikacji"
        otwarty = wid in self.hub.subskrybowane_watki()
        w = self.db.aktywnosc(wid, at=self.zegar(), podglad=podglad, nieprzeczytane_plus=0 if otwarty else wiadomosci)
        if w:
            self.hub.nadaj("watek.zmiana", {"watek": {k: w.get(k) for k in (
                "id", "tytul", "przypiety", "archiwum", "usuniety_at", "rodzaj", "kanal", "czlonkowie", "ostatni_agenci",
                "aktywnosc_at", "nieprzeczytane", "status", "podglad", "koordynator")}
                | ({"proba": True, "usuniety_at": None} if w.get("proba") else {})})

    def _notka_kompresji(self, wid: str, agent: str) -> None:
        w = self.db.dodaj_wpis(wid, rodzaj="system", tekst="Streszczenie wcześniejszej rozmowy",
                               dane={"typ": "kompresja", "agent": agent})
        self.hub.nadaj("watek.wpis", {"watek_id": wid, "wpis": w}, watek_id=wid)

    # ------------------------------------------------------------------------------------------- praca floty
    async def _praca_floty(self, teraz: float, zmiana_profili: bool) -> None:
        if self.prace is None:
            return
        s = _syg(self.pliki["kanban"])
        if s != self._karty_syg:
            self._karty_syg = s
            self._karty = await asyncio.to_thread(self.prace.karty_w_toku, self.pliki["kanban"])
        if zmiana_profili or teraz - self._dzierzawy_at >= DZIERZAWY_S:
            self._dzierzawy_at = teraz
            self._sesje_czlonkow()
            nasze = self._sesje_nasze
            obce = []
            for agent in self.agenci.nazwy():
                for d in await asyncio.to_thread(self.czytnik.dzierzawy_profilu, agent, teraz):
                    if (agent, d["sesja_id"]) not in nasze:
                        obce.append({"agent": agent, "platforma": d["platforma"]})
            self._dzierzawy = obce
        aktywne = [p for p in self.db.przebiegi_aktywne()
                   if p["stan"] in ("wysylanie", "przyjety", "pracuje", "czeka_na_ture", "czeka_na_zgode", "zatrzymywanie")]
        dane = self.prace.praca(aktywne, self._karty, self._dzierzawy, nazwy=self.agenci.nazwy_wyswietlane(), teraz=teraz)
        klucz = (dane["aktywne"], tuple(dane["opis"]))
        if klucz != self._praca or teraz - self._praca_at >= PRACA_ODSWIEZ_S:
            self._praca, self._praca_at = klucz, teraz
            try:
                await asyncio.to_thread(self.prace.zapisz, self.praca_json, dane)
            except OSError as exc:
                self.log(f"jarvo-hq: praca.json: {type(exc).__name__}")
        self.ostatnia_praca = dane
        await self._aktualizacja_po_pracy(teraz, int(dane["aktywne"]))

    async def _aktualizacja_po_pracy(self, teraz: float, aktywne: int) -> None:
        if not self.db.meta("aktualizacja_po_pracy"):
            self._zero_od = None
            return
        if aktywne:
            self._zero_od = None
            return
        if self._zero_od is None:
            self._zero_od = teraz
        if teraz - self._zero_od < PO_PRACY_CISZA_S:
            return
        self._zero_od = None
        stan = self.stan_aktualizacji() or {}
        if stan.get("state") != "updating":
            prosba = self.jarvo_dir / "state" / "update-request"
            try:
                await asyncio.to_thread(_zapisz_prosbe, prosba)
            except OSError as exc:
                self.log(f"jarvo-hq: aktualizacja po pracy: {type(exc).__name__}")
                return
            self.log("jarvo-hq: aktualizacja po pracy: prośba zapisana (30 s bez pracy)")
        self.db.usun_meta("aktualizacja_po_pracy")
        self.hub.nadaj("aktualizacja", self.stan_aktualizacji() or {})

    # ------------------------------------------------------------------------------------------- przypinanie, sprzątanie
    async def _przypnij(self) -> None:
        for s in self._sesje_czlonkow():
            if not s.get("przypieta") and s.get("watek_id"):
                await self.rejestr.przypnij(s["agent"], s["sesja_id"])

    async def _sprzataj(self, teraz: float) -> None:
        ostatnie = float(self.db.meta("sprzatanie_at", "0") or 0)
        if teraz - ostatnie < SPRZATANIE_S:
            return
        self.db.ustaw_meta("sprzatanie_at", repr(teraz))
        wynik = self.db.sprzataj()
        for s in wynik.get("do_odpiecia", []):
            try:
                await self.rejestr.brama.zmien_sesje(s["agent"], s["sesja_id"], pinned=False)
                self.db.ustaw_przypieta(s["agent"], s["sesja_id"], False)
            except Exception as exc:
                self.log(f"jarvo-hq: odpięcie sesji {s['agent']}: {type(exc).__name__}")
        if wynik.get("usuniete") or wynik.get("payload_wyzerowane"):
            self.log(f"jarvo-hq: sprzątanie: wątki {len(wynik['usuniete'])}, treści {wynik['payload_wyzerowane']}")

    def zdrowie(self) -> dict:
        return {"cykl_ms": self.cykl_ms, "bledy": self.bledy}
