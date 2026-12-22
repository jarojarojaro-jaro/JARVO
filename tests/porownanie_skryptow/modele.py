"""Przypadki porównania skryptów modeli: ocr.py i transkrybuj.py.

Każdy przypadek to `(nazwa, argv bez nazwy skryptu, pliki w bieżącym katalogu, stdin)`.
Bez zewnętrznych usług i bez sieci: atrapy `tesseract`, `gs`, `qpdf`, `ffmpeg`, `yt-dlp`
i `jarvo-stt` leżą w `bin/` jako lokalne skrypty Pythona, a pliki wejściowe w bieżącym
katalogu. Przypadki pochodzą z tests/test_ocr.py i tests/test_transkrypcja.py.
"""

from __future__ import annotations

import sys


def _py(kod: str) -> bytes:
    return f"#!{sys.executable}\n".encode("utf-8") + kod.encode("utf-8")


FAKE_TESSERACT = _py(
    r'''
import sys
args = sys.argv[1:]
if "--list-langs" in args:
    sys.stdout.write("List of available languages (3):\neng\nosd\npol\n")
    sys.exit(0)
if "--psm" not in args or args[args.index("--psm") + 1] != "3":
    sys.stderr.write("brak --psm 3\n")
    sys.exit(2)
if "-c" not in args or args[args.index("-c") + 1] != "tessedit_create_tsv=1":
    sys.stderr.write("brak -c tsv\n")
    sys.exit(2)
lang = args[args.index("-l") + 1] if "-l" in args else ""
dpi = args[args.index("--dpi") + 1] if "--dpi" in args else ""
dane = sys.stdin.buffer.read()
naglowek = "level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext"
def wiersz(block, par, line, word, left, top, width, height, conf, text):
    return f"5\t1\t{block}\t{par}\t{line}\t{word}\t{left}\t{top}\t{width}\t{height}\t{conf}\t{text}"
if b"TSV:POLSKI" in dane:
    linie = [
        naglowek,
        wiersz(1, 1, 1, 1, 100, 10, 100, 30, 95, "Źródło:"),
        wiersz(1, 1, 1, 2, 210, 10, 100, 30, 90, "Łódź,"),
        wiersz(1, 1, 2, 1, 0, 50, 250, 30, 80, "Żółta 5"),
        wiersz(1, 1, 3, 1, 0, 100, 80, 10, 85, "OK ok OK"),
    ]
elif b"TSV:JEZYK" in dane:
    linie = [naglowek, wiersz(1, 1, 1, 1, 0, 0, 100, 20, 90, f"lang={lang}")]
elif b"TSV:DPI" in dane:
    linie = [naglowek, wiersz(1, 1, 1, 1, 0, 0, 100, 20, 90, f"dpi={dpi}")]
elif b"TSV:KLATKA:" in dane:
    ss = dane.split(b"TSV:KLATKA:", 1)[1].split()[0].decode()
    linie = [naglowek, wiersz(1, 1, 1, 1, 0, 0, 100, 20, 90, f"klatka ss={ss}")]
elif b"STRONA:" in dane:
    nr = dane.split(b"STRONA:", 1)[1].split()[0].decode()
    linie = [naglowek, wiersz(1, 1, 1, 1, 0, 0, 100, 20, 90, f"Strona{nr} lang={lang} dpi={dpi}")]
else:
    linie = [
        naglowek,
        wiersz(1, 1, 1, 1, 10, 20, 50, 15, 96, "Faktura"),
        wiersz(1, 1, 1, 2, 70, 18, 40, 17, 90, "nr"),
        wiersz(1, 1, 2, 1, 10, 40, 60, 15, 80, "1234"),
    ]
sys.stdout.write("\n".join(linie) + "\n")
'''
)

FAKE_GS = _py(
    r'''
import sys
from pathlib import Path
args = sys.argv[1:]
def wartosc(prefix):
    for a in args:
        if a.startswith(prefix):
            return a[len(prefix):]
    return ""
if "-sDEVICE=pnggray" not in args or "-dSAFER" not in args or "-dBATCH" not in args or "-dNOPAUSE" not in args:
    sys.stderr.write("zle argumenty gs\n")
    sys.exit(2)
if not any(a.startswith("-r") and a[2:].isdigit() for a in args):
    sys.stderr.write("brak -r\n")
    sys.exit(2)
nr = wartosc("-dFirstPage=")
if not nr or wartosc("-dLastPage=") != nr:
    sys.stderr.write("brak stron\n")
    sys.exit(2)
cel = wartosc("-sOutputFile=")
if not cel:
    sys.stderr.write("brak wyjscia\n")
    sys.exit(2)
Path(cel).write_bytes(b"P5\nSTRONA:" + nr.encode())
'''
)

FAKE_QPDF = _py(
    r'''
import sys
from pathlib import Path
if len(sys.argv) < 3 or sys.argv[1] != "--show-npages":
    sys.exit(2)
dane = Path(sys.argv[2]).read_bytes()
print(2 if b"STRON:2" in dane else 1)
'''
)

FAKE_FFMPEG = _py(
    r'''
import sys
from pathlib import Path
args = sys.argv[1:]
if "-nostdin" not in args or "-y" not in args or "-frames:v" not in args or "-ss" not in args or "-i" not in args:
    sys.stderr.write("zle argumenty ffmpeg\n")
    sys.exit(2)
ss = args[args.index("-ss") + 1]
film = args[args.index("-i") + 1]
if "zly" in Path(film).name:
    sys.stderr.write("blad ffmpeg\n")
    sys.exit(1)
Path(args[-1]).write_bytes(b"\x89PNG\r\n\x1a\nTSV:KLATKA:" + ss.encode())
'''
)

FAKE_JARVO_STT = _py(
    r'''
import sys
from pathlib import Path
args = sys.argv[1:]
if len(args) < 5 or args[1] != "--srt" or "--max-chars" not in args or args[args.index("--max-chars") + 1] != "80":
    sys.stderr.write("zle argumenty stt\n")
    sys.exit(2)
if "brak" in Path(args[0]).name:
    sys.exit(0)
Path(args[2]).write_text("1\n00:00:00,000 --> 00:00:02,500\nMake no mistakes.\n", encoding="utf-8")
'''
)

FAKE_YTDLP = _py(
    r'''
import json
import sys
from pathlib import Path
args = sys.argv[1:]
url = args[-1]
if "--dump-single-json" in args:
    if "bot" in url:
        sys.stderr.write("ERROR: [youtube] x: Sign in to confirm you’re not a bot. Use --cookies-from-browser\n")
        sys.exit(1)
    if "blad" in url:
        sys.stderr.write("ERROR: " + "x" * 500 + "\n")
        sys.exit(1)
    d = {"title": "Film", "uploader": "a", "duration": 30,
         "webpage_url": url, "extractor_key": "Youtube"}
    if "dlugi" in url:
        d["duration"] = 3 * 3600
    if "krotki" in url:
        d["duration"] = 120
    if "kanal" in url:
        del d["uploader"]
        d["channel"] = "Kanał"
    if "bezt" in url:
        del d["title"]
        del d["webpage_url"]
    if "bezautora" in url:
        del d["uploader"]
        d["channel"] = ""
    print(json.dumps(d, ensure_ascii=False))
    sys.exit(0)
if "--write-subs" in args or "--write-auto-subs" in args:
    prefiks = args[args.index("-o") + 1]
    if "beznapisow" in url:
        sys.exit(0)
    if "angielski" in url:
        Path(prefiks + ".en.vtt").write_text(
            "WEBVTT\n\n00:00:01.000 --> 00:00:02.000\nEnglish line\n", encoding="utf-8")
    elif "unicode" in url:
        Path(prefiks + ".pl.vtt").write_text(
            "WEBVTT\n\n00:00:00.000\u001c-->\u001c00:00:01.000\n⚠️ m² 3½ e\u0301\u00a0\n\n"
            "00:00:01.000 --> 00:00:02.000\nkoniec\n",
            encoding="utf-8",
        )
        Path(prefiks + ".en.vtt").write_text(
            "WEBVTT\n\n00:00:01.000 --> 00:00:02.000\nEnglish\n", encoding="utf-8")
    else:
        vtt = (
            "WEBVTT\nKind: captions\nLanguage: en\n\n"
            "00:00:00.000 --> 00:00:02.000 align:start position:0%\n"
            "Hey<00:00:00.500><c> Claude,</c><00:00:01.000><c> my</c>\n\n"
            "00:00:02.000 --> 00:00:02.010 align:start position:0%\n"
            "Hey Claude, my\n\n"
            "00:00:02.010 --> 00:00:04.000 align:start position:0%\n"
            "Hey Claude, my\n"
            "website<00:00:03.000><c> looks</c><00:00:03.500><c> like</c><00:00:03.600><c> trash</c>\n\n"
            "01:02:03.000 --> 01:02:04.000\nkoniec\n"
        )
        Path(prefiks + ".pl.vtt").write_text(vtt, encoding="utf-8")
        Path(prefiks + ".en.vtt").write_text(
            "WEBVTT\n\n00:00:09.000 --> 00:00:10.000\nEnglish\n", encoding="utf-8")
    sys.exit(0)
if "-f" in args:
    if "audiofail" in url:
        sys.stderr.write("ERROR: audio failed\n")
        sys.exit(1)
    szablon = args[args.index("-o") + 1]
    Path(szablon.replace("%(ext)s", "webm")).write_bytes(b"audio")
    sys.exit(0)
sys.exit(2)
'''
)

PNG = b"\x89PNG\r\n\x1a\n"
POLSKI_PNG = PNG + b"TSV:POLSKI"
JEZYK_PNG = PNG + b"TSV:JEZYK"
DPI_PNG = PNG + b"TSV:DPI"
PDF2 = b"%PDF-1.4\nSTRON:2\n"
PDF2_NAGLOWEK = b"\r\n\r\n%PDF-1.7\nSTRON:2\n"
PNG_Z_PDF = PNG + b"%PDF-1.4 w metadanych"


def _ocr(extra: dict[str, bytes] | None = None) -> dict[str, bytes]:
    pliki = {
        "z.png": PNG,
        "polski.png": POLSKI_PNG,
        "jezyk.png": JEZYK_PNG,
        "dpi.png": DPI_PNG,
        "film.mp4": b"\0",
        "zly.mp4": b"\0",
        "skan.pdf": PDF2,
        "skan2.pdf": PDF2_NAGLOWEK,
        "pngzpdf.png": PNG_Z_PDF,
        "bin/tesseract": FAKE_TESSERACT,
    }
    if extra:
        pliki.update(extra)
    return pliki


def _pdf_pliki() -> dict[str, bytes]:
    return _ocr({"bin/gs": FAKE_GS, "bin/qpdf": FAKE_QPDF})


def _trans(extra: dict[str, bytes] | None = None) -> dict[str, bytes]:
    pliki = {
        "film.mp4": b"\0",
        "brak.mp4": b"\0",
        "bin/jarvo-stt": FAKE_JARVO_STT,
    }
    if extra:
        pliki.update(extra)
    return pliki


def _ytdlp_pliki(extra: dict[str, bytes] | None = None) -> dict[str, bytes]:
    pliki = {
        "bin/yt-dlp": FAKE_YTDLP,
        "bin/jarvo-stt": FAKE_JARVO_STT,
    }
    if extra:
        pliki.update(extra)
    return pliki


def przypadki():
    # ------------------------------------------------------------ ocr.py: pomoc i błędy
    yield ("ocr: help", ["--help"], {}, b"")
    yield ("ocr: krotka_pomoc", ["-h"], {}, b"")
    yield ("ocr: no_args", [], {}, b"")
    yield ("ocr: brak_pliku", ["nie-ma.png"], {}, b"")
    yield ("ocr: pusty_argument", [""], {}, b"")
    yield ("ocr: zly_format", ["z.png", "--format", "xml"], {}, b"")
    yield ("ocr: zly_czas", ["z.png", "--czas", "x"], {}, b"")
    yield ("ocr: zle_watki", ["z.png", "--watki", "x"], {}, b"")
    yield ("ocr: brak_wartosci", ["--szukaj"], {}, b"")
    yield ("ocr: podwojna_kreska", ["--", "-plik.png"], {}, b"")

    # ------------------------------------------------------------ ocr.py: silniki i błędy
    yield ("ocr: brak_indry", ["z.png", "--silnik", "indra"], _ocr(), b"")
    yield ("ocr: auto_brak_tesseracta", ["z.png"], {"z.png": PNG}, b"")
    yield ("ocr: auto_tesseract", ["z.png"], _ocr(), b"")
    yield ("ocr: tesseract_jawny", ["z.png", "--silnik", "tesseract"], _ocr(), b"")
    yield ("ocr: tesseract_md", ["z.png", "--format", "md", "--silnik", "tesseract"], _ocr(), b"")
    yield ("ocr: tesseract_wiele_plikow", ["z.png", "polski.png", "--silnik", "tesseract"], _ocr(), b"")
    yield ("ocr: jezyk_filtrowanie", ["jezyk.png", "--silnik", "tesseract", "--jezyk", "pol+eng+deu"], _ocr(), b"")
    yield ("ocr: dpi_opcja", ["dpi.png", "--silnik", "tesseract", "--dpi", "150"], _ocr(), b"")

    # ------------------------------------------------------------ ocr.py: szukanie napisu
    yield ("ocr: szukaj_polski", ["polski.png", "--szukaj", "zrodlo", "--silnik", "tesseract"], _ocr(), b"")
    yield ("ocr: szukaj_lodz", ["polski.png", "--szukaj", "LODZ", "--silnik", "tesseract"], _ocr(), b"")
    yield ("ocr: szukaj_zolta", ["polski.png", "--szukaj", "zolta  5", "--silnik", "tesseract"], _ocr(), b"")
    yield ("ocr: szukaj_wiele", ["polski.png", "--szukaj", "ok", "--silnik", "tesseract"], _ocr(), b"")
    yield ("ocr: szukaj_pusty", ["polski.png", "--szukaj", "   ", "--silnik", "tesseract"], _ocr(), b"")
    yield ("ocr: szukaj_brak", ["z.png", "--szukaj", "Zapisz", "--silnik", "tesseract"], _ocr(), b"")
    yield ("ocr: szukaj_auto_uwagi", ["polski.png", "--szukaj", "zrodlo"], _ocr(), b"")
    yield ("ocr: szukaj_przed_json", ["z.png", "--format", "json", "--szukaj", "Faktura", "--silnik", "tesseract"], _ocr(), b"")

    # ------------------------------------------------------------ ocr.py: PDF i gs
    yield ("ocr: pdf_strony", ["skan.pdf", "--silnik", "tesseract", "--strony", "1-2"], _pdf_pliki(), b"")
    yield ("ocr: pdf_strony_dpi_jezyk", ["skan.pdf", "--silnik", "tesseract", "--strony", "2", "--dpi", "150", "--jezyk", "pol"], _pdf_pliki(), b"")
    yield ("ocr: pdf_bajty_przed_naglowkiem", ["skan2.pdf", "--silnik", "tesseract", "--strony", "1"], _pdf_pliki(), b"")
    yield ("ocr: png_z_pdf_w_metadanych", ["pngzpdf.png", "--silnik", "tesseract"], _ocr(), b"")
    yield ("ocr: pdf_brak_gs", ["skan.pdf", "--silnik", "tesseract"], _ocr(), b"")
    yield ("ocr: pdf_zle_strony", ["skan.pdf", "--silnik", "tesseract", "--strony", "pierwsza"], _pdf_pliki(), b"")
    yield ("ocr: pdf_strony_poza_zakresem", ["skan.pdf", "--silnik", "tesseract", "--strony", "2,2,9"], _pdf_pliki(), b"")

    # ------------------------------------------------------------ ocr.py: film i ffmpeg
    yield ("ocr: klatka", ["film.mp4", "--czas", "12.5", "--silnik", "tesseract"], _ocr({"bin/ffmpeg": FAKE_FFMPEG}), b"")
    yield ("ocr: klatka_brak_ffmpeg", ["film.mp4", "--czas", "12.5"], _ocr(), b"")
    yield ("ocr: klatka_blad_ffmpeg", ["zly.mp4", "--czas", "12.5", "--silnik", "tesseract"], _ocr({"bin/ffmpeg": FAKE_FFMPEG}), b"")

    # ------------------------------------------------------------ transkrybuj.py: pomoc i błędy
    yield ("transkrybuj: help", ["--help"], {}, b"")
    yield ("transkrybuj: krotka_pomoc", ["-h"], {}, b"")
    yield ("transkrybuj: no_args", [], {}, b"")
    yield ("transkrybuj: zly_input", ["nie-ma-takiego-pliku.mp4", "-o", "out"], {}, b"")
    yield ("transkrybuj: puste_zrodlo", [""], {}, b"")
    yield ("transkrybuj: zly_max_min", ["film.mp4", "--max-min", "x"], {"film.mp4": b"\0"}, b"")
    yield ("transkrybuj: brak_wartosci_out", ["film.mp4", "-o"], {"film.mp4": b"\0"}, b"")
    yield ("transkrybuj: nieznana_opcja", ["film.mp4", "--zle"], {"film.mp4": b"\0"}, b"")

    # ------------------------------------------------------------ transkrybuj.py: plik lokalny
    yield ("transkrybuj: lokalny_plik", ["film.mp4", "-o", "out"], _trans(), b"")
    yield ("transkrybuj: lokalny_domyslny_out", ["film.mp4"], _trans(), b"")
    yield ("transkrybuj: lokalny_brak_stt", ["film.mp4", "-o", "out"], {"film.mp4": b"\0"}, b"")
    yield ("transkrybuj: lokalny_brak_srt", ["brak.mp4", "-o", "out"], _trans(), b"")
    yield ("transkrybuj: lokalny_zawsze_mowa", ["film.mp4", "-o", "out", "--zawsze-mowa"], _trans(), b"")

    # ------------------------------------------------------------ transkrybuj.py: link i napisy
    yield ("transkrybuj: napisy_platformy", ["https://youtu.be/abc", "-o", "out"], _ytdlp_pliki(), b"")
    yield ("transkrybuj: napisy_unicode_punkt16", ["https://youtu.be/unicode", "-o", "out"], _ytdlp_pliki(), b"")
    yield ("transkrybuj: napisy_angielski", ["https://youtu.be/angielski", "-o", "out"], _ytdlp_pliki(), b"")
    yield ("transkrybuj: napisy_kanal", ["https://youtu.be/kanal", "-o", "out"], _ytdlp_pliki(), b"")
    yield ("transkrybuj: napisy_bez_tytulu", ["https://youtu.be/bezt", "-o", "out"], _ytdlp_pliki(), b"")
    yield ("transkrybuj: napisy_bez_autora", ["https://youtu.be/bezautora", "-o", "out"], _ytdlp_pliki(), b"")
    yield ("transkrybuj: zawsze_mowa_link", ["https://youtu.be/zawsze", "-o", "out", "--zawsze-mowa"], _ytdlp_pliki(), b"")
    yield ("transkrybuj: beznapisow_fallback", ["https://youtu.be/beznapisow", "-o", "out"], _ytdlp_pliki(), b"")
    yield ("transkrybuj: dlugi_film", ["https://youtu.be/dlugi", "-o", "out"], _ytdlp_pliki(), b"")
    yield ("transkrybuj: krotki_limit", ["https://youtu.be/krotki", "-o", "out", "--max-min", "1"], _ytdlp_pliki(), b"")
    yield ("transkrybuj: bot_check", ["https://youtu.be/bot", "-o", "out"], _ytdlp_pliki(), b"")
    yield ("transkrybuj: ytdlp_blad", ["https://youtu.be/blad", "-o", "out"], _ytdlp_pliki(), b"")
    yield ("transkrybuj: brak_ytdlp", ["https://youtu.be/abc", "-o", "out"], {"bin/jarvo-stt": FAKE_JARVO_STT}, b"")
    yield ("transkrybuj: blad_dzwieku", ["https://youtu.be/audiofail", "-o", "out", "--zawsze-mowa"], _ytdlp_pliki(), b"")
