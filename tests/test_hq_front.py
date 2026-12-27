"""Aplikacja Jarvo, etapy 3a i 3b (docs/HQ.md „Aplikacja”): testy node czystych modułów (tests/js/hq_front.test.cjs),
jednoznaczne nazwy w pakiecie, teksty PL/EN (te same klucze, użyte klucze istnieją, neutralne szablony z agentem),
kontrast tokenów obu motywów, klasy j-* mają style, brak innerHTML i składnia sklejonego pakietu."""
import ast
import json
import os
import re
import shutil
import subprocess
from pathlib import Path

import pytest

from conftest import load_script

REPO = Path(__file__).resolve().parents[1]
SRC = REPO / "hq" / "web" / "src"
CSS = (REPO / "hq" / "web" / "style.css").read_text(encoding="utf-8")
NODE = shutil.which("node")

# pliki aplikacji; edytor i pakiety na żądanie zostają w 00–89
APLIKACJA = ("02-sklep.js", "03-trasa.js", "04-i18n.js", "05-skroty.js", "06-tokeny.js", "07-sciezki.js", "11-strumien.js", "12-wzmianki.js",
             "13-markdown.js", "14-czas.js", "15-os.js", "16-akcje.js", "17-aplikacje-pamiec.js", "18-kroki-modelu.js", "20-ui.js", "21-ikony.js", "30-pasek.js", "31-watek.js",
             "32-wiadomosc.js", "33-komendy.js", "33-kompozytor.js", "34-pliki.js", "34-plik-podglad.js", "38-start.js", "62-ustawienia.js", "90-app.js", "22-figurka.js",
             "23-robot.js", "36-glos.js", "37-budynek.js", "37-budynek-pokaz.js", "37-budynek-postac.js", "37-budynek-rekwizyty.js", "37-poznajmy.js", "64-raporty.js", "64-brief.js", "65-os-floty.js", "65-os-teraz.js", "66-aplikacje.js")


def _tekst(nazwa: str) -> str:
    return (SRC / nazwa).read_text(encoding="utf-8")


@pytest.mark.skipif(not NODE, reason="brak node")
def test_moduly_czyste_w_node():
    r = subprocess.run([NODE, str(REPO / "tests" / "js" / "hq_front.test.cjs")], capture_output=True, text=True,
                       timeout=60, env={**os.environ, "TZ": "Europe/Warsaw"})
    assert r.returncode == 0, r.stderr + r.stdout
    assert r.stdout.startswith("ok ")


def test_bramka_klikniec_osobno_dla_telefonu_i_komputera():
    klik = load_script("tests/live/klik_panelu.py", "jarvo_test_klik_panelu")
    wynik = {"ekrany": [], "kontrolki": []}
    assert klik.bramka(wynik)
    for tryb in ("pc", "tel"):
        wynik["ekrany"].append(dict(tryb=tryb, ekran="kalendarz", kontrolki=20, bledy=[]))
        wynik["kontrolki"].extend(dict(tryb=tryb, ekran="kalendarz", nazwa=str(i), stan="ok", bledy=[],
                                       przycisk=True, ms=100, w=44, h=44) for i in range(20))
    tel = wynik["kontrolki"][-1]
    tel["ms"] = 101
    assert not klik.bramka(wynik)  # 19/20 w budżecie
    wynik["kontrolki"][-2]["ms"] = 101
    assert klik.bramka(wynik) == ["tel: p95 101 ms > 100 ms"]
    tel["ms"] = 20
    tel["w"] = 17
    assert any("44 px" in p for p in klik.bramka(wynik))
    tel["w"] = 44
    tel["h"] = 43.984375
    assert any("44 px" in p for p in klik.bramka(wynik))
    tel["h"] = 43.999996185302734
    assert not klik.bramka(wynik)
    tel["bledy"].append("HTTP 502")
    assert klik.bramka(wynik) == ["tel: liczba błędów: 1"]
    tel["bledy"].clear()
    wynik["poza_zakresem"] = ["pc: brak rozmów z podagentami"]
    assert not klik.bramka(wynik)
    wynik["ekrany"].append(dict(tryb="tel", ekran="podagenci", brak="timeout", bledy=[]))
    assert any("podagenci" in p for p in klik.bramka(wynik))
    wynik["ekrany"][-1]["ekran"] = "edytor:0"
    assert any("edytor:0" in p for p in klik.bramka(wynik))
    wynik["ekrany"].pop()
    wynik["kontrolki"][-2]["ms"] = 100
    tel.update(stan="brak kliknięcia", ms=None)
    assert klik.bramka(wynik) == ["tel: kalendarz 19: brak kliknięcia"]
    tel.update(przycisk=False, odznaczanie=False)
    assert not klik.bramka(wynik)
    tel["odznaczanie"] = True
    assert klik.bramka(wynik) == ["tel: kalendarz 19: brak kliknięcia"]
    tel.update(stan="bez zmiany", przycisk=True)
    assert klik.bramka(wynik) == ["tel: kalendarz 19: bez zmiany"]
    tel["stan"] = "ok"
    for k in wynik["kontrolki"][-9:]:
        k["ms"] = None
    assert klik.bramka(wynik) == ["tel: tylko 11/20 czasów"]


def test_bez_innerhtml():
    for f in APLIKACJA + ("10-api.js",):
        t = _tekst(f)
        assert "innerHTML" not in t and "dangerouslySetInnerHTML" not in t and "outerHTML" not in t, f


def test_szablony_z_agentem_bez_odmiany():
    """Nazwy agenta nie odmieniamy: {agent} nie stoi po przyimku ani przed czasownikiem w czasie przeszłym."""
    pl = re.findall(r'"([a-z0-9_.-]+)":\s*"((?:[^"\\]|\\.)*)"', _tekst("04-i18n.js").split("\n  en: {", 1)[0])
    for k, v in pl:
        if "{agent}" not in v:
            continue
        assert not re.search(r"(?i)\b(do|dla|od|u|z|ze|przez|o|na|w|we|ku|przy)\s+\{agent\}", v), k
        assert not re.search(r"\{agent\}\s+\w+(ł|ła|ło|li|ły)\b", v), k
        # zdanie nie zaczyna się od nazwy agenta z małą literą dalej („{agent} pracuje”): nazwa bywa pusta albo
        # długa, a tekst wygląda wtedy jak urwany; zaczynamy od rzeczy („Pracuje: {agent}”, „Praca · {agent}”)
        assert not re.match(r"\{agent\} [a-ząćęłńóśźż]", v), k


def _bloki_motywow():
    def blok(selektor):
        i = CSS.index(selektor)
        j = CSS.index("{", i)
        return dict(re.findall(r"--j-([\w-]+):\s*([^;]+);", CSS[j:CSS.index("}", j)]))
    return {"ciemny": blok('.jarvo-app, .jarvo-app[data-motyw="ciemny"] {'), "jasny": blok('.jarvo-app[data-motyw="jasny"] {')}


def _rgba(v):
    v = v.strip()
    if v.startswith("#"):
        h = v[1:]
        h = "".join(c * 2 for c in h) if len(h) == 3 else h
        return tuple(int(h[i:i + 2], 16) for i in (0, 2, 4)) + (1.0,)
    cz = [x.strip() for x in re.match(r"rgba?\(([^)]*)\)", v).group(1).split(",")]
    return (float(cz[0]), float(cz[1]), float(cz[2]), float(cz[3]) if len(cz) > 3 else 1.0)


def _nad(fg, bg):
    a = fg[3]
    return tuple(fg[i] * a + bg[i] * (1 - a) for i in range(3)) + (1.0,)


def _kontrast(a, b):
    def lum(c):
        f = [(x / 255) / 12.92 if x / 255 <= 0.03928 else ((x / 255 + 0.055) / 1.055) ** 2.4 for x in c[:3]]
        return 0.2126 * f[0] + 0.7152 * f[1] + 0.0722 * f[2]
    la, lb = lum(a), lum(b)
    return (max(la, lb) + 0.05) / (min(la, lb) + 0.05)


def test_tokeny_oba_motywy_te_same_nazwy():
    b = _bloki_motywow()
    assert set(b["ciemny"]) == set(b["jasny"]) and len(b["jasny"]) >= 30


# (kolor, tło, tło pod półprzezroczystym tłem, próg): tekst ≥ 4.5, kropki stanu, krawędzie i fokus ≥ 3
PARY = [(fg, bg, "tlo-pasek" if bg in ("tlo-hover", "tlo-aktywne") else "tlo", 4.5)
        for fg in ("tekst", "tekst-2", "tekst-3")
        for bg in ("tlo", "tlo-pasek", "tlo-karta", "tlo-2", "tlo-pop", "tlo-hover", "tlo-aktywne")] + [
    ("tekst", "tlo-aktywne", "tlo-pop", 4.5), ("tekst-2", "tlo-aktywne", "tlo-pop", 4.5),
    ("papier-tekst", "papier", "tlo", 4.5), ("akcent-na", "akcent", "tlo", 4.5), ("akcent-na", "akcent-hover", "tlo", 4.5),
    ("mocny-na", "mocny", "tlo", 4.5), ("blad", "tlo", "tlo", 4.5), ("blad", "tlo-karta", "tlo", 4.5),
    ("blad", "tlo-pop", "tlo", 4.5), ("blad", "blad-tlo", "tlo", 4.5), ("uwaga", "tlo", "tlo", 4.5),
    ("uwaga", "uwaga-tlo", "tlo", 4.5), ("tekst", "uwaga-tlo", "tlo", 4.5),
    ("ok", "tlo-pasek", "tlo", 3), ("uwaga", "tlo-pasek", "tlo", 3), ("krawedz", "tlo-karta", "tlo", 3),
    ("krawedz", "tlo-pasek", "tlo", 3)] + [("fokus", bg, "tlo", 3) for bg in ("tlo", "tlo-pasek", "tlo-karta", "tlo-pop")] + [
    # TARS: treść ciągła, link i kod, czerwień pracy na każdym poziomie tła; metadane na module aktywnym i we wnęce;
    # czarne (albo białe) pismo na bursztynowym liczniku, czerwonym „Zatrzymaj” i odznace błędu
    (fg, bg, "tlo", 4.5) for fg in ("tresc", "link", "praca") for bg in ("tlo", "tlo-pasek", "tlo-karta", "tlo-2", "tlo-3", "tlo-pop", "wneka")] + [
    ("tekst-3", "tlo-3", "tlo", 4.5), ("tekst-3", "wneka", "tlo", 4.5), ("tekst-2", "tlo-3", "tlo", 4.5), ("link", "link-tlo", "tlo-karta", 4.5),
    ("uwaga", "tlo-karta", "tlo", 4.5), ("uwaga", "tlo-3", "tlo", 4.5), ("akcent-na", "uwaga", "tlo", 4.5), ("akcent-na", "blad", "tlo", 4.5),
    ("akcent-na", "praca", "tlo", 4.5)]


@pytest.mark.parametrize("motyw", ["ciemny", "jasny"])
def test_kontrast_tokenow(motyw):
    t = _bloki_motywow()[motyw]

    def kolor(nazwa, pod="tlo"):
        c = _rgba(t[nazwa])
        return _nad(c, kolor(pod)) if c[3] < 1 else c

    zle = []
    for fg, bg, pod, prog in PARY:
        k = _kontrast(kolor(fg), kolor(bg, pod))
        if k < prog:
            zle.append(f"{fg} na {bg}: {k:.2f} < {prog}")
    assert not zle, zle


def test_klasy_aplikacji_maja_style():
    zdefiniowane = set(re.findall(r"\.(j-[a-z0-9-]+)", CSS))
    uzyte = set()
    for f in APLIKACJA:
        for napis in re.findall(r"\"([^\"\n]*)\"|`([^`]*)`", _tekst(f)):
            for s in napis:
                uzyte |= {k for k in re.findall(r"(?<![\w-])(j-[a-z0-9]+(?:-[a-z0-9]+)*)(?![\w$-])", s)}
    # bez własnego stylu: wariant domyślny przycisku, znak w awatarze, sekcja grupy listy (styl ma nagłówek)
    bez_stylu = {"j-btn-zwykly", "j-awatar-z", "j-grupa"}
    braki = sorted(uzyte - zdefiniowane - bez_stylu)
    assert not braki, braki
    assert {"j-uklad", "j-pasek", "j-glowna", "j-ust", "j-sr"} <= uzyte


def test_przewijane_pola_bez_kontekstu_nakladania():
    """Menu i podpowiedzi to `position: fixed` w środku rozmowy i listy: mask, filter, transform, contain albo
    will-change na ich przodku przycina je albo chowa pod kompozytorem (menu karty pliku nad kompozytorem znikało)."""
    import re
    for klasa in (".j-watek-s", ".j-watek", ".j-os", ".j-lista", ".j-pasek-l", ".j-pasek-s"):
        for m in re.finditer(r"(?m)^([^{}@/]*)\{([^}]*)\}", CSS):
            sel = [s.strip() for s in m.group(1).split(",")]
            if klasa in sel:
                zle = re.findall(r"(?:^|;)\s*(mask(?:-image)?|-webkit-mask-image|filter|transform|contain|will-change)\s*:", m.group(2))
                assert not zle, f"{klasa}: {zle}"


def test_awatar_zawsze_pozycjonowany():
    """Figurka w awatarze to `position: absolute; inset: 0`: awatar ze `static` (np. w regule telefonu) oddaje ją
    najbliższemu przodkowi z pozycją i figurka wypełnia cały dymek wiadomości."""
    import re
    for m in re.finditer(r"([^{}]*)\{([^}]*)\}", CSS):
        if any(s.strip().endswith(".j-awatar") for s in m.group(1).split(",")):
            assert not re.search(r"position\s*:\s*static", m.group(2)), m.group(1).strip()


def test_css_aplikacji_w_przestrzeni_jarvo_app():
    sekcja = re.sub(r"/\*.*?\*/", "", CSS.split("Aplikacja Jarvo (wersja 2", 1)[1].split("*/", 1)[1], flags=re.S)
    assert "prefers-reduced-motion" in sekcja and "@container app (max-width: 1023px)" in sekcja
    assert "@container app (max-width: 639px)" in sekcja
    for sel in re.findall(r"(?m)^([^\s@}/][^{]*)\{", sekcja):
        for s in re.split(r",(?![^()]*\))", sel):      # przecinki poza nawiasami (:is(a, b))
            s = s.strip()
            assert s.startswith((".j-", ".jarvo-app", "html[data-jarvo-app]", "from", "to", "@")) or s == "", s
    # motyw dashboardu (Fosfor) nie sięga do aplikacji: linie skanowania, poświata, kanciaste przyciski, fosforowe ramki
    for wzor in ("html[data-jarvo-app] body::after", ".jarvo-app { text-shadow: none; }",
                 ".jarvo-app :is(button, input, select, textarea) { border-radius: var(--j-r, 0) !important; }",
                 ".jarvo-app :focus-visible { outline: 2px solid var(--j-fokus) !important;"):
        assert wzor in sekcja, wzor


# ---------------------------------------------------------------- panel bez logowania (docs/NATYWNIE.md W11, I11)

def _wycinek(plik: str, od: str, do: str) -> str:
    t = _tekst(plik)
    i = t.index(od)
    return t[i:t.index(do, i)]


ZRODLO_FETCH = r"""
const vm = require("vm"), fs = require("fs");
const kod = fs.readFileSync(process.argv[2], "utf8");
const czekaj = (ms) => new Promise((ok) => setTimeout(ok, ms));
// otwarty: odpowiedź po ostatnim kawałku nie kończy się sama, tylko jak w prawdziwym fetch przerwaniem (AbortError
// w read()); bez tego „zamknięty” ścigał się z końcem strumienia (Linux: trzy kawałki po 1 ms przed close() po 5 ms)
function strumien(kawalki, { otwarty = false, signal = null } = {}) {
  const enc = new TextEncoder();
  return new ReadableStream({ async pull(c) {
    if (!kawalki.length) {
      if (!otwarty) { c.close(); return; }
      if (!signal.aborted) await new Promise((ok) => signal.addEventListener("abort", ok, { once: true }));
      c.error(new DOMException("przerwane", "AbortError"));
      return;
    }
    await czekaj(1);
    c.enqueue(enc.encode(kawalki.shift())); } });
}
async function przypadek(odp, { zamknij = false } = {}) {
  const zapytania = [], zdarzenia = [], bledy = [];
  const ctx = { TextDecoder, AbortController, console,
    authHeaders: (h) => Object.assign({ "X-Jarvo-Request": "1", "X-Hermes-Session-Token": "tok" }, h || {}),
    fetch: async (url, init) => { zapytania.push({ url, init: { ...init, signal: !!init.signal } });
      if (odp === "siec") throw new TypeError("Failed to fetch");
      return { ok: odp.status === 200, status: odp.status,
        body: strumien([...(odp.kawalki || [])], { otwarty: !!odp.otwarty, signal: init.signal }) }; } };
  vm.runInNewContext(kod + "\nthis.ZrodloFetch = ZrodloFetch;", ctx);
  const z = new ctx.ZrodloFetch("/api/plugins/jarvo-hq/strumien?klient=k&watki=");
  for (const typ of ["hello", "watek.wpis", "message"]) z.addEventListener(typ, (e) => zdarzenia.push([e.type, e.data, e.lastEventId]));
  z.onerror = () => bledy.push(z.readyState);
  if (zamknij) { await czekaj(5); z.close(); }
  // koniec strumienia zamiast stałych 80 ms: setTimeout(1) na Windows trwa do ~16 ms, więc trzy kawałki nie zdążały
  // (2.12 CI: stan 1, a onerror doszedł już po zwróceniu wyniku); potem chwila na ewentualny drugi onerror
  for (let t = 0; t < 300 && z.readyState !== 2; t++) await czekaj(10);
  await czekaj(30);
  return { zapytania, zdarzenia, bledy, stan: z.readyState };
}
(async () => {
  const wynik = {
    sse: await przypadek({ status: 200, kawalki: ["event: hello\ndata: {\"a\":1}\n", "\n: komentarz\nid: e1.5\r\nevent: watek.wpis\r\ndata: {\"x\"",
      ":2}\r\n\r\n", "data: linia1\ndata:linia2\n\nretry: 10\n\n"] }),
    nieupowazniony: await przypadek({ status: 401 }),
    siec: await przypadek("siec"),
    zamkniety: await przypadek({ status: 200, otwarty: true, kawalki: ["data: a\n\n", "data: b\n\n", "data: c\n\n"] },
      { zamknij: true }),
  };
  console.log(JSON.stringify(wynik));
})();
"""


@pytest.mark.skipif(not NODE, reason="brak node")
def test_strumien_przez_fetch_z_tokenem(tmp_path):
    """W11: bez logowania EventSource nie wyśle nagłówka z tokenem sesji, więc lider czyta SSE przez fetch: nagłówki
    panelu (token, X-Jarvo-Request), Accept text/event-stream, parser ramek („event:”, „data:” w kilku wierszach,
    „id:” zostaje dla następnych, komentarze i „retry:” pominięte, CRLF), status ≠ 200, sieć i koniec odpowiedzi =
    readyState 2 i jedno onerror; close() nie zgłasza błędu."""
    h = tmp_path / "zrodlo.cjs"
    h.write_text(ZRODLO_FETCH, encoding="utf-8")
    klasa = tmp_path / "klasa.js"
    klasa.write_text(_wycinek("11-strumien.js", "class ZrodloFetch", "const Strumien = "), encoding="utf-8")
    r = subprocess.run([NODE, str(h), str(klasa)], capture_output=True, text=True, timeout=60)
    assert r.returncode == 0, r.stderr
    w = __import__("json").loads(r.stdout)
    sse = w["sse"]
    assert sse["zdarzenia"] == [["hello", '{"a":1}', ""], ["watek.wpis", '{"x":2}', "e1.5"],
                                ["message", "linia1\nlinia2", "e1.5"]]
    assert sse["bledy"] == [2] and sse["stan"] == 2
    init = sse["zapytania"][0]["init"]
    assert init["headers"]["X-Hermes-Session-Token"] == "tok" and init["headers"]["Accept"] == "text/event-stream"
    assert init["credentials"] == "include" and init["cache"] == "no-store" and init["signal"]
    assert w["nieupowazniony"]["bledy"] == [2]
    assert not w["nieupowazniony"]["zdarzenia"]
    assert w["siec"]["bledy"] == [2] and w["siec"]["stan"] == 2
    assert w["zamkniety"]["bledy"] == [] and w["zamkniety"]["stan"] == 2


LOGOWANIE = r"""
const vm = require("vm"), fs = require("fs");
const kod = fs.readFileSync(process.argv[2], "utf8");
function przypadek(auth, schowek) {
  const ruchy = [], zapamietane = [];
  const pamiec = new Map(Object.entries(schowek || {}));
  const ctx = { Date, Number, String, window: { __HERMES_AUTH_REQUIRED__: auth },
    sessionStorage: { getItem: (k) => (pamiec.has(k) ? pamiec.get(k) : null), setItem: (k, v) => pamiec.set(k, v) },
    location: { replace: (u) => ruchy.push(["replace", u]), assign: (u) => ruchy.push(["assign", u]) },
    Trasa: { zapamietaj: () => zapamietane.push(1) }, basePath: () => "/hermes" };
  vm.runInNewContext(kod + "\nnaLogowanie(); naLogowanie();", ctx);
  return { ruchy, zapamietane: zapamietane.length, pamiec: [...pamiec.keys()] };
}
console.log(JSON.stringify({
  bez: przypadek(false),
  bez_zaraz_po: przypadek(false, { "jarvo.odswiezenie_401": String(Date.now() - 5000) }),
  bez_dawno: przypadek(false, { "jarvo.odswiezenie_401": String(Date.now() - 60000) }),
  z_logowaniem: przypadek(true),
}));
"""


@pytest.mark.skipif(not NODE, reason="brak node")
def test_401_bez_logowania_przeladowuje_strone_raz(tmp_path):
    """W11, I11: bez logowania 401 to nowy token po restarcie panelu, więc strona /jarvo wczytuje się od nowa (hash
    w sessionStorage), najwyżej raz na 20 s; z logowaniem (tryb LAN, kontener) jak dotąd strona logowania."""
    h = tmp_path / "logowanie.cjs"
    h.write_text(LOGOWANIE, encoding="utf-8")
    kod = tmp_path / "kod.js"
    kod.write_text(_wycinek("10-api.js", "const bezLogowania", "if (typeof window !== \"undefined\")"), encoding="utf-8")
    r = subprocess.run([NODE, str(h), str(kod)], capture_output=True, text=True, timeout=60)
    assert r.returncode == 0, r.stderr
    w = __import__("json").loads(r.stdout)
    assert w["bez"]["ruchy"] == [["replace", "/hermes/jarvo"]] and w["bez"]["zapamietane"] == 1
    assert w["bez_zaraz_po"]["ruchy"] == [] and w["bez_zaraz_po"]["zapamietane"] == 0     # bez pętli przeładowań
    assert w["bez_dawno"]["ruchy"] == [["replace", "/hermes/jarvo"]]
    assert w["z_logowaniem"]["ruchy"] == [["assign", "/hermes/login?next=%2Fhermes%2Fjarvo"]]


def test_komponenty_bez_hookow_po_wczesnym_returnie():
    """Hook po wczesnym `return` zmienia liczbę hooków między renderami (React #300): błąd ładowania wątku
    (`if (blad) return …` przed `useMemo` w Watek) gasił cały panel. Żaden komponent nie woła hooka po takim returnie."""
    hook = re.compile(r"^  (?:const [^=]+= |let [^=]+= )?(?:React\.)?use[A-Z]\w*\(")
    zle = []
    for plik in sorted(SRC.glob("*.js")):
        for m in re.finditer(r"^function ([A-Z]\w*)\(.*?\n}\n", plik.read_text(encoding="utf-8"), re.S | re.M):
            linie = m.group(0).splitlines()
            wczesny = False
            for i, linia in enumerate(linie[1:], 1):
                if not wczesny:
                    wczesny = bool(re.match(r"^  if \(.*\) return\b", linia) or (re.match(r"^  if \(.*\{$", linia)
                                   and i + 1 < len(linie) and re.match(r"^    return\b", linie[i + 1])))
                elif hook.match(linia):
                    zle.append(f"{plik.name}:{m.group(1)}: {linia.strip()[:60]}")
                    break
    assert not zle, zle


def _reguly_css(css: str = CSS):
    """Reguły style.css jako (nagłówek @container/@media albo "", selektory, deklaracje); bez komentarzy."""
    css = re.sub(r"/\*.*?\*/", "", css, flags=re.S)
    reguly, stos, start = [], [], 0
    for m in re.finditer(r"[{}]", css):
        if m.group() == "{":
            stos.append(css[start:m.start()].strip())
        elif stos:
            naglowek = stos.pop()
            if not naglowek.startswith("@"):
                reguly.append((stos[-1] if stos else "", [s.strip() for s in re.split(r",(?![^()]*\))", naglowek)],
                               css[start:m.start()]))
        start = m.end()
    return reguly


def _px(deklaracje: str, wlasnosc: str):
    m = re.search(rf"(?:^|;)\s*{wlasnosc}\s*:\s*(\d+(?:\.\d+)?)px", deklaracje)
    return float(m.group(1)) if m else None


def test_cele_dotyku_na_telefonie_co_najmniej_32px():
    """Audyt 1.12 (390 px): przyciski „maly” 28 px, filtry Osi 26 px, przełączniki Ustawień 28 px. Każda reguła bez
    zapytania, która daje przyciskowi (j-btn, j-chip, przełącznik, summary, „Do: ×”) wysokość poniżej 32 px, ma na telefonie
    (@container app do 1023 px) regułę z tym samym selektorem i height albo min-height ≥ 32 px."""
    reguly = _reguly_css()
    przycisk = re.compile(r"^\.j.*(\.j-btn|\.j-chip|-sw|summary|\.j-do-x)[^ >+~:]*$")     # aplikacja, bez ::before
    telefon = {}
    for ctx, sel, d in reguly:
        m = re.match(r"@container app \(max-width: (\d+)px\)", ctx)
        if m and int(m.group(1)) <= 1023:
            for s in sel:
                wys = max(filter(None, (_px(d, "height"), _px(d, "min-height"))), default=None)
                if wys is not None:
                    telefon[s] = wys
    zle = []
    for ctx, sel, d in reguly:
        wys = _px(d, "height")
        if wys is None or wys >= 32:
            continue
        for s in sel:
            if przycisk.search(s) and telefon.get(s, 0) < 32:
                zle.append(f"{s}: {wys:g}px, telefon {telefon.get(s)}")
    assert not zle, zle


def test_nagrania_jarva_mowia_dokladnie_tekst_z_ekranu():
    """Każda stała kwestia ma nagranie w obu językach, a skrypt nagrań ma ten sam tekst co SLOWNIK (bez [gry aktorskiej])."""
    zrodlo = _tekst("37-poznajmy.js")
    glos = REPO / "hq" / "web" / "glos"
    skrypt = ast.parse((glos / "narzedzia" / "nagraj_jarvo.py").read_text(encoding="utf-8"))
    kwestie = next(ast.literal_eval(w.value) for w in skrypt.body if isinstance(w, ast.Assign) and w.targets[0].id == "K")
    teksty = re.findall(r'"mowa\.(\w+)": ("(?:[^"\\]|\\.)*")', zrodlo)
    ekran = {j: {k: json.loads(t) for k, t in teksty[i * len(kwestie):(i + 1) * len(kwestie)]} for i, j in enumerate(("pl", "en"))}
    for i, jezyk in enumerate(("pl", "en")):
        mowione = {k: re.sub(r"\s+", " ", re.sub(r"\[[^\]]*\]", "", t[i])).strip() for k, t in kwestie.items()}
        assert mowione == ekran[jezyk]
        assert {p.stem for p in (glos / jezyk).glob("*.mp3")} == set(kwestie)
