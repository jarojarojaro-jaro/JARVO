"""Wybór nóg GitHuba dla zmiany i warunek „commit może iść do ludzi” (scripts/testy.py), na atrapie API i gita."""
from __future__ import annotations

from datetime import datetime, timezone
from types import SimpleNamespace

import pytest

import rdzen
import testy
from conftest import REPO

SZYBKA = testy.SZYBKA
PELNE = set(testy.NOGI["natywnie"]) - {SZYBKA}


@pytest.fixture
def zegar(monkeypatch):
    """Zegar testu: `sleep` przesuwa czas i wykonuje to, co miało się stać do tej chwili (`potem`)."""
    z = SimpleNamespace(teraz=0.0, potem=[])

    def sleep(s):
        z.teraz += s
        for wpis in [w for w in z.potem if w[0] <= z.teraz]:
            z.potem.remove(wpis)
            wpis[1]()
    monkeypatch.setattr(testy, "time", SimpleNamespace(monotonic=lambda: z.teraz, time=lambda: z.teraz, sleep=sleep))
    monkeypatch.delenv("GITHUB_RUN_ID", raising=False)
    return z


@pytest.fixture
def historia(monkeypatch, zegar):
    """Kolejne commity `c0, c1, …` z listą zmienionych plików i przebiegi GitHuba w kolejności powstania."""
    zmiany: list[list[str]] = [[]]
    biegi: list[dict] = []
    nr = lambda sha: int(sha[1:])                                                    # noqa: E731

    def git(*a, kod=False):
        if "merge-base" in a:
            return nr(a[-2]) <= nr(a[-1])
        if a[0] == "rev-parse":                                                      # <sha>:rust
            sha = nr(a[1].split(":")[0])
            return f"drzewo{max([0, *(i for i in range(sha + 1) if any(p.startswith('rust/') for p in zmiany[i]))])}\n"
        return a[-1]
    monkeypatch.setattr(testy, "git", git)
    monkeypatch.setattr(testy, "zmienione", lambda od, do: [p for z in zmiany[nr(od) + 1:nr(do) + 1] for p in z])

    def api(sciezka):
        if "/jobs" in sciezka:
            return {"jobs": [{"name": n, "conclusion": "cancelled" if w == testy.BEZ_MASZYNY else w,
                              "steps": [] if w == testy.BEZ_MASZYNY else [{}]}
                             for n, w in biegi[int(sciezka.split("/")[2])]["zadania"].items()]}
        sha = sciezka.partition("head_sha=")[2].partition("&")[0]
        return {"workflow_runs": [b for b in reversed(biegi) if sha in ("", b["head_sha"])]}
    monkeypatch.setattr(testy, "api", api)

    class H:
        def commit(self, *pliki: str) -> str:
            zmiany.append(list(pliki))
            return f"c{len(zmiany) - 1}"

        def przebieg(self, sha: str, zadania: dict[str, str | None], status="completed") -> dict:
            biegi.append({"id": len(biegi), "head_sha": sha, "status": status, "run_attempt": 1, "zadania": zadania,
                          "html_url": f"bieg-{len(biegi)}",
                          "updated_at": datetime.fromtimestamp(zegar.teraz, timezone.utc).isoformat()})
            return biegi[-1]

        def bieg(self, sha: str, *nogi: str, wynik="success", status="completed", **inne: str | None) -> dict:
            """`inne`: noga (spacja jako „_”, „-” jako „__”) → wynik inny niż `wynik`."""
            inne = {n.replace("__", "-").replace("_", " "): w for n, w in inne.items()}
            return self.przebieg(sha, {testy.zadanie("natywnie", n)["nazwa"]: inne.get(n, wynik) for n in nogi}, status)

        def plan(self, sha: str) -> set[str]:
            return set(testy.do_uruchomienia("natywnie", sha, testy.podstawy("natywnie", sha, ("zielona", "trwa"))))

        def komplet(self, sha: str, czekaj: int = 0) -> bool:
            return testy.main(["komplet", sha, "--przebieg", "natywnie", "--czekaj", str(czekaj)]) == 0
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
    historia.bieg(zly, *PELNE, W64_funkcje="failure")
    opis = historia.commit("docs/HQ.md")
    assert historia.plan(opis) == {"W64 funkcje"} and not historia.komplet(opis)
    historia.bieg(opis, "W64 funkcje")
    assert historia.komplet(opis) and not historia.komplet(zly)


def test_trwajacy_przebieg_nie_rusza_drugi_raz_ale_nie_wystarcza(historia):
    rust = historia.commit("rust/x.rs")
    historia.bieg(rust, *PELNE, wynik=None)
    opis = historia.commit("docs/HQ.md")
    assert historia.plan(opis) == set() and not historia.komplet(opis)


def test_komplet_czeka_na_nogi_rownoleglego_przebiegu(historia, zegar):
    """24.12: przebieg z pusha na main (51515106441) skończył się czerwono po 8 min, bo w równoległym przebiegu tego
    samego commita (51514015886) Mac nie dostał maszyny; po ponowieniu tamten był cały zielony."""
    sha = historia.commit("rust/x.rs")
    b = historia.bieg(sha, *PELNE, wynik=None, status="in_progress", MARM_wszystko=testy.BEZ_MASZYNY)
    mac = testy.zadanie("natywnie", "MARM wszystko")["nazwa"]

    def koniec_proby():
        b["zadania"].update({n: "success" for n in b["zadania"] if n != mac})
        b.update(status="completed", updated_at=datetime.fromtimestamp(zegar.teraz, timezone.utc).isoformat())
    zegar.potem = [(2400, koniec_proby),
                   (2520, lambda: (b["zadania"].update({mac: None}), b.update(status="in_progress", run_attempt=2))),
                   (4200, lambda: (b["zadania"].update({mac: "success"}), b.update(status="completed")))]
    assert historia.komplet(sha, czekaj=13000) and 4200 <= zegar.teraz < 4400


def test_komplet_nie_czeka_na_to_co_nie_wroci(historia, zegar, monkeypatch):
    sha = historia.commit("rust/x.rs")
    b = historia.bieg(sha, *PELNE, wynik=None, status="in_progress", W64_funkcje="failure")
    assert not historia.komplet(sha, czekaj=13000) and zegar.teraz == 0, "czerwona noga: wynik jest już znany"
    b["zadania"] = {n: "success" for n in b["zadania"]}
    b["zadania"][testy.zadanie("natywnie", "MARM wszystko")["nazwa"]] = testy.BEZ_MASZYNY
    monkeypatch.setenv("GITHUB_RUN_ID", str(b["id"]))
    historia.bieg(sha, "MARM wszystko", wynik=testy.BEZ_MASZYNY, status="in_progress")
    assert not historia.komplet(sha, czekaj=13000) and zegar.teraz == 0, "ponowienie ruszy dopiero po końcu tego przebiegu"
    monkeypatch.delenv("GITHUB_RUN_ID")
    b.update(status="completed", run_attempt=testy.PROBY_MASZYNY)
    sam = historia.commit("rust/y.rs")
    historia.bieg(sam, *PELNE, MARM_wszystko=testy.BEZ_MASZYNY).update(run_attempt=testy.PROBY_MASZYNY)
    assert not historia.komplet(sam, czekaj=13000) and zegar.teraz == 0, "wszystkie ponowienia zużyte"


@pytest.fixture
def wydanie(historia, zegar, monkeypatch):
    """`wydanie(sha)` czeka na programy commita; wydanie jest od chwili `wydanie.od`."""
    def pobierz(adres, co):
        if zegar.teraz < czekaj.od:
            raise rdzen.BrakWydania(co)
        return "\n".join(f"0 {n}" for p in testy.PLATFORMY.values() for n in testy.pliki_wydania(p)).encode()
    monkeypatch.setattr(rdzen, "_pobierz", pobierz)
    monkeypatch.setattr(rdzen, "skrot", lambda app: "0" * 64)

    def czekaj(sha):
        testy.czekaj_na_rdzen(sha, set(testy.SYSTEMY), 3300)
    czekaj.od = float("inf")
    return czekaj


def test_programy_buduje_przebieg_wczesniejszego_commita(historia, zegar, wydanie):
    """24.12, 307: po starcie budowy (51509011064) doszedł commit bez zmian w rust/, a plan (51510896353) szukał budowy
    tylko pod nowym commitem i po 5 min skończył błędem."""
    historia.przebieg(historia.commit("rust/x.rs"), {"windows-x64": None}, "in_progress")
    wydanie.od = 1160
    wydanie(historia.commit("hq/web/src/start.js"))
    assert 1160 <= zegar.teraz < 1200


def test_budowa_innego_rust_to_nie_ta(historia, zegar, wydanie):
    historia.przebieg(historia.commit("rust/x.rs"), {"windows-x64": None}, "in_progress")
    with pytest.raises(SystemExit, match="nie ma przebiegu dla tego rust/"):
        wydanie(historia.commit("rust/y.rs"))
    assert 300 < zegar.teraz < 400


def test_programy_czekaja_na_ponowienie_bez_maszyny(historia, zegar, wydanie):
    """24.12, 308: macos-arm64 nie dostał maszyny, `ponow` puścił go od nowa, a plan (51543918112) skończył się błędem
    w przerwie między próbami. Czerwone testy cargo też nie znaczą, że wydania nie będzie: ono na nie nie czeka."""
    sha = historia.commit("rust/x.rs")
    b = historia.przebieg(sha, {"windows-x64": "success", "macos-arm64": testy.BEZ_MASZYNY, "testy windows-2025": "failure"})
    b["conclusion"] = "failure"
    zegar.potem = [(90, lambda: (b.update(status="in_progress"), b["zadania"].update({"macos-arm64": None})))]
    wydanie.od = 900
    wydanie(sha)
    assert 900 <= zegar.teraz < 950


def test_programy_czerwona_budowa_konczy_od_razu(historia, zegar, wydanie):
    sha = historia.commit("rust/x.rs")
    historia.przebieg(sha, {"windows-x64": "failure", "macos-arm64": testy.BEZ_MASZYNY})
    with pytest.raises(SystemExit, match="skończył się błędem"):
        wydanie(sha)
    assert zegar.teraz == 0
    historia.przebieg(sha, {"windows-x64": None}, "in_progress")
    with pytest.raises(SystemExit, match="nie oddał go w 55 min"):
        wydanie(sha)


def test_kazdy_plik_repo_ma_znana_czesc():
    """Pliki, od których zależy instalacja, nie wpadają do części, która jej nie uruchamia."""
    for plik in ("fleet.yaml", "vendor/natywne.yaml", "scripts/rdzen.py", "infra/node/package.json",
                 "zgody/plugin.yaml", "jarvo/start.py", ".github/workflows/natywnie.yml",
                 "profiles/jarvo-wideo/scripts/film.py", "shared/skills/warsztat-3d/scripts/cad.py"):
        assert testy.czesc(plik) == "instalacja", plik
    assert testy.czesc("tests/live/natywnie_panel.py") == "panel"
    assert testy.czesc("tests/live/natywnie_update.py") == "zywe" and testy.czesc("tests/test_site.py") == "testy"


def test_brak_maszyny_macos_nie_wstrzymuje_linuksa_i_windowsa(historia):
    """24.12: macOS stał w kolejce ponad 40 min, a z nim gotowe wgranie na serwer z Linuksem. `stabilna` dalej czeka."""
    sha = historia.commit("rust/x.rs")
    historia.bieg(sha, *(n for n in PELNE if not n.startswith("MARM")))
    assert testy.main(["komplet", sha, "--przebieg", "natywnie", "--systemy", "linux-windows"]) == 0
    assert not historia.komplet(sha)


def test_macierz_budowy_daje_wszystkie_pliki_wydania():
    """Każdy program wydania buduje dokładnie jedno zadanie, a publikacja liczy pliki Linuksa i Windowsa."""
    lista = testy.budowy(sorted(testy.PLATFORMY.values()))
    for p in testy.PLATFORMY.values():
        programy = sorted(x for b in lista if b["platforma"] == p for x in b["programy"].split())
        assert programy == ["jarvo", "jarvo-komputer", "jarvo-panel", "jarvo-wtyczki"], p
        assert sum(bool(b["proby"]) for b in lista if b["platforma"] == p) == (p in testy.PROBY)
    ile = sum(len(testy.pliki_wydania(p)) for p in testy.PLATFORMY.values() if not p.startswith("macos"))
    assert f'"$n" != {ile} ' in (REPO / ".github" / "workflows" / "rdzen.yml").read_text(encoding="utf-8")


def test_nazwy_plikow_dla_windowsa_i_maca():
    zle = testy.zle_nazwy(["a/b.md", "a/B.md", "x/aux.py", "y/co: to.md", "z/kropka.", "ok/płatność, krok.md"])
    assert len(zle) == 4 and not any("płatność" in z for z in zle)


def test_testy_zmiany_trafiaja_w_pliki_ktore_je_wymieniaja():
    assert testy.testy_zmiany(["tests/test_lektor_pl.py", "docs/HQ.md"]) == ["tests/test_lektor_pl.py"]
    assert "tests/test_natywne_cli.py" in testy.testy_zmiany(["jarvo/bootstrap/install.sh"])
    assert (REPO / "hq").is_dir() and "tests/test_hq_front.py" in testy.testy_zmiany(["hq/web/src/start.js"])
