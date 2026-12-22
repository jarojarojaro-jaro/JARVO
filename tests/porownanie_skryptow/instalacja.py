"""Przypadki zachowania skryptów instalacji: build, install_fleet, hqbuild i patch_dashboard.

Każdy przypadek to (nazwa skryptu, argv bez nazwy programu, pliki w bieżącym katalogu, stdin).
Bez zewnętrznych usług i bez sieci: tylko pliki lokalne, ścieżki względne i błędy walidacji
(przypadki z tests/test_build.py, tests/test_install_fleet.py, tests/test_branding.py,
tests/test_hq_zasoby.py i tests/test_powloka.py).
"""

from __future__ import annotations

import json


def _json(wartosc) -> bytes:
    return json.dumps(wartosc, ensure_ascii=False).encode("utf-8")


# ---------------------------------------------------------------- build.py

def _build_cases():
    yield ("build: help", ["--help"], {}, b"")
    yield ("build: krotka_pomoc", ["-h"], {}, b"")
    yield ("build: zla_opcja", ["--zly"], {}, b"")
    yield ("build: zly_uklad", ["--uklad", "kontener"], {}, b"")
    yield ("build: zly_system", ["--system", "bsd"], {}, b"")
    yield ("build: out_bez_wartosci", ["--out"], {}, b"")
    yield ("build: agent_bez_wartosci", ["--agent"], {}, b"")
    yield ("build: bez_zrodla_bez_wartosci", ["--bez-zrodla"], {}, b"")
    yield (
        "build: dane_wzgledna_windows",
        ["--system", "windows", "--dane", "wzgledna"],
        {},
        b"",
    )
    yield (
        "build: dane_zly_znak_windows",
        ["--system", "windows", "--dane", 'C:/a"b'],
        {},
        b"",
    )
    yield (
        "build: dane_puste_windows",
        ["--system", "windows", "--dane", ""],
        {},
        b"",
    )
    yield (
        "build: repo_wzgledny_windows",
        ["--system", "windows", "--dane", "C:/dane", "--repo-dir", "wzgledny"],
        {},
        b"",
    )
    yield (
        "build: py_wzgledny_windows",
        ["--system", "windows", "--dane", "C:/dane", "--py", "wzgledny/python"],
        {},
        b"",
    )
    yield (
        "build: skrot_dane",
        ["--dan", "wzgledna", "--system", "windows"],
        {},
        b"",
    )
    yield (
        "build: rowne_opcje",
        ["--system=windows", "--dane=wzgledna"],
        {},
        b"",
    )


# ---------------------------------------------------------------- install_fleet.py

def _install_fleet_cases():
    hermes = b"#!/bin/sh\nexit 0\n"
    yield ("install_fleet: help", ["--help"], {}, b"")
    yield ("install_fleet: krotka_pomoc", ["-h"], {}, b"")
    yield ("install_fleet: zla_opcja", ["--zly"], {}, b"")
    yield ("install_fleet: czekaj_zly", ["--czekaj-na-skarbiec", "x"], {}, b"")
    yield ("install_fleet: dane_bez_wartosci", ["--dane"], {}, b"")
    yield (
        "install_fleet: bez_sekretow_z_wartoscia",
        ["--bez-sekretow=x"],
        {},
        b"",
    )
    yield (
        "install_fleet: brak_buildu",
        ["--dane", "dane", "--build", "pusty", "--hermes-python", "hermes", "--bez-sekretow"],
        {"hermes": hermes},
        b"",
    )
    yield (
        "install_fleet: brak_buildu_domyslny",
        ["--hermes-python", "hermes", "--bez-sekretow"],
        {"hermes": hermes},
        b"",
    )
    yield (
        "install_fleet: brak_buildu_skrot",
        ["--dan", "dane", "--bu", "pusty", "--her", "hermes", "--bez"],
        {"hermes": hermes},
        b"",
    )
    yield (
        "install_fleet: brak_buildu_rowne",
        ["--dane=dane", "--build=pusty", "--hermes-python=hermes", "--bez-sekretow"],
        {"hermes": hermes},
        b"",
    )
    yield (
        "install_fleet: brak_hermes_python",
        ["--dane", "dane", "--build", "pusty", "--hermes-python", "brak/python", "--bez-sekretow"],
        {"pusty/BUILD.json": b'{"agents": []}\n'},
        b"",
    )
    yield (
        "install_fleet: zly_build_json",
        ["--dane", "dane", "--build", "pusty", "--hermes-python", "hermes", "--bez-sekretow"],
        {"hermes": hermes, "pusty/BUILD.json": b"{"},
        b"",
    )


# ---------------------------------------------------------------- hqbuild.py

def _hqbuild_cases():
    yield ("hqbuild: help", ["--help"], {}, b"")
    yield ("hqbuild: krotka_pomoc", ["-h"], {}, b"")
    yield ("hqbuild: bez_out", [], {}, b"")
    yield ("hqbuild: puste_out", ["--out", ""], {}, b"")
    yield ("hqbuild: out_bez_wartosci", ["--out"], {}, b"")
    yield ("hqbuild: zla_opcja", ["--zly"], {}, b"")
    yield ("hqbuild: nadmiarowy_arg", ["extra"], {}, b"")
    yield ("hqbuild: plugin", ["--out", "out"], {}, b"")


# ---------------------------------------------------------------- patch_dashboard.py

DIST_INDEX = '''import{a as Zx}from"./vendor-1a2b3c.js";
function Qn(e,t){let n=Zx(e,t),r=new Set(e.map(e=>e.path));return n.filter(x=>!r.has(x.path))}
function Korzen(){return(0,$q.jsx)(Nv,{to:`/sessions`,replace:!0})}
function Nieznany(){return(0,$q.jsx)(Nv,{to:`/sessions`,replace:!0})}
const Pasek={id:`app-sidebar`,className:`fixed`};
const Nagl=`lg:hidden fixed top-0 left-0 right-0 z-40 min-h-14`,Zasl=`lg:hidden fixed inset-0 z-40 p-0 block`;
const Odst=`h-14 shrink-0 lg:hidden`;
export function On(a,X,T){let m=a?.can_update_hermes===!0;return T(!0),X.checkHermesUpdate(!1).then(t=>[m,t])}
export const strona=()=>import("./SystemPage-5d6e7f.js");
'''

DIST_SYSTEM = '''export async function Laduj(N,r,t){const on=async(e=!1)=>{if(r?.can_update_hermes!==!1){await N.checkHermesUpdate(e)}};
const deps=[t,r?.can_update_hermes];const ap=()=>{if(r?.can_update_hermes===!1)return `poza`;return `aktualizuj`};
let fn=r?.can_update_hermes!==!1;const [h,u]=await Promise.all([N.getHooks(),N.checkHermesUpdate(!1)]);
return {fn,deps:deps.length,ap:ap(),u,on:typeof on}}
'''

INDEX_HTML = '''<!doctype html>
<html lang="en">
  <head>
    <meta charset="UTF-8" />
    <title>Hermes Agent - Dashboard</title>
    <script type="module" crossorigin src="/assets/index-9f8e7d.js"></script>
  </head>
  <body>
    <div id="root"></div>
  </body>
</html>
'''

POWLOKA = {
    "js": [
        {
            "nazwa": "nav_glowna",
            "wzor": r"(function [\w$]+\(e,t\)\{let n=[\w$]+\(e,t\),r=new Set\()e\.map\(e=>e\.path\)(\))",
            "zamiana": r'\1[...e.map(e=>e.path),"/jarvo"]\2',
            "ile": 1,
            "gotowe": r'new Set\(\[\.\.\.e\.map\(e=>e\.path\),"/jarvo"\]\)',
        },
        {
            "nazwa": "przekierowania",
            "wzor": r"(\(0,[\w$]+\.jsx\)\([\w$]+,\{to:)`/sessions`(,replace:!0\}\))",
            "zamiana": r'\1(typeof window.__JARVO_CEL__=="function"?window.__JARVO_CEL__:function(){return"/sessions"})()\2',
            "ile": 2,
            "gotowe": r'\{to:\(typeof window\.__JARVO_CEL__=="function"\?',
        },
    ],
    "natywnie": [
        {
            "nazwa": "bez_aktualizacji_hermesa",
            "wzor": r"(?<![\w$.])[\w$]+\?\.can_update_hermes(?![\w$])",
            "zamiana": "!1/*jarvo-bez-aktualizacji*/",
            "ile": 5,
            "gotowe": r"!1/\*jarvo-bez-aktualizacji\*/",
        },
        {
            "nazwa": "bez_sprawdzania_aktualizacji",
            "wzor": r"(?<![\w$.])[\w$]+\.checkHermesUpdate\(!1\)",
            "zamiana": "Promise.resolve(null)/*jarvo-bez-sprawdzania*/",
            "ile": 2,
            "gotowe": r"Promise\.resolve\(null\)/\*jarvo-bez-sprawdzania\*/",
        },
    ],
    "css": [
        {"nazwa": "pasek", "selektor": "#app-sidebar", "dowod": "id:`app-sidebar`", "ile": 1},
        {
            "nazwa": "nagl_mobil",
            "selektor": r"header.lg\:hidden.fixed.top-0",
            "dowod": "lg:hidden fixed top-0 left-0 right-0 z-40 min-h-14",
            "ile": 1,
        },
        {
            "nazwa": "zaslona",
            "selektor": r"button.lg\:hidden.fixed.inset-0",
            "dowod": "lg:hidden fixed inset-0 z-40 p-0 block",
            "ile": 1,
        },
        {
            "nazwa": "odstep",
            "selektor": r"div.h-14.shrink-0.lg\:hidden",
            "dowod": "h-14 shrink-0 lg:hidden",
            "ile": 1,
        },
    ],
}

FAKE_I18N = (
    "var s={af:`Afrikaans`,de:`Deutsch`,en:`English`};"
    "var d={common:{save:`Save`,cancel:`Cancel`},app:{nav:{sessions:`Sessions`}}},h={common:{save:`Speichern`}},"
    "k={en:d,zh:h,de:h},M=`hermes-locale`;"
    "function N(e){return Object.keys(k).includes(e)}"
    "function P(){try{let e=localStorage.getItem(M);if(e&&N(e))return e}catch{}return`en`}"
    "export{k as TR,P as initial};"
)


def _brand(powloka: dict | None = None, pl: dict | None = None) -> dict[str, bytes]:
    return {
        "branding/favicon.ico": b"\x00\x00\x01\x00ico",
        "branding/favicon.svg": b"<svg/>",
        "branding/powloka.js": b"/* powloka */\n",
        "branding/powloka.json": _json(POWLOKA if powloka is None else powloka),
        "branding/i18n/pl.json": _json({"common": {"save": "Zapisz"}} if pl is None else pl),
    }


def _dist(index: str = INDEX_HTML, assets: dict[str, str] | None = None) -> dict[str, bytes]:
    pliki = {"dist/index.html": index.encode("utf-8")}
    for nazwa, tekst in (assets or {
        "index-9f8e7d.js": DIST_INDEX,
        "SystemPage-5d6e7f.js": DIST_SYSTEM,
        "vendor-1a2b3c.js": "export const a=(e,t)=>e;\n",
    }).items():
        pliki[f"dist/assets/{nazwa}"] = tekst.encode("utf-8")
    return pliki


def _patch_dashboard_cases():
    yield ("patch_dashboard: help", ["--help"], {}, b"")
    yield ("patch_dashboard: krotka_pomoc", ["-h"], {}, b"")
    yield ("patch_dashboard: help_z_argumentem", ["--help", "x"], {}, b"")
    yield ("patch_dashboard: brak_brand", [], {}, b"")
    yield ("patch_dashboard: zla_opcja", ["branding", "--zly"], {}, b"")
    yield ("patch_dashboard: brak_web_i_env", ["branding"], {}, b"")
    yield ("patch_dashboard: web_pusty_string", ["branding", "--web", ""], {}, b"")
    yield ("patch_dashboard: web_brak_index", ["branding", "--web", "pusty"], {}, b"")
    yield (
        "patch_dashboard: web_brak_index_natywnie",
        ["branding", "--web", "pusty", "--natywnie"],
        {},
        b"",
    )
    yield (
        "patch_dashboard: web_brak_tytulu",
        ["branding", "--web", "dist", "--natywnie"],
        {
            **_brand(powloka={"js": [], "natywnie": [], "css": []}),
            **_dist("<html><head></head><body></body></html>", {}),
        },
        b"",
    )
    yield (
        "patch_dashboard: natywna_latka",
        ["branding", "--web", "dist", "--natywnie"],
        {**_brand(), **_dist()},
        b"",
    )
    yield (
        "patch_dashboard: natywna_scisla",
        ["branding", "--web", "dist", "--natywnie"],
        {
            **_brand(
                powloka={
                    "js": [],
                    "natywnie": [{
                        "nazwa": "proba",
                        "wzor": "can_update_hermes",
                        "zamiana": "!1",
                        "ile": 1,
                        "gotowe": "!1",
                    }],
                    "css": [],
                }
            ),
            **_dist(INDEX_HTML, {"a.js": "can_update_hermes can_update_hermes"}),
        },
        b"",
    )
    yield (
        "patch_dashboard: add_polish",
        ["branding", "--web", "dist", "--natywnie"],
        {
            **_brand(
                powloka={"js": [], "natywnie": [], "css": []},
                pl={"common": {"save": "Zapisz"}, "app": {"nav": {"sessions": "Sesje"}}},
            ),
            **_dist(INDEX_HTML, {"i18n-XYZ.js": FAKE_I18N}),
        },
        b"",
    )


def przypadki():
    yield from _build_cases()
    yield from _install_fleet_cases()
    yield from _hqbuild_cases()
    yield from _patch_dashboard_cases()
