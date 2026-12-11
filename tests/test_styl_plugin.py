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
