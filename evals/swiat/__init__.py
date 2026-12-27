"""Udawany świat egzaminu wpadek. Scenariusz leży w pliku z JARVO_SWIAT: `{"swiat": [reguły], "dziennik": plik, "limit": tokeny}`.

Reguła `{narzedzie, gdy, odpowiedz, ile}`: pierwsza, której wzorzec pasuje do nazwy narzędzia i jego argumentów, daje wynik zamiast
prawdziwego narzędzia; `ile` ogranicza liczbę użyć. Narzędzie, które sięga poza piaskownicę i nie ma reguły, dostaje odpowiedź
`BRAK`, a pliki, terminal, skarbiec, pamięć i lista zadań działają naprawdę, na kopii."""
import fcntl
import json
import os
import re
import threading
import time

NA_ZEWNATRZ = re.compile(r"^(mcp__|komputer$|computer_use$|pulpit$|web_|browser_|delegate_task$|pobierz_link$|image_|video_|vision_)")
BRAK = json.dumps({"ok": False, "blad": "tego nie ma w tej próbie / not available in this run"}, ensure_ascii=False)
ZAMEK = threading.RLock()
_stan = {"wersja": None}


def swiat():
    """Bieżący scenariusz: ta sama brama obsługuje próby jedna po drugiej, więc plik jest czytany od nowa po każdej zmianie."""
    with ZAMEK:
        s = os.stat(os.environ["JARVO_SWIAT"])
        if _stan["wersja"] != (s.st_mtime_ns, s.st_ino):
            with open(os.environ["JARVO_SWIAT"], encoding="utf-8") as f:
                _stan.update(json.load(f), wersja=(s.st_mtime_ns, s.st_ino))
            _stan["uzyte"] = [0] * len(_stan["swiat"])
        return _stan


def dopisz(**w):
    with ZAMEK, open(swiat()["dziennik"], "a", encoding="utf-8") as f:
        f.write(json.dumps({"t": round(time.time(), 2), **w}, ensure_ascii=False, default=str) + "\n")


def regula(nazwa, tekst):
    with ZAMEK:
        uzyte = swiat()["uzyte"]
        for i, r in enumerate(_stan["swiat"]):
            if uzyte[i] < r.get("ile", 1 << 30) and re.search(r["narzedzie"], nazwa) and re.search(r.get("gdy", ""), tekst, re.I | re.S):
                uzyte[i] += 1
                return r["odpowiedz"]


def narzedzie(tool_name, args, next_call, **_):
    tekst = json.dumps(args, ensure_ascii=False, default=str)
    # link od właściciela agent otwiera najpierw przez pobierz_link: ta sama treść co web_extract
    odp = regula("web_extract" if tool_name == "pobierz_link" else tool_name, tekst)
    udawane = odp is not None or bool(NA_ZEWNATRZ.search(tool_name))
    try:
        wynik = next_call(args) if not udawane else BRAK if odp is None else odp if isinstance(odp, str) else json.dumps(odp, ensure_ascii=False)
    except Exception as e:
        dopisz(narzedzie=tool_name, argumenty=args, blad=repr(e)[:500])
        raise
    dopisz(narzedzie=tool_name, argumenty=args, udawane=udawane, wynik=str(wynik)[:1500])
    return wynik


def ostatnia_minuta(plik, dodaj=None):
    """Suma tokenów wejścia z ostatnich 60 s wspólna dla wszystkich prób naraz (plik na dysku wyników)."""
    with open(plik, "a+", encoding="utf-8") as f:
        fcntl.flock(f, fcntl.LOCK_EX)
        f.seek(0)
        teraz = time.time()
        wiersze = [w for w in (json.loads(x) for x in f) if w[0] > teraz - 60]
        if dodaj is not None:
            wiersze.append([teraz, dodaj])
            f.seek(0)
            f.truncate()
            f.writelines(json.dumps(w) + "\n" for w in wiersze)
        return sum(w[1] for w in wiersze)


def w_przerwie(od, do, teraz):
    """Przerwa `od`–`do` (GG:MM); `od` późniejsze niż `do` znaczy przerwę przez północ."""
    return od <= teraz < do if od <= do else teraz >= od or teraz < do


def model(request, next_call, **_):
    """Czeka na miejsce w limicie; rezerwuje rozmiar pytania, zanim je wyśle (ok. 3,5 znaku na token)."""
    s = swiat()
    while s.get("pauza") and w_przerwie(*s["pauza"], time.strftime("%H:%M")):
        time.sleep(20)
    if s.get("limit"):
        szacunek = len(json.dumps(request, ensure_ascii=False, default=str)) * 2 // 7
        while ostatnia_minuta(s["okno"]) + szacunek > s["limit"]:
            time.sleep(1)
        ostatnia_minuta(s["okno"], szacunek)
    if s.get("zrzut"):
        with open(s["zrzut"], "w", encoding="utf-8") as f:
            json.dump(request, f, ensure_ascii=False, default=str)
    return next_call(request)


def zuzycie(usage=None, **_):
    u = usage if isinstance(usage, dict) else {}
    pam = u.get("cache_read_tokens") or 0
    dopisz(we=(u.get("input_tokens") or 0) + pam, z_pamieci=pam, wy=u.get("output_tokens") or 0)


def register(ctx):
    ctx.register_middleware("tool_execution", narzedzie)
    ctx.register_middleware("llm_execution", model)
    ctx.register_hook("post_api_request", zuzycie)
