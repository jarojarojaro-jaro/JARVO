"""Nagrywanie pracy na ekranie Komputera (skill praca-na-ekranie, nagraj.py): krótkie segmenty z twardym limitem,
strażnik zamyka segment przy odmowie, pauzie i ciszy, film tylko z udanych. Bez ffmpeg i bez pulpitu: atrapy."""

from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
import time
from pathlib import Path

import pytest

import atrapy
from conftest import load_script

N = load_script("profiles/jarvo/skills/ekran/praca-na-ekranie/scripts/nagraj.py")


@pytest.fixture
def otoczenie(tmp_path, monkeypatch):
    """Prawdziwy strażnik, proces testowy w izolowanym PATH, bez dostępu do pulpitu."""
    ffmpeg = atrapy.program(tmp_path, "ffmpeg", '''import json, sys
from pathlib import Path
cel = Path(sys.argv[-1])
cel.with_suffix(".argv").write_text(json.dumps(sys.argv[1:]), encoding="utf-8")
cel.write_bytes(b"segment")
if cel.suffix == ".mkv":
    cel.with_suffix(".stdin").write_bytes(sys.stdin.buffer.read(1))
''')
    if os.name != "nt":
        (tmp_path / "nice").symlink_to(shutil.which("nice"))
    monkeypatch.setenv("PATH", str(tmp_path))
    root = tmp_path / "root"
    dane = root / "dane" / "jarvo"
    (dane / "komputer").mkdir(parents=True)
    (root / "stan" / "komputer").mkdir(parents=True)
    (root / "stan" / "komputer" / "ustawienia.json").write_text(json.dumps(
        {"wlaczony": True, "okno": True, "ekran": {"DISPLAY": ":7", "XAUTHORITY": "/tmp/xauth"}}), encoding="utf-8")
    monkeypatch.setenv("JARVO_ROOT", str(root))
    monkeypatch.setenv("JARVO_DATA_DIR", str(dane))
    k = tmp_path / "nagranie"
    yield {"k": k, "ffmpeg": ffmpeg, "dziennik": dane / "komputer" / "dziennik.jsonl",
           "pauza": dane / "komputer" / "pauza", "root": root}
    if any(s["status"] == "nagrywa" for s in N.wczytaj(k)["segmenty"]):
        N.stop(k, nieudany=True)


def _wpis(dziennik: Path, **w) -> None:
    with open(dziennik, "a", encoding="utf-8") as f:
        f.write(json.dumps({"t": "2026-11-17T10:00:00+00:00", "sesja": 2, **w}) + "\n")


def _start(o, opis):
    wynik = subprocess.run([sys.executable, N.__file__, "start", opis, "--katalog", str(o["k"])],
                           capture_output=True, check=True, timeout=30)
    w = json.loads(wynik.stdout)
    plik = o["k"] / f"seg-{w['segment']:02d}.mkv"
    koniec = time.monotonic() + 8
    while not plik.exists():
        if time.monotonic() > koniec:
            pytest.fail(f"strażnik nie uruchomił procesu: {N.wczytaj(o['k'])}")
        time.sleep(0.02)
    return w


def _aktywny(o, wiek=0):
    s = {"nr": 1, "opis": "Krok", "plik": "seg-01.mkv", "status": "nagrywa",
         "dziennik": str(o["dziennik"]), "pauza": str(o["pauza"]), "dziennik_od": 0,
         "ffmpeg": [str(o["ffmpeg"]), str(o["k"] / "seg-01.mkv")], "env": {},
         "start_ts": time.time() - wiek}
    N.zapisz(o["k"], {"segmenty": [s]})
    return s


# ------------------------------------------------------------------ segment: twardy limit i ekran Komputera

def test_segment_ma_twardy_limit_ffmpeg(otoczenie):
    o = otoczenie
    _wpis(o["dziennik"], narzedzie="click", decyzja="tak")      # stary wpis sprzed startu: nie liczy się
    w = _start(o, "Logowanie: formularz")
    assert w["ok"] and w["segment"] == 1 and w["maks_s"] == N.MAKS_SEGMENT == 75
    seg = N.wczytaj(o["k"])["segmenty"][0]
    argv = seg["ffmpeg"]
    assert argv[argv.index("-t") + 1] == str(N.MAKS_SEGMENT)
    assert argv.index("-t") > argv.index("-i")                   # limit wyjścia, nie wejścia
    assert argv[argv.index("-threads") + 1] == "2"
    if sys.platform == "win32":
        assert argv[argv.index("-f") + 1] == "gdigrab" and argv[argv.index("-i") + 1] == "desktop"
    elif sys.platform == "darwin":
        assert argv[argv.index("-f") + 1] == "avfoundation"
    else:
        assert argv[argv.index("-f") + 1] == "x11grab" and argv[argv.index("-i") + 1] == ":7"
        assert seg["env"] == {"DISPLAY": ":7", "XAUTHORITY": "/tmp/xauth"}
    if os.name != "nt":
        assert argv[:4] == [str(o["ffmpeg"].with_name("nice")), "-n", "15", str(o["ffmpeg"])]
    assert seg["status"] == "nagrywa" and seg["dziennik_od"] == o["dziennik"].stat().st_size


def test_start_odmawia_bez_okna_komputera_i_przy_pauzie(otoczenie, capsys):
    o = otoczenie
    ust = o["root"] / "stan" / "komputer" / "ustawienia.json"
    ust.write_text(json.dumps({"wlaczony": True, "okno": False}), encoding="utf-8")
    assert N.main(["start", "krok", "--katalog", str(o["k"])]) == 1
    assert "okno on" in json.loads(capsys.readouterr().out)["blad"]
    ust.write_text(json.dumps({"wlaczony": True, "okno": True, "ekran": {"DISPLAY": ":7"}}), encoding="utf-8")
    o["pauza"].write_text("{}", encoding="utf-8")
    with pytest.raises(N.Blad, match="wstrzymany"):
        N.start(o["k"], "krok")
    assert not (o["k"] / "straz.log").exists() and not N.wczytaj(o["k"])["segmenty"]


# ------------------------------------------------------------------ strażnik

def test_straz_konczy_segment_jako_nieudany_przy_odmowie(otoczenie):
    o = otoczenie
    _aktywny(o)
    _wpis(o["dziennik"], narzedzie="click", decyzja="tak", cel="Zarejestruj")
    _wpis(o["dziennik"], narzedzie="click", decyzja="odmowa", zasada="weryfikacja_czlowieka")
    s = N.pilnuj(o["k"], 1)
    assert s["status"] == "nieudany" and "odmowa (weryfikacja_czlowieka)" in s["powod"]
    assert s["kroki_komputera"] == 1
    assert (o["k"] / "seg-01.stdin").read_bytes() == b"q"
    assert not (o["k"] / "seg-01.mkv").exists()                  # nagranie pętli nie zostaje
    assert not (o["k"] / "seg-01.straz").exists()


def test_straz_konczy_segment_przy_ciszy_bez_krokow(otoczenie):
    o = otoczenie
    _aktywny(o, N.CISZA)
    s = N.pilnuj(o["k"], 1)
    assert s["status"] == "nieudany" and "brak kroków" in s["powod"]
    assert N.CISZA <= s["dlugosc_s"] < N.CISZA + 1
    assert (o["k"] / "seg-01.stdin").read_bytes() == b"q"


def test_straz_cisza_po_krokach_zamyka_udany_bez_ogona(otoczenie):
    o = otoczenie
    seg = _aktywny(o, N.CISZA + 1.5)
    (o["k"] / seg["plik"]).write_bytes(b"segment")
    s = N.zakoncz_segment(o["k"], 1, "ok", f"cisza {N.CISZA} s po ostatnim kroku",
                          ostatni_krok=seg["start_ts"] + 1.5, kroki=1)
    assert s["status"] == "ok" and s["powod"].startswith("cisza")
    assert s["uzyteczne_s"] == pytest.approx(1.5 + N.ZAPAS_PO_KROKU)
    assert (o["k"] / "seg-01.mkv").exists()


def test_straz_pauza_i_ster_odmowa(otoczenie):
    o = otoczenie
    _aktywny(o)
    _wpis(o["dziennik"], narzedzie="ster", decyzja="odmowa", zasada="klatka_bez_tokenu")
    o["pauza"].write_text("{}", encoding="utf-8")
    s = N.pilnuj(o["k"], 1)
    assert s["status"] == "nieudany" and "pauza" in s["powod"]


def test_straz_limit_ffmpeg_konczy_udany(otoczenie):
    o = otoczenie
    seg = _aktywny(o)
    seg["ffmpeg"] = [sys.executable, "-c", "import pathlib, sys; pathlib.Path(sys.argv[1]).write_bytes(b'x')",
                     str(o["k"] / seg["plik"])]
    N.zapisz(o["k"], {"segmenty": [seg]})
    s = N.pilnuj(o["k"], 1)
    assert s["status"] == "ok" and s["powod"] == f"limit {N.MAKS_SEGMENT} s"


# ------------------------------------------------------------------ start/stop

def test_nowy_start_zamyka_poprzedni_segment(otoczenie):
    o = otoczenie
    _start(o, "Krok 1")
    w = _start(o, "Krok 2")
    assert w["segment"] == 2 and w["poprzedni"]["nr"] == 1 and w["poprzedni"]["status"] == "ok"
    seg = N.wczytaj(o["k"])["segmenty"]
    assert [s["status"] for s in seg] == ["ok", "nagrywa"]
    assert (o["k"] / "seg-01.stdin").read_bytes() == b"q"
    w = N.stop(o["k"], nieudany=True)
    assert w["nr"] == 2 and w["status"] == "nieudany" and not w["do_filmu"]
    w = N.stop(o["k"], nieudany=False)                           # nic nie nagrywa: ostatni segment bez zmian
    assert w["juz_zakonczony"] and w["status"] == "nieudany"


def test_stop_nie_zmienia_segmentu_zamknietego_przez_straznika(otoczenie):
    o = otoczenie
    _aktywny(o)
    N.zakoncz_segment(o["k"], 1, "nieudany", "Komputer: czlowiek (weryfikacja_czlowieka)")
    w = N.stop(o["k"], nieudany=False)
    assert w["status"] == "nieudany" and w["juz_zakonczony"] and not w["do_filmu"]


def test_martwy_straznik_konczy_segment(otoczenie):
    o = otoczenie
    _aktywny(o, N.MARTWY + 1)
    st = N.stan_nagrania(o["k"])
    assert st["nagrywa"] is None and st["segmenty"][0]["status"] == "nieudany"


def test_limit_segmentow(otoczenie):
    o = otoczenie
    N.zapisz(o["k"], {"segmenty": [{"nr": i, "opis": "x", "plik": f"seg-{i:02d}.mkv", "status": "ok",
                                    "start_ts": 0} for i in range(1, N.MAKS_SEGMENTOW + 1)]})
    with pytest.raises(N.Blad, match="limit"):
        N.start(o["k"], "Krok")


# ------------------------------------------------------------------ film

def _segmenty(o, statusy: list[str]) -> None:
    seg = []
    for i, status in enumerate(statusy, 1):
        plik = f"seg-{i:02d}.mkv"
        if status == "ok":
            (o["k"] / plik).parent.mkdir(parents=True, exist_ok=True)
            (o["k"] / plik).write_bytes(b"x")
        seg.append({"nr": i, "opis": f"Krok {i}", "plik": plik, "status": status, "start_ts": 0,
                    "dlugosc_s": 30.0, "uzyteczne_s": 2.0 if i == 3 else 30.0})
    N.zapisz(o["k"], {"segmenty": seg})


def test_film_tylko_z_udanych_segmentow(otoczenie):
    o = otoczenie
    _segmenty(o, ["ok", "nieudany", "ok"])
    w = N.film(o["k"])
    argv = json.loads((o["k"] / "film.tmp.argv").read_text(encoding="utf-8"))
    wejscia = [argv[i + 1] for i, a in enumerate(argv) if a == "-i"]
    assert wejscia == [str(o["k"] / "seg-01.mkv"), str(o["k"] / "seg-03.mkv")]
    graf = argv[argv.index("-filter_complex") + 1]
    assert "concat=n=2:v=1:a=0" in graf and "setpts=(PTS-STARTPTS)/6.000" in graf   # 30 s → 5 s
    assert argv[argv.index("-pix_fmt") + 1] == "yuv420p" and argv[argv.index("-c:v") + 1] == "libx264"
    assert w["ok"] and Path(w["film"]) == (o["k"] / "film.mp4").resolve() and (o["k"] / "film.mp4").exists()
    assert w["dlugosc_s"] == pytest.approx(N.MAKS_UJECIE + 2.0)
    assert [u["nr"] for u in w["ujecia"]] == [1, 3] and [p["nr"] for p in w["pominiete"]] == [2]


def test_film_bez_udanych_segmentow_to_blad(otoczenie, capsys):
    o = otoczenie
    _segmenty(o, ["nieudany", "nieudany"])
    assert N.main(["film", "--katalog", str(o["k"])]) == 1
    assert "brak udanych" in json.loads(capsys.readouterr().out)["blad"]
    assert not (o["k"] / "film.mp4").exists()
    assert not (o["k"] / "film.tmp.argv").exists()


def test_wyczysc_usuwa_robocze_nagrania(otoczenie):
    o = otoczenie
    _segmenty(o, ["ok"])
    (o["k"] / "film.mp4").write_bytes(b"mp4")
    w = N.wyczysc(o["k"], z_filmem=False)
    assert w["film_zostal"] and sorted(p.name for p in o["k"].iterdir()) == ["film.mp4"]
    N.wyczysc(o["k"], z_filmem=True)
    assert not o["k"].exists()
