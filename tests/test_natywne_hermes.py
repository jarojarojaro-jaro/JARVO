"""Hermes natywnie (jarvo/hermes.py; docs/NATYWNIE.md H01–H03, H13, H16, H23, H24, I13): checkout przypiętego
commitu, pieczęć instalacji i środowisko z menedżera Hermesa (pm), front dashboardu z pnpm i bezpieczna konfiguracja
przez CLI Hermesa. git i pnpm to atrapy (tests/atrapy.py), pm i skrypt pieczęci to atrapy w checkoucie, który
zakłada atrapa gita; CLI Hermesa to atrapa pakietu hermes_cli w prawdziwym venvie, więc argv_hermesa() działa bez
podmian (na Windows z launcherem venvu). Bez sieci."""
from __future__ import annotations

import json
import os
import re
import stat
import subprocess
import sys
import time
from pathlib import Path

import pytest

import atrapy
from conftest import REPO, uruchom_bash

sys.path.insert(0, str(REPO))
from jarvo import hermes, sciezki, srodowisko  # noqa: E402

WINDOWS = os.name == "nt"
COMMIT = "a6a705983d77be85fa50121eb5f7768f4f6c321d"
PIN = {"repo": "https://example.invalid/hermes-agent", "tag": "v1.0.8", "commit": COMMIT, "wersja": "1.0.8",
       "dodatki": ["all", "messaging"]}
BEZ_CWD = "NoDefaultCurrentDirectoryInExePath"

# wspólny początek atrap: każde wywołanie dopisuje argv, katalog i wybrane zmienne do dziennika JSONL
DZIENNIK = r'''
import json, os, sys
from pathlib import Path

def dziennik(program, **dodatki):
    env = {k.lower(): v for k, v in os.environ.items()
           if k.upper().startswith(("UV_", "GIT_", "GCM_", "NPM_CONFIG_", "XDG_", "NODE_ENV", "HERMES_", "PYTHON",
                                    "NO_COLOR", "NODEFAULTCURRENTDIRECTORYINEXEPATH")) or k.upper() in ("PATH", "CI")}
    with open(os.environ["ATRAPA_DZIENNIK"], "a", encoding="utf-8") as f:
        f.write(json.dumps({"program": program, "argv": sys.argv[1:], "cwd": os.getcwd(), "env": env, **dodatki})
                + "\n")
'''

GIT = DZIENNIK + r'''
dziennik("git")
argv = sys.argv[1:]
while argv[:1] == ["-c"]:
    argv = argv[2:]
polecenie, reszta = argv[0], argv[1:]
if polecenie == "clone":
    pozycyjne, i = [], 0
    while i < len(reszta):
        if reszta[i] == "-c":
            i += 2
        elif reszta[i].startswith("-"):
            i += 1
        else:
            pozycyjne.append(reszta[i])
            i += 1
    if os.environ.get("ATRAPA_GIT_KLON_BLAD"):
        print(f"fatal: repository '{pozycyjne[0]}' not found", file=sys.stderr)
        sys.exit(128)
    cel = Path(pozycyjne[1])
    (cel / ".git" / "info").mkdir(parents=True)
    (cel / ".git" / "info" / "exclude").write_text("# git ls-files --others --exclude-from=.git/info/exclude\n",
                                                   encoding="utf-8")
    (cel / ".git" / "HEAD_ATRAPY").write_text("1" * 40, encoding="utf-8")
    print("Receiving objects: 100% (10/10), done.", file=sys.stderr)
elif polecenie == "cat-file":
    print("commit")
elif polecenie == "checkout":
    Path(".git", "HEAD_ATRAPY").write_text(os.environ.get("ATRAPA_GIT_HEAD") or reszta[-1], encoding="utf-8")
    Path("pyproject.toml").write_text("[project]\nname = 'hermes-agent'\nversion = '1.0.6'\n", encoding="utf-8")
    Path("web").mkdir(exist_ok=True)
    Path("web", "package.json").write_text("{}", encoding="utf-8")
    for plik in ("website/docs/index.md", "tests/test_a.py", "tests-js/package.json"):
        Path(plik).parent.mkdir(parents=True, exist_ok=True)
        Path(plik).write_text("x", encoding="utf-8")
    for plik, tresc in json.loads(os.environ["ATRAPA_PLIKI_HERMESA"]).items():   # atrapy pm i skryptu pieczęci
        Path(plik).parent.mkdir(parents=True, exist_ok=True)
        Path(plik).write_text(tresc, encoding="utf-8")
elif polecenie == "rev-parse":
    print(Path(".git", "HEAD_ATRAPY").read_text(encoding="utf-8"))
elif polecenie == "fetch":
    pass
else:
    sys.exit("atrapa git: nie znam polecenia " + polecenie)
'''

# atrapa skryptu pieczęci Hermesa (scripts/write_install_stamp.py): zapisuje to, co dostała
PIECZEC = DZIENNIK + r'''
dziennik("pieczec")
a = sys.argv[1:]
pole = lambda nazwa: a[a.index(nazwa) + 1]
Path(pole("--output")).write_text(json.dumps({"commit": pole("--commit"), "baseVersion": pole("--base-version"),
                                              "source": pole("--source"), "updateMechanism": pole("--update-mechanism"),
                                              "runtimeDir": pole("--runtime-dir")}), encoding="utf-8")
'''

# atrapa pm (pakiet pm w checkoucie): install zakłada prawdziwy venv w <HERMES_HOME>/installs/<klucz> i zapisuje
# facts.json jak pm, env podaje katalog atrapy pnpm
PM_CLI = DZIENNIK + r'''
import venv
from pm.environments import install_state_dir
from pm.paths import repo_root
dziennik("pm")
argv = sys.argv[1:]
stan = install_state_dir(repo_root())
if argv[:1] == ["install"]:
    if os.environ.get("ATRAPA_PM_BLAD"):
        print("  → Installing Python dependencies…")
        print("✗ venv: uv.lock hash mismatch for aiohttp — retry, or run `hermes pm doctor`", file=sys.stderr)
        sys.exit(1)
    bez = [x for x in os.environ.get("ATRAPA_PM_BEZ_WSPARCIA", "").split(",") if x and x in argv]
    if bez:                                  # dodatek bez paczek na ten system: pm odmawia całego polecenia
        print(f"✗ venv: extras {bez!r} are not supported by this Python/platform — choose a supported provider; "
              "no dependency environment was changed", file=sys.stderr)
        sys.exit(1)
    srodowisko = stan / "environments" / "g1" / "venv"
    if not (srodowisko / "pyvenv.cfg").is_file():
        venv.create(srodowisko, with_pip=False, symlinks=os.name != "nt")
    fakty = json.loads((stan / "facts.json").read_text(encoding="utf-8")) if (stan / "facts.json").is_file() else {}
    dodatki = set(fakty.get("packages", {}).get("venv", {}).get("extras", ["all"]))
    dodatki |= {argv[i + 1] for i, x in enumerate(argv) if x == "--extra"}
    (stan / "facts.json").write_text(json.dumps({"packages": {"venv": {"environment": str(srodowisko),
                                                                       "extras": sorted(dodatki)}}}), encoding="utf-8")
    for procent in (12.0, 37.0, 81.0):
        print(f"  pnpm: {procent}%  9.2 MiB / 24.9 MiB")
    print("✓ venv")
elif argv == ["env"]:
    print(json.dumps({"PATH": os.environ["ATRAPA_PNPM_KATALOG"]}))
else:
    sys.exit("atrapa pm: nie znam " + " ".join(argv))
'''
PLIKI_HERMESA = {
    "scripts/write_install_stamp.py": PIECZEC,
    "pm/__init__.py": "",
    "pm/cli.py": PM_CLI,
    "pm/paths.py": "from pathlib import Path\n\ndef repo_root():\n    return Path(__file__).resolve().parent.parent\n",
    "pm/environments.py": ("import os\nfrom pathlib import Path\n\ndef install_state_dir(root):\n"
                           "    return Path(os.environ['HERMES_HOME']) / 'installs' / 'klucz'\n"),
}

PNPM = DZIENNIK + r'''
dziennik("pnpm")
argv = sys.argv[1:]
if os.environ.get("ATRAPA_PNPM_BLAD"):
    print("ERR_PNPM_UNSUPPORTED_ENGINE  Unsupported environment (bad pnpm and/or Node.js version)", file=sys.stderr)
    sys.exit(1)
siec = os.environ.get("ATRAPA_PNPM_SIEC")            # plik z liczbą pnpm install, które jeszcze przerwie sieć
if siec and argv[0] == "install" and int(Path(siec).read_text()) > 0:
    Path(siec).write_text(str(int(Path(siec).read_text()) - 1))
    print("ERR_PNPM_META_FETCH_FAIL  GET https://registry.npmjs.org/vite: request failed, reason: EIDLETIMEOUT",
          file=sys.stderr)
    sys.exit(1)
if argv[0] == "install":
    Path("node_modules").mkdir(exist_ok=True)
elif argv == ["--filter", "web", "build"]:
    dist = Path("hermes_cli", "web_dist")
    dist.mkdir(parents=True, exist_ok=True)
    (dist / "index.html").write_text("<!doctype html>", encoding="utf-8")
    print("../hermes_cli/web_dist/assets/index-abc.js  12.30 kB")
    print("\x1b[32mbuilt in 4.03s\x1b[39m\x1b[2K")
else:
    sys.exit("atrapa pnpm: nie znam " + " ".join(argv))
'''

# atrapa CLI Hermesa (pakiet hermes_cli w venvie): -p <profil>, lepki active_profile, config get/set i --version
# jak w f97608f
CLI = r'''
import json, os, sys
from pathlib import Path

DOMYSLNE = {"security.tirith_enabled": True, "security.allow_lazy_installs": True,
            "auth.adopt_external_logins": True, "updates.check": True, "terminal.home_mode": "auto",
            "terminal.auto_source_bashrc": True, "terminal.shell_init_files": []}
for brak in filter(None, os.environ.get("ATRAPA_BRAK_POL", "").split(",")):
    DOMYSLNE.pop(brak, None)
argv = sys.argv[1:]
profil = None
if "-p" in argv:
    i = argv.index("-p")
    profil = argv[i + 1]
    del argv[i:i + 2]
home = Path(os.environ["HERMES_HOME"])
if profil is None and (home / "active_profile").is_file():         # hermes_cli/main.py:593
    profil = (home / "active_profile").read_text(encoding="utf-8").strip()
if profil and profil != "default":
    home = home / "profiles" / profil
plik = home / "atrapa-config.json"
stan = json.loads(plik.read_text(encoding="utf-8")) if plik.exists() else {}
with open(os.environ["ATRAPA_DZIENNIK"], "a", encoding="utf-8") as f:
    f.write(json.dumps({"program": "hermes", "argv": sys.argv[1:], "home": str(home), "cwd": os.getcwd(),
                        "safe_path": bool(sys.flags.safe_path)}) + "\n")
if argv == ["--version"]:
    print("Hermes Agent v0.21.5 (2026.9.24) · upstream 266a8731")
    print("Install method: git")
    if {**DOMYSLNE, **stan}.get("updates.check", True):
        print("Update available: 3 commits behind — run 'hermes update'")
elif argv[:2] == ["config", "get"]:
    if argv[2] not in DOMYSLNE:
        print(f"Config key not set: {argv[2]}", file=sys.stderr)
        sys.exit(1)
    print(json.dumps({**DOMYSLNE, **stan}[argv[2]]))
elif argv[:2] == ["config", "set"]:
    klucz, wartosc = argv[2], argv[3]
    domyslna = DOMYSLNE.get(klucz)
    if isinstance(domyslna, bool):
        stan[klucz] = {"false": False, "true": True}.get(wartosc.lower(), wartosc)
    elif isinstance(domyslna, list) and wartosc.lstrip().startswith("["):
        stan[klucz] = json.loads(wartosc)                     # Hermes: yaml.safe_load listy (config.py:3266)
    else:
        stan[klucz] = wartosc
    home.mkdir(parents=True, exist_ok=True)
    plik.write_text(json.dumps(stan), encoding="utf-8")
    print(f"✓ Set {klucz} = {wartosc} in {home / 'config.yaml'}")
else:
    sys.exit("atrapa hermes: nie znam " + " ".join(argv))
'''

# śpioch: proces z wnukiem, który co chwilę zapisuje puls; po zatrzymaniu drzewa puls staje
SPIOCH = r'''
import os, subprocess, sys, time
from pathlib import Path
puls = Path(os.environ["ATRAPA_PULS"])
if sys.argv[1:] == ["wnuk"]:
    while True:
        puls.write_text(str(time.monotonic()), encoding="utf-8")
        time.sleep(0.05)
subprocess.Popen([sys.executable, os.path.abspath(sys.argv[0]), "wnuk"])
print("start", flush=True)
time.sleep(120)
'''


def _ta_sama(a, b) -> bool:
    return os.path.normcase(os.path.realpath(str(a))) == os.path.normcase(os.path.realpath(str(b)))


def _uklad(tmp_path: Path) -> sciezki.Uklad:
    return sciezki.uklad({"JARVO_ROOT": str(tmp_path / "jarvo")})


def _cicho(_linia: str) -> None:
    pass


class Atrapy:
    def __init__(self, katalog: Path, dziennik: Path):
        self.katalog, self.dziennik = katalog, dziennik
        self.git = atrapy.program(katalog, "git", GIT)
        self.pnpm = atrapy.program(katalog, "pnpm", PNPM)

    def wpisy(self, program: str | None = None) -> list[dict]:
        if not self.dziennik.exists():
            return []
        wszystkie = [json.loads(x) for x in self.dziennik.read_text(encoding="utf-8").splitlines() if x.strip()]
        return [w for w in wszystkie if program in (None, w["program"])]

    def wyczysc(self) -> None:
        self.dziennik.unlink(missing_ok=True)

    def instaluj(self, u: sciezki.Uklad, pin: dict = PIN, log=_cicho) -> Path:
        return hermes.zainstaluj(u, pin, git=self.git, python=sys.executable, log=log)


@pytest.fixture
def atrapa(tmp_path, monkeypatch):
    dziennik = tmp_path / "dziennik.jsonl"
    monkeypatch.setenv("ATRAPA_DZIENNIK", str(dziennik))
    for zmienna in ("ATRAPA_GIT_HEAD", "ATRAPA_GIT_KLON_BLAD", "ATRAPA_PM_BLAD", "ATRAPA_PNPM_BLAD", "ATRAPA_PNPM_SIEC",
                    "ATRAPA_PM_BEZ_WSPARCIA", "NODE_ENV"):
        monkeypatch.delenv(zmienna, raising=False)
    monkeypatch.setenv("ATRAPA_PLIKI_HERMESA", json.dumps(PLIKI_HERMESA))
    monkeypatch.setenv("ATRAPA_PNPM_KATALOG", str(tmp_path / "bin"))
    return Atrapy(tmp_path / "bin", dziennik)


def test_argv_hermesa_to_python_venvu_checkoutu_bez_biezacego_katalogu(tmp_path):
    assert hermes.argv_hermesa(tmp_path / "h", "config", "get", "x") == [
        str(srodowisko.hermes_python(tmp_path / "h")), "-P", "-m", "hermes_cli.main", "config", "get", "x"]
    assert hermes.katalog_checkoutu(_uklad(tmp_path), COMMIT) == _uklad(tmp_path).program / "hermes" / COMMIT[:12]


def test_zainstaluj_checkout_srodowisko_z_pm_a_drugi_przebieg_nic_nie_robi(atrapa, tmp_path, monkeypatch):
    # odziedziczone po właścicielu: indeks uv, katalog i stan Hermesa, PYTHONPATH i rejestr npm nie mogą dojść do pm,
    # GIT_DIR nie może przekierować gita, względne wpisy PATH (bieżący katalog) nie przechodzą; UV_NATIVE_TLS dotyczy
    # sieci
    monkeypatch.setenv("UV_INDEX_URL", "https://zly.invalid/simple")
    monkeypatch.setenv("HERMES_HOME", str(tmp_path / "dane-wlasciciela"))
    monkeypatch.setenv("HERMES_INSTALL_STATE_DIR", str(tmp_path / "obcy-stan"))
    monkeypatch.setenv("HERMES_RUNTIME_DIR", str(tmp_path / "obcy-sklep"))
    monkeypatch.setenv("PYTHONPATH", str(tmp_path / "obce-moduly"))
    monkeypatch.setenv("NPM_CONFIG_REGISTRY", "https://zly.invalid/npm")
    monkeypatch.setenv("UV_NATIVE_TLS", "1")
    monkeypatch.setenv("GIT_DIR", str(tmp_path / "obce-repo"))
    monkeypatch.setenv("PATH", os.pathsep.join([".", "", "bin", os.environ.get("PATH", "")]))
    monkeypatch.delenv(BEZ_CWD, raising=False)
    u = _uklad(tmp_path)
    logi: list[str] = []
    checkout = atrapa.instaluj(u, log=logi.append)
    assert checkout == u.program / "hermes" / COMMIT[:12] and checkout.is_dir()
    assert not checkout.with_name(checkout.name + ".new").exists()

    git = atrapa.wpisy("git")
    klon = next(w for w in git if "clone" in w["argv"])
    assert {"--filter=blob:none", "--no-checkout", PIN["repo"]} <= set(klon["argv"])
    assert Path(klon["argv"][-1]).name == COMMIT[:12] + ".new"          # klon obok, nazwa dopiero po kontroli HEAD
    co = next(w for w in git if "checkout" in w["argv"])
    i = co["argv"].index("checkout")
    assert co["argv"][i + 1:] == [COMMIT]
    assert {"core.longpaths=true", "core.autocrlf=false", "http.lowSpeedLimit=1000",
            "http.lowSpeedTime=120"} <= set(co["argv"][:i])                # zastygłe dociąganie blobów też zerwie
    assert any(w["argv"][-2:] == ["rev-parse", "HEAD"] for w in git)
    assert all(w["env"].get("git_terminal_prompt") == "0" and "git_dir" not in w["env"] for w in git)

    # pieczęć przed pm: wersja i commit checkoutu bez .git, aktualizacje poza Hermesem, sklep narzędzi w programie Jarva
    [pieczec] = atrapa.wpisy("pieczec")
    assert json.loads((checkout / "install-stamp.json").read_text(encoding="utf-8")) == {
        "commit": COMMIT, "baseVersion": "1.0.8", "source": "jarvo", "updateMechanism": "external",
        "runtimeDir": str(u.program / "hermes-store")}
    podstawa, dodatki = atrapa.wpisy("pm")
    assert podstawa["argv"] == ["install", "--without", "chromium", "--without", "cua-driver"]
    assert dodatki["argv"] == ["install", "--extra", "messaging"]            # [all] pm instaluje zawsze
    assert atrapa.wpisy().index(pieczec) < atrapa.wpisy().index(podstawa)
    for w in (pieczec, podstawa, dodatki):
        assert _ta_sama(w["cwd"], checkout)
        env = w["env"]
        assert _ta_sama(env["hermes_home"], u.program / "hermes")            # dom pm: rodzic checkoutu
        assert not {"hermes_install_state_dir", "hermes_runtime_dir", "pythonpath", "uv_index_url",
                    "npm_config_registry"} & set(env) and env.get("uv_native_tls") == "1"
    for w in atrapa.wpisy():
        sciezka = w["env"]["path"].split(os.pathsep)
        assert all(Path(k).is_absolute() for k in sciezka if k)  and "" not in sciezka
        if WINDOWS:
            assert w["env"]["nodefaultcurrentdirectoryinexepath"] == "1"   # cmd.exe i which dzieci: bez cwd

    znacznik = json.loads((checkout / hermes.ZNACZNIK).read_text(encoding="utf-8"))
    assert znacznik["commit"] == COMMIT and znacznik["dodatki"] == ["all", "messaging"]
    # środowisko poza checkoutem, w stanie pm; jego Python ma checkout pierwszy w sys.path (plik .pth)
    venv = u.program / "hermes" / "installs" / "klucz" / "environments" / "g1" / "venv"
    python = srodowisko.hermes_python(checkout)
    assert _ta_sama(znacznik["srodowisko"], venv) and _ta_sama(python.parent.parent, venv) and python.is_file()
    (checkout / "znak_checkoutu.py").write_text("X = 1\n", encoding="utf-8")
    r = subprocess.run([str(python), "-I", "-c", "import sys, znak_checkoutu; print(sys.path[0])"], cwd=tmp_path,
                       capture_output=True, text=True, timeout=60)
    assert r.returncode == 0 and _ta_sama(r.stdout.strip(), checkout), r.stderr
    # checkout bez .git, strony i testów Pythona (ODCHUDZANIE); commit w .hermes_build_sha, workspace'y npm zostają
    assert not {".git", "website", "tests"} & {p.name for p in checkout.iterdir()}
    assert (checkout / "tests-js" / "package.json").is_file() and (checkout / "web" / "package.json").is_file()
    assert (checkout / ".hermes_build_sha").read_text(encoding="utf-8") == COMMIT + "\n"
    assert srodowisko.commit_hermesa(checkout) == COMMIT
    assert "gotowy" in logi[-1] and len([x for x in logi if "MiB" in x]) == 2   # pasek postępu: linia na wywołanie pm
    assert BEZ_CWD not in os.environ                                           # przywrócone po szukaniu programów

    # drugi przebieg: żadnego wywołania (gita może już nawet nie być)
    atrapa.wyczysc()
    assert hermes.zainstaluj(u, PIN, git=tmp_path / "nie-ma-gita", python=sys.executable,
                             log=logi.append) == checkout
    assert atrapa.wpisy() == [] and "już zainstalowany" in logi[-1]

    # rutyny Hermesa biorą Pythona z <checkout>/venv: dowiązanie do środowiska ze znacznika, także w instalacji,
    # która go nie miała (gotowa instalacja dostaje je przy następnym przebiegu)
    if os.name != "nt":
        venv = Path(json.loads((checkout / hermes.ZNACZNIK).read_text(encoding="utf-8"))["srodowisko"])
        assert (checkout / "venv").is_symlink() and (checkout / "venv").resolve() == venv.resolve()
        (checkout / "venv").unlink()
        hermes.zainstaluj(u, PIN, git=tmp_path / "nie-ma-gita", python=sys.executable, log=logi.append)
        assert (checkout / "venv").resolve() == venv.resolve()

    # inne dodatki w pinie: tylko pieczęć i kroki pm, bez nowego klonu
    atrapa.instaluj(u, dict(PIN, dodatki=["all", "messaging", "otlp"]))
    if os.name != "nt":                                       # nowe środowisko: dowiązanie idzie za znacznikiem
        nowe = Path(json.loads((checkout / hermes.ZNACZNIK).read_text(encoding="utf-8"))["srodowisko"])
        assert (checkout / "venv").resolve() == nowe.resolve()
    assert [w["argv"][:3] for w in atrapa.wpisy("pm")] == [["install", "--without", "chromium"],
                                                          ["install", "--extra", "messaging"]]
    assert atrapa.wpisy("pm")[-1]["argv"][-2:] == ["--extra", "otlp"]
    assert not [w for w in atrapa.wpisy("git") if "clone" in w["argv"] or "checkout" in w["argv"]]


def test_inny_python_uruchamiajacy_pm_nie_buduje_od_nowa(atrapa, tmp_path):
    """Nowa wersja Jarva zmienia Pythona z manifestu: środowisko Hermesa stoi na Pythonie ze sklepu pm, więc zostaje."""
    u = _uklad(tmp_path)
    checkout = atrapa.instaluj(u)
    atrapa.wyczysc()
    inny = tmp_path / "py-3.13.18" / ("python.exe" if WINDOWS else "python3")
    inny.parent.mkdir()
    inny.write_bytes(b"")
    assert hermes.zainstaluj(u, PIN, git=atrapa.git, python=inny, log=_cicho) == checkout
    assert atrapa.wpisy() == []


def test_wersja_w_pinie_ma_postac_wydania(atrapa, tmp_path):
    with pytest.raises(hermes.BladHermesa, match="X.Y.Z"):
        atrapa.instaluj(_uklad(tmp_path), dict(PIN, wersja="v2026.9.24"))
    assert atrapa.wpisy("pm") == [] and atrapa.wpisy("pieczec") == []


def test_inny_head_niz_pin_zatrzymuje_instalacje(atrapa, tmp_path, monkeypatch):
    u = _uklad(tmp_path)
    monkeypatch.setenv("ATRAPA_GIT_HEAD", "e" * 40)
    with pytest.raises(hermes.BladHermesa, match="nie instaluję kodu innego niż przypięty"):
        atrapa.instaluj(u)
    assert not (u.program / "hermes" / COMMIT[:12]).exists() and atrapa.wpisy("pm") == []
    # istniejący katalog z innym commitem albo bez gita: błąd z poradą, bez poprawiania cudzych zmian
    docelowy = u.program / "hermes" / COMMIT[:12]
    (docelowy / ".git").mkdir(parents=True)
    (docelowy / ".git" / "HEAD_ATRAPY").write_text("e" * 40, encoding="utf-8")
    with pytest.raises(hermes.BladHermesa, match="ma commit eeeeeeeeeeee"):
        atrapa.instaluj(u)
    (docelowy / ".git" / "HEAD_ATRAPY").unlink()
    (docelowy / ".git").rmdir()
    with pytest.raises(hermes.BladHermesa, match="nie jest checkoutem gita"):
        atrapa.instaluj(u)
    (docelowy / ".hermes_build_sha").write_text("e" * 40 + "\n", encoding="utf-8")   # checkout bez .git, inny pin
    with pytest.raises(hermes.BladHermesa, match="ma commit eeeeeeeeeeee"):
        atrapa.instaluj(u)
    assert atrapa.wpisy("pm") == []


def test_przerwany_klon_usuniety_takze_z_plikami_tylko_do_odczytu(atrapa, tmp_path):
    u = _uklad(tmp_path)
    paczka = u.program / "hermes" / f"{COMMIT[:12]}.new" / ".git" / "objects" / "pack" / "pack-1.pack"
    paczka.parent.mkdir(parents=True)
    paczka.write_bytes(b"PACK")
    paczka.chmod(stat.S_IREAD)                 # git zostawia paczki tylko do odczytu; Windows nie skasuje ich wprost
    checkout = atrapa.instaluj(u)
    assert (checkout / hermes.ZNACZNIK).is_file() and not paczka.exists()
    assert not checkout.with_name(checkout.name + ".new").exists()


def test_resztki_klonu_trzymane_przez_inny_program_to_blad_z_porada(atrapa, tmp_path, monkeypatch):
    u = _uklad(tmp_path)
    (u.program / "hermes" / f"{COMMIT[:12]}.new").mkdir(parents=True)

    def zajete(_p):
        raise PermissionError(32, "plik używany przez inny proces")
    monkeypatch.setattr(hermes, "_usun_drzewo", zajete)
    with pytest.raises(hermes.BladHermesa, match="resztki przerwanej instalacji"):
        atrapa.instaluj(u)
    assert atrapa.wpisy() == []


def test_blad_pm_to_wyjatek_bez_instalacji_w_zastepstwie(atrapa, tmp_path, monkeypatch):
    u = _uklad(tmp_path)
    monkeypatch.setenv("ATRAPA_PM_BLAD", "1")
    with pytest.raises(hermes.BladHermesa) as blad:
        atrapa.instaluj(u)
    tekst = str(blad.value)
    assert "`pm install` nie przeszedł" in tekst and "hash mismatch" in tekst and "w zastępstwie" in tekst
    assert [w["argv"][:1] for w in atrapa.wpisy("pm")] == [["install"]]            # jedna próba, nic w zastępstwie
    checkout = u.program / "hermes" / COMMIT[:12]
    assert checkout.is_dir() and not (checkout / hermes.ZNACZNIK).exists()
    # po naprawie: ten sam checkout (bez klonu), kroki pm jeszcze raz
    monkeypatch.delenv("ATRAPA_PM_BLAD")
    atrapa.wyczysc()
    assert atrapa.instaluj(u) == checkout
    assert not [w for w in atrapa.wpisy("git") if "clone" in w["argv"]] and len(atrapa.wpisy("pm")) == 2
    assert (checkout / hermes.ZNACZNIK).is_file()


def test_dodatek_bez_paczek_na_ten_system_jest_pomijany(atrapa, tmp_path, monkeypatch):
    """Windows ARM (GitHub 20.12): pm odmawia `--extra google-chat` („not supported by this Python/platform”)
    i niczego nie instaluje; instalacja bierze pozostałe dodatki i mówi, który pominęła."""
    u = _uklad(tmp_path)
    pin = {**PIN, "dodatki": ["all", "messaging", "google-chat", "ddgs"]}
    monkeypatch.setenv("ATRAPA_PM_BEZ_WSPARCIA", "google-chat")
    logi: list[str] = []
    checkout = atrapa.instaluj(u, pin, log=logi.append)
    dodatki = [[a for i, a in enumerate(w["argv"]) if i and w["argv"][i - 1] == "--extra"] for w in atrapa.wpisy("pm")
               if "--extra" in w["argv"]]
    assert dodatki == [["messaging", "google-chat", "ddgs"], ["messaging", "ddgs"]]
    assert any("pominięte (google-chat)" in linia for linia in logi)
    assert json.loads((checkout / hermes.ZNACZNIK).read_text(encoding="utf-8"))["dodatki"] == pin["dodatki"]
    atrapa.wyczysc()
    assert atrapa.instaluj(u, pin) == checkout and atrapa.wpisy() == []       # drugi przebieg nic nie robi


def test_blad_klonu_w_komunikacie_i_token_w_adresie_maskowany(atrapa, tmp_path, monkeypatch):
    monkeypatch.setenv("ATRAPA_GIT_KLON_BLAD", "1")
    logi: list[str] = []
    with pytest.raises(hermes.BladHermesa, match="git clone") as blad:
        atrapa.instaluj(_uklad(tmp_path), log=logi.append)
    assert "not found" in str(blad.value) and atrapa.wpisy("pm") == []
    assert hermes._bez_sekretow("fatal: https://ktos:tajny-token@example.invalid/r") == \
        "fatal: https://***@example.invalid/r"
    assert hermes._bez_sekretow("https://ghp_tajnytoken@github.com/x/y") == "https://***@github.com/x/y"


@pytest.mark.parametrize("zmiana, fragment", [
    ({"commit": "f97608f"}, "pełnym SHA"),
    ({"repo": "http://example.invalid/hermes-agent"}, "https"),
    ({"repo": "https://ktos:tajny-token@example.invalid/hermes-agent"}, "bez loginu i tokenu"),
    ({"repo": "https://tajny-token@example.invalid/hermes-agent"}, "bez loginu i tokenu"),
    ({"dodatki": ["all", "--no-locked"]}, "extras"),
    ({"dodatki": "all"}, "extras"),
])
def test_zly_pin_odrzucony_przed_uruchomieniem(atrapa, tmp_path, zmiana, fragment):
    with pytest.raises(hermes.BladHermesa, match=fragment) as blad:
        atrapa.instaluj(_uklad(tmp_path), dict(PIN, **zmiana))
    assert "tajny-token" not in str(blad.value)        # token z adresu nie trafia do komunikatu ani do .git/config
    assert atrapa.wpisy() == []


def test_programy_tylko_po_pelnej_sciezce_nigdy_z_biezacego_katalogu(atrapa, tmp_path, monkeypatch):
    # podrzucony git (na Windows git.cmd, który shutil.which bierze przez PATHEXT) w katalogu, z którego ruszył
    # instalator (np. Pobrane); runner windows-2025 nie ma NoDefaultCurrentDirectoryInExePath
    pobrane = tmp_path / "Pobrane"
    atrapy.program(pobrane, "git", "import sys; sys.exit('podrzucony git')")
    monkeypatch.chdir(pobrane)
    monkeypatch.delenv(BEZ_CWD, raising=False)
    u = _uklad(tmp_path)
    for path in (str(tmp_path / "pusto"), os.pathsep.join(["", ".", "Pobrane"])):   # względne wpisy = bieżący katalog
        monkeypatch.setenv("PATH", path)
        with pytest.raises(hermes.BladHermesa, match="Nie znalazłem programu git"):
            hermes.zainstaluj(u, PIN, git="git", python=sys.executable, log=_cicho)
    # goła nazwa: program z katalogu bezwzględnego w PATH, nie z bieżącego
    monkeypatch.setenv("PATH", os.pathsep.join([".", str(atrapa.katalog)]))
    assert _ta_sama(hermes._program("git", "git"), atrapa.git)
    assert BEZ_CWD not in os.environ                                       # przywrócone po szukaniu
    with pytest.raises(hermes.BladHermesa, match="pełna ścieżka"):
        hermes.zainstaluj(u, PIN, git=os.path.join("Pobrane", "git"), python=sys.executable, log=_cicho)
    assert atrapa.wpisy() == []


def test_web_dist_pnpm_install_build_i_drugi_przebieg(atrapa, tmp_path, monkeypatch):
    u = _uklad(tmp_path)
    checkout = atrapa.instaluj(u)
    monkeypatch.setenv("NODE_ENV", "production")          # pominęłoby tsc i vite z devDependencies
    monkeypatch.setenv("NPM_CONFIG_REGISTRY", "https://zly.invalid/npm")
    # pnpm z narzędzi pm (`pm env`), nie z PATH właściciela i nie podrzucony w bieżącym katalogu
    pobrane = tmp_path / "Pobrane"
    atrapy.program(pobrane, "pnpm", "import sys; sys.exit('podrzucony pnpm')")
    monkeypatch.chdir(pobrane)
    monkeypatch.delenv(BEZ_CWD, raising=False)
    atrapa.wyczysc()
    logi: list[str] = []
    dist = hermes.web_dist(u, checkout, jarva=False, log=logi.append)
    assert dist == checkout / "hermes_cli" / "web_dist" and (dist / "index.html").is_file()
    [pm] = atrapa.wpisy("pm")
    assert pm["argv"] == ["env"] and _ta_sama(pm["env"]["hermes_home"], u.program / "hermes")
    pnpm = atrapa.wpisy("pnpm")
    assert [w["argv"] for w in pnpm] == [
        ["install", "--frozen-lockfile", "--ignore-scripts", "--filter", "web...", "--store-dir",
         str(u.cache / "pnpm" / "sklep")],
        ["--filter", "web", "build"]]
    assert all(_ta_sama(w["cwd"], checkout) for w in pnpm)
    for w in pnpm:
        env = w["env"]
        assert "node_env" not in env and "npm_config_registry" not in env
        assert env.get("no_color") == "1" and env.get("ci") == "1"
        assert _ta_sama(env["xdg_data_home"], u.cache / "pnpm" / "dane")          # nic w katalogu domowym właściciela
        assert _ta_sama(env["path"].split(os.pathsep)[0], atrapa.katalog)        # narzędzia pm przed PATH właściciela
    if WINDOWS:
        assert all(w["env"]["nodefaultcurrentdirectoryinexepath"] == "1" for w in pnpm)
    assert not (checkout / "node_modules").exists()                              # po budowie znika
    assert not [x for x in logi if "index-abc.js" in x]          # lista plików vite nie zasypuje logu
    assert "    built in 4.03s" in logi and not [x for x in logi if "\x1b" in x]   # bez kodów kolorów ANSI
    assert json.loads((checkout / hermes.ZNACZNIK_WEB).read_text(encoding="utf-8"))["commit"] == COMMIT
    # drugi przebieg: bez pnpm i bez pm
    atrapa.wyczysc()
    assert hermes.web_dist(u, checkout, jarva=False, log=logi.append) == dist
    assert atrapa.wpisy() == []
    # brak index.html (np. przerwana budowa) = budowa od nowa
    (dist / "index.html").unlink()
    hermes.web_dist(u, checkout, jarva=False, log=_cicho)
    assert len(atrapa.wpisy("pnpm")) == 2


def test_web_dist_bledy(atrapa, tmp_path, monkeypatch):
    u = _uklad(tmp_path)
    with pytest.raises(hermes.BladHermesa, match="najpierw zainstaluj"):
        hermes.web_dist(u, tmp_path / "pusty")
    checkout = atrapa.instaluj(u)
    monkeypatch.setenv("ATRAPA_PNPM_BLAD", "1")
    with pytest.raises(hermes.BladHermesa, match="ERR_PNPM_UNSUPPORTED_ENGINE"):
        hermes.web_dist(u, checkout, log=_cicho)
    assert not (checkout / hermes.ZNACZNIK_WEB).exists()


def test_checkout_ponawia_pobranie_po_zastoju_bez_numeru_curl(atrapa, tmp_path, monkeypatch):
    monkeypatch.setattr(hermes, "PRZERWA_GIT_S", 0.0)
    wykonaj = hermes._strumien
    proby = []

    def strumien(argv, **kw):
        if "checkout" in argv:
            proby.append((kw["cwd"], argv[-1]))
            if len(proby) == 1:
                return 128, ["fatal: unable to access 'https://example.invalid/repo/': Operation too slow. "
                             "Less than 1000 bytes/sec transferred the last 120 seconds",
                             "fatal: could not fetch object from promisor remote"]
        return wykonaj(argv, **kw)

    monkeypatch.setattr(hermes, "_strumien", strumien)
    checkout = atrapa.instaluj(_uklad(tmp_path), log=_cicho)
    assert proby == [(checkout.with_name(checkout.name + ".new"), COMMIT)] * 2
    assert sum("clone" in w["argv"] for w in atrapa.wpisy("git")) == 1
    assert (checkout / hermes.ZNACZNIK).is_file()


def test_git_clone_przerwany_przez_siec_probuje_znowu(atrapa, tmp_path, monkeypatch):
    # 14.12 natywnie macOS: „RPC failed; curl 28 Operation too slow” przy klonie Hermesa zatrzymał całą instalację
    monkeypatch.setattr(hermes, "PRZERWA_GIT_S", 0.0)
    prawdziwy = hermes._strumien
    siec = ["error: RPC failed; curl 28 Operation too slow. Less than 1000 bytes/sec transferred the last 120 seconds",
            "fatal: expected 'packfile'"]
    stan = {"padnie": 2, "klony": 0}

    def strumien(argv, **kw):
        if "clone" in argv:
            stan["klony"] += 1
            if stan["padnie"]:
                stan["padnie"] -= 1
                Path(argv[-1]).mkdir(parents=True)                    # resztki przerwanego klonu
                (Path(argv[-1]) / "resztka").write_text("x")
                return 128, list(siec)
            assert not Path(argv[-1]).exists()                        # resztki sprzątnięte przed kolejną próbą
        return prawdziwy(argv, **kw)

    monkeypatch.setattr(hermes, "_strumien", strumien)
    logi: list[str] = []
    checkout = atrapa.instaluj(_uklad(tmp_path), log=logi.append)
    assert checkout.is_dir() and stan["klony"] == 3
    assert len([x for x in logi if "git clone przerwany przez sieć" in x]) == 2
    # sieć pada przy każdej próbie: po PROBY_GIT próbach błąd z powodem
    stan.update(padnie=9, klony=0)
    with pytest.raises(hermes.BladHermesa, match="curl 28"):
        atrapa.instaluj(_uklad(tmp_path / "drugi"), log=_cicho)
    assert stan["klony"] == hermes.PROBY_GIT
    # błąd, który nie jest siecią: jedna próba
    siec[:] = ["fatal: repository 'https://example.invalid/brak' not found"]
    stan.update(padnie=9, klony=0)
    with pytest.raises(hermes.BladHermesa, match="not found"):
        atrapa.instaluj(_uklad(tmp_path / "trzeci"), log=_cicho)
    assert stan["klony"] == 1


def test_web_dist_pnpm_install_przerwany_przez_siec_probuje_znowu(atrapa, tmp_path, monkeypatch):
    # 2.12 natywnie macOS: EIDLETIMEOUT registry.npmjs.org przy zależnościach frontu zatrzymał całą instalację
    u = _uklad(tmp_path)
    checkout = atrapa.instaluj(u)
    monkeypatch.setattr(hermes, "PRZERWA_PNPM_S", 0.0)
    licznik = tmp_path / "siec.txt"
    monkeypatch.setenv("ATRAPA_PNPM_SIEC", str(licznik))
    licznik.write_text("2")
    atrapa.wyczysc()
    logi: list[str] = []
    assert (hermes.web_dist(u, checkout, log=logi.append) / "index.html").is_file()
    assert [w["argv"][0] for w in atrapa.wpisy("pnpm")] == ["install", "install", "install", "--filter"]
    assert len([x for x in logi if "przerwany przez sieć" in x]) == 2
    # sieć pada przy każdej próbie: po PROBY_PNPM próbach błąd z powodem, bez budowy
    (checkout / hermes.ZNACZNIK_WEB).unlink()
    licznik.write_text("9")
    atrapa.wyczysc()
    with pytest.raises(hermes.BladHermesa, match="EIDLETIMEOUT"):
        hermes.web_dist(u, checkout, log=_cicho)
    assert [w["argv"][0] for w in atrapa.wpisy("pnpm")] == ["install"] * hermes.PROBY_PNPM
    # błąd, który nie jest siecią: jedna próba
    monkeypatch.setenv("ATRAPA_PNPM_BLAD", "1")
    atrapa.wyczysc()
    with pytest.raises(hermes.BladHermesa, match="ERR_PNPM_UNSUPPORTED_ENGINE"):
        hermes.web_dist(u, checkout, log=_cicho)
    assert len(atrapa.wpisy("pnpm")) == 1


def test_przerwanie_zatrzymuje_cale_drzewo_procesow(tmp_path, monkeypatch):
    # Ctrl+C w trakcie git, uv albo npm: program i jego dzieci nie piszą dalej po zwolnieniu zamka hermes.lock
    puls = tmp_path / "puls.txt"
    monkeypatch.setenv("ATRAPA_PULS", str(puls))
    spioch = atrapy.program(tmp_path / "bin", "spioch", SPIOCH)

    def przerwij(linia: str) -> None:
        if "start" in linia:
            koniec = time.monotonic() + 30
            while not puls.exists() and time.monotonic() < koniec:
                time.sleep(0.05)
            raise KeyboardInterrupt
    with pytest.raises(KeyboardInterrupt):
        hermes._strumien([spioch], cwd=tmp_path, env=dict(os.environ), log=przerwij)
    assert puls.exists()
    time.sleep(0.5)
    przed = puls.read_text(encoding="utf-8")
    time.sleep(0.5)
    assert puls.read_text(encoding="utf-8") == przed                      # wnuk też nie żyje

    # limit czasu krótkiego wywołania: to samo
    puls.unlink()
    with pytest.raises(hermes.BladHermesa, match="brak odpowiedzi po 3 s"):
        hermes._wywolaj([spioch], env=dict(os.environ), cwd=tmp_path, opis="śpioch", czas=3)
    time.sleep(0.5)
    przed = puls.read_text(encoding="utf-8") if puls.exists() else ""
    time.sleep(0.5)
    assert (puls.read_text(encoding="utf-8") if puls.exists() else "") == przed


def test_uruchomienie_bez_okna_tylko_bez_konsoli(monkeypatch):
    if WINDOWS:
        monkeypatch.setattr(hermes, "_ma_konsole", lambda: True)       # z konsolą Ctrl+C dociera do programu
        assert hermes._uruchomienie() == {"creationflags": 0}
        monkeypatch.setattr(hermes, "_ma_konsole", lambda: False)      # pythonw, przycisk w panelu: bez mignięcia
        assert hermes._uruchomienie() == {"creationflags": subprocess.CREATE_NO_WINDOW}
    else:
        assert hermes._uruchomienie() == {"start_new_session": True}   # cała grupa do zatrzymania


@pytest.fixture(scope="module")
def checkout_cli(tmp_path_factory):
    """Checkout z prawdziwym venvem i atrapą pakietu hermes_cli dołączoną przez .pth (jak instalacja edytowalna)."""
    checkout = tmp_path_factory.mktemp("hermes-cli")
    subprocess.run([sys.executable, "-m", "venv", "--without-pip", str(checkout / ".venv")], check=True,
                   capture_output=True)
    (checkout / "hermes_cli").mkdir()
    (checkout / "hermes_cli" / "__init__.py").write_text("", encoding="utf-8")
    (checkout / "hermes_cli" / "main.py").write_text(CLI, encoding="utf-8")
    site = subprocess.run([str(srodowisko.hermes_python(checkout)), "-c",
                           "import sysconfig; print(sysconfig.get_paths()['purelib'])"], check=True,
                          capture_output=True, text=True, encoding="utf-8").stdout.strip()
    Path(site, "atrapa_hermesa.pth").write_text(f"{checkout}\n", encoding="utf-8")
    return checkout


def _wywolania(dziennik: Path) -> list[dict]:
    if not dziennik.exists():
        return []
    return [json.loads(x) for x in dziennik.read_text(encoding="utf-8").splitlines() if x.strip()]


def _wersja_tekst(checkout: Path, env: dict) -> str:
    return subprocess.run(hermes.argv_hermesa(checkout, "--version"), env=env, capture_output=True, text=True,
                          encoding="utf-8", errors="replace").stdout


def _powloka(u: sciezki.Uklad, profil: str) -> Path:
    return u.stan / "powloka" / f"{profil}.sh"


def test_konfiguracja_bezpieczna_przez_cli_hermesa(checkout_cli, tmp_path, monkeypatch):
    dziennik = tmp_path / "dziennik.jsonl"
    monkeypatch.setenv("ATRAPA_DZIENNIK", str(dziennik))
    monkeypatch.delenv("ATRAPA_BRAK_POL", raising=False)
    u = _uklad(tmp_path)
    env = srodowisko.srodowisko(u, os.environ, biez={}, narz={})
    assert "Update available" in _wersja_tekst(checkout_cli, env)       # domyślnie Hermes podpowiada `hermes update`

    prywatny = tmp_path / "prywatny-hermes"                               # HERMES_HOME właściciela w przekazanym env
    logi: list[str] = []
    hermes.konfiguracja_bezpieczna(u, checkout_cli, dict(os.environ, HERMES_HOME=str(prywatny)), log=logi.append)
    oczekiwane = {"security.tirith_enabled": False, "security.allow_lazy_installs": False,
                  "auth.adopt_external_logins": False, "updates.check": False, "terminal.home_mode": "profile",
                  "terminal.auto_source_bashrc": False}                 # bez ~/.bashrc i ~/.profile właściciela
    if WINDOWS:
        oczekiwane["terminal.shell_init_files"] = [str(_powloka(u, "default"))]
    assert json.loads((u.dane / "atrapa-config.json").read_text(encoding="utf-8")) == oczekiwane
    assert (u.dane / "home").is_dir() and not prywatny.exists()
    konfig = [w for w in _wywolania(dziennik) if "config" in w["argv"]]
    assert konfig and all(w["argv"][:2] == ["-p", "default"] for w in konfig)  # lepki active_profile nie przekieruje
    assert all(w["safe_path"] for w in konfig)                                # -P: bez katalogu roboczego w sys.path
    assert len([w for w in konfig if w["argv"][2:4] == ["config", "set"]]) == len(oczekiwane)
    assert any("updates.check = false" in x for x in logi)
    if WINDOWS:
        tresc = _powloka(u, "default").read_text(encoding="utf-8")
        dom = u.dane / "home"
        assert f"export USERPROFILE='{dom}'\n" in tresc and f"export CODEX_HOME='{dom / '.codex'}'\n" in tresc
        assert f"export APPDATA='{dom / 'AppData' / 'Roaming'}'\n" in tresc and "\r" not in tresc
        assert all((dom / k).is_dir() for k in ("AppData/Roaming", "AppData/Local", ".config", ".codex"))
    else:
        assert not (u.stan / "powloka").exists()

    tekst = _wersja_tekst(checkout_cli, env)
    assert "Update available" not in tekst and "hermes update" not in tekst
    dziennik.unlink()
    assert hermes.wersja(checkout_cli, env) == "0.21.5"
    assert [w["argv"] for w in _wywolania(dziennik)] == [["-p", "default", "--version"]]

    # drugi przebieg: same odczyty, bez zapisu (także pliku powłoki)
    dziennik.unlink()
    znacznik_czasu = _powloka(u, "default").stat().st_mtime_ns if WINDOWS else None
    hermes.konfiguracja_bezpieczna(u, checkout_cli, env, log=logi.append)
    konfig = [w for w in _wywolania(dziennik) if "config" in w["argv"]]
    assert len(konfig) == len(oczekiwane) and not [w for w in konfig if "set" in w["argv"]]
    if WINDOWS:
        assert _powloka(u, "default").stat().st_mtime_ns == znacznik_czasu


def test_wersja_tylko_w_hermes_home_jarva(checkout_cli, tmp_path, monkeypatch):
    # prywatny Hermes właściciela w env (albo env bez HERMES_HOME lub JARVO_ROOT): odmowa bez uruchamiania, bo Hermes
    # czytałby jego config i zapisał tam .update_check; z u= zawsze <dane> Jarva
    dziennik = tmp_path / "dziennik.jsonl"
    monkeypatch.setenv("ATRAPA_DZIENNIK", str(dziennik))
    monkeypatch.delenv("ATRAPA_BRAK_POL", raising=False)
    u = _uklad(tmp_path)
    env = srodowisko.srodowisko(u, os.environ, biez={}, narz={})
    prywatny = tmp_path / "prywatny-hermes"
    for zle in (dict(env, HERMES_HOME=str(prywatny)), {k: v for k, v in env.items() if k != "HERMES_HOME"},
                {k: v for k, v in env.items() if k != "JARVO_ROOT"}):
        with pytest.raises(hermes.BladHermesa, match="HERMES_HOME spoza Jarva"):
            hermes.wersja(checkout_cli, zle)
    assert _wywolania(dziennik) == [] and not prywatny.exists()
    assert hermes.wersja(checkout_cli, dict(os.environ, HERMES_HOME=str(prywatny)), u=u) == "0.21.5"
    [w] = _wywolania(dziennik)
    assert w["argv"] == ["-p", "default", "--version"] and _ta_sama(w["home"], u.dane) and w["safe_path"]


def test_konfiguracja_profili_i_klucze_ktorych_wersja_nie_zna(checkout_cli, tmp_path, monkeypatch):
    monkeypatch.setenv("ATRAPA_DZIENNIK", str(tmp_path / "dziennik.jsonl"))
    monkeypatch.setenv("ATRAPA_BRAK_POL", "terminal.home_mode,security.tirith_enabled")   # np. Hermes 0.22 bez tirith
    u = _uklad(tmp_path)
    (u.dane / "profiles" / "jarvo").mkdir(parents=True)
    env = srodowisko.srodowisko(u, os.environ, biez={}, narz={})
    logi: list[str] = []
    hermes.konfiguracja_bezpieczna(u, checkout_cli, env, log=logi.append, profile=["jarvo"])
    oczekiwane = {"security.allow_lazy_installs": False, "auth.adopt_external_logins": False, "updates.check": False,
                  "terminal.auto_source_bashrc": False}
    for profil, home in (("default", u.dane), ("jarvo", u.dane / "profiles" / "jarvo")):
        jest = json.loads((home / "atrapa-config.json").read_text(encoding="utf-8"))
        if WINDOWS:
            assert jest.pop("terminal.shell_init_files") == [str(_powloka(u, profil))]
            assert f"export USERPROFILE='{home / 'home'}'\n" in _powloka(u, profil).read_text(encoding="utf-8")
        assert jest == oczekiwane
    assert any("nie dotyczy terminal.home_mode" in x for x in logi)
    # bez home_mode HOME zostaje właściciela; na Windows katalog domowy profilu i tak jest dla zmiennych powłoki
    assert (u.dane / "home").is_dir() == WINDOWS
    with pytest.raises(hermes.BladHermesa, match="nie zna klucza updates.check"):
        hermes.konfiguracja_bezpieczna(u, checkout_cli, dict(env, ATRAPA_BRAK_POL="updates.check"), log=_cicho)
    if WINDOWS:          # f97608f nie czyta plików rc na Windows (local.py:729), ale shell_init_files jest konieczne
        hermes.konfiguracja_bezpieczna(u, checkout_cli, dict(env, ATRAPA_BRAK_POL="terminal.auto_source_bashrc"),
                                       log=logi.append)
        assert any("nie dotyczy terminal.auto_source_bashrc" in x for x in logi)
        with pytest.raises(hermes.BladHermesa, match="nie zna klucza terminal.shell_init_files"):
            hermes.konfiguracja_bezpieczna(u, checkout_cli, dict(env, ATRAPA_BRAK_POL="terminal.shell_init_files"),
                                           log=_cicho)
    else:
        with pytest.raises(hermes.BladHermesa, match="nie zna klucza terminal.auto_source_bashrc"):
            hermes.konfiguracja_bezpieczna(u, checkout_cli, dict(env, ATRAPA_BRAK_POL="terminal.auto_source_bashrc"),
                                           log=_cicho)
    with pytest.raises(hermes.BladHermesa, match="Zła nazwa profilu"):
        hermes.konfiguracja_bezpieczna(u, checkout_cli, env, log=_cicho, profile=["../obcy"])
    # profil, którego nie ma: odmowa, zanim cokolwiek powstanie (także katalog domowy i plik powłoki na Windows)
    przed = len(_wywolania(tmp_path / "dziennik.jsonl"))
    with pytest.raises(hermes.BladHermesa, match="Nie ma profilu brak"):
        hermes.konfiguracja_bezpieczna(u, checkout_cli, env, log=_cicho, profile=["brak"])
    assert not (u.dane / "profiles" / "brak").exists() and not _powloka(u, "brak").exists()
    assert len(_wywolania(tmp_path / "dziennik.jsonl")) == przed


def test_cli_hermesa_bez_katalogu_roboczego_w_sys_path(checkout_cli, tmp_path, monkeypatch):
    # json.py podrzucony w HERMES_HOME (piszą tam agenci) i w katalogu, z którego ruszył proces, nie wykonuje się;
    # lepki active_profile nie przekierowuje zapisu konfiguracji ani --version
    dziennik = tmp_path / "dziennik.jsonl"
    monkeypatch.setenv("ATRAPA_DZIENNIK", str(dziennik))
    monkeypatch.delenv("ATRAPA_BRAK_POL", raising=False)
    u = _uklad(tmp_path)
    znacznik = tmp_path / "podrzucony-wykonany.txt"
    podrzucony = f"open({str(znacznik)!r}, 'w').close()\nraise SystemExit('podrzucony json.py')\n"
    pobrane = tmp_path / "Pobrane"
    for katalog in (u.dane, pobrane):
        katalog.mkdir(parents=True, exist_ok=True)
        (katalog / "json.py").write_text(podrzucony, encoding="utf-8")
    (u.dane / "active_profile").write_text("inny\n", encoding="utf-8")
    monkeypatch.chdir(pobrane)
    env = srodowisko.srodowisko(u, os.environ, biez={}, narz={})
    hermes.konfiguracja_bezpieczna(u, checkout_cli, env, log=_cicho)
    assert json.loads((u.dane / "atrapa-config.json").read_text(encoding="utf-8"))["updates.check"] is False
    assert hermes.wersja(checkout_cli, env) == "0.21.5"
    w = subprocess.run(hermes.argv_hermesa(checkout_cli, "-p", "default", "--version"), cwd=u.dane, env=env,
                       capture_output=True, text=True, encoding="utf-8", errors="replace")   # jak nadzorca: cwd=dane
    assert w.returncode == 0 and "Hermes Agent v0.21.5" in w.stdout
    assert not znacznik.exists() and not (u.dane / "profiles" / "inny").exists()
    assert all(x["safe_path"] for x in _wywolania(dziennik))


@pytest.mark.windows_only
@pytest.mark.wymaga_bash
def test_powloka_windows_w_git_bash_widza_programy_natywne(tmp_path):
    # plik z terminal.shell_init_files tak, jak go czyta Hermes f97608f (_prepend_shell_init, local.py:741-748):
    # ścieżka Windows w apostrofach; programy natywne (tu python) widzą katalogi profilu, także ze spacją, polskimi
    # literami i apostrofem w ścieżce
    korzen = tmp_path / "Jarvo Żółć'x"            # <dane> i <stan> mogą mieć znaki spoza ASCII (tylko <program> nie)
    u = sciezki.Uklad(root=korzen, program=tmp_path / "program", dane=korzen / "dane", stan=korzen / "stan",
                      logi=korzen / "logi", cache=korzen / "cache", build=korzen / "build")
    dom = u.dane / "home"
    plik = hermes._przygotuj_powloke(u, "default", dom)
    zrzut = tmp_path / "zrzut.py"
    zrzut.write_text("import json, os, sys\nprint(json.dumps({k: os.environ.get(k) for k in sys.argv[1:]}))\n",
                     encoding="utf-8")
    zmienne = list(hermes._dom_windows(dom))
    p = str(plik).replace("'", "'\\''")
    skrypt = (f"set +e\n[ -r '{p}' ] && . '{p}' 2>/dev/null || true\n"
              f"'{Path(sys.executable).as_posix()}' '{zrzut.as_posix()}' {' '.join(zmienne)}\n")
    w = uruchom_bash("-c", skrypt, env={**os.environ, "MSYS_NO_PATHCONV": "1"})
    assert w.returncode == 0, w.stderr
    widziane = json.loads(w.stdout.strip().splitlines()[-1])
    assert widziane == {k: str(v) for k, v in hermes._dom_windows(dom).items()}


def test_pm_nie_zapisuje_archiwow_vcpkg_w_profilu(tmp_path, monkeypatch):
    monkeypatch.setenv("VCPKG_BINARY_SOURCES", "default")
    assert hermes._env_pm(tmp_path)["VCPKG_BINARY_SOURCES"] == "clear"


def test_zamki_pnpm_w_localappdata_znikaja_po_naszym_wywolaniu(tmp_path, monkeypatch):
    """Windows: pnpm zakłada w %LOCALAPPDATA% katalogi zamków mimo zmiennej procesu; nasz, którego wcześniej nie było,
    znika po wywołaniu, a katalog właściciela (był wcześniej) i katalog z innymi plikami zostają."""
    lad = tmp_path / "lad"
    (lad / "pnpm-store-operation-locks").mkdir(parents=True)          # był przed nami: pnpm właściciela
    (lad / "pnpm-store-operation-locks" / "all-stores.lock").write_text("", encoding="utf-8")
    monkeypatch.setattr(hermes, "WINDOWS", True)
    monkeypatch.setenv("LOCALAPPDATA", str(lad))
    with hermes._zamki_pnpm():
        (lad / "pnpm-dir-locks").mkdir()
        (lad / "pnpm-dir-locks" / "abc.lock").write_text("", encoding="utf-8")
    assert not (lad / "pnpm-dir-locks").exists()
    assert (lad / "pnpm-store-operation-locks" / "all-stores.lock").is_file()
    with hermes._zamki_pnpm():
        (lad / "pnpm-dir-locks").mkdir()
        (lad / "pnpm-dir-locks" / "notatka.txt").write_text("cudze", encoding="utf-8")
    assert (lad / "pnpm-dir-locks" / "notatka.txt").is_file()
