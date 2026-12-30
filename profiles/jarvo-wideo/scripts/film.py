#!/usr/bin/env python3
"""Krótki film z planu (plan.json): lektor PL → ujęcia (stock, pliki, AI, kolor) → napisy z czasu słów → muzyka → MP4.

    python3 film.py sprawdz plan.json                        # walidacja i szacunek długości, bez renderu
    python3 film.py render plan.json [--szkic] [--format 9:16,16:9] [--wariant B | --wszystkie] [--out out/wideo]
    python3 film.py scenorys plan.json [--format 9:16] [--wariant B] [--out out/wideo]   # klatka na scenę, bez renderu
    python3 film.py scenorys out/wideo/src/<film>/os_czasu.json [--kompozycja <projekt HyperFrames | strona.html>]
    python3 film.py lektor "Tekst lektora." -o lektor.mp3 [--glos pl-PL-ZofiaNeural] [--tempo +5%]
    python3 film.py narracja narracja.txt -o src/lektor.wav [--os src/anim/os_czasu.json] [--cel 60-90] [--sprawdz]
                             [--fakty src/fakty.json] [--wymowa wymowa.json]
    python3 film.py glosy                                    # głosy: lokalne (Matcha PL, Paradee EN) i Edge TTS
    python3 film.py cache [--starsze-niz 14]                 # rozmiar cache i sprzątanie

Format planu: skill krotki-film, plik references/plan.md. Każdy etap ma cache (lektor, pobrane ujęcia, sceny
po normalizacji), więc warianty i poprawki renderują się szybko, a drugi render tego samego planu nie pobiera
niczego z sieci. `--szkic` = połowa rozdzielczości i szybkie kodowanie: do sprawdzenia rytmu przed finałem.
Wynik: <out>/<slug>/<slug>[-wariant]-<format>.mp4, .srt, miniatura, film.json (sceny, źródła, licencje, czasy).

`scenorys`: przed kosztownym renderem jedna klatka na scenę (środek sceny albo `chwila` sceny z planu) bez syntezy
lektora i bez kodowania wideo: kadr jak w renderze (dopasowanie, ruch zdjęcia, tekst ekranowy z tego samego ASS),
pod klatką numer i czas sceny, kwestia lektora i źródło ujęcia. Wynik w <out>/<slug>/: arkusze `scenorys[-wariant]-N.jpg`
szerokości ekranu telefonu (4 sceny w pionie, 3 w poziomie) i `scenorys[-wariant].json`. Czasy scen z lektorem
z pliku i bez lektora są jak w renderze, przy lektorze do syntezy to szacunek 2,5 słowa/s. Film z kodu: sceny to
ujęcia `os_czasu.json` z `narracja` (zdania lektora, start, koniec) albo sekcje kompozycji, gdy filmu nie prowadzi
lektor; klatki daje `hyperframes snapshot --at` w środku każdej sceny (strona z kontraktem jarvo: `html_wideo.py klatki`).

`narracja`: lektor filmu z kodu z pliku narracji (zdanie w linii, pusty wiersz = nowe ujęcie, `# tytuł` = rozdział,
`|` = podział napisu, `{nazwa}` = chwila przed słowem). Zdania syntezowane osobno, wycięte do słyszalnej mowy i ułożone
z pauzami (w akapicie 0,33 s, między akapitami 1 s, przed rozdziałem 1,5 s): jeden plik lektora, `os_czasu.json`
(zdania, ujęcia, rozdziały, napisy, chwile po nazwie dla `bit()` z `/_lib/jarvo/os_czasu.js`), słowa z czasem i SRT.
Nowe nagranie lektora = nowa oś, animacja idzie za nią sama. Z `fakty.json` (brief Sherlocka) liczba lektora
z listy niepewnych zatrzymuje syntezę, a liczba bez źródła daje ostrzeżenie; słowniczek briefu i `--wymowa` mówią
lektorowi, jak czytać termin („Next.js” → „nekst dżej es”), a napisy zostają w pisowni z tekstu.
"""

from __future__ import annotations

import argparse
import copy
import errno
import json
import math
import os
import random
import re
import shutil
import stat
import subprocess
import sys
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import wideo_lib as wl  # noqa: E402

WORDS_PER_SEC = 2.5          # tempo lektora po polsku przy +0%, Edge i Matcha (do szacunku bez syntezy)
SCENE_GAP = 0.18             # oddech między scenami
TAIL = 0.6                   # zapas na końcu filmu
MIN_SCENE = 1.2
# ruch kamery na zdjęciu (Ken Burns) → największe powiększenie kadru; zdjęcie mniejsze niż wyjście × powiększenie
# jest rozciągane i miękkie (zrzut strony robimy w 2×)
RUCH_ZOOM = {"zoom": 1.12, "oddal": 1.12, "panorama": 1.10, "brak": 1.0}
XFADE = 0.35                 # przenikanie
PLATFORM_MAX = {"9:16": 90, "1:1": 120, "4:5": 120, "16:9": 600}   # rozsądna górna granica krótkiego formatu
EMOJI = re.compile("[\U0001F000-\U0001FAFF\u2600-\u27BF\uFE0F]")          # libass nie rysuje emoji (puste kratki)
KNOWLEDGE = Path(os.environ.get("JARVO_KNOWLEDGE_DIR")
                 or (Path(os.environ["JARVO_DATA_DIR"]) / "knowledge" if os.environ.get("JARVO_DATA_DIR") else "knowledge"))
# podkłady CC0 z biblioteki edytora HQ (scripts/dzwieki.py): zapas dla „losowej”, gdy skarbiec nie ma muzyki
_HERE = Path(__file__).resolve().parent
BIBLIOTEKA_MUZYKI = next((d for d in (_HERE / "dzwieki" / "muzyka", _HERE.parents[2] / "hq" / "web" / "dzwieki" / "muzyka")
                          if d.is_dir()), None) if len(_HERE.parents) > 2 else None


def log(msg: str) -> None:
    print(msg, file=sys.stderr, flush=True)


# ------------------------------------------------------------------ plan

def deep_merge(base, over):
    if isinstance(base, dict) and isinstance(over, dict):
        out = dict(base)
        for k, v in over.items():
            out[k] = deep_merge(base.get(k), v) if k in base else copy.deepcopy(v)
        return out
    return copy.deepcopy(over)


def variant_plan(plan: dict, name: str | None) -> dict:
    """Wariant = plan bazowy + nadpisania; `sceny` w wariancie: lista (całość) albo {"1": {...}} (numer sceny od 1)."""
    base = {k: v for k, v in plan.items() if k != "warianty"}
    if not name or name == plan.get("nazwa_bazowa", "A"):
        return base
    var = next((v for v in plan.get("warianty", []) if str(v.get("nazwa")) == name), None)
    if var is None:
        raise SystemExit(f"Brak wariantu {name!r} w planie (są: {', '.join(variant_names(plan))})")
    over = {k: v for k, v in var.items() if k not in ("nazwa", "sceny")}
    out = deep_merge(base, over)
    sc = var.get("sceny")
    if isinstance(sc, list):
        out["sceny"] = copy.deepcopy(sc)
    elif isinstance(sc, dict):
        scenes = copy.deepcopy(base["sceny"])
        for k, v in sc.items():
            i = int(k) - 1
            if not 0 <= i < len(scenes):
                raise SystemExit(f"Wariant {name}: scena {k} nie istnieje (jest {len(scenes)})")
            scenes[i] = deep_merge(scenes[i], v)
        out["sceny"] = scenes
    return out


def variant_names(plan: dict) -> list[str]:
    return [plan.get("nazwa_bazowa", "A")] + [str(v.get("nazwa")) for v in plan.get("warianty", [])]


def resolve(path: str, plan_dir: Path) -> Path:
    p = Path(path).expanduser()
    if p.is_absolute():
        return p
    for base in (Path.cwd(), plan_dir):
        if (base / p).exists():
            return (base / p).resolve()
    return (Path.cwd() / p).resolve()


def voice_cfg(plan: dict) -> dict | None:
    v = plan.get("lektor", {})
    if v is False or (isinstance(v, dict) and v.get("wylacz")):
        return None
    v = dict(v or {})
    v.setdefault("glos", wl.DEFAULT_VOICE)
    v.setdefault("tempo", "+0%")
    v.setdefault("glosnosc", "+0%")
    v.setdefault("wysokosc", "+0Hz")
    return v


def formats_of(plan: dict, override: str | None) -> list[str]:
    fm = override.split(",") if override else plan.get("formaty") or [plan.get("format", "9:16")]
    fm = [f.strip().replace("x", ":") for f in fm if f.strip()]
    for f in fm:
        wl.parse_format(f)
    return fm


def photo_warnings(i: int, path: Path, ruch: str, fmts: list[str]) -> list[str]:
    """Zdjęcie za małe na kadr z ruchem kamery (powiększenie > 5%) albo nieznany `ruch`."""
    if ruch not in RUCH_ZOOM:
        return [f"scena {i}: `ruch` {ruch!r} nieznany ({' | '.join(RUCH_ZOOM)}); użyję zoom"]
    try:
        v = wl.probe(path).get("video") or {}
        iw, ih = int(v["width"]), int(v["height"])
    except (Exception, SystemExit):            # brak ffprobe albo uszkodzony plik: render powie więcej
        return []
    if iw <= 0 or ih <= 0:                     # uszkodzony plik, który ffprobe 8 opisuje jako 0×0 bez błędu
        return []
    out = []
    for f in fmts:
        w, h = wl.FORMATS[f]
        skala = max(w / iw, h / ih) * RUCH_ZOOM[ruch]
        if skala > 1.05:
            potrzeba = f"{math.ceil(w * RUCH_ZOOM[ruch])}×{math.ceil(h * RUCH_ZOOM[ruch])}"
            out.append(f"scena {i}: zdjęcie {iw}×{ih} przy ruchu „{ruch}” w {f} rozciągnięte {skala:.2f}× (miękki obraz); "
                       f"daj co najmniej {potrzeba} (zrzut strony w 2×)" + ("" if ruch == "brak" else " albo `ruch: brak`"))
    return out


def _marka_jarvo(marka: dict) -> bool:
    return str(marka.get("nazwa") or "").strip().casefold() in ("jarvo", "jarvo.pl", "www.jarvo.pl")


def _logo_marki(plan: dict, plan_dir: Path) -> Path | None:
    marka = plan.get("marka") or {}
    podane = resolve(marka["logo"], plan_dir) if marka.get("logo") else None
    if not _marka_jarvo(marka):
        if podane and not podane.is_file():
            raise ValueError(f"marka.logo nie istnieje: {podane}")
        return podane
    # W profilu z buildu plik pochodzi z tego samego wydania co skrypt. W repo czytamy źródło landingu.
    logo = _HERE / "jarvo-logo.svg"
    if _HERE.parent.name == "jarvo-wideo" and _HERE.parent.parent.name == "profiles" and not logo.exists():
        logo = _HERE.parents[2] / "site" / "assets" / "logo.svg"
    if not logo.is_file() or not logo.stat().st_size:
        raise ValueError("Brak znaku JARVO z jarvo.pl w tym wydaniu. Wstrzymaj generację.")
    if podane and (not podane.is_file() or podane.stat().st_size != logo.stat().st_size
                   or podane.read_bytes() != logo.read_bytes()):
        raise ValueError("marka.logo nie jest oryginalnym znakiem JARVO z jarvo.pl")
    return logo


def check_plan(plan: dict, plan_dir: Path) -> dict:
    """Błędy blokujące render + ostrzeżenia redakcyjne + szacunek długości (bez syntezy mowy)."""
    errors, warns = [], []
    scenes = plan.get("sceny")
    if not isinstance(scenes, list) or not scenes:
        return {"ok": False, "bledy": ["plan bez listy `sceny`"], "ostrzezenia": [], "szacunek_s": 0}
    try:
        fmts = formats_of(plan, None)
    except SystemExit as exc:
        errors.append(str(exc))
        fmts = ["9:16"]
    voice = voice_cfg(plan)
    if voice and not str(voice["glos"]).lower().startswith("pl-") and not voice.get("plik"):
        warns.append(f"lektor {voice['glos']}: to nie jest polski głos (pl-PL-Matcha-Meski / pl-PL-Matcha-Damski, "
                     "Edge: pl-PL-MarekNeural / pl-PL-ZofiaNeural)")
    if voice and voice.get("plik") and not resolve(voice["plik"], plan_dir).exists():
        errors.append(f"lektor.plik nie istnieje: {voice['plik']}")
    need_stock = False
    total = 0.0
    for i, s in enumerate(scenes, 1):
        text = str(s.get("tekst", "")).strip()
        if voice and not voice.get("plik") and not text:
            errors.append(f"scena {i}: brak `tekst` (lektor jest włączony)")
        if not voice and not s.get("czas"):
            warns.append(f"scena {i}: bez lektora, a bez `czas`; przyjmuję 3 s")
        n = len(text.split())
        est = max(MIN_SCENE, n / WORDS_PER_SEC + SCENE_GAP) if voice else float(s.get("czas") or 3)
        total += max(est, float(s.get("czas") or 0))
        if i == 1 and n > 12:
            warns.append(f"hook (scena 1) ma {n} słów: skróć do ≤ 12 (pierwsze 2 s decydują)")
        if n > 22:
            warns.append(f"scena {i}: {n} słów; podziel na dwie (jedna myśl na scenę)")
        if EMOJI.search(text + str(s.get("tekst_ekranowy", ""))):
            warns.append(f"scena {i}: emoji w tekście albo tekście ekranowym (w napisach będą puste kratki); usuń")
        uj = s.get("ujecie") or {}
        kinds = [k for k in ("stock", "stock_id", "plik", "kolor") if uj.get(k)]
        if len(kinds) != 1:
            errors.append(f"scena {i}: `ujecie` musi mieć dokładnie jedno z: stock, stock_id, plik, kolor")
        elif kinds[0] == "plik" and not resolve(uj["plik"], plan_dir).exists():
            errors.append(f"scena {i}: plik nie istnieje: {uj['plik']}")
        elif kinds[0] == "plik" and wl.is_image(resolve(uj["plik"], plan_dir)):
            warns += photo_warnings(i, resolve(uj["plik"], plan_dir), uj.get("ruch", "zoom"), fmts)
        elif kinds[0] == "kolor":
            try:
                wl.hex_to_ass(uj["kolor"])
            except SystemExit as exc:
                errors.append(f"scena {i}: {exc}")
        if uj.get("koniec", "petla") not in ("petla", "stop"):
            errors.append(f"scena {i}: `ujecie.koniec` = petla | stop (stop: animacja z kodu zatrzymuje się na ostatniej klatce)")
        k = s.get("chwila")
        if k is not None and (isinstance(k, bool) or not isinstance(k, (int, float)) or k < 0):
            errors.append(f"scena {i}: `chwila` to sekunda sceny pokazana w scenorysie (liczba od 0)")
        need_stock |= kinds[:1] in (["stock"], ["stock_id"])
    if need_stock and not (os.environ.get("PEXELS_API_KEY") or os.environ.get("PIXABAY_API_KEY")):
        errors.append("sceny ze `stock`, a brak PEXELS_API_KEY / PIXABAY_API_KEY (darmowe; dashboard → Keys). "
                      "Bez klucza: ujęcia z AI (`plik`), własne pliki albo `kolor`.")
    mus = plan.get("muzyka") or {}
    if isinstance(mus, dict) and mus.get("plik") not in (None, "", "brak", "losowa") and not resolve(mus["plik"], plan_dir).exists():
        errors.append(f"muzyka.plik nie istnieje: {mus['plik']}")
    try:
        _logo_marki(plan, plan_dir)
    except (OSError, ValueError) as exc:
        errors.append(str(exc))
    total += TAIL
    for f in fmts:
        if total > PLATFORM_MAX.get(f, 600):
            warns.append(f"szacunek {total:.0f} s > {PLATFORM_MAX[f]} s dla {f}: krótszy scenariusz utrzyma widza")
    try:
        names = variant_names(plan)
        for n in names[1:]:
            _logo_marki(variant_plan(plan, n), plan_dir)
    except (SystemExit, OSError, ValueError) as exc:
        errors.append(str(exc))
        names = []
    return {"ok": not errors, "bledy": errors, "ostrzezenia": warns, "szacunek_s": round(total, 1),
            "sceny": len(scenes), "formaty": fmts, "warianty": names}


# ------------------------------------------------------------------ ujęcia

def pick_music(plan: dict, plan_dir: Path) -> Path | None:
    mus = plan.get("muzyka")
    if not mus or mus == "brak":
        return None
    if isinstance(mus, str):
        mus = {"plik": mus}
    src = mus.get("plik")
    if not src or src == "brak":
        return None
    if src != "losowa":
        return resolve(src, plan_dir)
    dirs = [resolve(mus["katalog"], plan_dir)] if mus.get("katalog") else []
    brand = (plan.get("marka") or {}).get("nazwa")
    if brand:
        dirs.append(KNOWLEDGE / "brands" / brand / "muzyka")
    dirs.append(KNOWLEDGE / "wideo" / "muzyka")
    tracks = sorted(p for d in dirs if d.is_dir() for p in d.rglob("*") if p.suffix.lower() in wl.AUDIO_EXT)
    if not tracks and BIBLIOTEKA_MUZYKI:
        tracks = sorted(p for p in BIBLIOTEKA_MUZYKI.glob("*") if p.suffix.lower() in wl.AUDIO_EXT)
        log(f"muzyka „losowa”: skarbiec bez utworów, biorę podkład CC0 z biblioteki ({BIBLIOTEKA_MUZYKI})")
    if not tracks:
        log(f"! muzyka „losowa”: brak utworów w {', '.join(str(d) for d in dirs)}; film bez muzyki")
        return None
    return random.Random(plan.get("tytul", "")).choice(tracks)


def source_for(scene: dict, fmt: str, dur: float, plan_dir: Path, used: set, warns: list) -> dict:
    """Ujęcie sceny → {'typ': wideo|zdjecie|kolor, 'plik'?, 'kolor'?, metadane źródła}."""
    uj = scene.get("ujecie") or {}
    if uj.get("kolor"):
        return {"typ": "kolor", "kolor": uj["kolor"]}
    if uj.get("plik"):
        p = resolve(uj["plik"], plan_dir)
        return {"typ": "zdjecie" if wl.is_image(p) else "wideo", "plik": p, "zrodlo": "plik", "opis": uj.get("opis")}
    import stock  # noqa: E402  (tylko gdy potrzebny)
    kind = "zdjecie" if uj.get("typ") == "zdjecie" else "wideo"
    try:
        if uj.get("stock_id"):
            path, meta = stock.download(uj["stock_id"], fmt, kind)
        else:
            items = [it for it in stock.search(uj["stock"], kind, fmt, n=8, min_sec=dur) if it["id"] not in used]
            if not items:
                raise stock.StockError(f"brak wyników dla „{uj['stock']}”")
            path, meta = stock.download(items[0], fmt, kind)
        used.add(meta.get("id"))
        # metadane stock mają `plik` z samą nazwą pliku: ścieżka idzie na koniec, bo z niej czyta render
        return {**meta, "typ": "zdjecie" if wl.is_image(path) else "wideo", "plik": path}
    except stock.StockError as exc:
        warns.append(f"ujęcie „{uj.get('stock') or uj.get('stock_id')}”: {exc}; wstawiam tło w kolorze")
        return {"typ": "kolor", "kolor": uj.get("zapas_kolor", "#15171C"), "blad": str(exc)}


def fit_filter(w: int, h: int, mode: str) -> str:
    if mode == "rozmyte":   # całe ujęcie widoczne, tło z tego samego ujęcia rozmyte
        return (f"split[a][b];[a]scale={w}:{h}:force_original_aspect_ratio=increase,crop={w}:{h},boxblur=24:2,"
                f"eq=brightness=-0.08[bg];[b]scale={w}:{h}:force_original_aspect_ratio=decrease[fg];"
                f"[bg][fg]overlay=(W-w)/2:(H-h)/2")
    return f"scale={w}:{h}:force_original_aspect_ratio=increase:flags=lanczos,crop={w}:{h}"


def render_scene(src: dict, uj: dict, w: int, h: int, dur: float, draft: bool) -> Path:
    """Scena → klip o dokładnej długości, rozdzielczości i fps (bez dźwięku). Cache po treści."""
    kod = wl.ed.koder_wideo(28 if draft else 18, "ultrafast" if draft else "veryfast")
    enc = [*kod.wyjscie, "-g", str(wl.FPS * 2), "-an"]
    mode = uj.get("dopasuj", "przytnij")
    key_src = wl.file_key(src["plik"]) if src.get("plik") else [src.get("kolor")]
    end = uj.get("koniec", "petla")
    sdr = wl.sdr(src["plik"]) if src["typ"] == "wideo" else ""     # ujęcie HDR (telefon, stock) → zwykły obraz
    key = wl.digest("scena-v1", key_src, w, h, round(dur, 3), uj.get("od", 0), uj.get("ruch"), mode, draft,
                    *([end] if end != "petla" else []), *(["sdr"] if sdr else []))
    out = wl.cache_dir("sceny") / f"{key}.mp4"
    if out.exists() and out.stat().st_size > 0:
        return out
    tmp = out.with_suffix(".part.mp4")
    if src["typ"] == "kolor":
        c = src["kolor"].lstrip("#")
        wl.run(["ffmpeg", "-y", *kod.wejscie, "-f", "lavfi", "-i", f"color=c=0x{c}:s={w}x{h}:r={wl.FPS}:d={dur:.3f}",
                "-vf", kod.obraz(wl.TV_RANGE), *enc, str(tmp)])
    elif src["typ"] == "zdjecie":
        frames = max(1, int(round(dur * wl.FPS)))
        big_w, big_h = (w, h) if draft else (wl.even(w * 1.6), wl.even(h * 1.6))
        z = round(RUCH_ZOOM["zoom"] - 1, 2)
        motion = uj.get("ruch", "zoom")
        if motion == "brak":
            zexpr, xexpr, yexpr = "1", "0", "0"
        elif motion == "oddal":
            zexpr, xexpr, yexpr = f"max(1.0,{1 + z}-{z}*on/{frames})", "iw/2-(iw/zoom/2)", "ih/2-(ih/zoom/2)"
        elif motion == "panorama":
            zexpr, xexpr, yexpr = f"{RUCH_ZOOM['panorama']:.2f}", f"(iw-iw/zoom)*on/{frames}", "ih/2-(ih/zoom/2)"
        else:
            zexpr, xexpr, yexpr = f"min({1 + z},1+{z}*on/{frames})", "iw/2-(iw/zoom/2)", "ih/2-(ih/zoom/2)"
        vf = (f"scale={big_w}:{big_h}:force_original_aspect_ratio=increase,crop={big_w}:{big_h},"
              f"zoompan=z='{zexpr}':x='{xexpr}':y='{yexpr}':d={frames}:s={w}x{h}:fps={wl.FPS},{wl.TV_RANGE},setsar=1")
        wl.run(["ffmpeg", "-y", *kod.wejscie, "-i", str(src["plik"]), "-vf", kod.obraz(vf), "-frames:v", str(frames), *enc,
                str(tmp)])
    else:
        start = float(uj.get("od", 0) or 0)
        src_dur = wl.duration(src["plik"])
        short = src_dur - start < dur - 0.05
        # krótszy klip: stock zapętlamy; animacja z kodu (koniec: stop) trzyma ostatnią klatkę do końca sceny.
        # Bez pętli zawsze tpad: klip o zmiennym klatkażu (ManimGX: końcowa klatka to jedna długa) po `fps=`
        # kończyłby się na jej początku, ~1 s przed czasem (wl.stala_klatka); `-t` i tak przycina do sceny
        loop = ["-stream_loop", "-1"] if short and end != "stop" else []
        hold = "" if loop else f"tpad=stop_mode=clone:stop_duration={dur:.3f},"
        fit = fit_filter(w, h, mode)
        chain = kod.obraz(f"{hold}{wl.z_sdr(fit, sdr)},fps={wl.FPS},{wl.TV_RANGE},setsar=1")
        if mode == "rozmyte":
            args = ["-filter_complex", f"[0:v]{chain}[v]", "-map", "[v]"]
        else:
            args = ["-vf", chain]
        wl.run(["ffmpeg", "-y", *kod.wejscie, *loop, "-ss", f"{start:.3f}", "-i", str(src["plik"]), "-t", f"{dur:.3f}", *args,
                *enc, str(tmp)])
    tmp.replace(out)
    return out


# ------------------------------------------------------------------ montaż

def voice_track(speeches: list, durs: list[float], build: Path) -> Path:
    out = build / "lektor.wav"
    inputs, parts = [], []
    for i, (sp, d) in enumerate(zip(speeches, durs)):
        inputs += ["-i", str(sp.audio)]
        parts.append(f"[{i}:a]aresample=48000,aformat=sample_fmts=fltp:channel_layouts=mono,apad,atrim=0:{d:.3f}[a{i}]")
    fc = ";".join(parts) + ";" + "".join(f"[a{i}]" for i in range(len(durs))) + f"concat=n={len(durs)}:v=0:a=1[out]"
    wl.run(["ffmpeg", "-y", *inputs, "-filter_complex", fc, "-map", "[out]", "-c:a", "pcm_s16le", str(out)])
    return out


def mix_audio(voice: Path | None, music: Path | None, music_vol: float, total: float, build: Path) -> Path:
    """Ścieżka dźwięku filmu w osobnym przebiegu (tylko audio, lekki): lektor + muzyka ściszana pod głos, −14 LUFS.
    Osobno, bo loudnorm ma ~3 s opóźnienia: w jednym grafie z obrazem FFmpeg trzymałby ~90 klatek 1080×1920 w RAM.
    Cache po treści plików: podmieniona muzyka albo nagranie lektora pod tą samą nazwą daje nowy dźwięk."""
    out = build / f"dzwiek-{wl.digest('dzwiek-v2', wl.skrot_pliku(voice), wl.skrot_pliku(music), music_vol, round(total, 3))}.wav"
    if out.exists():
        return out
    norm = "loudnorm=I=-14:TP=-1.5:LRA=11,aresample=48000"
    fade_out = f"afade=t=out:st={max(0.0, total - 1.5):.3f}:d=1.5"
    # lektor dopełniony ciszą do końca filmu: amix kończy się z nim, więc bez tego urywa też muzykę przed wyciszeniem
    glos = f"[0:a]aresample=48000,aformat=channel_layouts=stereo,apad=whole_dur={total:.3f}"
    inputs, fc = [], []
    if voice:
        inputs += ["-i", str(voice)]
        if music:
            inputs += ["-stream_loop", "-1", "-i", str(music)]
            fc.append(f"[1:a]aresample=48000,aformat=channel_layouts=stereo,volume={music_vol:.3f},atrim=0:{total:.3f},{fade_out}[mv]")
            fc.append(f"{glos},asplit=2[v1][v2]")
            fc.append("[mv][v1]sidechaincompress=threshold=0.03:ratio=10:attack=15:release=350[md]")
            fc.append(f"[v2][md]amix=inputs=2:duration=first:normalize=0,{norm}[aout]")
        else:
            fc.append(f"{glos},{norm}[aout]")
    elif music:
        inputs += ["-stream_loop", "-1", "-i", str(music)]
        fc.append(f"[0:a]aresample=48000,aformat=channel_layouts=stereo,atrim=0:{total:.3f},{fade_out},{norm}[aout]")
    else:
        inputs += ["-f", "lavfi", "-t", f"{total:.3f}", "-i", "anullsrc=r=48000:cl=stereo"]
        fc.append("[0:a]anull[aout]")
    tmp = out.with_suffix(".part.wav")
    wl.run(["ffmpeg", "-y", *inputs, "-filter_complex", ";".join(fc), "-map", "[aout]", "-t", f"{total:.3f}",
            "-c:a", "pcm_s16le", "-ar", "48000", str(tmp)])
    tmp.replace(out)
    return out


def assemble(clips: list[Path], durs: list[float], total: float, w: int, h: int, build: Path, out: Path,
             audio: Path, ass: Path | None, logo: Path | None, logo_pos: str, fade: bool, draft: bool, *,
             znak_jarvo: bool = False) -> None:
    kod = wl.ed.koder_wideo(30 if draft else 20, "ultrafast" if draft else "medium")
    inputs: list[str] = [*kod.wejscie]
    for c in clips:   # dekoder H.264 domyślnie bierze wątki (i bufory klatek) ze wszystkich rdzeni: 1 wątek na scenę
        inputs += ["-threads", "1", "-i", str(c)]
    n = len(clips)
    fc: list[str] = []
    # wspólna podstawa czasu i stały klatkaż (xfade w FFmpeg 7 odrzuca wejścia bez znanego fps)
    fc.extend(f"[{i}:v]setpts=PTS-STARTPTS,fps={wl.FPS}[s{i}]" for i in range(n))
    if fade and n > 1:
        prev, offset = "[s0]", 0.0
        for i in range(1, n):
            offset += durs[i - 1]
            lab = f"[x{i}]"
            fc.append(f"{prev}[s{i}]xfade=transition=fade:duration={XFADE}:offset={offset:.3f}{lab}")
            prev = lab
        vlast = prev
    else:
        fc.append("".join(f"[s{i}]" for i in range(n)) + f"concat=n={n}:v=1:a=0[vc]")
        vlast = "[vc]"
    if ass:
        fonts = build / "fonts"
        # krój marki obok (cwd = build); bez niego natywnie Inter z instalacji Jarva (ścieżka bezwzględna, na Windows
        # z zabezpieczonym dwukropkiem), w obrazie kroje z fontconfig systemu
        extra = ":fontsdir=fonts" if fonts.is_dir() else wl.opcja_fontsdir()
        fc.append(f"{vlast}ass={ass.name}{extra}[vs]")
        vlast = "[vs]"
    idx = n
    if logo:
        if znak_jarvo:
            # Bez wymiarów wejścia librsvg umieszcza znak z viewBox 1030×260 na płótnie 100×100.
            inputs += ["-width", "1030", "-height", "260", "-keep_ar", "0"]
        inputs += ["-i", str(logo)]
        lw = wl.even(min(w, h) * (0.28 if znak_jarvo else 0.16))
        mx, my = wl.even(w * 0.05), wl.even(h * (0.11 if h > w else 0.06))   # 9:16: pod górnym paskiem aplikacji
        pos = {"gora-prawo": f"W-w-{mx}:{my}", "gora-lewo": f"{mx}:{my}", "dol-prawo": f"W-w-{mx}:H-h-{my}",
               "dol-lewo": f"{mx}:H-h-{my}"}.get(logo_pos, f"W-w-{mx}:{my}")
        if znak_jarvo:
            # Jasne litery oryginalnego SVG potrzebują ciemnego podkładu także na białym nagraniu.
            margines = wl.even(lw * 0.06)
            lh = wl.even(lw * 260 / 1030)
            x = mx if logo_pos in ("gora-lewo", "dol-lewo") else w - lw - mx
            y = h - lh - my if logo_pos in ("dol-lewo", "dol-prawo") else my
            fc.append(f"{vlast}drawbox=x={x - margines}:y={y - margines}:w={lw + 2 * margines}:"
                      f"h={lh + 2 * margines}:color=0x10131C:t=fill[pole]")
            vlast = "[pole]"
        fc.append(f"[{idx}:v]scale={lw}:-1[lg]")
        fc.append(f"{vlast}[lg]overlay={pos}[vl]")
        vlast = "[vl]"
        idx += 1
    fc.append(f"{vlast}{kod.obraz(wl.TV_RANGE)}[vout]")
    inputs += ["-i", str(audio)]
    enc = [*kod.wyjscie, "-profile:v", "high", "-r", str(wl.FPS),
           "-c:a", "aac", "-b:a", "192k", "-ar", "48000", "-movflags", "+faststart"]
    tmp = out.with_suffix(".part.mp4")
    wl.run(["ffmpeg", "-y", *inputs, "-filter_complex", ";".join(fc), "-map", "[vout]", "-map", f"{idx}:a",
            "-t", f"{total:.3f}", *enc, str(tmp.resolve())], cwd=build)
    tmp.replace(out)


# ------------------------------------------------------------------ render

def dlugosc_sceny(s: dict, mowa_s: float, ostatnia: bool) -> float:
    """Scena z lektorem do syntezy: jej mowa i oddech (na końcu filmu zapas), nie krócej niż `czas` i MIN_SCENE."""
    return max(MIN_SCENE, mowa_s + (TAIL if ostatnia else SCENE_GAP), float(s.get("czas") or 0))


def dlugosci_z_nagrania(scenes: list[dict], total_voice: float) -> list[float]:
    """Własny lektor z pliku: `czas` każdej sceny albo długość nagrania podzielona po słowach scen, zapas na końcu."""
    fixed = [float(s.get("czas") or 0) for s in scenes]
    if all(fixed):
        durs = fixed
    else:
        lens = [max(1, len(str(s.get("tekst", "")).split())) for s in scenes]
        durs = [total_voice * n / sum(lens) for n in lens]
    durs[-1] += TAIL
    return durs


def dlugosci_bez_lektora(scenes: list[dict]) -> list[float]:
    return [max(MIN_SCENE, float(s.get("czas") or 3)) for s in scenes]


def slowa_sceny(slowa: list[wl.Word], tekst: str, od: float) -> list[wl.Word]:
    """Słowa lektora w pisowni tekstu sceny, z podziałem na końcach zdań, na osi filmu, w którym scena zaczyna się w `od`."""
    return [wl.Word(round(od + w.start, 3), round(od + w.end, 3), w.text, w.podzial) for w in wl.align_display(slowa, tekst)]


def render_variant(plan: dict, name: str, suffix: str, fmts: list[str], draft: bool, outdir: Path, plan_dir: Path) -> dict:
    t0 = time.time()
    logo = _logo_marki(plan, plan_dir)
    scenes = plan["sceny"]
    slug = wl.slugify(plan.get("slug") or plan.get("tytul") or "film")
    target = outdir / slug
    target.mkdir(parents=True, exist_ok=True)
    warns: list[str] = []
    voice = voice_cfg(plan)
    style = wl.SubStyle.from_dict(plan.get("napisy"))

    # 1. lektor → długości scen i słowa z czasem
    speeches, words = [], []
    if voice and voice.get("plik"):
        narr = resolve(voice["plik"], plan_dir)
        durs = dlugosci_z_nagrania(scenes, wl.duration(narr))
        if style.styl != "brak":
            log("▶ transkrypcja lektora (Parakeet) do napisów")
            words = wl.konce_zdan(wl.transcribe_words(narr))
    elif voice:
        items = [{"text": str(s["tekst"]).strip(), "voice": s.get("glos", voice["glos"]), "rate": voice["tempo"],
                  "volume": voice["glosnosc"], "pitch": voice["wysokosc"]} for s in scenes]
        log(f"▶ lektor: {len(items)} scen, głos {voice['glos']}")
        speeches = wl.speak_many(items)
        durs = []
        t = 0.0
        for i, (s, sp) in enumerate(zip(scenes, speeches)):
            d = dlugosc_sceny(s, sp.duration, i == len(scenes) - 1)
            words += slowa_sceny(sp.words, str(s["tekst"]), t)
            durs.append(d)
            t += d
    else:
        durs = dlugosci_bez_lektora(scenes)
    total = sum(durs)
    starts = [sum(durs[:i]) for i in range(len(durs))]
    titles = [(starts[i], starts[i] + durs[i] - 0.05, str(s["tekst_ekranowy"])) for i, s in enumerate(scenes)
              if s.get("tekst_ekranowy")]

    build = wl.cache_dir("render", wl.digest(slug, name, plan, draft))
    if speeches:
        voice_path = voice_track(speeches, durs, build)
    elif voice and voice.get("plik"):
        voice_path = resolve(voice["plik"], plan_dir)
    else:
        voice_path = None
    music = pick_music(plan, plan_dir)
    mcfg = plan.get("muzyka") if isinstance(plan.get("muzyka"), dict) else {}
    music_vol = float(mcfg.get("glosnosc", 0.14 if voice else 0.8))
    marka = plan.get("marka") or {}
    font_file = (plan.get("napisy") or {}).get("font_plik")
    if font_file:
        (build / "fonts").mkdir(exist_ok=True)
        shutil.copy2(resolve(font_file, plan_dir), build / "fonts")
    fade = plan.get("przejscie", "ciecie") == "przenikanie"
    audio = mix_audio(voice_path, music, music_vol, total, build)   # wspólna dla wszystkich formatów

    result = {"tytul": plan.get("tytul"), "wariant": name, "szkic": draft, "sek": round(total, 2),
              "lektor": voice and {k: voice[k] for k in ("glos", "tempo") if k in voice} or None,
              "muzyka": music.as_posix() if music else None, "pliki": {}, "sceny": [], "ostrzezenia": warns}
    ciecia = [] if fade else starts[1:]          # twarde cięcia scen: napis nie przechodzi przez cięcie
    if words:
        srt = target / f"{slug}{suffix}.srt"
        srt.write_text(wl.build_srt(words, fps=wl.FPS, ciecia=ciecia), encoding="utf-8")
        result["srt"] = srt.as_posix()

    for fmt in fmts:
        w, h = wl.parse_format(fmt)
        if draft:
            w, h = wl.even(w / 2), wl.even(h / 2)
        used: set = set()
        clip_durs = [d + (XFADE if fade and i < len(durs) - 1 else 0) for i, d in enumerate(durs)]
        log(f"▶ {fmt}: ujęcia dla {len(scenes)} scen")
        sources = [source_for(s, fmt, d, plan_dir, used, warns) for s, d in zip(scenes, clip_durs)]
        with ThreadPoolExecutor(max_workers=wl.PARALLEL) as pool:
            clips = list(pool.map(lambda a: render_scene(a[0], a[1].get("ujecie") or {}, w, h, a[2], draft),
                                  zip(sources, scenes, clip_durs)))
        ass = None
        if words or titles:
            ass = build / f"napisy-{wl.fmt_slug(fmt)}.ass"
            ass.write_text(wl.build_ass(w, h, words, style, titles, fps=wl.FPS, ciecia=ciecia), encoding="utf-8")
        out = target / f"{slug}{suffix}-{wl.fmt_slug(fmt)}{'-szkic' if draft else ''}.mp4"
        log(f"▶ {fmt}: montaż → {out}")
        assemble(clips, durs, total, w, h, build, out, audio, ass, logo, marka.get("pozycja", "gora-prawo"), fade, draft,
                 znak_jarvo=_marka_jarvo(marka))
        info = {"plik": out.as_posix(), "rozdzielczosc": f"{w}x{h}", "sek": round(wl.duration(out), 2),
                "mb": round(out.stat().st_size / 1048576, 2)}
        if not draft:
            thumb = target / f"{slug}{suffix}-{wl.fmt_slug(fmt)}-miniatura.jpg"
            wl.run(["ffmpeg", "-y", "-ss", f"{min(durs[0] * 0.5, 1.2):.2f}", "-i", str(out), "-frames:v", "1", "-q:v", "2", str(thumb)])
            info["miniatura"] = thumb.as_posix()
        result["pliki"][fmt] = info
        if not result["sceny"]:
            for i, (s, src, d) in enumerate(zip(scenes, sources, durs), 1):
                result["sceny"].append({"nr": i, "start": round(starts[i - 1], 2), "sek": round(d, 2), "tekst": s.get("tekst"),
                                        "ujecie": {k: (str(v) if isinstance(v, Path) else v) for k, v in src.items()}})
    result["czas_renderu_s"] = round(time.time() - t0, 1)
    wl.write_json(target / f"film{suffix}{'-szkic' if draft else ''}.json", result)
    return result


def cmd_render(args) -> int:
    plan_path = Path(args.plan).resolve()
    plan = json.loads(plan_path.read_text(encoding="utf-8"))
    report = check_plan(plan, plan_path.parent)
    if not report["ok"]:
        print(json.dumps(report, ensure_ascii=False, indent=1))
        return 1
    for wmsg in report["ostrzezenia"]:
        log(f"! {wmsg}")
    wl.need("ffmpeg")
    names = variant_names(plan) if args.wszystkie else [args.wariant or plan.get("nazwa_bazowa", "A")]
    fmts = formats_of(plan, args.format)
    outdir = Path(args.out)
    suffix = (lambda n: f"-{wl.slugify(n, 16)}") if plan.get("warianty") else (lambda n: "")
    with wl.miejsce_renderu("film.py render"):
        results = [render_variant(variant_plan(plan, n), n, suffix(n), fmts, args.szkic, outdir, plan_path.parent) for n in names]
    print(json.dumps({"ok": True, "filmy": results}, ensure_ascii=False, indent=1))
    return 0


def cmd_check(args) -> int:
    plan_path = Path(args.plan).resolve()
    plan = json.loads(plan_path.read_text(encoding="utf-8"))
    report = check_plan(plan, plan_path.parent)
    print(json.dumps(report, ensure_ascii=False, indent=1))
    return 0 if report["ok"] else 1


# ------------------------------------------------------------------ scenorys: klatka na scenę przed renderem

SCENORYS_DALEJ = ("duże zlecenie (karta tak mówi, film flagowy albo dłuższy niż 60 s, płatne ujęcia AI): arkusze idą do "
                  "właściciela przed finalnym renderem i czekasz na jego akceptację; małe: oglądasz je sam (vision_analyze), "
                  "poprawiasz plan i dopiero renderujesz")


def _sek(x: float) -> str:
    return f"{x:.1f}".replace(".", ",")


def czasy_scenorysu(plan: dict, plan_dir: Path) -> tuple[list[float], str]:
    """Długości scen bez syntezy mowy: lektor z pliku i plan bez lektora jak w renderze, lektor do syntezy z szacunku
    WORDS_PER_SEC i oddechu między scenami. Zwraca (długości, skąd czasy)."""
    scenes, voice = plan["sceny"], voice_cfg(plan)
    if voice and voice.get("plik"):
        return dlugosci_z_nagrania(scenes, wl.duration(resolve(voice["plik"], plan_dir))), "lektor z pliku"
    if voice:
        return ([dlugosc_sceny(s, len(str(s.get("tekst", "")).split()) / WORDS_PER_SEC, i == len(scenes) - 1)
                 for i, s in enumerate(scenes)], f"szacunek lektora {_sek(WORDS_PER_SEC)} słowa/s")
    return dlugosci_bez_lektora(scenes), "plan bez lektora"


def chwila_sceny(s: dict, dur: float) -> float:
    """Sekunda sceny w scenorysie: `chwila` z planu (od początku sceny) albo środek sceny."""
    k = dur / 2 if s.get("chwila") is None else float(s["chwila"])
    return min(max(0.0, k), max(0.0, dur - 1 / wl.FPS))


def czas_w_ujeciu(od: float, k: float, dlugosc: float, koniec: str = "petla") -> float:
    """Sekunda pliku, którą render pokaże `k` s po początku sceny: od `od`, a za końcem krótszego klipu pętla od
    początku pliku (`-stream_loop`) albo ostatnia klatka (`koniec: stop`)."""
    t, kl = od + k, 1 / wl.FPS
    if dlugosc <= kl or t < dlugosc - kl:
        return t
    return max(0.0, dlugosc - kl) if koniec == "stop" else (t - dlugosc) % dlugosc


def kadr_zdjecia(w: int, h: int, ruch: str, ulamek: float) -> str:
    """Kadr zdjęcia w chwili sceny (ułamek od 0 do 1) jak ruch kamery w renderze (zoompan): zoom i oddal zmieniają
    powiększenie środka kadru, panorama przesuwa kadr powiększony 1,10× od lewej do prawej, brak stoi."""
    z, px = RUCH_ZOOM["zoom"] - 1, 0.5
    if ruch == "brak":
        zf = 1.0
    elif ruch == "oddal":
        zf = max(1.0, 1 + z - z * ulamek)
    elif ruch == "panorama":
        zf, px = RUCH_ZOOM["panorama"], ulamek
    else:
        zf = min(1 + z, 1 + z * ulamek)
    return (f"scale={wl.even(w * zf)}:{wl.even(h * zf)}:force_original_aspect_ratio=increase,"
            f"crop={w}:{h}:(iw-{w})*{px:.4f}:(ih-{h})/2,setsar=1")


def _jedna_klatka(wej: list[str], lancuch: str, out: Path, ostatnia: bool) -> bool:
    """Klatka z wejścia przez łańcuch filtrów do `out`; `ostatnia`: każda klatka nadpisuje plik, zostaje ostatnia.
    ffmpeg bez żadnej klatki (seek za końcem obrazu) kończy się bez błędu, więc liczy się istnienie pliku."""
    out.unlink(missing_ok=True)
    wl.run(["ffmpeg", "-y", *wej, "-filter_complex", f"[0:v]{lancuch}[v]", "-map", "[v]",
            *(["-update", "1"] if ostatnia else ["-frames:v", "1"]), str(out.resolve())], cwd=out.parent)
    return out.is_file()


def klatka_planu(src: dict, uj: dict, w: int, h: int, k: float, dur: float, out: Path, ass: str = "") -> float | None:
    """Klatka sceny bez kodowania wideo: kadr ujęcia jak w renderze (`dopasuj`, ruch zdjęcia, HDR → zwykły obraz)
    w chwili `k` sceny, z filtrem `ass` (tekst ekranowy, plik względem katalogu `out`). Chwila za ostatnią klatką
    pliku (`koniec: stop` albo plik o mniejszym klatkażu) daje ostatnią klatkę; ffmpeg bez libass daje klatkę bez
    tekstu (tekst i tak stoi pod klatką). Zwraca sekundę pliku wideo, z której jest klatka, albo None."""
    t_src = None
    wejscia: list[tuple[list[str], bool]]
    if src["typ"] == "kolor":
        wejscia, obraz = [(["-f", "lavfi", "-i", f"color=c=0x{src['kolor'].lstrip('#')}:s={w}x{h}"], False)], ""
    elif src["typ"] == "zdjecie":
        wejscia = [(["-i", str(src["plik"])], False)]
        obraz = kadr_zdjecia(w, h, uj.get("ruch", "zoom"), k / dur if dur > 0 else 0.5)
    else:
        info = wl.probe(Path(src["plik"]))
        od, koniec = float(uj.get("od", 0) or 0), uj.get("koniec", "petla")
        t_src = czas_w_ujeciu(od, k, info["duration"], koniec)
        ostatnia = (["-sseof", "-0.3", "-i", str(src["plik"])], True)
        wejscia = [(["-ss", f"{t_src:.3f}", "-i", str(src["plik"])], False), ostatnia]
        if koniec == "stop" and od + k >= info["duration"] - 1 / wl.FPS:
            wejscia = [ostatnia]
        obraz = wl.z_sdr(fit_filter(w, h, uj.get("dopasuj", "przytnij")), (info.get("video") or {}).get("sdr") or "")
    for filtry in ([obraz, ass], [obraz]) if ass else ([obraz],):
        lancuch = ",".join(f for f in filtry if f) or "null"
        try:
            if any(_jedna_klatka(wej, lancuch, out, ost) for wej, ost in wejscia):
                break
        except wl.FFError:
            if len(filtry) == 1:
                raise
            log(f"! scenorys: {out.stem} bez tekstu ekranowego na klatce (ffmpeg bez libass albo kroju)")
    return t_src


def opis_ujecia(src: dict, uj: dict, t_src: float | None) -> str:
    """Źródło ujęcia jednym wierszem pod klatką scenorysu."""
    if src["typ"] == "kolor":
        return f"plansza {src['kolor']}" + (f" zamiast stock ({src['blad']})" if src.get("blad") else "")
    if src.get("zrodlo") in ("pexels", "pixabay"):
        out = f"stock {src.get('id')}" + (f" ({src['autor']})" if src.get("autor") else "")
    else:
        out = f"{'zdjęcie' if src['typ'] == 'zdjecie' else 'wideo'} {Path(str(src['plik'])).name}"
    if src["typ"] == "zdjecie":
        return f"{out}, ruch {uj.get('ruch', 'zoom')}"
    return out + (f", klatka z {_sek(t_src)} s pliku" if t_src is not None else "")


def _usun_arkusze(katalog: Path, nazwa: str) -> None:
    """Arkusze poprzedniego scenorysu tej nazwy (mniej scen = mniej arkuszy; stary ostatni arkusz by został)."""
    for p in katalog.glob(f"{nazwa}-*.jpg"):
        if re.fullmatch(rf"{re.escape(nazwa)}-\d+\.jpg", p.name):
            p.unlink()


def scenorys_planu(plan: dict, name: str, suffix: str, fmt: str, outdir: Path, plan_dir: Path, uwagi: list[str]) -> dict:
    """Scenorys planu: czasy scen bez syntezy, ujęcia tak, jak wybierze je render (source_for: pliki, stock z cache),
    klatka każdej sceny w rozdzielczości szkicu i arkusze do obejrzenia na telefonie. `uwagi`: ostrzeżenia `sprawdz`
    (te z numerem sceny idą pod jej klatkę)."""
    import kadry  # noqa: PLC0415  (arkusze klatek)
    t0 = time.time()
    scenes = plan["sceny"]
    slug = wl.slugify(plan.get("slug") or plan.get("tytul") or "film")
    target = outdir / slug
    target.mkdir(parents=True, exist_ok=True)
    durs, skad = czasy_scenorysu(plan, plan_dir)
    starts = [sum(durs[:i]) for i in range(len(durs))]
    w, h = wl.parse_format(fmt)
    w, h = wl.even(w / 2), wl.even(h / 2)                       # klatki w rozdzielczości szkicu
    style = wl.SubStyle.from_dict(plan.get("napisy"))
    voice = voice_cfg(plan)
    fade = plan.get("przejscie", "ciecie") == "przenikanie"
    warns: list[str] = []
    used: set = set()
    clip_durs = [d + (XFADE if fade and i < len(durs) - 1 else 0) for i, d in enumerate(durs)]
    log(f"▶ scenorys {fmt}: {len(scenes)} scen")
    sources = [source_for(s, fmt, d, plan_dir, used, warns) for s, d in zip(scenes, clip_durs)]
    work = wl.katalog_roboczy("jarvo-scenorys-")
    try:
        font_file = (plan.get("napisy") or {}).get("font_plik")
        if font_file:                                           # krój marki jak w montażu: obok pliku ASS
            (work / "fonts").mkdir()
            shutil.copy2(resolve(font_file, plan_dir), work / "fonts")
        fontsdir = ":fontsdir=fonts" if font_file else wl.opcja_fontsdir()
        karty, sceny = [], []
        for i, (s, src, d, st) in enumerate(zip(scenes, sources, durs, starts), 1):
            uj = s.get("ujecie") or {}
            k = chwila_sceny(s, d)
            ass = ""
            if s.get("tekst_ekranowy"):
                (work / f"s{i:02d}.ass").write_text(wl.build_ass(w, h, [], style, [(0.0, 5.0, str(s["tekst_ekranowy"]))]),
                                                    encoding="utf-8")
                ass = f"ass=s{i:02d}.ass{fontsdir}"
            klatka = work / f"s{i:02d}.png"
            t_src = klatka_planu(src, uj, w, h, k, d, klatka, ass)
            tekst = str(s.get("tekst") or "").strip() if voice else ""
            u = [x for x in uwagi if re.search(rf"\bscena {i}\b", x)]
            karty.append({"obraz": klatka if klatka.is_file() else None, "nr": i, "czas": f"{_sek(st)}-{_sek(st + d)} s",
                          "tekst": tekst, "ekran": s.get("tekst_ekranowy"), "zrodlo": opis_ujecia(src, uj, t_src), "uwagi": u})
            sceny.append({"nr": i, "start": round(st, 2), "koniec": round(st + d, 2), "sek": round(d, 2),
                          "chwila": round(st + k, 2), "tekst": tekst or None, "tekst_ekranowy": s.get("tekst_ekranowy"),
                          "ujecie": {kk: (str(vv) if isinstance(vv, Path) else vv) for kk, vv in src.items()},
                          "klatka_z_pliku_s": None if t_src is None else round(t_src, 2), "uwagi": u})
        _usun_arkusze(target, f"scenorys{suffix}")
        arkusze = kadry.arkusze_scenorysu(
            karty, f"Scenorys · {plan.get('tytul') or slug}", f"{fmt} · scen: {len(scenes)} · {_sek(sum(durs))} s · czasy: {skad}",
            w, h, target, f"scenorys{suffix}")
    finally:
        shutil.rmtree(work, ignore_errors=True)
    for a in arkusze:
        for s in sceny:
            if s["nr"] in a["sceny"]:
                s["arkusz"] = a["plik"]
    wynik = {"tytul": plan.get("tytul"), "wariant": name, "format": fmt, "zrodlo": "plan", "czasy": skad,
             "sek": round(sum(durs), 2), "arkusze": [a["plik"] for a in arkusze], "sceny": sceny,
             "ostrzezenia": warns + [x for x in uwagi if not re.search(r"\bscena \d+\b", x)],
             "czas_s": round(time.time() - t0, 2), "dalej": SCENORYS_DALEJ}
    wl.write_json(target / f"scenorys{suffix}.json", wynik)
    wynik["plik"] = (target / f"scenorys{suffix}.json").as_posix()
    return wynik


def kompozycja_kodu(p: Path) -> tuple[Path, bool]:
    """Strona filmu z kodu: katalog z index.html albo plik strony; (strona, czy to kompozycja HyperFrames, czyli
    element z `data-composition-id`)."""
    strona = p / "index.html" if p.is_dir() else p
    if not strona.is_file():
        raise SystemExit(f"Brak strony kompozycji {strona}: podaj --kompozycja (katalog projektu HyperFrames z index.html "
                         "albo strona .html z kontraktem jarvo)")
    return strona, "data-composition-id" in strona.read_text(encoding="utf-8", errors="replace")


def klatki_kodu(strona: Path, hyperframes: bool, czasy: list[float], katalog: Path) -> list[Path | None]:
    """Klatki filmu z kodu w podanych chwilach bez renderu filmu: HyperFrames przez `hyperframes snapshot --at` (jedna
    przeglądarka na wszystkie chwile), strona z kontraktem jarvo przez `html_wideo.py klatki`."""
    at = ",".join(f"{t:.3f}" for t in czasy)
    if hyperframes:
        hf = shutil.which("hyperframes")
        if not hf:
            raise SystemExit("Brak hyperframes w PATH (narzędzia npm floty z instalacji Jarva)")
        cmd = [hf, "snapshot", str(strona.parent), "--at", at, "--no-end", "--json", "-o", str(katalog)]
    else:
        cmd = [sys.executable, str(_HERE / "html_wideo.py"), "klatki", str(strona), "--czasy", at, "--preset", "jarvo",
               "--out", str(katalog)]
    log(f"▶ scenorys: {len(czasy)} klatek kompozycji ({'hyperframes snapshot' if hyperframes else 'html_wideo.py klatki'})")
    res = subprocess.run(cmd, capture_output=True, text=True, encoding="utf-8", errors="replace")
    if res.returncode != 0 or "{" not in (res.stdout or ""):
        ogon = "\n".join((res.stderr or res.stdout or "").strip().splitlines()[-6:])
        raise SystemExit(f"Klatki kompozycji nie wyszły ({'hyperframes snapshot' if hyperframes else 'html_wideo.py klatki'}):\n{ogon}")
    dane = json.loads(res.stdout[res.stdout.index("{"):])
    if hyperframes:
        po_czasie = {f"{float(f['time']):.3f}": Path(f["path"]) for f in dane.get("frames") or []}
        return [po_czasie.get(f"{t:.3f}") for t in czasy]
    return ([Path(p) for p in dane.get("klatki") or []] + [None] * len(czasy))[:len(czasy)]


def sceny_kodu(zrodlo: Path, kompozycja: Path | None) -> tuple[list[dict], Path, bool, str]:
    """Sceny filmu z kodu: ujęcia osi czasu lektora (`os_czasu.json` z `narracja`, podany albo obok kompozycji) z ich
    zdaniami albo sekcje kompozycji (`<section data-start data-duration>`, wzorzec z retime.py), gdy filmu nie
    prowadzi lektor. Zwraca (sceny, strona, czy HyperFrames, skąd czasy)."""
    if zrodlo.suffix.lower() == ".json":
        os_plik, strona_z = zrodlo, kompozycja or zrodlo.parent
    else:
        baza = zrodlo if zrodlo.is_dir() else zrodlo.parent
        os_plik = baza / "os_czasu.json" if (baza / "os_czasu.json").is_file() else None
        strona_z = kompozycja or zrodlo
    strona, hf = kompozycja_kodu(strona_z)
    if os_plik:
        os_ = json.loads(os_plik.read_text(encoding="utf-8"))
        zdania = {z["id"]: z["tekst"] for z in os_.get("zdania") or []}
        sceny = [{"nr": int(u.get("nr") or i), "id": u.get("id"), "start": float(u["start"]), "sek": float(u["sek"]),
                  "tekst": " ".join(zdania[z] for z in u.get("zdania") or [] if z in zdania)}
                 for i, u in enumerate(os_.get("ujecia") or [], 1)]
        skad = f"oś czasu lektora ({os_plik.name})"
    else:
        import retime  # noqa: PLC0415  (sceny kompozycji jak w retime.py)
        sekcje = sorted({(float(m.group(2)), float(m.group(4)))
                         for m in retime.SEC.finditer(strona.read_text(encoding="utf-8", errors="replace"))})
        sceny = [{"nr": i, "start": a, "sek": d, "tekst": ""} for i, (a, d) in enumerate(sekcje, 1)]
        skad = "sekcje kompozycji"
    if not sceny:
        raise SystemExit(f"Brak scen w {os_plik or strona}: os_czasu.json z `film.py narracja` albo sekcje "
                         "<section data-start data-duration> w kompozycji")
    return sceny, strona, hf, skad


def scenorys_kodu(zrodlo: Path, kompozycja: Path | None, outdir: Path) -> dict:
    """Scenorys filmu z kodu przed renderem: klatka kompozycji w środku każdej sceny, pod nią zdania lektora tej sceny,
    czas i źródło; arkusze i scenorys.json w <out>/<katalog kompozycji>/."""
    import kadry  # noqa: PLC0415  (arkusze klatek)
    from PIL import Image  # noqa: PLC0415
    t0 = time.time()
    sceny, strona, hf, skad = sceny_kodu(zrodlo, kompozycja)
    chwile = [round(s["start"] + s["sek"] / 2, 3) for s in sceny]
    target = outdir / wl.slugify(strona.parent.name)
    target.mkdir(parents=True, exist_ok=True)
    zrodlo_opis = f"{'HyperFrames' if hf else 'strona'} {strona.parent.name}/{strona.name}"
    work = wl.katalog_roboczy("jarvo-scenorys-")
    try:
        obrazy = klatki_kodu(strona, hf, chwile, work / "klatki")
        w, h = next((Image.open(p).size for p in obrazy if p and p.is_file()), (1080, 1920))
        karty = [{"obraz": p if p and p.is_file() else None, "nr": s["nr"],
                  "czas": f"{_sek(s['start'])}-{_sek(s['start'] + s['sek'])} s", "tekst": s["tekst"], "ekran": None,
                  "zrodlo": f"kod: {zrodlo_opis}, klatka z {_sek(t)} s", "uwagi": [] if p and p.is_file() else ["klatka nie wyszła"]}
                 for s, t, p in zip(sceny, chwile, obrazy)]
        dl = max(s["start"] + s["sek"] for s in sceny)
        _usun_arkusze(target, "scenorys")
        arkusze = kadry.arkusze_scenorysu(karty, f"Scenorys · {strona.parent.name}",
                                          f"{w}×{h} · scen: {len(sceny)} · {_sek(dl)} s · czasy: {skad}", w, h, target, "scenorys")
    finally:
        shutil.rmtree(work, ignore_errors=True)
    opis = []
    for s, t, k in zip(sceny, chwile, karty):
        arkusz = next(a["plik"] for a in arkusze if s["nr"] in a["sceny"])
        opis.append({"nr": s["nr"], "id": s.get("id"), "start": round(s["start"], 2), "koniec": round(s["start"] + s["sek"], 2),
                     "sek": round(s["sek"], 2), "chwila": t, "tekst": s["tekst"] or None,
                     "ujecie": {"typ": "kod", "kompozycja": strona.as_posix(), "hyperframes": hf}, "uwagi": k["uwagi"],
                     "arkusz": arkusz})
    wynik = {"tytul": strona.parent.name, "format": f"{w}x{h}", "zrodlo": "kod", "czasy": skad, "sek": round(dl, 2),
             "arkusze": [a["plik"] for a in arkusze], "sceny": opis, "ostrzezenia": [], "czas_s": round(time.time() - t0, 2),
             "dalej": SCENORYS_DALEJ}
    wl.write_json(target / "scenorys.json", wynik)
    wynik["plik"] = (target / "scenorys.json").as_posix()
    return wynik


def cmd_scenorys(args) -> int:
    zrodlo = Path(args.plan)
    if not zrodlo.exists():
        raise SystemExit(f"Brak pliku: {zrodlo}")
    wl.need("ffmpeg")
    import narzedzia as nz  # noqa: PLC0415  (Pillow z venv narzędzi, jak kadry.py)
    if not nz.wymagaj_modulow(__file__, "JARVO_FILM_REEXEC", ("PIL",)):
        raise SystemExit("scenorys: brak Pillow (python3 $HERMES_HOME/scripts/narzedzia.py instaluj html)")
    dane = json.loads(zrodlo.read_text(encoding="utf-8")) if zrodlo.is_file() and zrodlo.suffix.lower() == ".json" else None
    if isinstance(dane, dict) and "sceny" in dane:
        plan_dir = zrodlo.resolve().parent
        report = check_plan(dane, plan_dir)
        if not report["ok"]:
            print(json.dumps(report, ensure_ascii=False, indent=1))
            return 1
        name = args.wariant or dane.get("nazwa_bazowa", "A")
        vplan = variant_plan(dane, name)
        uwagi = report["ostrzezenia"] if name == dane.get("nazwa_bazowa", "A") else check_plan(vplan, plan_dir)["ostrzezenia"]
        suffix = f"-{wl.slugify(name, 16)}" if dane.get("warianty") else ""
        wynik = scenorys_planu(vplan, name, suffix, formats_of(dane, args.format)[0], Path(args.out), plan_dir, uwagi)
    elif dane is None or (isinstance(dane, dict) and "ujecia" in dane):
        wynik = scenorys_kodu(zrodlo.resolve(), Path(args.kompozycja).resolve() if args.kompozycja else None, Path(args.out))
    else:
        raise SystemExit(f"{zrodlo.name}: to ani plan filmu (`sceny`), ani oś czasu lektora z `narracja` (`ujecia`)")
    for x in wynik["ostrzezenia"]:
        log(f"! {x}")
    print(json.dumps({"ok": True, "scenorys": wynik["plik"], "arkusze": wynik["arkusze"], "sceny": len(wynik["sceny"]),
                      "sek": wynik["sek"], "czasy": wynik["czasy"], "czas_s": wynik["czas_s"], "dalej": wynik["dalej"]},
                     ensure_ascii=False, indent=1))
    return 0


# ------------------------------------------------------------------ narracja: lektor z pauzami i oś czasu

# Pauzy (s) między słyszalną mową: w akapicie krótki oddech, na końcu akapitu (= cięcie ujęcia) pełna sekunda,
# przed rozdziałem dłużej. Obraz zmienia się w pauzie, więc rytm jest spokojny, a nowy kadr wchodzi z nowym zdaniem.
PAUZY = {"wstep": 0.5, "zdanie": 0.33, "akapit": 1.0, "rozdzial": 1.5, "koniec": 1.5}
ZAPAS_PRZED, ZAPAS_PO = 0.02, 0.06       # wycinek mowy: tyle ciszy zostaje przed i po słyszalnym dźwięku
CIECIE_PRZED = 0.25                      # cięcie ujęcia tyle przed pierwszym zdaniem następnego (najwyżej 1/3 pauzy)
SR_LEKTORA = 48000
SLOW_W_ZDANIU, ZNAKOW_W_NAPISIE, ZDAN_W_UJECIU = 20, 42, 4
TEMPO_MAX, UJECIE_MIN, ROZDZIAL_MIN, ROZDZIALY_OD = 2.7, 4.0, 60.0, 180.0
NAZWA_CHWILI = re.compile(r"^[^\W\d][\w-]*$")
AUTO_CHWILA = re.compile(r"^(u\d+|r\d+|start|koniec)([.].*)?$")
SKROTY = {"np", "m.in", "tj", "tzw", "ok", "godz", "ul", "r", "tys", "mln", "mld", "zł", "nr", "dr", "prof", "itd", "itp",
          "wg", "pt", "ww", "al", "św", "tel", "min", "sek", "proc"}


# zasady narracji (skill scenariusz, references/narracja.md): to, co da się złapać ze słów
START_POWITANIE = re.compile(r"^(cześć|dzień dobry|witaj\w*|hej\b|w tym (filmie|odcinku|materiale)|dziś (opowiem|pokażę|powiem)"
                             r"|dzisiaj (opowiem|pokażę|powiem)|chcę (wam|ci) (opowiedzieć|pokazać))", re.I)
START_DEFINICJA = re.compile(r"^[\w-]+(?:,? [\w-]+){0,3},? (to|oznacza|czyli|nazywamy|jest to)\b", re.I)
AKAPIT_LISTA = re.compile(r"^(po (pierwsze|drugie|trzecie|czwarte|piąte)|kolejn\w*|następn\w*|ponadto|dodatkowo|poza tym"
                          r"|oprócz tego|warto (też|również)|(druga|trzecia|czwarta) rzecz)\b", re.I)
OPIS_OBRAZU = re.compile(r"\b(na ekranie|jak widać|jak widzisz|widzisz tu\w*|tutaj widzimy|spójrz na"
                         r"|na (tym )?(wykresie|obrazku|zdjęciu|animacji|schemacie) (widać|widzisz))\b", re.I)
KONIEC_STRESZCZA = re.compile(r"^(podsumowując|podsumowanie|reasumując|w skrócie|krótko mówiąc|tak więc|na koniec podsumujmy)\b", re.I)


def kontrola_tekstu(rozdzialy: list[dict]) -> list[str]:
    """Ostrzeżenia z zasad narracji: start od powitania albo definicji, akapity jak lista, lektor opisujący obraz,
    koniec, który streszcza, rozdział bez pytania na końcu. Linii opowieści i skali liczb skrypt nie oceni."""
    akapity = [a for r in rozdzialy for a in r["akapity"]]
    if not akapity:
        return []
    out = []
    pierwsza = akapity[0][0]
    if START_POWITANIE.match(pierwsza["tekst"]):
        out.append(f"wiersz {pierwsza['wiersz']}: start od powitania; zacznij w sytuacji widza (scenariusz/references/narracja.md, zasada 1)")
    elif START_DEFINICJA.match(pierwsza["tekst"]):
        out.append(f"wiersz {pierwsza['wiersz']}: start od definicji; zacznij w sytuacji widza, nazwę podaj później (zasady 1 i 6)")
    lista = [a[0]["wiersz"] for a in akapity if AKAPIT_LISTA.match(a[0]["tekst"])]
    if len(lista) >= 2:
        out.append(f"wiersze {', '.join(map(str, lista))}: akapity zaczynają się jak lista; połącz je przyczyną "
                   f"(więc, ale, dlatego), żeby była jedna linia opowieści (zasada 2)")
    out += [f"wiersz {ln['wiersz']}: lektor opisuje obraz („{m.group(0)}”); powiedz to, czego obraz nie mówi (zasada 7)"
            for a in akapity for ln in a if (m := OPIS_OBRAZU.search(ln["tekst"]))]
    out += [f"wiersz {ln['wiersz']}: koniec streszcza; wróć do sytuacji z początku i pokaż ją inaczej (zasada 8)"
            for ln in akapity[-1] if KONIEC_STRESZCZA.match(ln["tekst"])]
    if len(rozdzialy) > 1:
        for i, r in enumerate(rozdzialy[:-1], 1):
            ostatnie = r["akapity"][-1][-1]
            if not ostatnie["tekst"].rstrip().endswith("?"):
                nazwa = f"rozdział {i}" + (f" „{r['tytul']}”" if r["tytul"] else "")
                out.append(f"wiersz {ostatnie['wiersz']}: {nazwa} nie kończy się pytaniem, na które odpowiada następny (zasada 9)")
    return out


def _znaki(s: str) -> str:
    return re.sub(r"[^\w]", "", s.lower())


def _kilka_zdan(tekst: str) -> bool:
    """Czy w linii kończy się zdanie, a po nim zaczyna następne (kropka/!/? + spacja + wielka litera; nie po skrócie)."""
    for m in re.finditer(r"(\S+)[.!?…]\s+[A-ZĄĆĘŁŃÓŚŹŻ0-9„\"]", tekst):
        poprzednie = m.group(1).lower().rstrip(".")
        if poprzednie not in SKROTY and not re.fullmatch(r"\d+", poprzednie):
            return True
    return False


def parse_narracja(tekst: str) -> dict:
    """Plik narracji → rozdziały, akapity (= ujęcia) i linie (= zdania lektora) z podziałami napisów i chwilami.

    Linia = jedno zdanie lektora. Pusty wiersz kończy akapit, czyli ujęcie. `# tytuł` zaczyna rozdział (tytuł nie
    jest czytany). `|` dzieli napis w miejscu oddechu (nie jest czytany). `{nazwa}` przed słowem = chwila na początku
    tego słowa, na końcu linii = koniec zdania. `//` na początku wiersza = komentarz."""
    bledy, ostrz = [], []
    rozdzialy: list[dict] = []
    akapit: list[dict] | None = None
    nazwy: set[str] = set()

    def rozdzial(tytul: str) -> dict:
        r = {"tytul": tytul, "akapity": []}
        rozdzialy.append(r)
        return r

    for nr, surowa in enumerate(tekst.splitlines(), 1):
        wiersz = surowa.strip()
        if wiersz.startswith("//"):
            continue
        if not wiersz:
            akapit = None
            continue
        if wiersz.startswith("#"):
            rozdzial(wiersz.lstrip("#").strip())
            akapit = None
            continue
        slowa, podzialy, chwile = [], set(), []
        for tok in re.findall(r"\{[^{}]*\}|\||[^\s{}|]+|[{}]", wiersz):
            if tok == "|":
                if slowa:
                    podzialy.add(len(slowa) - 1)
            elif tok.startswith("{") and tok.endswith("}"):
                nazwa = tok[1:-1].strip()
                if not NAZWA_CHWILI.match(nazwa):
                    bledy.append(f"wiersz {nr}: chwila {tok}: nazwa z liter, cyfr, _ i - (np. {{licznik}})")
                elif AUTO_CHWILA.match(nazwa):
                    bledy.append(f"wiersz {nr}: chwila {tok} zajęta (u3, u3.z2, r1, start, koniec nadaje skrypt)")
                elif nazwa in nazwy:
                    bledy.append(f"wiersz {nr}: chwila {tok} już jest; nazwy chwil muszą być różne")
                else:
                    nazwy.add(nazwa)
                    chwile.append((nazwa, len(slowa)))
            elif tok in "{}":
                bledy.append(f"wiersz {nr}: niedomknięta chwila (samo „{tok}”; zapis: {{nazwa}}słowo)")
            else:
                slowa.append(tok)
        if not slowa:
            bledy.append(f"wiersz {nr}: linia bez słów do przeczytania")
            continue
        if not rozdzialy:
            rozdzial("")
        if akapit is None:
            akapit = []
            rozdzialy[-1]["akapity"].append(akapit)
        czysty = " ".join(slowa)
        akapit.append({"wiersz": nr, "tekst": czysty, "slowa": slowa, "podzialy": sorted(podzialy | {len(slowa) - 1}),
                       "chwile": chwile})
        if len(slowa) > SLOW_W_ZDANIU:
            ostrz.append(f"wiersz {nr}: zdanie ma {len(slowa)} słów (> {SLOW_W_ZDANIU}): podziel na dwa")
        if _kilka_zdan(czysty):
            ostrz.append(f"wiersz {nr}: kilka zdań w jednej linii: każde zdanie w osobnej (pauzy i chwile liczone na linię)")
        poczatek = 0
        for k in sorted(podzialy):
            napis = " ".join(slowa[poczatek:k + 1])
            if len(napis) > ZNAKOW_W_NAPISIE:
                ostrz.append(f"wiersz {nr}: napis „{napis[:30]}…” ma {len(napis)} znaków (> {ZNAKOW_W_NAPISIE}): dodaj | w miejscu oddechu")
            poczatek = k + 1
    rozdzialy = [r for r in rozdzialy if r["akapity"]]
    if not rozdzialy:
        bledy.append("narracja bez zdań")
    ostrz += kontrola_tekstu(rozdzialy)
    for r in rozdzialy:
        for a in r["akapity"]:
            if len(a) > ZDAN_W_UJECIU:
                ostrz.append(f"wiersz {a[0]['wiersz']}: akapit ma {len(a)} zdań (> {ZDAN_W_UJECIU}): podziel na dwa ujęcia")
    return {"rozdzialy": rozdzialy, "bledy": bledy, "ostrzezenia": ostrz}


ZNAKI_BRZEGU = "\"'„”«»()[]"


def _rdzen(tok: str) -> str:
    return tok.strip(ZNAKI_BRZEGU).rstrip(",.;:!?…").strip(ZNAKI_BRZEGU).casefold()


def do_czytania(slowa: list[str], wymowa: dict[str, str] | None
                ) -> tuple[list[str], list[tuple[int, int, int, int]], list[str]]:
    """Słowa do napisów → słowa dla lektora: termin ze słowniczka (też kilkuwyrazowy, bez wielkości liter) zastąpiony
    zapisem wymowy („Next.js” → „nekst dżej es”), interpunkcja z końca zostaje. Mapa: dla każdego słowa napisu
    (początek, koniec) słów lektora oraz (część, ile), gdy kilka słów napisu dzieli jeden zapis wymowy. Na końcu
    lista użytych terminów."""
    klucze = sorted((([_rdzen(t) for t in k.split()], v.split(), k) for k, v in (wymowa or {}).items()
                     if k.strip() and v.strip()), key=lambda kv: -len(kv[0]))
    tts, mapa, uzyte, i = [], [], [], 0
    while i < len(slowa):
        for klucz, zamiana, termin in klucze:
            n = len(klucz)
            if [_rdzen(t) for t in slowa[i:i + n]] == klucz:
                ogon = slowa[i + n - 1][len(slowa[i + n - 1].rstrip(",.;:!?…")):]
                a = len(tts)
                tts += zamiana[:-1] + [zamiana[-1] + ogon]
                mapa += [(a, len(tts), k, n) for k in range(n)]
                uzyte.append(termin)
                i += n
                break
        else:
            mapa.append((len(tts), len(tts) + 1, 0, 1))
            tts.append(slowa[i])
            i += 1
    return tts, mapa, uzyte


def linie_narracji(narr: dict, wymowa: dict[str, str] | None = None) -> list[dict]:
    """Płaska lista linii z numerem ujęcia, zdania w ujęciu, rozdziału, rodzajem pauzy przed linią i tekstem dla
    lektora (z wymową terminów ze słowniczka)."""
    out, u = [], 0
    for ri, r in enumerate(narr["rozdzialy"], 1):
        for ai, akapit in enumerate(r["akapity"]):
            u += 1
            for zi, ln in enumerate(akapit, 1):
                pauza = ("wstep" if not out else "zdanie" if zi > 1 else "akapit" if ai > 0 else "rozdzial")
                tts, mapa, uzyte = do_czytania(ln["slowa"], wymowa)
                out.append({**ln, "rozdzial": ri, "ujecie": u, "zdanie": zi, "pauza": pauza, "id": f"u{u}.z{zi}",
                            "tts_slowa": tts, "tts": " ".join(tts), "mapa": mapa, "wymowa": uzyte})
    return out


def czasy_tokenow(tokeny: list[str], slowa: list[wl.Word]) -> list[tuple[float, float, int]]:
    """Każde słowo tekstu → (początek, koniec, indeks słowa lektora). Edge TTS czyta tekst, który dostał, ale bywa,
    że skleja słowa („2024 roku”) albo dzieli je inaczej: dopasowanie po literach i cyfrach, nie po spacjach;
    w sklejonym słowie czas dzielony według liter."""
    if not slowa:
        return [(0.0, 0.0, -1)] * len(tokeny)
    zn_s = [_znaki(w.text) for w in slowa]
    zn_t = [_znaki(t) for t in tokeny]
    skala = (sum(map(len, zn_s)) or 1) / (sum(map(len, zn_t)) or 1)    # inne litery niż w tekście: proporcjonalnie
    granice, poz = [], 0
    for z in zn_s:
        granice.append((poz, poz + len(z)))
        poz += len(z)
    out, poz = [], 0
    for z in zn_t:
        p0, p1 = poz * skala, (poz + len(z)) * skala
        k = next((i for i, (a, b) in enumerate(granice) if a <= (p0 + p1) / 2 < b), len(slowa) - 1)
        a, b = granice[k]
        w = slowa[k]
        def czas(p, a=a, b=b, w=w):
            return w.start + (w.end - w.start) * (min(max(p, a), b) - a) / max(1, b - a)
        out.append((czas(p0), czas(p1), k))
        poz += len(z)
    return out


def cisza_z_logu(log_ffmpeg: str, dlugosc: float) -> tuple[float, float]:
    """Log `silencedetect` → (początek, koniec) słyszalnej mowy: cisza od zera i cisza do końca pliku."""
    cisze = wl.cisze_z_logu(log_ffmpeg)
    if not cisze:
        return 0.0, dlugosc
    od = (cisze[0][1] or 0.0) if cisze[0][0] <= 0.01 else 0.0
    start, koniec = cisze[-1]
    do = start if start > 0.01 and (koniec is None or koniec >= dlugosc - 0.03) else dlugosc
    return od, max(od, do)


def granice_mowy(sp) -> tuple[float, float]:
    r = wl.run(["ffmpeg", "-i", str(sp.audio), "-af", "silencedetect=n=-50dB:d=0.02", "-f", "null", "-"], quiet=False)
    od, do = cisza_z_logu(r.stderr or "", sp.duration)
    if sp.words:
        od = min(od, sp.words[0].end)                           # nigdy nie tniemy w środku pierwszego słowa
        do = min(sp.duration, max(do, sp.words[-1].end))         # ani przed końcem ostatniego
    return od, do


def uloz_os(linie: list[dict], mowy: list[dict], pauzy: dict, rozdzialy: list[dict]) -> dict:
    """Linie + mowa każdej linii ({od, do, slowa} w czasie jej pliku) → oś czasu filmu: gdzie wkleić mowę, słowa,
    zdania, ujęcia, rozdziały i nazwane chwile. Czysta funkcja (bez dźwięku)."""
    t, kawalki, zdania, slowa_osi = 0.0, [], [], []
    chwile: dict[str, float] = {"start": 0.0}
    for ln, m in zip(linie, mowy):
        t += pauzy[ln["pauza"]]
        przes = t - m["od"]
        start, koniec = round(t, 3), round(t + (m["do"] - m["od"]), 3)
        kawalki.append({"od": max(0.0, m["od"] - ZAPAS_PRZED), "do": m["do"] + ZAPAS_PO,
                        "na": max(0.0, t - min(ZAPAS_PRZED, m["od"]))})
        tts_czasy = czasy_tokenow(ln.get("tts_slowa") or ln["slowa"], m["slowa"])
        tok = []                                   # czas każdego słowa napisu (przez mapę wymowy)
        for i, (a, b, czesc, ile) in enumerate(ln.get("mapa") or [(i, i + 1, 0, 1) for i in range(len(ln["slowa"]))]):
            t0, t1 = tts_czasy[a][0], tts_czasy[b - 1][1]
            d = (t1 - t0) / ile
            tok.append((t0 + czesc * d, t0 + (czesc + 1) * d))
        przytnij = lambda x: round(min(max(x + przes, start), koniec), 3)  # noqa: E731
        for nazwa, i in ln["chwile"]:
            chwile[nazwa] = przytnij(tok[i][0]) if i < len(tok) else koniec
        slowa_zd: list[wl.Word] = []
        for i, (slowo, (t0, t1)) in enumerate(zip(ln["slowa"], tok)):
            podzial = i in ln["podzialy"] or i == len(tok) - 1
            if not _znaki(slowo):                  # sama interpunkcja („–”): nie jest słowem napisu
                if podzial and slowa_zd:
                    slowa_zd[-1].podzial = True
                continue
            tekst = slowo.strip(ZNAKI_BRZEGU).rstrip(",.;:…").strip(ZNAKI_BRZEGU) or slowo
            slowa_zd.append(wl.Word(przytnij(t0), przytnij(t1), tekst, podzial))
        slowa_osi += slowa_zd
        zdania.append({"id": ln["id"], "ujecie": f"u{ln['ujecie']}", "rozdzial": f"r{ln['rozdzial']}", "wiersz": ln["wiersz"],
                       "tekst": ln["tekst"], "start": start, "koniec": koniec,
                       "slowa": [{"tekst": w.text, "start": w.start, "koniec": w.end} for w in slowa_zd]})
        chwile[ln["id"]], chwile[ln["id"] + ".koniec"] = start, koniec
        t = koniec
    dlugosc = round(t + pauzy["koniec"], 3)
    ujecia: list[dict] = []
    for z in zdania:
        if not ujecia or ujecia[-1]["id"] != z["ujecie"]:
            ujecia.append({"id": z["ujecie"], "nr": len(ujecia) + 1, "rozdzial": z["rozdzial"], "mowa_start": z["start"],
                           "zdania": []})
        ujecia[-1]["zdania"].append(z["id"])
        ujecia[-1]["mowa_koniec"] = z["koniec"]
    for i, u in enumerate(ujecia):
        u["start"] = ujecia[i - 1]["koniec"] if i else 0.0
        nast = ujecia[i + 1]["mowa_start"] if i + 1 < len(ujecia) else None
        u["koniec"] = round(nast - min(CIECIE_PRZED, (nast - u["mowa_koniec"]) / 3), 3) if nast is not None else dlugosc
        u["sek"] = round(u["koniec"] - u["start"], 3)
        for k, v in (("", u["start"]), (".mowa", u["mowa_start"]), (".mowa_koniec", u["mowa_koniec"]), (".koniec", u["koniec"])):
            chwile[u["id"] + k] = v
    rozdz = []
    for ri, r in enumerate(rozdzialy, 1):
        uj = [u for u in ujecia if u["rozdzial"] == f"r{ri}"]
        if uj:
            rozdz.append({"id": f"r{ri}", "nr": ri, "tytul": r["tytul"], "start": uj[0]["start"], "koniec": uj[-1]["koniec"],
                          "sek": round(uj[-1]["koniec"] - uj[0]["start"], 3), "ujecia": [u["id"] for u in uj]})
            chwile[f"r{ri}"], chwile[f"r{ri}.koniec"] = uj[0]["start"], uj[-1]["koniec"]
    chwile["koniec"] = dlugosc
    napisy = [{"start": x["start"], "koniec": x["end"], "tekst": x["text"]}
              for x in wl.ed.lines_from_words([(w.start, w.end, w.text, w.podzial) for w in slowa_osi], fps=wl.FPS,
                                              ciecia=[u["start"] for u in ujecia[1:]])]
    return {"dlugosc": dlugosc, "mowa_s": round(sum(z["koniec"] - z["start"] for z in zdania), 3), "pauzy": pauzy,
            "rozdzialy": rozdz, "ujecia": ujecia, "zdania": zdania, "chwile": chwile, "napisy": napisy,
            "_kawalki": kawalki, "_slowa": slowa_osi}


def tempo_narracji(os_: dict) -> float:
    """Słowa na sekundę tak, jak słyszy je widz: od pierwszego do ostatniego zdania, z pauzami między nimi."""
    if not os_["zdania"]:
        return 0.0
    czas = os_["zdania"][-1]["koniec"] - os_["zdania"][0]["start"]
    return sum(len(z["tekst"].split()) for z in os_["zdania"]) / czas if czas > 0 else 0.0


def kontrola_osi(os_: dict, cel: tuple[float, float] | None) -> list[str]:
    """Ostrzeżenia po syntezie: tempo lektora, krótkie ujęcia, rozdziały w krótkim filmie, długość względem celu."""
    out = []
    tempo = tempo_narracji(os_)
    if tempo > TEMPO_MAX:
        out.append(f"lektor mówi {tempo:.2f} słowa/s razem z pauzami (> {TEMPO_MAX}): --tempo -5% albo krótszy tekst")
    for u in os_["ujecia"]:
        if u["sek"] < UJECIE_MIN and len(os_["ujecia"]) > 1:
            out.append(f"{u['id']} trwa {u['sek']:.1f} s (< {UJECIE_MIN:g} s): połącz akapit z sąsiednim")
    rozdz = os_["rozdzialy"]
    if len(rozdz) > 1 and os_["dlugosc"] < ROZDZIALY_OD:
        out.append(f"{len(rozdz)} rozdziały w filmie {os_['dlugosc']:.0f} s: rozdziały i ich plansze dopiero od "
                   f"{ROZDZIALY_OD / 60:.0f} min (krótszy film = jedna opowieść bez podziału)")
    elif len(rozdz) > 1:
        out += [f"rozdział {r['id']} „{r['tytul']}” trwa {r['sek']:.0f} s (< {ROZDZIAL_MIN:g} s): połącz z sąsiednim"
                for r in rozdz if r["sek"] < ROZDZIAL_MIN]
    if cel and not cel[0] <= os_["dlugosc"] <= cel[1]:
        out.append(f"film ma {os_['dlugosc']:.1f} s, a cel to {cel[0]:g}–{cel[1]:g} s: "
                   f"{'skróć' if os_['dlugosc'] > cel[1] else 'rozwiń'} tekst (≈ {WORDS_PER_SEC} słowa/s)")
    return out


def zloz_lektor(mowy_pliki: list[Path], kawalki: list[dict], dlugosc: float, out: Path) -> None:
    """Wycinki mowy wklejone w swoje chwile osi, cisza między nimi: jeden plik, dokładnie co do próbki."""
    import array
    import wave
    bufor = array.array("h", bytes(2 * int(round(dlugosc * SR_LEKTORA))))
    for plik, k in zip(mowy_pliki, kawalki):
        r = subprocess.run(["ffmpeg", "-nostdin", "-v", "error", "-i", str(plik), "-f", "s16le", "-ac", "1",
                            "-ar", str(SR_LEKTORA), "-"], capture_output=True)
        if r.returncode:
            raise wl.FFError(f"ffmpeg nie odczytał {plik}: {r.stderr.decode(errors='replace')[-300:]}")
        pcm = array.array("h")
        pcm.frombytes(r.stdout[:len(r.stdout) // 2 * 2])
        a, b = int(round(k["od"] * SR_LEKTORA)), min(len(pcm), int(round(k["do"] * SR_LEKTORA)))
        na = int(round(k["na"] * SR_LEKTORA))
        for i, v in enumerate(pcm[a:b], na):
            if i >= len(bufor):
                break
            bufor[i] = max(-32768, min(32767, bufor[i] + v))
    wav = out if out.suffix.lower() == ".wav" else out.with_suffix(".tmp.wav")
    with wave.open(str(wav), "wb") as f:
        f.setnchannels(1)
        f.setsampwidth(2)
        f.setframerate(SR_LEKTORA)
        f.writeframes(bufor.tobytes())
    if wav != out:
        wl.run(["ffmpeg", "-y", "-i", str(wav), str(out)])
        wav.unlink()


def _pauzy(spec: str | None) -> dict:
    p = dict(PAUZY)
    for part in filter(None, (spec or "").split(",")):
        k, _, v = part.partition("=")
        if k.strip() not in p:
            raise SystemExit(f"--pauzy: nieznany rodzaj {k.strip()!r} ({', '.join(PAUZY)})")
        p[k.strip()] = float(v)
    return p


def _cel(spec: str | None) -> tuple[float, float] | None:
    if not spec:
        return None
    a, _, b = spec.replace("–", "-").partition("-")
    return float(a), float(b or a)


def fakty_i_wymowa(sciezka_fakty: Path | None, sciezka_wymowa: str | None) -> tuple[dict | None, dict[str, str]]:
    """fakty.json (brief Sherlocka) i słownik wymowy: `slowniczek[].wymowa` z faktów, nadpisany plikiem --wymowa."""
    fakty = json.loads(sciezka_fakty.read_text(encoding="utf-8")) if sciezka_fakty else None
    wymowa = {str(t["termin"]): str(t["wymowa"]) for t in (fakty or {}).get("slowniczek") or []
              if isinstance(t, dict) and t.get("termin") and t.get("wymowa")}
    if sciezka_wymowa:
        wymowa.update({str(k): str(v) for k, v in json.loads(Path(sciezka_wymowa).read_text(encoding="utf-8")).items()})
    return fakty, wymowa


def kontrola_liczb(linie: list[dict], fakty: dict) -> tuple[list[str], list[str]]:
    """Liczby lektora zapisane cyframi kontra fakty.json: z listy niepewnych = błąd, bez pokrycia = ostrzeżenie."""
    pewne, niepewne = wl.liczby_faktow(fakty)
    bledy, ostrz = [], []
    for ln in linie:
        for zapis, rodzaj in wl.sprawdz_liczby(ln["tekst"], pewne, niepewne):
            if rodzaj == "niepewna":
                bledy.append(f"wiersz {ln['wiersz']}: liczba „{zapis}” jest na liście niepewnych w fakty.json: "
                             "nie trafia do lektora")
            else:
                ostrz.append(f"wiersz {ln['wiersz']}: liczba „{zapis}” bez źródła w fakty.json: dopisz ją do briefu "
                             "Sherlocka albo usuń (scenariusz/references/narracja.md, zasada 4)")
    return bledy, ostrz


def cmd_narration(args) -> int:
    zrodlo = Path(args.plik)
    narr = parse_narracja(zrodlo.read_text(encoding="utf-8"))
    sciezka_fakty = Path(args.fakty) if args.fakty else wl.znajdz_fakty(zrodlo.resolve().parent)
    fakty, wymowa = fakty_i_wymowa(sciezka_fakty, args.wymowa)
    linie = linie_narracji(narr, wymowa) if not narr["bledy"] else []
    if fakty is not None:
        b, o = kontrola_liczb(linie, fakty)
        narr["bledy"] += b
        narr["ostrzezenia"] += o
    pauzy, cel = _pauzy(args.pauzy), _cel(args.cel)
    slow = sum(len(ln["tts_slowa"]) for ln in linie)
    szac = slow / WORDS_PER_SEC + sum(pauzy[ln["pauza"]] for ln in linie) + pauzy["koniec"]
    raport = {"ok": not narr["bledy"], "bledy": narr["bledy"], "ostrzezenia": list(narr["ostrzezenia"]),
              "zdania": len(linie), "slowa": sum(len(ln["slowa"]) for ln in linie),
              "ujecia": len({ln["ujecie"] for ln in linie}), "rozdzialy": len(narr["rozdzialy"]),
              "fakty": sciezka_fakty.as_posix() if sciezka_fakty else None,
              "wymowa": sorted({t for ln in linie for t in ln["wymowa"]}),
              "szacunek_s": round(szac, 1)}
    if narr["bledy"] or args.sprawdz:
        if cel and linie and not cel[0] <= szac <= cel[1]:
            raport["ostrzezenia"].append(f"szacunek {szac:.0f} s poza celem {cel[0]:g}–{cel[1]:g} s")
        print(json.dumps(raport, ensure_ascii=False, indent=1))
        return 0 if raport["ok"] else 1
    wl.need("ffmpeg")
    log(f"▶ lektor: {len(linie)} zdań, głos {args.glos}, tempo {args.tempo}")
    mowy_tts = wl.speak_many([{"text": ln["tts"], "voice": args.glos, "rate": args.tempo} for ln in linie])
    mowy = []
    for sp in mowy_tts:
        od, do = granice_mowy(sp)
        mowy.append({"od": od, "do": do, "slowa": sp.words})
    os_ = uloz_os(linie, mowy, pauzy, narr["rozdzialy"])
    out = Path(args.o)
    out.parent.mkdir(parents=True, exist_ok=True)
    zloz_lektor([sp.audio for sp in mowy_tts], os_.pop("_kawalki"), os_["dlugosc"], out)
    slowa = os_.pop("_slowa")
    sciezka_os = Path(args.os) if args.os else out.parent / "os_czasu.json"
    sciezka_os.parent.mkdir(parents=True, exist_ok=True)
    slowa_json, srt = out.with_suffix(".slowa.json"), out.with_suffix(".srt")
    wl.write_json(slowa_json, [{"start": w.start, "end": w.end, "text": w.text, **({"podzial": True} if w.podzial else {})}
                               for w in slowa])
    srt.write_text(wl.build_srt(slowa, fps=wl.FPS, ciecia=[u["start"] for u in os_["ujecia"][1:]]), encoding="utf-8")
    os_ = {"wersja": 1, "zrodlo": zrodlo.as_posix(), "lektor": out.as_posix(), "glos": args.glos, "tempo": args.tempo, **os_}
    wl.write_json(sciezka_os, os_)
    raport["ostrzezenia"] += kontrola_osi(os_, cel)
    raport.update({"dlugosc_s": os_["dlugosc"], "mowa_s": os_["mowa_s"],
                   "tempo_slow_s": round(tempo_narracji(os_), 2),
                   "pliki": {"lektor": out.as_posix(), "os_czasu": sciezka_os.as_posix(), "slowa": slowa_json.as_posix(),
                             "srt": srt.as_posix()},
                   "render": f"html_wideo.py wideo <strona> --preset jarvo --dlugosc {os_['dlugosc']:g}"})
    raport.pop("szacunek_s")
    print(json.dumps(raport, ensure_ascii=False, indent=1))
    return 0


def cmd_voice(args) -> int:
    text = Path(args.plik).read_text(encoding="utf-8") if args.plik else args.tekst
    if not text:
        raise SystemExit("Podaj tekst albo --plik")
    sp = wl.speak_many([{"text": text.strip(), "voice": args.glos, "rate": args.tempo}])[0]
    out = Path(args.o)
    out.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(sp.audio, out)
    wl.write_json(out.with_suffix(".slowa.json"), [w.__dict__ for w in sp.words])
    print(json.dumps({"plik": out.as_posix(), "sek": round(sp.duration, 2), "slowa": len(sp.words),
                      "slowa_json": out.with_suffix(".slowa.json").as_posix()}, ensure_ascii=False))
    return 0


def cmd_voices(_args) -> int:
    for name, note in wl.LOCAL_VOICES.items():
        print(f"{name:<28} {'':<7} {note}{' (domyślny)' if name == wl.DEFAULT_VOICE else ''}")
    for v in wl.list_voices("pl-PL"):
        note = wl.PL_VOICES.get(v["ShortName"], "")
        print(f"{v['ShortName']:<28} {v.get('Gender', ''):<7} {note}")
    print("Wielojęzyczne (też czytają po polsku, inna barwa): en-US-AndrewMultilingualNeural, en-US-AvaMultilingualNeural, "
          "de-DE-SeraphinaMultilingualNeural")
    return 0


def cmd_cache(args) -> int:
    """Rozmiar cache i sprzątanie plików starszych niż N dni (lektor, stock, sceny, rendery)."""
    root = wl.cache_dir()
    now = time.time()
    # świeży pusty katalog mógł właśnie założyć inny render, zanim zapisze w nim pierwszy plik; wiek przed kasowaniem
    # plików, bo ono odmładza katalogi
    katalogi = []
    total = removed = 0
    for p in root.rglob("*"):
        try:
            st = p.lstat()
            if stat.S_ISDIR(st.st_mode) and args.starsze_niz is not None and now - st.st_mtime >= 3600:
                katalogi.append(p)
            elif stat.S_ISREG(st.st_mode):
                if args.starsze_niz is not None and now - st.st_mtime > args.starsze_niz * 86400:
                    p.unlink()
                    removed += st.st_size
                else:
                    total += st.st_size
        except FileNotFoundError:          # inny render właśnie przeniósł plik tymczasowy
            continue
    for d in reversed(katalogi):
        try:
            d.rmdir()                      # jedna operacja: usuń wyłącznie pusty
        except OSError as exc:
            if exc.errno not in (errno.ENOENT, errno.ENOTEMPTY, errno.EEXIST):
                raise
    print(json.dumps({"cache": root.as_posix(), "mb": round(total / 1048576, 1), "usuniete_mb": round(removed / 1048576, 1)},
                     ensure_ascii=False))
    return 0


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    c = sub.add_parser("sprawdz", help="walidacja planu i szacunek długości")
    c.add_argument("plan")
    r = sub.add_parser("render", help="render filmu z planu")
    r.add_argument("plan")
    r.add_argument("--szkic", action="store_true", help="połowa rozdzielczości, szybkie kodowanie")
    r.add_argument("--format", help="np. 9:16,16:9 (domyślnie z planu)")
    g = r.add_mutually_exclusive_group()
    g.add_argument("--wariant", help="nazwa wariantu z planu (domyślnie bazowy)")
    g.add_argument("--wszystkie", action="store_true", help="wszystkie warianty")
    r.add_argument("--out", default="out/wideo")
    sc = sub.add_parser("scenorys", help="scenorys przed renderem: klatka na scenę, kwestia lektora, czas i źródło (bez renderu)")
    sc.add_argument("plan", help="plan.json (krotki-film), os_czasu.json z `narracja` albo kompozycja filmu z kodu "
                    "(katalog projektu HyperFrames, strona .html)")
    sc.add_argument("--kompozycja", help="kompozycja do os_czasu.json, gdy nie leży obok niego: katalog HyperFrames albo "
                    "strona .html z kontraktem jarvo")
    sc.add_argument("--format", help="format scenorysu planu (domyślnie pierwszy z planu)")
    sc.add_argument("--wariant", help="nazwa wariantu z planu (domyślnie bazowy)")
    sc.add_argument("--out", default="out/wideo")
    v = sub.add_parser("lektor", help="sam lektor (MP3 + czasy słów)")
    v.add_argument("tekst", nargs="?")
    v.add_argument("--plik", help="tekst z pliku")
    v.add_argument("-o", required=True)
    v.add_argument("--glos", default=wl.DEFAULT_VOICE)
    v.add_argument("--tempo", default="+0%")
    n = sub.add_parser("narracja", help="lektor z pliku narracji: pauzy z akapitów, oś czasu z chwilami (os_czasu.json)")
    n.add_argument("plik", help="narracja.txt")
    n.add_argument("-o", default="out/wideo/src/lektor.wav", help="plik lektora (.wav, albo .mp3/.m4a)")
    n.add_argument("--os", help="gdzie zapisać os_czasu.json (domyślnie obok lektora; strona animacji czyta go obok siebie)")
    n.add_argument("--glos", default=wl.DEFAULT_VOICE)
    n.add_argument("--tempo", default="+0%")
    n.add_argument("--pauzy", help="np. zdanie=0.4,akapit=1.2 (domyślnie " + ",".join(f"{k}={v:g}" for k, v in PAUZY.items()) + ")")
    n.add_argument("--cel", help="docelowa długość w s, np. 60-90 (ostrzeżenie poza zakresem)")
    n.add_argument("--fakty", help="brief Sherlocka (domyślnie fakty.json obok narracji albo katalog wyżej): liczby "
                   "lektora muszą mieć w nim źródło, słowniczek daje wymowę terminów")
    n.add_argument("--wymowa", help='JSON {"Next.js": "nekst dżej es"}: jak lektor ma czytać termin (napis zostaje w pisowni)')
    n.add_argument("--sprawdz", action="store_true", help="tylko kontrola tekstu i szacunek długości, bez syntezy")
    sub.add_parser("glosy", help="głosy lektora: lokalne i Edge TTS")
    k = sub.add_parser("cache", help="rozmiar cache; --starsze-niz N usuwa pliki starsze niż N dni")
    k.add_argument("--starsze-niz", type=float, default=None)
    args = ap.parse_args(argv)
    try:
        return {"render": cmd_render, "sprawdz": cmd_check, "scenorys": cmd_scenorys, "lektor": cmd_voice,
                "narracja": cmd_narration, "glosy": cmd_voices, "cache": cmd_cache}[args.cmd](args)
    except wl.FFError as exc:
        print(f"✗ {exc}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
