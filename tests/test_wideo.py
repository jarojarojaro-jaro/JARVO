"""Wideograf (jarvo-wideo): biblioteka napisów i lektora, plan filmu, stock, montaż, kontrola i render end-to-end."""

from __future__ import annotations

import json
import math
import os
import re
import shutil
import struct
import subprocess
import sys
from pathlib import Path

import pytest

import atrapy
from conftest import REPO, load_script, uruchom_bash

needs_ffmpeg = pytest.mark.skipif(not shutil.which("ffmpeg"), reason="brak FFmpeg")


# ------------------------------------------------------------------ napisy

# ------------------------------------------------------------------ plan

def plan_base(tmp_path):
    img = tmp_path / "a.jpg"
    img.write_bytes(b"x")
    return {"tytul": "Test", "formaty": ["9:16"], "lektor": {"glos": "pl-PL-ZofiaNeural"},
            "sceny": [{"tekst": "Krótki hook.", "ujecie": {"plik": str(img)}},
                      {"tekst": "Druga scena.", "ujecie": {"kolor": "#112233"}}],
            "warianty": [{"nazwa": "B", "lektor": {"glos": "pl-PL-MarekNeural"}, "sceny": {"1": {"tekst": "Inny hook."}}}]}


# ------------------------------------------------------------------ stock i montaż

TRF = """VID.STAB 1
#      accuracy = 15
Frame 1 (List 0 [])
Frame 2 (List 3 [(LM 4 -2 293 81 48 0.68 1.29),(LM 5 -1 558 147 48 0.26 0.74),(LM 40 30 346 81 48 0.55 1.27)])
Frame 3 (List 2 [(LM -3 2 293 81 48 0.68 1.29),(LM -1 0 558 147 48 0.26 0.74)])
"""


# ------------------------------------------------------------------ render end-to-end (bez sieci: bez lektora)

def _ov(id_, sek, lic, wer="1.0", source="freesound", url="https://freesound.org/people/a/sounds/1/"):
    return {"id": id_, "title": f"t-{id_}", "duration": int(sek * 1000), "license": lic, "license_version": wer,
            "license_url": f"https://creativecommons.org/x/{lic}", "attribution": f'"t-{id_}" by a is licensed under CC {lic}',
            "creator": "a", "creator_url": "https://freesound.org/people/a", "foreign_landing_url": url, "source": source,
            "url": f"https://cdn.freesound.org/previews/1/{id_}-hq.mp3", "tags": [{"name": "whoosh"}]}


def _zapisz(p, dane: bytes):
    p.write_bytes(dane)
    return p


def _ttf(*znaki: str) -> bytes:
    """Najmniejszy plik TTF z samą tabelą cmap (format 4): każdy znak wskazuje glif 1."""
    kody = sorted(ord(z) for z in znaki) + [0xFFFF]
    n = len(kody)
    pole = lambda wartosci: b"".join(struct.pack(">H", w & 0xFFFF) for w in wartosci)   # noqa: E731
    sub = (struct.pack(">HHHHHHH", 4, 16 + 8 * n, 0, 2 * n, 0, 0, 0) + pole(kody) + b"\0\0" + pole(kody)
           + pole([1 - k for k in kody]) + pole([0] * n))
    cmap = struct.pack(">HHHHI", 0, 1, 3, 1, 12) + sub
    return struct.pack(">IHHHH", 0x10000, 1, 16, 0, 0) + b"cmap" + struct.pack(">III", 0, 28, len(cmap)) + cmap


def _ffmpeg_z(*filtry: str) -> bool:
    if not (shutil.which("ffmpeg") and shutil.which("ffprobe")):
        return False
    out = subprocess.run(["ffmpeg", "-hide_banner", "-filters"], capture_output=True, text=True).stdout
    return all(f" {f} " in out for f in filtry)


# ------------------------------------------------------------------ narzędzia npm floty natywnie (infra/node, HyperFrames)

NODE = REPO / "infra" / "node"


def test_lock_npm_floty_z_hyperframes_i_sumami():
    """infra/node/package-lock.json (docs/NATYWNIE.md P02, I32): te same paczki co package.json, HyperFrames 0.10.58
    w tym samym locku, każda paczka z sumą integrity z registry.npmjs.org; wersja jak w toolbox.yaml Wideografa."""
    pkg = json.loads((NODE / "package.json").read_text(encoding="utf-8"))
    lock = json.loads((NODE / "package-lock.json").read_text(encoding="utf-8"))
    assert lock["lockfileVersion"] == 3 and lock["name"] == pkg["name"]
    assert lock["packages"][""]["dependencies"] == pkg["dependencies"]
    paczki = {k: v for k, v in lock["packages"].items() if k}
    for nazwa, wersja in pkg["dependencies"].items():
        assert paczki[f"node_modules/{nazwa}"]["version"] == wersja, nazwa
    assert pkg["dependencies"]["hyperframes"] == "0.10.58"
    for k, v in paczki.items():
        if v.get("link"):
            continue
        assert v["integrity"].startswith("sha512-") and v["resolved"].startswith("https://registry.npmjs.org/"), k
    toolbox = (REPO / "profiles" / "jarvo-wideo" / "toolbox.yaml").read_text(encoding="utf-8")
    hf = re.escape(pkg["dependencies"]["hyperframes"])
    assert re.search(rf"name: hyperframes, .*version: {hf}, .*hyperframes@{hf} z infra/node", toolbox)
    assert b"\r\n" not in (NODE / "package-lock.json").read_bytes()


def test_test_na_zywo_mediow_bez_instalacji(tmp_path):
    """tests/live/natywnie_media.py: dziewięć punktów jak w opisie, PNG napisu i GLB sześcianu poprawne, kod STT i TTS
    bramy się kompiluje, --dopusc z powodem i nieznane punkty (kod 2), a bez instalacji raport z błędem i czasem i kod 1
    (bez śladu na ekranie i bez plików poza katalogiem wyników); opis nie obiecuje kroku CI."""
    import base64
    nm = load_script("tests/live/natywnie_media.py", "jarvo_test_natywnie_media")
    assert [nr for nr, _o, _f in nm.PUNKTY] == ["1", "2", "3", "4", "5", "6", "7", "8", "9"]
    compile(nm.GLOS_BRAMY, "glos_bramy", "exec")
    assert all(f"  {nr}. " in nm.__doc__ for nr, _o, _f in nm.PUNKTY)
    assert "natywnie.yml" not in nm.__doc__ and "CI (" not in nm.__doc__
    png = base64.b64decode(nm.png_napisu(8, 10).split(",", 1)[1])
    assert png.startswith(b"\x89PNG\r\n\x1a\n") and struct.unpack(">II", png[16:24]) == (8, 10)
    glb = nm.glb_szescianu()
    magia, wersja, dlugosc = struct.unpack("<III", glb[:12])
    js_dl, js_typ = struct.unpack("<II", glb[12:20])
    gltf = json.loads(glb[20:20 + js_dl])
    assert (magia, wersja, dlugosc, js_typ) == (0x46546C67, 2, len(glb), 0x4E4F534A) and len(glb) % 4 == 0
    assert gltf["accessors"][0]["count"] == 8 and gltf["buffers"][0]["byteLength"] == 96 + 72
    assert nm.dopuszczenia("5=runner bez GPU; 9=x") == {"5": "runner bez GPU", "9": "x"} and nm.dopuszczenia("") == {}
    with pytest.raises(ValueError):
        nm.dopuszczenia("5")
    with pytest.raises(SystemExit) as e:
        nm.main(["--wyniki", str(tmp_path / "wyniki"), "--punkty", "10"])
    assert e.value.code == 2
    assert nm.main(["--wyniki", str(tmp_path / "wyniki"), "--korzen", str(tmp_path / "brak")]) == 1
    raport = json.loads((tmp_path / "wyniki" / "raport.json").read_text(encoding="utf-8"))
    assert raport["ok"] is False and "brak instalacji Jarva" in raport["blad"] and raport["s"] >= 0
    assert sorted(p.name for p in tmp_path.iterdir()) == ["wyniki"]


ATRAPA_PLAYWRIGHT = r"""
// atrapa playwright-core: zapisuje opcje chromium.launch i robi „zrzut” (pusty PNG) w podanym miejscu
const fs = require('fs');
const zapis = process.env.ATRAPA_PW_ZAPIS;
const strona = { goto: async () => {}, evaluate: async () => {}, close: async () => {},
                 screenshot: async (o) => fs.writeFileSync(o.path, Buffer.from('89504e47', 'hex')) };
module.exports.chromium = { launch: async (o) => { fs.writeFileSync(zapis, JSON.stringify(o));
                                                   return { newPage: async () => strona, close: async () => {} }; } };
"""


def _bez_piaskownicy_tutaj() -> bool:
    """To samo co bezPiaskownicy() w render_html.cjs i cad_render.cjs dla tego komputera."""
    if not sys.platform.startswith("linux"):
        return False

    def czytaj(p):
        try:
            return Path(p).read_text(encoding="utf-8")
        except OSError:
            return ""
    return (os.geteuid() == 0 or Path("/.dockerenv").exists() or "docker" in czytaj("/proc/1/cgroup")
            or czytaj("/proc/sys/kernel/apparmor_restrict_unprivileged_userns").strip() == "1")


@pytest.mark.skipif(not shutil.which("node"), reason="brak node")
def test_render_html_studia_z_piaskownica_poza_kontenerem(tmp_path):
    """render_html.cjs Studia naprawdę z piaskownicą Chromium poza kontenerem (kontrola-17): playwright-core dodaje
    --no-sandbox sam, gdy chromiumSandbox nie jest true, więc skrypt podaje chromiumSandbox jawnie, a --no-sandbox
    tylko tam, gdzie piaskownica nie ruszy (Linux jako root, kontener, zakaz przestrzeni nazw). Uruchomienie na
    atrapie playwright-core z NODE_PATH (jak narzędzia npm floty), plik wyniku z „/” w ścieżce."""
    nm = tmp_path / "node_modules" / "playwright-core"
    nm.mkdir(parents=True)
    (nm / "package.json").write_text('{"name": "playwright-core", "main": "index.js"}', encoding="utf-8")
    (nm / "index.js").write_text(ATRAPA_PLAYWRIGHT, encoding="utf-8")
    (tmp_path / "g.html").write_text("<html><body>Zażółć</body></html>", encoding="utf-8")
    zapis = tmp_path / "launch.json"
    env = {**os.environ, "NODE_PATH": str(tmp_path / "node_modules"), "ATRAPA_PW_ZAPIS": str(zapis),
           "CHROME_PATH": str(tmp_path / "g.html")}
    p = subprocess.run(["node", str(REPO / "profiles" / "jarvo-studio" / "scripts" / "render_html.cjs"),
                        str(tmp_path / "g.html"), str(tmp_path / "out" / "post"), "--size", "100x50"],
                       env=env, capture_output=True, text=True, encoding="utf-8", timeout=60)
    assert p.returncode == 0, p.stderr
    opcje = json.loads(zapis.read_text(encoding="utf-8"))
    bez = _bez_piaskownicy_tutaj()
    assert opcje["chromiumSandbox"] is (not bez) and ("--no-sandbox" in opcje["args"]) is bez
    assert Path(opcje["executablePath"]) == tmp_path / "g.html"                 # przeglądarka z CHROME_PATH
    wynik = json.loads(p.stdout)
    assert wynik["outputs"][0]["file"].endswith("out/post-100x50.png") and "\\" not in wynik["outputs"][0]["file"]


# ------------------------------------------------------------------ html_wideo (animacja HTML / Lottie → wideo)

# ------------------------------------------------------------------ rodzaje filmu i inspiracje

RODZAJE_DIR = REPO / "profiles/jarvo-wideo/skills/wideo/rodzaje-filmu"
SEKCJE = ["## Wynik", "## Silnik", "## Struktura", "## Rzemiosło", "## Brief", "## Pułapki", "## Kontrola", "## Inspiracje"]


# ------------------------------------------------------------------ rytm muzyki i mrugnięcia klatek
def _wscript(name):
    import importlib.util as iu
    sys.path.insert(0, str(REPO / "profiles" / "jarvo-wideo" / "scripts"))
    spec = iu.spec_from_file_location(name, REPO / "profiles" / "jarvo-wideo" / "scripts" / f"{name}.py")
    mod = iu.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


@pytest.mark.skipif(not shutil.which("ffmpeg"), reason="brak ffmpeg")
def test_rytm_finds_tempo_grid_and_drop(tmp_path):
    rytm = _wscript("rytm")
    p = 0.46875   # 128 BPM, pierwszy bit 0.2 s, głośniej od 7.7 s (drop), mocny bit co takt
    expr = (f"if(gte(t,0.2), sin(2*PI*55*t)*exp(-25*mod(t-0.2,{p}))*if(eq(mod(floor((t-0.2)/{p}),4),0),1,0.55)"
            f"*if(lt(t,7.7),0.25,1), 0)")
    wav = tmp_path / "beat.wav"
    subprocess.run(["ffmpeg", "-loglevel", "error", "-y", "-f", "lavfi", "-i", f"aevalsrc='{expr}':s=44100:d=16", str(wav)], check=True)
    r = rytm.analyze(wav)
    assert r["bpm"] == pytest.approx(128, abs=0.5)
    assert r["pierwszy_bit"] == pytest.approx(0.2, abs=0.03)
    assert r["drop"] == pytest.approx(7.7, abs=0.05)
    assert r["takty"][1] - r["takty"][0] == pytest.approx(4 * p, abs=0.02)


@pytest.mark.skipif(not shutil.which("ffmpeg"), reason="brak ffmpeg")
def test_rytm_sfx_peak(tmp_path):
    rytm = _wscript("rytm")
    wav = tmp_path / "klik.wav"
    subprocess.run(["ffmpeg", "-loglevel", "error", "-y", "-f", "lavfi", "-i",
                    "aevalsrc='if(gte(t,0.15),sin(2*PI*900*t)*exp(-40*(t-0.15)),0)':s=44100:d=0.6", str(wav)], check=True)
    assert rytm.peak(wav)["szczyt"] == pytest.approx(0.15, abs=0.02)


def _perkusja_wav(path, bpm=120.0, dur=20.0, first=0.25, glosna=None, przesun=0.0):
    """Pętla perkusji: stopa na 1 i 3 (55 Hz ze spadkiem wysokości), werbel na 2 i 4 (szum), talerz na ósemkach
    (9 kHz); `glosna` = chwila jednej mocniejszej stopy. Bez ffmpeg (moduł wave)."""
    import random
    import wave
    sr, p = 44100, 60 / bpm
    rnd = random.Random(7)
    x = [0.0] * int(sr * dur)

    def dodaj(t0, dl, f):
        i0 = int((t0 + przesun) * sr)
        for i in range(max(0, i0), min(len(x), i0 + int(dl * sr))):
            x[i] += f((i - i0) / sr)
    k = 0
    while first + k * p / 2 < dur:
        t = first + k * p / 2
        dodaj(t, 0.05, lambda u: 0.12 * math.sin(2 * math.pi * 9000 * u) * math.exp(-60 * u))
        if k % 2 == 0:
            if (k // 2) % 2 == 0:
                g = 1.0 if glosna is not None and abs(t - glosna) < 0.01 else 0.55
                dodaj(t, 0.4, lambda u, g=g: g * math.sin(2 * math.pi * (55 * u + 2 * (1 - math.exp(-30 * u)))) * math.exp(-8 * u))
            else:
                dodaj(t, 0.2, lambda u: 0.35 * rnd.uniform(-1, 1) * math.exp(-18 * u))
        k += 1
    with wave.open(str(path), "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(sr)
        w.writeframes(b"".join(int(max(-1.0, min(1.0, v)) * 32000).to_bytes(2, "little", signed=True) for v in x))
    return path


def test_rytm_siatka_pol_i_podwojna():
    """Za wolna siatka gubi werbel na 2 i 4, za szybka ma puste bity: wygrywa prawdziwe tempo (bez ffmpeg)."""
    rytm = _wscript("rytm")
    p = 0.5
    uderzenia = sorted([{"t": round(0.25 + k * p, 3), "s": 0.8, "k": "stopa" if k % 2 == 0 else "werbel"}
                        for k in range(32)], key=lambda u: u["t"])
    for okres in (1.0, 0.25):                                              # 60 i 240 BPM zamiast 120
        first, per, siatka = rytm.wybierz_siatke(0.25, okres, 16.5, uderzenia)
        assert per == pytest.approx(0.5) and first == pytest.approx(0.25) and siatka["mnoznik"] != 1
    first, per, siatka = rytm.wybierz_siatke(0.25, 0.5, 16.5, uderzenia)
    assert per == 0.5 and siatka["mnoznik"] == 1 and siatka["ocena"] == "pewna"
    assert siatka["trafienia"] == 1 and siatka["sredni_blad_ms"] == 0
    nai = rytm.najmocniejsze([{"t": 0.25 + k * p, "s": 0.5 + (0.4 if k in (4, 6, 20) else 0), "k": "stopa"}
                              for k in range(0, 32, 2)], [0.25 + k * p for k in range(32)], p)
    assert [o["t"] for o in nai] == [2.25, 10.25] and all(o["na_bicie"] for o in nai)   # 6 za blisko 4 (< 16 bitów)
    nai = rytm.najmocniejsze([{"t": 0.75, "s": 1.0, "k": "stopa"}, {"t": 4.5, "s": 1.0, "k": "stopa"},
                              {"t": 4.25, "s": 0.6, "k": "stopa"}, {"t": 12.25, "s": 0.5, "k": "stopa"}],
                             [0.25 + k * p for k in range(32)], p)
    assert [o["t"] for o in nai] == [4.25, 12.25]          # w 1. sekundzie i w pół bitu: nie, choć głośniejsze
    assert rytm.opis_talerzy([{"t": 0.0, "do": 2.0, "talerze": 8}, {"t": 2.0, "do": 4.0, "talerze": 1},
                              {"t": 4.0, "do": 5.1, "talerze": 0}]) == [
        "takt 1 (0.0–2.0 s): talerze gęsto", "takty 2–3 (2.0–5.1 s): talerze rzadko"]
    assert rytm.czasy_planu([{"sfx": "pop", "t": 1.2}, {"t": 0.4, "na_bit": False}, 2.0]) == [1.2, 2.0]
    assert rytm.czasy_planu({"ciecia": {"co_takt": [0.25, 2.25]}}) == [0.25, 2.25]


@pytest.mark.skipif(not shutil.which("ffmpeg"), reason="brak ffmpeg")
def test_rytm_pasma_perkusji(tmp_path):
    """Stopa, werbel i talerze z osobnych pasm; najmocniejsza stopa wskazana jako miejsce na uderzenie kadru."""
    rytm = _wscript("rytm")
    r = rytm.analyze(_perkusja_wav(tmp_path / "petla.wav", glosna=10.25))
    assert r["bpm"] == pytest.approx(120, abs=0.5) and r["siatka"]["ocena"] in ("pewna", "dobra")
    po = {k: [u["t"] for u in r["uderzenia"] if u["k"] == k] for k in ("stopa", "werbel", "talerz")}
    assert len(po["stopa"]) == pytest.approx(20, abs=1) and len(po["werbel"]) == pytest.approx(20, abs=1)
    assert all(abs((t - 0.25) % 1.0) < 0.03 or abs((t - 0.25) % 1.0 - 1) < 0.03 for t in po["stopa"])
    assert all(abs((t - 0.75) % 1.0) < 0.03 or abs((t - 0.75) % 1.0 - 1) < 0.03 for t in po["werbel"])
    assert len(po["talerz"]) >= 70                                          # ósemki: 4 na sekundę
    assert 10.25 in [round(o["t"], 2) for o in r["najmocniejsze"]] or \
        any(abs(o["t"] - 10.25) < 0.02 for o in r["najmocniejsze"])
    assert all(i["talerze"] >= 7 for i in r["takty_info"][:-1])


def test_narzedzia_exempts_exact_pins_from_uv_quarantine():
    """Obraz Hermesa ma exclude-newer 14 dni: dokładne piny (playwright==X) muszą być zwolnione, reszta nie."""
    nz = _wscript("narzedzia")
    assert nz.uv_exempt(["numpy", "playwright==1.63.0", "imageio"]) == ["--exclude-newer-package", "playwright=false"]
    assert nz.py_module("playwright==1.63.0") == "playwright" and nz.py_module("pillow") == "PIL"


@pytest.mark.skipif(not shutil.which("node"), reason="brak node")
def test_ruch_js_characters_landing_and_smear(tmp_path):
    """ruch.js: 6 charakterów, lądowanie kończy się dokładnie w celu (skala 1, bez ściśnięcia), przestrzelenie skali
    = `przestrzal`, wyjście szybsze od wejścia, smuga rysuje kapsułę tylko przy ruchu."""
    skrypt = tmp_path / "t.mjs"
    skrypt.write_text("""
import * as R from %s;
const out = {};
for (const [n, c] of Object.entries(R.CHARAKTERY)) {
  let maxS = 0, minSy = 9;
  for (let i = 0; i <= 200; i++) { const l = R.ladowanie(i / 200 * c.czas, 0, n); maxS = Math.max(maxS, l.skala); minSy = Math.min(minSy, l.sy); }
  const kon = R.ladowanie(c.czas + 1, 0, n), pocz = R.ladowanie(-1, 0, n);
  out[n] = {maxS, minSy, kon: [kon.p, kon.skala, kon.sy, kon.u], pocz: [pocz.p, pocz.skala], wyj: R.wyjscie(c.czas * 0.5, 0, n).p};
}
const ops = [];
const g = {save() {}, restore() {}, beginPath() {}, moveTo(...a) { ops.push(['m', ...a]); }, lineTo(...a) { ops.push(['l', ...a]); },
           stroke() { ops.push(['s']); }, createLinearGradient() { return {addColorStop(o, c) { ops.push(['c', o, c]); }}; }};
const ruch = R.smuga(g, (t) => [1000 * t, 50], 1, 10, '#ff3300');
const stoi = R.smuga(g, () => [5, 5], 1, 10, '#ff3300');
let blad = '';
try { R.ladowanie(0, 0, 'nerwowy'); } catch (e) { blad = String(e.message); }
console.log(JSON.stringify({out, ops, ruch, stoi, blad, rozc: R.rozciagniecie(0)}));
""" % json.dumps((REPO / "profiles/jarvo-wideo/scripts/ruch.js").as_uri()), encoding="utf-8")
    wynik = json.loads(subprocess.run(["node", str(skrypt)], capture_output=True, text=True, encoding="utf-8",
                                      check=True).stdout)
    out = wynik["out"]
    assert list(out) == ["zaufanie", "luksus", "odwazny", "zabawny", "spokojny", "przyjazny"]
    for n, w in out.items():
        assert w["kon"] == [1, 1, 1, 1] and w["pocz"] == [0, 0.92], n             # koniec w celu, start od 0,92
        assert w["wyj"] == 0, n                                                    # wyjście = połowa czasu wejścia
    assert out["zaufanie"]["maxS"] == pytest.approx(1.0) and out["zaufanie"]["minSy"] == 1   # nie skacze, nie ściska
    assert out["odwazny"]["maxS"] == pytest.approx(1.12, abs=0.002) and out["odwazny"]["minSy"] < 0.9
    assert out["luksus"]["maxS"] == pytest.approx(1.02, abs=0.002)
    assert wynik["ruch"] is True and wynik["stoi"] is False
    assert ["c", 0, "#ff330000"] in wynik["ops"] and ["c", 1, "#ff3300"] in wynik["ops"]   # ogon przezroczysty
    assert "nieznany charakter" in wynik["blad"] and wynik["rozc"] == {"sx": 1, "sy": 1}


@pytest.mark.skipif(not shutil.which("node"), reason="brak node")
def test_style_motion_js_modules(tmp_path):
    """Moduły technik stylów (kreska, morph, crt, plotno, piksel): ta sama klatka = ten sam rysunek, nowe ziarno =
    wrzenie linii o ~2 px, arkusz ekspozycji liczy rysunki, morph trzyma pole i przechodzi przez koło, ściśnięcie
    nie zmienia pola, kafle papieru i ziarna bez szwu i bez przesunięcia jasności, paleta przechodzi stopniami."""
    d = REPO / "profiles/jarvo-wideo/scripts"
    skrypt = tmp_path / "t.mjs"
    skrypt.write_text("""
import * as K from %s; import * as M from %s; import * as C from %s; import * as P from %s; import * as X from %s;
const g = {beginPath() {}, moveTo() {}, lineTo() {}, closePath() {}, fill() {}, save() {}, restore() {}, clip() {}};
const linia = (z) => K.kreska(g, [[100, 100], [300, 140], [500, 100]], {ziarno: z});
const a = linia(3), b = linia(3), c = linia(4);
const plan = [[0, 2], [8, 1], [24, 2]];
const pr = M.para([[0, 0], [100, 0], [100, 100], [0, 100]], [[300, 0], [400, 100], [200, 100]], {n: 120});
const pol = M.przemiana(pr, 0.5), [sx, sy] = M.srodek(pol), Q = M.macierzScisku(0.7, 1.3);
const papier = P.kafelPapieru(256), ziarno = P.kafelZiarna(64);
let szew = 0, sr = 0;
for (let y = 0; y < 256; y++) szew = Math.max(szew, Math.abs(papier[y * 256 * 4] - papier[(y * 256 + 255) * 4]));
for (let i = 0; i < ziarno.length; i += 4) sr += ziarno[i];
const bf = X.bufor(8, 4); X.linia(bf, 0, 0, 7, 3, 2);
const pal = X.paleta(['#000000', '#ffffff', '#808080', '#404040', '#c0c0c0'], {dzien: [1, 0], noc: [0, 1]});
console.log(JSON.stringify({
  ten_sam: JSON.stringify(a) === JSON.stringify(b),
  wrzenie: Math.max(...a.map((p, i) => Math.hypot(p[0] - c[i][0], p[1] - c[i][1]))),
  eksp: [0, 7, 8, 23, 24, 26].map((f) => { const e = K.ekspozycja(f, plan); return [e.f, e.id, e.krok]; }),
  rys: K.rysunek(1.0, 24),
  pola: [M.pole(M.przemiana(pr, 0)), M.pole(pol), M.pole(M.przemiana(pr, 1))],
  promienie: pol.map((p) => Math.hypot(p[0] - sx, p[1] - sy)),
  det: Q[0] * Q[3] - Q[1] * Q[2], uderzenie: [M.uderzenie(1 - 2 / 30, 1), M.uderzenie(1, 1), M.uderzenie(3, 1)],
  kolor: [M.mieszajKolor('#ff0000', '#0000ff', 0), M.mieszajKolor('#ff0000', '#0000ff', 1), M.zOklab(M.oklab('#ffb627'))],
  szew, srednia: sr / (ziarno.length / 4), kropka: [P.promienKropki(1, 6.5), P.promienKropki(0, 6.5)],
  bres: Array.from(bf.px).join(''), stopnie: [0, 0.2, 0.5, 1].map((u) => Array.from(pal.tablica('dzien', 'noc', u))),
  bayer: [0, 1, 2, 3].flatMap((y) => [0, 1, 2, 3].map((x) => X.bayer(x, y))).filter((v) => v < 0.5).length,
  tryby: Object.keys(C.TRYBY), wl: [C.wlaczanie(0, 0), C.wlaczanie(1, 0), C.wylaczanie(0.1, 0)],
}));
""" % tuple(json.dumps((d / n).as_uri()) for n in ("kreska.js", "morph.js", "crt.js", "plotno.js", "piksel.js")), encoding="utf-8")
    w = json.loads(subprocess.run(["node", str(skrypt)], capture_output=True, text=True, encoding="utf-8", check=True).stdout)
    assert w["ten_sam"] and 1.0 < w["wrzenie"] < 3.0                     # amp 2,2 px: widać, ale linia ta sama
    assert w["eksp"] == [[0, 0, 2], [6, 3, 2], [8, 4, 1], [23, 19, 1], [24, 20, 2], [26, 21, 2]]
    assert w["rys"]["t"] == 1 and w["rys"]["krok"] == 2 and w["rys"]["id"] == 12
    assert w["pola"][0] == pytest.approx(10000) and w["pola"][1] == pytest.approx(10000, rel=0.01)
    assert w["pola"][2] == pytest.approx(5000 * 2, rel=0.01)              # trójkąt 200×100 → pole 10 000
    assert max(w["promienie"]) - min(w["promienie"]) < 0.5                # w połowie drogi: koło
    assert w["det"] == pytest.approx(1) and w["uderzenie"][0] == 0 and w["uderzenie"][2] == 0 and w["uderzenie"][1] > 0
    assert w["kolor"] == ["#ff0000", "#0000ff", "#ffb627"]
    assert w["szew"] <= 3 and w["srednia"] == pytest.approx(128, abs=2)
    assert w["kropka"][0] == 0 and w["kropka"][1] == pytest.approx(6.5 / 2 * 2 ** 0.5)
    assert w["bres"] == "22000000002200000000220000000022"
    assert w["stopnie"] == [[1, 0], [4, 3], [3, 4], [0, 1]]               # biel → jasnoszary → ciemnoszary → czerń
    assert w["bayer"] == 8 and w["tryby"] == ["crt", "vhs", "hud"] and w["wl"] == [0, 1, 0.5]


def _shotcraft(root):
    """Mała kopia video-shotcraft: library.json, dwie karty, ATTRIBUTION z tabelą kart z cudzych filmów."""
    (root / "gallery" / "api").mkdir(parents=True)
    (root / "references" / "shots" / "camera").mkdir(parents=True)
    (root / "references" / "shots" / "typography").mkdir(parents=True)
    karty = [
        {"name": "crash-zoom-punch", "category": "camera", "energy": "高（瞬时）", "duration": "约 0.5s", "summary": "急推",
         "use": "强调", "intention": "", "source": "references/shots/camera/crash-zoom-punch.md", "styles": [{"key": "crash-zoom-punch"}]},
        {"name": "paper-title-card", "category": "typography", "energy": "低（呼吸）", "duration": "1.7s", "summary": "纸上标题",
         "use": "title", "intention": "", "source": "references/shots/typography/paper-title-card.md", "styles": [{"key": "paper"}]},
        {"name": "blur-slide", "category": "typography", "energy": "A 中低", "duration": "1s", "summary": "模糊滑入",
         "use": "", "intention": "", "source": "references/shots/typography/blur-slide.md", "styles": []},
        {"name": "shot-transitions", "category": "transition", "energy": "n/a（技法卡）", "duration": "", "summary": "转场",
         "use": "", "intention": "", "source": "references/shots/transition/shot-transitions.md", "styles": []},
    ]
    (root / "gallery" / "api" / "library.json").write_text(json.dumps({"cards": karty}, ensure_ascii=False), encoding="utf-8")
    (root / "references" / "shots" / "camera" / "crash-zoom-punch.md").write_text(
        "---\nname: crash-zoom-punch\n能量: 高\n---\n## 参考实现\n`demos/camera/crash-zoom-punch/CrashZoom.tsx`\n", encoding="utf-8")
    (root / "references" / "shots" / "typography" / "paper-title-card.md").write_text(
        "---\nname: paper-title-card\n---\n## 参考实现\ndemos/typography/paper-title-card/PaperTitleCard.tsx（原 template）\n"
        "原片出处：notion-ai.mp4 0:03\n", encoding="utf-8")
    (root / "references" / "shots" / "ATTRIBUTION.md").write_text(
        "# x\n## 逐卡来源映射\n| 来源 | 卡片 |\n|---|---|\n| remotion-bits.dev | `blur-slide`、`card-stack` |\n", encoding="utf-8")


SONDA_STRONA = """<html><body style="margin:0;width:400px;height:300px;overflow:hidden">
<div style="position:absolute;inset:0;overflow:hidden">
 <div style="position:absolute;left:20px;top:20px;width:60px;height:50px;overflow:hidden;font:40px/50px sans-serif">
  <div style="transform:translateY(-150px)">""" + "".join(f"<div>{i}</div>" for i in range(10)) + """</div></div>
 <div style="position:absolute;left:330px;top:200px;font:30px sans-serif;white-space:nowrap">poza kadrem</div>
 <div style="position:absolute;left:20px;top:120px;font:30px sans-serif"><span>Chleb</span> <span>co</span> <span>rano</span></div>
 <div style="position:absolute;left:200px;top:20px;width:80px;height:60px;overflow:hidden;font:40px/40px sans-serif">
  <div style="transform:translateY(-45px)"><div>8</div><div>9</div></div></div>
</div></body></html>"""


# ------------------------------------------------------------------ dwa ekrany (split screen)

# ------------------------------------------------------------------ lektor lokalny (Matcha PL, Paradee EN, jarvo-tts)

def _jarvo_tts():
    import importlib.machinery
    import importlib.util
    path = str(REPO / "infra" / "bin" / "jarvo-tts")
    loader = importlib.machinery.SourceFileLoader("jarvo_tts", path)
    spec = importlib.util.spec_from_loader("jarvo_tts", loader)
    mod = importlib.util.module_from_spec(spec)
    loader.exec_module(mod)
    return mod


def test_jarvo_tts_zdania_bez_ciecia_na_skrotach():
    t = _jarvo_tts()
    assert t.podziel_zdania("Shipped on Oct. 5th, Dr. Smith said it is 42% faster! Next one.\nNew line. J. R. Tolkien.") == [
        "Shipped on Oct. 5th, Dr. Smith said it is 42% faster!", "Next one.", "New line.", "J. R. Tolkien."]
    assert t.podziel_zdania("  \n\n") == []


def test_jarvo_tts_szybkosc_poza_zakresem():
    with pytest.raises(SystemExit):
        _jarvo_tts().main(["Hi.", "-o", "x.wav", "--szybkosc", "3"])


# ------------------------------------------------------------------ tor nagrań: przeglądarka renderu, napisy w strefach

