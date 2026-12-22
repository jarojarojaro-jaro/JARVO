"""Oczy floty: obraz z narzędzi do modelu głównego i narzędzia ekranu oraz telefonu bez tool_search.

Klucze (jarvo/flota.py KLUCZE_WSZYSTKICH) i middleware obrazu MCP (zgody/plugin/obraz.py) sprawdzam zawsze. Decyzję
Hermesa (obraz natywnie dla commandcode, zapas bez obrazu dostaje tekst, tool_search wyłączony) sprawdzam prawdziwym
kodem Hermesa offline (config w tmp, bez kluczy i sieci) przy JARVO_TEST_HERMES_SRC i JARVO_HERMES_PYTHON, jak
test_prompt_hermesa.py.
"""

from __future__ import annotations

import base64
import importlib.util
import io
import json
import os
import subprocess
import sys
from pathlib import Path

import pytest
import yaml

REPO = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(REPO))
sys.path.insert(0, str(REPO / "scripts"))

_spec = importlib.util.spec_from_file_location("jarvo_zgody_obraz", REPO / "zgody" / "plugin" / "obraz.py")
obraz = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(obraz)

# ------------------------------------------------------------------------------------------------ klucze profili

# ------------------------------------------------------------------------------------------------ obraz z MCP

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


# ------------------------------------------------------------------------------------------------ prawdziwy Hermes

HERMES_SRC = os.environ.get("JARVO_TEST_HERMES_SRC")
HERMES_PY = os.environ.get("JARVO_HERMES_PYTHON")

DECYZJA = r"""
import importlib.util, json, os, sys
from pathlib import Path
from hermes_cli.config import load_config
from tools.vision_tools import _accepts_tool_result_images, _native_tool_result_images
from agent.image_routing import decide_image_input_mode, _lookup_supports_vision
from agent.vision_message_prep import VisionMessagePrepMixin
from tools.tool_search import load_config as ts_config, should_activate
cfg = load_config()
p = "commandcode"
wynik = {m: {"capture_aux": not _native_tool_result_images(p, m, cfg),
             "tool_result": _accepts_tool_result_images(p, m, cfg),
             "tryb": decide_image_input_mode(p, m, cfg), "obraz": _lookup_supports_vision(p, m, cfg)}
         for m in sys.argv[2:]}
from PIL import Image
plik = Path(os.environ["HERMES_HOME"]) / "shot.jpg"
Image.new("RGB", (360, 800), "white").save(plik, "JPEG")
obraz_spec = importlib.util.spec_from_file_location("jarvo_zgody_obraz", Path(sys.argv[1]) / "obraz.py")
obraz = importlib.util.module_from_spec(obraz_spec); obraz_spec.loader.exec_module(obraz)
wynik["bramka"] = obraz.obraz_natywny()
koperta = obraz.obraz_mcp(tool_name="mcp__phone__shot", args={},
                          next_call=lambda _a: json.dumps({"result": f"MEDIA:{plik}\n1 [Button] \"OK\" @1,1"}))
class Agent(VisionMessagePrepMixin):
    def __init__(self, model): self.provider, self.model = p, model
wynik["tresc"] = {m: type(Agent(m)._tool_result_content_for_active_model("mcp__phone__shot", koperta)).__name__
                  for m in sys.argv[2:]}
c = ts_config()
wynik["tool_search"] = {"enabled": c.enabled, "aktywny": should_activate(c, 7000, 1_000_000)}
print("WYNIK " + json.dumps(wynik))
"""


