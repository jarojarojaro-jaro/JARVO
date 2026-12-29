#!/usr/bin/env python3
"""Branding Jarvo w statycznych zasobach dashboardu Hermesa (budowa obrazu i instalacja natywna).

    python3 patch_dashboard.py <katalog-z-favicon>                              # ścieżka z JARVO_HERMES_DIR
    python3 patch_dashboard.py <katalog-z-favicon> --web <dist> --natywnie      # instalacja natywna: kopia dista

Zmienia teksty i ikony widoczne dla użytkownika (tytuł karty, logo w menu, nazwę marki, etykiety motywów,
stronę logowania) i zakłada powłokę /jarvo (branding/powloka.json, docs/HQ.md „Powłoka”): Jarvo pierwszy w menu,
przekierowania Hermesa ("/" i nieznany adres) do /jarvo, w index.html krytyczny CSS i skrypt powłoki
(branding/powloka.js). Przejścia na /sessions po restarcie gatewaya i aktualizacji zostają (tam Hermes pokazuje
dziennik akcji). Licencja MIT i autorzy Hermesa: docs/SOURCES.md.

Podmiany tekstów są opcjonalne: nowa wersja Hermesa z innym układem plików nie wywraca budowy, tylko wypisuje,
czego nie znalazła. Powłoka jest ścisła: każdy wzór z powloka.json musi trafić dokładnie tyle razy, ile zapisano,
inaczej skrypt kończy się kodem 1 i budowa obrazu staje (tak samo brak tytułu karty).

    JARVO_HERMES_DIR=<katalog>   katalog Hermesa (np. testowy dist z próbki)
    --web <dist>                 łata tylko ten katalog dista (instalacja natywna: kopia web_dist w
                                 <program>/web-dist/, jarvo/hermes.py; docs/NATYWNIE.md S12, I12). Pliki Pythona
                                 Hermesa (strona logowania, motywy na serwerze, klucz jednorazowy) zostają bez zmian,
                                 więc checkout Hermesa jest czysty: na 127.0.0.1 nie ma logowania (I11), a w trybie
                                 LAN logowanie daje dostawca Hermesa.
    --natywnie                   także grupa „natywnie” z powloka.json, tak samo ściśle: bez przycisku „Update
                                 Hermes” i bez sprawdzania aktualizacji w panelu (H16: `hermes update` zerwałby pin
                                 z vendor/natywne.yaml; Jarvo aktualizuje `jarvo update`).
                                 chowa ten przycisk (aktualizację robi obraz).
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import shutil
import sys
from pathlib import Path

HERMES: Path | None = Path(os.environ["JARVO_HERMES_DIR"]) if os.environ.get("JARVO_HERMES_DIR") else None
WEB: Path | None = HERMES / "hermes_cli" / "web_dist" if HERMES is not None else None


CHANGED: set[Path] = set()


def sub_all(files, pattern: str, repl: str, label: str, flags=0) -> int:
    n = 0
    for f in files:
        text = f.read_text(encoding="utf-8")
        new, k = re.subn(pattern, repl, text, flags=flags)
        if k:
            f.write_text(new, encoding="utf-8", newline="\n")      # „\n” także na Windows: te same bajty co w obrazie
            CHANGED.add(f)
            n += k
    print(f"  {'✓' if n else '·'} {label}: {n}")
    return n


def stop(msg: str) -> None:
    """Powłoka /jarvo nie pasuje do tego dista Hermesa: budowa obrazu ma stanąć, nie przejść po cichu."""
    print(f"✗ powłoka Jarvo: {msg}\n  Popraw wzory w branding/powloka.json pod nową wersję Hermesa (docs/HQ.md „Powłoka”).",
          file=sys.stderr)
    sys.exit(1)


def sub_exact(files, wzor: str, zamiana: str, ile: int, nazwa: str, gotowe: str | None = None) -> int:
    """Podmiana z dokładną liczbą trafień we wszystkich plikach razem (inna liczba = stop). Gdy wzór nie trafia,
    a ślad podmiany (`gotowe`) jest dokładnie `ile` razy, dist jest już zmieniony i nic nie robimy."""
    rx = re.compile(wzor)
    teksty = {f: f.read_text(encoding="utf-8") for f in files}
    n = sum(len(rx.findall(t)) for t in teksty.values())
    if n == 0 and gotowe and sum(len(re.findall(gotowe, t)) for t in teksty.values()) == ile:
        print(f"  · {nazwa}: już jest")
        return 0
    if n != ile:
        stop(f"wzór „{nazwa}” trafia {n} raz(y), oczekiwane {ile}")
    for f, t in teksty.items():
        new, k = rx.subn(zamiana, t)
        if k:
            f.write_text(new, encoding="utf-8", newline="\n")
            CHANGED.add(f)
    print(f"  ✓ {nazwa}: {n}")
    return n


# Krytyczny CSS powłoki (<style id="jarvo-powloka"> w index.html). Selektory chowanych elementów pochodzą
# z powloka.json („css”), reszta jest stała. Trzy atrybuty <html>: data-jarvo-wstepnie (zasłona startowa,
# skrypt powłoki), data-jarvo-app (powłoka Hermesa ukryta przez aplikację), data-jarvo-gotowe (zasłona znika).
# Zasłona ma tło aktywnego motywu dashboardu (--background-base z bootstrapu motywu Hermesa w <head>), nie motywu
# systemu: menu Hermesa rysuje się w motywie dashboardu, więc start nie błyska innym kolorem.
POWLOKA_CSS = """@@APP@@ { display: none !important; }
html[data-jarvo-app], html[data-jarvo-app] body { overflow: hidden; background: #111113; }
@media (prefers-color-scheme: light) { html[data-jarvo-app], html[data-jarvo-app] body { background: #FBFBFA; } }
html[data-jarvo-wstepnie] body::before { content: ""; position: fixed; inset: 0; z-index: 2147483000;
  background: var(--background-base, #111113); pointer-events: none; transition: opacity .15s; }
html[data-jarvo-wstepnie][data-jarvo-gotowe] body::before { opacity: 0; }
@@EMBED@@ { display: none !important; }
html[data-jarvo-zablokuj] body { display: none !important; }"""


def powloka_css(dane: dict) -> str:
    sel = [c["selektor"] for c in dane["css"]]
    return (POWLOKA_CSS.replace("@@APP@@", ",\n".join(f"html[data-jarvo-app] {x}" for x in sel))
            .replace("@@EMBED@@", ",\n".join(f"html[data-jarvo-embed] {x}" for x in sel)))


def patch_powloka(assets: list[Path], index: Path, brand: Path, natywnie: bool = False) -> int:
    """Powłoka /jarvo: menu, przekierowania i dowody selektorów w dist (ściśle), CSS i skrypt w index.html (raz).
    `natywnie`: także grupa „natywnie” (bez aktualizacji Hermesa z panelu, H16)."""
    dane = json.loads((brand / "powloka.json").read_text(encoding="utf-8"))
    n = 0
    for w in dane["js"] + ((dane.get("natywnie") or []) if natywnie else []):
        n += sub_exact(assets, w["wzor"], w["zamiana"], w["ile"], f"powłoka: {w['nazwa']}", w.get("gotowe"))
    teksty = [f.read_text(encoding="utf-8") for f in assets]
    for c in dane["css"]:
        k = sum(t.count(c["dowod"]) for t in teksty)
        if k != c["ile"]:
            stop(f"element „{c['nazwa']}” ({c['selektor']}): dowód „{c['dowod']}” jest {k} raz(y), oczekiwane {c['ile']}")
    print(f"  ✓ powłoka: elementy do ukrycia w dist: {len(dane['css'])}")
    html = index.read_text(encoding="utf-8")
    if 'id="jarvo-powloka"' not in html:
        if "</head>" not in html:
            stop("index.html bez </head>")
        html = html.replace("</head>", f'<style id="jarvo-powloka">\n{powloka_css(dane)}\n</style>\n  </head>', 1)
        n += 1
    if 'id="jarvo-powloka-js"' not in html:
        js = (brand / "powloka.js").read_text(encoding="utf-8").strip()
        m = re.search(r"<body[^>]*>", html)
        if not m or "</script" in js.lower():
            stop("index.html bez <body> albo skrypt powłoki z </script>")
        html = html[:m.end()] + f'\n    <script id="jarvo-powloka-js">\n{js}\n</script>' + html[m.end():]
        n += 1
    index.write_text(html, encoding="utf-8", newline="\n")
    print("  ✓ powłoka: CSS i skrypt w index.html")
    return n


# Lekki start /jarvo (docs/HQ.md §2c). Pakiet dashboardu to ponad 1 MB skryptów i kroje z sieci, a Jarvo bierze z niego
# tylko Reacta. Skrypt „jarvo-lekki” decyduje w przeglądarce: na /jarvo wczytuje dist/start.js wtyczki, a na każdej
# innej stronie, w ramce i przy ?pelny=1 wstawia te same znaczniki, które stały w <head>. Awaria i 7 s bez gotowego
# widoku prowadzą na ?pelny=1.
LEKKI_SKRYPT = re.compile(r'[ \t]*<script type="module"[^>]* src="[^"]*/assets/index-[^"]+\.js"[^>]*></script>\n?')
LEKKI_REACT = re.compile(r'<link rel="modulepreload"[^>]* href="([^"]*/assets/react-vendor-[\w-]+\.js)"')
LEKKI_LINKI = re.compile(r'[ \t]*<link\s+(?:rel="modulepreload"|rel="stylesheet"|rel="preconnect")[^>]*?\s'
                         r'href="(?:[^"]*/assets/|https://fonts\.)[^"]*"[^>]*>\n?')
LEKKI_JS = """(function () {
  var w = window, d = document, b = (w.__HERMES_BASE_PATH__ || "").replace(/\\/+$/, "");
  var jarvo = location.pathname.replace(/\\/+$/, "") === b + "/jarvo", q = /[?&]pelny=1(&|$)/.test(location.search);
  // Bez logowania zakładkę wpuszcza token sesji; gdy strona go nie ma, zdobywa go (albo mówi, jak wejść) sam Hermes.
  // Nazwa w dwóch częściach: serwer (siec.z_kluczem_sesji) uznaje stronę z całą nazwą za już zaopatrzoną w token.
  if (!jarvo || q || w.top !== w.self || !(w.__HERMES_AUTH_REQUIRED__ || w["__HERMES_SESSION_" + "TOKEN__"])) {
    d.write(@@PELNY@@.replace(/ (href|src)="\\/assets\\//g, ' $1="' + b + "/assets/"));
    return;
  }
  var przejscie = false;
  w.__JARVO_REACT__ = b + "@@REACT@@";
  w.__JARVO_PELNY__ = function (e) {
    if (przejscie) return;
    przejscie = true;
    console.error("Jarvo: lekki start", e);
    var u = new URL(location.href);
    u.searchParams.set("pelny", "1");
    location.replace(u.href);
  };
  setTimeout(function () { if (!d.documentElement.hasAttribute("data-jarvo-gotowe")) w.__JARVO_PELNY__("7 s"); }, 7000);
  var l = d.createElement("link"), s = d.createElement("script");
  l.rel = "modulepreload"; l.href = w.__JARVO_REACT__;
  s.src = b + "/dashboard-plugins/jarvo-hq/dist/start.js";
  s.onerror = function () { w.__JARVO_PELNY__("start.js"); };
  d.head.appendChild(l); d.head.appendChild(s);
})();"""


def patch_lekki(index: Path) -> bool:
    """Lekki start w index.html (raz). Strona o nieznanym kształcie zostaje z pełnym dashboardem."""
    html = index.read_text(encoding="utf-8")
    if 'id="jarvo-lekki"' in html:
        return True
    react, koniec = LEKKI_REACT.search(html), html.find('<script id="jarvo-powloka-js">')
    skrypty = LEKKI_SKRYPT.findall(html)
    if not react or len(skrypty) != 1 or koniec < 0:
        print("  lekki start /jarvo: nieznany index.html, zostaje pełny dashboard")
        return False
    znaczniki = "".join(z.strip() + "\n" for z in LEKKI_LINKI.findall(html) + skrypty)
    html = LEKKI_LINKI.sub("", LEKKI_SKRYPT.sub("", html))
    js = (LEKKI_JS.replace("@@PELNY@@", json.dumps(znaczniki).replace("</", "<\\/")).replace("@@REACT@@", react[1]))
    koniec = html.index("</script>", html.index('<script id="jarvo-powloka-js">')) + len("</script>")
    html = html[:koniec] + f'\n    <script id="jarvo-lekki">\n{js}\n</script>' + html[koniec:]
    index.write_text(html, encoding="utf-8", newline="\n")
    print("  ✓ lekki start /jarvo")
    return True


def bust_cache(assets_dir: Path, index: Path) -> int:
    """Nowe nazwy dla zmienionych plików JS (i wszystkich, które je importują).

    Dashboard serwuje /assets/* z `Cache-Control: immutable` na rok, a nazwa pliku to hash treści
    z builda Hermesa. Po podmianie treści przeglądarka trzymałaby starą wersję, więc zmieniony plik
    dostaje przyrostek zależny od treści, a zmiana nazwy przechodzi w górę po importach aż do
    index.html (który nie jest cache'owany na stałe).
    """
    files = sorted(assets_dir.glob("*.js"))
    changed = {f for f in CHANGED if f.parent == assets_dir}
    if not changed:
        return 0
    digest = hashlib.sha1(b"".join(f.read_bytes() for f in sorted(changed))).hexdigest()[:6]
    texts = {f: f.read_text(encoding="utf-8") for f in files}
    names = {f.name for f in changed}
    grew = True
    while grew:  # domknięcie: kto importuje zmieniony plik, sam się zmienia
        grew = False
        for f in files:
            if f.name not in names and any(n in texts[f] for n in names):
                names.add(f.name); grew = True
    rename = {n: n[:-3] + f"-t{digest}.js" for n in names}
    pattern = re.compile("|".join(re.escape(n) for n in sorted(rename, key=len, reverse=True)))
    for f in files:
        new = pattern.sub(lambda m: rename[m.group(0)], texts[f])
        target = assets_dir / rename.get(f.name, f.name)
        target.write_text(new, encoding="utf-8", newline="\n")
        if target != f:
            f.unlink()
    html = index.read_text(encoding="utf-8")
    index.write_text(pattern.sub(lambda m: rename[m.group(0)], html), encoding="utf-8", newline="\n")
    print(f"  ✓ nowe nazwy plików (bez starej wersji w cache przeglądarki): {len(rename)}")
    return len(rename)


# Scalanie tłumaczenia z angielskim (jak defineLocale w dashboardzie): brakujący klucz = tekst angielski.
MERGE_JS = ("((a,b)=>{const m=(x,y)=>{if(!x||typeof x!='object'||Array.isArray(x)||!y||typeof y!='object'"
            "||Array.isArray(y))return y??x;const r={...x};for(const[k,v]of Object.entries(y)){if(v!==void 0)"
            "r[k]=m(r[k],v)}return r};return m(a,b)})")


def add_polish(assets: list[Path], index: Path, pl_json: Path) -> int:
    """Język polski w dashboardzie: tłumaczenie z branding/i18n/pl.json dopisane do mapy języków,
    „Polski” w przełączniku i polski jako język domyślny (dopóki ktoś nie wybierze innego)."""
    if not pl_json.is_file():
        print("  · polski: brak pl.json")
        return 0
    data = json.dumps(json.loads(pl_json.read_text(encoding="utf-8")), ensure_ascii=False, separators=(",", ":"))
    done = 0
    for f in assets:
        text = f.read_text(encoding="utf-8")
        if "hermes-locale" not in text or "Afrikaans" not in text:
            continue
        if ",pl:" in text and "Polski" in text:
            print("  · polski: już jest")
            return 0
        new, k1 = re.subn(r"([\w$]+)=\{en:([\w$]+),zh:",
                          lambda m: f"{m.group(1)}={{en:{m.group(2)},pl:{MERGE_JS}({m.group(2)},{data}),zh:", text, count=1)
        new, k2 = re.subn(r"=\{af:`Afrikaans`,", "={af:`Afrikaans`,pl:`Polski`,", new, count=1)
        new, k3 = re.subn(r"(localStorage\.getItem\([\w$]+\);if\([\w$]+&&[\w$]+\([\w$]+\)\)return [\w$]+\}catch\{\}return)`en`",
                          r"\1`pl`", new, count=1)
        if not (k1 and k2):
            print(f"  · polski: nie rozpoznano układu pliku języków (mapa {k1}, nazwy {k2})")
            return 0
        f.write_text(new, encoding="utf-8", newline="\n")
        CHANGED.add(f)
        done = 1
        print(f"  ✓ polski: tłumaczenie, przełącznik, domyślny ({'tak' if k3 else 'nie znaleziono'})")
        break
    if done:
        sub_all([index], r'<html lang="en"', '<html lang="pl"', "język strony")
        # pozycje menu bez klucza tłumaczenia (Files, MCP, Channels…) i zakładki pluginów dostają klucz
        # app.nav.<klucz>; bez tłumaczenia zostaje oryginalna etykieta
        sub_all(assets, r"path:`/(files|mcp|channels|webhooks|pairing|system)`,label:",
                r"path:`/\1`,labelKey:`\1`,label:", "menu: klucze tłumaczeń")
        sub_all(assets, r"\{path:([\w$]+)\.tab\.path,label:\1\.label,",
                r"{path:\1.tab.path,labelKey:`plugin_`+\1.name,label:\1.label,", "menu: zakładki pluginów")
    return done


SESSION_CARD = ("flex min-w-0 max-w-full flex-col gap-2 border border-border p-3 sm:flex-row sm:items-center "
                "sm:justify-between")
SESSION_LABELS = {"Total": "statTotal", "Active in store": "statActive", "Archived": "statArchived",
                  "Messages": "statMessages", "Sources": "statSources", "Import sessions": "importSessions"}


def patch_sessions(assets: list[Path]) -> int:
    """Strona Sesje: otwiera się na Historii (tam: otwórz, wznów w czacie, zmień nazwę, usuń, zaznacz wiele),
    karty „Ostatnie sesje” w Przeglądzie są klikalne (otwierają rozmowę w czacie), a etykiety wpisane
    w kod po angielsku biorą tłumaczenie (klucze sessions.* w pl.json; brak klucza = angielski)."""
    files = [f for f in assets if "Active in store" in f.read_text(encoding="utf-8")]
    if not files:
        print("  · sesje: nie znaleziono strony sesji")
        return 0
    n = sub_all(files, r"useState\)\(`overview`\)(,\[[\w$]+,[\w$]+\]=\(0,[\w$]+\.useState\)\(`chats`\))",
                r"useState)(`list`)\1", "sesje: domyślnie Historia")
    n += sub_all(files,
                 r"children:([\w$]+)\.status\.recentSessions(.{0,400}?)children:([\w$]+)\.map\(([\w$]+)=>"
                 r"\(0,([\w$]+)\.jsxs\)\(`div`,\{className:`" + re.escape(SESSION_CARD) + "`",
                 lambda m: (f"children:{m.group(1)}.status.recentSessions{m.group(2)}children:{m.group(3)}.map("
                            f"{m.group(4)}=>(0,{m.group(5)}.jsxs)(`div`,{{role:`button`,tabIndex:0,"
                            f"title:{m.group(1)}.sessions.resumeInChat,"
                            f"onClick:()=>location.assign(`/chat?resume=${{encodeURIComponent({m.group(4)}.id)}}`),"
                            f"onKeyDown:k=>{{k.key===`Enter`&&location.assign(`/chat?resume=${{encodeURIComponent({m.group(4)}.id)}}`)}},"
                            f"className:`cursor-pointer transition-colors hover:bg-muted/40 {SESSION_CARD}`"),
                 "sesje: klikalne karty ostatnich sesji", flags=re.S)
    for f in files:
        text = f.read_text(encoding="utf-8")
        m = re.search(r"label:([\w$]+)\.sessions\.overview", text)
        if not m:
            continue
        t = m.group(1)
        for en, key in SESSION_LABELS.items():
            n += sub_all([f], rf"children:`{re.escape(en)}`", f"children:{t}.sessions.{key}??`{en}`", f"sesje: „{en}”")
        n += sub_all([f], r"\?`Any chat source`:", f"?({t}.sessions.anyChatSource??`Any chat source`):",
                     "sesje: „Any chat source”")
    return n


# Strona logowania: marka Jarvo (logo, biel i czerwień, fonty VT323 / IBM Plex Mono jak w motywie Fosfor, linie CRT)
# i polskie napisy. Hermes buduje ją z szablonu str.format (w CSS podwójne klamry), więc CSS doklejamy osobno
# do szablonu logowania (klamry podwojone) i do strony „brak metod logowania” (klamry pojedyncze).
LOGIN_TEXTS = [
    (r'<html lang="en">', '<html lang="pl">', "język"),
    (r"<title>Sign in — Jarvo</title>", "<title>Logowanie — Jarvo</title>", "tytuł karty"),
    (r"<h1>Sign in</h1>", "<h1>Zaloguj się</h1>", "nagłówek"),
    (r"Choose a sign-in method to continue to Jarvo(?: HQ)?\.", "Wejście do Jarvo: Twojej floty agentów.", "opis"),
    (r"Public bind &middot; Auth required", "Dostęp tylko po zalogowaniu", "stopka"),
    (r"f'Sign in with \{", "f'Zaloguj przez {", "przycisk dostawcy"),
    (r"Sign in with \{plabel\}", "Nazwa użytkownika i hasło", "tytuł formularza"),
    (r'<span class="field-label">Username</span>', '<span class="field-label">Użytkownik</span>', "pole użytkownika"),
    (r'<span class="field-label">Password</span>', '<span class="field-label">Hasło</span>', "pole hasła"),
    (r'type="submit">Sign in</button>', 'type="submit">Zaloguj</button>', "przycisk"),
    (r"'Invalid username or password\.'", "'Zły użytkownik albo hasło.'", "błąd hasła"),
    (r"'Network error\. Please try again\.'", "'Błąd sieci. Spróbuj ponownie.'", "błąd sieci"),
    (r'title="Sign-in unavailable — Hermes Agent"', 'title="Logowanie niedostępne — Jarvo"', "tytuł (brak metod)"),
    (r'heading="Sign-in unavailable"', 'heading="Logowanie niedostępne"', "nagłówek (brak metod)"),
]
LOGIN_CSS = """
  /* ---- Jarvo: biel i czerwień, fonty i linie CRT motywu Fosfor (branding/patch_dashboard.py) ---- */
@@FONTS@@
  :root {
    --background-base: #10131C;
    --background: #10131C;
    --midground: #D4213D;
    --foreground: #F2F1E8;
    --jarvo-red-hi: #FF4D63;
    --hairline: color-mix(in srgb, #D4213D 30%, transparent);
    --hairline-strong: color-mix(in srgb, #D4213D 55%, transparent);
  }
  html, body { font-family: 'IBM Plex Mono', ui-monospace, monospace; }
  body {
    background-image:
      radial-gradient(ellipse at top, color-mix(in srgb, #D4213D 14%, transparent) 0%, transparent 60%),
      repeating-linear-gradient(to bottom, transparent 0 2px, rgba(0, 0, 0, .18) 2px 3px);
    background-size: auto, auto;
  }
  .brand {
    display: flex; flex-direction: column; align-items: center; gap: .55rem;
    font-family: VT323, 'IBM Plex Mono', monospace; font-weight: 400; font-size: 2.9rem; line-height: 1;
    letter-spacing: .38em; text-indent: .38em; color: var(--foreground); text-transform: uppercase;
    text-shadow: 0 0 12px rgba(212, 33, 61, .55);
  }
  .brand .logo { width: 76px; height: 76px; margin-bottom: .35rem; filter: drop-shadow(0 0 16px rgba(212, 33, 61, .5)); }
  .brand .tagline { font-size: 1.05rem; letter-spacing: .28em; text-indent: .28em; text-transform: none; color: var(--jarvo-red-hi); }
  .card {
    background: #151A26; border: 2px solid var(--midground);
    box-shadow: 0 0 24px -6px rgba(212, 33, 61, .6), inset 0 0 0 1px rgba(242, 241, 232, .04), 0 24px 60px -20px rgba(0, 0, 0, .7);
  }
  h1 { font-family: VT323, 'IBM Plex Mono', monospace; font-weight: 400; font-size: 2.5rem; letter-spacing: .06em; text-transform: none; line-height: 1.1; }
  h1::after { content: "▌"; color: var(--midground); margin-left: .12em; animation: jarvo-blink 1.06s steps(1) infinite; }
  @keyframes jarvo-blink { 0%, 49% { opacity: 1 } 50%, 100% { opacity: 0 } }
  .subtitle { font-size: .9rem; }
  .form-title, .field-label { font-family: 'IBM Plex Mono', monospace; letter-spacing: .14em; }
  .field-input { font-family: 'IBM Plex Mono', monospace; background: #0B0E15; }
  .field-input:focus-visible { border-color: var(--midground); box-shadow: 0 0 0 1px var(--midground), 0 0 12px rgba(212, 33, 61, .45); }
  .provider-btn {
    background: var(--midground); color: var(--foreground); font-family: VT323, 'IBM Plex Mono', monospace; font-weight: 400;
    font-size: 1.55rem; letter-spacing: .22em; line-height: 1; padding: .8rem 1rem;
    box-shadow: 0 0 16px -2px rgba(212, 33, 61, .7), inset 1px 1px 0 rgba(255, 255, 255, .25), inset -1px -1px 0 rgba(0, 0, 0, .4);
  }
  .provider-btn:hover { filter: none; background: var(--jarvo-red-hi); }
  .provider-btn:active { filter: none; background: var(--foreground); color: var(--background-base); }
  .provider-btn:focus-visible { outline-color: var(--foreground); }
  .form-error { color: var(--jarvo-red-hi); }
  footer { font-family: 'IBM Plex Mono', monospace; color: color-mix(in srgb, var(--foreground) 50%, transparent); }
  ::selection { background: var(--midground); color: var(--foreground); }
  @media (prefers-reduced-motion: reduce) { h1::after { animation: none; } }
"""


def login_fonts_css(brand: Path) -> str:
    """@font-face z fosfor.css, z adresami /fonts/… (publiczne; pliki pluginu HQ są za logowaniem)."""
    css = (brand / "fonts" / "fosfor.css").read_text(encoding="utf-8")
    css = re.sub(r"/\*.*?\*/", "", css, flags=re.S)
    return re.sub(r"url\(([\w.-]+\.woff2)\)", r"url('/fonts/\1')", css).strip()


KROJE_LOGOWANIA = ("Instrument Serif", "Inter", "JetBrains Mono", "Caveat")


def kroje_dir(brand: Path) -> Path:
    """Kroje strony logowania: z katalogu obok brandingu albo w repo z hq/web/fonts/kroje."""
    return brand / "kroje" if (brand / "kroje").is_dir() else brand.parent / "hq" / "web" / "fonts" / "kroje"


def logowanie_fonts_css(brand: Path) -> tuple[str, list[Path]]:
    """@font-face krojów strony tytułowej z kroje.css, z adresami /fonts/… (publiczne, jak fonty Fosforu)."""
    src = kroje_dir(brand)
    css, pliki = [], []
    for linia in (src / "kroje.css").read_text(encoding="utf-8").splitlines():
        m = re.search(r'font-family: "([^"]+)";.*?url\(([\w.-]+\.woff2)\)', linia)
        if m and m.group(1) in KROJE_LOGOWANIA:
            css.append(linia.replace(f"url({m.group(2)})", f"url('/fonts/{m.group(2)}')"))
            pliki.append(src / m.group(2))
    if {re.search(r'"([^"]+)"', c).group(1) for c in css} != set(KROJE_LOGOWANIA):
        stop(f"strona logowania: brak któregoś z krojów {KROJE_LOGOWANIA} w {src / 'kroje.css'}")
    return "\n".join(css), pliki


def strona_logowania(brand: Path) -> tuple[str, str, list[Path]]:
    """(CSS, <body>) strony tytułowej logowania gotowe do szablonu str.format Hermesa (klamry podwojone,
    poza {provider_buttons} i {password_script}) i lista plików krojów do /fonts/."""
    d = brand / "logowanie"
    fonts, pliki = logowanie_fonts_css(brand)
    css = (d / "strona.css").read_text(encoding="utf-8").replace("@@FONTS@@", fonts)
    robot = (d / "robot.svg").read_text(encoding="utf-8").strip()
    body = (d / "strona.html").read_text(encoding="utf-8").replace("@@ROBOT@@", robot) \
        .replace("@@SKRYPT@@", "<script>\n" + (d / "strona.js").read_text(encoding="utf-8").strip() + "\n</script>")
    dwa = lambda t: t.replace("{", "{{").replace("}", "}}")
    body = dwa(body).replace("{{provider_buttons}}", "{provider_buttons}").replace("{{password_script}}", "{password_script}")
    return dwa(css), body.strip(), pliki


def patch_login(login: Path, brand: Path) -> None:
    css, body, kroje = strona_logowania(brand)
    for d in (WEB / "fonts", HERMES / "web" / "public" / "fonts"):
        if d.parent.is_dir():
            d.mkdir(exist_ok=True)
            for f in [*(brand / "fonts").glob("*.woff2"), *kroje]:
                shutil.copy(f, d / f.name)
    for pat, repl, label in LOGIN_TEXTS:
        sub_all([login], pat, repl, f"logowanie: {label}")
    text = login.read_text(encoding="utf-8")
    if "---- Jarvo: strona tytułowa logowania" in text:
        print("  · logowanie: strona tytułowa (już jest)")
        return
    # Hermes 1.0: dwa szablony w pliku. `_LOGIN_HTML_TEMPLATE` (str.format, klamry CSS podwojone) dostaje własny CSS
    # i <body> strony tytułowej (branding/logowanie); formularz i skrypt hasła Hermesa zostają ({provider_buttons},
    # {password_script}). `_NOTICE_HTML_TEMPLATE` (strony bez logowania, klamry pojedyncze) dostaje styl Fosforu.
    m = re.search(r'_LOGIN_HTML_TEMPLATE = """\\\n(.*?)\n"""\n', text, flags=re.S)
    n = re.search(r'_NOTICE_HTML_TEMPLATE = """\\\n(.*?)\n"""\n', text, flags=re.S)
    if m is None or n is None:
        stop("strona logowania: brak _LOGIN_HTML_TEMPLATE albo _NOTICE_HTML_TEMPLATE (zmień branding/patch_dashboard.py)")
    szablon, notka = m.group(1), n.group(1)
    if len(re.findall(r"<style>.*?</style>", szablon, flags=re.S)) != 1 or szablon.count("<body>") != 1 \
            or notka.count("</style>") != 1:
        stop("strona logowania: szablon Hermesa bez <style> albo <body> (zmień branding/patch_dashboard.py)")
    szablon = re.sub(r"<style>.*?</style>", lambda _m: "<style>\n" + css + "</style>", szablon, count=1, flags=re.S)
    szablon = re.sub(r"<body>.*?</body>", lambda _m: body, szablon, count=1, flags=re.S)
    if "{provider_buttons}" not in szablon or "{password_script}" not in szablon:
        stop("strona logowania: po podmianie brak {provider_buttons} albo {password_script}")
    notka = notka.replace("</style>", LOGIN_CSS.replace("@@FONTS@@", login_fonts_css(brand)) + "</style>", 1)
    text = text[:n.start(1)] + notka + text[n.end(1):]            # najpierw późniejszy szablon: pozycje wcześniejszego stoją
    text = text[:m.start(1)] + szablon + text[m.end(1):]
    login.write_text(text, encoding="utf-8", newline="\n")
    print("  ✓ logowanie: strona tytułowa i styl strony bez metod: 2")


# Klucz jednorazowy (infra/bin/jarvo-klucz): dostawca „basic” przyjmuje go zamiast hasła jeden raz. Plik ze skrótem
# klucza przenosimy atomowo przed odczytem, więc dwa równoległe wejścia tym samym kluczem nie przejdą oba.
KLUCZ_FUNKCJA = '''

def _jarvo_klucz(haslo: str) -> bool:
    """Jarvo: klucz jednorazowy z instalatora albo `jarvo open` (infra/bin/jarvo-klucz, branding/patch_dashboard.py)."""
    import re as _re
    kod = (haslo or "").strip().upper()
    if not _re.fullmatch(r"JRV(-[0-9A-HJKMNP-TV-Z]{4}){3}", kod):
        return False
    katalog = os.environ.get("JARVO_WEJSCIE_DIR")
    if not katalog:
        import sys as _sys
        if os.environ.get("HERMES_HOME"):
            dane = os.path.expanduser(os.environ["HERMES_HOME"])
        elif os.environ.get("JARVO_ROOT"):
            dane = os.path.join(os.path.expanduser(os.environ["JARVO_ROOT"]), "dane")
        elif os.name == "nt":
            baza = os.environ.get("LOCALAPPDATA") or os.path.join(
                os.environ.get("USERPROFILE") or os.path.expanduser("~"), "AppData", "Local")
            dane = os.path.join(baza, "Jarvo", "dane")
        elif _sys.platform == "darwin":
            dane = os.path.join(os.path.expanduser("~"), ".jarvo", "dane")
        else:
            baza = os.environ.get("XDG_DATA_HOME") or os.path.join(os.path.expanduser("~"), ".local", "share")
            dane = os.path.join(baza, "jarvo", "dane")
        katalog = os.path.join(dane, "jarvo", "wejscie")
    plik = os.path.join(katalog, hashlib.sha256(kod.encode()).hexdigest())
    zuzyty = plik + ".zuzyty"
    try:
        os.rename(plik, zuzyty)
    except OSError:
        return False
    try:
        with open(zuzyty, encoding="utf-8") as f:
            wygasa = int(json.load(f).get("wygasa", 0))
    except (OSError, ValueError, TypeError, AttributeError):
        wygasa = 0
    finally:
        try:
            os.unlink(zuzyty)
        except OSError:
            pass
    return wygasa > time.time()


class BasicAuthProvider('''


def patch_klucz(basic: Path) -> None:
    """Ścisła łatka: bez niej instalator otwierałby stronę z kluczem, który nie działa (budowa ma stanąć)."""
    tekst = basic.read_text(encoding="utf-8")
    if "def _jarvo_klucz(" in tekst and "if _jarvo_klucz(password)" in tekst:
        print("  · logowanie: klucz jednorazowy (już jest)")
        return
    sub_exact([basic], r"\n\nclass BasicAuthProvider\(", lambda m: KLUCZ_FUNKCJA, 1,
              "logowanie: funkcja klucza jednorazowego", gotowe=r"def _jarvo_klucz\(")
    sub_exact([basic], r"(\n(\s+)def complete_password_login\(self, \*, username: str, password: str\) -> Session:\n)",
              lambda m: (m.group(1) + f"{m.group(2)}    if _jarvo_klucz(password):   # Jarvo: klucz jednorazowy\n"
                         f"{m.group(2)}        return self._mint_session(self._username)\n"),
              1, "logowanie: klucz jednorazowy zamiast hasła", gotowe=r"if _jarvo_klucz\(password\)")


# Budzenia kanbana w sesjach panelu api_server (12.12): Hermes nie zaczyna samodzielnej tury w sesji rozmowy panelu
# (omijała wybór modelu, tabelę przebiegi, przycisk Stop, pierwszeństwo właściciela i Reactora); zamiast niego
# budzenie podejmuje panel HQ (hq/plugin/obserwator.py) jako zwykły przebieg rozmowy. Inne kanały bez zmian.
KANBAN_PANEL_FUNKCJA = '''

def _jarvo_sesja_panelu(platform: Any, sub: dict) -> bool:
    """Jarvo: subskrypcje api_server rozmów panelu obsługuje panel HQ (branding/patch_dashboard.py)."""
    import os as _os
    import sqlite3 as _sqlite3
    if str(getattr(platform, "value", platform) or "").lower() != "api_server":
        return False
    if _os.environ.get("JARVO_PANEL_BUDZENIA", "").strip().lower() in ("0", "false", "no", "off"):
        return False
    chat_id = str((sub or {}).get("chat_id") or "").strip()
    if not chat_id:
        return False
    if chat_id.startswith("jarvo_"):
        return True
    home = _os.environ.get("HERMES_HOME") or ""
    if not home:
        return False
    p = Path(home)
    dane = p.parent.parent if p.parent.name == "profiles" else p
    db = dane / "jarvo" / "state" / "rozmowy.db"
    if not db.is_file():
        return False
    try:
        conn = _sqlite3.connect(db.resolve().as_uri() + "?mode=ro", uri=True, timeout=1.0)
        try:
            row = conn.execute("SELECT 1 FROM sesje WHERE sesja_id = ? LIMIT 1", (chat_id,)).fetchone()
            return bool(row)
        finally:
            conn.close()
    except Exception:
        return False


def _adapter_for_subscription('''


def patch_kanban_budzenia(notifier: Path) -> None:
    """Ścisła łatka bramy Hermesa: budzenia kanbana sesji api_server panelu przejmuje panel HQ (nie brama)."""
    tekst = notifier.read_text(encoding="utf-8")
    if "def _jarvo_sesja_panelu(" in tekst and "if _jarvo_sesja_panelu(platform, sub):" in tekst:
        print("  · kanban: budzenia panelu przez HQ (już jest)")
        return
    sub_exact([notifier], r"\n\ndef _adapter_for_subscription\(", lambda m: KANBAN_PANEL_FUNKCJA, 1,
              "kanban: wykrywanie sesji panelu", gotowe=r"def _jarvo_sesja_panelu\(")
    sub_exact([notifier],
              r"(def _adapter_for_subscription\(runner: Any, platform: Any, sub: dict, owner_profile: Optional\[str\]\) -> Any:\n"
              r'    """[^"]*"""\n)',
              lambda m: (m.group(1) + "    if _jarvo_sesja_panelu(platform, sub):   # Jarvo: budzenie prowadzi panel HQ\n"
                         "        return None\n"),
              1, "kanban: pominięcie budzeń api_server panelu w bramie", gotowe=r"if _jarvo_sesja_panelu\(platform, sub\):")


def _argumenty(argv: list[str]) -> argparse.Namespace:
    ap = argparse.ArgumentParser(prog="patch_dashboard.py", description="Branding Jarvo w dashboardzie Hermesa.")
    ap.add_argument("brand", help="katalog brandingu (favicon, powloka.json, powloka.js, i18n/pl.json)")
    ap.add_argument("--web", metavar="DIST", help="łatany katalog dista (kopia web_dist); bez plików Pythona Hermesa")
    ap.add_argument("--natywnie", action="store_true",
                    help="instalacja natywna: także grupa „natywnie” z powloka.json (bez aktualizacji Hermesa z panelu)")
    return ap.parse_args(argv)


def main(argv: list[str]) -> int:
    global HERMES, WEB
    a = _argumenty(argv)
    brand = Path(a.brand)
    if a.web:
        HERMES, WEB = None, Path(a.web)               # tylko dist: checkout Hermesa zostaje bez zmian
        if not (WEB / "index.html").is_file():
            print(f"Nie ma {WEB / 'index.html'} (zbuduj front dashboardu)", file=sys.stderr)
            return 1
    elif HERMES is None or WEB is None:
        print("Wymagany argument --web <dist> albo zmienna JARVO_HERMES_DIR=<katalog>.", file=sys.stderr)
        return 1
    for d in (WEB, HERMES / "web" / "public") if HERMES is not None else (WEB,):
        if d.is_dir():
            for name in ("favicon.ico", "favicon.svg"):
                shutil.copy(brand / name, d / name)
    assets = sorted((WEB / "assets").glob("*.js"))
    index = [WEB / "index.html"]
    print("Branding Jarvo w dashboardzie:" + (" (instalacja natywna)" if a.natywnie else ""))
    if not sub_all(index, r"<title>[^<]*</title>", "<title>Jarvo</title>", "tytuł karty"):
        print("Nie znaleziono <title> w index.html", file=sys.stderr)
        return 1
    sub_all(index, r'<link rel="icon"[^>]*>', '<link rel="icon" href="/favicon.ico" />', "favicon")
    # logo w menu: dwie linie "Hermes" / "Agent" → jedno słowo "Jarvo"
    sub_all(assets, r"children:\[`Hermes`,(\(0,[\w$]+\.jsx\)\(`br`,\{\}\)),`Agent`\]",
            r"children:[`Jarvo`]", "logo w menu")
    # powłoka /jarvo: zakładka Jarvo w głównym menu nad CHAT (nie w sekcji „Plugins”), przekierowania, index.html;
    # natywnie bez przycisku „Update Hermes” i bez sprawdzania aktualizacji (H16)
    patch_powloka(assets, index[0], brand, natywnie=a.natywnie)
    sub_all(assets, r"brand:`Hermes Agent`,brandShort:`HA`", "brand:`Jarvo`,brandShort:`J`", "nazwa marki (i18n)")
    sub_all(assets, r"label:`Hermes Teal", "label:`Jarvo Teal", "etykiety motywów")
    # stopka menu: marka Jarvo i silnik (Hermes Agent, MIT) zamiast nazwy firmy Nous Research (wszystkie języki)
    sub_all(assets, r"footer:\{org:`Nous Research`\}", "footer:{org:`Jarvo · Hermes Agent`}", "stopka menu")
    add_polish(assets, index[0], brand / "i18n" / "pl.json")
    patch_sessions(assets)
    patch_lekki(index[0])
    if HERMES is None:                                # --web: bez plików Pythona (S12)
        bust_cache(WEB / "assets", WEB / "index.html")
        return 0
    themes = HERMES / "hermes_cli" / "web_server_dashboard.py"
    if themes.is_file():
        sub_all([themes], r'"label": "Hermes Teal', '"label": "Jarvo Teal', "etykiety motywów (serwer)")
        # motywy użytkownika przekazują kolory terminala czatu (dashboard je obsługuje, serwer je gubił)
        if '"terminalBackground": data.get' not in themes.read_text(encoding="utf-8"):
            sub_all([themes], r'(\n(\s+)"layoutVariant": layout_variant,\n)',
                    r'\1\2"terminalBackground": data.get("terminalBackground") if _nonempty_str(data.get("terminalBackground")) else None,\n'
                    r'\2"terminalForeground": data.get("terminalForeground") if _nonempty_str(data.get("terminalForeground")) else None,\n',
                    "kolory terminala w motywach")
    login = HERMES / "hermes_cli" / "dashboard_auth" / "login_page.py"
    if login.is_file():
        sub_all([login], r"the Hermes Agent dashboard", "Jarvo", "strona logowania (opis)")
        sub_all([login], r" — Hermes Agent<", " — Jarvo<", "strona logowania (tytuł)")
        patch_login(login, brand)
        basic = HERMES / "plugins" / "dashboard_auth" / "basic" / "__init__.py"
        if not basic.is_file():
            stop(f"brak dostawcy logowania {basic} (klucz jednorazowy)")
        patch_klucz(basic)
    notifier = HERMES / "gateway" / "kanban_watchers_notifier.py"
    if notifier.is_file():
        patch_kanban_budzenia(notifier)
    bust_cache(WEB / "assets", WEB / "index.html")
    return 0


def wyjscie_utf8() -> None:
    """Windows: stdout i stderr w UTF-8 (potok dostaje tam stronę kodową ANSI, w której nie ma „✓” i „✗”);
    na Linuksie i macOS wyjście już jest w UTF-8."""
    if os.name == "nt":
        for strumien in (sys.stdout, sys.stderr):
            if hasattr(strumien, "reconfigure"):
                strumien.reconfigure(encoding="utf-8", errors=strumien.errors)


if __name__ == "__main__":
    wyjscie_utf8()
    sys.exit(main(sys.argv[1:]))
