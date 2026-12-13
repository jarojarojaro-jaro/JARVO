"""Testy wtyczki dostawców modeli ACP (dostawcy/plugin/__init__.py): bez sieci i bez prawdziwego omp/agy.
Sprawdza kolejkowanie zapytań o listę modeli między profilami tego samego procesu, pamięć podręczną procesu
oraz obniżanie pierwszeństwa CPU (nice) dla prób katalogu modeli."""
from __future__ import annotations

import importlib.util
import os
import sys
import threading
import time
import types
from concurrent.futures import ThreadPoolExecutor

from conftest import REPO


def _zaladuj_dostawcow(monkeypatch, *, atrapa_klienta, creds_fn, nazwa_modulu: str):
    """Ładuje dostawcy/plugin/__init__.py pod podaną nazwą modułu (jak Hermes dla osobnych profili)."""
    zarejestrowane: dict[str, object] = {}

    class _ProviderProfile:
        def __init__(self, **kw):
            for k, v in kw.items():
                setattr(self, k, v)

    providers_mod = types.ModuleType("providers")
    providers_mod.register_provider = lambda profil: zarejestrowane.__setitem__(profil.name, profil)
    providers_base_mod = types.ModuleType("providers.base")
    providers_base_mod.ProviderProfile = _ProviderProfile
    hermes_cli_mod = types.ModuleType("hermes_cli")
    hermes_auth_mod = types.ModuleType("hermes_cli.auth")
    hermes_auth_mod.resolve_external_process_provider_credentials = creds_fn
    agent_mod = types.ModuleType("agent")
    acp_mod = types.ModuleType("agent.copilot_acp_client")
    acp_mod.CopilotACPClient = atrapa_klienta

    monkeypatch.setitem(sys.modules, "providers", providers_mod)
    monkeypatch.setitem(sys.modules, "providers.base", providers_base_mod)
    monkeypatch.setitem(sys.modules, "hermes_cli", hermes_cli_mod)
    monkeypatch.setitem(sys.modules, "hermes_cli.auth", hermes_auth_mod)
    monkeypatch.setitem(sys.modules, "agent", agent_mod)
    monkeypatch.setitem(sys.modules, "agent.copilot_acp_client", acp_mod)

    sciezka = REPO / "dostawcy" / "plugin" / "__init__.py"
    spec = importlib.util.spec_from_file_location(nazwa_modulu, sciezka)
    mod = importlib.util.module_from_spec(spec)
    monkeypatch.setitem(sys.modules, nazwa_modulu, mod)
    spec.loader.exec_module(mod)
    return mod, zarejestrowane


def test_fetch_models_kolejkuje_i_wspoldzieli_pamiec_miedzy_profilami(monkeypatch):
    """Równoczesne fetch_models() z różnych profili (osobne kopie modułu w procesie) uruchamia jeden
    proces omp acp zamiast wielu naraz i zwraca zapamiętaną listę modeli kolejnym wywołaniom."""
    monkeypatch.delitem(sys.modules, "_jarvo_dostawcy_acp_stan", raising=False)
    zamek = threading.Lock()
    aktywne = 0
    maks_naraz = 0
    wywolania: list[str] = []

    class _Klient:
        def __init__(self, **kw):
            self.kw = kw

        def _spawn(self):
            return types.SimpleNamespace(pid=4242)

        def list_models(self, *, timeout_seconds: float = 15.0):
            nonlocal aktywne, maks_naraz
            with zamek:
                aktywne += 1
                maks_naraz = max(maks_naraz, aktywne)
                wywolania.append(str(self.kw.get("command")))
            self._spawn()
            time.sleep(0.06)
            with zamek:
                aktywne -= 1
            return ["omp-acp", "claude-opus"]

    creds = lambda _pid: {"api_key": "omp-acp", "base_url": "acp://omp", "command": "omp", "args": ["acp"]}
    _, rej_a = _zaladuj_dostawcow(monkeypatch, atrapa_klienta=_Klient, creds_fn=creds,
                                  nazwa_modulu="jarvo_test_dostawcy_profil_a")
    _, rej_b = _zaladuj_dostawcow(monkeypatch, atrapa_klienta=_Klient, creds_fn=creds,
                                  nazwa_modulu="jarvo_test_dostawcy_profil_b")

    prof_a = rej_a["omp-acp"]
    prof_b = rej_b["omp-acp"]

    with ThreadPoolExecutor(max_workers=4) as pula:
        wyniki = list(pula.map(lambda p: p.fetch_models(), [prof_a, prof_b, prof_a, prof_b]))

    assert wyniki == [["omp-acp", "claude-opus"]] * 4
    assert maks_naraz == 1, f"uruchomiono {maks_naraz} procesy omp acp naraz zamiast po kolei"
    assert len(wywolania) == 1, f"powinno być 1 uruchomienie w pamięci procesu, było {len(wywolania)}"


def test_proby_katalogu_obnizaja_nice_a_zwykla_tura_nie(monkeypatch):
    """Próby katalogu modeli (sprawdz / fetch_models) obniżają priorytet procesu potomnego do nice 15,
    natomiast zwykły klient tury (create_client bez flagi) nie zmienia priorytetu."""
    monkeypatch.delitem(sys.modules, "_jarvo_dostawcy_acp_stan", raising=False)
    priorytety: list[tuple[int, int]] = []

    if hasattr(os, "setpriority"):
        monkeypatch.setattr(os, "getpriority", lambda _w, _pid: 0)
        monkeypatch.setattr(os, "setpriority", lambda _w, pid, val: priorytety.append((pid, val)))

    class _Klient:
        def __init__(self, **kw):
            self.kw = kw

        def _spawn(self):
            return types.SimpleNamespace(pid=777)

        def list_models(self, *, timeout_seconds: float = 15.0):
            self._spawn()
            return ["omp-acp"]

        def _create_chat_completion(self, *, model=None, **kw):
            self._spawn()
            return {"model": model}

    creds = lambda _pid: {"api_key": "omp-acp", "base_url": "acp://omp", "command": "omp", "args": ["acp"]}
    _, rej = _zaladuj_dostawcow(monkeypatch, atrapa_klienta=_Klient, creds_fn=creds,
                                nazwa_modulu="jarvo_test_dostawcy_nice")
    prof = rej["omp-acp"]

    # Zwykła tura agenta nie obniża priorytetu.
    klient_tury = prof.create_client(command="omp", args=["acp"])
    klient_tury._create_chat_completion(model="omp-acp")
    assert priorytety == []

    # Próba katalogu (sprawdz) obniża priorytet procesu potomnego.
    assert prof.sprawdz(5.0) == ["omp-acp"]
    if hasattr(os, "setpriority"):
        assert priorytety == [(777, 15)]


def test_fetch_models_pamieta_krotko_blad_a_sprawdz_pyta_na_swiezo(monkeypatch):
    """Nieudane fetch_models nie wywołuje lawiny kolejnych startów przez okno błędu, ale jawne sprawdz()
    zawsze wykonuje świeżą próbę i po sukcesie odświeża pamięć podręczną."""
    monkeypatch.delitem(sys.modules, "_jarvo_dostawcy_acp_stan", raising=False)
    proby = 0
    ma_dzialac = False

    class _Klient:
        def __init__(self, **kw):
            self.kw = kw

        def _spawn(self):
            return types.SimpleNamespace(pid=888)

        def list_models(self, *, timeout_seconds: float = 15.0):
            nonlocal proby
            proby += 1
            if not ma_dzialac:
                raise TimeoutError("omp acp nie odpowiedział")
            return ["omp-acp", "gpt-5.4"]

    creds = lambda _pid: {"api_key": "omp-acp", "base_url": "acp://omp", "command": "omp", "args": ["acp"]}
    _, rej = _zaladuj_dostawcow(monkeypatch, atrapa_klienta=_Klient, creds_fn=creds,
                                nazwa_modulu="jarvo_test_dostawcy_blad")
    prof = rej["omp-acp"]

    assert prof.fetch_models() is None
    assert prof.fetch_models() is None
    assert proby == 1

    ma_dzialac = True
    assert prof.sprawdz(5.0) == ["omp-acp", "gpt-5.4"]
    assert proby == 2
    assert prof.fetch_models() == ["omp-acp", "gpt-5.4"]
    assert proby == 2
