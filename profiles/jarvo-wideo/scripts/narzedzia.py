#!/usr/bin/env python3
"""Narzędzia „wideo z kodu”: sprawdzenie i instalacja raz, we wspólnym katalogu.

    python3 narzedzia.py sprawdz                 # co jest gotowe, czego brak (JSON)
    python3 narzedzia.py instaluj [motion|lemo|anidoodle|animacja|remotion|shotcraft|html|lottie|mg|mgaudio|earshot|huashu|silnikjava|wszystko]
    python3 narzedzia.py env <narzedzie>         # zmienne środowiska do wklejenia: eval "$(python3 narzedzia.py env motion)"
    python3 narzedzia.py uruchom <narzedzie> -- <polecenie> [argumenty]   # to samo bez eval (każda powłoka i system)
    python3 narzedzia.py link <katalog>          # <katalog>/node_modules → wspólne (skrypty .mjs nie czytają NODE_PATH)
    python3 narzedzia.py kroje <katalog>         # brakujące kroje z <katalog>/fonts.css: google/fonts (OFL) + polskie znaki

Narzędzia: motion (motion-broll), lemo (lemo-opuscar), anidoodle, remotion (skill remotion-best-practices, iart),
shotcraft (video-shotcraft na Remotion), html (html_wideo.py: animacja HTML → klatki / MP4; pixel2motion, iart,
bang-motion), lottie (oficjalny player Skottie do text-to-lottie + eksport przez html_wideo.py lottie),
mg (mg-styles-15: kod 15 filmów-wzorów stylów motion design, notatki stylów, okładki, tekstury, kroje wzorów),
mgaudio (dodatek: muzyka i efekty pisane kodem z mg-styles-15 dla muzyka.py; własny venv ok. 390 MB i sample 56 MB),
earshot (efekty dźwiękowe liczone kodem na CPU dla projekt.py efekt i edytora HQ; klon ok. 45 MB, własny venv ok. 430 MB),
huashu (huashu-art-motion: silnik kanwy 2D z 35 stylami malarskimi i 8 gramatykami explainera, ok. 45 MB z gitem;
podawany stronom pod /_lib/huashu/, polska nakładka /_lib/jarvo/huashu_pl.js), silnikjava (rysowane filmy objaśniające
z ręką i lektorem w 21 stylach, malarz obrazów pędzlem i na papierze, voxel ASCII; ok. 40 MB z gitem i krojami stylów;
podawany stronom pod /_lib/silnikjava/, zmienne SILNIKJAVA, MALARZ, VOXEL).

Zasady (VPS 8 GB, bez dubli):
- przeglądarka: Chromium headless z obrazu Hermesa (PLAYWRIGHT_BROWSERS_PATH), nic nie pobieramy; wersja
  playwright (Node i Python) przypięta do tej przeglądarki (PW_VERSION),
- pakiety npm i Python raz do /opt/data/jarvo/narzedzia (przeżywają restart), a nie w każdym projekcie,
- biblioteki z repo (lemo-opuscar, video-shotcraft, player Lottie) przypięte do commitów z vendor/skills.lock.yaml
  (bez samoczynnych aktualizacji; nowy commit w repo Jarva → `instaluj` przenosi istniejący klon na niego);
  video-shotcraft z indeksem kart galerii, bez jej filmów, edytora workbench i eksportu JianYing;
  mg-styles-15 bez filmów (okładki zostają), strony pokazowej, zdjęć bez opisanego źródła i modeli do Blendera,
  z krojami wzorów z google/fonts (OFL, Apache-2.0; chińskie spoza google/fonts zastępuje Noto Sans SC);
  huashu-art-motion bez assets/ (filmy pokazowe, plansze, rysunki postaci autora) i danych kresek kroju AR PL (Arphic);
  silnikjava bez obrazków dokumentacji, nagrań głosów przykładów i tools/ (render, lint i audyt robią skrypty Jarva),
  z krojami stylów z google/fonts i scipy dla voxel ASCII;
  HDRI do stylów 3D lemo (~12 MB) zawsze; ciężkie assety lemo (głos Kokoro ~340 MB, sample ~1,4 GB) tylko
  z JARVO_EXTRAS „lemo”; mgaudio w `wszystko` tylko z JARVO_EXTRAS „mgaudio” (osobno: `instaluj mgaudio`), earshot tylko
  z JARVO_EXTRAS „earshot” (osobno: `instaluj earshot`).
- Linux, macOS i Windows: venv w bin/ albo Scripts\\, programy .cmd (npm) przez PATH, node_modules projektu jako
  dowiązanie (na Windows junction), `env` na Windows wypisuje ścieżki dla Git Bash; `uruchom` działa wszędzie.
"""

from __future__ import annotations

import json
import os
import re
import shutil
import stat
import struct
import subprocess
import sys
import tempfile
import time
import zlib
from pathlib import Path

WINDOWS = os.name == "nt"

ROOT = Path(os.environ.get("JARVO_NARZEDZIA", "/opt/data/jarvo/narzedzia" if Path("/opt/data/jarvo").is_dir()
                           else str(Path.home() / ".cache" / "jarvo-narzedzia")))
NODE = ROOT / "node"                  # wspólne node_modules (playwright dla motion-broll, cache npm dla projektów)
VENV = ROOT / "venv"                  # Python z numpy/pillow/playwright… dla skryptów narzędzi
PW_VERSION = "1.63.0"                 # = chromium_headless_shell z obrazu Hermesa (Node i Python)

LEMO = ROOT / "lemo-opuscar"
LEMO_REPO = "https://github.com/lemomo-ai/lemo-opuscar.git"
LEMO_REV = "b65efe6ea393fdc71212898ea4c57c754cfefa46"        # vendor/skills.lock.yaml → lemo-opuscar
# jak sparse-checkout setup.sh skilla: bez źródeł dem, galerii i dużych obrazów; dema dodane przez
# `setup.sh demo <slug>` (LEMO_DODANE) zostają przy aktualizacji
LEMO_POMIN = ["/styles/*/demo/", "/styleboard/", "/docs/frames/", "/docs/cover.jpg", "/docs/opuscar98.jpg",
              "/styles/*/poster.jpg"]
LEMO_DODANE = re.compile(r"/styles/[^/*]+/(demo/|poster\.jpg)")
# poziomy zależności Pythona biblioteki (= `setup.sh deps [voice] [music]`): plik requirements i znacznik .venv/.lemo-<poziom>;
# core: efekty, miks, napisy; music: numba dla instrumentów proceduralnych pluck.py; voice (Kokoro, Whisper) tylko z dodatkami
LEMO_POZIOMY = {"core": "requirements.txt", "music": "requirements-music.txt", "voice": "requirements-voice.txt"}
SHOTCRAFT = ROOT / "video-shotcraft"
SHOTCRAFT_REPO = "https://github.com/Vincentwei1021/video-shotcraft.git"
SHOTCRAFT_REV = "e2d8928c57ef84701f9b0119ca4a1c28a62050c1"   # vendor/skills.lock.yaml → video-shotcraft
# galeria zostaje (gallery/api/library.json = indeks 157 kart, ~1,2 MB); bez filmów galerii, ich edytora (workbench)
# i eksportu do JianYing – Jarvo ma własny edytor HQ
SHOTCRAFT_POMIN = ["/gallery/media/", "/gallery/og-image.jpg", "/workbench/", "/jianying-export/"]
MGSTYLES = ROOT / "mg-styles-15"
MGSTYLES_REPO = "https://github.com/Vincentwei1021/mg-styles-15.git"
MGSTYLES_REV = "49052d80bfaf9fa8412cc9710530e5e95a3b8d8c"   # vendor/skills.lock.yaml → mg-styles-15
# zostaje kod 15 dem, prompty (notatki stylów), okładki (videos/*.jpg), tekstury (papier CC0; ziarno, kurz i washi
# bez podanego źródła: tylko do podglądu wzoru) i kod mgaudio (~55 MB); bez filmów (420 MB), strony pokazowej,
# zdjęć bez opisanego źródła (koty 18-hanazi, wycinki 06-collage, naklejki 19-paperclip), modeli i siatek
# do Blendera (04-3d-render) i sampli mgaudio (56 MB: dochodzą z dodatkiem `instaluj mgaudio`)
MGSTYLES_POMIN = ["/videos/*.mp4", "/docs/", "/site/", "/index.html", "/.nojekyll", "/demos/18-hanazi/assets/",
                  "/demos/06-collage/assets/", "/demos/04-3d-render/assets/", "/demos/19-paperclip/assets/stickers/",
                  "/lib/audio/samples/"]
# biblioteki, które importują dema (importmap → /node_modules/…); three jest w HTML_LIBS w tej samej wersji
MG_LIBS = ["d3@7.9.0", "opentype.js@2.0.0", "simplex-noise@4.0.3", "topojson-client@3.1.0"]
# mgaudio (lib/audio wzorów, MIT): muzyka i efekty pisane kodem (muzyka.py). Własny venv, bo numba/llvmlite,
# scipy i pedalboard to ok. 390 MB, których reszta narzędzi nie potrzebuje; wersje jak w requirements.txt wzorów
# (bez matplotlib i librosa: spektrogram PNG i zmiana wysokości dźwięku, których muzyka.py nie używa).
# Sample VCSL (CC0, 56 MB, 15 instrumentów) dochodzą do klonu wzorów jako dodany wpis sparse-checkout.
MGAUDIO_VENV = ROOT / "venv-mgaudio"
MGAUDIO_PY = ["numpy==2.4.6", "scipy==1.16.3", "soundfile==0.14.0", "numba==0.66.0", "pedalboard==0.9.25",
              "pyloudnorm==0.2.0"]
# earshot (Leon Lin, MIT): efekty dźwiękowe liczone kodem na CPU, bez modeli (bank 252 efektów do filmu: whoosh,
# klik, uderzenie, narastanie) dla `projekt.py efekt` i przycisku „Wygeneruj efekt” w edytorze HQ. Klon bez dokumentacji,
# testów, ewaluacji i skilli; własny venv z numpy, scipy, soundfile i numba w wersjach mgaudio oraz soxr (bez torch
# i modeli słuchu z dodatku `listen`).
EARSHOT = ROOT / "earshot"
EARSHOT_REPO = "https://github.com/Leonxlnx/earshot.git"
EARSHOT_REV = "7a7f7c5c70d4a763a1eca4b3666af7c77e313f97"     # vendor/skills.lock.yaml → earshot
EARSHOT_POMIN = ["/docs/", "/tests/", "/eval/", "/skills/", "/commands/", "/.claude-plugin/", "/.github/"]
EARSHOT_VENV = ROOT / "venv-earshot"
EARSHOT_PY = ["numpy==2.4.6", "scipy==1.16.3", "soundfile==0.14.0", "numba==0.66.0", "soxr==1.2.0"]
MG_SAMPLE = "/lib/audio/samples/"
MG_DODANE = re.compile(re.escape(MG_SAMPLE))
# huashu-art-motion (MIT): silnik kanwy 2D (scripts/engine: biblioteki, 35 scen stylów, 8 gramatyk explainera, przejścia,
# kroje OFL). Bez assets/ (filmy pokazowe 23 MB, plansze przeglądowe i rysunki postaci autora: silnik ich nie używa)
# i danych kresek kroju AR PL (strokes.js filmu-wzoru spacex: licencja Arphic, nie MIT). Klatki postaci autora
# w demos/_shared/hero i demos/long_scroll/frames zostają tylko do podglądu ich filmów-wzorów, nigdy w filmie klienta.
HUASHU = ROOT / "huashu-art-motion"
HUASHU_REPO = "https://github.com/alchaincyf/huashu-art-motion.git"
HUASHU_REV = "26dba25b2b495c2138848c29a2c90df356a20325"     # vendor/skills.lock.yaml → huashu-art-motion
HUASHU_POMIN = ["/assets/", "/scripts/engine/reference_films/spacex/spacex_wb/assets/strokes.js"]
# silnikjava (MIT): rysowane filmy objaśniające (src/: ręka, pismo odręczne, 21 stylów, kamera, rolki 9:16; strona
# filmu z rysowany.py, render przez html_wideo.py), malarz (.claude/skills/malarz: obrazy pędzlem i na papierze, film
# z pracowni przez pracownia.py) i voxel ASCII (.claude/skills/voxel-ascii: Python, voxel.py). Bez obrazków i GIF-ów
# dokumentacji (docs/img), nagrań głosów przykładów (examples/voice/*/*.ogg; czasy słów voice.json zostają: z nich
# ruszają filmy-wzory stylów i testy silnika), tools/ (ich Playwright, render, galeria GIF-ów i Piper: render robi
# html_wideo.py, lint i audyt rysowany.py sprawdz, głos lektor-i-dzwiek) i film.mjs malarza (jego Playwright).
SILNIKJAVA = ROOT / "silnikjava"
SILNIKJAVA_REPO = "https://github.com/jarojarojaro-jaro/silnikjava.git"
SILNIKJAVA_REV = "f63c0947d5ca055a039183e5fe53f3a75b7eab35"   # vendor/skills.lock.yaml → silnikjava
SILNIKJAVA_POMIN = ["/docs/img/", "/examples/voice/*/*.ogg", "/tools/", "/.claude/skills/malarz/film.mjs"]
MALARZ = SILNIKJAVA / ".claude" / "skills" / "malarz"
VOXEL = SILNIKJAVA / ".claude" / "skills" / "voxel-ascii"
# kroje stylów silnika (google/fonts, OFL albo Apache-2.0) obok klonu: strona filmu ładuje /_lib/silnikjava/kroje/fonts.css
SILNIKJAVA_KROJE = "kroje"
# voxel ASCII: numpy i Pillow z PY_BASE, scipy w tej samej wersji co mgaudio (requirements.txt skilla: scipy>=1.11)
VOXEL_PY = ["scipy==1.16.3"]
LOTTIE = ROOT / "lottie-player"
LOTTIE_REPO = "https://github.com/diffusionstudio/lottie.git"
LOTTIE_REV = "3c72912fad543897f90045ed4d355813837927fc"      # vendor/skills.lock.yaml → lottie

# = wersja skilli remotion-dev/skills z locka i szablonu `create-video@4.0.529`; rozgrzany cache npm dla nowych projektów
# (video-shotcraft ma własny package-lock na 4.0.484 i instaluje go `npm ci`)
REMOTION_VERSION = "4.0.529"
REMOTION_PKGS = [f"remotion@{REMOTION_VERSION}", f"@remotion/cli@{REMOTION_VERSION}", "react@19.2.3", "react-dom@19.2.3"]
# skrypty z repo (bang-motion snap/export-frames, shotcraft capture-template) importują `puppeteer`; bez pobierania
# przeglądarki (PUPPETEER_SKIP_DOWNLOAD), uruchamiany na tej z obrazu (PUPPETEER_EXECUTABLE_PATH)
PUPPETEER = "puppeteer@24.43.1"
# biblioteki własnych animacji HTML (kontrakt `jarvo`): html_wideo.py serwuje je pod /_lib/, bez CDN
# (three: MIT; gsap: „Standard no-charge license”, darmowa także komercyjnie)
HTML_LIBS = ["three@0.187.0", "gsap@3.15.0", "p5@2.3.4"]   # p5: algorithmic-art
# nasze moduły JS do animacji HTML (ruch.js: charaktery ruchu, smugi; kreska, morph, crt, plotno, piksel: techniki
# stylów motion design z wzorów mg-styles-15; os_czasu.js: chwile lektora po nazwie z film.py narracja; huashu_pl.js:
# polska nakładka na bibliotekę huashu): kopia obok node_modules, bo npm usuwa
# z node_modules obce katalogi; html_wideo.py i podgląd HQ serwują ją pod /_lib/jarvo/
JARVO_JS = ROOT / "jarvo-js"
JARVO_JS_PLIKI = ["ruch.js", "kreska.js", "morph.js", "crt.js", "plotno.js", "piksel.js", "os_czasu.js", "strona.js", "ujecia.js",
                  "tokeny.js", "huashu_pl.js"]
PY_BASE = ["numpy", "pillow"]
PY_HTML = [f"playwright=={PW_VERSION}", "imageio"]   # imageio: slack-gif-creator (GIF przez Pillow)
PY_MODULES = {"pillow": "PIL", "kokoro-onnx": "kokoro_onnx", "faster-whisper": "faster_whisper"}
NO_DOWNLOAD = {"PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD": "1", "PUPPETEER_SKIP_DOWNLOAD": "1"}
# puppeteer i `chrome --headless --screenshot` nie dodają --no-sandbox, a Chromium jako root bez niego nie wstaje
# (playwright i Remotion dodają same); nakładka czyta prawdziwą ścieżkę z JARVO_CHROME_REAL (env), więc nie starzeje się
CHROME_WRAPPER = ROOT / "bin" / "chrome-no-sandbox"
CHROME_WRAPPER_SH = """#!/bin/sh
# Chromium z obrazu Hermesa z --no-sandbox (narzedzia.py env ustawia JARVO_CHROME_REAL)
exec "${JARVO_CHROME_REAL:?brak JARVO_CHROME_REAL: najpierw eval narzedzia.py env html}" --no-sandbox "$@"
"""

# układy katalogów przeglądarki w PLAYWRIGHT_BROWSERS_PATH obrazu Hermesa (nowy: chrome-headless-shell, starszy:
# headless_shell), jak w rejestrze playwright dla każdego systemu; natywnie przeglądarką jest Google Chrome z systemu
SHELL_LAYOUTS = (("chrome-headless-shell-linux64", "chrome-headless-shell"), ("chrome-linux", "headless_shell"))
if sys.platform == "darwin":
    SHELL_LAYOUTS = (("chrome-headless-shell-mac-arm64", "chrome-headless-shell"),
                     ("chrome-headless-shell-mac-x64", "chrome-headless-shell"), ("chrome-mac", "headless_shell"))
elif WINDOWS:
    SHELL_LAYOUTS = (("chrome-headless-shell-win64", "chrome-headless-shell.exe"), ("chrome-win", "headless_shell.exe"))


def browsers_path() -> str:
    return os.environ.get("PLAYWRIGHT_BROWSERS_PATH", "/opt/hermes/.playwright")


def venv_bin(venv: Path) -> Path:
    """Katalog programów venva: bin/ na POSIX, Scripts\\ na Windows."""
    return venv / ("Scripts" if WINDOWS else "bin")


def venv_python(venv: Path) -> Path:
    return venv_bin(venv) / ("python.exe" if WINDOWS else "python")


def site_packages(venv: Path) -> list[Path]:
    """site-packages venva: lib/python3.X/site-packages na POSIX, Lib\\site-packages na Windows."""
    if WINDOWS:
        return [venv / "Lib" / "site-packages"]
    return sorted((venv / "lib").glob("python3*/site-packages"))


def bash() -> str | None:
    """Prawdziwy bash (skrypty sh bibliotek, np. fetch.sh lemo): na POSIX z PATH, na Windows tylko Git Bash, jak
    fleetlib.bash w repo; goły `bash` to tam System32\\bash.exe, czyli WSL."""
    if not WINDOWS:
        return shutil.which("bash")
    kandydaci = []
    git = shutil.which("git")
    if git:                                     # Git\cmd\git.exe albo Git\mingw64\bin\git.exe
        for przodek in list(Path(git).resolve().parents)[:3]:
            kandydaci += [przodek / "bin" / "bash.exe", przodek / "usr" / "bin" / "bash.exe"]
    for zmienna, podkatalog in (("ProgramFiles", "Git"), ("ProgramW6432", "Git"), ("LOCALAPPDATA", "Programs/Git")):
        if os.environ.get(zmienna):
            kandydaci.append(Path(os.environ[zmienna]) / podkatalog / "bin" / "bash.exe")
    return next((str(k) for k in kandydaci if k.is_file() and "system32" not in str(k).lower()), None)


def sh() -> str:
    """Powłoka do skryptów .sh bibliotek: `sh` na POSIX (jak dotąd), Git Bash na Windows."""
    if not WINDOWS:
        return "sh"
    b = bash()
    if not b:
        raise SystemExit("brak Git Bash: skrypty .sh bibliotek (np. fetch.sh lemo) potrzebują go na Windows")
    return b


# Znaki, które cmd.exe interpretuje w argumentach pliku wsadowego (.cmd, .bat, np. npm.cmd i npx.cmd na Windows).
# Python ich tam nie cytuje (klasa BatBadBut), więc taki argument odrzucamy, zamiast ryzykować cudze polecenie.
ZNAKI_CMD = frozenset('&|<>^%!"' + chr(13) + chr(10))


def bez_wsadu(argv: list[str]) -> list[str]:
    """argv bez zmian; na Windows błąd, gdy program to plik wsadowy, a argument ma znaki interpretowane przez cmd.exe."""
    if os.name == "nt" and argv and str(argv[0]).lower().endswith((".cmd", ".bat")):
        zle = next((a for a in argv[1:] if ZNAKI_CMD & set(str(a))), None)
        if zle is not None:
            raise SystemExit(f"✗ {Path(str(argv[0])).name} to plik wsadowy cmd.exe, a argument {str(zle)[:60]!r} ma znaki, "
                             "które cmd.exe wykonałby jako polecenie (& | < > ^ % ! \"). Podaj go bez nich (np. w pliku).")
    return argv


def program(nazwa: str, path: str | None = None) -> str:
    """Program do argv: na Windows pełna ścieżka z PATH (npm i npx to pliki .cmd, których CreateProcess nie znajdzie
    po gołej nazwie), a `bash` tylko z Git Bash; na POSIX nazwa bez zmian."""
    if not WINDOWS or os.path.dirname(nazwa):
        return nazwa
    if nazwa.lower() in ("bash", "bash.exe", "sh", "sh.exe"):
        return sh()
    return shutil.which(nazwa, path=path) or nazwa


def _build_no(d: Path) -> int:
    m = re.search(r"-(\d+)$", d.name)
    return int(m.group(1)) if m else -1


def przegladarka() -> str | None:
    """Chrome dla Playwrighta, Puppeteera, Remotion i Lemo: CHROME_PATH (natywnie Google Chrome z systemu,
    jarvo/chrome.py; w obrazie /usr/local/bin/chromium), a w obrazie Hermesa bez niej najnowsza rewizja
    z PLAYWRIGHT_BROWSERS_PATH; niczego nie pobieramy."""
    p = os.environ.get("CHROME_PATH")
    if p and Path(p).is_file():
        return p
    base = Path(browsers_path())
    for d in sorted(base.glob("chromium_headless_shell-*"), key=_build_no, reverse=True):
        for sub, exe in SHELL_LAYOUTS:
            path = d / sub / exe
            if path.exists():
                return str(path)
    return None


def wymagaj_przegladarki() -> str:
    """przegladarka() albo koniec z jednym zdaniem, jak zainstalować Google Chrome (JARVO_CHROME_BRAK ze środowiska
    Jarva, jarvo/chrome.py)."""
    p = przegladarka()
    if not p:
        raise SystemExit(os.environ.get("JARVO_CHROME_BRAK")
                         or "Brak Google Chrome: zainstaluj go ze strony https://www.google.com/chrome.")
    return p


def dodatek(nazwa: str) -> bool:
    return nazwa in os.environ.get("JARVO_EXTRAS", "").replace(",", " ").split()


def full_extras() -> bool:
    return dodatek("lemo")


def run(cmd: list[str], cwd: Path | None = None, env: dict | None = None) -> None:
    print("▶", " ".join(cmd), flush=True)
    subprocess.run(bez_wsadu([program(cmd[0]), *cmd[1:]]), cwd=cwd, check=True, env={**os.environ, **(env or {})})


def py() -> str:
    return str(venv_python(VENV))


def od_nowa(python: Path | str, skrypt: str) -> None:
    """Ten sam skrypt z tymi samymi argumentami innym Pythonem (venv z paczkami). Na POSIX os.execv, jak dotąd;
    na Windows podproces i jego kod wyjścia, bo execv odpina tam nowy proces od rodzica (agent dostałby wynik,
    zanim skrypt skończy)."""
    argv = [str(python), str(Path(skrypt).resolve()), *sys.argv[1:]]
    if not WINDOWS:
        os.execv(argv[0], argv)
    sys.stdout.flush()
    sys.stderr.flush()
    raise SystemExit(subprocess.run(argv).returncode)


def wymagaj_playwright(skrypt: str, flaga: str, komunikat: str = "brak playwright w Pythonie", dopisek: str = "") -> None:
    """Playwright jest w venv narzędzi: bez niego skrypt raz uruchamia się od nowa tamtym Pythonem (`flaga` w env
    blokuje pętlę), a gdy i tam go nie ma, kończy się poleceniem instalacji."""
    try:
        import playwright.sync_api  # noqa: F401
        return
    except ImportError:
        pass
    venv_py = Path(py())
    wprost = Path(sys.argv[0]).resolve() == Path(skrypt).resolve()    # import z innego skryptu: jego argv nie pasuje
    if wprost and venv_py.exists() and Path(sys.prefix).resolve() != VENV.resolve() and not os.environ.get(flaga):
        os.environ[flaga] = "1"
        od_nowa(venv_py, skrypt)
    raise SystemExit(f"{komunikat}: python3 $HERMES_HOME/scripts/narzedzia.py instaluj html{dopisek}")


def wymagaj_modulow(skrypt: str, flaga: str, moduly: tuple[str, ...] = ("numpy", "PIL")) -> bool:
    """numpy i Pillow są w venv narzędzi (`instaluj html`): bez nich skrypt uruchomiony wprost raz rusza od nowa
    tamtym Pythonem (`flaga` w env blokuje pętlę). False = nie ma ich i tam (albo skrypt zaimportowano z innego)."""
    try:
        for m in moduly:
            __import__(m)
        return True
    except ImportError:
        pass
    venv_py = Path(py())
    wprost = Path(sys.argv[0]).resolve() == Path(skrypt).resolve()
    if wprost and venv_py.exists() and Path(sys.prefix).resolve() != VENV.resolve() and not os.environ.get(flaga):
        os.environ[flaga] = "1"
        od_nowa(venv_py, skrypt)
    return False


def py_name(spec: str) -> str:
    """Nazwa paczki ze specyfikacji pip („playwright==1.63.0” → playwright)."""
    return re.split(r"[=<>!~\[]", spec, maxsplit=1)[0].strip()


def py_module(spec: str) -> str:
    """Nazwa modułu do importu dla specyfikacji pip („playwright==1.63.0” → playwright, „pillow” → PIL)."""
    name = py_name(spec)
    return PY_MODULES.get(name, name.replace("-", "_"))


def uv_exempt(pkgs: list[str]) -> list[str]:
    """Obraz Hermesa ma w uv kwarantannę nowych wydań (exclude-newer: 14 dni). Paczki przypięte co do wersji
    (==X.Y.Z) zwalniamy z niej, jak robi to sam Hermes dla swoich pinów: dokładny pin nie „pływa”, więc kwarantanna
    nic nie chroni, a potrafi zablokować instalację (np. playwright wydany tydzień przed zmianą Chromium w obrazie).
    Paczki bez pinu (numpy, pillow) zostają pod kwarantanną."""
    out = []
    for spec in pkgs:
        if "==" in spec:
            out += ["--exclude-newer-package", f"{py_name(spec)}=false"]
    return out


def pip_install(python: str, pkgs: list[str]) -> None:
    if shutil.which("uv"):
        run(["uv", "pip", "install", "--quiet", "--python", python, *uv_exempt(pkgs), *pkgs])
    else:
        run([python, "-m", "pip", "install", "--quiet", *pkgs])


def py_ma(python: Path, spec: str) -> bool:
    """Paczka jest w tym Pythonie; przy pinie (==X.Y.Z) dokładnie w tej wersji (zmiana pinu = doinstaluj)."""
    if "==" in spec:
        kod = f"import importlib.metadata as m; print(m.version({py_name(spec)!r}))"
        p = subprocess.run([str(python), "-c", kod], capture_output=True, text=True, encoding="utf-8", errors="replace")
        return p.returncode == 0 and p.stdout.strip() == spec.split("==", 1)[1]
    return subprocess.run([str(python), "-c", f"import {py_module(spec)}"], capture_output=True).returncode == 0


def ensure_venv(pkgs: list[str], venv: Path = VENV) -> None:
    python = venv_python(venv)
    if not python.exists():
        if shutil.which("uv"):
            run(["uv", "venv", "--quiet", "--python", "3.12", str(venv)])
        else:
            run([sys.executable, "-m", "venv", str(venv)])
    missing = [p for p in pkgs if not py_ma(python, p)]
    if missing:
        pip_install(str(python), missing)


def npm_name(spec: str) -> str:
    """„@remotion/cli@4.0.484” → @remotion/cli, „remotion@4.0.484” → remotion, „esbuild” → esbuild."""
    scoped = spec.startswith("@")
    head = (spec[1:] if scoped else spec).partition("@")[0]
    return "@" + head if scoped else head


def npm_installed(spec: str, node_modules: Path) -> bool:
    """Pakiet jest w node_modules, a gdy spec ma dokładną wersję (x.y.z), to właśnie ta (zmiana wersji = doinstaluj)."""
    name = npm_name(spec)
    meta = node_modules / name / "package.json"
    if not meta.exists():
        return False
    want = spec[len(name) + 1:] if len(spec) > len(name) else ""
    if not re.fullmatch(r"\d+\.\d+\.\d+", want):
        return True
    try:
        return json.loads(meta.read_text(encoding="utf-8")).get("version") == want
    except (OSError, ValueError):
        return False


def ensure_node(pkgs: list[str]) -> None:
    NODE.mkdir(parents=True, exist_ok=True)
    if not (NODE / "package.json").exists():
        (NODE / "package.json").write_text('{"private": true}\n', encoding="utf-8")
    missing = [p for p in pkgs if not npm_installed(p, NODE / "node_modules")]
    if missing:
        run(["npm", "install", "--no-audit", "--no-fund", "--silent", *missing], cwd=NODE, env=NO_DOWNLOAD)


def git_head(dest: Path) -> str:
    return subprocess.run(["git", "-C", str(dest), "rev-parse", "HEAD"], capture_output=True, text=True,
                          encoding="utf-8", errors="replace").stdout.strip()


def git_sparse(dest: Path) -> str:
    """Lista wzorców sparse-checkout klonu (`git sparse-checkout list`)."""
    return subprocess.run(["git", "-C", str(dest), "sparse-checkout", "list"], capture_output=True, text=True,
                          encoding="utf-8", errors="replace").stdout


def clone_pinned(repo: str, rev: str, dest: Path, exclude: list[str], keep: re.Pattern | None = None) -> None:
    """Klon bez historii plików (blob:none) i bez ścieżek `exclude`, na przypiętym commicie. Klon na innym commicie
    przechodzi na nowy: nowy `rev` w repo Jarva = aktualizacja przy następnym `instaluj`; zmieniona lista `exclude`
    trafia też do klonu na tym samym commicie. Wpisy sparse-checkout pasujące do `keep` (np. dema dodane później) zostają."""
    if (dest / ".git").exists():
        if git_head(dest) != rev:
            run(["git", "-C", str(dest), "fetch", "--quiet", "--filter=blob:none", "origin", rev])
    else:
        dest.parent.mkdir(parents=True, exist_ok=True)
        run(["git", "clone", "--quiet", "--filter=blob:none", "--sparse", "--no-checkout", repo, str(dest)])
    lista = git_sparse(dest)
    dodane = [w for w in lista.splitlines() if keep and keep.fullmatch(w)]
    wzorce = ["/*", *[f"!{e}" for e in exclude], *dodane]
    if git_head(dest) == rev and lista.splitlines() == wzorce:
        return
    run(["git", "-C", str(dest), "sparse-checkout", "set", "--no-cone", *wzorce])
    run(["git", "-C", str(dest), "checkout", "--quiet", "--force", rev])


def install_motion() -> None:
    ensure_node([f"playwright@{PW_VERSION}"])
    ensure_venv(PY_BASE)


def ensure_chrome_wrapper() -> Path | None:
    """Nakładka --no-sandbox (sh) dla puppeteer i CHROME_BIN. Na Windows jej nie ma (None): tam Chromium nie działa
    jako root, a pliku sh CreateProcess nie uruchomi, więc env_for podaje przeglądarkę wprost."""
    if WINDOWS:
        return None
    CHROME_WRAPPER.parent.mkdir(parents=True, exist_ok=True)
    if not CHROME_WRAPPER.exists() or CHROME_WRAPPER.read_text(encoding="utf-8") != CHROME_WRAPPER_SH:
        CHROME_WRAPPER.write_text(CHROME_WRAPPER_SH, encoding="utf-8", newline="\n")
    CHROME_WRAPPER.chmod(0o755)
    return CHROME_WRAPPER


def install_html() -> None:
    ensure_chrome_wrapper()
    ensure_venv(PY_BASE + PY_HTML)
    ensure_node([PUPPETEER, *HTML_LIBS])
    sync_jarvo_js()


def _zastap(tmp: str, cel: Path, tresc: bytes) -> None:
    """os.replace z ponowieniem: na Windows plik celu otwarty przez inny wątek albo proces (serwer renderu, druga
    przeglądarka) daje chwilowo PermissionError. Gdy ktoś inny zdążył zapisać tę samą treść, nasza kopia jest zbędna."""
    for proba in range(50):
        try:
            os.replace(tmp, cel)
            return
        except PermissionError:
            try:
                if cel.read_bytes() == tresc:
                    return
            except OSError:
                pass
            if proba == 49:
                raise
            time.sleep(0.02)


def sync_jarvo_js() -> Path:
    """Moduły JS Jarva (JARVO_JS_PLIKI ze scripts/) do JARVO_JS, gdy ich tam nie ma albo się zmieniły."""
    JARVO_JS.mkdir(parents=True, exist_ok=True)
    for nazwa in JARVO_JS_PLIKI:
        tresc = (Path(__file__).resolve().parent / nazwa).read_bytes()
        cel = JARVO_JS / nazwa
        if not cel.exists() or cel.read_bytes() != tresc:
            # własny plik tymczasowy: kilka przeglądarek renderu naraz synchronizuje ten sam moduł
            fd, tmp = tempfile.mkstemp(dir=JARVO_JS, prefix=f".{nazwa}.")
            try:
                with os.fdopen(fd, "wb") as f:
                    f.write(tresc)
                os.chmod(tmp, 0o644)
                _zastap(tmp, cel, tresc)
            finally:
                if os.path.exists(tmp):             # nieudana zamiana (albo zbędna kopia): bez resztek w katalogu
                    os.unlink(tmp)
    return JARVO_JS


_ODWROC_BITY = bytes(int(f"{b:08b}"[::-1], 2) for b in range(256))


def cksum(dane: bytes) -> int:
    """Suma jak `cksum` z POSIX (CRC-32 od najstarszego bitu, wielomian 0x04C11DB7, długość danych na końcu, wynik
    zanegowany), bez powłoki. zlib liczy ten sam CRC na bitach w odwrotnej kolejności: odwracamy bajty wejścia
    i 32 bity wyniku (sprawdzone z `cksum` z coreutils)."""
    n, dlugosc = len(dane), bytearray()
    while n:
        dlugosc.append(n & 0xFF)
        n >>= 8
    crc = zlib.crc32((dane + bytes(dlugosc)).translate(_ODWROC_BITY), 0xFFFFFFFF)
    return int(f"{crc:032b}"[::-1], 2)


def lemo_sig(*files: Path) -> str:
    """Suma plików jak `sig` w setup.sh skilla (cat | cksum, brakujące pliki pominięte): te same znaczniki = setup.sh
    uznaje pakiety za gotowe."""
    return str(cksum(b"".join(f.read_bytes() for f in files if f.is_file())))


def lemo_znacznik(poziom: str | None) -> tuple[Path, str]:
    """(plik znacznika, oczekiwana treść): None = pakiety npm, inaczej poziom Pythona (suma pliku + wersja Pythona)."""
    if poziom is None:
        return LEMO / "node_modules" / ".lemo-ok", lemo_sig(LEMO / "package.json", LEMO / "package-lock.json")
    p = subprocess.run([str(venv_python(LEMO / ".venv")), "-V"], capture_output=True, text=True, encoding="utf-8",
                       errors="replace")
    wersja = ".".join((p.stdout or p.stderr).strip().split(".")[:2])          # „Python 3.12”, jak `cut -d. -f1,2`
    return LEMO / ".venv" / f".lemo-{poziom}", f"{lemo_sig(LEMO / LEMO_POZIOMY[poziom])}-{wersja}"


def lemo_gotowe(poziom: str | None) -> bool:
    plik, tresc = lemo_znacznik(poziom)
    return plik.exists() and plik.read_text(encoding="utf-8").strip() == tresc


def lemo_poziomy() -> list[str]:
    return ["core", "music"] + (["voice"] if full_extras() else [])


def install_lemo() -> None:
    clone_pinned(LEMO_REPO, LEMO_REV, LEMO, LEMO_POMIN, keep=LEMO_DODANE)
    # przypięta wersja: skill-owy setup.sh nie aktualizuje biblioteki, której nie oznaczył jako swojej
    subprocess.run(["git", "-C", str(LEMO), "config", "--unset", "lemo.managed"], capture_output=True)
    if not lemo_gotowe(None):
        run(["npm", "install", "--no-audit", "--no-fund", "--silent"], cwd=LEMO, env=NO_DOWNLOAD)
        # npm potrafi przepisać package-lock.json: wersja z repo, żeby suma zgadzała się z setup.sh
        subprocess.run(["git", "-C", str(LEMO), "checkout", "-q", "--", "package.json", "package-lock.json"], capture_output=True)
        plik, tresc = lemo_znacznik(None)
        plik.write_text(tresc + "\n", encoding="utf-8")
    lemo_venv = LEMO / ".venv"
    if not venv_python(lemo_venv).exists():
        run(["uv", "venv", "--quiet", "--python", "3.12", str(lemo_venv)] if shutil.which("uv")
            else [sys.executable, "-m", "venv", str(lemo_venv)])
    for poziom in lemo_poziomy():
        if not lemo_gotowe(poziom):
            pip_install(str(venv_python(lemo_venv)), ["-r", str(LEMO / LEMO_POZIOMY[poziom])])
            plik, tresc = lemo_znacznik(poziom)
            plik.write_text(tresc + "\n", encoding="utf-8")
    # HDRI (Poly Haven, CC0, ~12 MB): światło i odbicia w stylach 3D (brick-toy, paper-popup, paper-lantern…) – zawsze
    if not (LEMO / "core" / "assets" / "polyhaven").is_dir() or not any((LEMO / "core" / "assets" / "polyhaven").glob("*.hdr")):
        run([sh(), "tools/fetch.sh", "hdri"], cwd=LEMO)
    if full_extras():
        for what in (["voice"], ["instruments", "all"]):
            run([sh(), "tools/fetch.sh", *what], cwd=LEMO)


def install_remotion() -> None:
    # Remotion pobrałby własną przeglądarkę; podajemy tę z obrazu (--browser-executable, env niżej)
    ensure_node(REMOTION_PKGS)


def install_shotcraft() -> None:
    install_remotion()
    ensure_node([PUPPETEER])
    ensure_chrome_wrapper()
    clone_pinned(SHOTCRAFT_REPO, SHOTCRAFT_REV, SHOTCRAFT, SHOTCRAFT_POMIN)
    tpl = SHOTCRAFT / "template"
    if not (tpl / "node_modules" / ".jarvo-ok").exists():
        run(["npm", "ci", "--no-audit", "--no-fund", "--silent"], cwd=tpl, env=NO_DOWNLOAD)
        (tpl / "node_modules" / ".jarvo-ok").touch()


def install_mg() -> None:
    install_html()
    ensure_node(MG_LIBS)
    clone_pinned(MGSTYLES_REPO, MGSTYLES_REV, MGSTYLES, MGSTYLES_POMIN, keep=MG_DODANE)
    napraw_indeks_sampli()
    for uwaga in kroje_mg(MGSTYLES):
        print(f"! {uwaga}", file=sys.stderr)


def install_huashu() -> None:
    install_html()
    clone_pinned(HUASHU_REPO, HUASHU_REV, HUASHU, HUASHU_POMIN)


def huashu_gotowe() -> bool:
    """Przypięty commit z bibliotekami silnika, scenami stylów i gramatykami."""
    silnik = HUASHU / "scripts" / "engine"
    return ((HUASHU / ".git").exists() and git_head(HUASHU) == HUASHU_REV and (silnik / "lib" / "paint.js").exists()
            and (silnik / "scenes" / "index.js").exists() and (silnik / "clip.js").exists())


def install_silnikjava() -> None:
    install_html()
    ensure_venv(PY_BASE + PY_HTML + VOXEL_PY)
    clone_pinned(SILNIKJAVA_REPO, SILNIKJAVA_REV, SILNIKJAVA, SILNIKJAVA_POMIN)
    for uwaga in kroje_silnikjava(SILNIKJAVA):
        print(f"! {uwaga}", file=sys.stderr)


def silnikjava_gotowe() -> bool:
    """Przypięty commit z silnikiem rysowanym, malarzem i voxel ASCII, kroje stylów i scipy w venvie narzędzi."""
    return ((SILNIKJAVA / ".git").exists() and git_head(SILNIKJAVA) == SILNIKJAVA_REV
            and (SILNIKJAVA / "src" / "index.js").exists() and (MALARZ / "maluj.mjs").exists()
            and (VOXEL / "run.py").exists() and (SILNIKJAVA / SILNIKJAVA_KROJE / "fonts.css").exists()
            and venv_has("scipy"))


def sample_mg() -> Path:
    return MGSTYLES / MG_SAMPLE.strip("/")


def napraw_indeks_sampli(katalog: Path | None = None) -> int:
    """index.json sampli mgaudio wymienia 598 plików z 40 instrumentów, a repo ma 102 z 15: przepis, który sięgnie
    po brakujący (np. lofi po kalimbę, guofeng po cytrę dantranh), kończy się błędem otwarcia pliku. Zostawiamy
    w indeksie tylko pliki, które są; instrument bez plików znika, więc mgaudio bierze wtedy swoją syntezę
    (`available()` = False). Zwraca liczbę usuniętych wpisów (0 = indeks już zgodny albo sampli nie ma)."""
    katalog = katalog or sample_mg()
    plik = katalog / "index.json"
    if not plik.exists():
        return 0
    indeks = json.loads(plik.read_text(encoding="utf-8"))
    zgodny = {k: [w for w in v if (katalog / w["file"]).is_file()] for k, v in indeks.items()}
    zgodny = {k: v for k, v in zgodny.items() if v}
    usuniete = sum(map(len, indeks.values())) - sum(map(len, zgodny.values()))
    if usuniete:
        plik.write_text(json.dumps(zgodny, ensure_ascii=False, indent=1) + "\n", encoding="utf-8")
        print(f"↪ indeks sampli mgaudio: {usuniete} wpisów bez pliku usunięte, zostało {len(zgodny)} instrumentów", flush=True)
    return usuniete


def indeks_sampli_zgodny(katalog: Path | None = None) -> bool:
    katalog = katalog or sample_mg()
    try:
        indeks = json.loads((katalog / "index.json").read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return False
    return bool(indeks) and all((katalog / w["file"]).is_file() for v in indeks.values() for w in v)


def mgaudio_gotowe() -> bool:
    """Kod i sample z przypiętego commitu, indeks sampli bez brakujących plików i venv z pakietami mgaudio."""
    pakiety = ("numba", "scipy", "pedalboard", "pyloudnorm", "soundfile")
    return ((MGSTYLES / ".git").exists() and git_head(MGSTYLES) == MGSTYLES_REV
            and (MGSTYLES / "lib/audio/mgaudio/__init__.py").exists() and indeks_sampli_zgodny()
            and venv_python(MGAUDIO_VENV).exists()
            and all(any(any(sp.glob(f"{m}*")) for sp in site_packages(MGAUDIO_VENV)) for m in pakiety))


def install_mgaudio() -> None:
    clone_pinned(MGSTYLES_REPO, MGSTYLES_REV, MGSTYLES, MGSTYLES_POMIN, keep=MG_DODANE)
    lista = git_sparse(MGSTYLES)
    if MG_SAMPLE not in lista.splitlines():
        run(["git", "-C", str(MGSTYLES), "sparse-checkout", "add", MG_SAMPLE])
    napraw_indeks_sampli()
    ensure_venv(MGAUDIO_PY, MGAUDIO_VENV)


def earshot_gotowe() -> bool:
    """Klon earshot z przypiętego commitu i venv z jego pakietami."""
    return ((EARSHOT / ".git").exists() and git_head(EARSHOT) == EARSHOT_REV
            and (EARSHOT / "earshot" / "forge" / "sfx.py").exists() and venv_python(EARSHOT_VENV).exists()
            and all(any(any(sp.glob(f"{m}*")) for sp in site_packages(EARSHOT_VENV))
                    for m in ("numba", "scipy", "soundfile", "soxr")))


def install_earshot() -> None:
    clone_pinned(EARSHOT_REPO, EARSHOT_REV, EARSHOT, EARSHOT_POMIN)
    ensure_venv(EARSHOT_PY, EARSHOT_VENV)


def install_lottie() -> None:
    install_html()
    clone_pinned(LOTTIE_REPO, LOTTIE_REV, LOTTIE, ["/assets/", "/skills/"])
    if not (LOTTIE / "public" / "canvaskit.wasm").exists():    # postinstall kopiuje canvaskit.wasm do public/
        run(["npm", "install", "--no-audit", "--no-fund", "--silent"], cwd=LOTTIE, env=NO_DOWNLOAD)


def install_anidoodle() -> None:
    # projekt anidoodle ma własne package.json (scaffold); tu tylko rozgrzewamy cache npm, żeby `npm install` w projekcie
    # szło bez sieci, i sprawdzamy, że przeglądarka z obrazu pasuje do playwright-core z projektu
    ensure_node([f"playwright-core@{PW_VERSION}", "esbuild@0.25.12", "typescript@5.9.3"])


ANIMACJA_SKILL = Path(os.environ.get("HERMES_HOME", str(Path.home()))) / "skills" / "video" / "claude-animation"


def install_animacja() -> None:
    # claude-animation: Node canvas bez przeglądarki; jedyna zależność @napi-rs/canvas (prebuilt, bez kompilacji).
    # Importy ESM szukają pakietów obok pliku, więc skill dostaje link node_modules → wspólne node_modules.
    ensure_node(["@napi-rs/canvas@0.1.80"])
    if ANIMACJA_SKILL.is_dir():
        link(ANIMACJA_SKILL)


def canvaskit_dir() -> Path:
    return LOTTIE / "node_modules" / "canvaskit-wasm" / "bin" / "full"


def venv_has(module: str) -> bool:
    return any((sp / module / "__init__.py").exists() for sp in site_packages(VENV))


def _wyjscie(cmd: list[str]) -> str:
    """stdout programu (UTF-8) albo "", gdy go nie ma w PATH."""
    exe = shutil.which(cmd[0])
    return subprocess.run([exe, *cmd[1:]], capture_output=True, text=True, encoding="utf-8",
                          errors="replace").stdout if exe else ""


def status() -> dict:
    ff = _wyjscie(["ffmpeg", "-hide_banner", "-encoders"])
    node_v = _wyjscie(["node", "--version"]).strip() if shutil.which("node") else None
    hdri = LEMO / "core" / "assets" / "polyhaven"
    instruments = LEMO / "core" / "audio" / "instruments"
    shell = przegladarka()
    return {
        "katalog": ROOT.as_posix(), "node": node_v, "ffmpeg": bool(ff), "prores_ks": "prores_ks" in ff,
        "przegladarka": shell and Path(shell).as_posix(), "playwright": (NODE / "node_modules" / "playwright").exists(),
        "venv": venv_python(VENV).exists(),
        "motion": (NODE / "node_modules" / "playwright").exists() and venv_python(VENV).exists(),
        "html": venv_has("playwright") and venv_has("PIL"),
        "html_biblioteki": all(npm_installed(p, NODE / "node_modules") for p in HTML_LIBS)
                           and all((JARVO_JS / n).exists() for n in JARVO_JS_PLIKI),
        # gotowe = przypięty commit i pakiety ze znacznikami setup.sh; po zmianie LEMO_REV → `instaluj lemo` aktualizuje
        "lemo": (LEMO / ".git").exists() and git_head(LEMO) == LEMO_REV and all(map(lemo_gotowe, [None, *lemo_poziomy()])),
        "lemo_hdri": hdri.is_dir() and any(hdri.glob("*.hdr")),
        "lemo_glos_kokoro": (LEMO / "core" / "tts" / "kokoro-v1.0.onnx").exists(),
        "lemo_sample": instruments.is_dir() and any(instruments.iterdir()),
        "anidoodle": (NODE / "node_modules" / "esbuild").exists(),
        "animacja": (NODE / "node_modules" / "@napi-rs" / "canvas").exists(),
        "remotion": (NODE / "node_modules" / "@remotion" / "cli").exists(),
        "puppeteer": (NODE / "node_modules" / "puppeteer").exists(),
        # indeks kart galerii: bez niego skill nie sprawdzi nazwy karty (starsze instalacje go pomijały)
        "shotcraft": (SHOTCRAFT / "template" / "node_modules" / ".jarvo-ok").exists()
                     and (SHOTCRAFT / "gallery" / "api" / "library.json").exists(),
        "lottie": (LOTTIE / "public" / "canvaskit.wasm").exists() and (canvaskit_dir() / "canvaskit.js").exists(),
        # wzory stylów: przypięty commit, notatki stylów i biblioteki dem
        "mg": (MGSTYLES / ".git").exists() and git_head(MGSTYLES) == MGSTYLES_REV and (MGSTYLES / "prompts").is_dir()
              and (MGSTYLES / MG_CJK).exists() and all(npm_installed(p, NODE / "node_modules") for p in MG_LIBS),
        # muzyka kodem (dodatek): kod i sample z przypiętego commitu, indeks sampli bez brakujących plików, venv
        "mgaudio": mgaudio_gotowe(),
        # efekty dźwiękowe kodem: przypięty commit earshot i jego venv
        "earshot": earshot_gotowe(),
        # style malarskie i gramatyki explainera: przypięty commit silnika
        "huashu": huashu_gotowe(),
        # rysowane filmy, malarz i voxel ASCII: przypięty commit, kroje stylów, scipy
        "silnikjava": silnikjava_gotowe(),
        "pelne_lemo": full_extras(),
    }


TOOLS = ("motion", "lemo", "anidoodle", "animacja", "remotion", "shotcraft", "html", "lottie", "mg", "mgaudio", "earshot",
         "huashu", "silnikjava")


def _path_z_venv() -> str:
    """PATH z programami venva narzędzi na początku (separator systemu: „:” albo „;”)."""
    return os.pathsep.join([str(venv_bin(VENV)), os.environ.get("PATH", "")])


def env_for(tool: str) -> dict:
    """Zmienne środowiska narzędzia w postaci systemu (na Windows ścieżki z „\\”, PATH z separatorem „;”);
    `env` przerabia je na zapis dla powłoki, `uruchom` przekazuje wprost."""
    base = {"PLAYWRIGHT_BROWSERS_PATH": browsers_path(), **NO_DOWNLOAD}
    shell = przegladarka() or ""
    chrome = str(CHROME_WRAPPER) if shell and CHROME_WRAPPER.exists() else shell     # dla puppeteer i CHROME_BIN
    real = {"JARVO_CHROME_REAL": shell} if shell else {}
    if tool in ("motion", "html", "mg", "huashu", "silnikjava"):
        env = {**base, "NODE_PATH": str(NODE / "node_modules"), "PYTHON": py(), "PATH": _path_z_venv()}
        if tool == "motion":
            return env
        env = {**env, **real, "CHROME_BIN": chrome, "PUPPETEER_EXECUTABLE_PATH": chrome}
        if tool == "huashu":
            return {**env, "HUASHU": str(HUASHU)}
        if tool == "silnikjava":
            return {**env, "SILNIKJAVA": str(SILNIKJAVA), "MALARZ": str(MALARZ), "VOXEL": str(VOXEL)}
        return {**env, "MGSTYLES": str(MGSTYLES)} if tool == "mg" else env
    if tool == "lemo":
        return {**base, "LEMO_OPUSCAR_HOME": str(LEMO), "LIB": str(LEMO), **({"PLAYWRIGHT_CHROME": shell} if shell else {})}
    if tool == "anidoodle":
        return {**base, "npm_config_prefer_offline": "true", "npm_config_omit": "optional"}
    if tool == "animacja":
        if ANIMACJA_SKILL.is_dir():
            link(ANIMACJA_SKILL)
        return {"NODE_PATH": str(NODE / "node_modules"), "ANIM": str(ANIMACJA_SKILL),
                "CLAUDE_ANIMATION_LIB": str(ANIMACJA_SKILL / "lib")}
    if tool in ("remotion", "shotcraft"):
        env = {**base, "NODE_PATH": str(NODE / "node_modules"), **real, "CHROME_BIN": chrome, "PUPPETEER_EXECUTABLE_PATH": chrome,
               "REMOTION_BROWSER_EXECUTABLE": shell, "npm_config_prefer_offline": "true"}
        return {**env, "SHOTCRAFT": str(SHOTCRAFT)} if tool == "shotcraft" else env
    if tool == "lottie":
        return {**base, "LOTTIE_PLAYER": str(LOTTIE), "PYTHON": py(), **real, "CHROME_BIN": chrome, "PATH": _path_z_venv()}
    if tool == "mgaudio":
        # muzyka.py sama przechodzi na ten Python; MGAUDIO = katalog do sys.path przy własnym kodzie z mgaudio
        return {"MGAUDIO": str(MGSTYLES / "lib" / "audio"), "MGAUDIO_PY": str(venv_python(MGAUDIO_VENV))}
    if tool == "earshot":
        return {"EARSHOT": str(EARSHOT), "EARSHOT_PY": str(venv_python(EARSHOT_VENV))}
    raise SystemExit(f"nieznane narzędzie: {tool!r} ({' | '.join(TOOLS)})")


def jest_dowiazaniem(p: Path) -> bool:
    """Symlink albo (Windows) junction: dowiązanie, które można usunąć bez ruszania celu."""
    if p.is_symlink():
        return True
    try:
        return WINDOWS and os.lstat(p).st_reparse_tag == stat.IO_REPARSE_TAG_MOUNT_POINT
    except (OSError, AttributeError):
        return False


def dowiaz_katalog(link_: Path, cel: Path) -> None:
    """Dowiązanie katalogu `link_` → `cel`: symlink na POSIX, junction na Windows (zwykły użytkownik nie tworzy tam
    symlinków; junction ich nie wymaga, ale cel musi już istnieć)."""
    if not WINDOWS:
        link_.symlink_to(cel, target_is_directory=True)
        return
    import _winapi
    cel.mkdir(parents=True, exist_ok=True)
    _winapi.CreateJunction(str(cel.resolve()), str(link_))


def link(target: Path) -> Path:
    """<katalog>/node_modules → wspólne node_modules (import w .mjs szuka pakietów obok pliku, nie w NODE_PATH)."""
    target.mkdir(parents=True, exist_ok=True)
    nm = target / "node_modules"
    if jest_dowiazaniem(nm) or not nm.exists():
        if jest_dowiazaniem(nm):
            nm.unlink()
        dowiaz_katalog(nm, NODE / "node_modules")
    return nm


POLSKIE = "ąćęłńóśźżĄĆĘŁŃÓŚŹŻ"
GOOGLE_FONTS_REPO = "https://github.com/google/fonts.git"


def znaki_kroju(path: Path) -> set[int]:
    """Kody znaków z tabeli cmap pliku TTF/OTF (formaty 4 i 12), bez dodatkowych bibliotek."""
    data = path.read_bytes()
    u16 = lambda o: struct.unpack_from(">H", data, o)[0]                  # noqa: E731
    cmap = next((struct.unpack_from(">II", data, 12 + 16 * i + 8) for i in range(u16(4))
                 if data[12 + 16 * i:16 + 16 * i] == b"cmap"), None)
    kody: set[int] = set()
    if not cmap:
        return kody
    off = cmap[0]
    for i in range(u16(off + 2)):
        s = off + struct.unpack_from(">I", data, off + 8 + 8 * i)[0]
        fmt = u16(s)
        if fmt == 4:
            seg = u16(s + 6) // 2
            ends, starts = s + 14, s + 16 + 2 * seg
            deltas, ranges = starts + 2 * seg, starts + 4 * seg
            for k in range(seg):
                a, b = u16(starts + 2 * k), u16(ends + 2 * k)
                delta, ro = struct.unpack_from(">h", data, deltas + 2 * k)[0], u16(ranges + 2 * k)
                for c in range(a, min(b, 0xFFFE) + 1):
                    g = (c + delta) & 0xFFFF if ro == 0 else u16(ranges + 2 * k + ro + 2 * (c - a))
                    if g:
                        kody.add(c)
        elif fmt == 12:
            for k in range(struct.unpack_from(">I", data, s + 12)[0]):
                a, b, _ = struct.unpack_from(">III", data, s + 16 + 12 * k)
                kody.update(range(a, b + 1))
    return kody


class GoogleFonts:
    """Kroje OFL z repo google/fonts przez git (bez API GitHuba, które ma limit zapytań): płytki klon bez plików
    w ROOT/google-fonts (same drzewa katalogów), plik kroju dociągany dopiero przy odczycie."""

    def __init__(self, repo: Path | None = None) -> None:
        self.repo = repo or ROOT / "google-fonts"
        self.odswiezone = False

    def _git(self, *args: str) -> subprocess.CompletedProcess:
        return subprocess.run(["git", "-C", str(self.repo), *args], capture_output=True)

    def pliki(self, rodzina: str, licencja: str = "ofl") -> list[str]:
        if not (self.repo / "HEAD").exists():
            self.repo.parent.mkdir(parents=True, exist_ok=True)
            run(["git", "clone", "--quiet", "--bare", "--depth=1", "--filter=blob:none", GOOGLE_FONTS_REPO, str(self.repo)])
            self.odswiezone = True
        out = self._git("ls-tree", "--name-only", "HEAD", f"{licencja}/{rodzina}/").stdout.decode()
        if not out and not self.odswiezone:                  # rodzina nowsza niż nasza kopia: raz odśwież
            self._git("fetch", "--quiet", "--depth=1", "origin", "+HEAD:HEAD")
            self.odswiezone = True
            out = self._git("ls-tree", "--name-only", "HEAD", f"{licencja}/{rodzina}/").stdout.decode()
        return [line.rsplit("/", 1)[-1] for line in out.splitlines()]

    def plik(self, rodzina: str, nazwa: str, licencja: str = "ofl") -> bytes:
        p = self._git("cat-file", "blob", f"HEAD:{licencja}/{rodzina}/{nazwa}")
        if p.returncode:
            raise OSError(p.stderr.decode().strip() or f"brak {licencja}/{rodzina}/{nazwa}")
        return p.stdout


def dopasuj_kroj(nazwa: str, pliki: list[str]) -> str | None:
    """Plik z katalogu google/fonts dla nazwy z fonts.css: dokładny, a inaczej zmienny (`Rodzina[wght].ttf`,
    z kursywą, gdy nazwa ją ma), a gdy go brak, statyczny o tym samym stylu (`-Bold`); nazwa bez stylu bierze
    Regular/Italic. Innej grubości nie podstawia (Black zamiast Regular zmieniłby wygląd po cichu)."""
    if nazwa in pliki:
        return nazwa
    kursywa = "italic" in nazwa.lower()
    ttf = sorted(p for p in pliki if p.lower().endswith((".ttf", ".otf")) and ("italic" in p.lower()) == kursywa)
    zmienne = [p for p in ttf if "[" in p]
    if zmienne:
        return zmienne[0]
    styl = re.search(r"-([A-Za-z]+)\.(?:ttf|otf)$", nazwa)
    kandydat = styl.group(1) if styl else ("Italic" if kursywa else "Regular")
    trafione = [p for p in ttf if p.rsplit(".", 1)[0].endswith("-" + kandydat)]
    if trafione:
        return trafione[0]
    return None if styl or len(ttf) != 1 else ttf[0]


def kroje(katalog: Path, zrodlo: GoogleFonts | None = None) -> list[str]:
    """Kroje wymienione w <katalog>/fonts.css, których nie ma obok: pobiera z github.com/google/fonts (OFL) razem
    z licencją i sprawdza polskie znaki w każdym. Zwraca uwagi; pusta lista = wszystko jest i ma polskie znaki."""
    css = (katalog / "fonts.css").read_text(encoding="utf-8")
    zrodlo = zrodlo or GoogleFonts()
    uwagi, katalogi = [], {}
    for nazwa in dict.fromkeys(re.findall(r"url\(\s*['\"]?([^'\")]+?)['\"]?\s*\)", css)):
        if "/" in nazwa or not nazwa.lower().endswith((".ttf", ".otf")):
            continue
        cel = katalog / nazwa
        if not cel.exists():
            rodzina = re.split(r"[-.\[]", nazwa)[0].lower()
            if rodzina not in katalogi:
                katalogi[rodzina] = zrodlo.pliki(rodzina)
            pliki = katalogi[rodzina]
            wybor = dopasuj_kroj(nazwa, pliki)
            if not wybor:
                uwagi.append(f"{nazwa}: nie ma go w google/fonts (ofl/{rodzina}); pobierz ręcznie albo zmień krój")
                continue
            cel.write_bytes(zrodlo.plik(rodzina, wybor))
            licencje = {p.name.lower() for p in katalog.glob("*.txt")}       # OFL-Rodzina.txt albo OFL.txt obok
            if "OFL.txt" in pliki and not licencje & {f"ofl-{rodzina}.txt", "ofl.txt"}:
                (katalog / f"OFL-{rodzina}.txt").write_bytes(zrodlo.plik(rodzina, "OFL.txt"))
            print(f"↓ {nazwa} ← google/fonts ofl/{rodzina}/{wybor}", flush=True)
        brak = [z for z in POLSKIE if ord(z) not in znaki_kroju(cel)]
        if brak:
            uwagi.append(f"{nazwa}: brak polskich znaków {''.join(brak)} (przeglądarka podstawi inny krój): "
                         "zmień krój na taki z polskimi znakami")
    return uwagi


MG_CJK = "assets/fonts/cjk/notosanssc/NotoSansSC-VF.ttf"   # jeden krój chiński zamiast tych spoza google/fonts
MG_BEZ_POBIERANIA = {"notoserifsc"}                         # 25 MB tylko na chińskie podpisy: zastępuje go MG_CJK


def kroje_mg(mg: Path, zrodlo: GoogleFonts | None = None) -> list[str]:
    """Kroje wzorów mg-styles-15 (autor nie dał plików, a bez nich część wzorów nie startuje): z fonts.css
    i ścieżek w kodzie wzorów (`/demos/<wzór>/…ttf`). Każdy, który jest w google/fonts (OFL albo Apache-2.0),
    pobiera z licencją obok; chińskie spoza google/fonts (licencje producentów: Alibaba, Huawei, Douyin…)
    to dowiązania do jednego Noto Sans SC. Nasze filmy piszemy po polsku, chiński krój wzoru jest tylko
    do obejrzenia. Zwraca uwagi o krojach, których nie ma skąd wziąć."""
    zrodlo = zrodlo or GoogleFonts()
    url = r"url\(\s*['\"]?(/[^'\")]+?\.(?:ttf|otf))['\"]?\s*\)"
    sciezki = re.findall(url, (mg / "assets/fonts/fonts.css").read_text(encoding="utf-8"))
    for kod in sorted((mg / "demos").glob("*/**/*")):
        if kod.suffix in (".html", ".js", ".mjs", ".css") and kod.is_file():
            sciezki += re.findall(r"['\"(](/demos/[^'\")]+?\.(?:ttf|otf))['\")]", kod.read_text(encoding="utf-8", errors="replace"))
    uwagi, zastepcze = [], []
    for sciezka in dict.fromkeys(sorted(sciezki, key=lambda s: s != "/" + MG_CJK)):     # najpierw krój zastępczy
        cel = mg / sciezka.lstrip("/")
        if cel.exists() or cel.is_symlink():
            continue
        grupa = cel.parent.parent.name
        rodzina = cel.parent.name if grupa in ("latin", "cjk") else re.split(r"[-.\[]", cel.name)[0].lower()
        wybor, licencja = None, "ofl"
        if rodzina not in MG_BEZ_POBIERANIA:
            for licencja in ("ofl", "apache"):
                wybor = dopasuj_kroj(cel.name, zrodlo.pliki(rodzina, licencja))
                if wybor:
                    break
        cel.parent.mkdir(parents=True, exist_ok=True)
        if wybor:
            cel.write_bytes(zrodlo.plik(rodzina, wybor, licencja))
            lic = "OFL.txt" if licencja == "ofl" else "LICENSE.txt"
            nazwa_lic = lic if grupa in ("latin", "cjk") else f"{lic[:-4]}-{rodzina}.txt"
            if not (cel.parent / nazwa_lic).exists():
                (cel.parent / nazwa_lic).write_bytes(zrodlo.plik(rodzina, lic, licencja))
            print(f"↓ {sciezka} ← google/fonts {licencja}/{rodzina}/{wybor}", flush=True)
        elif grupa == "cjk" and (mg / MG_CJK).exists():
            if WINDOWS:            # bez uprawnień do symlinków: twarde dowiązanie (ten sam dysk), a gdy nie wyjdzie, kopia
                try:
                    os.link(mg / MG_CJK, cel)
                except OSError:
                    shutil.copy2(mg / MG_CJK, cel)
            else:
                cel.symlink_to(os.path.relpath(mg / MG_CJK, cel.parent))
            zastepcze.append(cel.name)
        else:
            uwagi.append(f"{sciezka}: nie ma go w google/fonts; wzór narysuje go krojem zastępczym albo nie wystartuje")
    if zastepcze:
        print(f"↪ Noto Sans SC zamiast: {', '.join(zastepcze)}", flush=True)
    return uwagi


def rodziny_stylow(themes_js: str) -> list[str]:
    """Rodziny krojów stylów silnikjava z src/themes.js (`fonts: { hand: '"Kalam", "Caveat", cursive', … }`)."""
    out: list[str] = []
    for blok in re.findall(r"fonts:\s*\{([^}]*)\}", themes_js):
        out += re.findall(r'"([^"]+)"', blok)
    return list(dict.fromkeys(out))


def pliki_rodziny(pliki: list[str]) -> list[tuple[str, str]]:
    """(plik w google/fonts, grubość w @font-face) dla rodziny: krój zmienny (100 do 900) albo Regular i Bold; bez
    kursyw. Rodzina z jednym plikiem bez nazwy stylu (np. VT323-Regular) też wchodzi jako 400."""
    ttf = sorted(p for p in pliki if p.lower().endswith((".ttf", ".otf")) and "italic" not in p.lower())
    zmienne = [p for p in ttf if "[" in p]
    if zmienne:
        return [(zmienne[0], "100 900")]
    regular = next((p for p in ttf if p.rsplit(".", 1)[0].endswith("-Regular")), ttf[0] if len(ttf) == 1 else None)
    bold = next((p for p in ttf if p.rsplit(".", 1)[0].endswith("-Bold")), None)
    return [(p, w) for p, w in ((regular, "400"), (bold, "700")) if p]


def kroje_silnikjava(sj: Path, zrodlo: GoogleFonts | None = None) -> list[str]:
    """Kroje stylów silnikjava (autor ładuje je z Google Fonts przez sieć, a render ma działać offline): każda rodzina
    z src/themes.js z google/fonts (OFL albo Apache-2.0) do <klon>/kroje razem z licencją, krój zmienny albo Regular
    i Bold, i fonts.css z @font-face dla strony filmu (/_lib/silnikjava/kroje/fonts.css). fonts.css z tą samą listą
    rodzin i wszystkimi plikami = gotowe, bez sieci. Zwraca uwagi (rodzina, której nie ma, kroje bez polskich liter)."""
    katalog = sj / SILNIKJAVA_KROJE
    css_plik = katalog / "fonts.css"
    rodziny = rodziny_stylow((sj / "src" / "themes.js").read_text(encoding="utf-8"))
    naglowek = f"/* rodziny: {' | '.join(rodziny)} */"
    if css_plik.exists():
        css = css_plik.read_text(encoding="utf-8")
        if css.startswith(naglowek + "\n") and all((katalog / p).exists() for p in re.findall(r'url\("([^"]+)"\)', css)):
            return []
    zrodlo = zrodlo or GoogleFonts()
    katalog.mkdir(parents=True, exist_ok=True)
    uwagi, css = [], [naglowek]
    for rodzina in rodziny:
        nazwa_gf = re.sub(r"[^a-z0-9]", "", rodzina.lower())
        wybor, licencja = [], "ofl"
        for licencja in ("ofl", "apache"):
            wybor = pliki_rodziny(zrodlo.pliki(nazwa_gf, licencja))
            if wybor:
                break
        if not wybor:
            uwagi.append(f"{rodzina}: nie ma jej w google/fonts; styl weźmie następny krój ze swojej listy (zwykle Kalam)")
            continue
        for plik, waga in wybor:
            cel = katalog / plik.replace("[", "-").replace("]", "").replace(",", "-")
            if not cel.exists():
                cel.write_bytes(zrodlo.plik(nazwa_gf, plik, licencja))
                print(f"↓ {cel.name} ← google/fonts {licencja}/{nazwa_gf}/{plik}", flush=True)
            lic = "OFL.txt" if licencja == "ofl" else "LICENSE.txt"
            if not (katalog / f"{lic[:-4]}-{nazwa_gf}.txt").exists():
                (katalog / f"{lic[:-4]}-{nazwa_gf}.txt").write_bytes(zrodlo.plik(nazwa_gf, lic, licencja))
            brak = [z for z in POLSKIE if ord(z) not in znaki_kroju(cel)]
            if brak and waga != "700":
                uwagi.append(f"{rodzina}: bez polskich liter {''.join(brak)}; te litery rysuje następny krój stylu")
            css.append(f'@font-face{{font-family:"{rodzina}";src:url("{cel.name}");font-weight:{waga};font-display:block}}')
    css_plik.write_text("\n".join(css) + "\n", encoding="utf-8")
    return uwagi


def msys(sciezka: str) -> str:
    """Ścieżka Windows w zapisie Git Bash (MSYS): C:\\Users\\x → /c/Users/x."""
    m = re.match(r"([A-Za-z]):[\\/]?(.*)", sciezka)
    return (f"/{m.group(1).lower()}/{m.group(2)}" if m else sciezka).replace("\\", "/")


def dla_powloki(nazwa: str, wartosc: str) -> str:
    """Wartość zmiennej do `export` w bashu: na POSIX bez zmian; na Windows (Git Bash) ścieżki z „/”, a PATH w zapisie
    MSYS z „:”, bo bash nie rozumie „C:\\…;…”."""
    if not WINDOWS:
        return wartosc
    if nazwa == "PATH":
        return ":".join(msys(c) for c in wartosc.split(os.pathsep) if c)
    return wartosc.replace("\\", "/")


def uruchom(tool: str, polecenie: list[str]) -> int:
    """Polecenie ze zmiennymi narzędzia (env_for) bez `eval` w powłoce: tak samo w bashu, Git Bash, PowerShellu i cmd.
    `{NAZWA}` w argumentach (np. `{ANIM}/render.mjs`) to wartość zmiennej narzędzia, bo powłoka rozwija `$NAZWA`,
    zanim ta zmienna istnieje. Program z PATH tego środowiska (na Windows także .cmd i .exe); kod wyjścia polecenia."""
    zmienne = env_for(tool)
    env = {**os.environ, **zmienne}
    argv = [re.sub(r"\{([A-Z_][A-Z0-9_]*)\}", lambda m: zmienne.get(m.group(1), m.group(0)), a) for a in polecenie]
    return subprocess.run(bez_wsadu([program(argv[0], env.get("PATH")), *argv[1:]]), env=env).returncode


def main(argv: list[str] | None = None) -> int:
    args = argv if argv is not None else sys.argv[1:]
    if not args or args[0] in ("-h", "--help"):
        print(__doc__.strip())
        return 0
    cmd = args[0]
    if cmd == "sprawdz":
        print(json.dumps(status(), ensure_ascii=False, indent=1))
        return 0
    if cmd == "env":
        for k, v in env_for(args[1] if len(args) > 1 else "").items():
            print(f"export {k}={json.dumps(dla_powloki(k, v), ensure_ascii=False)}")
        return 0
    if cmd == "uruchom":
        narz, _, polecenie = args[1:2], args[2:3], args[3:]
        if args[2:3] != ["--"]:                              # bez „--”: wszystko po nazwie narzędzia to polecenie
            polecenie = args[2:]
        if not narz or not polecenie:
            raise SystemExit("uruchom <narzędzie> -- <polecenie> [argumenty]")
        return uruchom(narz[0], polecenie)
    if cmd == "kroje":
        if len(args) < 2:
            raise SystemExit("kroje <katalog z fonts.css>")
        try:
            uwagi = kroje(Path(args[1]))
        except (OSError, subprocess.CalledProcessError) as e:
            print(f"! nie mogę pobrać krojów z google/fonts: {e}", file=sys.stderr)
            return 1
        print("\n".join(f"! {u}" for u in uwagi) or "kroje gotowe, wszystkie z polskimi znakami")
        return 1 if uwagi else 0
    if cmd == "link":
        if len(args) < 2:
            raise SystemExit("link <katalog>")
        print(link(Path(args[1])).as_posix())
        return 0
    if cmd == "instaluj":
        what = args[1] if len(args) > 1 else "wszystko"
        steps = {"motion": [install_motion], "lemo": [install_lemo], "anidoodle": [install_anidoodle], "animacja": [install_animacja],
                 "remotion": [install_remotion], "shotcraft": [install_shotcraft], "html": [install_html],
                 "lottie": [install_lottie], "mg": [install_mg], "mgaudio": [install_mgaudio], "earshot": [install_earshot],
                 "huashu": [install_huashu], "silnikjava": [install_silnikjava],
                 "wszystko": [install_motion, install_html, install_anidoodle, install_animacja, install_lemo, install_shotcraft,
                              install_lottie, install_mg, install_huashu, install_silnikjava,
                              *([install_mgaudio] if dodatek("mgaudio") else []),
                              *([install_earshot] if dodatek("earshot") else [])]}.get(what)
        if not steps:
            raise SystemExit(f"instaluj: {' | '.join(TOOLS)} | wszystko")
        if not przegladarka():
            print("! " + (os.environ.get("JARVO_CHROME_BRAK")
                          or "Brak Google Chrome: zainstaluj go ze strony https://www.google.com/chrome."),
                  file=sys.stderr)
        for step in steps:
            step()
        print(json.dumps(status(), ensure_ascii=False, indent=1))
        return 0
    raise SystemExit(f"nieznane polecenie: {cmd}")


if __name__ == "__main__":
    sys.exit(main())
