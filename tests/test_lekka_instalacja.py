"""Lekka instalacja (JARVO_LEKKA=1, docs/INSTALER.md „Lekka instalacja”): rdzeń z sekcji `lekka` manifestu i dodatki.

Sekcja `lekka` prawdziwego manifestu obejmuje każdy wpis `kiedy: instalacja` (rdzeń albo dodatek) i trafia do locka;
wybór części dla lekkiej i pełnej instalacji (narzędzia, venvy, modele, Tesseract, narzędzia npm floty) i miejsce
z manifestu; dodatki z JARVO_DODATKI, „wszystkie” i wykryte w narzedzia.json; przebieg instalatora na atrapach z profilem
zapamiętanym w <stan>/ustawienia.json, który trzyma ponowna instalacja (jak `jarvo update`: bez zmiennej w otoczeniu);
polecenie `jarvo dodatki` (lista, nieznana nazwa, pełna instalacja, doinstalowanie przez instalator z opcjami tej
instalacji) bez sieci; profil w doctor i status jako informacja; programy floty i wektory skarbca z podpowiedzią.
"""
from __future__ import annotations

import json
import os
import re
import subprocess
import sys
from pathlib import Path
from types import SimpleNamespace

import pytest

from conftest import REPO, WINDOWS

sys.path.insert(0, str(REPO))
from jarvo import aktualizacja, cli, dodatki, instalator, manifest, programy_floty, sciezki, srodowisko  # noqa: E402
from jarvo import wiedza_cli  # noqa: E402

import build  # noqa: E402  (scripts/ w sys.path z conftest)
import fleetlib as fl  # noqa: E402
import natywne  # noqa: E402
import test_natywne_cli as tc  # noqa: E402
import test_natywne_instalacja as ti  # noqa: E402

stanowisko = tc.stanowisko
serwer = tc.serwer
MB, GB = instalator.MB, instalator.GB
LEKKA = manifest.lekka(REPO)


def _uklad(tmp_path: Path) -> sciezki.Uklad:
    return ti.uklad(tmp_path / "j")


def _ustawienia(u: sciezki.Uklad, **zmienne: str) -> None:
    (u.stan / "ustawienia.json").write_text(json.dumps(zmienne), encoding="utf-8")


def _spis(u: sciezki.Uklad, *klucze: str) -> None:
    (u.stan / "narzedzia.json").write_text(json.dumps({k: {"wersja": "1", "katalog": "/x"} for k in klucze}),
                                           encoding="utf-8")


# ---------------------------------------------------------------- manifest

def test_sekcja_lekka_obejmuje_kazdy_wpis_instalacji_i_jest_w_locku():
    dane = natywne.wczytaj()
    assert natywne._bledy_lekkiej(dane) == []
    lock = json.loads((REPO / manifest.LOCK).read_text(encoding="utf-8"))
    assert lock["lekka"] == LEKKA and set(LEKKA["dodatki"]) == {"narzedzia", "lektor", "ocr", "seo", "dokumenty",
                                                                 "media"}
    assert LEKKA["rdzen"]["narzedzia"] == ["uv", "python313", "git", "node", "ripgrep", "jq"]
    zle = json.loads(json.dumps(dane))
    zle["lekka"]["dodatki"]["seo"]["venvy"] = ["nie-ma"]
    zle["lekka"]["dodatki"]["wszystkie"] = {"narzedzia": "pandoc"}
    zle["lekka"]["dodatki"]["media"]["zrodla_skilli"] = ["hyperframes", "nie-ma-zrodla"]
    b = "\n".join(natywne._bledy_lekkiej(zle))
    for fragment in ("venvy: 'nie-ma' nie ma w manifeście", "venvy/claude-seo (kiedy: instalacja) nie jest w rdzeniu",
                     "bez „wszystkie”", "wszystkie: brak pola opis", "narzedzia to lista nazw",
                     "zrodla_skilli: 'nie-ma-zrodla'"):
        assert fragment in b, b
    assert "'hyperframes'" not in b
    assert "lekka" not in natywne.lock({k: v for k, v in dane.items() if k != "lekka"})


# ---------------------------------------------------------------- wybór części

@pytest.mark.parametrize("platforma", ["linux-arm64", "linux-x64", "windows-x64", "macos-arm64"])
def test_lekka_bierze_rdzen_a_pelna_wszystko(tmp_path, platforma):
    u = _uklad(tmp_path)
    pelna = instalator.profil_instalacji(u, REPO, {}, platforma)
    assert not pelna.lekka and pelna.czesci is None and pelna.ustawienia() == {}
    lekka = instalator.profil_instalacji(u, REPO, {"JARVO_LEKKA": "1"}, platforma)
    assert lekka.lekka and lekka.dodatki == () and lekka.ustawienia() == {"JARVO_LEKKA": "1"}
    narz = manifest.wczytaj(REPO)
    wszystkie = instalator.narzedzia_instalacji(narz, platforma)
    rdzen = [n for n in wszystkie if lekka.dozwolone("narzedzia", n)]
    assert set(rdzen) == set(LEKKA["rdzen"]["narzedzia"]) & set(wszystkie)
    assert {"uv", "python313", "node", "ripgrep", "jq"} <= set(rdzen)
    assert not {"lightpanda", "agent-browser"} & set(rdzen)
    assert not {"python312", "pixi", "ffmpeg", "pandoc", "chrome-headless-shell"} & set(rdzen)
    for sekcja in ("venvy", "modele"):
        assert not [n for n in getattr(manifest, sekcja)(REPO) if lekka.dozwolone(sekcja, n)]
    assert not lekka.dozwolone("kroki", "tesseract") and not lekka.dozwolone("kroki", "node-floty")
    # miejsce z manifestu: lekka bez venvów, modeli, Tesseracta i narzędzi npm, z Hermesem i flotą
    p_lekka = instalator.potrzebne_miejsce(u, REPO, platforma, wszystko=True, profil=lekka)
    p_pelna = instalator.potrzebne_miejsce(u, REPO, platforma, wszystko=True)
    opisy = {p.opis.split(" (")[0] for p in p_lekka}
    assert not opisy & {"venvy", "modele", "Tesseract", "narzędzia npm floty"} and "Hermes" in opisy
    zostaje = sum(p.zostaje for p in p_lekka)
    assert zostaje < sum(p.zostaje for p in p_pelna) - 2 * GB, instalator.gb(zostaje)
    bez_floty = sum(p.zostaje for p in p_lekka if not p.opis.startswith(("źródła skilli", "build floty", "profile")))
    assert bez_floty < (3.3 if platforma.startswith("linux") else 4.0) * GB, instalator.gb(bez_floty)


def test_dodatki_z_otoczenia_ustawien_i_wykryte_w_spisie(tmp_path):
    u, pl = _uklad(tmp_path), "linux-x64"
    p = instalator.profil_instalacji(u, REPO, {"JARVO_LEKKA": "1", "JARVO_DODATKI": "OCR, seo nie-ma"}, pl)
    assert p.dodatki == ("ocr", "seo") and p.nieznane == ("nie-ma",)
    assert p.dozwolone("venvy", "ocr") and p.dozwolone("venvy", "claude-seo") and p.dozwolone("kroki", "tesseract")
    assert p.dozwolone("narzedzia", "python312") and not p.dozwolone("venvy", "narzedzia")
    assert p.ustawienia() == {"JARVO_LEKKA": "1", "JARVO_DODATKI": "ocr,seo"}
    # zapamiętane w <stan>/ustawienia.json: bez zmiennych w otoczeniu (autostart, aktualizacja) ten sam wybór
    _ustawienia(u, JARVO_LEKKA="1", JARVO_DODATKI="ocr,seo")
    assert instalator.profil_instalacji(u, REPO, {}, pl) == p.__class__(**{**p.__dict__, "nieznane": ()})
    assert instalator.profil_instalacji(u, REPO, {"JARVO_LEKKA": "0"}, pl).czesci is None
    # dodatek, którego części już są w narzedzia.json (np. po pełnej instalacji), zostaje i dostaje aktualizacje
    _ustawienia(u, JARVO_LEKKA="1")
    _spis(u, "python312", "venv-narzedzia", "model-e5-small", "model-matcha-pl")
    braki = instalator.braki_dodatkow(u, REPO, pl)
    assert braki["narzedzia"] == [] and braki["lektor"] == ["model-paradee"] and "venv-ocr" in braki["ocr"]
    assert instalator.profil_instalacji(u, REPO, {}, pl).dodatki == ("narzedzia",)
    w = instalator.profil_instalacji(u, REPO, {"JARVO_DODATKI": "wszystkie"}, pl)
    assert w.dodatki == tuple(sorted(LEKKA["dodatki"])) and w.ustawienia()["JARVO_DODATKI"] == "wszystkie"
    assert w.dozwolone("kroki", "node-floty") and w.dozwolone("modele", "fonty-noto-emoji")


def test_wersja_bez_sekcji_lekkiej_instaluje_sie_w_calosci(tmp_path, stanowisko):
    s = stanowisko
    s["env"] = {"JARVO_LEKKA": "1"}
    app = tc._aplikacja(tmp_path, s["adres"], s["www"])
    assert tc._instaluj(s, app) == 0, "\n".join(s["log"])
    log = "\n".join(s["log"])
    assert "Python 3.12" in log and "nie ma profilu lekkiego: instalacja w całości" in log
    assert "JARVO_LEKKA" not in json.loads((s["u"].stan / "ustawienia.json").read_text(encoding="utf-8"))


# ---------------------------------------------------------------- przebieg instalatora i aktualizacja

def _app_lekka(tmp_path: Path, adres: str, www: Path) -> Path:
    """_pelna_aplikacja z sekcją lekka: rdzeń uv, Python 3.13, git i Node.js; dodatki lektor (Python 3.12, venv
    narzędzi, model paradee, źródło skilli src-lektor) i ocr (pixi i Tesseract)."""
    app = ti._pelna_aplikacja(tmp_path, adres, www)
    lock = json.loads((app / manifest.LOCK).read_text(encoding="utf-8"))
    lock["lekka"] = {"rdzen": {"narzedzia": ["uv", "python313", "git", "node"]},
                     "dodatki": {"lektor": {"opis": "lektor", "narzedzia": ["python312"], "venvy": ["narzedzia"],
                                            "modele": ["paradee"], "zrodla_skilli": ["src-lektor"]},
                                 "ocr": {"opis": "ocr", "narzedzia": ["pixi"], "kroki": ["tesseract"]}}}
    (app / manifest.LOCK).write_text(json.dumps(lock), encoding="utf-8")
    return app


def _kroki(s) -> list[str]:
    return re.findall(r"^\[[#-]+\] +\d+/\d+  (.+)$", "\n".join(s["log"]), re.M)


def test_lekka_instalacja_na_atrapach_i_profil_przez_aktualizacje(tmp_path, stanowisko):
    s, u = stanowisko, stanowisko["u"]
    v, t, p = ti.AtrapaVenvow(), ti.AtrapaTesseracta(), ti.AtrapaProgramow()
    s["moduly"].update({"venvy": v, "modele": ti.AtrapaModeli(), "tesseract": t, "bin_floty": p})
    app = _app_lekka(tmp_path, s["adres"], s["www"])
    s["env"] = {"JARVO_LEKKA": "1"}
    assert tc._instaluj(s, app) == 0, "\n".join(s["log"])
    kroki = _kroki(s)
    assert kroki[:4] == ["Sprawdzenie komputera", "Katalogi", "uv", "Python 3.13"]
    assert not {"Python 3.12", "pixi", "Venv narzedzia", "Model paradee", "Tesseract"} & set(kroki)
    assert "Programy floty" in kroki and "Flota" in kroki
    assert s["flota"].wywolania[-1]["bez_zrodel"] == ["src-lektor"]       # build floty bez skilli dodatku
    assert any("Lekka instalacja (JARVO_LEKKA=1): rdzeń, dodatki: bez dodatków" in x for x in s["log"])
    assert set(srodowisko.narzedzia(u)) == {"uv", "python313", "node"} | ({"git"} if WINDOWS else set())
    port = {"JARVO_PANEL_PORT": "19199"}                                    # tc._ot: port panelu prób
    assert json.loads((u.stan / "ustawienia.json").read_text(encoding="utf-8")) == {**port, "JARVO_LEKKA": "1"}
    if WINDOWS:                                       # Windows: bez venvu narzędzi programy floty pominięte
        assert not p.wywolania
    else:                                             # POSIX: python3, jarvo-tts, jarvo-stt na Pythonie 3.13 Jarva
        assert p.wywolania[0][0] == Path(srodowisko.narzedzia(u)["python313"]["katalog"]) / "bin" / "python3"
    # ponowna instalacja bez zmiennej (autostart, `jarvo update` w nowym procesie): profil z ustawienia.json
    s["env"] = {}
    assert tc._instaluj(s, app) == 0, "\n".join(s["log"])
    assert "Python 3.12" not in _kroki(s) and "Gotowe. Zmiany w tym przebiegu: brak." in s["log"]
    # dodatek ocr (jak `jarvo dodatki ocr`): pixi i Tesseract, wybór zostaje na następne przebiegi
    s["env"] = {"JARVO_DODATKI": "ocr"}
    assert tc._instaluj(s, app) == 0, "\n".join(s["log"])
    assert {"pixi", "Tesseract"} <= set(_kroki(s)) and "Venv narzedzia" not in _kroki(s)
    assert json.loads((u.stan / "ustawienia.json").read_text(encoding="utf-8")) == {**port, "JARVO_LEKKA": "1",
                                                                                   "JARVO_DODATKI": "ocr"}
    s["env"] = {}
    assert tc._instaluj(s, app) == 0, "\n".join(s["log"])
    assert "Tesseract" in _kroki(s) and "Model paradee" not in _kroki(s)
    # JARVO_LEKKA=0: pełna instalacja, profil znika z ustawienia.json
    s["env"] = {"JARVO_LEKKA": "0"}
    assert tc._instaluj(s, app) == 0, "\n".join(s["log"])
    assert {"Python 3.12", "Venv narzedzia", "Model paradee"} <= set(_kroki(s))
    assert s["flota"].wywolania[-1]["bez_zrodel"] == []
    assert "JARVO_LEKKA" not in json.loads((u.stan / "ustawienia.json").read_text(encoding="utf-8"))


# ---------------------------------------------------------------- jarvo dodatki, status, doctor

class AtrapaAktualizacji:
    def __init__(self, opcje):
        self.opcje = opcje

    def opcje_instalacji(self, u, ot):
        return list(self.opcje), "--bez-startu" not in self.opcje


def _zainstalowana(tmp_path: Path, **ustawienia: str) -> tuple[sciezki.Uklad, Path]:
    """Instalacja z current.json wskazującym kod z sekcją lekka (manifest atrap bez sieci: rdzeń uv i Python 3.13,
    dodatki dokumenty (pandoc) i narzedzia (Python 3.12))."""
    u = sciezki.uklad({"JARVO_ROOT": str(tmp_path / "j")})
    for k in u.katalogi():
        k.mkdir(parents=True, exist_ok=True)
    app = tmp_path / "app-dodatki"
    (app / "vendor").mkdir(parents=True)
    (app / "jarvo").mkdir()
    (app / "jarvo" / "start.py").write_text("# atrapa\n", encoding="utf-8")
    plik = {"url": "https://example.invalid/a.tar.gz", "sha256": "1" * 64, "rozmiar": 10 * MB, "format": "tar.gz"}
    narz = {n: {"wersja": "1", "kiedy": "instalacja", "pliki": {p: plik for p in sciezki.PLATFORMY}}
            for n in ("uv", "python313", "python312", "pandoc")}
    (app / manifest.LOCK).write_text(json.dumps({
        "version": 1, "hermes": dict(tc.HERMES_PIN), "narzedzia": narz, "modele": {}, "venvy": {},
        "lekka": {"rdzen": {"narzedzia": ["uv", "python313"]},
                  "dodatki": {"dokumenty": {"opis": "pandoc", "narzedzia": ["pandoc"]},
                              "narzedzia": {"opis": "venv narzędzi", "narzedzia": ["python312"]}}}}),
        encoding="utf-8")
    (u.program / "current.json").write_text(json.dumps({"app": str(app), "wersja": "abc"}), encoding="utf-8")
    if ustawienia:
        _ustawienia(u, **ustawienia)
    return u, app


def test_jarvo_dodatki_lista_nieznana_nazwa_i_pelna_instalacja(tmp_path, capsys, monkeypatch):
    wywolania = []
    monkeypatch.setattr(instalator, "instaluj", lambda *a, **kw: wywolania.append((a, kw)) or 0)
    ot = tc._ot(tmp_path)
    assert cli.main(["dodatki"], otoczenie=ot) == 1                     # bez instalacji
    assert "nie jest zainstalowane" in capsys.readouterr().err
    u, _app = _zainstalowana(tmp_path, JARVO_LEKKA="1")
    assert cli.main(["dodatki"], otoczenie=tc._ot(tmp_path)) == 0
    out = capsys.readouterr().out
    assert "Profil instalacji: lekka" in out and re.search(r"\[brak\]  dokumenty\s+pandoc \(ok\. 0,03 GB", out)
    assert "jarvo dodatki --wszystkie" in out
    assert cli.main(["dodatki", "ocr"], otoczenie=tc._ot(tmp_path)) == 2
    assert "Nie znam dodatku: ocr. Są: dokumenty, narzedzia" in capsys.readouterr().err
    _ustawienia(u)                                                     # pełna instalacja
    assert cli.main(["dodatki", "dokumenty"], otoczenie=tc._ot(tmp_path)) == 0
    assert "To pełna instalacja" in capsys.readouterr().out and not wywolania


def test_jarvo_dodatki_doinstalowuje_instalatorem_z_opcjami_tej_instalacji(tmp_path, capsys, monkeypatch):
    u, app = _zainstalowana(tmp_path, JARVO_LEKKA="1", JARVO_DODATKI="narzedzia")
    wywolania = []

    def instaluj(uklad, kod, **kw):
        wywolania.append((uklad, kod, kw, dict(kw["otoczenie"].env)))
        return 0
    monkeypatch.setattr(instalator, "instaluj", instaluj)
    ot = tc._ot(tmp_path, moduly={"aktualizacja": AtrapaAktualizacji(["--bez-autostartu"])})
    assert cli.main(["dodatki", "dokumenty"], otoczenie=ot) == 0
    assert "Doinstalowuję: dokumenty" in capsys.readouterr().out
    (uklad, kod, kw, env), = wywolania
    assert uklad.root == u.root and kod == app
    assert kw["autostart"] is False and kw["start"] is True and kw["bez_path"] is False
    assert env["JARVO_LEKKA"] == "1" and env["JARVO_DODATKI"] == "narzedzia,dokumenty"
    # --wszystkie: zapamiętane „wszystkie” (także dodatki nowych wersji); gotowy dodatek bez instalatora
    ot = tc._ot(tmp_path, moduly={"aktualizacja": AtrapaAktualizacji(["--bez-path", "--bez-startu"])})
    assert cli.main(["dodatki", "--wszystkie"], otoczenie=ot) == 0
    assert wywolania[-1][3]["JARVO_DODATKI"] == "wszystkie" and wywolania[-1][2]["start"] is False
    assert wywolania[-1][2]["bez_path"] is True
    _spis(u, "pandoc")
    assert cli.main(["dodatki", "dokumenty"], otoczenie=ot) == 0
    assert "Już są: dokumenty." in capsys.readouterr().out and len(wywolania) == 2


def test_status_i_doctor_pokazuja_profil_jako_informacje(tmp_path):
    u, app = _zainstalowana(tmp_path, JARVO_LEKKA="1")
    _spis(u, "uv", "python313", "pandoc")
    st = dodatki.stan(u, app, "linux-x64")
    assert st["profil"] == "lekka" and st["dodatki"]["dokumenty"]["jest"]
    assert st["dodatki"]["narzedzia"]["brakuje"] == ["python312"]
    wynik = dodatki.sprawdzenie(u)
    assert wynik["stan"] == "ok" and "lekka, dodatki: dokumenty; nie zainstalowane: narzedzia (jarvo dodatki" \
        in wynik["opis"]
    assert any(w["nazwa"] == "profil instalacji" and w["stan"] == "ok"
               for w in cli.zbierz_diagnoze(u, tc._ot(tmp_path))["wyniki"])
    assert "  profil:     lekka, dodatki: dokumenty" in cli.opis_statusu(cli.zbierz_status(u, tc._ot(tmp_path)))
    wek = wiedza_cli.sprawdz_wektory(u, tc._ot(tmp_path))
    assert wek["stan"] == "ok" and "jarvo dodatki narzedzia" in wek["opis"]
    _ustawienia(u)
    assert dodatki.opis(dodatki.stan(u, app, "linux-x64")) == "pełna (wszystkie części instalacji)"
    assert wiedza_cli.sprawdz_wektory(u, tc._ot(tmp_path))["stan"] == "uwaga"


def test_programy_floty_w_lekkiej_instalacji_podaja_dodatek(tmp_path):
    u = _uklad(tmp_path)
    (u.program / "current.json").write_text("{}", encoding="utf-8")
    assert programy_floty.brak_dodatku("jarvo-stt", u.program) is None          # pełna: bez zmian
    _ustawienia(u, JARVO_LEKKA="1")
    _spis(u, "python313")
    assert programy_floty.brak_dodatku("jarvo-stt", u.program).endswith("jarvo dodatki narzedzia")
    assert programy_floty.brak_dodatku("jarvo-tts", u.program).endswith("jarvo dodatki lektor")
    assert programy_floty.brak_dodatku("jarvo-klucz", u.program) is None
    with pytest.raises(programy_floty.BladProgramu, match="jarvo dodatki ocr"):
        programy_floty.program_narzedzia("tesseract", u.program)
    _spis(u, "python313", "venv-narzedzia", "model-paradee")
    assert programy_floty.brak_dodatku("jarvo-stt", u.program) is None
    assert programy_floty.brak_dodatku("jarvo-tts", u.program) is None


# ---------------------------------------------------------------- źródła skilli, Hermes bez .git, narzędzia npm

def test_profil_lekki_buduje_cala_flote_ze_wszystkimi_skillami(tmp_path):
    """29.11 właściciel: Jarvo dla każdego to cała flota (Web, Researcher, Wideograf…) bez jego dodatków, więc lekka
    instalacja buduje wszystkie skille; dodatki dokładają tylko programy, venvy i modele."""
    u = _uklad(tmp_path)
    assert instalator.profil_instalacji(u, REPO, {"JARVO_LEKKA": "1"}, "linux-arm64").bez_zrodel == ()
    assert instalator.profil_instalacji(u, REPO, {}, "linux-arm64").bez_zrodel == ()


def _git(*argv: str, cwd: Path) -> str:
    return subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@t", *argv], cwd=cwd, check=True,
                          capture_output=True, text=True).stdout.strip()


def _repo_zrodla(tmp_path: Path) -> tuple[Path, str]:
    """Repo skilli z dwoma skillami, dużym zasobem, licencją i NOTICE; serwer pozwala na filtr i fetch po SHA."""
    repo = tmp_path / "zrodlo"
    for rel, tresc in {"skills/a/SKILL.md": "a", "skills/b/SKILL.md": "b", "assets/duzy.bin": "x" * 100_000,
                       "LICENSE": "MIT", "NOTICE": "uwaga"}.items():
        (repo / rel).parent.mkdir(parents=True, exist_ok=True)
        (repo / rel).write_text(tresc, encoding="utf-8")
    _git("init", "-q", cwd=repo)
    _git("add", ".", cwd=repo)
    _git("commit", "-q", "-m", "skille", cwd=repo)
    _git("config", "uploadpack.allowFilter", "true", cwd=repo)
    _git("config", "uploadpack.allowAnySHA1InWant", "true", cwd=repo)
    return repo, _git("rev-parse", "HEAD", cwd=repo)


def test_zrodla_skilli_rzadki_klon_jednego_commitu_i_sprzatanie(tmp_path, monkeypatch):
    repo, rev = _repo_zrodla(tmp_path)
    lock = {"sources": {"src": {"type": "git", "repo": repo.as_uri(), "rev": rev, "license": "MIT",
                                "license_file": "LICENSE"}},
            "agents": {"x": [{"source": "src", "path": "skills/a", "dest": "cat/a"}]}}
    cache = tmp_path / "cache"
    k = build.SourceResolver(lock, None, cache, {}).resolve("src")
    assert k == cache / f"src@{rev[:12]}"
    assert (k / "skills/a/SKILL.md").is_file() and (k / "LICENSE").is_file() and (k / "NOTICE").is_file()
    assert not (k / "skills/b").exists() and not (k / "assets").exists()
    assert _git("rev-parse", "HEAD", cwd=k) == rev and _git("rev-list", "--count", "HEAD", cwd=k) == "1"
    # gotowy klon z tymi samymi wzorcami: kolejny build bez gita
    wywolania: list = []
    monkeypatch.setattr(build, "_git", lambda *a, **kw: wywolania.append(a) or "")
    build.SourceResolver(lock, None, cache, {}).resolve("src")
    assert wywolania == []
    monkeypatch.undo()
    # nowy skill z tego samego commitu: git dociąga jego pliki, zasoby dalej poza dyskiem
    lock["agents"]["y"] = [{"source": "src", "path": "skills/b", "dest": "cat/b"}]
    build.SourceResolver(lock, None, cache, {}).resolve("src")
    assert (k / "skills/b/SKILL.md").is_file() and not (k / "assets").exists()
    # pełny klon starszej wersji buildu (bez znacznika) zamieniony na rzadki
    (k / ".git" / build.ZNACZNIK_RZADKI).unlink()
    (k / "assets").mkdir()
    build.SourceResolver(lock, None, cache, {}).resolve("src")
    assert not (k / "assets").exists() and (k / ".git" / build.ZNACZNIK_RZADKI).is_file()
    # sprzątanie: stara wersja źródła i źródło pominięte (lekka) znikają, cache skanu zostaje
    (cache / "src@000000000000").mkdir()
    (cache / "skan").mkdir()
    assert build.SourceResolver(lock, None, cache, {}).sprzataj() == ["src@000000000000"]
    assert build.SourceResolver(lock, None, cache, {}, pomin=["src"]).sprzataj() == [k.name]
    assert sorted(p.name for p in cache.iterdir()) == ["skan"]


def test_zrodlo_skilli_pobrane_mimo_zerwanego_polaczenia_a_trwaly_blad_pokazuje_odpowiedz_gita(tmp_path, monkeypatch):
    repo, rev = _repo_zrodla(tmp_path)
    lock = {"sources": {"src": {"type": "git", "repo": repo.as_uri(), "rev": rev, "license": "MIT",
                                "license_file": "LICENSE"}},
            "agents": {"x": [{"source": "src", "path": "skills/a", "dest": "cat/a"}]}}
    monkeypatch.setattr(build, "PRZERWY_POBRANIA_S", (0, 0))
    prawdziwy, pobrania, zerwane = build._git, [], [2]

    def git(args, cwd=None):
        if args[0] == "fetch":
            pobrania.append(cwd)
            if len(pobrania) <= zerwane[0]:
                raise subprocess.CalledProcessError(128, ["git", *args], stderr="fatal: Connection was reset")
        return prawdziwy(args, cwd=cwd)

    monkeypatch.setattr(build, "_git", git)
    k = build.SourceResolver(lock, None, tmp_path / "cache", {}).resolve("src")
    assert len(pobrania) == 3 and (k / "skills/a/SKILL.md").is_file()
    assert (k / ".git" / build.ZNACZNIK_RZADKI).is_file()
    # sieć nie wraca: build staje po trzech próbach i mówi, czego nie pobrał i co odpowiedział git
    pobrania.clear()
    zerwane[0] = 99
    with pytest.raises(SystemExit, match=rf"{rev[:12]} w 3 próbach: fatal: Connection was reset"):
        build.SourceResolver(lock, None, tmp_path / "cache2", {}).resolve("src")
    assert len(pobrania) == 3


@pytest.mark.parametrize("etap", ["checkout", "read-tree"])
def test_dociaganie_plikow_skilli_po_przerwie_w_dostepie_do_repo(tmp_path, monkeypatch, etap):
    repo, rev = _repo_zrodla(tmp_path)
    lock = {"sources": {"src": {"type": "git", "repo": repo.as_uri(), "rev": rev}},
            "agents": {"x": [{"source": "src", "path": "skills/a"}]}}
    cache = tmp_path / "cache"
    if etap == "read-tree":
        build.SourceResolver(lock, None, cache, {}).resolve("src")
        lock["agents"]["x"].append({"source": "src", "path": "skills/b"})
    git = build._git
    przerwa = tmp_path / "chwilowo-niedostepne"
    proby = []

    def wykonaj(args, cwd=None):
        if args[0] == etap:
            if not proby:
                repo.rename(przerwa)
            proby.append(etap)
        return git(args, cwd=cwd)

    monkeypatch.setattr(build, "_git", wykonaj)
    # Podmiana time.sleep całego procesu sięgała też do oczekiwania na git w subprocess.
    monkeypatch.setattr(build, "time", SimpleNamespace(sleep=lambda _: przerwa.rename(repo)))
    katalog = build.SourceResolver(lock, None, cache, {}).resolve("src")
    assert len(proby) == 2 and _git("rev-parse", "HEAD", cwd=katalog) == rev
    for wpis in lock["agents"]["x"]:
        assert (katalog / wpis["path"] / "SKILL.md").read_text() == wpis["path"][-1]
    assert not (katalog / "assets").exists()


def test_checkout_blad_lokalny_pokazuje_przyczyne_bez_ponawiania(tmp_path, monkeypatch):
    repo, _ = _repo_zrodla(tmp_path)
    monkeypatch.setattr(build, "time", SimpleNamespace(sleep=lambda _: pytest.fail("nie ponawiaj lokalnego błędu")))
    with pytest.raises(SystemExit, match=r"git checkout, kod \d+.*src @ 123 w 1 próbie: .+"):
        build._git_z_sieci(["checkout", "--detach", "nieistniejacy"], repo, "src @ 123")


def test_build_bez_zrodel_pomija_skille_i_roster(tmp_path):
    lock = {"sources": {"wideo": {"type": "git", "repo": "https://example.invalid/wideo", "rev": "a" * 40,
                                  "license": "MIT"}},
            "agents": {"a": [{"source": "wideo", "path": "skills/x", "dest": "video/x"}]}}
    out = tmp_path / "skills"
    out.mkdir()
    raport: list = []
    build.vendor_skills("a", out, lock, build.SourceResolver(lock, None, tmp_path / "c", {}, pomin=["wideo"]), raport)
    assert raport == [] and not (tmp_path / "c").exists() and not list(out.iterdir())
    fleet = fl.load_fleet()
    assert "`hyperframes`" in build.render_roster_skill(fleet)
    lekki = build.render_roster_skill(fleet, ("hyperframes",))
    assert "`hyperframes`" not in lekki and "`hyperframes-cli`" not in lekki and "`krotki-film`" in lekki


def test_hermes_bez_git_commit_z_hermes_build_sha(tmp_path):
    """Checkout bez .git (hermes.ODCHUDZANIE): doctor i build biorą commit z `.hermes_build_sha`."""
    u = _uklad(tmp_path)
    pin = manifest.hermes(REPO)["commit"]
    checkout = u.program / "hermes" / pin[:12]
    srodowisko.hermes_python(checkout).parent.mkdir(parents=True)
    srodowisko.hermes_python(checkout).write_bytes(b"")
    (u.program / "current.json").write_text(json.dumps({"hermes": str(checkout)}), encoding="utf-8")
    assert cli.sprawdz_hermesa(u, REPO)["stan"] == "blad"
    (checkout / ".hermes_build_sha").write_text(pin + "\n", encoding="utf-8")
    wynik = cli.sprawdz_hermesa(u, REPO)
    assert wynik["stan"] == "ok" and pin[:7] in wynik["opis"]
    assert build._hermes_rev(checkout) == pin
    (checkout / ".hermes_build_sha").write_text("e" * 40, encoding="utf-8")
    assert "a pin ma" in cli.sprawdz_hermesa(u, REPO)["opis"]


def test_aktualizacja_sprzata_stare_narzedzia_npm_floty(tmp_path):
    """Zostaje bieżący lock (wpis node-floty w narzedzia.json) i poprzedni (najnowszy z reszty), resztki idą."""
    u = _uklad(tmp_path)
    nf = u.program / "node-floty"
    for i, nazwa in enumerate(["aaaaaaaaaaaa", "bbbbbbbbbbbb", "cccccccccccc", "dddddddddddd"]):
        (nf / nazwa / "node_modules").mkdir(parents=True)
        znacznik = nf / nazwa / ".jarvo-lock"
        znacznik.write_text(nazwa, encoding="utf-8")
        os.utime(znacznik, (1000 + i, 1000 + i))
    (nf / "eeeeeeeeeeee.new").mkdir()
    if not WINDOWS:
        (nf / "node_modules").symlink_to("bbbbbbbbbbbb/node_modules")
    biez = nf / "bbbbbbbbbbbb"
    (u.stan / "narzedzia.json").write_text(json.dumps({"node-floty": {
        "katalog": str(biez), "bin": [str(biez / "node_modules" / ".bin")],
        "env": {"NODE_PATH": str(biez / "node_modules")}}}), encoding="utf-8")
    stare = sorted(p.name for p in aktualizacja.do_sprzatniecia(u) if p.parent == nf)
    assert stare == ["aaaaaaaaaaaa", "cccccccccccc", "eeeeeeeeeeee.new"]      # zostają b (bieżący) i d (poprzedni)
