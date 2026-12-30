"""Podgląd pracy Wideografa na żywo (docs/HQ.md „Edytor filmów”): trasa stanu GET /edit/nazywo (edytor.NaZywo,
plugin_api.edit_nazywo) na katalogu zadania z pustych plików toru nagrań, odmowa ścieżek spoza zadania, pamięć po
mtime bez podprocesów, blokada zapisu w katalogu pracującego zadania i czysta logika trybu na żywo (45-nazywo.js)."""

from __future__ import annotations

import asyncio
import json
import os
import shutil
import sqlite3
import subprocess
import time
from pathlib import Path

import pytest

from conftest import REPO, load_script

ed = load_script("hq/plugin/edytor.py", "jarvo_test_edytor_nazywo")
HAS_NODE = bool(shutil.which("node"))
EDL = {"zrodlo": "/x/stabilne.mp4", "dlugosc": 42.0, "slowa": [[0, 1, "a"], [1, 2, "b"]], "decyzje": [], "segmenty": [[0, 42.0]],
       "wynik": {"przed_s": 42.01, "po_s": 31.53, "wyciete_s": 10.48, "ciec": 6}}
# kolejność plików z prawdziwego przebiegu toru (t_d9f814cb, 4.12): nazwa → etap
TOR = [("start.txt", None), ("stabilne.mp4", "stabilizacja"), ("arkusz-ruch.jpg", "stabilizacja"),
       ("stabilne.mowa.json", "ciecie"), ("stabilne.auto.srt", "ciecie"), ("edl.json", "ciecie"), ("ciecie-ciecia", "ciecie"),
       ("ciecie.mp4", "ciecie"), ("ciecie.slowa.json", "ciecie"), ("ciecie.mowa.json", "ciecie"), ("grade.json", "kolor"),
       ("kolor-arkusz.jpg", "kolor"), ("kolor.mp4", "kolor"), ("f1.png", None), ("pion-rozmyte.mp4", "kadr"),
       ("arkusz-pion.jpg", "kadr"), ("pion-przytnij.mp4", "kadr"), ("pion-dzwiek.mp4", "glosnosc"),
       ("pion-dzwiek.napisy.mp4", "napisy"), ("wstawka.mp4", "plik:wstawka.mp4"), ("qa", "kontrola"),
       ("ciecie.edycja.json", "ciecie")]


def tor(film: Path, n: int | None = None, teraz: float | None = None) -> list[str]:
    """Pierwsze n plików toru w katalogu filmu, puste, z mtime co 10 s (ostatni `teraz`, gdy podany)."""
    film.mkdir(parents=True, exist_ok=True)
    pliki = TOR[:n] if n else TOR
    t0 = (teraz or time.time() - 1000) - 10 * (len(pliki) - 1)
    for i, (nazwa, _) in enumerate(pliki):
        p = film / nazwa
        if nazwa in ("qa", "ciecie-ciecia"):
            p.mkdir(exist_ok=True)
        else:
            p.write_text(json.dumps(EDL) if nazwa == "edl.json" else "", encoding="utf-8")
        os.utime(p, (t0 + 10 * i, t0 + 10 * i))
    return [x for x, _ in pliki]


def test_etapy_toru_z_nazw_plikow(tmp_path):
    ws = tmp_path / "t_abc123"
    film = ws / "out" / "wideo" / "rolka"
    tor(film)
    (ws / "out" / "wideo" / "kandydaci.jpg").write_text("")
    s = ed.NaZywo().stan(ws, time.time())
    assert s["katalog"] == film.resolve().as_posix() or s["katalog"] == film.as_posix()
    etapy = {e["id"]: e["pliki"] for e in s["etapy"]}
    for nazwa, etap in TOR:
        if etap:
            assert nazwa in etapy[etap], (nazwa, etap)
    assert not any("f1.png" in p or "start.txt" in p for p in etapy.values())
    assert [e["id"] for e in s["etapy"]][:7] == list(ed.NAZYWO_ETAPY)       # kolejność toru, potem nieznane filmy
    assert [v["nazwa"] for v in s["wideo"]] == ["stabilne.mp4", "ciecie.mp4", "kolor.mp4", "pion-rozmyte.mp4",
                                               "pion-przytnij.mp4", "pion-dzwiek.mp4", "pion-dzwiek.napisy.mp4", "wstawka.mp4"]
    assert s["film"]["nazwa"] == "wstawka.mp4" and s["film"]["gotowy"]
    assert s["plan"] == {"ciec": 6, "wyciete_s": 10.48, "przed_s": 42.01, "po_s": 31.53}
    assert s["edl"]["path"].endswith("/edl.json") and s["mowa"]["path"].endswith("/ciecie.mowa.json")
    assert s["projekt"]["nazwa"] == "ciecie.mp4"                # „Edytuj” po końcu: film z projektem edytora agenta


def test_film_w_trakcie_zapisu_nie_wchodzi_i_gotowy_film_pietro_wyzej(tmp_path):
    ws = tmp_path / "t_abc124"
    film = ws / "out" / "wideo" / "rolka"
    tor(film, 13, teraz=time.time())                         # kolor.mp4 zmieniony przed chwilą: ffmpeg jeszcze pisze
    s = ed.NaZywo().stan(ws, time.time())
    assert s["film"]["nazwa"] == "ciecie.mp4"
    assert [v["gotowy"] for v in s["wideo"]] == [True, True, False]
    gotowy = ws / "out" / "wideo" / "rolka-9x16.mp4"         # `<film>-<format>.mp4` z wyjść skilla nagranie
    gotowy.write_text("")
    os.utime(gotowy, (time.time() - 30, time.time() - 30))
    s = ed.NaZywo().stan(ws, time.time() + 60)
    assert s["katalog"].endswith("/rolka") and s["film"]["nazwa"] == "kolor.mp4"
    assert any(v["nazwa"] == "rolka-9x16.mp4" and v["path"] == gotowy.as_posix() for v in s["wideo"])


def test_najnowszy_film_pietro_wyzej_przelacza_katalog_od_razu(tmp_path):
    ws = tmp_path / "t_abc128"
    wideo = ws / "out" / "wideo"
    teraz = time.time()
    tor(wideo / "wywiad", 8, teraz=teraz - 30)
    tor(wideo / "rolka", 8, teraz=teraz - 60)
    nz = ed.NaZywo()
    pierwszy = nz.stan(ws, teraz)
    assert pierwszy["katalog"] == (wideo / "wywiad").as_posix()
    gotowy = wideo / "rolka-9x16.MP4"
    gotowy.touch()
    os.utime(gotowy, (teraz - 10, teraz - 10))
    drugi = nz.stan(ws, teraz)
    assert drugi["katalog"] == (wideo / "rolka").as_posix()
    assert drugi["film"]["path"] == gotowy.as_posix()
    gotowy.unlink()
    assert nz.stan(ws, teraz) == pierwszy


def test_nazwa_katalogu_filmu_nie_wybiera_etapu(tmp_path):
    """4.12 t_d9f814cb: gotowy film nazywa się jak katalog („rolka-vlog-9x16.mp4”), a „9x16” w nazwie to nie kadr."""
    film = tmp_path / "t_abc127" / "out" / "wideo" / "rolka-vlog-9x16"
    film.mkdir(parents=True)
    for i, n in enumerate(("pion.mp4", "rolka-vlog-9x16.mp4", "rolka-vlog-9x16.srt")):
        (film / n).write_text("")
        os.utime(film / n, (time.time() - 100 + i, time.time() - 100 + i))
    s = ed.NaZywo().stan(tmp_path / "t_abc127", time.time())
    etapy = {e["id"]: e["pliki"] for e in s["etapy"]}
    assert etapy["kadr"] == ["pion.mp4"] and etapy["napisy"] == ["rolka-vlog-9x16.srt"]
    assert etapy["plik:rolka-vlog-9x16.mp4"] == ["rolka-vlog-9x16.mp4"] and s["film"]["nazwa"] == "rolka-vlog-9x16.mp4"


def test_odmowa_sciezek_spoza_zadania(tmp_path):
    korzen = tmp_path / "dane" / "kanban" / "workspaces"
    ws = korzen / "t_abc125"
    (ws / "out").mkdir(parents=True)
    obcy = tmp_path / "obcy"
    tor(obcy / "film")
    assert ed.nazywo_katalog(ws, [korzen.resolve()]) == ws.resolve()
    assert ed.nazywo_katalog(obcy, [korzen.resolve()]) is None
    assert ed.nazywo_katalog(korzen / ".." / ".." / ".." / "obcy", [korzen.resolve()]) is None
    assert ed.nazywo_katalog(korzen / "t_nie_ma", [korzen.resolve()]) is None
    try:
        (ws / "out" / "wideo").symlink_to(obcy, target_is_directory=True)
    except OSError:
        pytest.skip("brak dowiązań symbolicznych")
    s = ed.NaZywo().stan(ws, time.time())                    # dowiązanie na zewnątrz zadania nie jest przechodzone
    assert s["katalog"] is None and s["wideo"] == []


def test_pamiec_po_mtime_bez_podprocesow(tmp_path, monkeypatch):
    def zakaz(*a, **k):
        raise AssertionError("trasa stanu nie uruchamia procesów")
    monkeypatch.setattr(subprocess, "Popen", zakaz)
    monkeypatch.setattr(subprocess, "run", zakaz)
    ws = tmp_path / "t_abc126"
    film = ws / "out" / "wideo" / "rolka"
    tor(film, 8)
    nz = ed.NaZywo()
    budowy = []
    zbuduj = nz._zbuduj
    monkeypatch.setattr(nz, "_zbuduj", lambda *a: budowy.append(1) or zbuduj(*a))
    teraz = time.time()
    pierwszy = nz.stan(ws, teraz)
    t0 = time.perf_counter()
    drugi = nz.stan(ws, teraz)
    ms = (time.perf_counter() - t0) * 1000
    assert len(budowy) == 1 and drugi == pierwszy and ms < 50
    edl = film / "edl.json"
    edl.write_text(json.dumps({**EDL, "wynik": {**EDL["wynik"], "ciec": 7}}), encoding="utf-8")
    os.utime(edl, (teraz, teraz))
    assert nz.stan(ws, teraz)["plan"]["ciec"] == 7 and len(budowy) == 2


# ------------------------------------------------------------------ trasa wtyczki: kanban.db, korzenie, zapis

def _api(tmp_path, monkeypatch):
    pytest.importorskip("fastapi")
    monkeypatch.setenv("HERMES_HOME", str(tmp_path / "dane"))
    monkeypatch.setenv("JARVO_PREVIEW_PORT", "0")
    monkeypatch.setenv("JARVO_SHARE_KEYS", "0")
    api = load_script("hq/plugin/plugin_api.py", f"jarvo_test_nazywo_api_{tmp_path.name}")
    monkeypatch.setattr(api.ROOTS, "jarvo_dir", api.HOME / "jarvo")
    (api.HOME / "jarvo" / "workspaces").mkdir(parents=True)
    return api


def _zadania(api, *wiersze):
    db = sqlite3.connect(api.HOME / "kanban.db")
    db.execute("CREATE TABLE IF NOT EXISTS tasks (id TEXT PRIMARY KEY, status TEXT, assignee TEXT, workspace_path TEXT)")
    db.executemany("INSERT OR REPLACE INTO tasks VALUES (?, ?, ?, ?)", wiersze)
    db.commit()
    db.close()


def test_trasa_stanu_znak_i_odmowy(tmp_path, monkeypatch):
    api = _api(tmp_path, monkeypatch)
    from fastapi import HTTPException
    ws = api.HOME / "kanban" / "workspaces" / "t_aaaa01"
    tor(ws / "out" / "wideo" / "rolka", 8)
    obcy = tmp_path / "obcy"
    tor(obcy / "out" / "film")
    _zadania(api, ("t_aaaa01", "running", "jarvo-wideo", None), ("t_aaaa02", "running", "jarvo-wideo", str(obcy)))
    d = asyncio.run(api.edit_nazywo("t_aaaa01"))
    assert d["pracuje"] and d["agent"] == "jarvo-wideo" and d["film"]["nazwa"] == "ciecie.mp4" and d["znak"]
    t0 = time.process_time()          # czas procesora, nie zegar: zajęta maszyna testów (11.12: 80 ms ściany) to nie regresja
    znow = asyncio.run(api.edit_nazywo("t_aaaa01", d["znak"]))
    assert znow == {"znak": d["znak"], "bez_zmian": True} and (time.process_time() - t0) < 0.05
    for zle in ("t_aaaa02", "../t_aaaa01", "t_ffff99"):        # katalog spoza korzeni, zła nazwa, brak zadania
        with pytest.raises(HTTPException) as e:
            asyncio.run(api.edit_nazywo(zle))
        assert e.value.status_code == 404
    _zadania(api, ("t_aaaa01", "done", "jarvo-wideo", None))
    os.utime(api.HOME / "kanban.db", (time.time() + 5, time.time() + 5))
    assert asyncio.run(api.edit_nazywo("t_aaaa01"))["pracuje"] is False


def test_katalog_zadania_w_korzeniach_bez_plikow_poufnych_i_zapis_po_koncu(tmp_path, monkeypatch):
    api = _api(tmp_path, monkeypatch)
    from fastapi import HTTPException
    ws = api.HOME / "kanban" / "workspaces" / "t_bbbb01"
    (ws / "out").mkdir(parents=True)
    for n in ("film.mp4", ".env", "prod.env", "auth.json", "gh.token"):
        (ws / "out" / n).write_text("x")
    assert api.core.safe_path(str(ws / "out" / "film.mp4"), api.ROOTS) == (ws / "out" / "film.mp4").resolve()
    for n in (".env", "prod.env", "auth.json", "gh.token"):     # pliki z poświadczeniami nie wychodzą z żadnego korzenia
        assert api.core.safe_path(str(ws / "out" / n), api.ROOTS) is None, n
    assert api.core.safe_path(str(api.HOME / "kanban.db"), api.ROOTS) is None
    _zadania(api, ("t_bbbb01", "running", "jarvo-wideo", None))
    with pytest.raises(HTTPException) as e:
        api._film(str(ws / "out" / "film.mp4"))
    assert e.value.status_code == 423
    _zadania(api, ("t_bbbb01", "done", "jarvo-wideo", None))
    os.utime(api.HOME / "kanban.db", (time.time() + 5, time.time() + 5))
    assert api._film(str(ws / "out" / "film.mp4")) == (ws / "out" / "film.mp4").resolve()


# ------------------------------------------------------------------ 45-nazywo.js: czysta logika w node

JS = "\n".join((REPO / "hq" / "web" / "src" / n).read_text(encoding="utf-8") for n in ("47-ciecie.js", "45-nazywo.js"))
UKLAD = "function layoutClips(cl) { let t = 0; return cl.map((c) => { const s = t; t += (c.out - c.in) / (c.speed || 1); return { c, start: s, end: t }; }); }\n"


def node(prog: str):
    r = subprocess.run(["node", "-"], input=UKLAD + JS + "\n" + prog, capture_output=True, text=True)
    assert r.returncode == 0, r.stderr
    return json.loads(r.stdout)


@pytest.mark.skipif(not HAS_NODE, reason="brak node")
def test_js_biezacy_etap_najnowszy_film_os_i_mowa():
    out = node("""
      const E = (id, czas, n = 1) => ({ id, czas, pliki: Array(n).fill(id) });
      const etapy = [E("stabilizacja", 10), E("ciecie", 30), E("kolor", 20), E("kadr", 0, 0)];
      const a = { path: "/a.mp4", mtime: 1 }, b = { path: "/b.mp4", mtime: 2 }, b2 = { path: "/b.mp4", mtime: 3 };
      const edl = { zrodlo: "/s.mp4", dlugosc: 10, slowa: [[0, 1, "raz"], [2, 3, "yyy"], [4, 5, "dwa"]],
        segmenty: [[0, 1.5], [3.5, 10]], decyzje: [{ id: 1, rodzaj: "wypelniacz", slowa: [1, 1], od: 1.5, do: 3.5, aktywna: true },
          { id: 2, rodzaj: "cisza", od: 6, do: 7, aktywna: false }] };
      const m = nzMowa(edl);
      console.log(JSON.stringify({
        biez: nzBiezacy(etapy, true), poKoncu: nzBiezacy(etapy, false), pusto: nzBiezacy([E("kadr", 0, 0)], true),
        start: nzWybierzFilm(null, a, false), stoi: nzWybierzFilm(a, b, false), gra: nzWybierzFilm(a, b, true),
        ten: nzWybierzFilm(b, b, true), nadpisany: nzWybierzFilm(b, b2, true), brak: nzWybierzFilm(a, null, false),
        os: nzOs(edl), slowa: slowaTekstu(layoutClips(m.clips), m.mowy, m.lista).map((x) => [x.text, x.t, x.dec]),
        tylkoMowa: nzMowa(null, { duration: 5, words: [[0, 1, "x"]] }).clips[0].out, nic: nzMowa(null, null) }));
    """)
    assert out["biez"] == 1 and out["poKoncu"] == -1 and out["pusto"] == -1
    assert out["start"] == {"pokaz": {"path": "/a.mp4", "mtime": 1}, "nowszy": None}
    assert out["stoi"]["pokaz"]["path"] == "/b.mp4" and out["stoi"]["nowszy"] is None
    assert out["gra"]["pokaz"]["path"] == "/a.mp4" and out["gra"]["nowszy"]["path"] == "/b.mp4"   # bez przerywania
    assert out["ten"]["nowszy"] is None and out["nadpisany"]["nowszy"]["mtime"] == 3
    assert out["brak"]["pokaz"]["path"] == "/a.mp4"
    assert out["os"]["zostaje"] == [{"x": 0, "w": 15}, {"x": 35, "w": 65}]
    assert out["os"]["wyciete"] == [{"x": 15, "w": 20, "rodzaj": "wypelniacz"}]
    assert out["slowa"] == [["raz", 0, None], ["yyy", None, 1], ["dwa", 2, None]]
    assert out["tylkoMowa"] == 5 and out["nic"] is None
