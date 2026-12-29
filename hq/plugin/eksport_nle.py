"""Jarvo HQ: przekazanie montażu do programów montażowych (logika bez serwera, testowalna).

Projekt edytora (`<film>.edycja.json`) → FCPXML 1.10 (DaVinci Resolve, Final Cut Pro), OpenTimelineIO `.otio`
(Resolve, Premiere Pro), napisy SRT i WebVTT oraz rozdziały YouTube z transkrypcji; folder przekazania zbiera to
wszystko z notatką, co nie przechodzi 1:1. Wzór: eksport „Export, NLE handoff” Scarlet (MIT); bez nowych
zależności: FCPXML przez `xml.etree`, OTIO jako JSON wprost według schematu OTIO 0.17.

Każdy czas leży na granicy klatki projektu: klip zaczyna się w klatce najbliższej swojemu początkowi na osi i kończy
w klatce najbliższej końcowi (długości nie sumują błędu zaokrągleń), a FCPXML zapisuje czasy jako ułamki sekund.
Klipy, przejścia, głośność i zaniki biorą tę samą postać co eksport MP4 (`edytor.normalize`, `przejscia_osi`).
"""

from __future__ import annotations

import bisect
import importlib.util
import json
import math
import os
import re
import shutil
import sys
import xml.etree.ElementTree as ET
from fractions import Fraction
from pathlib import Path
from typing import Any, Callable

FORMATY = ("fcpxml", "otio", "srt", "vtt", "rozdzialy")
ROZSZERZENIA = {"fcpxml": ".fcpxml", "otio": ".otio", "srt": ".srt", "vtt": ".vtt", "rozdzialy": ".rozdzialy.txt"}
# plik obok filmu: napisy z dopiskiem .edytor, bo <film>.srt to plik napisy.py Wideografa (do korekty, potem --srt);
# folder przekazania to osobny katalog, więc tam nazwy z ROZSZERZENIA
OBOK_FILMU = {**ROZSZERZENIA, "srt": ".edytor.srt", "vtt": ".edytor.vtt"}
ROZDZIAL_MIN = 10          # s: YouTube przyjmuje rozdziały od 10 s, co najmniej 3, pierwszy w 0:00
ROZDZIAL_TYTUL = 68        # najdłuższy tytuł rozdziału (znaki)
CROSS_DISSOLVE = ("Cross Dissolve", "FxPlug:4731E73A-8DAC-4113-9A30-AE85B1761265")
BASIC_TITLE = ("Basic Title", ".../Titles.localized/Bumper:Opener.localized/Basic Title.localized/Basic Title.moti")
# początkowe słowa, które nie niosą tematu rozdziału (tytuł zaczyna się od pierwszego innego słowa)
WTRACENIA = {"no", "więc", "wiec", "dobra", "dobrze", "okej", "ok", "i", "a", "ale", "to", "tak", "właśnie", "wlasnie",
             "znaczy", "cześć", "czesc", "hej", "siema", "witajcie", "słuchajcie", "sluchajcie", "teraz", "jakby", "generalnie"}
# nazwy formatów Final Cut (Apple, Predefined Video Formats): raster i tempo; inne kadry i tempa zostają bez nazwy
FCP_RASTRY = {(1920, 1080): "1080p", (1280, 720): "720p", (3840, 2160): "3840x2160p"}
FCP_TEMPA = {Fraction(24000, 1001): "2398", Fraction(24): "24", Fraction(25): "25", Fraction(30000, 1001): "2997",
             Fraction(30): "30", Fraction(50): "50", Fraction(60000, 1001): "5994", Fraction(60): "60"}
# znaki sterujące spoza XML 1.0 (tabulator i końce linii zostają): z nimi Resolve i Final Cut odrzucają cały plik
NIE_XML = re.compile(r"[\x00-\x08\x0b\x0c\x0e-\x1f]")
NTSC = (Fraction(24000, 1001), Fraction(30000, 1001), Fraction(60000, 1001))


def _ed():
    """edytor.py: załadowany przez plugin_api (jarvo_hq_edytor), przez projekt.py (edytor) albo z pliku obok."""
    mod = sys.modules.get("jarvo_hq_edytor") or sys.modules.get("edytor")
    if mod is None:
        spec = importlib.util.spec_from_file_location("jarvo_hq_edytor", Path(__file__).with_name("edytor.py"))
        mod = importlib.util.module_from_spec(spec)
        sys.modules["jarvo_hq_edytor"] = mod
        spec.loader.exec_module(mod)
    return mod


# ---------------------------------------------------------------- oś w klatkach

def ile(n: int, jeden: str, kilka: str, wiele: str) -> str:
    """Liczba z rzeczownikiem w dobrej formie: 1 klip, 3 klipy, 5 klipów, 22 klipy, 12 klipów."""
    if n == 1:
        return f"1 {jeden}"
    return f"{n} {kilka if n % 10 in (2, 3, 4) and n % 100 not in (12, 13, 14) else wiele}"


def _wielka(s: str) -> str:
    """Pierwsza litera wielka, reszta bez zmian: w środku jest nazwa pliku."""
    return s[:1].upper() + s[1:]


def _blisko(x: float) -> int:
    """Najbliższa liczba całkowita, połówka w górę (round w Pythonie zaokrągla połówki do parzystej)."""
    return math.floor(x + 0.5 + 1e-9)


def tempo_zrodla(fps: float | None, domyslne: int) -> Fraction:
    """Klatki na sekundę pliku jako ułamek (29,97 → 30000/1001); nieznane = klatki projektu."""
    if not fps or fps <= 0:
        return Fraction(domyslne)
    for r in NTSC:
        if abs(float(r) - fps) < 0.01:
            return r
    return Fraction(round(fps)) if abs(fps - round(fps)) < 0.01 else Fraction(fps).limit_denominator(1001)


def _mowa_z_pliku(src: Path) -> dict | None:
    p = _ed().speech_path(src)
    try:
        return json.loads(p.read_text(encoding="utf-8")) if p.is_file() else None
    except (OSError, ValueError):
        return None


def _dopasuj_audio(raw: list, norm: list, resolve) -> list[dict]:
    """Element audio projektu do każdego elementu po normalize (nazwa, przypięcie, id): to samo źródło, ten sam
    fragment pliku i najbliższy start na osi."""
    wolne = [m for m in raw if isinstance(m, dict)]
    out = []
    for n in norm:
        best, roznica = {}, None
        for m in wolne:
            try:
                if resolve(str(m.get("src") or "")) != n["src"] or abs(float(m.get("in") or 0) - n["in"]) > 1e-3:
                    continue
                d = abs(float(m.get("start") or 0) - n["start"])
            except (TypeError, ValueError):
                continue
            if roznica is None or d < roznica:
                best, roznica = m, d
        if best:
            wolne.remove(best)
        out.append(best)
    return out


def _warstwy(elementy: list[dict]) -> int:
    """Każdy element dostaje `warstwa`: najniższą, na której nie zachodzi na inny (jak pasy audio w edytorze)."""
    konce: list[int] = []
    for x in sorted(elementy, key=lambda x: (x["od"], x["do"])):
        k = next((i for i, e in enumerate(konce) if e <= x["od"]), None)
        if k is None:
            konce.append(0)
            k = len(konce) - 1
        konce[k] = x["do"]
        x["warstwa"] = k
    return len(konce)


def os_nle(projekt: dict, resolve: Callable[[str], Path | None], info: Callable[[Path], dict] | None = None,
           mowa: Callable[[Path], dict | None] | None = None, nazwa: str = "Jarvo") -> dict:
    """Projekt edytora → oś do przekazania: obraz, dźwięk i napisy w klatkach projektu, uwagi, słowa z transkrypcji
    w czasie osi i lista tego, co nie przechodzi 1:1. `info(src)` to wynik `edytor.probe` (długość, kadr, klatki,
    dźwięk; brak = nieznane), `mowa(src)` analiza mowy `<źródło>.mowa.json` (domyślnie z pliku obok źródła).
    Błędny projekt: `edytor.ProjectError` (te same reguły co eksport MP4)."""
    ed = _ed()
    info = info or (lambda _p: {})
    mowa = mowa or _mowa_z_pliku
    pamiec: dict[str, Path | None] = {}

    def res(s: str) -> Path | None:      # resolve sprawdza katalogi floty na dysku: raz na ścieżkę
        if s not in pamiec:
            pamiec[s] = resolve(s)
        return pamiec[s]

    p = ed.normalize(projekt, res)
    cv = p["canvas"]
    fps = int(cv["fps"])

    def kl(t: float) -> int:
        return _blisko(t * fps)

    braki: list[str] = []
    zrodla: dict[str, dict] = {}

    def zrodlo(src: Path, kind: str, koniec: float) -> dict:
        z = zrodla.get(str(src))
        if z is None:
            i = info(src) or {}
            wideo = kind in ("video", "image") and i.get("video", True)
            z = zrodla[str(src)] = {
                "src": src, "kind": kind, "nazwa": src.name, "wideo": bool(wideo),
                "audio": bool(i.get("audio", kind == "video")) and kind != "image",
                "tempo": tempo_zrodla(i.get("fps"), fps), "w": i.get("w"), "h": i.get("h"),
                "dlugosc": float(i["duration"]) if i.get("duration") else None, "hdr": i.get("hdr"), "uzyte": 0.0}
        z["uzyte"] = max(z["uzyte"], koniec)
        return z

    surowe = projekt.get("clips") or []    # normalize odrzuca cały projekt przy złym klipie: klip n = surowy klip n
    obraz = []
    for n, ((c, t0, t1), tr) in enumerate(zip(ed.layout_clips(p["clips"]), p["przejscia"])):
        od, do = kl(t0), kl(t1)
        r = surowe[n]
        z = zrodlo(c["src"], c["kind"], c["out"])
        nr = f"klip {n + 1}" + (f" ({r['id']})" if r.get("id") else "")
        if do <= od:
            braki.append(f"{_wielka(nr)} krótszy niż klatka przy {fps} kl./s: pominięty.")
            continue
        x = {"nr": nr, "id": r.get("id"), "zrodlo": z, "od": od, "do": do, "in": c["in"], "out": c["out"],
             "tempo": c["speed"], "glosnosc": 0.0 if c["muted"] else c["volume"], "fi": c.get("fade_in", 0.0),
             "fo": c.get("fade_out", 0.0), "fit": c["fit"], "fx": c["fx"], "fy": c["fy"], "zoom": c["zoom"],
             "kolor": c.get("color"), "glos": c.get("voice"), "nazwa": r.get("label") or c["src"].name,
             "przejscie": {"typ": tr["type"], "kl": kl(tr["d"])} if tr else None}
        obraz.append(x)
        if tr and tr["type"] != "fade":
            braki.append(f"Przejście „{tr['type']}” po: {nr} → cross dissolve (inne przejścia edytora nie mają wspólnego odpowiednika).")
        if c["fit"] == "blur":
            braki.append(f"{_wielka(nr)}: rozmyte tło z tego samego ujęcia nie ma odpowiednika; ujęcie jest dopasowane do kadru z pasami.")
        if c.get("color"):
            wej = c["color"].get("wejscie")      # LUT liczy obraz po przeliczeniu HDR na SDR (edytor.kolor_wejscie)
            hdr = wej in ("hlg", "pq") or (z["hdr"] and wej not in ("rec709", "log"))
            braki.append(f"{_wielka(nr)}: kolor z edytora jako LUT .cube w folderze przekazania"
                         + (" (LUT zakłada obraz Rec.709: HDR najpierw przelicz w programie)" if hdr else "")
                         + "; wykończenie (winieta, poświata, ziarno, ostrość) tylko w MP4 z edytora.")
        if c.get("voice"):
            braki.append(f"{_wielka(nr)}: czysty głos ({c['voice']}) nie przechodzi; użyj odszumiania programu (Voice Isolation).")
    klatki = max([kl(p["duration"]), *(x["do"] for x in obraz), 1])
    for a, b in zip(obraz, obraz[1:]):     # przejście bierze materiał spoza przycięcia (edytor stawia wtedy skrajną klatkę)
        if a["przejscie"] and a["do"] == b["od"]:
            pol = a["przejscie"]["kl"] / 2 / fps
            dl_a = a["zrodlo"]["dlugosc"]
            if b["in"] - pol * b["tempo"] < -1e-6 or (dl_a and a["out"] + pol * a["tempo"] > dl_a + 1e-6):
                braki.append(f"Przejście po: {a['nr']} nie ma zapasu materiału za cięciem: program może je skrócić.")

    dzwiek = []
    for m, r in zip(p["audio"], _dopasuj_audio(projekt.get("audio") or [], p["audio"], res)):
        od, do = kl(m["start"]), min(klatki, kl(m["start"] + m["out"] - m["in"]))
        if do <= od:
            continue
        z = zrodlo(m["src"], "audio", m["out"])
        z["audio"] = True
        nr = f"audio {r.get('label') or m['src'].name}" + (f" ({r['id']})" if r.get("id") else "")
        dzwiek.append({"nr": nr, "id": r.get("id"), "zrodlo": z, "od": od, "do": do, "in": m["in"], "out": m["out"],
                       "glosnosc": m["volume"], "fi": m.get("fade_in", 0.0), "fo": m.get("fade_out", 0.0),
                       "nazwa": r.get("label") or m["src"].name, "przypiete": bool(r.get("linked"))})
        if m.get("voice"):
            braki.append(f"{_wielka(nr)}: czysty głos ({m['voice']}) nie przechodzi; użyj odszumiania programu.")
    pasy_audio = _warstwy(dzwiek)

    teksty = projekt.get("texts") or []
    napisy = []
    for t in p["texts"]:
        raw = teksty[t["i"]] if isinstance(teksty[t["i"]], dict) else {}
        # pusta linia kończy napis w SRT i VTT: tekst bez pustych linii
        tekst = "\n".join(x.strip() for x in str(raw.get("text") or "").splitlines() if x.strip())
        od, do = kl(t["start"]), min(klatki, kl(t["end"]))
        if tekst and do > od:
            napisy.append({"od": od, "do": do, "tekst": tekst, "napis": bool(raw.get("cap")), "styl": raw,
                           "slowa": raw.get("words") if isinstance(raw.get("words"), list) else None})
    napisy.sort(key=lambda n: (n["od"], n["do"]))      # SRT i VTT po czasie, także teksty dodane później
    if napisy:
        braki.append("Napisy i teksty przechodzą jako tekst bez wyglądu z edytora (krój, obrys, tło, karaoke); "
                     "dokładny wygląd ma tylko MP4 z edytora.")
    if p["typo"]["bloki"]:
        bloki = ile(len(p["typo"]["bloki"]), "blok", "bloki", "bloków")
        braki.append(f"Typografia słowo po słowie ({bloki}) nie ma odpowiednika: wypal ją eksportem z edytora albo nałóż film "
                     "z edytora na osobną ścieżkę.")
    if any(x["glosnosc"] > 0 and (x["zrodlo"]["audio"]) for x in obraz) or dzwiek:
        braki.append("Ciche cięcia (25 ms wyciszenia na twardym cięciu) i limiter sumy z eksportu MP4 nie przechodzą: "
                     "głośność końcową ustaw w programie.")

    uwagi = []
    for u in projekt.get("notes") or []:
        if isinstance(u, dict) and str(u.get("text") or "").strip():
            try:
                t = min(max(0.0, float(u.get("t") or 0)), p["duration"])
            except (TypeError, ValueError):
                continue
            uwagi.append({"kl": min(kl(t), klatki - 1), "tekst": " ".join(str(u["text"]).split()), "zrobione": bool(u.get("done"))})
    uwagi.sort(key=lambda u: u["kl"])

    # słowa z transkrypcji w czasie osi (słowo należy do klipu, w którym leży jego środek), jak napisy edytora; słowa
    # źródła raz, po środkach, a klip bierze swój zakres przez bisect (nagranie 2 h pocięte na 200 klipów)
    slowa, mowy = [], {}
    for c, t0, _t1 in ed.layout_clips(p["clips"]):
        if c["kind"] != "video":
            continue
        if str(c["src"]) not in mowy:
            ws = []
            for w in (mowa(c["src"]) or {}).get("words") or []:
                try:
                    w0, w1, tekst = float(w[0]), float(w[1]), str(w[2]).strip()
                except (TypeError, ValueError, IndexError):
                    continue
                if tekst and not ed.is_filler(tekst):
                    ws.append(((w0 + w1) / 2, w0, w1, tekst))
            ws.sort(key=lambda w: w[0])
            mowy[str(c["src"])] = (ws, [w[0] for w in ws])
        ws, srodki = mowy[str(c["src"])]
        sp = c["speed"]
        for _s, w0, w1, tekst in ws[bisect.bisect_left(srodki, c["in"]):bisect.bisect_left(srodki, c["out"])]:
            slowa.append({"start": t0 + (max(w0, c["in"]) - c["in"]) / sp, "end": t0 + (min(w1, c["out"]) - c["in"]) / sp,
                          "tekst": tekst, "src": str(c["src"]), "s0": w0, "s1": w1})
    slowa.sort(key=lambda w: w["start"])

    o = {"nazwa": nazwa, "fps": fps, "w": cv["w"], "h": cv["h"], "klatki": klatki, "dlugosc": klatki / fps,
         "obraz": obraz, "dzwiek": dzwiek, "pasy_audio": pasy_audio, "napisy": napisy, "uwagi": uwagi,
         "slowa": slowa, "zrodla": list(zrodla.values()), "braki": list(dict.fromkeys(braki))}
    o["rozdzialy"] = rozdzialy(o)
    return o


# ---------------------------------------------------------------- FCPXML 1.10

def czas(q: Fraction) -> str:
    """Czas FCPXML: ułamek sekundy („0s”, „2s”, „1001/30000s”)."""
    q = Fraction(q)
    return "0s" if q == 0 else f"{q.numerator}s" if q.denominator == 1 else f"{q.numerator}/{q.denominator}s"


def _liczba(v: float) -> str:
    return f"{v:.4f}".rstrip("0").rstrip(".") if abs(v) >= 5e-5 else "0"


def decybele(glosnosc: float) -> str:
    """Głośność edytora (0–2, liniowo) jako wzmocnienie FCPXML; cisza = −96 dB."""
    return "-96dB" if glosnosc <= 0.0000158 else f"{_liczba(20 * math.log10(glosnosc))}dB"


def _kolor_fcp(hexa: Any, domyslny: str) -> str:
    h = hexa if isinstance(hexa, str) and re.fullmatch(r"#[0-9A-Fa-f]{6}", hexa) else domyslny
    return " ".join(_liczba(int(h[i:i + 2], 16) / 255) for i in (1, 3, 5)) + " 1"


def fcpxml(o: dict) -> str:
    """Oś → FCPXML 1.10: ścieżka główna (spine) z klipami i przejściami, dźwięk w pasach pod nią (lane −1, −2…),
    napisy (caption) i teksty (Basic Title) nad nią, uwagi jako znaczniki, rozdziały YouTube jako chapter-marker.
    Układ za Scarlet (MIT): fcpxml.ts."""
    fps, W, H = o["fps"], o["w"], o["h"]
    kl = lambda n: Fraction(n, fps)  # noqa: E731
    zasoby = ET.Element("resources")
    nr = iter(range(1, 1 << 30))
    formaty: dict[tuple, str] = {}

    def format_(tempo: Fraction | None, w: int | None, h: int | None) -> str:
        klucz = (tempo, w, h)
        if klucz not in formaty:
            formaty[klucz] = f"r{next(nr)}"
            a = {"id": formaty[klucz]}
            if tempo in FCP_TEMPA and (w, h) in FCP_RASTRY:
                a["name"] = f"FFVideoFormat{FCP_RASTRY[(w, h)]}{FCP_TEMPA[tempo]}"
            elif not tempo:
                a["name"] = "FFVideoFormatRateUndefined"     # obraz nieruchomy
            if tempo:
                a["frameDuration"] = czas(1 / tempo)
            if w and h:
                a.update(width=str(w), height=str(h))
            ET.SubElement(zasoby, "format", a)
        return formaty[klucz]

    format_sekwencji = format_(Fraction(fps), W, H)
    zasoby_plikow: dict[str, str] = {}

    def zasob(z: dict) -> str:
        if str(z["src"]) in zasoby_plikow:
            return zasoby_plikow[str(z["src"])]
        rid = zasoby_plikow[str(z["src"])] = f"r{next(nr)}"
        r = z["tempo"]
        dl = z["dlugosc"] or z["uzyte"]
        a = {"id": rid, "name": z["nazwa"], "start": "0s",
             "duration": "0s" if z["kind"] == "image" else czas(Fraction(math.ceil(dl * r - 1e-6)) / r)}
        if z["wideo"]:
            a.update(hasVideo="1", format=format_(None if z["kind"] == "image" else r, z["w"], z["h"]))
        if z["audio"]:
            a.update(hasAudio="1", audioSources="1", audioChannels="2", audioRate="48000")
        el = ET.SubElement(zasoby, "asset", a)
        ET.SubElement(el, "media-rep", {"kind": "original-media", "src": Path(z["src"]).absolute().as_uri()})
        return rid

    efekty: dict[str, str] = {}

    def efekt(nazwa: str, uid: str) -> str:
        if uid not in efekty:
            efekty[uid] = f"r{next(nr)}"
            ET.SubElement(zasoby, "effect", {"id": efekty[uid], "name": nazwa, "uid": uid})
        return efekty[uid]

    def glosnosc(el: ET.Element, x: dict) -> None:
        fi, fo = _blisko(x["fi"] * fps), _blisko(x["fo"] * fps)
        if abs(x["glosnosc"] - 1) < 1e-6 and not fi and not fo:
            return
        v = ET.SubElement(el, "adjust-volume", {"amount": decybele(x["glosnosc"])})
        if fi or fo:
            par = ET.SubElement(v, "param", {"name": "amount"})
            if fi:
                ET.SubElement(par, "fadeIn", {"type": "linear", "duration": czas(kl(fi))})
            if fo:
                ET.SubElement(par, "fadeOut", {"type": "linear", "duration": czas(kl(fo))})

    def kadr(el: ET.Element, x: dict) -> None:
        """„Wypełnij” z punktem skupienia i przybliżeniem jako adjust-conform fill + adjust-transform (pozycja
        w procentach wysokości kadru, oś y w górę), ten sam kadr co edytor.cover_filter."""
        if x["fit"] != "cover":
            return
        ET.SubElement(el, "adjust-conform", {"type": "fill"})
        z, sw, sh = x["zoom"], x["zrodlo"]["w"] or W, x["zrodlo"]["h"] or H
        k = max(W / sw, H / sh) * z
        px, py = (0.5 - x["fx"]) * (sw * k - W), (0.5 - x["fy"]) * (sh * k - H)
        if abs(z - 1) > 1e-6 or abs(px) > 0.5 or abs(py) > 0.5:
            ET.SubElement(el, "adjust-transform", {"position": f"{_liczba(px / H * 100)} {_liczba(-py / H * 100)}",
                                                   "scale": f"{_liczba(z)} {_liczba(z)}"})

    # ścieżka główna: klipy jeden za drugim, przejście na środku cięcia (połowa klatek przed, połowa za cięciem)
    spine = ET.Element("spine")
    elementy: list[dict] = []           # (węzeł, od, do, początek zegara klipu) do zaczepiania pasów
    kursor = 0
    for i, x in enumerate(o["obraz"]):
        if x["od"] > kursor:
            g = ET.SubElement(spine, "gap", {"name": "Gap", "offset": czas(kl(kursor)), "start": czas(kl(kursor)),
                                             "duration": czas(kl(x["od"] - kursor))})
            elementy.append({"el": g, "od": kursor, "do": x["od"], "start": kl(kursor), "zaczep": [], "znaczniki": []})
        pop = o["obraz"][i - 1] if i else None
        if pop and pop["przejscie"] and pop["do"] == x["od"]:
            n = pop["przejscie"]["kl"]
            ET.SubElement(ET.SubElement(spine, "transition", {"name": "Cross Dissolve", "offset": czas(kl(x["od"] - n // 2)),
                                                              "duration": czas(kl(n))}),
                          "filter-video", {"ref": efekt(*CROSS_DISSOLVE), "name": CROSS_DISSOLVE[0]})
        z = x["zrodlo"]
        dl = x["do"] - x["od"]
        start = Fraction(_blisko(x["in"] * z["tempo"])) / z["tempo"] if z["kind"] != "image" else Fraction(0)
        a = {"ref": zasob(z), "offset": czas(kl(x["od"])), "name": x["nazwa"], "duration": czas(kl(dl))}
        mapa = None
        if z["kind"] != "image" and abs(x["tempo"] - 1) > 1e-6:
            # zegar klipu w tempie: start w klatkach projektu, mapa czasu wraca do zegara pliku (za Scarlet, MIT)
            s = Fraction(x["tempo"]).limit_denominator(1000)
            start = Fraction(_blisko(start / s * fps), fps)
            koniec_pliku = Fraction(math.ceil(Fraction(math.ceil((z["dlugosc"] or z["uzyte"]) * 1000), 1000) / s * fps), fps)
            ostatni = max(koniec_pliku, start + kl(dl))
            mapa = [("0s", "0s"), (czas(ostatni), czas(ostatni * s))]
        if start:
            a["start"] = czas(start)
        if z["audio"] and z["wideo"] and x["glosnosc"] <= 0:
            a["srcEnable"] = "video"
        el = ET.SubElement(spine, "video" if z["kind"] == "image" else "asset-clip", a)
        if mapa:
            tm = ET.SubElement(el, "timeMap")
            for t, v in mapa:
                ET.SubElement(tm, "timept", {"time": t, "value": v, "interp": "linear"})
        kadr(el, x)
        if z["audio"] and x["glosnosc"] > 0:
            glosnosc(el, x)
        elementy.append({"el": el, "od": x["od"], "do": x["do"], "start": start, "zaczep": [], "znaczniki": []})
        kursor = x["do"]
    if kursor < o["klatki"]:
        g = ET.SubElement(spine, "gap", {"name": "Gap", "offset": czas(kl(kursor)), "start": czas(kl(kursor)),
                                         "duration": czas(kl(o["klatki"] - kursor))})
        elementy.append({"el": g, "od": kursor, "do": o["klatki"], "start": kl(kursor), "zaczep": [], "znaczniki": []})

    def zaczep(klatka: int) -> tuple[dict, Fraction]:
        """Element ścieżki głównej, na którym wisi rzecz zaczynająca się w tej klatce, i ta klatka na jego zegarze."""
        e = next((e for e in elementy if e["do"] > klatka), elementy[-1])
        return e, e["start"] + kl(klatka - e["od"])

    for x in o["dzwiek"]:
        e, off = zaczep(x["od"])
        z = x["zrodlo"]
        a = {"ref": zasob(z), "lane": str(-(x["warstwa"] + 1)), "offset": czas(off), "name": x["nazwa"],
              "duration": czas(kl(x["do"] - x["od"]))}
        start = Fraction(_blisko(x["in"] * z["tempo"])) / z["tempo"]
        if start:
            a["start"] = czas(start)
        if z["wideo"]:
            a["srcEnable"] = "audio"
        el = ET.Element("asset-clip", a)
        glosnosc(el, x)
        e["zaczep"].append(el)

    napisy = [n for n in o["napisy"] if n["napis"]]
    tytuly = [n for n in o["napisy"] if not n["napis"]]
    pasy_napisow = _warstwy(napisy)
    _warstwy(tytuly)
    styl = iter(range(1, 1 << 30))

    def tekst(el: ET.Element, n: dict, rozmiar: float) -> None:
        sid = f"ts{next(styl)}"
        t = ET.SubElement(el, "text")
        ET.SubElement(t, "text-style", {"ref": sid}).text = n["tekst"]
        d = ET.SubElement(el, "text-style-def", {"id": sid})
        ET.SubElement(d, "text-style", {"font": "Helvetica", "fontSize": _liczba(rozmiar), "fontFace": "Bold",
                                        "fontColor": _kolor_fcp(n["styl"].get("color"), "#FFFFFF"), "alignment": "center"})

    skala = min(W, H) / 1080
    for n in napisy:
        e, off = zaczep(n["od"])
        # format napisów w roli: Final Cut przyjmuje ITT albo CEA608 (Apple, Roles Attribute), język po kropce
        el = ET.Element("caption", {"lane": str(n["warstwa"] + 1), "offset": czas(off), "name": n["tekst"][:60],
                                    "duration": czas(kl(n["do"] - n["od"])), "role": "iTT?captionFormat=ITT.pl"})
        tekst(el, n, 58 * skala)
        e["zaczep"].append(el)
    for n in tytuly:
        e, off = zaczep(n["od"])
        el = ET.Element("title", {"ref": efekt(*BASIC_TITLE), "lane": str(pasy_napisow + n["warstwa"] + 1),
                                  "offset": czas(off), "name": n["tekst"][:60], "duration": czas(kl(n["do"] - n["od"]))})
        try:
            rozmiar = float(n["styl"].get("size") or 72) * skala
        except (TypeError, ValueError):
            rozmiar = 72 * skala
        tekst(el, n, rozmiar)
        e["zaczep"].append(el)

    jedna = czas(kl(1))
    for u in o["uwagi"]:
        e, off = zaczep(u["kl"])
        e["znaczniki"].append(ET.Element("marker", {"start": czas(off), "duration": jedna, "value": u["tekst"][:200],
                                                    "completed": "1" if u["zrobione"] else "0"}))
    for r in o["rozdzialy"]:
        e, off = zaczep(min(r["t"] * o["fps"], o["klatki"] - 1))
        e["znaczniki"].append(ET.Element("chapter-marker", {"start": czas(off), "duration": jedna, "value": r["tytul"],
                                                            "posterOffset": "0s"}))
    for e in elementy:                    # kolejność z DTD: własne parametry, zaczepione klipy, znaczniki
        e["el"].extend(e["zaczep"] + e["znaczniki"])

    seq = ET.Element("sequence", {"format": format_sekwencji, "duration": czas(kl(o["klatki"])), "tcStart": "0s",
                                  "tcFormat": "NDF", "audioLayout": "stereo", "audioRate": "48k"})
    seq.append(spine)
    doc = ET.Element("fcpxml", {"version": "1.10"})
    doc.append(zasoby)
    lib = ET.SubElement(doc, "library")
    ET.SubElement(ET.SubElement(lib, "event", {"name": o["nazwa"]}), "project", {"name": o["nazwa"]}).append(seq)
    for el in doc.iter():                 # nazwy plików, napisy i uwagi bez znaków, których XML 1.0 nie dopuszcza
        el.text = el.text and NIE_XML.sub("", el.text)
        el.attrib.update({k: NIE_XML.sub("", v) for k, v in el.attrib.items() if NIE_XML.search(v)})
    ET.indent(doc, "  ")
    return '<?xml version="1.0" encoding="UTF-8"?>\n<!DOCTYPE fcpxml>\n\n' + ET.tostring(doc, encoding="unicode") + "\n"


# ---------------------------------------------------------------- OpenTimelineIO 0.17 (JSON)

def _rt(wartosc: float, tempo: float) -> dict:
    return {"OTIO_SCHEMA": "RationalTime.1", "rate": float(tempo), "value": float(wartosc)}


def _tr(start: float, dlugosc: float, tempo: float) -> dict:
    return {"OTIO_SCHEMA": "TimeRange.1", "duration": _rt(dlugosc, tempo), "start_time": _rt(start, tempo)}


def _luka(klatki: int, fps: int) -> dict:
    return {"OTIO_SCHEMA": "Gap.1", "metadata": {}, "name": "", "source_range": _tr(0, klatki, fps), "effects": [],
            "markers": [], "enabled": True}


def _klip_otio(x: dict, fps: int, dzwiek: bool) -> dict:
    """Klip OTIO: zakres w pliku (start = in w klatkach projektu, długość = klatki na osi przed zmianą tempa),
    tempo jako LinearTimeWarp; głośność, zaniki i kadr w metadata.jarvo (OTIO nie ma ich w schemacie)."""
    z = x["zrodlo"]
    start = x["in"] * fps
    if z["tempo"] == fps and abs(x["tempo"] - 1) < 1e-6:
        start = _blisko(start)                    # ten sam zegar: początek co do klatki
    efekty = []
    if abs(x.get("tempo", 1) - 1) > 1e-6:
        efekty.append({"OTIO_SCHEMA": "LinearTimeWarp.1", "metadata": {}, "name": "tempo",
                       "effect_name": "LinearTimeWarp", "time_scalar": float(x["tempo"])})
    dostepne = None if z["kind"] == "image" else _tr(0, round((z["dlugosc"] or z["uzyte"]) * fps, 6), fps)
    meta = {"glosnosc": x["glosnosc"], "narastanie": x["fi"], "wyciszanie": x["fo"]}
    if not dzwiek:
        meta.update(kadr={"fit": x["fit"], "fx": x["fx"], "fy": x["fy"], "zoom": x["zoom"]})
        if x.get("kolor"):
            meta["kolor"] = x["kolor"]
    if x.get("id"):
        meta["id"] = x["id"]
    return {"OTIO_SCHEMA": "Clip.2", "metadata": {"jarvo": meta}, "name": x["nazwa"],
            "source_range": _tr(0 if z["kind"] == "image" else start, x["do"] - x["od"], fps),
            "effects": efekty, "markers": [], "enabled": True,
            "media_references": {"DEFAULT_MEDIA": {
                "OTIO_SCHEMA": "ExternalReference.1", "metadata": {}, "name": z["nazwa"],
                "available_range": dostepne, "available_image_bounds": None,
                "target_url": Path(z["src"]).absolute().as_uri()}},
            "active_media_reference_key": "DEFAULT_MEDIA"}


def _przejscie_otio(n: int, fps: int) -> dict:
    return {"OTIO_SCHEMA": "Transition.1", "metadata": {}, "name": "Cross Dissolve", "transition_type": "SMPTE_Dissolve",
            "in_offset": _rt(n // 2, fps), "out_offset": _rt(n - n // 2, fps)}


def _sciezka(nazwa: str, rodzaj: str, dzieci: list) -> dict:
    return {"OTIO_SCHEMA": "Track.1", "metadata": {}, "name": nazwa, "source_range": None, "effects": [],
            "markers": [], "enabled": True, "children": dzieci, "kind": rodzaj}


def otio(o: dict) -> dict:
    """Oś → OpenTimelineIO (Timeline.1): V1 z klipami i przejściami, A1 z dźwiękiem klipów (ten sam podział),
    A2… z muzyką, lektorem i efektami w pasach bez zachodzenia; uwagi, rozdziały i napisy jako znaczniki."""
    fps = o["fps"]
    v1, a1 = [], []
    kursor = 0
    for i, x in enumerate(o["obraz"]):
        if x["od"] > kursor:
            v1.append(_luka(x["od"] - kursor, fps))
            a1.append(_luka(x["od"] - kursor, fps))
        pop = o["obraz"][i - 1] if i else None
        slychac = x["zrodlo"]["audio"] and x["glosnosc"] > 0
        if pop and pop["przejscie"] and pop["do"] == x["od"]:
            v1.append(_przejscie_otio(pop["przejscie"]["kl"], fps))
            if slychac and a1 and a1[-1]["OTIO_SCHEMA"] == "Clip.2":
                a1.append(_przejscie_otio(pop["przejscie"]["kl"], fps))
        v1.append(_klip_otio(x, fps, False))
        a1.append(_klip_otio(x, fps, True) if slychac else _luka(x["do"] - x["od"], fps))
        kursor = x["do"]
    sciezki = [_sciezka("V1", "Video", v1)]
    if any(c["OTIO_SCHEMA"] == "Clip.2" for c in a1):
        sciezki.append(_sciezka("A1 dźwięk obrazu", "Audio", a1))
    for k in range(o["pasy_audio"]):
        dzieci, kursor = [], 0
        for x in sorted((x for x in o["dzwiek"] if x["warstwa"] == k), key=lambda x: x["od"]):
            if x["od"] > kursor:
                dzieci.append(_luka(x["od"] - kursor, fps))
            dzieci.append(_klip_otio({**x, "tempo": 1.0}, fps, True))
            kursor = x["do"]
        sciezki.append(_sciezka(f"A{len(sciezki)}", "Audio", dzieci))

    def znacznik(nazwa: str, od: int, dl: int, kolor: str, meta: dict) -> dict:
        return {"OTIO_SCHEMA": "Marker.2", "metadata": {"jarvo": meta}, "name": nazwa, "comment": "",
                "color": kolor, "marked_range": _tr(od, max(1, dl), fps)}

    znaczniki = [znacznik(u["tekst"][:200], u["kl"], 1, "GREEN" if u["zrobione"] else "RED", {"uwaga": True})
                 for u in o["uwagi"]]
    znaczniki += [znacznik(r["tytul"], min(r["t"] * fps, o["klatki"] - 1), 1, "BLUE", {"rozdzial": True})
                  for r in o["rozdzialy"]]
    znaczniki += [znacznik(n["tekst"], n["od"], n["do"] - n["od"], "YELLOW" if n["napis"] else "CYAN",
                           {"napis" if n["napis"] else "tekst": True}) for n in o["napisy"]]
    return {"OTIO_SCHEMA": "Timeline.1", "metadata": {"jarvo": {"w": o["w"], "h": o["h"], "fps": fps}},
            "name": o["nazwa"], "global_start_time": _rt(0, fps),
            "tracks": {"OTIO_SCHEMA": "Stack.1", "metadata": {}, "name": "tracks", "source_range": None, "effects": [],
                       "markers": znaczniki, "enabled": True, "children": sciezki}}


# ---------------------------------------------------------------- napisy i rozdziały

def _linie_napisow(o: dict) -> list[dict]:
    """Napisy (`cap`) do pliku; projekt bez napisów oddaje wszystkie teksty."""
    return [n for n in o["napisy"] if n["napis"]] or o["napisy"]


def _znacznik_czasu(klatka: int, fps: int, sep: str) -> str:
    ms = round(klatka * 1000 / fps)
    return f"{ms // 3600000:02d}:{ms // 60000 % 60:02d}:{ms // 1000 % 60:02d}{sep}{ms % 1000:03d}"


def srt(o: dict) -> str:
    """Napisy SRT; „-->” w tekście czytniki biorą za linię czasu, więc zostaje strzałką."""
    return "".join(f"{i}\n{_znacznik_czasu(n['od'], o['fps'], ',')} --> {_znacznik_czasu(n['do'], o['fps'], ',')}\n"
                   f"{n['tekst'].replace('-->', '→')}\n\n" for i, n in enumerate(_linie_napisow(o), 1))


def vtt(o: dict) -> str:
    """Napisy WebVTT; &, < i > jako encje (tekst napisu w VTT może mieć znaczniki)."""
    return "WEBVTT\n\n" + "".join(
        f"{_znacznik_czasu(n['od'], o['fps'], '.')} --> {_znacznik_czasu(n['do'], o['fps'], '.')}\n"
        f"{n['tekst'].replace('&', '&amp;').replace('<', '&lt;').replace('>', '&gt;')}\n\n" for n in _linie_napisow(o))


def czas_youtube(s: float) -> str:
    """Chwila w zapisie rozdziałów YouTube: 0:00, 2:15, 1:04:12."""
    t = max(0, int(math.floor(s + 1e-6)))
    h, m, sek = t // 3600, t // 60 % 60, t % 60
    return f"{h}:{m:02d}:{sek:02d}" if h else f"{m}:{sek:02d}"


def _tytul(s: str, zapas: str) -> str:
    s = re.sub(r"\s+", " ", s.replace("\n", " ")).strip()
    s = re.sub(r"^[-–—•*\d.:)\s]+", "", s).replace('"', "").replace("„", "").replace("”", "").strip()
    if not s:
        return zapas
    return s if len(s) <= ROZDZIAL_TYTUL else s[:ROZDZIAL_TYTUL - 1].rstrip() + "…"


def _tytul_ze_slow(slowa: list[dict], zapas: str) -> str:
    """Tytuł z pierwszego zdania: do 6 słów od pierwszego, które nie jest wtrąceniem (za Scarlet, MIT)."""
    zdanie = []
    for w in slowa[:14]:
        zdanie.append(w["tekst"])
        if re.search(r"[.?!…][\"”’)]*$", w["tekst"]) and len(zdanie) >= 3:
            break
    czyste = [x for x in (re.sub(r"^\W+|[^\w'-]+$", "", w) for w in zdanie) if x]
    i = 0
    while i < len(czyste) - 2 and czyste[i].casefold() in WTRACENIA:
        i += 1
    fraza = " ".join(czyste[i:i + 6])
    return _tytul(fraza[:1].upper() + fraza[1:], zapas) if fraza else zapas


def _uporzadkuj(surowe: list[tuple[float, str]], dlugosc: float) -> list[dict]:
    """Reguły YouTube: pierwszy w 0:00, rosnące pełne sekundy, każdy rozdział (także ostatni) co najmniej 10 s."""
    maks = max(0, int(math.floor(dlugosc - 0.5)))
    xs = sorted((min(maks, max(0, int(math.floor(t + 1e-6)))), _tytul(tytul, "Część")) for t, tytul in surowe if t >= 0)
    out: list[tuple[int, str]] = []
    if not xs:
        out.append((0, "Wstęp"))
    elif xs[0][0] <= 4:
        out.append((0, xs[0][1]))
    else:
        out.append((0, "Wstęp"))
        if xs[0][0] >= ROZDZIAL_MIN and dlugosc - xs[0][0] >= ROZDZIAL_MIN:
            out.append(xs[0])
    for s, tytul in xs[1:]:
        if s - out[-1][0] >= ROZDZIAL_MIN and dlugosc - s >= ROZDZIAL_MIN:
            out.append((s, tytul))
    return [{"t": s, "czas": czas_youtube(s), "tytul": tytul} for s, tytul in out]


def _slowa_z_napisow(o: dict) -> list[dict]:
    """Bez transkrypcji: słowa z napisów (czasy słów karaoke albo tekst rozłożony równo po linii)."""
    out = []
    for n in o["napisy"]:
        if not n["napis"]:
            continue
        a, b = n["od"] / o["fps"], n["do"] / o["fps"]
        slowa = [w for w in n["slowa"] or [] if isinstance(w, list) and len(w) >= 3]
        if slowa:
            out += [{"start": a + float(w[0]), "end": a + float(w[1]), "tekst": str(w[2]), "src": None,
                     "s0": a + float(w[0]), "s1": a + float(w[1])} for w in slowa]
            continue
        tok = n["tekst"].split()
        krok = (b - a) / max(1, len(tok))
        out += [{"start": a + i * krok, "end": a + (i + 1) * krok, "tekst": t, "src": None,
                 "s0": a + i * krok, "s1": a + (i + 1) * krok} for i, t in enumerate(tok)]
    return out


def rozdzialy(o: dict) -> list[dict]:
    """Rozdziały YouTube na zegarze gotowego filmu [{t, czas, tytul}]: ze słów transkrypcji (granice zdań, pauzy,
    przeskoki materiału), bez nich z napisów, a bez napisów z cięć między klipami. Algorytm za Scarlet (MIT):
    youtubeKit.ts buildFinalCutChapters."""
    dl = o["dlugosc"]
    slowa = o["slowa"] or _slowa_z_napisow(o)
    if dl < 3 * ROZDZIAL_MIN:
        return [{"t": 0, "czas": "0:00", "tytul": _tytul_ze_slow(slowa, "Wstęp")}]
    if len(slowa) >= 6:
        ile = min(3 if dl < 120 else 4 if dl < 420 else 5 if dl < 900 else 6 if dl < 1800 else 8, int(dl // ROZDZIAL_MIN))
        kandydaci = []
        for i in range(1, len(slowa)):
            a, b = slowa[i - 1], slowa[i]
            przerwa = b["start"] - a["end"]
            skok = a["src"] != b["src"] or abs(b["s0"] - a["s1"]) > 1.2
            zdanie = bool(re.search(r"[.?!…][\"”’)]*$", a["tekst"]))
            if skok or zdanie or przerwa >= 0.8:
                kandydaci.append((i, b["start"], 3 * skok + 2 * zdanie + (przerwa >= 0.8)))
        surowe = [(0.0, _tytul_ze_slow(slowa[:12], "Wstęp"))]
        ostatni = 0.0
        for k in range(1, ile):
            ideal, okno = dl * k / ile, dl / ile * 0.42
            ok = [c for c in kandydaci if c[1] >= ostatni + ROZDZIAL_MIN and c[1] <= dl - ROZDZIAL_MIN and abs(c[1] - ideal) <= okno]
            if ok:
                wybor = max(ok, key=lambda c: c[2] * 3 - abs(c[1] - ideal) / max(1.0, okno))
            else:
                j = next((j for j, w in enumerate(slowa) if j and w["start"] >= max(ideal, ostatni + ROZDZIAL_MIN)
                          and w["start"] <= dl - ROZDZIAL_MIN), None)
                wybor = (j, slowa[j]["start"], 0) if j else None
            if wybor:
                surowe.append((wybor[1], _tytul_ze_slow(slowa[wybor[0]:wybor[0] + 12], f"Część {len(surowe) + 1}")))
                ostatni = wybor[1]
        return _uporzadkuj(surowe, dl)
    obraz = o["obraz"]
    if len(obraz) >= 2:
        return _uporzadkuj([(x["od"] / o["fps"], x["nazwa"] if x["nazwa"] != x["zrodlo"]["nazwa"] else
                             ("Wstęp" if i == 0 else f"Część {i + 1}")) for i, x in enumerate(obraz[:8])], dl)
    return [{"t": 0, "czas": "0:00", "tytul": "Wstęp"}]


def rozdzialy_tekst(o: dict) -> str:
    """Rozdziały do opisu filmu na YouTube, jeden w linii („0:00 Tytuł”)."""
    return "".join(f"{r['czas']} {r['tytul']}\n" for r in o["rozdzialy"])


def ostrzezenie_rozdzialow(o: dict) -> str | None:
    if len(o["rozdzialy"]) >= 3:
        return None
    return "YouTube pokazuje rozdziały od 3 sztuk po co najmniej 10 s, a ten film ich nie mieści (rozdziały tylko informacyjnie)."


# ---------------------------------------------------------------- zapis i folder przekazania

def tresc(o: dict, fmt: str) -> str:
    if fmt == "fcpxml":
        return fcpxml(o)
    if fmt == "otio":
        return json.dumps(otio(o), ensure_ascii=False, indent=2) + "\n"
    if fmt == "srt":
        return srt(o)
    if fmt == "vtt":
        return vtt(o)
    if fmt == "rozdzialy":
        return rozdzialy_tekst(o)
    raise ValueError(f"Nieznany format: {fmt} (jest: {', '.join(FORMATY)})")


def zapisz(o: dict, fmt: str, cel: Path) -> Path:
    cel.parent.mkdir(parents=True, exist_ok=True)
    _ed().zapisz_atomowo(cel, tresc(o, fmt))
    return cel


def _z_kopiami(o: dict, media: Path) -> dict:
    """Oś z mediami skopiowanymi do `media/` (dowiązanie twarde, gdy ten sam dysk; ta sama nazwa = przedrostek)."""
    media.mkdir(parents=True, exist_ok=True)
    nowe, nazwy = {}, set()
    for z in o["zrodla"]:
        nazwa, k = z["nazwa"], 1
        while nazwa.casefold() in nazwy:
            k += 1
            nazwa = f"{k}-{z['nazwa']}"
        nazwy.add(nazwa.casefold())
        cel = media / nazwa
        sz, sc = Path(z["src"]).stat(), cel.stat() if cel.is_file() else None
        # ta sama kopia z poprzedniego przekazania (dowiązanie i copy2 mają czas pliku), inaczej kopiujemy od nowa
        if not (sc and (sc.st_size, sc.st_mtime_ns) == (sz.st_size, sz.st_mtime_ns)):
            cel.unlink(missing_ok=True)
            try:
                os.link(z["src"], cel)
            except OSError:
                shutil.copy2(z["src"], cel)
        nowe[str(z["src"])] = {**z, "src": cel}
    podmien = lambda xs: [{**x, "zrodlo": nowe[str(x["zrodlo"]["src"])]} for x in xs]  # noqa: E731
    return {**o, "obraz": podmien(o["obraz"]), "dzwiek": podmien(o["dzwiek"]), "zrodla": list(nowe.values())}


def notatka(o: dict, pliki: list[str], kopie: bool, luty: list[str] | None = None) -> str:
    m, s = divmod(int(round(o["dlugosc"])), 60)
    linie = [f"Przekazanie montażu „{o['nazwa']}”: {o['w']}×{o['h']}, {o['fps']} kl./s, {m}:{s:02d}, "
             f"{ile(len(o['obraz']), 'klip', 'klipy', 'klipów')}, {ile(len(o['dzwiek']), 'element', 'elementy', 'elementów')} "
             f"dźwięku, {ile(len(o['napisy']), 'napis lub tekst', 'napisy i teksty', 'napisów i tekstów')}.", "",
             "Pliki"]
    opis = {".fcpxml": "DaVinci Resolve (File › Import › Timeline) i Final Cut Pro (File › Import › XML)",
            ".otio": "DaVinci Resolve, Premiere Pro (File › Import) i inne programy z OpenTimelineIO",
            ".srt": "napisy (Resolve: File › Import › Subtitle, Premiere: Captions)", ".vtt": "napisy WebVTT (strony, YouTube)",
            ".rozdzialy.txt": "rozdziały do opisu filmu na YouTube"}
    for p in pliki:
        klucz = next((k for k in opis if p.endswith(k)), None)
        linie.append(f"- {p}: {opis[klucz]}" if klucz else f"- {p}")
    if luty:
        linie += [f"- {x}" for x in luty]
    linie.append("- media/: kopie materiału, do których odwołują się osie" if kopie
                 else "- media zostają w swoich katalogach (lista niżej); przenosząc folder, użyj Relink w programie")
    linie += ["", "Przechodzi 1:1: cięcia co do klatki, tempo klipów, kolejność i przejścia (cross dissolve), głośność "
              "i zaniki dźwięku (FCPXML), ścieżki audio w osobnych pasach, napisy z czasami, uwagi jako znaczniki, "
              "rozdziały YouTube.", "", "Nie przechodzi 1:1"]
    braki = list(o["braki"])
    if any(abs(x["glosnosc"] - 1) > 1e-6 or x["fi"] or x["fo"] for x in o["obraz"] + o["dzwiek"]):
        braki.append("OTIO zapisuje głośność, zaniki i kadr tylko w metadata.jarvo (programy ich nie czytają); "
                     "z nimi przenosi FCPXML.")
    ost = ostrzezenie_rozdzialow(o)
    if ost:
        braki.append(ost)
    linie += [f"- {b}" for b in braki] or ["- nic"]
    linie += ["", "Media"] + [f"- {z['src']}" for z in o["zrodla"]]
    return "\n".join(linie) + "\n"


def folder_przekazania(o: dict, katalog: Path, kopie: bool = False, kolor: Callable[[Any], Path | None] | None = None) -> list[str]:
    """Folder dla montażysty: FCPXML, OTIO, SRT i VTT (gdy są napisy), rozdziały, LUT-y kolorów klipów i NOTATKA.txt;
    `kopie` kopiuje media do `media/`, inaczej osie wskazują oryginały. `kolor(grade)` daje plik .cube (domyślnie
    edytor.kolor_lut_plik: ta sama pamięć podręczna co eksport MP4, więc tablica wypieczona raz nie liczy się drugi raz).
    Zwraca pliki folderu względem niego, bez kopii mediów; pliki poprzedniego przekazania, których ten projekt już
    nie ma (napisy, LUT-y), znikają."""
    katalog.mkdir(parents=True, exist_ok=True)
    if kopie:
        o = _z_kopiami(o, katalog / "media")
    pliki = []
    for fmt in FORMATY:
        if fmt in ("srt", "vtt") and not o["napisy"]:
            continue
        cel = katalog / f"{o['nazwa']}{ROZSZERZENIA[fmt]}"
        zapisz(o, fmt, cel)
        pliki.append(cel.name)
    luty, klucze = [], {}
    kolor = kolor or _ed().kolor_lut_plik
    for x in o["obraz"]:
        if not x.get("kolor"):
            continue
        klucz = json.dumps(x["kolor"], sort_keys=True)
        if klucz not in klucze:
            p = kolor(x["kolor"])
            klucze[klucz] = None
            if p is not None:
                cel = katalog / "lut" / f"kolor-{sum(1 for k in klucze.values() if k) + 1}.cube"
                cel.parent.mkdir(exist_ok=True)
                shutil.copyfile(p, cel)
                klucze[klucz] = cel.relative_to(katalog).as_posix()
        if klucze[klucz]:
            luty.append(f"{klucze[klucz]}: kolor {x['nr']} (Resolve: strona Color, LUT; Premiere: Lumetri › Creative)")
    nowe = [*pliki, *sorted(k for k in klucze.values() if k)]
    # znikają tylko pliki przekazania (formaty, LUT-y), nigdy inne pliki tej nazwy (film, projekt) w katalogu z -o
    stare = [katalog / f"{o['nazwa']}{r}" for r in ROZSZERZENIA.values()] + list((katalog / "lut").glob("kolor-*.cube"))
    for p in stare:
        if p.is_file() and p.relative_to(katalog).as_posix() not in nowe:
            p.unlink()
    (katalog / "NOTATKA.txt").write_text(notatka(o, pliki, kopie, luty), encoding="utf-8", newline="\n")
    return [*pliki, "NOTATKA.txt", *nowe[len(pliki):]]
