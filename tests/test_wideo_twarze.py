"""Kadr za twarzą (twarze.py tor, droga, polecenia; montaz.py kadr --twarz): tor, martwa strefa, cięcia, zbliżenie."""

from __future__ import annotations

import json
import shutil
import subprocess
import sys
from pathlib import Path

import pytest

from conftest import load_script

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "profiles" / "jarvo-wideo" / "scripts"))
T = load_script("profiles/jarvo-wideo/scripts/twarze.py")
M = load_script("profiles/jarvo-wideo/scripts/montaz.py")

W, H = 1920, 1080


def twarz(cx: float, cy: float = 0.4, s: float = 0.12, p: float = 0.9) -> list[float]:
    """Twarz z wykryj: ramka 0–1 o środku (cx, cy) i boku s (wysokość s·16/9, by była „kwadratowa” w px)."""
    return [cx - s / 2, cy - s * 0.9, cx + s / 2, cy + s * 0.9, p]


def probki(cxs: list, co: float = 0.5) -> list:
    return [[round(i * co, 3), [twarz(c)] if c is not None else []] for i, c in enumerate(cxs)]


def test_tor_wybiera_najwieksza_trzyma_osobe_i_wypelnia_krotkie_dziury():
    duza, mala = twarz(0.3, s=0.2), twarz(0.7, s=0.1)
    t = T.tor([[0.0, [mala, duza]], [0.5, [twarz(0.31, s=0.2), twarz(0.7, s=0.14)]], [1.0, []], [1.5, []],
               [2.0, [twarz(0.32, s=0.2)]], [2.5, []], [3.0, []], [3.5, []], [4.0, [twarz(0.3, s=0.2)]]])
    assert t[0][1][0] == pytest.approx(duza[0], abs=1e-4)
    assert t[1][1][0] == pytest.approx(0.21, abs=1e-3)                # nadal ta sama osoba, nie większa nowa
    assert t[2][2] is False and t[2][1][0] == pytest.approx(0.21 + (0.22 - 0.21) / 3, abs=1e-3)   # dziura 1 s
    assert [x[1] for x in t[5:8]] == [None, None, None]                 # dziura 1,5 s zostaje pusta


def test_tor_ciecie_zeruje_tor_i_nie_wypelnia_przez_ciecie():
    t = T.tor(probki([0.3, None, 0.7]), granice=[0.6])
    assert t[1][1] is None
    t = T.tor([[0.0, [twarz(0.3, s=0.2)]], [0.5, [twarz(0.31, s=0.2), twarz(0.7, s=0.21)]]], granice=[0.4])
    assert t[1][1][0] == pytest.approx(0.7 - 0.105, abs=1e-3)           # po cięciu bez bonusu: wygrywa większa


def _w_kadrze(kaw, tor_, w_px=W, h_px=H):
    _, zle = T.ucieta(tor_, lambda t: T.pozycja(kaw, t), w_px, h_px)
    return zle


def test_droga_stoi_w_martwej_strefie_bez_plywania():
    tor_ = T.tor(probki([0.40, 0.42, 0.39, 0.41, 0.43, 0.40, 0.42, 0.41]))
    kaw = T.droga(tor_, W, H, 9, 16, 4.0)
    xs = {round(T.pozycja(kaw, t / 10)[0], 3) for t in range(40)}
    assert len(xs) == 1                                                  # drganie twarzy nie rusza kadru
    lewa, _, cw, _ = T.pozycja(kaw, 1.0)
    assert lewa + cw / 2 == pytest.approx(0.41 * W, abs=0.02 * W)
    assert _w_kadrze(kaw, tor_) == 0


def test_droga_jedzie_za_twarza_gladko_i_najwyzej_sekunde():
    tor_ = T.tor(probki([0.3] * 6 + [None] * 4 + [0.75] * 6))
    kaw = T.droga(tor_, W, H, 9, 16, 8.0)
    assert len(kaw) == 1 and _w_kadrze(kaw, tor_) == 0
    x = [T.pozycja(kaw, t / 100)[0] for t in range(800)]
    ruch = [i for i in range(1, 800) if abs(x[i] - x[i - 1]) > 1e-6]
    assert ruch and (ruch[-1] - ruch[0]) / 100 <= T.PRZEJAZD + 0.02
    assert max(abs(x[i] - x[i - 1]) for i in range(1, 800)) < 0.03 * W   # bez skoku w środku ujęcia
    assert all(x[i] >= x[i - 1] - 1e-6 for i in range(1, 800))           # jeden przejazd, bez wahania


def test_droga_ciecie_ujecia_to_skok_bez_przejazdu():
    tor_ = T.tor(probki([0.25] * 6 + [0.75] * 6), granice=[3.0])
    kaw = T.droga(tor_, W, H, 9, 16, 6.0, sceny=[3.0])
    assert [k["od"] for k in kaw] == [0.0, 3.0]
    assert T.pozycja(kaw, 2.99)[0] == T.pozycja(kaw, 0.0)[0]
    assert T.pozycja(kaw, 3.0)[0] == T.pozycja(kaw, 5.9)[0] != T.pozycja(kaw, 2.99)[0]
    assert _w_kadrze(kaw, tor_) == 0


def test_droga_bez_twarzy_stary_staly_kadr_z_x():
    kaw = T.droga([], W, H, 9, 16, 5.0, x=0.2)
    cw, ch = T.okno(W, H, 9, 16)
    assert T.pozycja(kaw, 2.0) == (round((W - cw) * 0.2), 0, cw, ch)


def test_zblizenie_co_drugi_kawalek_edl_twarz_w_gornej_trzeciej():
    tor_ = T.tor(probki([0.5] * 16), granice=[2.0, 4.0, 6.0])
    kaw = T.droga(tor_, W, H, 9, 16, 8.0, ciecia=[2.0, 4.0, 6.0], zoom=1.15)
    assert [k["zoom"] for k in kaw] == [1.0, 1.15, 1.0, 1.15]
    cw, ch = T.okno(W, H, 9, 16)
    lewa, gora, zw, zh = T.pozycja(kaw, 3.0)
    assert (zw, zh) == T.okno(W, H, 9, 16, 1.15) and zw < cw and zh < ch
    assert (0.4 * H - gora) / zh == pytest.approx(T.KADR_Y_PION, abs=0.02)   # środek twarzy na 1/3 wysokości
    assert _w_kadrze(kaw, tor_) == 0


def test_ucieta_liczy_twarz_poza_stalym_kadrem():
    tor_ = T.tor(probki([0.15] * 4 + [0.5] * 4))
    cw, ch = T.okno(W, H, 9, 16)
    staly = (round((W - cw) * 0.5), 0, cw, ch)
    assert T.ucieta(tor_, lambda t: staly, W, H) == (8, 4)


def test_ciecia_edl_z_wyjscia_albo_z_segmentow(tmp_path):
    p = tmp_path / "edl.json"
    p.write_text(json.dumps({"segmenty": [[1.0, 3.0], [5.0, 6.5], [8.0, 9.0]],
                             "wyjscie": {"ciecia": [2.0, 3.5]}}), encoding="utf-8")
    assert M.ciecia_edl(p) == [2.0, 3.5]
    p.write_text(json.dumps({"segmenty": [[1.0, 3.0], [5.0, 6.5], [8.0, 9.0]]}), encoding="utf-8")
    assert M.ciecia_edl(p) == [2.0, 3.5]


@pytest.mark.skipif(not shutil.which("ffmpeg"), reason="ffmpeg")
def test_polecenia_sendcmd_ffmpeg_przesuwa_i_zmienia_kadr_jak_pozycja(tmp_path):
    """Łańcuch montaz.py kadr (`filtr_kadru` + scale) w ffmpeg daje te same kadry co `pozycja`: przejazd, zbliżenie
    na cięciu i powrót, czyli dwie zmiany rozmiaru kadru, bez zgubionej klatki (ffmpeg 6, 7 i 8)."""
    sw, sh = 320, 180
    tor_ = T.tor(probki([0.3] * 4 + [0.7] * 4 + [0.5] * 4), granice=[4.0, 5.0])
    kaw = T.droga(tor_, sw, sh, 9, 16, 6.0, ciecia=[4.0, 5.0], zoom=1.2)
    assert [k["zoom"] for k in kaw] == [1.0, 1.2, 1.0]
    (tmp_path / "k.txt").write_text(T.polecenia(kaw), encoding="utf-8")
    # jasność kolumny = jej x (0–255 przez szerokość): lewy brzeg i szerokość kadru widać w pikselach
    vf = T.filtr_kadru(kaw, M.wl.sciezka_filtra(tmp_path / "k.txt")) + ",scale=40:72:flags=neighbor,format=gray"
    r = subprocess.run(["ffmpeg", "-nostdin", "-v", "error", "-f", "lavfi", "-i",
                        f"nullsrc=s={sw}x{sh}:r=10:d=6,format=gray,geq=lum='X*255/{sw}'", "-vf", vf,
                        "-f", "rawvideo", "-"], capture_output=True, check=True, timeout=120)
    klatki = [r.stdout[i:i + 40 * 72] for i in range(0, len(r.stdout), 40 * 72)]
    assert len(klatki) == 60
    for n in (5, 17, 22, 39, 45, 55):
        lewa, _, cw, _ = T.pozycja(kaw, n / 10)
        k = klatki[n]
        assert k[0] == pytest.approx(lewa * 255 / sw, abs=3)
        assert k[39] - k[0] == pytest.approx(cw * 39 / 40 * 255 / sw, abs=4)
