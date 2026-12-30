"""Pierwsza sesja, której model odmówił (docs/HQ.md „Pierwsze spotkanie”): zrozumiały komunikat i samo ponowienie.

- `odmowa_dostawcy`: odmowa modelu w sieci zwykłym zdaniem po polsku i angielsku, co się stało i co zrobić: za dużo
  zapytań (`limit_modelu`), brak środków (`model`), zły klucz (`klucz`), awaria dostawcy (`awaria_modelu`), brak sieci
  (`siec_modelu`). Dotyczy każdej rozmowy. Model na tym komputerze i konta z logowaniem mają własne komunikaty
  (przebiegi.blad_uwierzytelnienia).
- Odmowa, która sama mija (za dużo zapytań, awaria), w pierwszej sesji ponawia się po ODSTEPY_S; w reszcie wystarczy
  Ponów. Sesja zostaje w tym samym wątku, a `odmowiona` mówi panelowi, że można ją zacząć jeszcze raz.
- Przebiegi poznaje po łańcuchu: `wpis_id` z pliku `pierwsza-sesja.json` (aplikacja.py). Testy: tests/test_spotkanie.py.
"""

from __future__ import annotations

import json
import re
import time
from pathlib import Path
from typing import Iterable, Mapping

ODSTEPY_S = (30, 60, 120)
PRZEJSCIOWE = ("limit_modelu", "awaria_modelu")
NIEUDANE = ("blad", "przerwane", "zgubione", "zatrzymane")

_SRODKI = re.compile(
    r"\b(?:error code|http|status)\D{0,12}(?:402|412)\b|insufficient[_ ](?:quota|funds|credits?|balance)|"
    r"(?:spending|usage|credit|billing) limit|payment required|out of credits|no credits|"
    r"exceeded your current quota|account\b.{0,80}\bsuspended", re.I)
_LIMIT = re.compile(r"\b(?:error code|http|status)\D{0,12}429\b|rate[_ -]?limit|too many requests", re.I)
_KLUCZ = re.compile(
    r"\b(?:error code|http|status)\D{0,12}(?:401|403)\b|unauthorized|forbidden|"
    r"(?:invalid|incorrect|wrong|expired)[_ ]api[_ ]key|api key (?:is )?(?:invalid|expired)", re.I)
_AWARIA = re.compile(
    r"\b(?:error code|http|status)\D{0,12}5\d\d\b|overloaded|bad gateway|service unavailable|internal server error", re.I)
_SIEC = re.compile(
    r"connection (?:error|refused|reset|aborted)|connecterror|apiconnectionerror|failed to establish|"
    r"name or service not known|temporary failure in name resolution|getaddrinfo|network is unreachable|no route to host|"
    r"max retries|timed? ?out|timeout|server disconnected|remoteprotocolerror|cannot connect", re.I)
KOMUNIKATY = {
    "model": ("na koncie skończyły się środki albo limit. Doładuj konto, poczekaj na odnowienie limitu albo wybierz inny "
              "model w Ustawienia › Model, potem kliknij Ponów.",
              "the account has run out of credits or hit its limit. Top it up, wait for the limit to reset or pick another "
              "model in Settings › Model, then click Retry."),
    "limit_modelu": ("za dużo zapytań naraz, model na chwilę odmawia. Odczekaj kilka minut i kliknij Ponów.",
                     "too many requests, the model is refusing for a moment. Wait a few minutes and click Retry."),
    "klucz": ("klucz API jest zły albo wygasł. Wklej nowy w Ustawienia › Model, potem kliknij Ponów.",
              "the API key is wrong or has expired. Paste a new one in Settings › Model, then click Retry."),
    "awaria_modelu": ("awaria po stronie dostawcy. Odczekaj kilka minut i kliknij Ponów.",
                      "the provider is having an outage. Wait a few minutes and click Retry."),
    "siec_modelu": ("brak połączenia. Sprawdź internet na tym komputerze i kliknij Ponów.",
                    "no connection. Check this computer's internet connection and click Retry."),
}


def odmowa_dostawcy(surowy: str, powod: str | None, nazwa: str = "", *, logowanie: bool = False) -> dict | None:
    """Błąd przebiegu dla odmowy dostawcy `nazwa` albo None, gdy to inny błąd. `logowanie`: konto zamiast klucza API,
    więc „zły klucz” zostaje komunikatowi o logowaniu."""
    tekst = str(surowy or "")
    if _SRODKI.search(tekst):
        kod = "model"
    elif _LIMIT.search(tekst) or str(powod or "") == "rate_limited":
        kod = "limit_modelu"
    elif _KLUCZ.search(tekst) and not logowanie:
        kod = "klucz"
    elif _AWARIA.search(tekst):
        kod = "awaria_modelu"
    elif _SIEC.search(tekst):
        kod = "siec_modelu"
    else:
        return None
    pl, en = KOMUNIKATY[kod]
    return {"kod": kod, "komunikat": f"{nazwa or 'Dostawca modelu'}: {pl}",
            "komunikat_en": f"{nazwa or 'The model provider'}: {en}", "szczegoly": tekst}


def ostatni(przebiegi: Iterable[Mapping], wpis_id: str) -> Mapping | None:
    """Najnowszy przebieg łańcucha pierwszej sesji."""
    sesji = [p for p in przebiegi if p.get("zrodlo") == "system" and p.get("lancuch_id") == wpis_id]
    return max(sesji, key=lambda p: float(p.get("utworzony_at") or 0), default=None)


def termin_ponowienia(p: Mapping) -> float | None:
    """Ten sam termin obowiązuje panel i wznowienie po restarcie."""
    za_s = (p.get("blad") or {}).get("ponowi_za_s")
    if p["stan"] == "blad" and za_s:
        return float(p.get("zakonczony_at") or 0) + za_s
    return None


def odmowiona(przebiegi: Iterable[Mapping], wpis_id: str) -> bool:
    """Można wrócić do spotkania, gdy nie czekamy już na ponowienie i właściciel nie pisał dalej."""
    przebiegi = list(przebiegi)
    p = ostatni(przebiegi, wpis_id)
    if p is None or p["stan"] not in NIEUDANE:
        return False
    termin = termin_ponowienia(p)
    if termin is not None and time.time() < termin:
        return False
    return not any(
        q.get("agent") == p.get("agent") and float(q.get("utworzony_at") or 0) > float(p.get("utworzony_at") or 0)
        for q in przebiegi)


_PROBA = " To kolejna próba, numer "


def kolejna_prosba(prosba: str, aktualna: str | None = None) -> str:
    """Prośba sesji z numerem próby. Oś łączy wiersz sesji Hermesa z przebiegiem po skrócie treści, więc ta sama treść
    drugi raz pokazałaby odpowiedź podwójnie."""
    tresc, jest, numer = prosba.rpartition(_PROBA)
    n = int(numer.rstrip(".")) if jest and numer.rstrip(".").isdigit() else 1
    return f"{aktualna or (tresc if jest else prosba)}{_PROBA}{n + 1}."


class Pilnuj:
    """Pierwsza sesja widziana przez rejestr przebiegów (`Rejestr.pierwsza`); plik czytany przy każdym pytaniu."""

    def __init__(self, plik: Path | str):
        self.plik = Path(plik)

    def wpis(self) -> str:
        """`wpis_id` pierwszej sesji albo "" (nie było jej albo zaczęła ją starsza wersja)."""
        try:
            return str(json.loads(self.plik.read_text(encoding="utf-8")).get("wpis_id") or "")
        except (OSError, ValueError, AttributeError):
            return ""

    def to_ona(self, p: Mapping) -> bool:
        """Czy przebieg należy do łańcucha pierwszej sesji."""
        return p.get("zrodlo") == "system" and bool(wpis := self.wpis()) and p.get("lancuch_id") == wpis

    def za_ile(self, p: Mapping, blad: dict, lancuch: Iterable[Mapping]) -> int | None:
        """Sekundy do samego ponowienia po odmowie, która sama mija; komunikat w `blad` mówi o tym właścicielowi.
        None = człowiek klika Ponów (inny błąd albo próby się skończyły)."""
        if blad.get("kod") not in PRZEJSCIOWE or not self.to_ona(p):
            return None
        bylo = sum(1 for q in lancuch if q.get("ponowienie_z"))
        if bylo >= len(ODSTEPY_S):
            return None
        za = ODSTEPY_S[bylo]
        for pole, zdanie in (("komunikat", f"Spróbuję sam jeszcze raz za {za} s, nic nie musisz robić."),
                             ("komunikat_en", f"I'll try again by myself in {za} s, there is nothing you need to do.")):
            blad[pole] = f"{blad[pole].split('. ')[0].rstrip('.')}. {zdanie}"
        blad["ponowi_za_s"] = za
        return za
