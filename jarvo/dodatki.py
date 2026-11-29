"""Dodatki lekkiej instalacji: `jarvo dodatki [nazwa…|--wszystkie]` (docs/INSTALER.md „Lekka instalacja”).

Lekka instalacja (JARVO_LEKKA=1 przy instalacji) ma tylko rdzeń z sekcji `lekka` manifestu (vendor/natywne.yaml):
Hermesa z venvem, Pythona 3.13, uv, git, Node.js dla frontu panelu, ripgrep, jq, Lightpandę i agent-browsera. Dodatki
z tej sekcji (narzedzia, lektor, ocr, seo, dokumenty, media) doinstalowuje to polecenie bez ponownej instalacji:
dopisuje je do JARVO_DODATKI i uruchamia instalator aktywnej wersji z opcjami tej instalacji (jak `jarvo update`:
aktualizacja.opcje_instalacji), więc gotowe części zostają, nowe pobierają się z sumą z manifestu, a programy floty,
środowisko procesów i flota dostają nowe narzędzia; serwis startuje od nowa. Wybór zostaje w `<stan>/ustawienia.json`,
więc ponowna instalacja i `jarvo update` go trzymają. Samo `jarvo dodatki` pokazuje profil, dodatki i miejsce, które
zajmą (tylko odczyt). `jarvo status` i `jarvo doctor` biorą stąd wiersz o profilu: brak dodatku to informacja, nie błąd.
"""
from __future__ import annotations

import sys
from pathlib import Path

from . import instalator, manifest, sciezki, srodowisko
from .instalator import Otoczenie
from .sciezki import Uklad

POLECENIE = "jarvo dodatki"


def _platforma() -> str | None:
    try:
        return sciezki.platforma()
    except sciezki.BladUkladu:
        return None


def miejsce(u: Uklad, app: Path, platforma: str, nazwy: list[str]) -> int:
    """Bajty, które zostaną na dysku po doinstalowaniu dodatków `nazwy` (części, których jeszcze nie ma; wspólne,
    np. Python 3.12 i venv narzędzi, liczone raz): instalator.potrzebne_miejsce bez Hermesa i floty."""
    sekcja = manifest.lekka(app).get("dodatki") or {}
    czesci = {s: frozenset(n for d in nazwy for n in (sekcja.get(d) or {}).get(s) or ())
              for s in instalator.SEKCJE_CZESCI}
    profil = instalator.Profil(lekka=True, czesci=czesci)
    return sum(p.zostaje for p in instalator.potrzebne_miejsce(u, app, platforma, profil=profil,
                                                                hermes_i_flota=False))


def stan(u: Uklad, app: Path | None = None, platforma: str | None = None, *, z_miejscem: bool = False) -> dict:
    """{"profil": "lekka" | "pełna", "dodatki": {nazwa: {"opis", "jest", "brakuje", opcjonalnie "miejsce"}}}: dodatki
    sekcji `lekka` manifestu aktywnej wersji i ich wpisy w narzedzia.json. Tylko odczyt; bez manifestu same profil."""
    app = Path(app) if app else instalator.katalog_aplikacji(u)
    platforma = platforma or _platforma()
    wynik: dict = {"profil": "lekka" if instalator.jest_lekka(u) else "pełna", "dodatki": {}}
    if not platforma:
        return wynik
    try:
        sekcja = manifest.lekka(app).get("dodatki") or {}
        braki = instalator.braki_dodatkow(u, app, platforma)
    except (OSError, ValueError, KeyError):
        return wynik
    for nazwa, wpis in sekcja.items():
        brak = braki.get(nazwa) or []
        d = {"opis": str((wpis or {}).get("opis") or ""), "jest": not brak, "brakuje": brak}
        if z_miejscem and brak:
            d["miejsce"] = miejsce(u, app, platforma, [nazwa])
        wynik["dodatki"][nazwa] = d
    return wynik


def opis(st: dict) -> str:
    """Wiersz profilu do `jarvo status` i `jarvo doctor`."""
    if st.get("profil") != "lekka":
        return "pełna (wszystkie części instalacji)"
    jest = [n for n, d in st["dodatki"].items() if d["jest"]]
    brak = [n for n, d in st["dodatki"].items() if not d["jest"]]
    tekst = f"lekka, dodatki: {', '.join(jest) or 'brak'}"
    if brak:
        tekst += f"; nie zainstalowane: {', '.join(brak)} ({POLECENIE} <nazwa>)"
    return tekst


def sprawdzenie(u: Uklad) -> dict:
    """Wynik `jarvo doctor`: profil i dodatki, których nie ma, zawsze jako informacja („ok”)."""
    return {"nazwa": "profil instalacji", "stan": "ok", "opis": opis(stan(u)), "rada": ""}


def wypisz_liste(st: dict) -> None:
    lekka = st["profil"] == "lekka"
    print("Profil instalacji: " + ("lekka (JARVO_LEKKA=1 w <stan>/ustawienia.json)" if lekka else
                                   "pełna (dodatki są częścią instalacji)"))
    if not st["dodatki"]:
        print("Ta wersja Jarva nie ma dodatków lekkiej instalacji.")
        return
    szer = max(len(n) for n in st["dodatki"])
    for nazwa, d in st["dodatki"].items():
        rozmiar = f" (ok. {instalator.gb(d['miejsce'])} GB na dysku)" if d.get("miejsce") else ""
        print(f"  [{'jest' if d['jest'] else 'brak'}]  {nazwa:<{szer}}  {d['opis']}{rozmiar}")
    if lekka and any(not d["jest"] for d in st["dodatki"].values()):
        print(f"Doinstalowanie: {POLECENIE} <nazwa> [<nazwa>…] albo {POLECENIE} --wszystkie.")


def polecenie(u: Uklad, a, _reszta, ot: Otoczenie) -> int:
    """`jarvo dodatki`: bez nazw lista (tylko odczyt), z nazwami albo --wszystkie instalacja (instalator aktywnej
    wersji z JARVO_DODATKI uzupełnionym o nowe dodatki). Kod 2 = nieznana nazwa."""
    if not srodowisko.biezace(u).get("app"):
        print(f"Jarvo nie jest zainstalowane w {u.root}. Lekka instalacja: JARVO_LEKKA=1 przed `bash` w poleceniu "
              "instalacji (docs/INSTALER.md).", file=sys.stderr)
        return 1
    app = instalator.katalog_aplikacji(u)
    platforma = _platforma()
    sekcja = manifest.lekka(app).get("dodatki") or {}
    nazwy = instalator.lista_dodatkow(" ".join(a.nazwy or []))
    if not nazwy and not a.wszystkie:
        wypisz_liste(stan(u, app, platforma, z_miejscem=True))
        return 0
    nieznane = [n for n in nazwy if n not in sekcja]
    if nieznane:
        print(f"Nie znam dodatku: {', '.join(nieznane)}. Są: {', '.join(sekcja) or 'żadne'} (albo --wszystkie).",
              file=sys.stderr)
        return 2
    if not instalator.jest_lekka(u):
        print("To pełna instalacja: dodatki już w niej są (brakujące części naprawi `jarvo instaluj`).")
        return 0
    if not platforma:
        print("Nie znam platformy tego komputera: dodatków nie doinstaluję.", file=sys.stderr)
        return 1
    st = stan(u, app, platforma)
    chciane = list(sekcja) if a.wszystkie else nazwy
    nowe = [n for n in chciane if not st["dodatki"].get(n, {}).get("jest")]
    if not nowe:
        print(f"Już są: {', '.join(chciane)}.")
        return 0
    zapisane = instalator.lista_dodatkow(instalator.ustawienia(u).get(instalator.ZMIENNA_DODATKOW, ""))
    wartosc = (instalator.WSZYSTKIE_DODATKI if a.wszystkie or instalator.WSZYSTKIE_DODATKI in zapisane else
               ",".join(dict.fromkeys([*zapisane, *nowe])))
    ot.env[instalator.ZMIENNA_LEKKA] = "1"
    ot.env[instalator.ZMIENNA_DODATKOW] = wartosc
    print(f"Doinstalowuję: {', '.join(nowe)} (ok. {instalator.gb(miejsce(u, app, platforma, nowe))} GB na dysku). "
          "Instalator zostawia gotowe części i uruchamia serwis od nowa.", flush=True)
    opcje, _ = ot.modul("aktualizacja").opcje_instalacji(u, ot)
    return instalator.instaluj(u, app, autostart="--bez-autostartu" not in opcje, start="--bez-startu" not in opcje,
                               bez_path="--bez-path" in opcje, otoczenie=ot)


def dodaj_polecenia(sub) -> None:
    s = sub.add_parser("dodatki", help="dodatki lekkiej instalacji: lista albo doinstalowanie (ocr, lektor, media…)",
                       description="Bez nazw: profil instalacji i dodatki z miejscem na dysku. Z nazwami albo "
                       "--wszystkie: doinstalowanie bez ponownej instalacji (instalator aktywnej wersji z opcjami tej "
                       "instalacji; wybór zostaje na `jarvo update`).")
    s.add_argument("nazwy", nargs="*", metavar="nazwa", help="dodatki do doinstalowania (lista: jarvo dodatki)")
    s.add_argument("--wszystkie", action="store_true", help="wszystkie dodatki (także te, które dojdą w nowych wersjach)")
    s.set_defaults(funkcja=polecenie)
