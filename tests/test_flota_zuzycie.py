"""Pomiar zużycia (hq/plugin/flota_zuzycie.py): czyj jest proces i czy suma zgadza się z systemem. Drzewo grup i /proc
w tmp daje dokładne liczby; ostatni test mierzy prawdziwe procesy, gdy system ma cgroup v2 użytkownika."""
from __future__ import annotations

import os
import subprocess
import sys
import time

import pytest
from conftest import load_script

Z = load_script("hq/plugin/flota_zuzycie.py", "jarvo_test_flota_zuzycie")
pytestmark = pytest.mark.linux_only


def test_plik_sesji_daje_sesje_i_podagenta():
    sesje = {"op": "/d/sesje/-tmp/"}
    assert Z.z_pliku_sesji("/d/sesje/-tmp/2026_a.jsonl", sesje) == "s:op"
    assert Z.z_pliku_sesji("/d/sesje/-tmp/2026_a/Render.jsonl", sesje) == "s:op/Render"
    assert Z.z_pliku_sesji("/d/sesje/-tmp/2026_a/Render/Pod.jsonl", sesje) == "s:op/Render"
    assert Z.z_pliku_sesji("/d/sesje/-tmpx/2026_a.jsonl", sesje) is None


@pytest.mark.parametrize("polecenie,tunel", [
    ("ssh -N host", True), ("ssh -fN -L 8080:127.0.0.1:8080 flota-02", True), ("ssh -NT flota-02", True),
    ("/usr/bin/ssh -L 1:h:1 -p22 -o A=B -fNT flota-02", True), ("autossh -M 0 -N flota-02", True), ("ssh -W h:22 skok", True),
    ("ssh flota-02 pytest -N", False), ("ssh -o ProxyCommand=N -i -N flota-02 make", False), ("ssh flota-02", False),
    ("grep -N ssh", False)])
def test_tunel_to_nie_praca_a_flaga_zdalnego_polecenia_to_nie_tunel(polecenie, tunel):
    assert Z.tunel_ssh(polecenie.split()) is tunel
    assert Z.tunel_ssh(["bash", "-c", "exec " + polecenie]) is tunel


def test_stat_z_nawiasem_i_skrot_polecenia():
    t = "42 (a) b (c) S 7 1 1 0 -1 4 0 0 0 0 11 22 33 44 20 0 1 0 987 0 0"
    assert Z.stat_procesu(t) == ("a) b (c", 7, 33, 77, 987)
    assert Z.stat_procesu("") is None
    assert Z.skrot_polecenia(["/usr/bin/python3", "-u", "/home/x/render.py", "a"]) == "render.py a"
    assert Z.skrot_polecenia(["/bin/bash", "-c", "cargo test -p x"]) == "cargo test -p x"
    assert Z.skrot_polecenia(["bash"]) == "bash"


class System:
    """Komputer w tmp: grupy z licznikami i procesy z czasem, rodzicem, poleceniem i otoczeniem."""

    def __init__(self, tmp, monkeypatch):
        self.cg, self.proc = tmp / "cg", tmp / "proc"
        self.uzytkownik = self.cg / "user.slice" / f"user-{os.getuid()}.slice"
        self.us = {}
        self.czas = 100.0
        self.takty = [0] * 8
        self.takt = os.sysconf("SC_CLK_TCK")
        (self.proc / "self").mkdir(parents=True)
        (self.proc / "self" / "cgroup").write_text("0::/user.slice/x/jarvo.service\n")
        (self.proc / "meminfo").write_text("MemTotal: 1000 kB\nMemFree: 1 kB\nMemAvailable: 400 kB\n")
        monkeypatch.setattr(Z.time, "monotonic", lambda: self.czas)
        self.grupa(self.cg)
        self.grupa(self.uzytkownik)
        self.zegar()

    def zegar(self, zajete=0.0, wolne=0.0, zabrane=0.0):
        for i, s in ((0, zajete), (3, wolne), (7, zabrane)):
            self.takty[i] += int(s * self.takt)
        linia = " ".join(map(str, self.takty))
        (self.proc / "stat").write_text(f"cpu  {linia}\n" + "".join(f"cpu{i} {linia}\n" for i in range(4)))

    def grupa(self, g, sekundy=0.0, pidy=()):
        g.mkdir(parents=True, exist_ok=True)
        self.us[g] = self.us.get(g, 0) + int(sekundy * 1e6)
        (g / "cpu.stat").write_text(f"usage_usec {self.us[g]}\nuser_usec 0\n")
        (g / "cgroup.procs").write_text("".join(f"{p}\n" for p in pidy))

    def proces(self, pid, rodzic, czas=0.0, argi=("x",), env=None, dzieci=0.0, nazwa="x"):
        k = self.proc / str(pid)
        k.mkdir(exist_ok=True)
        t, d = int(czas * self.takt), int(dzieci * self.takt)
        (k / "stat").write_text(f"{pid} ({nazwa}) S {rodzic} 1 1 0 -1 4 0 0 0 0 {t} 0 {d} 0 20 0 1 0 {pid} 0 0")
        (k / "statm").write_text("100 50 10 0 0 0 0")
        (k / "cmdline").write_text("\0".join(argi) + "\0")
        (k / "environ").write_bytes("\0".join(f"{a}={b}" for a, b in (env or {}).items()).encode())


@pytest.fixture
def system(tmp_path, monkeypatch):
    return System(tmp_path, monkeypatch)


def test_winny_jest_ten_kto_bierze_procesor_a_suma_zgadza_sie(system):
    """Podagent, zadanie, zgłoszona praca i usługa w swoich grupach; krótkie polecenia i skończona grupa nie giną."""
    s = system
    omp, zad, usl, tlo = (s.uzytkownik / x for x in ("jarvo-sesja@op.service", "hermes-worker-kanban-t_0a-run-3.scope",
                                                    "radio.service", "budowa.scope"))
    s.grupa(omp, pidy=(10, 11, 12))
    s.grupa(zad, pidy=(20,))
    s.grupa(usl, pidy=(30,))
    s.grupa(tlo, pidy=(40,))
    s.proces(10, 1, argi=("omp", "--session-dir", "/d/s"), env={"PI_SESSION_FILE": "/d/s/a/Zly.jsonl"})
    s.proces(11, 10, argi=("bash", "-c", "render.py"), env={"PI_SESSION_FILE": "/d/s/a/Render.jsonl", "API_KEY": "tajne"})
    s.proces(12, 10, argi=("ssh", "flota-02", "make"), env={"PI_SESSION_FILE": "/d/s/a/Testy.jsonl"})
    s.proces(20, 1)
    s.proces(30, 1)
    s.proces(40, 1)
    p = Z.Pomiar.nowy(cgroup=s.cg, proc=s.proc)
    r = Z.Reguly(sesje={"op": "/d/s"}, jednostki={"budowa.scope": "w:op/40"}, zdalne={"f2": ("flota-02",)})
    assert p.zmierz(r) is None
    # 10 s: Render 5 s własnych i 5 s w krótkich dzieciach, Testy 2 s, zadanie 4 s, radio 1 s, budowa 3 s, system 2 s
    s.czas += 10
    s.zegar(zajete=22, wolne=16, zabrane=2)
    s.grupa(omp, 12, (10, 11, 12))
    s.grupa(zad, 4, (20,))
    s.grupa(usl, 1, (30,))
    s.grupa(tlo, 3)                                   # budowa skończyła się między pomiarami
    s.proces(11, 10, 5, ("bash", "-c", "render.py"), dzieci=5)
    s.proces(12, 10, 2, ("ssh", "flota-02", "make"))
    s.proces(20, 1, 4)
    s.proces(30, 1, 1)
    s.grupa(s.uzytkownik, 20)
    s.grupa(s.cg, 22)
    o = p.zmierz(r)
    cpu = {k: round(z.cpu, 2) for k, z in o.prace.items()}
    assert cpu == {"s:op/Render": 1.0, "s:op/Testy": 0.2, "s:op": 0.0, "karta:t_0a": 0.4, "j:radio.service": 0.1,
                   "w:op/40": 0.3, "system": 0.2}
    assert sum(cpu.values()) == pytest.approx(o.zajete, abs=0.02)
    assert (o.rdzenie, round(o.zajete, 2), round(o.zabrane, 2)) == (4, 2.2, 0.2)
    assert o.prace["s:op/Testy"].zdalne == {"f2"} and o.prace["s:op/Render"].zdalne == set()
    assert o.prace["s:op/Render"].procesy[0]["polecenie"] == "render.py"
    assert "tajne" not in repr(o) and "tajne" not in repr(vars(p))
    assert (o.pamiec_razem, o.pamiec_zajeta) == (1000 << 10, 600 << 10)

    # grupa znika: jej ostatni czas zostaje w grupie nadrzędnej i idzie na jej konto, a nie „nie wiadomo czyje”
    for f in ("cpu.stat", "cgroup.procs"):
        (tlo / f).unlink()
    tlo.rmdir()
    s.czas += 10
    s.zegar(zajete=4, wolne=36)
    s.grupa(s.uzytkownik, 4)
    s.grupa(s.cg, 4)
    o = p.zmierz(r)
    assert o.prace["w:op/40"].cpu > 0.3 and Z.KROTKIE not in o.prace


@pytest.mark.parametrize("cofniety", [False, True])
def test_zatrzymany_lub_cofniety_licznik_nie_oznacza_wolnego_cpu(system, cofniety):
    p = Z.Pomiar.nowy(cgroup=system.cg, proc=system.proc)
    r = Z.Reguly()
    p.zmierz(r)
    system.czas += 1
    system.zegar(wolne=4)
    assert p.zmierz(r).zajete == 0
    system.czas += 1
    if cofniety:
        system.zegar(wolne=-4)
    assert p.zmierz(r) is None
    system.czas += 1
    system.zegar(zajete=3, zabrane=1)
    o = p.zmierz(r)
    assert (o.zajete, o.zabrane) == (3, 1)


def test_usunieta_maszyna_nie_zatrzymuje_pomiaru(system):
    """Zmiana listy maszyn w trakcie pracy: proces usuniętej maszyny liczy się dalej, tylko bez niej."""
    s = system
    g = s.uzytkownik / "a.scope"
    s.grupa(g, pidy=(10, 11))
    s.proces(10, 1, argi=("ssh", "pierwsza"))
    s.proces(11, 1, argi=("ssh", "druga"))
    p = Z.Pomiar.nowy(cgroup=s.cg, proc=s.proc)
    p.zmierz(Z.Reguly(zdalne={"a": ("pierwsza",), "b": ("druga",)}))
    s.czas += 10
    s.zegar(zajete=1, wolne=39)
    o = p.zmierz(Z.Reguly(zdalne={"a": ("pierwsza",)}))
    assert o.prace["j:a.scope"].zdalne == {"a"} and len(o.prace["j:a.scope"].procesy) == 2


def test_bez_licznikow_grup_nie_ma_pomiaru(tmp_path):
    assert Z.Pomiar.nowy(cgroup=tmp_path, proc=tmp_path) is None


def test_prawdziwe_procesy_ida_do_podagenta():
    """Dwie jednakowe pętle dwóch podagentów na tym komputerze: zużycie idzie po właścicielu, nie po nazwie programu."""
    p = Z.Pomiar.nowy()
    if p is None:
        pytest.skip("bez cgroup v2")
    r = Z.Reguly(sesje={"op": "/x/sesje"})
    petle = [subprocess.Popen([sys.executable, "-c", "while True: pass"],
                              env={**os.environ, "PI_SESSION_FILE": f"/x/sesje/s1/{n}.jsonl"}) for n in ("Render", "Testy")]
    try:
        assert p.zmierz(r) is None
        time.sleep(1.5)
        o = p.zmierz(r)
    finally:
        for x in petle:
            x.kill()
            x.wait()
    if not any(x.pid in p.procesy for x in petle):
        pytest.skip("procesy testu poza drzewem użytkownika")
    assert o.prace["s:op/Render"].cpu > 0.05 and o.prace["s:op/Testy"].cpu > 0.05
