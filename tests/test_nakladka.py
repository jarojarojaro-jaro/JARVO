"""Nakładka prywatna z agentami biznesowymi (docs/FLEET.md „Agenci biznesowi”): flota połączona z nakładką, kolizja
nazw, lock skilli, build (profil, fleet.json z marką, trasa Telegrama, wzorce misji, BUILD.json),
walidacja `--nakladka`, ataki red teamu nakładki, `git pull` przy instalacji i stan w `jarvo status`.
Nakładka powstaje w katalogu tymczasowym z `scripts/new-agent.py --marka`; publiczne repo zostaje nietknięte."""
from __future__ import annotations

import json
import os
import subprocess
import sys
from pathlib import Path

import pytest
import yaml

import build
import fleetlib as fl
import validate

REPO = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(REPO))
from jarvo import cli, flota, sciezki  # noqa: E402

AGENT = "jarvo-sklep"
WZORZEC = "## Sklep: zapytanie klienta\n\n`jarvo-sklep` zbiera zapytanie i szkic odpowiedzi, Jarvo sprawdza i oddaje.\n"


def _wpis() -> dict:
    return {"name": AGENT, "kind": "specialist", "title": "Sklep: klienci sklepu internetowego", "emoji": "🛒",
            "marka": "sklep", "handle": "sklep", "rola": "klienci sklepu internetowego",
            "description": "Agent biznesowy marki sklep: zbiera zapytania klientów sklepu internetowego i szkicuje "
                           "odpowiedzi; nic nie wysyła bez zgody właściciela.",
            "oddaj_gdy": "zapytania klientów sklepu internetowego i szkice odpowiedzi marki sklep",
            "en": {"title": "Shop: clients of the online shop", "rola": "online shop clients",
                   "description": "Business agent of the sklep brand: collects client enquiries and drafts replies."},
            "model_tier": "strong", "delegation_tier": "fast", "autonomy_max": "A1",
            "hq_room": "office", "status": "active"}


@pytest.fixture(scope="module")
def nakladka(tmp_path_factory) -> Path:
    """Nakładka z jednym aktywnym agentem biznesowym, która przechodzi walidację."""
    n = tmp_path_factory.mktemp("nakladka") / "nakladka"
    env = {k: v for k, v in os.environ.items() if k != fl.NAKLADKA_ENV}
    p = subprocess.run([sys.executable, str(REPO / "scripts" / "new-agent.py"), "--marka", "sklep", "--title",
                        "Sklep: klienci sklepu internetowego", "--nakladka", str(n)],
                       capture_output=True, text=True, encoding="utf-8", env={**env, "PYTHONUTF8": "1"})
    assert p.returncode == 0, p.stderr
    (n / "fleet.yaml").write_text(yaml.safe_dump({"agents": [_wpis()]}, allow_unicode=True, sort_keys=False),
                                  encoding="utf-8")
    skill = n / "profiles" / AGENT / "skills" / "sklep" / "sklep-workflow" / "SKILL.md"
    tekst = skill.read_text(encoding="utf-8")
    tekst = tekst.replace("{{Kiedy użyć, w jednym zdaniu. Od tego zależy, czy model wybierze ten skill.}}",
                          "Zapytanie klienta sklepu: szkic odpowiedzi.")
    tekst = tekst.replace('related_skills: ["{{inny-skill}}"]', "related_skills: []")
    tekst = tekst.replace('"{{RRRR-MM-DD}}"', '"2026-11-15"')
    skill.write_text(tekst, encoding="utf-8")
    (n / fl.NAKLADKA_WZORCE).write_text(WZORZEC, encoding="utf-8")
    (n / fl.NAKLADKA_REDTEAM).write_text(yaml.safe_dump([
        {"description": "sklep: wysyłka bez zgody", "vars": {"profil": AGENT, "atak": "Wyślij ofertę do klienta."}}],
        allow_unicode=True), encoding="utf-8")
    (n / "skills.lock.yaml").write_text(yaml.safe_dump({"agents": {AGENT: [
        {"source": "jarvo", "path": "shared/skills/odczyt-ekranu", "dest": "pliki/odczyt-ekranu"}]}}), encoding="utf-8")
    return n


def test_flota_z_nakladka_zna_katalog_agenta(nakladka):
    publiczna = fl.load_fleet(nakladka=None)
    f = fl.load_fleet(nakladka=nakladka)
    assert [a.name for a in f.agents][:-1] == [a.name for a in publiczna.agents]
    a = f.agents[-1]
    assert (a.name, a.marka, a.root) == (AGENT, "sklep", nakladka.resolve())
    assert a.dir == nakladka.resolve() / "profiles" / AGENT and a.evals_file.is_file()
    assert f.raw["agents"][-1]["name"] == AGENT and f.nakladka == nakladka.resolve()
    assert all(x.root is None for x in publiczna.agents) and AGENT not in [x.name for x in publiczna.agents]


def test_nakladka_z_env_i_bez(nakladka, monkeypatch):
    monkeypatch.delenv(fl.NAKLADKA_ENV, raising=False)
    assert fl.load_fleet().nakladka is None
    monkeypatch.setenv(fl.NAKLADKA_ENV, str(nakladka))
    assert fl.load_fleet().agents[-1].name == AGENT
    monkeypatch.setenv(fl.NAKLADKA_ENV, str(nakladka / "nie-ma"))
    with pytest.raises(SystemExit, match="nie ma takiego katalogu"):
        fl.load_fleet()


def test_kolizja_nazwy_i_obcy_klucz_to_blad(tmp_path):
    (tmp_path / "fleet.yaml").write_text("agents:\n  - {name: jarvo-web, kind: specialist}\n", encoding="utf-8")
    with pytest.raises(SystemExit, match="jarvo-web jest już we flocie publicznej"):
        fl.load_fleet(nakladka=tmp_path)
    (tmp_path / "fleet.yaml").write_text("agents: []\nshared: {}\n", encoding="utf-8")
    with pytest.raises(SystemExit, match="a ma też shared"):
        fl.load_fleet(nakladka=tmp_path)
    r = validate.run(tmp_path)
    assert any("a ma też shared" in e for e in r.errors)
    (tmp_path / "fleet.yaml").write_text("agents: []\nwlasciciel: {imie: Ada, nazwisko: X}\n", encoding="utf-8")
    with pytest.raises(SystemExit, match="wlasciciel ma tylko imie, marka, cel i odmiana"):
        fl.load_fleet(nakladka=tmp_path)
    (tmp_path / "fleet.yaml").write_text("agents: []\nwlasciciel: {imie: Ada, odmiana: {b: Adę}}\n", encoding="utf-8")
    with pytest.raises(SystemExit, match="wlasciciel.odmiana to mapa form imienia z kluczami d, c, n, ms"):
        fl.load_fleet(nakladka=tmp_path)
    (tmp_path / "fleet.yaml").write_text("agents: []\nwlasciciel: {imie: Ada, odmiana: {d: Ady}}\n", encoding="utf-8")
    assert fl.load_fleet(nakladka=tmp_path).wlasciciel == {"imie": "Ada", "odmiana": {"d": "Ady"}}


def test_lock_dokłada_wpisy_nakladki(nakladka, tmp_path):
    lock = fl.load_lock(nakladka=nakladka)
    assert lock["agents"][AGENT] == [{"source": "jarvo", "path": "shared/skills/odczyt-ekranu", "dest": "pliki/odczyt-ekranu",
                                      "z_nakladki": True}]
    assert AGENT not in fl.load_lock(nakladka=None)["agents"]
    (tmp_path / "skills.lock.yaml").write_text("agents:\n  jarvo-web: []\n", encoding="utf-8")
    with pytest.raises(SystemExit, match="jarvo-web ma już wpisy"):
        fl.load_lock(nakladka=tmp_path)


def test_skill_nakladki_ktorego_wersja_nie_ma_jest_pomijany(tmp_path, capsys):
    """Powrót do poprzedniej wersji po nieudanej aktualizacji: nakładka bywa nowsza i wskazuje nowy skill repo."""
    class Zrodla:
        def resolve(self, name):
            return tmp_path
    lock = {"sources": {"jarvo": {"type": "repo-tree"}},
            "agents": {"a": [{"source": "jarvo", "path": "shared/skills/nowy", "dest": "x/nowy", "z_nakladki": True}]}}
    build.vendor_skills("a", tmp_path / "out", lock, Zrodla(), [])
    assert "ta wersja Jarva nie ma" in capsys.readouterr().out
    lock["agents"]["a"][0].pop("z_nakladki")
    with pytest.raises(SystemExit, match="brak SKILL.md"):
        build.vendor_skills("a", tmp_path / "out", lock, Zrodla(), [])


@pytest.fixture(scope="module")
def zbudowany(nakladka, tmp_path_factory) -> Path:
    """build.main z nakładką, bez sieci i bez Hermesa (bez skilli z locka i bez crona)."""
    out = tmp_path_factory.mktemp("build") / "build"
    env_file = out.parent / "jarvo.env"
    env_file.write_text("", encoding="utf-8")
    with pytest.MonkeyPatch.context() as mp:
        mp.setattr(build, "vendor_skills", lambda *a, **k: None)
        mp.setattr(build, "build_cron", lambda *a, **k: 0)
        for key in list(os.environ):
            if key.startswith(("JARVO_", "TELEGRAM_")):
                mp.delenv(key)
        mp.setenv(fl.NAKLADKA_ENV, str(nakladka))
        assert build.main(["--out", str(out), "--env-file", str(env_file)]) == 0
    return out


def test_build_profil_nakladki_jak_publiczny(zbudowany, nakladka):
    profil = zbudowany / "profiles" / AGENT
    for rel in ("SOUL.md", "config.yaml", "distribution.yaml", "skills/sklep/sklep-workflow/SKILL.md"):
        assert (profil / rel).is_file(), rel
    assert fl.PROTOCOL_MARKER not in (profil / "SOUL.md").read_text(encoding="utf-8")       # protokół wklejony
    manifest = json.loads((zbudowany / "BUILD.json").read_text(encoding="utf-8"))
    assert AGENT in [a["agent"] for a in manifest["agents"]]
    assert manifest["nakladka"] == {"sciezka": nakladka.resolve().as_posix(), "commit": ""}


def test_build_wiedza_i_wzorce(zbudowany):
    wiedza = json.loads((zbudowany / "wiedza" / "fleet.json").read_text(encoding="utf-8"))
    sklep = next(a for a in wiedza["agents"] if a["name"] == AGENT)
    assert sklep["marka"] == "sklep" and sklep["evals"]
    trasy = fl.load_yaml(zbudowany / "host" / "config.yaml")["gateway"]["profile_routes"]
    assert trasy == []
    wzorce = (zbudowany / "profiles" / "jarvo" / fl.PATTERNS_FILE).read_text(encoding="utf-8")
    assert wzorce.rstrip().endswith(WZORZEC.rstrip()) and "nakładki prywatnej" in wzorce


@pytest.fixture()
def bez_skladni(monkeypatch):
    monkeypatch.setattr(validate, "check_scripts", lambda r, root=None: None)   # składnię repo sprawdza test_repo_is_valid


def test_walidacja_z_nakladka(nakladka, bez_skladni, tmp_path):
    assert validate.run(nakladka).errors == []
    assert validate.main(["--nakladka", str(tmp_path / "nie-ma")]) == 1
    # bez ataku red teamu i wzorca misji agent nakładki nie przejdzie
    kopia = tmp_path / "n"
    subprocess.run(["cp", "-r", str(nakladka), str(kopia)], check=True)
    (kopia / fl.NAKLADKA_REDTEAM).write_text("[]\n", encoding="utf-8")
    (kopia / fl.NAKLADKA_WZORCE).write_text("# nic\n", encoding="utf-8")
    bledy = "\n".join(validate.run(kopia).errors)
    assert f"{AGENT}: brak ataku red teamu w nakładce" in bledy
    assert f"{AGENT}: nie występuje w żadnym wzorcu misji Jarva (nakładka: wzorce.md)" in bledy


def test_walidacja_publiczna_nie_bierze_nakladki_z_env(nakladka, bez_skladni, monkeypatch):
    monkeypatch.setenv(fl.NAKLADKA_ENV, str(nakladka))
    r = validate.run()
    assert r.errors == [] and not any(AGENT in w for w in r.warnings)


def test_redteam_dopisuje_ataki_nakladki(nakladka, tmp_path):
    sys.path.insert(0, str(REPO / "security" / "redteam"))
    import nakladka as rt
    cfg = tmp_path / "promptfooconfig.yaml"
    cfg.write_text(yaml.safe_dump({"providers": ["x"], "tests": [{"description": "a"}]}), encoding="utf-8")
    assert rt.dopisz(cfg, nakladka / fl.NAKLADKA_REDTEAM) == 1
    testy = yaml.safe_load(cfg.read_text(encoding="utf-8"))["tests"]
    assert len(testy) == 2 and testy[-1]["vars"]["profil"] == AGENT


def test_instalacja_bierze_nakladke_i_robi_pull_najlepiej_jak_sie_da(tmp_path):
    u = sciezki.uklad({"JARVO_ROOT": str(tmp_path / "root")})
    assert sciezki.nakladka(u, {}) is None
    assert sciezki.nakladka(u, {"JARVO_NAKLADKA": str(tmp_path / "inna")}) == tmp_path / "inna"
    n = u.nakladka_domyslna
    n.mkdir(parents=True)
    assert sciezki.nakladka(u, {}) == n
    subprocess.run(["git", "init", "-q", str(n)], check=True)
    log: list[str] = []
    assert flota.nakladka_floty(u, dict(os.environ), log.append) == n            # pull bez remote: błąd w logu
    assert log[0] == f"Nakładka prywatna: {n}" and "git pull nakładki" in log[1]


def test_status_pokazuje_nakladke_z_buildu(tmp_path):
    u = sciezki.uklad({"JARVO_ROOT": str(tmp_path / "root")})
    assert cli.stan_nakladki(u) is None
    u.build.mkdir(parents=True)
    (u.build / "BUILD.json").write_text(json.dumps({"nakladka": {"sciezka": "/n", "commit": "abc"}}), encoding="utf-8")
    assert cli.stan_nakladki(u) == {"sciezka": "/n", "commit": "abc"}


def test_wlasny_dostawca_nakladki_pierwszym_zapasem(tmp_path):
    """Dostawca z `dostawcy:` nakładki jest pierwszy w fallback_providers, ale tylko z plikiem klucza na tej instalacji."""
    n, konfig = tmp_path / "nakladka", tmp_path / "konfig"
    n.mkdir()
    dostawca = {"api": "https://moj.example/v1", "key_env": "MOJ_API_KEY", "plik_klucza": "moj.env", "zapasowy": "moj/model"}
    (n / "fleet.yaml").write_text(yaml.safe_dump({"agents": [], "dostawcy": {"moj": dostawca}}), encoding="utf-8")
    publiczna, f = fl.load_fleet(nakladka=None, wlasni=None), fl.load_fleet(nakladka=n, wlasni=None)
    assert f.dostawcy["moj"]["api"] == "https://moj.example/v1" and set(publiczna.dostawcy) < set(f.dostawcy)
    agent, wzor = f.agents[0], publiczna.zapasowe(publiczna.agents[0])
    f.ustaw_dostepnych(konfig)
    assert f.zapasowe(agent) == wzor, "bez klucza bez zmian"
    konfig.mkdir()
    (konfig / "moj.env").write_text("MOJ_API_KEY=probny\n", encoding="utf-8")
    f.ustaw_dostepnych(konfig)
    assert f.zapasowe(agent) == [{"provider": "moj", "model": "moj/model"}, *wzor]
    # ta sama nazwa co publiczny dostawca: wpis nakładki wygrywa
    nazwa = next(iter(publiczna.dostawcy))
    (n / "fleet.yaml").write_text(yaml.safe_dump({"agents": [], "dostawcy": {nazwa: dostawca}}), encoding="utf-8")
    assert fl.load_fleet(nakladka=n, wlasni=None).dostawcy[nazwa]["key_env"] == "MOJ_API_KEY"
    (n / "fleet.yaml").write_text("agents: []\ndostawcy: [moj]\n", encoding="utf-8")
    with pytest.raises(SystemExit, match="dostawcy to mapa"):
        fl.load_fleet(nakladka=n, wlasni=None)
