"""Konwerter plików floty (shared/skills/konwersja-plikow): rozmiary, strony, trasy, polecenia silników, CLI.

Silniki (Pillow, ffmpeg, pandoc…) są tu podstawione: trasy i polecenia sprawdzamy bez narzędzi. Prawdziwe konwersje
na końcu, gdy narzędzie jest na maszynie (w obrazie Jarva są wszystkie poza LibreOffice; natywnie test na żywo
tests/live/natywnie_dokumenty.py na zainstalowanym JARVO_ROOT). Natywnie (docs/NATYWNIE.md E04, E07, E09): programy
pełną ścieżką i bez okna konsoli, exiftool z argumentami w UTF-8 z wejścia, PDFium zamiast Ghostscriptu (w tym
procesie albo w Pythonie venvu OCR), LibreOffice właściciela, przejście do Pythona z Pillow.
"""

from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
import zipfile
from pathlib import Path

import pytest

from conftest import load_script

K = load_script("shared/skills/konwersja-plikow/scripts/konwertuj.py")
SKRYPT = Path(K.__file__)

PIL_WEJ = {"jpg", "png", "webp", "heic", "gif", "tiff"}
PIL_WYJ = {"jpg", "png", "webp", "heic", "gif", "tiff", "pdf", "ico"}
ENKODERY = """ V..... libx264   H.264
 V..... libvpx-vp9  VP9
 A..... libmp3lame  MP3
 A..... libopus     Opus
 A..... aac         AAC
"""
DEKODERY = " V..... librsvg  SVG\n"


@pytest.fixture
def silniki(monkeypatch):
    """Ustawia dostępne silniki: silniki({"pandoc", "chromium"}); Pillow i ffmpeg z podstawionymi formatami."""
    pil, ff = K.silnik("pillow"), K.silnik("ffmpeg")
    monkeypatch.setitem(pil.__dict__, "_formaty", (PIL_WEJ, PIL_WYJ))
    monkeypatch.setitem(ff.__dict__, "_kodeki", (ENKODERY, DEKODERY))

    def ustaw(dostepne: set[str]):
        for s in K.SILNIKI:
            monkeypatch.setattr(s, "dostepny", (lambda on: lambda: on)(s.nazwa in dostepne))
        monkeypatch.setattr(K, "soffice", lambda: "/usr/bin/soffice" if "libreoffice" in dostepne else None)
        K._graf.cache_clear()
    yield ustaw
    K._graf.cache_clear()


WSZYSTKIE = {"pillow", "ffmpeg", "pdfium", "qpdf", "pandoc", "chromium"}      # jak natywnie (bez Ghostscriptu)
OBRAZ = {"pillow", "ffmpeg", "ghostscript", "qpdf", "pandoc", "chromium"}     # obraz Jarva bez venvu OCR


# --------------------------------------------------------------------------- rozmiar, strony, nazwy

def test_parse_rozmiar():
    assert K.parse_rozmiar(None) is None
    assert K.parse_rozmiar("1080") == ("dluzszy", 1080)
    assert K.parse_rozmiar("720p") == ("krotszy", 720)
    assert K.parse_rozmiar("50%") == ("proc", 50.0)
    assert K.parse_rozmiar("150%") == ("proc", 100.0)       # nigdy nie powiększa
    assert K.parse_rozmiar("1920 × 1080") == ("pole", 1920, 1080)
    with pytest.raises(K.Blad, match="Zły --rozmiar"):
        K.parse_rozmiar("duży")


def test_nowy_rozmiar_bez_powiekszania():
    assert K.nowy_rozmiar(4000, 3000, ("dluzszy", 1000)) == (1000, 750)
    assert K.nowy_rozmiar(1920, 1080, ("krotszy", 720)) == (1280, 720)
    assert K.nowy_rozmiar(1080, 1920, ("krotszy", 720)) == (720, 1280)       # pionowy film z telefonu
    assert K.nowy_rozmiar(800, 600, ("proc", 50)) == (400, 300)
    assert K.nowy_rozmiar(4000, 1000, ("pole", 1000, 1000)) == (1000, 250)
    assert K.nowy_rozmiar(640, 480, ("dluzszy", 2000)) == (640, 480)          # mniejszy obraz zostaje
    assert K.nowy_rozmiar(640, 480, None) == (640, 480)


def test_skala_ffmpeg():
    assert K.skala_ffmpeg(None) == "scale=trunc(iw/2)*2:trunc(ih/2)*2"         # x264 wymaga parzystych wymiarów
    assert K.skala_ffmpeg(None, parzyste=False) == ""
    s = K.skala_ffmpeg(("krotszy", 720))
    assert "if(gte(iw,ih),-2,trunc((min(720,iw))/2)*2)" in s and s.endswith("flags=lanczos")
    assert "min(480,iw)" in K.skala_ffmpeg(("dluzszy", 480), parzyste=False)
    assert "force_original_aspect_ratio=decrease:force_divisible_by=2" in K.skala_ffmpeg(("pole", 1280, 720))
    assert "iw*0.5" in K.skala_ffmpeg(("proc", 50.0))


def test_strony_lista():
    assert K.strony_lista(None, 10) is None
    assert K.strony_lista("1-3,5,3", 10) == [1, 2, 3, 5]
    assert K.strony_lista("8-", 10) == [8, 9, 10]
    assert K.strony_lista("2-50", 4) == [2, 3, 4]
    with pytest.raises(K.Blad, match="nie wybiera"):
        K.strony_lista("20-", 4)
    with pytest.raises(K.Blad, match="Złe --strony"):
        K.strony_lista("a-b", 4)
    with pytest.raises(K.Blad):
        K.strony_lista("5-2", 10)


def test_wolna_sciezka_nie_nadpisuje(tmp_path):
    p = tmp_path / "a.pdf"
    assert K.wolna_sciezka(p) == p
    p.write_text("x", encoding="utf-8")
    (tmp_path / "a-2.pdf").write_text("x", encoding="utf-8")
    assert K.wolna_sciezka(p) == tmp_path / "a-3.pdf"


def test_format_pliku_i_aliasy():
    assert K.format_pliku(Path("IMG_1.HEIF")) == "heic"
    assert K.format_pliku(Path("a.jpeg")) == "jpg"
    assert K.norm(".Markdown") == "md"
    with pytest.raises(K.Blad, match="Nie znam formatu"):
        K.format_pliku(Path("a.xyz"))
    assert set(K.ALIASY.values()) <= set(K.FORMATY)
    assert {g for g, _, _ in K.FORMATY.values()} == set(K.GRUPY)


def test_cel_sciezka(tmp_path):
    src = tmp_path / "zdjecie.heic"
    assert K.cel_sciezka(src, "jpg", None, None) == tmp_path / "zdjecie.jpg"
    assert K.cel_sciezka(src, "jpg", tmp_path / "out" / "x.png", None) == tmp_path / "out" / "x.jpg"
    assert K.cel_sciezka(src, "jpg", None, tmp_path / "kat") == tmp_path / "kat" / "zdjecie.jpg"
    assert K._baza(Path("krok1-0-umowa-03.png")) == "umowa-03"


# --------------------------------------------------------------------------- trasy

def test_trasy_wielokrokowe(silniki):
    silniki(WSZYSTKIE)
    assert K.trasa("heic", "jpg") == [("heic", "jpg", "pillow")]
    assert K.trasa("md", "pdf") == [("md", "html", "pandoc"), ("html", "pdf", "chromium")]
    assert K.trasa("docx", "pdf") == [("docx", "html", "pandoc"), ("html", "pdf", "chromium")]
    assert K.trasa("md", "png") == [("md", "html", "pandoc"), ("html", "pdf", "chromium"),
                                     ("pdf", "png", "pdfium")]
    assert K.trasa("svg", "webp") == [("svg", "png", "ffmpeg"), ("png", "webp", "pillow")]
    assert K.trasa("mov", "mp3") == [("mov", "mp3", "ffmpeg")]


def test_trasy_bez_bzdur(silniki):
    silniki(WSZYSTKIE)
    assert K.trasa("png", "txt") is None          # tekst tylko z prawdziwego PDF, nie z obrazu przez PDF
    assert K.trasa("pdf", "txt") == [("pdf", "txt", "pdfium")]
    assert K.trasa("pdf", "docx") is None         # z PDF nie robimy Worda
    assert K.trasa("mp4", "pdf") is None
    assert K.trasa("jpg", "jpg") is None          # ten sam format bez opcji: nic do zrobienia
    assert K.trasa("jpg", "jpg", K.Opcje(rozmiar="1080")) == [("jpg", "jpg", "pillow")]
    assert K.trasa("pdf", "pdf", K.Opcje(jakosc=40)) == [("pdf", "pdf", "qpdf")]
    assert all(len(t) <= K.MAX_KROKOW for t in K.trasy("md").values())


def test_pdf_bez_ghostscriptu_i_kolejnosc_silnikow(silniki):
    """E04: strony i tekst PDF przez PDFium; mniejszy PDF: pikepdf, potem Ghostscript (tylko obraz), na końcu qpdf."""
    silniki(WSZYSTKIE | {"ghostscript", "pikepdf"})
    assert K.trasa("pdf", "png") == [("pdf", "png", "pdfium")]          # PDFium tańszy niż zapasowy Ghostscript
    assert K.trasa("pdf", "pdf", K.Opcje(jakosc=40)) == [("pdf", "pdf", "pikepdf")]
    silniki(OBRAZ)                                                      # obraz bez venvu OCR: jak dotąd
    assert K.trasa("pdf", "png") == [("pdf", "png", "ghostscript")]
    assert K.trasa("pdf", "pdf", K.Opcje(jakosc=40)) == [("pdf", "pdf", "ghostscript")]
    silniki({"pillow", "pandoc", "chromium"})                           # bez PDFium, qpdf i Ghostscriptu
    assert K.trasa("pdf", "png") is None and K.trasa("pdf", "pdf", K.Opcje(jakosc=40)) is None
    assert K.trasa("md", "pdf") == [("md", "html", "pandoc"), ("html", "pdf", "chromium")]


def test_libreoffice_wygrywa_i_odblokowuje_arkusze(silniki):
    silniki(WSZYSTKIE)
    assert K.trasa("xlsx", "pdf") is None
    assert "LibreOffice" in K.podpowiedz("xlsx", "pdf")
    assert "tylko inny film" in K.podpowiedz("mp4", "pdf")
    assert "--na txt" in K.podpowiedz("pdf", "docx") and "odczyt-ekranu" in K.podpowiedz("pdf", "docx")
    silniki(WSZYSTKIE | {"libreoffice"})
    assert K.trasa("docx", "pdf") == [("docx", "pdf", "libreoffice")]      # wierniejszy niż pandoc + Chromium
    assert K.trasa("xlsx", "png") == [("xlsx", "pdf", "libreoffice"), ("pdf", "png", "pdfium")]
    assert K.trasa("csv", "xlsx") == [("csv", "xlsx", "libreoffice")]


def test_podpowiedz_bez_chrome_nie_zaslania_innych_powodow(silniki, monkeypatch):
    """Bez Google Chrome rada instalacji przeglądarki jest tylko tam, gdzie przeglądarka by pomogła (druk do PDF,
    SVG → PNG); film → PDF nie uda się także z Chrome (CI natywnie na runnerze bez Chrome: „Brak Google Chrome”
    zamiast „tylko inny film”)."""
    silniki(WSZYSTKIE - {"chromium"})
    monkeypatch.setattr(K, "chromium", lambda: None)
    monkeypatch.setenv("JARVO_CHROME_BRAK", "Brak Google Chrome: zainstaluj go i uruchom polecenie jeszcze raz.")
    assert "tylko inny film" in K.podpowiedz("mp4", "pdf") and "Chrome" not in K.podpowiedz("mp4", "pdf")
    assert "--na txt" in K.podpowiedz("pdf", "docx")
    for z, na in (("md", "pdf"), ("docx", "pdf"), ("svg", "png")):
        assert "Brak Google Chrome: zainstaluj go" in K.podpowiedz(z, na), (z, na)


def test_rada_libreoffice(silniki, monkeypatch):
    silniki(WSZYSTKIE)
    monkeypatch.setattr(K, "program", lambda n: None)
    rada = K.podpowiedz("pptx", "pdf")
    # całe zdanie: jedno „LibreOffice:”, bez zmiennej, której właściciel i tak nie ustawi procesom Jarva
    assert rada == (" Arkusze, prezentacje i stare pliki Office wymagają LibreOffice: zainstaluj go na tym komputerze "
                    "zwykłym instalatorem z libreoffice.org; Jarvo znajdzie go sam (Program Files, Aplikacje, pakiet "
                    "systemu albo /opt), bez żadnych ustawień.")
    assert rada.count("LibreOffice:") == 1 and "JARVO_SOFFICE" not in rada
    # LibreOffice ze snapa w PATH (Ubuntu): skrypt go nie bierze i mówi dlaczego
    monkeypatch.setattr(K, "program", lambda n: "/snap/bin/libreoffice" if n == "libreoffice" else None)
    monkeypatch.setattr(K, "ze_snapa", lambda p: p.startswith("/snap/"))
    rada = K.podpowiedz("xlsx", "pdf")
    assert "snapa" in rada and "apt install libreoffice" in rada and rada.count("LibreOffice:") == 1


def test_bez_silnika_trasa_znika(silniki):
    silniki({"pillow"})
    assert K.trasa("md", "pdf") is None
    assert K.trasa("mp4", "mp3") is None
    assert K.trasa("png", "pdf") == [("png", "pdf", "pillow")]
    fm = K.formaty()
    assert fm["silniki"]["pandoc"] is False and fm["silniki"]["pillow"] is True
    md = next(f for f in fm["formaty"] if f["format"] == "md")
    assert md["odczyt"] is False


def test_cele_pogrupowane(silniki):
    silniki(WSZYSTKIE)
    c = K.cele("mp4")
    grupy = [x["grupa"] for x in c]
    assert grupy == sorted(grupy, key=K.GRUPY.index)
    assert {"mov", "webm", "gif", "mp3", "wav"} <= {x["format"] for x in c}
    assert not {"pdf", "docx", "txt"} & {x["format"] for x in c}
    with pytest.raises(K.Blad):
        K.cele("xyz")


def test_ffmpeg_bez_vp9_i_mp3(silniki, monkeypatch):
    monkeypatch.setitem(K.silnik("ffmpeg").__dict__, "_kodeki", (" A..... aac  AAC\n", ""))
    silniki(WSZYSTKIE)
    assert K.trasa("mp4", "webm") is None and K.trasa("mp4", "mp3") is None
    # FFmpeg bez librsvg (macOS: Martin Riedl, E09): SVG → PNG robi Chromium, a bez niego trasy nie ma
    assert K.trasa("mp4", "m4a") and K.trasa("svg", "png") == [("svg", "png", "chromium")]
    assert K.trasa("svg", "jpg") == [("svg", "png", "chromium"), ("png", "jpg", "pillow")]
    silniki(WSZYSTKIE - {"chromium"})
    assert K.trasa("svg", "png") is None


# --------------------------------------------------------------------------- polecenia silników

def test_ffmpeg_przepakowanie_przed_kodowaniem(silniki):
    silniki(WSZYSTKIE)
    ff = K.silnik("ffmpeg")
    info = {"ok": True, "v": {"codec_name": "h264"}, "a": {"codec_name": "aac"}}
    cmds = ff.polecenia(Path("a.mov"), Path("a.mp4"), "mov", "mp4", K.Opcje(), info)
    assert len(cmds) == 2
    assert "-c" in cmds[0] and cmds[0][cmds[0].index("-c") + 1] == "copy" and "+faststart" in cmds[0]
    assert "libx264" in cmds[1] and cmds[1][cmds[1].index("-crf") + 1] == str(round(35 - 75 * 0.18))
    # rozmiar albo jakość = kodowanie od razu
    cmds = ff.polecenia(Path("a.mov"), Path("a.mp4"), "mov", "mp4", K.Opcje(rozmiar="720p"), info)
    assert len(cmds) == 1 and "min(720,iw)" in cmds[0][cmds[0].index("-vf") + 1]
    # HEVC z iPhone'a nie przechodzi do MP4 przez kopię
    hevc = {"ok": True, "v": {"codec_name": "hevc"}, "a": {"codec_name": "aac"}}
    assert len(ff.polecenia(Path("a.mov"), Path("a.mp4"), "mov", "mp4", K.Opcje(), hevc)) == 1


def test_ffmpeg_hdr_gif_webm_audio(silniki):
    silniki(WSZYSTKIE)
    ff = K.silnik("ffmpeg")
    hdr = {"ok": True, "v": {"codec_name": "h264", "color_transfer": "arib-std-b67"}, "a": {"codec_name": "aac"}}
    cmds = ff.polecenia(Path("a.mov"), Path("a.mp4"), "mov", "mp4", K.Opcje(), hdr)
    assert len(cmds) == 1 and "tonemap=tonemap=mobius" in cmds[0][cmds[0].index("-vf") + 1]
    gif = ff.polecenia(Path("a.mp4"), Path("a.gif"), "mp4", "gif", K.Opcje(), {})[0]
    vf = gif[gif.index("-vf") + 1]
    assert "fps=12" in vf and "min(480,iw)" in vf and "palettegen" in vf and "paletteuse" in vf
    webm = ff.polecenia(Path("a.mp4"), Path("a.webm"), "mp4", "webm", K.Opcje(jakosc=60), {})[0]
    assert "libvpx-vp9" in webm and webm[webm.index("-crf") + 1] == "35" and "libopus" in webm
    mp3 = ff.polecenia(Path("a.mp4"), Path("a.mp3"), "mp4", "mp3", K.Opcje(jakosc=50), {"ok": True, "a": {}})[0]
    assert "-vn" in mp3 and mp3[mp3.index("-b:a") + 1] == "160k"
    assert ff._audio("opus", 100)[-1] == "320k" and ff._audio("m4a", 1)[-1] == "64k"
    with pytest.raises(K.Blad, match="nie ma dźwięku"):
        ff.polecenia(Path("a.mp4"), Path("a.mp3"), "mp4", "mp3", K.Opcje(), {"ok": True, "v": {}, "a": None})


def test_ffmpeg_zly_pierwszy_krok_probuje_kodowania(silniki, monkeypatch, tmp_path):
    silniki(WSZYSTKIE)
    ff = K.silnik("ffmpeg")
    monkeypatch.setattr(ff, "_probe", lambda src: {"ok": True, "v": {"codec_name": "h264"}, "a": {"codec_name": "aac"}})
    wolane = []

    def run(cmd, silnik, timeout, cwd=None):
        wolane.append(cmd)
        Path(cmd[-1]).write_text("x", encoding="utf-8")
        if "copy" in cmd:
            raise K.Blad("FFmpeg: zły kontener")
    monkeypatch.setattr(K, "_run", run)
    dst = tmp_path / "a.mp4"
    assert ff.zamien(tmp_path / "a.mov", dst, "mov", "mp4", K.Opcje(), tmp_path) == [dst]
    assert len(wolane) == 2 and "libx264" in wolane[1]


def test_pandoc_polecenie_bezpieczne(tmp_path):
    p = K.silnik("pandoc")
    (tmp_path / "in").mkdir()
    src, dst = tmp_path / "in" / "umowa.docx", tmp_path / "out" / "umowa.html"
    cmd = p.polecenie(src, dst, "docx", "html", K.Opcje(), tmp_path / "f.lua")
    assert cmd[:5] == ["pandoc", "-f", "docx", "-t", "html5"]
    assert "--lua-filter" in cmd and f"--resource-path={src.parent.resolve()}" in cmd
    assert "--extract-media=umowa-media" in cmd
    assert not any(x.startswith(("--embed-resources", "--self-contained", "--sandbox")) for x in cmd)
    assert cmd[-3:] == ["-o", str(dst.resolve()), str(src.resolve())]
    md = p.polecenie(tmp_path / "a.md", tmp_path / "a.docx", "md", "docx", K.Opcje(), tmp_path / "f.lua")
    assert not any(x.startswith("--extract-media") for x in md)
    assert p.polecenie(tmp_path / "a.txt", tmp_path / "a.html", "txt", "html", K.Opcje(), tmp_path / "f.lua")[2] \
        == "markdown+hard_line_breaks"


def test_filtr_lua_odcina_pliki_z_dysku():
    f = K.FILTR_LUA
    assert 'match("^data:")' in f                     # obrazki wklejone w dokument zostają
    assert "function Image(el)" in f and "RawInline = surowy" in f and "RawBlock = surowy" in f
    assert "%.%." in f and "url%(" in f


def test_serwer_druku_nie_wychodzi_poza_katalog(tmp_path):
    (tmp_path / "doc").mkdir()
    (tmp_path / "doc" / "logo.png").write_bytes(b"x")
    (tmp_path / "tajne.txt").write_text("sekret", encoding="utf-8")
    h = type("H", (K._Zasoby,), {"strona": tmp_path / "doc" / "s.html", "korzenie": ((tmp_path / "doc").resolve(),)})
    tp = K._Zasoby.translate_path
    assert tp(h, "/__strona.html") == str(tmp_path / "doc" / "s.html")
    assert tp(h, "/logo.png") == str((tmp_path / "doc" / "logo.png").resolve())
    assert "__brak__" in tp(h, "/../tajne.txt")
    assert "__brak__" in tp(h, "/%2e%2e/tajne.txt")
    assert "__brak__" in tp(h, "/etc/passwd")


@pytest.mark.windows_only
def test_serwer_druku_na_windows_bez_dyskow_i_ukosnikow_wstecznych(tmp_path):
    """Windows: litera dysku, „\\” zakodowane w adresie i ścieżka UNC też nie wychodzą poza katalog dokumentu."""
    (tmp_path / "doc").mkdir()
    (tmp_path / "tajne.txt").write_text("sekret", encoding="utf-8")
    h = type("H", (K._Zasoby,), {"strona": tmp_path / "doc" / "s.html", "korzenie": ((tmp_path / "doc").resolve(),)})
    tp = K._Zasoby.translate_path
    windir = os.environ.get("SystemRoot", "C:\\Windows").replace("\\", "/")
    for zle in (f"/{windir}/win.ini", "/..%5Ctajne.txt", "/%2e%2e%5ctajne.txt", "//serwer/udzial/plik.txt",
                f"/{tmp_path.as_posix()}/tajne.txt"):
        assert "__brak__" in tp(h, zle), zle


def test_ghostscript_strony_z_numerami(monkeypatch, tmp_path):
    gs = K.silnik("ghostscript")
    monkeypatch.setattr(K, "liczba_stron", lambda pdf: 12)

    def run(cmd, silnik, timeout, cwd=None):
        out = next(x for x in cmd if x.startswith("-sOutputFile=")).split("=", 1)[1]
        assert "-sPageList=2,3,11" in cmd and "-r200" in cmd
        for i in range(1, 4):
            Path(out.replace("%04d", f"{i:04d}")).write_bytes(b"png")
    monkeypatch.setattr(K, "_run", run)
    pliki = gs.zamien(tmp_path / "a.pdf", tmp_path / "a.png", "pdf", "png", K.Opcje(strony="2-3,11", dpi=200), tmp_path)
    assert [p.name for p in pliki] == ["a-02.png", "a-03.png", "a-11.png"]


def test_ghostscript_za_duzo_stron_i_kompresja(monkeypatch, tmp_path):
    gs = K.silnik("ghostscript")
    monkeypatch.setattr(K, "liczba_stron", lambda pdf: 500)
    with pytest.raises(K.Blad, match="500 stron"):
        gs.zamien(tmp_path / "a.pdf", tmp_path / "a.png", "pdf", "png", K.Opcje(), tmp_path)
    wolane = []
    monkeypatch.setattr(K, "_run", lambda cmd, *a, **k: wolane.append(cmd))
    gs.zamien(tmp_path / "a.pdf", tmp_path / "b.pdf", "pdf", "pdf", K.Opcje(jakosc=30), tmp_path)
    assert "-dPDFSETTINGS=/screen" in wolane[0] and "-dSAFER" in wolane[0]


# --------------------------------------------------------------------------- konwersja i CLI

def test_konwertuj_bledy(silniki, tmp_path):
    silniki(WSZYSTKIE)
    src = tmp_path / "a.mp4"
    src.write_bytes(b"x")
    with pytest.raises(K.Blad, match="Nie ma pliku"):
        K.konwertuj(tmp_path / "brak.mp4", "mp3")
    with pytest.raises(K.Blad, match="tylko inny film"):
        K.konwertuj(src, "pdf")
    with pytest.raises(K.Blad, match="już jest w formacie"):
        K.konwertuj(src, "mp4")
    with pytest.raises(K.Blad, match="Nie znam formatu"):
        K.konwertuj(src, "xyz")


def test_konwertuj_wielokrokowo_nie_rusza_zrodla(silniki, monkeypatch, tmp_path):
    silniki(WSZYSTKIE)

    def falszywy(nazwa, stron=1):
        def zamien(src, dst, z, na, opt, tmp):
            if stron == 1:
                dst.write_text(f"{nazwa}:{src.read_text(encoding='utf-8')}", encoding="utf-8")
                return [dst]
            out = [dst.with_name(f"{dst.stem}-{i:02d}{dst.suffix}") for i in range(1, stron + 1)]
            for p in out:
                p.write_text(nazwa, encoding="utf-8")
            return out
        return zamien
    monkeypatch.setattr(K.silnik("pandoc"), "zamien", falszywy("pandoc"))
    monkeypatch.setattr(K.silnik("chromium"), "zamien", falszywy("chromium"))
    monkeypatch.setattr(K.silnik("pdfium"), "zamien", falszywy("pdfium", stron=2))
    src = tmp_path / "notatka.md"
    src.write_text("tekst", encoding="utf-8")
    r = K.konwertuj(src, "pdf")
    # ścieżki wyników z „/” także na Windows
    assert r["pliki"] == [(tmp_path / "notatka.pdf").as_posix()] and r["trasa"] == ["md→html (pandoc)", "html→pdf (chromium)"]
    assert (tmp_path / "notatka.pdf").read_text(encoding="utf-8") == "chromium:pandoc:tekst"
    assert src.read_text(encoding="utf-8") == "tekst" and r["wejscie"] == src.as_posix()
    r = K.konwertuj(src, "png", katalog=tmp_path / "strony")
    assert [Path(p).name for p in r["pliki"]] == ["notatka-01.png", "notatka-02.png"]
    assert K.konwertuj(src, "pdf")["pliki"] == [(tmp_path / "notatka-2.pdf").as_posix()]    # istniejący zostaje


def test_cli(silniki, monkeypatch, tmp_path, capsys):
    silniki(WSZYSTKIE)
    # b.mp3: dźwięku nie zamienisz na obraz żadną trasą, także tam, gdzie pandoc, Chromium i PDFium są naprawdę
    a, b = tmp_path / "a.png", tmp_path / "b.mp3"
    a.write_bytes(b"x")
    b.write_text("x", encoding="utf-8")
    assert K.main([str(a), "--cele"]) == 0
    out = json.loads(capsys.readouterr().out)
    assert out["format"] == "png" and "jpg" in [c["format"] for c in out["cele"]]
    assert K.main([str(a), "--na", "jpg", "--jakosc", "0"]) == 1
    assert "--jakosc od 1 do 100" in capsys.readouterr().err
    assert K.main([str(a), str(b), "--na", "jpg", "-o", str(tmp_path / "x.jpg")]) == 1
    assert "-o tylko dla jednego" in capsys.readouterr().err
    monkeypatch.setattr(K.silnik("pillow"), "zamien", lambda s, d, *x: (d.write_bytes(b"jpg"), [d])[1])
    # partia: jeden plik się nie da, drugi tak; błąd w wyniku, nie przerwanie
    assert K.main([str(tmp_path), "--na", "jpg"]) == 0
    out = json.loads(capsys.readouterr().out)
    assert [Path(w["pliki"][0]).name for w in out["wyniki"]] == ["a.jpg"] and out["bledy"][0]["plik"].endswith("b.mp3")
    assert K.main(["--formaty"]) == 0
    assert "silniki" in json.loads(capsys.readouterr().out)


def test_skill_jest_u_calej_floty():
    import fleetlib as fl
    lock = fl.load_lock()["agents"]
    # skrypt wymaga terminala: ma go każdy agent floty (Jarvo także, od 2026-11-14 z ekranem)
    agenci = [a.name for a in fl.load_fleet().active()]
    assert len(agenci) >= 8
    for a in agenci:
        wpisy = [x for x in lock.get(a) or [] if x.get("path") == "shared/skills/konwersja-plikow"]
        assert wpisy == [{"source": "jarvo", "path": "shared/skills/konwersja-plikow", "dest": "pliki/konwersja-plikow"}], a


# --------------------------------------------------------------------------- metadane

# wynik `exiftool -j -G1 -a -s -n` dla zdjęcia z iPhone'a (skrót)
IPHONE = {
    "SourceFile": "/x/IMG_2041.jpg", "System:FileName": "IMG_2041.jpg", "System:FileModifyDate": "2026:10:07 10:00:00",
    "File:FileType": "JPEG", "File:Comment": "tajny komentarz", "IFD0:Make": "Apple", "IFD0:Model": "iPhone 15 Pro",
    "IFD0:Orientation": 6, "IFD0:Software": "18.1", "ExifIFD:DateTimeOriginal": "2026:10:05 14:31:00",
    "ExifIFD:OffsetTimeOriginal": "+02:00", "ExifIFD:LensModel": "iPhone 15 Pro back camera", "ExifIFD:ColorSpace": 65535,
    "GPS:GPSLatitude": 50.0614, "GPS:GPSLongitude": 19.9366, "Composite:GPSLatitude": 50.0614,
    "Composite:GPSLongitude": 19.9366, "Composite:GPSPosition": "50.0614 19.9366", "XMP-dc:Description": "Dom przy Rynku",
    "IPTC:Keywords": ["dom", "rynek"], "IFD0:Artist": "Jan Kowalski", "ExifIFD:ImageUniqueID": "ABC123",
    "IFD1:ThumbnailImage": "(Binary data 3170 bytes, use -b option to extract)", "ICC_Profile:DeviceModel": "Apple",
    "ICC_Profile:ProfileDateTime": "2022:01:01 00:00:00", "ExifIFD:UserComment": "",
}
# film po przepakowaniu przez ffmpeg: zerowe daty w nagłówkach to brak daty
CZYSTY_FILM = {"QuickTime:CreateDate": "0000:00:00 00:00:00", "Track1:TrackCreateDate": "0000:00:00 00:00:00",
               "Track1:HandlerDescription": "VideoHandler", "Track1:VendorID": "FFmpeg", "Composite:Rotation": 270}


def test_metadane_kategorie_i_opis():
    kat = K.kategorie(IPHONE)
    assert set(kat) == {"miejsce", "urzadzenie", "czas", "osoba", "opis", "identyfikator", "miniatura"}
    assert "File:Comment" in kat["opis"] and "ExifIFD:UserComment" not in kat["opis"]     # pusty nie liczy się
    assert not any(k.startswith(("System:", "Composite:", "ICC_Profile:")) for v in kat.values() for k in v)
    assert "IFD0:Orientation" not in sum(kat.values(), []) and "ExifIFD:ColorSpace" not in sum(kat.values(), [])
    o = K._opisz(IPHONE)
    assert list(o) == ["miejsce", "urzadzenie", "czas", "osoba", "opis", "identyfikator", "miniatura"]
    assert o["miejsce"]["wartosc"] == "50.0614, 19.9366"
    assert o["urzadzenie"]["wartosc"] == "Apple iPhone 15 Pro"
    assert o["czas"]["wartosc"] == "2026-10-05 14:31"
    assert o["opis"]["wartosc"] == "Dom przy Rynku"           # opis przed słowami kluczowymi
    assert o["osoba"]["wartosc"] == "Jan Kowalski" and o["miniatura"]["wartosc"] == ""
    assert K.kategorie(CZYSTY_FILM) == {}
    aparat = K._opisz({"IFD0:Make": "Canon", "IFD0:Model": "Canon EOS R5", "ID3:Location": "+50.06+019.93/"})
    assert aparat["urzadzenie"]["wartosc"] == "Canon EOS R5" and aparat["miejsce"]["wartosc"] == "+50.06+019.93/"


def test_usun_metadane_polecenia(monkeypatch, tmp_path):
    wolane = []
    monkeypatch.setattr(K, "_run", lambda cmd, *a, **k: wolane.append(cmd))
    monkeypatch.setattr(K, "_exiftool", lambda args, *a, **k: wolane.append(["exiftool", *args]))
    K._wyczysc(tmp_path / "a.heic", tmp_path / "b.heic", "heic")
    e = wolane[-1]
    assert e[0] == "exiftool" and "-all=" in e and "-trailer:all=" in e
    assert e[e.index("-tagsFromFile") + 1:e.index("-o")] == ["@", "-ColorSpaceTags", "-Orientation"]   # kolory i obrót zostają
    K._wyczysc(tmp_path / "a.mov", tmp_path / "b.mov", "mov")
    f = wolane[-1]
    assert f[0] == "ffmpeg" and f[f.index("-c") + 1] == "copy" and "0:V" in f and "0:s?" in f
    assert f[f.index("-map_metadata") + 1] == "-1" and "-1" == f[f.index("-map_chapters") + 1] and "+bitexact" in f
    assert "+faststart" in f and f[f.index("-strict") + 1] == "unofficial"
    K._wyczysc(tmp_path / "a.mp3", tmp_path / "b.mp3", "mp3")
    m = wolane[-1]
    assert m[m.index("-map") + 1] == "0:a" and "0:V" not in m and "+faststart" not in m   # bez okładki


def test_usun_metadane_wynik_i_kontrola(monkeypatch, tmp_path):
    src = tmp_path / "IMG_2041.jpg"
    src.write_bytes(b"jpg-z-gps")
    monkeypatch.setattr(K.shutil, "which", lambda n: f"/usr/bin/{n}")
    zostaw = {"IFD0:Orientation": 6, "ExifIFD:ColorSpace": 65535}
    po = [zostaw]
    monkeypatch.setattr(K, "_exiftool_json", lambda p: IPHONE if Path(p) == src else po[0])
    monkeypatch.setattr(K, "_wyczysc", lambda a, b, z: b.write_bytes(b"jpg"))
    r = K.usun_metadane(src)
    out = Path(r["pliki"][0])
    assert out.name == "IMG_2041-bez-metadanych.jpg" and out.read_bytes() == b"jpg" and src.read_bytes() == b"jpg-z-gps"
    assert r["usuniete"]["miejsce"]["wartosc"] == "50.0614, 19.9366" and r["wpisow_usunietych"] == 15   # 17 wpisów, obrót i kolory zostają
    assert r["trasa"] == ["bez metadanych (exiftool)"] and "uwaga" not in r
    assert Path(K.usun_metadane(src, katalog=tmp_path / "out")["pliki"][0]) == tmp_path / "out" / "IMG_2041.jpg"
    # coś zostało po czyszczeniu: błąd i żadnego pliku (zamiast fałszywego „czyste”)
    po[0] = {**zostaw, "GPS:GPSLatitude": 50.06}
    with pytest.raises(K.Blad, match=r"Nie udało się usunąć wszystkiego \(miejsce \(GPS\)\)"):
        K.usun_metadane(src, dst=tmp_path / "x.jpg")
    assert not (tmp_path / "x.jpg").exists()
    # czysty plik: wynik jest, z uwagą
    po[0] = zostaw
    monkeypatch.setattr(K, "_exiftool_json", lambda p: zostaw)
    assert K.usun_metadane(src, dst=tmp_path / "y.jpg")["uwaga"] == "w pliku nie było metadanych do usunięcia"


def test_usun_metadane_bledy(monkeypatch, tmp_path):
    doc, film = tmp_path / "a.doc", tmp_path / "a.mp4"
    doc.write_bytes(b"\xd0\xcf")
    film.write_bytes(b"x")
    with pytest.raises(K.Blad, match=r"nie z DOC\. Zamień go najpierw na DOCX \(--na docx\)"):
        K.usun_metadane(doc)
    monkeypatch.setattr(K.shutil, "which", lambda n: None)
    with pytest.raises(K.Blad, match="wymaga exiftool"):
        K.usun_metadane(film)
    with pytest.raises(K.Blad, match="Odczyt metadanych wymaga exiftool"):
        K.metadane(film)
    with pytest.raises(K.Blad, match="Nie ma pliku"):
        K.usun_metadane(tmp_path / "brak.jpg")


def test_plik_trafia_na_miejsce_dopiero_po_kontroli(silniki, monkeypatch, tmp_path):
    """Kontrola metadanych biegnie, zanim plik pojawi się u człowieka; nieudana nie zostawia go tam ani na chwilę."""
    silniki(WSZYSTKIE)
    src, cel = tmp_path / "IMG_1.heic", tmp_path / "wynik" / "IMG_1.jpg"
    src.write_bytes(b"heic")
    monkeypatch.setattr(K.silnik("pillow"), "zamien", lambda s, d, *x: (d.write_bytes(b"zdjecie z GPS"), [d])[1])
    monkeypatch.setattr(K, "program", lambda n: f"/usr/bin/{n}")
    monkeypatch.setattr(K, "_exiftool_json", lambda p: {"GPS:GPSLatitude": 50.06} if b"GPS" in p.read_bytes() else {})
    widoczne = []

    def czysc(a, b, z):
        widoczne.append(cel.exists())
        b.write_bytes(czyste[0])
    monkeypatch.setattr(K, "_wyczysc", czysc)
    czyste = [b"dalej GPS"]
    with pytest.raises(K.Blad, match=r"Nie udało się usunąć wszystkiego \(miejsce \(GPS\)\)"):
        K.konwertuj(src, "jpg", dst=cel)
    assert not list(cel.parent.iterdir()) and widoczne == [False]
    czyste[0] = b"czyste"
    assert K.konwertuj(src, "jpg", dst=cel)["pliki"] == [cel.as_posix()]
    assert cel.read_bytes() == b"czyste" and widoczne == [False, False]


def test_kilka_stron_trafia_na_miejsce_razem_albo_wcale(monkeypatch, tmp_path):
    robocze, out = tmp_path / "robocze", tmp_path / "wynik"
    robocze.mkdir(), out.mkdir()
    strony = [robocze / f"krok0-0-umowa-0{n}.png" for n in (1, 2, 3)]
    for s in strony:
        s.write_bytes(b"png")
    prawdziwe = K._poloz

    def dysk(gotowy, cel):
        if gotowy == strony[2]:
            raise OSError(28, "No space left on device")
        prawdziwe(gotowy, cel)
    monkeypatch.setattr(K, "_poloz", dysk)
    with pytest.raises(K.Blad, match="No space left"):
        K._oddaj(strony, out / "umowa.png")
    assert not list(out.iterdir())


def test_obrazki_z_dokumentu_leza_obok_wyniku_a_adresy_na_nie_wskazuja(silniki, monkeypatch, tmp_path):
    """Pandoc wypakowuje obrazki z Worda do katalogu roboczego, który znika: idą obok wyniku razem z nim."""
    silniki(WSZYSTKIE)
    src, zajete = tmp_path / "umowa ż.docx", tmp_path / "umowa ż-media"
    src.write_bytes(b"docx")
    zajete.mkdir()

    def pandoc(s, d, *_):
        kat = d.with_name(f"{d.stem}-media")
        kat.mkdir()
        (kat / "logo.png").write_bytes(b"png")
        d.write_text(f'<img src="{kat.name}/logo.png"><img src="{K.quote(kat.name)}/logo.png">', encoding="utf-8")
        return [d]
    monkeypatch.setattr(K.silnik("pandoc"), "zamien", pandoc)
    r = K.konwertuj(src, "html")
    adres = "umowa%20%C5%BC-media-2/logo.png"
    assert Path(r["pliki"][0]).read_text(encoding="utf-8") == f'<img src="{adres}"><img src="{adres}">'
    assert r["obrazki"].endswith("umowa ż-media-2") and (tmp_path / K.unquote(adres)).read_bytes() == b"png"
    assert not list(zajete.iterdir())


def test_wynik_na_innym_dysku_niz_katalog_tymczasowy(monkeypatch, tmp_path):
    """/tmp bywa osobnym dyskiem: plik kopiuje się pod nazwą roboczą i dopiero cały dostaje swoją."""
    gotowy, cel = tmp_path / "a.pdf", tmp_path / "wynik.pdf"
    gotowy.write_bytes(b"pdf")
    prawdziwe = os.replace

    def replace(a, b):
        if Path(a) == gotowy:
            raise OSError(18, "Invalid cross-device link")
        assert Path(a).read_bytes() == b"pdf" and not cel.exists()
        prawdziwe(a, b)
    monkeypatch.setattr(K.os, "replace", replace)
    K._poloz(gotowy, cel)
    assert cel.read_bytes() == b"pdf" and sorted(p.name for p in tmp_path.iterdir()) == ["a.pdf", "wynik.pdf"]


@pytest.mark.skipif(not (shutil.which("ffmpeg") and shutil.which("ffprobe")), reason="brak ffmpeg")
def test_ffprobe_rozpoznaje_tytul_w_prawdziwym_filmie_bez_exiftoola(tmp_path, monkeypatch):
    p = tmp_path / "film.mp4"
    subprocess.run(["ffmpeg", "-v", "error", "-f", "lavfi", "-i", "color=size=48x32:duration=0.1", "-c:v", "mpeg4",
                    "-metadata", "title=Rodzinne nagranie", str(p)], check=True)
    program = K.program
    monkeypatch.setattr(K, "program", lambda n: None if n == "exiftool" else program(n))
    with pytest.raises(K.Blad, match="title"):
        K._dopilnuj([p])


def test_film_bez_exiftoola_sprawdza_ffprobe(monkeypatch, tmp_path):
    p = tmp_path / "a.mp4"
    p.write_bytes(b"mp4")
    monkeypatch.setattr(K, "program", lambda n: None if n == "exiftool" else f"/usr/bin/{n}")
    opisy = {"format": {"tags": {"major_brand": "isom", "encoder": "Lavf"}}, "streams": [{"tags": {"handler_name": "v"}}]}
    monkeypatch.setattr(K, "_run", lambda *a, **k: subprocess.CompletedProcess([], 0, json.dumps(opisy), ""))
    K._dopilnuj([p])
    opisy["format"]["tags"]["location"] = "+50.0614+019.9366/"
    with pytest.raises(K.Blad, match=r"zostały opisy z oryginału \(location\)"):
        K._dopilnuj([p])


def test_zamiana_filmu_i_dzwieku_bez_metadanych(silniki):
    silniki(WSZYSTKIE)
    ff = K.silnik("ffmpeg")
    info = {"ok": True, "v": {"codec_name": "h264"}, "a": {"codec_name": "aac"}}
    for na, inf in (("mp4", info), ("mp3", info), ("gif", {}), ("webm", {})):
        for cmd in ff.polecenia(Path("a.mov"), Path(f"b.{na}"), "mov", na, K.Opcje(), inf):
            i = cmd.index("-map_metadata")
            assert cmd[i:i + 6] == K.FF_BEZ_METADANYCH, na     # GPS z Androida nie przechodzi do MP4/MP3


def test_zamiana_dopilnowuje_czystosci(monkeypatch, tmp_path):
    p = tmp_path / "a.gif"
    p.write_bytes(b"gif-z-komentarzem")
    stan = {"brudny": True}
    monkeypatch.setattr(K.shutil, "which", lambda n: f"/usr/bin/{n}")
    monkeypatch.setattr(K, "_exiftool_json", lambda f: {"File:Comment": "ul. Długa 5"} if stan["brudny"] else {})

    def czysc(a, b, z):
        b.write_bytes(b"gif")
        stan["brudny"] = False
    monkeypatch.setattr(K, "_wyczysc", czysc)
    K._dopilnuj([p, tmp_path / "a.pdf"])
    assert p.read_bytes() == b"gif" and not list(tmp_path.glob(".*"))


def test_cli_metadane(monkeypatch, tmp_path, capsys):
    a = tmp_path / "a.jpg"
    a.write_bytes(b"x")
    monkeypatch.setattr(K, "metadane", lambda p: {"plik": str(p), "wrazliwe": {}, "czysty": True})
    assert K.main([str(a), "--metadane"]) == 0
    assert json.loads(capsys.readouterr().out)["czysty"] is True
    assert K.main([str(a), "--usun-metadane", "--na", "png"]) == 1
    assert "zostawia format" in capsys.readouterr().err
    monkeypatch.setattr(K, "usun_metadane", lambda p, d, k: {"pliki": [str(d or p)]})
    assert K.main([str(a), "--usun-metadane", "-o", str(tmp_path / "b.jpg")]) == 0
    assert json.loads(capsys.readouterr().out)["pliki"] == [str(tmp_path / "b.jpg")]


# --------------------------------------------------------------------------- prawdziwe narzędzia (obraz Jarva)

def _pil():
    try:
        import PIL  # noqa: F401
        return True
    except ImportError:
        return False


@pytest.mark.skipif(not _pil(), reason="brak Pillow")
def test_prawdziwe_zdjecie_bez_gps(tmp_path):
    from PIL import Image
    K._graf.cache_clear()
    src = tmp_path / "zdj.png"
    im = Image.new("RGBA", (400, 200), (255, 0, 0, 128))
    exif = Image.Exif()
    exif[0x8825] = {2: (52.0, 13.0, 0.0)}
    im.save(src, exif=exif)
    r = K.konwertuj(src, "jpg", opt=K.Opcje(rozmiar="100"))
    with Image.open(r["pliki"][0]) as out:
        assert out.format == "JPEG" and out.size == (100, 50) and not out.getexif()
    r = K.konwertuj(src, "ico")
    with Image.open(r["pliki"][0]) as out:
        assert out.format == "ICO"
    K._graf.cache_clear()


@pytest.mark.skipif(not (shutil.which("ffmpeg") and shutil.which("ffprobe")), reason="brak ffmpeg")
def test_prawdziwy_film_na_mp3_i_gif(tmp_path):
    K._graf.cache_clear()
    src = tmp_path / "f.mp4"
    subprocess.run(["ffmpeg", "-loglevel", "error", "-f", "lavfi", "-i", "testsrc2=size=320x240:rate=25:duration=1",
                    "-f", "lavfi", "-i", "sine=duration=1", "-c:v", "libx264", "-c:a", "aac", "-shortest", str(src)],
                   check=True)
    for na in ("mp3", "gif", "mov"):
        r = K.konwertuj(src, na)
        assert Path(r["pliki"][0]).stat().st_size > 0
    K._graf.cache_clear()


@pytest.mark.skipif(not shutil.which("pandoc"), reason="brak pandoc")
def test_prawdziwy_pandoc_nie_wciaga_plikow_z_dysku(tmp_path):
    K._graf.cache_clear()
    tajne = tmp_path / "tajne.txt"
    tajne.write_text("SEKRET-123", encoding="utf-8")
    (tmp_path / "doc").mkdir()
    src = tmp_path / "doc" / "a.md"
    src.write_text(f"# Tytuł\n\n![x]({tajne})\n\n<img src=\"../tajne.txt\">\n\n![y](../tajne.txt)\n", encoding="utf-8")
    for na in ("docx", "epub", "html"):
        r = K.konwertuj(src, na)
        dane = Path(r["pliki"][0]).read_bytes()
        assert b"SEKRET-123" not in dane, na
        if na != "html":
            import zipfile
            with zipfile.ZipFile(r["pliki"][0]) as z:
                assert not any(b"SEKRET-123" in z.read(n) for n in z.namelist()), na
    K._graf.cache_clear()


@pytest.mark.skipif(not (shutil.which("exiftool") and shutil.which("ffmpeg")), reason="brak exiftool albo ffmpeg")
def test_prawdziwe_usuwanie_metadanych(tmp_path):
    K._graf.cache_clear()
    jpg, mov = tmp_path / "zdj.jpg", tmp_path / "film.mov"
    subprocess.run(["ffmpeg", "-loglevel", "error", "-f", "lavfi", "-i", "testsrc2=size=320x240", "-frames:v", "1", str(jpg)],
                   check=True)
    subprocess.run(["exiftool", "-q", "-overwrite_original", "-Make=Apple", "-Model=iPhone 15 Pro", "-GPSLatitude=50.0614",
                    "-GPSLatitudeRef=N", "-GPSLongitude=19.9366", "-GPSLongitudeRef=E", "-Orientation#=6",
                    "-DateTimeOriginal=2026:10:05 14:31:00", "-Comment=ul. Długa 5", str(jpg)], check=True)
    subprocess.run(["ffmpeg", "-loglevel", "error", "-f", "lavfi", "-i", "testsrc2=size=320x240:rate=25:duration=1",
                    "-f", "lavfi", "-i", "sine=duration=1", "-c:v", "libx264", "-c:a", "aac", "-shortest",
                    "-metadata", "location=+50.0614+019.9366/", "-metadata", "creation_time=2026-10-05T12:31:00Z",
                    str(mov)], check=True)
    assert set(K.metadane(jpg)["wrazliwe"]) == {"miejsce", "urzadzenie", "czas", "opis"}
    assert "miejsce" in K.metadane(mov)["wrazliwe"]
    r = K.usun_metadane(jpg)
    out = Path(r["pliki"][0])
    assert K.metadane(out)["czysty"] and out.name == "zdj-bez-metadanych.jpg"
    o = subprocess.run(["exiftool", "-s3", "-n", "-Orientation", str(out)], capture_output=True, text=True,
                       encoding="utf-8").stdout
    assert o.strip() == "6"                                           # obrót zostaje
    assert K.metadane(Path(K.usun_metadane(mov)["pliki"][0]))["czysty"]
    for na in ("mp4", "mp3"):                                         # zamiana też nie przenosi GPS z Androida
        assert K.metadane(Path(K.konwertuj(mov, na)["pliki"][0]))["czysty"], na
    K._graf.cache_clear()


# --------------------------------------------------------------------------- metadane dokumentów

CORE = ('<?xml version="1.0"?><cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/'
        'core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:dcterms="http://purl.org/dc/terms/">'
        '<dc:title>Oferta dla klienta</dc:title><dc:creator>Jan Kowalski</dc:creator>'
        '<cp:lastModifiedBy>Anna Nowak</cp:lastModifiedBy><cp:revision>14</cp:revision>'
        '<dcterms:created>2026-10-05T14:31:00Z</dcterms:created></cp:coreProperties>')
APP = ('<?xml version="1.0"?><Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/extended-properties">'
       '<Template>Normal.dotm</Template><TotalTime>95</TotalTime><Pages>2</Pages><Application>Microsoft Office Word'
       '</Application><Company>Kowalski Sp. z o.o.</Company></Properties>')
CUSTOM = ('<?xml version="1.0"?><Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/custom-properties" '
          'xmlns:vt="http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes"><property name="Klient" '
          'pid="2"><vt:lpwstr>Bank X</vt:lpwstr></property></Properties>')
TRESC = b'<w:document><w:body><w:p><w:ins w:author="Anna Nowak"><w:r><w:t>nowe</w:t></w:r></w:ins></w:p></w:body></w:document>'


def _docx(p: Path, czesci: dict) -> Path:
    import zipfile
    with zipfile.ZipFile(p, "w", zipfile.ZIP_DEFLATED) as z:
        for nazwa, dane in czesci.items():
            z.writestr(zipfile.ZipInfo(nazwa, date_time=(2026, 10, 5, 14, 31, 0)), dane)
        z.comment = b"Jan K."
    return p


def test_uwagi_i_kategorie_zmieniaja_jezyk_z_profilem(tmp_path, monkeypatch):
    profil = tmp_path / "user" / "USER.md"
    profil.parent.mkdir()
    monkeypatch.setenv("JARVO_KNOWLEDGE_DIR", str(tmp_path))
    d = _docx(tmp_path / "plik.docx", {"[Content_Types].xml": "<Types/>", "docProps/core.xml": CORE,
                                       "word/comments.xml": '<w:comments><w:comment w:author="Emma">abc</w:comment></w:comments>'})
    for kod, osoba, uwagi in (("pl", "autor albo właściciel", "komentarze z nazwiskami autorów"),
                              ("English", "author or owner", "comments with author names"),
                              ("pl", "autor albo właściciel", "komentarze z nazwiskami autorów")):
        profil.write_text(f"- Language: {kod}\n", encoding="utf-8")
        dane = K.metadane(d)
        assert dane["wrazliwe"]["osoba"]["opis"] == osoba and dane["uwagi"] == [uwagi]


def test_pakiet_odczyt_kategorie_i_uwagi(tmp_path):
    d = _docx(tmp_path / "oferta.docx", {"[Content_Types].xml": "<Types/>", "word/document.xml": TRESC,
                                        "word/comments.xml": '<w:comments><w:comment w:author="Anna">x</w:comment></w:comments>', "docProps/core.xml": CORE,
                                        "docProps/app.xml": APP, "docProps/custom.xml": CUSTOM})
    tagi = K._pakiet_json(d)
    assert tagi["XML:Creator"] == "Jan Kowalski" and tagi["XML:TotalEditTime"] == "95" and tagi["Custom:Klient"] == "Bank X"
    o = K._opisz(tagi)
    assert list(o) == ["czas", "firma", "historia", "osoba", "opis", "wlasne"]
    assert o["firma"]["wartosc"] == "Kowalski Sp. z o.o." and o["osoba"]["wartosc"] == "Jan Kowalski"
    assert o["czas"]["wartosc"] == "2026-10-05 14:31" and o["wlasne"]["wartosc"] == "Klient"
    assert o["historia"]["wpisy"] == 2 and o["opis"]["wpisy"] == 2      # tytuł i komentarz ZIP-a
    assert "XML:Pages" not in sum(K.kategorie(tagi).values(), [])         # liczba stron to nie dane o człowieku
    m = K.metadane(d)
    assert m["format"] == "docx" and not m["czysty"]
    assert m["uwagi"] == ["komentarze z nazwiskami autorów", "śledzone zmiany z nazwiskami autorów"]


TYP_RDZENIA = "application/vnd.openxmlformats-package.core-properties+xml"


@pytest.mark.parametrize("fmt", ["docx", "xlsx", "pptx"])
@pytest.mark.parametrize("spis, relacja, czesc", [
    (f'<Default Extension="psmdcp" ContentType="{TYP_RDZENIA}"/>', "", "package/services/metadata/core-properties/0a1b.psmdcp"),
    (f'<Override PartName="/Package/Meta/Rdzen.XML" ContentType="{TYP_RDZENIA}"/>', "", "package/meta/rdzen.xml"),
    (f'<Override PartName="/Package/Moje%20Meta/Rdzen.XML" ContentType="{TYP_RDZENIA}"/>', "", "package/moje meta/rdzen.xml"),
    (f'<Override PartName="/Package/Moje%20Meta/Rdzen.XML" ContentType="{TYP_RDZENIA}"/>', "", "package/moje%20meta/rdzen.xml"),
    ("", "package/meta/rdzen.xml", "package/meta/rdzen.xml"), ("", "", "docProps/core.xml")])
def test_autor_w_nietypowym_miejscu_tez_schodzi(tmp_path, fmt, spis, relacja, czesc):
    """Programy na .NET trzymają autora poza docProps: część wskazuje typ w [Content_Types].xml albo relacja."""
    rdzen = ('\ufeff<?xml version="1.0" encoding="utf-8"?><cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/'
             'package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:creator>Jan Kowalski'
             '</dc:creator></cp:coreProperties>')
    czesci = {
        "[Content_Types].xml": '\ufeff<?xml version="1.0" encoding="utf-8"?><Types xmlns="http://schemas.openxmlformats.org/'
                               f'package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/>{spis}</Types>',
        "_rels/.rels": '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">'
                       + (f'<Relationship Id="r1" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/'
                          f'core-properties" Target="/{relacja}"/>' if relacja else "") + "</Relationships>",
        "tresc/dokument.xml": "<dokument>umowa</dokument>", czesc: rdzen}
    p = tmp_path / f"umowa.{fmt}"
    with zipfile.ZipFile(p, "w", zipfile.ZIP_DEFLATED) as z:
        for nazwa, tresc in czesci.items():
            z.writestr(nazwa, tresc)
    assert K.metadane(p)["wrazliwe"]["osoba"]["wartosc"] == "Jan Kowalski"
    r = K.usun_metadane(p)
    assert r["usuniete"]["osoba"]["wartosc"] == "Jan Kowalski"
    with zipfile.ZipFile(r["pliki"][0]) as z:
        assert z.namelist() == list(czesci)
        assert not any("Kowalski" in z.read(n).decode() for n in czesci)
        assert z.read("tresc/dokument.xml").decode() == czesci["tresc/dokument.xml"]


def test_pakiet_odt_meta(tmp_path):
    meta = ('<?xml version="1.0"?><office:document-meta xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" '
            'xmlns:meta="urn:oasis:names:tc:opendocument:xmlns:meta:1.0" xmlns:dc="http://purl.org/dc/elements/1.1/" '
            'xmlns:xlink="http://www.w3.org/1999/xlink" office:version="1.3"><office:meta>'
            '<meta:initial-creator>Jan Kowalski</meta:initial-creator><dc:date>2026-10-05T14:31:00</dc:date>'
            '<meta:generator>LibreOffice/24.2</meta:generator><meta:editing-cycles>3</meta:editing-cycles>'
            '<meta:template xlink:href="Firma.ott"/><meta:user-defined meta:name="Projekt">Alfa</meta:user-defined>'
            '<meta:document-statistic meta:page-count="1"/></office:meta></office:document-meta>')
    d = _docx(tmp_path / "a.odt", {"mimetype": "application/vnd.oasis.opendocument.text", "meta.xml": meta,
                                   "content.xml": "<office:document-content><office:annotation>x</office:annotation>"
                                                  "</office:document-content>"})
    tagi = K._pakiet_json(d)
    assert tagi["XML:InitialCreator"] == "Jan Kowalski" and tagi["XML:Template"] == "Firma.ott"
    assert set(K._opisz(tagi)) == {"czas", "firma", "historia", "osoba", "opis", "wlasne"}
    assert K.metadane(d)["uwagi"] == ["komentarze z nazwiskami autorów"]
    out = tmp_path / "czysty.odt"
    K._wyczysc_pakiet(d, out)
    import zipfile
    with zipfile.ZipFile(out) as z, zipfile.ZipFile(d) as zrodlo:
        assert z.namelist()[0] == "mimetype"                               # ODF: mimetype pierwszy, bez kompresji
        assert z.getinfo("mimetype").compress_type == zrodlo.getinfo("mimetype").compress_type == zipfile.ZIP_STORED
        assert b'office:version="1.3"' in z.read("meta.xml")
    assert K._pakiet_json(out) == {}


def test_usun_metadane_docx_bez_exiftoola(monkeypatch, tmp_path):
    import zipfile
    monkeypatch.setattr(K.shutil, "which", lambda n: None)          # pakiety nie potrzebują exiftoola
    d = _docx(tmp_path / "oferta.docx", {"word/document.xml": TRESC, "word/comments.xml": "<w:comments/>",
                                        "docProps/core.xml": CORE,
                                        "docProps/app.xml": APP, "docProps/custom.xml": CUSTOM,
                                        "word/media/logo.png": b"\x89PNG" + bytes(range(256))})
    r = K.usun_metadane(d)
    out = Path(r["pliki"][0])
    assert out.name == "oferta-bez-metadanych.docx" and r["trasa"] == ["bez metadanych (Jarvo (XML w pliku))"]
    assert set(r["usuniete"]) == {"czas", "firma", "historia", "osoba", "opis", "wlasne"}   # pusty comments.xml: bez uwagi
    assert r["uwagi"] == ["zostało w treści: śledzone zmiany z nazwiskami autorów (usuń je w edytorze, jeśli plik "
                          "idzie do kogoś)"]
    with zipfile.ZipFile(d) as a, zipfile.ZipFile(out) as b:
        assert a.namelist() == b.namelist() and not b.comment
        assert all(i.date_time == (1980, 1, 1, 0, 0, 0) for i in b.infolist())
        assert b.read("word/media/logo.png") == a.read("word/media/logo.png") and b.read("word/document.xml") == TRESC
        for czesc in ("docProps/core.xml", "docProps/app.xml", "docProps/custom.xml"):
            assert b.read(czesc).decode() == K.PUSTE_XML[czesc]
    assert K.metadane(out)["czysty"]
    # zepsuty dokument: błąd po polsku, nie wyjątek zipfile
    (tmp_path / "zly.docx").write_bytes(b"to nie zip")
    with pytest.raises(K.Blad, match="Uszkodzony dokument"):
        K.metadane(tmp_path / "zly.docx")


def test_pdf_metadane_kategorie_i_polecenia(monkeypatch, tmp_path):
    pdf = {"PDF:Author": "Jan Kowalski", "PDF:Creator": "Microsoft Word", "PDF:Producer": "macOS Quartz",
           "PDF:CreateDate": "2026:10:05 14:31:00", "PDF:PageCount": 2, "XMP-xmp:CreatorTool": "Word",
           "XMP-xmpMM:DocumentID": "uuid:1", "PDF:Title": "Oferta"}
    kat = K.kategorie(pdf)
    assert kat["firma"] == ["PDF:Creator", "PDF:Producer", "XMP-xmp:CreatorTool"] and kat["osoba"] == ["PDF:Author"]
    assert "PDF:PageCount" not in sum(kat.values(), [])
    assert K.kategorie({"QuickTime:Producer": "Studio"}) == {"osoba": ["QuickTime:Producer"]}   # w filmie to osoba
    wolane = []
    monkeypatch.setattr(K, "_run", lambda cmd, *a, **k: wolane.append(cmd) or k)
    monkeypatch.setattr(K, "_exiftool", lambda args, *a, **k: wolane.append(["exiftool", *args]))
    K._wyczysc(tmp_path / "a.pdf", tmp_path / "b.pdf", "pdf")
    assert wolane[0][0] == "exiftool" and "-all:all=" in wolane[0]
    assert wolane[1][:2] == ["qpdf", "--deterministic-id"] and wolane[1][-1] == str(tmp_path / "b.pdf")
    assert wolane[1][2] == wolane[0][wolane[0].index("-o") + 1]           # qpdf przepisuje wynik exiftoola


def test_pdf_zabezpieczony_haslem(monkeypatch, tmp_path):
    pdf = tmp_path / "umowa.pdf"
    pdf.write_bytes(b"%PDF")
    monkeypatch.setattr(K.shutil, "which", lambda n: f"/usr/bin/{n}")
    monkeypatch.setattr(K, "_proc", lambda cmd, **k: subprocess.CompletedProcess(cmd, 0))
    with pytest.raises(K.Blad, match="zabezpieczony hasłem"):
        K.usun_metadane(pdf)


# --------------------------------------------------------------------------- natywnie (docs/NATYWNIE.md E04, E07, E09)

def pdf_z_tekstem(p: Path, tekst: str = "Faktura 2026 Zolc", stron: int = 1) -> Path:
    """Najmniejszy poprawny PDF z tekstem Helvetica na każdej stronie (bez narzędzi, z policzoną tablicą xref)."""
    kids = " ".join(f"{3 + 2 * i} 0 R" for i in range(stron))
    obiekty = [b"<< /Type /Catalog /Pages 2 0 R >>", f"<< /Type /Pages /Kids [{kids}] /Count {stron} >>".encode()]
    font = 3 + 2 * stron
    for i in range(stron):
        tresc = f"BT /F1 24 Tf 72 720 Td ({tekst} {i + 1}) Tj ET".encode("latin-1")
        obiekty.append(f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents {4 + 2 * i} 0 R "
                       f"/Resources << /Font << /F1 {font} 0 R >> >> >>".encode())
        obiekty.append(b"<< /Length %d >>\nstream\n" % len(tresc) + tresc + b"\nendstream")
    obiekty.append(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>")
    out, offsety = bytearray(b"%PDF-1.4\n"), []
    for i, o in enumerate(obiekty, 1):
        offsety.append(len(out))
        out += b"%d 0 obj\n" % i + o + b"\nendobj\n"
    xref = len(out)
    out += b"xref\n0 %d\n0000000000 65535 f \n" % (len(obiekty) + 1)
    out += b"".join(b"%010d 00000 n \n" % off for off in offsety)
    out += b"trailer\n<< /Size %d /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n" % (len(obiekty) + 1, xref)
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_bytes(bytes(out))
    return p


def pdf_z_obrazem(p: Path, w: int = 600, h: int = 400) -> Path:
    """PDF A4 z jednym obrazem RGB w Flate (szum: Flate prawie nie zmniejsza, JPEG tak), bez narzędzi."""
    import random
    import zlib
    obraz = zlib.compress(random.Random(2026).randbytes(w * h * 3), 6)
    tresc = b"q 500 0 0 333 40 400 cm /Im0 Do Q"
    obiekty = [b"<< /Type /Catalog /Pages 2 0 R >>", b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
               b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 5 0 R "
               b"/Resources << /XObject << /Im0 4 0 R >> >> >>",
               b"<< /Type /XObject /Subtype /Image /Width %d /Height %d /ColorSpace /DeviceRGB /BitsPerComponent 8 "
               b"/Filter /FlateDecode /Length %d >>\nstream\n" % (w, h, len(obraz)) + obraz + b"\nendstream",
               b"<< /Length %d >>\nstream\n" % len(tresc) + tresc + b"\nendstream"]
    out, offsety = bytearray(b"%PDF-1.4\n"), []
    for i, o in enumerate(obiekty, 1):
        offsety.append(len(out))
        out += b"%d 0 obj\n" % i + o + b"\nendobj\n"
    xref = len(out)
    out += b"xref\n0 %d\n0000000000 65535 f \n" % (len(obiekty) + 1)
    out += b"".join(b"%010d 00000 n \n" % off for off in offsety)
    out += b"trailer\n<< /Size %d /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n" % (len(obiekty) + 1, xref)
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_bytes(bytes(out))
    return p


def test_programy_pelna_sciezka_bez_okna_i_w_utf8(monkeypatch, tmp_path):
    """Goła nazwa → pełna ścieżka z PATH (CreateProcess szukałby jej w katalogu Pythona i w System32), na Windows
    CREATE_NO_WINDOW (konwerter działa też w panelu bez konsoli), wyjście w UTF-8."""
    wolane = []
    monkeypatch.setattr(K.shutil, "which", lambda n: str(tmp_path / f"{n}.exe") if n == "qpdf" else None)

    class Program:
        returncode = 3

        def __init__(self, cmd, **k):
            wolane.append((cmd, k))

        def communicate(self, _wejscie=None, timeout=None):
            return "1\n", ""
    monkeypatch.setattr(K.subprocess, "Popen", Program)
    assert K.liczba_stron(tmp_path / "a.pdf") == 1                       # qpdf: kod 3 = ostrzeżenia, wynik dobry
    cmd, kw = wolane[0]
    assert cmd[0] == str(tmp_path / "qpdf.exe") and kw["encoding"] == "utf-8" and kw["stdin"] == subprocess.DEVNULL
    assert kw["creationflags"] == (subprocess.CREATE_NO_WINDOW if os.name == "nt" else 0)
    assert K._argv(["/x/ffmpeg", "-i"]) == ["/x/ffmpeg", "-i"]          # jawna ścieżka zostaje
    assert K._argv(["pandoc", "-v"]) == ["pandoc", "-v"]                 # brak programu: błąd powie, czego brak
    with pytest.raises(K.Blad, match=r"qpdf zakończył się błędem \(3\)"):
        K._run(["qpdf", "x"], "qpdf", 10)
    assert K._run(["qpdf", "x"], "qpdf", 10, ok=(0, 3)).returncode == 3


def test_exiftool_argumenty_w_utf8_z_wejscia(monkeypatch, tmp_path):
    """Windows: exiftool.exe (Perl) zamienia w wierszu poleceń „ł”, „ż” spoza strony ANSI w „?”; argumenty idą więc
    z wejścia (`-@ -`) w UTF-8, z `-charset filename=utf8` przed nimi."""
    wolane = []
    monkeypatch.setattr(K, "_run", lambda cmd, silnik, timeout, **k: wolane.append((cmd, k)))
    plik = tmp_path / "Michał Żółć" / "zdjęcie_ż.jpg"
    K._exiftool(["-j", "-G1", str(plik)])
    cmd, kw = wolane[0]
    assert cmd == ["exiftool", "-@", "-"]
    assert kw["wejscie"].splitlines() == ["-charset", "filename=utf8", "-j", "-G1", str(plik)]
    with pytest.raises(K.Blad, match="końca linii"):
        K._exiftool([str(tmp_path / "zła\nnazwa.jpg")])


def test_pandoc_pusty_katalog_danych(tmp_path):
    """E01: pandoc z --data-dir na pusty katalog, bez szablonów i init.lua właściciela (%APPDATA%\\pandoc)."""
    p = K.silnik("pandoc")
    dane = tmp_path / "pandoc-dane"
    cmd = p.polecenie(tmp_path / "a.md", tmp_path / "a.html", "md", "html", K.Opcje(), tmp_path / "f.lua", dane)
    assert f"--data-dir={dane}" in cmd and cmd[-3] == "-o"
    assert not any(x.startswith("--data-dir") for x in
                   p.polecenie(tmp_path / "a.md", tmp_path / "a.html", "md", "html", K.Opcje(), tmp_path / "f.lua"))


def test_chromium_piaskownica_i_druga_proba_na_linuksie(monkeypatch, tmp_path):
    monkeypatch.setattr(K, "chromium", lambda: "/x/chrome-headless-shell")
    cmd = K.Chromium.polecenie(tmp_path / "a.pdf", "http://127.0.0.1:1/__strona.html", "/p", False)
    assert "--no-sandbox" not in cmd and "--proxy-server=127.0.0.1:9" in cmd and cmd[0] == "/x/chrome-headless-shell"
    assert "--no-sandbox" in K.Chromium.polecenie(tmp_path / "a.pdf", "http://x", "/p", True)
    monkeypatch.setattr(K, "_linux", lambda: False)
    assert K.bez_piaskownicy() is False                                  # Windows i macOS: zawsze z piaskownicą
    # Linux, na którym piaskownica nie ruszyła mimo wszystko: druga próba z --no-sandbox
    (tmp_path / "s.html").write_text("<p>x</p>", encoding="utf-8")
    proby = []

    def drukuj(dst, adres, bez):
        proby.append(bez)
        if not bez:
            raise K.Blad("Chromium zakończył się błędem (1):\nNo usable sandbox!")
        dst.write_bytes(b"%PDF-1.4")
    ch = K.silnik("chromium")
    monkeypatch.setattr(ch, "_drukuj", drukuj)
    monkeypatch.setattr(K, "bez_piaskownicy", lambda: False)
    monkeypatch.setattr(K, "_linux", lambda: True)
    assert ch.zamien(tmp_path / "s.html", tmp_path / "s.pdf", "html", "pdf", K.Opcje(), tmp_path)
    assert proby == [False, True]
    proby.clear()
    monkeypatch.setattr(K, "_linux", lambda: False)                      # poza Linuksem błąd idzie dalej
    with pytest.raises(K.Blad, match="sandbox"):
        ch.zamien(tmp_path / "s.html", tmp_path / "t.pdf", "html", "pdf", K.Opcje(), tmp_path)
    assert proby == [False]


def test_qpdf_mniejszy_pdf_bez_ghostscriptu(monkeypatch, tmp_path):
    wolane = []
    monkeypatch.setattr(K, "_run", lambda cmd, silnik, timeout, **k: wolane.append((cmd, k)))
    K.silnik("qpdf").zamien(tmp_path / "a.pdf", tmp_path / "b.pdf", "pdf", "pdf", K.Opcje(jakosc=40), tmp_path)
    cmd, kw = wolane[0]
    assert cmd[0] == "qpdf" and "--optimize-images" in cmd and "--jpeg-quality=40" in cmd
    assert "--object-streams=generate" in cmd and kw["ok"] == (0, 3)
    assert cmd[-2:] == [os.path.abspath(tmp_path / "a.pdf"), os.path.abspath(tmp_path / "b.pdf")]
    assert [K._dpi_jakosci(q) for q in (30, 75, 95)] == [72, 150, 300]   # jak /screen, /ebook, /printer
    # qpdf 12 przelicza też obrazy już w JPEG (sprawdzone na skanie): dokumentacja nie może mówić, że ich nie rusza
    assert "także już w JPEG" in K.Qpdf.__doc__ and "Liczby pikseli qpdf" in K.Qpdf.__doc__


# --------------------------------------------------------------------------- SVG → PNG przez Chromium (E09, macOS)

def _svg(p: Path, korzen: str, tresc: str = '<rect width="40" height="20" fill="#d4213d"/>') -> Path:
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text(f'<?xml version="1.0"?>\n<!-- logo -->\n<svg xmlns="http://www.w3.org/2000/svg" {korzen}>{tresc}'
                 "</svg>\n", encoding="utf-8")
    return p


def test_rozmiar_svg_z_atrybutow_i_viewbox(tmp_path):
    assert K.rozmiar_svg(_svg(tmp_path / "a.svg", 'width="40" height="20"')) == (40, 20)
    assert K.rozmiar_svg(_svg(tmp_path / "b.svg", "width='210mm' height='99mm'")) == pytest.approx((793.7, 374.2), 0.01)
    assert K.rozmiar_svg(_svg(tmp_path / "c.svg", 'viewBox="0 0 120 60"')) == (120, 60)
    assert K.rozmiar_svg(_svg(tmp_path / "d.svg", 'width="300" viewBox="0,0,120,60"')) == (300, 150)
    assert K.rozmiar_svg(_svg(tmp_path / "e.svg", 'width="100%" height="100%" viewBox="0 0 64 32"')) == (64, 32)
    assert K.rozmiar_svg(_svg(tmp_path / "f.svg", "")) == K.SVG_DOMYSLNY        # bez wymiarów: jak <img>
    assert K.rozmiar_svg(_svg(tmp_path / "j.svg", 'viewBox="0 0 1.2.3 x"')) == K.SVG_DOMYSLNY   # zły viewBox: bez błędu
    (tmp_path / "g.svg").write_text("<html>nie svg</html>", encoding="utf-8")
    with pytest.raises(K.Blad, match="nie wygląda na SVG"):
        K.rozmiar_svg(tmp_path / "g.svg")
    duzy = _svg(tmp_path / "h.svg", 'width="100000" height="50000"')
    w, h = K.wymiary_zrzutu(duzy, K.Opcje())                              # plakat: w granicach okna Chromium
    assert max(w, h) <= K.MAX_BOK_SVG and w * h <= K.MAX_PIKSELI_SVG * 1.001 and abs(w / h - 2) < 0.01
    assert K.wymiary_zrzutu(_svg(tmp_path / "i.svg", 'width="800" height="400"'), K.Opcje(rozmiar="50%")) == (400, 200)
    assert K.wymiary_zrzutu(tmp_path / "a.svg", K.Opcje(rozmiar="1080")) == (40, 20)   # nie powiększa


def _png_1x1() -> bytes:
    """Najmniejszy prawdziwy PNG: jeden szary piksel."""
    import struct
    import zlib

    def czesc(nazwa: bytes, dane: bytes) -> bytes:
        return struct.pack(">I", len(dane)) + nazwa + dane + struct.pack(">I", zlib.crc32(nazwa + dane))
    return K.PNG + czesc(b"IHDR", struct.pack(">IIBBBBB", 1, 1, 8, 0, 0, 0, 0)) + czesc(b"IDAT", zlib.compress(b"\0\x80")) \
        + czesc(b"IEND", b"")


def test_svg_przez_chromium_polecenie_i_strona(monkeypatch, tmp_path):
    """Zrzut okna w wymiarach SVG, przezroczyste tło, bez sieci (martwe proxy), SVG jako <img> ze strony serwera."""
    monkeypatch.setattr(K, "chromium", lambda: "/x/chrome-headless-shell")
    monkeypatch.setattr(K, "bez_piaskownicy", lambda: False)
    src = _svg(tmp_path / "Michał Żółć" / "logo_ż.svg", 'width="400" height="200"')
    strony, wolane = [], []

    def run(cmd, silnik, timeout, **kw):
        wolane.append(cmd)
        adres = cmd[-1]
        import urllib.request
        with urllib.request.urlopen(adres, timeout=10) as r:            # noqa: S310 (127.0.0.1)
            strony.append(r.read().decode("utf-8"))
        obraz = adres.rsplit("/", 1)[0] + "/" + strony[-1].split('src="/', 1)[1].split('"', 1)[0]
        with urllib.request.urlopen(obraz, timeout=10) as r:            # noqa: S310
            strony.append((r.headers["Content-Type"], r.read()))
        dst = Path(next(x for x in cmd if x.startswith("--screenshot=")).split("=", 1)[1])
        dst.write_bytes(_png_1x1())
    monkeypatch.setattr(K, "_run", run)
    dst = tmp_path / "out" / "logo_ż.png"
    dst.parent.mkdir()
    assert K.silnik("chromium").zamien(src, dst, "svg", "png", K.Opcje(rozmiar="50%"), tmp_path) == [dst]
    cmd = wolane[0]
    assert cmd[0] == "/x/chrome-headless-shell" and "--no-sandbox" not in cmd
    assert "--window-size=200,100" in cmd and "--default-background-color=00000000" in cmd
    assert "--proxy-server=127.0.0.1:9" in cmd and "--force-device-scale-factor=1" in cmd
    assert "width:200px;height:100px" in strony[0] and "<img" in strony[0]
    assert strony[1] == ("image/svg+xml", src.read_bytes())               # polska nazwa w adresie, typ SVG
    # Chromium nie zrobił PNG: błąd po polsku i bez pliku
    monkeypatch.setattr(K, "_run", lambda cmd, *a, **k: Path(cmd[-2].split("=", 1)[1]).write_bytes(b"nie png"))
    with pytest.raises(K.Blad, match="nie utworzył PNG"):
        K.silnik("chromium").zamien(src, tmp_path / "zly.png", "svg", "png", K.Opcje(), tmp_path)
    assert not (tmp_path / "zly.png").exists()


def test_svg_ffmpeg_z_rozmiarem(silniki):
    silniki(WSZYSTKIE)
    ff = K.silnik("ffmpeg")
    bez = ff.polecenia(Path("a.svg"), Path("a.png"), "svg", "png", K.Opcje(), {})[0]
    assert "-vf" not in bez and bez[-1] == "a.png"
    z = ff.polecenia(Path("a.svg"), Path("a.png"), "svg", "png", K.Opcje(rozmiar="50%"), {})[0]
    assert "iw*0.5" in z[z.index("-vf") + 1]                            # ten sam --rozmiar co w Chromium
    assert K.trasa("svg", "png") == [("svg", "png", "ffmpeg")]           # z librsvg FFmpeg wygrywa (taniej)


def _png_wymiary(p: Path) -> tuple[int, int]:
    dane = p.read_bytes()[:24]
    assert dane[:8] == K.PNG, dane
    return int.from_bytes(dane[16:20], "big"), int.from_bytes(dane[20:24], "big")


@pytest.mark.skipif(K.chromium() is None, reason="brak Chromium (CHROME_PATH)")
def test_prawdziwy_chromium_svg_w_polskim_katalogu(tmp_path):
    src = _svg(tmp_path / "Michał Żółć" / "logo_październik.svg", 'width="40" height="20" viewBox="0 0 40 20"')
    dst = tmp_path / "Michał Żółć" / "logo.png"
    K.silnik("chromium").zamien(src, dst, "svg", "png", K.Opcje(), tmp_path)
    assert _png_wymiary(dst) == (40, 20)
    mniejszy = tmp_path / "logo-maly.png"
    K.silnik("chromium").zamien(_svg(tmp_path / "duzy.svg", 'viewBox="0 0 800 400"'), mniejszy, "svg", "png",
                                K.Opcje(rozmiar="200"), tmp_path)
    assert _png_wymiary(mniejszy) == (200, 100)


# --------------------------------------------------------------------------- pikepdf w Pythonie venvu narzędzi (panel)

def _atrapa_pikepdf(tmp_path: Path, wynik: dict, nazwa: str = "tools-python") -> Path:
    """Python venvu narzędzi: `-c "import pikepdf, PIL"` kończy się kodem 0, zadanie JSON z wejścia → `wynik`."""
    import atrapy
    kod = ("import json, sys\nif '-c' in sys.argv:\n    raise SystemExit(0)\nz = json.loads(sys.stdin.read())\n"
           f"w = {wynik!r}\nw['argv'] = sys.argv[1:]\nw['zadanie'] = z\nprint('log')\nprint(json.dumps(w))\n"
           "raise SystemExit(1 if w.get('blad') else 0)\n")
    return atrapy.program(tmp_path, nazwa, kod)


def test_pikepdf_tutaj_w_venvie_narzedzi_albo_brak(monkeypatch, tmp_path):
    K._ma_pikepdf.cache_clear()
    monkeypatch.setattr(K, "_jest_modul", lambda *n: True)
    assert K.python_pikepdf() == ""                                      # CLI natywnie: venv narzędzi ma pikepdf
    monkeypatch.setattr(K, "_jest_modul", lambda *n: False)
    monkeypatch.delenv("JARVO_TOOLS_PYTHON", raising=False)
    assert K.python_pikepdf() is None and K.Pikepdf().dostepny() is False
    py = _atrapa_pikepdf(tmp_path, {"obrazy": 1})
    monkeypatch.setenv("JARVO_TOOLS_PYTHON", str(py))
    assert K.python_pikepdf() == str(py)                                 # panel w Pythonie Hermesa: venv narzędzi
    bez = __import__("atrapy").program(tmp_path, "bez-pikepdf", "raise SystemExit(1)\n")
    monkeypatch.setenv("JARVO_TOOLS_PYTHON", str(bez))
    assert K.python_pikepdf() is None                                    # Python bez pikepdf się nie liczy
    K._ma_pikepdf.cache_clear()


def test_pikepdf_przez_pythona_venvu_narzedzi(monkeypatch, tmp_path):
    K._ma_pikepdf.cache_clear()
    monkeypatch.setattr(K, "_jest_modul", lambda *n: False)
    monkeypatch.setenv("JARVO_TOOLS_PYTHON", str(_atrapa_pikepdf(tmp_path, {"obrazy": 2})))
    src, dst = tmp_path / "Michał" / "skan_ż.pdf", tmp_path / "Michał" / "mniejszy.pdf"
    assert K.silnik("pikepdf").zamien(src, dst, "pdf", "pdf", K.Opcje(jakosc=40), tmp_path) == [dst]
    zly = _atrapa_pikepdf(tmp_path, {"blad": "PDF jest zabezpieczony hasłem: zdejmij zabezpieczenie"}, "zly-python")
    monkeypatch.setenv("JARVO_TOOLS_PYTHON", str(zly))
    with pytest.raises(K.Blad, match="zabezpieczony hasłem"):
        K.silnik("pikepdf").zamien(src, dst, "pdf", "pdf", K.Opcje(), tmp_path)
    w = K._zadanie_w(str(zly), "--pikepdf-zadanie", {"pdf": str(src)}, "pikepdf", "venvu narzędzi")
    assert w["argv"][:3] == ["-I", "-X", "utf8"] and w["argv"][3].endswith("konwertuj.py")
    assert w["argv"][4] == "--pikepdf-zadanie" and w["zadanie"]["pdf"] == str(src)
    K._ma_pikepdf.cache_clear()


def test_main_pikepdf_zadanie_i_bledy_po_polsku(monkeypatch, capsys):
    import io
    monkeypatch.setattr(K.sys, "stdin", io.StringIO(json.dumps({"pdf": "a.pdf", "wyjscie": "b.pdf", "jakosc": 40})))
    monkeypatch.setattr(K, "mniejszy_pdf", lambda src, dst, q: 3)
    assert K.main(["--pikepdf-zadanie"]) == 0
    assert json.loads(capsys.readouterr().out.strip().splitlines()[-1]) == {"obrazy": 3}

    class PasswordError(Exception):
        pass

    def haslo(src, dst, q):
        raise PasswordError("encrypted")
    monkeypatch.setattr(K, "mniejszy_pdf", haslo)
    assert K.wykonaj_pikepdf({"pdf": "a.pdf", "wyjscie": "b.pdf"}) == {
        "blad": "PDF jest zabezpieczony hasłem: zdejmij zabezpieczenie i spróbuj jeszcze raz."}
    monkeypatch.setattr(K, "mniejszy_pdf", lambda *a: (_ for _ in ()).throw(ValueError("zły xref")))
    assert K.wykonaj_pikepdf({"pdf": "a.pdf", "wyjscie": "b.pdf"})["blad"].startswith("pikepdf: nie zmniejszę")
    K._do_pythona_z_pillow(["--pikepdf-zadanie"])                         # pomocnik zostaje w swoim Pythonie


def test_formaty_mowia_gdzie_biegna_pomocnicy(silniki, monkeypatch):
    silniki(WSZYSTKIE)
    monkeypatch.setattr(K, "python_pdfium", lambda: "")
    monkeypatch.setattr(K, "python_konwertera", lambda: None)
    monkeypatch.setattr(K, "python_pikepdf", lambda: "C:/Jarvo/program/venvs/narzedzia/Scripts/python.exe")
    fm = K.formaty()
    assert fm["pomocnicy"] == {"pdfium": "ten Python", "pikepdf": "C:/Jarvo/program/venvs/narzedzia/Scripts/python.exe",
                               "konwerter": None}
    assert fm["python"] == Path(sys.executable).as_posix()


# --------------------------------------------------------------------------- LibreOffice: snap, graf po instalacji

def test_libreoffice_ze_snapa_pomijany(monkeypatch, tmp_path):
    monkeypatch.setattr(K, "_linux", lambda: True)
    prawdziwa = os.path.realpath
    monkeypatch.setattr(K.os.path, "realpath",
                        lambda p, *a, **k: "/usr/bin/snap" if str(p).startswith("/snap/") else prawdziwa(p, *a, **k))
    assert K.ze_snapa("/snap/bin/libreoffice") and not K.ze_snapa("/usr/bin/soffice")
    monkeypatch.setattr(K, "program", lambda n: "/snap/bin/libreoffice" if n == "libreoffice" else None)
    assert K._soffice_z_path() is None
    monkeypatch.setattr(K, "program", lambda n: {"soffice": "/snap/bin/soffice", "libreoffice": "/usr/bin/libreoffice"}[n])
    assert K._soffice_z_path() == "/usr/bin/libreoffice"
    monkeypatch.setattr(K, "_linux", lambda: False)
    assert not K.ze_snapa("/snap/bin/libreoffice")                       # poza Linuksem snapów nie ma


def test_graf_od_nowa_gdy_pojawi_sie_libreoffice(silniki, monkeypatch):
    """Konwerter panelu żyje długo: LibreOffice zainstalowany po radzie z komunikatu działa bez restartu."""
    silniki(WSZYSTKIE)
    jest = {"lo": None}
    monkeypatch.setattr(K, "soffice", lambda: jest["lo"])
    monkeypatch.setattr(K.silnik("libreoffice"), "dostepny", lambda: jest["lo"] is not None)
    assert K.trasa("xlsx", "pdf") is None
    jest["lo"] = "C:/Program Files/LibreOffice/program/soffice.com"
    assert K.trasa("xlsx", "pdf") == [("xlsx", "pdf", "libreoffice")]    # bez K._graf.cache_clear()


# --------------------------------------------------------------------------- piaskownica Chromium i ścieżki obrazu

def test_bez_piaskownicy_bez_przestrzeni_nazw(monkeypatch, tmp_path):
    monkeypatch.setattr(K, "_linux", lambda: True)
    monkeypatch.setattr(K, "_w_kontenerze", lambda: False)
    monkeypatch.setattr(K.os, "geteuid", lambda: 1000, raising=False)
    pliki = {n: tmp_path / n for n in ("apparmor", "limit", "clone")}
    monkeypatch.setattr(K, "USERNS_APPARMOR", pliki["apparmor"])
    monkeypatch.setattr(K, "USERNS_LIMIT", pliki["limit"])
    monkeypatch.setattr(K, "USERNS_CLONE", pliki["clone"])
    assert K.bez_piaskownicy() is False                                   # nic nie wiadomo: z piaskownicą
    for nazwa, zla in (("apparmor", "1"), ("limit", "0"), ("clone", "0")):
        for p in pliki.values():
            p.unlink(missing_ok=True)
        pliki[nazwa].write_text(zla + "\n", encoding="utf-8")
        assert K.bez_piaskownicy() is True, nazwa
    pliki["clone"].write_text("1\n", encoding="utf-8")
    pliki["limit"].write_text("63000\n", encoding="utf-8")
    pliki["apparmor"].write_text("0\n", encoding="utf-8")
    assert K.bez_piaskownicy() is False
    monkeypatch.setattr(K.os, "geteuid", lambda: 0, raising=False)
    assert K.bez_piaskownicy() is True                                    # root


@pytest.mark.windows_only
def test_windows_bez_sciezek_obrazu(monkeypatch, tmp_path):
    """`\\.dockerenv` na bieżącym dysku może założyć każdy użytkownik."""
    assert K._w_kontenerze() is False
    monkeypatch.setattr(K, "_pdfium_tutaj", lambda: False)
    monkeypatch.delenv("JARVO_OCR_PYTHON", raising=False)
    assert K.python_pdfium() is None
    monkeypatch.setenv("JARVO_ROOT", str(tmp_path))
    assert K.natywnie() is True


def test_python_pdfium_tutaj_venv_ocr_albo_brak(monkeypatch, tmp_path):
    ocr_py = tmp_path / "ocr" / ("python.exe" if os.name == "nt" else "python")
    ocr_py.parent.mkdir()
    ocr_py.write_bytes(b"")
    monkeypatch.setattr(K, "python_konwertera", lambda: None)
    monkeypatch.setattr(K, "_pobierze_sie", lambda: False)
    monkeypatch.setattr(K, "_pdfium_tutaj", lambda: True)
    assert K.python_pdfium() == ""                                       # pypdfium2 w tym Pythonie
    monkeypatch.setattr(K, "_pdfium_tutaj", lambda: False)
    monkeypatch.setenv("JARVO_OCR_PYTHON", str(ocr_py))
    assert K.python_pdfium() == str(ocr_py)                              # natywnie venv OCR z instalacji
    monkeypatch.setenv("JARVO_OCR_PYTHON", sys.executable)               # ten sam Python: nie pomoże
    assert K.python_pdfium() is None and K.Pdfium().dostepny() is False


def test_pdfium_przez_pythona_venvu_ocr(monkeypatch, tmp_path):
    """Bez pypdfium2 tutaj zadanie idzie JSON-em przez wejście do Pythona venvu OCR (ten sam skrypt
    z --pdfium-zadanie), a wynik wraca w ostatniej linii wyjścia."""
    import atrapy
    kod = ("import json, sys\nz = json.loads(sys.stdin.read())\nprint('log pomocnika')\n"
           "print(json.dumps({'argv': sys.argv[1:], 'zadanie': z, 'pliki': [[3, 'x']]}, ensure_ascii=False))\n")
    py = atrapy.program(tmp_path, "ocr-python", kod)
    monkeypatch.setattr(K, "_pdfium_tutaj", lambda: False)
    monkeypatch.setenv("JARVO_OCR_PYTHON", str(py))
    w = K._pdfium({"rodzaj": "strony", "pdf": "C:/Michał Żółć/faktura_październik.pdf"})
    assert w["argv"][:3] == ["-I", "-X", "utf8"] and w["argv"][3].endswith("konwertuj.py")
    assert w["argv"][4] == "--pdfium-zadanie" and w["zadanie"]["pdf"] == "C:/Michał Żółć/faktura_październik.pdf"
    zly = atrapy.program(tmp_path, "zly-python", "import json\nprint(json.dumps({'blad': 'PDF ma 300 stron'}))\n"
                                                  "raise SystemExit(1)\n")
    monkeypatch.setenv("JARVO_OCR_PYTHON", str(zly))
    with pytest.raises(K.Blad, match="300 stron"):
        K._pdfium({"rodzaj": "tekst", "pdf": "a.pdf"})


def test_pdfium_strony_z_numerami_i_tekst(monkeypatch, tmp_path):
    zadania = []

    def pdfium(z):
        zadania.append(z)
        if z["rodzaj"] == "tekst":
            Path(z["wyjscie"]).write_text("tekst", encoding="utf-8")
            return {"liczba": 2, "pliki": [[0, z["wyjscie"]]]}
        pliki = []
        for nr in (2, 11):
            p = Path(z["katalog"]) / f"s-{nr:04d}.{z['na']}"
            p.write_bytes(b"png")
            pliki.append([nr, str(p)])
        return {"liczba": 12, "pliki": pliki}
    monkeypatch.setattr(K, "_pdfium", pdfium)
    s = K.silnik("pdfium")
    out = s.zamien(tmp_path / "a.pdf", tmp_path / "a.png", "pdf", "png", K.Opcje(strony="2,11", dpi=200), tmp_path)
    assert [p.name for p in out] == ["a-02.png", "a-11.png"]
    assert zadania[0]["strony"] == "2,11" and zadania[0]["dpi"] == 200 and zadania[0]["jakosc"] == 90
    assert s.zamien(tmp_path / "a.pdf", tmp_path / "a.txt", "pdf", "txt", K.Opcje(), tmp_path) == [tmp_path / "a.txt"]
    assert zadania[1]["rodzaj"] == "tekst" and zadania[1]["wyjscie"] == os.path.abspath(tmp_path / "a.txt")


def test_main_pdfium_zadanie_z_wejscia(monkeypatch, capsys):
    import io
    monkeypatch.setattr(K.sys, "stdin", io.StringIO(json.dumps({"rodzaj": "tekst", "pdf": "a.pdf"})))
    monkeypatch.setattr(K, "wykonaj_pdfium", lambda z: {"liczba": 1, "pliki": [[0, z["pdf"]]]})
    assert K.main(["--pdfium-zadanie"]) == 0
    assert json.loads(capsys.readouterr().out.strip().splitlines()[-1]) == {"liczba": 1, "pliki": [[0, "a.pdf"]]}
    monkeypatch.setattr(K.sys, "stdin", io.StringIO("{}"))

    def zle(z):
        raise KeyError("pdf")
    monkeypatch.setattr(K, "wykonaj_pdfium", zle)
    assert K.main(["--pdfium-zadanie"]) == 1
    assert "PDFium: KeyError" in json.loads(capsys.readouterr().out.strip())["blad"]


def test_soffice_dodatek_wlasciciel_i_zmienna(monkeypatch, tmp_path):
    """E07: JARVO_SOFFICE, dodatek z <JARVO_ROOT>/stan/narzedzia.json, PATH, a na końcu LibreOffice właściciela
    w typowym miejscu (Windows: Program Files z soffice.com, który czeka na koniec konwersji)."""
    for zm in ("JARVO_SOFFICE", "JARVO_ROOT"):
        monkeypatch.delenv(zm, raising=False)
    monkeypatch.setattr(K.shutil, "which", lambda n: None)
    monkeypatch.setattr(K, "_soffice_systemu", lambda: None)
    assert K.soffice() is None
    wlasny = tmp_path / "moj" / "soffice.exe"
    wlasny.parent.mkdir()
    wlasny.write_bytes(b"")
    monkeypatch.setenv("JARVO_SOFFICE", str(wlasny))
    assert K.soffice() == str(wlasny)
    monkeypatch.delenv("JARVO_SOFFICE")
    dodatek = tmp_path / "program" / "narzedzia" / "libreoffice" / "26.8.1"
    (dodatek / "program").mkdir(parents=True)
    (dodatek / "program" / "soffice.com").write_bytes(b"")
    (tmp_path / "stan").mkdir()
    (tmp_path / "stan" / "narzedzia.json").write_text(json.dumps({"libreoffice": {"katalog": str(dodatek)}}),
                                                      encoding="utf-8")
    monkeypatch.setenv("JARVO_ROOT", str(tmp_path))
    assert K.soffice() == str(dodatek / "program" / "soffice.com")      # dodatek bez zmiennej w środowisku
    deb = tmp_path / "deb"
    (deb / "opt" / "libreoffice26.8" / "program").mkdir(parents=True)
    (deb / "opt" / "libreoffice26.8" / "program" / "soffice").write_bytes(b"")
    assert K._soffice_w(deb) == str(deb / "opt" / "libreoffice26.8" / "program" / "soffice")
    app = tmp_path / "LibreOffice.app" / "Contents" / "MacOS"
    app.mkdir(parents=True)
    (app / "soffice").write_bytes(b"")
    assert K._soffice_w(tmp_path / "LibreOffice.app") == str(app / "soffice")


@pytest.mark.windows_only
def test_soffice_wlasciciela_w_program_files(monkeypatch, tmp_path):
    pf = tmp_path / "Program Files"
    (pf / "LibreOffice" / "program").mkdir(parents=True)
    for n in ("soffice.exe", "soffice.com"):
        (pf / "LibreOffice" / "program" / n).write_bytes(b"")
    for zm in ("ProgramW6432", "ProgramFiles(x86)", "LOCALAPPDATA"):
        monkeypatch.delenv(zm, raising=False)
    monkeypatch.setenv("ProgramFiles", str(pf))
    assert K._soffice_systemu() == str(pf / "LibreOffice" / "program" / "soffice.com")


def test_libreoffice_polecenie_z_wlasnym_profilem(monkeypatch, tmp_path):
    wolane = []
    monkeypatch.setattr(K, "soffice", lambda: "C:/Program Files/LibreOffice/program/soffice.com")

    def run(cmd, silnik, timeout, **k):
        wolane.append(cmd)
        wyj = Path(cmd[cmd.index("--outdir") + 1])
        (wyj / "tabela.pdf").write_bytes(b"%PDF")
    monkeypatch.setattr(K, "_run", run)
    src = tmp_path / "tabela.xlsx"
    src.write_bytes(b"x")
    assert K.silnik("libreoffice").zamien(src, tmp_path / "w.pdf", "xlsx", "pdf", K.Opcje(), tmp_path)
    cmd = wolane[0]
    assert cmd[0].endswith("soffice.com") and cmd[1].startswith("-env:UserInstallation=file:")
    assert "--headless" in cmd and cmd[cmd.index("--convert-to") + 1] == "pdf"
    assert (tmp_path / "w.pdf").read_bytes() == b"%PDF"


def test_python_z_pillow_z_instalacji(monkeypatch, tmp_path):
    for zm in ("HERMES_SRC", "JARVO_HERMES_BIN"):
        monkeypatch.delenv(zm, raising=False)
    assert K.python_z_pillow() is None
    py = tmp_path / "hermes" / ".venv" / ("Scripts/python.exe" if os.name == "nt" else "bin/python")
    py.parent.mkdir(parents=True)
    py.write_bytes(b"")
    monkeypatch.setenv("HERMES_SRC", str(tmp_path / "hermes"))
    assert K.python_z_pillow() == str(py)
    monkeypatch.delenv("HERMES_SRC")
    monkeypatch.setenv("JARVO_HERMES_BIN", str(py.parent / ("hermes.exe" if os.name == "nt" else "hermes")))
    assert K.python_z_pillow() == str(py)


def test_bez_przeskoku_z_pillow_albo_dla_pomocnika(monkeypatch):
    monkeypatch.setattr(K, "python_z_pillow", lambda: "/x/python")
    monkeypatch.setattr(K, "_jest_modul", lambda *n: True)               # Pillow jest tutaj
    K._do_pythona_z_pillow(["a.png", "--na", "jpg"])
    monkeypatch.setattr(K, "_jest_modul", lambda *n: False)
    K._do_pythona_z_pillow(["--pdfium-zadanie"])                         # pomocnik PDFium zostaje w swoim Pythonie
    monkeypatch.setattr(K, "python_z_pillow", lambda: None)
    K._do_pythona_z_pillow(["a.png", "--na", "jpg"])                     # brak Pythona z Pillow: bez przeskoku


@pytest.mark.windows_only
def test_przeskok_do_pythona_z_pillow_oddaje_kod_i_wyjscie(monkeypatch, tmp_path, capfd):
    """Windows: venv narzędzi floty bez Pillow → ten sam skrypt w Pythonie Hermesa w nowym procesie, z -X utf8."""
    import atrapy
    py = atrapy.program(tmp_path, "hermes-python", "import sys\nprint('hermes', *sys.argv[1:])\nsys.exit(4)\n")
    monkeypatch.setattr(K, "_jest_modul", lambda *n: False)
    monkeypatch.setattr(K, "python_z_pillow", lambda: str(py))
    with pytest.raises(SystemExit) as e:
        K._do_pythona_z_pillow(["zdjęcie.heic", "--na", "jpg"])
    assert e.value.code == 4
    out = capfd.readouterr().out
    assert out.split()[:4] == ["hermes", "-I", "-X", "utf8"] and "konwertuj.py" in out and "--na jpg" in out


@pytest.mark.posix_only
def test_przeskok_do_pythona_z_pillow_na_posix_przez_execv(monkeypatch):
    wolania = []

    def execv(p, argv):
        wolania.append((p, argv))
        raise SystemExit(0)
    monkeypatch.setattr(K, "_jest_modul", lambda *n: False)
    monkeypatch.setattr(K, "python_z_pillow", lambda: "/x/hermes/.venv/bin/python")
    monkeypatch.setattr(K.os, "execv", execv)
    with pytest.raises(SystemExit):
        K._do_pythona_z_pillow(["a.heic", "--na", "jpg"])
    p, argv = wolania[0]
    assert p == "/x/hermes/.venv/bin/python" and argv[1] == "-I" and argv[2].endswith("konwertuj.py")
    assert argv[3:] == ["a.heic", "--na", "jpg"]


# --------------------------------------------------------------------------- natywnie: prawdziwe programy

def _pdfium_jest() -> bool:
    return K.python_pdfium() is not None


@pytest.mark.skipif(not _pdfium_jest(), reason="brak pypdfium2 (tutaj ani w venvie OCR: JARVO_OCR_PYTHON)")
def test_prawdziwy_pdfium_strony_i_tekst_w_polskim_katalogu(tmp_path):
    K._graf.cache_clear()
    pdf = pdf_z_tekstem(tmp_path / "Michał Żółć" / "faktura_październik.pdf", stron=3)
    r = K.konwertuj(pdf, "png", opt=K.Opcje(strony="2-3", dpi=72))
    assert [Path(p).name for p in r["pliki"]] == ["faktura_październik-02.png", "faktura_październik-03.png"]
    assert all(Path(p).read_bytes()[:8] == b"\x89PNG\r\n\x1a\n" for p in r["pliki"]) and "pdfium" in r["trasa"][0]
    jpg = K.konwertuj(pdf, "jpg", opt=K.Opcje(strony="1", jakosc=60))["pliki"][0]
    assert Path(jpg).read_bytes()[:3] == b"\xff\xd8\xff"
    txt = Path(K.konwertuj(pdf, "txt")["pliki"][0]).read_text(encoding="utf-8")
    assert [x for x in txt.split("\n") if x.strip()] == [f"Faktura 2026 Zolc {i}" for i in (1, 2, 3)]
    with pytest.raises(K.Blad, match="nie wybiera"):
        K.konwertuj(pdf, "png", opt=K.Opcje(strony="9-"))
    K._graf.cache_clear()


@pytest.mark.skipif(not shutil.which("qpdf"), reason="brak qpdf")
def test_prawdziwy_qpdf_mniejszy_pdf_i_laczenie(tmp_path):
    """Sam silnik qpdf (tam, gdzie są też pikepdf albo Ghostscript, trasa poszłaby nimi): obraz w Flate → JPEG."""
    K._graf.cache_clear()
    skan = pdf_z_obrazem(tmp_path / "Michał Żółć" / "skan_ż.pdf")
    dst = tmp_path / "Michał Żółć" / "mniejszy.pdf"
    K.silnik("qpdf").zamien(skan, dst, "pdf", "pdf", K.Opcje(jakosc=50), tmp_path)
    assert dst.read_bytes()[:5] == b"%PDF-" and K.liczba_stron(dst) == 1
    assert dst.stat().st_size < skan.stat().st_size / 2 and b"/DCTDecode" in dst.read_bytes()
    a = pdf_z_tekstem(tmp_path / "Michał" / "umowa_ż.pdf", stron=2)
    b = pdf_z_tekstem(tmp_path / "Michał" / "aneks.pdf")
    r = K.konwertuj(a, "pdf", dst=tmp_path / "mniejszy-tekst.pdf", opt=K.Opcje(jakosc=50))
    assert Path(r["pliki"][0]).read_bytes()[:5] == b"%PDF-" and K.liczba_stron(Path(r["pliki"][0])) == 2
    w = K.polacz([a, b], tmp_path / "razem.pdf")
    assert K.liczba_stron(Path(w["pliki"][0])) == 3
    K._graf.cache_clear()


@pytest.mark.skipif(not (shutil.which("exiftool") and shutil.which("ffmpeg")), reason="brak exiftool albo ffmpeg")
def test_prawdziwy_exiftool_w_katalogu_z_polskimi_znakami(tmp_path):
    """Windows: bez argumentów z wejścia exiftool nie znalazłby „zdjęcie_ż.jpg” w „Michał Żółć”."""
    K._graf.cache_clear()
    kat = tmp_path / "Michał Żółć"
    kat.mkdir()
    jpg = kat / "zdjęcie_ż.jpg"
    subprocess.run([shutil.which("ffmpeg"), "-loglevel", "error", "-f", "lavfi", "-i", "testsrc2=size=160x120",
                    "-frames:v", "1", str(jpg)], check=True)
    K._exiftool(["-q", "-overwrite_original", "-Make=Apple", "-Model=iPhone 15 Pro", "-GPSLatitude=50.0614",
                 "-GPSLatitudeRef=N", "-GPSLongitude=19.9366", "-GPSLongitudeRef=E", str(jpg)])
    m = K.metadane(jpg)
    assert {"miejsce", "urzadzenie"} <= set(m["wrazliwe"]) and m["wrazliwe"]["miejsce"]["wartosc"] == "50.0614, 19.9366"
    out = Path(K.usun_metadane(jpg)["pliki"][0])
    assert out.name == "zdjęcie_ż-bez-metadanych.jpg" and K.metadane(out)["czysty"]
    K._graf.cache_clear()


def _pikepdf_jest() -> bool:
    return K._jest_modul("pikepdf", "PIL")


@pytest.mark.skipif(not _pikepdf_jest(), reason="brak pikepdf i Pillow w tym Pythonie")
def test_prawdziwy_pikepdf_przelicza_duzy_obraz(tmp_path):
    import zlib
    import pikepdf
    from PIL import Image
    pdf = pikepdf.new()
    pdf.add_blank_page(page_size=(595, 842))
    strona = pdf.pages[0]
    obraz = Image.effect_noise((3000, 2000), 64).convert("RGB")         # dużo więcej pikseli, niż A4 potrzebuje
    xobj = pikepdf.Stream(pdf, zlib.compress(obraz.tobytes()))
    xobj.Type, xobj.Subtype = pikepdf.Name.XObject, pikepdf.Name.Image
    xobj.Width, xobj.Height, xobj.BitsPerComponent = 3000, 2000, 8
    xobj.ColorSpace, xobj.Filter = pikepdf.Name.DeviceRGB, pikepdf.Name.FlateDecode
    strona.Resources = pikepdf.Dictionary(XObject=pikepdf.Dictionary(Im0=xobj))
    strona.Contents = pikepdf.Stream(pdf, b"q 500 0 0 333 40 400 cm /Im0 Do Q")
    src = tmp_path / "skan.pdf"
    pdf.save(src)
    dst = tmp_path / "mniejszy.pdf"
    assert K.mniejszy_pdf(src, dst, 30) == 1
    assert dst.stat().st_size < src.stat().st_size / 4
    with pikepdf.open(dst) as wynik:
        im = next(iter(wynik.pages[0].get_images().values()))
        assert im.Filter == pikepdf.Name.DCTDecode and im.Width <= 595


def _pikepdf_w_venvie() -> bool:
    K._ma_pikepdf.cache_clear()
    return bool(K.python_pikepdf())


@pytest.mark.skipif(not _pikepdf_w_venvie(), reason="brak Pythona venvu narzędzi z pikepdf (JARVO_TOOLS_PYTHON)")
def test_prawdziwy_pikepdf_przez_venv_narzedzi(tmp_path):
    """Natywnie: pytest w Pythonie bez pikepdf, mniejszy PDF robi Python venvu narzędzi (jak Konwerter panelu)."""
    skan = pdf_z_obrazem(tmp_path / "Michał Żółć" / "skan_październik.pdf", 1600, 1200)
    dst = tmp_path / "Michał Żółć" / "mniejszy.pdf"
    K.silnik("pikepdf").zamien(skan, dst, "pdf", "pdf", K.Opcje(jakosc=30), tmp_path)
    dane = dst.read_bytes()
    assert dane[:5] == b"%PDF-" and len(dane) < skan.stat().st_size / 8 and b"/DCTDecode" in dane
    assert b"/Width 1600" not in dane                                     # obraz zmniejszony do 72 dpi strony


# --------------------------------------------------------------------------- test na żywo: tests/live/natywnie_dokumenty.py

def test_test_na_zywo_bez_instalacji_konczy_sie_raportem(tmp_path, capsys):
    live = load_script("tests/live/natywnie_dokumenty.py", "natywnie_dokumenty_test")
    korzen = tmp_path / "jarvo"
    korzen.mkdir()
    assert live.main(["--wyniki", str(tmp_path / "wyniki"), "--korzen", str(korzen)]) == 1
    raport = json.loads((tmp_path / "wyniki" / "raport.json").read_text(encoding="utf-8"))
    assert "current.json" in raport["blad"] and raport["punkty"] == [] and raport["ok"] is False
    assert raport["tryb"] == "natywnie" and isinstance(raport["sek"], float)
    assert json.loads(capsys.readouterr().out) == raport                  # ten sam raport na stdout
    assert live.bez_ogonkow("Zażółć  Gęślą JAŹŃ") == "zazolc gesla jazn"
    assert [nr for nr, *_ in live.PUNKTY] == [1, 2, 3, 5, 6, 7, 8, 10, 11] and live.DOMYSLNE == {1, 2, 3, 5, 6, 7, 8, 10}
    # złe argumenty: kod 2 (argparse)
    for zle in (["--wyniki", str(tmp_path), "--punkty", "1,x"], ["--punkty", "1"]):
        with pytest.raises(SystemExit) as e:
            live._argumenty(zle)
        assert e.value.code == 2, zle
    assert live._argumenty(["--wyniki", "w", "--punkty", "7, 11"]).wybrane == {7, 11}
    png = tmp_path / "a.png"
    png.write_bytes(K.PNG + b"\0\0\0\rIHDR" + (40).to_bytes(4, "big") + (20).to_bytes(4, "big") + b"\x08\x06")
    assert live.png_wymiary(png) == (40, 20, 6)
    # sprzątanie: pliki próby i puste katalogi wyników panelu w skrzynce, sama skrzynka zostaje
    skrzynka = tmp_path / "inbox"
    wynik = skrzynka / "2026-10-25" / "konwerter" / "a.jpg"
    wynik.parent.mkdir(parents=True)
    wynik.write_bytes(b"x")
    assert live._sprzatnij([wynik], skrzynka) == [] and skrzynka.is_dir() and not any(skrzynka.iterdir())


def test_test_na_zywo_przegladarka_to_chrome_z_systemu(tmp_path, monkeypatch):
    """Punkt 1 testu na żywo: natywnie CHROME_PATH to Google Chrome z systemu (jarvo/chrome.py, decyzja z 29.11), nie
    kopia w `<program>`; brak Chrome kończy się zdaniem z poleceniem instalacji."""
    import types
    live = load_script("tests/live/natywnie_dokumenty.py", "natywnie_dokumenty_test")
    program = tmp_path / "jarvo" / "program"
    systemowy, kopia = tmp_path / "opt" / "google" / "chrome" / "chrome", program / "narzedzia" / "chs" / "chrome"
    for p in (systemowy, kopia):
        p.parent.mkdir(parents=True)
        p.write_bytes(b"")
    markowy = {"tak": True}
    monkeypatch.setattr(live.chrome, "markowy", lambda p: markowy["tak"])
    inst = object.__new__(live.Instalacja)
    inst.u = types.SimpleNamespace(program=program)

    def blad(chrome_path, proba):
        inst.chrome, inst.env = chrome_path, {live.chrome.ZMIENNA_PROBY: str(proba)}
        return inst.blad_przegladarki()
    assert blad(str(systemowy), systemowy) is None
    assert "brak CHROME_PATH" in blad(None, tmp_path / "nie-ma") and "Brak Google Chrome" in blad(None, systemowy)
    assert "którego nie ma" in blad(str(tmp_path / "nie-ma"), systemowy)
    assert "to nie Google Chrome z systemu" in blad(str(kopia), systemowy)
    assert "z marką Google" in blad(str(kopia), kopia), "kopia przeglądarki w <program> to stan sprzed decyzji"
    markowy["tak"] = False
    assert "z marką Google" in blad(str(systemowy), systemowy), "Chromium bez marki to nie Google Chrome"


# --------------------------------------------------------------------------- jarvo: pack.py natywnie (F05)

PACK = load_script("profiles/jarvo/scripts/pack.py")


def test_pack_drugi_raz_z_plikiem_tylko_do_odczytu(tmp_path, capsys):
    """Windows: poprzedni pakiet roli z plikiem tylko do odczytu (np. obiekt gita) też znika przy kolejnym pakowaniu."""
    import stat
    misja = tmp_path / "misja"
    (misja / "rynek" / "out").mkdir(parents=True)
    (misja / "rynek" / "out" / "RAPORT_źródła.md").write_text("x", encoding="utf-8")
    out = misja / "zlozenie" / "out"
    assert PACK.main([str(misja), "--out", str(out)]) == 0
    stary = out / "pakiet" / "rynek" / "stary.txt"
    stary.write_text("x", encoding="utf-8")
    os.chmod(stary, stat.S_IREAD)
    capsys.readouterr()
    assert PACK.main([str(misja), "--out", str(out)]) == 0
    wynik = json.loads(capsys.readouterr().out)
    assert wynik["plikow"] == 1 and not stary.exists()
    import zipfile
    with zipfile.ZipFile(out / "pakiet.zip") as z:
        info = z.getinfo("pakiet/rynek/RAPORT_źródła.md")
        assert info.flag_bits & 0x800                                      # nazwa w UTF-8
