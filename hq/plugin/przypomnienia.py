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
BEZ_WYSYLKI = frozenset({"api_server", "cli", "tui"})      # rozmowy właściciela, do których Hermes sam nic nie wyśle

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
                          "you do be when what how time day meeting up out book follow ping see get".split()),
          "pl": frozenset("i w z na do o od po za czy to jest nie co jak mi mnie dla oraz albo ze lub sprawdz przypomnij "
                          "przypomnienie napisz wyslij powiedz nowe nowego jego jej".split())}
_NAGLOWEK = re.compile(r"^# Cron Job: (.+?)(?: \(FAILED\))?$", re.M)
_STATUS = re.compile(r"^\*\*Status:\*\* (.*)$", re.M)
_POWOD = re.compile(r"^\*\*(?:Reason|Scanner result):\*\* (.+)$", re.M)
_METADANE = r"(?:\s*\*\*[^*\n]+:\*\*[^\n]*\n)*\s*"
_BLAD = re.compile(rf"{_METADANE}Error: (.+)", re.S)
_RAMKA_POLECENIA = re.compile(r"^\*\*Prompt Characters:\*\* (\d+)\n\Z", re.M)
_RAMKA_ODPOWIEDZI = re.compile(r"\*\*Response Characters:\*\* (\d+)\n## Response\n\n")
_KOLUMNY = "id, status, COALESCE(started_at, claimed_at) AS start, finished_at AS koniec"


def jezyk(polecenie: str, profil: Path | None = None, nazwa: str = "") -> str:
    """Język polecenia, przy remisie nazwy; gdy tekst go nie zdradza („DM”), język właściciela z USER.md skarbca."""
    for tekst in (polecenie, nazwa):
        en = pl = 0
        for linia in tekst.splitlines():
            for i, slowo in enumerate(_SLOWO.findall(linia)):
                en += slowo.lower() in _SLOWA["en"]
                # polskie litery w nazwie własnej („Paweł”, „Kraków”) nie mówią nic o języku zdania
                pl += slowo.lower() in _SLOWA["pl"] or bool(_POLSKIE.search(slowo) and (i == 0 or slowo[0].islower()))
        if en != pl:
            return "en" if en > pl else "pl"
    if profil is None:
        return "pl"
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


def obcy_odbiorca(zadanie: Mapping) -> bool:
    """Jawny adres poza panelem jest wiążący także w starszych zadaniach bez origin."""
    zrodlo = zadanie.get("origin")
    kanal = str(zrodlo.get("platform") or "") if isinstance(zrodlo, dict) else ""
    cel = str(zadanie.get("deliver") or "").strip().lower()
    return (bool(kanal) and kanal not in BEZ_WYSYLKI) or cel not in ("", "local", "origin", "all")


def zadania(profil: Path) -> dict[str, dict]:
    """Zadania profilu po id: {nazwa, prompt, sesja, obcy, jezyk, jednorazowe, wlaczone, nadrabia, termin}. `sesja`:
    sesja rozmowy w panelu, w której zadanie powstało, albo None. `obcy`: założył je ktoś w kanale z wysyłką
    (komunikator); wynik oddaje mu tam Hermes, a panel go nie pokazuje."""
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
        kanal = str(zrodlo.get("platform") or "")
        nazwa, prompt = str(j.get("name") or "").strip(), str(j.get("prompt") or "")
        out[str(j["id"])] = {
            "nazwa": nazwa, "prompt": prompt, "jezyk": jezyk(prompt, profil, nazwa),
            "sesja": str(zrodlo.get("chat_id") or "") or None if kanal == "api_server" else None,
            "obcy": obcy_odbiorca(j),
            "jednorazowe": harmonogram.get("kind") == "once", "wlaczone": j.get("enabled") is not False,
            "nadrabia": j.get("catch_up") is True, "termin": _czas(harmonogram.get("run_at"))}
    if lista and not out:
        raise ValueError("Brak czytelnych przypomnień / No readable reminders")
    return out


def bez_polecenia(tresc: str) -> str:
    """Zapis przebiegu Hermesa bez sekcji `## Prompt`: polecenie, skill i dane skryptu potrafią cytować „## Response”
    i linie nagłówka. Hermes podaje długość polecenia i odpowiedzi (cron/scheduler_prompt.py); zapis, w którym się nie
    zgadza, jest ucięty i zostaje z niego sam nagłówek. Bez ramek (nieudany przebieg, stary Hermes) liczy się ostatnia
    sekcja, jak w samym Hermesie."""
    # Hermes normalizuje końce wierszy PRZED len(); nie szukaj innej ramki w cytatach przy złej długości.
    if "\r" in tresc:
        tresc = tresc.replace("\r\n", "\n").replace("\r", "\n")
    glowa, znacznik, reszta = tresc.partition("\n## Prompt\n")
    if not znacznik or ("**Mode:** no_agent" in glowa and "\n---\n" in glowa):
        return tresc
    glowa += "\n"
    if _STATUS.search(glowa) or not reszta.startswith("\n"):
        return glowa
    reszta = reszta[1:]
    ramka = _RAMKA_POLECENIA.search(glowa)
    if ramka:
        n = int(ramka[1])
        m = _RAMKA_ODPOWIEDZI.match(reszta, n + 2) if reszta.startswith("\n\n", n) else None
        if not m or len(reszta) - m.end() != int(m[1]) + 1 or not reszta.endswith("\n"):
            return glowa
        return glowa + "\n## Response\n\n" + reszta[m.end():]
    if "**Prompt Characters:**" in glowa:
        return glowa
    m = _NAGLOWEK.search(glowa)
    nieudany = bool(m and m[0].endswith("(FAILED)"))
    if nieudany:
        # scheduler_diagnostics.format_run_error: bez ramki długości, ale zawsze zamknięty blok błędu.
        _, sekcja, blad = reszta.rpartition("\n\n## Error\n\n```\n")
        return glowa + sekcja + blad if sekcja and blad.endswith("\n```\n") else glowa
    _, sekcja, odpowiedz = reszta.rpartition("\n\n## Response\n")
    return glowa + sekcja + odpowiedz if sekcja else glowa


def blad_startu(glowa: str, koniec_nazwy: int) -> str | None:
    """Błąd przed uruchomieniem agenta, tylko w nagłówku po metadanych Hermesa."""
    blad = _BLAD.match(glowa, koniec_nazwy)
    return blad[1].strip() if blad else None


def nic_nowego(tresc: str, nazwa: str, jezyk: str = "pl") -> dict | None:
    """Wynik jednorazowego przypomnienia z zapisu, który nie jest zwykłym raportem: cisza to „nic nowego”, przebieg
    zatrzymany przed pracą powód jako błąd. None tylko dla pustego zapisu (plik w trakcie zapisywania)."""
    tresc = bez_polecenia(str(tresc or ""))
    if not tresc.strip():
        return None
    glowa = tresc.partition("\n## ")[0]                   # nagłówek Hermesa, przed odpowiedzią i śladem błędu
    m = _NAGLOWEK.search(glowa)
    # zapis nieudanego startu ma w nagłówku samo id zadania, więc nazwa z listy zadań jest pewniejsza
    nazwa = (str(nazwa or "").strip() or (m[1].strip() if m else "") or zdanie("nazwa", jezyk))[:200]
    st = _STATUS.search(glowa)
    if st:
        if st[1].startswith(("silent", "no_change")):
            return {"nazwa": nazwa, "tekst": zdanie("nic", jezyk), "blad": False}
        powod = _POWOD.search(glowa)
        reszta = glowa[st.end():].strip()
        return {"nazwa": nazwa, "tekst": powod[1].strip() if powod else reszta or st[1].strip(), "blad": True}
    # Także opis awarii może cytować „## Response”. Najpierw rozstrzyga nagłówek.
    if m and m[0].endswith("(FAILED)"):
        reszta = re.sub(rf"\A{_METADANE}", "", tresc[m.end():] + "\n").strip()
        return {"nazwa": nazwa, "tekst": reszta or BEZ_ODPOWIEDZI, "blad": True}
    if m and (blad := blad_startu(glowa, m.end())) is not None:
        return {"nazwa": nazwa, "tekst": blad or BEZ_ODPOWIEDZI, "blad": True}
    if "\n## Response\n" in tresc or tresc.startswith("## Response\n"):
        odpowiedz = (tresc.removeprefix("## Response\n") if tresc.startswith("## Response\n")
                     else tresc.partition("\n## Response\n")[2]).strip()
        if not odpowiedz or odpowiedz == BEZ_ODPOWIEDZI:
            return {"nazwa": nazwa, "tekst": BEZ_ODPOWIEDZI, "blad": True}
        return {"nazwa": nazwa, "tekst": zdanie("nic", jezyk), "blad": False}
    if "wakeAgent=false" in glowa:
        return {"nazwa": nazwa, "tekst": zdanie("nic", jezyk), "blad": False}
    return {"nazwa": nazwa, "tekst": zdanie("puste", jezyk, nazwa=nazwa), "blad": True, "gotowe_zdanie": True}


def _brak_raportu(profil: Path, zadanie: str, od: float) -> bool:
    """Pusty plik nie jest wynikiem. Brak uprawnień nie potwierdza braku wyniku."""
    try:
        for p in (profil / "cron" / "output" / zadanie).iterdir():
            if p.suffix != ".md":
                continue
            st = p.stat()
            if st.st_mtime >= od and st.st_size:
                with p.open(encoding="utf-8", errors="replace") as f:
                    while fragment := f.read(1024):
                        if not fragment.isspace():
                            return False
    except FileNotFoundError:
        return True
    except OSError:
        return False
    return True


def przepadle(profil: Path, zadania: Mapping[str, Mapping], teraz: float, od: float = 0.0) -> list[dict]:
    """Przypomnienia, które nie ruszyły o czasie albo skończyły się bez zapisu: [{zadanie, klucz, nazwa,
    powod}], `powod` = całe zdanie, `klucz` stały dla tego terminu i wykonania. Zatrzymane przez właściciela (`cancelled`,
    wstrzymane) nie są awarią, a praca w toku nie jest zgubiona, choćby trwała dobę: przerwaną oznacza w księdze Hermes.
    `od`: start panelu; brama wstaje razem z nim i też dostaje START_S na nadrobienie. Nieczytelna baza wykonań rzuca
    sqlite3.Error: brak odczytu to nie brak startu."""
    profil = Path(profil)
    kandydaci = [(id_, z) for id_, z in zadania.items()
                 if not z["obcy"] and (z["sesja"] and not z["jednorazowe"] or
                    z["jednorazowe"] and z["termin"] is not None and max(z["termin"], od) + START_S <= teraz
                    and _brak_raportu(profil, id_, z["termin"] - LUZ_S))]
    if not kandydaci:
        return []
    out = []
    plik = profil / "cron" / "executions.db"
    db = sqlite3.connect(f"{plik.resolve().as_uri()}?mode=ro", uri=True, timeout=2) if plik.is_file() else None
    try:
        termin_sql = "NULL"
        if db and any(not z["jednorazowe"] for _, z in kandydaci):
            if any(k[1] == "scheduled_instant" for k in db.execute("PRAGMA table_info(executions)")):
                termin_sql = "scheduled_instant"
        for id_, z in kandydaci:
            # Ostatni przebieg, nie ostatni błąd: nowszy sukces lub anulowanie kończy sprawę.
            w = db.execute(f"SELECT {_KOLUMNY}, {termin_sql} FROM executions WHERE job_id = ? "
                           "ORDER BY rowid DESC LIMIT 1", (id_,)).fetchone() if db else None
            start = _czas(w[2]) if w else None
            koniec = (_czas(w[3]) or start) if w else None
            termin = z["termin"]
            if not z["jednorazowe"]:
                if not start or w[1] not in ("failed", "unknown", "missed") or koniec + ZAPIS_S > teraz:
                    continue
                termin = (_czas(w[4]) or start) if w[1] == "missed" else start
                if (termin if w[1] == "missed" else koniec) + WSTECZ_S < teraz or not _brak_raportu(profil, id_, start):
                    continue
                klucz, wzor = str(w[0]), "minelo" if w[1] == "missed" else "przerwane"
            elif max(termin, koniec or 0) + WSTECZ_S < teraz:
                continue
            elif not start or start < termin - LUZ_S:
                if not z["wlaczone"]:
                    continue
                wzor = "czeka" if z["nadrabia"] else "minelo"
                klucz = f"nie-ruszylo-{int(termin)}"
            elif w[1] == "missed":
                wzor = "minelo"
                klucz = f"minelo-{int(termin)}" if z["nadrabia"] else f"nie-ruszylo-{int(termin)}"
            elif w[1] in ("failed", "unknown", "completed") and koniec + ZAPIS_S <= teraz:
                klucz, wzor = str(w[0]), "puste" if w[1] == "completed" else "przerwane"
            else:
                continue
            nazwa = z["nazwa"] or zdanie("nazwa", z["jezyk"])
            out.append({"zadanie": id_, "klucz": klucz, "nazwa": nazwa, "start": start, "powod": zdanie(
                wzor, z["jezyk"], nazwa=nazwa,
                godzina=datetime.fromtimestamp(termin).strftime("%H:%M"))})
    finally:
        if db:
            db.close()
    return out
