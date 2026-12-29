"""Podgląd filmu i edytor w prawdziwym panelu i Chromium: film gra przed końcem pobierania, zerwane łącze ma swoje zdanie
i wraca do tego samego miejsca, pobranie robi przeglądarka, edytor zapisuje ostatnią zmianę przy wyjściu i nie łączy się
z internetem. Uruchamiany osobno: pytest tests/edytor_chromium.py z Playwright, uvicorn, ffmpeg, `CHROME` i react oraz
react-dom 18 w `NODE_MODULES`. `JARVO_ZRZUT`: katalog na zrzuty."""
from __future__ import annotations

import json
import os
import re
import subprocess
import threading
import time
from http.server import ThreadingHTTPServer
from pathlib import Path
from urllib.parse import quote, urlsplit

import pytest
from playwright.sync_api import expect, sync_playwright

from proba_chromium import panel  # noqa: F401

TEKSTY = {
    "pl": dict(pobierz="Pobierz", oryginal="Pobierz oryginał", ruszylo="Pobieranie ruszyło", zerwane=re.compile("Połączenie się przerwało|Od 10 s nie przychodzą"),
               ponow="Spróbuj ponownie", wroc="Wróć", zapisano="zapisano", brak="Nie ma już tego pliku", zamknij="Zamknij edytor"),
    "en": dict(pobierz="Download", oryginal="Download original", ruszylo="The download has started", zerwane=re.compile("The connection dropped|No data for 10 s"),
               ponow="Try again", wroc="Back", zapisano="saved", brak="This file no longer exists", zamknij="Close the editor")}


# SDK dashboardu podaje też fetchJSON (JSON z obsługą błędów); strona próby ma samego Reacta
SDK = """Object.defineProperty(window, "__HERMES_PLUGIN_SDK__", { get() { return this._sdk; }, set(v) {
  this._sdk = { ...v, fetchJSON: async (u, i) => { const r = await fetch(u, { credentials: "include", ...i });
    if (!r.ok) throw new Error(`${r.status}: ${await r.text()}`); return r.json(); } }; } });"""


@pytest.fixture(scope="module")
def filmy(panel):  # noqa: F811
    """Ciężki film z klatką kluczową co sekundę (ok. 20 MB) i mały do edytora; panel zna katalog danych próby."""
    d = panel.home / "jarvo" / "workspaces"
    d.mkdir(parents=True, exist_ok=True)

    def nagraj(nazwa, sek, crf, szum):
        subprocess.run(["ffmpeg", "-v", "error", "-y", "-f", "lavfi", "-i", f"testsrc2=s=640x360:r=25:d={sek},noise=alls={szum}:allf=t", "-f", "lavfi", "-i",
                        f"sine=d={sek}", "-pix_fmt", "yuv420p", "-c:v", "libx264", "-preset", "veryfast", "-crf", str(crf), "-g", "25", "-c:a", "aac",
                        "-movflags", "+faststart", str(d / nazwa)], check=True)
        return d / nazwa
    panel.api.LEKKIE.zlec = lambda _s: None              # lżejszą wersję podkłada test, a kodowanie ma własne próby
    return type("Filmy", (), dict(ciezki=nagraj("ciezki.mp4", 40, 12, 10), maly=nagraj("maly.mp4", 6, 28, 0)))


@pytest.fixture
def karta(request, panel):  # noqa: F811
    jezyk, szer, wys = request.param
    telefon = szer < 600
    with sync_playwright() as pw:
        b = pw.chromium.launch(executable_path=os.environ.get("CHROME") or None, args=["--autoplay-policy=no-user-gesture-required"])
        pamiec = [{"name": "hermes-locale", "value": jezyk}, {"name": "jarvo.poznanie.pominiete.v1", "value": "true"}]
        k = b.new_context(viewport={"width": szer, "height": wys}, has_touch=telefon, is_mobile=telefon, locale=jezyk, accept_downloads=True,
                          storage_state={"cookies": [], "origins": [{"origin": panel.adres, "localStorage": pamiec}]})
        k.add_init_script(SDK)
        s = k.new_page()
        s.bledy, s.adresy = [], []
        s.on("pageerror", lambda e: s.bledy.append(str(e)))
        s.on("console", lambda m: s.bledy.append(m.text) if m.type == "error" and "Failed to load" not in m.text else None)
        s.on("request", lambda r: s.adresy.append(r.url))
        s.jezyk, s.szer, s.telefon = jezyk, szer, telefon
        yield s
        print("błędy strony:", s.bledy)
        b.close()


def zrzut(s, nazwa):
    if os.environ.get("JARVO_ZRZUT"):
        s.screenshot(path=Path(os.environ["JARVO_ZRZUT"], f"{nazwa}-{s.jezyk}-{s.szer}.png"))


EKRANY = [("pl", 1280, 800), ("en", 390, 844)]


def otworz_podglad(s, panel, film):  # noqa: F811
    s.goto(f"{panel.adres}/jarvo#/nowa")
    pole = s.locator("[data-kompozytor]:visible").first
    pole.fill(f"Zobacz {film}")
    pole.press("Enter")
    s.locator(f".j-sciezka[title='{film}']").last.click()
    expect(s.locator(".j-podglad")).to_be_visible()


@pytest.mark.parametrize("karta", EKRANY, indirect=True)
def test_film_gra_od_razu_i_wraca_po_zerwaniu(panel, filmy, karta):  # noqa: F811
    s, t = karta, TEKSTY[karta.jezyk]
    otworz_podglad(s, panel, filmy.maly)                 # rozgrzewka pakietu okna przed dławieniem łącza
    s.keyboard.press("Escape")
    cdp = s.context.new_cdp_session(s)
    cdp.send("Network.enable")
    lacze = lambda offline, bajty: cdp.send("Network.emulateNetworkConditions",  # noqa: E731
                                            {"offline": offline, "latency": 40, "downloadThroughput": bajty, "uploadThroughput": bajty})
    otworz_podglad(s, panel, filmy.ciezki)
    s.keyboard.press("Escape")
    rozmiar = filmy.ciezki.stat().st_size
    lacze(False, rozmiar / 30)                           # cały plik szedłby 30 s, a film trwa 40 s
    t0 = time.monotonic()
    s.locator(f".j-sciezka[title='{filmy.ciezki}']").last.click()
    v = s.locator(".j-podglad video")
    expect(v).to_be_visible()
    s.wait_for_function("document.querySelector('.j-podglad video')?.readyState >= 2", timeout=15000)
    v.evaluate("(v) => { v.muted = true; return v.play(); }")
    s.wait_for_function("document.querySelector('.j-podglad video').currentTime > 1", timeout=15000)
    assert time.monotonic() - t0 < 20, "film ruszył dopiero po pobraniu"
    assert not v.evaluate("(v) => v.buffered.length && v.buffered.end(v.buffered.length - 1) >= v.duration - 1"), "plik przyszedł w całości"
    adres = v.get_attribute("src")
    assert "bilet=" in adres and "path=" not in adres and "token" not in adres.lower()
    zrzut(s, "podglad")
    lacze(True, 0)
    v.evaluate("(v) => { v.currentTime = 30; }")         # przewinięcie w miejsce, którego jeszcze nie ma
    expect(s.locator(".j-podglad-uwaga")).to_contain_text(t["zerwane"], timeout=30000)
    zrzut(s, "zerwane")
    lacze(False, -1)
    ponow = s.locator(".j-podglad").get_by_role("button", name=t["ponow"])
    if ponow.is_visible():
        ponow.click()
    s.wait_for_function("(() => { const v = document.querySelector('.j-podglad video'); return v && v.readyState >= 2 && v.currentTime > 30 && !v.paused; })()", timeout=20000)
    expect(s.locator(".j-podglad-uwaga")).to_have_count(0)
    assert s.locator(".j-podglad video").get_attribute("src").split("bilet=")[1]
    assert s.bledy == []


@pytest.mark.parametrize("karta", EKRANY, indirect=True)
def test_pobierz_daje_lzejsza_wersje_a_oryginal_jest_w_menu(panel, filmy, karta):  # noqa: F811
    s, t, film = karta, TEKSTY[karta.jezyk], filmy.maly
    lekka = panel.api.LEKKIE._miejsce(film.resolve())
    lekka.parent.mkdir(parents=True, exist_ok=True)
    lekka.write_bytes(b"lekka")
    try:
        otworz_podglad(s, panel, film)
        okno = s.locator(".j-podglad")
        with s.expect_download() as d:
            okno.get_by_role("button", name=t["pobierz"], exact=True).click()
        assert (Path(d.value.path()).read_bytes(), d.value.suggested_filename) == (b"lekka", "maly.mp4")
        expect(okno.locator(".j-plik-uwaga")).to_contain_text(t["ruszylo"])
        with s.expect_download() as d:
            okno.get_by_role("button", name=t["oryginal"]).click()
        assert Path(d.value.path()).read_bytes() == film.read_bytes()
        zrzut(s, "pobierz")
        ruch = [a for a in s.adresy if "/file?" in a]
        assert ruch and all("bilet=" in a for a in ruch), ruch
        assert s.evaluate("document.documentElement.scrollWidth <= innerWidth")
    finally:
        lekka.unlink()
    zguba = film.with_name("zguba.mp4")
    zguba.write_bytes(film.read_bytes())
    s.keyboard.press("Escape")
    otworz_podglad(s, panel, zguba)
    zguba.unlink()
    okno.get_by_role("button", name=t["pobierz"], exact=True).click()
    expect(okno.locator(".j-plik-uwaga")).to_contain_text(t["brak"])
    assert s.bledy == []


@pytest.mark.parametrize("karta", EKRANY, indirect=True)
def test_edytor_zapisuje_przy_wyjsciu_bez_internetu(panel, filmy, karta):  # noqa: F811
    s, t, film = karta, TEKSTY[karta.jezyk], filmy.maly
    pp = panel.api.ed.project_path(film)
    pp.unlink(missing_ok=True)
    teksty = lambda: len(json.loads(pp.read_text(encoding="utf-8"))["texts"]) if pp.exists() else 0  # noqa: E731
    adres = f"{panel.adres}/jarvo#/nowa?n=edytor&p={quote(str(film), safe='')}"
    s.goto(adres)
    zamknij = s.locator(".thq-ed").get_by_role("button", name=t["zamknij"] if s.telefon else t["wroc"], exact=True)
    expect(zamknij).to_be_visible(timeout=20000)
    s.wait_for_function("document.querySelector('.thq-ed video')?.readyState >= 2", timeout=20000)
    s.wait_for_timeout(1800)
    assert not pp.exists(), "samo otwarcie nie zapisuje projektu"
    s.keyboard.press("t")                                # nowy napis i od razu wyjście, przed autozapisem (1,2 s)
    zamknij.click()
    expect(s.locator(".thq-ed")).to_have_count(0)
    assert teksty() == 1

    s.goto("about:blank")
    s.goto(adres)
    expect(zamknij).to_be_visible(timeout=20000)
    s.wait_for_function("document.querySelector('.thq-ed video')?.readyState >= 2", timeout=20000)
    krj = s.evaluate("getComputedStyle(document.querySelector('.thq-ed button')).fontFamily")
    zrzut(s, "edytor")
    s.keyboard.press("t")
    s.once("dialog", lambda d: d.accept())               # przeglądarka pyta o niezapisaną zmianę, a zapis i tak dojdzie
    s.goto("about:blank")
    koniec = time.time() + 5
    while teksty() != 2 and time.time() < koniec:
        time.sleep(0.05)
    assert teksty() == 2
    obce = {urlsplit(a).hostname for a in s.adresy if a.startswith("http")} - {"127.0.0.1"}
    assert obce == set() and "Atkinson" not in krj
    assert s.bledy == []


@pytest.fixture
def podglad(panel):  # noqa: F811
    # Port instalacji może należeć do innego panelu z zupełnie innym katalogiem plików.
    with panel.api.nasluch(ThreadingHTTPServer, "127.0.0.1", 0, panel.api._preview_handler()) as srv:
        watek = threading.Thread(target=srv.serve_forever, daemon=True)
        watek.start()
        try:
            yield f"http://127.0.0.1:{srv.server_address[1]}"
        finally:
            srv.shutdown()
            watek.join()


@pytest.mark.parametrize("karta", EKRANY[:1], indirect=True)
def test_film_z_linku_podgladu_przewija_sie(panel, filmy, karta, podglad):  # noqa: F811
    s, core = karta, panel.api.core
    token = core.link_for(core.LINKS_FILE, filmy.ciezki.parent, time.time())
    r = s.goto(f"{podglad}/{token}/{filmy.ciezki.name}")
    assert r.ok and r.headers["content-type"] == "video/mp4"
    s.wait_for_function("document.querySelector('video')?.readyState >= 1", timeout=15000)
    s.evaluate("() => { const v = document.querySelector('video'); v.muted = true; v.currentTime = 35; }")
    s.wait_for_function("(() => { const v = document.querySelector('video'); return !v.seeking && v.readyState >= 2 && v.currentTime >= 34.9; })()", timeout=15000)
