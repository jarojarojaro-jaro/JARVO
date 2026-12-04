"""Aplikacje agentów w panelu Jarvo (docs/HQ.md „Aplikacje agentów”): profil agenta może mieć `app/app.json`, a panel
pokazuje z niego własny widok `#/app/<agent>` z gotowych komponentów sterowanych danymi (hq/web/src/66-aplikacje.js).

Manifest (`wersja: 1`) mówi, skąd są dane i co robią przyciski; kodu nie ma w nim wcale:
- `zrodla`: `{id: {polecenie: ["scripts/<skrypt>.py", ...argumenty], limit_s, odswiez_s}}`; polecenie wypisuje JSON,
- `akcje`: `{id: {etykieta, ikona, rodzaj: "rozmowa" | "polecenie", szablon, pole, zdjecie, polecenie, odswiez, zapas}}`;
  `rozmowa` = tekst (i zdjęcie) idzie jako wiadomość właściciela do rozmowy z agentem tą samą trasą co pole
  „Wiadomość” (robi to przeglądarka), `polecenie` = zadeklarowany zapis uruchamia panel (`{tekst}` = pole akcji),
- `widoki`: zakładki z sekcjami `{typ, dane: "<źródło>.<ścieżka>"}` z listy TYPY, `naglowek`, `swieta`, `przyrost`,
- albo `strona` (`app/<plik>.html`) i `most` `{stan, wpis, cofnij, zdjecie}`: własny ekran agenta w ramce
  `sandbox="allow-scripts"` (srcdoc z CSP bez sieci), który rozmawia z panelem tylko poleceniami mostu
  (66-aplikacje.js `aplMost`); `stan` = źródło, `wpis`/`cofnij` = akcje „polecenie” z manifestu.

Granice: sieć wybiera tylko identyfikatory (agent z floty, źródło, akcja z manifestu); jedyna wartość z sieci to
tekst pola akcji, sprawdzony (`tekst_pola`) i podany jako jeden argument w miejsce `{tekst}`. Skrypt tylko z
`scripts/` profilu (po rozwiązaniu ścieżki), Python w trybie izolowanym (`-I`), bez powłoki, z katalogiem roboczym
agenta, ze zmiennymi środowiska z białej listy (bez kluczy panelu), z limitem czasu i wyjścia. Strona tylko z `app/`
profilu (po rozwiązaniu dowiązań), do 2 MB, z CSP wstawionym przed jej treścią. Testy:
tests/test_aplikacje_agentow.py.
"""

from __future__ import annotations

import asyncio
import hashlib
import json
import os
import re
import subprocess
import sys
from pathlib import Path
from typing import Any, Callable

try:                                     # trasy (dolacz) w dashboardzie; walidator floty sprawdza manifest bez FastAPI
    from fastapi import Request
except ImportError:                      # pragma: no cover - środowisko bez FastAPI
    Request = None

WERSJA = 1
MANIFEST = Path("app") / "app.json"
ID = re.compile(r"^[a-z][a-z0-9_]{0,31}$")
PROFIL = re.compile(r"^[a-z0-9-]{1,64}$")
SKRYPT = re.compile(r"^scripts/[A-Za-z0-9_-]{1,64}\.py$")
# argument polecenia: litery (też polskie), cyfry, spacje w środku i .,:=/+- (idzie jako jeden argv, bez powłoki)
ARGUMENT = re.compile(r"^[\w.,:=/+-](?:[\w .,:=/+-]{0,62}[\w.,:=/+-])?$")
SCIEZKA = re.compile(r"^[a-z][a-z0-9_]{0,31}(?:\.[A-Za-z0-9_]{1,40}){0,8}$")
KOLOR = re.compile(r"^#[0-9a-fA-F]{6}$")
STRONA = re.compile(r"^[A-Za-z0-9_-]{1,64}\.html$")
STRONA_MAKS = 2_000_000
# strona agenta w ramce srcdoc (bez nagłówków HTTP): CSP jako pierwszy element dokumentu; ramka nie ma sieci (fetch,
# obrazki i czcionki z adresów, formularze, <base>), `sandbox` (bez allow-same-origin) daje atrybut ramki w panelu
STRONA_CSP = ("default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; img-src data: blob:; "
              "font-src data:; media-src data: blob:; form-action 'none'; base-uri 'none'")
KLUCZE_MOSTU = {"stan", "wpis", "cofnij", "zdjecie", "zdjecie_en"}
POLE = "{tekst}"
# komponenty panelu (66-aplikacje.js KOMPONENTY): każdy ma opisany kształt danych w docs/HQ.md
TYPY = ("poziom", "liczby", "atrybuty", "rozbicie", "misje", "bilans", "seria", "odznaki", "rekordy", "wyzwanie",
        "wykres", "akcje")
# odpowiedzi agenta w rozmowie rysowane jako karta (66-aplikacje.js APL_ODPOWIEDZI), gdy treść ma ten format
ODPOWIEDZI = ("karta-wyniku",)
LIMIT_S, LIMIT_MAKS_S = 20, 60
WYJSCIE_MAKS = 4_000_000
TEKST_MAKS = 300
KLUCZE = {"wersja", "nazwa", "nazwa_en", "opis", "opis_en", "ikona", "akcent", "akcent_2", "zrodla", "akcje", "widoki",
          "naglowek", "swieta", "przyrost", "uklad", "szybkie", "podglad", "odpowiedzi", "strona", "most"}
KLUCZE_ZRODLA = {"polecenie", "limit_s", "odswiez_s"}
KLUCZE_AKCJI = {"etykieta", "etykieta_en", "ikona", "rodzaj", "szablon", "pole", "podpowiedz", "podpowiedz_en", "zdjecie",
                "polecenie", "limit_s", "odswiez", "zapas", "opis", "opis_en"}
KLUCZE_WIDOKU = {"id", "tytul", "tytul_en", "ikona", "sekcje"}
KLUCZE_SEKCJI = {"typ", "dane", "tytul", "tytul_en", "akcje", "szeroka"}
TEKSTY = {"nazwa": 40, "nazwa_en": 40, "opis": 200, "opis_en": 200, "ikona": 8, "etykieta": 40, "etykieta_en": 40,
          "tytul": 40, "tytul_en": 40, "szablon": TEKST_MAKS, "podpowiedz": 120, "podpowiedz_en": 120}
# zmienne środowiska skryptu: tylko te z procesu panelu (bez kluczy API, haseł i tokenów dashboardu)
ENV_PRZEPUSC = ("PATH", "HOME", "LANG", "LC_ALL", "TZ", "SYSTEMROOT", "TEMP", "TMP")


class BladAplikacji(Exception):
    """Błąd dla trasy: status HTTP, kod i komunikaty PL/EN (trasy_rozmow.BladTrasy w dolacz)."""

    def __init__(self, status: int, kod: str, pl: str, en: str):
        super().__init__(kod)
        self.status, self.kod, self.pl, self.en = status, kod, pl, en


# ----------------------------------------------------------------------------------------------- manifest
def _tekst(d: dict, k: str, gdzie: str, bledy: list[str], wymagany: bool = False) -> None:
    if k not in d:
        if wymagany:
            bledy.append(f"{gdzie}: brak „{k}”")
        return
    v = d[k]
    if not isinstance(v, str) or not v.strip() or len(v) > TEKSTY.get(k, 200) or any(ord(c) < 32 for c in v):
        bledy.append(f"{gdzie}.{k}: tekst 1–{TEKSTY.get(k, 200)} znaków bez znaków sterujących")


def _polecenie(p: Any, gdzie: str, bledy: list[str], profil: Path | None, z_polem: bool) -> None:
    if not isinstance(p, list) or not 1 <= len(p) <= 12 or not all(isinstance(x, str) for x in p):
        bledy.append(f"{gdzie}: polecenie to lista 1–12 napisów")
        return
    if not SKRYPT.fullmatch(p[0]):
        bledy.append(f"{gdzie}: pierwszy element to skrypt profilu scripts/<nazwa>.py")
    elif profil is not None:
        skrypt = (profil / p[0]).resolve()
        if not skrypt.is_file() or (profil / "scripts").resolve() not in skrypt.parents:
            bledy.append(f"{gdzie}: nie ma {p[0]} w profilu")
    pola = [x for x in p[1:] if x == POLE]
    for x in p[1:]:
        if x != POLE and not ARGUMENT.fullmatch(x):
            bledy.append(f"{gdzie}: argument {x[:30]!r}: litery, cyfry, spacje w środku i .,:=/+- (1–64 znaki)")
    if z_polem and len(pola) != 1:
        bledy.append(f"{gdzie}: akcja z polem ma dokładnie jeden argument {POLE}")
    if not z_polem and pola:
        bledy.append(f"{gdzie}: {POLE} bez pola i szablonu")


def _sciezka(s: Any, gdzie: str, zrodla: dict, bledy: list[str]) -> None:
    if not isinstance(s, str) or not SCIEZKA.fullmatch(s) or s.split(".")[0] not in zrodla:
        bledy.append(f"{gdzie}: ścieżka danych „<źródło>.<klucz>…” ze źródła z manifestu")


def _sekcja(s: Any, gdzie: str, m: dict, bledy: list[str]) -> None:
    if not isinstance(s, dict):
        bledy.append(f"{gdzie}: sekcja to obiekt")
        return
    for k in sorted(set(s) - KLUCZE_SEKCJI):
        bledy.append(f"{gdzie}: nieznany klucz „{k}”")
    if s.get("typ") not in TYPY:
        bledy.append(f"{gdzie}.typ: jeden z {', '.join(TYPY)}")
    for k in ("tytul", "tytul_en"):
        _tekst(s, k, gdzie, bledy)
    if s.get("typ") == "akcje":
        a = s.get("akcje")
        if not isinstance(a, list) or not a or any(x not in m.get("akcje", {}) for x in a):
            bledy.append(f"{gdzie}.akcje: lista akcji z manifestu")
    else:
        _sciezka(s.get("dane"), f"{gdzie}.dane", m.get("zrodla") or {}, bledy)
    if "szeroka" in s and not isinstance(s["szeroka"], bool):
        bledy.append(f"{gdzie}.szeroka: prawda albo fałsz")


def sprawdz(m: Any, profil: Path | None = None) -> list[str]:
    """Błędy manifestu (pusta lista = dobry). `profil`: katalog profilu, wtedy skrypty poleceń muszą w nim być."""
    bledy: list[str] = []
    if not isinstance(m, dict):
        return ["manifest to obiekt JSON"]
    for k in sorted(set(m) - KLUCZE):
        bledy.append(f"nieznany klucz „{k}”")
    if m.get("wersja") != WERSJA:
        bledy.append(f"wersja: {WERSJA}")
    for k in ("nazwa", "ikona"):
        _tekst(m, k, "manifest", bledy, wymagany=True)
    for k in ("nazwa_en", "opis", "opis_en"):
        _tekst(m, k, "manifest", bledy)
    for k in ("akcent", "akcent_2"):
        if k in m and not (isinstance(m[k], str) and KOLOR.fullmatch(m[k])):
            bledy.append(f"{k}: kolor #RRGGBB")
    zrodla = m.get("zrodla")
    if not isinstance(zrodla, dict) or not 1 <= len(zrodla) <= 8:
        bledy.append("zrodla: 1–8 źródeł danych")
        zrodla = {}
    for zid, z in zrodla.items():
        g = f"zrodla.{zid}"
        if not ID.fullmatch(str(zid)) or not isinstance(z, dict):
            bledy.append(f"{g}: id [a-z][a-z0-9_]* i obiekt")
            continue
        for k in sorted(set(z) - KLUCZE_ZRODLA):
            bledy.append(f"{g}: nieznany klucz „{k}”")
        _polecenie(z.get("polecenie"), g, bledy, profil, False)
        if "limit_s" in z and not (isinstance(z["limit_s"], int) and 1 <= z["limit_s"] <= LIMIT_MAKS_S):
            bledy.append(f"{g}.limit_s: 1–{LIMIT_MAKS_S}")
        if "odswiez_s" in z and not (isinstance(z["odswiez_s"], int) and (z["odswiez_s"] == 0 or 10 <= z["odswiez_s"] <= 3600)):
            bledy.append(f"{g}.odswiez_s: 0 albo 10–3600")
    akcje = m.get("akcje", {})
    if not isinstance(akcje, dict) or len(akcje) > 16:
        bledy.append("akcje: najwyżej 16 akcji")
        akcje = {}
    for aid, a in akcje.items():
        g = f"akcje.{aid}"
        if not ID.fullmatch(str(aid)) or not isinstance(a, dict):
            bledy.append(f"{g}: id [a-z][a-z0-9_]* i obiekt")
            continue
        for k in sorted(set(a) - KLUCZE_AKCJI):
            bledy.append(f"{g}: nieznany klucz „{k}”")
        _tekst(a, "etykieta", g, bledy, wymagany=True)
        for k in ("etykieta_en", "ikona", "szablon", "podpowiedz", "podpowiedz_en", "opis", "opis_en"):
            _tekst(a, k, g, bledy)
        for k in ("pole", "zdjecie"):
            if k in a and not isinstance(a[k], bool):
                bledy.append(f"{g}.{k}: prawda albo fałsz")
        rodzaj = a.get("rodzaj")
        if rodzaj == "rozmowa":
            if "polecenie" in a or "limit_s" in a:
                bledy.append(f"{g}: akcja „rozmowa” nie ma polecenia (wiadomość idzie do rozmowy)")
            if not (a.get("pole") or a.get("szablon") or a.get("zdjecie")):
                bledy.append(f"{g}: akcja „rozmowa” ma pole, szablon albo zdjęcie")
        elif rodzaj == "polecenie":
            _polecenie(a.get("polecenie"), g, bledy, profil, bool(a.get("pole") or a.get("szablon")))
            if a.get("zdjecie"):
                bledy.append(f"{g}: zdjęcie idzie tylko do rozmowy")
            if "limit_s" in a and not (isinstance(a["limit_s"], int) and 1 <= a["limit_s"] <= LIMIT_MAKS_S):
                bledy.append(f"{g}.limit_s: 1–{LIMIT_MAKS_S}")
        else:
            bledy.append(f"{g}.rodzaj: rozmowa albo polecenie")
        if "odswiez" in a and not (isinstance(a["odswiez"], list) and all(x in zrodla for x in a["odswiez"])):
            bledy.append(f"{g}.odswiez: lista źródeł z manifestu")
        if "zapas" in a and (a["zapas"] != "rozmowa" or rodzaj != "polecenie"):
            bledy.append(f"{g}.zapas: tylko „rozmowa” przy akcji „polecenie”")
    # własna strona (`strona` + `most`): zakładki z komponentów niepotrzebne, panel pokazuje ramkę na całym ekranie
    strona = m.get("strona")
    widoki = m.get("widoki", [] if strona else None)
    if not isinstance(widoki, list) or not (0 if strona else 1) <= len(widoki) <= 12:
        bledy.append("widoki: 1–12 widoków")
        widoki = []
    ids = set()
    for i, w in enumerate(widoki):
        g = f"widoki[{i}]"
        if not isinstance(w, dict):
            bledy.append(f"{g}: widok to obiekt")
            continue
        for k in sorted(set(w) - KLUCZE_WIDOKU):
            bledy.append(f"{g}: nieznany klucz „{k}”")
        if not ID.fullmatch(str(w.get("id", ""))) or w.get("id") in ids:
            bledy.append(f"{g}.id: jednoznaczne [a-z][a-z0-9_]*")
        ids.add(w.get("id"))
        _tekst(w, "tytul", g, bledy, wymagany=True)
        for k in ("tytul_en", "ikona"):
            _tekst(w, k, g, bledy)
        sekcje = w.get("sekcje")
        if not isinstance(sekcje, list) or not 1 <= len(sekcje) <= 12:
            bledy.append(f"{g}.sekcje: 1–12 sekcji")
            continue
        for j, s in enumerate(sekcje):
            _sekcja(s, f"{g}.sekcje[{j}]", m, bledy)
    naglowek = m.get("naglowek", [])
    if not isinstance(naglowek, list) or len(naglowek) > 3:
        bledy.append("naglowek: najwyżej 3 sekcje")
        naglowek = []
    for j, s in enumerate(naglowek):
        _sekcja(s, f"naglowek[{j}]", m, bledy)
    # aplikacja w rozmowie (domyślna dla agenta ze stałą rozmową): kolejność sekcji jednego widoku i szybkie wpisy
    # nad polem wiadomości; bez nich panel bierze sekcje widoków po kolei i akcje z sekcji „akcje”
    uklad = m.get("uklad", [])
    if not isinstance(uklad, list) or len(uklad) > 16:
        bledy.append("uklad: najwyżej 16 sekcji")
        uklad = []
    for j, s in enumerate(uklad):
        _sekcja(s, f"uklad[{j}]", m, bledy)
    if "szybkie" in m and not (isinstance(m["szybkie"], list) and len(m["szybkie"]) <= 8
                               and all(x in (m.get("akcje") or {}) for x in m["szybkie"])):
        bledy.append("szybkie: najwyżej 8 akcji z manifestu")
    if "swieta" in m:
        _sciezka(m["swieta"], "swieta", zrodla, bledy)
    # natychmiastowa zmiana po szybkim wpisie: {szablon akcji: {klucz źródła: nowa wartość}} z danych źródła
    if "podglad" in m:
        _sciezka(m["podglad"], "podglad", zrodla, bledy)
    if "odpowiedzi" in m and m["odpowiedzi"] not in ODPOWIEDZI:
        bledy.append(f"odpowiedzi: jeden z {', '.join(ODPOWIEDZI)}")
    if "przyrost" in m:
        p = m["przyrost"]
        if not isinstance(p, dict) or set(p) - {"dane", "jednostka"}:
            bledy.append("przyrost: {dane, jednostka}")
        else:
            _sciezka(p.get("dane"), "przyrost.dane", zrodla, bledy)
            if "jednostka" in p and not (isinstance(p["jednostka"], str) and 0 < len(p["jednostka"]) <= 8):
                bledy.append("przyrost.jednostka: 1–8 znaków")
    _strona_i_most(m, zrodla, akcje, profil, bledy)
    return bledy


def _strona_i_most(m: dict, zrodla: dict, akcje: dict, profil: Path | None, bledy: list[str]) -> None:
    strona, most = m.get("strona"), m.get("most")
    if strona is None and most is None:
        return
    if strona is None or most is None:
        bledy.append("strona i most idą razem")
    if strona is not None:
        if not isinstance(strona, str) or not STRONA.fullmatch(strona):
            bledy.append("strona: nazwa pliku <nazwa>.html w app/ profilu")
        elif profil is not None:
            plik = (profil / "app" / strona).resolve()
            if (profil / "app").resolve() not in plik.parents or not plik.is_file():
                bledy.append(f"strona: nie ma app/{strona} w profilu")
            elif plik.stat().st_size > STRONA_MAKS:
                bledy.append(f"strona: app/{strona} ponad {STRONA_MAKS // 1_000_000} MB")
    if most is None:
        return
    if not isinstance(most, dict):
        bledy.append("most: obiekt {stan, wpis, cofnij, zdjecie}")
        return
    for k in sorted(set(most) - KLUCZE_MOSTU):
        bledy.append(f"most: nieznany klucz „{k}”")
    if most.get("stan") not in zrodla:
        bledy.append("most.stan: źródło z manifestu")
    for k, z_polem in (("wpis", True), ("cofnij", False)):
        if k not in most:
            continue
        a = akcje.get(most[k]) if isinstance(most[k], str) else None
        if not isinstance(a, dict) or a.get("rodzaj") != "polecenie" or not isinstance(a.get("polecenie"), list):
            bledy.append(f"most.{k}: akcja „polecenie” z manifestu")
        elif (POLE in a["polecenie"]) != z_polem:
            bledy.append(f"most.{k}: akcja {'z polem {tekst}' if z_polem else 'bez pola {tekst}'}")
        elif "odswiez" in a and a["odswiez"] and most.get("stan") not in a["odswiez"]:
            bledy.append(f"most.{k}: odswiez akcji obejmuje źródło most.stan albo jest puste (polecenie zwraca stan)")
    for k in ("zdjecie", "zdjecie_en"):
        v = most.get(k)
        if k in most and not (isinstance(v, str) and v.strip() and len(v) <= TEKST_MAKS and not any(ord(c) < 32 for c in v)):
            bledy.append(f"most.{k}: tekst 1–{TEKST_MAKS} znaków bez znaków sterujących")


def z_csp(html: str) -> str:
    """Treść strony do `srcdoc` z CSP na samym początku (po `<!doctype>`, żeby nie przejść w tryb quirks)."""
    meta = (f'<meta http-equiv="Content-Security-Policy" content="{STRONA_CSP}">'
            '<meta name="referrer" content="no-referrer">')
    html = html.lstrip("\ufeff")
    d = re.match(r"\s*<!doctype[^>]*>", html, re.I)
    return html[:d.end()] + meta + html[d.end():] if d else "<!doctype html>" + meta + html


def publiczny(m: dict) -> dict:
    """Manifest dla przeglądarki: bez poleceń i limitów (przeglądarka zna tylko identyfikatory)."""
    out = {k: v for k, v in m.items() if k not in ("zrodla", "akcje")}
    out["zrodla"] = {k: {"odswiez_s": z.get("odswiez_s", 0)} for k, z in m["zrodla"].items()}
    out["akcje"] = {k: {x: v for x, v in a.items() if x not in ("polecenie", "limit_s")} for k, a in m.get("akcje", {}).items()}
    return out


def tekst_pola(tekst: Any) -> str:
    """Tekst pola akcji z sieci: jedno zdanie (bez znaków sterujących i nowych linii), 1–300 znaków, nie zaczyna się
    od „-” (skrypt wziąłby go za opcję)."""
    t = " ".join(str(tekst or "").split()) if isinstance(tekst, str) else ""
    if not t or len(t) > TEKST_MAKS or any(ord(c) < 32 or 0x7F <= ord(c) < 0xA0 for c in t) or t.startswith("-"):
        raise BladAplikacji(422, "zle_dane", f"Wpisz jedno zdanie (do {TEKST_MAKS} znaków, bez „-” na początku).",
                            f"Enter one sentence (up to {TEKST_MAKS} characters, not starting with “-”).")
    return t


# ----------------------------------------------------------------------------------------------- aplikacje
class Aplikacje:
    """Manifesty aplikacji agentów z `<home>/profiles/<agent>/app/app.json` (z pamięcią po mtime) i uruchamianie
    zadeklarowanych poleceń w `<jarvo>/workspaces/<agent>`. `nazwy`: agenci floty (tylko oni mogą mieć aplikację).
    `uruchom(argv, timeout=, cwd=, env=, stdin=)`: przenosne.uruchom (testy podają atrapę)."""

    def __init__(self, home: Path | str, jarvo_dir: Path | str, nazwy: Callable[[], list[str]], *,
                 uruchom: Callable, python: str = sys.executable, log: Callable[[str], None] | None = None):
        self.home, self.jarvo_dir = Path(home), Path(jarvo_dir)
        self.nazwy = nazwy
        self.uruchom = uruchom
        self.python = python
        self.log = log or (lambda _m: None)
        self._pamiec: dict[str, tuple[tuple, dict | None]] = {}
        self._strony: dict[str, tuple[tuple, str, str]] = {}     # agent → (plik, mtime, rozmiar), html z CSP, wersja
        self._zamki: dict[str, asyncio.Lock] = {}
        self._naraz = asyncio.Semaphore(2)

    def profil(self, agent: str) -> Path:
        return self.home / "profiles" / agent

    def manifest(self, agent: str) -> dict | None:
        """Sprawdzony manifest agenta albo None (brak agenta, brak aplikacji, zły manifest: w dzienniku)."""
        if not PROFIL.fullmatch(str(agent or "")) or agent not in self.nazwy():
            return None
        plik = self.profil(agent) / MANIFEST
        try:
            st = plik.stat()
        except OSError:
            self._pamiec.pop(agent, None)
            return None
        klucz = (st.st_mtime_ns, st.st_size)
        if agent in self._pamiec and self._pamiec[agent][0] == klucz:
            return self._pamiec[agent][1]
        m = None
        try:
            dane = json.loads(plik.read_text(encoding="utf-8")) if st.st_size <= 200_000 else None
            bledy = sprawdz(dane, self.profil(agent)) if dane is not None else ["za duży"]
            if bledy:
                self.log(f"jarvo-hq: aplikacja {agent}: zły manifest ({'; '.join(bledy[:3])})")
            else:
                m = dane
        except (OSError, ValueError) as exc:
            self.log(f"jarvo-hq: aplikacja {agent}: manifest nieczytelny ({type(exc).__name__})")
        self._pamiec[agent] = (klucz, m)
        return m

    def lista(self) -> list[dict]:
        """Agenci z aplikacją: krótki opis do paska, nagłówka rozmowy i doku na telefonie; aplikacja z własną stroną
        ma `strona_wersja` (skrót treści strony: panel trzyma stronę w pamięci przeglądarki, dopóki wersja się zgadza)."""
        out = []
        for a in self.nazwy():
            m = self.manifest(a)
            if m:
                p = {"agent": a, "nazwa": m["nazwa"], "nazwa_en": m.get("nazwa_en") or m["nazwa"],
                     "ikona": m["ikona"], "akcent": m.get("akcent") or "", "strona": bool(m.get("strona"))}
                if m.get("strona"):
                    try:
                        p["strona_wersja"] = self._strona(a, m)[1]
                    except (OSError, UnicodeDecodeError):
                        pass                                 # zła strona: błąd w dzienniku przy jej otwarciu
                out.append(p)
        return out

    def _wymagaj(self, agent: str) -> dict:
        m = self.manifest(agent)
        if m is None:
            raise BladAplikacji(404, "brak_aplikacji", "Ten agent nie ma aplikacji.", "This agent has no app.")
        return m

    def _most(self, agent: str) -> dict:
        m = self._wymagaj(agent)
        if not m.get("most"):
            raise BladAplikacji(404, "brak_strony", "Ta aplikacja nie ma własnej strony.", "This app has no own page.")
        return m

    def _strona(self, agent: str, m: dict) -> tuple[str, str]:
        """(treść z CSP, wersja) strony z manifestu `m`; plik sprawdzany po rozwiązaniu dowiązań przy każdym odczycie
        (dowiązanie podmienione po wczytaniu manifestu też nie wyjdzie poza `app/`), treść i skrót liczone raz i
        pamiętane po ścieżce, mtime i rozmiarze pliku."""
        katalog = (self.profil(agent) / "app").resolve()
        plik = (katalog / m["strona"]).resolve()
        if katalog not in plik.parents or not plik.is_file():
            raise OSError("poza app/")
        st = plik.stat()
        if st.st_size > STRONA_MAKS:
            raise OSError("za duża")
        klucz = (str(plik), st.st_mtime_ns, st.st_size)
        p = self._strony.get(agent)
        if p and p[0] == klucz:
            return p[1], p[2]
        tresc = z_csp(plik.read_text(encoding="utf-8"))
        wersja = hashlib.sha256(tresc.encode("utf-8")).hexdigest()[:12]
        self._strony[agent] = (klucz, tresc, wersja)
        return tresc, wersja

    def strona(self, agent: str) -> tuple[str, str]:
        """(treść `app/<strona>` z CSP na początku do srcdoc ramki, wersja = skrót treści jak `strona_wersja` listy)."""
        m = self._most(agent)
        try:
            return self._strona(agent, m)
        except (OSError, UnicodeDecodeError) as exc:
            self.log(f"jarvo-hq: aplikacja {agent}: strona nieczytelna ({type(exc).__name__})")
            raise BladAplikacji(500, "zla_strona", "Nie udało się wczytać strony aplikacji.",
                                "Could not load the app page.") from None

    async def most_stan(self, agent: str, utajnij: Callable[[str], str] = str) -> dict:
        m = self._most(agent)
        return {"stan": await self.dane(agent, m["most"]["stan"], utajnij)}

    async def _most_akcja(self, agent: str, klucz: str, tekst: Any, utajnij: Callable[[str], str]) -> tuple[dict, Any]:
        m = self._most(agent)
        most = m["most"]
        if klucz not in most:
            raise BladAplikacji(404, "brak_akcji", "Aplikacja nie ma takiego polecenia.", "The app has no such command.")
        r = await self.akcja(agent, most[klucz], tekst, utajnij)       # zapisy agenta po kolei (zamek w akcja)
        # polecenie, które samo zwraca nowy stan (`{…, stan}`, np. gra.py wpis), oszczędza drugie uruchomienie
        w = r["wynik"]
        if isinstance(w, dict) and "stan" in w:
            stan = w["stan"]
        elif most["stan"] in r["dane"]:
            stan = r["dane"][most["stan"]]
        else:
            stan = await self.dane(agent, most["stan"], utajnij)
        return r, stan

    async def most_wpis(self, agent: str, tekst: Any, utajnij: Callable[[str], str] = str) -> dict:
        """Wpis jednym zdaniem: zapis polecenia `most.wpis` i nowy stan w jednej odpowiedzi. Wynik polecenia w
        konwencji `{wpisy: [{opis}…], nierozpoznane: [...]}`; inny kształt = jeden zapis o treści wpisu."""
        t = tekst_pola(tekst)
        r, stan = await self._most_akcja(agent, "wpis", t, utajnij)
        w = r["wynik"]
        if isinstance(w, dict) and isinstance(w.get("wpisy"), list):
            zapisane = [str(x.get("opis") or x.get("rodzaj") or "") if isinstance(x, dict) else str(x) for x in w["wpisy"]]
            nier = [str(x) for x in w.get("nierozpoznane") or [] if str(x).strip()]
        else:
            zapisane, nier = [t], []
        wynik = {"stan": stan, "zapisane": [x for x in zapisane if x], "nierozpoznane": nier}
        if isinstance(w, dict) and str(w.get("uwaga") or "").strip():   # polecenie nic nie zapisało i mówi dlaczego
            wynik["uwaga"] = str(w["uwaga"]).strip()[:300]
        return wynik

    async def most_cofnij(self, agent: str, utajnij: Callable[[str], str] = str) -> dict:
        _, stan = await self._most_akcja(agent, "cofnij", None, utajnij)
        return {"stan": stan}

    def _env(self) -> dict:
        env = {k: os.environ[k] for k in ENV_PRZEPUSC if os.environ.get(k)}
        env.update({"JARVO_DATA_DIR": str(self.jarvo_dir), "PYTHONIOENCODING": "utf-8", "PYTHONUTF8": "1"})
        return env

    async def _wykonaj(self, agent: str, polecenie: list[str], limit_s: int, tekst: str | None = None) -> tuple[int, bytes, bytes]:
        profil = self.profil(agent).resolve()
        skrypt = (profil / polecenie[0]).resolve()
        if not skrypt.is_file() or (profil / "scripts") not in skrypt.parents:      # symlink na zewnątrz po sprawdzeniu
            raise BladAplikacji(500, "zly_manifest", "Aplikacja wskazuje skrypt spoza profilu agenta.",
                                "The app points to a script outside the agent profile.")
        argv = [self.python, "-I", "-X", "utf8", str(skrypt), *(tekst if x == POLE else x for x in polecenie[1:])]
        cwd = self.jarvo_dir / "workspaces" / agent
        cwd.mkdir(parents=True, exist_ok=True)
        async with self._naraz:
            try:
                return await self.uruchom(argv, timeout=limit_s, cwd=str(cwd), env=self._env(), stdin=subprocess.DEVNULL)
            except asyncio.TimeoutError:
                self.log(f"jarvo-hq: aplikacja {agent}: {polecenie[0]} przerwany po {limit_s} s")
                raise BladAplikacji(504, "za_dlugo", "Agent liczył za długo. Spróbuj za chwilę.",
                                    "The agent took too long. Try again in a moment.") from None
            except OSError as exc:
                self.log(f"jarvo-hq: aplikacja {agent}: {polecenie[0]} nie wystartował ({type(exc).__name__})")
                raise BladAplikacji(502, "polecenie", "Nie udało się uruchomić polecenia aplikacji.",
                                    "Could not run the app command.") from None

    def _blad_polecenia(self, agent: str, polecenie: list[str], kod: int, err: bytes, utajnij: Callable[[str], str]) -> BladAplikacji:
        linia = next((x for x in reversed(err.decode("utf-8", "replace").strip().splitlines()) if x.strip()), "")
        self.log(f"jarvo-hq: aplikacja {agent}: {polecenie[0]} kod {kod}")
        tekst = utajnij(linia)[:300] if linia and "Traceback" not in linia and not linia.startswith("  ") else ""
        return BladAplikacji(502, "polecenie", tekst or "Polecenie aplikacji się nie udało.", tekst or "The app command failed.")

    async def dane(self, agent: str, zrodlo: str, utajnij: Callable[[str], str] = str) -> Any:
        m = self._wymagaj(agent)
        z = m["zrodla"].get(zrodlo) if ID.fullmatch(str(zrodlo or "")) else None
        if z is None:
            raise BladAplikacji(404, "brak_zrodla", "Aplikacja nie ma takich danych.", "The app has no such data.")
        kod, out, err = await self._wykonaj(agent, z["polecenie"], z.get("limit_s", LIMIT_S))
        if kod != 0:
            raise self._blad_polecenia(agent, z["polecenie"], kod, err, utajnij)
        try:
            if len(out) > WYJSCIE_MAKS:
                raise ValueError("za duże")
            return json.loads(out.decode("utf-8"))
        except (ValueError, UnicodeDecodeError):
            self.log(f"jarvo-hq: aplikacja {agent}: {zrodlo} bez JSON")
            raise BladAplikacji(502, "zle_dane_zrodla", "Dane aplikacji przyszły w złym kształcie.",
                                "The app data came in a wrong shape.") from None

    async def akcja(self, agent: str, akcja: str, tekst: Any, utajnij: Callable[[str], str] = str) -> dict:
        m = self._wymagaj(agent)
        a = m.get("akcje", {}).get(akcja) if ID.fullmatch(str(akcja or "")) else None
        if a is None:
            raise BladAplikacji(404, "brak_akcji", "Aplikacja nie ma takiej akcji.", "The app has no such action.")
        if a["rodzaj"] != "polecenie":
            raise BladAplikacji(409, "w_rozmowie", "Ta akcja idzie jako wiadomość do rozmowy z agentem.",
                                "This action is sent as a message to the agent conversation.")
        pole = POLE in a["polecenie"]
        t = tekst_pola(tekst) if pole else None
        zamek = self._zamki.setdefault(agent, asyncio.Lock())
        async with zamek:                            # zapisy jednego agenta po kolei (jedna baza, bez wyścigu)
            kod, out, err = await self._wykonaj(agent, a["polecenie"], a.get("limit_s", LIMIT_S), t)
        if kod != 0:
            raise self._blad_polecenia(agent, a["polecenie"], kod, err, utajnij)
        tresc = out.decode("utf-8", "replace")[:WYJSCIE_MAKS]
        try:
            wynik, napis = json.loads(tresc), ""
        except ValueError:
            wynik, napis = None, utajnij(tresc.strip())[:2000]
        self.log(f"jarvo-hq: aplikacja {agent}: akcja {akcja}")
        # `odswiez: []` = nic do odświeżenia (polecenie zwraca stan samo); bez klucza wszystkie źródła
        odswiez = list(a["odswiez"] if "odswiez" in a else m["zrodla"])
        # nowy stan od razu w odpowiedzi (bez drugiego zapytania przeglądarki); źródło z błędem przeglądarka dociąga sama
        dane = {}
        for z in odswiez:
            try:
                dane[z] = await self.dane(agent, z, utajnij)
            except BladAplikacji:
                pass
        return {"wynik": wynik, "tekst": napis, "odswiez": odswiez, "dane": dane}


# ----------------------------------------------------------------------------------------------- trasy
def dolacz(router, *, trasy, ochrona, aplikacje: Aplikacje, log: Callable[[str], None] | None = None) -> list[str]:
    """Trasy pod /api/plugins/jarvo-hq/: `GET /aplikacje`, `GET /aplikacje/{agent}` (manifest bez poleceń),
    `GET /aplikacje/{agent}/dane/{zrodlo}`, `POST /aplikacje/{agent}/akcje/{akcja}` `{tekst?}`, a dla aplikacji z
    własną stroną `GET /aplikacje/{agent}/strona` (`{html, wersja, csp}` do srcdoc ramki), `GET …/most/stan`,
    `POST …/most/wpis` `{tekst}` i `POST …/most/cofnij` (ochrona zapisu z routera wtyczki, `ochrona.Trasa`). Odczyty
    tylko z karty panelu (`Sec-Fetch-Site`)."""
    log = log or (lambda _m: None)
    sciezki: list[str] = []

    class AkcjaBody(trasy._Model):
        tekst: str | None = None

    def trasa(metoda: str, sciezka: str, **kw):
        sciezki.append(f"{metoda} {sciezka}")
        return router.api_route(sciezka, methods=[metoda], **kw)

    def tylko_ta_strona(request: Request) -> None:
        skad = (request.headers.get("sec-fetch-site") or "").strip().lower()
        if skad and skad not in trasy.ODCZYT_ZRODLA:
            ochrona.ODMOWY["razem"] += 1
            log(f"jarvo-hq: odczyt odrzucony GET {request.url.path} (sec-fetch-site={skad[:20]})")
            raise trasy.BladTrasy(403, "csrf", "Odmowa odczytu: żądanie nie przyszło z panelu Jarvo.",
                                  "Read refused: the request did not come from the Jarvo dashboard.")

    def obsluga(fn):
        import functools

        @functools.wraps(fn)
        async def owiniete(*a, **kw):
            try:
                return await fn(*a, **kw)
            except BladAplikacji as e:
                return trasy.blad(e.status, e.kod, e.pl, e.en)
            except trasy.BladTrasy as e:
                return trasy.blad(e.status, e.kod, e.komunikat, e.komunikat_en, **e.dane)
        return owiniete

    @trasa("GET", "/aplikacje")
    @obsluga
    async def lista(request: Request):
        tylko_ta_strona(request)
        return {"aplikacje": await asyncio.to_thread(aplikacje.lista)}

    @trasa("GET", "/aplikacje/{agent}")
    @obsluga
    async def manifest(agent: str, request: Request):
        tylko_ta_strona(request)
        m = await asyncio.to_thread(aplikacje._wymagaj, agent)
        return {"agent": agent, "manifest": publiczny(m)}

    @trasa("GET", "/aplikacje/{agent}/dane/{zrodlo}")
    @obsluga
    async def dane(agent: str, zrodlo: str, request: Request):
        tylko_ta_strona(request)
        return {"zrodlo": zrodlo, "dane": await aplikacje.dane(agent, zrodlo, ochrona.utajnij)}

    @trasa("POST", "/aplikacje/{agent}/akcje/{akcja}")
    @obsluga
    async def akcja(agent: str, akcja: str, request: Request):
        body = await trasy.czytaj_cialo(request, AkcjaBody, maks=4096)
        return await aplikacje.akcja(agent, akcja, body.tekst, ochrona.utajnij)

    @trasa("GET", "/aplikacje/{agent}/strona")
    @obsluga
    async def strona(agent: str, request: Request):
        tylko_ta_strona(request)
        tresc, wersja = await asyncio.to_thread(aplikacje.strona, agent)
        return {"agent": agent, "html": tresc, "wersja": wersja, "csp": STRONA_CSP}

    @trasa("GET", "/aplikacje/{agent}/most/stan")
    @obsluga
    async def most_stan(agent: str, request: Request):
        tylko_ta_strona(request)
        return await aplikacje.most_stan(agent, ochrona.utajnij)

    @trasa("POST", "/aplikacje/{agent}/most/wpis")
    @obsluga
    async def most_wpis(agent: str, request: Request):
        body = await trasy.czytaj_cialo(request, AkcjaBody, maks=4096)
        return await aplikacje.most_wpis(agent, body.tekst, ochrona.utajnij)

    @trasa("POST", "/aplikacje/{agent}/most/cofnij")
    @obsluga
    async def most_cofnij(agent: str, request: Request):
        await trasy.czytaj_cialo(request, AkcjaBody, maks=4096)
        return await aplikacje.most_cofnij(agent, ochrona.utajnij)

    return sciezki
