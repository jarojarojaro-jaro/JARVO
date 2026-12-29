"""jarvo-model (infra/bin): agent pyta inny model z kont Jarva bez zmiany własnego (12.12, Hacker i Astra 6.3)."""
from __future__ import annotations

import importlib.machinery
import importlib.util
from io import BytesIO, TextIOWrapper
import json
import os
import subprocess
import sys
from pathlib import Path

import pytest

from jarvo import programy_floty

REPO = Path(__file__).resolve().parents[1]
SKRYPT = REPO / "infra" / "bin" / "jarvo-model"
POSIX_TYLKO = pytest.mark.skipif(os.name == "nt", reason="atrapy hermes/python jako skrypty sh")


def _zaladuj_modul():
    loader = importlib.machinery.SourceFileLoader("jarvo_model_test", str(SKRYPT))
    spec = importlib.util.spec_from_loader(loader.name, loader)
    assert spec is not None
    mod = importlib.util.module_from_spec(spec)
    loader.exec_module(mod)
    return mod


def _zapisz_skrypt(sciezka: Path, tresc: str) -> None:
    sciezka.write_text(tresc, encoding="utf-8", newline="\n")
    sciezka.chmod(0o755)


# Python Hermesa: lista modeli z pliku albo odpowiedź z `odpowiedz.sh`; zapisuje argumenty, treść pytania i środowisko
PYTHON = """#!/bin/sh
dir="$(dirname "$0")"
if [ $# -lt 8 ]; then cat "$dir/lista.json"; exit; fi
[ "$1 $2" = "-P -c" ] || exit 9
shift 3
printf "%s\\n" "$@" > "$dir/pytanie-argumenty"
env > "$dir/srodowisko"
cp "$1" "$dir/pytanie.txt"
. "$dir/odpowiedz.sh"
"""


def odpowiada(venv: Path, kod: str) -> None:
    """Co robi klient modelu Hermesa po dostaniu pytania (fragment sh)."""
    (venv / "odpowiedz.sh").write_text(kod + "\n", encoding="utf-8")


@pytest.fixture
def instalacja(tmp_path):
    """<program>/current.json z Hermesem: Python odpowiada na pytanie bez sesji, a `hermes chat` (--zapisz) zapisuje
    argumenty i treść --query-file."""
    venv = tmp_path / "hermes" / "venv" / "bin"
    venv.mkdir(parents=True)
    _zapisz_skrypt(
        venv / "hermes",
        '#!/bin/sh\n'
        'dir="$(dirname "$0")"\n'
        'printf "%s\\n" "$@" > "$dir/argumenty"\n'
        'env > "$dir/srodowisko"\n'
        'qf=""\n'
        'while [ $# -gt 0 ]; do\n'
        '  if [ "$1" = "--query-file" ]; then shift; qf="$1"; fi\n'
        '  shift\n'
        'done\n'
        'if [ -n "$qf" ] && [ -f "$qf" ]; then cp "$qf" "$dir/pytanie.txt"; fi\n'
        'echo "Warning: Unknown toolsets: todo"\n'
        'echo "Pomysł 1. Pomysł 2."\n'
        'echo "session_id: 20261212_x" >&2\n',
    )
    lista = {"openai-codex": ["gpt-6.3-astra", "gpt-6.2-sol"], "commandcode": ["deepseek/deepseek-v4.1-flash"]}
    (venv / "lista.json").write_text(json.dumps(lista), encoding="utf-8")
    _zapisz_skrypt(venv / "python", PYTHON)
    odpowiada(venv, 'echo "Pomysł 1. Pomysł 2."')
    program = tmp_path / "program"
    program.mkdir()
    (program / "current.json").write_text(json.dumps({"hermes": str(tmp_path / "hermes")}), encoding="utf-8")
    return tmp_path, venv


def uruchom(root: Path | None, *argv: str, extra_env: dict[str, str] | None = None,
            cwd: Path | None = None) -> subprocess.CompletedProcess:
    env = {k: v for k, v in os.environ.items() if k not in ("JARVO_ROOT", "JARVO_HERMES_SRC")}
    if root is not None:
        env["JARVO_ROOT"] = str(root)
    if extra_env:
        env.update(extra_env)
    return subprocess.run([sys.executable, str(SKRYPT), *argv], capture_output=True, text=True,
                          encoding="utf-8", errors="replace", env=env, cwd=cwd, timeout=60)


@POSIX_TYLKO
def test_pytanie_z_plikiem_idzie_do_dostawcy_z_listy_bez_sesji(instalacja, tmp_path):
    root, venv = instalacja
    plik = tmp_path / "plan.md"
    plik.write_text("aplikacja do nauki słówek", encoding="utf-8")
    r = uruchom(root, "-m", "gpt-6.3-astra", "--effort", "high", "--plik", str(plik), "Wymyśl pomysły")
    assert r.returncode == 0 and r.stdout == "Pomysł 1. Pomysł 2.\n", r.stderr
    qf, *reszta = (venv / "pytanie-argumenty").read_text(encoding="utf-8").splitlines()
    assert reszta == ["gpt-6.3-astra", "openai-codex", "high", "1800"]
    assert not Path(qf).exists()                  # plik tymczasowy posprzątany po zakończeniu
    assert (venv / "pytanie.txt").read_text(encoding="utf-8") == \
        "Wymyśl pomysły\n\n--- plik plan.md ---\naplikacja do nauki słówek"
    assert not (venv / "argumenty").exists()      # `hermes chat` założyłby sesję w historii


@POSIX_TYLKO
def test_w_historii_zostaje_tylko_na_zyczenie(instalacja):
    root, venv = instalacja
    r = uruchom(root, "--zapisz", "-m", "gpt-6.3-astra", "--effort", "high", "Wymyśl pomysły")
    assert r.returncode == 0 and r.stdout.strip() == "Pomysł 1. Pomysł 2.", r.stderr
    arg = (venv / "argumenty").read_text(encoding="utf-8").splitlines()
    assert arg[:3] == ["chat", "-Q", "--oneshot"]
    for opcja, wartosc in (("-m", "gpt-6.3-astra"), ("--provider", "openai-codex"), ("--reasoning", "high"),
                           ("-t", "todo"), ("--source", "tool")):
        assert arg[arg.index(opcja) + 1] == wartosc
    assert "--ignore-rules" in arg and "-q" not in arg
    assert not Path(arg[arg.index("--query-file") + 1]).exists()
    assert (venv / "pytanie.txt").read_text(encoding="utf-8") == "Wymyśl pomysły"
    assert not (venv / "pytanie-argumenty").exists()                      # jedno pytanie, nie dwa


@POSIX_TYLKO
def test_dlugie_pytanie_200k_nowe_linie_cudzyslowy_i_cp1252(instalacja, tmp_path):
    """Plik > 200 tys. znaków (ponad limit Windows 32 KB i Linux MAX_ARG_STRLEN 128 KB) idzie plikiem, zachowuje
    cudzysłowy, nowe linie i $(...), a odpowiedź nie wykłada się na cp1252 i zostaje co do znaku."""
    root, venv = instalacja
    odpowiada(venv, r'printf "Zażółć gęślą jaźń 🚀 ✅\n\nsession_id: abc\n"')
    duzy = tmp_path / "duzy.txt"
    duzy.write_text('linia 1 "cudzysłów" \'apostrof\' $(echo nie) `backtick`\n' + "X" * 210_000, encoding="utf-8")
    pytanie = 'Oceń:\n"plan A" i `kod` z $(zmienna)'
    r = uruchom(root, "-m", "gpt-6.3-astra", "--plik", str(duzy), pytanie, extra_env={"PYTHONIOENCODING": "cp1252"})
    assert r.returncode == 0, r.stderr
    assert r.stdout == "Zażółć gęślą jaźń 🚀 ✅\n\nsession_id: abc\n"
    tresc = (venv / "pytanie.txt").read_text(encoding="utf-8")
    assert tresc.startswith(pytanie) and 'linia 1 "cudzysłów" \'apostrof\' $(echo nie) `backtick`' in tresc
    assert len(tresc) < 201_000                   # MAKS_PLIK = 200_000 przycina pojedynczy plik


@POSIX_TYLKO
def test_lista_i_model_spoza_kont(instalacja):
    root, _ = instalacja
    r = uruchom(root, "--lista")
    assert r.returncode == 0 and "openai-codex: gpt-6.3-astra, gpt-6.2-sol" in r.stdout
    r = uruchom(root, "-m", "nie-ma-takiego", "x")
    assert r.returncode == 1 and "jarvo-model --lista" in r.stderr


@POSIX_TYLKO
def test_profil_bez_kont(instalacja):
    root, venv = instalacja
    (venv / "lista.json").write_text("{}", encoding="utf-8")
    r_lista = uruchom(root, "--lista")
    assert r_lista.returncode == 1 and "nie ma podłączonych kont" in r_lista.stderr
    r_pyt = uruchom(root, "-m", "gpt-6.3-astra", "hej")
    assert r_pyt.returncode == 1 and "nie ma podłączonych kont" in r_pyt.stderr


@POSIX_TYLKO
def test_brak_i_uszkodzony_current_json(tmp_path):
    r = uruchom(tmp_path, "--lista")
    assert r.returncode == 1 and "current.json" in r.stderr
    # pusty wpis "hermes": "" nie może złapać przypadkowego ./.venv z katalogu roboczego
    prog = tmp_path / "program"
    prog.mkdir()
    (prog / "current.json").write_text(json.dumps({"hermes": ""}), encoding="utf-8")
    pulapka = tmp_path / ".venv" / "bin"
    pulapka.mkdir(parents=True)
    _zapisz_skrypt(pulapka / "hermes", "#!/bin/sh\necho pulapka\n")
    _zapisz_skrypt(pulapka / "python", "#!/bin/sh\necho '{}'\n")
    r2 = uruchom(tmp_path, "--lista", cwd=tmp_path)
    assert r2.returncode == 1 and "current.json" in r2.stderr


@POSIX_TYLKO
@pytest.mark.parametrize("zapisz", [[], ["--zapisz"]])
def test_model_bez_odpowiedzi_i_blad_hermesa(instalacja, zapisz):
    root, venv = instalacja

    def odpowiedz(kod):
        odpowiada(venv, kod)
        _zapisz_skrypt(venv / "hermes", f"#!/bin/sh\n{kod}\n")
    odpowiedz("echo")
    r = uruchom(root, *zapisz, "-m", "gpt-6.3-astra", "pytanie")
    assert r.returncode == 1 and "bez odpowiedzi" in r.stderr and r.stdout == ""
    odpowiedz('echo "HTTP 429 rate limit" >&2\nexit 1')
    r = uruchom(root, *zapisz, "-m", "gpt-6.3-astra", "pytanie")
    assert r.returncode == 1 and "HTTP 429 rate limit" in r.stderr and r.stdout == ""


@POSIX_TYLKO
def test_przekroczony_czas_sprzata_plik_tymczasowy(instalacja):
    root, venv = instalacja
    odpowiada(venv, "exec sleep 5")
    r = uruchom(root, "-m", "gpt-6.3-astra", "--timeout", "1", "pytanie")
    assert r.returncode == 1 and "nie odpowiedział w 1 s" in r.stderr
    sciezka = (venv / "pytanie-argumenty").read_text(encoding="utf-8").splitlines()[0]
    assert sciezka and not Path(sciezka).exists()


@POSIX_TYLKO
def test_izolacja_srodowiska_i_hermes_home(instalacja, tmp_path):
    """HERMES_HOME agenta przechodzi do Hermesa, ale zmienne sesji/kanbana i FORCE_COLOR są czyszczone."""
    root, venv = instalacja
    dom_agenta = str(tmp_path / "profil-agenta")
    r = uruchom(
        root, "-m", "gpt-6.3-astra", "pytanie",
        extra_env={
            "HERMES_HOME": dom_agenta,
            "HERMES_KANBAN_TASK": "task-123",
            "HERMES_KANBAN_GOAL_MODE": "1",
            "HERMES_SESSION_SOURCE": "telegram",
            "HERMES_QUIET_TURN_REPORT_FILE": "/tmp/nie-nadpisuj.json",
            "FORCE_COLOR": "1",
        },
    )
    assert r.returncode == 0, r.stderr
    env_linie = dict(
        linia.split("=", 1) for linia in (venv / "srodowisko").read_text(encoding="utf-8").splitlines() if "=" in linia
    )
    assert env_linie.get("HERMES_HOME") == dom_agenta
    assert env_linie.get("PYTHONUTF8") == "1"
    assert env_linie.get("PYTHONIOENCODING") == "utf-8"
    assert env_linie.get("NO_COLOR") == "1"
    for zabroniona in ("HERMES_KANBAN_TASK", "HERMES_KANBAN_GOAL_MODE", "HERMES_SESSION_SOURCE",
                       "HERMES_QUIET_TURN_REPORT_FILE", "FORCE_COLOR"):
        assert zabroniona not in env_linie


@POSIX_TYLKO
def test_uruchomienie_przez_bin_floty_bez_jarvo_root(instalacja, monkeypatch, capsys):
    """Przez programy_floty.uruchom skrypt leży w <program>/app/<rev>/infra/bin/jarvo-model: bez JARVO_ROOT
    nadal musi znaleźć <program>/current.json kilka poziomów wyżej."""
    root, _ = instalacja
    program = root / "program"
    app = program / "app" / "rev123"
    cel = app / "infra" / "bin" / "jarvo-model"
    cel.parent.mkdir(parents=True)
    cel.write_text(SKRYPT.read_text(encoding="utf-8"), encoding="utf-8")
    cel.chmod(0o755)
    biez = json.loads((program / "current.json").read_text(encoding="utf-8"))
    biez["app"] = str(app)
    (program / "current.json").write_text(json.dumps(biez), encoding="utf-8")
    bin_floty = program / "bin-floty"
    bin_floty.mkdir()
    monkeypatch.delenv("JARVO_ROOT", raising=False)
    monkeypatch.delenv("JARVO_HERMES_SRC", raising=False)
    monkeypatch.setattr(sys, "argv", [str(bin_floty / "jarvo-model")])
    kod = programy_floty.uruchom("jarvo-model", ["--lista"])
    assert kod == 0
    assert "openai-codex: gpt-6.3-astra" in capsys.readouterr().out


def test_windows_sciezki_scripts_exe_i_utf8(tmp_path, monkeypatch):
    """Działa na każdym OS: weryfikuje rozstrzyganie Scripts\\hermes.exe + Scripts\\python.exe i rekonfigurację
    cp1252 -> UTF-8 na Windows."""
    mod = _zaladuj_modul()
    scripts = tmp_path / "hermes" / ".venv" / "Scripts"
    scripts.mkdir(parents=True)
    (scripts / "hermes.exe").write_bytes(b"")
    (scripts / "python.exe").write_bytes(b"")
    program = tmp_path / "program"
    program.mkdir()
    (program / "current.json").write_text(json.dumps({"hermes": str(tmp_path / "hermes")}), encoding="utf-8")
    monkeypatch.setenv("JARVO_ROOT", str(tmp_path))
    prog, py = mod.hermes(nt=True)
    assert prog == scripts / "hermes.exe" and py == scripts / "python.exe"

    # wyjscie_utf8 przełącza strumień cp1252 na utf-8 z errors="replace"
    buf = BytesIO()
    strumien = TextIOWrapper(buf, encoding="cp1252", errors="strict")
    monkeypatch.setattr(mod.sys, "stdout", strumien)
    mod.wyjscie_utf8()
    assert strumien.encoding.lower() == "utf-8" and strumien.errors == "replace"
    strumien.write("Zażółć gęślą jaźń 🚀")
    strumien.flush()
    assert buf.getvalue().decode("utf-8") == "Zażółć gęślą jaźń 🚀"
