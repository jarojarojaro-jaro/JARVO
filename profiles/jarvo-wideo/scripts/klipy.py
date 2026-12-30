#!/usr/bin/env python3
"""Clipmaker: długie nagranie → krótkie rolki (9:16 domyślnie, 16:9 na życzenie) jako projekty edytora HQ + MP4.

    klipy.py przygotuj <nagranie> [-o out/wideo/klipy] [--od-nowa]
    klipy.py sprawdz <plan.json>
    klipy.py zbuduj <plan.json> [-o out/wideo/klipy] [--bez-renderu] [--tylko SLUG] [--nadpisz] [--glos auto|lekki|sredni|mocny|brak]

przygotuj (0 tokenów): mowa (Parakeet: słowa z czasem, pauzy, wtrącenia) do <nagranie>.mowa.json — tego samego
pliku używa zakładka „Mowa” w edytorze HQ; cięcia ujęć; arkusze klatek z czasem (do vision_analyze: gdzie jest
mówca); transkrypcja.txt ze zdaniami i czasami, podzielona na okna ~90 s (to czytasz według master promptu,
każde okno dostaje ocenę) i analiza.json.

sprawdz: plan.json przed budową (czasy w źródle, długości, hook, kadr, oceny, granice w słowach, wspólny materiał
rolek, pokrycie nagrania). Błędy = kod 1, uwagi nie blokują.

zbuduj: każda rolka → <out>/klip-N-<slug>.edycja.json (projekt edytora: segmenty ze źródła z granicą dosuniętą
ze środka słowa do przerwy obok, wycięte pauzy i wtrącenia, kadr na twarzy mówcy, gdy plan nie podaje fx/fy
(twarze.py, YuNet: śledzenie z bezwładnością, nowe ujęcie przy zmianie twarzy albo dużym przesunięciu; kilka osób
w kadrze → kadr na tej, która mówi, z ruchu ust w czasie mowy),
zbliżenia na akcentach mowy, pierwsza klatka bez mrugnięcia, czysty głos z poziomem dobranym do tła nagrania
(--glos, edytor.glos_filter), głośność klipów do −14 LUFS z pomiaru źródła po czyszczeniu, napisy karaoke ze słów, tytuł-hook)
i render tym samym
silnikiem co „Eksportuj” → <out>/klip-N-<slug>.mp4 i okładka klip-N-<slug>-okladka.jpg (duża, ostra twarz do kamery,
oczy otwarte), na końcu KLIPY.md (z --tylko też z opisami pozostałych rolek, z ich projektów). Człowiek otwiera
rolkę w HQ („✎ Edytuj”) i poprawia wszystko; eksport z edytora robi nową wersję obok.

plan.json: patrz skill clipmaker (references/plan.md). Czas w sekundach ŹRÓDŁA.
"""

from __future__ import annotations

import argparse
import json
import math
import os
import re
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import projekt as pr  # noqa: E402  (silnik edytora: pr.ed)

ed = pr.ed
FORMATY = {"9:16": (1080, 1920), "16:9": (1920, 1080)}
FPS = 30
ODDECH = 0.12            # tyle ciszy zostaje po wycięciu pauzy (jak w edytorze)
PRZED, PO = 0.08, 0.25   # zapas przed pierwszym i po ostatnim słowie segmentu
LEAD, TAIL = 0.35, 0.45  # granica dosunięta ze słowa: najwyżej tyle ciszy przed / po słowie (połowa przerwy; za openshorts)
OKNO = 90.0              # okno transkrypcji do oceny 0–100: długie nagranie przeczytane i ocenione równo, nie tylko początek
WSPOLNE = 0.2            # dwie rolki dzielą więcej materiału źródła niż tyle krótszej z nich → uwaga
KADR_Y = 0.38            # środek twarzy na tej wysokości kadru (oczy mniej więcej na 1/3)
ZMIANA = 3               # tyle próbek z rzędu (≈ 1,5 s), zanim kadr przejdzie na inną twarz albo w nowe miejsce
BONUS = 3.0              # twarz w kadrze liczy się ×3 przy wyborze (za openshorts: kadr nie skacze między twarzami)
ODEJSCIE = 0.35          # twarz odeszła od ustawienia kadru o tyle szerokości kadru → nowe ustawienie
LUFS, SZCZYT = -14.0, -1.5   # głośność rolki i najwyższy szczyt (jak montaz.py glosnosc i qa_wideo.py)
OKNO_MOWY = 0.5          # kto mówi: decyzja co pół sekundy
PRZEWAGA = 0.15          # mówiący wygrywa okno, gdy jego ruch ust (po normalizacji) jest wyższy o tyle od drugiego
KILKA = 0.3              # segment z kilkoma osobami: ≥ 2 wyraźne twarze w tylu próbkach
PUNCH = 1.12             # zbliżenie (punch-in): ×1,12 to widać, a głowa w kadrze na twarz jeszcze się mieści
AKCENT_ODSTEP = 18.0     # zbliżenia na akcentach co najmniej tyle sekund osi od siebie (openshorts punch_in: 18 s
AKCENT_NA_MIN = 3        # i najwyżej ~3 na minutę; częściej to drganie, nie akcent)
AKCENT_Z = 1.0           # akcent: słowo głośniej niż zwykle u mówcy (odchylenia od mediany, jak w typografii)
AKCENT_WYNIK = 2.5       # i ważne treścią (waga słowa z typografii: liczba, wykrzyknik, długie, koniec zdania)
TRZYMAJ = (1.3, 3.5)     # zbliżenie trwa tyle i wraca na cięciu albo w przerwie między słowami
OCZY = 0.75              # oczy otwarte: kontrast okolic oczu ≥ tyle typowego w rolce (mrugnięcie to mniej)
OSTRA = 0.5              # twarz ostra: wariancja laplasjanu ≥ tyle typowej w rolce
POCZATEK = 0.25          # pierwsza klatka może wejść najwyżej tyle sekund w ciszę przed pierwszym słowem
MRUGNIECIE = "oczy zamknięte (mrugnięcie)"
HL = pr.KARAOKE_HL
ZLE_STARTY = ("no i", "i ", "a ", "tak jak mówiłem", "wracając do", "jak mówiłem", "więc", "no więc", "no to",
              "ale ", "bo ", "czyli", "and ", "so ", "but ", "like i said", "anyway")
STYL = {"napisy": "karaoke", "hl": HL, "tytul": True, "tytul_s": 3.0, "tnij_pauzy": 0.6, "bez_wtracen": True,
        "punch": True, "kadr_auto": True, "muzyka": None, "muzyka_glosnosc": 0.12}


def mmss(s: float) -> str:
    s = max(0.0, s)
    return f"{int(s // 60):02d}:{s % 60:04.1f}"


# ---------------------------------------------------------------- przygotuj

def analiza_mowy(src: Path, od_nowa: bool) -> dict:
    """<nagranie>.mowa.json jak w edytorze HQ: pauzy (silencedetect) + słowa (jarvo-stt --json --wyrownaj: w polskiej
    mowie czasy słów z wyrównania CTC)."""
    sp = ed.speech_path(src)
    if sp.is_file() and not od_nowa:
        d = json.loads(sp.read_text(encoding="utf-8"))
        if d.get("words"):
            return d
    info = ed.probe(src)
    r = subprocess.run(["ffmpeg", "-nostdin", "-hide_banner", "-i", str(src), "-vn", "-af",
                        f"silencedetect=noise={ed.SILENCE_DB}dB:d={ed.SILENCE_MIN}", "-f", "null", "-"],
                       capture_output=True, text=True, encoding="utf-8", errors="replace")
    if r.returncode:
        raise SystemExit(f"ffmpeg nie przeanalizował dźwięku: {r.stderr.strip()[-300:]}")
    silences = ed.parse_silences(r.stderr, info.get("duration"))
    stt = ed.stt_bin()
    if not stt:
        raise SystemExit("brak jarvo-stt (rozpoznawanie mowy): bez słów nie wybierzesz fragmentów")
    with tempfile.TemporaryDirectory() as t:
        out = Path(t) / "slowa.json"
        r = subprocess.run([stt, str(src), "--json", str(out), "--wyrownaj"], capture_output=True, text=True,
                           encoding="utf-8", errors="replace")
        if r.returncode or not out.is_file():
            raise SystemExit(f"jarvo-stt: {r.stderr.strip()[-300:]}")
        words = json.loads(out.read_text(encoding="utf-8")).get("words") or []
    d = ed.speech_data(words, silences, info.get("duration"))
    sp.write_text(json.dumps(d, ensure_ascii=False), encoding="utf-8")
    if d["lines"]:
        ed.auto_srt_path(src).write_text(ed.to_srt(d["lines"]), encoding="utf-8")
    return d


def sceny(src: Path, prog: float = 0.35) -> list[float]:
    """Cięcia ujęć (zmniejszony obraz: szybko także dla godzinnego nagrania)."""
    r = subprocess.run(["ffmpeg", "-nostdin", "-hide_banner", "-i", str(src), "-an", "-vf",
                        f"scale=320:-2,select='gt(scene,{prog})',showinfo", "-f", "null", "-"], capture_output=True, text=True,
                       encoding="utf-8", errors="replace")
    return [round(float(t), 2) for t in re.findall(r"pts_time:([\d.]+)", r.stderr)]


def arkusze(src: Path, dur: float, out: Path, na_arkusz: int = 24, kolumny: int = 6) -> list[dict]:
    """Klatki co `co` s (najwyżej ~72 na całe nagranie) z czasem w rogu: gdzie mówca, ile osób, plansze."""
    co = max(5.0, dur / 72)
    n = max(1, int(dur / co))
    out.mkdir(parents=True, exist_ok=True)
    import wideo_lib as wl                     # noqa: PLC0415  (krój do drawtext poza Linuksem)
    sdr = ed.probe(src).get("sdr", "")         # nagranie HDR z telefonu: klatki po przeliczeniu, jak w rolce
    wynik = []
    for k, first in enumerate(range(0, n, na_arkusz)):
        cnt = min(na_arkusz, n - first)
        dest = out / f"arkusz-{k + 1}.jpg"
        t0 = first * co
        base = f"fps=1/{co:.3f},scale=320:-2{',' + sdr if sdr else ''}"
        label = (f",drawtext=text='%{{pts\\:hms\\:{t0:.3f}}}'{wl.drawtext_kroj()}:x=4:y=4:fontsize=16:fontcolor=white:"
                 "box=1:boxcolor=black@0.7:boxborderw=3")
        tile = f",tile={kolumny}x{(cnt + kolumny - 1) // kolumny}:padding=4:color=0x0B0D12"
        cmd = ["ffmpeg", "-nostdin", "-loglevel", "error", "-y", "-ss", f"{t0:.3f}", "-t", f"{cnt * co:.3f}", "-i", str(src)]
        r = subprocess.run(cmd + ["-vf", base + label + tile, "-frames:v", "1", "-q:v", "3", str(dest)], capture_output=True)
        if r.returncode:   # bez fontu do drawtext: arkusz bez czasu (kolejność × co od t0)
            subprocess.run(cmd + ["-vf", base + tile, "-frames:v", "1", "-q:v", "3", str(dest)], check=True, capture_output=True)
        wynik.append({"plik": dest.as_posix(), "od": round(t0, 1), "do": round(t0 + cnt * co, 1), "co_s": round(co, 1)})
    return wynik


def zdania(words: list, max_gap: float = 1.0, max_dur: float = 25.0) -> list[dict]:
    """Słowa → zdania z czasem źródła (do czytania i wyboru fragmentów). Wtrącenia zostają, oznaczone „(yyy)”."""
    out, cur = [], []

    def flush():
        if cur:
            out.append({"od": cur[0][0], "do": cur[-1][1], "tekst": " ".join(w[2] for w in cur)})
            cur.clear()
    for w in words:
        a, b, t = float(w[0]), float(w[1]), str(w[2])
        if cur and (a - cur[-1][1] > max_gap or b - cur[0][0] > max_dur):
            flush()
        cur.append((a, b, "(yyy)" if ed.is_filler(t) else t))
        if t.endswith((".", "!", "?", "…")):
            flush()
    flush()
    return out


def okna(zd: list[dict], dl: float = OKNO) -> list[dict]:
    """Zdania → okna ~`dl` s (granica zawsze między zdaniami). Każde okno agent ocenia 0–100, zanim wybierze rolki."""
    out: list[dict] = []
    for z in zd:
        if not out or z["od"] - out[-1]["od"] >= dl:
            out.append({"n": len(out) + 1, "od": z["od"], "do": z["do"], "zdan": 0})
        out[-1]["do"] = z["do"]
        out[-1]["zdan"] += 1
    return out


def cmd_przygotuj(a) -> int:
    src = Path(a.nagranie).resolve()
    if not src.is_file():
        raise SystemExit(f"nie ma pliku: {src}")
    out = Path(a.out)
    out.mkdir(parents=True, exist_ok=True)
    info = ed.probe(src)
    dur = info.get("duration") or 0.0
    print(f"▶ mowa (Parakeet, ~1–2 min na 10 min nagrania): {src.name}, {mmss(dur)}", flush=True)
    d = analiza_mowy(src, a.od_nowa)
    print("▶ cięcia ujęć i arkusze klatek", flush=True)
    cuts = sceny(src)
    sheets = arkusze(src, dur, out / "klatki") if info.get("video") else []
    zd = zdania(d["words"])
    pauzy = [s for s in d.get("silences") or [] if s[1] - s[0] >= 1.5]
    ok = okna(zd)
    lines = [f"# Transkrypcja: {src.name} · {mmss(dur)} · {len(d['words'])} słów · {len(cuts)} cięć ujęć · {len(ok)} okien",
             "# [od–do w ŹRÓDLE] zdanie; (yyy) = wtrącenie; (pauza N s) = cisza ≥ 1,5 s",
             "# ## Okno N: ~90 s; każde oceniasz 0–100 w KANDYDACI.md (master prompt, krok 1)", ""]
    pi, starty = 0, {o["od"]: o for o in ok}
    for z in zd:
        while pi < len(pauzy) and pauzy[pi][0] < z["od"]:
            lines.append(f"      (pauza {pauzy[pi][1] - pauzy[pi][0]:.1f} s)")
            pi += 1
        if z["od"] in starty:
            o = starty.pop(z["od"])
            lines += ([""] if o["n"] > 1 else []) + [f"## Okno {o['n']} [{mmss(o['od'])}–{mmss(o['do'])}]"]
        lines.append(f"[{mmss(z['od'])}–{mmss(z['do'])}] {z['tekst']}")
    (out / "transkrypcja.txt").write_text("\n".join(lines) + "\n", encoding="utf-8")
    res = {"zrodlo": src.as_posix(), "sek": round(dur, 2), "w": info.get("w"), "h": info.get("h"), "fps": info.get("fps"),
           "slowa": len(d["words"]), "zdania": len(zd), "okna": ok, "ciecia_ujec": cuts, "arkusze": sheets,
           "mowa": ed.speech_path(src).as_posix(), "transkrypcja": (out / "transkrypcja.txt").as_posix()}
    (out / "analiza.json").write_text(json.dumps(res, ensure_ascii=False, indent=1), encoding="utf-8")
    print(f"✓ {out / 'transkrypcja.txt'} ({len(zd)} zdań, {len(ok)} okien) · {len(sheets)} arkuszy klatek · {out / 'analiza.json'}")
    print("Dalej: master prompt (skill clipmaker) → plan.json → klipy.py sprawdz → klipy.py zbuduj")
    return 0


# ---------------------------------------------------------------- plan: odczyt i sprawdzenie

def wczytaj_plan_dict(plan: dict) -> dict:
    """Plan z domyślnym stylem rolki (to, czego plan nie podaje, bierzemy z STYL)."""
    return {**plan, "styl": {**STYL, **(plan.get("styl") or {})}}


def wczytaj_plan(path: Path) -> dict:
    try:
        plan = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError) as exc:
        raise SystemExit(f"plan.json nie czyta się: {exc}")
    return wczytaj_plan_dict(plan)


def slowa_zrodla(src: Path) -> list:
    sp = ed.speech_path(src)
    if not sp.is_file():
        raise SystemExit(f"brak {sp.name}: najpierw klipy.py przygotuj {src}")
    return json.loads(sp.read_text(encoding="utf-8")).get("words") or []


def _tokeny(tekst: str) -> set[str]:
    return {w for w in re.findall(r"\w+", tekst.lower()) if len(w) > 2}


def powtarza_mowe(tytul: str, words: list, od: float, okno: float = 4.0) -> bool:
    """Tytuł-hook, który mówi to samo co pierwsze sekundy mowy, marnuje warstwę tekstu (≥ 60% słów wspólnych)."""
    tt = _tokeny(tytul)
    mowa = _tokeny(" ".join(str(w[2]) for w in words if od - 0.05 <= w[0] < od + okno))
    return len(tt) >= 2 and len(tt & mowa) / len(tt) >= 0.6


def dosun(t: float, words: list, koniec: bool, dur: float | None = None) -> float:
    """Granica w środku słowa → przerwa obok (ASR myli się o dziesiątki ms, model przy liczeniu czasów bardziej).
    Słowo zostaje w segmencie, gdy jest w nim jego środek (jak w `fragmenty`); zapas ciszy to połowa przerwy,
    najwyżej LEAD przed słowem i TAIL po nim. Granica w ciszy (albo dalej niż 1,5 s od przerwy) zostaje."""
    i = next((i for i, w in enumerate(words) if float(w[0]) + 0.01 < t < float(w[1]) - 0.01), None)
    if i is None:
        return t
    mid = (float(words[i][0]) + float(words[i][1])) / 2
    if not koniec:
        j = i if mid >= t else i + 1
        if j >= len(words):
            return t
        s = float(words[j][0])
        przerwa = s - (float(words[j - 1][1]) if j else 0.0)
        nowy = s - min(LEAD, max(0.0, przerwa) / 2)
    else:
        j = i if mid < t else i - 1
        if j < 0:
            return t
        e = float(words[j][1])
        przerwa = (float(words[j + 1][0]) if j + 1 < len(words) else (dur or e + 2 * TAIL)) - e
        nowy = e + min(TAIL, max(0.0, przerwa) / 2)
    if abs(nowy - t) > 1.5:
        return t
    return round(min(max(nowy, 0.0), dur or nowy), 3)


def granice(od: float, do: float, words: list, dur: float | None = None) -> tuple[float, float]:
    """Segment planu → segment z granicami w przerwach; dosunięcie, które zjadłoby segment, nie wchodzi."""
    a, b = dosun(od, words, False, dur), dosun(do, words, True, dur)
    return (a, b) if b - a >= 0.3 else (od, do)


def _wspolne(a: list[tuple[float, float]], b: list[tuple[float, float]]) -> float:
    return sum(max(0.0, min(y1, y2) - max(x1, x2)) for x1, y1 in a for x2, y2 in b)


def sprawdz_plan(plan: dict) -> tuple[list[str], list[str], dict]:
    bledy, uwagi = [], []
    src = Path(str(plan.get("zrodlo") or ""))
    if not src.is_file():
        return [f"nie ma źródła: {src}"], [], {}
    info = ed.probe(src)
    dur = info.get("duration") or 0.0
    words = slowa_zrodla(src)
    rolki = plan.get("rolki") or []
    if (plan.get("styl") or {}).get("napisy") not in ("karaoke", "zwykle", None):
        bledy.append("styl.napisy: karaoke, zwykle albo null")
    if (plan.get("styl") or {}).get("punch", True) not in (True, False, None, "akcenty", "ciecia"):
        bledy.append("styl.punch: true (zbliżenia na akcentach), \"ciecia\" (co drugie ujęcie po cięciu) albo false")
    if not 1 <= len(rolki) <= 12:
        bledy.append(f"rolek: {len(rolki)} (dozwolone 1–12)")
    slugi, czasy = set(), []
    for n, r in enumerate(rolki, 1):
        tag = f"rolka {n} ({r.get('slug')})"
        slug = str(r.get("slug") or "")
        if not re.fullmatch(r"[a-z0-9][a-z0-9-]{0,39}", slug):
            bledy.append(f"{tag}: slug tylko a-z, 0-9 i „-”, do 40 znaków")
        if slug in slugi:
            bledy.append(f"{tag}: slug się powtarza")
        slugi.add(slug)
        fmt = r.get("format") or plan.get("format") or "9:16"
        if fmt not in FORMATY:
            bledy.append(f"{tag}: format {fmt!r} (dozwolone: {', '.join(FORMATY)})")
        segs = r.get("segmenty") or []
        if not 1 <= len(segs) <= 3:
            bledy.append(f"{tag}: segmentów {len(segs)} (dozwolone 1–3)")
        suma, prev, cz = 0.0, -1.0, []
        for s in segs:
            od, do = float(s.get("od", -1)), float(s.get("do", -1))
            if not 0 <= od < do <= dur + 0.05:
                bledy.append(f"{tag}: segment {od}–{do} poza nagraniem (0–{dur:.1f} s) albo od ≥ do")
                continue
            if od < prev:
                uwagi.append(f"{tag}: segmenty nie idą po kolei w źródle: upewnij się, że sens się nie zmienia")
            prev = do
            suma += do - od
            cz.append((od, do))
            for k in ("fx", "fy"):
                if k in s and not 0 <= float(s[k]) <= 1:
                    bledy.append(f"{tag}: {k}={s[k]} (0–1)")
            if "zoom" in s and not 1 <= float(s["zoom"]) <= 3:
                bledy.append(f"{tag}: zoom={s['zoom']} (1–3)")
            for t, gdzie in ((od, "początek"), (do, "koniec")):
                w = next((w for w in words if w[0] + 0.05 < t < w[1] - 0.05), None)
                if w:
                    nowy = dosun(t, words, gdzie == "koniec", dur)
                    dalej = (f": zbuduj dosunie granicę do przerwy, {nowy:.2f} s" if nowy != t
                             else ": przesuń granicę do przerwy między słowami")
                    uwagi.append(f"{tag}: {gdzie} {t:.2f} s tnie słowo „{w[2]}” ({w[0]:.2f}–{w[1]:.2f}){dalej}")
        czasy.append((n, cz))
        if segs and not bledy:
            if not 8 <= suma <= 90:
                bledy.append(f"{tag}: długość {suma:.1f} s (dozwolone 8–90, najlepiej 20–60)")
            elif not 20 <= suma <= 60:
                uwagi.append(f"{tag}: długość {suma:.1f} s poza 20–60 s")
            s0 = segs[0]
            start = " ".join(str(w[2]) for w in words if float(s0["od"]) - 0.05 <= w[0] < float(s0["do"]))[:40].lower()
            if start.startswith(ZLE_STARTY):
                uwagi.append(f"{tag}: zaczyna się od „{start[:20]}…”: hook powinien być pierwszym zdaniem")
        tytul = str(r.get("tytul") or "")
        if segs and not bledy and tytul and powtarza_mowe(tytul, words, float(segs[0]["od"])):
            uwagi.append(f"{tag}: tytuł powtarza pierwsze zdanie mówione: tekst na ekranie ma dokładać stawkę "
                         "albo wywołać odbiorcę (skill hooki)")
        if len(tytul) > 60:
            bledy.append(f"{tag}: tytuł ma {len(tytul)} znaków (do 60)")
        elif len(tytul.split()) > 7:
            uwagi.append(f"{tag}: tytuł ma {len(tytul.split())} słów (na ekran najlepiej ≤ 6)")
        oc = r.get("oceny") or {}
        if oc:
            sr = sum(float(v) for v in oc.values()) / len(oc)
            if sr < 7 or float(oc.get("hook", 10)) < 7:
                uwagi.append(f"{tag}: oceny poniżej progu (średnia {sr:.1f}, hook {oc.get('hook')}): master prompt mówi ≥ 7")
    # wspólny materiał: dwie rolki z tego samego fragmentu to jedna rolka dwa razy (chyba że świadome wersje A/B)
    for i, (na, a) in enumerate(czasy):
        for nb, b in czasy[i + 1:]:
            krotsza = min(sum(y - x for x, y in a), sum(y - x for x, y in b))
            if a and b and krotsza > 0 and (w := _wspolne(a, b) / krotsza) > WSPOLNE:
                uwagi.append(f"rolki {na} i {nb} dzielą {w:.0%} materiału źródła (master prompt: najwyżej ~20%): "
                             "zostaw mocniejszą albo napisz w KANDYDACI.md, że to wersje A/B")
    # pokrycie: długie nagranie, a wszystkie rolki z jednej połowy → okna drugiej połowy zostały nieocenione
    konce = [y for _, cz in czasy for _, y in cz]
    poczatki = [x for _, cz in czasy for x, _ in cz]
    if dur >= 600 and len(czasy) >= 3 and konce:
        polowa = "pierwszej" if max(konce) <= dur / 2 else "drugiej" if min(poczatki) >= dur / 2 else ""
        if polowa:
            uwagi.append(f"wszystkie rolki z {polowa} połowy nagrania: oceń okna z drugiej części (transkrypcja.txt, "
                         "„## Okno N”) i weź z niej rolkę, jeśli któreś ma ocenę jak wybrane")
    return bledy, uwagi, {"src": src, "dur": dur, "words": words, "info": info}


def cmd_sprawdz(a) -> int:
    bledy, uwagi, _ = sprawdz_plan(wczytaj_plan(Path(a.plan)))
    for u in uwagi:
        print(f"  ⚠ {u}")
    for b in bledy:
        print(f"  ✗ {b}")
    print(f"Plan: {len(bledy)} błędów, {len(uwagi)} uwag")
    return 1 if bledy else 0


# ---------------------------------------------------------------- zbuduj

def fragmenty(od: float, do: float, words: list, prog: float | None, bez_wtracen: bool) -> list[tuple[float, float]]:
    """Segment źródła → kawałki bez pauz dłuższych niż `prog` (zostaje oddech) i bez „yyy”. Czasy źródła."""
    ws = [w for w in words if od <= (w[0] + w[1]) / 2 < do and not (bez_wtracen and ed.is_filler(str(w[2])))]
    if not prog or not ws:
        return [(od, do)]
    out = [[max(od, ws[0][0] - PRZED), ws[0][1]]]
    for w in ws[1:]:
        if w[0] - out[-1][1] > prog:
            out[-1][1] = min(do, out[-1][1] + ODDECH / 2)
            out.append([max(od, w[0] - ODDECH / 2), w[1]])
        else:
            out[-1][1] = w[1]
    out[-1][1] = min(do, out[-1][1] + PO)
    # bardzo krótkie kawałki doklejamy do sąsiada (migotanie obrazu)
    merged: list[list[float]] = []
    for a, b in out:
        if merged and (b - a < 0.35 or a - merged[-1][1] < 0.05):
            merged[-1][1] = b
        else:
            merged.append([a, b])
    return [(round(a, 3), round(b, 3)) for a, b in merged]


# ---------------------------------------------------------------- kadr na twarz (twarze.py)

def twarze_zrodla(src: Path, odcinki: list[tuple[float, float]], polecenie: str = "wykryj",
                  chwile: list[float] | None = None) -> dict | None:
    """twarze.py Pythonem narzędzi (onnxruntime z obrazu); błąd albo brak modelu = None i kadr z planu albo środek
    (przy `usta`: kadr na największej twarzy zamiast na mówiącym; przy `ocen`: pierwsza klatka bez zmian)."""
    if not odcinki and not chwile:
        return None
    py = os.environ.get("JARVO_TOOLS_PYTHON") or sys.executable
    if not Path(py).exists():
        py = sys.executable
    arg = (["--chwile", ",".join(f"{t:.3f}" for t in chwile)] if chwile
           else ["--odcinki", ",".join(f"{a:.3f}-{b:.3f}" for a, b in odcinki)])
    try:
        r = subprocess.run([py, str(HERE / "twarze.py"), polecenie, str(src), *arg], capture_output=True,
                           text=True, encoding="utf-8", errors="replace", timeout=3600)
        if r.returncode == 0:
            return json.loads(r.stdout)
        powod = (r.stderr or r.stdout).strip()[-240:]
    except (OSError, subprocess.TimeoutExpired, ValueError) as exc:
        powod = str(exc)
    print(f"uwaga: wykrywanie twarzy niedostępne ({powod}); kadr z planu albo środek", file=sys.stderr)
    return None


def _srodek(f: list) -> tuple[float, float]:
    return (f[0] + f[2]) / 2, (f[1] + f[3]) / 2


def ta_sama(a: list, b: list) -> bool:
    """Ta sama twarz w dwóch próbkach: środki bliżej niż 0,6 szerokości większej z nich."""
    (ax, ay), (bx, by) = _srodek(a), _srodek(b)
    return ((ax - bx) ** 2 + (ay - by) ** 2) ** 0.5 < 0.6 * max(a[2] - a[0], b[2] - b[0])


def sledz(probki: list) -> list[tuple[float, list | None, int]]:
    """Twarz kadru w każdej próbce (za SpeakerTracker z openshorts): największa, a obecna z bonusem ×3; inna twarz
    (albo ta sama po skoku, np. zmiana ujęcia) przejmuje kadr dopiero po ZMIANA próbkach z rzędu, od pierwszej
    z nich. Próbka bez twarzy trzyma poprzednią. Wynik: (chwila, twarz, numer twarzy kadru)."""
    out: list[list] = []
    cur, kand, od, n = None, None, 0, 0
    for t, twarze in probki:
        if not twarze:
            out.append([t, cur, n])
            continue
        best = max(twarze, key=lambda f: (f[2] - f[0]) * (f[3] - f[1]) * (BONUS if cur and ta_sama(f, cur) else 1))
        if cur is None or ta_sama(best, cur):
            cur, kand = best, None
        else:
            if not (kand and ta_sama(best, kand)):
                od = len(out)
            kand = best
            if len(out) + 1 - od >= ZMIANA:
                cur, kand, n = best, None, n + 1
                for k in range(od, len(out)):          # zmiana od pierwszej próbki nowej twarzy
                    out[k][1] = next((f for f in probki[k][1] if ta_sama(f, best)), best)
                    out[k][2] = n
            else:
                cur = next((f for f in twarze if ta_sama(f, cur)), cur)
        out.append([t, cur, n])
    return [(t, f, k) for t, f, k in out]


def ustawienia(slad: list, szer: float) -> list[dict]:
    """Ślad twarzy (sledz) → kolejne ustawienia kadru {od, x, y} (środek twarzy 0–1 źródła). Nowe ustawienie, gdy
    kadr przeszedł na inną twarz albo twarz odeszła o > ODEJSCIE szerokości kadru na ZMIANA próbek (za
    SmoothedCameraman: mały ruch kadr ignoruje, duży musi się potwierdzić)."""
    out: list[dict] = []
    xs: list[float] = []
    ys: list[float] = []
    ost, daleko = None, []
    for t, f, nr in slad:
        if f is None:
            continue
        x, y = _srodek(f)
        if out and nr != ost:
            out.append({"od": t, "x": x, "y": y})
            xs, ys, daleko = [x], [y], []
        elif out and abs(x - sorted(xs)[len(xs) // 2]) > ODEJSCIE * szer:
            daleko.append((t, x, y))
            if len(daleko) >= ZMIANA:
                out.append({"od": daleko[0][0], "x": x, "y": y})
                xs, ys, daleko = [d[1] for d in daleko], [d[2] for d in daleko], []
        else:
            if not out:
                out.append({"od": t, "x": x, "y": y})
            xs.append(x)
            ys.append(y)
            daleko = []
        ost = nr
        out[-1]["x"], out[-1]["y"] = sorted(xs)[len(xs) // 2], sorted(ys)[len(ys) // 2]
    if out:
        out[0]["od"] = slad[0][0]
    return out


def kilka_osob(probki: list) -> bool:
    """Segment, w którym kadr musi wybierać: ≥ 2 wyraźne twarze (≥ 0,35 pola największej) w ≥ KILKA próbek."""
    pole = lambda f: (f[2] - f[0]) * (f[3] - f[1])  # noqa: E731
    n = sum(1 for _, tw in probki if len([f for f in tw if pole(f) >= 0.35 * max(map(pole, tw))]) >= 2)
    return bool(probki) and n >= KILKA * len(probki)


def _centyl(v: list[float], q: float) -> float:
    v = sorted(v)
    return v[min(len(v) - 1, int(q * (len(v) - 1) + 0.5))] if v else 0.0


def mowiacy(usta: list, words: list) -> tuple[list[tuple[float, int | None]], dict[int, tuple[float, float]]]:
    """Kto mówi (za active_speaker z openshorts). Twarze z gęstych próbek (twarze.py usta) → osoby po położeniu;
    ruch ust osoby w oknach OKNO_MOWY, liczony tylko tam, gdzie są słowa (cisza nie głosuje), znormalizowany do
    jej własnego zakresu (zarost, światło i wielkość twarzy nie grają): spoczynek = 20. centyl, ale najwyżej połowa
    80. (ktoś, kto mówi cały czas, nie spada do zera), skala ≥ ćwierć mediany ruchu wszystkich w mowie (szum
    słuchacza nie rośnie do rozmiarów mowy). Okno wygrywa osoba z przewagą (o PRZEWAGA i o 30%), a zmiana mówiącego
    wchodzi po ZMIANA wygranych oknach z rzędu (od pierwszego z nich).
    Wynik: [(początek okna, osoba albo None)], {osoba: środek (x, y)}."""
    osoby: dict[int, list[float]] = {}            # osoba → [x, y, szerokość]
    ruchy: list[tuple[float, dict[int, float]]] = []
    for t, twarze in usta:
        r: dict[int, float] = {}
        for f in twarze:
            x, y, fw = (f[0] + f[2]) / 2, (f[1] + f[3]) / 2, f[2] - f[0]
            o = min(osoby, key=lambda k: abs(osoby[k][0] - x) + abs(osoby[k][1] - y), default=None)
            if o is None or abs(osoby[o][0] - x) > 0.6 * max(fw, osoby[o][2]) or abs(osoby[o][1] - y) > 0.6 * max(fw, osoby[o][2]):
                o = len(osoby)
                osoby[o] = [x, y, fw]
            else:
                osoby[o] = [0.8 * osoby[o][0] + 0.2 * x, 0.8 * osoby[o][1] + 0.2 * y, 0.8 * osoby[o][2] + 0.2 * fw]
            if f[4] is not None:
                r[o] = max(r.get(o, 0.0), float(f[4]))
        ruchy.append((t, r))
    if not ruchy:
        return [], {}
    t0, t1 = ruchy[0][0], ruchy[-1][0]
    okna = []
    k = 0
    while t0 + k * OKNO_MOWY <= t1:
        a = t0 + k * OKNO_MOWY
        b = a + OKNO_MOWY
        w_oknie = [r for t, r in ruchy if a <= t < b]
        sr = {o: sum(r[o] for r in w_oknie if o in r) / n for o in osoby
              if (n := sum(1 for r in w_oknie if o in r))}
        mowa = any(float(w[0]) < b and float(w[1]) > a for w in words)
        okna.append((a, sr, mowa))
        k += 1
    podloga = max(1e-3, 0.25 * _centyl([v for _, sr, mowa in okna if mowa for v in sr.values()], 0.5))
    zakres = {}
    for o in osoby:
        v = [sr[o] for _, sr, _ in okna if o in sr]
        p20, p80 = _centyl(v, 0.2), _centyl(v, 0.8)
        spoczynek = min(p20, 0.5 * p80)
        zakres[o] = (spoczynek, max(p80 - spoczynek, podloga))
    werdykty: list[int | None] = []
    for _, sr, mowa in okna:
        norm = sorted(((max(0.0, (v - zakres[o][0]) / zakres[o][1]), o) for o, v in sr.items()), reverse=True)
        if not mowa or not norm:
            werdykty.append(None)
        elif len(norm) == 1 or (norm[0][0] - norm[1][0] >= PRZEWAGA and norm[0][0] >= 1.3 * norm[1][0]):
            werdykty.append(norm[0][1])
        else:
            werdykty.append(None)
    out: list[int | None] = []
    cur, kand, od = None, None, 0
    for i, v in enumerate(werdykty):
        if v is not None and v != cur:
            if v != kand:
                kand, od = v, i
            if sum(1 for x in werdykty[od:i + 1] if x == v) >= ZMIANA or cur is None:
                cur, kand = v, None
                out[od:] = [cur] * (len(out) - od)
        elif v == cur:
            kand = None
        out.append(cur)
    if out and out[0] is None:                    # przed pierwszą decyzją: pierwszy mówiący
        pierwszy = next((x for x in out if x is not None), None)
        out = [pierwszy if x is None else x for x in out]
    return [(a, o) for (a, _, _), o in zip(okna, out)], {o: (v[0], v[1]) for o, v in osoby.items()}


def na_mowiacego(probki: list, kto: list, osoby: dict) -> list:
    """Próbki 2/s → przy każdej tylko twarz osoby, która mówi (tracker i ustawienia kadru idą wtedy za mówiącym)."""
    out = []
    for t, twarze in probki:
        o = next((o for a, o in reversed(kto) if a <= t + 1e-6), kto[0][1] if kto else None)
        if o is None or o not in osoby or not twarze:
            out.append([t, twarze])
            continue
        x, y = osoby[o]
        f = min(twarze, key=lambda f: abs((f[0] + f[2]) / 2 - x) + abs((f[1] + f[3]) / 2 - y))
        out.append([t, [f] if abs((f[0] + f[2]) / 2 - x) < 0.6 * (f[2] - f[0]) + 0.05 else twarze])
    return out


def ogniskowa(x: float, y: float, W: int, H: int, zoom: float, sw: float, sh: float) -> tuple[float, float]:
    """Środek twarzy (0–1 źródła) → fx, fy klipu `cover` (edytor.cover_filter): twarz na środku w poziomie
    i na KADR_Y wysokości kadru, o ile kadr nie wyjdzie poza obraz."""
    k = max(W * zoom / sw, H * zoom / sh)
    iw, ih = sw * k, sh * k
    fx = (x * iw - W / 2) / (iw - W) if iw - W > 1 else 0.5
    fy = (y * ih - KADR_Y * H) / (ih - H) if ih - H > 1 else 0.5
    return round(min(1.0, max(0.0, fx)), 3), round(min(1.0, max(0.0, fy)), 3)


def podziel(a: float, b: float, ust: list[dict], words: list) -> list[tuple[float, float, dict | None]]:
    """Kawałek źródła → części według ustawień kadru; podział w najdłuższej przerwie między słowami w ±0,75 s od zmiany
    (zmiana mówiącego to zwykle pauza; przy równych przerwach najbliższa), części krótsze niż 0,8 s bez podziału."""
    if not ust:
        return [(a, b, None)]
    tniemy = [a]
    for u in ust[1:]:
        if a + 0.8 <= u["od"] <= b - 0.8:
            luki = [(round(float(w2[0]) - float(w1[1]), 2), (float(w1[1]) + float(w2[0])) / 2) for w1, w2 in zip(words, words[1:])
                    if abs((float(w1[1]) + float(w2[0])) / 2 - u["od"]) <= 0.75 and a + 0.8 <= float(w1[1]) <= b - 0.8]
            t = max(luki, key=lambda g: (g[0], -abs(g[1] - u["od"])))[1] if luki else u["od"]
            if t - tniemy[-1] >= 0.8:
                tniemy.append(round(t, 3))
    tniemy.append(b)
    wybierz = lambda t0, t1: max((u for u in ust if u["od"] <= (t0 + t1) / 2), key=lambda u: u["od"], default=ust[0])  # noqa: E731
    return [(t0, t1, wybierz(t0, t1)) for t0, t1 in zip(tniemy, tniemy[1:])]


def slowa_rolki(clips: list[dict], words: list, glosy: dict | None) -> list[list]:
    """Słowa źródła w czasie osi rolki: [t0, t1, tekst, dB albo None] (słowo należy do klipu z jego środkiem)."""
    out, s = [], 0.0
    for c in clips:
        for w0, w1, w in words:
            if c["in"] <= (float(w0) + float(w1)) / 2 < c["out"]:
                out.append([s + max(float(w0), c["in"]) - c["in"], s + min(float(w1), c["out"]) - c["in"], str(w),
                            (glosy or {}).get(f"{float(w0):.3f}")])
        s += c["out"] - c["in"]
    return out


def akcenty(slowa: list[list], total: float) -> list[float]:
    """Chwile osi na zbliżenia: słowo wyraźnie głośniejsze niż zwykle u mówcy i ważne treścią (waga słowa jak
    w typografii), najwyżej AKCENT_NA_MIN na minutę i co najmniej AKCENT_ODSTEP s od siebie, najmocniejsze najpierw.
    Nie w pierwszej sekundzie (pierwsza klatka i hook) i nie tuż przed końcem rolki."""
    import typografia as ty  # noqa: PLC0415  (waga słowa i głośność względem mówcy: jedna miara akcentu we flocie)
    db = [w[3] for w in slowa if w[3] is not None]
    if len(db) < 5:
        return []
    z = iter(ty.z_glosnosci(db))
    kand = []
    for i, (t0, t1, tekst, d) in enumerate(slowa):
        if d is None:
            continue
        zi = next(z)
        nast = slowa[i + 1] if i + 1 < len(slowa) else None
        ost = tekst.rstrip().endswith(ty.INTERP_KONIEC) or nast is None or nast[0] - t1 > 0.6
        wyn = ty.wynik_slowa({"tekst": tekst, "z": zi}, ost)
        if zi >= AKCENT_Z and wyn >= AKCENT_WYNIK and 1.0 <= t0 <= total - TRZYMAJ[0]:
            kand.append((wyn, zi, -t0))
    ile, out = max(1, round(AKCENT_NA_MIN * total / 60)), []
    for _wyn, _zi, t in sorted(kand, reverse=True):
        if len(out) < ile and all(abs(-t - x) >= AKCENT_ODSTEP for x in out):
            out.append(-t)
    return sorted(out)


def _starty(clips: list[dict]) -> tuple[list[float], float]:
    out, s = [], 0.0
    for c in clips:
        out.append(s)
        s += c["out"] - c["in"]
    return out, s


def _rozetnij(clips: list[dict], meta: list, T: float) -> None:
    """Klip pod chwilą osi T → dwa klipy z tego samego materiału (edytor nie wycisza takiego styku: dźwięk gra dalej)."""
    st, _ = _starty(clips)
    for i, (c, s) in enumerate(zip(clips, st)):
        if s + 0.04 < T < s + c["out"] - c["in"] - 0.04:
            t = round(c["in"] + T - s, 3)
            clips[i:i + 1] = [{**c, "out": t}, {**c, "id": pr.new_id("c"), "in": t}]
            meta[i:i + 1] = [meta[i], meta[i]]
            return


def przybliz(clips: list[dict], meta: list, slowa: list[list], chwile: list[float], W: int, H: int,
             sw: float, sh: float) -> list[list[float]]:
    """Zbliżenie ×PUNCH na każdym akcencie: od cięcia w ostatnich 0,6 s przed słowem albo od przerwy tuż przed nim
    (najwyżej 0,12 s), do pierwszego cięcia albo przerwy między słowami po TRZYMAJ[0] s (najdalej TRZYMAJ[1] s).
    Twarz zostaje w tym samym miejscu kadru (fx, fy liczone od nowa przy większym zoomie). Wynik: [od, do] na osi."""
    luki = [(a[1] + b[0]) / 2 for a, b in zip(slowa, slowa[1:]) if b[0] - a[1] >= 0.08]
    out = []
    for t in chwile:
        st, total = _starty(clips)
        ciecia = st[1:]
        pe = max((w[1] for w in slowa if w[0] < t - 1e-6 and w[1] <= t + 1e-6), default=None)
        przed = [g for g in ciecia if t - 0.6 <= g <= t + 0.02]
        p = max(0.0, max(przed) if przed else max(t - 0.12, (pe + t) / 2 if pe is not None else t - 0.12))
        o0, o1 = p + TRZYMAJ[0], p + TRZYMAJ[1]
        e = next((g for g in ciecia if o0 <= g <= o1), None)
        if e is None:
            e = next((g for g in luki if o0 <= g <= o1), min(total, o1))
        if total - e < 0.3:
            e = total
        _rozetnij(clips, meta, p)
        _rozetnij(clips, meta, e)
        st, _ = _starty(clips)
        for i, (c, s) in enumerate(zip(clips, st)):
            if s >= p - 0.05 and s + c["out"] - c["in"] <= e + 0.05:
                u, baza = meta[i]
                c["zoom"] = round(min(3.0, baza * PUNCH), 3)
                if u:
                    c["fx"], c["fy"] = ogniskowa(u["x"], u["y"], W, H, c["zoom"], sw, sh)
        out.append([round(p, 2), round(e, 2)])
    return out


def widoczne(c: dict, W: int, H: int, sw: float, sh: float) -> tuple[float, float, float, float, float, float]:
    """Część źródła (0–1) widoczna w klipie `cover` (jak edytor.cover_filter) i skala źródło → kadr w pikselach."""
    z = float(c.get("zoom", 1) or 1)
    k = max(W * z / sw, H * z / sh)
    iw, ih = sw * k, sh * k
    x0, y0 = (iw - W) * float(c.get("fx", 0.5)) / iw, (ih - H) * float(c.get("fy", 0.5)) / ih
    return x0, y0, x0 + W / iw, y0 + H / ih, iw, ih


def twarz_w_kadrze(twarze: list, okno: tuple) -> list | None:
    """Największa twarz, której środek widać w kadrze klipu."""
    x0, y0, x1, y1 = okno[:4]
    w = [f for f in twarze if x0 <= (f[0] + f[2]) / 2 <= x1 and y0 <= (f[1] + f[3]) / 2 <= y1]
    return max(w, key=lambda f: (f[2] - f[0]) * (f[3] - f[1]), default=None)


def frontalnosc(f: list) -> float:
    """1 = twarz do kamery (nos w połowie między oczami), mniej = bokiem; najmniej 0,2."""
    d = abs(f[7] - f[5])
    return round(max(0.2, 1 - 2 * abs(f[9] - (f[5] + f[7]) / 2) / d), 3) if d > 1e-6 else 0.2


def probki_rolki(clips: list[dict], twarze: dict | None, W: int, H: int, sw: float, sh: float) -> list[tuple]:
    """Próbki twarzy w klipach rolki: (chwila osi, chwila źródła, nr klipu, twarz w kadrze albo None, pole twarzy
    jako część kadru)."""
    out, s = [], 0.0
    if not sw or not sh:
        return out
    for i, c in enumerate(clips):
        okno = widoczne(c, W, H, sw, sh)
        for t, tw in (twarze or {}).get("probki") or []:
            if c["in"] + 0.05 <= t <= c["out"] - 0.05:
                f = twarz_w_kadrze(tw, okno)
                pole = (f[2] - f[0]) * okno[4] * (f[3] - f[1]) * okno[5] / (W * H) if f else 0.0
                out.append((round(s + t - c["in"], 3), t, i, f, round(pole, 4)))
        s += c["out"] - c["in"]
    return out


def wzorzec(probki: list[tuple]) -> dict:
    """Typowa ostrość i otwarcie oczu twarzy w rolce (mediana): do nich porównujemy klatki."""
    f = [p[3] for p in probki if p[3] is not None and len(p[3]) >= 17]
    return {"ostr": _centyl([x[15] for x in f], 0.5), "oczy": _centyl([x[16] for x in f], 0.5),
            "max": max((x[15] for x in f), default=0.0)}


def slabosc(f: list | None, wz: dict) -> str | None:
    """Dlaczego klatka nie nadaje się na pierwszą (None = nadaje się)."""
    if f is None:
        return "bez twarzy w kadrze"
    if len(f) >= 17 and wz["ostr"] and f[15] < OSTRA * wz["ostr"]:
        return "twarz rozmyta"                     # najpierw ostrość: rozmycie gasi też kontrast oczu
    if len(f) >= 17 and wz["oczy"] and f[16] < OCZY * wz["oczy"]:
        return MRUGNIECIE
    if frontalnosc(f) < 0.5:
        return "twarz bokiem"
    return None


def okladka(probki: list[tuple], wz: dict) -> tuple | None:
    """Klatka rolki na okładkę (za openshorts thumbnail: pole twarzy × ostrość): duża twarz w kadrze, ostra,
    do kamery, z otwartymi oczami. Wynik: próbka (chwila osi, chwila źródła, nr klipu, twarz, pole) albo None."""
    def wynik(p):
        f = p[3]
        ostr = 1 + min(1.0, f[15] / wz["max"]) if len(f) >= 17 and wz["max"] else 1.0
        return p[4] * ostr * frontalnosc(f) * (0.3 if slabosc(f, wz) == MRUGNIECIE else 1.0)
    return max((p for p in probki if p[3] is not None), key=wynik, default=None)


def chwile_poczatku(clips: list[dict], words: list, od: float) -> list[float]:
    """Chwile źródła do wyboru pierwszej klatki: obecny początek i co klatkę od POCZATEK s przed pierwszym słowem
    do 0,03 s przed nim, nie przed granicą segmentu i nie przed końcem wcześniejszego słowa."""
    if not clips:
        return []
    c0 = clips[0]
    w0 = next((float(w[0]) for w in words if (float(w[0]) + float(w[1])) / 2 >= c0["in"]), None)
    if w0 is None or w0 >= c0["out"]:
        return [c0["in"]]
    pe = max((float(w[1]) for w in words if (float(w[0]) + float(w[1])) / 2 < c0["in"]), default=0.0)
    lo, hi = max(od, pe + 0.02, w0 - POCZATEK, 0.0), w0 - 0.03
    t0 = c0["in"] if lo <= c0["in"] <= hi else lo          # siatka klatek od obecnego początku (ffmpeg fps = równe kroki)
    t0 -= int((t0 - lo) * FPS + 1e-6) / FPS
    out = {round(c0["in"], 3)} | {round(t0 + k / FPS, 3) for k in range(int((hi - t0) * FPS + 1e-6) + 1)}
    return sorted(out)


def pierwsza_klatka(c0: dict, ocena: dict | None, wz: dict, W: int, H: int, sw: float, sh: float
                    ) -> tuple[float | None, str | None]:
    """(nowy początek pierwszego klipu albo None, powód): gdy pierwsza klatka jest słaba (mrugnięcie, rozmyta,
    bokiem, bez twarzy), najpóźniejsza dobra klatka z `twarze.py ocen` przed pierwszym słowem; brak dobrej = powód."""
    probki = (ocena or {}).get("probki") or []
    if not probki or not sw or not sh:
        return None, None
    okno = widoczne(c0, W, H, sw, sh)
    oceny = [(t, slabosc(twarz_w_kadrze(tw, okno), wz)) for t, tw in probki]
    teraz = min(oceny, key=lambda o: abs(o[0] - c0["in"]))
    if teraz[1] is None:
        return None, None
    dobre = [t for t, sl in oceny if sl is None]
    return (round(max(dobre), 3), teraz[1]) if dobre else (None, teraz[1])


def zapisz_okladke(src: Path, c: dict, t: float, W: int, H: int, plik: Path) -> bool:
    """Klatka źródła w kadrze klipu (ten sam filtr co eksport, bez napisów i tytułu; HDR po przeliczeniu) → JPG W×H."""
    sdr = ed.probe(src).get("sdr", "")
    try:
        r = subprocess.run(["ffmpeg", "-nostdin", "-hide_banner", "-loglevel", "error", "-y", "-ss", f"{t:.3f}", "-i",
                            str(src), "-vf", ed.cover_filter(W, H, c) + (f",{sdr}" if sdr else ""), "-frames:v", "1",
                            "-q:v", "2", str(plik)],
                           capture_output=True)
    except OSError:
        return False
    return r.returncode == 0 and plik.is_file()


def projekt_rolki(plan: dict, r: dict, src: Path, words: list, info: dict, twarze: dict | None = None,
                  usta: dict | None = None, glosy: dict | None = None, start: float | None = None) -> dict:
    st = plan["styl"]
    fmt = r.get("format") or plan.get("format") or "9:16"
    W, H = FORMATY[fmt]
    pion = fmt == "9:16"
    # poziome źródło w pionowym kadrze (i odwrotnie) → wypełnij z punktem skupienia; ten sam kształt → też cover
    sw = float((info or {}).get("w") or (twarze or {}).get("w") or 0)
    sh = float((info or {}).get("h") or (twarze or {}).get("h") or 0)
    clips, k, gr, kadr, meta = [], 0, [], [], []
    for s in r["segmenty"]:
        od, do = granice(float(s["od"]), float(s["do"]), words, (info or {}).get("duration"))
        gr.append([od, do])
        auto = auto_kadr(st, s) and sw and sh
        probki = [p for p in (twarze or {}).get("probki") or [] if od - 0.01 <= p[0] <= do + 0.01] if auto else []
        gesto = [p for p in (usta or {}).get("probki") or [] if od - 0.01 <= p[0] <= do + 0.01]
        kto, osoby = mowiacy(gesto, words) if probki and gesto and kilka_osob(probki) else ([], {})
        mow = any(o is not None for _, o in kto)
        if mow:
            probki = na_mowiacego(probki, kto, osoby)
        ust = ustawienia(sledz(probki), min(1.0, (W / H) / (sw / sh))) if auto else []
        kadr.append("plan" if not auto_kadr(st, s) else ("mowiacy" if mow else "twarz") if ust else "srodek")
        for a0, b0 in fragmenty(od, do, words, st.get("tnij_pauzy"), st.get("bez_wtracen", True)):
            for a, b, u in podziel(a0, b0, ust, words):
                zoom = float(s.get("zoom", 1.0))
                meta.append((u, zoom))
                if st.get("punch") == "ciecia" and k % 2 == 1:     # stary sposób: co drugie ujęcie po cięciu
                    zoom = min(3.0, zoom * PUNCH)
                fx, fy = (ogniskowa(u["x"], u["y"], W, H, zoom, sw, sh) if u
                          else (float(s.get("fx", 0.5)), float(s.get("fy", 0.4 if pion else 0.5))))
                clips.append({"id": pr.new_id("c"), "src": str(src), "kind": "video", "in": a, "out": b, "speed": 1,
                              "volume": 1, "muted": False, "fit": "cover", "fx": fx, "fy": fy, "zoom": round(zoom, 3)})
                k += 1
    if start is not None and clips and start < clips[0]["out"] - 0.3:
        clips[0]["in"] = round(start, 3)          # pierwsza klatka bez mrugnięcia (cmd_zbuduj, twarze.py ocen)
    zbl = []
    if st.get("punch") in (True, "akcenty") and clips:
        slowa = slowa_rolki(clips, words, glosy)
        zbl = przybliz(clips, meta, slowa, akcenty(slowa, _starty(clips)[1]), W, H, sw, sh)
    proj = {"version": 1, "format": fmt, "canvas": {"w": W, "h": H, "fps": FPS}, "clips": clips, "texts": [], "audio": [],
            "clipmaker": {"slug": r["slug"], "segmenty": r["segmenty"], "granice": gr, "kadr": kadr, "zrodlo": str(src),
                          "zblizenia": zbl}}
    total = pr.total(proj)
    # napisy karaoke: krótkie linie (2–4 słowa w pionie), nad strefą przycisków platform
    look = {**pr.CAP_DEFAULT, "size": 76 if pion else 60, **(pr.PION if pion else {"y": 0.86, "maxw": 0.8}),
            "style": "outline", "bold": True}
    if st.get("napisy") == "karaoke":
        look["hl"] = st.get("hl") or HL
    if st.get("napisy"):
        lines = ed.lines_from_words(pr.timeline_words(proj), max_chars=18 if pion else 30, max_lines=1, max_gap=0.5,
                                    max_dur=2.6, fps=proj["canvas"]["fps"],
                                    ciecia=[s for _c, s, _e in pr.layout(proj["clips"])][1:])
        for ln in lines:
            if ln["start"] >= total:
                continue
            proj["texts"].append({**look, "id": pr.new_id("t"), "cap": True, "start": ln["start"],
                                  "end": min(ln["end"], total), "text": ln["text"],
                                  **({"words": ln["words"]} if look.get("hl") and ln.get("words") else {})})
    if st.get("tytul") and r.get("tytul"):
        proj["texts"].append({**pr.TEXT_DEFAULT, "id": pr.new_id("t"), "start": 0.0, "end": min(float(st.get("tytul_s") or 3), total),
                              "text": str(r["tytul"]), "style": "box", "color": "#111111", "bg": st.get("hl") or HL,
                              "y": 0.14 if pion else 0.12, "size": 78 if pion else 64, "maxw": 0.84,
                              "font": "'Bricolage Grotesque', system-ui, sans-serif"})
    if st.get("muzyka"):
        m = Path(str(st["muzyka"]))
        if m.is_file():
            md = ed.probe(m).get("duration") or total
            proj["audio"].append({"id": pr.new_id("a"), "src": str(m.resolve()), "start": 0.0, "in": 0.0,
                                  "out": min(md, total), "volume": float(st.get("muzyka_glosnosc") or 0.12)})
    return proj


def glosnosc_zrodla(src: Path, odcinki: list[tuple[float, float]], glos: str = "") -> tuple[float, float] | None:
    """Głośność zintegrowana (LUFS) i szczyt prawdziwy (dBFS) kawałków źródła, które trafiają do rolki, razem
    (ebur128 po aselect: wycięte pauzy i wtrącenia nie liczą się do szczytu; cisza odpada bramką pomiaru).
    Bez 30 ms na brzegach kawałka: tam eksport wycisza cięcie (ciche cięcia), więc trzask na styku nie gra.
    Dźwięk idzie przez tę samą zamianę na stereo 48 kHz co eksport edytora (szczyt mono spada tam o 3 dB),
    a `glos` (łańcuch czystego głosu rolki) przed nią: kompresor zmienia głośność i szczyty."""
    odcinki = [(a + 0.03, b - 0.03) if b - a > 0.2 else (a, b) for a, b in odcinki]
    if not odcinki:
        return None
    t0, t1 = min(a for a, _ in odcinki), max(b for _, b in odcinki)
    wybor = "+".join(f"between(t\\,{a - t0:.3f}\\,{b - t0:.3f})" for a, b in odcinki)
    cmd = ["ffmpeg", "-nostdin", "-hide_banner", "-nostats", "-ss", f"{t0:.3f}", "-t", f"{t1 - t0:.3f}", "-i", str(src),
           "-vn", "-af", f"aselect={wybor},asetpts=N/SR/TB,{glos + ',' if glos else ''}aresample=48000,"   # jak eksport: mono → stereo −3 dB
           "aformat=sample_fmts=fltp:channel_layouts=stereo,ebur128=peak=true", "-f", "null", "-"]
    try:
        r = subprocess.run(cmd, capture_output=True, text=True, encoding="utf-8", errors="replace")
    except OSError:
        return None
    summary = r.stderr[r.stderr.rfind("Summary:"):]
    i, pk = re.search(r"I:\s+(-?[\d.]+) LUFS", summary), re.search(r"Peak:\s+(-?[\d.]+) dBFS", summary)
    if r.returncode or not i or float(i.group(1)) < -69:
        return None
    return float(i.group(1)), float(pk.group(1)) if pk else 0.0


def glosnosc_slow(src: Path, words: list, odcinki: list[tuple[float, float]]) -> dict[str, float]:
    """Głośność słów (dB RMS) w odcinkach źródła: {"<początek słowa>": dB}; ffmpeg → 8 kHz mono, jeden na odcinek."""
    import array  # noqa: PLC0415
    out: dict[str, float] = {}
    for a, b in odcinki:
        try:
            r = subprocess.run(["ffmpeg", "-nostdin", "-hide_banner", "-loglevel", "error", "-ss", f"{a:.3f}", "-t",
                                f"{b - a:.3f}", "-i", str(src), "-vn", "-ac", "1", "-ar", "8000", "-f", "s16le", "-"],
                               capture_output=True)
        except OSError:
            return {}
        pcm = array.array("h")
        pcm.frombytes(r.stdout[: len(r.stdout) // 2 * 2])
        for w0, w1, _w in words:
            w0, w1 = float(w0), float(w1)
            if not a <= (w0 + w1) / 2 < b:
                continue
            i, j = int((max(w0, a) - a) * 8000), int((min(w1, b) - a) * 8000)
            kaw = pcm[i:max(j, i + 1)]
            if kaw:
                out[f"{w0:.3f}"] = round(20 * math.log10(math.sqrt(sum(x * x for x in kaw) / len(kaw)) / 32768 + 1e-9), 2)
    return out


def wzmocnienie(lufs: float, szczyt: float) -> float:
    """Głośność klipów (0,25–2, jak w edytorze), która daje LUFS bez wyjścia szczytu ponad SZCZYT; ±1 dB zostaje 1."""
    db = min(LUFS - lufs, SZCZYT - szczyt, 20 * math.log10(2))
    return 1.0 if abs(db) < 1 else round(min(2.0, max(0.25, 10 ** (db / 20))), 3)


def auto_kadr(st: dict, s: dict) -> bool:
    """Kadr z twarzy, gdy plan nie podaje fx ani fy segmentu (i styl go nie wyłącza)."""
    return bool(st.get("kadr_auto", True)) and "fx" not in s and "fy" not in s


def odcinki_twarzy(plan: dict, words: list, info: dict, tylko: str | None = None,
                   okladki: bool = False) -> list[tuple[float, float]]:
    """Odcinki źródła, w których trzeba znaleźć twarze: segmenty bez fx/fy, gdy kadr ma inne proporcje niż źródło
    (kadr na twarz); z `okladki` wszystkie segmenty z obrazem (okładka i pierwsza klatka każdej rolki)."""
    sw, sh = float(info.get("w") or 0), float(info.get("h") or 0)
    out = []
    for r in plan["rolki"]:
        W, H = FORMATY[r.get("format") or plan.get("format") or "9:16"]
        if (tylko and r["slug"] != tylko) or not info.get("video") or not sw or not sh:
            continue
        if okladki:
            out += [granice(float(s["od"]), float(s["do"]), words, info.get("duration")) for s in r["segmenty"]]
            continue
        if abs(W / H - sw / sh) < 0.05:
            continue
        out += [granice(float(s["od"]), float(s["do"]), words, info.get("duration"))
                for s in r["segmenty"] if auto_kadr(plan["styl"], s)]
    return out


def podpis(proj: dict, kanon: bool = True) -> str:
    """Odcisk treści projektu (klipy, napisy, audio, kadr): po nim poznajemy, czy ktoś edytował rolkę w HQ."""
    return pr.podpis(proj, kanon)


def edytowana_recznie(film: Path) -> bool:
    """Projekt rolki zmieniony po zbudowaniu (albo bez podpisu): ponowne zbuduj nie może go po cichu nadpisać.
    Podpis bez sprowadzenia liczb (rolki zbudowane przed 2026-10-03) też się liczy."""
    pp = ed.project_path(film)
    if not pp.is_file():
        return False
    try:
        proj = json.loads(pp.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return True
    return (proj.get("clipmaker") or {}).get("podpis") not in (podpis(proj), podpis(proj, kanon=False))


def wynik_rolki(n: int, r: dict, film: Path, proj: dict) -> dict:
    """Wpis rolki do KLIPY.md z jej projektu edytora."""
    cm = proj.get("clipmaker") or {}
    return {"n": n, "r": r, "film": film, "dl": pr.total(proj), "ujecia": len(proj["clips"]),
            "granice": cm.get("granice") or [], "okladka": cm.get("okladka"), "pierwsza": cm.get("pierwsza_klatka")}


def zbudowana_wczesniej(n: int, r: dict, film: Path) -> dict | None:
    """Wpis rolki, której ten przebieg nie buduje (--tylko), z jej zapisanego projektu; None, gdy projektu nie ma albo
    jest uszkodzony (wtedy z ostrzeżeniem: jedna zepsuta rolka nie blokuje poprawki innej)."""
    pp = ed.project_path(film)
    if not pp.is_file():
        return None
    try:
        proj = json.loads(pp.read_text(encoding="utf-8"))
        clips = proj.get("clips") if isinstance(proj, dict) else None
        if not isinstance(clips, list) or not clips or not all(isinstance(c, dict) for c in clips):
            raise ValueError("nieprawidłowa lista klipów")
        if not isinstance(proj.get("clipmaker", {}), dict):
            raise ValueError("nieprawidłowy opis rolki")
        wynik = wynik_rolki(n, r, film, proj)
        if not math.isfinite(wynik["dl"]) or wynik["dl"] <= 0:
            raise ValueError("nieprawidłowa długość rolki")
        for start, koniec in wynik["granice"]:
            if not (math.isfinite(start) and math.isfinite(koniec) and 0 <= start < koniec):
                raise ValueError("nieprawidłowy zakres rolki")
        okl, pk = wynik["okladka"], wynik["pierwsza"]
        if okl and (not isinstance(okl, dict) or not okl.get("plik") or not math.isfinite(okl["t"])):
            raise ValueError("nieprawidłowa okładka")
        if pk and (not isinstance(pk, dict) or (pk.get("bylo") and not math.isfinite(pk["przesuniecie"]))):
            raise ValueError("nieprawidłowy opis pierwszej klatki")
        return wynik
    except (OSError, ValueError, KeyError, TypeError, OverflowError) as exc:
        print(f"  ⚠ {pp.name}: nie czytam projektu ({exc}), więc tej rolki nie będzie w KLIPY.md; zbuduj ją od nowa: "
              f"--tylko {r['slug']} --nadpisz")
        return None


def ensure_render_env() -> None:
    """Render napisów potrzebuje playwright (jak projekt.py render): w razie potrzeby uruchom się w venv narzędzi."""
    import narzedzia as nz
    nz.wymagaj_playwright(__file__, "JARVO_KLIPY_REEXEC", "render napisów potrzebuje przeglądarki",
                          " (albo zbuduj z --bez-renderu i wyrenderuj w edytorze HQ)")


def cmd_zbuduj(a) -> int:
    if not a.bez_renderu:
        ensure_render_env()                        # najpierw: ponowne uruchomienie w venv nie powtarza uwag
    plan = wczytaj_plan(Path(a.plan))
    bledy, uwagi, ctx = sprawdz_plan(plan)
    for u in uwagi:
        print(f"  ⚠ {u}")
    if bledy:
        for b in bledy:
            print(f"  ✗ {b}")
        raise SystemExit("plan ma błędy (klipy.py sprawdz): popraw plan.json")
    slugi = [r["slug"] for r in plan["rolki"]]
    if a.tylko and a.tylko not in slugi:
        raise SystemExit(f"--tylko {a.tylko}: nie ma takiej rolki w planie (są: {', '.join(slugi)})")
    out = Path(a.out).resolve()
    out.mkdir(parents=True, exist_ok=True)
    odc = odcinki_twarzy(plan, ctx["words"], ctx["info"], a.tylko)
    wsz = odcinki_twarzy(plan, ctx["words"], ctx["info"], a.tylko, okladki=True)
    if wsz:
        print(f"▶ twarze (YuNet): {len(wsz)} odcinków, {sum(b - a for a, b in wsz):.0f} s źródła "
              "(kadr, okładka, pierwsza klatka)", flush=True)
    wszystkie = twarze_zrodla(ctx["src"], wsz)
    # kadr na twarz tylko w segmentach z innymi proporcjami niż źródło i bez fx/fy; okładka z każdego segmentu
    twarze = {**wszystkie, "probki": [p for p in wszystkie.get("probki") or []
                                      if any(a - 0.01 <= p[0] <= b + 0.01 for a, b in odc)]} if wszystkie and odc else None
    kilka = [(a, b) for a, b in odc if kilka_osob([p for p in (twarze or {}).get("probki") or [] if a - 0.01 <= p[0] <= b + 0.01])]
    if kilka:
        print(f"▶ kto mówi (ruch ust, 8 klatek/s): {len(kilka)} odcinków z kilkoma osobami", flush=True)
    usta = twarze_zrodla(ctx["src"], kilka, "usta")
    glos, tlo = None, None                         # czysty głos: jeden poziom na nagranie, z tła (auto) albo z --glos
    if a.glos != "brak" and ctx["info"].get("audio"):
        seg = [(float(s["od"]), float(s["do"])) for r in plan["rolki"] if not a.tylko or r["slug"] == a.tylko for s in r["segmenty"]]
        if seg:
            od = max(0.0, min(x for x, _ in seg) - 30)
            try:
                r = subprocess.run(ed.szum_cmd(ctx["src"], "ffmpeg", od, max(y for _, y in seg) - od + 30), capture_output=True, text=True,
                                   encoding="utf-8", errors="replace")
                tlo = ed.szum_z_logu(r.stderr) if r.returncode == 0 else None
            except OSError:
                tlo = None
            glos = ed.glos_auto(tlo) if a.glos == "auto" else a.glos
            print(f"▶ czysty głos: {glos}" + (f" (tło nagrania {tlo:.0f} dB)" if tlo is not None else ""), flush=True)
    wyniki = []
    for n, r in enumerate(plan["rolki"], 1):
        film = out / f"klip-{n}-{r['slug']}.mp4"
        if a.tylko and r["slug"] != a.tylko:
            if w := zbudowana_wczesniej(n, r, film):
                wyniki.append(w)
            continue
        if edytowana_recznie(film) and not a.nadpisz:
            raise SystemExit(f"{film.name}: projekt zmieniono po zbudowaniu (np. w edytorze HQ). Poprawiaj go przez "
                             "projekt.py (kadr, usun, napisy…) albo zbuduj z --nadpisz, jeśli te zmiany mają zniknąć")
        glosy = (glosnosc_slow(ctx["src"], ctx["words"], [granice(float(s["od"]), float(s["do"]), ctx["words"], ctx["dur"])
                                                          for s in r["segmenty"]])
                 if plan["styl"].get("punch") in (True, "akcenty") and ctx["info"].get("audio") else None)
        proj = projekt_rolki(plan, r, ctx["src"], ctx["words"], ctx["info"], twarze, usta, glosy)
        W, H, sw, sh = proj["canvas"]["w"], proj["canvas"]["h"], float(ctx["info"].get("w") or 0), float(ctx["info"].get("h") or 0)
        wz = wzorzec(probki_rolki(proj["clips"], wszystkie, W, H, sw, sh))
        start, slaba = None, None
        if wszystkie and proj["clips"]:
            ch = chwile_poczatku(proj["clips"], ctx["words"], proj["clipmaker"]["granice"][0][0])
            stary = proj["clips"][0]["in"]
            start, slaba = pierwsza_klatka(proj["clips"][0], twarze_zrodla(ctx["src"], [], "ocen", ch) if ch else None,
                                           wz, W, H, sw, sh)
            if start is not None:
                proj = projekt_rolki(plan, r, ctx["src"], ctx["words"], ctx["info"], twarze, usta, glosy, start)
                proj["clipmaker"]["pierwsza_klatka"] = {"przesuniecie": round(start - stary, 3), "bylo": slaba}
            elif slaba:
                proj["clipmaker"]["pierwsza_klatka"] = {"uwaga": slaba}
        ok = okladka(probki_rolki(proj["clips"], wszystkie, W, H, sw, sh), wz)
        plik_okl = film.with_name(film.stem + "-okladka.jpg")
        if ok and zapisz_okladke(ctx["src"], proj["clips"][ok[2]], ok[1], W, H, plik_okl):
            proj["clipmaker"]["okladka"] = {"t": ok[0], "plik": plik_okl.name}
        if glos:
            for c in proj["clips"]:
                c["voice"] = glos
        gl = (glosnosc_zrodla(ctx["src"], [(c["in"], c["out"]) for c in proj["clips"]], ed.glos_filter(glos, tlo))
              if ctx["info"].get("audio") else None)
        if gl:
            v = wzmocnienie(*gl)
            for c in proj["clips"]:
                c["volume"] = v
            proj["clipmaker"]["glosnosc"] = {"lufs": gl[0], "szczyt": gl[1], "volume": v}
        ed.normalize(proj, pr.resolve)                     # ta sama walidacja co eksport z edytora
        proj["clipmaker"]["podpis"] = podpis(proj)
        pr.save(film, proj)
        dl = pr.total(proj)
        print(f"▶ rolka {n}: {film.name} · {len(proj['clips'])} ujęć · {dl:.1f} s · {sum(1 for t in proj['texts'] if t.get('cap'))} napisów"
              f" · kadr: {', '.join(proj['clipmaker']['kadr'])}"
              + (f" · głośność {gl[0]:.1f} LUFS → ×{proj['clipmaker']['glosnosc']['volume']}" if gl else "")
              + (" · zbliżenia " + ", ".join(f"{a:.1f}–{b:.1f} s" for a, b in proj["clipmaker"]["zblizenia"])
                 if proj["clipmaker"].get("zblizenia") else "")
              + (f" · okładka {proj['clipmaker']['okladka']['t']:.1f} s" if proj["clipmaker"].get("okladka") else ""), flush=True)
        pk = proj["clipmaker"].get("pierwsza_klatka") or {}
        if pk.get("bylo"):
            print(f"  pierwsza klatka przesunięta o {pk['przesuniecie']:+.2f} s ({pk['bylo']})", flush=True)
        elif pk.get("uwaga"):
            print(f"  ⚠ pierwsza klatka: {pk['uwaga']}; przesuń początek segmentu (słowo wcześniej albo później)", flush=True)
        if not a.bez_renderu:
            if pr.cmd_render(film, argparse.Namespace(out=str(film))) != 0:
                raise SystemExit(f"render {film.name} nie wyszedł")
        wyniki.append(wynik_rolki(n, r, film, proj))
    pisz_klipy_md(plan, wyniki, out, ctx)
    print(f"✓ {out / 'KLIPY.md'}")
    return 0


def pisz_klipy_md(plan: dict, wyniki: list[dict], out: Path, ctx: dict) -> None:
    src = ctx["src"]
    lines = [f"# Rolki z nagrania {src.name}", "",
             f"Źródło: `{src}` ({mmss(ctx['dur'])}). Każdą rolkę otwierasz w HQ („✎ Edytuj”): cięcia, kadr, napisy i tytuł "
             "są edytowalne, eksport robi nową wersję obok.", "",
             "| # | Rolka | Długość | Fragmenty źródła | Ocena | Plik |", "|---|---|---|---|---|---|"]
    for w in wyniki:
        r, oc = w["r"], w["r"].get("oceny") or {}
        sr = f"{sum(float(v) for v in oc.values()) / len(oc):.1f}" if oc else "–"
        segs = ", ".join(f"{mmss(od)}–{mmss(do)}" for od, do in w["granice"])     # po dosunięciu do przerw
        lines.append(f"| {w['n']} | {r.get('tytul') or r['slug']} | {w['dl']:.0f} s | {segs} | {sr} | `{w['film'].name}` |")
    for w in wyniki:
        r = w["r"]
        lines += ["", f"## {w['n']}. {r.get('tytul') or r['slug']}", "",
                  f"- plik: `{w['film'].name}` (projekt: `{ed.project_path(w['film']).name}`), {w['ujecia']} ujęć, {w['dl']:.1f} s",
                  f"- hook: {r.get('taktyka') or '–'} (taktyka), dlaczego: {r.get('dlaczego') or '–'}",
                  f"- opis: {r.get('opis') or '–'}",
                  f"- hashtagi: {' '.join(r.get('hashtagi') or []) or '–'}"]
        if r.get("oceny"):
            lines.append("- oceny: " + ", ".join(f"{k} {v}" for k, v in r["oceny"].items()))
        if w.get("okladka"):
            lines.append(f"- okładka: `{w['okladka']['plik']}` (klatka z {w['okladka']['t']:.1f} s rolki: duża, ostra "
                         "twarz; na TikToku i w Reels wybierz tę chwilę jako okładkę albo wgraj plik)")
        pk = w.get("pierwsza") or {}
        if pk.get("bylo"):
            lines.append(f"- pierwsza klatka: przesunięta o {pk['przesuniecie']:+.2f} s, bo była: {pk['bylo']}")
        elif pk.get("uwaga"):
            lines.append(f"- ⚠ pierwsza klatka: {pk['uwaga']} (przesuń początek segmentu w planie)")
    (out / "KLIPY.md").write_text("\n".join(lines) + "\n", encoding="utf-8")


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    p = sub.add_parser("przygotuj", help="mowa, cięcia ujęć, arkusze klatek, transkrypcja.txt")
    p.add_argument("nagranie")
    p.add_argument("-o", "--out", default="out/wideo/klipy")
    p.add_argument("--od-nowa", action="store_true", help="rozpoznaj mowę jeszcze raz (zamiast wziąć .mowa.json)")
    p.set_defaults(fn=cmd_przygotuj)
    p = sub.add_parser("sprawdz", help="walidacja plan.json")
    p.add_argument("plan")
    p.set_defaults(fn=cmd_sprawdz)
    p = sub.add_parser("zbuduj", help="plan.json → projekty edytora + MP4 + KLIPY.md")
    p.add_argument("plan")
    p.add_argument("-o", "--out", default="out/wideo/klipy")
    p.add_argument("--bez-renderu", action="store_true", help="tylko projekty (render później: projekt.py render albo edytor HQ)")
    p.add_argument("--tylko", help="zbuduj tylko rolkę o tym slugu (poprawka jednej rolki)")
    p.add_argument("--nadpisz", action="store_true", help="nadpisz rolkę zmienioną w edytorze HQ (zmiany człowieka znikną)")
    p.add_argument("--glos", choices=["auto", *ed.GLOS, "brak"], default="auto",
                   help="czysty głos rolek: auto = z tła nagrania (cicho lekki, pokój sredni, głośne tło mocny), brak = bez")
    p.set_defaults(fn=cmd_zbuduj)
    a = ap.parse_args(argv)
    return a.fn(a)


if __name__ == "__main__":
    sys.exit(main())
