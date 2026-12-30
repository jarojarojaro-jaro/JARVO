"""Ustawienia › Zespół › Nowy agent w prawdziwym Chromium na prawdziwych trasach: dodanie agenta, plik listy z błędem
(panel mówi, co poprawić, i niczego nie nadpisuje) i stan wdrożenia w języku panelu.

Uruchamiany osobno przez pytest: Chromium w CHROME, Playwright, uvicorn oraz react i react-dom 18 w NODE_MODULES.
AGENT_ZRZUT=<plik.png> zapisuje obraz z błędem listy."""
import os
import shutil
import socket
import threading
from pathlib import Path

import pytest
import uvicorn
from fastapi import FastAPI
from fastapi.responses import HTMLResponse, Response
from playwright.sync_api import sync_playwright

from conftest import REPO
from hqbuild import pakiety_css
from jarvo import agenci, sciezki
from test_aplikacja import swiat  # noqa: F401 - fixture


@pytest.fixture
def strona(swiat):  # noqa: F811
    web, node = REPO / "hq" / "web", Path(os.environ["NODE_MODULES"])
    zrodla = sorted(p for p in (web / "src").glob("*.js") if p.name < "63")
    js = "\n;".join(p.read_text(encoding="utf-8") for p in (
        web / "vendor/htm.umd.js", node / "react/umd/react.production.min.js", node / "react-dom/umd/react-dom.production.min.js"))
    js += "\n;window.__HERMES_PLUGIN_SDK__ = {React:window.React,hooks:window.React}; (function(){\n"
    js += "\n".join(p.read_text(encoding="utf-8") for p in zrodla)
    js += "\nReactDOM.createRoot(document.querySelector('main')).render(React.createElement(NowyAgent));\n})();"
    css = "\n".join(pakiety_css((web / "style.css").read_text(encoding="utf-8")).values())
    app = FastAPI()

    @app.get("/")
    def indeks():
        return HTMLResponse('<!doctype html><meta charset="utf-8"><link rel="icon" href="data:,"><link rel="stylesheet" '
                            'href="/styl"><main class="jarvo-app"></main><script src="/widok"></script>')

    @app.get("/widok")
    def widok():
        return Response(js, media_type="application/javascript")

    @app.get("/styl")
    def styl():
        return Response(css, media_type="text/css")
    app.router.routes.extend(r for r in swiat.ka.app.router.routes
                             if not getattr(r, "path", "").startswith(("/docs", "/openapi", "/redoc")))
    with socket.socket() as gniazdo:
        gniazdo.bind(("127.0.0.1", 0))
        gniazdo.listen()
        serwer = uvicorn.Server(uvicorn.Config(app, log_level="warning"))
        watek = threading.Thread(target=serwer.run, kwargs={"sockets": [gniazdo]})
        watek.start()
        try:
            yield f"http://127.0.0.1:{gniazdo.getsockname()[1]}/"
        finally:
            serwer.should_exit = True
            watek.join(timeout=5)


@pytest.mark.parametrize("jezyk,szerokosc", [("pl", 390), ("en", 1280)])
def test_nowy_agent_i_plik_z_bledem(swiat, strona, jezyk, szerokosc):  # noqa: F811
    pl = jezyk == "pl"
    u = sciezki.uklad({"JARVO_ROOT": str(swiat.korzen)})
    plik = agenci.katalog(u) / "fleet.yaml"
    with sync_playwright() as pw:
        przegladarka = pw.chromium.launch(executable_path=os.environ.get("CHROME") or shutil.which("chromium"))
        try:
            page = przegladarka.new_page(viewport={"width": szerokosc, "height": 860})
            page.set_default_timeout(6000)
            bledy = []
            page.on("pageerror", lambda e: bledy.append(str(e)))
            page.add_init_script(f"localStorage.setItem('hermes-locale','{jezyk}')")
            page.goto(strona)

            def wypelnij(nazwa, rola):
                page.locator("form input[type=text]").nth(0).fill(nazwa)
                page.locator("form input[type=text]").nth(1).fill(rola)
                page.locator("form button[type=submit]").click()
            wypelnij("FutureDoze", "prowadzi kanał")
            page.get_by_text("@futuredoze").wait_for()
            page.reload()
            page.get_by_text("@futuredoze").wait_for()
            assert [a["name"] for a in agenci.lista(u)] == ["jarvo-futuredoze"]
            # wdrożenie przerwane: powód w języku panelu
            agenci.wez_prosbe(u)
            agenci._zapisz_stan(u, stan="blad", opis=agenci.PRZERWANE)
            page.reload()
            page.get_by_role("status").filter(has_text="przerwane" if pl else "interrupted").wait_for()
            # Starszy zapis wdrożenia ma tylko opis źródłowy, nie może zniknąć w angielskim panelu.
            agenci._zapisz_stan(u, stan="blad", opis="Katalog profilu jest zajęty", opis_en="")
            page.reload()
            page.get_by_role("status").filter(has_text="Katalog profilu jest zajęty").wait_for()
            if folder := os.environ.get("JARVO_ZRZUT"):
                page.screenshot(path=str(Path(folder) / f"starszy-opis-{jezyk}.png"))
            # właściciel zepsuł plik: komunikat od razu i po próbie dodania, plik bez zmian
            zepsuty = plik.read_text(encoding="utf-8").replace("]", "", 1)
            plik.write_text(zepsuty, encoding="utf-8")
            page.reload()
            alarm = page.get_by_role("alert")
            alarm.filter(has_text="Popraw plik" if pl else "Fix the file").wait_for()
            assert str(plik) in alarm.inner_text()
            wypelnij("Drugi Agent", "druga firma")
            alarm.filter(has_text="Popraw plik" if pl else "Fix the file").wait_for()
            page.wait_for_function("!document.querySelector('form button[type=submit]').disabled")
            assert plik.read_text(encoding="utf-8") == zepsuty
            assert page.locator("form").evaluate("e => e.scrollWidth <= e.clientWidth && e.getBoundingClientRect().right <= innerWidth")
            if os.environ.get("AGENT_ZRZUT") and pl:
                alarm.scroll_into_view_if_needed()
                page.screenshot(path=os.environ["AGENT_ZRZUT"])
            # po poprawce wszystko wraca
            plik.write_text(zepsuty.rstrip().removesuffix("}") + "]}\n", encoding="utf-8")
            page.reload()
            page.get_by_text("@futuredoze").wait_for()
            assert not page.get_by_role("alert").count() and not bledy
        finally:
            przegladarka.close()
