"""Styk wtyczki zgód z Hermesem, CPythonem i biblioteką natywną."""
from __future__ import annotations

import os
import subprocess
import types
from pathlib import Path

import pytest

from zgody.plugin import ciaglosc as c

REPO = Path(__file__).resolve().parents[1]

HERMES_SRC = os.environ.get("JARVO_TEST_HERMES_SRC")
HERMES_PY = os.environ.get("JARVO_HERMES_PYTHON")


class Agent:
    def _extract_reasoning(self, m):
        return m.reasoning


def hermes_finish(agent, *, assistant_message, finish_reason, messages, **_):
    """Jak Hermes: przy pustej treści i stop awansuje rozumowanie, inaczej (pusto) idzie drabiną pustej odpowiedzi."""
    awans = agent._extract_reasoning(assistant_message) if finish_reason == "stop" and not assistant_message.content else None
    return "koniec: " + awans if awans else ("drabina" if not assistant_message.content else assistant_message.content)


def msg(content=None, reasoning="myślę, co dalej", tool_calls=None):
    return types.SimpleNamespace(content=content, reasoning=reasoning, tool_calls=tool_calls)


PRACA = [{"role": "user", "content": "zrób"}, {"role": "assistant", "tool_calls": [1]}, {"role": "tool", "content": "ok"}]
ROZMOWA = [{"role": "user", "content": "cześć"}]


def test_w_trakcie_pracy_samo_rozumowanie_idzie_dalej():
    f = c.owin(hermes_finish)
    agent = Agent()
    assert f(agent, assistant_message=msg(), finish_reason="stop", messages=PRACA) == "drabina"
    assert agent._extract_reasoning(msg()) == "myślę, co dalej"           # przywrócone po wywołaniu
    for n, wynik in ((4, "drabina"), (5, "koniec: myślę, co dalej")):
        assert f(agent, assistant_message=msg(), finish_reason="stop", messages=iter(PRACA + ROZMOWA * n)) == wynik
    agent._extract_reasoning = lambda m: "własne"

    def przerwij(agent, **kw):
        assert agent._extract_reasoning(msg()) is None
        raise ValueError("przerwana tura")

    with pytest.raises(ValueError, match="przerwana tura"):
        c.owin(przerwij)(agent, assistant_message=msg(), finish_reason="stop", messages=PRACA)
    assert agent._extract_reasoning(msg()) == "własne"


def test_rozmowa_bez_narzedzi_i_zwykla_odpowiedz_bez_zmian():
    f = c.owin(hermes_finish)
    assert f(Agent(), assistant_message=msg(), finish_reason="stop", messages=ROZMOWA) == "koniec: myślę, co dalej"
    assert f(Agent(), assistant_message=msg("Gotowe."), finish_reason="stop", messages=PRACA) == "Gotowe."
    assert f(Agent(), assistant_message=msg(), finish_reason="length", messages=PRACA) == "drabina"
    assert c.owin(f) is f                                                   # bez podwójnego owinięcia


@pytest.mark.skipif(not HERMES_PY, reason="bez Pythona Hermesa (JARVO_HERMES_PYTHON)")
def test_owija_petle_prawdziwego_hermesa():
    """27.11 21:17: owinięcie z samym **kw dało w pętli Hermesa „'_LoopState' object has no attribute 'kw'” przy każdej
    odpowiedzi tekstowej (`_run_phase` podaje argumenty po sygnaturze), więc sprawdzamy sygnaturę tak jak pętla."""
    kod = ("import importlib.util,sys,inspect,dataclasses; s=importlib.util.spec_from_file_location('c', sys.argv[1]); "
           "m=importlib.util.module_from_spec(s); s.loader.exec_module(m); from agent import conversation_loop as cl; "
           "stara=cl.finish_text_response; assert m.zarejestruj(); f=cl.finish_text_response; "
           "assert getattr(f, m.ZNACZNIK) and f is not stara; "
           "p=lambda fn: tuple(n for n in inspect.signature(fn).parameters if n != 'agent'); "
           "assert p(f) == p(stara), p(f); pola={x.name for x in dataclasses.fields(cl._LoopState)}; "
           "assert set(p(f)) <= pola, set(p(f)) - pola; assert f.__name__ == 'finish_text_response'; print('ok')")
    wynik = subprocess.run([HERMES_PY, "-c", kod, str(REPO / "zgody" / "plugin" / "ciaglosc.py")],
                           capture_output=True, text=True, cwd=HERMES_SRC or None, timeout=120)
    assert wynik.stdout.strip() == "ok", wynik.stderr[-2000:]
