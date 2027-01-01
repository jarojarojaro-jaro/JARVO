"""`jarvo flota miejsce` (hq/plugin/flota_miejsce.py, jarvo/os_floty_cli.py): kto dostaje miejsce, kto czeka i dokąd iść.
Rozstrzygnięcie na obrazach z życia, rezerwacje i polecenie prawdziwymi procesami."""
from __future__ import annotations

import json
import os
import subprocess
import sys
import threading
import time
import types
from pathlib import Path

import pytest
from conftest import REPO, load_script

M = load_script("hq/plugin/flota_miejsce.py", "jarvo_test_flota_miejsce")
T = 1_798_120_200.0
KONF = M.Konfiguracja.z({"maszyny": [
    {"id": "flota-01", "rdzenie": 4, "ciezka": True, "jak": "zapas-mocy 01"},
    {"id": "flota-03", "rdzenie": 4, "ciezka": True, "jak": "zapas-mocy 03"},
    {"id": "gpu", "wzory": ["jaroserverai"]}]})


def _serwer(rdzenie=4, zajete=0.05, prace=(), inne=()):
    return {"at": T, "maszyny": [{"id": "serwer", "rdzenie": rdzenie, "zajete": zajete}, *inne], "prace": list(prace)}


def _obraz():
    """24.12 14:49: render Jarva dla właściciela i trzy ciężkie testy podagentów naraz."""
    return {"at": T, "maszyny": [
        {"id": "serwer", "rdzenie": 4, "zajete": 3.7, "zabrane": 0.3},
        {"id": "flota-01", "zajete": 3.4, "pomiar_at": T - 20, "kto": ["HarnessGoose"]},
        {"id": "flota-03", "stan": "spi", "pomiar_at": T, "kto": []}], "prace": [
        {"id": "sesja:x", "nazwa": "Jarvo", "opis": "film", "rodzaj": "rozmowa", "cpu": 0.9, "wlasciciel": True,
         "klucze": ["sesja:y"]},
        {"id": "s:op/HarnessPi", "nazwa": "HarnessPi", "opis": "egzamin", "rodzaj": "podagent", "cpu": 1.3, "od": T - 600},
        {"id": "s:op/Goose", "nazwa": "Goose", "opis": "egzamin", "rodzaj": "podagent", "cpu": 0.8},
        {"id": "s:op/Mem0", "nazwa": "Mem0", "opis": "pomiar", "rodzaj": "podagent", "cpu": 0.5},
        {"id": "silnik", "nazwa": "Jarvo", "rodzaj": "tlo", "cpu": 0.2}]}


def _r(obraz, p, rez=(), konf=KONF, t=T):
    return M.rozstrzygnij(obraz, list(rez), p, konf, t)


def test_ciezki_test_idzie_na_wolna_maszyne_a_praca_wlasciciela_rusza():
    odp = _r(_obraz(), M.Prosba(kto="s:op/Nowy", rdzenie=2))
    assert (odp.wynik, odp.maszyna.id, odp.zajete["kto"]) == ("idz", "flota-03", "HarnessPi")
    for kto in ("sesja:x", "sesja:y"):               # druga sesja tej samej rozmowy to ta sama praca
        assert _r(_obraz(), M.Prosba(kto=kto, rdzenie=1.5)).wynik == "wolne"
    assert _r(_obraz(), M.Prosba(rdzenie=1.5, wlasciciel=True)).wynik == "wolne"


def test_swieza_rezerwacja_zajmuje_miejsce_zanim_widac_ja_w_pomiarze():
    pusty, p = _serwer(zajete=0.3), M.Prosba(kto="s:op/B", rdzenie=2)
    r = {"kto": "s:op/A", "nazwa": "A", "opis": "budowa", "maszyna": "serwer", "rdzenie": 2.0, "od": T - 1, "do": T + 600}
    assert _r(pusty, p).wynik == "wolne"
    odp = _r(pusty, p, [r])
    assert odp.wynik == "czekaj" and (odp.zajete["kto"], odp.zajete["do"]) == ("A", T + 600)
    proces = {**r, "pid": 42, "od": T - M.ROZPED_S - 1}
    assert _r(pusty, p, [proces]).wynik == "wolne"     # pomiar po rozpędzie zastępuje plan
    assert _r({**pusty, "at": T - 5}, p, [proces]).wynik == "czekaj"  # pomiar sprzed końca rozpędu


def test_plany_sesji_nie_dostaja_ponownie_tego_samego_cpu():
    obraz = _serwer(zajete=1, prace=[{"id": "sesja:x", "klucze": ["sesja:y"], "cpu": 1.0}])
    r = {"kto": "sesja:x", "maszyna": "serwer", "rdzenie": 1.0, "od": T - 1}
    p = M.Prosba(kto="sesja:x", rdzenie=1.5)
    assert _r(obraz, p, [r]).wynik == "czekaj"         # plan bez procesu to nie działająca praca sesji
    assert _r(obraz, p, [{**r, "pid": 10}]).wynik == "wolne"
    assert _r(obraz, p, [{**r, "pid": 10}, {**r, "pid": 11, "kto": "sesja:y"}]).wynik == "czekaj"
    assert _r(obraz, p, [{**r, "pid": 10, "od": T}]).wynik == "czekaj"


@pytest.mark.parametrize("rdzenie,ile", [(2, 2), (2, 1.6), (4, 3.2), (4, 4), (4, 64), (1, 1), (4, 2)])
def test_praca_wieksza_niz_komputer_rusza_gdy_jest_pusty(rdzenie, ile):
    assert _r(_serwer(rdzenie), M.Prosba(rdzenie=ile)).wynik == "wolne"


@pytest.mark.parametrize("rdzenie,zajete,ile", [(2, 0.5, 2), (4, 1.5, 4), (4, 1.5, 2), (1, 0.7, 1)])
def test_zajety_komputer_nie_puszcza(rdzenie, zajete, ile):
    assert _r(_serwer(rdzenie, zajete), M.Prosba(rdzenie=ile)).wynik == "czekaj"


def test_praca_za_duza_dla_komputera_idzie_na_maszyne_ktora_ja_wezmie():
    z_flota = _serwer(2, inne=[{"id": "flota-03", "stan": "spi", "pomiar_at": T, "kto": []}])
    assert _r(z_flota, M.Prosba(rdzenie=2)).wynik == "idz"
    assert _r(z_flota, M.Prosba(rdzenie=8)).wynik == "wolne"               # żadna maszyna nie ma ośmiu rdzeni
    niedostepna = _serwer(2, inne=[{"id": "flota-03", "stan": "niedostepna", "kto": []}])
    assert _r(niedostepna, M.Prosba(rdzenie=2)).wynik == "wolne"


def _tlo(cpu, **kw):
    return _serwer(prace=[{"id": "silnik", "rodzaj": "tlo", "cpu": cpu / 2}, {"id": "system", "rodzaj": "system", "cpu": cpu / 2},
                          *kw.pop("prace", ())], **kw)


def test_prosba_o_caly_komputer_rusza_przy_zwyklym_tle_ale_nie_obok_cudzej_pracy():
    caly = M.Prosba(rdzenie=4)
    assert _r(_tlo(0.4, zajete=0.4), caly).wynik == "wolne"                  # panel i system 10%, nikt nie pracuje
    for ile in (2.5, 3.0, 4.0):
        assert _r(_tlo(0.8, zajete=0.8), M.Prosba(rdzenie=ile)).wynik == "wolne"
    praca = {"id": "s:op/X", "nazwa": "X", "rodzaj": "podagent", "cpu": 0.3}
    assert _r(_tlo(0.4, zajete=0.7, prace=[praca]), caly).wynik == "czekaj"
    plan = {"kto": "a", "maszyna": "serwer", "rdzenie": 0.3, "od": T - 1}
    assert _r(_tlo(0.4, zajete=0.4), caly, [plan]).wynik == "czekaj"
    assert _r(_tlo(1.6, zajete=1.6), caly).wynik == "czekaj"                 # tło ponad ćwierć limitu to już obciążenie
    # rezerwacja całego komputera zajmuje cały, a nie tyle, ile było wolne
    r = {"kto": "a", "maszyna": "serwer", "rdzenie": 4.0, "od": T - 1}
    assert _r(_tlo(0.4, zajete=0.4), M.Prosba(rdzenie=0.5), [r]).wynik == "czekaj"


def test_prosba_o_caly_komputer_idzie_na_pusta_maszyne_tej_samej_wielkosci():
    def odp(ile=4, rez=(), **maszyna):
        m = {"id": "flota-03", "stan": "wolna", "kto": [], "zajete": 0.4, "pomiar_at": T - 20, **maszyna}
        return _r(_serwer(zajete=2.0, inne=[m]), M.Prosba(rdzenie=ile), rez)
    assert (odp().wynik, odp().maszyna.id) == ("idz", "flota-03")
    assert odp(zajete=1.0, pomiar_at=T - 20).wynik == "czekaj"
    assert odp(rez=[{"kto": "a", "maszyna": "flota-03", "rdzenie": 4.0, "od": T - 1}]).wynik == "czekaj"
    assert odp(ile=5).wynik == "czekaj"
    assert odp(rdzenie=2).wynik == "czekaj"    # pomiar ma pierwszeństwo przed opisem maszyny
    assert odp(kto=["a"]).wynik == "czekaj"
    assert odp(ile=1.5, stan="nieznana").wynik == "czekaj"                  # nikt nie wie, co się na niej dzieje


def test_bez_pomiaru_licza_sie_rdzenie_i_rezerwacje(monkeypatch):
    """macOS, Windows i komputer bez cgroup v2: wolne, dopóki rezerwacje nie zajmą rdzeni, także długo po starcie."""
    monkeypatch.setattr(M.os, "cpu_count", lambda: 4)
    r = {"kto": "budowa", "nazwa": "budowa", "maszyna": "serwer", "od": T - 3000, "rdzenie": 3.0}
    for obraz in ({}, {"maszyny": [], "prace": []}):
        odp = _r(obraz, M.Prosba(rdzenie=1))
        assert odp.wynik == "wolne" and M.w_json(odp)["pomiar"] is False
        assert "bez pomiaru CPU" in M.zdanie(odp) and "without a CPU measurement" in M.zdanie(odp, en=True)
        assert _r(obraz, M.Prosba(rdzenie=1), [r]).wynik == "czekaj"
        assert _r(obraz, M.Prosba(rdzenie=1), [{**r, "rdzenie": 1.0}]).wynik == "wolne"


def test_zepsuty_obraz_i_konfiguracja_nie_wywracaja_pytania():
    konf = M.Konfiguracja.z({"limit": "dużo", "maszyny": [None, "x", {"id": ""}, {"id": "serwer"}, {"id": 3},
                                                          {"id": "a", "rdzenie": "cztery", "ciezka": True}, {"id": "a"}],
                             "pomiar": "polecenie"})
    assert (konf.limit, [m.id for m in konf.maszyny], konf.pomiar) == (0.8, ["a"], ())
    obraz = {"maszyny": [7, {"id": "serwer", "rdzenie": 4, "zajete": "?"}], "prace": [None, {"id": "x", "cpu": None}]}
    assert _r({**obraz, "at": T}, M.Prosba(), konf=konf).wynik == "czekaj"


@pytest.mark.linux_only
def test_bez_panelu_rozmowa_hermesa_ma_pierwszenstwo_a_omp_ma_nazwe(tmp_path, monkeypatch):
    from test_flota_zuzycie import System

    s = System(tmp_path, monkeypatch)
    stan = tmp_path / "state"
    stan.mkdir()
    sesje = {"op": {"nazwa": "Operator", "panel": {"zaplecze": "omp", "sesje": str(tmp_path / "sesje")}}}
    (tmp_path / "konfig").mkdir()
    M.zapisz(tmp_path / "konfig" / "sesje.json", sesje)
    M.zapisz(stan / M.PLIK_OBRAZU, {**_serwer(zajete=4), "at": T - M.SWIEZY_S})
    omp, hermes = (s.uzytkownik / x for x in ("jarvo-sesja@op.service", "jarvo.service"))
    env = {"PI_SESSION_FILE": str(tmp_path / "sesje" / "a.jsonl")}
    assert M.pytajacy(env, sesje, {}) == ("s:op", "Operator")
    assert M.pytajacy({"PI_SESSION_FILE": str(tmp_path / "sesje" / "a" / "Testy.jsonl")}, sesje, {}) == ("s:op/Testy", "Testy")

    def liczniki(czas):
        s.grupa(omp, czas, (10,))
        s.grupa(hermes, czas, (20,))
        s.proces(10, 1, czas, env=env)
        s.proces(20, 1, czas, env={"HERMES_SESSION_ID": "a"})
        s.grupa(s.uzytkownik, 2 * czas)
        s.grupa(s.cg, 2 * czas)

    def krok(sekundy):
        s.czas += sekundy
        s.zegar(zajete=2, wolne=2)
        liczniki(1)

    liczniki(0)
    z = M._obok("flota_zuzycie")
    pomiar = z.Pomiar.nowy(cgroup=s.cg, proc=s.proc)
    monkeypatch.setattr(z.Pomiar, "nowy", lambda: pomiar)
    monkeypatch.setattr(M.time, "sleep", krok)
    obraz = M.swiezy_obraz(stan, KONF, T)
    tlo = _r(obraz, M.Prosba(kto="s:op", rdzenie=0.5))
    assert tlo.wynik == "czekaj" and tlo.zajete["rdzenie"] == 1
    assert _r(obraz, M.Prosba(kto="sesja:a", rdzenie=2)).wynik == "wolne"
    assert _r(obraz, M.Prosba(wlasciciel=True, rdzenie=2.5)).wynik == "czekaj"
    odp = _r(obraz, M.Prosba(kto="sesja:a", rdzenie=3))
    assert odp.zajete["kto"] == "Operator"


def test_awaryjny_pomiar_szanuje_swieza_liste_z_dopiskami_i_nie_awansuje_tla(tmp_path, monkeypatch):
    z = M._obok("flota_zuzycie")
    panel = {"at": T, "maszyny": [], "prace": [
        {"id": "sesja:x", "klucze": ["sesja:y"], "nazwa": "Jarvo", "rodzaj": "rozmowa", "wlasciciel": False},
        {"id": "karta:t_1", "rodzaj": "karta", "wlasciciel": True}]}
    M.zapisz(tmp_path / M.PLIK_OBRAZU, panel)
    prace = {k: z.Zuzycie(cpu=0.5, procesy=[{"pid": i, "cpu": 0.5}]) for i, k in enumerate(
        ("sesja:x", "sesja:y", "s:op/A", "profil:jarvo", "karta:t_2", "karta:t_1"), 10)}
    prace["sesja:koniec"] = z.Zuzycie(cpu=0.1)
    probki = iter([None, z.Obraz(rdzenie=4, zajete=3.1, prace=prace)])
    monkeypatch.setattr(z.Pomiar, "nowy", lambda: types.SimpleNamespace(zmierz=lambda reguly: next(probki)))
    monkeypatch.setattr(M.time, "sleep", lambda s: None)
    obraz = M.swiezy_obraz(tmp_path, KONF, T)
    odp = _r(obraz, M.Prosba(kto="sesja:y", rdzenie=1))
    assert odp.wynik == "czekaj"
    assert _r(obraz, M.Prosba(kto="karta:t_1", rdzenie=2.5)).wynik == "wolne"
    assert _r(obraz, M.Prosba(rdzenie=2)).zajete["rdzenie"] == 1.0


def test_usluga_nie_oddaje_procesora_wlascicielowi_ale_podagent_tak():
    usluga = {"id": "j:kopia.service", "nazwa": "Kopia", "rodzaj": "usluga", "cpu": 2.8}
    p = M.Prosba(wlasciciel=True, rdzenie=2)
    odp = _r(_serwer(zajete=3, prace=[usluga]), p)
    assert odp.wynik == "czekaj" and odp.zajete["kto"] == "Kopia"
    podagent = {"id": "s:op/Build", "rodzaj": "podagent", "cpu": 2.0}
    assert _r(_serwer(zajete=3, prace=[{**usluga, "cpu": 0.8}, podagent]), p).wynik == "wolne"


def test_serwer_bez_okna_pomiaru_nie_udaje_pustego(tmp_path, monkeypatch):
    z = M._obok("flota_zuzycie")
    monkeypatch.setattr(z.Pomiar, "nowy", lambda: types.SimpleNamespace(zmierz=lambda reguly: None))
    monkeypatch.setattr(M.time, "sleep", lambda s: None)
    M.zapisz(tmp_path / M.PLIK_OBRAZU, {"at": T, "maszyny": []})
    assert M.zapytaj(tmp_path, M.Konfiguracja(), M.Prosba(), zegar=lambda: T).wynik == "czekaj"
    assert M.rezerwacje(tmp_path, T) == []


def test_znikniecie_licznikow_nie_oznacza_wolnego_serwera(tmp_path, monkeypatch):
    monkeypatch.setattr(M._obok("flota_zuzycie").Pomiar, "nowy", lambda: None)
    M.zapisz(tmp_path / M.PLIK_OBRAZU, _serwer(zajete=4))
    assert M.zapytaj(tmp_path, M.Konfiguracja(), M.Prosba(), zegar=lambda: T + M.SWIEZY_S).wynik == "czekaj"


def test_zabrane_rdzenie_nie_sa_wolne_nawet_dla_wlasciciela():
    obraz = _serwer(zajete=0.5)
    obraz["maszyny"][0]["zabrane"] = 2.5
    assert _r(obraz, M.Prosba(wlasciciel=True)).wynik == "czekaj"


def test_stan_serwera_i_przeciazenie():
    def stan(zajete, czeka):
        return M.serwer_json(types.SimpleNamespace(rdzenie=4, zajete=zajete, zabrane=0.0, pamiec_razem=1, pamiec_zajeta=1,
                                                   jarvo_czeka=czeka), 0.8)["stan"]
    assert [stan(3.7, 0.02), stan(3.7, 0.4), stan(2.4, 0.4), stan(0.5, 0.4), stan(3.7, None), stan(2.1, None)] == [
        "pelna", "przeciazona", "przeciazona", "wolna", "pelna", "zajeta"]


def _panel(stan: Path, **kw):
    stan.mkdir(parents=True, exist_ok=True)
    (stan / M.PLIK_OBRAZU).write_text(json.dumps({**_serwer(**kw), "at": time.time()}), encoding="utf-8")


def test_dwa_pytania_naraz_nie_dostana_tego_samego_miejsca(tmp_path):
    _panel(tmp_path)
    wyniki = []
    watki = [threading.Thread(target=lambda i=i: wyniki.append(
        M.zapytaj(tmp_path, M.Konfiguracja(), M.Prosba(kto=f"s:op/P{i}", rdzenie=2)).wynik)) for i in range(4)]
    for w in watki:
        w.start()
    for w in watki:
        w.join()
    assert sorted(wyniki) == ["czekaj", "czekaj", "czekaj", "wolne"]


def test_rezerwacja_znika_z_procesem_a_ponowione_pytanie_ja_zastepuje(tmp_path):
    _panel(tmp_path)
    proc = subprocess.Popen([sys.executable, "-c", "input()"], stdin=subprocess.PIPE)
    try:
        for _ in range(2):                           # kolejny etap tej samej pracy nie zajmuje miejsca drugi raz
            assert M.zapytaj(tmp_path, M.Konfiguracja(), M.Prosba(kto="a", rdzenie=2, pid=proc.pid)).wynik == "wolne"
        assert len(M.rezerwacje(tmp_path, time.time())) == 1
        assert M.zapytaj(tmp_path, M.Konfiguracja(), M.Prosba(kto="b", rdzenie=2)).wynik == "czekaj"
    finally:
        proc.communicate(b"\n")
    assert M.rezerwacje(tmp_path, time.time()) == []
    assert M.zapytaj(tmp_path, M.Konfiguracja(), M.Prosba(kto="b", rdzenie=2)).wynik == "wolne"
    r = M.czytaj(tmp_path / M.PLIK_REZERWACJI)["lista"]
    assert [x["kto"] for x in r] == ["b"]
    assert M.rezerwacje(tmp_path, r[0]["od"] + M.BEZ_PROCESU_S + 1) == []       # samo pytanie nie trzyma miejsca wiecznie
    # numer procesu użyty ponownie nie trzyma cudzej rezerwacji
    M.zapisz(tmp_path / M.PLIK_REZERWACJI, {"lista": [{"pid": os.getpid(), "start": "0", "od": time.time()}, {"pid": -5}]})
    assert M.rezerwacje(tmp_path, time.time()) == []


@pytest.mark.parametrize("kto", ["", "s:op/Testy"])
def test_dwa_takie_same_pytania_bez_polecenia_to_dwie_prace(tmp_path, kto):
    """Dwa skrypty w terminalu albo dwa podzadania jednej sesji: drugie nie kasuje rezerwacji pierwszego."""
    _panel(tmp_path)

    def pytaj(**kw):
        return M.zapytaj(tmp_path, M.Konfiguracja(), M.Prosba(kto=kto, rdzenie=2, **kw)).wynik
    assert [pytaj(), pytaj()] == ["wolne", "czekaj"]
    # Ani tożsamość sesji, ani pusty opis nie dowodzą, że polecenie jest kontynuacją tego planu.
    assert pytaj(opis="pytest", pid=os.getpid()) == "czekaj"
    assert len(M.rezerwacje(tmp_path, time.time())) == 1
    assert pytaj() == "czekaj"


def test_polecenie_zastepuje_tylko_swoj_plan(tmp_path):
    _panel(tmp_path)

    def pytaj(ile, pid=None):
        p = M.Prosba(kto="sesja:a", opis="testy", rdzenie=ile, pid=pid)
        return M.zapytaj(tmp_path, M.Konfiguracja(), p).wynik
    assert pytaj(2) == "wolne"
    assert pytaj(1.5, os.getpid()) == "czekaj"
    assert pytaj(2, os.getpid()) == "wolne"
    assert [r["pid"] for r in M.rezerwacje(tmp_path, time.time())] == [os.getpid()]


@pytest.mark.parametrize("zdalnie", [True, False])
def test_plan_trzyma_miejsce_przez_pelne_90_sekund(tmp_path, zdalnie):
    konf = KONF if zdalnie else M.Konfiguracja()

    def pytaj(s, pid=None):
        M.zapisz(tmp_path / M.PLIK_OBRAZU, {**_serwer(zajete=4 if zdalnie else 0), "at": T + s})
        p = M.Prosba(kto="sesja:a", opis="testy", rdzenie=2, pid=pid)
        return M.zapytaj(tmp_path, konf, p, zegar=lambda: T + s)
    M.zapisz(tmp_path / M.PLIK_ZDALNYCH, {"at": T, "maszyny": {"flota-03": {"stan": "running", "cpu": 0, "widziana": T}}})
    wynik = "idz" if zdalnie else "wolne"
    assert pytaj(0).wynik == wynik
    if zdalnie:
        assert pytaj(1, os.getpid()).wynik == "czekaj"  # lokalne polecenie nie zwalnia miejsca na innej maszynie
    assert pytaj(M.ROZPED_S + 1).wynik == "czekaj"
    assert pytaj(M.BEZ_PROCESU_S).wynik == wynik


def test_bez_panelu_za_maly_serwer_pyta_o_wieksza_maszyne(tmp_path, monkeypatch):
    monkeypatch.setattr(M._obok("flota_zuzycie").Pomiar, "nowy", lambda: None)
    monkeypatch.setattr(M.os, "cpu_count", lambda: 2)
    konf = M.Konfiguracja.z({"maszyny": [{"id": "f3", "ciezka": True}], "pomiar": [
        sys.executable, "-c", """print('{"f3": {"stan": "running", "cpu": 5, "rdzenie": 4}}')"""]})
    odp = M.zapytaj(tmp_path, konf, M.Prosba(rdzenie=2), zegar=lambda: T)
    assert (odp.wynik, odp.maszyna and odp.maszyna.id) == ("idz", "f3")
    assert [r["maszyna"] for r in M.rezerwacje(tmp_path, T)] == ["f3"]


def test_przegrany_wyscig_o_serwer_idzie_na_wolna_maszyne(tmp_path, monkeypatch):
    """Obie prace widzą wolny serwer, a przed blokadą drugiej pierwsza go zajmuje: druga pyta o maszyny i jedzie."""
    _panel(tmp_path)
    konf = M.Konfiguracja.z({"maszyny": [{"id": "f3", "rdzenie": 4, "ciezka": True}], "pomiar": [
        sys.executable, "-c", 'print(\'{"f3": {"stan": "running", "cpu": 5, "rdzenie": 4}}\')']})
    przenosne = M._obok("przenosne")
    prawdziwy, wyniki = przenosne.zamek, []

    def zamek(plik, *a, **kw):
        if not wyniki:
            wyniki.append("")
            wyniki[0] = M.zapytaj(tmp_path, konf, M.Prosba(kto="a", rdzenie=2)).wynik
        return prawdziwy(plik, *a, **kw)
    monkeypatch.setattr(przenosne, "zamek", zamek)
    odp = M.zapytaj(tmp_path, konf, M.Prosba(kto="b", rdzenie=2))
    assert (wyniki, odp.wynik, odp.maszyna and odp.maszyna.id) == (["wolne"], "idz", "f3")
    assert [(r["kto"], r["maszyna"]) for r in M.rezerwacje(tmp_path, time.time())] == [("a", "serwer"), ("b", "f3")]


def test_stary_pomiar_maszyny_nie_mowi_o_teraz(tmp_path):
    """O 10:00 maszyna była pełna albo wolna, potem nikt jej nie mierzył: o 10:30 nie wiadomo, jaka jest."""
    konf = M.Konfiguracja.z({"maszyny": [{"id": "a", "rdzenie": 4, "ciezka": True}], "pomiar": ["x"]})
    for cpu in (90, 2):
        M.zapisz(tmp_path / M.PLIK_ZDALNYCH, {"at": T, "maszyny": {"a": {"stan": "running", "cpu": cpu, "rdzenie": 4, "widziana": T}}})

        def po(s, k=konf):
            obraz = {"maszyny": []}
            M.doloz_zdalne(tmp_path, k, obraz, T + s)
            return obraz["maszyny"][0]
        assert po(60)["stan"] == ("pelna" if cpu == 90 else "wolna")
        assert (po(1800)["stan"], po(1800)["zajete"], po(1800)["pomiar_at"]) == ("nieznana", None, None)
    bez = M.Konfiguracja.z({"maszyny": [{"id": "a", "rdzenie": 4, "ciezka": True}]})
    assert po(1800, bez)["stan"] == "nieznana"


def test_milczaca_i_usunieta_maszyna_nie_zatrzymuje_pozostalych(tmp_path):
    """Polecenie pomiaru raz podaje obie maszyny, potem tylko drugą: druga ma świeże liczby, pierwsza ostatnie, a po
    MILCZY_S jest niedostępna. Maszyna zdjęta z listy znika."""
    odpowiedz = tmp_path / "odpowiedz.json"
    konf = M.Konfiguracja.z({"maszyny": [{"id": "a", "rdzenie": 4}, {"id": "b", "rdzenie": 4}, {"id": "c"}], "pomiar": [
        sys.executable, "-c", f"print(open({str(odpowiedz)!r}).read())"]})
    zegar = [1000.0]

    def mierz(d, k=konf):
        odpowiedz.write_text(json.dumps(d), encoding="utf-8")
        assert M.odswiez_zdalne(tmp_path, k, 45, zegar=lambda: zegar[0])
        obraz = {"maszyny": [], "prace": []}
        M.doloz_zdalne(tmp_path, k, obraz, zegar[0])
        return {m["id"]: m for m in obraz["maszyny"]}
    pelna = {"stan": "running", "cpu": 80, "rdzenie": 4}
    d = mierz({"a": pelna, "b": {**pelna, "cpu": 25}, "x": pelna})
    assert (d["a"]["stan"], d["b"]["stan"], d["b"]["zajete"], d["c"]["stan"]) == ("pelna", "wolna", 1.0, "nieznana")
    assert not M.odswiez_zdalne(tmp_path, konf, 45, zegar=lambda: zegar[0] + 44)        # świeży pomiar bez pytania
    zegar[0] += 60
    d = mierz({"b": pelna, "a": "nie odpowiada"})
    assert (d["a"]["stan"], d["a"]["pomiar_at"], d["b"]["stan"], d["b"]["pomiar_at"]) == ("pelna", 1000.0, "pelna", 1060.0)
    zegar[0] += M.MILCZY_S
    d = mierz({"b": {**pelna, "stan": "suspended"}})
    assert (d["a"]["stan"], d["b"]["stan"], d["c"]["stan"]) == ("niedostepna", "spi", "niedostepna")
    zegar[0] += 60
    assert set(mierz({"b": pelna}, M.Konfiguracja.z({"maszyny": [{"id": "b"}], "pomiar": list(konf.pomiar)}))) == {"b"}


@pytest.mark.parametrize("od_maszyny,od_zadania", [(T - 3, T - 3600), (T - 3600, T - 3)])
def test_pomiar_sprzed_nowej_pracy_nie_daje_wolnego_miejsca(tmp_path, od_maszyny, od_zadania):
    m = {"id": "flota-03", "kto": ["w:op/7"]}
    obraz = _serwer(zajete=4, prace=[{"id": "w:op/7", "od": od_zadania}], inne=[m])
    obraz["zajete_od"] = {"flota-03": od_maszyny}
    for at, cpu, stan, wynik in [(T - 5, 2, "nieznana", "czekaj"), (T - 2, 98, "pelna", "czekaj"), (T, 10, "wolna", "idz")]:
        z = {"stan": "running", "cpu": cpu, "at": at, "widziana": T}
        M.zapisz(tmp_path / M.PLIK_ZDALNYCH, {"maszyny": {"flota-03": z}})
        M.doloz_zdalne(tmp_path, KONF, obraz, T)
        assert m["stan"] == stan and _r(obraz, M.Prosba(rdzenie=2)).wynik == wynik
        assert m["kto"] == ["w:op/7"]


def test_przerwa_bez_pytan_nie_wlicza_sie_do_milczenia(tmp_path, monkeypatch):
    konf = M.Konfiguracja.z({"maszyny": [{"id": "a", "rdzenie": 4, "ciezka": True}], "pomiar": ["pomiar"]})
    odpowiedz = json.dumps({"a": {"stan": "running", "cpu": 10, "rdzenie": None, "at": None}})
    wyniki = iter([odpowiedz, "", "{}", "{}", odpowiedz, "{}"])
    monkeypatch.setattr(M, "_wyjscie", lambda argv, limit: next(wyniki))
    obraz = _serwer(zajete=4)

    def mierz(t):
        assert M.odswiez_zdalne(tmp_path, konf, 0, zegar=lambda: t)
        M.doloz_zdalne(tmp_path, konf, obraz, t)
        return obraz["maszyny"][1]

    a = mierz(T)
    assert (a["stan"], a["zajete"], a["pomiar_at"]) == ("wolna", 0.4, T)
    assert _r(obraz, M.Prosba(), konf=konf).wynik == "idz"
    start = T + 900
    assert mierz(start)["stan"] == "nieznana"
    assert a["pomiar_at"] is None and a["zajete"] is None
    assert _r(obraz, M.Prosba(), konf=konf, t=start).wynik == "czekaj"
    assert mierz(start + M.MILCZY_S - 1)["stan"] == "nieznana"
    koniec = start + M.MILCZY_S
    assert mierz(koniec)["stan"] == "niedostepna"
    assert mierz(koniec + 1)["stan"] == "wolna"
    assert mierz(koniec + 2)["pomiar_at"] == koniec + 1
    M.doloz_zdalne(tmp_path, konf, obraz, koniec + 1 + M.SWIEZE_ZDALNE_S)
    assert a["stan"] == "nieznana"


@pytest.mark.parametrize("odczyt", [{}, {"cpu": -1}, {"cpu": 0, "at": T - M.SWIEZE_ZDALNE_S}, {"cpu": 0, "at": T + 10},
                                    {"cpu": 0, "at": False}, {"cpu": 0, "rdzenie": "4"}, {"cpu": 0, "rdzenie": 0},
                                    {"cpu": 0, "at": None, "widziana": T - M.SWIEZE_ZDALNE_S},
                                    {"cpu": 0, "at": None, "widziana": None}, {"cpu": None, "rdzenie": None}])
def test_widoczna_maszyna_bez_wiarygodnego_cpu_nie_dostaje_pracy(tmp_path, odczyt):
    konf = M.Konfiguracja.z({"maszyny": [{"id": "a", "rdzenie": 4, "ciezka": True}], "pomiar": ["pomiar"]})
    maszyna = {"stan": "running", "widziana": T, **odczyt}
    M.zapisz(tmp_path / M.PLIK_ZDALNYCH, {"at": T, "maszyny": {"a": maszyna}})
    obraz = _serwer(zajete=4)
    M.doloz_zdalne(tmp_path, konf, obraz, T)
    assert _r(obraz, M.Prosba(rdzenie=2), konf=konf).wynik == "czekaj"


@pytest.mark.parametrize("pomiar", [[], [sys.executable, "-c", "print('{}')"],
    [sys.executable, "-c", """print('{"a":{"stan":"running","cpu":0}}'); raise SystemExit(1)"""]])
def test_nie_wysyla_na_maszyne_bez_pomiaru(tmp_path, pomiar):
    konf = M.Konfiguracja.z({"maszyny": [{"id": "a", "rdzenie": 4, "ciezka": True}], "pomiar": pomiar})
    M.zapisz(tmp_path / M.PLIK_OBRAZU, _serwer(zajete=4, inne=[{"id": "a", "stan": "wolna", "zajete": 0, "pomiar_at": T}]))
    assert M.zapytaj(tmp_path, konf, M.Prosba(), zegar=lambda: T).wynik == "czekaj"
    assert M.rezerwacje(tmp_path, T) == []


@pytest.mark.parametrize("stan,at", [("suspended", T - 300), ("paused", T + 1), ("stopped", T), ("running", "x")])
def test_martwy_lub_nieaktualny_stan_nie_daje_miejsca(tmp_path, stan, at):
    z = {"stan": stan, "cpu": 0, "widziana": T, "at": at}
    M.zapisz(tmp_path / M.PLIK_ZDALNYCH, {"at": T, "maszyny": {"flota-03": z}})
    obraz = _serwer(zajete=4)
    M.doloz_zdalne(tmp_path, KONF, obraz, T)
    assert _r(obraz, M.Prosba()).wynik == "czekaj"


@pytest.mark.parametrize("wiek", [-1, 300])
def test_rozstrzygniecie_sprawdza_wiek_takze_po_czekaniu_na_zamek(wiek):
    z = {"id": "flota-03", "stan": "wolna", "zajete": 0, "pomiar_at": T - wiek}
    assert _r(_serwer(zajete=4, inne=[z]), M.Prosba()).wynik == "czekaj"


@pytest.mark.posix_only
def test_zawieszony_pomiar_konczy_sie_razem_z_potomkami(tmp_path):
    znak = tmp_path / "pid"
    konf = M.Konfiguracja.z({"maszyny": [{"id": "a"}], "pomiar": ["sh", "-c", f"sleep 30 & echo $! > {znak}; wait"]})
    t0 = time.monotonic()
    assert M.odswiez_zdalne(tmp_path, konf, 0, limit=0.5)
    assert time.monotonic() - t0 < 5
    pid = int(znak.read_text())
    for _ in range(50):
        if M.start_procesu(pid) is None:
            return
        time.sleep(0.05)
    raise AssertionError("potomek pomiaru dalej działa")


def test_kto_pyta():
    obraz = {"prace": [{"id": "sesja:a", "klucze": ["sesja:b"], "nazwa": "jarvo"}]}
    sesje = {"op": {"panel": {"sesje": "~/sesje"}}, "zla": 3}
    dom = Path.home() if os.name == "nt" else Path("/d")
    env = {"HOME": str(dom), "PI_SESSION_FILE": str(dom / "sesje" / "s" / "Testy.jsonl")}
    assert M.pytajacy(env, sesje, obraz) == ("s:op/Testy", "Testy")
    assert M.pytajacy({"HERMES_SESSION_ID": "b"}, {}, obraz) == ("sesja:a", "jarvo")
    assert M.pytajacy({"HERMES_KANBAN_TASK": "t_1", "HERMES_SESSION_ID": "b"}, {}, obraz) == ("karta:t_1", "t_1")
    assert M.pytajacy({}, {}, obraz) == ("", "")


def test_kto_pyta_na_windowsie(monkeypatch):
    monkeypatch.setattr(M, "WINDOWS", True)
    monkeypatch.setattr(M.Path, "home", staticmethod(lambda: "C:\\Users\\jan"))
    plik = "c:\\Users\\Jan\\sesje\\s1\\Testy.jsonl"
    for katalog in ("~/sesje", "~\\sesje", "C:\\Users\\jan\\sesje\\", "C:/Users/jan/sesje"):
        # HOME z Git Basha (/c/Users/jan) nie jest ścieżką Windowsa
        assert M.pytajacy({"HOME": "/c/Users/jan", "PI_SESSION_FILE": plik}, {"op": {"panel": {"sesje": katalog}}}, {}) == \
            ("s:op/Testy", "Testy"), katalog
    assert M.pytajacy({"PI_SESSION_FILE": plik}, {"op": {"panel": {"sesje": "~/inne"}}}, {}) == ("", "")


def test_zdania_w_obu_jezykach():
    odp = _r(_obraz(), M.Prosba(rdzenie=2))
    od = time.strftime("%H:%M", time.localtime(T - 600))
    assert M.zdanie(odp, teraz=T) == f"Serwer zajęty: HarnessPi (egzamin), 1,3 rdzenia, od {od}. Idź na flota-03: zapas-mocy 03"
    assert M.zdanie(odp, en=True, teraz=T) == \
        f"The server is busy: HarnessPi (egzamin), 1.3 cores, since {od}. Go to flota-03: zapas-mocy 03"
    assert M.zdanie(M.Odpowiedz("wolne", wolne=2.25), en=True) == "Free: go ahead on the server (free cores: 2.2)."
    assert M.zdanie(M.Odpowiedz("czekaj")).startswith("Serwer zajęty. Wolnej maszyny teraz nie ma")


# ------------------------------------------------------------------------------------------------ polecenie

@pytest.fixture
def instalacja(tmp_path):
    stan = tmp_path / "dane" / "jarvo" / "state"
    env = {k: v for k, v in os.environ.items() if k not in ("PI_SESSION_FILE", "HERMES_SESSION_ID", "HERMES_KANBAN_TASK")}
    env.update(JARVO_ROOT=str(tmp_path), HOME=str(tmp_path), PYTHONPATH=str(REPO), PYTHONUTF8="1")

    def jarvo(*argi, **kw):
        return subprocess.run([sys.executable, "-m", "jarvo", "flota", "miejsce", *argi], env=env, cwd=tmp_path,
                              capture_output=True, text=True, encoding="utf-8", timeout=60, **kw)
    return types.SimpleNamespace(stan=stan, jarvo=jarvo, tmp=tmp_path)


def test_polecenie_rusza_z_miejscem_i_oddaje_swoj_kod(instalacja):
    i = instalacja
    _panel(i.stan)
    r = i.jarvo("--rdzenie", "2", "--opis", "testy", "--", sys.executable, "-c",
                "import sys; print(sys.argv[1:]); sys.exit(3)", "--", "-q")
    assert (r.returncode, r.stdout.strip()) == (3, "['--', '-q']"), r.stderr
    assert r.stderr.startswith("Wolne: ruszaj")                     # odpowiedź nie miesza się z wyjściem polecenia
    assert M.rezerwacje(i.stan, time.time()) == []                    # koniec polecenia oddaje miejsce
    r = i.jarvo("--json", "--opis", "samo pytanie")
    assert r.returncode == 0 and json.loads(r.stdout)["wynik"] == "wolne"
    assert M.czytaj(i.stan / M.PLIK_REZERWACJI)["lista"][0]["opis"] == "samo pytanie"


def test_zajety_serwer_nie_uruchamia_polecenia(instalacja):
    i = instalacja
    _panel(i.stan, zajete=3.9, prace=[{"id": "s:op/X", "nazwa": "X", "rodzaj": "podagent", "cpu": 3.0}])
    slad = i.tmp / "slad"
    r = i.jarvo("--", sys.executable, "-c", f"open({str(slad)!r}, 'w')")
    assert r.returncode == M.KOD_ZAJETE and "Serwer zajęty: X, 3,0 rdzenia" in r.stdout and not slad.exists()
    user = i.tmp / "dane" / "jarvo" / "knowledge" / "user"
    user.mkdir(parents=True)
    (user / "USER.md").write_text("- Język: angielski: pisz do mnie po angielsku\n", encoding="utf-8")
    assert "The server is busy: X, 3.0 cores" in i.jarvo().stdout


def test_zle_argumenty_i_brak_programu(instalacja):
    i = instalacja
    _panel(i.stan)
    assert i.jarvo("--rdzenie", "0").returncode == 2
    assert i.jarvo("--minut", "nan").returncode == 2
    r = i.jarvo("--", "nie-ma-takiego-programu")
    assert r.returncode == 127 and "Nie ma takiego programu" in r.stderr
    assert M.rezerwacje(i.stan, time.time()) == []


def test_czekanie_dostaje_miejsce_gdy_sie_zwolni(tmp_path):
    from jarvo import cli, os_floty_cli
    u = types.SimpleNamespace(jarvo_dane=tmp_path)
    _panel(tmp_path / "state", zajete=3.9)
    a = cli._parser().parse_args(["flota", "miejsce", "--czekaj", "5"])
    sny = []

    def spij(s):
        sny.append(s)
        _panel(tmp_path / "state")
    assert os_floty_cli.polecenie_miejsce(u, a, types.SimpleNamespace(env={}), spij=spij) == 0
    assert sny == [os_floty_cli.CO_ILE_S]
