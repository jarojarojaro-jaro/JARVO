"""Odbiór 310/2 w mobilnym Chromium. Uruchomienie i JARVO_ZRZUT jak w prace_chromium.py."""
from __future__ import annotations

import asyncio
import base64
import json
import os
import time
from pathlib import Path

import pytest
from playwright.async_api import async_playwright
from playwright.sync_api import expect, sync_playwright

from prace_chromium import TEKSTY, _kontekst, panel_prac, prace
from test_prace_w_centrum import dopisz, wiadomosc


def _zrzut(s, jezyk, nazwa):
    if katalog := os.environ.get("JARVO_ZRZUT"):
        s.screenshot(path=Path(katalog) / f"{jezyk}-{nazwa}.png")


def _z_menu(s, klucz):
    s.locator(".j-menu-btn").tap()
    s.locator(f'.j-rozmowcy [data-rozmowca="{klucz}"]').tap()
    s.wait_for_url(f"{s.url.split('#')[0]}#/o/{klucz}")
    expect(s.locator(".j-menu-btn")).to_have_attribute("aria-expanded", "false")


def _otworz_powiadomienie(s, cdp, jezyk):
    # Bez zastępowania Notification ani budowania adresu. Chromium bez pulpitu nie udostępnia
    # belki systemowej: wysyłamy click do natywnego obiektu utworzonego przez panel.
    prototyp = cdp.send("Runtime.evaluate", {"expression": "Notification.prototype"})["result"]["objectId"]
    do = time.monotonic() + 12
    while time.monotonic() < do:
        obiekty = cdp.send("Runtime.queryObjects", {"prototypeObjectId": prototyp})["objects"]
        wynik = cdp.send("Runtime.callFunctionOn", {
            "objectId": obiekty["objectId"], "returnByValue": True,
            "functionDeclaration": """function() {
                const n = this.find(n => n.body.includes('PrzegladRaportu'));
                if (!n) return null;
                n.dispatchEvent(new Event('click'));
                return [n.title, n.body];
            }""",
        })
        cdp.send("Runtime.releaseObject", {"objectId": obiekty["objectId"]})
        assert "exceptionDetails" not in wynik, wynik
        if dane := wynik["result"]["value"]:
            assert dane[0] == f"Operator {jezyk} · Jarvo"
            assert TEKSTY[jezyk]["odp"] in dane[1]
            return
        s.wait_for_timeout(300)
    pytest.fail("Brak powiadomienia o wyniku PrzegladRaportu")


def _ekran(s, jezyk, droga):
    expect(s.locator(".j-gora-t")).to_have_text(f"Operator {jezyk}")
    expect(s.locator(".j-os:visible")).to_contain_text("Serwer działa.")
    expect(s.locator(".j-kp:visible")).to_contain_text(TEKSTY[jezyk]["odp"])
    expect(s.locator(".j-dok .j-po-g:visible")).to_contain_text(TEKSTY[jezyk]["dwa"])
    expect(s.locator(".j-komp textarea:read-write:visible")).to_be_enabled()
    expect(s.locator(".j-menu-btn")).to_have_attribute("aria-expanded", "false")
    s.wait_for_function("""() => !document.getAnimations().some(a =>
        a.playState === 'running' && a.effect.getTiming().iterations !== Infinity)""")
    _zrzut(s, jezyk, droga)
    # Porównujemy treść i dostępne czynności oraz położenie głównych części tego samego ekranu.
    uklad = {}
    for selektor in (".j-gora", ".j-os", ".j-kp", ".j-dok .j-po-g", ".j-komp textarea", ".j-wyslij"):
        element = s.locator(f"{selektor}:visible")
        expect(element).to_be_in_viewport()
        uklad[selektor] = element.bounding_box()
    return s.url, s.locator(".j-glowna").aria_snapshot(), uklad


@pytest.mark.parametrize("jezyk", ["pl", "en"])
def test_rozmowa_z_powiadomienia_i_z_menu(prace, jezyk):
    with sync_playwright() as pw:
        k = _kontekst(pw, prace, jezyk, 390, 844)
        k.grant_permissions(["notifications"], origin=prace.panel.adres)
        s = k.new_page()
        cdp = k.new_cdp_session(s)
        klucz = f"op-{jezyk}"
        # Obie drogi mają zastać ten sam znacznik nowych wiadomości. Wstrzymujemy tylko wysłanie
        # potwierdzeń przeczytania do drugiego wejścia, nie zmieniamy ani żądań, ani odpowiedzi.
        odczyty = []
        s.route("**/rozmowy/*/przeczytane", odczyty.append)
        with s.expect_response("**/strumien?**") as strumien:
            s.goto(f"{prace.panel.adres}/jarvo#/o/f:jarvo", wait_until="domcontentloaded")
        assert strumien.value.ok
        dok = s.locator(f'nav a[href="#/o/s:{klucz}"]')
        expect(dok).to_contain_text("3")
        t = time.time()
        dopisz(prace.pliki[klucz].with_suffix("") / "PrzegladRaportu.jsonl",
               wiadomosc("r11", "n11", t, "toolResult", [{"type": "text", "text": "ok"}], toolCallId="c11", toolName="bash"),
               wiadomosc("k", "r11", t, "assistant", [{"type": "text", "text": TEKSTY[jezyk]["odp"]}], stopReason="stop"))
        _otworz_powiadomienie(s, cdp, jezyk)
        powiadomienie = _ekran(s, jezyk, "powiadomienie")
        _z_menu(s, "f:jarvo")
        expect(s.locator(".j-gora-t")).to_contain_text("Jarvo")
        _z_menu(s, f"s:{klucz}")
        menu = _ekran(s, jezyk, "menu")
        for odczyt in odczyty:
            odczyt.continue_()
        assert menu == powiadomienie
        k.browser.close()


async def _powrot(adres, jezyk):
    # Playwright wymusza widoczność swoich kart nawet w tle. Dla tej próby otwieramy
    # osobny kontekst bez tej emulacji, bezpośrednio przez protokół Chromium.
    async with async_playwright() as pw:
        browser = await pw.chromium.launch(executable_path=os.environ.get("CHROME") or None)
        cdp = await browser.new_browser_cdp_session()
        kontekst = await cdp.send("Target.createBrowserContext")
        karta = await cdp.send("Target.createTarget", {**kontekst, "url": "about:blank"})
        sesja = await cdp.send("Target.attachToTarget", karta)
        odpowiedzi = asyncio.Queue()
        cdp.on("Target.receivedMessageFromTarget", lambda e: odpowiedzi.put_nowait(json.loads(e["message"])))

        async def wykonaj(metoda, **parametry):
            polecenie = json.dumps({"id": 1, "method": metoda, "params": parametry})
            await cdp.send("Target.sendMessageToTarget", {**sesja, "message": polecenie})
            while True:
                odp = await asyncio.wait_for(odpowiedzi.get(), 15)
                if "id" in odp:
                    assert "error" not in odp, odp
                    return odp["result"]

        async def odczytaj(js):
            wynik = await wykonaj("Runtime.evaluate", expression=js, returnByValue=True, awaitPromise=True)
            assert "exceptionDetails" not in wynik, wynik
            return wynik["result"]["value"]

        await wykonaj("Emulation.setDeviceMetricsOverride", width=390, height=844, deviceScaleFactor=1, mobile=True)
        await wykonaj("Emulation.setTouchEmulationEnabled", enabled=True)
        await wykonaj("Emulation.setLocaleOverride", locale=jezyk)
        await wykonaj("Page.addScriptToEvaluateOnNewDocument", source=f"""
            localStorage.setItem('hermes-locale', '{jezyk}');
            localStorage.setItem('jarvo.poznanie.pominiete.v1', 'true');
        """)
        await wykonaj("Page.enable")
        await wykonaj("Page.navigate", url=f"{adres}/jarvo#/o/s:op-{jezyk}")
        while (await asyncio.wait_for(odpowiedzi.get(), 15)).get("method") != "Page.loadEventFired":
            pass
        punkt = await odczytaj("""new Promise(resolve => {
            function gotowe() {
                const pole = document.querySelector('.j-komp textarea');
                if (!pole || !document.querySelector('.j-dok .j-po-g')) return requestAnimationFrame(gotowe);
                const r = pole.getBoundingClientRect();
                resolve({x: r.x + r.width / 2, y: r.y + r.height / 2, fokus: pole === document.activeElement});
            }
            gotowe();
        })""")
        assert not punkt.pop("fokus")
        await cdp.send("Target.createTarget", {**kontekst, "url": "about:blank"})
        assert await odczytaj("document.visibilityState") == "hidden"
        await wykonaj("Page.setWebLifecycleState", state="frozen")
        await wykonaj("Page.setWebLifecycleState", state="active")
        await wykonaj("Page.bringToFront")
        # Pierwsze stuknięcie bez przewijania i czekania na gotowość. Input trafia tylko do aktywnego pola.
        await wykonaj("Input.dispatchTouchEvent", type="touchStart", touchPoints=[punkt])
        await wykonaj("Input.dispatchTouchEvent", type="touchEnd", touchPoints=[])
        tekst = "Wracam" if jezyk == "pl" else "Back again"
        await wykonaj("Input.insertText", text=tekst)
        if katalog := os.environ.get("JARVO_ZRZUT"):
            obraz = await wykonaj("Page.captureScreenshot")
            (Path(katalog) / f"{jezyk}-powrot.png").write_bytes(base64.b64decode(obraz["data"]))
        assert await odczytaj("document.visibilityState") == "visible"
        assert await odczytaj("document.querySelector('.j-komp textarea:focus')?.value ?? null") == tekst
        await browser.close()


@pytest.mark.parametrize("jezyk", ["pl", "en"])
def test_pierwsze_stukniecie_po_powrocie(prace, jezyk):
    asyncio.run(_powrot(prace.panel.adres, jezyk))
