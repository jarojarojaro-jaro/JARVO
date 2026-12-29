"""Raporty rutyn (docs/HQ.md „Aktualizacje”): archiwum raportów rutyn floty dla kanału „Aktualizacje” pod rozmówcami.
W kodzie „raporty”, bo „aktualizacja” to już aktualizacja Jarva (odznaka ⬆, GET /update).

- **Źródło**: zapis każdego przebiegu crona Hermesa `<dane>/profiles/<profil>/cron/output/<zadanie>/<data>.md`.
  Hermes trzyma najwyżej 50 zapisów na zadanie (`cron.output_retention`), więc silnik (`runda`, co 30 s) przepisuje
  nowe raporty do własnego archiwum `<jarvo>/state/raporty.db`; każdy plik czyta raz (tabela `widziane`).
- **Raport** = to, co rutyna wysłała: odpowiedź modelu po ostatnim `## Response`, wyjście skryptu `no_agent` po `---`
  albo błąd (`**Status:** script failed`, `## Error`: `blad: true`). Cisza nie jest raportem: `[SILENT]` (cała
  odpowiedź albo pierwsza/ostatnia linia, też SILENT, NO_REPLY, NO REPLY, jak Hermes `is_autonomous_silence_response`),
  `**Status:** silent…`, `no_change`, `wakeAgent=false`. Rodzaj raportu = id zadania (`jarvo-daily-brief`), nazwa
  z nagłówka `# Cron Job: <nazwa>`. Czas = chwila zapisu pliku. Treść przez `utajnij`, najwyżej 20 000 znaków.
- **Poranny brief** (`GET /raporty/brief?od=…&przed=…`): oryginalne raporty dnia i otwarte sprawy z wcześniejszych dni.
  `POST /raporty/brief` zapisuje kolejny krok właściciela, a odpowiedź przekazuje do wątku agenta raportu. Pętla
  silnika zbiera wynik. `POST /raporty/brief/miejsce` pamięta, na którym agencie przerwano przegląd danego dnia.
- **Historia** (domyślny widok) i **Przegląd** (tylko gdy są nowe, nieprzejrzane karty): raporty dnia pogrupowane po
  agencie (profil); nazwy kart i rutyn to nazwa agenta wersalikami (`HACKER`, `STEVEJOBS`, `WORKOUT`, `BIGSHORT`…),
  u Jarva `PORANNY BRIEF` dla porannego briefu i `JARVO` dla pozostałych rutyn. Rutyny wewnętrzne (`WEWNETRZNE`: patrol,
  świeżość wiedzy, nowe wersje) w Przeglądzie idą do „Stan systemu”, kartą są tylko z problemem albo pytaniem.
  Kolejność: karta z porannym briefem, karty z decyzjami, z problemem, reszta (`karty_dnia`). Właściciel oznacza raporty
  karty jako `gotowe` albo `pominiete` (kolumna `przeglad`), więc telefon i komputer widzą tę samą kolejkę.
- **Licznik** (`nieprzeczytane`) = karty dzisiejszego dnia (czas lokalny serwera) z raportem bez oznaczenia. Znacznik
  `przeczytane_do` (czas najnowszego raportu obejrzanego w Historii) zostaje dla flagi `nowy` (raport nowszy od
  znacznika i nieprzejrzany). Nowe raporty idą zdarzeniem `raporty.nowe` strumienia, zmiana licznika `raporty.licznik`
  (po oznaczeniu z `przeglad: true`: otwarte widoki wczytują kolejkę na nowo), we wszystkich kartach.
- **Streszczenie** (`streszczenie`, przy zapisie i leniwie dla starych wierszy): `sedno` (1 zdanie), `punkty` (≤ 3), `stan`
  (decyzja, problem, ok, info), `decyzje`, `pytania`; z bloku `SEDNO:` / `• etykieta: wartość` na początku raportu
  (konwencja rutyn), bez niego z heurystyki na treści.
- **Trasy** (router wtyczki, GET tylko z karty panelu: `Sec-Fetch-Site` same-origin/none; POST z ochroną zapisu
  routera `ochrona.Trasa`):
  `GET /raporty?rodzaj=<zadanie>&od=<ts>&przed=<ts>&limit=<1..100>` → {raporty (od najnowszego, `nowy` = nieprzeczytany,
  pola streszczenia, `szczegoly` = treść za blokiem SEDNO, gdy raport go ma),
  rodzaje [{rodzaj, nazwa, liczba, ostatni}], nieprzeczytane, przeczytane_do, dalej (ts następnej strony albo null);
  z `od` (okno dnia) też poprzedni / nastepny: czas najbliższego raportu przed i po oknie, w obrębie rodzaju};
  `GET /raporty/kalendarz?od=<ts>&do=<ts>` (okno ≤ 62 dni) → {wpisy [{ts, rodzaj, nowy, blad}] bez treści, rodzaje,
  najnowszy}; `POST /raporty/przeczytane` {do: ts} → {nieprzeczytane, przeczytane_do} (znacznik tylko rośnie);
  `GET /raporty/przeglad?od=<ts>&przed=<ts>` (okno ≤ 2 dni) → {karty, system, razem, zostalo};
  `POST /raporty/przeglad` {ids: [id raportu ≤ 100], stan: gotowe|pominiete|null} → {nieprzeczytane, oznaczone}
  (null = „Cofnij”: raporty wracają do kolejki).
Rozmowa o raporcie zostaje w rozmowie z agentem: rutyna z `attach_to_session` wpisuje go też do sesji tematu agenta
(lustro Hermesa), a gdy temat nie ma jeszcze sesji bramy, silnik wpisuje go do wątku rozmówcy (`rozmowcy.raporty`).
Testy: tests/test_raporty.py.
"""

import asyncio
import json
import math
import re
import sqlite3
import threading
import time
import uuid
from pathlib import Path
from typing import Callable

RUNDA_S = 30.0
TEKST_MAKS = 20_000
LIMIT = 40
LIMIT_MAKS = 100
KALENDARZ_OKNO_S = 62 * 86400          # kalendarz pyta o miesiąc widoku (z zapasem na strefy i zmianę czasu)
KALENDARZ_MAKS = 5000
ODCZYT_ZRODLA = ("same-origin", "none")
PRZEGLAD_OKNO_S = 2 * 86400            # dzień przeglądu z zapasem na zmianę czasu
PRZEGLAD_STANY = ("gotowe", "pominiete", None)          # None: „Cofnij” zdejmuje oznaczenie
PRZEGLAD_IDS_MAKS = 100
# rutyny kontrolne systemu bez pytań do właściciela (profiles/jarvo/cron/jobs.yaml): w Przeglądzie dnia idą do
# zwiniętego „Stan systemu”, kartą są tylko z problemem albo pytaniem
WEWNETRZNE = frozenset({"jarvo-patrol", "jarvo-knowledge-freshness", "jarvo-new-versions"})
RODZAJ_GLOWNY = "jarvo-daily-brief"
CISZA = {"[silent]", "silent", "no_reply", "no reply"}
ZADANIE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9_.-]{0,127}$")
NAGLOWEK = re.compile(r"^# Cron Job: (.+)$", re.M)
STATUS = re.compile(r"^\*\*Status:\*\* (.*)$", re.M)

SCHEMAT = """
CREATE TABLE IF NOT EXISTS raporty (
  id TEXT PRIMARY KEY, profil TEXT NOT NULL, rodzaj TEXT NOT NULL, nazwa TEXT NOT NULL, ts REAL NOT NULL,
  tekst TEXT NOT NULL, blad INTEGER NOT NULL DEFAULT 0);
CREATE INDEX IF NOT EXISTS raporty_ts ON raporty (ts DESC);
CREATE TABLE IF NOT EXISTS widziane (id TEXT PRIMARY KEY);
CREATE TABLE IF NOT EXISTS do_rozmow (id TEXT PRIMARY KEY);
CREATE TABLE IF NOT EXISTS stan (klucz TEXT PRIMARY KEY, wartosc TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS brief_sprawy (
  id INTEGER PRIMARY KEY, raport TEXT NOT NULL, pozycja INTEGER NOT NULL, pytanie TEXT NOT NULL, od REAL NOT NULL,
  zamknieta REAL, UNIQUE (raport, pozycja));
CREATE TABLE IF NOT EXISTS brief_numery (
  numer TEXT PRIMARY KEY, sprawa INTEGER NOT NULL, ts REAL NOT NULL, raport TEXT NOT NULL, pytanie TEXT NOT NULL);
CREATE INDEX IF NOT EXISTS brief_wersje ON brief_numery (sprawa, ts);
CREATE INDEX IF NOT EXISTS brief_otwarte ON brief_sprawy (zamknieta, od);
CREATE TABLE IF NOT EXISTS brief_kroki (
  sprawa INTEGER NOT NULL, nr INTEGER NOT NULL, ts REAL NOT NULL, akcja TEXT NOT NULL, tekst TEXT NOT NULL,
  klucz TEXT UNIQUE, watek TEXT, cytat TEXT, przebieg TEXT, przekazano REAL, koniec REAL, stan TEXT, wynik TEXT,
  PRIMARY KEY (sprawa, nr));
CREATE INDEX IF NOT EXISTS brief_w_toku ON brief_kroki (klucz) WHERE koniec IS NULL AND klucz IS NOT NULL;
"""


def nazwa_raportu(profil: str, rodzaj: str) -> str:
    """Krótka nazwa do Aktualizacji: nazwa agenta wersalikami (HACKER, STEVEJOBS, WORKOUT…), u Jarva „PORANNY BRIEF”
    dla porannego briefu i „JARVO” dla pozostałych rutyn."""
    if rodzaj == RODZAJ_GLOWNY:
        return "PORANNY BRIEF"
    p = str(profil or "").strip()
    if p.startswith("jarvo-"):
        p = p[6:]
    return (p or str(rodzaj or "JARVO")).upper()


def grupa_raportu(profil: str, rodzaj: str) -> str:
    """Klucz grupy filtra i kalendarza: poranny brief osobno, reszta po profilu agenta (bez dubli tej samej nazwy)."""
    return RODZAJ_GLOWNY if rodzaj == RODZAJ_GLOWNY else (str(profil or "").strip() or str(rodzaj or ""))


def cisza(tekst: str) -> bool:
    """Odpowiedź, której Hermes nie dostarcza: sam znacznik ciszy albo znacznik w pierwszej lub ostatniej linii."""
    linie = [x.strip().strip("`").strip().rstrip(".!").lower() for x in str(tekst or "").strip().splitlines() if x.strip()]
    return not linie or linie[0] in CISZA or linie[-1] in CISZA


def raport(tresc: str) -> dict | None:
    """Raport z zapisu przebiegu crona: {nazwa, tekst, blad} albo None (cisza, przebieg bez wysyłki)."""
    tresc = str(tresc or "")
    m = NAGLOWEK.search(tresc)
    nazwa = m.group(1).strip()[:200] if m else ""
    if "\n## Response\n" in tresc or tresc.startswith("## Response\n"):
        tekst = tresc.rpartition("## Response\n")[2].strip()
        return None if cisza(tekst) else {"nazwa": nazwa, "tekst": tekst, "blad": False}
    st = STATUS.search(tresc)
    if st:
        if st.group(1).startswith("script failed"):
            return {"nazwa": nazwa, "tekst": tresc[st.end():].strip() or st.group(1), "blad": True}
        return None                                    # silent, no_change, BLOCKED: nic nie poszło do właściciela
    if "**Mode:** no_agent" in tresc and "\n---\n" in tresc:
        tekst = tresc.split("\n---\n", 1)[1].strip()
        return None if cisza(tekst) else {"nazwa": nazwa, "tekst": tekst, "blad": False}
    if "\n## Error\n" in tresc:
        tekst = tresc.rpartition("## Error\n")[2].strip().strip("`").strip()
        return {"nazwa": nazwa, "tekst": tekst, "blad": True}
    return None


# ------------------------------------------------------------------------------------------- streszczenie
# Streszczenie raportu dla widoku: `sedno` (jedno zdanie), `punkty` (najwyżej 3 {etykieta, wartosc}), `stan` (decyzja:
# raport czeka na odpowiedź właściciela, problem: błąd albo awaria, ok, info), `decyzje` (ile pytań czeka) i `pytania`
# (ich treść). Źródło: blok konwencji rutyn na początku raportu (linia „SEDNO: …” i do trzech linii „• etykieta:
# wartość”, shared/protocol/kontrakt-zlecenia.md p. 18; `od` = pierwsza linia szczegółów za blokiem), a bez bloku
# heurystyka na treści. Liczone przy zapisie do archiwum i leniwie dla starszych wierszy (kolumna `streszczenie`, JSON
# z wersją: zmiana WERSJA_STRESZCZENIA liczy stare wiersze od nowa przy następnym odczycie).
WERSJA_STRESZCZENIA = 3
PUNKTY_MAKS = 3
SEDNO_MAKS = 160
WARTOSC_MAKS = 48
BLOK_SEDNO = re.compile(r"^(?:SEDNO|SUMMARY)\s*:\s*(.+)$", re.I)
BLOK_PUNKT = re.compile(r"^[•-]\s*([^:]{1,60}?)\s*:\s*(.+)$")
LISTA = re.compile(r"^\s*(?:[-*•]|\d+[.)])\s+(.*)$")
LINK = re.compile(r"\[([^\]]+)\]\((?:[^()\s]|\([^()\s]*\))+\)")
URL = re.compile(r"<?https?://[^\s>)]+>?")
IDENTYFIKATOR = re.compile(r"`[0-9a-f]{6,}`|\b(?:[BT]-\d{4}-(?:\d{2}-\d{2}|W\d{2})(?:/\d+)?|t_[0-9a-f]{6,})\b")
EMOJI = re.compile("[\u2300-\u23ff\u2460-\u27bf\u2900-\u2bff\U0001F000-\U0001FAFF\ufe0f\u200d\u20e3]")
ETYKIETA = re.compile(r"^(?P<e>[^\W\d_][^:()]{0,40}?)\s*(?:\((?P<n>[^()]*)\)[^:()]{0,24})?:(?:\s+(?P<w>.*))?$")
JEDNOSTKA_CZASU = re.compile(r"^\d+\s*(?:h|godz|min|dni|dzie|tydz)", re.I)
DECYZJE = re.compile(r"^(?:czeka na ciebie\b.*|potrzebuj\w* \d+ decyzj\w*|decyzj[ae](?:\s+dla\s+.+)?|do decyzji|pytani[ae](?:\s+do\s+.+)?"
                     r"|waiting for you|(?:decisions?|questions?)(?: needed| for .+)?|your decision)$", re.I)
TYTUL = re.compile(r"^(?:raport|brief|przegląd|podsumowanie|tydzień floty|dzień dobry|cześć|hej)\b", re.I)
SUKCES = re.compile(r"✅|\b(?:gotowe|zrobione|domknięt\w*|zamknięt\w*|bez (?:zmian|problemów|błędów)|wszystko działa)", re.I)
PROBLEM = re.compile(r"^(?:awaria|błąd|problem|nie działa|error|failure|outage|failed)\b", re.I)
PILNE = re.compile(r"\b(?:piln[eyia]|dziś|dzisiaj|natychmiast|urgent|today|asap|immediately)\b", re.I)
NIEDOKONCZONE = re.compile(
    r"\b(?:nie (?:udało|mogę|zdołał\w*|skończył\w*|wykonał\w*|wysłał\w*|zrobił\w*)|przerwan\w*|czekam na|"
    r"potrzebuję|w toku|przerwał\w*|interrupted|cancelled|canceled|failed|unable to|could not|couldn['’]t|can['’]t|cannot|"
    r"not (?:done|completed|finished|sent)|waiting for|in progress|i need)\b", re.I)
NUMER_BRIEFU = re.compile(r"\b(B-\d{4}-\d{2}-\d{2})(?!/)\b")
NUMER_PYTANIA = re.compile(r"^\s*(\d{1,4})[.)]\s+(.+)$", re.M)
ODNOSNIK = re.compile(r"\s*\((?:z|from) ([BT]-\d{4}-(?:\d{2}-\d{2}|W\d{2})/\d+)\)")
ZDANIA = re.compile(r"(?<=[.!?])\s+(?=[A-ZĄĆĘŁŃÓŚŹŻ0-9„\"])")


def _bez_md(s: str) -> str:
    return re.sub(r"\*\*|__", "", s).strip()


def _czysc(s: str) -> str:
    """Linia bez markdownu, linków, emoji i identyfikatorów (numer briefu, id zadania, hash oferty)."""
    s = IDENTYFIKATOR.sub("", URL.sub("", LINK.sub(r"\1", s)))
    s = re.sub(r"^\s*(?:#+|>)\s*", "", EMOJI.sub("", s))
    s = re.sub(r"\(\s*(?:z\s*)?\)", "", re.sub(r"\*\*|__|`", "", s))
    s = re.sub(r"\s+([.,;:!?)])", r"\1", re.sub(r"(?:\s*·\s*){2,}", " · ", re.sub(r"\s+", " ", s)))
    return s.strip().lstrip("·:;,-!? ").rstrip("·;, ")


def _przytnij(z: str, maks: int = SEDNO_MAKS) -> str:
    z = z.strip()
    if len(z) > 110 and 30 <= z.find("; ") < maks:
        z = z[:z.find("; ")] + "."
    if len(z) > maks:
        z = z[:maks - 1].rsplit(" ", 1)[0].rstrip(".:;,") + "…"
    return z


def _krotko(w: str) -> str:
    w = w.strip().rstrip(".:;,")
    if len(w) > 32:
        w = re.split(r";\s|,\s|\s·\s|:\s", w, maxsplit=1)[0].rstrip(".:;,")
        if w.count("(") > w.count(")"):
            w = w[:w.rfind("(")].rstrip(" .:;,")
    return _przytnij(w, WARTOSC_MAKS)


def _pomin(surowa: str) -> bool:
    """Linia bez zdania: pusta, wiersz tabeli, płot bloku kodu, linia pozioma."""
    s = surowa.strip()
    return not s or s.startswith(("|", "```", "~~~")) or bool(re.fullmatch(r"[-*_=\s]{3,}", s))


def _naglowek(surowa: str, czysta: str) -> bool:
    """Sam nagłówek sekcji: kończy się dwukropkiem albo cały jest pogrubiony i nie ma w nim kilku zdań."""
    return czysta.endswith(":") or (bool(re.fullmatch(r"\s*\*\*[^*]+\*\*:?\s*", surowa))
                                    and not ZDANIA.search(czysta))


def _etykieta(z: str, naglowek: bool = False) -> tuple[str, str, str] | None:
    """„Etykieta (n): wartość” → (etykieta, n, wartość); etykieta najwyżej 5 słów."""
    m = ETYKIETA.match(z if not naglowek or z.endswith(":") else z + ":")
    if not m or len(m["e"].split()) > 5:
        return None
    return m["e"].strip(), (m["n"] or "").strip(), (m["w"] or "").strip().rstrip(":").strip()


def _liczba_w_nawiasie(n: str) -> bool:
    return n[:1].isdigit() and not JEDNOSTKA_CZASU.match(n)


def _w_liscie(linie: list[str], i: int) -> list[tuple[int, str]]:
    """Punkty listy tuż pod linią i (pusta linia między nagłówkiem a listą dozwolona): [(numer linii, treść)]."""
    out, j = [], i + 1
    while j < len(linie) and not linie[j].strip():
        j += 1
    while j < len(linie) and (m := LISTA.match(linie[j])):
        out.append((j, m.group(1).strip()))
        j += 1
        while j < len(linie) and not linie[j].strip():
            j += 1
    return out


def _decyzje(linie: list[str]) -> tuple[int, list[str], set[int]]:
    """Sekcje „Czeka na Ciebie”, „Decyzje dla …”, „Do decyzji”: liczba pytań, ich treść (bez odnośnika „(z B-…/n)”)
    i linie sekcji (nagłówek z punktami: widok pokazuje pytania nad treścią, więc w szczegółach ich nie powtarza)."""
    ile, pytania, linie_sekcji = 0, [], set()
    for i, surowa in enumerate(linie):
        if LISTA.match(surowa):
            continue
        czysta = _czysc(surowa)
        et = _etykieta(czysta, _naglowek(surowa, czysta) or surowa.lstrip().startswith("#"))
        if not et or not DECYZJE.match(et[0]):
            continue
        _, n, w = et
        punkty = _w_liscie(linie, i)
        wprost = re.sub(r"^[*_\s]+", "", surowa.split(":", 1)[1]).strip() if w and ":" in surowa else ""
        nowe = ([wprost] if wprost and (not punkty or wprost.endswith("?")) else []) + [t for _, t in punkty]
        ile += int(re.match(r"\d+", n).group()) if _liczba_w_nawiasie(n) else len(nowe)
        pytania += [ODNOSNIK.sub("", t) for t in nowe]
        linie_sekcji |= {i, *(j for j, _ in punkty)}
    return max(ile, len(pytania)), pytania, linie_sekcji


def _krotka(et: tuple[str, str, str]) -> bool:
    _, n, w = et
    return bool(w and (len(w.split()) <= 3 or len(w) <= 24)) or (not w and _liczba_w_nawiasie(n))


def _sedno(linie: list[str]) -> tuple[str, set[int]]:
    """Pierwsze zdanie, które coś mówi (bez tytułu „Raport …”, powitania i samego nagłówka); pierwsza linia z samych
    krótkich „Etykieta: wartość” daje sedno z nich; raport z samych sekcji: pierwszy punkt pierwszej listy."""
    krotkie, uzyte = [], set()
    for i, surowa in enumerate(linie):
        if _pomin(surowa):
            continue
        if li := LISTA.match(surowa):
            if krotkie:
                break
            if z := _czysc(li.group(1)):
                return _przytnij(z), uzyte
            continue
        czysta = _czysc(surowa)
        if not czysta or _naglowek(surowa, czysta):
            continue
        for z in ZDANIA.split(czysta):
            z = z.strip()
            if z.endswith(":") or (TYTUL.match(z) and len(z.split()) <= 8):
                continue
            et = _etykieta(z)
            if et and _krotka(et):
                krotkie.append(z.rstrip("."))
                uzyte.add(i)
                continue
            if len(re.findall(r"[^\W\d_]{2,}", z)) < 2:                     # „1.”, „!”: nie zdanie
                continue
            if krotkie:
                break
            uzyte.add(i)
            return _przytnij(z), uzyte
        if krotkie:
            break
    if krotkie:
        return _przytnij(" · ".join(krotkie)), uzyte
    return _przytnij(next((c for c in map(_czysc, linie) if c), "")), uzyte


def _punkty(linie: list[str], pomin: set[int]) -> list[dict]:
    """Linie „Etykieta: wartość” i nagłówki sekcji: krótka wartość, liczba z nawiasu, pierwsza fraza albo liczba
    punktów listy pod nagłówkiem."""
    out, widziane = [], set()
    for i, surowa in enumerate(linie):
        if i in pomin or _pomin(surowa) or LISTA.match(surowa):
            continue
        czysta = _czysc(surowa)
        naglowek = _naglowek(surowa, czysta)
        for z in [czysta] if naglowek else ZDANIA.split(czysta):
            et = _etykieta(z.strip(), naglowek)
            if not et or DECYZJE.match(et[0]) or len(et[0].split()) > 4 or "," in et[0]:
                continue
            e, n, w = et
            z_nawiasu = _liczba_w_nawiasie(n)
            wartosc = (_krotko(n.split(":")[0]) if z_nawiasu else _krotko(w) if w
                       else str(len(_w_liscie(linie, i)) or ""))
            etykieta = e + (f" ({n})" if n and not z_nawiasu and len(n) <= 16 else "")
            if not wartosc or wartosc.startswith(("/", "~/")) or etykieta.lower() in widziane:
                continue
            widziane.add(etykieta.lower())
            out.append({"etykieta": etykieta, "wartosc": wartosc})
            if len(out) >= PUNKTY_MAKS:
                return out
    return out


def _blok(linie: list[str]) -> tuple[str, list[dict], int] | None:
    """Blok konwencji na początku raportu: (sedno, punkty, numer pierwszej linii szczegółów) albo None."""
    i = 0
    while i < len(linie) and not linie[i].strip():
        i += 1
    m = BLOK_SEDNO.match(_bez_md(linie[i])) if i < len(linie) else None
    if not m or not _bez_md(m.group(1)):
        return None
    surowe = _bez_md(m.group(1))
    sedno, punkty, i = _przytnij(ZDANIA.split(surowe, maxsplit=1)[0]), [], i + 1
    while i < len(linie) and len(punkty) < PUNKTY_MAKS:
        s = _bez_md(linie[i])
        if p := BLOK_PUNKT.match(s):
            punkty.append({"etykieta": p.group(1).strip(), "wartosc": _przytnij(p.group(2).strip(), WARTOSC_MAKS)})
        elif s:
            break
        i += 1
    while i < len(linie) and not linie[i].strip():
        i += 1
    return sedno, punkty, i


def streszczenie(tekst: str, blad: bool = False) -> dict:
    """{sedno, punkty, stan, decyzje, pytania, od, pomin} raportu (od: numer linii, od której idą szczegóły, 0 bez
    bloku; pomin: linie sekcji decyzji, które widok pokazuje jako pytania)."""
    linie = str(tekst or "").strip().splitlines()
    blok = _blok(linie)
    od = blok[2] if blok else 0
    decyzje, pytania, sekcje = _decyzje(linie[od:])
    if blad:
        bledy = [c for c in (_czysc(x).strip("`").strip() for x in reversed(linie)) if c and not c.startswith("Traceback")]
        sedno, punkty = _przytnij(bledy[0] if bledy else _czysc(linie[0]) if linie else ""), []
    elif blok:
        sedno, punkty = blok[0], blok[1]
    else:
        sedno, uzyte = _sedno(linie)
        punkty = _punkty(linie, uzyte | sekcje)
    stan = ("problem" if blad or PROBLEM.match(sedno) else "decyzja" if decyzje
            else "ok" if SUKCES.search(sedno) else "info")
    return {"sedno": sedno, "punkty": punkty, "stan": stan, "decyzje": decyzje, "pytania": pytania, "od": od,
            "pomin": sorted(i + od for i in sekcje) if pytania else []}


def _zapis_streszczenia(tekst: str, blad: bool) -> str:
    return json.dumps({"w": WERSJA_STRESZCZENIA, **streszczenie(tekst, blad)}, ensure_ascii=False)


def _do_widoku(w: dict, granica: float) -> dict:
    """Wiersz archiwum dla GET /raporty: pola streszczenia obok treści; `szczegoly` = treść bez bloku SEDNO i bez sekcji
    decyzji (widok pokazuje pytania osobno), tylko gdy różni się od `tekst`; `tekst` zostaje cały do kopiowania;
    `przeglad` = gotowe | pominiete | None, `nowy` = nowszy od znacznika przeczytanych i nieprzejrzany."""
    s = w["streszczenie"]
    out = {k: v for k, v in w.items() if k != "streszczenie"}
    out.update(nazwa=nazwa_raportu(w["profil"], w["rodzaj"]),
               blad=bool(w["blad"]), nowy=w["ts"] > granica and not w.get("przeglad"), przeglad=w.get("przeglad"),
               **{k: s[k] for k in ("sedno", "punkty", "stan", "decyzje", "pytania")})
    if s.get("od") or s.get("pomin"):
        pomin, linie = set(s.get("pomin") or ()), str(w["tekst"]).strip().splitlines()
        tresc = "\n".join(x for i, x in enumerate(linie) if i >= s["od"] and i not in pomin)
        out["szczegoly"] = re.sub(r"\n{3,}", "\n\n", tresc).strip()
    return out


# ------------------------------------------------------------------------------------------- przegląd dnia
WAGA_KARTY = {"brief": 0, "decyzja": 1, "problem": 2, "raport": 3}


def karty_dnia(raporty: list[dict]) -> dict:
    """Raporty jednego dnia (pola widoku: id, profil, rodzaj, ts, stan, przeglad) → {karty, system}.
    Karta = agent (profil): {klucz, profil, rodzaj, ts, raporty, zostalo}; raporty karty od najnowszego, z porannym
    briefem na wierzchu jego karty. `rodzaj` karty: brief (ma poranny brief), decyzja, problem albo raport, liczony
    z raportów jeszcze nieprzejrzanych (karta, która wróciła z nowym raportem, ma rodzaj nowego). `zostalo` = karta ma
    raport bez oznaczenia. Kolejność: brief, decyzje, problemy, raporty, w każdej grupie od najnowszej. Rutyny
    WEWNETRZNE bez problemu i pytania idą do `system` (od najnowszego), z nimi dołączają do karty swojego agenta."""
    karty: dict[str, list[dict]] = {}
    system: list[dict] = []
    for r in sorted(raporty, key=lambda r: (-r["ts"], r["id"])):
        if r["rodzaj"] in WEWNETRZNE and r.get("stan") not in ("problem", "decyzja"):
            system.append(r)
        else:
            karty.setdefault(r["profil"], []).append(r)
    out = []
    for profil, lista in karty.items():
        lista.sort(key=lambda r: r["rodzaj"] != RODZAJ_GLOWNY)          # stabilnie: brief na wierzch, reszta po czasie
        otwarte = [r for r in lista if not r.get("przeglad")]
        stany = {r.get("stan") for r in otwarte or lista}
        rodzaj = ("brief" if any(r["rodzaj"] == RODZAJ_GLOWNY for r in lista) else "decyzja" if "decyzja" in stany
                  else "problem" if "problem" in stany else "raport")
        out.append({"klucz": profil, "profil": profil, "rodzaj": rodzaj, "ts": max(r["ts"] for r in lista),
                    "raporty": lista, "zostalo": bool(otwarte)})
    out.sort(key=lambda k: (WAGA_KARTY[k["rodzaj"]], -k["ts"]))
    return {"karty": out, "system": system}


def _granice_dnia(ts: float) -> tuple[float, float]:
    """Północ dnia `ts` i następna północ w czasie lokalnym serwera (zmiana czasu: mktime liczy sam)."""
    t = time.localtime(ts)
    od = time.mktime((t.tm_year, t.tm_mon, t.tm_mday, 0, 0, 0, 0, 0, -1))
    return od, time.mktime((t.tm_year, t.tm_mon, t.tm_mday + 1, 0, 0, 0, 0, 0, -1))


class Archiwum:
    def __init__(self, dane: Path | str, plik: Path | str, *, utajnij: Callable[[str], str] | None = None,
                 zegar: Callable[[], float] = time.time):
        self.dane, self.plik = Path(dane), Path(plik)
        self.utajnij = utajnij or (lambda t: t)
        self.zegar = zegar
        self._lock = threading.Lock()
        self._db: sqlite3.Connection | None = None
        self._archiwum_briefow = False
        self._katalogi: dict[str, tuple] = {}
        self._runda_at = 0.0
        self.silnik = None

    # ------------------------------------------------------------------------------------------- baza
    def _baza(self) -> sqlite3.Connection:
        if self._db is None:
            self.plik.parent.mkdir(parents=True, exist_ok=True)
            db = sqlite3.connect(self.plik, timeout=5, check_same_thread=False)
            db.row_factory = sqlite3.Row
            db.executescript(SCHEMAT)
            self._archiwum_briefow = db.execute(
                "SELECT 1 FROM sqlite_master WHERE type='table' AND name='briefy_odpowiedzi'"
            ).fetchone() is not None
            # kolumny streszczenia (3.12) i przeglądu dnia (7.12) dochodzą przy otwarciu, także do starszego archiwum
            kolumny = {k[1] for k in db.execute("PRAGMA table_info(raporty)")}
            for kolumna in ("streszczenie", "przeglad"):
                if kolumna not in kolumny:
                    db.execute(f"ALTER TABLE raporty ADD COLUMN {kolumna} TEXT")
            self._uzupelnij_brief(db)
            db.commit()
            self._db = db
        return self._db

    def _streszczenie(self, db, w: dict) -> dict:
        """Streszczenie wiersza z kolumny; stary wiersz (bez niej albo z inną wersją) liczy i zapisuje teraz."""
        try:
            s = json.loads(w.get("streszczenie") or "{}")
        except ValueError:
            s = {}
        if s.get("w") != WERSJA_STRESZCZENIA:
            zapis = _zapis_streszczenia(w["tekst"], bool(w["blad"]))
            if not self._archiwum_briefow:
                db.execute("UPDATE raporty SET streszczenie = ? WHERE id = ?", (zapis, w["id"]))
            s = json.loads(zapis)
        return s

    def _przeczytane_do(self, db) -> float:
        r = db.execute("SELECT wartosc FROM stan WHERE klucz = 'przeczytane_do'").fetchone()
        try:
            return float(r["wartosc"]) if r else 0.0
        except ValueError:
            return 0.0

    def _wiersze(self, db, sql: str, arg) -> list[dict]:
        """Wiersze archiwum ze streszczeniem (stare liczone i zapisane teraz)."""
        wiersze = [dict(r) for r in db.execute(sql, arg)]
        wiersze = [{**w, "streszczenie": self._streszczenie(db, w)} for w in wiersze]
        db.commit()
        return wiersze

    def _przeglad(self, db, od: float, przed: float) -> dict:
        granica = self._przeczytane_do(db)
        wiersze = self._wiersze(db, "SELECT * FROM raporty WHERE ts >= ? AND ts < ? ORDER BY ts DESC LIMIT ?",
                                (float(od), float(przed), LIMIT_MAKS))
        return karty_dnia([_do_widoku(w, granica) for w in wiersze])

    def _rodzaje(self, db) -> list[dict]:
        """Grupy filtra i legendy: jedna pozycja na agenta (PORANNY BRIEF osobno), bez dubli nazw."""
        grupy: dict[str, dict] = {}
        for r in db.execute("SELECT profil, rodzaj, COUNT(*) AS liczba, MAX(ts) AS ostatni FROM raporty "
                            "GROUP BY profil, rodzaj"):
            g = grupa_raportu(r["profil"], r["rodzaj"])
            wpis = grupy.get(g)
            if wpis is None:
                grupy[g] = {"rodzaj": g, "nazwa": nazwa_raportu(r["profil"], r["rodzaj"]),
                            "liczba": r["liczba"], "ostatni": r["ostatni"]}
            else:
                wpis["liczba"] += r["liczba"]
                wpis["ostatni"] = max(wpis["ostatni"], r["ostatni"])
        return sorted(grupy.values(), key=lambda x: -x["ostatni"])

    def _filtr_rodzaju(self, rodzaj: str) -> tuple[str, list]:
        if rodzaj == RODZAJ_GLOWNY:
            return "rodzaj = ?", [rodzaj]
        return "(rodzaj = ? OR (profil = ? AND rodzaj != ?))", [rodzaj, rodzaj, RODZAJ_GLOWNY]

    def _nieprzeczytane(self, db) -> int:
        """Licznik przy „Aktualizacje”: karty dzisiejszego przeglądu do przejrzenia."""
        return sum(k["zostalo"] for k in self._przeglad(db, *_granice_dnia(self.zegar()))["karty"])

    # ------------------------------------------------------------------------------------------- zbieranie
    def _katalogi_zadan(self) -> list[tuple[str, Path]]:
        out = []
        for wyjscie in sorted((self.dane / "profiles").glob("*/cron/output")):
            profil = wyjscie.parent.parent.name
            for k in sorted(wyjscie.iterdir()) if wyjscie.is_dir() else []:
                if k.is_dir() and ZADANIE.match(k.name):
                    out.append((profil, k))
        return out

    def zbierz(self) -> list[dict]:
        """Nowe raporty z katalogów crona (katalog bez zmian od ostatniej rundy pomijany). Zwraca dodane raporty."""
        nowe: list[dict] = []
        with self._lock:
            db = self._baza()
            for profil, kat in self._katalogi_zadan():
                try:
                    st = kat.stat()
                except OSError:
                    continue
                znak = (st.st_mtime_ns, st.st_size)
                if self._katalogi.get(str(kat)) == znak:
                    continue
                pliki = sorted(kat.glob("*.md"))
                ids = [f"{profil}/{kat.name}/{p.stem}" for p in pliki]
                znane = {r[0] for r in db.execute(
                    f"SELECT id FROM widziane WHERE id IN ({','.join('?' * len(ids))})", ids)} if ids else set()
                komplet = True
                for p, rid in zip(pliki, ids):
                    if rid in znane:
                        continue
                    try:
                        tresc, ts = p.read_text(encoding="utf-8", errors="replace"), p.stat().st_mtime
                    except OSError:
                        komplet = False
                        continue
                    if not tresc:
                        # Utworzenie pliku zmienia mtime katalogu, późniejsze dopisanie treści już nie.
                        komplet = False
                        continue
                    r = raport(tresc)
                    db.execute("INSERT OR IGNORE INTO widziane (id) VALUES (?)", (rid,))
                    if r is None:
                        continue
                    tekst = self.utajnij(r["tekst"])[:TEKST_MAKS]
                    wpis = {"id": rid, "profil": profil, "rodzaj": kat.name, "nazwa": r["nazwa"] or kat.name, "ts": ts,
                            "tekst": tekst, "blad": r["blad"], "streszczenie": _zapis_streszczenia(tekst, r["blad"])}
                    dodany = db.execute(
                        "INSERT OR IGNORE INTO raporty (id, profil, rodzaj, nazwa, ts, tekst, blad, streszczenie) "
                        "VALUES (:id, :profil, :rodzaj, :nazwa, :ts, :tekst, :blad, :streszczenie)", wpis)
                    if not dodany.rowcount:
                        continue
                    db.execute("INSERT OR IGNORE INTO do_rozmow (id) VALUES (?)", (rid,))
                    self._sprawy(db, wpis, json.loads(wpis["streszczenie"]))
                    nowe.append(wpis)
                db.commit()
                if komplet:
                    self._katalogi[str(kat)] = znak
        return nowe

    def runda(self, po_nowych: Callable[[list[dict]], object] | None = None) -> dict | None:
        """Wątek tła silnika (co 2 s, zbiera co RUNDA_S): {nieprzeczytane, nowe: [{id, rodzaj, nazwa, ts}]} albo None.
        `po_nowych` dostaje pełne nowe raporty (z profilem i treścią): silnik wpisuje je do wątków rozmówców."""
        if self.silnik and self._db is not None:
            sil = self.silnik()
            if sil and self._wyniki(sil):
                sil.hub.nadaj("raporty.licznik", {**self.licznik(), "przeglad": True})
        teraz = self.zegar()
        if teraz - self._runda_at < RUNDA_S:
            return None
        self._runda_at = teraz
        nowe = self.zbierz()
        if po_nowych is not None:
            # Awaria między archiwum i rozmową: powtarzamy tylko niepotwierdzone wpisy, także po restarcie.
            with self._lock:
                oczekujace = [dict(r) for r in self._baza().execute(
                    "SELECT r.id, r.profil, r.rodzaj, r.nazwa, r.ts, r.tekst, r.blad "
                    "FROM do_rozmow d JOIN raporty r ON r.id=d.id ORDER BY r.ts")]
            if oczekujace and po_nowych(oczekujace) is not False:
                with self._lock, self._baza() as db:
                    db.executemany("DELETE FROM do_rozmow WHERE id=?", ((r["id"],) for r in oczekujace))
        if not nowe:
            return None
        return {"nieprzeczytane": self.licznik()["nieprzeczytane"],
                "nowe": [{"id": r["id"], "rodzaj": r["rodzaj"], "nazwa": nazwa_raportu(r["profil"], r["rodzaj"]),
                          "ts": r["ts"]} for r in nowe]}

    # ------------------------------------------------------------------------------------------- odczyt
    def licznik(self) -> dict:
        with self._lock:
            if self._db is None and not self.plik.exists():       # odczyt nie zakłada archiwum (robi to runda)
                return {"nieprzeczytane": 0, "przeczytane_do": 0.0}
            db = self._baza()
            return {"nieprzeczytane": self._nieprzeczytane(db), "przeczytane_do": self._przeczytane_do(db)}

    def lista(self, *, rodzaj: str | None = None, przed: float | None = None, od: float | None = None,
              limit: int = LIMIT) -> dict:
        limit = max(1, min(LIMIT_MAKS, int(limit)))
        with self._lock:
            if self._db is None and not self.plik.exists():
                return {"raporty": [], "rodzaje": [], "nieprzeczytane": 0, "przeczytane_do": 0.0, "dalej": None}
            db = self._baza()
            gdzie, arg = [], []
            if rodzaj:
                war, w_arg = self._filtr_rodzaju(rodzaj)
                gdzie.append(war)
                arg.extend(w_arg)
            if przed is not None:
                gdzie.append("ts < ?")
                arg.append(float(przed))
            if od is not None:
                gdzie.append("ts >= ?")
                arg.append(float(od))
            sql = "SELECT * FROM raporty" + (f" WHERE {' AND '.join(gdzie)}" if gdzie else "") + \
                " ORDER BY ts DESC, id DESC LIMIT ?"
            wiersze = self._wiersze(db, sql, [*arg, limit + 1])
            granica = self._przeczytane_do(db)
            rodzaje = self._rodzaje(db)
            nieprzeczytane = self._nieprzeczytane(db)
            # okno dnia (od i przed): czas najbliższego raportu przed oknem i po nim (tego samego rodzaju), żeby ‹ ›
            # skakały po dniach z raportami bez pobierania kalendarza
            sasiedzi = {}
            if od is not None:
                warunek, tyl = (" AND " + self._filtr_rodzaju(rodzaj)[0], self._filtr_rodzaju(rodzaj)[1]) if rodzaj else ("", [])
                sasiedzi["poprzedni"] = db.execute(f"SELECT MAX(ts) FROM raporty WHERE ts < ?{warunek}",
                                                   [float(od), *tyl]).fetchone()[0]
                if przed is not None:
                    sasiedzi["nastepny"] = db.execute(f"SELECT MIN(ts) FROM raporty WHERE ts >= ?{warunek}",
                                                      [float(przed), *tyl]).fetchone()[0]
        dalej = wiersze[limit - 1]["ts"] if len(wiersze) > limit else None
        raporty = [_do_widoku(w, granica) for w in wiersze[:limit]]
        return {"raporty": raporty, "rodzaje": rodzaje, "nieprzeczytane": nieprzeczytane, "przeczytane_do": granica,
                "dalej": dalej, **sasiedzi}

    def kalendarz(self, od: float, do: float) -> dict:
        """Kalendarz widoku: raporty z [od, do) bez treści, [{ts, rodzaj, nowy, blad}] od najstarszego; dzień liczy
        przeglądarka w swojej strefie. Rodzaje jak w `lista` (filtr i legenda kolorów)."""
        with self._lock:
            if self._db is None and not self.plik.exists():
                return {"wpisy": [], "rodzaje": [], "najnowszy": None}
            db = self._baza()
            granica = self._przeczytane_do(db)
            wpisy = [{"ts": r["ts"], "rodzaj": grupa_raportu(r["profil"], r["rodzaj"]),
                      "nowy": r["ts"] > granica and not r["przeglad"], "blad": bool(r["blad"])}
                     for r in db.execute("SELECT profil, ts, rodzaj, blad, przeglad FROM raporty WHERE ts >= ? AND ts < ? "
                                         "ORDER BY ts LIMIT ?", (float(od), float(do), KALENDARZ_MAKS))]
            rodzaje = self._rodzaje(db)
        return {"wpisy": wpisy, "rodzaje": rodzaje, "najnowszy": rodzaje[0]["ostatni"] if rodzaje else None}

    def przeczytane(self, do: float) -> dict:
        """Znacznik przeczytanych rośnie (stara karta nie cofnie go); nie dalej niż najnowszy raport."""
        with self._lock:
            db = self._baza()
            najnowszy = db.execute("SELECT MAX(ts) FROM raporty").fetchone()[0] or 0.0
            nowy = max(self._przeczytane_do(db), min(float(do), float(najnowszy)))
            db.execute("INSERT INTO stan (klucz, wartosc) VALUES ('przeczytane_do', ?) "
                       "ON CONFLICT(klucz) DO UPDATE SET wartosc = excluded.wartosc", (repr(nowy),))
            db.commit()
            return {"nieprzeczytane": self._nieprzeczytane(db), "przeczytane_do": nowy}

    def przeglad(self, od: float, przed: float) -> dict:
        """Przegląd dnia [od, przed): {karty, system, razem: kart, zostalo: kart do przejrzenia} (karty_dnia)."""
        with self._lock:
            if self._db is None and not self.plik.exists():
                return {"karty": [], "system": [], "razem": 0, "zostalo": 0}
            p = self._przeglad(self._baza(), od, przed)
        return {**p, "razem": len(p["karty"]), "zostalo": sum(k["zostalo"] for k in p["karty"])}

    def oznacz(self, ids: list[str], stan: str | None) -> dict:
        """Raporty karty przejrzane (gotowe albo pominiete; None zdejmuje oznaczenie); ponowne oznaczenie podmienia
        stan. Zwraca nowy licznik i liczbę oznaczonych raportów."""
        with self._lock:
            db = self._baza()
            n = db.execute(f"UPDATE raporty SET przeglad = ? WHERE id IN ({','.join('?' * len(ids))})",
                           [stan, *ids]).rowcount if ids else 0
            db.commit()
            return {"nieprzeczytane": self._nieprzeczytane(db), "oznaczone": n}


    # ------------------------------------------------------------------------------------------- poranny brief
    @staticmethod
    def _sprawy(db, r, s):
        pytania = s["pytania"]
        if not pytania and (s["stan"] in ("problem", "decyzja") or s["sedno"].endswith("?")):
            pytania = [s["sedno"]]
        if not pytania:
            return
        # Identyfikator pozycji z briefy.py, a nie jej kolejność w panelu. Ponowienie (z B-…/n)
        # dopisuje wersję pytania, nie drugą kartę. Wczorajsza treść zostaje wczorajsza.
        numer = NUMER_BRIEFU.search(r["tekst"]) if r["rodzaj"] == RODZAJ_GLOWNY and r["profil"] == "jarvo" else None
        linie = r["tekst"].splitlines() if numer else []
        punkty = (m for nr in s["pomin"] if (m := NUMER_PYTANIA.fullmatch(linie[nr]))) if numer else iter(())
        punkt = next(punkty, None)
        for i, pytanie in enumerate(pytania, 1):
            pytanie = pytanie.strip()
            if not pytanie:
                continue
            pozycja = poprzedni = None
            if punkt and ODNOSNIK.sub("", punkt[2]).strip() == pytanie:
                pozycja = f"{numer[1]}/{punkt[1]}"
                if m := ODNOSNIK.search(punkt[2]):
                    poprzedni = db.execute("SELECT sprawa FROM brief_numery WHERE numer=?", (m[1],)).fetchone()
                punkt = next(punkty, None)
            if poprzedni:
                sid = poprzedni[0]
            else:
                w = db.execute("INSERT OR IGNORE INTO brief_sprawy (raport, pozycja, pytanie, od) VALUES (?,?,?,?)",
                               (r["id"], i, pytanie, r["ts"]))
                if not w.rowcount:
                    continue
                sid = w.lastrowid
            if pozycja:
                db.execute("INSERT OR IGNORE INTO brief_numery VALUES (?,?,?,?,?)",
                           (pozycja, sid, r["ts"], r["id"], pytanie))

    def _uzupelnij_brief(self, db):
        """Archiwa sprzed briefu: jednorazowo odkryj pytania także w raportach starszych niż retencja crona."""
        if db.execute("SELECT 1 FROM stan WHERE klucz='brief.indeks'").fetchone():
            return
        # Wersja z redaktorem łączyła wiele raportów w jedną sprawę. Ponowne parsowanie
        # starych raportów wznowiłoby także rozstrzygnięte pytania jako nowe zlecenia.
        if not self._archiwum_briefow:
            for r in db.execute("SELECT * FROM raporty ORDER BY ts, id"):
                self._sprawy(db, r, self._streszczenie(db, dict(r)))
        db.execute("INSERT INTO stan VALUES ('brief.indeks', '1')")

    def _dawne_odpowiedzi(self, db, od, do):
        """Wiele wydań mogło zawierać tę samą decyzję. Pokaż ją raz, w dniu odpowiedzi."""
        if not self._archiwum_briefow:
            return []
        odpowiedzi = []
        for r in db.execute("SELECT DISTINCT sprawa, pytanie, tresc, odp, at FROM briefy_odpowiedzi "
                            "WHERE at >= ? AND at < ? ORDER BY at, sprawa, pytanie", (od, do)):
            try:
                t = json.loads(r["tresc"])
            except ValueError:
                t = None
            en = t.get("en") if isinstance(t, dict) else None
            odpowiedzi.append({"pl": self.utajnij(r["pytanie"]),
                               "en": self.utajnij(en) if isinstance(en, str) else "",
                               "tekst": self.utajnij(r["odp"]), "ts": r["at"]})
        return odpowiedzi

    def miejsce(self, od, profil):
        with self._lock, self._baza() as db:
            if profil and not db.execute("SELECT 1 FROM raporty WHERE profil=? LIMIT 1", (profil,)).fetchone():
                raise ValueError
            db.execute("INSERT INTO stan VALUES (?, ?) ON CONFLICT(klucz) DO UPDATE SET wartosc=excluded.wartosc",
                       (f"brief:{int(od)}", profil))

    def _wyniki(self, sil, klucz=None) -> bool:
        """Nie trzymamy blokady archiwum podczas odczytu rozmów. Po utracie potwierdzenia szukamy po kluczu."""
        with self._lock:
            sql = ("SELECT sprawa, klucz, watek, przebieg FROM brief_kroki "
                   "WHERE klucz IS NOT NULL AND koniec IS NULL")
            if klucz:
                sql += " AND klucz=?"
            kroki = self._baza().execute(sql, (klucz,) if klucz else ()).fetchall()
        zmiana = False
        for k in kroki:
            if k["przebieg"]:
                stan = sil.db.przebieg_strumienia(k["przebieg"])
                if stan and stan["stan"] not in ("gotowe", "blad", "zatrzymane", "przerwane", "zgubione", "anulowane", "wlaczony"):
                    continue
                p = sil.db.przebieg(k["przebieg"])
            else:
                w = sil.db.wpis_po_kluczu(k["watek"], k["klucz"])
                if not w:
                    continue
                p = next((p for p in sil.db.przebiegi_lancucha(w["id"]) if p["wpis_id"] == w["id"]), None)
            if not p:
                if k["przebieg"]:
                    with self._lock, self._baza() as db:
                        db.execute("UPDATE brief_kroki SET stan='zgubione', koniec=? WHERE klucz=? AND koniec IS NULL",
                                   (self.zegar(), k["klucz"]))
                    zmiana = True
                continue
            if p["stan"] == "wlaczony" and p["dopisany_do"]:
                p = sil.db.przebieg(p["dopisany_do"]) or p
            koniec, stan, wynik = p["zakonczony_at"], p["stan"], ""
            if koniec and stan == "gotowe":
                if p["user_msg_id"] and p["sesja_id"]:
                    profil = sil.rejestr._profil_bramy(p)
                    wynik = self.utajnij(sil.czytnik.odpowiedz_tury(
                        profil, [p["sesja_id"]], p["user_msg_id"]))[:TEKST_MAKS].strip()
                if not wynik or NIEDOKONCZONE.search(wynik) or wynik.endswith("?") or streszczenie(wynik)["pytania"]:
                    stan = "niedokonczone"
            if k["przebieg"] == p["id"] and not koniec:
                continue
            with self._lock, self._baza() as db:
                if not db.execute("UPDATE brief_kroki SET przebieg=?, przekazano=COALESCE(przekazano,?), "
                                  "koniec=?, stan=?, wynik=? WHERE klucz=? AND koniec IS NULL",
                                  (p["id"], p["utworzony_at"], koniec, stan, wynik, k["klucz"])).rowcount:
                    continue
                zmiana = True
                if koniec and stan == "gotowe":
                    db.execute("UPDATE brief_sprawy SET zamknieta=? WHERE id=?", (koniec, k["sprawa"]))
        return zmiana

    def brief(self, od: float, przed: float) -> dict:
        """Pytania i dziennik do końca wybranego dnia, nigdy późniejsza odpowiedź ani późniejszy wynik."""
        teraz = self.zegar()
        with self._lock:
            if self._db is None and not self.plik.exists():
                return {"dzis": od <= teraz < przed, "raporty": {}, "sprawy": [], "profil": ""}
            db = self._baza()
            raporty = {}
            sprawy = {}
            do = min(przed, math.nextafter(teraz, math.inf))
            for s in db.execute("SELECT s.id, COALESCE(n.raport,s.raport) AS raport, COALESCE(n.pytanie,s.pytanie) "
                                "AS pytanie, s.od FROM brief_sprawy s LEFT JOIN brief_numery n ON n.rowid="
                                "(SELECT rowid FROM brief_numery WHERE sprawa=s.id AND ts < ? ORDER BY ts DESC LIMIT 1) "
                                "WHERE s.od < ? AND (s.zamknieta IS NULL OR s.zamknieta >= ?) ORDER BY s.od,s.id",
                                (do, do, od)):
                sprawy[s["id"]] = {**s, "pilne": bool(PILNE.search(s["pytanie"])), "kroki": []}
            for k in db.execute("SELECT k.* FROM brief_kroki k JOIN brief_sprawy s ON s.id=k.sprawa "
                                "WHERE k.ts < ? AND (s.zamknieta IS NULL OR s.zamknieta >= ?) ORDER BY k.nr", (do, od)):
                krok = {x: k[x] for x in ("nr", "akcja", "ts", "tekst")}
                if k["akcja"] == "wyslij":
                    krok["stan"] = "nieprzekazane"
                    if k["przekazano"] and k["przekazano"] < do:
                        krok.update(stan="w_toku", przebieg=k["przebieg"])
                    if k["koniec"] and k["koniec"] < do:
                        krok.update(stan=k["stan"], wynik=k["wynik"], koniec=k["koniec"])
                sprawy[k["sprawa"]]["kroki"].append(krok)
            for s in sprawy.values():
                k = s["kroki"][-1] if s["kroki"] else {}
                s["stan"] = k.get("stan", k.get("akcja", "otwarte"))
                if s["stan"] == "jutro" and k["ts"] < od:
                    s["stan"] = "otwarte"
            zrodla = {s["raport"] for s in sprawy.values() if s["od"] < od}
            warunek = f" OR id IN ({','.join('?' * len(zrodla))})" if zrodla else ""
            for r in db.execute(f"SELECT * FROM raporty WHERE (ts >= ? AND ts < ?){warunek} "
                                "ORDER BY rodzaj=? DESC, ts DESC, id", (od, do, *zrodla, RODZAJ_GLOWNY)):
                raporty[r["id"]] = {**{x: r[x] for x in ("profil", "rodzaj", "ts", "tekst")},
                                    "sedno": self._streszczenie(db, dict(r))["sedno"]}
            poz = db.execute("SELECT wartosc FROM stan WHERE klucz=?", (f"brief:{int(od)}",)).fetchone()
            return {"dzis": od <= teraz < przed, "raporty": raporty, "sprawy": list(sprawy.values()),
                    "archiwum": self._dawne_odpowiedzi(db, od, do), "profil": poz[0] if poz else ""}

    def krok(self, sprawa, nr, akcja, tekst, sil, jezyk, raport):
        """Numer kroku to wersja karty. Powtórzenie POST po utracie odpowiedzi korzysta z tego samego klucza."""
        with self._lock, self._baza() as db:
            s = db.execute("SELECT s.*, r.profil FROM brief_sprawy s JOIN raporty r ON r.id=s.raport WHERE s.id=?",
                           (sprawa,)).fetchone()
            k = db.execute("SELECT * FROM brief_kroki WHERE sprawa=? ORDER BY nr DESC LIMIT 1", (sprawa,)).fetchone()
            if not s:
                raise ValueError
            if k and nr == k["nr"] and akcja == k["akcja"] and tekst == k["tekst"]:
                if akcja != "wyslij" or k["przebieg"]:
                    return None
                return {**k, "profil": s["profil"]}
            teraz = self.zegar()
            wersja = db.execute("SELECT * FROM brief_numery WHERE sprawa=? AND ts<=? ORDER BY ts DESC LIMIT 1",
                                 (sprawa, teraz)).fetchone()
            zrodlo = wersja or s
            if (s["zamknieta"] or s["od"] > teraz or raport != zrodlo["raport"] or nr != (k["nr"] + 1 if k else 1)
                    or (k and k["klucz"] and not k["koniec"])):
                raise ValueError
            klucz = wid = cytat = None
            if akcja == "wyslij":
                r = sil.db.rozmowca("f:" + s["profil"])
                if not r or r["usuniety_at"] or r["zaplecze"] != "hermes" or r["cel"] != s["profil"]:
                    raise LookupError
                klucz, wid = "brief-" + uuid.uuid4().hex, r["watek_id"]
                if wersja:
                    tytul = ("Morning brief " if jezyk == "en" else "Poranny brief ") + wersja["numer"]
                else:
                    tytul = "Morning brief" if jezyk == "en" else "Raport"
                data = time.strftime("%Y-%m-%d %H:%M", time.localtime(wersja["ts"] if wersja else s["od"]))
                cytat = f"> {tytul} · {data}: {zrodlo['pytanie']}"
            db.execute("INSERT INTO brief_kroki (sprawa, nr, ts, akcja, tekst, klucz, watek, cytat) VALUES (?,?,?,?,?,?,?,?)",
                       (sprawa, nr, teraz, akcja, tekst, klucz, wid, cytat))
            if akcja == "zamknij":
                db.execute("UPDATE brief_sprawy SET zamknieta=? WHERE id=?", (teraz, sprawa))
            if klucz:
                return {"klucz": klucz, "watek": wid, "tekst": tekst, "sprawa": sprawa,
                        "cytat": cytat, "profil": s["profil"]}

    @staticmethod
    def przekaz(sil, krok):
        """Na pętli silnika: właściciel odpowiada wyłącznie agentowi raportu, nawet przy wzmiankach w cytacie."""
        wid, db, agent = krok["watek"], sil.db, krok["profil"]
        tekst = f"{krok['cytat']}\n\n{krok['tekst']}"
        nowe = []
        with db.zapis_wysylki():
            r = db.rozmowca_watku(wid)
            if not r or r["usuniety_at"] or r["cel"] != agent or r["zaplecze"] != "hermes":
                raise LookupError
            w = db.dodaj_wpis(wid, rodzaj="wlasciciel", tekst=tekst, tresc=tekst, adresaci=[agent],
                              dane={"brief": krok["sprawa"]}, klucz=krok["klucz"])
            if w["powtorzony"]:
                return
            db.zapewnij_czlonka(wid, agent)
            sil.rejestr.zlec(watek_id=wid, wpis_id=w["id"], agent=agent, prosba=tekst, po_zapisie=nowe)
            db.aktywnosc(wid, at=w["utworzony_at"], podglad=krok["tekst"])
        sil.hub.nadaj("watek.wpis", {"watek_id": wid, "wpis": w}, watek_id=wid)
        sil.rejestr.oglos_zlecenia(wid, nowe)


def dolacz(router, *, archiwum: Archiwum, hub=None, log: Callable[[str], None] | None = None, silnik=None) -> None:
    """Trasy kanału Aktualizacje na routerze wtyczki. `hub`: strumień SSE (po „przeczytane” licznik do wszystkich kart)."""
    # import tutaj (bez `from __future__ import annotations`): adnotacja trasy to klasa FastAPI w chwili rejestracji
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

    def aktywny():
        s = silnik() if silnik else None
        return s if s and s.dziala() else None

    archiwum.silnik = aktywny if silnik else None

    @router.get("/raporty/brief")
    async def brief(request: Request, od: float, przed: float):
        if obca(request):
            return blad(403, "csrf", "Odmowa odczytu.", "Read refused.")
        if not 0 < przed - od <= PRZEGLAD_OKNO_S:
            return blad(422, "zle_dane", "Niepoprawny zakres dnia.", "Invalid day range.")
        try:
            return await asyncio.to_thread(archiwum.brief, od, przed)
        except sqlite3.Error as e:
            log(f"jarvo-hq: brief: {type(e).__name__}")
            return blad(503, "archiwum", "Brief jest niedostępny.", "The brief is unavailable.")

    @router.post("/raporty/brief/miejsce")
    async def miejsce(request: Request):
        try:
            c = json.loads(await request.body())
            od, profil = float(c["od"]), c["profil"]
            if not math.isfinite(od) or not isinstance(profil, str) or len(profil) > 128:
                raise ValueError
            await asyncio.to_thread(archiwum.miejsce, od, profil)
        except (ValueError, KeyError, TypeError, OverflowError):
            return blad(422, "zle_dane", "Niepoprawne miejsce w briefie.", "Invalid position in the brief.")
        except sqlite3.Error:
            return blad(503, "archiwum", "Nie zapisano miejsca.", "Could not save your place.")
        return {"ok": True}

    @router.post("/raporty/brief")
    async def odpowiedz(request: Request):
        try:
            c = json.loads(await request.body())
            sprawa, nr, akcja, raport_id = c["sprawa"], c["nr"], c["akcja"], c["raport"]
            tekst, jezyk = c.get("tekst", ""), c.get("jezyk", "pl")
            if (type(sprawa) is not int or type(nr) is not int or not 0 < sprawa < 2**63 or not 0 < nr < 2**63
                    or not isinstance(raport_id, str) or not raport_id
                    or akcja not in ("wyslij", "jutro", "zamknij") or jezyk not in ("pl", "en")
                    or not isinstance(tekst, str) or len(tekst) > 8000 or bool(tekst.strip()) != (akcja == "wyslij")):
                raise ValueError
        except (ValueError, KeyError, TypeError):
            return blad(422, "zle_dane", "Sprawdź dane odpowiedzi.", "Check the reply.")
        s = aktywny()
        try:
            if akcja == "wyslij" and not s:
                raise LookupError
            krok = await asyncio.to_thread(archiwum.krok, sprawa, nr, akcja, tekst.strip(), s, jezyk, raport_id)
            if krok:
                await s.wykonaj_fn(archiwum.przekaz, s, krok)
                await asyncio.to_thread(archiwum._wyniki, s, krok["klucz"])
        except ValueError:
            return blad(409, "zmiana", "Sprawa się zmieniła. Odśwież brief.", "This item changed. Refresh the brief.")
        except (LookupError, RuntimeError, sqlite3.Error) as e:
            log(f"jarvo-hq: brief: {type(e).__name__}")
            return blad(503, "przekaz", "Brak potwierdzenia. Spróbuj ponownie.", "Not confirmed. Try again.")
        if hub is not None:
            hub.nadaj("raporty.licznik", {**await asyncio.to_thread(archiwum.licznik), "przeglad": True})
        return {"ok": True}

    @router.get("/raporty")
    async def raporty(request: Request, rodzaj: str | None = None, przed: float | None = None, od: float | None = None,
                      limit: int = LIMIT):
        if obca(request):
            return blad(403, "csrf", "Odmowa odczytu: żądanie nie przyszło z panelu Jarvo.",
                        "Read refused: the request did not come from the Jarvo dashboard.")
        if rodzaj is not None and not ZADANIE.match(rodzaj):
            return blad(422, "zle_dane", "Niepoprawny rodzaj raportu.", "Invalid report type.")
        try:
            return await asyncio.to_thread(archiwum.lista, rodzaj=rodzaj or None, przed=przed, od=od, limit=limit)
        except sqlite3.Error as e:
            log(f"jarvo-hq: raporty: {type(e).__name__}")
            return blad(503, "archiwum", "Archiwum raportów jest niedostępne.", "The report archive is unavailable.")

    @router.get("/raporty/kalendarz")
    async def kalendarz(request: Request, od: float, do: float):
        if obca(request):
            return blad(403, "csrf", "Odmowa odczytu: żądanie nie przyszło z panelu Jarvo.",
                        "Read refused: the request did not come from the Jarvo dashboard.")
        if not 0 < do - od <= KALENDARZ_OKNO_S:
            return blad(422, "zle_dane", "Niepoprawny zakres kalendarza (od, do).", "Invalid calendar range (od, do).")
        try:
            return await asyncio.to_thread(archiwum.kalendarz, od, do)
        except sqlite3.Error as e:
            log(f"jarvo-hq: raporty: {type(e).__name__}")
            return blad(503, "archiwum", "Archiwum raportów jest niedostępne.", "The report archive is unavailable.")

    @router.post("/raporty/przeczytane")
    async def przeczytane(request: Request):
        try:
            cialo = json.loads(await request.body() or b"{}")
            do = float(cialo["do"])
        except (ValueError, TypeError, KeyError):
            return blad(422, "zle_dane", "Niepoprawne dane (do).", "Invalid data (do).")
        try:
            wynik = await asyncio.to_thread(archiwum.przeczytane, do)
        except sqlite3.Error as e:
            log(f"jarvo-hq: raporty: {type(e).__name__}")
            return blad(503, "archiwum", "Archiwum raportów jest niedostępne.", "The report archive is unavailable.")
        if hub is not None:
            hub.nadaj("raporty.licznik", wynik)
        return wynik

    @router.get("/raporty/przeglad")
    async def przeglad(request: Request, od: float, przed: float):
        if obca(request):
            return blad(403, "csrf", "Odmowa odczytu: żądanie nie przyszło z panelu Jarvo.",
                        "Read refused: the request did not come from the Jarvo dashboard.")
        if not 0 < przed - od <= PRZEGLAD_OKNO_S:
            return blad(422, "zle_dane", "Niepoprawny zakres dnia (od, przed).", "Invalid day range (od, przed).")
        try:
            return await asyncio.to_thread(archiwum.przeglad, od, przed)
        except sqlite3.Error as e:
            log(f"jarvo-hq: raporty: {type(e).__name__}")
            return blad(503, "archiwum", "Archiwum raportów jest niedostępne.", "The report archive is unavailable.")

    @router.post("/raporty/przeglad")
    async def oznacz(request: Request):
        try:
            cialo = json.loads(await request.body() or b"{}")
            ids, stan = cialo["ids"], cialo["stan"]
            if (stan not in PRZEGLAD_STANY or not isinstance(ids, list) or not 0 < len(ids) <= PRZEGLAD_IDS_MAKS
                    or not all(isinstance(i, str) and 0 < len(i) <= 400 for i in ids)):
                raise ValueError
        except (ValueError, TypeError, KeyError):
            return blad(422, "zle_dane", "Niepoprawne dane (ids, stan).", "Invalid data (ids, stan).")
        try:
            wynik = await asyncio.to_thread(archiwum.oznacz, ids, stan)
        except sqlite3.Error as e:
            log(f"jarvo-hq: raporty: {type(e).__name__}")
            return blad(503, "archiwum", "Archiwum raportów jest niedostępne.", "The report archive is unavailable.")
        if hub is not None:
            hub.nadaj("raporty.licznik", {"nieprzeczytane": wynik["nieprzeczytane"], "przeglad": True})
        return wynik
