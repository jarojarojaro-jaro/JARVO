"""`jarvo flota os`: oś zadań floty z `<dane>/jarvo/state/os-floty.db` (docs/HQ.md „Oś floty”), tylko do odczytu.

Agent widzi jednym poleceniem, co dziś (albo w podanym dniu) zlecono flocie, kto pracuje teraz i które urządzenia są
zajęte; `--pelne <id>` daje pełny prompt i wynik jednego wpisu, `--szukaj <tekst>` wpisy ze wszystkich dni z tym
tekstem w treści zlecenia, tytule albo wyniku (bez wielkości liter i polskich znaków). Bazę zbiera panel (silnik
HQ), CLI jej nie zmienia.
Odczyt i kolejność z hq/plugin/os_floty.py (jedna definicja dla panelu i CLI).

`jarvo flota miejsce`: czy jest miejsce na ciężką pracę (hq/plugin/flota_miejsce.py, docs/HQ.md „Miejsce na ciężką
pracę”); po `--` polecenie, które rusza tylko wtedy, gdy jest.
"""
from __future__ import annotations

import importlib.util
import json
import math
import os
import shutil
import subprocess
import sys
import time
from pathlib import Path

from .sciezki import Uklad

_REPO = Path(__file__).resolve().parents[1]
STANY = {"w_toku": "w toku", "pytanie": "pytanie", "czeka": "czeka", "gotowe": "gotowe", "przerwane": "przerwane", "blad": "błąd",
         "nieznany": "nieznany"}
STANY_EN = {"w_toku": "running", "pytanie": "question", "czeka": "queued", "gotowe": "done", "przerwane": "stopped", "blad": "error",
            "nieznany": "unknown"}
# wartości zapisane w bazie po polsku; panel tłumaczy je tak samo (65-os-floty.js)
SLOWA_PL = {"JARO": "właściciel"}
SLOWA_EN = {"JARO": "owner", "rutyna": "routine", "lista": "task list", "karta": "card", "podagent": "subagent",
            "praca": "background job", "wynik": "result"}

PELNY, PELNY_EN = "Pełny wpis: jarvo flota os --pelne <id>", "Full entry: jarvo flota os --pelne <id>"
CO_ILE_S = 15.0                 # `flota miejsce --czekaj`: tyle między pytaniami


def _os_floty(plik: str = "os_floty"):
    """hq/plugin/<plik>.py (jak sesje_omp._modul_hq: wtyczka HQ jest bez pakietu jarvo)."""
    nazwa = f"jarvo_{plik}"
    if nazwa not in sys.modules:
        spec = importlib.util.spec_from_file_location(nazwa, _REPO / "hq" / "plugin" / f"{plik}.py")
        mod = importlib.util.module_from_spec(spec)
        sys.modules[nazwa] = mod
        spec.loader.exec_module(mod)
    return sys.modules[nazwa]


def plik_bazy(u: Uklad) -> Path:
    return u.jarvo_dane / "state" / "os-floty.db"


def _angielski(u: Uklad) -> bool:
    """Język właściciela z USER.md, jak w `flota miejsce` i bloku przed turą."""
    return _os_floty("flota_miejsce").po_angielsku(u.jarvo_dane / "knowledge" / "user" / "USER.md")


def _slowo(x: str, en: bool) -> str:
    return (SLOWA_EN if en else SLOWA_PL).get(x, x)


def _godz(ts) -> str:
    return time.strftime("%H:%M", time.localtime(float(ts))) if ts else ""


def _data(ts) -> str:
    return time.strftime("%Y-%m-%d %H:%M:%S", time.localtime(float(ts))) if ts else "-"


def linia(z: dict, en: bool = False) -> str:
    """Jedna linia skrótu: czas, stan, agent ← zlecił (kanał), tytuł, zasoby, id do --pelne."""
    czas = f"{_godz(z.get('start_at'))}-{_godz(z.get('koniec_at'))}"
    zasoby = f" [{', '.join(z['zasoby'])}]" if z.get("zasoby") else ""
    return (f"{czas:<11} {(STANY_EN if en else STANY).get(z['stan'], z['stan']):<9} {z['agent']} ← {_slowo(z['zlecil'], en)} "
            f"({_slowo(z['kanal'], en)})  {z['tytul']}{zasoby}  #{z['id']}")


def tekst_dnia(d: dict, en: bool = False) -> str:
    otwarte = [z for z in d["zadania"] if z["stan"] in ("w_toku", "pytanie")]
    czeka = [z for z in d["zadania"] if z["stan"] == "czeka"]
    reszta = [z for z in d["zadania"] if z["stan"] not in ("w_toku", "pytanie", "czeka")]
    n, dni = len(d["zadania"]), ", ".join(d["dni"][:7]) + (", …" if len(d["dni"]) > 7 else "")
    w = [(f"Fleet timeline {d['dzien']}: {n} {'task' if n == 1 else 'tasks'}" if en else f"Oś floty {d['dzien']}: {n} zadań")
         + ((f" (days with entries: {dni})" if en else f" (dni z wpisami: {dni})") if d["dni"] else "")]
    for naglowek, zadania in (("Now (running and questions):" if en else "Teraz (w toku i pytania):", otwarte),
                              ("Queued:" if en else "Czeka w kolejce:", czeka),
                              ("Finished that day (newest first):" if en else "Skończone tego dnia (od najnowszego):", reszta)):
        if zadania:
            w += ["", naglowek] + [linia(z, en) for z in zadania]
    if not d["zadania"]:
        w.append("(no entries; the panel collects the timeline while it runs: jarvo up)" if en
                 else "(brak wpisów; oś zbiera panel, gdy działa: jarvo up)")
    w += ["", PELNY_EN if en else PELNY]
    return "\n".join(w)


def _trafien(n: int) -> str:
    """1 trafienie, 2–4 (bez 12–14) trafienia, reszta trafień."""
    if n == 1:
        return "1 trafienie"
    return f"{n} trafienia" if n % 10 in (2, 3, 4) and n % 100 not in (12, 13, 14) else f"{n} trafień"


def tekst_szukania(d: dict, en: bool = False) -> str:
    """Trafienia od najnowszego: dzień przed linią (wpisy z wielu dni), fragment promptu albo wyniku pod nią."""
    n, pokazane = d["trafien"], len(d["zadania"])
    if en:
        w = [f"Fleet timeline, search “{d['q']}”: {n} {'match' if n == 1 else 'matches'}"
             + (f" (showing the newest {pokazane})" if n > pokazane else "")]
    else:
        w = [f"Oś floty, szukanie „{d['q']}”: {_trafien(n)}" + (f" (pokazane {pokazane} najnowszych)" if n > pokazane else "")]
    for z in d["zadania"]:
        start = z.get("start_at") or z.get("koniec_at")
        w.append(f"{time.strftime('%Y-%m-%d', time.localtime(float(start))) if start else '?':<10} {linia(z, en)}")
        if z.get("trafienie"):
            w.append(f"{'':<11}{_slowo(z['trafienie']['pole'], en)}: {z['trafienie']['tekst']}")
    if d["zadania"]:
        w += ["", PELNY_EN if en else PELNY]
    return "\n".join(w)


def tekst_wpisu(z: dict, en: bool = False) -> str:
    """Pełny wpis: zlecenie właściciela, a pod nim cała wiadomość, gdy był w niej wklejony cytat."""
    n = {"rodzaj": "kind", "zlecił": "requested by", "kanał": "channel", "stan": "state",
         "koniec": "end", "wywołania": "calls", "zasoby": "resources", "rodzic": "parent", "wątek": "thread"}
    s = (lambda x: n[x]) if en else (lambda x: x)
    brak = "(none)" if en else "(brak)"
    w = [f"{z['id']}  {z['tytul']}",
         f"{s('rodzaj')} {_slowo(z['rodzaj'], en)} · agent {z['agent']} · {s('zlecił')} {_slowo(z['zlecil'], en)} · "
         f"{s('kanał')} {_slowo(z['kanal'], en)} · {s('stan')} {(STANY_EN if en else STANY).get(z['stan'], z['stan'])}",
         f"start {_data(z.get('start_at'))} · {s('koniec')} {_data(z.get('koniec_at'))}"
         + (f" · {s('wywołania')} {z['wywolania']}" if z.get("wywolania") is not None else "")]
    if z.get("zasoby"):
        w.append(f"{s('zasoby')}: " + ", ".join(z["zasoby"]))
    if z.get("rodzic") or z.get("watek_id"):
        w.append(" · ".join(x for x in (f"{s('rodzic')} {z['rodzic']}" if z.get("rodzic") else "",
                                         f"{s('wątek')} {z['watek_id']}" if z.get("watek_id") else "") if x))
    if z.get("wlasne"):
        w += ["", "Request:" if en else "Zlecenie:", z["wlasne"], "",
              "Whole message with the pasted quote:" if en else "Cała wiadomość z wklejonym cytatem:", z["prompt"]]
    else:
        w += ["", "Prompt:", z.get("prompt") or brak]
    w += ["", "Result:" if en else "Wynik:", z.get("wynik_pelny") or z.get("wynik") or brak]
    return "\n".join(w)


def _srodowisko(u: Uklad, ot) -> dict:
    from . import srodowisko
    return srodowisko.srodowisko(u, getattr(ot, "env", None))


def polecenie_stop(u: Uklad, a, ot, *, uruchom=subprocess.run) -> int:
    """`jarvo flota stop [--json] <zadanie> <powód>`: sprawdza argumenty, woła `odwolaj` i wypisuje wynik: tekst albo
    JSON (tak woła to polecenie panel: POST /flota/os/{id}/odwolaj w hq/plugin/os_floty.py). Kod wyjścia z `odwolaj`."""
    from . import sprzatanie_kart
    karta, powod, en = a.zadanie.strip(), " ".join(a.powod).strip(), _angielski(u)
    if not sprzatanie_kart.KARTA.fullmatch(karta) or not powod:
        print("Usage: jarvo flota stop <task number t_…> <reason in the owner's words>" if en
              else "Użycie: jarvo flota stop <numer zadania t_…> <powód słowami właściciela>", file=sys.stderr)
        return 2
    w = odwolaj(u, karta, powod, ot, uruchom=uruchom)
    if getattr(a, "json", False):
        print(json.dumps(w, ensure_ascii=False))
        return w["kod"]
    lista, zatrzymane, zywe = w["lista"], w["zatrzymane"], w["zywe"]
    if en:
        lista = {True: "archived on the task list", False: "not archived on the task list (check the task number)",
                 None: "no Hermes"}[w.get("lista_ok")]
        stan = "unknown, the system does not answer when asked about them (they were told to stop)" if w.get("nieznane") \
            else ", ".join(zywe) or "none"
        print(f"Task {karta} cancelled by the owner: {lista}; stopped runs: {len(zatrzymane)}, "
              f"live processes of the task: {stan} ({w['czas_s']:.1f} s).")
        return w["kod"]
    stan = "nie wiem, system nie odpowiada na pytanie o nie (dostały sygnał końca)" if w.get("nieznane") \
        else ", ".join(zywe) or "brak"
    print(f"Zadanie {karta} odwołane przez właściciela: {lista}; zatrzymane przebiegi: {len(zatrzymane)}, "
          f"żywe procesy zadania: {stan} ({w['czas_s']:.1f} s).")
    return w["kod"]


def odwolaj(u: Uklad, karta: str, powod: str, ot, *, uruchom=subprocess.run) -> dict:
    """Wspólne dla terminala i panelu (panel przez --json); wynik słownikiem, `kod` = kod wyjścia polecenia.
    `jarvo flota stop <zadanie> <powód>`: zadanie odwołane przez właściciela. Zapis odwołania, komentarz i archiwum
    na liście zadań (Hermes kończy przebieg i pracownika), potem zatrzymanie wszystkich procesów zadania; kod 0 tylko
    wtedy, gdy na pewno żaden proces zadania nie żyje (`nieznane`: systemd nie odpowiedział)."""
    from . import hermes, sprzatanie_kart, srodowisko
    t0 = time.monotonic()
    sprzatanie_kart.zapisz_odwolanie(u.dane, karta, powod)
    checkout = srodowisko.biezace(u).get("hermes")
    lista = "brak Hermesa"
    if checkout:
        env = _srodowisko(u, ot)
        kody = []
        for argumenty in (["kanban", "comment", "--author", "wlasciciel", karta,
                           f"Odwołane przez właściciela ({time.strftime('%d.%m %H:%M')}): {powod}. Zadania nie wznawiamy "
                           "ani nie zakładamy od nowa bez jego nowego polecenia."],
                          ["kanban", "archive", karta]):
            try:
                r = uruchom(hermes.argv_hermesa(Path(checkout), *argumenty), capture_output=True, text=True, timeout=60,
                            env=env, cwd=str(checkout))
                kody.append(r.returncode)
            except (OSError, subprocess.TimeoutExpired):
                kody.append(-1)
        lista = "zarchiwizowane na liście zadań" if kody[-1] == 0 else f"lista zadań: kod {kody[-1]} (sprawdź numer zadania)"
    zatrzymane, zywe = sprzatanie_kart.zatrzymaj_karte(karta, uruchom=uruchom)
    lista_ok = kody[-1] == 0 if checkout else None
    return {"zadanie": karta, "lista": lista, "lista_ok": lista_ok, "zatrzymane": zatrzymane, "zywe": zywe or [],
            **({"nieznane": True} if zywe is None else {}),
            "czas_s": round(time.monotonic() - t0, 1), "kod": 1 if zywe is None or zywe or lista_ok is False else 0}


def polecenie_miejsce(u: Uklad, a, ot, *, spij=time.sleep) -> int:
    """`jarvo flota miejsce`: 0 = wolne (miejsce zajęte od razu), 75 = zajęte albo idź na inną maszynę. Z poleceniem
    po `--` kod wyjścia tego polecenia: przejmuje ono ten proces, więc rezerwacja kończy się razem z nim."""
    m = _os_floty("flota_miejsce")
    env = getattr(ot, "env", None) or os.environ
    stan, konfig = u.jarvo_dane / "state", u.jarvo_dane / "konfig"
    en = _angielski(u)
    praca = list(a.polecenie_pracy)
    program = shutil.which(praca[0], path=env.get("PATH")) if praca else None
    if praca and program is None:
        print(f"No such program: {praca[0]}" if en else f"Nie ma takiego programu: {praca[0]}", file=sys.stderr)
        return 127
    kto, nazwa = m.pytajacy(env, m.czytaj(konfig / "sesje.json"), m.czytaj(stan / m.PLIK_OBRAZU))
    prosba = m.Prosba(kto=kto, nazwa=nazwa, opis=a.opis or " ".join(praca)[:80], rdzenie=a.rdzenie, minuty=a.minut,
                      wlasciciel=True if a.wlasciciel else None, pid=os.getpid() if praca else None)
    koniec = time.monotonic() + (a.czekaj or 0) * 60
    while True:
        odp = m.zapytaj(stan, m.Konfiguracja.wczytaj(konfig), prosba)
        zostalo = koniec - time.monotonic()
        if odp.wynik != "czekaj" or zostalo <= 0:
            break
        spij(min(CO_ILE_S, zostalo))
    # wyjście polecenia zostaje czyste: odpowiedź idzie wtedy na stderr
    print(json.dumps(m.w_json(odp), ensure_ascii=False) if a.json else m.zdanie(odp, en=en),
          file=sys.stderr if praca and odp.wynik == "wolne" else sys.stdout, flush=True)
    if odp.wynik != "wolne":
        return m.KOD_ZAJETE
    if not praca:
        return 0
    if os.name == "nt":
        return subprocess.call([program, *praca[1:]], env=dict(env))
    os.execve(program, praca, dict(env))


def _dodatnia(tekst: str) -> float:
    x = float(tekst.replace(",", "."))
    if not math.isfinite(x) or x <= 0:
        raise ValueError(tekst)
    return x


def polecenie_flota(u: Uklad, a, _reszta, _ot) -> int:
    if getattr(a, "flota_polecenie", None) == "stop":
        return polecenie_stop(u, a, _ot)
    if getattr(a, "flota_polecenie", None) == "miejsce":
        return polecenie_miejsce(u, a, _ot)
    if getattr(a, "flota_polecenie", None) != "os":
        print("Usage: jarvo flota os [--dzien YYYY-MM-DD] [--agent a] [--szukaj text] [--pelne <id>] [--json]\n"
              "       jarvo flota miejsce [--rdzenie N] [--minut N] [--opis text] [--czekaj MINUTES] [-- command]\n"
              "       jarvo flota stop <task number> <reason>" if _angielski(u) else
              "Użycie: jarvo flota os [--dzien RRRR-MM-DD] [--agent a] [--szukaj tekst] [--pelne <id>] [--json]\n"
              "        jarvo flota miejsce [--rdzenie N] [--minut N] [--opis tekst] [--czekaj MINUTY] [-- polecenie]\n"
              "        jarvo flota stop <numer zadania> <powód>")
        return 2
    m, en = _os_floty(), _angielski(u)
    plik = plik_bazy(u)
    if a.pelne:
        z = m.wpis(plik, a.pelne)
        if z is None:
            print(f"There is no task {a.pelne} on the fleet timeline." if en else f"Nie ma zadania {a.pelne} na osi floty.",
                  file=sys.stderr)
            return 1
        print(json.dumps({"zadanie": z}, ensure_ascii=False, indent=1) if a.json else tekst_wpisu(z, en))
        return 0
    if a.szukaj is not None:
        if not m.slowa_frazy(a.szukaj):
            print("Give the text to search for." if en else "Podaj tekst do szukania.", file=sys.stderr)
            return 2
        d = m.szukaj(plik, a.szukaj, a.agent or None)
        print(json.dumps(d, ensure_ascii=False, indent=1) if a.json else tekst_szukania(d, en))
        return 0
    if a.dzien and not m.DZIEN_RE.match(a.dzien):
        print("Give the day as YYYY-MM-DD." if en else "Dzień podaj jako RRRR-MM-DD.", file=sys.stderr)
        return 2
    d = m.lista(plik, a.dzien or None, a.agent or None)
    print(json.dumps(d, ensure_ascii=False, indent=1) if a.json else tekst_dnia(d, en))
    return 0


def dodaj_polecenia(sub) -> None:
    s = sub.add_parser("flota", help="flota: oś zadań (flota os), miejsce na ciężką pracę (flota miejsce) i "
                       "odwołanie zadania (flota stop)",
                       description="`jarvo flota os`: co zlecono flocie danego dnia, kto pracuje teraz i które "
                       "urządzenia są zajęte (baza zbierana przez panel).")
    fs = s.add_subparsers(dest="flota_polecenie", metavar="os")
    o = fs.add_parser("os", help="oś zadań floty: dzień (domyślnie dziś), szukanie albo pełny wpis",
                      description="Skrót dnia: w toku i pytania na górze, potem skończone od najnowszego. "
                      "--szukaj: wpisy wszystkich dni z tekstem w zleceniu, tytule albo wyniku, od najnowszego. "
                      "Każda linia kończy się id do --pelne.")
    o.add_argument("--dzien", metavar="RRRR-MM-DD", help="dzień (domyślnie dziś, strefa tego komputera)")
    o.add_argument("--agent", metavar="AGENT", help="tylko zadania jednego agenta (profil albo klucz sesji omp)")
    o.add_argument("--szukaj", metavar="TEKST", help="szukaj we wszystkich dniach (bez wielkości liter i polskich "
                   "znaków, każde słowo musi wystąpić, ≤ 100 najnowszych)")
    o.add_argument("--pelne", metavar="ID", help="pełny wpis: prompt i wynik")
    o.add_argument("--json", action="store_true", help="wynik w JSON")
    mi = fs.add_parser("miejsce", help="czy jest miejsce na ciężką pracę: wolne, zajęte przez kogo i do kiedy, albo "
                       "wolna maszyna",
                       description="Zapytaj przed budową, testami albo renderem. Wolne: kod 0 i miejsce od razu zajęte. "
                       "Zajęte: kod 75, kto pracuje, do kiedy mniej więcej i wolna maszyna. Po -- polecenie, które rusza "
                       "tylko wtedy, gdy jest miejsce.")
    mi.add_argument("--rdzenie", metavar="N", type=_dodatnia, default=1.0, help="ile rdzeni potrzebuje (domyślnie 1)")
    mi.add_argument("--minut", metavar="N", type=_dodatnia, help="ile mniej więcej potrwa")
    mi.add_argument("--opis", metavar="TEKST", help="co to za praca, dla innych (domyślnie początek polecenia)")
    mi.add_argument("--czekaj", metavar="MINUTY", type=_dodatnia, help="poczekaj na miejsce najwyżej tyle minut")
    mi.add_argument("--wlasciciel", action="store_true", help="czeka na to właściciel: pierwszeństwo przed pracą w tle")
    mi.add_argument("--json", action="store_true", help="wynik w JSON")
    mi.add_argument("polecenie_pracy", nargs="*", metavar="POLECENIE", help="polecenie do uruchomienia, gdy jest miejsce "
                    "(po --)")
    st = fs.add_parser("stop", help="odwołanie zadania przez właściciela: archiwum i koniec wszystkich jego procesów",
                       description="Zadanie odwołane przez właściciela: zapis odwołania, komentarz i archiwum na liście "
                       "zadań, potem zatrzymanie wszystkich procesów zadania (także trwającego przebiegu).")
    st.add_argument("--json", action="store_true", help="wynik w JSON (tak woła to polecenie panel)")
    st.add_argument("zadanie", metavar="ZADANIE", help="numer zadania, np. t_5b554892")
    st.add_argument("powod", nargs="+", metavar="POWÓD", help="powód słowami właściciela")
    s.set_defaults(funkcja=polecenie_flota)
