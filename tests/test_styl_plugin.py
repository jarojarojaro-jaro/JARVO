"""Wtyczka jarvo-styl (styl/plugin): straż stylu profilu trybu lekkiego, ładowana jak przez Hermesa z kopii buildu."""
from __future__ import annotations

import importlib.util
import shutil
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent


def test_jarvo_styl_rejestruje_hak_i_zdejmuje_myslniki(tmp_path):
    """11.12 Mac właściciela: tryb lekki pisał „—”, bo jarvo-wiedza (dostawca pamięci) nie ładuje się w profilu bez
    pamięci; jarvo-styl to sama straż stylu z tym samym styl.py, kod w `…` zostaje."""
    w = tmp_path / "plugins" / "jarvo-styl"
    shutil.copytree(REPO / "styl" / "plugin", w, ignore=shutil.ignore_patterns("__pycache__"))
    for plik in ("styl.py", "czuwanie.py"):
        shutil.copy2(REPO / "wiedza" / "plugin" / plik, w / plik)
    spec = importlib.util.spec_from_file_location("_hermes_user_plugin.jarvo_styl_test", w / "__init__.py",
                                                  submodule_search_locations=[str(w)])
    mod = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = mod
    spec.loader.exec_module(mod)
    haki = {}

    class Ctx:
        def register_hook(self, nazwa, f): haki[nazwa] = f

    mod.register(Ctx())
    assert {"pre_api_request", "post_api_request", "api_request_error"} <= haki.keys()
    hak = haki["transform_llm_output"]
    wynik = hak(response_text="1. **Brak opłat** — działa bez subskrypcji. Kod `a — b` zostaje.")
    assert "—" not in wynik.replace("`a — b`", "") and "`a — b`" in wynik
    assert hak(response_text="Bez myślników.") is None
    assert "kind: standalone" in (w / "plugin.yaml").read_text(encoding="utf-8")


def _czuwanie_mod():
    spec = importlib.util.spec_from_file_location("jarvo_czuwanie_test", REPO / "wiedza" / "plugin" / "czuwanie.py")
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def test_czuwanie_trzyma_blokade_do_konca_ostatniego_zapytania(monkeypatch):
    """11.12 Mac właściciela zasypiał w trakcie czytania promptu przez model lokalny (brief 35 tys. tokenów po 2048
    na godzinę): blokada snu trwa od pierwszego zapytania do chwili po ostatnim, zapytania naraz liczą się osobno,
    a zapytanie bez końca (zgubiony hak) nie trzyma komputera w nieskończoność."""
    m = _czuwanie_mod()
    teraz = [0.0]
    c = m.Czuwanie(system="darwin", zegar=lambda: teraz[0])
    stany = []
    monkeypatch.setattr(c, "_mac", lambda: stany.append(c.trzyma))
    c.start(api_request_id="a")
    c.start(api_request_id="b")
    c.stop(api_request_id="a")
    c.zwolnij()                                   # termin zwolnienia minął, ale "b" jeszcze trwa
    assert c.trzyma and stany == [True]
    c.stop(api_request_id="b")
    c.start(api_request_id="c")                   # następne zapytanie tury przed upływem PO_ZAPYTANIU_S
    assert c._zwolnienie is None and stany == [True]
    c.stop(api_request_id="c")
    c.zwolnij()
    assert not c.trzyma and stany == [True, False]
    c.start(api_request_id="zgubione")            # koniec nigdy nie przyszedł
    teraz[0] = m.NAJDLUZEJ_S + 1
    c.start(api_request_id="d")
    c.stop(api_request_id="d")
    c.zwolnij()
    assert not c.trzyma and stany == [True, False, True, False]


def test_czuwanie_na_linuksie_nic_nie_robi():
    m = _czuwanie_mod()
    c = m.Czuwanie(system="linux")
    c.start(api_request_id="a")
    assert not c.trzyma and c._proc is None and c._watek is None


def test_czuwanie_kilka_zapytan_blad_anonimowe_i_straznik(monkeypatch):
    """Kilka zapytań naraz (z id i bez id), api_request_error zwalnia tylko zakończone zapytanie,
    a zgubione zapytanie zwalnia blokadę po NAJDLUZEJ_S także przy stop() i bez kolejnych zapytań."""
    m = _czuwanie_mod()
    teraz = [0.0]
    c = m.Czuwanie(system="darwin", zegar=lambda: teraz[0])
    stany = []
    monkeypatch.setattr(c, "_mac", lambda: stany.append(c.trzyma))
    monkeypatch.setattr(m, "PO_ZAPYTANIU_S", 0.05)

    # Dwa zapytania z id: błąd jednego (api_request_error -> stop) nie zwalnia blokady
    c.start(api_request_id="r1")
    c.start(api_request_id="r2")
    c.stop(api_request_id="r1")       # api_request_error wywołuje tę samą metodę stop
    assert c.trzyma and c._zwolnienie is None
    c.stop(api_request_id="r2")
    assert c._zwolnienie is not None
    c.zwolnij()
    assert not c.trzyma and stany == [True, False]

    # Dwa równoległe zapytania bez api_request_id nie znoszą się wzajemnie
    c.start()
    c.start(api_request_id=None)
    c.stop()
    assert c.trzyma and c._zwolnienie is None
    c.stop(api_request_id="")
    c.zwolnij()
    assert not c.trzyma

    # Zgubione zapytanie przy stop() innego (po upływie NAJDLUZEJ_S): stop() przycina wygasłe i planuje zwolnienie
    c.start(api_request_id="zgubione")
    teraz[0] = 100.0
    c.start(api_request_id="ok")
    teraz[0] = m.NAJDLUZEJ_S + 10.0
    c.stop(api_request_id="ok")
    assert c._zwolnienie is not None
    c.zwolnij()
    assert not c.trzyma

    # Jedno zgubione zapytanie bez żadnego kolejnego wywołania: strażnik _pilnuj_limit zwalnia blokadę
    c.start(api_request_id="samotne")
    assert c.trzyma and c._straznik is not None
    teraz[0] += m.NAJDLUZEJ_S + 1.0
    c._pilnuj_limit()
    assert not c.trzyma and c._straznik is None


def test_czuwanie_padniety_caffeinate_i_brak_binarki(monkeypatch):
    """Proces caffeinate, który padł w trakcie pracy, wraca przy kolejnym start(); brak /usr/bin/caffeinate
    nie rzuca wyjątku, zostawia trzyma=False i nie planuje timera."""
    m = _czuwanie_mod()
    c = m.Czuwanie(system="darwin")

    utworzone = []

    class AtrapaProc:
        def __init__(self):
            self.kod = None
            self.terminated = False
            self.killed = False
            utworzone.append(self)

        def poll(self):
            return self.kod

        def terminate(self):
            self.terminated = True
            self.kod = -15

        def wait(self, timeout=None):
            return self.kod

        def kill(self):
            self.killed = True
            self.kod = -9

    monkeypatch.setattr(m.subprocess, "Popen", lambda argv, **kw: AtrapaProc())
    c.start(api_request_id="a")
    assert c.trzyma and len(utworzone) == 1
    assert c._proc is utworzone[0]

    # Proces caffeinate padł (np. zabity z zewnątrz) podczas trwającej sesji
    utworzone[0].kod = 1
    c.start(api_request_id="b")
    assert c.trzyma and len(utworzone) == 2 and c._proc is utworzone[1]

    # Zakończenie obu zapytań zwalnia i zamyka drugi proces
    c.stop(api_request_id="a")
    c.stop(api_request_id="b")
    c.zwolnij()
    assert not c.trzyma and utworzone[1].terminated and c._proc is None

    # Brak /usr/bin/caffeinate: bez wyjątku, trzyma=False, brak timera
    c2 = m.Czuwanie(system="darwin")
    monkeypatch.setattr(m.subprocess, "Popen",
                        lambda argv, **kw: (_ for _ in ()).throw(FileNotFoundError("/usr/bin/caffeinate")))
    c2.start(api_request_id="x")
    assert not c2.trzyma and c2._proc is None and c2._straznik is None
    c2.stop(api_request_id="x")
    assert c2._zwolnienie is None


def test_czuwanie_windows_watek_i_uszkodzony_junction(monkeypatch, tmp_path):
    """Windows: wątek czuwania ustawia SetThreadExecutionState przez WinDLL (DWORD) i wznawia się po zatrzymaniu;
    przenosne._usun_dowiazanie na Windows usuwa złamany junction przez os.rmdir zamiast os.unlink."""
    import ctypes
    import threading
    import time
    from jarvo import przenosne

    m = _czuwanie_mod()
    wywolania = []
    zdarzenie = threading.Event()

    class AtrapaFn:
        argtypes = None
        restype = None

        def __call__(self, flaga):
            wywolania.append(flaga)
            zdarzenie.set()
            return flaga

    class AtrapaK32:
        def __init__(self):
            self.SetThreadExecutionState = AtrapaFn()

    k32 = AtrapaK32()
    monkeypatch.setattr(ctypes, "WinDLL", lambda nazwa, **kw: k32, raising=False)
    monkeypatch.setattr(ctypes, "wintypes", type("W", (), {"DWORD": ctypes.c_uint32}), raising=False)

    c = m.Czuwanie(system="win32")
    c.start(api_request_id="w1")
    assert zdarzenie.wait(2.0)
    assert k32.SetThreadExecutionState.argtypes == [ctypes.c_uint32]
    assert wywolania[-1] == (m._ES_CONTINUOUS | m._ES_SYSTEM_REQUIRED)
    zdarzenie.clear()
    c.stop(api_request_id="w1")
    c.zwolnij()
    assert zdarzenie.wait(2.0)
    assert wywolania[-1] == m._ES_CONTINUOUS

    # przenosne._usun_dowiazanie na Windows ze złamanym junctionem (isdir=False, isjunction=True) -> rmdir
    usuniety = []
    cel = tmp_path / "zlamany_junction"
    with monkeypatch.context() as mp:
        mp.setattr(przenosne, "WINDOWS", True)
        mp.setattr(przenosne.os.path, "islink", lambda p: False)
        mp.setattr(przenosne.os.path, "isjunction", lambda p: True, raising=False)
        mp.setattr(przenosne.os.path, "isdir", lambda p: False)
        mp.setattr(przenosne.os, "rmdir", lambda p: usuniety.append(("rmdir", str(p))))
        mp.setattr(przenosne.os, "unlink", lambda p: usuniety.append(("unlink", str(p))))
        przenosne._usun_dowiazanie(cel)
    assert usuniety == [("rmdir", str(cel))]


def test_rutyny_na_macu_czekaja_na_pelne_wybudzenie():
    """12.12: brief ruszył w ciemnym wybudzeniu Maca na baterii i czytał prompt kawałkami między snami przez 2 h.
    W ciemnym wybudzeniu (`pmset -g systemstate` bez „Graphics” i „Audio”) harmonogram nie widzi zaległych rutyn; po pełnym
    wybudzeniu oddaje je przy następnym takcie. Poza macOS i bez pmset: bez zmian."""
    import types
    m = _czuwanie_mod()
    wyjscie = ["Current System Capabilities are: CPU Network \nCurrent Power State: 4\n"]
    zegar = [100.0]
    stan = m.StanSnu(system="darwin", wykonaj=lambda: wyjscie[0], zegar=lambda: zegar[0])
    wolania = []
    sched = types.SimpleNamespace(get_due_jobs=lambda: wolania.append(1) or [{"id": "brief"}])
    assert m.rutyny_po_wybudzeniu(sched, stan) is True
    assert m.rutyny_po_wybudzeniu(sched, stan) is False                  # idempotentne
    assert sched.get_due_jobs() == [] and wolania == []                  # ciemne wybudzenie: rutyna czeka
    wyjscie[0] = "Current System Capabilities are: CPU Graphics Audio Network \n"
    assert sched.get_due_jobs() == []                                    # pamięć stanu 10 s
    zegar[0] += m.STAN_SNU_S
    assert sched.get_due_jobs() == [{"id": "brief"}] and wolania == [1]  # pełne wybudzenie: rutyna rusza
    wyjscie[0] = "Current System Capabilities are: CPU Audio Network \n"  # wygaszony ekran albo Mac bez monitora
    zegar[0] += m.STAN_SNU_S
    assert sched.get_due_jobs() == [{"id": "brief"}]
    zle = m.StanSnu(system="darwin", wykonaj=lambda: (_ for _ in ()).throw(OSError("brak pmset")))
    assert zle.ciemne() is False
    assert m.rutyny_po_wybudzeniu(types.SimpleNamespace(get_due_jobs=lambda: []), m.StanSnu(system="linux")) is False
