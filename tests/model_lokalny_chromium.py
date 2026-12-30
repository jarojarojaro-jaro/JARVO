"""Uruchamiany osobno przez pytest: Chromium, Playwright, uvicorn i pakiety react oraz react-dom 18 w NODE_MODULES.
Okno „Model lokalny” z prawdziwymi trasami i lokalne.Lokalne: instalacja, która przechodzi na mniejszy model, odświeżona
strona w jej trakcie, chwilowy brak odpowiedzi panelu, port zajęty przez cudzy program i serwer z kluczem."""
import http.server
import json
import os
import queue
import shutil
import socket
import threading
from pathlib import Path
from types import SimpleNamespace

import pytest
import uvicorn
from fastapi import APIRouter, FastAPI
from fastapi.responses import HTMLResponse, Response
from playwright.sync_api import sync_playwright

import test_aplikacja as APL
from conftest import REPO, load_script
from hqbuild import pakiety_css
from jarvo import local_ai, lokalny_instalator as LI, sciezki, telefon

LOK = load_script("hq/plugin/lokalne.py", "jarvo_test_mlch_lokalne")
GB = 1_000_000_000


def strona_js() -> str:
    web, node = REPO / "hq" / "web", Path(os.environ["NODE_MODULES"])
    js = "\n;".join(p.read_text(encoding="utf-8") for p in (
        web / "vendor/htm.umd.js", node / "react/umd/react.production.min.js", node / "react-dom/umd/react-dom.production.min.js"))
    js += "\n;window.__HERMES_PLUGIN_SDK__ = {React:window.React,hooks:window.React}; (function(){\n"
    js += "\n".join(p.read_text(encoding="utf-8") for p in sorted((web / "src").glob("*.js")))
    return js + """
ReactDOM.createRoot(document.querySelector('main')).render(html`<div class="jarvo-app" style=${{ minHeight: "100vh", padding: "16px" }}>
  ${location.hash === "#start" && html`<section><${PrzyciskUruchomModel}/></section>`}
  <${ModelLokalny}/></div>`);
})();"""


class SerwerZKluczem(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        ok = self.headers.get("Authorization") == "Bearer dobry"
        dane = json.dumps({"data": [{"id": "qwen-8b"}]}).encode() if ok else b"{}"
        self.send_response(200 if ok else 401)
        self.send_header("Content-Length", str(len(dane)))
        self.end_headers()
        self.wfile.write(dane)

    def log_message(self, *_a):
        pass


@pytest.fixture
def s(tmp_path, monkeypatch):
    monkeypatch.setattr(telefon, "ustaw_w_profilach", lambda _u, k: [])
    u = sciezki.uklad({"JARVO_ROOT": str(tmp_path / "korzen-lok")})
    u.stan.mkdir(parents=True)
    u.dane.mkdir(parents=True)
    kroki = queue.Queue()

    def zainstaluj(_u, _app, *, postep, **_kw):
        while True:
            krok = kroki.get(timeout=60)
            if isinstance(krok, Exception):
                raise krok
            if "model" in krok:
                return krok
            postep(krok)

    inst = SimpleNamespace(zainstaluj=zainstaluj, wczytaj_stan_uslugi=lambda _u: {}, plan_instalacji=lambda _a, u=None: {
        "mozliwy": True, "model": {"id": "qwen", "nazwa": "Qwen"}, "zdanie": "CPU: Qwen, pobiorę 14 GB",
        "zdanie_en": "CPU: Qwen, I will download 14 GB"})
    lok = LOK.Lokalne(env={}, porty=(), modul=lambda: (local_ai, u), instalator=lambda: (inst, u, REPO),
                      zapisz_klucz=lambda k: (u.dane / ".env").write_text(f"LOCAL_AI_API_KEY={k}\n", encoding="utf-8"))
    swiat = APL.SwiatApl(tmp_path)
    router, app = APIRouter(route_class=APL.T.M.ochrona.Trasa), FastAPI()
    APL.TA.dolacz(router, m=swiat.m, trasy=APL.T.trasy, silnik=lambda: swiat.sil, agenci=swiat.agenci, gotowosc=swiat.got,
                  nawyki=swiat.nawyki, stan_aktualizacji=lambda: {}, hello=lambda: {}, lokalne=lok, log=swiat.logi.append)
    app.include_router(router, prefix=APL.P)
    css = "\n".join(pakiety_css((REPO / "hq/web/style.css").read_text(encoding="utf-8")).values())
    js = strona_js()
    app.get("/")(lambda: HTMLResponse('<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width">'
                                      '<link rel="icon" href="data:,"><link rel="stylesheet" href="/styl"><body style="margin:0"><main></main>'
                                      '<script src="/widok"></script>'))
    app.get("/widok")(lambda: Response(js, media_type="application/javascript"))
    app.get("/styl")(lambda: Response(css, media_type="text/css"))
    klucz = http.server.ThreadingHTTPServer(("127.0.0.1", 0), SerwerZKluczem)
    threading.Thread(target=klucz.serve_forever, daemon=True).start()
    with socket.socket() as gniazdo:
        gniazdo.bind(("127.0.0.1", 0))
        gniazdo.listen()
        serwer = uvicorn.Server(uvicorn.Config(app, log_level="warning"))
        watek = threading.Thread(target=serwer.run, kwargs={"sockets": [gniazdo]})
        watek.start()
        try:
            yield SimpleNamespace(u=u, lok=lok, kroki=kroki, url=f"http://127.0.0.1:{gniazdo.getsockname()[1]}/",
                                  adres=f"http://127.0.0.1:{klucz.server_address[1]}/v1")
        finally:
            serwer.should_exit = True
            watek.join(timeout=5)
            swiat.zamknij()
            klucz.shutdown()


@pytest.mark.parametrize("jezyk,szerokosc", [("pl", 390), ("en", 1280)])
@pytest.mark.parametrize("akcja", ["start", "podlacz"])
def test_odswiezenie_pokazuje_trwajaca_zmiane_do_jej_konca(s, monkeypatch, jezyk, szerokosc, akcja):
    zaczete, wznow, zakonczone = threading.Event(), threading.Event(), threading.Event()
    wywolania = []

    def poczekaj(*_a, **_kw):
        wywolania.append(akcja)
        zaczete.set()
        try:
            assert wznow.wait(15)
            if akcja == "podlacz":
                raise LOK.BladLokalnego("brak_instalacji")
            return {"model": "Qwen"}
        finally:
            zakonczone.set()

    mod, _, _ = s.lok._modul_instalatora()
    monkeypatch.setattr(mod, "uruchom_zainstalowany", poczekaj, raising=False)
    monkeypatch.setattr(LOK, "sprawdz", poczekaj)
    with sync_playwright() as pw:
        przegladarka = pw.chromium.launch(executable_path=os.environ.get("CHROME") or shutil.which("chromium"))
        try:
            page = przegladarka.new_page(viewport={"width": szerokosc, "height": 860})
            page.set_default_timeout(6000)
            bledy = []
            page.on("pageerror", lambda e: bledy.append(str(e)))
            page.add_init_script(f"localStorage.setItem('hermes-locale','{jezyk}')")
            page.goto(s.url + "#" + akcja)
            page.locator("[data-pobierz-lokalny]").wait_for()
            if akcja == "start":
                page.locator("section button").first.click()
            else:
                page.locator("[data-adres]").fill(s.adres)
                page.locator('button[type="submit"]').click()
            assert zaczete.wait(3)
            page.reload()
            okno = page.locator("[data-model-lokalny]")
            stan = okno.locator("[data-ml-zmiana]")
            stan.wait_for()
            assert ("Trwa zmiana" if jezyk == "pl" else "change is in progress") in stan.inner_text()
            assert not okno.locator("button:enabled").count() and not zakonczone.is_set()
            if folder := os.environ.get("JARVO_ZRZUT"):
                page.screenshot(path=str(Path(folder) / f"zmiana-{akcja}-{jezyk}.png"))
            wznow.set()
            okno.locator("[data-pobierz-lokalny]").wait_for()
            assert zakonczone.is_set() and wywolania == [akcja] and not bledy
            assert not okno.locator("[data-ml-sukces]").count()
        finally:
            wznow.set()
            przegladarka.close()


@pytest.mark.parametrize("jezyk,szerokosc", [("pl", 390), ("en", 1280)])
def test_instalacja_i_serwer_z_kluczem(s, jezyk, szerokosc):
    L = lambda pl, en: pl if jezyk == "pl" else en          # noqa: E731
    krok = lambda etap, gb, razem, **p: s.kroki.put({"etap": etap, "pobrano": int(gb * GB), "razem": razem * GB,  # noqa: E731
                                                     "procent": int(gb * 100 / razem), **p})
    with sync_playwright() as pw:
        przegladarka = pw.chromium.launch(executable_path=os.environ.get("CHROME") or shutil.which("chromium"))
        try:
            page = przegladarka.new_page(viewport={"width": szerokosc, "height": 860})
            page.set_default_timeout(8000)
            bledy = []
            page.on("pageerror", lambda e: bledy.append(str(e)))
            page.add_init_script(f"localStorage.setItem('hermes-locale','{jezyk}')")
            page.goto(s.url)
            meta, postep = page.locator("[data-ml-meta]"), page.locator("[data-instalacja-trwa]")
            czeka = lambda tekst: meta.get_by_text(tekst).first.wait_for()  # noqa: E731

            page.locator("[data-pobierz-lokalny]").click()
            krok("model", 0, 14, start=True)
            page.wait_for_timeout(600)
            krok("model", 7, 14)
            czeka(L("7,0 GB z 14,0 GB", "7.0 GB of 14.0 GB"))
            czeka("GB/s")
            czeka(L("zostało ok.", "left"))

            # panel nie odpowiada przez chwilę: postęp zostaje i rusza dalej sam
            page.route("**/app/lokalne/plan", lambda r: r.abort())
            page.wait_for_timeout(2300)
            assert postep.count() == 1
            page.unroute("**/app/lokalne/plan")

            # odświeżona strona w trakcie instalacji, a w niej mniejszy model od zera: znowu prędkość i czas do końca
            page.reload()
            postep.wait_for()
            krok("uruchamianie", 14, 14)
            page.locator('[data-krok="uruchamianie"][data-stan="trwa"]').wait_for()
            krok("model", 0, 7, start=True)
            page.wait_for_timeout(600)
            krok("model", 3, 7)
            czeka(L("3,0 GB z 7,0 GB", "3.0 GB of 7.0 GB"))
            czeka("GB/s")
            czeka(L("zostało ok.", "left"))
            page.screenshot(path=str(REPO / f"model-lokalny-{jezyk}.png"))

            s.kroki.put(LI._blad_obcy_na_porcie(8080, "ollama"))
            blad = page.locator("[data-ml-blad]")
            blad.wait_for()
            assert "ollama" in blad.inner_text() and L("zajmuje inny program", "used by another program") in blad.inner_text()

            # serwer z kluczem: bez klucza i ze złym odmowa mówi o kluczu, z dobrym się podłącza, a ponownie bez wpisywania
            def dodaj(klucz):
                page.locator("[data-adres]").fill(s.adres)
                page.locator('input[type="password"]').fill(klucz)
                page.locator('button[type="submit"]').click()

            for zly in ("", "zly"):
                dodaj(zly)
                page.locator(".j-ko-w.is-blad", has_text=L("bez klucza albo odrzucił", "needs a key or rejected")).wait_for()
                assert local_ai.ustawienie(s.u) == {}
            for dobry in ("dobry", ""):
                dodaj(dobry)
                page.locator('.j-ko-w[role="status"]', has_text="qwen-8b").wait_for()
                assert local_ai.ustawienie(s.u)["z_kluczem"] is True
                page.reload()
                page.locator("[data-adres]").wait_for()
            assert page.evaluate("document.documentElement.scrollWidth <= innerWidth") and not bledy, bledy
        finally:
            s.kroki.put({"model": "koniec"})
            przegladarka.close()
