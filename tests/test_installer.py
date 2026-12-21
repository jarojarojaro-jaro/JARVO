"""Instalator root `install.sh`: składnia, shellcheck, próby na sucho na udawanych dystrybucjach i macOS."""

from __future__ import annotations

import os
import shutil
import stat
import subprocess
from pathlib import Path

import pytest

import fleetlib as fl

ROOT = fl.REPO_ROOT
INSTALL = ROOT / "install.sh"
SCRIPTS = [INSTALL]
# Próby na sucho udają Linuksa (i macOS: przekierowanie na instalację natywną) podmienionymi programami na Linuksie;
# na prawdziwym macOS wygrywa systemowy uname, więc tam CI (installer.yml) sprawdza jarvo na żywo. Dlatego
# każdy test, który uruchamia bash, docker albo shellcheck, ma `linux_only` (instalator bash i jarvo to droga starej
# instalacji z kontenerem, docs/NATYWNIE.md E1); testy samej treści plików biegną na każdym systemie.
# programy, których instalator ma doinstalować, gdy ich brak (poza PATH testu)
TOOLS = ("git", "curl", "python3", "openssl", "docker")


def _shim(bin_dir: Path, name: str, body: str) -> None:
    p = bin_dir / name
    p.unlink(missing_ok=True)   # zamiast dowiązania do systemowego programu (/bin to /usr/bin na wielu systemach)
    p.write_text("#!/bin/sh\n" + body, encoding="utf-8")
    p.chmod(p.stat().st_mode | stat.S_IEXEC)


def _bare_path(tmp_path: Path, hide=TOOLS, root=False) -> Path:
    """PATH ze wszystkim z systemu poza `hide`; udawany zwykły użytkownik (id) z sudo, które nic nie robi."""
    bin_dir = tmp_path / "bin"
    bin_dir.mkdir(parents=True)
    for d in ("/usr/bin", "/bin", "/usr/sbin", "/sbin"):
        for exe in Path(d).glob("*"):
            if exe.name in hide or (bin_dir / exe.name).exists():
                continue
            try:
                (bin_dir / exe.name).symlink_to(exe)
            except OSError:
                pass
    if not root:
        _shim(bin_dir, "id", 'case "$1" in -u) echo 1000;; -un) echo tester;; -nG) echo "tester users";; *) echo 1000;; esac\n')
        _shim(bin_dir, "sudo", 'exec "$@"\n')
    return bin_dir


def _os_release(tmp_path: Path, id_: str, like: str = "") -> Path:
    p = tmp_path / "os-release"
    p.write_text(f'NAME="X"\nID={id_}\n' + (f'ID_LIKE="{like}"\n' if like else ""), encoding="utf-8")
    return p


def _dry(tmp_path: Path, os_release: Path, hide=TOOLS, **extra) -> subprocess.CompletedProcess:
    env = {"PATH": str(_bare_path(tmp_path, hide)), "HOME": str(tmp_path / "home"), "LANG": "C.UTF-8",
           "JARVO_DRY_RUN": "1", "JARVO_DISK_GB": "100", "JARVO_DIR": str(tmp_path / "home/jarvo"), "JARVO_OS_RELEASE": str(os_release)}
    env.update(extra)
    (tmp_path / "home").mkdir(parents=True, exist_ok=True)
    return subprocess.run(["bash", str(INSTALL)], env=env, capture_output=True, text=True, encoding="utf-8", timeout=60)


# ---------------------------------------------------------------- składnia i lint

@pytest.mark.linux_only
def test_scripts_parse():
    for s in SCRIPTS:
        assert subprocess.run(["bash", "-n", str(s)], capture_output=True).returncode == 0, s
    text = INSTALL.read_text(encoding="utf-8").rstrip().splitlines()
    assert text[-1].startswith('main "$@"; exit'), "install.sh: całość w main, exit zaraz po nim (stdin przepięte na terminal)"


@pytest.mark.linux_only
@pytest.mark.skipif(shutil.which("shellcheck") is None, reason="brak shellcheck (make dev-deps)")
def test_shellcheck_clean():
    res = subprocess.run(["shellcheck", "-S", "warning", *map(str, SCRIPTS)], capture_output=True, text=True,
                         encoding="utf-8")
    assert res.returncode == 0, res.stdout


# ---------------------------------------------------------------- próby na sucho

@pytest.mark.linux_only
def test_dry_run_fresh_ubuntu_installs_tools_and_docker(tmp_path):
    res = _dry(tmp_path, _os_release(tmp_path, "ubuntu", "debian"))
    assert res.returncode == 0, res.stdout + res.stderr
    out = res.stdout
    assert "System: linux" in out and "pakiety: apt" in out
    assert "apt-get -o DPkg::Lock::Timeout=600 install -y -q git curl python3 openssl ca-certificates" in out
    assert "get.docker.com" in out and "$ sudo env" in out and " sh /" in out
    assert "$ sudo -v" in out and out.index("$ sudo -v") < out.index("apt-get")   # hasło raz, przed pierwszym sudo
    assert "git clone -q --depth 50 -b main https://github.com/jarojarojaro-jaro/JARVO.git" in out
    assert "bin/jarvo up" in out
    assert "Koniec próby na sucho" in out
    assert not (tmp_path / "home/jarvo").exists() and not (tmp_path / "home/jarvo-local").exists()


@pytest.mark.linux_only
def test_wsl_points_to_powershell_native_install(tmp_path):
    """WSL (np. `jarvo update` starej instalacji): Jarvo na Windowsie jest natywne, więc polecenie PowerShella."""
    proc = tmp_path / "version"
    proc.write_text("Linux version 6.6.87.2-microsoft-standard-WSL2\n", encoding="utf-8")
    res = _dry(tmp_path, _os_release(tmp_path, "ubuntu", "debian"), JARVO_PROC_VERSION=str(proc))
    assert res.returncode == 1, res.stdout + res.stderr
    assert "PowerShellu" in res.stderr and "/jarvo/bootstrap/install.ps1 | iex" in res.stderr
    assert "apt-get" not in res.stdout and "jarvo.cmd" not in res.stdout + res.stderr


@pytest.mark.linux_only
def test_dry_run_fedora_and_arch(tmp_path):
    fedora = _dry(tmp_path / "f", _os_release(tmp_path, "fedora"), JARVO_BRANCH="wydanie-1")
    assert fedora.returncode == 0, fedora.stdout + fedora.stderr
    assert "git clone -q --depth 50 -b wydanie-1 " in fedora.stdout
    # dnf, a gdy go nie ma na maszynie testowej: yum (ten sam wiersz poleceń)
    assert ("dnf install -y git curl python3 openssl" in fedora.stdout
            or "yum install -y git curl python3 openssl" in fedora.stdout) and "get.docker.com" in fedora.stdout
    arch = _dry(tmp_path / "a", _os_release(tmp_path, "manjaro", "arch"))
    assert arch.returncode == 0, arch.stdout + arch.stderr
    assert "pacman -Sy --noconfirm --needed git curl python openssl" in arch.stdout
    assert "pacman -Sy --noconfirm --needed docker docker-compose docker-buildx" in arch.stdout


@pytest.mark.linux_only
def test_dry_run_rhel_likes_outside_get_docker_com(tmp_path):
    """get.docker.com zna tylko centos, rhel, rocky i fedorę: AlmaLinux i Oracle Linux biorą repo Dockera dla CentOS."""
    for d in ("a", "z", "u"):
        (tmp_path / d).mkdir()
    alma = _dry(tmp_path / "a", _os_release(tmp_path / "a", "almalinux", "rhel centos fedora"))
    assert alma.returncode == 0, alma.stdout + alma.stderr
    assert "download.docker.com/linux/centos/docker-ce.repo" in alma.stdout and "get.docker.com" not in alma.stdout
    assert "docker-ce docker-ce-cli containerd.io docker-buildx-plugin docker-compose-plugin" in alma.stdout
    amzn = _dry(tmp_path / "z", _os_release(tmp_path / "z", "amzn", "fedora"))
    assert amzn.returncode == 1 and "Amazon Linux" in amzn.stderr
    # apt-get w get.docker.com czeka na blokadę dpkg (aktualizacje w tle świeżego Ubuntu)
    ubuntu = _dry(tmp_path / "u", _os_release(tmp_path / "u", "ubuntu", "debian"))
    assert "APT_CONFIG=" in ubuntu.stdout


@pytest.mark.linux_only
def test_rootless_docker_refused_early(tmp_path):
    bin_dir = tmp_path / "shims"
    bin_dir.mkdir()
    _shim(bin_dir, "docker", 'case "$1 $2" in "info -f") echo "[name=seccomp,profile=builtin name=rootless name=cgroupns]";; '
                             '"compose version"|"info ") exit 0;; version*) echo 29.0;; esac\n')
    hide = ("git", "curl", "python3", "openssl")
    res = _dry(tmp_path, _os_release(tmp_path, "debian"), hide=hide,
               PATH=str(bin_dir) + ":" + str(_bare_path(tmp_path / "p", hide=hide)))
    assert res.returncode == 1 and "rootless" in res.stderr


@pytest.mark.linux_only
def test_dry_run_unknown_distro_stops_with_instructions(tmp_path):
    res = _dry(tmp_path, _os_release(tmp_path, "gentoo"))
    assert res.returncode == 1
    assert "Nieznana dystrybucja" in res.stderr and "docs.docker.com" in res.stderr


@pytest.mark.linux_only
def test_dry_run_with_docker_present_skips_install(tmp_path):
    bin_dir = tmp_path / "shims"
    bin_dir.mkdir()
    _shim(bin_dir, "docker", 'case "$1 $2" in "compose version"|"info ") exit 0;; version*) echo 29.0;; ps*) echo "";; esac\n')
    os_release = _os_release(tmp_path, "debian")
    res = _dry(tmp_path, os_release, hide=("git", "curl", "python3", "openssl"),
               PATH=str(bin_dir) + ":" + str(_bare_path(tmp_path / "p", hide=("git", "curl", "python3", "openssl"))))
    assert res.returncode == 0, res.stdout + res.stderr
    assert "get.docker.com" not in res.stdout and "Docker: 29.0" in res.stdout
    assert "usermod" not in res.stdout and "groupadd" not in res.stdout   # Docker działa jako użytkownik: bez grupy i sudo do Dockera


@pytest.mark.linux_only
def test_dry_run_docker_without_buildx_gets_plugin(tmp_path):
    """Docker z pakietów dystrybucji (docker.io) bywa bez buildx: doinstalowujemy, bo compose build go wymaga."""
    bin_dir = tmp_path / "shims"
    bin_dir.mkdir()
    _shim(bin_dir, "docker", 'case "$1 $2" in "compose version"|"info ") exit 0;; "buildx version") exit 1;; version*) echo 29.0;; esac\n')
    hide = ("git", "curl", "python3", "openssl")
    res = _dry(tmp_path, _os_release(tmp_path, "ubuntu", "debian"), hide=hide,
               PATH=str(bin_dir) + ":" + str(_bare_path(tmp_path / "p", hide=hide)))
    assert res.returncode == 0, res.stdout + res.stderr
    assert "apt-get -o DPkg::Lock::Timeout=600 install -y -q docker-buildx-plugin" in res.stdout and "get.docker.com" not in res.stdout


def _mac_shims(tmp_path: Path, arch: str = "arm64") -> Path:
    """Udawany macOS na Linuksie (uname)."""
    d = tmp_path / "mac"
    d.mkdir(parents=True)
    _shim(d, "uname", f'case "$1" in -s) echo Darwin;; -m) echo {arch};; *) echo Darwin;; esac\n')
    return d


@pytest.mark.linux_only
def test_dry_run_macos_hands_over_to_native_install(tmp_path):
    """macOS (także `jarvo update` starej instalacji z Colimą): instalacja natywna, bez Homebrew i Dockera."""
    path = f"{_mac_shims(tmp_path)}:{_bare_path(tmp_path / 'p')}"
    res = _dry(tmp_path, _os_release(tmp_path, "nieistotne"), PATH=path, JARVO_REF="abc123")
    assert res.returncode == 0, res.stdout + res.stderr
    assert ("(na sucho) curl -fsSL https://raw.githubusercontent.com/jarojarojaro-jaro/JARVO/abc123/jarvo/bootstrap/"
            "install.sh | bash") in res.stdout
    assert "Homebrew" in res.stdout and "brew install" not in res.stdout and "colima" not in res.stdout
    assert "sudo -v" not in res.stdout and "git clone" not in res.stdout


@pytest.mark.linux_only
def test_disk_thresholds(tmp_path):
    """Obraz floty po rozpakowaniu ma ok. 7 GB (z warstwami spakowanymi 9,8 GB): minimum 20 GB, polecane 30."""
    low = _dry(tmp_path / "a", _os_release(tmp_path, "ubuntu"), JARVO_DISK_GB="15")
    assert low.returncode == 1 and "Za mało miejsca (15 GB)" in low.stderr
    mid = _dry(tmp_path / "b", _os_release(tmp_path, "ubuntu"), JARVO_DISK_GB="25")
    assert mid.returncode == 0 and "Polecamy 30 GB wolnego miejsca" in mid.stdout


@pytest.mark.linux_only
def test_token_never_printed_and_used_for_git(tmp_path):
    res = _dry(tmp_path, _os_release(tmp_path, "ubuntu"), JARVO_TOKEN="ghp_tajnytoken123")
    assert res.returncode == 0, res.stdout + res.stderr
    assert "ghp_tajnytoken123" not in res.stdout + res.stderr
    assert "git clone -q --depth 50 -b main" in res.stdout


@pytest.mark.linux_only
def test_low_ram_refuses_unless_forced(tmp_path):
    meminfo = tmp_path / "meminfo"
    meminfo.write_text("MemTotal:        2000000 kB\n", encoding="utf-8")
    res = _dry(tmp_path / "1", _os_release(tmp_path, "ubuntu"), JARVO_MEMINFO=str(meminfo))
    assert res.returncode == 1 and "Za mało RAM" in res.stderr
    res = _dry(tmp_path / "2", _os_release(tmp_path, "ubuntu"), JARVO_MEMINFO=str(meminfo), JARVO_FORCE="1")
    assert res.returncode == 0, res.stdout + res.stderr


@pytest.mark.linux_only
def test_four_gb_machine_counts_as_four_and_update_only_warns(tmp_path):
    """MemTotal „4 GB” maszyny to ok. 3,8 GB (jądro rezerwuje część); aktualizacja istniejącej floty nie przerywa."""
    meminfo = tmp_path / "meminfo"
    meminfo.write_text("MemTotal:        3900000 kB\n", encoding="utf-8")
    res = _dry(tmp_path / "1", _os_release(tmp_path, "ubuntu"), JARVO_MEMINFO=str(meminfo))
    assert res.returncode == 0 and "RAM: 4 GB" in res.stdout and "Polecamy 8 GB RAM" in res.stdout
    # jarvo update na maszynie, której zabrakło miejsca i RAM: tylko ostrzeżenia, aktualizacja idzie dalej
    lokal = tmp_path / "lokal"
    lokal.mkdir()
    (lokal / ".installed").write_text("", encoding="utf-8")
    meminfo.write_text("MemTotal:        2000000 kB\n", encoding="utf-8")
    res = _dry(tmp_path / "2", _os_release(tmp_path, "ubuntu"), JARVO_MEMINFO=str(meminfo), JARVO_DISK_GB="7",
               JARVO_LOCAL=str(lokal))
    assert res.returncode == 0, res.stdout + res.stderr
    assert "Za mało RAM (2 GB)" in res.stdout and "Za mało miejsca (7 GB)" in res.stdout and "JARVO_FORCE" not in res.stdout


@pytest.mark.linux_only
def test_setup_only_and_no_secrets_in_output(tmp_path):
    res = _dry(tmp_path, _os_release(tmp_path, "ubuntu"), JARVO_SETUP_ONLY="1", JARVO_KEY="sk-tajny-klucz-123")
    assert res.returncode == 0, res.stdout + res.stderr
    assert "JARVO_SETUP_ONLY=1" in res.stdout and "bin/jarvo up" not in res.stdout
    assert "sk-tajny-klucz-123" not in res.stdout + res.stderr


def _install_fn(name: str) -> str:
    """Jedna funkcja z install.sh (bez uruchamiania całego instalatora)."""
    text = INSTALL.read_text(encoding="utf-8")
    start = text.index(f"\n{name}() {{") + 1
    return text[start:text.index("\n}\n", start) + 3]


@pytest.mark.linux_only
def test_pobierz_retries_transient_network_error(tmp_path):
    """curl: (7) Failed to connect (sieć runnera, chwilowa awaria) nie kończy instalacji: pobierz() ponawia do 3 razy."""
    bin_dir = tmp_path / "bin"; bin_dir.mkdir()
    licznik = tmp_path / "proby"
    _shim(bin_dir, "sleep", "exit 0\n")
    _shim(bin_dir, "curl", f'echo x >> {licznik}\n[ "$(wc -l < {licznik})" -ge "${{UDANA:-9}}" ] || exit 7\n'
                           'while [ $# -gt 1 ]; do shift; done; echo skrypt > "$1"\n')

    def pobierz(udana: str) -> subprocess.CompletedProcess:
        licznik.unlink(missing_ok=True)
        script = 'warn() { echo "W: $*"; }\n' + _install_fn("pobierz") + f'pobierz https://get.docker.com {tmp_path}/out\n'
        env = {**os.environ, "PATH": f"{bin_dir}:{os.environ['PATH']}", "UDANA": udana}
        return subprocess.run(["bash", "-c", script], capture_output=True, text=True, encoding="utf-8", timeout=30, env=env)

    res = pobierz("3")
    assert res.returncode == 0, res.stdout + res.stderr
    assert (tmp_path / "out").read_text(encoding="utf-8") == "skrypt\n" and res.stdout.count("ponawiam") == 2
    res = pobierz("9")
    assert res.returncode == 1 and licznik.read_text(encoding="utf-8").count("x") == 4 and "ponawiam (3/3)" in res.stdout


def _repo_sync(tmp_path: Path, bledy: list[str]) -> tuple[subprocess.CompletedProcess, str]:
    """repo_sync z install.sh na udawanym gicie: kolejne wywołania kończą się błędami z listy, potem sukcesem."""
    bin_dir = tmp_path / "bin"; bin_dir.mkdir()
    log = tmp_path / "git.log"
    for i, b in enumerate(bledy):
        (tmp_path / f"blad{i}").write_text(b, encoding="utf-8")
    (bin_dir / "git").write_text(
        "#!/bin/bash\n"
        f'echo "git $*" >> {log}\n'
        'case "$*" in *" fetch "*) ;; *" clone "*) ;; *) exit 0 ;; esac\n'
        f'n=$(grep -cE " (fetch|clone) " {log}); f={tmp_path}/blad$((n-1))\n'
        'if [[ -f $f ]]; then cat "$f" >&2; exit 128; fi\n'
        'exit 0\n', encoding="utf-8")
    (bin_dir / "git").chmod(0o755)
    text = INSTALL.read_text(encoding="utf-8").rstrip().splitlines()
    (tmp_path / "fn.sh").write_text("\n".join(text[:-1]) + "\n", encoding="utf-8")   # bez main
    repo = tmp_path / "jarvo"; (repo / ".git").mkdir(parents=True)
    env = {**os.environ, "PATH": f"{bin_dir}:{os.environ['PATH']}", "JARVO_GIT_PAUSE": "0", "JARVO_DIR": str(repo)}
    r = subprocess.run(["bash", "-c", f'source {tmp_path}/fn.sh; DIR={repo}; BRANCH=main; repo_sync; echo KONIEC'],
                       env=env, stdin=subprocess.DEVNULL, capture_output=True, text=True, encoding="utf-8", timeout=60)
    return r, log.read_text(encoding="utf-8")


@pytest.mark.linux_only
def test_repo_sync_retries_transient_git_error_without_token_prompt(tmp_path):
    """Równoległy git fetch pomocnika aktualizacji (updater.py) starej instalacji: chwilowy błąd refów, nie brak dostępu."""
    r, log = _repo_sync(tmp_path, ["error: fetching ref refs/remotes/origin/main failed: incorrect old value provided\n"])
    assert "KONIEC" in r.stdout, r.stdout + r.stderr
    assert log.count(" fetch ") == 2 and "klucz dostępu" not in r.stdout + r.stderr
    assert "próbuję jeszcze raz" in r.stdout + r.stderr


@pytest.mark.linux_only
def test_repo_sync_access_denied_no_retry_and_clear_error(tmp_path):
    """Odmowa dostępu: bez ponawiania; bez terminala nie pytamy o klucz, tylko kończymy z treścią błędu gita."""
    blad = "fatal: could not read Username for 'https://github.com': terminal prompts disabled\n"
    r, log = _repo_sync(tmp_path, [blad, blad, blad])
    assert r.returncode == 1 and "KONIEC" not in r.stdout
    assert log.count(" fetch ") == 1
    assert "terminal prompts disabled" in r.stderr
