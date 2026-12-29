#!/usr/bin/env python3
"""Animacja HTML albo Lottie → klatki, arkusz do oceny i wideo (przeglądarka z obrazu Hermesa albo Google Chrome
z systemu w instalacji natywnej Jarva, bez pobierania).

    python3 html_wideo.py klatki anim.html --czasy 0,1.5,3 [--preset iart] [--out katalog] [--arkusz arkusz.jpg]
    python3 html_wideo.py wideo  anim.html --dlugosc 6 [--fps 30] -o film.mp4 [--preset …] [--alfa] [--od 12.4]
    python3 html_wideo.py lottie scena/lottie.json [-o film.mp4|.mov|.webm|.gif] [--alfa] [--tlo "#101010"]
    python3 html_wideo.py lottie scena/lottie.json --klatki 0,45,89 --arkusz arkusz.jpg
    python3 html_wideo.py pomiar anim.html --dlugosc 6 [--preset jarvo] [--platforma tiktok] [--tryb pelny|szybki] [--napisy auto|tak|nie]
                                [--wyjatek "czas_czytania@Logo=znak marki, nie tekst do czytania"] [--json pomiar.json]
                                [--fakty fakty.json]
    python3 html_wideo.py aktualny anim.html [--raport pomiar.json]   # 0 = raport pełny, aktualny i bez błędów

pomiar: teksty z DOM i małe klatki w każdej próbce (10/s; szybki 4/s): czas czytania, tekst poza kadrem i pod UI
platformy, kontrast WCAG, kroje zastępcze, czarne przerwy, martwe odcinki, monotonny rytm, błędy JS i zasobów,
liczby na ekranie bez źródła w fakty.json (szczegóły: pomiar.py). Raport z odciskiem plików animacji: po każdej zmianie nieaktualny. Kod 1 = błędy.

Każda klatka to stan animacji w chwili t (uprząż czasu strony, nie zegar ścienny), więc wideo jest płynne
i powtarzalne niezależnie od szybkości maszyny. Uprząż: parametr w URL (--param t --jednostka s|ms|klatka;
strona czyta go przy wczytaniu i pauzuje) albo funkcja seek w JS (--seek "t => tl.seek(t)", bez przeładowań).
Presety (flagi je nadpisują):
  jarvo          nasz kontrakt (rodzaje-filmu/references/kontrakt-html.md): window.__seek(t), window.__ready,
                rozmiar z window.__W/__H, strona z lokalnego serwera: biblioteki z /_lib/ (three, gsap), bez CDN;
                /_lib/huashu/ = silnik huashu-art-motion (`narzedzia.py instaluj huashu`), /_lib/jarvo/huashu_pl.js;
                /_lib/silnikjava/ = silnik rysowanych filmów, /_lib/malarz/ = jego malarz (`narzedzia.py instaluj
                silnikjava`; strony robią rysowany.py i pracownia.py)
  huashu        strony silnika huashu-art-motion (index.html ?film=gallery|demos/<gramatyka>, clip.html):
                window.prepare(t) + renderFrame(t), gotowe: window.__ready, rozmiar z window.__size (domyślnie 1920×1080)
  iart          ?t=<s>, gotowe: window.__ready        (kinetic-typography, chart-animation, lower-thirds…)
  pixel2motion  ?t=<ms>, gotowe: window.__p2mReady, kadr #logo-root
  bang          window.OPENER.seek(t), ?clean=1, rozmiar z OPENER.W/H (bang-motion; zamiast snap/export-frames.mjs)
  livepanel     window.seek(t), ?manual, gotowe: window.__ready, rozmiar z #stage (żywy schemat: zywy_schemat.py strona)
  mg            wzory stylów motion design z mg-styles-15: window.renderAt(t) i animacje CSS ustawione na t,
                rozmiar z window.DEMO; /assets/, /demos/ z instalacji wzorów (`narzedzia.py instaluj mg`),
                /node_modules/ = wspólne biblioteki (three, d3, opentype.js, simplex-noise, topojson-client)
--subklatki N (wideo): motion blur, każda klatka to średnia N chwil między klatkami (N× dłużej).
--rownolegle N (wideo): klatki w N przeglądarkach naraz, każda swój odcinek osi; domyślnie samo (do 4, połowa
rdzeni, ~1 GB wolnej pamięci na przeglądarkę, co najmniej 24 klatki na przeglądarkę). Pełny render (wideo, lottie -o)
czeka na miejsce: najwyżej 2 naraz na maszynie, drugi tylko przy wolnej pamięci ≥ 30% (wideo_lib.miejsce_renderu).
--serwer: strona z http://127.0.0.1 (fetch plików obok, moduły ES, /_lib/ = wspólne node_modules narzędzi).
lottie: renderer Skottie z oficjalnego playera (canvaskit-wasm, `narzedzia.py instaluj lottie`), ten sam co w playerze.
Wyjście: .mp4 (H.264, yuv420p, zakres TV, faststart), .mov (ProRes; z --alfa 4444 z przezroczystością),
.webm (VP9; z --alfa przezroczyste), .gif. Wymaga: playwright w Pythonie (natywnie jest w venvie narzędzi Jarva,
w obrazie `narzedzia.py instaluj html`), ffmpeg. Natywnie klatki robocze leżą w cache Wideografa na dysku instalacji
(wl.katalog_roboczy), a przeglądarka dostaje fonts.conf Jarva.
"""

from __future__ import annotations

import argparse
import base64
import contextlib
import functools
import http.server
import json
import math
import os
import shutil
import socketserver
import sys
import threading
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from urllib.parse import parse_qsl, quote, unquote, urlencode, urlsplit, urlunsplit

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import narzedzia as nz  # noqa: E402
import wideo_lib as wl  # noqa: E402

# kroje OFL z polskimi znakami (kopia hq/web/fonts/kroje przy buildzie): strona ładuje /_lib/kroje/kroje.css
KROJE = next((p for p in (HERE / "kroje", HERE.parents[2] / "hq" / "web" / "fonts" / "kroje") if (p / "kroje.css").exists()), None)

BANG_SEEK = """async (t) => {
  const O = window.OPENER;
  if (O.seekFrame) { await O.seekFrame(t); O.seek(t); return; }
  O.seek(t);
  await new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)));
  O.seek(t);
}"""
MG_SEEK = """async (t) => {
  for (const a of document.getAnimations()) { try { a.pause(); a.currentTime = t * 1000; } catch (e) {} }
  if (typeof window.renderAt === 'function') await window.renderAt(t);
}"""
PRESETS: dict[str, dict] = {
    # ?render=1: strona nie odpala pętli podglądu (rAF z zegarem nadpisałby klatkę między seek a zrzutem)
    # seek nie zwraca wyniku __seek: oś GSAP to obiekt „thenable” (await czekałby na koniec zatrzymanej osi)
    "jarvo": {"seek": "async (t) => { const r = window.__seek(t); if (r instanceof Promise) await r; }",
             "gotowe": "window.__ready === true", "serwer": True,
             "query": {"render": "1"}, "rozmiar_js": "[window.__W || 1920, window.__H || 1080]"},
    "iart": {"param": "t", "jednostka": "s", "gotowe": "window.__ready === true"},
    "pixel2motion": {"param": "t", "jednostka": "ms", "gotowe": "window.__p2mReady === true", "selektor": "#logo-root"},
    "bang": {"seek": BANG_SEEK, "query": {"clean": "1"},
             "gotowe": "window.OPENER && window.OPENER.ready && (!window.OPENER.clipsReady || window.OPENER.clipsReady())",
             "rozmiar_js": "[window.OPENER.W || 1920, window.OPENER.H || 1080]"},
    # ?manual: szablon live-panel nie odpala pętli rAF; rozmiar płótna z #stage (canvas.width/height configu)
    # mg-styles-15: jak ich harness/render.mjs (renderAt + animacje CSS/WAAPI zatrzymane w chwili t)
    "mg": {"seek": MG_SEEK, "gotowe": "window.__ready === true", "serwer": True, "aliasy": "mg",
           "rozmiar_js": "[(window.DEMO || {}).width || 1920, (window.DEMO || {}).height || 1080]"},
    # huashu-art-motion: ich render.py robi to samo (prepare dociąga zasoby odcinka, renderFrame rysuje klatkę t)
    "huashu": {"seek": "async (t) => { if (window.prepare) await window.prepare(t); window.renderFrame(t); }",
               "gotowe": "window.__ready === true", "serwer": True, "query": {"render": "1"},
               "blad_startu": "window.__bootFailed", "rozmiar_js": "window.__size || [1920, 1080]"},
    "livepanel": {"seek": "(t) => { window.seek(t); }", "gotowe": "window.__ready === true", "query": {"manual": "1"},
                  "rozmiar_js": "[parseInt(document.getElementById('stage').style.width) || 1200, "
                                "parseInt(document.getElementById('stage').style.height) || 1500]"},
}
DEFAULTS = {"param": "t", "jednostka": "s", "gotowe": None, "seek": None, "selektor": None, "query": {},
            "rozmiar_js": None, "serwer": False, "aliasy": None, "blad_startu": None}
# --disable-accelerated-2d-canvas: płótno 2D rysowane na CPU. Na GPU (swiftshader) płótno tylko wyczyszczone (np. nakładka
# ze smugą, gdy nic nie leci) trafiało do zrzutu ze starą treścią sprzed dwóch klatek; szybkość renderu ta sama.
BROWSER_ARGS = ["--enable-webgl", "--ignore-gpu-blocklist", "--use-angle=swiftshader", "--enable-unsafe-swiftshader",
                "--disable-accelerated-2d-canvas",
                "--autoplay-policy=no-user-gesture-required", "--allow-file-access-from-files"]
RAF2 = "() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)))"
FONTS = "() => (document.fonts ? document.fonts.ready.then(() => true) : true)"
LOTTIE_ASSET_EXT = {".png", ".jpg", ".jpeg", ".webp", ".gif", ".svg", ".ttf", ".otf", ".ttc", ".woff", ".woff2"}
TIMEOUT_MS = 60_000
KROK_GOTOWOSCI_MS = 500         # gotowość sprawdzana co pół sekundy
PO_BLEDZIE_JS_MS = 3_000        # błąd JS, a strony dalej brak: koniec czekania po 3 s, nie po minucie
HZ_POMIARU = {"pelny": 10.0, "szybki": 4.0}
POSTEP = os.environ.get("JARVO_HTML_POSTEP") == "1"     # „klatka” na stdout po każdej klatce (projekt.py popraw-ujecie)


# ---------------------------------------------------------------- czyste funkcje (testowane bez przeglądarki)

def parse_times(text: str) -> list[float]:
    return [float(x) for x in text.replace(";", ",").split(",") if x.strip()]


def parse_size(text: str) -> tuple[int, int]:
    w, _, h = text.lower().partition("x")
    return int(w), int(h)


def page_url(src: str, query: dict) -> str:
    if "://" in src:
        base = src
    else:
        path = Path(src)
        if not path.exists():
            raise SystemExit(f"brak pliku: {src}")
        base = path.resolve().as_uri()
    parts = urlsplit(base)
    q = dict(parse_qsl(parts.query, keep_blank_values=True))
    q.update({k: str(v) for k, v in (query or {}).items()})
    return urlunsplit(parts._replace(query=urlencode(q)))


def time_value(t: float, unit: str, fps: float) -> str:
    if unit == "ms":
        return str(int(round(t * 1000)))
    if unit == "klatka":
        return str(int(round(t * fps)))
    return f"{t:.4f}".rstrip("0").rstrip(".") or "0"


def frame_times(duration: float, fps: float) -> list[float]:
    return [i / fps for i in range(max(1, int(round(duration * fps))))]


def subframe_times(times: list[float], fps: float, n: int) -> list[float]:
    """N chwil w obrębie każdej klatki (0, 1/n, … czasu klatki) do uśrednienia w motion blur."""
    return [t + k / (fps * n) for t in times for k in range(n)]


def ile_przegladarek(klatek: int, zadane: int | None = None, rdzenie: int | None = None, wolne_gb: float | None = None) -> int:
    """Przeglądarki naraz przy renderze klatek: `zadane` albo samo (do 4, połowa rdzeni, ~1 GB wolnej pamięci na
    przeglądarkę); każda dostaje co najmniej 24 klatki, bo jej start i wczytanie strony kosztują kilka sekund."""
    if not zadane:
        rdzenie = rdzenie or os.cpu_count() or 2
        wolne_gb = wl.wolna_pamiec()[1] if wolne_gb is None else wolne_gb
        zadane = min(4, max(1, rdzenie // 2), max(1, int(wolne_gb)))
    return max(1, min(zadane, klatek // 24 or 1))


def odcinki(times: list[float], names: list[str], n: int) -> list[tuple[list[float], list[str]]]:
    """Oś czasu na n kolejnych odcinków po równo (przeglądarka przewija swój odcinek po kolei, jak przy jednej)."""
    k = max(1, math.ceil(len(times) / max(1, n)))
    return [(times[i:i + k], names[i:i + k]) for i in range(0, len(times), k)]


def resolve_opts(preset: str | None, **flags) -> dict:
    """Preset + jawne flagi (None = nie podano) → komplet opcji."""
    if preset and preset not in PRESETS:
        raise SystemExit(f"nieznany preset {preset!r} ({' | '.join(PRESETS)})")
    opts = {**DEFAULTS, **(PRESETS.get(preset or "", {}))}
    query = {**opts["query"], **(flags.pop("query", None) or {})}     # --query dokłada, nie kasuje presetu
    opts.update({k: v for k, v in flags.items() if v is not None})
    opts["query"] = query
    return opts


def encode_cmd(pattern: str, fps: float, out: Path, alfa: bool) -> list[str]:
    head = ["ffmpeg", "-y", "-framerate", f"{fps:g}", "-i", pattern]
    ext = out.suffix.lower()
    if ext == ".mov":
        return head + ["-c:v", "prores_ks", "-profile:v", "4444" if alfa else "3",
                       "-pix_fmt", "yuva444p10le" if alfa else "yuv422p10le", str(out)]
    if ext == ".webm":
        return head + ["-c:v", "libvpx-vp9", "-b:v", "0", "-crf", "30", "-row-mt", "1",
                       "-pix_fmt", "yuva420p" if alfa else "yuv420p", str(out)]
    if ext == ".gif":
        return head + ["-vf", "split[a][b];[a]palettegen=reserve_transparent=1[p];[b][p]paletteuse", str(out)]
    if ext != ".mp4":
        raise SystemExit(f"nieobsługiwany format wyjścia {ext!r} (.mp4 | .mov | .webm | .gif)")
    if alfa:
        raise SystemExit("--alfa: MP4 (H.264) nie ma przezroczystości; użyj .mov (ProRes 4444) albo .webm")
    kod = wl.ed.koder_wideo(18)
    return ["ffmpeg", "-y", *kod.wejscie, "-framerate", f"{fps:g}", "-i", pattern,
            "-vf", kod.obraz(f"pad=ceil(iw/2)*2:ceil(ih/2)*2,{wl.TV_RANGE}"), *kod.wyjscie, "-movflags", "+faststart",
            str(out)]


def lottie_check(data: dict) -> list[str]:
    """Minimalny kontrakt pliku Lottie (text-to-lottie: v, fr, ip, op, w, h, nm, assets, layers; op wyłączne)."""
    problems = [f"brak pola {k!r}" for k in ("v", "fr", "ip", "op", "w", "h", "layers") if k not in data]
    if not problems:
        if not data["layers"]:
            problems.append("pusta lista layers")
        if float(data["op"]) <= float(data["ip"]):
            problems.append("op ≤ ip (animacja bez klatek)")
        if float(data["fr"]) <= 0:
            problems.append("fr ≤ 0")
    return problems


# ---------------------------------------------------------------- przeglądarka

def ensure_playwright() -> None:
    nz.wymagaj_playwright(__file__, "JARVO_HTML_REEXEC")
    # brak Google Chrome: jedno zdanie z poleceniem instalacji, zanim ruszy Playwright (wyjście z jego wnętrza kończyło
    # się śladem TargetClosedError z wątków Playwrighta zamiast tego zdania)
    nz.wymagaj_przegladarki()


def launch(p):
    """Chrome headless (--headless=new): natywnie Google Chrome z systemu (nz.wymagaj_przegladarki: CHROME_PATH),
    w obrazie rewizja Hermesa, bez pobierania. Środowisko z wl.env_przegladarki: natywnie fonts.conf Jarva (Inter,
    DejaVu, Noto i emoji dla fontconfig na Linuksie) i TMPDIR Chrome w krótkim katalogu (gniazdo SingletonSocket
    mieści się w limicie ścieżki także z katalogu zadania)."""
    return p.chromium.launch(args=BROWSER_ARGS, executable_path=nz.wymagaj_przegladarki(),
                             env=wl.env_przegladarki(wl.env_krojow()))


def _page(browser, size: tuple[int, int], scale: float, errors: list[str]):
    page = browser.new_page(viewport={"width": size[0], "height": size[1]}, device_scale_factor=scale)
    page.on("pageerror", lambda e: errors.append(str(e)))
    page.on("response", lambda r: errors.append(f"brak pliku {urlsplit(r.url).path} (HTTP {r.status})")
            if r.status >= 400 and not r.url.endswith("/favicon.ico") else None)
    page.set_default_timeout(TIMEOUT_MS)
    return page


def czekaj_gotowe(page, warunek: str, errors: list[str], blad_startu: str | None = None) -> None:
    """Czeka na gotowość strony; gdy nie przyjdzie, mówi dlaczego (błędy JS, brakujące pliki), a nie sam timeout.
    Błąd JS (nie brak pliku) bez gotowości przez PO_BLEDZIE_JS_MS kończy czekanie od razu: strona już nie wstanie.
    `blad_startu` (JS): komunikat strony, która sama złapała swój błąd startu (huashu: window.__bootFailed)."""
    from playwright.sync_api import TimeoutError as PlaywrightTimeout
    krokow, po_bledzie, blad_w = TIMEOUT_MS // KROK_GOTOWOSCI_MS, PO_BLEDZIE_JS_MS // KROK_GOTOWOSCI_MS, None
    for n in range(1, krokow + 1):
        try:
            page.wait_for_function(warunek, timeout=KROK_GOTOWOSCI_MS)
            return
        except PlaywrightTimeout:
            pass
        if blad_startu and (msg := page.evaluate(f"() => {blad_startu}")):
            raise SystemExit(f"strona nie wstała: {str(msg)[:400]}")
        if blad_w is None and any(not e.startswith("brak pliku ") for e in errors):
            blad_w = n
        if n == krokow or (blad_w is not None and n - blad_w >= po_bledzie):
            powody = "; ".join(e[:200] for e in dict.fromkeys(errors)) or "bez błędów JS i brakujących plików"
            raise SystemExit(f"strona nie jest gotowa po {n * KROK_GOTOWOSCI_MS / 1000:g} s ({warunek}): {powody}")


def capture(src: str, times: list[float], names: list[str], out_dir: Path, o: dict, fps: float, size: tuple[int, int],
            size_explicit: bool, scale: float, alfa: bool, wait_ms: int) -> list[Path]:
    from playwright.sync_api import sync_playwright

    out_dir.mkdir(parents=True, exist_ok=True)
    frames: list[Path] = []
    errors: list[str] = []

    def settle(page) -> None:
        if o["gotowe"]:
            czekaj_gotowe(page, o["gotowe"], errors, o["blad_startu"])
        page.evaluate(FONTS)
        page.evaluate(RAF2)

    httpd = None
    if o["serwer"] and "://" not in src:          # strona z lokalnego serwera: fetch, moduły ES, /_lib/
        page_file = Path(src).resolve()
        if not page_file.exists():
            raise SystemExit(f"brak pliku: {src}")
        httpd = serve(page_file.parent, lib=True, alias=aliasy(o))
        src = f"http://127.0.0.1:{httpd.server_address[1]}/{quote(page_file.name)}"
    try:
        _run_capture(sync_playwright, src, times, names, out_dir, o, fps, size, size_explicit, scale, alfa, wait_ms,
                     frames, errors, settle)
    finally:
        if httpd:
            httpd.shutdown()
    for e in dict.fromkeys(errors):
        print(f"  ! strona: {e[:300]}", file=sys.stderr)
    return frames


def capture_rownolegle(src: str, times: list[float], names: list[str], out_dir: Path, o: dict, fps: float,
                       size: tuple[int, int], size_explicit: bool, scale: float, alfa: bool, wait_ms: int, n: int) -> list[Path]:
    """capture() w n przeglądarkach naraz: każda w swoim wątku z własnym Playwright i swoim odcinkiem osi czasu.
    Klatki są te same co z jednej przeglądarki (stan strony w chwili t, nie zegar), więc film też."""
    kawalki = odcinki(times, names, n)
    if len(kawalki) == 1:
        return capture(src, times, names, out_dir, o, fps, size, size_explicit, scale, alfa, wait_ms)
    with ThreadPoolExecutor(len(kawalki)) as ex:
        wyniki = list(ex.map(lambda k: capture(src, k[0], k[1], out_dir, o, fps, size, size_explicit, scale, alfa, wait_ms),
                             kawalki))
    return [f for w in wyniki for f in w]


def zrzut_cdp(page):
    """Zrzut całej strony prosto z Chromium (CDP, PNG z optimizeForSpeed): ten sam obraz co page.screenshot piksel
    w piksel, ok. 4× szybciej (1080p w kontenerze: ~0,2 s zamiast ~0,8 s na klatkę), plik ~2× większy (klatki
    robocze i tak znikają po złożeniu filmu). None = sesja CDP niedostępna, wtedy zwykły page.screenshot."""
    try:
        cdp = page.context.new_cdp_session(page)
    except Exception:
        return None
    return lambda path: Path(path).write_bytes(base64.b64decode(
        cdp.send("Page.captureScreenshot", {"format": "png", "optimizeForSpeed": True})["data"]))


def zrzut_na_dysk(klatek: int, size: tuple[int, int], skala: float, wolne: int) -> bool:
    """Czy klatki filmu zmieszczą się szybkim zrzutem (PNG lżej ściśnięty, do ~2 B na piksel; 1080p ~3–4 MB).
    Nie: zwykły zrzut (~1 B na piksel, wolniej) albo przerwa z liczbami, gdy i tak się nie zmieszczą."""
    px = klatek * size[0] * size[1] * skala ** 2
    zapas = 0.5e9
    if wolne >= 2 * px + zapas:
        return True
    if wolne >= px + zapas:
        return False
    raise SystemExit(f"za mało miejsca na klatki ({klatek}): potrzeba ok. {(px + zapas) / 1e9:.1f} GB, wolne "
                     f"{wolne / 1e9:.1f} GB; skróć film, zmniejsz --rozmiar/--skala albo zwolnij miejsce")


def _run_capture(sync_playwright, src, times, names, out_dir, o, fps, size, size_explicit, scale, alfa, wait_ms,
                 frames, errors, settle) -> None:
    with sync_playwright() as p:
        browser = launch(p)
        page = _page(browser, size, scale, errors)
        lekki = o["selektor"] or alfa or o.get("zrzut_lekki")          # kadr elementu, alfa, mało miejsca na dysku
        szybki = None if lekki else zrzut_cdp(page)
        if o["seek"]:
            page.goto(page_url(src, o["query"]), wait_until="load")
            settle(page)
            if o["rozmiar_js"] and not size_explicit:
                w, h = page.evaluate(f"() => {o['rozmiar_js']}")
                page.set_viewport_size({"width": int(w), "height": int(h)})
                page.evaluate(RAF2)
        for t, name in zip(times, names):
            if o["seek"]:
                page.evaluate(o["seek"], t)
                page.evaluate(RAF2)
            else:
                page.goto(page_url(src, {**o["query"], o["param"]: time_value(t, o["jednostka"], fps)}), wait_until="load")
                settle(page)
            if wait_ms:
                page.wait_for_timeout(wait_ms)
            path = out_dir / name
            if szybki:
                szybki(path)
            else:
                target = page.locator(o["selektor"]).first if o["selektor"] else page
                target.screenshot(path=str(path), omit_background=alfa)
            frames.append(path)
            if POSTEP:                                   # pasek postępu renderu ujęcia w edytorze HQ (popraw-ujecie --postep)
                sys.stdout.write("klatka\n")
                sys.stdout.flush()
        browser.close()


def sheet(frames: list[Path], labels: list[str], out: Path, width: int = 1600) -> Path:
    """Arkusz klatek z etykietami czasu (przezroczystość na szarym tle) do oceny okiem (vision)."""
    from PIL import Image, ImageDraw

    ims = []
    for f in frames:
        im = Image.open(f)
        if im.mode in ("RGBA", "LA", "P"):
            base = Image.new("RGBA", im.size, "#808080")
            base.alpha_composite(im.convert("RGBA"))
            im = base
        ims.append(im.convert("RGB"))
    n = len(ims)
    cols = min(n, 4 if ims[0].width >= ims[0].height else 6)
    rows = math.ceil(n / cols)
    cw = width // cols
    ch = max(1, int(cw * ims[0].height / ims[0].width))
    lab = 24
    canvas = Image.new("RGB", (cw * cols, (ch + lab) * rows), "#1c1c1c")
    draw = ImageDraw.Draw(canvas)
    for i, (im, label) in enumerate(zip(ims, labels)):
        x, y = (i % cols) * cw, (i // cols) * (ch + lab)
        canvas.paste(im.resize((cw, ch)), (x, y + lab))
        draw.text((x + 6, y + 5), label, fill="#ffffff")
    out.parent.mkdir(parents=True, exist_ok=True)
    canvas.save(out, quality=88)
    return out


def blend(paths: list[Path], out: Path, alfa: bool) -> Path:
    """Średnia podklatek (motion blur jak migawka 360°)."""
    import numpy as np
    from PIL import Image

    acc = None
    for p in paths:
        a = np.asarray(Image.open(p).convert("RGBA"), dtype=np.float32)
        acc = a if acc is None else acc + a
    img = Image.fromarray(np.clip(acc / len(paths) + 0.5, 0, 255).astype("uint8"), "RGBA")
    (img if alfa else img.convert("RGB")).save(out)
    return out


def encode(frames_dir: Path, fps: float, out: Path, alfa: bool) -> Path:
    out.parent.mkdir(parents=True, exist_ok=True)
    wl.run(encode_cmd(str(frames_dir / "f%05d.png"), fps, out, alfa))
    return out


# ---------------------------------------------------------------- Lottie (Skottie z oficjalnego playera)

LOTTIE_PAGE = """<!doctype html>
<html><head><meta charset="utf-8">
<style>html,body{margin:0;background:__BG__}canvas{display:block}</style></head>
<body><canvas id="c"></canvas>
<script src="/ck/canvaskit.js"></script>
<script>
(async () => {
  try {
    const CK = await CanvasKitInit({ locateFile: (f) => '/ck/' + f });
    const json = await (await fetch('/scene/' + encodeURIComponent(__NAME__))).text();
    const assets = {};
    for (const a of __ASSETS__) assets[a] = await (await fetch('/scene/' + encodeURIComponent(a))).arrayBuffer();
    const anim = CK.MakeManagedAnimation(json, assets);
    if (!anim) throw new Error('Skottie nie wczytał animacji (zły JSON albo nieobsługiwana funkcja)');
    const size = anim.size();
    const el = document.getElementById('c');
    el.width = Math.round(size[0] * __SCALE__);
    el.height = Math.round(size[1] * __SCALE__);
    const surface = CK.MakeSWCanvasSurface(el);
    const cv = surface.getCanvas();
    const rect = CK.LTRBRect(0, 0, el.width, el.height);
    window.__lottie = { fps: anim.fps(), frames: Math.round(anim.duration() * anim.fps()), w: el.width, h: el.height };
    window.__seek = (f) => { cv.clear(CK.TRANSPARENT); anim.seekFrame(f); anim.render(cv, rect); surface.flush(); };
    window.__seek(0);
    window.__ready = true;
  } catch (e) { window.__error = String((e && e.stack) || e); }
})();
</script></body></html>
"""


class _Quiet(http.server.SimpleHTTPRequestHandler):
    extensions_map = {**http.server.SimpleHTTPRequestHandler.extensions_map, ".wasm": "application/wasm",
                      ".js": "text/javascript", ".mjs": "text/javascript", ".json": "application/json"}
    lib_root: Path | None = None      # /_lib/… → wspólne node_modules narzędzi (three, gsap)
    jarvo_root: Path | None = None    # /_lib/jarvo/… → nasze moduły (ruch.js, kreska.js…)
    kroje_root: Path | None = None    # /_lib/kroje/… → kroje OFL z polskimi znakami (kroje.css, te same co edytor HQ)
    huashu_root: Path | None = None   # /_lib/huashu/… → silnik huashu-art-motion (scripts/engine: lib, scenes, clips)
    silnikjava_root: Path | None = None   # /_lib/silnikjava/… → silnik rysowanych filmów (src/, kroje stylów)
    malarz_root: Path | None = None   # /_lib/malarz/… → malarz silnikjava (pracownia, lib), adres bez .claude/
    aliasy: dict[str, Path] = {}      # preset mg: /assets/, /demos/, /node_modules/ spoza katalogu strony

    def translate_path(self, path: str) -> str:
        clean = unquote(urlsplit(path).path)
        if self.lib_root is not None and clean.startswith("/_lib/"):
            root, rel = self.lib_root.resolve(), clean[len("/_lib/"):]
            if self.jarvo_root is not None and rel.startswith("jarvo/"):
                root, rel = self.jarvo_root.resolve(), rel[len("jarvo/"):]
            elif self.kroje_root is not None and rel.startswith("kroje/"):
                root, rel = self.kroje_root.resolve(), rel[len("kroje/"):]
            elif self.huashu_root is not None and rel.startswith("huashu/"):
                root, rel = self.huashu_root.resolve(), rel[len("huashu/"):]
            elif self.silnikjava_root is not None and rel.startswith("silnikjava/"):
                root, rel = self.silnikjava_root.resolve(), rel[len("silnikjava/"):]
            elif self.malarz_root is not None and rel.startswith("malarz/"):
                root, rel = self.malarz_root.resolve(), rel[len("malarz/"):]
            target = (root / rel).resolve()
            return str(target) if root in target.parents else str(root / "__poza_lib__")
        for prefiks, katalog in self.aliasy.items():
            if clean.startswith(prefiks):
                root = katalog.resolve()
                target = (root / clean[len(prefiks):]).resolve()
                return str(target) if root in target.parents else str(root / "__poza_aliasu__")
        return super().translate_path(path)

    def log_message(self, *args) -> None:  # noqa: D401 - cisza w logach
        pass


def aliasy(o: dict) -> dict[str, Path]:
    """Ścieżki spoza katalogu strony, których szuka preset: mg = wzory z instalacji mg-styles-15 i ich biblioteki."""
    if o.get("aliasy") == "mg":
        return {"/node_modules/": nz.NODE / "node_modules", "/assets/": nz.MGSTYLES / "assets", "/demos/": nz.MGSTYLES / "demos"}
    return {}


class _Serwer(http.server.ThreadingHTTPServer):
    """Miejsce dla wszystkich połączeń, które Chrome i kilka stron naraz otworzą w jednej chwili (przy domyślnych pięciu
    Windows i macOS odrzucają resztę i klatka powstaje bez części plików), i bez pytania DNS o nazwę komputera."""
    request_queue_size = 128

    def server_bind(self) -> None:
        socketserver.TCPServer.server_bind(self)
        self.server_name, self.server_port = self.server_address[:2]


def serve(root: Path, lib: bool = False, alias: dict[str, Path] | None = None) -> http.server.ThreadingHTTPServer:
    """Serwer plików `root` na 127.0.0.1 (losowy port). `lib`: /_lib/ = wspólne node_modules narzędzi i nasze moduły;
    `alias`: prefiks ścieżki URL → katalog spoza `root` (zamiast dowiązań, których Windows bez uprawnień nie tworzy)."""
    if lib:
        handler = type("_Lib", (_Quiet,), {"lib_root": nz.NODE / "node_modules", "jarvo_root": nz.sync_jarvo_js(),
                                           "kroje_root": KROJE, "huashu_root": nz.HUASHU / "scripts" / "engine",
                                           "silnikjava_root": nz.SILNIKJAVA, "malarz_root": nz.MALARZ,
                                           "aliasy": alias or {}})
    else:
        handler = type("_Alias", (_Quiet,), {"aliasy": alias}) if alias else _Quiet
    httpd = _Serwer(("127.0.0.1", 0), functools.partial(handler, directory=str(root)))
    threading.Thread(target=httpd.serve_forever, daemon=True).start()
    return httpd


def lottie_render(src: Path, frames_sel: list[float] | None, fps_out: float | None, out_dir: Path, alfa: bool,
                  bg: str, scale: float) -> tuple[list[Path], list[str], dict]:
    from playwright.sync_api import sync_playwright

    ck = nz.canvaskit_dir()
    if not (ck / "canvaskit.js").exists():
        raise SystemExit("brak playera Lottie (canvaskit): python3 $HERMES_HOME/scripts/narzedzia.py instaluj lottie")
    data = json.loads(src.read_text(encoding="utf-8"))
    problems = lottie_check(data)
    if problems:
        raise SystemExit(f"{src}: " + "; ".join(problems))
    scene = src.parent
    assets = sorted(p.name for p in scene.iterdir()
                    if p.is_file() and p.name not in (src.name, "controls.json") and p.suffix.lower() in LOTTIE_ASSET_EXT)
    tmp = wl.katalog_roboczy("jarvo-lottie-")
    httpd = None
    try:
        html = (LOTTIE_PAGE.replace("__BG__", "transparent" if alfa else bg).replace("__NAME__", json.dumps(src.name))
                .replace("__ASSETS__", json.dumps(assets)).replace("__SCALE__", f"{scale:g}"))
        (tmp / "index.html").write_text(html, encoding="utf-8")
        # player i scena pod /ck/ i /scene/ jako aliasy serwera (nie dowiązania w katalogu tymczasowym: te na Windows
        # wymagają uprawnień administratora)
        httpd = serve(tmp, alias={"/ck/": ck, "/scene/": scene})
        url = f"http://127.0.0.1:{httpd.server_address[1]}/index.html"
        out_dir.mkdir(parents=True, exist_ok=True)
        errors: list[str] = []
        with sync_playwright() as p:
            browser = launch(p)
            page = _page(browser, (64, 64), 1.0, errors)
            page.goto(url, wait_until="load")
            page.wait_for_function("window.__ready === true || !!window.__error", timeout=TIMEOUT_MS)
            err = page.evaluate("() => window.__error || null")
            if err:
                raise SystemExit(f"Skottie: {err}")
            info = page.evaluate("() => window.__lottie")
            page.set_viewport_size({"width": int(info["w"]), "height": int(info["h"])})
            if frames_sel is not None:
                sel = frames_sel
            else:
                fps = fps_out or info["fps"]
                sel = [i * info["fps"] / fps for i in range(max(1, int(round(info["frames"] * fps / info["fps"]))))]
            paths, labels = [], []
            for i, f in enumerate(sel):
                page.evaluate("(f) => window.__seek(f)", f)
                path = out_dir / f"f{i:05d}.png"
                page.locator("#c").screenshot(path=str(path), omit_background=alfa)
                paths.append(path)
                labels.append(f"klatka {f:g}")
            browser.close()
        for e in dict.fromkeys(errors):
            print(f"  ! błąd JS: {e[:300]}", file=sys.stderr)
        return paths, labels, info
    finally:
        if httpd:
            httpd.shutdown()
        shutil.rmtree(tmp, ignore_errors=True)


# ---------------------------------------------------------------- pomiar animacji (DOM + klatki)

def zmierz(src: str, o: dict, dlugosc: float, hz: float, size: tuple[int, int], size_explicit: bool,
           wait_ms: int) -> dict:
    """Próbki co 1/hz s: teksty z DOM (pomiar.SONDA_JS) + mała klatka JPEG; na końcu dostępność krojów."""
    import pomiar as pm
    from playwright.sync_api import sync_playwright

    errors: list[str] = []
    failed: list[str] = []
    httpd = None
    if o["serwer"] and "://" not in src:
        page_file = Path(src).resolve()
        if not page_file.exists():
            raise SystemExit(f"brak pliku: {src}")
        httpd = serve(page_file.parent, lib=True, alias=aliasy(o))
        src = f"http://127.0.0.1:{httpd.server_address[1]}/{quote(page_file.name)}"
    times = [i / hz for i in range(max(1, int(math.floor(dlugosc * hz + 1e-9))))]
    probki, jpgs, prev, rodziny, miniatury = [], {}, None, set(), []
    try:
        with sync_playwright() as p:
            browser = launch(p)
            page = _page(browser, size, 1.0, errors)
            page.on("requestfailed", lambda r: failed.append(f"{r.url} ({r.failure})"))
            page.on("response", lambda r: failed.append(f"{r.url} (HTTP {r.status})") if r.status >= 400 else None)

            def settle() -> None:
                if o["gotowe"]:
                    czekaj_gotowe(page, o["gotowe"], errors, o["blad_startu"])
                page.evaluate(FONTS)
                page.evaluate(RAF2)
            if o["seek"]:
                page.goto(page_url(src, o["query"]), wait_until="load")
                settle()
                if o["rozmiar_js"] and not size_explicit:
                    w, h = page.evaluate(f"() => {o['rozmiar_js']}")
                    page.set_viewport_size({"width": int(w), "height": int(h)})
                    page.evaluate(RAF2)
            for t in times:
                if o["seek"]:
                    page.evaluate(o["seek"], t)
                    page.evaluate(RAF2)
                else:
                    page.goto(page_url(src, {**o["query"], o["param"]: time_value(t, o["jednostka"], 30)}), wait_until="load")
                    settle()
                if wait_ms:
                    page.wait_for_timeout(wait_ms)
                d = page.evaluate(pm.SONDA_JS)
                jpg = page.screenshot(type="jpeg", quality=60)
                luma, zmiana, ruch, prev = pm.luma_i_zmiana(jpg, prev)
                miniatury.append(bytes(prev))
                for x in d["teksty"]:
                    first = x["family"].split(",")[0].strip().strip("'\"")
                    if first and first.lower() not in pm.GENERYCZNE:
                        rodziny.add(first)
                probki.append({"t": round(t, 4), "W": d["W"], "H": d["H"], "teksty": d["teksty"], "luma": round(luma, 4),
                               "zmiana": None if zmiana is None else round(zmiana, 5),
                               "ruch": None if ruch is None else round(ruch, 4), "obiekt": pm.obiekt_glowny(jpg)})
                if d["teksty"]:
                    jpgs[len(probki) - 1] = jpg
            for p_, r_ in zip(probki, pm.ruch_kadru(miniatury)):
                p_.update(r_)
            czcionki = page.evaluate(pm.CZCIONKI_JS, sorted(rodziny))
            rozmiar = [page.viewport_size["width"], page.viewport_size["height"]]
            browser.close()
    finally:
        if httpd:
            httpd.shutdown()
    return {"probki": probki, "jpgs": jpgs, "czcionki": czcionki, "bledy_js": [e for e in dict.fromkeys(errors) if not e.startswith("brak pliku ")],
            "zasoby": [f for f in dict.fromkeys(failed) if not f.split(" (")[0].endswith("/favicon.ico")], "rozmiar": rozmiar}


def raport_pomiaru(anim: Path, wynik: dict, ustawienia: dict, tryb: str, hz: float, wyjatki_: list[dict]) -> dict:
    import pomiar as pm
    probki = wynik["probki"]
    # tło pod każdym tekstem: klatka z połowy chwil, gdy cały tekst jest dobrze widoczny
    tla, chwile = {}, {}
    for i, p in enumerate(probki):
        for x in p["teksty"]:
            if x["a"] >= 0.6 and len(x["seen"]) >= len(x["full"]) * 0.98 and i in wynik["jpgs"]:
                chwile.setdefault(x["id"], []).append((i, x))
    for tid, lista in chwile.items():
        i, x = lista[len(lista) // 2]
        bg = pm.tlo_wokol(wynik["jpgs"][i], (x["x0"], x["y0"], x["x1"], x["y1"]))
        if bg:
            tla[tid] = (bg, probki[i]["t"])
    ust = pm.analiza(probki, ustawienia["dlugosc"], hz, ustawienia.get("platforma"), ustawienia.get("jezyk", "pl"), tla,
                     napisy=bool(ustawienia.get("napisy")))
    if ustawienia.get("fakty"):
        ust += pm.liczby_ekranu(probki, hz, json.loads(Path(ustawienia["fakty"]["plik"]).read_text(encoding="utf-8")))
    teksty_rodzin: dict[str, list[str]] = {}
    for p in probki:
        for x in p["teksty"]:
            teksty_rodzin.setdefault(x["family"].split(",")[0].strip().strip("'\""), []).append(x["full"])
    for r in wynik["czcionki"]["brak"] + [b for b in wynik["czcionki"]["bledne"] if b not in wynik["czcionki"]["brak"]]:
        przyklad = (teksty_rodzin.get(r) or [""])[0][:40]
        ust.append({"kod": "czcionka_zastepcza", "waga": "blad", "opis": f"krój „{r}” niedostępny (np. „{przyklad}”): render użyje zastępczego",
                    "poprawka": "dołącz plik kroju obok strony (@font-face, lokalnie) albo użyj kroju z brand kitu", "od": 0.0,
                    "do": ustawienia["dlugosc"], "tekst": przyklad})
    for e in wynik["bledy_js"][:5]:
        ust.append({"kod": "blad_js", "waga": "blad", "opis": f"błąd JavaScript: {e[:160]}", "poprawka": "napraw skrypt animacji",
                    "od": 0.0, "do": ustawienia["dlugosc"]})
    for z in wynik["zasoby"][:8]:
        ust.append({"kod": "zasob", "waga": "blad", "opis": f"nie wczytano: {z[:160]}", "poprawka": "plik lokalnie obok strony, bez CDN",
                    "od": 0.0, "do": ustawienia["dlugosc"]})
    pm.zastosuj_wyjatki(ust, wyjatki_)
    import datetime as _dt
    return {"plik": anim.as_posix(), "kiedy": _dt.datetime.now().isoformat(timespec="seconds"), "ustawienia": ustawienia,
            "odcisk": pm.odcisk(anim, ustawienia), "rozmiar": wynik["rozmiar"],
            "pokrycie": {"tryb": tryb, "hz": hz, "probek": len(probki), "od": 0.0, "do": ustawienia["dlugosc"], "pelne": tryb == "pelny"},
            "teksty": len({x["id"] for p in probki for x in p["teksty"]}), "czcionki_brak": wynik["czcionki"]["brak"],
            "wyjatki": wyjatki_, "ustalenia": ust, "werdykt": pm.werdykt(ust)}


def _raport_path(zrodlo: str, raport: str | None) -> Path:
    return Path(raport) if raport else Path(zrodlo).resolve().parent / "pomiar.json"


# ---------------------------------------------------------------- CLI

def _html_opts(a) -> dict:
    query = dict(parse_qsl(a.query)) if a.query else None
    return resolve_opts(a.preset, param=a.param, jednostka=a.jednostka, gotowe=a.gotowe, seek=a.seek,
                        selektor=a.selektor, query=query, serwer=True if a.serwer else None)


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    for name in ("klatki", "wideo", "pomiar"):
        s = sub.add_parser(name)
        s.add_argument("zrodlo", help="plik .html albo URL (http://127.0.0.1:…)")
        s.add_argument("--preset", choices=sorted(PRESETS))
        s.add_argument("--param", help="nazwa parametru czasu w URL (domyślnie t)")
        s.add_argument("--jednostka", choices=["s", "ms", "klatka"])
        s.add_argument("--gotowe", help="wyrażenie JS: strona gotowa do zrzutu (np. window.__ready === true)")
        s.add_argument("--seek", help="funkcja JS ustawiająca czas bez przeładowania, np. \"t => tl.seek(t)\"")
        s.add_argument("--selektor", help="zrzut tylko tego elementu (CSS), np. #stage")
        s.add_argument("--query", help="dodatkowe parametry URL, np. clean=1&lang=pl")
        s.add_argument("--rozmiar", help="okno przeglądarki SZERxWYS (domyślnie 1920x1080; 9:16 → 1080x1920)")
        s.add_argument("--skala", type=float, default=1.0, help="gęstość pikseli (2 = ostrzej, 4× więcej pikseli)")
        s.add_argument("--alfa", action="store_true", help="przezroczyste tło (.mov / .webm / PNG)")
        s.add_argument("--fps", type=float, default=30.0)
        s.add_argument("--czekaj", type=int, default=0, help="dodatkowe ms po ustawieniu czasu (animacje CSS z opóźnieniem)")
        s.add_argument("--serwer", action="store_true", help="strona z lokalnego serwera (fetch, moduły ES, /_lib/)")
        if name != "pomiar":
            s.add_argument("--od", type=float, default=0.0, help="początek odcinka osi strony w s (klatki: --czasy liczone "
                           "od niego; wideo: render [od, od+dlugosc], np. jedno ujęcie do podmiany w projekcie)")
        if name == "pomiar":
            s.add_argument("--dlugosc", type=float, required=True, help="sekundy (cały film)")
            s.add_argument("--tryb", choices=sorted(HZ_POMIARU), default="pelny", help="pelny 10 próbek/s (do oddania), szybki 4/s")
            s.add_argument("--platforma", help="tiktok | ig-reel | yt-shorts | youtube…: strefy UI platformy jako błędy")
            s.add_argument("--jezyk", default="pl", help="tempo czytania (pl, en)")
            s.add_argument("--napisy", choices=["auto", "tak", "nie"], default="auto", help="film dostanie napisy lektora: "
                           "tekst w ich pasie = błąd (auto: obok strony os_czasu.json, *.slowa.json, *.srt albo lektor*.wav)")
            s.add_argument("--wyjatek", action="append", default=[], help="KOD[@fragment tekstu]=powód (świadomy wyjątek)")
            s.add_argument("--json", help="raport (domyślnie pomiar.json obok animacji) + pomiar.md")
            s.add_argument("--fakty", help="brief Sherlocka: liczby na ekranie muszą mieć w nim źródło (domyślnie "
                           "fakty.json obok strony albo katalog wyżej)")
        elif name == "klatki":
            s.add_argument("--czasy", required=True, help="sekundy po przecinku, np. 0,1.5,3")
            s.add_argument("--out", default="out/wideo/klatki")
            s.add_argument("--arkusz", help="JPG z klatkami i czasami (do vision_analyze)")
        else:
            s.add_argument("--dlugosc", type=float, required=True, help="sekundy")
            s.add_argument("-o", "--wyjscie", required=True, help="film .mp4 | .mov | .webm | .gif")
            s.add_argument("--arkusz", help="dodatkowo arkusz ~12 klatek z filmu")
            s.add_argument("--zostaw-klatki", action="store_true")
            s.add_argument("--subklatki", type=int, default=1, help="motion blur: średnia N chwil na klatkę (2–8)")
            s.add_argument("--rownolegle", type=int, help="przeglądarki naraz (domyślnie samo: do 4, wg rdzeni i pamięci)")
    ak = sub.add_parser("aktualny")
    ak.add_argument("zrodlo", help="plik .html animacji")
    ak.add_argument("--raport", help="raport pomiaru (domyślnie pomiar.json obok animacji)")
    lo = sub.add_parser("lottie")
    lo.add_argument("plik", help="lottie.json (assety i fonty obok, jak w playerze)")
    lo.add_argument("-o", "--wyjscie", help="film .mp4 | .mov | .webm | .gif")
    lo.add_argument("--klatki", help="numery klatek do zrzutu zamiast filmu, np. 0,45,89")
    lo.add_argument("--out", default="out/wideo/klatki-lottie")
    lo.add_argument("--arkusz", help="JPG z klatkami (do vision_analyze)")
    lo.add_argument("--fps", type=float, help="fps filmu (domyślnie fr animacji)")
    lo.add_argument("--alfa", action="store_true")
    lo.add_argument("--tlo", default="#000000", help="tło bez --alfa (CSS), np. #ffffff")
    lo.add_argument("--skala", type=float, default=1.0, help="mnożnik rozdzielczości (w, h z pliku)")
    a = ap.parse_args(argv)
    if a.cmd == "aktualny":
        return cmd_aktualny(a)
    ensure_playwright()

    if a.cmd == "lottie":
        if not a.wyjscie and not a.klatki:
            raise SystemExit("lottie: podaj -o film.mp4 albo --klatki 0,45,89")
        work = Path(a.out) if a.klatki else wl.katalog_roboczy("jarvo-lottie-klatki-")
        try:
            with wl.miejsce_renderu("html_wideo lottie") if a.wyjscie else contextlib.nullcontext():
                frames, labels, info = lottie_render(Path(a.plik).resolve(),
                                                     parse_times(a.klatki) if a.klatki else None,
                                                     a.fps, work, a.alfa, a.tlo, a.skala)
            result = {"klatek": len(frames), "fps_animacji": info["fps"], "rozmiar": [info["w"], info["h"]]}
            if a.arkusz:
                pick = frames if a.klatki else frames[:: max(1, len(frames) // 12)]
                lab = labels if a.klatki else labels[:: max(1, len(frames) // 12)]
                result["arkusz"] = sheet(pick, lab, Path(a.arkusz)).as_posix()
            if a.wyjscie:
                result["film"] = encode(work, a.fps or info["fps"], Path(a.wyjscie), a.alfa).as_posix()
        finally:                             # klatki filmu (katalog roboczy) znikają także po błędzie renderu
            if not a.klatki:
                shutil.rmtree(work, ignore_errors=True)
        if a.klatki:
            result["katalog"] = work.as_posix()
        print(json.dumps(result, ensure_ascii=False))
        return 0

    o = _html_opts(a)
    size = parse_size(a.rozmiar) if a.rozmiar else (1920, 1080)
    if a.cmd == "pomiar":
        return cmd_pomiar(a, o, size)
    if a.cmd == "klatki":
        times = [round(a.od + t, 6) for t in parse_times(a.czasy)]
        names = [f"t{t:08.3f}.png" for t in times]
        frames = capture(a.zrodlo, times, names, Path(a.out), o, a.fps, size, bool(a.rozmiar), a.skala, a.alfa, a.czekaj)
        result = {"klatki": [f.as_posix() for f in frames]}
        if a.arkusz:
            result["arkusz"] = sheet(frames, [f"t={t:g}s" for t in times], Path(a.arkusz)).as_posix()
        print(json.dumps(result, ensure_ascii=False))
        return 0

    times = [round(a.od + t, 6) for t in frame_times(a.dlugosc, a.fps)]
    work = wl.katalog_roboczy("jarvo-html-klatki-")     # natywnie na dysku instalacji, nie w %TEMP% właściciela
    n = max(1, a.subklatki)
    przegladarki = ile_przegladarek(len(times) * n, a.rownolegle)
    gotowe = False
    try:
        if not zrzut_na_dysk(len(times) * (n + (n > 1)), size, a.skala, shutil.disk_usage(work).free):
            o = {**o, "zrzut_lekki": True}
            print("ℹ mało miejsca na dysku: klatki zwykłym zrzutem (pliki o połowę mniejsze, render ok. 3× wolniejszy)",
                  file=sys.stderr)
        with wl.miejsce_renderu("html_wideo wideo"):
            if n == 1:
                frames = capture_rownolegle(a.zrodlo, times, [f"f{i:05d}.png" for i in range(len(times))], work, o,
                                            a.fps, size, bool(a.rozmiar), a.skala, a.alfa, a.czekaj, przegladarki)
            else:
                sub_times = subframe_times(times, a.fps, n)
                subs = capture_rownolegle(a.zrodlo, sub_times, [f"s{i:06d}.png" for i in range(len(sub_times))],
                                          work / "sub", o, a.fps, size, bool(a.rozmiar), a.skala, a.alfa, a.czekaj,
                                          przegladarki)
                frames = [blend(subs[i * n:(i + 1) * n], work / f"f{i:05d}.png", a.alfa) for i in range(len(times))]
            out = encode(work, a.fps, Path(a.wyjscie), a.alfa)
        result = {"film": out.as_posix(), "klatek": len(frames), "fps": a.fps, "przegladarki": przegladarki,
                  **({"subklatki": n} if n > 1 else {})}
        if a.arkusz:
            step = max(1, len(frames) // 12)
            result["arkusz"] = sheet(frames[::step], [f"t={t:.2f}s" for t in times[::step]],
                                     Path(a.arkusz)).as_posix()
        gotowe = True
    finally:
        # klatki w trwałym katalogu roboczym Wideografa (natywnie <dane>/jarvo/cache/wideo/robocze, przy 1080p setki
        # MB): po błędzie przechwytywania albo kodowania też znikają, a --zostaw-klatki trzyma je tylko po udanym
        # renderze (system ich nie posprząta, jak %TEMP% czy /tmp)
        if not (gotowe and a.zostaw_klatki):
            shutil.rmtree(work, ignore_errors=True)
    if a.zostaw_klatki:
        result["katalog_klatek"] = work.as_posix()
    print(json.dumps(result, ensure_ascii=False))
    if "://" not in a.zrodlo:
        import pomiar as pm
        rp = _raport_path(a.zrodlo, None)
        powody = pm.aktualnosc(Path(a.zrodlo), json.loads(rp.read_text(encoding="utf-8"))) if rp.is_file() else ["brak raportu"]
        if powody:
            print(f"⚠ pomiar animacji przed oddaniem: {'; '.join(powody)} (html_wideo.py pomiar {a.zrodlo} --dlugosc {a.dlugosc:g} …)",
                  file=sys.stderr)
    return 0


def cmd_pomiar(a, o: dict, size: tuple[int, int]) -> int:
    import pomiar as pm
    if "://" in a.zrodlo:
        raise SystemExit("pomiar: podaj plik .html animacji (odcisk liczymy z plików na dysku)")
    anim = Path(a.zrodlo).resolve()
    hz = HZ_POMIARU[a.tryb]
    wyj = pm.wyjatki(a.wyjatek)
    fakty = pm.fakty_info(Path(a.fakty).resolve() if a.fakty else pm.wl.znajdz_fakty(anim.parent))
    napisy = a.napisy == "tak" or (a.napisy == "auto" and pm.napisy_auto(anim.parent))
    ustawienia = {"dlugosc": a.dlugosc, "rozmiar": a.rozmiar or None, "preset": a.preset, "query": o["query"],
                  "platforma": a.platforma, "jezyk": a.jezyk, **({"napisy": True} if napisy else {}),
                  **({"fakty": fakty} if fakty else {})}
    wynik = zmierz(str(anim), o, a.dlugosc, hz, size, bool(a.rozmiar), a.czekaj)
    raport = raport_pomiaru(anim, wynik, ustawienia, a.tryb, hz, wyj)
    out = _raport_path(a.zrodlo, a.json)
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(raport, ensure_ascii=False, indent=1), encoding="utf-8")
    out.with_suffix(".md").write_text(pm.podsumowanie_md(raport), encoding="utf-8")
    w = raport["werdykt"]
    print(f"{'✓' if w['ok'] else '✗'} pomiar {anim.name}: błędy {w['bledy']}, ostrzeżenia {w['ostrzezenia']}, wyjątki {w['wyjatki']} "
          f"· {raport['pokrycie']['probek']} próbek, {raport['teksty']} tekstów → {out}")
    for u in sorted(raport["ustalenia"], key=lambda u: (u["waga"] != "blad", u["od"]))[:12]:
        if not u.get("wyjatek"):
            print(f"  {'✗' if u['waga'] == 'blad' else '⚠'} {u['od']:.1f}–{u['do']:.1f} s {u['kod']}: {u['opis']}")
    return 0 if w["ok"] else 1


def cmd_aktualny(a) -> int:
    import pomiar as pm
    rp = _raport_path(a.zrodlo, a.raport)
    if not rp.is_file():
        print(f"✗ brak raportu {rp}: html_wideo.py pomiar {a.zrodlo} --dlugosc …")
        return 1
    powody = pm.aktualnosc(Path(a.zrodlo).resolve(), json.loads(rp.read_text(encoding="utf-8")))
    print("✓ raport pomiaru pełny, aktualny i bez błędów" if not powody else "✗ " + "\n✗ ".join(powody))
    return 0 if not powody else 1


if __name__ == "__main__":
    sys.exit(main())
