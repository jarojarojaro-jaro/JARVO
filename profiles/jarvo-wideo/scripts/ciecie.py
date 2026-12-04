#!/usr/bin/env python3
"""Cięcie nagrania mowy jako lista decyzji (edl.json): cisza, duble, wtrącenia, edycja przez tekst, złożenie, kontrola.

    ciecie.py plan nagranie.mp4 -o edl.json [--cisza 0.5] [--wypelniacze] [--bez-dubli] [--slowa s.json]
    ciecie.py tekst edl.json [-o tekst.txt]                  # transkrypt z numerami słów i zaznaczonymi wycięciami
    ciecie.py usun edl.json --slowa 120-134[,140-141] [--powod "..."]
    ciecie.py przywroc edl.json (--slowa 120-125 | --decyzja 2,5)
    ciecie.py zloz edl.json -o film.mp4                     # film + film.slowa.json + film.mowa.json (czasy osi)
    ciecie.py projekt edl.json [--film film.mp4] [--nadpisz] # projekt edytora HQ film.edycja.json
    ciecie.py sprawdz edl.json [--film film.mp4]             # każde cięcie: słowo, pyk, skok obrazu i głośności

plan: słowa z czasem z <nagranie>.mowa.json, tego samego pliku co zakładka „Mowa” edytora HQ (Parakeet przez
klipy.analiza_mowy albo --slowa), z granicami dociągniętymi do ciszy w dźwięku; plan i krawędzie liczy edytor.py
(plan_decyzji, wspólny z edytorem): cisza dłuższa niż --cisza, dubel (powtórzony początek frazy, zostaje ostatnie
podejście), wtrącenia „yyy” z --wypelniacze. Każda krawędź leży między słowami z zapasem 30…200 ms od zostającego
słowa, dobranym z przerwy do sąsiada; przerwa krótsza niż 60 ms daje krawędź na jej środku i uwagę „ciasno”. Każda
decyzja ma id, rodzaj, słowa, czasy, tekst i powód.
projekt: klipy z segmentów i decyzje w `ciecia_tekstu`, więc w edytorze HQ widać te same wycięcia w tekście.
zloz: wyciszenie 30 ms na każdej krawędzi dźwięku, dźwięk cięty co do próbki, obraz co do klatki bez narastania
rozjazdu; wypisuje `ciecia` (chwile cięć w gotowym pliku) i zapisuje słowa w czasie gotowego filmu (napisy).
sprawdz: kod 1, gdy jest cięcie w słowie albo pyk; jump cut (ten sam kadr po obu stronach) to uwaga do przykrycia.
"""
from __future__ import annotations

import argparse
import json
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import wideo_lib as wl  # noqa: E402

ed = wl.ed
FADE = 0.03             # wyciszenie na każdej krawędzi dźwięku


def mmss(t: float) -> str:
    return f"{int(t // 60)}:{t % 60:05.2f}"


# ---------------------------------------------------------------- słowa i cisza

def wczytaj_slowa(plik: Path) -> list[list]:
    """[[start, koniec, tekst]] z {"words": [...]}, listy list albo listy {start, end, text} (montaz.py transkrypcja)."""
    d = json.loads(Path(plik).read_text(encoding="utf-8"))
    d = d.get("words") if isinstance(d, dict) else d
    out = []
    for w in d or []:
        if isinstance(w, dict):
            out.append([float(w["start"]), float(w["end"]), str(w["text"])])
        elif len(w) >= 3:
            out.append([float(w[0]), float(w[1]), str(w[2])])
    return out


def cisze(src: Path) -> list[list[float]]:
    """Cisze od ed.CISZA_SLOWA (ten sam pomiar co analiza mowy w edytorze HQ)."""
    return ed.parse_silences(wl.run(ed.cisze_cmd(src), quiet=False).stderr, wl.duration(src))


def mowa_nagrania(src: Path, od_nowa: bool) -> dict:
    """<nagranie>.mowa.json jak w edytorze HQ (Parakeet przez klipy.analiza_mowy), z granicami słów dociągniętymi
    do ciszy (v 2); plik v1 przechodzi na v2 bez ponownej transkrypcji."""
    import klipy
    d = klipy.analiza_mowy(src, od_nowa)
    if int(d.get("v") or 1) < 2:
        d = ed.mowa_v2(d, cisze(src))
        ed.speech_path(src).write_text(json.dumps(d, ensure_ascii=False), encoding="utf-8")
    return d


# ---------------------------------------------------------------- edl.json (plan i krawędzie: edytor.py, wspólne z HQ)

def usuniete(edl: dict) -> set[int]:
    segs = edl.get("segmenty") or ed.segmenty_ciec(float(edl["dlugosc"]), edl["slowa"], edl["decyzje"])
    return {i for i, w in enumerate(edl["slowa"]) if not any(a <= (w[0] + w[1]) / 2 < b for a, b in segs)}


def slowa_wyjscia(words: list[list], segs: list[list[float]]) -> list[list]:
    """Słowa w czasie gotowego filmu: wyjście = start słowa − początek kawałka + jego miejsce na osi."""
    out, T = [], 0.0
    for a, b in segs:
        for s, e, t in words:
            if a <= (s + e) / 2 < b:
                out.append([round(T + max(s, a) - a, 3), round(T + min(e, b) - a, 3), t])
        T += b - a
    return out


def pozycje_ciec(segs: list[list[float]]) -> list[float]:
    out, t = [], 0.0
    for a, b in segs[:-1]:
        t += b - a
        out.append(round(t, 3))
    return out


def przelicz(edl: dict) -> dict:
    """Segmenty i liczby z decyzji (po każdej zmianie)."""
    dur = float(edl["dlugosc"])
    segs = ed.segmenty_ciec(dur, edl["slowa"], edl["decyzje"])
    po = sum(b - a for a, b in segs)
    edl["segmenty"] = segs
    rodzaje: dict[str, int] = {}
    for d in edl["decyzje"]:
        if d.get("aktywna", True):
            rodzaje[d["rodzaj"]] = rodzaje.get(d["rodzaj"], 0) + 1
    edl["wynik"] = {"przed_s": round(dur, 2), "po_s": round(po, 2), "wyciete_s": round(dur - po, 2),
                    "ciec": max(0, len(segs) - 1), "decyzje": rodzaje,
                    "krawedzie_w_slowie": len(ed.w_slowie(edl["slowa"], segs, dur)),
                    "ciasno": sum(1 for d in edl["decyzje"] if d.get("aktywna", True) and d.get("uwaga"))}
    return edl


def nowy_edl(src: str, dur: float, fps: float, words: list[list], dec: list[dict], ustawienia: dict,
             cisze_: list | None = None) -> dict:
    return przelicz({"v": 1, "zrodlo": src, "dlugosc": round(dur, 3), "fps": fps, "ustawienia": ustawienia,
                     "slowa": words, "cisze": cisze_ or [], "decyzje": dec})


# ---------------------------------------------------------------- edycja przez tekst

def zakresy_slow(spec: str, n: int) -> list[tuple[int, int]]:
    out = []
    for part in spec.split(","):
        if not part.strip():
            continue
        a, _, b = part.partition("-")
        i, j = int(a), int(b or a)
        if not (0 <= i <= j < n):
            raise SystemExit(f"Zakres słów {part!r} poza 0…{n - 1}")
        out.append((i, j))
    return out


def usun_slowa(edl: dict, i: int, j: int, powod: str = "") -> dict:
    words, dur = edl["slowa"], float(edl["dlugosc"])
    d = ed.decyzja(words, dur, "reczne", i, j, powod or "usunięte w tekście")
    d["id"] = max([x["id"] for x in edl["decyzje"]] or [0]) + 1
    edl["decyzje"].append(d)
    return d


def przywroc_slowa(edl: dict, i: int, j: int) -> list[int]:
    """Słowa i..j wracają: decyzje, które je obejmują, wyłączone; ich części poza i..j wracają jako nowe decyzje.
    Cisza wycięta w środku przywróconego fragmentu też wraca."""
    words, dur = edl["slowa"], float(edl["dlugosc"])
    zmienione, nowe = [], []
    nast = max([x["id"] for x in edl["decyzje"]] or [0]) + 1
    for d in edl["decyzje"]:
        if not d.get("aktywna", True):
            continue
        if "slowa" in d:
            a, b = d["slowa"]
            if b < i or a > j:
                continue
            d["aktywna"] = False
            zmienione.append(d["id"])
            for x, y in ((a, i - 1), (j + 1, b)):
                if x <= y:
                    n = ed.decyzja(words, dur, d["rodzaj"], x, y, d["powod"])
                    n["id"], nast = nast, nast + 1
                    nowe.append(n)
        elif i <= d.get("po_slowie", -2) < j:
            d["aktywna"] = False
            zmienione.append(d["id"])
    edl["decyzje"].extend(nowe)
    return zmienione


def przywroc_decyzje(edl: dict, ids: list[int]) -> list[int]:
    out = []
    for d in edl["decyzje"]:
        if d["id"] in ids and d.get("aktywna", True):
            d["aktywna"] = False
            out.append(d["id"])
    return out


def tekst(edl: dict) -> str:
    """Transkrypt: linia na frazę z czasem źródła, słowa „N:słowo”, wycięte w [-#id … -], cisza ⟨#id cisza X s⟩."""
    words = edl["slowa"]
    wyc = usuniete(edl)
    akt = [d for d in edl["decyzje"] if d.get("aktywna", True)]
    po_ciszy = {d["po_slowie"]: d for d in akt if d["rodzaj"] == "cisza"}
    def id_slowa(i: int) -> str:
        d = next((d for d in akt if "slowa" in d and d["slowa"][0] <= i <= d["slowa"][1]), None)
        return f"#{d['id']} {d['rodzaj']} " if d else ""
    rows = []
    if -1 in po_ciszy:
        rows.append(f"⟨#{po_ciszy[-1]['id']} cisza {po_ciszy[-1]['sek']:.2f} s⟩")
    for f in ed.frazy(words):
        parts: list[str] = []
        grupa: list[str] = []
        gid = [""]

        def zamknij() -> None:
            if grupa:
                parts.append(f"[-{gid[0]}" + " ".join(grupa) + " -]")
                grupa.clear()
        for i in f:
            if i in wyc:
                g = id_slowa(i)
                if grupa and g != gid[0]:
                    zamknij()
                gid[0] = g
                grupa.append(f"{i}:{words[i][2]}")
            else:
                zamknij()
                parts.append(f"{i}:{words[i][2]}")
            if i in po_ciszy:
                zamknij()
                parts.append(f"⟨#{po_ciszy[i]['id']} cisza {po_ciszy[i]['sek']:.2f} s⟩")
        zamknij()
        rows.append(f"[{mmss(words[f[0]][0])}] " + " ".join(parts))
    w = edl["wynik"]
    rows.append(f"\n{len(words)} słów, wycięte {len(wyc)}; {w['przed_s']} s → {w['po_s']} s, cięć {w['ciec']}, "
                f"krawędzi w słowie {w['krawedzie_w_slowie']}")
    return "\n".join(rows) + "\n"


# ---------------------------------------------------------------- złożenie, projekt, kontrola

def zapisz(path: Path, edl: dict) -> None:
    wl.write_json(path, przelicz(edl))


def wczytaj(path: Path) -> dict:
    if not path.is_file():
        raise SystemExit(f"Brak pliku: {path}")
    return json.loads(path.read_text(encoding="utf-8"))


def zloz(edl: dict, out: Path) -> dict:
    src = Path(edl["zrodlo"])
    info = wl.probe(src)
    segs = edl["segmenty"]
    if not segs:
        raise SystemExit("Nic nie zostaje: wszystkie fragmenty wycięte.")
    dur, fps = float(edl["dlugosc"]), float((info.get("video") or {}).get("fps") or edl.get("fps") or 30)
    video, audio = bool(info.get("video")), bool(info.get("audio"))
    fc, labels, T = [], [], 0.0
    for i, (a, b) in enumerate(segs):
        if video:   # klatki liczone z osi dźwięku: obraz nie odjeżdża od dźwięku przy wielu cięciach
            f0, n = round(a * fps), round((T + b - a) * fps) - round(T * fps)
            fc.append(f"[0:v]trim=start_frame={f0}:end_frame={f0 + n},setpts=PTS-STARTPTS[v{i}]")
            labels.append(f"[v{i}]")
        if audio:
            fade = ([f"afade=t=in:d={FADE}"] if a > 0.001 else []) + \
                   ([f"afade=t=out:st={max(0.0, b - a - FADE):.4f}:d={FADE}"] if b < dur - 0.001 else [])
            fc.append(",".join([f"[0:a]atrim=start={a:.4f}:end={b:.4f}", "asetpts=PTS-STARTPTS", *fade]) + f"[a{i}]")
            labels.append(f"[a{i}]")
        T += b - a
    fc.append("".join(labels) + f"concat=n={len(segs)}:v={int(video)}:a={int(audio)}"
              + ("[vc]" if video else "") + ("[a]" if audio else ""))
    maps, kod = [], wl.ed.koder_wideo(19)
    if video:
        fc.append(f"[vc]{kod.obraz(wl.z_sdr(wl.sdr(src), wl.TV_RANGE))}[v]")
        maps += ["-map", "[v]"]
    if audio:
        maps += ["-map", "[a]"]
    out.parent.mkdir(parents=True, exist_ok=True)
    wl.run(["ffmpeg", "-y", "-threads", "2", *(kod.wejscie if video else []), "-i", str(src),
            "-filter_complex", ";".join(fc), *maps, *(kod.wyjscie if video else []),
            "-c:a", "aac", "-b:a", "192k", "-ar", "48000", "-movflags", "+faststart", str(out)])
    slowa = slowa_wyjscia(edl["slowa"], segs)
    ciecia = pozycje_ciec(segs)
    dl = round(T, 3)
    wl.write_json(out.with_name(f"{out.stem}.slowa.json"), [{"start": a, "end": b, "text": t} for a, b, t in slowa])
    przerwy = [[slowa[i][1], slowa[i + 1][0]] for i in range(len(slowa) - 1)
               if slowa[i + 1][0] - slowa[i][1] > ed.SILENCE_MIN]
    ed.speech_path(out).write_text(json.dumps(ed.speech_data(slowa, przerwy, dl), ensure_ascii=False), encoding="utf-8")
    edl["wyjscie"] = {"plik": out.resolve().as_posix(), "sek": dl, "segmenty": segs, "ciecia": ciecia}
    return {"plik": out.as_posix(), "sek": round(wl.duration(out), 2), "ciecia": ciecia,
            "slowa_json": out.with_name(f"{out.stem}.slowa.json").as_posix(), "mowa_json": ed.speech_path(out).as_posix(),
            **{k: edl["wynik"][k] for k in ("przed_s", "po_s", "wyciete_s", "ciec")}}


def projekt_z_edl(edl: dict, info: dict) -> dict:
    """Projekt edytora HQ: każdy kawałek źródła jako klip na osi (jak rolki w klipy.py), bez napisów i audio, oraz
    decyzje z edl.json w `ciecia_tekstu` (z polem `src`): zakładka „Mowa” edytora pokazuje te wycięcia w tekście
    i cofa je dotknięciem."""
    import projekt as pr
    w, h = ed.kadr_eksportu(pr.even(info.get("w") or 1920), pr.even(info.get("h") or 1080))
    fps = info.get("fps") or edl.get("fps") or 30
    src = str(edl["zrodlo"])
    clips = [{"id": pr.new_id("c"), "src": src, "kind": "video", "in": a, "out": b, "speed": 1,
              "volume": 1, "muted": False, "fit": "contain"} for a, b in edl["segmenty"]]
    return {"version": 1, "format": "orig", "canvas": {"w": w, "h": h, "fps": min(pr.FPS, key=lambda f: abs(f - fps))},
            "clips": clips, "texts": [], "audio": [], "ciecie": {"edl": edl.get("plik", "")},
            "ciecia_tekstu": [{**d, "src": src} for d in edl["decyzje"]]}


def sprawdz(edl: dict, film: Path) -> dict:
    import krytyka as kr
    w = edl.get("wyjscie") or {}
    segs = w.get("segmenty") or edl["segmenty"]
    ciecia = pozycje_ciec(segs)
    fps = kr.eval_fps(film)
    a = kr.pcm(film)
    dur = float(edl["dlugosc"])
    wyniki = []
    for nr, t in enumerate(ciecia):
        c = {"nr": nr + 1, "t": t, "zrodlo": [segs[nr][1], segs[nr + 1][0]], "problemy": [], "uwagi": []}
        for x in ed.w_slowie(edl["slowa"], [[segs[nr][0], segs[nr][1]], [segs[nr + 1][0], segs[nr + 1][1]]], dur):
            if x["krawedz"] in c["zrodlo"]:
                c["problemy"].append(f"cięcie w słowie „{x['slowo']}” ({x['zrodlo'][0]:.2f}–{x['zrodlo'][1]:.2f} s źródła)")
        if len(a):
            c["dzwiek"] = kr.trzask(a, t)
            c["db_przed"], c["db_po"] = kr.db(a, t - 0.13, t - FADE), kr.db(a, t + FADE, t + 0.13)
            c["skok_db"] = round(c["db_po"] - c["db_przed"], 1)
            if c["dzwiek"]["trzask"]:
                c["problemy"].append(f"pyk: skok fali {c['dzwiek']['skok']} = {c['dzwiek']['krotnosc']}× zwykłego")
            if abs(c["skok_db"]) >= 20 and max(c["db_przed"], c["db_po"]) > -30:
                c["uwagi"].append(f"skok głośności {c['skok_db']} dB: posłuchaj, czy cięcie nie urywa dźwięku")
        F = round(t * fps)
        k0, k1, k2 = (kr.klatka(film, x / fps - 0.001) for x in (F - 2, F - 1, F))
        if k0 and k1 and k2:
            skok, tlo = kr.roznica(k1, k2), kr.roznica(k0, k1)
            c["skok_obrazu"], c["tlo_obrazu"] = skok, tlo
            if kr.PRZESKOK[0] <= skok < kr.PRZESKOK[1] and skok >= 2.5 * max(tlo, 0.5):
                c["uwagi"].append(f"jump cut: ten sam kadr z przeskokiem (różnica {skok}, tło {tlo}): przykryj "
                                  "zbliżeniem (projekt.py kadr <id> --wypelnij --zoom 1.15) albo przebitką")
        wyniki.append(c)
    podejrzane = [c for c in wyniki if c["problemy"] or c["uwagi"]]
    return {"film": film.as_posix(), "ciec": len(ciecia),
            "w_slowie": sum(1 for c in wyniki for p in c["problemy"] if p.startswith("cięcie w słowie")),
            "pykniecia": sum(1 for c in wyniki for p in c["problemy"] if p.startswith("pyk")),
            "jump_cut": sum(1 for c in wyniki for u in c["uwagi"] if u.startswith("jump cut")),
            "najwiekszy_skok_fali": max([c.get("dzwiek", {}).get("krotnosc", 0.0) for c in wyniki] or [0.0]),
            "podejrzane": podejrzane, "ciecia": wyniki,
            "ok": not any(c["problemy"] for c in wyniki),
            "obejrzyj": f"krytyka.py ciecia {film.as_posix()} --czasy {','.join(str(x) for x in ciecia)}"}


# ---------------------------------------------------------------- polecenia

def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    p = sub.add_parser("plan", help="lista decyzji cięcia z transkrypcji słowo po słowie")
    p.add_argument("plik")
    p.add_argument("-o", required=True, help="edl.json")
    p.add_argument("--slowa", help="gotowe słowa z czasem (JSON) zamiast transkrypcji")
    p.add_argument("--cisza", type=float, default=ed.CISZA, help="wycinaj ciszę dłuższą niż tyle s")
    p.add_argument("--wypelniacze", action="store_true", help="wycinaj „yyy”, „eee”, „mmm”")
    p.add_argument("--bez-dubli", action="store_true", help="nie szukaj dubli")
    p.add_argument("--od-nowa", action="store_true", help="transkrypcja od nowa (bez <nagranie>.mowa.json)")
    t = sub.add_parser("tekst")
    t.add_argument("edl")
    t.add_argument("-o", default=None)
    u = sub.add_parser("usun")
    u.add_argument("edl")
    u.add_argument("--slowa", required=True, help="numery słów z `tekst`, np. 120-134,140")
    u.add_argument("--powod", default="")
    r = sub.add_parser("przywroc")
    r.add_argument("edl")
    g = r.add_mutually_exclusive_group(required=True)
    g.add_argument("--slowa")
    g.add_argument("--decyzja", help="id decyzji, np. 2,5")
    z = sub.add_parser("zloz")
    z.add_argument("edl")
    z.add_argument("-o", required=True)
    j = sub.add_parser("projekt")
    j.add_argument("edl")
    j.add_argument("--film", default=None, help="film, obok którego leży projekt (domyślnie wynik `zloz`)")
    j.add_argument("--nadpisz", action="store_true", help="nadpisz projekt, który nie powstał z edl")
    s = sub.add_parser("sprawdz")
    s.add_argument("edl")
    s.add_argument("--film", default=None)
    a = ap.parse_args(argv)
    t0 = time.monotonic()

    def wypisz(d: dict) -> None:
        print(json.dumps({**d, "czas_s": round(time.monotonic() - t0, 2)}, ensure_ascii=False))

    try:
        if a.cmd == "plan":
            src = Path(a.plik)
            if not src.is_file():
                raise SystemExit(f"Brak pliku: {src}")
            wl.need("ffmpeg")
            info = wl.probe(src)
            if a.slowa:
                mowa = ed.speech_data(wczytaj_slowa(Path(a.slowa)), [], info["duration"],
                                      cisze(src) if info.get("audio") else [])
            else:
                mowa = mowa_nagrania(src, a.od_nowa)
            words, dur = mowa["words"], float(mowa.get("duration") or info["duration"])
            if not words:
                raise SystemExit("Brak słów: nagranie bez mowy albo transkrypcja pusta.")
            dec = ed.plan_decyzji(words, dur, a.cisza, not a.bez_dubli, a.wypelniacze)
            ust = {"cisza": a.cisza, "prog_db": ed.SILENCE_DB, "zapas": [ed.ZAPAS_MIN, ed.ZAPAS_MAX], "fade": FADE,
                   "duble": not a.bez_dubli, "wypelniacze": a.wypelniacze}
            edl = nowy_edl(src.resolve().as_posix(), dur, (info.get("video") or {}).get("fps") or 0, words, dec, ust,
                           mowa.get("silences"))
            out = Path(a.o)
            edl["plik"] = out.resolve().as_posix()
            zapisz(out, edl)
            wypisz({"edl": out.as_posix(), "slowa": len(words), **edl["wynik"]})
            return 0
        path = Path(a.edl)
        edl = wczytaj(path)
        if a.cmd == "tekst":
            txt = tekst(przelicz(edl))
            if a.o:
                Path(a.o).write_text(txt, encoding="utf-8")
            print(txt, end="")
        elif a.cmd == "usun":
            nowe = [usun_slowa(edl, i, j, a.powod)["id"] for i, j in zakresy_slow(a.slowa, len(edl["slowa"]))]
            zapisz(path, edl)
            wypisz({"dodane": nowe, **edl["wynik"]})
        elif a.cmd == "przywroc":
            if a.slowa:
                zm = [x for i, j in zakresy_slow(a.slowa, len(edl["slowa"])) for x in przywroc_slowa(edl, i, j)]
            else:
                zm = przywroc_decyzje(edl, [int(x) for x in a.decyzja.split(",") if x.strip()])
            zapisz(path, edl)
            wypisz({"wylaczone": zm, **edl["wynik"]})
        elif a.cmd == "zloz":
            wl.need("ffmpeg")
            wynik = zloz(przelicz(edl), Path(a.o))
            zapisz(path, edl)
            wypisz(wynik)
        elif a.cmd == "projekt":
            film = Path(a.film or (edl.get("wyjscie") or {}).get("plik") or "")
            if not a.film and not (edl.get("wyjscie") or {}).get("plik"):
                raise SystemExit("Podaj --film (albo najpierw `zloz`): projekt leży obok filmu, nie obok nagrania.")
            pp = ed.project_path(film)
            if pp.is_file() and not a.nadpisz and "ciecie" not in json.loads(pp.read_text(encoding="utf-8")):
                raise SystemExit(f"{pp} nie powstał z edl (zmiany w edytorze): --nadpisz, jeśli na pewno")
            import projekt as pr
            proj = projekt_z_edl(przelicz(edl), ed.probe(Path(edl["zrodlo"])))
            pr.save(film, proj)
            wypisz({"projekt": pp.as_posix(), "klipy": len(proj["clips"]), "sek": round(pr.total(proj), 2)})
        else:
            film = Path(a.film or (edl.get("wyjscie") or {}).get("plik") or "")
            if not film.is_file():
                raise SystemExit("Podaj --film albo najpierw `zloz`.")
            wynik = sprawdz(edl, film)
            wypisz(wynik)
            return 0 if wynik["ok"] else 1
        return 0
    except wl.FFError as exc:
        print(f"✗ {exc}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
