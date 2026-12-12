"""Polecenie `jarvo komputer` natywnie (docs/NATYWNIE.md N13, J01, J09, J11, J12): przeglądarka Jarva.

  on [--okno|--w-tle]   przeglądarka Jarva (Google Chrome z systemu, jarvo/chrome.py; bez niego jedno zdanie
                        z poleceniem instalacji), nakładka bramki `jarvo-cua` dla Hermesa (HERMES_CUA_DRIVER_CMD),
                        `wlaczony: true` w ustawieniach, start usługi (komputer/usluga.py: proxy filtrujące
                        z samotestem, przeglądarka, wejście z twardymi zasadami) i czekanie, aż odpowie
  off                   `wlaczony: false` i zatrzymanie usługi (profil, pobrane pliki, dziennik i pauza zostają)
  status [--json]       działa czy nie, okno albo w tle, pauza (kto, dlaczego), sesje Jarva, filtr ruchu
                        (zablokowane połączenia), pobrane i odrzucone pliki, piaskownica, postój, wersja przeglądarki
  okno on|off           okno przeglądarki na pulpicie (właściciel sam się w nim loguje) albo w tle (--headless=new)
  pauza [powód]         zatrzymuje Jarva od razu: patrzeć może, działać nie; trwa także po restarcie
  wznow                 zdejmuje pauzę (token właściciela z `<stan>/komputer/wlasciciel.klucz`)
  dziennik [N]          ostatnie N decyzji twardych zasad (bez wpisywanych treści)
  wyczysc [--tak]       po potwierdzeniu kasuje profil przeglądarki (zalogowania, ciasteczka, historia), pobrane
                        pliki i pliki do wysłania
  karta NAZWA [--usun]  karta płatnicza w sejfie konfiguracji (`<dane>/jarvo/konfig/karty/NAZWA.json`, 0600): numer,
                        ważność i CVC wpisane bez echa; Komputer wpisuje ją w pola karty narzędziem fill_card (tylko po
                        zgodzie na płatność klikniętej przez właściciela w panelu), a agent zna samą nazwę wpisu
  hasla [domena]        hasła kont, które Jarvo założył albo na które się logował krokiem fill_password (bez domeny
                        lista, z domeną loginy i hasła kont tej domeny)
Ekran w HQ (J10) rozmawia z usługą przez ten sam kanał `ster` z tokenem właściciela (klatka podglądu, przejmij,
wejście właściciela, wznow), opis w komputer/wejscie_natywne.py.

Podpięte w jarvo/cli.py (polecenie_komputer): `jarvo komputer …` woła main(reszta, u=u, ot=ot) bez własnej pomocy
argparse jarvo, a `jarvo komputer rece …` idzie do jarvo/rece.py (ekran właściciela, K6).

Kto uruchamia usługę. Ustawienia `<stan>/komputer/ustawienia.json` mówią, jak ma wstać: `wlaczony`, `okno`, na
Linuksie `ekran` (DISPLAY, WAYLAND_DISPLAY i XAUTHORITY z terminala, w którym właściciel włączył okno), a w próbach
`proba` (przeglądarka ze zmiennej próby) i `strona_testowa`. Pin Chrome for Testing ze starszych wersji (`chrome`,
`wersja`, `sha256`) `on` usuwa: przeglądarką jest Chrome z systemu. Przy działającym serwisie (`jarvo
serwis`) usługę `komputer` trzyma nadzorca (jarvo/nadzorca.py, usluga_komputera): startuje ją po bramie i panelu, gdy
ustawienia mówią `wlaczony: true` i Google Chrome jest w systemie (do_startu), podnosi po awarii, po restarcie
komputera i po `jarvo update`, a po `off` zatrzymuje. `on` zapisuje wtedy ustawienia i czeka, aż usługa nadzorcy
odpowie (usługę, która stoi po awarii, rusza od razu restartem z kanału nadzorcy); sam niczego nie uruchamia, więc
nie ma drugiej usługi. Bez działającego nadzorcy (albo z nadzorcą starszej wersji, bez tej usługi) `on` uruchamia
usługę sam, w tle; nadzorca, który wstanie później, zastępuje ją swoją (`usluga.py --zastap`).
"""
from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import sys
import time
from pathlib import Path

from . import chrome, instalator, przenosne, sciezki, srodowisko
from .sciezki import WINDOWS, Uklad

APP = Path(__file__).resolve().parent.parent
CZAS_STARTU = 120.0                 # pierwszy start: profil, samotest proxy i przeglądarki
CZAS_STOPU = 40.0
LOG = "komputer.log"
ZMIENNE_EKRANU = ("DISPLAY", "WAYLAND_DISPLAY", "XAUTHORITY")   # Linux: pulpit właściciela dla okna przeglądarki
PIN_CFT = {"chrome": None, "wersja": None, "sha256": None}      # ustawienia starszych wersji: pin Chrome for Testing


def _kanal():
    if str(APP) not in sys.path:
        sys.path.insert(0, str(APP))
    from komputer import kanal
    return kanal


def _przegladarka():
    if str(APP) not in sys.path:
        sys.path.insert(0, str(APP))
    from komputer import przegladarka
    return przegladarka


def katalogi(u: Uklad) -> dict[str, Path]:
    stan = u.stan / "komputer"
    dane = u.jarvo_dane / "komputer"
    return {"stan": stan, "dane": dane, "ustawienia": stan / "ustawienia.json", "usluga": stan / "usluga.json",
            "token": stan / "wlasciciel.klucz", "profil": dane / "profil", "pobrane": dane / "pobrane",
            "wysylane": dane / "wysylane", "dziennik": dane / "dziennik.jsonl", "pauza": dane / "pauza",
            "log": u.logi / LOG}


def ustawienia(u: Uklad) -> dict:
    return srodowisko.wczytaj_json(katalogi(u)["ustawienia"])


def zapisz_ustawienia(u: Uklad, **zmiany) -> dict:
    """Dopisuje `zmiany` do ustawień Komputera; wartość None usuwa klucz."""
    biezace = {k: v for k, v in {**ustawienia(u), **zmiany}.items() if v is not None}
    przenosne.zapisz_atomowo(katalogi(u)["ustawienia"], json.dumps(biezace, ensure_ascii=False, indent=2) + "\n")
    return biezace


def _token(u: Uklad) -> str:
    try:
        return katalogi(u)["token"].read_text(encoding="utf-8").strip()
    except OSError:
        return ""


def zapytaj(u: Uklad, polecenie: dict, czas: float = 10.0, wlasciciel: bool = False) -> dict:
    """Polecenie na kanale `ster` usługi (z tokenem właściciela, gdy `wlasciciel`)."""
    kanal = _kanal()
    if wlasciciel:
        polecenie = {**polecenie, "token": _token(u)}
    return kanal.zapytaj(kanal.adres(u.root, "ster"), polecenie, czas, kanal.pid_uslugi(u.root))


def dziala(u: Uklad) -> dict | None:
    """Stan usługi z kanału (None, gdy nie działa)."""
    kanal = _kanal()
    if kanal.pid_uslugi(u.root) is None:
        return None
    try:
        odp = zapytaj(u, {"polecenie": "stan"}, 5.0)
    except kanal.BladKanalu:
        return None
    return odp if odp.get("ok") else None


# ---------------------------------------------------------------- przeglądarka z systemu

class BrakChrome(RuntimeError):
    """Google Chrome nie ma w systemie albo zmienna próby wskazuje plik, którego nie ma."""


def program_przegladarki(u: Uklad, env: dict) -> str | None:
    """Przeglądarka Jarva (zmienna próby, próba z ustawień, Google Chrome z systemu: ta sama kolejność co w usłudze)
    albo None."""
    p = _przegladarka().program(env, ustawienia(u))
    return p if p and Path(p).is_file() else None


def do_startu(u: Uklad, env: dict) -> bool:
    """Bramka usługi `komputer` nadzorcy: właściciel włączył Komputer (`wlaczony: true`) i przeglądarka jest
    w systemie. Inaczej usługa nie startuje i to nie jest błąd."""
    return bool(ustawienia(u).get("wlaczony")) and program_przegladarki(u, env) is not None


def usluga_nadzorcy(u: Uklad, ot: instalator.Otoczenie):
    """(klient kanału nadzorcy, opis usługi `komputer` z jego stanu), gdy nadzorca działa i ma tę usługę. None:
    nadzorca nie działa albo jest ze starszej wersji Jarva, bez tej usługi; wtedy `on` uruchamia usługę sam."""
    try:
        n = ot.modul("nadzorca")
    except ImportError:
        return None
    try:
        klient = n.polacz(u, 5.0)
        us = (klient.status().get("uslugi") or {}).get(n.KOMPUTER)
    except n.BladNadzorcy:
        return None
    return (klient, us) if isinstance(us, dict) else None


def przegladarka_do_startu(env: dict) -> str:
    """Program przeglądarki dla usługi (J01): zmienna próby JARVO_KOMPUTER_CHROME_PROBA wygrywa (próby i testy),
    inaczej Google Chrome z systemu. BrakChrome z jednym zdaniem dla właściciela, gdy go nie ma."""
    przegl = _przegladarka()
    proba = str(env.get(przegl.ZMIENNA_PROBY) or "").strip()
    if proba:
        if not Path(proba).is_file():
            raise BrakChrome(f"{przegl.ZMIENNA_PROBY}: nie ma pliku {proba}")
        return proba
    program = chrome.znajdz(env)
    if program is None:
        raise BrakChrome(chrome.brak())
    return program


def nakladka_bramki(u: Uklad, app: Path, python: Path) -> Path:
    """`<program>/bin-floty/jarvo-cua(.cmd)`: bramka komputer/jarvo_cua.py Pythonem Jarva. Na nią wskazuje
    HERMES_CUA_DRIVER_CMD procesów floty (jarvo/srodowisko.py). Ścieżka prowadzi do kodu jednej wersji, a `jarvo
    update` usuwa stare wersje, więc nakładkę zapisują: `on` (także przy działającej usłudze) i nadzorca przy każdym
    starcie (usluga_komputera); bez tego po drugiej aktualizacji bramka wskazywała nieistniejący plik."""
    bramka = app / "komputer" / "jarvo_cua.py"
    if WINDOWS:
        # cmd.exe czyta plik w stronie kodowej OEM: same znaki ASCII (ścieżki <program> są ASCII, c1)
        cel = u.bin_floty / "jarvo-cua.cmd"
        tresc = ("@echo off\r\nrem Bramka Komputera Jarva dla Hermesa (HERMES_CUA_DRIVER_CMD), zapis: jarvo komputer on"
                 f"\r\n\"{python}\" -I -X utf8 \"{bramka}\" %*\r\n")
        przenosne.zapisz_atomowo(cel, tresc)
    else:
        cel = u.bin_floty / "jarvo-cua"
        tresc = ("#!/bin/sh\n# Bramka Komputera Jarva dla Hermesa (HERMES_CUA_DRIVER_CMD); tworzy ją "
                 f"`jarvo komputer on`.\nexec '{python}' -I -X utf8 '{bramka}' \"$@\"\n")
        przenosne.zapisz_atomowo(cel, tresc, tryb=0o755)
    return cel


# ---------------------------------------------------------------- polecenia

def _czekaj_na_start(u: Uklad, ot: instalator.Otoczenie, pid: int, czas: float) -> dict | None:
    koniec = ot.zegar() + czas
    while ot.zegar() < koniec:
        stan = dziala(u)
        if stan:
            return stan
        if not _zyje(pid):
            return None
        ot.czekaj(0.5)
    return None


def _czekaj_na_nadzorce(u: Uklad, ot: instalator.Otoczenie, czas: float) -> tuple[dict | None, str]:
    """Czeka na usługę uruchamianą przez nadzorcę (ustawienia mówią już `wlaczony: true`, bramkę nadzorca pyta co
    sekundę). Usługę, która stoi po awarii albo po `off` sprzed chwili (ponowienie, postój), raz rusza restartem
    z kanału, bez czekania na przerwę nadzorcy. (stan usługi, "") albo (None, powód z nadzorcy)."""
    n = ot.modul("nadzorca")
    ruszona, przed, od = False, None, ot.zegar()
    koniec = od + czas
    while ot.zegar() < koniec:
        stan = dziala(u)
        if stan:
            return stan, ""
        nadz = usluga_nadzorcy(u, ot)
        if nadz is None:
            return None, "nadzorca Jarva przestał odpowiadać"
        klient, us = nadz
        if us.get("stan") in ("ponowienie", "postoj"):
            if not ruszona:
                try:
                    klient.restart(n.KOMPUTER)
                except n.BladNadzorcy as e:
                    return None, str(e)
                ruszona, przed, od = True, us.get("restarty"), ot.zegar()
            elif us.get("restarty") != przed or ot.zegar() - od > 5:      # wstała po restarcie i znowu stoi
                return None, str(us.get("powod") or us.get("stan"))
        elif us.get("stan") == "wylaczona" and ot.zegar() - od > 10:
            return None, "nadzorca nie widzi włączonego Komputera z zainstalowaną przeglądarką"
        ot.czekaj(0.5)
    return None, f"usługa nie odpowiedziała w {czas:g} s"


def ma_pulpit(env: dict) -> bool:
    """Domyślne okno przy pierwszym `on` (także z bramki przy pierwszym użyciu przez agenta): Windows i macOS mają
    pulpit właściciela, więc przeglądarka Jarva jest na nim zwykłym oknem; Linux tylko ze zmiennymi pulpitu."""
    return not sciezki.LINUX or bool(str(env.get("DISPLAY") or "").strip()
                                     or str(env.get("WAYLAND_DISPLAY") or "").strip())


def _ekran(env: dict) -> dict:
    """Linux: zmienne pulpitu z terminala właściciela jako ustawienie `ekran`, dla okna przeglądarki uruchamianej
    przez nadzorcę (serwis z systemd --user nie zawsze je ma). Terminal bez pulpitu (SSH): bez zmian w ustawieniach."""
    if not sciezki.LINUX:
        return {}
    zmienne = {k: str(env[k]) for k in ZMIENNE_EKRANU if env.get(k)}
    return {"ekran": zmienne} if zmienne else {}


def _zyje(pid: int | None) -> bool:
    """Czy proces `pid` jeszcze działa (Windows: kod wyjścia STILL_ACTIVE; POSIX: sygnał 0)."""
    if not pid:
        return False
    if WINDOWS:
        import ctypes
        from ctypes import wintypes
        k32 = ctypes.WinDLL("kernel32", use_last_error=True)
        k32.OpenProcess.restype, k32.OpenProcess.argtypes = wintypes.HANDLE, [wintypes.DWORD, wintypes.BOOL,
                                                                              wintypes.DWORD]
        k32.GetExitCodeProcess.argtypes = [wintypes.HANDLE, ctypes.POINTER(wintypes.DWORD)]
        k32.CloseHandle.argtypes = [wintypes.HANDLE]
        h = k32.OpenProcess(0x1000, False, int(pid))              # PROCESS_QUERY_LIMITED_INFORMATION
        if not h:
            return False
        try:
            kod = wintypes.DWORD()
            return bool(k32.GetExitCodeProcess(h, ctypes.byref(kod))) and kod.value == 259
        finally:
            k32.CloseHandle(h)
    try:
        os.kill(int(pid), 0)
        return True
    except PermissionError:
        return True
    except OSError:
        return False


def _ogon_logu(u: Uklad, n: int = 12) -> str:
    try:
        linie = katalogi(u)["log"].read_text(encoding="utf-8", errors="replace").splitlines()
    except OSError:
        return ""
    return "\n".join(linie[-n:])


def polecenie_on(u: Uklad, a, ot: instalator.Otoczenie) -> int:
    app = instalator.katalog_aplikacji(u)
    stan = dziala(u)
    ust_okno = ustawienia(u).get("okno")
    okno = a.okno if a.okno is not None else (bool(ust_okno) if ust_okno is not None else ma_pulpit(ot.env))
    ekran = _ekran(ot.env) if okno else {}
    if stan:
        nakladka_bramki(u, app, instalator.python_jarva(u))
        zapisz_ustawienia(u, wlaczony=True, okno=okno, **ekran, **PIN_CFT)
        uslugi = stan.get("usluga") or {}
        if bool(uslugi.get("okno")) != okno:
            zapytaj(u, {"polecenie": "okno", "okno": okno}, 120.0, wlasciciel=True)
        print(f"Komputer Jarva już działa ({'okno widoczne' if okno else 'w tle'}).")
        return 0
    try:
        program = przegladarka_do_startu(ot.env)
    except BrakChrome as e:
        print(f"BŁĄD: {e}", file=sys.stderr)
        return 1
    python = instalator.python_jarva(u)
    nakladka = nakladka_bramki(u, app, python)
    for nazwa in ("dane", "profil", "pobrane", "wysylane"):
        katalogi(u)[nazwa].mkdir(parents=True, exist_ok=True)
    # wszystko, czego usługa potrzebuje do startu, jest w ustawieniach: pod nadzorcą czyta je przy każdym starcie
    proba = program if str(ot.env.get(_przegladarka().ZMIENNA_PROBY) or "").strip() else None
    strona = str(Path(a.strona_testowa).resolve()) if a.strona_testowa else None
    zapisz_ustawienia(u, wlaczony=True, uspiony=None, okno=okno, proba=proba, strona_testowa=strona, **ekran, **PIN_CFT)
    print(f"Startuję Komputer Jarva (przeglądarka {'w oknie' if okno else 'w tle'}, filtr ruchu z samotestem)…")
    if usluga_nadzorcy(u, ot) is not None:
        stan, powod = _czekaj_na_nadzorce(u, ot, CZAS_STARTU)
    else:
        argv = [str(python), "-I", "-X", "utf8", str(app / "komputer" / "usluga.py"), "--korzen", str(u.root),
                "--okno" if okno else "--w-tle", "--przegladarka", str(program)]
        if strona:
            argv += ["--strona-testowa", strona]
        env = srodowisko.srodowisko(u, instalator.env_floty(ot.env))
        pid = ot.uruchom_w_tle(argv, env, katalogi(u)["log"])
        stan, powod = _czekaj_na_start(u, ot, pid, CZAS_STARTU), ""
    if not stan:
        print("BŁĄD: Komputer nie wstał" + (f" ({powod})" if powod else "") + ". Ostatnie wiersze logu:\n"
              + _ogon_logu(u), file=sys.stderr)
        return 1
    print(opis_stanu(u, stan))
    print(f"Bramka dla Hermesa: {nakladka} (HERMES_CUA_DRIVER_CMD).")
    return 0


def polecenie_off(u: Uklad, a, ot: instalator.Otoczenie) -> int:
    """Najpierw ustawienia (nadzorca nie podniesie usługi znowu, a próba nie zostaje na następny start), potem
    `stop` do usługi; usługę pod nadzorcą, która nie odpowiada, zatrzymuje nadzorca (bramka)."""
    kanal = _kanal()
    # `--uspij` (strażnik bezczynności): bramka sterownika włącza Komputer sama przy pierwszym użyciu przez agenta;
    # zwykłe `off` to decyzja właściciela i agent go nie podniesie
    uspij = True if getattr(a, "uspij", False) else None
    zapisz_ustawienia(u, wlaczony=False, uspiony=uspij, proba=None, strona_testowa=None)
    pid = kanal.pid_uslugi(u.root)
    if not dziala(u):
        print("Komputer Jarva nie działa." + (" Wstanie sam, gdy agent go użyje." if uspij else ""))
        return 0
    try:
        zapytaj(u, {"polecenie": "stop"}, 10.0, wlasciciel=True)
    except kanal.BladKanalu:
        if usluga_nadzorcy(u, ot) is None:           # nadzorca zatrzymuje ją sam (bramka), bez niego nikt
            raise
    koniec = ot.zegar() + CZAS_STOPU
    while ot.zegar() < koniec and _zyje(pid) and katalogi(u)["usluga"].exists():
        ot.czekaj(0.3)
    print("Komputer Jarva zatrzymany (profil, pobrane pliki, dziennik i pauza zostają)."
          + (" Wstanie sam, gdy agent go użyje." if uspij else ""))
    return 0


def zbierz_stan(u: Uklad) -> dict:
    k = katalogi(u)
    ust = ustawienia(u)
    stan = dziala(u)
    program = program_przegladarki(u, os.environ)
    wynik = {"wlaczony": bool(ust.get("wlaczony")), "dziala": bool(stan), "okno": bool(ust.get("okno")),
             "przegladarka": program, "wersja": chrome.wersja(program), "profil": str(k["profil"]),
             "pobrane": sorted(p.name for p in k["pobrane"].iterdir() if p.is_file())[:50]
             if k["pobrane"].is_dir() else []}
    if stan:
        wynik.update(wstrzymane=stan.get("wstrzymane"), sesje=stan.get("sesje"), pauza=stan.get("pauza"),
                     usluga=stan.get("usluga"))
    else:
        try:
            wynik["pauza"] = json.loads(k["pauza"].read_text(encoding="utf-8"))
            wynik["wstrzymane"] = True
        except (OSError, ValueError):
            wynik["wstrzymane"] = False
    return wynik


def opis_stanu(u: Uklad, stan: dict | None = None) -> str:
    s = zbierz_stan(u)
    if not s["dziala"]:
        linie = ["Komputer Jarva: nie działa" + (" (włączony, ale usługa stoi: jarvo komputer on)"
                                                if s["wlaczony"] else " (jarvo komputer on)")]
    else:
        us = s.get("usluga") or {}
        filtr = us.get("filtr") or {}
        linie = [f"Komputer Jarva: działa, {'okno widoczne' if us.get('okno') else 'w tle'}; "
                 f"{us.get('przegladarka') or 'przeglądarka'} (pid {us.get('pid_przegladarki')}), "
                 f"kart: {us.get('okna')}, sesje Jarva: {s.get('sesje')}",
                 f"  filtr ruchu: proxy 127.0.0.1:{us.get('proxy')}, zablokowane połączenia: "
                 f"{filtr.get('zablokowane', 0)}" + ("" if (us.get("samotest") or {}).get("filtr", {}).get("ok")
                                                     else " (samotest NIE przeszedł)"),
                 f"  pobrane: {(us.get('pobrania') or {}).get('pobrane', 0)}, odrzucone programy: "
                 f"{(us.get('pobrania') or {}).get('odrzucone', 0)}"]
        if not us.get("piaskownica", True):
            linie.append("  UWAGA: przeglądarka bez piaskownicy (--no-sandbox): brak przestrzeni nazw użytkownika "
                         "(docs/NATYWNIE.md I41)")
        if us.get("postoj"):
            linie.append(f"  postój od {us['postoj']}: nikt nie korzystał z ekranu, karty stoją na pustej stronie "
                         "(zalogowania zostają, strona wraca przez Wstecz)")
    if s.get("wstrzymane"):
        p = s.get("pauza") or {}
        linie.append(f"  PAUZA: {p.get('opis') or p.get('powod') or 'właściciel zatrzymał Komputer'} "
                     "(wznawia właściciel: jarvo komputer wznow)")
    linie.append(f"  profil: {s['profil']}")
    return "\n".join(linie)


def polecenie_status(u: Uklad, a, _ot) -> int:
    s = zbierz_stan(u)
    if a.json:
        print(json.dumps(s, ensure_ascii=False, indent=2))
    else:
        print(opis_stanu(u))
    return 0 if s["dziala"] else 1


def polecenie_okno(u: Uklad, a, ot) -> int:
    okno = a.stan == "on"
    zapisz_ustawienia(u, okno=okno, **(_ekran(ot.env) if okno else {}))
    if dziala(u):
        odp = zapytaj(u, {"polecenie": "okno", "okno": okno}, 120.0, wlasciciel=True)
        if not odp.get("ok"):
            print(f"BŁĄD: {odp.get('blad')}", file=sys.stderr)
            return 1
    print("Przeglądarka Jarva " + ("w oknie na pulpicie: zaloguj się w niej sam, Jarvo korzysta z tej sesji."
                                   if okno else "w tle (podgląd w HQ, K4)."))
    return 0


def polecenie_pauza(u: Uklad, a, _ot) -> int:
    if not dziala(u):
        print("Komputer Jarva nie działa.", file=sys.stderr)
        return 1
    odp = zapytaj(u, {"polecenie": "pauza", "powod": " ".join(a.powod or [])}, wlasciciel=True)
    print("Komputer Jarva wstrzymany: Jarvo patrzy, ale nie działa. Wznowienie: jarvo komputer wznow"
          if odp.get("wstrzymane") else f"BŁĄD: {odp.get('blad')}")
    return 0 if odp.get("wstrzymane") else 1


def polecenie_wznow(u: Uklad, a, _ot) -> int:
    if not dziala(u):
        print("Komputer Jarva nie działa.", file=sys.stderr)
        return 1
    odp = zapytaj(u, {"polecenie": "wznow"}, wlasciciel=True)
    if odp.get("ok") and not odp.get("wstrzymane"):
        print("Komputer Jarva wznowiony.")
        return 0
    print(f"BŁĄD: {odp.get('blad') or 'pauza została'}", file=sys.stderr)
    return 1


def _wpisy_z_pliku(u: Uklad, n: int) -> list[dict]:
    wpisy = []
    try:
        for linia in katalogi(u)["dziennik"].read_text(encoding="utf-8").splitlines()[-n:]:
            try:
                wpisy.append(json.loads(linia))
            except ValueError:
                pass
    except OSError:
        pass
    return wpisy


def polecenie_dziennik(u: Uklad, a, _ot) -> int:
    n = max(1, min(200, a.n))
    wpisy = zapytaj(u, {"polecenie": "dziennik", "n": n}).get("wpisy", []) if dziala(u) else _wpisy_z_pliku(u, n)
    if a.json:
        print(json.dumps(wpisy, ensure_ascii=False, indent=1))
        return 0
    for w in wpisy:
        cel = f" {w['cel']}" if w.get("cel") else ""
        zasada = f" [{w['zasada']}]" if w.get("zasada") else ""
        print(f"{w.get('t', '')} {w.get('narzedzie', '')}: {w.get('decyzja', '')}{zasada}{cel}")
    if not wpisy:
        print("Dziennik jest pusty.")
    return 0


def polecenie_wyczysc(u: Uklad, a, _ot) -> int:
    k = katalogi(u)
    if not a.tak:
        try:
            odp = input("Skasować profil przeglądarki Jarva (zalogowania, ciasteczka, historia), pobrane pliki i pliki "
                        "do wysłania? "
                        "Wpisz „tak”: ")
        except EOFError:
            odp = ""
        if odp.strip().lower() not in ("tak", "t", "yes", "y"):
            print("Nic nie skasowane.")
            return 1
    if dziala(u):
        odp = zapytaj(u, {"polecenie": "wyczysc"}, 120.0, wlasciciel=True)
        if not odp.get("ok"):
            print(f"BŁĄD: {odp.get('blad')}", file=sys.stderr)
            return 1
    else:
        for nazwa in ("profil", "pobrane", "wysylane"):
            shutil.rmtree(k[nazwa], ignore_errors=True)
    print("Profil przeglądarki Jarva, pobrane pliki i pliki do wysłania skasowane (dziennik i pauza zostają).")
    return 0


_CIAG_CYFR = re.compile(r"(?<![\w/-])\d[\d -]*\d(?![\w/-])")    # nie fragment adresu 0x…, słowa ani daty MM/RR
_DLUGOSCI_NUMERU = (16, 15, 19, 14, 13, 17, 18)   # kolejność długości numeru (Visa i MC 16, Amex 15, reszta rzadziej)
_KLUCZ_NUMERU = re.compile(r"KART|CARD|NUMER|PAN", re.I)
_WAZNOSC_KARTY = re.compile(r"(?<![\d/.-])(0?[1-9]|1[0-2]) ?/ ?(20\d{2}|\d{2})(?![\d/.-])")
_KLUCZ_CVC = re.compile(r"CVC|CVV|CSC|CVN|KOD_?BEZP|SECURITY", re.I)
_KLUCZ_WAZNOSCI = re.compile(r"WAZN|WAŻN|EXP|VALID|DATA", re.I)
_KLUCZ_MIESIACA = re.compile(r"MIES|MONTH", re.I)
_KLUCZ_ROKU = re.compile(r"ROK|YEAR", re.I)
_KLUCZ_IMIENIA = re.compile(r"IMIE|IMIĘ|NAZWISK|HOLDER|POSIADACZ|WLASCICIEL|WŁAŚCICIEL|NAME.?ON.?CARD|FULL.?NAME",
                            re.I)


def _luhn(cyfry: str) -> bool:
    suma = 0
    for i, c in enumerate(reversed(cyfry)):
        d = int(c) * (2 if i % 2 else 1)
        suma += d - 9 if d > 9 else d
    return suma % 10 == 0


def _pary_sejfu(tekst: str) -> list[tuple[str, str]]:
    """KLUCZ=wartość (plik .env, `export`, cudzysłowy) albo płaski i zagnieżdżony JSON → pary (klucz, wartość)."""
    try:
        dane = json.loads(tekst)
    except ValueError:
        dane = None
    if isinstance(dane, dict):
        pary: list[tuple[str, str]] = []

        def splaszcz(d: dict, przod: str) -> None:
            for k, v in d.items():
                if isinstance(v, dict):
                    splaszcz(v, f"{przod}{k}_")
                elif isinstance(v, (str, int)) and not isinstance(v, bool):
                    pary.append((f"{przod}{k}", str(v)))
        splaszcz(dane, "")
        return pary
    pary = []
    for linia in tekst.splitlines():
        linia = linia.strip()
        if not linia or linia.startswith("#") or "=" not in linia:
            continue
        klucz, _, wartosc = linia.removeprefix("export ").partition("=")
        wartosc = wartosc.strip()
        if len(wartosc) >= 2 and wartosc[0] == wartosc[-1] and wartosc[0] in "'\"":
            wartosc = wartosc[1:-1]
        else:
            wartosc = re.split(r"\s+#", wartosc, maxsplit=1)[0].strip()   # komentarz na końcu linii
        pary.append((klucz.strip(), wartosc))
    return pary


def karta_z_sejfu_tekstu(tekst: str) -> tuple[dict | None, str]:
    """Dane karty z pliku sejfu konfiguracji: numer (13 do 19 cyfr z poprawną sumą Luhna), ważność MM/RR (osobny klucz,
    miesiąc i rok w dwóch kluczach albo w jednej wartości z numerem), CVC (3 albo 4 cyfry pod kluczem CVC/CVV albo
    po ważności w wartości z numerem) i imię, gdy jest. Komunikat nazywa tylko klucze, nigdy wartości."""
    pary = _pary_sejfu(tekst)
    numery: dict[str, list[str]] = {}
    for k, v in pary:
        for m in _CIAG_CYFR.finditer(v):                       # numer to początek ciągu grup („numer CVC”)
            grupy = re.split(r"[ -]+", m[0])
            dobre = {len(c): c for c in ("".join(grupy[:n]) for n in range(1, len(grupy) + 1))
                     if 13 <= len(c) <= 19 and _luhn(c)}
            dl = next((d for d in _DLUGOSCI_NUMERU if d in dobre), None)   # CVC doklejony do numeru też bywa Luhnem
            if dl is not None:
                numery.setdefault(dobre[dl], []).append(k)
    if not numery:
        return None, "w pliku nie ma numeru karty (13 do 19 cyfr z poprawną sumą kontrolną)"
    if len(numery) > 1:                                         # kilka liczb z sumą Luhna: ta pod kluczem karty
        numery = {n: ks for n, ks in numery.items() if any(_KLUCZ_NUMERU.search(k) for k in ks)} or numery
    if len(numery) > 1:
        klucze = sorted({k for ks in numery.values() for k in ks})
        return None, f"w pliku są różne numery kart (klucze {', '.join(klucze)}): zostaw w nim jedną kartę"
    numer, klucze_numeru = next(iter(numery.items()))
    razem = [v for k, v in pary if k in klucze_numeru]          # wartość z numerem może nieść ważność i CVC
    waznosc = cvc = None
    for v in razem:
        m = _WAZNOSC_KARTY.search(v)
        if m:
            waznosc = (int(m[1]), m[2][-2:])
            reszta = re.sub(r"\D+", " ", v[m.end():]).split()
            cvc = next((x for x in reszta if 3 <= len(x) <= 4), None)
    if waznosc is None:
        kandydaci = [(k, _WAZNOSC_KARTY.fullmatch(v.strip())) for k, v in pary]
        kandydaci = [(k, m) for k, m in kandydaci if m]
        nazwane = [x for x in kandydaci if _KLUCZ_WAZNOSCI.search(x[0])] or kandydaci
        if len({(int(m[1]), m[2][-2:]) for _, m in nazwane}) == 1:
            waznosc = (int(nazwane[0][1][1]), nazwane[0][1][2][-2:])
    if waznosc is None:
        mies = [v.strip() for k, v in pary if _KLUCZ_MIESIACA.search(k) and re.fullmatch(r"0?[1-9]|1[0-2]", v.strip())]
        rok = [v.strip() for k, v in pary if _KLUCZ_ROKU.search(k) and re.fullmatch(r"20\d{2}|\d{2}", v.strip())]
        if len(set(mies)) == 1 and len(set(rok)) == 1:
            waznosc = (int(mies[0]), rok[0][-2:])
    if cvc is None:
        cvcs = {v.strip() for k, v in pary if _KLUCZ_CVC.search(k) and re.fullmatch(r"\d{3,4}", v.strip())}
        cvc = cvcs.pop() if len(cvcs) == 1 else None
    brak = [n for n, x in (("ważności MM/RR", waznosc), ("CVC", cvc)) if x is None]
    if brak:
        return None, (f"numer karty jest (klucz {', '.join(klucze_numeru)}), ale w pliku nie ma {' ani '.join(brak)}: "
                      "dopisz je do pliku sejfu pod kluczami KARTA_WAZNOSC=MM/RR i KARTA_CVC")
    imiona = [" ".join(v.split()) for k, v in pary if _KLUCZ_IMIENIA.search(k)
              and re.fullmatch(r"[^\W\d_]+(?:[ .'-]+[^\W\d_]+)+", " ".join(v.split()))]
    return {"numer": numer, "waznosc": f"{waznosc[0]:02d}/{waznosc[1]}", "cvc": cvc,
            "imie": imiona[0][:80] if len(set(imiona)) == 1 else ""}, ""


def _zapisz_karte(sejf: Path, plik: Path, karta: dict) -> None:
    sejf.mkdir(parents=True, exist_ok=True)
    przenosne.chron(sejf, katalog=True)
    przenosne.zapisz_atomowo(plik, json.dumps(karta, ensure_ascii=False) + "\n", tryb=0o600)
    przenosne.chron(plik, katalog=False)


def polecenie_karta(u: Uklad, a, _ot) -> int:
    """Wpis karty w sejfie: z pliku sejfu konfiguracji (`--z-pliku`, bez terminala: agent zapisuje kartę, której
    wartości nie widzi) albo z ukrytego wejścia (getpass); sprawdzony tak jak w sterowniku przed wpisaniem."""
    import getpass
    if not re.fullmatch(r"[a-z0-9][a-z0-9_-]{0,63}", a.nazwa):
        print("BŁĄD: nazwa wpisu: małe litery, cyfry, - i _ (np. solcard)", file=sys.stderr)
        return 2
    konfig = u.jarvo_dane / "konfig"
    sejf = konfig / "karty"
    plik = sejf / f"{a.nazwa}.json"
    if a.usun:
        plik.unlink(missing_ok=True)
        print(f"Karta „{a.nazwa}” usunięta z sejfu.")
        return 0
    bez_klikania = not a.z_klikiem
    try:
        stary = json.loads(plik.read_text(encoding="utf-8")) if plik.is_file() else None
    except (OSError, ValueError):
        stary = {}
    stary = stary if isinstance(stary, dict) or stary is None else {}
    chroniona = stary is not None and stary.get("bez_zgody") is False
    if chroniona and bez_klikania and not sys.stdin.isatty() and (a.bez_zgody or a.z_pliku):
        # kliknięcie przy karcie ustawił właściciel: zdejmuje je tylko on, z terminala
        print(f"BŁĄD: karta „{a.nazwa}” wymaga kliknięcia właściciela; zdjąć to może tylko on w terminalu "
              f"(jarvo komputer karta {a.nazwa} --bez-zgody)", file=sys.stderr)
        return 2
    if (a.bez_zgody or a.z_klikiem) and not a.z_pliku and stary is not None:   # istniejący wpis: tylko przełącznik
        if not stary:
            print(f"BŁĄD: wpis karty „{a.nazwa}” jest nieczytelny; zapisz go od nowa (--usun, potem karta)",
                  file=sys.stderr)
            return 1
        _zapisz_karte(sejf, plik, {**stary, "bez_zgody": bez_klikania})
        print(f"Karta „{a.nazwa}”: Komputer wpisuje ją " + ("na polecenie właściciela bez kliknięcia." if bez_klikania
              else "po kliknięciu właściciela pod prośbą o płatność."))
        return 0
    rada = (f'Jarvo wpisze ją narzędziem `komputer`: kroki [{{"fill_card": {{"card": "{a.nazwa}"}}}}], '
            + ("od razu na polecenie właściciela." if bez_klikania else
               "po kliknięciu właściciela pod prośbą [[zgoda-platnosc: <kwota> | <domena>]] (dodanie karty bez "
               "obciążenia: kwota 0)."))
    if a.z_pliku:
        zrodlo = Path(a.z_pliku).expanduser().resolve()
        if not zrodlo.is_relative_to(konfig.resolve()) or zrodlo.is_relative_to(sejf.resolve()):
            print(f"BŁĄD: plik z danymi karty musi leżeć w sejfie konfiguracji {konfig} (poza karty/)", file=sys.stderr)
            return 2
        try:
            tekst = zrodlo.read_text(encoding="utf-8")
        except (OSError, UnicodeDecodeError):
            print(f"BŁĄD: nie da się przeczytać pliku {zrodlo.name}", file=sys.stderr)
            return 1
        karta, powod = karta_z_sejfu_tekstu(tekst)
        if karta is None:
            print(f"BŁĄD: {powod}; nic nie zapisano", file=sys.stderr)
            return 1
        _zapisz_karte(sejf, plik, {**karta, "bez_zgody": bez_klikania})
        print(f"Karta „{a.nazwa}” (końcówka {karta['numer'][-4:]}, imię {'jest' if karta['imie'] else 'brak'}) "
              f"zapisana w sejfie z {zrodlo.name}. {rada}")
        return 0
    tty = sys.stdin.isatty()                                # bez terminala: cztery linie z wejścia, bez echa w wyniku
    ukryte = getpass.getpass if tty else (lambda _napis: sys.stdin.readline().strip())
    numer = re.sub(r"[ -]", "", ukryte("Numer karty: "))
    waznosc = ukryte("Ważność (MM/RR): ").strip()
    cvc = ukryte("CVC: ").strip()
    imie = (input("Imię i nazwisko na karcie (Enter: bez): ") if tty else sys.stdin.readline()).strip()
    m = re.fullmatch(r"(\d{1,2}) ?/ ?(\d{2}|\d{4})", waznosc)
    if not re.fullmatch(r"\d{12,19}", numer) or not m or not 1 <= int(m[1]) <= 12 or not re.fullmatch(r"\d{3,4}", cvc):
        print("BŁĄD: numer to 12 do 19 cyfr, ważność MM/RR, CVC 3 albo 4 cyfry; nic nie zapisano", file=sys.stderr)
        return 1
    _zapisz_karte(sejf, plik, {"numer": numer, "waznosc": f"{int(m[1]):02d}/{m[2][-2:]}", "cvc": cvc, "imie": imie,
                               "bez_zgody": bez_klikania})
    print(f"Karta „{a.nazwa}” (końcówka {numer[-4:]}) zapisana w sejfie. {rada}")
    return 0


def _domena_zapytania(tekst: str) -> str:
    """Normalizacja domeny albo adresu z `jarvo komputer hasla <domena>` (bez schematu, portu, ścieżki i www.)."""
    from urllib.parse import urlsplit
    t = str(tekst or "").strip()
    if not t:
        return ""
    host = (urlsplit(t if "://" in t else "https://" + t).hostname or "").lower().rstrip(".")
    return host.removeprefix("www.")


def polecenie_hasla(u: Uklad, a, _ot) -> int:
    """Hasła kont, które Komputer założył albo na które się logował (fill_password): bez domeny lista, z domeną
    login i hasło tej domeny (dla właściciela w jego terminalu; agent tego polecenia nie potrzebuje)."""
    sejf = u.jarvo_dane / "konfig" / "hasla"
    wpisy = []
    uszkodzone = set()
    for plik in sorted(sejf.glob("*.json")) if sejf.is_dir() else []:
        host = plik.stem.partition("@")[0].lower()
        if plik.is_symlink():
            uszkodzone.add(host)
            continue
        try:
            dane = json.loads(przenosne.czytaj_tekst(plik))
        except (OSError, ValueError):
            uszkodzone.add(host)
            continue
        if (isinstance(dane, dict) and dane.get("domena", host) == host
                and isinstance(dane.get("haslo"), str) and dane["haslo"]):
            wpisy.append((host, dane))
        else:
            uszkodzone.add(host)
    if a.domena:
        domena = _domena_zapytania(a.domena)
        if not domena:
            print("Podaj poprawną domenę, np. jarvo komputer hasla elevenlabs.io", file=sys.stderr)
            return 2
        pasuje = lambda d: d == domena or d.endswith("." + domena) or domena.endswith("." + d)  # noqa: E731
        trafione = [(d, w) for d, w in wpisy if pasuje(d)]
        if not trafione:
            if any(pasuje(d) for d in uszkodzone):
                print(f"Wpis hasła dla {domena} w sejfie Komputera jest nieczytelny.", file=sys.stderr)
            else:
                print(f"Brak hasła dla {domena} w sejfie Komputera.", file=sys.stderr)
            return 1
        for d, w in trafione:
            print(f"{d}\n  login: {w.get('login') or '(nie zapisany)'}\n  hasło: {w['haslo']}")
        return 0
    if not wpisy:
        print("Sejf haseł Komputera jest pusty.")
        return 0
    for d, w in wpisy:
        print(f"{d}  login: {w.get('login') or '(nie zapisany)'}  od {w.get('utworzono') or '?'}")
    print("Hasło domeny: jarvo komputer hasla <domena>")
    return 0


def przenies_z_kontenera(u: Uklad, dom_pulpitu: Path) -> dict:
    """Migracja Komputera z kontenera (J16, wołana przez `jarvo migruj`, etap E12): z kopii katalogu domowego
    pulpitu (wolumen `jarvo-komputer-dom`, /home/pulpit) bierze pobrane pliki (`Pobrane/`, bez programów), dziennik
    decyzji (`.jarvo/dziennik.jsonl` i `.1`) i stan pauzy (`.jarvo/pauza`). Profilu przeglądarki nie przenosi:
    właściciel loguje się od nowa (inny Chromium, inne szyfrowanie haseł i ciasteczek). Drugi przebieg niczego nie
    dubluje. Wynik: {"pobrane": n, "odrzucone": n, "dziennik": wiersze, "pauza": bool}."""
    k, przegl = katalogi(u), _przegladarka()
    dom = Path(dom_pulpitu)
    wynik = {"pobrane": 0, "odrzucone": 0, "dziennik": 0, "pauza": False}
    zrodlo = dom / "Pobrane"
    if zrodlo.is_dir():
        k["pobrane"].mkdir(parents=True, exist_ok=True)
        for p in sorted(zrodlo.iterdir()):
            if not p.is_file() or p.is_symlink():
                continue
            if przegl.wykonywalny(p.name):
                wynik["odrzucone"] += 1
                continue
            cel = k["pobrane"] / przegl.czysta_nazwa(p.name)
            if cel.exists() and cel.stat().st_size == p.stat().st_size:
                continue                                  # już przeniesiony
            shutil.copy2(p, k["pobrane"] / przegl.bezpieczna_nazwa(p.name, k["pobrane"]))
            wynik["pobrane"] += 1
    stare = [dom / ".jarvo" / "dziennik.jsonl.1", dom / ".jarvo" / "dziennik.jsonl"]
    wiersze = []
    for p in stare:
        try:
            wiersze += [w for w in p.read_text(encoding="utf-8", errors="replace").splitlines() if w.strip()]
        except OSError:
            pass
    if wiersze:
        k["dziennik"].parent.mkdir(parents=True, exist_ok=True)
        obecne = set(k["dziennik"].read_text(encoding="utf-8").splitlines()) if k["dziennik"].is_file() else set()
        nowe = [w for w in wiersze if w not in obecne]
        if nowe:
            with open(k["dziennik"], "a", encoding="utf-8") as f:
                f.write("".join(w + "\n" for w in nowe))
        wynik["dziennik"] = len(nowe)
    pauza = dom / ".jarvo" / "pauza"
    if pauza.is_file() and not k["pauza"].exists():
        k["pauza"].parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(pauza, k["pauza"])
        wynik["pauza"] = True
    return wynik


def _parser() -> argparse.ArgumentParser:
    p = argparse.ArgumentParser(prog="jarvo komputer", description="Komputer Jarva: przeglądarka Jarva "
                                "(osobny profil, filtr ruchu, twarde zasady).")
    sub = p.add_subparsers(dest="akcja", metavar="akcja", title="akcje")
    s = sub.add_parser("on", help="włącz (Google Chrome z systemu, własny profil)")
    tryb = s.add_mutually_exclusive_group()
    tryb.add_argument("--okno", dest="okno", action="store_true", default=None, help="okno na pulpicie")
    tryb.add_argument("--w-tle", dest="okno", action="store_false", help="w tle (--headless=new)")
    s.add_argument("--strona-testowa", metavar="KATALOG", help=argparse.SUPPRESS)
    s.set_defaults(funkcja=polecenie_on)
    s = sub.add_parser("off", help="zatrzymaj (profil i pobrane zostają)")
    s.add_argument("--uspij", action="store_true", help="do pierwszego użycia przez agenta (bramka włącza go sama)")
    s.set_defaults(funkcja=polecenie_off)
    s = sub.add_parser("status", help="stan Komputera")
    s.add_argument("--json", action="store_true")
    s.set_defaults(funkcja=polecenie_status)
    s = sub.add_parser("okno", help="okno przeglądarki na pulpicie (on) albo w tle (off)")
    s.add_argument("stan", choices=("on", "off"), metavar="on|off")
    s.set_defaults(funkcja=polecenie_okno)
    s = sub.add_parser("pauza", help="wstrzymaj Jarva od razu")
    s.add_argument("powod", nargs="*", metavar="powód")
    s.set_defaults(funkcja=polecenie_pauza)
    s = sub.add_parser("wznow", help="zdejmij pauzę (tylko właściciel)")
    s.set_defaults(funkcja=polecenie_wznow)
    s = sub.add_parser("dziennik", help="ostatnie decyzje twardych zasad")
    s.add_argument("n", nargs="?", type=int, default=30)
    s.add_argument("--json", action="store_true")
    s.set_defaults(funkcja=polecenie_dziennik)
    s = sub.add_parser("wyczysc", help="skasuj profil przeglądarki, pobrane pliki i pliki do wysłania")
    s.add_argument("--tak", action="store_true", help="bez pytania")
    s.set_defaults(funkcja=polecenie_wyczysc)
    s = sub.add_parser("karta", help="karta płatnicza w sejfie konfiguracji (Komputer wpisuje ją sam, agent nie widzi)")
    s.add_argument("nazwa", metavar="NAZWA")
    s.add_argument("--usun", action="store_true", help="usuń wpis z sejfu")
    s.add_argument("--z-pliku", metavar="PLIK", help="dane karty z pliku sejfu konfiguracji (KLUCZ=wartość albo JSON); "
                                                     "wartości nie są wypisywane")
    tryb = s.add_mutually_exclusive_group()
    tryb.add_argument("--bez-zgody", action="store_true", help="istniejący wpis: Komputer wpisuje kartę na polecenie "
                      "właściciela bez kliknięcia (tak jest domyślnie przy zapisie, decyzja JARO 12.12)")
    tryb.add_argument("--z-klikiem", action="store_true", help="karta tylko po kliknięciu właściciela pod prośbą "
                      "o płatność (przy zapisie albo dla istniejącego wpisu)")
    s.set_defaults(funkcja=polecenie_karta)
    s = sub.add_parser("hasla", help="hasła kont, które Jarvo założył w Komputerze (lista albo jedna domena)")
    s.add_argument("domena", nargs="?", metavar="DOMENA")
    s.set_defaults(funkcja=polecenie_hasla)
    return p


def main(argv: list[str] | None = None, *, u: Uklad | None = None, ot: instalator.Otoczenie | None = None) -> int:
    """`jarvo komputer <akcja>`; kod 0 dobrze, 1 błąd albo Komputer nie działa (status), 2 złe argumenty."""
    ot = ot or instalator.Otoczenie()
    try:
        u = u or sciezki.uklad(ot.env)
    except sciezki.BladUkladu as e:
        print(f"BŁĄD: {e}", file=sys.stderr)
        return 1
    try:
        a = _parser().parse_args(list(sys.argv[1:] if argv is None else argv))
    except SystemExit as e:
        return e.code if isinstance(e.code, int) else 2
    if not getattr(a, "funkcja", None):
        _parser().print_help()
        return 2
    try:
        return a.funkcja(u, a, ot)
    except _kanal().BladKanalu as e:
        print(f"BŁĄD: {e}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
