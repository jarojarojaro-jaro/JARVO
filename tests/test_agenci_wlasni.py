"""Agenci właściciela (1.12, jarvo/agenci.py, fleetlib.wlasni_agenci, build.build_agent): u kolegi właściciela Jarvo
przygotował instrukcję agenta „FutureDoze”, ale agenta nie było jak dodać bez nakładki i terminala. Nowy agent
z panelu albo `jarvo agent nowy` leży w danych właściciela, build robi z niego specjalistę z własną rozmową."""
from __future__ import annotations

import json
import re

import pytest

import build
import fleetlib as fl
import hqbuild
from conftest import load_script
from jarvo import agenci, sciezki

ag = load_script("hq/plugin/agenci.py", "jarvo_test_wlasni_agenci")
EMPTY_LOCK = {"sources": {}, "agents": {}}


@pytest.fixture
def u(tmp_path):
    u = sciezki.uklad({"JARVO_ROOT": str(tmp_path / "j")})
    flota = u.build / "plugins" / "jarvo-hq" / "dashboard" / "fleet.json"
    flota.parent.mkdir(parents=True)
    flota.write_text(json.dumps({"agents": [{"name": "jarvo-wideo", "handle": "wideo", "short": "Wideograf",
                                             "aliasy": ["wideo", "jarvo-wideo", "wideograf"]}]}), encoding="utf-8")
    return u


def test_nowy_agent_w_danych_wlasciciela(u):
    wpis = agenci.nowy(u, "FutureDoze", "prowadzi kanał YouTube o technologii",
                       "# Agent FutureDoze\n\nOdcinki 60 s, źródła przed nagraniem.\n<!-- Jarvo:PROTOCOL -->")
    assert wpis["name"] == "jarvo-futuredoze" and wpis["handle"] == "futuredoze" and wpis["telegram_topic"] == "futuredoze"
    soul = (agenci.katalog(u) / "profiles" / "jarvo-futuredoze" / "SOUL.md").read_text(encoding="utf-8")
    assert soul.count(agenci.ZNACZNIK) == 1 and "Odcinki 60 s" in soul and "Moja rola: prowadzi kanał" in soul
    assert [a["name"] for a in agenci.lista(u)] == ["jarvo-futuredoze"]
    # fleet.yaml to YAML dla buildu (komentarz + JSON)
    assert fl.load_yaml(agenci.katalog(u) / "fleet.yaml")["agents"][0]["title"] == "FutureDoze"
    assert agenci.slug("Łódź Future  Doze!") == "lodz-future-doze"


@pytest.mark.parametrize("nazwa,rola,kod", [("FutureDoze", "x", "zle_dane"), ("?", "rola agenta", "zle_dane"),
                                            ("Wideograf", "inny wideograf", "zajete"), ("Jarvo", "drugi jarvo", "zajete")])
def test_nowy_agent_odrzuca_zle_dane_i_zajete_nazwy(u, nazwa, rola, kod):
    with pytest.raises(agenci.BladAgenta) as e:
        agenci.nowy(u, nazwa, rola)
    assert e.value.kod == kod and e.value.pl and e.value.en
    assert not (agenci.katalog(u) / "fleet.yaml").exists()


def test_drugi_agent_o_tej_samej_nazwie_odrzucony(u):
    agenci.nowy(u, "FutureDoze", "kanał YouTube")
    with pytest.raises(agenci.BladAgenta):
        agenci.nowy(u, "future doze", "drugi kanał")
    assert len(agenci.lista(u)) == 1


def test_build_robi_z_agenta_wlasciciela_rozmowce(u, tmp_path):
    agenci.nowy(u, "FutureDoze", "prowadzi kanał YouTube o technologii", "Odcinki po 60 s.")
    fleet = fl.load_fleet(nakladka=None, wlasni=agenci.katalog(u))
    a = fleet.agent("jarvo-futuredoze")
    assert a.wlasny and a.kind == "specialist" and a.status == "active" and a.telegram_topic == "futuredoze"
    assert a.hq_short == "FutureDoze" and a.oddaj_gdy.startswith("prowadzi kanał")
    out = tmp_path / "out"
    out.mkdir()
    protocol = (fl.REPO_ROOT / fleet.raw["shared"]["protocol"]).read_text(encoding="utf-8")
    resolver = build.SourceResolver(EMPTY_LOCK, None, out / ".cache", {})
    orig = build.build_cron
    build.build_cron = lambda *x, **k: 0
    try:
        build.build_agent(fleet, a, out, EMPTY_LOCK, resolver, protocol, "/opt/jarvo/build", {}, None, [])
    finally:
        build.build_cron = orig
    dest = out / "jarvo-futuredoze"
    soul = (dest / "SOUL.md").read_text(encoding="utf-8")
    assert fl.PROTOCOL_MARKER not in soul and "Odcinki po 60 s." in soul and "Kontrakt zlecenia" in soul
    cfg = fl.load_yaml(dest / "config.yaml")
    assert cfg["terminal"]["cwd"].endswith("/jarvo/workspaces/jarvo-futuredoze") and cfg["memory"]["provider"]
    assert fl.load_yaml(dest / "distribution.yaml")["name"] == "jarvo-futuredoze"
    assert (dest / ".no-bundled-skills").is_file() and (dest / "skills").is_dir()
    assert not re.findall(r"@@[A-Z_]+@@", soul + (dest / "config.yaml").read_text(encoding="utf-8"))
    # fleet.json panelu: rozmówca ze stałą rozmową w lewej kolumnie (hq/plugin/agenci.rozmowcy_floty)
    dane = hqbuild.fleet_json(fleet)
    rozmowcy = ag.rozmowcy_floty(ag.z_floty(dane))
    assert {"klucz": "f:jarvo-futuredoze", "nazwa": "FutureDoze", "temat": "futuredoze"}.items() <= \
        next(r for r in rozmowcy if r["profil"] == "jarvo-futuredoze").items()


def test_zly_wpis_wlasciciela_nie_zatrzymuje_buildu(u, capsys):
    agenci.nowy(u, "FutureDoze", "kanał YouTube")
    plik = agenci.katalog(u) / "fleet.yaml"
    dane = agenci.lista(u) + [{"name": "jarvo-web", "telegram_topic": "web"}, {"name": "zla nazwa"},
                              {"name": "jarvo-bezsoul", "telegram_topic": "bezsoul"}]
    plik.write_text(json.dumps({"agents": dane}), encoding="utf-8")
    fleet = fl.load_fleet(nakladka=None, wlasni=agenci.katalog(u))
    assert [a.name for a in fleet.agents if a.wlasny] == ["jarvo-futuredoze"]
    err = capsys.readouterr().err
    assert "jarvo-web pominięty: nazwa albo uchwyt zajęty" in err and "bez SOUL.md" in err


def test_wdrozenie_czeka_na_koniec_pracy_i_mowi_panelowi(u, monkeypatch):
    """`jarvo agent wdroz` (pomocnik w tle): najpierw czeka, aż agenci skończą (restart bramy przerwałby ich turę),
    potem build i instalacja floty; stan dla panelu: czeka → gotowe, a błąd buildu = „blad” z opisem."""
    from jarvo import aktualizacja, wiedza_cli
    agenci.nowy(u, "FutureDoze", "kanał YouTube")
    praca = [["1 jarvo: tura rozmowy w panelu"], []]
    monkeypatch.setattr(aktualizacja, "karty_w_toku", lambda _u: praca.pop(0) if praca else [])
    wdrozenia = []
    monkeypatch.setattr(wiedza_cli, "wdroz_flote",
                        lambda _u, _ot, log: wdrozenia.append(1) or {"agenci": ["jarvo-futuredoze"], "zrestartowane": ["brama"]})
    stany, logi = [], []
    czekaj = lambda s: stany.append(agenci.stan(u).get("stan"))  # noqa: E731
    assert agenci.wdroz(u, None, log=logi.append, czekaj=czekaj) == 0
    assert stany == ["czeka"] and wdrozenia == [1] and agenci.stan(u)["stan"] == "gotowe"
    assert "jarvo-futuredoze" in agenci.stan(u)["agenci"]

    def pada(_u, _ot, log):
        raise RuntimeError("build floty nie przeszedł")
    monkeypatch.setattr(wiedza_cli, "wdroz_flote", pada)
    assert agenci.wdroz(u, None, log=logi.append, czekaj=czekaj) == 1
    assert agenci.stan(u)["stan"] == "blad" and "build floty" in agenci.stan(u)["opis"]


def test_dopisany_podczas_budowy_czeka_na_swoje_wdrozenie(u, monkeypatch):
    from jarvo import aktualizacja, wiedza_cli
    monkeypatch.setattr(aktualizacja, "karty_w_toku", lambda u: [])
    a = agenci.nowy(u, "Alfa", "pierwsza firma")["name"]
    def instaluj(u, ot, log):
        agenci.nowy(u, "Beta", "druga firma")
        agenci.zlec_wdrozenie(u)
        return {"agenci": ["jarvo", a]}
    monkeypatch.setattr(wiedza_cli, "wdroz_flote", instaluj)
    assert agenci.wdroz(u, None) == 0
    assert agenci.stan(u)["stan"] == "czeka" and agenci.stan(u)["agenci"] == [a]
    assert agenci.wez_prosbe(u)
    monkeypatch.setattr(wiedza_cli, "wdroz_flote", lambda *a, **kw: {"agenci": ["jarvo-alfa"]})
    assert agenci.wdroz(u, None) == 1
    assert agenci.stan(u)["stan"] == "blad" and "jarvo-beta" in agenci.stan(u)["opis"]
    monkeypatch.setattr(wiedza_cli, "wdroz_flote", lambda *a, **kw: {"agenci": ["jarvo-alfa", "jarvo-beta"]})
    assert agenci.wdroz(u, None) == 0
    assert agenci.stan(u)["stan"] == "gotowe" and agenci.stan(u)["agenci"] == [a, "jarvo-beta"]


def test_wdrozenie_nie_restartuje_po_bledzie_kontroli_ani_uplywie_czasu(u, monkeypatch):
    from jarvo import aktualizacja, wiedza_cli
    wdrozenia = []
    monkeypatch.setattr(wiedza_cli, "wdroz_flote", lambda *a, **kw: wdrozenia.append(1))
    u.dane.mkdir(parents=True, exist_ok=True)
    (u.dane / "kanban.db").write_bytes(b"urwany zapis")
    assert agenci.wdroz(u, None) == 1
    assert "kanban.db" in agenci.stan(u)["opis"]
    monkeypatch.setattr(aktualizacja, "karty_w_toku", lambda _: ["t_1 jarvo: trwa"])
    czas = iter((0, agenci.CZEKAJ_MAKS_S))
    assert agenci.wdroz(u, None, zegar=lambda: next(czas)) == 1
    assert "nadal pracują" in agenci.stan(u)["opis"] and not wdrozenia
