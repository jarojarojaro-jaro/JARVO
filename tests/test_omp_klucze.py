"""Klucz API dla jednej sesji omp z „Dodaj model” (hq/plugin/klucze_omp.py, docs/HQ.md „Klucz API dla sesji omp”):
sprawdzony klucz ląduje w sejfie (plik 600) i w `panel.sekrety` wpisu sesji bez wartości w sesje.json, models.yml dostaje
tylko nazwę zmiennej, odpowiedź i dziennik nie niosą klucza, zły klucz (401) niczego nie zapisuje, skrzynka widzi nowy
klucz przed turą; wybierak modeli sesji omp ma sesję (formularz klucza), a rozmowa z Hermesem nie (stara sekcja)."""
from __future__ import annotations

import asyncio
import io
import json
import os
import stat
import urllib.error
from pathlib import Path
from types import SimpleNamespace

import pytest

pytest.importorskip("fastapi")
pytest.importorskip("httpx")

from fastapi import APIRouter, FastAPI  # noqa: E402
from fastapi.testclient import TestClient  # noqa: E402

import test_silnik_rozmow as T  # noqa: E402
from conftest import load_script  # noqa: E402
from test_komendy import _watek_po_turze, _wpis_omp, swiat  # noqa: E402,F401

M, P = T.M, T.P
KO = load_script("hq/plugin/klucze_omp.py", "jarvo_test_klucze_omp")
# udawany klucz składany z kawałków (w repo nie ma napisu wyglądającego jak klucz)
KLUCZ = "-".join(["sk", "proba", "panel"]) + "Q7" * 14
MODELS_YML = """# zapasowy klucz właściciela: komentarz ma zostać
providers:
  anthropic-api:
    baseUrl: https://api.anthropic.com
    api: anthropic-messages
    auth: apiKey
    apiKey: "!cat /home/jaro/.secrets/anthropic-api"
    models:
      - id: claude-opus-5-5
        name: Claude Opus 5.5 (klucz API)
"""


class Odpowiedz(io.BytesIO):
    def __enter__(self):
        return self

    def __exit__(self, *a):
        self.close()


class Dostawca:
    """Atrapa urlopen: zapamiętuje zapytania, odpowiada JSON-em albo kodem HTTP."""

    def __init__(self, kod: int = 200, dane: dict | None = None):
        self.kod, self.dane, self.zapytania = kod, dane or {"data": []}, []

    def __call__(self, req, timeout=None):
        self.zapytania.append({"url": req.full_url, "naglowki": dict(req.header_items())})
        if self.kod != 200:
            raise urllib.error.HTTPError(req.full_url, self.kod, "Unauthorized", {}, None)
        return Odpowiedz(json.dumps(self.dane).encode())


@pytest.fixture
def panel(tmp_path, monkeypatch):
    dane = tmp_path / "dane"
    konfig = dane / "jarvo" / "konfig"
    konfig.mkdir(parents=True)
    (tmp_path / "op" / "sesje").mkdir(parents=True)
    wpisy = {"op": {"nazwa": "Operator", "skrzynka": str(tmp_path / "op" / "skrzynka"),
                    "panel": {"zaplecze": "omp", "sesje": str(tmp_path / "op" / "sesje"), "sesja": "abcdef-1234"}},
             "tlum": {"nazwa": "Translator"}}
    (konfig / "sesje.json").write_text(json.dumps(wpisy, ensure_ascii=False, indent=1) + "\n", encoding="utf-8")
    omp_dir = tmp_path / "omp"
    omp_dir.mkdir()
    (omp_dir / "models.yml").write_text(MODELS_YML, encoding="utf-8")
    monkeypatch.setenv("PI_CODING_AGENT_DIR", str(omp_dir))
    s = SimpleNamespace(dane=dane, konfig=konfig, yml=omp_dir / "models.yml", logi=[], odswiezone=[], dostawca=Dostawca(),
                        dom=tmp_path)
    app = FastAPI()
    router = APIRouter(route_class=M.ochrona.Trasa)
    KO.dolacz(router, trasy=T.trasy, omp=M.omp_sesje, dane=dane, utajnij=M.ochrona.utajnij, log=s.logi.append,
              otworz=lambda req, timeout=None: s.dostawca(req, timeout), dom=tmp_path,
              okna=lambda i: 1_000_000 if i == "claude-opus-5-5" else 0, po_zapisie=s.odswiezone.append)
    app.include_router(router, prefix=P)
    s.k = TestClient(app, headers={"X-Jarvo-Request": "1"})
    s.zapisz = lambda **cialo: s.k.post(f"{P}/omp/klucze", json={"sesja": "op", "klucz": KLUCZ, **cialo})
    return s


def _bez_klucza(s, odp) -> None:
    assert KLUCZ not in odp.text
    assert not any(KLUCZ in x for x in s.logi)
    assert KLUCZ not in (s.konfig / "sesje.json").read_text(encoding="utf-8")
    assert KLUCZ not in s.yml.read_text(encoding="utf-8")


def test_klucz_w_sejfie_600_i_w_sekretach_sesji_bez_wartosci(panel):
    odp = panel.zapisz(dostawca="openai")
    assert odp.status_code == 200, odp.text
    w = odp.json()["wynik"]
    assert (w["zmienna"], w["dostawca_omp"], w["models_yml"], w["nazwa"]) == ("OPENAI_API_KEY", "openai", False, "Operator")
    _bez_klucza(panel, odp)
    sekrety = json.loads((panel.konfig / "sesje.json").read_text(encoding="utf-8"))["op"]["panel"]["sekrety"]
    plik = Path(sekrety["OPENAI_API_KEY"])
    assert plik.parent == panel.konfig / "omp-klucze" and plik.read_text(encoding="utf-8") == f"OPENAI_API_KEY={KLUCZ}\n"
    if os.name != "nt":                         # Windows nie ma bitów praw POSIX (st_mode daje 0o666 / 0o777)
        assert stat.S_IMODE(plik.stat().st_mode) == 0o600 and stat.S_IMODE(plik.parent.stat().st_mode) == 0o700
    assert panel.yml.read_text(encoding="utf-8") == MODELS_YML               # dostawca wbudowany: models.yml bez zmian
    # klucz tylko w nagłówku zapytania sprawdzającego (lista modeli), nigdy w adresie
    z = panel.dostawca.zapytania[0]
    assert z["url"] == "https://api.openai.com/v1/models" and KLUCZ not in z["url"]
    assert z["naglowki"]["Authorization"] == f"Bearer {KLUCZ}"
    assert panel.odswiezone == ["op"]
    # sesja omp dostaje go w środowisku procesu, a skrzynka przed turą widzi nowy klucz (inny odcisk = nowy proces omp)
    wpis = M.omp_sesje.wpisy(panel.dane, panel.dom)["op"]
    assert M.omp_sesje.env_sekretow(wpis) == {"OPENAI_API_KEY": KLUCZ}
    przed = M.omp_sesje.odcisk_sekretow(wpis)
    assert panel.zapisz(dostawca="google").status_code == 200
    M.omp_sesje.odswiez_sekrety(wpis, panel.dom)
    assert set(wpis.sekrety) == {"OPENAI_API_KEY", "GEMINI_API_KEY"} and M.omp_sesje.odcisk_sekretow(wpis) != przed
    assert "x-goog-api-key" in {k.lower() for k in panel.dostawca.zapytania[-1]["naglowki"]}


def test_anthropic_dostaje_dostawce_w_models_yml_z_nazwa_zmiennej(panel):
    panel.dostawca.dane = {"data": [{"id": "claude-opus-5-5", "display_name": "Claude Opus 5.5"},
                                    {"id": "claude-haiku-5-5", "display_name": "Claude Haiku 5.5"}, {"id": "zly id!"}]}
    odp = panel.zapisz(dostawca="anthropic")
    assert odp.status_code == 200, odp.text
    w = odp.json()["wynik"]
    assert (w["zmienna"], w["dostawca_omp"], w["models_yml"]) == ("ANTHROPIC_API_KEY", "anthropic-klucz", True)
    _bez_klucza(panel, odp)
    tekst = panel.yml.read_text(encoding="utf-8")
    assert tekst.startswith("# zapasowy klucz właściciela: komentarz ma zostać\nproviders:\n")
    import yaml
    d = yaml.safe_load(tekst)["providers"]
    assert d["anthropic-api"]["apiKey"] == "!cat /home/jaro/.secrets/anthropic-api"        # cudzy dostawca bez zmian
    nowy = d["anthropic-klucz"]
    assert (nowy["apiKey"], nowy["api"], nowy["auth"]) == ("ANTHROPIC_API_KEY", "anthropic-messages", "apiKey")
    assert [(m["id"], m.get("contextWindow")) for m in nowy["models"]] == [("claude-opus-5-5", 1_000_000), ("claude-haiku-5-5", None)]
    assert panel.dostawca.zapytania[0]["naglowki"].get("X-api-key") == KLUCZ
    # drugi klucz tej samej sesji: models.yml już ma tego dostawcę, zostaje bez zmian
    assert panel.zapisz(dostawca="anthropic").json()["wynik"]["models_yml"] is False
    assert panel.yml.read_text(encoding="utf-8") == tekst


def test_zgodny_z_openai_pyta_url_models_i_dopisuje_dostawce(panel):
    odp = panel.zapisz(dostawca="zgodny", url="https://api.numes.test/v1/", nazwa="Numes")
    assert odp.status_code == 200, odp.text
    w = odp.json()["wynik"]
    assert (w["zmienna"], w["dostawca_omp"]) == ("NUMES_API_KEY", "numes-api")
    _bez_klucza(panel, odp)
    assert panel.dostawca.zapytania[0]["url"] == "https://api.numes.test/v1/models"
    import yaml
    numes = yaml.safe_load(panel.yml.read_text(encoding="utf-8"))["providers"]["numes-api"]
    assert numes["apiKey"] == "NUMES_API_KEY" and numes["baseUrl"] == "https://api.numes.test/v1"
    assert numes["discovery"] == {"type": "openai-models-list", "injectV1": False}
    assert KO.zmienne_dostawcow(panel.yml) == {"numes-api": "NUMES_API_KEY"}
    # ta sama nazwa z innym adresem: odmowa, nic nie nadpisane
    przed = panel.yml.read_text(encoding="utf-8")
    odp = panel.zapisz(dostawca="zgodny", url="https://inny.test/v1", nazwa="Numes")
    assert odp.status_code == 409 and odp.json()["blad"]["kod"] == "zajeta_nazwa"
    assert panel.yml.read_text(encoding="utf-8") == przed


def test_zly_klucz_401_niczego_nie_zapisuje(panel):
    panel.dostawca.kod = 401
    sesje = (panel.konfig / "sesje.json").read_text(encoding="utf-8")
    for dostawca, dod in (("anthropic", {}), ("openrouter", {}), ("zgodny", {"url": "https://api.numes.test/v1", "nazwa": "Numes"})):
        odp = panel.zapisz(dostawca=dostawca, **dod)
        assert odp.status_code == 422 and odp.json()["blad"]["kod"] == "odrzucony", odp.text
        assert "401" in odp.json()["blad"]["komunikat"] and "Nic nie zapisałem" in odp.json()["blad"]["komunikat"]
        _bez_klucza(panel, odp)
    assert (panel.konfig / "sesje.json").read_text(encoding="utf-8") == sesje
    assert panel.yml.read_text(encoding="utf-8") == MODELS_YML
    assert not (panel.konfig / "omp-klucze").exists() and panel.odswiezone == []
    assert panel.dostawca.zapytania[1]["url"] == "https://openrouter.ai/api/v1/key"   # lista modeli OpenRouter jest publiczna
    # sesja spoza omp i zły dostawca: odmowa bez pytania dostawcy
    n = len(panel.dostawca.zapytania)
    assert panel.k.post(f"{P}/omp/klucze", json={"sesja": "tlum", "dostawca": "openai", "klucz": KLUCZ}).status_code == 404
    assert panel.zapisz(dostawca="hermes").status_code == 422 and len(panel.dostawca.zapytania) == n


def test_wybierak_sesji_omp_ma_formularz_i_ukrywa_cudze_klucze(tmp_path, monkeypatch):
    """Opcje stopki sesji omp niosą `sesja` (formularz klucza tej sesji); dostawca z models.yml z kluczem w zmiennej,
    której sesja nie ma, nie pokazuje modeli; sesja z kluczem w `panel.sekrety` dostaje go w `omp models`."""
    omp_dir = tmp_path / "omp"
    omp_dir.mkdir()
    (omp_dir / "models.yml").write_text("providers:\n  numes-api:\n    baseUrl: https://x.test/v1\n    api: openai-completions\n"
                                        "    apiKey: NUMES_API_KEY\n", encoding="utf-8")
    monkeypatch.setenv("PI_CODING_AGENT_DIR", str(omp_dir))
    monkeypatch.delenv("NUMES_API_KEY", raising=False)
    w = _wpis_omp(tmp_path)
    katalog = [{"model": "anthropic/claude-sonnet-5", "provider": "anthropic", "nazwa": "Claude Sonnet 5"},
               {"model": "numes-api/glm-5", "provider": "numes-api", "nazwa": "GLM 5"}]
    srodowiska = []
    wyk = M.komendy.Wykonawca(m=SimpleNamespace(**vars(M), klucze_omp=KO), rejestr=lambda: [],
                              lista_omp=lambda env=None: srodowiska.append(env) or katalog)
    k = M.komendy.Kontekst(sil=None, watek=None, agent="op", nazwa="Operator", zaplecze="omp", wpis_omp=w)
    o = asyncio.run(wyk.opcje(k))
    assert o["sesja"] == {"klucz": "op", "nazwa": "Operator", "zmienne": []}
    assert [m["model"] for m in o["modele"]] == ["anthropic/claude-sonnet-5"] and srodowiska == [None]
    plik = tmp_path / "numes.env"
    plik.write_text(f"NUMES_API_KEY={KLUCZ}\n", encoding="utf-8")
    w.sekrety = {"NUMES_API_KEY": plik}
    o = asyncio.run(wyk.opcje(k))
    assert "numes-api/glm-5" in [m["model"] for m in o["modele"]] and o["sesja"]["zmienne"] == ["NUMES_API_KEY"]
    assert srodowiska[-1] == {"NUMES_API_KEY": KLUCZ}                       # katalog sesji z jej kluczem
    assert KLUCZ not in json.dumps(o)


def test_rozmowa_z_hermesem_bez_sesji_omp(swiat):  # noqa: F811
    """Rozmowa z agentem Hermesa: opcje bez `sesja`, więc „Dodaj model” prowadzi do sekcji Model w Ustawieniach."""
    wid, _ = _watek_po_turze(swiat)
    o = swiat.k.get(f"{P}/rozmowy/{wid}/opcje").json()["opcje"]
    assert o["zaplecze"] == "hermes" and o["sesja"] is None
