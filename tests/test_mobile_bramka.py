"""Twórca aplikacji, etap 3: werdykt bramki (punkty, blokady, niezmierzone), testy wrogie na Androidzie przez adb
(atrapa adb) i iOS w GitHub Actions (atrapa API). Bez sieci, bez urządzenia, bez macOS."""

from __future__ import annotations

import io
import json
import sys
import zipfile
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "profiles" / "jarvo-mobile" / "scripts"))

import bramka  # noqa: E402


def zapisz(p: Path, dane) -> None:
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text(json.dumps(dane), encoding="utf-8")


@pytest.fixture
def app(tmp_path):
    zapisz(tmp_path / "out/jakosc/sprawdz.json", {"kontrole": [{"id": "TYPY", "ok": True, "opis": ""},
                                                              {"id": "J-TODO", "ok": True, "ostrz": True, "opis": "1"}]})
    zapisz(tmp_path / "out/zrzuty/zrzuty.json", {"wyniki": [{"trasa": "/"}], "bledy_lacznie": 0, "axe_powazne": 0})
    zapisz(tmp_path / "out/jakosc/wrogie/wrogie.json", {"wyniki": [
        {"id": "konsola", "status": "ok"}, {"id": "duza-czcionka", "status": "not_run", "dlaczego": "tylko urządzenie"}]})
    return tmp_path


def ocena(zle: dict | None = None) -> dict:
    zle = zle or {}
    return {"osie": [{"os": n, "zaliczona": n not in zle, "dowod": f"web/iphone-jasny/start.png ({n})",
                      "roznica": zle.get(n, ""), "poprawka": "zmiana" if n in zle else ""} for n in bramka.OSIE]}


def test_pass_i_niezmierzone(app):
    w = bramka.werdykt(app, 1, ocena())
    assert w["werdykt"] == "PASS" and w["wynik"] == 100 and w["warstwy"] == ["web"]
    assert any("android" in n for n in w["niezmierzone"]) and any("duza-czcionka" in n for n in w["niezmierzone"])
    assert "Niezmierzone" in bramka.werdykt_md(w)


def test_punkty_osi(app):
    w = bramka.werdykt(app, 1, ocena({8: "animacja w pętli"}))
    assert w["wynik"] == 95 and w["werdykt"] == "PASS" and len(w["roznice"]) == 1
    w = bramka.werdykt(app, 1, ocena({1: "logowanie na start", 7: "biały prostokąt w ciemnym"}))
    assert w["wynik"] == 100 - 8 - 5 and w["werdykt"] == "REVISE" and len(w["roznice"]) == 2
    w = bramka.werdykt(app, 1, ocena({1: "a", 2: "b"}))
    assert w["wynik"] == 84 and w["werdykt"] == "REVISE"


def test_problemy_i_blokady(app):
    zapisz(app / "out/jakosc/wrogie/wrogie.json", {"wyniki": [{"id": "offline", "status": "blad", "dlaczego": "brak paska"}]})
    w = bramka.werdykt(app, 1, ocena())
    assert w["wynik"] == 85 and w["werdykt"] == "REVISE"
    zapisz(app / "out/jakosc/wrogie-android/wrogie.json", {"wyniki": [
        {"id": "smierc-procesu", "status": "blad", "dlaczego": "awaria aplikacji (log crash / ReactNativeJS)"}]})
    assert bramka.werdykt(app, 1, ocena())["werdykt"] == "BLOCK"


def test_sekret_brak_zrzutow_runda(app):
    zapisz(app / "out/jakosc/sprawdz.json", {"kontrole": [{"id": "J-SEKRET", "ok": False, "opis": "sk_live w kodzie"}]})
    assert bramka.werdykt(app, 1, ocena())["werdykt"] == "BLOCK"
    (app / "out/jakosc/sprawdz.json").unlink()
    (app / "out/zrzuty/zrzuty.json").unlink()
    w = bramka.werdykt(app, 4, ocena())
    assert w["werdykt"] == "BLOCK" and len(w["blokady"]) == 2


def test_os_bez_dowodu_i_bez_poprawki(app):
    o = ocena({3: "małe cele"})
    o["osie"][2]["poprawka"] = ""
    o["osie"][0]["dowod"] = ""
    w = bramka.werdykt(app, 1, o)
    assert any("bez dowodu" in p for p in w["problemy"]) and any("bez najmniejszej poprawki" in p for p in w["problemy"])


# ------------------------------------------------------------------ Android przez adb (atrapa)

# ------------------------------------------------------------------ iOS w GitHub Actions (atrapa API)

