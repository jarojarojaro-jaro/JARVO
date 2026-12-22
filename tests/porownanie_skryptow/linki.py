"""Przypadki zachowania skryptów linków i Studia: pobierz_link.py oraz lemo_wake.py.

Każdy przypadek to (nazwa skryptu, argv bez nazwy programu, pliki w bieżącym katalogu, stdin).
Bez zewnętrznych usług i bez atrap w Pythonie: programy pomocnicze to małe skrypty powłoki
w `bin/` (yt-dlp, git, uv, npm), a ścieżki są względne.
"""

from __future__ import annotations

import hashlib
import json

REV = "ebb758c66c61cf571b57d341ec3f5cbb4bf74d08"
PY_PAKIETY = [
    "numpy==2.5.3",
    "pillow==13.0.0",
    "pillow-heif==1.8.0",
    "psd-tools==1.23.0",
    "opencv-python-headless==4.14.0.94",
    "onnxruntime==1.30.0",
]


def _json(wartosc) -> bytes:
    return json.dumps(wartosc, ensure_ascii=False).encode("utf-8")


def _podpis(tekst: str) -> str:
    return hashlib.sha256(tekst.encode("utf-8")).hexdigest()[:16]


PY_SIG = _podpis("\n".join(PY_PAKIETY))
NARZ = "home/.cache/jarvo-narzedzia"
LIB = f"{NARZ}/lemo-wake"
SKRYPTY = f"{LIB}/skills/wake/scripts"
DANE = f"{NARZ}/lemo-wake-dane"

YT_JSON = {
    "title": "Me at the zoo",
    "channel": "jawed",
    "duration": 19,
    "upload_date": "20050424",
    "description": "Opis " * 500,
    "view_count": 448,
    "like_count": 20,
    "tags": ["zoo"],
    "chapters": [{"start_time": 0, "title": "Intro"}],
    "subtitles": {"en": [], "de": []},
}
YT_RICH = {
    "title": "Tytuł żółć",
    "uploader": "kanał",
    "duration": 39.2,
    "upload_date": "20261221",
    "description": "  Opis z & <tag>  ",
    "view_count": 100,
    "like_count": 5,
    "channel_follower_count": 1234,
    "comment_count": 7,
    "tags": ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l", "m", "n"],
    "chapters": [{"start_time": 1.9, "title": "Start"}, {"start_time": None, "title": "Bez czasu"}],
    "subtitles": {"pl": [], "en": [], "de": []},
    "is_live": False,
}

ATRAPA_YTDLP = """#!/bin/sh
for a in "$@"; do printf '%s\\n' "$a" >> ytdlp.log; done
printf -- '--\\n' >> ytdlp.log
if [ -f tryb_bot ]; then
  printf "ERROR: [youtube] x: Sign in to confirm you're not a bot\\n" >&2
  exit 1
fi
if [ -f tryb_prywatny ]; then
  printf "ERROR: [youtube] x: Private video. Sign in if you've been granted access\\n" >&2
  exit 1
fi
if [ -f tryb_usuniety ]; then
  printf "ERROR: [youtube] x: Video unavailable\\n" >&2
  exit 1
fi
if [ -f tryb_inny ]; then
  printf "WARNING: cos\\nERROR: pierwszy blad\\nERROR: drugi blad\\n" >&2
  exit 1
fi
case " $* " in
  *" -J "*)
    while IFS= read -r line || [ -n "$line" ]; do printf '%s\\n' "$line"; done < yt.json
    exit 0;;
esac
if [ -f tryb_duzy ]; then exit 0; fi
prev=
for a in "$@"; do
  if [ "$prev" = "-o" ]; then out="$a"; fi
  prev="$a"
done
dir=${out%/*}
/bin/mkdir -p "$dir"
f="$dir/wideo.mp4"
/bin/dd if=/dev/zero of="$f" bs=1000000 count=1 2>/dev/null
printf '%s\\n' "$f"
"""

ATRAPA_GIT = f"""#!/bin/sh
printf '%s\\n' "$@" >> git.log
printf -- '--\\n' >> git.log
for a in "$@"; do
  case "$a" in
    rev-parse) printf '%s\\n' "{REV}"; exit 0;;
    list) printf '%s\\n' "/*" "!/skills/upload/" "!/README.zh-CN.md" "!/.github/" "!/.claude-plugin/"; exit 0;;
  esac
done
exit 0
"""

ATRAPA_UV = """#!/bin/sh
printf '%s\\n' "$@" >> uv.log
printf -- '--\\n' >> uv.log
if [ "$1" = "venv" ]; then
  for a in "$@"; do last="$a"; done
  : > "$last/bin/python"
fi
exit 0
"""

ATRAPA_NPM = """#!/bin/sh
printf '%s\\n' "$@" >> npm.log
printf 'PWD=%s SKIP=%s\\n' "$PWD" "$PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD" >> npm.log
exit 0
"""

LW_TEST = """#!/bin/sh
printf 'LW=%s\\n' "$LW"
printf 'LW_WARSTWY=%s\\n' "$LW_WARSTWY"
printf 'LW_PY=%s\\n' "$LW_PY"
printf 'LEMO_WAKE_MODELS=%s\\n' "$LEMO_WAKE_MODELS"
printf 'LW_HISTORIA=%s\\n' "$LW_HISTORIA"
printf 'CHROME=%s\\n' "${CHROME-unset}"
printf 'ARGS=%s|%s|%s\\n' "$1" "$2" "$3"
exit 0
"""

LW_PY_SCRIPT = """#!/bin/sh
printf 'PY:%s|%s\\n' "$1" "$2"
exit 0
"""


def _pliki_lemo_podstawy(lock: str = '{"packages": {"node_modules/playwright-core": {"version": "1.63.0"}}}\n') -> dict[str, bytes]:
    return {
        f"{LIB}/.git": b"gitdir: x\n",
        f"{LIB}/.venv/bin/.keep": b"",
        f"{SKRYPTY}/node_modules/.keep": b"",
        f"{SKRYPTY}/package-lock.json": lock.encode("utf-8"),
    }


def _znaczniki_lemo() -> dict[str, bytes]:
    lock = '{"packages": {"node_modules/playwright-core": {"version": "1.63.0"}}}\n'
    return {
        f"{LIB}/.venv/bin/python": b"#!/bin/sh\n",
        f"{LIB}/.venv/.jarvo-ok": (PY_SIG + "\n").encode("utf-8"),
        f"{SKRYPTY}/package-lock.json": lock.encode("utf-8"),
        f"{SKRYPTY}/node_modules/.jarvo-ok": (_podpis(lock) + "\n").encode("utf-8"),
    }


def przypadki():
    # ------------------------------------------------------------ pobierz_link.py
    yield ("pobierz_link: bez_linkow", [], {}, b"")
    yield ("pobierz_link: zly_link_tekst", ["zwykły tekst"], {}, b"")
    yield ("pobierz_link: zly_link_ftp", ["ftp://example.com/plik"], {}, b"")
    yield ("pobierz_link: zly_link_javascript", ["javascript:alert(1)"], {}, b"")
    yield ("pobierz_link: zly_link_file", ["file:///etc/hosts"], {}, b"")
    yield ("pobierz_link: zly_link_nawiasy", ["<ftp://example.com/a>"], {}, b"")
    yield ("pobierz_link: zly_link_wielkie_litery", ["FTP://Example.com/a"], {}, b"")
    yield ("pobierz_link: zly_link_dlugi_unicode", ["zwykły tekst " + "ą" * 100], {}, b"")
    yield ("pobierz_link: lokalny_127", ["http://127.0.0.1/x"], {}, b"")
    yield ("pobierz_link: lokalny_10", ["http://10.0.0.5/x"], {}, b"")
    yield ("pobierz_link: lokalny_192", ["http://192.168.1.1/x"], {}, b"")
    yield ("pobierz_link: lokalny_link_local", ["http://169.254.169.254/x"], {}, b"")
    yield ("pobierz_link: lokalny_ipv6", ["http://[::1]/x"], {}, b"")
    yield (
        "pobierz_link: duplikaty_i_reszta",
        ["zwykły tekst", "zwykły tekst", "ftp://example.com/a", "http://127.0.0.1/x"],
        {},
        b"",
    )

    # --wyciag: prosty wyciąg (fallback bez trafilatury)
    yield (
        "pobierz_link: wyciag_unicode_punkt16",
        ["--wyciag", "https://example.com/u"],
        {},
        (
            "<title>A &amp; B\u00a0⚠️</title>"
            "<script>zle()</script>\x1c<head⚠️>m²</head>"
            "<p>Jeden\u00a03½ e\u0301</p>"
        ).encode("utf-8"),
    )
    yield (
        "pobierz_link: wyciag_prosty",
        ["--wyciag", "https://example.com/a"],
        {},
        b"<title>A &amp; B</title><script>zle()</script><p>Jeden</p><p>Dwa</p>",
    )
    yield (
        "pobierz_link: wyciag_bloki_i_encje",
        ["--wyciag", "https://example.com/b"],
        {},
        (
            "<html><head><title> Tytuł &amp; &notit; </title><style>x{}</style></head>"
            "<body><nav>Menu</nav><header>H</header><h1>Nagłówek</h1>"
            "<p>Jeden&nbsp;dwa<br>trzy</p><div>  Dużo   spacji\t</div>"
            "<footer>Stopka</footer><script>zle()</script></body></html>"
        ).encode("utf-8"),
    )
    yield (
        "pobierz_link: wyciag_tylko_tytul",
        ["--wyciag", "https://example.com/c"],
        {},
        b"<title>X</title><script>a</script>",
    )
    yield (
        "pobierz_link: wyciag_bez_tytulu",
        ["--wyciag", "https://example.com/d"],
        {},
        b"<html><body><p>Tekst</p></body></html>",
    )
    yield (
        "pobierz_link: wyciag_wielkie_litery",
        ["--wyciag", "https://example.com/e"],
        {},
        "<HTML><HEAD><TITLE>Żółć</TITLE></HEAD><BODY><P>Raz</P><P>Dwa</P></BODY></HTML>".encode("utf-8"),
    )
    yield (
        "pobierz_link: wyciag_encje_numeryczne",
        ["--wyciag", "https://example.com/f"],
        {},
        "<title>&#128;&#x104;</title><p>a&amp;b &lt; c &#0;</p>".encode("utf-8"),
    )
    yield (
        "pobierz_link: wyciag_tekst_bez_tagow",
        ["--wyciag", "https://example.com/g"],
        {},
        "Sam tekst bez tagów".encode("utf-8"),
    )
    yield ("pobierz_link: wyciag_brak_wartosci", ["--wyciag"], {}, b"")

    # YouTube z atrapą yt-dlp w PATH
    pliki_yt = {"bin/yt-dlp": ATRAPA_YTDLP.encode("utf-8"), "yt.json": _json(YT_JSON)}
    yield ("pobierz_link: youtube_metadane", ["https://youtu.be/jNQXAC9IVRw"], pliki_yt, b"")
    yield (
        "pobierz_link: youtube_shorts",
        ["https://m.youtube.com/shorts/abcdefghijk"],
        {"bin/yt-dlp": ATRAPA_YTDLP.encode("utf-8"), "yt.json": _json(YT_JSON)},
        b"",
    )
    yield (
        "pobierz_link: youtube_bogate_metadane",
        ["https://www.youtube.com/watch?v=abcdefghijk"],
        {"bin/yt-dlp": ATRAPA_YTDLP.encode("utf-8"), "yt.json": _json(YT_RICH)},
        b"",
    )
    yield (
        "pobierz_link: youtube_nie_json",
        ["https://youtu.be/jNQXAC9IVRw"],
        {"bin/yt-dlp": ATRAPA_YTDLP.encode("utf-8"), "yt.json": b"to nie JSON"},
        b"",
    )
    yield (
        "pobierz_link: youtube_bot",
        ["https://youtu.be/jNQXAC9IVRw"],
        {**pliki_yt, "tryb_bot": b""},
        b"",
    )
    yield (
        "pobierz_link: youtube_prywatny",
        ["https://youtu.be/jNQXAC9IVRw"],
        {**pliki_yt, "tryb_prywatny": b""},
        b"",
    )
    yield (
        "pobierz_link: youtube_usuniety",
        ["https://youtu.be/jNQXAC9IVRw"],
        {**pliki_yt, "tryb_usuniety": b""},
        b"",
    )
    yield (
        "pobierz_link: youtube_inny_blad",
        ["https://youtu.be/jNQXAC9IVRw"],
        {**pliki_yt, "tryb_inny": b""},
        b"",
    )
    yield (
        "pobierz_link: youtube_brak_ytdlp",
        ["https://youtu.be/jNQXAC9IVRw"],
        {},
        b"",
    )
    yield (
        "pobierz_link: youtube_wideo_360p",
        ["https://www.youtube.com/watch?v=jNQXAC9IVRw", "--wideo", "--max-mb", "25", "-o", "katalog"],
        {**pliki_yt},
        b"",
    )
    yield (
        "pobierz_link: youtube_wideo_domyslny_katalog",
        ["https://youtu.be/jNQXAC9IVRw", "--wideo"],
        {**pliki_yt},
        b"",
    )
    yield (
        "pobierz_link: youtube_za_duzy_film",
        ["https://youtu.be/jNQXAC9IVRw", "--wideo"],
        {**pliki_yt, "tryb_duzy": b""},
        b"",
    )

    # ------------------------------------------------------------ lemo_wake.py
    yield ("lemo_wake: domyslnie_sprawdz", [], {}, b"")
    yield ("lemo_wake: nieznane_polecenie", ["zle"], {}, b"")
    yield ("lemo_wake: env_pusty", ["env"], {}, b"")

    pliki_status = _znaczniki_lemo()
    pliki_status.update(
        {
            f"{DANE}/models/consent.json": b'{"download": true}',
            f"{DANE}/models/mobile_sam_image_encoder.onnx": b"x",
            f"{DANE}/models/sam_mask_decoder_multi.onnx": b"x",
            f"{DANE}/models/modnet.onnx": b"x",
            f"{DANE}/models/lama_fp32.onnx": b"x",
            "bin/ffmpeg": b"#!/bin/sh\n",
            "bin/ffprobe": b"#!/bin/sh\n",
        }
    )
    yield ("lemo_wake: sprawdz_gotowe", ["sprawdz"], pliki_status, b"")

    pliki_zgoda_nie = _znaczniki_lemo()
    pliki_zgoda_nie[f"{DANE}/models/consent.json"] = b'{"download": false}'
    yield ("lemo_wake: sprawdz_zgoda_nie", ["sprawdz"], pliki_zgoda_nie, b"")

    pliki_zgoda_zla = _znaczniki_lemo()
    pliki_zgoda_zla[f"{DANE}/models/consent.json"] = b'{"download": 1}'
    yield ("lemo_wake: sprawdz_zgoda_zla", ["sprawdz"], pliki_zgoda_zla, b"")

    pliki_zgoda_bledna = _znaczniki_lemo()
    pliki_zgoda_bledna[f"{DANE}/models/consent.json"] = b"{zepsuty"
    yield ("lemo_wake: sprawdz_zgoda_bledna", ["sprawdz"], pliki_zgoda_bledna, b"")

    pliki_sam = _znaczniki_lemo()
    pliki_sam[f"{DANE}/models/mobile_sam_image_encoder.onnx"] = b"x"
    yield ("lemo_wake: sprawdz_sam_jeden_plik", ["sprawdz"], pliki_sam, b"")

    pliki_biblioteka = {
        f"{LIB}/.git": b"gitdir: x\n",
        "bin/git": ATRAPA_GIT.encode("utf-8"),
    }
    yield ("lemo_wake: sprawdz_biblioteka_commit", ["sprawdz"], pliki_biblioteka, b"")

    yield (
        "lemo_wake: sprawdz_uruchom_env",
        ["uruchom", "--", "lw-test", "{LW}", "{LEMO_WAKE_MODELS}", "{NIEZNANE}"],
        {"bin/lw-test": LW_TEST.encode("utf-8")},
        b"",
    )
    yield (
        "lemo_wake: uruchom_bez_dwukropka",
        ["uruchom", "lw-test", "x{LW_PY}y", "{LW_WARSTWY}"],
        {"bin/lw-test": LW_TEST.encode("utf-8")},
        b"",
    )
    yield (
        "lemo_wake: uruchom_kod_wyjscia",
        ["uruchom", "--", "/bin/sh", "-c", "printf '%s' \"$LW\"; exit 3"],
        {},
        b"",
    )
    yield ("lemo_wake: uruchom_brak_polecenia", ["uruchom"], {}, b"")
    yield ("lemo_wake: uruchom_brak_po_dwukropku", ["uruchom", "--"], {}, b"")
    yield (
        "lemo_wake: uruchom_argv0_z_zmiennej",
        ["uruchom", "--", "{LW_PY}", "a b", "{LW}"],
        {f"{LIB}/.venv/bin/python": LW_PY_SCRIPT.encode("utf-8")},
        b"",
    )

    # instaluj: klon i pakiety na atrapach git/uv/npm
    pliki_instaluj = _pliki_lemo_podstawy()
    pliki_instaluj.update(
        {
            "bin/git": ATRAPA_GIT.encode("utf-8"),
            "bin/uv": ATRAPA_UV.encode("utf-8"),
            "bin/npm": ATRAPA_NPM.encode("utf-8"),
        }
    )
    yield ("lemo_wake: instaluj_na_atrapach", ["instaluj"], pliki_instaluj, b"")

    pliki_klon = _znaczniki_lemo()
    pliki_klon.update(
        {
            "bin/git": ATRAPA_GIT.encode("utf-8"),
            "bin/uv": ATRAPA_UV.encode("utf-8"),
            "bin/npm": ATRAPA_NPM.encode("utf-8"),
        }
    )
    yield ("lemo_wake: instaluj_klon_bez_git", ["instaluj"], pliki_klon, b"")

    pliki_wersja = _pliki_lemo_podstawy(
        '{"packages": {"node_modules/playwright-core": {"version": "1.0.0"}}}\n'
    )
    pliki_wersja.update(
        {
            "bin/git": ATRAPA_GIT.encode("utf-8"),
            f"{LIB}/.venv/bin/python": b"#!/bin/sh\n",
            f"{LIB}/.venv/.jarvo-ok": (PY_SIG + "\n").encode("utf-8"),
        }
    )
    yield ("lemo_wake: instaluj_zla_wersja_playwright", ["instaluj"], pliki_wersja, b"")
