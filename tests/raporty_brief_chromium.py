"""Uruchamiany osobno przez pytest: Chromium, Playwright, uvicorn i pakiety react oraz react-dom 18 w NODE_MODULES."""
import datetime as dt
import os
import shutil
import socket
import threading
from pathlib import Path

import pytest
import uvicorn
from fastapi import FastAPI
from fastapi.responses import HTMLResponse, Response
from fastapi.staticfiles import StaticFiles
from playwright.sync_api import sync_playwright

from conftest import REPO
from hqbuild import pakiety_css
from test_raporty_brief import dawny_brief, panel, raport


@pytest.fixture
def strona(panel):
    web = REPO / "hq" / "web"
    node = Path(os.environ["NODE_MODULES"])
    skrypty = [web / "vendor/htm.umd.js", node / "react/umd/react.production.min.js",
               node / "react-dom/umd/react-dom.production.min.js"]
    zrodla = ["00-base", "02-sklep", "03-trasa", "04-i18n", "07-sciezki", "10-api", "13-markdown", "14-czas", "20-ui",
              "21-ikony", "64-brief", "64-raporty"]
    js = "\n;".join(p.read_text(encoding="utf-8") for p in skrypty)
    js += "\n;window.__HERMES_PLUGIN_SDK__ = {React:window.React,hooks:window.React}; (function(){\n"
    js += "\n".join((web / "src" / (n + ".js")).read_text(encoding="utf-8") for n in zrodla)
    js += """
function Widok() { return React.createElement(Aktualizacje, {trasa: useTrasa()}); }
ReactDOM.createRoot(document.querySelector('main')).render(React.createElement(Widok));
})();"""
    app = FastAPI()
    app.mount("/api/plugins/jarvo-hq", panel.app)
    app.mount("/kroje", StaticFiles(directory=web / "fonts/tars"))
    css = pakiety_css((web / "style.css").read_text(encoding="utf-8"))

    @app.get("/")
    def indeks():
        return HTMLResponse('<!doctype html><meta charset="utf-8"><link rel="icon" href="data:,"><link rel="stylesheet" href="/styl">'
                            '<main class="jarvo-app"></main><script src="/widok"></script>')

    @app.get("/widok")
    def widok():
        return Response(js, media_type="application/javascript")

    @app.get("/styl")
    def styl():
        return Response(css["rdzen"] + css["raporty"], media_type="text/css")

    with socket.socket() as gniazdo:
        gniazdo.bind(("127.0.0.1", 0))
        gniazdo.listen()
        serwer = uvicorn.Server(uvicorn.Config(app, log_level="warning"))
        watek = threading.Thread(target=serwer.run, kwargs={"sockets": [gniazdo]})
        watek.start()
        try:
            yield f"http://127.0.0.1:{gniazdo.getsockname()[1]}/#/aktualizacje/brief"
        finally:
            serwer.should_exit = True
            watek.join(timeout=5)


@pytest.mark.parametrize("jezyk,szerokosc", [("pl", 390), ("en", 1280)])
def test_czytanie_i_przekazanie(panel, strona, jezyk, szerokosc):
    pl = jezyk == "pl"
    tekst = "Potwierdzam wysyłkę" if pl else "I confirm delivery"
    pytanie = "Wysłać zamówienie" if pl else "Send order"
    szczegoly = "Adres potwierdzony" if pl else "Address verified"
    wczoraj = "Plan wczorajszy" if pl else "Yesterday’s schedule"
    dawny_brief(panel)
    raport(panel.a, wczoraj, "wczoraj", "jarvo", panel.od - 60)
    raport(panel.a, ("SEDNO: Plan dnia" if pl else "SUMMARY: Daily plan") + "\n\n" + szczegoly, profil="jarvo")
    raport(panel.a, ("Pytania:\n" if pl else "Questions:\n") + "\n".join(f"- {pytanie} {i}?" for i in range(1, 13)),
           stem="nowe-zamowienia")
    panel.a.zbierz()
    with sync_playwright() as pw:
        przegladarka = pw.chromium.launch(executable_path=os.environ.get("CHROME") or shutil.which("chromium"))
        try:
            page = przegladarka.new_page(viewport={"width": szerokosc, "height": 860}, timezone_id="Europe/Warsaw")
            page.set_default_timeout(4000)
            bledy = []
            page.on("pageerror", lambda e: bledy.append(str(e)))
            page.on("console", lambda m: bledy.append(m.text) if m.type == "error" else None)
            page.add_init_script(f"localStorage.setItem('hermes-locale','{jezyk}')")
            page.goto(strona)
            page.get_by_role("heading", name="Poranny brief" if pl else "Morning brief", exact=True).wait_for()
            page.get_by_text(f"{pytanie} 12?", exact=True).wait_for()
            dawna = page.locator("article").filter(has_text="W piątek.")
            dawna.get_by_text("Kiedy wysyłka?" if pl else "When to ship?", exact=True).wait_for()
            assert not dawna.get_by_role("button").count()
            page.locator(".j-brief-zrodla summary").first.click()
            page.get_by_text(szczegoly, exact=False).wait_for()
            page.get_by_role("button", name="Po kolei" if pl else "One at a time").click()
            page.get_by_role("button", name="Dalej" if pl else "Next").click()
            s = page.locator("article").filter(has_text=f"{pytanie} 7?")
            s.wait_for()
            page.reload()
            s.get_by_role("button", name="Odpowiedz" if pl else "Reply").click()
            s.get_by_role("textbox").fill(tekst)
            s.get_by_role("button", name="Wyślij" if pl else "Send", exact=True).click()
            s.get_by_text("Przekazano, czekam na wynik" if pl else "Sent, awaiting the result", exact=True).wait_for()
            page.reload()
            s.get_by_text(tekst, exact=True).wait_for()
            assert page.locator(".j-brief").evaluate("e => e.scrollWidth <= e.clientWidth")
            assert len(panel.sil.db.przebiegi_watku(panel.wid)) == 1
            if os.environ.get("BRIEF_ZRZUT") and pl:
                s.scroll_into_view_if_needed()
                page.screenshot(path=os.environ["BRIEF_ZRZUT"])
            page.locator("input[type=date]").fill(dt.date.fromtimestamp(panel.od - 60).isoformat())
            page.get_by_text(wczoraj, exact=True).wait_for()
            assert not page.locator("article").count() and tekst not in page.locator("body").inner_text()
            page.get_by_role("button", name="Dzisiejszy brief" if pl else "Today’s brief").click()
            s.get_by_text(tekst, exact=True).wait_for()
            assert not bledy
        finally:
            przegladarka.close()
