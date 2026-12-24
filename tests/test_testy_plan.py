"""Wybór nóg GitHuba dla zmiany i warunek „commit może iść do ludzi” (scripts/testy.py), na atrapie API i gita."""
from __future__ import annotations

import pytest

import testy
from conftest import REPO

SZYBKA = testy.SZYBKA
PELNE = set(testy.NOGI["natywnie"]) - {SZYBKA}


@pytest.fixture
def historia(monkeypatch):
    """Kolejne commity `c0, c1, …` z listą zmienionych plików; `biegi`: (commit, {nazwa zadania: wynik})."""
    zmiany: list[list[str]] = [[]]
    biegi: list[tuple[str, dict]] = []
    nr = lambda sha: int(sha[1:])                                                    # noqa: E731
    monkeypatch.setattr(testy, "git", lambda *a, kod=False: nr(a[-2]) <= nr(a[-1]) if "merge-base" in a else a[-1])
    monkeypatch.setattr(testy, "zmienione", lambda od, do: [p for z in zmiany[nr(od) + 1:nr(do) + 1] for p in z])

    def api(sciezka):
        if "/jobs" in sciezka:
            return {"jobs": [{"name": n, "conclusion": w} for n, w in biegi[int(sciezka.split("/")[2])][1].items()]}
        return {"workflow_runs": [{"id": i, "head_sha": sha} for i, (sha, _) in reversed(list(enumerate(biegi)))]}
    monkeypatch.setattr(testy, "api", api)

    class H:
        def commit(self, *pliki: str) -> str:
            zmiany.append(list(pliki))
            return f"c{len(zmiany) - 1}"

        def bieg(self, sha: str, *nogi: str, wynik="success", czerwona="") -> None:
            biegi.append((sha, {testy.zadanie("natywnie", n)["nazwa"]: "failure" if n == czerwona else wynik for n in nogi}))

        def plan(self, sha: str) -> set[str]:
            return set(testy.do_uruchomienia("natywnie", sha, testy.podstawy("natywnie", sha, z_trwajacymi=True)))

        def komplet(self, sha: str) -> bool:
            return testy.main(["komplet", sha, "--przebieg", "natywnie"]) == 0
    return H()


def test_panel_i_skill_tylko_szybka_noga(historia):
    historia.bieg(historia.commit("rust/jarvo/src/main.rs"), *PELNE)
    panel = historia.commit("hq/web/src/start.js")
    assert historia.plan(panel) == {SZYBKA} and not historia.komplet(panel)
    historia.bieg(panel, SZYBKA)
    assert historia.plan(panel) == set() and historia.komplet(panel)
    assert historia.plan(historia.commit("docs/HQ.md", "README.md")) == set()
    assert historia.plan(historia.commit("profiles/jarvo-web/skills/seo/SKILL.md")) == {SZYBKA}


def test_instalator_systemu_i_nieznany_plik(historia):
    historia.bieg(historia.commit("rust/x.rs"), *PELNE)
    windows = historia.commit("jarvo/bootstrap/install.ps1")
    assert historia.plan(windows) == {n for n in PELNE if n.startswith("W")}
    historia.bieg(windows, *historia.plan(windows))
    assert historia.plan(historia.commit("nowy-katalog/plik.bin")) == PELNE


def test_czerwona_noga_wraca_az_do_zielonej(historia):
    """Commit z samym opisem po czerwonym Windowsie nie jest dobry dla ludzi: biegnie znowu ta jedna noga."""
    historia.bieg(historia.commit("rust/x.rs"), *PELNE)
    zly = historia.commit("rust/y.rs")
    historia.bieg(zly, *PELNE, czerwona="W64 funkcje")
    opis = historia.commit("docs/HQ.md")
    assert historia.plan(opis) == {"W64 funkcje"} and not historia.komplet(opis)
    historia.bieg(opis, "W64 funkcje")
    assert historia.komplet(opis) and not historia.komplet(zly)


def test_trwajacy_przebieg_nie_rusza_drugi_raz_ale_nie_wystarcza(historia):
    rust = historia.commit("rust/x.rs")
    historia.bieg(rust, *PELNE, wynik=None)
    opis = historia.commit("docs/HQ.md")
    assert historia.plan(opis) == set() and not historia.komplet(opis)


def test_kazdy_plik_repo_ma_znana_czesc():
    """Pliki, od których zależy instalacja, nie wpadają do części, która jej nie uruchamia."""
    for plik in ("fleet.yaml", "vendor/natywne.yaml", "rust/README.md", "scripts/rdzen.py", "infra/node/package.json",
                 "zgody/plugin.yaml", "jarvo/start.py", ".github/workflows/natywnie.yml",
                 "profiles/jarvo-wideo/scripts/film.py", "shared/skills/warsztat-3d/scripts/cad.py"):
        assert testy.czesc(plik) == "instalacja", plik
    assert testy.czesc("tests/live/natywnie_panel.py") == "panel"
    assert testy.czesc("tests/live/natywnie_update.py") == "zywe" and testy.czesc("tests/test_site.py") == "testy"


def test_nazwy_plikow_dla_windowsa_i_maca():
    zle = testy.zle_nazwy(["a/b.md", "a/B.md", "x/aux.py", "y/co: to.md", "z/kropka.", "ok/płatność, krok.md"])
    assert len(zle) == 4 and not any("płatność" in z for z in zle)


def test_testy_zmiany_trafiaja_w_pliki_ktore_je_wymieniaja():
    assert testy.testy_zmiany(["tests/test_site.py", "docs/HQ.md"]) == ["tests/test_site.py"]
    assert "tests/test_natywne_cli.py" in testy.testy_zmiany(["jarvo/bootstrap/install.sh"])
    assert (REPO / "hq").is_dir() and "tests/test_hq_front.py" in testy.testy_zmiany(["hq/web/src/start.js"])
