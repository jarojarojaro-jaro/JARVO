"""Agenci właściciela: `jarvo agent nowy|lista|wdroz` i ta sama droga z panelu (Ustawienia › Zespół › Nowy agent,
hq/plugin/trasy_aplikacji.py) i z rozmowy z Jarvem (docs/FLEET.md „Agenci właściciela”).

1.12 u kolegi właściciela Jarvo przygotował instrukcję agenta „FutureDoze”, ale agenta we flocie nie było jak dodać:
nowy profil powstawał tylko przez `scripts/new-agent.py` w repo albo w prywatnej nakładce. Teraz:

  jarvo agent nowy --nazwa NAZWA --rola "krótki opis roli" [--instrukcja PLIK|-] [--teraz]
        zapis agenta w `<dane>/jarvo/agenci/` (dane właściciela, poza repo i nakładką, przeżywają `jarvo update`):
        `fleet.yaml` z listą `agents:` (JSON, który jest też poprawnym YAML) i `profiles/jarvo-<slug>/SOUL.md` z rolą
        i instrukcją; potem prośba o wdrożenie dla pomocnika aktualizacji (`<dane>/jarvo/state/agenci-request`).
        `--teraz`: wdrożenie od razu w tym terminalu (jak `jarvo agent wdroz`).
  jarvo agent lista [--json]
        agenci właściciela i stan ostatniego wdrożenia.
  jarvo agent wdroz
        build i instalacja floty (jarvo/wiedza_cli.wdroz_flote), gdy nic nie pracuje (karty, tury, podagenci: ta sama
        lista co `jarvo update`), pod zamkiem aktualizacji; stan w `<dane>/jarvo/state/agenci-wdrozenie.json`.

Build (scripts/build.py, fleetlib.wlasni_agenci z JARVO_AGENCI, które ustawia jarvo/flota.py) robi z wpisu
specjalistę z własną rozmową w panelu (`telegram_topic` = slug), skarbcem `agenci/<agent>/` i katalogiem roboczym;
config, distribution i reszta profilu przychodzą z szablonu repo (`shared/templates/agent-wlasny/`). Sama biblioteka
standardowa: moduł czyta też panel (Python Hermesa) i Jarvo z terminala.
"""
from __future__ import annotations

import json
import os
import re
import sys
import time
import unicodedata
from pathlib import Path
from typing import Callable

from . import przenosne, srodowisko
from .sciezki import Uklad

KATALOG = "agenci"                                    # <dane>/jarvo/agenci
PROSBA = Path("state") / "agenci-request"             # w <dane>/jarvo: prośba o wdrożenie dla pomocnika aktualizacji
STAN = Path("state") / "agenci-wdrozenie.json"
LOG = "agenci-wdrozenie.log"                          # w <logi>: wyjście wdrożenia uruchomionego przez pomocnika
NAZWA_MAKS, ROLA_MAKS, INSTRUKCJA_MAKS = 40, 200, 60_000
CZEKAJ_S, CZEKAJ_MAKS_S = 30.0, 6 * 3600.0            # wdrożenie czeka, aż agenci skończą pracę
ZNACZNIK = "<!-- Jarvo:PROTOCOL -->"                  # scripts/fleetlib.py PROTOCOL_MARKER
NAGLOWEK = ("# Agenci właściciela (jarvo agent nowy, panel: Ustawienia › Zespół › Nowy agent). Plik pisze Jarvo:\n"
            "# JSON, który jest też poprawnym YAML (scripts/fleetlib.py wlasni_agenci). Usunięcie wpisu = agent znika\n"
            "# przy następnym wdrożeniu (jego dane w <dane>/profiles zostają).\n")
# słowa zajęte w rozmowie (@wszyscy, koordynator) poza nazwami floty z buildu
ZAREZERWOWANE = frozenset({"jarvo", "wszyscy", "all", "ja", "ty", "agent", "agenci", "flota"})


class BladAgenta(ValueError):
    """Zły wpis nowego agenta: komunikat po polsku (`pl`) i angielsku (`en`) dla panelu i terminala."""

    def __init__(self, pl: str, en: str, kod: str = "zle_dane"):
        super().__init__(pl)
        self.pl, self.en, self.kod = pl, en, kod


def zloz(s: str) -> str:
    """Jak scripts/fleetlib.py `zloz`: NFKD bez znaków łączących, ł→l, małe litery."""
    s = unicodedata.normalize("NFKD", str(s or ""))
    return "".join(c for c in s if not unicodedata.category(c).startswith("M")).replace("ł", "l").replace("Ł", "L").lower()


def slug(nazwa: str) -> str:
    """„Future Doze!” → „future-doze” (litery i cyfry ASCII, myślnik między słowami, najwyżej 30 znaków)."""
    return re.sub(r"[^a-z0-9]+", "-", zloz(nazwa)).strip("-")[:30].strip("-")


def katalog(u: Uklad) -> Path:
    return u.jarvo_dane / KATALOG


def lista(u: Uklad) -> list[dict]:
    """Wpisy `agents:` z `<dane>/jarvo/agenci/fleet.yaml` (pusta lista bez pliku albo przy złej treści)."""
    try:
        tekst = (katalog(u) / "fleet.yaml").read_text(encoding="utf-8")
        dane = json.loads("\n".join(x for x in tekst.splitlines() if not x.lstrip().startswith("#")) or "{}")
    except (OSError, ValueError):
        return []
    return [a for a in (dane.get("agents") or []) if isinstance(a, dict)] if isinstance(dane, dict) else []


def zajete(u: Uklad) -> set[str]:
    """Nazwy, uchwyty i aliasy floty z ostatniego buildu (fleet.json panelu) i agentów właściciela, złożone (zloz)."""
    flota = srodowisko.wczytaj_json(u.build / "plugins" / "jarvo-hq" / "dashboard" / "fleet.json")
    slowa = set(ZAREZERWOWANE)
    for a in (flota.get("agents") or []) if isinstance(flota, dict) else []:
        if isinstance(a, dict):
            slowa |= {zloz(x) for x in [a.get("name"), a.get("handle"), a.get("short"), *(a.get("aliasy") or [])] if x}
    for a in lista(u):
        slowa |= {zloz(x) for x in (a.get("name"), a.get("handle"), a.get("hq_short")) if x}
    return slowa


def _jedna_linia(tekst: str) -> str:
    return " ".join(str(tekst or "").split())


def soul(nazwa: str, rola: str, instrukcja: str) -> str:
    """SOUL.md agenta: kim jest, rola, instrukcja właściciela i znacznik protokołu floty (build dokleja tam protokół
    i kalibrację pod model)."""
    instrukcja = str(instrukcja or "").replace(ZNACZNIK, "").strip()
    czesci = [f"# {nazwa}", "",
              f"Jestem {nazwa}, agent we flocie Jarva. Moja rola: {rola}. Szefem jest @@WLASCICIEL@@: daje cel i ma "
              "ostatnie słowo. Szefem floty jest Jarvo: zleca mi zadania i ocenia wyniki, a pracę innych agentów "
              "zamawiam przez niego.", "",
              "## Głos",
              "Piszę w języku rozmówcy, krótko i konkretnie: najpierw wynik, potem szczegóły. Nie zgaduję faktów; "
              "czego nie wiem, sprawdzam albo mówię wprost.", ""]
    if instrukcja:
        czesci += ["## Instrukcja od @@WLASCICIEL_D@@", "", instrukcja, ""]
    return "\n".join(czesci + [ZNACZNIK, ""])


def nowy(u: Uklad, nazwa: str, rola: str, instrukcja: str = "", *, zegar: Callable[[], float] = time.time) -> dict:
    """Zapis nowego agenta właściciela (SOUL.md, potem wpis w fleet.yaml); zwraca wpis. BladAgenta przy złych danych
    albo zajętej nazwie. Nie wdraża: to robi `zlec_wdrozenie` (pomocnik) albo `wdroz`."""
    nazwa, rola = _jedna_linia(nazwa), _jedna_linia(rola)
    instrukcja = str(instrukcja or "").replace("\r\n", "\n").strip()
    s = slug(nazwa)
    if not 2 <= len(nazwa) <= NAZWA_MAKS or len(s) < 2:
        raise BladAgenta(f"Nazwa agenta: od 2 do {NAZWA_MAKS} znaków, w tym co najmniej dwie litery albo cyfry.",
                         f"Agent name: 2 to {NAZWA_MAKS} characters, with at least two letters or digits.")
    if not 3 <= len(rola) <= ROLA_MAKS:
        raise BladAgenta(f"Opis roli: od 3 do {ROLA_MAKS} znaków, jednym zdaniem.",
                         f"Role: 3 to {ROLA_MAKS} characters, one sentence.")
    if len(instrukcja) > INSTRUKCJA_MAKS:
        raise BladAgenta(f"Instrukcja jest za długa (najwyżej {INSTRUKCJA_MAKS // 1000} tys. znaków).",
                         f"The instructions are too long (at most {INSTRUKCJA_MAKS // 1000}k characters).")
    imie, uchwyt = f"jarvo-{s}", s.replace("-", "")[:20]
    if {imie, s, uchwyt, zloz(nazwa)} & zajete(u):
        raise BladAgenta(f"Agent o nazwie „{nazwa}” już jest we flocie. Wybierz inną nazwę.",
                         f"An agent named “{nazwa}” is already in the fleet. Pick another name.", "zajete")
    wpis = {"name": imie, "title": nazwa, "hq_short": nazwa, "hq_label": nazwa, "handle": uchwyt, "rola": rola,
            "description": rola, "oddaj_gdy": rola, "telegram_topic": s, "model_tier": "strong",
            "delegation_tier": "fast", "autonomy_max": "A1", "hq_room": "office",
            "en": {"title": nazwa, "rola": rola, "description": rola},
            "utworzony": time.strftime("%Y-%m-%d %H:%M", time.localtime(zegar()))}
    przenosne.zapisz_atomowo(katalog(u) / "profiles" / imie / "SOUL.md", soul(nazwa, rola, instrukcja))
    przenosne.zapisz_atomowo(katalog(u) / "fleet.yaml",
                             NAGLOWEK + json.dumps({"agents": [*lista(u), wpis]}, ensure_ascii=False, indent=1) + "\n")
    return wpis


# ---------------------------------------------------------------- wdrożenie

def stan(u: Uklad) -> dict:
    """Ostatnie wdrożenie: {stan: czeka|wdraza|gotowe|blad, agenci, at, opis} albo {} (nic nie zlecono)."""
    d = srodowisko.wczytaj_json(u.jarvo_dane / STAN)
    if not isinstance(d, dict):
        return {}
    if d.get("stan") == "gotowe" and prosba(u):
        return {**d, "stan": "czeka", "opis": "czeka na kolejny przebieg wdrożenia"}
    return d


def _zapisz_stan(u: Uklad, **pola) -> dict:
    d = {**stan(u), **pola, "at": time.time()}
    przenosne.zapisz_atomowo(u.jarvo_dane / STAN, json.dumps(d, ensure_ascii=False, indent=1) + "\n")
    return d


def zlec_wdrozenie(u: Uklad) -> dict:
    """Prośba o wdrożenie dla pomocnika aktualizacji (usługa `aktualizacje` nadzorcy uruchamia `jarvo agent wdroz`
    w tle, aktualizacja.pomocnik); stan „czeka”."""
    przenosne.zapisz_atomowo(u.jarvo_dane / PROSBA, f"{time.time()}\n")
    return _zapisz_stan(u, stan="czeka", agenci=[a.get("name") for a in lista(u)], opis="")


def prosba(u: Uklad) -> bool:
    return (u.jarvo_dane / PROSBA).is_file()


def wez_prosbe(u: Uklad) -> bool:
    """Pomocnik bierze prośbę (plik znika); True = była."""
    try:
        (u.jarvo_dane / PROSBA).unlink()
        return True
    except OSError:
        return False


def wdroz(u: Uklad, ot, *, log: Callable[[str], None] = print, czekaj: Callable[[float], None] = time.sleep,
          zegar: Callable[[], float] = time.monotonic) -> int:
    """`jarvo agent wdroz`: czeka, aż agenci skończą pracę (najwyżej CZEKAJ_MAKS_S), potem pod zamkiem aktualizacji
    build i instalacja floty z restartem bramy i panelu przez nadzorcę. 0 = gotowe, 1 = błąd, 75 = trwa aktualizacja
    (ta i tak wdroży agentów)."""
    from . import aktualizacja, wiedza_cli
    koniec, zglosil = zegar() + CZEKAJ_MAKS_S, False
    try:
        while praca := aktualizacja.karty_w_toku(u):
            if zegar() >= koniec:
                raise aktualizacja.BladAktualizacji("Agenci nadal pracują. Ponów wdrożenie po zakończeniu pracy.")
            if not zglosil:
                log(f"Agenci pracują ({'; '.join(praca[:3])}): wdrożę nowych agentów, gdy skończą.")
                _zapisz_stan(u, stan="czeka", opis="czeka na koniec pracy agentów")
                zglosil = True
            czekaj(CZEKAJ_S)
    except aktualizacja.BladAktualizacji as e:
        _zapisz_stan(u, stan="blad", opis=str(e))
        log(f"BŁĄD: {e}")
        return 1
    zamek = przenosne.Zamek(u.stan / aktualizacja.ZAMEK, czekaj=False)
    for proba in range(6):                    # trwa() pomocnika bierze blokadę na chwilę: to jeszcze nie aktualizacja
        try:
            zamek.__enter__()
            break
        except BlockingIOError:
            if proba == 5:
                log("Trwa aktualizacja Jarva: nowi agenci wejdą razem z nią.")
                _zapisz_stan(u, stan="czeka", opis="trwa aktualizacja")
                return 75
            czekaj(0.2)
    try:
        _zapisz_stan(u, stan="wdraza", opis="")
        wynik = wiedza_cli.wdroz_flote(u, ot, log=log)
        # Lista właściciela może urosnąć podczas budowy. Potwierdzeniem jest raport instalatora.
        zainstalowani = set(wynik["agenci"])
        nazwy = [a["name"] for a in lista(u) if a.get("name")]
        gotowi = [n for n in nazwy if n in zainstalowani]
        if prosba(u):
            _zapisz_stan(u, stan="czeka", agenci=gotowi, opis="czeka na kolejny przebieg wdrożenia")
            log("Nowe zgłoszenie czeka na kolejne wdrożenie.")
            return 0
        if len(gotowi) != len(nazwy):
            opis = "Instalacja pominęła: " + ", ".join(n for n in nazwy if n not in zainstalowani)
            _zapisz_stan(u, stan="blad", agenci=gotowi, opis=opis)
            log(opis)
            return 1
        _zapisz_stan(u, stan="gotowe", agenci=gotowi, opis="")
    except Exception as e:                    # noqa: BLE001 - błąd idzie do panelu i terminala, flota działa dalej
        opis = f"{type(e).__name__}: {str(e)[-400:]}"
        _zapisz_stan(u, stan="blad", opis=opis)
        log(f"BŁĄD: wdrożenie agentów nie przeszło ({opis}). Poprzednia flota działa dalej.")
        return 1
    finally:
        zamek.__exit__(None, None, None)
    log(f"Gotowe: agenci właściciela we flocie ({', '.join(nazwy) or 'brak'}); "
        f"zrestartowane: {', '.join(wynik.get('zrestartowane') or []) or 'nic'}.")
    return 0


def uruchom_w_tle(u: Uklad, ot) -> int | None:
    """Pomocnik aktualizacji: `jarvo agent wdroz` jako osobny proces (przeżywa restart panelu i nadzorcy), wyjście
    w `<logi>/agenci-wdrozenie.log`. PID albo None, gdy start się nie udał (stan „blad”)."""
    from . import aktualizacja, instalator
    from .odinstalowanie import env_podprocesu
    try:
        return ot.uruchom_w_tle(aktualizacja.argv_w_tle(u, ot.env, "agent", "wdroz"),
                                env_podprocesu(u, instalator.env_floty(ot.env)), u.logi / LOG)
    except OSError as e:
        _zapisz_stan(u, stan="blad", opis=f"jarvo agent wdroz nie wystartował ({e})"[:300])
        return None


# ---------------------------------------------------------------- polecenia

def _instrukcja(zrodlo: str | None) -> str:
    if not zrodlo:
        return ""
    if zrodlo == "-":
        return sys.stdin.read()
    return Path(zrodlo).expanduser().read_text(encoding="utf-8", errors="replace")


def polecenie_nowy(u: Uklad, a, _reszta, ot) -> int:
    try:
        wpis = nowy(u, a.nazwa, a.rola, _instrukcja(a.instrukcja))
    except OSError as e:
        print(f"Nie czytam instrukcji {a.instrukcja} ({e.strerror or e}). Nic nie zmieniłem.", file=sys.stderr)
        return 2
    except BladAgenta as e:
        print(f"{e.pl} Nic nie zmieniłem.", file=sys.stderr)
        return 2
    print(f"Zapisany agent {wpis['title']} (@{wpis['handle']}, profil {wpis['name']}) w {katalog(u)}.")
    # agent floty w swojej turze nie wdraża sam: wdrożenie czeka na koniec pracy agentów, także jego własnej tury
    if a.teraz and not os.environ.get("HERMES_HOME"):
        return wdroz(u, ot)
    zlec_wdrozenie(u)
    print("Wdrożenie zlecone: Jarvo zbuduje flotę, gdy agenci skończą bieżącą pracę (kilka minut). Potem agent "
          "ma własną rozmowę w lewej kolumnie panelu. Stan: jarvo agent lista.")
    return 0


def polecenie_lista(u: Uklad, a, _reszta, _ot) -> int:
    agenci, s = lista(u), stan(u)
    if a.json:
        print(json.dumps({"agenci": agenci, "wdrozenie": s, "prosba": prosba(u)}, ensure_ascii=False, indent=1))
        return 0
    if not agenci:
        print("Nie masz jeszcze własnych agentów. Nowy: jarvo agent nowy --nazwa NAZWA --rola \"opis roli\".")
    for x in agenci:
        print(f"- {x.get('title')} (@{x.get('handle')}, {x.get('name')}): {x.get('rola')}")
    if s:
        print(f"Wdrożenie: {s.get('stan')}" + (f" ({s['opis']})" if s.get("opis") else "") + ".")
    return 0


def polecenie_wdroz(u: Uklad, _a, _reszta, ot) -> int:
    return wdroz(u, ot)


def dodaj_polecenia(sub) -> None:
    s = sub.add_parser("agent", help="własni agenci: nowy, lista, wdroz (ta sama droga co Nowy agent w panelu)")
    s.set_defaults(funkcja=polecenie_lista, json=False)
    t = s.add_subparsers(dest="agent_polecenie", metavar="polecenie", title="polecenia")
    k = t.add_parser("nowy", help="nowy agent z własną rozmową w panelu (zapis w danych właściciela i wdrożenie)")
    k.add_argument("--nazwa", required=True, help="nazwa agenta w panelu, np. FutureDoze")
    k.add_argument("--rola", required=True, help="krótki opis roli, jednym zdaniem")
    k.add_argument("--instrukcja", metavar="PLIK", help="instrukcja agenta z pliku (Markdown albo tekst); - = wejście")
    k.add_argument("--teraz", action="store_true", help="wdróż od razu w tym terminalu (domyślnie robi to pomocnik)")
    k.set_defaults(funkcja=polecenie_nowy)
    k = t.add_parser("lista", help="agenci właściciela i stan wdrożenia")
    k.add_argument("--json", action="store_true", help="wynik w JSON")
    k.set_defaults(funkcja=polecenie_lista)
    t.add_parser("wdroz", help="build i instalacja floty z agentami właściciela, gdy nic nie pracuje"
                 ).set_defaults(funkcja=polecenie_wdroz)
