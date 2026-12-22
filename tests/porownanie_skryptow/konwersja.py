"""Przypadki zachowania konwertera plików: konwertuj.py.

Każdy przypadek to `(nazwa, argv bez nazwy skryptu, pliki w bieżącym katalogu, stdin)`.
Bez zewnętrznych usług: pliki w bieżącym katalogu, a silniki zewnętrzne w `bin/` jako
krótkie skrypty powłoki. Metadane pakietów Office/ODF czytamy z prawdziwych ZIP-ów w Pythonie.
"""

from __future__ import annotations

import io
import json
import zipfile


# ---------------------------------------------------------------- pomocnicze

def _zip(czesci: list[tuple[str, bytes | str, int]], komentarz: bytes = b"") -> bytes:
    bufor = io.BytesIO()
    with zipfile.ZipFile(bufor, "w") as z:
        for nazwa, dane, kompresja in czesci:
            if isinstance(dane, str):
                dane = dane.encode("utf-8")
            info = zipfile.ZipInfo(nazwa, date_time=(2026, 10, 5, 14, 31, 0))
            info.compress_type = kompresja
            info.external_attr = 0o600 << 16
            z.writestr(info, dane)
        z.comment = komentarz
    return bufor.getvalue()


CORE = (
    '<?xml version="1.0"?><cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/'
    'core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:dcterms="http://purl.org/dc/terms/">'
    "<dc:title>Oferta dla klienta</dc:title><dc:creator>Jan Kowalski</dc:creator>"
    "<cp:lastModifiedBy>Anna Nowak</cp:lastModifiedBy><cp:revision>14</cp:revision>"
    "<dcterms:created>2026-10-05T14:31:00Z</dcterms:created></cp:coreProperties>"
)
APP = (
    '<?xml version="1.0"?><Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/extended-properties">'
    "<Template>Normal.dotm</Template><TotalTime>95</TotalTime><Pages>2</Pages><Application>Microsoft Office Word"
    "</Application><Company>Kowalski Sp. z o.o.</Company></Properties>"
)
CUSTOM = (
    '<?xml version="1.0"?><Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/custom-properties" '
    'xmlns:vt="http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes"><property name="Klient" '
    'pid="2"><vt:lpwstr>Bank X</vt:lpwstr></property></Properties>'
)
TRESC = b'<w:document><w:body><w:p><w:ins w:author="Anna Nowak"><w:r><w:t>nowe</w:t></w:r></w:ins></w:p></w:body></w:document>'
KOMENTARZ = b'<w:comments><w:comment w:author="Anna">x</w:comment></w:comments>'

ODT_META = (
    '<?xml version="1.0"?><office:document-meta xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" '
    'xmlns:meta="urn:oasis:names:tc:opendocument:xmlns:meta:1.0" xmlns:dc="http://purl.org/dc/elements/1.1/" '
    'xmlns:xlink="http://www.w3.org/1999/xlink" office:version="1.3"><office:meta>'
    "<meta:initial-creator>Jan Kowalski</meta:initial-creator><dc:date>2026-10-05T14:31:00</dc:date>"
    "<meta:generator>LibreOffice/24.2</meta:generator><meta:editing-cycles>3</meta:editing-cycles>"
    '<meta:template xlink:href="Firma.ott"/><meta:user-defined meta:name="Projekt">Alfa</meta:user-defined>'
    '<meta:document-statistic meta:page-count="1"/></office:meta></office:document-meta>'
)
ODT_TRESC = (
    "<office:document-content><office:annotation>x</office:annotation></office:document-content>"
)

DOCX_PELNY = _zip(
    [
        ("[Content_Types].xml", "<Types/>", zipfile.ZIP_DEFLATED),
        ("word/document.xml", TRESC, zipfile.ZIP_DEFLATED),
        ("word/comments.xml", KOMENTARZ, zipfile.ZIP_DEFLATED),
        ("docProps/core.xml", CORE, zipfile.ZIP_DEFLATED),
        ("docProps/app.xml", APP, zipfile.ZIP_DEFLATED),
        ("docProps/custom.xml", CUSTOM, zipfile.ZIP_DEFLATED),
    ],
    komentarz=b"Jan K.",
)
ODT_PLIK = _zip(
    [
        ("mimetype", "application/vnd.oasis.opendocument.text", zipfile.ZIP_STORED),
        ("meta.xml", ODT_META, zipfile.ZIP_DEFLATED),
        ("content.xml", ODT_TRESC, zipfile.ZIP_DEFLATED),
    ]
)
CORE_UNICODE = (
    CORE.replace("Oferta dla klienta", "⚠️ Oferta\u00a0m² 3½ e\u0301")
    .replace("Jan Kowalski", "Jan\u00a0Kowalski")
)
DOCX_UNICODE = _zip(
    [
        ("[Content_Types].xml", "<Types/>", zipfile.ZIP_DEFLATED),
        ("word/document.xml", TRESC, zipfile.ZIP_DEFLATED),
        ("docProps/core.xml", CORE_UNICODE, zipfile.ZIP_DEFLATED),
        ("docProps/app.xml", APP, zipfile.ZIP_DEFLATED),
    ],
    komentarz=b"Jan K.",
)

# ---------------------------------------------------------------- atrapy programów

EXIFTOOL_META = """#!/bin/sh
json=0
plik=""
while IFS= read -r line; do
  case "$line" in
    -j) json=1;;
    *meta-a.jpg*) plik=a;;
    *meta-b.mp4*) plik=b;;
  esac
done
if [ "$json" != 1 ]; then exit 0; fi
if [ "$plik" = a ]; then
  printf '%s\\n' '[{"SourceFile":"/x/meta-a.jpg","File:Comment":"tajny komentarz","IFD0:Make":"Apple","IFD0:Model":"iPhone 15 Pro","ExifIFD:DateTimeOriginal":"2026:10:05 14:31:00","GPS:GPSLatitude":50.0614,"GPS:GPSLongitude":19.9366,"Composite:GPSLatitude":50.0614,"Composite:GPSLongitude":19.9366,"XMP-dc:Description":"Dom przy Rynku","IPTC:Keywords":["dom","rynek"],"IFD0:Artist":"Jan Kowalski","ExifIFD:ImageUniqueID":"ABC123","IFD1:ThumbnailImage":"(Binary data 3170 bytes)","ExifIFD:ColorSpace":65535,"ExifIFD:UserComment":""}]'
elif [ "$plik" = b ]; then
  printf '%s\\n' '[{"QuickTime:CreateDate":"0000:00:00 00:00:00","Track1:TrackCreateDate":"0000:00:00 00:00:00","Track1:HandlerDescription":"VideoHandler","Track1:VendorID":"FFmpeg","Composite:Rotation":270}]'
else
  printf '%s\\n' '[]'
fi
"""

EXIFTOOL_FLAGI = """#!/bin/sh
while IFS= read -r line; do
  case "$line" in
    -*) printf '%s\\n' "$line" >&2;;
  esac
done
exit 1
"""

EXIFTOOL_SPRAWDZA = """#!/bin/sh
json=0
want=0
out=""
while IFS= read -r line; do
  case "$line" in
    -j) json=1;;
    -o) want=1;;
    *)
      if [ "$want" = 1 ]; then out="$line"; want=0; fi;;
  esac
done
if [ "$json" = 1 ]; then
  printf '%s\\n' '[{"GPS:GPSLatitude":50.06,"IFD0:Orientation":6}]'
else
  if [ -n "$out" ]; then printf 'czysty' > "$out"; fi
fi
"""

EXIFTOOL_PUSTY = """#!/bin/sh
exit 0
"""

QPDF_12 = """#!/bin/sh
for a in "$@"; do
  case "$a" in
    --show-npages) printf '12\\n'; exit 0;;
    --is-encrypted) exit 0;;
  esac
done
for a in "$@"; do
  case "$a" in -*) printf '%s\\n' "$a" >&2;; esac
done
exit 1
"""

QPDF_500 = """#!/bin/sh
for a in "$@"; do
  case "$a" in
    --show-npages) printf '500\\n'; exit 0;;
    --is-encrypted) exit 1;;
  esac
done
for a in "$@"; do
  case "$a" in -*) printf '%s\\n' "$a" >&2;; esac
done
exit 1
"""

QPDF_NIEWLICZONY = """#!/bin/sh
for a in "$@"; do
  case "$a" in
    --is-encrypted) exit 1;;
  esac
done
for a in "$@"; do
  case "$a" in -*) printf '%s\\n' "$a" >&2;; esac
done
exit 1
"""

GS_FLAGI = """#!/bin/sh
for a in "$@"; do
  case "$a" in
    -sOutputFile=*) ;;
    -*) printf '%s\\n' "$a" >&2;;
  esac
done
exit 1
"""

FFPROBE = """#!/bin/sh
printf '%s\\n' '{"streams":[{"codec_type":"video","codec_name":"h264"},{"codec_type":"audio","codec_name":"aac"}]}'
"""

FFMPEG = """#!/bin/sh
for a in "$@"; do
  case "$a" in
    -encoders) printf ' V..... libx264   H.264\\n V..... libvpx-vp9  VP9\\n A..... libmp3lame  MP3\\n A..... libopus     Opus\\n A..... aac         AAC\\n'; exit 0;;
    -decoders) printf ' V..... librsvg  SVG\\n'; exit 0;;
  esac
done
for a in "$@"; do
  case "$a" in
    */*|a.mov|a.mp4|a.mp3|a.gif|a.webm|a.mkv|a.avi) ;;
    *) printf '%s\\n' "$a" >&2;;
  esac
done
exit 1
"""

PANDOC = """#!/bin/sh
for a in "$@"; do
  case "$a" in
    */*|a.md|a.docx|a.html) ;;
    *) printf '%s\\n' "$a" >&2;;
  esac
done
exit 1
"""

CHROMIUM = """#!/bin/sh
for a in "$@"; do
  case "$a" in --no-sandbox) printf 'no-sandbox\\n' >&2; exit 1;; esac
done
printf 'No usable sandbox!\\n' >&2
exit 1
"""

SOFFICE = """#!/bin/sh
for a in "$@"; do
  case "$a" in
    */*|a.xlsx|a.csv|a.pdf) ;;
    *) printf '%s\\n' "$a" >&2;;
  esac
done
exit 1
"""

SVG_LOGO = b'<?xml version="1.0"?>\n<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><rect width="40" height="20"/></svg>\n'
SVG_UNICODE = (
    '<?xml version="1.0"?>\n<svg xmlns="http://www.w3.org/2000/svg" width="40\u00a0" height="20">'
    '<rect \u26a0\ufe0fwidth="40" m\u00b2height="20" data-x="3\u00bd e\u0301"/></svg>\n'
).encode("utf-8")


def przypadki():
    # ---------------------------------------------------------------- argparse i błędy
    yield ("konwertuj: help", ["--help"], {}, b"")
    yield ("konwertuj: krotka_pomoc", ["-h"], {}, b"")
    yield ("konwertuj: no_args", [], {}, b"")
    yield ("konwertuj: zly_arg", ["--zly"], {}, b"")
    yield ("konwertuj: zly_arg_wartosc", ["--nieznane=x"], {}, b"")
    yield ("konwertuj: jakosc_zly_int", ["--jakosc", "x"], {}, b"")
    yield ("konwertuj: brak_wartosci_na", ["--na"], {}, b"")
    yield ("konwertuj: zla_flaga_r", ["-rx"], {}, b"")
    yield ("konwertuj: brak_pliku_ogolny", ["--na", "pdf"], {}, b"")
    yield ("konwertuj: brak_trybu", ["a.png"], {"a.png": b"x"}, b"")
    yield ("konwertuj: jakosc_zero", ["--jakosc", "0"], {}, b"")
    yield ("konwertuj: jakosc_101", ["--jakosc", "101", "a.png"], {"a.png": b"x"}, b"")

    # ---------------------------------------------------------------- cele i formaty bez silników
    for nazwa, plik in (
        ("png", "a.png"),
        ("jpg", "a.jpg"),
        ("mp4", "a.mp4"),
        ("pdf", "a.pdf"),
        ("md", "a.md"),
    ):
        yield (f"konwertuj: cele_{nazwa}", [plik, "--cele"], {plik: b"x"}, b"")

    # ---------------------------------------------------------------- konwersja: błędy bez silników
    yield ("konwertuj: brak_pliku", ["brak.mp4", "--na", "mp3"], {}, b"")
    yield ("konwertuj: zly_format_pliku", ["a.xyz", "--na", "jpg"], {"a.xyz": b"x"}, b"")
    yield ("konwertuj: zly_format_docelowy", ["a.png", "--na", "xyz"], {"a.png": b"x"}, b"")
    yield ("konwertuj: ten_sam_format", ["a.mp4", "--na", "mp4"], {"a.mp4": b"x"}, b"")
    yield ("konwertuj: film_do_pdf", ["a.mp4", "--na", "pdf"], {"a.mp4": b"x"}, b"")
    yield ("konwertuj: pdf_do_docx", ["a.pdf", "--na", "docx"], {"a.pdf": b"%PDF-1.4"}, b"")
    yield ("konwertuj: svg_bez_chrome", ["a.svg", "--na", "png"], {"a.svg": SVG_LOGO}, b"")
    yield ("konwertuj: svg_unicode_punkt16", ["a.svg", "--na", "png"], {"a.svg": SVG_UNICODE}, b"")
    yield ("konwertuj: zly_rozmiar", ["a.png", "--na", "jpg", "--rozmiar", "duży"], {"a.png": b"x"}, b"")
    yield ("konwertuj: rozmiar_proc_150", ["a.png", "--na", "jpg", "--rozmiar", "150%"], {"a.png": b"x"}, b"")
    yield ("konwertuj: usun_metadane_z_na", ["a.png", "--usun-metadane", "--na", "png"], {"a.png": b"x"}, b"")
    yield (
        "konwertuj: o_dla_wielu",
        ["a.png", "b.mp3", "--na", "jpg", "-o", "x.jpg"],
        {"a.png": b"x", "b.mp3": b"x"},
        b"",
    )

    # ---------------------------------------------------------------- katalogi
    katalog = {
        "katalog/a.jpg": b"x",
        "katalog/b.txt": b"tekst",
        "katalog/.ukryty.jpg": b"x",
        "katalog/nieznany.xyz": b"x",
        "katalog/pod/c.png": b"x",
        "katalog/.ukryty_dir/k.png": b"x",
    }
    yield ("konwertuj: katalog_bez_r", ["katalog", "--na", "mp4"], katalog, b"")
    yield ("konwertuj: katalog_z_r", ["katalog", "-r", "--na", "mp4"], katalog, b"")

    # ---------------------------------------------------------------- metadane: pakiety Office/ODF
    yield ("konwertuj: metadane_docx", ["oferta.docx", "--metadane"], {"oferta.docx": DOCX_PELNY}, b"")
    yield (
        "konwertuj: metadane_docx_unicode_punkt16",
        ["oferta.docx", "--metadane"],
        {"oferta.docx": DOCX_UNICODE},
        b"",
    )
    yield ("konwertuj: metadane_odt", ["a.odt", "--metadane"], {"a.odt": ODT_PLIK}, b"")
    yield (
        "konwertuj: metadane_dwa_pakiety",
        ["oferta.docx", "a.odt", "--metadane"],
        {"oferta.docx": DOCX_PELNY, "a.odt": ODT_PLIK},
        b"",
    )
    yield ("konwertuj: metadane_zly_zip", ["zly.docx", "--metadane"], {"zly.docx": b"to nie zip"}, b"")
    yield ("konwertuj: usun_metadane_zly_zip", ["zly.docx", "--usun-metadane"], {"zly.docx": b"to nie zip"}, b"")
    yield ("konwertuj: usun_metadane_doc", ["a.doc", "--usun-metadane"], {"a.doc": b"\xd0\xcf"}, b"")
    yield ("konwertuj: metadane_jpg_bez_exiftool", ["a.jpg", "--metadane"], {"a.jpg": b"x"}, b"")
    yield ("konwertuj: usun_metadane_jpg_bez_exiftool", ["a.jpg", "--usun-metadane"], {"a.jpg": b"x"}, b"")
    yield ("konwertuj: usun_metadane_mp4_bez_exiftool", ["a.mp4", "--usun-metadane"], {"a.mp4": b"x"}, b"")
    yield ("konwertuj: usun_metadane_brak", ["brak.jpg", "--usun-metadane"], {}, b"")

    # ---------------------------------------------------------------- metadane: exiftool (atrapa)
    yield (
        "konwertuj: metadane_exiftool",
        ["meta-a.jpg", "--metadane"],
        {"meta-a.jpg": b"x", "bin/exiftool": EXIFTOOL_META.encode()},
        b"",
    )
    yield (
        "konwertuj: metadane_exiftool_dwa",
        ["meta-a.jpg", "meta-b.mp4", "--metadane"],
        {"meta-a.jpg": b"x", "meta-b.mp4": b"x", "bin/exiftool": EXIFTOOL_META.encode()},
        b"",
    )
    yield (
        "konwertuj: usun_metadane_exiftool_flagi",
        ["a.jpg", "--usun-metadane"],
        {"a.jpg": b"x", "bin/exiftool": EXIFTOOL_FLAGI.encode()},
        b"",
    )
    yield (
        "konwertuj: usun_metadane_exiftool_zostalo",
        ["a.jpg", "--usun-metadane"],
        {"a.jpg": b"x", "bin/exiftool": EXIFTOOL_SPRAWDZA.encode()},
        b"",
    )

    # ---------------------------------------------------------------- ffmpeg (atrapy)
    baza_ff = {"bin/ffmpeg": FFMPEG.encode(), "bin/ffprobe": FFPROBE.encode()}
    yield (
        "konwertuj: ffmpeg_mov_mp4",
        ["a.mov", "--na", "mp4"],
        {"a.mov": b"x", **baza_ff},
        b"",
    )
    yield (
        "konwertuj: ffmpeg_mp4_mp3",
        ["a.mp4", "--na", "mp3", "--jakosc", "50"],
        {"a.mp4": b"x", **baza_ff},
        b"",
    )
    yield (
        "konwertuj: ffmpeg_mp4_gif",
        ["a.mp4", "--na", "gif"],
        {"a.mp4": b"x", **baza_ff},
        b"",
    )
    yield (
        "konwertuj: ffmpeg_mp4_webm",
        ["a.mp4", "--na", "webm", "--jakosc", "60"],
        {"a.mp4": b"x", **baza_ff},
        b"",
    )
    yield (
        "konwertuj: ffmpeg_svg_png",
        ["a.svg", "--na", "png"],
        {"a.svg": SVG_LOGO, **baza_ff},
        b"",
    )
    yield (
        "konwertuj: ffmpeg_svg_png_unicode_punkt16",
        ["a.svg", "--na", "png"],
        {"a.svg": SVG_UNICODE, **baza_ff},
        b"",
    )

    # ---------------------------------------------------------------- pandoc (atrapa)
    yield (
        "konwertuj: pandoc_md_html",
        ["a.md", "--na", "html"],
        {"a.md": b"# T\n", "bin/pandoc": PANDOC.encode()},
        b"",
    )
    yield (
        "konwertuj: pandoc_docx_html",
        ["a.docx", "--na", "html"],
        {"a.docx": b"x", "bin/pandoc": PANDOC.encode()},
        b"",
    )

    # ---------------------------------------------------------------- Chromium (atrapa)
    yield (
        "konwertuj: chromium_html_pdf",
        ["a.html", "--na", "pdf"],
        {"a.html": b"<p>x</p>", "bin/chromium": CHROMIUM.encode()},
        b"",
    )
    yield (
        "konwertuj: chromium_svg_png",
        ["a.svg", "--na", "png"],
        {"a.svg": SVG_LOGO, "bin/chromium": CHROMIUM.encode()},
        b"",
    )

    # ---------------------------------------------------------------- qpdf / Ghostscript (atrapy)
    yield (
        "konwertuj: qpdf_mniejszy_pdf",
        ["a.pdf", "--na", "pdf", "--jakosc", "40"],
        {"a.pdf": b"%PDF-1.4", "bin/qpdf": QPDF_NIEWLICZONY.encode()},
        b"",
    )
    yield (
        "konwertuj: gs_pdf_png_strony",
        ["a.pdf", "--na", "png", "--strony", "2-3,11", "--dpi", "200"],
        {"a.pdf": b"%PDF-1.4", "bin/qpdf": QPDF_12.encode(), "bin/gs": GS_FLAGI.encode()},
        b"",
    )
    yield (
        "konwertuj: gs_za_duzo_stron",
        ["a.pdf", "--na", "png"],
        {"a.pdf": b"%PDF-1.4", "bin/qpdf": QPDF_500.encode(), "bin/gs": GS_FLAGI.encode()},
        b"",
    )
    yield (
        "konwertuj: gs_pdf_do_pdf",
        ["a.pdf", "--na", "pdf", "--jakosc", "30"],
        {"a.pdf": b"%PDF-1.4", "bin/gs": GS_FLAGI.encode()},
        b"",
    )
    yield (
        "konwertuj: pdf_zabezpieczony",
        ["a.pdf", "--usun-metadane"],
        {"a.pdf": b"%PDF-1.4", "bin/qpdf": QPDF_12.encode(), "bin/exiftool": EXIFTOOL_PUSTY.encode()},
        b"",
    )
    yield (
        "konwertuj: pdf_czyszczenie_qpdf_blad",
        ["a.pdf", "--usun-metadane"],
        {"a.pdf": b"%PDF-1.4", "bin/qpdf": QPDF_NIEWLICZONY.encode(), "bin/exiftool": EXIFTOOL_PUSTY.encode()},
        b"",
    )

    # ---------------------------------------------------------------- LibreOffice (atrapa w narzedzia.json)
    lo_pliki = {
        "a.xlsx": b"x",
        "root/stan/narzedzia.json": json.dumps({"libreoffice": {"katalog": "lo"}}).encode(),
        "lo/program/soffice.com": SOFFICE.encode(),
    }
    yield ("konwertuj: libreoffice_xlsx_pdf", ["a.xlsx", "--na", "pdf"], lo_pliki, b"")
    yield (
        "konwertuj: libreoffice_csv_xlsx",
        ["a.csv", "--na", "xlsx"],
        {"a.csv": b"a,b\n1,2\n", "root/stan/narzedzia.json": lo_pliki["root/stan/narzedzia.json"], "lo/program/soffice.com": SOFFICE.encode()},
        b"",
    )
