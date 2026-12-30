"""Warsztat Wideografa na prawdziwych krótkich plikach: podpisy, zielone tło, rolki, dźwięk filmu, napisy, kontrola,
stock i inspiracje. Każdy test sprawdza to, co dostaje użytkownik: plik po eksporcie, komunikat i kod wyjścia."""

from __future__ import annotations

import array
import http.server
import json
import os
import shutil
import subprocess
import sys
import threading
import time
from pathlib import Path

import pytest

import atrapy
from conftest import REPO

sys.path.insert(0, str(REPO / "profiles/jarvo-wideo/scripts"))
import dwa_ekrany  # noqa: E402
import film  # noqa: E402
import inspiracje  # noqa: E402
import klipy  # noqa: E402
import krytyka  # noqa: E402
import malarz  # noqa: E402
import montaz  # noqa: E402
import napisy  # noqa: E402
import qa_wideo  # noqa: E402
import stock  # noqa: E402
import typografia  # noqa: E402
import wideo_lib as wl  # noqa: E402

needs_ffmpeg = pytest.mark.skipif(not shutil.which("ffmpeg"), reason="brak FFmpeg")


def lavfi(plik: Path, *wejscia: str, opcje: tuple[str, ...] = ()) -> Path:
    wej = [x for w in wejscia for x in ("-f", "lavfi", "-i", w)]
    subprocess.run(["ffmpeg", "-nostdin", "-loglevel", "error", "-y", *wej, *opcje, str(plik)], check=True)
    return plik


def pcm(plik: Path) -> array.array:
    """Dźwięk pliku: mono, 8 kHz."""
    r = subprocess.run(["ffmpeg", "-nostdin", "-loglevel", "error", "-i", str(plik), "-vn", "-ac", "1", "-ar", "8000",
                        "-f", "s16le", "-"], capture_output=True, check=True)
    a = array.array("h")
    a.frombytes(r.stdout)
    return a


def szczyt(a: array.array, od: float, do: float) -> int:
    return max((abs(x) for x in a[int(od * 8000):int(do * 8000)]), default=0)


def ton(a: array.array, od: float, do: float) -> float:
    """Częstotliwość czystego tonu z liczby przejść przez zero."""
    k = a[int(od * 8000):int(do * 8000)]
    return sum((x < 0) != (y < 0) for x, y in zip(k, k[1:])) / 2 / (do - od)


def klatka(plik: Path, t: float, w: int, h: int) -> bytes:
    r = subprocess.run(["ffmpeg", "-nostdin", "-loglevel", "error", "-ss", str(t), "-i", str(plik), "-frames:v", "1",
                        "-vf", f"scale={w}:{h}", "-f", "rawvideo", "-pix_fmt", "gray", "-"], capture_output=True, check=True)
    return r.stdout


@pytest.fixture()
def cache(tmp_path, monkeypatch) -> Path:
    monkeypatch.setenv("JARVO_WIDEO_CACHE", str(tmp_path / "cache"))
    return tmp_path / "cache"


# ------------------------------------------------------------------ podpisy poza Linuksem

@needs_ffmpeg
@pytest.mark.parametrize("uklad", dwa_ekrany.UKLADY)
def test_podpisy_z_krojem_instalacji_gdy_system_nie_ma_dejavu(tmp_path, monkeypatch, uklad):
    """macOS i Windows nie mają DejaVu w /usr/share: podpis z polskimi znakami bierze krój z instalacji Jarva."""
    pytest.importorskip("PIL")
    kroje = tmp_path / "Kroje Jarva ąę"
    kroje.mkdir()
    zrodlo = next((p for p in wl.pliki_krojow(gruby=True) if p.is_file()), None)
    if zrodlo is None:
        pytest.skip("brak kroju z polskimi znakami")
    kroj = kroje / "DejaVuSans-Bold.ttf"
    shutil.copy2(zrodlo, kroj)
    monkeypatch.setenv("JARVO_FONTY_DEJAVU", str(kroje))
    monkeypatch.setattr(wl, "_kroje_systemu", lambda gruby: [tmp_path / "nie-ma.ttf"])
    assert Path(dwa_ekrany._font(46).path) == kroj
    zdj = lavfi(tmp_path / "z.png", "color=gray:s=200x200", opcje=("-frames:v", "1"))
    wyniki = []
    for nazwa, podpisy in (("bez", []), ("z", ["Żółć", "Gęś"])):
        out, _ = dwa_ekrany.zloz(zdj, zdj, tmp_path / f"{nazwa}.mp4", uklad=uklad, fmt="1:1", sek=0.2, podpisy=podpisy,
                                 test_pauzy=False)
        wyniki.append(klatka(out, 0, 1080, 1080))
    zmienione = [i for i, (a, b) in enumerate(zip(*wyniki)) if abs(a - b) > 40]
    assert len(zmienione) > 1000 and max(wyniki[1][i] for i in zmienione) > 230      # ciemna pigułka i białe litery


# ------------------------------------------------------------------ zielone tło: JPG i WebP

@pytest.mark.parametrize("rozszerzenie", ["jpg", "webp"])
def test_wytnij_ze_zdjecia_jpg_i_webp(tmp_path, rozszerzenie, capsys):
    np = pytest.importorskip("numpy")
    Image = pytest.importorskip("PIL.Image")
    kadr = np.zeros((120, 200, 3), np.uint8)
    kadr[...] = (0, 255, 0)
    kadr[30:90, 40:100] = (200, 30, 30)
    zdj = tmp_path / f"postac.{rozszerzenie}"
    Image.fromarray(kadr).save(zdj, quality=90)
    assert malarz.main(["wytnij", str(zdj), "-o", str(tmp_path / "s"), "--pad", "0"]) == 0
    w = json.loads(capsys.readouterr().out)["warstwy"]["postac"]
    assert w["kadr"] == [200, 120]
    assert abs(w["x"] - 40) <= 2 and abs(w["y"] - 30) <= 2 and abs(w["w"] - 60) <= 4 and abs(w["h"] - 60) <= 4
    wyc = np.asarray(Image.open(tmp_path / "s" / "postac.png"))
    assert wyc.shape[2] == 4 and wyc[30, 30, 3] == 255 and wyc[30, 30, 0] > 150
    assert len(malarz.potnij(zdj, tmp_path / "p" / "poza")) == 1


def test_wytnij_zdjecie_z_telefonu_stoi_prosto(tmp_path):
    np = pytest.importorskip("numpy")
    Image = pytest.importorskip("PIL.Image")
    kadr = np.zeros((120, 200, 3), np.uint8)
    kadr[...] = (0, 255, 0)
    kadr[30:60, 40:140] = (200, 30, 30)
    exif = Image.Exif()
    exif[0x0112] = 6                                    # aparat trzymany pionowo: widok obrócony o 90° w prawo
    Image.fromarray(kadr).save(tmp_path / "t.jpg", quality=95, exif=exif)
    w = malarz.wytnij([tmp_path / "t.jpg"], tmp_path / "s", pad=0)["t"]
    assert w["kadr"] == [120, 200] and w["h"] > 2 * w["w"]


def test_wytnij_uszkodzony_plik_nazwany_a_gotowe_warstwy_zostaja(tmp_path):
    np = pytest.importorskip("numpy")
    Image = pytest.importorskip("PIL.Image")
    kadr = np.zeros((60, 60, 3), np.uint8)
    kadr[...] = (0, 255, 0)
    kadr[20:40, 20:40] = (200, 30, 30)
    Image.fromarray(kadr).save(tmp_path / "dobry.jpg")
    (tmp_path / "zly.jpg").write_bytes((tmp_path / "dobry.jpg").read_bytes()[:200])
    with pytest.raises(SystemExit, match="nie czytam obrazu .*zly.jpg"):
        malarz.main(["wytnij", str(tmp_path / "dobry.jpg"), str(tmp_path / "zly.jpg"), "-o", str(tmp_path / "s")])
    assert list(json.loads((tmp_path / "s" / "sprites.json").read_text(encoding="utf-8"))) == ["dobry"]


# ------------------------------------------------------------------ klipy: jedna rolka

@pytest.fixture()
def rolki(tmp_path, monkeypatch):
    src = tmp_path / "nagranie.mp4"
    src.write_bytes(b"\0")
    ed = klipy.ed
    slowa = [[i * 0.5 + 0.1, i * 0.5 + 0.4, f"słowo{i}"] for i in range(80)]
    ed.speech_path(src).write_text(json.dumps(ed.speech_data(slowa, [], 40.0)), encoding="utf-8")
    monkeypatch.setattr(ed, "probe", lambda p: {"ok": True, "duration": 40.0, "w": 1920, "h": 1080, "fps": 30,
                                                 "audio": False, "video": False})
    plan = tmp_path / "plan.json"
    plan.write_text(json.dumps({"zrodlo": str(src), "rolki": [
        {"slug": "pierwsza", "tytul": "Poranna kawa", "opis": "Opis pierwszej", "segmenty": [{"od": 0.0, "do": 9.0}]},
        {"slug": "druga", "tytul": "Wieczorny spacer", "opis": "Opis drugiej", "segmenty": [{"od": 10.0, "do": 19.0}]},
        {"slug": "trzecia", "tytul": "Nocny sen", "opis": "Opis trzeciej", "segmenty": [{"od": 20.0, "do": 29.0}]}]}),
        encoding="utf-8")
    out = tmp_path / "klipy"

    def zbuduj(*opcje: str) -> str:
        assert klipy.main(["zbuduj", str(plan), "-o", str(out), "--bez-renderu", *opcje]) == 0
        return (out / "KLIPY.md").read_text(encoding="utf-8")
    return out, zbuduj


def test_przebudowa_jednej_rolki_zostawia_opisy_pozostalych(rolki):
    out, zbuduj = rolki
    calosc = zbuduj()
    assert all(f"Opis {x}" in calosc for x in ("pierwszej", "drugiej", "trzeciej"))
    assert zbuduj("--tylko", "druga") == calosc                       # ta sama treść i kolejność


def test_literowka_w_nazwie_rolki_podaje_nazwy_i_nic_nie_rusza(rolki):
    out, zbuduj = rolki
    calosc = zbuduj()
    with pytest.raises(SystemExit, match="pierwsza, druga, trzecia"):
        zbuduj("--tylko", "drga")
    assert (out / "KLIPY.md").read_text(encoding="utf-8") == calosc


def test_jedna_rolka_przed_pozostalymi_i_przy_zepsutym_projekcie(rolki, capsys):
    out, zbuduj = rolki
    md = zbuduj("--tylko", "druga")                                   # pozostałych jeszcze nikt nie zbudował
    assert "Opis drugiej" in md and "Opis pierwszej" not in md
    zbuduj()
    (out / "klip-1-pierwsza.edycja.json").write_text('{"clips": [', encoding="utf-8")
    capsys.readouterr()
    md = zbuduj("--tylko", "druga")
    assert "Opis drugiej" in md and "Opis trzeciej" in md
    assert "--tylko pierwsza --nadpisz" in capsys.readouterr().out     # mówi, której brakuje i jak ją odzyskać
    assert "Opis pierwszej" in zbuduj("--tylko", "pierwsza", "--nadpisz")


@pytest.mark.parametrize("wada", [{"clips": ["zły"]}, {"clipmaker": []}, {"clipmaker": {"granice": [[0]]}},
                                   {"clipmaker": {"okladka": {"plik": "obraz"}}}])
def test_usterka_innego_projektu_nie_przerywa_montazu(rolki, capsys, wada):
    out, zbuduj = rolki
    zbuduj()
    plik = out / "klip-1-pierwsza.edycja.json"
    uszkodzony = json.dumps({**json.loads(plik.read_text(encoding="utf-8")), **wada})
    plik.write_text(uszkodzony, encoding="utf-8")
    capsys.readouterr()
    md = zbuduj("--tylko", "druga")
    assert "Opis drugiej" in md and "Opis trzeciej" in md and "Opis pierwszej" not in md
    assert "--tylko pierwsza --nadpisz" in capsys.readouterr().out
    assert plik.read_text(encoding="utf-8") == uszkodzony


# ------------------------------------------------------------------ dźwięk i napisy filmu z lektorem

@needs_ffmpeg
def test_film_z_lektorem_muzyka_do_konca_i_po_podmianie(tmp_path, cache, monkeypatch):
    """Prawdziwy render: muzyka gra po lektorze i cichnie, podmiana pod tą samą nazwą (ten sam rozmiar i data) daje
    nowy dźwięk, a napisy z transkrypcji dzielą się na końcach zdań."""
    monkeypatch.chdir(tmp_path)
    stt = atrapy.program(tmp_path, "stt", (
        "import sys\n"
        "s = [('Tak.', 0.0, 0.2), ('Kawa', 0.22, 0.5), ('stygnie.', 0.5, 0.8), ('Nie.', 0.82, 1.0)]\n"
        "t = ''.join(f'{i}\\n00:00:0{a:.3f} --> 00:00:0{b:.3f}\\n{x}\\n\\n' for i, (x, a, b) in enumerate(s, 1))\n"
        "open(sys.argv[3], 'w', encoding='utf-8').write(t)\n"))
    monkeypatch.setenv("JARVO_STT_BIN", str(stt))
    lavfi(tmp_path / "lektor.wav", "sine=f=300:d=1")
    muzyka = lavfi(tmp_path / "muzyka.wav", "sine=f=600:d=2")
    (tmp_path / "plan.json").write_text(json.dumps({
        "tytul": "Kawa", "formaty": ["9:16"], "lektor": {"plik": "lektor.wav"}, "muzyka": {"plik": "muzyka.wav", "glosnosc": 0.8},
        "sceny": [{"czas": 2, "ujecie": {"kolor": "#1B2A41"}}, {"czas": 2, "ujecie": {"kolor": "#402A41"}}]}), encoding="utf-8")

    def dzwiek() -> array.array:
        assert film.main(["render", "plan.json", "--szkic", "--out", "out"]) == 0
        return pcm(tmp_path / "out/kawa/kawa-9x16-szkic.mp4")
    a = dzwiek()
    assert len(a) / 8000 == pytest.approx(4.6, abs=0.1)
    po_lektorze = szczyt(a, 2.0, 2.8)
    assert po_lektorze > 1000 and ton(a, 2.0, 2.8) == pytest.approx(600, abs=15)
    assert szczyt(a, 4.5, 4.58) * 4 < po_lektorze
    linie = [t.replace("\n", " ") for *_, t in wl.parse_srt((tmp_path / "out/kawa/kawa.srt").read_text(encoding="utf-8"))]
    assert linie == ["Tak.", "Kawa stygnie.", "Nie."]

    stan = muzyka.stat()
    lavfi(muzyka, "sine=f=900:d=2")
    os.utime(muzyka, ns=(stan.st_atime_ns, stan.st_mtime_ns))
    assert muzyka.stat().st_size == stan.st_size
    assert ton(dzwiek(), 2.0, 2.8) == pytest.approx(900, abs=20)


@needs_ffmpeg
def test_podmieniony_lektor_i_ten_sam_plik_zlozony_od_nowa(tmp_path):
    lektor = lavfi(tmp_path / "lektor.wav", "sine=f=300:d=1")
    pierwszy = film.mix_audio(lektor, None, 0.1, 2.0, tmp_path)
    assert len(pcm(pierwszy)) == 16000                                 # bez muzyki: cisza do końca filmu
    lavfi(lektor, "sine=f=300:d=1")
    assert film.mix_audio(lektor, None, 0.1, 2.0, tmp_path) == pierwszy
    lavfi(lektor, "sine=f=500:d=1")
    assert ton(pcm(film.mix_audio(lektor, None, 0.1, 2.0, tmp_path)), 0.2, 0.8) == pytest.approx(500, abs=15)


def _mowa(*teksty: str) -> list[wl.Word]:
    return [wl.Word(i * 0.35, i * 0.35 + 0.3, t) for i, t in enumerate(teksty)]


@pytest.mark.parametrize(("slowa", "tekst", "linie"), [
    (["stop", "jedź", "dalej"], "Stop. Jedź dalej", ["Stop", "Jedź dalej"]),
    (["stop", "go", "now"], "Stop! Go now.", ["Stop!", "Go now"]),
    (["kup", "za", "5 zł", "wróć"], "Kup za 5 zł. Wróć!", ["Kup za 5 zł", "Wróć!"]),            # Edge skleja słowa
    (["przy", "ul", "Długiej"], "Przy ul. Długiej.", ["Przy ul Długiej"]),                       # skrót to nie koniec
    (["ask", "Mr", "Smith"], "Ask Mr. Smith.", ["Ask Mr Smith"]),
    (["ma", "ok", "40", "lat"], "Ma ok. 40 lat.", ["Ma ok 40 lat"]),
    (["jest", "ok", "jedziemy"], "Jest ok. Jedziemy.", ["Jest ok", "Jedziemy"]),
])
def test_napisy_filmu_dziela_sie_na_koncach_zdan(slowa, tekst, linie):
    os_ = film.slowa_sceny(_mowa(*slowa), tekst, 10.0)
    assert os_[1].start == 10.35
    assert [t.replace("\n", " ") for *_, t in wl.parse_srt(wl.build_srt(os_, fps=30))] == linie


# ------------------------------------------------------------------ krytyka nieczytelnego filmu

@needs_ffmpeg
@pytest.mark.parametrize("polecenie", ["martwe", "puls", "tempo", "petla", "telefon", "ciecia"])
def test_krytyka_nie_ocenia_filmu_ktorego_nie_odczytala(tmp_path, capsys, polecenie):
    zly = tmp_path / "film.mp4"
    zly.write_text("to nie film", encoding="utf-8")
    assert krytyka.main([polecenie, str(zly)]) == 2
    out, err = capsys.readouterr()
    assert out == "" and err.startswith("✗") and "film.mp4" in err


@needs_ffmpeg
def test_krytyka_urwany_film_i_film_bez_obrazu(tmp_path, capsys):
    caly = lavfi(tmp_path / "caly.mp4", "testsrc2=s=320x240:r=15:d=6", opcje=("-pix_fmt", "yuv420p", "-movflags", "+faststart"))
    urwany = tmp_path / "urwany.mp4"
    urwany.write_bytes(caly.read_bytes()[:caly.stat().st_size // 2])
    assert krytyka.main(["martwe", str(caly)]) == 0
    capsys.readouterr()
    assert krytyka.main(["martwe", str(urwany)]) == 2                  # nagłówek mówi 6 s, obrazu jest połowa
    out, err = capsys.readouterr()
    assert out == "" and "z 6.0 s" in err
    glos = lavfi(tmp_path / "glos.m4a", "sine=d=2")
    assert krytyka.main(["puls", str(glos)]) == 2


@needs_ffmpeg
def test_ciecia_bez_obrazu_i_urwane_nie_daja_oceny(tmp_path, capsys):
    pytest.importorskip("PIL")
    caly = lavfi(tmp_path / "caly.mp4", "testsrc2=s=160x120:r=15:d=6", opcje=("-movflags", "+faststart"))
    urwany = tmp_path / "urwany.mp4"
    urwany.write_bytes(caly.read_bytes()[:caly.stat().st_size // 2])
    glos = lavfi(tmp_path / "glos.m4a", "sine=d=6")
    for plik in (glos, urwany):
        assert krytyka.main(["ciecia", str(plik), "--czasy", "5"]) == 2
        out, err = capsys.readouterr()
        assert not out and plik.name in err and not list(tmp_path.glob("*-ciecia/*.jpg"))
    # Brak dźwięku w poprawnym filmie to inny przypadek niż uszkodzenie obrazu.
    assert krytyka.main(["ciecia", str(caly), "--czasy", "2"]) in (0, 1)
    assert json.loads(capsys.readouterr().out)["ciecia"][0]["t"] == 2


@needs_ffmpeg
def test_nowy_pasek_z_tym_samym_czasem_zapisu(tmp_path, monkeypatch):
    f = lavfi(tmp_path / "film.mp4", "testsrc2=s=160x120:r=15:d=4")
    pasek = tmp_path / "p.jpg"
    krytyka.pasek(f, 1, 4, pasek)
    przed, t = pasek.read_bytes(), pasek.stat().st_mtime_ns
    wykonaj = subprocess.run

    def gruby_zegar(cmd, *a, **kw):
        r = wykonaj(cmd, *a, **kw)
        if str(cmd[-1]).endswith(".jpg"):
            os.utime(cmd[-1], ns=(t, t))
        return r

    monkeypatch.setattr(subprocess, "run", gruby_zegar)
    krytyka.pasek(f, 2, 4, pasek)
    assert pasek.read_bytes() != przed and pasek.stat().st_mtime_ns == t


@needs_ffmpeg
def test_krytyka_dluzszy_dzwiek_to_nie_urwany_film(tmp_path):
    f = lavfi(tmp_path / "f.mp4", "testsrc2=s=160x120:r=15:d=2", "sine=d=5", opcje=("-pix_fmt", "yuv420p"))
    assert len(krytyka.roznice(f)) == 9


@needs_ffmpeg
def test_krytyka_pasek_za_koncem_nie_oddaje_starego_obrazu(tmp_path, capsys):
    f = lavfi(tmp_path / "f.mp4", "testsrc2=s=160x120:r=15:d=2", opcje=("-pix_fmt", "yuv420p"))
    pasek = tmp_path / "p.jpg"
    assert krytyka.main(["pasek", str(f), "--t", "1", "-o", str(pasek)]) == 0
    stary = pasek.read_bytes()
    assert krytyka.main(["pasek", str(f), "--t", "30", "-o", str(pasek)]) == 2
    assert pasek.read_bytes() == stary


# ------------------------------------------------------------------ wypalanie napisów: wybór karty

def _film_z_napisem(tmp_path: Path) -> tuple[Path, list[str]]:
    f = lavfi(tmp_path / "film.mp4", "color=c=0x202020:s=360x640:r=10:d=2", opcje=("-pix_fmt", "yuv420p"))
    srt = tmp_path / "tekst.srt"
    srt.write_text("1\n00:00:00,200 --> 00:00:01,800\nDzień dobry\n", encoding="utf-8")
    return f, [str(f), "--srt", str(srt), "--wypal"]


@pytest.fixture()
def karty(monkeypatch):
    monkeypatch.setenv("JARVO_WIDEO_KODER", "auto")
    monkeypatch.setattr(wl.ed, "karty_vaapi", lambda: ["/dev/dri/renderD901", "/dev/dri/renderD902"])
    wl.ed.karta_vaapi.cache_clear()
    yield
    wl.ed.karta_vaapi.cache_clear()


@needs_ffmpeg
def test_napisy_wypalone_choc_zadna_karta_nie_koduje(tmp_path, karty):
    f, argv = _film_z_napisem(tmp_path)
    assert napisy.main(argv) == 0
    out = tmp_path / "film.napisy.mp4"
    assert max(klatka(f, 1, 360, 640)) < 60 and max(klatka(out, 1, 360, 640)) > 200      # napis naprawdę na obrazie
    assert max(klatka(out, 0, 360, 640)) < 60


@needs_ffmpeg
def test_napisy_ida_na_karte_ktora_przeszla_probe(tmp_path, karty, monkeypatch):
    """Pierwsza karta nie koduje, druga tak: render dostaje drugą (sam zapis polecenia, bo karty tu nie ma)."""
    _, argv = _film_z_napisem(tmp_path)
    prawdziwe = subprocess.run

    def proba(cmd, *a, **kw):
        if "-vaapi_device" in cmd:
            return subprocess.CompletedProcess(cmd, 0 if "/dev/dri/renderD902" in cmd else 1, b"", b"")
        return prawdziwe(cmd, *a, **kw)
    monkeypatch.setattr(wl.ed.subprocess, "run", proba)
    polecenia = []
    zwykle = wl.run
    monkeypatch.setattr(wl, "run", lambda cmd, **kw: polecenia.append(cmd) if cmd[0] == "ffmpeg" else zwykle(cmd, **kw))
    assert napisy.main(argv) == 0
    [cmd] = polecenia
    assert cmd[cmd.index("-vaapi_device") + 1] == "/dev/dri/renderD902" and "h264_vaapi" in cmd
    filtry = cmd[cmd.index("-vf") + 1].split(",")
    assert next(i for i, f in enumerate(filtry) if f.startswith("ass=")) < filtry.index("hwupload")


# ------------------------------------------------------------------ --ciecia

@pytest.mark.parametrize("zle", ["1,x,3", "1;2", "nan", "1.5s"])
def test_literowka_w_cieciach_to_blad(tmp_path, zle):
    srt = tmp_path / "t.srt"
    srt.write_text("1\n00:00:00,000 --> 00:00:02,000\nDzień dobry\n", encoding="utf-8")
    with pytest.raises(SystemExit, match="--ciecia: .* to nie liczba"):
        napisy.main(["sprawdz", str(srt), "--ciecia", zle])


def test_dobre_ciecia_lapia_napis_przez_ciecie(tmp_path, capsys):
    srt = tmp_path / "t.srt"
    srt.write_text("1\n00:00:00,000 --> 00:00:02,000\nDzień dobry\n", encoding="utf-8")
    assert napisy.main(["sprawdz", str(srt), "--ciecia", " 1, 5.5,"]) == 1
    assert json.loads(capsys.readouterr().out)["powody"] == {"ciecie": 1}


# ------------------------------------------------------------------ raport palety

@needs_ffmpeg
def test_raport_palety_liczy_slowa_na_plytkach(tmp_path, capsys):
    f = lavfi(tmp_path / "film.mp4", "color=gray:s=320x180:r=10:d=2", opcje=("-pix_fmt", "yuv420p"))
    slowa = [{"t": 0, "k": 0.3, "tekst": "Mocne", "waga": 3, "kolor": "#FFFFFF", "plyta": True},
             {"t": 0.3, "k": 0.6, "tekst": "jasne", "waga": 2, "kolor": "#FFFFFF", "styl": "tlo"},
             {"t": 0.6, "k": 0.9, "tekst": "oba", "waga": 2, "kolor": "#FFFFFF", "styl": "tlo", "plyta": True},
             {"t": 0.9, "k": 1.2, "tekst": "zwykłe", "waga": 1}]
    typografia.ed.project_path(f).write_text(json.dumps({
        "canvas": {"w": 320, "h": 180, "fps": 10},
        "clips": [{"id": "c1", "src": str(f), "kind": "video", "in": 0, "out": 2, "speed": 1}], "texts": [], "audio": [],
        "typo": {"bloki": [{"id": "b1", "start": 0, "end": 2, "slowa": slowa}]}}), encoding="utf-8")
    assert typografia.main(["paleta", str(f), "--paleta", "#FFFFFF,#101010"]) == 0
    assert "· płytki: 3\n" in capsys.readouterr().out


# ------------------------------------------------------------------ cisza od początku

@needs_ffmpeg
def test_kontrola_filmu_z_cisza_od_poczatku(tmp_path):
    """AAC w MKV: ffmpeg podaje początek pierwszej ciszy tuż przed zerem (−0,000167)."""
    f = lavfi(tmp_path / "f.mkv", "aevalsrc='if(between(t,0,2.5)+between(t,4,6.5),0,0.3*sin(2*PI*440*t))':s=48000:d=8",
              "testsrc2=s=320x240:r=15:d=8", opcje=("-c:a", "aac", "-pix_fmt", "yuv420p", "-shortest"))
    cisze = [(round(a, 1), round(b, 1)) for a, b in qa_wideo.analyze(f, True)["cisze"]]
    assert cisze == [(0.0, 2.5), (4.0, 6.5)]
    assert [(round(a, 1), round(b, 1)) for a, b in montaz.silences(f, -45, 1.5)] == cisze
    ostrz = [x for x in qa_wideo.check(f, None, None, True, None)["ostrzezenia"] if x.startswith("cisza")]
    assert ostrz == ["cisza 0.0–2.5 s w filmie z lektorem", "cisza 4.0–6.5 s w filmie z lektorem"]


def test_cisza_ujemna_naukowa_i_do_konca():
    log = ("[silencedetect @ 0x1] silence_start: -0.0113\n[silencedetect @ 0x1] silence_end: 2.5 | silence_duration: 2.5113\n"
           "[silencedetect @ 0x1] silence_start: 10.2\n[silencedetect @ 0x1] silence_end: 12.4 | silence_duration: 2.2\n"
           "[silencedetect @ 0x1] silence_start: 20\n")
    assert wl.cisze_z_logu(log) == [(0.0, 2.5), (10.2, 12.4), (20.0, None)]
    assert wl.cisze_z_logu("silence_start: 2.08333e-05\nsilence_end: 3\n")[0] == (pytest.approx(0, abs=1e-4), 3.0)


def test_narracja_przycina_cisze_w_notacji_naukowej():
    log = "silence_start: 2.08333e-05\nsilence_end: 0.35\nsilence_start: 1.94e+00\n"
    assert film.cisza_z_logu(log, 2.3) == (0.35, 1.94)


def test_pomiar_cache_nie_sprzata_a_sprzatanie_zostawia_nowy_render(cache, monkeypatch, capsys):
    pusty = wl.cache_dir("render")
    dawniej = time.time() - 86400 * 21
    os.utime(pusty, (dawniej, dawniej))
    assert film.main(["cache"]) == 0
    assert pusty.is_dir()
    capsys.readouterr()
    stary = wl.cache_dir() / "stary.wav"
    stary.write_bytes(b"dawny")
    os.utime(stary, (dawniej, dawniej))
    usun = Path.rmdir

    def z_rownoleglym_zapisem(d):
        if d == pusty:
            (d / "nowy.wav").write_bytes(b"nowy render")
        usun(d)

    monkeypatch.setattr(Path, "rmdir", z_rownoleglym_zapisem)
    assert film.main(["cache", "--starsze-niz", "14"]) == 0
    assert (pusty / "nowy.wav").read_bytes() == b"nowy render" and not stary.exists()
    assert json.loads(capsys.readouterr().out)["cache"] == cache.as_posix()


# ------------------------------------------------------------------ stock: urwane pobieranie

@pytest.fixture()
def serwer():
    """Serwer, który oddaje `tresc`, a przy `urwij` tylko jej początek (Content-Length mówi o całości)."""
    stan = {"tresc": b"", "urwij": 0, "zapytania": 0}

    class Obsluga(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            stan["zapytania"] += 1
            self.send_response(200)
            self.send_header("Content-Length", str(len(stan["tresc"])))
            self.end_headers()
            self.wfile.write(stan["tresc"][:stan["urwij"] or None])

        do_POST = do_GET

        def log_message(self, *_):
            pass
    s = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Obsluga)
    threading.Thread(target=s.serve_forever, daemon=True).start()
    stan["url"] = f"http://127.0.0.1:{s.server_port}"
    yield stan
    s.shutdown()
    s.server_close()


def test_openverse_urwana_odpowiedz_przechodzi_na_tryb_bez_klucza(cache, serwer, monkeypatch, capsys):
    serwer.update(tresc=b'{"access_token":"przyklad"}', urwij=6)
    monkeypatch.setattr(stock, "OPENVERSE", serwer["url"])
    monkeypatch.setenv("OPENVERSE_CLIENT_ID", "test-lokalny")
    monkeypatch.setenv("OPENVERSE_CLIENT_SECRET", "test-lokalny")
    assert stock._ov_naglowki() == {} and serwer["zapytania"] == 1
    err = capsys.readouterr().err
    assert "szukam bez klucza" in err and "test-lokalny" not in err


def _bez_kluczy(monkeypatch):
    for k in ("PEXELS_API_KEY", "PIXABAY_API_KEY"):
        monkeypatch.delenv(k, raising=False)


def _ujecie(serwer) -> dict:
    return {"id": "pexels:7", "zrodlo": "pexels", "typ": "wideo", "autor": "Ala",
            "pliki": [{"url": f"{serwer['url']}/ujecie.mp4", "szer": 1080, "wys": 1920}]}


def test_stock_urwane_pobieranie_nie_udaje_gotowego_pliku(tmp_path, cache, monkeypatch, serwer):
    _bez_kluczy(monkeypatch)
    serwer.update(tresc=bytes(range(256)) * 1000, urwij=90_000)
    with pytest.raises(stock.StockError, match="urwane w połowie"):
        stock.download(_ujecie(serwer), "9:16")
    assert not [p for p in (cache / "stock" / "pliki").iterdir() if p.suffix != ".json"]
    with pytest.raises(stock.StockError, match="brak klucza"):         # nie bierze ułomka z cache, tylko pyta serwis
        stock.download("pexels:7", "9:16")
    serwer["urwij"] = 0
    plik, _ = stock.download(_ujecie(serwer), "9:16")
    assert plik.read_bytes() == serwer["tresc"]
    z_cache, meta = stock.download("pexels:7", "9:16")
    assert z_cache == plik and "Pexels" in meta["licencja"] and meta["autor"] == "Ala"


@pytest.mark.skipif(os.name == "nt", reason="limit rozmiaru pliku tylko na POSIX")
def test_stock_pelny_dysk_nie_zostawia_ulomka(tmp_path, cache, monkeypatch, serwer):
    import resource
    _bez_kluczy(monkeypatch)
    serwer["tresc"] = b"x" * 300_000
    miekki, twardy = resource.getrlimit(resource.RLIMIT_FSIZE)
    resource.setrlimit(resource.RLIMIT_FSIZE, (100_000, twardy))       # zapis pada w połowie, jak na pełnym dysku
    try:
        with pytest.raises(OSError):
            stock.download(_ujecie(serwer), "9:16")
    finally:
        resource.setrlimit(resource.RLIMIT_FSIZE, (miekki, twardy))
    assert [p.suffix for p in (cache / "stock" / "pliki").iterdir()] == [".json"]
    assert stock.download(_ujecie(serwer), "9:16")[0].stat().st_size == 300_000


def test_stock_kopia_na_innym_dysku_urwana_i_ponowiona(tmp_path, cache, monkeypatch, serwer):
    serwer["tresc"] = b"y" * 5000
    monkeypatch.setattr(stock.os, "link", lambda *a: (_ for _ in ()).throw(OSError("inny dysk")))
    zamien = Path.replace

    def pada(self, cel):
        if Path(cel).parent == tmp_path / "src" and Path(cel).suffix == ".mp4":
            raise OSError("przerwane")
        return zamien(self, cel)
    monkeypatch.setattr(Path, "replace", pada)
    with pytest.raises(OSError, match="przerwane"):
        stock.download(_ujecie(serwer), "9:16", dest=tmp_path / "src")
    assert list((tmp_path / "src").iterdir()) == []
    monkeypatch.setattr(Path, "replace", zamien)
    assert stock.download(_ujecie(serwer), "9:16", dest=tmp_path / "src")[0].read_bytes() == serwer["tresc"]


def test_film_przy_urwanym_stocku_bierze_tlo_i_mowi_o_tym(tmp_path, cache, monkeypatch, serwer):
    serwer.update(tresc=b"z" * 50_000, urwij=1000)
    monkeypatch.setattr(stock, "search", lambda *a, **k: [_ujecie(serwer)])
    uwagi: list[str] = []
    src = film.source_for({"ujecie": {"stock": "kawa"}}, "9:16", 2.0, tmp_path, set(), uwagi)
    assert src["typ"] == "kolor" and "urwane w połowie" in uwagi[0]


def test_stock_uciety_zapis_zapytania_pyta_jeszcze_raz(cache, serwer):
    serwer["tresc"] = json.dumps({"wyniki": ["ujęcie"]}).encode()
    assert stock._json(serwer["url"]) == stock._json(serwer["url"]) and serwer["zapytania"] == 1
    [plik] = (cache / "stock" / "zapytania").iterdir()
    plik.write_text('{"wyniki": ["uj', encoding="utf-8")
    assert stock._json(serwer["url"]) == {"wyniki": ["ujęcie"]} and serwer["zapytania"] == 2


@pytest.mark.skipif(os.name == "nt", reason="prawa POSIX")
def test_zapis_tylko_dla_wlasciciela_nie_siega_starego_pliku(tmp_path):
    plik = tmp_path / "t.json"
    plik.write_text("stary", encoding="utf-8")
    plik.chmod(0o644)
    with plik.open(encoding="utf-8") as obcy:
        wl.zapisz_calosc(plik, b"nowy", prawa=0o600)
        assert obcy.read() == "stary"
    assert plik.read_bytes() == b"nowy" and plik.stat().st_mode & 0o777 == 0o600


# ------------------------------------------------------------------ inspiracje i sprzątanie cache

def test_nieudane_odswiezenie_inspiracji_mowi_o_starszej_kopii(cache, monkeypatch, capsys, serwer):
    monkeypatch.setattr(inspiracje, "URL", f"{serwer['url']}/lista")
    monkeypatch.setattr(inspiracje, "AIM_URL", "http://127.0.0.1:1/brak")
    wpis = [{"slug": "exp", "category": "explainer", "prompt": "Explain how photons travel." * 20, "author": "a"}]
    serwer["tresc"] = json.dumps(wpis).encode()
    assert inspiracje.main(["explainer"]) == 0
    assert "starszą kopię" not in capsys.readouterr().err             # świeże pobranie: bez uwagi
    [kopia] = (cache / "inspiracje").iterdir()
    dawno = time.mktime((2026, 11, 20, 12, 0, 0, 0, 0, -1))
    for psuj in ({"urwij": 10}, {"tresc": b"<html>blad</html>", "urwij": 0}):          # urwana i zła odpowiedź
        serwer.update(psuj)
        os.utime(kopia, (dawno, dawno))
        assert inspiracje.main(["explainer", "--odswiez"]) == 0
        out, err = capsys.readouterr()
        assert "@a" in out and "biorę starszą kopię z dysku, z 2026-11-20" in err and kopia.name in err
        assert json.loads(kopia.read_text(encoding="utf-8")) == wpis


def test_sprzatanie_cache_zostawia_katalog_innego_renderu(cache):
    stare = time.time() - 3 * 86400
    for d in ("swiezy", "pusty", "po-starym"):
        (cache / d).mkdir(parents=True)
    (cache / "po-starym" / "film.mp4").write_bytes(b"x")
    os.utime(cache / "po-starym" / "film.mp4", (stare, stare))
    for d in ("pusty", "po-starym"):
        os.utime(cache / d, (stare, stare))
    assert film.main(["cache", "--starsze-niz", "2"]) == 0
    assert [p.name for p in cache.iterdir()] == ["swiezy"]
