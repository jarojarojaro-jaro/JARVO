"""Zdania o pracach sesji omp (docs/HQ.md „Podagenci omp”): co podagent robi (z jego zlecenia), czym skończył (skrót
i linki z wyniku) i co wypisał program (ostatni postęp z logu).

    opis_zlecenia(task, context) -> str     zdanie z pierwszego zlecenia (`session_init`); "" = nic zwykłym zdaniem
    opis_dalszy(wiadomosc) -> str           zlecenie dla podagenta, który już skończył; "" = to samo co dotąd
    opis_w_trakcie(wiadomosc) -> str        nowa robota dosłana pracującemu; "" = odpowiedź, zgoda albo pytanie
    skrot_wyniku(wynik) -> str              pierwsze zdania wyniku bez Markdownu i ścieżek
    linki(wynik) -> list[str]               do trzech adresów http spoza tego komputera
    wiersze_logu(tekst) -> list[str]        log bez kodów terminala, z paska postępu jego ostatni stan
    postep(wiersze) -> str                  „krok 3 z 7”, „45%” z końca logu; "" = brak
"""
from __future__ import annotations

import re

OPIS_MAKS = 140
SLOW_NAGLOWKA = 4            # krótszy nagłówek nazywa rozdział („Punkt wyjścia”), a nie robotę
ZNAKOW_ZDANIA = 30           # krótsze zdanie niczego nie mówi („Pełny fokus na pamięci.”)
NOWA_ROBOTA = 300            # krótsza wiadomość do pracującego podagenta to odpowiedź albo uwaga
SKROT_MAKS = 300
SKROT_MIN = 80               # zdanie kończące się wcześniej zostawiłoby samo „Gotowe.”
LINKOW = 3
POSTEP_MAKS = 100
_KONIEC_ADRESU = ".,;:!?*_"

_CEL = re.compile(r"(?:co robi|cel|zadanie|goal|task|objective)\b", re.I)
_DALEJ = re.compile(r"(?:zmiana|zachowanie|praca|zakres|wynik|change|behavior|work|scope|result)\b", re.I)
_NAWIAS = re.compile(r"\s*\([^)]*\)")
_ETYKIETA = re.compile(r"[^:]{2,20}:\s+")
_CYTAT = re.compile(r"[„“\"][^”\"]{20,}(?:[”\"]|$)")             # słowa właściciela to powód zlecenia, nie robota
_ZAPOWIEDZ = re.compile(r"[^.!?;]*:\s*(?:[„“\"][^”\"]{20,}(?:[”\"]|$)[.,;]?|$)")
_NIE_CEL = re.compile(r"(?:maszyna|repo|repozytorium|drzewo|worktree|katalog|gałąź|pliki|wejście|lista|kod|machine|files"
                      r"|branch)\b", re.I)
_PILNE = re.compile(r"(?:pilne|urgent)\b[^:]{0,60}(?::\s*|$)", re.I)
_PYTANIE = re.compile(r"\b(?:pyta|pytają|odpisz|odpowiedz|podaj teraz|asks|reply|answer)\b", re.I)
_ZGODA = re.compile(r"(?:(?:tak|zgoda|dobrze|ok|jasne|yes|agreed|approved)\b(?:[,.:]\s+)?"
                    r"|\w+(?: \d\d\.\d\d)? \d\d:\d\d[^:„(]{0,40}:\s*)", re.I)
_POCHWALA = re.compile(r"świetn|dobra robota|dziękuję|przyjęte|obejrzał|przeczytane|great (?:work|job)|thank", re.I)
_POLECENIE = re.compile(
    r"(?:^|[\s:,])(?:zrób|popraw|napraw|puść|uruchom|sprawdź|zmierz|zbuduj|dodaj|bierz|weź|przejdź|porównaj|przygotuj"
    r"|znajdź|dokończ|scal|napisz|pokaż|powtórz|przebuduj|zbadaj|odsuń|usuń|zamień|fix|run|check|build|test|review|add"
    r"|write|compare|find|finish|repeat)\b", re.I)
_SKROTOWIEC = re.compile(r"(?:^|\s|\()(?:ok|np|m\.in|tys|mln|min|godz|tzn|itp|e\.g|i\.e|approx)\.$", re.I)
_LINK_MD = re.compile(r"!?\[([^\]]*)\]\([^)\s]*\)")
_ADRES = re.compile(r"https?://[^\s<>\"'`\])|]+")
_POCZATEK_WIERSZA = re.compile(r"(?:#{1,6}\s+|>\s*|[-*+•]\s+(?:\[[ xX]\]\s+)?|\d{1,3}[.)]\s+)+")
_SCIEZKA = re.compile(r"(?:[a-z][a-z0-9+-]*://|~/|\.{1,2}/|/)[\w.@%+~-]+(?:/[\w.@%+~-]*)*"
                      r"|[\w.@%+~-]+(?:/[\w.@%+~-]+){2,}/?|[\w.@%+~-]+/[\w@%+~-]+\.[A-Za-z]\w{0,5}\b")
_ANSI = re.compile(r"\x1b(?:\[[0-?]*[ -/]*[@-~]|\][^\x07\x1b]*(?:\x07|\x1b\\)|.)")
_POSTEP = re.compile(r"\d\s?%|\d\s*/\s*\d|\d (?:z|of) \d")


# ------------------------------------------------------------------------------------------------ zwykły tekst
def _host(adres: str) -> str:
    return re.split(r"[/:?#]", adres.split("://", 1)[-1], maxsplit=1)[0]


def _bez_sciezek(tekst: str) -> str:
    """Sama nazwa zamiast ścieżki: „raport w ~/praca/x/RAPORT.md” to „raport w RAPORT.md”."""
    def nazwa(m: re.Match) -> str:
        cala, przed = m.group(), tekst[m.start() - 1:m.start()]
        # „/” w środku słowa albo daty („PL/EN”, „24/12”) nie zaczyna ścieżki
        if (cala.startswith("/") and przed.isalnum()) or not any(z.isalpha() for z in cala):
            return cala
        sciezka = cala.rstrip(".")                    # kropka po ścieżce kończy zdanie, a nie nazwę
        return sciezka.rstrip("/").rsplit("/", 1)[-1] + cala[len(sciezka):]
    return _SCIEZKA.sub(nazwa, tekst)


def zwykly_tekst(wiersz: str) -> str:
    """Wiersz bez znaków Markdownu; ze ścieżki zostaje nazwa pliku, a z adresu nazwa strony."""
    if m := _POCZATEK_WIERSZA.match(wiersz):
        wiersz = wiersz[m.end():]
    t = _LINK_MD.sub(r"\1", wiersz)

    def strona(m: re.Match) -> str:
        adres = m.group().rstrip(_KONIEC_ADRESU)
        return _host(adres) + m.group()[len(adres):]
    t = _ADRES.sub(strona, t)
    return " ".join(_bez_sciezek(re.sub(r"\*\*|__|[`*]", "", t)).split())


def linki(wynik: str) -> list[str]:
    out: list[str] = []
    for m in _ADRES.finditer(wynik):
        adres = m.group().rstrip(_KONIEC_ADRESU)
        host = _host(adres)
        if host and host not in ("localhost", "0.0.0.0") and not host.startswith("127.") and adres not in out:
            out.append(adres)
            if len(out) == LINKOW:
                break
    return out


def skrot_wyniku(wynik: str) -> str:
    out, kod = "", False
    for wiersz in map(str.strip, wynik.splitlines()):
        if wiersz.startswith(("```", "~~~")):
            kod = not kod
            continue
        if kod or wiersz.startswith("|") or not any(z.isalnum() for z in wiersz):
            continue
        t = zwykly_tekst(wiersz)
        if not t:
            continue
        if out:
            out += " " if out[-1] in ".!?:;,…" else ". "
        out += t
        if len(out) > SKROT_MAKS:
            break
    if len(out) <= SKROT_MAKS:
        return out
    konce = [m.end() for m in re.finditer(r"[.!?](?= )", out[:SKROT_MAKS + 1]) if SKROT_MIN <= m.end() <= SKROT_MAKS]
    return out[:konce[-1]] if konce else _na_slowie(out, SKROT_MAKS)


def _na_slowie(tekst: str, maks: int) -> str:
    return tekst[:maks].rsplit(" ", 1)[0].rstrip(",;: ") + "…"


# ------------------------------------------------------------------------------------------------ zlecenie
def _utnij(z: str) -> str:
    return z.rstrip(".;:") if len(z) <= OPIS_MAKS else _na_slowie(z, OPIS_MAKS)


def _z_duzej(z: str) -> str:
    z = z.lstrip(" :,").rstrip()
    return z[:1].upper() + z[1:]


def _rozdzialy(tekst: str) -> list[tuple[str, list[str]]]:
    out: list[tuple[str, list[str]]] = []
    for wiersz in filter(None, map(str.strip, tekst.splitlines())):
        if wiersz.startswith("#"):
            out.append((wiersz.lstrip("#").strip(), []))
        else:
            if not out:
                out.append(("", []))
            out[-1][1].append(wiersz)
    return out


def _zdania(wiersz: str) -> list[str]:
    """Zdania wiersza bez cytatów, nawiasów i znaczników, dość długie, żeby coś znaczyły."""
    w = _NAWIAS.sub("", zwykly_tekst(_CYTAT.sub("", wiersz)))
    konce = [m.end() for m in re.finditer(r"[.!?;](?= )", w) if not _SKROTOWIEC.search(w[:m.end()])]
    out, od = [], 0
    for i in [*konce, len(w)]:
        z, od = w[od:i].strip().rstrip(".;: "), i
        if len(z) >= ZNAKOW_ZDANIA:
            out.append(z)
    return out


def _zdanie(wiersze: list[str]) -> str:
    """Pierwsze zdanie, które mówi o robocie; zapowiedź cytatu albo listy dopiero, gdy nie ma nic innego."""
    for w in [*(_ZAPOWIEDZ.sub("", x) for x in wiersze), *wiersze]:
        z = next((z for z in _zdania(w) if not _NIE_CEL.match(z)), "")
        if z:
            return z
    return ""


def opis_zlecenia(task: str, context: str = "") -> str:
    zlecenie = _rozdzialy(task.strip().removeprefix("Complete assignment thoroughly:").strip())
    if zlecenie and zlecenie[0][0]:
        n = zwykly_tekst(_NAWIAS.sub("", zlecenie[0][0]))
        n = n[m.end():] if (m := _ETYKIETA.match(n)) else n
        if len(n.split()) >= SLOW_NAGLOWKA:
            return _utnij(n)
    # kontekst jest wspólny dla całej partii podagentów, więc dopiero po ich własnych rozdziałach
    for rozdzialy, wzor in ((zlecenie, _CEL), (zlecenie, _DALEJ), (_rozdzialy(context), _CEL)):
        z = next((z for n, w in rozdzialy if wzor.match(n) and (z := _zdanie(w))), "")
        if z:
            return _utnij(z)
    return _utnij(_zdanie(zlecenie[0][1])) if zlecenie and not zlecenie[0][0] else ""


def opis_dalszy(wiadomosc: str) -> str:
    for z in (z for w in wiadomosc.splitlines() for z in _zdania(w)):
        pilne = _PILNE.match(z)
        if pilne or _POLECENIE.search(z):
            return _utnij(_z_duzej(z[pilne.end():] if pilne else z))
    return ""


def opis_w_trakcie(wiadomosc: str) -> str:
    pytanie = _PYTANIE.search(wiadomosc[:200]) or "Main?progress" in wiadomosc
    if len(wiadomosc) < NOWA_ROBOTA or (pytanie and len(wiadomosc) < 2 * NOWA_ROBOTA):
        return ""
    if m := _ZGODA.match(wiadomosc):
        wiadomosc = wiadomosc[m.end():]
    zdania = [z for w in wiadomosc.splitlines() for z in _zdania(w) if not _POCHWALA.search(z)]
    # polecenie z początku wiadomości, a gdy stoi dalej (szczegół), jej pierwsze zdanie
    z = next((z for z in zdania[:2] if _POLECENIE.search(z)), zdania[0] if zdania else "")
    return _utnij(_z_duzej(z))


# ------------------------------------------------------------------------------------------------ log programu
def wiersze_logu(tekst: str) -> list[str]:
    return [next((x for x in reversed(w.split("\r")) if x.strip()), "").rstrip()
            for w in _ANSI.sub("", tekst).split("\n")]


def postep(wiersze: list[str]) -> str:
    """Inny wiersz logu to wyjście polecenia, a nie opis pracy (24.12: „UpdateHostKeys no” przy tunelu)."""
    ostatnie = [w for w in map(str.strip, wiersze) if any(z.isalnum() for z in w) and not w.startswith(("{", "[", '"'))]
    return next((w[:POSTEP_MAKS] for w in reversed(ostatnie[-3:]) if _POSTEP.search(w)), "")
