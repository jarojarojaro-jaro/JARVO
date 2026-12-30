"""Raporty rutyn (docs/HQ.md „Aktualizacje”): archiwum raportów rutyn floty dla kanału „Aktualizacje” pod rozmówcami.
W kodzie „raporty”, bo „aktualizacja” to już aktualizacja Jarva (odznaka ⬆, GET /update).

Trzy warstwy: archiwum i Historia (ten plik), sprawy i poranny brief (brief_dnia.py), redaktor, lista spraw, odpowiedzi
i trasy `/aktualizacje` (aktualizacje.py). Plik `<jarvo>/state/raporty.db` ma ten sam schemat co Jarvo natywne.

- **Źródło**: zapis każdego przebiegu crona Hermesa `<dane>/profiles/<profil>/cron/output/<zadanie>/<data>.md`.
  Hermes trzyma najwyżej 50 zapisów na zadanie (`cron.output_retention`), więc silnik (`runda`, co 30 s) przepisuje
  nowe raporty do własnego archiwum; każdy plik czyta raz (tabela `widziane`, w jednej transakcji z raportem, więc zajęta
  baza nie gubi raportu). Obok nich stoją skończone zadania z tablicy (rodzaj `karta`) i końce prac z rozmów (`praca`):
  w rozmowach mają już swoje wpisy, więc do nich nie wracają.
- **Raport** = to, co rutyna wysłała: odpowiedź modelu po ostatnim `## Response`, wyjście skryptu `no_agent` po `---`
  albo błąd (`**Status:** script failed`, `## Error`, tura bez odpowiedzi: `blad: true`). Cisza nie jest raportem:
  `[SILENT]` (cała odpowiedź albo pierwsza/ostatnia linia, też SILENT, NO_REPLY, NO REPLY, jak Hermes
  `is_autonomous_silence_response`), `**Status:** silent…`, `no_change`, `wakeAgent=false`. Przypomnienie zamówione
  w rozmowie zawsze coś oddaje (przypomnienia.py). Rodzaj raportu = id zadania (`jarvo-daily-brief`), nazwa z nagłówka
  `# Cron Job: <nazwa>`. Czas = chwila zapisu pliku. Treść przez `utajnij`, najwyżej 20 000 znaków.
- **Powtórka** (`losy.los = powtorka`): ta sama treść co poprzedni raport tej rutyny. Zostaje w Historii, ale nie budzi
  redaktora, rozmowy ani licznika. Poranny brief i wynik zamówiony w rozmowie powtórką nie są nigdy.
- **Streszczenie** (`streszczenie`, przy zapisie i leniwie dla starych wierszy): `sedno` (1 zdanie), `punkty` (≤ 3), `stan`
  (decyzja, problem, ok, info), `decyzje`, `pytania`; z bloku `SEDNO:` / `• etykieta: wartość` na początku raportu
  (konwencja rutyn), bez niego z heurystyki na treści.
- **Trasy Historii** (router wtyczki, GET tylko z karty panelu: `Sec-Fetch-Site` same-origin/none; POST z ochroną zapisu
  routera `ochrona.Trasa`):
  `GET /raporty?rodzaj=<zadanie>&od=<ts>&przed=<ts>&limit=<1..100>` → {raporty (od najnowszego, `nowy` = nieprzeczytany,
  `los`, pola streszczenia, `szczegoly` = treść bez bloku SEDNO i sekcji decyzji, gdy różni się od `tekst`),
  rodzaje [{rodzaj, nazwa, liczba, ostatni, techniczny}], nieprzeczytane, przeczytane_do, dalej (ts następnej strony albo
  null); z `od` (okno dnia) też poprzedni / nastepny: czas najbliższego raportu przed i po oknie, w obrębie rodzaju};
  `GET /raporty/kalendarz?od=<ts>&do=<ts>` (okno ≤ 62 dni) → {wpisy [{ts, rodzaj, nowy, blad, techniczny}] bez treści,
  briefy [{dzien, przejrzany}] (null: z archiwum raportów), ostatni_brief, rodzaje};
  `POST /raporty/przeczytane` {do: ts} → {nieprzeczytane, przeczytane_do} (znacznik tylko rośnie).
Testy: tests/test_raporty.py.
"""

import asyncio
import importlib.util
import json
import re
import sqlite3
import sys
import threading
import time
from pathlib import Path
from typing import Callable


def _modul(nazwa: str):
    klucz = f"jarvo_hq_{nazwa}"
    mod = sys.modules.get(klucz)
    if mod is None:
        spec = importlib.util.spec_from_file_location(klucz, Path(__file__).with_name(f"{nazwa}.py"))
        mod = importlib.util.module_from_spec(spec)
        sys.modules[klucz] = mod
        spec.loader.exec_module(mod)
    return mod


przypomnienia = _modul("przypomnienia")
proba = _modul("proba")

RUNDA_S = 30.0
TEKST_MAKS = 20_000
LIMIT = 40
LIMIT_MAKS = 100
KALENDARZ_OKNO_S = 62 * 86400          # kalendarz pyta o miesiąc widoku (z zapasem na strefy i zmianę czasu)
KALENDARZ_MAKS = 5000
SWIEZE_S = 1.5 * 86400                 # skończone zadania i prace starsze niż tyle nie wchodzą już do archiwum
ODCZYT_ZRODLA = ("same-origin", "none")
RODZAJ_GLOWNY = "jarvo-daily-brief"
BEZ_ODPOWIEDZI = przypomnienia.BEZ_ODPOWIEDZI          # zapis Hermesa, gdy model skończył turę bez tekstu
CISZA = {"[silent]", "silent", "no_reply", "no reply"}
ZADANIE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9_.-]{0,127}$")
NAGLOWEK = re.compile(r"^# Cron Job: (.+?)(?: \(FAILED\))?$", re.M)
STATUS = re.compile(r"^\*\*Status:\*\* (.*)$", re.M)
# Wyłącznie jawny licznik, godzina sprawdzenia albo odliczanie. Liczby w punktach, kwotach i terminach to część wyniku.
POMIAR = re.compile(
    r"^(?:pomiary|measurements):\s*(\d+)$|^(?:godzina (?:pomiaru|sprawdzenia):|sprawdzono o|checked at|measurement time:)\s*"
    r"((?:[01]?\d|2[0-3]):[0-5]\d(?::[0-5]\d)?)$|\((?:zostało|pozostało|remaining) (\d+) h\)", re.I)

SCHEMAT = """
CREATE TABLE IF NOT EXISTS raporty (
  id TEXT PRIMARY KEY, profil TEXT NOT NULL, rodzaj TEXT NOT NULL, nazwa TEXT NOT NULL, ts REAL NOT NULL,
  tekst TEXT NOT NULL, blad INTEGER NOT NULL DEFAULT 0);
CREATE INDEX IF NOT EXISTS raporty_ts ON raporty (ts DESC);
CREATE INDEX IF NOT EXISTS raporty_zadanie ON raporty (profil, rodzaj, ts DESC, id DESC);
CREATE TABLE IF NOT EXISTS widziane (id TEXT PRIMARY KEY);
CREATE TABLE IF NOT EXISTS do_rozmow (id TEXT PRIMARY KEY);
CREATE TABLE IF NOT EXISTS stan (klucz TEXT PRIMARY KEY, wartosc TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS sprawy (
  id INTEGER PRIMARY KEY, stan TEXT NOT NULL, karta TEXT NOT NULL, od REAL NOT NULL, zmieniona REAL NOT NULL,
  odlozona_do REAL, obejrzana REAL NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS losy (raport_id TEXT PRIMARY KEY, los TEXT NOT NULL, sprawa INTEGER, at REAL NOT NULL);
CREATE INDEX IF NOT EXISTS losy_sprawa ON losy (sprawa);
CREATE TABLE IF NOT EXISTS zlecenia (
  id INTEGER PRIMARY KEY, profil TEXT NOT NULL, pytanie TEXT NOT NULL, zasada TEXT NOT NULL, at REAL NOT NULL,
  klucz TEXT NOT NULL, wyslane REAL);
CREATE TABLE IF NOT EXISTS wyciszone (id INTEGER PRIMARY KEY, tekst TEXT NOT NULL, at REAL NOT NULL);
CREATE TABLE IF NOT EXISTS briefy (
  dzien TEXT PRIMARY KEY, od REAL NOT NULL, ekrany TEXT NOT NULL, glowny TEXT NOT NULL, cisi TEXT NOT NULL,
  brakuje TEXT NOT NULL, krok INTEGER, koniec REAL);
CREATE TABLE IF NOT EXISTS briefy_odpowiedzi (
  dzien TEXT NOT NULL, sprawa INTEGER NOT NULL, pytanie TEXT NOT NULL, tresc TEXT NOT NULL, odp TEXT NOT NULL,
  at REAL NOT NULL, klucz TEXT, PRIMARY KEY (dzien, sprawa, pytanie));
CREATE TABLE IF NOT EXISTS pytania_kart (
  wpis TEXT NOT NULL, pytanie TEXT NOT NULL, sprawa INTEGER NOT NULL, at REAL NOT NULL, PRIMARY KEY (wpis, pytanie));
CREATE TABLE IF NOT EXISTS prace (klucz TEXT PRIMARY KEY, stan TEXT NOT NULL);
"""
# kolumny, które dochodzą przy otwarciu także do starszego archiwum
KOLUMNY = (("streszczenie", "TEXT"), ("sesja", "TEXT"), ("jednorazowa", "INTEGER NOT NULL DEFAULT 0"),
           ("jezyk", "TEXT NOT NULL DEFAULT 'pl'"), ("gotowe_zdanie", "INTEGER NOT NULL DEFAULT 0"))
WYBOR = "SELECT raporty.*, (SELECT los FROM losy WHERE raport_id = raporty.id) AS los FROM raporty"
# Wyniki zadań i końce prac: w rozmowach już stoją jako własne wpisy, więc raporty do rozmów i oś floty ich nie biorą.
BEZ_PRAC = "rodzaj NOT IN ('karta', 'praca')"
DO_ROZMOW = ("SELECT r.id, r.profil, r.rodzaj, r.nazwa, r.ts, r.tekst, r.blad, r.sesja, r.jednorazowa, r.jezyk, "
             "r.gotowe_zdanie FROM raporty r ")


def nazwa_raportu(profil: str, rodzaj: str, jezyk: str = 'pl') -> str:
    """Krótka nazwa do Aktualizacji: nazwa agenta wersalikami (HACKER, STEVEJOBS, WORKOUT…), u Jarva „PORANNY BRIEF”
    dla porannego briefu i „JARVO” dla pozostałych rutyn."""
    if rodzaj == RODZAJ_GLOWNY:
        return "MORNING BRIEF" if jezyk == 'en' else "PORANNY BRIEF"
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
    tresc = przypomnienia.bez_polecenia(str(tresc or ""))
    glowa, _, sekcja = tresc.partition("\n## ")
    m = NAGLOWEK.search(glowa)
    nazwa = m.group(1).strip()[:200] if m else ""
    st = STATUS.search(glowa.partition("\n---\n")[0])
    if st:
        if st.group(1).startswith("script failed"):
            return {"nazwa": nazwa, "tekst": tresc[st.end():].strip() or st.group(1), "blad": True}
        return None                                    # silent, no_change, BLOCKED: nic nie poszło do właściciela
    if m and (blad := przypomnienia.blad_startu(glowa, m.end())) is not None:
        return {"nazwa": nazwa, "tekst": blad or BEZ_ODPOWIEDZI, "blad": True}
    if "**Mode:** no_agent" in glowa and "\n---\n" in tresc:
        tekst = tresc.split("\n---\n", 1)[1].strip()
        return None if cisza(tekst) else {"nazwa": nazwa, "tekst": tekst, "blad": False}
    # Ślad awarii potrafi cytować „## Response”, a poprawna odpowiedź „## Error”.
    if sekcja.startswith("Error\n"):
        tekst = sekcja.removeprefix("Error\n").strip().strip("`").strip()
        return {"nazwa": nazwa, "tekst": tekst, "blad": True}
    if m and m[0].endswith(" (FAILED)"):
        return None
    if "\n## Response\n" in tresc or tresc.startswith("## Response\n"):
        tekst = (tresc.removeprefix("## Response\n") if tresc.startswith("## Response\n")
                 else tresc.partition("\n## Response\n")[2]).strip()
        if tekst == BEZ_ODPOWIEDZI:
            return {"nazwa": nazwa, "tekst": tekst, "blad": True}
        return None if cisza(tekst) else {"nazwa": nazwa, "tekst": tekst, "blad": False}
    return None


def _stala_czesc(linia: str) -> tuple:
    m = POMIAR.search(linia)
    return (linia[:m.start(m.lastindex)], linia[m.end(m.lastindex):]) if m else (linia, None)


def ten_sam_wynik(stary: str, nowy: str) -> bool:
    """Raport różni się najwyżej licznikiem pomiarów, godziną sprawdzenia albo odliczaniem."""
    return stary == nowy or list(map(_stala_czesc, stary.splitlines())) == list(map(_stala_czesc, nowy.splitlines()))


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


def zapis_streszczenia(tekst: str, blad: bool) -> str:
    return json.dumps({"w": WERSJA_STRESZCZENIA, **streszczenie(tekst, blad)}, ensure_ascii=False)


JAK_ODPISAC = re.compile(r"^\s*(?:odpowiedz|odpisz|reply) (?:np\.|e\.g\.)", re.I)
W_NAWIASIE = re.compile(r"\s*\([^()]*\)")
SKROT_MAKS = 320


def bez_pytan(tekst: str) -> tuple[str, list[str]]:
    """Raport bez sekcji decyzji i podpowiedzi, jak na nią odpisać, oraz same pytania z tej sekcji: widok daje im przyciski
    albo wynik."""
    linie = str(tekst or "").strip().splitlines()
    blok = _blok(linie)
    od = blok[2] if blok else 0
    _, pytania, sekcje = _decyzje(linie[od:])
    if not pytania:
        return "\n".join(linie), []
    reszta = [x for i, x in enumerate(linie) if i - od not in sekcje and not JAK_ODPISAC.search(x)]
    return re.sub(r"\n{3,}", "\n\n", "\n".join(reszta)).strip(), pytania


TYTUL_WYNIKU = ("Skończone zadanie: ", "Completed task: ")


def skrot_wyniku(tekst: str) -> str | None:
    """Skończone zadanie zaczyna się od tytułu, który stoi już nad nim: skrót to pierwsze zdania wyniku, bez nazw plików
    i wyliczeń w nawiasach. None dla raportu rutyny, który ma własne sedno."""
    tytul, jest, wynik = tekst.strip().partition("\n")
    if not jest or not tytul.startswith(TYTUL_WYNIKU):
        return None
    akapit = wynik.strip().split("\n\n")[0]
    while W_NAWIASIE.search(akapit):
        akapit = W_NAWIASIE.sub("", akapit)
    skrot = ""
    for z in ZDANIA.split(_czysc(akapit))[:3]:
        if skrot and len(skrot) + len(z) > SKROT_MAKS:
            break
        skrot = f"{skrot} {z}".strip()
    return _przytnij(skrot, SKROT_MAKS) or None


def bez_skrotu_wyniku(tekst: str, skrot: str) -> str:
    """Pomiń tylko cały akapit widoczny już nad zadaniem, nigdy jego pełniejszą lub sformatowaną wersję."""
    tytul, _, reszta = tekst.strip().partition("\n")
    akapit, _, dalsze = reszta.strip().partition("\n\n")
    if akapit == skrot and tytul.startswith(TYTUL_WYNIKU):
        return (tytul + "\n\n" + dalsze).rstrip()
    return tekst
def pozycje_briefu(tekst: str) -> list[tuple[str, str | None, str]]:
    """Pytania porannego briefu: (numer „B-…/n”, numer wcześniejszego, z którego przeszło, treść bez odnośnika)."""
    numer = NUMER_BRIEFU.search(tekst)
    if numer is None:
        return []
    linie, out = tekst.strip().splitlines(), []
    for nr in streszczenie(tekst)["pomin"]:
        if m := NUMER_PYTANIA.fullmatch(linie[nr]):
            z = ODNOSNIK.search(m[2])
            out.append((f"{numer[1]}/{m[1]}", z and z[1], ODNOSNIK.sub("", m[2]).strip()))
    return out


def numer_pytania(tekst: str, pasuje: Callable[[str], bool]) -> str | None:
    """„B-…/n” pytania porannego briefu, na które odpowiada karta: po nim skarbiec dopisuje odpowiedź do tabeli decyzji."""
    return next((numer for numer, _, tresc in pozycje_briefu(tekst) if pasuje(tresc)), None)


def do_widoku(w: dict, granica: float) -> dict:
    """Wiersz archiwum dla widoku: pola streszczenia obok treści; `szczegoly` = treść bez bloku SEDNO i bez sekcji decyzji
    (widok pokazuje pytania osobno), tylko gdy różni się od `tekst`; `tekst` zostaje cały do kopiowania; `nowy` = nowszy
    od znacznika przeczytanych i nie powtórka."""
    s = w["streszczenie"]
    out = {k: v for k, v in w.items() if k not in ("streszczenie", "przeglad")}
    out.update(nazwa=nazwa_raportu(w["profil"], w["rodzaj"], w.get('jezyk', 'pl')), blad=bool(w["blad"]), jednorazowa=bool(w["jednorazowa"]),
               nowy=w["ts"] > granica and w["los"] != "powtorka",
               **{k: s[k] for k in ("sedno", "punkty", "stan", "decyzje", "pytania")})
    wynik = skrot_wyniku(w["tekst"])
    if wynik:
        out["sedno"] = wynik
    linie = str(w["tekst"]).strip().splitlines()
    if any(p["wartosc"].endswith("…") for p in s["punkty"]):
        # punkt skrócony do kilku słów: treść ma jego pełne zdanie, bez sedna i pytań, które stoją obok
        tresc = bez_pytan(w["tekst"])[0]
        pierwsza, _, reszta = tresc.partition("\n")
        out["szczegoly"] = reszta.strip() if BLOK_SEDNO.match(_bez_md(pierwsza)) else tresc
    elif s.get("od") or s.get("pomin"):
        pomin = set(s.get("pomin") or ())
        tresc = "\n".join(x for i, x in enumerate(linie) if i >= s["od"] and i not in pomin)
        out["szczegoly"] = re.sub(r"\n{3,}", "\n\n", tresc).strip()
    if wynik:
        szczegoly = bez_skrotu_wyniku(out.get("szczegoly", w["tekst"]), wynik)
        if szczegoly != w["tekst"]:
            out["szczegoly"] = szczegoly
    return out


def granice_dnia(ts: float) -> tuple[float, float]:
    """Północ dnia `ts` i następna północ w czasie lokalnym serwera (zmiana czasu: mktime liczy sam)."""
    t = time.localtime(ts)
    od = time.mktime((t.tm_year, t.tm_mon, t.tm_mday, 0, 0, 0, 0, 0, -1))
    return od, time.mktime((t.tm_year, t.tm_mon, t.tm_mday + 1, 0, 0, 0, 0, 0, -1))


def dzien_iso(ts: float) -> str:
    """Dzień lokalny „RRRR-MM-DD”."""
    return time.strftime("%Y-%m-%d", time.localtime(ts))


def do_odczytu(plik: Path | str) -> sqlite3.Connection:
    """Baza tylko do odczytu; sqlite3.Error, gdy jej nie ma."""
    db = sqlite3.connect(Path(plik).resolve().as_uri() + "?mode=ro", uri=True, timeout=2, check_same_thread=False)
    db.row_factory = sqlite3.Row
    return db


def odczytaj(plik: Path | str, sql: str, arg=()) -> list[sqlite3.Row]:
    """Wiersze z cudzej bazy (rozmowy, tablica); pusto, gdy bazy nie ma albo jest zajęta."""
    try:
        db = do_odczytu(plik)
    except sqlite3.Error:
        return []
    try:
        return db.execute(sql, arg).fetchall()
    except sqlite3.Error:
        return []
    finally:
        db.close()


def poza_proba(kanban: Path) -> str:
    """Warunek dla tasks t przed sortowaniem i limitem. Brak odczytu schematu nie jest starszą wersją Hermesa."""
    kolumny = {r[1] for r in odczytaj(kanban, 'PRAGMA table_info(tasks)')}
    if not kolumny:
        return "0"
    if 'session_id' not in kolumny:
        return "1"
    return f"(t.session_id IS NULL OR t.session_id NOT GLOB 'jarvo_{proba.PREFIKS}_*')"


def zadania_skonczone(kanban: Path, od: float, en: bool = False) -> list[dict]:
    out = []
    tytul, pliki = ('Completed task', 'Files') if en else ('Skończone zadanie', 'Pliki')
    for r in odczytaj(kanban, "SELECT t.id, t.title, COALESCE(t.assignee, '') AS profil, t.completed_at AS ts, COALESCE("
                      "(SELECT r.summary FROM task_runs r WHERE r.task_id = t.id AND r.summary IS NOT NULL ORDER BY r.id DESC "
                      "LIMIT 1), t.result, '') AS wynik, COALESCE((SELECT group_concat(a.stored_path, char(10)) FROM "
                      "task_attachments a WHERE a.task_id = t.id), '') AS pliki FROM tasks t "
                      f"WHERE t.status = 'done' AND t.completed_at >= ? AND {poza_proba(kanban)}", (od,)):
        ts = float(r["ts"])
        # zapis czasu jak w Jarvie natywnym: ten sam koniec zadania ma w obu aplikacjach ten sam identyfikator
        czas = int(ts) if ts == int(ts) else ts
        out.append({"id": f"karta/{r['id']}/{czas}", "profil": r["profil"], "rodzaj": "karta", "nazwa": r["title"], "ts": ts,
                    "tekst": f"{tytul}: {r['title']}\n\n{r['wynik']}"
                             + (f"\n\n{pliki}:\n{r['pliki']}" if r["pliki"] else ""), "blad": False})
    return out


def prace_skonczone(rozmowy: Path, od: float, en: bool = False) -> list[dict]:
    """Końce prac agentów floty. Sesje omp (Operator, Kernel) są pominięte: ich pomocnicy kończą dziesiątki prac dziennie,
    a wynik oddaje właścicielowi sama sesja w swojej rozmowie, więc w Aktualizacjach byłby to drugi raz i bez treści."""
    out = []
    for r in odczytaj(rozmowy, "SELECT w.klucz, w.watek_id, r.cel, w.dane, w.utworzony_at AS ts FROM wpisy w JOIN rozmowcy r "
                      "ON r.watek_id = w.watek_id WHERE w.rodzaj = 'system' AND w.utworzony_at >= ? AND w.klucz IS NOT NULL "
                      "AND json_extract(w.dane, '$.typ') = 'koniec_pracy' AND r.zaplecze IS NOT 'omp'", (od,)):
        if proba.watek(r['watek_id']):
            continue
        d = json.loads(r["dane"])
        blad, nazwa = d.get("stan") == "blad", str(d.get("nazwa") or "")
        linki = [x if isinstance(x, str) else str(x.get("cel") or "") for x in d.get("linki") or []]
        stan = ('Work failed' if blad else 'Work completed') if en else ('Praca padła' if blad else 'Skończona praca')
        tekst = "\n".join([f"{stan}: {nazwa}", str(d.get("opis") or ""), "",
                           str(d.get("skrot") or ""), *linki]).strip()
        out.append({"id": f"praca/{r['klucz']}", "profil": r["cel"], "rodzaj": "praca", "nazwa": nazwa, "ts": r["ts"],
                    "tekst": tekst, "blad": blad})
    return out


class Archiwum:
    angielski = staticmethod(lambda: False)
    def __init__(self, dane: Path | str, plik: Path | str, *, utajnij: Callable[[str], str] | None = None,
                 zegar: Callable[[], float] = time.time):
        self.dane, self.plik = Path(dane), Path(plik)
        self.utajnij = utajnij or (lambda t: t)
        self.zegar = zegar
        self._start = zegar()
        self._lock = threading.Lock()
        self._db: sqlite3.Connection | None = None
        self._katalogi: dict[str, tuple] = {}
        self._runda_at = 0.0

    @property
    def rozmowy(self) -> Path:
        return self.plik.with_name("rozmowy.db")

    # ------------------------------------------------------------------------------------------- baza
    def _baza(self) -> sqlite3.Connection:
        if self._db is None:
            self.plik.parent.mkdir(parents=True, exist_ok=True)
            db = sqlite3.connect(self.plik, timeout=5, check_same_thread=False)
            try:
                db.row_factory = sqlite3.Row
                # lista czyta swoją migawkę, a zapisy na nią nie czekają
                db.execute("PRAGMA journal_mode = WAL")
                db.execute("PRAGMA synchronous = NORMAL")
                db.executescript(SCHEMAT)
                kolumny = {k[1] for k in db.execute("PRAGMA table_info(raporty)")}
                for kolumna, typ in KOLUMNY:
                    if kolumna not in kolumny:
                        db.execute(f"ALTER TABLE raporty ADD COLUMN {kolumna} {typ}")
                with db:
                    self._po_otwarciu(db, kolumny)
            except BaseException:
                db.close()
                raise
            self._db = db
        return self._db

    def _po_otwarciu(self, db, kolumny: set[str]) -> None:
        """Jednorazowe przeniesienia ze starszego archiwum, w jednej transakcji."""

    def _pusto(self) -> bool:
        """Odczyt nie zakłada archiwum (robi to runda)."""
        return self._db is None and not self.plik.exists()

    def _do_czytania(self) -> sqlite3.Connection:
        """Lista i brief czytają też rozmowy i stan prac, a te potrafią czekać na zapis. Mają więc własne połączenie z jedną
        migawką, żeby reszta panelu nie stała za ich blokadą; ta służy tylko założeniu bazy."""
        with self._lock:
            self._baza()
        db = do_odczytu(self.plik)
        db.execute("BEGIN")
        return db

    def _streszczenie(self, db, w: dict) -> dict:
        """Streszczenie wiersza z kolumny; stary wiersz (bez niej albo z inną wersją) liczy i zapisuje teraz."""
        try:
            s = json.loads(w.get("streszczenie") or "{}")
        except ValueError:
            s = {}
        if s.get("w") != WERSJA_STRESZCZENIA:
            zapis = zapis_streszczenia(w["tekst"], bool(w["blad"]))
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
        with db:
            wiersze = [dict(r) for r in db.execute(sql, arg).fetchall()]
            return [{**w, "streszczenie": self._streszczenie(db, w)} for w in wiersze]

    def profile_omp(self) -> list[str]:
        """Rozmówcy, którymi są sesje omp (Operator, Kernel): ich pomocnicy kończą dziesiątki prac dziennie."""
        return [r[0] for r in odczytaj(self.rozmowy, "SELECT cel FROM rozmowcy WHERE zaplecze = 'omp'")]

    def _rodzaje(self, db) -> list[dict]:
        """Grupy filtra i legendy: jedna pozycja na agenta (PORANNY BRIEF osobno), bez dubli nazw. `techniczny`: same końce
        prac pomocników sesji omp z czasu, gdy jeszcze były wpisami; widać je dopiero po wybraniu ich filtra."""
        omp, grupy = self.profile_omp(), {}
        for r in db.execute("SELECT profil, rodzaj, COUNT(*) AS liczba, MAX(ts) AS ostatni FROM raporty "
                            "GROUP BY profil, rodzaj"):
            g = grupa_raportu(r["profil"], r["rodzaj"])
            techniczny = r["rodzaj"] == "praca" and r["profil"] in omp
            wpis = grupy.setdefault(g, {"rodzaj": g, "nazwa": nazwa_raportu(r["profil"], r["rodzaj"]), "liczba": 0,
                                        "ostatni": r["ostatni"], "techniczny": techniczny})
            wpis["liczba"] += r["liczba"]
            wpis["ostatni"] = max(wpis["ostatni"], r["ostatni"])
            wpis["techniczny"] = wpis["techniczny"] and techniczny
        return sorted(grupy.values(), key=lambda x: -x["ostatni"])

    def _filtr_rodzaju(self, rodzaj: str | None) -> tuple[str, list]:
        if not rodzaj:
            return ("NOT (rodzaj = 'praca' AND profil IN (SELECT value FROM json_each(?)))", [json.dumps(self.profile_omp())])
        if rodzaj == RODZAJ_GLOWNY:
            return "rodzaj = ?", [rodzaj]
        return "(rodzaj = ? OR (profil = ? AND rodzaj != ?))", [rodzaj, rodzaj, RODZAJ_GLOWNY]

    def _nieprzeczytane(self, db) -> int:
        """Licznik przy „Aktualizacje”: nowe karty na wierzchu listy (aktualizacje.py); samo archiwum kart nie ma."""
        return 0

    # ------------------------------------------------------------------------------------------- zbieranie
    def _profile_rutyn(self) -> list[tuple[str, Path]]:
        return [(k.parent.name, k.parent) for k in sorted((self.dane / "profiles").glob("*/cron")) if k.is_dir()]

    def _wpisz(self, db, rid: str, r: dict, ts: float, zadanie: dict) -> dict | None:
        """Raport do archiwum; None, gdy to powtórka. Porównanie z ostatnim wynikiem tego zadania, nie ze wszystkimi: powrót
        awarii to zmiana. Przypomnienie zamówione w rozmowie ma wrócić nawet tymi samymi słowami."""
        profil, rodzaj, _ = rid.split("/", 2)
        tekst = self.utajnij(r["tekst"])[:TEKST_MAKS]
        wpis = {"id": rid, "profil": profil, "rodzaj": rodzaj, "nazwa": r["nazwa"] or rodzaj, "ts": ts, "tekst": tekst,
                "blad": r["blad"], "streszczenie": zapis_streszczenia(tekst, r["blad"]), "sesja": zadanie.get("sesja"),
                "jednorazowa": bool(zadanie.get("jednorazowe")), "jezyk": zadanie.get("jezyk") or "pl",
                "gotowe_zdanie": bool(r.get("gotowe_zdanie"))}
        stary = None
        if not wpis["jednorazowa"] and wpis["sesja"] is None and rodzaj != RODZAJ_GLOWNY:
            stary = db.execute("SELECT blad, tekst FROM raporty WHERE profil = ? AND rodzaj = ? AND sesja IS NULL "
                               "ORDER BY ts DESC, id DESC LIMIT 1", (profil, rodzaj)).fetchone()
        dodany = db.execute(
            "INSERT OR IGNORE INTO raporty (id, profil, rodzaj, nazwa, ts, tekst, blad, streszczenie, sesja, jednorazowa, "
            "jezyk, gotowe_zdanie) VALUES (:id, :profil, :rodzaj, :nazwa, :ts, :tekst, :blad, :streszczenie, :sesja, "
            ":jednorazowa, :jezyk, :gotowe_zdanie)", wpis)
        if not dodany.rowcount:
            return None
        if stary and bool(stary["blad"]) == r["blad"] and ten_sam_wynik(stary["tekst"], tekst):
            db.execute("INSERT OR IGNORE INTO losy (raport_id, los, at) VALUES (?, 'powtorka', ?)", (rid, ts))
            return None
        db.execute("INSERT OR IGNORE INTO do_rozmow (id) VALUES (?)", (rid,))
        return wpis

    def _przypomnienie(self, db, rid: str, tresc: str, zadanie: dict) -> dict | None:
        """Wynik zadania z rozmowy, gdy zapis nie jest zwykłym raportem: przypomnienie zawsze coś oddaje, a zatrzymana
        rutyna powód, dopóki się nie zmieni."""
        if not zadanie.get("jednorazowe") and not zadanie.get("sesja"):
            return None
        jezyk = zadanie.get("jezyk") or "pl"
        r = przypomnienia.nic_nowego(tresc, zadanie.get("nazwa") or "", jezyk)
        if zadanie.get("jednorazowe") or r is None:
            return r
        profil, rodzaj, _ = rid.split("/", 2)
        stary = db.execute("SELECT tekst FROM raporty WHERE profil = ? AND rodzaj = ? ORDER BY ts DESC, id DESC LIMIT 1",
                           (profil, rodzaj)).fetchone()
        return r if r["blad"] and (stary is None or stary["tekst"] != self.utajnij(r["tekst"])[:TEKST_MAKS]) else None

    def zbierz(self) -> list[dict]:
        """Nowe raporty z katalogów crona (katalog bez zmian od ostatniej rundy pomijany) i przypomnienia, które przepadły.
        Zwraca dodane raporty, bez powtórek."""
        nowe: list[dict] = []
        with self._lock:
            db = self._baza()
            for profil, katalog in self._profile_rutyn():
                try:
                    zadania = przypomnienia.zadania(katalog)
                except (OSError, ValueError):
                    # Brak dostępu do origin nie znaczy „główna rozmowa”. Nie oznaczaj raportu jako widziany.
                    continue
                try:
                    katalogi = sorted((katalog / "cron" / "output").iterdir())
                except FileNotFoundError:
                    katalogi = ()  # przerwane pierwsze wykonanie mogło nie utworzyć katalogu
                except OSError:
                    continue
                for kat in katalogi:
                    if kat.name not in zadania and re.fullmatch(r"[a-f0-9]{12}", kat.name):
                        # Id generowane w rozmowie, lecz jeszcze bez potwierdzonego adresata.
                        continue
                    if kat.is_dir() and ZADANIE.match(kat.name):
                        nowe += self._zbierz_zadanie(db, profil, kat, zadania.get(kat.name) or {})
                try:       # nieczytelna baza wykonań nie zatrzymuje raportów: następna runda sprawdzi jeszcze raz
                    przepadle = przypomnienia.przepadle(katalog, zadania, self.zegar(), od=self._start)
                except sqlite3.Error:
                    continue
                for p in przepadle:
                    rid = f"{profil}/{p['zadanie']}/{p['klucz']}"
                    with db:
                        if db.execute("INSERT OR IGNORE INTO widziane (id) VALUES (?)", (rid,)).rowcount:
                            # Hermes usuwa stare pliki; zarchiwizowany wynik dalej świadczy o wykonaniu.
                            zadanie = zadania[p["zadanie"]]
                            od = zadanie["termin"] - przypomnienia.LUZ_S if zadanie["jednorazowe"] else p["start"]
                            if db.execute("SELECT 1 FROM raporty WHERE profil=? AND rodzaj=? AND ts>=? "
                                          "AND NOT gotowe_zdanie LIMIT 1", (profil, p["zadanie"], od)).fetchone():
                                continue
                            r = {"nazwa": p["nazwa"], "tekst": p["powod"], "blad": True, "gotowe_zdanie": True}
                            wpis = self._wpisz(db, rid, r, self.zegar(), zadanie)
                            nowe += [wpis] if wpis else []
        return nowe

    def _zbierz_zadanie(self, db, profil: str, kat: Path, zadanie: dict) -> list[dict]:
        try:
            st = kat.stat()
        except OSError:
            return []
        znak = (st.st_mtime_ns, st.st_size)
        if self._katalogi.get(str(kat)) == znak:
            return []
        pliki = sorted(kat.glob("*.md"))
        ids = [f"{profil}/{kat.name}/{p.stem}" for p in pliki]
        znane = {r[0] for r in db.execute(
            f"SELECT id FROM widziane WHERE id IN ({','.join('?' * len(ids))})", ids)} if ids else set()
        nowe, komplet = [], True
        for p, rid in zip(pliki, ids):
            if rid in znane:
                continue
            try:
                tresc, ts = p.read_text(encoding="utf-8", errors="replace"), p.stat().st_mtime
            except OSError:
                komplet = False
                continue
            if not tresc or tresc.isspace():
                # Utworzenie pliku zmienia mtime katalogu, późniejsze dopisanie treści już nie.
                komplet = False
                continue
            # „widziane” i sam raport razem: przerwany zapis (zajęta baza) wraca w następnej rundzie
            with db:
                db.execute("INSERT OR IGNORE INTO widziane (id) VALUES (?)", (rid,))
                if zadanie.get("obcy"):          # cudze przypomnienie z innego kanału: wynik oddaje mu Hermes
                    continue
                r = raport(tresc) or self._przypomnienie(db, rid, tresc, zadanie)
                wpis = self._wpisz(db, rid, r, ts, zadanie) if r else None
            if wpis:
                nowe.append(wpis)
        if komplet:
            self._katalogi[str(kat)] = znak
        return nowe

    def zbierz_prace(self) -> None:
        """Skończone zadania z tablicy i końce prac z rozmów jako wpisy: redaktor widzi też wyniki, nie tylko rutyny."""
        od = self.zegar() - SWIEZE_S
        en = self.angielski()
        wpisy = zadania_skonczone(self.dane / "kanban.db", od, en) + prace_skonczone(self.rozmowy, od, en)
        if not wpisy:
            return
        with self._lock:
            db = self._baza()
            for w in wpisy:
                with db:
                    if db.execute("INSERT OR IGNORE INTO widziane (id) VALUES (?)", (w["id"],)).rowcount:
                        tekst = self.utajnij(w["tekst"])[:TEKST_MAKS]
                        db.execute("INSERT OR IGNORE INTO raporty (id, profil, rodzaj, nazwa, ts, tekst, blad, streszczenie, jezyk) "
                                   "VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)", (
                                       w["id"], w["profil"], w["rodzaj"], w["nazwa"], w["ts"], tekst, w["blad"],
                                       zapis_streszczenia(tekst, w["blad"]), 'en' if en else 'pl'))

    def dla_rozmow_od(self, od: float) -> list[dict]:
        """Raporty od podanej chwili dla wątków rozmów (po starcie panelu; wpisane już wracają bez zmian)."""
        with self._lock:
            if self._pusto():
                return []
            return [dict(r) for r in self._baza().execute(
                f"{DO_ROZMOW}WHERE r.ts >= ? AND r.{BEZ_PRAC} AND NOT EXISTS (SELECT 1 FROM losy WHERE raport_id = r.id "
                "AND los = 'powtorka') ORDER BY r.ts", (od,))]

    def runda(self, po_nowych: Callable[[list[dict]], object] | None = None) -> dict | None:
        """Wątek tła silnika (co 2 s, zbiera co RUNDA_S): {nieprzeczytane, nowe: [{id, rodzaj, nazwa, ts}]} albo None.
        `po_nowych` dostaje pełne nowe raporty (z profilem i treścią): silnik wpisuje je do wątków rozmówców."""
        teraz = self.zegar()
        if teraz - self._runda_at < RUNDA_S:
            return None
        self._runda_at = teraz
        nowe = self.zbierz()
        self.zbierz_prace()
        if po_nowych is not None:
            # Awaria między archiwum i rozmową: powtarzamy tylko niepotwierdzone wpisy, także po restarcie.
            with self._lock:
                oczekujace = [dict(r) for r in self._baza().execute(
                    f"{DO_ROZMOW}JOIN do_rozmow d ON d.id = r.id ORDER BY r.ts")]
            if oczekujace and po_nowych(oczekujace) is not False:
                with self._lock, self._baza() as db:
                    db.executemany("DELETE FROM do_rozmow WHERE id=?", ((r["id"],) for r in oczekujace))
        if not nowe:
            return None
        return {"nieprzeczytane": self.licznik()["nieprzeczytane"],
                "nowe": [{"id": r["id"], "rodzaj": r["rodzaj"], "nazwa": nazwa_raportu(r["profil"], r["rodzaj"], r.get('jezyk', 'pl')),
                          "ts": r["ts"]} for r in nowe]}

    # ------------------------------------------------------------------------------------------- odczyt
    def licznik(self) -> dict:
        with self._lock:
            if self._pusto():
                return {"nieprzeczytane": 0, "przeczytane_do": 0.0}
            db = self._baza()
            return {"nieprzeczytane": self._nieprzeczytane(db), "przeczytane_do": self._przeczytane_do(db)}

    def lista(self, *, rodzaj: str | None = None, przed: float | None = None, od: float | None = None,
              limit: int = LIMIT) -> dict:
        limit = max(1, min(LIMIT_MAKS, int(limit)))
        with self._lock:
            if self._pusto():
                return {"raporty": [], "rodzaje": [], "nieprzeczytane": 0, "przeczytane_do": 0.0, "dalej": None}
            db = self._baza()
            filtr, f_arg = self._filtr_rodzaju(rodzaj)
            gdzie, arg = [filtr], list(f_arg)
            if przed is not None:
                gdzie.append("ts < ?")
                arg.append(float(przed))
            if od is not None:
                gdzie.append("ts >= ?")
                arg.append(float(od))
            wiersze = self._wiersze(db, f"{WYBOR} WHERE {' AND '.join(gdzie)} ORDER BY ts DESC, id DESC LIMIT ?",
                                    [*arg, limit + 1])
            granica, rodzaje, nieprzeczytane = self._przeczytane_do(db), self._rodzaje(db), self._nieprzeczytane(db)
            # okno dnia (od i przed): czas najbliższego raportu przed oknem i po nim (tego samego rodzaju), żeby ‹ ›
            # skakały po dniach z raportami bez pobierania kalendarza
            sasiedzi = {}
            if od is not None:
                sasiedzi["poprzedni"] = db.execute(f"SELECT MAX(ts) FROM raporty WHERE ts < ? AND {filtr}",
                                                   [float(od), *f_arg]).fetchone()[0]
                if przed is not None:
                    sasiedzi["nastepny"] = db.execute(f"SELECT MIN(ts) FROM raporty WHERE ts >= ? AND {filtr}",
                                                      [float(przed), *f_arg]).fetchone()[0]
        dalej = wiersze[limit - 1]["ts"] if len(wiersze) > limit else None
        return {"raporty": [do_widoku(w, granica) for w in wiersze[:limit]], "rodzaje": rodzaje,
                "nieprzeczytane": nieprzeczytane, "przeczytane_do": granica, "dalej": dalej, **sasiedzi}

    def kalendarz(self, od: float, do: float) -> dict:
        """Kalendarz widoku: raporty z [od, do) bez treści od najstarszego i dni z briefem (`przejrzany` null: dzień sprzed
        zapisywania briefów, z archiwum raportów). Dzień wpisu liczy przeglądarka w swojej strefie."""
        with self._lock:
            if self._pusto():
                return {"wpisy": [], "briefy": [], "ostatni_brief": None, "rodzaje": []}
            db = self._baza()
            granica, omp = self._przeczytane_do(db), self.profile_omp()
            wpisy = [{"ts": r["ts"], "rodzaj": grupa_raportu(r["profil"], r["rodzaj"]),
                      "nowy": r["ts"] > granica and r["los"] != "powtorka", "blad": bool(r["blad"]),
                      "techniczny": r["rodzaj"] == "praca" and r["profil"] in omp}
                     for r in db.execute("SELECT profil, ts, rodzaj, blad, (SELECT los FROM losy WHERE raport_id = raporty.id) "
                                         "AS los FROM raporty WHERE ts >= ? AND ts < ? ORDER BY ts LIMIT ?",
                                         (float(od), float(do), KALENDARZ_MAKS))]
            dni = {dzien_iso(r[0]): None for r in db.execute(
                "SELECT ts FROM raporty WHERE rodzaj = ? AND ts >= ? AND ts < ?", (RODZAJ_GLOWNY, float(od), float(do)))}
            dni.update((r[0], bool(r[1])) for r in db.execute(
                "SELECT dzien, koniec IS NOT NULL FROM briefy WHERE dzien BETWEEN ? AND ?",
                (dzien_iso(od), dzien_iso(do - 1))))
            ostatni = [db.execute("SELECT MAX(dzien) FROM briefy").fetchone()[0]]
            ts = db.execute("SELECT MAX(ts) FROM raporty WHERE rodzaj = ?", (RODZAJ_GLOWNY,)).fetchone()[0]
            ostatni.append(None if ts is None else dzien_iso(ts))
            return {"wpisy": wpisy, "briefy": [{"dzien": d, "przejrzany": p} for d, p in sorted(dni.items())],
                    "ostatni_brief": max(filter(None, ostatni), default=None), "rodzaje": self._rodzaje(db)}

    def przeczytane(self, do: float) -> dict:
        """Znacznik przeczytanych rośnie (stara karta nie cofnie go); nie dalej niż najnowszy raport."""
        with self._lock:
            db = self._baza()
            najnowszy = db.execute("SELECT MAX(ts) FROM raporty").fetchone()[0] or 0.0
            nowy = max(self._przeczytane_do(db), min(float(do), float(najnowszy)))
            with db:
                zapisz_stan(db, "przeczytane_do", repr(nowy))
            return {"nieprzeczytane": self._nieprzeczytane(db), "przeczytane_do": nowy}


def zapisz_stan(db, klucz: str, wartosc: str) -> None:
    db.execute("INSERT INTO stan (klucz, wartosc) VALUES (?, ?) ON CONFLICT(klucz) DO UPDATE SET wartosc = excluded.wartosc",
               (klucz, wartosc))


def blad(status: int, kod: str, pl: str, en: str):
    from fastapi.responses import JSONResponse
    return JSONResponse({"blad": {"kod": kod, "komunikat": pl, "komunikat_en": en}}, status_code=status)


def odmowa_odczytu(request, log: Callable[[str], None]):
    """Odpowiedź 403 dla odczytu spoza karty panelu, inaczej None."""
    skad = (request.headers.get("sec-fetch-site") or "").strip().lower()
    if not skad or skad in ODCZYT_ZRODLA:
        return None
    log(f"jarvo-hq: odczyt odrzucony GET {request.url.path} (sec-fetch-site={skad[:20]})")
    return blad(403, "csrf", "Odmowa odczytu: żądanie nie przyszło z panelu Jarvo.",
                "Read refused: the request did not come from the Jarvo dashboard.")


async def w_tle(log: Callable[[str], None], fn: Callable, *arg, **kw):
    """Odczyt albo zapis archiwum w wątku; zajęta albo uszkodzona baza to 503, a nie błąd serwera."""
    try:
        return await asyncio.to_thread(fn, *arg, **kw)
    except sqlite3.Error as e:
        log(f"jarvo-hq: raporty: {type(e).__name__}")
        return blad(503, "archiwum", "Archiwum raportów jest niedostępne.", "The report archive is unavailable.")


def dolacz(router, *, archiwum: Archiwum, hub=None, log: Callable[[str], None] | None = None) -> None:
    """Trasy Historii na routerze wtyczki. `hub`: strumień SSE (po „przeczytane” licznik do wszystkich kart)."""
    # import tutaj (bez `from __future__ import annotations`): adnotacja trasy to klasa FastAPI w chwili rejestracji
    from fastapi import Request

    log = log or (lambda _m: None)

    @router.get("/raporty")
    async def raporty(request: Request, rodzaj: str | None = None, przed: float | None = None, od: float | None = None,
                      limit: int = LIMIT):
        if odmowa := odmowa_odczytu(request, log):
            return odmowa
        if rodzaj is not None and not ZADANIE.match(rodzaj):
            return blad(422, "zle_dane", "Niepoprawny rodzaj raportu.", "Invalid report type.")
        return await w_tle(log, archiwum.lista, rodzaj=rodzaj or None, przed=przed, od=od, limit=limit)

    @router.get("/raporty/kalendarz")
    async def kalendarz(request: Request, od: float, do: float):
        if odmowa := odmowa_odczytu(request, log):
            return odmowa
        if not 0 < do - od <= KALENDARZ_OKNO_S:
            return blad(422, "zle_dane", "Niepoprawny zakres kalendarza (od, do).", "Invalid calendar range (od, do).")
        return await w_tle(log, archiwum.kalendarz, od, do)

    @router.post("/raporty/przeczytane")
    async def przeczytane(request: Request):
        try:
            do = float(json.loads(await request.body() or b"{}")["do"])
        except (ValueError, TypeError, KeyError):
            return blad(422, "zle_dane", "Niepoprawne dane (do).", "Invalid data (do).")
        wynik = await w_tle(log, archiwum.przeczytane, do)
        if hub is not None and isinstance(wynik, dict):
            hub.nadaj("raporty.licznik", wynik)
        return wynik
