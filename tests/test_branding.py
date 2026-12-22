"""Branding dashboardu: nowe nazwy zmienionych plików (cache przeglądarki) i skórka terminala; w instalacji natywnej
łatka kopii dista (--web --natywnie: bez „Update Hermes”, checkout Hermesa czysty) i jej katalog w <program>/web-dist
(jarvo/hermes.py, dist_jarva)."""

from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys

import pytest
import yaml

from conftest import REPO, load_script

sys.path.insert(0, str(REPO))

NODE = shutil.which("node")

# fragmenty dista Hermesa 0.21.5 (index-*.js i SystemPage-*.js) z innymi nazwami zmiennych niż w oryginale: powłoka
# (jak w tests/test_powloka.py) i miejsca aktualizacji Hermesa (H16): 5 × can_update_hermes, 2 × checkHermesUpdate(!1)
DIST_INDEX = """import{a as Zx}from"./vendor-1a2b3c.js";
function Qn(e,t){let n=Zx(e,t),r=new Set(e.map(e=>e.path));return n.filter(x=>!r.has(x.path))}
function Korzen(){return(0,$q.jsx)(Nv,{to:`/sessions`,replace:!0})}
function Nieznany(){return(0,$q.jsx)(Nv,{to:`/sessions`,replace:!0})}
const Pasek={id:`app-sidebar`,className:`fixed`};
const Nagl=`lg:hidden fixed top-0 left-0 right-0 z-40 min-h-14`,Zasl=`lg:hidden fixed inset-0 z-40 p-0 block`;
const Odst=`h-14 shrink-0 lg:hidden`;
export function On(a,X,T){let m=a?.can_update_hermes===!0;return T(!0),X.checkHermesUpdate(!1).then(t=>[m,t])}
export const strona=()=>import("./SystemPage-5d6e7f.js");
"""
DIST_SYSTEM = """export async function Laduj(N,r,t){const on=async(e=!1)=>{if(r?.can_update_hermes!==!1){await N.checkHermesUpdate(e)}};
const deps=[t,r?.can_update_hermes];const ap=()=>{if(r?.can_update_hermes===!1)return `poza`;return `aktualizuj`};
let fn=r?.can_update_hermes!==!1;const [h,u]=await Promise.all([N.getHooks(),N.checkHermesUpdate(!1)]);
return {fn,deps:deps.length,ap:ap(),u,on:typeof on}}
"""
INDEX_HTML = """<!doctype html>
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
"""


def _dist(katalog, index: str = DIST_INDEX, system: str = DIST_SYSTEM):
    (katalog / "assets").mkdir(parents=True)
    (katalog / "index.html").write_text(INDEX_HTML, encoding="utf-8")
    (katalog / "assets" / "index-9f8e7d.js").write_text(index, encoding="utf-8")
    (katalog / "assets" / "SystemPage-5d6e7f.js").write_text(system, encoding="utf-8")
    (katalog / "assets" / "vendor-1a2b3c.js").write_text("export const a=(e,t)=>e;\n", encoding="utf-8")
    return katalog


def _plik(katalog, przedrostek: str) -> str:
    pliki = list((katalog / "assets").glob(f"{przedrostek}-*.js"))
    assert len(pliki) == 1, pliki
    return pliki[0].read_text(encoding="utf-8")


def test_skin_and_profiles_use_jarvo_branding():
    skin = yaml.safe_load((REPO / "branding" / "skin-jarvo.yaml").read_text(encoding="utf-8"))
    assert skin["name"] == "jarvo" and skin["branding"]["agent_name"] == "Jarvo"
    for name in ["_host", "jarvo", "jarvo-sherlock", "jarvo-web", "jarvo-studio", "jarvo-wideo"]:
        cfg = yaml.safe_load((REPO / "profiles" / name / "config.yaml").read_text(encoding="utf-8"))
        assert cfg["display"]["skin"] == "jarvo", name
    ico = (REPO / "branding" / "favicon.ico").read_bytes()
    assert ico[:4] == b"\x00\x00\x01\x00"                # prawdziwy plik ICO, nie SVG pod złą nazwą


FAKE_I18N = (
    "var s={af:`Afrikaans`,de:`Deutsch`,en:`English`};"
    "var d={common:{save:`Save`,cancel:`Cancel`},app:{nav:{sessions:`Sessions`}}},h={common:{save:`Speichern`}},"
    "k={en:d,zh:h,de:h},M=`hermes-locale`;"
    "function N(e){return Object.keys(k).includes(e)}"
    "function P(){try{let e=localStorage.getItem(M);if(e&&N(e))return e}catch{}return`en`}"
    "export{k as TR,P as initial};"
)


def test_polish_translation_covers_dashboard_sections():
    import json

    pl = json.loads((REPO / "branding" / "i18n" / "pl.json").read_text(encoding="utf-8"))
    for section in ("common", "app", "status", "sessions", "cron", "config", "env", "kanban", "achievements"):
        assert section in pl
    assert pl["app"]["nav"]["plugin_jarvo-hq"] == "Jarvo"
    # placeholdery zostają jak w oryginale
    assert "{count}" in pl["sessions"]["selectedCount"] and "{what}" in pl["common"]["loadFailed"]


LOGIN_FIXTURE = """\
_LOGIN_HTML_TEMPLATE = \"\"\"\\
<!doctype html>
<html lang="en">
<head><title>Sign in — Jarvo</title>
<style>
  :root {{ --midground: #ffac02; }}
</style></head>
<body><main>
  <div class="brand">Nous<span class="dot"></span>Research</div>
  <div class="card"><h1>Sign in</h1>
    <p class="subtitle">Choose a sign-in method to continue to Jarvo HQ.</p>
{provider_buttons}
  </div>
  <footer><span class="sep"></span>Public bind &middot; Auth required<span class="sep"></span></footer>
</main>{password_script}</body></html>
\"\"\"

_NOTICE_HTML_TEMPLATE = \"\"\"\\
<html lang="en"><head><title>{title}</title>
<style>
  :root { --midground: #ffac02; }
</style></head><body><h1>{heading}</h1>{body}</body></html>
\"\"\"


def _render_notice_html(*, title, heading, body):
    return _NOTICE_HTML_TEMPLATE.replace("{title}", title).replace("{heading}", heading).replace("{body}", body)


_EMPTY_HTML = _render_notice_html(
    title="Sign-in unavailable — Hermes Agent",
    heading="Sign-in unavailable",
    body="<p>no providers</p>",
)


def _password_form(plabel):
    return (
        f'        <div class="form-title">Sign in with {plabel}</div>\\n'
        f'          <span class="field-label">Username</span>\\n'
        f'          <span class="field-label">Password</span>\\n'
        f'        <button class="provider-btn" type="submit">Sign in</button>\\n'
    )
"""


