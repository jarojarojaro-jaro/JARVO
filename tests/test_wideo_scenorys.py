"""Scenorys przed renderem (film.py scenorys) i pakiet do obejrzenia gotowego filmu (kadry.py obejrzyj)."""

from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

import pytest

from conftest import REPO, load_script

sys.path.insert(0, str(REPO / "profiles/jarvo-wideo/scripts"))
import kadry  # noqa: E402
import krytyka  # noqa: E402

film = load_script("profiles/jarvo-wideo/scripts/film.py", "jarvo_test_scenorys_film")

needs_ffmpeg = pytest.mark.skipif(not shutil.which("ffmpeg"), reason="brak FFmpeg")


def _ff(*args: str) -> None:
    subprocess.run(["ffmpeg", "-loglevel", "error", "-y", *args], check=True)


def _pasek_jedzie(plik: Path, sek: float = 2.0) -> None:
    """Szare tło 320×180, biały pasek jedzie w prawo 100 px/s: położenie paska mówi, z której chwili jest klatka."""
    _ff("-filter_complex", f"color=c=gray:s=320x180:r=30:d={sek}[t];color=c=white:s=20x180:r=30:d={sek}[k];"
        "[t][k]overlay=x='t*100':y=0", "-pix_fmt", "yuv420p", str(plik))


def _pasek(plik: Path, t: float | None = None) -> int:
    """Kolumna białego paska w środkowym wierszu klatki (ffmpeg → surowa szarość, bez Pillow)."""
    raw = subprocess.run(["ffmpeg", "-loglevel", "error", *(["-ss", f"{t:.3f}"] if t is not None else []), "-i", str(plik),
                          "-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "gray", "-"], capture_output=True, check=True).stdout
    jasne = [x for x, v in enumerate(raw[90 * 320:91 * 320]) if v > 200]
    return (jasne[0] + jasne[-1]) // 2


def test_czasy_scenorysu_jak_w_renderze(tmp_path, monkeypatch):
    """Czasy scen bez syntezy: lektor do syntezy z szacunku 2,5 słowa/s (oddech, zapas na końcu, `czas` jako minimum),
    własny lektor z pliku dzielony po słowach jak w renderze, bez lektora `czas` albo 3 s."""
    sceny = [{"tekst": "jeden dwa trzy cztery pięć"}, {"tekst": "krótko", "czas": 4}, {"tekst": " ".join(["słowo"] * 10)}]
    durs, skad = film.czasy_scenorysu({"sceny": sceny}, tmp_path)
    assert durs == pytest.approx([5 / 2.5 + film.SCENE_GAP, 4.0, 10 / 2.5 + film.TAIL]) and skad.startswith("szacunek")
    assert film.czasy_scenorysu({"lektor": False, "sceny": [{"czas": 2}, {}]}, tmp_path) == ([2.0, 3.0], "plan bez lektora")
    (tmp_path / "lektor.wav").write_bytes(b"")
    monkeypatch.setattr(film.wl, "duration", lambda p: 12.0)
    durs, skad = film.czasy_scenorysu({"lektor": {"plik": str(tmp_path / "lektor.wav")}, "sceny": sceny}, tmp_path)
    assert durs == pytest.approx([12 * 5 / 16, 12 / 16, 12 * 10 / 16 + film.TAIL]) and skad == "lektor z pliku"


@needs_ffmpeg
@pytest.mark.parametrize("uj, dur, k", [({"od": 1.0}, 3.0, 1.5),                       # za końcem pliku: pętla od jego początku
                                         ({"od": 1.0, "koniec": "stop"}, 3.0, 1.5),     # animacja z kodu: ostatnia klatka
                                         ({"od": 0.5, "dopasuj": "rozmyte"}, 1.0, 0.5)])
def test_klatka_scenorysu_to_klatka_renderu(tmp_path, monkeypatch, uj, dur, k):
    monkeypatch.setenv("JARVO_WIDEO_CACHE", str(tmp_path / "cache"))
    klip = tmp_path / "klip.mp4"
    _pasek_jedzie(klip)
    src, uj = {"typ": "wideo", "plik": klip}, {"plik": str(klip), **uj}
    scena = film.render_scene(src, uj, 320, 180, dur, True)
    klatka = tmp_path / "klatka.png"
    film.klatka_planu(src, uj, 320, 180, k, dur, klatka)
    assert _pasek(klatka) == pytest.approx(_pasek(scena, k), abs=2)


def test_ujecie_stock_daje_sciezke_pliku(tmp_path, monkeypatch):
    """Metadane stock mają `plik` z samą nazwą: render i scenorys czytają ujęcie ze ścieżki z cache."""
    import stock
    plik = tmp_path / "pexels-1-1080x1920.mp4"
    plik.write_bytes(b"x")
    meta = {"id": "pexels:1", "zrodlo": "pexels", "typ": "wideo", "plik": plik.name, "licencja": "Pexels License"}
    monkeypatch.setattr(stock, "download", lambda item, fmt, kind: (plik, dict(meta)))
    src = film.source_for({"ujecie": {"stock_id": "pexels:1"}}, "9:16", 3.0, tmp_path, set(), [])
    assert src["plik"] == plik and src["id"] == "pexels:1" and src["licencja"] == "Pexels License"


@needs_ffmpeg
def test_scenorys_planu_bez_renderu(tmp_path, monkeypatch):
    Image = pytest.importorskip("PIL.Image")
    monkeypatch.setenv("JARVO_WIDEO_CACHE", str(tmp_path / "cache"))
    monkeypatch.chdir(tmp_path)
    _pasek_jedzie(tmp_path / "klip.mp4")
    _ff("-f", "lavfi", "-i", "testsrc2=s=320x180", "-frames:v", "1", str(tmp_path / "male.jpg"))
    sceny = [{"tekst": "Myślisz, że espresso ma najwięcej kofeiny?", "ujecie": {"plik": "klip.mp4"}, "tekst_ekranowy": "3 mity"},
             {"tekst": "Kubek przelewu ma jej dwa razy więcej.", "ujecie": {"plik": "male.jpg"}},
             {"tekst": "Ciemne palenie nie znaczy mocniej.", "ujecie": {"plik": "klip.mp4", "koniec": "stop"}, "chwila": 0.5},
             {"tekst": "Zapisz.", "ujecie": {"kolor": "#1B2A41"}},
             {"tekst": "Wyślij znajomemu.", "ujecie": {"kolor": "#202020"}}]
    plan = {"tytul": "Kawa", "formaty": ["9:16"], "sceny": sceny}
    (tmp_path / "plan.json").write_text(json.dumps(plan), encoding="utf-8")
    assert film.main(["scenorys", "plan.json", "--out", "out"]) == 0
    s = json.loads((tmp_path / "out/kawa/scenorys.json").read_text(encoding="utf-8"))
    durs, _ = film.czasy_scenorysu(plan, tmp_path)
    assert [x["sek"] for x in s["sceny"]] == [round(d, 2) for d in durs]
    assert s["sceny"][1]["start"] == s["sceny"][0]["koniec"]
    assert s["sceny"][2]["chwila"] == pytest.approx(s["sceny"][2]["start"] + 0.5, abs=0.01)   # `chwila` zamiast środka
    assert s["sceny"][0]["klatka_z_pliku_s"] == pytest.approx(durs[0] / 2, abs=0.01)
    assert any("zdjęcie 320×180" in u for u in s["sceny"][1]["uwagi"])                       # uwaga `sprawdz` pod sceną 2
    assert not any("scena 2" in u for u in s["ostrzezenia"])
    assert [Path(a).name for a in s["arkusze"]] == ["scenorys-1.jpg", "scenorys-2.jpg"]      # 4 sceny pionu na arkusz
    assert Image.open(s["arkusze"][0]).size[0] == 1080
    assert not list((tmp_path / "cache").rglob("*.mp4")) and not list((tmp_path / "cache").rglob("*.mp3"))  # bez renderu i lektora
    plan["sceny"] = sceny[:3]
    (tmp_path / "plan.json").write_text(json.dumps(plan), encoding="utf-8")
    assert film.main(["scenorys", "plan.json", "--out", "out"]) == 0
    assert sorted(p.name for p in (tmp_path / "out/kawa").glob("scenorys-*.jpg")) == ["scenorys-1.jpg"]   # stary arkusz 2 znika
    plan["sceny"][0]["chwila"] = -1
    assert any("`chwila`" in e for e in film.check_plan(plan, tmp_path)["bledy"])


ATRAPA_HYPERFRAMES = """#!{python}
import json, subprocess, sys
from pathlib import Path
a = sys.argv[1:]
Path({log!r}).write_text(json.dumps(a), encoding="utf-8")
out = Path(a[a.index("-o") + 1])
out.mkdir(parents=True, exist_ok=True)
klatki = []
for i, t in enumerate(a[a.index("--at") + 1].split(",")):
    p = out / f"frame-{{i:02d}}.png"
    subprocess.run(["ffmpeg", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "color=c=0x2255aa:s=180x320",
                    "-frames:v", "1", str(p)], check=True)
    klatki.append({{"path": str(p), "time": float(t)}})
print(json.dumps({{"ok": True, "outputDir": str(out), "frames": klatki}}))
"""


@needs_ffmpeg
@pytest.mark.posix_only
def test_scenorys_filmu_z_kodu_przez_hyperframes_snapshot(tmp_path, monkeypatch):
    """Film z kodu: sceny z osi czasu lektora (zdania ujęcia pod klatką), bez niej sekcje kompozycji; klatki jednym
    `hyperframes snapshot --at` w środku każdej sceny (atrapa programu zapisuje swoje argumenty)."""
    pytest.importorskip("PIL")
    bin_ = tmp_path / "bin"
    bin_.mkdir()
    log = tmp_path / "argv.json"
    (bin_ / "hyperframes").write_text(ATRAPA_HYPERFRAMES.format(python=sys.executable, log=str(log)), encoding="utf-8")
    (bin_ / "hyperframes").chmod(0o755)
    monkeypatch.setenv("PATH", f"{bin_}{os.pathsep}{os.environ['PATH']}")
    anim = tmp_path / "src" / "anim"
    anim.mkdir(parents=True)
    (anim / "index.html").write_text(
        '<div id="root" data-composition-id="main" data-start="0" data-duration="5" data-width="180" data-height="320">'
        '<section class="clip" data-start="0" data-duration="2"></section>'
        '<section class="clip" data-start="2" data-duration="3"></section></div>', encoding="utf-8")
    os_ = {"dlugosc": 8.0, "zdania": [{"id": "z1", "tekst": "Pierwsze zdanie."}, {"id": "z2", "tekst": "Drugie zdanie."},
                                      {"id": "z3", "tekst": "Trzecie."}],
           "ujecia": [{"id": "u1", "nr": 1, "start": 0.0, "sek": 4.0, "zdania": ["z1", "z2"]},
                      {"id": "u2", "nr": 2, "start": 4.0, "sek": 4.5, "zdania": ["z3"]}]}
    (anim / "os_czasu.json").write_text(json.dumps(os_), encoding="utf-8")
    out = tmp_path / "out"
    assert film.main(["scenorys", str(anim / "os_czasu.json"), "--out", str(out)]) == 0
    argv = json.loads(log.read_text(encoding="utf-8"))
    assert argv[:2] == ["snapshot", str(anim.resolve())] and argv[argv.index("--at") + 1] == "2.000,6.250"
    assert "--no-end" in argv and "--json" in argv
    s = json.loads((out / "anim" / "scenorys.json").read_text(encoding="utf-8"))
    assert [x["tekst"] for x in s["sceny"]] == ["Pierwsze zdanie. Drugie zdanie.", "Trzecie."]
    assert s["sceny"][1]["koniec"] == 8.5 and s["sceny"][0]["ujecie"]["typ"] == "kod" and len(s["arkusze"]) == 1
    (anim / "os_czasu.json").unlink()                       # bez lektora: sceny to sekcje kompozycji
    assert film.main(["scenorys", str(anim), "--out", str(out)]) == 0
    argv = json.loads(log.read_text(encoding="utf-8"))
    assert argv[argv.index("--at") + 1] == "1.000,3.500"


def test_chwile_obejrzenia_i_slowa_przy_klatkach():
    k = kadry.chwile_obejrzenia(10.0, [3.1, 6.05, 9.99], 2.0, 25)
    assert [(x["t"], x["rodzaj"]) for x in k] == [(0.0, "co"), (2.0, "co"), (3.1, "cięcie"), (4.0, "co"), (6.05, "cięcie"),
                                                 (8.0, "co"), (9.96, "co")]   # 6,0 s oddaje miejsce cięciu, ostatnia klatka zostaje
    slowa = [(2.9, 3.0, "przed"), (3.15, 3.3, "po"), (5.9, 6.0, "koniec"), (6.1, 6.3, "nowe")]
    assert kadry.slowa_przy_klatkach(k, slowa) == ["", "przed", "po", "koniec", "nowe", "", ""]   # słowo nie przechodzi przez cięcie
    assert kadry.krok_obejrzenia(34) == 2 and kadry.krok_obejrzenia(600) == 30


def test_mowa_filmu_z_pliku_obok(tmp_path):
    """SRT obok filmu także bez dopisku po kropce (pion.napisy.mp4 → pion.srt), słowa w liniach do zdania i cięcia."""
    (tmp_path / "pion.srt").write_text("1\n00:00:00,500 --> 00:00:02,000\nKażdy worek\nma swój kod.\n\n"
                                       "2\n00:00:02,500 --> 00:00:03,000\n12\n", encoding="utf-8")
    slowa, linie, skad = kadry.mowa_filmu(tmp_path / "pion.napisy.mp4", transkrybuj=False)
    assert skad == "pion.srt" and linie == [(0.5, 2.0, "Każdy worek ma swój kod."), (2.5, 3.0, "12")]
    assert [w[2] for w in slowa] == ["Każdy", "worek", "ma", "swój", "kod.", "12"]
    (tmp_path / "film.slowa.json").write_text(json.dumps(
        [{"start": 0.1, "end": 0.4, "text": "Cześć,"}, {"start": 0.5, "end": 0.8, "text": "tu"},
         {"start": 0.9, "end": 1.2, "text": "Jarvo."}, {"start": 1.3, "end": 1.6, "text": "Dzisiaj"},
         {"start": 1.7, "end": 2.0, "text": "tniemy."}]), encoding="utf-8")
    _, linie, skad = kadry.mowa_filmu(tmp_path / "film.mp4", transkrybuj=False, ciecia=[0.85])
    assert skad == "film.slowa.json" and [t for _, _, t in linie] == ["Cześć, tu", "Jarvo.", "Dzisiaj tniemy."]
    assert kadry.mowa_filmu(tmp_path / "inny.mp4", transkrybuj=False) == ([], [], "bez transkrypcji")
    assert krytyka.wczytaj_slowa(tmp_path / "film.slowa.json")[2] == [0.9, 1.2, "Jarvo."]   # `ciecia --slowa` też z tego pliku


@needs_ffmpeg
def test_obejrzyj_pakiet_z_ciec_mowy_i_kontroli(tmp_path, capsys):
    """Film 6 s w pionie: ujęcie, sekunda czerni, drugie ujęcie, ton z ciszą od 3,5 s; SRT obok. Pakiet: klatki na
    cięciach i co sekundę, słowa pod klatkami, transkrypcja z cięciami, uwagi qa_wideo (czerń, cisza przy lektorze)."""
    Image = pytest.importorskip("PIL.Image")
    f = tmp_path / "film.mp4"
    _ff("-f", "lavfi", "-i", "testsrc2=s=180x320:r=25:d=2", "-f", "lavfi", "-i", "color=c=black:s=180x320:r=25:d=1",
        "-f", "lavfi", "-i", "smptebars=s=180x320:r=25:d=3", "-f", "lavfi",
        "-i", "aevalsrc=0.1*sin(2*PI*440*t)*lt(t\\,3.5):s=48000:d=6",
        "-filter_complex", "[0:v][1:v][2:v]concat=n=3:v=1:a=0,format=yuv420p[v]", "-map", "[v]", "-map", "3:a",
        "-c:v", "libx264", "-c:a", "aac", str(f))
    (tmp_path / "film.srt").write_text("1\n00:00:00,200 --> 00:00:01,800\nPierwsze ujęcie.\n\n"
                                       "2\n00:00:03,100 --> 00:00:03,400\nTrzecie.\n", encoding="utf-8")
    out = tmp_path / "ob"
    kod = kadry.main(["obejrzyj", str(f), "-o", str(out), "--lektor", "--kontrola", str(tmp_path / "kontrola.json"), "--json"])
    r = json.loads(capsys.readouterr().out)
    assert kod == (0 if r["qa"]["ok"] else 1)
    assert r["ciecia"] == pytest.approx([2.0, 3.0], abs=0.05)
    assert [(k["t"], k["rodzaj"]) for k in r["klatki"][:6]] == [(0.0, "co"), (1.0, "co"), (2.0, "cięcie"), (3.0, "cięcie"),
                                                               (4.0, "co"), (5.0, "co")]
    assert len(r["klatki"]) == 7 and r["klatki"][-1]["t"] > 5.9                  # ostatnia klatka filmu
    assert [k["slowa"] for k in r["klatki"][:4]] == ["", "Pierwsze ujęcie.", "", "Trzecie."]
    assert len(r["arkusze"]) == 1 and Image.open(r["arkusze"][0]["plik"]).size[0] == 4 * (240 + 8) + 8
    txt = Path(r["transkrypcja"]["plik"]).read_text(encoding="utf-8")
    assert "| cięcie 0:02,0" in txt and "0:00,2-0:01,8  Pierwsze ujęcie." in txt
    uwagi = " ".join(r["qa"]["ostrzezenia"])
    assert "czarne klatki 2.0–3.0 s" in uwagi and "cisza 3.5–6.0 s" in uwagi
    assert json.loads((tmp_path / "kontrola.json").read_text(encoding="utf-8"))["qa"]["metryki"]["sek"] == pytest.approx(6.0, abs=0.1)
