"""Pulpit: styk Hermesa z hakiem i procesem silnika bez ekranu X11."""
import importlib.util
import os
import sys
import textwrap
from types import SimpleNamespace

import pytest

from conftest import REPO


def _wtyczka():
    spec = importlib.util.spec_from_file_location("jarvo_pulpit_test", REPO / "pulpit" / "plugin" / "__init__.py")
    m = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(m)
    return m


@pytest.fixture
def wtyczka(tmp_path, monkeypatch):
    monkeypatch.setenv("JARVO_ROOT", str(tmp_path / "root"))
    monkeypatch.delenv("HERMES_KANBAN_TASK", raising=False)
    return _wtyczka()


@pytest.mark.posix_only
def test_rozmowa_z_silnikiem_atrapa(wtyczka, tmp_path, monkeypatch):
    """Wtyczka ↔ silnik: wywołanie `jarvo skrypt silnik <ekran>`, wiersz gotowości, polecenie z id i odpowiedź."""
    atrapa = tmp_path / "jarvo"
    atrapa.write_text(f"#!{sys.executable}\n" + textwrap.dedent("""
        import json, sys
        assert sys.argv[1:] == ["skrypt", "silnik", ":99"], sys.argv
        print(json.dumps({"ok": True, "gotowy": True}), flush=True)
        for nr, linia in enumerate(sys.stdin, 1):
            p = json.loads(linia)
            a = p["argumenty"]
            assert p["id"] == nr
            if a["akcja"] == "klik":
                assert a["numer"] == 3
            odp = {"ok": True, "tekst": "akcja " + a["akcja"], "id": p["id"]}
            if a["akcja"] == "zobacz":
                odp.update(obraz="QUJD", szer=1280, wys=720)
            print(json.dumps(odp, ensure_ascii=False), flush=True)
    """), encoding="utf-8")
    atrapa.chmod(0o755)
    monkeypatch.setenv("JARVO_PULPIT_BIN", str(atrapa))
    monkeypatch.setenv("HERMES_HOME", str(tmp_path / "hh"))
    monkeypatch.setenv("JARVO_PULPIT_DISPLAY", ":99")
    try:
        assert wtyczka.obsluz({"akcja": "okna"}) == "akcja okna"
        w = wtyczka.obsluz({"akcja": "zobacz"}, session_id="s1")
        assert w["_multimodal"] and w["content"][1]["image_url"]["url"].endswith("QUJD")
        assert wtyczka.obsluz({"akcja": "klik", "numer": 3}, session_id="s1") == "akcja klik"
    finally:
        wtyczka._koniec()
    assert wtyczka._STAN["silnik"].p.returncode == 0


@pytest.mark.posix_only
def test_obsluz_zajete_i_zla_akcja(wtyczka, monkeypatch):
    klucze = []
    monkeypatch.setattr(wtyczka, "zajmij", lambda klucz: klucze.append(klucz) or "pulpit zajęty: test")
    assert wtyczka.obsluz({"akcja": "klik", "numer": 1}, session_id="s") == "ODMOWA: pulpit zajęty: test"
    assert wtyczka.obsluz({"akcja": "rm"}).startswith("BŁĄD pulpit: akcja")
    assert klucze == [f"{os.getpid()}:s"] and wtyczka._STAN["silnik"] is None


@pytest.mark.posix_only
def test_wynik_obraz_jako_multimodal(wtyczka, tmp_path, monkeypatch):
    def katalog(nazwa, stary):
        assert (nazwa, stary) == ("cache/images", "image_cache")
        return tmp_path / "obrazy"

    monkeypatch.setitem(sys.modules, "hermes_constants", SimpleNamespace(get_hermes_dir=katalog))
    tool = SimpleNamespace(_should_route_through_aux_vision=lambda: False)
    monkeypatch.setitem(sys.modules, "tools.computer_use.tool", tool)
    odp = {"ok": True, "tekst": "lista", "obraz": "QUJD"}
    w = wtyczka.wynik(odp)
    assert w["_multimodal"] and w["meta"]["zrzut"].startswith(str(tmp_path / "obrazy"))
    tool._should_route_through_aux_vision = lambda: True
    assert "vision_analyze" in wtyczka.wynik(odp)


@pytest.mark.posix_only
def test_zamek_pulpitu(wtyczka, monkeypatch):
    monkeypatch.setenv("HERMES_HOME", "/x/profiles/jarvo-wideo")
    monkeypatch.setenv("HERMES_KANBAN_TASK", "t_9")
    assert wtyczka.zajmij("a", teraz=1000.0) is None
    assert wtyczka.zajmij("a", teraz=1010.0) is None                  # to samo zadanie działa dalej
    powod = wtyczka.zajmij("b", teraz=1050.0)
    assert powod and "jarvo-wideo (zadanie t_9)" in powod and "40 s temu" in powod and "80 s" in powod
    assert wtyczka.zajmij("b", teraz=1010.0 + wtyczka.ZAJETE_S + 1) is None    # po ciszy inne zadanie przejmuje


@pytest.mark.posix_only
def test_program_z_manifestu_bez_instalacji(wtyczka):
    with pytest.raises(RuntimeError, match="brak instalacji natywnej"):
        wtyczka.program_z_manifestu("kdenlive")


@pytest.mark.skipif(sys.platform != "linux", reason="pulpit działa na ekranie X11 Linuksa")
def test_dostepny_nowego_silnika(wtyczka, tmp_path, monkeypatch):
    """Bez binarki jarvo nie ma pulpitu; ekran i biblioteki sprawdza test w rust/jarvo-pulpit."""
    monkeypatch.setenv("JARVO_PULPIT_DISPLAY", ":99")
    monkeypatch.setenv("JARVO_PULPIT_BIN", str(tmp_path / "brak-jarvo"))
    narzedzie = {}
    wtyczka.register(SimpleNamespace(register_tool=narzedzie.update))
    assert narzedzie["handler"] is wtyczka.obsluz and narzedzie["schema"] == wtyczka.SCHEMAT
    assert narzedzie["check_fn"]() is False
