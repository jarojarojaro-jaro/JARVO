"""Instalator root `install.sh`: składnia, shellcheck, przekierowanie do instalacji natywnej i ochrona starej instalacji."""

from __future__ import annotations

import shutil
import stat
import subprocess
from pathlib import Path

import pytest

import fleetlib as fl

ROOT = fl.REPO_ROOT
INSTALL = ROOT / "install.sh"
ZNACZNIK = "Jarvo natywnie (jarvo instaluj)"


def _shim(bin_dir: Path, name: str, body: str) -> None:
    p = bin_dir / name
    p.unlink(missing_ok=True)
    p.write_text("#!/bin/sh\n" + body, encoding="utf-8")
    p.chmod(p.stat().st_mode | stat.S_IEXEC)


def _bare_path(tmp_path: Path, extra_bin: Path | None = None) -> str:
    bin_dir = tmp_path / "bin"
    bin_dir.mkdir(parents=True, exist_ok=True)
    for d in ("/usr/bin", "/bin", "/usr/sbin", "/sbin"):
        for exe in Path(d).glob("*"):
            if (bin_dir / exe.name).exists():
                continue
            try:
                (bin_dir / exe.name).symlink_to(exe)
            except OSError:
                pass
    return f"{extra_bin}:{bin_dir}" if extra_bin else str(bin_dir)


def _run(tmp_path: Path, *, system: str = "Linux", arch: str = "x86_64", proc_version: str = "", **extra) -> subprocess.CompletedProcess:
    shims = tmp_path / "shims"
    shims.mkdir(parents=True, exist_ok=True)
    _shim(shims, "uname", f'case "$1" in -s) echo {system};; -m) echo {arch};; *) echo {system};; esac\n')
    home = tmp_path / "home"
    home.mkdir(parents=True, exist_ok=True)
    proc = tmp_path / "proc-version"
    proc.write_text(proc_version, encoding="utf-8")
    env = {
        "PATH": _bare_path(tmp_path, shims),
        "HOME": str(home),
        "LANG": "C.UTF-8",
        "JARVO_JEZYK": "pl",
        "JARVO_DRY_RUN": "1",
        "JARVO_PROC_VERSION": str(proc),
        "JARVO_LOCAL": str(home / "jarvo-local"),
    }
    env.update(extra)
    return subprocess.run(["bash", str(INSTALL)], env=env, capture_output=True, text=True, encoding="utf-8", timeout=30)


@pytest.mark.linux_only
def test_scripts_parse():
    assert subprocess.run(["bash", "-n", str(INSTALL)], capture_output=True).returncode == 0
    text = INSTALL.read_text(encoding="utf-8").rstrip().splitlines()
    assert text[-1].startswith('main "$@"; exit'), "install.sh: całość w main, exit zaraz po nim"


@pytest.mark.linux_only
@pytest.mark.skipif(shutil.which("shellcheck") is None, reason="brak shellcheck (make dev-deps)")
def test_shellcheck_clean():
    res = subprocess.run(["shellcheck", "-S", "warning", str(INSTALL)], capture_output=True, text=True, encoding="utf-8")
    assert res.returncode == 0, res.stdout


def test_bez_dockera_i_bez_obietnicy_przenoszenia():
    tresc = INSTALL.read_text(encoding="utf-8")
    for zakaz in ("get.docker.com", "docker_check", "link_cli", "fleet_up", "$DIR/bin/jarvo", "przeniesie", "przenoszon"):
        assert zakaz not in tresc, zakaz


@pytest.mark.linux_only
def test_dry_run_linux_hands_over_to_native_install(tmp_path):
    res = _run(tmp_path, system="Linux", arch="x86_64", JARVO_REF="abc123")
    assert res.returncode == 0, res.stdout + res.stderr
    assert "Jarvo na Linuksie działa natywnie, bez Dockera" in res.stdout
    assert ("(na sucho) curl -fsSL https://raw.githubusercontent.com/jarojarojaro-jaro/JARVO/abc123/"
            "jarvo/bootstrap/install.sh | bash") in res.stdout
    assert not any(s in res.stdout + res.stderr for s in ("apt-get", "get.docker.com", "bin/jarvo"))


@pytest.mark.linux_only
def test_dry_run_macos_hands_over_to_native_install(tmp_path):
    res = _run(tmp_path, system="Darwin", arch="arm64", JARVO_REF="abc123")
    assert res.returncode == 0, res.stdout + res.stderr
    assert "Jarvo na macOS działa natywnie, bez Dockera i Homebrew" in res.stdout
    assert ("(na sucho) curl -fsSL https://raw.githubusercontent.com/jarojarojaro-jaro/JARVO/abc123/"
            "jarvo/bootstrap/install.sh | bash") in res.stdout
    assert not any(s in res.stdout + res.stderr for s in ("brew install", "colima", "get.docker.com"))


@pytest.mark.linux_only
def test_wsl_points_to_powershell_native_install_without_migration_promise(tmp_path):
    res = _run(tmp_path, system="Linux", arch="x86_64",
               proc_version="Linux version 6.6.87.2-microsoft-standard-WSL2\n")
    assert res.returncode == 1, res.stdout + res.stderr
    assert "PowerShellu" in res.stderr and "/jarvo/bootstrap/install.ps1 | iex" in res.stderr
    assert "przeniesie" not in res.stderr and "przenos" not in res.stderr


@pytest.mark.linux_only
def test_odmawia_nadpisania_starej_lub_obcej_instalacji(tmp_path):
    # stara instalacja z Dockerem w JARVO_LOCAL
    lokal = tmp_path / "lokal"
    lokal.mkdir()
    (lokal / ".installed").write_text("", encoding="utf-8")
    r1 = _run(tmp_path / "s1", JARVO_LOCAL=str(lokal))
    assert r1.returncode == 1 and "stara instalacja Jarvo z Dockerem" in r1.stderr

    # obce polecenie ~/.local/bin/jarvo (np. symlink do starego bin/jarvo)
    d2 = tmp_path / "s2"
    bin_lok = d2 / "home" / ".local" / "bin"
    bin_lok.mkdir(parents=True)
    (bin_lok / "jarvo").symlink_to("/nieistniejace/jarvo/bin/jarvo")
    r2 = _run(d2)
    assert r2.returncode == 1 and "należy do innej instalacji Jarvo" in r2.stderr

    # JARVO_BEZ_PATH=1 pomija sprawdzenie ~/.local/bin/jarvo
    r3 = _run(d2, JARVO_BEZ_PATH="1")
    assert r3.returncode == 0, r3.stdout + r3.stderr

    # natywne polecenie ze znacznikiem nie blokuje ponownego uruchomienia
    d4 = tmp_path / "s4"
    bin_nat = d4 / "home" / ".local" / "bin"
    bin_nat.mkdir(parents=True)
    (bin_nat / "jarvo").write_text(f"#!/bin/sh\n# {ZNACZNIK}\n", encoding="utf-8")
    r4 = _run(d4)
    assert r4.returncode == 0, r4.stdout + r4.stderr


@pytest.mark.linux_only
def test_token_never_printed(tmp_path):
    res = _run(tmp_path, JARVO_TOKEN="ghp_tajnytoken123")
    assert res.returncode == 0, res.stdout + res.stderr
    assert "ghp_tajnytoken123" not in res.stdout + res.stderr


@pytest.mark.linux_only
def test_nieobslugiwany_system_i_architektura(tmp_path):
    r_sys = _run(tmp_path / "sys", system="FreeBSD", arch="x86_64")
    assert r_sys.returncode == 1 and "Nieobsługiwany system" in r_sys.stderr
    r_arch = _run(tmp_path / "arch", system="Linux", arch="riscv64")
    assert r_arch.returncode == 1 and "Nieobsługiwany procesor" in r_arch.stderr


@pytest.mark.linux_only
def test_mowi_po_angielsku_takze_w_bledach(tmp_path):
    r = _run(tmp_path, JARVO_JEZYK="", LANG="en_US.UTF-8")
    assert r.returncode == 0 and "starting the native installation" in r.stdout and "(dry run) curl" in r.stdout
    r = _run(tmp_path, JARVO_JEZYK="", LANG="en_US.UTF-8", arch="mips")
    assert r.returncode == 1 and "Unsupported processor: mips" in r.stderr
    assert _run(tmp_path, JARVO_JEZYK="", LANG="pl_PL.UTF-8", arch="mips").stderr.count("Nieobsługiwany procesor")


@pytest.mark.linux_only
def test_serwer_ktory_zamilkl_nie_wstrzymuje(tmp_path):
    """Serwer przyjmuje połączenie i nic nie wysyła; atrapa curla kieruje na niego i skraca minutę ciszy do 2 s."""
    import socket
    import time
    prawdziwy = shutil.which("curl")
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        s.listen(5)
        (tmp_path / "shims").mkdir()
        _shim(tmp_path / "shims", "curl", f"""n=$#
while [ "$n" -gt 0 ]; do
  case "$1" in https://*) a=http://127.0.0.1:{s.getsockname()[1]}/ ;; 60) a=2 ;; 3) a=0 ;; *) a=$1 ;; esac
  shift; set -- "$@" "$a"; n=$((n - 1))
done
exec timeout 20 {prawdziwy} "$@"
""")
        start = time.monotonic()
        r = _run(tmp_path, JARVO_DRY_RUN="0")
        assert r.returncode == 1 and "Nie pobrałem instalacji natywnej" in r.stderr and time.monotonic() - start < 15
