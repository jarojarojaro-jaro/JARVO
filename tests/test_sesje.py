"""Wtyczka jarvo-sesje (sesje/plugin/__init__.py): wsparcie panelu HQ w procesie bramy."""
from __future__ import annotations

import asyncio
import importlib.util
import json
import sys
import time
from pathlib import Path
from types import SimpleNamespace

ROOT = Path(__file__).resolve().parent.parent


def load():
    spec = importlib.util.spec_from_file_location("jarvo_sesje_plugin_test", ROOT / "sesje" / "plugin" / "__init__.py")
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def test_wlacz_strumien_panelu_wysyla_mysl_i_tool_generating(monkeypatch):
    """Wtyczka jarvo-sesje owija `_execute_run` i `_run_agent_sync` w api_server_runs: delty myślenia
    (`reasoning.delta`) i start argumentów narzędzia (`tool.generating`) trafiają do kolejki SSE przebiegu."""
    import types
    s = load()
    monkeypatch.setattr(s, "MYSL_KOALESCENCJA_S", 0.05)

    class _Run:
        def __init__(self, rid):
            self.run_id = rid
            self.queue = asyncio.Queue()

        def put_event(self, ev):
            self.queue.put_nowait(ev)

    class _Adapter:
        def __init__(self, run):
            self._run_streams = {run.run_id: run.queue}

    mod = types.SimpleNamespace()
    wczesniejsze = {"r": [], "t": [], "s": []}

    def _run_agent_sync(_adapter, _run, agent, _approval, *, _api_server=None):
        agent.reasoning_callback("Najpierw ")
        agent.reasoning_callback("sprawdzam ")
        agent.reasoning_callback("pliki.")
        agent.tool_gen_callback("write_file")
        agent.reasoning_callback("Potem piszę odpowiedź.")
        agent.stream_delta_callback("Gotowe.")
        return {"final_response": "Gotowe."}, {}, {}

    async def _execute_run(adapter, run, *, _api_server=None):
        loop = asyncio.get_running_loop()
        agent = SimpleNamespace(
            reasoning_callback=lambda t: wczesniejsze["r"].append(t),
            tool_gen_callback=lambda n: wczesniejsze["t"].append(n),
            stream_delta_callback=lambda d: (
                wczesniejsze["s"].append(d),
                loop.call_soon_threadsafe(run.put_event, {"event": "message.delta", "delta": d}),
            ),
            tool_progress_callback=None,
        )
        return await asyncio.to_thread(mod._run_agent_sync, adapter, run, agent, None, _api_server=_api_server)

    mod._execute_run = _execute_run
    mod._run_agent_sync = _run_agent_sync

    assert s.wlacz_strumien_panelu(mod) is True
    assert s.wlacz_strumien_panelu(mod) is False        # idempotentne

    async def _uruchom():
        run = _Run("run_abc")
        adapter = _Adapter(run)
        await mod._execute_run(adapter, run)
        await asyncio.sleep(0)
        zdarzenia = []
        while not run.queue.empty():
            zdarzenia.append(run.queue.get_nowait())
        return zdarzenia

    zdarzenia = asyncio.run(_uruchom())
    typy = [(e["event"], e.get("delta") or e.get("tool")) for e in zdarzenia]
    # pierwsza delta od razu, kolejne sklejone przed tool.generating, przed message.delta też fluszowane
    assert typy[0] == ("reasoning.delta", "Najpierw ")
    assert ("reasoning.delta", "sprawdzam pliki.") in typy
    idx_gen = typy.index(("tool.generating", "write_file"))
    idx_txt = typy.index(("message.delta", "Gotowe."))
    assert typy.index(("reasoning.delta", "sprawdzam pliki.")) < idx_gen
    assert typy.index(("reasoning.delta", "Potem piszę odpowiedź.")) < idx_txt
    assert wczesniejsze == {"r": ["Najpierw ", "sprawdzam ", "pliki.", "Potem piszę odpowiedź."],
                            "t": ["write_file"], "s": ["Gotowe."]}
    assert s._PETLE_PRZEBIEGOW == {}


def _kawalki(tekst: str, rozmiary: tuple[int, ...]):
    i = k = 0
    while i < len(tekst):
        n = rozmiary[k % len(rozmiary)]
        yield tekst[i:i + n]
        i, k = i + n, k + 1


def test_argumenty_na_zywo_odczytuja_kod_z_kazdego_podzialu_json():
    """Kod z argumentów narzędzia przy dowolnym podziale tekstu JSON na kawałki: ucieczki (także \\u i pary zastępcze
    rozdzielone między kawałki), polskie znaki, cudzysłowy, klucz kodu w zagnieżdżonym obiekcie pominięty."""
    s = load()
    kod = 'linia "1"\n\tC:\\ścieżka\\plik\\n 😀 \u2028 koniec\\'
    przypadki = [
        ({"path": "gra/index.html", "content": kod, "extra": {"content": "nie"}}, kod, "gra/index.html"),
        ({"content": kod, "path": "a.txt"}, kod, "a.txt"),
        ({"mode": "replace", "path": "a.py", "old_string": "x = 1", "new_string": kod}, kod, "a.py"),
        ({"files": [{"content": "nie", "path": "nie"}], "content": "tak"}, "tak", None),
        ({"content": kod, "new_string": "drugi klucz nie miesza"}, kod, None),
    ]
    for args, oczekiwany, sciezka in przypadki:
        for ascii_ in (True, False):
            tekst = json.dumps(args, ensure_ascii=ascii_)
            for rozmiary in ((1,), (2,), (3, 1, 7), (5, 11, 2), (len(tekst),)):
                p = s.ArgumentyNaZywo()
                assert "".join(p.karm(c) for c in _kawalki(tekst, rozmiary)) == oczekiwany, (args, ascii_, rozmiary)
                assert p.sciezka == sciezka


def test_polecenie_terminala_widac_w_trakcie_pisania():
    s = load()
    a = s.ArgumentyNaZywo()
    kawalki = _kawalki(json.dumps({"command": "echo \"część\" && ls", "timeout": 60, "workdir": "/tmp"}), (4, 1, 7))
    assert "".join(a.karm(k) for k in kawalki) == 'echo "część" && ls'


def test_kod_z_argumentow_i_tempo_tury_ida_do_strumienia_raz_i_po_starcie_kroku(monkeypatch):
    """Akumulator głównej pętli oddaje każdy kawałek argumentów raz (kopia Relay ma oryginalną klasę), kod idzie
    po `tool.generating`, cały przed `tool.started`; `run.tempo` liczy tokeny zakończonych wywołań z bieżącymi
    kawałkami. Agent bez odbiorcy (inne kanały) nic nie wysyła."""
    import types
    s = load()
    monkeypatch.setattr(s, "TEMPO_ODSTEP_S", 0.0)

    class Akum:                                            # kształt `_ToolCallAccumulator` Hermesa
        def __init__(self):
            self.acc, self._notified, self._active_slot_by_idx = {}, set(), {}

        def feed(self, d):
            idx = self._active_slot_by_idx.setdefault(d.index or 0, d.index or 0)
            e = self.acc.setdefault(idx, {"function": {"name": "", "arguments": ""}})
            if d.function.name:
                e["function"]["name"] = d.function.name
            if d.function.arguments:
                e["function"]["arguments"] += d.function.arguments
            if e["function"]["name"] and idx not in self._notified:
                self._notified.add(idx)
                return e["function"]["name"]
            return None

    klasy, cch = types.SimpleNamespace(_ToolCallAccumulator=Akum), types.SimpleNamespace()   # jak w Hermesie 1.0.8
    kopia_relay = []

    class Wolanie:
        def __init__(self, agent):
            self.agent = agent

        def _call_chat_completions(self, delty):
            import time as _t
            glowny, relay = klasy._ToolCallAccumulator(), Akum()     # relay: klasa zaimportowana po nazwie
            for i, d in enumerate(delty):
                if i and i % 40 == 0:
                    _t.sleep(0.01)                                 # model pisze w tempie: kilka paczek kodu
                relay.feed(d)
                nazwa = glowny.feed(d)
                if nazwa:
                    self.agent.tool_gen_callback(nazwa)
            kopia_relay.append(relay.acc[0]["function"]["arguments"])
            return glowny.acc

    cch._StreamingCall = Wolanie
    assert s.wlacz_argumenty_na_zywo(cch, klasy) is True
    assert s.wlacz_argumenty_na_zywo(cch, klasy) is False

    kod = "<html>\n" + "".join(f"<p>{i} ąę</p>\n" for i in range(200)) + "</html>"
    tekst = json.dumps({"path": "gra/index.html", "content": kod})
    delty = [SimpleNamespace(index=0, function=SimpleNamespace(name="write_file", arguments=""))]
    delty += [SimpleNamespace(index=0, function=SimpleNamespace(name=None, arguments=c)) for c in _kawalki(tekst, (3, 9, 1))]

    class _Run:
        def __init__(self):
            self.run_id, self.queue = "run_k", asyncio.Queue()

        def put_event(self, ev):
            self.queue.put_nowait(ev)

    mod = types.SimpleNamespace()

    def _run_agent_sync(_adapter, run, agent, _approval, *, _api_server=None):
        Wolanie(agent)._call_chat_completions(delty)
        agent.session_completion_tokens += 700             # usage zakończonego wywołania
        agent.tool_progress_callback("tool.started", "write_file")
        for _ in range(5):
            agent.stream_delta_callback("x")
        Wolanie(SimpleNamespace(tool_gen_callback=lambda n: None))._call_chat_completions(delty[:3])  # inny kanał
        return {"final_response": "x"}, {}, {}

    async def _execute_run(adapter, run, *, _api_server=None):
        loop = asyncio.get_running_loop()
        agent = SimpleNamespace(reasoning_callback=None, tool_gen_callback=None, session_completion_tokens=50,
                                stream_delta_callback=lambda d: None,
                                tool_progress_callback=lambda *a: loop.call_soon_threadsafe(
                                    run.put_event, {"event": a[0], "tool": a[1]}))
        return await asyncio.to_thread(mod._run_agent_sync, adapter, run, agent, None, _api_server=_api_server)

    mod._execute_run, mod._run_agent_sync = _execute_run, _run_agent_sync
    s.wlacz_strumien_panelu(mod)

    async def _uruchom():
        run = _Run()
        await mod._execute_run(SimpleNamespace(_run_streams={run.run_id: run.queue}), run)
        await asyncio.sleep(0.05)
        return [run.queue.get_nowait() for _ in range(run.queue.qsize())]

    zd = asyncio.run(_uruchom())
    typy = [e["event"] for e in zd]
    args = [e for e in zd if e["event"] == "tool.args"]
    assert typy.index("tool.generating") < typy.index("tool.args")
    assert max(i for i, t in enumerate(typy) if t == "tool.args") < typy.index("tool.started")
    assert "".join(e["delta"] for e in args) == kod and len(args) >= 2
    assert {e["slot"] for e in args} == {args[0]["slot"]} and {e["tool"] for e in args} == {"write_file"}
    assert args[0]["path"] == "gra/index.html" and all("path" not in e for e in args[1:])
    assert kopia_relay[0] == tekst                                  # Relay składa swoje, panel dostał kawałki raz
    tempo = [e for e in zd if e["event"] == "run.tempo"]
    assert tempo and tempo[-1]["tokeny"] == 700 + 5 and all(e["tps"] > 0 for e in tempo)


def test_straznik_petli_przerywa_ture_raz_a_zwykly_dlugi_tekst_zostaje(monkeypatch):
    """12.12 (post o Qwen4: te same zdania i „Actually…” do końca okna): Hermes sprawdza powtórzenia tylko przy
    ucięciu odpowiedzi, a serwer lokalny bez `max_tokens` liczy do końca okna. Pętla w myśli przerywa turę raz
    i daje `run.petla`; długi kod i tekst z różnymi liniami (także podobnymi) nie są pętlą."""
    import importlib.util as iu
    import types
    s = load()
    rg = Path("/home/jaro/.local/share/jarvo/program/hermes/f97608f178d1/agent/repetition_guard.py")
    if rg.is_file():                                   # miara Hermesa, gdy jest checkout (na serwerze)
        spec = iu.spec_from_file_location("hermes_repetition_guard_t", rg)
        mod = iu.module_from_spec(spec)
        spec.loader.exec_module(mod)
        miara = mod.is_runaway_repetition
        petla = "Actually, wait. Let me reconsider whether the loop is correct here.\n" * 200
        kod = "".join(f'  <div class="cell" data-i="{i}">#........#</div>\n' for i in range(400))
        mapa = "".join("#" + "".join(".#c~"[(i * 7 + j * j) % 4] for j in range(30)) + "#\n" for i in range(400))
        dwa_wiersze = "".join(("#" + "." * 30 + "#\n") if i % 3 else ("#" + "." * 14 + "c" + "." * 15 + "#\n")
                              for i in range(400))
        assert s.petla_powtorzen(petla[-s.PETLA_OKNO:], miara) is True
        assert s.petla_powtorzen(dwa_wiersze[-s.PETLA_OKNO:], miara) is True   # 2 wiersze na zmianę przez 8 tys. znaków
        assert s.petla_powtorzen(kod[-s.PETLA_OKNO:], miara) is False
        assert s.petla_powtorzen(mapa[-s.PETLA_OKNO:], miara) is False          # mapa poziomu z różnymi wierszami
    monkeypatch.setattr(s, "_miara_petli", lambda: (lambda t: len(set(t.split("\n"))) < 5))

    class _Run:
        def __init__(self):
            self.run_id, self.queue = "run_p", asyncio.Queue()

        def put_event(self, ev):
            self.queue.put_nowait(ev)

    przerwania = []
    mod = types.SimpleNamespace()

    def _run_agent_sync(_adapter, run, agent, _approval, *, _api_server=None):
        for _ in range(400):
            agent.reasoning_callback("Actually, wait. Let me reconsider.\n")
        for i in range(600):
            agent.stream_delta_callback(f"wiersz {i}: inna treść\n")
        return {"final_response": "x"}, {}, {}

    async def _execute_run(adapter, run, *, _api_server=None):
        agent = SimpleNamespace(reasoning_callback=None, tool_gen_callback=None, tool_progress_callback=None,
                                stream_delta_callback=lambda d: None, interrupt=lambda *a, **k: przerwania.append(1))
        return await asyncio.to_thread(mod._run_agent_sync, adapter, run, agent, None, _api_server=_api_server)

    mod._execute_run, mod._run_agent_sync = _execute_run, _run_agent_sync
    s.wlacz_strumien_panelu(mod)

    async def _uruchom():
        run = _Run()
        await mod._execute_run(SimpleNamespace(_run_streams={run.run_id: run.queue}), run)
        await asyncio.sleep(0.05)
        return [run.queue.get_nowait() for _ in range(run.queue.qsize())]

    zd = asyncio.run(_uruchom())
    petle = [e for e in zd if e["event"] == "run.petla"]
    assert przerwania == [1] and len(petle) == 1 and petle[0]["gdzie"] == "mysl"
    assert "Actually" in petle[0]["probka"]


def test_cele_delegacji_zapisane_obok_manifestu(tmp_path, monkeypatch):
    """Hak po delegate_task zapisuje pełne cele i konteksty w katalogu delegacji (manifest Hermesa ucina cel do 300
    znaków, a panel z nich robi wyróżniki wierszy podagentów); zły identyfikator albo brak katalogu nic nie pisze."""
    import sys
    import types
    s = load()
    live = tmp_path / "live"
    (live / "deleg_177dbd37").mkdir(parents=True)
    modul = types.ModuleType("tools.delegation_live_log")
    modul.live_transcript_root = lambda: live
    monkeypatch.setitem(sys.modules, "tools", types.ModuleType("tools"))
    monkeypatch.setitem(sys.modules, "tools.delegation_live_log", modul)
    args = {"tasks": [{"goal": "A " * 400 + "pierwszy", "context": "k1"}, {"goal": "A " * 400 + "drugi"}]}
    wynik = json.dumps({"status": "dispatched", "delegation_id": "deleg_177dbd37", "goals": ["x", "y"]})
    s.hak_po_narzedziu(tool_name="delegate_task", args=args, result=wynik)
    zapis = json.loads((live / "deleg_177dbd37" / "jarvo-cele.json").read_text(encoding="utf-8"))
    assert [z["cel"].split()[-1] for z in zapis["zadania"]] == ["pierwszy", "drugi"] and zapis["zadania"][1]["kontekst"] == ""
    assert s.zapisz_cele_delegacji(args, json.dumps({"delegation_id": "deleg_zle"})) is None
    assert s.zapisz_cele_delegacji(args, json.dumps({"delegation_id": "deleg_aaaaaa11"})) is None   # brak katalogu
