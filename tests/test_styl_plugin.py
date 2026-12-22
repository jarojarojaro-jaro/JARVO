"""Wtyczka jarvo-styl (styl/plugin): straż stylu profilu trybu lekkiego, ładowana jak przez Hermesa z kopii buildu."""
from __future__ import annotations

import importlib.util
import shutil
import sys
import types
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


def test_czuwanie_wtyczka_rejestruje_haki_i_przekazuje_zapytania(monkeypatch):
    """Cienki Python czuwania: trzy haki cyklu zapytania i przekazanie api_request_id do Rusta."""
    m = _czuwanie_mod()
    wywolania = []
    wywolania_rutyn = []

    def wiedza(hermes, operacja, **dane):
        wywolania.append((hermes, operacja, dane))
        return True

    def rutyny(*args, **kwargs):
        wywolania_rutyn.append((args, kwargs))
        return False

    monkeypatch.setattr(m, "wiedza", wiedza)
    monkeypatch.setattr(m, "rutyny_po_wybudzeniu", rutyny)
    haki = {}

    class Ctx:
        def register_hook(self, nazwa, f):
            haki[nazwa] = f

    m.zarejestruj(Ctx())
    assert haki == {
        "pre_api_request": m.przed_zapytaniem,
        "post_api_request": m.po_zapytaniu,
        "api_request_error": m.po_zapytaniu,
    }
    assert wywolania_rutyn == [((), {})]
    haki["pre_api_request"](api_request_id="a", session_id="s")
    haki["post_api_request"](api_request_id="b", session_id="s")
    haki["api_request_error"](api_request_id=None)
    haki["pre_api_request"]()
    assert wywolania == [
        ({}, "hak", {"nazwa": "przed_zapytaniem", "args": {"api_request_id": "a"}}),
        ({}, "hak", {"nazwa": "po_zapytaniu", "args": {"api_request_id": "b"}}),
        ({}, "hak", {"nazwa": "po_zapytaniu", "args": {"api_request_id": None}}),
        ({}, "hak", {"nazwa": "przed_zapytaniem", "args": {"api_request_id": ""}}),
    ]

    # błąd owijania harmonogramu nie przerywa rejestracji haków
    def wybuch():
        raise RuntimeError("brak cron")

    monkeypatch.setattr(m, "rutyny_po_wybudzeniu", wybuch)
    haki2 = {}

    class Ctx2:
        def register_hook(self, nazwa, f):
            haki2[nazwa] = f

    m.zarejestruj(Ctx2())
    assert haki2 == {
        "pre_api_request": m.przed_zapytaniem,
        "post_api_request": m.po_zapytaniu,
        "api_request_error": m.po_zapytaniu,
    }


def test_rutyny_na_macu_czekaja_na_pelne_wybudzenie(monkeypatch):
    """12.12: brief ruszył w ciemnym wybudzeniu Maca na baterii i czytał prompt kawałkami między snami przez 2 h.
    Cienki Python owija `get_due_jobs`; `StanSnu`, `ciemne` i `rutyny_czekaja` są w Ruście
    (`rust/jarvo-wiedza/src/czuwanie_testy.rs`). Poza macOS bez zmian."""
    m = _czuwanie_mod()
    monkeypatch.setattr(m, "sys", types.SimpleNamespace(platform="darwin"))
    wyniki = [True, True, False, False, False, False]
    zapytania = []

    def wiedza(hermes, operacja, **dane):
        zapytania.append((hermes, operacja, dane))
        assert (hermes, operacja, dane) == ({}, "hak", {"nazwa": "rutyny_czekaja", "args": {}})
        return wyniki.pop(0)

    monkeypatch.setattr(m, "wiedza", wiedza)
    wolania = []

    class Sched:
        def get_due_jobs(self, *args, **kwargs):
            wolania.append((args, kwargs))
            return [{"id": "brief"}]

    sched = Sched()
    assert m.rutyny_po_wybudzeniu(sched) is True
    assert getattr(sched.get_due_jobs, m.ZNACZNIK_RUTYN, False) is True
    assert m.rutyny_po_wybudzeniu(sched) is False                          # idempotentne
    assert sched.get_due_jobs() == [] and wolania == []                    # ciemne wybudzenie: rutyna czeka
    assert sched.get_due_jobs() == [] and wolania == []                    # pamięć stanu 10 s
    assert sched.get_due_jobs() == [{"id": "brief"}] and wolania == [((), {})]  # pełne wybudzenie: rutyna rusza
    assert sched.get_due_jobs() == [{"id": "brief"}] and len(wolania) == 2     # wygaszony ekran / Mac bez monitora
    assert sched.get_due_jobs() == [{"id": "brief"}] and len(wolania) == 3     # błąd pmset: bez zmian
    assert sched.get_due_jobs(1, x=2) == [{"id": "brief"}]
    assert wolania[-1] == ((1,), {"x": 2})
    assert len(zapytania) == 6 and wyniki == []

    # brak/niewywoływalny get_due_jobs albo już owinięty: False bez zmiany
    assert m.rutyny_po_wybudzeniu(types.SimpleNamespace()) is False
    assert m.rutyny_po_wybudzeniu(types.SimpleNamespace(get_due_jobs=None)) is False

    def juz_owiniety(*args, **kwargs):
        return [{"id": "stare"}]

    setattr(juz_owiniety, m.ZNACZNIK_RUTYN, True)
    assert m.rutyny_po_wybudzeniu(types.SimpleNamespace(get_due_jobs=juz_owiniety)) is False

    # poza macOS bez zmian
    monkeypatch.setattr(m, "sys", types.SimpleNamespace(platform="linux"))
    assert m.rutyny_po_wybudzeniu(Sched()) is False


def test_rutyny_po_wybudzeniu_bez_modulu_importuje_cron_scheduler(monkeypatch):
    """`rutyny_po_wybudzeniu()` bez modułu bierze `cron.scheduler.get_due_jobs` (takt harmonogramu Hermesa)."""
    m = _czuwanie_mod()
    monkeypatch.setattr(m, "sys", types.SimpleNamespace(platform="darwin"))
    wywolania = []

    def wiedza(hermes, operacja, **dane):
        wywolania.append((hermes, operacja, dane))
        return False

    monkeypatch.setattr(m, "wiedza", wiedza)
    cron = types.ModuleType("cron")
    scheduler = types.ModuleType("cron.scheduler")
    wolania = []

    def get_due_jobs(*args, **kwargs):
        wolania.append((args, kwargs))
        return [{"id": "brief"}]

    scheduler.get_due_jobs = get_due_jobs
    cron.scheduler = scheduler
    monkeypatch.setitem(sys.modules, "cron", cron)
    monkeypatch.setitem(sys.modules, "cron.scheduler", scheduler)
    assert m.rutyny_po_wybudzeniu() is True
    assert getattr(scheduler.get_due_jobs, m.ZNACZNIK_RUTYN, False) is True
    assert scheduler.get_due_jobs() == [{"id": "brief"}] and wolania == [((), {})]
    assert wywolania == [({}, "hak", {"nazwa": "rutyny_czekaja", "args": {}})]
