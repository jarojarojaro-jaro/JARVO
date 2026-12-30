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
specjalistę z własną rozmową w panelu, skarbcem `agenci/<agent>/` i katalogiem roboczym;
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

from . import angielski, proces, przenosne, srodowisko
from .sciezki import Uklad

KATALOG = "agenci"                                    # <dane>/jarvo/agenci
PROSBA = Path("state") / "agenci-request"             # w <dane>/jarvo: prośba o wdrożenie dla pomocnika aktualizacji
STAN = Path("state") / "agenci-wdrozenie.json"
LOG = "agenci-wdrozenie.log"                          # w <logi>: wyjście wdrożenia uruchomionego przez pomocnika
ZYWE = Path("state") / "agenci-wdrozenie.lock"        # zajęty = wdrożenie działa (jedno naraz)
ZAMEK_ZAPISU = Path("state") / "agenci-zapis.lock"    # odczyt i zapis listy agentów albo stanu wdrożenia razem
W_TOKU = ("czeka", "wdraza")
PRZERWANE = "wdrożenie zostało przerwane"
START_S = 120.0                                       # tyle proces wdrożenia ma na start, zanim uznamy go za przerwany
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
    """Wpisy `agents:` z `<dane>/jarvo/agenci/fleet.yaml`; bez pliku pusto. Plik nieczytelny albo z błędem to
    BladAgenta, nie pusta lista: następny zapis skasowałby z niego wszystkich agentów."""
    plik = katalog(u) / "fleet.yaml"

    def zly(pl: str, en: str) -> BladAgenta:
        return BladAgenta(f"Nie czytam listy agentów {plik} ({pl}). Popraw plik; do tego czasu nic w nim nie zmienię.",
                          f"Cannot read the agent list {plik} ({en}). Fix the file; until then I will not change it.",
                          "zly_plik")
    try:
        tekst = przenosne.czytaj_tekst(plik)
        # komentarze jako puste wiersze: numer wiersza w opisie błędu zgadza się z plikiem
        dane = json.loads("\n".join("" if x.lstrip().startswith("#") else x for x in tekst.splitlines()).rstrip()
                          or "{}")
    except FileNotFoundError:
        return []
    except json.JSONDecodeError as e:
        raise zly(f"błąd zapisu w wierszu {e.lineno}, znak {e.colno}",
                  f"syntax error in line {e.lineno}, column {e.colno}") from None
    except UnicodeDecodeError:
        raise zly("to nie jest tekst w UTF-8", "it is not UTF-8 text") from None
    except OSError as e:
        raise zly(e.strerror or str(e), e.strerror or str(e)) from None
    agenci = dane.get("agents") or [] if isinstance(dane, dict) else None
    if not isinstance(agenci, list) or not all(isinstance(a, dict) for a in agenci):
        raise zly("agents: ma być listą wpisów", "agents: must be a list of entries")
    return agenci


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
              "ostatnie słowo. Szefem floty jest Jarvo: zleca mi zadania, a pracę innych agentów "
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
    wpis = {"name": imie, "title": nazwa, "hq_short": nazwa, "hq_label": nazwa, "handle": uchwyt, "rola": rola,
            "description": rola, "oddaj_gdy": rola, "model_tier": "strong",
            "delegation_tier": "fast", "autonomy_max": "A1", "hq_room": "office",
            "en": {"title": nazwa, "rola": rola, "description": rola},
            "utworzony": time.strftime("%Y-%m-%d %H:%M", time.localtime(zegar()))}
    with przenosne.Zamek(u.jarvo_dane / ZAMEK_ZAPISU):    # dwa równoczesne dodania: bez zamka ginęło jedno
        agenci = lista(u)
        if {imie, s, uchwyt, zloz(nazwa)} & zajete(u):
            raise BladAgenta(f"Agent o nazwie „{nazwa}” już jest we flocie. Wybierz inną nazwę.",
                             f"An agent named “{nazwa}” is already in the fleet. Pick another name.", "zajete")
        przenosne.zapisz_atomowo(katalog(u) / "profiles" / imie / "SOUL.md", soul(nazwa, rola, instrukcja))
        przenosne.zapisz_atomowo(katalog(u) / "fleet.yaml", NAGLOWEK
                                 + json.dumps({"agents": [*agenci, wpis]}, ensure_ascii=False, indent=1) + "\n")
    return wpis


# ---------------------------------------------------------------- wdrożenie

def _zajety(plik: Path) -> bool:
    if not plik.is_file():
        return False
    try:
        with przenosne.Zamek(plik, czekaj=False):
            return False
    except BlockingIOError:
        return True


def _trwa(u: Uklad, at: object) -> bool:
    """Czy zapisane „czeka” albo „wdraza” ma wykonawcę: proces właśnie startuje, działa, albo robi to aktualizacja."""
    from . import aktualizacja
    return (isinstance(at, (int, float)) and abs(time.time() - at) < START_S) or _zajety(u.jarvo_dane / ZYWE) \
        or _zajety(u.stan / aktualizacja.ZAMEK)


def stan(u: Uklad) -> dict:
    """Ostatnie wdrożenie: {stan: czeka|wdraza|gotowe|blad, agenci, at, opis} albo {} (nic nie zlecono). Wdrożenie,
    którego nikt już nie robi (proces zabity, restart komputera), to „blad”, a nie czekanie bez końca."""
    d = srodowisko.wczytaj_json(u.jarvo_dane / STAN)
    if not isinstance(d, dict):
        return {}
    if prosba(u):
        opis = "czeka na kolejny przebieg wdrożenia"
        return {**d, "stan": "czeka", "opis": opis, "opis_en": angielski.opis(opis)} if d.get("stan") == "gotowe" else d
    if d.get("stan") in W_TOKU and not _trwa(u, d.get("at")):
        return {**d, "stan": "blad", "opis": PRZERWANE, "opis_en": angielski.opis(PRZERWANE)}
    return d


def _zapisz_stan(u: Uklad, **pola) -> dict:
    if "opis" in pola and "opis_en" not in pola:
        pola["opis_en"] = angielski.opis(pola["opis"], "agenci-wdrozenie")
    with przenosne.Zamek(u.jarvo_dane / ZAMEK_ZAPISU):
        d = {**srodowisko.wczytaj_json(u.jarvo_dane / STAN), **pola, "at": time.time()}
        przenosne.zapisz_atomowo(u.jarvo_dane / STAN, json.dumps(d, ensure_ascii=False, indent=1) + "\n")
    return d


def zlec_przebudowe(u: Uklad) -> None:
    """Jedna przebudowa floty, gdy agenci skończą bieżącą pracę (pomocnik aktualizacji), bez zmiany listy agentów."""
    przenosne.zapisz_atomowo(u.jarvo_dane / PROSBA, f"{time.time()}\n")


def zlec_wdrozenie(u: Uklad) -> dict:
    """Prośba o wdrożenie dla pomocnika aktualizacji (usługa `aktualizacje` nadzorcy uruchamia `jarvo agent wdroz`
    w tle, aktualizacja.pomocnik); stan „czeka”."""
    nazwy = [a.get("name") for a in lista(u)]
    zlec_przebudowe(u)
    return _zapisz_stan(u, stan="czeka", agenci=nazwy, opis="")


def prosba(u: Uklad) -> bool:
    return (u.jarvo_dane / PROSBA).is_file()


def wez_prosbe(u: Uklad) -> bool:
    """Pomocnik bierze prośbę (plik znika); True = była. Stan „czeka” powstaje, zanim prośba zniknie, więc panel nie
    zobaczy w międzyczasie wyniku poprzedniego wdrożenia."""
    if not prosba(u):
        return False
    _zapisz_stan(u, stan="czeka", opis="")
    try:
        (u.jarvo_dane / PROSBA).unlink()
        return True
    except OSError:
        return False


def wdroz(u: Uklad, ot, *, log: Callable[[str], None] = print, czekaj: Callable[[float], None] = time.sleep,
          zegar: Callable[[], float] = time.monotonic) -> int:
    """`jarvo agent wdroz`: czeka, aż agenci skończą pracę (najwyżej CZEKAJ_MAKS_S), potem pod zamkiem aktualizacji
    build i instalacja floty z restartem bramy i panelu przez nadzorcę. 0 = gotowe, 1 = błąd, 75 = robi to już inne
    wdrożenie albo trwa aktualizacja (prośba zostaje, więc po niej ruszy jeszcze jedno). Przerwane (Ctrl+C, SIGTERM)
    zostawia stan „blad”."""
    zycie = przenosne.Zamek(u.jarvo_dane / ZYWE, czekaj=False)
    if not _wez_zamek(zycie, czekaj):
        if srodowisko.wczytaj_json(u.jarvo_dane / STAN).get("stan") == "wdraza":
            zlec_przebudowe(u)                # tamto już buduje: agent dopisany w tej chwili mógł się nie załapać
        log("Wdrożenie agentów już trwa: ten przebieg mu ustępuje.")
        return 75
    try:
        with proces.sygnaly_konca():
            return _wdroz(u, ot, log=log, czekaj=czekaj, zegar=zegar)
    except BaseException:
        if srodowisko.wczytaj_json(u.jarvo_dane / STAN).get("stan") in W_TOKU:
            _zapisz_stan(u, stan="blad", opis=PRZERWANE)
        raise
    finally:
        zycie.__exit__(None, None, None)


def _wez_zamek(zamek: przenosne.Zamek, czekaj: Callable[[float], None]) -> bool:
    """Zamek bez czekania; kilka prób, bo odczyt stanu (`_trwa`, aktualizacja.trwa) bierze go na chwilę."""
    for proba in range(6):
        try:
            zamek.__enter__()
            return True
        except BlockingIOError:
            if proba < 5:
                czekaj(0.2)
    return False


def _wdroz(u: Uklad, ot, *, log: Callable[[str], None], czekaj: Callable[[float], None],
           zegar: Callable[[], float]) -> int:
    from . import aktualizacja, instalator, wiedza_cli
    koniec, zglosil = zegar() + CZEKAJ_MAKS_S, False
    try:
        lista(u)
        while praca := aktualizacja.karty_w_toku(u):
            if zegar() >= koniec:
                raise aktualizacja.BladAktualizacji("Agenci nadal pracują. Ponów wdrożenie po zakończeniu pracy.")
            if not zglosil:
                log(f"Agenci pracują ({'; '.join(praca[:3])}): wdrożę nowych agentów, gdy skończą.")
                _zapisz_stan(u, stan="czeka", opis="czeka na koniec pracy agentów")
                zglosil = True
            czekaj(CZEKAJ_S)
    except BladAgenta as e:
        _zapisz_stan(u, stan="blad", opis=e.pl, opis_en=e.en)
        log(f"ERROR: {e.en}" if angielski.jezyk() == "en" else f"BŁĄD: {e.pl}")
        return 1
    except aktualizacja.BladAktualizacji as e:
        _zapisz_stan(u, stan="blad", opis=str(e))
        log(f"BŁĄD: {e}")
        return 1
    zamek = przenosne.Zamek(u.stan / aktualizacja.ZAMEK, czekaj=False)
    if not _wez_zamek(zamek, czekaj):
        # aktualizacja nie zapisuje wyniku wdrożenia, więc prośba zostaje: po niej ruszy jeszcze jedno
        log("Trwa aktualizacja Jarva: nowi agenci wejdą razem z nią.")
        _zapisz_stan(u, stan="czeka", opis="trwa aktualizacja")
        zlec_przebudowe(u)
        return 75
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
    except (instalator.BladInstalacji, aktualizacja.BladAktualizacji) as e:
        _zapisz_stan(u, stan="blad", opis=str(e))
        log(f"ERROR: {angielski.opis(str(e), 'agenci-wdrozenie')}" if angielski.jezyk() == "en" else f"BŁĄD: {e}")
        return 1
    except Exception as e:                    # noqa: BLE001 - błąd idzie do panelu i terminala
        opis = f"{type(e).__name__}: {str(e)[-400:]}"
        _zapisz_stan(u, stan="blad", opis=opis)
        log(f"BŁĄD: wdrożenie agentów nie przeszło ({opis}).")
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
        print(f"{e.en} Nothing changed." if angielski.jezyk() == "en" else f"{e.pl} Nic nie zmieniłem.", file=sys.stderr)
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
    try:
        agenci, s = lista(u), stan(u)
    except BladAgenta as e:
        print(e.en if angielski.jezyk() == "en" else e.pl, file=sys.stderr)
        return 2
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
