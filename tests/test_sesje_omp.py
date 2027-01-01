"""jarvo/sesje_omp.py z atrapą `omp --mode rpc` (tests/atrapa_omp.py): tura, błąd, stop, trzymana dzierżawa = brak
tury, partia, kolejka przy zajętej sesji, terminal z blokadą, dopisek w trakcie tury (steer), niedostarczony
steer wraca, /compact, licznik, bezczynny proces się zamyka, terminal prosi o sesję, padnięty proces, restart
skrzynki w trakcie tury, polecenie `jarvo sesja`."""
from __future__ import annotations

import datetime
import io
import json
import os
import signal
import subprocess
import sys
import threading
import time
from pathlib import Path

import pytest

import atrapa_omp

pytestmark = pytest.mark.skipif(os.name == "nt", reason="sesje omp z blokadą: Linux i macOS")
fcntl = pytest.importorskip("fcntl")

from jarvo import cli, sesje_omp as so  # noqa: E402

om = so.rdzen
REPO = Path(__file__).resolve().parents[1]


@pytest.fixture
def at(tmp_path, monkeypatch):
    k = tmp_path / "atrapa"
    monkeypatch.setenv("ATRAPA_OMP", str(k))
    monkeypatch.setenv("JARVO_OMP", str(atrapa_omp.zrob(k)))
    monkeypatch.setattr(so, "BEZCZYNNA_S", 0.0)        # jak dawna tura `-p`: proces kończy się, gdy nic nie czeka
    # 1.12: straż w teście (terminal) zamknęła żywy omp Kernela, bo id atrapy to przedrostek jego sesji. Testy widzą
    # tylko procesy omp z katalogiem sesji w swoim katalogu tymczasowym, nigdy omp właściciela ani operatora
    prawdziwe, moj = so.straz_omp.procesy, os.path.realpath(tmp_path) + os.sep
    monkeypatch.setattr(so.straz_omp, "procesy",
                        lambda: [p for p in prawdziwe() if (p.get("katalog") or "").startswith(moj)])
    om._dzierzawy.clear()
    return k


def surowy_wpis(tmp_path, **panel):
    return {"nazwa": "Kernel", "skrzynka": str(tmp_path / "k" / "skrzynka"), "czat": "-1001", "watek": "7",
            "panel": {"zaplecze": "omp", "sesje": str(tmp_path / "k" / "sesje"), "sesja": "01a13b13-14db",
                      "cwd": str(tmp_path), "omp_arg": ["--no-context-files"], "potwierdzenia": True, **panel}}


@pytest.fixture
def w(tmp_path, at):
    wpis = om.wpis_z("gpu", surowy_wpis(tmp_path), tmp_path)
    (tmp_path / "k" / "sesje").mkdir(parents=True)
    wpis.katalogi()
    return wpis


def test_sekrety_wpisu_ida_do_srodowiska_omp(tmp_path):
    """24.11: Kernel nie miał NUMES_API_KEY, bo klucz leży w pliku, którego agent nie otwiera; `panel.sekrety`
    (zmienna → plik) czyta program i daje procesowi omp tylko nazwaną zmienną. Ścieżka spoza domu odpada."""
    plik = tmp_path / "konfig" / "numes.env"
    plik.parent.mkdir()
    plik.write_text("# konto third\nEMAIL=a@b.pl\nexport NUMES_API_KEY='nk-123'\nZLA LINIA\n", encoding="utf-8")
    w = om.wpis_z("gpu", surowy_wpis(tmp_path, sekrety={"NUMES_API_KEY": str(plik), "ZLY": "/etc/passwd",
                                                       "zla nazwa": str(plik)}), tmp_path)
    assert w.sekrety == {"NUMES_API_KEY": plik.resolve()}
    assert om.env_sekretow(w) == {"NUMES_API_KEY": "nk-123"}


def wywolania(at):
    p = at / "argv.jsonl"
    return [json.loads(l) for l in p.read_text().splitlines()] if p.exists() else []


def procesy(at):
    return [a for a in wywolania(at) if "rpc" in a]


def komendy(at, typ=None):
    p = at / "rpc.jsonl"
    wszystkie = [json.loads(l) for l in p.read_text().splitlines()] if p.exists() else []
    return [c for c in wszystkie if typ is None or c["type"] == typ]


def tury(at):
    return komendy(at, "prompt")


def telegramowa(w, nazwa, tekst="z telefonu"):
    om.zapisz_atomowo(w.nowe / nazwa, {"dopisek": "gpu", "tekst": tekst, "czas": "2026-11-17 12:00:00",
                                       "chat_id": "-1001", "watek": "7", "media": []})


def czekaj(warunek, czas=15.0, opis=""):
    koniec = time.time() + czas
    while time.time() < koniec:
        if warunek():
            return
        time.sleep(0.05)
    raise AssertionError(f"nie doczekałem się: {opis}")


def w_tle(w):
    t = threading.Thread(target=so.skrzynka, args=(w,), daemon=True)
    t.start()
    return t


def test_tura_z_panelu(w, at):
    (w.nowe / "a.png").write_bytes(b"\x89PNG obraz")
    om.wyslij(w, "sprawdź GPU", "k1", media=[str(w.nowe / "a.png")])
    assert so.skrzynka(w) == 0
    (argv,) = procesy(at)
    assert argv[argv.index("--session-dir") + 1] == str(w.sesje) and argv[argv.index("--resume") + 1] == w.sesja
    assert argv[argv.index("--mode") + 1] == "rpc" and "--no-ui" in argv and "--no-context-files" in argv
    (p,) = tury(at)
    assert "[Panel · gpu · " in p["message"] and "sprawdź GPU" in p["message"] and "[[czeka-na-tak]]" in p["message"]
    assert f"(załącznik: {w.nowe}/a.png)" in p["message"] and p["images"] == 1
    d = json.loads((w.zrobione / "panel-k1.json").read_text())
    assert d["odpowiedz"] == "Gotowe, zrobione." and om.przebieg(w, "k1")["stan"] == "gotowe"
    zdarzenia, _ = om.ogon(w, d["tura"])
    typy = [z["typ"] for z in zdarzenia]                      # delty w odstępie < SCALANIE_S idą jedną linią pliku
    assert typy[:2] == ["narzedzie", "narzedzie_koniec"] and typy[-1] == "koniec" and set(typy[2:-1]) == {"delta"}
    assert "".join(z["tekst"] for z in zdarzenia if z["typ"] == "delta") == "Gotowe, zrobione."
    bez_t = [{k: v for k, v in z.items() if k != "t"} for z in zdarzenia]
    assert bez_t[0] == {"typ": "narzedzie", "nazwa": "bash", "id": "c1", "intencja": "Sprawdzam GPU"}
    # wyjście kroku idzie do panelu na żywo (23.11 właściciel: „nie widać, co agent robi”), po redakcji sekretów
    assert bez_t[1] == {"typ": "narzedzie_koniec", "id": "c1", "nazwa": "bash", "tekst": "SEKRET", "blad": False}
    assert zdarzenia[-1]["ok"] is True
    s = om.czytaj_stan(w)
    assert s["tura"] is None and s["rpc"] is None and om.stan(w)["stan"] == "wolny"


def test_wiadomosc_w_bledach_i_strumieniu_panelu(w, at):
    (at / "tryb").write_text("blad")
    om.wyslij(w, "x", "k2")
    so.skrzynka(w)
    assert not (w.nowe / "panel-k2.json").exists() and om.przebieg(w, "k2")["stan"] == "blad"
    zdarzenia, _ = om.ogon(w, json.loads((w.bledy / "panel-k2.json").read_text())["tura"])
    assert zdarzenia[-1]["ok"] is False and "model niedostępny" in zdarzenia[-1]["blad"]


def test_wiadomosc_z_telegrama(w, at):
    telegramowa(w, "1.json")
    so.skrzynka(w)
    assert "[Telegram · gpu" in tury(at)[-1]["message"]


def test_limit_konta_wiadomosci_czekaja_i_skrzynka_wznawia_sama(w, at, monkeypatch):
    """29.11 właściciel: limit Opusa uciął Kernela w trakcie pracy na GPU. Tura na 429 nie idzie do bledy/: wiadomość
    czeka, stan mówi „limit do”, a po odnowieniu (retry-after) skrzynka sama robi turę z wiadomością i wznowieniem."""
    monkeypatch.setattr(so, "LIMIT_ZAPAS_S", 0.0)
    (at / "tryb").write_text("limit")
    om.wyslij(w, "zrób pomiar", "k1")
    stany = []
    oryg = so.Sesja.czekaj_na_limit

    def patrz(self):
        do = oryg(self)
        if do:
            stany.append((om.stan(w)["stan"], om.przebieg(w, "k1")["stan"]))
        return do

    monkeypatch.setattr(so.Sesja, "czekaj_na_limit", patrz)
    so.skrzynka(w)
    assert stany and stany[0] == ("limit", "kolejka")
    pierwsza, druga = tury(at)
    assert "zrób pomiar" in pierwsza["message"] and "zrób pomiar" in druga["message"]
    assert druga["message"].count("Próba wznowienia po limicie") == 1
    assert "#k1 · wiadomość 1/1" in druga["message"] and "[Limit ·" not in druga["message"]
    assert om.przebieg(w, "k1")["stan"] == "gotowe" and not list(w.bledy.iterdir())
    assert "limit" not in om.czytaj_stan(w) or om.czytaj_stan(w)["limit"] is None


def test_limit_czeka_na_wyczerpane_okno_i_nie_dubluje_pobudki(w, at, monkeypatch):
    s = so.Sesja(w)
    s.model = "openai-codex/gpt-6.3-astra"
    teraz = int(time.time())
    reset = teraz + 10560
    om.zapisz_atomowo(w.skrzynka / "uzycie.json", {"t": teraz, "dane": {"reports": [
        {"provider": "openai-codex", "limits": [
            {"scope": {"windowId": "5h"}, "window": {"resetsAt": reset * 1000}, "amount": {"usedFraction": 1}},
            {"scope": {"windowId": "7d"}, "window": {"resetsAt": (reset + 86400) * 1000},
             "amount": {"usedFraction": 0.21}}]}]}})
    om.zapisz_stan(w, wznow_o=teraz - 1)
    s.wznow_po_ostrzezeniu()
    assert om.czytaj_stan(w)["wznow_o"] == reset + so.LIMIT_ZAPAS_S and not om.czekajace(w)
    om.wyslij(w, "wróć do pomiaru", "k1")
    t = so.Tura(s, so.wczytaj(w), (w.czat, w.watek))
    t.blad_modelu = "usage limit"
    assert not t.zamknij() and t.limit_do == reset
    s.na_limicie(t, t.partia, 1)
    # Restart skrzynki z modelem domyślnym, bez procesu RPC.
    s = so.Sesja(w)
    assert s.czekaj_na_limit() == reset + so.LIMIT_ZAPAS_S
    assert om.czytaj_stan(w)["wznow_o"] is None
    # Termin zastępczy minął, ale raport pokazuje jeszcze wyczerpane okno.
    lim = om.czytaj_stan(w)["limit"]
    om.zapisz_stan(w, limit={**lim, "do": teraz - 120})
    assert s.czekaj_na_limit() == reset + so.LIMIT_ZAPAS_S
    assert not list(w.nowe.glob("limit-*.json"))
    with monkeypatch.context() as m:
        for i in range(6):
            m.setattr(so.time, "time", lambda i=i: reset + 120 + 1900 * i)
            om.zapisz_stan(w, limit={**lim, "do": so.time.time() - 120})
            assert s.czekaj_na_limit() is None
    assert len(list(w.nowe.glob("limit-*.json"))) == 1
    so.skrzynka(w)
    (proba,) = tury(at)
    assert proba["message"].count("Próba wznowienia po limicie") == 1
    assert "#k1 · wiadomość 1/1" in proba["message"]
    assert om.przebieg(w, "k1")["stan"] == "gotowe"


def test_limit_stare_pobudki_nie_wypychaja_wiadomosci_z_tury(w, at):
    for i in range(6):
        om.zapisz_atomowo(w.nowe / f"limit-{i}.json", {"zrodlo": "limit", "tekst": f"pobudka {i}"})
    om.wyslij(w, "moje pytanie", "k2")
    so.skrzynka(w)
    (proba,) = tury(at)
    assert proba["message"].count("pobudka") == 1
    assert "#k2 · wiadomość 1/1" in proba["message"] and "moje pytanie" in proba["message"]


def test_limit_dotyczy_modelu_inny_model_wznawia_od_razu(w):
    """11.12 właściciel: Kernel dostał limit na Fable, przełączony na Opus dalej stał „limit do 01:00”, a czekającej
    wiadomości nie dało się zatrzymać. Limit trzyma model, na którym padł; inny model w panelu wznawia od razu, a Stop
    wycofuje wiadomość, która jeszcze czeka w skrzynce."""
    om.ustaw_model_skrzynki(w, "anthropic/claude-fable-5-2")
    om.zapisz_stan(w, limit={"do": time.time() + 3600, "od": time.time(), "tura": "t1",
                             "model": om.model_skrzynki(w)})
    s = so.Sesja(w)
    assert s.czekaj_na_limit() is not None                              # ten sam model: czeka do odnowienia
    om.ustaw_model_skrzynki(w, "anthropic/claude-opus-5-5")
    assert s.czekaj_na_limit() is None and om.czytaj_stan(w).get("limit") is None
    assert any(p.name.startswith("limit-") for p in w.nowe.iterdir())  # wiadomość wznowienia urwanej pracy
    om.wyslij(w, "czekam", "k9")
    assert om.wycofaj(w, "k9") and not (w.nowe / "panel-k9.json").exists()
    assert not om.wycofaj(w, "k9")


def test_wycofanie_po_wyslaniu_przed_zapisem_tury_nie_udaje_sukcesu(w, at, monkeypatch):
    om.wyslij(w, "w toku", "k1")
    wyslij = so.Rpc.wyslij
    wycofania = []

    def w_trakcie(self, typ, **pola):
        ident = wyslij(self, typ, **pola)
        if typ == "prompt":
            wycofania.append(om.wycofaj(w, "k1"))
        return ident

    monkeypatch.setattr(so.Rpc, "wyslij", w_trakcie)
    so.skrzynka(w)
    assert wycofania == [False]
    assert om.przebieg(w, "k1")["stan"] == "gotowe"


def test_stop_przed_startem_przetrwa_powtorna_dostawe_i_restart(w, at):
    (at / "tryb").write_text("ok")
    om.wyslij(w, "pierwotne polecenie", "k9")
    assert om.wycofaj(w, "k9")
    assert not om.wyslij(w, "pierwotne polecenie", "k9")["nowy"]
    so.skrzynka(w)
    assert not tury(at) and om.przebieg(w, "k9")["stan"] == "zatrzymane"
    om.wyslij(w, "pierwotne polecenie", "k9-p1")
    so.skrzynka(w)
    assert len(tury(at)) == 1 and "pierwotne polecenie" in tury(at)[0]["message"]
    assert om.przebieg(w, "k9")["stan"] == "zatrzymane"
    assert om.przebieg(w, "k9-p1")["stan"] == "gotowe"


def test_wycofaj_odmawia_w_trwajacej_turze_i_wyscig_wczytaj(w, monkeypatch):
    """Przegląd F: `wycofaj` nie kasuje pliku wiadomości, która już weszła do zwykłej tury (bez `wlaczony`,
    obecna w `stan.json -> tura.klucze`), nie rzuca TypeError przy złym JSON, a `wczytaj` przeżywa wyścig
    znikającego pliku bez zabijania skrzynki."""
    om.wyslij(w, "idzie", "k10")
    om.zapisz_stan(w, tura={"id": "20261211-130000-aaaaaa", "pid": os.getpid(), "start": time.time(),
                            "klucze": ["k10"], "sama": False})
    assert not om.wycofaj(w, "k10") and (w.nowe / "panel-k10.json").exists()
    om.zapisz_stan(w, tura=None)
    assert om.wycofaj(w, "k10") and not (w.nowe / "panel-k10.json").exists()

    # nie-słownikowy JSON w nowe/: False zamiast TypeError
    (w.nowe / "panel-k11.json").write_text("null", encoding="utf-8")
    assert not om.wycofaj(w, "k11")
    (w.nowe / "panel-k11.json").unlink(missing_ok=True)

    # wyścig: wycofaj usuwa plik między czekajace() a read_text() w wczytaj()
    om.wyslij(w, "znika", "k12")
    om.wyslij(w, "zostaje", "k13")
    p_znika = w.nowe / "panel-k12.json"
    p_zostaje = w.nowe / "panel-k13.json"
    oryg_czekajace = om.czekajace

    def wyscig_czekajace(wpis):
        lista = oryg_czekajace(wpis)
        p_znika.unlink(missing_ok=True)
        return lista

    monkeypatch.setattr(om, "czekajace", wyscig_czekajace)
    wczytane = so.wczytaj(w)
    assert [p for p, _ in wczytane] == [p_zostaje]
    assert not list(w.bledy.iterdir())


def test_limit_omp_arg_stary_limit_bez_modelu_i_budzik(w):
    """Przegląd F: limit porównuje realny model tury (`omp_arg` bez `model.json`), działa też dla limitu zapisanego
    starym kodem (bez pola `model`), a zmiana modelu na limicie budzi skrzynkę."""
    w.omp_arg = ["--model", "anthropic/claude-fable-5-2"]
    s = so.Sesja(w)
    # limit przy modelu z omp_arg (brak model.json): wybór tego samego modelu NIE wznawia
    om.zapisz_stan(w, limit={"do": time.time() + 3600, "od": time.time(), "tura": "t1",
                             "model": so.model_tury(w)})
    om.ustaw_model_skrzynki(w, "anthropic/claude-fable-5-2")
    assert s.czekaj_na_limit() is not None
    # inny model wznawia od razu i budzi skrzynkę
    om.ustaw_model_skrzynki(w, "anthropic/claude-opus-5-5")
    assert (w.nowe / om.BUDZIK).exists()
    assert s.czekaj_na_limit() is None and om.czytaj_stan(w).get("limit") is None

    # powrót na model z omp_arg (model.json usunięty) po limicie innego modelu też wznawia
    om.zapisz_stan(w, limit={"do": time.time() + 3600, "od": time.time(), "tura": "t2",
                             "model": "anthropic/claude-opus-5-5"})
    om.ustaw_model_skrzynki(w, None)
    assert s.czekaj_na_limit() is None and om.czytaj_stan(w).get("limit") is None

    # stary limit bez pola `model` (sprzed aktualizacji): bez zmiany czeka, po zmianie modelu wznawia
    teraz = time.time()
    om.zapisz_atomowo(w.skrzynka / om.PLIK_LICZNIKA, {"model": "anthropic/claude-fable-5-2", "czas": teraz - 10})
    om.zapisz_stan(w, limit={"do": teraz + 3600, "od": teraz - 5, "tura": "t3"})
    assert s.czekaj_na_limit() is not None
    om.ustaw_model_skrzynki(w, "anthropic/claude-opus-5-5")
    assert s.czekaj_na_limit() is None and om.czytaj_stan(w).get("limit") is None


def test_limit_blisko_tura_dostaje_polecenie_zabezpieczenia(w, at):
    """Przy 90% okna konta trwająca tura dostaje jedno polecenie: zapisz stan, zadania w tle bez Ciebie, bez nowych
    podagentów, krótki raport; dane zużycia z pamięci skrzynki (`omp usage`)."""
    reset = time.time() + 3600
    om.zapisz_atomowo(w.skrzynka / "uzycie.json", {"t": time.time(), "dane": {"reports": [{"provider": "anthropic", "limits": [
        {"scope": {"windowId": "5h", "shared": True}, "window": {"resetsAt": reset * 1000}, "amount": {"usedFraction": 0.93}},
        {"scope": {"windowId": "7d", "tier": "fable"}, "window": {"resetsAt": 0}, "amount": {"usedFraction": 0.99}}]}]}})
    (at / "tryb").write_text("czekaj")
    om.wyslij(w, "długa praca", "k1")
    so.skrzynka(w)
    (steer,) = komendy(at, "steer")
    assert steer["message"].startswith("(System: limit konta Claude zużyty w 93% (okno 5 h), odnowienie ")
    assert "zapisz w pliku stanu" in steer["message"] and "nie startuj nowych podagentów" in steer["message"]
    assert om.przebieg(w, "k1")["stan"] == "gotowe"
    # 29.11: po ostrzeżeniu sesja kończy turę; po odnowieniu okna skrzynka sama daje wiadomość wznowienia
    assert om.czytaj_stan(w)["wznow_o"] >= reset
    om.zapisz_stan(w, wznow_o=time.time() - 1)
    so.skrzynka(w)
    ost = tury(at)[-1]["message"]
    assert "Próba wznowienia po limicie" in ost and "[Limit · gpu ·" in ost
    assert "Wiadomości od właściciela" not in ost


def test_uzycie_sprzed_odnowienia_okna_nie_ostrzega(w):
    """29.11 17:16: ostrzeżenie „95%, odnowienie 17:10” z pamięci sprzed odnowienia; minione okno = brak danych."""
    om.zapisz_atomowo(w.skrzynka / "uzycie.json", {"t": time.time(), "proba": time.time(), "dane": {"reports": [
        {"provider": "anthropic", "limits": [{"scope": {}, "window": {"resetsAt": (time.time() - 60) * 1000},
                                              "amount": {"usedFraction": 0.95}}]}]}})
    assert so.uzycie_konta(w, "anthropic") is None


def test_koniec_limitu_i_uzycie_z_raportu():
    teraz = 1000.0
    assert so.koniec_limitu('429 {"type":"rate_limit_error"} retry-after-ms=8068000', teraz) == teraz + 8068
    assert so.koniec_limitu("rate_limit_error", teraz, reset=5000.0) == 5000.0
    assert so.koniec_limitu("model niedostępny", teraz) is None
    dane = {"reports": [{"provider": "anthropic", "limits": [
        {"scope": {"windowId": "5h"}, "window": {"resetsAt": 2_000_000}, "amount": {"usedFraction": 0.4}},
        {"scope": {"windowId": "7d"}, "window": {"resetsAt": 9_000_000}, "amount": {"usedFraction": 0.95}}]}]}
    assert so.uzycie_z_raportu(dane, "anthropic") == {"procent": 95.0, "reset": 9000.0, "dostawca": "anthropic",
                                                      "okno": "7d", "prog": so.LIMIT_OSTRZEZ_TYDZIEN}
    # 3.12 właściciel: „limit tygodniowy to nie 5 h, więc tam może być 90%”: tydzień 90% nie ostrzega, 5 h 90% tak
    tydzien = {"reports": [{"provider": "anthropic", "limits": [
        {"scope": {"windowId": "5h"}, "window": {"resetsAt": 2_000_000}, "amount": {"usedFraction": 0.06}},
        {"scope": {"windowId": "7d"}, "window": {"resetsAt": 9_000_000}, "amount": {"usedFraction": 0.90}}]}]}
    u = so.uzycie_z_raportu(tydzien, "anthropic")
    assert u["okno"] == "7d" and u["procent"] < u["prog"] * 100
    tydzien["reports"][0]["limits"][0]["amount"]["usedFraction"] = 0.91
    u = so.uzycie_z_raportu(tydzien, "anthropic")
    assert u["okno"] == "5h" and u["procent"] >= u["prog"] * 100
    assert so.uzycie_z_raportu(dane, "openai") is None


def test_tura_zna_model_mysleniem_i_limit_konta(w, at):
    """1.12 właściciel: „zmieniłem na Opus 5.5, więc limit tutaj jest inny; powinieneś to wiedzieć, czego używasz”.
    Prompt tury zaczyna się linią z modelem i myśleniem z panelu i oknami konta z pamięci `omp usage` (okno jednego
    modelu, np. Fable, tylko dla tego modelu); brak danych limitu = sama nazwa; zmiana modelu w panelu zmienia linię."""
    teraz = time.time()
    r5, r7 = teraz + 3600, teraz + 4 * 86400
    om.zapisz_atomowo(w.skrzynka / "uzycie.json", {"t": teraz, "proba": teraz, "dane": {"reports": [
        {"provider": "anthropic", "limits": [
            {"scope": {"windowId": "5h", "shared": True}, "window": {"id": "5h", "resetsAt": r5 * 1000},
             "amount": {"usedFraction": 0.58}},
            {"scope": {"windowId": "7d", "shared": True}, "window": {"id": "7d", "resetsAt": r7 * 1000},
             "amount": {"usedFraction": 0.72}},
            {"scope": {"windowId": "7d", "tier": "fable"}, "window": {"id": "7d", "resetsAt": r7 * 1000},
             "amount": {"usedFraction": 0.95}}]}]}})
    om.ustaw_model_skrzynki(w, "anthropic/claude-opus-5-5")
    om.ustaw_opcje_skrzynki(w, myslenie="high")
    om.wyslij(w, "x", "k1")
    so.skrzynka(w)
    okna = f"5 h 58% (odnowa {so._kiedy(r5, teraz)}), tydzień 72% (odnowa {so._kiedy(r7, teraz)})"
    assert so._kiedy(r7, teraz).count(".") == 1                      # inny dzień: z datą „6.12 01:00”
    assert tury(at)[-1]["message"].startswith(f"[Model tej tury: Opus 5.5, myślenie high; konto Claude: {okna}]\n"
                                              "Wiadomości od właściciela (panel).")
    om.ustaw_model_skrzynki(w, "anthropic/claude-fable-1")             # zmiana modelu w panelu między turami
    om.wyslij(w, "y", "k2")
    so.skrzynka(w)
    assert tury(at)[-1]["message"].startswith(
        f"[Model tej tury: Fable 1, myślenie high; konto Claude: {okna}, tydzień Fable 95% (odnowa "
        f"{so._kiedy(r7, teraz)})]\n")
    om.zapisz_atomowo(w.skrzynka / "uzycie.json", {"proba": teraz})   # brak danych (odświeżenie już próbowane)
    om.wyslij(w, "z", "k3")
    so.skrzynka(w)
    assert tury(at)[-1]["message"].startswith("[Model tej tury: Fable 1, myślenie high]\nWiadomości od")
    assert so.krotki_model("deepseek/deepseek-v4.1-flash") == "DS 4.1 Flash"


def test_oddaj_skonczona_sprawa_idzie_od_razu(w, at):
    """Tekst z [[oddaj]] trafia do panelu w trakcie tury, a przebieg ma całość."""
    (at / "tryb").write_text("oddaj")
    om.wyslij(w, "zrób dwie rzeczy", "k1")
    so.skrzynka(w)
    assert "jarvo oddaj <<'EOF'" in tury(at)[0]["message"]                   # instrukcja tury: wiadomość idzie poleceniem
    p = om.przebieg(w, "k1")
    assert p["stan"] == "gotowe" and p["odpowiedz"] == "Pierwsza sprawa gotowa.\n\nGotowe, zrobione."


def test_oddaj_poleceniem_dochodzi_gdy_tekst_trafia_do_rozumowania(w, at):
    """9.12: model zapisywał tekst sprzed narzędzia jako rozumowanie, więc 45 z 46 wiadomości Operatora do właściciela
    (także z [[oddaj]]) nie doszło. Wywołanie `jarvo oddaj` jest wiadomością samo w sobie: idzie do właściciela w
    trakcie tury, a przebieg ma całość (oddane + końcowa)."""
    (at / "tryb").write_text("oddaj_poleceniem")
    om.wyslij(w, "zrób dwie rzeczy", "k1")
    so.skrzynka(w)
    p = om.przebieg(w, "k1")
    assert p["stan"] == "gotowe" and p["odpowiedz"] == "Pierwsza sprawa gotowa.\n\nGotowe, zrobione."


def test_odbiorca_i_historia_dostaja_tylko_nowy_wynik_po_oddaniu(w, at):
    (at / "tryb").write_text("oddaj_poleceniem")
    om.wyslij(w, "dwie sprawy [powtorka]", "k1")
    so.skrzynka(w)
    assert om.przebieg(w, "k1")["odpowiedz"] == "Pierwsza sprawa gotowa.\n\nDrugi wynik: 123."


def test_blad_tury(w, at):
    (at / "tryb").write_text("blad")
    om.wyslij(w, "x", "k1")
    so.skrzynka(w)
    p = om.przebieg(w, "k1")
    assert p["stan"] == "blad" and "model niedostępny" in p["blad"]


def test_partia_po_szesc_w_jednym_procesie(w, at):
    for i in range(8):
        telegramowa(w, f"{i}.json", f"wiadomość {i}")
    so.skrzynka(w)
    t = tury(at)
    assert len(t) == 2 and len(procesy(at)) == 1
    assert "wiadomość 6/6" in t[0]["message"] and "wiadomość 2/2" in t[1]["message"]
    assert len(list(w.zrobione.glob("*.json"))) == 8


def test_trzymana_dzierzawa_bez_tury(w, at):
    (at / "held.json").write_text(json.dumps([w.sesja]))
    om.wyslij(w, "x", "k1")
    so.skrzynka(w)
    assert procesy(at) == [] and (w.nowe / "panel-k1.json").exists()
    stary = time.time() - 300
    os.utime(w.nowe / "panel-k1.json", (stary, stary))
    so.skrzynka(w)
    so.skrzynka(w)
    p = om.przebieg(w, "k1")
    assert p["stan"] == "kolejka" and p["terminal"]
    (at / "held.json").write_text("[]")
    so.skrzynka(w)
    assert len(tury(at)) == 1 and om.przebieg(w, "k1")["stan"] == "gotowe"


def test_terminal_trzyma_blokade(w, at):
    om.wyslij(w, "x", "k1")
    om.komenda(w, "compact", "", "c1")
    with w.blokada.open("a") as f:
        fcntl.flock(f, fcntl.LOCK_EX)
        assert so.skrzynka(w) == 0
        assert om.stan(w)["stan"] == "terminal"
    assert procesy(at) == [] and om.przebieg(w, "k1")["stan"] == "kolejka"
    assert om.wynik_komendy(w, "c1")["stan"] == "kolejka"


def test_terminal_w_tle_oddaje_sesje_wiadomosci_od_razu(w, at, monkeypatch):
    """28.11: terminal z `praca` został w tmux bez ekranu: wiadomość z panelu nie czeka, skrzynka zamyka go i robi turę."""
    om.wyslij(w, "x", "k1")
    blok = w.blokada.open("a")
    fcntl.flock(blok, fcntl.LOCK_EX)
    om.zapisz_stan(w, terminal={"pid": os.getpid(), "omp": 0, "od": time.time()})
    monkeypatch.setattr(om, "terminal_w_tle", lambda pid: pid == os.getpid())
    monkeypatch.setattr(om, "ostatni_ruch_s", lambda _w: om.W_TLE_S + 1)

    def zamknij(w_, dlaczego):                        # jak SIGTERM dla omp terminalu: blokada wolna, stan bez terminalu
        assert "terminal w tle" in dlaczego
        blok.close()
        om.zapisz_stan(w_, terminal=None)
        return True

    monkeypatch.setattr(so, "zamknij_bezczynna", zamknij)
    so.skrzynka(w)
    assert blok.closed and len(tury(at)) == 1 and om.przebieg(w, "k1")["stan"] == "gotowe"


def test_proba_panelu_nie_zatrzymuje_skrzynki(w, at):
    """InstaBox 20.11: stan() panelu (próbny flock) trafił w chwilę startu skrzynki, ta uznała sesję za zajętą
    i skończyła się bez tury. Krótko trzymana blokada (tu 0,2 s, jak powolna próba) nie może tego zrobić."""
    om.wyslij(w, "x", "k1")
    with w.blokada.open("a") as f:
        fcntl.flock(f, fcntl.LOCK_EX)
        watek = w_tle(w)
        time.sleep(0.2)
        fcntl.flock(f, fcntl.LOCK_UN)
    watek.join(15)
    assert om.przebieg(w, "k1")["stan"] == "gotowe" and len(tury(at)) == 1


def test_stop_z_panelu(w, at):
    """Stop właściciela to nie błąd skrzynki: wiadomość w zrobione/ ze znakiem `zatrzymana` (panel: `zatrzymane`,
    poza „Czeka na Ciebie”), bez `ostatni_blad`."""
    (at / "tryb").write_text("spi")
    om.wyslij(w, "długie", "k1")
    watek = w_tle(w)
    czekaj(lambda: om.stan(w)["stan"] == "pracuje" and (at / "spi").exists(), opis="tura śpi")
    assert om.przebieg(w, "k1")["stan"] == "pracuje"
    assert not om.zatrzymaj(w, "poprzednia")
    assert om.przebieg(w, "k1")["stan"] == "pracuje"
    assert om.zatrzymaj(w, "k1") is True
    watek.join(20)
    assert not watek.is_alive()
    p = om.przebieg(w, "k1")
    assert p["stan"] == "zatrzymane" and not list(w.bledy.iterdir())
    assert komendy(at, "abort_and_restore_queue")                  # abort przez RPC, proces nie był zabijany
    zdarzenia, _ = om.ogon(w, p["tura"])
    assert zdarzenia[-1]["typ"] == "koniec" and zdarzenia[-1]["ok"] is False and zdarzenia[-1]["zatrzymana"] is True
    assert "ostatni_blad" not in om.czytaj_stan(w)
    assert "zatrzymana przez właściciela" in (w.skrzynka / "sesja.log").read_text(encoding="utf-8")


@pytest.mark.parametrize("tryb", ["ostrzezenie", "przed_aktualizacja", "limit", "inna_tura"])
def test_stop_przed_odnowa_konta_po_restarcie(w, at, tryb):
    w.katalogi()
    minelo = time.time() - so.LIMIT_ZAPAS_S - 10
    if tryb == "limit":
        om.zapisz_stan(w, limit={"do": minelo, "tura": "t1"})
    else:
        om.zapisz_stan(w, wznow_o=minelo, wznow_tura={"ostrzezenie": "t1", "inna_tura": "t2"}.get(tryb))
    om.zapisz_atomowo(w.skrzynka / om.PLIK_ZATRZYMAJ, {"id": "t1", "klucze": ["k1"], "pliki": []})
    (at / "tryb").write_text("ok")
    so.skrzynka(w)
    assert not (w.skrzynka / om.PLIK_ZATRZYMAJ).exists()
    if tryb == "inna_tura":
        assert len(tury(at)) == 1 and "Próba wznowienia" in tury(at)[0]["message"]
    else:
        assert not tury(at) and not om.czekajace(w)
        assert not om.czytaj_stan(w).get("wznow_o") and not om.czytaj_stan(w).get("limit")


def test_stop_zawieszonego_procesu_bez_ponowienia(w, at):
    (at / "tryb").write_text("spi")
    om.wyslij(w, "długie", "k1")
    watek = w_tle(w)
    czekaj(lambda: (at / "spi").exists() and om.stan(w)["stan"] == "pracuje", opis="proces gotowy")
    pid = int((at / "spi").read_text())
    assert pid == om.czytaj_stan(w)["rpc"]["pid"]
    os.kill(pid, signal.SIGSTOP)
    try:
        start = time.monotonic()
        assert om.zatrzymaj(w, "k1")
        czekaj(lambda: not om.zyje(pid), czas=10, opis="zawieszony proces zakończony")
        assert time.monotonic() - start <= 10
        watek.join(5)
        assert not watek.is_alive()
        assert om.przebieg(w, "k1")["stan"] == "zatrzymane"
        assert not list(w.nowe.glob("*.json")) and len(tury(at)) == 1
    finally:
        if watek.is_alive() and om.zyje(pid):
            os.kill(pid, signal.SIGCONT)


def _przerwij_z_zewnatrz(w, at):
    """Tura śpi w atrapie omp, a test (obcy proces, nie skrzynka) wysyła jej SIGTERM, jak 1.12 bieg testów Kernelowi."""
    watek = w_tle(w)
    czekaj(lambda: om.stan(w)["stan"] == "pracuje" and (at / "spi").exists(), opis="tura śpi")
    pid = om.czytaj_stan(w)["rpc"]["pid"]
    os.kill(pid, signal.SIGTERM)
    watek.join(20)
    assert not watek.is_alive()
    return pid


def test_przerwanie_z_zewnatrz_ponawia_ture_raz(w, at):
    """1.12: omp Kernela dostał w turze SIGTERM spoza skrzynki, wiadomość właściciela poszła do bledy/ bez odpowiedzi,
    a w logu nie było, kto to zrobił. Teraz log nazywa to „sygnał z zewnątrz”, a wiadomość wraca do kolejki raz
    i rusza znowu z prośbą, żeby model sprawdził, co już zrobił."""
    (at / "tryb").write_text("spi")
    om.wyslij(w, "długie", "k1")
    pid = _przerwij_z_zewnatrz(w, at)
    log = (w.skrzynka / "sesja.log").read_text(encoding="utf-8")
    assert f"proces omp rpc {pid} skończył się, kod -15: sygnał z zewnątrz (SIGTERM)" in log
    assert "wiadomości wracają do kolejki" in log and "panel-k1.json" in log
    assert om.przebieg(w, "k1")["stan"] == "gotowe" and not list(w.bledy.iterdir())
    pierwsza, druga = tury(at)
    assert so.PONOWIENIE not in pierwsza["message"] and so.PONOWIENIE in druga["message"]
    assert json.loads((w.zrobione / "panel-k1.json").read_text())["przerwania"] == 1
    assert any(z.get("ponowi") and "sygnał z zewnątrz" in z["blad"]
               for plik in w.tura.glob("*.jsonl") for z in om.ogon(w, plik.stem)[0])
    zdarzenia, _ = om.ogon(w, json.loads((w.zrobione / "panel-k1.json").read_text())["tura"])
    assert zdarzenia[-1]["ok"] is True


def test_drugie_przerwanie_idzie_do_bledow(w, at):
    """Ponowienie jest jedno: wiadomość przerwana drugi raz idzie do bledy/ (panel: błąd z powodem)."""
    (at / "tryb").write_text("spi")
    om.wyslij(w, "długie", "k1")
    p = w.nowe / "panel-k1.json"
    om.zapisz_atomowo(p, {**json.loads(p.read_text()), "przerwania": 1})
    _przerwij_z_zewnatrz(w, at)
    b = om.przebieg(w, "k1")
    assert b["stan"] == "blad" and "sygnał z zewnątrz (SIGTERM)" in b["blad"] and len(tury(at)) == 1


@pytest.mark.skipif(not os.path.isdir("/proc"), reason="straż procesów omp czyta /proc: tylko Linux")
def test_straz_nie_rusza_omp_innej_sesji_o_tym_samym_id(w, at, tmp_path):
    """1.12 (przyczyna): terminal w teście zamykał każdy omp z id pasującym do atrapy „01a13b13-14db”, także żywy omp
    Kernela (`--session-dir ~/kernel/sesje`, id 01a13b13-14db-71be-…) i bez śladu w jego logu. Straż zamyka tylko
    omp z katalogiem sesji wpisu i przed sygnałem zapisuje w sesja.log, kto i dlaczego go wysyła."""
    pelne = w.sesja + "-71be-beb0-1fa2146a74f8"
    spi = "import time; time.sleep(60)"
    obcy = subprocess.Popen(["omp", "-c", spi, "--session-dir", str(tmp_path / "kernel" / "sesje"), "--resume", pelne],
                            executable=sys.executable)
    swoj = subprocess.Popen(["omp", "-c", spi, "--session-dir", str(w.sesje), "--resume", pelne],
                            executable=sys.executable)
    try:
        czekaj(lambda: {obcy.pid, swoj.pid} <= {p["pid"] for p in so.straz_omp.procesy()}, opis="atrapy omp")
        assert so.terminal(w, [], po_wyjsciu=lambda *a: None) == 0
        assert swoj.wait(10) == -signal.SIGTERM and obcy.poll() is None
    finally:
        obcy.kill()
        swoj.kill()
        obcy.wait()
        swoj.wait()
    log = (w.skrzynka / "sesja.log").read_text(encoding="utf-8")
    assert f"sygnał SIGTERM dla omp {swoj.pid} od sesje_omp.straz (pid {os.getpid()}: " in log
    assert f"omp {obcy.pid}" not in log


def test_dopisek_w_trakcie_tury(w, at):
    (at / "tryb").write_text("czekaj")
    om.wyslij(w, "zrób raport", "k1")
    watek = w_tle(w)
    czekaj(lambda: (at / "czeka").exists() and om.stan(w)["stan"] == "pracuje", opis="tura czeka na steer")
    om.wyslij(w, "zwykła, po turze", "k3")                          # bez steer: czeka na własną turę
    r = om.dopisz(w, "i dodaj wykres", "k2")
    assert r["nowy"] and r["tryb"] == "steer"
    czekaj(lambda: om.przebieg(w, "k2")["stan"] == "wlaczony", opis="dopisek w turze")
    tura = om.przebieg(w, "k2")["tura"]                             # dopisek niesie turę, do której doszedł
    watek.join(20)
    (steer,) = komendy(at, "steer")
    assert steer["message"].startswith(so.WSTEP_DOPISKU) and "#k2 · wiadomość 1/1]\ni dodaj wykres" in steer["message"]
    assert "wcześniejszym zleceniem: „zrób raport”" in steer["message"]
    assert "zwykła, po turze" not in steer["message"]
    # ta sama tura co wiadomość k1; czytana po końcu pracy, bo między końcem tury a przeniesieniem wiadomości do
    # zrobione/ jej stan przez chwilę nie niesie tury (pod obciążeniem test trafiał w tę chwilę)
    k1 = om.przebieg(w, "k1")
    assert k1["stan"] == "gotowe" and k1["tura"] == tura
    p2 = om.przebieg(w, "k2")
    assert p2 == {**p2, "stan": "wlaczony", "tura": tura} and p2["odpowiedz"] == "Gotowe, zrobione. Dopiski: 1."
    assert len(tury(at)) == 2 and "zwykła, po turze" in tury(at)[1]["message"]
    assert om.przebieg(w, "k3")["stan"] == "gotowe" and om.przebieg(w, "k3")["tura"] != tura
    assert om.dopisz(w, "po wszystkim", "k4")["tryb"] == "kolejka"


def test_angielski_dopisek_przypomina_tylko_zadanie_wlasciciela(w):
    om.wyslij(w, "Please write the report", "k1")
    partia = so.wczytaj(w)
    t = so.Tura(type("S", (), {"w": w, "rpc": None})(), partia, so.cel(w, partia[0][1]))
    om.dopisz(w, "Add a chart", "k2")
    t._zbierz_dopiski()
    _, tekst, _ = t.przygotowane.get(timeout=3)
    wstep, tresc = tekst.split("[Panel · ", 1)
    assert "in English" in wstep and "jarvo oddaj" in wstep and "właściciela" not in wstep
    assert "earlier task: “Please write the report”" in wstep
    assert "Please write" not in tresc and tresc.endswith("Add a chart")


@pytest.mark.parametrize("cel,zmiana", [("Zrób raport sprzedaży", "Dodaj wykres"),
                                        ("Please write the sales report", "Add a chart")])
def test_zalacznik_i_automat_nie_zaslaniaja_celu_dopisku(w, cel, zmiana):
    om.wyslij(w, cel, "k1")
    partia = so.wczytaj(w)
    _, wpis = partia[0]
    partia.extend([(w.nowe / "foto.json", {**wpis, "tekst": " \n ", "media": ["foto.jpg"]}),
                   (w.nowe / "auto.json", {**wpis, "tekst": "Alert", "zrodlo": "zwiad"})])
    t = so.Tura(type("S", (), {"w": w, "rpc": None})(), partia, so.cel(w, wpis))
    om.dopisz(w, zmiana, "k2")
    t._zbierz_dopiski()
    _, tekst, _ = t.przygotowane.get(timeout=3)
    wstep, tresc = tekst.split("[Panel · ", 1)
    assert cel in wstep and "Alert" not in wstep
    assert cel not in tresc and tresc.endswith(zmiana)


def test_tura_bez_wiadomosci_przyjmuje_dopisek(w):
    """26.11: Kernel był 1,5 h w turze, którą omp zaczął sam (wynik zadania w tle), a wiadomość właściciela z panelu
    czekała w kolejce. Taka tura bierze dopisek i miejsce odpowiedzi z niego; zwykła wiadomość nadal czeka."""
    s = type("S", (), {"w": w, "rpc": None})()
    t = so.Tura(s, [], None)
    om.wyslij(w, "zwykła", "k1")
    om.dopisz(w, "dawaj, działaj", "k2")
    t._zbierz_dopiski()
    assert list(t.dopiski) == [f"{om._plik_klucza('k2')}"] and t.gdzie == so.cel(w, {})


def test_tura_bez_wiadomosci_wysyla_dopisek_jako_steer(w):
    """28.11: Kernel od 20:45 w turze, którą omp zaczął sam (zadania w tle), a 14 wiadomości panelu leżało w `nowe/`:
    gotowy wynik takiej tury blokował zbieranie dopisków w `pilnuj`. Dopisek ma pójść jako steer od razu."""
    wyslane = []
    rpc = type("R", (), {"wyslij": lambda self, typ, **pola: wyslane.append((typ, pola)) or "id"})()
    s = type("S", (), {"w": w, "rpc": rpc})()
    t = so.Tura(s, [], None)
    om.dopisz(w, "dawaj, działaj", "k2")
    with t.blokady_dopiskow:
        t.pilnuj()
        assert [typ for typ, _ in wyslane] == ["steer"] and "dawaj, działaj" in wyslane[0][1]["message"]
        assert not om.wycofaj(w, "k2")


def test_niedostarczony_dopisek_wraca_jako_tura(w, at):
    (at / "tryb").write_text("nie_dostarczaj")
    om.wyslij(w, "pierwsza", "k1")
    watek = w_tle(w)
    czekaj(lambda: (at / "czeka").exists(), opis="tura czeka")
    om.dopisz(w, "spóźniony", "k2")
    watek.join(20)
    (usun,) = komendy(at, "remove_queued_message")
    assert usun["queue"] == "steering" and "spóźniony" in usun["message"]
    p1, p2 = om.przebieg(w, "k1"), om.przebieg(w, "k2")
    assert p1["stan"] == p2["stan"] == "gotowe" and p1["tura"] != p2["tura"]
    assert "spóźniony" in tury(at)[1]["message"]


def test_compact_i_licznik(w, at):
    assert om.komendy_omp(w) == [{"nazwa": "compact", "opis": om.KOMENDY["compact"][0], "aliasy": ["compress"]}]
    assert om.licznik(w) == om.LICZNIK_PUSTY
    om.wyslij(w, "x", "k1")
    so.skrzynka(w)
    lic = om.licznik(w)
    assert (lic["model"], lic["kontekst"], lic["okno"], lic["procent"]) == ("atrapa/model-x", 5000, 200000, 2.5)
    assert (lic["wejscie"], lic["wyjscie"], lic["cache_odczyt"], lic["cache_zapis"]) == (100, 10, 900, 50)
    r = om.komenda(w, "/compress", "skup się na GPU", "c1")
    assert r["nowy"] and om.komenda(w, "compact", "", "c1")["nowy"] is False
    assert (w.nowe / om.BUDZIK).exists() and om.czekajace(w) == []    # budzik nie jest wiadomością
    assert om.wynik_komendy(w, "c1")["stan"] == "kolejka"
    so.skrzynka(w)
    (c,) = komendy(at, "compact")
    assert c["customInstructions"] == "skup się na GPU"
    wk = om.wynik_komendy(w, "c1")
    assert wk["stan"] == "gotowe" and wk["wynik"] == "Kontekst skompresowany: było 5 000 tokenów, jest 1 200 (0,6% okna)."
    assert wk["kompresja"] == {"przed": 5000, "po": 1200, "procent": 0.6}
    assert om.licznik(w)["kontekst"] == 1200
    (at / "compact_blad").write_text("")
    om.komenda(w, "compact", "", "c2")
    so.skrzynka(w)
    wk = om.wynik_komendy(w, "c2")
    assert wk["stan"] == "blad" and "Nothing to compact" in wk["blad"]
    # 20.12 Kernel: odpowiedź compact ponad 1 MiB wracała jako błąd transportu, choć kontekst był skompresowany
    (at / "compact_blad").unlink()
    (at / "compact_duzy").write_text("")
    om.komenda(w, "compact", "", "c4")
    so.skrzynka(w)
    wk = om.wynik_komendy(w, "c4")
    assert wk["stan"] == "gotowe" and wk["kompresja"]["przed"] == 5000, wk
    with pytest.raises(ValueError):
        om.komenda(w, "reboot", "", "c3")
    assert om.wynik_komendy(w, "nie-ma")["stan"] == "brak"


def test_licznik_z_pliku_sesji(w, at):
    om.wyslij(w, "x", "k1")
    so.skrzynka(w)
    (w.skrzynka / om.PLIK_LICZNIKA).unlink()
    lic = om.licznik(w)
    assert (lic["model"], lic["kontekst"], lic["okno"], lic["procent"]) == ("atrapa/model-x", 1050, 0, 0.0)
    om.zapisz_atomowo(w.skrzynka / om.PLIK_LICZNIKA, {**om.LICZNIK_PUSTY, "model": "atrapa/model-x", "okno": 200000})
    stary = time.time() - 600
    os.utime(w.skrzynka / om.PLIK_LICZNIKA, (stary, stary))           # terminal pracował po skrzynce
    lic = om.licznik(w)
    assert (lic["kontekst"], lic["okno"], lic["procent"], round(lic["koszt"], 2)) == (1050, 200000, 0.5, 0.01)
    (w.skrzynka / om.PLIK_LICZNIKA).write_text("zepsuty")
    assert om.licznik(w)["kontekst"] == 1050


def test_licznik_po_compact_i_zmianach_z_terminala(w, at):
    """23.11 właściciel: „zrobiłem compact, a w interfejsie się nie zupdatowało”. Kompresja, poziom myślenia i tryb
    szybki zmienione w terminalu (wpisy `compaction`, `thinking_level_change`, `service_tier_change` w pliku sesji)
    licznik pokazuje od razu, bez nowej odpowiedzi modelu; nowszy wybór panelu (model.json) wygrywa z tym z pliku."""
    om.wyslij(w, "x", "k1")
    so.skrzynka(w)
    (w.skrzynka / om.PLIK_LICZNIKA).unlink()
    teraz = datetime.datetime.now(datetime.timezone.utc)
    iso = lambda s: (teraz + datetime.timedelta(seconds=s)).isoformat().replace("+00:00", "Z")  # noqa: E731
    wpisy = [{"type": "compaction", "id": "c1", "parentId": None, "timestamp": iso(-60), "summary": "…",
              "shortSummary": "Remote compaction", "tokensBefore": 611035, "tokensAfter": 43506},
             {"type": "thinking_level_change", "id": "t1", "parentId": "c1", "timestamp": iso(-50), "thinkingLevel": "xhigh"},
             {"type": "service_tier_change", "id": "s1", "parentId": "t1", "timestamp": iso(-40), "serviceTier": "priority"}]
    with om.plik_sesji(w).open("a", encoding="utf-8") as f:
        f.write("".join(json.dumps(e, separators=(",", ":")) + "\n" for e in wpisy))
    lic = om.licznik(w)
    assert (lic["kontekst"], lic["myslenie"], lic["fast"]) == (43506, "xhigh", True)
    assert lic["kompresja"]["przed"] == 611035 and lic["kompresja"]["po"] == 43506
    om.ustaw_opcje_skrzynki(w, myslenie="low", fast=False)              # wybór panelu po zmianach w terminalu
    assert (om.licznik(w)["myslenie"], om.licznik(w)["fast"]) == ("low", False)
    stary = teraz.timestamp() - 3600
    os.utime(w.skrzynka / om.PLIK_MODELU, (stary, stary))               # wybór sprzed zmian w terminalu
    assert (om.licznik(w)["myslenie"], om.licznik(w)["fast"]) == ("xhigh", True)


def test_licznik_z_biezacej_galezi(w, at):
    """28.11: sesja wróciła do starszego wpisu, niżej w pliku została kompresja porzuconej gałęzi (50 tys.): panel
    pokazywał 5%, a omp 58% z odpowiedzi na bieżącej gałęzi."""
    om.wyslij(w, "x", "k1")
    so.skrzynka(w)
    (w.skrzynka / om.PLIK_LICZNIKA).unlink()
    teraz = datetime.datetime.now(datetime.timezone.utc)
    iso = lambda s: (teraz + datetime.timedelta(seconds=s)).isoformat().replace("+00:00", "Z")  # noqa: E731
    wpisy = [{"type": "message", "id": "a1", "parentId": None, "timestamp": iso(-60),
              "message": {"role": "assistant", "usage": {"input": 10, "cacheRead": 578820, "cacheWrite": 0}}},
             {"type": "compaction", "id": "c9", "parentId": "x9", "timestamp": iso(-30), "summary": "…",
              "tokensBefore": 754006, "tokensAfter": 50206},
             {"type": "custom", "customType": "session_exit", "data": {}, "id": "e1", "parentId": "a1", "timestamp": iso(-10)}]
    with om.plik_sesji(w).open("a", encoding="utf-8") as f:
        f.write("".join(json.dumps(e, separators=(",", ":")) + "\n" for e in wpisy))
    lic = om.licznik(w)
    assert lic["kontekst"] == 578830 and lic["kompresja"] is None


def test_odpowiedz_tury_to_wszystkie_teksty_po_ostatnim_narzedziu(w):
    """23.11: Kernel napisał podsumowanie 13 linków, w tej chwili doszedł dopisek, dopisał zdanie o nim i właściciel
    dostał tylko to zdanie. Odpowiedź tury = wszystkie teksty po ostatnim wywołaniu narzędzia; komentarz przy
    wywołaniu narzędzia („Meanwhile…”) nie jest odpowiedzią."""
    t = so.Tura(so.Sesja(w), [], (w.czat, w.watek))
    asystent = lambda tekst, narzedzie=False: {"type": "message_end", "message": {"role": "assistant", "content":  # noqa: E731
        [{"type": "text", "text": tekst}] + ([{"type": "toolCall", "id": "c", "name": "bash"}] if narzedzie else [])}}
    for e in (asystent("Meanwhile wiersz w rejestrze.", True),
              {"type": "message_end", "message": {"role": "toolResult", "content": [{"type": "text", "text": "ok"}]}},
              asystent("Podsumowanie: 1. Strata… 13. Multi-Branch."),
              {"type": "message_end", "message": {"role": "user", "content": [{"type": "text", "text": "dopisek"}]}},
              asystent("Punkt 14 zapisany, commit 92be3f2.")):
        t.zdarzenie(e)
    assert t.odpowiedz == "Podsumowanie: 1. Strata… 13. Multi-Branch.\n\nPunkt 14 zapisany, commit 92be3f2."
    t.prompt_id = "p1"
    t.zdarzenie({"type": "prompt_result", "id": "p1", "sessionSettled": False})   # zadanie Gemini dalej w tle
    assert t.koniec                                     # odpowiedź idzie od razu, nie po zadaniu w tle


def test_polknieta_wiadomosc_wraca_do_kolejki(w, at):
    """Model w turze przeniósł czekające wiadomości `mv nowe/*.json zrobione/` (Kernel 21.11 i 23.11): skrzynka
    oddaje do `nowe/` tylko te bez odpowiedzi (bez `tura` i `odpowiedz`); obsłużone zostają w `zrobione/`."""
    w.katalogi()
    polknieta = {"tekst": "O JAK TAM HALO CZEKAM", "zrodlo": "telegram"}
    (w.zrobione / "20261121-060451-376.json").write_text(json.dumps(polknieta))
    (w.zrobione / "20261121-050000-370.json").write_text(json.dumps({"tekst": "stara", "tura": "t1", "odpowiedz": "ok"}))
    wrocily = so.odzyskaj_polkniete(w, {"20261121-060451-376.json", "20261121-050000-370.json", "nie-ma.json"})
    assert wrocily == ["20261121-060451-376.json"]
    assert json.loads((w.nowe / "20261121-060451-376.json").read_text()) == polknieta
    assert (w.zrobione / "20261121-050000-370.json").exists() and not (w.nowe / "20261121-050000-370.json").exists()


def test_opcje_panelu_w_procesie_rpc_i_liczniku(w, at):
    """`/effort` i `/fast` z panelu (model.json: `myslenie`, `fast`, obok modelu) skrzynka stosuje w procesie RPC
    (`set_thinking_level`, `set_fast_mode`) przed turą, bez restartu procesu; licznik pokazuje je, a podsumowanie
    pliku sesji czyta dopisane linie przyrostowo."""
    om.ustaw_model_skrzynki(w, "atrapa/model-x")
    assert om.ustaw_opcje_skrzynki(w, myslenie="high", fast=True) == {"myslenie": "high", "fast": True}
    assert json.loads((w.skrzynka / om.PLIK_MODELU).read_text()) == {"model": "atrapa/model-x", "myslenie": "high",
                                                                     "fast": True}
    with pytest.raises(ValueError):
        om.ustaw_opcje_skrzynki(w, myslenie="bardzo")
    om.wyslij(w, "x", "k1")
    so.skrzynka(w)
    poz = [(c["type"], c.get("level", c.get("enabled"))) for c in komendy(at)
           if c["type"] in ("set_thinking_level", "set_fast_mode")]
    assert poz == [("set_thinking_level", "high"), ("set_fast_mode", True)] and len(procesy(at)) == 1
    lic = om.licznik(w)
    assert (lic["myslenie"], lic["fast"]) == ("high", True)
    om.ustaw_opcje_skrzynki(w, myslenie="", fast=None)
    om.ustaw_model_skrzynki(w, None)
    assert not (w.skrzynka / om.PLIK_MODELU).exists()
    p1 = om.podsumowanie_sesji(w)
    om.wyslij(w, "y", "k2")
    so.skrzynka(w)
    p2 = om.podsumowanie_sesji(w)
    assert p2["odpowiedzi"] == p1["odpowiedzi"] + 1 and p2["model"] == "model-x"


def test_dopisek_do_tury_starej_skrzynki_idzie_do_kolejki(w, at):
    """Tura starej skrzynki (`omp -p`, bez procesu RPC w stan.json) nie przyjmuje steera: `dopisz` mówi `kolejka`."""
    om.zapisz_stan(w, tura={"id": "20261120-120000-abcdef", "pid": os.getpid(), "start": time.time(), "klucze": []},
                   rpc=None)
    assert om.dopisz(w, "i jeszcze to", "k9")["tryb"] == "kolejka"


def test_tura_ktora_omp_zaczal_sam_jest_w_stanie_jako_sama(w, at, monkeypatch):
    """30.11 właściciel: Operator „pracuje”, a rozmowa w panelu nie pokazuje kroków ani czasu. Turę, którą omp zaczął
    sam (wynik zadania w tle), stan.json znaczy `sama`, więc panel zakłada jej przebieg z opisem „pracuje sam”
    (przebiegi.Rejestr.tura_omp); tura z wiadomości ma `sama: false`, a `stan()` oddaje to pole panelowi."""
    tury_stanu = []
    prawdziwy = om.zapisz_stan

    def zapisz(wpis, **zmiany):
        if zmiany.get("tura"):
            tury_stanu.append(zmiany["tura"])
        return prawdziwy(wpis, **zmiany)

    monkeypatch.setattr(om, "zapisz_stan", zapisz)
    s = so.Sesja(w)
    s.prowadz(so.Tura(s, [], None))                    # tura po `agent_start` bez wiadomości (Sesja.obsluz)
    om.wyslij(w, "sprawdź GPU", "k1")
    assert so.skrzynka(w) == 0
    assert [(t["sama"], t["klucze"]) for t in tury_stanu] == [(True, []), (False, ["k1"])]
    prawdziwy(w, tura={**tury_stanu[0], "pid": os.getpid()})
    assert om.stan(w)["tura"]["sama"] is True


def test_bezczynny_proces_zamyka_sie(w, at, monkeypatch):
    monkeypatch.setattr(so, "_starczy_na_czuwanie", lambda: False)
    monkeypatch.setattr(so, "BEZCZYNNA_S", 1.5)
    om.wyslij(w, "a", "k1")
    watek = w_tle(w)
    czekaj(lambda: om.przebieg(w, "k1")["stan"] == "gotowe", opis="pierwsza tura")
    s = om.stan(w)
    assert s["stan"] == "wolny" and s["proces_od"] and watek.is_alive()   # sesja w procesie RPC, nie „terminal”
    om.wyslij(w, "b", "k2")
    czekaj(lambda: om.przebieg(w, "k2")["stan"] == "gotowe", opis="druga tura w tym samym procesie")
    watek.join(10)
    assert not watek.is_alive() and len(procesy(at)) == 1 and len(tury(at)) == 2
    assert om.czytaj_stan(w)["rpc"] is None and not om.blokada_zajeta(w) and om.stan(w)["proces_od"] is None


def test_bezczynny_proces_zostaje_gdy_podagent_pracuje(w, at, monkeypatch):
    """29.11: skrzynka zamknęła proces omp po 5 min bez tury i zabiła podagenta, który pracował dalej. Świeży
    transkrypt podagenta w katalogu sesji trzyma proces; stary (ponad PODAGENCI_RUCH_S) już nie."""
    monkeypatch.setattr(so, "_starczy_na_czuwanie", lambda: False)
    monkeypatch.setattr(so, "BEZCZYNNA_S", 1.0)
    monkeypatch.setattr(so, "PODAGENCI_SPRAWDZ_S", 0.5)
    om.wyslij(w, "a", "k1")
    watek = w_tle(w)
    czekaj(lambda: om.przebieg(w, "k1")["stan"] == "gotowe", opis="tura")
    podagent = om.plik_sesji(w).with_suffix("") / "Badanie.jsonl"
    podagent.parent.mkdir(exist_ok=True)
    podagent.write_text("{}\n")
    time.sleep(2.5)
    assert watek.is_alive() and "podagenci pracują: zostaje" in (w.skrzynka / "sesja.log").read_text()
    os.utime(podagent, (time.time() - so.PODAGENCI_RUCH_S - 1,) * 2)
    watek.join(10)
    assert not watek.is_alive()


def test_zamykaj_bezczynna_min_z_wpisu(tmp_path, at):
    wpis = om.wpis_z("gpu", surowy_wpis(tmp_path, zamykaj_bezczynna_min=30), tmp_path)
    assert so.Sesja(wpis).bezczynna_s == 1800


def test_przed_tura_i_nowy_system(tmp_path, at, monkeypatch):
    """Kernel: `kernel.py system` przed każdą turą składa system.md; zmieniony system = nowy proces omp (omp czyta
    `--append-system-prompt` przy starcie), niezmieniony = ten sam proces."""
    monkeypatch.setattr(so, "BEZCZYNNA_S", 60.0)
    zrodlo, system, licz = tmp_path / "zasady.md", tmp_path / "system.md", tmp_path / "hak.txt"
    zrodlo.write_text("v1")
    hak = ("import pathlib, sys; z, s, n = map(pathlib.Path, sys.argv[1:]); n.write_text((n.read_text() if n.exists()"
           " else '') + '.'); t = z.read_text(); (s.read_text() if s.exists() else None) != t and s.write_text(t)")
    wpis = om.wpis_z("gpu", surowy_wpis(tmp_path, omp_arg=["--append-system-prompt", str(system)],
                                        przed_tura=[sys.executable, "-c", hak, str(zrodlo), str(system), str(licz)]),
                     tmp_path)
    (tmp_path / "k" / "sesje").mkdir(parents=True)
    wpis.katalogi()
    om.wyslij(wpis, "k1", "k1")
    watek = w_tle(wpis)
    czekaj(lambda: om.przebieg(wpis, "k1")["stan"] == "gotowe", opis="k1")
    om.wyslij(wpis, "k2", "k2")
    czekaj(lambda: om.przebieg(wpis, "k2")["stan"] == "gotowe", opis="k2")
    assert system.read_text() == "v1" and licz.read_text() == ".." and len(procesy(at)) == 1
    time.sleep(0.05)
    zrodlo.write_text("v2 z nowym arsenałem")
    om.wyslij(wpis, "k3", "k3")
    czekaj(lambda: om.przebieg(wpis, "k3")["stan"] == "gotowe", opis="k3")
    assert system.read_text() == "v2 z nowym arsenałem" and licz.read_text() == "..." and len(procesy(at)) == 2
    (wpis.skrzynka / om.PLIK_ZWOLNIJ).write_text(str(os.getpid()))
    watek.join(10)
    assert not watek.is_alive()


def wpis_ze_startem(tmp_path, licz):
    hak = ("import pathlib, sys; n = pathlib.Path(sys.argv[1]); n.write_text((n.read_text() if n.exists() else '')"
           " + '.'); print('❌ Kopia: ostatni push 9 h temu')")
    wpis = om.wpis_z("op", surowy_wpis(tmp_path, na_start=[sys.executable, "-c", hak, str(licz)]), tmp_path)
    (tmp_path / "k" / "sesje").mkdir(parents=True)
    wpis.katalogi()
    return wpis


def test_blok_startowy_w_pierwszej_turze_i_po_kompresji(tmp_path, at, monkeypatch):
    """30.11: Operator po 26 kompresjach jednej sesji pracował na samym streszczeniu i nie wiedział o czerwonych
    kontrolach. `panel.na_start`: wyjście polecenia przed wiadomościami pierwszej tury i tury po kompresji, nie w każdej."""
    licz = tmp_path / "start.txt"
    wpis = wpis_ze_startem(tmp_path, licz)
    for i in (1, 2):
        om.wyslij(wpis, f"wiadomość {i}", f"k{i}")
        so.skrzynka(wpis)
    t1, t2 = (t["message"] for t in tury(at))
    assert "<stan-na-start>\n❌ Kopia: ostatni push 9 h temu\n</stan-na-start>" in t1
    assert t1.index("<stan-na-start>") < t1.index("wiadomość 1/1]")
    assert "<stan-na-start>" not in t2 and licz.read_text() == "."
    monkeypatch.setattr(om, "licznik", lambda _w: {"kompresja": {"przed": 700000, "po": 48000, "czas": time.time() + 5}})
    om.wyslij(wpis, "po kompresji", "k3")
    so.skrzynka(wpis)
    assert "<stan-na-start>" in tury(at)[2]["message"] and licz.read_text() == ".."


def test_blok_startowy_po_kompresji_w_trakcie_tury(tmp_path, at):
    """Kompresja w środku tury: model dostaje blok od razu jako steer, a następna tura nie dostaje go drugi raz."""
    licz = tmp_path / "start.txt"
    wpis = wpis_ze_startem(tmp_path, licz)
    so.na_start_zapisz(wpis)                                        # sesja dostała już blok na starcie
    (at / "tryb").write_text("kompresja")
    om.wyslij(wpis, "długa praca", "k1")
    so.skrzynka(wpis)
    (steer,) = komendy(at, "steer")
    assert steer["message"].startswith(so.PO_KOMPRESJI) and "<stan-na-start>\n❌ Kopia" in steer["message"]
    assert om.przebieg(wpis, "k1")["stan"] == "gotowe"
    om.wyslij(wpis, "następna", "k2")
    so.skrzynka(wpis)
    assert not any("<stan-na-start>" in t["message"] for t in tury(at)) and licz.read_text() == "."


def test_terminal_prosi_skrzynke_o_sesje(w, at, monkeypatch):
    monkeypatch.setattr(so, "BEZCZYNNA_S", 60.0)
    om.wyslij(w, "a", "k1")
    watek = w_tle(w)
    czekaj(lambda: om.przebieg(w, "k1")["stan"] == "gotowe", opis="tura")
    start = time.time()
    assert so.terminal(w, [], po_wyjsciu=lambda *a: None) == 0
    log = w.skrzynka / "sesja.log"                   # 2.12 flota-01: raz 60,4 s (skrzynka nie oddała sesji); dziennik do analizy
    assert time.time() - start < 20 and not watek.is_alive(), log.read_text(encoding="utf-8") if log.exists() else "brak sesja.log"
    assert not (w.skrzynka / om.PLIK_ZWOLNIJ).exists() and wywolania(at)[-1][:2] == ["--session-dir", str(w.sesje)]


def test_skrzynka_nie_kasuje_prosby_terminalu_w_trakcie_zapisu(w, at):
    """8.12 (CI macOS, flota-01 2.12): terminal otwierał plik `zwolnij` (O_TRUNC) i dopiero potem pisał pid; skrzynka,
    która przeczytała go w tej chwili pustego, kasowała go, pid szedł do skasowanego pliku, a terminal czekał na blokadę
    do bezczynności procesu omp (test wyżej: 60 s zamiast sekund)."""
    s = so.Sesja(w)
    with (w.skrzynka / om.PLIK_ZWOLNIJ).open("w", encoding="utf-8") as f:    # terminal między open a write
        assert s.zwolnij() is False
        f.write(str(os.getpid()))
    assert s.zwolnij() is True


def test_proces_padl(w, at):
    """22.12: omp Kernela skończył się sam (kod 1) i 5 wiadomości właściciela poszło do bledy/. Wiadomość rusza raz
    jeszcze z PONOWIENIEM, a dopiero drugi upadek to błąd z powodem."""
    (at / "tryb").write_text("padnij")
    om.wyslij(w, "x", "k0")
    so.skrzynka(w)
    assert om.przebieg(w, "k0")["stan"] == "gotowe" and not list(w.bledy.iterdir())
    pierwsza, druga = tury(at)
    assert so.PONOWIENIE not in pierwsza["message"] and so.PONOWIENIE in druga["message"]
    (at / "tryb").write_text("padnij")
    om.wyslij(w, "x", "k1")
    p = w.nowe / "panel-k1.json"
    om.zapisz_atomowo(p, {**json.loads(p.read_text()), "przerwania": 1})
    so.skrzynka(w)
    p = om.przebieg(w, "k1")
    assert p["stan"] == "blad" and "omp padł" in p["blad"] and "kod 3" in p["blad"]
    (at / "tryb").write_text("ok")
    om.wyslij(w, "y", "k2")
    so.skrzynka(w)
    assert om.przebieg(w, "k2")["stan"] == "gotowe" and len(procesy(at)) == 4


@pytest.mark.parametrize("po_zapisie_tury,stop", [(0.0, False), (1.0, False), (1.0, True)])
def test_restart_skrzynki_w_trakcie_tury(w, at, tmp_path, po_zapisie_tury, stop):
    """SIGTERM skrzynki w trakcie tury: plik tury kończy linia `koniec`, wiadomość zostaje w nowe/. Drugi wariant
    trzyma usługę 1 s tuż po zapisie tury w stan.json, czyli w chwili, w której panel już tę turę widzi (CI 30.11:
    bez linii `koniec`, bo zapis stanu stał przed obsługą przerwania)."""
    (at / "tryb").write_text("spi")
    om.wyslij(w, "długie", "k1")
    kod = ("import json, signal, sys, time; from pathlib import Path; sys.path.insert(0, sys.argv[3])\n"
           "from jarvo import sesje_omp as so\n"
           "zapisz = so.rdzen.zapisz_stan\n"
           "def zapisz_i_czekaj(w, **zmiany):\n"
           "    s = zapisz(w, **zmiany)\n"
           "    if isinstance(zmiany.get('tura'), dict):\n"
           "        time.sleep(float(sys.argv[4]))\n"
           "    return s\n"
           "so.rdzen.zapisz_stan = zapisz_i_czekaj\n"
           "w = so.rdzen.wpis_z('gpu', json.loads(sys.argv[1]), Path(sys.argv[2]))\n"
           "signal.signal(signal.SIGTERM, so.koniec_uslugi); so.skrzynka(w)")
    usluga = subprocess.Popen([sys.executable, "-c", kod, json.dumps(surowy_wpis(tmp_path)), str(tmp_path), str(REPO),
                               str(po_zapisie_tury)], cwd=REPO)
    try:
        czekaj(lambda: (at / "spi").exists() and om.stan(w)["stan"] == "pracuje"
               and isinstance(om.czytaj_stan(w).get("tura"), dict), opis="tura usługi")
        omp = om.czytaj_stan(w)["rpc"]["pid"]
        tura = om.czytaj_stan(w)["tura"]["id"]
        if stop:
            assert om.zatrzymaj(w, "k1")
        usluga.send_signal(signal.SIGTERM)
        assert usluga.wait(20) == 128 + signal.SIGTERM
    finally:
        usluga.kill()
    assert not om.zyje(omp) and (w.nowe / "panel-k1.json").exists()   # wiadomość czeka, omp zamknięty
    zdarzenia, _ = om.ogon(w, tura)
    assert zdarzenia[-1]["typ"] == "koniec" and zdarzenia[-1]["ok"] is False
    (at / "tryb").write_text("ok")
    if stop:
        om.wyslij(w, "nowe zadanie", "k2")
    so.skrzynka(w)
    assert om.przebieg(w, "k1")["stan"] == ("zatrzymane" if stop else "gotowe")
    if stop:
        assert om.przebieg(w, "k2")["stan"] == "gotowe"
        assert "długie" not in str(tury(at)[-1])


@pytest.mark.parametrize("przed", ["k1", "k2"])
def test_awaria_archiwum_nie_powtarza_odpowiedzi_ani_dopisku(w, at, monkeypatch, przed):
    from concurrent.futures import ThreadPoolExecutor

    przenies = so.przenies

    def przenies_do_awarii(p, m, cel, **dodatki):
        if cel == w.zrobione and m.get("klucz") == przed:
            raise OSError("przerwanie zapisu")
        przenies(p, m, cel, **dodatki)

    (at / "tryb").write_text("czekaj")
    om.wyslij(w, "podaj wynik", "k1")
    with monkeypatch.context() as zmiany, ThreadPoolExecutor(1) as pula:
        zmiany.setattr(so, "przenies", przenies_do_awarii)
        praca = pula.submit(so.skrzynka, w)
        czekaj(lambda: (at / "czeka").exists() and om.przebieg(w, "k1")["tura"], opis="model czeka na dopisek")
        tura = om.przebieg(w, "k1")["tura"]
        om.wyslij(w, "osobna sprawa", "k3")
        om.dopisz(w, "z porównaniem", "k2")
        with pytest.raises(OSError, match="przerwanie zapisu"):
            praca.result(timeout=20)

    (at / "tryb").write_text("ok")
    so.skrzynka(w)
    zlecenie, dopisek, osobna = (om.przebieg(w, klucz) for klucz in ("k1", "k2", "k3"))
    assert zlecenie["stan"] == "gotowe" and dopisek["stan"] == "wlaczony"
    assert zlecenie["tura"] == dopisek["tura"] == tura
    assert zlecenie["odpowiedz"] == dopisek["odpowiedz"] == "Gotowe, zrobione. Dopiski: 1."
    assert osobna["stan"] == "gotowe" and osobna["tura"] != tura
    _, druga = tury(at)
    assert "osobna sprawa" in druga["message"]
    assert "podaj wynik" not in druga["message"] and "z porównaniem" not in druga["message"]
    assert len(komendy(at, "steer")) == 1 and not om.czekajace(w)


def test_sierota_po_padnietej_skrzynce(w, at):
    sierota = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(60)", "omp", "--session-dir", str(w.sesje)])
    threading.Thread(target=sierota.wait, daemon=True).start()     # jak init: zombie znika od razu
    # pod obciążeniem exec jeszcze nie nastąpił i wiersz procesu to wiersz rodzica: skrzynka nie poznałaby omp
    czekaj(lambda: om.proces_tury(w, sierota.pid, ""), czas=10, opis="sierota widoczna jako omp sesji")
    try:
        (w.tura / "20261117-120000-abcdef.jsonl").write_text('{"typ": "delta", "tekst": "A"}\n')
        om.zapisz_stan(w, rpc={"pid": sierota.pid, "skrzynka": 999999, "od": 1},
                       tura={"id": "20261117-120000-abcdef", "pid": sierota.pid, "start": 1, "klucze": ["k1"]})
        om.wyslij(w, "x", "k1")
        so.skrzynka(w)
        assert sierota.wait(10) != 0
        assert f"sygnał SIGTERM dla omp {sierota.pid} od sesje_omp._sprzatnij_po_poprzedniej" in \
            (w.skrzynka / "sesja.log").read_text(encoding="utf-8")
    finally:
        sierota.kill()
    zdarzenia, _ = om.ogon(w, "20261117-120000-abcdef")
    assert zdarzenia[-1] == {"typ": "koniec", "ok": False, "kod": 1, "odpowiedz": ""}
    assert om.przebieg(w, "k1")["stan"] == "gotowe"


def test_terminal(w, at):
    po = []
    om.wyslij(w, "x", "k1")
    assert so.terminal(w, ["--model", "opus"], po_wyjsciu=lambda *a: po.append(a)) == 0
    argv = wywolania(at)[-1]
    assert argv[:4] == ["--session-dir", str(w.sesje), "--resume", w.sesja] and argv[-2:] == ["--model", "opus"]
    assert "-e" not in argv                        # bez panel.wiedza: bez wtyczki mózgu
    assert len(po) == 1 and om.czytaj_stan(w)["terminal"] is None and not om.blokada_zajeta(w)
    (at / "held.json").write_text(json.dumps([w.sesja]))
    om._dzierzawy.clear()
    n = len(wywolania(at))
    assert so.terminal(w, [], po_wyjsciu=lambda *a: None) == 1
    assert all(a[:2] == ["session", "lease"] for a in wywolania(at)[n:])


def test_terminal_z_mozgiem_sesji(tmp_path, at, monkeypatch):
    """Wpis z `panel.wiedza`: terminal ładuje wtyczkę omp mózgu (`-e jarvo/omp/mozg_sesji.ts` przed argumentami
    właściciela) i daje jej polecenie `jarvo sesja <klucz> wiedza` tym samym Pythonem i kodem (JARVO_SESJA_WIEDZA)."""
    wpis = om.wpis_z("gpu", surowy_wpis(tmp_path, wiedza={"katalog": str(tmp_path / "wiki")}), tmp_path)
    (tmp_path / "k" / "sesje").mkdir(parents=True)
    wpis.katalogi()
    srodowiska, prawdziwy = [], subprocess.Popen

    def popen(*a, **k):
        srodowiska.append(k.get("env") or {})
        return prawdziwy(*a, **k)
    monkeypatch.setattr(so.subprocess, "Popen", popen)
    assert so.terminal(wpis, ["--model", "opus"], po_wyjsciu=lambda *a: None, korzen=tmp_path / "root") == 0
    assert wywolania(at)[-1][-4:] == ["-e", str(so.ROZSZERZENIE), "--model", "opus"] and so.ROZSZERZENIE.is_file()
    (env,) = [e for e in srodowiska if "JARVO_SESJA_WIEDZA" in e]
    assert env["JARVO_SESJA_KLUCZ"] == "gpu" and json.loads(env["JARVO_SESJA_WIEDZA"]) == [
        sys.executable, "-I", "-X", "utf8", str(REPO / "jarvo" / "start.py"), "--korzen", str(tmp_path / "root"),
        "sesja", "gpu", "wiedza"]


def test_wiedza_z_terminalu(tmp_path, at, monkeypatch, capsys):
    """`wiedza przed-tura` i `po-turze` (wtyczka omp terminalu) robią to co tura skrzynki, z kanałem `terminal`:
    blok z notatką i linkiem, wiersz rejestru z kanałem (domyślne `linki_z` mają terminal), wpis dziennika z kanałem;
    `--dopisek` bez zapisu do rejestru; po turze wyciąg odpowiedzi w werdykcie; zły JSON = kod 2."""
    from jarvo import mozg_sesji
    monkeypatch.setattr(mozg_sesji, "stan_wektorow_instalacji", lambda: tmp_path / "brak-uslugi")
    wiki = tmp_path / "wiki"
    (wiki / "llm").mkdir(parents=True)
    (wiki / "llm" / "inkling-2-mini.md").write_text("---\ntyp: llm\n---\n# Inkling 2 Mini\n\n**Inkling na XTX: 33,9 t/s, "
                                                    "limit to kernele MoE.**\n", encoding="utf-8")
    (wiki / "ZRODLA.md").write_text("# Rejestr\n\n## Powiązane\n- [[index]]\n", encoding="utf-8")
    wpis = om.wpis_z("gpu", surowy_wpis(tmp_path, wiedza={"katalog": str(wiki), "zrodla": "ZRODLA.md"}), tmp_path)
    wpis.katalogi()

    def wiedza(*arg, wejscie=""):
        monkeypatch.setattr(sys, "stdin", io.StringIO(wejscie))
        kod = so.polecenie_wiedzy(wpis, list(arg))
        return kod, capsys.readouterr().out

    kod, out = wiedza("przed-tura", wejscie="https://x.com/unslothai/status/2123873656069877899 inkling MoE na xtx?")
    assert kod == 0 and out.startswith("<memory-context>") and "`llm/inkling-2-mini` · Inkling 2 Mini" in out
    assert "nowy, wiersz w `ZRODLA.md`" in out
    assert "https://x.com/unslothai/status/2123873656069877899 (terminal " in (wiki / "ZRODLA.md").read_text()
    dziennik = wpis.skrzynka / "wiedza" / "przypomnienia.jsonl"
    ostatni = json.loads(dziennik.read_text().splitlines()[-1])
    assert ostatni["kanal"] == "terminal" and "llm/inkling-2-mini" in ostatni["notatki"]
    kod, out = wiedza("przed-tura", "--dopisek", wejscie="a ten? https://example.com/dopisek")
    assert kod == 0 and "example.com/dopisek: nowy" in out
    assert "example.com/dopisek" not in (wiki / "ZRODLA.md").read_text()
    kod, out = wiedza("po-turze", wejscie=json.dumps({
        "wiadomosci": ["https://x.com/unslothai/status/2123873656069877899 inkling MoE na xtx?",
                       "a ten? https://example.com/dopisek"], "odpowiedz": "Gotowe, zrobione."}))
    assert kod == 0 and len(json.loads(out)["linki"]["czeka"]) == 2
    z = (wiki / "ZRODLA.md").read_text()
    assert "https://example.com/dopisek (terminal " in z and z.count("bez analizy w wiki; odpowiedź ") == 2
    assert wiedza("po-turze", wejscie="nie json")[0] == 2


def test_polecenie_w_parserze():
    a, reszta = cli._parser().parse_known_args(["sesja", "op", "terminal", "--model", "opus"])
    assert (a.klucz, a.akcja, reszta, a.funkcja) == ("op", "terminal", ["--model", "opus"], so.polecenie_sesja)
    assert "sesja" in cli.Z_RESZTA


def test_mozg_sesji_w_turze(tmp_path, at, monkeypatch):
    """Wpis z `panel.wiedza` i `panel.tozsamosc`: blok <memory-context> przed pierwszym nagłówkiem wiadomości (panel go
    nie pokazuje), link z Telegrama w rejestrze przed turą, po turze wyciąg odpowiedzi w werdykcie, system.md złożony
    przed procesem omp; dopisek w trakcie tury nie pisze do rejestru."""
    from jarvo import mozg_sesji
    monkeypatch.setattr(mozg_sesji, "stan_wektorow_instalacji", lambda: tmp_path / "brak-uslugi")
    wiki = tmp_path / "wiki"
    (wiki / "llm").mkdir(parents=True)
    (wiki / "llm" / "inkling-2-mini.md").write_text("---\ntyp: llm\n---\n# Inkling 2 Mini\n\n**Inkling na XTX: 33,9 t/s, "
                                                    "limit to kernele MoE.**\n", encoding="utf-8")
    (wiki / "ZRODLA.md").write_text("# Rejestr\n\n## Powiązane\n- [[index]]\n", encoding="utf-8")
    toz = tmp_path / "toz"
    toz.mkdir()
    (toz / "SOUL.md").write_text("# Kernel\n")
    (toz / "ZASADY.md").write_text("# Zasady\n<!-- Jarvo:MAPA -->\n")
    (toz / "MAPA.md").write_text("## Kim jestem\n<!-- Jarvo:RDZEN -->\n- sesja omp\n<!-- /Jarvo:RDZEN -->\n")
    system = tmp_path / "system.md"
    wpis = om.wpis_z("gpu", surowy_wpis(tmp_path, omp_arg=["--append-system-prompt", str(system)],
                                        wiedza={"katalog": str(wiki), "zrodla": "ZRODLA.md"},
                                        tozsamosc={"soul": str(toz / "SOUL.md"), "zasady": str(toz / "ZASADY.md"),
                                                   "mapa": str(toz / "MAPA.md"), "plik": str(system)}), tmp_path)
    (tmp_path / "k" / "sesje").mkdir(parents=True)
    wpis.katalogi()
    telegramowa(wpis, "1.json", "https://x.com/unslothai/status/2123873656069877899 inkling MoE na xtx?")
    so.skrzynka(wpis)
    (p,) = tury(at)
    m = p["message"]
    assert m.index("<memory-context>") < m.index("[Telegram · gpu") and "`llm/inkling-2-mini` · Inkling 2 Mini" in m
    assert "nowy, wiersz w `ZRODLA.md`" in m
    assert czytnik_omp_bloki(m) == ["https://x.com/unslothai/status/2123873656069877899 inkling MoE na xtx?"]
    assert system.read_text().startswith("# Kernel\n\n# Zasady\n### Kim jestem\n- sesja omp")
    z = (wiki / "ZRODLA.md").read_text()
    assert "## Linki od właściciela (wpisywane automatycznie)" in z and "bez analizy w wiki; odpowiedź " in z
    assert "Gotowe, zrobione." in z
    assert (wpis.skrzynka / "wiedza" / "przypomnienia.jsonl").exists()
    tekst, _ = so.dopisek(wpis, {"tekst": "https://example.com/nowy", "czas": "2026-11-22 12:00:00"})
    assert "example.com/nowy: nowy" in tekst and "example.com/nowy" not in (wiki / "ZRODLA.md").read_text()


def czytnik_omp_bloki(tekst):
    import importlib.util
    spec = importlib.util.spec_from_file_location("czytnik_omp_t", REPO / "hq" / "plugin" / "czytnik_omp.py")
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return [b["tekst"] for b in mod.bloki_obwiedni(tekst)]


def test_tura_pisze_na_zywo_sklejone_delty_mysl_i_wyjscie(w, monkeypatch):
    """28.11 właściciel: „nie pokazywało realtime, jak się pisze”. Myśl szła do pliku tury dopiero po `thinking_end`,
    wyjście narzędzia najwyżej raz na sekundę (z gubieniem ostatniego), a tekst linia na token. Teraz: delty tekstu
    i myśli sklejone do SCALANIE_S (linia na ok. 50 ms), myśl na żywo (`mysl_d` z `od` = startem myśli) i na końcu
    cała (`mysl`, ten sam `od`), wyjście co WYJSCIE_S bez powtórek, ostatnie czekające nie ginie; kolejność jak w turze."""
    import io
    zegar = {"t": 100.0}
    monkeypatch.setattr(so.time, "monotonic", lambda: zegar["t"])
    t = so.Tura(type("S", (), {"w": w, "rpc": None})(), [], None)
    t.f = io.StringIO()
    mu = lambda typ, **a: {"type": "message_update", "assistantMessageEvent": {"type": typ, **a}}  # noqa: E731

    def zd(e, dt=0.01):
        t.zdarzenie(e)
        zegar["t"] += dt
        t.w_terminie()

    for i in range(10):                                   # 10 delt myśli co 10 ms: dwie linie (sklejanie 50 ms)
        zd(mu("thinking_delta", delta=f"m{i} "))
    zd(mu("thinking_end"))
    for i in range(3):
        zd(mu("text_delta", delta=f"t{i} "))
    assert 0 < t.termin(1.0) <= so.SCALANIE_S
    zegar["t"] += so.SCALANIE_S
    t.w_terminie()                                        # tik bez zdarzeń wypycha czekający tekst
    zd({"type": "tool_execution_start", "toolCallId": "c1", "toolName": "bash", "args": {"command": "ls"}})
    for i in range(5):                                    # wyjście co 10 ms: pierwsze od razu, reszta czeka
        zd({"type": "tool_execution_update", "toolCallId": "c1", "toolName": "bash",
            "partialResult": {"content": [{"type": "text", "text": "x" * (i + 1)}]}})
    zd({"type": "tool_execution_update", "toolCallId": "c1", "toolName": "bash",
        "partialResult": {"content": [{"type": "text", "text": "xxxxx"}]}})          # powtórka: bez linii
    zegar["t"] += so.WYJSCIE_S
    t.w_terminie()                                        # ostatnie czekające wyjście po odstępie
    zd({"type": "tool_execution_end", "toolCallId": "c1", "toolName": "bash", "isError": False,
        "result": {"content": [{"type": "text", "text": "xxxxx"}]}})
    linie = [json.loads(x) for x in t.f.getvalue().splitlines()]
    typy = [z["typ"] for z in linie]
    assert typy == ["mysl_d", "mysl_d", "mysl", "delta", "narzedzie", "wyjscie", "wyjscie", "narzedzie_koniec"], typy
    md = [z for z in linie if z["typ"] == "mysl_d"]
    assert "".join(z["tekst"] for z in md) == "".join(f"m{i} " for i in range(10))
    mysl = linie[2]
    assert md[0]["od"] == md[1]["od"] == mysl["od"] and mysl["tekst"] == " ".join(f"m{i}" for i in range(10))
    assert linie[3]["tekst"] == "t0 t1 t2 "
    assert [z["tekst"] for z in linie if z["typ"] == "wyjscie"] == ["x", "xxxxx"]


def test_koniec_mysli_tuz_po_delcie_ma_ten_sam_od(w, monkeypatch):
    """30.11 właściciel: „czemu się powtarzają rzeczy, niektóre są podwójnie”. `thinking_end` przed upływem SCALANIE_S
    od ostatniej delty zapisywał ją z `od` None (po zerowaniu startu myśli), a panel stawiał ją jako drugą myśl."""
    import io
    zegar = {"t": 100.0}
    monkeypatch.setattr(so.time, "monotonic", lambda: zegar["t"])
    t = so.Tura(type("S", (), {"w": w, "rpc": None})(), [], None)
    t.f = io.StringIO()
    mu = lambda typ, **a: {"type": "message_update", "assistantMessageEvent": {"type": typ, **a}}  # noqa: E731
    t.zdarzenie(mu("thinking_delta", delta="raz "))
    t.zdarzenie(mu("thinking_delta", delta="dwa"))
    t.zdarzenie(mu("thinking_end"))
    linie = [json.loads(x) for x in t.f.getvalue().splitlines()]
    assert [z["typ"] for z in linie] == ["mysl_d", "mysl"]
    assert linie[0]["od"] is not None and linie[0]["od"] == linie[1]["od"]


def test_skrzynka_wie_ze_wgrano_nowy_kod(tmp_path):
    """9.12: skrzynka Operatora chodziła od 19:47 na kodzie sprzed ośmiu wgrań, bo kończy pracę dopiero po 5 minutach
    bez wiadomości; poprawki kanału `jarvo oddaj` do niej nie doszły. Proces z katalogu starej wersji widzi, że
    `program/app/current` wskazuje inną, i ustępuje między turami."""
    from jarvo import sesje_omp
    if os.name == "nt":
        pytest.skip("dowiązanie current: instalacja natywna na Linuksie i macOS")
    app = tmp_path / "program" / "app"
    for wersja in ("aaa111", "bbb222"):
        (app / wersja / "jarvo").mkdir(parents=True)
        (app / wersja / "jarvo" / "sesje_omp.py").write_text("", encoding="utf-8")
    (app / "current").symlink_to(app / "aaa111")
    assert not sesje_omp.kod_nieaktualny(app / "aaa111" / "jarvo" / "sesje_omp.py")
    assert sesje_omp.kod_nieaktualny(app / "bbb222" / "jarvo" / "sesje_omp.py")
    assert not sesje_omp.kod_nieaktualny()                       # repo i testy: nie ma dowiązania current
