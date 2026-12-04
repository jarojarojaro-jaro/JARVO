"""Szybkie cięcie: podział klipu na równe części, usuń do / od wskaźnika i wycięcie odcinka osi. Te same reguły
w edytorze HQ (47-ciecie.js, testy w node) i u Wideografa (projekt.py tnij / wytnij); oś dosuwa napisy i audio."""

from __future__ import annotations

import json
import shutil
import subprocess

import pytest

from conftest import REPO, load_script

JS = (REPO / "hq" / "web" / "src" / "47-ciecie.js").read_text(encoding="utf-8")
HAS_NODE = bool(shutil.which("node"))


def node(prog: str):
    r = subprocess.run(["node", "-e", JS + "\n" + prog], capture_output=True, text=True)
    assert r.returncode == 0, r.stderr
    return json.loads(r.stdout)


def projekt():
    return {"canvas": {"w": 1080, "h": 1920, "fps": 30}, "audio": [{"id": "m", "src": "m.mp3", "start": 9.0, "in": 0, "out": 3, "volume": 1}],
            "texts": [{"id": "t1", "text": "a", "start": 0.5, "end": 1.5}, {"id": "t2", "text": "b", "start": 5.5, "end": 6.5},
                      {"id": "t3", "text": "c", "start": 8.0, "end": 9.0}],
            "clips": [{"id": "a", "src": "a.mp4", "kind": "video", "in": 1.0, "out": 8.5, "speed": 1, "transition": {"type": "fade", "dur": 0.5}},
                      {"id": "b", "src": "b.mp4", "kind": "video", "in": 0, "out": 4, "speed": 2}]}


@pytest.fixture
def pr(tmp_path, monkeypatch):
    mod = load_script("profiles/jarvo-wideo/scripts/projekt.py", "jarvo_projekt_ciecie_test")
    stan = {"p": projekt()}
    film = tmp_path / "film.mp4"
    film.write_bytes(b"x")
    monkeypatch.setattr(mod, "load", lambda f: json.loads(json.dumps(stan["p"])))
    monkeypatch.setattr(mod, "save", lambda f, p: stan.update(p=json.loads(json.dumps(p))))
    ids = iter(f"n{k}" for k in range(100))
    monkeypatch.setattr(mod, "new_id", lambda prefix: next(ids))
    mod.stan, mod.film = stan, str(film)
    return mod


def test_trzy_czesci_i_usun_srodek(pr):
    """Przykład właściciela: klip 7,5 s na 3 × 2,5 s, środkowa część usunięta, reszta osi się dosuwa."""
    assert pr.main(["tnij", pr.film, "a", "--czesci", "3"]) == 0
    cs = pr.stan["p"]["clips"]
    assert [(c["id"], c["in"], c["out"]) for c in cs] == [("a", 1.0, 3.5), ("n0", 3.5, 6.0), ("n1", 6.0, 8.5), ("b", 0, 4)]
    assert [c.get("transition") for c in cs] == [None, None, {"type": "fade", "dur": 0.5}, None]   # cięcie a→b zostaje
    assert pr.main(["usun", pr.film, "n0"]) == 0
    p = pr.stan["p"]
    assert [c["id"] for c in p["clips"]] == ["a", "n1", "b"]
    assert {x["id"]: (x["start"], x["end"]) for x in p["texts"]} == {"t1": (0.5, 1.5), "t2": (3.0, 4.0), "t3": (5.5, 6.5)}
    assert p["audio"][0]["start"] == 6.5


def test_tnij_w_chwili_osi_z_tempem(pr):
    assert pr.main(["tnij", pr.film, "b", "--w", "8.5"]) == 0          # klip b: oś 7,5–9,5 przy tempie 2×
    cs = pr.stan["p"]["clips"]
    assert [(c["id"], c["in"], c["out"]) for c in cs[1:]] == [("b", 0, 2.0), ("n0", 2.0, 4)]
    with pytest.raises(SystemExit, match="zapasem"):
        pr.main(["tnij", pr.film, "b", "--w", "9.45"])


def test_wytnij_odcinek_przez_dwa_klipy(pr):
    assert pr.main(["wytnij", pr.film, "--od", "6.0", "--do", "8.0"]) == 0
    p = pr.stan["p"]
    assert [(c["id"], c["in"], c["out"]) for c in p["clips"]] == [("a", 1.0, 7.0), ("b", 1.0, 4)]
    assert p["clips"][0]["transition"] == {"type": "fade", "dur": 0.5}
    assert {x["id"]: (x["start"], x["end"]) for x in p["texts"]} == {"t1": (0.5, 1.5), "t2": (5.5, 6.0), "t3": (6.0, 7.0)}
    assert p["audio"][0]["start"] == 7.0
    # środek jednego klipu: dwa kawałki, przejście na drugim
    pr.stan["p"] = projekt()
    assert pr.main(["wytnij", pr.film, "--od", "2.0", "--do", "4.0"]) == 0
    cs = pr.stan["p"]["clips"]
    assert [(c["id"], c["in"], c["out"], "transition" in c) for c in cs] == [("a", 1.0, 3.0, False), ("n0", 5.0, 8.5, True), ("b", 0, 4, False)]
    with pytest.raises(SystemExit, match="pusty"):
        pr.main(["wytnij", pr.film, "--od", "3", "--do", "3"])


@pytest.mark.skipif(not HAS_NODE, reason="brak node")
def test_js_te_same_reguly_co_projekt(pr):
    """Edytor (podzielKlip, przytnijKlip) daje te same klipy co projekt.py tnij."""
    c = projekt()["clips"][0]
    js = node(f"""let k = 0; const c = {json.dumps(c)};
      const s = {{ c: {json.dumps(projekt()["clips"][1])}, start: 7.5, end: 9.5 }};
      console.log(JSON.stringify({{ trzy: podzielKlip(c, 3, () => 'n' + (k++)),
        lewo: przytnijKlip(s, 8.5, 'l'), prawo: przytnijKlip(s, 8.5, 'r'), poza: przytnijKlip(s, 9.47, 'r') }}));""")
    assert pr.main(["tnij", pr.film, "a", "--czesci", "3"]) == 0
    py = pr.stan["p"]["clips"][:3]
    assert [(x["id"], x["in"], x["out"], x.get("transition")) for x in js["trzy"]] == [(x["id"], x["in"], x["out"], x.get("transition")) for x in py]
    assert (js["lewo"]["in"], js["lewo"]["out"], js["prawo"]["in"], js["prawo"]["out"], js["poza"]) == (2.0, 4, 0, 2.0, None)


@pytest.mark.skipif(not HAS_NODE, reason="brak node")
def test_ciecie_tekstem_te_same_krawedzie_i_klipy_co_ciecie_py(pr):
    """Zakładka „Mowa” (47-ciecie.js na planie i krawędziach z mowa.json) daje te same decyzje i te same klipy co
    ciecie.py (edytor.plan_decyzji, segmenty_ciec): cisza ponad próg suwaka i duble, potem zakres słów usunięty
    w tekście; po przywróceniu wszystkiego oś wraca do całego nagrania."""
    ed = pr.ed
    surowe = [[0.5, 0.88, "Cześć,"], [0.88, 1.08, "tu"], [1.08, 1.48, "Jarvo."], [3.4, 3.88, "Dzisiaj"], [3.88, 4.28, "pokażę"],
              [4.28, 4.48, "wam"], [5.2, 5.6, "Dzisiaj"], [5.6, 6.0, "pokażę"], [6.0, 6.2, "wam,"], [6.2, 6.4, "jak"],
              [6.4, 7.08, "montować."], [7.7, 8.0, "Potem"], [8.0, 8.4, "cięcie"], [8.4, 8.5, "na"], [8.5, 9.08, "granicy."]]
    mowa = ed.speech_data(surowe, [], 10.0, [[0.0, 0.5], [1.4, 3.4], [4.4, 5.2], [7.0, 7.7], [9.0, 10.0]])
    plan = [d for d in mowa["plan"] if d["rodzaj"] == "dubel" or d["rodzaj"] == "cisza" and d["przerwa"] > 0.5]
    reczna = ed.decyzja(mowa["words"], 10.0, "reczne", 12, 13, "usunięte w tekście")
    segs = ed.segmenty_ciec(10.0, mowa["words"], plan + [reczna])
    js = node(f"""const m = {json.dumps(mowa)}; let k = 0; const id = () => 'n' + (k++);
      const plan = m.plan.filter((d) => d.rodzaj === 'dubel' || d.rodzaj === 'cisza' && d.przerwa > 0.5).map((d) => ({{ ...d, src: 'a' }}));
      const r1 = wytnijDecyzje([{{ id: 'c', src: 'a', in: 0, out: 10, speed: 1 }}], [], plan, id);
      const d = decyzjaSlow(m, 'a', 12, 13);
      const r2 = wytnijDecyzje(r1.clips, r1.lista, [d], id);
      let r = r2;
      for (const x of r2.lista) r = przywrocDecyzje(r.clips, r.lista, x.id, id) || r;
      console.log(JSON.stringify({{ d, klipy: r2.clips.map((c) => [c.in, c.out]), po: r.clips.map((c) => [c.in, c.out]),
        aktywne: r.lista.filter((x) => x.aktywna).length }}));""")
    assert {k: js["d"][k] for k in ("od", "do", "sek", "tekst", "slowa", "uwaga")} == \
        {k: reczna[k] for k in ("od", "do", "sek", "tekst", "slowa", "uwaga")}
    assert js["klipy"] == segs and len(segs) == 4
    assert js["aktywne"] == 0 and js["po"][0][0] == 0 and js["po"][-1][1] == 10 and \
        all(abs(a[1] - b[0]) < 1e-9 for a, b in zip(js["po"], js["po"][1:]))
