"""Styk wtyczki zgód z Hermesem, CPythonem i biblioteką natywną."""
from __future__ import annotations

import base64
import importlib.util
import io
import json
import os
import subprocess
import types
from pathlib import Path

import pytest
import yaml

from zgody.plugin import ciaglosc as c, obraz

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


def _wynik_mcp(tekst: str) -> str:
    return json.dumps({"result": tekst}, ensure_ascii=False)


def test_middleware_przepuszcza_bez_obrazu_i_poza_mcp(monkeypatch):
    monkeypatch.setattr(obraz, "obraz_natywny", lambda: True)
    for nazwa, wynik in (("terminal", _wynik_mcp("MEDIA:/tmp/x.jpg")), ("mcp__phone__screen", _wynik_mcp("1 [Button]")),
                         ("mcp__phone__shot", {"_multimodal": True, "content": []})):
        assert obraz.obraz_mcp(tool_name=nazwa, args={}, next_call=lambda _a, w=wynik: w) is wynik
    brak = _wynik_mcp("MEDIA:/nie/ma/takiego.jpg\nopis")
    assert obraz.obraz_mcp(tool_name="mcp__phone__shot", args={}, next_call=lambda _a: brak) is brak


def test_middleware_bez_obrazu_w_modelu_zostawia_tekst(tmp_path, monkeypatch):
    monkeypatch.setattr(obraz, "obraz_natywny", lambda: False)
    wynik = _wynik_mcp(f"MEDIA:{tmp_path / 'a.jpg'}")
    assert obraz.obraz_mcp(tool_name="mcp__phone__shot", args={"phone": "third"}, next_call=lambda _a: wynik) is wynik


def test_bramka_bez_hermesa_to_tekst():
    assert obraz.obraz_natywny() in (True, False)
    if importlib.util.find_spec("tools") is None:
        assert obraz.obraz_natywny() is False


def test_rejestracja_middleware():
    zapisane = []

    class Ctx:
        def register_middleware(self, rodzaj, cb):
            zapisane.append((rodzaj, cb))

    obraz.zarejestruj(Ctx())
    assert zapisane == [("tool_execution", obraz.obraz_mcp)]
    manifest = yaml.safe_load((REPO / "zgody" / "plugin" / "plugin.yaml").read_text(encoding="utf-8"))
    assert manifest["provides_middleware"] == ["tool_execution"]


def test_shot_jako_obraz_z_tekstem_ekranu(tmp_path, monkeypatch):
    Image = pytest.importorskip("PIL.Image")
    monkeypatch.setattr(obraz, "obraz_natywny", lambda: True)
    maly, duzy = tmp_path / "shot.jpg", tmp_path / "ekran.png"
    Image.new("RGB", (360, 800), "white").save(maly, "JPEG", quality=60)
    Image.new("RGB", (2560, 1440), "white").save(duzy, "PNG")
    tekst = f"MEDIA:{maly}\njpeg 360x800 of the 720x1600 screen\n1 [Button] \"Pomiń\" @360,1500"
    wynik = obraz.obraz_mcp(tool_name="mcp__phone__shot", args={}, next_call=lambda _a: _wynik_mcp(tekst))
    assert wynik["_multimodal"] is True and wynik["content"][0] == {"type": "text", "text": tekst}
    url = wynik["content"][1]["image_url"]["url"]
    assert base64.b64decode(url.split(",", 1)[1]) == maly.read_bytes()                # mały JPEG bez przekodowania
    assert "Pomiń" in wynik["text_summary"] and "MEDIA:" in wynik["text_summary"]
    duza = obraz.koperta(_wynik_mcp(f"MEDIA:{duzy}"))
    with Image.open(io.BytesIO(base64.b64decode(duza["content"][1]["image_url"]["url"].split(",", 1)[1]))) as img:
        assert img.format == "JPEG" and max(img.size) == 1280
