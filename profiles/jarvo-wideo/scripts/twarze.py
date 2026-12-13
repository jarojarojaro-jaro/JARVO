#!/usr/bin/env python3
"""Twarze w nagraniu (YuNet z OpenCV Zoo, MIT): gdzie są twarze w chwilach źródła, żeby kadr 9:16 stał na mówcy
sam, bez zgadywania fx/fy z arkusza klatek.

    twarze.py model                                          # pobierz model raz (230 KB, przypięta suma SHA-256)
    twarze.py wykryj <nagranie> --odcinki 10-35.5,60-80 [--co 0.5]
    twarze.py usta <nagranie> --odcinki 10-35.5 [--co 0.125]  # ruch ust każdej twarzy (kto mówi)
    twarze.py ocen <nagranie> --chwile 12.30,12.333,12.367     # twarze z jakością w dokładnych chwilach (bez pamięci)
    twarze.py tor <nagranie> [--ciecia 6.8,19.3]                # tor jednej twarzy przez całe nagranie (kadr za twarzą)

wykryj: JSON {"w", "h", "co", "probki": [[t, [[x0, y0, x1, y1, pewnosc, oczy, nos i usta: 10 liczb, ostrosc, oczy_otwarte],
…]], …]} ze współrzędnymi 0–1 klatki źródła (po obrocie z telefonu). Próbki leżą na stałej siatce co `co` sekund,
więc odcinki różnych rolek dzielą wyniki: policzone próbki zostają w <nagranie>.twarze.json obok nagrania.
ostrosc = wariancja laplasjanu w ramce twarzy (rozmycie ruchu i ostrości ją obniża), oczy_otwarte = kontrast okolic
oczu do kontrastu całej twarzy (zamknięte oko to gładka skóra, więc mniej); klipy.py wybiera z tego okładkę rolki
(duża, ostra twarz do kamery, za openshorts: thumbnail) i pierwszą klatkę bez mrugnięcia.

usta: to samo gęściej (8 klatek/s) i przy każdej twarzy ruch ust względem poprzedniej klatki: różnica obszaru ust
i szczęki (według kącików ust) minus połowa różnicy obszaru oczu i nosa (ruch głowy; mówiący też rusza głową, więc nie
cała), na jasności znormalizowanej w obszarze (światło i kontrast nie grają). Wynik: {"co", "probki": [[t, [[x0, y0, x1, y1, ruch], …]], …]}; ruch = null w pierwszej
klatce ciągu. klipy.py wybiera z tego mówiącego (za openshorts: active_speaker).

tor: próbki `wykryj` z całego nagrania (2 klatki/s) → jedna twarz w czasie: {"w", "h", "co", "sceny", "tor": [[t,
[x0, y0, x1, y1] albo null, z_wykrycia], …]}. W próbce wygrywa największa i najpewniejsza twarz (twarz toru ×3),
cięcie ujęcia (ffmpeg scene) albo podane cięcie zeruje tor, dziury do 1 s w ujęciu wypełnia ramka pośrednia (z_wykrycia
false). montaz.py kadr --twarz stawia z tego kadr: martwa strefa, przejazd do nowego ustawienia najwyżej 1 s.

Działa Pythonem z onnxruntime i numpy (bez OpenCV): bez nich skrypt sam rusza od nowa Pythonem narzędzi floty
(JARVO_TOOLS_PYTHON, /opt/jarvo/venv w obrazie albo gotowy venv `narzedzia` lub `ocr` instalacji natywnej).
Klatka: dłuższy bok 640 (wejście modelu 640×640 z dopełnieniem), dekodowanie wyjść jak cv::FaceDetectorYN.
"""

from __future__ import annotations

import argparse
import bisect
import hashlib
import json
import math
import os
import subprocess
import sys
import urllib.request
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import wideo_lib as wl  # noqa: E402  (probe z obrotem)

# YuNet 2023mar (Shiqi Yu, MIT) z repozytorium OpenCV na Hugging Face, przypięty commit
MODEL_URL = ("https://huggingface.co/opencv/face_detection_yunet/resolve/3cc26e7f1014a5ee5d74a42acee58bafc9d0a310"
             "/face_detection_yunet_2023mar.onnx")
MODEL_SHA256 = "8f2383e4dd3cfbb4553ea8718107fc0423210dc964f9f4280604804ed2552fa4"
MODEL_PLIK = "face_detection_yunet_2023mar.onnx"
BOK = 640                 # wejście modelu 640×640
PEWNOSC = 0.7             # twarz, gdy wynik ≥ 0,7 (OpenCV w przykładzie 0,9; niżej łapie też twarz z profilu)
NMS = 0.3
CO = 0.5                  # domyślnie dwie próbki na sekundę
WERSJA = 2                # pamięć <nagranie>.twarze.json: 2 = twarze z ostrością i oczami


def katalog_modeli() -> Path:
    """JARVO_MODELS_DIR, w obrazie /opt/data/jarvo/models, poza nim ~/.cache/jarvo-wideo/models (jak wl.cache_dir)."""
    if os.environ.get("JARVO_MODELS_DIR"):
        baza = Path(os.environ["JARVO_MODELS_DIR"])
    elif Path("/opt/data/jarvo").is_dir():
        baza = Path("/opt/data/jarvo/models")
    else:
        baza = Path.home() / ".cache" / "jarvo-wideo" / "models"
    return baza / "yunet"


def _sha(p: Path) -> str:
    h = hashlib.sha256()
    with p.open("rb") as f:
        while chunk := f.read(1 << 20):
            h.update(chunk)
    return h.hexdigest()


def model() -> Path:
    """Plik modelu: pobrany raz i sprawdzony sumą; zła suma = plik usunięty i błąd."""
    dest = katalog_modeli() / MODEL_PLIK
    if dest.is_file() and _sha(dest) == MODEL_SHA256:
        return dest
    dest.parent.mkdir(parents=True, exist_ok=True)
    tmp = dest.with_suffix(".part")
    with urllib.request.urlopen(MODEL_URL, timeout=120) as r, tmp.open("wb") as f:   # noqa: S310 (stały adres https)
        while chunk := r.read(1 << 20):
            f.write(chunk)
    if _sha(tmp) != MODEL_SHA256:
        tmp.unlink(missing_ok=True)
        raise SystemExit("model YuNet: zła suma SHA-256 pobranego pliku (nie używam go)")
    tmp.replace(dest)
    return dest


def rozmiar(W: int, H: int) -> tuple[int, int]:
    """Klatka dla modelu: proporcje źródła, dłuższy bok 640, boki parzyste."""
    k = BOK / max(W, H)
    return max(2, int(W * k) // 2 * 2), max(2, int(H * k) // 2 * 2)


def dekoduj(wyj: dict, w: int, h: int, prog: float = PEWNOSC, nms: float = NMS) -> list[list[float]]:
    """Wyjścia YuNet (cls/obj/bbox/kps na krokach 8, 16, 32) → twarze w pikselach klatki w×h po NMS:
    [x0, y0, x1, y1, pewność, 5 punktów (oko P, oko L, nos, usta P, usta L) × (x, y)]."""
    import numpy as np  # noqa: PLC0415
    wiersze = []
    for s in (8, 16, 32):
        cols = BOK // s
        cls = np.clip(wyj[f"cls_{s}"][0, :, 0], 0, 1)
        obj = np.clip(wyj[f"obj_{s}"][0, :, 0], 0, 1)
        score = np.sqrt(cls * obj)
        ok = np.where(score >= prog)[0]
        if not len(ok):
            continue
        c, r = (ok % cols).astype(np.float32), (ok // cols).astype(np.float32)
        bb, kp = wyj[f"bbox_{s}"][0, ok], wyj[f"kps_{s}"][0, ok]
        cx, cy = (c + bb[:, 0]) * s, (r + bb[:, 1]) * s
        bw, bh = np.exp(bb[:, 2]) * s, np.exp(bb[:, 3]) * s
        pk = np.empty((len(ok), 10), dtype=np.float32)
        pk[:, 0::2] = (kp[:, 0::2] + c[:, None]) * s
        pk[:, 1::2] = (kp[:, 1::2] + r[:, None]) * s
        wiersze.append(np.column_stack([cx - bw / 2, cy - bh / 2, cx + bw / 2, cy + bh / 2, score[ok], pk]))
    if not wiersze:
        return []
    d = np.concatenate(wiersze)
    d = d[np.argsort(-d[:, 4])]
    zostaja = []
    while len(d):
        a = d[0]
        zostaja.append(a)
        ix0, iy0 = np.maximum(a[0], d[1:, 0]), np.maximum(a[1], d[1:, 1])
        ix1, iy1 = np.minimum(a[2], d[1:, 2]), np.minimum(a[3], d[1:, 3])
        inter = np.clip(ix1 - ix0, 0, None) * np.clip(iy1 - iy0, 0, None)
        pole = lambda x: (x[..., 2] - x[..., 0]) * (x[..., 3] - x[..., 1])  # noqa: E731
        iou = inter / np.maximum(pole(a) + pole(d[1:]) - inter, 1e-6)
        d = d[1:][iou <= nms]
    out = []
    for f in zostaja:       # tylko twarze, których środek jest w klatce (dopełnienie modelu nie ma twarzy)
        if 0 <= (f[0] + f[2]) / 2 < w and 0 <= (f[1] + f[3]) / 2 < h:
            out.append([float(v) for v in f])
    return out


class Detektor:
    def __init__(self) -> None:
        import onnxruntime as ort  # type: ignore  # noqa: PLC0415
        so = ort.SessionOptions()
        so.intra_op_num_threads = max(1, min(4, os.cpu_count() or 2))
        so.log_severity_level = 3
        self.s = ort.InferenceSession(str(model()), sess_options=so, providers=["CPUExecutionProvider"])
        self.nazwy = [o.name for o in self.s.get_outputs()]

    def twarze(self, rgb: bytes, w: int, h: int) -> list[list[float]]:
        """Klatka RGB w×h (dłuższy bok ≤ 640) → twarze ze współrzędnymi 0–1 klatki."""
        import numpy as np  # noqa: PLC0415
        x = np.zeros((BOK, BOK, 3), dtype=np.float32)
        x[:h, :w] = np.frombuffer(rgb, dtype=np.uint8).reshape(h, w, 3)[:, :, ::-1]   # BGR jak OpenCV, bez skalowania
        wyj = dict(zip(self.nazwy, self.s.run(None, {"input": x.transpose(2, 0, 1)[None]})))
        out = []
        for f in dekoduj(wyj, w, h):
            xy = [f[k] / (w if k % 2 == 0 else h) for k in range(4)]
            kp = [f[5 + k] / (w if k % 2 == 0 else h) for k in range(10)]
            out.append([round(v, 4) for v in (*xy, f[4], *kp)])
        return out


def _szary(rgb: bytes, w: int, h: int):
    import numpy as np  # noqa: PLC0415
    return np.frombuffer(rgb, dtype=np.uint8).reshape(h, w, 3).astype(np.float32) @ np.array([0.299, 0.587, 0.114],
                                                                                             dtype=np.float32)


def jakosc(f: list[float], szary, w: int, h: int) -> list[float]:
    """[ostrość, oczy otwarte] twarzy (0–1, z punktami) w klatce w skali szarości."""
    H, Wd = szary.shape
    x0, y0 = max(0, int(f[0] * w)), max(0, int(f[1] * h))
    x1, y1 = min(Wd, int(math.ceil(f[2] * w))), min(H, int(math.ceil(f[3] * h)))
    tw = szary[y0:y1, x0:x1]
    if tw.shape[0] < 5 or tw.shape[1] < 5:
        return [0.0, 0.0]
    lap = 4 * tw[1:-1, 1:-1] - tw[:-2, 1:-1] - tw[2:, 1:-1] - tw[1:-1, :-2] - tw[1:-1, 2:]
    r = max(2, int(0.09 * (x1 - x0)))
    oczy = []
    for ex, ey in ((f[5] * w, f[6] * h), (f[7] * w, f[8] * h)):
        o = szary[max(0, int(ey) - r):int(ey) + r + 1, max(0, int(ex) - r):int(ex) + r + 1]
        if o.size:
            oczy.append(float(o.std()))
    return [round(float(lap.var()), 1), round(sum(oczy) / len(oczy) / (float(tw.std()) + 1.0), 3) if oczy else 0.0]


USTA_CO = 0.125           # ruch ust: 8 klatek na sekundę (mowa to 4–8 ruchów ust na sekundę)
SIATKA = (12, 16)         # obszar ust i obszar odniesienia próbkowane do 12×16 punktów


def _obszar(szary, x0: float, y0: float, x1: float, y1: float):
    """Obszar klatki (współrzędne w pikselach) próbkowany do SIATKA, jasność znormalizowana (średnia 0, odchylenie 1)."""
    import numpy as np  # noqa: PLC0415
    h, w = szary.shape
    ys = np.clip(np.linspace(y0, y1, SIATKA[0]).round().astype(int), 0, h - 1)
    xs = np.clip(np.linspace(x0, x1, SIATKA[1]).round().astype(int), 0, w - 1)
    o = szary[np.ix_(ys, xs)]
    return (o - o.mean()) / (o.std() + 8.0)


def obszary(f: list[float], szary, w: int, h: int):
    """Twarz (0–1, z punktami) → (obszar ust i szczęki, obszar oczu i nosa) w znormalizowanej jasności."""
    (ex1, ey1, ex2, ey2, nx, ny, mx1, my1, mx2, my2) = [v * (w if k % 2 == 0 else h) for k, v in enumerate(f[5:15])]
    fw = (f[2] - f[0]) * w
    mw = max(abs(mx2 - mx1), 0.25 * fw)
    mx, my = (mx1 + mx2) / 2, (my1 + my2) / 2
    usta = _obszar(szary, mx - 0.8 * mw, my - 0.5 * mw, mx + 0.8 * mw, my + 0.9 * mw)
    oczy = _obszar(szary, min(ex1, ex2) - 0.2 * mw, min(ey1, ey2) - 0.3 * mw, max(ex1, ex2) + 0.2 * mw, ny)
    return usta, oczy


def ruch_ust(det: Detektor, src: Path, chwile: list[float], w: int, h: int) -> dict[str, list]:
    """Chwila → twarze [x0, y0, x1, y1, ruch]; ruch liczony z poprzednią klatką ciągu (ta sama twarz = najbliższy
    środek), null w pierwszej klatce i przy nowej twarzy."""
    import numpy as np  # noqa: PLC0415
    out: dict[str, list] = {}
    poprz: list[tuple[list[float], object, object]] = []
    ost = None
    for t, rgb in klatki(src, chwile, w, h):
        if ost is None or t - ost > 1.5 * USTA_CO:
            poprz = []
        ost = t
        szary = _szary(rgb, w, h)
        teraz, wynik = [], []
        for f in det.twarze(rgb, w, h):
            u, o = obszary(f, szary, w, h)
            cx, fw = (f[0] + f[2]) / 2, f[2] - f[0]
            para = min(poprz, key=lambda p: abs((p[0][0] + p[0][2]) / 2 - cx), default=None)
            ruch = None
            if para and abs((para[0][0] + para[0][2]) / 2 - cx) < 0.5 * fw:
                ruch = round(max(0.0, float(np.abs(u - para[1]).mean() - 0.5 * np.abs(o - para[2]).mean())), 4)
            teraz.append((f, u, o))
            wynik.append([*f[:4], ruch])
        poprz = teraz
        out[f"{t:.3f}"] = wynik
    return out


def siatka(od: float, do: float, co: float = CO) -> list[float]:
    """Chwile próbek odcinka na stałej siatce (wspólne dla nakładających się odcinków)."""
    k0, k1 = math.ceil(od / co - 1e-9), math.floor(do / co + 1e-9)
    return [round(k * co, 3) for k in range(k0, k1 + 1)]


def klatki(src: Path, chwile: list[float], w: int, h: int):
    """(chwila, RGB w×h) dla chwil siatki; jeden ffmpeg na ciąg sąsiednich chwil (fps = 1/co). Nagranie HDR
    z telefonu: klatki po przeliczeniu na zwykły obraz (ostrość i oczy liczone jak na rolce)."""
    sdr = (wl.probe(src).get("video") or {}).get("sdr") or ""
    i = 0
    while i < len(chwile):
        j = i
        while j + 1 < len(chwile) and chwile[j + 1] - chwile[j] < 1.5 * (chwile[1] - chwile[0] if len(chwile) > 1 else 1):
            j += 1
        co = (chwile[j] - chwile[i]) / (j - i) if j > i else 1.0
        n = j - i + 1
        r = subprocess.run(["ffmpeg", "-nostdin", "-hide_banner", "-loglevel", "error", "-ss", f"{chwile[i]:.3f}",
                            "-i", str(src), "-vf", wl.z_sdr(f"fps={1 / co:.6f},scale={w}:{h}", sdr), "-frames:v", str(n),
                            "-f", "rawvideo", "-pix_fmt", "rgb24", "-"], capture_output=True, check=True)
        size = w * h * 3
        for k in range(min(n, len(r.stdout) // size)):
            yield chwile[i + k], r.stdout[k * size:(k + 1) * size]
        i = j + 1


def pamiec_path(src: Path) -> Path:
    return src.with_name(src.stem + ".twarze.json")


def wykryj(src: Path, odcinki: list[tuple[float, float]], co: float = CO) -> dict:
    """Twarze z jakością w próbkach co `co` s odcinków źródła (pamięć <nagranie>.twarze.json obok nagrania)."""
    v = wl.probe(src).get("video") or {}
    W, H = int(v.get("width") or 0), int(v.get("height") or 0)
    if not W or not H:
        raise SystemExit(f"{src.name}: brak obrazu (twarze tylko z wideo)")
    w, h = rozmiar(W, H)
    pp = pamiec_path(src)
    try:
        pam = json.loads(pp.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        pam = {}
    if (pam.get("model") != MODEL_SHA256[:12] or pam.get("co") != co or pam.get("w") != W or pam.get("h") != H
            or pam.get("wersja") != WERSJA):
        pam = {"model": MODEL_SHA256[:12], "wersja": WERSJA, "co": co, "w": W, "h": H, "probki": {}}
    chwile = sorted({t for od, do in odcinki for t in siatka(od, do, co)})
    brak = [t for t in chwile if f"{t:.3f}" not in pam["probki"]]
    if brak:
        det = Detektor()
        for t, rgb in klatki(src, brak, w, h):
            szary = _szary(rgb, w, h)
            pam["probki"][f"{t:.3f}"] = [f + jakosc(f, szary, w, h) for f in det.twarze(rgb, w, h)]
        try:
            pp.write_text(json.dumps(pam, ensure_ascii=False), encoding="utf-8")
        except OSError:
            pass                                   # nagranie w katalogu tylko do odczytu: bez pamięci podręcznej
    return {"w": W, "h": H, "co": co, "probki": [[t, pam["probki"][f"{t:.3f}"]] for t in chwile if f"{t:.3f}" in pam["probki"]]}


def usta(src: Path, odcinki: list[tuple[float, float]], co: float = USTA_CO) -> dict:
    v = wl.probe(src).get("video") or {}
    W, H = int(v.get("width") or 0), int(v.get("height") or 0)
    if not W or not H:
        raise SystemExit(f"{src.name}: brak obrazu (twarze tylko z wideo)")
    w, h = rozmiar(W, H)
    pp = pamiec_path(src)
    try:
        pam = json.loads(pp.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        pam = {}
    if pam.get("model") != MODEL_SHA256[:12] or pam.get("w") != W or pam.get("h") != H or pam.get("wersja") != WERSJA:
        pam = {"model": MODEL_SHA256[:12], "wersja": WERSJA, "co": CO, "w": W, "h": H, "probki": {}}
    if (pam.get("usta") or {}).get("co") != co:
        pam["usta"] = {"co": co, "probki": {}}
    zapis = pam["usta"]["probki"]
    nowe = {}
    det = None
    for od, do in odcinki:             # odcinek liczony w całości (ruch potrzebuje poprzedniej klatki)
        chwile = siatka(max(0.0, od - co), do, co)
        if all(f"{t:.3f}" in zapis for t in chwile[1:]):
            continue
        det = det or Detektor()
        nowe.update(ruch_ust(det, src, chwile, w, h))
    if nowe:
        zapis.update(nowe)
        try:
            pp.write_text(json.dumps(pam, ensure_ascii=False), encoding="utf-8")
        except OSError:
            pass
    chwile = sorted({t for od, do in odcinki for t in siatka(od, do, co)})
    return {"w": W, "h": H, "co": co, "probki": [[t, zapis[f"{t:.3f}"]] for t in chwile if f"{t:.3f}" in zapis]}


def ocen(src: Path, chwile: list[float]) -> dict:
    """Twarze z jakością w dokładnych chwilach (np. kolejne klatki przed pierwszym słowem rolki), bez pamięci."""
    v = wl.probe(src).get("video") or {}
    W, H = int(v.get("width") or 0), int(v.get("height") or 0)
    if not W or not H:
        raise SystemExit(f"{src.name}: brak obrazu (twarze tylko z wideo)")
    w, h = rozmiar(W, H)
    det, out = Detektor(), []
    for t in sorted(chwile):           # każda chwila osobno: pierwsza klatka od t, jak w eksporcie klipu od `in` = t
        r = subprocess.run(["ffmpeg", "-nostdin", "-hide_banner", "-loglevel", "error", "-ss", f"{t:.3f}", "-i", str(src),
                            "-vf", wl.z_sdr(f"scale={w}:{h}", v.get("sdr") or ""), "-frames:v", "1", "-f", "rawvideo",
                            "-pix_fmt", "rgb24", "-"],
                           capture_output=True, check=True)
        if len(r.stdout) < w * h * 3:
            continue
        rgb = r.stdout[:w * h * 3]
        szary = _szary(rgb, w, h)
        out.append([t, [f + jakosc(f, szary, w, h) for f in det.twarze(rgb, w, h)]])
    return {"w": W, "h": H, "probki": out}


def python_onnx() -> str | None:
    """Python z onnxruntime i numpy: JARVO_TOOLS_PYTHON albo JARVO_OCR_PYTHON (venvy floty), /opt/jarvo/venv z obrazu,
    a w instalacji natywnej gotowy venv `narzedzia` albo `ocr` z jarvo/przy_uzyciu.py (bez instalowania)."""
    for k in (os.environ.get("JARVO_TOOLS_PYTHON"), os.environ.get("JARVO_OCR_PYTHON"), "/opt/jarvo/venv/bin/python"):
        if k and Path(k).is_file():
            return k
    for repo in (os.environ.get("JARVO_REPO"), str(HERE.parents[2])):
        if not repo or not (Path(repo) / "jarvo" / "przy_uzyciu.py").is_file():
            continue
        if repo not in sys.path:
            sys.path.insert(0, repo)
        try:
            from jarvo import przy_uzyciu as pu  # noqa: PLC0415
            u = pu.uklad()
            for nazwa in ("narzedzia", "ocr"):
                w = pu.gotowy_venv(u, nazwa)
                if w and w.get("python"):
                    return str(w["python"])
        except (ImportError, OSError, ValueError):
            pass
        break
    return None


def ma_onnx() -> bool:
    try:
        import numpy  # noqa: F401, PLC0415
        import onnxruntime  # type: ignore  # noqa: F401, PLC0415
        return True
    except ImportError:
        return False


def wykryj_gdzies(src: Path, odcinki: list[tuple[float, float]], co: float = CO) -> dict | None:
    """`wykryj` w tym Pythonie, gdy ma onnxruntime, inaczej twarze.py Pythonem z nim (python_onnx); błąd albo brak
    takiego Pythona = None z uwagą na stderr (kadr wraca do stałego --x)."""
    try:
        if ma_onnx():
            return wykryj(src, odcinki, co)
        py = python_onnx()
        if not py:
            raise OSError("brak Pythona z onnxruntime (venv narzedzia floty)")
        r = subprocess.run([py, str(Path(__file__).resolve()), "wykryj", str(src), "--co", str(co), "--odcinki",
                            ",".join(f"{a:.3f}-{b:.3f}" for a, b in odcinki)], capture_output=True, text=True,
                           encoding="utf-8", errors="replace", timeout=3600)
        if r.returncode:
            raise OSError((r.stderr or r.stdout).strip()[-240:])
        return json.loads(r.stdout)
    except (OSError, ValueError, SystemExit, subprocess.SubprocessError) as exc:
        print(f"uwaga: wykrywanie twarzy niedostępne ({exc}); kadr ze stałego --x", file=sys.stderr)
        return None


# ---------------------------------------------------------------- tor twarzy i kadr za twarzą (montaz.py kadr --twarz)

LUKA = 1.0                # dziura w torze do tylu sekund (w jednym ujęciu) wypełniana ramką pośrednią
PRZY = 3.0                # twarz toru z poprzedniej próbki liczy się ×3 przy wyborze (kadr nie skacze między osobami)
MARTWA = 0.08             # martwa strefa: kadr stoi, póki środek twarzy chodzi w ±tyle kadru wokół środka ustawienia
ZAPAS = 0.9               # ramki twarzy jednego ustawienia mieszczą się w tylu kadru, inaczej nowe ustawienie
PRZEJAZD = 1.0            # przejazd do nowego ustawienia najwyżej tyle sekund, gładko (smoothstep), bez pływania
KADR_Y_PION = 1 / 3       # środek twarzy na tej wysokości kadru pionowego (górna trzecia część)
KADR_Y = 0.42             # i kadru kwadratowego albo poziomego
UCIETA = 0.95             # twarz ucięta przez kadr: w kadrze mniej niż tyle pola jej ramki


def _pole(f: list) -> float:
    return max(0.0, f[2] - f[0]) * max(0.0, f[3] - f[1])


def _ta_sama(a: list, b: list) -> bool:
    """Ta sama twarz w dwóch próbkach: środki bliżej niż 0,6 szerokości większej z nich (jak klipy.ta_sama)."""
    dx, dy = (a[0] + a[2] - b[0] - b[2]) / 2, (a[1] + a[3] - b[1] - b[3]) / 2
    return (dx * dx + dy * dy) ** 0.5 < 0.6 * max(a[2] - a[0], b[2] - b[0])


def tor(probki: list, granice: list[float] = (), co: float = CO, luka: float = LUKA) -> list[list]:
    """Próbki `wykryj` → tor jednej twarzy [t, [x0, y0, x1, y1] albo None, z wykrycia]: w próbce największa
    i najpewniejsza twarz (pole × pewność, twarz toru ×PRZY), granica (cięcie) zeruje tor, dziura do `luka` s między
    wykryciami w jednym ujęciu dostaje ramkę pośrednią."""
    gr = sorted(granice)
    ujecie = lambda t: bisect.bisect_right(gr, t + 1e-6)  # noqa: E731
    out: list[list] = []
    cur, uj = None, None
    for t, twarze in probki:
        if ujecie(t) != uj:
            cur, uj = None, ujecie(t)
        if twarze:
            cur = [round(float(v), 4) for v in max(
                twarze, key=lambda f: _pole(f) * f[4] * (PRZY if cur and _ta_sama(f, cur) else 1))[:4]]
            out.append([t, cur, True])
        else:
            out.append([t, None, False])
    ost = None
    for k, (t, f, _) in enumerate(out):
        if f is None:
            continue
        if ost is not None and k - ost > 1 and (k - ost - 1) * co <= luka + 1e-6 and ujecie(t) == ujecie(out[ost][0]):
            a, ta = out[ost][1], out[ost][0]
            for j in range(ost + 1, k):
                u = (out[j][0] - ta) / (t - ta)
                out[j][1] = [round(a[m] + (f[m] - a[m]) * u, 4) for m in range(4)]
        ost = k
    return out


def okno(W: int, H: int, w: int, h: int, zoom: float = 1.0) -> tuple[int, int]:
    """Kadr o proporcjach w:h: największy mieszczący się w źródle W×H, pomniejszony `zoom` razy (boki parzyste)."""
    k = min(W / w, H / h) / max(1.0, zoom)
    return max(2, int(w * k) // 2 * 2), max(2, int(h * k) // 2 * 2)


def _polozenie(lo: float, hi: float, chce: float, dl: float, D: float) -> float:
    """Początek kadru długości dl w źródle długości D: najbliżej `chce`, tak by odcinek twarzy [lo, hi] był w kadrze."""
    a, b = hi - dl, lo
    p = min(max(chce, min(a, b)), max(a, b))
    return min(max(p, 0.0), max(0.0, D - dl))


def ustawienia(ramki: list[tuple], cw: int, ch: int, W: int, H: int, ky: float) -> list[tuple]:
    """Ramki twarzy [(t, x0, y0, x1, y1)] w px → ustawienia kadru [(t od, t do, lewa, góra)]. Nowe ustawienie, gdy
    środek twarzy wyjdzie z martwej strefy (rozrzut środków ponad 2×MARTWA kadru) albo ramki przestaną się mieścić
    w ZAPAS kadru; kadr stoi na środku rozrzutu, twarz na wysokości ky kadru."""
    out = []
    g: list[tuple] = []
    m: list[float] = []

    def zamknij() -> None:
        fx, fy = (m[0] + m[1]) / 2, (m[2] + m[3]) / 2
        out.append((g[0][0], g[-1][0], round(_polozenie(m[4], m[5], fx - cw / 2, cw, W)),
                    round(_polozenie(m[6], m[7], fy - ky * ch, ch, H))))

    for r in ramki:
        cx, cy = (r[1] + r[3]) / 2, (r[2] + r[4]) / 2
        n = [cx, cx, cy, cy, r[1], r[3], r[2], r[4]] if not g else \
            [min(m[0], cx), max(m[1], cx), min(m[2], cy), max(m[3], cy),
             min(m[4], r[1]), max(m[5], r[3]), min(m[6], r[2]), max(m[7], r[4])]
        if g and (n[1] - n[0] > 2 * MARTWA * cw or n[3] - n[2] > 2 * MARTWA * ch
                  or n[5] - n[4] > ZAPAS * cw or n[7] - n[6] > ZAPAS * ch):
            zamknij()
            g, m = [r], [cx, cx, cy, cy, r[1], r[3], r[2], r[4]]
        else:
            g.append(r)
            m = n
    if g:
        zamknij()
    return out


def droga(tor_: list, W: int, H: int, w: int, h: int, dlugosc: float, sceny: list[float] = (),
          ciecia: list[float] = (), zoom: float = 1.0, x: float = 0.5) -> list[dict]:
    """Tor twarzy → kawałki kadru między cięciami (ujęć i z edl.json): [{"od", "w", "h", "klucze": [(t, lewa, góra)]}]
    w px źródła. Między kluczami o różnych położeniach kadr jedzie gładko, przy równych stoi; cięcie to skok bez
    przejazdu (obraz i tak się zmienia). Co drugi kawałek między cięciami z edl (1., 3., …) dostaje kadr `zoom` razy
    węższy wokół twarzy (zbliżenie na jump cut). Kawałek bez twarzy bierze ustawienie z poprzedniego w tym samym
    ujęciu, a bez niego stały kadr z `x` (0 lewa, 1 prawa krawędź) na środku wysokości."""
    ky = KADR_Y_PION if h > w else KADR_Y
    sc, ct = sorted(sceny), sorted(ciecia)
    granice = sorted({round(t, 3) for t in (*sc, *ct) if 0 < t < dlugosc})
    ramki = [(t, f[0] * W, f[1] * H, f[2] * W, f[3] * H) for t, f, *_ in tor_ if f]
    czasy = [r[0] for r in ramki]
    out: list[dict] = []
    ogn, ogn_uj = None, None                      # ogniskowa (środek twarzy, px) ostatniego ustawienia i jej ujęcie
    for a, b in zip([0.0, *granice], [*granice, dlugosc]):
        z = zoom if zoom > 1 and bisect.bisect_right(ct, a + 1e-6) % 2 == 1 else 1.0
        cw, ch = okno(W, H, w, h, z)
        uj = bisect.bisect_right(sc, a + 1e-6)
        rk = ramki[bisect.bisect_left(czasy, a - 1e-6):bisect.bisect_left(czasy, b - 1e-6)]
        ust = ustawienia(rk, cw, ch, W, H, ky)
        if not ust:
            if ogn and ogn_uj == uj:
                fx, fy = ogn
                ust = [(a, a, round(_polozenie(fx, fx, fx - cw / 2, cw, W)), round(_polozenie(fy, fy, fy - ky * ch, ch, H)))]
            else:
                ust = [(a, a, round((W - cw) * min(1.0, max(0.0, x))), round((H - ch) / 2))]
        else:
            o = ust[-1]
            ogn, ogn_uj = (o[2] + cw / 2, o[3] + ky * ch), uj
        klucze = [(round(a, 3), ust[0][2], ust[0][3])]
        for p, n in zip(ust, ust[1:]):
            if (p[2], p[3]) == (n[2], n[3]):
                continue
            od = round(max(p[1], n[0] - PRZEJAZD), 3)
            if od > klucze[-1][0]:
                klucze.append((od, p[2], p[3]))
            klucze.append((round(n[0], 3), n[2], n[3]))
        out.append({"od": round(a, 3), "w": cw, "h": ch, "zoom": z, "klucze": klucze})
    return out


def _gladko(u: float) -> float:
    u = min(1.0, max(0.0, u))
    return u * u * (3 - 2 * u)


def pozycja(kawalki: list[dict], t: float) -> tuple[float, float, int, int]:
    """Kadr w chwili t: (lewa, góra, szerokość, wysokość) w px źródła, tak jak policzy go ffmpeg z `polecenia`."""
    k = kawalki[max(0, bisect.bisect_right([c["od"] for c in kawalki], t + 1e-9) - 1)]
    kl = k["klucze"]
    i = max(0, bisect.bisect_right([c[0] for c in kl], t + 1e-9) - 1)
    if i + 1 >= len(kl):
        return kl[i][1], kl[i][2], k["w"], k["h"]
    (t0, x0, y0), (t1, x1, y1) = kl[i], kl[i + 1]
    s = _gladko((t - t0) / (t1 - t0))
    return x0 + (x1 - x0) * s, y0 + (y1 - y0) * s, k["w"], k["h"]


def polecenia(kawalki: list[dict]) -> str:
    """Plik ffmpeg `sendcmd` dla filtra crop: na początku kawałka rozmiar kadru, na każdym kluczu położenie (stałe
    albo przejazd smoothstep do następnego klucza jako wyrażenie od t)."""
    linie = []
    for k in kawalki:
        kl = k["klucze"]
        for i, (t0, x0, y0) in enumerate(kl):
            if i + 1 < len(kl):
                t1, x1, y1 = kl[i + 1]
                s = f"clip((t-{t0:.3f})/{t1 - t0:.3f},0,1)"
                g = f"{s}*{s}*(3-2*{s})"
                ex, ey = (f"{x0}+({x1 - x0})*{g}" if x1 != x0 else f"{x0}",
                          f"{y0}+({y1 - y0})*{g}" if y1 != y0 else f"{y0}")
            else:
                ex, ey = f"{x0}", f"{y0}"
            rozm = f"crop w {k['w']}, crop h {k['h']}, " if i == 0 else ""
            linie.append(f"{t0:.3f} {rozm}crop x '{ex}', crop y '{ey}';")
    return "\n".join(linie) + "\n"


def filtr_kadru(kawalki: list[dict], plik: str) -> str:
    """Filtry kadru przed skalowaniem: sendcmd z pliku `polecenia` (`plik` już jako wartość opcji filtra) i crop
    od pierwszego klucza, za nim `null`. Zbliżenie zmienia rozmiar kadru, a crop wpisuje nowy rozmiar w łącze do
    następnego filtra: scale tuż za nim nie widzi zmiany, więc w ffmpeg 6 i 7 jego swscale odrzuca każdą klatkę
    nowego rozmiaru (7.1 gubi klatki zbliżeń, 6.1 zawiesza się na pierwszym). Za `null` scale dostaje klatkę innego
    rozmiaru niż łącze i przestawia się sam (ffmpeg 8 przestawia swscale także bez tego)."""
    k0 = kawalki[0]
    return f"sendcmd=f={plik},crop=w={k0['w']}:h={k0['h']}:x={k0['klucze'][0][1]}:y={k0['klucze'][0][2]},null"


def ucieta(tor_: list, kadr, W: int, H: int) -> tuple[int, int]:
    """(próbki z wykrytą twarzą, z nich twarz ucięta przez kadr): w kadrze mniej niż UCIETA pola ramki. `kadr(t)` daje
    (lewa, góra, szerokość, wysokość) w px źródła."""
    n = zle = 0
    for t, f, wykryta in tor_:
        if not (f and wykryta):
            continue
        x0, y0, x1, y1 = f[0] * W, f[1] * H, f[2] * W, f[3] * H
        lw, gr, cw, ch = kadr(t)
        wsp = max(0.0, min(x1, lw + cw) - max(x0, lw)) * max(0.0, min(y1, gr + ch) - max(y0, gr))
        n += 1
        zle += wsp < UCIETA * max(1e-9, (x1 - x0) * (y1 - y0))
    return n, zle


def odcinki_arg(s: str) -> list[tuple[float, float]]:
    out = []
    for kaw in s.split(","):
        a, _, b = kaw.strip().partition("-")
        if a and b and float(b) > float(a) >= 0:
            out.append((float(a), float(b)))
    if not out:
        raise SystemExit("--odcinki: od-do[,od-do…] w sekundach źródła")
    return out


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    sub.add_parser("model", help="pobierz i sprawdź model").set_defaults(fn=lambda a: print(model()) or 0)
    sp = sub.add_parser("wykryj", help="twarze w odcinkach źródła (JSON)")
    sp.add_argument("nagranie")
    sp.add_argument("--odcinki", required=True, help="od-do po przecinku, sekundy źródła")
    sp.add_argument("--co", type=float, default=CO, help="odstęp próbek w sekundach (domyślnie 0,5)")
    sp.set_defaults(fn=lambda a: print(json.dumps(wykryj(Path(a.nagranie).resolve(), odcinki_arg(a.odcinki),
                                                          max(0.04, a.co)))) or 0)
    sp = sub.add_parser("usta", help="ruch ust każdej twarzy w odcinkach (JSON)")
    sp.add_argument("nagranie")
    sp.add_argument("--odcinki", required=True, help="od-do po przecinku, sekundy źródła")
    sp.add_argument("--co", type=float, default=USTA_CO, help="odstęp klatek w sekundach (domyślnie 0,125)")
    sp.set_defaults(fn=lambda a: print(json.dumps(usta(Path(a.nagranie).resolve(), odcinki_arg(a.odcinki),
                                                       max(0.04, a.co)))) or 0)
    sp = sub.add_parser("ocen", help="twarze z ostrością i oczami w dokładnych chwilach (JSON)")
    sp.add_argument("nagranie")
    sp.add_argument("--chwile", required=True, help="sekundy źródła po przecinku")
    sp.set_defaults(fn=lambda a: print(json.dumps(ocen(Path(a.nagranie).resolve(),
                                                       [float(x) for x in a.chwile.split(",") if x.strip()]))) or 0)
    sp = sub.add_parser("tor", help="tor jednej twarzy przez całe nagranie, cięcia ujęć zerują tor (JSON)")
    sp.add_argument("nagranie")
    sp.add_argument("--ciecia", default="", help="dodatkowe cięcia (s, po przecinku), np. z edl.json")
    sp.set_defaults(fn=cmd_tor)
    a = ap.parse_args(argv)
    wprost = Path(sys.argv[0]).resolve() == Path(__file__).resolve()
    if wprost and a.cmd != "model" and not ma_onnx() and not os.environ.get("JARVO_TWARZE_PY"):
        py = python_onnx()
        if py:
            os.environ["JARVO_TWARZE_PY"] = "1"
            import narzedzia as nz  # noqa: PLC0415  (execv na POSIX, podproces na Windows)
            nz.od_nowa(py, __file__)
    return a.fn(a)


def cmd_tor(a) -> int:
    import klipy  # noqa: PLC0415  (cięcia ujęć: ffmpeg scene)
    src = Path(a.nagranie).resolve()
    dl = wl.duration(src)
    d = wykryj(src, [(0.0, dl)])
    sceny = klipy.sceny(src)
    ciecia = [float(x) for x in a.ciecia.split(",") if x.strip()]
    print(json.dumps({"w": d["w"], "h": d["h"], "co": d["co"], "sceny": sceny,
                      "tor": tor(d["probki"], sceny + ciecia, d["co"])}))
    return 0


if __name__ == "__main__":
    sys.exit(main())
