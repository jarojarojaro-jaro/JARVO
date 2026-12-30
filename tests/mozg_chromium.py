"""Mózg w prawdziwym Chromium na prawdziwych trasach (jarvo-wiedza, strumień i silnik panelu), telefon i komputer, po polsku
i angielsku: spis tematów i działów, pierwsze dotknięcie i szukanie przed mapą, zmiany bez przeładowania (także z przerwy
w sieci), pełna notatka zasad i zapis pamięci, gdy kontrola wpisów nie odpowiada.

Uruchamiany osobno przez pytest: Chromium w CHROME, Playwright, uvicorn oraz react i react-dom 18 w NODE_MODULES.
MOZG_ZRZUTY=<katalog> zapisuje obrazy."""
from urllib.parse import quote
import os
import shutil
import socket
import subprocess
import sys
import threading
import types
from pathlib import Path

import pytest
import uvicorn
from fastapi import APIRouter, FastAPI
from fastapi.responses import HTMLResponse, Response
from playwright.sync_api import expect, sync_playwright

from conftest import REPO, load_script
from hqbuild import pakiety_css
from test_aplikacja import swiat  # noqa: F401 - fixture
from test_mozg_spis import api_wiedzy, ustaw_skaner, zasiej_zasady

MZ = load_script("hq/plugin/mozg_zrodla.py", "jarvo_chromium_mozg_zrodla")


@pytest.fixture
def mozg(swiat, tmp_path, monkeypatch):  # noqa: F811
    api = api_wiedzy(swiat.home, monkeypatch, "jarvo_chromium_wiedza")
    s = types.SimpleNamespace(lib=api.PANEL.lib, sk=api.PANEL.sk, kontrola=True, sil=swiat.sil,
                              pamiec=swiat.home / "profiles" / "jarvo" / "memories" / "MEMORY.md")

    def skaner(_tekst, scope):
        if not s.kontrola:
            raise RuntimeError("kontrola nie odpowiada")
    ustaw_skaner(monkeypatch, skaner)
    s.panel = api.PANEL
    s.odczyt = threading.Event()
    s.odczyt.set()
    czytaj = api.PANEL.note

    def notatka(sciezka):
        assert s.odczyt.wait(10), "Nie zwolniono odczytu po zapisie"
        return czytaj(sciezka)

    monkeypatch.setattr(api.PANEL, "note", notatka)

    def temat(tytul, tekst, czas, marka=""):
        """Zapis z osobnego procesu, jak z bramy Hermesa."""
        r = subprocess.run([sys.executable, "-c", "import sys\nsys.path[:0] = sys.argv[1:3]\nimport tematy, wiedza as w\n"
                            "_, _, _, root, stan, tytul, tekst, czas, marka = sys.argv\n"
                            "tematy.zapisz(w, w.Skarbiec(root, stan), marka, 'jarvo', 's', czas, tytul, tekst)",
                            str(REPO / "wiedza"), str(REPO / "wiedza" / "plugin"), str(s.sk.root), str(s.sk.stan), tytul, tekst, czas, marka],
                           capture_output=True, text=True, timeout=30)
        assert r.returncode == 0, r.stderr
    s.temat = temat
    dzis = s.lib.dzis()
    temat("Torty", "Ustalam: torty zamawiamy 7 dni wcześniej.", f"{dzis} 08:00:00")
    temat("Ceny", "Ustalam: ceny rosną w lutym.", f"{dzis} 07:00:00", "pola")
    s.sk.zapisz_plik("projekty/panel", s.lib.sklej({"typ": "projekt", "status": "aktualna", "zmieniono": dzis}, "# Panel zamówień\n\nTreść.\n"))
    s.zasady = zasiej_zasady(s.lib, s.sk, tmp_path / "tozsamosc")
    s.lib.synchronizuj_pamiec(s.sk, swiat.home / "profiles" / "jarvo", "jarvo")
    swiat.sil.mozg = MZ.Zmiany(s.sk.root, s.sk.stan)

    web, node = REPO / "hq" / "web", Path(os.environ["NODE_MODULES"])
    zrodla = sorted(p for p in (web / "src").glob("*.js") if p.name < "64")
    js = "\n;".join(p.read_text(encoding="utf-8") for p in (
        web / "vendor/htm.umd.js", node / "react/umd/react.production.min.js", node / "react-dom/umd/react-dom.production.min.js"))
    js += "\n;window.__HERMES_PLUGIN_SDK__ = {React:window.React,hooks:window.React}; (function(){\n"
    js += "\n".join(p.read_text(encoding="utf-8") for p in zrodla)
    js += """
Strumien.start();
ReactDOM.createRoot(document.querySelector('main')).render(React.createElement(MozgWidok));\n})();"""
    css = "\n".join(pakiety_css((web / "style.css").read_text(encoding="utf-8")).values())
    app = FastAPI()

    @app.get("/")
    def indeks():
        return HTMLResponse('<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width">'
                            '<link rel="icon" href="data:,"><link rel="stylesheet" href="/styl">'
                            '<main class="jarvo-app" data-motyw="ciemny"></main><script src="/widok"></script>')

    @app.get("/widok")
    def widok():
        return Response(js, media_type="application/javascript")

    @app.get("/styl")
    def styl():
        return Response(css, media_type="text/css")
    zrodla_mozgu = APIRouter()
    MZ.dolacz(zrodla_mozgu, konfig=tmp_path / "mozg.json")
    app.include_router(zrodla_mozgu, prefix="/api/plugins/jarvo-hq")
    app.include_router(api.router, prefix="/api/plugins/jarvo-wiedza")
    app.router.routes.extend(r for r in (*swiat.k.app.router.routes, *swiat.ka.app.router.routes)
                             if not getattr(r, "path", "").startswith(("/docs", "/openapi", "/redoc")))
    with socket.socket() as gniazdo:
        gniazdo.bind(("127.0.0.1", 0))
        gniazdo.listen()
        serwer = uvicorn.Server(uvicorn.Config(app, log_level="warning", timeout_graceful_shutdown=1))
        watek = threading.Thread(target=serwer.run, kwargs={"sockets": [gniazdo]})
        watek.start()
        s.adres = f"http://127.0.0.1:{gniazdo.getsockname()[1]}/"
        try:
            yield s
        finally:
            swiat.sil.hub.zamknij_wszystkie()
            serwer.should_exit = True
            watek.join(timeout=8)


def _zrzut(st, nazwa):
    if os.environ.get("MOZG_ZRZUTY"):
        katalog = Path(os.environ["MOZG_ZRZUTY"])
        katalog.mkdir(parents=True, exist_ok=True)
        st.screenshot(path=str(katalog / f"{nazwa}.png"))


@pytest.mark.parametrize("jezyk,szerokosc", [("pl", 390), ("en", 1280)])
def test_mozg(mozg, jezyk, szerokosc):
    pl, dzis = jezyk == "pl", mozg.lib.dzis()
    with sync_playwright() as pw:
        b = pw.chromium.launch(executable_path=os.environ.get("CHROME") or shutil.which("chromium"),
                               args=["--use-angle=swiftshader", "--enable-unsafe-swiftshader"])
        kontekst = b.new_context(viewport={"width": szerokosc, "height": 860}, has_touch=szerokosc < 700)
        st = kontekst.new_page()
        try:
            st.set_default_timeout(9000)
            bledy = []
            st.on("pageerror", lambda e: bledy.append(str(e)))
            st.add_init_script(f"localStorage.setItem('hermes-locale','{jezyk}')")

            # graf jeszcze jedzie: pisanie już działa i mówi, na co czeka, a wyniki wchodzą same
            wstrzymane = []
            st.route("**/jarvo-wiedza/graph", lambda r: wstrzymane.append(r))
            st.goto(mozg.adres + "#/mozg")
            pole = st.locator(".j-mozg-szukaj input")
            pole.fill("zamówień")
            expect(st.locator(".j-mozg-czekam")).to_contain_text("Wczytuję notatki" if pl else "Loading notes")
            assert wstrzymane
            st.unroute("**/jarvo-wiedza/graph")      # wstrzymane pytania idą dalej do serwera
            wynik = st.locator("#j-mozg-wyniki li").filter(has_text="Panel zamówień")
            wynik.wait_for()
            wynik.click()
            expect(st.locator("#j-mozg-tytul")).to_have_text("Panel zamówień")

            # spis: tematy nad działami, jedno zdanie; dotknięcie w pierwszej klatce, zanim powstanie płótno mapy
            st.evaluate("location.hash = '#/mozg'")
            st.reload()
            wiersze = st.locator(".j-mozg-tematy a.j-mozg-wiersz")
            wiersze.first.wait_for()
            st.evaluate("window.__bezPrzeladowania = 1")
            assert [w.locator(".j-mozg-wt").inner_text() for w in wiersze.all()] == ["Torty", "Ceny"]
            assert "7 dni wcześniej" in wiersze.nth(0).inner_text() and "[[" not in st.inner_text(".j-mozg-wejscie")
            assert wiersze.nth(1).locator(".j-mozg-wg").inner_text() == "Pola"          # temat marki mówi, czyj jest
            naglowki = [h.inner_text() for h in st.locator(".j-mozg-wejscie h2").all()]
            assert naglowki == (["Główne tematy", "Działy"] if pl else ["Main topics", "Sections"])
            assert ("Kim jest, zasady pracy" if pl else "Who he is, how he works") in st.inner_text(".j-mozg-wejscie")
            _zrzut(st, f"spis-{jezyk}")
            if szerokosc < 700:                  # na telefonie mapa powstaje dopiero po wyjściu ze spisu
                assert st.locator(".j-mozg-mapa canvas").count() == 0
                wiersze.nth(0).tap()
            else:
                wiersze.nth(0).click()
            expect(st.locator(".j-mozg-strona")).to_contain_text("torty zamawiamy 7 dni wcześniej")
            st.locator(".j-mozg-x").click()
            wiersze.first.wait_for()

            # nowy temat, korekta i cofnięcie z innego procesu, bez przeładowania strony
            mozg.temat("Dostawy", "Ustalam: dostawy we wtorki.", f"{dzis} 09:00:00")
            expect(wiersze.first).to_contain_text("dostawy we wtorki")
            mozg.temat("Torty", "Jednak 5 dni wcześniej.", f"{dzis} 10:00:00")
            expect(wiersze.first).to_contain_text("Jednak 5 dni wcześniej")
            wiersze.first.click()                # otwarta notatka też się odświeża, a otwarte części zostają otwarte
            st.locator(".j-mozg-czesc[open]").first.wait_for()
            otwarte = st.locator(".j-mozg-czesc[open]").count()
            mozg.temat("Torty", "Cofam to.", f"{dzis} 11:00:00")
            expect(st.locator(".j-mozg-strona")).to_contain_text("Wycofano, brak obowiązującej decyzji")
            assert st.locator(".j-mozg-czesc[open]").count() == otwarte
            st.locator(".j-mozg-x").click()
            expect(wiersze.first).to_contain_text("Wycofano")

            # zmiana z przerwy w sieci dochodzi po powrocie; nieudane wczytanie mówi, że to stary stan
            kontekst.set_offline(True)
            mozg.temat("Magazyn", "Ustalam: magazyn otwieramy o 6.", f"{dzis} 12:00:00")
            st.wait_for_timeout(2500)
            assert "Magazyn" not in st.inner_text(".j-mozg-wejscie")
            kontekst.set_offline(False)
            expect(wiersze.first).to_contain_text("magazyn otwieramy o 6")
            st.route("**/jarvo-wiedza/graph", lambda r: r.fulfill(status=500, body="{}"))
            mozg.temat("Urlopy", "Ustalam: urlopy w maju.", f"{dzis} 13:00:00")
            uwaga = st.locator(".j-mozg-wejscie .j-mozg-info")
            expect(uwaga).to_contain_text("Nie udało się odświeżyć" if pl else "Could not refresh")
            st.unroute("**/jarvo-wiedza/graph")
            uwaga.get_by_role("button").click()
            expect(wiersze.first).to_contain_text("urlopy w maju")
            expect(uwaga).to_have_count(0)
            assert st.evaluate("window.__bezPrzeladowania") == 1

            # notatka zasad: od pierwszego do ostatniego nagłówka pliku
            st.evaluate("location.hash = '#/mozg?k=jarvo&g=jarvo&o=' + encodeURIComponent('jarvo/zasady pracy')")
            st.locator(".j-mozg-czesc summary", has_text="Cała treść" if pl else "Full text").click()
            strona = st.locator(".j-mozg-strona")
            for n in ("Jak działam", "Szef floty", "Moja mapa (skrót)"):
                assert f"## {n}" in mozg.zasady
                expect(strona).to_contain_text(n)

            # pamięć: kontrola nie odpowiada, więc nic nie zapisano i tekst zostaje; ten sam przycisk zapisuje później
            st.evaluate("location.hash = '#/mozg?k=jarvo&g=jarvo&o=' + encodeURIComponent('jarvo/pamięć jarva')")
            st.get_by_role("button", name="Edytuj" if pl else "Edit").click()
            pola, przed = st.locator(".j-mozg-pam textarea"), mozg.pamiec.read_bytes()
            pola.nth(1).fill("Brief o 08:15")
            mozg.kontrola = False
            zapisz = st.get_by_role("button", name="Zapisz" if pl else "Save", exact=True)
            zapisz.click()
            alarm = st.locator(".j-mozg-pam-blad")
            expect(alarm).to_contain_text("Kontrola bezpieczeństwa wpisów nie odpowiada" if pl else "The entry safety check is not responding")
            _zrzut(st, f"kontrola-{jezyk}")
            assert mozg.pamiec.read_bytes() == przed and pola.nth(1).input_value() == "Brief o 08:15"
            mozg.kontrola = True
            # Potwierdzenie PUT przychodzi przed odczytem nowej treści. Nie wolno pod nim pokazać starej pamięci.
            mozg.odczyt.clear()
            try:
                with st.expect_request("**/jarvo-wiedza/note?*"):
                    zapisz.click()
                expect(st.locator(".j-mozg-strona .j-mozg-info")).to_contain_text("Zapisano" if pl else "Saved")
                expect(st.locator(".j-mozg-strona .j-mozg-skrot")).to_have_count(0)
                expect(st.locator(".j-mozg-strona .j-mozg-czesc")).to_have_count(0)
            finally:
                mozg.odczyt.set()
            st.locator(".j-mozg-czesc summary").first.click()
            expect(st.locator(".j-mozg-strona")).to_contain_text("Brief o 08:15")
            expect(st.locator("#j-mozg-tytul")).to_have_text("Pamięć Jarva" if pl else "Jarvo’s memory")
            expect(st.locator(".j-mozg-czesc summary").first).to_have_text("Wpisy" if pl else "Entries")
            expect(st.locator(".j-mozg-skrot")).to_contain_text("znaków" if pl else "characters")
            st.reload()
            st.get_by_role("button", name="Edytuj" if pl else "Edit").click()
            expect(pola.nth(1)).to_have_value("Brief o 08:15")
            assert "Brief o 08:15" in mozg.pamiec.read_text(encoding="utf-8")

            assert st.evaluate("document.documentElement.scrollWidth <= innerWidth && document.querySelector('.j-mozg').scrollWidth <= innerWidth")
            assert bledy == []
        finally:
            b.close()


@pytest.mark.parametrize("jezyk,szerokosc", [("pl", 390), ("en", 1280)])
def test_niezainstalowany_profil_pokazuje_kopie_bez_edycji(mozg, jezyk, szerokosc):
    nazwa = "agenci/jarvo-ads/pamięć ads"
    fm = {"typ": "tozsamosc", "edycja": "pamiec", "pamiec": "memory", "profil": "jarvo-ads", "status": "aktualna"}
    mozg.sk.zapisz_plik(nazwa, mozg.lib.sklej(fm, "# Pamięć Ads\n\n**Kampania w maju.**\n\n## Plan\n\nDawny plan.\n"))
    spis = mozg.sk.stan / "wiedza-agenci.json"
    spis.write_text('{"jarvo-ads":{"short":"Ads"}}', encoding="utf-8")
    with sync_playwright() as pw:
        b = pw.chromium.launch(executable_path=os.environ.get("CHROME") or shutil.which("chromium"))
        try:
            p = b.new_page(viewport={"width": szerokosc, "height": 860})
            p.add_init_script(f"localStorage.setItem('hermes-locale','{jezyk}')")
            p.goto(mozg.adres + "#/mozg?o=" + quote(nazwa, safe=""))
            expect(p.locator(".j-mozg-kto")).to_have_text("Kopia w skarbcu, tylko do odczytu" if jezyk == "pl" else "Vault copy, read only")
            expect(p.locator(".j-mozg-edytuj")).to_have_count(0)
            p.locator(".j-mozg-czesc summary", has_text="Plan").click()
            expect(p.locator(".j-mozg-strona")).to_contain_text("Dawny plan.")
            if jezyk == "en":
                expect(p.locator("#j-mozg-tytul")).to_have_text("Ads’s memory")
                spis.write_text('{"jarvo-ads":{"short":"Studio"}}', encoding="utf-8")
                expect(p.locator("#j-mozg-tytul")).to_have_text("Studio’s memory", timeout=9000)
            _zrzut(p, f"kopia-{jezyk}")
        finally:
            b.close()


@pytest.mark.parametrize("jezyk,szerokosc", [("pl", 390), ("en", 1280)])
def test_uwaga_nie_ginie_przy_wyjsciu_i_w_trakcie_wysylania(mozg, jezyk, szerokosc):
    pl = jezyk == "pl"
    with sync_playwright() as pw:
        b = pw.chromium.launch(executable_path=os.environ.get("CHROME") or shutil.which("chromium"))
        ctx = b.new_context(viewport={"width": szerokosc, "height": 860}, has_touch=szerokosc < 700)
        ctx.add_init_script(f"localStorage.setItem('hermes-locale','{jezyk}')")
        p = ctx.new_page()
        p.set_default_timeout(5000)
        bledy = []
        p.on("pageerror", lambda e: bledy.append(str(e)))
        p.goto(mozg.adres + "#/mozg")
        p.locator(".j-mozg-szukaj input").fill("zamówień")
        p.locator("#j-mozg-wyniki li").filter(has_text="Panel zamówień").click()
        p.locator(".j-mozg-edytuj").click()
        adres = p.url
        pole = p.locator("#j-mozg-uwaga")
        tekst = "Zmień termin na środę" if pl else "Change the deadline to Wednesday"
        pole.fill(tekst)
        anuluj = p.get_by_role("button", name="Anuluj" if pl else "Cancel", exact=True)
        wroc = p.get_by_role("button", name="Wróć do edycji" if pl else "Keep editing", exact=True)
        for wyjdz in (lambda: pole.press("Escape"), anuluj.click, p.locator(".j-mozg-x").click,
                      p.go_back, p.locator(".j-mozg-okruszki a:visible").last.click):
            wyjdz()
            expect(wroc).to_be_visible()
            wroc.click()
            expect(pole).to_have_value(tekst)
            assert p.url == adres
        czeka = []
        trasa = "**/jarvo-wiedza/remark"
        p.route(trasa, lambda r: czeka.append(r))
        with p.expect_request(trasa):
            pole.press("Control+Enter")
        expect(pole).to_be_disabled()
        expect(anuluj).to_be_disabled()
        p.locator(".j-mozg-x").click()
        expect(pole).to_have_value(tekst)
        czeka[0].fulfill(status=503, json={"blad": {"kod": "zajeta"}})
        expect(pole).to_be_enabled()
        expect(pole).to_have_value(tekst)
        _zrzut(p, f"uwaga-po-odmowie-{jezyk}")
        p.unroute(trasa)
        with p.expect_response(trasa) as wynik:
            pole.press("Control+Enter")
        assert wynik.value.ok
        rel = wynik.value.json()["szkic"]
        tresc = mozg.sk.wczytaj(rel).tresc
        assert tekst in tresc and "[[projekty/panel]]" in tresc
        expect(pole).to_have_count(0)
        p.locator(".j-mozg-x").click()
        expect(p.locator(".j-mozg-strona")).to_have_count(0)
        p.goto(adres)
        p.locator(".j-mozg-edytuj").click()
        pole.fill("Do odrzucenia")
        cel = p.locator(".j-mozg-okruszki a:visible").last
        adres_celu = cel.get_attribute("href")
        cel.click()
        p.get_by_role("button", name="Odrzuć szkic" if pl else "Discard draft", exact=True).click()
        expect(p.locator(".j-mozg-strona")).to_have_count(0)
        assert p.url.endswith(adres_celu)
        assert not bledy
        b.close()


@pytest.mark.parametrize("jezyk,szerokosc", [("pl", 390), ("en", 1280)])
def test_druga_karta_i_spoznione_lustro(mozg, monkeypatch, jezyk, szerokosc):
    pl = jezyk == "pl"
    agent = "jarvo-web"
    (mozg.sk.stan / "wiedza-agenci.json").write_text('{"jarvo-web":{"short":"Web"}}', encoding="utf-8")
    katalog = mozg.panel.dane / "profiles" / agent
    plik = katalog / "memories/MEMORY.md"
    plik.parent.mkdir(parents=True, exist_ok=True)
    plik.write_text("Początek", encoding="utf-8")
    mozg.lib.synchronizuj_pamiec(mozg.sk, katalog, agent)
    nazwa = mozg.panel.pamiec(agent)["memory"]["notatka"]
    url = mozg.adres + "#/mozg?o=" + quote(nazwa, safe="")
    przed = mozg.pamiec.read_bytes()
    trasa = "**/jarvo-wiedza/pamiec?profil=jarvo-web"
    zapisy = "**/jarvo-wiedza/pamiec/memory?profil=jarvo-web"

    def przycisk(p, polska, angielska):
        return p.get_by_role("button", name=polska if pl else angielska, exact=True)

    def pole(p):
        return p.locator(".j-mozg-pam textarea").first

    def wroc(p):
        with p.expect_response(trasa):
            p.evaluate("document.dispatchEvent(new Event('visibilitychange'))")

    with sync_playwright() as pw:
        b = pw.chromium.launch(executable_path=os.environ.get("CHROME") or shutil.which("chromium"))
        ctx = b.new_context(viewport={"width": szerokosc, "height": 860})
        ctx.add_init_script(f"localStorage.setItem('hermes-locale','{jezyk}')")
        bledy = []
        a, druga = ctx.new_page(), ctx.new_page()
        for p in (a, druga):
            p.on("pageerror", lambda e: bledy.append(str(e)))
            p.set_default_timeout(6000)
            p.goto(url)
            przycisk(p, "Edytuj", "Edit").click()
            expect(pole(p)).to_have_value("Początek")
        zapisz = przycisk(druga, "Zapisz", "Save")
        anuluj = przycisk(druga, "Anuluj", "Cancel")
        alarm = druga.locator(".j-mozg-pam-blad")
        # Zmiana w innej karcie: bez szkicu odczyt, ze szkicem ostrzeżenie i nadal stara wersja do PUT.
        pole(a).fill("Zmiana A")
        przycisk(a, "Zapisz", "Save").click()
        expect(a.locator(".j-mozg-strona .j-mozg-info").first).to_contain_text("Zapisano" if pl else "Saved")
        wroc(druga)
        expect(pole(druga)).to_have_value("Zmiana A")
        pole(druga).fill("Drugi szkic")
        druga.route("**/jarvo-wiedza/note?*", lambda r: r.fulfill(status=500, body="{}"))
        przycisk(a, "Edytuj", "Edit").click()
        pole(a).fill("Zmiana B")
        przycisk(a, "Zapisz", "Save").click()
        expect(a.locator(".j-mozg-strona .j-mozg-info").first).to_contain_text("Zapisano" if pl else "Saved")
        wroc(druga)
        expect(alarm).to_contain_text("innym oknie" if pl else "another window")
        expect(pole(druga)).to_have_value("Drugi szkic")
        with druga.expect_response(zapisy) as r:
            zapisz.click()
        assert r.value.status == 409 and "Jarvo" not in alarm.inner_text()
        druga.unroute("**/jarvo-wiedza/note?*")
        przycisk(druga, "Wczytaj ponownie", "Reload").click()
        expect(pole(druga)).to_have_value("Zmiana B")
        szkic = druga.locator("[data-szkic]")
        expect(szkic).to_contain_text("Drugi szkic")
        _zrzut(druga, f"szkic-{jezyk}")
        for wyjdz in (anuluj.click, druga.locator(".j-mozg-x").click, lambda: druga.locator(".j-mozg-strona").press("Escape")):
            wyjdz()
            przycisk(druga, "Wróć do edycji", "Keep editing").click()
            expect(szkic).to_contain_text("Drugi szkic")
        # Po kolejnym konflikcie oba wcześniejsze szkice muszą pozostać dostępne.
        pole(druga).fill("Trzeci szkic")
        przycisk(a, "Edytuj", "Edit").click()
        pole(a).fill("Zmiana C")
        przycisk(a, "Zapisz", "Save").click()
        expect(a.locator(".j-mozg-strona .j-mozg-info").first).to_contain_text("Zapisano" if pl else "Saved")
        wroc(druga)
        expect(alarm).to_contain_text("innym oknie" if pl else "another window")
        przycisk(druga, "Wczytaj ponownie", "Reload").click()
        expect(pole(druga)).to_have_value("Zmiana C")
        expect(szkic).to_have_count(2)
        expect(szkic.first).to_contain_text("Drugi szkic")
        expect(szkic.last).to_contain_text("Trzeci szkic")
        druga.locator(".j-mozg-okruszki a").first.click()
        przycisk(druga, "Wróć do edycji", "Keep editing").click()
        expect(szkic).to_have_count(2)
        _zrzut(druga, f"dwa-konflikty-{jezyk}")
        pole(druga).fill("Wspólna poprawka")
        druga.route(zapisy, lambda r: r.fulfill(status=500, body="{}"))
        zapisz.click()
        expect(alarm).to_contain_text("Nie udało się zapisać" if pl else "Could not save")
        expect(pole(druga)).to_have_value("Wspólna poprawka")
        druga.unroute(zapisy)
        oczekuje = []
        druga.route(zapisy, lambda r: oczekuje.append(r))
        with monkeypatch.context() as m:
            m.setattr(mozg.lib, "synchronizuj_pamiec", lambda *_: {"zajete": True})
            with druga.expect_request(zapisy):
                zapisz.click()
            expect(anuluj).to_be_disabled()
            expect(pole(druga)).to_be_disabled()
            druga.locator(".j-mozg-x").click()
            expect(pole(druga)).to_be_visible()
            oczekuje[0].continue_()
            expect(druga.locator("[data-lustro]")).to_contain_text("synchronizację" if pl else "sync")
            expect(druga.locator(".j-mozg-strona")).to_contain_text("Agent zobaczy" if pl else "The agent will see")
            assert "Wspólna poprawka" == plik.read_text(encoding="utf-8")
            assert "Zmiana C" in mozg.sk.wczytaj(nazwa).tresc
            druga.reload()
            expect(druga.locator("[data-lustro]")).to_be_visible()
            druga.locator(".j-mozg-czesc summary").first.click()
            expect(druga.locator(".j-mozg-strona")).to_contain_text("Wspólna poprawka")
            expect(druga.locator(".j-mozg-strona")).not_to_contain_text("Zmiana C")
            expect(druga.locator("#j-mozg-tytul")).to_have_text("Pamięć: Web" if pl else "Web’s memory")
            expect(druga.locator(".j-mozg-czesc summary").first).to_have_text("Wpisy" if pl else "Entries")
            expect(druga.locator(".j-mozg-skrot")).to_contain_text("1 wpis, 16 z 2200 znaków" if pl else "1 entry, 16 of 2200 characters")
            _zrzut(druga, f"lustro-{jezyk}")
        assert mozg.pamiec.read_bytes() == przed
        mozg.lib.synchronizuj_pamiec(mozg.sk, katalog, agent)
        druga.evaluate("window.dispatchEvent(new Event('online'))")
        expect(druga.locator("[data-lustro]")).to_have_count(0)
        druga.route(trasa, lambda r: r.fulfill(status=500, body="{}"))
        przycisk(druga, "Edytuj", "Edit").click()
        expect(alarm).to_contain_text("wczytać pamięci" if pl else "load the memory")
        anuluj.click()
        expect(druga.locator(".j-mozg-pam")).to_have_count(0)
        druga.locator(".j-mozg-x").click()
        druga.route("**/jarvo-wiedza/graph", lambda r: r.fulfill(status=500, body="{}"))
        druga.goto(mozg.adres + "#/mozg?k=jarvo")
        druga.evaluate("window.dispatchEvent(new Event('online'))")
        expect(druga.locator(".j-mozg-szukaj .j-mozg-info")).to_contain_text("Nie udało się odświeżyć" if pl else "Could not refresh")
        assert not bledy
        b.close()
