"""Lekki stos pod VPS 8 GB: jarvo-stt (napisy), budżet RAM compose, higiena obrazu."""

from __future__ import annotations

import importlib.machinery
import importlib.util
import json
import os
import re
import subprocess
import sys
import threading
from pathlib import Path
from types import SimpleNamespace

import pytest
import yaml

import fleetlib as fl
import merge_host_config
from conftest import REPO, load_script


def load_stt():
    loader = importlib.machinery.SourceFileLoader("jarvo_stt", str(REPO / "infra" / "bin" / "jarvo-stt"))
    spec = importlib.util.spec_from_loader("jarvo_stt", loader)
    module = importlib.util.module_from_spec(spec)
    sys.modules["jarvo_stt"] = module
    loader.exec_module(module)
    return module


# ------------------------------------------------------------------ jarvo-stt

def seg(start, end, tokens, stamps):
    return SimpleNamespace(start=start, end=end, text="".join(tokens).strip(), tokens=tokens, timestamps=stamps)


def test_stt_words_use_absolute_time_and_join_subword_tokens():
    stt = load_stt()
    s = seg(10.0, 12.0, [" Dzie", "ń", " dob", "ry", "."], [0.0, 0.2, 0.5, 0.7, 0.9])
    assert stt.words(s) == [(10.0, 10.5, "Dzień"), (10.5, 12.0, "dobry.")]


def test_stt_srt_lines_respect_max_chars_and_segments():
    stt = load_stt()
    a = seg(0.0, 3.0, [" Proszę", " przygotować", " raport", " o", " konkurencji"], [0.0, 0.5, 1.2, 1.8, 2.0])
    b = seg(5.0, 6.0, [" Dzięki"], [0.1])
    lines = stt.srt_lines([a, b], max_chars=20)
    assert [t for _, _, t in lines] == ["Proszę przygotować", "raport o konkurencji", "Dzięki"]
    assert all(len(t) <= 20 for _, _, t in lines)
    assert lines[1][0] == pytest.approx(1.2) and lines[2][0] == pytest.approx(5.1)   # linie nie przeskakują segmentów


def test_stt_spoken_words_keep_pauses_inside_segment():
    stt = load_stt()
    # "Dzień" o 10.0, potem 1,5 s ciszy i "dobry" o 11.5: koniec "Dzień" nie może sięgać 11.5
    s = seg(10.0, 12.5, [" Dzie", "ń", " dob", "ry"], [0.0, 0.2, 1.5, 1.7])
    (a0, b0, w0), (a1, b1, w1) = stt.spoken(s)
    assert (w0, w1) == ("Dzień", "dobry") and a0 == 10.0 and a1 == 11.5
    assert b0 < 10.8 and b1 <= 12.5


def test_stt_segment_without_tokens_and_time_format():
    stt = load_stt()
    s = SimpleNamespace(start=1.0, end=2.5, text=" Tak. ", tokens=None, timestamps=None)
    assert stt.words(s) == [(1.0, 2.5, "Tak.")]
    assert stt.srt_time(3723.4567) == "01:02:03,457"


def test_stt_command_template_matches_build(tmp_path, monkeypatch):
    import build
    tpl = f"jarvo-stt {build.STT_ARGUMENTY}"
    assert "{input_path}" in tpl and "{output_dir}" in tpl
    # szablon po podstawieniu przez Hermesa musi przejść przez argparse jarvo-stt (brak pliku → kod 2, bez modelu)
    stt = load_stt()
    monkeypatch.setattr(stt, "load", lambda: pytest.fail("model nie powinien się ładować"))
    argv = tpl.format(input_path=str(tmp_path / "brak.ogg"), output_dir=str(tmp_path), language="pl",
                      model="base").split()[1:]
    assert stt.main(argv) == 2


def test_stt_jedna_transkrypcja_naraz(tmp_path):
    """Druga transkrypcja czeka na koniec pierwszej (RAM): blokada pliku fcntl na Linuksie i macOS, msvcrt na Windows."""
    stt = load_stt()
    zamek = tmp_path / "jarvo-stt.lock"
    kolejnosc: list[str] = []

    def druga():
        with stt.jedna_naraz(zamek):
            kolejnosc.append("druga")

    with stt.jedna_naraz(zamek):
        w = threading.Thread(target=druga)
        w.start()
        w.join(0.5)                       # bez blokady druga weszłaby od razu
        kolejnosc.append("pierwsza")
    w.join(30)
    assert kolejnosc == ["pierwsza", "druga"]
    with stt.jedna_naraz(zamek):          # zwolniona po wyjściu: kolejna wchodzi od razu
        pass


@pytest.mark.windows_only
def test_stt_blokada_czeka_dluzej_niz_proby_msvcrt(tmp_path, monkeypatch):
    """msvcrt.LK_LOCK poddaje się po ok. 10 s (EDEADLOCK): blokada czeka dalej, zamiast ruszać drugą transkrypcję;
    inny błąd nie jest czekaniem."""
    import errno
    import msvcrt
    stt = load_stt()
    prawdziwe, proby = msvcrt.locking, []

    def locking(fd, tryb, n, blad=errno.EDEADLK):
        if tryb == msvcrt.LK_LOCK and len(proby) < 2:
            proby.append(tryb)
            raise OSError(blad, "zajęte")
        return prawdziwe(fd, tryb, n)

    monkeypatch.setattr(msvcrt, "locking", locking)
    with stt.jedna_naraz(tmp_path / "jarvo-stt.lock"):
        assert len(proby) == 2
    proby.clear()
    monkeypatch.setattr(msvcrt, "locking", lambda fd, tryb, n: locking(fd, tryb, n, blad=errno.EBADF))
    with pytest.raises(OSError):
        with stt.jedna_naraz(tmp_path / "jarvo-stt.lock"):
            pass


def test_stt_blokada_wspolna_dla_wszystkich_wywolan(monkeypatch):
    """Ten sam plik blokady bez względu na TMPDIR wołającego: /tmp jak w obrazie, na Windows katalog tymczasowy."""
    import tempfile
    monkeypatch.delenv("JARVO_STT_LOCK", raising=False)
    monkeypatch.setenv("TMPDIR", "/gdzie/indziej")
    stt = load_stt()
    if os.name == "nt":
        assert stt.LOCK == Path(tempfile.gettempdir()) / "jarvo-stt.lock"
    else:
        assert stt.LOCK == Path("/tmp/jarvo-stt.lock")


def test_stt_wyjscie_w_utf8_takze_bez_trybu_utf8(tmp_path):
    """Komunikat z polską nazwą pliku dochodzi w UTF-8 także bez PYTHONUTF8: na Windows potok dostaje wtedy stronę
    kodową ANSI (cp1250), a Hermes, HQ i napisy czytają wyjście jako UTF-8."""
    env = {**os.environ, "PYTHONUTF8": "0"}
    env.pop("PYTHONIOENCODING", None)
    r = subprocess.run([sys.executable, str(REPO / "infra" / "bin" / "jarvo-stt"),
                        str(tmp_path / "nagranie_październik.ogg")], capture_output=True, env=env, timeout=60)
    assert r.returncode == 2
    blad = r.stderr.decode("utf-8")
    assert "Brak pliku" in blad and "nagranie_październik.ogg" in blad


# ------------------------------------------------------------------ pakiety narzędzi

def test_camoufox_python_pin():
    """Zapasowa przeglądarka: zgodny pin camoufox i playwright w requirements-tools.txt."""
    tools = (REPO / "infra" / "python" / "requirements-tools.txt").read_text(encoding="utf-8")
    assert re.search(r"^camoufox==[\d.]+$", tools, re.M) and re.search(r"^playwright==1\.(\d+)\.\d+$", tools, re.M)
    assert int(re.search(r"^playwright==1\.(\d+)", tools, re.M).group(1)) < 63   # camoufox 0.5.6: playwright < 1.63
    assert "faster-whisper" not in tools and "onnx-asr" in tools


def test_manimgx_pinned_by_hash():
    """ManimGX: każda paczka z wersją i sha256 w requirements-manimgx.txt, bez Manim CE."""
    lock = (REPO / "infra" / "python" / "requirements-manimgx.txt").read_text(encoding="utf-8")
    pins = re.findall(r"^([a-z0-9-]+)==(\S+)(?: ;[^\\]*)? \\\n((?:    --hash=sha256:[0-9a-f]{64}(?: \\)?\n)+)", lock, re.M)
    names = {n for n, _v, _h in pins}
    assert len(pins) == len(re.findall(r"^[a-z0-9-]+==", lock, re.M))       # każda paczka ma sumy
    assert {"manimgx", "manimgx-fonts", "manimgx-fonts-cjk", "numpy", "pillow"} <= names
    assert ("manimgx", "0.1.1") in {(n, v) for n, v, _h in pins}
    assert "1afbccb6f5f27fa8e2ce27eb2c46d364afbbd559f35ae93d10b06f4f2db747a7" in lock   # manylinux_2_28 x86_64
    assert "26ecbdbaf99d35aa62e4a363fc64689c8b40383cc98b6e31bbfac05bdb74957c" in lock   # manylinux_2_28 aarch64
    optional = (REPO / "infra" / "python" / "requirements-optional.txt").read_text(encoding="utf-8")
    assert not re.search(r"^manim==", optional, re.M)
    wrapper = REPO / "infra" / "bin" / "manimgx"
    assert os.access(wrapper, os.X_OK)
    tb = yaml.safe_load((REPO / "profiles" / "jarvo-wideo" / "toolbox.yaml").read_text(encoding="utf-8"))
    mg = next(t for t in tb["tools"] if t["name"] == "manimgx")
    assert mg["optional"] is True and mg["version"] == "0.1.1" and mg["healthcheck"] == "manimgx --version"


def test_node_tools_drop_heavy_packages_and_share_chromium():
    import json
    pkg = json.loads((REPO / "infra" / "node" / "package.json").read_text(encoding="utf-8"))
    deps = pkg["dependencies"]
    assert "@unlighthouse/cli" not in deps and "critical" not in deps and "agent-browser" not in deps
    assert pkg["overrides"]["dembrandt"]["playwright-core"] == "$playwright-core"


# ------------------------------------------------------------------ konfiguracja

def test_profiles_use_local_chrome_and_local_stt():
    for agent in ["jarvo", "jarvo-sherlock", "jarvo-web", "jarvo-studio", "jarvo-wideo"]:
        cfg = yaml.safe_load((REPO / "profiles" / agent / "config.yaml").read_text(encoding="utf-8"))
        assert cfg["browser"]["engine"] == "auto", agent
        assert "backend" not in cfg["browser"], agent
        assert cfg["stt"]["provider"] == "local_command", agent
        assert cfg["delegation"]["max_concurrent_children"] <= 3, agent
    host = yaml.safe_load((REPO / "profiles" / "_host" / "config.yaml").read_text(encoding="utf-8"))
    assert 1 <= host["kanban"]["max_in_progress"] <= 3
    assert host["kanban"]["max_in_progress_per_profile"] <= host["kanban"]["max_in_progress"]
    assert host["stt"]["provider"] == "local_command"


def test_merge_host_config_carries_stt_and_kanban_caps(tmp_path):
    fleet_cfg = tmp_path / "flota.yaml"
    target = tmp_path / "config.yaml"
    fleet_cfg.write_text(fl.dump_yaml({
        "kanban": {"max_in_progress": 3, "max_in_progress_per_profile": 2},
        "stt": {"provider": "local_command", "language": "pl"},
    }), encoding="utf-8")
    target.write_text(fl.dump_yaml({
        "kanban": {"dispatch_in_gateway": True},
        "stt": {"enabled": True, "provider": "local", "local": {"model": "base"}},
    }), encoding="utf-8")
    merge_host_config.main([str(fleet_cfg), str(target)])
    out = fl.load_yaml(target)
    assert out["kanban"] == {"dispatch_in_gateway": True, "max_in_progress": 3, "max_in_progress_per_profile": 2}
    assert out["stt"]["provider"] == "local_command" and out["stt"]["enabled"] is True
