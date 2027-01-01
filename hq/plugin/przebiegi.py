"""Rejestr przebiegów aplikacji Jarvo (docs/HQ.md „Rozmowy”): maszyna stanów jednej tury agenta zleconej przez
aplikację (`POST /v1/runs`), dyspozytor kolejki, słuchacz zdarzeń, odpytywanie stanu, strażnik.

Stany (nazwy dokładnie jak w `przebiegi.stan`): `kolejka` (powód `start` | `zajety_agent` | `tura` | `limit` |
`brama` | `wstrzymane` | `misja`), `wysylanie`, `przyjety`, `pracuje`, `czeka_na_ture`, `czeka_na_zgode`,
`zatrzymywanie`, `dopisany`; końcowe `gotowe`, `blad`, `zatrzymane`, `przerwane`, `zgubione`, `anulowane`,
`wlaczony`. `odlaczony` to flaga (strumień zgubiony, odpytujemy stan co 2 s), nie stan.

- **Dyspozytor** (budzony przy zleceniu, końcu przebiegu, zmianie state.db, co 2 s): FIFO; jeden aktywny przebieg
  na sesję członka (`zajety_agent`); sesja zajęta cudzą turą (budzenie, inny klient) = przebieg czeka
  lokalnie w `kolejka(tura)` i nie zajmuje miejsca w bramie; limit globalny `JARVO_HQ_MAX_PRZEBIEGOW` (domyślnie
  liczba procesorów + 1, najwyżej 8: tury `/v1/runs`, budzenia z kanbana, zakładanie i przypinanie sesji oraz
  streszczenia kompresji dzielą domyślną pulę wątków bramy `min(32, cpu + 4)`, trzy wątki zostają wolne; porządki
  bramy i inne kanały mają własne pule) liczy stany od `wysylanie` do `zatrzymywanie`. `wstrzymane`
  i `misja` zdejmuje tylko „Wyślij teraz” (runda nie nadpisze ich starym wierszem); przebieg wątku w koszu
  dyspozytor anuluje. Przy pierwszej próbie: blok kontekstu z wątku takiego, jaki jest teraz,
  `payload.tekst` i `payload_sha`, `widzial_at` członka; sesja członka (deterministyczne id `jarvo_<wątek>_<agent>`)
  tworzona i przypinana w Hermesie, gdy jej nie ma; `sesja_id` i `cialo_sha` zapisane PRZED wysłaniem.
- **Wysyłka**: 202 → `przyjety` i słuchacz; 429 → `kolejka(limit)` (Retry-After + 0–0,5 s; po 10 min w kolejce
  od pierwszego 429 `blad(limit_bramy)`; próba spóźniona o ponad 60 s względem Retry-After liczy budżet od nowa);
  brak bramy → `kolejka(brama)` z odstępem 1, 2, 4, 8, 16, 30 s (po 120 s `blad`, 300 s przy młodej bramie, bez
  limitu w trakcie aktualizacji); 401/403 → `blad(klucz)`; 400/404/413/422 → `blad(odrzucone)`; 409
  `idempotency_key_conflict` → zostaje `wysylanie` i czeka na nasz wiersz w state.db (najwyżej 60 s), potem tura
  „tylko z osi czasu” bez `run_id` (`pracuje`, po Stopie `zatrzymywanie`; koniec: wolna dzierżawa i odpowiedź). Stop
  w `wysylanie` wyklucza ponowienie POST, także po restarcie. Przy niepewnym przyjęciu bez `run_id` zgłaszamy
  brak potwierdzenia, ze spóźnionym `run_id` zatrzymujemy pracę. 202 dla usuniętego albo skończonego
  przebiegu = stop w bramie (praca nie zostaje bez właściciela).
- **Nasza tura** = nasz wiersz użytkownika w rodowodzie członka (skrót `payload_sha`, czas ≥ `wyslany_at − 2 s`):
  `przyjety`/`czeka_na_ture` → `pracuje` i `user_msg_id`. Bez wiersza, bez zdarzeń przez 5 s i z cudzą dzierżawą →
  `czeka_na_ture`.
- **Zgoda**: `approval.request` → `czeka_na_zgode` z `wygasa_at` = czas zdarzenia + `approvals.timeout` profilu; po
  czasie `zgoda.wygasla` i `pracuje` (brama dalej mówi `waiting_for_approval`, więc ten status po wygaśnięciu czytamy
  jak `running`); spóźnione `zgoda()` = 409 `zgoda_wygasla`. Wywołania naraz pytają naraz: najstarsza prośba to `zgoda`,
  reszta `zgoda.nastepne`, każda z własnym numerem i czasem (`prosby`). Brama ma ten sam czas i zwykle odmawia pierwsza (bez
  `approval.responded`): zdarzenie pracy w `czeka_na_zgode` najwyżej 1 s przed `wygasa_at` to też wygaśnięcie.
- **Stop**: `zatrzymywanie` + `stop_lokalny`; kolejne przebiegi tego członka w wątku → `kolejka(wstrzymane)` (tylko
  „Wyślij teraz” je puści). `run.cancelled` = `zatrzymane` przy naszym stopie, inaczej `przerwane`. Stop w
  `wysylanie` przed pierwszym POST = `zatrzymane` bez wysyłki. Nieudany POST stopu (brama chwilowo nie odpowiada)
  kontrola ponawia w tle co 5 s (5 razy), potem co 30 s, także po trwałym usunięciu wątku (wiersza już nie ma, praca
  w bramie nie zostaje bez właściciela; najwyżej godzinę); drugi Stop właściciela wysyła go od razu; po restarcie
  dashboardu raz od razu. Tura bez `run_id` (tylko z osi czasu): stopu nie ma dokąd wysłać, `zatrzymywanie` kończy
  kontrola z osi czasu (`gotowe` z odpowiedzią), turę bez odpowiedzi strażnik (`zgubione`).
- **Dopisz**: przed steerem zapisujemy `dopisany` i niepowtarzalny znak przebiegu. Odbiór potwierdza historia
  sesji lub brama, nie sam brak `pending_steer`. Po wycofaniu z bufora albo po restarcie bramy i pewnym odczycie
  historii dopisek wraca jako osobna tura. Po Stopie lub przy niepewności pozostaje w `kolejka(wstrzymane)`.
  Panel wysyła każdą wiadomość z `tryb_kolejki: "dopisz"` (Enter w trakcie pracy = dopisek, jak w terminalu):
  `do_dopisania` wskazuje trwający przebieg członka albo powód, czemu wiadomość czeka w kolejce (`zgoda`: brama
  przyjmuje steer tylko od przebiegu `running`; `zatrzymywanie`; `wysylanie`; `terminal`; `stara_skrzynka`: tura omp
  starej skrzynki `-p` bez procesu RPC). Sesja omp: `dopisz_omp` (`omp_sesje.dopisz`, steer RPC skrzynki); skrzynka
  mówi `wlaczony` albo puszcza dopisek jako własną turę (`dopisany` → `przyjety` → `pracuje` → koniec).
  „Wyślij teraz do trwającej pracy” (`dopisz_kolejke`, Hermes i omp, także `wstrzymane`) robi to z wiadomością
  z kolejki; odmowa = 409 ze zdaniem z `POWODY_DOPISKU`. Dyspozytor sam (`_auto_dopisz`) dopisuje czekające wiadomości
  właściciela (`zajety_agent`) do tury członka, gdy tylko ta pracuje (jedna próba na parę wiadomość, tura).
  Tura sesji omp bez przebiegu panelu (omp ruszył sam po wyniku zadania w tle albo wiadomość przyszła spoza panelu,
  np. z budzika): `tura_omp` zakłada przebieg `pracuje` bez wpisu właściciela (`zrodlo: system`, `lancuch_id: tura:<id>`,
  w widoku `tlo: {tura, sama}`), który tylko śledzi plik tury (`_omp_petla_tury`). Rozmowa ma wtedy żywy dymek
  z krokami, czas od startu tury i Stop, a `do_dopisania` wskazuje go wiadomości właściciela jak każdą trwającą pracę.
- **Zwykła rozmowa** (wątek `czat`, docs/HQ.md „Zwykła rozmowa”): wiadomość bez wzmianki to przebieg koordynatora
  z `payload.czat`: bez części koordynatora w bloku kontekstu, z instrukcją `CZAT` w ciele `/v1/runs` (`instructions`
  bramy: dopisek do promptu systemowego tej jednej tury) i bez poleceń dokończenia (zapowiedź, lista); Ponów ją zachowuje.
- **Ponów**: nowy przebieg (`ponowienie_z`); gdy nasz wiersz jest w state.db, krótkie „Poprzednia tura nie
  dokończyła się (…). Odpowiedz jeszcze raz na moją ostatnią wiadomość.”, inaczej cała prośba z nowym blokiem.
  Drugie Ponów tego samego przebiegu zwraca ponowienie, które trwa albo się udało (bez drugiej wysyłki); po
  ponowieniu anulowanym albo nieudanym Ponów tworzy następne.
- **Koniec**: każde przejście do stanu końcowego (też `anulowane` i `wlaczony`) wysyła `przebieg.koniec`.
- **Strumień**: tekst bramy sklejany do 16 ms w jedną `przebieg.delta` (sesja omp: partia ogona od razu); przed każdą
  inną ramką przebiegu (narzędzie, komentarz, myśl, podagent, zgoda, stan, koniec) czekający tekst idzie najpierw.
  `przebieg.narzedzie` start po tekście niesie `granica: [indeks, ts]` (indeks = długość wysłanego tekstu w jednostkach
  UTF-16, `dl16`, jak indeksy cięć), ten sam zapis jest w `Dziennik.granice` i w migawce (`widok`: `granice`).
- **Restart dashboardu** (`uruchom`): `kolejka`/`dopisany` zostają (`dopisany` zapamiętane jako niepewne), `wysylanie` bez Stopu wysyła to samo ciało z tym samym
  kluczem (brama zwraca istniejący przebieg), przebiegi z `run_id` dostają `odlaczony` i odpytywanie (strumienia
  `/events` nie da się podpiąć drugi raz).
Asyncio na pętli wątku silnika (silnik.py); zależności wstrzykiwane. Testy z atrapą bramy: tests/test_silnik_rozmow.py.
"""

from __future__ import annotations

import asyncio
import base64
import importlib.util
import io
import json
import os
import random
import re
import secrets
import sqlite3
import time
import traceback
import unicodedata
from collections import deque
from pathlib import Path
from typing import Any, Callable, Iterable, Mapping

# powód błędu po angielsku (bledy_en.py): plik obok, ładowany po ścieżce jak reszta wtyczki
_spec = importlib.util.spec_from_file_location("jarvo_hq_bledy_en", Path(__file__).with_name("bledy_en.py"))
bledy_en = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(bledy_en)

STANY_AKTYWNE = ("kolejka", "wysylanie", "przyjety", "pracuje", "czeka_na_ture", "czeka_na_zgode", "zatrzymywanie",
                 "dopisany")
STANY_KONCOWE = ("gotowe", "blad", "zatrzymane", "przerwane", "zgubione", "anulowane", "wlaczony")
STANY_W_LIMICIE = ("wysylanie", "przyjety", "pracuje", "czeka_na_ture", "czeka_na_zgode", "zatrzymywanie")
STANY_Z_PRZEBIEGIEM = ("przyjety", "pracuje", "czeka_na_ture", "czeka_na_zgode", "zatrzymywanie")
_K = set(STANY_KONCOWE)
PRZEJSCIA: dict[str, set[str]] = {
    "kolejka": {"kolejka", "wysylanie", "dopisany", "anulowane", "blad"},
    "wysylanie": {"wysylanie", "kolejka", "przyjety", "pracuje", "zatrzymywanie"} | _K,
    "przyjety": {"przyjety", "pracuje", "czeka_na_ture", "czeka_na_zgode", "zatrzymywanie"} | _K,
    "pracuje": {"pracuje", "przyjety", "czeka_na_zgode", "zatrzymywanie"} | _K,
    "czeka_na_ture": {"czeka_na_ture", "pracuje", "czeka_na_zgode", "zatrzymywanie"} | _K,
    "czeka_na_zgode": {"czeka_na_zgode", "pracuje", "zatrzymywanie"} | _K,
    "zatrzymywanie": {"zatrzymywanie"} | _K,
    # `dopisany` → `przyjety`/`pracuje`/koniec tylko w omp: skrzynka nie wcisnęła dopisku w turę (skończyła się
    # w międzyczasie), więc wiadomość idzie jako własna tura skrzynki (Hermes rozstrzyga dopisek przez kolejkę)
    "dopisany": {"dopisany", "kolejka", "wlaczony", "anulowane", "przyjety", "pracuje"} | _K,
}
BRAMA_KONCOWE = {"completed", "failed", "cancelled", "interrupted"}
ZDARZENIA_KONCOWE = {f"run.{s}" for s in BRAMA_KONCOWE}

TRZYMANE = ("wstrzymane", "misja")      # powody kolejki, które zdejmuje tylko właściciel („Wyślij teraz”)
# czemu wiadomość nie może teraz dołączyć do trwającej tury (`Rejestr.do_dopisania`): zdanie dla właściciela PL/EN
POWODY_DOPISKU = {
    "": ("Agent teraz nie pracuje, wiadomość pójdzie normalnie.",
         "The agent is not working right now, the message will be sent normally."),
    "zgoda": ("Agent czeka na Twoją decyzję, wiadomość pójdzie po niej.",
              "The agent is waiting for your decision, the message goes after it."),
    "zatrzymywanie": ("Agent właśnie się zatrzymuje, wiadomość pójdzie zaraz po nim.",
                      "The agent is stopping, the message goes right after."),
    "wysylanie": ("Tura dopiero rusza, wiadomość dopisze się sama, gdy agent zacznie pracę.",
                  "The turn is just starting, the message is added by itself once the agent is working."),
    "terminal": ("Sesję trzyma terminal, wiadomość wejdzie, gdy terminal ją zwolni.",
                 "The terminal holds the session, the message goes in once it is released."),
    "stara_skrzynka": ("Tura zaczęta na starej wersji skrzynki nie przyjmuje dopisków, wiadomość wejdzie zaraz po niej.",
                       "A turn started on the old inbox version takes no additions, the message goes right after it."),
    "inny_kanal": ("Sesję zajmuje tura z innego kanału, wiadomość wejdzie zaraz po niej.",
                   "A turn from another channel holds the session, the message goes right after it."),
}

# `/effort` i `/fast` w panelu (komendy.py) dla członka rozmowy z Hermesem: {wysilek, fast} w `meta` rozmowy pod
# `opcje:<wątek>:<agent>` (obok wyboru modelu); przebieg wysyła je w `model_options` ciała `/v1/runs` (brama.cialo)
OPCJE_META = "opcje:"
WYSILKI_HERMESA = ("none", "minimal", "low", "medium", "high", "xhigh", "max")
TRYBY_WYBOR = ("lekki", "pelny")
PROFIL_LEKKI = "jarvo-lekki"
WERSJA_LEKKIEJ = "v1"
LEKKI_WIDZIAL_META = "lekki_widzial:"
TRYB_OSTATNI_META = "tryb_ostatni:"


def _czy_budzenie(p: Mapping | None) -> bool:
    """Przebieg budzenia kanbana zlecony przez panel HQ (ma niższy priorytet niż wiadomości właściciela)."""
    return bool(p and (p.get("zrodlo") == "budzenie" or p.get("lancuch_zrodlo") == "budzenie"))


def _powod_omp(st: Mapping | None) -> str:
    """Powód przyjętej wiadomości w skrzynce sesji omp: `terminal`, `kolejka` (za trwającą turą) albo "" (wolna sesja
    właśnie ją bierze, `start` z `omp_sesje.przebieg`: bez linii „Czeka w kolejce”)."""
    st = st or {}
    if st.get("terminal"):
        return "terminal"
    return "" if st.get("start") or st.get("stan") == "pracuje" else "kolejka"


def tura_tla(p: Mapping | None) -> str:
    """Id tury sesji omp, którą przebieg tylko śledzi (`Rejestr.tura_omp`: tura bez wiadomości z panelu); "" = zwykły
    przebieg. Z `lancuch_id`, bo `payload` skończonych przebiegów znika po kilku dniach; dopisek do takiej tury
    dziedziczy jej łańcuch, ale ma źródło `wlasciciel`."""
    p = p or {}
    lancuch = str(p.get("lancuch_id") or "")
    if not lancuch.startswith(TURA_OMP) or p.get("zrodlo") != "system" or p.get("wpis_id"):
        return ""
    return lancuch[len(TURA_OMP):]


def opcje_czlonka(db, wid: str, agent: str) -> dict:
    """{wysilek: poziom albo "", fast: bool albo None, tryb: "lekki"|"pelny"|""} wybrane w panelu dla członka."""
    try:
        d = json.loads(db.meta(f"{OPCJE_META}{wid}:{agent}") or "null")
    except ValueError:
        d = None
    d = d if isinstance(d, dict) else {}
    w, f, t = str(d.get("wysilek") or ""), d.get("fast"), str(d.get("tryb") or "")
    return {"wysilek": w if w in WYSILKI_HERMESA else "", "fast": f if isinstance(f, bool) else None,
            "tryb": t if t in TRYBY_WYBOR else ""}


def ustaw_opcje_czlonka(db, wid: str, agent: str, **zmiany) -> dict:
    d = {**opcje_czlonka(db, wid, agent), **zmiany}
    d = {k: v for k, v in d.items() if v not in (None, "")}
    if d:
        db.ustaw_meta(f"{OPCJE_META}{wid}:{agent}", json.dumps(d))
    else:
        db.usun_meta(f"{OPCJE_META}{wid}:{agent}")
    return opcje_czlonka(db, wid, agent)


def tryb_czlonka(db, wid: str, agent: str) -> str:
    """Ręczny tryb członka w wątku (`lekki` | `pelny` | `""` = auto)."""
    return str(opcje_czlonka(db, wid, agent).get("tryb") or "")


def wybor_czlonka(db, wid: str, agent: str) -> dict | None:
    """Wybór panelu do ciała przebiegu: model (`/model`) i opcje (`/effort`, `/fast`); None = nic nie wybrano."""
    d = {**(db.model_czlonka(wid, agent) or {}), **{k: v for k, v in opcje_czlonka(db, wid, agent).items()
                                                     if k != "tryb" and v not in (None, "")}}
    return d or None


def limit_domyslny(cpu: int | None = None) -> int:
    """Limit przebiegów w bramie: domyślna pula wątków bramy Hermesa to `min(32, cpu + 4)` (tury `/v1/runs`,
    budzenia z kanbana, zakładanie i przypinanie sesji, streszczenia kompresji), trzy wątki zostają wolne;
    najwyżej 8."""
    if cpu is None:
        cpu = (getattr(os, "process_cpu_count", None) or os.cpu_count)() or 1
    return max(1, min(8, min(32, int(cpu) + 4) - 3))


LIMIT = limit_domyslny()
ODSTEPY_BRAMY = (1, 2, 4, 8, 16, 30)
BRAMA_LIMIT_S = 120.0
BRAMA_MLODA_S = 300.0
LIMIT_429_S = 600.0
KONFLIKT_S = 60.0
CZEKA_NA_TURE_S = 5.0
CISZA_S = 90.0
ZGUBIONY_404_S = 60.0
ZGUBIONY_S = 600.0
ODPYTANIE_S = 2.0
DELTA_S = 0.016        # tekst do jednej klatki; myśli przychodzą już po scaleniu w jarvo-sesje
CISZA_POSTEP_S = 5.0   # po tylu sekundach bez zdarzeń pasek „Pracuje” pokazuje postęp generowania
METRYKI_ODSTEP_S = 2.0 # odpytywanie `/metrics` serwera lokalnego podczas ciszy co najwyżej raz na 2 s
OMP_ODSTEP_S = 0.5     # pełny odczyt stanu sesji omp (skrzynka, wpis, gorące pola) i odpytywanie przebiegu w skrzynce
OMP_SZYBKO_S = 0.05    # w trakcie tury: `stat` pliku tury, ogon czytany tylko, gdy plik urósł
OMP_BRAK_S = 10.0      # wiadomości nie ma w skrzynce (albo tury w stan.json) tyle sekund z rzędu = `zgubione` (`przerwane`)
TURA_OMP = "tura:"     # `lancuch_id` przebiegu, który śledzi turę sesji omp bez wiadomości z panelu: `tura:<id tury>`
GRANICE_MAKS = 200     # granice tekst/narzędzie pamiętane w dzienniku przebiegu
TEKST_MAKS = 256 * 1024
# błąd startu tury w Hermesie bez skutków (wyścig importów Pythona w bramie): tura ponawia się sama raz
BLAD_PRZEJSCIOWY = "deadlock detected by _ModuleLock"
MYSL_MAKS = 2048
# myśl na żywo idzie do panelu do ostatniej spacji co najmniej tyle znaków przed końcem: klucz albo numer karty
# rozcięty między dwie paczki (32 ms) jest utajniany w całości (12.12 przegląd)
MYSL_ZAKLADKA = 24                                # numer karty ze spacjami ma do 23 znaków
PODGLAD_MAKS = 500
KOD_NA_ZYWO_MAKS = 2_000_000     # kod pisany w argumentach narzędzia pamiętany w dzienniku (koniec, gdy dłuższy)
KOD_MIGAWKA_MAKS = 256 * 1024    # koniec tego kodu w migawce przebiegu (przeładowanie strony w trakcie pisania)
# kod na żywo przechodzi przez `utajnij` w kawałkach ciętych na końcu linii (klucz albo numer karty nie leży na
# granicy dwóch paczek); ostatnie KOD_ZAKLADKA znaków czeka na dalszy ciąg, linia dłuższa niż KOD_LINIA_MAKS idzie
# cięta na odstępie, a reszta wychodzi przy `tool.started` i w migawce
KOD_ZAKLADKA = 256
KOD_LINIA_MAKS = 8192
DZIENNIK_PO_KONCU_S = 300.0
ZGODA_DOMYSLNIE_S = 300.0
ZGODA_TOLERANCJA_S = 1.0         # brama liczy swój czas od chwili po zdarzeniu `approval.request`
WYGASLE_PAMIEC_S = 3600.0        # wygasłe prośby o zgodę pamiętane godzinę (późne zdarzenia tej samej prośby)
# Los dopisku po końcu tury kontrola sprawdza co sekundę. Po tylu niejasnych odpowiedziach z rzędu decyduje właściciel:
PROB_ODBIORU = 5                 # brama odpowiada błędem albo nie da się odczytać historii
CZAS_ODBIORU_S = 180.0           # od pierwszego sprawdzenia po turze, nie od wysłania wiadomości
PROB_BRAKU = 2                   # brama nie ma dopisku ani w turze, ani w buforze: drugi odczyt i idzie osobno
STOP_PONOW_S = 5.0
STOP_PROBY = 5
STOP_PONOW_WOLNO_S = 30.0        # po STOP_PROBY szybkich próbach: wolne ponawianie, dopóki przebieg się nie skończy
STOP_SIEROTA_S = 3600.0          # stop przebiegu bez wiersza (wątek usunięty na stałe): ponawiany najwyżej godzinę
PRZERWA_429_S = 60.0             # 429 po dłuższym czekaniu z innego powodu (tura, wstrzymane) zaczyna budżet od nowa
PONOW_WEWN_S = 2.0               # jedno samo ponowienie wysyłki po nieoczekiwanym wyjątku (np. RuntimeError 29.11)
DLUGO_S = float(os.environ.get("JARVO_HQ_DLUGO_S") or 7200)
OKNO_SHA = 2.0
KONTYNUACJA = "Poprzednia tura nie dokończyła się ({powod}). Odpowiedz jeszcze raz na moją ostatnią wiadomość."
# tura po krokach bez żadnej odpowiedzi (16.12 17:46: limit 200 wywołań, Hermes skończył bez tekstu): panel sam prosi
# agenta o odpowiedź, raz, żeby właściciel nie został z ciszą
KONTYNUACJA_BEZ_ODPOWIEDZI = ("Poprzednia tura skończyła się po {kroki} krokach bez odpowiedzi do mnie. Napisz krótko, "
                              "co zrobiłeś, co zostało i czy kontynuujesz; dokończ, jeśli zostało niewiele.")
# zwykła rozmowa (1.12 właściciel: „czasami chcę coś po prostu napisać, niekoniecznie do agenta”): tura profilu
# koordynatora jak zwykły czat z modelem. Brama Hermesa nie ma tury bez promptu profilu ani bez jego narzędzi, więc
# tryb to ta instrukcja i brak części koordynatora w bloku (wzmianka @jarvo w tej rozmowie wraca do pełnej roli)
CZAT = ("Tryb: zwykła rozmowa. Właściciel pisze tu jak w zwykłym czacie z modelem, nie zleca pracy floty. Odpowiadaj "
        "sam i wprost, z historii tej rozmowy i załączników. Nie zlecaj zadań specjalistom, nie zakładaj kart ani misji, "
        "nie prowadź listy zadań, nie pisz raportów ani ocen. Narzędzi używaj tylko do tego, o co właściciel wprost prosi. "
        "Konkretną rzecz, o którą prosi (plik, strona, kod, tekst, odczyt), zrób sam swoimi narzędziami i podaj wynik. "
        "Na @jarvo odsyłaj tylko, gdy prosi o pracę kilku specjalistów floty albo gdy nie masz potrzebnego narzędzia. "
        "Nie przedstawiaj się jako Jarvo ani szef floty: odpowiadaj jak zwykły asystent. Pamięć i wiedzę o właścicielu "
        "możesz czytać, ale niczego z tej rozmowy nie zapisuj w pamięci ani w wiedzy i nie zakładaj przypomnień ani "
        "zadań na później.")
# 29.11: specjalista skończył turę zdaniem „Przewijam w dół, gdzie powinien być status.” i stał 7 minut; tura zakończona
# zapowiedzią własnego kroku (nie wynikiem i nie pytaniem) dostaje od panelu polecenie dokończenia, najwyżej 2 razy z rzędu
DOKONCZ = ("(System) Twoja tura skończyła się zapowiedzią kroku bez jego wykonania: „{zdanie}”. Zrób ten krok teraz "
           "i pracuj dalej do końca zadania; turę kończysz wynikiem albo pytaniem do mnie.")
DOKONCZ_MAKS = 2
ZAPOWIEDZ_RE = re.compile(
    r"^(?:Teraz |Najpierw |Zaraz |Dalej |Więc )?(?!Dziękuj|Proponuj|Rekomenduj|Sugeruj|Polecam|Potwierdzam)"
    r"(?:Przewijam|Sprawdzam|Otwieram|Biorę|Klikam|Wchodzę|Pobieram|Robię|Zaczynam|Uruchamiam|Szukam|Wracam|Przechodzę|"
    r"Ładuję|Zapisuję|Odpalam|Puszczam|Czytam|Patrzę|Przeglądam|Naprawiam|Poprawiam|Czekam|Zbieram|Liczę|Piszę|"
    r"Lecę|Idę|Ruszam|Działam|Szukam|"
    r"[A-ZĄĆĘŁŃÓŚŹŻ]\w+uję)\b")
# 29.11: na „masz znalesc conjamniej 30/40 opcji do wyboru” Jarvo trzy razy oddał listę prawie z jednego sklepu, z kolorami
# jednego modelu jako osobnymi pozycjami; zamówiona lista z liczbą opcji kończy się wynikiem `lista.py wynik` (skill
# lista-wyboru) ze stemplem, a lista bez stempla dostaje od panelu jedno polecenie dokończenia skillem
LISTA_DOKONCZ = ("(System) Zamówienie listy do wyboru („{cytat}”) nie jest skończone: Twoja odpowiedź nie ma stempla "
                 "„Lista sprawdzona: …” ze skryptu `lista.py wynik`. Dokończ listę skillem `lista-wyboru`: `start` z każdą "
                 "kategorią i każdym źródłem z zamówienia, `dodaj` każdy model oglądany w sklepie, `sprawdz` aż przejdzie, "
                 "a w odpowiedzi cały wynik `wynik` ze stemplem.")
LISTA_OKNO_S = 7200.0            # zamówienie listy z wiadomości właściciela z ostatnich 2 h (dopiski i poprawki też)
LISTA_MIN = 10                   # „daj 3 opcje” to nie lista do wyboru
LISTA_LINKI = 3                  # odpowiedź z co najmniej tyloma linkami to lista
LISTA_CENY = 5                   # albo z tyloma liniami z ceną (29.11: lista 18 pozycji bez linków ominęła bramkę)
CENA_RE = re.compile(r"\d[\d\s]*(?:[.,]\d{2})?\s*(?:zł|zl|pln|€|eur)\b|\$\s*\d", re.I)
LICZBY_SLOWAMI = {"kilkanascie": 15, "kilkadziesiat": 30, "dziesiec": 10, "pietnascie": 15, "dwadziescia": 20,
                  "trzydziesci": 30, "czterdziesci": 40, "piecdziesiat": 50, "sto": 100}
# liczba albo zakres („30/40”, „30-40”, „30 do 40”, „min37”) i do dwóch słów przed rzeczownikiem listy; tekst spłaszczony
# (małe litery, bez polskich znaków), bo właściciel pisze wielkimi literami, bez ogonków i z literówkami
ZAMOWIENIE_LISTY_RE = re.compile(
    r"(?:(?<![\d.,:])(\d{1,3})|\b(" + "|".join(LICZBY_SLOWAMI) + r"))"
    r"(?:\s*[-–/]\s*(\d{1,3})|\s+(?:do|albo|lub|czy)\s+(\d{1,3}))?"
    r"(?:\s+[a-z]+){0,2}?\s+(?:opcj|ofert|propozycj|pozycj|produkt|model|rzecz|ogloszen|aukcj|przedmiot)")
STEMPEL_LISTY_RE = re.compile(r"Lista sprawdzona: (\d+) pozycji, (\d+) sklepów, kategorie: ")
LINK_RE = re.compile(r"https?://[^\s)\]>\"'<]+")
PRZYCZYNY = {      # turn_exit_reason → krótka przyczyna po polsku (nieznana: „Praca się nie udała” + szczegóły)
    "max_iterations": "Skończył się limit kroków", "max_iterations_reached": "Skończył się limit kroków",
    "iteration_budget": "Skończył się limit kroków",
    "iteration_budget_exhausted": "Skończył się limit kroków", "budget_exhausted": "Skończył się limit kroków",
    "provider_error": "Model przestał odpowiadać", "model_error": "Model przestał odpowiadać",
    "empty_response": "Model nic nie odpowiedział", "timeout": "Model przestał odpowiadać",
    "context_overflow": "Rozmowa jest za długa dla modelu", "context_length_exceeded": "Rozmowa jest za długa dla modelu",
    "auth_error": "Brak klucza albo zły klucz modelu", "credentials": "Brak klucza albo zły klucz modelu",
    "rate_limited": "Dostawca modelu ogranicza zapytania", "interrupted": "Tura przerwana",
}
# 9.12 19:25, Hacker po przełączeniu na model z oknem 272 tys.: historia 476 tys. tokenów, Hermes streszczał ją 2 minuty,
# panel pisał „Kończy poprzednie zadanie”, właściciel nacisnął Stop i dostał „Praca się nie udała” po angielsku
_ZA_DUZA_RE = re.compile(r"context_compression_timeout|too large to compress|could not bring this session under", re.I)
_ZA_DUZA_LICZBY_RE = re.compile(r"~?([\d][\d,. ]*)\s*tokens\s*vs\.?\s*([\d][\d,. ]*)")
PROG_STRESZCZANIA = 0.8          # część okna modelu, od której Hermes streszcza historię przed turą


def _tys(liczba: str | int) -> str:
    try:
        return f"{round(int(re.sub(r'[^0-9]', '', str(liczba))) / 1000)} tys."
    except ValueError:
        return "?"


def blad_za_duzej_rozmowy(surowy: str, powod: str | None = None) -> dict | None:
    """Tura przerwana przy streszczaniu historii (`context_compression_timeout`): jedno zdanie po polsku z liczbami
    i tym, co zrobić; None dla innych błędów."""
    tekst = f"{powod or ''} {surowy or ''}"
    if not _ZA_DUZA_RE.search(tekst):
        return None
    m = _ZA_DUZA_LICZBY_RE.search(tekst)
    ile = f" (ok. {_tys(m[1])} tokenów, okno modelu {_tys(m[2])})" if m else ""
    ile_en = f" (about {_tys(m[1]).replace(' tys.', 'k')} tokens, model window {_tys(m[2]).replace(' tys.', 'k')})" if m else ""
    return {"kod": "rozmowa_za_duza",
            "komunikat": f"Rozmowa jest za duża dla tego modelu{ile}, a streszczanie historii nie doszło do końca. "
                         "Wybierz model z większym oknem albo zacznij nową rozmowę.",
            "komunikat_en": f"The conversation is too large for this model{ile_en} and summarizing the history did not "
                            "finish. Pick a model with a larger window or start a new conversation.",
            "szczegoly": str(surowy or "")}


_DOSTAWCY_NAZWY = {
    "openai-codex": "ChatGPT", "anthropic": "Claude", "anthropic-api": "Anthropic API",
    "openrouter": "OpenRouter", "openai": "OpenAI API", "openai-api": "OpenAI API",
    "commandcode": "Command Code", "numes": "Numes", "deepseek": "DeepSeek API", "gemini": "Gemini API",
    "google": "Gemini API", "xai": "xAI API", "xai-oauth": "xAI Grok", "nous": "Nous Portal",
    "qwen-oauth": "Qwen", "minimax-oauth": "MiniMax", "local-ai": "Local AI",
    "agy-acp": "Antigravity (agy)", "omp-acp": "omp", "copilot-acp": "GitHub Copilot",
}
_OAUTH_DOSTAWCY = frozenset({"openai-codex", "nous", "xai-oauth", "qwen-oauth", "minimax-oauth", "google-gemini-cli"})
_PROGRAMY = frozenset({"agy-acp", "omp-acp", "copilot-acp"})
_KONTA = _OAUTH_DOSTAWCY | _PROGRAMY
_BLAD_KONTA_RE = re.compile(r"\b(?:error code|http|status)\D{0,12}401\b|\bunauthorized\b|\b(?:token expired|expired token)\b", re.I)
_BLAD_LOGOWANIA_RE = re.compile(
    r"no codex oauth token|no codex credentials|codex_auth_missing|codex auth is missing|"
    r"provider authentication failed|oauth credentials not found|not authenticated|not logged in|"
    r"missing[_ ]provider[_ ]credentials|no api key|missing api key|invalid[_ ]api[_ ]key|"
    r"credentials not found|authentication failed|no xai oauth credentials|"
    r"nous portal not configured|qwen cli credentials not found|"
    r"run[:` ]+hermes (?:model|auth)",
    re.I,
)
_DOSTAWCA_W_BLEDZIE = (
    ("openai-codex", re.compile(r"\b(?:openai-codex|codex|chatgpt)\b", re.I)),
    ("anthropic", re.compile(r"\b(?:anthropic|claude)\b", re.I)),
    ("openrouter", re.compile(r"\bopenrouter\b", re.I)),
    ("commandcode", re.compile(r"\bcommand ?code\b", re.I)),
    ("nous", re.compile(r"\bnous\b", re.I)),
    ("xai-oauth", re.compile(r"\bxai[- ]oauth\b", re.I)),
    ("qwen-oauth", re.compile(r"\bqwen[- ]oauth|qwen cli\b", re.I)),
    ("deepseek", re.compile(r"\bdeepseek\b", re.I)),
    ("gemini", re.compile(r"\bgemini\b", re.I)),
    ("openai", re.compile(r"\bopenai\b", re.I)),
)


def _wykonawca(runtime: Any) -> dict | None:
    """Hermes /v1/runs: tylko faktycznie obsłużona para, nigdy echo żądania ani surowa konfiguracja."""
    if not isinstance(runtime, Mapping):
        return None
    def para(d):
        if not isinstance(d, Mapping):
            return None
        dost, model = d.get("provider"), d.get("model")
        if not (isinstance(dost, str) and re.fullmatch(r"[\w.:-]{1,80}", dost)
                and isinstance(model, str) and re.fullmatch(r"[\w./:+@-]{1,200}", model)):
            return None
        return _nazwa_dostawcy(dost.lower().removeprefix("custom:")), model

    wynik = para(runtime)
    if not wynik:
        return None
    wybrany = para(runtime.get("requested"))
    dane = {"dostawca": wynik[0], "model": wynik[1]}
    if wybrany and wybrany != wynik:
        dane["wybrano"] = " · ".join(wybrany)
    return dane


def _nazwa_dostawcy(slug: str) -> str:
    s = str(slug or "").strip().lower()
    if s in _DOSTAWCY_NAZWY:
        return _DOSTAWCY_NAZWY[s]
    return str(slug or "Dostawca modelu")


# Dostawcy na tym komputerze (serwer zgodny z OpenAI bez logowania): ich błąd nigdy nie jest „brakiem logowania",
# tylko powodem z serwera (nie odpowiada, wczytuje model, nie ma modelu, za małe okno). Ta sama lista co
# komendy.LOKALNI_DOSTAWCY; „local-ai@8080" to serwer wykryty, jeszcze niepodpięty.
_LOKALNI = frozenset({"local-ai", "ollama", "lmstudio", "llamacpp", "vllm"})
_LOK_OKNO_RE = re.compile(r"context window of ([\d,.]+) tokens.{0,80}?minimum ([\d,.]+)", re.I | re.S)
_LOK_WCZYTUJE_RE = re.compile(r"loading model|model is loading|\b503\b|service unavailable", re.I)
_LOK_BRAK_MODELU_RE = re.compile(r"model[^.\n]{0,80}(?:not found|does not exist|not loaded)|unknown model|no such model|"
                                 r"\b404\b", re.I)
_LOK_POLACZENIE_RE = re.compile(r"connection (?:error|refused|reset|aborted)|connecterror|apiconnectionerror|"
                                r"failed to establish|max retries|errno 111|errno 61|10061|timed? ?out|timeout|"
                                r"server disconnected|remoteprotocolerror|cannot connect|nie odpowiada", re.I)
_LOK_PAMIEC_RE = re.compile(
    r"compute error|backend is in error state|insufficient memory|"
    r"kiogpucommandbuffercallbackerroroutofmemory|command buffer[^\n]*failed|"
    r"outofdevicememory|device memory allocation[^\n]*failed|"
    r"failed to allocate|out of memory",
    re.I,
)


def czy_lokalny(dostawca: str) -> bool:
    s = str(dostawca or "").strip().lower().removeprefix("custom:")
    return s in _LOKALNI or s.startswith("local-ai@")


def blad_serwera_lokalnego(surowy: str = "", dostawca: str = "local-ai", *, model: str = "", adres: str = "") -> dict:
    """Błąd tury przez model na tym komputerze: prawdziwy powód po polsku i angielsku (kod `lokalny_*`), z działaniem
    w dymku (uruchom ponownie serwer, Ustawienia › Model). Pusty `surowy` = serwer nie odpowiada."""
    tekst = str(surowy or "")
    gdzie, gdzie_en = (f" pod {adres}", f" at {adres}") if adres else ("", "")
    m_okno = _LOK_OKNO_RE.search(tekst)
    if m_okno:
        n, mn = m_okno.group(1), m_okno.group(2)
        kod = "lokalny_okno"
        pl = (f"Model na tym komputerze ma okno {n} tokenów, a Jarvo potrzebuje co najmniej {mn}. Zainstaluj model "
              "jeszcze raz w Ustawienia › Model, instalator ustawi większe okno.")
        en = (f"The local model has a {n}-token window and Jarvo needs at least {mn}. Install the model again in "
              "Settings › Model, the installer sets a larger window.")
    elif _LOK_WCZYTUJE_RE.search(tekst):
        kod = "lokalny_wczytuje"
        pl = "Model na tym komputerze jeszcze się wczytuje do pamięci. Poczekaj chwilę i kliknij Ponów."
        en = "The local model is still loading into memory. Wait a moment and click Retry."
    elif _LOK_BRAK_MODELU_RE.search(tekst):
        kod = "lokalny_model"
        jaki, jaki_en = (f"modelu {model}", f"the model {model}") if model else ("tego modelu", "this model")
        pl = f"Serwer modelu{gdzie} nie ma {jaki}. Wybierz model z listy w Ustawienia › Model."
        en = f"The model server{gdzie_en} does not have {jaki_en}. Pick a model from the list in Settings › Model."
    elif _LOK_PAMIEC_RE.search(tekst):
        kod = "lokalny_pamiec"
        pl = "Model na tym komputerze przestał liczyć (za mało pamięci karty). Uruchamiam go ponownie z mniejszym oknem."
        en = ("The model on this computer stopped computing (not enough GPU memory). "
              "Restarting it with a smaller context window.")
    elif not tekst.strip() or _LOK_POLACZENIE_RE.search(tekst):
        kod = "lokalny_serwer"
        pl = f"Serwer modelu na tym komputerze nie odpowiada{gdzie}. Uruchom go ponownie albo otwórz Ustawienia › Model."
        en = f"The model server on this computer is not responding{gdzie_en}. Restart it or open Settings › Model."
    else:
        kod = "lokalny_blad"
        krotko = " ".join(tekst.split())[:160]
        pl = f"Serwer modelu na tym komputerze zwrócił błąd: {krotko}"
        en = f"The model server on this computer returned an error: {krotko}"
    out: dict[str, Any] = {"kod": kod, "komunikat": pl, "komunikat_en": en,
                           "dostawca": str(dostawca or "local-ai").strip().lower()}
    if tekst:
        out["szczegoly"] = tekst
    return out


def odmowa_dostawcy(surowy: str, powod: str | None = None, dostawca: str = "") -> dict | None:
    """Odmowa modelu w sieci (za dużo zapytań, brak środków, zły klucz, awaria, brak sieci) zwykłym zdaniem PL i EN:
    pierwsza_sesja.odmowa_dostawcy; None = inny błąd albo model na tym komputerze (blad_serwera_lokalnego)."""
    if czy_lokalny(dostawca):
        return None
    slug = str(dostawca or "").strip().lower().removeprefix("custom:")
    return _pierwsza().odmowa_dostawcy(surowy, powod, _nazwa_dostawcy(slug) if slug and slug != "custom" else "",
                                       logowanie=slug in _KONTA)


def _pierwsza():
    """pierwsza_sesja.py wtyczki (załadowana przez plugin_api jako jarvo_hq_pierwsza_sesja albo z pliku obok)."""
    import importlib.util
    import sys
    mod = sys.modules.get("jarvo_hq_pierwsza_sesja")
    if mod is None:
        spec = importlib.util.spec_from_file_location("jarvo_hq_pierwsza_sesja",
                                                      Path(__file__).with_name("pierwsza_sesja.py"))
        mod = importlib.util.module_from_spec(spec)
        sys.modules["jarvo_hq_pierwsza_sesja"] = mod
        spec.loader.exec_module(mod)
    return mod


def blad_braku_logowania(dostawca: str = "", sposob: str = "oauth", *, szczegoly: str = "", glowny: bool = False) -> dict:
    """Błąd `brak_logowania` w jednym zdaniu po polsku i angielsku (bez wiszenia w `czeka_na_ture`). Dostawca na
    tym komputerze nie ma logowania: dla niego błąd serwera lokalnego (blad_serwera_lokalnego)."""
    if czy_lokalny(dostawca):
        return blad_serwera_lokalnego(szczegoly, dostawca)
    nazwa = _nazwa_dostawcy(dostawca) if dostawca else "Dostawca modelu"
    nazwa_en = _nazwa_dostawcy(dostawca) if dostawca else "The model provider"
    if sposob == "lokalny":
        pl = f"{nazwa} nie odpowiada: uruchom serwer w Ustawienia › Model albo wybierz inny model."
        en = f"{nazwa_en} is not responding: start the server in Settings › Model or pick another model."
    elif dostawca in _PROGRAMY:
        pl = f"Zaloguj się ponownie w programie {nazwa} i kliknij Ponów albo wybierz inny model w Ustawienia › Model."
        en = f"Sign in to {nazwa} again and click Retry, or pick another model in Settings › Model."
    elif sposob == "klucz":
        pl = f"{nazwa} nie ma klucza API: dodaj klucz w Ustawienia › Model albo wybierz inny model."
        en = f"{nazwa_en} has no API key: add a key in Settings › Model or pick another model."
    else:
        pl = f"{nazwa} nie jest zalogowany: zaloguj się w Ustawienia › Model albo wybierz inny model."
        en = f"{nazwa_en} is not signed in: sign in under Settings › Model or pick another model."
    if glowny:
        pl = (f"Główny model Jarva ({nazwa}) nie jest zalogowany, a Hermes sprawdza go przed każdą rozmową, także "
              "z modelem na tym komputerze: zaloguj się w Ustawienia › Model albo ustaw tam model lokalny jako główny.")
        en = (f"Jarvo's main model ({nazwa_en}) is not signed in, and Hermes checks it before every conversation, even "
              "with a model on this computer: sign in under Settings › Model or make the local model the main one there.")
    out: dict[str, Any] = {"kod": "brak_logowania", "komunikat": pl, "komunikat_en": en}
    if dostawca:
        out["dostawca"] = str(dostawca).strip().lower()
    if szczegoly:
        out["szczegoly"] = szczegoly
    return out


def blad_uwierzytelnienia(surowy: str, powod: str | None = None, dostawca: str = "", *, model: str = "",
                          adres: str = "") -> dict | None:
    """Rozpoznaje błąd braku logowania albo klucza API z odpowiedzi bramy Hermesa (`_ProviderAuthResolutionError`,
    `no Codex OAuth token found`, `auth_error`, `credentials`), zamiast gubić go pod ogólnym „Praca się nie udała”.
    Dostawca na tym komputerze nie ma logowania: błąd połączenia, wczytywania, modelu, okna albo „logowania” to dla
    niego błąd serwera lokalnego (blad_serwera_lokalnego); inne powody tury (limit kroków itd.) zostają wołającemu."""
    tekst = str(surowy or "")
    p = str(powod or "").strip().lower()
    if czy_lokalny(dostawca):
        # 9.12: Hermes sprawdza głównego dostawcę profilu przed każdą turą, także z modelem lokalnym; jego błąd
        # logowania („No Codex credentials stored”) to nie błąd serwera na tym komputerze
        glowny = next((kand for kand, wzor in _DOSTAWCA_W_BLEDZIE if wzor.search(tekst)), "") \
            if _BLAD_LOGOWANIA_RE.search(tekst) else ""
        if glowny and not czy_lokalny(glowny):
            return blad_braku_logowania(glowny, "oauth" if glowny in _OAUTH_DOSTAWCY else "klucz", szczegoly=tekst,
                                        glowny=True)
        if (p in ("auth_error", "credentials", "provider_error", "model_error", "timeout") or not tekst.strip()
                or any(w.search(tekst) for w in (_BLAD_LOGOWANIA_RE, _LOK_OKNO_RE, _LOK_WCZYTUJE_RE,
                                                 _LOK_BRAK_MODELU_RE, _LOK_POLACZENIE_RE, _LOK_PAMIEC_RE))):
            return blad_serwera_lokalnego(tekst, dostawca, model=model, adres=adres)
        return None
    if not str(dostawca or "").strip() and _LOK_PAMIEC_RE.search(tekst):
        return blad_serwera_lokalnego(tekst, "local-ai", model=model, adres=adres)
    slug = str(dostawca or "").strip().lower().removeprefix("custom:")
    if (p not in ("auth_error", "credentials") and not _BLAD_LOGOWANIA_RE.search(tekst)
            and not (slug in _KONTA and _BLAD_KONTA_RE.search(tekst))):
        return None
    if not slug:
        for kand, wzor in _DOSTAWCA_W_BLEDZIE:
            if wzor.search(tekst):
                slug = kand
                break
    sposob = "oauth"
    if slug not in _KONTA and re.search(r"api[_ ]key|klucz", tekst, re.I):
        sposob = "klucz"
    return blad_braku_logowania(slug, sposob, szczegoly=tekst)


RYZYKA = (         # pattern_key / opis polecenia → zdanie o ryzyku (karta zgody); reszta: zdanie ogólne
    # natywnie (docs/NATYWNIE.md W17) także polecenia Windows (Remove-Item, del, rd /s, icacls, takeown, reg delete,
    # Set-ExecutionPolicy, Stop-Process, taskkill) i macOS (diskutil, launchctl), a na końcu zapis pliku z wtyczki
    # zgód (klucz plugin_rule:jarvo-zgody:write_file|patch:…); ta sama lista w hq/web/src/15-os.js (Os.ryzyko)
    (re.compile(r"rm\b|(?<!reg )(?<!reg\.exe )delet|remov|unlink|rmdir|shred|\bdel\b|\berase\b|\brd\s+/s", re.I),
     "Agent chce usunąć pliki"),
    (re.compile(r"sudo|root|chmod|chown|privileg|icacls|takeown|\breg(?:\.exe)?\s+(?:delete|add)\b|"
                r"set-executionpolicy|runas|diskutil", re.I),
     "Agent chce uruchomić polecenie z uprawnieniami administratora"),
    (re.compile(r"git.?push|force.?push|publish|deploy", re.I), "Agent chce wysłać zmiany na zewnątrz"),
    (re.compile(r"curl|wget|network|http|ssh|scp|invoke-webrequest|\biwr\b", re.I),
     "Agent chce połączyć się z innym komputerem albo pobrać plik"),
    (re.compile(r"kill|shutdown|reboot|systemctl|stop-process|restart-computer|launchctl", re.I),
     "Agent chce zatrzymać albo zrestartować program"),
    (re.compile(r":write_file:|:patch:|write_file|\bpatch\b", re.I), "Agent chce zapisać albo zmienić plik"),
)
RYZYKO_DOMYSLNE = "Agent chce uruchomić polecenie, które wymaga Twojej zgody"
CZAS_ZGODY_RE = re.compile(r"^approvals:\s*\n((?:[ \t]+.*\n?)*)", re.M)
_NIEZNANE = object()             # `pending_steer` nieznane (koniec bez statusu bramy): dopiski rozstrzyga oś czasu


def przyczyna(powod: str | None) -> str:
    return PRZYCZYNY.get(str(powod or ""), "Nieznana przyczyna")


def prosby(p: Mapping) -> list[dict]:
    """Wszystkie prośby, które czekają na właściciela, od najstarszej."""
    z = p.get("zgoda") or {}
    return [] if not z or z.get("wygasla") else [{k: v for k, v in z.items() if k != "nastepne"}, *(z.get("nastepne") or [])]


def pole_zgody(lista: list[dict]) -> dict | None:
    return {**lista[0], **({"nastepne": lista[1:]} if lista[1:] else {})} if lista else None


def numer_prosby(ev: Mapping) -> str:
    """Numer prośby o zgodę: Hermes 1.0.8 podaje go jako `prompt_id`, wcześniejszy jako `request_id`."""
    return str(ev.get("request_id") or ev.get("prompt_id") or "")


# Prośby wtyczki zgód poznajemy po opisie: w turze rozmowy Hermes 1.0.8 nie podaje `pattern_key`.
PLATNOSC_RE = re.compile(r"jarvo-zgody \([^)]*\): (?:zapłata: |płatność albo zakup \()")
USUNIECIE_KONTA_RE = re.compile(r"jarvo-zgody \([^)]*\): usunięcie konta \(")
JEDNORAZOWA_RE = re.compile(rf"{PLATNOSC_RE.pattern}|{USUNIECIE_KONTA_RE.pattern}|jarvo-zgody \([^)]*\): telefon: ryzykowna akcja ")
WYBORY_JEDNORAZOWE = ["once", "deny"]
# polecenie albo czynność z opisu wtyczki: samo `command` niesie wtedy tylko nazwę narzędzia
TRESC_PROSBY_RE = re.compile(r"(?:bramka needs_confirm telefonu\): |: (?:płatność albo zakup|usunięcie konta) \(.*?\): `)(.+?)(?:`?\. Zgoda = |$)", re.S)


def ryzyko(zgoda: Mapping) -> str:
    opis = str(zgoda.get("description") or "")
    if PLATNOSC_RE.match(opis):
        return "Agent chce zapłacić albo coś kupić"
    if USUNIECIE_KONTA_RE.match(opis):
        return "Agent chce usunąć konto"
    tekst = " ".join(str(zgoda.get(k) or "") for k in ("pattern_key", "description"))
    tekst += " " + " ".join(str(k) for k in zgoda.get("pattern_keys") or [])
    return next((zdanie for wzor, zdanie in RYZYKA if wzor.search(tekst)), RYZYKO_DOMYSLNE)


def zdanie_zgody(komentarz: str) -> str:
    """Zdanie karty zgody (29.11 właściciel: „krótkie streszczenie, co to robi, zdanie plus kod i tyle”): ostatnie
    zdanie komentarza agenta tuż przed krokiem (agent zapowiada krok, np. „Pobieram listę katalogów startupów.”),
    najwyżej 200 znaków; bez komentarza pusto (karta pokazuje wtedy zdanie o ryzyku)."""
    t = " ".join(str(komentarz or "").replace("*", "").replace("`", "").split())
    if not t:
        return ""
    zdania = [z for z in re.split(r"(?<=[.!?])\s+", t) if z.strip()]
    z = zdania[-1] if zdania else t
    return z if len(z) <= 200 else z[:199].rstrip() + "…"


def zapowiedz_bez_kroku(tekst: str) -> str:
    """Ostatnie zdanie odpowiedzi, gdy zapowiada krok agenta („Przewijam w dół…”), a nie jest wynikiem ani pytaniem
    do właściciela; inaczej pusto."""
    t = " ".join(str(tekst or "").replace("*", "").split())
    if not t or "?" in t[-300:] or "[[czeka-na-tak]]" in t:
        return ""
    z = re.split(r"(?<=[.!…])\s+", t)[-1].strip()
    if len(z) > 220 or re.search(r"\b(?:Twoj|Ciebie|Tobie|zgod|decyzj|JARO)", z, re.I):
        return ""
    # 16.12 19:12: „Jeden już jest; lecę dalej szukać kolejnych…” i koniec tury: zapowiedź bywa po średniku albo przecinku
    czlony = [z, *(c.strip() for c in re.split(r"[;:]\s+|,\s+(?:a\s+|i\s+)?", z)[1:])]
    def wielka(c: str) -> str:              # „teraz sprawdzam” → „Teraz Sprawdzam”: wzór ma czasowniki wielką literą
        s = c.split(" ", 2)
        s[0] = s[0][:1].upper() + s[0][1:]
        if len(s) > 1 and s[0] in ("Teraz", "Najpierw", "Zaraz", "Dalej", "Więc"):
            s[1] = s[1][:1].upper() + s[1][1:]
        return " ".join(s)
    return z if any(ZAPOWIEDZ_RE.match(wielka(c)) for c in czlony if c) else ""


def _plasko(tekst: str) -> str:
    """Małe litery bez polskich znaków, znak za znak: indeksy jak w oryginale (cytat bierzemy z tekstu właściciela)."""
    return "".join("l" if c in "łŁ" else (unicodedata.normalize("NFKD", c.lower())[:1] or c) for c in str(tekst or ""))


def zamowienie_listy(tekst: str) -> str:
    """Fragment wiadomości właściciela, który zamawia listę do wyboru z liczbą opcji („30/40 opcji”, „30-40 ofert”,
    „kilkadziesiąt propozycji”, „MIN37 pozycji”), gdy liczba (górna w zakresie) ma co najmniej LISTA_MIN; inaczej pusto."""
    t = str(tekst or "")
    for m in ZAMOWIENIE_LISTY_RE.finditer(_plasko(t)):
        liczby = [int(x) for x in (m.group(1), m.group(3), m.group(4)) if x]
        liczby += [LICZBY_SLOWAMI[m.group(2)]] if m.group(2) else []
        if max(liczby) >= LISTA_MIN:
            koniec = m.end() + re.match(r"\w*", t[m.end():]).end()
            return " ".join(t[m.start():koniec].split())
    return ""


def stempel_listy(tekst: str) -> bool:
    """Odpowiedź ma stempel `lista.py wynik` („Lista sprawdzona: N pozycji, …”) i co najmniej N różnych linków."""
    t = str(tekst or "")
    stemple = list(STEMPEL_LISTY_RE.finditer(t))
    return bool(stemple) and len(set(LINK_RE.findall(t))) >= int(stemple[-1].group(1))


def lista_w_odpowiedzi(tekst: str) -> bool:
    """Odpowiedź oddaje listę: co najmniej LISTA_LINKI różnych linków albo LISTA_CENY linii z ceną (zapowiedź „szukam
    30 opcji” listą nie jest)."""
    t = str(tekst or "")
    return (len(set(LINK_RE.findall(t))) >= LISTA_LINKI
            or sum(1 for linia in t.splitlines() if CENA_RE.search(linia)) >= LISTA_CENY)


def czas_zgody_z_configu(sciezka: Path | str) -> float:
    """`approvals.timeout` z config.yaml profilu (bez parsera YAML: blok `approvals:` i jego `timeout:`)."""
    try:
        tekst = Path(sciezka).read_text(encoding="utf-8")
    except OSError:
        return ZGODA_DOMYSLNIE_S
    m = CZAS_ZGODY_RE.search(tekst)
    if m:
        t = re.search(r"^[ \t]+timeout:\s*([0-9]+(?:\.[0-9]+)?)\s*$", m.group(1), re.M)
        if t:
            return float(t.group(1))
    return ZGODA_DOMYSLNIE_S


def dl16(tekst: str) -> int:
    """Długość tekstu w jednostkach UTF-16, jak `String.length` w przeglądarce: indeksy cięć i granic dymka (emoji
    spoza BMP to dwie jednostki, więc licząc znakami Pythona front ciąłby w połowie znaku)."""
    return len(tekst.encode("utf-16-le")) // 2


def watek_krotki(w: Mapping) -> dict:
    """WatekKrotki (pozycja listy) z wiersza `Rozmowy.watek`. Próba nie ma kosza: `usuniety_at` to tylko chwila, w której
    znika ze swoimi śladami (proba.py), więc panel go nie dostaje."""
    out = {k: w.get(k) for k in ("id", "tytul", "przypiety", "archiwum", "usuniety_at", "rodzaj", "kanal", "czlonkowie",
                                 "ostatni_agenci", "aktywnosc_at", "nieprzeczytane", "status", "podglad", "koordynator",
                                 "czat")}
    if w.get("proba"):
        out.update(proba=True, usuniety_at=None)
    return out


def _zdanie_bledu(v: Any) -> str:
    """Błąd bramy jako tekst: samo zdanie, pole z obiektu błędu albo cały JSON."""
    if isinstance(v, Mapping):
        v = v.get("message") or v.get("detail") or v.get("error") or v.get("code") or v
    return v if isinstance(v, str) else json.dumps(v, ensure_ascii=False, default=str)


class Blad(Exception):
    """Błąd operacji rejestru dla trasy: status HTTP, kod (slug) i komunikat PL/EN."""

    def __init__(self, status: int, kod: str, komunikat: str, komunikat_en: str = "", **dane):
        super().__init__(komunikat)
        self.status, self.kod, self.komunikat, self.komunikat_en, self.dane = status, kod, komunikat, komunikat_en, dane


class Dziennik:
    """Stan przebiegu w pamięci: tekst strumienia (≤ 256 KB), ostatnie 50 kroków, ostatnie 500 zdarzeń (bez treści)."""

    def __init__(self):
        self._tekst = io.StringIO()
        self.oczekuje = ""
        self.po_narzedziu = False
        self.kroki: deque[dict] = deque(maxlen=50)
        self.liczba_krokow = 0
        self.otwarte: dict[str, deque[dict]] = {}
        self.zdarzenia: deque[dict] = deque(maxlen=500)
        self.ostatnie_at: float | None = None
        self.ostatnie: str | None = None
        self.zapisane_at = 0.0
        self.koniec_at: float | None = None
        self.zaplanowana: asyncio.TimerHandle | None = None
        self.zwrocone: set[str] = set()           # id dopisków oddanych przez pending_steer tej tury
        self.ciecia: list[dict] = []               # dopiski właściciela w trakcie tury: {wpis, tekst (długość), ts}
        # granice tekst/narzędzie: [indeks w tekście, ts kroku] przy starcie narzędzia, gdy od poprzedniej przybył tekst
        self.granice: list[list] = []
        self.granica_od = 0
        self.mysl: dict | None = None             # krok „myślę” pisany na żywo (omp i `reasoning.delta`), do końca myśli
        self.mysl_ogon = ""                       # koniec myśli po ostatniej spacji przed zakładką: jeszcze nie wysłany
        self.generowane: dict[str, deque[dict]] = {}  # kroki `tool.generating` czekające na `tool.started`
        self.sloty: dict[str, str] = {}            # slot argumentów (`tool.args`) -> kid kroku, w którym kod rośnie
        self.pisane: dict[str, list[str]] = {}     # kid -> kod pisany w argumentach (tylko w pamięci, bez bazy)
        self.pisane_dl: dict[str, int] = {}
        self.pisane_ogon: dict[str, str] = {}      # kid -> surowy koniec kodu, który jeszcze czeka na `utajnij`
        self.tempo_at: float | None = None         # ostatnie `run.tempo` (zegar rejestru)
        self.lokalny: bool | None = None           # model tury na serwerze lokalnym (raz na przebieg, z pełnego wiersza)
        self.metryki_baza: tuple[float, float, float | None] | None = None
        self.metryki_ost: tuple[float, float, float | None] | None = None
        self.metryki_sprawdzone_at = 0.0
        self.wspolne_metryki = False              # po nałożeniu tur licznik całej maszyny nie jest już miarą tej tury
        self.postep: dict | None = None           # postęp generowania podczas ciszy >= CISZA_POSTEP_S
        self.kontekst: int | None = None           # rozmiar rozmowy w tokenach, którą model chmury czyta przed 1. słowem
        self.kid = 0                               # numer kroków na żywo w przebiegu (`kid` dla `przebieg.krokd` i `zmiana`)
        self.od_znaku = 0                          # początek tekstu od ostatniego narzędzia (komentarz przed krokiem)
        self.komentarz = ""                        # komentarz agenta tuż przed ostatnim narzędziem (zdanie karty zgody)

    @property
    def tekst(self) -> str:
        return self._tekst.getvalue()

    def dodaj_krok(self, krok: dict) -> None:
        self.kroki.append(krok)
        self.liczba_krokow += 1

    def ustaw_wynik(self, wynik: str) -> None:
        self._tekst.seek(0)
        self._tekst.truncate()
        self._tekst.write(wynik[:TEKST_MAKS])
        self.oczekuje = ""

    def dopisz(self, tekst: str) -> None:
        miejsce = TEKST_MAKS - self._tekst.tell()
        if not tekst or miejsce <= 0:
            return
        if len(tekst) > miejsce:
            tekst = tekst[:miejsce] + "\n…(ucięte)"
        self._tekst.write(tekst)
        self.oczekuje += tekst


class Rejestr:
    """Rejestr przebiegów: jedna instancja na proces, wszystkie metody na pętli wątku silnika."""

    auto_dopisek = True     # dyspozytor sam dopisuje kolejkę do trwającej tury (testy mechaniki kolejki: False)

    def __init__(self, db, brama, hub, *, czytnik, agenci, kontekst, scalanie, budzenia=None, cialo: Callable,
                 cialo_sha: Callable, blad_bramy: type, utajnij: Callable[[str], str] = lambda t: t,
                 etykieta: Callable | None = None, limit: int = LIMIT, zegar: Callable[[], float] = time.time,
                 log: Callable[[str], None] | None = None, czas_zgody: Callable[[str], float] = lambda _a: ZGODA_DOMYSLNIE_S,
                 aktualizacja: Callable[[], bool] = lambda: False, brama_mloda: Callable[[], bool] = lambda: False,
                 obrazy_wprost: Callable[[], bool] = lambda: True, plik: Callable | None = None,
                 odstep_odpytania: float = ODPYTANIE_S,
                 sprawdz_dostawce: Callable[[str, str], dict | None] | None = None,
                 dostawca_profilu: Callable[[str], str] | None = None,
                 adres_lokalny: Callable[[], str] | None = None,
                 model_lokalny: Callable[..., Mapping | None] | None = None,
                 samonapraw_lokalny: Callable[[str], None] | None = None,
                 przerwij_lokalny: Callable[[], None] | None = None,
                 rozmiar_rozmowy: Callable[[str, list, Mapping | None], dict | None] | None = None,
                 wybierz_tryb: Callable[[str, str, Mapping | None], Mapping | None] | None = None,
                 zapewnij_lekki: Callable[[], Any] | None = None,
                 metryki_lokalne: Callable[[str], Mapping | None] | None = None):
        self.db, self.brama, self.hub = db, brama, hub
        self.czytnik, self.agenci, self.kontekst, self.scalanie, self.budzenia = czytnik, agenci, kontekst, scalanie, budzenia
        self.cialo, self.cialo_sha, self.BladBramy = cialo, cialo_sha, blad_bramy
        self.utajnij, self.etykieta = utajnij, etykieta
        self.limit = max(1, int(limit))
        self.zegar = zegar
        self.log = log or (lambda _m: None)
        self.czas_zgody, self.aktualizacja, self.brama_mloda, self.obrazy_wprost = czas_zgody, aktualizacja, brama_mloda, obrazy_wprost
        self.plik = plik
        self.odstep_odpytania = odstep_odpytania
        self.sprawdz_dostawce = sprawdz_dostawce
        self.dostawca_profilu = dostawca_profilu
        self.adres_lokalny = adres_lokalny          # adres podpiętego serwera na tym komputerze (local-ai.json)
        self.model_lokalny = model_lokalny          # aktywny lokalny model (gdy główny dostawca nie jest zalogowany)
        self.samonapraw_lokalny = samonapraw_lokalny  # restart z lżejszym oknem przy Compute error (limit 10 min)
        self.przerwij_lokalny = przerwij_lokalny      # Stop tury na modelu lokalnym: przerwanie czytania serwera MLX
        self.rozmiar_rozmowy = rozmiar_rozmowy      # (agent, rodowód sesji, wybór modelu) → {kontekst, okno} w tokenach
        self.wybierz_tryb = wybierz_tryb            # (wid, agent, model) → {tryb: lekki|pelny, powod, powod_en, ...}
        self.zapewnij_lekki = zapewnij_lekki        # tworzy/aktualizuje profil pomocniczy jarvo-lekki przed 1. turą
        self.metryki_lokalne = metryki_lokalne      # (model) → {tokeny, sekundy, tempo} z `/metrics` serwera local-ai
        self._sonda_stanu: dict[str, float] = {}
        self._dzienniki: dict[str, Dziennik] = {}
        self._zadania: set[asyncio.Task] = set()
        self._sluchacze: dict[str, asyncio.Task] = {}
        self._odpytywane: dict[str, asyncio.Task] = {}
        self._wygasle: dict[str, float] = {}          # request_id → kiedy wygasła albo dostała odpowiedź
        self._odpowiadane: set[str] = set()            # request_id, na które odpowiedź właśnie idzie do bramy
        self._decyzje: dict[str, str | None] = {}      # None = wynik wysyłki nieznany, nie pokwitowanie
        self._w_locie: set[str] = set()                # przebiegi `dopisany`, których steer właśnie idzie do bramy
        self._proby_odbioru: dict[str, tuple[float, int, int]] = {}  # początek, błędy z rzędu, kolejne potwierdzenia braku
        self.angielski: Callable[[], bool] = lambda: False      # język właściciela (silnik.py: USER.md)
        self._sprawdzona_kolejka: set[str] = set()
        self._konflikty: dict[str, float] = {}
        self._pierwszy_blad: dict[str, float] = {}
        self._pierwszy_429: dict[str, tuple[float, float]] = {}    # (pierwsza odmowa, kiedy miała być następna próba)
        self._stop_proby: dict[str, dict] = {}         # nieudany stop: n, at, od, agent, run_id, sierota
        self._stop_w_locie: set[str] = set()           # ponowienie stopu właśnie idzie do bramy (zadanie tła)
        self._brak_404: dict[str, float] = {}
        self._wiersze: dict[str, tuple[int, float]] = {}
        self._dlugo: set[str] = set()
        self._budzik: asyncio.Event | None = None
        self._dziala = False
        # centrum (krok 1b/1d): koniec przebiegu dla lustra (silnik: Lustro.po_koncu) i zaplecze omp (omp_sesje.py
        # wtyczki z katalogiem danych; wpis z `rozmowcy.cel`). Bez nich przebiegi omp kończą się błędem „niedostępny”.
        self.po_koncu: Callable[[dict, str, str], Any] | None = None
        self.pierwsza = None                          # pierwsza_sesja.Pilnuj: sesja po odmowie modelu rusza sama (silnik)
        self.omp = None
        self.omp_dane: Path | None = None
        self._omp_sledzone: dict[str, asyncio.Task] = {}
        # zmiana stanu przebiegu (silnik: budzi pętlę stanów rozmówców, gdy przebieg jest w wątku rozmówcy)
        self.po_zmianie: Callable[[dict], Any] | None = None
        self._auto_proby: dict[str, str] = {}         # wiadomość z kolejki → tura, do której dyspozytor już próbował
        self._lista_stempel: dict[tuple[str, str], float] = {}   # (wątek, agent) → ostatnia odpowiedź ze stemplem listy

    # =========================================================================================== pomocnicze
    def _nazwy(self) -> dict[str, str]:
        try:
            return self.agenci.nazwy_wyswietlane()
        except Exception:
            return {}

    def _zadanie(self, coro) -> asyncio.Task:
        t = asyncio.get_running_loop().create_task(coro)
        self._zadania.add(t)
        t.add_done_callback(self._po_zadaniu)
        return t

    def _po_zadaniu(self, t: asyncio.Task) -> None:
        """Wyjątek zadania tła odebrany tutaj (nie trafi do domyślnej obsługi asyncio z pełnym tekstem)."""
        self._zadania.discard(t)
        if not t.cancelled() and t.exception() is not None:
            self.log(f"jarvo-hq: zadanie tła: {type(t.exception()).__name__}")

    def zadanie(self, coro) -> asyncio.Task:
        """Zadanie tła na pętli silnika (trasy: np. zmiana tytułu sesji członków po zmianie tytułu wątku)."""
        return self._zadanie(coro)

    def _budz(self) -> None:
        if self._budzik is not None:
            self._budzik.set()

    def dziennik(self, pid: str) -> Dziennik:
        dz = self._dzienniki.get(pid)
        if dz is None:
            dz = self._dzienniki[pid] = Dziennik()
        return dz

    def kroki_delegacji(self, p: Mapping) -> list[dict]:
        """Migawka tylko kroków zlecenia, bez tekstu generowanej odpowiedzi i bez zakładania dziennika."""
        dz = self._dzienniki.get(p["id"])
        kroki = dz.kroki if dz else p.get("kroki") or []
        return [dict(k) for k in kroki if k.get("narzedzie") == "delegate_task"]

    @staticmethod
    def _profil_bramy(p: Mapping) -> str:
        """Profil Hermesa, pod którym biegnie ten przebieg (`jarvo-lekki` dla trybu lekkiego, inaczej `p['agent']`)."""
        return PROFIL_LEKKI if (p.get("payload") or {}).get("tryb") == "lekki" else str(p["agent"])

    def _rodowod(self, p: Mapping) -> list[str]:
        return [s["sesja_id"] for s in self.db.sesje_watku(p["watek_id"], agent=self._profil_bramy(p),
                                                           rola=p.get("rola") or "rozmowa")]

    async def _w_tle(self, fn, *arg):
        return await asyncio.to_thread(fn, *arg)

    def widok(self, p: Mapping, *, tekst: bool = True) -> dict:
        """Przebieg w kształcie API (`tekst_dotad`, `kroki_dotad`, `seq` = pozycja w strumieniu)."""
        dz = self._dzienniki.get(p["id"])
        out = {k: p.get(k) for k in ("id", "watek_id", "wpis_id", "agent", "rola", "stan", "powod", "zrodlo",
                                     "lancuch_id", "lancuch_zrodlo", "hop", "przekaz_z", "run_id", "utworzony_at",
                                     "przyjety_at", "zakonczony_at", "zgoda", "blad", "dopisany_do", "ponowienie_z",
                                     "proby", "nastepna_proba_at")}
        out["odlaczony"] = bool(p.get("odlaczony"))
        if p.get("stan") in ("zatrzymane", "przerwane", "zgubione"):      # „Ponów” tylko przy ostatniej pracy agenta
            out["mozna_ponowic"] = p["id"] in self.db.do_ponowienia(p["watek_id"], p["id"])
        out["dlugo"] = p["id"] in self._dlugo
        out["lustro_nie"] = False
        out["tryb"] = str((p.get("payload") or {}).get("tryb") or "pelny")
        out["ostatnie_zdarzenie_at"] = (dz.ostatnie_at if dz and dz.ostatnie_at else p.get("ostatnie_zdarzenie_at"))
        out["postep"] = dict(dz.postep) if dz and dz.postep else None
        out["lokalny"] = bool(dz and dz.lokalny)
        out["wspolne_metryki"] = bool(dz and dz.wspolne_metryki)
        if tekst:
            if dz and dz.tempo_at is not None and dz.postep and dz.postep.get("strumien"):
                out["wiek_tempa"] = max(0, self.zegar() - dz.tempo_at)
            # Czekający tekst przyjdzie jako `przebieg.delta` z seq > `seq`. Kroki mogą jeszcze zmienić się w miejscu.
            out["tekst_dotad"] = (dz.tekst[:-len(dz.oczekuje)] if dz.oczekuje else dz.tekst) if dz else ""
            out["kroki_dotad"] = [self._z_kodem(dz, k) for k in dz.kroki] if dz else list(p.get("kroki") or [])
            out["ciecia"] = list(dz.ciecia) if dz else []
            koniec = dl16(out["tekst_dotad"]) if dz and dz.granice else 0
            out["granice"] = [list(g) for g in dz.granice if g[0] <= koniec] if dz else []
            out["seq"] = self.hub.kursor()
        tura = tura_tla(p)
        out["tlo"] = {"tura": tura, "sama": bool((p.get("payload") or {}).get("sama"))} if tura else None
        if (p.get("payload") or {}).get("czat"):            # tura zwykłej rozmowy: żywy dymek bez nazwy agenta
            out["czat"] = True
        return out

    def _z_kodem(self, dz: "Dziennik", k: Mapping) -> dict:
        kid = k.get("kid")
        kod = dz.pisane.get(kid) if kid else None
        ogon = dz.pisane_ogon.get(kid, "") if kid else ""
        if not kod and not ogon:
            return dict(k)
        tekst = "".join(kod or ()) + (self.utajnij(ogon) if ogon and self.utajnij is not None else ogon)
        return {**k, "kod": tekst[-KOD_MIGAWKA_MAKS:]}

    def zaznacz_ciecie(self, pid: str, wpis: Mapping) -> None:
        """Dopisek właściciela do trwającej tury tnie jej żywy dymek w panelu (15-os.js `ciecie`): tekst do tej chwili
        stoi nad dopiskiem. Cięcia idą w migawce (`widok`), żeby przeładowana karta dzieliła dymek tak samo."""
        dz = self._dzienniki.get(pid)
        if dz is not None and not any(c["wpis"] == wpis["id"] for c in dz.ciecia):
            dz.ciecia.append({"wpis": wpis["id"], "tekst": dl16(dz.tekst) - dl16(dz.oczekuje), "ts": wpis["utworzony_at"]})

    def _nadaj(self, p: Mapping, typ: str, dane: dict) -> None:
        if typ != "przebieg.delta":     # czekający tekst przed każdą inną ramką: kolejność tekst/krok jak w turze
            self._wyslij_delte(p["id"])
        if p.get("zrodlo") == "nadzor" and typ in ("przebieg.delta", "przebieg.komentarz", "przebieg.krokd"):
            return          # nadzór niczego nie streamuje: „[SILENT]” nigdy nie trafia do przeglądarki
        self.hub.nadaj(typ, {"id": p["id"], "watek_id": p["watek_id"], "agent": p["agent"], **dane},
                       watek_id=p["watek_id"])

    def _nadaj_stan(self, p: Mapping) -> None:
        self._wyslij_delte(p["id"])     # `przebieg.stan` i `przebieg.koniec` po tekście, który już przyszedł
        self.hub.nadaj("przebieg.stan", {"przebieg": self.widok(p, tekst=False)}, watek_id=p["watek_id"])

    def _zapisz_goraca(self, pid: str) -> None:
        """Ostatnie zdarzenie co 2 s; przy zmianie stanu zapisuje je też _przejdz."""
        dz = self._dzienniki.get(pid)
        if dz is None or dz.ostatnie_at is None:
            return
        teraz = self.zegar()
        if teraz - dz.zapisane_at >= 2.0:
            self.db.zapisz_zdarzenie(pid, dz.ostatnie_at, dz.ostatnie)
            dz.zapisane_at = teraz

    # =========================================================================================== przejścia
    def _przejdz(self, p: Mapping, stan: str, *, powod: str | None = None, zwolnij: bool = False, **pola) -> dict:
        """Zmiana stanu według tabeli przejść: zapis, dziennik, `przebieg.stan` (i `przebieg.koniec` przy stanie
        końcowym), status wątku. Zawsze od bieżącego wiersza: `kolejka(wstrzymane|misja)` nie wraca do zwykłej kolejki
        ani do wysyłki bez `zwolnij` („Wyślij teraz”), nawet gdy wołający ma stary odczyt."""
        pid = p["id"]
        biezacy = self.db.przebieg(pid)
        if biezacy is None:
            return dict(p)
        stary = biezacy["stan"]
        if stary in STANY_KONCOWE or stan not in PRZEJSCIA.get(stary, set()):
            self.log(f"jarvo-hq: przebieg {pid}: przejście {stary}→{stan} odrzucone")
            return biezacy
        if (stary == "kolejka" and biezacy.get("powod") in TRZYMANE and not zwolnij
                and (stan == "wysylanie" or (stan == "kolejka" and powod not in TRZYMANE))):
            return biezacy
        zm: dict[str, Any] = dict(pola)
        zm["stan"] = stan
        if stan == "zatrzymywanie" and biezacy.get("zgoda"):
            zm["zgoda"] = None
        if powod is not None:
            zm["powod"] = powod
        elif stan != stary:
            zm["powod"] = "start" if stan == "kolejka" else ""
        if stan in STANY_KONCOWE:
            zm.setdefault("zakonczony_at", self.zegar())
        dz = self._dzienniki.get(pid)
        if dz is not None and dz.ostatnie_at is not None:
            zm.setdefault("ostatnie_zdarzenie_at", dz.ostatnie_at)
            zm.setdefault("ostatnie_zdarzenie", dz.ostatnie)
        nowy = self.db.zmien_przebieg(pid, **zm)
        if stan in ("przyjety", "pracuje") and nowy.get("zaplecze") != "omp" and (dz is None or dz.lokalny is None):
            dz = self.dziennik(pid)
            dz.lokalny = czy_lokalny(self._dostawca_przebiegu(nowy))
            if dz.lokalny:
                for ident, inny in self._dzienniki.items():
                    if ident == pid or not inny.lokalny or inny.koniec_at is not None:
                        continue
                    dz.wspolne_metryki = True
                    if not inny.wspolne_metryki:
                        inny.wspolne_metryki = True
                        if inny.postep and not (inny.postep.get("strumien") or inny.postep.get("czyta")):
                            inny.postep = None
                        drugi = self.db.przebieg(ident)
                        if drugi and drugi["stan"] not in STANY_KONCOWE:
                            self._nadaj_stan(drugi)
        if stan != stary or (powod is not None and powod != biezacy.get("powod")):
            ms = int((self.zegar() - float(biezacy.get("utworzony_at") or self.zegar())) * 1000)
            self.log(f"jarvo-hq: przebieg {pid} {biezacy['agent']} {stary}→{stan}"
                     f"{'(' + nowy['powod'] + ')' if nowy.get('powod') else ''} {ms} ms")
        self._nadaj_stan(nowy)
        if stan in STANY_KONCOWE:
            self.hub.nadaj("przebieg.koniec", {"id": pid, "watek_id": nowy["watek_id"], "agent": nowy["agent"],
                                               "stan": stan, "blad": nowy.get("blad")}, watek_id=nowy["watek_id"])
        if stan != stary:
            self._status_watku(nowy["watek_id"])
            if self.po_zmianie is not None:
                try:
                    self.po_zmianie(nowy)
                except Exception as exc:                 # budzik stanów to dodatek: przejście idzie dalej
                    self.log(f"jarvo-hq: przebieg {pid}: po zmianie {type(exc).__name__}")
        return nowy

    def _zmien(self, p: Mapping, **pola) -> dict:
        """Zmiana pól bez zmiany stanu (np. `odlaczony`, `zgoda`), z `przebieg.stan`."""
        nowy = self.db.zmien_przebieg(p["id"], **pola)
        self._nadaj_stan(nowy)
        return nowy

    def _status_watku(self, wid: str) -> None:
        w = self.db.watek(wid)
        if w is None:
            return
        aktywne = [p for p in self.db.przebiegi_watku(wid, aktywne=True) if p.get("zrodlo") != "nadzor"]
        if any(p["stan"] == "czeka_na_zgode" for p in aktywne):
            status = "czeka"
        elif aktywne:
            status = "pracuje"
        else:
            status = "blad" if w.get("status") == "blad" else "cisza"
        if status != w.get("status"):
            w = self.db.zmien(wid, status=status)
            self.hub.nadaj("watek.zmiana", {"watek": watek_krotki(w)})

    # =========================================================================================== start i pętle
    async def uruchom(self) -> None:
        """Odzyskanie po restarcie (§ Restart), potem dyspozytor, kontrola (1 s) i strażnik (10 s)."""
        self._budzik = asyncio.Event()
        self._dziala = True
        for p in self.db.przebiegi_aktywne():
            if p["stan"] == "dopisany":
                if p.get("zaplecze") == "omp":         # dopisek omp rozstrzyga skrzynka: śledzimy go dalej
                    self._sledz_omp(p["id"])
                continue
            if p["stan"] == "kolejka":
                continue
            if p.get("zaplecze") == "omp":
                if p["stan"] == "wysylanie":            # proces padł w trakcie zapisu do skrzynki: ten sam klucz
                    self._zadanie(self._wyslij_omp(p["id"]))
                else:
                    self._sledz_omp(p["id"])
                continue
            if p["stan"] == "wysylanie" and not p.get("run_id"):
                if p.get("stop_lokalny"):
                    self._stop_bez_id(p, niepewne=bool(p.get("wyslany_at")))
                else:
                    self.log(f"jarvo-hq: przebieg {p['id']}: wysyłka po restarcie (ten sam klucz)")
                    self._zadanie(self._wyslij(p["id"]))
            elif p.get("run_id"):
                p = self._zmien(p, odlaczony=True)
                self._odpytuj_start(p["id"])
                if p.get("stop_lokalny"):
                    self._zadanie(self._stop_bramy(p))      # stop sprzed restartu mógł nie dojść do bramy
        if self.pierwsza is not None:
            self._zadanie(self._wroc_do_pierwszej())
        self._zadanie(self._dyspozytor())
        self._zadanie(self._kontrola())
        self._zadanie(self._straznik())

    async def zatrzymaj_petle(self) -> None:
        self._dziala = False
        for t in list(self._zadania):
            t.cancel()
        await asyncio.gather(*list(self._zadania), return_exceptions=True)

    async def _dyspozytor(self) -> None:
        while self._dziala:
            self._budzik.clear()        # przed rundą: budzenie w trakcie rundy (nowa wiadomość, koniec) nie ginie
            try:
                await self._runda()
            except asyncio.CancelledError:
                raise
            except Exception as exc:  # pragma: no cover - dziennik, pętla żyje dalej
                self.log(f"jarvo-hq: dyspozytor: {type(exc).__name__}")
            try:
                await asyncio.wait_for(self._budzik.wait(), timeout=ODPYTANIE_S)
            except asyncio.TimeoutError:
                pass

    def _powod(self, p: Mapping, powod: str, **pola) -> dict:
        """Powód czekania w kolejce z bieżącego wiersza (runda czyta wiersze na początku i czeka na sondy: Stop
        w tym czasie mógł dać `wstrzymane`, a tego runda nie nadpisuje)."""
        biezacy = self.db.przebieg(p["id"])
        if biezacy is None or biezacy["stan"] != "kolejka" or biezacy.get("powod") in TRZYMANE:
            return biezacy or dict(p)
        if biezacy.get("powod") == powod and not pola:
            return biezacy
        return self._przejdz(biezacy, "kolejka", powod=powod, **pola)

    def _moze_lekki(self, p: Mapping) -> bool:
        return (p["agent"] == "jarvo" and (p.get("rola") or "rozmowa") == "rozmowa"
                and p.get("zaplecze") != "omp" and p.get("zrodlo") != "nadzor" and not _czy_budzenie(p)
                and ((self.db.watek(p["watek_id"]) or {}).get("koordynator") or "jarvo") == "jarvo")

    async def _zajety_profil(self, p: Mapping) -> bool:
        rodowod = self._rodowod(p)
        return bool(rodowod and await self._w_tle(self.czytnik.dzierzawa, self._profil_bramy(p), rodowod, self.zegar()))

    async def _runda(self) -> None:
        """Jedna runda dyspozytora: które przebiegi z kolejki mogą iść teraz."""
        teraz = self.zegar()
        aktywne = self.db.przebiegi_aktywne()
        w_limicie = sum(1 for p in aktywne if p["stan"] in STANY_W_LIMICIE and p.get("zaplecze") != "omp")
        # Następna wiadomość nie może wyprzedzić dopisku, który po końcu tury jeszcze rozliczamy z bramą.
        zajete = {(p["watek_id"], p["agent"], p.get("rola") or "rozmowa") for p in aktywne
                  if p["stan"] in STANY_W_LIMICIE or (p["stan"] == "dopisany" and p.get("zaplecze") != "omp")}
        widziane: set[tuple] = set()
        w_koszu: dict[str, bool] = {}
        kolejka = [p for p in aktywne if p["stan"] == "kolejka"]
        # Wiadomość właściciela i zwykła praca rozmowy mają zawsze pierwszeństwo przed budzeniem kanbana.
        kolejka.sort(key=lambda p: (1 if _czy_budzenie(p) else 0, float(p.get("utworzony_at") or 0), p["id"]))
        for p in kolejka:
            if p["watek_id"] not in w_koszu:
                w = self.db.watek(p["watek_id"])
                w_koszu[p["watek_id"]] = not w or bool(w.get("usuniety_at") or w.get("usuwanie"))
            if w_koszu[p["watek_id"]]:              # wątek w koszu: kolejka nie rusza (np. dopisany wrócił po końcu,
                self._koniec(p, "anulowane")        # także wstrzymany: porządek przed koszem anulował całą kolejkę)
                continue
            if p.get("powod") in TRZYMANE:
                continue
            k = (p["watek_id"], p["agent"], p.get("rola") or "rozmowa")
            if p.get("nastepna_proba_at") and float(p["nastepna_proba_at"]) > teraz:
                widziane.add(k)
                continue
            if k in zajete or k in widziane:
                widziane.add(k)
                if k in zajete and await self._auto_dopisz(p):
                    continue
                self._powod(p, "zajety_agent")
                continue
            widziane.add(k)
            if p.get("zaplecze") == "omp":              # skrzynka sesji: bez bramy i bez limitu, jeden naraz na wpis
                biezacy = self._przejdz(p, "wysylanie", proby=int(p.get("proby") or 0) + 1, nastepna_proba_at=None)
                if biezacy["stan"] == "wysylanie":
                    zajete.add(k)
                    self._zadanie(self._wyslij_omp(p["id"]))
                continue
            cel = p
            if (not p.get("cialo_sha") and self.wybierz_tryb is not None and self._moze_lekki(p)
                    and (self._rodowod(p) or self.db.sesje_watku(p["watek_id"], agent=PROFIL_LEKKI, rola="rozmowa"))):
                model = wybor_czlonka(self.db, p["watek_id"], p["agent"])
                decyzja = await self._w_tle(self.wybierz_tryb, p["watek_id"], p["agent"], model) or {}
                cel = {**p, "payload": {"tryb": decyzja.get("tryb")}}
            if await self._zajety_profil(cel):
                self._powod(p, "tura")
                continue
            if w_limicie >= self.limit:
                self._powod(p, "limit")
                continue
            biezacy = self.db.przebieg(p["id"])
            if not biezacy or biezacy["stan"] != "kolejka" or biezacy.get("powod") in TRZYMANE:
                continue
            biezacy = self._przejdz(biezacy, "wysylanie", proby=int(biezacy.get("proby") or 0) + 1, nastepna_proba_at=None)
            if biezacy["stan"] != "wysylanie":
                continue
            w_limicie += 1
            zajete.add(k)
            self._zadanie(self._wyslij(p["id"], self._profil_bramy(cel)))

    # =========================================================================================== zlecenia
    def zlec(self, *, watek_id: str, wpis_id: str | None, agent: str, prosba: str, obrazy: Iterable[Mapping] = (),
             rola: str = "rozmowa", zrodlo: str = "wlasciciel", autor: dict | None = None, lancuch_id: str | None = None,
             lancuch_zrodlo: str = "wpis", nadzorowany: bool = False, tekst: str | None = None,
             ponowienie_z: str | None = None, hop: int = 0, czat: bool = False,
             kursor_budzenia: tuple[str, str, int] | None = None, po_zapisie: list[dict] | None = None) -> dict:
        """Nowy przebieg w `kolejka(start)`. `prosba` = treść dla agenta z liniami 📎 (bez bloku kontekstu: ten
        powstaje, gdy przebieg wychodzi z kolejki). `tekst` podany = treść stała, bez bloku (kontynuacja Ponów,
        budzenie kanbana). `czat`: tura zwykłej rozmowy (instrukcja CZAT, bez roli koordynatora)."""
        payload: dict[str, Any] = {"prosba": prosba, "obrazy": [{"path": o["path"], "mime": o["mime"]} for o in obrazy]}
        if czat:
            payload["czat"] = True
        pola: dict[str, Any] = {}
        if tekst is not None:
            payload.update(tekst=tekst, wprost=False, obrazy=[])
            pola["payload_sha"] = self.kontekst.payload_sha(tekst, 0)
        w = self.db.watek(watek_id)
        if w is None:
            raise Blad(404, "brak", "Nie ma takiej rozmowy.", "No such conversation.")
        if w.get("usuwanie"):
            raise Blad(409, "usuwanie", "Ta rozmowa próbna jest usuwana. Usuń ją jeszcze raz albo załóż nową.",
                       "This trial conversation is being deleted. Delete it again or start a new one.")
        zaplecze = w.get("zaplecze") or "hermes"
        p = self.db.dodaj_przebieg(kursor_budzenia=kursor_budzenia, watek_id=watek_id, wpis_id=wpis_id,
                                   agent=agent, rola=rola, zrodlo=zrodlo,
                                   lancuch_id=lancuch_id, lancuch_zrodlo=lancuch_zrodlo, autor=autor, payload=payload,
                                   nadzorowany=nadzorowany, ponowienie_z=ponowienie_z, hop=hop, zaplecze=zaplecze, **pola)
        if po_zapisie is not None:
            po_zapisie.append(p)
        else:
            self.oglos_zlecenia(watek_id, (p,))
        return p

    def oglos_zlecenia(self, watek_id: str, zlecenia: Iterable[dict]) -> None:
        """Panel i dyspozytor widzą tylko zatwierdzone zlecenia."""
        for p in zlecenia:
            self.log(f"jarvo-hq: przebieg {p['id']} {p['agent']} —→kolejka(start)")
            self._nadaj_stan(p)
        self._status_watku(watek_id)
        self._budz()

    async def anuluj(self, pid: str, *, dopisany: bool = False) -> dict:
        """Wiadomość z kolejki (i z `dopisany`, gdy `dopisany`: porządek przed archiwum albo koszem) → `anulowane`."""
        p = self._wez(pid)
        if dopisany and p["stan"] == "dopisany":
            if pid in self._w_locie:                # steer w drodze: rozstrzygnie go `_po_steerze` i koniec celu
                return p
            self._koniec(p, "anulowane")
            return self.db.przebieg(pid) or p
        if p["stan"] != "kolejka":
            raise Blad(409, "nieaktywny", "Anulować można tylko wiadomość, która czeka w kolejce.",
                       "Only a queued message can be cancelled.")
        self._koniec(p, "anulowane")
        return self.db.przebieg(pid) or p

    async def wyslij_teraz(self, pid: str) -> dict:
        p = self._wez(pid)
        if p["stan"] != "kolejka" or p.get("powod") not in ("wstrzymane", "misja"):
            raise Blad(409, "nieaktywny", "„Wyślij teraz” działa tylko dla wstrzymanej wiadomości.",
                       "“Send now” works only for a held message.")
        p = self._przejdz(p, "kolejka", powod="start", nastepna_proba_at=None, zwolnij=True)
        self._pierwszy_429.pop(pid, None)           # decyzja właściciela: budżet 429 od nowa
        self._budz()
        return p

    def _wez(self, pid: str) -> dict:
        p = self.db.przebieg(pid)
        if p is None:
            raise Blad(404, "brak", "Nie ma takiej pracy.", "No such run.")
        return p

    # =========================================================================================== wysyłka
    def _lekki_widzial(self, wid: str) -> float:
        try:
            return float(self.db.meta(f"{LEKKI_WIDZIAL_META}{wid}") or 0.0)
        except (TypeError, ValueError):
            return 0.0

    def _ustaw_lekki_widzial(self, wid: str, ts: float) -> None:
        if ts > self._lekki_widzial(wid):
            self.db.ustaw_meta(f"{LEKKI_WIDZIAL_META}{wid}", str(ts))

    async def _przygotuj(self, p: dict) -> dict:
        """Pierwsza próba: blok kontekstu z wątku teraz, `payload.tekst`, `payload_sha`, `widzial_at`."""
        payload = dict(p.get("payload") or {})
        wid, agent, rola = p["watek_id"], p["agent"], p.get("rola") or "rozmowa"
        lekki = payload.get("tryb") == "lekki"
        watek = self.db.watek(wid) or {}
        czl = self.db.zapewnij_czlonka(wid, agent, rola)
        teraz = self.zegar()
        nazwy = self._nazwy()
        blok = ""
        kod = self.kontekst.kod()
        if lekki:
            try:
                pozycje = await self._w_tle(lambda: self.scalanie.pozycje_kontekstu(
                    self.db, self.czytnik, wid, budzenia=self.budzenia, etykieta=self.etykieta))
                od_ts = self._lekki_widzial(wid)
                fn_ciaglosc = getattr(self.kontekst, "rozmowa_do_tej_pory", None)
                if callable(fn_ciaglosc):
                    blok = await self._w_tle(lambda: fn_ciaglosc(
                        pozycje, kod_bloku=kod, tryb="lekki", od_ts=od_ts, wpis_id=p.get("wpis_id"),
                        nazwy=nazwy, teraz=teraz, utajnij=self.utajnij))
            except Exception as exc:
                self.log(f"jarvo-hq: przebieg {p['id']}: ciągłość trybu lekkiego pominięta ({type(exc).__name__})")
        elif not watek.get("rozmowca"):               # wątek rozmówcy: jeden agent, blok kontekstu nic nie dodaje
            try:
                pozycje = await self._w_tle(lambda: self.scalanie.pozycje_kontekstu(
                    self.db, self.czytnik, wid, budzenia=self.budzenia, etykieta=self.etykieta))
                koord = None
                if agent == watek.get("koordynator") and rola == "rozmowa" and not payload.get("czat"):
                    w_toku = sorted({q["agent"] for q in self.db.przebiegi_watku(wid, aktywne=True)
                                     if q["agent"] != agent and q["stan"] in STANY_W_LIMICIE})
                    koord = {"ostatnia": self.scalanie.ostatnia_praca(pozycje, agent), "w_toku": w_toku}
                # blok w wątku roboczym: wpisy są czyszczone (sekrety, podróbki znaczników) w całości, zanim zostaną
                # przycięte, a długie odpowiedzi agentów nie mogą wstrzymać pętli silnika (strumienie, inne przebiegi)
                widzial = float(czl.get("widzial_at") or 0)
                blok = await self._w_tle(lambda: self.kontekst.blok(
                    pozycje, agent=agent, tytul=watek.get("tytul") or "", kod_bloku=kod, rola=rola,
                    widzial_at=widzial, wpis_id=p.get("wpis_id"), nazwy=nazwy, teraz=teraz,
                    utajnij=self.utajnij, koordynator=koord))
                # powrót na pełnego Jarva po turach w trybie lekkim: dołącz pominięte tury lekkie (do ~6 tys. tok)
                fn_ciaglosc = getattr(self.kontekst, "rozmowa_do_tej_pory", None)
                if callable(fn_ciaglosc) and agent == "jarvo" and rola == "rozmowa":
                    blok_l = await self._w_tle(lambda: fn_ciaglosc(
                        pozycje, kod_bloku=kod, tryb="pelny", od_ts=widzial, wpis_id=p.get("wpis_id"),
                        nazwy=nazwy, teraz=teraz, utajnij=self.utajnij))
                    if blok_l:
                        blok = f"{blok}\n\n{blok_l}" if blok else blok_l
            except Exception as exc:  # oś czasu nieczytelna (schemat Hermesa): wysyłamy bez bloku, dziennik mówi czemu
                self.log(f"jarvo-hq: przebieg {p['id']}: blok kontekstu pominięty ({type(exc).__name__})")
        elif agent == "jarvo" and rola == "rozmowa":
            try:
                pozycje = await self._w_tle(lambda: self.scalanie.pozycje_kontekstu(
                    self.db, self.czytnik, wid, budzenia=self.budzenia, etykieta=self.etykieta))
                widzial = float(czl.get("widzial_at") or 0)
                fn_ciaglosc = getattr(self.kontekst, "rozmowa_do_tej_pory", None)
                if callable(fn_ciaglosc):
                    blok = await self._w_tle(lambda: fn_ciaglosc(
                        pozycje, kod_bloku=kod, tryb="pelny", od_ts=widzial, wpis_id=p.get("wpis_id"),
                        nazwy=nazwy, teraz=teraz, utajnij=self.utajnij))
            except Exception as exc:
                self.log(f"jarvo-hq: przebieg {p['id']}: ciągłość po trybie lekkim pominięta ({type(exc).__name__})")
        tekst = self.kontekst.tekst_przebiegu(blok_kontekstu=blok, prosba=payload.get("prosba") or "", kod_bloku=kod,
                                              zlecenie=p.get("zrodlo") == "przekaz", utajnij=self.utajnij)
        wprost = bool(payload.get("obrazy")) and bool(self.obrazy_wprost())
        payload.update(tekst=tekst, wprost=wprost)
        p = self.db.zmien_przebieg(p["id"], payload=payload,
                                   payload_sha=self.kontekst.payload_sha(tekst, len(payload.get("obrazy") or []) if wprost else 0))
        if lekki:
            self._ustaw_lekki_widzial(wid, teraz)
        else:
            self.db.zmien_czlonka(wid, agent, rola, widzial_at=teraz)
        return p

    def _wejscie(self, payload: Mapping) -> Any:
        """`input` przebiegu: tekst albo lista z obrazami (data URL z plików inboxa: te same bajty = to samo ciało)."""
        tekst = payload.get("tekst") or ""
        obrazy = payload.get("obrazy") if payload.get("wprost") else []
        if not obrazy:
            return tekst
        czesci: list[dict] = [{"type": "text", "text": tekst}]
        for o in obrazy:
            dane = Path(o["path"]).read_bytes()
            czesci.append({"type": "image_url",
                           "image_url": {"url": f"data:{o['mime']};base64,{base64.b64encode(dane).decode('ascii')}"}})
        return [{"role": "user", "content": czesci}]

    async def _sesja(self, p: dict) -> str:
        """Sesja Hermesa członka (tworzona i przypinana przy pierwszym przebiegu); wysyłamy do najnowszej z rodowodu.
        Tryb lekki używa osobnej sesji `…-lekki-v1` na profilu `jarvo-lekki`."""
        wid, agent, rola = p["watek_id"], p["agent"], p.get("rola") or "rozmowa"
        profil = self._profil_bramy(p)
        watek = self.db.watek(wid) or {}
        nazwa = self._nazwy().get(agent, agent)
        tytul = " ".join(str(watek.get("tytul") or "Rozmowa").split())[:60]
        if profil == PROFIL_LEKKI:
            istniejace = self.db.sesje_watku(wid, agent=PROFIL_LEKKI, rola=rola)
            if istniejace:
                return istniejace[-1]["sesja_id"]
            baza = f"jarvo_r_{agent}" if watek.get("rozmowca") else f"jarvo_{wid}_{agent}"
            sid = f"{baza}-lekki-{WERSJA_LEKKIEJ}"
            await self.brama.utworz_sesje(PROFIL_LEKKI, sid, f"Jarvo · {tytul} · {nazwa} · lekki")
            self.db.dodaj_sesje_profilu(wid, PROFIL_LEKKI, sid, rola=rola, powod="start")
            await self.przypnij(PROFIL_LEKKI, sid)
            return sid
        czl = self.db.czlonek(wid, agent, rola)
        if czl and czl.get("sesja_id"):
            tip = czl.get("sesja_tip") or czl["sesja_id"]
            if not self._sesja_z_innego_kanalu(wid, agent, rola, tip):
                return tip
            baza = f"jarvo_r_{agent}" if watek.get("rozmowca") else f"jarvo_{wid}_{agent}"
            sid = f"{baza}_n{os.urandom(3).hex()}"
            await self.brama.utworz_sesje(agent, sid, f"Jarvo · {tytul} · {nazwa} · sesja panelu {sid[-6:]}")
            self.db.ustaw_sesje(wid, agent, sid, rola=rola, powod="rotacja", rodzic=tip)
            await self.przypnij(agent, sid)
            return sid
        sid = f"jarvo_{wid}_{'nadzor' if rola == 'nadzor' else agent}"
        if watek.get("rozmowca") and rola == "rozmowa":
            sid = f"jarvo_r_{agent}"                 # stała sesja panelu (centrum D5)
        await self.brama.utworz_sesje(agent, sid, f"Jarvo · {tytul} · {nazwa}{' · nadzór' if rola == 'nadzor' else ''}")
        self.db.ustaw_sesje(wid, agent, sid, rola=rola, powod="start")
        await self.przypnij(agent, sid)
        return sid

    def _sesja_z_innego_kanalu(self, wid: str, agent: str, rola: str, tip: str) -> bool:
        """Chroni przed zapisem do sesji spoza panelu."""
        sesje = {s["sesja_id"]: s for s in self.db.sesje_watku(wid, agent=agent, rola=rola)}
        widziane: set[str] = set()
        while tip in sesje and tip not in widziane:
            widziane.add(tip)
            s = sesje[tip]
            if s["powod"] == "przejecie":
                return True
            if s["powod"] == "kompresja" and s.get("rodzic_id"):
                tip = s["rodzic_id"]
                continue
            return s["powod"] == "rotacja" and not tip.startswith("jarvo_")
        return False

    async def nowa_sesja(self, wid: str, agent: str) -> str | None:
        """`/new` w panelu (komendy.py): nowa sesja Hermesa członka jako `rotacja` w rodowodzie (oś czyta dalej starą,
        następna tura idzie do nowej bez jej historii). None, gdy członek nie ma jeszcze żadnej sesji (i tak zacznie
        od czystej). Dla `jarvo` rotuje też lekką sesję, jeśli wątek z niej korzystał."""
        watek = self.db.watek(wid) or {}
        nazwa = self._nazwy().get(agent, agent)
        tytul = " ".join(str(watek.get("tytul") or "Rozmowa").split())[:60]
        baza = f"jarvo_r_{agent}" if watek.get("rozmowca") else f"jarvo_{wid}_{agent}"
        nowa_l = None
        if agent == "jarvo":
            ist_l = self.db.sesje_watku(wid, agent=PROFIL_LEKKI, rola="rozmowa")
            if ist_l:
                rodzic_l = ist_l[-1]["sesja_id"]
                sid_l = f"{baza}-lekki-{WERSJA_LEKKIEJ}-n{os.urandom(3).hex()}"
                await self.brama.utworz_sesje(PROFIL_LEKKI, sid_l, f"Jarvo · {tytul} · {nazwa} · lekki · nowa sesja")
                self.db.dodaj_sesje_profilu(wid, PROFIL_LEKKI, sid_l, rola="rozmowa", powod="rotacja", rodzic=rodzic_l)
                await self.przypnij(PROFIL_LEKKI, sid_l)
                nowa_l = sid_l
        czl = self.db.czlonek(wid, agent)
        tip = czl and (czl.get("sesja_tip") or czl.get("sesja_id"))
        if not tip:
            return nowa_l
        sid = f"{baza}_n{os.urandom(3).hex()}"
        await self.brama.utworz_sesje(agent, sid, f"Jarvo · {tytul} · {nazwa} · nowa sesja")
        self.db.ustaw_sesje(wid, agent, sid, powod="rotacja", rodzic=tip)
        await self.przypnij(agent, sid)
        return sid

    async def przypnij(self, agent: str, sid: str) -> bool:
        """`pinned` w Hermesie (auto-prune nie usunie historii wątku); porażka nie blokuje, obserwator ponawia."""
        try:
            await self.brama.zmien_sesje(agent, sid, pinned=True)
        except self.BladBramy as e:
            self.log(f"jarvo-hq: przypięcie sesji {agent}/{sid} nieudane ({e.kod}), ponowię")
            return False
        self.db.ustaw_przypieta(agent, sid, True)
        return True

    # =========================================================================================== zaplecze omp
    # Przebieg rozmówcy omp (centrum §3.2): wiadomość idzie do skrzynki sesji (omp_sesje.wyslij, klucz = id
    # przebiegu), turę prowadzi proces skrzynki. Stany: przyjety(kolejka | terminal) → pracuje → gotowe | blad;
    # ogon pliku tury (stat co 0,05 s, odczyt przy przyroście) daje te same `przebieg.delta` i `przebieg.narzedzie`
    # co brama Hermesa; linia `koniec` tury kończy przebieg od razu, stan skrzynki (co 0,5 s) jest zapasem.
    def _wpis_omp(self, p: Mapping):
        if self.omp is None or self.omp_dane is None:
            return None
        r = self.db.rozmowca_watku(p["watek_id"])
        if not r or r.get("zaplecze") != "omp":
            return None
        return self.omp.wpisy(self.omp_dane).get(r["cel"])

    def _omp_niedostepny(self, p: Mapping | None, w) -> None:
        powod = getattr(w, "blad", "") if w is not None else ""
        self._koniec(p, "blad", blad={"kod": "niedostepny", "komunikat": "Rozmówca jest niedostępny"
                                      + (f" ({powod})" if powod else "") + "."})

    async def _wyslij_omp(self, pid: str) -> None:
        p = self.db.przebieg(pid)
        if not p or p["stan"] != "wysylanie":
            return
        try:
            w = await self._w_tle(self._wpis_omp, p)
            if w is None or getattr(w, "blad", ""):
                self._omp_niedostepny(p, w)
                return
            payload = p.get("payload") or {}
            tekst = payload.get("tekst") or payload.get("prosba") or ""
            media = [str(o["path"]) for o in payload.get("obrazy") or [] if o.get("path")]
            # zawsze jako dopisek (steer): tura sesji zaczęta poza panelem (budzik, zadanie w tle, inny kanał) bierze
            # wiadomość od razu, a bez tury skrzynka traktuje ją jak zwykłą (26.11: Kernel w turze 1,5 h, wiadomość
            # właściciela czekała w kolejce)
            await self._w_tle(lambda: self.omp.dopisz(w, tekst, pid, media))
        except Exception as exc:
            self.log(f"jarvo-hq: przebieg {pid}: skrzynka sesji {type(exc).__name__}")
            self._koniec(self.db.przebieg(pid), "blad", blad={"kod": "wewnetrzny",
                                                              "komunikat": "Nie udało się położyć wiadomości w skrzynce sesji."})
            return
        try:
            st = await self._w_tle(self.omp.przebieg, w, pid)
        except Exception:                       # tylko etykieta czekania: bez odczytu jak dotąd „w kolejce”
            st = None
        teraz = self.zegar()
        self._przejdz(self.db.przebieg(pid) or p, "przyjety", powod=_powod_omp(st), wyslany_at=p.get("wyslany_at") or teraz,
                      przyjety_at=teraz)
        self._sledz_omp(pid)

    def _sledz_omp(self, pid: str) -> None:
        t = self._omp_sledzone.get(pid)
        if t is None or t.done():
            petla = self._omp_petla_tury if tura_tla(self.db.przebieg(pid)) else self._omp_petla
            self._omp_sledzone[pid] = self._zadanie(petla(pid))

    def tura_omp(self, *, watek_id: str, agent: str, tura: Mapping) -> dict | None:
        """Trwająca tura sesji omp (`omp_sesje.stan`: `tura {id, start, klucze, sama}`), której nie prowadzi żaden
        przebieg panelu: omp ruszył sam (wynik zadania w tle) albo wiadomość przyszła spoza panelu czy z budzika. Zakłada
        przebieg `pracuje` bez wpisu właściciela, z czasem od startu tury, który śledzi jej plik do linii `koniec`
        (30.11 właściciel: nagłówek mówił „pracuje”, a rozmowa nie miała kroków, kółka ani czasu). Jeden na turę
        (`lancuch_id`); None = turę prowadzi przebieg panelu (jej `klucze`) albo już ją śledzimy."""
        tid = str(tura.get("id") or "")
        if not tid or self.omp is None or any(tura_tla(q) for q in self.db.przebiegi_lancucha(TURA_OMP + tid)):
            return None
        if any(self.db.przebieg(str(k)) is not None for k in tura.get("klucze") or []):
            return None
        w = self.db.watek(watek_id)
        if w is None or w.get("usuniety_at"):
            return None
        start = tura.get("start")
        start = float(start) if isinstance(start, (int, float)) and 0 < start <= self.zegar() else self.zegar()
        sama = bool(tura.get("sama"))
        opis = ("(praca własna sesji, bez wiadomości: np. po wyniku zadania w tle)" if sama
                else "(tura sesji z wiadomości spoza panelu)")
        p = self.db.dodaj_przebieg(watek_id=watek_id, wpis_id=None, agent=agent, rola="rozmowa", zrodlo="system",
                                   lancuch_id=TURA_OMP + tid, lancuch_zrodlo="obca", stan="pracuje", powod="",
                                   utworzony_at=start, wyslany_at=start, przyjety_at=start, zaplecze="omp",
                                   payload={"prosba": opis, "obrazy": [], "sama": sama})
        self.log(f"jarvo-hq: przebieg {p['id']} {agent} —→pracuje (tura sesji {tid}{', sama' if sama else ''})")
        self._nadaj_stan(p)
        self._status_watku(watek_id)
        self._sledz_omp(p["id"])
        return p

    def _omp_zdarzenie(self, pid: str, e: Mapping) -> None:
        teraz = float(e["t"]) if isinstance(e.get("t"), (int, float)) else self.zegar()   # czas z ogona tury (restart panelu)
        utajnij = self.utajnij or str
        ref = f"o:_:{e['id']}" if e.get("id") else ""
        if e.get("typ") == "delta" and e.get("tekst"):
            self._zdarzenie(pid, {"event": "message.delta", "delta": str(e["tekst"]), "timestamp": teraz})
        elif e.get("typ") == "mysl_d" and e.get("tekst"):  # myśl na żywo (skrzynka skleja delty do 50 ms)
            od = e.get("od") if isinstance(e.get("od"), (int, float)) else teraz
            self._zdarzenie(pid, {"event": "omp.mysl_delta", "text": utajnij(str(e["tekst"])), "od": od, "timestamp": teraz})
        elif e.get("typ") == "mysl" and (e.get("tekst") or e.get("od") is not None):
            self._zdarzenie(pid, {"event": "omp.mysl", "text": utajnij(str(e.get("tekst") or "")), "od": e.get("od"),
                                  "timestamp": teraz})
        elif e.get("typ") == "narzedzie":
            self._zdarzenie(pid, {"event": "tool.started", "tool": str(e.get("nazwa") or "?"), "ref": ref,
                                  "preview": utajnij(str(e.get("intencja") or "")), "timestamp": teraz,
                                  **({"args": e["args"]} if isinstance(e.get("args"), dict) else {})})
        elif e.get("typ") == "wyjscie" and ref:
            self._zdarzenie(pid, {"event": "tool.output", "ref": ref, "preview": utajnij(str(e.get("tekst") or "")),
                                  "timestamp": teraz})
        elif e.get("typ") == "narzedzie_koniec":
            dz = self.dziennik(pid)
            start = next((k["ts"] for k in reversed(dz.kroki) if ref and k.get("ref") == ref), teraz)
            self._zdarzenie(pid, {"event": "tool.completed", "tool": str(e.get("nazwa") or "?"), "error": bool(e.get("blad")),
                                  "preview": utajnij(str(e.get("tekst") or ""))[-PODGLAD_MAKS:],
                                  "duration": max(0.0, teraz - start), "timestamp": teraz})

    async def _omp_petla(self, pid: str) -> None:
        """Przebieg omp do końca: stan skrzynki (`omp.przebieg`, wpis, gorące pola) najwyżej co OMP_ODSTEP_S, a gdy
        tura jest znana, `stat` pliku tury co OMP_SZYBKO_S i ogon przy każdym przyroście (delty partii idą od razu).
        Linia `koniec` kończy przebieg bez czekania, aż skrzynka przeniesie wiadomość; stan skrzynki to zapas (np. linia
        `koniec` bez `blad` ze starej skrzynki)."""
        tura, od, rozmiar, w = None, 0, -1, None
        stan_at, brak_od = 0.0, None
        dz = self.dziennik(pid)
        try:
            while self._dziala:
                teraz = time.monotonic()
                pelny = w is None or teraz - stan_at >= OMP_ODSTEP_S
                p = self.db.przebieg(pid) if pelny else self.db.przebieg_strumienia(pid)
                if p is None or p["stan"] in STANY_KONCOWE:
                    return
                st = None
                if pelny:
                    stan_at = teraz
                    w = await self._w_tle(self._wpis_omp, p)
                    if w is None:
                        self._omp_niedostepny(p, w)
                        return
                    st = await self._w_tle(self.omp.przebieg, w, pid)
                    # tura z `wlaczony` to cudza tura (dopisek do niej wszedł): jej ogon nie jest tego przebiegu
                    if st.get("tura") and st["tura"] != tura and st.get("stan") in ("pracuje", "gotowe", "zatrzymane",
                                                                                   "blad"):
                        tura, od, rozmiar = st["tura"], 0, -1
                if tura:            # także gdy skrzynka mówi `kolejka`: tura już się skończyła, wiadomość czeka w nowe/
                    nowy = self.omp.rozmiar_tury(w, tura)
                    if st is not None or nowy != rozmiar:
                        rozmiar = nowy
                        zdarzenia, od = await self._w_tle(self.omp.ogon, w, tura, od)
                        koniec = None
                        for e in zdarzenia:
                            if e.get("typ") == "koniec":
                                koniec = e
                            else:
                                self._omp_zdarzenie(pid, e)
                        self._wyslij_delte(pid)           # partia ogona od razu, bez sklejania DELTA_S
                        if st is not None or koniec is not None:
                            p = self.db.przebieg(pid)
                            if p is None or p["stan"] in STANY_KONCOWE:
                                return
                        if koniec is not None and self._omp_koniec(p, koniec):
                            return
                if st is not None:
                    if self._omp_stan(p, st, dz, brak_od):
                        return
                    brak_od = (brak_od or teraz) if st.get("stan") not in (
                        "kolejka", "wlaczony", "pracuje", "gotowe", "zatrzymane", "blad") else None
                    self._zapisz_goraca(pid)
                # w trakcie tury szybko; wiadomość czekająca w skrzynce: tylko pełny odczyt co OMP_ODSTEP_S
                await asyncio.sleep(OMP_SZYBKO_S if tura else max(0.0, stan_at + OMP_ODSTEP_S - time.monotonic()))
        finally:
            self._omp_sledzone.pop(pid, None)

    def _tura_trwa(self, w, tura: str) -> bool:
        """Skrzynka prowadzi teraz tę turę (stan.json, żywy proces)."""
        t = self.omp.czytaj_stan(w).get("tura")
        return isinstance(t, dict) and t.get("id") == tura and bool(self.omp.zyje(t.get("pid")))

    async def _omp_petla_tury(self, pid: str) -> None:
        """Przebieg tury bez wiadomości z panelu (`tura_omp`) do jej końca: ogon pliku tury jak w `_omp_petla` (`stat`
        co OMP_SZYBKO_S, odczyt przy przyroście; po restarcie panelu od początku pliku), linia `koniec` kończy przebieg.
        Tura, której skrzynka nie prowadzi od OMP_BRAK_S, a jej plik nie ma linii `koniec` (skrzynka padła) = `przerwane`."""
        od, rozmiar, w = 0, -1, None
        stan_at, brak_od = 0.0, None
        try:
            while self._dziala:
                teraz = time.monotonic()
                pelny = w is None or teraz - stan_at >= OMP_ODSTEP_S
                p = self.db.przebieg(pid) if pelny else self.db.przebieg_strumienia(pid)
                if p is None or p["stan"] in STANY_KONCOWE:
                    return
                tura = tura_tla(p)
                if pelny:
                    stan_at = teraz
                    w = await self._w_tle(self._wpis_omp, p)
                    if w is None or getattr(w, "blad", ""):
                        self._omp_niedostepny(p, w)
                        return
                    brak_od = None if await self._w_tle(self._tura_trwa, w, tura) else (brak_od or teraz)
                nowy = self.omp.rozmiar_tury(w, tura)
                if pelny or nowy != rozmiar:
                    rozmiar = nowy
                    zdarzenia, od = await self._w_tle(self.omp.ogon, w, tura, od)
                    koniec = None
                    for e in zdarzenia:
                        if e.get("typ") == "koniec":
                            koniec = e
                        else:
                            self._omp_zdarzenie(pid, e)
                    self._wyslij_delte(pid)
                    if pelny or koniec is not None:
                        p = self.db.przebieg(pid)
                        if p is None or p["stan"] in STANY_KONCOWE:
                            return
                    if koniec is not None:
                        self._omp_koniec(p, koniec)
                        return
                if pelny:
                    if brak_od is not None and teraz - brak_od > OMP_BRAK_S:
                        self._omp_koniec(p, {"ok": False})
                        return
                    self._zapisz_goraca(pid)
                await asyncio.sleep(OMP_SZYBKO_S)
        finally:
            self._omp_sledzone.pop(pid, None)

    def _omp_koniec(self, p: dict, e: Mapping) -> bool:
        """Linia `koniec` tury przebiegu; True = przebieg skończony. Nieudana bez `blad` (stara skrzynka, sprzątanie
        po padniętej) albo z `ponowi` (wiadomości zostały w nowe/ i ruszą znowu) rozstrzyga stan skrzynki; przebieg
        tury bez wiadomości z panelu (`tura_tla`) kończy się zawsze, bo nie ma wiadomości, która ruszy jeszcze raz.
        `zatrzymana` (Stop właściciela) = `zatrzymane`, także gdy przebieg nie jest już w `zatrzymywanie`."""
        if e.get("ok"):
            dz = self.dziennik(p["id"])
            if not dz.tekst and e.get("odpowiedz"):
                dz.dopisz(str(e["odpowiedz"]))
            self._koniec(p, "gotowe")
            return True
        if tura_tla(p):
            if p["stan"] == "zatrzymywanie" or e.get("zatrzymana"):
                self._koniec(p, "zatrzymane")
            elif e.get("blad"):
                self._koniec(p, "blad", blad={"kod": "omp", "komunikat": str(e["blad"])[:300]})
            else:
                self._koniec(p, "przerwane", blad={"kod": "omp", "komunikat": "Tura sesji została przerwana."})
            return True
        if "blad" not in e or e.get("ponowi"):
            return False
        if p["stan"] == "zatrzymywanie" or e.get("zatrzymana"):
            self._koniec(p, "zatrzymane")
        else:
            self._koniec(p, "blad", blad={"kod": "omp", "komunikat": str(e.get("blad") or "Tura się nie udała.")[:300]})
        return True

    def _omp_stan(self, p: dict, st: Mapping, dz: Dziennik, brak_od: float | None) -> bool:
        """Pełny odczyt stanu skrzynki (`omp.przebieg`); True = przebieg skończony."""
        s = st.get("stan")
        if s == "kolejka":
            powod = _powod_omp(st)
            if p["stan"] == "dopisany":         # tura skończyła się przed dopiskiem: czeka jako własna tura
                teraz = self.zegar()
                self._przejdz(p, "przyjety", powod=powod, dopisany_do=None, wyslany_at=teraz, przyjety_at=teraz)
            elif p["stan"] == "pracuje":
                # Po limicie lub przerwaniu skrzynka ponawia tę samą wiadomość. Nie wysyłaj jej drugi raz.
                self._przejdz(p, "przyjety", powod=powod)
            elif p["stan"] == "przyjety" and p.get("powod") != powod:
                self._zmien(p, powod=powod)
        elif s == "wlaczony":                   # dopisek wszedł do trwającej tury skrzynki
            # Po zamknięciu tury oś odtwarza związek z wpisu, nie z listy aktywnych prac.
            cel = st.get("dopisany_do")
            if cel and cel != p["id"] and p.get("wpis_id"):
                rodzic = self.db.przebieg(cel)
                if rodzic and rodzic["watek_id"] == p["watek_id"] and rodzic["agent"] == p["agent"]:
                    wpis = self.db.wpis(p["wpis_id"])
                    dane = (wpis or {}).get("dane") or {}
                    if wpis and dane.get("dopisane_do") != cel:
                        self.db.zmien_dane_wpisu(p["wpis_id"], {**dane, "dopisane_do": cel})
            self._koniec(p, "wlaczony")
            return True
        elif s == "pracuje":
            if p["stan"] in ("przyjety", "czeka_na_ture", "dopisany"):
                self._przejdz(p, "pracuje", **({"dopisany_do": None} if p["stan"] == "dopisany" else {}))
        elif s == "gotowe":
            if not dz.tekst and st.get("odpowiedz"):
                dz.dopisz(str(st["odpowiedz"]))
            self._koniec(p, "gotowe")
            return True
        elif s == "zatrzymane":                 # Stop właściciela: nie błąd, nie „Czeka na Ciebie”
            self._koniec(p, "zatrzymane")
            return True
        elif s == "blad":
            if p["stan"] == "zatrzymywanie":
                self._koniec(p, "zatrzymane")
            else:
                self._koniec(p, "blad", blad={"kod": "omp", "komunikat": str(st.get("blad") or "Tura się nie udała.")[:300]})
            return True
        elif brak_od is not None and time.monotonic() - brak_od > OMP_BRAK_S:
            # brak: plik jeszcze nie widoczny albo usunięty ze skrzynki
            self._koniec(p, "zgubione")
            return True
        return False

    async def _stop_omp(self, p: dict) -> dict:
        if p["stan"] not in ("przyjety", "pracuje", "czeka_na_ture"):
            raise Blad(409, "nieaktywny", "Ta praca już się nie toczy.", "This run is not active.")
        w = await self._w_tle(self._wpis_omp, p)
        if p["stan"] != "pracuje":
            # wiadomość jeszcze w skrzynce (limit konta, poprzednia tura): Stop ją wycofuje (11.12: Kernel na limicie
            # Fable, właściciel nie mógł zatrzymać czekającej wiadomości)
            if w is not None and await self._w_tle(self.omp.wycofaj, w, p["id"]):
                self._koniec(self.db.przebieg(p["id"]) or p, "zatrzymane")
                return self.db.przebieg(p["id"]) or p
            # wyścig: tura mogła właśnie ruszyć zanim poller przestawił stan na `pracuje`
            st = await self._w_tle(self.omp.przebieg, w, p["id"]) if w is not None else {}
            if st.get("stan") == "pracuje" and await self._w_tle(self.omp.zatrzymaj, w, p["id"]):
                return self._przejdz(self.db.przebieg(p["id"]) or p, "zatrzymywanie", stop_lokalny=True)
            raise Blad(409, "w_skrzynce", "Wiadomość weszła już do tury sesji; zatrzymaj ją, gdy tura ruszy.",
                       "The message has already joined the session turn; stop it once the turn starts.")
        tid = tura_tla(p)
        if w is None or not await self._w_tle(
                lambda: self.omp.zatrzymaj(w, id_tury=tid) if tid else self.omp.zatrzymaj(w, p["id"])):
            raise Blad(409, "nieaktywny", "Nie udało się zatrzymać tury sesji.", "Could not stop the session turn.")
        return self._przejdz(p, "zatrzymywanie", stop_lokalny=True)

    async def _wyslij(self, pid: str, sprawdzony_profil: str | None = None) -> None:
        p = self.db.przebieg(pid)
        if not p or p["stan"] != "wysylanie":
            return
        if p.get("nastepna_proba_at"):
            await asyncio.sleep(max(0, p["nastepna_proba_at"] - self.zegar()))
            p = self.db.przebieg(pid)
            if not p or p["stan"] != "wysylanie":
                return
        poprzednia_proba = bool(p.get("wyslany_at"))
        if p.get("stop_lokalny"):
            self._stop_bez_id(p, niepewne=poprzednia_proba)
            return
        try:
            # model i tryb (lekki / pełny) ustalane raz przed przygotowaniem bloku, sesją i cialo_sha:
            # ponowienie po restarcie wysyła to samo ciało, tym samym trybem i do tego samego profilu.
            payload = p.get("payload") or {}
            if not (payload.get("tekst") or payload.get("prosba") or payload.get("obrazy")):
                self._koniec(p, "blad", blad={"kod": "brak_tresci",
                                              "komunikat": "Treść tej wiadomości już nie jest przechowywana.",
                                              "komunikat_en": "This message's content is no longer stored."})
                return
            model = payload.get("model")
            if not p.get("cialo_sha"):
                if (p.get("rola") or "rozmowa") == "rozmowa":
                    model = wybor_czlonka(self.db, p["watek_id"], p["agent"])
                    if (p.get("payload") or {}).get("model") != model or (p.get("payload") or {}).get("zmiana_modelu"):
                        pay = dict(p.get("payload") or {})
                        pay.pop("zmiana_modelu", None)
                        pay["model"] = model
                        p = self.db.zmien_przebieg(pid, payload=pay)
                # 8.12: gdy tura trafia na dostawcę bez logowania/klucza/serwera, a podpięty serwer lokalny działa
                # i użytkownik nie wybrał innego dostawcy wprost, kierujemy turę na model lokalny.
                if self.sprawdz_dostawce is not None:
                    dost_wybrany = str((model or {}).get("provider") or "").strip().lower()
                    dost = dost_wybrany
                    if not dost and self.dostawca_profilu is not None:
                        dost = str(await self._w_tle(self.dostawca_profilu, p["agent"]) or "").strip().lower()
                    if dost:
                        st_d = await self._w_tle(self.sprawdz_dostawce, p["agent"], dost)
                        if isinstance(st_d, Mapping) and st_d.get("dziala") is False:
                            zast = None
                            if not dost_wybrany and not czy_lokalny(dost) and self.model_lokalny is not None:
                                zast = await self._w_tle(self.model_lokalny)
                            if isinstance(zast, Mapping) and zast.get("provider") and zast.get("model"):
                                model = {**(model or {}), "provider": str(zast["provider"]), "model": str(zast["model"])}
                                p = self.db.zmien_przebieg(pid, payload={**(p.get("payload") or {}), "model": model,
                                                                         "zmiana_modelu": "dostawca_niedostepny"})
                            else:
                                self._koniec(p, "blad", blad=(
                                    blad_serwera_lokalnego("", dost, **self._lokalny_kontekst(p)) if czy_lokalny(dost)
                                    else blad_braku_logowania(dost, str(st_d.get("sposob") or "oauth"))))
                                return
                # 11.12: rozmowa wybrała model lokalny, którego serwer już nie ma (np. GGUF po przejściu na MLX):
                # tura idzie na model, który serwer ma, a wybór rozmowy się poprawia (okno MODEL i stopka)
                wybrany_m = str((model or {}).get("model") or "")
                if (str((model or {}).get("provider") or "").strip().lower().removeprefix("custom:") == "local-ai"
                        and wybrany_m and self.model_lokalny is not None):
                    zast = await self._w_tle(self.model_lokalny, wybrany_m)
                    if isinstance(zast, Mapping) and zast.get("model") and str(zast["model"]) != wybrany_m:
                        model = {**(model or {}), "provider": "local-ai", "model": str(zast["model"])}
                        p = self.db.zmien_przebieg(pid, payload={**(p.get("payload") or {}), "model": model,
                                                                 "zmiana_modelu": "lokalny_niedostepny"})
                        if (p.get("rola") or "rozmowa") == "rozmowa":
                            self.db.ustaw_model_czlonka(p["watek_id"], p["agent"], model)
                # Decyzja trybu (lekki / pełny): tylko rozmowa z koordynatorem Jarvo (nie karty, specjaliści, nadzór)
                moze_lekki = self._moze_lekki(p)
                dec: Mapping = {}
                tryb = "pelny"
                if moze_lekki and self.wybierz_tryb is not None:
                    dec = await self._w_tle(self.wybierz_tryb, p["watek_id"], p["agent"], model) or {}
                    if dec.get("powod_kod") == "lokalny_okno":
                        self._koniec(p, "blad", blad={"kod": "lokalny_okno", "komunikat": dec["powod"],
                                                     "komunikat_en": dec["powod_en"]})
                        return
                    tryb = "lekki" if dec.get("tryb") == "lekki" else "pelny"
                pay = dict(p.get("payload") or {})
                if pay.get("tryb") != tryb:
                    pay["tryb"] = tryb
                    if tryb == "lekki" and dec.get("powod"):
                        pay["tryb_powod"] = str(dec["powod"])
                    p = self.db.zmien_przebieg(pid, payload=pay)
                # Zastępczy model albo zmiana wyboru po sondzie kolejki może zmienić profil.
                if sprawdzony_profil and self._profil_bramy(p) != sprawdzony_profil and await self._zajety_profil(p):
                    p = self.db.przebieg(pid)
                    if p and p["stan"] == "wysylanie":
                        if p.get("stop_lokalny"):
                            self._koniec(p, "zatrzymane")
                        else:
                            self._przejdz(p, "kolejka", powod="tura", proby=p["proby"] - 1)
                    return
                if moze_lekki:
                    klucz_ost = f"{TRYB_OSTATNI_META}{p['watek_id']}"
                    poprz = str(self.db.meta(klucz_ost) or "")
                    if poprz and poprz != tryb:
                        linia_pl = str(dec.get("powod") or ("Tryb lekki" if tryb == "lekki" else "Pełny Jarvo"))
                        linia_en = str(dec.get("powod_en") or ("Light mode" if tryb == "lekki" else "Full Jarvo"))
                        s_ = self.db.dodaj_wpis(
                            p["watek_id"], rodzaj="system", tekst=linia_pl,
                            dane={"typ": "tryb_zmiana", "tryb": tryb, "powod": linia_pl, "powod_en": linia_en})
                        self.hub.nadaj("watek.wpis", {"watek_id": p["watek_id"], "wpis": s_}, watek_id=p["watek_id"])
                    if poprz != tryb:
                        self.db.ustaw_meta(klucz_ost, tryb)
                if tryb == "lekki" and self.zapewnij_lekki is not None:
                    await self._w_tle(self.zapewnij_lekki)
            if not (p.get("payload") or {}).get("tekst") and not p.get("cialo_sha"):
                p = await self._przygotuj(p)
            payload = p.get("payload") or {}
            tryb = str(payload.get("tryb") or "pelny")
            profil = self._profil_bramy(p)
            sesja = p.get("sesja_id") or await self._sesja(p)
            wejscie = await self._w_tle(self._wejscie, payload)
            p = self.db.przebieg(pid)               # po sondach: Stop albo usunięcie wątku mogły przyjść w trakcie
            if p is None or p["stan"] != "wysylanie":
                return
            if p.get("stop_lokalny"):
                self._stop_bez_id(p, niepewne=poprzednia_proba)
                return
            inst = {"instrukcje": CZAT} if (payload.get("czat") and tryb != "lekki") else {}
            c = self.cialo(sesja, wejscie, p.get("autor"), model, **inst)
            sha = self.cialo_sha(c)
            if p.get("cialo_sha") and p["cialo_sha"] != sha:
                self.log(f"jarvo-hq: BŁĄD przebieg {pid}: ciało ponowienia różni się od pierwszego, nie wysyłam")
                self._koniec(p, "blad", blad={"kod": "wewnetrzny", "komunikat": "Wewnętrzny błąd aplikacji przy ponownym wysłaniu."})
                return
            if not p.get("cialo_sha") or not p.get("sesja_id") or not p.get("wyslany_at"):
                p = self.db.zmien_przebieg(pid, sesja_id=sesja, cialo_sha=sha, wyslany_at=p.get("wyslany_at") or self.zegar())
            try:
                odp = await self.brama.start(profil, cialo_=c, idem=p["idem"])
            except self.BladBramy as e:
                if e.typ != "unknown_execution" or not await self._odblokuj_wczesniejsze(p):
                    raise
                p = self.db.przebieg(pid)
                if not p or p["stan"] != "wysylanie":
                    return
                if p.get("stop_lokalny"):
                    self._stop_bez_id(p, niepewne=poprzednia_proba)
                    return
                odp = await self.brama.start(profil, cialo_=c, idem=p["idem"])
            if not odp.get("run_id"):
                # 202 bez numeru: ten sam klucz może znaleźć pracę, ale też utworzyć ją po raz pierwszy.
                p = self.db.przebieg(pid)
                if not p or p["stan"] != "wysylanie":
                    return
                if p.get("stop_lokalny"):
                    self._stop_bez_id(p, niepewne=True)
                    return
                poprzednia_proba = True
                odp = await self.brama.start(profil, cialo_=c, idem=p["idem"])
        except self.BladBramy as e:
            self._blad_wysylki(pid, e, poprzednia_proba=poprzednia_proba)
            return
        except FileNotFoundError:
            self._koniec(self.db.przebieg(pid), "blad", blad={"kod": "odrzucone", "komunikat": "Obraz z tej wiadomości zniknął z dysku."})
            return
        except Blad as e:
            self._koniec(self.db.przebieg(pid), "blad", blad={"kod": e.kod, "komunikat": e.komunikat,
                                                              "komunikat_en": e.komunikat_en})
            return
        except Exception as exc:
            # 29.11: trzy wiadomości panelu padły na RuntimeError przy wysyłce, ręczne ponowienie po 30 s przeszło;
            # wyjątek z miejscem idzie do dziennika, a wysyłka ponawia się raz sama po 2 s, zanim przebieg dostanie błąd
            ramka = traceback.extract_tb(exc.__traceback__)[-1] if exc.__traceback__ else None
            gdzie = f" @ {Path(ramka.filename).name}:{ramka.lineno} {ramka.name}" if ramka else ""
            self.log(f"jarvo-hq: przebieg {pid}: wysyłka {type(exc).__name__}: {str(exc)[:200]}{gdzie}")
            if not p.get("nastepna_proba_at"):
                self.db.zmien_przebieg(pid, nastepna_proba_at=self.zegar() + PONOW_WEWN_S)
                self._zadanie(self._wyslij(pid))
                return
            self._koniec(self.db.przebieg(pid), "blad", blad={"kod": "wewnetrzny", "komunikat": "Wewnętrzny błąd aplikacji."})
            return
        self._pierwszy_blad.pop(pid, None)
        self._pierwszy_429.pop(pid, None)
        await self._przyjety(pid, odp, agent=profil)

    async def _przyjety(self, pid: str, odp: Mapping, *, agent: str | None = None) -> None:
        p = self.db.przebieg(pid)
        run_id, status = str(odp.get("run_id") or ""), str(odp.get("status") or "started")
        if p is None or p["stan"] in STANY_KONCOWE:
            # wątek usunięty na stałe (albo przebieg zamknięty) w trakcie POST: praca w bramie nie zostaje bez
            # właściciela, nikt by jej już nie zatrzymał
            if run_id and status not in BRAMA_KONCOWE and (agent or p):
                self.log(f"jarvo-hq: przebieg {pid}: przyjęty po usunięciu, zatrzymuję w bramie")
                await self._stop_w_bramie(pid, agent or p["agent"], run_id, sierota=True)
            return
        if not run_id:
            if p.get("stop_lokalny"):
                self._stop_bez_id(p, niepewne=True)
                return
            self._koniec(p, "blad", blad={"kod": "brak_id", "komunikat": "Brama nie potwierdziła numeru pracy.",
                                          "komunikat_en": "The gateway did not confirm the run ID."})
            return
        # Po przyjęciu przez bramę ponawiamy jedynie zapis, nigdy POST na nowym kluczu.
        while True:
            try:
                p = self._przejdz(p, "przyjety", run_id=run_id, przyjety_at=self.zegar(), nastepna_proba_at=None)
                break
            except sqlite3.OperationalError as exc:
                self.log(f"jarvo-hq: przebieg {pid}: zapis przyjęcia: {exc}")
                await asyncio.sleep(ODPYTANIE_S)
                p = self.db.przebieg(pid)
                if not p or p["stan"] in STANY_KONCOWE:
                    if status not in BRAMA_KONCOWE:
                        await self._stop_w_bramie(pid, agent, run_id, sierota=True)
                    return
        if odp.get("replayed"):
            self.log(f"jarvo-hq: przebieg {pid}: brama zwróciła istniejący przebieg ({status})")
        if p.get("stop_lokalny") and status not in BRAMA_KONCOWE:
            await self._stop_bramy(p)
            self._przerwij_lokalny(p)
        if odp.get("replayed") or status in BRAMA_KONCOWE or status == "unknown":
            self._zmien(p, odlaczony=True)        # strumień tego przebiegu mógł już mieć słuchacza: odpytujemy
            self._odpytuj_start(pid)
            return
        if self.metryki_lokalne is not None and czy_lokalny(self._dostawca_przebiegu(p)):
            self._zadanie(self._zapamietaj_baze_metryk(pid, self._model_przebiegu(p)))
        self._sluchacze[pid] = self._zadanie(self._sluchaj(pid))

    def _stop_bez_id(self, p: Mapping, *, niepewne: bool) -> None:
        if not niepewne:
            self._koniec(p, "zatrzymane")
            return
        self._koniec(p, "blad", blad={
            "kod": "stop_niepotwierdzony",
            "komunikat": "Brama nie potwierdziła zatrzymania. Praca może nadal trwać. Sprawdź rozmowę przed ponowieniem.",
            "komunikat_en": "The gateway did not confirm the stop. Work may still be in progress. Check the conversation before retrying.",
        })

    def _blad_wysylki(self, pid: str, e, *, poprzednia_proba: bool) -> None:
        p = self.db.przebieg(pid)
        if p is None or p["stan"] != "wysylanie":
            return
        teraz = self.zegar()
        if p.get("stop_lokalny"):
            # Odmowa bieżącej próby nie rozstrzyga losu wcześniejszego POST.
            self._stop_bez_id(p, niepewne=poprzednia_proba or bool(p.get("wyslany_at")) and (
                e.dotarlo or (e.status or 0) >= 500 or e.typ == "idempotency_key_conflict"))
            return
        if e.kod == "limit":
            # budżet liczą tylko odmowy jedna po drugiej: po dłuższym czekaniu z innego powodu (obca tura, wstrzymane)
            # zaczyna się od nowa
            pierwszy, oczekiwana = self._pierwszy_429.get(pid, (teraz, teraz))
            if teraz - oczekiwana > PRZERWA_429_S:
                pierwszy = teraz
            nastepna = teraz + float(e.ponow_za or 1) + random.uniform(0, 0.5)
            self._pierwszy_429[pid] = (pierwszy, nastepna)
            if teraz - pierwszy > LIMIT_429_S:
                self._koniec(p, "blad", blad={"kod": "limit_bramy", "komunikat": "Jarvo ma teraz za dużo pracy naraz, spróbuj za chwilę."})
            else:
                self._przejdz(p, "kolejka", powod="limit", nastepna_proba_at=nastepna)
            return
        if e.kod == "niedostepna":
            pierwszy = self._pierwszy_blad.setdefault(pid, teraz)
            limit = None if self.aktualizacja() else (BRAMA_MLODA_S if self.brama_mloda() else BRAMA_LIMIT_S)
            if limit is not None and teraz - pierwszy > limit:
                self._pierwszy_blad.pop(pid, None)
                self._koniec(p, "blad", blad={"kod": "brama_niedostepna", "komunikat": "Jarvo nie odpowiada, sprawdź stan."})
            else:
                odstep = ODSTEPY_BRAMY[min(max(int(p.get("proby") or 1) - 1, 0), len(ODSTEPY_BRAMY) - 1)]
                self._przejdz(p, "kolejka", powod="brama", nastepna_proba_at=teraz + odstep)
            return
        if e.typ == "unknown_execution":
            self._blokada(p)
            return
        if e.kod == "klucz":
            self._koniec(p, "blad", blad={"kod": "klucz", "komunikat": "Brakuje klucza profilu tego agenta albo jest zły."})
            return
        if e.kod == "konflikt" and e.typ == "idempotency_key_conflict":
            self.log(f"jarvo-hq: BŁĄD przebieg {pid}: idempotency_key_conflict (ciało różne od pierwszego); czekam na wiersz")
            self._konflikty.setdefault(pid, teraz)
            return
        b_auth = blad_uwierzytelnienia(self.utajnij(e.komunikat or "")[:300], e.typ, self._dostawca_przebiegu(p),
                                       **self._lokalny_kontekst(p))
        if b_auth is not None:
            self._koniec(p, "blad", blad=b_auth)
            return
        self._koniec(p, "blad", blad={"kod": "odrzucone",
                                      "komunikat": self.utajnij(e.komunikat or "Brama odrzuciła wiadomość.")[:300]})

    # =========================================================================================== zdarzenia
    async def _sluchaj(self, pid: str) -> None:
        p = self.db.przebieg(pid)
        if not p or not p.get("run_id"):
            return
        self.dziennik(pid)
        koniec = False
        try:
            async for ev in self.brama.zdarzenia(self._profil_bramy(p), p["run_id"]):
                koniec = self._zdarzenie(pid, ev)
                if koniec:
                    break
        except self.BladBramy as e:
            self.log(f"jarvo-hq: przebieg {pid}: strumień zdarzeń zerwany ({e.kod})")
        except asyncio.CancelledError:
            raise
        except Exception as exc:
            self.log(f"jarvo-hq: przebieg {pid}: strumień {type(exc).__name__}")
        finally:
            self._sluchacze.pop(pid, None)
        if not koniec:
            p = self.db.przebieg(pid)
            if p and p["stan"] not in STANY_KONCOWE:
                self._zmien(p, odlaczony=True)
                self._odpytuj_start(pid)

    def _do_pracy(self, p: dict) -> dict:
        if p["stan"] in ("przyjety", "czeka_na_ture"):
            return self._przejdz(p, "pracuje")
        for z in prosby(p):                 # praca innego narzędzia z tej samej wiadomości nie rozstrzyga prośby
            if self._po_czasie_bramy(z):
                p = self._wygas(p, z)
        return p

    def _po_czasie_bramy(self, z: Mapping) -> bool:
        """Po swoim `approvals.timeout` (tym samym co nasz) brama sama odmawia, zwykle zanim zrobi to kontrola co 1 s:
        prośba, która wtedy znika, wygasła, a nie dostała odpowiedź."""
        return z["request_id"] not in self._odpowiadane and self.zegar() >= float(z["wygasa_at"]) - ZGODA_TOLERANCJA_S

    def _po_zgodzie(self, p: dict, z: Mapping) -> dict:
        """Brama nie czeka już na odpowiedź na prośbę `z`."""
        return self._wygas(p, z) if self._po_czasie_bramy(z) else self._zdejmij(p, z)

    def _zdejmij(self, p: dict, z: Mapping) -> dict:
        """Prośba `z` rozstrzygnięta; tura wraca do pracy dopiero, gdy nie czeka żadna inna."""
        zostaja = [x for x in prosby(p) if x["request_id"] != z["request_id"]]
        return self._przejdz(p, "czeka_na_zgode" if zostaja else "pracuje", zgoda=pole_zgody(zostaja))

    def _zdarzenie(self, pid: str, ev: Mapping) -> bool:
        """Jedno zdarzenie `/v1/runs`; True = zdarzenie końcowe (słuchacz kończy)."""
        typ = str(ev.get("event") or "")
        if typ in ("tool.args", "run.tempo", "run.prefill"):
            p = self.db.przebieg_strumienia(pid)
            if p is None or p["stan"] in STANY_KONCOWE:
                return True
            if p["stan"] in ("przyjety", "czeka_na_ture"):  # spóźniona paczka nie zdejmuje prośby o zgodę
                p = self._do_pracy(self.db.przebieg(pid))
            # bez `ostatnie_at`, listy zdarzeń i zapisu do bazy: cisza dalej liczy się od kroków i tekstu
            dz = self.dziennik(pid)
            if typ == "tool.args":
                self._kod_na_zywo(p, dz, ev)
            elif typ == "run.prefill":
                ile, razem = ev.get("processed"), ev.get("total")
                if dz.lokalny and type(ile) is int and type(razem) is int and 0 <= ile <= razem and razem > 0:
                    dz.postep = {"czyta": True, "lokalny": True, "prefill_n": ile, "prefill_total": razem}
                    self._nadaj(p, "przebieg.postep", {"postep": dict(dz.postep)})
            else:
                self._tempo_tury(p, dz, ev)
            return False
        # Nie buforuj stanu: Stop i zgoda obowiązują już przy kolejnej delcie.
        if typ in ("message.delta", "reasoning.delta", "omp.mysl_delta", "tool.output"):
            p = self.db.przebieg_strumienia(pid)
            if p and p["stan"] != "pracuje":          # przejście stanu (także z kolejki) dostaje cały wiersz
                p = self.db.przebieg(pid)
        else:
            p = self.db.przebieg(pid)
        if p is None or p["stan"] in STANY_KONCOWE:
            return True
        dz = self.dziennik(pid)
        dz.ostatnie_at, dz.ostatnie = float(ev.get("timestamp") or self.zegar()), typ
        dz.zdarzenia.append({"event": typ, "ts": dz.ostatnie_at, **({"tool": ev["tool"]} if ev.get("tool") else {})})
        if dz.postep is not None and (not dz.postep.get("strumien") or typ in ("tool.started", "tool.completed")):
            dz.postep = None
            self._nadaj(p, "przebieg.postep", {"ostatnie_at": dz.ostatnie_at, "postep": None})
        if typ == "message.delta":
            p = self._do_pracy(p)
            tekst = str(ev.get("delta") or "")
            if tekst and dz.mysl is not None:
                self._zamknij_mysl(p, dz)
            if dz.po_narzedziu and tekst:            # tekst po narzędziu = nowy akapit (nie przy pierwszym tekście)
                if dz.tekst and not dz.tekst.endswith("\n\n"):
                    tekst = ("\n" if dz.tekst.endswith("\n") else "\n\n") + tekst
                dz.po_narzedziu = False
            dz.dopisz(tekst)
            self._zaplanuj_delte(pid)
        elif typ == "message.interim":
            if not ev.get("already_streamed"):
                p = self._do_pracy(p)
                self._nadaj(p, "przebieg.komentarz", {"tekst": str(ev.get("text") or ""), "typ": "interim"})
            dz.komentarz = str(ev.get("text") or "").strip() or dz.komentarz
            if ev.get("already_streamed") and dz.komentarz and dz.tekst.rstrip().endswith(dz.komentarz):
                dz.od_znaku = len(dz.tekst)
        elif typ == "reasoning.delta":                # myślenie Hermesa na żywo (wtyczka jarvo-sesje): krok „myślę”
            p = self._do_pracy(p)
            surowy = str(ev.get("delta") or "") if p.get("zrodlo") != "nadzor" else ""
            if surowy:
                if dz.mysl is None:                   # krok „myślę” od pierwszej paczki, tekst do ostatniej spacji
                    dz.mysl_ogon = ""
                    self._krok_mysli(p, dz, dz.ostatnie_at, "", trwa=True)
                ogon = dz.mysl_ogon + surowy
                granica = len(ogon) - MYSL_ZAKLADKA
                ciecie = max(ogon.rfind(" ", 0, granica), ogon.rfind("\n", 0, granica)) + 1 if granica > 0 else 0
                if granica - ciecie > MYSL_MAKS:      # długi ciąg bez spacji: idzie, zakładka zostaje
                    ciecie = granica
                dz.mysl_ogon = ogon[ciecie:]
                tekst = self.utajnij(ogon[:ciecie]) if ciecie else ""
                if tekst:
                    dz.mysl["komentarz"] = (dz.mysl["komentarz"] + tekst)[-MYSL_MAKS:]
                    self._nadaj(p, "przebieg.krokd", {"kid": dz.mysl["kid"], "tekst": tekst[-MYSL_MAKS:]})
        elif typ == "reasoning.available":            # Hermes: kopia widocznego tekstu modelu (już w delcie albo komentarzu)
            p = self._do_pracy(p)                     # bez kroku „myślę”: prawdziwe myśli przychodzą w `reasoning.delta`
        elif typ == "tool.generating":                # model zaczął pisać argumenty narzędzia (wtyczka jarvo-sesje)
            p = self._do_pracy(p)
            self._zamknij_mysl(p, dz)
            dz.po_narzedziu = True
            dz.komentarz = dz.tekst[dz.od_znaku:].strip() or dz.komentarz
            dz.od_znaku = len(dz.tekst)
            krok = self._krok(ev)
            dz.kid += 1
            krok["kid"] = f"t{dz.kid}"
            krok["generuje"] = True
            dz.dodaj_krok(krok)
            dz.generowane.setdefault(krok["narzedzie"], deque()).append(krok)
            dane: dict[str, Any] = {"faza": "start", "krok": dict(krok)}
            self._wyslij_delte(pid)
            if dl16(dz.tekst) > dz.granica_od:
                dz.granica_od = dl16(dz.tekst)
                dane["granica"] = [dz.granica_od, krok["ts"]]
                dz.granice.append(list(dane["granica"]))
                del dz.granice[:-GRANICE_MAKS]
            self._nadaj(p, "przebieg.narzedzie", dane)
        elif typ == "tool.started":
            p = self._do_pracy(p)
            self._zamknij_mysl(p, dz)                 # myśl bez linii końca (stara skrzynka) nie pisze się dalej
            dz.po_narzedziu = True
            dz.komentarz = dz.tekst[dz.od_znaku:].strip() or dz.komentarz
            dz.od_znaku = len(dz.tekst)
            nazwa = str(ev.get("tool") or "?")
            gen_q = dz.generowane.get(nazwa)
            istniejacy = gen_q.popleft() if gen_q else None
            nowy = self._krok(ev)
            if istniejacy is not None:
                kid, ts0 = istniejacy["kid"], istniejacy["ts"]
                self._domknij_kod(p, dz, kid)
                istniejacy.clear()
                istniejacy.update(nowy, kid=kid, ts=ts0)
                krok = istniejacy
                dz.otwarte.setdefault(krok["narzedzie"], deque()).append(krok)
                self._nadaj(p, "przebieg.narzedzie", {"faza": "zmiana", "krok": dict(krok)})
            else:
                krok = nowy
                dz.dodaj_krok(krok)
                dz.otwarte.setdefault(krok["narzedzie"], deque()).append(krok)
                dane = {"faza": "start", "krok": dict(krok)}
                self._wyslij_delte(pid)
                if dl16(dz.tekst) > dz.granica_od:    # tekst przed narzędziem: granica dymka (indeks = wysłany tekst, UTF-16)
                    dz.granica_od = dl16(dz.tekst)
                    dane["granica"] = [dz.granica_od, krok["ts"]]
                    dz.granice.append(list(dane["granica"]))
                    del dz.granice[:-GRANICE_MAKS]
                self._nadaj(p, "przebieg.narzedzie", dane)
        elif typ == "tool.completed":
            p = self._do_pracy(p)
            nazwa = str(ev.get("tool") or "?")
            kolejka = dz.otwarte.get(nazwa) or dz.generowane.get(nazwa)
            krok = kolejka.popleft() if kolejka else None
            if krok is None:
                krok = self._krok(ev)
                dz.dodaj_krok(krok)
            elif krok.get("kid"):
                krok.pop("generuje", None)
                self._domknij_kod(p, dz, krok["kid"])
            try:
                krok["czas_ms"] = int(round(float(ev.get("duration") or 0) * 1000))
            except (TypeError, ValueError):
                krok["czas_ms"] = None
            krok["blad"] = bool(ev.get("error"))
            if ev.get("preview"):
                krok["podglad"] = str(ev["preview"])[:PODGLAD_MAKS]
            self._nadaj(p, "przebieg.narzedzie", {"faza": "koniec", "krok": krok})
        elif typ == "tool.output":                    # wyjście kroku w trakcie (sesje omp): ten sam krok, nowy podgląd
            krok = next((k for k in reversed(dz.kroki) if k.get("ref") and k["ref"] == ev.get("ref")), None)
            if krok is not None and krok.get("czas_ms") is None:
                krok["podglad"] = str(ev.get("preview") or "")[-PODGLAD_MAKS:]
                self._nadaj(p, "przebieg.narzedzie", {"faza": "wyjscie", "krok": krok})
        elif typ == "omp.mysl_delta":                 # myśl pisana na żywo (sesje omp): jeden krok „myślę”, który rośnie
            p = self._do_pracy(p)
            od = float(ev.get("od") or ev.get("timestamp") or self.zegar())
            if dz.mysl is None or dz.mysl["ts"] != od:
                self._zamknij_mysl(p, dz)
                self._krok_mysli(p, dz, od, "", trwa=True)
            tekst = str(ev.get("text") or "")
            dz.mysl["komentarz"] = (dz.mysl["komentarz"] + tekst)[-MYSL_MAKS:]
            self._nadaj(p, "przebieg.krokd", {"kid": dz.mysl["kid"], "tekst": tekst})
        elif typ == "omp.mysl":                       # cała myśl (zredagowana): kończy krok na żywo albo staje jako nowy
            p = self._do_pracy(p)
            tekst = str(ev.get("text") or "")[-MYSL_MAKS:]
            if dz.mysl is not None and (ev.get("od") is None or dz.mysl["ts"] == float(ev["od"])):
                self._zamknij_mysl(p, dz, tekst)
            elif tekst:
                self._krok_mysli(p, dz, float(ev.get("od") or ev.get("timestamp") or self.zegar()), tekst, trwa=False)
        elif typ.startswith("subagent."):
            opis = str(ev.get("goal") or ev.get("summary") or ev.get("preview") or ev.get("text") or "")[:300]
            self._nadaj(p, "przebieg.podagent", {"faza": typ.split(".", 1)[1], "opis": opis})
        elif typ == "approval.request":
            self._prosba_o_zgode(p, ev, dz.komentarz)
        elif typ in ("approval.responded", "approval.settled"):
            rid = numer_prosby(ev)
            z = next((x for x in prosby(p) if not rid or x["request_id"] == rid), None)
            if p["stan"] == "czeka_na_zgode" and z:
                if typ == "approval.settled":        # także po czasie bramy: wtedy to wygaśnięcie, nie odpowiedź
                    self._po_zgodzie(p, z)
                else:
                    self._zdejmij(p, z)
        elif typ == "run.petla":                      # strażnik pętli jarvo-sesje przerwał turę: widoczny krok z próbką
            p = self._do_pracy(p)
            self._zamknij_mysl(p, dz)
            dz.kid += 1
            probka = str(ev.get("probka") or "")
            krok = {"ts": dz.ostatnie_at, "narzedzie": "petla", "verb": "przerwał", "verb_en": "stopped",
                    "detail": "pętlę powtórzeń modelu", "czas_ms": 0, "blad": True, "kid": f"t{dz.kid}",
                    "podglad": (self.utajnij(probka) if self.utajnij else probka)[-PODGLAD_MAKS:]}
            dz.dodaj_krok(krok)
            self._nadaj(p, "przebieg.narzedzie", {"faza": "start", "krok": dict(krok)})
        elif typ == "run.bez_sieci":                   # Hermes czeka na sieć godzinami: pierwsza sesja mówi to od razu
            if self.pierwsza is not None and not dz.liczba_krokow and not dz.tekst.strip() and self.pierwsza.to_ona(p):
                self._koniec(p, "blad", blad=odmowa_dostawcy("Connection error.", "", self._dostawca_przebiegu(p))
                             or blad_serwera_lokalnego("", self._dostawca_przebiegu(p), **self._lokalny_kontekst(p)))
                if p.get("run_id"):
                    self._zadanie(self._stop_w_bramie(pid, self._profil_bramy(p), p["run_id"], sierota=True))
                return True
        elif typ == "run.steered":
            self._nadaj(p, "przebieg.komentarz", {"tekst": "", "typ": "dopisano", "przyjete": bool(ev.get("accepted", True))})
        elif typ == "run.unknown" or (typ in ("error", "run.failed") and
                                     str(ev.get("error") or ev.get("message") or "").startswith("unknown_execution")):
            # Zdarzenie failed nie rozstrzyga wykonania: Hermes mógł zachować tę wiadomość w swojej kolejce.
            self._zmien(p, odlaczony=True, powod="unknown_execution")
            self._sprawdzona_kolejka.discard(pid)
            self._odpytuj_start(pid)
            return True
        elif typ == "error":
            self._koniec_ze_statusu(p, {"status": "failed", "error": ev.get("message") or ev.get("error") or ev})
            return True
        elif typ in ZDARZENIA_KONCOWE:
            self._koniec_ze_statusu(p, {**ev, "status": typ.split(".", 1)[1]})
            return True
        self._zapisz_goraca(pid)
        return False

    def _kod_na_zywo(self, p: Mapping, dz: "Dziennik", ev: Mapping) -> None:
        """`tool.args`: kawałek kodu (bez ucieczek JSON) do kroku `tool.generating` tego samego slotu. Slot dostaje
        najstarszy krok tego narzędzia, który czeka na `tool.started` i nie ma jeszcze slotu; kod żyje w pamięci
        dziennika (KOD_NA_ZYWO_MAKS), do przeglądarki idzie przyrostowo jako `przebieg.krokd` z polem `kod`."""
        slot, nazwa = str(ev.get("slot") or ""), str(ev.get("tool") or "")
        kid = dz.sloty.get(slot)
        if kid is None:
            zajete = set(dz.sloty.values())
            krok = next((k for k in dz.generowane.get(nazwa, ()) if k.get("kid") and k["kid"] not in zajete), None)
            if krok is None:
                return
            kid = dz.sloty[slot] = krok["kid"]
        delta = str(ev.get("delta") or "")
        if delta:
            if self.utajnij is not None and p.get("zrodlo") != "nadzor":
                ogon = dz.pisane_ogon.get(kid, "") + delta
                ciecie = self._ciecie_kodu(ogon)
                dz.pisane_ogon[kid] = ogon[ciecie:]
                delta = self.utajnij(ogon[:ciecie]) if ciecie else ""
            self._dopisz_kod(p, dz, kid, delta)
        sciezka = str(ev.get("path") or "")
        if sciezka and self.utajnij is not None:
            sciezka = self.utajnij(sciezka)
        krok = next((k for k in reversed(dz.kroki) if k.get("kid") == kid), None)
        if sciezka and krok is not None and krok.get("generuje") and not krok.get("detail"):
            e = self.etykieta(krok["narzedzie"], {"path": sciezka}) if self.etykieta else {}
            krok["detail"] = str(e.get("detail") or sciezka)[:140]
            self._nadaj(p, "przebieg.narzedzie", {"faza": "zmiana", "krok": dict(krok)})

    @staticmethod
    def _ciecie_kodu(ogon: str) -> int:
        """Ile znaków surowego kodu może już przejść przez `utajnij`: do końca ostatniej linii przed zakładką, a w linii
        dłuższej niż KOD_LINIA_MAKS do ostatniego odstępu (albo do zakładki)."""
        granica = len(ogon) - KOD_ZAKLADKA
        if granica <= 0:
            return 0
        nl = ogon.rfind("\n", 0, granica)
        if nl >= 0:
            return nl + 1
        if granica < KOD_LINIA_MAKS:
            return 0
        odstep = max(ogon.rfind(" ", 0, granica), ogon.rfind("\t", 0, granica))
        return odstep + 1 if odstep >= 0 else granica

    def _dopisz_kod(self, p: Mapping, dz: "Dziennik", kid: str, delta: str) -> None:
        if not delta:
            return
        czesci = dz.pisane.setdefault(kid, [])
        czesci.append(delta)
        dz.pisane_dl[kid] = dz.pisane_dl.get(kid, 0) + len(delta)
        if dz.pisane_dl[kid] > KOD_NA_ZYWO_MAKS:
            koniec = "".join(czesci)[-KOD_NA_ZYWO_MAKS:]
            dz.pisane[kid], dz.pisane_dl[kid] = [koniec], len(koniec)
        self._nadaj(p, "przebieg.krokd", {"kid": kid, "kod": delta})

    def _domknij_kod(self, p: Mapping, dz: "Dziennik", kid: str) -> None:
        """Narzędzie ruszyło (`tool.started`): reszta kodu, która czekała na koniec linii, przez `utajnij` do kroku."""
        ogon = dz.pisane_ogon.pop(kid, "")
        if ogon:
            self._dopisz_kod(p, dz, kid, self.utajnij(ogon) if self.utajnij is not None else ogon)

    def _tempo_tury(self, p: Mapping, dz: "Dziennik", ev: Mapping) -> None:
        """`run.tempo`: tokeny i t/s z własnego strumienia tej tury (nie z `/metrics` serwera, wspólnego dla wszystkich
        rozmów). Pokazywane dla modelu lokalnego, gdzie kawałek strumienia to token; chmura dzieli tekst inaczej."""
        if dz.lokalny is None:
            dz.lokalny = czy_lokalny(self._dostawca_przebiegu(self.db.przebieg(p["id"])))
        if not dz.lokalny:
            return
        try:
            tokeny, tps = int(ev.get("tokeny") or 0), float(ev.get("tps") or 0)
        except (TypeError, ValueError):
            return
        dz.tempo_at = self.zegar()
        nowy: dict[str, Any] = {"lokalny": True, "strumien": True}
        if tokeny > 0:
            nowy["tokeny"] = tokeny
        if tps > 0:
            nowy["tps"] = round(tps, 1)
        if dz.postep != nowy:
            dz.postep = nowy
            self._nadaj(p, "przebieg.postep", {"postep": dict(nowy)})

    def _krok(self, ev: Mapping) -> dict:
        nazwa = str(ev.get("tool") or "?")
        podglad = str(ev.get("preview") or "")
        e = self.etykieta(nazwa, {"command": podglad, "path": podglad}) if self.etykieta else {}
        krok = {"ts": float(ev.get("timestamp") or self.zegar()), "narzedzie": nazwa, "verb": e.get("verb", nazwa),
                "verb_en": e.get("verb_en", nazwa), "detail": (e.get("detail") or podglad)[:140], "czas_ms": None,
                "blad": False, "podglad": podglad[:PODGLAD_MAKS]}
        if ev.get("ref"):                             # sesja omp: opis w linii, podgląd to wyjście kroku, szczegóły z pliku
            krok.update(ref=str(ev["ref"]), podglad="")
        args = ev.get("args")
        if isinstance(args, Mapping):                 # telefon i Komputer (czytnik_omp.argumenty_urzadzenia): podgląd na żywo
            czyste = {k: v for k, v in args.items() if k in ("phone", "cmd") and isinstance(v, str) and len(v) <= 64
                      or k in ("x", "y", "index") and isinstance(v, (int, float)) and not isinstance(v, bool)}
            if czyste:
                krok["args"] = czyste
        return krok

    def _krok_mysli(self, p: Mapping, dz: Dziennik, ts: float, tekst: str, *, trwa: bool) -> dict:
        """Krok „myślę” w liście kroków (`kid` = adres dla `przebieg.krokd` i zmiany); `trwa` = pisze się na żywo."""
        dz.kid += 1
        krok = {"ts": ts, "komentarz": tekst[-MYSL_MAKS:], "mysl": True, "kid": f"m{dz.kid}"}
        if trwa:
            krok["trwa"] = True
            dz.mysl = krok
        dz.dodaj_krok(krok)
        self._nadaj(p, "przebieg.narzedzie", {"faza": "start", "krok": dict(krok)})
        return krok

    def _zamknij_mysl(self, p: Mapping, dz: Dziennik, tekst: str | None = None) -> None:
        """Koniec myśli na żywo: krok zwija się do linii (`trwa` zdjęte); `tekst` = cała myśl po redakcji."""
        krok, dz.mysl = dz.mysl, None
        if krok is None:
            return
        krok.pop("trwa", None)
        if dz.mysl_ogon:                              # reszta myśli: cały komentarz utajniony jeszcze raz
            krok["komentarz"] = self.utajnij(krok["komentarz"] + dz.mysl_ogon)[-MYSL_MAKS:]
            dz.mysl_ogon = ""
        if tekst is not None:
            krok["komentarz"] = tekst
        self._nadaj(p, "przebieg.narzedzie", {"faza": "zmiana", "krok": dict(krok)})

    def _zaplanuj_delte(self, pid: str) -> None:
        dz = self._dzienniki.get(pid)
        if dz is not None and dz.oczekuje and dz.zaplanowana is None:
            dz.zaplanowana = asyncio.get_running_loop().call_later(DELTA_S, self._wyslij_delte, pid)

    def _wyslij_delte(self, pid: str) -> None:
        dz = self._dzienniki.get(pid)
        if dz is None:
            return
        if dz.zaplanowana is not None:
            dz.zaplanowana.cancel()
            dz.zaplanowana = None
        if not dz.oczekuje:
            return
        tekst, dz.oczekuje = dz.oczekuje, ""
        p = self.db.przebieg_strumienia(pid)
        if p is not None:
            self._nadaj(p, "przebieg.delta", {"tekst": tekst})

    # =========================================================================================== zgoda
    def _prosba_o_zgode(self, p: dict, ev: Mapping, komentarz: str = "") -> dict:
        rid = numer_prosby(ev)
        czekaja = [z for z in prosby(p) if z["request_id"]]
        if rid and (rid in self._wygasle or any(z["request_id"] == rid for z in czekaja)):
            return p
        od = float(ev.get("created_at") or ev.get("timestamp") or self.zegar())
        opis = str(ev.get("description") or "")
        # każda płatność i usunięcie konta pyta osobno: „do końca odpowiedzi” i „zawsze” nie mają tu sensu
        jednorazowa = JEDNORAZOWA_RE.match(opis)
        wybory = WYBORY_JEDNORAZOWE if jednorazowa else [str(c) for c in (ev.get("choices") or WYBORY_JEDNORAZOWE)]
        polecenie = str(ev.get("command") or "")
        if jednorazowa and "(plugin approval rule)" in polecenie:
            tresc = TRESC_PROSBY_RE.search(opis)
            polecenie = tresc[1] if tresc else ""
        zgoda = {"request_id": rid, "od": od, "wygasa_at": od + float(self.czas_zgody(p["agent"])), "wygasla": False,
                 "ryzyko": ryzyko(ev), "opis": self.utajnij(opis)[:500],
                 "polecenie": self.utajnij(polecenie)[:2000], "wybory": wybory,
                 "co": self.utajnij(zdanie_zgody(komentarz)),
                 "klucz_wzorca": str(ev.get("pattern_key") or "")}
        if p["stan"] in ("przyjety", "czeka_na_ture", "pracuje", "czeka_na_zgode"):
            zgoda = pole_zgody([*czekaja, zgoda])
            p = self._przejdz(p, "czeka_na_zgode", zgoda=zgoda)
            self._nadaj(p, "przebieg.zgoda", {"zgoda": zgoda})
        return p

    def _wygas(self, p: dict, z: Mapping) -> dict:
        rid = z["request_id"]
        if rid in self._odpowiadane:                     # odpowiedź właściciela właśnie idzie do bramy
            return p
        if rid:
            self._wygasle[rid] = self.zegar()
            if rid in self._decyzje:
                # Upływ czasu nie dowodzi, że wysłana decyzja nie dotarła.
                return self._zdejmij(p, z)
        zostaja = [x for x in prosby(p) if x["request_id"] != rid]
        z = {**z, "wygasla": True}
        if zostaja:                                      # panel dostaje wygasłą, a po niej te, które dalej czekają
            self._nadaj(p, "przebieg.zgoda", {"zgoda": z})
            p = self._przejdz(p, "czeka_na_zgode", zgoda=pole_zgody(zostaja))
        else:
            p = self._przejdz(p, "pracuje", zgoda=z)
            self._nadaj(p, "przebieg.zgoda", {"zgoda": z})
        self.log(f"jarvo-hq: przebieg {p['id']}: czas na zgodę minął")
        return p

    async def zgoda(self, pid: str, wybor: str, request_id: str) -> dict:
        p = self._wez(pid)
        z = next((x for x in prosby(p) if x["request_id"] == request_id), None)
        wygasla = Blad(409, "zgoda_wygasla", "Czas minął: polecenie nie zostało wykonane.",
                       "Time is up: the command did not run.")
        if p["stan"] == "zatrzymywanie" or p.get("stop_lokalny"):
            raise Blad(409, "nieaktywny", "Pracę zatrzymano lub trwa jej zatrzymywanie. Nie przekazano decyzji.",
                       "The run has stopped or is stopping. The decision was not forwarded.")
        wyslana = self._decyzje.get(request_id)
        niepewna = request_id in self._decyzje and wyslana is None
        def brak_potwierdzenia(status: int = 409) -> Blad:
            return Blad(status, "brak_potwierdzenia", "Nie udało się potwierdzić decyzji. Sprawdź wynik pracy agenta.",
                        "The decision could not be confirmed. Check the result of the agent's work.")
        if p["stan"] != "czeka_na_zgode" or z is None:
            if wyslana:
                return self._decyzja_doszla(p, wyslana, wybor)
            raise brak_potwierdzenia() if niepewna else wygasla
        if self.zegar() >= float(z["wygasa_at"]):
            self._wygas(p, z)
            raise brak_potwierdzenia() if niepewna else wygasla
        if wybor not in (z.get("wybory") or []):
            raise Blad(422, "zly_wybor", "Taki wybór nie był proponowany.", "That choice was not offered.")
        if request_id in self._odpowiadane:
            raise Blad(409, "zgoda_w_toku", "Odpowiedź na tę prośbę już idzie do agenta.",
                       "An answer to this request is already on its way.")
        self._odpowiadane.add(request_id)
        try:
            await self.brama.zgoda(self._profil_bramy(p), p["run_id"], wybor, request_id)
        except self.BladBramy as e:
            self._odpowiadane.discard(request_id)
            if e.dotarlo:
                # Zakończenie prośby nie mówi, którą decyzję przyjęto ani czy minął czas.
                self._decyzje[request_id] = None
                self._wygasle[request_id] = self.zegar()
                niepewna = True
            if e.status == 409 or e.typ in ("approval_not_pending", "approval_not_active"):
                q = self.db.przebieg(pid)
                czeka = bool(q) and q["stan"] == "czeka_na_zgode" and any(x["request_id"] == request_id for x in prosby(q))
                if niepewna:
                    if czeka:
                        self._po_zgodzie(q, z)
                    raise brak_potwierdzenia() from None
                if czeka:
                    self._wygas(q, z)
                raise wygasla from None
            if niepewna:
                raise brak_potwierdzenia(503) from None
            raise Blad(503, "brama", "Jarvo chwilowo nie odpowiada, spróbuj jeszcze raz.",
                       "Jarvo is not responding right now, try again.") from None
        except BaseException:
            self._odpowiadane.discard(request_id)
            raise
        self._odpowiadane.discard(request_id)
        self._decyzje[request_id] = wybor
        self._wygasle[request_id] = self.zegar()    # spóźniony stan bramy sprzed odpowiedzi nie przywróci prośby
        p = self._wez(pid)                          # wątek mógł zostać usunięty na stałe w trakcie: 404
        if p["stan"] == "czeka_na_zgode" and any(x["request_id"] == request_id for x in prosby(p)):
            p = self._zdejmij(p, z)
        self.log(f"jarvo-hq: przebieg {pid}: zgoda {wybor}")
        return p

    @staticmethod
    def _decyzja_doszla(p: dict, wyslana: str, wybor: str) -> dict:
        """Ponowienie decyzji, którą brama już przyjęła: ta sama to sukces, inna nie udaje, że coś zmieniła."""
        if wybor == wyslana:
            return p
        raise Blad(409, "decyzja_przyjeta", "Agent dostał już Twoją poprzednią odpowiedź. Tej nie przekazano.",
                   "The agent already got your previous answer. This one was not sent.")

    # =========================================================================================== stop, dopisz
    async def stop(self, pid: str) -> dict:
        p = self._wez(pid)
        if p.get("zaplecze") == "omp" and p["stan"] != "zatrzymywanie":
            return await self._stop_omp(p)
        if p["stan"] == "zatrzymywanie":
            if p.get("stop_lokalny") and pid not in self._stop_proby:
                return p                                # stop doszedł do bramy: czekamy na koniec tury
            # poprzedni stop nie doszedł (albo zatrzymuje brama, nie my): drugi Stop wysyła go od razu
            self._stop_proby.pop(pid, None)
            self._wstrzymaj_kolejke(p)
            if not p.get("stop_lokalny"):
                p = self._zmien(p, stop_lokalny=True)
            await self._stop_bramy(p)
            self._przerwij_lokalny(p)
            return self.db.przebieg(pid) or p
        if p["stan"] not in ("wysylanie",) + STANY_Z_PRZEBIEGIEM:
            raise Blad(409, "nieaktywny", "Ta praca już się nie toczy.", "This run is not active.")
        self._wstrzymaj_kolejke(p)
        if p["stan"] == "wysylanie":                    # 202 jeszcze nie przyszło: stop zaraz po przyjęciu
            return self._zmien(p, stop_lokalny=True)
        p = self._przejdz(p, "zatrzymywanie", stop_lokalny=True)
        if not p.get("run_id"):
            # tura tylko z osi czasu (po konflikcie klucza): bramie nie ma czego wysłać, przebieg kończy kontrola
            # z state.db, gdy tura się skończy (kolejka członka już wstrzymana)
            self.log(f"jarvo-hq: przebieg {pid}: stop bez run_id, czekam na koniec tury w state.db")
        await self._stop_bramy(p)
        self._przerwij_lokalny(p)
        return self.db.przebieg(pid) or p              # wątek usunięty na stałe w trakcie: ostatni znany wiersz

    def _przerwij_lokalny(self, p: Mapping) -> None:
        if self.przerwij_lokalny is not None and self._dostawca_przebiegu(p).removeprefix("custom:") == "local-ai":
            self.przerwij_lokalny()

    def _wstrzymaj_kolejke(self, p: Mapping) -> None:
        for q in self.db.przebiegi_watku(p["watek_id"], aktywne=True):
            if (q["id"] != p["id"] and q["agent"] == p["agent"] and (q.get("rola") or "rozmowa") == (p.get("rola") or "rozmowa")
                    and q["stan"] == "kolejka" and q.get("powod") != "wstrzymane"):
                self._przejdz(q, "kolejka", powod="wstrzymane")

    async def _stop_bramy(self, p: Mapping) -> None:
        if not p.get("run_id"):
            return
        if p["stan"] != "zatrzymywanie":
            p = self._przejdz(p, "zatrzymywanie", stop_lokalny=True)
        await self._stop_w_bramie(p["id"], self._profil_bramy(p), p["run_id"])

    async def _stop_w_bramie(self, pid: str, agent: str, run_id: str, *, sierota: bool = False) -> None:
        """POST stopu. Chwilowy błąd = wpis w `_stop_proby` (z agentem i run_id): kontrola ponawia go w tle także
        wtedy, gdy wiersza przebiegu już nie ma (`sierota`: wątek usunięty na stałe, praca w bramie trwa dalej)."""
        try:
            await self.brama.stop(agent, run_id)
        except self.BladBramy as e:
            if e.kod in ("nieaktywny", "konflikt", "brak"):    # przebieg w bramie już się nie toczy (albo go nie ma)
                self._stop_proby.pop(pid, None)
                if e.kod == "brak" or self.db.przebieg(pid) is None:
                    return
                try:
                    st = await self.brama.stan(agent, run_id)
                except self.BladBramy:
                    return
                if st.get("status") == "unknown":
                    self._odpytuj_start(pid)
                elif st.get("status") in BRAMA_KONCOWE:
                    await self._koniec_ze_statusu_async(self.db.przebieg(pid), st)
                return
            teraz = self.zegar()
            byl = self._stop_proby.get(pid) or {"n": 0, "od": teraz, "sierota": sierota}
            self._stop_proby[pid] = {**byl, "n": byl["n"] + 1, "at": teraz, "agent": agent, "run_id": run_id,
                                     "sierota": byl["sierota"] or sierota}
            self.log(f"jarvo-hq: przebieg {pid}: stop nieudany ({e.kod}), próba {byl['n'] + 1}, ponowię")
            return
        self._stop_proby.pop(pid, None)
        if sierota:
            self.log(f"jarvo-hq: przebieg {pid}: zatrzymany w bramie (bez wiersza)")

    def _ponow_stopy(self, teraz: float) -> None:
        """Kontrola: nieudane stopy ponawiane w tle (co 5 s, po 5 próbach co 30 s), dopóki przebieg jest
        w `zatrzymywanie` albo (sierota, bez wiersza) najwyżej godzinę; wolna brama nie wstrzymuje kontroli."""
        for pid, s in list(self._stop_proby.items()):
            if pid in self._stop_w_locie:
                continue
            p = self.db.przebieg(pid)
            sierota = s["sierota"] or p is None
            if not sierota and not (p["stan"] == "zatrzymywanie" and p.get("stop_lokalny")):
                self._stop_proby.pop(pid, None)     # przebieg się skończył albo zatrzymuje go już brama
                continue
            if sierota and teraz - s["od"] > STOP_SIEROTA_S:
                self._stop_proby.pop(pid, None)
                self.log(f"jarvo-hq: przebieg {pid}: stop bez wiersza nieudany od godziny, przestaję ponawiać")
                continue
            if teraz - s["at"] < (STOP_PONOW_S if s["n"] < STOP_PROBY else STOP_PONOW_WOLNO_S):
                continue
            if p is None and not s["sierota"]:
                self._stop_proby[pid] = {**s, "sierota": True}
            self._stop_w_locie.add(pid)
            self._zadanie(self._ponow_stop(pid, s["agent"], s["run_id"], sierota))

    async def _ponow_stop(self, pid: str, agent: str, run_id: str, sierota: bool) -> None:
        try:
            await self._stop_w_bramie(pid, agent, run_id, sierota=sierota)
        finally:
            self._stop_w_locie.discard(pid)

    def _wchodzi_do_tury(self, p: Mapping) -> bool:
        """Wiadomość właściciela wchodzi do trwającej tury; zlecenia i budzenia czekają na jej koniec. Tak samo meldunek
        programu („[Strażnik CPU, nie właściciel] …”; 24.12 przerwał render dla właściciela). Sesja omp dostaje go od
        razu i sama decyduje, co z nim zrobić."""
        if (p.get("zrodlo") or "wlasciciel") != "wlasciciel" or (p.get("rola") or "rozmowa") != "rozmowa":
            return False
        return (str(p["agent"]).startswith("s:") or self.omp is None
                or self.omp.automat((p.get("payload") or {}).get("prosba")) is None)

    def _wczesniejsza_czeka(self, q: Mapping) -> bool:
        """Czy do tury tego członka idzie albo czeka starsza wiadomość właściciela. Nowsza staje za nią w kolejce,
        a dyspozytor dokłada je po kolei (poprawka nie wyprzedza polecenia, którego dotyczy)."""
        kiedy = (float(q.get("utworzony_at") or 0), q["id"])
        return any(p["agent"] == q["agent"] and p["id"] != q["id"] and self._wchodzi_do_tury(p)
                   and (float(p.get("utworzony_at") or 0), p["id"]) < kiedy
                   and ((p["stan"] == "kolejka" and p.get("powod") not in TRZYMANE)
                        or (p["stan"] == "dopisany" and p["id"] in self._w_locie))
                   for p in self.db.przebiegi_watku(q["watek_id"], aktywne=True))

    def _zlecenie_tury(self, cel: Mapping) -> str:
        """Słowa właściciela, od których zaczęła się tura: do przypomnienia przy dopisku."""
        w = self.db.wpis(cel["wpis_id"]) if cel.get("wpis_id") else None
        return (((w or {}).get("dane") or {}).get("wlasne") or (w or {}).get("tresc")
                or (cel.get("payload") or {}).get("prosba") or "")

    async def _auto_dopisz(self, p: Mapping) -> bool:
        """Dyspozytor: wiadomość właściciela czekająca na koniec tury członka (`zajety_agent`, np. sprzed wdrożenia
        albo odrzucona przez steer, bo tura dopiero ruszała) idzie do tej tury, gdy tylko przyjmuje ona dopiski
        (Hermes: `pracuje` z `run_id`; omp: tura procesu RPC skrzynki). Jedna próba na parę (wiadomość, tura);
        `wstrzymane` i `misja` tu nie trafiają (tylko właściciel). True = wiadomość opuściła kolejkę."""
        if (not self.auto_dopisek or p.get("wyslany_at") or not self._wchodzi_do_tury(p)
                or self._wczesniejsza_czeka(p)):
            return False
        cel, _powod = await self.do_dopisania(p["watek_id"], p["agent"], auto=True)
        if cel is None or self._auto_proby.get(p["id"]) == cel["id"]:
            return False
        self._auto_proby[p["id"]] = cel["id"]
        try:
            q = await self._dopisz_z_kolejki(p, cel, None)
        except Blad:
            return False
        self.log(f"jarvo-hq: przebieg {p['id']} {p['agent']}: z kolejki dopisany sam do {cel['id']}")
        return q.get("stan") != "kolejka"

    async def dopisz_kolejke(self, pid: str, *, klucz: str | None = None) -> dict:
        """„Wyślij teraz do trwającej pracy” na wiadomości czekającej w kolejce (także `wstrzymane`; Hermes i omp).
        Cel wskazuje `do_dopisania`; gdy go nie ma, 409 z powodem po polsku i po angielsku (`dane.powod`)."""
        q = self._wez(pid)
        if klucz and (q.get("payload") or {}).get("klucz_dopisz") == klucz:
            return q
        if q["stan"] != "kolejka":
            raise Blad(409, "nieaktywny", "Ta wiadomość już nie czeka w kolejce.", "This message is no longer queued.")
        akt, powod = await self.do_dopisania(q["watek_id"], q["agent"])
        if akt is None and not powod and q.get("powod") == "tura":
            powod = "inny_kanal"                    # sesję członka trzyma cudza tura (budzenie, terminal, inny kanał)
        if akt is None or (q.get("rola") or "rozmowa") != "rozmowa":
            pl, en = POWODY_DOPISKU.get(powod) or POWODY_DOPISKU[""]
            raise Blad(409, "nieaktywny", pl, en, powod=powod or "wolny")
        return await self._dopisz_z_kolejki(q, akt, klucz, recznie=True)

    async def _dopisz_z_kolejki(self, q: Mapping, akt: Mapping, klucz: str | None, *, recznie: bool = False) -> dict:
        """Wiadomość z kolejki do trwającej tury `akt`. Przebieg idzie do `dopisany` przed steerem (dyspozytor nie wyśle
        go w tym czasie drugi raz) z `payload.klucz_dopisz` (powtórzone żądanie dostaje ten sam przebieg); steer
        odrzucony = wraca do kolejki z tym samym powodem, a gdy cel w tym czasie zatrzymano, jako `wstrzymane` (jak
        reszta kolejki tego członka po Stopie). omp: `omp_sesje.dopisz` z kluczem tego przebiegu (`tryb: kolejka` =
        tura skończyła się w międzyczasie, wiadomość czeka w skrzynce jako własna tura)."""
        pid = q["id"]
        q = self.db.przebieg(pid)
        if q is None or q["stan"] != "kolejka":
            raise Blad(409, "nieaktywny", "Ta wiadomość już nie czeka w kolejce.", "This message is no longer queued.")
        powod = q.get("powod") or "start"
        if powod in TRZYMANE and not recznie:
            raise Blad(409, "nieaktywny", "Wiadomość wstrzymana.", "Message on hold.")
        payload = dict(q.get("payload") or {})
        tekst = payload.get("prosba") or ""
        nowy = dict(payload)
        if klucz:
            nowy["klucz_dopisz"] = klucz
        if akt.get("zaplecze") != "omp":
            # Ta sama wiadomość może wrócić do kolejki i trafić do innej tury. Stary ślad nie kwituje nowej próby.
            znak = pid if not payload.get("znak_dopisku") else f"p_{secrets.token_hex(11)[:21]}"
            nowy["znak_dopisku"] = f"[Panel: dopisek {znak}]"
        q = self._przejdz(q, "dopisany", dopisany_do=akt["id"], payload=nowy)
        if q["stan"] != "dopisany":
            raise Blad(409, "nieaktywny", "Ta wiadomość już nie czeka w kolejce.", "This message is no longer queued.")

        def z_powrotem() -> None:
            cel = self.db.przebieg(akt["id"])
            p_ = "wstrzymane" if cel is not None and (cel.get("stop_lokalny") or cel["stan"] in ("zatrzymywanie", "zatrzymane")) \
                else powod                          # Stop celu w trakcie steera: ta wiadomość też czeka na właściciela
            self._przejdz(q, "kolejka", powod=p_, dopisany_do=None, payload=payload)
            self._budz()

        self._w_locie.add(pid)
        try:
            if akt.get("zaplecze") == "omp":
                w = await self._w_tle(self._wpis_omp, q)
                if w is None or getattr(w, "blad", ""):
                    raise RuntimeError("rozmówca niedostępny")
                media = [str(o["path"]) for o in payload.get("obrazy") or [] if o.get("path")]
                tekst = payload.get("tekst") or tekst
                wynik = await self._w_tle(lambda: self.omp.dopisz(w, tekst, pid, media))
            else:
                angielski = await self._w_tle(self.angielski)
                tekst = self.czytnik.z_przypomnieniem(tekst.strip(), self._zlecenie_tury(akt), angielski)
                tekst = f"{tekst}\n{nowy['znak_dopisku']}"
                odp = await self.brama.dopisz(self._profil_bramy(akt), akt["run_id"], tekst)
                if odp.get("accepted") is False:
                    raise self.BladBramy("nieaktywny")
        except BaseException as e:
            self._w_locie.discard(pid)
            niepewne = isinstance(e, self.BladBramy) and (
                e.dotarlo or e.status in (200, 201, 202, 408) or (e.status or 0) >= 500)
            if akt.get("zaplecze") != "omp" and (isinstance(e, asyncio.CancelledError) or niepewne):
                # Utrata odpowiedzi nie oznacza odmowy. Jak po restarcie, sprawdź ślad odbioru po końcu tury.
                wynik = self._po_steerze(q)
                if isinstance(e, asyncio.CancelledError):
                    raise
                return wynik
            z_powrotem()
            if isinstance(e, Exception):            # odmowa bramy albo skrzynki; anulowanie zadania idzie dalej
                raise Blad(409, "nieaktywny", "Agent właśnie kończy, wiadomość pójdzie normalnie.",
                           "The agent is finishing, the message will be sent normally.") from None
            raise
        self._w_locie.discard(pid)
        self._budz()                                # kolej na następną wiadomość do tej tury
        if akt.get("zaplecze") != "omp":
            return self._po_steerze(q)
        self.log(f"jarvo-hq: przebieg {pid} {q['agent']} kolejka→dopisany (do {akt['id']}, {wynik.get('tryb') or '?'})")
        if wynik.get("tryb") == "kolejka":
            teraz = self.zegar()
            q = self._przejdz(q, "przyjety", powod="kolejka", dopisany_do=None, wyslany_at=teraz, przyjety_at=teraz)
        else:
            self._nadaj_stan(q)
        self._status_watku(q["watek_id"])
        self._sledz_omp(pid)
        return self.db.przebieg(pid) or dict(q)

    async def do_dopisania(self, wid: str, agent: str, *, auto: bool = False) -> tuple[dict | None, str]:
        """Trwający przebieg członka, do którego wiadomość może pójść od razu (Enter w trakcie pracy, „Wyślij teraz
        do trwającej pracy”, dyspozytor), albo (None, powód). Pusty powód = agent nic nie robi (zwykła wysyłka); inny =
        czemu się nie da (`POWODY_DOPISKU`): `zgoda` (brama przyjmuje steer tylko od przebiegu `running`),
        `zatrzymywanie`, `wysylanie` (tura jeszcze nie ruszyła), `terminal` (sesję omp trzyma terminal),
        `stara_skrzynka` (tura omp zaczęta przez starą skrzynkę `-p`, bez procesu RPC: nie przyjmuje dopisków).
        `auto` (dyspozytor): tylko tura, która już pracuje."""
        akt = [p for p in self.db.przebiegi_watku(wid, aktywne=True)
               if p["agent"] == agent and (p.get("rola") or "rozmowa") == "rozmowa" and p.get("zrodlo") != "nadzor"
               and p["stan"] in STANY_W_LIMICIE]
        if not akt:
            return None, ""
        p = akt[0]
        if p["stan"] in ("czeka_na_zgode", "zatrzymywanie"):
            return None, "zgoda" if p["stan"] == "czeka_na_zgode" else "zatrzymywanie"
        if auto and p["stan"] != "pracuje":
            return None, "wysylanie"
        if p.get("zaplecze") == "omp":
            if p["stan"] == "przyjety" and p.get("powod") == "terminal":
                return None, "terminal"
            if p["stan"] not in ("przyjety", "pracuje"):
                return None, "wysylanie"
            if p["stan"] == "pracuje" and await self._w_tle(self._omp_stara_tura, p):
                return None, "stara_skrzynka"
            return p, ""
        if p["stan"] in ("pracuje", "czeka_na_ture", "przyjety") and p.get("run_id"):
            return p, ""
        return None, "wysylanie"

    def _omp_stara_tura(self, p: Mapping) -> bool:
        """Tura skrzynki trwa, ale bez procesu RPC (stara skrzynka `omp -p`): dopisek nie wejdzie do niej."""
        try:
            w = self._wpis_omp(p)
            if w is None or getattr(w, "blad", ""):
                return False
            s = self.omp.czytaj_stan(w)
            t = s.get("tura")
            return isinstance(t, dict) and bool(self.omp.zyje(t.get("pid"))) and self.omp.proces_skrzynki(w, s) is None
        except Exception:
            return False

    async def dopisz_zapisany(self, q: dict, cel: dict) -> dict:
        """Dopisek ma już wpis i klucz powtórki. Po odmowie pozostaje jednym zleceniem w kolejce."""
        aktualny = self.db.przebieg(cel["id"])
        if (not aktualny or aktualny["stan"] not in ("przyjety", "pracuje", "czeka_na_ture")
                or not self._wchodzi_do_tury(q) or self._wczesniejsza_czeka(q)):
            return self.db.przebieg(q["id"]) or q
        try:
            return await self._dopisz_z_kolejki(q, aktualny, None)
        except Blad:
            return self.db.przebieg(q["id"]) or q

    def _po_steerze(self, q: Mapping) -> dict:
        """Jeśli tura skończyła się w trakcie HTTP, dopiero teraz można rozliczyć jej dopisek."""
        q = self.db.przebieg(q["id"]) or dict(q)
        cel = self.db.przebieg(q.get("dopisany_do") or "")
        if q["stan"] == "dopisany" and (cel is None or cel["stan"] in STANY_KONCOWE):
            self._rozlicz_dopisek(q, cel)
        self._nadaj_stan(q)
        self._status_watku(q["watek_id"])
        return q

    @staticmethod
    def _linie(tekst: Any) -> list[str]:
        """Tekst dopisku tak, jak go trzyma Hermes (`strip`), jako lista linii; pusty = []."""
        t = str(tekst or "").strip()
        return t.split("\n") if t else []

    @staticmethod
    def _podzial(linie: list[str], teksty: list[list[str]]) -> set[int] | None:
        """Jedyny podział `linie` (`pending_steer`) na całe teksty dopisków, po kolei, każdy najwyżej raz: indeksy
        tych, które wróciły. None = takiego podziału nie ma albo jest ich kilka (nie wiadomo, który wrócił)."""
        n, k = len(linie), len(teksty)
        ile = [[0] * (k + 1) for _ in range(n + 1)]     # ile[i][j]: sposoby pokrycia linie[i:] tekstami j.. (do 2)
        for j in range(k + 1):
            ile[n][j] = 1
        for i in range(n - 1, -1, -1):
            for j in range(k - 1, -1, -1):
                t = teksty[j]
                w = ile[i][j + 1]
                if t and linie[i:i + len(t)] == t:
                    w += ile[i + len(t)][j + 1]
                ile[i][j] = min(w, 2)
        if ile[0][0] != 1:
            return None
        wrocily, i = set(), 0
        for j, t in enumerate(teksty):
            if t and linie[i:i + len(t)] == t and ile[i + len(t)][j + 1] == 1:
                wrocily.add(j)
                i += len(t)
        return wrocily

    def _rozdziel(self, kandydaci: list[dict], pending: Any) -> set[str]:
        """Jednoznacznie zwrócone dopiski; brak na liście nie jest pokwitowaniem. Dopiski sprzed aktualizacji nie mają
        znaku przebiegu, więc rozróżnia je podział tekstu."""
        if pending is _NIEZNANE or not pending:
            return set()
        if isinstance(pending, (list, tuple)):
            pending = "\n".join(str(x) for x in pending)
        pending = str(pending)
        znaki = {q["id"]: (q.get("payload") or {}).get("znak_dopisku") for q in kandydaci}
        stare = [q for q in kandydaci if not znaki[q["id"]]]
        if not stare:
            return {pid for pid, znak in znaki.items() if znak in pending}
        wrocily = self._podzial(pending.split("\n"), [self._linie((q.get("payload") or {}).get("prosba")) for q in stare])
        return {stare[i]["id"] for i in wrocily or ()}

    def _rozlicz_dopisek(self, q: Mapping, cel: Mapping | None) -> None:
        """Odpytanie bramy jednego agenta nie wstrzymuje kontroli pozostałych rozmów."""
        pid = q["id"]
        if pid in self._w_locie or q.get("zaplecze") == "omp":
            return
        self._w_locie.add(pid)

        async def rozlicz():
            try:
                await self._dopisany_z_osi(q, cel)
            finally:
                self._w_locie.discard(pid)

        self._zadanie(rozlicz())

    def _zwroc_dopisek(self, q: Mapping, cel: Mapping | None, *, niepewny: bool = False) -> dict:
        powod = "wstrzymane" if niepewny or (cel or {}).get("stop_lokalny") else "zajety_agent"
        # znowu osobna wiadomość: ten sam klucz może ją dopisać do następnej tury
        payload = {k: v for k, v in (q.get("payload") or {}).items() if k != "klucz_dopisz"}
        wynik = self._przejdz(q, "kolejka", powod=powod, dopisany_do=None, payload=payload)
        self._budz()
        return wynik

    def _brama_po_turze(self, cel: Mapping) -> bool:
        if (cel.get("blad") or {}).get("kod") == "przerwana_restartem":
            return True
        if not cel.get("przyjety_at"):
            return False
        try:
            return (self.czytnik.root.parent / "gateway.pid").stat().st_mtime > float(cel["przyjety_at"])
        except OSError:
            return False

    async def _dopisany_z_osi(self, q: Mapping, cel: Mapping | None) -> None:
        """Po końcu tury dopisek mógł trafić do historii albo wciąż czekać w buforze bramy."""
        pid = q["id"]
        pay = q.get("payload") or {}
        znak = pay.get("znak_dopisku")
        profil, sesje = self._profil_bramy(cel or q), self._rodowod(cel or q)
        od = float(q.get("utworzony_at") or 0) - OKNO_SHA
        start, bledy, braki = self._proby_odbioru.get(pid, (time.monotonic(), 0, 0))

        async def w_historii():
            steery = await self._w_tle(self.czytnik.steery_po, profil, sesje, od)
            if steery is None:
                return None
            if znak:
                return any(znak in t for t in steery)
            return any(self.czytnik.dopisek_w_steerze(t, pay.get("prosba")) for t in steery)

        jest = await w_historii()
        dz = self._dzienniki.get(cel["id"]) if cel else None
        zwrocony = bool(dz and pid in dz.zwrocone)
        restart = bool(not jest and cel and self._brama_po_turze(cel))
        niedostepna = brak = False
        if znak and not jest and not restart:
            try:
                if not dz and cel and cel.get("run_id"):
                    # Awaria po zapisie końca celu, przed zapisaniem powrotu jego dopisku do kolejki.
                    try:
                        st = await self.brama.stan(profil, cel["run_id"])
                    except self.BladBramy as e:
                        if e.kod != "brak":         # brama nie pamięta już tej tury: bufor sprawdza niżej
                            raise
                        st = {}
                    zwrocony = znak in str(st.get("pending_steer") or "")
                los = await self.brama.odbierz_dopisek(znak)
            except self.BladBramy as e:
                niedostepna = e.kod == "niedostepna"
                # Stara brama bez obsługi odbioru: tylko jawny zwrot pending_steer rozstrzyga niewykonanie.
                if e.kod not in ("brak", "klucz"):
                    zwrocony = False
                elif jest is False:
                    bledy = PROB_ODBIORU
            else:
                if los == "weszla":
                    jest = True
                else:
                    # Zapis mógł powstać podczas HTTP; odczyt dopiero po wyjęciu z bufora.
                    zwrocony = zwrocony or los == "wycofany"
                    jest = await w_historii()
                    # Hermes zapisuje dopisek przed następnym krokiem. Po rozstrzygniętej turze, bez śladu w historii
                    # i w pamięci bramy, nikt go już nie wykona. Po Stopie i zgubionej turze decyduje właściciel.
                    brak = los == "brak" and jest is False and cel and cel["stan"] in ("gotowe", "blad", "przerwane")
                    if brak and braki + 1 >= PROB_BRAKU:
                        zwrocony = True
        q = self.db.przebieg(pid)
        if not q or q["stan"] != "dopisany":
            self._proby_odbioru.pop(pid, None)
            return
        pewny = jest is False and (zwrocony or (znak and restart))
        if not jest and not pewny:
            bledy = 0 if niedostepna or brak else bledy + 1
            if bledy < PROB_ODBIORU and time.monotonic() - start < CZAS_ODBIORU_S:
                self._proby_odbioru[pid] = (start, bledy, braki + 1 if brak else 0)
                return
        self._proby_odbioru.pop(pid, None)
        if jest:
            self._koniec(q, "wlaczony")
        else:
            self._zwroc_dopisek(q, cel, niepewny=not pewny)

    def _model_przebiegu(self, p: Mapping | None) -> str:
        return str((((p or {}).get("payload") or {}).get("model") or {}).get("model") or "") if isinstance(p, Mapping) else ""

    async def _zapamietaj_baze_metryk(self, pid: str, model: str) -> None:
        """Punkt odniesienia liczników `/metrics` serwera lokalnego na starcie przebiegu (bez blokowania pętli)."""
        if self.metryki_lokalne is None or self.dziennik(pid).wspolne_metryki:
            return
        try:
            m = await self._w_tle(self.metryki_lokalne, model)
        except Exception:
            return
        p_akt = self.db.przebieg(pid)
        if p_akt is None or p_akt["stan"] in STANY_KONCOWE or not isinstance(m, Mapping) or m.get("tokeny") is None:
            return
        dz = self.dziennik(pid)
        teraz = self.zegar()
        baza = (teraz, float(m["tokeny"]), float(m["sekundy"]) if m.get("sekundy") is not None else None)
        if dz.metryki_baza is None:
            dz.metryki_baza = baza
            dz.metryki_ost = baza

    async def _sprawdz_postep_ciszy(self, p: Mapping, teraz: float) -> None:
        """Cisza >= CISZA_POSTEP_S bez zdarzeń: dla modelu lokalnego czyta liczniki generowania z `/metrics`
        (tokeny od startu tury i t/s) i nadaje `przebieg.postep` tylko przy zmianie."""
        if p["stan"] not in ("przyjety", "pracuje") or (p["stan"] == "przyjety" and p.get("powod")):
            return
        dz = self.dziennik(p["id"])
        if any(dz.otwarte.values()) or (dz.postep and dz.postep.get("prefill_total")):
            return
        ost = dz.ostatnie_at or p.get("przyjety_at") or p.get("wyslany_at") or p.get("utworzony_at")
        if not ost or teraz - float(ost) < CISZA_POSTEP_S:
            return
        if dz.tempo_at is not None:
            if teraz - dz.tempo_at < CISZA_POSTEP_S:  # tempo jeszcze płynie (pisanie kodu bez innych zdarzeń)
                return
            # tura ma własne tempo ze strumienia: w ciszy (czytanie promptu, narzędzie) tylko czas, bez `/metrics`
            # serwera, który liczy też inne rozmowy na tym samym modelu
            nowy = {"lokalny": True}
            if dz.postep != nowy:
                dz.postep = nowy
                self._nadaj(p, "przebieg.postep", {"ostatnie_at": float(ost), "postep": dict(nowy)})
            return
        if not czy_lokalny(self._dostawca_przebiegu(p)):
            # model chmury przed pierwszym słowem tury czyta całą rozmowę (po wygaśnięciu pamięci podręcznej
            # dostawcy minuty przy dużej rozmowie): panel mówi, że czyta i ile, zamiast pustej ciszy
            if not dz.kroki and not dz.tekst and dz.mysl is None:
                await self._czyta_rozmowe(p, dz, float(ost))
            return
        if self.metryki_lokalne is None or dz.wspolne_metryki:
            if not dz.tekst and not dz.kroki and dz.postep is None:
                dz.postep = {"lokalny": True, "czyta": True}
                self._nadaj(p, "przebieg.postep", {"postep": dict(dz.postep)})
            return
        if teraz - dz.metryki_sprawdzone_at < METRYKI_ODSTEP_S:
            return
        dz.metryki_sprawdzone_at = teraz
        try:
            m = await self._w_tle(self.metryki_lokalne, self._model_przebiegu(p))
        except Exception:
            return
        p_akt = self.db.przebieg(p["id"])
        if (p_akt is None or p_akt["stan"] in STANY_KONCOWE or any(dz.otwarte.values())
                or dz.wspolne_metryki or dz.tempo_at is not None or (dz.postep and dz.postep.get("prefill_total"))):
            return
        ost_teraz = dz.ostatnie_at or p_akt.get("przyjety_at") or p_akt.get("wyslany_at") or p_akt.get("utworzony_at")
        if not ost_teraz or self.zegar() - float(ost_teraz) < CISZA_POSTEP_S:
            return
        wygenerowane = 0
        tps = 0.0
        if isinstance(m, Mapping) and m.get("tokeny") is not None:
            tok = float(m["tokeny"])
            sec = float(m["sekundy"]) if m.get("sekundy") is not None else None
            if dz.metryki_baza is None or tok < dz.metryki_baza[1]:
                dz.metryki_baza = (teraz, tok, sec)
                dz.metryki_ost = (teraz, tok, sec)
            else:
                wygenerowane = int(round(tok - dz.metryki_baza[1]))
                prev_t, prev_tok, prev_sec = dz.metryki_ost or dz.metryki_baza
                dtok = tok - prev_tok
                dt = teraz - prev_t
                dsec = (sec - prev_sec) if (sec is not None and prev_sec is not None) else 0.0
                if dtok > 0 and dsec > 0.05:
                    tps = round(dtok / dsec, 1)
                elif dtok > 0 and dt > 0.2:
                    tps = round(dtok / dt, 1)
                elif wygenerowane > 0:
                    b_sec = (sec - dz.metryki_baza[2]) if (sec is not None and dz.metryki_baza[2] is not None) else 0.0
                    b_dt = teraz - dz.metryki_baza[0]
                    if b_sec > 0.05:
                        tps = round(wygenerowane / b_sec, 1)
                    elif b_dt > 0.2:
                        tps = round(wygenerowane / b_dt, 1)
                    elif m.get("tempo") and float(m["tempo"]) > 0:
                        tps = round(float(m["tempo"]), 1)
                if dtok > 0:
                    dz.metryki_ost = (teraz, tok, sec)
        nowy: dict[str, Any] = {"lokalny": True, "cisza_s": int(max(0.0, teraz - float(ost_teraz)))}
        if wygenerowane > 0:
            nowy["tokeny"] = wygenerowane
        elif not dz.kroki and not dz.tekst:
            nowy["czyta"] = True
        if tps > 0:
            nowy["tps"] = tps
        if dz.postep is None or (dz.postep.get("tokeny"), dz.postep.get("tps")) != (nowy.get("tokeny"), nowy.get("tps")):
            dz.postep = nowy
            self._nadaj(p_akt, "przebieg.postep", {"ostatnie_at": float(ost_teraz), "postep": dict(nowy)})

    async def _czyta_rozmowe(self, p: Mapping, dz: "Dziennik", ost: float) -> None:
        """`przebieg.postep` {czyta, kontekst} raz na turę: rozmiar rozmowy liczony raz (jak licznik pod rozmową)."""
        if dz.kontekst is None:
            dz.kontekst = 0
            if self.rozmiar_rozmowy is not None:
                try:
                    r = await self._w_tle(self.rozmiar_rozmowy, self._profil_bramy(p), self._rodowod(p),
                                          (p.get("payload") or {}).get("model"))
                    dz.kontekst = int((r or {}).get("kontekst") or 0)
                except Exception:
                    dz.kontekst = 0
            if dz.kroki or dz.tekst or dz.mysl is not None:   # pierwsze słowo przyszło w trakcie liczenia
                return
        nowy: dict[str, Any] = {"czyta": True, **({"kontekst": dz.kontekst} if dz.kontekst else {})}
        if dz.postep != nowy:
            dz.postep = nowy
            self._nadaj(p, "przebieg.postep", {"ostatnie_at": ost, "postep": dict(nowy)})

    def _lokalny_kontekst(self, p: Mapping | None) -> dict:
        """Model i adres serwera do błędu serwera lokalnego: {model, adres} (puste, gdy nieznane)."""
        model = str((((p or {}).get("payload") or {}).get("model") or {}).get("model") or "") if isinstance(p, Mapping) else ""
        adres = ""
        if self.adres_lokalny is not None:
            try:
                adres = str(self.adres_lokalny() or "")
            except Exception:
                adres = ""
        return {"model": model, "adres": adres}

    def _dostawca_przebiegu(self, p: Mapping | None) -> str:
        if not isinstance(p, Mapping):
            return ""
        dost = str(((p.get("payload") or {}).get("model") or {}).get("provider") or "").strip().lower()
        if not dost and self.dostawca_profilu is not None and p.get("agent"):
            try:
                dost = str(self.dostawca_profilu(str(p["agent"])) or "").strip().lower()
            except Exception:
                dost = ""
        return dost

    # =========================================================================================== koniec
    async def _koniec_ze_statusu_async(self, p: Mapping | None, st: Mapping) -> None:
        """Asynchroniczne zakończenie przebiegu: sprawdzenie dostawcy (może robić HTTP / `gh auth token`) idzie w tle,
        żeby nie blokować pętli zdarzeń panelu. Nietypowa odpowiedź bramy też kończy pracę zdaniem dla właściciela."""
        st_dost: Any = _NIEZNANE
        if p is not None and str(st.get("status") or "") == "completed" and self.sprawdz_dostawce is not None:
            p_akt = self.db.przebieg(p["id"]) or p
            if p_akt["stan"] not in STANY_KONCOWE and p_akt.get("zrodlo") != "nadzor" and not _czy_budzenie(p_akt):
                dz = self.dziennik(p_akt["id"])
                wynik = st.get("output")
                tekst = (wynik if isinstance(wynik, str) and wynik and (p_akt.get("odlaczony") or not dz.tekst)
                         else dz.tekst)
                if not str(tekst or "").strip() and not dz.kroki:
                    dost = self._dostawca_przebiegu(p_akt)
                    if dost:
                        try:
                            st_dost = await self._w_tle(self.sprawdz_dostawce, p_akt["agent"], dost)
                        except Exception:
                            st_dost = None
        try:
            self._koniec_ze_statusu(p, st, st_dost=st_dost)
        except sqlite3.Error:
            raise
        except Exception as exc:
            p = self.db.przebieg(p["id"]) if p else None
            if p is None or p["stan"] in STANY_KONCOWE:
                raise
            self.log(f"jarvo-hq: przebieg {p['id']}: nietypowa odpowiedź bramy ({type(exc).__name__})")
            self._koniec(p, "zatrzymane" if p.get("stop_lokalny") else "blad", blad=None if p.get("stop_lokalny") else {
                "kod": "odpowiedz_bramy",
                "komunikat": "Praca się skończyła, ale brama oddała nieczytelny wynik. Sprawdź rozmowę i kliknij Ponów, jeśli czegoś brakuje.",
                "komunikat_en": "The work ended, but the gateway returned an unreadable result. Check the conversation and click Retry if something is missing."})

    @staticmethod
    def _bez_odpowiedzi(kroki: int, powod: str | None) -> dict:
        return {"kod": "bez_odpowiedzi", "kroki": kroki,
                "komunikat": f"Tura skończyła się po {kroki} krokach bez odpowiedzi. Napisz „dalej”, "
                             "a agent dokończy od miejsca, w którym stanął.",
                "komunikat_en": f"The turn ended after {kroki} steps without a reply. Send “continue” "
                                "and the agent picks up where it stopped.",
                "szczegoly": str(powod or ""), "powod_hermesa": powod}

    def _koniec_ze_statusu(self, p: Mapping | None, st: Mapping, *, st_dost: Any = _NIEZNANE) -> None:
        if p is None:
            return
        p = self.db.przebieg(p["id"]) or p
        if p["stan"] in STANY_KONCOWE:
            return
        status = str(st.get("status") or "")
        # błąd i powód bywają obiektem albo listą zamiast zdania
        st = {**st, **{k: _zdanie_bledu(st[k]) for k in ("error", "turn_exit_reason") if st.get(k)}}
        blad = None
        if status == "failed" and str(st.get("error") or "").startswith("unknown_execution"):
            self._blokada(p)
            return
        if status == "completed":
            stan = "gotowe"
        elif status == "failed":
            stan = "blad"
            powod = st.get("turn_exit_reason")
            # właściciel czyta krótkie zdanie po polsku; surowy błąd Hermesa (bez sekretów) idzie do „Szczegóły”
            surowy = self.utajnij(str(st.get("error") or ""))[:300]
            dost_p = self._dostawca_przebiegu(p)
            b_auth = blad_za_duzej_rozmowy(surowy, powod) or odmowa_dostawcy(surowy, powod, dost_p) \
                or blad_uwierzytelnienia(surowy, powod, dost_p, **self._lokalny_kontekst(p))
            # Hermes: „max_iterations_reached(200/200)”; 16.12 17:46 tura Jarva po 200 wywołaniach skończyła się
            # z „unknown” i bez odpowiedzi, a właściciel dostał samo „Praca się nie udała”
            klucz = re.sub(r"\(.*", "", str(powod or ""))
            dz_b = self.dziennik(p["id"])
            kroki = dz_b.liczba_krokow
            if b_auth is not None:
                blad = b_auth
            elif (klucz in ("max_iterations", "max_iterations_reached", "iteration_budget", "iteration_budget_exhausted")
                  and kroki and not dz_b.tekst.strip() and not str(st.get("output") or "").strip()
                  and p.get("zrodlo") == "wlasciciel" and not _czy_budzenie(p)):
                blad = self._bez_odpowiedzi(kroki, powod)
                blad["komunikat"] = f"{przyczyna(klucz)}. Brak odpowiedzi po {kroki} krokach."
                blad["komunikat_en"] = f"Step limit reached. No reply after {kroki} steps."
            elif klucz in PRZYCZYNY:
                blad = {"kod": "model", "komunikat": przyczyna(klucz), "szczegoly": surowy}
            elif klucz in ("", "unknown") and kroki and not surowy and not dz_b.tekst.strip():
                blad = self._bez_odpowiedzi(kroki, powod)
            else:
                blad = {"kod": "model", "komunikat": "Praca się nie udała", "komunikat_en": "The work failed",
                        "szczegoly": " · ".join(x for x in (str(powod or ""), surowy) if x)}
            blad["powod_hermesa"] = powod
        elif status in ("cancelled", "interrupted"):
            stan = "zatrzymane" if p.get("stop_lokalny") else "przerwane"
        else:
            return
        if stan == "przerwane" and p.get("powod") == "przerwana_restartem":
            blad = {"kod": "przerwana_restartem",
                    "komunikat": "Restart Jarva przerwał pracę. Nie powtarzam jej automatycznie.",
                    "komunikat_en": "A Jarvo restart interrupted this work. It was not run again automatically."}
        dz = self.dziennik(p["id"])
        wynik = st.get("output")
        odpowiedz = dz.tekst[dz.od_znaku:].strip()
        if isinstance(wynik, str) and wynik.strip() and (p.get("odlaczony") or not odpowiedz):
            if dz.od_znaku and not p.get("odlaczony") and not wynik.startswith(dz.tekst):
                dz.dopisz("\n\n" + wynik)
            else:
                dz.ustaw_wynik(wynik)
            odpowiedz = wynik.strip()
        # 10.12: tura zakończona `completed` bez żadnej odpowiedzi, kroków ani wpisu w state.db nie może zniknąć po cichu
        # (świeża instalacja bez logowania albo pusty wynik dostawcy): pokazujemy błąd z przyciskiem do Ustawienia › Model.
        if stan == "gotowe" and not odpowiedz and p.get("zrodlo") != "nadzor" and not _czy_budzenie(p):
            jest_w_sesji = False
            if p.get("user_msg_id") and self.czytnik is not None:
                try:
                    jest_w_sesji = bool(self.czytnik.odpowiedz_po(self._profil_bramy(p), self._rodowod(p), int(p["user_msg_id"])))
                except Exception:
                    jest_w_sesji = False
            if not jest_w_sesji and dz.kroki:
                stan = "blad"
                blad = self._bez_odpowiedzi(dz.liczba_krokow, st.get("turn_exit_reason"))
            elif not jest_w_sesji:
                surowy = self.utajnij(str(st.get("error") or ""))[:300]
                powod = st.get("turn_exit_reason")
                dost = self._dostawca_przebiegu(p)
                b_auth = (blad_za_duzej_rozmowy(surowy, powod) or odmowa_dostawcy(surowy, powod, dost)
                          or blad_uwierzytelnienia(surowy, powod, dost, **self._lokalny_kontekst(p)))
                if b_auth is None and dost and self.sprawdz_dostawce is not None:
                    if st_dost is _NIEZNANE:
                        try:
                            st_d = self.sprawdz_dostawce(p["agent"], dost)
                        except Exception:
                            st_d = None
                    else:
                        st_d = st_dost
                    if isinstance(st_d, Mapping) and st_d.get("dziala") is False:
                        b_auth = (blad_serwera_lokalnego(surowy, dost, **self._lokalny_kontekst(p))
                                  if czy_lokalny(dost)
                                  else blad_braku_logowania(dost, str(st_d.get("sposob") or "oauth"), szczegoly=surowy))
                stan = "blad"
                blad = b_auth or {
                    "kod": "pusta_odpowiedz",
                    "komunikat": "Model nie zwrócił żadnej odpowiedzi. Sprawdź połączenie albo wybierz inny model w Ustawienia › Model.",
                    "komunikat_en": "The model returned no reply. Check the connection or pick another model in Settings › Model.",
                    **({"szczegoly": surowy} if surowy else {}),
                }
        # Hermes dokłada `pending_steer` tylko, gdy coś zostało: brak pola przy statusie bramy = nic nie wróciło
        uzycie = st.get("usage")
        wykonawca = _wykonawca(st.get("runtime")) if stan == "gotowe" else None
        if wykonawca:
            # Decyzja panelu dotyczy tylko modelu, do którego wysłał turę. Brama mogła wybrać jeszcze inny.
            pay = p.get("payload") or {}
            if pay.get("zmiana_modelu") and _wykonawca(pay.get("model")) == wykonawca:
                wykonawca["powod"] = pay["zmiana_modelu"]
            uzycie = {**(uzycie if isinstance(uzycie, Mapping) else {}), "wykonawca": wykonawca}
        za_s = None                                   # pierwsza sesja, której model odmówił na chwilę: sekundy do ponowienia
        if stan == "blad" and self.pierwsza is not None and not p.get("stop_lokalny") and not dz.kroki and not dz.tekst.strip():
            za_s = self.pierwsza.za_ile(p, blad, self.db.przebiegi_lancucha(p["lancuch_id"]))
        self._koniec(p, stan, blad=blad, pending=st.get("pending_steer") or "", uzycie=uzycie)
        if p.get("stop_lokalny") or p["stan"] == "zatrzymywanie":
            return  # Spóźniony wynik bramy nie uprawnia do automatycznego ponowienia.
        if stan == "blad" and za_s is not None:
            self.log(f"jarvo-hq: przebieg {p['id']}: pierwsza sesja po odmowie modelu, ponowię sam za {za_s} s")
            self._zadanie(self._ponow_pierwsza(p["id"], za_s))
        if stan == "blad" and (blad or {}).get("kod") == "bez_odpowiedzi" and not p.get("ponowienie_z") \
                and not tura_tla(p):
            self.log(f"jarvo-hq: przebieg {p['id']}: koniec po krokach bez odpowiedzi, proszę agenta o odpowiedź")
            self._zadanie(self.ponow(p["id"]))
        if (stan == "blad" and BLAD_PRZEJSCIOWY in str(st.get("error") or "") and not dz.kroki and not dz.tekst.strip()
                and not p.get("ponowienie_z")):
            # 12.12: pierwsza tura po restarcie bramy padła w 9 s na „deadlock detected by _ModuleLock('openai…')”
            # (dwa wątki naraz importowały bibliotekę OpenAI), zanim agent cokolwiek zrobił: kliknięta zgoda na
            # płatność przepadła po cichu. Taka tura idzie od razu jeszcze raz, raz (ponowienie z tą samą treścią).
            self.log(f"jarvo-hq: przebieg {p['id']}: błąd startu Hermesa ({BLAD_PRZEJSCIOWY}), ponawiam raz")
            self._zadanie(self.ponow(p["id"]))

    def _koniec(self, p: Mapping | None, stan: str, *, blad: dict | None = None, pending: Any = _NIEZNANE,
                uzycie: Any = None) -> None:
        """Stan końcowy: kroki z czasami (`przebieg.koniec` wysyła `_przejdz`), dopisane, aktywność wątku, budzik
        dyspozytora, sprzątanie pamięci przebiegu. `pending` (`pending_steer` bramy) domyślnie nieznane: koniec bez
        statusu bramy (`zgubione`, konflikt, tura z osi czasu) nie mówi, które dopiski agent przeczytał."""
        if p is None:
            return
        pid = p["id"]
        self._wyslij_delte(pid)
        dz = self._dzienniki.get(pid)
        pola: dict[str, Any] = {}
        if dz is not None:
            if dz.mysl is not None:
                self._zamknij_mysl(p, dz)
            for kid in list(dz.pisane_ogon):
                self._domknij_kod(p, dz, kid)
            for q_gen in dz.generowane.values():
                for k in q_gen:
                    k.pop("generuje", None)
            dz.generowane.clear()
            dz.postep = None
            if dz.kroki:
                pola["kroki"] = list(dz.kroki)
        if uzycie:
            pola["uzycie"] = uzycie
        if blad:
            blad = pola["blad"] = bledy_en.dwujezyczny(blad)
        p = self.db.przebieg(pid) or p
        z = p.get("zgoda")
        if z and not z.get("wygasla"):
            pola["zgoda"] = None
        zatrzymywany = p["stan"] == "zatrzymywanie" or p.get("stop_lokalny")
        p = self._przejdz(p, stan, **pola)
        if p["stan"] != stan:
            return
        if blad and blad.get("kod") == "lokalny_pamiec" and self.samonapraw_lokalny is not None:
            try:
                self.samonapraw_lokalny(str(blad.get("szczegoly") or "Compute error"))
            except Exception:
                pass
        if self.po_koncu is not None:
            try:
                self.po_koncu(p, stan, dz.tekst if dz is not None else "")
            except Exception as exc:
                self.log(f"jarvo-hq: przebieg {pid}: po_koncu {type(exc).__name__}")
        if dz is not None:
            dz.koniec_at = self.zegar()
        for t in (self._odpytywane.pop(pid, None),):
            if t is not None and t is not asyncio.current_task():
                t.cancel()
        for slownik in (self._konflikty, self._brak_404, self._pierwszy_blad, self._pierwszy_429, self._stop_proby,
                        self._sonda_stanu):
            slownik.pop(pid, None)
        self._sprawdzona_kolejka.discard(pid)
        self._auto_proby.pop(pid, None)
        self._proby_odbioru.pop(pid, None)
        self._dopisane_po(p, pending)
        if stan == "gotowe" and dz is not None and not zatrzymywany and not (p.get("payload") or {}).get("czat"):
            self._dokoncz_zapowiedz(p, dz.tekst) or self._dokoncz_liste(p, dz.tekst)
        if p.get("zrodlo") != "nadzor" and stan not in ("anulowane", "wlaczony") and self._liczy_aktywnosc(p):
            self._aktywnosc_po(p, stan, dz)
        self._budz()

    def _tura_wlasciciela(self, p: Mapping) -> bool:
        """Tura Hermesa z panelu od właściciela (nie sesja omp), po której nie czeka inna praca tego agenta w wątku."""
        if (p.get("rola") or "rozmowa") != "rozmowa" or p.get("zrodlo") != "wlasciciel" or str(p["agent"]).startswith("s:"):
            return False
        return not any(q["agent"] == p["agent"] and q["id"] != p["id"]
                       for q in self.db.przebiegi_watku(p["watek_id"], aktywne=True))

    def _dokoncz(self, p: Mapping, prosba: str) -> dict:
        """Nowy przebieg z poleceniem dokończenia: ta sama prośba właściciela, bez nowej wiadomości na osi."""
        return self.zlec(watek_id=p["watek_id"], wpis_id=p.get("wpis_id"), agent=p["agent"], prosba=prosba,
                         rola="rozmowa", zrodlo="wlasciciel", autor=p.get("autor"), lancuch_id=p["lancuch_id"],
                         tekst=prosba, ponowienie_z=p["id"], hop=int(p.get("hop") or 0))

    def _dokoncz_zapowiedz(self, p: Mapping, tekst: str) -> bool:
        """Tura zakończona zapowiedzią kroku: polecenie dokończenia, chyba że łańcuch ma już DOKONCZ_MAKS z rzędu."""
        zdanie = zapowiedz_bez_kroku(tekst)
        if not zdanie or not self._tura_wlasciciela(p):
            return False
        glebokosc, q = 0, p
        while q is not None and str((q.get("payload") or {}).get("prosba") or "").startswith(DOKONCZ[:40]):
            glebokosc += 1
            q = self.db.przebieg(q["ponowienie_z"]) if q.get("ponowienie_z") else None
        if glebokosc >= DOKONCZ_MAKS:
            return False
        n = self._dokoncz(p, DOKONCZ.format(zdanie=zdanie))
        self.log(f"jarvo-hq: przebieg {n['id']}: dokończenie zapowiedzi z {p['id']} („{zdanie[:80]}”)")
        return True

    def _dokoncz_liste(self, p: Mapping, tekst: str) -> bool:
        """Lista do wyboru zamówiona przez właściciela (ZAMOWIENIE_LISTY_RE w jego wiadomościach i dopiskach do tego agenta
        z ostatnich LISTA_OKNO_S, od ostatniej odpowiedzi ze stemplem) oddana bez stempla `lista.py wynik`: jedno polecenie
        dokończenia skillem lista-wyboru na łańcuch. Tylko koordynator (Jarvo ma ten skill; w E2E agent testowy)."""
        klucz = (p["watek_id"], p["agent"])
        if stempel_listy(tekst):
            self._lista_stempel[klucz] = self.zegar()
            return False
        if "[[czeka-na-tak]]" in tekst or not lista_w_odpowiedzi(tekst):
            return False
        try:
            if not self.agenci.moze_koordynowac(p["agent"]):
                return False
        except Exception:
            return False
        od = max(self.zegar() - LISTA_OKNO_S, self._lista_stempel.get(klucz, 0.0))
        cytat = ""
        for w in reversed(self.db.wpisy(p["watek_id"], po_at=od, limit=200)):
            adresaci = w.get("adresaci") or []
            if w.get("rodzaj") == "wlasciciel" and (not adresaci or p["agent"] in adresaci):
                cytat = zamowienie_listy(w.get("tekst") or "")
                if cytat:
                    break
        if not cytat or not self._tura_wlasciciela(p):
            return False
        q = p
        while q is not None:
            if str((q.get("payload") or {}).get("prosba") or "").startswith(LISTA_DOKONCZ[:40]):
                return False
            q = self.db.przebieg(q["ponowienie_z"]) if q.get("ponowienie_z") else None
        n = self._dokoncz(p, LISTA_DOKONCZ.format(cytat=cytat[:120]))
        self.log(f"jarvo-hq: przebieg {n['id']}: dokończenie listy z {p['id']} („{cytat[:80]}”)")
        return True

    def _dopisane_po(self, p: Mapping, pending: Any) -> None:
        """Koniec tury `p`: wszystkie jej `dopisany` (także te, których steer jest jeszcze w drodze: podział liczy je
        razem, a rozstrzyga je potem `_po_steerze`) wg `pending_steer`. Rozstrzygnięcie zostaje w dzienniku celu."""
        dz = self.dziennik(p["id"])
        if dz.koniec_at is None:
            dz.koniec_at = self.zegar()
        kandydaci = [q for q in self.db.przebiegi_watku(p["watek_id"], aktywne=True)
                     if q["stan"] == "dopisany" and q.get("dopisany_do") == p["id"]]
        if not kandydaci:
            return
        dz.zwrocone = self._rozdziel(kandydaci, pending)
        for q in kandydaci:
            self._rozlicz_dopisek(q, p)

    def _liczy_aktywnosc(self, p: Mapping) -> bool:
        """Koniec przebiegu podbija aktywność i nieprzeczytane wątku. Turę bez wiadomości z panelu liczy plik sesji
        (`rozmowcy._os_omp`), chyba że weszła do niej wiadomość z panelu (dopisek `wlaczony`): wtedy odpowiedź należy
        w pliku sesji do tury z panelu i tam się nie liczy."""
        if not tura_tla(p):
            return True
        return bool(self.db._przebiegi("watek_id = ? AND agent = ? AND stan = 'wlaczony' AND zakonczony_at >= ?",
                                       (p["watek_id"], p["agent"], float(p.get("przyjety_at") or p["utworzony_at"]))))

    def _aktywnosc_po(self, p: Mapping, stan: str, dz: Dziennik | None) -> None:
        nazwa = self._nazwy().get(p["agent"], p["agent"])
        if stan == "gotowe":
            # znaczniki ([[oddaj]], [[czeka-na-tak]], [[zgoda-platnosc: …]]) nie idą do podglądu na liście rozmów
            # (29.11: „s:gpu: [[oddaj]]…”)
            tekst = re.sub(r"\[\[(?:oddaj|czeka-na-tak|zgoda-platnosc:[^\]\n]*)\]\]", "", dz.tekst if dz else "").strip() or "gotowe"
        elif stan == "blad":
            tekst = "błąd: " + str((p.get("blad") or {}).get("komunikat") or "")
        elif stan == "zatrzymane":
            tekst = "zatrzymane"
        else:
            tekst = "praca przerwana"
        otwarty = p["watek_id"] in self.hub.subskrybowane_watki()
        w = self.db.aktywnosc(p["watek_id"], at=self.zegar(), podglad=f"{nazwa}: {tekst}",
                              nieprzeczytane_plus=0 if otwarty else 1, agent=p["agent"],
                              status="blad" if stan == "blad" else None)
        self._status_watku(p["watek_id"])
        w = self.db.watek(p["watek_id"]) or w
        if w:
            self.hub.nadaj("watek.zmiana", {"watek": watek_krotki(w)})

    # =========================================================================================== odpytywanie
    def _blokada(self, p: Mapping) -> None:
        self._koniec(p, "blad", blad={
            "kod": "rozmowa_zablokowana",
            "komunikat": "Poprzednia praca przerwana restartem blokuje rozmowę. Spróbuj ponownie za chwilę.",
            "komunikat_en": "Earlier work interrupted by a restart is blocking this conversation. Try again shortly.",
        })

    async def _odblokuj_wczesniejsze(self, p: Mapping) -> bool:
        """Stare zakończone przebiegi tej sesji mogą nadal blokować Hermesa. Przed potwierdzeniem zdejmij
        z jego kolejki osierocone wiadomości, żeby nie ruszyły wbrew temu, co widzi właściciel."""
        profil = self._profil_bramy(p)
        sesje = set(self._rodowod(p))
        przerwane = []
        for q in reversed(self.db.przebiegi_watku(p["watek_id"])):
            if (not q.get("run_id") or q["stan"] not in STANY_KONCOWE or q.get("sesja_id") not in sesje
                    or self._profil_bramy(q) != profil
                    or (q["utworzony_at"], q["id"]) >= (p["utworzony_at"], p["id"])):
                continue
            if q["stan"] == "gotowe":
                break
            try:
                st = await self.brama.stan(profil, q["run_id"])
            except self.BladBramy as e:
                if e.kod == "brak":
                    continue
                raise
            if st.get("status") == "queued":
                if (await self.brama.stop(profil, q["run_id"])).get("status") != "cancelled":
                    return False
            elif st.get("status") == "unknown":
                przerwane.append((q["run_id"], st))
        for run_id, st in przerwane:
            await self.brama.potwierdz_przerwana(profil, run_id, st)
        return bool(przerwane)

    async def _po_restarcie(self, p: dict, st: Mapping) -> None:
        """Tylko pętla odpytania potwierdza przerwanie. Po utracie odpowiedzi następny GET rozstrzyga stan.
        Nie ponawiamy POST wiadomości przyjętej do kolejki Hermesa: po odblokowaniu ruszy sama."""
        pid, profil, run_id = p["id"], self._profil_bramy(p), p["run_id"]
        stan = st.get("status")
        if stan == "unknown":
            if p.get("powod") != "przerwana_restartem":
                self._zmien(p, powod="przerwana_restartem", odlaczony=True)
            try:
                await self.brama.potwierdz_przerwana(profil, run_id, st)
            except self.BladBramy as e:
                if e.kod != "konflikt":
                    raise
            st = await self.brama.stan(profil, run_id)
            stan = st.get("status")
            if stan == "unknown":
                # Stara tura już nie pracuje. Nawet przy odmowie jej zamknięcia nie odtwarzaj polecenia;
                # kolejna wiadomość zweryfikuje blokadę jeszcze raz przed wykonaniem.
                st, stan = {"status": "interrupted"}, "interrupted"
        elif stan == "queued" and pid not in self._sprawdzona_kolejka:
            blokada = p.get("powod") == "unknown_execution" or str(st.get("error") or "").startswith("unknown_execution")
            try:
                odblokowana = await self._odblokuj_wczesniejsze(p)
            except self.BladBramy as e:
                if e.kod != "konflikt":
                    raise
                odblokowana = False
            if not odblokowana and blokada and not p.get("stop_lokalny"):
                # Bez potwierdzenia anulowania nie wolno pokazać błędu z przyciskiem Ponów.
                if (await self.brama.stop(profil, run_id)).get("status") == "cancelled":
                    p = self.db.przebieg(pid)
                    if p and p["stan"] not in STANY_KONCOWE:
                        if p.get("stop_lokalny"):
                            self._koniec(p, "zatrzymane")
                        else:
                            self._blokada(p)
                return
            self._sprawdzona_kolejka.add(pid)
            return
        if stan in BRAMA_KONCOWE:
            await self._koniec_ze_statusu_async(p, st)
        else:
            self._ze_statusu(p, st)

    def _odpytuj_start(self, pid: str) -> None:
        if pid in self._odpytywane and not self._odpytywane[pid].done():
            return
        self._odpytywane[pid] = self._zadanie(self._odpytuj(pid))

    async def _odpytuj(self, pid: str) -> None:
        """Status przebiegu co 2 s, gdy strumień zdarzeń zginął (`odlaczony`); nigdy nie otwiera /events ponownie."""
        while self._dziala:
            p = self.db.przebieg(pid)
            if not p or p["stan"] in STANY_KONCOWE or not p.get("run_id"):
                break
            try:
                st = await self.brama.stan(self._profil_bramy(p), p["run_id"])
            except self.BladBramy as e:
                if e.kod == "brak":
                    self._brak_404.setdefault(pid, self.zegar())
                await asyncio.sleep(self.odstep_odpytania)
                continue
            self._brak_404.pop(pid, None)
            p = self.db.przebieg(pid)
            if not p or p["stan"] in STANY_KONCOWE:
                break
            try:
                await self._po_restarcie(p, st)
            except Exception as exc:                # jedna nieczytelna odpowiedź nie kończy pytania o tę pracę
                self.log(f"jarvo-hq: przebieg {pid}: rozliczenie po restarcie: {type(exc).__name__}")
            p = self.db.przebieg(pid)
            if p is None or p["stan"] in STANY_KONCOWE:
                break
            await asyncio.sleep(self.odstep_odpytania)
        self._odpytywane.pop(pid, None)

    def _ze_statusu(self, p: dict, st: Mapping) -> None:
        s = str(st.get("status") or "")
        if s == "waiting_for_approval":
            pelna = "pending_controls" in st            # wcześniejszy Hermes podaje tylko ostatnią prośbę
            lista = [x for x in st["pending_controls"] if x.get("kind") == "approval"] if pelna else [st.get("approval") or {}]
            numery = {numer_prosby(a) for a in lista}
            for z in prosby(p) if pelna and p["stan"] == "czeka_na_zgode" else ():
                if z["request_id"] not in numery:
                    p = self._po_zgodzie(p, z)
            for a in lista:
                if numer_prosby(a):
                    p = self._prosba_o_zgode(p, a, self.dziennik(p["id"]).komentarz)
        elif s == "running":
            for z in prosby(p) if p["stan"] == "czeka_na_zgode" else ():
                p = self._po_zgodzie(p, z)
        elif s == "stopping" and p["stan"] not in ("zatrzymywanie",):
            self._przejdz(p, "zatrzymywanie")

    # =========================================================================================== kontrola i strażnik
    async def _kontrola(self) -> None:
        """Co 1 s: nasz wiersz w state.db (→ `pracuje`), `czeka_na_ture`, wygaśnięcie zgody, konflikt klucza."""
        while self._dziala:
            try:
                await self.kontrola()
            except asyncio.CancelledError:
                raise
            except Exception as exc:  # pragma: no cover
                self.log(f"jarvo-hq: kontrola przebiegów: {type(exc).__name__}")
            await asyncio.sleep(1.0)

    async def kontrola(self) -> None:
        teraz = self.zegar()
        self._ponow_stopy(teraz)
        for p in self.db.przebiegi_aktywne():
            pid = p["id"]
            p = self.db.przebieg(pid)               # lista sprzed sond tej pętli: każdy wiersz czytany na nowo
            if p is None or p["stan"] in STANY_KONCOWE or p["stan"] == "kolejka" or p.get("zaplecze") == "omp":
                continue
            if p["stan"] == "dopisany":             # cel skończył się: rozstrzygnięcie z jego końca albo z osi czasu
                if pid not in self._w_locie:
                    cel = self.db.przebieg(p.get("dopisany_do") or "")
                    if cel is None or cel["stan"] in STANY_KONCOWE:
                        self._rozlicz_dopisek(p, cel)
                continue
            if p["stan"] == "zatrzymywanie" and p.get("stop_lokalny") and pid in self._stop_proby:
                continue                            # stop ponawia `_ponow_stopy` (w tle)
            if p["stan"] == "czeka_na_zgode":
                for z in prosby(p):
                    if teraz >= float(z["wygasa_at"]):
                        p = self._wygas(p, z)
                continue
            if p.get("user_msg_id") and p["stan"] in ("przyjety", "czeka_na_ture"):
                self._przejdz(p, "pracuje")
                continue
            if not p.get("user_msg_id") and p.get("payload_sha") and p.get("wyslany_at"):
                rodowod = self._rodowod(p)
                profil = self._profil_bramy(p)
                mid = await self._w_tle(self.czytnik.nasz_wiersz, profil, rodowod, p["payload_sha"],
                                        float(p["wyslany_at"]) - OKNO_SHA)
                p = self.db.przebieg(pid)
                if p is None or p["stan"] in STANY_KONCOWE:
                    continue
                if mid:
                    p = self.db.zmien_przebieg(pid, user_msg_id=mid)
                    if pid in self._konflikty:          # tura bez run_id: tylko z osi czasu
                        self._konflikty.pop(pid)
                        # Stop w czasie czekania na wiersz: tura trwa, ale stopu nie da się wysłać (bez run_id);
                        # `zatrzymywanie` do końca tury, który przyjdzie z osi czasu
                        self._przejdz(p, "zatrzymywanie" if p.get("stop_lokalny") else "pracuje", odlaczony=True)
                    elif p["stan"] in ("przyjety", "czeka_na_ture"):
                        self._przejdz(p, "pracuje")
                    continue
                if pid in self._konflikty and teraz - self._konflikty[pid] > KONFLIKT_S:
                    self._konflikty.pop(pid)
                    self._koniec(p, "blad", blad={"kod": "konflikt", "komunikat": "Wewnętrzny błąd aplikacji przy wysyłce."})
                    continue
                dz = self._dzienniki.get(pid)
                if (p["stan"] in ("przyjety", "czeka_na_ture") and p.get("przyjety_at")
                        and teraz - float(p["przyjety_at"]) >= CZEKA_NA_TURE_S
                        and (dz is None or dz.ostatnie_at is None)):
                    if p.get("run_id") and teraz - self._sonda_stanu.get(pid, 0.0) >= CZEKA_NA_TURE_S:
                        self._sonda_stanu[pid] = teraz
                        try:
                            st = await self.brama.stan(profil, p["run_id"])
                        except self.BladBramy:
                            st = None
                        if isinstance(st, Mapping) and st.get("status") in ("unknown", "queued"):
                            self._odpytuj_start(pid)
                        if isinstance(st, Mapping) and str(st.get("status") or "") in BRAMA_KONCOWE:
                            await self._koniec_ze_statusu_async(self.db.przebieg(pid) or p, st)
                            continue
                    if p["stan"] == "przyjety":
                        d = await self._w_tle(self.czytnik.dzierzawa, profil, rodowod, teraz)
                        # historia większa niż okno modelu: Hermes najpierw ją streszcza (minuty bez zdarzeń), więc
                        # panel mówi to zamiast „Kończy poprzednie zadanie”
                        duza = None
                        if d and self.rozmiar_rozmowy is not None:
                            try:
                                duza = await self._w_tle(self.rozmiar_rozmowy, profil, rodowod,
                                                         (p.get("payload") or {}).get("model"))
                            except Exception:
                                duza = None
                        p = self.db.przebieg(pid)
                        if d and p and p["stan"] == "przyjety":
                            if duza and (duza.get("streszcza") or (
                                    duza.get("okno") and duza.get("kontekst", 0) >= PROG_STRESZCZANIA * duza["okno"])):
                                self._przejdz(p, "czeka_na_ture", powod="streszczanie")
                            elif float(d.get("od") or 0) < float(p.get("wyslany_at") or 0):
                                self._przejdz(p, "czeka_na_ture")   # późniejsza dzierżawa to już ta tura
            elif p["stan"] in ("pracuje", "zatrzymywanie") and not p.get("run_id") and p.get("user_msg_id"):
                # tura „tylko z osi czasu” (po konflikcie klucza, też po Stopie, którego brama nie dostanie): koniec,
                # gdy dzierżawa wolna i jest odpowiedź; tura bez odpowiedzi kończy strażnik (`zgubione`)
                rodowod = self._rodowod(p)
                profil = self._profil_bramy(p)
                d = await self._w_tle(self.czytnik.dzierzawa, profil, rodowod, teraz)
                if not d and await self._w_tle(self.czytnik.odpowiedz_po, profil, rodowod, int(p["user_msg_id"])):
                    self._koniec(self.db.przebieg(pid), "gotowe")
            dz = self._dzienniki.get(pid)
            if dz is not None:
                self._zapisz_goraca(pid)
            p_akt = self.db.przebieg(pid)
            if p_akt is not None and p_akt["stan"] in ("przyjety", "pracuje"):
                await self._sprawdz_postep_ciszy(p_akt, teraz)

    async def _straznik(self) -> None:
        while self._dziala:
            await asyncio.sleep(10.0)
            try:
                await self.straznik()
            except asyncio.CancelledError:
                raise
            except Exception as exc:  # pragma: no cover
                self.log(f"jarvo-hq: strażnik: {type(exc).__name__}")

    async def _pilnuj(self, p: Mapping, teraz: float) -> None:
        pid = p["id"]
        # `czeka_na_ture` też: brama mogła zgubić przebieg (restart, aktualizacja), a tura nie przyjdzie nigdy
        if p["stan"] in ("kolejka", "dopisany", "czeka_na_zgode"):
            return
        # tura tylko z osi czasu (bez run_id, nasz wiersz jest): bramy nie da się zapytać, liczą dzierżawa i wiersze
        z_osi = not p.get("run_id") and bool(p.get("user_msg_id")) and p["stan"] in ("pracuje", "zatrzymywanie")
        if not p.get("run_id") and not z_osi:
            return
        start = float(p.get("wyslany_at") or p["utworzony_at"])
        if teraz - start > DLUGO_S and pid not in self._dlugo:
            self._dlugo.add(pid)
            self._nadaj_stan(p)
        dz = self._dzienniki.get(pid)
        ostatnie = (dz.ostatnie_at if dz and dz.ostatnie_at else None) or p.get("ostatnie_zdarzenie_at") \
            or p.get("przyjety_at") or start
        if teraz - float(ostatnie) <= CISZA_S:
            return
        brak, st = False, {}
        profil = self._profil_bramy(p)
        try:
            if not z_osi:
                st = await self.brama.stan(profil, p["run_id"])
        except self.BladBramy as e:
            if e.kod == "brak":
                brak = True
                self._brak_404.setdefault(pid, teraz)
            elif e.kod in ("niedostepna", "limit", "klucz"):
                return                              # brama jeszcze powie, co z tą pracą
            else:                                   # brama odpowiada, ale o tej pracy tylko błędem (np. 500)
                st = {"status": f"HTTP {e.status}"}
        s = str(st.get("status") or "")
        if s in ("unknown", "queued"):
            self._odpytuj_start(pid)
            return
        if s in BRAMA_KONCOWE:
            await self._koniec_ze_statusu_async(self.db.przebieg(pid), st)
            return
        if s in ("running", "stopping", "waiting_for_approval"):
            return
        rodowod = self._rodowod(p)
        if await self._w_tle(self.czytnik.dzierzawa, profil, rodowod, teraz):
            return
        stan_s = await self._w_tle(self.czytnik.stan_sesji, profil, rodowod)
        byl = self._wiersze.get(pid)
        if byl is None or byl[0] != stan_s["max_id"]:
            self._wiersze[pid] = (stan_s["max_id"], teraz)
            return
        prog = ZGUBIONY_404_S if brak else ZGUBIONY_S
        if teraz - byl[1] >= prog:
            self.log(f"jarvo-hq: przebieg {pid}: zgubiony (brama: {'bez run_id' if z_osi else s or '404'})")
            self._koniec(self.db.przebieg(pid), "zgubione")

    async def straznik(self) -> None:
        """Co 10 s: cisza > 90 s → status bramy; `zgubione` tylko gdy brama nie prowadzi przebiegu, nikt nie trzyma
        dzierżawy i od 10 min (po 404: od 60 s) nie przybył żaden wiersz; tura bez `run_id` (tylko z osi czasu) tak
        samo, bez pytania bramy. Nigdy automatyczny stop."""
        teraz = self.zegar()
        for p in self.db.przebiegi_aktywne():
            try:
                await self._pilnuj(p, teraz)
            except Exception as exc:                # jeden przebieg nie zatrzymuje straży nad pozostałymi
                self.log(f"jarvo-hq: przebieg {p['id']}: strażnik {type(exc).__name__}")
        for pid, dz in list(self._dzienniki.items()):
            if dz.koniec_at is None and self.db.przebieg(pid) is None:
                dz.koniec_at = teraz - DZIENNIK_PO_KONCU_S - 1     # wątek usunięty na stałe w trakcie pracy
                for slownik in (self._konflikty, self._brak_404, self._pierwszy_blad, self._pierwszy_429):
                    slownik.pop(pid, None)
            if dz.koniec_at is not None and teraz - dz.koniec_at > DZIENNIK_PO_KONCU_S:
                self._dzienniki.pop(pid, None)
                self._wiersze.pop(pid, None)
                self._dlugo.discard(pid)
        for rid, at in list(self._wygasle.items()):
            if teraz - at > WYGASLE_PAMIEC_S:
                self._wygasle.pop(rid, None)
                self._decyzje.pop(rid, None)

    # =========================================================================================== ponów
    async def ponow(self, pid: str, *, pierwsza_prosba: str | None = None) -> dict:
        """Nowy przebieg po `blad`/`przerwane`/`zgubione`/`zatrzymane`: krótka kontynuacja, gdy nasz wiersz jest
        w state.db (treść właściciela nie powtarza się), inaczej cała prośba z nowym blokiem kontekstu."""
        p = self._wez(pid)
        if p["stan"] not in ("blad", "przerwane", "zgubione", "zatrzymane"):
            raise Blad(409, "nieaktywny", "Ponowić można pracę, która się nie udała albo została przerwana.",
                       "Only a failed or interrupted run can be retried.")
        if tura_tla(p):                             # tura bez wiadomości z panelu: nie ma czego wysłać jeszcze raz
            raise Blad(409, "nieaktywny", "Ta praca nie zaczęła się wiadomością z panelu, nie ma czego ponowić.",
                       "This work did not start with a message from the app, there is nothing to retry.")
        juz = self._ponowienie(p)
        if juz is not None:                         # drugi klik, druga karta, ponowione żądanie: to samo ponowienie
            return juz
        payload = p.get("payload") or {}
        if not payload:
            raise Blad(409, "brak_tresci", "Treść tej wiadomości już nie jest przechowywana.",
                       "This message's content is no longer stored.")
        jest = p.get("user_msg_id")
        if not jest and p.get("payload_sha") and p.get("wyslany_at"):
            jest = await self._w_tle(self.czytnik.nasz_wiersz, self._profil_bramy(p), self._rodowod(p),
                                     p["payload_sha"], float(p["wyslany_at"]) - OKNO_SHA)
            juz = self._ponowienie(p)               # równoległe Ponów w czasie sondy
            if juz is not None:
                return juz
        # pierwsza sesja, która nie ruszyła, dostaje swoją prośbę od nowa: „odpowiedz na ostatnią wiadomość” nie ma do
        # czego się odnieść, a skill rozpoznaje sesję po tej prośbie
        od_nowa = self.pierwsza is not None and not p.get("kroki") and self.pierwsza.to_ona(p)
        # po krokach bez odpowiedzi historia tury jest w sesji agenta: zawsze krótka prośba, nigdy cała treść od nowa
        if not od_nowa and (jest or (p.get("blad") or {}).get("kod") == "bez_odpowiedzi"):
            powod = {"przerwane": "praca przerwana", "zgubione": "połączenie z pracą zerwane",
                     "zatrzymane": "zatrzymana"}.get(p["stan"]) or przyczyna((p.get("blad") or {}).get("powod_hermesa")).lower()
            b = p.get("blad") or {}
            tekst = (KONTYNUACJA_BEZ_ODPOWIEDZI.format(kroki=b.get("kroki") or "wielu")
                     if b.get("kod") == "bez_odpowiedzi" else KONTYNUACJA.format(powod=powod))
            q = self.zlec(watek_id=p["watek_id"], wpis_id=p.get("wpis_id"), agent=p["agent"], prosba=tekst,
                          rola=p.get("rola") or "rozmowa", zrodlo=p.get("zrodlo") or "wlasciciel", autor=p.get("autor"),
                          lancuch_id=p["lancuch_id"], tekst=tekst, ponowienie_z=pid, hop=int(p.get("hop") or 0),
                          czat=bool(payload.get("czat")))
        else:
            prosba = payload.get("prosba") or ""
            if od_nowa:
                prosba = _pierwsza().kolejna_prosba(prosba, pierwsza_prosba)
            q = self.zlec(watek_id=p["watek_id"], wpis_id=p.get("wpis_id"), agent=p["agent"], prosba=prosba,
                          obrazy=payload.get("obrazy") or [],
                          rola=p.get("rola") or "rozmowa", zrodlo=p.get("zrodlo") or "wlasciciel", autor=p.get("autor"),
                          lancuch_id=p["lancuch_id"], ponowienie_z=pid, hop=int(p.get("hop") or 0),
                          czat=bool(payload.get("czat")))
        self.log(f"jarvo-hq: przebieg {q['id']}: ponowienie {pid} ({'kontynuacja' if jest and not od_nowa else 'cała treść'})")
        return q

    async def _wroc_do_pierwszej(self) -> None:
        """Panel wstał w trakcie czekania na samo ponowienie pierwszej sesji: obietnica z komunikatu zostaje."""
        wpis = self.pierwsza.wpis()
        p = _pierwsza().ostatni(self.db.przebiegi_lancucha(wpis), wpis) if wpis else None
        if p and (termin := _pierwsza().termin_ponowienia(p)) is not None:
            await self._ponow_pierwsza(p["id"], max(0.0, termin - self.zegar()))

    async def _ponow_pierwsza(self, pid: str, za_s: float) -> None:
        """Samo ponowienie pierwszej sesji po `za_s`, chyba że właściciel sam kliknął Ponów, napisał coś w wątku albo
        go usunął."""
        await asyncio.sleep(za_s)
        p = self.db.przebieg(pid)
        w = self.db.watek(p["watek_id"]) if p else None
        if w and not w.get("usuniety_at") and pid in {q["id"] for q in self.db.przebiegi_do_ponowienia(p["watek_id"])}:
            await self.ponow(pid)

    def _ponowienie(self, p: Mapping) -> dict | None:
        """Ponowienie `p`, które trwa albo się udało (drugi klik dostaje je, bez drugiej wysyłki). Anulowane albo
        nieudane się nie liczy: następne Ponów tworzy nowe."""
        return next((q for q in reversed(self.db.przebiegi_watku(p["watek_id"])) if q.get("ponowienie_z") == p["id"]
                     and (q["stan"] in STANY_AKTYWNE or q["stan"] in ("gotowe", "wlaczony"))), None)

    # =========================================================================================== zewnętrzne
    def zmiana_stanu(self, agent: str | None = None) -> None:
        """Obserwator: state.db profilu się zmienił (dzierżawa mogła się zwolnić, nasz wiersz mógł się pojawić)."""
        self._budz()

    def aktywne_liczba(self) -> int:
        return sum(1 for p in self.db.przebiegi_aktywne() if p["stan"] in STANY_W_LIMICIE)

    def zdrowie(self) -> dict:
        return {"limit": self.limit, "sluchacze": len(self._sluchacze), "odpytywane": len(self._odpytywane),
                "dzienniki": len(self._dzienniki)}
