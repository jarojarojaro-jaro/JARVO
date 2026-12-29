"""Limit konta sesji omp w pasku rozmówcy od razu, z godziną odnowy: zdarzenie `rozmowca.stan` z prawdziwego stan.json
skrzynki, ta sama godzina w liście po ponownym otwarciu panelu i napis z komponentu paska po polsku i angielsku."""
import datetime
import json
import os
import shutil
import subprocess
import time
import zoneinfo

import pytest

from conftest import REPO
from test_centrum_silnik import _ramki_z_czasem, c, czekaj  # noqa: F401

PASEK = r"""
const fs = require("fs"), vm = require("vm"), path = require("path");
const src = process.argv[1], zd = JSON.parse(process.argv[2]);
const czytaj = (p) => fs.readFileSync(path.join(src, p), "utf8");
const wytnij = (t, od, doo) => { const a = t.indexOf(od); return t.slice(a, t.indexOf(doo, a)); };
const pasek = czytaj("30-pasek.js");
const ctx = vm.createContext({ console, Date, Intl, window: {}, stanRozmowcy: (r) => r.stan,
  localStorage: { getItem: () => null, setItem: () => {} }, document: { documentElement: {} }, navigator: { language: "pl" } });
vm.runInContext(czytaj("04-i18n.js") + "\n" + czytaj("14-czas.js") + "\n" + czytaj("15-os.js") + "\n"
  + wytnij(pasek, "function slowoStanu", "\n}") + "\n}\n;globalThis.w = { T, Os, slowoStanu };", ctx);
const { T, Os, slowoStanu } = ctx.w;
const s = Os.zastosujZdarzenie({ rozmowcy: [{ klucz: zd.klucz, stan: "pracuje" }], watki: {}, os: {}, przebiegi: {} }, "rozmowca.stan", zd, 1);
const po = Os.zastosujZdarzenie(s, "rozmowca.stan", { ...zd, stan: "wolny", limit_do: null }, 2).rozmowcy[0];
const wynik = [...["pl", "en"].map((j) => { T.wymus = j; return slowoStanu(s.rozmowcy[0]); }), po.stan, po.limit_do];
console.log(JSON.stringify(wynik));
"""


@pytest.mark.parametrize("klucz", ["s:op", "s:gpu"])
def test_godzina_odnowy_limitu_od_razu_i_po_otwarciu_panelu(c, klucz):  # noqa: F811
    w = c.so.rdzen.wpisy(c.home)[klucz[2:]]
    w.katalogi()
    czekaj(lambda: c.rozmowcy()[klucz]["stan"] == "wolny", opis="wolny na starcie")
    do = int(time.time()) + 5400
    c.so.rdzen.zapisz_stan(w, limit={"do": do, "od": time.time(), "tura": "20261228-120000-abcdef"}, tura=None)
    _t, zd = czekaj(lambda: next(((t, d) for t, d in _ramki_z_czasem(c, "rozmowca.stan")
                                  if d["klucz"] == klucz and d["stan"] == "limit"), None), opis="limit w zdarzeniu")
    assert zd["limit_do"] == do and c.rozmowcy()[klucz]["limit_do"] == do
    c.so.rdzen.zapisz_stan(w, limit={"do": time.time() - 1})
    czekaj(lambda: c.rozmowcy()[klucz]["stan"] == "wolny" and not c.rozmowcy()[klucz]["limit_do"], opis="po odnowieniu")
    ostatnie = [d for _t, d in _ramki_z_czasem(c, "rozmowca.stan") if d["klucz"] == klucz][-1]
    assert ostatnie["stan"] == "wolny" and ostatnie["limit_do"] is None
    node = shutil.which("node")
    if node is None:
        pytest.skip("napis paska wymaga node")
    r = subprocess.run([node, "-e", PASEK, str(REPO / "hq/web/src"), json.dumps(zd)], capture_output=True, text=True,
                       timeout=20, env={**os.environ, "TZ": "Europe/Warsaw"})
    assert r.returncode == 0, r.stderr
    godzina = datetime.datetime.fromtimestamp(do, zoneinfo.ZoneInfo("Europe/Warsaw")).strftime("%H:%M")
    pl, en, stan, limit_do = json.loads(r.stdout)
    assert godzina in pl and godzina in en and pl != en and (stan, limit_do) == ("wolny", None)
