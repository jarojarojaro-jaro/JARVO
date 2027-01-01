"""Prawdziwy strumień Hermesa z atrapą dostawcy. Osobny proces, bo wtyczka zmienia klasy bramy."""
import asyncio
import json
import os
import subprocess
import sys
import threading
import time
from pathlib import Path
from types import SimpleNamespace as NS
from unittest.mock import Mock, patch


DIAGNOZA = ("Brak myśli z kanonicznej tury. Sprawdź drogę _execute_run → observe_api_turn → TurnRunner, "
            "właściciela sesji oraz callbacki ustawiane przed run_conversation.")


async def proba(pole):
    from agent.chat_completion_helpers import _StreamingCall
    from agent.stream_delivery import StreamDeliveryMixin
    from agent.think_scrubber import StreamingThinkScrubber
    from gateway import session_api_turn as api
    from gateway.config import Platform
    from gateway.platforms import api_server_runs as runs
    from gateway.run_turn_runner import TurnRunner, TurnContext
    from sesje import plugin

    assert plugin.wlacz_strumien_panelu(), DIAGNOZA
    assert plugin.wlacz_argumenty_na_zywo()
    bariera = threading.Barrier(2, timeout=10)

    async def rozmowa(sid, mysl, odpowiedz):
        rid, aid = 'run_' + sid, 'admission_' + sid
        kolejka = runs._RunStream()
        adapter = Mock(_run_streams={rid: kolejka}, _shutdown_interrupted_run_ids=set(), _stopping_run_ids=set(),
                       _model_routes={}, _active_run_agents={}, _active_run_tasks={}, _run_approval_sessions={})
        adapter._select_agent_runtime.return_value = ('muse', None, None, None)
        adapter._sanitize_runtime_metadata.return_value = {}
        adapter._make_run_event_callback.return_value = lambda typ, nazwa, *a, **kw: loop.call_soon_threadsafe(
            kolejka.put_nowait, {'event': typ, 'tool': nazwa, 'run_id': rid})
        zd = NS(lock=threading.Lock(), observers=set(), execution={'admission_id': aid, 'execution_generation': 1})
        live = NS(event_stream=zd)
        store = NS(admissions=NS(get=lambda **kw: None), sessions=NS(get=lambda _: NS(runtime_generation=1)))
        authority = NS(sessions={sid: live}, waiters={}, persistence=store, logical_owner=lambda s: s,
                       with_running_generation=lambda s, g, f: f(), _publish_pending=Mock(), adopt_agent=Mock(),
                       publish_execution=lambda s, g, t, p: api.publish_api_event(authority, s, t, p))
        run = runs._RunLaunch(adapter, rid, kolejka, sid, None, True, '?', [], False, {}, None,
                              admission=(authority, NS(session_id=sid), {'admission_id': aid, 'status': 'queued'}))
        loop = asyncio.get_running_loop()
        kod = f'print("{sid}")\n'

        class Agent(StreamDeliveryMixin):
            provider, model, api_mode, base_url = 'custom', 'muse', 'chat_completions', 'https://example.invalid'
            session_id, session_completion_tokens = sid, 0
            _stream_callback = tool_gen_callback = None
            _interrupt_requested = False
            _stream_think_scrubber = StreamingThinkScrubber()
            _stream_diag_init = dict
            _touch_activity = Mock()
            def interrupt(self):
                self._interrupt_requested = True

            def model_odpowiada(self, delty, koniec='stop'):
                self._reset_stream_delivery_tracking()
                wywolanie = _StreamingCall(self, {'model': self.model}, None)
                wywolanie._chat_stream_created = Mock()
                def strumien(_):
                    yield NS(choices=[], model_extra={"prompt_progress": {"processed": 12, "total": 31}})
                    for d in delty:
                        yield NS(choices=[NS(delta=NS(**d), finish_reason=None)])
                    yield NS(choices=[NS(delta=NS(), finish_reason=koniec)])
                wywolanie._open_chat_stream = strumien
                wywolanie._call_chat_completions(0)

            def run_conversation(self, wiadomosc, **kw):
                bariera.wait()
                if pole == 'petla':
                    self.model_odpowiada([{'reasoning_content': (mysl + '\n') * 300}])
                else:
                    delty = ([{'content': t} for t in ('<thi', 'nk>', mysl, '</thi', 'nk>')]
                             if pole == 'think' else [{pole: mysl}])
                    if pole == 'reasoning_content':
                        args = json.dumps({'path': sid + '.py', 'content': kod})
                        delty += [{'tool_calls': [NS(index=0, id='call', type='function',
                                   function=NS(name='write_file', arguments=args))]}]
                        self.model_odpowiada(delty, 'tool_calls')
                        self.tool_start_callback('call', 'write_file', json.loads(args))
                        time.sleep(0.27)  # drugi pomiar tempa po minimalnym oknie 0,25 s
                        delty = []
                    self.model_odpowiada([*delty, {'content': odpowiedz}])
                return {'final_response': odpowiedz, 'interrupted': self._interrupt_requested}

        agent = Agent()
        runner = Mock(session_authorities=None, session_authority=authority, _provider_routing=None, config=None)
        runner._show_reasoning_for_source.return_value = False
        runner._resolve_session_agent_runtime.return_value = (agent.model, {'provider': agent.provider})
        runner._resolve_turn_agent_config.return_value = {'model': agent.model, 'runtime': {}}
        runner._consume_pending_turn_sidecar_notes.return_value = []
        ctx = TurnContext(session_id=sid, session_key=sid, source=NS(platform=Platform.API_SERVER, chat_id=sid),
                          user_config={}, message='?', _hooks_ref=NS(loaded_hooks=[]), resolve_display_setting=lambda *a: False)
        tura = TurnRunner(runner, ctx)
        tura._resolve_turn_agent = lambda *a: (agent, False)
        tura._load_turn_history = lambda *a: ([], None, [])
        tura._prepare_turn_message = lambda _: (None, None)
        tura._native_image_run_message = lambda: '?'
        tura._attach_session_title_callback = tura._finish_stream_consumer = Mock()
        tura._sync_session_after_run = lambda _: (False, sid, 0)

        async def wykonaj():
            api.api_execution.set({'adapter': adapter, 'settings': {}, 'live': live})
            try:
                authority.wynik = await asyncio.to_thread(tura._run_sync_scoped)
            finally:
                authority.waiters[aid].set_result(None)

        zadania = []
        authority._schedule = lambda ref: zadania.append(asyncio.create_task(wykonaj()))
        serwer = NS(_redact_api_error_text=str, _ProviderAuthResolutionError=PermissionError)
        await runs._execute_run(adapter, run, _api_server=serwer)
        await asyncio.gather(*zadania)
        await asyncio.sleep(0)
        zdarzenia = [e for _, e in kolejka.backlog if e]
        typy = [e['event'] for e in zdarzenia]
        assert all(e['run_id'] == rid for e in zdarzenia)
        def tekst(typ):
            return ''.join(e['delta'] for e in zdarzenia if e['event'] == typ)
        assert 'reasoning.delta' in typy, DIAGNOZA
        assert typy.index('run.prefill') < typy.index('reasoning.delta')
        assert [(e['processed'], e['total']) for e in zdarzenia if e['event'] == 'run.prefill'][0] == (12, 31)
        if pole == 'petla':
            assert typy.count('run.petla') == 1 and typy[-1] == 'run.cancelled'
        else:
            assert typy[-1] == 'run.completed', zdarzenia[-1]
            assert tekst('reasoning.delta') == mysl and tekst('message.delta') == odpowiedz
            assert typy.index('reasoning.delta') < typy.index('message.delta')
            if pole == 'reasoning_content':
                assert typy.index('tool.generating') < typy.index('tool.args') < typy.index('tool.started')
                assert tekst('tool.args') == kod and 'run.tempo' in typy
        assert not getattr(agent, '_jarvo_argumenty', None) and agent.tool_gen_callback is None

    with patch.object(api, '_settled_api_result', lambda a, _: (a.wynik, {})), \
            patch('gateway.run._current_max_iterations', return_value=3), patch('gateway.user_device_bridge.bind_turn', return_value=None):
        await asyncio.gather(rozmowa('pl', 'Sprawdzam po kolei wszystkie możliwości.', 'Tak.'),
                             rozmowa('en', 'I am checking each of the possibilities.', 'Yes.'))
    assert not plugin._PRZEBIEGI_SESJI


if __name__ == '__main__':
    sys.path[:0] = [os.environ['JARVO_TEST_HERMES_SRC'], str(Path(__file__).resolve().parents[1])]
    asyncio.run(proba(sys.argv[1]))
else:
    import pytest

    @pytest.mark.parametrize('pole', ['reasoning_content', 'reasoning', 'think', 'petla'])
    def test_strumien_kanoniczny(tmp_path, pole):
        src = os.environ.get('JARVO_TEST_HERMES_SRC')
        python = os.environ.get('JARVO_HERMES_PYTHON')
        if not src:
            pin = json.loads((Path(__file__).parents[1] / 'vendor/natywne.lock.json').read_text('utf-8'))['hermes']['commit']
            src = Path.home() / '.local/share/jarvo/program/hermes' / pin[:12]
            python = python or src / '.venv/bin/python'
            if not Path(python).is_file() or not src.is_dir():
                pytest.skip('ustaw JARVO_TEST_HERMES_SRC i JARVO_HERMES_PYTHON')
        env = dict(os.environ, HERMES_HOME=str(tmp_path), HOME=str(tmp_path), JARVO_TEST_HERMES_SRC=str(src))
        subprocess.run([python or sys.executable, __file__, pole], env=env, cwd=tmp_path, check=True, timeout=60)

    def test_kolejka_jednej_sesji_i_ponownie_uzyty_agent():
        from test_sesje import load
        s = load()
        oryginal, pierwsza, druga = [], [], []
        agent = NS(reasoning_callback=oryginal.append)
        zd = NS(execution={'admission_id': 'a', 'execution_generation': 2})
        authority = NS(sessions={'s': NS(event_stream=zd)})
        adapter = NS(_run_streams={'a', 'b'})

        class Tura:
            def _run_conversation_with_approval(self, agent, tekst):
                agent.reasoning_callback(tekst)
                raise InterruptedError

        async def wykonaj(_, run):
            if run.run_id == 'a':
                await mod._execute_run(adapter, przebieg('b', druga))
            else:
                tura = Tura()
                for generacja, tekst in [(1, 'stara'), (2, 'pierwsza'), (2, 'second')]:
                    tura._approval_owner = (authority, 's', generacja)
                    if tekst == 'second':
                        zd.execution['admission_id'] = 'b'
                    with pytest.raises(InterruptedError):
                        tura._run_conversation_with_approval(agent, tekst)
                    agent.reasoning_callback('poza')

        def przebieg(rid, lista):
            return NS(owner=adapter, run_id=rid, put_event=lista.append,
                      admission=(authority, NS(session_id='s'), {'admission_id': rid}))

        mod = NS(_execute_run=wykonaj)
        assert s.wlacz_strumien_panelu(mod, Tura) and not s.wlacz_strumien_panelu(mod, Tura)
        asyncio.run(mod._execute_run(adapter, przebieg('a', pierwsza)))
        assert [e['delta'] for e in pierwsza] == ['pierwsza'], DIAGNOZA
        assert [e['delta'] for e in druga] == ['second']
        assert oryginal == ['stara', 'poza', 'pierwsza', 'poza', 'second', 'poza']
        assert not s._PRZEBIEGI_SESJI
