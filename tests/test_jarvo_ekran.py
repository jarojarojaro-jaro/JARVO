"""jarvo-ekran (infra/bin): zrzut albo nagranie ekranu lokalnie i zdalnie po SSH jednym poleceniem (12.12)."""
from __future__ import annotations

import importlib.machinery
import importlib.util
import os
import subprocess
import sys
from pathlib import Path

import pytest

from skrypty_cli import program_floty

PROGRAM = program_floty("jarvo-ekran")
POSIX_TYLKO = pytest.mark.skipif(os.name == "nt", reason="atrapy ssh/scp/ffmpeg/screencapture jako skrypty sh")
# ścieżka lokalnego Linuksa (ffmpeg x11grab) w osobnym procesie: na macOS skrypt woła prawdziwy screencapture
LINUX_TYLKO = pytest.mark.skipif(not sys.platform.startswith("linux"), reason="lokalny ekran Linuksa (x11grab)")


def _zapisz_skrypt(sciezka: Path, tresc: str) -> None:
    sciezka.write_text(tresc, encoding="utf-8", newline="\n")
    sciezka.chmod(0o755)


def _uruchom(bin_dir: Path, *argv: str, extra_env: dict[str, str] | None = None) -> subprocess.CompletedProcess:
    env = {k: v for k, v in os.environ.items() if k not in ("DISPLAY", "JARVO_ROOT", "JARVO_DATA_DIR")}
    env["PATH"] = str(bin_dir) + os.pathsep + "/usr/bin:/bin"
    if extra_env:
        env.update(extra_env)
    return subprocess.run(
        [PROGRAM, *argv],
        capture_output=True, text=True, encoding="utf-8", errors="replace",
        env=env, timeout=60,
    )


@LINUX_TYLKO
def test_linux_nagranie_i_zrzut_z_atrapa_ffmpeg(tmp_path):
    bin_dir = tmp_path / "bin"
    bin_dir.mkdir()
    log = tmp_path / "ffmpeg.log"
    _zapisz_skrypt(
        bin_dir / "ffmpeg",
        f'#!/bin/sh\n'
        f'printf "DISPLAY=%s | %s\\n" "$DISPLAY" "$*" >> "{log}"\n'
        f'last=""\n'
        f'for a in "$@"; do last="$a"; done\n'
        f'printf "FAKEVIDEO" > "$last"\n',
    )
    cel_mp4 = tmp_path / "wynik" / "nagranie.mp4"
    r = _uruchom(bin_dir, "--display", ":99", "--czas", "5", "-o", str(cel_mp4))
    assert r.returncode == 0, r.stderr
    assert r.stdout.strip() == f"MEDIA:{cel_mp4.resolve()}"
    assert cel_mp4.read_bytes() == b"FAKEVIDEO"
    wpis = log.read_text(encoding="utf-8").splitlines()[-1]
    assert "DISPLAY=:99" in wpis and "-f x11grab" in wpis and "-i :99" in wpis and "-t 5" in wpis

    cel_png = tmp_path / "zrzut.png"
    r2 = _uruchom(bin_dir, "--display", ":99", "-o", str(cel_png))
    assert r2.returncode == 0, r2.stderr
    assert r2.stdout.strip() == f"MEDIA:{cel_png.resolve()}"
    wpis2 = log.read_text(encoding="utf-8").splitlines()[-1]
    assert "-f x11grab" in wpis2 and "-frames:v 1" in wpis2


@POSIX_TYLKO
def test_zdalny_ssh_macos_i_w_trakcie(tmp_path):
    """Zdalny macOS przez --ssh: wykrycie uname -s=Darwin, screencapture -x -V 10, --w-trakcie, scp i sprzątanie."""
    bin_dir = tmp_path / "bin"
    bin_dir.mkdir()
    zdalny_kat = tmp_path / "remote_fs"
    zdalny_kat.mkdir()
    log = tmp_path / "ssh.log"
    flaga_akcji = tmp_path / "akcja.ok"
    _zapisz_skrypt(
        bin_dir / "ssh",
        f'#!/bin/sh\n'
        f'printf "SSH: %s\\n" "$*" >> "{log}"\n'
        f'cmd=""\n'
        f'for a in "$@"; do cmd="$a"; done\n'
        f'if [ "$cmd" = "uname -s" ]; then\n'
        f'  echo "Darwin"\n'
        f'  exit 0\n'
        f'fi\n'
        f'case "$cmd" in\n'
        f'  screencapture*)\n'
        f'    sleep 0.4\n'
        f'    p=$(printf "%s" "$cmd" | awk \'{{print $NF}}\' | tr -d "\'")\n'
        f'    printf "MACMOV" > "{zdalny_kat}/$(basename "$p")"\n'
        f'    exit 0\n'
        f'    ;;\n'
        f'  rm\\ -f*)\n'
        f'    p=$(printf "%s" "$cmd" | awk \'{{print $NF}}\' | tr -d "\'")\n'
        f'    rm -f "{zdalny_kat}/$(basename "$p")"\n'
        f'    exit 0\n'
        f'    ;;\n'
        f'esac\n'
        f'exit 1\n',
    )
    _zapisz_skrypt(
        bin_dir / "scp",
        f'#!/bin/sh\n'
        f'printf "SCP: %s\\n" "$*" >> "{log}"\n'
        f'src=""; dst=""\n'
        f'for a in "$@"; do src="$dst"; dst="$a"; done\n'
        f'base=$(basename "${{src#*:}}")\n'
        f'cp "{zdalny_kat}/$base" "$dst"\n',
    )
    cel = tmp_path / "mac.mov"
    r = _uruchom(
        bin_dir,
        "--ssh", "jaro@100.82.234.54",
        "--czas", "10",
        "--opoznienie", "0.05",
        "--w-trakcie", f'printf "DONE" > "{flaga_akcji}"',
        "-o", str(cel),
    )
    assert r.returncode == 0, r.stderr
    assert r.stdout.strip() == f"MEDIA:{cel.resolve()}"
    assert cel.read_bytes() == b"MACMOV"
    assert flaga_akcji.read_text(encoding="utf-8") == "DONE"
    linie = log.read_text(encoding="utf-8").splitlines()
    assert any("jaro@100.82.234.54" in l and "screencapture -x -V 10 /tmp/jarvo-ekran-" in l for l in linie)
    assert any(l.startswith("SCP:") and "jaro@100.82.234.54:/tmp/jarvo-ekran-" in l for l in linie)
    assert any("rm -f /tmp/jarvo-ekran-" in l for l in linie)
    assert list(zdalny_kat.iterdir()) == []              # zdalny plik tymczasowy posprzątany


@POSIX_TYLKO
def test_zdalny_ssh_linux_ffmpeg(tmp_path):
    """Zdalny Linux przez --ssh: uname -s=Linux, ffmpeg x11grab, scp i sprzątanie."""
    bin_dir = tmp_path / "bin"
    bin_dir.mkdir()
    zdalny_kat = tmp_path / "remote_fs"
    zdalny_kat.mkdir()
    log = tmp_path / "ssh_lin.log"
    _zapisz_skrypt(
        bin_dir / "ssh",
        f'#!/bin/sh\n'
        f'printf "SSH: %s\\n" "$*" >> "{log}"\n'
        f'cmd=""\n'
        f'for a in "$@"; do cmd="$a"; done\n'
        f'if [ "$cmd" = "uname -s" ]; then echo "Linux"; exit 0; fi\n'
        f'case "$cmd" in\n'
        f'  *ffmpeg*)\n'
        f'    p=$(printf "%s" "$cmd" | awk \'{{print $NF}}\' | tr -d "\'")\n'
        f'    printf "LINMP4" > "{zdalny_kat}/$(basename "$p")"\n'
        f'    exit 0\n'
        f'    ;;\n'
        f'  rm\\ -f*)\n'
        f'    p=$(printf "%s" "$cmd" | awk \'{{print $NF}}\' | tr -d "\'")\n'
        f'    rm -f "{zdalny_kat}/$(basename "$p")"\n'
        f'    exit 0\n'
        f'    ;;\n'
        f'esac\n'
        f'exit 1\n',
    )
    _zapisz_skrypt(
        bin_dir / "scp",
        f'#!/bin/sh\n'
        f'src=""; dst=""\n'
        f'for a in "$@"; do src="$dst"; dst="$a"; done\n'
        f'cp "{zdalny_kat}/$(basename "${{src#*:}}")" "$dst"\n',
    )
    cel = tmp_path / "serwer.mp4"
    r = _uruchom(bin_dir, "--ssh", "jaro@serwer", "--czas", "3", "--display", ":0", "-o", str(cel))
    assert r.returncode == 0, r.stderr
    assert r.stdout.strip() == f"MEDIA:{cel.resolve()}"
    assert cel.read_bytes() == b"LINMP4"
    tekst_logu = log.read_text(encoding="utf-8")
    assert "x11grab" in tekst_logu and "-t 3" in tekst_logu


@POSIX_TYLKO
def test_bledy_walidacji_rozszerzen_i_czasu(tmp_path):
    r1 = _uruchom(tmp_path, "-o", str(tmp_path / "film.mp4"))              # bez --czas a .mp4
    assert r1.returncode == 1 and ".png" in r1.stderr
    r2 = _uruchom(tmp_path, "--czas", "5", "-o", str(tmp_path / "z.png"))  # z --czas a .png
    assert r2.returncode == 1 and ".mp4" in r2.stderr
    r3 = _uruchom(tmp_path, "--czas", "999", "-o", str(tmp_path / "x.mp4"))
    assert r3.returncode == 1 and "300" in r3.stderr


