"""Powód nieudanej pracy agenta w obu językach (docs/HQ.md „Rozmowy”): `Rejestr._koniec` przepuszcza przez
`dwujezyczny` każdy błąd przebiegu, więc karta pracy ma `komunikat_en` także przy błędach wysyłki i sesji omp. Zdania
skrzynki sesji (jarvo/sesje_omp.py) są tłumaczone przy odbiorze, a cudzy tekst (np. błąd dostawcy modelu) zostaje,
jaki jest. Czysty Python; testy: tests/test_bledy_en.py."""

from __future__ import annotations

import re
from typing import Mapping

ZDANIA = {
    # wysyłka
    "Nie udało się położyć wiadomości w skrzynce sesji.": "Could not put the message in the session inbox.",
    "Wewnętrzny błąd aplikacji przy ponownym wysłaniu.": "Internal application error while sending again.",
    "Wewnętrzny błąd aplikacji przy wysyłce.": "Internal application error while sending.",
    "Wewnętrzny błąd aplikacji.": "Internal application error.",
    "Obraz z tej wiadomości zniknął z dysku.": "The image from this message is gone from the disk.",
    "Jarvo ma teraz za dużo pracy naraz, spróbuj za chwilę.":
        "Jarvo has too much work at once right now, try again in a moment.",
    "Jarvo nie odpowiada, sprawdź stan.": "Jarvo is not responding, check its status.",
    "Brakuje klucza profilu tego agenta albo jest zły.": "The profile key of this agent is missing or wrong.",
    "Brama odrzuciła wiadomość.": "The gateway rejected the message.",
    # model (przebiegi.PRZYCZYNY)
    "Skończył się limit kroków": "The step limit was reached",
    "Model przestał odpowiadać": "The model stopped responding",
    "Model nic nie odpowiedział": "The model returned nothing",
    "Rozmowa jest za długa dla modelu": "The conversation is too long for the model",
    "Brak klucza albo zły klucz modelu": "The model key is missing or wrong",
    "Dostawca modelu ogranicza zapytania": "The model provider is limiting requests",
    "Tura przerwana": "The turn was interrupted",
    "Praca się nie udała": "The work failed", "Nieznana przyczyna": "Unknown cause",
    # sesja omp
    "Tura sesji została przerwana.": "The session turn was interrupted.",
    "Tura się nie udała.": "The turn failed.",
    "Rozmówca jest niedostępny.": "This contact is unavailable.",
    "omp nie przyjął tury": "omp did not accept the turn",
    "przerwana w omp": "interrupted in omp",
    "błąd modelu": "model error",
    "tura bez odpowiedzi": "the turn ended without a reply",
    "zły wpis": "bad entry", "zły klucz": "bad key", "brak sesji": "no session",
    "niebezpieczna ścieżka": "unsafe path",
}
# części zdań skrzynki: numer procesu, kod wyjścia i sygnał są w środku
CZESCI = (
    (re.compile(r"proces (\S+) skończył się w trakcie tury \(kod (-?\d+)\)"),
     r"the \1 process ended during the turn (code \2)"),
    (re.compile(r"\bzatrzymana \(stop z panelu\)"), "stopped (Stop in the app)"),
    (re.compile(r"zatrzymana przez właściciela \(Stop w panelu\)"), "stopped by the owner (Stop in the app)"),
    (re.compile(r"skrzynka zatrzymana w trakcie tury; wiadomości czekają w skrzynce"),
     "the inbox stopped during the turn; the messages are waiting in it"),
    (re.compile(r"omp skończył się sam"), "omp ended by itself"),
    (re.compile(r"sygnał z zewnątrz \("), "signal from outside ("),
    (re.compile(r": nie wysłała go skrzynka ani kod Jarva, który zapisuje sygnały w tym logu"),
     ": not sent by the session inbox or by Jarvo"),
    # kto wysłał sygnał: funkcja programu zostaje, a polski powód z logu sesji nie
    (re.compile(r"\b(SIG[A-Z]+) od ([\w.]+)[^\n]*"), r"\1 from \2 (details in the session log)"),
    (re.compile(r"^kod (-?\d+)$"), r"code \1"),
)
_NIEDOSTEPNY = re.compile(r"Rozmówca jest niedostępny \((.+)\)\.$")


def po_angielsku(pl: str) -> str:
    """Znane zdanie po angielsku; nieznane wraca bez zmian."""
    if pl in ZDANIA:
        return ZDANIA[pl]
    if m := _NIEDOSTEPNY.match(pl):
        return f"This contact is unavailable ({po_angielsku(m[1])})."
    for wzor, en in CZESCI:
        pl = wzor.sub(en, pl)
    return pl


def dwujezyczny(blad: Mapping) -> dict:
    """Błąd przebiegu z `komunikat_en`; podany przez wołającego zostaje."""
    if blad.get("komunikat_en") or not blad.get("komunikat"):
        return dict(blad)
    return {**blad, "komunikat_en": po_angielsku(str(blad["komunikat"]))}
