"""Korekcja koloru klipu: styl i cztery suwaki liczone tym samym przepisem w podglądzie edytora HQ (49-kolor.js,
filtr SVG) i w eksporcie (edytor.kolor_filter: tablica 3D lut3d z kolor_lut, 16 bit), a Wideograf ustawia go przez
projekt.py kolor."""

from __future__ import annotations

import importlib.util
import json
import shutil
import subprocess
from pathlib import Path

import pytest

from conftest import REPO, load_script

ed = load_script("hq/plugin/edytor.py", "jarvo_edytor_kolor_test")
pr = load_script("profiles/jarvo-wideo/scripts/projekt.py", "jarvo_projekt_kolor_test")
JS = (REPO / "hq" / "web" / "src" / "49-kolor.js").read_text(encoding="utf-8")
HAS_NODE = bool(shutil.which("node"))
HAS_FF = bool(shutil.which("ffmpeg") and shutil.which("ffprobe"))
HAS_NP = importlib.util.find_spec("numpy") is not None

KOLORY = [{"look": k, **ed.kolor_domyslne(k)} for k in ed.KOLOR_STYLE] + [
    {"brightness": 40, "contrast": -30, "saturation": 55, "temperature": -70},
    {"look": "kinowy", "brightness": -100, "temperature": 100},
    {"contrast": 12.6, "saturation": "x", "temperature": 500, "look": "nie-ma"},     # zaokrąglenie, zły typ, zakres, zły styl
    {"saturation": -100}, {}, None, "cieply",
]


def test_przepis_ten_sam_w_podgladzie():
    """kolorNorm, kolorDomyslne i kolorTabele w 49-kolor.js liczą to samo co Python (te same liczby filtra SVG)."""
    if not HAS_NODE:
        pytest.skip("brak node")
    prog = (f"const K = {json.dumps(KOLORY)}; console.log(JSON.stringify({{n: K.map(kolorNorm), t: K.map(kolorTabele), "
            f"d: {json.dumps(list(ed.KOLOR_STYLE))}.map(kolorDomyslne), style: ED_KOLOR_STYLE, "
            f"suwaki: ED_KOLOR_SUWAKI.map(([k]) => k), m: kolorMacierz(0.7)}}));")
    r = subprocess.run(["node", "-"], input=JS + "\n" + prog, capture_output=True, text=True, encoding="utf-8")
    assert r.returncode == 0, r.stderr
    js = json.loads(r.stdout)
    assert js["style"] == ed.KOLOR_STYLE and js["suwaki"] == list(ed.KOLOR_SUWAKI)
    assert js["n"] == [ed.kolor_norm(k) for k in KOLORY]
    assert js["d"] == [ed.kolor_domyslne(k) for k in ed.KOLOR_STYLE]
    py = [(lambda t: t and {**t[0], "s": t[1]})(ed.kolor_tabele(k)) for k in KOLORY]
    assert js["t"] == py
    assert [x for w in js["m"] for x in w] == pytest.approx([x for w in ed.kolor_macierz(0.7) for x in w])


# grade'y toru koloru: każde pole, zakresy, zły zapis, remisy zaokrągleń (round w Pythonie: do parzystej) i stare pola
GRADES = [
    {"ekspozycja": 0.7, "balans": [1.03, 1, 0.97], "gestosc": 10, "srodek": [0.755, 0.755, 0.755]},
    {"look": {"nazwa": "cieply-film", "sila": 0.6}, "wykonczenie": {"poswiata": 0.2, "winieta": 0.35}, "skora": 0},
    {"look": {"nazwa": "  teal-pomarancz ", "sila": "0.45"}, "skora": 0.6, "wykonczenie": {"ostrosc": -1.4, "ziarno": 0.0004}},
    {"look": {"nazwa": "analog"}}, {"look": {"nazwa": "analog", "sila": 0}}, {"look": {"nazwa": "", "sila": 1}},
    {"look": {"nazwa": "czb-film", "sila": 7}, "wejscie": "log", "pivot": 0.03125},
    {"look": "cieply", "contrast": 10, "saturation": -6, "temperature": 30, "pivot": 0.42, "vibrance": 25.5},
    {"ekspozycja": 0.03125, "odcien": 0.00125, "gestosc": -0.00005, "vibrance": 100.4, "skora": 1.5, "wejscie": "zle"},
    {"cienie": [0.3, -0.05, "0.01"], "srodek": [1, 1, 1], "swiatla": [0.25, 3, True], "balans": [1, 1]},
    {"krzywe": {"master": [[0, 0], [0.25, 0.2], [0.75, 0.8], [1, 1]], "r": [[1, 1], [0, 0.1], [0.5, 0.5]],
                "g": [[0, 0], [0.5, 0.5], [1, 1]], "b": [[0.2, 0.3], [0.2, 0.4], ["x", 1], [0.9]]}},
    {"krzywe": {"master": [[i / 20, (i / 20) ** 0.9] for i in range(21)], "r": [[0, 0.1]], "g": "zle"}},
    {"odcienie": {"czerwien": 12.5, "zielen": -0.4, "turkus": 140, "nie-ma": 50}, "gestosc": "1e1", "odcien": " -12 "},
    {"brightness": True, "contrast": "13.5", "saturation": None, "temperature": -0.5, "ekspozycja": float("1e-5")},
    {"look": {"sila": 0.5}, "wykonczenie": {"poswiata": 0.12345, "deband": 0.0625, "winieta": "0.4", "ostrosc": 0.5}},
    {"look": {"nazwa": "/abs/look.json", "sila": 0.0625}, "krzywe": [], "odcienie": [], "wykonczenie": []},
    {"ekspozycja": -4, "odcien": -100, "pivot": 0.9, "gestosc": -150, "cienie": [-0.2, 0.2, 0.0], "swiatla": [0.5, 2, 1]},
]


def test_grade_ten_sam_w_js_i_pythonie():
    """kolorNorm w 49-kolor.js zachowuje każde pole grade'u jak edytor.kolor_norm (zakresy, zaokrąglenia, look jako
    styl albo {nazwa, sila}, wykończenie): grade ustawiony w panelu nie ginie przy zapisie. Te same stałe pól."""
    if not HAS_NODE:
        pytest.skip("brak node")
    prog = (f"const K = {json.dumps(GRADES)}; console.log(JSON.stringify({{n: K.map(kolorNorm), nn: K.map((k) => kolorNorm(kolorNorm(k))), "
            "t: K.map(kolorTabele), w: ED_KOLOR_WEJSCIA, l: ED_KOLOR_LICZBY, tr: ED_KOLOR_TROJKI, kr: ED_KOLOR_KRZYWE, "
            "km: ED_KOLOR_KRZYWA_MAX, o: ED_KOLOR_ODCIENIE, wy: ED_KOLOR_WYKONCZENIE, s: ED_KOLOR_LOOK_SILA, "
            "r: [[0.03125, 4], [0.0625, 3], [0.125, 2], [2.5, 0], [-0.03125, 4], [1.00005, 4], [0.1875, 3], [0.15, 1]].map(([x, d]) => kolorRound(x, d))}));")
    r = subprocess.run(["node", "-"], input=JS + "\n" + prog, capture_output=True, text=True, encoding="utf-8")
    assert r.returncode == 0, r.stderr
    js = json.loads(r.stdout)
    py = [ed.kolor_norm(k) for k in GRADES]
    assert js["n"] == py and js["nn"] == py
    assert len([g for g in py if g]) >= 14
    assert js["t"] == [(lambda t: t and {**t[0], "s": t[1]})(ed.kolor_tabele(k)) for k in GRADES]
    assert js["w"] == list(ed.KOLOR_WEJSCIA) and js["kr"] == list(ed.KOLOR_KRZYWE) and js["km"] == ed.KOLOR_KRZYWA_MAX
    assert js["l"] == {k: list(v) for k, v in ed.KOLOR_LICZBY.items()} and js["tr"] == {k: list(v) for k, v in ed.KOLOR_TROJKI.items()}
    assert js["o"] == list(ed.KOLOR_ODCIENIE) and js["wy"] == {k: list(v) for k, v in ed.KOLOR_WYKONCZENIE.items()}
    assert js["s"] == ed.KOLOR_LOOK_SILA
    assert js["r"] == [round(x, d) for x, d in [[0.03125, 4], [0.0625, 3], [0.125, 2], [2.5, 0], [-0.03125, 4], [1.00005, 4], [0.1875, 3], [0.15, 1]]]


def test_kola_i_krzywa_strony_koloru():
    """Koła CDL strony koloru: punkt koła i jasność → trójka pola → ten sam punkt (w zakresach KOLOR_TROJKI);
    krzywa rysowana na stronie to ta sama krzywa monotoniczna co w tablicy (edytor._krzywa_tab)."""
    if not HAS_NODE:
        pytest.skip("brak node")
    pts = [[0, 0.05], [0.3, 0.2], [0.6, 0.75], [1, 0.95]]
    prog = ("const P = [[0.5, 0.2, 0.3], [-0.4, -0.3, -0.4], [0, 0.5, 0.4], [0, 0, 0], [0.45, -0.1, -0.5]];"
            "const out = {}; for (const pole of ['cienie', 'srodek', 'swiatla']) out[pole] = P.map(([x, y, j]) => {"
            "const v = kolorKoloNa(pole, x, y, j); return [v, kolorKoloZ(pole, v)]; });"
            f"out.k = kolorKrzywaTab({json.dumps(pts)}, 64); console.log(JSON.stringify(out));")
    r = subprocess.run(["node", "-"], input=JS + "\n" + prog, capture_output=True, text=True, encoding="utf-8")
    assert r.returncode == 0, r.stderr
    js = json.loads(r.stdout)
    wej = [[0.5, 0.2, 0.3], [-0.4, -0.3, -0.4], [0, 0.5, 0.4], [0, 0, 0], [0.45, -0.1, -0.5]]
    for pole, (lo, hi, n) in ed.KOLOR_TROJKI.items():
        if pole == "balans":
            continue
        for (x, y, j), (v, z) in zip(wej, js[pole]):
            assert all(lo <= q <= hi for q in v)
            assert (ed.kolor_norm({pole: v}) or {}).get(pole, [n] * 3) == v
            assert z["x"] == pytest.approx(x, abs=5e-3) and z["y"] == pytest.approx(y, abs=5e-3) and z["j"] == pytest.approx(j, abs=5e-3)
    assert js["cienie"][3][0] == [0, 0, 0] and js["srodek"][3][0] == [1, 1, 1]           # środek koła i jasność 0 = neutralnie
    r_, g_, b_ = js["srodek"][0][0]
    assert r_ < g_ and r_ < b_                     # koło środka w stronę czerwieni: mniejsza potęga = jaśniejsza czerwień
    assert js["k"] == pytest.approx(ed._krzywa_tab(pts, 64), abs=1e-9)


def test_przepis_kierunki():
    assert ed.kolor_tabele(None) is None and ed.kolor_tabele({"look": "nie-ma"}) is None
    assert ed.kolor_norm({"contrast": 12.6, "temperature": 500}) == {"contrast": 13, "temperature": 100}
    tab, s = ed.kolor_tabele({"look": "cieply", **ed.kolor_domyslne("cieply")})
    assert tab["r"][2] > tab["g"][2] > tab["b"][2] and s < 1                     # ciepły: czerwień w górę, błękit w dół
    tab, s = ed.kolor_tabele({"look": "czb", **ed.kolor_domyslne("czb")})
    assert s == 0                                                               # czarno-biały: bez nasycenia
    tab, _ = ed.kolor_tabele({"look": "wyblakly", **ed.kolor_domyslne("wyblakly")})
    assert tab["r"][0] > 0.05                                                   # wyblakły: uniesiona czerń
    tab, _ = ed.kolor_tabele({"brightness": 50})
    assert tab["g"] == [0.1, 0.35, 0.6, 0.85, 1.0]


def _files(tmp_path: Path) -> Path:
    f = tmp_path / "a.mp4"
    f.write_bytes(b"x")
    return f


def test_kolor_w_projekcie_i_poleceniu(tmp_path):
    a = str(_files(tmp_path))
    res = lambda s: Path(s) if Path(s).is_file() else None   # noqa: E731
    p = ed.normalize({"clips": [{"src": a, "in": 0, "out": 2, "color": {"look": "cieply", "contrast": 10, "saturation": -6, "temperature": 30}},
                                {"src": a, "in": 2, "out": 4, "color": {"saturation": 0}},
                                {"src": a, "in": 4, "out": 6, "fit": "blur", "color": {"saturation": -100}}]}, res)
    assert p["clips"][0]["color"] == {"look": "cieply", "contrast": 10, "saturation": -6, "temperature": 30}
    assert "color" not in p["clips"][1]                                         # same zera = bez korekty
    cmd = ed.build_command(p, {a: True}, [], tmp_path / "o.mp4")
    g = cmd[cmd.index("-filter_complex") + 1]
    v0 = g.split("[v0]")[0]
    assert "force_original_aspect_ratio=decrease,pad=" in v0 and ",format=gbrp16le,lut3d=file=" in v0
    assert v0.index("pad=") < v0.index("lut3d") < v0.index("setsar=1")        # kolor po kadrze
    assert ":interp=tetrahedral" in v0 and "lutrgb" not in g and "colorchannelmixer" not in g
    v1 = g.split("[v0]")[1].split("[v1]")[0]
    assert "lut3d" not in v1
    v2 = g.split("[v1]")[1].split("[v2]")[0]
    assert v2.index("overlay=(W-w)/2:(H-h)/2") < v2.index("lut3d")             # rozmyte tło też w kolorze
    lut = ed.kolor_lut({"saturation": -100}, 3)
    assert all(abs(r - g_) < 1e-6 and abs(g_ - b) < 1e-6 for r, g_, b in lut)  # tylko nasycenie −100: szarość


def test_grade_w_eksporcie_z_wykonczeniem(tmp_path):
    """Nowe pola grade'u przechodzą przez normalize do eksportu: look z biblioteki z siłą, wykończenie z gałęziami
    o etykietach klipu (dwa klipy z poświatą w jednym grafie się nie gryzą)."""
    a = str(_files(tmp_path))
    res = lambda s: Path(s) if Path(s).is_file() else None   # noqa: E731
    g = {"ekspozycja": 0.3, "look": {"nazwa": "cieply-film", "sila": 0.4}, "wykonczenie": {"poswiata": 0.2, "deband": 0.5}}
    p = ed.normalize({"clips": [{"src": a, "in": 0, "out": 2, "color": g}, {"src": a, "in": 2, "out": 4, "color": g}]}, res)
    assert p["clips"][0]["color"] == ed.kolor_norm(g) == g
    graf = ed.build_command(p, {a: True}, [], tmp_path / "o.mp4")
    graf = graf[graf.index("-filter_complex") + 1]
    assert "[k0p0][k0p1]" in graf and "[k1p0][k1p1]" in graf and graf.count("lut3d=") == 2
    assert "colorchannelmixer=rr=0.2:gg=0.2:bb=0.2" in graf and "blend=all_mode=screen" in graf and "deband=" in graf


def test_auto_z_pomiaru():
    log = "\n".join(f"[Parsed_metadata_3 @ 0x1] lavfi.signalstats.{k}={v}" for k, v in
                    (("YAVG", 60), ("YLOW", 30), ("YHIGH", 110), ("SATAVG", 10.5)) * 3)
    w = ed.kolor_z_pomiaru(log)
    assert w["color"] == {"brightness": 30, "contrast": 30, "saturation": 15}     # ciemny, płaski, wyblakły: najwyżej +30
    ok = log.replace("YAVG=60", "YAVG=115").replace("YLOW=30", "YLOW=30").replace("YHIGH=110", "YHIGH=200").replace("SATAVG=10.5", "SATAVG=30")
    assert ed.kolor_z_pomiaru(ok)["color"] is None                              # dobrze naświetlony: bez zmian
    assert ed.kolor_z_pomiaru("brak pomiaru") is None


def _przepis(rgb: tuple[int, int, int], kol: dict) -> list[float]:
    """Piksel przez przepis (krzywa jak feFuncX table, potem macierz jak feColorMatrix), wartości 0–255."""
    tab, s = ed.kolor_tabele(kol)

    def lut(ys, v):
        x = v / 63.75
        i = min(3, int(x))
        return ys[i] + (ys[i + 1] - ys[i]) * (x - i)
    c = [lut(tab[ch], v) for ch, v in zip("rgb", rgb)]
    m = ed.kolor_macierz(s)
    return [max(0.0, min(1.0, sum(m[i][j] * c[j] for j in range(3)))) * 255 for i in range(3)]


@pytest.mark.skipif(not HAS_FF, reason="brak ffmpeg")
@pytest.mark.parametrize("kol", [{"look": "cieply", **ed.kolor_domyslne("cieply")}, {"look": "wyblakly", **ed.kolor_domyslne("wyblakly")},
                                 {"brightness": -20, "contrast": 40, "saturation": 60, "temperature": -50}])
def test_filtr_ffmpeg_liczy_jak_przepis(tmp_path, kol):
    """lutrgb + colorchannelmixer w RGB (bez YUV): każdy piksel jak przepis, z dokładnością zaokrągleń 8 bitów."""
    probki = [(20, 20, 20), (200, 140, 110), (70, 140, 210), (90, 160, 60), (128, 128, 128), (250, 245, 235)]
    raw = tmp_path / "in.rgb"
    raw.write_bytes(bytes(v for px in probki for v in px))
    out = subprocess.run(["ffmpeg", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", f"{len(probki)}x1", "-i", str(raw),
                          "-vf", f"{ed.kolor_filter(kol)},format=rgb24", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"],
                         capture_output=True, check=True).stdout
    for k, px in enumerate(probki):
        assert list(out[3 * k:3 * k + 3]) == pytest.approx(_przepis(px, kol), abs=2.5), px


@pytest.mark.skipif(not HAS_FF, reason="brak ffmpeg")
def test_auto_mierzy_film_i_zdjecie(tmp_path):
    """Pomiar pod „Auto” działa na klipie z filmu i ze zdjęcia (zdjęcie bez -ss/-t: jedna klatka)."""
    f, img = tmp_path / "ciemny.mp4", tmp_path / "ciemny.png"
    subprocess.run(["ffmpeg", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "testsrc2=s=320x240:r=25:d=2,eq=brightness=-0.3:contrast=0.6",
                    "-pix_fmt", "yuv420p", str(f)], check=True)
    subprocess.run(["ffmpeg", "-loglevel", "error", "-y", "-i", str(f), "-frames:v", "1", str(img)], check=True)
    for src, a, b in ((f, 0.5, 1.5), (img, 0, 3)):
        r = subprocess.run(ed.kolor_pomiar_cmd(src, a, b), capture_output=True, text=True)
        w = ed.kolor_z_pomiaru(r.stderr)
        assert r.returncode == 0 and w and w["color"]["brightness"] > 0, (src, r.stderr[-300:])


@pytest.fixture()
def film(tmp_path):
    f = tmp_path / "film.mp4"
    subprocess.run(["ffmpeg", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "testsrc2=s=320x240:r=25:d=3,eq=brightness=-0.3:contrast=0.6",
                    "-pix_fmt", "yuv420p", str(f)], check=True)
    return f


@pytest.mark.skipif(not HAS_FF, reason="brak ffmpeg")
def test_wideograf_ustawia_kolor(film, capsys, monkeypatch):
    tw = load_script("profiles/jarvo-wideo/scripts/twarze.py", "twarze")   # bez pobierania modelu twarzy w teście
    monkeypatch.setattr(tw, "model", lambda: (_ for _ in ()).throw(RuntimeError("bez modelu w teście")))
    assert pr.main(["dodaj-klip", str(film), str(film), "--od", "1", "--do", "2"]) == 0
    c1, c2 = (c["id"] for c in pr.load(film)["clips"])
    assert pr.main(["kolor", str(film), c1, "--styl", "cieply", "--kontrast", "20"]) == 0
    assert pr.load(film)["clips"][0]["color"] == {"look": "cieply", "contrast": 20, "saturation": -6, "temperature": 30}
    assert pr.main(["pokaz", str(film)]) == 0 and "kolor cieply (kontrast +20, nasycenie -6, temperatura +30)" in capsys.readouterr().out
    # Auto na ciemnym, płaskim filmie: jaśniej i z kontrastem, styl zostaje
    assert pr.main(["kolor", str(film), c1, "--auto"]) == 0
    k = pr.load(film)["clips"][0]["color"]
    if HAS_NP:                                   # kolor.auto: nowe pola grade'u, suwaki stylu zostają
        assert k["look"] == "cieply" and k["contrast"] == 20 and "brightness" not in k and {"gestosc", "ekspozycja"} & set(k)
    else:                                        # bez numpy stary pomiar: suwaki jasności i kontrastu
        assert k["look"] == "cieply" and k["brightness"] > 0 and k["contrast"] > 0 and "temperature" not in k
    # look z biblioteki: siła i wykończenie z przepisu; grade z pliku zastępuje kolor klipu
    assert pr.main(["kolor", str(film), c2, "--look", "cieply-film"]) == 0
    dom = ed.kolor_look_domyslne("cieply-film")
    k2 = pr.load(film)["clips"][1]["color"]
    assert k2["look"] == {"nazwa": "cieply-film", "sila": dom["sila"]} and k2["wykonczenie"] == dom["wykonczenie"]
    plik = film.with_name("g.json")
    plik.write_text(json.dumps({"grade": {"ekspozycja": 0.4, "gestosc": 10}}), encoding="utf-8")
    assert pr.main(["kolor", str(film), c2, "--grade", str(plik)]) == 0
    assert pr.load(film)["clips"][1]["color"] == {"ekspozycja": 0.4, "gestosc": 10.0}
    assert pr.main(["kolor", str(film), "--wszystkie", "--styl", "czb", "--podglad"]) == 0
    out = capsys.readouterr().out
    assert all(c.get("color", {}).get("look") == "czb" for c in pr.load(film)["clips"])
    jpg = Path(out.split("MEDIA:")[1].strip())
    w = json.loads(subprocess.run(["ffprobe", "-v", "error", "-select_streams", "v", "-show_entries", "stream=width,height", "-of", "json", str(jpg)],
                                  capture_output=True, text=True).stdout)["streams"][0]
    assert w["height"] == 540 and w["width"] == 2 * 720                        # przed | po obok siebie
    assert pr.main(["kolor", str(film), c2, "--usun"]) == 0 and "color" not in pr.load(film)["clips"][1]
    assert pr.main(["sprawdz", str(film)]) == 0


@pytest.mark.skipif(not HAS_FF, reason="brak ffmpeg")
def test_stary_projekt_renderuje_sie_po_nowemu(tmp_path, film):
    """Projekt z 4 suwakami i stylem: eksport przez tablicę 3D (16 bit) i stary przepis (lutrgb i macierz na 8 bitach)
    dają klatkę różną średnio o mniej niż 3,5 jednostki na 255 (obraz testowy z ostrymi krawędziami barw; nagrania
    1,1…2,1, różnicę robi zamiana na 8 bitowe RGB w starym przepisie)."""
    def klatka(vf: str) -> bytes:
        return subprocess.run(["ffmpeg", "-loglevel", "error", "-threads", "2", "-filter_threads", "2", "-ss", "1",
                               "-i", str(film), "-frames:v", "1", "-vf", f"{vf},format=yuv420p,format=rgb24",
                               "-f", "rawvideo", "-"], capture_output=True, check=True).stdout

    def roznica(x: bytes, y: bytes) -> float:
        return sum(abs(p - q) for p, q in zip(x, y)) / len(x)
    tab, s = ed.kolor_tabele({"look": "kinowy", **ed.kolor_domyslne("kinowy")})
    expr = lambda ys: "".join(f"if(lt(val,{(i + 1) * 63.75:g}),{ys[i] * 255:.4f}{(ys[i + 1] - ys[i]) * 4:+.6f}*(val-{i * 63.75:g})," for i in range(3)) + f"{ys[3] * 255:.4f}{(ys[4] - ys[3]) * 4:+.6f}*(val-191.25)" + ")))"  # noqa: E731
    m = ed.kolor_macierz(s)
    stary = (f"format=rgb24,lutrgb=r='{expr(tab['r'])}':g='{expr(tab['g'])}':b='{expr(tab['b'])}',colorchannelmixer="
             + ":".join(f"{a}{b}={m[i][j]:.6f}" for i, a in enumerate("rgb") for j, b in enumerate("rgb")))
    nowy = ed.kolor_filter({"look": "kinowy", **ed.kolor_domyslne("kinowy")})
    assert roznica(klatka(stary), klatka(nowy)) < 3.5


# ------------------------------------------------------------------ trasy strony koloru (plugin_api.py)

class _Req:
    def __init__(self, body):
        self.body = body

    async def json(self):
        return self.body


def _api(tmp_path, monkeypatch):
    """plugin_api z danymi w katalogu testu (katalogi floty i biblioteka looków użytkownika pod tmp_path)."""
    pytest.importorskip("fastapi")
    pytest.importorskip("httpx")
    monkeypatch.setenv("HERMES_HOME", str(tmp_path / "hermes"))
    monkeypatch.setenv("JARVO_DATA_DIR", str(tmp_path))
    monkeypatch.setenv("JARVO_PREVIEW_PORT", "0")
    monkeypatch.setenv("JARVO_SHARE_KEYS", "0")
    monkeypatch.delenv("JARVO_WIDEO_CACHE", raising=False)
    monkeypatch.setenv("JARVO_KOLOR_CACHE", str(tmp_path / "lut"))
    api = load_script("hq/plugin/plugin_api.py", f"jarvo_test_kolor_api_{tmp_path.name}")
    monkeypatch.setattr(api.ROOTS, "jarvo_dir", tmp_path)
    return api


def _klip(path: Path, jasnosc: float = 0.0) -> Path:
    path.parent.mkdir(parents=True, exist_ok=True)
    subprocess.run(["ffmpeg", "-loglevel", "error", "-y", "-threads", "2", "-f", "lavfi", "-i",
                    f"testsrc2=s=320x240:r=25:d=2,eq=brightness={jasnosc}:contrast={0.6 if jasnosc else 1}",
                    "-pix_fmt", "yuv420p", str(path)], check=True)
    return path


def _rgb(jpg: bytes, tmp_path: Path) -> bytes:
    f = tmp_path / "k.jpg"
    f.write_bytes(jpg)
    return subprocess.run(["ffmpeg", "-loglevel", "error", "-i", str(f), "-f", "rawvideo", "-pix_fmt", "rgb24", "-"],
                          capture_output=True, check=True).stdout


@pytest.mark.skipif(not HAS_FF, reason="brak ffmpeg")
def test_trasy_strony_koloru(tmp_path, monkeypatch):
    """Lista looków z przepisów (bez numpy), klatka po grade (JPEG, ten sam łańcuch co eksport, pamięć podręczna po
    kluczu), scopes (PNG 1280×720), przybliżenie podglądu z tablicy; look spoza bibliotek i plik spoza floty odpadają."""
    import asyncio
    import struct
    api = _api(tmp_path, monkeypatch)
    f = _klip(tmp_path / "workspaces" / "film.mp4")
    lista = asyncio.run(api.edit_kolor_looki())
    looki = {x["nazwa"]: x for x in lista["looki"]}
    assert {"cieply-film", "teal-pomarancz", "analog", "czb-film", "naturalny-plus"} <= set(looki)
    dom = ed.kolor_look_domyslne("cieply-film")
    assert looki["cieply-film"]["sila"] == dom["sila"] and looki["cieply-film"]["wykonczenie"] == dom["wykonczenie"]
    assert looki["cieply-film"]["do_czego"] and not looki["cieply-film"]["wlasny"]
    assert isinstance(lista["pomiar"], bool) and (lista["pomiar"] or lista["powod"])

    body = {"src": str(f), "t": 1.0, "bok": 160}
    przed = asyncio.run(api.edit_kolor_klatka(_Req({**body, "grade": None}))).body
    szary = asyncio.run(api.edit_kolor_klatka(_Req({**body, "grade": {"saturation": -100}}))).body
    assert przed[:2] == szary[:2] == b"\xff\xd8" and przed != szary
    px = _rgb(szary, tmp_path)
    assert len(px) == 160 * 120 * 3 and max(max(px[i:i + 3]) - min(px[i:i + 3]) for i in range(0, len(px), 3)) <= 8
    assert max(max(p[i:i + 3]) - min(p[i:i + 3]) for p in [_rgb(przed, tmp_path)] for i in range(0, len(p), 3)) > 100
    assert asyncio.run(api.edit_kolor_klatka(_Req({**body, "grade": {"saturation": -100}}))).body is szary    # z pamięci
    # klatka filmu zdekodowana raz: dwie klatki z gradem i scopes niżej biorą ten sam surowy plik
    (zr, zw, zh), = api._kolor_zrodla.values()
    assert zr.stat().st_size == zw * zh * 6 and (zw, zh) == (320, 240)
    sc = asyncio.run(api.edit_kolor_scopes(_Req({"src": str(f), "t": 1.0, "grade": {"look": {"nazwa": "teal-pomarancz", "sila": 0.5}}}))).body
    assert sc[:8] == b"\x89PNG\r\n\x1a\n" and struct.unpack(">II", sc[16:24]) == (1280, 720)

    p = asyncio.run(api.edit_kolor_przyblizenie(_Req({"grade": {"saturation": -100}})))["przyblizenie"]
    assert p["s"] < 0.05 and p["r"] == p["g"] == p["b"] == pytest.approx([i / 8 for i in range(9)], abs=2e-3)
    p = asyncio.run(api.edit_kolor_przyblizenie(_Req({"grade": {"temperature": 60}})))["przyblizenie"]
    assert p["r"][4] > p["g"][4] > p["b"][4] and abs(p["s"] - 1) < 0.1
    p = asyncio.run(api.edit_kolor_przyblizenie(_Req({"grade": {"look": {"nazwa": "czb-film", "sila": 1}}})))["przyblizenie"]
    assert p["s"] < 0.2                                                           # czarno-biały look: prawie bez barwy
    assert asyncio.run(api.edit_kolor_przyblizenie(_Req({"grade": {}})))["przyblizenie"] is None
    # instalacja: wtyczka poza repo, looki z profilu Wideografa (obok kolor.py) trafiają do JARVO_LOOKI
    profil = tmp_path / "profil"
    (profil / "looki").mkdir(parents=True)
    monkeypatch.setattr(api, "_wideo_skrypt", lambda n: profil / n)
    monkeypatch.setenv("JARVO_LOOKI", "")
    api._kolor_looki_wideografa()
    assert __import__("os").environ["JARVO_LOOKI"] == str(profil / "looki")

    obcy = tmp_path / "obcy.json"
    obcy.write_text(json.dumps({"grade": {"saturation": -100}}), encoding="utf-8")
    assert api._kolor_grade({"look": {"nazwa": str(obcy), "sila": 1}, "gestosc": 10}) == {"gestosc": 10}
    lib = ed.kolor_look_plik("analog")
    assert api._kolor_grade({"look": {"nazwa": str(lib), "sila": 1}})["look"]["nazwa"] == str(lib)
    poza = _klip(tmp_path / "poza" / "film.mp4")
    for trasa in (api.edit_kolor_klatka, api.edit_kolor_scopes, api.edit_kolor_auto, api.edit_kolor_pomiar):
        with pytest.raises(api.HTTPException) as e:
            asyncio.run(trasa(_Req({"src": str(poza), "t": 0, "in": 0, "out": 1})))
        assert e.value.status_code == 404


@pytest.mark.skipif(not HAS_FF, reason="brak ffmpeg")
def test_auto_bez_pythona_z_numpy(tmp_path, monkeypatch):
    """Bez Pythona narzędzi z numpy: Auto starą drogą (signalstats, suwaki jasności, kontrastu i nasycenia), look
    i temperatura zostają; pomiar, dopasowanie i nauka odpowiadają 503 z powodem."""
    import asyncio
    api = _api(tmp_path, monkeypatch)

    async def brak():
        return "Python narzędzi bez numpy"
    monkeypatch.setattr(api, "_kolor_narzedzia", brak)
    f = _klip(tmp_path / "workspaces" / "ciemny.mp4", -0.3)
    lk = {"nazwa": "analog", "sila": 0.5}
    r = asyncio.run(api.edit_kolor_auto(_Req({"src": str(f), "in": 0, "out": 2, "grade": {"look": lk, "brightness": 80, "temperature": 20}})))
    assert r["droga"] == "signalstats" and "numpy" in r["powod"]
    assert r["color"]["look"] == lk and r["color"]["temperature"] == 20 and 0 < r["color"]["brightness"] <= 30
    for trasa, body in ((api.edit_kolor_pomiar, {"src": str(f), "in": 0, "out": 2}),
                        (api.edit_kolor_dopasuj, {"wzor": {"src": str(f)}, "ujecia": [{"id": "a", "src": str(f)}]}),
                        (api.edit_kolor_naucz, {"path": str(f), "src": str(f), "in": 0, "out": 2})):
        with pytest.raises(api.HTTPException) as e:
            asyncio.run(trasa(_Req(body)))
        assert e.value.status_code == 503 and "numpy" in e.value.detail


def _python_z_numpy() -> str | None:
    import os
    py = os.environ.get("JARVO_TOOLS_PYTHON")
    if not py or not HAS_FF:
        return None
    return py if subprocess.run([py, "-c", "import numpy"], capture_output=True).returncode == 0 else None


@pytest.mark.skipif(not _python_z_numpy(), reason="brak Pythona venvu narzędzi z numpy (JARVO_TOOLS_PYTHON) albo ffmpeg")
def test_pomiar_auto_dopasuj_naucz_przez_kolor_py(tmp_path, monkeypatch):
    """kolor.py Pythonem narzędzi: pomiar przed i po grade z progami kolor.PROGI, Auto liczy korektę od nowa (look
    zostaje), dopasowanie ujęcia do zaznaczonego z zakresem klipu, nauka looku z filmu z katalogu filmu do biblioteki
    użytkownika (look pojawia się na liście i przechodzi przez grade). Bez sieci: skóra niezmierzona, z uwagą."""
    import asyncio
    api = _api(tmp_path, monkeypatch)
    monkeypatch.setenv("JARVO_MODELS_DIR", str(tmp_path / "modele"))
    monkeypatch.setenv("https_proxy", "http://127.0.0.1:9")           # model twarzy się nie pobierze: pomiar bez skóry
    monkeypatch.setenv("HTTPS_PROXY", "http://127.0.0.1:9")
    jasny = _klip(tmp_path / "workspaces" / "jasny.mp4")
    ciemny = _klip(tmp_path / "workspaces" / "ciemny.mp4", -0.3)
    w = asyncio.run(api.edit_kolor_pomiar(_Req({"src": str(ciemny), "in": 0, "out": 2, "grade": {"ekspozycja": 1},
                                                 "sasiad": {"src": str(jasny), "in": 0, "out": 2}})))
    assert w["po"]["jasnosc"] > w["przed"]["jasnosc"] and w["progi"]["przepalenia"] == 2.0 and w["skora_uwaga"]
    assert w["sasiad"]["jasnosc"] > w["przed"]["jasnosc"]
    lk = {"nazwa": "analog", "sila": 0.5}
    a = asyncio.run(api.edit_kolor_auto(_Req({"src": str(ciemny), "in": 0, "out": 2, "grade": {"look": lk, "ekspozycja": 2.5}})))
    assert a["droga"] == "kolor.py" and a["color"]["look"] == lk and a["kroki"]
    assert a["color"].get("ekspozycja", 0) <= 0.7 and a["po"]["jasnosc"] >= a["przed"]["jasnosc"]
    d = asyncio.run(api.edit_kolor_dopasuj(_Req({"wzor": {"src": str(jasny), "in": 0, "out": 2},
                                                 "ujecia": [{"id": "c2", "src": str(ciemny), "in": 0.5, "out": 1.5, "grade": {"look": lk}}]})))
    u = d["ujecia"][0]
    assert u["id"] == "c2" and u["grade"]["look"] == lk and u["grade"].get("ekspozycja", 0) > 0
    n = asyncio.run(api.edit_kolor_naucz(_Req({"path": str(ciemny), "src": str(jasny), "in": 0, "out": 2, "nazwa": "Mój Łuk"})))
    assert n["look"]["etykieta"] == "moj-luk" and n["look"]["wlasny"] and Path(n["look"]["nazwa"]).is_file()
    assert Path(n["look"]["nazwa"]).parent == tmp_path / "cache" / "wideo" / "looki"
    assert any(x["nazwa"] == n["look"]["nazwa"] for x in asyncio.run(api.edit_kolor_looki())["looki"])
    assert api._kolor_grade({"look": {"nazwa": n["look"]["nazwa"], "sila": 0.5}})["look"]["sila"] == 0.5
    with pytest.raises(api.HTTPException) as e:
        asyncio.run(api.edit_kolor_naucz(_Req({"path": str(ciemny), "src": str(_klip(tmp_path / "workspaces" / "inny" / "x.mp4")), "nazwa": "x"})))
    assert e.value.status_code == 400
