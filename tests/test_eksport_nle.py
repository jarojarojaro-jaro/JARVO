"""Przekazanie montażu z edytora HQ do programów montażowych (hq/plugin/eksport_nle.py, projekt.py eksport-nle)."""

from __future__ import annotations

import importlib.util
import json
import shutil
import subprocess
import xml.etree.ElementTree as ET
from fractions import Fraction
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("jarvo_hq_eksport_nle_test", ROOT / "hq" / "plugin" / "eksport_nle.py")
nle = importlib.util.module_from_spec(spec)
spec.loader.exec_module(nle)

INFO = {"a.mp4": {"duration": 20.0, "w": 1920, "h": 1080, "fps": 25, "audio": True, "video": True},
        "b.mp4": {"duration": 6.0, "w": 1080, "h": 1920, "fps": 30000 / 1001, "audio": True, "video": True},
        "plansza.png": {"w": 800, "h": 600, "video": True},
        "muzyka.mp3": {"duration": 60.0, "audio": True, "video": False},
        "lektor.wav": {"duration": 4.0, "audio": True, "video": False}}


def resolve(s: str) -> Path | None:
    return Path(s) if s else None


def os_(proj: dict, tmp: Path, mowa=None) -> dict:
    for c in proj.get("clips", []) + proj.get("audio", []):
        c["src"] = str(tmp / Path(c["src"]).name)
    return nle.os_nle(proj, resolve, info=lambda p: INFO.get(p.name, {}), mowa=mowa or (lambda _p: None), nazwa="film")


def projekt(**kw) -> dict:
    return {"canvas": {"w": 1920, "h": 1080, "fps": 25},
            "clips": [{"id": "c1", "src": "a.mp4", "in": 1.013, "out": 3.0},
                      {"id": "c2", "src": "a.mp4", "in": 7.0, "out": 8.517, "muted": True},
                      {"id": "c3", "src": "plansza.png", "in": 0, "out": 2.0}], "texts": [], "audio": [], **kw}


def ulamek(t: str) -> Fraction:
    assert t.endswith("s")
    return Fraction(t[:-1])


def spine(xml: str) -> list[ET.Element]:
    return list(ET.fromstring(xml.split("\n", 3)[3]).find("library/event/project/sequence/spine"))


def test_fcpxml_ciecia_co_do_klatki(tmp_path):
    o = os_(projekt(), tmp_path)
    xml = nle.fcpxml(o)
    root = ET.fromstring(xml.split("\n", 3)[3])
    assert root.get("version") == "1.10" and xml.startswith('<?xml version="1.0" encoding="UTF-8"?>\n<!DOCTYPE fcpxml>')
    for el in root.iter():                       # każdy czas na osi to całe klatki 1/25 s
        for k in ("offset", "duration"):
            if el.get(k) and el.tag not in ("asset",):
                assert (ulamek(el.get(k)) * 25).denominator == 1, (el.tag, k, el.get(k))
    klipy = spine(xml)
    assert [k.tag for k in klipy] == ["asset-clip", "asset-clip", "video"]
    # klip 1: 1,013–3,0 s pliku → start w 25. klatce pliku, 1,987 s na osi = 50 klatek; dalej bez dziur i nakładek
    assert klipy[0].get("start") == "1s" and klipy[0].get("duration") == "2s"
    assert [ulamek(k.get("offset")) for k in klipy] == [0, 2, Fraction(88, 25)]
    assert klipy[1].get("start") == "7s" and klipy[1].get("duration") == "38/25s" and klipy[1].get("srcEnable") == "video"
    seq = root.find("library/event/project/sequence")
    assert ulamek(seq.get("duration")) == ulamek(klipy[2].get("offset")) + ulamek(klipy[2].get("duration")) == Fraction(138, 25)
    assert root.find("resources/format").get("name") == "FFVideoFormat1080p25"


def test_tempo_i_plik_ntsc_w_ulamkach(tmp_path):
    o = os_(projekt(clips=[{"id": "c1", "src": "b.mp4", "in": 1.0, "out": 3.0},
                           {"id": "c2", "src": "a.mp4", "in": 4.0, "out": 8.0, "speed": 2}]), tmp_path)
    klipy = spine(nle.fcpxml(o))
    assert klipy[0].get("start") == "1001/1000s"           # 30 klatek pliku 29,97 kl./s
    assert klipy[1].get("duration") == "2s" and klipy[1].get("start") == "2s"   # zegar klipu w tempie 2×
    tm = [(p.get("time"), p.get("value")) for p in klipy[1].find("timeMap")]
    assert tm[0] == ("0s", "0s") and ulamek(tm[1][1]) == 2 * ulamek(tm[1][0])
    clip = nle.otio(o)["tracks"]["children"][0]["children"][1]
    assert clip["effects"][0]["OTIO_SCHEMA"] == "LinearTimeWarp.1" and clip["effects"][0]["time_scalar"] == 2.0
    assert clip["source_range"]["duration"]["value"] == 50 and clip["source_range"]["start_time"]["value"] == 100


def test_audio_w_pasach_z_glosnoscia_i_zanikami(tmp_path):
    o = os_(projekt(clips=[{"id": "c1", "src": "a.mp4", "in": 0, "out": 6, "volume": 0.5, "fadeOut": 0.6}],
                    audio=[{"id": "m", "src": "muzyka.mp3", "in": 10, "out": 40, "start": 0, "volume": 0.25,
                            "fadeIn": 1, "fadeOut": 2, "label": "Muzyka"},
                           {"id": "l", "src": "lektor.wav", "in": 0, "out": 3, "start": 1.0}]), tmp_path)
    klip = spine(nle.fcpxml(o))[0]
    assert klip.find("adjust-volume").get("amount") == "-6.0206dB"
    assert klip.find("adjust-volume/param/fadeOut").get("duration") == "3/5s"
    pasy = {a.get("name"): a for a in klip.findall("asset-clip")}
    m, l = pasy["Muzyka"], pasy["lektor.wav"]
    # muzyka przycięta do długości filmu, od 10. sekundy pliku; lektor zachodzi na nią, więc ma własny pas
    assert (m.get("lane"), m.get("offset"), m.get("start"), m.get("duration")) == ("-1", "0s", "10s", "6s")
    assert (l.get("lane"), l.get("offset"), l.get("duration")) == ("-2", "1s", "3s")
    assert m.find("adjust-volume").get("amount") == "-12.0412dB"
    assert [(f.tag, f.get("duration")) for f in m.find("adjust-volume/param")] == [("fadeIn", "1s"), ("fadeOut", "2s")]
    assert l.find("adjust-volume") is None                      # głośność 1 bez zaniku: nic do zapisania
    sciezki = nle.otio(o)["tracks"]["children"]
    assert [s["kind"] for s in sciezki] == ["Video", "Audio", "Audio", "Audio"]
    assert sciezki[2]["children"][0]["metadata"]["jarvo"] == {"glosnosc": 0.25, "narastanie": 1.0, "wyciszanie": 2.0, "id": "m"}
    assert sciezki[3]["children"][0]["OTIO_SCHEMA"] == "Gap.1" and sciezki[3]["children"][0]["source_range"]["duration"]["value"] == 25


def test_przejscia_jako_cross_dissolve(tmp_path):
    o = os_(projekt(clips=[{"id": "c1", "src": "a.mp4", "in": 2, "out": 4, "transition": {"type": "fade", "dur": 0.5}},
                           {"id": "c2", "src": "a.mp4", "in": 8, "out": 10, "transition": {"type": "slideleft", "dur": 0.4}},
                           {"id": "c3", "src": "a.mp4", "in": 12, "out": 14}]), tmp_path)
    el = spine(nle.fcpxml(o))
    assert [e.tag for e in el] == ["asset-clip", "transition", "asset-clip", "transition", "asset-clip"]
    # 0,5 s przy 25 kl./s = parzyste 12 klatek (jak przejscia_osi edytora): 6 przed cięciem w 2 s, 6 za nim
    assert (el[1].get("offset"), el[1].get("duration")) == ("44/25s", "12/25s")
    assert (el[3].get("offset"), el[3].get("duration")) == ("19/5s", "2/5s")
    assert el[1].find("filter-video").get("name") == "Cross Dissolve"
    v1 = nle.otio(o)["tracks"]["children"][0]["children"]
    assert [c["OTIO_SCHEMA"] for c in v1] == ["Clip.2", "Transition.1", "Clip.2", "Transition.1", "Clip.2"]
    assert v1[1]["transition_type"] == "SMPTE_Dissolve" and v1[1]["in_offset"]["value"] == v1[1]["out_offset"]["value"] == 6
    assert any("slideleft" in b and "cross dissolve" in b for b in o["braki"])
    assert not any("„fade”" in b for b in o["braki"])


def test_napisy_srt_vtt_i_caption(tmp_path):
    o = os_(projekt(texts=[{"text": "Cześć wszystkim", "start": 0.2, "end": 1.513, "cap": True},
                           {"text": "Q&A --> <montaż>\n\n  druga linia", "start": 1.6, "end": 2.5, "cap": True},
                           {"text": "TYTUŁ", "start": 3, "end": 4}]), tmp_path)
    # pusta linia zakończyłaby napis, a „-->” w tekście czytnik wziąłby za linię czasu
    assert nle.srt(o) == ("1\n00:00:00,200 --> 00:00:01,520\nCześć wszystkim\n\n"
                          "2\n00:00:01,600 --> 00:00:02,520\nQ&A → <montaż>\ndruga linia\n\n")
    assert nle.vtt(o) == ("WEBVTT\n\n00:00:00.200 --> 00:00:01.520\nCześć wszystkim\n\n"
                          "00:00:01.600 --> 00:00:02.520\nQ&amp;A --&gt; &lt;montaż&gt;\ndruga linia\n\n")
    xml = nle.fcpxml(o)
    root = ET.fromstring(xml.split("\n", 3)[3])
    caps = root.findall(".//caption")
    assert [c.find("text/text-style").text for c in caps] == ["Cześć wszystkim", "Q&A --> <montaż>\ndruga linia"]
    assert caps[0].get("role") == "iTT?captionFormat=ITT.pl" and caps[0].get("lane") == "1"   # ITT albo CEA608
    tytul = root.find(".//title")
    assert tytul.find("text/text-style").text == "TYTUŁ" and tytul.get("lane") == "2"
    ids = [e.get("id") for e in root.iter() if e.get("id")]
    assert len(ids) == len(set(ids))                          # zasoby i style tekstu bez powtórzonych id
    # projekt bez napisów (cap) oddaje w SRT wszystkie teksty
    o2 = os_(projekt(texts=[{"text": "TYTUŁ", "start": 3, "end": 4}]), tmp_path)
    assert nle.srt(o2) == "1\n00:00:03,000 --> 00:00:04,000\nTYTUŁ\n\n"


def test_otio_schemat_i_dlugosc_sciezek(tmp_path):
    o = os_(projekt(clips=[{"id": "c1", "src": "a.mp4", "in": 0, "out": 2, "transition": {"type": "fade", "dur": 0.5}},
                           {"id": "c2", "src": "plansza.png", "in": 0, "out": 3}],
                    audio=[{"src": "lektor.wav", "in": 0, "out": 2, "start": 2.5}],
                    texts=[{"text": "Napis", "start": 0, "end": 1, "cap": True}],
                    notes=[{"id": "n1", "t": 1.0, "text": "krócej", "done": False}]), tmp_path)
    t = json.loads(nle.tresc(o, "otio"))
    assert t["OTIO_SCHEMA"] == "Timeline.1" and t["tracks"]["OTIO_SCHEMA"] == "Stack.1"
    znane = {"Timeline.1", "Stack.1", "Track.1", "Clip.2", "Gap.1", "Transition.1", "ExternalReference.1",
             "RationalTime.1", "TimeRange.1", "Marker.2", "LinearTimeWarp.1"}

    def wszystkie(x):
        if isinstance(x, dict):
            if "OTIO_SCHEMA" in x:
                yield x
            for v in x.values():
                yield from wszystkie(v)
        elif isinstance(x, list):
            for v in x:
                yield from wszystkie(v)

    assert {x["OTIO_SCHEMA"] for x in wszystkie(t)} <= znane
    for s in t["tracks"]["children"]:            # przejście nie zajmuje miejsca: ścieżki kończą się z filmem lub wcześniej
        dl = sum(c["source_range"]["duration"]["value"] for c in s["children"] if c["OTIO_SCHEMA"] != "Transition.1")
        assert dl <= o["klatki"]
    v1 = t["tracks"]["children"][0]["children"]
    assert v1[0]["media_references"]["DEFAULT_MEDIA"]["target_url"] == (tmp_path / "a.mp4").as_uri()
    assert sum(c["source_range"]["duration"]["value"] for c in v1 if c["OTIO_SCHEMA"] == "Clip.2") == 125
    kolory = sorted(m["color"] for m in t["tracks"]["markers"])
    assert kolory == ["BLUE", "RED", "YELLOW"]                 # rozdział, otwarta uwaga, napis


def test_otio_czyta_biblioteka_opentimelineio(tmp_path):
    otio = pytest.importorskip("opentimelineio")
    o = os_(projekt(clips=[{"id": "c1", "src": "a.mp4", "in": 0, "out": 2, "transition": {"type": "fade", "dur": 0.5}},
                           {"id": "c2", "src": "a.mp4", "in": 5, "out": 9, "speed": 2}],
                    audio=[{"src": "muzyka.mp3", "in": 0, "out": 10, "start": 0}]), tmp_path)
    tl = otio.adapters.read_from_string(nle.tresc(o, "otio"), "otio_json")
    assert tl.tracks[0].duration().value == o["klatki"] == 100


def test_folder_przekazania_z_notatka(tmp_path):
    for n in ("a.mp4", "muzyka.mp3"):
        (tmp_path / n).write_bytes(b"x" * 10)
    (tmp_path / "pamiec").mkdir()
    luty = {}

    def wypiecz(grade) -> Path:                  # zamiast edytor.kolor_lut_plik: plik w pamięci podręcznej
        p = tmp_path / "pamiec" / f"{len(luty)}.cube"
        p.write_text(f"LUT_3D_SIZE 2\n# {json.dumps(grade, sort_keys=True)}\n", encoding="utf-8")
        luty[p.name] = grade
        return p

    proj = projekt(clips=[{"id": "c1", "src": "a.mp4", "in": 0, "out": 2, "fit": "blur", "voice": "sredni",
                           "color": {"contrast": 20}},
                          {"id": "c2", "src": "a.mp4", "in": 4, "out": 6, "color": {"contrast": 20}},
                          {"id": "c3", "src": "a.mp4", "in": 8, "out": 9, "color": {"contrast": 20, "wejscie": "hlg"}}],
                   audio=[{"src": "muzyka.mp3", "in": 0, "out": 4, "start": 0, "volume": 0.4}],
                   texts=[{"text": "Napis", "start": 0, "end": 1, "cap": True}],
                   typo={"bloki": [{"start": 0.5, "end": 1.5, "slowa": [{"t": 0, "tekst": "Hej"}]}]})
    o = os_(proj, tmp_path)
    kat = tmp_path / "film-nle"
    zwrot = nle.folder_przekazania(o, kat, kopie=True, kolor=wypiecz)
    pliki = sorted(p.relative_to(kat).as_posix() for p in kat.rglob("*") if p.is_file())
    assert pliki == ["NOTATKA.txt", "film.fcpxml", "film.otio", "film.rozdzialy.txt", "film.srt", "film.vtt",
                     "lut/kolor-1.cube", "lut/kolor-2.cube", "media/a.mp4", "media/muzyka.mp3"]
    assert sorted(zwrot) == [p for p in pliki if not p.startswith("media/")]     # do pobrania: bez kopii mediów
    assert len(luty) == 2                        # ten sam kolor dwóch klipów = jedna tablica
    assert (kat / "media" / "a.mp4").as_uri() in (kat / "film.fcpxml").read_text(encoding="utf-8")
    nota = (kat / "NOTATKA.txt").read_text(encoding="utf-8")
    for fraza in ("rozmyte tło", "czysty głos (sredni)", "Typografia słowo po słowie", "lut/kolor-1.cube: kolor klip 1 (c1)",
                  "lut/kolor-1.cube: kolor klip 2 (c2)", "lut/kolor-2.cube: kolor klip 3 (c3)",
                  "Klip 3 (c3): kolor z edytora jako LUT .cube w folderze przekazania (LUT zakłada obraz Rec.709",
                  "bez wyglądu z edytora", "Ciche cięcia", "metadata.jarvo", "media/: kopie materiału", "Final Cut Pro"):
        assert fraza in nota, fraza
    assert "Klip 1 (c1): kolor z edytora jako LUT .cube w folderze przekazania; wykończenie" in nota
    # drugie przekazanie po zmianie projektu: napisy i LUT, których już nie ma, nie zostają w folderze
    proj2 = projekt(clips=[{"id": "c1", "src": "a.mp4", "in": 0, "out": 2, "color": {"contrast": 20}}])
    zwrot = nle.folder_przekazania(os_(proj2, tmp_path), kat, kolor=wypiecz)
    assert zwrot == ["film.fcpxml", "film.otio", "film.rozdzialy.txt", "NOTATKA.txt", "lut/kolor-1.cube"]
    assert not (kat / "film.srt").exists() and not (kat / "lut" / "kolor-2.cube").exists()


def test_folder_przekazania_w_katalogu_filmu_nie_rusza_innych_plikow(tmp_path):
    """-o wskazuje katalog filmu: film, projekt i analiza mowy o tej samej nazwie zostają, znikają tylko pliki
    poprzedniego przekazania, których ten projekt już nie ma."""
    (tmp_path / "a.mp4").write_bytes(b"x" * 10)
    swoje = {"film.mp4": b"film", "film.edycja.json": b"{}", "film.mowa.json": b"{}", "film.zmiany.json": b"{}"}
    for n, b in swoje.items():
        (tmp_path / n).write_bytes(b)
    (tmp_path / "film.srt").write_text("1\n00:00:00,000 --> 00:00:01,000\nstare\n\n", encoding="utf-8")
    nle.folder_przekazania(os_(projekt(), tmp_path), tmp_path)
    assert {n: (tmp_path / n).read_bytes() for n in swoje} == swoje
    assert not (tmp_path / "film.srt").exists() and (tmp_path / "film.fcpxml").is_file()


def test_fcpxml_nazwy_formatow_final_cut_i_znaki_spoza_xml(tmp_path):
    """Nazwa formatu tylko z listy Final Cut (UHD to 3840x2160p, 15 kl./s bez nazwy), a znak sterujący z nazwy pliku
    albo napisu nie psuje XML (Resolve i Final Cut odrzuciłyby cały plik)."""
    INFO["uhd.mov"] = {"duration": 10.0, "w": 3840, "h": 2160, "fps": 30, "audio": True, "video": True}
    INFO["ekran.mp4"] = {"duration": 10.0, "w": 1920, "h": 1080, "fps": 15, "audio": False, "video": True}
    o = os_(projekt(clips=[{"id": "c1", "src": "uhd.mov", "in": 0, "out": 2, "label": "ujęcie\x01 1"},
                           {"id": "c2", "src": "ekran.mp4", "in": 0, "out": 2}],
                    texts=[{"text": "Cześć\x08 wszystkim", "start": 0, "end": 1, "cap": True}]), tmp_path)
    root = ET.fromstring(nle.fcpxml(o).split("\n", 3)[3])
    nazwy = {(f.get("width"), f.get("frameDuration")): f.get("name") for f in root.iter("format")}
    assert nazwy[("3840", "1/30s")] == "FFVideoFormat3840x2160p30" and nazwy[("1920", "1/15s")] is None
    assert spine(nle.fcpxml(o))[0].get("name") == "ujęcie 1"
    assert root.find(".//caption/text/text-style").text == "Cześć wszystkim"


def slowa_mowy() -> dict:
    """90 s mowy: zdanie co 15 s, pierwsze zaczyna się od wtrącenia."""
    words, t = [], 0.0
    zdania = ["No więc dzisiaj pokażę wam montaż.", "Najpierw ustawiamy kadr i światło.", "Potem nagrywamy dźwięk osobno.",
              "Teraz tniemy materiał po słowach.", "Na koniec kolor i napisy.", "Dziękuję za uwagę i do zobaczenia."]
    for z in zdania:
        for i, w in enumerate(z.split()):
            words.append([t + i * 0.4, t + i * 0.4 + 0.3, w])
        t += 15.0
    return {"words": words}


def test_rozdzialy_youtube_z_transkrypcji(tmp_path):
    o = os_(projekt(clips=[{"id": "c1", "src": "a.mp4", "in": 0, "out": 20}, {"id": "c2", "src": "b.mp4", "in": 0, "out": 6}],
                    canvas={"w": 1920, "h": 1080, "fps": 25}), tmp_path)
    # bez transkrypcji i napisów: jeden rozdział (film 26 s nie mieści trzech po 10 s)
    assert nle.rozdzialy_tekst(o) == "0:00 Wstęp\n" and nle.ostrzezenie_rozdzialow(o)
    INFO["dlugi.mp4"] = {"duration": 95.0, "w": 1920, "h": 1080, "fps": 25, "audio": True, "video": True}
    o = os_(projekt(clips=[{"id": "c1", "src": "dlugi.mp4", "in": 0, "out": 90}]), tmp_path, mowa=lambda _p: slowa_mowy())
    r = nle.rozdzialy(o)
    assert r[0]["czas"] == "0:00" and r[0]["tytul"] == "Dzisiaj pokażę wam montaż"     # bez „No więc”
    assert len(r) >= 3 and nle.ostrzezenie_rozdzialow(o) is None
    assert all(b["t"] - a["t"] >= 10 for a, b in zip(r, r[1:])) and 90 - r[-1]["t"] >= 10
    assert all(x["tytul"][0].isupper() for x in r)
    assert nle.rozdzialy_tekst(o).splitlines()[1] == f"{r[1]['czas']} {r[1]['tytul']}"
    assert [m.get("value") for m in ET.fromstring(nle.fcpxml(o).split("\n", 3)[3]).iter("chapter-marker")] == [x["tytul"] for x in r]


def test_slowa_rozdzialow_ida_za_cieciami(tmp_path):
    """Wycięty początek nagrania przesuwa rozdziały na zegar gotowego filmu (czas osi, nie pliku)."""
    INFO["dlugi.mp4"] = {"duration": 95.0, "w": 1920, "h": 1080, "fps": 25, "audio": True, "video": True}
    o = os_(projekt(clips=[{"id": "c1", "src": "dlugi.mp4", "in": 15, "out": 90}]), tmp_path, mowa=lambda _p: slowa_mowy())
    assert o["slowa"][0]["tekst"] == "Najpierw" and o["slowa"][0]["start"] == pytest.approx(0.0)
    assert nle.rozdzialy(o)[0]["tytul"] == "Najpierw ustawiamy kadr i światło"


def test_bledny_projekt_jak_przy_eksporcie(tmp_path):
    with pytest.raises(ValueError, match="pusta"):
        os_(projekt(clips=[]), tmp_path)


@pytest.mark.skipif(not (shutil.which("ffmpeg") and shutil.which("ffprobe")), reason="brak ffmpeg")
def test_projekt_py_eksport_nle(tmp_path, capsys):
    pspec = importlib.util.spec_from_file_location("projekt", ROOT / "profiles" / "jarvo-wideo" / "scripts" / "projekt.py")
    pr = importlib.util.module_from_spec(pspec)
    pspec.loader.exec_module(pr)
    film = tmp_path / "film.mp4"
    subprocess.run(["ffmpeg", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "testsrc2=s=320x240:r=25:d=3",
                    "-f", "lavfi", "-i", "sine=d=3", "-shortest", "-pix_fmt", "yuv420p", str(film)], check=True)
    pr.save(film, {"version": 1, "canvas": {"w": 320, "h": 240, "fps": 25}, "audio": [],
                   "clips": [{"id": "c1", "src": str(film), "kind": "video", "in": 0, "out": 1, "transition": {"type": "fade", "dur": 0.4}},
                             {"id": "c2", "src": str(film), "kind": "video", "in": 2, "out": 3}],
                   "texts": [{"id": "t1", "text": "Hej", "start": 0, "end": 1, "cap": True}]})
    poprawiony = "1\n00:00:00,000 --> 00:00:01,000\nHej, poprawione ręcznie\n\n"
    film.with_suffix(".srt").write_text(poprawiony, encoding="utf-8")       # napisy.py: SRT do korekty obok filmu
    for fmt in nle.FORMATY:
        assert pr.main(["eksport-nle", str(film), "--format", fmt]) == 0
        assert film.with_name("film" + nle.OBOK_FILMU[fmt]).is_file()
    assert film.with_suffix(".srt").read_text(encoding="utf-8") == poprawiony and not film.with_suffix(".vtt").exists()
    assert film.with_name("film.edytor.srt").read_text(encoding="utf-8").endswith("Hej\n\n")
    assert pr.main(["eksport-nle", str(pr.ed.project_path(film)), "--format", "folder", "-o", str(tmp_path / "nle")]) == 0
    assert (tmp_path / "nle" / "NOTATKA.txt").is_file() and (tmp_path / "nle" / "film.fcpxml").is_file()
    assert (tmp_path / "nle" / "film.srt").is_file()                       # w folderze przekazania bez dopisku
    asset = ET.fromstring(film.with_suffix(".fcpxml").read_text(encoding="utf-8").split("\n", 3)[3]).find("resources/asset")
    assert asset.get("hasAudio") == "1" and asset.get("duration") == "3s"   # z ffprobe
    assert "0:00 Hej" in capsys.readouterr().out
