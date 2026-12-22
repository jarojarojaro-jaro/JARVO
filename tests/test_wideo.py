"""Wideograf (jarvo-wideo): biblioteka napisów i lektora, plan filmu, stock, montaż, kontrola i render end-to-end."""

from __future__ import annotations

import json
import os
import re
import shutil
import struct
import subprocess
import sys
from pathlib import Path

import pytest

from conftest import REPO, load_script


# ------------------------------------------------------------------ napisy

# ------------------------------------------------------------------ plan


# ------------------------------------------------------------------ stock i montaż


# ------------------------------------------------------------------ render end-to-end (bez sieci: bez lektora)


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


# ------------------------------------------------------------------ rytm muzyki i mrugnięcia klatek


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
