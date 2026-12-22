"""Pulpit serwera (docs/PULPIT.md): zasady silnika, wynik dla modelu, zamek pulpitu, rozmowa z silnikiem i build.

Bez ekranu: części silnika, które potrzebują X11 (Gdk, Wnck, AT-SPI, XTEST), zastępują atrapy; prawdziwy ekran
sprawdza próba na żywo z docs/PULPIT.md.
"""
from __future__ import annotations

import base64
import importlib.util
import json
import sys
import textwrap

import pytest

from conftest import REPO

sys.path.insert(0, str(REPO / "pulpit" / "plugin"))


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


# ------------------------------------------------------------------------------------------------ zasady silnika

# ------------------------------------------------------------------------------------------------ wtyczka
# Wtyczka pulpitu steruje ekranem X11 serwera i trzyma zamek przez fcntl.flock; build włącza ją tylko na Linuksie
# (test_build_linux_wlacza_pulpit_tylko_z_flaga), a Windows nie ma modułu fcntl, więc jej testy biegną na POSIX.

@pytest.mark.posix_only
def test_wynik_obraz_jako_multimodal(wtyczka, tmp_path, monkeypatch):
    monkeypatch.setenv("HERMES_HOME", str(tmp_path / "hh"))
    b64 = base64.b64encode(b"\xff\xd8\xff jpeg").decode()
    w = wtyczka.wynik({"ok": True, "tekst": "lista", "obraz": b64, "szer": 1280, "wys": 720})
    assert w["_multimodal"] is True and w["content"][0]["type"] == "text"
    assert w["content"][1]["image_url"]["url"] == f"data:image/jpeg;base64,{b64}"
    assert "zrzut: " in w["text_summary"] and w["meta"]["szer"] == 1280
    zrzuty = list((tmp_path / "hh" / "cache" / "images").glob("pulpit_*.jpg"))
    assert len(zrzuty) == 1 and zrzuty[0].read_bytes() == b"\xff\xd8\xff jpeg"
    monkeypatch.setattr(wtyczka, "_obraz_natywnie", lambda: False)
    tekst = wtyczka.wynik({"ok": True, "tekst": "lista", "obraz": b64})
    assert isinstance(tekst, str) and "vision_analyze" in tekst
    assert wtyczka.wynik({"ok": False, "odmowa": True, "blad": "płatność"}) == "ODMOWA: płatność"
    assert wtyczka.wynik({"ok": True, "tekst": "ok klik"}) == "ok klik"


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
def test_obsluz_zajete_i_zla_akcja(wtyczka, monkeypatch):
    monkeypatch.setattr(wtyczka, "zajmij", lambda klucz: "pulpit zajęty: test")
    assert wtyczka.obsluz({"akcja": "klik", "numer": 1}, session_id="s") == "ODMOWA: pulpit zajęty: test"
    assert wtyczka.obsluz({"akcja": "rm"}).startswith("BŁĄD pulpit: akcja")


@pytest.mark.posix_only
def test_rozmowa_z_silnikiem_atrapa(wtyczka, tmp_path, monkeypatch):
    """Wtyczka ↔ silnik: wywołanie `jarvo skrypt silnik <ekran>`, wiersz gotowości, polecenie z id i odpowiedź."""
    atrapa = tmp_path / "jarvo"
    atrapa.write_text(f"#!{sys.executable}\n" + textwrap.dedent("""
        import json, sys
        assert sys.argv[1:3] == ["skrypt", "silnik"], sys.argv
        print(json.dumps({"ok": True, "gotowy": True}), flush=True)
        for linia in sys.stdin:
            p = json.loads(linia)
            a = p["argumenty"]
            odp = {"ok": True, "tekst": "akcja " + a["akcja"], "id": p["id"]}
            if a["akcja"] == "zobacz":
                odp.update(obraz="QUJD", szer=1280, wys=720)
            print(json.dumps(odp, ensure_ascii=False), flush=True)
    """), encoding="utf-8")
    atrapa.chmod(0o755)
    monkeypatch.setenv("JARVO_PULPIT_BIN", str(atrapa))
    monkeypatch.setenv("HERMES_HOME", str(tmp_path / "hh"))
    try:
        assert wtyczka.obsluz({"akcja": "okna"}) == "akcja okna"
        w = wtyczka.obsluz({"akcja": "zobacz"}, session_id="s1")
        assert w["_multimodal"] and w["content"][1]["image_url"]["url"].endswith("QUJD")
        assert wtyczka.obsluz({"akcja": "klik", "numer": 3}, session_id="s1") == "akcja klik"
    finally:
        wtyczka._koniec()


@pytest.mark.skipif(sys.platform != "linux", reason="pulpit działa na ekranie X11 Linuksa")
def test_dostepny_nowego_silnika(wtyczka, tmp_path, monkeypatch):
    """dostepny() sprawdza binarkę jarvo, ekran X11 i gi bez wymagania /usr/bin/python3 ani silnik.py."""
    binarka = tmp_path / "jarvo"
    binarka.write_text("#!/bin/sh\nexit 0\n", encoding="utf-8")
    binarka.chmod(0o755)
    venv = tmp_path / "venv"
    gi = venv / "lib" / "python3.12" / "site-packages" / "gi"
    gi.mkdir(parents=True)
    (gi / "__init__.py").write_text("", encoding="utf-8")
    py = venv / "bin" / "python3"
    py.parent.mkdir(parents=True)
    py.write_text("", encoding="utf-8")

    monkeypatch.setenv("JARVO_PULPIT_BIN", str(binarka))
    monkeypatch.setenv("JARVO_PULPIT_DISPLAY", ":99")
    monkeypatch.setenv("JARVO_HERMES_PYTHON", str(py))
    assert wtyczka.dostepny() is True

    monkeypatch.setenv("JARVO_PULPIT_BIN", str(tmp_path / "brak-jarvo"))
    assert wtyczka.dostepny() is False

    monkeypatch.setenv("JARVO_PULPIT_BIN", str(binarka))
    pusty_venv = tmp_path / "pusty-venv"
    pusty_py = pusty_venv / "bin" / "python3"
    pusty_py.parent.mkdir(parents=True)
    pusty_py.write_text("", encoding="utf-8")
    (pusty_venv / "pyvenv.cfg").write_text("include-system-site-packages = false\n", encoding="utf-8")
    monkeypatch.setenv("JARVO_HERMES_PYTHON", str(pusty_py))
    assert wtyczka.dostepny() is False


@pytest.mark.posix_only
def test_program_z_manifestu_bez_instalacji(wtyczka):
    with pytest.raises(RuntimeError, match="brak instalacji natywnej"):
        wtyczka.program_z_manifestu("kdenlive")


# ------------------------------------------------------------------------------------------------ flota i build

