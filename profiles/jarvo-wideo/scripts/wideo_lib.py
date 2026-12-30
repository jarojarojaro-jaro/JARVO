"""Wspólne klocki skryptów Wideografa: formaty, FFmpeg/ffprobe, lektor, napisy ASS/SRT, cache.

Lektor domyślnie lokalny: polski Matcha-TTS-PL v2 (`pl-PL-Matcha-Meski`, `pl-PL-Matcha-Damski`) i angielski Paradee
przez jarvo-tts (program floty w PATH procesów Jarva), bez sieci; Edge TTS do
wyboru i jako zapas.
Bez zależności poza biblioteką standardową, FFmpeg i (tylko dla Edge) edge-tts. Edge TTS jest darmowy
i nie wymaga klucza; pakiet leży w katalogu leniwych instalacji Hermesa (HERMES_LAZY_INSTALL_TARGET),
a gdy go brak, doinstalowujemy go tym samym mechanizmem, którego używa narzędzie `text_to_speech`.
"""

from __future__ import annotations

import asyncio
import atexit
import contextlib
import getpass
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
import unicodedata
import uuid
from dataclasses import dataclass, field
from pathlib import Path

# silnik edytora HQ (wspólne reguły z eksportem, np. HDR → zwykły obraz): w dystrybucji kopiowany obok (build.py),
# w repo leży w hq/plugin (jak w projekt.py)
_HERE = Path(__file__).resolve().parent
for _cand in (_HERE, (_HERE.parents[2] if len(_HERE.parents) > 2 else _HERE) / "hq" / "plugin"):
    if (_cand / "edytor.py").exists():
        sys.path.insert(0, str(_cand))
        break
import edytor as ed  # noqa: E402

# ------------------------------------------------------------------ formaty

FORMATS = {  # proporcje → rozdzielczość finalna (szkic: połowa)
    "9:16": (1080, 1920), "16:9": (1920, 1080), "1:1": (1080, 1080), "4:5": (1080, 1350),
}
FPS = 30
# zakres „TV” (limited) + yuv420p: JPEG i część telefonów dają pełny zakres (yuvj420p), którego platformy nie lubią
TV_RANGE = "scale=out_range=tv,format=yuv420p"
PARALLEL = max(1, int(os.environ.get("JARVO_WIDEO_ROWNOLEGLE", "1")))   # sceny normalizowane naraz
# domyślny lektor: polski Matcha-TTS-PL v2 (jarvo-tts z instalacji Jarva, bez sieci i limitu, głos syntetyczny);
# Edge TTS (Marek, Zofia) zostaje do wyboru i jako zapas, gdy lokalnego lektora nie ma albo zawiedzie
DEFAULT_VOICE = "pl-PL-Matcha-Meski"
PL_VOICES = {"pl-PL-MarekNeural": "męski, spokojny", "pl-PL-ZofiaNeural": "żeński, ciepły"}
# lektory lokalne (jarvo-tts z instalacji Jarva): polski Matcha i angielski Paradee-8M; czasy słów z Parakeeta
LOCAL_VOICES = {"pl-PL-Matcha-Meski": "polski, męski, lokalny (Matcha, bez sieci, głos syntetyczny)",
                "pl-PL-Matcha-Damski": "polski, żeński, lokalny (Matcha, bez sieci, głos syntetyczny)",
                "en-US-Paradee": "angielski, lokalny (Paradee, bez sieci)"}
# zapas Edge TTS dla polskich lektorów lokalnych (brak jarvo-tts poza instalacją Jarva albo błąd syntezy)
EDGE_FALLBACK = {"pl-PL-Matcha-Meski": "pl-PL-MarekNeural", "pl-PL-Matcha-Damski": "pl-PL-ZofiaNeural"}


def bez_klamer(text: str) -> str:
    """„{feedback}” → „feedback”: klamry to znak dla lektora Matcha (angielska wstawka), nie dla napisów i Edge."""
    return text.replace("{", "").replace("}", "")


def parse_format(fmt: str) -> tuple[int, int]:
    fmt = str(fmt).strip().replace("x", ":").replace("/", ":")
    if fmt not in FORMATS:
        raise SystemExit(f"Nieznany format {fmt!r}. Dostępne: {', '.join(FORMATS)}")
    return FORMATS[fmt]


def fmt_slug(fmt: str) -> str:
    return fmt.replace(":", "x")


def orientation(fmt: str) -> str:
    w, h = parse_format(fmt)
    return "portrait" if h > w else "landscape" if w > h else "square"


def even(n: float) -> int:
    return int(round(n / 2)) * 2


# ------------------------------------------------------------------ cache i ścieżki

def cache_dir(*parts: str) -> Path:
    """Wspólny cache Wideografa (pobrane ujęcia, lektor, znormalizowane sceny): między kartami i wariantami.
    JARVO_WIDEO_CACHE, natywnie `<dane>/jarvo/cache/wideo` (JARVO_DATA_DIR, jak @@JARVO_DIR@@ w skillach; nie katalog
    domowy właściciela), w obrazie /opt/data/jarvo/cache/wideo, poza Jarvem ~/.cache/jarvo-wideo."""
    base = os.environ.get("JARVO_WIDEO_CACHE")
    if not base and os.environ.get("JARVO_DATA_DIR"):
        base = str(Path(os.environ["JARVO_DATA_DIR"]) / "cache" / "wideo")
    if not base:
        base = str(Path.home() / ".cache" / "jarvo-wideo")
    p = Path(base, *parts)
    p.mkdir(parents=True, exist_ok=True)
    return p


def baza_robocza() -> str | None:
    """Katalog na katalogi robocze renderu (`dir` dla tempfile): natywnie `<dane>/jarvo/cache/wideo/robocze` (dysk
    instalacji Jarva, nie %TEMP% w profilu właściciela, który bywa pełny), w obrazie i poza Jarvem None = katalog
    tymczasowy systemu, jak dotąd."""
    return str(cache_dir("robocze")) if os.environ.get("JARVO_DATA_DIR") else None


def katalog_roboczy(prefix: str) -> Path:
    """Nowy katalog na pliki robocze renderu (klatki, listy) w baza_robocza(), który wołający usuwa sam."""
    return Path(tempfile.mkdtemp(prefix=prefix, dir=baza_robocza()))


# ------------------------------------------------------------------ miejsca renderu

RENDER_MIEJSCA = 2          # pełnych renderów naraz na maszynie (JARVO_RENDER_MIEJSCA)
RENDER_WOLNA = 30.0         # % wolnej pamięci, przy którym kolejny render rusza obok trwającego (JARVO_RENDER_WOLNA)


def _pamiec_windows() -> tuple[float, float] | None:
    """(procent, GB) dostępnej pamięci z GlobalMemoryStatusEx (ctypes, bez dodatkowych paczek); None poza Windows."""
    if os.name != "nt":
        return None
    import ctypes

    class Stan(ctypes.Structure):
        _fields_ = [("dwLength", ctypes.c_ulong), ("dwMemoryLoad", ctypes.c_ulong),
                    *((n, ctypes.c_ulonglong) for n in ("ullTotalPhys", "ullAvailPhys", "ullTotalPageFile",
                                                        "ullAvailPageFile", "ullTotalVirtual", "ullAvailVirtual",
                                                        "ullAvailExtendedVirtual"))]
    stan = Stan()
    stan.dwLength = ctypes.sizeof(Stan)
    if not ctypes.windll.kernel32.GlobalMemoryStatusEx(ctypes.byref(stan)) or not stan.ullTotalPhys:
        return None
    return 100.0 * stan.ullAvailPhys / stan.ullTotalPhys, stan.ullAvailPhys / 2 ** 30


def wolna_pamiec() -> tuple[float, float]:
    """(procent, GB) dostępnej pamięci: limit kontenera (cgroup v2), gdy jest, a inaczej /proc/meminfo; bez /proc
    (macOS, Windows) psutil, gdy jest w środowisku, a na Windows GlobalMemoryStatusEx; bez nich (100, 8)."""
    try:
        cg = Path("/sys/fs/cgroup")
        limit = (cg / "memory.max").read_text(encoding="utf-8").strip()
        if limit.isdigit():
            wolne = int(limit) - int((cg / "memory.current").read_text(encoding="utf-8").strip())
            return 100.0 * wolne / int(limit), wolne / 2 ** 30
    except (OSError, ValueError):
        pass
    try:
        info = dict(line.split(":", 1) for line in Path("/proc/meminfo").read_text(encoding="utf-8").splitlines() if ":" in line)
        avail, total = (int(info[k].split()[0]) for k in ("MemAvailable", "MemTotal"))
        return 100.0 * avail / total, avail / 2 ** 20
    except (OSError, KeyError, ValueError, ZeroDivisionError):
        pass
    try:
        import psutil  # type: ignore  # noqa: PLC0415  (nie ma go w każdym środowisku: wtedy dalej)
        vm = psutil.virtual_memory()
        return 100.0 * vm.available / vm.total, vm.available / 2 ** 30
    except (ImportError, OSError, AttributeError, ZeroDivisionError):
        pass
    try:
        return _pamiec_windows() or (100.0, 8.0)
    except (OSError, AttributeError):
        return 100.0, 8.0


# ------------------------------------------------------------------ blokada pliku (POSIX i Windows)

BAJT_BLOKADY = 1 << 20      # Windows: blokujemy bajt daleko za treścią, więc pid w pliku miejsca da się przeczytać


def _msvcrt_bajt(f, tryb: int) -> None:
    """msvcrt.locking jednego bajtu BAJT_BLOKADY (za końcem pliku wolno), potem plik z powrotem na początku."""
    import msvcrt
    f.flush()
    os.lseek(f.fileno(), BAJT_BLOKADY, os.SEEK_SET)
    try:
        msvcrt.locking(f.fileno(), tryb, 1)
    finally:
        f.seek(0)


def zablokuj(f, czekaj: bool = True) -> bool:
    """Wyłączna blokada otwartego pliku `f`: fcntl.flock na POSIX, msvcrt.locking na Windows. Padnięty proces zwalnia
    ją sam (system zamyka jego pliki). czekaj=False: od razu False, gdy trzyma ją ktoś inny."""
    if os.name == "nt":
        import msvcrt
        while True:
            try:
                _msvcrt_bajt(f, msvcrt.LK_NBLCK)
                return True
            except OSError:
                if not czekaj:
                    return False
                time.sleep(0.1)
    import fcntl
    try:
        fcntl.flock(f, fcntl.LOCK_EX | (0 if czekaj else fcntl.LOCK_NB))
    except BlockingIOError:
        return False
    return True


def odblokuj(f) -> None:
    """Zwalnia blokadę z `zablokuj` (plik zostaje otwarty)."""
    if os.name == "nt":
        import msvcrt
        _msvcrt_bajt(f, msvcrt.LK_UNLCK)
        return
    import fcntl
    fcntl.flock(f, fcntl.LOCK_UN)


def _uzytkownik() -> str:
    """Do nazwy katalogu miejsc renderu: uid na POSIX (jak dotąd), nazwa konta na Windows (tam nie ma uid)."""
    if hasattr(os, "getuid"):
        return str(os.getuid())
    try:
        return getpass.getuser()
    except Exception:  # noqa: BLE001  (bez USERNAME i LOGNAME w środowisku)
        return "uzytkownik"


@contextlib.contextmanager
def miejsce_renderu(co: str = "render", czekaj_s: float = 2.0):
    """Najwyżej JARVO_RENDER_MIEJSCA (domyślnie 2) pełnych renderów naraz na tej maszynie, a kolejny obok trwającego
    rusza tylko przy wolnej pamięci ≥ JARVO_RENDER_WOLNA % (domyślnie 30); pierwszy rusza zawsze. Pomysł i liczby
    z lemo-opuscar (`core/render/slot.mjs`, MIT), u nas blokada pliku miejsca (`zablokuj`: flock, na Windows
    msvcrt), więc padnięty proces zwalnia miejsce sam. Render uruchomiony z renderu (JARVO_RENDER_ZAJETE=1)
    nie zajmuje drugiego miejsca."""
    if os.environ.get("JARVO_RENDER_ZAJETE") == "1":
        yield
        return
    miejsca = max(1, int(os.environ.get("JARVO_RENDER_MIEJSCA") or RENDER_MIEJSCA))
    prog = float(os.environ.get("JARVO_RENDER_WOLNA") or RENDER_WOLNA)
    katalog = Path(os.environ.get("JARVO_RENDER_KATALOG") or Path(tempfile.gettempdir()) / f"jarvo-render-{_uzytkownik()}")
    katalog.mkdir(parents=True, exist_ok=True)
    start, nastepny_komunikat = time.monotonic(), 0.0
    while True:
        moje, zajete = None, 0
        for i in range(miejsca):
            f = open(katalog / f"miejsce{i}", "a+", encoding="utf-8")
            if not zablokuj(f, czekaj=False):
                zajete += 1
                f.close()
                continue
            if moje is None:
                moje = f
            else:
                odblokuj(f)
                f.close()
        if moje is not None and (zajete == 0 or wolna_pamiec()[0] >= prog):
            break
        if moje is not None:
            odblokuj(moje)
            moje.close()
        czekam = time.monotonic() - start
        if czekam >= nastepny_komunikat:
            powod = "wszystkie miejsca zajęte" if moje is None else f"wolna pamięć < {prog:g}% przy trwającym renderze"
            print(f"⏳ {co}: czekam na miejsce renderu ({powod}; najwyżej {miejsca} naraz)", file=sys.stderr, flush=True)
            nastepny_komunikat = czekam + 60
        time.sleep(czekaj_s)
    stare = os.environ.get("JARVO_RENDER_ZAJETE")
    os.environ["JARVO_RENDER_ZAJETE"] = "1"          # podprocesy renderu (ffmpeg, html_wideo z innego skryptu) już w środku
    try:
        moje.seek(0)
        moje.truncate()
        moje.write(f"{os.getpid()} {co}\n")
        moje.flush()
        yield
    finally:
        if stare is None:
            os.environ.pop("JARVO_RENDER_ZAJETE", None)
        else:
            os.environ["JARVO_RENDER_ZAJETE"] = stare
        odblokuj(moje)
        moje.close()


def digest(*items) -> str:
    h = hashlib.sha256()
    for it in items:
        h.update(json.dumps(it, sort_keys=True, ensure_ascii=False, default=str).encode())
        h.update(b"\0")
    return h.hexdigest()[:20]


def file_key(path: Path) -> list:
    st = path.stat()
    return [str(path.resolve()), st.st_size, int(st.st_mtime)]


def skrot_pliku(path: Path | None) -> str | None:
    """SHA-256 treści pliku do klucza cache: podmiana pod tą samą nazwą zmienia klucz, ten sam plik złożony od nowa nie."""
    if path is None:
        return None
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def zapisz_calosc(cel: Path, dane: bytes, prawa: int = 0o666) -> None:
    """Plik jest pod `cel` dopiero w całości: zapis do ukrytego pliku obok i zamiana. Urwany zapis zostawia najwyżej
    `.<nazwa>.….part`, którego nie znajdzie szukanie po nazwie; po błędzie znika i on."""
    tmp = cel.with_name(f".{cel.name}.{uuid.uuid4().hex[:8]}.part")
    try:
        with open(tmp, "xb", opener=lambda p, flagi: os.open(p, flagi, prawa)) as f:
            f.write(dane)
        tmp.replace(cel)
    finally:
        tmp.unlink(missing_ok=True)


def slugify(text: str, limit: int = 48) -> str:
    t = unicodedata.normalize("NFKD", text.replace("ł", "l").replace("Ł", "L"))
    t = "".join(c for c in t if not unicodedata.combining(c)).lower()
    t = re.sub(r"[^a-z0-9]+", "-", t).strip("-")
    return (t[:limit].rstrip("-")) or "film"


# ------------------------------------------------------------------ FFmpeg

class FFError(RuntimeError):
    pass


def need(tool: str) -> str:
    path = shutil.which(tool)
    if not path:
        raise SystemExit(f"Brak {tool} w PATH (instalacja Jarva ma FFmpeg z manifestu, obraz Hermesa w /usr/bin).")
    return path


def run(cmd: list[str], cwd: Path | None = None, quiet: bool = True) -> subprocess.CompletedProcess:
    """Uruchom FFmpeg/ffprobe; przy błędzie pokaż ogon stderr (sam komunikat, bez całego logu). Natywnie z fonts.conf
    Jarva w FONTCONFIG_FILE (env_krojow: zapas libass i drawtext); w obrazie środowisko bez zmian."""
    if cmd and cmd[0] == "ffmpeg":
        cmd = ["ffmpeg", "-nostdin", "-hide_banner", "-loglevel", "error" if quiet else "info", *cmd[1:]]
    res = subprocess.run(cmd, cwd=cwd, capture_output=True, text=True, encoding="utf-8", errors="replace",
                         env=env_krojow())
    if res.returncode != 0:
        lines = (res.stderr or res.stdout or "").strip().splitlines()
        # pierwsza przyczyna bywa na początku (filtr), a na końcu tylko skutki (koder bez danych)
        tail = "\n".join(dict.fromkeys(lines[:6] + lines[-6:]))
        raise FFError(f"{cmd[0]} zakończył się błędem ({res.returncode}):\n{tail}")
    return res


def obrot(v: dict) -> int:
    """Obrót wyświetlania w stopniach: macierz obrotu (ffmpeg 5+, side_data_list) albo stary tag `rotate`.
    Ta sama reguła co `obrot` w hq/plugin/edytor.py."""
    for sd in v.get("side_data_list") or []:
        if sd.get("rotation") is not None:
            try:
                return int(round(float(sd["rotation"]))) % 360
            except (TypeError, ValueError):
                break
    try:
        return int(round(float((v.get("tags") or {}).get("rotate", 0)))) % 360
    except (TypeError, ValueError):
        return 0


def probe(path: Path) -> dict:
    """Parametry pliku. Wymiary wideo tak, jak film się wyświetla: pion z telefonu (poziome klatki + obrót 90°)
    ma width < height, bo ffmpeg obraca klatki przy dekodowaniu. `video.hdr` = rodzaj HDR (np. „HLG” z iPhone'a)
    albo None, `video.sdr` = łańcuch przeliczenia na zwykły obraz (edytor.sdr_filter; "" dla zwykłego filmu)."""
    res = run(["ffprobe", "-v", "error", "-show_entries",
               f"stream=index,codec_type,codec_name,width,height,r_frame_rate,duration,pix_fmt,sample_rate,channels,{ed.PROBE_KOLOR}"
               f":stream_side_data={ed.PROBE_SIDE}:stream_tags=rotate:format=duration,size,format_name",
               "-of", "json", str(path)])
    data = json.loads(res.stdout or "{}")
    streams = data.get("streams", [])
    v = next((s for s in streams if s.get("codec_type") == "video"), None)
    a = next((s for s in streams if s.get("codec_type") == "audio"), None)
    fps = 0.0
    if v and v.get("r_frame_rate") and "/" in v["r_frame_rate"]:
        n, d = v["r_frame_rate"].split("/")
        fps = float(n) / float(d) if float(d) else 0.0
    fmt = data.get("format", {})
    hd = ed.hdr(v) if v and not is_image(Path(path)) else None
    return {
        "duration": float(fmt.get("duration") or 0), "size": int(fmt.get("size") or 0),
        "format_name": fmt.get("format_name", ""),
        "video": v and {"codec": v.get("codec_name"),
                        **dict(zip(("width", "height"), (v.get("height"), v.get("width")) if obrot(v) in (90, 270)
                                   else (v.get("width"), v.get("height")))),
                        "fps": round(fps, 3), "pix_fmt": v.get("pix_fmt"), "duration": float(v.get("duration") or 0),
                        "hdr": hd and hd["rodzaj"], "hdr_uwaga": hd and hd["uwaga"], "sdr": ed.sdr_filter(hd)},
        "audio": a and {"codec": a.get("codec_name"), "sample_rate": int(a.get("sample_rate") or 0),
                        "channels": a.get("channels")},
    }


def duration(path: Path) -> float:
    return probe(path)["duration"]


def cisze_z_logu(log: str) -> list[tuple[float, float | None]]:
    """Log `silencedetect` → [(początek, koniec)], koniec None = cisza do końca nagrania. Cisza od pierwszej klatki bywa
    zapisana z początkiem tuż przed zerem albo w notacji naukowej („-0.000166667”, „2.08333e-05”): to 0."""
    out: list[list[float | None]] = []
    for rodzaj, t in re.findall(r"silence_(start|end): (-?[\d.]+(?:e[+-]?\d+)?)", log):
        if rodzaj == "start":
            out.append([max(0.0, float(t)), None])
        elif out:
            out[-1][1] = float(t)
    return [(a, b) for a, b in out]


def sdr(path: Path) -> str:
    """Łańcuch HDR → zwykły obraz dla filmu (edytor.sdr_filter) albo "" (zwykły film, zdjęcie, brak obrazu).
    Wstawiasz go po skalowaniu do kadru, przed napisami i korekcją koloru; HDR zgłaszamy na stderr."""
    v = probe(path).get("video") or {}
    if v.get("hdr"):
        print(f"HDR ({v['hdr']}): {Path(path).name} przeliczam na zwykły obraz (SDR)"
              + (f"; uwaga: {v['hdr_uwaga']}" if v.get("hdr_uwaga") else ""), file=sys.stderr)
    return v.get("sdr") or ""


# ------------------------------------------------------------------ kroje (docs/NATYWNIE.md M03, I28)
# Natywnie kroje są w instalacji Jarva, nie w systemie: Inter 4.1 (statyczne OTF) i DejaVu 2.37 jako narzędzia
# manifestu (JARVO_FONTY_INTER, JARVO_FONTY_DEJAVU), Noto Sans i Noto Color Emoji jako modele (JARVO_FONTY_NOTO_*).
# ffmpeg dostaje je wprost: napisy ASS przez `fontsdir` (na Windows libass wybiera DirectWrite i kroju „Inter”
# z systemu nie znajdzie), drawtext przez `fontfile`, a fontconfig (zapas libass i drawtext, Chromium na Linuksie)
# przez fonts.conf Jarva w FONTCONFIG_FILE. W obrazie tych zmiennych nie ma: kroje z apt w fontconfig systemu.
ZMIENNE_KROJOW = ("JARVO_FONTY_INTER", "JARVO_FONTY_DEJAVU", "JARVO_FONTY_NOTO_SANS", "JARVO_FONTY_NOTO_EMOJI")


def katalogi_krojow() -> list[Path]:
    """Katalogi krojów instalacji Jarva, które są na dysku (kolejność ZMIENNE_KROJOW); w obrazie pusta lista."""
    out = []
    for zmienna in ZMIENNE_KROJOW:
        k = os.environ.get(zmienna)
        if k and Path(k).is_dir():
            out.append(Path(k))
    return out


def sciezka_filtra(p: Path | str) -> str:
    """Ścieżka jako wartość opcji filtra ffmpeg (drawtext fontfile, ass fontsdir): „/” zamiast „\\”, w apostrofach,
    dwukropek po literze dysku zabezpieczony (`'C\\:/…'`: inaczej „:” rozdziela opcje filtra). Apostrofu w ścieżce
    nie da się tak podać: wtedy ValueError (wołający wybiera wtedy inną drogę albo kopię obok)."""
    s = Path(p).as_posix() if os.name == "nt" else str(p)
    if "'" in s:
        raise ValueError(f"apostrof w ścieżce: {s}")
    return "'" + s.replace(":", "\\:") + "'"


def kroje_napisow() -> Path | None:
    """Katalog krojów dla napisów ASS (`fontsdir`): Inter z instalacji Jarva (styl „Inter” z build_ass), gdy jest
    na dysku z plikami OTF; w obrazie None (fontconfig systemu ma fonts-inter)."""
    k = os.environ.get("JARVO_FONTY_INTER")
    if k and Path(k).is_dir() and any(Path(k).glob("Inter-*.otf")):
        return Path(k)
    return None


def opcja_fontsdir(katalog: Path | None = None) -> str:
    """`:fontsdir=…` filtra `ass` z krojami Jarva (kroje_napisow, gdy `katalog` nie podano) albo "" (obraz, brak
    krojów, apostrof w ścieżce: wtedy libass bierze kroje systemu)."""
    katalog = katalog or kroje_napisow()
    if katalog is None:
        return ""
    try:
        return ":fontsdir=" + sciezka_filtra(katalog)
    except ValueError:
        return ""


def fonts_conf(katalogi: list[Path], cache: Path) -> str:
    """fonts.conf: najpierw kroje Jarva, potem jako zapas kroje systemu (Windows: WINDOWSFONTDIR, macOS: katalogi
    systemu, Linux: konfiguracja systemu, gdy jest), pamięć podręczna fontconfig w cache Wideografa."""
    from xml.sax.saxutils import escape

    def sciezka(p: Path | str) -> str:
        return escape(Path(p).as_posix() if os.name == "nt" else str(p))
    wiersze = ['<?xml version="1.0"?>', '<!DOCTYPE fontconfig SYSTEM "urn:fontconfig:fonts.dtd">',
               "<!-- Jarvo: kroje Wideografa (profiles/jarvo-wideo/scripts/wideo_lib.py, fonts_conf); plik odtwarzany -->",
               "<fontconfig>"]
    wiersze += [f"  <dir>{sciezka(k)}</dir>" for k in katalogi]
    if os.name == "nt":
        wiersze.append("  <dir>WINDOWSFONTDIR</dir>")
    elif sys.platform == "darwin":
        wiersze += [f"  <dir>{d}</dir>" for d in ("/System/Library/Fonts", "/Library/Fonts", "~/Library/Fonts")]
    elif Path("/etc/fonts/fonts.conf").is_file():
        wiersze.append('  <include ignore_missing="yes">/etc/fonts/fonts.conf</include>')
    wiersze += [f"  <cachedir>{sciezka(cache)}</cachedir>", "</fontconfig>", ""]
    return "\n".join(wiersze)


_FONTS_CONF: list[str | None] = []


def plik_fonts_conf() -> str | None:
    """fonts.conf Jarva w cache Wideografa (`fontconfig/fonts.conf`, zapis tylko przy innej treści), raz na proces;
    None, gdy krojów Jarva nie ma (obraz) albo zapis się nie udał."""
    if _FONTS_CONF:
        return _FONTS_CONF[0]
    wynik = None
    katalogi = katalogi_krojow()
    if katalogi:
        cel = cache_dir("fontconfig") / "fonts.conf"
        tresc = fonts_conf(katalogi, cel.parent / "cache")
        try:
            if not cel.is_file() or cel.read_text(encoding="utf-8") != tresc:
                tmp = cel.with_name(f".fonts.conf.{os.getpid()}.tmp")
                tmp.write_text(tresc, encoding="utf-8", newline="\n")
                os.replace(tmp, cel)
            wynik = str(cel)
        except OSError:
            wynik = str(cel) if cel.is_file() else None    # Windows: plik czyta właśnie inny ffmpeg
    _FONTS_CONF.append(wynik)
    return wynik


def env_krojow(env: dict | None = None) -> dict:
    """Kopia środowiska (domyślnie os.environ) z FONTCONFIG_FILE na fonts.conf Jarva, gdy kroje Jarva są, a nikt nie
    ustawił innego pliku; w obrazie bez zmian."""
    env = dict(os.environ if env is None else env)
    if not env.get("FONTCONFIG_FILE"):
        p = plik_fonts_conf()
        if p:
            env["FONTCONFIG_FILE"] = p
    return env


GNIAZDO_MAX = 107       # ścieżka gniazda unix w Linuksie: 108 bajtów sun_path z zerem na końcu
_GNIAZDO_CHROME = "/com.google.Chrome.XXXXXX/SingletonSocket"
_KATALOG_PRZEGLADARKI: list[str] = []


def katalog_przegladarki(env: dict | None = None) -> str | None:
    """Krótki katalog tymczasowy Chrome (jego TMPDIR), jeden na proces, usuwany przy wyjściu: Chrome kładzie gniazdo
    SingletonSocket w TMPDIR/com.google.Chrome.XXXXXX/, a ścieżka gniazda ma w Linuksie najwyżej 107 znaków, więc
    TMPDIR katalogu zadania kanbana jej nie mieści. Najpierw $XDG_RUNTIME_DIR, potem /tmp; TMPDIR się nie liczy.
    Poza POSIX None (bez zmian)."""
    if os.name != "posix":
        return None
    if _KATALOG_PRZEGLADARKI:
        return _KATALOG_PRZEGLADARKI[0]
    env = os.environ if env is None else env
    for baza in (env.get("XDG_RUNTIME_DIR"), "/tmp"):
        if not baza or not os.path.isdir(baza) or not os.access(baza, os.W_OK):
            continue
        if len(os.path.join(baza, "jarvo-chrome-XXXXXXXX")) + len(_GNIAZDO_CHROME) > GNIAZDO_MAX:
            continue
        kat = tempfile.mkdtemp(prefix="jarvo-chrome-", dir=baza)
        atexit.register(shutil.rmtree, kat, True)
        _KATALOG_PRZEGLADARKI.append(kat)
        return kat
    return None


def env_przegladarki(env: dict | None = None) -> dict:
    """Kopia środowiska (domyślnie os.environ) dla Chrome z Playwrighta z TMPDIR na katalog_przegladarki."""
    env = dict(os.environ if env is None else env)
    kat = katalog_przegladarki(env)
    if kat:
        env["TMPDIR"] = kat
    return env


def pliki_krojow(gruby: bool = False) -> list[Path]:
    """Kroje z polskimi znakami do podpisów (Pillow, drawtext), po kolei, bez pobierania: DejaVu z instalacji Jarva
    (JARVO_FONTY_DEJAVU, każdy system), potem DejaVu z obrazu (Linux), Arial Unicode i Arial z katalogu systemu
    (macOS), Segoe UI i Arial z katalogu Fonts (Windows)."""
    jarva = os.environ.get("JARVO_FONTY_DEJAVU")
    pierwsze = ([Path(jarva) / ("DejaVuSans-Bold.ttf" if gruby else "DejaVuSans.ttf")]
                if jarva and Path(jarva).is_dir() else [])
    return [*pierwsze, *_kroje_systemu(gruby)]


def _kroje_systemu(gruby: bool) -> list[Path]:
    if sys.platform == "darwin":
        sup = Path("/System/Library/Fonts/Supplemental")
        return [*([sup / "Arial Bold.ttf"] if gruby else []), Path("/Library/Fonts/Arial Unicode.ttf"),
                sup / "Arial Unicode.ttf", sup / "Arial.ttf"]
    if os.name == "nt":
        fonts = Path(os.environ.get("WINDIR") or "C:/Windows") / "Fonts"
        return [fonts / n for n in (*(("segoeuib.ttf", "arialbd.ttf") if gruby else ()), "segoeui.ttf", "arial.ttf")]
    return [Path(d) / ("DejaVuSans-Bold.ttf" if gruby else "DejaVuSans.ttf")
            for d in ("/usr/share/fonts/truetype/dejavu", "/usr/share/fonts/TTF", "/usr/share/fonts/dejavu")]


def czcionka(rozmiar: int, gruby: bool = False):
    """Krój z polskimi znakami do podpisów na arkuszach (Pillow); `gruby`: pogrubiony, a gdy go brak, zwykły."""
    from PIL import ImageFont
    for p in [*(pliki_krojow(gruby=True) if gruby else []), *pliki_krojow()]:
        if p.exists():
            return ImageFont.truetype(str(p), rozmiar)
    try:
        return ImageFont.load_default(size=rozmiar)
    except TypeError:
        return ImageFont.load_default()


def drawtext_kroj() -> str:
    """`:fontfile='…'` do filtra drawtext: DejaVu z instalacji Jarva na każdym systemie (ffmpeg z paczki bez
    fonts.conf nie znajduje kroju sam), poza Jarvem na Windows i macOS krój systemu. Ścieżka z „/” w apostrofach,
    dwukropek po literze dysku zabezpieczony (`C\\:/…`, sciezka_filtra). W obrazie (Linux bez krojów Jarva) ""
    (krój z fontconfig obrazu, jak dotąd); bez żadnego kroju też "" (drawtext spróbuje sam)."""
    if sys.platform.startswith("linux") and not os.environ.get("JARVO_FONTY_DEJAVU"):
        return ""
    p = next((p for p in pliki_krojow() if p.exists()), None)
    if p is None:
        return ""
    try:
        return ":fontfile=" + sciezka_filtra(p)
    except ValueError:
        return ""


def z_sdr(chain: str, sdr_vf: str) -> str:
    """`chain` + przeliczenie HDR (gdy jest), przecinkiem; pusty łańcuch zostaje pusty."""
    return ",".join(x for x in (chain, sdr_vf) if x)


def stala_klatka(fps: int, sek: float) -> str:
    """Filtr: stały klatkaż `fps` bez gubienia końca filmu o zmiennym klatkażu (VFR). ManimGX zapisuje MP4 VFR,
    a klatkę trzymaną na końcu (`self.wait()`) jako jedną długą: sam `fps=` (i sklejanie concat) kończy film
    na jej początku i gubi ~1 s. tpad dokłada kopie ostatniej klatki; wynik przycina `-t` z długości kontenera."""
    return f"fps={fps},tpad=stop_mode=clone:stop_duration={max(sek, 1.0):.3f}"


IMAGE_EXT = {".jpg", ".jpeg", ".png", ".webp", ".avif", ".bmp"}
VIDEO_EXT = {".mp4", ".mov", ".m4v", ".webm", ".mkv", ".avi", ".gif"}
AUDIO_EXT = {".mp3", ".wav", ".m4a", ".aac", ".flac", ".ogg", ".opus"}


def is_image(path: Path) -> bool:
    return path.suffix.lower() in IMAGE_EXT


# ------------------------------------------------------------------ lektor: Edge TTS z czasem słów, lokalny jarvo-tts

@dataclass
class Word:
    start: float
    end: float
    text: str
    podzial: bool = False      # po tym słowie kończy się grupa napisów (`|` i koniec linii w `film.py narracja`)


@dataclass
class Speech:
    audio: Path
    duration: float
    words: list[Word] = field(default_factory=list)


def _import_edge_tts():
    try:
        import edge_tts  # type: ignore
        return edge_tts
    except ImportError:
        pass
    target = os.environ.get("HERMES_LAZY_INSTALL_TARGET")
    if target and Path(target, "edge_tts").is_dir() and target not in sys.path:
        sys.path.insert(0, target)
        try:
            import edge_tts  # type: ignore
            return edge_tts
        except ImportError:
            pass
    raise SystemExit("Brak pakietu edge-tts. Użyj raz narzędzia text_to_speech (Hermes go doinstaluje) "
                     "albo: pip install edge-tts==7.2.7")


def _ssl_bundle():
    """Proxy firmowe z własnym CA: edge-tts bierze certyfikaty z certifi, więc honorujemy SSL_CERT_FILE."""
    bundle = os.environ.get("SSL_CERT_FILE") or os.environ.get("REQUESTS_CA_BUNDLE")
    if bundle and Path(bundle).is_file():
        try:
            import certifi  # type: ignore
            certifi.where = lambda: bundle  # noqa: E731
        except ImportError:
            pass


def list_voices(locale: str = "pl-PL") -> list[dict]:
    edge_tts = _import_edge_tts()
    _ssl_bundle()
    voices = asyncio.run(edge_tts.list_voices())
    return [v for v in voices if v.get("Locale", "").lower().startswith(locale.lower())]


async def _synth(edge_tts, text: str, voice: str, rate: str, volume: str, pitch: str, out: Path) -> list[Word]:
    comm = edge_tts.Communicate(text, voice, rate=rate, volume=volume, pitch=pitch, boundary="WordBoundary")
    words: list[Word] = []
    with open(out, "wb") as f:
        async for chunk in comm.stream():
            if chunk["type"] == "audio":
                f.write(chunk["data"])
            elif chunk["type"] == "WordBoundary":
                s = chunk["offset"] / 1e7
                words.append(Word(round(s, 3), round(s + chunk["duration"] / 1e7, 3), chunk["text"]))
    return words


def _speed(rate: str) -> float:
    """Tempo Edge („+10%”) → szybkość lokalnego lektora (1.1), w granicach 0.5–2.0."""
    m = re.fullmatch(r"\s*([+-]?\d+(?:\.\d+)?)\s*%\s*", rate or "+0%")
    return max(0.5, min(2.0, 1 + float(m.group(1)) / 100)) if m else 1.0


def _volume(volume: str) -> float:
    m = re.fullmatch(r"\s*([+-]?\d+(?:\.\d+)?)\s*%\s*", volume or "+0%")
    return max(0.0, 1 + float(m.group(1)) / 100) if m else 1.0


def time_script_words(text: str, heard: list[Word], sentences: list[tuple[float, float, str]]) -> list[Word]:
    """Słowa tekstu lektora z czasem: dopasowanie do słów usłyszanych przez Parakeeta (difflib), luki rozłożone
    proporcjonalnie między dopasowanymi sąsiadami, a bez Parakeeta proporcjonalnie w obrębie zdań."""
    import difflib

    toks = text.split()
    base = words_from_lines([(a, b, z) for a, b, z in sentences])
    if len(base) != len(toks):            # zdania rozbite inaczej niż spacje tekstu: jedna linia na całość
        end = sentences[-1][1] if sentences else 0.0
        base = words_from_lines([(0.0, end, text)]) if toks else []
    if not heard:
        return [Word(w.start, w.end, t) for w, t in zip(base, toks)]
    times: list[tuple[float, float] | None] = [None] * len(toks)
    sm = difflib.SequenceMatcher(None, [_norm(t) for t in toks], [_norm(w.text) for w in heard], autojunk=False)
    for blk in sm.get_matching_blocks():
        for k in range(blk.size):
            h = heard[blk.b + k]
            times[blk.a + k] = (h.start, h.end)
    i = 0
    while i < len(toks):
        if times[i] is not None:
            i += 1
            continue
        j = i
        while j < len(toks) and times[j] is None:
            j += 1
        a = times[i - 1][1] if i > 0 else (base[i].start if base else 0.0)
        b = times[j][0] if j < len(toks) else (base[j - 1].end if base else a)
        if b - a < 0.08 * (j - i):        # brak miejsca między sąsiadami: czasy z podziału na zdania
            for k in range(i, j):
                times[k] = (base[k].start, base[k].end) if base else (a, a)
        else:
            run = words_from_lines([(a, b, " ".join(toks[i:j]))])
            for k, w in zip(range(i, j), run):
                times[k] = (w.start, w.end)
        i = j
    return [Word(round(a, 3), round(b, 3), t) for (a, b), t in zip(times, toks)]


def _heard_per_item(wavs: list[Path], tmp: Path) -> list[list[Word]]:
    """Słowa usłyszane przez Parakeeta w każdym nagraniu. Wszystkie WAV-y sklejone w jeden plik z 0,6 s ciszy
    między nimi: model ładuje się raz (narracja to kilkadziesiąt zdań), a słowa wracają do nagrań po czasie.
    Brak jarvo-stt albo błąd → puste listy (czasy z podziału na zdania)."""
    import wave

    gap, spans, frames, params = 0.6, [], [], None
    t = 0.0
    for w in wavs:
        with wave.open(str(w), "rb") as r:
            params = params or r.getparams()
            data = r.readframes(r.getnframes())
            dur = r.getnframes() / r.getframerate()
        if frames:
            frames.append(b"\0" * (int(gap * params.framerate) * params.sampwidth * params.nchannels))
            t += gap
        frames.append(data)
        spans.append((t, t + dur))
        t += dur
    if not frames:
        return [[] for _ in wavs]
    joined = tmp / "razem.wav"
    with wave.open(str(joined), "wb") as out:
        out.setparams(params)
        out.writeframes(b"".join(frames))
    try:
        heard = transcribe_words(joined)
    except SystemExit:
        return [[] for _ in wavs]
    per: list[list[Word]] = [[] for _ in wavs]
    for h in heard:
        mid = (h.start + h.end) / 2
        for k, (a, b) in enumerate(spans):
            if a - gap / 2 <= mid < b + gap / 2:
                per[k].append(Word(round(max(0.0, h.start - a), 3), round(min(b - a, max(0.0, h.end - a)), 3), h.text))
                break
    return per


def _speak_local(todo: list[tuple]) -> None:
    """Lektor lokalny: jedno wywołanie jarvo-tts na wszystkie teksty (model ładuje się raz), WAV → MP3,
    czasy słów z jednego przebiegu Parakeeta (bez niego, np. bez sieci przy pierwszym użyciu: z podziału na zdania)."""
    tts = os.environ.get("JARVO_TTS_BIN") or ""
    if not tts or not os.path.exists(tts):
        tts = shutil.which("jarvo-tts") or ""
    if not tts:
        raise SystemExit("Brak jarvo-tts (<program>/bin-floty): głosy lokalne działają tylko w instalacji Jarva.")
    with tempfile.TemporaryDirectory(prefix="jarvo-tts-") as tmpd:
        tmp = Path(tmpd)
        jobs = [{"tekst": it["text"], "wyjscie": str(tmp / f"{n}.wav"), "szybkosc": _speed(it.get("rate", "+0%")),
                 "glos": it.get("voice")} for n, (_, it, _, _, _) in enumerate(todo)]
        plan = tmp / "zadania.json"
        plan.write_text(json.dumps(jobs, ensure_ascii=False), encoding="utf-8")
        res = subprocess.run([tts, "--wsad", str(plan)], capture_output=True, text=True, encoding="utf-8", errors="replace")
        if res.returncode != 0:
            tail = "\n".join((res.stderr or res.stdout or "").strip().splitlines()[-6:])
            raise SystemExit(f"Lektor lokalny (jarvo-tts) nie powiódł się:\n{tail}")
        done = json.loads(res.stdout)
        heard = _heard_per_item([Path(j["wyjscie"]) for j in jobs], tmp)
        for (_, it, mp3, meta, out_set), job, r, h in zip(todo, jobs, done, heard):
            tmp_mp3 = mp3.with_suffix(".part.mp3")
            run(["ffmpeg", "-y", "-i", job["wyjscie"], "-af", f"volume={_volume(it.get('volume', '+0%')):.3f}",
                 "-ar", "24000", "-ac", "1", "-c:a", "libmp3lame", "-b:a", "128k", str(tmp_mp3)])
            tmp_mp3.replace(mp3)
            words = time_script_words(bez_klamer(it["text"]), h, [(a, b, bez_klamer(z)) for a, b, z in r["zdania"]])
            dur = duration(mp3)
            meta.write_text(json.dumps({"duration": dur, "words": [w.__dict__ for w in words], "text": it["text"],
                                        "voice": it.get("voice"), "czasy": "parakeet" if h else "zdania"},
                                       ensure_ascii=False), encoding="utf-8")
            out_set(Speech(mp3, dur, words))


def speak_many(items: list[dict], concurrency: int = 4) -> list[Speech]:
    """Lektor dla wielu tekstów naraz; wynik w cache (ten sam tekst i głos = zero zapytań).
    Głosy lokalne z LOCAL_VOICES (jarvo-tts: domyślny polski `pl-PL-Matcha-Meski`, `pl-PL-Matcha-Damski`,
    angielski `en-US-Paradee`) albo Edge TTS (sieć, czasy słów z usługi). Polski lektor lokalny bez jarvo-tts albo
    z błędem → zapas Edge (EDGE_FALLBACK) z ostrzeżeniem; wynik zapasu trafia do cache pod głosem Edge."""
    out: list[Speech | None] = [None] * len(items)
    todo, local = [], []
    for i, it in enumerate(items):
        it = {**it, "voice": it.get("voice") or DEFAULT_VOICE}
        key = digest("tts-v1", it["text"], it["voice"], it.get("rate", "+0%"),
                     it.get("volume", "+0%"), it.get("pitch", "+0Hz"))
        mp3 = cache_dir("lektor") / f"{key}.mp3"
        meta = mp3.with_suffix(".json")
        if mp3.exists() and meta.exists() and mp3.stat().st_size > 0:
            m = json.loads(meta.read_text(encoding="utf-8"))
            out[i] = Speech(mp3, m["duration"], [Word(**w) for w in m["words"]])
        elif it["voice"] in LOCAL_VOICES:
            local.append((i, it, mp3, meta, lambda s, i=i: out.__setitem__(i, s)))
        else:
            todo.append((i, it, mp3, meta))
    if local:
        try:
            _speak_local(local)
        except SystemExit as exc:
            if any(it.get("voice") not in EDGE_FALLBACK for _, it, *_ in local):
                raise
            print(f"Uwaga: lektor lokalny nie zadziałał ({str(exc).strip().splitlines()[0]}); zapas: Edge TTS "
                  f"{', '.join(sorted({EDGE_FALLBACK[it['voice']] for _, it, *_ in local}))}.", file=sys.stderr)
            for i, it, *_ in local:
                zapas = {**it, "voice": EDGE_FALLBACK[it["voice"]]}
                key = digest("tts-v1", zapas["text"], zapas["voice"], zapas.get("rate", "+0%"),
                             zapas.get("volume", "+0%"), zapas.get("pitch", "+0Hz"))
                mp3 = cache_dir("lektor") / f"{key}.mp3"
                meta = mp3.with_suffix(".json")
                if mp3.exists() and meta.exists() and mp3.stat().st_size > 0:
                    m = json.loads(meta.read_text(encoding="utf-8"))
                    out[i] = Speech(mp3, m["duration"], [Word(**w) for w in m["words"]])
                else:
                    todo.append((i, zapas, mp3, meta))
    if todo:
        edge_tts = _import_edge_tts()
        _ssl_bundle()

        async def worker(sem, i, it, mp3, meta):
            async with sem:
                tmp = mp3.with_suffix(".part")
                for attempt in range(3):
                    try:
                        words = await _synth(edge_tts, bez_klamer(it["text"]), it.get("voice", DEFAULT_VOICE),
                                             it.get("rate", "+0%"),
                                             it.get("volume", "+0%"), it.get("pitch", "+0Hz"), tmp)
                        break
                    except Exception as exc:  # noqa: BLE001  (sieć: krótka ponowna próba)
                        if attempt == 2:
                            raise SystemExit(f"Lektor (Edge TTS) nie odpowiedział: {exc}")
                        await asyncio.sleep(1.5 * (attempt + 1))
                tmp.replace(mp3)
                dur = duration(mp3)
                meta.write_text(json.dumps({"duration": dur, "words": [w.__dict__ for w in words], "text": it["text"],
                                            "voice": it.get("voice", DEFAULT_VOICE)}, ensure_ascii=False), encoding="utf-8")
                out[i] = Speech(mp3, dur, words)

        async def main():
            sem = asyncio.Semaphore(concurrency)
            await asyncio.gather(*(worker(sem, *t) for t in todo))

        asyncio.run(main())
    return [s for s in out if s is not None]


# ------------------------------------------------------------------ napisy

def _norm(tok: str) -> str:
    return re.sub(r"[^\w]", "", tok.lower())


# skróty z kropką, po których zdanie trwa dalej: przed nazwą albo liczbą („ul. Długa”, „godz. 10”, „Mr. Smith”)
# i takie, które skracają tylko przed liczbą („ok. 40”), a poza tym bywają końcem zdania („Jest ok. Jedziemy.”)
SKROTY_PRZED_NAZWA = frozenset("ul al pl os św dr prof mgr inż hab ks gen im np m.in tj tzw wg pt nr str godz tel art ust "
                               "mr mrs ms st vs e.g i.e fig".split())
SKROTY_PRZED_LICZBA = frozenset("ok min maks max no".split())


def koniec_zdania(toks: list[str], i: int) -> bool:
    """Czy na `toks[i]` kończy się zdanie: kropka, ?, ! albo …, a dalej koniec tekstu albo słowo nie od małej litery;
    kropka skrótu zdania nie kończy."""
    m = re.search(r"([.!?…])[\"'”»)\]]*$", toks[i])
    if not m or i + 1 >= len(toks):
        return bool(m)
    dalej = toks[i + 1][:1]
    if dalej.islower() or m[1] != ".":
        return not dalej.islower()
    slowo = toks[i].strip("\"'„”«»()[].").lower()
    return slowo not in SKROTY_PRZED_NAZWA and not (dalej.isdigit() and slowo in SKROTY_PRZED_LICZBA)


def konce_zdan(words: list[Word]) -> list[Word]:
    """Słowa transkrypcji (z interpunkcją) → te same słowa z podziałem napisu na końcu każdego zdania."""
    toks = [w.text for w in words]
    return [Word(w.start, w.end, w.text, w.podzial or koniec_zdania(toks, i)) for i, w in enumerate(words)]


def _slowo_w_tekscie(n: str, toks: list[str], j: int) -> tuple[int, int] | None:
    """Miejsce słowa lektora (`n` z _norm) w tekście od `j`: (pierwsze, za ostatnim). Edge TTS podaje czasem kilka słów
    tekstu jako jedno („5 zł”), więc słowo może objąć kilka kolejnych."""
    for k in range(j, min(j + 4, len(toks))):
        razem = _norm(toks[k])
        m = k + 1
        while razem and razem != n and n.startswith(razem) and m < len(toks):
            razem += _norm(toks[m])
            m += 1
        if razem and razem == n:
            return k, m
    return None


def align_display(words: list[Word], text: str) -> list[Word]:
    """Słowa z lektora → słowa do napisów w pisowni oryginału (z ? i !, bez przecinków i kropek, bez {klamer}).
    Koniec zdania w tekście (koniec_zdania) zostaje podziałem napisu."""
    toks = bez_klamer(text).split()
    j, out = 0, []
    for w in words:
        disp, zdanie = w.text, False
        miejsce = _slowo_w_tekscie(_norm(w.text), toks, j)
        if miejsce:
            k, j = miejsce
            disp, zdanie = " ".join(toks[k:j]), koniec_zdania(toks, j - 1)
        disp = disp.strip("\"'„”«»()[]").rstrip(",.;:…")
        out.append(Word(w.start, w.end, disp or w.text, w.podzial or zdanie))
    return out


def hex_to_ass(color: str, alpha: int = 0) -> str:
    c = color.lstrip("#")
    if len(c) == 3:
        c = "".join(ch * 2 for ch in c)
    if not re.fullmatch(r"[0-9a-fA-F]{6}", c):
        raise SystemExit(f"Kolor {color!r}: podaj #RRGGBB")
    r, g, b = c[0:2], c[2:4], c[4:6]
    return f"&H{alpha:02X}{b}{g}{r}".upper()


def ass_time(t: float) -> str:
    cs = max(0, int(round(t * 100)))
    h, cs = divmod(cs, 360000)
    m, cs = divmod(cs, 6000)
    s, cs = divmod(cs, 100)
    return f"{h}:{m:02d}:{s:02d}.{cs:02d}"


def ass_escape(text: str) -> str:
    return text.replace("\\", "/").replace("{", "(").replace("}", ")").replace("\n", "\\N")


@dataclass
class SubStyle:
    styl: str = "karaoke"          # karaoke | zwykle | brak
    font: str = "Inter"
    kolor: str = "#FFFFFF"
    akcent: str = "#FFD400"
    obrys: str = "#000000"
    pozycja: str = "dol"           # dol | srodek | gora
    wielkie: bool = True
    rozmiar: float = 1.0           # mnożnik wielkości

    @classmethod
    def from_dict(cls, d: dict | None) -> "SubStyle":
        d = dict(d or {})
        known = {k: d[k] for k in cls.__dataclass_fields__ if k in d}
        return cls(**known)


# Strefy interfejsu w kadrze 9:16: (góra, dół, lewo, prawo) jako ułamki kadru, przegląd 2026: TikTok 130/484/44/140 px,
# Shorts 180/390/60/120 px na 1080×1920, Reels wg zalecenia Meta 14% / 35% / 6%. Te same liczby: ED_STREFY w edytorze HQ.
STREFY_UI = {"tiktok": (0.068, 0.252, 0.041, 0.13), "reels": (0.14, 0.35, 0.06, 0.06), "shorts": (0.094, 0.203, 0.056, 0.111)}
# nazwy platform skryptów (qa_wideo --platforma, pomiar) → zestaw stref; bez platformy albo inna: TikTok (jak w edytorze)
STREFY_PLATFORMY = {"ig-reel": "reels", "fb-reel": "reels", "ig-story": "reels", "yt-short": "shorts", "yt-shorts": "shorts"}


def strefy_ui(w: int, h: int, platforma: str | None = None) -> list[tuple[str, tuple[float, float, float, float]]]:
    """Prostokąty (nazwa, (x0, y0, x1, y1)) zasłaniane przez interfejs platformy; tylko kadr pionowy jak 9:16 (nie 4:5)."""
    if w / h > 0.65:
        return []
    p = STREFY_PLATFORMY.get(platforma or "", platforma or "")
    t, b, l, r = STREFY_UI.get(p, STREFY_UI["tiktok"])
    y0, y1 = h * t, h * (1 - b)
    return [("góra (zakładki, nazwa konta)", (0, 0, w, y0)), ("dół (opis, konto, dźwięk)", (0, y1, w, h)),
            ("lewy margines", (0, y0, w * l, y1)), ("prawy pasek przycisków", (w * (1 - r), y0, w, y1))]


NAPIS_ODSTEP = 0.01     # dolna krawędź napisu tyle wysokości kadru nad strefą interfejsu
NAPIS_ZAPAS_BOK = 0.02  # tyle szerokości kadru między najszerszym napisem a bocznym pasem interfejsu (22 px na 1080)


def napisy_w_pionie(w: int, h: int, platforma: str | None = None, kroj: float = 58) -> dict:
    """Napisy lektora w kadrze pionowym 9:16 nad strefą interfejsu, jedno źródło dla `ciecie.py projekt` i
    `napisy.py --wypal`: bez platformy najciaśniejsza strefa z STREFY_UI (dół Reels 35%, boki: pasek przycisków
    TikToka), z platformą jej strefa. Zwraca granicę dolnej strefy (px), najniższy piksel napisu (`dol`, px), środek
    dwóch wierszy napisu edytora o kroju `kroj` px na 1080 (`y`, 0–1) i szerokość (`maxw`); w innym kadrze {}."""
    if not strefy_ui(w, h):
        return {}
    zestaw = ([STREFY_UI.get(STREFY_PLATFORMY.get(platforma, platforma), STREFY_UI["tiktok"])] if platforma
              else list(STREFY_UI.values()))
    granica = h * (1 - max(z[1] for z in zestaw))
    dol = int(granica - h * NAPIS_ODSTEP)
    pol = 1.28 * kroj * min(w, h) / 1080        # pół wysokości dwóch wierszy z obrysem (wiersz 1,18 kroju, 44-napisy.js)
    return {"granica": round(granica), "dol": dol, "y": int((dol - pol) / h * 100) / 100,
            "maxw": round(1 - 2 * (max(max(z[2], z[3]) for z in zestaw) + NAPIS_ZAPAS_BOK), 2)}

def safe_margins(w: int, h: int) -> dict:
    """Marginesy napisów poza strefami interfejsu platform (9:16: nad opisem TikToka, szerszy margines przycisków)."""
    if h > w:   # prawy margines szerszy: pasek przycisków (serce, komentarze, udostępnij)
        return {"dol": even(h * 0.26), "srodek": 0, "gora": even(h * 0.14), "l": even(w * 0.08), "r": even(w * 0.16)}
    return {"dol": even(h * 0.08), "srodek": 0, "gora": even(h * 0.08), "l": even(w * 0.06), "r": even(w * 0.06)}


# Pas napisów lektora: część kadru, którą zakryją napisy. Edytor HQ i projekt.py: środek napisu y 0,84 (w pionie
# 0,68), krój 58 px na 1080, wiersz 1,18, do dwóch wierszy; napisy ASS (build_ass): dół z safe_margins, krój 0,058
# (pion 0,074) krótszego boku, do dwóch wierszy. Ułamki kadru (x0, y0, x1, y1) z zapasem na obrys;
# tests/test_pomiar.py pilnuje zgodności z obiema drogami napisów.
PAS_NAPISOW = {"pion": (0.075, 1220 / 1920, 0.875, 1440 / 1920), "poziom": (0.055, 830 / 1080, 0.945, 1005 / 1080)}


def pas_napisow(w: int, h: int) -> tuple[float, float, float, float]:
    """Prostokąt pasa napisów lektora w px kadru w×h."""
    x0, y0, x1, y1 = PAS_NAPISOW["pion" if h > w else "poziom"]
    return (w * x0, h * y0, w * x1, h * y1)


def margines_napisow(w: int, h: int) -> int:
    """Dolny margines treści (`safe.bottom` gramatyk), przy którym nic nie wchodzi w pas napisów."""
    return int(-(-(h - pas_napisow(w, h)[1] - 1e-6) // 1))


def build_ass(w: int, h: int, words: list[Word], style: SubStyle, titles: list[tuple[float, float, str]] | None = None,
              dol_px: float | None = None, fps: float = 24.0, ciecia: list[float] | tuple = ()) -> str:
    """Plik ASS: napisy z czasu słów (karaoke = aktywne słowo w kolorze akcentu) + teksty ekranowe scen. Podział
    i czas napisów z ed.lines_from_words (zasady Netflix, cięcia ujęć `ciecia`): zwykłe do dwóch linii, karaoke
    w jednej; znaków w linii tyle, ile mieści pas napisów tym krojem (najwyżej NAPIS_ZNAKI, w pionie
    NAPIS_ZNAKI_PION). `dol_px`: najniższy piksel napisu na dole z obrysem i cieniem (napisy_w_pionie), zamiast
    marginesu z safe_margins."""
    portrait = h > w
    size = even(min(w, h) * (0.074 if portrait else 0.058) * style.rozmiar)
    outline = max(2, round(size * 0.075))
    m = safe_margins(w, h)
    if dol_px is not None:
        m["dol"] = int(-(-(h - dol_px) // 1)) + outline + max(1, outline // 2)
    align = {"dol": 2, "srodek": 5, "gora": 8}.get(style.pozycja, 2)
    margin_v = m.get(style.pozycja, m["dol"])
    prim, acc, out = hex_to_ass(style.kolor), hex_to_ass(style.akcent), hex_to_ass(style.obrys)
    tsize = even(size * 1.25)
    head = [
        "[Script Info]", "ScriptType: v4.00+", f"PlayResX: {w}", f"PlayResY: {h}", "WrapStyle: 0",
        "ScaledBorderAndShadow: yes", "YCbCr Matrix: TV.709", "",
        "[V4+ Styles]",
        "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, "
        "Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding",
        f"Style: Napisy,{style.font},{size},{prim},{acc},{out},&H64000000,-1,0,0,0,100,100,0,0,1,{outline},{max(1, outline // 2)},"
        f"{align},{m['l']},{m['r']},{margin_v},1",
        f"Style: Tytul,{style.font},{tsize},{prim},{acc},&H00000000,&H78000000,-1,0,0,0,100,100,0,0,3,{even(tsize * 0.22)},0,"
        f"8,{m['l']},{m['r']},{m['gora']},1",
        "", "[Events]", "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text",
    ]
    ev: list[str] = []
    for a, b, text in titles or []:
        t = ass_escape(text.upper() if style.wielkie else text)
        fade = "{\\fad(0,120)}" if a <= 0.01 else "{\\fad(120,120)}"   # od pierwszej klatki (miniatura, hook)
        ev.append(f"Dialogue: 1,{ass_time(a)},{ass_time(b)},Tytul,,0,0,0,,{fade}{t}")
    if style.styl != "brak" and words:
        karaoke = style.styl == "karaoke"
        # Inter Bold: ok. 0,6 em na znak WIELKIMI literami i 0,5 em małymi (ze spacjami), z zapasem
        znaki = int((w - m["l"] - m["r"]) / (size * (0.62 if style.wielkie else 0.52)))
        znaki = max(8, min(ed.NAPIS_ZNAKI_PION if portrait else ed.NAPIS_ZNAKI, znaki))
        linie = ed.lines_from_words([(x.start, x.end, x.text.upper() if style.wielkie else x.text, x.podzial) for x in words],
                                    max_chars=znaki, max_lines=1 if karaoke else 2, fps=fps, ciecia=ciecia)
        for ln in linie:
            if not karaoke:
                ev.append(f"Dialogue: 0,{ass_time(ln['start'])},{ass_time(ln['end'])},Napisy,,0,0,0,,{ass_escape(ln['text'])}")
                continue
            ws = ln["words"]                   # karaoke: zdarzenie na każde aktywne słowo, razem cały czas napisu
            for wi in range(len(ws)):
                # najwyżej do końca napisu: napis bywa krótszy od mowy (przerwa 2 klatek przed następnym, cięcie),
                # a zdarzenie za nim stałoby na ekranie razem z następnym napisem
                a = min(ln["end"], ln["start"] + (ws[wi][0] if wi else 0.0))
                b = min(ln["end"], ln["start"] + ws[wi + 1][0]) if wi + 1 < len(ws) else ln["end"]
                if b <= a:
                    continue
                parts = [f"{{\\c{acc}\\fscx108\\fscy108}}{ass_escape(x[2])}{{\\c{prim}\\fscx100\\fscy100}}" if k == wi
                         else ass_escape(x[2]) for k, x in enumerate(ws)]
                ev.append(f"Dialogue: 0,{ass_time(a)},{ass_time(b)},Napisy,,0,0,0,,{' '.join(parts)}")
    return "\n".join(head + ev) + "\n"


def build_srt(words: list[Word], fps: float = 24.0, ciecia: list[float] | tuple = ()) -> str:
    """SRT do wgrania na platformę (napisy „miękkie”) i do korekty przez człowieka: zasady Netflix z
    ed.lines_from_words (42 znaki, 2 linie, 17 znaków/s, cięcia ujęć `ciecia`), podział z lektora zostaje granicą."""
    return ed.to_srt(ed.lines_from_words([(w.start, w.end, w.text, w.podzial) for w in words], fps=fps, ciecia=ciecia))


def parse_srt(text: str) -> list[tuple[float, float, str]]:
    def t(s: str) -> float:
        hh, mm, rest = s.strip().replace(".", ",").split(":")
        ss, ms = rest.split(",")
        return int(hh) * 3600 + int(mm) * 60 + int(ss) + int(ms) / 1000

    out = []
    for block in re.split(r"\n\s*\n", text.strip()):
        rows = [r for r in block.strip().splitlines() if r.strip()]
        if len(rows) >= 2 and "-->" in rows[1]:
            a, b = rows[1].split("-->")
            out.append((t(a), t(b), " ".join(rows[2:]).strip()))
        elif rows and "-->" in rows[0]:
            a, b = rows[0].split("-->")
            out.append((t(a), t(b), " ".join(rows[1:]).strip()))
    return out


def words_from_lines(lines: list[tuple[float, float, str]]) -> list[Word]:
    """Linie SRT → słowa z czasem rozłożonym proporcjonalnie do długości (gdy brak czasów słów)."""
    out: list[Word] = []
    for a, b, text in lines:
        toks = text.split()
        if not toks:
            continue
        total = sum(len(t) + 1 for t in toks)
        t0 = a
        for tok in toks:
            dt = (b - a) * (len(tok) + 1) / total
            out.append(Word(round(t0, 3), round(t0 + dt, 3), tok))
            t0 += dt
    return out


def transcribe_words(media: Path) -> list[Word]:
    """Słowa z czasem z nagrania: Parakeet przez jarvo-stt (SRT z jednym słowem na linię)."""
    stt = os.environ.get("JARVO_STT_BIN") or ""
    if not stt or not os.path.exists(stt):
        stt = shutil.which("jarvo-stt") or ""
    if not stt:
        raise SystemExit("Brak jarvo-stt (<program>/bin-floty).")
    tmp = cache_dir("transkrypcje") / f"{digest('stt-v2', skrot_pliku(media))}.srt"
    if not tmp.exists():
        with tempfile.TemporaryDirectory(dir=tmp.parent) as roboczy:
            part = Path(roboczy) / tmp.name
            res = subprocess.run([stt, str(media), "--srt", str(part), "--max-chars", "1"], capture_output=True, text=True,
                                 encoding="utf-8", errors="replace")
            if res.returncode != 0 or not part.exists():
                tail = "\n".join((res.stderr or res.stdout or "").strip().splitlines()[-6:])
                raise SystemExit(f"Transkrypcja (jarvo-stt) nie powiodła się:\n{tail}")
            part.replace(tmp)
    return [Word(a, b, w) for a, b, w in parse_srt(tmp.read_text(encoding="utf-8"))]


def write_json(path: Path, data) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(data, ensure_ascii=False, indent=1, default=str), encoding="utf-8")


def dopisz_kontrole(plik: Path, klucz: str, wynik) -> None:
    """kontrola.json obok filmu: wynik jednego narzędzia pod jego kluczem (`ciecie`, `qa`), reszta pliku zostaje."""
    plik = Path(plik)
    d = json.loads(plik.read_text(encoding="utf-8")) if plik.is_file() else {}
    d[klucz] = wynik
    write_json(plik, d)


def tylko_dla_wlasciciela(plik: Path) -> None:
    """Plik z sekretem (np. token Openverse) tylko dla właściciela: chmod 600 na POSIX, jak dotąd. Na Windows chmod
    niczego nie chroni, więc ACL bez dziedziczenia z pełnym dostępem tylko dla bieżącego konta (icacls, część systemu);
    nieudana zmiana ACL nie przerywa pracy (plik i tak leży w profilu użytkownika)."""
    if os.name != "nt":
        Path(plik).chmod(0o600)
        return
    icacls = shutil.which("icacls") or str(Path(os.environ.get("SystemRoot") or "C:/Windows") / "System32" / "icacls.exe")
    try:
        subprocess.run([icacls, str(plik), "/inheritance:r", "/grant:r", f"{_uzytkownik()}:F"], capture_output=True,
                       creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
    except OSError:
        pass


# ------------------------------------------------------------------ fakty do filmu (brief Sherlocka: fakty.json)

# 3,5 · 12 480 · 12.480 · 2024 · 0.75 · 3,5 mln; spacja albo kropka co trzy cyfry = tysiące, przecinek = ułamek
_LICZBA = re.compile(r"(?<![\w,.])(\d{1,3}(?:[   ]\d{3})+|\d{1,3}(?:\.\d{3})+(?![.,]?\d)|\d+)((?:[,.]\d+)?)(?![\d])"
                     r"(?:\s*(tys\.?|tysięcy|tysiące|mln|milion\w*|mld|miliard\w*|thousand|million|billion|k|M|B)\b)?")
_MNOZNIKI = {"tys": 1e3, "tysięcy": 1e3, "tysiące": 1e3, "thousand": 1e3, "k": 1e3, "mln": 1e6, "million": 1e6, "M": 1e6,
             "mld": 1e9, "billion": 1e9, "B": 1e9}
LICZBY_STRUKTURALNE = {0.0, 1.0, 2.0, 3.0}      # „trzy kroki”, „dwa razy”: wyliczenie, nie fakt do źródła


def _mnoznik(slowo: str | None) -> float:
    s = (slowo or "").rstrip(".")
    return _MNOZNIKI.get(s) or (1e6 if s.startswith("milion") else 1e9 if s.startswith("miliard") else 1.0)


def liczby_w_tekscie(tekst: str) -> list[tuple[str, set[float]]]:
    """Liczby zapisane cyframi: [(zapis, możliwe wartości)]. „3,5 mln” → {3.5, 3 500 000}, więc fakt „3,5 mln”
    pokrywa i „3,5 mln”, i „3 500 000” na ekranie; „1,234” dostaje też 1234 (zapis angielski). Ten sam zapis
    rozumie `fakty.py` Sherlocka."""
    out = []
    for m in _LICZBA.finditer(tekst or ""):
        calosc = re.sub(r"[   .]", "", m.group(1))
        ulamek = m.group(2) or ""
        wartosci = {float(calosc + ulamek.replace(",", "."))}
        if re.fullmatch(r"[,.]\d{3}", ulamek):
            wartosci.add(float(calosc + ulamek[1:]))
        k = _mnoznik(m.group(3))
        if k != 1.0:
            wartosci |= {v * k for v in wartosci}
        out.append((m.group(0).strip(), wartosci))
    return out


POLA_BEZ_FAKTOW = {"zrodla", "id", "tier", "wiarygodnosc"}     # numery źródeł i ocena to nie liczby faktów


def _napisy_w(obj) -> list[str]:
    if isinstance(obj, str):
        return [obj]
    if isinstance(obj, dict):
        return [s for k, v in obj.items() if k not in POLA_BEZ_FAKTOW for s in _napisy_w(v)]
    if isinstance(obj, list):
        return [s for v in obj for s in _napisy_w(v)]
    return [str(obj)] if isinstance(obj, (int, float)) and not isinstance(obj, bool) else []


def liczby_faktow(fakty: dict) -> tuple[set[float], set[float]]:
    """fakty.json → (liczby ze źródłem, liczby tylko z listy niepewnych). Ze źródłem = każda liczba w faktach,
    ich przeliczeniach na odczuwalną skalę, przypadkach i datach; `niepewne` nie trafia ani do lektora, ani na ekran.
    Numery źródeł ([3]) to nie liczby faktów: pola `zrodla`, `id` i ocena wiarygodności są pomijane."""
    def zbierz(obj) -> set[float]:
        return {v for s in _napisy_w(obj) for _, vs in liczby_w_tekscie(s) for v in vs}
    pewne = zbierz({k: v for k, v in fakty.items() if k != "niepewne"})
    return pewne, zbierz(fakty.get("niepewne") or []) - pewne


def sprawdz_liczby(tekst: str, pewne: set[float], niepewne: set[float]) -> list[tuple[str, str]]:
    """Liczby z tekstu bez pokrycia w faktach: [(zapis, 'brak' | 'niepewna')]; liczby 0–3 pomijamy (wyliczenia)."""
    out = []
    for zapis, vs in liczby_w_tekscie(tekst):
        if vs & LICZBY_STRUKTURALNE or any(abs(v - p) <= 1e-9 * max(1.0, abs(p)) for v in vs for p in pewne):
            continue
        out.append((zapis, "niepewna" if vs & niepewne else "brak"))
    return out


def znajdz_fakty(*katalogi: Path) -> Path | None:
    """fakty.json obok strony albo pliku narracji, albo katalog wyżej (out/wideo/src/)."""
    for k in katalogi:
        for d in (k, k.parent):
            if (d / "fakty.json").is_file():
                return d / "fakty.json"
    return None
