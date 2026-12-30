"""Edytor filmów: zmiany właściciela nie giną i trafiają do pliku. Autozapis, zamykanie, cięcia, karaoke, odsłuch i pamięć
karty (tests/js/edytor_zmiany.test.cjs), ta sama oś w Pythonie, kolory i ruch kamery w prawdziwym eksporcie, odmowa
zapisu bez wiedzy o pracy agenta, sprzątanie po przerwanym eksporcie."""
from __future__ import annotations

import asyncio
import json
import os
import shutil
import sqlite3
import subprocess
import threading
import time
from pathlib import Path

import pytest

from conftest import REPO, load_script

ed = load_script("hq/plugin/edytor.py", "jarvo_edytor_zmiany_test")
nle = load_script("hq/plugin/eksport_nle.py", "jarvo_nle_zmiany_test")
FF = pytest.mark.skipif(not (shutil.which("ffmpeg") and shutil.which("ffprobe")), reason="brak ffmpeg")


def test_front_edytora_w_node():
    if not shutil.which("node"):
        pytest.skip("brak node")
    r = subprocess.run(["node", str(REPO / "tests/js/edytor_zmiany.test.cjs")], capture_output=True, text=True, timeout=60)
    assert r.returncode == 0 and r.stdout.startswith("ok "), r.stderr + r.stdout


# ------------------------------------------------------------------ oś po zmianach agenta (te same liczby co w JS)

CIECIA = json.loads((REPO / "tests/data/edytor_ciecia.json").read_text(encoding="utf-8"))


@pytest.mark.parametrize("c", CIECIA, ids=[c["nazwa"] for c in CIECIA])
def test_kilka_ciec_w_jednym_klipie(c):
    (chwila, chwila_po), (blok, blok_po) = c["chwila"], c["typo"]
    p0 = {"clips": c["przed"], "audio": [{"id": "m", "start": chwila, "in": 0, "out": 4}], "notes": [{"id": "n", "t": chwila}],
          "texts": [{"id": i, "start": a, "end": b, **({"words": w[0]} if w else {})} for i, a, b, *w in c["napisy"]],
          "typo": {"bloki": [{"id": "b", "start": blok[0], "end": blok[1], "slowa": []}]}}
    po = ed.remap_times(p0, {**p0, "clips": c["po"]})
    assert [[t["id"], t["start"], t["end"], *([t["words"]] if "words" in t else [])] for t in po["texts"]] == c["napisy_po"]
    b = po["typo"]["bloki"][0]
    assert (po["audio"][0]["start"], po["notes"][0]["t"], [b["start"], b["end"]]) == (chwila_po, chwila_po, blok_po)


def test_karaoke_idzie_za_mowa_i_pamieta_slowa_sprzed_poczatku():
    a, b = ({"id": "a", "src": "f", "in": 0, "out": 10, "speed": 1}, {"id": "b", "src": "f", "in": 10, "out": 20, "speed": 1})
    p0 = {"clips": [a, b], "texts": [{"id": "t", "start": 12, "end": 14, "words": [[0, 0.5, "raz"], [0.8, 1.2, "dwa"], [1.4, 1.9, "trzy"]]}]}

    def po(p, *klipy):
        t = ed.remap_times(p, {**p, "clips": list(klipy)})["texts"][0]
        return t["start"], t["end"], t["words"]
    assert po(p0, a, {**b, "speed": 2}) == (11, 12, [[0, 0.25, "raz"], [0.4, 0.6, "dwa"], [0.7, 0.95, "trzy"]])
    assert po(p0, a, {**b, "in": 13}) == (10, 11, [[0, 0, "raz"], [0, 0.2, "dwa"], [0.4, 0.9, "trzy"]])
    assert po(p0, b, a) == (2, 4, p0["texts"][0]["words"])
    slowa = [[-1, -0.5, "raz"], [-0.2, 0.4, "dwa"], [0.5, 1, "trzy"]]
    p1 = {"clips": [a], "texts": [{"id": "t", "start": 0, "end": 2, "words": slowa}]}
    assert po(p1, {**a, "out": 5}, {**a, "id": "a2", "in": 8}) == (0, 2, slowa)
    assert po(p1, {**a, "id": "n", "src": "g", "out": 3}, a) == (3, 5, slowa)


def test_nazwa_pliku_w_uwagach_bez_zmiany_liter(tmp_path):
    glos = tmp_path / "Wywiad ABC.wav"
    film = tmp_path / "Film.MP4"
    for p in (glos, film):
        p.write_bytes(b"x")
    proj = {"canvas": {"w": 640, "h": 360, "fps": 30}, "clips": [{"id": "K1", "src": str(film), "kind": "video", "in": 0, "out": 5, "fit": "blur"}],
            "texts": [], "audio": [{"id": "A1", "src": str(glos), "start": 0, "in": 0, "out": 4, "voice": "lekki"}]}
    o = nle.os_nle(proj, lambda s: Path(s), info=lambda p: {"ok": True, "duration": 9.0, "w": 640, "h": 360, "fps": 30.0, "audio": True}, nazwa="x")
    assert any(b.startswith("Klip 1 (K1): rozmyte") for b in o["braki"]), o["braki"]
    assert any(b.startswith("Audio Wywiad ABC.wav") for b in o["braki"]), o["braki"]


# ------------------------------------------------------------------ kolory

def test_nieudany_zapis_kolorow_to_blad_w_obu_jezykach(tmp_path):
    zajete = tmp_path / "zajete"
    zajete.write_text("plik w miejscu katalogu")
    with pytest.raises(ed.ProjectError, match="Nie udało się zapisać kolorów.* / Could not save the film colours"):
        ed.kolor_lut_plik({"ekspozycja": 0.5}, zajete)
    assert ed.kolor_lut_plik({}, zajete) is None
    with pytest.MonkeyPatch.context() as m:              # pełny dysk przy zamianie: bez resztek w katalogu
        m.setattr(Path, "replace", lambda *_: (_ for _ in ()).throw(OSError(28, "No space left on device")))
        with pytest.raises(ed.ProjectError, match="No space left"):
            ed.kolor_lut_plik({"ekspozycja": 0.5}, tmp_path / "pamiec")
    assert not list((tmp_path / "pamiec").iterdir())


@FF
def test_look_z_opisem_w_starym_kodowaniu_w_eksporcie(tmp_path, monkeypatch):
    monkeypatch.setenv("JARVO_KOLOR_CACHE", str(tmp_path / "pamiec"))
    look = tmp_path / "Zachód.cube"                      # opis w windows-1250, a tablica zamienia każdy kolor na czerwień
    look.write_bytes("# Ciepły zachód słońca\nLUT_3D_SIZE 2\n".encode("cp1250") + b"1 0 0\n" * 8)
    vf = ed.kolor_filter({"look": {"nazwa": str(look), "sila": 1}, "skora": 0})
    r = subprocess.run(["ffmpeg", "-v", "error", "-f", "lavfi", "-i", "color=c=blue:s=16x16:d=0.1", "-vf", f"{vf},format=rgb24",
                        "-frames:v", "1", "-f", "rawvideo", "-"], capture_output=True, check=True)
    assert r.stdout[0] > 240 and r.stdout[1] < 15 and r.stdout[2] < 15, tuple(r.stdout[:3])


# ------------------------------------------------------------------ trasy: prawdziwy film i eksport

class Prosba:
    def __init__(self, tresc):
        self.tresc = tresc

    async def json(self):
        return self.tresc


@pytest.fixture
def api(tmp_path, monkeypatch):
    pytest.importorskip("fastapi")
    for k, v in (("HERMES_HOME", str(tmp_path / "dane")), ("JARVO_PREVIEW_PORT", "0"), ("JARVO_SHARE_KEYS", "0"),
                 ("JARVO_KOLOR_CACHE", str(tmp_path / "kolor"))):
        monkeypatch.setenv(k, v)
    api = load_script("hq/plugin/plugin_api.py", f"jarvo_test_zmiany_api_{tmp_path.name}")
    monkeypatch.setattr(api.ROOTS, "jarvo_dir", api.HOME / "jarvo")
    monkeypatch.setattr(api.core, "JARVO_DIR", api.HOME / "jarvo")
    (api.HOME / "jarvo" / "workspaces").mkdir(parents=True)
    return api


def nagraj(p: Path, sek: float = 3, zrodlo: str = "testsrc=s=128x128:r=24", vf: str = "null") -> Path:
    p.parent.mkdir(parents=True, exist_ok=True)
    subprocess.run(["ffmpeg", "-v", "error", "-y", "-f", "lavfi", "-i", f"{zrodlo}:d={sek}", "-vf", vf, "-pix_fmt", "yuv420p", str(p)], check=True)
    return p


def odjazd(film: Path, **klip) -> dict:
    return {"path": str(film), "texts": [], "project": {
        "canvas": {"w": 128, "h": 128, "fps": 24}, "texts": [], "audio": [],
        "clips": [{"id": "c", "src": str(film), "kind": "video", "in": 0, "out": 3, **klip}],
        "typo": {"motyw": "czysty", "bloki": [
            {"id": "b1", "start": 0, "end": 1, "slowa": [{"tekst": "Raz"}], "kamera": {"ruch": "odjazd"}},
            {"id": "b2", "start": 1.5, "end": 3, "slowa": [{"tekst": "Dwa"}], "kamera": {"ruch": "przesuniecie"}}]}}}


def kadr(film: Path, t: float) -> bytes:
    return subprocess.run(["ffmpeg", "-v", "error", "-ss", str(t), "-i", str(film), "-frames:v", "1", "-pix_fmt", "gray", "-f", "rawvideo", "-"],
                          capture_output=True, check=True).stdout


def robocze(api) -> list[Path]:
    d = api.HOME / "jarvo" / "state" / "edytor"
    return list(d.iterdir()) if d.is_dir() else []


@FF
def test_eksport_z_odjazdem_kamery(api):
    # jasny kwadrat na środku: z bliska zajmuje więcej kadru niż w spoczynku
    film = nagraj(api.HOME / "jarvo/workspaces/film.mp4", vf="drawbox=32:32:64:64:white:fill", zrodlo="color=c=black:s=128x128:r=24")

    async def eksport():
        job = await api.edit_export(Prosba(odjazd(film)))
        await api._edit.jobs[job["id"]]["task"]
        return api._edit.jobs[job["id"]]
    job = asyncio.run(eksport())
    assert job["state"] == "done", job
    out = Path(job["out"])
    assert abs(ed.probe(out)["duration"] - 3) < 0.1 and out != film
    jasne = [sum(v > 128 for v in kadr(out, t)) for t in (0.0, 1.2)]
    assert jasne[0] > jasne[1] * 1.08, jasne             # odjazd zaczyna z bliska i kończy w spoczynku
    assert abs(jasne[1] - 64 * 64) < 200, jasne
    assert robocze(api) == []


@FF
def test_eksport_bez_kolorow_mowi_o_tym_od_razu(api, monkeypatch, tmp_path):
    film = nagraj(api.HOME / "jarvo/workspaces/film.mp4", 3)
    (tmp_path / "kolor").write_text("plik w miejscu katalogu")
    with pytest.raises(api.HTTPException) as e:
        asyncio.run(api.edit_export(Prosba(odjazd(film, color={"ekspozycja": 0.5}))))
    assert e.value.status_code == 400 and "kolorów" in e.value.detail and "colours" in e.value.detail
    assert robocze(api) == [] and [p.name for p in film.parent.glob("*edycja*")] == []


@FF
@pytest.mark.parametrize("powod", ["przerwany", "dysk"])
def test_eksport_przerwany_w_przygotowaniu_sprzata(api, monkeypatch, powod):
    film = nagraj(api.HOME / "jarvo/workspaces/film.mp4", 3)
    widziane = []

    def probe(_p):                                       # przygotowanie w toku: katalog ma już znacznik panelu
        widziane.extend(p.name for d in robocze(api) for p in d.iterdir())
        if powod == "dysk":
            raise OSError(28, "No space left on device")
        time.sleep(0.5)
        return {"audio": False}
    monkeypatch.setattr(api.ed, "probe", probe)

    async def przerwij():
        z = asyncio.create_task(api.edit_export(Prosba(odjazd(film))))
        while not widziane and not z.done():
            await asyncio.sleep(0.01)
        if powod == "przerwany":
            z.cancel()
        await z
    with pytest.raises(asyncio.CancelledError if powod == "przerwany" else api.HTTPException) as e:
        asyncio.run(przerwij())
    if powod == "dysk":
        assert e.value.status_code == 507 and " / Could not prepare" in e.value.detail
    assert api.ed.ZNACZNIK_EKSPORTU in widziane and robocze(api) == []


def test_katalog_po_padnietym_panelu_znika_przed_nastepnym_eksportem(tmp_path):
    d = tmp_path / "abc"
    d.mkdir()
    ed.zapisz_eksport(d, Path(), pid=os.getpid() + 1)
    (d / "napis-0.png").write_bytes(b"x")
    assert ed.sprzataj_porzucone_eksporty(tmp_path) == [d] and not d.exists()


@FF
def test_znikajacy_sasiad_nie_kladzie_edytora(api, monkeypatch):
    film = nagraj(api.HOME / "jarvo/workspaces/film.mp4", 1)
    for n in range(6):
        shutil.copy(film, film.with_name(f"obok{n}.mp4"))
    prawdziwy = api.ed.probe

    def probe(p):                                        # render obok podmienia pliki, gdy panel je bada
        if p.name.startswith("obok"):
            p.unlink()
        return prawdziwy(p)
    monkeypatch.setattr(api.ed, "probe", probe)
    info = asyncio.run(api.edit_info(str(film)))
    assert info["file"]["name"] == "film.mp4" and [m["name"] for m in info["media"]] == ["film.mp4"]

    monkeypatch.setattr(api.ed, "probe", prawdziwy)
    koniec = threading.Event()

    def mieszaj():
        while not koniec.is_set():
            for n in range(8):
                p = film.with_name(f"robocze{n}.mp4")
                p.write_bytes(b"x")
                p.unlink()
    w = threading.Thread(target=mieszaj)
    w.start()
    try:
        for _ in range(15):
            assert asyncio.run(api.edit_info(str(film)))["file"]["name"] == "film.mp4"
    finally:
        koniec.set()
        w.join()


# ------------------------------------------------------------------ zapis projektu

def _film_zadania(api) -> Path:
    film = api.HOME / "kanban/workspaces/t_abc123/film.mp4"
    film.parent.mkdir(parents=True)
    film.write_bytes(b"x")
    return film


def test_bez_wiedzy_o_pracy_agenta_zapis_stoi(api):
    film = _film_zadania(api)
    db = sqlite3.connect(api.HOME / "kanban.db")
    db.execute("CREATE TABLE inna (id TEXT)")
    db.commit()
    for _ in range(2):                                   # nieudany odczyt nie zostaje w pamięci jako „karty nie ma”
        with pytest.raises(api.HTTPException) as e:
            asyncio.run(api.edit_save(Prosba({"path": str(film), "project": {"clips": []}})))
        assert e.value.status_code == 503 and "nic nie zapisuję" in e.value.detail and "nothing was saved" in e.value.detail
    assert not api.ed.project_path(film).exists()
    db.execute("CREATE TABLE tasks (id TEXT, status TEXT, assignee TEXT, workspace_path TEXT)")
    db.execute("INSERT INTO tasks VALUES ('t_abc123', 'running', 'jarvo-wideo', NULL)")
    db.commit()
    os.utime(api.HOME / "kanban.db", (time.time() + 5,) * 2)
    with pytest.raises(api.HTTPException) as e:
        asyncio.run(api.edit_save(Prosba({"path": str(film), "project": {"clips": []}})))
    assert e.value.status_code == 423 and " / The agent is still working" in e.value.detail
    db.execute("UPDATE tasks SET status = 'done'")
    db.commit()
    db.close()
    os.utime(api.HOME / "kanban.db", (time.time() + 9,) * 2)
    assert asyncio.run(api.edit_save(Prosba({"path": str(film), "project": {"clips": []}})))["ok"]
    assert json.loads(api.ed.project_path(film).read_text(encoding="utf-8")) == {"clips": []}


@pytest.mark.parametrize("dane", [b'{"clips": [', b'null', b'[]', b'\xff'])
def test_nieczytelny_projekt_nie_staje_sie_nowym_filmem(api, dane, monkeypatch):
    monkeypatch.setattr(api.ed, "tools", lambda: {"ffprobe": "ffprobe", "ffmpeg": "ffmpeg", "stt": None})
    monkeypatch.setattr(api, "_media_entry", lambda p: {"path": p.as_posix(), "duration": 1})
    film = api.HOME / "jarvo/workspaces/film.mp4"
    film.write_bytes(b"x")
    pp = api.ed.project_path(film)
    pp.write_bytes(dane)
    with pytest.raises(api.HTTPException) as blad:
        asyncio.run(api.edit_info(str(film)))
    assert blad.value.status_code == 503 and "bez zmian" in blad.value.detail and "unchanged" in blad.value.detail
    with pytest.raises(api.HTTPException) as blad:
        asyncio.run(api.edit_save(Prosba({"path": str(film), "force": True, "project": {"clips": []}})))
    assert blad.value.status_code == 503 and pp.read_bytes() == dane


@pytest.mark.parametrize("zmiana", ["usuniecie", "starszy", "ulamek"])
def test_zapis_nie_zastepuje_innej_wersji_po_przywroceniu_lub_usunieciu(api, zmiana):
    film = api.HOME / "jarvo/workspaces/film.mp4"
    film.write_bytes(b"x")
    pp = api.ed.project_path(film)
    pp.write_text('{"rev": 1}', encoding="utf-8")
    baza = pp.stat().st_mtime
    if zmiana == "usuniecie":
        pp.unlink()
    else:
        pp.write_text('{"rev": 2}', encoding="utf-8")
        t = baza - 5 if zmiana == "starszy" else baza + .0005
        os.utime(pp, (t, t))
    with pytest.raises(api.HTTPException) as blad:
        asyncio.run(api.edit_save(Prosba({"path": str(film), "base": baza, "project": {"rev": 3}})))
    assert blad.value.status_code == 409
    assert not pp.exists() if zmiana == "usuniecie" else json.loads(pp.read_text(encoding="utf-8")) == {"rev": 2}


def test_zapis_czeka_na_decyzje_o_zmianie_agenta(api):
    film = api.HOME / "jarvo/workspaces/film.mp4"
    film.write_bytes(b"x")
    pp = api.ed.project_path(film)
    pp.write_text('{"rev": 1}', encoding="utf-8")

    async def zapisz(rev):
        return await api.edit_save(Prosba({"path": str(film), "base": baza, "project": {"rev": rev}}))
    baza = pp.stat().st_mtime
    assert asyncio.run(zapisz(2))["mtime"] == pp.stat().st_mtime
    baza = pp.stat().st_mtime

    async def razem():
        with api.ed.zamek_zmian(film):                   # recenzja_decyzja trzyma ten sam zamek
            z = asyncio.create_task(zapisz(3))
            await asyncio.sleep(0.3)
            assert not z.done()                          # czeka w wątku, a pętla panelu dalej działa
            pp.write_text('{"rev": 4}', encoding="utf-8")
            os.utime(pp, (baza + 5, baza + 5))
        return await z
    with pytest.raises(api.HTTPException) as e:
        asyncio.run(razem())
    assert e.value.status_code == 409 and json.loads(pp.read_text(encoding="utf-8")) == {"rev": 4}
