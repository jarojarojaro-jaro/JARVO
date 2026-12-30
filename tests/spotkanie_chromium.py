"""Pierwsze spotkanie w prawdziwym Chromium na zbudowanym panelu i prawdziwych trasach (docs/HQ.md „Pierwsze spotkanie”).

Uruchamiany osobno przez pytest: Playwright, uvicorn oraz react i react-dom 18 w NODE_MODULES, Chromium w CHROME. Nagrania
głosu pobiera z ich publicznego źródła prawdziwy instalator (jarvo/glos_spotkania.py), więc potrzebna jest sieć.
SPOTKANIE_ZRZUTY=<katalog> zapisuje obrazy ekranów. Panel działa jak na instalacji bez logowania: każde żądanie /api/ bez
klucza w nagłówku dostaje 401.
"""
import os
import re
import shutil
import socket
import threading
from pathlib import Path

import pytest
import uvicorn
from fastapi import FastAPI
from fastapi.responses import HTMLResponse, JSONResponse
from fastapi.staticfiles import StaticFiles
from playwright.sync_api import expect, sync_playwright

import hqbuild
import test_spotkanie as TS
from conftest import REPO

A, P = TS.A, TS.P
KLUCZ = "klucz-testu"
STRONA = """<!doctype html><html><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover, interactive-widget=resizes-content">
<link rel="icon" href="data:,"><style>html,body,#app{margin:0;height:100%}</style></head><body><div id="app"></div>
<script src="/node/react/umd/react.production.min.js"></script><script src="/node/react-dom/umd/react-dom.production.min.js"></script>
<script>
window.__HERMES_SESSION_TOKEN__ = "KLUCZ"; window.__HERMES_AUTH_REQUIRED__ = false;
const Jezyk = React.createContext(null);
window.__HERMES_PLUGIN_SDK__ = { React, hooks: React, useI18n: () => React.useContext(Jezyk),
  fetchJSON: (u, o = {}) => fetch(u, { ...o, headers: { ...(o.headers || {}), "X-Hermes-Session-Token": "KLUCZ" } }).then((r) => r.json()) };
window.__HERMES_PLUGINS__ = { register: (_n, Strona) => {
  const Powloka = () => {
    const [locale, ustaw] = React.useState(localStorage.getItem("hermes-locale") || "en");
    const setLocale = (l) => { localStorage.setItem("hermes-locale", l); ustaw(l); };
    return React.createElement(Jezyk.Provider, { value: { locale, setLocale } }, React.createElement(Strona));
  };
  ReactDOM.createRoot(document.getElementById("app")).render(React.createElement(Powloka));
} };
</script><script src="/dashboard-plugins/jarvo-hq/dist/index.js"></script></body></html>""".replace("KLUCZ", KLUCZ)
# zagrane dźwięki: długość bufora przy każdym starcie źródła
PODSLUCH = """window.zagrane = [];
const start = AudioBufferSourceNode.prototype.start;
AudioBufferSourceNode.prototype.start = function (...a) { if (this.buffer) window.zagrane.push(this.buffer.duration); return start.apply(this, a); };"""


@pytest.fixture(scope="module")
def panel_zbudowany(tmp_path_factory):
    return hqbuild.build_plugin(tmp_path_factory.mktemp("panel") / "jarvo-hq")


@pytest.fixture(scope="module")
def nagrania(tmp_path_factory):
    u = TS.sciezki.uklad({"JARVO_ROOT": str(tmp_path_factory.mktemp("glos"))})
    logi = []
    assert TS.glos_spotkania.zainstaluj(u, logi.append) is True, logi
    assert logi == ["głos spotkania: pobrany (28 nagrań)"]
    return TS.glos_spotkania.katalog(u)


class Panel:
    def __init__(self, tmp, dash):
        self.swiat = s = TS.Swiat(tmp)
        s.got.user_md.unlink()
        (s.home / "profiles" / "jarvo" / "config.yaml").write_text("model:\n  provider: openrouter\n  default: x\n", encoding="utf-8")
        # klucz z głównego .env trafia do profilu Jarva (na instalacji robi to share_keys)
        s.mozg["rozdaj"] = lambda h, _z: (h / "profiles" / "jarvo" / ".env").open("a").write("\n" + (h / ".env").read_text())
        self.zadania: list[tuple[int, str]] = []
        self.zepsuj_zapis = False
        app = FastAPI()

        @app.middleware("http")
        async def straz(request, dalej):
            if not request.url.path.startswith("/api/"):
                return await dalej(request)
            if request.headers.get("x-hermes-session-token") != KLUCZ:
                self.zadania.append((401, request.url.path))
                return JSONResponse({"detail": "Unauthorized"}, status_code=401)
            if self.zepsuj_zapis and request.method == "POST" and request.url.path.endswith("/app/poznanie"):
                return JSONResponse({"blad": {"kod": "dysk"}}, status_code=500)
            odp = await dalej(request)
            self.zadania.append((odp.status_code, request.url.path.removeprefix(P)))
            return odp
        for zrodlo in (s.ka.app, s.k.app):
            app.router.routes.extend(r for r in zrodlo.router.routes if not getattr(r, "path", "").startswith(("/docs", "/openapi", "/redoc")))
        app.mount("/node", StaticFiles(directory=os.environ["NODE_MODULES"]))
        app.mount("/dashboard-plugins/jarvo-hq/dist", StaticFiles(directory=dash / "dist"))

        @app.get("/jarvo")
        def strona():
            return HTMLResponse(STRONA)
        self.gniazdo = socket.socket()
        self.gniazdo.bind(("127.0.0.1", 0))
        self.gniazdo.listen()
        self.adres = f"http://127.0.0.1:{self.gniazdo.getsockname()[1]}/jarvo"
        self.serwer = uvicorn.Server(uvicorn.Config(app, log_level="critical", timeout_graceful_shutdown=1))
        self.watek = threading.Thread(target=self.serwer.run, kwargs={"sockets": [self.gniazdo]})
        self.watek.start()

    def zamknij(self):
        self.serwer.should_exit = True
        self.watek.join(timeout=8)
        self.gniazdo.close()
        self.swiat.zamknij()


@pytest.fixture
def panel(tmp_path, panel_zbudowany):
    p = Panel(tmp_path, panel_zbudowany)
    yield p
    p.zamknij()


@pytest.fixture(scope="module")
def chromium():
    with sync_playwright() as pw:
        b = pw.chromium.launch(executable_path=os.environ.get("CHROME") or shutil.which("chromium"),
                               args=["--autoplay-policy=document-user-activation-required"])
        yield b
        b.close()


class Spotkanie:
    """Jedna karta przeglądarki; `krok` czeka na ekran i sprawdza, że mieści się bez przewijania."""

    def __init__(self, chromium, panel, nazwa, *, w, h, jezyk="pl-PL", telefon=False, ruch="no-preference"):
        self.panel, self.nazwa, self.w, self.h, self.telefon = panel, nazwa, w, h, telefon
        self.ctx = chromium.new_context(viewport={"width": w, "height": h}, locale=jezyk, has_touch=telefon, is_mobile=telefon,
                                        reduced_motion=ruch)
        self.ctx.add_init_script(PODSLUCH)
        self.s = self.ctx.new_page()
        self.bledy: list[str] = []
        self.s.on("pageerror", lambda e: self.bledy.append(str(e)))
        self.s.goto(panel.adres)

    def zrzut(self, co):
        if kat := os.environ.get("SPOTKANIE_ZRZUTY"):
            Path(kat).mkdir(parents=True, exist_ok=True)
            self.s.screenshot(path=str(Path(kat) / f"{self.nazwa}-{co}.png"))

    def krok(self, k, *, zrzut=True):
        self.s.wait_for_selector(f'.j-poz[data-krok="{k}"]:not([aria-busy])', timeout=15000)
        self.s.wait_for_timeout(500)
        self.miesci(k)
        if zrzut:
            self.zrzut(k)

    def miesci(self, gdzie):
        m = self.s.evaluate("""() => { const e = document.querySelector(".j-poz").parentElement, b = document.querySelector(".j-poz-tresc .j-btn-glowny, .j-poz-tak-nie button");
          const r = b.getBoundingClientRect(), d = document.documentElement;
          return { pion: e.scrollHeight - e.clientHeight, poziom: Math.max(e.scrollWidth - e.clientWidth, d.scrollWidth - innerWidth), dol: r.bottom, gora: r.top, okno: innerHeight }; }""")
        assert m["pion"] <= 1 and m["poziom"] <= 1 and m["gora"] >= 0 and m["dol"] <= m["okno"] + 1, (self.nazwa, gdzie, m)

    def dalej(self):
        self.s.wait_for_timeout(420)                         # pierwsze chwile po zmianie ekranu celowo nie klikają
        b = self.s.locator('.j-poz-tresc button[type="submit"]')
        b.tap() if self.telefon else b.click()

    def stuknij(self, co):
        self.s.wait_for_timeout(420)
        b = self.s.locator(co).first
        b.tap() if self.telefon else b.click()

    def swiatlo(self):
        self.krok("witaj")
        assert self.s.locator(".j-poz canvas").count() >= 1
        self.stuknij("[data-swiatlo]")
        self.s.wait_for_selector('.j-poz[data-zapala="zapala"]', timeout=3000)       # Jarvo sięga do włącznika
        self.s.wait_for_timeout(700)
        self.zrzut("swiatlo-1")
        self.s.wait_for_selector('.j-poz[data-zapala="jasno"]', timeout=6000)
        self.zrzut("swiatlo-2")
        self.krok("imie")

    def zagrane(self):
        return self.s.evaluate("window.zagrane")


@pytest.mark.parametrize("jezyk,nowy", [("pl", "Nowa piekarnia"), ("en", "")])
def test_zmiana_jedynego_widocznego_celu_chroni_pozostale(chromium, panel, jezyk, nowy):
    telefon = jezyk == "en"
    sp = Spotkanie(chromium, panel, "cele-" + jezyk, w=390 if telefon else 1280, h=800,
                   jezyk=jezyk, telefon=telefon, ruch="reduce")
    s = sp.s
    sp.krok("witaj", zrzut=False)
    sp.stuknij("[data-swiatlo]")
    sp.krok("imie", zrzut=False)
    s.fill("[data-imie]", "Anna")
    sp.dalej()
    sp.krok("zajecie", zrzut=False)
    sp.stuknij('[data-wybor="nauka"]')
    sp.krok("firma", zrzut=False)
    sp.stuknij('[data-firma="nie"]')
    sp.krok("cel", zrzut=False)
    # Przy powrocie do szkicu w profilu są już trzy cele, a ekran ma jedno pole.
    user = panel.swiat.got.user_md
    cele = ["Zamówienia indywidualne", "Raport miesięczny", "Rezerwacje"]
    A.zapisz_poznanie(user, {"imie": "Anna", "cele": cele, "jezyk": jezyk}, "2026-12-29")
    s.reload()
    sp.krok("cel", zrzut=False)
    pole = s.locator("[data-cel-inny]")
    assert pole.input_value() == cele[0]
    pole.fill(nowy)
    sp.zrzut("zmiana")
    with s.expect_response(lambda r: r.request.method == "POST" and r.url.endswith("/app/poznanie")) as zapis:
        sp.stuknij(".j-poz-pomin")
    assert zapis.value.ok
    assert A.poznanie_zapisane(user)["cele"] == ([nowy] if nowy else []) + cele[1:]
    assert not sp.bledy
    sp.ctx.close()


@pytest.mark.parametrize("jezyk,komunikat", [("pl", "Opowieść zmieniła się"), ("en", "Your story changed")])
def test_opowiesc_w_drugiej_karcie_zostaje_a_szkic_czeka(chromium, panel, jezyk, komunikat):
    sp = Spotkanie(chromium, panel, "historia-" + jezyk, w=390, h=800, jezyk=jezyk, telefon=True, ruch="reduce")
    s = sp.s
    sp.krok("witaj", zrzut=False)
    sp.stuknij("[data-swiatlo]")
    sp.krok("imie", zrzut=False)
    s.fill("[data-imie]", "Anna")
    sp.dalej()
    sp.krok("zajecie", zrzut=False)
    sp.stuknij('[data-wybor="nauka"]')
    sp.krok("firma", zrzut=False)
    sp.stuknij('[data-firma="nie"]')
    sp.krok("cel", zrzut=False)
    sp.stuknij('[data-wybor="projekt"]')
    sp.krok("historia", zrzut=False)
    s.fill("[data-historia]", "Szkic Anny")
    user = panel.swiat.got.user_md
    A.zapisz_poznanie(user, {"imie": "Anna", "historia": "Nowy opis z komputera"}, "2026-12-30")
    with s.expect_response(lambda r: r.request.method == "POST" and r.url.endswith("/app/poznanie")) as zapis:
        sp.dalej()
    assert zapis.value.status == 409
    s.get_by_text(komunikat, exact=False).first.wait_for()
    assert s.locator("[data-historia]").input_value() == "Szkic Anny"
    assert A.poznanie_zapisane(user)["historia"] == "Nowy opis z komputera"
    sp.zrzut("konflikt")
    napis = "Wczytaj zapisany tekst zamiast szkicu" if jezyk == "pl" else "Replace draft with saved text"
    s.get_by_role("button", name=napis).tap()
    s.wait_for_function("document.querySelector('[data-historia]').value === 'Nowy opis z komputera'")
    assert not sp.bledy


def _do_celu(chromium, panel, nazwa, jezyk):
    sp = Spotkanie(chromium, panel, nazwa + jezyk, w=390, h=840, jezyk=jezyk, telefon=True, ruch="reduce")
    sp.krok("witaj", zrzut=False)
    sp.stuknij("[data-swiatlo]")
    sp.krok("imie", zrzut=False)
    sp.s.fill("[data-imie]", "Anna")
    sp.dalej()
    sp.krok("zajecie", zrzut=False)
    sp.stuknij('[data-wybor="nauka"]')
    sp.krok("firma", zrzut=False)
    sp.stuknij('[data-firma="nie"]')
    sp.krok("cel", zrzut=False)
    return sp


@pytest.mark.parametrize("jezyk,drugi", [("pl", "en"), ("en", "pl")])
def test_po_zapisie_tylko_oczyszczona_opowiesc_i_nowy_jezyk(chromium, panel, jezyk, drugi):
    sp = _do_celu(chromium, panel, "zapis-", jezyk)
    s = sp.s
    s.fill("[data-cel-inny]", "*Sklep*.")
    sp.dalej()
    sp.krok("historia", zrzut=False)
    znacznik = "Fikcyjny_4532"
    s.fill("[data-historia]", "Anna. My password is " + znacznik)
    sp.dalej()
    sp.krok("pokaz", zrzut=False)
    user = panel.swiat.got.user_md
    po = A.poznanie_zapisane(user)
    assert znacznik not in po["historia"] and po["cele"] == ["Sklep"]
    assert not s.evaluate("v => Object.values(localStorage).some(x => x.includes(v))", znacznik)
    sp.stuknij("[data-wroc]")
    sp.krok("historia", zrzut=False)
    assert s.input_value("[data-historia]") == po["historia"]
    sp.stuknij("[data-wroc]")
    sp.krok("cel", zrzut=False)
    s.fill("[data-cel-inny]", "Drugi lokal.")
    sp.dalej()
    sp.krok("historia", zrzut=False)
    sp.dalej()
    sp.krok("pokaz", zrzut=False)
    assert A.poznanie_zapisane(user)["cele"] == ["Drugi lokal"]
    s.reload()
    sp.krok("pokaz", zrzut=False)
    sp.dalej()
    sp.krok("mozg", zrzut=False)
    sp.stuknij("[data-jezyk]")
    s.wait_for_selector(f'[data-jezyk="{drugi}"]')
    sp.zrzut("jezyk")
    sp.stuknij("[data-pozniej]")
    s.wait_for_selector(".j-poz", state="detached")
    assert A.poznanie_zapisane(user) == {**po, "jezyk": drugi, "cele": ["Drugi lokal"]}
    assert not sp.bledy
    sp.ctx.close()


@pytest.mark.parametrize("jezyk", ["pl", "en"])
def test_klawiatura_i_rozne_zmiany_z_drugiej_karty(chromium, panel, jezyk):
    sp = _do_celu(chromium, panel, "dwie-", jezyk)
    s, user = sp.s, panel.swiat.got.user_md
    pole = s.locator("[data-cel-inny]")
    pole.fill("Sklep")
    # Wirtualna klawiatura wstawia nową linię bez keydown. Zwykła wielowierszowa wklejka nie wysyła.
    pole.press("End")
    s.keyboard.insert_text("\nNauka")
    assert pole.input_value() == "Sklep Nauka"
    pole.evaluate("el => document.execCommand('insertLineBreak')")
    sp.krok("historia", zrzut=False)
    s.fill("[data-historia]", "Roboczy opis")
    A.zapisz_poznanie(user, {"imie": "Anna", "cele": ["A", "B"], "historia": "Z drugiej karty"}, "2026-12-30")
    sp.dalej()
    przycisk = "Wczytaj zapisane cele zamiast mojego celu" if jezyk == "pl" else "Replace my goal with saved goals"
    s.get_by_role("button", name=przycisk).tap(timeout=4000)
    s.wait_for_selector(".j-poz-blad", state="detached")
    assert s.input_value("[data-historia]") == "Roboczy opis"
    sp.dalej()
    przycisk = "Wczytaj zapisany tekst zamiast szkicu" if jezyk == "pl" else "Replace draft with saved text"
    s.get_by_role("button", name=przycisk).tap(timeout=4000)
    s.wait_for_function("document.querySelector('[data-historia]').value === 'Z drugiej karty'")
    sp.dalej()
    sp.krok("pokaz", zrzut=False)
    po = A.poznanie_zapisane(user)
    assert (po["cele"], po["historia"]) == (["A", "B"], "Z drugiej karty")
    assert not sp.bledy
    sp.ctx.close()


def test_panel_bez_i18n_i_zapisu_w_przegladarce_nie_wpada_w_petle(chromium, panel, monkeypatch):
    # Wariant gospodarza bez przełącznika języka i z odmową trwałego zapisu.
    strona = STRONA.replace("useI18n: () => React.useContext(Jezyk),", "")
    strona = strona.replace("const Jezyk =", "Storage.prototype.setItem = () => { throw new DOMException('Denied'); }; const Jezyk =")
    monkeypatch.setitem(globals(), "STRONA", strona)
    with chromium.new_context(locale="en-US", reduced_motion="reduce") as ctx:
        s = ctx.new_page()
        wejscia = []

        def otworz(route):
            wejscia.append(1)
            if len(wejscia) > 1:
                route.fulfill(status=409, body="Powtórne ładowanie")
            else:
                route.continue_()

        s.route(panel.adres, otworz)
        s.goto(panel.adres)
        s.wait_for_selector('[data-jezyk="en"]', timeout=5000)
        s.locator("[data-swiatlo]").click()
        s.wait_for_selector("[data-imie]", timeout=5000)
        assert len(wejscia) == 1


def test_utrata_odczytu_profilu_pozwala_wyjsc_z_zachowanym_szkicem(chromium, panel):
    sp = _do_celu(chromium, panel, "odczyt-", "pl")
    s = sp.s
    s.fill("[data-cel-inny]", "Własny projekt")
    s.route("**/app/poznanie", lambda r: r.fulfill(status=503, json={"blad": {"kod": "odczyt_profilu"}}))
    with s.expect_response(lambda r: r.url.endswith("/app/poznanie") and r.status == 503):
        s.reload()
    sp.krok("cel", zrzut=False)
    sp.stuknij(".j-poz-pomin")
    s.wait_for_selector(".j-poz", state="detached", timeout=4000)
    assert not panel.swiat.got.user_md.exists()
    assert s.evaluate("Object.values(localStorage).some(x => x.includes('Własny projekt'))")
    assert not sp.bledy
    sp.ctx.close()


def test_utrata_odczytu_planu_nie_konczy_instalacji(chromium, panel):
    sp = _do_celu(chromium, panel, "plan-", "en")
    s = sp.s
    sp.stuknij('[data-wybor="projekt"]')
    sp.krok("historia", zrzut=False)
    sp.dalej()
    sp.krok("pokaz", zrzut=False)
    proby = []

    def plan(route):
        proby.append(1)
        if len(proby) == 2:
            route.fulfill(status=503, json={"blad": {"kod": "siec"}})
        else:
            route.fulfill(json={"mozliwy": True, "serwery": [], "instalacja": {
                "trwa": True, "procent": 17 if len(proby) == 1 else 65, "etap": "pobieranie"}})

    s.route("**/app/lokalne/plan", plan)
    sp.dalej()
    s.wait_for_selector('[data-instalacja-trwa] [aria-valuenow="17"]', timeout=5000)
    s.wait_for_selector('[data-instalacja-trwa] [aria-valuenow="65"]', timeout=5000)
    sp.zrzut("po-przerwie")
    assert not sp.bledy
    sp.ctx.close()


def test_cala_droga_po_polsku_z_nagraniami(chromium, panel, nagrania):
    shutil.copytree(nagrania, panel.swiat.nagrania)
    sp = Spotkanie(chromium, panel, "pl-1366", w=1366, h=640)
    s = sp.s
    sp.swiatlo()
    imie = (200, "/app/glos/nagrania/pl/imie")
    assert imie in panel.zadania and len(sp.zagrane()) >= 1 and sp.zagrane()[0] > 1.0      # prawdziwe nagranie, zdekodowane i puszczone
    s.fill("[data-imie]", "Ola")
    s.keyboard.press("Enter")
    sp.krok("zajecie")
    s.fill("[data-zajecie]", "piekę chleb")
    sp.dalej()
    sp.krok("firma")
    sp.stuknij('[data-firma="tak"]')
    s.wait_for_selector("[data-firma-nazwa]")
    s.fill("[data-firma-nazwa]", "Piekarnia Kometa")
    s.fill("[data-firma-linki]", "kometa.pl @kometa.chleb")
    sp.miesci("firma-nazwa")
    sp.zrzut("firma-nazwa")
    sp.dalej()
    sp.krok("cel")
    sp.stuknij('[data-wybor="klienci"]')
    sp.krok("historia")
    historia = "Piekę od 1998 roku w Krakowie.\n\n- żytni\n- „orkisz”"
    s.fill("[data-historia]", historia)
    s.wait_for_timeout(900)
    sp.zrzut("tablica")
    panel.zepsuj_zapis = True                               # pierwszy zapis pada: słowa zostają, drugi przechodzi
    sp.dalej()
    s.wait_for_selector('.j-poz[data-krok="historia"] [role=alert]')
    assert s.input_value("[data-historia]") == historia
    panel.zepsuj_zapis = False
    sp.dalej()
    sp.krok("pokaz")
    jest = A.poznanie_zapisane(panel.swiat.got.user_md)
    assert jest == {"imie": "Ola", "firma": "Piekarnia Kometa", "jezyk": "pl", "zajecie": "piekę chleb", "cele": ["Więcej klientów"],
                    "linki": [{"rodzaj": "strona", "wartosc": "kometa.pl"}, {"rodzaj": "instagram", "wartosc": "@kometa.chleb"}], "historia": historia}
    for nr, pokoj in enumerate(("strona", "film", "research", "komputer")):
        s.locator(f'[data-pokaz="{pokoj}"]').click()
        s.wait_for_selector(f'[data-pokaz="{pokoj}"][aria-current="step"]')
        s.wait_for_timeout(2200)
        sp.miesci(pokoj)
        sp.zrzut(f"pokaz-{nr}")
    s.reload()                                              # odświeżenie w pokazie wraca do pokazu, nie do początku
    sp.krok("pokaz", zrzut=False)
    sp.dalej()
    sp.krok("mozg")
    # klucz podłącza się naprawdę (dostawca odpowiada 200), Jarvo ma mózg i sam zaczyna pierwszą sesję w wątku
    sp.stuknij('[data-kupon="klucz"]')
    s.fill("[data-klucz]", "sk-or-v1-" + "a" * 64)
    s.locator(".j-mozg-karta .j-btn-glowny").click()
    s.wait_for_selector(".j-poz.is-final", timeout=10000)
    s.wait_for_timeout(4200)
    sp.miesci("final")
    sp.zrzut("final")
    s.wait_for_selector(".j-poz", state="detached", timeout=15000)
    przebieg, = panel.swiat.sesja()
    assert przebieg["watek_id"] in s.url and przebieg["payload"]["prosba"].startswith("[Pierwsza sesja]")
    assert "opowieść właściciela" in przebieg["payload"]["prosba"]
    s.reload()
    s.wait_for_timeout(1500)
    assert not s.locator(".j-poz").count()                  # spotkanie się nie powtarza
    assert not [z for z in panel.zadania if z[0] == 401] and not sp.bledy, (panel.zadania, sp.bledy)


def test_po_angielsku_na_telefonie_z_powrotem_w_polowie(chromium, panel):
    sp = Spotkanie(chromium, panel, "en-390", w=390, h=664, jezyk="en-US", telefon=True)
    s = sp.s
    sp.swiatlo()                                            # bez nagrań: spotkanie idzie dalej tak samo
    assert s.locator('[data-jezyk="en"]').count() and "hang it on the sign" in s.locator(".j-poz").inner_text()      # język z przeglądarki
    # klawiatura telefonu zabiera dół ekranu: pole i „Next” stoją nad nią razem, klawisz na niej prowadzi dalej
    s.locator("[data-imie]").tap()
    s.set_viewport_size({"width": 390, "height": 340})
    s.wait_for_selector(".j-poz[data-pisze]")
    s.keyboard.type("Alex")
    s.wait_for_timeout(500)
    m = s.evaluate("""() => ["[data-imie]", ".j-poz-tresc button[type=submit]"].map((q) => { const r = document.querySelector(q).getBoundingClientRect(); return [r.top, r.bottom, innerHeight]; })""")
    assert all(gora >= 0 and dol <= okno for gora, dol, okno in m), m
    assert s.get_attribute("[data-imie]", "enterkeyhint") == "go"
    sp.zrzut("klawiatura")
    s.keyboard.press("Enter")
    s.wait_for_selector('.j-poz[data-krok="zajecie"]')
    s.set_viewport_size({"width": 390, "height": 664})
    s.wait_for_timeout(1200)
    sp.krok("zajecie")
    s.reload()                                              # odświeżenie: ten sam krok i odpowiedzi
    sp.krok("zajecie", zrzut=False)
    sp.stuknij('[data-wybor="nauka"]')
    sp.krok("firma")
    sp.stuknij('[data-firma="nie"]')                        # brak firmy to zwykła odpowiedź
    sp.krok("cel")
    sp.stuknij('[data-wybor="projekt"]')
    sp.krok("historia")
    s.fill("[data-historia]", "I play the bass.")
    sp.stuknij("[data-jezyk]")                              # zmiana języka zostawia krok i słowa
    s.wait_for_selector('[data-jezyk="pl"]')
    assert s.input_value("[data-historia]") == "I play the bass." and s.locator('.j-poz[data-krok="historia"]').count()
    sp.stuknij("[data-jezyk]")
    s.wait_for_selector('[data-jezyk="en"]')
    sp.dalej()
    sp.krok("pokaz")
    jest = A.poznanie_zapisane(panel.swiat.got.user_md)
    assert (jest["imie"], jest["jezyk"], jest["firma"], jest["historia"]) == ("Alex", "en", "", "I play the bass.")
    assert A.wlasciciel(panel.swiat.got.user_md)["jezyk"] == "en"
    sp.dalej()
    sp.krok("mozg")
    # Nie wystarczy, że mieści się przycisk. Antena, postać i podłoga muszą zmieścić się nad formularzem.
    obraz = s.locator(".j-bud canvas").first
    gora, dol = obraz.evaluate("""c => {
        const r = c.getBoundingClientRect(), pole = c.parentElement.getBoundingClientRect();
        const skala = r.height / c.height;
        return [r.bottom - (118 + 24) * skala - pole.top, pole.bottom - (r.bottom - 24 * skala)];
    }""")
    assert gora >= 0 and dol > 0, (gora, dol)
    # „później”: panel po angielsku, a powrót do spotkania prowadzi od razu do mózgu
    sp.stuknij("[data-pozniej]")
    s.wait_for_selector(".j-poz", state="detached")
    s.wait_for_timeout(600)
    sp.zrzut("start")
    assert not sp.bledy, sp.bledy


@pytest.mark.parametrize("w,h,telefon,jezyk", [
    (1280, 600, False, "pl-PL"), (1920, 1080, False, "pl-PL"), (320, 568, True, "pl-PL"), (320, 568, True, "en-GB"),
    (360, 640, True, "pl-PL"), (390, 844, True, "pl-PL"), (768, 1024, True, "pl-PL"), (820, 1180, True, "pl-PL"),
])
def test_kazdy_ekran_miesci_sie_bez_przewijania(chromium, panel, w, h, telefon, jezyk):
    sp = Spotkanie(chromium, panel, f"bezruchu-{w}-{jezyk}", w=w, h=h, telefon=telefon, jezyk=jezyk, ruch="reduce")
    s = sp.s
    sp.krok("witaj")
    sp.stuknij("[data-swiatlo]")
    sp.krok("imie")
    s.fill("[data-imie]", "Aleksandra")
    sp.dalej()
    sp.krok("zajecie")
    s.fill("[data-zajecie]", "Buduję własną flotę agentów i uczę innych, jak to robić")
    sp.miesci("zajecie-wpisane")
    sp.dalej()
    sp.krok("firma")
    sp.stuknij('[data-firma="tak"]')
    s.wait_for_selector("[data-firma-nazwa]")
    s.fill("[data-firma-nazwa]", "Przedsiębiorstwo Wielobranżowe Kometa")
    sp.miesci("firma-nazwa")
    if telefon and w <= 360:
        s.set_viewport_size({"width": w, "height": w})
        s.wait_for_selector(".j-poz[data-pisze]")
        sp.miesci("firma-nazwa z klawiaturą")
        opis = s.locator(".j-poz-mniejsze .j-poz-e")
        expect(opis).to_be_in_viewport(ratio=1)
        sp.zrzut("firma-opis")
        wymiary = opis.evaluate("e => [e.scrollWidth, e.clientWidth, e.scrollHeight, e.clientHeight]")
        assert wymiary[0] <= wymiary[1] and wymiary[2] <= wymiary[3], wymiary
        s.locator("[data-firma-linki]").tap()
        s.keyboard.insert_text("kometa.example.org")
        sp.miesci("firma-linki z klawiaturą")
        sp.zrzut("firma-klawiatura")
        s.set_viewport_size({"width": w, "height": h})
        s.wait_for_selector(".j-poz:not([data-pisze])")
    sp.dalej()
    for k in ("cel", "historia"):
        sp.krok(k)
        if k == "cel":
            s.fill("[data-cel-inny]", "otworzyć drugi lokal")
        sp.dalej()
    sp.krok("pokaz")
    sp.dalej()
    sp.krok("mozg")
    assert not sp.bledy, sp.bledy


def test_szkic_z_innej_instalacji_nie_wraca(chromium, panel):
    """Ten sam adres po ponownej instalacji: przeglądarka pamięta szkic i „Dokończę później”, a spotkanie idzie od nowa."""
    sp = Spotkanie(chromium, panel, "inna", w=1280, h=720, ruch="reduce")
    s = sp.s
    sp.krok("witaj", zrzut=False)
    sp.stuknij("[data-swiatlo]")
    sp.krok("imie", zrzut=False)
    s.fill("[data-imie]", "Cudze Imię")
    sp.dalej()
    sp.krok("zajecie", zrzut=False)
    (panel.swiat.jarvo / "state" / "instalacja-id").write_text("0123456789abcdef\n", encoding="utf-8")
    s.reload()
    sp.krok("witaj", zrzut=False)
    sp.stuknij("[data-swiatlo]")
    sp.krok("imie", zrzut=False)
    assert s.input_value("[data-imie]") == ""
    sp.stuknij(".j-poz-pomin")
    s.wait_for_selector(".j-poz", state="detached")
    s.reload()
    s.wait_for_timeout(1500)
    assert not s.locator(".j-poz").count()
    (panel.swiat.jarvo / "state" / "instalacja-id").write_text("fedcba9876543210\n", encoding="utf-8")
    s.goto("about:blank")                                   # nowa instalacja otwiera sam adres panelu, bez dawnej trasy
    s.goto(panel.adres)
    sp.krok("witaj", zrzut=False)


def test_brak_pakietu_ma_wyjscie_do_panelu(chromium, panel):
    ctx = chromium.new_context(viewport={"width": 1280, "height": 720}, locale="pl-PL")
    s = ctx.new_page()
    s.route(re.compile(r"/app-poznajmy-"), lambda r: r.abort())
    s.goto(panel.adres)
    s.get_by_role("button", name="Przejdź do panelu").click(timeout=15000)
    s.wait_for_selector("textarea[data-kompozytor]", timeout=8000)      # można pisać do Jarva
    ctx.close()
