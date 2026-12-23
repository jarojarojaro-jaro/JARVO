"""jarvo-model (infra/bin): agent pyta inny model z kont Jarva bez zmiany własnego (12.12, Hacker i Astra 6.3)."""
from __future__ import annotations

import importlib.machinery
import importlib.util
import json
import os
import subprocess
from pathlib import Path

import pytest

from skrypty_cli import program_floty

POSIX_TYLKO = pytest.mark.skipif(os.name == "nt", reason="atrapy hermes/python jako skrypty sh")


def _zapisz_skrypt(sciezka: Path, tresc: str) -> None:
    sciezka.write_text(tresc, encoding="utf-8", newline="\n")
    sciezka.chmod(0o755)


def _odpowiedz(venv: Path, tresc: str) -> None:
    """Co robi Python Hermesa po dostaniu pytania (fragment sh; `$dir` to katalog programów)."""
    _zapisz_skrypt(venv / "odpowiedz.sh", tresc)


@pytest.fixture
def instalacja(tmp_path):
    """<program>/current.json z Hermesem: jego Python oddaje listę modeli i odpowiada na pytanie z pliku, a `hermes chat`
    odpowiada tylko z `--zapisz`. Oba zapisują argumenty, treść pytania i środowisko."""
    venv = tmp_path / "hermes" / "venv" / "bin"
    venv.mkdir(parents=True)
    _zapisz_skrypt(
        venv / "hermes",
        '#!/bin/sh\n'
        'dir="$(dirname "$0")"\n'
        'printf "%s\\n" "$@" > "$dir/chat"\n'
        'echo "Warning: Unknown toolsets: todo"\n'
        'echo "Z historii."\n'
        'echo "session_id: 20261212_x" >&2\n',
    )
    lista = {"openai-codex": ["gpt-6.3-astra", "gpt-6.2-sol"], "commandcode": ["deepseek/deepseek-v4.1-flash"]}
    (venv / "lista.json").write_text(json.dumps(lista), encoding="utf-8")
    _zapisz_skrypt(
        venv / "python",
        '#!/bin/sh\n'
        'dir="$(dirname "$0")"\n'
        'if [ $# -lt 7 ]; then cat "$dir/lista.json"; exit; fi\n'
        'shift 2\n'
        'printf "%s\\n" "$@" > "$dir/argumenty"\n'
        'env > "$dir/srodowisko"\n'
        'cp "$1" "$dir/pytanie.txt"\n'
        '. "$dir/odpowiedz.sh"\n',
    )
    _odpowiedz(venv, 'echo "Pomysł 1. Pomysł 2."\n')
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
    return subprocess.run([program_floty("jarvo-model", root and root / "program"), *argv], capture_output=True, text=True,
                          encoding="utf-8", errors="replace", env=env, cwd=cwd, timeout=60)


@POSIX_TYLKO
def test_pytanie_do_astry_z_dostawca_z_listy_i_plikiem(instalacja, tmp_path):
    root, venv = instalacja
    plik = tmp_path / "plan.md"
    plik.write_text("aplikacja do nauki słówek", encoding="utf-8")
    r = uruchom(root, "-m", "gpt-6.3-astra", "--effort", "high", "--plik", str(plik), "Wymyśl pomysły")
    assert r.returncode == 0 and r.stdout.strip() == "Pomysł 1. Pomysł 2.", r.stderr
    plik_pytania, *reszta = (venv / "argumenty").read_text(encoding="utf-8").splitlines()
    assert reszta == ["gpt-6.3-astra", "openai-codex", "high", "1800"]
    qf = Path(plik_pytania)
    assert not qf.exists()                        # plik tymczasowy posprzątany po zakończeniu
    tresc = (venv / "pytanie.txt").read_text(encoding="utf-8")
    assert "Wymyśl pomysły" in tresc and "aplikacja do nauki słówek" in tresc
    assert not (venv / "chat").exists()           # żadna sesja nie powstała: `hermes chat` w ogóle nie ruszył


@POSIX_TYLKO
def test_w_historii_zostaje_tylko_na_zyczenie(instalacja):
    root, venv = instalacja
    r = uruchom(root, "--zapisz", "-m", "gpt-6.3-astra", "--effort", "high", "Wymyśl pomysły")
    assert r.returncode == 0 and r.stdout.strip() == "Z historii.", r.stderr
    arg = (venv / "chat").read_text(encoding="utf-8").splitlines()
    assert arg[:3] == ["chat", "-Q", "--oneshot"] and "--ignore-rules" in arg and "-q" not in arg
    for opcja, wartosc in {"-m": "gpt-6.3-astra", "--provider": "openai-codex", "--reasoning": "high", "-t": "todo", "--source": "tool"}.items():
        assert arg[arg.index(opcja) + 1] == wartosc
    assert not Path(arg[arg.index("--query-file") + 1]).exists()


@POSIX_TYLKO
def test_dlugie_pytanie_200k_nowe_linie_cudzyslowy_i_cp1252(instalacja, tmp_path):
    """Plik > 200 tys. znaków (ponad limit Windows 32 KB i Linux MAX_ARG_STRLEN 128 KB) idzie przez --query-file,
    zachowuje cudzysłowy/nowe linie/$(...) i nie wykłada się na cp1252 przy polskich znakach i emoji."""
    root, venv = instalacja
    _odpowiedz(venv, 'printf "\\033[1;31mZażółć gęślą jaźń 🚀 ✅\\033[0m\\n"\n')
    duzy = tmp_path / "duzy.txt"
    ogon = "X" * 210_000
    duzy.write_text('linia 1 "cudzysłów" \'apostrof\' $(echo nie) `backtick`\n' + ogon, encoding="utf-8")
    pytanie = 'Oceń:\n"plan A" i `kod` z $(zmienna)'
    r = uruchom(root, "-m", "gpt-6.3-astra", "--plik", str(duzy), pytanie,
                extra_env={"PYTHONIOENCODING": "cp1252"})
    assert r.returncode == 0, r.stderr
    assert r.stdout.strip() == "Zażółć gęślą jaźń 🚀 ✅"
    tresc = (venv / "pytanie.txt").read_text(encoding="utf-8")
    assert pytanie in tresc
    assert 'linia 1 "cudzysłów" \'apostrof\' $(echo nie) `backtick`' in tresc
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
    prog = tmp_path / "program"
    prog.mkdir()
    r = uruchom(tmp_path, "--lista")
    assert r.returncode == 1 and "current.json" in r.stderr
    # pusty wpis "hermes": "" nie może złapać przypadkowego ./.venv z katalogu roboczego
    (prog / "current.json").write_text(json.dumps({"hermes": ""}), encoding="utf-8")
    pulapka = tmp_path / ".venv" / "bin"
    pulapka.mkdir(parents=True)
    _zapisz_skrypt(pulapka / "hermes", "#!/bin/sh\necho pulapka\n")
    _zapisz_skrypt(pulapka / "python", "#!/bin/sh\necho '{}'\n")
    r2 = uruchom(tmp_path, "--lista", cwd=tmp_path)
    assert r2.returncode == 1 and "current.json" in r2.stderr


@POSIX_TYLKO
def test_model_bez_odpowiedzi_i_blad_hermesa(instalacja):
    root, venv = instalacja
    _odpowiedz(venv, "echo\n")
    r = uruchom(root, "-m", "gpt-6.3-astra", "pytanie")
    assert r.returncode == 1 and "bez odpowiedzi" in r.stderr
    _odpowiedz(venv, 'echo "HTTP 429 rate limit" >&2\nexit 1\n')
    r2 = uruchom(root, "-m", "gpt-6.3-astra", "pytanie")
    assert r2.returncode == 1 and "HTTP 429 rate limit" in r2.stderr


@POSIX_TYLKO
def test_przekroczony_czas_sprzata_plik_tymczasowy(instalacja):
    root, venv = instalacja
    _odpowiedz(venv, "sleep 5\n")
    r = uruchom(root, "-m", "gpt-6.3-astra", "--timeout", "1", "pytanie")
    assert r.returncode == 1 and "nie odpowiedział w 1 s" in r.stderr
    sciezka = (venv / "argumenty").read_text(encoding="utf-8").splitlines()[0]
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


