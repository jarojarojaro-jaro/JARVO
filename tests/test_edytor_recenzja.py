"""Recenzja zmian Wideografa w edytorze HQ: projekt.py i typografia.py zapisują zmianę z powodem i stanem przed,
Przed/Po, Odrzuć cofa tylko tę zmianę, Popraw zostawia notatkę, odrzucenia i poprawki stają się regułami przy filmie
i w orzeczeniach skarbca, bez dubli (hq/plugin/edytor.py, wiedza.dodaj_orzeczenie_raz)."""

from __future__ import annotations

import asyncio
import importlib.util
import json
import shutil
import subprocess
import sys
from pathlib import Path

import pytest

from conftest import load_script

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "hq" / "plugin"))
sys.path.insert(0, str(ROOT / "wiedza"))
import edytor as ed  # noqa: E402
import wiedza as w  # noqa: E402


def _skrypt(nazwa: str):
    spec = importlib.util.spec_from_file_location(f"{nazwa}_recenzja", ROOT / "profiles" / "jarvo-wideo" / "scripts" / f"{nazwa}.py")
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


projekt = _skrypt("projekt")
typografia = _skrypt("typografia")


@pytest.fixture()
def film(tmp_path: Path) -> Path:
    return nowy_film(tmp_path)


def nowy_film(katalog: Path) -> Path:
    katalog.mkdir(parents=True, exist_ok=True)
    f = katalog / "film.mp4"
    f.write_bytes(b"\0")
    proj = {"version": 1, "canvas": {"w": 1080, "h": 1920, "fps": 30},
            "clips": [{"id": "c1", "src": str(f), "kind": "video", "in": 0, "out": 4, "speed": 1, "fit": "contain"},
                      {"id": "c2", "src": str(f), "kind": "video", "in": 10, "out": 15, "speed": 1, "fit": "contain"}],
            "texts": [{"id": "t1", "text": "Cześć", "start": 1, "end": 2}], "audio": [],
            "notes": [{"id": "n1", "t": 5, "text": "kadr na twarz", "done": False}]}
    ed.project_path(f).write_text(json.dumps(proj), encoding="utf-8")
    return f


def wczytaj(film: Path) -> dict:
    return json.loads(ed.project_path(film).read_text(encoding="utf-8"))


def bez_wersji(p: dict) -> dict:
    return {k: v for k, v in p.items() if k not in ("rev", "zmienil")}


def test_polecenie_agenta_zapisuje_zmiane_z_powodem_i_stanem_przed(film: Path):
    p0 = wczytaj(film)
    assert projekt.main(["kadr", str(film), "c2", "--wypelnij", "--zoom", "1.2", "--powod", "twarz mówcy w środku kadru"]) == 0
    assert projekt.main(["uwaga", str(film), "n1", "--zrobione", "kadr c2 wypełnia pion"]) == 0   # uwaga to nie zmiana montażu
    (z,) = ed.zmiany_wczytaj(film)
    assert (z["op"], z["powod"], z["status"]) == ("kadr", "twarz mówcy w środku kadru", "czeka")
    assert (z["od"], z["do"]) == (4.0, 9.0)                      # klip c2 na osi
    assert list(z["przed"]) == ["clips"] and list(z["przed"]["clips"]["el"]) == ["c2"]
    assert z["przed"]["clips"]["el"]["c2"] == p0["clips"][1]
    # Przed/Po: fragmenty dają projekt przed zmianą i z powrotem bieżący
    teraz = wczytaj(film)
    przed = ed.zmiana_zastosuj(teraz, z["przed"])
    assert przed["clips"] == p0["clips"] and przed["notes"] == teraz["notes"]
    assert bez_wersji(ed.zmiana_zastosuj(przed, z["po"])) == bez_wersji(teraz)
    # polecenie bez zmiany montażu nie tworzy pozycji; bez --powod właściciel widzi samo polecenie
    projekt.main(["kadr", str(film), "c2", "--wypelnij", "--zoom", "1.2"])
    projekt.main(["tnij", str(film), "c1", "--w", "2"])
    zm = ed.zmiany_wczytaj(film)
    assert [x["op"] for x in zm] == ["kadr", "tnij"] and zm[1]["powod"].startswith("projekt.py tnij ")


def test_odrzuc_cofa_tylko_te_zmiane_i_tworzy_regule(film: Path, capsys, monkeypatch, tmp_path: Path):
    monkeypatch.setenv("JARVO_KNOWLEDGE_DIR", str(tmp_path / "knowledge"))
    projekt.main(["kadr", str(film), "c2", "--wypelnij", "--powod", "pion bez pasów"])
    projekt.main(["tnij", str(film), "c1", "--w", "2", "--powod", "cięcie na oddech"])
    kadr, tnij = ed.zmiany_wczytaj(film)
    r = ed.recenzja_decyzja(film, kadr["id"], "odrzuc", "zostaw pasy, to kadr poziomy z reportażu")
    p = wczytaj(film)
    assert next(c for c in p["clips"] if c["id"] == "c2")["fit"] == "contain"     # kadr cofnięty
    assert [c["id"] for c in p["clips"]][:2] == ["c1", tnij["po"]["clips"]["ids"][1]] and len(p["clips"]) == 3   # cięcie zostaje
    assert p["zmienil"]["kto"] == "hq-recenzja"
    assert [x["status"] for x in r["zmiany"]] == ["odrzucona", "czeka"]
    reguly = (film.parent / ed.RECENZJA_REGULY).read_text(encoding="utf-8")
    assert "Odrzucone w edytorze HQ: kadr „pion bez pasów”: zostaw pasy, to kadr poziomy z reportażu" in reguly
    with pytest.raises(ed.ProjectError):
        ed.recenzja_decyzja(film, kadr["id"], "odrzuc")
    capsys.readouterr()
    projekt.main(["pokaz", str(film)])
    out = capsys.readouterr().out
    assert "ODRZUCONA" in out and "zostaw pasy, to kadr poziomy" in out


def test_odrzuc_cofa_tylko_pola_tej_zmiany(film: Path):
    """Agent kadruje c2, potem go tnie, a właściciel ścisza c2 w edytorze: Odrzuć kadru cofa tylko kadr (bez dubla
    materiału z cięcia, z głośnością właściciela), a podgląd Przed w edytorze (46-recenzja.js) daje ten sam projekt."""
    projekt.main(["kadr", str(film), "c2", "--wypelnij", "--powod", "pion bez pasów"])
    projekt.main(["tnij", str(film), "c2", "--w", "6", "--powod", "cięcie na oddech"])
    p = wczytaj(film)
    p["clips"][1]["volume"] = 0.4                        # właściciel w edytorze HQ
    ed.project_path(film).write_text(json.dumps(p), encoding="utf-8")
    kadr = ed.zmiany_wczytaj(film)[0]
    przed = ed.zmiana_zastosuj(p, kadr["przed"], kadr["po"])
    ed.recenzja_decyzja(film, kadr["id"], "odrzuc")
    c = wczytaj(film)["clips"]
    assert [(x["id"], x["in"], x["out"]) for x in c] == [(x["id"], x["in"], x["out"]) for x in p["clips"]]   # bez dubla
    assert (c[1]["fit"], c[1]["volume"], c[2]["fit"]) == ("contain", 0.4, "cover") and c == przed["clips"]
    if shutil.which("node"):
        js = (ROOT / "hq" / "web" / "src" / "46-recenzja.js").read_text(encoding="utf-8")
        prog = js + f"\nconsole.log(JSON.stringify(zmianaStan({json.dumps(p)}, {json.dumps(kadr['przed'])}, {json.dumps(kadr['po'])})));"
        assert json.loads(subprocess.run(["node", "-e", prog], capture_output=True, text=True, check=True).stdout) == przed


def test_poprawka_wlasciciela_w_trakcie_polecenia_nie_idzie_na_konto_agenta(film: Path, monkeypatch):
    """Efekt liczy się do kilku minut, a właściciel w tym czasie zapisuje poprawkę w edytorze HQ: zmiana agenta to sam
    efekt, więc Odrzuć nie cofa poprawki właściciela."""
    def efekt(f, rodzaj, dl=None, ziarno=1):
        p = wczytaj(f)
        p["texts"][0]["text"] = "Cześć wszystkim"        # zapis z edytora HQ w trakcie liczenia efektu
        ed.project_path(f).write_text(json.dumps(p), encoding="utf-8")
        return {"plik": str(f.parent / "dzwieki" / "efekt-klik-0-1.wav"), "szczyt": 0.1, "dl": 0.5}
    monkeypatch.setattr(projekt, "efekt_kodem", efekt)
    monkeypatch.setattr(projekt.ed, "probe", lambda p: {"ok": True, "duration": 0.5})
    assert projekt.main(["efekt", str(film), "klik", "--na", "3", "--powod", "klik przy liczbie"]) == 0
    (z,) = ed.zmiany_wczytaj(film)
    assert list(z["przed"]) == ["audio"]
    ed.recenzja_decyzja(film, z["id"], "odrzuc")
    p = wczytaj(film)
    assert p["audio"] == [] and p["texts"][0]["text"] == "Cześć wszystkim"


def test_pierwsza_zmiana_filmu_bez_projektu_trafia_do_recenzji(tmp_path: Path, monkeypatch):
    """Film bez projektu (właściciel nie otwierał edytora): polecenie agenta tworzy projekt, a jego zmiana i tak czeka
    na recenzję, Odrzuć zostawia projekt z samego filmu."""
    f = tmp_path / "nowy.mp4"
    f.write_bytes(b"\0")
    monkeypatch.setattr(projekt.ed, "probe", lambda p: {"ok": True, "duration": 10.0, "w": 1920, "h": 1080, "fps": 30})
    assert projekt.main(["dodaj-tekst", str(f), "Hej", "--start", "1", "--koniec", "2", "--powod", "podpis"]) == 0
    (z,) = ed.zmiany_wczytaj(f)
    assert (z["powod"], list(z["przed"])) == ("podpis", ["texts"])
    ed.recenzja_decyzja(f, z["id"], "odrzuc")
    p = wczytaj(f)
    assert p["texts"] == [] and [(c["in"], c["out"]) for c in p["clips"]] == [(0, 10.0)]


@pytest.mark.skipif(not shutil.which("ffmpeg"), reason="brak ffmpeg")
def test_lista_zmian_bez_fragmentow_a_fragmenty_osobno(tmp_path: Path, monkeypatch):
    """/edit/info i odpowiedź na decyzję niosą zmiany bez fragmentów przed i po (przebudowa napisów długiego filmu to
    megabajty przy każdym wczytaniu), a GET /edit/zmiana daje fragmenty jednej zmiany do podglądu Przed/Po."""
    pytest.importorskip("fastapi")
    for k, v in (("HERMES_HOME", str(tmp_path / "hermes")), ("JARVO_PREVIEW_PORT", "0"), ("JARVO_SHARE_KEYS", "0")):
        monkeypatch.setenv(k, v)
    api = load_script("hq/plugin/plugin_api.py", f"jarvo_test_recenzja_api_{tmp_path.name}")
    monkeypatch.setattr(api.ROOTS, "jarvo_dir", tmp_path)
    f = tmp_path / "workspaces" / "film.mp4"                  # workspaces: katalog floty
    f.parent.mkdir()
    subprocess.run(["ffmpeg", "-v", "error", "-y", "-f", "lavfi", "-i", "color=c=blue:s=64x64:r=25:d=1", "-c:v", "libx264",
                    "-pix_fmt", "yuv420p", str(f)], check=True)
    ed.project_path(f).write_text(json.dumps({"canvas": {"w": 1080, "h": 1920, "fps": 30}, "texts": [], "audio": [],
                                              "clips": [{"id": "c1", "src": str(f), "kind": "video", "in": 0, "out": 1}]}),
                                  encoding="utf-8")
    assert projekt.main(["kadr", str(f), "c1", "--wypelnij", "--powod", "pion"]) == 0
    (z,) = asyncio.run(api.edit_info(str(f)))["zmiany"]
    assert (z["powod"], z["status"]) == ("pion", "czeka") and "przed" not in z and "po" not in z
    pelna = ed.zmiany_wczytaj(f)[0]
    stany = asyncio.run(api.edit_zmiana_stany(str(f), z["id"]))
    assert (stany["przed"], stany["po"]) == (pelna["przed"], pelna["po"])
    with pytest.raises(api.HTTPException):
        asyncio.run(api.edit_zmiana_stany(str(f), "zbrak"))

    class Req:
        async def json(self):
            return {"path": str(f), "id": z["id"], "decyzja": "zostaw"}
    r = asyncio.run(api.edit_zmiana(Req()))
    assert r["zmiana"]["status"] == "zostawiona" and all("przed" not in x for x in [r["zmiana"], *r["zmiany"]])


def test_popraw_wymaga_notatki_a_zostaw_nie_tworzy_reguly(film: Path):
    projekt.main(["kadr", str(film), "c2", "--wypelnij", "--powod", "pion"])
    projekt.main(["tnij", str(film), "c1", "--w", "2", "--powod", "oddech"])
    a, b = ed.zmiany_wczytaj(film)
    with pytest.raises(ed.ProjectError):
        ed.recenzja_decyzja(film, a["id"], "popraw", "")
    przed = wczytaj(film)
    r = ed.recenzja_decyzja(film, a["id"], "popraw", "przybliż mocniej, twarz ma wypełnić górę")
    assert r["zmiana"]["status"] == "poprawka" and r["zmiana"]["notatka"].startswith("przybliż mocniej")
    assert wczytaj(film) == przed                                   # projekt bez zmian: poprawkę robi agent
    r = ed.recenzja_decyzja(film, b["id"], "zostaw", regula=lambda *_: pytest.fail("Zostaw nie tworzy reguły"))
    linie = [x for x in (film.parent / ed.RECENZJA_REGULY).read_text(encoding="utf-8").splitlines() if x.startswith("- ")]
    assert len(linie) == 1 and "Do poprawy w edytorze HQ: kadr „pion”: przybliż mocniej" in linie[0]
    assert "regula" not in r


def test_reguly_dzialaja_we_wszystkich_filmach_bez_dubli(tmp_path: Path, monkeypatch, capsys):
    """Ta sama decyzja właściciela drugi raz (ten film albo inny) = licznik w jednej linii orzeczeń Wideografa."""
    sk = w.Skarbiec(tmp_path / "knowledge", tmp_path / "state")
    a, b = nowy_film(tmp_path / "a"), nowy_film(tmp_path / "b")
    wyniki = []
    for f in (a, a, b):                              # agent powtórzył odrzuconą zmianę, potem to samo w innym filmie
        projekt.main(["kadr", str(f), "c2", "--wypelnij", "--powod", "pion bez pasów"])
        z = ed.zmiany_wczytaj(f)[-1]
        wyniki.append(ed.recenzja_decyzja(f, z["id"], "odrzuc", "zostaw pasy",
                                          lambda t, zr: w.dodaj_orzeczenie_raz(sk, "jarvo-wideo", t, zr))["regula"])
    assert [(r["film"], r["skarbiec"]) for r in wyniki] == [(1, 1), (2, 2), (1, 3)]
    (linia,) = w.linie_orzeczen(sk, "orzeczenia/jarvo-wideo")
    assert "Odrzucone w edytorze HQ: kadr „pion bez pasów”: zostaw pasy (×3). (źródło: edytor HQ, film film.mp4;" in linia
    assert linia.rsplit("; zapis=", 1)[-1].removesuffix(")").isdigit()
    assert (a.parent / ed.RECENZJA_REGULY).read_text(encoding="utf-8").count("zostaw pasy (×2)") == 1
    # inna decyzja to nowa linia; błąd skarbca nie cofa decyzji, reguła zostaje przy filmie
    projekt.main(["tnij", str(b), "c1", "--w", "2", "--powod", "oddech"])
    z = ed.zmiany_wczytaj(b)[-1]
    r = ed.recenzja_decyzja(b, z["id"], "popraw", "tnij na końcu zdania", lambda *_: (_ for _ in ()).throw(ValueError("zajęty")))
    assert r["zmiana"]["status"] == "poprawka" and r["regula"]["blad"] == "zajęty" and r["regula"]["film"] == 1
    monkeypatch.setenv("JARVO_KNOWLEDGE_DIR", str(sk.root))
    capsys.readouterr()
    projekt.main(["pokaz", str(b)])
    out = capsys.readouterr().out
    assert "Reguły z recenzji we wszystkich filmach" in out and "zostaw pasy (×3)." in out and "(źródło: edytor" not in out


def test_typografia_zapisuje_zmiane_a_odrzuc_cofa_tylko_ten_blok(film: Path, tmp_path: Path):
    proj = wczytaj(film)
    proj["typo"] = ed.normalize_typo({"motyw": "kino", "bloki": [
        {"id": f"b0{i}", "start": i, "end": i + 0.9, "slowa": [{"tekst": f"słowo{i}", "t": 0}]} for i in (1, 2, 3)]}, 9.0)
    ed.project_path(film).write_text(json.dumps(proj), encoding="utf-8")
    zm = tmp_path / "zmiany.json"
    zm.write_text(json.dumps({"bloki": [{"blok": "b02", "uklad": "skos"}]}), encoding="utf-8")
    assert typografia.main(["popraw", str(film), str(zm), "--powod", "pytanie na skos"]) == 0
    (z,) = ed.zmiany_wczytaj(film)
    assert (z["op"], z["powod"]) == ("typografia popraw", "pytanie na skos") and list(z["przed"]) == ["typo.bloki"]
    assert list(z["przed"]["typo.bloki"]["el"]) == ["b02"] and (z["od"], z["do"]) == (2.0, 2.9)
    p = wczytaj(film)                               # potem właściciel w edytorze: inny blok i motyw
    p["typo"]["bloki"][2]["rot"] = 12
    p["typo"]["motyw"] = "neon"
    ed.project_path(film).write_text(json.dumps(p), encoding="utf-8")
    ed.recenzja_decyzja(film, z["id"], "odrzuc")
    t = wczytaj(film)["typo"]
    assert [b["uklad"] for b in t["bloki"]] == ["kolumna", "kolumna", "kolumna"]
    assert (t["bloki"][2]["rot"], t["motyw"]) == (12, "neon")


@pytest.mark.skipif(not shutil.which("node"), reason="brak node")
def test_podglad_przed_w_edytorze_to_samo_co_odrzucenie_na_serwerze():
    """zmianaStan (46-recenzja.js, podgląd Przed) i edytor.zmiana_zastosuj (Odrzuć) dają ten sam projekt."""
    b1, b2 = {"id": "b1", "start": 0, "end": 1}, {"id": "b2", "start": 1, "end": 2}
    p0 = {"canvas": {"w": 1}, "typo": {"motyw": "kino", "bloki": [b1, b2]}, "napis": {"y": 1},
          "clips": [{"id": "a", "out": 1}, {"id": "b", "out": 2}, {"id": "c", "out": 3}], "texts": [{"id": "t", "start": 0, "end": 1}]}
    p1 = {"canvas": {"w": 2}, "typo": {"motyw": "neon", "bloki": [{**b1, "end": 1.5}, b2, {"id": "b3", "start": 2, "end": 3}]},
          "clips": [{"id": "c", "out": 3}, {"id": "a", "out": 1.5}, {"id": "d", "out": 1}], "texts": []}
    przed, po = ed.zmiana_fragmenty(p0, p1)
    assert set(przed) == {"canvas", "clips", "napis", "texts", "typo.bloki", "typo.motyw"}
    teraz = {**p1, "clips": [{"id": "x", "out": 9}, *p1["clips"]], "audio": [{"id": "m", "start": 0}],   # późniejsze zmiany
             "typo": {**p1["typo"], "bloki": [p1["typo"]["bloki"][0], {**b2, "end": 2.5}, p1["typo"]["bloki"][2]]}}
    js = (ROOT / "hq" / "web" / "src" / "46-recenzja.js").read_text(encoding="utf-8")
    prog = js + f"\nconsole.log(JSON.stringify([zmianaStan({json.dumps(teraz)}, {json.dumps(przed)}), zmianaStan({json.dumps(p0)}, {json.dumps(po)})]));"
    prog += f"\nconsole.log(JSON.stringify(zmianaStan({json.dumps(teraz)}, {json.dumps(przed)}, {json.dumps(po)})));"
    *wyniki, trzy = subprocess.run(["node", "-e", prog], capture_output=True, text=True, check=True).stdout.splitlines()
    out = json.loads(wyniki[0])
    assert out == [ed.zmiana_zastosuj(teraz, przed), ed.zmiana_zastosuj(p0, po)]
    assert json.loads(trzy) == ed.zmiana_zastosuj(teraz, przed, po)          # Przed w edytorze = Odrzuć na serwerze
    assert out[1] == p1
    assert [c["id"] for c in out[0]["clips"]] == ["x", "a", "b", "c"] and out[0]["napis"] == p0["napis"]
    assert out[0]["typo"] == {"motyw": "kino", "bloki": [b1, {**b2, "end": 2.5}]}      # późniejsza poprawka b2 zostaje
