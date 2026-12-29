#!/usr/bin/env python3
"""Napisy PL do gotowego nagrania: transkrypcja (Parakeet) albo poprawiony SRT → ASS (karaoke/zwykłe) → wypalenie.

    python3 napisy.py nagranie.mp4                       # transkrypcja → nagranie.srt (do korekty!)
    python3 napisy.py nagranie.mp4 --srt poprawione.srt --wypal [--styl karaoke] [--akcent "#FFD400"]
    python3 napisy.py nagranie.mp4 --slowa lektor.slowa.json --wypal
    python3 napisy.py sprawdz plik.srt|edl.json|lektor.slowa.json [--edl edl.json | --ciecia 6.86,19.31] [--fps 24]
                      [--slowa słowa.json|edl.json] [-o out.srt]
    python3 napisy.py tlumaczenie oryginal.srt przeklad.txt|.json [--glosariusz terminy.json] [-o przeklad.srt]

Kolejność pracy: 1) transkrypcja → SRT, 2) korekta SRT (nazwy własne, liczby, interpunkcja), 3) --srt … --wypal.
Karaoke z SRT rozkłada czas linii na słowa proporcjonalnie (bez ponownej transkrypcji); z --slowa (czasy słów
z lektora albo z montaz.py transkrypcja) podświetlenie trafia co do słowa. Styl zgodny z film.py. W kadrze pionowym
9:16 dół napisów leży nad strefą interfejsu (wideo_lib.napisy_w_pionie, to samo co `ciecie.py projekt --napisy`):
bez --platforma nad najciaśniejszą strefą z wideo_lib.STREFY_UI, z --platforma nad strefą tej platformy.
Wynik: <nagranie>.srt, <nagranie>.ass i przy --wypal: <nagranie>.napisy.mp4.

SRT i napisy wypalane (ASS) układa edytor.lines_from_words wg zasad Netflix: najwyżej 42 znaki w linii i 2 linie
(karaoke jedna), łamanie po znaczeniu (nigdy po przyimku ani spójniku), wejście najwyżej 0,25 s od początku słów,
wyjście najwyżej 0,5 s po mowie, tempo ≤ 17 znaków/s, co najmniej 0,83 s, przerwa ≥ 2 klatki, napis nie przechodzi
przez cięcie ujęcia. `sprawdz` liczy napisy łamiące te limity (SRT; edl.json z ciecie.py albo słowa JSON: najpierw
układa z nich napisy na osi gotowego filmu); kod wyjścia 1, gdy odsetek błędów > --prog (domyślnie 2%). Napis za
szybki tylko dlatego, że mówca mówi szybciej niż 17 znaków/s, jest ostrzeżeniem `szybka_mowa` z tempem napisu
i mowy, nie błędem (SRT: tempo mowy ze słów z --slowa).
`tlumaczenie`: przekład napis po napisie (txt: bloki rozdzielone pustą linią, json: lista tekstów; tyle, ile
napisów oryginału) w czasie oryginału, ułożony tymi samymi zasadami; `--glosariusz` (JSON {"termin": "odpowiednik"}
albo linie „termin = odpowiednik”) pilnuje pamięci terminów: zgubiony termin też daje kod wyjścia 1.
"""

from __future__ import annotations

import argparse
import json
import math
import re
import shutil
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import wideo_lib as wl  # noqa: E402


def wczytaj_glosariusz(path: Path) -> dict[str, str]:
    tekst = path.read_text(encoding="utf-8")
    if path.suffix.lower() == ".json":
        return {str(k): str(v) for k, v in json.loads(tekst).items()}
    pary = (ln.split("=", 1) for ln in tekst.splitlines() if "=" in ln and not ln.lstrip().startswith("#"))
    return {k.strip(): v.strip() for k, v in pary if k.strip() and v.strip()}


def liczby_ciec(tekst: str | None) -> list[float]:
    """--ciecia: sekundy po przecinku; wartość, która nie jest liczbą, to błąd, a nie cięcie pominięte po cichu."""
    out = []
    for x in filter(None, map(str.strip, (tekst or "").split(","))):
        try:
            t = float(x)
        except ValueError:
            t = math.nan
        if not math.isfinite(t):
            raise SystemExit(f"--ciecia: sekundy po przecinku (np. 6.86,19.31), a „{x}” to nie liczba")
        out.append(t)
    return out


def os_filmu(a) -> tuple[float, list[float]]:
    """(fps, cięcia ujęć) z --fps, --ciecia albo --edl (edl.json z ciecie.py: cięcia gotowego filmu)."""
    fps, ciecia = a.fps, liczby_ciec(a.ciecia)
    if a.edl:
        import ciecie
        edl = json.loads(Path(a.edl).read_text(encoding="utf-8"))
        ciecia = (edl.get("wyjscie") or {}).get("ciecia") or ciecie.pozycje_ciec(edl["segmenty"])
        fps = fps or float(edl.get("fps") or 24)
    return float(fps or 24), ciecia


def slowa_z_json(path: Path, a) -> list[list]:
    """Słowa na osi gotowego filmu: z edl.json (słowa źródła przez kawałki filmu; ustawia --edl, gdy go brak)
    albo z listy {start, end, text, podzial?}."""
    d = json.loads(path.read_text(encoding="utf-8"))
    if isinstance(d, dict) and "slowa" in d:
        import ciecie
        a.edl = a.edl or str(path)
        return ciecie.slowa_wyjscia(d["slowa"], (d.get("wyjscie") or {}).get("segmenty") or d["segmenty"])
    return [[float(w["start"]), float(w["end"]), str(w.get("text") or w.get("word")), bool(w.get("podzial"))] for w in d]


def _os_args(ap: argparse.ArgumentParser) -> None:
    ap.add_argument("--fps", type=float, help="klatki na sekundę filmu (domyślnie z edl.json albo 24)")
    ap.add_argument("--ciecia", help="cięcia ujęć w sekundach osi, po przecinku")
    ap.add_argument("--edl", help="edl.json z ciecie.py: cięcia i fps gotowego filmu")
    ap.add_argument("--prog", type=float, default=2.0, help="dopuszczalny odsetek napisów z błędami (%%)")
    ap.add_argument("-o", help="zapisz ułożone napisy jako SRT")


def raport(napisy: list[dict], fps: float, ciecia: list[float], a, glos: list[dict] | None = None,
           slowa: list[list] | None = None) -> int:
    r = wl.ed.sprawdz_napisy(napisy, fps, ciecia, slowa)
    if glos is not None:
        r["glosariusz"] = glos
    if a.o:
        Path(a.o).write_text(wl.ed.to_srt(napisy), encoding="utf-8")
        r["srt"] = Path(a.o).as_posix()
    print(json.dumps(r, ensure_ascii=False, indent=1))
    return int(r["odsetek"] > a.prog or bool(glos))


def cmd_sprawdz(argv: list[str]) -> int:
    ap = argparse.ArgumentParser(prog="napisy.py sprawdz", description="Kontrola napisów wg zasad Netflix.")
    ap.add_argument("plik", help="SRT, edl.json z ciecie.py albo JSON słów")
    ap.add_argument("--slowa", help="SRT: słowa z czasem (JSON albo edl.json) do tempa mowy (ostrzeżenie szybka_mowa)")
    _os_args(ap)
    a = ap.parse_args(argv)
    p = Path(a.plik)
    if p.suffix.lower() == ".srt":
        slowa = slowa_z_json(Path(a.slowa), a) if a.slowa else None
        fps, ciecia = os_filmu(a)
        return raport(wl.ed.parse_srt(p.read_text(encoding="utf-8", errors="replace")), fps, ciecia, a, slowa=slowa)
    slowa = slowa_z_json(p, a)
    fps, ciecia = os_filmu(a)
    return raport(wl.ed.lines_from_words(slowa, fps=fps, ciecia=ciecia), fps, ciecia, a)


def cmd_tlumaczenie(argv: list[str]) -> int:
    ap = argparse.ArgumentParser(prog="napisy.py tlumaczenie", description="Przekład napisów w czasie oryginału.")
    ap.add_argument("zrodlo", help="SRT oryginału")
    ap.add_argument("przeklad", help="txt (bloki rozdzielone pustą linią) albo JSON (lista tekstów)")
    ap.add_argument("--glosariusz")
    _os_args(ap)
    a = ap.parse_args(argv)
    zr = wl.ed.parse_srt(Path(a.zrodlo).read_text(encoding="utf-8", errors="replace"))
    tekst = Path(a.przeklad).read_text(encoding="utf-8")
    teksty = ([str(x) for x in json.loads(tekst)] if a.przeklad.lower().endswith(".json")
              else [b.strip() for b in re.split(r"\n\s*\n", tekst.strip()) if b.strip()])
    fps, ciecia = os_filmu(a)
    try:
        napisy = wl.ed.napisy_przelozone(zr, teksty, fps=fps, ciecia=ciecia)
    except ValueError as e:
        raise SystemExit(str(e)) from e
    glos = (wl.ed.bledy_glosariusza([x["text"] for x in zr], teksty, wczytaj_glosariusz(Path(a.glosariusz)))
            if a.glosariusz else None)
    return raport(napisy, fps, ciecia, a, glos)


def main(argv: list[str] | None = None) -> int:
    argv = sys.argv[1:] if argv is None else argv
    if argv[:1] == ["sprawdz"]:
        return cmd_sprawdz(argv[1:])
    if argv[:1] == ["tlumaczenie"]:
        return cmd_tlumaczenie(argv[1:])
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("plik")
    src = ap.add_mutually_exclusive_group()
    src.add_argument("--srt", help="użyj (poprawionego) SRT zamiast transkrypcji")
    src.add_argument("--slowa", help="JSON słów z czasem [{start,end,text,podzial?}] (film.py lektor / narracja / montaz.py transkrypcja)")
    ap.add_argument("--wypal", action="store_true", help="wypal napisy w obraz (MP4)")
    ap.add_argument("--styl", choices=["karaoke", "zwykle"], default="karaoke")
    ap.add_argument("--kolor", default="#FFFFFF")
    ap.add_argument("--akcent", default="#FFD400")
    ap.add_argument("--font", default="Inter")
    ap.add_argument("--font-plik", help="plik fontu marki (TTF/OTF)")
    ap.add_argument("--pozycja", choices=["dol", "srodek", "gora"], default="dol")
    ap.add_argument("--platforma", choices=sorted([*wl.STREFY_UI, *wl.STREFY_PLATFORMY]),
                    help="pion: napisy nad strefą tej platformy (domyślnie nad najciaśniejszą)")
    ap.add_argument("--male", action="store_true", help="bez WIELKICH LITER")
    ap.add_argument("--rozmiar", type=float, default=1.0)
    args = ap.parse_args(argv)
    wl.need("ffmpeg")
    video = Path(args.plik)
    if not video.exists():
        raise SystemExit(f"Brak pliku: {video}")
    if args.slowa:
        words = [wl.Word(float(w["start"]), float(w["end"]), str(w.get("text") or w.get("word")), bool(w.get("podzial")))
                 for w in json.loads(Path(args.slowa).read_text(encoding="utf-8"))]
    elif args.srt:
        words = wl.words_from_lines(wl.parse_srt(Path(args.srt).read_text(encoding="utf-8")))
    else:
        words = wl.transcribe_words(video)
    if not words:
        raise SystemExit("Brak słów (cisza albo pusty SRT).")
    info = wl.probe(video)["video"] or {}
    srt_out = video.with_suffix(".srt")
    if not args.srt or Path(args.srt).resolve() != srt_out.resolve():
        srt_out.write_text(wl.build_srt(words, fps=info.get("fps") or 24), encoding="utf-8")
    w, h = info.get("width") or 1080, info.get("height") or 1920
    style = wl.SubStyle(styl=args.styl, font=args.font, kolor=args.kolor, akcent=args.akcent, pozycja=args.pozycja,
                        wielkie=not args.male, rozmiar=args.rozmiar)
    ass = video.with_suffix(".ass")
    pion = wl.napisy_w_pionie(w, h, args.platforma)
    ass.write_text(wl.build_ass(w, h, words, style, dol_px=pion.get("dol"), fps=info.get("fps") or 24), encoding="utf-8")
    result = {"srt": Path(srt_out).as_posix(), "ass": Path(ass).as_posix(), "slowa": len(words)}
    if args.wypal:
        out = video.with_name(video.stem + ".napisy.mp4")
        with tempfile.TemporaryDirectory(prefix="jarvo-napisy-") as tmp:
            shutil.copy2(ass, Path(tmp) / "n.ass")
            extra = wl.opcja_fontsdir()          # natywnie Inter z instalacji Jarva; w obrazie fontconfig systemu
            if args.font_plik:
                (Path(tmp) / "fonts").mkdir()
                shutil.copy2(args.font_plik, Path(tmp) / "fonts")
                extra = ":fontsdir=fonts"
            audio = ["-c:a", "copy"] if wl.probe(video)["audio"] else []
            vf = wl.z_sdr(wl.sdr(video), f"ass=n.ass{extra}")      # film HDR: napisy na obrazie po przeliczeniu
            kod = wl.ed.koder_wideo(19)
            wl.run(["ffmpeg", "-y", *kod.wejscie, "-i", str(video.resolve()), "-vf", kod.obraz(f"{vf},{wl.TV_RANGE}"),
                    *kod.wyjscie, *audio, "-movflags", "+faststart", str(out.resolve())], cwd=Path(tmp))
        result["wideo"] = str(out)
    print(json.dumps(result, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    sys.exit(main())
