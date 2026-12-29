"""Programy uruchamiane przez instalację, aktualizację i odinstalowanie (jarvo/proces.py): Ctrl+C, SIGTERM i limit czasu
kończą program razem z potomkami, także uparty i taki, który dopiero startuje. Próby na prawdziwych procesach."""
from __future__ import annotations

import os
import signal
import subprocess
import sys
import threading
import time
from pathlib import Path

import pytest

from jarvo import angielski, odinstalowanie, proces

REPO = Path(__file__).resolve().parents[1]
POSIX = pytest.mark.skipif(os.name == "nt", reason="sygnały POSIX")
# program z potomkiem; oba zapisują co 50 ms, więc widać, czy jeszcze żyją. „uparty” nie słucha SIGTERM,
# „uparty-potomek” słucha, ale jego potomek nie, „lider-konczy” kończy się zaraz po starcie potomka
DRZEWO = """
import subprocess, sys, time
from pathlib import Path
kat, uparty = Path(sys.argv[1]), sys.argv[2] == "uparty"
if uparty or (sys.argv[2] == "uparty-potomek" and len(sys.argv) > 3):
    import signal
    signal.signal(signal.SIGTERM, signal.SIG_IGN)
if len(sys.argv) == 3:
    subprocess.Popen([sys.executable, __file__, sys.argv[1], sys.argv[2], "potomek"])
    if sys.argv[2] == "lider-konczy":
        while not (kat / "potomek").exists():
            time.sleep(0.02)
        sys.exit(0)
nazwa = "potomek" if len(sys.argv) > 3 else "rodzic"
print("start", nazwa, flush=True)
while True:
    (kat / nazwa).write_text(str(time.time_ns()))
    time.sleep(0.05)
"""


@pytest.fixture
def drzewo(tmp_path):
    (tmp_path / "drzewo.py").write_text(DRZEWO, encoding="utf-8")
    return tmp_path


def _argv(kat: Path, rodzaj: str = "zwykly") -> list:
    return [sys.executable, kat / "drzewo.py", kat, rodzaj]


def _czekaj(warunek, limit: float = 10.0) -> None:
    koniec = time.monotonic() + limit
    while not warunek():
        assert time.monotonic() < koniec, "limit próby"
        time.sleep(0.02)


def _zyje(kat: Path, nazwa: str) -> bool:
    przed = (kat / nazwa).read_text()
    time.sleep(0.3)
    return (kat / nazwa).read_text() != przed


def _zywi(kat: Path) -> list[str]:
    return [n for n in ("rodzic", "potomek") if (kat / n).is_file() and _zyje(kat, n)]


def test_limit_zatrzymuje_program_z_potomkami_i_mowi_ktory(drzewo):
    linie: list[str] = []
    with pytest.raises(proces.LimitCzasu) as e:
        proces.strumien(_argv(drzewo), linie.append, limit=1.0)
    assert sorted(linie) == ["start potomek", "start rodzic"] and "brak końca po 1 s" in str(e.value)
    assert _zywi(drzewo) == []
    with pytest.raises(proces.LimitCzasu):
        proces.przechwyc(_argv(drzewo), limit=0.5)
    assert _zywi(drzewo) == []


@POSIX
def test_uparty_program_ginie_po_czasie_z_zegara(drzewo, monkeypatch):
    """Na Macu drzemka trwa dłużej niż zamówiona: limit liczony w drzemkach rozciągał się wielokrotnie."""
    drzemka = time.sleep
    monkeypatch.setattr(proces, "CZAS_KONCA", 0.5)
    monkeypatch.setattr(proces.time, "sleep", lambda s: drzemka(s + 0.1))
    start = time.monotonic()
    with pytest.raises(proces.LimitCzasu):
        proces.strumien(_argv(drzewo, "uparty"), lambda _t: None, limit=1.0)
    assert time.monotonic() - start < 3.0
    monkeypatch.undo()
    assert _zywi(drzewo) == []


@POSIX
def test_uparty_potomek_po_koncu_programu_dostaje_pol_sekundy(drzewo, monkeypatch):
    """Program posłuchał SIGTERM, jego potomek nie: liczy się zegar także przy wolniejszym budzeniu."""
    drzemka = time.sleep
    monkeypatch.setattr(proces.time, "sleep", lambda s: drzemka(s + 0.14))
    start = time.monotonic()
    with pytest.raises(proces.LimitCzasu):
        proces.strumien(_argv(drzewo, "uparty-potomek"), lambda _t: None, limit=1.0)
    assert time.monotonic() - start < 1.0 + proces.CZAS_KONCA - 1.0
    monkeypatch.undo()
    assert _zywi(drzewo) == []


@POSIX
def test_ctrl_c_w_trakcie_zatrzymywania_po_limicie_nie_ginie(drzewo):
    """Limit minął i zatrzymujemy uparty program, a człowiek wciska Ctrl+C: program ma zginąć, a przerwanie zadziałać."""
    threading.Timer(1.8, os.kill, (os.getpid(), signal.SIGINT)).start()
    with pytest.raises(KeyboardInterrupt):
        proces.strumien(_argv(drzewo, "uparty"), lambda _t: None, limit=1.0)
    assert _zywi(drzewo) == []


@pytest.mark.windows_only
def test_windows_potomek_ginie_takze_po_koncu_programu(drzewo):
    """taskkill /T nie znajdzie potomka, którego rodzic już się skończył: zatrzymuje go zadanie (Job)."""
    def przerwij(_linia):
        _czekaj(lambda: (drzewo / "potomek").is_file())
        time.sleep(0.5)                                      # rodzic zdążył się skończyć
        raise KeyboardInterrupt
    with pytest.raises(KeyboardInterrupt):
        proces.strumien(_argv(drzewo, "lider-konczy"), przerwij, limit=30)
    assert _zywi(drzewo) == []


SKRYPT = """
import sys
sys.path.insert(0, {repo!r})
from jarvo import proces
try:
    with proces.sygnaly_konca():
        proces.strumien({argv!r}, lambda t: print(t, flush=True), limit=60)
except KeyboardInterrupt:
    print("PRZERWANE", flush=True)
    raise SystemExit(130)
"""


@POSIX
@pytest.mark.parametrize("sygnal", ["SIGINT", "SIGTERM", "SIGHUP"])
def test_przerwanie_konczy_drzewo(drzewo, sygnal):
    skrypt = SKRYPT.format(repo=str(REPO), argv=[str(a) for a in _argv(drzewo)])
    p = subprocess.Popen([sys.executable, "-c", skrypt], stdout=subprocess.PIPE, text=True, start_new_session=True)
    _czekaj(lambda: (drzewo / "potomek").is_file() and (drzewo / "rodzic").is_file())
    p.send_signal(getattr(signal, sygnal))          # tylko do nas: potomkami mamy zająć się sami
    wyjscie, _ = p.communicate(timeout=15)
    assert p.returncode == 130 and "PRZERWANE" in wyjscie
    assert _zywi(drzewo) == []


def test_blad_grupowania_nie_przejmuje_ctrl_c(monkeypatch):
    przed = signal.getsignal(signal.SIGINT)
    procesy = []
    system, opcje = proces.WINDOWS, proces.uruchomienie()

    def odmowa(proc):
        # Zawodzi tylko dołączenie do zadania. Zatrzymanie procesu wykonuje prawdziwy system.
        proces.WINDOWS = system
        procesy.append(proc)
        raise OSError("job refused")

    monkeypatch.setattr(proces, "WINDOWS", True)
    monkeypatch.setattr(proces, "uruchomienie", lambda: opcje)
    monkeypatch.setattr(proces, "_zadanie", odmowa)
    try:
        with pytest.raises(OSError, match="job refused"):
            proces.przechwyc([sys.executable, "-c", "import time; time.sleep(8)"], limit=2)
        assert signal.getsignal(signal.SIGINT) is przed and procesy[0].poll() is not None
    finally:
        signal.signal(signal.SIGINT, przed)


def test_powolny_dziennik_odbiera_takze_ostatnia_linie(monkeypatch):
    monkeypatch.setattr(proces, "TAKT", 0.02)
    monkeypatch.setattr(proces, "RESZTKI_S", 0.04)
    linie = []

    def log(w):
        linie.append(w)
        time.sleep(0.02)

    kod = proces.strumien([sys.executable, "-c", "for n in range(18): print(n)"], log, limit=4)
    assert kod == 0 and linie == list(map(str, range(18)))


@POSIX
def test_przerwanie_przez_dwa_pietra(drzewo):
    """`jarvo update` → instalator → program: środkowe piętro zdąży posprzątać, zanim samo zginie, także gdy program
    na dole nie słucha SIGTERM."""
    srodek = SKRYPT.format(repo=str(REPO), argv=[str(a) for a in _argv(drzewo, "uparty")])
    gora = SKRYPT.format(repo=str(REPO), argv=[sys.executable, "-c", srodek])
    p = subprocess.Popen([sys.executable, "-c", gora], stdout=subprocess.PIPE, text=True, start_new_session=True)
    _czekaj(lambda: (drzewo / "potomek").is_file() and (drzewo / "rodzic").is_file())
    p.send_signal(signal.SIGINT)
    p.communicate(timeout=20)
    assert p.returncode == 130 and _zywi(drzewo) == []


@POSIX
def test_sygnal_w_chwili_startu_konczy_tez_nowy_program(drzewo, monkeypatch):
    """Ctrl+C między startem programu a zapamiętaniem jego numeru zostawiało go bez nadzoru."""
    prawdziwy = subprocess.Popen

    def popen(*a, **kw):
        p = prawdziwy(*a, **kw)
        _czekaj(lambda: (drzewo / "potomek").is_file())
        os.kill(os.getpid(), signal.SIGINT)
        time.sleep(0.05)
        return p
    monkeypatch.setattr(proces.subprocess, "Popen", popen)
    with pytest.raises(KeyboardInterrupt):
        proces.strumien(_argv(drzewo), lambda _t: None, limit=30)
    monkeypatch.undo()
    assert _zywi(drzewo) == []
    assert signal.getsignal(signal.SIGINT) is signal.default_int_handler


@POSIX
def test_proces_w_tle_trzymajacy_wyjscie_nie_wstrzymuje(monkeypatch):
    """Program skończył, a jego usługa w tle dalej trzyma stdout: odczyt do końca potoku czekał bez końca."""
    start = time.monotonic()
    linie: list[str] = []
    kod = proces.strumien(["/bin/sh", "-c", "sleep 20 & echo gotowe; exit 3"], linie.append, limit=60)
    w = proces.przechwyc(["/bin/sh", "-c", "sleep 20 & echo gotowe; exit 3"], limit=60)
    assert (kod, linie, w.returncode, w.stdout) == (3, ["gotowe"], 3, "gotowe\n")
    assert time.monotonic() - start < 15


def test_piszacy_potomek_nie_przedluza_zakonczonej_instalacji(monkeypatch):
    monkeypatch.setattr(proces, "TAKT", 0.2)
    monkeypatch.setattr(proces, "RESZTKI_S", 0.2)
    potomek = "import time\nfor _ in range(90):\n print('praca w tle', flush=True); time.sleep(.025)"
    kod = ("import sys, subprocess; print('gotowe', flush=True); "
           f"subprocess.Popen([sys.executable, '-c', {potomek!r}]); sys.exit(7)")
    linie = []
    assert proces.strumien([sys.executable, "-c", kod], linie.append, limit=1.8) == 7
    assert linie[0] == "gotowe" and "praca w tle" in linie


def test_program_w_opisie_limitu_i_dokladny_czas_w_obu_jezykach():
    for sekundy, opis in ((120, "2 min"), (150, "150 s"), (179, "179 s")):
        blad = str(proces.LimitCzasu("jarvo doctor", sekundy))
        assert blad == f"jarvo doctor: brak końca po {opis}"
        assert angielski.na_ekran(blad) == f"jarvo doctor didn't finish within {opis}"
    argv = [sys.executable, "-c", "import time; time.sleep(20)"]
    komunikaty = []
    assert odinstalowanie.strumien(argv, log=komunikaty.append, env=os.environ, cwd=None, czas=0.25) == 124
    kod, opis = odinstalowanie.przechwyc(argv, env=os.environ, cwd=None, czas=0.25)
    assert kod == 124 and komunikaty == [opis] and Path(sys.executable).name in opis and "0.25 s" in opis


def test_wyjscie_kod_cisza_i_brak_programu(tmp_path):
    linie, cisze = [], []
    kod = proces.strumien([sys.executable, "-c", "import time, sys; print('zażółć', flush=True); time.sleep(0.65); "
                           "print('b', file=sys.stderr); sys.exit(7)"], linie.append, cisza=0.2, na_cisze=cisze.append,
                          env={**os.environ, "PYTHONUTF8": "1"}, limit=30)
    assert kod == 7 and linie == ["zażółć", "b"] and cisze
    with pytest.raises(OSError):
        proces.strumien([tmp_path / "nie-ma"], linie.append)
    with pytest.raises(OSError):
        proces.przechwyc([tmp_path / "nie-ma"], limit=1)


def test_duze_wyjscie_nie_blokuje_i_poza_glownym_watkiem():
    """Pełny potok stderr i stdout naraz; wątek panelu (bez prawa do sygnałów) też może uruchamiać programy."""
    wynik = []
    w = threading.Thread(target=lambda: wynik.append(proces.przechwyc(
        [sys.executable, "-c", "import sys; sys.stderr.write('e' * 300000); sys.stdout.write('o' * 300000)"], limit=30)))
    w.start()
    w.join(30)
    assert len(wynik[0].stdout) == len(wynik[0].stderr) == 300_000


@pytest.mark.parametrize("strumien", [False, True])
def test_czekanie_nie_zajmuje_procesora(strumien):
    argv = [sys.executable, "-c", "import time; time.sleep(2)"]
    start = time.process_time()
    kod = proces.strumien(argv, lambda _t: None, limit=30) if strumien else proces.przechwyc(argv, limit=30).returncode
    assert kod == 0 and time.process_time() - start < 0.2
