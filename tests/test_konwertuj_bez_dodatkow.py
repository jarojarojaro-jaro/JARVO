"""Zamiany konwertera bez dodatków: napisy, modele 3D, PSD, SVG, strony PDF, zdjęcia w PDF i czcionki.

Każda na prawdziwym małym pliku: wynik jest czytany od nowa innym programem niż ten, który go zapisał, a uszkodzony plik
daje powód i żadnego wyniku. Testy z Pillow, PDFium, fontTools, resvg i Draco biegną tam, gdzie są te biblioteki.
"""
from __future__ import annotations

import json
import math
import struct
import subprocess
import sys
import zlib
from pathlib import Path

import pytest

from conftest import load_script

REPO = Path(__file__).resolve().parents[1]
K = load_script("shared/skills/konwersja-plikow/scripts/konwertuj.py")
import _konw_bryly as bryly  # noqa: E402
import _konw_meshopt as meshopt  # noqa: E402
import _konw_napisy as napisy  # noqa: E402


@pytest.fixture(autouse=True)
def bez_instalacji(monkeypatch):
    """Tylko biblioteki tego Pythona: bez instalacji Jarva i jej venvów."""
    for z in ("JARVO_ROOT", "JARVO_REPO", "JARVO_OCR_PYTHON", "JARVO_TOOLS_PYTHON", "JARVO_KONWERTER_PYTHON"):
        monkeypatch.delenv(z, raising=False)
    graf = K._graf
    graf.cache_clear()
    K._pobierze_sie.cache_clear()
    yield
    graf.cache_clear()


@pytest.fixture
def po_angielsku(monkeypatch, tmp_path):
    user = tmp_path / "skarbiec" / "user" / "USER.md"
    user.parent.mkdir(parents=True)
    user.write_text("# Emma\n- Język: angielski: pisz do mnie i oddawaj wyniki po angielsku\n", encoding="utf-8")
    monkeypatch.setenv("JARVO_KNOWLEDGE_DIR", str(tmp_path / "skarbiec"))


def zamien(plik: Path, na: str, **opcje) -> Path:
    return Path(K.konwertuj(plik, na, opt=K.Opcje(**opcje))["pliki"][0])


def odmowa(plik: Path, na: str, powod: str, **opcje) -> None:
    """Jasny powód z nazwą pliku i ani śladu wyniku w katalogu."""
    przed = sorted(plik.parent.iterdir())
    with pytest.raises(K.Blad, match=powod):
        zamien(plik, na, **opcje)
    assert sorted(plik.parent.iterdir()) == przed


# --------------------------------------------------------------------------- napisy

def test_polskie_napisy_z_windowsa_na_strone_i_z_powrotem(tmp_path):
    srt = tmp_path / "żółte napisy.srt"
    srt.write_bytes('1\r\n00:00:01,500 --> 00:00:03,000\r\n<font color="#fff">Zażółć gęślą jaźń</font>\r\n'
                    "<i>źle & dobrze</i>\r\n".encode("cp1250"))
    vtt = zamien(srt, "vtt")
    assert vtt.name == "żółte napisy.vtt" and vtt.read_text(encoding="utf-8") == (
        "WEBVTT\n\n00:00:01.500 --> 00:00:03.000\nZażółć gęślą jaźń\n<i>źle &amp; dobrze</i>\n\n")
    z_powrotem = zamien(vtt, "srt")
    assert z_powrotem.name == "żółte napisy-2.srt"                              # istniejącego pliku nie nadpisuje
    assert z_powrotem.read_text(encoding="utf-8") == (
        "1\n00:00:01,500 --> 00:00:03,000\nZażółć gęślą jaźń\n<i>źle & dobrze</i>\n\n")
    iso = "1\n00:00:01,000 --> 00:00:02,000\nWieś, ślub, mąż, źdźbło\n"
    assert "Wieś, ślub, mąż, źdźbło" in napisy.zamien(iso.encode("iso8859-2"), "vtt").decode()
    assert "Wieś" in napisy.zamien(iso.encode("utf-16"), "vtt").decode()


def test_napisy_ze_strony_do_filmu_i_z_powrotem():
    vtt = ("WEBVTT - English\n\nNOTE not a caption\n\nintro\n01:02.500 --> 01:04.000 line:0\n"
           "<v Ann>Rock &amp; roll, <c.big>isn't</c> it?\n5 &lt; 6\n").encode()
    srt = "1\n00:01:02,500 --> 00:01:04,000\n{\\an8}Rock & roll, isn't it?\n5 < 6\n\n"
    assert napisy.zamien(vtt, "srt").decode() == srt
    ass = napisy.zamien(vtt, "ass").decode()
    assert ass.endswith("Dialogue: 0,0:01:02.50,0:01:04.00,Default,,0,0,0,,{\\an8}Rock & roll, isn't it?\\N5 < 6\n")
    assert napisy.zamien(ass.encode(), "srt").decode() == srt


def test_napisy_z_klamrami_i_ukosnikami_przechodza_przez_ass():
    srt = ("1\n00:00:01,000 --> 00:00:03,000\n{śmiech} C:\\nowy\\Nowy\\helper <b>ok</b>\n\n"
           "2\n00:00:04,000 --> 00:00:06,000\necho foo \\\nbar } {\n\n")
    ass = napisy.zamien(srt.encode(), "ass").decode()
    kwestie = [w.split(",,0,0,0,,")[1] for w in ass.splitlines() if w.startswith("Dialogue")]
    # żadna klamra nie zaczyna stylu, a żadne \n, \N i \h z tekstu nie jest znakiem sterującym
    assert kwestie[0] == "\\{śmiech\\} C:\\\u2060nowy\\\u2060Nowy\\\u2060helper {\\b1}ok{\\b0}"
    assert kwestie[1] == "echo foo \\\\Nbar \\} \\{"
    assert napisy.zamien(ass.encode(), "srt").decode() == srt


@pytest.mark.parametrize("tekst, wynik", [
    ("<i>bez końca", "<i>bez końca</i>"), ("nadmiar</b>", "nadmiar"), ("<b><B>dwa razy</b>", "<b>dwa razy</b>"),
    ("kocham <3 i > 2", "kocham <3 i > 2"), ("{\\an8}{\\fad(1,1)}góra", "{\\an8}góra"), ("a\n\nb", "a\nb")])
def test_niechlujne_napisy_nie_przepadaja(tekst, wynik):
    srt = f"1\n00:00:01,000 --> 00:00:02,000\n{tekst}\n\n2\n00:00:03,000 --> 00:00:04,000\nkoniec\n"
    for posredni in ("ass", "vtt"):
        od_nowa = napisy.zamien(napisy.zamien(srt.encode(), posredni), "srt").decode()
        assert od_nowa.split("\n\n")[0] == f"1\n00:00:01,000 --> 00:00:02,000\n{wynik}", posredni


@pytest.mark.parametrize("tekst", [r"{C:\p1}", r"{tekst \p2}", r"{tekst \an8}", r"C:\<b>folder</b>", r"<i>A:\</i>"])
def test_doslowny_ukosnik_nie_zmienia_tekstu_w_rysunek_lub_styl(tekst):
    srt = f"1\n00:00:01,000 --> 00:00:03,000\n{tekst}\n\n"
    ass = napisy.zamien(srt.encode(), "ass")
    assert napisy.zamien(ass, "srt").decode().strip() == srt.strip()


def test_kolejnosc_napisow_po_zaokragleniu_do_setnych():
    srt = "1\n00:00:01,002 --> 00:00:02,015\nPierwszy\n\n2\n00:00:01,008 --> 00:00:02,005\nDrugi\n\n"
    ass = napisy.zamien(srt.encode(), "ass").decode()
    assert "Pierwszy" in ass and "Drugi" in ass


def test_zepsute_napisy_maja_numer_wiersza(tmp_path, po_angielsku):
    p = tmp_path / "broken.srt"
    p.write_text("1\n00:00:01,000 --> 00:00:02,000\nYes\n\n2\n00:00:0x,000 --> 00:00:04,000\nNo\n", encoding="utf-8")
    odmowa(p, "vtt", r"broken\.srt: line 6: unreadable time “00:00:0x,000 --> 00:00:04,000”")
    for tresc, powod in ((b"", "the file is empty"), (b"Dear Sir,", "not SRT, VTT or ASS"), (b"\x00\x01", "not a text file"),
                         (b"WEBVTT\n\n", "no subtitles"), (b"1\n00:00:05,000 --> 00:00:04,000\nx", "ends before it starts")):
        p.write_bytes(tresc)
        odmowa(p, "vtt", powod)


# --------------------------------------------------------------------------- modele 3D

TROJKAT = struct.pack("<9f", 0, 0, 0, 1, 0, 0, 0, 1, 0)


def glb(opis: dict, bin_: bytes) -> bytes:
    j = json.dumps({"asset": {"version": "2.0"}, "buffers": [{"byteLength": len(bin_)}], **opis}).encode()
    j, bin_ = j.ljust(-(-len(j) // 4) * 4), bin_.ljust(-(-len(bin_) // 4) * 4, b"\0")
    return (b"glTF" + struct.pack("<II", 2, 28 + len(j) + len(bin_)) + struct.pack("<I", len(j)) + b"JSON" + j
            + struct.pack("<I", len(bin_)) + b"BIN\0" + bin_)


def trojkat(wezel=None, tryb=4, numery=(0, 1, 2), punkty=TROJKAT, dodatki=None, wezly=None) -> bytes:
    n = struct.pack(f"<{len(numery)}H", *numery)
    czesc = {"attributes": {"POSITION": 0}, "indices": 1, "mode": tryb}
    return glb({"scene": 0, "scenes": [{"nodes": [0]}], "nodes": wezly or [{"mesh": 0, **(wezel or {})}],
                "meshes": [{"primitives": [czesc]}],
                "accessors": [{"bufferView": 0, "componentType": 5126, "count": len(punkty) // 12, "type": "VEC3",
                               **(dodatki or {})},
                              {"bufferView": 1, "componentType": 5123, "count": len(numery), "type": "SCALAR"}],
                "bufferViews": [{"buffer": 0, "byteLength": len(punkty)},
                                {"buffer": 0, "byteOffset": len(punkty), "byteLength": len(n)}]}, punkty + n)


def trojkaty(stl: bytes) -> list[tuple]:
    ile = struct.unpack_from("<I", stl, 80)[0]
    assert len(stl) == 84 + 50 * ile
    return [t[3:12] for t in struct.iter_unpack("<12fH", stl[84:])]


def _stl(d: bytes) -> list[tuple]:
    return trojkaty(bryly.zamien(d, "stl", K._draco))


def test_model_na_druk_z_przesunieciem_i_odbiciem(tmp_path):
    p = tmp_path / "część.glb"
    p.write_bytes(trojkat({"translation": [10, 0, 0], "scale": [2, 2, 2]}))
    assert trojkaty(zamien(p, "stl").read_bytes()) == [(10, 0, 0, 12, 0, 0, 10, 2, 0)]
    # lustrzane odbicie odwraca kolejność punktów, żeby ściana dalej patrzyła na zewnątrz
    assert _stl(trojkat({"scale": [-1, 1, 1]})) == [(0, 0, 0, 0, 1, 0, -1, 0, 0)]
    assert _stl(trojkat(wezly=[{"children": [1], "rotation": [0, 0, math.sin(math.pi / 4), math.cos(math.pi / 4)]},
                               {"mesh": 0, "translation": [5, 0, 0]}]))[0][:3] == pytest.approx((0, 5, 0), abs=1e-6)
    pas = struct.pack("<12f", 0, 0, 0, 1, 0, 0, 0, 1, 0, 1, 1, 0)
    assert _stl(trojkat(tryb=5, numery=(0, 1, 2, 3), punkty=pas)) == [(0, 0, 0, 1, 0, 0, 0, 1, 0), (0, 1, 0, 1, 0, 0, 1, 1, 0)]


def test_okragle_liczby_w_obj_nie_gubia_zer(tmp_path):
    p = tmp_path / "hala.glb"
    p.write_bytes(trojkat(punkty=struct.pack("<9f", 0, 0, 0, 100000, 0, 0, 0, 250000, 1000)))
    obj = zamien(p, "obj").read_text()
    assert "v 100000 0 0\n" in obj and "v 0 250000 1000\n" in obj and obj.endswith("f 1 2 3\n")
    assert K.skala_ffmpeg(("proc", 100.0)).count("iw*1)") == 1 and K.skala_ffmpeg(("dluzszy", 10000)).count("10000") == 2


def test_uszkodzony_model_daje_powod(tmp_path):
    caly = trojkat()
    p = tmp_path / "model.glb"
    rzadkie = {"sparse": {"count": 1, "indices": {"bufferView": 1, "componentType": 5122}, "values": {"bufferView": 0}}}
    for dane, powod in ((caly[:-20], "ucięty: ma"), (b"<html>404 Not Found</html>", "to nie jest plik GLB"),
                        (trojkat(numery=(0, 1, 9)), "nieistniejący punkt"), (trojkat(tryb=1), "żadnego trójkąta"),
                        (trojkat(numery=(0, 1)), "niepełny trójkąt"), (trojkat({"children": [0]}), "złe drzewo"),
                        (trojkat(punkty=struct.pack("<9f", 0, 0, 0, math.inf, 0, 0, 0, 1, 0)), "nieskończonym"),
                        (trojkat(dodatki={"count": 900}), "nie zgadza się z danymi"),
                        (trojkat(dodatki={"count": 6_000_000}), "za dużo punktów"),
                        (trojkat(dodatki={"bufferView": None, "count": 500_000}), "siatka bez danych"),
                        (trojkat(dodatki={"bufferView": 7}), "brakujące dane"), (trojkat(dodatki=rzadkie), "zły typ poprawek"),
                        (caly.replace(b'"meshes"', b'"meshes '), "opis sceny"), (b"", "plik jest pusty")):
        p.write_bytes(dane)
        odmowa(p, "stl", rf"model\.glb: .*{powod}")
    kopie = glb({"nodes": [{"mesh": 0}] * 1001, "meshes": [{"primitives": [{"attributes": {"POSITION": 0}}]}],
                 "accessors": [{"bufferView": 0, "componentType": 5126, "count": 9000, "type": "VEC3"}],
                 "bufferViews": [{"buffer": 0, "byteLength": 108_000}]}, TROJKAT * 3000)
    with pytest.raises(K.Blad, match="za dużo punktów"):            # mały plik, tysiąc kopii siatki
        bryly.zamien(kopie, "stl", K._draco)


def test_siatka_z_poprawkami_i_na_szkielecie():
    d = trojkat()
    j = json.loads(d[20:20 + struct.unpack_from("<I", d, 12)[0]])
    dane = TROJKAT + struct.pack("<3H", 0, 1, 2)
    j["bufferViews"] += [{"buffer": 0, "byteOffset": 44, "byteLength": 1}, {"buffer": 0, "byteOffset": 48, "byteLength": 12}]
    j["accessors"][0]["sparse"] = {"count": 1, "indices": {"bufferView": 2, "componentType": 5121}, "values": {"bufferView": 3}}
    assert _stl(glb(j, dane + b"\0\0\x01\0\0\0" + struct.pack("<3f", 9, 9, 9))) == [(0, 0, 0, 9, 9, 9, 0, 1, 0)]
    # kość przesunięta o 7 w górę zabiera ze sobą punkty, które do niej należą w połowie
    j = json.loads(d[20:20 + struct.unpack_from("<I", d, 12)[0]])
    j["nodes"] = [{"mesh": 0, "skin": 0}, {"translation": [0, 0, 7]}, {}]
    j["scenes"] = [{"nodes": [0, 1, 2]}]
    j["skins"] = [{"joints": [1, 2]}]
    j["bufferViews"] += [{"buffer": 0, "byteOffset": 44, "byteLength": 12}, {"buffer": 0, "byteOffset": 56, "byteLength": 48}]
    j["accessors"] += [{"bufferView": 2, "componentType": 5121, "count": 3, "type": "VEC4"},
                       {"bufferView": 3, "componentType": 5126, "count": 3, "type": "VEC4"}]
    j["meshes"][0]["primitives"][0]["attributes"].update(JOINTS_0=2, WEIGHTS_0=3)
    kosci = bytes([0, 1, 0, 0] * 3) + struct.pack("<12f", 1, 0, 0, 0, .5, .5, 0, 0, 0, 1, 0, 0)
    assert _stl(glb(j, dane + b"\0\0" + kosci)) == [(0, 0, 7, 1, 0, 3.5, 0, 1, 0)]


@pytest.mark.parametrize("ct,fmt,indeks", [(5120, "b", -1), (5122, "h", -10), (5126, "f", math.nan), (5126, "f", math.inf)])
def test_model_z_niedozwolonymi_indeksami_kosci(tmp_path, ct, fmt, indeks):
    d = trojkat()
    j = json.loads(d[20:20 + struct.unpack_from("<I", d, 12)[0]])
    j["nodes"] = [{"mesh": 0, "skin": 0}, {}]
    j["scenes"] = [{"nodes": [0, 1]}]
    j["skins"] = [{"joints": [1]}]
    kosci = struct.pack("<12" + fmt, *([indeks, 0, 0, 0] * 3))
    j["bufferViews"] += [{"buffer": 0, "byteOffset": 44, "byteLength": len(kosci)},
                         {"buffer": 0, "byteOffset": 44 + len(kosci), "byteLength": 48}]
    j["accessors"] += [{"bufferView": 2, "componentType": ct, "count": 3, "type": "VEC4"},
                       {"bufferView": 3, "componentType": 5126, "count": 3, "type": "VEC4"}]
    j["meshes"][0]["primitives"][0]["attributes"].update(JOINTS_0=2, WEIGHTS_0=3)
    p = tmp_path / "stawy.glb"
    p.write_bytes(glb(j, TROJKAT + struct.pack("<3Hxx", 0, 1, 2) + kosci + struct.pack("<12f", *([1, 0, 0, 0] * 3))))
    odmowa(p, "obj", "typ numerów kości")


# wektory z testów meshoptimizera (demo/tests.cpp, MIT)
MESHOPT_TROJKATY = bytes.fromhex("e1f010fe1f3d000a00768756677 8a986658968980169 0000".replace(" ", ""))
MESHOPT_CIAG = bytes.fromhex("d10004cd010407981f00000000")
MESHOPT_PUNKTY = bytes.fromhex("a1eeaaee004b4b4b00004b00007d7d7d00007d0000" + "00" * 20 + "620062")


def test_meshopt_z_wektorow_autorow_i_ucieta_siatka():
    numery = [0, 1, 2, 2, 1, 3, 0, 1, 2, 2, 1, 5, 2, 1, 4]
    assert meshopt.rozpakuj(MESHOPT_TROJKATY, 15, 4, "TRIANGLES", "") == struct.pack("<15I", *numery)
    assert meshopt.rozpakuj(MESHOPT_TROJKATY, 15, 2, "TRIANGLES", "") == struct.pack("<15H", *numery)
    assert meshopt.rozpakuj(MESHOPT_CIAG, 6, 4, "INDICES", "") == struct.pack("<6I", 0, 1, 51, 2, 49, 1000)
    punkty = struct.pack("<24H", *[0] * 6, 300, 0, 0, 0, 500, 0, 0, 300, 0, 0, 0, 500, 300, 300, 0, 0, 500, 500)
    assert meshopt.rozpakuj(MESHOPT_PUNKTY, 4, 12, "ATTRIBUTES", "NONE") == punkty
    v0 = bytes.fromhex("a0" "013f000000585758" "0126000000" "010c00000058" "0108000000" "00000000" "013f000000171817"
                       "0126000000" "010c00000017" "0108000000") + bytes(32)
    assert meshopt.rozpakuj(v0, 4, 12, "ATTRIBUTES", "") == punkty
    assert meshopt._normalne(bytearray([0, 1, 127, 0, 0, 187, 127, 1, 255, 1, 127, 0, 14, 130, 127, 1]), 4) == bytes(
        [0, 1, 127, 0, 0, 159, 82, 1, 255, 1, 127, 0, 1, 130, 241, 1])
    assert meshopt._wykladnicze(bytearray(struct.pack("<4I", 0, 0xFF000003, 0x02FFFFF7, 0xFE7FFFFF))) == struct.pack(
        "<4I", 0, 0x3FC00000, 0xC2100000, 0x49FFFFFE)
    for d, ile, krok, tryb in ((MESHOPT_TROJKATY, 15, 4, "TRIANGLES"), (MESHOPT_CIAG, 6, 4, "INDICES"),
                               (MESHOPT_PUNKTY, 4, 12, "ATTRIBUTES")):
        for uciete in (*(d[:n] for n in range(len(d))), d + b"\0"):
            with pytest.raises(meshopt.Zle):
                meshopt.rozpakuj(uciete, ile, krok, tryb, "")


def test_model_spakowany_draco(tmp_path):
    drc, np = pytest.importorskip("DracoPy"), pytest.importorskip("numpy")
    siatka = drc.encode(np.array([[0, 0, 0], [4, 0, 0], [0, 4, 0], [4, 4, 2]], dtype=np.float32),
                        np.array([[0, 1, 2], [1, 3, 2]], dtype=np.uint32), quantization_bits=16)
    czesc = {"attributes": {"POSITION": 0}, "indices": 1, "extensions": {
        "KHR_draco_mesh_compression": {"bufferView": 0, "attributes": {"POSITION": 0}}}}
    opis = {"extensionsRequired": ["KHR_draco_mesh_compression"], "nodes": [{"mesh": 0}], "meshes": [{"primitives": [czesc]}],
            "accessors": [{"componentType": 5126, "count": 4, "type": "VEC3"}, {"componentType": 5123, "count": 6, "type": "SCALAR"}],
            "bufferViews": [{"buffer": 0, "byteLength": len(siatka)}]}
    p = tmp_path / "spakowany.glb"
    p.write_bytes(glb(opis, siatka))
    punkty = {tuple(round(x, 2) for x in t[i:i + 3]) for t in trojkaty(zamien(p, "stl").read_bytes()) for i in (0, 3, 6)}
    assert punkty == {(0, 0, 0), (4, 0, 0), (0, 4, 0), (4, 4, 2)}
    opis["accessors"][0]["count"] = 5
    p.write_bytes(glb(opis, siatka))
    odmowa(p, "obj", "Draco nie zgadza się")
    opis["accessors"][0]["count"] = 4
    p.write_bytes(glb(opis, siatka[:20].ljust(len(siatka), b"\xff")))
    odmowa(p, "obj", "Draco jest uszkodzona")


# --------------------------------------------------------------------------- PSD

def psd(kanaly: list[bytes], w: int, h: int, *, tryb=3, bity=8, rle=False, psb=False, splaszczony=1, przezroczysty=False) -> bytes:
    duze = "Q" if psb else "I"
    zasob = b"8BIM" + struct.pack(">HHI", 1057, 0, 5) + struct.pack(">IB", 1, splaszczony) + b"\0"
    warstwy = struct.pack(">" + duze + "h", 2, -1) if przezroczysty else b""
    warstwy = struct.pack(">" + duze, len(warstwy)) + warstwy
    if rle:
        from PIL import Image  # noqa: F401
        wiersz = w * bity // 8
        wiersze = [k[i * wiersz:(i + 1) * wiersz] for k in kanaly for i in range(h)]
        spakowane = [b"".join(bytes([257 - 2, x[i]]) if x[i:i + 2] == bytes([x[i]] * 2) else b"\x01" + x[i:i + 2]
                              for i in range(0, len(x), 2)) for x in wiersze]
        dane = struct.pack(">H", 1) + b"".join(struct.pack(">I" if psb else ">H", len(x)) for x in spakowane) + b"".join(spakowane)
    else:
        dane = struct.pack(">H", 0) + b"".join(kanaly)
    return (b"8BPS" + struct.pack(">H6xHIIHH", 2 if psb else 1, len(kanaly), h, w, bity, tryb) + bytes(4)
            + struct.pack(">I", len(zasob)) + zasob + warstwy + dane)


def test_psd_na_png(tmp_path):
    Image = pytest.importorskip("PIL.Image")
    p = tmp_path / "projekt.psd"

    def piksele(dane: bytes) -> list[tuple]:
        p.write_bytes(dane)
        with Image.open(zamien(p, "png")) as im:
            return list(struct.iter_unpack("4B", im.convert("RGBA").tobytes()))
    rgb = [bytes([200, 0]), bytes([100, 0]), bytes([50, 255])]
    assert piksele(psd(rgb, 2, 1)) == [(200, 100, 50, 255), (0, 0, 255, 255)]
    # półprzezroczysta czerwień leży w PSD na białym tle: w PNG wraca czysty kolor
    pol = [bytes([255, 0]), bytes([127, 0]), bytes([127, 0]), bytes([128, 255])]
    assert piksele(psd(pol, 2, 1, przezroczysty=True)) == [(255, 0, 0, 128), (0, 0, 0, 255)]
    # 16 bitów, PSB i kompresja RLE, których Pillow sam nie przeczyta
    glebokie = [struct.pack(">4H", *(x * 257 for x in k)) for k in ((200, 0, 9, 9), (100, 0, 9, 9), (50, 255, 9, 9))]
    wzor = [(200, 100, 50, 255), (0, 0, 255, 255), (9, 9, 9, 255), (9, 9, 9, 255)]
    for psb in (False, True):
        for rle in (False, True):
            assert piksele(psd(glebokie, 2, 2, bity=16, psb=psb, rle=rle)) == wzor, (psb, rle)
    cmyk = [bytes([255, 0]), bytes([255, 255]), bytes([0, 255]), bytes([255, 128])]
    assert piksele(psd(cmyk, 2, 1, tryb=4)) == [(255, 255, 0, 255), (0, 128, 128, 255)]
    psb = tmp_path / "plakat.psb"
    psb.write_bytes(psd(rgb, 2, 1, psb=True))
    assert zamien(psb, "jpg").name == "plakat.jpg"


def test_zepsuty_psd_mowi_co_jest_nie_tak(tmp_path):
    pytest.importorskip("PIL.Image")
    p = tmp_path / "projekt.psd"
    kanaly = [bytes(64)] * 3
    calosc = psd(kanaly, 8, 8, rle=True)
    for dane, powod in ((psd(kanaly, 8, 8, splaszczony=0), "Maksymalizuj zgodność"), (calosc[:-30], "PSD jest ucięty"),
                        (psd([bytes(256)] * 3, 8, 8, bity=32), "32 bitami"), (psd(kanaly, 8, 8, tryb=9), "trybie Lab"),
                        (psd(kanaly, 0, 8), "zerowy wymiar"), (b"8BPS" + bytes(30), "nieznana wersja")):
        p.write_bytes(dane)
        odmowa(p, "png", rf"projekt\.psd: .*{powod}")


# --------------------------------------------------------------------------- obrazy i zdjęcia w PDF

def _obraz(tmp_path: Path, nazwa: str, w=96, h=64, **kw) -> Path:
    """Cztery różne ćwiartki: pokażą każdy obrót i odbicie."""
    Image = pytest.importorskip("PIL.Image")
    im = Image.new("RGB", (w, h), (200, 200, 40))
    for x, y, kolor in ((0, 0, (200, 40, 40)), (w // 2, 0, (40, 200, 40)), (0, h // 2, (40, 40, 200))):
        im.paste(kolor, (x, y, x + w // 2, y + h // 2))
    im.save(tmp_path / nazwa, **kw)
    return tmp_path / nazwa


@pytest.mark.parametrize("nazwa", ["a.jpg", "a.png", "a.webp", "a.gif", "a.bmp", "a.tiff", "a.ppm", "a.tga"])
def test_uciety_obraz_to_powod_a_nie_szary_obraz(tmp_path, nazwa):
    p = _obraz(tmp_path, nazwa)
    d = p.read_bytes()
    p.write_bytes(d[:len(d) // 2])
    odmowa(p, "qoi", r"a\.\w+: ")
    p.write_bytes(b"<!DOCTYPE html><html>404</html>")
    odmowa(p, "qoi", "nie jest obraz")


def test_opisy_ze_zdjecia_nie_przechodza_bez_exiftoola(tmp_path, monkeypatch):
    """Lekka instalacja nie ma exiftoola: miejsce, komentarz i XMP mają nie trafić do wyniku same z siebie."""
    Image = pytest.importorskip("PIL.Image")
    monkeypatch.setattr(K, "program", lambda n: None)
    exif = Image.Exif()
    exif[0x010F], exif[0x0112] = "TAJNE-Apple", 6
    exif.get_ifd(0x8825)[1] = "TAJNE-GPS"
    zrodla = [_obraz(tmp_path, "z.jpg", exif=exif, comment=b"TAJNE-adres", xmp=b"<x>TAJNE</x>"),
              _obraz(tmp_path, "z.gif", comment=b"TAJNE-adres"),
              _obraz(tmp_path, "z.tiff", tiffinfo={270: "TAJNE", 700: b"<x>TAJNE</x>", 33723: b"TAJNE"})]
    for p in zrodla:
        for na in ("jpg", "png", "webp", "gif", "tiff", "bmp", "pdf"):
            wynik = zamien(p, na, jakosc=90)
            assert b"TAJNE" not in wynik.read_bytes() and b"Exif" not in wynik.read_bytes(), (p.name, na)
    with Image.open(zamien(zrodla[0], "png")) as im:
        assert im.size == (64, 96) and im.convert("RGB").getpixel((5, 5)) == pytest.approx((40, 40, 200), abs=12)


def test_zdjecie_w_pdf_jest_oryginalne_i_stoi_prosto(tmp_path):
    Image = pytest.importorskip("PIL.Image")
    pytest.importorskip("pypdfium2")
    for obrot in range(1, 9):
        exif = Image.Exif()
        exif[0x0112], exif[0x010F] = obrot, "TAJNE"
        p = _obraz(tmp_path, f"tel{obrot}.jpg", exif=exif, quality=95)
        pdf = zamien(p, "pdf")
        d, zrodlo = pdf.read_bytes(), p.read_bytes()
        assert b"TAJNE" not in d and zrodlo[zrodlo.index(b"\xff\xda"):] in d          # te same dane, bez kompresji od nowa
        with Image.open(zamien(p, "png")) as wzor, Image.open(zamien(pdf, "png")) as strona:
            assert strona.size == wzor.size
            w, h = wzor.size
            for x, y in ((w // 4, h // 4), (w * 3 // 4, h // 4), (w // 4, h * 3 // 4), (w * 3 // 4, h * 3 // 4)):
                assert strona.getpixel((x, y)) == pytest.approx(wzor.convert("RGB").getpixel((x, y)), abs=12), obrot


@pytest.mark.parametrize("progresywny", [False, True])
def test_pdf_tylko_z_pierwszego_zdjecia_bez_ukrytych_materialow(tmp_path, progresywny):
    Image = pytest.importorskip("PIL.Image")
    pdfium = pytest.importorskip("pypdfium2")
    exif = Image.Exif()
    exif[0x0112] = 9
    p = _obraz(tmp_path, "motion.jpg", exif=exif, progressive=progresywny)
    oryginal = p.read_bytes()
    assert oryginal.endswith(b"\xff\xd9")
    opis = b"LOKALIZACJA-PRYWATNA"
    komentarz = b"\xff\xfe" + struct.pack(">H", len(opis) + 2) + opis
    p.write_bytes(oryginal[:-2] + komentarz + b"\xff\xd9" + b"DRUGIE-ZDJECIE" + oryginal)
    for pdf, ile in ((zamien(p, "pdf"), 1), (Path(K.polacz([p, p], tmp_path / "para.pdf")["pliki"][0]), 2)):
        dane = pdf.read_bytes()
        assert opis not in dane and b"DRUGIE-ZDJECIE" not in dane
        with pdfium.PdfDocument(pdf) as doc, Image.open(p) as wzor:
            assert len(doc) == ile
            for nr in range(ile):
                strona = doc[nr]
                assert strona.get_size() == pytest.approx((96 * 72 / 150, 64 * 72 / 150))
                obraz = next(strona.get_objects()).get_bitmap(render=False).to_pil().convert("RGB")
                assert obraz.size == wzor.size
                for xy in ((12, 12), (12, 48), (72, 12), (72, 48)):
                    assert obraz.getpixel(xy) == pytest.approx(wzor.getpixel(xy), abs=3)


@pytest.mark.parametrize("dpi", [0, -150])
def test_nieprawidlowe_dpi_nie_tworzy_pdf(tmp_path, dpi, capsys):
    plik = _obraz(tmp_path, "plan.jpg")
    assert K.main([str(plik), "--na", "pdf", "--dpi", str(dpi)]) == 1
    assert "--dpi" in capsys.readouterr().err and not list(tmp_path.glob("*.pdf"))


def test_szeroka_panorama_wchodzi_do_pdf(tmp_path):
    """Ponad 65 500 pikseli szerokości: JPEG tego nie mieści, a strona nie może przekroczyć rozmiaru, który otworzy
    Acrobat."""
    Image, pdfium = pytest.importorskip("PIL.Image"), pytest.importorskip("pypdfium2")
    szum = bytes(zlib.crc32(struct.pack("<I", i)) & 0xFF for i in range(65_501 * 4 * 3))
    Image.frombytes("RGB", (65_501, 4), szum).save(tmp_path / "panorama.png")
    p = _obraz(tmp_path, "zwykle.jpg")
    pdf = Path(K.polacz([tmp_path / "panorama.png", p], tmp_path / "razem.pdf")["pliki"][0])
    doc = pdfium.PdfDocument(pdf)
    assert len(doc) == 2 and max(doc[0].get_size()) <= 14400
    obraz = next(doc[0].get_objects())
    assert obraz.get_bitmap(render=False).to_pil().convert("RGB").tobytes() == szum
    assert doc[1].get_size() == pytest.approx((96 * 72 / 150, 64 * 72 / 150))


# --------------------------------------------------------------------------- strony PDF

def pdf_z_ramka(ramka: str, dziedziczona=False, stron=1) -> bytes:
    klucz = f"/MediaBox [{ramka}]"
    obiekty = ["<< /Type /Catalog /Pages 2 0 R >>",
               f"<< /Type /Pages /Kids [{' '.join(f'{3 + i} 0 R' for i in range(stron))}] /Count {stron} "
               f"{klucz if dziedziczona else ''} >>",
               *[f"<< /Type /Page /Parent 2 0 R {'' if dziedziczona else klucz} >>"] * stron]
    s, miejsca = "%PDF-1.4\n", []
    for i, o in enumerate(obiekty, 1):
        miejsca.append(len(s))
        s += f"{i} 0 obj\n{o}\nendobj\n"
    x = len(s)
    s += f"xref\n0 {len(obiekty) + 1}\n0000000000 65535 f \n" + "".join(f"{m:010d} 00000 n \n" for m in miejsca)
    return (s + f"trailer\n<< /Size {len(obiekty) + 1} /Root 1 0 R >>\nstartxref\n{x}\n%%EOF\n").encode()


def test_strona_pdf_bez_rozmiaru_albo_uciety_plik_daje_powod(tmp_path, po_angielsku):
    pytest.importorskip("pypdfium2"), pytest.importorskip("PIL.Image")
    p = tmp_path / "plan.pdf"
    for ramka in ("0 0 0 0", "0 0 0 100", "0 0 1" + "0" * 40 + " 100"):
        for dziedziczona in (False, True):
            p.write_bytes(pdf_z_ramka(ramka, dziedziczona))
            odmowa(p, "png", "Page 1 in the PDF has an invalid size")
    p.write_bytes(pdf_z_ramka("0 0 612 792", dziedziczona=True))                       # prawdziwy Letter to nie błąd
    assert _wymiary(zamien(p, "png", dpi=72)) == (612, 792)
    p.write_bytes(pdf_z_ramka("0 0 200 100")[:-60])
    odmowa(p, "png", "The PDF is truncated")
    p.write_bytes(b"<html>404</html>")
    odmowa(p, "jpg", "Cannot open the PDF")


def _wymiary(p: Path) -> tuple[int, int]:
    from PIL import Image
    with Image.open(p) as im:
        return im.size


def test_za_duzy_zakres_konczy_sie_na_ostatniej_stronie(tmp_path):
    assert K.strony_lista("1-9999999999", 3) == [1, 2, 3] == K.strony_lista("2-" + "9" * 5000 + ",1", 3)
    with pytest.raises(K.Blad, match="nie wybiera żadnej"):
        K.strony_lista("7-9999999999", 3)
    assert len(K.strony_lista("1-9999999999", None)) == 100_000                         # liczba stron nieznana
    assert K.strony_lista("250000-9999999999", None) == [250_000]
    assert K._zakresy(K.strony_lista("1-9999999999", None)) == "1-100000"               # mieści się w wierszu poleceń
    pytest.importorskip("pypdfium2"), pytest.importorskip("PIL.Image")
    p = tmp_path / "umowa.pdf"
    p.write_bytes(pdf_z_ramka("0 0 100 100", stron=3))
    w = K.konwertuj(p, "png", opt=K.Opcje(strony="2-9999999999", dpi=36))
    assert [Path(x).name for x in w["pliki"]] == ["umowa-02.png", "umowa-03.png"]


# --------------------------------------------------------------------------- SVG

KOLO = '<svg xmlns="http://www.w3.org/2000/svg" width="100" height="60"><rect width="50" height="60" fill="#0a0"/></svg>'


def test_svg_na_obraz_i_powody_odmowy(tmp_path):
    if K.trasa("svg", "png") is None or not K._jest_modul("PIL"):
        pytest.skip("bez silnika SVG albo bez Pillow")
    from PIL import Image
    p = tmp_path / "znak żółty.svg"
    p.write_text(KOLO, encoding="utf-8")
    with Image.open(zamien(p, "png", rozmiar="50%")) as im:
        assert im.size == (50, 30) and im.convert("RGBA").getpixel((5, 5)) == (0, 170, 0, 255)
        assert im.convert("RGBA").getpixel((45, 5))[3] == 0
    for tresc, powod in (
            (KOLO.replace("</svg>", ""), "SVG jest uszkodzony"), ("<html><body/></html>", "nie wygląda na SVG"),
            ('<svg xmlns="http://www.w3.org/2000/svg" width="9" height="9"/>', "pusty obraz"),
            (KOLO.replace("<rect", '<image href="/etc/tajne.png" width="9" height="9"/><rect'), "z innego pliku"),
            (KOLO.replace("<rect", '<image href="http://example.com/a.png" width="9" height="9"/><rect'), "z internetu")):
        p.write_text(tresc, encoding="utf-8")
        odmowa(p, "png", powod)


@pytest.mark.parametrize("atrybuty", ['href="#a" xlink:href="obok.png"', 'xlink:href="#a" href="obok.png"'])
def test_svg_zewnetrzny_obraz_takze_w_drugim_atrybucie(tmp_path, atrybuty):
    p = tmp_path / "rysunek.svg"
    p.write_text(f'<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink">'
                 f'<image {atrybuty}/></svg>', encoding="utf-8")
    for przegladarka in (False, True):
        with pytest.raises(K.Blad, match="obok.png"):
            K.sprawdz_svg(p, przegladarka)


def test_svg_z_podpisami_html_rysuje_przegladarka(tmp_path, monkeypatch):
    p = tmp_path / "schemat.svg"
    p.write_text(KOLO.replace("</svg>", "<foreignObject width='50' height='50'><p xmlns='http://www.w3.org/1999/xhtml'>"
                                        "Start</p></foreignObject></svg>"), encoding="utf-8")
    monkeypatch.setattr(K, "_graf", lambda: {"svg": [("png", 1.0, "ffmpeg"), ("png", 1.2, "chromium"), ("png", 0.8, "resvg")]})
    monkeypatch.setattr(K.silnik("chromium"), "zamien", lambda s, d, *_: [d.write_bytes(b"x") and d][:1])
    assert K._krok("svg", "png", "resvg", p, tmp_path / "a.png", K.Opcje(), tmp_path)[1] == "chromium"
    monkeypatch.setattr(K, "_graf", lambda: {"svg": [("png", 0.8, "resvg")]})
    monkeypatch.setattr(K, "chromium", lambda: None)
    with pytest.raises(K.Blad, match=r"foreignObject.*Google Chrome"):
        K._krok("svg", "png", "resvg", p, tmp_path / "b.png", K.Opcje(), tmp_path)


# --------------------------------------------------------------------------- czcionki

def test_czcionka_na_strone_i_z_powrotem(tmp_path):
    ttLib = pytest.importorskip("fontTools.ttLib")
    pytest.importorskip("brotli")
    zrodlo = tmp_path / "krój.woff2"
    zrodlo.write_bytes((REPO / "hq/web/fonts/kroje/russo-one-latin-400-normal.woff2").read_bytes())
    ttf = zamien(zrodlo, "ttf")
    assert ttf.read_bytes()[:4] == b"\0\1\0\0" and ttf.stat().st_size > zrodlo.stat().st_size
    nowy = zamien(ttf, "woff2")
    assert nowy.name == "krój-2.woff2" and nowy.read_bytes()[:4] == b"wOF2"
    assert nowy.stat().st_size < zrodlo.stat().st_size * 1.1
    a, b = ttLib.TTFont(zrodlo), ttLib.TTFont(nowy)
    assert a.getBestCmap() == b.getBestCmap() and len(a.getGlyphOrder()) == len(b.getGlyphOrder())
    odmowa(zrodlo, "otf", "w środku jest czcionka TTF: zapisz ją jako ttf")
    for dane in (ttf.read_bytes()[:-200], b"<html>404</html>", b""):
        zly = tmp_path / "zly.ttf"
        zly.write_bytes(dane)
        odmowa(zly, "woff2", r"zly\.ttf: czcionka jest uszkodzona")


# --------------------------------------------------------------------------- venv konwertera przy pierwszym użyciu

def test_sam_brotli_nie_wystarcza_do_czcionek(tmp_path, monkeypatch):
    tt = pytest.importorskip("fontTools.ttLib")
    pytest.importorskip("brotli")
    src = tmp_path / "font.woff2"
    src.write_bytes((REPO / "hq/web/fonts/kroje/russo-one-latin-400-normal.woff2").read_bytes())
    with monkeypatch.context() as m:
        m.setitem(sys.modules, "fontTools", None)
        m.setitem(sys.modules, "fontTools.ttLib", None)
        m.setenv("JARVO_KONWERTER_PYTHON", sys.executable)
        ttf = zamien(src, "ttf")
    with tt.TTFont(ttf) as wynik, tt.TTFont(src) as zrodlo:
        assert wynik.getBestCmap() == zrodlo.getBestCmap()


def test_biblioteki_konwertera_przychodza_same_przy_pierwszej_zamianie(tmp_path, monkeypatch):
    """Lekka instalacja: brak biblioteki nie odsyła do dodatków, tylko instaluje venv konwertera i kończy zamianę
    w jego Pythonie. Tu jego rolę gra ten Python, a uv nie rusza."""
    pytest.importorskip("fontTools")

    class Blad(RuntimeError):
        pass
    zainstalowane = []

    class Pu:
        BladPrzyUzyciu = Blad
        gotowy_venv = staticmethod(lambda u, n: {"python": sys.executable} if zainstalowane else None)
        opis_venvu = staticmethod(lambda u, n: {"venv": n})
        venv = staticmethod(lambda u, n, log: zainstalowane.append(n) or {"python": sys.executable})
    monkeypatch.setattr(K, "_przy_uzyciu", lambda: (Pu, None))
    monkeypatch.setattr(K, "_jest_modul", lambda *n: False)
    monkeypatch.setattr(K, "program", lambda n: None)
    monkeypatch.setattr(K, "chromium", lambda: None)
    assert K.trasa("ttf", "woff2") == [("ttf", "woff2", "czcionki")] and K.trasa("svg", "png") == [("svg", "png", "resvg")]
    assert K.trasa("pdf", "png") == [("pdf", "png", "pdfium")] and not zainstalowane      # samo pytanie nic nie pobiera
    p = tmp_path / "zly.ttf"
    p.write_bytes(b"ttcf")
    with pytest.raises(K.Blad, match=r"kilka czcionek \(TTC\)"):
        zamien(p, "woff2")
    assert zainstalowane == ["konwerter"]

    monkeypatch.setattr(Pu, "gotowy_venv", staticmethod(lambda u, n: None))
    monkeypatch.setattr(Pu, "venv", staticmethod(lambda u, n, log: (_ for _ in ()).throw(Blad("brak sieci"))))
    with pytest.raises(K.Blad, match="Biblioteki konwertera: brak sieci"):
        zamien(p, "woff2")


def test_cli_angielski_i_uszkodzony_plik_to_kod_1(tmp_path, po_angielsku):
    p = tmp_path / "broken.srt"
    p.write_text("<html>404 Not Found</html>")
    r = subprocess.run([sys.executable, "-I", "-X", "utf8", K.__file__, str(p), "--na", "vtt"], capture_output=True, text=True,
                       encoding="utf-8", timeout=60)
    assert r.returncode == 1 and r.stderr.strip() == "✗ broken.srt: these are not SRT, VTT or ASS subtitles"
    assert [x.name for x in tmp_path.iterdir() if x.is_file()] == ["broken.srt"]


def test_formaty_mowia_o_nowych_zamianach():
    f = {x["format"]: x for x in K.formaty()["formaty"]}
    assert all(f[n]["odczyt"] and f[n]["zapis"] for n in ("srt", "vtt", "ass"))
    assert f["glb"]["odczyt"] and not f["glb"]["zapis"] and f["stl"]["zapis"] and not f["stl"]["odczyt"]
    assert {x["format"] for x in K.cele("glb")} == {"stl", "obj"}
