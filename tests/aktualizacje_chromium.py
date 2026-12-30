"""Uruchamiany osobno przez pytest: Aktualizacje i poranny brief w prawdziwym Chromium na telefonie (PL) i komputerze (EN).
Playwright, uvicorn oraz pakiety react i react-dom 18 w NODE_MODULES; trasy, bazy i kolejka prac prawdziwe
(tests/test_aktualizacje.py). AKT_ZRZUTY=<katalog>: zrzuty widoków do obejrzenia."""
import json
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
from playwright.sync_api import expect, sync_playwright

import test_aktualizacje as T
from conftest import REPO
from hqbuild import pakiety_css
from test_aktualizacje import czas, decyzja, p  # noqa: F401

NAZWY = {"jarvo": ("Jarvo", "Jarvo"), "jarvo-hacker": ("Hacker", "Hackathon hunter: contests"), "jarvo-web": ("Web", "Web: sites")}


@pytest.fixture
def adres(p):  # noqa: F811
    web, node = REPO / "hq" / "web", Path(os.environ["NODE_MODULES"])
    js = "\n;".join(x.read_text(encoding="utf-8") for x in (
        web / "vendor/htm.umd.js", node / "react/umd/react.production.min.js", node / "react-dom/umd/react-dom.production.min.js"))
    js += "\n;window.__HERMES_PLUGIN_SDK__ = {React:window.React,hooks:window.React}; (function(){\n"
    js += "\n".join(x.read_text(encoding="utf-8") for x in sorted((web / "src").glob("*.js")) if x.name != "90-app.js")
    rozmowcy = [{"klucz": f"f:{k}", "cel": k, "nazwa": n, "nazwa_en": en, "watek_id": p.watek(k), "zaplecze": "hermes"}
                for k, (n, en) in NAZWY.items()]
    js += f"""
sklep.ustaw((s) => ({{ ...s, rozmowcy: {json.dumps(rozmowcy)}, agenci: {json.dumps({k: {"name": k, "nazwa": n} for k, (n, _) in NAZWY.items()})} }}));
function Widok() {{ return React.createElement('div', {{className: 'j-glowna', style: {{height: '100vh'}}}},
  React.createElement(Aktualizacje, {{trasa: useTrasa()}}), React.createElement(Toasty)); }}
ReactDOM.createRoot(document.querySelector('main')).render(React.createElement(Widok));
}})();"""
    app = FastAPI()
    app.mount("/api/plugins/jarvo-hq", p.c.app)
    app.mount("/kroje", StaticFiles(directory=web / "fonts/tars"))
    css = pakiety_css((web / "style.css").read_text(encoding="utf-8"))

    @app.get("/")
    def indeks():
        return HTMLResponse('<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width"><style>body{margin:0}</style>'
                            '<link rel="icon" href="data:,"><link rel="stylesheet" href="/styl"><main class="jarvo-app"></main>'
                            '<script src="/widok"></script>')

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
            yield f"http://127.0.0.1:{gniazdo.getsockname()[1]}/"
        finally:
            serwer.should_exit = True
            watek.join(timeout=5)


FAKTURA = {"pl": "Zapłacić fakturę hostingu 49 zł?", "en": "Pay the hosting invoice of 49 PLN?"}
APARAT = {"pl": "Kupić aparat za 900 zł?", "en": "Buy the camera for 900 PLN?"}


def poranek(p):  # noqa: F811
    """Wczorajszy nieprzejrzany brief, a dziś pytanie od Weba, dobra wiadomość od Hackera i główny brief."""
    p.teraz = czas(8.5, 23)
    p.raport("SEDNO: Spokojny dzień.\n\nNic nie trzeba robić.", "jarvo-hacker")
    p.redaguj(T.PUSTO)
    p.a.zapisz_brief()
    p.teraz = czas(8.5)
    p.raport(f"SEDNO: Hosting czeka na zapłatę.\n\nSklep Piekarni działał całą noc bez przerwy.\n\nDo decyzji:\n1. {FAKTURA['pl']}", "jarvo-web", ts=p.teraz - 300)
    p.raport("SEDNO: Piekarnia ma nowy cennik.\n\nCennik ma 12 pozycji.", "jarvo-hacker", ts=p.teraz - 200)
    p.raport("SEDNO: Brief B-2026-12-24.\n\nDziś w planie jest wysyłka paczek o 14:00.", "jarvo", ts=p.teraz - 100)
    karta = decyzja(FAKTURA["pl"])["karty"][0]
    karta["tytul"] = {"pl": "Faktura za hosting", "en": "Hosting invoice"}
    karta["pytania"][0].update(en=FAKTURA["en"], po_tak={"pl": "Web zrobi przelew.", "en": "Web will make the transfer."})
    p.redaguj({"karty": [karta, {"rodzaj": "gotowe", "tytul": {"pl": "Piekarnia ma nowy cennik", "en": "The bakery has new prices"},
                                 "zdania": [{"pl": "Piekarnia ma nowy cennik.", "en": "The bakery has new prices.", "z": ["W2"]}]}]})
    p.a.zapisz_brief()


def otworz(b, adres, p, jezyk, szerokosc):  # noqa: F811
    kontekst = b.new_context(viewport={"width": szerokosc, "height": 860}, timezone_id="Europe/Warsaw", has_touch=szerokosc < 500,
                             locale="pl-PL" if jezyk == "pl" else "en-GB")
    st = kontekst.new_page()
    st.set_default_timeout(9000)
    st.clock.set_fixed_time(p.teraz)
    st.add_init_script(f"localStorage.setItem('hermes-locale', '{jezyk}')")
    bledy = []
    st.on("pageerror", lambda e: bledy.append(str(e)))
    st.goto(adres + "#/aktualizacje")
    return st, bledy


def zrzut(st, nazwa):
    if katalog := os.environ.get("AKT_ZRZUTY"):
        st.screenshot(path=str(Path(katalog) / f"{nazwa}.png"), full_page=True, animations="disabled")


def sprawdz_uklad(st, szerokosc):
    """Nic nie wystaje w bok, przyciski mają co najmniej 44 px, a treść stoi na środku."""
    assert st.evaluate("document.documentElement.scrollWidth <= innerWidth")
    male = st.evaluate("""[...document.querySelectorAll('.j-rap button, .j-rap a.j-btn, .j-rap summary')].filter((e) => e.checkVisibility() && (!e.closest('.j-gora') || e.closest('.j-rap-nawig')))
      .map((e) => [e.textContent.trim(), e.getBoundingClientRect().height]).filter(([, h]) => h < 43.5)""")
    assert not male, male
    if szerokosc > 1000:
        odstep = st.evaluate("""(() => { const e = document.querySelector('.j-brief-agent, .j-brief-gl, .j-akt-lista'), r = e.getBoundingClientRect(),
          s = getComputedStyle(e); return [r.left + parseFloat(s.paddingLeft), innerWidth - r.right + parseFloat(s.paddingRight)]; })()""")
        assert abs(odstep[0] - odstep[1]) < 16 and odstep[0] >= 24, odstep


@pytest.mark.parametrize("jezyk", ["pl", "en"])
@pytest.mark.parametrize("proba", ["filtr", "operator", "kolejnosc"])
def test_kalendarz_historia(p, adres, jezyk, proba):  # noqa: F811
    """Znak i liczba dotyczą widocznych wpisów. Zmiana filtra i spóźniona odpowiedź nie zmieniają wybranego dnia."""
    pl = jezyk == "pl"
    for dzien in (21, 22):
        p.raport(f"SEDNO: Poranek {dzien}.\n\nPlan {dzien}.", "jarvo", ts=czas(8, dzien))
        p.raport(f"Awaria {dzien}.", "jarvo-hacker", ts=czas(9, dzien), blad=True)
        p.raport(f"Sklep {dzien}.", "jarvo-web", ts=czas(10, dzien))
        with p.a._lock, p.a._baza() as db:
            db.execute("INSERT INTO raporty (id, profil, rodzaj, nazwa, ts, tekst, blad) "
                       "VALUES (?, 'operator', 'praca', 'audyt', ?, ?, 0)",
                       (f"praca/{dzien}", czas(11, dzien), f"Audyt {dzien}."))
    with sync_playwright() as pw:
        b = pw.chromium.launch(executable_path=os.environ.get("CHROME") or shutil.which("chromium"))
        try:
            st = b.new_page(viewport={"width": 1440, "height": 900}, timezone_id="America/New_York",
                            storage_state={"cookies": [], "origins": [{"origin": adres.rstrip("/"),
                                            "localStorage": [{"name": "hermes-locale", "value": jezyk}]}]})
            st.clock.set_fixed_time(p.teraz)
            st.goto(adres + "#/aktualizacje/historia/2026-12-21")
            pierwszy = st.locator('[data-dzien="2026-12-21"]')
            drugi = st.locator('[data-dzien="2026-12-22"]')
            brief = st.locator(".j-brief-cale")
            expect(brief).to_contain_text("Plan 21.")
            if proba == "operator":
                st.locator(".j-rap-f.is-techniczny").click()
                expect(st.locator(".j-rap-lista")).to_contain_text("Audyt 21.")
                expect(pierwszy).to_have_attribute("aria-pressed", "true")
            elif proba == "filtr":
                assert drugi.locator(".j-kal-brief.is-arch").count() == 1
                assert "is-blad" in drugi.get_attribute("class")
                awaria = "rutyna się nie udała" if pl else "a routine failed"
                assert awaria in drugi.get_attribute("aria-label")
                st.locator(".j-rap-f", has_text="WEB").click()
                expect(st.locator(".j-brief-dzien")).to_have_count(0)
                assert "is-blad" not in drugi.get_attribute("class") and not drugi.locator(".j-kal-brief").count()
                assert awaria not in drugi.get_attribute("aria-label")
                assert ("1 wpis" if pl else "1 post") in drugi.get_attribute("aria-label")
                drugi.click()
                expect(st.locator("[data-raport]")).to_have_count(1)
                expect(st.locator("[data-raport]")).to_contain_text("Sklep 22.")
            else:
                # Nie zmieniamy treści odpowiedzi. Starsze żądanie dochodzi do serwera dopiero po powrocie na 21.
                url = "**/aktualizacje/brief/2026-12-22"
                zatrzymane = []
                st.route(url, lambda trasa: zatrzymane.append(trasa))
                with st.expect_request(url):
                    drugi.click()
                with st.expect_response("**/aktualizacje/brief/2026-12-21") as powrot:
                    pierwszy.click()
                powrot.value.finished()
                with st.expect_response(url) as spozniona:
                    zatrzymane[0].continue_()
                spozniona.value.finished()
                st.evaluate("() => new Promise(ok => requestAnimationFrame(() => requestAnimationFrame(() => ok(true))))")
                assert "Plan 21." in brief.inner_text()
                assert "Sklep 21." in st.inner_text(".j-rap-lista")
        finally:
            b.close()


@pytest.mark.parametrize("jezyk,szerokosc", [("pl", 390), ("en", 1280)])
def test_brief_od_gazety_do_historii(p, adres, jezyk, szerokosc):  # noqa: F811
    pl = jezyk == "pl"
    poranek(p)
    slowa = "Zapłać, ale z konta firmowego" if pl else "Pay it from the company account"
    with sync_playwright() as pw:
        b = pw.chromium.launch(executable_path=os.environ.get("CHROME") or shutil.which("chromium"))
        try:
            st, bledy = otworz(b, adres, p, jezyk, szerokosc)
            st.get_by_role("heading", name="Gotowy na poranny brief?" if pl else "Ready for your morning brief?").wait_for()
            zrzut(st, f"gazeta-{jezyk}")
            assert st.locator(".j-brief-jarvo").evaluate("e => e.complete && e.naturalWidth > 0")
            assert ("2 agentów, 1 pytanie" if pl else "2 agents, 1 question") in st.inner_text(".j-brief-witaj")
            assert st.locator('[data-brief="2026-12-23"]').inner_text() == ("23.12" if pl else "23 Dec")
            # raporty briefu się nie wczytały: powód i „Ponów”, a „Dalej” czeka
            st.route("**/aktualizacje/brief/2026-12-24", lambda r: r.fulfill(status=503, content_type="application/json", body=json.dumps(
                {"blad": {"kod": "archiwum", "komunikat": "Archiwum raportów jest niedostępne.", "komunikat_en": "The report archive is unavailable."}})))
            st.reload()
            st.locator("[data-brief-start]").click()
            st.get_by_text("Archiwum raportów jest niedostępne." if pl else "The report archive is unavailable.").wait_for()
            expect(st.locator("[data-brief-dalej]")).to_be_disabled()
            st.unroute("**/aktualizacje/brief/2026-12-24")
            st.get_by_role("button", name="Spróbuj ponownie" if pl else "Try again").click()

            # ekran agenta: pytanie z przyciskami, „Cofnij” oddaje wpisany tekst, raport w całości bez wychodzenia
            st.get_by_role("heading", name="Web", exact=True).wait_for()
            karta = st.locator(".j-akt", has_text="Faktura za hosting" if pl else "Hosting invoice")
            assert ("Po „Tak”: Web zrobi przelew." if pl else "After “Yes”: Web will make the transfer.") in karta.inner_text()
            sprawdz_uklad(st, szerokosc)
            karta.get_by_role("button", name="Napisz" if pl else "Write").click()
            karta.get_by_role("textbox").fill(slowa)
            karta.get_by_role("button", name="Wyślij" if pl else "Send", exact=True).click()
            karta.get_by_role("button", name="Cofnij" if pl else "Undo").click()
            assert karta.get_by_role("textbox").input_value() == slowa and not p.wpisy("jarvo-web")
            karta.get_by_role("button", name="Wyślij" if pl else "Send", exact=True).click()
            raport = st.locator(".j-brief-rap details").first
            raport.locator("summary").click()
            raport.get_by_text("Sklep Piekarni działał całą noc bez przerwy.").wait_for()
            assert ("Oryginał" in st.inner_text(".j-brief-rap")) is False if pl else "Original in Polish" in st.inner_text(".j-brief-rap")
            zrzut(st, f"brief-{jezyk}")
            for _ in range(40):
                if p.wpisy("jarvo-web"):
                    break
                st.wait_for_timeout(250)
            wpis, = p.wpisy("jarvo-web")
            assert wpis["tekst"].endswith(slowa) and FAKTURA[jezyk] in wpis["tekst"]
            assert karta.count() == 1                                # brief czeka na „Dalej”, a nie przeskakuje sam

            # przerwany wraca w to samo miejsce, wiadomość bez pytania znika po przejściu dalej
            st.locator("[data-brief-dalej]").click()
            st.get_by_role("heading", name="Hacker" if pl else "Hackathon hunter", exact=True).wait_for()
            assert not bledy, bledy
            # Nowy kontekst nie dziedziczy pamięci karty ani jej lokalnego postępu.
            st, bledy = otworz(b, adres, p, jezyk, szerokosc)
            st.get_by_role("button", name="Dokończ od ekranu 2 z 3" if pl else "Continue from screen 2 of 3").click()
            st.get_by_text("Piekarnia ma nowy cennik." if pl else "The bakery has new prices", exact=False).first.wait_for()
            st.locator("[data-brief-dalej]").click()
            st.get_by_text("Dziś w planie jest wysyłka paczek o 14:00.").wait_for()
            st.get_by_role("heading", name="To wszystko na dziś" if pl else "That’s all for today").wait_for()
            assert slowa in st.inner_text(".j-brief-fin")
            sprawdz_uklad(st, szerokosc)
            st.route("**/aktualizacje/brief", lambda r: r.fulfill(status=503, content_type="application/json", body=json.dumps(
                {"blad": {"kod": "archiwum", "komunikat": "Nie zapisano postępu.", "komunikat_en": "Progress not saved."}})))
            st.locator("[data-brief-dalej]").click()
            odmowa = st.get_by_role("alert").get_by_text("Nie zapisano postępu." if pl else "Progress not saved.")
            expect(odmowa).to_be_visible()
            expect(st.locator(".j-brief-fin")).to_be_visible()
            assert not p.brief()["koniec"]
            zrzut(st, f"ponowienie-{jezyk}")
            st.unroute("**/aktualizacje/brief")
            st.locator("[data-brief-dalej]").click()
            st.locator(".j-akt-zdanie").wait_for()
            assert odmowa.count() == 0 and p.brief()["koniec"]
            lista = st.inner_text(".j-akt-lista")
            assert ("Web zaraz zacznie" if pl else "Web is about to start") in lista
            assert ("23.12" if pl else "23 Dec") in lista
            assert ("Piekarnia ma nowy cennik" if pl else "The bakery has new prices") not in st.inner_text(".j-akt-g")
            sprawdz_uklad(st, szerokosc)
            zrzut(st, f"lista-{jezyk}")

            # agent skończył: wynik na tej samej karcie, a w Historii brief dnia z odpowiedzią i wynikiem
            p.skoncz("Zapłacone z konta firmowego.", "jarvo-web")
            st.reload()
            st.get_by_text("Zapłacone z konta firmowego").first.wait_for()
            st.locator("[data-historia]").click()
            st.get_by_role("heading", name="Brief dnia" if pl else "Brief of the day").wait_for()
            dzien = st.inner_text(".j-brief-dzien")
            assert slowa in dzien and ("Przejrzany" if pl else "Reviewed") in dzien
            zrzut(st, f"historia-{jezyk}")
            if szerokosc < 1000:
                st.locator(".j-rap-data").click()
            for znak in (("brief przejrzany", "brief nieprzejrzany", "brief z archiwum raportów", "rutyna się nie udała") if pl else
                         ("brief reviewed", "brief not reviewed", "brief from the report archive", "a routine failed")):
                assert znak in st.inner_text(".j-kal-opis")
            st.locator('[data-dzien="2026-12-23"]').click()
            st.locator("[data-brief-ekrany]").click()                # starszy brief z kalendarza jako ekrany
            st.get_by_role("heading", name="Główny brief" if pl else "The main brief").wait_for()
            assert not bledy, bledy
        except Exception:
            print(st.inner_text("body")[:2500], bledy)
            raise
        finally:
            b.close()


@pytest.mark.parametrize("jezyk,szerokosc", [("pl", 390), ("en", 1280)])
def test_wynik_pierwszej_odpowiedzi_przy_drugim_otwartym_pytaniu(p, adres, jezyk, szerokosc):  # noqa: F811
    p.raport(f"Do decyzji:\n1. {FAKTURA['pl']}\n2. {APARAT['pl']}", "jarvo-web")
    karta = decyzja(FAKTURA["pl"])["karty"][0]
    karta["pytania"][0]["en"] = FAKTURA["en"]
    karta["pytania"].append({**karta["pytania"][0], **APARAT})
    p.redaguj({"karty": [karta]})
    k, = p.lista()["wierzch"]
    assert len(k["pytania"]) == 2
    p.odpowiedz(k, odp="nie", tekst="Nie.", pytania=[FAKTURA["pl"]]).raise_for_status()
    with sync_playwright() as pw:
        b = pw.chromium.launch(executable_path=os.environ.get("CHROME") or shutil.which("chromium"))
        try:
            st, bledy = otworz(b, adres, p, jezyk, szerokosc)
            karta = st.locator(f'[data-sprawa="{k["id"]}"]')
            expect(karta.locator(".j-akt-praca")).to_contain_text("Web")
            p.skoncz("Hosting: anulowano." if jezyk == "pl" else "Hosting cancelled.", "jarvo-web")
            st.reload()
            expect(karta.locator(".j-akt-wynik")).to_contain_text("Hosting")
            expect(karta).to_contain_text(APARAT[jezyk])
            assert not bledy and len(p.wpisy("jarvo-web")) == 1
            sprawdz_uklad(st, szerokosc)
            zrzut(st, "czesciowa-" + jezyk)
        finally:
            b.close()


@pytest.mark.parametrize("jezyk,szerokosc", [("pl", 390), ("en", 1280)])
def test_powod_porazki_widac_na_liscie_zleconych(p, adres, jezyk, szerokosc):  # noqa: F811
    pl = jezyk == "pl"
    pytanie = "Czy zapisać nas na Sarvam?" if pl else "Should Hacker sign us up for Sarvam?"
    powod = "Skrzynka jest pełna" if pl else "The mailbox is full"
    T.polecenie(p, pytanie)
    p.teraz += 60
    p.skoncz(("WYNIK 1: nie udało się | " if pl else "RESULT 1: failed | ") + powod)
    with sync_playwright() as pw:
        b = pw.chromium.launch(executable_path=os.environ.get("CHROME") or shutil.which("chromium"))
        try:
            st, bledy = otworz(b, adres, p, jezyk, szerokosc)
            st.locator("summary", has_text="Agenci rozstrzygają sami" if pl else "Agents decide these themselves").click()
            expect(st.locator(".j-akt-zlec-l em")).to_contain_text(powod)
            sprawdz_uklad(st, szerokosc)
            zrzut(st, "przyczyna-" + jezyk)
            assert not bledy
        finally:
            b.close()


def test_lista_odpowiedz_po_zamknieciu_karty_i_gest(p, adres):  # noqa: F811
    p.raport(f"Do decyzji:\n1. {FAKTURA['pl']}", "jarvo-web")
    p.redaguj(decyzja(FAKTURA["pl"], tytul="Faktura za hosting"))
    p.raport(f"Do decyzji:\n1. {APARAT['pl']}", "jarvo-hacker")
    p.redaguj(decyzja(APARAT["pl"], tytul="Aparat do sklepu"))
    with sync_playwright() as pw:
        b = pw.chromium.launch(executable_path=os.environ.get("CHROME") or shutil.which("chromium"))
        try:
            st, bledy = otworz(b, adres, p, "pl", 390)
            st.get_by_text("2 pytania czekają na Ciebie").wait_for()
            # palcem w lewo: karta odłożona do jutra, a „Cofnij” przywraca ją z pytaniem
            karta = st.locator(".j-akt", has_text="Aparat do sklepu")
            r = karta.bounding_box()
            cdp, y = st.context.new_cdp_session(st), r["y"] + 60
            for typ, x in (("touchStart", 330), ("touchMove", 250), ("touchMove", 150), ("touchMove", 120), ("touchEnd", None)):
                cdp.send("Input.dispatchTouchEvent", {"type": typ, "touchPoints": [] if x is None else [{"x": x, "y": y}]})
            st.locator(".j-akt-slad", has_text="Odłożone do 25 gru 07:00").wait_for()
            zrzut(st, "odlozone-pl")
            st.locator(".j-akt-slad").get_by_role("button", name="Cofnij").click()
            st.get_by_text("2 pytania czekają na Ciebie").wait_for()
            # odpowiedź i zaraz zamknięcie strony: dochodzi mimo 5 s na „Cofnij”
            karta = st.locator(".j-akt", has_text="Faktura za hosting")
            karta.get_by_role("button", name="Odpowiedz").click()
            karta.locator("[data-odp=tak]").click()
            karta.get_by_text("Wyślę za chwilę do: Web").wait_for()
            assert not p.wpisy("jarvo-web")
            st.goto(adres + "styl")
            for _ in range(20):
                if p.wpisy("jarvo-web"):
                    break
                st.wait_for_timeout(100)
            wpis, = p.wpisy("jarvo-web")
            assert wpis["tekst"].endswith("\n\nTak.") and len(p.przebiegi("jarvo-web")) == 1
            assert not bledy, bledy
        except Exception:
            print(st.inner_text("body")[:2500], bledy)
            raise
        finally:
            b.close()


@pytest.mark.parametrize("jezyk", ["pl", "en"])
def test_zamkniecie_karty_z_dwiema_odpowiedziami(p, adres, jezyk, monkeypatch):  # noqa: F811
    pary = [("jarvo-web", FAKTURA), ("jarvo-hacker", APARAT)]
    for profil, pytanie in pary:
        p.raport(f"Do decyzji:\n1. {pytanie['pl']}", profil)
        karta = decyzja(pytanie["pl"])["karty"][0]
        karta["pytania"][0]["en"] = pytanie["en"]
        p.redaguj({"karty": [karta]})
    obie = threading.Event()
    nadaj = p.hub.nadaj

    def po_zapisie(typ, dane, *args, **kwargs):
        wynik = nadaj(typ, dane, *args, **kwargs)
        if typ == "raporty.licznik" and dane.get("lista") and len(p.a.aktualizacje()["w_toku"]) == 2:
            obie.set()
        return wynik

    monkeypatch.setattr(p.hub, "nadaj", po_zapisie)
    with sync_playwright() as pw:
        b = pw.chromium.launch(executable_path=os.environ.get("CHROME") or shutil.which("chromium"))
        try:
            st, bledy = otworz(b, adres, p, jezyk, 390)
            for k in p.lista()["wierzch"]:
                karta = st.locator(f'[data-sprawa="{k["id"]}"]')
                karta.get_by_role("button", name="Odpowiedz" if jezyk == "pl" else "Reply").click()
                karta.locator("[data-odp=nie]").click()
            assert all(not p.wpisy(profil) for profil, _ in pary)
            st.close(run_before_unload=True)
            assert obie.wait(5) and not bledy, bledy
            for profil, pytanie in pary:
                wpis, = p.wpisy(profil)
                assert pytanie[jezyk] in wpis["tekst"] and len(p.przebiegi(profil)) == 1
            assert [k["pytania"][0]["odp"] for k in p.lista()["w_toku"]] == ["nie", "nie"]
        finally:
            b.close()


@pytest.mark.parametrize("jezyk", ["pl", "en"])
def test_za_dluga_odpowiedz_zostaje_w_polu(p, adres, jezyk):  # noqa: F811
    k = T.z_faktura(p)
    with sync_playwright() as pw:
        b = pw.chromium.launch(executable_path=os.environ.get("CHROME") or shutil.which("chromium"))
        try:
            st, bledy = otworz(b, adres, p, jezyk, 390)
            karta = st.locator(f'[data-sprawa="{k["id"]}"]')
            karta.get_by_role("button", name="Odpowiedz" if jezyk == "pl" else "Reply").click()
            karta.get_by_role("button", name="Napisz" if jezyk == "pl" else "Write").click()
            pole = karta.locator("textarea")
            tekst = ("Numer zamówienia z piątku. " if jezyk == "pl" else "Friday order reference. ") * 180
            pole.fill(tekst[:4000] + "x")
            pole.press("Control+Enter")
            expect(pole).to_have_value(tekst[:4000] + "x")
            expect(karta.get_by_role("alert")).to_contain_text("Skróć" if jezyk == "pl" else "Shorten")
            expect(karta.locator('[type="submit"]')).to_be_disabled()
            zrzut(st, "limit-" + jezyk)
            pole.fill(tekst[:3999] + "x")
            expect(karta.locator('[type="submit"]')).to_be_enabled()
            expect(karta.get_by_role("alert")).to_have_count(0)
            assert not bledy and not p.wpisy("jarvo-web")
        finally:
            b.close()


@pytest.mark.parametrize("jezyk", ["pl", "en"])
def test_trzy_pelne_odpowiedzi_po_zamknieciu(p, adres, jezyk, monkeypatch):  # noqa: F811
    pary = [("jarvo-web", FAKTURA), ("jarvo-hacker", APARAT), ("jarvo", {"pl": "Kiedy wysyłka?", "en": "When do we ship?"})]
    for profil, pytanie in pary:
        p.raport(f"Do decyzji:\n1. {pytanie['pl']}", profil)
        karta = decyzja(pytanie["pl"])["karty"][0]
        karta["pytania"][0]["en"] = pytanie["en"]
        p.redaguj({"karty": [karta]})
    gotowe = threading.Event()
    nadaj = p.hub.nadaj

    def po_zapisie(typ, dane, *args, **kwargs):
        wynik = nadaj(typ, dane, *args, **kwargs)
        if typ == "raporty.licznik" and dane.get("lista") and len(p.a.aktualizacje()["w_toku"]) == 3:
            gotowe.set()
        return wynik

    monkeypatch.setattr(p.hub, "nadaj", po_zapisie)
    odpowiedzi = {}
    with sync_playwright() as pw:
        b = pw.chromium.launch(executable_path=os.environ.get("CHROME") or shutil.which("chromium"))
        try:
            st, bledy = otworz(b, adres, p, jezyk, 390)
            for i, k in enumerate(p.lista()["wierzch"]):
                karta = st.locator(f'[data-sprawa="{k["id"]}"]')
                karta.get_by_role("button", name="Odpowiedz" if jezyk == "pl" else "Reply").click()
                podpis = ("Podaj", "Tell them") if k["pytania"][0]["dane"] else ("Napisz", "Write")
                karta.get_by_role("button", name=podpis[jezyk == "en"]).click()
                pole = karta.locator("textarea")
                tekst = f"{i}\n\n" + "𐍈" * 3997
                odpowiedzi[k["profil"]] = tekst
                pole.fill(tekst)
                pole.press("Control+Enter")
                expect(karta.locator(".j-akt-odp")).to_be_visible()
            assert len(odpowiedzi) == 3 and not any(p.wpisy(profil) for profil, _ in pary)
            st.close(run_before_unload=True)
            assert gotowe.wait(5) and not bledy, bledy
            for profil, pytanie in pary:
                wpis, = p.wpisy(profil)
                assert wpis["tekst"].endswith("\n\n" + odpowiedzi[profil]) and pytanie[jezyk] in wpis["tekst"]
                assert len(p.przebiegi(profil)) == 1
            assert {k["profil"]: k["pytania"][0]["odp"] for k in p.lista()["w_toku"]} == odpowiedzi
        finally:
            b.close()


@pytest.mark.parametrize("jezyk,szerokosc", [("pl", 360), ("en", 1366)])
def test_rozstrzygniecie_bez_pustego_raportu(p, request, jezyk, szerokosc):  # noqa: F811
    pytania = ["Czy zapisać nas na Pulsar?", "Czy zapisać nas na Kalipso?"]
    T.polecenie(p, *pytania)
    p.teraz = czas(8.5)
    p.a.zapisz_brief()
    p.teraz += 300
    p.skoncz("Oba zgłoszenia zapisane.\n\nWYNIK 1: zrobione\nWYNIK 2: zrobione")
    p.otworz()
    adres_panelu = request.getfixturevalue("adres")  # po restarcie dopiero nowa aplikacja ma otwartą bazę
    with sync_playwright() as pw:
        b = pw.chromium.launch(executable_path=os.environ.get("CHROME") or shutil.which("chromium"))
        try:
            st, bledy = otworz(b, adres_panelu, p, jezyk, szerokosc)
            st.locator(".j-brief-witaj .j-link").first.click()
            st.locator("[data-historia]").click()
            raport = st.locator(".j-brief-dzien .j-brief-rap")
            raport.locator(".j-brief-los-k").first.wait_for()
            assert all(raport.inner_text().count(t) == 1 for t in pytania)
            assert raport.locator(".j-brief-rap-c").count() == 0
            czasy = raport.locator(".j-brief-los-k").all_inner_texts()
            assert len(czasy) == 2 and all("08:35" in t for t in czasy)
            zrzut(st, f"rozstrzygniecie-{jezyk}")
            assert not bledy
        finally:
            b.close()


def test_historia_szeroko_ma_pelne_zdania(p, adres):  # noqa: F811
    """Punkt streszczenia jest skrócony do kilku słów; wybrany wpis po prawej mówi całe zdanie. Historia stoi tam, gdzie lista."""
    zdanie = "sklep Piekarni działa od rana, a zamówienia na święta przyjmuje do dwudziestej drugiej godziny włącznie"
    p.raport(f"SEDNO: Sklep działa.\n• stan: {zdanie}\n\nReszta bez zmian.", "jarvo-web")
    with sync_playwright() as pw:
        b = pw.chromium.launch(executable_path=os.environ.get("CHROME") or shutil.which("chromium"))
        try:
            st, bledy = otworz(b, adres, p, "pl", 1500)
            st.locator("[data-historia]").wait_for()
            gora = st.locator(".j-gora").bounding_box()
            assert gora["y"] == pytest.approx(0, abs=0.5)
            st.locator("[data-historia]").click()
            st.locator(".j-rap.is-historia").wait_for()
            assert st.locator(".j-gora").bounding_box() == pytest.approx(gora, abs=0.5)
            st.locator(".j-rap-pelny").wait_for()
            assert zdanie in st.inner_text(".j-rap-pelny")
            assert st.locator(".j-gora").bounding_box() == pytest.approx(gora, abs=0.5)
            assert st.evaluate("document.documentElement.scrollWidth <= innerWidth") and not bledy
        except Exception:
            print(st.inner_text("body")[:2500], bledy)
            raise
        finally:
            b.close()
