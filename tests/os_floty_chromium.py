"""Uruchamiany osobno przez pytest: Oś floty w prawdziwym Chromium na telefonie i komputerze, po polsku i angielsku.
Playwright, uvicorn oraz pakiety react i react-dom 18 w NODE_MODULES; trasy i bazy prawdziwe (tests/test_flota_obraz.py)."""
import json
import os
import shutil
import socket
import sqlite3
import threading
import time
import types
from pathlib import Path

import pytest
import uvicorn
from fastapi import APIRouter, FastAPI
from fastapi.responses import HTMLResponse, Response
from fastapi.staticfiles import StaticFiles
from playwright.sync_api import expect, sync_playwright

import test_flota_obraz as F
from conftest import REPO
from hqbuild import pakiety_css

GB = 1 << 30
ZRODLA = ["00-base", "02-sklep", "03-trasa", "04-i18n", "05-skroty", "06-tokeny", "07-sciezki", "10-api", "11-strumien", "13-markdown",
          "14-czas", "15-os", "16-akcje", "20-ui", "21-ikony", "32-wiadomosc", "37-podagenci", "64-raporty", "65-os-floty", "65-os-teraz"]


@pytest.fixture
def os_(tmp_path, monkeypatch, request):
    s = F.Swiat(tmp_path)
    t = time.time()
    monkeypatch.setattr(F, "T", t - 5000)
    s.sesja_omp("claude-opus-5-6")
    plik = s.jarvo / "konfig" / "sesje.json"
    sesje = json.loads(plik.read_text(encoding="utf-8"))
    sesje["kernel"] = {"nazwa": "Kernel", "skrzynka": str(tmp_path / "kernel" / "skrzynka"),
                       "panel": {"zaplecze": "omp", "sesje": str(tmp_path / "kernel" / "sesje"), "sesja": "abcdef123456"}}
    plik.write_text(json.dumps(sesje), encoding="utf-8")
    (s.jarvo / "konfig" / "flota-maszyny.json").write_text(json.dumps({"maszyny": [
        {"id": f"f{i}", "nazwa": f"flota-0{i}", "ciezka": True, "rdzenie": 4} for i in range(1, 5)]
        + [{"id": "gpu", "nazwa": "GPU 7900 XTX"}]}), encoding="utf-8")
    miejsce = F.OBR._obok("flota_miejsce")
    miejsce.zapisz(s.state / miejsce.PLIK_REZERWACJI, {"lista": [{"maszyna": "f1", "od": t, "rdzenie": 4}]})
    miejsce.zapisz(s.state / "flota-zdalne.json", {"at": t, "maszyny": {
        "f1": {"stan": "suspended", "at": t, "widziana": t},
        "f2": {"stan": "running", "cpu": 25, "rdzenie": 4, "at": t, "widziana": t},
        "f3": {"stan": "running", "cpu": 0, "rdzenie": 4, "at": t, "widziana": t},
        "f4": {"stan": "error", "widziana": t}}})
    s.wiadomosc("a", "Zrób film świąteczny z Mikołajem", 4000, "pracuje", sesja_id="x")
    s.wiadomosc("o", "Napraw audyt kodu i sprawdź serwer", 3000, "pracuje", agent="s:op", watek="v")
    s.wiadomosc("m", "[Automat Operatora, nie JARO] Limit podagentów", 3500, "wlaczony", 3501, "s:op", "v", dopisany_do="o")
    s.wiadomosc("q", "Potem policz ceny dostaw", 4100, "kolejka", watek="u")
    s.wiadomosc("g", "Faktura FV/2026/99 do zapłaty.\nSprawdź pocztę", 100, koniec=160, watek="u",
                dane=json.dumps({"wlasne": "Sprawdź pocztę"}))
    s.c.execute("UPDATE wpisy SET utworzony_at = utworzony_at")
    Zuz = F.OBR._obok("flota_zuzycie")

    def z(cpu, *zdalne, polecenie="render.py"):
        return Zuz.Zuzycie(cpu, 200 << 20, set(zdalne), [{"pid": 1, "polecenie": polecenie, "cpu": cpu, "pamiec": 200 << 20}])
    stan = types.SimpleNamespace(s=s, z=z, prace={"op": [
        {"nazwa": "Neon", "opis": "przegląd panelu", "stan": "pracuje", "od": t - 1500, "model": "claude-opus-5-6",
         "poziom": "high", "faza": "model", "krok_at": t - 1200, "kroki": 4},
        {"nazwa": "Testy", "opis": "egzamin floty", "stan": "pracuje", "od": t - 700, "model": "gpt-6.3-astra", "faza": "narzedzie"},
        {"id": "p:77:1:10", "rodzaj": "program", "nazwa": "tunel", "stan": "pracuje", "od": t - 900},
        {"id": "p:88:1:10", "rodzaj": "praca", "nazwa": "Recenzent", "opis": "ocena zmian", "stan": "pracuje", "od": t - 600,
         "model": "gpt-6.3-astra", "rodzic": "s:op/Testy"}]},
        pomiar=Zuz.Obraz(rdzenie=4, zajete=3.1, pamiec_razem=32 * GB, pamiec_zajeta=8 * GB, jarvo_czeka=0.02, prace={
            "sesja:x": z(0.6), "s:op/Testy": z(1.9, "f2", polecenie="pytest -q"), "w:op/77": z(0.0), "silnik": z(0.2),
            "system": z(0.2), "s:op": z(0.0), "profil:jarvo-web": z(0.1), "w:op/99": Zuz.Zuzycie(0.1)}))
    stan.pomiar.prace["profil:jarvo-web"].pamiec = 900 << 20
    obraz = F._teraz(s, stan.prace, stan.pomiar)
    obraz.zegar = s.z.zegar = time.time

    def runda():
        s.z._runda_at = 0
        obraz.ktos_patrzy()
        s.z.runda()
    stan.runda = runda
    if getattr(request, "param", None):
        stan.jezyk = request.param
        stan.h = F.Harmonogram(s)
        request.addfinalizer(stan.h.zamknij)
        stan.nazwa = "Sprawdź wiadomości" if stan.jezyk == "pl" else "Check messages"
        s.c.execute("INSERT INTO sesje (agent, sesja_id, watek_id, dodana_at) VALUES ('jarvo', 'DM', 'u', ?)", (t - 600,))
        (s.dane / "profiles/jarvo/cron/jobs.json").write_text(json.dumps({"jobs": [
            {"id": "dm", "name": stan.nazwa, "prompt": stan.nazwa, "origin": {"platform": "api_server", "chat_id": "DM"}},
            {"id": "inny", "name": "Private message", "deliver": "telegram:7"}]}), encoding="utf-8")
        stan.h.bieg("e1", 4680)
        stan.h.bieg("e2", 4680, zadanie="inny")
    runda()
    router = APIRouter()
    F.OS.dolacz(router, plik=s.z.plik, odwolaj=lambda _k: {"kod": 1, "zatrzymane": [], "zywe": [], "nieznane": True})
    F.OBR.dolacz(router, obraz=obraz)
    web, node = REPO / "hq" / "web", Path(os.environ["NODE_MODULES"])
    js = "\n;".join(p.read_text(encoding="utf-8") for p in (web / "vendor/htm.umd.js", node / "react/umd/react.production.min.js",
                                                           node / "react-dom/umd/react-dom.production.min.js"))
    js += "\n;window.__HERMES_PLUGIN_SDK__ = {React:window.React,hooks:window.React}; (function(){\n"
    js += "\n".join((web / "src" / f"{n}.js").read_text(encoding="utf-8") for n in ZRODLA)
    rozmowcy = [{"klucz": f"s:{k}", "zaplecze": "omp", "nazwa": w.nazwa} for k, w in s.z._wpisy_omp().items()]
    js += f"\n;akcje.ustawRozmowcow({json.dumps(rozmowcy)});\n"
    js += """
sklep.ustaw({ wlasciciel: { imie: "Ola" } });
akcje.ustawAgentow([{ name: "jarvo", nazwa: "Jarvo", nazwa_en: "Jarvo" }, { name: "jarvo-web", nazwa: "Web", nazwa_en: "Web" }]);
window.__sklep = sklep;
function Widok() { return React.createElement(OsFloty, {trasa: useTrasa()}); }
ReactDOM.createRoot(document.querySelector('main')).render(React.createElement(Widok));
})();"""
    app = FastAPI()
    app.include_router(router, prefix="/api/plugins/jarvo-hq")
    app.mount("/kroje", StaticFiles(directory=web / "fonts/tars"))
    css = pakiety_css((web / "style.css").read_text(encoding="utf-8"))

    @app.get("/")
    def indeks():
        return HTMLResponse('<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width">'
                            '<link rel="icon" href="data:,"><link rel="stylesheet" href="/styl">'
                            '<main class="jarvo-app"></main><script src="/widok"></script>')

    @app.get("/widok")
    def widok():
        return Response(js, media_type="application/javascript")

    @app.get("/styl")
    def styl():
        return Response(css["rdzen"] + css["raporty"] + css["osfloty"], media_type="text/css")

    with socket.socket() as gniazdo:
        gniazdo.bind(("127.0.0.1", 0))
        gniazdo.listen()
        serwer = uvicorn.Server(uvicorn.Config(app, log_level="warning"))
        watek = threading.Thread(target=serwer.run, kwargs={"sockets": [gniazdo]})
        watek.start()
        stan.adres = f"http://127.0.0.1:{gniazdo.getsockname()[1]}/"
        try:
            yield stan
        finally:
            serwer.should_exit = True
            watek.join(timeout=5)
            s.z.zamknij()
            s.c.close()
            s.db.zamknij()


def _wiersz(st, id_, tekst):
    """Wiersz listy dnia na ekranie, z widocznym tekstem (poza ekranem przeglądarka go nie rysuje: content-visibility)."""
    w = st.locator(f'.j-osf-w[data-zadanie="{id_}"]')
    w.scroll_into_view_if_needed()
    expect(w).to_contain_text(tekst, use_inner_text=True, ignore_case=True)
    return w


@pytest.mark.parametrize("jezyk,szerokosc", [("pl", 390), ("en", 1280)])
def test_os_teraz(os_, jezyk, szerokosc):
    pl = jezyk == "pl"
    with sync_playwright() as pw:
        b = pw.chromium.launch(executable_path=shutil.which("chromium") or "/usr/bin/chromium")
        st = b.new_page(viewport={"width": szerokosc, "height": 900}, locale="pl-PL" if pl else "en-GB")
        bledy = []
        st.on("pageerror", lambda e: bledy.append(str(e)))
        st.set_default_timeout(8000)
        st.add_init_script(f"localStorage.setItem('hermes-locale', '{jezyk}')")
        st.goto(os_.adres + "#/os")
        st.wait_for_timeout(500)
        assert bledy == []
        st.wait_for_selector(".j-ost-serwer")
        tekst = st.inner_text("main")

        # serwer: kto zajmuje najwięcej i ile
        assert ("Najwięcej bierze Testy (Operator): 48%" if pl else "Testy (Operator) takes the most: 48%") in tekst
        # Odczyt sprzed pierwszego polecenia nie opisuje aktualnej pracy.
        zasob = st.locator('[data-zasob="f2"]')
        expect(zasob).to_contain_text("bez świeżego pomiaru" if pl else "no recent reading")
        expect(zasob).not_to_contain_text("25%")
        plik_pomiaru = os_.s.state / "flota-zdalne.json"
        nowy = json.loads(plik_pomiaru.read_text(encoding="utf-8"))
        nowy["maszyny"]["f2"].update(at=time.time(), widziana=time.time())
        os_.s.z.obraz.m.zapisz(plik_pomiaru, nowy)
        os_.runda()
        st.reload()
        expect(zasob).to_contain_text("25%")
        f2 = zasob.inner_text()
        assert ("zajęte 25%" if pl else "25% used") in f2 and "Testy (Operator)" in f2 and ("od " if pl else "since ") in f2
        expect(st.locator('[data-zasob="f1"]')).to_contain_text("zarezerwowana" if pl else "reserved")
        bez = st.locator(".j-ost > .j-ost-zwin", has_text="Bez pracy" if pl else "Idle")
        assert "flota-01" not in bez.inner_text()
        assert all(x in bez.inner_text() for x in ("Web", "flota-03", "Bez świeżego pomiaru: GPU" if pl else "No recent reading: GPU"))
        assert ("Niedostępne: flota-04" if pl else "Unavailable: flota-04") in bez.inner_text()
        # pracuje pięciu: Jarvo, Operator, dwaj podagenci i pomocnik z modelem; sesja po turze i tunel się nie liczą
        assert ("PRACUJE 5" if pl else "5 WORKING") in tekst.upper()
        expect(st.locator(".j-ost-reszta")).to_contain_text("Ostatnio zakończone prace" if pl else "Recently finished work")
        expect(st.locator('[data-praca="w:op/99"]')).to_have_count(0)
        wiersze = st.locator(".j-ost-w")
        assert [w.get_attribute("data-praca") for w in wiersze.all()] == ["sesja:x", "s:op/Testy", "s:op", "s:op/Neon", "w:op/88"]
        assert "Astra" in st.inner_text('[data-praca="w:op/88"]') and "Recenzent" in st.inner_text('[data-praca="w:op/88"]')
        assert "Napraw audyt kodu" in st.inner_text('[data-praca="s:op"]')           # nie treść automatu
        assert "Opus 5.6" in st.inner_text('[data-praca="s:op"]') and "op\n" not in tekst
        assert ("stoi od 20 min" if pl else "stuck for 20 min") in st.inner_text('[data-praca="s:op/Neon"]').lower()
        assert ("czekasz na to" if pl else "you are waiting") in st.inner_text('[data-praca="sesja:x"]').lower()
        # praca w toku stoi raz (na górze), a w liście dnia jest kolejka i to, co skończone; meldunek zwinięty
        lista = st.locator(".j-osf-w")
        assert sorted(w.get_attribute("data-zadanie") for w in lista.all()) == ["p:g", "p:q"]
        _wiersz(st, "p:q", "czeka w kolejce" if pl else "queued")
        st.get_by_role("button", name="Meldunki automatów" if pl else "Automatic messages").click()
        _wiersz(st, "p:m", "Automat Operatora")
        # szczegóły po dotknięciu klawiaturą
        st.locator('[data-praca="s:op/Testy"] button').focus()
        st.keyboard.press("Enter")
        assert "pytest -q" in st.inner_text('[data-praca="s:op/Testy"]')
        assert st.evaluate("document.documentElement.scrollWidth <= innerWidth")
        plik = Path(f"os-{jezyk}-{szerokosc}.png")
        st.screenshot(path=str(plik), full_page=True)
        if katalog := os.environ.get("JARVO_ZRZUT"):
            st.screenshot(path=str(Path(katalog) / plik), full_page=True, animations="disabled")

        # powrót z innego dnia: praca w toku dalej widoczna
        st.evaluate("location.hash = '#/os/2020-01-01'")
        st.wait_for_selector(".j-ost-serwer", state="detached")
        assert st.locator("[data-praca], [data-zadanie]").count() == 0
        st.evaluate("location.hash = '#/os'")
        st.wait_for_selector('[data-praca="sesja:x"]')
        # zleceniem są słowa właściciela, a w szczegółach jest też cała wiadomość z cytatem
        wpis = _wiersz(st, "p:g", "Sprawdź pocztę")
        assert "FV/2026/99" not in wpis.inner_text()
        wpis.locator("button").first.click()
        st.wait_for_selector("text=FV/2026/99")
        _wiersz(st, "p:g", "Cała wiadomość z wklejonym cytatem" if pl else "Whole message with the pasted quote")
        # serwer przestaje odpowiadać: obraz starzeje się sam, a praca w toku wraca na listę dnia
        d = json.loads((os_.s.state / "flota-teraz.json").read_text(encoding="utf-8"))
        d["at"] = time.time() - 36
        (os_.s.state / "flota-teraz.json").write_text(json.dumps(d), encoding="utf-8")
        with st.expect_response("**/flota/teraz"):
            pass
        st.route("**/flota/teraz", lambda r: r.fulfill(status=500, body="{}"))
        assert st.locator('.j-osf-w[data-zadanie="p:a"]').count() == 0
        st.wait_for_selector('.j-osf-w[data-zadanie="p:a"]', timeout=20000)
        assert st.locator(".j-ost-stare").count() == 1
        st.unroute("**/flota/teraz")
        # stary obraz (silnik stanął): mówi, sprzed ilu minut jest, a praca w toku wraca na listę dnia
        d = json.loads((os_.s.state / "flota-teraz.json").read_text(encoding="utf-8"))
        d["at"] = time.time() - 605
        (os_.s.state / "flota-teraz.json").write_text(json.dumps(d), encoding="utf-8")
        st.wait_for_function("document.querySelector('.j-ost-stare')?.textContent.includes('10 min')", timeout=8000)
        assert ("Obraz sprzed 10 min" if pl else "This picture is 10 min old") in st.inner_text(".j-ost-stare")
        st.wait_for_selector('.j-osf-w[data-zadanie="p:a"]')
        # Operator kończy turę: przechodzi do linii bez pracy, podagenci pracują dalej
        os_.s.ustaw("o", stan="gotowe", zakonczony_at=time.time())
        os_.pomiar.prace["s:op"].pamiec = 900 << 20
        os_.runda()
        st.wait_for_selector('[data-praca="s:op"]', state="detached", timeout=8000)
        assert ("PRACUJĄ 4" if pl else "4 WORKING") in st.inner_text(".j-ost").upper()
        assert bledy == []
        b.close()


@pytest.fixture(params=[("pl", 390), ("en", 1280)], ids=["pl-390", "en-1280"])
def teraz(os_, request):
    jezyk, szerokosc = request.param
    with sync_playwright() as pw:
        b = pw.chromium.launch(executable_path=shutil.which("chromium") or "/usr/bin/chromium")
        try:
            st = b.new_page(viewport={"width": szerokosc, "height": 900}, locale="pl-PL" if jezyk == "pl" else "en-GB")
            st.add_init_script(f"localStorage.setItem('hermes-locale', '{jezyk}')")
            st.goto(os_.adres + "#/os")
            st.wait_for_selector(".j-ost-serwer")

            def odswiez():
                os_.runda()
                st.evaluate("document.dispatchEvent(new Event('visibilitychange'))")

            yield st, jezyk == "pl", odswiez
        finally:
            b.close()


def test_kto_zajmuje_cpu_i_co_widac_bez_pomiaru(os_, teraz):
    st, pl, odswiez = teraz
    t, o, z = time.time(), os_.pomiar, os_.z
    o.jarvo_czeka = 0.3
    for klucz, nazwa in (("system", "System"), ("silnik", "Panel i silnik Jarva" if pl else "Jarvo panel and engine"),
                         ("zabrane", "Dostawca serwera" if pl else "Server provider")):
        o.prace = {"sesja:x": z(0.15)}
        o.zabrane = 3 if klucz == "zabrane" else 0
        o.zajete = 3.15 - o.zabrane
        if not o.zabrane:
            o.prace[klucz] = z(3)
        odswiez()
        zdanie = st.locator(".j-ost-zdanie")
        expect(zdanie).to_contain_text(f"{nazwa} (75%)")
        expect(zdanie).to_contain_text("Jarvo czeka na procesor" if pl else "Jarvo is waiting for the CPU")

    # Dwa biegi, wspólny licznik, usługa oraz program Kernela wliczony do jego podagenta tylko raz.
    os_.prace["op"] = [{"nazwa": "Explore", "stan": "pracuje", "opis": opis, "od": t - od}
                       for opis, od in (("kod", 200), ("testy", 100))]
    os_.prace["kernel"] = [{"nazwa": "Build", "stan": "pracuje", "od": t - 1050, "model": "gpt-6.3-astra"},
                           {"id": "p:42:1:10", "nazwa": "kompilacja", "stan": "pracuje", "od": t - 930, "rodzic": "s:kernel/Build"},
                           {"id": "p:41:1:10", "nazwa": "tunel", "stan": "pracuje", "od": t - 600}]
    o.zabrane, o.zajete = 0, 3.3
    o.prace = {"s:op/Explore": z(1.2), "s:kernel/Build": z(0.7), "w:kernel/42": z(0.9), "j:jarvo-sesja@op.service": z(0.5)}
    odswiez()
    expect(zdanie).to_contain_text("Build (Kernel)")
    expect(zdanie).to_contain_text("40%")
    expect(st.locator('[data-praca="s:op/Explore"]')).to_contain_text("Explore ×2")
    expect(st.locator('[data-praca="j:jarvo-sesja@op.service"] .j-ost-kto')).to_have_text("Operator")
    expect(st.locator(".j-ost h2")).to_have_text("Pracuje 5" if pl else "5 working")
    build = st.locator('[data-praca="s:kernel/Build"]')
    build.locator(".j-ost-l").click()
    expect(build.locator(".j-osf-pelny")).to_contain_text("400 MB")
    expect(build.locator(".j-ost-proc").first).to_contain_text("kompilacja")

    os_.s.z.obraz.pomiar = None
    odswiez()
    expect(zdanie).to_contain_text("nie ma pomiaru" if pl else "not measured")
    expect(build.locator(".j-ost-meta")).to_contain_text("17 min")
    expect(build.locator(".j-osf-pelny")).to_contain_text("kompilacja")
    expect(build.locator(".j-ost-proc")).to_contain_text("15 min")
    expect(build.locator(".j-osf-dane")).to_contain_text("Od" if pl else "Since")
    expect(build).not_to_contain_text("%")
    expect(build).not_to_contain_text("MB")
    expect(st.locator('[data-praca="w:kernel/41"]')).to_contain_text("tunel")
    expect(st.locator('[data-praca="sesja:x"]')).to_contain_text("Mikołajem")


def test_kolejnosc_po_zamknieciu_i_zniknieciu_pracy(os_, teraz):
    st, _, odswiez = teraz
    wiersze = st.locator(".j-ost-w")
    testy = st.locator('[data-praca="s:op/Testy"] .j-ost-l')
    testy.click()
    o = os_.pomiar
    o.prace["s:op/Neon"], o.prace["s:op/Testy"] = os_.z(1.7), os_.z(0.2)
    odswiez()
    expect(st.locator(".j-ost-zdanie")).to_contain_text("Neon (Operator)")
    expect(wiersze.nth(1)).to_have_attribute("data-praca", "s:op/Testy")
    testy.click()
    expect(wiersze.nth(1)).to_have_attribute("data-praca", "s:op/Neon", timeout=1500)

    st.locator('[data-praca="s:op/Neon"] .j-ost-l').click()
    neon = os_.prace["op"].pop(0)
    o.prace["s:op"] = o.prace.pop("s:op/Neon")
    odswiez()
    expect(st.locator('[data-praca="s:op/Neon"]')).to_have_count(0)
    expect(wiersze.nth(1)).to_have_attribute("data-praca", "s:op")
    os_.prace["op"].append(neon)
    odswiez()
    expect(st.locator('[data-praca="s:op/Neon"] .j-ost-l')).to_have_attribute("aria-expanded", "false")


@pytest.mark.parametrize("os_,szerokosc", [("pl", 390), ("en", 1280)], indirect=["os_"])
def test_przypomnienie_ponad_piec_minut_ma_wlasna_rozmowe_i_jeden_wynik(os_, szerokosc):
    jezyk = os_.jezyk
    pl = jezyk == "pl"
    with sync_playwright() as pw:
        b = pw.chromium.launch(executable_path=shutil.which("chromium") or "/usr/bin/chromium")
        try:
            st = b.new_page(viewport={"width": szerokosc, "height": 900}, locale="pl-PL" if pl else "en-GB")
            st.set_default_timeout(8000)
            bledy = []
            st.on("pageerror", lambda e: bledy.append(str(e)))
            st.add_init_script(f"localStorage.setItem('hermes-locale', '{jezyk}')")
            st.goto(os_.adres + "#/os")
            praca = st.locator('[data-praca="w:e1"]')
            expect(praca).to_contain_text(os_.nazwa)
            praca.locator("button").first.click()
            link = praca.locator("a.j-link")
            expect(link).to_be_visible()
            assert link.get_attribute("href") == "#/r/u"
            assert st.get_by_text("Private message").count() == 0
            assert st.locator('[data-praca="w:e2"], [data-zadanie="w:e2"]').count() == 0
            expect(st.locator('[data-zadanie="p:q"] .j-osf-kto')).to_contain_text("Ola")
            if katalog := os.environ.get("JARVO_ZRZUT"):
                st.screenshot(path=str(Path(katalog) / f"przypomnienie-{jezyk}.png"), full_page=True, animations="disabled")
            wynik = "Andre odpisał." if pl else "Andre replied."
            os_.h.bieg("e1", 4680, 4999)
            os_.h.raport("e1", 5000, wynik)
            os_.runda()
            st.reload()
            st.wait_for_selector(".j-ost-serwer")
            zakonczona = _wiersz(st, "w:e1", os_.nazwa)
            assert st.locator('[data-praca="w:e1"]').count() == 0
            assert st.locator('[data-zadanie="w:e1"]').count() == 1
            zakonczona.locator("button").first.click()
            szczegoly = zakonczona.locator(".j-osf-pelny")
            expect(szczegoly).to_contain_text(wynik, use_inner_text=True)
            link = szczegoly.locator("a.j-link")
            expect(link).to_be_visible()
            assert link.get_attribute("href") == "#/r/u"
            szczegoly.get_by_text(wynik, exact=True).scroll_into_view_if_needed()
            assert not bledy, bledy
            if katalog:
                st.screenshot(path=str(Path(katalog) / f"wynik-{jezyk}.png"), full_page=True, animations="disabled")
        finally:
            b.close()


@pytest.mark.parametrize("stan,jezyk", [("pytanie", "pl"), ("czeka", "pl"), ("czeka", "en")])
def test_nie_wiem_po_odwolaniu(os_, stan, jezyk):
    pl = jezyk == "pl"
    c = sqlite3.connect(os_.s.z.plik)
    c.execute("INSERT INTO zadania (id, rodzaj, agent, zlecil, kanal, tytul, stan, start_at, zmieniono_at) VALUES "
              "('k:t_0abc', 'karta', 'jarvo-web', 'jarvo', 'lista', 'Strona', ?, ?, ?)", (stan, time.time() - 60, time.time() - 60))
    c.commit()
    c.close()
    os_.runda()
    with sync_playwright() as pw:
        b = pw.chromium.launch(executable_path=shutil.which("chromium") or "/usr/bin/chromium")
        st = b.new_page(viewport={"width": 390, "height": 800}, locale="pl-PL" if pl else "en-GB")
        st.add_init_script(f"localStorage.setItem('hermes-locale', '{jezyk}')")
        st.goto(os_.adres + "#/os")
        wpis = (_wiersz(st, "k:t_0abc", "Strona") if stan == "czeka" else
                st.locator('[data-praca="karta:t_0abc"], [data-praca="k:t_0abc"]'))
        wpis.locator("button").first.click()
        st.get_by_role("button", name="Odwołaj zadanie" if pl else "Cancel task").click()
        st.wait_for_timeout(600)
        st.get_by_role("button", name="Na pewno odwołać?" if pl else "Really cancel?").click()
        st.wait_for_selector("text=nie wiem, czy jego procesy jeszcze działają" if pl else "text=can't tell whether its processes are still running")
        if katalog := os.environ.get("JARVO_ZRZUT"):
            st.screenshot(path=str(Path(katalog) / f"odwolanie-{stan}-{jezyk}.png"), full_page=True, animations="disabled")
        b.close()
