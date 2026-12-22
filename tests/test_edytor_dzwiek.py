"""Dźwięk w edytorze HQ: narastanie i wyciszanie (fadeIn / fadeOut) klipu i audio oraz pasy audio na osi.
Podgląd (43-dzwiek.js zanikGain) i eksport (afade curve=tri w edytor.build_command) mają tę samą głośność; test mierzy ją
w prawdziwym pliku z ffmpeg. Wideograf: projekt.py dodaj-audio --narastanie/--wyciszanie i dzwiek."""

from __future__ import annotations

import json
import math
import re
import shutil
import struct
import subprocess
from pathlib import Path

import pytest

from conftest import REPO, load_script

JS = (REPO / "hq" / "web" / "src" / "43-dzwiek.js").read_text(encoding="utf-8")
HAS_NODE = bool(shutil.which("node"))
HAS_FF = bool(shutil.which("ffmpeg") and shutil.which("ffprobe"))


def node(prog: str):
    r = subprocess.run(["node", "-e", JS + "\n" + prog], capture_output=True, text=True)
    assert r.returncode == 0, r.stderr
    return json.loads(r.stdout)


@pytest.mark.skipif(not HAS_NODE, reason="brak node")
def test_zanik_i_pasy_w_podgladzie():
    w = node("""console.log(JSON.stringify({
      g: [[-0.1, 4, 1, 0], [0, 4, 1, 0], [0.25, 4, 1, 0], [2, 4, 1, 2], [3.5, 4, 1, 2], [4.2, 4, 0, 1], [4.2, 4, 0, 0], [1, 4, 30, 0]]
        .map(([r, d, fi, fo]) => +zanikGain(r, d, fi, fo).toFixed(4)),
      max: [zanikMax(4), zanikMax(40)],
      pasy: pasyAudio([{ id: 'm', start: 0, in: 0, out: 10 }, { id: 'l', start: 2, in: 0, out: 3 }, { id: 'e1', start: 3, in: 0, out: 1 },
                       { id: 'e2', start: 5, in: 0, out: 1 }, { id: 'e3', start: 10, in: 0, out: 1 }]),
      pusto: pasyAudio([]) }));""")
    # przed narastaniem cisza, w połowie narastania 0,25, bez zaniku pełna głośność; zanik najwyżej połowa elementu
    assert w["g"] == [0, 0, 0.25, 1, 0.25, 0, 1, 0.5]
    assert w["max"] == [2, 10]
    assert w["pasy"] == {"pas": {"m": 0, "l": 1, "e1": 2, "e2": 1, "e3": 0}, "n": 3}
    assert w["pusto"] == {"pas": {}, "n": 1}


def _rms(film: Path, okna: list[tuple[float, float]]) -> list[float]:
    raw = subprocess.run(["ffmpeg", "-loglevel", "error", "-i", str(film), "-map", "0:a", "-ac", "1", "-ar", "8000", "-f", "f32le", "-"],
                         capture_output=True, check=True).stdout
    x = struct.unpack(f"<{len(raw) // 4}f", raw)
    return [math.sqrt(sum(v * v for v in x[int(a * 8000):int(b * 8000)]) / max(1, int(b * 8000) - int(a * 8000))) for a, b in okna]


def _muzyka_db(film: Path, okno: float = 0.05) -> list[float]:
    """Poziom muzyki (sinus 200 Hz pod mową w paśmie 1–3 kHz) co `okno` s, w dB."""
    raw = subprocess.run(["ffmpeg", "-loglevel", "error", "-i", str(film), "-map", "0:a", "-af", "lowpass=f=400,lowpass=f=400",
                          "-ac", "1", "-ar", "8000", "-f", "f32le", "-"], capture_output=True, check=True).stdout
    x = struct.unpack(f"<{len(raw) // 4}f", raw)
    n = int(okno * 8000)
    return [10 * math.log10(max(1e-12, sum(v * v for v in x[i:i + n]) / n)) for i in range(0, len(x) - n + 1, n)]


MOWA_ODCINKI = ((0.5, 3.0), (6.0, 8.0), (8.6, 9.6))   # mowa w klipie testowym: długa pauza 3–6 s, krótka 8,0–8,6 s


def _mowa_i_muzyka(tmp_path: Path) -> tuple[str, str]:
    """Klip 10 s z mową (szum w paśmie 1–3 kHz w sylabach co 0,2 s, MOWA_ODCINKI) i muzyka 12 s (sinus 200 Hz)."""
    mowa = "+".join(f"between(t,{a},{b})" for a, b in MOWA_ODCINKI)
    subprocess.run(["ffmpeg", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "color=black:s=64x64:d=10:r=25",
                    "-f", "lavfi", "-i", f"anoisesrc=r=48000:a=0.3:d=10,bandpass=f=1500:width_type=h:w=1500,"
                                      f"volume='({mowa})*gt(sin(2*PI*5*t),-0.6)':eval=frame",
                    "-shortest", "-c:a", "pcm_s16le", str(tmp_path / "v.mov")], check=True)
    subprocess.run(["ffmpeg", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "sine=f=200:d=12", "-ac", "2",
                    str(tmp_path / "muzyka-spokojna.wav")], check=True)
    return str(tmp_path / "v.mov"), str(tmp_path / "muzyka-spokojna.wav")


def _srednia(db: list[float], a: float, b: float) -> float:
    return sum(db[int(a / 0.05):int(b / 0.05)]) / (int(b / 0.05) - int(a / 0.05))


def _jarvo_stt():
    import importlib.machinery
    import importlib.util
    loader = importlib.machinery.SourceFileLoader("jarvo_stt_mowa_test", str(REPO / "infra" / "bin" / "jarvo-stt"))
    spec = importlib.util.spec_from_loader("jarvo_stt_mowa_test", loader)
    mod = importlib.util.module_from_spec(spec)
    loader.exec_module(mod)
    return mod


