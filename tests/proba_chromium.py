"""Rozmowa próbna w prawdziwym panelu: zbudowana wtyczka, jej silnik i trasy, Chromium. Uruchamiany osobno:
pytest tests/proba_chromium.py z Playwright, uvicorn, `CHROME` i react oraz react-dom 18 w `NODE_MODULES`.
`JARVO_ZRZUT`: katalog na zrzuty próby na liście i w nagłówku."""
from __future__ import annotations

import asyncio
import importlib.util
import json
import os
import re
import secrets
import socket
import sys
import threading
import types
from pathlib import Path

import httpx
import pytest
import uvicorn
from fastapi import FastAPI, Request
from fastapi.responses import HTMLResponse, Response, StreamingResponse
from fastapi.staticfiles import StaticFiles
from playwright.sync_api import expect, sync_playwright

from atrapa_bramy import baza_profilu
from test_proba import Brama, M

TEKSTY = {
    "pl": dict(nowa="Rozmowa próbna", tag="próba", opis="nic z niej nie trafia do pamięci", usun="Usuń", tresc="Sprawdź próbę",
               zwykla="Zwykłe zlecenie", kosz="Rozmowa w koszu.", cofnij="Cofnij", blad="Nie usunięto całej rozmowy próbnej"),
    "en": dict(nowa="Trial conversation", tag="trial", opis="nothing from it reaches memory", usun="Delete", tresc="Check the trial",
               zwykla="Regular task", kosz="Conversation moved to the trash.", cofnij="Undo",
               blad="The trial conversation was not fully deleted")}


def _serwer(app):
    g = socket.socket()
    g.bind(("127.0.0.1", 0))
    g.listen()
    s = uvicorn.Server(uvicorn.Config(app, log_level="error", timeout_graceful_shutdown=1))
    w = threading.Thread(target=s.run, kwargs={"sockets": [g]}, daemon=True)
    w.start()

    def stop():
        s.should_exit = True
        w.join(10)
        g.close()
    return f"http://127.0.0.1:{g.getsockname()[1]}", stop


@pytest.fixture(scope="module")
def panel(tmp_path_factory, request):
    yield from uruchom_panel(tmp_path_factory, request)


def uruchom_panel(tmp_path_factory, request):
    from hqbuild import build_plugin
    tmp = tmp_path_factory.mktemp("proba")
    home = tmp / "dane"
    (home / "jarvo" / "state").mkdir(parents=True)
    klucz = secrets.token_hex(16)
    for a in ("jarvo", "jarvo-web"):
        (home / "profiles" / a).mkdir(parents=True)
        (home / "profiles" / a / ".env").write_text(f"API_SERVER_KEY={klucz}\n", encoding="utf-8")
        baza_profilu(home / "profiles" / a / "state.db")
    brama = Brama(home, {"jarvo": klucz, "jarvo-web": klucz, "default": klucz})
    b = FastAPI()

    @b.api_route("/{sciezka:path}", methods=["GET", "POST", "PATCH", "DELETE"])
    async def do_bramy(sciezka: str, request: Request):
        if sciezka == "health":
            return {"status": "ok"}
        url = "http://brama/" + sciezka + (f"?{request.url.query}" if request.url.query else "")
        try:
            r = await brama.obsluz(httpx.Request(request.method, url, content=await request.body(),
                                                 headers=dict(request.headers)))
        except httpx.ConnectError:
            return Response(status_code=503)
        naglowki = {k: v for k, v in r.headers.items() if k.lower() not in ("content-length", "transfer-encoding")}
        return StreamingResponse(r.aiter_bytes(), status_code=r.status_code, headers=naglowki)
    adres_bramy, stop_bramy = _serwer(b)
    env = {"HERMES_HOME": str(home), "JARVO_DATA_DIR": str(home / "jarvo"), "JARVO_HQ_SILNIK": "1",
           "JARVO_HQ_API_BASE": adres_bramy, "JARVO_ROOT": str(tmp), "JARVO_PREVIEW_PORT": "0", "JARVO_SHARE_KEYS": "0"}
    zmiany = pytest.MonkeyPatch()
    request.addfinalizer(zmiany.undo)
    for k, v in env.items():
        zmiany.setenv(k, v)
    # Każdy moduł prób ma osobny dom. Rejestr pierwszego dashboardu trzyma już zamkniętą bazę.
    straznik = types.ModuleType(M.silnik.STRAZNIK)
    straznik.silnik = None
    zmiany.setitem(sys.modules, M.silnik.STRAZNIK, straznik)
    dash = build_plugin(tmp / "jarvo-hq")
    spec = importlib.util.spec_from_file_location("jarvo_hq_plugin_proby", dash / "plugin_api.py")
    api = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = api
    spec.loader.exec_module(api)
    node = Path(os.environ["NODE_MODULES"])
    skrypty = "\n;".join((node / p).read_text(encoding="utf-8") for p in (
        "react/umd/react.production.min.js", "react-dom/umd/react-dom.production.min.js"))
    app = FastAPI()
    app.include_router(api.router, prefix="/api/plugins/jarvo-hq")
    app.mount("/dashboard-plugins/jarvo-hq/dist", StaticFiles(directory=dash / "dist"))

    @app.get("/jarvo")
    def strona():
        return HTMLResponse('<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width">'
                            '<link rel="icon" href="data:,"><div id="root"></div><script src="/start.js"></script>')

    @app.get("/start.js")
    def start():
        return Response(skrypty + "\nwindow.__HERMES_PLUGIN_SDK__={React:React,hooks:React,"
                        "fetchJSON:async(u,i)=>{const r=await fetch(u,{credentials:'include',...i});"
                        "if(!r.ok)throw new Error(`${r.status}: ${await r.text()}`);return r.json();}};"
                        "window.__HERMES_PLUGINS__={register:function(n,K){ReactDOM.createRoot(document.getElementById('root'))"
                        ".render(React.createElement(K));}};\n" + (dash / "dist" / "index.js").read_text(encoding="utf-8"),
                        media_type="application/javascript")
    adres, stop = _serwer(app)
    yield type("Panel", (), dict(adres=adres, brama=brama, api=api, home=home))
    api._silnik().zamknij()
    stop()
    stop_bramy()
    brama.zamknij()


@pytest.mark.parametrize("jezyk,szer", [("pl", 390), ("en", 1366)])
def test_nieznana_wersja_ponawia_tylko_sprawdzenie(panel, jezyk, szer):
    with sync_playwright() as pw:
        browser = pw.chromium.launch(executable_path=os.environ.get("CHROME") or None)
        ctx = browser.new_context(viewport={"width": szer, "height": 844}, has_touch=szer == 390, locale=jezyk,
                                  storage_state={"cookies": [], "origins": [{"origin": panel.adres, "localStorage": [
                                      {"name": "hermes-locale", "value": jezyk},
                                      {"name": "jarvo.poznanie.pominiete.v1", "value": "true"}]}]})
        s = ctx.new_page()
        akcje = []
        def aktualizacja(route):
            if route.request.method == "POST":
                akcje.append(route.request.post_data_json)
                route.fulfill(json={"ok": True, "action": "check"})
            else:
                route.fulfill(json={"online": True, "state": "idle" if akcje else "done", "finished_at": 4102444800,
                                    "behind": 0 if akcje else None, "error": None if akcje else "Nieznana wersja (HTTP 404)",
                                    "error_en": None if akcje else "Unknown version (HTTP 404)"})
        s.route("**/jarvo-hq/update", aktualizacja)
        s.goto(f"{panel.adres}/jarvo#/ustawienia/system")
        karta = s.locator(".j-karta.j-akt")
        expect(karta).to_contain_text("Nieznana wersja (HTTP 404)" if jezyk == "pl" else "Unknown version (HTTP 404)")
        expect(karta.locator(".is-ok")).to_have_count(0)
        expect(karta.locator('[data-akcja="aktualizuj"]')).to_have_count(0)
        s.wait_for_function("""() => {
            let b = document.querySelector('.j-karta.j-akt [data-akcja="sprawdz"]');
            if (!b) return false;
            const r = b.getBoundingClientRect();
            if (!b.contains(document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2))) return false;
            for (let e = b; e; e = e.parentElement) if (Number(getComputedStyle(e).opacity) < 0.99) return false;
            return true;
        }""", timeout=5000)
        if katalog := os.environ.get("JARVO_ZRZUT"):
            s.screenshot(path=Path(katalog) / f"sprawdzenie-{jezyk}.png")
        przycisk = karta.get_by_role("button", name="Sprawdź ponownie" if jezyk == "pl" else "Check again")
        if szer == 390:
            przycisk.tap()
        else:
            przycisk.click()
        expect(karta.locator(".is-ok")).to_be_visible()
        assert akcje == [{"action": "check"}]
        browser.close()


@pytest.mark.parametrize("jezyk,szer", [("pl", 390), ("en", 1280)])
def test_nieudana_proba_nie_przechodzi_do_nowej_rozmowy(panel, jezyk, szer):
    t = TEKSTY[jezyk]
    with sync_playwright() as pw:
        browser = pw.chromium.launch(executable_path=os.environ.get("CHROME") or None)
        ctx = browser.new_context(viewport={"width": szer, "height": 844}, has_touch=szer == 390, locale=jezyk,
                                  storage_state={"cookies": [], "origins": [{"origin": panel.adres, "localStorage": [
                                      {"name": "hermes-locale", "value": jezyk},
                                      {"name": "jarvo.poznanie.pominiete.v1", "value": "true"},
                                      {"name": "jarvo.do.v1", "value": json.dumps("~czat")}]}]})
        s = ctx.new_page()
        s.set_default_timeout(5000)
        szkice, wyslane = [], []

        def odmowa(route):
            if route.request.method != "POST":
                return route.continue_()
            wyslane.append(route.request.post_data_json)
            route.fulfill(status=422, json={"blad": {"komunikat": "Nie wysłano", "komunikat_en": "Not sent"}})

        s.route("**/jarvo-hq/rozmowy", odmowa)
        s.on("request", lambda r: szkice.append(r.post_data) if r.url.endswith("/szkic") else None)
        s.goto(f"{panel.adres}/jarvo#/nowa")
        chip = s.locator(".j-start .j-do-b")
        expect(chip).to_have_attribute("data-agent", "~czat")

        def menu():
            if szer == 390:
                s.locator(".j-menu-btn").click()
            inne = s.locator(".j-inne")
            expect(inne).to_be_visible()
            if inne.get_attribute("aria-expanded") == "false":
                inne.click()

        def proba():
            menu()
            s.locator(".j-szukaj-m").click()
            s.get_by_role("menuitem", name=t["nowa"]).click()
            expect(s.locator(".j-gora .j-tag")).to_have_text(t["tag"])
            expect(s.locator(".j-gora .j-tag")).to_be_visible()
            expect(s.locator(".j-uklad.is-wysuniety")).to_have_count(0)
            expect(chip).to_have_attribute("data-agent", "jarvo")

        proba()
        assert not s.locator(".j-start-pod").count()
        chip.click()
        s.locator('[role=option][data-agent="~czat"]').click()
        chip.click()
        s.locator('[role=option][data-agent="jarvo"]').click()
        tekst = t["tresc"] + " 1042"
        pole = s.locator(".j-start .j-komp-pole")
        pole.fill(tekst)
        pole.press("Enter")
        blad = s.locator(".j-start .j-msg-stan.is-blad")
        expect(blad).to_be_visible()
        menu()
        s.locator(".j-pisz" if szer == 390 else ".j-nowa:visible").first.click()
        expect(s.locator(".j-gora .j-tag")).to_have_count(0)
        expect(s.locator(".j-uklad.is-wysuniety")).to_have_count(0)
        expect(blad).to_have_count(0)
        expect(chip).to_have_attribute("data-agent", "~czat")
        expect(pole).to_have_value("")
        proba()
        expect(blad).to_be_visible()
        blad.locator("button").first.click()
        expect(blad).to_be_visible()
        assert len(wyslane) == 2 and all(d["proba"] and not d["czat"] for d in wyslane)
        assert wyslane[0]["wiadomosc"]["klucz"] == wyslane[1]["wiadomosc"]["klucz"]
        blad.locator("button").last.click()
        expect(pole).to_have_value(tekst)
        s.wait_for_timeout(1100)  # przejście obu opóźnionych zapisów
        assert not any("1042" in (x or "") for x in szkice)
        assert "1042" not in s.evaluate("JSON.stringify(localStorage)")
        assert json.loads(s.evaluate("localStorage.getItem('jarvo.do.v1')")) == "~czat"
        browser.close()


@pytest.mark.parametrize("jezyk,szer,wys", [("pl", 1280, 800), ("en", 390, 844)])
def test_proba_od_menu_do_usuniecia(panel, jezyk, szer, wys):
    t, brama = TEKSTY[jezyk], panel.brama
    telefon = szer < 600
    with sync_playwright() as pw:
        przegladarka = pw.chromium.launch(executable_path=os.environ.get("CHROME") or None)
        pamiec = [{"name": "hermes-locale", "value": jezyk}, {"name": "jarvo.poznanie.pominiete.v1", "value": "true"}]
        k = przegladarka.new_context(viewport={"width": szer, "height": wys}, has_touch=telefon, locale=jezyk,
                                     storage_state={"cookies": [], "origins": [{"origin": panel.adres, "localStorage": pamiec}]})
        s = k.new_page()
        bledy = []
        s.on("pageerror", lambda e: bledy.append(str(e)))

        def pasek():
            if telefon and not s.locator(".j-uklad.is-wysuniety").count():
                s.locator(".j-menu-btn").click()
            if s.locator(".j-inne[aria-expanded=false]").count():
                s.locator(".j-inne").click()
            s.wait_for_timeout(400)                                               # na telefonie pasek się wysuwa

        def napisz(tekst):
            pole = s.locator("[data-kompozytor]:visible").first
            pole.fill(tekst)
            pole.press("Enter")
            s.wait_for_url(re.compile(r"#/r/wp?_[0-9a-f]{21}"))
            expect(s.locator(".j-glowna")).to_contain_text(f"Odpowiedź: {tekst}")
            return s.url.rsplit("/", 1)[1]

        s.goto(f"{panel.adres}/jarvo#/nowa")
        zwykla = napisz(t["zwykla"])
        assert zwykla.startswith("w_") and s.locator(".j-gora .j-tag").count() == 0
        # wejście z menu: znaczek i opis są, zanim cokolwiek wyślemy
        pasek()
        s.locator(".j-szukaj-m").click()
        s.get_by_role("menuitem", name=t["nowa"]).click()
        assert s.url.endswith("#/nowa?proba=1")
        expect(s.locator(".j-gora .j-tag")).to_have_text(t["tag"])
        expect(s.locator(".j-komp-w:visible").first).to_contain_text(t["opis"])
        proba = napisz(t["tresc"])
        assert proba.startswith("wp_")
        sid = f"jarvo_{proba}_jarvo"
        assert sid in brama.sesje_profilu("jarvo")
        # znaczek w nagłówku i na liście, także po odświeżeniu i po zmianach ze strumienia
        s.reload()
        expect(s.locator(".j-gora .j-tag")).to_have_text(t["tag"])
        expect(s.locator(".j-komp-w:visible").first).to_contain_text(t["opis"])
        pole = s.locator("[data-kompozytor]:visible").first
        szkic = t["tresc"] + " 7712"
        pole.fill(szkic)
        s.wait_for_timeout(1100)
        assert "7712" not in s.evaluate("JSON.stringify(localStorage)")
        pasek()
        wiersz = s.locator(f"[data-watek='{proba}']")
        expect(wiersz.locator(".j-tag")).to_have_text(t["tag"])
        assert s.locator(f"[data-watek='{zwykla}'] .j-tag").count() == 0
        assert wiersz.locator(".j-wiersz-tyt").bounding_box()["width"] > 40       # znaczek nie wypycha tytułu
        assert s.evaluate("document.documentElement.scrollWidth <= innerWidth")
        if os.environ.get("JARVO_ZRZUT"):
            s.screenshot(path=Path(os.environ["JARVO_ZRZUT"], f"proba-{jezyk}-{szer}.png"))
        assert wiersz.locator("xpath=..").locator(".j-wiersz-m").bounding_box()["x"] + 20 < szer

        def usun():
            rzad = s.locator(".j-wiersz-l", has=wiersz)
            if not telefon:
                rzad.hover()
            rzad.locator(".j-wiersz-m").click()
            s.get_by_role("menuitem", name=t["usun"], exact=True).click()
        # brama nie skasowała sesji: komunikat, próba zostaje na liście ze znaczkiem i nic nie mówi o koszu
        brama.niedostepna = True
        usun()
        expect(s.locator(".j-toast.is-blad")).to_contain_text(t["blad"])
        expect(wiersz.locator(".j-tag")).to_have_text(t["tag"])
        assert t["kosz"] not in s.inner_text("body")
        expect(pole).to_have_value(szkic)
        brama.niedostepna = False
        usun()
        expect(wiersz).to_have_count(0)
        tresc = s.inner_text("body")
        assert t["kosz"] not in tresc and t["cofnij"] not in tresc and s.locator("[role=dialog]:visible").count() == 0
        assert sid not in brama.sesje_profilu("jarvo") and f"jarvo_{zwykla}_jarvo" in brama.sesje_profilu("jarvo")
        s.wait_for_function("!location.hash.includes('wp_')")                     # otwarta próba zniknęła z widoku
        assert proba not in s.evaluate("JSON.stringify(localStorage)")
        # zwykła rozmowa dalej idzie do kosza z „Cofnij”
        pasek()
        s.locator(".j-wiersz-l", has=s.locator(f"[data-watek='{zwykla}']")).locator(".j-wiersz-m").click(force=True)
        s.get_by_role("menuitem", name=t["usun"], exact=True).click()
        expect(s.locator(".j-toast", has_text=t["kosz"])).to_contain_text(t["cofnij"])
        assert bledy == []
        przegladarka.close()
