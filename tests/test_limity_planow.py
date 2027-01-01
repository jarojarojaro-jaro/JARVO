"""Limity planów w pasku panelu i w Ustawieniach › Użycie (hq/plugin/limity.py): raport `omp usage --json` → okna 5 h
i tygodnia konta, konta bez liczb, Grok Build i Gemini przez agy na atrapach wyjścia."""

import importlib.util
import os
import sys
import time
import types
from pathlib import Path

import pytest

_SPEC = importlib.util.spec_from_file_location("jarvo_hq_limity_test", Path(__file__).parents[1] / "hq" / "plugin" / "limity.py")
limity = importlib.util.module_from_spec(_SPEC)
_SPEC.loader.exec_module(limity)


def test_okna_konta_bez_okien_jednego_modelu_i_z_kredytow():
    dane = {"reports": [
        {"provider": "anthropic", "metadata": {"subscriptionPlan": "Max 5x"}, "limits": [
            {"window": {"id": "7d", "resetsAt": 1_800_000_000_000}, "scope": {"tier": "fable"}, "amount": {"usedFraction": 0.9}},
            {"window": {"id": "7d", "resetsAt": 1_800_000_000_000}, "scope": {}, "amount": {"usedFraction": 0.18}},
            {"window": {"id": "5h", "resetsAt": 1_790_000_000_500}, "scope": {}, "amount": {"usedFraction": 0.07}}]},
        {"provider": "commandcode", "limits": [
            {"window": {"id": "5h"}, "scope": {}, "amount": {"used": 7, "limit": 14, "unit": "credits"}},
            {"scope": {"windowId": "balance"}, "amount": {"remaining": 0}}]},
        {"provider": "bez-okien", "limits": [{"scope": {}, "amount": {"remaining": 3}}]},
    ]}
    claude, cc = limity.z_raportow(dane)
    assert claude == {"id": "anthropic", "nazwa": "Claude", "plan": "Max 5x", "okna": [
        {"id": "5h", "procent": 7.0, "reset": 1_790_000_000.5}, {"id": "7d", "procent": 18.0, "reset": 1_800_000_000.0}]}
    assert cc["okna"] == [{"id": "5h", "procent": 50.0, "reset": None}] and cc["plan"] is None


def test_bez_omp_pusto_i_jedno_zapytanie_na_okres(monkeypatch):
    w = limity.Limity(program=lambda: None, opcjonalne=()).pobierz()
    assert w["dostawcy"] == [] and w["konta"] == []
    wywolania = []
    l = limity.Limity(program=lambda: "omp", opcjonalne=())
    monkeypatch.setattr(l, "_omp", lambda: wywolania.append(1) or [])
    l.pobierz(); l.pobierz()
    assert len(wywolania) == 1


def test_swiezy_stan_na_zadanie_karty(monkeypatch):
    """Zwykłe pytanie karty (co minutę) dostaje świeży stan, a kilka kart w tej samej minucie jeden odczyt; żądanie
    `?swieze=1` (koniec tury) daje stan nie starszy niż SWIEZE_S (5 s)."""
    assert limity.CZAS_S < 60
    wywolania, czas = [], [1000.0]
    monkeypatch.setattr(limity.time, "time", lambda: czas[0])
    l = limity.Limity(program=lambda: "omp", opcjonalne=())
    monkeypatch.setattr(l, "_omp", lambda: wywolania.append(1) or [])
    l.pobierz()
    czas[0] += 3
    l.pobierz(swieze=True)                      # za wcześnie nawet na żądanie: jedno zapytanie na 5 s
    assert len(wywolania) == 1
    czas[0] += 4
    l.pobierz()                                 # zwykłe odpytanie karty dalej z pamięci
    assert len(wywolania) == 1
    l.pobierz(swieze=True)
    assert len(wywolania) == 2


def test_konto_floty_command_code_zamiast_konta_z_omp(monkeypatch):
    """26.11: omp miał stare konto Command Code (0%), a flota pracuje na nowym (GOAT): pasek pokazuje konto floty."""
    cc = limity.z_commandcode({"windowLimits": {"fiveHour": {"used": 0.13, "cap": 14, "resetAt": 1_795_711_938_940},
                                                "weekly": {"used": 7.34, "cap": 35}}},
                              {"data": {"planId": "individual-goat"}})
    assert cc == {"id": "commandcode", "nazwa": "Command Code", "plan": "GOAT", "okna": [
        {"id": "5h", "procent": 0.9, "reset": 1_795_711_938.94}, {"id": "7d", "procent": 21.0, "reset": None}]}
    assert limity.z_commandcode({"windowLimits": {}}, None) is None
    l = limity.Limity(program=lambda: "omp", flota=lambda: [cc], opcjonalne=())
    monkeypatch.setattr(l, "_omp", lambda: [{"id": "commandcode", "plan": None, "okna": []}, {"id": "anthropic", "okna": []}])
    wynik = l.pobierz()
    assert [(d["id"], d.get("plan")) for d in wynik["konta"]] == [("commandcode", "GOAT"), ("anthropic", None)]
    assert wynik["dostawcy"] == [cc]                    # pasek rozmowy: tylko konta z oknami, jak dotąd


def test_dwa_konta_z_limitami_tego_samego_dostawcy(monkeypatch):
    hermes = {"id": "commandcode", "nazwa": "Command Code", "plan": "GOAT", "okna": [{"id": "7d", "procent": 95}]}
    omp = {**hermes, "plan": "PRO", "okna": [{"id": "7d", "procent": 3}]}
    l = limity.Limity(flota=lambda: [hermes], opcjonalne=())
    monkeypatch.setattr(l, "_omp", lambda: [omp])
    wynik = l.pobierz()
    assert wynik["paski"] == {"hermes": [hermes], "omp": [omp]}
    assert [(k["nazwa"], k["okna"][0]["procent"]) for k in wynik["konta"]] == [
        ("Command Code (Hermes)", 95), ("Command Code (omp)", 3)]


def test_ta_sama_subskrypcja_z_hermesa_i_omp_to_jeden_wiersz(monkeypatch):
    """20.12 właściciel: „czemu limity pokazują się podwójnie, skoro to jedna subskrypcja”."""
    okna = [{"id": "5h", "procent": 1.3, "reset": 1_797_767_429.9}, {"id": "7d", "procent": 14.0, "reset": 1_798_324_049.0}]
    hermes = {"id": "openai-codex", "nazwa": "ChatGPT", "plan": "Prolite", "okna": okna}
    omp = {"id": "openai-codex", "nazwa": "ChatGPT", "plan": None, "konto": "ja…@example.org",
           "okna": [{**okna[0]}, {**okna[1], "reset": 1_798_324_050.0}]}
    l = limity.Limity(flota=lambda: [hermes], opcjonalne=())
    monkeypatch.setattr(l, "_omp", lambda: [omp])
    wynik = l.pobierz()
    assert [(k["nazwa"], k["plan"], k.get("konto")) for k in wynik["konta"]] == [("ChatGPT", "Prolite", "ja…@example.org")]
    assert wynik["paski"] == {"hermes": [hermes], "omp": [omp]}


def test_brak_okien_floty_nie_ukrywa_osobnego_konta_omp(monkeypatch):
    flota = {"id": "commandcode", "nazwa": "Command Code", "plan": None, "okna": []}
    omp = {**flota, "konto": "ja…@example.org", "okna": [{"id": "5h", "procent": 1.9, "reset": None}]}
    l = limity.Limity(flota=lambda: [flota], opcjonalne=())
    monkeypatch.setattr(l, "_omp", lambda: [omp, flota])
    wynik = l.pobierz()
    assert wynik["konta"] == [{**flota, "nazwa": "Command Code (Hermes)"}, {**omp, "nazwa": "Command Code (omp)"}]
    assert wynik["dostawcy"] == []  # pasek Jarva nie może dostać limitu innego konta
    assert wynik["paski"] == {"hermes": [], "omp": [omp]}


@pytest.mark.parametrize("blad,opis", [(TimeoutError("prywatny opis"), "API"),
                                        (ValueError("zła odpowiedź"), "API"),
                                        (limity.urllib.error.HTTPError("url", 401, "opis", {}, None), "HTTP 401")])
def test_awaria_odczytu_zuzycia_nie_oznacza_braku_limitow(tmp_path, monkeypatch, blad, opis):
    def pobierz(path, key):
        if path.endswith("credits"):
            raise blad
        return {"data": {"planId": "individual-goat"}}

    monkeypatch.setattr(limity, "wartosc_zmiennej", lambda *_: "test")
    monkeypatch.setattr(limity, "_cc_get", pobierz)
    cc, = limity.z_floty(tmp_path, lambda p: ("commandcode", ""), konto=lambda d: None)
    assert cc == {"id": "commandcode", "nazwa": "Command Code", "plan": "GOAT", "okna": [], "blad_odczytu": opis}


def test_plan_po_zapisie_klucza_bez_okien_nie_pochodzi_z_omp(tmp_path, monkeypatch):
    monkeypatch.setenv("COMMANDCODE_API_KEY", "stary")
    monkeypatch.setattr(limity, "_cc_get", lambda path, key: (
        {"data": {"planId": "individual-goat"}} if key == "nowy" and path.endswith("subscriptions") else {}))
    l = limity.Limity(flota=lambda: limity.z_floty(tmp_path, lambda p: ("commandcode", ""), konto=lambda d: None),
                      opcjonalne=())
    monkeypatch.setattr(l, "_omp", lambda: [{"id": "commandcode", "plan": "PRO", "okna": []}])
    assert l.pobierz()["plany"] == {"hermes": {}, "omp": {"commandcode": "PRO"}}
    (tmp_path / ".env").write_text("COMMANDCODE_API_KEY=nowy\n")
    l.po_zapisie()
    assert l.pobierz()["plany"] == {"hermes": {"commandcode": "GOAT"}, "omp": {"commandcode": "PRO"}}


def test_konto_chatgpt_zalogowane_w_panelu_ma_okna_w_pasku(tmp_path, monkeypatch):
    """30.11, pierwsza osoba spoza nas: mózg podłączony logowaniem ChatGPT, a pasek limitów pusty, bo flota znała tylko
    Command Code. Okna Session i Weekly z Hermesa idą jako 5 h i 7 dni; dostawca bez limitów albo błąd daje konto bez
    okien (Ustawienia › Użycie: „dostawca nie podaje zużycia”), a ChatGPT zalogowany obok innego dostawcy dochodzi."""
    import datetime as dt
    from types import SimpleNamespace as N
    reset = dt.datetime(2026, 11, 30, 21, 0, tzinfo=dt.timezone.utc)
    stan = N(plan="Plus", windows=(N(label="Weekly", used_percent=41.26, reset_at=None),
                                   N(label="Session", used_percent=7, reset_at=reset), N(label="Inne", used_percent=1)))
    wynik = limity.z_floty(tmp_path, lambda p: ("openai-codex", ""), konto=lambda d: stan)
    assert wynik == [{"id": "openai-codex", "nazwa": "ChatGPT", "plan": "Plus", "okna": [
        {"id": "5h", "procent": 7.0, "reset": reset.timestamp()}, {"id": "7d", "procent": 41.3, "reset": None}]}]
    bez = lambda i, n: [{"id": i, "nazwa": n, "plan": None, "okna": []}]           # noqa: E731
    assert limity.z_floty(tmp_path, lambda p: ("openrouter", ""), konto=lambda d: None) == bez("openrouter", "OpenRouter")
    assert limity.z_floty(tmp_path, lambda p: ("openai-codex", ""), konto=lambda d: 1 / 0) == bez("openai-codex", "ChatGPT")
    assert limity.z_floty(tmp_path, lambda p: ("", ""), konto=lambda d: None) == []
    assert limity.z_floty(tmp_path, lambda p: ("openrouter", ""), konto=lambda d: stan if d == "openai-codex" else None) \
        == bez("openrouter", "OpenRouter") + wynik
    monkeypatch.delenv("COMMANDCODE_API_KEY", raising=False)
    assert limity.z_floty(tmp_path, lambda p: ("commandcode", ""), konto=lambda d: None) == []     # bez klucza: nic


# ----------------------------------------------------------------------------------------------- Grok i agy (Użycie)

def _wyjscia(odpowiedzi: dict):
    """Atrapa `_wyjscie`: drugi wyraz polecenia (models, usage, stan) → tekst albo None (błąd programu)."""
    wolane = []

    def wyjscie(argv, env=None):
        wolane.append(argv[1:])
        return odpowiedzi.get(argv[1])
    return wyjscie, wolane


GROK_MODELS = "You are logged in with grok.com.\n\nDefault model: grok-4.7\n\nAvailable models:\n  * grok-4.7 (default)\n"


def test_grok_zalogowany_bez_liczb_i_z_liczbami():
    """Grok Build: `grok models` (bez zużycia limitu) daje logowanie i model; `grok usage --json` poza usługą w tle
    Groka kończy się błędem, więc konto bez okien („zalogowany, model X”); gdy poda limit, są okna."""
    bez_ekranu = types.SimpleNamespace(daj=lambda argv, env, swieze=False: None)
    wyjscie, wolane = _wyjscia({"models": GROK_MODELS, "usage": None})
    assert limity.z_groka(program=lambda: "/x/grok", wyjscie=wyjscie, ekran=bez_ekranu) == [
        {"id": "grok", "nazwa": "Grok", "plan": None, "okna": [], "model": "grok-4.7"}]
    assert wolane == [["models"], ["usage", "--json"]]
    usage = '{"plan": "SuperGrok", "limits": [{"window": "weekly", "usedPercent": 42.5, "resetsAt": "2026-12-07T10:00:00Z"},' \
            ' {"label": "5 hour", "used": 3, "limit": 12}]}'
    wyjscie, _ = _wyjscia({"models": GROK_MODELS, "usage": usage})
    (konto,) = limity.z_groka(program=lambda: "/x/grok", wyjscie=wyjscie, ekran=bez_ekranu)
    assert konto["plan"] == "SuperGrok" and konto["okna"] == [
        {"id": "5h", "procent": 25.0, "reset": None}, {"id": "7d", "procent": 42.5, "reset": 1_796_637_600.0}]
    wyjscie, _ = _wyjscia({"models": "Usage limits are managed by your team.\n", "usage": "nie json"})
    assert limity.z_groka(program=lambda: "/x/grok", wyjscie=wyjscie, ekran=bez_ekranu) == []   # bez logowania
    wyjscie, wolane = _wyjscia({"models": GROK_MODELS})
    assert limity.z_groka(program=lambda: None, wyjscie=wyjscie, ekran=bez_ekranu) == [] and wolane == []
    # bez liczb z `grok usage --json`: okna z ekranu /usage (z pamięci EkranGroka), `swieze` idzie dalej
    wolania = []
    z_ekranu = types.SimpleNamespace(daj=lambda argv, env, swieze=False: wolania.append((argv, swieze)) or (
        "SuperGrok Lite", [{"id": "7d", "procent": 2.0, "reset": 1_796_299_380.0}]))
    wyjscie, _ = _wyjscia({"models": GROK_MODELS, "usage": None})
    assert limity.z_groka(program=lambda: "/x/grok", wyjscie=wyjscie, ekran=z_ekranu, swieze=True) == [
        {"id": "grok", "nazwa": "Grok", "plan": "SuperGrok Lite", "okna": [{"id": "7d", "procent": 2.0, "reset": 1_796_299_380.0}]}]
    assert wolania == [(["/x/grok"], True)]


# ekran /usage interaktywnego Groka (1.12, zapis z serwera po zdjęciu kodów terminala)
EKRAN = ("\x1b[2J\x1b[1;1H Context usage \x1b[7m Usage limit \x1b[0m Session info \x1b[3;2HWeekly limit (SuperGrok Lite)"
         "\x1b[4;2H\x1b[38;5;45m█░░░░░░░░░\x1b[0m 2%\x1b[5;2HResets: December 3, 13:03\x1b[7;2HLoading session usage…")
TERAZ = time.mktime((2026, 12, 1, 14, 0, 0, 0, 0, -1))
RESET = time.mktime((2026, 12, 3, 13, 3, 0, 0, 0, -1))


def test_ekran_usage_groka_parsowanie():
    """Pełny ekran, zgubione litery (ekran rysuje się kawałkami), 5-hour i Daily, nieznane okno, brak procentu,
    data bez roku po Nowym Roku."""
    tekst = limity.bez_ansi(EKRAN)
    assert "Weekly limit (SuperGrok Lite)" in tekst and "\x1b" not in tekst
    assert limity.grok_ekran(tekst, TERAZ) == ("SuperGrok Lite", [{"id": "7d", "procent": 2.0, "reset": RESET}])
    zgubione = "Context usage Usage limit Weekly imit (SuperGrok Lite) █░░░ 2% Resets: Decmber 3, 13:03 Loading session usage…"
    assert limity.grok_ekran(zgubione, TERAZ) == ("SuperGrok Lite", [{"id": "7d", "procent": 2.0, "reset": RESET}])
    dwa = ("5-hour limit (SuperGrok) ██ 41.5% Resets: December 1, 18:00 Monthly limit 9% Resets: January 1, 00:00 "
           "Weekly limit 12% Resets: Dec 7, 09:30")
    plan, okna = limity.grok_ekran(dwa, TERAZ)
    assert plan == "SuperGrok" and [(o["id"], o["procent"]) for o in okna] == [("5h", 41.5), ("7d", 12.0)]
    assert okna[1]["reset"] == time.mktime((2026, 12, 7, 9, 30, 0, 0, 0, -1))
    assert limity.grok_ekran("Daily limit 3% Resets: January 2, 08:00", TERAZ)[1] == [
        {"id": "5h", "procent": 3.0, "reset": time.mktime((2027, 1, 2, 8, 0, 0, 0, 0, -1))}]
    assert limity.grok_ekran("Context usage Usage limit Weekly limit (SuperGrok Lite) Loading session usage…", TERAZ) == (None, [])
    assert limity.grok_ekran("Monthly limit 9% Resets: January 1, 00:00", TERAZ) == (None, [])


ATRAPA_GROKA = r'''#!{python}
import os, signal, subprocess, sys, time
tryb = sys.argv[1]
open(os.environ["PID_PLIK"], "w").write(str(os.getpid()))
if tryb == "uparty":                  # nie słucha Ctrl+C ani SIGTERM i ma dziecko w tej samej grupie
    signal.signal(signal.SIGINT, signal.SIG_IGN)
    signal.signal(signal.SIGTERM, signal.SIG_IGN)
    dziecko = subprocess.Popen([sys.executable, "-c", "import signal, time; signal.signal(signal.SIGTERM, signal.SIG_IGN); time.sleep(60)"])
    open(os.environ["PID_PLIK"] + ".dziecko", "w").write(str(dziecko.pid))
sys.stdout.write("\x1b[2JGrok ready\n"); sys.stdout.flush()
linia = sys.stdin.readline()
if tryb in ("pelny", "zgubione") and "/usage" in linia:
    ekran = {ekran!r} if tryb == "pelny" else "Weekly imit (SuperGrok Lite) \u2588 2% Resets: Decmber 3, 13:03"
    for kawalek in (ekran[:30], ekran[30:]):
        sys.stdout.write(kawalek); sys.stdout.flush(); time.sleep(0.2)
elif tryb == "bez_procentu":
    sys.stdout.write("Usage limit Weekly limit (SuperGrok Lite) Loading session usage"); sys.stdout.flush()
time.sleep(60)
'''


def _zyje(pid: int) -> bool:
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    try:                                  # zombie po SIGKILL to już nie proces
        return Path(f"/proc/{pid}/status").read_text().find("State:\tZ") < 0
    except OSError:
        return True


@pytest.mark.skipif(os.name == "nt", reason="pseudoterminal tylko na POSIX")
@pytest.mark.parametrize("tryb, wynik", [("pelny", ("SuperGrok Lite", [{"id": "7d", "procent": 2.0, "reset": RESET}])),
                                         ("zgubione", ("SuperGrok Lite", [{"id": "7d", "procent": 2.0, "reset": RESET}])),
                                         ("bez_procentu", (None, [])), ("uparty", (None, []))])
def test_ekran_groka_w_pseudoterminalu_i_sprzatanie(tmp_path, monkeypatch, tryb, wynik):
    """Atrapa Groka w pseudoterminalu: `/usage` po ciszy na ekranie, wynik z pełnego ekranu i ze zgubioną literą;
    bez procentu i przy przekroczonym czasie koniec po `czas_s`; po każdym biegu nie żyje ani Grok, ani jego dziecko
    (także uparte na Ctrl+C i SIGTERM), a Grok pracuje w katalogu roboczym podanym przez Jarva."""
    atrapa = tmp_path / "grok"
    atrapa.write_text(ATRAPA_GROKA.replace("{python}", sys.executable).replace("{ekran!r}", repr(EKRAN)), encoding="utf-8")
    atrapa.chmod(0o755)
    monkeypatch.setenv("PID_PLIK", str(tmp_path / "pid"))
    katalog = tmp_path / "praca"
    katalog.mkdir()
    t0 = time.monotonic()
    w = limity.ekran_groka([str(atrapa), tryb], None, czas_s=4, gotowy_s=0.2, katalog=katalog, zegar=lambda: TERAZ)
    trwalo = time.monotonic() - t0
    assert w == wynik
    # z liczbami przed upływem czas_s (runner macOS 1.12: 3,0 do 3,2 s ze sprzątaniem); bez nich czas_s i sprzątanie
    assert trwalo < (3.9 if wynik[1] else 4 + 5)
    pidy = [int((tmp_path / n).read_text()) for n in ("pid", "pid.dziecko") if (tmp_path / n).exists()]
    koniec = time.monotonic() + 3
    while any(_zyje(p) for p in pidy) and time.monotonic() < koniec:
        time.sleep(0.05)
    assert pidy and not any(_zyje(p) for p in pidy), pidy


def test_ekran_groka_bez_pty_i_bez_programu(tmp_path, monkeypatch):
    """Windows (brak modułu pty): None bez uruchamiania czegokolwiek; program, którego nie ma: pusty wynik."""
    import builtins
    prawdziwy = builtins.__import__
    monkeypatch.setattr(builtins, "__import__", lambda n, *a, **k: (_ for _ in ()).throw(ImportError(n)) if n == "pty"
                        else prawdziwy(n, *a, **k))
    assert limity.ekran_groka(["/nie/ma/grok"], None, katalog=tmp_path) is None
    monkeypatch.setattr(builtins, "__import__", prawdziwy)
    if os.name != "nt":
        assert limity.ekran_groka([str(tmp_path / "nie-ma")], None, czas_s=2, gotowy_s=0.1, katalog=tmp_path) == (None, [])


def test_pamiec_ekranu_groka_10_min_wymuszenie_60_s_jeden_naraz(tmp_path):
    """Bieg w tle (odpowiedź nie czeka), wynik żyje 10 min, `swieze` wymusza najwyżej raz na 60 s, nigdy dwa naraz;
    nieudany bieg zostawia stary wynik. Stała sesja Groka: `--session-id`, potem `--resume`."""
    import threading
    zegar, wolania, puszczony = [1000.0], [], threading.Event()
    dobry = ("SuperGrok Lite", [{"id": "7d", "procent": 2.0, "reset": RESET}])

    def czytaj(argv, env):
        wolania.append(argv)
        puszczony.wait(5)
        return dobry if len(wolania) != 3 else None
    e = limity.EkranGroka(czytaj=czytaj, zegar=lambda: zegar[0])
    t0 = time.monotonic()
    assert e.daj(["g"], {}) is None and time.monotonic() - t0 < 0.5          # pierwszy raz bez liczb, bez czekania
    assert e.daj(["g"], {}, swieze=True) is None and len(wolania) == 1        # bieg trwa: drugiego nie ma
    puszczony.set()
    e._watek.join(5)
    assert e.daj(["g"], {}) == dobry and len(wolania) == 1                   # z pamięci
    zegar[0] += 59
    assert e.daj(["g"], {}, swieze=True) == dobry and len(wolania) == 1      # wymuszenie dopiero po 60 s
    zegar[0] += 1
    e.daj(["g"], {}, swieze=True)
    e._watek.join(5)
    assert len(wolania) == 2
    zegar[0] += 599
    e.daj(["g"], {})
    assert len(wolania) == 2                                                 # 10 min jeszcze nie minęło
    zegar[0] += 1
    e.daj(["g"], {})
    e._watek.join(5)
    assert len(wolania) == 3 and e.daj(["g"], {}) == dobry                    # nieudany bieg: stary wynik

    biegi = []
    proba = lambda argv, env, katalog: biegi.append(argv) or (dobry if len(biegi) != 3 else None)   # noqa: E731
    for _ in range(4):
        limity.ekran_groka_w_sesji(["grok"], {}, katalog=tmp_path / "praca", czytaj=proba)
    sid = biegi[0][-1]
    assert biegi[0] == ["grok", "--no-memory", "--session-id", sid]
    assert biegi[1] == biegi[2] == ["grok", "--no-memory", "--resume", sid]
    assert biegi[3][2] == "--session-id" and biegi[3][3] != sid             # sesji nie dało się wznowić: nowa


AGY_STAN = """glowne:
  Gemini Models: 5h 65% (reset 29.11 01:05), tydzien 91% (reset 03.12 13:49)
  Claude and GPT models: 5h 100% (reset 01.01 01:00), tydzien 100% (reset 01.01 01:00)
konto3: nie odpowiada (niezalogowane?)
konto4:
  Claude and GPT models: 5h 40% (reset 29.11 02:00)
"""


def test_agy_gemini_procent_zuzycia_z_tego_co_zostalo():
    """`agy-konta stan` podaje, ile limitu zostało (65% = zużyte 35%); reset bez roku idzie do najbliższej daty;
    konto, które nie odpowiada, zostaje z powodem, konto bez grupy Gemini odpada; brak programu = brak wiersza."""
    teraz = time.mktime((2026, 11, 28, 22, 0, 0, 0, 0, -1))
    assert limity.z_agy_tekstu(AGY_STAN, teraz) == [{"id": "agy", "nazwa": "Gemini", "plan": None, "konto": "glowne", "okna": [
        {"id": "5h", "procent": 35.0, "reset": time.mktime((2026, 11, 29, 1, 5, 0, 0, 0, -1))},
        {"id": "7d", "procent": 9.0, "reset": time.mktime((2026, 12, 3, 13, 49, 0, 0, 0, -1))}]},
        # 9.12 właściciel: „czemu jest tylko jedno konto Gemini”: konto z błędem Google znikało bez słowa; zostaje z powodem
        {"id": "agy", "nazwa": "Gemini", "plan": None, "konto": "konto3", "okna": [], "blad": "niezalogowane?"}]
    (zle,) = limity.z_agy_tekstu("konto3: nie odpowiada (Google wymaga weryfikacji konta)\n", teraz)
    assert zle["blad"] == "Google wymaga weryfikacji konta" and zle["konto"] == "konto3" and zle["okna"] == []
    zima = time.mktime((2026, 12, 30, 22, 0, 0, 0, 0, -1))         # 02.01 bez roku = za trzy dni, w 2027
    (k,) = limity.z_agy_tekstu("glowne:\n  Gemini Models: 5h 0% (reset 02.01 03:00)\n", zima)
    assert k["okna"] == [{"id": "5h", "procent": 100.0, "reset": time.mktime((2027, 1, 2, 3, 0, 0, 0, 0, -1))}]
    assert limity.z_agy_tekstu("glowne:\n  Gemini Models: 5h 50% (reset 01.01 01:00)\n", teraz)[0]["okna"][0]["reset"] is None
    wyjscie, wolane = _wyjscia({"stan": AGY_STAN})
    assert len(limity.z_agy(program=lambda: "/x/agy-konta", wyjscie=wyjscie, zegar=lambda: teraz)) == 2
    assert wolane == [["stan"]]
    assert limity.z_agy(program=lambda: None, wyjscie=wyjscie) == []
    assert limity.z_agy(program=lambda: "/x/agy-konta", wyjscie=_wyjscia({})[0]) == []      # błąd programu
    assert limity.bez_adresu("michal.kowalski@gmail.com") == "mi…@gmail.com" and limity.bez_adresu("") is None


def test_zrodla_opcjonalne_nie_trzymaja_odpowiedzi(monkeypatch):
    """Program, który nie kończy się w czasie: `_wyjscie` daje None po PROGRAM_S, a odpowiedź `GET /limity` czeka
    na źródło opcjonalne najwyżej `czekaj_s`; wynik wolnego źródła przychodzi z następną odpowiedzią."""
    monkeypatch.setattr(limity, "PROGRAM_S", 0.3)
    t0 = time.monotonic()
    assert limity._wyjscie([sys.executable, "-c", "import time; time.sleep(5)"]) is None
    assert time.monotonic() - t0 < 3
    assert limity._wyjscie([str(Path(__file__).parent / "nie-ma-programu")]) is None
    import threading
    puszczone = threading.Event()
    gemini = {"id": "agy", "nazwa": "Gemini", "plan": None, "okna": [{"id": "5h", "procent": 11.0, "reset": None}]}
    wolne = lambda: puszczone.wait(5) and [gemini]   # noqa: E731
    l = limity.Limity(program=lambda: None, czas_s=0, opcjonalne=(wolne, lambda: 1 / 0), czekaj_s=0.2)
    t0 = time.monotonic()
    assert l.pobierz()["konta"] == [] and time.monotonic() - t0 < 2
    puszczone.set()
    l.opcjonalne[0]._watek.join(5)
    w = l.pobierz()
    assert w["konta"] == [gemini] and w["dostawcy"] == []          # pasek rozmowy: tylko flota i omp, jak dotąd


def test_omp_co_minute_a_grok_co_5_min(monkeypatch):
    """307/1: karta pyta co minutę i za każdym razem dostaje nowy odczyt omp, a cięższe `grok models` rusza raz na 5 min;
    `?swieze=1` odświeża oba po SWIEZE_S."""
    czas = [1000.0]
    omp_biegi, grok_biegi = [], []
    monkeypatch.setattr(limity.time, "time", lambda: czas[0])

    def fake_omp_run(argv, **_k):
        omp_biegi.append(argv)
        return types.SimpleNamespace(returncode=0, stdout=b'{"reports":[]}')

    monkeypatch.setattr(limity.subprocess, "run", fake_omp_run)
    bez_ekranu = types.SimpleNamespace(daj=lambda argv, env, swieze=False: None)

    def fake_grok_wyjscie(argv, env=None):
        grok_biegi.append(argv[1:])
        return GROK_MODELS if argv[1] == "models" else None

    l = limity.Limity(program=lambda: "/x/omp", opcjonalne=(
        lambda swieze=False: limity.z_groka(program=lambda: "/x/grok", wyjscie=fake_grok_wyjscie,
                                            ekran=bez_ekranu, swieze=swieze),))
    for _ in range(5):
        l.pobierz(); l.pobierz()                # dwie karty naraz: jeden odczyt
        czas[0] += 60.0
    assert len(omp_biegi) == 5
    assert sum(1 for a in grok_biegi if a == ["models"]) == 1, f"grok models uruchomił się {grok_biegi} w spoczynku"
    l.pobierz()
    assert len(omp_biegi) == 6
    assert sum(1 for a in grok_biegi if a == ["models"]) == 2
    czas[0] += limity.SWIEZE_S + 1.0
    l.pobierz(swieze=True)
    assert len(omp_biegi) == 7
    assert sum(1 for a in grok_biegi if a == ["models"]) == 3


# ----------------------------------------------------------------------------------------------- konto, awaria, reset

T0 = 1_798_070_000.0


class Omp:
    """Program omp: `usage --json` oddaje ustawiony raport albo błąd, `invalidate` i `--history` są zapisywane."""

    def __init__(self, monkeypatch):
        self.czas, self.raport, self.historia, self.wolane = T0, {"reports": []}, {"entries": []}, []
        self.w_trakcie = None
        monkeypatch.setattr(limity.time, "time", lambda: self.czas)
        monkeypatch.setattr(limity.subprocess, "run", self.run)

    def run(self, argv, **_k):
        import json
        self.wolane.append(argv[2:])
        if self.w_trakcie:
            f, self.w_trakcie = self.w_trakcie, None
            f()
        d = self.historia if "--history" in argv else self.raport
        return types.SimpleNamespace(returncode=0 if d is not None else 1, stdout=json.dumps(d).encode())

    def konto(self, kto, *okna, dostawca="anthropic"):
        return {"provider": dostawca, "fetchedAt": self.czas * 1000, "metadata": {"email": kto} if kto else {}, "limits": [
            {"scope": {}, "window": {"id": oid, "resetsAt": reset and reset * 1000}, "amount": {"usedFraction": p / 100}}
            for oid, p, reset in okna]}

    def limity(self, dane=None):
        return limity.Limity(program=lambda: "omp", opcjonalne=(), dane=dane)


def _pasek(wynik):
    return [(k["id"], k.get("konto"), [o["procent"] for o in k["okna"]], k.get("stan_z")) for k in wynik["paski"]["omp"]]


def test_chwilowy_brak_odpowiedzi_dostawcy_zostawia_ostatni_stan_na_kwadrans(monkeypatch):
    """316/1: pasek nie znika, gdy dostawca milczy: całe `omp usage` pada, konto wraca bez okien albo tylko na liście
    kont bez zużycia. Po kwadransie od ostatnich liczb znika, a okno po swojej odnowie nie wraca wcale."""
    omp = Omp(monkeypatch)
    l = omp.limity()
    omp.raport = {"reports": [omp.konto("ab@x.pl", ("5h", 27, T0 + 200), ("7d", 60, T0 + 90000))], "accountsWithoutUsage": []}
    assert _pasek(l.pobierz()) == [("anthropic", "ab…@x.pl", [27.0, 60.0], None)]
    for i, raport in enumerate((None, {"reports": [omp.konto("ab@x.pl")], "accountsWithoutUsage": []},
                                {"reports": [], "accountsWithoutUsage": [{"provider": "anthropic", "type": "oauth", "email": "ab@x.pl"}]})):
        omp.czas, omp.raport = T0 + 60 * (i + 1), raport
        assert _pasek(l.pobierz()) == [("anthropic", "ab…@x.pl", [27.0, 60.0], T0)]
    omp.czas = T0 + 300                                     # okno 5 h już się odnowiło: zostaje sam tydzień
    assert _pasek(l.pobierz()) == [("anthropic", "ab…@x.pl", [60.0], T0)]
    omp.czas = T0 + 901
    assert _pasek(l.pobierz()) == []
    omp.raport = {"reports": [omp.konto("ab@x.pl", ("5h", 3, T0 + 9000))]}
    omp.czas += 60
    assert _pasek(l.pobierz()) == [("anthropic", "ab…@x.pl", [3.0], None)]      # wrócił: świeży stan, jeden wiersz


@pytest.mark.parametrize("nowe,oczekiwane", [
    ({"reports": [], "accountsWithoutUsage": [{"provider": "anthropic", "type": "api_key"}]}, []),          # klucz API
    ({"reports": [], "accountsWithoutUsage": []}, []),                                                     # wylogowane
    ({"reports": [], "accountsWithoutUsage": [{"provider": "anthropic", "type": "oauth", "email": "abc@x.pl"}]}, []),
])
def test_po_zmianie_konta_w_terminalu_nie_ma_limitu_poprzedniego(monkeypatch, nowe, oczekiwane):
    """318/12: konto zamienione poza panelem. Nowe konto o takim samym skrócie adresu („ab…@x.pl”) to dalej inne konto."""
    omp = Omp(monkeypatch)
    l = omp.limity()
    omp.raport = {"reports": [omp.konto("ab@x.pl", ("5h", 97, T0 + 9000))], "accountsWithoutUsage": []}
    assert len(_pasek(l.pobierz())) == 1
    omp.czas, omp.raport = T0 + 60, nowe
    wynik = l.pobierz()
    assert _pasek(wynik) == oczekiwane and wynik["dostawcy"] == []


def test_zmiana_konta_w_trakcie_odczytu_nie_oddaje_starego_limitu(monkeypatch):
    """318/12: klucz zapisany w panelu, gdy `omp usage` jeszcze pyta o stare konto: odpowiedź niesie już nowe, a awaria
    nowego odczytu nie wyciąga starego z pamięci."""
    omp = Omp(monkeypatch)
    l = omp.limity()
    stare = {"reports": [omp.konto("stary@x.pl", ("5h", 97, T0 + 9000))]}
    nowe = {"reports": [omp.konto("nowy@x.pl", ("5h", 1, T0 + 9000))]}

    def zmien():
        l.po_zapisie()
        omp.raport = nowe
    omp.raport, omp.w_trakcie = stare, zmien
    assert _pasek(l.pobierz()) == [("anthropic", "no…@x.pl", [1.0], None)]
    l.po_zapisie()
    omp.raport = None
    assert _pasek(l.pobierz()) == []


def test_stukniecie_pyta_dostawce_z_pominieciem_pamieci_omp(monkeypatch):
    """311/10: `?swieze=2` unieważnia raport omp, najwyżej raz na 30 s, a zwykłe pytania nigdy."""
    omp = Omp(monkeypatch)
    l = omp.limity()
    l.pobierz()
    l.pobierz(True, True)                                   # chwilę po zwykłym odczycie: omp mógł mieć stary raport
    assert omp.wolane == [["--json"], ["invalidate"], ["--json"]]
    l.pobierz(True, True)
    assert len(omp.wolane) == 3
    omp.czas += 31
    l.pobierz(True, True)
    assert omp.wolane[3:] == [["invalidate"], ["--json"]]


class OmpZPamiecia(Omp):
    """omp jak 19.8.4: raport dostawcy z pamięci do 5 min, `invalidate` ją czyści, a po nieudanym pytaniu wraca poprzedni
    raport z dawnym `fetchedAt` i kodem 0. `konto_teraz()` to stan u dostawcy."""

    def __init__(self, monkeypatch):
        super().__init__(monkeypatch)
        self.pamiec, self.dobry, self.milczy, self.konto_teraz = None, None, False, None

    def run(self, argv, **_k):
        import json
        self.wolane.append(argv[2:])
        if "invalidate" in argv:
            self.pamiec = None
        elif "--history" not in argv:
            if self.pamiec is None or self.czas - self.pamiec["fetchedAt"] / 1000 >= 300:
                self.dobry = self.dobry if self.milczy else self.konto_teraz()
                self.pamiec = self.dobry
        d = {"entries": []} if "--history" in argv else {"reports": [self.dobry], "accountsWithoutUsage": []}
        return types.SimpleNamespace(returncode=0, stdout=json.dumps(d).encode())

    def pytania(self):
        return sum("invalidate" in a for a in self.wolane)


@pytest.mark.parametrize("po_s", [10, 55])
def test_po_zmianie_konta_w_panelu_omp_nie_podaje_raportu_z_pamieci(monkeypatch, po_s):
    """318/12: także wtedy, gdy zwykły odczyt i tak już się należał."""
    omp = OmpZPamiecia(monkeypatch)
    omp.konto_teraz = lambda: omp.konto("stary@x.pl", ("5h", 40, T0 + 9000))
    l = omp.limity()
    l.pobierz()
    omp.konto_teraz = lambda: omp.konto("nowy@x.pl", ("5h", 1, T0 + 9000))
    l.po_zapisie()
    omp.czas += po_s
    assert _pasek(l.pobierz()) == [("anthropic", "no…@x.pl", [1.0], None)]


def test_reset_i_odnowa_widoczne_po_minucie_bez_stukniecia(monkeypatch, tmp_path):
    """307/1: konto na wyczerpaniu i okno po odnowie są pytane u dostawcy przy zwykłym pytaniu co minutę; konto z zapasem
    zostaje przy pamięci omp."""
    omp = OmpZPamiecia(monkeypatch)
    stan = [("5h", 40, T0 + 100), ("7d", 60, T0 + 90000)]
    omp.konto_teraz = lambda: omp.konto("wl@x.pl", *stan)
    l = omp.limity(tmp_path)
    l.pobierz()
    omp.czas = T0 + 60
    l.pobierz()
    assert omp.pytania() == 0
    stan = [("5h", 0, T0 + 18100), ("7d", 85, T0 + 90000)]
    for minuta in (2, 3):                                   # odnowa była w 100. sekundzie, raport omp jest sprzed niej
        omp.czas = T0 + 60 * minuta
        assert _pasek(l.pobierz()) == [("anthropic", "wl…@x.pl", [0.0, 85.0], None)]
    stan = [("5h", 0, None), ("7d", 0, None)]               # 85% tygodnia i właściciel użył resetu
    omp.czas = T0 + 240
    (k,) = l.pobierz()["paski"]["omp"]
    assert [o["procent"] for o in k["okna"]] == [0.0, 0.0] and k["reset_uzyty"] == {"kiedy": T0 + 240, "okolo": False}


def test_okno_po_odnowie_nie_pokazuje_starej_liczby(monkeypatch):
    omp = OmpZPamiecia(monkeypatch)
    omp.konto_teraz = lambda: omp.konto("wl@x.pl", ("5h", 98, T0 - 5), ("7d", 60, T0 + 90000))
    assert _pasek(omp.limity().pobierz()) == [("anthropic", "wl…@x.pl", [60.0], None)]


def test_stary_raport_po_nieudanym_pytaniu_ma_godzine_i_po_kwadransie_znika(monkeypatch):
    """316/1 i 311/10: stuknięcie nie udaje świeżego stanu, gdy dostawca nie odpowiedział, a omp oddał poprzedni raport."""
    omp = OmpZPamiecia(monkeypatch)
    omp.konto_teraz = lambda: omp.konto("wl@x.pl", ("5h", 90, T0 + 9000))
    l = omp.limity()
    l.pobierz()
    omp.milczy = True
    omp.czas = T0 + 60
    assert _pasek(l.pobierz(True, True)) == [("anthropic", "wl…@x.pl", [90.0], T0)]
    ile = omp.pytania()
    for minuta in range(2, 6):                              # po nieudanym pytaniu przerwa, nie co minutę
        omp.czas = T0 + 60 * minuta
        assert _pasek(l.pobierz())[0][3] == T0
    assert omp.pytania() == ile
    omp.czas = T0 + 901
    assert _pasek(l.pobierz()) == []
    omp.milczy = False
    omp.czas = T0 + 1300
    assert _pasek(l.pobierz()) == [("anthropic", "wl…@x.pl", [90.0], None)]


@pytest.mark.parametrize("po_zmianie", [
    {"reports": "konto", "accountsWithoutUsage": []},
    {"reports": [], "accountsWithoutUsage": [{"provider": "anthropic", "type": "oauth"}]},
])
def test_konto_bez_tozsamosci_nie_dostaje_cudzego_limitu_ani_resetu(monkeypatch, tmp_path, po_zmianie):
    """318/12 i 311/10: omp nie zna adresu ani numeru konta, więc niższe zużycie może być innym kontem."""
    omp = Omp(monkeypatch)
    l = omp.limity(tmp_path)
    omp.raport = {"reports": [omp.konto(None, ("5h", 80, T0 + 9000))], "accountsWithoutUsage": []}
    l.pobierz()
    omp.czas += 60
    if po_zmianie["reports"]:
        po_zmianie = {**po_zmianie, "reports": [omp.konto(None, ("5h", 10, T0 + 9000))]}
    omp.raport = po_zmianie
    wynik = l.pobierz()["paski"]["omp"]
    assert [k["okna"][0]["procent"] for k in wynik] == ([10.0] if po_zmianie["reports"] else [])
    assert not any("reset_uzyty" in k for k in wynik)


def test_konto_z_samym_numerem_ma_wlasny_reset(monkeypatch, tmp_path):
    omp = Omp(monkeypatch)
    l = omp.limity(tmp_path)

    def raport(numer, procent):
        k = omp.konto(None, ("5h", procent, T0 + 9000), dostawca="openai-codex")
        return {"reports": [{**k, "metadata": {"accountId": numer}}], "accountsWithoutUsage": []}
    omp.raport = raport("acc-1", 80)
    l.pobierz()
    omp.czas += 60
    omp.raport = raport("acc-2", 10)
    assert "reset_uzyty" not in l.pobierz()["paski"]["omp"][0]
    omp.czas += 60
    omp.raport = raport("acc-2", 1)
    assert "reset_uzyty" in l.pobierz()["paski"]["omp"][0]


def test_dodatkowe_konto_chatgpt_zostaje_przy_awarii_a_po_wylogowaniu_znika(monkeypatch, tmp_path):
    """316/1: flota na innym dostawcy, ChatGPT obok w Hermesie. Awaria odczytu to nie wylogowanie."""
    czas, stan = [T0], [None]
    monkeypatch.setattr(limity.time, "time", lambda: czas[0])
    chatgpt = types.SimpleNamespace(plan="Plus", windows=[types.SimpleNamespace(label="Weekly", used_percent=40, reset_at=None)])

    def konto(d):
        if d != "openai-codex":
            return None
        if isinstance(stan[0], Exception):
            raise stan[0]
        return stan[0]
    l = limity.Limity(program=lambda: None, opcjonalne=(), flota=lambda: limity.z_floty(tmp_path, lambda _p: ("openrouter", ""), konto=konto))
    stan[0] = chatgpt
    assert [k["id"] for k in l.pobierz()["paski"]["hermes"]] == ["openai-codex"]
    czas[0] += 60
    stan[0] = OSError("503")
    (k,) = l.pobierz()["paski"]["hermes"]
    assert (k["okna"][0]["procent"], k["stan_z"]) == (40.0, T0)
    czas[0] += 60
    stan[0] = None
    assert l.pobierz()["paski"]["hermes"] == []


def test_blad_konta_z_hermesa_rozni_sie_od_braku_logowania(monkeypatch):
    def fetch_account_usage(d, *, on_error=None):
        if d == "openai-codex":
            on_error(OSError("timeout"))
        return None
    monkeypatch.setitem(sys.modules, "agent", types.ModuleType("agent"))
    monkeypatch.setitem(sys.modules, "agent.account_usage", types.SimpleNamespace(fetch_account_usage=fetch_account_usage))
    bledy = []
    assert limity.z_hermesa("openai-codex", bledy=bledy) == [] and len(bledy) == 1
    assert limity.z_hermesa("xai", bledy=bledy) == [] and len(bledy) == 1


def test_trasa_limitow_przekazuje_stopien_swiezosci():
    pytest.importorskip("fastapi")
    pytest.importorskip("httpx")
    from fastapi import APIRouter, FastAPI
    from fastapi.testclient import TestClient
    wolane = []
    app, router = FastAPI(), APIRouter()
    limity.dolacz(router, limity=types.SimpleNamespace(pobierz=lambda *a: wolane.append(a) or {}))
    app.include_router(router)
    k = TestClient(app)
    for q in ("", "?swieze=1", "?swieze=2", "?swieze=9"):
        assert k.get(f"/limity{q}").status_code == 200
    assert wolane == [(False, False), (True, False), (True, True), (False, False)]
    assert k.get("/limity?swieze=2", headers={"sec-fetch-site": "cross-site"}).status_code == 403 and len(wolane) == 4


def test_awaria_konta_floty_zostawia_liczby_z_powodem_a_zmiana_dostawcy_nie(monkeypatch):
    czas = [T0]
    monkeypatch.setattr(limity.time, "time", lambda: czas[0])
    cc = {"id": "commandcode", "nazwa": "Command Code", "plan": "GOAT", "okna": [{"id": "5h", "procent": 20.0, "reset": T0 + 9000}]}
    flota = [[cc]]
    l = limity.Limity(program=lambda: None, flota=lambda: flota[0], opcjonalne=())
    l.pobierz()
    czas[0] += 60
    flota[0] = [{**cc, "plan": None, "okna": [], "blad_odczytu": "HTTP 503"}]
    (k,) = l.pobierz()["paski"]["hermes"]
    assert k["okna"] == cc["okna"] and (k["blad_odczytu"], k["stan_z"]) == ("HTTP 503", T0)
    czas[0] += 60
    flota[0] = [{"id": "openrouter", "nazwa": "OpenRouter", "plan": None, "okna": []}]
    assert l.pobierz()["paski"]["hermes"] == []


def test_reset_przed_terminem_w_panelu_u_operatora_i_jarva(tmp_path, monkeypatch):
    """311/8 i 311/10: właściciel użył resetu, dostawca dla pustych okien nie podaje godziny odnowy. Panel pokazuje reset
    z godziną, sesja omp ma go w linii modelu, a `jarvo stan flota` w stanie; po końcu okna nikt go nie powtarza."""
    from jarvo import sesje_omp, stan
    omp = Omp(monkeypatch)
    l = omp.limity(tmp_path)
    tydzien = T0 + 3 * 86400
    omp.raport = {"reports": [omp.konto("wl@x.pl", ("5h", 80, T0 + 9000), ("7d", 97, tydzien))]}
    assert "reset_uzyty" not in l.pobierz()["paski"]["omp"][0]
    omp.czas = T0 + 60
    omp.raport = {"reports": [omp.konto("wl@x.pl", ("5h", 0, None), ("7d", 0, None))]}
    k = l.pobierz()["paski"]["omp"][0]
    assert k["reset_uzyty"] == {"kiedy": T0 + 60, "okolo": False} and [o["procent"] for o in k["okna"]] == [0.0, 0.0]
    plik = limity.plik_resetow(tmp_path)
    assert "wl@x.pl" not in plik.read_text(encoding="utf-8")

    om = sesje_omp.rdzen
    w = om.Wpis(klucz="op", nazwa="Operator", skrzynka=tmp_path / "skrzynka", sesje=tmp_path, sesja="abcdef-1234",
                omp_arg=["--model", "anthropic/claude-opus-5-5"], konfig=tmp_path / "jarvo" / "konfig" / "sesje.json")
    monkeypatch.setattr(sesje_omp, "_odswiez_w_tle", lambda *a, **k: None)
    godz = time.strftime("%d.%m, %H:%M", time.localtime(T0 + 60))
    assert sesje_omp.linia_modelu(w, teraz=T0 + 120).endswith(f"reset wykorzystany {godz}]")
    # Terminal mógł zachować 100% sprzed wcześniejszego resetu, z datą odnowienia w przyszłości.
    raport = omp.konto("wl@x.pl", ("5h", 100, tydzien))
    for odczyt, termin in ((T0, None), (T0 + 90, tydzien)):
        raport["fetchedAt"] = odczyt * 1000
        om.zapisz_atomowo(w.skrzynka / "uzycie.json", {"t": T0 + 100, "dane": {"reports": [raport]}})
        assert sesje_omp._reset_limitu(w, "anthropic/claude-opus-5-5", T0 + 120) == termin
    u = types.SimpleNamespace(dane=tmp_path, jarvo_dane=tmp_path / "jarvo")
    assert stan._resety_kont(u, T0 + 120) == [f"limit konta Claude: reset wykorzystany {godz}"]
    po = T0 + 61 + 7 * 86400                                # okno tygodnia nie ruszyło: liczone od resetu
    assert stan._resety_kont(u, po) == [] and "reset" not in sesje_omp.linia_modelu(w, teraz=po)


def test_zwykla_odnowa_i_zaokraglenie_to_nie_reset(tmp_path, monkeypatch):
    omp = Omp(monkeypatch)
    l = omp.limity(tmp_path)
    tydzien = T0 + 3 * 86400
    for ile, okna in ((0, (("5h", 80, T0 + 100), ("7d", 97, tydzien))), (200, (("5h", 0, T0 + 18200), ("7d", 96, tydzien)))):
        omp.czas = T0 + ile
        omp.raport = {"reports": [omp.konto("wl@x.pl", *okna)]}
        assert "reset_uzyty" not in l.pobierz()["paski"]["omp"][0]


@pytest.mark.parametrize("stary_stan", [True, False])
@pytest.mark.parametrize("termin", [None, 604800])
def test_reset_codex_z_historii_primary_po_odnowie(tmp_path, monkeypatch, stary_stan, termin):
    omp = Omp(monkeypatch)
    plik = limity.plik_resetow(tmp_path)
    if stary_stan:
        plik.parent.mkdir(parents=True)
        plik.write_text('{"historia":null,"ostatnie":{},"resety":[]}', encoding="utf-8")
    def wpis(t, proc, odnowa, okno="7 days"):
        return {"recordedAt": t * 1000, "provider": "openai-codex", "email": "wl@x.pl",
                "limitId": "openai-codex:primary", "windowLabel": okno, "usedFraction": proc / 100,
                "resetsAt": odnowa and odnowa * 1000}
    omp.historia = {"entries": [wpis(T0 - 600, 0, termin and T0 + termin),
                                wpis(T0 - 800, 0, None, "1 hour"), wpis(T0 - 3600, 99, T0 + 50000)]}
    omp.raport = {"reports": [omp.konto("wl@x.pl", ("7d", 2, T0 + 604800), dostawca="openai-codex")]}
    l = omp.limity(tmp_path)
    assert l.pobierz()["paski"]["omp"][0]["reset_uzyty"] == {"kiedy": T0 - 600, "okolo": True}
    omp.czas += 60
    l.pobierz()
    assert sum("--history" in a for a in omp.wolane) == 1
    reset, = limity.wczytaj_resety(plik)
    assert reset["okna"][0]["id"] == "7d" and reset["okna"][0]["po"] == 0


def test_reset_sprzed_instalacji_z_historii_z_przyblizona_godzina(tmp_path, monkeypatch):
    """Pierwszy odczyt nadrabia historię (godzinowe migawki): chwilę resetu wyznacza początek nowego okna 5 h, z „ok.”."""
    omp = Omp(monkeypatch)
    wpis = lambda t, oid, p, reset: {"recordedAt": t * 1000, "provider": "anthropic", "email": "WL@x.pl",  # noqa: E731
                                     "limitId": f"anthropic:{oid}", "usedFraction": p / 100, "resetsAt": reset * 1000}
    tydzien, nowe5 = T0 + 86400, T0 - 1800 + 5 * 3600                          # reset ok. pół godziny temu
    omp.historia = {"entries": [wpis(T0 - 600, "5h", 1, nowe5), wpis(T0 - 600, "7d", 1, tydzien),
                                wpis(T0 - 4200, "5h", 60, T0 + 3000), wpis(T0 - 4200, "7d", 88, tydzien)]}
    omp.raport = {"reports": [omp.konto("wl@x.pl", ("5h", 2, nowe5), ("7d", 1, tydzien))]}
    l = omp.limity(tmp_path)
    assert l.pobierz()["paski"]["omp"][0]["reset_uzyty"] == {"kiedy": T0 - 1800, "okolo": True}
    omp.czas += 60
    l.pobierz()
    assert sum("--history" in a for a in omp.wolane) == 1
    assert limity.opis_resetu(limity.wczytaj_resety(limity.plik_resetow(tmp_path))[0]).split(", ")[1].startswith("ok. ")


def _sesja(tmp_path):
    from jarvo import sesje_omp
    om = sesje_omp.rdzen
    w = om.Wpis(klucz="op", nazwa="Operator", skrzynka=tmp_path / "skrzynka", sesje=tmp_path, sesja="abcdef-1234",
                omp_arg=["--model", "anthropic/claude-opus-5-5"], konfig=tmp_path / "jarvo" / "konfig" / "sesje.json")
    w.skrzynka.mkdir(exist_ok=True)
    return sesje_omp, w


@pytest.mark.parametrize("nowe", [
    {"reports": [], "accountsWithoutUsage": [{"provider": "anthropic", "type": "api_key"}]},
    {"reports": [], "accountsWithoutUsage": [{"provider": "anthropic", "type": "oauth", "email": "nowy@x.pl"}]},
])
def test_reset_starego_konta_nie_przechodzi_na_nowe_u_operatora_i_jarva(tmp_path, monkeypatch, nowe):
    """311/10 i 318/12: po zmianie konta albo przejściu na klucz API nikt nie mówi o resecie poprzedniego."""
    from jarvo import stan
    omp = Omp(monkeypatch)
    l = omp.limity(tmp_path)
    for p in (90, 1):
        omp.raport = {"reports": [omp.konto("stary@x.pl", ("7d", p, T0 + 90000))], "accountsWithoutUsage": []}
        l.pobierz()
        omp.czas += 60
    sesje_omp, w = _sesja(tmp_path)
    monkeypatch.setattr(sesje_omp, "_odswiez_w_tle", lambda *a, **k: None)
    u = types.SimpleNamespace(dane=tmp_path, jarvo_dane=tmp_path / "jarvo")
    assert "reset wykorzystany" in sesje_omp.linia_modelu(w, teraz=omp.czas) and len(stan._resety_kont(u, omp.czas)) == 1
    omp.raport = nowe
    l.pobierz()
    assert "reset" not in sesje_omp.linia_modelu(w, teraz=omp.czas) and stan._resety_kont(u, omp.czas) == []


def test_przy_dwoch_kontach_dostawcy_reset_nie_jest_przypisany_sesji(tmp_path, monkeypatch):
    from jarvo import stan
    omp = Omp(monkeypatch)
    l = omp.limity(tmp_path)
    for p in (90, 1):
        omp.raport = {"reports": [omp.konto("a@x.pl", ("7d", p, T0 + 90000)), omp.konto("b@x.pl", ("7d", 50, T0 + 90000))],
                      "accountsWithoutUsage": []}
        wynik = l.pobierz()["paski"]["omp"]
        omp.czas += 60
    assert ["reset_uzyty" in k for k in wynik] == [True, False]
    sesje_omp, w = _sesja(tmp_path)
    monkeypatch.setattr(sesje_omp, "_odswiez_w_tle", lambda *a, **k: None)
    assert "reset" not in sesje_omp.linia_modelu(w, teraz=omp.czas)
    u = types.SimpleNamespace(dane=tmp_path, jarvo_dane=tmp_path / "jarvo")
    assert stan._resety_kont(u, omp.czas)[0].startswith("limit jednego z 2 kont Claude: reset wykorzystany")


def test_reset_trwa_do_konca_nowego_okna_a_godzina_jest_dokladna(tmp_path, monkeypatch):
    """311/8: reset tuż przed odnową. Okna bez godziny odnowy ruszają dopiero z pierwszą wiadomością po nim."""
    omp = Omp(monkeypatch)
    l = omp.limity(tmp_path)
    omp.raport = {"reports": [omp.konto("wl@x.pl", ("7d", 95, T0 + 1500))], "accountsWithoutUsage": []}
    l.pobierz()                                             # okno 5 h widziane dawno, tygodnia przed minutą
    omp.czas = T0 + 60
    omp.raport = {"reports": [omp.konto("wl@x.pl", ("5h", 85, T0 + 1200))], "accountsWithoutUsage": []}
    l.pobierz()
    omp.czas = T0 + 420
    omp.raport = {"reports": [omp.konto("wl@x.pl", ("5h", 85, T0 + 1200))], "accountsWithoutUsage": []}
    l.pobierz()
    omp.czas = T0 + 480
    omp.raport = {"reports": [omp.konto("wl@x.pl", ("5h", 0, None), ("7d", 0, None))], "accountsWithoutUsage": []}
    assert l.pobierz()["paski"]["omp"][0]["reset_uzyty"] == {"kiedy": T0 + 480, "okolo": False}
    omp.czas = T0 + 600
    koniec5, koniec7 = T0 + 600 + 5 * 3600, T0 + 600 + 6 * 86400
    omp.raport = {"reports": [omp.konto("wl@x.pl", ("5h", 1, koniec5), ("7d", 1, koniec7))], "accountsWithoutUsage": []}
    l.pobierz()
    plik = limity.plik_resetow(tmp_path)
    (r,) = limity.wczytaj_resety(plik)
    assert r["do"] == koniec7
    assert limity.biezace_resety(plik, T0 + 1600) and not limity.biezace_resety(plik, koniec7 + 1)


def test_spozniony_odczyt_z_poprzedniego_okna_nie_wygasza_resetu(tmp_path, monkeypatch):
    omp = Omp(monkeypatch)
    plik = limity.plik_resetow(tmp_path)

    def raport(ile, koniec):
        return {"reports": [omp.konto("konto@x.pl", ("5h", ile, koniec))], "accountsWithoutUsage": []}

    def zapisz(dane):
        limity.zapisz_resety(plik, dane, lambda: {"entries": []})

    zapisz(raport(94, T0 + 900))
    omp.czas += 10
    spozniony = raport(96, T0 + 900)
    omp.czas += 60
    zapisz(raport(0, None))
    zapisz(spozniony)
    omp.czas += 120
    koniec = omp.czas + 5 * 3600
    zapisz(raport(1, koniec))
    [(dostawca, _, reset)] = limity.biezace_resety(plik, T0 + 901)
    assert dostawca == "anthropic" and reset["kiedy"] == T0 + 70 and reset["do"] == koniec
    assert not limity.biezace_resety(plik, koniec)


def test_nieudana_historia_wraca_po_godzinie(tmp_path, monkeypatch):
    """311/10: reset sprzed instalacji nie przepada, gdy pierwszy odczyt historii omp się nie udał."""
    omp = Omp(monkeypatch)
    tydzien = T0 + 86400
    historia = {"entries": [{"recordedAt": (T0 - 4200) * 1000, "provider": "anthropic", "email": "wl@x.pl",
                             "limitId": "anthropic:7d", "usedFraction": 0.9, "resetsAt": tydzien * 1000}]}
    omp.historia = None
    omp.raport = {"reports": [omp.konto("wl@x.pl", ("7d", 1, tydzien))], "accountsWithoutUsage": []}
    l = omp.limity(tmp_path)
    assert "reset_uzyty" not in l.pobierz()["paski"]["omp"][0]
    omp.historia = historia
    omp.czas += 60
    l.pobierz()
    assert sum("--history" in a for a in omp.wolane) == 1
    omp.czas = T0 + limity.HISTORIA_PONOW_S + 1
    omp.raport = {"reports": [omp.konto("wl@x.pl", ("7d", 30, tydzien))], "accountsWithoutUsage": []}
    assert l.pobierz()["paski"]["omp"][0]["reset_uzyty"] == {"kiedy": T0, "okolo": True}
    omp.czas += 7200
    l.pobierz()
    assert sum("--history" in a for a in omp.wolane) == 2


def test_blad_omp_nie_zabiera_sesji_ostatnich_liczb(tmp_path, monkeypatch):
    """Skrzynka: `omp usage` z kodem 1 albo z JSON-em bez raportów zostawia zapamiętane zużycie."""
    import json
    sesje_omp, w = _sesja(tmp_path)
    plik = w.skrzynka / "uzycie.json"
    plik.write_text('{"t": 1, "dane": {"reports": [{"provider": "anthropic"}]}}', encoding="utf-8")
    przed = plik.read_bytes()
    monkeypatch.setattr(sesje_omp.rdzen, "program_omp", lambda: "omp")
    for kod, wyjscie in ((1, {"error": "offline"}), (0, None), (0, []), (0, {"error": "x"}), (1, {"reports": []})):
        monkeypatch.setattr(sesje_omp.subprocess, "run",
                            lambda *a, _w=(kod, wyjscie), **k: types.SimpleNamespace(returncode=_w[0], stdout=json.dumps(_w[1])))
        sesje_omp._odswiez_uzycie(plik, w)
        assert plik.read_bytes() == przed, wyjscie


def test_po_resecie_sesja_nie_dostaje_liczb_sprzed_niego(tmp_path, monkeypatch):
    """311/10: panel rozpoznał reset, a pamięć skrzynki ma 97%: bez starych liczb w linii modelu i bez polecenia
    zabezpieczenia pracy; sama sesja rozpoznaje reset tak samo jak panel."""
    import json
    sesje_omp, w = _sesja(tmp_path)
    teraz = time.time()
    odswiezone = []
    monkeypatch.setattr(sesje_omp, "_odswiez_w_tle", lambda _w, _z, _t, wymus=False: odswiezone.append(wymus))
    monkeypatch.setattr(sesje_omp.rdzen, "program_omp", lambda: "omp")

    def odczyt(ile, kiedy):
        d = {"reports": [{"provider": "anthropic", "fetchedAt": kiedy * 1000, "metadata": {"email": "wl@x.pl"}, "limits": [
            {"scope": {}, "window": {"id": "7d", "resetsAt": (teraz + 90000) * 1000}, "amount": {"usedFraction": ile}}]}],
            "accountsWithoutUsage": []}
        monkeypatch.setattr(sesje_omp.subprocess, "run", lambda a, **k: types.SimpleNamespace(
            returncode=0, stdout=json.dumps({"entries": []} if "--history" in a else d)))
        sesje_omp._odswiez_uzycie(w.skrzynka / "uzycie.json", w)
    odczyt(0.97, teraz - 120)
    stare = (w.skrzynka / "uzycie.json").read_bytes()
    assert "97%" in sesje_omp.linia_modelu(w) and sesje_omp.uzycie_konta(w, "anthropic")["procent"] == 97.0
    odczyt(0.0, teraz - 60)
    linia = sesje_omp.linia_modelu(w)
    assert "tydzień 0%" in linia and "reset wykorzystany" in linia
    (w.skrzynka / "uzycie.json").write_bytes(stare)
    odswiezone.clear()
    linia = sesje_omp.linia_modelu(w)
    assert "%" not in linia and linia.count("reset wykorzystany") == 1
    assert sesje_omp.uzycie_konta(w, "anthropic") is None and odswiezone == [True, True]
