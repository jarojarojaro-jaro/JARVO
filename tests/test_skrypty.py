"""`jarvo skrypt <nazwa>` (jarvo/skrypty.py, jarvo/skrypt_start.py) i powody błędów polecenia `jarvo` (jarvo/cli.py):
polecenie podane w pomocy i komunikacie skryptu da się wkleić i uruchomić, a dane skryptu zostają bez zmian."""
from __future__ import annotations

import json
import os
import re
import shlex
import shutil
import subprocess
import sys
from pathlib import Path

import pytest

from conftest import REPO, WINDOWS

sys.path.insert(0, str(REPO))
from jarvo import bin_floty, cli, instalator, sciezki, skrypt_start, skrypty, venvy  # noqa: E402

POSIX = pytest.mark.skipif(WINDOWS, reason="skrypty sh w bin-floty")


@pytest.fixture(autouse=True)
def po_polsku(monkeypatch):
    monkeypatch.setenv("JARVO_JEZYK", "pl")


def jarvo(tmp_path: Path, *argv: str, **env: str) -> subprocess.CompletedProcess:
    """Prawdziwe polecenie z innego katalogu niż kod, na korzeniu próby."""
    e = {**os.environ, "JARVO_ROOT": str(tmp_path / "root"), **env}
    e.pop("JARVO_REPO", None) if "JARVO_REPO" not in env else None
    return subprocess.run([sys.executable, "-I", "-X", "utf8", str(REPO / "jarvo" / "start.py"), "skrypt", *argv],
                          capture_output=True, text=True, encoding="utf-8", env=e, cwd=tmp_path, timeout=60)


@pytest.fixture
def repo(tmp_path) -> Path:
    """Kopia kodu z dwoma własnymi skryptami i modułem pomocniczym."""
    r = tmp_path / "kod"
    kat = r / "profiles" / "jarvo-web" / "scripts"
    kat.mkdir(parents=True)
    (r / "jarvo").mkdir()
    (r / "jarvo" / "start.py").write_text("", encoding="utf-8")
    (kat / "pierwszy.py").write_text(
        '"""Pierwszy krok.\n\n    python3 "$HERMES_HOME/scripts/pierwszy.py" plik.txt\n"""\n'
        "import argparse, json, os, sys\nfrom pathlib import Path\nimport pomocnik\n"
        "ZNACZNIK = 'drugi.py zapisz'\n"
        "if __name__ == '__main__':\n"
        "    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)\n"
        "    ap.add_argument('plik')\n"
        "    ap.add_argument('--gdzie', action='store_true')\n"
        "    ap.add_argument('reszta', nargs='*')\n"
        "    a = ap.parse_args()\n"
        "    if a.gdzie:\n"
        "        print(json.dumps({'argv': sys.argv, 'plik': __file__, 'sciezka': sys.path[0]})); sys.exit(0)\n"
        "    tresc = Path(a.plik).read_text(encoding='utf-8')\n"
        "    print(tresc, end='')\n"
        "    print(ZNACZNIK)\n"
        "    sys.exit(pomocnik.rada(a.plik))\n", encoding="utf-8")
    (kat / "pomocnik.py").write_text(
        "import sys\ndef rada(plik):\n    print(f'najpierw `drugi.py zrob {plik}`', file=sys.stderr)\n    return 5\n"
        "if __name__ == 'pomocnik_wprost':\n    pass\n", encoding="utf-8")
    (kat / "drugi.py").write_text(
        "import argparse\n"
        "def main():\n"
        "    ap = argparse.ArgumentParser(prog='drugi.py')\n"
        "    s = ap.add_subparsers(dest='co', required=True).add_parser('zrob')\n"
        "    s.add_argument('plik')\n"
        "    print('zrobione', ap.parse_args().plik)\n"
        "if __name__ == '__main__':\n    main()\n", encoding="utf-8")
    return r


# ---------------------------------------------------------------- nazwy

def test_kazdy_program_floty_ma_jedna_nazwe():
    spis = skrypty.spis(REPO)
    assert {"film", "wiedza", "konwertuj", "ocr", "check-models", "brief_daily", "node_floty", "nagraj"} <= set(spis)
    assert not {"wideo_lib", "mobile_lib", "lowca_lib", "fleetlib", "mapa", "_sciezki"} & set(spis)
    nazwy = [*spis, *skrypty.WBUDOWANE]
    assert len({skrypty._klucz(n) for n in nazwy}) == len(nazwy)
    # dwa pliki o tej samej nazwie: drugi byłby nieosiągalny
    programy = [p.stem for w in skrypty.MIEJSCA for p in REPO.glob(w)
                if not p.name.startswith("_") and skrypty._PROGRAM.search(p.read_text(encoding="utf-8"))]
    assert sorted(programy) == sorted(spis)


def test_nieznana_nazwa_podpowiada_i_konczy_sie_kodem_2(tmp_path):
    r = jarvo(tmp_path, "konwertu")
    assert r.returncode == 2 and r.stdout == "" and "konwertuj" in r.stderr and "jarvo skrypt --help" in r.stderr
    r = jarvo(tmp_path, "konwertu", JARVO_JEZYK="en")
    assert r.returncode == 2 and r.stderr.startswith("There is no script")
    r = jarvo(tmp_path, "--help")
    assert r.returncode == 0 and {"  piaskownica", "  przyrost", "  wrzuc_do_kernel", "  film"} <= set(r.stdout.splitlines())
    assert jarvo(tmp_path).returncode == 2


# ---------------------------------------------------------------- pomoc i komunikaty

@pytest.mark.parametrize("nazwa", ["film", "prosty", "odcisk", "napisy"])
def test_pomoc_prawdziwych_skryptow(tmp_path, nazwa):
    r = jarvo(tmp_path, nazwa, "--help")
    assert r.returncode == 0, r.stderr
    assert f"usage: jarvo skrypt {nazwa}" in r.stdout and f"{nazwa}.py " not in r.stdout


def test_polecenia_z_pomocy_wszystkich_skryptow_maja_nowa_postac():
    """Opis modułu (pomoc) i napisy każdego skryptu: żadnego polecenia `python3 …/<skrypt>.py`, kod poza napisami
    bez zmian."""
    spis = skrypty.spis(REPO)
    p = skrypt_start.Poprawki(spis)
    stare = re.compile(r"python3?(?: -\w+)* +[\"']?(?:[\w$@{}./~-]+/)?(?:" + "|".join(map(re.escape, spis)) + r")\.py\b")
    for nazwa, s in spis.items():
        kod = p.kod(s.plik.read_bytes(), str(s.plik))
        assert not stare.search(kod.co_consts[0] if isinstance(kod.co_consts[0], str) else ""), nazwa
    kod = p.kod((spis["prosty"].plik).read_bytes(), "x")
    assert "jarvo skrypt prosty plik.md" in kod.co_consts[0]
    # znacznik autora w notatkach i nagłówek pliku generowanego zostają: programy i git porównują je co do znaku
    assert p.tekst("wiedza.py zasiej") == "wiedza.py zasiej"
    assert p.tekst("Plik generowany: `python3 scripts/dzwieki.py zbuduj`.") == "Plik generowany: `python3 scripts/dzwieki.py zbuduj`."


def test_polecenie_z_komunikatu_da_sie_od_razu_uruchomic(tmp_path, repo):
    plik = tmp_path / "dane.txt"
    plik.write_text("cytat: python3 scripts/drugi.py zrob x\n", encoding="utf-8")
    r = jarvo(tmp_path, "pierwszy", str(plik), JARVO_REPO=str(repo))
    assert r.returncode == 5
    # dane i znacznik porównywany przez programy bez zmian, komunikat modułu obok skryptu poprawiony
    assert r.stdout == "cytat: python3 scripts/drugi.py zrob x\ndrugi.py zapisz\n"
    polecenie = re.search(r"`(.+?)`", r.stderr)[1]
    assert polecenie == f"jarvo skrypt drugi zrob {plik}"
    r = jarvo(tmp_path, *shlex.split(polecenie)[2:], JARVO_REPO=str(repo))
    assert (r.returncode, r.stdout) == (0, f"zrobione {plik}\n")
    r = jarvo(tmp_path, "drugi", "zrob", "--help", JARVO_REPO=str(repo))
    assert r.stdout.startswith("usage: jarvo skrypt drugi zrob")
    assert "jarvo skrypt pierwszy plik.txt" in jarvo(tmp_path, "pierwszy", "-h", JARVO_REPO=str(repo)).stdout


def test_uruchomiony_wprost_mowi_po_staremu(tmp_path, repo):
    """Poprawione napisy modułu nie trafiają do `__pycache__`, z którego czyta skrypt uruchomiony wprost."""
    plik = tmp_path / "dane.txt"
    plik.write_text("", encoding="utf-8")
    env = {k: v for k, v in os.environ.items() if k != "PYTHONDONTWRITEBYTECODE"}
    skrypt = repo / "profiles" / "jarvo-web" / "scripts" / "pierwszy.py"
    for _ in range(2):
        r = jarvo(tmp_path, "pierwszy", str(plik), JARVO_REPO=str(repo), PYTHONDONTWRITEBYTECODE="")
        assert "jarvo skrypt drugi" in r.stderr
        r = subprocess.run([sys.executable, str(skrypt), str(plik)], capture_output=True, text=True, encoding="utf-8",
                           env=env, timeout=60)
        assert "`drugi.py zrob" in r.stderr and r.returncode == 5


def test_argumenty_skryptu_nietkniete(tmp_path, repo):
    r = jarvo(tmp_path, "pierwszy.py", "--gdzie", "--", "--korzen", "--tryb", JARVO_REPO=str(repo))
    assert r.returncode == 0, r.stderr
    w = json.loads(r.stdout)
    skrypt = repo / "profiles" / "jarvo-web" / "scripts" / "pierwszy.py"
    assert w["argv"][1:] == ["--gdzie", "--", "--korzen", "--tryb"]
    assert Path(w["plik"]) == skrypt and os.path.samefile(w["sciezka"], skrypt.parent)


@pytest.mark.posix_only
def test_skrypt_ktory_przechodzi_do_innego_pythona(tmp_path, repo):
    """ocr.py i html_wideo.py ruszają od nowa w swoim venvie (os.execv): pomoc zostaje ta sama."""
    kat = repo / "scripts"
    kat.mkdir()
    (kat / "skok.py").write_text(
        "import argparse, os, sys\n"
        "if __name__ == '__main__':\n"
        "    if not os.environ.get('JUZ'):\n"
        "        os.environ['JUZ'] = '1'\n"
        "        os.execv(sys.executable, [sys.executable, '-I', __file__, *sys.argv[1:]])\n"
        "    argparse.ArgumentParser(description='potem skok.py dalej').parse_args()\n", encoding="utf-8")
    r = jarvo(tmp_path, "skok", "--help", JARVO_REPO=str(repo))
    assert "usage: jarvo skrypt skok" in r.stdout and "potem jarvo skrypt skok dalej" in r.stdout, r.stdout + r.stderr


# ---------------------------------------------------------------- instalacja

@pytest.fixture
def instalacja(tmp_path, monkeypatch):
    """Instalacja z kodem tego repo, Pythonem venvu narzędzi i kopiami skryptów w dwóch profilach."""
    u = sciezki.uklad({"JARVO_ROOT": str(tmp_path / "root")})
    for k in u.katalogi():
        k.mkdir(parents=True, exist_ok=True)
    py = venvy.python_venvu(u.program / "venvs" / "narzedzia-abc")
    py.parent.mkdir(parents=True)
    py.write_bytes(b"")
    (u.stan / "narzedzia.json").write_text(json.dumps({"venv-narzedzia": {"python": str(py)}}), encoding="utf-8")
    (u.program / "current.json").write_text(json.dumps({"app": str(REPO)}), encoding="utf-8")
    profile = u.dane / "profiles"
    for rel in ("jarvo/scripts/briefy.py", "jarvo/skills/pliki/odczyt-ekranu/scripts/ocr.py",
                "jarvo-web/skills/pliki/odczyt-ekranu/scripts/ocr.py", "jarvo-web/scripts/audit.py"):
        (profile / rel).parent.mkdir(parents=True, exist_ok=True)
        (profile / rel).write_text("", encoding="utf-8")
    wywolania = []

    def uruchom(*argv, **env):
        ot = instalator.Otoczenie(env={"PATH": "/usr/bin", "JARVO_ROOT": str(u.root), **env},
                                  na_pierwszym_planie=lambda a, e: wywolania.append((a, e)) or 7)
        assert cli.main(["skrypt", *argv], otoczenie=ot) == 7
        argv_, env_ = wywolania.pop()
        assert argv_[0] == str(py) and argv_[3] == str(skrypty.START)
        return argv_[4:], env_
    return u, uruchom


def test_wlasciciel_dostaje_profil_skryptu_i_swoje_klucze(instalacja):
    u, uruchom = instalacja
    argv, env = uruchom("briefy", "lista", "--", "-x", HERMES_HOME="/prywatny/hermes", EXPO_TOKEN="moj",
                        PYTHONPATH="/obce")
    dom = u.dane / "profiles" / "jarvo"
    assert argv == ["briefy", str(dom / "scripts" / "briefy.py"), "lista", "--", "-x"]
    assert env["HERMES_HOME"] == str(dom) and env["JARVO_DATA_DIR"] == str(u.jarvo_dane)
    assert env["EXPO_TOKEN"] == "moj" and "PYTHONPATH" not in env
    assert env["PATH"].split(os.pathsep)[0] == str(u.bin_floty)
    # skrypt spoza profili pracuje w korzeniu danych, a niezainstalowanego agenta działa z kodu
    argv, env = uruchom("wiedza", "status")
    assert argv[1] == str(REPO / "wiedza" / "wiedza.py") and env["HERMES_HOME"] == str(u.dane)
    argv, env = uruchom("ceidg")
    assert argv[1] == str(REPO / "profiles/jarvo-lowca/scripts/ceidg.py") and env["HERMES_HOME"] == str(u.dane)


def test_agent_zachowuje_swoj_profil_i_zmienne(instalacja):
    u, uruchom = instalacja
    web = u.dane / "profiles" / "jarvo-web"
    argv, env = uruchom("ocr", "a.png", HERMES_HOME=str(web), HERMES_KANBAN_TASK="t_1",
                        HERMES_WRITE_SAFE_ROOT="/praca")
    assert argv[1] == str(web / "skills/pliki/odczyt-ekranu/scripts/ocr.py")
    assert (env["HERMES_HOME"], env["HERMES_KANBAN_TASK"], env["HERMES_WRITE_SAFE_ROOT"]) == (str(web), "t_1", "/praca")
    argv, env = uruchom("briefy", "lista", HERMES_HOME=str(web))         # cudzy skrypt, własny profil
    assert argv[1].endswith("briefy.py") and env["HERMES_HOME"] == str(web)


def test_praca_nad_kopia_repo_nie_bierze_zainstalowanych_kopii(instalacja, tmp_path):
    _u, uruchom = instalacja
    kopia = tmp_path / "kopia"
    for rel in ("jarvo/start.py", "profiles/jarvo/scripts/briefy.py"):
        (kopia / rel).parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(REPO / rel, kopia / rel)
    argv, _env = uruchom("briefy", JARVO_REPO=str(kopia))
    assert argv[1] == str(kopia / "profiles/jarvo/scripts/briefy.py")


@POSIX
def test_polecenie_jarvo_w_path_procesow_floty(tmp_path):
    """launchd i systemd nie dają agentom `~/.local/bin`: `jarvo` ma być w bin-floty i działać na tej instalacji."""
    u = sciezki.uklad({"JARVO_ROOT": str(tmp_path / "root")})
    for k in u.katalogi():
        k.mkdir(parents=True, exist_ok=True)
    (u.program / "current.json").write_text(json.dumps({"app": str(REPO)}), encoding="utf-8")
    assert "jarvo" in bin_floty.przygotuj(u, venv_python=Path(sys.executable), log=lambda _t: None)
    assert bin_floty.przygotuj(u, venv_python=Path(sys.executable), log=lambda _t: None) == []
    env = {"PATH": f"{u.bin_floty}:/usr/bin:/bin", "HOME": str(tmp_path), "JARVO_JEZYK": "pl", "PYTHONPATH": "/obce"}
    r = subprocess.run("jarvo skrypt odcisk --help && jarvo version && jarvo skrypt przyrost", shell=True, env=env,
                       cwd=tmp_path, capture_output=True, text=True, encoding="utf-8", timeout=60)
    assert "usage: jarvo skrypt odcisk" in r.stdout and str(REPO) in r.stdout, r.stderr
    assert r.returncode == 2 and "jarvo skrypt przyrost zapisz" in r.stderr
    (u.program / "current.json").unlink()
    r = subprocess.run(["jarvo", "version"], env=env, capture_output=True, text=True, encoding="utf-8", timeout=60)
    assert r.returncode == 1 and "current.json" in r.stderr


# ---------------------------------------------------------------- powód błędu polecenia

@pytest.mark.parametrize("slad", ["", "1"])
def test_powod_bledu_zawsze_widac(tmp_path, monkeypatch, capsys, slad):
    ot = instalator.Otoczenie(env={"JARVO_ROOT": str(tmp_path / "root"), "JARVO_DEBUG": slad})

    def polecenie(blad):
        def zle(*_a):
            raise blad
        monkeypatch.setattr(cli, "polecenie_skrypt", zle)
        assert cli.main(["skrypt"], otoczenie=ot) == 1
        err = capsys.readouterr().err
        assert ("Traceback" in err) == bool(slad) and ("JARVO_DEBUG=1" in err) != bool(slad)
        return err.strip().splitlines()[-1]
    assert polecenie(ValueError("zły port")).startswith("BŁĄD: ValueError: zły port")
    # sam rodzaj błędu i sam kod programu nic nie mówią
    pusty = RuntimeError()
    pusty.__cause__ = OSError(28, "No space left on device")
    assert "RuntimeError: OSError: [Errno 28] No space left on device" in polecenie(pusty)
    assert "git: brak uprawnień" in polecenie(subprocess.CalledProcessError(3, ["git"], stderr="x\ngit: brak uprawnień\n"))


def test_nieznany_profil_rozmowy_wymienia_zainstalowane(tmp_path, monkeypatch, capsys):
    u = sciezki.uklad({"JARVO_ROOT": str(tmp_path / "root")})
    for nazwa in ("jarvo-web", "jarvo", ".usuniete"):
        (u.dane / "profiles" / nazwa).mkdir(parents=True)
    (u.dane / "profiles" / "notatka.txt").write_text("", encoding="utf-8")
    u.program.mkdir()
    (u.program / "current.json").write_text(json.dumps({"app": str(REPO), "hermes": str(tmp_path / "h")}), encoding="utf-8")
    ot = instalator.Otoczenie(env={"JARVO_ROOT": str(u.root)}, na_pierwszym_planie=lambda *_a: pytest.fail("rozmowa ruszyła"))
    assert cli.main(["chat", "--profil", "web"], otoczenie=ot) == 1
    assert capsys.readouterr().err == "Nie ma profilu web. Zainstalowane: default, jarvo, jarvo-web.\n"
    monkeypatch.setenv("JARVO_JEZYK", "en")
    assert cli.main(["chat", "--profil", "web"], otoczenie=ot) == 1
    assert capsys.readouterr().err == "There is no profile web. Installed: default, jarvo, jarvo-web.\n"
