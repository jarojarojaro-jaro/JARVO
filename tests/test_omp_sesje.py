"""hq/plugin/omp_sesje.py: wpisy z sesje.json, bezpieczne ścieżki, skrzynka (idempotencja), stan, przebieg, ogon."""
from __future__ import annotations

import json
import os
import subprocess
import sys
import time

import pytest

import atrapa_omp
from conftest import load_script

pytestmark = pytest.mark.skipif(os.name == "nt", reason="sesje omp z blokadą: Linux i macOS")
om = load_script("hq/plugin/omp_sesje.py", "jarvo_omp_sesje")
fcntl = pytest.importorskip("fcntl")


def konfig(dom, **panel):
    return {"nazwa": "Kernel", "skrzynka": str(dom / "k" / "skrzynka"), "czat": "-1001", "watek": "7",
            "panel": {"zaplecze": "omp", "sesje": str(dom / "k" / "sesje"), "sesja": "01a13b13-14db", "cwd": str(dom),
                      "omp_arg": ["--no-context-files", "--append-system-prompt", "~/k/system.md"], "kolejnosc": 2,
                      **panel}}


@pytest.fixture
def w(tmp_path, monkeypatch):
    monkeypatch.setenv("ATRAPA_OMP", str(tmp_path / "atrapa"))
    monkeypatch.setenv("JARVO_OMP", str(atrapa_omp.zrob(tmp_path / "atrapa")))
    om._dzierzawy.clear()
    wpis = om.wpis_z("gpu", konfig(tmp_path), tmp_path)
    (tmp_path / "k" / "sesje").mkdir(parents=True)
    wpis.katalogi()
    return wpis


def _pytan_o_dzierzawe(tmp_path) -> int:
    return sum(1 for l in (tmp_path / "atrapa" / "argv.jsonl").read_text().splitlines()
               if json.loads(l)[:2] == ["session", "lease"])


def test_wolna_sesja_nie_uruchamia_omp_co_runde(w, tmp_path, monkeypatch):
    """13.12 panel w spoczynku uruchamiał `omp session lease` 15 razy w 40 s (ok. 20% rdzenia): każda runda stanów
    pytała o każdą wolną sesję od nowa. Odpowiedź „nikt nie trzyma” żyje, póki plik sesji stoi; zmiana pliku, upływ
    DZIERZAWA_WOLNA_S i pytanie skrzynki przed turą (bez pamięci) pytają od nowa, a trzymana sesja co DZIERZAWA_S."""
    zegar = [1000.0]
    monkeypatch.setattr(om.time, "monotonic", lambda: zegar[0])
    plik = tmp_path / "k" / "sesje" / f"2026_{w.sesja}.jsonl"
    plik.write_text("{}\n")
    for _ in range(10):                                       # dziesięć rund stanów co 2 s
        assert om.stan(w)["stan"] == "wolny"
        zegar[0] += 2.0
    assert _pytan_o_dzierzawe(tmp_path) == 1
    (tmp_path / "atrapa" / "held.json").write_text(json.dumps([w.sesja]))
    assert om.stan(w)["stan"] == "wolny"                      # plik sesji stoi: odpowiedź z pamięci
    plik.write_text("{}\n{}\n")                               # omp w terminalu dopisał krok
    assert om.stan(w)["stan"] == "terminal" and _pytan_o_dzierzawe(tmp_path) == 2
    zegar[0] += 1.0
    assert om.stan(w)["stan"] == "terminal" and _pytan_o_dzierzawe(tmp_path) == 2      # trzymana: pamięć DZIERZAWA_S
    (tmp_path / "atrapa" / "held.json").write_text("[]")
    zegar[0] += om.DZIERZAWA_S
    assert om.stan(w)["stan"] == "wolny" and _pytan_o_dzierzawe(tmp_path) == 3         # koniec terminala widać od razu
    zegar[0] += om.DZIERZAWA_WOLNA_S
    assert om.stan(w)["stan"] == "wolny" and _pytan_o_dzierzawe(tmp_path) == 4         # po czasie pytanie od nowa
    assert om.dzierzawa(w) is False and _pytan_o_dzierzawe(tmp_path) == 5              # skrzynka: zawsze świeże



def test_wpisy_z_konfiguracji(tmp_path):
    k = tmp_path / "jarvo" / "konfig"
    k.mkdir(parents=True)
    zly = konfig(tmp_path)
    zly["skrzynka"] = "/etc/skrzynka"
    (tmp_path / "zewn").mkdir()
    (tmp_path / "link").symlink_to("/tmp")
    dow = konfig(tmp_path)
    dow["panel"]["sesje"] = str(tmp_path / "link" / "sesje")
    (k / "sesje.json").write_text(json.dumps({
        "GPU": konfig(tmp_path), "op": konfig(tmp_path, kolejnosc=0, potwierdzenia=True), "zly": zly, "dow": dow,
        "dev": {"nazwa": "Jarodev", "profil": "jarvo-jarodev"}, "stary": {"nazwa": "X", "skrzynka": "~/x"}}))
    wp = om.wpisy(tmp_path, tmp_path)
    assert sorted(wp) == ["dow", "gpu", "op", "zly"]
    assert wp["zly"].blad == wp["dow"].blad == "niebezpieczna ścieżka"
    assert wp["gpu"].omp_arg[-1] == os.path.expanduser("~/k/system.md")
    lista = om.rozmowcy(tmp_path, tmp_path)
    assert [r["klucz"] for r in lista] == ["op", "dow", "gpu", "zly"] and lista[0]["potwierdzenia"] is True
    assert om.stan(wp["zly"])["stan"] == "offline"


def test_wyslij_idempotentnie_i_przebieg(w):
    r1 = om.wyslij(w, "zrób test", "k1", media=["/x/a.png"])
    r2 = om.wyslij(w, "zrób test", "k1")
    assert r1["nowy"] and not r2["nowy"] and r1["plik"] == r2["plik"]
    d = json.loads((w.nowe / "panel-k1.json").read_text())
    assert d["zrodlo"] == "panel" and d["klucz"] == "k1" and d["media"] == ["/x/a.png"]
    assert om.przebieg(w, "k1")["stan"] == "kolejka"
    (w.nowe / "panel-k1.json").replace(w.zrobione / "panel-k1.json")
    om.zapisz_atomowo(w.zrobione / "panel-k1.json", {**d, "odpowiedz": "ok", "tura": "20261117-120000-abcdef"})
    assert om.wyslij(w, "zrób test", "k1")["nowy"] is False
    p = om.przebieg(w, "k1")
    assert p["stan"] == "gotowe" and p["odpowiedz"] == "ok"
    with pytest.raises(ValueError):
        om.wyslij(w, "x", "../zly")


def test_stan(w, tmp_path, monkeypatch):
    assert om.stan(w)["stan"] == "wolny"
    om.wyslij(w, "a", "k1")
    s = om.stan(w)
    # wolna sesja, świeża wiadomość: start tury, nie kolejka (1.12: „1 w kolejce” przez dwie sekundy)
    assert s["stan"] == "pracuje" and s["powod"] == "start" and s["czeka"] == 1
    assert om.przebieg(w, "k1")["start"] is True
    stary = time.time() - om.START_S - 5
    os.utime(w.nowe / "panel-k1.json", (stary, stary))
    s = om.stan(w)
    assert s["stan"] == "kolejka" and s["czeka"] == 1      # skrzynka jej nie bierze: dopiero wtedy kolejka
    assert om.przebieg(w, "k1")["start"] is False
    with w.blokada.open("a") as f:
        fcntl.flock(f, fcntl.LOCK_EX)
        assert om.stan(w)["stan"] == "terminal"           # blokada bez zapisu skrzynki = terminal
        assert om.przebieg(w, "k1")["terminal"] is True
        om.zapisz_stan(w, skrzynka={"pid": os.getpid(), "od": time.time()})
        assert om.stan(w)["stan"] == "pracuje"           # skrzynka bierze wiadomość, procesu RPC jeszcze nie ma
        om.zapisz_stan(w, skrzynka=None)
    (tmp_path / "atrapa" / "held.json").write_text(json.dumps([w.sesja]))
    om._dzierzawy.clear()
    assert om.stan(w)["stan"] == "terminal"
    om.zapisz_stan(w, tura={"id": "20261117-120000-abcdef", "pid": os.getpid(), "start": time.time(), "klucze": ["k1"]})
    assert om.stan(w)["stan"] == "pracuje"
    assert om.przebieg(w, "k1") == {"stan": "pracuje", "terminal": False, "tura": "20261117-120000-abcdef",
                                    "odpowiedz": None, "blad": None}
    monkeypatch.delenv("JARVO_OMP")
    monkeypatch.setenv("PATH", str(tmp_path / "pusto"))
    monkeypatch.setenv("HOME", str(tmp_path))    # bez zapasu ~/.local/bin/omp
    s = om.stan(w)
    assert s["stan"] == "offline" and s["powod"] == "brak programu omp"


def _tmux(tmp_path, monkeypatch, podlaczone: int):
    """Atrapa `tmux list-panes`: jeden panel z tym procesem testu i `podlaczone` ekranami."""
    kat = tmp_path / "bin"
    kat.mkdir(exist_ok=True)
    (kat / "tmux").write_text(f"#!/bin/sh\necho '{os.getppid()} 9'\necho '{os.getpid()} {podlaczone}'\n")
    (kat / "tmux").chmod(0o755)
    monkeypatch.setenv("PATH", f"{kat}{os.pathsep}{os.environ.get('PATH', '')}")


def test_terminal_w_tle_jest_wolny_dla_panelu(w, tmp_path, monkeypatch):
    """28.11: właściciel wyszedł z terminala (tmux w tle), a panel dalej pokazywał „terminal”."""
    om.zapisz_stan(w, terminal={"pid": os.getpid(), "omp": 0, "od": time.time()})
    sesja = w.sesje / f"2026-11-28T15-00-00-000Z_{w.sesja}-0000.jsonl"
    sesja.write_text("{}\n")
    stary = time.time() - om.W_TLE_S - 5
    os.utime(sesja, (stary, stary))
    with w.blokada.open("a") as f:
        fcntl.flock(f, fcntl.LOCK_EX)
        _tmux(tmp_path, monkeypatch, podlaczone=1)
        assert om.terminal_w_tle(os.getpid()) is False and om.stan(w)["stan"] == "terminal"
        _tmux(tmp_path, monkeypatch, podlaczone=0)
        assert om.terminal_w_tle(os.getpid()) is True
        assert om.stan(w)["stan"] == "wolny" and om.stan(w)["powod"] == "terminal w tle"
        om.wyslij(w, "a", "k1")
        assert om.stan(w)["stan"] == "pracuje"
        sesja.write_text("{}\n{}\n")                       # omp w tle jeszcze pracuje: nie przerywać
        s = om.stan(w)
        assert s["stan"] == "terminal" and s["powod"] == "terminal w tle, pracuje"


def test_ogon_tylko_pelne_linie(w):
    plik = w.tura / "20261117-120000-abcdef.jsonl"
    plik.write_text('{"typ": "delta", "tekst": "Ala"}\n{"typ": "narzedzie", "nazwa": "bash", "intencja": "x"}\n{"typ": "del')
    z, od = om.ogon(w, "20261117-120000-abcdef")
    assert [e["typ"] for e in z] == ["delta", "narzedzie"]
    with plik.open("a") as f:
        f.write('ta", "tekst": " ma"}\n')
    z, od2 = om.ogon(w, "20261117-120000-abcdef", od)
    assert z == [{"typ": "delta", "tekst": " ma"}] and od2 == plik.stat().st_size
    assert om.ogon(w, "../../etc/passwd") == ([], 0)


def test_python_narzedzi_przezywa_aktualizacje(tmp_path):
    """20.11: `pobierz_linki` w sesje.json wskazywał `venvs/narzedzia-bcc37257827c/bin/python`, który aktualizacja
    usunęła, więc Kernel dostał zamiast treści linku „No such file or directory”."""
    venvs = tmp_path / "venvs"
    stary = f"{venvs}/narzedzia-bcc37257827c/bin/python"
    nowy = venvs / "narzedzia-7a424e7199dd" / "bin" / "python"
    nowy.parent.mkdir(parents=True)
    nowy.write_text("")
    assert om._program_narzedzi(stary) == str(nowy)                      # bez stałej ścieżki: obecny venv
    (venvs / "narzedzia").symlink_to(venvs / "narzedzia-7a424e7199dd")
    assert om._program_narzedzi(stary) == f"{venvs}/narzedzia/bin/python"   # z dowiązaniem instalatora: stała
    assert om._program_narzedzi(str(nowy)) == str(nowy)                  # istniejący plik zostaje
    assert om._program_narzedzi("/inne/skrypt.py") == "/inne/skrypt.py"


def test_zatrzymaj_tylko_omp_wpisu(w, tmp_path):
    obcy = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(30)"])
    try:
        om.zapisz_stan(w, tura={"id": "t", "pid": obcy.pid, "klucze": ["k1"]})
        assert om.zatrzymaj(w, "k1") is False and obcy.poll() is None
    finally:
        obcy.kill()
        obcy.wait()
    nasz = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(30)", "omp", "--session-dir", str(w.sesje)])
    try:
        # Popen wraca przed exec dziecka: do tego czasu /proc/<pid>/cmdline to jeszcze pytest (InstaBox -n 4, 20.11)
        koniec = time.time() + 10
        while not om.proces_tury(w, nasz.pid) and time.time() < koniec:
            time.sleep(0.01)
        om.zapisz_stan(w, tura={"id": "t", "pid": nasz.pid, "klucze": ["k2", "k3"]})
        assert not om.zatrzymaj(w, "k1") and nasz.poll() is None
        assert not (w.skrzynka / om.PLIK_ZATRZYMAJ).exists()
        assert om.zatrzymaj(w, "k3") is True
        assert nasz.wait(timeout=10) != 0
    finally:
        nasz.kill()


def test_wlasna_komenda_wpisu_dziala_od_razu_takze_w_trakcie_tury(tmp_path, monkeypatch):
    """30.11 właściciel nie widział, co Operator ma w kolejce, dopóki ten nie skończył tury. `panel.komendy`: panel
    uruchamia polecenie wpisu sam i od razu daje wynik; skrzynka i omp nie biorą w tym udziału, a nazwa wbudowanej
    komendy (`compact`, `compress`) ani zła nazwa nie przejdzie."""
    monkeypatch.setenv("ATRAPA_OMP", str(tmp_path / "atrapa"))
    monkeypatch.setenv("JARVO_OMP", str(atrapa_omp.zrob(tmp_path / "atrapa")))
    polecenie = [sys.executable, "-c", "print('Otwarte polecenia: 2\\n- 4 · telegram\\n- 17 · math')"]
    wpis = om.wpis_z("op", konfig(tmp_path, komendy={
        "Kolejka": {"opis": "Otwarte polecenia właściciela", "polecenie": polecenie},
        "compress": {"polecenie": polecenie}, "zła nazwa": {"polecenie": polecenie}, "pusta": {"polecenie": []}}), tmp_path)
    (tmp_path / "k" / "sesje").mkdir(parents=True)
    wpis.katalogi()
    assert [c["nazwa"] for c in om.komendy_omp(wpis)] == ["compact", "kolejka"]
    om.zapisz_stan(wpis, tura={"id": "t", "pid": os.getpid(), "start": time.time(), "klucze": []})   # tura trwa
    r = om.komenda(wpis, "/kolejka", "rm -rf /", "k1")
    assert r["nowy"] and om.komendy_czekajace(wpis) == []
    assert om.wynik_komendy(wpis, "k1") == {**om.wynik_komendy(wpis, "k1"), "stan": "gotowe",
                                            "wynik": "Otwarte polecenia: 2\n- 4 · telegram\n- 17 · math"}
    with pytest.raises(ValueError):
        om.komenda(om.wpis_z("gpu", konfig(tmp_path), tmp_path), "kolejka", "", "k2")



def test_plik_sesji_tylko_jednoznaczny_prefiks(w):
    (w.sesje / f"2026_obcy-{w.sesja}.jsonl").touch()
    assert om.plik_sesji(w) is None
    pierwszy = w.sesje / f"2026_{w.sesja}-a.jsonl"
    pierwszy.touch()
    assert om.plik_sesji(w) == pierwszy
    (w.sesje / f"2027_{w.sesja}-b.jsonl").touch()
    assert om.plik_sesji(w) is None
    nasz = w.sesje / f"2025_{w.sesja}.jsonl"
    nasz.touch()
    assert om.plik_sesji(w) == nasz


def test_praca_w_tle_to_nie_wolny(w):
    """Czujka testów albo wgrania sesji (`<skrzynka>/w-tle/<pid>.json`) daje stan „czeka w tle” z opisem; martwy
    proces znika i sesja wraca do „wolny” (7.12 właściciel: „nie jesteś wolny, tylko czekasz”)."""
    k = w.skrzynka / "w-tle"
    k.mkdir()
    (k / f"{os.getpid()}.json").write_text(json.dumps({"pid": os.getpid(), "opis": "wgranie 177 po testach", "od": 1}))
    s = om.stan(w)
    assert s["stan"] == "w_tle" and s["powod"] == "wgranie 177 po testach"
    p = subprocess.Popen([sys.executable, "-c", "pass"])
    p.wait()
    (k / f"{os.getpid()}.json").write_text(json.dumps({"pid": p.pid, "opis": "x"}))
    assert om.stan(w)["stan"] == "wolny" and not list(k.iterdir())
    # wpis bez prawdziwego PID-u (14.12: wpis z PID-em 0 trzymał „czeka w tle” przez 8 godzin) też znika
    for zly in (0, -1, None, ""):
        (k / "0.json").write_text(json.dumps({"pid": zly, "opis": "x"}))
        assert om.stan(w)["stan"] == "wolny" and not list(k.iterdir())
