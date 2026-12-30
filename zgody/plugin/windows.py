"""Rozbiór kodu cmd i PowerShella dla strażnika kasowania i strażnika procesów (zgody/plugin/__init__.py).

`rozbierz_cmd` i `rozbierz_powershell` oddają te same proste polecenia co rozbiór powłoki: słowa złożone z części
(`u` bez cudzysłowu, `d` tekst ze zmiennymi, `s` dosłownie, `x` treść nieznana, `,` rozdzielacz listy), przekierowania
i łącznik. Typów powłoki ten moduł nie zna: `Polecenie` to zwykłe listy, a wtyczka robi z nich swoje słowa. Funkcje
o parametrach dostają argument wtyczki (`tekst`, `pokaz`, `plaski`) i zwracają go w nowej postaci.
"""
import re
from dataclasses import dataclass, field, replace
from typing import Any, List, Optional, Tuple

CMD, POWERSHELL = "cmd", "powershell"
PRZECINEK = "\ue003"              # przecinek rozdzielający cele; `,` w cudzysłowie zostaje zwykłym znakiem nazwy
MAX_NAWIASOW = 60                 # głębiej kod jest nieczytelny, zanim skończy się stos
Czesci = List[Tuple[str, str]]

# PowerShell przyjmuje też cudzysłowy drukarskie, wklejone z edytora tekstu
_APOSTROFY = "'\u2018\u2019\u201a\u201b"
_CUDZYSLOWY = "\"\u201c\u201d\u201e"
_KRESKI = "-\u2013\u2014\u2015"
_ZWYKLE_CMD = re.compile(r"[^\s%!\"^,;=@()|&<>]+")
_ZWYKLE_CMD_W_CUDZYSLOWIE = re.compile(r"[^%!\"\n]+")
_ZWYKLE_PS = re.compile(rf"[^\s`@$()#<>,={{}};|&{_APOSTROFY}{_CUDZYSLOWY}]+")
_ZWYKLE_PS_W_CUDZYSLOWIE = re.compile(rf"[^`$\n{_CUDZYSLOWY}]+")


class Nieczytelny(Exception):
    """Kod, którego nie rozbieramy (niezamknięty cudzysłów albo nawias)."""


@dataclass
class Polecenie:
    slowa: List[Czesci] = field(default_factory=list)
    przekierowania: List[Tuple[str, Czesci]] = field(default_factory=list)
    lacznik: str = ""
    do_zmiennej: bool = False                 # `$x = polecenie`: wynik nie idzie na ekran


def _surowe(slowo: Czesci) -> str:
    return "".join(t for _, t in slowo)


def nazwa_programu(nazwa: str) -> str:
    prog = re.split(r"[\\/]", nazwa)[-1].lower()
    for rozsz in (".exe", ".cmd", ".bat", ".com"):
        if prog.endswith(rozsz) and len(prog) > len(rozsz):
            return prog[: -len(rozsz)]
    return prog


class _Rozbior:
    def __init__(self, tekst: str) -> None:
        self.t, self.n = tekst, len(tekst)
        self.polecenia: List[Polecenie] = []
        self.biez = Polecenie()
        self.czesci: List[Tuple[str, List[str]]] = []
        self.w_slowie = False
        self.oczekuje: Optional[str] = None

    def dodaj(self, rodzaj: str, t: str) -> None:
        if self.czesci and self.czesci[-1][0] == rodzaj and rodzaj != "x":
            self.czesci[-1][1].append(t)
        else:
            self.czesci.append((rodzaj, [t]))
        self.w_slowie = True

    def zlozone(self) -> Czesci:
        czesci = [(r, "".join(k)) for r, k in self.czesci]
        # Obie powłoki Windows rozumieją ukośniki w ścieżkach profilu. Analiza bywa na innym systemie.
        for rodzaj, tekst in czesci:
            if not tekst:  # otwarcie cudzysłowu przed zmienną
                continue
            if tekst.startswith("~\\") or (rodzaj == "d" and tekst.startswith(("${USERPROFILE}", "${HOME}", "$HOME"))):
                return [(r, t.replace("\\", "/")) for r, t in czesci]
            break
        return czesci

    def zamknij_slowo(self) -> None:
        if not self.w_slowie:
            return
        slowo = self.zlozone()
        self.czesci, self.w_slowie = [], False
        if self.oczekuje is not None:
            self.biez.przekierowania.append((self.oczekuje, slowo))
            self.oczekuje = None
        else:
            self.biez.slowa.append(slowo)

    def zamknij_polecenie(self, lacznik: str) -> None:
        self.zamknij_slowo()
        if self.oczekuje is not None:
            raise Nieczytelny("przekierowanie bez celu")
        if self.biez.slowa or self.biez.przekierowania:
            self.biez.lacznik = lacznik
            self.polecenia.append(self.biez)
        self.biez = Polecenie()

    def przekierowanie(self, i: int, operatory: Tuple[str, ...]) -> int:
        """Przekierowanie od `i`, także z numerem strumienia (`2>`, `*>`)."""
        op = next(o for o in operatory if self.t.startswith(o, i))
        if len(self.czesci) == 1 and re.fullmatch(r"\*|[0-9]*", "".join(self.czesci[0][1])):
            self.czesci, self.w_slowie = [], False
        else:
            self.zamknij_slowo()
        if self.oczekuje is not None:
            raise Nieczytelny("dwa przekierowania")
        self.oczekuje = op
        return i + len(op)

    def lacznik(self, i: int) -> int:
        """`|`, `||`, `&&`, `&`. `&` przed nazwą programu w PowerShellu zamyka puste polecenie, które znika."""
        para = self.t[i:i + 2]
        lacznik = para if para in ("||", "&&") else "|" if para[0] == "|" else ";"
        self.zamknij_polecenie(lacznik)
        return i + (2 if len(lacznik) == 2 else 1)

    # ---------------------------------------------------------------------------------------------- cmd

    def cmd(self) -> List[Polecenie]:
        """W cmd cudzysłów to tylko `"`, znak specjalny osłania `^`, a pojedyncze `&` znaczy „potem”."""
        t, n, i, nawiasy, cudzyslow = self.t, self.n, 0, 0, False
        while i < n:
            zwykle = (_ZWYKLE_CMD_W_CUDZYSLOWIE if cudzyslow else _ZWYKLE_CMD).match(t, i)
            if zwykle:
                self.dodaj("s", zwykle.group())
                i = zwykle.end()
                continue
            c, nastepny = t[i], t[i + 1:i + 2]
            if c in "%!":
                koniec = _koniec_zmiennej_cmd(t, i)
                if koniec:
                    zmienna = t[i:koniec]
                    nazwa = zmienna[1:-1] if zmienna.endswith(c) else ""
                    if not nazwa or ":" in nazwa:
                        self.dodaj("x", zmienna)
                    else:                     # cmd nie rozróżnia wielkości liter w nazwach zmiennych
                        self.dodaj("d", "${" + nazwa.upper() + "}")
                    i = koniec
                    continue
            if c == '"':
                self.dodaj("d", "")
                cudzyslow = not cudzyslow
            elif c == "\n":                   # niezamknięty cudzysłów kończy się w cmd razem z linią
                cudzyslow = False
                self.zamknij_polecenie("\n")
            elif cudzyslow:
                self.dodaj("s", c)
            elif c == "^":
                if t.startswith("\r\n", i + 1):
                    i += 1
                if i + 1 < n and t[i + 1] != "\n":
                    self.dodaj("s", t[i + 1])
                i += 1
            elif c in " \t\r":
                self.zamknij_slowo()
            elif c in ",;=":
                self.dodaj(",", c)
            elif c == "@" and not self.w_slowie and (not self.biez.slowa or nastepny in (" ", "\t", "(")):
                pass                          # małpa tylko wyłącza wypisanie polecenia: `@ rd`, `do @(rd …)`
            elif c == "(" and not self.w_slowie:
                nawiasy += 1
                self.zamknij_polecenie(";")
            elif c == ")" and nawiasy:
                nawiasy -= 1
                self.zamknij_polecenie(";")
            elif c in "|&":
                i = self.lacznik(i)
                continue
            elif c in "<>":
                i = self.przekierowanie(i, (">>", ">&", ">", "<&", "<"))
                continue
            else:
                self.dodaj("s", c)
            i += 1
        self.zamknij_polecenie("")
        return self.polecenia

    # ---------------------------------------------------------------------------------------------- PowerShell

    def powershell(self, i: int = 0, nawiasy: int = 0) -> int:
        """Bloki `{ … }` i nawiasy oddają swoje polecenia na tę samą listę, w kolejności wykonania:
        `ForEach-Object { A } | B` to `ForEach-Object`, `A`, `B`, a `A (B)` to `B`, `A`. Czyta do końca tekstu albo do
        `)` zamykającego nawias (`nawiasy` > 0) i oddaje jego miejsce."""
        t, n = self.t, self.n
        while i < n:
            zwykle = _ZWYKLE_PS.match(t, i)
            if zwykle:
                self.dodaj("u", zwykle.group())
                i = zwykle.end()
                continue
            c, nastepny = t[i], t[i + 1:i + 2]
            if c == "`":
                if t.startswith(("`\n", "`\r\n"), i):
                    self.zamknij_slowo()
                    i += 3 if nastepny == "\r" else 2
                else:
                    i = self.grawis(i)
            elif c in _APOSTROFY:
                i = self.apostrofy(i + 1)
            elif c in _CUDZYSLOWY:
                i = self.cudzyslow(i + 1, False, nawiasy)
            elif c == "@" and not self.w_slowie and nastepny and nastepny in _APOSTROFY + _CUDZYSLOWY:
                i = self.blok_tekstu(i + 2, nawiasy)
            elif c == "@" and nastepny == "(":
                i = self.nawias(i, i + 1, nawiasy)
            elif c == "$":
                i = self.zmienna(i, nawiasy)
            elif c == "(":
                i = self.nawias(i, i, nawiasy)
            elif c == ")" and nawiasy:
                self.zamknij_polecenie(";")
                return i
            elif c == "#" and not self.w_slowie:
                j = t.find("\n", i)
                i = n if j < 0 else j
            elif c == "<" and nastepny == "#":
                j = t.find("#>", i)
                i = n if j < 0 else j + 2
            elif c in "{});\n":
                self.zamknij_polecenie(";")
                i += 1
            elif c.isspace():
                self.zamknij_slowo()
                i += 1
            elif c == ",":
                i = self.przecinek(i)
            elif c == "=" and self.przypisanie():
                i += 1
            elif c in "|&":
                i = self.lacznik(i)
            elif c == ">":
                i = self.przekierowanie(i, (">>", ">&", ">"))
            else:
                self.dodaj("u", c)
                i += 1
        if nawiasy:
            raise Nieczytelny("niezamknięty nawias")
        self.zamknij_polecenie("")
        return i

    def przecinek(self, i: int) -> int:
        """Lista `a, b` to jedno słowo, także ze spacją albo nową linią przy przecinku."""
        if not self.w_slowie and len(self.biez.slowa) > 1:
            self.czesci = [(r, [k]) for r, k in self.biez.slowa.pop()]
            self.w_slowie = True
        if self.w_slowie:
            self.dodaj(",", ",")
        i += 1
        while i < self.n and self.t[i].isspace():
            i += 1
        return i

    def przypisanie(self) -> bool:
        """`$x =`, `$x +=` i `[int]$x =` przed poleceniem: samo polecenie zaczyna się za znakiem równości."""
        pierwsze = self.biez.slowa[0] if self.biez.slowa else self.zlozone()
        if not pierwsze or not pierwsze[0][1].startswith(("$", "[")):
            return False
        self.biez, self.czesci, self.w_slowie = Polecenie(do_zmiennej=True), [], False
        return True

    def grawis(self, i: int) -> int:
        z = self.t[i + 1:i + 2]
        if z:
            self.dodaj("s", {"n": "\n", "r": "\r", "t": "\t"}.get(z, z))
        return i + 2

    def apostrofy(self, i: int) -> int:
        self.dodaj("s", "")
        while i < self.n:
            c = self.t[i]
            if c in _APOSTROFY:
                if self.t[i + 1:i + 2] == "" or self.t[i + 1] not in _APOSTROFY:
                    return i + 1
                i += 1
            self.dodaj("s", c)
            i += 1
        raise Nieczytelny("niezamknięty cudzysłów")

    def cudzyslow(self, i: int, blok: bool, nawiasy: int) -> int:
        """Napis w cudzysłowie od `i`; `blok` = `@"…"@`, który kończy się dopiero na początku linii."""
        self.dodaj("s", "")
        while i < self.n:
            zwykle = _ZWYKLE_PS_W_CUDZYSLOWIE.match(self.t, i)
            if zwykle:
                self.dodaj("s", zwykle.group())
                i = zwykle.end()
                continue
            c = self.t[i]
            if blok and self.t.startswith('\n"@', i):
                return i + 3
            if not blok and c in _CUDZYSLOWY:
                if self.t[i + 1:i + 2] == "" or self.t[i + 1] not in _CUDZYSLOWY:
                    return i + 1
                i += 1
            if c == "`":
                i = self.grawis(i)
            elif c == "$":
                i = self.zmienna(i, nawiasy)
            else:
                self.dodaj("s", c)
                i += 1
        raise Nieczytelny("niezamknięty cudzysłów")

    def blok_tekstu(self, i: int, nawiasy: int) -> int:
        """`@'…'@` i `@"…"@`: treść zaczyna się w następnej linii."""
        nowa = self.t.find("\n", i)
        if nowa >= 0 and self.t[i - 1] in _CUDZYSLOWY:
            return self.cudzyslow(nowa, True, nawiasy)
        koniec = self.t.find("\n'@", nowa) if nowa >= 0 else -1
        if koniec < 0:
            raise Nieczytelny("niezamknięty tekst @'…'@")
        self.dodaj("s", self.t[nowa:koniec])
        return koniec + 3

    def zmienna(self, i: int, nawiasy: int) -> int:
        """Zmienna albo `$( … )` od `i`. Znane są tylko katalog domowy i bieżący, reszta to nieznana treść."""
        z = self.t[i + 1:i + 2]
        if z == "(":
            return self.nawias(i, i + 1, nawiasy)
        if z == "{":
            koniec = self.t.find("}", i) + 1
            if not koniec:
                raise Nieczytelny("niezamknięte ${")
        elif z and z in "$?^":
            koniec = i + 2
        else:
            koniec = re.compile(r"[\w:]*").match(self.t, i + 1).end()
        zmienna = self.t[i:koniec]
        if zmienna == "$":
            self.dodaj("s", "$")
        elif zmienna.upper() in ("$HOME", "$PWD", "${HOME}", "${PWD}"):
            self.dodaj("d", zmienna.upper())
        elif zmienna.upper() in ("$ENV:USERPROFILE", "${ENV:USERPROFILE}"):
            self.dodaj("d", "${USERPROFILE}")
        else:
            self.dodaj("x", zmienna)
        return koniec

    def nawias(self, i: int, otwarcie: int, nawiasy: int) -> int:
        """Nawias od `otwarcie`: jego polecenia idą na listę przed bieżącym, a w słowie zostaje nieznana treść."""
        if nawiasy >= MAX_NAWIASOW:
            raise Nieczytelny("za dużo nawiasów w nawiasach")
        stan = self.biez, self.czesci, self.w_slowie, self.oczekuje
        self.biez = Polecenie(do_zmiennej=self.biez.do_zmiennej)
        self.czesci, self.w_slowie, self.oczekuje = [], False, None
        koniec = self.powershell(otwarcie + 1, nawiasy + 1) + 1
        self.biez, self.czesci, self.w_slowie, self.oczekuje = stan
        # `$p.Kill()` i `(Get-Process x).Kill()` to Stop-Process bez podanego celu
        if self.czesci and self.czesci[-1][0] == "u" and "".join(self.czesci[-1][1]).lower().endswith(".kill"):
            self.polecenia.append(Polecenie([[("u", "Stop-Process")]], [], ";"))
        self.dodaj("x", self.t[i:koniec])
        return koniec


# ------------------------------------------------------------------------------------------------ słowa cmd

_KASUJACE_CMD = frozenset({"rd", "rmdir", "del", "erase"})
_OPCJE_NA_KONCU = re.compile(r"(?i)(?://?(?:[sqfp]|a(?::[-rhsailo]+)?))+\Z")
_ZMIENNA_CMD = re.compile(r"(%|!)\w+\1|%\w+:[^%\n]*%|%%?(?:~\w+|\w(?!\w))")


def _koniec_zmiennej_cmd(t: str, i: int) -> int:
    """Koniec zmiennej od `i`: `%X%`, `%X:a=b%`, `!X!`, a z pętli `for` i parametrów `%i`, `%%~fi`, `%1`; 0 = to nie ona."""
    m = _ZMIENNA_CMD.match(t, i)
    return m.end() if m else 0


def _rozdziel_slowa(slowa: List[Czesci]) -> List[Czesci]:
    """Co znaczą `,`, `;` i `=` poza cudzysłowem, zależy od pierwszego znanego polecenia w wierszu: rozdzielają słowa
    (`rd;/s;/q;cel`), rozdzielają je oprócz `=` (`call;taskkill`) albo należą do słowa (`set X=a;b`, `dd of=x`)."""
    if not any(r == "," for s in slowa for r, _ in s):
        return slowa
    dzieli, warunek = "", False
    for slowo in slowa:
        kawalki, biez = [], []
        for r, k in slowo:
            if r == ",":
                kawalki.append("".join(biez))
                biez = []
            else:
                biez.append(k)
        koniec = False
        for kawalek in kawalki + ["".join(biez)]:
            nazwa = nazwa_programu(kawalek.lstrip("@").split("/", 1)[0])
            if nazwa in ("cd", "chdir", "pushd", "set", "powershell", "pwsh"):
                dzieli, koniec = "", True
            elif nazwa in _KASUJACE_CMD:
                dzieli, koniec = ",;=", True
            elif nazwa in ("if", "call", "do", "else", "for", "start", "cmd", "taskkill"):
                warunek = warunek or nazwa == "if"
                dzieli = ",;"
            if koniec:
                break
        if koniec:
            break
    nowe: List[Czesci] = []
    for slowo in slowa:
        czesci: Czesci = []
        for r, k in slowo:
            if r != ",":
                czesci.append((r, k))
            elif not any(z in dzieli for z in k) or (warunek and k == "=="):      # `if a==b rd …`
                czesci.append(("s", k))
            elif czesci:
                nowe.append(czesci)
                czesci = []
        if czesci:
            nowe.append(czesci)
    return nowe


def _utnij(slowo: Czesci, ile: int) -> Tuple[Czesci, Czesci]:
    """Pierwszych `ile` znaków słowa i reszta."""
    glowa: Czesci = []
    for i, (r, t) in enumerate(slowo):
        if len(t) > ile:
            return glowa + ([(r, t[:ile])] if ile else []), [(r, t[ile:])] + slowo[i + 1:]
        glowa.append((r, t))
        ile -= len(t)
    return glowa, []


def _rozdziel_opcje(slowa: List[Czesci]) -> List[Czesci]:
    """cmd zaczyna opcję od ukośnika także bez spacji: `rd/s/q x`, `taskkill/F`, a w `del` i `rd` też na końcu słowa
    (`C:\\dir/s/q`)."""
    if not slowa:
        return slowa
    pierwsze = _surowe(slowa[0])
    ile = pierwsze.find("/")
    prog = nazwa_programu(pierwsze if ile < 0 else pierwsze[:ile])
    kasuje = prog in _KASUJACE_CMD
    if ile >= 0 and (kasuje or prog in ("taskkill", "cmd", "powershell", "pwsh")):
        slowa = [*_utnij(slowa[0], ile), *slowa[1:]]
    if not kasuje:
        return slowa
    nowe: List[Czesci] = []
    for slowo in slowa:
        if len(slowo) > 1 and slowo[0][0] == "s" and _OPCJE_NA_KONCU.fullmatch(slowo[0][1]):
            nowe.append(slowo[:1])            # `/q"C:\dir"`: opcje przyklejone przed nazwą w cudzysłowie albo ze zmiennej
            slowo = slowo[1:]
        # opcja w cudzysłowie należy do nazwy, a po cudzysłowie zostaje pusta część `d`
        m = _OPCJE_NA_KONCU.search(slowo[-1][1]) if slowo and slowo[-1][0] == "s" else None
        dlugosc = sum(len(t) for _, t in slowo)
        if m and 0 < len(m.group()) < dlugosc:
            nowe += _utnij(slowo, dlugosc - len(m.group()))
        else:
            nowe.append(slowo)
    return nowe


def _bez_przedrostkow(slowa: List[Czesci]) -> List[Czesci]:
    """Zdejmuje to, co w cmd stoi przed poleceniem: `@`, `call`, `start`, `else`, `do`, `if … ` z warunkiem i nagłówek
    `for`. `cd..`, `cd\\x` i `cd/d x` rozdziela na polecenie i jego cel."""
    while slowa:
        if slowa[0] and slowa[0][0][1].startswith("@"):               # `do @rd`
            r, t = slowa[0][0]
            slowa = [[(r, t[1:]), *slowa[0][1:]], *slowa[1:]]
        pierwsze = _surowe(slowa[0]).lower()
        if pierwsze in ("call", "else", "do"):
            ile = 1
        elif pierwsze == "start":
            ile = _opcje_start(slowa)
        elif pierwsze == "if":
            ile = _warunek(slowa)
        elif pierwsze == "for":
            ile = len(slowa)
        else:
            break
        slowa = slowa[ile:]
    if slowa:
        m = re.fullmatch(r"(?is)(cd|chdir)([/\\.].*)", _surowe(slowa[0]))
        if m:
            slowa = [[("s", m.group(1))], [("s", m.group(2))], *slowa[1:]]
    return slowa


def _opcje_start(slowa: List[Czesci]) -> int:
    """Ile słów zajmuje `start` z opcjami i tytułem w cudzysłowie, w dowolnej kolejności: `start /wait "" program`."""
    i, tytul = 1, False
    while i < len(slowa):
        t = _surowe(slowa[i]).lower()
        if t.startswith("/"):
            i += 2 if t in ("/d", "/node", "/affinity") else 1
        elif not tytul and slowa[i] and slowa[i][0][0] == "d":
            tytul = True
            i += 1
        else:
            break
    return i


def _warunek(slowa: List[Czesci]) -> int:
    """Ile słów zajmuje `if` z warunkiem: `if /i not exist plik`, `if defined X`, `if a==b`, `if %X% equ 1`."""
    def slowo(i: int) -> str:                 # pusty cudzysłów to też strona porównania: `if "%X%"=="" polecenie`
        return "".join('""' if r == "d" and not t else t.lower() for r, t in slowa[i]) if i < len(slowa) else ""

    i = 1
    while slowo(i) in ("/i", "not"):
        i += 1
    lewa, prawa = slowo(i), slowo(i + 1)
    if lewa in ("exist", "errorlevel", "defined", "cmdextversion"):
        return i + 2
    if "==" in lewa and not lewa.endswith("=="):
        return i + 1
    if lewa.endswith("==") or (prawa.startswith("==") and len(prawa) > 2):
        return i + 2
    return i + 3


def rozbierz_cmd(tekst: str) -> List[Polecenie]:
    polecenia = _Rozbior(tekst).cmd()
    for p in polecenia:
        p.slowa = _rozdziel_opcje(_bez_przedrostkow(_rozdziel_slowa(p.slowa)))
        p.przekierowania = [(op, [("s" if r == "," else r, t) for r, t in cel]) for op, cel in p.przekierowania]
    return polecenia


def rozbierz_powershell(tekst: str) -> List[Polecenie]:
    r = _Rozbior(tekst)
    r.powershell()
    return r.polecenia


# ------------------------------------------------------------------------------------------------ opcje i parametry

# parametry poleceń PowerShella z wartością w następnym słowie, która nie jest celem; nieznany parametr niczego nie
# zabiera: słowo po nim liczy się jako cel
Z_WARTOSCIA = ("filter", "include", "exclude", "credential", "stream", "erroraction", "ea", "errorvariable", "ev",
               "warningaction", "wa", "warningvariable", "wv", "informationaction", "infa", "informationvariable", "iv",
               "progressaction", "proga", "outvariable", "ov", "outbuffer", "ob", "pipelinevariable", "pv")
REMOVE_ITEM = ("recurse", "force", "path", "literalpath", "lp")            # `lp` = `LiteralPath`
_PRZELACZNIKI_POWERSHELLA = ("noprofile", "nologo", "noexit", "noninteractive", "interactive", "sta", "mta", "login",
                             "help")


def skrot(parametr: str, nazwy: Tuple[str, ...]) -> bool:
    """PowerShell przyjmuje parametr skrócony do początku nazwy (`-Rec`, `-Fo`)."""
    return any(n.startswith(parametr) for n in nazwy)


def parametr(a: Any) -> Optional[Tuple[str, Any]]:
    """Parametr PowerShella małymi literami, bez kreski, i wartość po dwukropku (`-Name:jarvo`, `-Recurse:$true`).
    Słowo ze zmienną (`-Path:$x`) nie ma znanego tekstu, ale nazwę parametru widać w jego zapisie."""
    zapis = a.pokaz if a.tekst is None else a.tekst
    if not zapis or zapis[0] not in _KRESKI:
        return None
    nazwa, dwukropek, wartosc = zapis[1:].partition(":")
    if not nazwa or (a.tekst is None and (not dwukropek or not nazwa.isalnum())):
        return None
    if not wartosc:
        return nazwa.lower(), None
    pokaz = a.pokaz.partition(":")[2] or a.pokaz
    return nazwa.lower(), replace(a, tekst=None if a.tekst is None else wartosc, pokaz=pokaz)


def wartosc_opcji(po_dwukropku: Any, argi: List[Any], i: int) -> Tuple[Any, int]:
    """Wartość opcji i miejsce, od którego czytać dalej: stoi po dwukropku albo w następnym słowie."""
    if po_dwukropku is not None:
        return po_dwukropku, i
    return (argi[i] if i < len(argi) else None), i + 1


def przelacznik(po_dwukropku: Any) -> Optional[bool]:
    """Stan przełącznika (`-Recurse`, `-Recurse:$false`); None = wartości nie widać."""
    if po_dwukropku is None:
        return True
    return {"$true": True, "1": True, "$false": False, "0": False}.get(po_dwukropku.pokaz.lower())


def opcje_cmd(a: Any) -> List[Tuple[str, Any]]:
    """Opcje cmd z jednego słowa, małymi literami i bez ukośników, z wartością po dwukropku: `/F`, `/IM:jarvo.exe`,
    sklejone `/s/q`, a w Git Bashu `//F`. Ścieżka Uniksa też się tak dzieli: nazwy ocenia wołający."""
    t = a.pokaz if a.plaski is None else a.plaski
    if not t.startswith("/"):
        return []
    wynik = []
    for o in filter(None, t.split("/")):
        nazwa, _, wartosc = o.partition(":")
        wynik.append((nazwa.lower(), replace(a, tekst=None if a.tekst is None else wartosc, pokaz=wartosc)
                      if wartosc else None))
    return wynik


def opcja_kasowania(o: str, sklejona: bool) -> bool:
    """Czy to opcja `del` albo `rd`; `sklejona` = jedna z kilku w słowie (`/f/ah/q`), bo samo `/ala` może być ścieżką."""
    return o in ("s", "q", "f", "p", "a") or (sklejona and re.fullmatch(r"a[arhsilo-]*", o) is not None)


def program_z_opcjami(nazwa: str, wzor: Any) -> Optional[Tuple[str, Any]]:
    """Program cmd i przyklejone do niego opcje: `rd/s/q`, `taskkill/F`. Ścieżka w rodzaju `del/skrypt.sh` to nie to.
    `wzor` to dowolny argument wtyczki: opcje wracają w tej samej postaci."""
    ile = nazwa.find("/")
    if ile < 0:
        return None
    a = replace(wzor, tekst=nazwa[ile:], pokaz=nazwa[ile:])
    opcje = [o for o, _ in opcje_cmd(a)]
    prog = nazwa_programu(nazwa[:ile])
    if prog in _KASUJACE_CMD:
        znane = all(opcja_kasowania(o, True) for o in opcje)
    elif prog == "taskkill":
        znane = all(o in ("f", "t", "im", "pid", "fi", "s", "u", "p") for o in opcje)
    else:
        znane = prog in ("cmd", "powershell", "pwsh") and bool(opcje) and opcje[-1] in ("c", "k", "r")
    return (nazwa[:ile], a) if znane else None


def kod_po_opcji_cmd(a: Any) -> Optional[Tuple[Any]]:
    """`/c`, `/k` albo `/r` wśród opcji cmd, także sklejonych (`/s/c`), i kod przyklejony do tej opcji (`/crd`) w krotce;
    None = to nie ta opcja."""
    t = a.pokaz if a.tekst is None else a.tekst
    m = re.match(r"(?is)/+(?:[^/ckr][^/]*/+)*[ckr](.*)", t)
    if not m:
        return None
    kod = m.group(1)
    return (replace(a, tekst=None if a.tekst is None else kod, pokaz=kod) if kod else None,)


def parametr_powershella(a: Any) -> Optional[Tuple[str, Any]]:
    """Parametr programu PowerShell: `-c`, `-Command:kod`, a także `/c` i w Git Bashu `//c`."""
    p = parametr(a)
    if p:
        return p
    z_kreska = lambda t: re.sub(r"^//?", "-", t)                                 # noqa: E731
    if not a.pokaz.startswith("/"):
        return None
    p = parametr(replace(a, tekst=None if a.tekst is None else z_kreska(a.tekst), pokaz=z_kreska(a.pokaz)))
    return p if p and p[0].isalnum() else None


def przelacznik_programu(o: str) -> bool:
    """Opcja programu PowerShell bez wartości w następnym słowie."""
    return skrot(o, _PRZELACZNIKI_POWERSHELLA)


def kod_z_base64(t: str) -> Optional[str]:
    """Kod z `-EncodedCommand`: base64 tekstu UTF-16LE, także bez końcowych `=`."""
    import base64
    import binascii
    t = "".join(t.split()).rstrip("=")
    try:
        return base64.b64decode(t + "=" * (-len(t) % 4), validate=True).decode("utf-16-le")
    except (binascii.Error, ValueError):
        return None


def przejscie(jezyk: str, prog: str, argi: List[Any]) -> Tuple[str, List[Any]]:
    """Zmiana katalogu z cmd i PowerShella zapisana jak w powłoce: `cd`, `pushd` albo `popd` z samym celem."""
    ps = jezyk == POWERSHELL
    if prog in ("cd", "chdir") or (ps and prog in ("sl", "set-location")):
        nazwa = "cd"
    elif prog == "pushd" or (ps and prog == "push-location"):
        nazwa = "pushd"
    elif prog == "popd" or (ps and prog == "pop-location"):
        nazwa = "popd"
    elif prog == "set" and not ps:
        nazwa = "set"
    else:
        return prog, argi
    if not ps:
        # `cd /d C:\Moje pliki` i `set X=a b`: spacje bez cudzysłowu należą do wartości
        argi = [a for a in argi if a.pokaz.lower() != "/d"]
        if len(argi) > 1:
            znane = all(a.tekst is not None for a in argi)
            argi = [replace(argi[0], tekst=" ".join(a.tekst for a in argi) if znane else None,
                            pokaz=" ".join(a.pokaz for a in argi))]
        if nazwa == "set" and argi and argi[0].tekst and "=" in argi[0].tekst:
            zmienna, _, wartosc = argi[0].tekst.partition("=")
            argi = [replace(argi[0], tekst=f"{zmienna.upper()}={wartosc}")]
        return nazwa, argi
    cel, i = None, 0
    while i < len(argi):
        a = argi[i]
        i += 1
        p = parametr(a)
        if p is None:
            cel = a
        elif skrot(p[0], ("path", "literalpath", "lp")):
            cel, i = wartosc_opcji(p[1], argi, i)
        elif p[1] is None and ("stackname".startswith(p[0]) or skrot(p[0], Z_WARTOSCIA)):
            i += 1
    return nazwa, [] if cel is None else [cel]


# ------------------------------------------------------------------------------------------------ procesy

# źródło listy procesów i nazwa Jarva albo Hermesa w tym samym potoku co ono, także w bloku `{ … }`
_NASZ = r"\b(?:jarvo|hermes)"
_ZRODLO = r"(?i)(?:^|[\s;|&({=])(?:%s|[\"'`]?tasklist)\b"
_GRANICE_POTOKU = re.compile(r"[|`,][ \t\r]*\n|\n[ \t]*\||[;{}\n]")
_NASZ_RE = re.compile("(?i)" + _NASZ)
_WSZYSTKIE = re.compile(r"(?i)\s*(?:[\"']?\*[\"']?\s*)?\|\s*(?:(?:foreach(?:-object)?\b|%)\s*\{\s*)?"
                         r"(?:(?:stop-process|spps|kill)\b|\$_\.kill\s*\()")
_NAPIS = r"[\"'][^\"'\\/\s]*"
_LISTA = rf"[@(\s]*(?:{_NAPIS}[\"']\s*,\s*)*(?:{_NAPIS})?{_NASZ}"
_POROWNANIE = re.compile(rf"(?i)\s-[ic]?(?:eq|like|match|contains|in)(?=\s)(?:{_LISTA}|\s+[\w*.,-]*?{_NASZ})"
                         rf"|(?:=|\sin\s){_LISTA}")
_ZRODLA = {"": re.compile(_ZRODLO % "(?:get-process|gps)"), CMD: re.compile(_ZRODLO % "(?:get-process|gps)"),
           POWERSHELL: re.compile(_ZRODLO % "(?:get-process|gps|ps)")}


def _koniec_potoku(kod: str, od: int) -> int:
    """Średnik lub nowy wiersz poza blokami kończy potok. Nie wracaj na początek przy kolejnych zagnieżdżeniach."""
    poziom = 0
    for znak in _GRANICE_POTOKU.finditer(kod, od):
        if znak[0] == "{":
            poziom += 1
        elif len(znak[0]) > 1:
            continue
        elif not poziom:
            return znak.start()
        elif znak[0] == "}":
            poziom -= 1
    return len(kod)


def slad_listy_procesow(kod: str, jezyk: str) -> Optional[str]:
    """Ślad Jarva albo Hermesa w poleceniu, w którym `Stop-Process` albo `taskkill` nie ma widocznego celu:
    - nazwa w tym samym potoku co lista procesów (`Get-Process`, `tasklist`), także w bloku `{ … }`;
    - wszystkie procesy naraz (`Get-Process | Stop-Process`);
    - w kodzie cmd i PowerShella także nazwa, z którą coś jest porównywane albo która trafia do zmiennej
      (`-eq "jarvo"`, `$n = "jarvo"`). W bashu `APP="jarvo-web"` nic o zabijanym procesie nie mówi.
    Sama ścieżka albo osobne polecenie z `jarvo` nie liczy się. `ps` to `Get-Process` tylko w PowerShellu."""
    i = 0
    while True:                               # jeden przebieg: dalsze źródło w tym samym potoku nic nowego nie wnosi
        m = _ZRODLA[jezyk].search(kod, i)
        if not m:
            break
        wszystkie = _WSZYSTKIE.match(kod, m.end())
        if wszystkie:
            return kod[m.start():wszystkie.end()].strip()
        koniec = _koniec_potoku(kod, m.end())
        nasz = _NASZ_RE.search(kod, m.end(), koniec)
        if nasz:
            return kod[m.start():nasz.end()].strip()
        i = m.end()
        dalej = _ZRODLA[jezyk].search(kod, i, koniec)
        while dalej:                          # `Get-Process a | …; Get-Process | Stop-Process` liczy się osobno
            wszystkie = _WSZYSTKIE.match(kod, dalej.end())
            if wszystkie:
                return kod[dalej.start():wszystkie.end()].strip()
            i = dalej.end()
            dalej = _ZRODLA[jezyk].search(kod, i, koniec)
        i = max(i, koniec)
    m = _POROWNANIE.search(kod) if jezyk else None
    return m.group().strip() if m else None


_GET_PROCESS = re.compile(r"(?i)(?:\bget-process\b|[('`\"]gps\b)")


def slad_get_process(polecenie: str) -> Optional[str]:
    """`powershell "(Get-Process jarvo).Id" | xargs kill`: PID-y dla programu z Uniksa."""
    i = 0
    while m := _GET_PROCESS.search(polecenie, i):
        i = _koniec_potoku(polecenie, m.end())
        nasz = _NASZ_RE.search(polecenie, m.end(), i)
        if nasz:
            return polecenie[m.start():nasz.end()]
    return None


def chronione_pidy(procesy: List[Tuple[int, int, str]], ja: int) -> set:
    """PID-y Jarva i Hermesa z listy (pid, rodzic, program): `jarvo.exe`, `hermes.exe`, Python uruchomiony przez nie
    (brama, pracownik karty) i przodkowie procesu `ja`. Windows oddaje numer zakończonego rodzica nowemu procesowi,
    więc łańcuch rodziców może wrócić do siebie: każdy PID oglądamy raz."""
    po_pid = {pid: (rodzic, nazwa_programu(exe)) for pid, rodzic, exe in procesy}
    nasz = lambda p: p in po_pid and po_pid[p][1].startswith(("jarvo", "hermes"))        # noqa: E731
    python = lambda p: p in po_pid and po_pid[p][1].startswith("python")                 # noqa: E731
    wynik = {p for p, (rodzic, _) in po_pid.items() if nasz(p) or (python(p) and nasz(rodzic))}
    pid, odwiedzone = ja, set()
    while pid in po_pid and pid not in odwiedzone and (pid == ja or nasz(pid) or python(pid)):
        odwiedzone.add(pid)
        pid = po_pid[pid][0]
    return wynik | odwiedzone


def procesy() -> List[Tuple[int, int, str]]:
    """(pid, pid rodzica, plik .exe) z migawki CreateToolhelp32Snapshot, jak jarvo/nadzorca.py. Tylko Windows."""
    import ctypes
    from ctypes import wintypes as w

    class Wpis(ctypes.Structure):
        _fields_ = [("dwSize", w.DWORD), ("cntUsage", w.DWORD), ("th32ProcessID", w.DWORD),
                    ("th32DefaultHeapID", ctypes.c_size_t), ("th32ModuleID", w.DWORD), ("cntThreads", w.DWORD),
                    ("th32ParentProcessID", w.DWORD), ("pcPriClassBase", w.LONG), ("dwFlags", w.DWORD),
                    ("szExeFile", w.WCHAR * 260)]

    k32 = ctypes.WinDLL("kernel32", use_last_error=True)
    for nazwa, wynik, argumenty in (("CreateToolhelp32Snapshot", w.HANDLE, [w.DWORD, w.DWORD]),
                                    ("Process32FirstW", w.BOOL, [w.HANDLE, ctypes.POINTER(Wpis)]),
                                    ("Process32NextW", w.BOOL, [w.HANDLE, ctypes.POINTER(Wpis)]),
                                    ("CloseHandle", w.BOOL, [w.HANDLE])):
        funkcja = getattr(k32, nazwa)
        funkcja.restype, funkcja.argtypes = wynik, argumenty
    migawka = k32.CreateToolhelp32Snapshot(0x2, 0)                                  # TH32CS_SNAPPROCESS
    if migawka in (None, ctypes.c_void_p(-1).value):
        raise ctypes.WinError(ctypes.get_last_error())
    lista: List[Tuple[int, int, str]] = []
    try:
        wpis = Wpis()
        wpis.dwSize = ctypes.sizeof(Wpis)
        jest = k32.Process32FirstW(migawka, ctypes.byref(wpis))
        while jest:
            lista.append((wpis.th32ProcessID, wpis.th32ParentProcessID, wpis.szExeFile))
            jest = k32.Process32NextW(migawka, ctypes.byref(wpis))
    finally:
        k32.CloseHandle(migawka)
    return lista
