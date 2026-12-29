"""Przypomnienia w rozmowie (docs/HQ.md „Raport w rozmowie”): zadania crona jednego profilu tak, jak widzi je harmonogram
Hermesa (`cron/jobs.json`, `cron/executions.db`, tylko odczyt). Archiwum raportów (raporty.py) bierze stąd rozmowę,
w której przypomnienie powstało, i jedno zdanie, gdy nie ma wyniku; rozmowcy.py wpisuje je do tej rozmowy.

Rozmowę zapisuje przy zakładaniu zgody/plugin/przypomnienia.py: `origin = {platform: api_server, chat_id: <sesja>}`.
Jednorazowe przypomnienie zawsze coś oddaje: cisza to „nic nowego”, zatrzymany albo nieudany przebieg powód, a brak
startu START_S po terminie i praca przerwana bez zapisu zdanie z `przepadle`. Język zdań = język polecenia, a gdy go
nie widać, język właściciela.
"""

from __future__ import annotations

import json
import os
import re
import sqlite3
from datetime import datetime
from pathlib import Path
from typing import Any, Mapping

START_S = 180.0            # tyle po terminie harmonogram ma na start (takt 60 s i start procesu wykonawcy)
ZAPIS_S = 120.0            # tyle po końcu wykonania raport ma na zapis
WSTECZ_S = 86400.0         # starsze terminy i końce pracy to historia
LUZ_S = 60.0               # wykonanie i jego zapis mogą mieć czas odrobinę sprzed terminu (zegar pliku)
BEZ_ODPOWIEDZI = "(No response generated)"          # Hermes cron/scheduler.py: tura bez końcowej odpowiedzi

ZDANIA = {
    "pl": {"nazwa": "Przypomnienie", "nic": "Sprawdziłem: nic nowego.",
           "czeka": "{nazwa}: nie ruszyło o {godzina}. Zrobię to, gdy tylko harmonogram znów zadziała.",
           "minelo": "{nazwa}: nie ruszyło o {godzina}, więc tego nie zrobiłem.",
           "przerwane": "{nazwa}: praca przerwała się w trakcie, więc nie mam wyniku.",
           "puste": "{nazwa}: praca skończyła się bez odpowiedzi."},
    "en": {"nazwa": "Reminder", "nic": "I checked: nothing new.",
           "czeka": "{nazwa}: it did not start at {godzina}. I will do it as soon as the scheduler is running again.",
           "minelo": "{nazwa}: it did not start at {godzina}, so it was not done.",
           "przerwane": "{nazwa}: the work was interrupted, so I have no result.",
           "puste": "{nazwa}: the work ended without an answer."},
}
_POLSKIE = re.compile(r"[ąćęłńóśźż]", re.I)
_SLOWO = re.compile(r"[^\W\d_]+")
_ANGIELSKI = re.compile(r"^\s*-?\s*(?:Język|Language):\s*(?:angielski|english|en)\b", re.I | re.M)   # jak tematy.py
_SLOWA = {"en": frozenset("the a an and or if is are was to of for in on at my your me i it with from about this that "
                          "please check remind reminder tell whether has have any new write send take drink call pay buy "
                          "you do be when what how time day meeting".split()),
          "pl": frozenset("a i on w z na do o od po za czy to jest nie co jak mi mnie dla oraz albo ze lub sprawdz przypomnij "
                          "przypomnienie napisz wyslij powiedz nowe nowego jego jej".split())}
_NAGLOWEK = re.compile(r"^# Cron Job: (.+?)(?: \(FAILED\))?$", re.M)
_STATUS = re.compile(r"^\*\*Status:\*\* (.*)$", re.M)
_POWOD = re.compile(r"^\*\*(?:Reason|Scanner result):\*\* (.+)$", re.M)
_METADANE = r"(?:\s*\*\*[^*\n]+:\*\*[^\n]*\n)*\s*"
_BLAD = re.compile(rf"{_METADANE}Error: (.+)", re.S)
_KOLUMNY = "id, status, COALESCE(started_at, claimed_at) AS start, finished_at AS koniec"


def jezyk(tekst: str, profil: Path | None = None) -> str:
    """Język polecenia; gdy sam tekst go nie zdradza („DM”), język właściciela z USER.md skarbca."""
    en = pl = 0
    for linia in tekst.splitlines():
        for i, slowo in enumerate(_SLOWO.findall(linia)):
            en += slowo.lower() in _SLOWA["en"]
            # polskie litery w nazwie własnej („Paweł”, „Kraków”) nie mówią nic o języku zdania
            pl += slowo.lower() in _SLOWA["pl"] or bool(_POLSKIE.search(slowo) and (i == 0 or slowo[0].islower()))
    if en != pl or profil is None:
        return "en" if en > pl else "pl"
    try:
        skarbiec = os.environ.get("JARVO_KNOWLEDGE_DIR") or Path(profil).parent.parent / "jarvo" / "knowledge"
        user = (Path(skarbiec) / "user" / "USER.md").read_text(encoding="utf-8", errors="replace")
    except OSError:
        return "pl"
    return "en" if _ANGIELSKI.search(user[:20000]) else "pl"


def zdanie(klucz: str, jezyk: str = "pl", **pola: str) -> str:
    return ZDANIA.get(jezyk, ZDANIA["pl"])[klucz].format(**pola)


def _czas(tekst: Any) -> float | None:
    try:
        return datetime.fromisoformat(str(tekst)).timestamp()
    except ValueError:
        return None


def zadania(profil: Path) -> dict[str, dict]:
    """Zadania profilu po id: {nazwa, prompt, sesja, jezyk, jednorazowe, wlaczone, nadrabia, termin}. `sesja`: sesja
    rozmowy w panelu, w której zadanie powstało, albo None (rutyna z repo, inny kanał)."""
    try:
        dane = json.loads((Path(profil) / "cron" / "jobs.json").read_text(encoding="utf-8-sig"))
    except FileNotFoundError:
        return {}
    lista = dane.get("jobs") if isinstance(dane, dict) else dane
    if not isinstance(lista, list):
        raise ValueError("Nieczytelna lista przypomnień / Invalid reminders list")
    out = {}
    for j in lista:
        if not isinstance(j, dict) or not j.get("id"):
            continue
        harmonogram, zrodlo = j.get("schedule"), j.get("origin")
        harmonogram = harmonogram if isinstance(harmonogram, dict) else {}
        zrodlo = zrodlo if isinstance(zrodlo, dict) else {}
        nazwa, prompt = str(j.get("name") or "").strip(), str(j.get("prompt") or "")
        out[str(j["id"])] = {
            "nazwa": nazwa, "prompt": prompt, "jezyk": jezyk(f"{nazwa}\n{prompt}", profil),
            "sesja": str(zrodlo.get("chat_id") or "") or None if zrodlo.get("platform") == "api_server" else None,
            "jednorazowe": harmonogram.get("kind") == "once", "wlaczone": j.get("enabled") is not False,
            "nadrabia": j.get("catch_up") is True, "termin": _czas(harmonogram.get("run_at"))}
    if lista and not out:
        raise ValueError("Brak czytelnych przypomnień / No readable reminders")
    return out


def nic_nowego(tresc: str, nazwa: str, jezyk: str = "pl") -> dict | None:
    """Wynik jednorazowego przypomnienia z zapisu, który nie jest zwykłym raportem: cisza to „nic nowego”, przebieg
    zatrzymany przed pracą powód jako błąd. None tylko dla pustego zapisu (plik w trakcie zapisywania)."""
    tresc = str(tresc or "")
    if not tresc.strip():
        return None
    m = _NAGLOWEK.search(tresc)
    # zapis nieudanego startu ma w nagłówku samo id zadania, więc nazwa z listy zadań jest pewniejsza
    nazwa = (str(nazwa or "").strip() or (m[1].strip() if m else "") or zdanie("nazwa", jezyk))[:200]
    if "## Response\n" in tresc:
        odpowiedz = tresc.rpartition("## Response\n")[2].strip()
        if not odpowiedz or odpowiedz == BEZ_ODPOWIEDZI:
            return {"nazwa": nazwa, "tekst": BEZ_ODPOWIEDZI, "blad": True}
        return {"nazwa": nazwa, "tekst": zdanie("nic", jezyk), "blad": False}
    glowa = tresc.partition("\n## Prompt\n")[0]           # polecenie może cytować znaczniki harmonogramu
    st = _STATUS.search(glowa)
    if st:
        if st[1].startswith(("silent", "no_change")):
            return {"nazwa": nazwa, "tekst": zdanie("nic", jezyk), "blad": False}
        powod = _POWOD.search(tresc)
        reszta = tresc[st.end():].strip()
        return {"nazwa": nazwa, "tekst": powod[1].strip() if powod else reszta or st[1].strip(), "blad": True}
    if m and m[0].endswith("(FAILED)"):
        reszta = re.sub(rf"\A{_METADANE}", "", tresc[m.end():] + "\n").strip()
        return {"nazwa": nazwa, "tekst": reszta or BEZ_ODPOWIEDZI, "blad": True}
    blad = _BLAD.match(glowa, m.end()) if m else None
    if blad:
        return {"nazwa": nazwa, "tekst": blad[1].strip(), "blad": True}
    if "wakeAgent=false" in glowa:
        return {"nazwa": nazwa, "tekst": zdanie("nic", jezyk), "blad": False}
    return {"nazwa": nazwa, "tekst": zdanie("puste", jezyk, nazwa=nazwa), "blad": True}


def _jest_raport(profil: Path, zadanie: str, od: float) -> bool:
    """Czy zadanie zapisało coś od tej chwili; pusty plik to przerwany zapis, a nie wynik."""
    try:
        return any(st.st_mtime >= od and st.st_size
                   for st in (p.stat() for p in (profil / "cron" / "output" / zadanie).glob("*.md")))
    except OSError:
        return False


def przepadle(profil: Path, zadania: Mapping[str, Mapping], teraz: float, od: float = 0.0) -> list[dict]:
    """Jednorazowe przypomnienia, które nie ruszyły o czasie albo skończyły się bez zapisu: [{zadanie, klucz, nazwa,
    powod}], `powod` = całe zdanie, `klucz` stały dla tego terminu i wykonania. Zatrzymane przez właściciela (`cancelled`,
    wstrzymane) nie są awarią, a praca w toku nie jest zgubiona, choćby trwała dobę: przerwaną oznacza w księdze Hermes.
    `od`: start panelu; brama wstaje razem z nim i też dostaje START_S na nadrobienie. Nieczytelna baza wykonań rzuca
    sqlite3.Error: brak odczytu to nie brak startu."""
    profil = Path(profil)
    kandydaci = [(id_, z) for id_, z in zadania.items()
                 if z["jednorazowe"] and z["termin"] is not None
                 and max(z["termin"], od) + START_S <= teraz
                 and not _jest_raport(profil, id_, z["termin"] - LUZ_S)]
    if not kandydaci:
        return []
    out = []
    plik = profil / "cron" / "executions.db"
    db = sqlite3.connect(f"{plik.resolve().as_uri()}?mode=ro", uri=True, timeout=2) if plik.is_file() else None
    try:
        for id_, z in kandydaci:
            # wykonania sprzed terminu należą do wcześniejszego terminu przestawionego przypomnienia
            w = next((x for x in db.execute(f"SELECT {_KOLUMNY} FROM executions WHERE job_id = ? "
                                            "ORDER BY claimed_at DESC LIMIT 1", (id_,))
                      if (_czas(x[2]) or 0) >= z["termin"] - LUZ_S), None) if db else None
            koniec = (_czas(w[3]) or _czas(w[2])) if w else None
            if max(z["termin"], koniec or 0) + WSTECZ_S < teraz:
                continue
            if (w is None and z["wlaczone"]) or (w and w[1] == "missed"):
                klucz = f"nie-ruszylo-{int(z['termin'])}"
                wzor = "czeka" if w is None and z["nadrabia"] else "minelo"
            elif w and w[1] in ("failed", "unknown", "completed") and koniec + ZAPIS_S <= teraz:
                klucz, wzor = str(w[0]), "puste" if w[1] == "completed" else "przerwane"
            else:
                continue
            nazwa = z["nazwa"] or zdanie("nazwa", z["jezyk"])
            out.append({"zadanie": id_, "klucz": klucz, "nazwa": nazwa, "powod": zdanie(
                wzor, z["jezyk"], nazwa=nazwa,
                godzina=datetime.fromtimestamp(z["termin"]).strftime("%H:%M"))})
    finally:
        if db:
            db.close()
    return out
