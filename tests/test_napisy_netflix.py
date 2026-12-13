"""Napisy wg zasad Netflix (edytor.lines_from_words): łamanie po znaczeniu, tempo czytania, czas, przerwa, cięcia."""

from __future__ import annotations

import importlib.util
from pathlib import Path

from conftest import load_script

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("edytor_napisy", ROOT / "hq" / "plugin" / "edytor.py")
ed = importlib.util.module_from_spec(spec)
spec.loader.exec_module(ed)

FPS = 25.0


def mowa(tekst: str, od: float = 0.0, znakow_na_s: float = 14.0, odstep: float = 0.04) -> list[list]:
    """Słowa z czasem jak z transkrypcji: długość słowa z liczby znaków, krótki odstęp między słowami."""
    out, t = [], od
    for s in tekst.split():
        d = (len(s) + 1) / znakow_na_s
        out.append([round(t, 3), round(t + d - odstep, 3), s])
        t += d
    return out


def konce_linii(napisy: list[dict]) -> list[str]:
    """Ostatnie słowa linii, po których coś jeszcze następuje (w napisie albo w następnym napisie)."""
    linie = [ln for x in napisy for ln in x["text"].split("\n")]
    return [ln.split()[-1] for ln in linie[:-1]]


def test_polskie_lamanie_bez_przyimka_i_spojnika_na_koncu_linii():
    tekst = ("Dzisiaj pokażę wam, jak nagrać dobry film w domu i z telefonu, a potem jak go zmontować w edytorze, "
             "o którym mówiłem u siebie na kanale. Zaczynamy od światła.")
    napisy = ed.lines_from_words(mowa(tekst), fps=FPS)
    assert " ".join(" ".join(x["text"].split()) for x in napisy) == tekst
    assert all(len(ln) <= 42 for x in napisy for ln in x["text"].split("\n"))
    assert all(len(x["text"].split("\n")) <= 2 for x in napisy)
    zle = [s for s in konce_linii(napisy) if ed._rdzen(s) in ed.NIE_NA_KONCU and not s.endswith(",")]
    assert zle == []                                    # ani „w”, „z”, „i”, „a”, „o”, „u” na końcu linii
    assert napisy[-1]["text"] == "Zaczynamy od światła."  # nowe zdanie = nowy napis
    assert ed.sprawdz_napisy(napisy, FPS)["z_bledami"] == 0
    # zawahanie po przyimku (1,2 s) nie urywa frazy, ta sama pauza po pełnym słowie kończy napis
    wahanie = mowa("Poszedłem do") + mowa("sklepu po chleb.", 2.2)
    assert [x["text"] for x in ed.lines_from_words(wahanie, fps=FPS)] == ["Poszedłem do sklepu po chleb."]
    pauza = mowa("Poszedłem tam") + mowa("wieczorem po chleb.", 2.2)
    assert [x["text"] for x in ed.lines_from_words(pauza, fps=FPS)] == ["Poszedłem tam", "wieczorem po chleb."]


def test_angielskie_lamanie_po_znaczeniu():
    tekst = "I went to the store and bought a new camera for my sister, because she wanted to start a vlog."
    napisy = ed.lines_from_words(mowa(tekst), fps=FPS)
    assert napisy[0]["text"].split("\n")[0].endswith("sister,") or all(
        ed._rdzen(s) not in ed.NIE_NA_KONCU for s in konce_linii(napisy))
    assert all(ed._rdzen(s) not in {"the", "a", "for", "to", "and", "my"} for s in konce_linii(napisy))
    dwie = ed.lines_from_words(mowa("Now of course vlog styles are all over the place at this point.", 0.0, 12.0), fps=FPS)
    assert [x["text"] for x in dwie] == ["Now of course vlog styles are\nall over the place at this point."]
    krotki = ed.lines_from_words(mowa("Krótki napis."), fps=FPS)
    assert [x["text"] for x in krotki] == ["Krótki napis."]          # mieści się: jedna linia


def test_synchron_z_mowa_tempo_i_minimalny_czas():
    # mowa 16 znaków/s z pauzami: wszystko w limitach, wejście przy słowach, wyjście najwyżej 0,5 s po mowie
    wolna = (mowa("Tutaj mówię spokojnie i wyraźnie, bez pośpiechu.", 0.5, 16.0)
             + mowa("Po krótkiej pauzie mówię dalej o kamerze.", 4.6, 16.0) + mowa("Tak.", 8.0, 16.0))
    napisy = ed.lines_from_words(wolna, fps=FPS)
    assert ed.sprawdz_napisy(napisy, FPS)["z_bledami"] == 0
    for x in napisy:
        assert abs(x["start"] - x["mowa"][0]) <= 0.25 + 0.5 / FPS
        assert x["end"] - x["mowa"][1] <= 0.5 + 0.5 / FPS
        assert x["end"] - x["start"] >= 0.83 - 0.5 / FPS          # „Tak.” w 0,3 s stoi co najmniej 0,83 s
    # mowa 20 znaków/s bez pauz: synchron ważniejszy, więc tempo napisów rośnie ponad 17, ale to ostrzeżenie
    # `szybka_mowa` z tempem napisu i mowy, nie błąd
    tekst = ("This is not meant to be an upgrade to the older model, it is a different camera for a different "
             "person, and if you already own one you can skip it.")
    szybkie = ed.lines_from_words(mowa(tekst, 0.5, 20.0), fps=FPS)
    assert all(abs(x["start"] - x["mowa"][0]) <= 0.25 + 0.5 / FPS for x in szybkie)
    r = ed.sprawdz_napisy(szybkie, FPS)
    assert r["z_bledami"] == 0 and r["szybka_mowa"]["napisy"] >= 1
    assert all(w["cps"] > 17 and w["mowa_cps"] > 17 for w in r["szybka_mowa"]["lista"])


def test_za_szybki_napis_przy_wolnej_mowie_to_blad():
    napis = {"start": 1.0, "end": 2.0, "text": "Ten napis ma za dużo znaków na sekundę"}   # 38 zn./s
    wolno = ed.sprawdz_napisy([{**napis, "mowa": [0.0, 3.0]}], FPS)                      # mówca: 12,7 zn./s
    assert wolno["powody"] == {"cps": 1} and wolno["szybka_mowa"]["napisy"] == 0
    szybko = ed.sprawdz_napisy([{**napis, "mowa": [1.0, 2.0]}], FPS)
    assert szybko["z_bledami"] == 0 and szybko["szybka_mowa"]["lista"][0]["mowa_cps"] == 38.0
    srt = ed.sprawdz_napisy([napis], FPS, slowa=[[1.0, 1.5, "Ten"], [1.5, 2.0, "napis"]])   # SRT: tempo ze słów
    assert srt["szybka_mowa"]["napisy"] == 1
    assert ed.sprawdz_napisy([napis], FPS)["powody"] == {"cps": 1}                       # bez słów: błąd


def test_przerwa_co_najmniej_dwie_klatki_i_domkniecie_krotkiej():
    a = mowa("Pierwsze zdanie tutaj.", 0.0)
    b = mowa("Drugie zdanie zaraz potem.", a[-1][1] + 0.01)       # mowa bez przerwy
    c = mowa("Trzecie po krótkiej pauzie.", 6.0)
    napisy = ed.lines_from_words(a + b + mowa("I tak dalej.", 4.3) + c, fps=FPS)
    przerwy = [round((n["start"] - p["end"]) * FPS, 3) for p, n in zip(napisy, napisy[1:])]
    assert min(przerwy) >= 2 - 0.05
    assert przerwy[0] == 2                              # styk mowy: dokładnie 2 klatki
    assert all(p == 2 or p >= ed.NAPIS_DOMKNIJ for p in przerwy)   # krótsza niż 12 klatek jest domknięta
    assert ed.sprawdz_napisy(napisy, FPS)["powody"].get("przerwa") is None


def test_krotki_napis_przed_cieciem_nie_naklada_sie_na_nastepny():
    """Krótkie słowo tuż przed cięciem i następne w tej samej klatce: drugi napis wchodzi 2 klatki po pierwszym,
    a nie razem z nim (dwa napisy naraz na ekranie i w SRT)."""
    slowa = [[1.0, 1.01, "No."], [1.015, 1.3, "Dzisiaj"], [1.3, 1.6, "opowiem"], [1.6, 1.9, "wam"], [1.9, 2.4, "o"],
             [2.4, 3.0, "montażu."]]
    a, b = ed.lines_from_words(slowa, fps=24, ciecia=[1.012])
    assert (a["text"], b["text"]) == ("No.", "Dzisiaj opowiem wam o montażu.")
    assert b["start"] - a["end"] >= 2 / 24 - 1e-3


def test_karaoke_w_ciaglej_mowie_bez_pustych_klatek_a_zwykle_z_przerwa():
    """Ciągła mowa: napisy w jednej linii (karaoke, rolki) stykają się bez pustej klatki, zwykłe mają 2 klatki
    przerwy; prawdziwa pauza w mowie zostaje pustym ekranem w obu."""
    slowa = mowa("Dzień dobry, tu Jarvo bez Dockera. Napisy mają polskie znaki i lecą jeden za drugim bez końca.")
    slowa += mowa("Po długiej pauzie dalej.", slowa[-1][1] + 2.0)
    karaoke = ed.lines_from_words(slowa, max_chars=18, max_lines=1, fps=FPS)
    zwykle = ed.lines_from_words(slowa, max_chars=18, fps=FPS)
    przerwy = lambda n: [round((b["start"] - a["end"]) * FPS) for a, b in zip(n, n[1:])]  # noqa: E731
    g = przerwy(karaoke)
    assert len(karaoke) > 3 and sum(1 for x in g if x) == 1 and max(g) > 12, g          # pusto tylko w pauzie
    assert len(zwykle) > 1 and min(przerwy(zwykle)) == ed.NAPIS_PRZERWA


def test_karaoke_wypalane_nie_wychodzi_poza_napis(monkeypatch):
    """Napis krótszy od swojej mowy (granica przesunięta pod następny napis): podświetlenie słowa kończy się z napisem,
    bez zdarzenia ASS stojącego na ekranie razem z następnym napisem."""
    wl = load_script("profiles/jarvo-wideo/scripts/wideo_lib.py", "wideo_lib_karaoke")
    linie = [{"start": 1.0, "end": 1.5, "text": "Raz dwa", "words": [[0.0, 0.3, "Raz"], [0.8, 1.0, "dwa"]]},
             {"start": 1.58, "end": 2.5, "text": "Trzy", "words": [[0.0, 0.5, "Trzy"]]}]
    monkeypatch.setattr(wl.ed, "lines_from_words", lambda *a, **k: linie)
    sek = lambda t: int(t[0]) * 3600 + int(t[2:4]) * 60 + float(t[5:])                                   # noqa: E731
    ass = wl.build_ass(1920, 1080, [wl.Word(1.0, 2.5, "x")], wl.SubStyle(), fps=FPS)
    zdarzenia = [ln.split(",", 9) for ln in ass.splitlines() if ln.startswith("Dialogue: 0,")]
    assert [(sek(z[1]), sek(z[2])) for z in zdarzenia] == [(1.0, 1.5), (1.58, 2.5)]


def test_napis_nie_przechodzi_przez_ciecie():
    slowa = mowa("Kamera leży na stole, a teraz pokazuję ją z bliska w drugim ujęciu.", 0.0)
    ciecie = round((slowa[3][1] + slowa[4][0]) / 2 * FPS) / FPS   # cięcie (na klatce) po „stole,”
    bez = ed.lines_from_words(slowa, fps=FPS)
    assert ed.sprawdz_napisy(bez, FPS, [ciecie])["powody"].get("ciecie") == 1
    napisy = ed.lines_from_words(slowa, fps=FPS, ciecia=[ciecie])
    assert ed.sprawdz_napisy(napisy, FPS, [ciecie])["z_bledami"] == 0
    przed = [x for x in napisy if x["start"] < ciecie]
    assert przed[-1]["text"].endswith("stole,") and przed[-1]["end"] <= ciecie - 2 / FPS + 1e-3
    assert any(abs(x["start"] - ciecie) < 1 / FPS for x in napisy)   # następny napis wchodzi z ujęciem


def test_napisy_wypalane_ta_sama_segmentacja():
    """build_ass (napisy.py --wypal, film.py): zwykłe do dwóch linii mieszczących się w pasie, karaoke w jednej,
    bez przechodzenia przez cięcie ujęcia."""
    wl = load_script("profiles/jarvo-wideo/scripts/wideo_lib.py", "wideo_lib")
    slowa = [wl.Word(a, b, t) for a, b, t in mowa("Kamera leży na stole, a teraz pokazuję ją z bliska w drugim "
                                                    "ujęciu i opowiadam o niej dłużej.", 0.0, 14.0)]
    ciecie = round(slowa[3].end * FPS + 1) / FPS                    # cięcie (na klatce) po „stole,”
    zdarzenia = lambda ass: [ln.split(",", 9) for ln in ass.splitlines() if ln.startswith("Dialogue: 0,")]  # noqa: E731
    sek = lambda t: int(t[0]) * 3600 + int(t[2:4]) * 60 + float(t[5:])                                   # noqa: E731
    zwykle = zdarzenia(wl.build_ass(1080, 1920, slowa, wl.SubStyle(styl="zwykle"), fps=FPS, ciecia=[ciecie]))
    linie = [ln for z in zwykle for ln in z[9].split("\\N")]
    assert any("\\N" in z[9] for z in zwykle) and max(len(ln) for ln in linie) <= 16   # pion: 16 WIELKICH liter
    assert all(not (sek(z[1]) < ciecie - 0.01 < ciecie + 0.01 < sek(z[2])) for z in zwykle)
    karaoke = zdarzenia(wl.build_ass(1920, 1080, slowa, wl.SubStyle(), fps=FPS, ciecia=[ciecie]))
    assert all("\\N" not in z[9] for z in karaoke) and len(karaoke) == len(slowa)   # zdarzenie na słowo, jedna linia


def test_sprawdz_wskazuje_zlamane_limity():
    zle = [{"start": 0.0, "end": 1.0, "text": "To jest zdecydowanie za długa linia napisu dla widza w"},
           {"start": 1.02, "end": 1.3, "text": "Tak"},
           {"start": 2.0, "end": 5.0, "text": "Jedna\nDwie\nTrzy"}]
    r = ed.sprawdz_napisy(zle, FPS, [3.0])
    powody = {x["nr"]: set(x["powody"]) for x in r["lista"]}
    assert powody[1] == {"znaki", "cps", "przerwa", "sierota"}
    assert powody[2] == {"krotki"}
    assert powody[3] == {"linie", "ciecie"}
    assert r["odsetek"] == 100.0


def test_przeklad_w_czasie_oryginalu_i_glosariusz():
    oryginal = [{"start": 1.0, "end": 4.0, "text": "This camera is great."},
                {"start": 4.2, "end": 6.0, "text": "Buy it."}]
    przeklad = ["Ten aparat jest świetny, bo ma dobry obiektyw, stabilizację i bardzo długą pracę na baterii.",
                "Kup go."]
    napisy = ed.napisy_przelozone(oryginal, przeklad, fps=FPS)
    assert napisy[0]["start"] >= 1.0 - 0.25 - 1e-3 and napisy[-1]["text"] == "Kup go."
    assert all(len(ln) <= 42 for x in napisy for ln in x["text"].split("\n"))
    assert sum(x["start"] < 4.1 for x in napisy) == len(napisy) - 1   # przekład pierwszego zostaje w jego czasie
    glos = {"camera": "aparat", "battery": "bateria"}
    assert ed.bledy_glosariusza(["The camera."], ["Ten aparatu nie ma."], glos) == []   # odmiana się liczy
    bledy = ed.bledy_glosariusza(["The camera."], ["Ta kamera."], glos)
    assert [(b["nr"], b["termin"]) for b in bledy] == [(1, "camera")]
