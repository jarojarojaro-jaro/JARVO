"""Przejście floty między dostawcami modeli i modelem z tego komputera (hq/plugin/mozg.py, jarvo/local_ai.py): prawdziwe
configi profili, wybór właściciela i ustawienie Local AI w katalogu testu, a aktualizacja floty tym samym kodem co
wdrożenie (scripts/profile_model.py, install_fleet.ustaw_klucze). Bez sieci: dostawca odpowiada z atrapy, a Python
Hermesa to Python testów."""
from __future__ import annotations

import http.server
import json
import shutil
import sys
import threading
import time
from pathlib import Path
from types import SimpleNamespace

import pytest
import yaml

from conftest import REPO, load_script

sys.path.insert(0, str(REPO))
from jarvo import flota as FL, lekki_profil, local_ai, przenosne, sciezki, telefon  # noqa: E402

import install_fleet  # noqa: E402
import profile_model  # noqa: E402

MZ = load_script("hq/plugin/mozg.py", "jarvo_test_powrot_mozg")
LOK = load_script("hq/plugin/lokalne.py", "jarvo_test_powrot_lokalne")

KLUCZ = {"openrouter": "sk-or-v1-" + "a1b2c3d4" * 6, "openai-api": "sk-proj-" + "e5f6a7b8" * 5}
AGENCI = {"jarvo": "frontier", "jarvo-lowca": "strong", "jarvo-web": "fast"}
FLOTA = {"agents": [{"name": a, "model_tier": t, "delegation_tier": "fast"} for a, t in AGENCI.items()],
         "modele": {"domyslny": "openrouter",
                    "zestawy": {d: {t: f"{d}-{t}" for t in ("frontier", "strong", "fast")}
                                for d in ("openrouter", "openai-api", "openai-codex")},
                    "zapasowe": {"openrouter": {"provider": "openrouter", "model": "or-zapas"},
                                 "openai-api": {"provider": "openai-api", "model": "oa-zapas"}}}}
NAKLADKA = {"provider": "moj-dostawca", "model": "moj"}


class Swiat:
    def __init__(self, tmp: Path):
        self.u = sciezki.uklad({"JARVO_ROOT": str(tmp / "root")})
        self.u.stan.mkdir(parents=True)
        self.home = self.u.dane
        self.wybor = self.home / "jarvo" / "state" / "dostawca-modeli.json"
        self.lok = LOK.Lokalne(env={}, porty=(), modul=lambda: (local_ai, self.u))
        self.budowa = tmp / "budowa.yaml"
        self.buduj("openrouter")
        for a in AGENCI:
            self.cfg(a).parent.mkdir(parents=True)
        self.aktualizuj()

    def cfg(self, agent: str) -> Path:
        return self.home / "profiles" / agent / "config.yaml"

    def czytaj(self, agent: str) -> dict:
        return yaml.safe_load(self.cfg(agent).read_text(encoding="utf-8"))

    def model(self, agent: str = "jarvo") -> tuple[str, str]:
        m = self.czytaj(agent)["model"]
        return m["provider"], m["default"]

    def dostawcy(self) -> set[str]:
        return {self.model(a)[0] for a in AGENCI}

    def buduj(self, dostawca: str) -> None:
        self.budowa.write_text(yaml.safe_dump({
            "model": {"provider": dostawca, "default": f"{dostawca}-z-budowy"},
            "delegation": {"provider": dostawca, "model": f"{dostawca}-fast"},
            "fallback_providers": [NAKLADKA, FLOTA["modele"]["zapasowe"][dostawca]]}), encoding="utf-8")

    def aktualizuj(self) -> None:
        """Wdrożenie floty: config z budowy, wybory właściciela i ustawienia instalacji (jarvo/flota.py)."""
        klucze = {k: v for k, v in FL.ustawienia_profili(self.u, list(AGENCI))["wszystkie"].items()}
        for a in AGENCI:
            profile_model.config_profilu(self.budowa, self.cfg(a).parent, klucze, install_fleet.ustaw_klucze)

    def klucz(self, dostawca: str) -> dict:
        return MZ.podlacz_klucz(KLUCZ[dostawca], home=self.home, flota=FLOTA, stan=self.wybor, build_json=None,
                                get=lambda *_: 200, lokalny=self.lok)

    def na_lokalny(self) -> None:
        local_ai.wlacz(self.u, "http://127.0.0.1:9/v1", lista={"qwen": {"context_length": 65536}}, domyslny=True)
        assert self.dostawcy() == {"local-ai"}


@pytest.fixture
def swiat(tmp_path, monkeypatch):
    monkeypatch.setattr(telefon, "_python_hermesa", lambda _u: Path(sys.executable))
    monkeypatch.setattr(FL, "katalog_kodu", lambda _u: REPO)
    monkeypatch.setattr(telefon, "zrestartuj_brame", lambda _u: "nie_dziala")
    monkeypatch.setattr(local_ai, "modele", lambda *_a, **_k: {})             # serwer z testu nie działa
    return Swiat(tmp_path)


def test_klucz_poprzedniego_dostawcy_przelacza_z_powrotem(swiat):
    """313/27: liczy się wybór właściciela, a nie dostawca z budowy floty."""
    assert swiat.klucz("openai-api")["profile"] == list(AGENCI)
    assert swiat.model() == ("openai-api", "openai-api-frontier")
    assert swiat.klucz("openrouter")["profile"] == list(AGENCI)
    assert swiat.dostawcy() == {"openrouter"} and swiat.model("jarvo-lowca")[1] == "openrouter-strong"
    # nowy klucz obecnego dostawcy nie rusza modelu, który właściciel wybrał sam
    cfg = swiat.czytaj("jarvo")
    cfg["model"]["default"] = "moj-wybor"
    swiat.cfg("jarvo").write_text(yaml.safe_dump(cfg), encoding="utf-8")
    assert swiat.klucz("openrouter")["profile"] == [] and swiat.model() == ("openrouter", "moj-wybor")


def test_nowszy_dostawca_z_konfiguracji_uniewaznia_wybor_z_aplikacji(swiat, tmp_path):
    build = tmp_path / "BUILD.json"
    build.write_text(json.dumps({"modele": {"env": "openai-api"}}), encoding="utf-8")
    swiat.wybor.parent.mkdir(parents=True, exist_ok=True)
    swiat.wybor.write_text(json.dumps({"dostawca": "openrouter", "nad": ""}), encoding="utf-8")
    flota = {**FLOTA, "modele": {**FLOTA["modele"], "domyslny": "openai-api"}}
    swiat.buduj("openai-api")
    swiat.aktualizuj()
    w = MZ.podlacz_klucz(KLUCZ["openrouter"], home=swiat.home, flota=flota, stan=swiat.wybor, build_json=build,
                         get=lambda *_: 200, lokalny=swiat.lok)
    assert w["profile"] == list(AGENCI) and swiat.dostawcy() == {"openrouter"}


@pytest.mark.parametrize("wybrany", ["z budowy", "z aplikacji"])
def test_klucz_tego_samego_dostawcy_wraca_z_modelu_lokalnego_do_chmury(swiat, wybrany):
    """313/28: model lokalny zmienia same profile, więc zapisany wybór dalej mówi „chmura”."""
    dostawca = "openrouter"
    if wybrany == "z aplikacji":
        dostawca = "openai-api"
        swiat.klucz(dostawca)
    swiat.na_lokalny()
    assert swiat.klucz(dostawca)["profile"] == list(AGENCI) and swiat.dostawcy() == {dostawca}


def _klucz(s):
    return s.klucz("openrouter")


def _chatgpt(s):
    return MZ.podlacz_chatgpt(home=s.home, flota=FLOTA, stan=s.wybor, build_json=None, lokalny=s.lok)


def _cli(s):
    return MZ.podlacz_cli("agy-acp", home=s.home, flota=FLOTA, stan=s.wybor, build_json=None, lokalny=s.lok,
                          lista=lambda: [{"id": "agy-acp", "nazwa": "Antigravity"}], sprawdz=lambda _p: ["m"])


@pytest.mark.parametrize("droga", [_klucz, _chatgpt, _cli])
def test_aktualizacja_po_powrocie_do_chmury_nie_cofa_na_model_lokalny(swiat, droga):
    """313/29: klucz, konto ChatGPT i własne narzędzie zdejmują wybór modelu lokalnego; serwer zostaje podpięty."""
    swiat.na_lokalny()
    swiat.aktualizuj()
    assert swiat.dostawcy() == {"local-ai"}                          # wybrany model lokalny przeżywa aktualizację
    dostawca = droga(swiat)["dostawca"]
    assert swiat.dostawcy() == {dostawca}
    swiat.aktualizuj()
    assert swiat.dostawcy() == {dostawca}
    ust = local_ai.ustawienie(swiat.u)
    assert (ust["wlaczony"], ust["domyslny"], ust["model"]) == (True, False, "qwen")
    assert swiat.czytaj("jarvo")["fallback_providers"][-1] == {"provider": "local-ai", "model": "qwen"}


def test_przerwane_przejscie_z_lokalnego_konczy_ponowny_klucz(swiat):
    """313/30: jeden nieczytelny profil. Reszta przechodzi, błąd jest błędem, a ponowny klucz kończy pracę."""
    swiat.na_lokalny()
    dobry = swiat.cfg("jarvo-lowca").read_text(encoding="utf-8")
    swiat.cfg("jarvo-lowca").write_text("model: [\n", encoding="utf-8")
    for _ in range(2):
        with pytest.raises(MZ.BladMozgu) as e:
            swiat.klucz("openrouter")
        assert e.value.kod == "zapis"
    assert {swiat.model("jarvo")[0], swiat.model("jarvo-web")[0]} == {"openrouter"}
    swiat.cfg("jarvo-lowca").write_text(dobry, encoding="utf-8")
    assert swiat.model("jarvo-lowca")[0] == "local-ai"
    assert swiat.klucz("openrouter")["profile"] == list(AGENCI) and swiat.dostawcy() == {"openrouter"}
    assert "w_toku" not in json.loads(swiat.wybor.read_text(encoding="utf-8"))
    assert swiat.klucz("openrouter")["profile"] == []


def test_przejscie_urwane_z_panelem_konczy_ponowny_klucz(swiat, monkeypatch):
    """Panel zamknięty w środku przełączania między dostawcami w chmurze: Jarvo już na nowym, reszta na starym."""
    prawdziwe = MZ._ustaw_profil

    def zamkniety(cfg, *a, **kw):
        if cfg.parent.name == "jarvo-lowca":
            raise SystemExit
        return prawdziwe(cfg, *a, **kw)

    monkeypatch.setattr(MZ, "_ustaw_profil", zamkniety)
    with pytest.raises(SystemExit):
        swiat.klucz("openai-api")
    assert swiat.model()[0] == "openai-api" and swiat.model("jarvo-lowca")[0] == "openrouter"
    monkeypatch.setattr(MZ, "_ustaw_profil", prawdziwe)
    assert swiat.klucz("openai-api")["profile"] == list(AGENCI) and swiat.dostawcy() == {"openai-api"}


def test_przejscie_przerwane_w_starszej_wersji_tez_sie_konczy(swiat):
    """Bez znacznika `w_toku`: Jarvo w chmurze, inny agent został na lokalnym, a ustawienie dalej jest domyślne."""
    swiat.na_lokalny()
    swiat.cfg("jarvo").write_text(yaml.safe_dump({"model": {"provider": "openrouter", "default": "x"}}), encoding="utf-8")
    assert swiat.klucz("openrouter")["profile"] == list(AGENCI) and swiat.dostawcy() == {"openrouter"}


def test_odrzucony_klucz_zostawia_model_lokalny(swiat):
    swiat.na_lokalny()
    przed = {a: swiat.cfg(a).read_text(encoding="utf-8") for a in AGENCI}
    with pytest.raises(MZ.BladMozgu) as e:
        MZ.podlacz_klucz(KLUCZ["openrouter"], home=swiat.home, flota=FLOTA, stan=swiat.wybor, build_json=None,
                         get=lambda *_: 401, lokalny=swiat.lok)
    assert e.value.kod == "klucz_odrzucony"
    assert {a: swiat.cfg(a).read_text(encoding="utf-8") for a in AGENCI} == przed
    assert local_ai.ustawienie(swiat.u)["domyslny"] is True and not swiat.wybor.exists()


def test_wybor_dla_budowy_jest_zapisany_przed_profilami(swiat, monkeypatch):
    """Budowa floty, która zacznie się w trakcie przełączania, bierze już nowy mózg."""
    widziane = []
    prawdziwe = MZ._ustaw_profil
    monkeypatch.setattr(MZ, "_ustaw_profil", lambda *a, **kw: widziane.append(
        (json.loads(swiat.wybor.read_text(encoding="utf-8"))["dostawca"], swiat.lok.domyslny())) or prawdziwe(*a, **kw))
    swiat.na_lokalny()
    swiat.klucz("openai-api")
    assert set(widziane) == {("openai-api", False)}


def test_przelaczenie_nie_gubi_zapisu_ktory_trwa_w_tej_chwili(swiat):
    """Hermes albo wdrożenie trzyma `config.yaml.lock` i zaraz zapisze config: panel czeka i zmienia już nowy plik."""
    trzyma = threading.Event()

    def hermes():
        with przenosne.Zamek(swiat.cfg("jarvo").with_name("config.yaml.lock")):
            cfg = swiat.czytaj("jarvo")
            trzyma.set()
            time.sleep(0.4)
            swiat.cfg("jarvo").write_text(yaml.safe_dump({**cfg, "zapis_hermesa": 1}), encoding="utf-8")

    t = threading.Thread(target=hermes)
    t.start()
    trzyma.wait(5)
    swiat.klucz("openai-api")
    t.join()
    assert swiat.czytaj("jarvo")["zapis_hermesa"] == 1 and swiat.model()[0] == "openai-api"


def test_zapasowi_wlasciciela_zostaja_po_zmianie_mozgu(swiat):
    """309/1: dostawca prywatnej nakładki zostaje pierwszym zapasem, zapasowy zestawu zmienia się z dostawcą, a model
    lokalny stoi na końcu."""
    lokalny = {"provider": "local-ai", "model": "qwen"}
    local_ai.wlacz(swiat.u, "http://127.0.0.1:9/v1", lista={"qwen": {}})
    zapas = lambda: swiat.czytaj("jarvo")["fallback_providers"]  # noqa: E731
    assert zapas() == [NAKLADKA, FLOTA["modele"]["zapasowe"]["openrouter"], lokalny]
    swiat.klucz("openai-api")
    assert zapas() == [NAKLADKA, FLOTA["modele"]["zapasowe"]["openai-api"], lokalny]
    _chatgpt(swiat)                                                  # zestaw bez zapasowego
    assert zapas() == [NAKLADKA, lokalny]
    swiat.klucz("openrouter")
    assert zapas() == [NAKLADKA, FLOTA["modele"]["zapasowe"]["openrouter"], lokalny]


def test_adres_i_klucz_dawnego_dostawcy_znikaja_z_modelu(swiat):
    cfg = swiat.czytaj("jarvo")
    cfg["model"].update(base_url="https://moj.serwer/v1", api_key="k", api_mode="chat_completions")
    swiat.cfg("jarvo").write_text(yaml.safe_dump(cfg), encoding="utf-8")
    swiat.klucz("openai-api")
    assert swiat.czytaj("jarvo")["model"] == {"provider": "openai-api", "default": "openai-api-frontier"}


def test_panel_bez_instalacji_nie_zmienia_modelu_lokalnego_innego_jarva(swiat):
    """Panel uruchomiony ręcznie, bez JARVO_ROOT i JARVO_REPO: domyślny katalog może należeć do żywego Jarva."""
    swiat.na_lokalny()
    bez = LOK.Lokalne(env={}, porty=())
    MZ.podlacz_klucz(KLUCZ["openai-api"], home=swiat.home, flota=FLOTA, stan=swiat.wybor, build_json=None,
                     get=lambda *_: 200, lokalny=bez)
    assert swiat.dostawcy() == {"openai-api"} and local_ai.ustawienie(swiat.u)["domyslny"] is True


def test_ponowne_podlaczenie_serwera_nie_zmienia_mozgu_floty(swiat):
    """Flota na modelu lokalnym: „Dodaj” ten sam serwer nie zdejmuje wyboru ani nie zmienia modelu na pierwszy z listy;
    dopiero serwer bez tego modelu daje agentom swój."""
    swiat.na_lokalny()
    local_ai.wlacz(swiat.u, "http://127.0.0.1:9/v1", lista={"inny": {}, "qwen": {}})
    assert swiat.model() == ("local-ai", "qwen") and swiat.lok.domyslny()
    swiat.aktualizuj()
    assert swiat.model() == ("local-ai", "qwen")
    local_ai.wlacz(swiat.u, "http://127.0.0.1:10/v1", lista={"gemma": {}})
    assert {swiat.model(a) for a in AGENCI} == {("local-ai", "gemma")} and swiat.lok.domyslny()
    # serwer dodany do wyboru, gdy flota jest w chmurze, nie przejmuje agentów
    swiat.klucz("openrouter")
    local_ai.wlacz(swiat.u, "http://127.0.0.1:9/v1", lista={"qwen": {}})
    assert swiat.dostawcy() == {"openrouter"} and not swiat.lok.domyslny()


def test_lekki_profil_czeka_na_zamek_configu(swiat):
    kat = lekki_profil.katalog(swiat.u)
    kat.mkdir(parents=True, exist_ok=True)
    gotowe = threading.Event()
    with przenosne.Zamek(kat / "config.yaml.lock"):
        t = threading.Thread(target=lambda: (lekki_profil.zapewnij(swiat.u, d_local_ai={}), gotowe.set()))
        t.start()
        assert not gotowe.wait(0.3) and not (kat / "config.yaml").exists()
    t.join(5)
    assert gotowe.is_set() and (kat / "config.yaml").is_file()


@pytest.fixture
def panel(swiat, tmp_path, monkeypatch):
    """Prawdziwa wtyczka panelu z plikami tak jak po budowie (scripts/hqbuild.py kładzie obok niej share_keys.py)."""
    pytest.importorskip("fastapi")
    for k, v in (("HERMES_HOME", str(swiat.home)), ("JARVO_ROOT", str(tmp_path / "root")), ("JARVO_REPO", str(REPO)),
                 ("JARVO_PREVIEW_PORT", "0"), ("JARVO_SHARE_KEYS", "0"), ("JARVO_HQ_SILNIK", "0")):
        monkeypatch.setenv(k, v)
    wtyczka = tmp_path / "wtyczka"
    shutil.copytree(REPO / "hq" / "plugin", wtyczka, ignore=shutil.ignore_patterns("__pycache__"))
    shutil.copy2(REPO / "scripts" / "share_keys.py", wtyczka / "share_keys.py")
    return load_script(str(wtyczka / "plugin_api.py"), f"jarvo_test_powrot_panel_{tmp_path.name}")


@pytest.fixture
def serwer_z_kluczem():
    class H(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            dobry = self.headers.get("Authorization") == "Bearer klucz-serwera"
            dane = b'{"data": [{"id": "qwen"}]}' if dobry else b"{}"
            self.send_response(200 if dobry else 401)
            self.send_header("Content-Length", str(len(dane)))
            self.end_headers()
            self.wfile.write(dane)

        def log_message(self, *_a):
            pass

    s = http.server.ThreadingHTTPServer(("127.0.0.1", 0), H)
    threading.Thread(target=s.serve_forever, daemon=True).start()
    yield f"http://127.0.0.1:{s.server_address[1]}/v1"
    s.shutdown()
    s.server_close()


def test_podlaczenie_serwera_nie_zabiera_agentom_klucza_o_nietypowej_nazwie(swiat, panel, serwer_z_kluczem, monkeypatch):
    """313/93: klucz FOO_TOKEN, który agent dostał wcześniej, zostaje po podpięciu serwera z kluczem i po aktualizacji,
    także gdy proces nie widzi katalogu nazw Hermesa. Klucz zapisuje i rozdaje prawdziwy panel."""
    share = load_script("scripts/share_keys.py", "jarvo_test_powrot_share")
    monkeypatch.setattr(share, "shareable_names", lambda: ({"FOO_TOKEN"}, set(share.NEVER_SHARED)))
    glowny, agenta = swiat.home / ".env", swiat.cfg("jarvo").with_name(".env")
    glowny.write_text("FOO_TOKEN=b\n", encoding="utf-8")
    share.sync(swiat.home)
    assert "FOO_TOKEN=b" in agenta.read_text(encoding="utf-8").splitlines()
    monkeypatch.setattr(share, "shareable_names", lambda: (None, set(share.NEVER_SHARED)))    # bez Hermesa
    assert panel.LOKALNE.podlacz(serwer_z_kluczem, "klucz-serwera")["modele"] == ["qwen"]
    for _ in range(2):
        linie = agenta.read_text(encoding="utf-8").splitlines()
        assert "FOO_TOKEN=b" in linie and "LOCAL_AI_API_KEY=klucz-serwera" in linie
        share.sync(swiat.home)                                                                 # aktualizacja


def test_jarvo_local_ai_on_zachowuje_klucz_i_model(swiat, monkeypatch, capsys):
    (swiat.home / ".env").write_text("LOCAL_AI_API_KEY=k\n", encoding="utf-8")
    adres = "http://127.0.0.1:9/v1"
    local_ai.wlacz(swiat.u, adres, lista={"qwen": {}}, z_kluczem=True, domyslny=True)
    monkeypatch.setattr(local_ai, "zapytaj", lambda a, czas=3.0, klucz="": ({"nowy": {}, "qwen": {}}, "")
                        if klucz == "k" else ({}, "klucz"))
    a = SimpleNamespace(adres=adres + "/", nazwa=None)
    assert local_ai.polecenie_on(swiat.u, a, [], None) == 0
    ust = local_ai.ustawienie(swiat.u)
    assert ust["z_kluczem"] is True and ust["domyslny"] is True and ust["model"] == "qwen"
    assert swiat.czytaj("jarvo")["providers"]["local-ai"]["key_env"] == "LOCAL_AI_API_KEY"
