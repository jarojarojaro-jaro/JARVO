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

ed = load_script("hq/plugin/edytor.py", "jarvo_edytor_dzwiek_test")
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


def test_normalize_zanik_w_granicach(tmp_path):
    for n in ("a.mp4", "m.mp3"):
        (tmp_path / n).write_bytes(b"x")
    p = ed.normalize({"clips": [{"src": str(tmp_path / "a.mp4"), "in": 0, "out": 4, "speed": 2, "fadeIn": 5, "fadeOut": 0.5},
                                {"src": str(tmp_path / "a.mp4"), "in": 0, "out": 4}],
                      "audio": [{"src": str(tmp_path / "m.mp3"), "start": 3, "in": 0, "out": 60, "fadeIn": 1, "fadeOut": 20}]},
                     lambda s: Path(s) if Path(s).is_file() else None)
    a, b = p["clips"]
    assert (a["fade_in"], a["fade_out"]) == (1.0, 0.5)              # klip 2 s na osi: narastanie najwyżej 1 s
    assert "fade_in" not in b
    m = p["audio"][0]
    assert m["out"] == 3.0 and (m["fade_in"], m["fade_out"]) == (1.0, 1.5)   # muzyka ucięta do końca filmu (6 s)
    cmd = " ".join(ed.build_command(p, {str(tmp_path / "a.mp4"): True}, [], tmp_path / "o.mp4"))
    assert "afade=t=in:st=0:d=1:curve=tri,afade=t=out:st=1.5:d=0.5:curve=tri[a0]" in cmd
    assert "afade=t=in:st=0:d=1:curve=tri,afade=t=out:st=1.5:d=1.5:curve=tri,adelay=3000|3000[m0]" in cmd
    assert len(ed.normalize({"clips": [{"src": str(tmp_path / "a.mp4")}], "audio": [{"src": str(tmp_path / "m.mp3"), "out": 1}] * 80},
                            lambda s: Path(s) if Path(s).is_file() else None)["audio"]) == ed.MAX_AUDIO == 64


def test_ciche_ciecia_w_poleceniu(tmp_path):
    """Twarde cięcie dostaje 25 ms wyciszenia; przejście (acrossfade) i zanik użytkownika zostają bez zmian."""
    for n in ("a.mp4", "m.mp3"):
        (tmp_path / n).write_bytes(b"x")
    a = str(tmp_path / "a.mp4")
    p = ed.normalize({"clips": [{"src": a, "in": 0, "out": 2}, {"src": a, "in": 3, "out": 5, "transition": {"type": "fade", "dur": 0.5}},
                                {"src": a, "in": 6, "out": 7, "fadeOut": 0.3}],
                      "audio": [{"src": str(tmp_path / "m.mp3"), "start": 0, "in": 0, "out": 1},
                                {"src": str(tmp_path / "m.mp3"), "start": 1, "in": 2.5, "out": 3.5}]},
                     lambda s: Path(s) if Path(s).is_file() else None)
    cmd = " ".join(ed.build_command(p, {a: True}, [], tmp_path / "o.mp4"))
    assert "afade=t=in:st=0:d=0.025:curve=tri,afade=t=out:st=1.975:d=0.025:curve=tri[a0]" in cmd
    # klip przed przejściem: wyciszenie tylko na wejściu, wyjście robi acrossfade
    assert "afade=t=in:st=0:d=0.025:curve=tri[a1]" in cmd
    # klip po przejściu: wejście w acrossfade, wyjście = zanik użytkownika (0,3 s), a nie 25 ms
    a2 = cmd.split("[a1]")[1].split("[a2]")[0]
    assert a2.endswith("asetpts=PTS-STARTPTS,afade=t=out:st=" + a2.split("afade=t=out:st=")[1]) and a2.endswith(":d=0.3:curve=tri")
    assert "afade=t=in" not in a2
    # efekt od początku pliku zachowuje atak, efekt przycięty od środka dostaje wyciszenie na obu końcach
    assert "aformat=sample_fmts=fltp:channel_layouts=stereo,afade=t=out:st=0.975:d=0.025:curve=tri,adelay=0|0[m0]" in cmd
    assert "afade=t=in:st=0:d=0.025:curve=tri,afade=t=out:st=0.975:d=0.025:curve=tri,adelay=1000|1000[m1]" in cmd


def test_podzial_bez_wyciszenia(tmp_path):
    """Klip tylko podzielony (np. pod przybliżenie drugiej części) gra dalej ten sam dźwięk: bez dziury 2×25 ms
    w środku słowa. Prawdziwe cięcie dalej dostaje wyciszenie, tak samo podzielone audio na osi."""
    for n in ("a.mp4", "m.mp3"):
        (tmp_path / n).write_bytes(b"x")
    a, m = str(tmp_path / "a.mp4"), str(tmp_path / "m.mp3")
    p = ed.normalize({"clips": [{"src": a, "in": 0, "out": 2}, {"src": a, "in": 2, "out": 4, "zoom": 1.15, "fit": "cover"},
                                {"src": a, "in": 5, "out": 6}],
                      "audio": [{"src": m, "start": 0, "in": 1, "out": 3}, {"src": m, "start": 2, "in": 3, "out": 4}]},
                     lambda s: Path(s) if Path(s).is_file() else None)
    cmd = " ".join(ed.build_command(p, {a: True}, [], tmp_path / "o.mp4"))
    a0 = cmd.split("[a0]")[0].rsplit("[0:a]", 1)[1]
    a1 = cmd.split("[a1]")[0].rsplit("[1:a]", 1)[1]
    assert "afade=t=in:st=0:d=0.025" in a0 and "afade=t=out" not in a0          # podział: bez wyciszenia na styku
    assert "afade=t=in" not in a1 and "afade=t=out:st=1.975:d=0.025" in a1      # dalej prawdziwe cięcie (4 → 5 s)
    assert "afade=t=in:st=0:d=0.025:curve=tri,adelay=0|0[m0]" in cmd           # audio: tylko wejście (od środka pliku)
    assert "afade=t=out:st=0.975:d=0.025:curve=tri,adelay=2000|2000[m1]" in cmd   # ciąg dalszy: tylko wyjście
    assert not ed.ciagly(p["clips"][1], p["clips"][2])
    p["clips"][1]["volume"] = 0.5                                                # inna głośność = skok, wyciszenie wraca
    assert not ed.ciagly(p["clips"][0], p["clips"][1])


@pytest.mark.skipif(not HAS_FF, reason="brak ffmpeg")
def test_ciecie_bez_kliku(tmp_path):
    """Dwa kawałki tej samej fali w różnych fazach (szczyt → zero): bez wyciszenia na styku jest skok fali (klik),
    z nim fala gaśnie do zera i rośnie od zera. Dźwięk w PCM, żeby kodek nie wygładzał skoku."""
    subprocess.run(["ffmpeg", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "color=black:s=64x64:d=3:r=25",
                    "-f", "lavfi", "-i", "aevalsrc=0.8*sin(2*PI*440*t):s=48000:c=stereo:d=3", "-shortest",
                    "-c:a", "pcm_s16le", str(tmp_path / "v.mov")], check=True)
    src = str(tmp_path / "v.mov")
    koniec = 440.25 / 440                                # szczyt sinusa; drugi klip zaczyna się w zerze (1,5 s)
    p = ed.normalize({"canvas": {"w": 64, "h": 64, "fps": 25},
                      "clips": [{"src": src, "in": 0.2, "out": koniec}, {"src": src, "in": 1.5, "out": 2.4}]},
                     lambda s: Path(s) if Path(s).is_file() else None)

    def skok(bez_wyciszenia: bool) -> float:
        out = tmp_path / "o.mov"
        cmd = ["pcm_s16le" if x == "aac" else x for x in ed.build_command(p, {src: True}, [], out)]
        if bez_wyciszenia:
            cmd = [re.sub(r",afade=t=(in|out):st=[0-9.]+:d=0\.025:curve=tri", "", x) for x in cmd]
        r = subprocess.run(cmd, capture_output=True, text=True)
        assert r.returncode == 0, r.stderr[-1500:]
        raw = subprocess.run(["ffmpeg", "-loglevel", "error", "-i", str(out), "-map", "0:a", "-ac", "1", "-f", "f32le", "-"],
                             capture_output=True, check=True).stdout
        x = struct.unpack(f"<{len(raw) // 4}f", raw)
        k = round((koniec - 0.2) * 48000)               # styk klipów na osi
        return max(abs(x[i + 1] - x[i]) for i in range(k - 400, k + 400))

    assert skok(True) > 0.5                              # bez wyciszenia: fala skacze o ~0,8 na styku = klik
    assert skok(False) < 0.08                            # z wyciszeniem: najwyżej zwykły krok sinusa 440 Hz (≈ 0,046)


def _rms(film: Path, okna: list[tuple[float, float]]) -> list[float]:
    raw = subprocess.run(["ffmpeg", "-loglevel", "error", "-i", str(film), "-map", "0:a", "-ac", "1", "-ar", "8000", "-f", "f32le", "-"],
                         capture_output=True, check=True).stdout
    x = struct.unpack(f"<{len(raw) // 4}f", raw)
    return [math.sqrt(sum(v * v for v in x[int(a * 8000):int(b * 8000)]) / max(1, int(b * 8000) - int(a * 8000))) for a, b in okna]


@pytest.mark.skipif(not (HAS_FF and HAS_NODE), reason="brak ffmpeg albo node")
def test_eksport_ma_te_sama_glosnosc_co_podglad(tmp_path):
    """Muzyka 4 s z narastaniem 1 s i wyciszaniem 2 s pod wyciszonym klipem: głośność w pliku = zanikGain z podglądu."""
    subprocess.run(["ffmpeg", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "color=black:s=64x64:d=4:r=25",
                    "-f", "lavfi", "-i", "anullsrc=r=48000:cl=stereo", "-t", "4", "-shortest", str(tmp_path / "v.mp4")], check=True)
    subprocess.run(["ffmpeg", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "sine=f=500:d=6", "-ac", "2", str(tmp_path / "m.wav")], check=True)
    p = ed.normalize({"canvas": {"w": 64, "h": 64, "fps": 25}, "clips": [{"src": str(tmp_path / "v.mp4"), "in": 0, "out": 4, "muted": True}],
                      "audio": [{"src": str(tmp_path / "m.wav"), "start": 0, "in": 0, "out": 6, "volume": 0.5, "fadeIn": 1, "fadeOut": 2}]},
                     lambda s: Path(s) if Path(s).is_file() else None)
    out = tmp_path / "o.mp4"
    r = subprocess.run(ed.build_command(p, {}, [], out), capture_output=True, text=True)
    assert r.returncode == 0, r.stderr[-1500:]
    chwile = [0.25, 0.5, 0.75, 1.5, 2.5, 3.0, 3.5]
    okna = [(t - 0.02, t + 0.02) for t in chwile]
    pelna = _rms(out, [(1.2, 1.8)])[0]
    zmierzone = [x / pelna for x in _rms(out, okna)]
    oczekiwane = node(f"console.log(JSON.stringify({json.dumps(chwile)}.map((t) => zanikGain(t, 4, 1, 2))))")
    assert pelna == pytest.approx(0.125 * 0.5 / math.sqrt(2), rel=0.1)   # sine w ffmpeg ma amplitudę 1/8, × głośność 0,5
    for t, z, o in zip(chwile, zmierzone, oczekiwane):
        assert z == pytest.approx(o, abs=0.06), (t, z, o)


@pytest.fixture
def pr(tmp_path, monkeypatch):
    mod = load_script("profiles/jarvo-wideo/scripts/projekt.py", "jarvo_projekt_dzwiek_test")
    stan = {"p": {"canvas": {"w": 1080, "h": 1920, "fps": 30}, "texts": [],
                  "clips": [{"id": "c", "src": "a.mp4", "kind": "video", "in": 0, "out": 6, "speed": 1}],
                  "audio": [{"id": "m", "src": "m.mp3", "start": 2, "in": 0, "out": 30, "volume": 1}]}}
    film = tmp_path / "film.mp4"
    film.write_bytes(b"x")
    monkeypatch.setattr(mod, "load", lambda f: json.loads(json.dumps(stan["p"])))
    monkeypatch.setattr(mod, "save", lambda f, p: stan.update(p=json.loads(json.dumps(p))))
    mod.stan, mod.film = stan, str(film)
    return mod


def test_projekt_dzwiek(pr, capsys):
    assert pr.main(["dzwiek", pr.film, "m", "--glosnosc", "0.3", "--narastanie", "1", "--wyciszanie", "5"]) == 0
    assert pr.stan["p"]["audio"][0] == {"id": "m", "src": "m.mp3", "start": 2, "in": 0, "out": 30, "volume": 0.3, "fadeIn": 1.0, "fadeOut": 2.0}
    assert "wyciszanie 2.0 s" in capsys.readouterr().out          # muzyka gra 4 s do końca filmu: najwyżej połowa
    assert pr.main(["dzwiek", pr.film, "m", "--narastanie", "0"]) == 0
    assert "fadeIn" not in pr.stan["p"]["audio"][0] and pr.stan["p"]["audio"][0]["fadeOut"] == 2.0
    assert pr.main(["dzwiek", pr.film, "c", "--wycisz", "--wyciszanie", "0.5"]) == 0
    c = pr.stan["p"]["clips"][0]
    assert c["muted"] is True and c["fadeOut"] == 0.5
    with pytest.raises(SystemExit, match="dotyczy klipu"):
        pr.main(["dzwiek", pr.film, "m", "--wycisz"])
    assert pr.main(["pokaz", pr.film]) == 0
    assert "wyciszanie 0.5 s" in capsys.readouterr().out


def test_rola_audio_z_nazwy_i_dlugosci(tmp_path):
    """Muzyka jest ściszana pod mową, mowa steruje ściszaniem, efekt gra bez zmian; pole `rola` wygrywa."""
    r = lambda nazwa, d=3.0, **m: ed.rola_audio(m, tmp_path / nazwa, d)   # noqa: E731
    assert r("muzyka-lofi.mp3", 38) == r("utwor.mp3", 60) == r("muzyka.wav", 3) == "muzyka"
    assert r("lektor/lektor-nowa-kolekcja-ab12cd34.mp3", 40) == r("nagranie-20261213.m4a", 30) == "mowa"
    assert r("wywiad-dzwiek.m4a", 120) == r("ujecie.mp4", 20) == r("utwor.mp3", 60, voice="lekki") == "mowa"
    assert r("efekty.wav", 60, label="Efekty") == r("efekt-whoosh-600-1.wav", 0.6) == r("pop.mp3", 0.4) == "efekt"
    assert r("muzyka-lofi.mp3", 38, rola="efekt") == "efekt"
    assert ed.sciszanie_norm(None) == {"db": 14.0} and ed.sciszanie_norm({"db": 40}) == {"db": 24.0}
    assert ed.sciszanie_norm({"wlacz": False, "db": 12}) is None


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


def _eksport_muzyki(tmp_path: Path, src: str, muz: str, sciszanie: dict | None = None) -> list[float]:
    """Eksport klipu z muzyką (PCM, bez kodeka) → poziom muzyki co 50 ms w dB."""
    p = ed.normalize({"canvas": {"w": 64, "h": 64, "fps": 25}, "clips": [{"src": src, "in": 0, "out": 10}],
                      "audio": [{"src": muz, "start": 0, "in": 0, "out": 12, "volume": 1}],
                      **({"sciszanie": sciszanie} if sciszanie is not None else {})},
                     lambda s: Path(s) if Path(s).is_file() else None)
    assert p["audio"][0]["rola"] == "muzyka"
    out = tmp_path / "o.mov"
    r = subprocess.run(["pcm_s16le" if x == "aac" else x for x in ed.build_command(p, {src: True}, [], out)],
                       capture_output=True, text=True)
    assert r.returncode == 0, r.stderr[-1500:]
    return _muzyka_db(out)


def _srednia(db: list[float], a: float, b: float) -> float:
    return sum(db[int(a / 0.05):int(b / 0.05)]) / (int(b / 0.05) - int(a / 0.05))


@pytest.mark.skipif(not HAS_FF, reason="brak ffmpeg")
def test_muzyka_sciszana_pod_mowa(tmp_path):
    """Eksport z mową w klipie i muzyką: pod mową muzyka cichnie o 10–16 dB względem pauzy, w przerwie między zdaniami
    (0,6 s) nie skacze w górę, a w długiej pauzie wraca płynnie (≥ 150 ms). Wyłączone ściszanie = muzyka równa."""
    src, muz = _mowa_i_muzyka(tmp_path)
    db = _eksport_muzyki(tmp_path, src, muz)             # domyślnie włączone, 14 dB
    sr = lambda a, b: _srednia(db, a, b)   # noqa: E731
    pauza = sr(4.8, 5.6)
    pod = [sr(1.2, 2.6), sr(6.6, 7.6), sr(9.0, 9.4)]
    assert all(10 <= pauza - x <= 16 for x in pod), (pauza, pod)
    assert max(db[int(8.0 / 0.05):int(8.6 / 0.05)]) < pauza - 8      # krótka przerwa: muzyka zostaje ściszona
    # powrót po mowie (koniec 3,0 s): od −(db − 2) do −2 dB względem pauzy, bez skoku
    wznos = [i * 0.05 for i in range(int(2.8 / 0.05), int(4.8 / 0.05)) if db[i] > pauza - 12]
    gora = [i * 0.05 for i in range(int(2.8 / 0.05), int(4.8 / 0.05)) if db[i] > pauza - 2]
    assert wznos and gora and gora[0] - wznos[0] >= 0.15, (wznos[:1], gora[:1])
    rowno = _eksport_muzyki(tmp_path, src, muz, {"wlacz": False})
    assert max(rowno[int(1 / 0.05):int(9.5 / 0.05)]) - min(rowno[int(1 / 0.05):int(9.5 / 0.05)]) < 1


@pytest.mark.skipif(not (HAS_FF and HAS_NODE), reason="brak ffmpeg albo node")
def test_podglad_scisza_muzyke_jak_eksport(tmp_path):
    """Podgląd liczy ściszanie z poziomu klucza z serwera (edytor.klucz_cmd → sciszanieKrzywa w 43-dzwiek.js) tym samym
    kompresorem co eksport: pod mową różnica podgląd kontra plik poniżej 2 dB, w pauzie obie bez ściszania."""
    src, muz = _mowa_i_muzyka(tmp_path)
    plik = _eksport_muzyki(tmp_path, src, muz)
    pauza = _srednia(plik, 4.8, 5.6)
    r = subprocess.run(ed.klucz_cmd(Path(src)), capture_output=True, text=True)
    assert r.returncode == 0, r.stderr[-500:]
    klucz = ed.klucz_z_wyjscia(r.stdout)
    assert len(klucz) == pytest.approx(10 / ed.KLUCZ_KROK, abs=2)
    # moc muzyki w oknie 50 ms (jak _muzyka_db): średnia kwadratu mnożnika z gęstych punktów okna
    podglad = node(f"""const k = sciszanieKrzywa([{{ c: {{ src: "v", kind: "video", in: 0, out: 10, speed: 1, volume: 1 }}, start: 0, end: 10 }}],
      [{{ src: {json.dumps(muz)}, start: 0, in: 0, out: 12, volume: 1 }}], 10, {{ v: {{ krok: {ed.KLUCZ_KROK}, db: {json.dumps(klucz)} }} }}, 14);
      const db = [];
      for (let i = 0; i < 200; i++) {{ let s = 0; for (let j = 0; j < 10; j++) s += sciszanieW(k, i * 0.05 + j * 0.005) ** 2; db.push(10 * Math.log10(s / 10)); }}
      console.log(JSON.stringify(db));""")
    for a, b in ((1.2, 2.6), (6.6, 7.6), (9.0, 9.4)):          # pod mową
        assert abs((_srednia(plik, a, b) - pauza) - _srednia(podglad, a, b)) < 2, (a, b)
    assert _srednia(podglad, 4.8, 5.6) > -1 and _srednia(podglad, 0, 0.1) > -1     # pauza i chwila przed mową


def test_efekty_kodem_te_same_w_edytorze():
    """Przycisk „Wygeneruj efekt” w edytorze HQ ma te same rodzaje i długości co `projekt.py efekt`."""
    pr = load_script("profiles/jarvo-wideo/scripts/projekt.py", "jarvo_projekt_efekt_lista")
    js = (REPO / "hq" / "web" / "src" / "44-audio.js").read_text(encoding="utf-8")
    lista = re.search(r"const AUDIO_EFEKTY_KODEM = (\[.*?\]\]);", js, re.S).group(1)
    w = {k: dl for k, _pl, _en, dl in json.loads(lista)}
    assert w == {k: v[1] or 0 for k, v in pr.EFEKTY_KODEM.items()}


@pytest.mark.skipif(not HAS_NODE, reason="brak node")
def test_sciszanie_i_role_te_same_w_podgladzie():
    """Podgląd ma te same liczby kompresora co eksport (w ffmpeg stała czasu = attack/4000 s) i te same role audio."""
    k = dict(re.findall(r"(\w+)=([\d.]+)", ed.SCISZANIE_KOMPRESOR))
    js = node("console.log(JSON.stringify(SCISZANIE))")
    assert (js["db"], js["min"], js["max"], js["wyprzedzenie"]) == (ed.SCISZANIE_DB, *ed.SCISZANIE_ZAKRES, ed.SCISZANIE_WYPRZEDZENIE)
    assert (js["prog"], js["ratio"], js["knee"]) == (float(k["threshold"]), float(k["ratio"]), float(k["knee"]))
    assert (js["atak"], js["powrot"]) == (float(k["attack"]) / 4000, float(k["release"]) / 4000)
    przypadki = [({"src": "/f/muzyka-lofi.mp3"}, 38), ({"src": "/f/utwor.mp3"}, 60), ({"src": "/f/pop.mp3"}, 0.4),
                 ({"src": "/f/lektor/lektor-x-ab12.mp3"}, 40), ({"src": "/f/nagranie-1.m4a"}, 30),
                 ({"src": "/f/dzwieki/wywiad-dzwiek.m4a"}, 90), ({"src": "/f/ujecie.MOV"}, 20),
                 ({"src": "/f/utwor.mp3", "voice": "lekki"}, 60), ({"src": "/f/efekty.wav", "label": "Efekty"}, 60),
                 ({"src": "/f/glos.wav", "label": "Głos"}, 60), ({"src": "/f/wywiad.m4a"}, 300),
                 ({"src": "/f/wywiad.m4a", "rola": "mowa"}, 300), ({"src": "/f/Muzyka Ślub.mp3"}, 30)]
    js = node(f"console.log(JSON.stringify({json.dumps(przypadki)}.map(([m, d]) => [rolaAudio(m, d), rolaNiepewna(m, d)])))")
    assert js == [[ed.rola_audio(m, Path(m["src"]), d), ed.rola_niepewna(m, Path(m["src"]), d)] for m, d in przypadki]
    assert js[10] == ["muzyka", True] and js[11] == ["mowa", False]     # wywiad.m4a: rozstrzyga VAD


def test_efekt_bez_earshot_mowi_jak_zainstalowac(tmp_path, monkeypatch, capsys):
    pr = load_script("profiles/jarvo-wideo/scripts/projekt.py", "jarvo_projekt_efekt_brak")
    import narzedzia as nz
    monkeypatch.setattr(nz, "EARSHOT_VENV", tmp_path / "brak-venv")
    film = tmp_path / "film.mp4"
    film.write_bytes(b"x")
    with pytest.raises(SystemExit) as e:
        pr.main(["efekt", str(film), "whoosh", "--tylko-plik"])
    assert str(e.value) == pr.EARSHOT_BRAK and "instaluj earshot" in str(e.value)
    assert not (tmp_path / "dzwieki").exists()


def _earshot_jest() -> bool:
    nz = load_script("profiles/jarvo-wideo/scripts/narzedzia.py", "jarvo_narzedzia_earshot_test")
    return nz.venv_python(nz.EARSHOT_VENV).exists() and (nz.EARSHOT / "earshot" / "forge" / "sfx.py").is_file()


@pytest.mark.skipif(not (HAS_FF and _earshot_jest()), reason="brak earshot (narzedzia.py instaluj earshot) albo ffmpeg")
def test_efekt_whoosh_i_klik_obok_filmu(pr, capsys):
    """Whoosh 0,6 s ze szczytem na środku i naturalny klik lądują w dzwieki/; --na kładzie szczyt w chwili osi."""
    film = Path(pr.film)
    assert pr.main(["efekt", str(film), "whoosh", "--tylko-plik", "--json"]) == 0
    w = json.loads(capsys.readouterr().out.strip().splitlines()[-1])
    assert Path(w["plik"]) == film.parent / "dzwieki" / "efekt-whoosh-600-1.wav"
    assert ed.probe(Path(w["plik"]))["duration"] == pytest.approx(0.6, abs=0.02) and w["szczyt"] == pytest.approx(0.3, abs=0.02)
    assert pr.main(["efekt", str(film), "klik", "--na", "3", "--ziarno", "5"]) == 0
    a = pr.stan["p"]["audio"][-1]
    assert a["src"].endswith("efekt-klik-0-5.wav") and a["rola"] == "efekt" and 2.9 < a["start"] < 3


def _jarvo_stt():
    import importlib.machinery
    import importlib.util
    loader = importlib.machinery.SourceFileLoader("jarvo_stt_mowa_test", str(REPO / "infra" / "bin" / "jarvo-stt"))
    spec = importlib.util.spec_from_loader("jarvo_stt_mowa_test", loader)
    mod = importlib.util.module_from_spec(spec)
    loader.exec_module(mod)
    return mod


@pytest.mark.skipif(not HAS_FF, reason="brak ffmpeg")
def test_stt_mowa_sam_vad_na_kawalku(tmp_path, monkeypatch, capsys):
    """`jarvo-stt --mowa -`: sam Silero VAD (bez Parakeeta) na kawałku od --od do --do, wynik JSON na stdout."""
    stt = _jarvo_stt()
    subprocess.run(["ffmpeg", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "sine=f=300:d=5", str(tmp_path / "a.m4a")], check=True)
    monkeypatch.setattr(stt, "MODELS_DIR", tmp_path / "models")
    monkeypatch.setattr(stt, "katalog_vad", lambda: tmp_path / "silero-vad")
    monkeypatch.setattr(stt, "load", lambda *a: pytest.fail("--mowa nie ładuje Parakeeta"))

    def vad(wav, kat, od):
        import wave
        with wave.open(str(wav), "rb") as w:
            dl = w.getnframes() / w.getframerate()
        assert kat == tmp_path / "silero-vad" and w.getframerate() == 16000
        return {"mowa": [[od + 0.5, od + 1.5]], "dlugosc": round(dl, 2), "czesc": round(1 / dl, 3)}

    monkeypatch.setattr(stt, "mowa_vad", vad)
    assert stt.main([str(tmp_path / "a.m4a"), "--mowa", "-", "--od", "2", "--do", "62"]) == 0
    w = json.loads(capsys.readouterr().out.strip().splitlines()[-1])
    assert w["dlugosc"] == pytest.approx(3, abs=0.05) and w["mowa"] == [[2.5, 3.5]]
    assert ed.rola_z_vad(w) == "muzyka" and ed.rola_z_vad({"czesc": 0.8}) == "mowa"


def test_dodaj_audio_rozpoznaje_mowe_w_dlugim_pliku(pr, tmp_path, monkeypatch, capsys):
    """Długi plik bez podpowiedzi w nazwie (wywiad.m4a) dostaje rolę z VAD (jarvo-stt --mowa) zapisaną w projekcie;
    plik z podpowiedzią w nazwie nie woła VAD."""
    stt = tmp_path / "jarvo-stt"
    wywolania = []
    monkeypatch.setattr(pr.ed, "tools", lambda: {"ffmpeg": "ffmpeg", "ffprobe": "ffprobe", "stt": str(stt)})
    monkeypatch.setattr(pr.ed, "probe", lambda p: {"duration": 300.0, "ok": True})
    prawdziwy = pr.subprocess.run

    def run(cmd, **kw):                 # atrapa jarvo-stt bez powłoki, więc także na Windows
        wywolania.append(cmd)
        if cmd and cmd[0] == str(stt):
            return pr.subprocess.CompletedProcess(cmd, 0, '{"mowa": [[0.4, 52.0]], "dlugosc": 60, "czesc": 0.86}\n', "")
        return prawdziwy(cmd, **kw)

    monkeypatch.setattr(pr.subprocess, "run", run)
    for n in ("wywiad.m4a", "muzyka-tlo.mp3"):
        (tmp_path / n).write_bytes(b"x")
    assert pr.main(["dodaj-audio", pr.film, str(tmp_path / "wywiad.m4a")]) == 0
    a = pr.stan["p"]["audio"][-1]
    assert a["rola"] == "mowa" and "rola mowa (VAD)" in capsys.readouterr().out
    assert wywolania[-1][:5] == [str(stt), str(tmp_path / "wywiad.m4a"), "--mowa", "-", "--od"]
    n = len(wywolania)
    assert pr.main(["dodaj-audio", pr.film, str(tmp_path / "muzyka-tlo.mp3")]) == 0
    assert "rola" not in pr.stan["p"]["audio"][-1] and len(wywolania) == n
