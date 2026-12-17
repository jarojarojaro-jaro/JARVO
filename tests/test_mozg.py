"""Mózg floty z aplikacji (hq/plugin/mozg.py): rozpoznanie klucza, sprawdzenie u dostawcy, zapis do .env, przełączenie
profili floty na zestaw dostawcy, trwały wybór dla buildu (fleetlib.Fleet.apply_app_choice) i katalog modeli
w fleet.json wtyczki (hqbuild.fleet_json). Trasy: tests/test_aplikacja.py."""
from __future__ import annotations

import json
import os
import sys

import pytest

from conftest import REPO, load_script

MZ = load_script("hq/plugin/mozg.py", "jarvo_test_mozg")
sys.path.insert(0, str(REPO / "scripts"))
import fleetlib as fl  # noqa: E402

FLOTA = {
    "agents": [{"name": "jarvo", "model_tier": "frontier", "delegation_tier": "fast"},
               {"name": "jarvo-web", "model_tier": "strong", "delegation_tier": "fast"},
               {"name": "../zle", "model_tier": "strong"}],
    "modele": {"domyslny": "openai-codex",
               "zestawy": {"openai-codex": {"frontier": "g6", "strong": "g6", "fast": "g6"},
                           "openrouter": {"frontier": "o-f", "strong": "o-s", "fast": "o-q"}},
               "zapasowe": {"openai-codex": {"provider": "commandcode", "model": "ds"}}},
}
CFG = """# config profilu (komentarz zostaje)
model:
  provider: "openai-codex"
  default: "g6"
  base_url: https://chatgpt.com/backend-api/codex
delegation:
  model: "g6"
  provider: "openai-codex"
  max_concurrent_children: 3
auxiliary:
  jarvo_wiedza:
    model: g6
fallback_providers:
  - provider: "commandcode"
    model: "ds"
"""


# katalog jak z rejestru Hermesa (mozg._z_hermesa): dostawcy bez przedrostka klucza i z domyślnym modelem
KAT = MZ.ZAPAS + (
    {"id": "deepseek", "nazwa": "DeepSeek", "zmienna": "DEEPSEEK_API_KEY", "url": "https://api.deepseek.com/v1",
     "modele_url": "https://api.deepseek.com/v1/models", "domyslny": "deepseek-flash", "rejestracja": ""},
    {"id": "commandcode", "nazwa": "CommandCode", "zmienna": "COMMANDCODE_API_KEY",
     "url": "https://api.commandcode.ai/provider/v1", "modele_url": "https://api.commandcode.ai/provider/v1/models",
     "domyslny": "ds", "rejestracja": ""},
    {"id": "minimax", "nazwa": "MiniMax", "zmienna": "MINIMAX_API_KEY", "url": "https://api.minimax.io/anthropic",
     "modele_url": "https://api.minimax.io/anthropic/models", "domyslny": "MiniMax-M3", "rejestracja": ""},
    {"id": "gemini", "nazwa": "Google AI Studio", "zmienna": "GOOGLE_API_KEY",
     "url": "https://generativelanguage.googleapis.com/v1beta",
     "modele_url": "https://generativelanguage.googleapis.com/v1beta/models", "domyslny": "gemini-3.8-flash",
     "rejestracja": ""},
    {"id": "kimi-coding", "nazwa": "Kimi", "zmienna": "KIMI_API_KEY", "url": "https://api.moonshot.ai/v1",
     "modele_url": "https://api.moonshot.ai/v1/models", "domyslny": "kimi-k3", "rejestracja": ""},
)


def test_rozpoznaj_po_przedrostku():
    assert MZ.rozpoznaj("sk-or-v1-" + "a" * 40) == "openrouter"
    assert MZ.rozpoznaj("sk-ant-api03-" + "b" * 40) == "anthropic"
    assert MZ.rozpoznaj("sk-proj-" + "c" * 40) == "openai-api"
    assert MZ.rozpoznaj("  sk-" + "d" * 40 + "\n") == "openai-api"
    for zly in ("", "sk-or-", "sk-" + "a" * 10, "pk-" + "a" * 40, "sk-" + "a" * 30 + " b", "sk-" + "ą" * 30):
        assert MZ.rozpoznaj(zly) is None
    # przedrostek dostawcy spoza katalogu nic nie zgaduje; z katalogiem Hermesa tak
    assert MZ.rozpoznaj("AIza" + "e" * 35) is None
    assert MZ.rozpoznaj("AIza" + "e" * 35, KAT) == "gemini"
    assert MZ.rozpoznaj("sk-kimi-" + "f" * 30, KAT) == "kimi-coding"


def test_sprawdz_kody_i_naglowki():
    widziane = []

    def get(kod):
        def f(url, nagl):
            widziane.append((url, nagl))
            if isinstance(kod, Exception):
                raise kod
            return kod
        return f
    d = lambda i: MZ.znajdz(i, KAT)  # noqa: E731
    assert MZ.sprawdz(d("anthropic"), "sk-ant-x", get=get(200)) == "ok"
    assert widziane[-1][1]["x-api-key"] == "sk-ant-x" and "Authorization" not in widziane[-1][1]
    assert MZ.sprawdz(d("openai-api"), "sk-x", get=get(429)) == "ok"
    assert widziane[-1][1]["Authorization"] == "Bearer sk-x"
    assert MZ.sprawdz(d("openrouter"), "k", get=get(401)) == "zly"
    assert widziane[-1][0] == "https://openrouter.ai/api/v1/key"          # lista modeli publiczna: pytamy o klucz
    assert MZ.sprawdz(d("openrouter"), "k", get=get(403)) == "zly"
    assert MZ.sprawdz(d("openrouter"), "k", get=get(502)) == "siec"
    assert MZ.sprawdz(d("openrouter"), "k", get=get(OSError("x"))) == "siec"


def test_sprawdzenie_bez_generowania_dla_dostawcow_z_rejestru():
    d = lambda i: MZ.znajdz(i, KAT)  # noqa: E731
    assert MZ.sprawdzenie(d("deepseek"), "k") == ("https://api.deepseek.com/v1/models", {"Authorization": "Bearer k"})
    # Command Code: lista modeli publiczna, więc konto (jak hq/plugin/limity.py)
    assert MZ.sprawdzenie(d("commandcode"), "k")[0] == "https://api.commandcode.ai/alpha/billing/credits"
    assert MZ.sprawdzenie(d("minimax"), "k")[0] == "https://api.minimax.io/v1/models"       # brama /anthropic → /v1
    url, nagl = MZ.sprawdzenie(d("gemini"), "k")
    assert url.endswith("/v1beta/models?pageSize=1") and nagl == {"x-goog-api-key": "k"}
    assert MZ.sprawdzenie(d("kimi-coding"), "sk-kimi-x")[0] == "https://api.kimi.com/coding/v1/models"
    assert MZ.sprawdzenie(d("kimi-coding"), "sk-x")[0] == "https://api.moonshot.ai/v1/models"
    for i in ("deepseek", "commandcode", "minimax", "gemini", "kimi-coding", "anthropic", "openrouter"):
        assert "SEKRET77" not in MZ.sprawdzenie(d(i), "SEKRET77")[0]                          # klucz nigdy w adresie


def test_ustaw_zmienna_zamienia_dopisuje_i_chmod(tmp_path):
    env = tmp_path / ".env"
    env.write_text("# nagłówek\nA=1\nOPENROUTER_API_KEY=stary\nexport OPENROUTER_API_KEY=drugi\nB=2\n", encoding="utf-8")
    MZ.ustaw_zmienna(env, "OPENROUTER_API_KEY", "nowy")
    assert env.read_text(encoding="utf-8") == "# nagłówek\nA=1\nOPENROUTER_API_KEY=nowy\nB=2\n"
    assert b"\r" not in env.read_bytes()                     # Hermes czyta .env: „\n” także na Windows
    if os.name == "nt":                                      # os.chmod niczego tam nie chroni: ACL tylko dla właściciela
        assert MZ._przenosne().tylko_dla_wlasciciela(env)
    else:
        assert env.stat().st_mode & 0o777 == 0o600
    MZ.ustaw_zmienna(tmp_path / "brak" / ".env", "X", "y")
    assert (tmp_path / "brak" / ".env").read_text(encoding="utf-8") == "X=y\n"


def _profile(tmp_path):
    for a in ("jarvo", "jarvo-web"):
        d = tmp_path / "profiles" / a
        d.mkdir(parents=True)
        (d / "config.yaml").write_text(CFG, encoding="utf-8")
    (tmp_path / "config.yaml").write_text("model:\n  # domyślny\n  provider: openai-codex\n  default: g6\n",
                                          encoding="utf-8")


def test_przelacz_flote(tmp_path):
    import yaml
    _profile(tmp_path)
    assert MZ.przelacz(tmp_path, FLOTA, "openrouter") == ["jarvo", "jarvo-web", "default"]
    j = yaml.safe_load((tmp_path / "profiles" / "jarvo" / "config.yaml").read_text(encoding="utf-8"))
    assert j["model"] == {"provider": "openrouter", "default": "o-f"}
    assert j["delegation"] == {"model": "o-q", "provider": "openrouter", "max_concurrent_children": 3}
    assert j["auxiliary"]["jarvo_wiedza"]["model"] == "o-f" and "fallback_providers" not in j
    w = yaml.safe_load((tmp_path / "profiles" / "jarvo-web" / "config.yaml").read_text(encoding="utf-8"))
    assert w["model"]["default"] == "o-s"
    h = yaml.safe_load((tmp_path / "config.yaml").read_text(encoding="utf-8"))
    assert h["model"] == {"provider": "openrouter", "default": "o-q"}
    # z powrotem na ChatGPT: model zapasowy zestawu wraca
    MZ.przelacz(tmp_path, FLOTA, "openai-codex")
    j = yaml.safe_load((tmp_path / "profiles" / "jarvo" / "config.yaml").read_text(encoding="utf-8"))
    assert j["fallback_providers"] == [{"provider": "commandcode", "model": "ds"}] and j["model"]["default"] == "g6"
    with pytest.raises(MZ.BladMozgu):
        MZ.przelacz(tmp_path, FLOTA, "anthropic")


def test_przelacz_flote_zachowuje_komentarze_z_ruamel(tmp_path):
    # środowisko Hermesa ma ruamel: komentarze configów zostają (bez ruamel PyYAML je gubi, reszta działa tak samo)
    pytest.importorskip("ruamel.yaml")
    _profile(tmp_path)
    MZ.przelacz(tmp_path, FLOTA, "openrouter")
    assert "# config profilu" in (tmp_path / "profiles" / "jarvo" / "config.yaml").read_text(encoding="utf-8")
    h = (tmp_path / "config.yaml").read_text(encoding="utf-8")
    assert "provider: openrouter" in h and "default: o-q" in h and "# domyślny" in h


def test_podlacz_klucz_calosc_i_wybor_z_buildu(tmp_path):
    _profile(tmp_path)
    build = tmp_path / "BUILD.json"
    build.write_text(json.dumps({"modele": {"env": "", "dostawca": "openai-codex"}}), encoding="utf-8")
    rozdane = []
    klucz = "sk-or-v1-" + "e" * 48
    w = MZ.podlacz_klucz(klucz, home=tmp_path, flota=FLOTA, stan=tmp_path / "state" / "wybor.json", build_json=build,
                         get=lambda _u, _n: 200, rozdaj=lambda h, z: rozdane.append((h, z)))
    assert w == {"dostawca": "openrouter", "nazwa": "OpenRouter", "profile": ["jarvo", "jarvo-web", "default"]}
    assert rozdane == [(tmp_path, "OPENROUTER_API_KEY")]
    wybor = json.loads((tmp_path / "state" / "wybor.json").read_text(encoding="utf-8"))
    assert wybor["dostawca"] == "openrouter" and wybor["nad"] == ""
    assert f"OPENROUTER_API_KEY={klucz}" in (tmp_path / ".env").read_text(encoding="utf-8")
    # błąd zapisu nie niesie klucza
    with pytest.raises(MZ.BladMozgu) as e:
        MZ.podlacz_klucz(klucz, home=tmp_path, flota=FLOTA, stan=tmp_path / "state" / "wybor.json", build_json=None,
                         get=lambda _u, _n: 200, rozdaj=lambda _h, _z: (_ for _ in ()).throw(OSError(klucz)))
    assert e.value.kod == "zapis" and klucz not in str(e.value) and e.value.__cause__ is None


def test_nowy_klucz_dostawcy_floty_nie_przestawia_profili(tmp_path):
    """17.12: klucz Command Code wklejony w „Mózg floty”, gdy flota już jest na Command Code, przestawił profile na zestaw
    z fleet.yaml i skasował zapasowego u innego dostawcy; teraz zapisuje sam klucz i nie zmienia wyboru."""
    _profile(tmp_path)
    przed = {p: p.read_text(encoding="utf-8") for p in tmp_path.rglob("config.yaml")}
    flota = {**FLOTA, "modele": {**FLOTA["modele"], "domyslny": "openrouter"}}
    klucz = "sk-or-v1-" + "f" * 48
    w = MZ.podlacz_klucz(klucz, home=tmp_path, flota=flota, stan=tmp_path / "state" / "wybor.json", build_json=None,
                         get=lambda _u, _n: 200)
    assert w["dostawca"] == "openrouter" and w["profile"] == []
    assert {p: p.read_text(encoding="utf-8") for p in tmp_path.rglob("config.yaml")} == przed
    assert not (tmp_path / "state" / "wybor.json").exists()
    assert f"OPENROUTER_API_KEY={klucz}" in (tmp_path / ".env").read_text(encoding="utf-8")


def test_aktualizacja_z_konfig_nie_cofa_klucza_floty(tmp_path):
    import merge_env
    import share_keys

    _profile(tmp_path)
    root = tmp_path / ".env"
    agent = tmp_path / "profiles" / "jarvo" / ".env"
    stare = tmp_path / "host.env"
    stare.write_text("OPENROUTER_API_KEY=stary\nINNE=nowe\n", encoding="utf-8")
    for plik in (root, agent):
        merge_env.main([str(stare), str(plik)])
    klucz = "sk-or-v1-" + "a" * 48
    MZ.podlacz_klucz(klucz, home=tmp_path, flota=FLOTA, stan=tmp_path / "wybor.json", build_json=None,
                     get=lambda _u, _n: 200, rozdaj=lambda h, z: share_keys.sync(h, frozenset({z})))
    for plik in (root, agent):
        merge_env.main([str(stare), str(plik)])
        merge_env.main([str(stare), str(plik), "--klucz", "OPENROUTER_API_KEY"])
    share_keys.sync(tmp_path)
    for plik in (root, agent):
        wynik = merge_env.parse(plik)
        assert wynik["OPENROUTER_API_KEY"] == klucz
        assert wynik["INNE"] == "nowe"


def test_apply_app_choice_dopoki_jarvo_env_sie_nie_zmieni():
    f = fl.load_fleet()
    env = {"JARVO_MODEL_PROVIDER": ""}
    assert f.apply_app_choice(env, {"dostawca": "openrouter", "nad": ""}) is True
    f.apply_model_overrides(env)
    assert f.provider == "openrouter" and f.model_for("frontier") == "anthropic/claude-opus-5.5"
    f = fl.load_fleet()
    env = {"JARVO_MODEL_PROVIDER": "commandcode"}            # jarvo.env zmieniony po wyborze w aplikacji: wygrywa
    assert f.apply_app_choice(env, {"dostawca": "openrouter", "nad": ""}) is False
    assert env["JARVO_MODEL_PROVIDER"] == "commandcode"
    assert f.apply_app_choice({}, {"dostawca": "openrouter", "nad": None}) is True     # stary build bez `modele`
    assert f.apply_app_choice({}, {"dostawca": "nie-ma"}) is False
    assert f.apply_app_choice({}, None) is False
    f = fl.load_fleet()
    env = {}
    assert f.apply_app_choice(env, {"dostawca": "anthropic", "nad": ""}) is True
    f.apply_model_overrides(env)
    assert f.provider == "anthropic" and f.fallback is None


def test_dostawca_z_listy_bez_przedrostka_dostaje_domyslny_model_i_zostaje_po_aktualizacji(tmp_path):
    """Klucz bez znanego przedrostka: właściciel wybiera dostawcę z listy; flota bez zestawu dla niego dostaje domyślny
    model Hermesa na każdym poziomie, a wybór niesie ten zestaw do buildu (fleetlib dopisuje go do presets)."""
    import yaml
    _profile(tmp_path)
    klucz = "ds" + "Q7x" * 12
    stan = tmp_path / "state" / "wybor.json"
    zapytania = []
    with pytest.raises(MZ.BladMozgu) as e:              # bez wyboru: nie zgadujemy
        MZ.podlacz_klucz(klucz, home=tmp_path, flota=FLOTA, stan=stan, build_json=None, kat=KAT, get=lambda *_: 200)
    assert e.value.kod == "nieznany_klucz"
    with pytest.raises(MZ.BladMozgu) as e:
        MZ.podlacz_klucz(klucz, home=tmp_path, flota=FLOTA, stan=stan, build_json=None, kat=KAT, dostawca="nie-ma",
                         get=lambda *_: 200)
    assert e.value.kod == "nieznany_dostawca"
    with pytest.raises(MZ.BladMozgu) as e:              # 401: nic nie zapisane
        MZ.podlacz_klucz(klucz, home=tmp_path, flota=FLOTA, stan=stan, build_json=None, kat=KAT, dostawca="deepseek",
                         get=lambda *_: 401)
    assert e.value.kod == "klucz_odrzucony" and not (tmp_path / ".env").exists() and not stan.exists()
    w = MZ.podlacz_klucz(klucz, home=tmp_path, flota=FLOTA, stan=stan, build_json=None, kat=KAT, dostawca="deepseek",
                         get=lambda u, n: zapytania.append((u, n)) or 200)
    assert w["dostawca"] == "deepseek" and w["nazwa"] == "DeepSeek"
    assert zapytania[0][0] == "https://api.deepseek.com/v1/models"
    assert f"DEEPSEEK_API_KEY={klucz}" in (tmp_path / ".env").read_text(encoding="utf-8")
    j = yaml.safe_load((tmp_path / "profiles" / "jarvo" / "config.yaml").read_text(encoding="utf-8"))
    assert j["model"] == {"provider": "deepseek", "default": "deepseek-flash"} and "fallback_providers" not in j
    wybor = json.loads(stan.read_text(encoding="utf-8"))
    assert wybor["zestaw"] == {"frontier": "deepseek-flash", "strong": "deepseek-flash", "fast": "deepseek-flash"}
    assert klucz not in stan.read_text(encoding="utf-8")
    f = fl.load_fleet()
    env = {}
    assert f.apply_app_choice(env, wybor) is True
    f.apply_model_overrides(env)
    assert f.provider == "deepseek" and f.model_for("strong") == "deepseek-flash"
    # zestaw z dziwnym modelem albo bez poziomu nie wchodzi do buildu
    assert fl.load_fleet().apply_app_choice({}, {**wybor, "zestaw": {"frontier": "x\ny", "strong": "a", "fast": "a"}}) is False
    assert fl.load_fleet().apply_app_choice({}, {**wybor, "zestaw": {"fast": "a"}}) is False
    # dostawca bez domyślnego modelu i bez zestawu: nie da się zrobić z niego mózgu
    bez = ({**KAT[3], "id": "pusty", "domyslny": ""},)
    with pytest.raises(MZ.BladMozgu) as e:
        MZ.podlacz_klucz(klucz, home=tmp_path, flota=FLOTA, stan=stan, build_json=None, kat=bez, dostawca="pusty",
                         get=lambda *_: 200)
    assert e.value.kod == "brak_zestawu"


def test_podlacz_cli_tylko_po_udanej_sesji_probnej(tmp_path):
    import yaml
    _profile(tmp_path)
    stan = tmp_path / "state" / "wybor.json"
    lista = lambda: [{"id": "agy-acp", "nazwa": "Antigravity (agy)", "opis": "", "polecenie": "agyr"}]  # noqa: E731
    kw = dict(home=tmp_path, flota=FLOTA, stan=stan, build_json=None, lista=lista)
    with pytest.raises(MZ.BladMozgu) as e:
        MZ.podlacz_cli("omp-acp", sprawdz=lambda _p: ["m"], **kw)          # nie ma go na liście (nie zainstalowany)
    assert e.value.kod == "nieznany_dostawca"
    with pytest.raises(MZ.BladMozgu) as e:
        MZ.podlacz_cli("agy-acp", sprawdz=lambda _p: None, **kw)           # program nie wstał albo niezalogowany
    assert e.value.kod == "cli_nie_dziala" and not stan.exists()
    w = MZ.podlacz_cli("agy-acp", sprawdz=lambda _p: ["agy-acp"], **kw)
    assert w == {"dostawca": "agy-acp", "nazwa": "Antigravity (agy)", "profile": ["jarvo", "jarvo-web", "default"]}
    j = yaml.safe_load((tmp_path / "profiles" / "jarvo" / "config.yaml").read_text(encoding="utf-8"))
    assert j["model"] == {"provider": "agy-acp", "default": "agy-acp"}
    assert json.loads(stan.read_text(encoding="utf-8"))["zestaw"]["fast"] == "agy-acp"


def test_fleet_json_ma_katalog_modeli():
    hq = load_script("scripts/hqbuild.py", "jarvo_test_mozg_hqbuild")
    d = hq.fleet_json()
    z = d["modele"]["zestawy"]
    assert d["modele"]["domyslny"] == "openai-codex"
    assert {"openai-codex", "openrouter", "anthropic", "openai-api"} <= set(z)
    assert all({"frontier", "strong", "fast"} <= set(v) for v in z.values())
    assert all("delegation_tier" in a for a in d["agents"])
    for d in MZ.ZAPAS:
        assert d["id"] in z      # każdy dostawca z zapasu (bez Hermesa) ma zestaw we flocie


def test_sprawdz_cli_loguje_typ_bledu_zamiast_cichego_none(monkeypatch):
    """Sesja próbna, która pada (np. program trzyma odpowiedzi ACP w buforze i `initialize` nie dochodzi), zostawia
    w dzienniku typ wyjątku; treść (wyjście programu) nie idzie do dziennika."""
    import types
    pp = types.SimpleNamespace(sprawdz=lambda _t: (_ for _ in ()).throw(TimeoutError("wyjście programu SEKRET")))
    monkeypatch.setitem(sys.modules, "providers", types.SimpleNamespace(get_provider_profile=lambda _p: pp))
    logi = []
    assert MZ.sprawdz_cli("agy-acp", log=logi.append) is None
    assert logi == ["jarvo-hq: mózg: sesja próbna agy-acp: TimeoutError"]
    pp.sprawdz = lambda _t: ["gemini-4-neon"]
    assert MZ.sprawdz_cli("agy-acp", log=logi.append) == ["gemini-4-neon"] and len(logi) == 1
