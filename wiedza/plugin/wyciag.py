"""Tekst wyciągu z rozmowy po polsku i po angielsku: nazwy sekcji i dopisków, rozpoznanie próśb do agenta i to, czy jedna
krótka wiadomość właściciela mówi fakt. Bez plików i bez modelu; wywołuje to wtyczka (`__init__.py`)."""
from __future__ import annotations

import re

# Zasady, decyzje, fakty, stan, otwarte, pliki: w tej kolejności stoją w poleceniu wyciągu. Czytamy zawsze obie wersje.
SEKCJE = (("Zasady właściciela", "Decyzje", "Fakty", "Stan na koniec", "Otwarte", "Pliki"),
          ("Owner's rules", "Decisions", "Facts", "State at the end", "Open", "Files"))
BEZ_CYTATU = (" (bez potwierdzonego cytatu właściciela)", " (no confirmed quote from the owner)")
NAGLOWEK = ("Wyciąg z rozmowy", "Conversation extract")
ROZMOWA = ("rozmowa", "conversation")
AUTORZY = {"WŁAŚCICIEL": "Owner", "OPERATOR": "Operator"}
PO_ANGIELSKU = (
    "\n\nJĘZYK WŁAŚCICIELA: ANGIELSKI. Treść punktów i tytuł pisz po angielsku. Cytat zostaje dosłowny, w języku, w którym "
    "padł, bez tłumaczenia. Zamiast polskich nagłówków i pól użyj dokładnie tych: „## Owner's rules”, „## Decisions”, "
    "„## Facts”, „## State at the end”, „## Open”, „## Files”, `| quote: “…”`, `| applies to: <this agent or everyone>`, "
    "`Title: …`; „zmienia wcześniejsze ustalenie: …” to „changes an earlier decision: …”, a „Brak ustaleń” to „No findings”.")
BRAK_USTALEN = re.compile(r"\W*(?:brak ustale[nń]|no findings)\b", re.I)
POLE_CYTATU = re.compile(r"\|\s*(?:cytat|quote):", re.I)
CYTAT = re.compile(r"\|\s*(?:cytat|quote):\s*(.*?)\s*(?:\|\s*(?:dotyczy|applies to):.*)?$", re.I)

# Słowa bez ogonków, które wolno powiedzieć przed prośbą, i początki próśb o tekst, radę, rachunek albo przypomnienie.
# „Zapisz”, „write down”, „remember” i „odpisz” niosą fakt albo decyzję, więc nie są prośbą.
_WSTEP = re.compile(
    r"(?:(?:jarvo|hej|czesc|prosze|teraz|to|a|i|ok|okay|dobra|mi|jeszcze|szybko|no|czy|mozesz|moglbys|moglabys|"
    r"hey|hi|hello|please|pls|plz|now|so|and|then|also|just|quickly|thanks|yes|yeah|(?:can|could|would|will) you|"
    r"i (?:need|want|would like) you to|go ahead and|help me)\W+)*")
_PROSBA = re.compile(
    r"(?:napisz|uloz|wymysl|podaj|przetlumacz|przelicz|policz|oblicz|zredaguj|sformuluj|stresc|streszcz|wygeneruj|"
    r"zaproponuj|wyjasnij|wytlumacz|opowiedz|przypomnij|napisac|ulozyc|wymyslic|podac|przetlumaczyc|przeliczyc|policzyc|"
    r"obliczyc|zredagowac|sformulowac|strescic|wygenerowac|zaproponowac|wyjasnic|wytlumaczyc|opowiedziec|przypomniec|"
    r"write|draft|compose|translate|convert|calculate|compute|work out|summari[sz]e|explain|describe|tell me|give me|"
    r"come up with|think of|make up|suggest|recommend|propose|generate|rewrite|rephrase|reword|proofread|brainstorm|"
    r"wyslij|wyslac|przygotuj|przygotowac|zrob|opublikuj|send|prepare|post|tell|remind me)\b(?! (?:is|was|(?:\w+ )?down)\b)")
_GODZINY = re.compile(r"\b(?:zamkniet\w*|otwart\w*|czynn\w*|closed|opens?|closes?|opening hours)\b")
_ZAPAMIETAJ = re.compile(r"^(?:zapisz|zapamietaj|remember|write down)\b")

MIN_ZNAKOW_Z_FAKTEM = 80      # tyle znaków jednej wiadomości, w której poza prośbą stoi fakt…
MIN_ZNAKOW_FAKTU = 25         # …czyli zdanie tej długości, a z liczbą („w wigilię do 13”) wystarcza krótsze
MIN_ZNAKOW_FAKTU_Z_LICZBA = 12


def zdania(tekst: str) -> list[str]:
    """Zdania ze znakiem, który je kończy; kropka w liczbie i w godzinie („13.30”) zdania nie kończy."""
    return [z.strip() for z in re.split(r"(?<=[!?;\n])|(?<=\.)(?=\s)", tekst) if z.strip()]


def prosba(lib, zdanie: str) -> bool:
    """Zdanie zaczyna się prośbą do agenta o treść: samo niczego nie ustala."""
    t = lib.bez_ogonkow(zdanie).lower().lstrip(" -*•\"'„“(")
    return bool(_PROSBA.match(t, _WSTEP.match(t).end()))


def fakt_i_prosba(lib, wiadomosc: str, min_faktu: int) -> tuple[bool, bool]:
    """(poza prośbą i pytaniem stoi zdanie co najmniej tej długości, wiadomość o coś prosi). Część zdania przed prośbą
    liczy się osobno, a to, co po niej, należy do prośby."""
    fakt = poprosil = False
    for z in zdania(wiadomosc):
        if z.endswith("?"):
            continue
        czesci = z.split(",")
        gdzie = next((i for i in range(len(czesci)) if prosba(lib, ",".join(czesci[i:]))), None)
        poprosil = poprosil or gdzie is not None
        reszta = ",".join(czesci[:gdzie]).strip()
        if gdzie == 0:
            # W poleceniu przekazania godzin fakt jest po „że”, a nie w samej prośbie o tekst.
            opis = re.split(r"\b(?:ze|that)\b", lib.bez_ogonkow(z).lower(), maxsplit=1)
            if (len(opis) == 2 and re.search(r"\b(?:e-?mail\w*|mail\w*|klient\w*|customers?)\b", opis[0])
                    and _GODZINY.search(opis[1]) and re.search(r"\d", opis[1])):
                fakt = True
        fakt = fakt or len(reszta) >= (MIN_ZNAKOW_FAKTU_Z_LICZBA if re.search(r"\d", reszta) else min_faktu)
    return fakt, poprosil


def mowi_fakt(lib, wiadomosc: str) -> bool:
    """Jedna krótka wiadomość warta wyciągu: „wigilia do 13, 25 i 26 zamknięte, napisz maila do klientów”. Agent zajęty
    prośbą sam takiego faktu nie zapisuje. Krótsze samodzielne ustalenia: godziny i jawna prośba o zapamiętanie."""
    fakt, poprosil = fakt_i_prosba(lib, wiadomosc, MIN_ZNAKOW_FAKTU)
    if not fakt:
        return False
    if poprosil or len(wiadomosc.strip()) >= MIN_ZNAKOW_Z_FAKTEM:
        return True
    t = lib.bez_ogonkow(wiadomosc).lower().strip()
    return bool(_ZAPAMIETAJ.match(t) or (_GODZINY.search(t) and re.search(r"\d", t)))


def numer_sekcji(naglowek: str) -> int | None:
    """Miejsce sekcji `## …` w SEKCJE, w dowolnym z dwóch języków."""
    n = naglowek.lstrip("#").strip(" :").replace("’", "'").lower()
    return next((i for j in SEKCJE for i, s in enumerate(j) if s.lower() == n), None)


def podziel(wyciag: str) -> list[list]:
    """[[nagłówek, linie]]; pierwsza para to tekst przed nagłówkami."""
    sekcje: list[list] = [["", []]]
    for linia in wyciag.splitlines():
        if linia.startswith("## "):
            sekcje.append([linia, []])
        else:
            sekcje[-1][1].append(linia)
    return sekcje


def w_jezyku(wyciag: str, en: bool) -> str:
    """Nagłówki znanych sekcji w języku właściciela: model potrafi pomieszać oba."""
    sekcje = podziel(wyciag)
    for s in sekcje:
        nr = numer_sekcji(s[0]) if s[0] else None
        if nr is not None:
            s[0] = f"## {SEKCJE[en][nr]}"
    return zloz(sekcje)


def zloz(sekcje: list[list]) -> str:
    return "\n".join(l for glowa, linie in sekcje for l in ([glowa] if glowa else []) + linie)


def dopisz(sekcje: list[list], numer: int, linie: list[str], en: bool) -> None:
    """Linie na koniec sekcji o tym numerze; brakująca powstaje na swoim miejscu."""
    if not linie:
        return
    s = next((s for s in sekcje if s[0] and numer_sekcji(s[0]) == numer), None)
    if s is None:
        i = next((i for i, x in enumerate(sekcje) if x[0] and (numer_sekcji(x[0]) or 0) > numer), len(sekcje))
        s = [f"## {SEKCJE[en][numer]}", []]
        sekcje.insert(i, s)
    k = len(s[1])
    while k and not s[1][k - 1].strip():          # przed pustymi liniami na końcu sekcji
        k -= 1
    s[1][k:k] = linie


def bez_sekretow(wyciag: str, poufne) -> str:
    """Wyciąg bez linii z hasłem albo kluczem: jedna taka linia nie zabiera reszty ustaleń. Klucz prywatny ma wiele
    linii, więc taki wyciąg przepada cały."""
    if "PRIVATE KEY" in wyciag:
        return ""
    return "\n".join(l for l in wyciag.splitlines() if not poufne(l))
