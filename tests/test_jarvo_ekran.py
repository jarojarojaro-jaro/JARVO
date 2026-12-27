"""Program floty z próbnej instalacji znajduje atrapę ffmpeg przez PATH."""
import os
import subprocess

import pytest

import atrapy
from skrypty_cli import program_floty


@pytest.mark.linux_only
def test_linux_nagranie_i_zrzut_z_atrapa_ffmpeg(tmp_path):
    katalog = tmp_path / "narzędzia próbne"
    atrapy.program(katalog, "ffmpeg", """import sys
from pathlib import Path
Path(sys.argv[-1]).write_bytes(b'FAKEVIDEO')
""")
    env = {**os.environ, "PATH": atrapy.sciezka(katalog, reszta=False)}
    program = program_floty("jarvo-ekran")
    for nazwa, opcje in [("nagranie.mp4", ["--czas", "5"]), ("zrzut.png", [])]:
        cel = tmp_path / nazwa
        r = subprocess.run([program, "--display", ":99", *opcje, "-o", cel], env=env,
                           capture_output=True, encoding="utf-8", timeout=60)
        assert r.returncode == 0, r.stderr
        assert r.stdout.strip() == f"MEDIA:{cel.resolve()}"
        assert cel.read_bytes() == b"FAKEVIDEO"
