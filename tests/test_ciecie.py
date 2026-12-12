"""Cięcie nagrań Wideografa (ciecie.py): edl.json z transkrypcji słowo po słowie, edycja tekstem, złożenie, projekt."""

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
C = load_script("profiles/jarvo-wideo/scripts/ciecie.py")
E = C.ed                                                     # plan i krawędzie: hq/plugin/edytor.py, wspólne z HQ

# „nagranie”: przywitanie, pauza 2 s, urwane podejście, drugie pełne, „yyy”, zdanie w ciągłej mowie (słowa stykają się)
WORDS = [[0.5, 0.8, "Cześć,"], [0.8, 1.0, "tu"], [1.0, 1.4, "Jarvo."],
         [3.4, 3.8, "Dzisiaj"], [3.8, 4.2, "pokażę"], [4.2, 4.4, "wam"],
         [5.2, 5.6, "Dzisiaj"], [5.6, 6.0, "pokażę"], [6.0, 6.2, "wam,"], [6.2, 6.4, "jak"], [6.4, 7.0, "montować."],
         [7.3, 7.6, "yyy"], [7.7, 8.0, "Potem"], [8.0, 8.4, "cięcie"], [8.4, 8.5, "na"], [8.5, 9.0, "granicy."]]
DUR = 10.0


def edl(words=WORDS, **kw):
    return C.nowy_edl("/tmp/nagranie.mp4", DUR, 25, [list(w) for w in words],
                      E.plan_decyzji([list(w) for w in words], DUR, **kw), {})


def test_krawedz_zapas_z_przerwy_i_ciasno():
    w = [[1.0, 1.5, "a"], [1.6, 2.0, "b"], [3.0, 3.4, "c"], [3.42, 3.8, "d"]]
    assert E.krawedz_po(w, 0, 5.0) == (1.55, False)          # połowa przerwy 100 ms
    assert E.krawedz_po(w, 1, 5.0) == (2.2, False)           # przerwa 1 s: zapas najwyżej 200 ms
    assert E.krawedz_przed(w, 2, 5.0) == (2.8, False)
    assert E.krawedz_po(w, 2, 5.0) == (3.41, True)           # przerwa 20 ms: środek i uwaga
    od, do = E.zakres_ciszy(w, 1, 5.0)
    assert (od, do) == (2.2, 2.8)                            # ćwierć przerwy, najwyżej 200 ms z każdej strony


def test_plan_cisza_dubel_krawedzie_na_granicy_slowa():
    e = edl()
    rodzaje = [d["rodzaj"] for d in e["decyzje"]]
    assert rodzaje.count("dubel") == 1 and "wypelniacz" not in rodzaje
    dub = next(d for d in e["decyzje"] if d["rodzaj"] == "dubel")
    assert dub["slowa"] == [3, 5] and dub["tekst"] == "Dzisiaj pokażę wam" and "słowa 6" in dub["powod"]
    assert all(d["powod"] and d["tekst"] and "id" in d for d in e["decyzje"])
    assert C.usuniete(e) == {3, 4, 5}                        # zostaje ostatnie podejście
    assert E.w_slowie(e["slowa"], e["segmenty"], DUR) == [] and e["wynik"]["krawedzie_w_slowie"] == 0
    zostaja = [w for i, w in enumerate(e["slowa"]) if i not in C.usuniete(e)]
    for a, b in e["segmenty"]:
        for kraw, przed in ((a, False), (b, True)):
            if 0 < kraw < DUR:
                odl = min((kraw - w[1]) if przed else (w[0] - kraw) for w in zostaja
                          if ((kraw - w[1]) if przed else (w[0] - kraw)) >= 0)
                assert 0.03 <= odl <= 0.2 + 1e-9
    assert e["segmenty"][0][0] == 0.0                        # cisza 0,5 s na początku nie przekracza progu
    e2 = C.nowy_edl("/tmp/n.mp4", DUR, 25, [[a + 1, b + 1, t] for a, b, t in WORDS[:3]],
                    E.plan_decyzji([[a + 1, b + 1, t] for a, b, t in WORDS[:3]], DUR), {})
    assert e2["segmenty"][0][0] == pytest.approx(1.3)        # cisza 1,5 s: ćwierć to 375 ms → zapas 200 ms
    assert e["wynik"]["wyciete_s"] > 3


def test_dubel_jednym_slowem_w_srodku_frazy_i_bez_falszywych():
    w = [[0.0, 0.5, "Najpierw"], [1.2, 1.6, "Najpierw"], [1.6, 2.0, "transkrypcja."]]
    assert [d["slowa"] for d in E.plan_decyzji(w, 3.0) if d["rodzaj"] == "dubel"] == [[0, 0]]
    w = [[0.0, 0.3, "pokażę"], [0.3, 0.5, "wam,"], [0.5, 0.8, "pokażę"], [0.8, 1.0, "wam"], [1.0, 1.3, "jak"]]
    d = [d for d in E.plan_decyzji(w, 2.0) if d["rodzaj"] == "dubel"]
    assert d[0]["slowa"] == [0, 1] and d[0]["uwaga"].startswith("ciasno")
    w = [[0.0, 0.2, "Na"], [0.2, 0.6, "końcu."], [1.5, 1.7, "Na"], [1.7, 2.2, "początku."]]
    assert not [d for d in E.plan_decyzji(w, 3.0) if d["rodzaj"] == "dubel"]


def test_dubel_z_poprawka_slowa_i_audyt_zlaczy():
    """12.12 (za Scarlet, MIT): powtórka z jednym słowem dodanym albo pominiętym to dalej dubel, a po cięciu audyt
    mówi, co słychać: słowo zagrane dwa razy przez złącze, kawałek między cięciami jak jąkanie, cisza, która została."""
    dodane = [[0.0, 0.3, "Jak"], [0.3, 0.6, "działa"], [0.6, 1.0, "zegarek."],
              [1.6, 1.9, "Jak"], [1.9, 2.3, "naprawdę"], [2.3, 2.6, "działa"], [2.6, 3.0, "zegarek."]]
    assert [d["slowa"] for d in E.plan_decyzji(dodane, 4.0) if d["rodzaj"] == "dubel"] == [[0, 2]]
    pominiete = [[0.0, 0.2, "W"], [0.2, 0.4, "tym"], [0.4, 0.8, "filmie"], [0.8, 1.3, "zobaczycie."],
                 [2.0, 2.2, "W"], [2.2, 2.6, "filmie"], [2.6, 3.1, "zobaczycie"], [3.1, 3.6, "wszystko."]]
    assert [d["slowa"] for d in E.plan_decyzji(pominiete, 4.0) if d["rodzaj"] == "dubel"] == [[0, 3]]
    w_srodku = [[0.0, 0.2, "to"], [0.2, 0.4, "jest"], [0.4, 0.8, "dobry"], [0.8, 1.0, "to"], [1.0, 1.2, "jest"],
                [1.2, 1.6, "bardzo"], [1.6, 2.0, "dobry"], [2.0, 2.5, "aparat."]]
    assert [d["slowa"] for d in E.plan_decyzji(w_srodku, 3.0) if d["rodzaj"] == "dubel"] == [[0, 2]]
    nowe_zdanie = [[0.0, 0.3, "Na"], [0.3, 0.7, "końcu."], [1.5, 1.7, "Potem"], [1.7, 2.2, "początek."]]
    assert not [d for d in E.plan_decyzji(nowe_zdanie, 3.0) if d["rodzaj"] == "dubel"]
    slowa = [[0.0, 0.4, "Dzień"], [0.4, 0.8, "dobry,"], [0.8, 1.2, "dzisiaj"], [1.3, 1.6, "kawa."],
             [1.7, 1.9, "No."], [2.0, 2.2, "Ok."], [2.4, 2.8, "kawa"], [2.8, 3.2, "jest"], [5.2, 5.6, "dobra."]]
    audyt = E.audyt_zlaczy(slowa, [[0.0, 1.65], [2.35, 6.0]], 6.0)      # wycięte „No. Ok.”: „kawa” dwa razy
    assert [a["rodzaj"] for a in audyt] == ["powtorzenie", "cisza"], audyt
    assert "kawa" in audyt[0]["opis"] and audyt[0]["slowo"] == 6 and audyt[1]["sek"] == 2.0
    audyt = E.audyt_zlaczy(slowa, [[0.0, 1.65], [1.95, 2.25], [2.35, 6.0]], 6.0)   # zostaje samo „Ok.”
    assert [a["rodzaj"] for a in audyt] == ["krotki_kawalek", "cisza"] and audyt[0]["sek"] == 0.3
    e = edl()
    assert e["wynik"]["audyt"] == [] and "⚠" not in C.tekst(e)


def test_wypelniacze_tylko_na_zyczenie():
    assert "wypelniacz" not in [d["rodzaj"] for d in edl()["decyzje"]]
    e = edl(wypelniacze=True)
    assert 11 in C.usuniete(e) and E.w_slowie(e["slowa"], e["segmenty"], DUR) == []


def test_dociagnij_granice_do_ciszy():
    w = [[1.0, 1.5, "a"], [1.5, 2.0, "b"], [3.0, 3.5, "c"]]
    out = E.dociagnij(w, [[1.9, 3.05], [3.6, 4.0]])
    assert out[1] == [1.5, 1.9, "b"]                         # koniec słowa na początku ciszy
    assert out[2] == [3.05, 3.6, "c"]                        # początek na końcu ciszy, koniec dociągnięty do ciszy
    assert out[0] == [1.0, 1.5, "a"]                         # słowa stykające się bez ciszy zostają


def test_mowa_json_ma_ten_sam_plan_co_ciecie():
    """Edytor HQ (speech_data → <src>.mowa.json) i ciecie.py plan liczą to samo: słowa dociągnięte do ciszy, cisza
    od progu suwaka (pole `przerwa`), duble i krawędzie każdego słowa."""
    surowe = [[a, b + 0.08, t] for a, b, t in WORDS]          # ASR kończy słowa za późno, w ciszy
    cisze = [[0.0, 0.5], [1.4, 3.4], [4.4, 5.2], [7.0, 7.3], [9.0, 10.0]]
    mowa = E.speech_data(surowe, [], DUR, cisze)
    assert mowa["v"] == 2 and mowa["words"][2] == [1.0, 1.4, "Jarvo."] and mowa["silences"] == [[0.0, 0.5], [1.4, 3.4], [4.4, 5.2], [9.0, 10.0]]
    klucz = lambda d: (d["rodzaj"], d.get("slowa"), d.get("po_slowie"), d["od"], d["do"])   # noqa: E731
    z_edytora = [klucz(d) for d in mowa["plan"] if d["rodzaj"] == "dubel" or d["rodzaj"] == "cisza" and d["przerwa"] > 0.5]
    z_ciecia = [klucz(d) for d in E.plan_decyzji(mowa["words"], DUR, 0.5, True, False)]
    assert z_edytora == z_ciecia and ("dubel", [3, 5], None, 1.6, 5.0) in z_ciecia
    for k, (p, q, c) in enumerate(mowa["krawedzie"]):
        assert (p, bool(c & 1)) == E.krawedz_przed(mowa["words"], k, DUR)
        assert (q, bool(c & 2)) == E.krawedz_po(mowa["words"], k, DUR)
    assert E.speech_data(surowe, [[2.0, 3.0]], DUR)["v"] == 1           # bez pomiaru ciszy: słowa z ASR bez zmian


def test_edycja_tekstem_usun_i_przywroc(tmp_path):
    p = tmp_path / "edl.json"
    e = edl()
    C.zapisz(p, e)
    assert C.main(["usun", str(p), "--slowa", "13-14", "--powod", "zbędne"]) == 0
    e = json.loads(p.read_text(encoding="utf-8"))
    r = next(d for d in e["decyzje"] if d["rodzaj"] == "reczne")
    assert r["slowa"] == [13, 14] and r["powod"] == "zbędne" and r["uwaga"].startswith("ciasno")
    assert {13, 14} <= C.usuniete(e) and e["wynik"]["krawedzie_w_slowie"] == 0
    txt = C.tekst(e)
    assert f"[-#{r['id']} reczne 13:cięcie 14:na -]" in txt and "[-#2 dubel" in txt.splitlines()[1]
    assert C.main(["przywroc", str(p), "--slowa", "14"]) == 0
    e = json.loads(p.read_text(encoding="utf-8"))
    assert 14 not in C.usuniete(e) and 13 in C.usuniete(e)
    dub = next(d for d in e["decyzje"] if d["rodzaj"] == "dubel")
    assert C.main(["przywroc", str(p), "--decyzja", str(dub["id"])]) == 0
    assert not {3, 4, 5} & C.usuniete(json.loads(p.read_text(encoding="utf-8")))


def test_czasy_slow_na_osi_wyjscia():
    segs = [[0.3, 1.6], [5.0, 7.2]]
    w = [[0.5, 0.8, "a"], [1.0, 1.4, "b"], [3.4, 3.8, "x"], [5.2, 5.6, "c"]]
    assert C.slowa_wyjscia(w, segs) == [[0.2, 0.5, "a"], [0.7, 1.1, "b"], [1.5, 1.9, "c"]]
    assert C.pozycje_ciec(segs) == [1.3]


def test_projekt_edytora_ma_segmenty_jako_klipy():
    e = edl()
    proj = C.projekt_z_edl(e, {"w": 3840, "h": 2160, "fps": 29.97, "duration": DUR})
    assert proj["canvas"] == {"w": 1920, "h": 1080, "fps": 30}
    assert [[c["in"], c["out"]] for c in proj["clips"]] == C.segmenty_klatek(e["segmenty"], 29.97, DUR)
    assert all(c["src"] == "/tmp/nagranie.mp4" and c["kind"] == "video" for c in proj["clips"])
    assert sum(b - a for a, b in e["segmenty"]) == pytest.approx(e["wynik"]["po_s"], abs=0.01)
    assert C.ed.layout_clips(proj["clips"])[-1][2] == pytest.approx(e["wynik"]["po_s"], abs=len(proj["clips"]) / 29.97)
    assert [d["id"] for d in proj["ciecia_tekstu"]] == [d["id"] for d in e["decyzje"]]
    assert all(d["src"] == "/tmp/nagranie.mp4" and "od" in d and "aktywna" in d for d in proj["ciecia_tekstu"])


@pytest.mark.skipif(not (shutil.which("ffmpeg") and shutil.which("ffprobe")), reason="brak FFmpeg")
def test_zloz_film_slowa_i_mowa(tmp_path, monkeypatch):
    monkeypatch.setenv("JARVO_WIDEO_KODER", "cpu")
    src = tmp_path / "nagranie.mp4"
    subprocess.run(["ffmpeg", "-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=s=160x90:r=25:d=4", "-f", "lavfi",
                    "-i", "sine=f=300:d=4:r=48000", "-threads", "2", "-c:v", "libx264", "-preset", "ultrafast",
                    "-c:a", "aac", "-shortest", str(src)], check=True)
    w = [[0.2, 0.8, "jeden"], [2.4, 3.0, "dwa"]]
    e = C.nowy_edl(str(src), 4.0, 25, w, E.plan_decyzji(w, 4.0), {})
    p = tmp_path / "edl.json"
    C.zapisz(p, e)
    out = tmp_path / "film.mp4"
    assert C.main(["zloz", str(p), "-o", str(out)]) == 0
    e = json.loads(p.read_text(encoding="utf-8"))
    po = e["wynik"]["po_s"]
    assert C.wl.duration(out) == pytest.approx(po, abs=0.08)
    assert e["wyjscie"]["ciecia"] == C.pozycje_ciec(e["wyjscie"]["segmenty"]) and len(e["wyjscie"]["ciecia"]) == 1
    slowa = json.loads((tmp_path / "film.slowa.json").read_text(encoding="utf-8"))
    assert [x["text"] for x in slowa] == ["jeden", "dwa"] and slowa[1]["start"] < po
    assert json.loads((tmp_path / "film.mowa.json").read_text(encoding="utf-8"))["words"][1][2] == "dwa"
    assert C.main(["projekt", str(p)]) == 0
    proj = json.loads((tmp_path / "film.edycja.json").read_text(encoding="utf-8"))
    assert len(proj["clips"]) == 2 and len(proj["ciecia_tekstu"]) == len(e["decyzje"]) and "ciecie" in proj


# słowa z testu t_d9f814cb (ciecie.slowa.json): „the Z V One or the Z V E ten.” = ZV-1 i ZV-E10
SLOWA_ZV = [[25.589, 25.749, "to"], [25.749, 25.829, "the"], [25.829, 26.024, "Z"], [26.229, 26.424, "V"],
            [26.469, 26.709, "One"], [26.709, 26.869, "or"], [26.869, 27.029, "the"], [27.029, 27.224, "Z"],
            [27.349, 27.544, "V"], [27.589, 27.784, "E"], [27.909, 28.329, "ten."], [28.549, 28.789, "If"],
            [28.789, 28.949, "you"]]


def test_wypelniacz_w_literowanej_nazwie_zostaje_z_powodem():
    plan = E.plan_decyzji(SLOWA_ZV, 30.0, wypelniacze=True)
    wyp = [d for d in plan if d["rodzaj"] == "wypelniacz"]
    assert len(wyp) == 1 and wyp[0]["slowa"] == [9, 9] and wyp[0]["aktywna"] is False
    assert "literowana nazwa" in wyp[0]["wstrzymana"]
    e = C.nowy_edl("/tmp/n.mp4", 30.0, 24, [list(w) for w in SLOWA_ZV], plan, {})
    assert 9 not in C.usuniete(e)
    assert f"9:E ⟨#{wyp[0]['id']} wypelniacz wstrzymany: nie wycięte automatem" in C.tekst(e)
    # kontrprzykład: zwykłe „e” między słowami z pauzą, także obok jednej litery, dalej wycinane
    for slowa in ([[0.0, 0.4, "Plan"], [0.4, 0.6, "A,"], [1.0, 1.3, "e"], [1.8, 2.2, "potem"], [2.2, 2.6, "dalej."]],
                  [[0.0, 0.2, "I"], [0.25, 0.45, "e"], [0.5, 0.9, "think"]]):
        d = next(d for d in E.plan_decyzji(slowa, 3.0, wypelniacze=True) if d["rodzaj"] == "wypelniacz")
        assert d["aktywna"] and "wstrzymana" not in d


def test_projekt_pion_napisy_nad_strefa_interfejsu():
    e = edl()
    slowa = [[0.2, 0.6, "Cześć,"], [0.6, 0.9, "tu"], [0.9, 1.4, "Jarvo."], [2.0, 2.5, "Dzisiaj"], [2.5, 3.0, "pokażę"],
             [3.0, 3.3, "wam,"], [3.3, 3.5, "jak"], [3.5, 4.1, "montować"], [4.1, 4.6, "nagrania."]]
    info = {"w": 1280, "h": 720, "fps": 24, "duration": DUR}
    for pf, granica, bok in ((None, 1920 * (1 - 0.35), 0.13), ("tiktok", 1920 * (1 - 0.252), 0.13),
                             ("ig-reel", 1920 * (1 - 0.35), 0.06)):   # bez platformy: dół Reels, pasek przycisków TikToka
        proj = C.projekt_z_edl(e, info, pion=True, x=0.4, slowa=slowa, platforma=pf)
        assert proj["canvas"]["w"] == 1080 and proj["canvas"]["h"] == 1920 and proj["format"] == "9:16"
        assert all(c["fit"] == "cover" and c["fx"] == 0.4 for c in proj["clips"])
        assert len(proj["texts"]) >= 2 and all(t["cap"] and t["hl"] for t in proj["texts"])
        for t in proj["texts"]:      # dół dwóch wierszy napisu (krój 58 px, wiersz 1,18 i obrys) nad strefą
            assert t["y"] * 1920 + 1.28 * t["size"] <= granica - 0.01 * 1920 + 1
            assert (1 - t["maxw"]) / 2 >= bok - 1e-9
    assert C.projekt_z_edl(e, info, pion=True, rozmyte=True)["clips"][0]["fit"] == "blur"
    poziom = C.projekt_z_edl(e, info, slowa=slowa)
    assert poziom["format"] == "orig" and poziom["texts"][0]["y"] == 0.84    # poziom: bez stref platform
    nap = C.wl.napisy_w_pionie(1080, 1920)                                     # napisy.py --wypal: to samo źródło
    ass = C.wl.build_ass(1080, 1920, [C.wl.Word(0.0, 1.0, "a")], C.wl.SubStyle(), dol_px=nap["dol"])
    margines = int(next(r for r in ass.splitlines() if r.startswith("Style: Napisy")).split(",")[-2])
    assert nap["granica"] == 1248 and 1920 - margines < nap["granica"]


def _nagranie_z_klikami(path: Path, fps: int, dur: float) -> None:
    """Obraz z błyskiem i dźwięk z klikiem co sekundę (na tle cichego szumu, żeby korelacja miała co łapać)."""
    subprocess.run(["ffmpeg", "-v", "error", "-y", "-f", "lavfi", "-i",
                    f"color=c=black:s=160x90:r={fps}:d={dur},drawbox=c=white:t=fill:enable='lt(mod(t,1),{0.5 / fps})'",
                    "-f", "lavfi", "-i", f"anoisesrc=d={dur}:c=pink:a=0.05:r=48000:s=7",
                    "-f", "lavfi", "-i", f"aevalsrc='if(lt(mod(t,1),0.005),0.8,0)':s=48000:d={dur}",
                    "-filter_complex", "[1:a][2:a]amix=inputs=2:normalize=0[a]", "-map", "0:v", "-map", "[a]",
                    "-threads", "2", "-c:v", "libx264", "-preset", "ultrafast", "-c:a", "aac", "-b:a", "128k",
                    str(path)], check=True)


@pytest.mark.skipif(not (shutil.which("ffmpeg") and shutil.which("ffprobe")), reason="brak FFmpeg")
@pytest.mark.parametrize("fps", [24, 30])
def test_zloz_bez_dryfu_obrazu_i_dzwieku(tmp_path, monkeypatch, fps):
    pytest.importorskip("numpy")
    monkeypatch.setenv("JARVO_WIDEO_KODER", "cpu")
    src = tmp_path / "nagranie.mp4"
    _nagranie_z_klikami(src, fps, 12.0)
    wyc = [(0.913, 1.377), (2.519, 3.141), (4.287, 4.733), (5.861, 6.409), (7.437, 7.981), (9.113, 9.557)]
    dec = [{"id": n, "rodzaj": "reczne", "od": a, "do": b, "aktywna": True} for n, (a, b) in enumerate(wyc, 1)]
    w = [[1.5, 1.9, "a"], [10.2, 10.6, "b"]]
    e = C.nowy_edl(str(src), 12.0, fps, w, dec, {})
    p, out = tmp_path / "edl.json", tmp_path / "film.mp4"
    C.zapisz(p, e)
    assert C.main(["zloz", str(p), "-o", str(out)]) == 0
    e = json.loads(p.read_text(encoding="utf-8"))
    segs = e["wyjscie"]["segmenty"]
    assert len(segs) == 7
    for a, b in segs:                                            # granice na siatce klatek
        assert a * fps == pytest.approx(round(a * fps), abs=1e-3) and b * fps == pytest.approx(round(b * fps), abs=1e-3)
    dr = C.dryf(src, out, segs)                                  # ms, ostatni kawałek po 6 cięciach
    assert dr[-1] is not None and all(abs(x) < 500 / fps for x in dr if x is not None)
    T = sum(b - a for a, b in segs[:-1])                          # słowa liczone z tych samych granic
    slowa = json.loads((tmp_path / "film.slowa.json").read_text(encoding="utf-8"))
    assert slowa[-1]["start"] == pytest.approx(T + 10.2 - segs[-1][0], abs=0.001)
    k = tmp_path / "kontrola.json"
    C.wl.write_json(k, {"qa": {"ok": True}})
    C.main(["sprawdz", str(p), "--kontrola", str(k)])
    kon = json.loads(k.read_text(encoding="utf-8"))
    assert kon["qa"] == {"ok": True} and kon["ciecie"]["dryf"]["max_ms"] < 500 / fps and "problem" not in kon["ciecie"]["dryf"]
