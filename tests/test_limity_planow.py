"""Limity planów w pasku panelu i w Ustawieniach › Użycie (hq/plugin/limity.py): raport `omp usage --json` → okna 5 h
i tygodnia konta, konta bez liczb, Grok Build i Gemini przez agy na atrapach wyjścia."""

import importlib.util
import sys
import time
from pathlib import Path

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
    monkeypatch.setattr(l, "_zapytaj", lambda: wywolania.append(1) or [])
    l.pobierz(); l.pobierz()
    assert len(wywolania) == 1


def test_swiezy_stan_na_zadanie_karty(monkeypatch):
    """30.11 właściciel zresetował limit konta, a pasek dalej pokazywał 94%: odpowiedź żyje 30 s, a karta, która
    otwiera wysuwkę limitu albo wraca na ekran, dostaje stan nie starszy niż 5 s."""
    assert limity.CZAS_S <= 30
    wywolania, czas = [], [1000.0]
    monkeypatch.setattr(limity.time, "time", lambda: czas[0])
    l = limity.Limity(program=lambda: "omp", opcjonalne=())
    monkeypatch.setattr(l, "_zapytaj", lambda: wywolania.append(1) or [])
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
    wyjscie, wolane = _wyjscia({"models": GROK_MODELS, "usage": None})
    assert limity.z_groka(program=lambda: "/x/grok", wyjscie=wyjscie) == [
        {"id": "grok", "nazwa": "Grok", "plan": None, "okna": [], "model": "grok-4.7"}]
    assert wolane == [["models"], ["usage", "--json"]]
    usage = '{"plan": "SuperGrok", "limits": [{"window": "weekly", "usedPercent": 42.5, "resetsAt": "2026-12-07T10:00:00Z"},' \
            ' {"label": "5 hour", "used": 3, "limit": 12}]}'
    wyjscie, _ = _wyjscia({"models": GROK_MODELS, "usage": usage})
    (konto,) = limity.z_groka(program=lambda: "/x/grok", wyjscie=wyjscie)
    assert konto["plan"] == "SuperGrok" and konto["okna"] == [
        {"id": "5h", "procent": 25.0, "reset": None}, {"id": "7d", "procent": 42.5, "reset": 1_796_637_600.0}]
    wyjscie, _ = _wyjscia({"models": "Usage limits are managed by your team.\n", "usage": "nie json"})
    assert limity.z_groka(program=lambda: "/x/grok", wyjscie=wyjscie) == []          # bez logowania: brak wiersza
    wyjscie, wolane = _wyjscia({"models": GROK_MODELS})
    assert limity.z_groka(program=lambda: None, wyjscie=wyjscie) == [] and wolane == []   # brak programu


AGY_STAN = """glowne:
  Gemini Models: 5h 65% (reset 29.11 01:05), tydzien 91% (reset 03.12 13:49)
  Claude and GPT models: 5h 100% (reset 01.01 01:00), tydzien 100% (reset 01.01 01:00)
konto3: nie odpowiada (niezalogowane?)
konto4:
  Claude and GPT models: 5h 40% (reset 29.11 02:00)
"""


def test_agy_gemini_procent_zuzycia_z_tego_co_zostalo():
    """`agy-konta stan` podaje, ile limitu zostało (65% = zużyte 35%); reset bez roku idzie do najbliższej daty;
    konto, które nie odpowiada, i konto bez grupy Gemini odpadają; brak programu = brak wiersza."""
    teraz = time.mktime((2026, 11, 28, 22, 0, 0, 0, 0, -1))
    assert limity.z_agy_tekstu(AGY_STAN, teraz) == [{"id": "agy", "nazwa": "Gemini", "plan": None, "konto": "glowne", "okna": [
        {"id": "5h", "procent": 35.0, "reset": time.mktime((2026, 11, 29, 1, 5, 0, 0, 0, -1))},
        {"id": "7d", "procent": 9.0, "reset": time.mktime((2026, 12, 3, 13, 49, 0, 0, 0, -1))}]}]
    zima = time.mktime((2026, 12, 30, 22, 0, 0, 0, 0, -1))         # 02.01 bez roku = za trzy dni, w 2027
    (k,) = limity.z_agy_tekstu("glowne:\n  Gemini Models: 5h 0% (reset 02.01 03:00)\n", zima)
    assert k["okna"] == [{"id": "5h", "procent": 100.0, "reset": time.mktime((2027, 1, 2, 3, 0, 0, 0, 0, -1))}]
    assert limity.z_agy_tekstu("glowne:\n  Gemini Models: 5h 50% (reset 01.01 01:00)\n", teraz)[0]["okna"][0]["reset"] is None
    wyjscie, wolane = _wyjscia({"stan": AGY_STAN})
    assert len(limity.z_agy(program=lambda: "/x/agy-konta", wyjscie=wyjscie, zegar=lambda: teraz)) == 1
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
