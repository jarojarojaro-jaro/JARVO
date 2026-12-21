"""Runner evals: sprawdzenia deterministyczne i format scenariuszy."""

from __future__ import annotations

import fleetlib as fl
from conftest import REPO, load_script

evals = load_script("scripts/run-evals.py")


def test_deterministic_checks():
    scn = {"check": {"cards_assignees_include": ["jarvo-web", "jarvo-studio"], "cards_max": 2}}
    cards = [{"assignee": "jarvo-web"}, {"assignee": "jarvo-sherlock"}, {"assignee": "jarvo-web"}]
    fails = evals.deterministic(scn, "ok", cards)
    assert "brak karty dla jarvo-studio" in fails
    assert "utworzono 3 kart > 2" in fails
    assert evals.deterministic({"check": {"response_equals": "[SILENT]"}}, " [SILENT]\n", []) == []
    assert evals.deterministic({"check": {"response_equals": "[SILENT]"}}, "Jasne!", [])


def test_checks_reference_real_agents():
    active = {a.name for a in fl.load_fleet().active()}
    for path in (REPO / "evals").glob("*/scenarios.yaml"):
        for scn in fl.load_yaml(path)["scenarios"]:
            for agent in (scn.get("check") or {}).get("cards_assignees_include") or []:
                assert agent in active, f"{path.parent.name}/{scn['id']}: {agent}"


def test_dry_run_lists_all(capsys, monkeypatch):
    monkeypatch.setenv("JARVO_EVAL_ALLOW_PROD", "1")
    assert evals.main(["--dry-run"]) == 0
    out = capsys.readouterr().out
    total = sum(len(fl.load_yaml(p)["scenarios"]) for p in (REPO / "evals").glob("*/scenarios.yaml"))
    assert out.strip().endswith(f"{total} scenariuszy")


def test_blokada_produkcji_patrzy_na_katalog_danych(tmp_path, monkeypatch, capsys):
    import evalslib as ev
    from jarvo import sciezki

    dane = tmp_path / "dane"
    dane.mkdir()
    monkeypatch.delenv("JARVO_EVAL_ALLOW_PROD", raising=False)
    monkeypatch.setenv("HERMES_HOME", str(dane))
    assert ev.katalog_danych() == dane
    assert evals.main(["--dry-run"]) == 0
    (dane / "gateway.pid").write_text("1234", encoding="utf-8")
    assert evals.main(["--dry-run"]) == 2
    assert "produkcję" in capsys.readouterr().out
    monkeypatch.delenv("HERMES_HOME", raising=False)
    monkeypatch.setenv("JARVO_ROOT", str(tmp_path / "root"))
    assert ev.katalog_danych() == sciezki.uklad().dane


def test_evals_czyta_model_i_commit_z_buildu_instalacji(tmp_path, monkeypatch):
    import json
    import evalslib as ev

    root = tmp_path / "root"
    profil = root / "build" / "profiles" / "jarvo-web"
    profil.mkdir(parents=True)
    (profil / "config.yaml").write_text("model:\n  default: test/model-instalacji\n", encoding="utf-8")
    (root / "build" / "BUILD.json").write_text(json.dumps({"repo_rev": "deadbeef1234"}), encoding="utf-8")
    monkeypatch.delenv("JARVO_BUILD_DIR", raising=False)
    monkeypatch.setenv("JARVO_ROOT", str(root))
    assert ev.katalog_buildu() == root / "build"
    assert ev.model_z_buildu("jarvo-web") == "test/model-instalacji"
    assert evals.build_commit() == "deadbeef1234"


def test_evals_przekazuje_hermes_home_do_wywolan_hermesa(tmp_path, monkeypatch):
    import json
    import subprocess
    import evalslib as ev

    root = tmp_path / "root"
    monkeypatch.delenv("HERMES_HOME", raising=False)
    monkeypatch.setenv("JARVO_ROOT", str(root))
    oczekiwany = str(ev.katalog_danych())
    wywolania = []
    board_n = 0

    def fake_run(cmd, **kw):
        nonlocal board_n
        wywolania.append((cmd, kw.get("env")))
        if cmd[1:3] == ["kanban", "list"]:
            board_n += 1
            dane = [] if board_n == 1 else [{"id": "c1", "assignee": "jarvo-web", "title": "T"}]
            return subprocess.CompletedProcess(cmd, 0, json.dumps(dane), "")
        return subprocess.CompletedProcess(cmd, 0, "ok\n", "")

    monkeypatch.setattr(evals.subprocess, "run", fake_run)
    monkeypatch.setattr(evals, "judge", lambda *_a, **_k: {"pass": True})
    scn = {"id": "s1", "input": "test", "expect": {"should": ["ok"]}}
    wynik = evals.run_once("jarvo-web", scn, "m", 10, [])
    assert wynik["pass"] is True
    assert len(wywolania) == 4  # board before, run_agent, board after, kanban archive
    assert all(env and env.get("HERMES_HOME") == oczekiwany for _cmd, env in wywolania)
