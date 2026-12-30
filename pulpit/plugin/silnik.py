#!/usr/bin/env python3
"""Silnik pulpitu (wtyczka jarvo-pulpit, docs/PULPIT.md): ekran X11 serwera (`:0`) dla narzędzia `pulpit` agentów.

Działa Pythonem Hermesa jako jego proces potomny: jedno polecenie JSON w wierszu na wejściu, jedna odpowiedź JSON
w wierszu na wyjściu. Pamięta numery elementów z ostatniego `zobacz`, więc trwa tyle co rozmowa wtyczki. Gdk, Wnck
i AT-SPI bierze z bibliotek systemu przez biblioteki.py, bez pakietu Pythona `gi`, a JPEG zapisuje Pillow Hermesa.

  zrzut       Gdk (okno główne X11) → Pillow: pomniejszenie do SZER_OBRAZU, ramki i numery elementów, JPEG,
  elementy    AT-SPI aktywnego okna (i otwartych menu tego programu): przycięta lista elementów z numerami,
  wejście     XTEST przez ctypes (libX11, libXtst): ruch, klik, przewijanie, przeciąganie, klawisze, pisanie
              (znak spoza układu, np. polska litera, dostaje własny wolny klawisz, plan w klasie Pisanie),
  okna        Wnck: lista, aktywacja, zamknięcie, nowe okno uruchomionego programu,
  paragon     po każdym działaniu: zmiana ekranu (miniatura przed i po), aktywne okno, nowe i zamknięte okna, fokus.

Współrzędne: jedna przestrzeń, obraz całego ekranu pomniejszony do SZER_OBRAZU (1920×1080 → 1280×720); agent czyta
x,y z obrazu albo z listy elementów i tak samo je podaje, silnik przelicza na piksele ekranu.

Twarde zasady (infra/komputer/zasady.py, te same co Komputer Jarva): kliknięcie przycisku płatności i pisanie w pole
karty albo numeru karty wymagają przejścia do Komputera Jarva z rozpoznanym sklepem,
sekret w tekście zawsze odmowa; bez terminali, okna uruchamiania poleceń, menedżera zadań i okna Komputera Jarva
(tam działa narzędzie `komputer`), bez skrótów, które wylogowują, blokują ekran albo otwierają terminal.
"""
from __future__ import annotations

import base64
import contextlib
import ctypes
import io
import json
import os
import re
import subprocess
import sys
import time
from pathlib import Path
from typing import Any, Callable, Dict, Iterator, List, Optional, Sequence, Tuple

TU = Path(__file__).resolve().parent
SZER_OBRAZU = 1280
JAKOSC = 72
DOMYSLNIE_ELEMENTOW = 60
MAKS_ELEMENTOW = 200
MAKS_WEZLOW = 4000            # węzłów AT-SPI na jedno przejście (LibreOffice i GIMP mają ich tysiące)
CZAS_DRZEWA = 2.5             # s na jedno przejście drzewa
MAKS_DZIECI = 300             # dzieci jednego węzła (listy plików, tabele)
MINIATURA = (320, 180)        # miniatura ekranu do paragonu (zmiana przed i po działaniu)
PROG_ZMIANY = 0.0003          # ułamek pikseli miniatury: mniej to „bez widocznej zmiany” (kilka wpisanych liter to więcej)

ROLE = {
    "push button": "przycisk", "button": "przycisk", "toggle button": "przełącznik", "check box": "pole wyboru",
    "radio button": "opcja", "menu item": "pozycja menu", "check menu item": "pozycja menu",
    "radio menu item": "pozycja menu", "menu": "menu", "combo box": "lista rozwijana", "text": "pole tekstu",
    "entry": "pole", "password text": "pole hasła", "spin button": "pole liczby", "slider": "suwak", "link": "link",
    "list item": "element listy", "page tab": "zakładka", "tree item": "element drzewa", "table cell": "komórka",
    "icon": "ikona", "push button menu": "przycisk", "split button": "przycisk", "toggle": "przełącznik",
    "label": "napis", "heading": "nagłówek", "status bar": "pasek stanu", "alert": "komunikat",
    "dialog": "okno dialogowe", "document text": "dokument", "document frame": "dokument", "canvas": "płótno",
}
DZIALANIE = frozenset({"push button", "button", "toggle button", "check box", "radio button", "menu item", "check menu item",
                       "radio menu item", "menu", "combo box", "text", "entry", "password text", "spin button",
                       "slider", "link", "list item", "page tab", "tree item", "icon", "push button menu",
                       "split button", "table cell", "canvas", "document text"})
OPIS = frozenset({"label", "heading", "status bar", "alert"})
POLA = frozenset({"text", "entry", "password text", "spin button", "combo box", "document text"})
ROLE_PRZYCISKOW = frozenset({"push button", "button", "link", "menu item", "check menu item", "radio menu item",
                             "toggle button", "push button menu", "split button"})

# okna, w których pulpit nie działa: terminale i uruchamianie poleceń (ominęłyby zgody terminala), menedżer zadań
TERMINALE = re.compile(r"(?i)(terminal|xterm|konsole|kitty|alacritty|tilix|terminator|wezterm|foot|urxvt|"
                       r"xfrun|appfinder|taskmanager|gnome-system-monitor)")
OKNA_AWARII = re.compile(r"(?i)apport")   # okno zgłoszenia awarii Ubuntu („Ubuntu”), zabiera fokus
SKROTY_ZAKAZANE = frozenset({
    ("alt", "f2"), ("alt", "f3"), ("super", "r"), ("ctrl", "alt", "t"), ("super", "t"),
    ("ctrl", "alt", "delete"), ("ctrl", "alt", "backspace"), ("ctrl", "alt", "escape"), ("ctrl", "alt", "l"),
    ("super", "l"), ("ctrl", "shift", "escape"), ("super", "p"), ("alt", "super", "s"),
})
MODY = {"ctrl": "Control_L", "control": "Control_L", "ctl": "Control_L", "alt": "Alt_L", "shift": "Shift_L",
        "super": "Super_L", "win": "Super_L", "meta": "Super_L"}
KLAWISZE = {"enter": "Return", "return": "Return", "esc": "Escape", "escape": "Escape", "tab": "Tab",
            "spacja": "space", "space": "space", "bs": "BackSpace", "backspace": "BackSpace", "del": "Delete",
            "delete": "Delete", "ins": "Insert", "insert": "Insert", "gora": "Up", "góra": "Up", "up": "Up",
            "dol": "Down", "dół": "Down", "down": "Down", "lewo": "Left", "left": "Left", "prawo": "Right",
            "right": "Right", "home": "Home", "end": "End", "pgup": "Prior", "pageup": "Prior", "page_up": "Prior",
            "pgdn": "Next", "pagedown": "Next", "page_down": "Next", "plus": "plus", "minus": "minus",
            "menu": "Menu", "print": "Print"}
PROGRAMY = {          # nazwa dla agenta → polecenie (kdenlive i inkscape: plik z manifestu, ścieżkę podaje wtyczka)
    "gimp": ["gimp"], "libreoffice": ["libreoffice"], "calc": ["libreoffice", "--calc"],
    "writer": ["libreoffice", "--writer"], "impress": ["libreoffice", "--impress"], "draw": ["libreoffice", "--draw"],
    "mousepad": ["mousepad"], "thunar": ["thunar"], "ristretto": ["ristretto"], "parole": ["parole"],
    "firefox": ["firefox", "--new-window"], "przegladarka": ["firefox", "--new-window"],
}
ZEWNETRZNE = ("kdenlive", "inkscape")
OTOCZENIE_A11Y = {"QT_LINUX_ACCESSIBILITY_ALWAYS_ON": "1", "QT_ACCESSIBILITY": "1", "GNOME_ACCESSIBILITY": "1",
                  "ACCESSIBILITY_ENABLED": "1", "SAL_USE_VCLPLUGIN": "gtk3"}
# tyle najdłużej pracuje jedna akcja, a tyle cała paczka `kroki`: mniej niż limity wtyczki (CZASY), z zapasem na
# paragon, bo po limicie wtyczka zamyka silnik w połowie roboty i nie wiadomo, ile zrobił
CZAS_AKCJI = 240.0
CZAS_PACZKI = 360.0


class Odmowa(Exception):
    """Twarda zasada albo zły argument: nic nie zrobione."""


class Przerwane(Exception):
    """Akcja stanęła w połowie; komunikat mówi, ile zrobiła."""


# ------------------------------------------------------------------------------------------- zasady (czyste)

def _modul(nazwa: str, *sciezki: Path):
    import importlib.util
    for p in sciezki:
        if p.is_file():
            spec = importlib.util.spec_from_file_location(nazwa, p)
            m = importlib.util.module_from_spec(spec)
            sys.modules[nazwa] = m
            spec.loader.exec_module(m)
            return m
    raise RuntimeError(f"brak {nazwa}: wtyczka pulpitu bez twardych zasad nie działa")


ZASADY = _modul("jarvo_pulpit_zasady", TU / "zasady.py", TU.parent.parent / "infra" / "komputer" / "zasady.py")
BIBLIOTEKI = _modul("jarvo_pulpit_biblioteki", TU / "biblioteki.py")


def sprawdz_klik(el: Optional[dict]) -> None:
    """Drzewo pulpitu nie potwierdza domeny sprzedawcy ani zamówienia."""
    w = ZASADY.przycisk_wrazliwy(el)
    if w:
        raise Odmowa(f"płatność („{w[0][:60]}”): pulpit nie potwierdza sklepu i kwoty. Użyj Komputera Jarva.")


def sprawdz_pisanie(tekst: str, pole: Optional[dict]) -> None:
    if ZASADY.SEKRETY.search(tekst):
        raise Odmowa("w tekście jest klucz albo token: sekretów nie wpisujesz na ekranie")
    sprawdz_klik(pole)
    powod = ZASADY.pole_platnosci(pole) if pole else None
    if powod or ZASADY.numery_kart(tekst):
        raise Odmowa(f"dane karty ({powod or 'numer karty w tekście'}): użyj Komputera Jarva z rozpoznanym sklepem")


def pisz_czesciami(tekst: str, fokus: Callable[[], Optional[dict]], znaki: Callable[[str], None],
                   klawisz: Callable[[str, int], None]) -> None:
    """Pisze `tekst` kawałkami: zwykłe znaki przez `znaki`, a Enter i Tab przez `klawisz` (nazwa, ile znaków tekstu to
    zajmuje). Enter przechodzi tę samą kontrolę co osobny klawisz, a znaki po Enterze albo Tabie kontrolę pola,
    w którym naprawdę wylądują: pole sprawdzone przed pisaniem to już nie to samo pole."""
    po_klawiszu = False
    for m in re.finditer(r"\r\n|[\n\r\t]|[^\n\r\t]+", tekst):         # koniec linii Windows to jeden Enter
        kawalek = m[0]
        if kawalek[0] in "\n\r\t":
            if kawalek != "\t":
                sprawdz_klik(fokus())
            klawisz("Tab" if kawalek == "\t" else "Return", len(kawalek))
            po_klawiszu = True
        else:
            if po_klawiszu:
                sprawdz_pisanie(kawalek, fokus())
            znaki(kawalek)
            po_klawiszu = False


def _dopisany(mapa: Sequence[int]) -> int:
    """Znak, który `Pisanie` (także w poprzednim procesie silnika) dopisało do wolnego klawisza: ten sam na obu
    pierwszych poziomach; 0 = zwykły klawisz układu. Spacja ma tak w wielu układach, a znaki powyżej Unicode to klawisze
    specjalne (głośność, jasność), więc ich nie bierzemy."""
    ks = mapa[0] if len(mapa) > 1 and mapa[0] == mapa[1] else 0
    znak = 0x21 <= ks <= 0x7E or 0xA0 <= ks <= 0xFF or 0x01000000 < ks <= 0x0110FFFF
    return ks if znak and all(k in (0, ks) for k in mapa) else 0


def plan_pisania(znaki: Sequence[int], mapa: Sequence[Sequence[int]], kmin: int
                 ) -> List[Tuple[int, List[Tuple[int, int]], Dict[int, int]]]:
    """Porcje tekstu: (ile znaków, [(kod klawisza, znak X) do dopisania przed porcją], {znak X: kod klawisza}).
    `znaki` = znak X spoza układu albo 0, `mapa` = znaczenia klawiszy od `kmin`. Program czyta mapę klawiszy później,
    niż dostaje klawisz, więc w całej porcji każdy znak ma własny kod, a kod zmienia znaczenie tylko między porcjami."""
    stan = {kmin + i: 0 for i in range(len(mapa) - 1, -1, -1) if not any(mapa[i])}
    stan.update({kmin + i: ks for i, m in enumerate(mapa) if (ks := _dopisany(m))})
    if not stan:                                       # pełny układ: ostatni klawisz, oddawany po pisaniu
        stan[kmin + max(0, len(mapa) - 1)] = 0
    porcje, od = [], 0
    while od < len(znaki):
        potrzebne: Dict[int, None] = {}
        ile = 0
        for ks in znaki[od:]:
            if ks and ks not in potrzebne:
                if len(potrzebne) == len(stan):
                    break
                potrzebne[ks] = None
            ile += 1
        kody: Dict[int, int] = {}
        for kod, z in stan.items():
            if z in potrzebne:
                kody.setdefault(z, kod)
        zajete = set(kody.values())
        wolne = iter(sorted((k for k in stan if k not in zajete), key=lambda k: stan[k] != 0))   # najpierw puste
        przypisz = []
        for ks in potrzebne:
            if ks not in kody:
                kody[ks] = kod = next(wolne)
                stan[kod] = ks
                przypisz.append((kod, ks))
        porcje.append((ile, przypisz, kody))
        od += ile
    return porcje


ODCZYT_MAPY_S = 1.0
ZMIANA_MAPY_S = 0.3


class Pisanie:
    """Pisanie całego tekstu jednym planem, choć `pisz_czesciami` podaje go kawałkami: klawisz litery z pierwszego
    wiersza nie zmienia znaczenia przy drugim, zanim program go odczyta. Liczy, ile znaków już wyszło, i staje o
    `koniec` (time.monotonic)."""

    def __init__(self, tekst: str, mapa: Sequence[Sequence[int]], kmin: int, koniec: float,
                 kod: Callable[[str], Tuple[int, bool]]) -> None:
        zwykle = [z for z in tekst if z not in "\n\r\t"]
        self.uklad = {z: kod(z) for z in set(zwykle) if z.isascii()}
        spoza = [0 if self.uklad.get(z, (0,))[0] else _keysym(z) for z in zwykle]
        self._dalsze = iter(plan_pisania(spoza, mapa, kmin))
        self._zostalo, self._kody = 0, {}
        self.wyszlo, self.razem, self.koniec = 0, len(tekst), koniec

    def znak(self, z: str, zmien: Callable[[List[Tuple[int, int]], bool, float], None]) -> Tuple[int, bool]:
        """(kod klawisza, czy z Shiftem) następnego znaku; `zmien` dostaje nowe znaczenia klawiszy i to, czy coś już
        wyszło oraz termin zakończenia."""
        self._czas()
        if not self._zostalo:
            self._zostalo, przypisz, self._kody = next(self._dalsze)
            if przypisz:
                koszt = ZMIANA_MAPY_S + (ODCZYT_MAPY_S if self.wyszlo else 0)
                if time.monotonic() + koszt >= self.koniec:
                    raise Przerwane("zabrakło czasu")
                zmien(przypisz, self.wyszlo > 0, self.koniec)
        self._zostalo -= 1
        kod = self._kody.get(_keysym(z))
        return (kod, False) if kod else self.uklad[z]

    def _czas(self) -> None:
        if time.monotonic() >= self.koniec:
            raise Przerwane("zabrakło czasu")

    def wyslano(self, znakow: int = 1) -> None:
        """Dopiero po emisji do X11; Enter z CRLF zużywa dwa znaki tekstu wejściowego."""
        self.wyszlo += znakow

    def ile(self) -> str:
        return f"wpisane {self.wyszlo} z {self.razem} znaków"


def skrot(kombinacja: str) -> Tuple[List[str], List[str]]:
    """'ctrl+shift+s' → (modyfikatory X, klawisz X); Odmowa przy nieznanym albo zakazanym skrócie."""
    czesci = [c.strip() for c in re.split(r"\+(?!$)", kombinacja.strip()) if c.strip()]
    if not czesci:
        raise Odmowa("klawisz: podaj np. Return, ctrl+s, alt+F4")
    mody, reszta = [], []
    for c in czesci:
        (mody if c.lower() in MODY else reszta).append(c)
    if len(reszta) > 1:
        raise Odmowa(f"klawisz „{kombinacja}”: jeden klawisz z modyfikatorami (np. ctrl+shift+s)")
    norm = tuple(sorted({"control": "ctrl", "ctl": "ctrl", "win": "super", "meta": "super"}.get(m.lower(), m.lower())
                        for m in mody) + [r.lower() for r in reszta])
    for zakaz in SKROTY_ZAKAZANE:
        if tuple(sorted(zakaz[:-1])) + (zakaz[-1],) == norm:
            raise Odmowa(f"skrót {kombinacja} wylogowuje, blokuje ekran albo otwiera terminal: nie na pulpicie")
    klawisz = reszta[0] if reszta else ""
    if klawisz:
        k = klawisz.lower()
        if k in KLAWISZE:
            klawisz = KLAWISZE[k]
        elif re.fullmatch(r"f([1-9]|1[0-2])", k):
            klawisz = k.upper()
    return [MODY[m.lower()] for m in mody], ([klawisz] if klawisz else [])


def rola_pl(rola: str) -> str:
    return ROLE.get(rola, rola)


def linia_elementu(e: dict) -> str:
    """`[12] przycisk „Zapisz” = „wartość” (fokus) @640,360`"""
    s = f"[{e['n']}] {rola_pl(e['rola'])}"
    if e.get("nazwa"):
        s += f" „{e['nazwa']}”"
    if e.get("wartosc") not in (None, ""):
        s += f" = „{e['wartosc']}”"
    if e.get("stany"):
        s += f" ({', '.join(e['stany'])})"
    return s + f" @{e['x']},{e['y']}"


def zmiana(a: Optional[bytes], b: Optional[bytes]) -> float:
    """Ułamek pikseli miniatury, które się zmieniły (0..1)."""
    if not a or not b or len(a) != len(b):
        return 1.0 if (a or b) else 0.0
    return sum(1 for x, y in zip(a, b) if abs(x - y) > 16) / len(a)


def _napis(t: str, n: int = 60) -> str:
    t = " ".join(str(t or "").split())
    return t if len(t) <= n else t[: n - 1] + "…"


# ------------------------------------------------------------------------------------------- X11: XTEST przez ctypes

class X:
    def __init__(self, ekran: str) -> None:
        self.x11 = BIBLIOTEKI.otworz("libX11.so.6")
        self.xt = BIBLIOTEKI.otworz("libXtst.so.6")
        v = ctypes.c_void_p
        self.x11.XOpenDisplay.restype = v
        self.x11.XOpenDisplay.argtypes = [ctypes.c_char_p]
        self.x11.XStringToKeysym.restype = ctypes.c_ulong
        self.x11.XStringToKeysym.argtypes = [ctypes.c_char_p]
        self.x11.XKeysymToKeycode.restype = ctypes.c_ubyte
        self.x11.XKeysymToKeycode.argtypes = [v, ctypes.c_ulong]
        self.x11.XGetKeyboardMapping.restype = ctypes.POINTER(ctypes.c_ulong)
        self.x11.XGetKeyboardMapping.argtypes = [v, ctypes.c_ubyte, ctypes.c_int, ctypes.POINTER(ctypes.c_int)]
        self.x11.XChangeKeyboardMapping.argtypes = [v, ctypes.c_int, ctypes.c_int, ctypes.POINTER(ctypes.c_ulong),
                                                    ctypes.c_int]
        self.x11.XDisplayKeycodes.argtypes = [v, ctypes.POINTER(ctypes.c_int), ctypes.POINTER(ctypes.c_int)]
        self.x11.XSync.argtypes = [v, ctypes.c_int]
        self.x11.XGrabServer.argtypes = [v]
        self.x11.XUngrabServer.argtypes = [v]
        okno = ctypes.c_ulong
        self.x11.XGetInputFocus.argtypes = [v, ctypes.POINTER(okno), ctypes.POINTER(ctypes.c_int)]
        self.x11.XQueryTree.argtypes = [v, okno, ctypes.POINTER(okno), ctypes.POINTER(okno),
                                        ctypes.POINTER(ctypes.POINTER(okno)), ctypes.POINTER(ctypes.c_uint)]
        self.x11.XFree.argtypes = [v]
        for f in ("XTestFakeMotionEvent", "XTestFakeButtonEvent", "XTestFakeKeyEvent"):
            getattr(self.xt, f).argtypes = ([v, ctypes.c_int, ctypes.c_int, ctypes.c_int, ctypes.c_ulong]
                                            if f == "XTestFakeMotionEvent" else
                                            [v, ctypes.c_uint, ctypes.c_int, ctypes.c_ulong])
        self.xt.XTestQueryExtension.argtypes = [v] + [ctypes.POINTER(ctypes.c_int)] * 4
        self.d = self.x11.XOpenDisplay(ekran.encode())
        if not self.d:
            raise RuntimeError(f"nie ma dostępu do ekranu {ekran} (X11)")
        a = [ctypes.c_int() for _ in range(4)]
        if not self.xt.XTestQueryExtension(self.d, *[ctypes.byref(x) for x in a]):
            raise RuntimeError(f"ekran {ekran} nie ma rozszerzenia XTEST")
        lo, hi = ctypes.c_int(), ctypes.c_int()
        self.x11.XDisplayKeycodes(self.d, ctypes.byref(lo), ctypes.byref(hi))
        self.kmin, self.kmax = lo.value, hi.value

    def sync(self) -> None:
        self.x11.XSync(self.d, 0)

    def _mapy(self, kod: int, ile: int) -> List[List[int]]:
        """Znaki X na poziomach kolejnych `ile` klawiszy od `kod`."""
        n = ctypes.c_int()
        p = self.x11.XGetKeyboardMapping(self.d, kod, ile, ctypes.byref(n))
        try:
            return [p[i * n.value:(i + 1) * n.value] for i in range(ile)]
        finally:
            self.x11.XFree(p)

    def _znaczenie(self, kod: int, znaki: Sequence[int]) -> None:
        self.x11.XChangeKeyboardMapping(self.d, kod, len(znaki), (ctypes.c_ulong * len(znaki))(*znaki), 1)

    def ruch(self, x: int, y: int) -> None:
        self.xt.XTestFakeMotionEvent(self.d, -1, int(x), int(y), 0)
        self.sync()

    def przycisk(self, nr: int, wcisniety: bool) -> None:
        self.xt.XTestFakeButtonEvent(self.d, nr, 1 if wcisniety else 0, 0)
        self.sync()

    def klik(self, x: int, y: int, nr: int = 1, razy: int = 1) -> None:
        self.ruch(x, y)
        time.sleep(0.03)
        for _ in range(razy):
            self.przycisk(nr, True)
            self.przycisk(nr, False)
            time.sleep(0.07)

    def przewin(self, kierunek: str, ile: int) -> None:
        nr = {"gora": 4, "dol": 5, "lewo": 6, "prawo": 7}[kierunek]
        for _ in range(ile):
            self.przycisk(nr, True)
            self.przycisk(nr, False)
            time.sleep(0.02)

    def przeciagnij(self, a: Tuple[int, int], b: Tuple[int, int], nr: int = 1) -> None:
        self.ruch(*a)
        time.sleep(0.05)
        self.przycisk(nr, True)
        kroki = 12
        for i in range(1, kroki + 1):
            self.ruch(a[0] + (b[0] - a[0]) * i // kroki, a[1] + (b[1] - a[1]) * i // kroki)
            time.sleep(0.025)
        time.sleep(0.05)
        self.przycisk(nr, False)

    def _kod(self, nazwa: str) -> Tuple[int, bool]:
        """(keycode, czy z shiftem) dla nazwy klawisza X albo jednego znaku; (0, False) gdy brak w układzie."""
        ks = self.x11.XStringToKeysym(nazwa.encode()) if len(nazwa) > 1 else _keysym(nazwa)
        if not ks and len(nazwa) == 1:
            ks = _keysym(nazwa)
        kod = self.x11.XKeysymToKeycode(self.d, ks) if ks else 0
        if not kod:
            return 0, False
        mapa = self._mapy(kod, 1)[0]
        if mapa and mapa[0] == ks:
            return kod, False
        if len(mapa) > 1 and mapa[1] == ks:
            return kod, True
        if len(nazwa) > 1:
            return kod, False
        low = _keysym(nazwa.lower())
        return (kod, nazwa != nazwa.lower()) if mapa and mapa[0] == low else (0, False)

    def fokus_x(self) -> int:
        okno, powrot = ctypes.c_ulong(), ctypes.c_int()
        self.x11.XGetInputFocus(self.d, ctypes.byref(okno), ctypes.byref(powrot))
        return okno.value

    def _ma_fokus(self, cel: int) -> bool:
        """X11 może dać fokus potomkowi okna zarządzanego przez menedżer okien."""
        okno = self.fokus_x()
        while okno > 1:                       # ani None, ani PointerRoot nie wskazuje pewnego odbiorcy
            if okno == cel:
                return True
            korzen, rodzic = ctypes.c_ulong(), ctypes.c_ulong()
            dzieci, ile = ctypes.POINTER(ctypes.c_ulong)(), ctypes.c_uint()
            if not self.x11.XQueryTree(self.d, okno, ctypes.byref(korzen), ctypes.byref(rodzic),
                                       ctypes.byref(dzieci), ctypes.byref(ile)):
                break
            if dzieci:
                self.x11.XFree(dzieci)
            if rodzic.value == korzen.value:
                break
            okno = rodzic.value
        return False

    def _wyslij(self, kody: Sequence[int], cel: int, koniec: float) -> None:
        # Inny klient nie może zmienić fokusu między odczytem a XTEST. W sekcji wyłącznie to połączenie X11:
        # żadnego AT-SPI, Wnck, czekania na aplikację ani przerwy między znakami.
        try:
            self.x11.XGrabServer(self.d)
            if not self._ma_fokus(cel):
                raise Odmowa("okno docelowe nie ma fokusu klawiatury: zrób zobacz")
            if time.monotonic() >= koniec:
                raise Przerwane("zabrakło czasu")
            for k in kody:
                self.xt.XTestFakeKeyEvent(self.d, k, 1, 0)
            for k in reversed(kody):
                self.xt.XTestFakeKeyEvent(self.d, k, 0, 0)
        finally:
            self.x11.XUngrabServer(self.d)
            self.sync()

    def klawisz(self, mody: List[str], klawisz: List[str], cel: int, koniec: float) -> None:
        kody = []
        for m in mody:
            kody.append(self._kod(m)[0])
        if klawisz:
            k, shift = self._kod(klawisz[0])
            if not k:
                raise Odmowa(f"nieznany klawisz: {klawisz[0]}")
            if shift and "Shift_L" not in mody:
                kody.append(self._kod("Shift_L")[0])
            kody.append(k)
        if not all(kody):
            raise Odmowa("nieznany modyfikator")
        self._wyslij(kody, cel, koniec)
        time.sleep(0.03)

    @contextlib.contextmanager
    def pisanie(self, tekst: str, koniec: float) -> Iterator[Pisanie]:
        """Plan klawiszy dla `tekst`. Litery zostają na swoich klawiszach także po pisaniu, bo program czyta mapę
        później, niż dostaje klawisz; wraca tylko klawisz układu, gdy wolnego nie było."""
        mapy = self._mapy(self.kmin, self.kmax - self.kmin + 1)
        ostatni = mapy[-1]
        try:
            yield Pisanie(tekst, mapy, self.kmin, koniec, self._kod)
        finally:
            if any(ostatni) and not _dopisany(ostatni) and self._mapy(self.kmax, 1)[0] != ostatni:
                time.sleep(ODCZYT_MAPY_S)
                self._znaczenie(self.kmax, ostatni)
                self.sync()

    def _zmien_znaczenia(self, przypisz: List[Tuple[int, int]], pisane: bool, koniec: float) -> None:
        if pisane:                           # programy kończą poprzednią porcję, zanim jej kody zmienią znaczenie
            time.sleep(ODCZYT_MAPY_S)
            if time.monotonic() + ZMIANA_MAPY_S >= koniec:
                raise Przerwane("zabrakło czasu")
        for kod, ks in przypisz:
            self._znaczenie(kod, (ks, ks))
        self.sync()
        time.sleep(ZMIANA_MAPY_S)

    def pisz(self, kawalek: str, plan: Pisanie, cel: int, pilnuj_pola: Callable[[], None]) -> None:
        """Pisze kawałek tekstu, dla którego powstał `plan`."""
        shift = self._kod("Shift_L")[0]
        for z in kawalek:
            kod, sh = plan.znak(z, self._zmien_znaczenia)
            pilnuj_pola()
            self._wyslij((shift, kod) if sh else (kod,), cel, plan.koniec)
            plan.wyslano()
            time.sleep(0.012)


def _keysym(z: str) -> int:
    o = ord(z)
    return o if 0x20 <= o <= 0x7E or 0xA0 <= o <= 0xFF else 0x01000000 + o


def appimage(sciezka: str) -> bool:
    """AppImage typu 2 (znacznik `AI\\x02` po nagłówku ELF), także bez rozszerzenia w nazwie."""
    try:
        with open(sciezka, "rb") as f:
            return f.read(11)[8:11] == b"AI\x02"
    except OSError:
        return False


# ------------------------------------------------------------------------------------------- ekran: Gdk, Wnck, AT-SPI

class Pulpit:
    def __init__(self, ekran: str) -> None:
        os.environ["DISPLAY"] = ekran
        self.gdk = BIBLIOTEKI.Ekran(ekran)
        self.ekran = ekran
        self.x = X(ekran)
        self.w, self.h = self.gdk.rozmiar()
        self.skala = max(1.0, self.w / SZER_OBRAZU)
        self.wnck = BIBLIOTEKI.Okna()
        self.elementy: Dict[int, dict] = {}
        with contextlib.suppress(BIBLIOTEKI.BladBiblioteki):  # GTK i tak daje drzewo; Qt i Firefox mogą nie dać
            BIBLIOTEKI.wlacz_dostepnosc()

    # ---- współrzędne
    def na_ekran(self, x: float, y: float) -> Tuple[int, int]:
        sx, sy = int(round(x * self.skala)), int(round(y * self.skala))
        if not (0 <= sx < self.w and 0 <= sy < self.h):
            raise Odmowa(f"punkt {x},{y} poza ekranem (obraz {self.szer_obr()}×{self.wys_obr()})")
        return sx, sy

    def na_obraz(self, x: float, y: float) -> Tuple[int, int]:
        return int(round(x / self.skala)), int(round(y / self.skala))

    def szer_obr(self) -> int:
        return int(round(self.w / self.skala))

    def wys_obr(self) -> int:
        return int(round(self.h / self.skala))

    # ---- okna
    def _okna(self) -> list:
        self.wnck.odswiez()
        return self.wnck.lista()

    def okno_opis(self, w) -> dict:
        x, y, ww, hh = w.get_geometry()
        ox, oy = self.na_obraz(x, y)
        return {"id": f"{w.get_xid():#x}", "tytul": w.get_name() or "", "program": w.get_class_group_name() or "",
                "pid": w.get_pid(), "x": ox, "y": oy, "szer": int(ww / self.skala), "wys": int(hh / self.skala),
                "aktywne": bool(w.is_active()), "zminimalizowane": bool(w.is_minimized())}

    def aktywne(self):
        self.wnck.odswiez()
        return self.wnck.aktywne()

    def zakazane(self, w) -> Optional[str]:
        if w is None:
            return None
        klasa = f"{w.get_class_group_name() or ''} {w.get_class_instance_name() or ''}"
        if TERMINALE.search(klasa):
            return f"okno „{_napis(w.get_name(), 40)}” to terminal albo uruchamianie poleceń: polecenia dajesz narzędziem terminal"
        try:
            cmd = Path(f"/proc/{w.get_pid()}/cmdline").read_bytes()
        except OSError:
            cmd = b""
        if b"komputer/profil" in cmd:                # --user-data-dir Komputera (Chrome właściciela ma inny profil)
            return "to okno Komputera Jarva: strony w nim obsługujesz narzędziem komputer"
        return None

    def okno_w_punkcie(self, sx: int, sy: int):
        for w in reversed(self._okna()):
            if w.is_minimized():
                continue
            x, y, ww, hh = w.get_geometry()
            if x <= sx < x + ww and y <= sy < y + hh:
                return w
        return None

    def znajdz_okno(self, wzor: str):
        wzor = str(wzor or "").strip()
        if not wzor:
            raise Odmowa("podaj `okno`: fragment tytułu albo id z akcji okna")
        okna = self._okna()
        for w in okna:
            if f"{w.get_xid():#x}" == wzor.lower():
                return w
        pasuje = [w for w in okna if wzor.lower() in (w.get_name() or "").lower()]
        if not pasuje:
            raise Odmowa(f"nie ma okna z „{wzor}” w tytule; akcja okna pokaże listę")
        return pasuje[-1]                   # najwyżej położone

    def czas_x(self) -> int:
        return self.gdk.czas()

    def aktywuj(self, w) -> None:
        if w.is_minimized():
            w.unminimize(self.czas_x())
        w.activate(self.czas_x())
        for _ in range(15):
            time.sleep(0.05)
            if self.aktywne() and self.aktywne().get_xid() == w.get_xid():
                return

    # ---- obraz
    def _obraz(self, x=0, y=0, w=None, h=None):
        from PIL import Image
        dane, tryb, szer, wys, wiersz = self.gdk.zrzut(x, y, w or self.w, h or self.h)
        return Image.frombytes(tryb, (szer, wys), dane, "raw", tryb, wiersz).convert("RGB")

    def miniatura(self) -> bytes:
        from PIL import Image
        return self._obraz().resize(MINIATURA, Image.BILINEAR).convert("L").tobytes()

    def zrzut(self, elementy: List[dict], obszar: Optional[List[int]] = None, numery: bool = True) -> Tuple[str, int, int]:
        """JPEG base64 całego ekranu (albo obszaru w przestrzeni obrazu, w pełnej rozdzielczości) z numerami."""
        from PIL import Image, ImageDraw, ImageFont
        if obszar:
            ox, oy = self.na_ekran(obszar[0], obszar[1])
            ex = min(self.w, int((obszar[0] + obszar[2]) * self.skala))
            ey = min(self.h, int((obszar[1] + obszar[3]) * self.skala))
            if ex - ox < 8 or ey - oy < 8:
                raise Odmowa("obszar: za mały (x, y, szerokość, wysokość w pikselach obrazu)")
            im = self._obraz(ox, oy, ex - ox, ey - oy)
            skala = 1.0 if im.width <= SZER_OBRAZU else im.width / SZER_OBRAZU
            if skala > 1:
                im = im.resize((SZER_OBRAZU, int(im.height / skala)), Image.LANCZOS)
            przesun = (ox, oy)
        else:
            im = self._obraz().resize((self.szer_obr(), self.wys_obr()), Image.LANCZOS)
            skala, przesun = self.skala, (0, 0)
        if numery and elementy:
            rys = ImageDraw.Draw(im)
            try:
                font = ImageFont.load_default(size=12)
            except TypeError:
                font = ImageFont.load_default()
            for e in elementy:
                b = e["_ekran"]
                x0, y0 = (b[0] - przesun[0]) / skala, (b[1] - przesun[1]) / skala
                x1, y1 = (b[0] + b[2] - przesun[0]) / skala, (b[1] + b[3] - przesun[1]) / skala
                if x1 < 0 or y1 < 0 or x0 > im.width or y0 > im.height:
                    continue
                rys.rectangle([x0, y0, x1, y1], outline=(230, 30, 60), width=1)
                t = str(e["n"])
                tw = int(rys.textlength(t, font=font)) + 4
                lx, ly = max(0, x0), max(0, y0 - 13 if y0 >= 13 else y0)
                rys.rectangle([lx, ly, lx + tw, ly + 13], fill=(230, 30, 60))
                rys.text((lx + 2, ly), t, fill=(255, 255, 255), font=font)
        buf = io.BytesIO()
        im.save(buf, "JPEG", quality=JAKOSC, optimize=True)
        return base64.b64encode(buf.getvalue()).decode(), im.width, im.height

    # ---- AT-SPI
    def _aplikacja(self, pid: int):
        d = BIBLIOTEKI.programy()
        for i in range(d.get_child_count()):
            a = d.get_child_at_index(i)
            try:
                if a is not None and a.get_process_id() == pid:
                    return a
            except Exception:  # noqa: BLE001
                continue
        return None

    def _ramka(self, acc) -> Optional[Tuple[int, int, int, int]]:
        try:
            x, y, w, h = acc.ramka()
        except Exception:  # noqa: BLE001
            return None
        return (x, y, w, h) if w > 1 and h > 1 and x + w > 0 and y + h > 0 and x < self.w and y < self.h else None

    def okna_aplikacji(self, w) -> list:
        """Okna AT-SPI programu aktywnego okna: to aktywne (albo o tym tytule) i otwarte menu."""
        app = self._aplikacja(w.get_pid()) if w is not None else None
        if app is None:
            return []
        tytul = (w.get_name() or "").strip()
        glowne, menu, inne = [], [], []
        for i in range(min(app.get_child_count(), 50)):
            c = app.get_child_at_index(i)
            if c is None:
                continue
            try:
                st = c.stany()
                rola = c.get_role_name()
            except Exception:  # noqa: BLE001
                continue
            if "active" in st or (tytul and (c.get_name() or "").strip() == tytul):
                glowne.append(c)
            elif rola in ("menu", "popup menu", "window", "tool tip") and "showing" in st:
                menu.append(c)
            elif "showing" in st:
                inne.append(c)
        return menu + (glowne or inne)

    def drzewo(self, w, maks: int) -> List[dict]:
        start, wezly = time.monotonic(), 0
        wynik: List[dict] = []
        opisy: List[dict] = []
        stos = list(reversed(self.okna_aplikacji(w)))
        while stos and wezly < MAKS_WEZLOW and time.monotonic() - start < CZAS_DRZEWA:
            acc = stos.pop()
            wezly += 1
            try:
                st = acc.stany()
                rola = acc.get_role_name()
            except Exception:  # noqa: BLE001
                continue
            if "showing" not in st or "defunct" in st:
                continue
            ramka = self._ramka(acc)
            if ramka and (rola in DZIALANIE or rola in OPIS):
                e = self._element(acc, rola, st, ramka)
                if e and (rola in DZIALANIE or e.get("nazwa")):
                    (wynik if rola in DZIALANIE else opisy).append(e)
            try:
                n = acc.get_child_count()
            except Exception:  # noqa: BLE001
                n = 0
            if rola == "combo box" and "expanded" not in st:
                n = 0                          # zamknięta lista rozwijana: pozycje są ukryte
            dzieci = []
            for i in range(min(n, MAKS_DZIECI)):
                try:
                    c = acc.get_child_at_index(i)
                except Exception:  # noqa: BLE001
                    c = None
                if c is not None:
                    dzieci.append(c)
            stos.extend(reversed(dzieci))
        # najpierw działania, potem napisy, ale w kolejności czytania (góra → dół, lewo → prawo)
        wybrane = wynik[:maks]
        wybrane += opisy[: max(0, min(len(opisy), maks - len(wybrane), maks // 3))]
        wybrane.sort(key=lambda e: (e["_ekran"][1] // 12, e["_ekran"][0]))
        for i, e in enumerate(wybrane, 1):
            e["n"] = i
        self._ucieto = len(wynik) + len(opisy) - len(wybrane)
        self._wezly = wezly
        return wybrane

    def _element(self, acc, rola: str, st: set, ramka) -> Optional[dict]:
        try:
            nazwa = acc.get_name() or ""
        except Exception:  # noqa: BLE001
            nazwa = ""
        if not nazwa and rola in ("label", "heading", "status bar", "alert", "table cell"):
            nazwa = self._tekst(acc, 80)
        cx, cy = self.na_obraz(ramka[0] + ramka[2] / 2, ramka[1] + ramka[3] / 2)
        e = {"rola": rola, "nazwa": _napis(nazwa, 60), "x": cx, "y": cy, "_ekran": ramka, "_acc": acc}
        if rola in POLA and rola != "password text":
            e["wartosc"] = _napis(self._tekst(acc, 200), 50)
        elif rola == "slider":
            try:
                e["wartosc"] = str(round(acc.wartosc(), 2))
            except Exception:  # noqa: BLE001
                pass
        stany = []
        if "focused" in st:
            stany.append("fokus")
        if "checked" in st:
            stany.append("zaznaczone")
        if "selected" in st and rola not in ("page tab",):
            stany.append("wybrane")
        if "expanded" in st:
            stany.append("rozwinięte")
        if "enabled" not in st and "sensitive" not in st and rola in DZIALANIE:
            stany.append("nieaktywne")
        if "page tab" == rola and "selected" in st:
            stany.append("otwarta")
        e["stany"] = stany
        return e

    def _tekst(self, acc, n: int) -> str:
        try:
            return acc.tekst(n)
        except Exception:  # noqa: BLE001
            return ""

    def opis_dla_zasad(self, acc) -> dict:
        """Słownik celu w kształcie zasad Komputera: rola, nazwa, atrybuty, przodkowie (do 4 w górę)."""
        def jeden(a) -> dict:
            try:
                atr = a.get_attributes() or {}
            except Exception:  # noqa: BLE001
                atr = {}
            try:
                return {"rola": a.get_role_name(), "nazwa": a.get_name() or "", "atrybuty": dict(atr)}
            except Exception:  # noqa: BLE001
                return {"rola": "", "nazwa": ""}
        el = jeden(acc)
        przodkowie, p = [], acc
        for _ in range(4):
            try:
                p = p.get_parent()
            except Exception:  # noqa: BLE001
                p = None
            if p is None:
                break
            przodkowie.append(jeden(p))
        el["przodkowie"] = przodkowie
        return el

    def element_w_punkcie(self, sx: int, sy: int) -> Optional[Any]:
        w = self.okno_w_punkcie(sx, sy)
        for top in self.okna_aplikacji(w):
            acc, glebokosc = top, 0
            ramka = self._ramka(top)
            if not ramka or not (ramka[0] <= sx < ramka[0] + ramka[2] and ramka[1] <= sy < ramka[1] + ramka[3]):
                continue
            while glebokosc < 40:
                try:
                    nast = acc.w_punkcie(sx, sy)
                except Exception:  # noqa: BLE001
                    nast = None
                if nast is None or nast == acc:
                    break
                acc, glebokosc = nast, glebokosc + 1
            return acc
        return None

    def fokus(self) -> Optional[Any]:
        """Element z fokusem klawiatury w aktywnym oknie (AT-SPI), None gdy nieznany."""
        w = self.aktywne()
        start = time.monotonic()
        stos = list(self.okna_aplikacji(w))
        wezly = 0
        while stos and wezly < 3000 and time.monotonic() - start < 1.0:
            acc = stos.pop()
            wezly += 1
            try:
                st = acc.stany()
            except Exception:  # noqa: BLE001
                continue
            if "showing" not in st:
                continue
            if "focused" in st:
                return acc
            try:
                n = min(acc.get_child_count(), MAKS_DZIECI)
                stos.extend(c for c in (acc.get_child_at_index(i) for i in range(n)) if c is not None)
            except Exception:  # noqa: BLE001
                continue
        return None

    def opis_fokusu(self) -> str:
        acc = self.fokus()
        if acc is None:
            return ""
        try:
            rola = acc.get_role_name()
            s = f"{rola_pl(rola)} „{_napis(acc.get_name(), 40)}”"
            if rola in POLA and rola != "password text":
                s += f" = „{_napis(self._tekst(acc, 300), 80)}”"
            return s
        except Exception:  # noqa: BLE001
            return ""

    def teksty(self, w) -> str:
        """Napisy widocznych elementów okna (do czekania na tekst)."""
        start, wezly, out = time.monotonic(), 0, []
        stos = list(self.okna_aplikacji(w))
        while stos and wezly < MAKS_WEZLOW and time.monotonic() - start < CZAS_DRZEWA:
            acc = stos.pop()
            wezly += 1
            try:
                if "showing" not in acc.stany():
                    continue
                out.append(acc.get_name() or "")
                if acc.get_role_name() in OPIS | POLA:
                    out.append(self._tekst(acc, 300))
                n = min(acc.get_child_count(), MAKS_DZIECI)
                stos.extend(c for c in (acc.get_child_at_index(i) for i in range(n)) if c is not None)
            except Exception:  # noqa: BLE001
                continue
        return "\n".join(out)


# ------------------------------------------------------------------------------------------- akcje

class Silnik:
    def __init__(self, ekran: str) -> None:
        self.p = Pulpit(ekran)
        self.sprzataj()

    def sprzataj(self) -> List[str]:
        """Zamyka okna zgłoszeń awarii (apport „Ubuntu”), które zabierają fokus programom agenta; zgłoszenia
        zostają w /var/crash, a na stałe wyłącza je właściciel (docs/PULPIT.md „Porządek na :0”)."""
        zamkniete = []
        for w in self.p._okna():
            if OKNA_AWARII.search(f"{w.get_class_group_name() or ''} {w.get_class_instance_name() or ''}"):
                w.close(self.p.czas_x())
                zamkniete.append(w.get_name() or "")
        return zamkniete

    # ---- pomocnicze
    def _cel(self, a: dict, klucz_numeru: str = "numer", klucz_xy: str = "xy") -> Tuple[int, int, Optional[dict], Any]:
        """(x, y) na ekranie, opis elementu z ostatniego zobacz (albo None) i obiekt AT-SPI celu."""
        nr = a.get(klucz_numeru)
        if isinstance(nr, int) and not isinstance(nr, bool):
            e = self.p.elementy.get(nr)
            if e is None:
                raise Odmowa(f"nie ma elementu [{nr}] w ostatnim zobacz: zrób zobacz i weź numer z nowej listy")
            acc = e["_acc"]
            try:
                st = acc.stany()
            except Exception:  # noqa: BLE001
                st = {"defunct"}
            ramka = self.p._ramka(acc) if "defunct" not in st else None
            if ramka is None or "showing" not in st:
                raise Odmowa(f"element [{nr}] {rola_pl(e['rola'])} „{e['nazwa']}” zniknął z ekranu: zrób zobacz")
            return ramka[0] + ramka[2] // 2, ramka[1] + ramka[3] // 2, e, acc
        xy = a.get(klucz_xy)
        if isinstance(xy, (list, tuple)) and len(xy) == 2 and all(isinstance(v, (int, float)) for v in xy):
            sx, sy = self.p.na_ekran(xy[0], xy[1])
            pod = [e for e in self.p.elementy.values()
                   if e["_ekran"][0] <= sx < e["_ekran"][0] + e["_ekran"][2]
                   and e["_ekran"][1] <= sy < e["_ekran"][1] + e["_ekran"][3]]
            if pod:                            # najmniejszy element z ostatniego zobacz pod punktem
                e = min(pod, key=lambda e: e["_ekran"][2] * e["_ekran"][3])
                return sx, sy, e, e["_acc"]
            return sx, sy, None, self.p.element_w_punkcie(sx, sy)
        raise Odmowa(f"podaj cel: `{klucz_numeru}` (numer z zobacz) albo `{klucz_xy}` [x, y] z obrazu")

    def _pilnuj_okna(self, sx: Optional[int] = None, sy: Optional[int] = None) -> Optional[int]:
        w = self.p.okno_w_punkcie(sx, sy) if sx is not None else self.p.aktywne()
        powod = self.p.zakazane(w)
        if powod:
            raise Odmowa(powod)
        return w.get_xid() if w is not None else None

    def _przed(self) -> dict:
        aktywne = self.p.aktywne()
        return {"mini": self.p.miniatura(), "okna": {w.get_xid(): w.get_name() for w in self.p._okna()},
                "aktywne": aktywne.get_xid() if aktywne else None}

    def _paragon(self, przed: dict, co: str, czekaj: float = 1.5) -> str:
        time.sleep(0.3)                       # program dostał zdarzenia; rysuje zwykle w tym czasie
        koniec = time.monotonic() + czekaj
        poprz = self.p.miniatura()
        while time.monotonic() < koniec:      # aż ekran stanie (2 takie same miniatury) albo minie czas
            time.sleep(0.15)
            teraz = self.p.miniatura()
            if zmiana(poprz, teraz) < PROG_ZMIANY:
                break
            poprz = teraz
        po_okna = {w.get_xid(): w.get_name() for w in self.p._okna()}
        z = zmiana(przed["mini"], poprz)
        czesci = [f"ok {co}", "ekran: " + ("bez widocznej zmiany" if z < PROG_ZMIANY else f"zmiana {100 * z:.1f}%".replace(".", ","))]
        nowe = [t for x, t in po_okna.items() if x not in przed["okna"]]
        znikly = [t for x, t in przed["okna"].items() if x not in po_okna]
        if nowe:
            czesci.append("nowe okno: " + ", ".join(f"„{_napis(t, 50)}”" for t in nowe))
        if znikly:
            czesci.append("zamknięte: " + ", ".join(f"„{_napis(t, 50)}”" for t in znikly))
        a = self.p.aktywne()
        czesci.append(f"aktywne: „{_napis(a.get_name(), 60)}”" if a else "aktywne: brak")
        f = self.p.opis_fokusu()
        if f:
            czesci.append(f"fokus: {f}")
        if zmiana(przed["mini"], poprz) < PROG_ZMIANY and not nowe and not znikly:
            czesci.append("sprawdź zobacz, zanim powtórzysz")
        return " | ".join(czesci)

    # ---- akcje
    def zobacz(self, a: dict) -> dict:
        t0 = time.monotonic()
        maks = a.get("maks")
        maks = maks if isinstance(maks, int) and not isinstance(maks, bool) and 0 < maks <= MAKS_ELEMENTOW else DOMYSLNIE_ELEMENTOW
        w = self.p.aktywne()
        elementy = [] if a.get("elementy") is False else self.p.drzewo(w, maks)
        self.p.elementy = {e["n"]: e for e in elementy}
        t1 = time.monotonic()
        obszar = a.get("obszar")
        if obszar is not None and not (isinstance(obszar, list) and len(obszar) == 4
                                       and all(isinstance(v, (int, float)) for v in obszar)):
            raise Odmowa("obszar: [x, y, szerokość, wysokość] w pikselach obrazu")
        obraz, sz, wy = (None, 0, 0) if a.get("obraz") is False else self.p.zrzut(elementy, obszar, a.get("numery") is not False)
        okna = self.p._okna()
        linie = [f"pulpit {self.p.ekran}: obraz {self.p.szer_obr()}×{self.p.wys_obr()} (x,y jak na obrazie)"
                 + (f", powiększony obszar {obszar}" if obszar else ""),
                 "aktywne: " + (f"„{_napis(w.get_name(), 70)}” ({w.get_class_group_name()})" if w else "brak")]
        inne = [f"„{_napis(o.get_name(), 40)}”" for o in reversed(okna) if not o.is_active()][:8]
        if inne:
            linie.append("inne okna: " + ", ".join(inne))
        powod = self.p.zakazane(w)
        if powod:
            linie.append(f"UWAGA: {powod}")
        if elementy:
            linie.append(f"elementy aktywnego okna ({len(elementy)}" + (f", pominięto {self.p._ucieto}" if self.p._ucieto else "") + "):")
            linie += [linia_elementu(e) for e in elementy]
        elif a.get("elementy") is not False:
            linie.append("elementy: brak drzewa dostępności w tym oknie (płótno albo program bez AT-SPI): klikasz x,y z obrazu, "
                         "obszar powiększa fragment")
        return {"ok": True, "tekst": "\n".join(linie), "obraz": obraz, "szer": sz, "wys": wy,
                "czas_drzewa": round(t1 - t0, 3), "czas": round(time.monotonic() - t0, 3), "wezly": getattr(self.p, "_wezly", 0)}

    def klik(self, a: dict) -> dict:
        sx, sy, e, acc = self._cel(a)
        self._pilnuj_okna(sx, sy)
        sprawdz_klik(self.p.opis_dla_zasad(acc) if acc is not None else None)
        przycisk = {"lewy": 1, "prawy": 3, "srodkowy": 2, "środkowy": 2}.get(str(a.get("przycisk") or "lewy"), 1)
        razy = 2 if a.get("podwojny") is True else 1
        przed = self._przed()
        self.p.x.klik(sx, sy, przycisk, razy)
        cel = f"[{e['n']}] {rola_pl(e['rola'])} „{e['nazwa']}”" if e else f"{self.p.na_obraz(sx, sy)}"
        rodzaj = ("prawy " if przycisk == 3 else "") + ("podwójny " if razy == 2 else "")
        return {"ok": True, "tekst": self._paragon(przed, f"{rodzaj}klik {cel}")}

    def pisz(self, a: dict) -> dict:
        tekst = a.get("tekst")
        if not isinstance(tekst, str) or not tekst:
            raise Odmowa("pisz: podaj `tekst`")
        if len(tekst) > 5000:
            raise Odmowa("pisz: najwyżej 5000 znaków naraz; dłuższy tekst wklej z pliku programem albo w częściach")
        przed = self._przed()
        klik = a.get("numer") is not None or a.get("xy") is not None
        cel = przed["aktywne"]
        if klik:
            sx, sy, _, acc = self._cel(a)
            cel = self._pilnuj_okna(sx, sy)
            sprawdz_pisanie(tekst, self.p.opis_dla_zasad(acc) if acc is not None else None)
            if cel is None:
                raise Odmowa("brak okna w miejscu pisania: zrób zobacz")
            self.p.x.klik(sx, sy)
            time.sleep(0.15)

        pole = None

        def fokus() -> Optional[dict]:
            nonlocal pole
            if self._pilnuj_okna() != cel or cel is None:
                raise Odmowa("okno docelowe nie jest aktywne: zrób zobacz")
            pole = self.p.fokus()
            return self.p.opis_dla_zasad(pole) if pole is not None else None

        def pilnuj_pola() -> None:
            # Między znakami bez pełnego przejścia drzewa. Tab/Enter pobiera nowy element przez fokus().
            if pole is not None:
                self.p.wnck.odswiez()                  # obsłuż również zdarzenia zmiany stanu AT-SPI
                try:
                    stany = pole.stany()
                except BIBLIOTEKI.BladBiblioteki:
                    raise Odmowa("utracono kontakt z polem w trakcie pisania: zrób zobacz") from None
                if "focused" not in stany:
                    raise Odmowa("pole straciło fokus w trakcie pisania: zrób zobacz")

        opis = fokus()
        try:
            sprawdz_pisanie(tekst, opis)
        except Odmowa:
            if not klik:
                raise
            time.sleep(0.4)                            # AT-SPI bywa spóźnione: fokus sprzed kliknięcia
            opis = fokus()
            try:
                sprawdz_pisanie(tekst, opis)
            except Odmowa as e:
                raise Odmowa(f"{str(e).rstrip('.')}. To pole ma fokus po kliknięciu, tekst nie wyszedł") from None

        with self.p.x.pisanie(tekst, self.koniec) as plan:
            def klawisz(k: str, znakow: int) -> None:
                self._pilnuj_okna()
                self.p.x.klawisz([], [k], cel, self.koniec)
                plan.wyslano(znakow)
                time.sleep(0.15)                       # fokus po Enterze i Tabie ustala się chwilę

            try:
                if a.get("zamien") is True:
                    pilnuj_pola()
                    self.p.x.klawisz(["Control_L"], ["a"], cel, self.koniec)
                    time.sleep(0.05)
                    sprawdz_pisanie(tekst, fokus())
                pisz_czesciami(tekst, fokus, lambda t: self.p.x.pisz(t, plan, cel, pilnuj_pola), klawisz)
            except Przerwane as e:
                raise Przerwane(f"{e}, {plan.ile()}: zrób zobacz i dopisz samą resztę") from None
            except Odmowa as e:
                if plan.wyszlo:
                    raise Odmowa(f"{str(e).rstrip('.')}. Przed odmową {plan.ile()}, reszta nie") from None
                raise
        return {"ok": True, "tekst": self._paragon(przed, f"wpisane {len(tekst)} znaków")}

    def _fokus(self) -> Optional[dict]:
        """Opis elementu z fokusem klawiatury dla zasad; None, gdy nieznany."""
        el = self.p.fokus()
        return self.p.opis_dla_zasad(el) if el is not None else None

    def klawisz(self, a: dict) -> dict:
        mody, k = skrot(str(a.get("klawisz") or ""))
        razy = a.get("razy", 1)
        razy = razy if isinstance(razy, int) and not isinstance(razy, bool) and 1 <= razy <= 50 else 1
        naciska = bool(k) and k[0] in ("Return", "KP_Enter", "space")
        przed, wyszlo = self._przed(), 0
        try:
            while wyszlo < razy:                       # każde naciśnięcie mogło zmienić okno i fokus następnego
                if time.monotonic() >= self.koniec:
                    raise Przerwane("zabrakło czasu")
                self._pilnuj_okna()
                if naciska:
                    sprawdz_klik(self._fokus())
                self.p.x.klawisz(mody, k, przed["aktywne"], self.koniec)
                wyszlo += 1
                if wyszlo < razy and (naciska or mody or k == ["Escape"]):
                    time.sleep(0.15)
        except (Odmowa, Przerwane) as e:
            if wyszlo:
                raise type(e)(f"{str(e).rstrip('.')}. Klawisz poszedł {wyszlo} z {razy} razy") from None
            raise
        return {"ok": True, "tekst": self._paragon(przed, f"klawisz {a.get('klawisz')}" + (f" ×{razy}" if razy > 1 else ""))}

    def przewin(self, a: dict) -> dict:
        kier = {"góra": "gora", "dół": "dol", "up": "gora", "down": "dol", "left": "lewo", "right": "prawo"}.get(
            str(a.get("kierunek") or "dol"), str(a.get("kierunek") or "dol"))
        if kier not in ("gora", "dol", "lewo", "prawo"):
            raise Odmowa("przewin: kierunek gora, dol, lewo albo prawo")
        ile = a.get("ile", 3)
        ile = ile if isinstance(ile, int) and not isinstance(ile, bool) and 1 <= ile <= 30 else 3
        if a.get("numer") is not None or a.get("xy") is not None:
            sx, sy, _, _ = self._cel(a)
        else:
            w = self.p.aktywne()
            if w is None:
                raise Odmowa("przewin: brak aktywnego okna; podaj numer albo xy")
            x, y, ww, hh = w.get_geometry()
            sx, sy = x + ww // 2, y + hh // 2
        self._pilnuj_okna(sx, sy)
        przed = self._przed()
        self.p.x.ruch(sx, sy)
        self.p.x.przewin(kier, ile)
        return {"ok": True, "tekst": self._paragon(przed, f"przewinięte {kier} ×{ile}")}

    def przeciagnij(self, a: dict) -> dict:
        sx, sy, _, start = self._cel(a, "numer", "xy")
        tx, ty, _, koniec = self._cel(a, "do_numer", "do_xy")
        self._pilnuj_okna(sx, sy)
        self._pilnuj_okna(tx, ty)
        for cel in (start, koniec):
            if cel is not None:
                sprawdz_klik(self.p.opis_dla_zasad(cel))
        przed = self._przed()
        self.p.x.przeciagnij((sx, sy), (tx, ty))
        return {"ok": True, "tekst": self._paragon(przed, f"przeciągnięte {self.p.na_obraz(sx, sy)} → {self.p.na_obraz(tx, ty)}")}

    def okna(self, a: dict) -> dict:
        linie = []
        for w in reversed(self.p._okna()):
            o = self.p.okno_opis(w)
            linie.append(f"{o['id']} „{_napis(o['tytul'], 70)}” {o['program']} @{o['x']},{o['y']} {o['szer']}×{o['wys']}"
                         + (" (aktywne)" if o["aktywne"] else "") + (" (zminimalizowane)" if o["zminimalizowane"] else ""))
        return {"ok": True, "tekst": "\n".join(linie) or "brak okien"}

    def aktywuj(self, a: dict) -> dict:
        w = self.p.znajdz_okno(a.get("okno"))
        powod = self.p.zakazane(w)
        if powod:
            raise Odmowa(powod)
        przed = self._przed()
        self.p.aktywuj(w)
        return {"ok": True, "tekst": self._paragon(przed, f"aktywuję „{_napis(w.get_name(), 60)}”", 0.6)}

    def zamknij(self, a: dict) -> dict:
        w = self.p.znajdz_okno(a.get("okno"))
        powod = self.p.zakazane(w)
        if powod:
            raise Odmowa(powod)
        przed = self._przed()
        w.close(self.p.czas_x())
        return {"ok": True, "tekst": self._paragon(przed, f"zamykam „{_napis(w.get_name(), 60)}” (pytanie o zapis "
                                                         "zostaje oknem, odpowiedz w nim)", 1.5)}

    def uruchom(self, a: dict) -> dict:
        nazwa = str(a.get("program") or "").strip().lower()
        polecenie = a.get("polecenie")             # kdenlive, inkscape: pełna ścieżka od wtyczki
        if nazwa in ZEWNETRZNE:
            if not (isinstance(polecenie, list) and polecenie and all(isinstance(x, str) for x in polecenie)):
                raise Odmowa(f"{nazwa}: brak programu z manifestu")
            cmd = list(polecenie)
        elif nazwa in PROGRAMY:
            cmd = list(PROGRAMY[nazwa])
        else:
            raise Odmowa(f"nie znam programu „{nazwa}”; są: {', '.join(sorted([*PROGRAMY, *ZEWNETRZNE]))}")
        argumenty = a.get("argumenty") or []
        if not isinstance(argumenty, list) or not all(isinstance(x, str) for x in argumenty):
            raise Odmowa("argumenty: lista napisów (pliki do otwarcia albo adres)")
        for x in argumenty:
            if x.startswith("-"):
                raise Odmowa(f"argument „{x}”: tylko pliki i adresy, bez opcji programu")
        env = {**os.environ, **OTOCZENIE_A11Y, "DISPLAY": self.p.ekran}
        if appimage(cmd[0]) and not any(Path(p).exists() for p in (
                "/usr/lib/x86_64-linux-gnu/libfuse.so.2", "/lib/x86_64-linux-gnu/libfuse.so.2", "/usr/lib64/libfuse.so.2")):
            env["APPIMAGE_EXTRACT_AND_RUN"] = "1"      # bez FUSE 2: AppImage rozpakowuje się do /tmp przy starcie
        self.sprzataj()
        przed = self._przed()
        dziennik = Path(os.environ.get("JARVO_PULPIT_LOGI") or "/tmp") / f"pulpit-{nazwa}.log"
        try:
            with open(dziennik, "ab") as log:
                proc = subprocess.Popen(cmd + argumenty, stdin=subprocess.DEVNULL, stdout=log, stderr=log, env=env,
                                        start_new_session=True, cwd=str(Path.home()))
        except OSError as e:
            raise Odmowa(f"{nazwa} się nie uruchomił: {e}")
        sekundy = a.get("sekundy", 60)
        sekundy = sekundy if isinstance(sekundy, (int, float)) and not isinstance(sekundy, bool) and 1 <= sekundy <= 180 else 60
        sekundy = self._najdluzej(sekundy)
        koniec, nowe = time.monotonic() + sekundy, None
        while time.monotonic() < koniec:
            time.sleep(0.4)
            okna = [w for w in self.p._okna() if w.get_xid() not in przed["okna"]]
            if okna:
                nowe = next((w for w in okna if w.get_pid() == proc.pid), okna[-1])
                time.sleep(0.8)              # program jeszcze rysuje okno (GIMP najpierw pokazuje ekran startowy)
                okna = [w for w in self.p._okna() if w.get_xid() not in przed["okna"]]
                nowe = next((w for w in reversed(okna) if w.get_window_type() == BIBLIOTEKI.NORMALNE), okna[-1] if okna else nowe)
                break
            if proc.poll() not in (None, 0):
                raise Odmowa(f"{nazwa} zakończył się kodem {proc.returncode} bez okna (dziennik: {dziennik})")
        if nowe is None:
            return {"ok": True, "tekst": f"{nazwa} uruchomiony (pid {proc.pid}), ale okno nie pojawiło się w {sekundy:g} s: "
                                          "czekaj okno albo zobacz"}
        self.p.aktywuj(nowe)
        return {"ok": True, "tekst": self._paragon(przed, f"uruchomiony {nazwa}", 2.0)}

    def czekaj(self, a: dict) -> dict:
        sekundy = a.get("sekundy", 10)
        sekundy = sekundy if isinstance(sekundy, (int, float)) and not isinstance(sekundy, bool) and 0 < sekundy <= 60 else 10
        sekundy = self._najdluzej(sekundy)
        tekst, okno, zniknie = a.get("tekst"), a.get("okno"), a.get("zniknie") is True
        start = time.monotonic()
        poprz = self.p.miniatura() if not (tekst or okno) else None
        while True:
            if okno:
                tytuly = [w.get_name() or "" for w in self.p._okna()]
                jest = any(str(okno).lower() in t.lower() for t in tytuly)
            elif tekst:
                w = self.p.aktywne()
                jest = str(tekst).lower() in (self.p.teksty(w) + "\n" + (w.get_name() if w else "")).lower()
            else:                              # ekran stabilny: dwie miniatury co 0,5 s bez zmiany
                time.sleep(0.5)
                teraz = self.p.miniatura()
                jest, poprz = zmiana(poprz, teraz) < PROG_ZMIANY, teraz
                zniknie = False
            if jest != zniknie:
                a_ = self.p.aktywne()
                co = f"okno „{okno}”" if okno else (f"tekst „{tekst}”" if tekst else "ekran stoi")
                return {"ok": True, "tekst": f"spełnione po {time.monotonic() - start:.1f} s: {co}"
                                             + (" zniknął" if zniknie else "")
                                             + f" | aktywne: „{_napis(a_.get_name(), 60) if a_ else ''}”"}
            if time.monotonic() - start >= sekundy:
                return {"ok": False, "blad": f"czas minął ({sekundy:g} s), warunek niespełniony: zrób zobacz"}
            time.sleep(0.35)

    AKCJE = ("zobacz", "klik", "pisz", "klawisz", "przewin", "przeciagnij", "okna", "aktywuj", "zamknij", "uruchom", "czekaj")

    def _najdluzej(self, sekundy: float) -> float:
        """Tyle z żądanego czekania mieści się przed końcem czasu akcji albo paczki."""
        return max(0.0, min(sekundy, self.koniec - time.monotonic()))

    def kroki(self, a: dict) -> dict:
        kroki = a.get("kroki")
        if not isinstance(kroki, list) or not kroki or len(kroki) > 20:
            raise Odmowa("kroki: lista 1–20 działań, np. [{\"akcja\": \"klik\", \"numer\": 4}, {\"akcja\": \"pisz\", \"tekst\": \"…\"}]")
        linie = []
        for i, k in enumerate(kroki, 1):
            akcja = k.get("akcja") if isinstance(k, dict) else None
            if akcja not in self.AKCJE or akcja in ("zobacz", "kroki"):
                linie.append(f"{i}. ODMOWA: krok bez dozwolonej akcji (klik, pisz, klawisz, przewin, przeciagnij, "
                             "okna, aktywuj, zamknij, uruchom, czekaj); paczka stoi")
                break
            if time.monotonic() >= self.koniec:
                linie.append(f"{i}. BŁĄD {akcja}: zabrakło czasu na paczkę, ten i dalsze kroki nie ruszyły: zrób zobacz "
                             "i wyślij je osobno")
                break
            try:
                w = getattr(self, akcja)(k)
            except Odmowa as e:
                linie.append(f"{i}. ODMOWA {akcja}: {e}; paczka stoi")
                break
            except Exception as e:  # noqa: BLE001 - paragony wcześniejszych kroków nie przepadają z błędem tego
                powod = str(e) if isinstance(e, Przerwane) else f"{type(e).__name__}: {e}"
                linie.append(f"{i}. BŁĄD {akcja}: {powod}; paczka stoi")
                break
            linie.append(f"{i}. " + (w["tekst"] if w.get("ok") else f"BŁĄD {akcja}: {w.get('blad')}; paczka stoi"))
            if not w.get("ok"):
                break
        wynik = {"ok": True, "tekst": "\n".join(linie)}
        if a.get("zobacz_po") is True:
            z = self.zobacz({"maks": a.get("maks")})
            wynik.update(obraz=z["obraz"], szer=z["szer"], wys=z["wys"], tekst=wynik["tekst"] + "\n\n" + z["tekst"])
        return wynik

    def stan(self, a: dict) -> dict:
        return {"ok": True, "tekst": f"pulpit {self.p.ekran} {self.p.w}×{self.p.h}, obraz {self.p.szer_obr()}×{self.p.wys_obr()}, "
                                     f"okien: {len(self.p._okna())}"}

    def obsluz(self, a: dict) -> dict:
        akcja = a.get("akcja")
        if akcja not in (*self.AKCJE, "kroki", "stan"):
            return {"ok": False, "blad": "akcja: " + ", ".join([*self.AKCJE, "kroki"])}
        self.koniec = time.monotonic() + (CZAS_PACZKI if akcja == "kroki" else CZAS_AKCJI)
        try:
            return getattr(self, akcja)(a)
        except Odmowa as e:
            return {"ok": False, "odmowa": True, "blad": str(e)}
        except Przerwane as e:
            return {"ok": False, "blad": f"{akcja}: {e}"}


def main() -> int:
    ekran = sys.argv[1] if len(sys.argv) > 1 else os.environ.get("DISPLAY", ":0")
    try:
        s = Silnik(ekran)
        gotowy = {"ok": True, "gotowy": True, "szer": s.p.w, "wys": s.p.h}
    except Exception as e:  # noqa: BLE001
        s, gotowy = None, {"ok": False, "gotowy": False, "blad": f"pulpit niedostępny: {e}"}
    sys.stdout.write(json.dumps(gotowy, ensure_ascii=False) + "\n")
    sys.stdout.flush()
    if s is None:
        return 1
    for linia in sys.stdin:
        try:
            pol = json.loads(linia)
        except ValueError:
            continue
        try:
            odp = s.obsluz(pol.get("argumenty") or {})
        except Exception as e:  # noqa: BLE001 - błąd jednego polecenia nie kończy silnika
            odp = {"ok": False, "blad": f"{type(e).__name__}: {e}"}
        odp["id"] = pol.get("id")
        sys.stdout.write(json.dumps(odp, ensure_ascii=False) + "\n")
        sys.stdout.flush()
    return 0


if __name__ == "__main__":
    sys.exit(main())
