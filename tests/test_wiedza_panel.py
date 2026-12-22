"""Mózg: notatka z linkami i historią, szukanie, graf i uwaga do notatki jako szkic."""
import importlib.util
import json
import shutil
import sys
from pathlib import Path

import pytest

REPO = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(REPO / "wiedza"))
import wiedza as w  # noqa: E402

spec = importlib.util.spec_from_file_location("jarvo_wiedza_panel", REPO / "wiedza" / "plugin" / "dashboard" / "panel.py")
pm = importlib.util.module_from_spec(spec)
spec.loader.exec_module(pm)

GIT = shutil.which("git") is not None
FLEET = {"orchestrator": "jarvo", "agents": [
    {"name": "jarvo-web", "short": "Web", "title": "Web Senior Dev", "emoji": "🌐", "kind": "specialist", "description": "Strony i SEO.",
     "room": "devlab", "label": "Pracownia", "telegram_topic": "web", "autonomy_max": "A1", "skills": [], "scripts": []}]}


@pytest.fixture
def panel(tmp_path, monkeypatch):
    monkeypatch.setenv("WIEDZA_DZIS", "2026-09-30")
    root = tmp_path / "knowledge"
    fleet = tmp_path / "fleet.json"
    fleet.write_text(json.dumps(FLEET, ensure_ascii=False), encoding="utf-8")
    assert w.main(["--skarbiec", str(root), "--stan", str(tmp_path / "state"), "zasiej", "--fleet", str(fleet)]) == 0
    sk = w.Skarbiec(root, tmp_path / "state")
    sk.zapisz_plik("pojecia/audyt strony", w.sklej({"typ": "pojecie", "tagi": ["web"], "utworzono": "2026-09-30", "zmieniono": "2026-09-30", "status": "aktualna", "zrodlo": "karta t_1"},
        "# Audyt strony\n\n**Audyt strony to Lighthouse, axe i linkinator.**\n\nSzczegóły w [[agenci/jarvo-web/_hub-web|Web]].\n\n## Powiązane\n- hub: [[pojecia/_hub-pojecia]]\n- [[nie/ma]]\n"))
    w.dodaj_orzeczenie(sk, "jarvo-web", "Nie używaj innerHTML", "test")
    w.main(["--skarbiec", str(root), "--stan", str(tmp_path / "state"), "indeksuj"])
    return pm.Panel(root, tmp_path / "state")


def test_note_search(panel):
    n = panel.note("pojecia/audyt strony")
    assert n["tytul"] == "Audyt strony" and n["streszczenie"].startswith("Audyt strony to Lighthouse") and n["frontmatter"]["typ"] == "pojecie"
    wy = {l["cel"]: l for l in n["linki_wy"]}
    assert wy["agenci/jarvo-web/_hub-web"]["istnieje"] and wy["agenci/jarvo-web/_hub-web"]["tytul"].endswith("(jarvo-web)") and not wy["nie/ma"]["istnieje"]
    assert any(l["z"] == "pojecia/_hub-pojecia" and l["auto"] for l in n["linki_we"])
    assert n["zrodla"] == [{"tekst": "karta t_1", "sciezka": None}]
    assert (len(n["historia"]) >= 1) == GIT
    with pytest.raises(ValueError):
        panel.note("../../etc/passwd")
    with pytest.raises(FileNotFoundError):
        panel.note("pojecia/nie ma")
    assert panel.search("lighthouse axe")[0]["sciezka"] == "pojecia/audyt strony"
    assert panel.search("lighthouse", folder="agenci") == []
    g = panel.graph()
    assert any(n["id"] == "pojecia/audyt strony" for n in g["wezly"]) and any(l["z"] == "pojecia/audyt strony" for l in g["linki"])


def test_uwaga_do_notatki(panel):
    s = panel.add_remark("pojecia/audyt strony", "Brakuje informacji o Lighthouse CI.")
    assert s["szkic"].startswith("skrzynka/2026-09-30-czlowiek-poprawka-audyt-strony-")
    with pytest.raises(ValueError):
        panel.add_remark("pojecia/audyt strony", "za")
    szkic = w.Skarbiec(panel.skarbiec, panel.stan).wczytaj(s["szkic"])
    assert szkic.tytul == "Poprawka: Audyt strony" and "[[pojecia/audyt strony]]" in szkic.tresc
    assert szkic.fm["agent"] == "czlowiek"


def test_historia_notatki_z_polskimi_znakami(panel):
    """Historia notatki z gita dekodowana w UTF-8 (dawniej błąd 500 na „Ł” przy kodowaniu cp1250 na Windows)."""
    if not GIT:
        pytest.skip("brak git")
    w.dodaj_orzeczenie(w.Skarbiec(panel.skarbiec, panel.stan), "marki/Łódź Żółć", "Logo zawsze na białym tle", "test")
    historia = panel.note("orzeczenia/marki/łódź-żółć")["historia"]
    assert historia[0]["opis"] == "orzeczenie: łódź żółć" and len(historia) == 1
