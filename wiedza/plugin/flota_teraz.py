"""Blok „Teraz we flocie” przed turą agenta (hak `pre_llm_call` wtyczki jarvo-wiedza, docs/HQ.md „Oś floty”).

28.11 test OLX i SMS Jarva stukały naraz w telefon `first` i zgubiły się oba (dwie sesje tego samego profilu `jarvo`):
agent przed każdą turą widzi INNE zadania w toku (innych agentów i swoje z innej rozmowy albo karty, rozróżnione
kluczem zadania jak zgody/plugin `_klucz_zadania`) i zajęte urządzenia, z osi floty `<stan>/os-floty.db` (zbiera ją
panel) i `<korzeń>/../stan/telefon-zadania.json` (strażnik telefonu zgód). Bez promptów i wyników, ≤ MAKS_LINII
linii; nic innego w toku i wolne urządzenia = brak bloku. Tylko odczyt (sqlite `mode=ro`), koszt rzędu 1 ms.
Gdy serwer jest zajęty, dochodzą dwie linie z obrazu panelu (`<stan>/flota-teraz.json`, hq/plugin/flota_obraz.py): kto
go zajmuje, gdzie jest miejsce i że ciężka praca zaczyna się od `jarvo flota miejsce`. Blok jest w języku właściciela.
"""
from __future__ import annotations

import json
import re
import sqlite3
import time
from pathlib import Path
from typing import Optional

MAKS_LINII = 12                      # razem z nagłówkiem
TYTUL_MAKS = 80
OKNO_S = 24 * 3600                   # wpis „w toku” starszy niż doba to raczej zgubiony koniec, nie praca teraz
ZAJETY_S = 600.0                     # jak zgody/plugin _ZAJETY_S
NAGLOWEK = "Teraz we flocie (inne zadania; zajętego urządzenia nie dotykaj):"
NAGLOWEK_EN = "The fleet right now (other tasks; do not touch a busy device):"
TWOJE = {"sesja": "twoja inna rozmowa", "karta": "twoja karta"}
TWOJE_EN = {"sesja": "your other conversation", "karta": "your card"}
OBRAZ_S = 60.0                       # starszy obraz panelu nic już nie mówi o zajętości serwera
SWIEZE_ZDALNE_S = 300.0              # jak flota_miejsce: pomiar maszyny starzeje się niezależnie od obrazu panelu


def _angielski(skarbiec: Path) -> bool:
    """Język z tego samego skarbca, z którego agent bierze przypomnienia."""
    try:
        profil = (skarbiec / "user" / "USER.md").read_text(encoding="utf-8", errors="replace")
    except OSError:
        return False
    return bool(re.search(r"^[ \t]*-?[ \t]*(?:Język|Language):[ \t]*(?:angielski|english|en)\b",
                          profil[:20000].replace("**", ""), re.I | re.M))


def _godz(ts) -> str:
    return time.strftime("%H:%M", time.localtime(float(ts)))


def _tytul(t: str) -> str:
    t = " ".join(str(t or "").split())
    return t if len(t) <= TYTUL_MAKS else t[:TYTUL_MAKS - 1].rstrip() + "…"


def w_toku(baza: Path, wlasne: set[str], teraz: float) -> list[dict]:
    """Wpisy w toku i z pytaniem poza zadaniami o kluczach `wlasne` (od najstarszego startu)."""
    if not baza.is_file():
        return []
    conn = sqlite3.connect(baza.resolve().as_uri() + "?mode=ro", uri=True, timeout=0.5)
    try:
        conn.row_factory = sqlite3.Row
        wiersze = [dict(r) for r in conn.execute(
            "SELECT id, agent, tytul, stan, start_at, zasoby, klucz FROM zadania WHERE stan IN ('w_toku', 'pytanie') "
            "AND COALESCE(start_at, zmieniono_at) >= ? ORDER BY start_at", (teraz - OKNO_S,))]
    finally:
        conn.close()
    return [w for w in wiersze if not w["klucz"] or w["klucz"] not in wlasne][:MAKS_LINII]


def zajete(telefony: Path, wlasne: set[str], teraz: float) -> dict[str, tuple[str, float]]:
    """Urządzenie → (klucz zadania, czas ostatniego kroku) z krokiem innego zadania w ostatnich ZAJETY_S s."""
    try:
        dane = json.loads(telefony.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return {}
    out = {}
    for nazwa, z in (dane.items() if isinstance(dane, dict) else ()):
        if not isinstance(z, dict) or str(z.get("klucz") or "") in wlasne:
            continue
        try:
            t = float(z.get("t") or 0)
        except (TypeError, ValueError):
            continue
        if 0 <= teraz - t < ZAJETY_S:
            out["pulpit" if nazwa == "pulpit" else f"telefon:{nazwa}"] = (str(z.get("klucz") or ""), t)
    return out


def _liczba(x) -> float:
    return float(x) if isinstance(x, (int, float)) and not isinstance(x, bool) else 0.0


def maszyna(obraz: Path, wlasne: set[str], teraz: float, en: bool = False) -> str:
    """Dwie linie o serwerze, tylko gdy jest zajęty: kto go zajmuje, gdzie jest miejsce i że ciężka praca najpierw pyta.
    Wolny serwer, brak obrazu albo stary obraz = ""."""
    try:
        d = json.loads(obraz.read_text(encoding="utf-8"))
        maszyny, prace = ([x for x in d.get(k) or [] if isinstance(x, dict)] for k in ("maszyny", "prace"))
    except (OSError, ValueError, AttributeError, TypeError):
        return ""
    s = next((m for m in maszyny if m.get("id") == "serwer"), None)
    if s is None or s.get("stan") in (None, "wolna") or not 0 <= teraz - _liczba(d.get("at")) < OBRAZ_S:
        return ""
    rdzenie = max(1.0, _liczba(s.get("rdzenie")))
    inne = sorted((p for p in prace if p.get("rodzaj") not in ("tlo", "system") and _liczba(p.get("cpu")) >= 0.2
                   and not wlasne & {p.get("id"), *(p.get("klucze") or ())}), key=lambda p: -_liczba(p.get("cpu")))
    kto = ", ".join(f"{p.get('nazwa') or '?'} {_liczba(p.get('cpu')) / rdzenie * 100:.0f}%" for p in inne[:3])

    def wolna(m):
        if m.get("ciezka") is not True or m.get("kto") or m.get("zarezerwowana") or _liczba(m.get("rdzenie")) <= 0:
            return False
        at = _liczba(m.get("pomiar_at"))
        if not at or not 0 <= teraz - at < SWIEZE_ZDALNE_S:
            return False
        cpu = m.get("zajete")
        return m.get("stan") == "spi" or (m.get("stan") == "wolna" and type(cpu) in (int, float) and 0 <= cpu < m["rdzenie"])

    wolne = ", ".join(str(m.get("nazwa") or m.get("id")) for m in maszyny if wolna(m))
    zajete = f"{(_liczba(s.get('zajete')) + _liczba(s.get('zabrane'))) / rdzenie * 100:.0f}%"
    if en:
        return (f"The server is {zajete} busy" + (f": {kto}" if kto else "") + (f". Free machines: {wolne}" if wolne else "")
                + ".\nStart builds, tests and renders with `jarvo flota miejsce --opis \"what\" -- command`: it runs when "
                "there is room, and otherwise says who is working and where to go.")
    return (f"Serwer zajęty w {zajete}" + (f": {kto}" if kto else "") + (f". Wolne maszyny: {wolne}" if wolne else "")
            + ".\nBudowę, testy i render zaczynaj przez `jarvo flota miejsce --opis \"co\" -- polecenie`: ruszy, gdy jest "
            "miejsce, a gdy nie ma, powie, kto pracuje i dokąd iść.")


def blok(baza: Path, telefony: Path, profil: str, wlasne: set[str], teraz: Optional[float] = None, *,
         skarbiec: Path | None = None) -> str:
    """Tekst bloku albo "" (nic innego w toku, urządzenia i serwer wolne). `wlasne`: klucze bieżącego zadania
    (`sesja:<session_id>`, `karta:<task_id>`); wpis tego samego profilu z innym kluczem dostaje dopisek."""
    teraz = time.time() if teraz is None else teraz
    en = _angielski(skarbiec or baza.parent.parent / "knowledge")
    zadania = w_toku(baza, wlasne, teraz)
    urzadzenia = zajete(telefony, wlasne, teraz)
    linie = []
    for z in zadania:
        try:
            zasoby = [x for x in json.loads(z.get("zasoby") or "[]") if isinstance(x, str)]
        except ValueError:
            zasoby = []
        for x, (klucz, _t) in list(urzadzenia.items()):
            if x in zasoby or (z["klucz"] and klucz == z["klucz"]):
                urzadzenia.pop(x)
                if x not in zasoby:
                    zasoby.append(x)
        kto = z["agent"]
        if kto == profil:
            moje, inne = (TWOJE_EN, "your other task") if en else (TWOJE, "twoje inne zadanie")
            kto += f" ({moje.get(str(z['klucz'] or '').partition(':')[0], inne)})"
        pyta = (" (waiting for an answer)" if en else " (czeka na odpowiedź)") if z["stan"] == "pytanie" else ""
        czesci = [kto, _tytul(z["tytul"]) + pyta,
                  f"{'since' if en else 'od'} {_godz(z['start_at'])}" if z.get("start_at") else ""]
        linie.append(" · ".join(x for x in (*czesci, ", ".join(zasoby)) if x))
    for zasob, (klucz, t) in sorted(urzadzenia.items()):
        linie.append(f"{zasob} · used by another task ({klucz or '?'}) · last step {_godz(t)}" if en
                     else f"{zasob} · zajęty przez inne zadanie ({klucz or '?'}) · ostatni krok {_godz(t)}")
    czesci = ["\n".join([NAGLOWEK_EN if en else NAGLOWEK, *linie[:MAKS_LINII - 1]])] if linie else []
    if serwer := maszyna(baza.with_name("flota-teraz.json"), wlasne, teraz, en):
        czesci.append(serwer)
    return "\n".join(czesci)
