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
    shutil.copy2(REPO / "wiedza" / "plugin" / "styl.py", w / "styl.py")
    spec = importlib.util.spec_from_file_location("_hermes_user_plugin.jarvo_styl_test", w / "__init__.py",
                                                  submodule_search_locations=[str(w)])
    mod = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = mod
    spec.loader.exec_module(mod)
    haki = {}

    class Ctx:
        def register_hook(self, nazwa, f): haki[nazwa] = f

    mod.register(Ctx())
    hak = haki["transform_llm_output"]
    wynik = hak(response_text="1. **Brak opłat** — działa bez subskrypcji. Kod `a — b` zostaje.")
    assert "—" not in wynik.replace("`a — b`", "") and "`a — b`" in wynik
    assert hak(response_text="Bez myślników.") is None
    assert "kind: standalone" in (w / "plugin.yaml").read_text(encoding="utf-8")
