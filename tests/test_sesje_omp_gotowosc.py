"""jarvo/sesje_omp.py: sesja w gotowości, podagenci po turze, przerwane tury, meldunki programów, licznik bez pełnego
odczytu i potwierdzenie `jarvo oddaj`. Atrapa omp i pomocnicze z tests/test_sesje_omp.py."""
from __future__ import annotations

import json
import os
import signal
import subprocess
import sys
import threading
import time
from types import SimpleNamespace

import pytest

import test_sesje_omp as T
from test_sesje_omp import REPO, at, czekaj, komendy, om, procesy, so, surowy_wpis, tury, w, w_tle  # noqa: F401

pytestmark = T.pytestmark


def log(w):  # noqa: F811
    return (w.skrzynka / "sesja.log").read_text(encoding="utf-8")


@pytest.fixture
def czuwa(monkeypatch):
    monkeypatch.setattr(so, "BEZCZYNNA_S", 0.5)
    monkeypatch.setattr(so, "CZUWANIE_SPRAWDZ_S", 0.2)
    pamiec = {"dosc": True}
    monkeypatch.setattr(so, "_starczy_na_czuwanie", lambda: pamiec["dosc"])
    yield pamiec
    pamiec["dosc"] = False
    for watek in [x for x in threading.enumerate() if "(skrzynka)" in x.name]:
        watek.join(10)                                   # skrzynka z testu kończy się sama


# ---------------------------------------------------------------- gotowość

@pytest.mark.parametrize("gib,strona,wolne,nieaktywne,czuwanie", [
    (16, 16384, 131072, 131072, True), (16, 16384, 131072, 131071, False),
    (32, 4096, 1048576, 524288, False), (32, 4096, 1048576, 1048576, True), (8, 4096, 786432, 0, False)])
def test_gotowosc_maca_wymaga_i_czterech_gib_i_cwierci_ram(monkeypatch, gib, strona, wolne, nieaktywne, czuwanie):
    def odczyt(argv, **kwargs):
        if argv[0].endswith("sysctl"):
            return f"{gib << 30}\n{strona}\n"
        return (f"Mach Virtual Memory Statistics: (page size of {strona} bytes)\nPages free: {wolne}.\n"
                f"Pages active: 3.\nPages inactive: {nieaktywne}.\nPages speculative: 512.\n")
    monkeypatch.setattr(so.sys, "platform", "darwin")
    monkeypatch.setattr(so.subprocess, "check_output", odczyt)
    assert so._starczy_na_czuwanie() is czuwanie
    monkeypatch.setattr(so.subprocess, "check_output", lambda *a, **k: "")
    assert not so._starczy_na_czuwanie()


def test_proces_na_zapas_i_wiadomosc_bez_startu(w, at, czuwa):  # noqa: F811
    """24.12: start sesji trwał kilkanaście sekund, a zaczynał się dopiero po „Wyślij”."""
    om.przygotuj(w)
    assert not om.czekajace(w) and om.prosba_przygotuj(w)
    watek = w_tle(w)
    czekaj(lambda: om.stan(w)["proces_od"], opis="proces na zapas")
    czekaj(lambda: len(procesy(at)) == 1, opis="omp wystartował")
    assert om.stan(w)["stan"] == "wolny" and not tury(at) and not om.prosba_przygotuj(w)
    time.sleep(1.2)                                      # dłużej niż BEZCZYNNA_S: pamięci dość, proces zostaje
    assert watek.is_alive() and "zostaje w gotowości" in log(w)
    om.wyslij(w, "a", "k1")
    czekaj(lambda: om.przebieg(w, "k1")["stan"] == "gotowe", opis="tura")
    assert len(procesy(at)) == 1
    czuwa["dosc"] = False
    watek.join(10)
    assert not watek.is_alive() and om.stan(w)["proces_od"] is None and "zamykam, sesja wolna" in log(w)


def test_bez_pamieci_i_ze_stara_prosba_nic_nie_startuje(w, at, czuwa):  # noqa: F811
    czuwa["dosc"] = False
    om.przygotuj(w)
    assert so.skrzynka(w) == 0 and not procesy(at) and not om.prosba_przygotuj(w)
    czuwa["dosc"] = True
    om.przygotuj(w)
    stara = time.time() - om.PRZYGOTUJ_WAZNE_S - 1
    os.utime(w.skrzynka / om.PLIK_PRZYGOTUJ, (stara, stara))
    assert so.skrzynka(w) == 0 and not procesy(at)


def test_po_starcie_panelu_wstaje_tylko_uzywana_sesja(w, at):  # noqa: F811
    om.obudz_uzywana(w)
    assert not om.prosba_przygotuj(w)
    wpis = w.zrobione / "panel-k0.json"
    om.zapisz_atomowo(wpis, {"tekst": "x"})
    dawno = time.time() - 2 * 86400
    os.utime(wpis, (dawno, dawno))
    om.obudz_uzywana(w)
    assert not om.prosba_przygotuj(w)
    os.utime(wpis)
    om.obudz_uzywana(w)
    assert om.prosba_przygotuj(w)


def test_terminal_budzi_po_wiadomosci_a_nie_po_konfiguracji(w):  # noqa: F811
    plik = w.sesje / f"2026_{w.sesja}.jsonl"
    t = time.time()
    os.utime(w.zrobione, (t - 90000, t - 90000))
    start = {"type": "session", "id": w.sesja, "version": 3}
    zmiana = {"type": "model_change", "provider": "test"}
    plik.write_text(json.dumps(start) + "\n", encoding="utf-8")
    assert not om.uzywana_od(w, 86400, t)
    czas = om.datetime.datetime.fromtimestamp(t - 3, om.datetime.timezone.utc).isoformat()
    wiadomosc = {"type": "message", "timestamp": czas, "message": {"role": "user", "content": "Hi"}}
    with plik.open("a", encoding="utf-8") as f:
        f.write(json.dumps(wiadomosc) + "\n" + json.dumps(zmiana) + "\n")
    assert om.uzywana_od(w, 86400, t)
    assert not om.uzywana_od(w, 86400, t + 86398)


def test_licznik_bez_pelnego_odczytu_przed_wiadomoscia(w, at, czuwa):  # noqa: F811
    """24.12: `get_session_stats` czytał 1,1 GB transkryptów i wstrzymywał wiadomość oraz Stop."""
    om.wyslij(w, "a", "k1")
    w_tle(w)
    czekaj(lambda: om.przebieg(w, "k1")["stan"] == "gotowe", opis="tura")
    czekaj(lambda: om.licznik(w)["kontekst"] == 5000, opis="zajęty kontekst z get_state")
    lic = om.licznik(w)
    assert (lic["wejscie"], lic["wyjscie"], lic["cache_odczyt"], lic["koszt"]) == (100, 10, 900, 0.01)
    czekaj(lambda: komendy(at, "get_session_stats"), opis="pełny licznik po bezczynności")
    typy = [c["type"] for c in komendy(at)]
    assert typy.index("prompt") < typy.index("get_session_stats")
    czekaj(lambda: "zostaje w gotowości" in log(w), opis="czuwanie")
    assert om.licznik(w)["wejscie"] == 100                # pełny odczyt niczego nie dodał drugi raz


def test_licznik_panelu_obejmuje_prace_terminala_miedzy_turami(w, at):  # noqa: F811
    om.wyslij(w, "pierwsza", "a")
    so.skrzynka(w)
    assert om.licznik(w)["wejscie"] == 100
    with om.plik_sesji(w).open("a", encoding="utf-8") as f:
        f.write(json.dumps({"type": "message", "id": "terminal", "message": {"role": "assistant", "usage": {
            "input": 321, "output": 22, "cacheRead": 300, "cost": {"total": 0.1}}}}) + "\n")
    om.wyslij(w, "druga", "b")
    so.skrzynka(w)
    lic = om.licznik(w)
    assert (lic["wejscie"], lic["wyjscie"], lic["cache_odczyt"], lic["koszt"]) == (521, 42, 2100, 0.12)


def test_odmowa_filtra_bez_id_nie_blokuje_pelnego_licznika(w, at, czuwa):  # noqa: F811
    (at / "stary_omp").write_text("")
    om.przygotuj(w)
    watek = w_tle(w)
    czekaj(lambda: komendy(at, "get_session_stats"), opis="pełny licznik po odmowie filtra")
    czekaj(lambda: om.licznik(w)["okno"] == 200000, opis="odczytane okno sesji")
    czuwa["dosc"] = False
    watek.join(10)
    assert not watek.is_alive()


# ---------------------------------------------------------------- podagenci

def wpis_podagenta(p, *linie, wiek=0.0):
    p.parent.mkdir(exist_ok=True)
    p.write_text("".join(json.dumps(x) + "\n" for x in linie))
    t = time.time() - wiek
    os.utime(p, (t, t))


NARZEDZIE = {"type": "message", "message": {"role": "assistant", "stopReason": "toolUse", "content": []}}
ODPOWIEDZ = {"type": "message", "message": {"role": "assistant", "stopReason": "stop", "content": []}}


def test_podagent_na_dlugim_czekaniu_trzyma_proces(w):  # noqa: F811
    w.sesje.mkdir(exist_ok=True)
    plik = w.sesje / f"2026_{w.sesja}.jsonl"
    plik.write_text("{}\n")
    p = plik.with_suffix("") / "Badanie.jsonl"
    for linie, wiek, pracuje in (
            ([NARZEDZIE], 2 * 3600, True),                # `wait` bez nowych linii od dwóch godzin
            ([NARZEDZIE], so.PODAGENCI_RUCH_S + 5, False),
            ([NARZEDZIE, ODPOWIEDZ], so.PODAGENCI_PO_KONCU_S + 5, False),
            ([NARZEDZIE, ODPOWIEDZ], 5, True),            # chwila na następne zlecenie
            ([NARZEDZIE, {"type": "message", "message": {"role": "assistant", "stopReason": "stop",
                                                       "content": "raport" * 30_000}}], 300, False),
            ([{"type": "message", "message": {"role": "assistant", "stopReason": "length"}}], 300, False),
            ([ODPOWIEDZ, {"type": "custom", "customType": "session_exit"}], 300, False),
            ([NARZEDZIE, {"type": "message", "message": {"role": "toolResult", "content": "x" * 70_000}}], 300, True)):
        wpis_podagenta(p, *linie, wiek=wiek)
        assert so.podagenci_pracuja(w) is pracuje, (linie[-1].get("type"), wiek)
    p.unlink()
    wpis_podagenta(p.with_name("changes.jsonl"), {"type": "x"})
    assert not so.podagenci_pracuja(w)


def test_zmiana_wersji_czeka_na_polecenie_po_odpowiedzi_ale_nie_po_wyniku(w):  # noqa: F811
    w.sesje.mkdir(exist_ok=True)
    sesja = w.sesje / f"2027_{w.sesja}.jsonl"
    sesja.write_text("{}\n")
    plik = sesja.with_suffix("") / "Pomiar.jsonl"
    start = {"type": "message", "message": {"role": "toolResult", "toolCallId": "c1",
                                            "details": {"async": {"state": "running", "jobId": "pomiar"}}}}
    wynik = {"type": "custom", "customType": "job_result", "data": {"toolCallId": "c1",
             "result": {"details": {"async": {"state": "completed", "jobId": "pomiar"}}}}}
    wpis_podagenta(plik, start, ODPOWIEDZ, wiek=175)
    assert so.podagenci_pracuja(w)
    wpis_podagenta(plik, start, ODPOWIEDZ, wynik, wiek=90)
    assert not so.podagenci_pracuja(w)


def test_chwilowy_blad_odczytu_nie_konczy_sesji_z_podagentem(w, monkeypatch):  # noqa: F811
    sesja = w.sesje / f"2027_{w.sesja}.jsonl"
    sesja.write_text("{}\n")
    p = sesja.with_suffix("") / "Raport.jsonl"
    wpis_podagenta(p, NARZEDZIE, wiek=300)
    def niedostepny(*args):
        raise PermissionError("plik chwilowo niedostępny")
    with monkeypatch.context() as m:
        m.setattr(so, "_podagent_w_trakcie", niedostepny)
        assert so.podagenci_pracuja(w)
    wpis_podagenta(p, ODPOWIEDZ, wiek=180)
    assert not so.podagenci_pracuja(w)


def test_zmiana_wersji_czeka_na_prace_sesji_glownej_po_odpowiedzi(w, at, czuwa, monkeypatch):  # noqa: F811
    monkeypatch.setattr(so, "KOD_SPRAWDZ_S", 0.05)
    monkeypatch.setattr(so, "kod_nieaktualny", lambda *_a: True)
    sygnal = at / "praca_po_odpowiedzi"
    sygnal.touch()
    om.wyslij(w, "a", "k1")
    watek = w_tle(w)
    try:
        czekaj(lambda: om.przebieg(w, "k1")["stan"] == "gotowe", opis="widoczna odpowiedź")
        time.sleep(0.6)
        assert om.proces_skrzynki(w) and "wgrano nową wersję" not in log(w)
    finally:
        sygnal.unlink()
        watek.join(10)
    assert not watek.is_alive() and "wgrano nową wersję" in log(w)


def test_wgranie_nowej_wersji_czeka_na_podagenta(w, at, czuwa, monkeypatch):  # noqa: F811
    """Skrzynka ze starym kodem zamykała proces omp razem z pracującymi podagentami."""
    monkeypatch.setattr(so, "KOD_SPRAWDZ_S", 0.1)
    pracuje = {"tak": True}
    monkeypatch.setattr(so, "podagenci_pracuja", lambda _w, *_a: pracuje["tak"])
    monkeypatch.setattr(so, "kod_nieaktualny", lambda *_a: True)
    om.wyslij(w, "a", "k1")
    watek = w_tle(w)
    czekaj(lambda: om.przebieg(w, "k1")["stan"] == "gotowe", opis="tura")
    time.sleep(1)
    assert watek.is_alive() and "wgrano nową wersję" not in log(w)
    pracuje["tak"] = False
    watek.join(10)
    assert not watek.is_alive() and "wgrano nową wersję" in log(w)


# ---------------------------------------------------------------- przerwane tury i dopiski

def test_wiadomosc_z_chwil_startu_wchodzi_do_tury(w, at, monkeypatch):  # noqa: F811
    """24.12: wiadomość wysłana między odczytem partii a startem tury czekała do końca wielogodzinnej pracy."""
    (at / "tryb").write_text("czekaj")
    om.wyslij(w, "zrób raport", "k1")
    prawdziwe = so.Sesja.proces

    def proces(self, *a, **k):
        if (w.nowe / "panel-k1.json").exists() and not (w.nowe / om._plik_klucza("k2")).exists():
            om.dopisz(w, "i dodaj wykres", "k2")
        return prawdziwe(self, *a, **k)

    monkeypatch.setattr(so.Sesja, "proces", proces)
    so.skrzynka(w)
    (steer,) = komendy(at, "steer")
    assert "i dodaj wykres" in steer["message"] and len(tury(at)) == 1
    assert om.przebieg(w, "k2")["stan"] == "wlaczony"


def test_meldunek_operatora_przy_starcie_jest_dopiskiem_programu(w, at, monkeypatch):  # noqa: F811
    (at / "tryb").write_text("czekaj")
    om.wyslij(w, "raport", "k1")
    start = so.Sesja.proces

    def proces(self, *a, **k):
        om.dopisz(w, "[Zwiad, nie właściciel] ukończono pomiar", "k2")
        return start(self, *a, **k)

    monkeypatch.setattr(so.Sesja, "proces", proces)
    so.skrzynka(w)
    (dopisek,) = komendy(at, "steer")
    assert dopisek["message"].startswith(so.WSTEP_AUTOMATU) and "ukończono pomiar" in dopisek["message"]
    assert len(tury(at)) == 1 and om.przebieg(w, "k2")["stan"] == "wlaczony"


def test_omp_wyszedl_bez_bledu_w_trakcie_tury(w, at):  # noqa: F811
    (at / "tryb").write_text("wyjdz")
    om.wyslij(w, "długie", "k1")
    so.skrzynka(w)
    assert om.przebieg(w, "k1")["stan"] == "gotowe" and not list(w.bledy.iterdir())
    pierwsza, druga = tury(at)
    assert so.PONOWIENIE not in pierwsza["message"] and so.PONOWIENIE in druga["message"]


def test_dawny_dopisek_przerwanej_tury_nie_idzie_drugi_raz(w):  # noqa: F811
    """29.12: po przerwaniu wróciło szesnaście dopisków sprzed godzin i sesja robiła je od nowa."""
    teraz = time.time()
    nowe = {}
    for n, dane in (("1", {}), ("2", {"wlaczony": "t1", "wlaczony_o": teraz - so.DOPISEK_WRACA_S - 60}),
                    ("3", {"wlaczony": "t1", "wlaczony_o": teraz - 30}),
                    ("4", {"wlaczony": "t1", "wlaczony_o": teraz - 20, "przerwania": 1})):
        om.zapisz_atomowo(w.nowe / f"panel-{n}.json", {"zrodlo": "panel", "tekst": f"tekst {n}", **dane})
        nowe[n] = w.nowe / f"panel-{n}.json"
    wynik = so._po_ubitej_turze(w, [(p, json.loads(p.read_text())) for p in nowe.values()])
    assert [p.name for p, _ in wynik] == ["panel-1.json", "panel-3.json"]
    assert "przerwania" not in wynik[0][1] and wynik[1][1]["przerwania"] == 1 and "wlaczony_o" not in wynik[1][1]
    assert {p.name for p in w.zrobione.glob("panel-*.json")} == {"panel-2.json"}
    assert json.loads((w.bledy / "panel-4.json").read_text())["kod"] == 1
    assert json.loads((w.nowe / "panel-3.json").read_text())["przerwania"] == 1
    # sam dawny dopisek (tura ruszyła od wiadomości, która już jest gotowa): wraca ostatni, żeby praca nie zginęła
    dawne = [(nowe["1"], {"wlaczony_o": 1.0}), (nowe["3"], {"wlaczony_o": 2.0})]
    assert so._do_ponowienia([], dawne, teraz) == dawne[-1:]


def test_przerwana_praca_w_innym_czacie_nie_gubi_wznowienia(w):  # noqa: F811
    w.czat, w.watek = "", ""
    for i, czat, wiek in [(1, "A", None), (2, "B", 1800), (3, "B", 1200)]:
        dane = {"tekst": str(i), "chat_id": czat}
        if wiek:
            dane.update(wlaczony="przerwana", wlaczony_o=time.time() - wiek)
        om.zapisz_atomowo(w.nowe / f"panel-{i}.json", dane)
    gotowe = so._po_ubitej_turze(w, so.wczytaj(w))
    assert [(m["chat_id"], m["tekst"]) for _, m in gotowe] == [("A", "1"), ("B", "3")]
    assert [p.name for p in w.zrobione.glob("panel-*.json")] == ["panel-2.json"]


@pytest.mark.parametrize("restart", [True, False])
def test_po_drugim_przerwaniu_nie_udaje_wykonania_dopisku(w, restart):  # noqa: F811
    teraz = time.time()
    om.wyslij(w, "podstawa", "glowna")
    om.wyslij(w, "dawny", "dawny", wlaczony="t", wlaczony_o=teraz - 1200)
    om.wyslij(w, "nowy", "nowy", wlaczony="t", wlaczony_o=teraz - 5, przerwania=1)
    wpisy = {m["klucz"]: (p, m) for p, m in so.wczytaj(w)}
    if restart:
        wpisy["glowna"][1].update(przerwania=1, wznowiona=True)
        wynik = so._po_ubitej_turze(w, list(wpisy.values()))
        assert [m["klucz"] for _, m in wynik] == ["glowna"]
    else:
        s = so.Sesja(w)
        t = so.Tura(s, [wpisy["glowna"]], (w.czat, w.watek))
        t.przerwanie, t.blad, t.kod = "SIGKILL", "Przerwano", 1
        t.dopiski = {p.name: {"p": p, "m": m, "stan": "wlaczony"} for p, m in wpisy.values() if m.get("wlaczony_o")}
        s.po_turze(t, False, 2)
    assert [p.name for p in w.nowe.glob("panel-*.json")] == [wpisy["glowna"][0].name]
    assert [p.name for p in w.zrobione.glob("panel-*.json")] == [wpisy["dawny"][0].name]
    assert [p.name for p in w.bledy.glob("panel-*.json")] == [wpisy["nowy"][0].name]


USLUGA = ("import json, signal, sys; from pathlib import Path; sys.path.insert(0, sys.argv[3])\n"
          "from jarvo import sesje_omp as so\n"
          "so.BEZCZYNNA_S = 0.0\n"
          "w = so.rdzen.wpis_z('gpu', json.loads(sys.argv[1]), Path(sys.argv[2]))\n"
          "signal.signal(signal.SIGTERM, so.koniec_uslugi); so.skrzynka(w)")


@pytest.mark.parametrize("sygnal, ile", [(signal.SIGTERM, 1), (signal.SIGTERM, 2), (signal.SIGKILL, 1)])
def test_po_smierci_skrzynki_model_dokancza(w, at, tmp_path, sygnal, ile):  # noqa: F811
    """Restart serwera w trakcie tury: wiadomość rusza znowu z poleceniem, żeby dokończyć, a omp nie zostaje sierotą,
    także gdy drugi sygnał trafi w sprzątanie."""
    (at / "tryb").write_text("spi")
    om.wyslij(w, "długie", "k1")
    usluga = subprocess.Popen([sys.executable, "-c", USLUGA, json.dumps(surowy_wpis(tmp_path)), str(tmp_path), str(REPO)],
                              cwd=REPO)
    try:
        czekaj(lambda: (at / "spi").exists() and isinstance(om.czytaj_stan(w).get("tura"), dict), opis="tura usługi")
        omp = om.czytaj_stan(w)["rpc"]["pid"]
        for _ in range(ile):
            usluga.send_signal(sygnal)
            time.sleep(0.05)
        usluga.wait(20)
    finally:
        usluga.kill()
    if sygnal != signal.SIGKILL:
        assert not om.zyje(omp)
    so.skrzynka(w)
    assert not om.zyje(omp) and om.przebieg(w, "k1")["stan"] == "gotowe" and not list(w.bledy.iterdir())
    pierwsza, druga = tury(at)
    assert so.PONOWIENIE not in pierwsza["message"] and so.PONOWIENIE in druga["message"]


# ---------------------------------------------------------------- meldunki programów

def test_prompt_rozroznia_program_i_wlasciciela(w):  # noqa: F811
    def m(tekst, zrodlo="panel"):
        return (w.nowe / "x.json", {"zrodlo": zrodlo, "tekst": tekst, "czas": "2026-12-26 10:00:00"})

    for znak in ("[CPU guard, not owner]", "[CPU guard, not the owner]", "[CPU guard, nie właściciel]"):
        assert om.automat(znak + " Ready.") == "CPU guard"
        assert so.dopisek(w, m(znak + " Ready.")[1])[0].startswith(so.WSTEP_AUTOMATU)
    assert om.automat("I copied [CPU guard, not owner] here.") is None
    automat = "[Automat Operatora, nie JARO] Bot nie ma połączenia od 10 minut."
    sam = so.prompt(w, [m(automat)])[0]
    assert "Wiadomości programów, nie od właściciela" in sam and "Wiadomości od właściciela" not in sam
    razem = so.prompt(w, [m("zrób raport"), m(automat), m("nowy konkurs", "zwiad")])[0]
    assert "Wiadomości od właściciela" in razem and "Napisał je program, nie właściciel: wiadomość 2, 3." in razem
    assert "program" not in so.prompt(w, [m("zrób raport")])[0].split("\n\n")[0]
    assert so.dopisek(w, m(automat)[1])[0].startswith(so.WSTEP_AUTOMATU)
    assert so.dopisek(w, m("popraw")[1])[0].startswith(so.WSTEP_DOPISKU)


# ---------------------------------------------------------------- jarvo oddaj

def oddaj(tekst):
    return so.polecenie_oddaj(None, SimpleNamespace(tekst=[tekst]), [], None)


def test_oddaj_potwierdza_dopiero_zapisana_wiadomosc(w, monkeypatch, capsys):  # noqa: F811
    """Wywołanie z `eval`, ze skryptu i od podagenta mówiło „oddane”, a właściciel nic nie dostał."""
    monkeypatch.setattr(so, "ODDANIE_CZEKA_S", 0.6)
    monkeypatch.delenv("PI_TOOL_BRIDGE_SESSION", raising=False)
    monkeypatch.delenv(so.ZMIENNA_ODDANIA, raising=False)
    assert oddaj("Gotowe.") == 0                          # terminal właściciela: bez skrzynki
    monkeypatch.setenv(so.ZMIENNA_ODDANIA, str(w.skrzynka))
    assert oddaj("Gotowe.") == 2 and "NIE dostał" in capsys.readouterr().err
    t = so.Tura(so.Sesja(w), [], None)
    om.zapisz_stan(w, tura={"id": t.id, "pid": os.getpid()})

    def zapis(tekst):
        with t.plik.open("a", encoding="utf-8") as t.f:
            t.zdarzenie({"type": "tool_execution_start", "toolName": "bash", "toolCallId": "k1",
                         "args": {"command": "jarvo oddaj <<EOF\n" + tekst + "\nEOF"}})

    zapis("Pierwszy wynik.")
    assert oddaj("Drugi wynik.") == 2 and oddaj("Pierwszy\nwynik.") == 0
    zapis("Zajęte ${PROCENT}% dysku, plik $(basename x) gotowy.")   # `<<EOF` bez cudzysłowu: powłoka podstawia
    assert oddaj("Zajęte 81% dysku, plik x gotowy.") == 0 and oddaj("Zajęte 81% pamięci.") == 2
    watek = threading.Timer(0.2, zapis, ["Spóźniony zapis."])       # skrzynka zapisuje chwilę po starcie polecenia
    watek.start()
    assert oddaj("Spóźniony zapis.") == 0
    monkeypatch.setenv("PI_TOOL_BRIDGE_SESSION", "x")
    assert oddaj("Pierwszy wynik.") == 2


def test_oddaj_nie_potwierdza_cudzego_wyjscia_fragmentu_ani_zamknietego_kroku(w, monkeypatch):  # noqa: F811
    monkeypatch.setattr(so, "ODDANIE_CZEKA_S", 0)
    monkeypatch.delenv("PI_TOOL_BRIDGE_SESSION", raising=False)
    monkeypatch.setenv(so.ZMIENNA_ODDANIA, str(w.skrzynka))
    t = so.Tura(so.Sesja(w), [], None)
    om.zapisz_stan(w, tura={"id": t.id, "pid": os.getpid()})
    with t.plik.open("w", encoding="utf-8") as t.f:
        t.zdarzenie({"type": "tool_execution_start", "toolName": "bash", "toolCallId": "x",
                     "args": {"command": "jarvo oddaj 'Pierwszy wynik OK.'; jarvo oddaj 'Second result.'"}})
        assert oddaj("Pierwszy wynik OK.") == oddaj("Second result.") == 0
        assert oddaj("wynik OK.") == 2
        t.zdarzenie({"type": "tool_execution_end", "toolName": "bash", "toolCallId": "x", "result": "[[oddaj]] Inny."})
        assert oddaj("Second result.") == oddaj("Inny.") == 2
        t.f.write('{"typ":"delta","oddaj":"y","tekst":"[[oddaj]] Urwany')
        t.f.flush()
        assert oddaj("Urwany") == 2


def test_skrzynka_daje_omp_swoj_katalog(w, at, monkeypatch):  # noqa: F811
    widziane = []
    prawdziwy = subprocess.Popen

    def popen(cmd, *a, **k):
        if "--mode" in cmd:
            widziane.append(k["env"].get(so.ZMIENNA_ODDANIA))
        return prawdziwy(cmd, *a, **k)

    monkeypatch.setattr(so.subprocess, "Popen", popen)
    om.wyslij(w, "x", "k1")
    so.skrzynka(w)
    assert widziane == [str(w.skrzynka)]
