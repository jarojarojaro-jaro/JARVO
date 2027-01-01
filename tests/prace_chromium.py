"""Podagenci i prace sesji omp w prawdziwym panelu: zbudowana wtyczka, prawdziwe transkrypty i proces, Chromium. Uruchamiany
osobno: pytest tests/prace_chromium.py z Playwright, uvicorn, `CHROME` i react oraz react-dom 18 w `NODE_MODULES`.
`JARVO_ZRZUT`: katalog na zrzuty."""
from __future__ import annotations

import base64
import json
import os
import subprocess
import time
from pathlib import Path

import pytest
from playwright.sync_api import expect, sync_playwright

import atrapa_omp
from proba_chromium import uruchom_panel
from test_prace_w_centrum import czekaj, dopisz, iso, wiadomosc

SESJE = {"op-pl": "0a0b0c0d-pl", "op-en": "0a0b0c0d-en"}
TEKSTY = {
    "pl": dict(pasek="3 subagentów pracuje", dwa="2 subagentów pracuje", procesy="1 proces w tle", zwin="Zwiń", koniec="skończył",
               odp="Podzespół sprawdzony."),
    "en": dict(pasek="3 subagents working", dwa="2 subagents working", procesy="1 background process", zwin="Collapse",
               koniec="finished", odp="Assembly checked.")}
PNG = base64.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==")
AUTOMAT = "[Automat Operatora, nie JARO] Bot nie ma połączenia od 10 minut. Sprawdź usługę i dziennik."
DLUGIE = "\n\n".join(f"Akapit {i + 1}: treść odpowiedzi pomocnika, która jest dłuższa niż lista." for i in range(80))


def _sesja(dom: Path, klucz: str, sid: str, t: float, podagenci=("PrzegladRaportu", "SilnikiPamieci", "UkladListy")) -> Path:
    plik = dom / klucz / "sesje" / f"2026_{sid}.jsonl"
    plik.parent.mkdir(parents=True)
    dopisz(plik, {"type": "session", "version": 3, "id": sid, "timestamp": iso(t - 900), "cwd": "/tmp"},
           wiadomosc("u1", None, t - 800, "user", [{"type": "text", "text": "[Telegram · op · 2026-12-26 10:00:00 · wiadomość 1/1]\nsprawdź serwer"}]),
           wiadomosc("a1", "u1", t - 700, "assistant", [{"type": "text", "text": "Serwer działa."}], stopReason="stop"),
           wiadomosc("u2", "a1", t - 600, "user", [{"type": "text", "text": f"[Telegram · op · 2026-12-26 10:05:00 · wiadomość 1/1]\n{AUTOMAT}"}]),
           wiadomosc("a2", "u2", t - 500, "assistant", [{"type": "text", "text": "Usługa wstała sama."}], stopReason="stop"))
    for n, nazwa in enumerate(podagenci):
        p = plik.with_suffix("") / f"{nazwa}.jsonl"
        p.parent.mkdir(exist_ok=True)
        dopisz(p, {"type": "session", "version": 3, "id": nazwa, "timestamp": iso(t - 400 + n), "cwd": "/tmp"},
               {"type": "session_init", "id": "i", "timestamp": iso(t - 400 + n), "resolvedModel": "anthropic/claude-opus-5-5:high",
                "task": "# Cel\nPorównaj trzy silniki pamięci na tym samym teście i podaj, który jest najlepszy dla właściciela."})
        rodzic = "i"
        for k in range(12):
            czas = t - 380 + 20 * k + n
            dopisz(p, wiadomosc(f"a{k}", rodzic, czas, "assistant", [{"type": "text", "text": f"Krok {k + 1}: mierzę następny przypadek."}, {
                       "type": "toolCall", "id": f"c{k}", "name": "bash", "intent": "Mierzę", "arguments": {"command": f"pomiar {k}"}}],
                       stopReason="toolUse", usage={"input": 900, "output": 100, "cacheRead": 5000, "cost": {"total": 0.05}}),
                   {"type": "custom", "customType": "tool_execution_start", "id": f"n{k}", "parentId": f"a{k}", "timestamp": iso(czas),
                    "data": {"toolCallId": f"c{k}", "toolName": "bash", "args": {"command": f"pomiar {k}"}}})
            rodzic = f"n{k}"
            if k < 11:
                dopisz(p, wiadomosc(f"r{k}", rodzic, czas + 5, "toolResult", [{"type": "text", "text": f"wynik {k}"}],
                                    toolCallId=f"c{k}", toolName="bash", isError=False))
                rodzic = f"r{k}"
    return plik


@pytest.fixture
def panel_prac(tmp_path_factory, request):
    # Każda próba kończy inny proces i zostawia trwały wpis. Kolejna ma własną bazę i własną kolejkę.
    yield from uruchom_panel(tmp_path_factory, request)


@pytest.fixture
def prace(panel_prac, tmp_path_factory, request):
    panel = panel_prac
    tmp = tmp_path_factory.mktemp("prace")
    t, dom = time.time(), tmp / "dom"
    env = pytest.MonkeyPatch()
    request.addfinalizer(env.undo)
    env.setenv("HOME", str(dom))
    env.setenv("USERPROFILE", str(dom))
    env.setenv("JARVO_OMP", str(atrapa_omp.zrob(tmp / "atrapa")))
    env.setenv("ATRAPA_OMP", str(tmp / "atrapa"))

    def proces_tla(*args, **kwargs):
        p = subprocess.Popen(*args, **kwargs)
        def zatrzymaj():
            if p.stdin:
                p.stdin.close()
            p.terminate()
            p.wait(timeout=10)
        request.addfinalizer(zatrzymaj)
        return p
    log = tmp / "budowa.log"
    log.write_text("".join(f"{i}% gotowe\n" for i in range(1, 60)))
    proces = proces_tla(["sleep", "600"])
    pliki, wpisy = {}, {}
    for kol, (klucz, sid) in enumerate(SESJE.items()):
        pliki[klucz] = _sesja(dom, klucz, sid, t)
        (dom / klucz / "skrzynka" / "w-tle").mkdir(parents=True)
        (dom / klucz / "skrzynka" / "w-tle" / "1.json").write_text(json.dumps(
            {"pid": proces.pid, "opis": "Budowa paczki", "od": t - 90, "log": str(log)}))
        wpisy[klucz] = {"nazwa": f"Operator {klucz[-2:]}", "skrzynka": f"~/{klucz}/skrzynka", "czat": "-1", "watek": str(kol + 5),
                        "panel": {"zaplecze": "omp", "sesje": f"~/{klucz}/sesje", "sesja": sid, "cwd": str(tmp), "kolejnosc": kol}}
    # pomocnik innym narzędziem w kolejce, każde z własnym zgłoszeniem: prawdziwe procesy, odpowiedź na stdout do pliku
    k = tmp / "pomoc"
    (k / "bin").mkdir(parents=True)
    (k / "bin" / "agy").write_text("#!/bin/sh\necho 'Pierwsze zdanie odpowiedzi.'\necho $$ > pomocnik.pid\nread x\ncat dlugie.txt\n")
    (k / "bin" / "agy").chmod(0o700)
    (k / "dlugie.txt").write_text(DLUGIE)
    (k / "kolejka.log").write_text(time.strftime("%H:%M start kolejki\n%H:%M pomocnik sprawdza raport\n"))
    kolejka = proces_tla(["bash", "-c", "bin/agy --model gemini-4-neon --effort high -p 'Sprawdź raport o pamięci w kodzie panelu.' > odp.txt; true"],
                         stdin=subprocess.PIPE, cwd=k)
    klucz = "op-pom"
    pliki[klucz] = _sesja(dom, klucz, "0a0b0c0d-pom", t, podagenci=())
    zgloszenia = dom / klucz / "skrzynka" / "w-tle"
    zgloszenia.mkdir(parents=True)
    pid_pomocnika = k / "pomocnik.pid"
    czekaj(lambda: pid_pomocnika.is_file() and pid_pomocnika.stat().st_size)
    (zgloszenia / "1.json").write_text(json.dumps({"pid": kolejka.pid, "opis": "Kolejka przeglądu", "od": t - 60, "log": str(k / "kolejka.log")}))
    (zgloszenia / "2.json").write_text(json.dumps({"pid": int(pid_pomocnika.read_text()), "opis": "Neon", "od": t - 50, "pomocnik": {
        "nazwa": "Neon: raport", "model": "gemini-4-neon", "poziom": "high", "narzedzie": "agy"}}))
    wpisy[klucz] = {"nazwa": "Operator pom", "skrzynka": f"~/{klucz}/skrzynka", "czat": "-1", "watek": "9",
                    "panel": {"zaplecze": "omp", "sesje": f"~/{klucz}/sesje", "sesja": "0a0b0c0d-pom", "cwd": str(tmp), "kolejnosc": 9}}
    konfig = panel.home / "jarvo" / "konfig"
    konfig.mkdir(exist_ok=True)
    (konfig / "sesje.json").write_text(json.dumps(wpisy), encoding="utf-8")
    panel.api._silnik().rozmowcy.synchronizuj()
    return type("Prace", (), dict(panel=panel, pliki=pliki, dom=dom, kolejka=kolejka))


def _pole(loc):
    b = loc.bounding_box()
    return b["y"], b["y"] + b["height"], b["x"] + b["width"] / 2


def _kontekst(pw, prace, jezyk, szer, wys):
    telefon = szer < 600
    pamiec = [{"name": "hermes-locale", "value": jezyk}, {"name": "jarvo.poznanie.pominiete.v1", "value": "true"}]
    return pw.chromium.launch(executable_path=os.environ.get("CHROME") or None).new_context(
        viewport={"width": szer, "height": wys}, has_touch=telefon, is_mobile=telefon, locale=jezyk,
        storage_state={"cookies": [], "origins": [{"origin": prace.panel.adres, "localStorage": pamiec}]})


@pytest.mark.parametrize("jezyk,szer,wys", [("pl", 320, 320), ("en", 360, 360), ("en", 1280, 460)])
def test_w_niskim_oknie_da_sie_czytac_prace_i_wyslac_zdjecie(prace, jezyk, szer, wys):
    with sync_playwright() as pw:
        k = _kontekst(pw, prace, jezyk, szer, 740)
        s = k.new_page()
        s.goto(f"{prace.panel.adres}/jarvo#/o/s:op-{jezyk}")
        belka, lista = s.locator(".j-dok .j-po-g"), s.locator(".j-dok .j-po-l")
        belka.click()
        wiersz = lista.locator(".j-po-w", has_text="UkladListy")
        wiersz.click()
        podglad = lista.locator(".j-po-p")
        expect(podglad).to_contain_text("Krok 12")
        pole, wyslij = s.locator(".j-komp textarea"), s.locator(".j-wyslij")
        pole.fill("Opis do zdjęcia")
        s.set_viewport_size({"width": szer, "height": wys})

        def dostepne(element):
            # Sam bounding box nie ujawnia zasłonięcia przez przyklejony nagłówek lub menu.
            expect(element).to_be_in_viewport(ratio=0.99)
            assert element.evaluate("""e => {
              const r = e.getBoundingClientRect();
              return e.contains(document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2));
            }""")

        for zdjecie in (False, True):
            if zdjecie:
                s.locator("input[type=file]").first.set_input_files({"name": "a.png", "mimeType": "image/png", "buffer": PNG})
                expect(s.locator(".j-komp img")).to_have_count(1)
            if szer < 600:
                s.wait_for_function("document.documentElement.hasAttribute('data-klawiatura')")
            expect(wyslij).to_be_enabled()
            dostepne(wyslij)
            dostepne(belka)
            dostepne(wiersz)
            expect(podglad.get_by_text("Krok 12: mierzę następny przypadek.", exact=True)).to_be_in_viewport(ratio=0.99)
            assert podglad.evaluate("""e => {
              const r = e.getBoundingClientRect(), x = r.x + r.width / 2;
              let widac = 0;
              for (let y = Math.ceil(r.top); y < r.bottom; y++) if (e.contains(document.elementFromPoint(x, y))) widac++;
              return widac;
            }""") >= 32
        # Zmiana wysokości nie może też przenieść czytelnika z początku na koniec podglądu.
        podglad.evaluate("e => { e.scrollTop = 0; }")
        pierwszy = podglad.get_by_text("Krok 1: mierzę następny przypadek.", exact=True)
        expect(pierwszy).to_be_in_viewport()
        s.set_viewport_size({"width": szer, "height": wys + 50})
        expect(pierwszy).to_be_in_viewport()
        s.set_viewport_size({"width": szer, "height": wys})
        expect(pierwszy).to_be_in_viewport()
        wiersz.click()
        if szer < 600:
            s.wait_for_function("!document.documentElement.hasAttribute('data-klawiatura')")
        expect(wiersz).to_have_attribute("aria-expanded", "false")
        dostepne(wyslij)
        dostepne(belka)
        expect(pole).to_have_value("Opis do zdjęcia")
        k.browser.close()


@pytest.mark.parametrize("jezyk,szer,wys", [("pl", 390, 844), ("en", 1280, 850)])
def test_podagenci_w_rozmowie(prace, jezyk, szer, wys):
    t, klucz = TEKSTY[jezyk], f"op-{jezyk}"
    telefon, plik = szer < 600, prace.pliki[klucz]
    katalog = Path(os.environ["JARVO_ZRZUT"]) if os.environ.get("JARVO_ZRZUT") else None
    with sync_playwright() as pw:
        k = _kontekst(pw, prace, jezyk, szer, wys)
        s = k.new_page()
        s.set_default_timeout(15000)
        bledy, budzenia = [], []
        s.on("pageerror", lambda e: bledy.append(str(e)))
        s.on("request", lambda r: budzenia.append(r.url) if r.url.endswith("/obudz") else None)
        s.goto(f"{prace.panel.adres}/jarvo#/o/s:{klucz}")
        belka, lista = s.locator(".j-dok .j-po-g"), s.locator(".j-dok .j-po-l")
        expect(belka).to_contain_text(t["pasek"])

        def zrzut(nazwa):
            if katalog:
                s.wait_for_timeout(200)
                s.screenshot(path=katalog / f"{jezyk}-{nazwa}.png")

        def w_ekranie(gdzie, wysokosc=wys):
            b, w, l, q = _pole(belka), _pole(s.locator(".j-wyslij")), _pole(lista), _pole(s.locator(".j-komp"))
            assert b[0] >= 40 and w[1] <= wysokosc, f"{gdzie}: belka {b}, „Wyślij” {w} z {wysokosc}"
            assert l[0] >= 40 and abs(l[1] - b[0]) < 2 and b[1] <= q[0], f"{gdzie}: lista {l} nad belką {b}, a ta nad polem {q}"

        # otwarcie rozmowy budzi sesję: raz, choć strona rysuje się wiele razy
        assert len(budzenia) == 1 and (prace.dom / klucz / "skrzynka" / "przygotuj").exists()

        # meldunek programu to jedna szara linia, a nie dymek właściciela; całość po stuknięciu
        meldunek = s.locator(".j-msg-auto")
        expect(meldunek).to_contain_text("Bot nie ma połączenia od 10 minut.")
        assert "Sprawdź usługę" not in meldunek.inner_text() and "nie JARO" not in s.locator(".j-os").inner_text()
        assert meldunek.bounding_box()["height"] < 40 and "Automat" not in s.locator(".j-os").inner_text()
        meldunek.locator("button").click()
        expect(meldunek).to_contain_text("Sprawdź usługę i dziennik.")
        meldunek.locator("button").click()
        zrzut("1-rozmowa")

        # lista wyrasta w górę: pasek zostaje na miejscu, pod nim pole i „Wyślij”
        przed = _pole(belka)
        belka.click()
        expect(belka).to_contain_text(t["zwin"])
        wiersze = lista.locator("li:not(.j-po-procesy) > .j-po-w")
        expect(wiersze).to_have_count(3)                      # proces w tle stoi osobno, w zwiniętej linii
        assert abs(_pole(belka)[0] - przed[0]) < 2
        w_ekranie("lista")
        pierwszy = wiersze.nth(0).inner_text()
        for napis in ("PrzegladRaportu", "Opus 5.5", "high", "Porównaj trzy silniki pamięci na tym samym teście", "12", "$0.60"):
            assert napis in pierwszy, (napis, pierwszy)
        expect(lista.locator(".j-po-procesy")).to_contain_text(t["procesy"])
        lista.locator(".j-po-procesy > button").click()
        expect(lista).to_contain_text("Budowa paczki")
        expect(lista).to_contain_text("59% gotowe")
        lista.locator(".j-po-procesy > button").click()
        zrzut("2-lista")

        # otwarty wiersz: nagłówek stoi pod górną krawędzią listy i daje się stuknąć, także po przewinięciu treści
        for n in (0, 2):
            wiersz = wiersze.nth(n)
            wiersz.scroll_into_view_if_needed()
            wiersz.click()
            expect(s.locator(".j-po-p")).to_contain_text("Krok 12")
            s.wait_for_timeout(250)
            w_ekranie(f"wiersz {n}")
            if n:
                zrzut("3-podglad")
            s.locator(".j-po-p").evaluate("(el) => { el.scrollTop = 200; }")
            lista.evaluate("(el) => { el.scrollTop += 40; }")
            w, l = _pole(wiersz), _pole(lista)
            assert l[0] - 1 <= w[0] <= l[0] + 8, f"wiersz {n}: nagłówek {w}, lista {l}"
            s.mouse.click(w[2], (w[0] + w[1]) / 2)
            assert wiersz.get_attribute("aria-expanded") == "false"

        # klawiatura telefonu: lista niższa, pasek, pole i „Wyślij” dalej na ekranie
        if telefon:
            s.locator(".j-komp textarea").focus()
            s.set_viewport_size({"width": szer, "height": 470})
            s.wait_for_function("document.documentElement.hasAttribute('data-klawiatura')")
            s.wait_for_timeout(200)
            w_ekranie("klawiatura", 470)
            zrzut("4-klawiatura")
            # ze zdjęciem w polu, dalej przy klawiaturze i bez niej
            s.locator("input[type=file]").first.set_input_files({"name": "zdjecie.png", "mimeType": "image/png", "buffer": PNG})
            expect(s.locator(".j-komp img")).to_have_count(1)
            s.wait_for_timeout(200)
            w_ekranie("klawiatura i zdjęcie", 470)
            zrzut("4-klawiatura-zdjecie")
            s.set_viewport_size({"width": szer, "height": wys})
            s.wait_for_function("!document.documentElement.hasAttribute('data-klawiatura')")
            w_ekranie("zdjęcie")
            # wyjście z aplikacji zabiera klawiaturę, więc pole oddaje fokus i następne stuknięcie znowu ją wysuwa
            assert s.evaluate("document.activeElement.tagName") == "TEXTAREA"
            s.evaluate("""() => { Object.defineProperty(document, "hidden", { configurable: true, value: true });
              document.dispatchEvent(new Event("visibilitychange")); delete document.hidden; }""")
            assert s.evaluate("document.activeElement.tagName") != "TEXTAREA"
        assert len(budzenia) == 1

        # koniec podagenta: wpis na osi i mniejsza liczba na pasku bez odświeżania
        dopisz(plik.with_suffix("") / "UkladListy.jsonl",
               wiadomosc("r11", "n11", time.time(), "toolResult", [{"type": "text", "text": "wynik 11"}], toolCallId="c11", toolName="bash"),
               wiadomosc("k", "r11", time.time(), "assistant", [{"type": "text", "text": f"{t['odp']} Raport: https://example.com/a/b/118\n\n{DLUGIE}"}],
                         stopReason="stop", usage={"input": 10, "output": 5, "cost": {"total": 0.01}}))
        expect(belka).to_contain_text(t["dwa"])
        koniec = s.locator(".j-kp")
        expect(koniec).to_contain_text(t["odp"])
        assert "UkladListy" in koniec.inner_text() and t["koniec"] in koniec.inner_text() and "Akapit 80" not in koniec.inner_text()
        link = koniec.locator(".j-kp-l a")
        assert (link.inner_text(), link.get_attribute("href")) == ("example.com/…/118", "https://example.com/a/b/118")
        belka.click()
        zrzut("5-koniec")
        koniec.locator(".j-kp-g").click()
        expect(koniec).to_contain_text("Akapit 80")
        assert s.evaluate("document.documentElement.scrollWidth <= innerWidth")
        s.reload()
        expect(s.locator(".j-kp")).to_have_count(1)           # koniec jest zapisany w rozmowie
        expect(belka).to_contain_text(t["dwa"])
        # Dwie sesje omp, ten sam katalog roboczy. Wynik może należeć tylko do pierwszej.
        s.goto(f"{prace.panel.adres}/jarvo#/o/s:op-pom")
        expect(belka).to_contain_text("1 subagent")
        belka.click()
        expect(lista).to_contain_text("Neon")
        expect(lista).not_to_contain_text("PrzegladRaportu")
        expect(koniec).to_have_count(0)
        s.go_back()
        expect(belka).to_contain_text(t["dwa"])
        expect(koniec).to_contain_text(t["odp"])
        assert not bledy, bledy
        k.browser.close()


@pytest.mark.parametrize("jezyk,szer", [("pl", 390), ("en", 1366)])
@pytest.mark.parametrize("koniec", [False, True])
def test_zmiana_pracy_miedzy_wczytaniem_listy_a_podlaczeniem_strumienia(prace, tmp_path, jezyk, szer, koniec):
    klucz = f"op-{jezyk}"
    czujnik = prace.panel.api._silnik().rozmowcy.podagenci
    def pracuja():
        return {p["nazwa"] for p in czujnik.stan(f"s:{klucz}")["podagenci"] if p["stan"] == "pracuje"}
    czekaj(lambda: "UkladListy" in pracuja(), opis="pierwsza lista")
    with sync_playwright() as pw:
        k = _kontekst(pw, prace, jezyk, szer, 800)
        s = k.new_page()
        zatrzymane = []
        s.route("**/strumien?**", zatrzymane.append, times=1)
        with s.expect_request("**/strumien?**", timeout=9000):
            s.goto(f"{prace.panel.adres}/jarvo#/o/s:{klucz}", wait_until="domcontentloaded")
        belka = s.locator(".j-dok .j-po-g")
        expect(belka).to_contain_text(TEKSTY[jezyk]["pasek"])
        katalog_prac = prace.pliki[klucz].with_suffix("")
        if koniec:
            dopisz(katalog_prac / "UkladListy.jsonl",
                   wiadomosc("r11", "n11", time.time(), "toolResult", [{"type": "text", "text": "ok"}], toolCallId="c11", toolName="bash"),
                   wiadomosc("k", "r11", time.time(), "assistant", [{"type": "text", "text": "OK"}], stopReason="stop"))
            czekaj(lambda: "UkladListy" not in pracuja(), opis="koniec pracy przed połączeniem")
        else:
            nowa = _sesja(tmp_path, klucz, "nowa", time.time(), podagenci=("WlasnieRuszyla",))
            nazwa = "WlasnieRuszyla.jsonl"
            (nowa.with_suffix("") / nazwa).rename(katalog_prac / nazwa)
            czekaj(lambda: "WlasnieRuszyla" in pracuja(), opis="nowa praca przed połączeniem")
        droga, = zatrzymane
        droga.continue_()
        expect(belka).to_contain_text(TEKSTY[jezyk]["dwa"] if koniec else "4 subagent")
        belka.click()
        expect(s.locator(".j-dok .j-po-w", has_text="UkladListy" if koniec else "WlasnieRuszyla")).to_have_count(0 if koniec else 1)
        if katalog := os.environ.get("JARVO_ZRZUT"):
            s.screenshot(path=Path(katalog) / f"zmiana-pracy-{jezyk}-{koniec}.png")
        k.browser.close()


@pytest.mark.parametrize("jezyk,szer", [("pl", 390), ("en", 1366)])
def test_spozniony_podglad_nie_cofa_pracy_i_nie_przechodzi_do_innej_sesji(prace, jezyk, szer):
    """Dwie sesje z tym samym katalogiem i nazwą pracy. Starszy odczyt wraca po nowszym."""
    klucz, drugi = "op-pl", "op-en"
    plik = prace.pliki[klucz].with_suffix("") / "PrzegladRaportu.jsonl"
    # Odwracamy kolejność odczytów już istniejącej pracy, nie pierwszej synchronizacji czujnika.
    czujnik = prace.panel.api._silnik().rozmowcy.podagenci
    for sesja in (klucz, drugi):
        czekaj(lambda: any(p["nazwa"] == "PrzegladRaportu" and p["stan"] == "pracuje"
                           for p in czujnik.stan(f"s:{sesja}")["podagenci"]), opis=f"podagent {sesja}")
    znacznik = "Nowy pomiar A" if jezyk == "pl" else "New measurement A"
    with sync_playwright() as pw:
        k = _kontekst(pw, prace, jezyk, szer, 860)
        s = k.new_page()
        s.set_default_timeout(12000)
        belka = s.locator(".j-dok .j-po-g")
        wiersz = s.locator(".j-dok .j-po-w", has_text="PrzegladRaportu")
        widok = s.locator(".j-dok .j-po-p")
        def otworz(sesja):
            s.goto(f"{prace.panel.adres}/jarvo#/o/s:{sesja}")
            expect(belka).to_contain_text(TEKSTY[jezyk]["pasek"])
            belka.click()
            wiersz.click()
        oczekuje = []
        adres = "**/praca/p.PrzegladRaportu"
        s.route(adres, oczekuje.append, times=1)
        with s.expect_request(adres) as pierwsza:
            otworz(klucz)
        expect(widok).to_be_visible()
        droga, = oczekuje
        starsza = droga.fetch()
        assert starsza.ok and "Krok 12" in starsza.text() and znacznik not in starsza.text()
        t = time.time()
        dopisz(plik, wiadomosc("r11", "n11", t, "toolResult", [{"type": "text", "text": "wynik 11"}],
                              toolCallId="c11", toolName="bash", isError=False),
               wiadomosc("a12", "r11", t, "assistant", [{"type": "text", "text": znacznik},
                          {"type": "toolCall", "id": "c12", "name": "read", "arguments": {"path": "dane.txt"}}],
                          stopReason="toolUse"),
               {"type": "custom", "customType": "tool_execution_start", "id": "n12", "parentId": "a12",
                "timestamp": iso(t), "data": {"toolCallId": "c12", "toolName": "read", "args": {"path": "dane.txt"}}})
        expect(widok).to_contain_text(znacznik, timeout=12000)
        droga.fulfill(response=starsza)
        pierwsza.value.response().finished()
        s.evaluate("() => new Promise(ok => requestAnimationFrame(() => requestAnimationFrame(ok)))")
        assert znacznik in widok.inner_text()
        if katalog := os.environ.get("JARVO_ZRZUT"):
            s.screenshot(path=Path(katalog) / f"kroki-{jezyk}.png")
        otworz(drugi)
        expect(widok).to_contain_text("Krok 12")
        expect(widok).not_to_contain_text(znacznik)
        otworz(klucz)
        expect(widok).to_contain_text(znacznik)
        k.browser.close()


def test_kolejka_z_pomocnikiem_wyglada_jak_podagent(prace):
    with sync_playwright() as pw:
        k = _kontekst(pw, prace, 'pl', 390, 844)
        s = k.new_page()
        s.set_default_timeout(15000)
        s.goto(f"{prace.panel.adres}/jarvo#/o/s:op-pom")
        belka, podglad = s.locator(".j-dok .j-po-g"), s.locator(".j-po-p")
        expect(belka).to_contain_text("1 subagent pracuje")       # kolejka i jej pomocnik to jedna praca
        belka.click()
        wiersz = s.locator(".j-dok .j-po-l li > .j-po-w")
        expect(wiersz).to_have_count(1)
        for napis in ("Kolejka przeglądu", "Gemini 4 Neon", "Neon: raport"):
            assert napis in wiersz.inner_text(), wiersz.inner_text()
        wiersz.click()
        for napis in ("Zlecenie", "pomocnik sprawdza raport", "Pierwsze zdanie odpowiedzi."):
            expect(podglad).to_contain_text(napis)
        podglad.locator(".j-po-zl summary").first.click()
        expect(podglad).to_contain_text("Sprawdź raport o pamięci w kodzie panelu.")
        assert podglad.locator(".j-po-log").count() == 0          # wiersze z godziną to kroki, a nie koniec pliku
        if os.environ.get("JARVO_ZRZUT"):
            s.screenshot(path=Path(os.environ["JARVO_ZRZUT"], "pomocnik.png"))
        prace.kolejka.communicate(b"\n", timeout=5)
        koniec = s.locator(".j-kp")
        expect(koniec).to_contain_text("Kolejka przeglądu")
        expect(koniec).to_contain_text("Pierwsze zdanie odpowiedzi.")
        expect(belka).to_have_count(0)                            # skończona znika z paska od razu
        koniec.locator(".j-kp-g").click()
        expect(koniec).to_contain_text("Akapit 80")
        if os.environ.get("JARVO_ZRZUT"):
            s.screenshot(path=Path(os.environ["JARVO_ZRZUT"], "pomocnik-koniec.png"))
        k.browser.close()


def test_pisanie_po_przerwie_budzi_sesje(prace):
    """Rozmowa otwarta od godziny, sesja zdążyła zasnąć: pierwsza litera ją budzi, następne już nie."""
    with sync_playwright() as pw:
        k = _kontekst(pw, prace, 'pl', 1280, 850)
        s = k.new_page()
        s.set_default_timeout(15000)
        budzenia = []
        s.on("request", lambda r: budzenia.append(r.url) if r.url.endswith("/obudz") else None)
        s.goto(f"{prace.panel.adres}/jarvo#/o/s:op-pl")
        pole = s.locator(".j-komp textarea")
        pole.press_sequentially("abc")
        s.wait_for_timeout(300)
        assert len(budzenia) == 1                                 # dopiero co otwarta: pisanie nie prosi drugi raz
        s.evaluate("() => { const t = Date.now; Date.now = () => t() + 3600000; }")
        with s.expect_request(lambda r: r.url.endswith("/obudz")):
            pole.press("d")
        pole.press_sequentially("efg")
        s.wait_for_timeout(300)
        assert len(budzenia) == 2
        s.goto(f"{prace.panel.adres}/jarvo#/o/f:jarvo")           # agent Hermesa nie ma sesji do budzenia
        s.locator(".j-komp textarea").fill("abc")
        s.wait_for_timeout(300)
        assert len(budzenia) == 2
        k.browser.close()


@pytest.mark.parametrize("jezyk,czeka,wolny", [("pl", "czeka w tle", "wolny"), ("en", "waiting in background", "idle")])
@pytest.mark.parametrize("spozniony", [False, True])
def test_sami_podagenci_bez_osobnego_procesu(prace, jezyk, czeka, wolny, spozniony):
    klucz = f"op-{jezyk}"
    proces = prace.dom / klucz / "skrzynka" / "w-tle" / "1.json"
    proces.rename(proces.with_suffix(".zakonczony"))
    rozmowcy = prace.panel.api._silnik().rozmowcy

    def stan_serwera():
        return next(r["stan"] for r in rozmowcy.lista() if r["klucz"] == f"s:{klucz}")

    if spozniony:
        czekaj(lambda: stan_serwera() == "w_tle", opis="same prace na serwerze")
    with sync_playwright() as pw:
        k = _kontekst(pw, prace, jezyk, 360, 640)
        s = k.new_page()
        zatrzymane = []
        if spozniony:
            s.route("**/strumien?**", zatrzymane.append, times=1)
        s.goto(f"{prace.panel.adres}/jarvo#/o/s:{klucz}", wait_until="domcontentloaded")
        belka, stan = s.locator(".j-dok .j-po-g"), s.locator(".j-sygn")
        expect(belka).to_contain_text(TEKSTY[jezyk]["pasek"])
        expect(stan).to_have_text(czeka)
        if katalog := os.environ.get("JARVO_ZRZUT"):
            s.screenshot(path=Path(katalog) / f"bez-procesu-{jezyk}-{spozniony}.png")
        for plik in prace.pliki[klucz].with_suffix("").glob("*.jsonl"):
            dopisz(plik, wiadomosc("r11", "n11", time.time(), "toolResult", [{"type": "text", "text": "ok"}], toolCallId="c11", toolName="bash"),
                   wiadomosc("k", "r11", time.time(), "assistant", [{"type": "text", "text": "OK"}], stopReason="stop"))
        if spozniony:
            czekaj(lambda: stan_serwera() == "wolny", opis="koniec ostatniej pracy przed podłączeniem strumienia")
            droga, = zatrzymane
            droga.continue_()
        expect(stan).to_have_text(wolny)
        expect(s.locator(".j-kp")).to_have_count(3)
        k.browser.close()


@pytest.mark.parametrize("jezyk,stop,opis", [
    ("pl", "stop", "skończył"), ("en", "stop", "finished"),
    ("pl", "aborted", "zatrzymany"), ("en", "aborted", "stopped"),
    ("pl", "error", "padł"), ("en", "error", "failed"),
])
def test_trwale_powiadomienie_o_koncu_na_telefonie(prace, jezyk, stop, opis):
    """Odczyt rzeczywistych powiadomień Chrome. Na telefonie sam konstruktor Notification nie wystarcza."""
    klucz = f"op-{jezyk}"
    katalog = prace.pliki[klucz].with_suffix("")
    with sync_playwright() as pw:
        k = _kontekst(pw, prace, jezyk, 390, 844)
        k.grant_permissions(["notifications"], origin=prace.panel.adres)
        s = k.new_page()
        with s.expect_response(lambda r: "/jarvo-hq/strumien?" in r.url and r.ok):
            s.goto(f"{prace.panel.adres}/jarvo#/o/f:jarvo")
        s.locator(".j-komp textarea").wait_for()
        t = time.time()
        dopisz(katalog / "PrzegladRaportu.jsonl",
               wiadomosc("r11", "n11", t, "toolResult", [{"type": "text", "text": "OK"}], toolCallId="c11", toolName="bash"),
               wiadomosc("k", "r11", t, "assistant", [{"type": "text", "text": "Raport 23."}], stopReason=stop))
        def powiadomienia():
            return s.evaluate("""async () => {
              const reg = await navigator.serviceWorker.getRegistration('/dashboard-plugins/jarvo-hq/dist/powiadomienia/');
              if (!reg?.active) return [];
              return (await reg.getNotifications()).map(n => [n.title, n.body, n.data]);
            }""")

        [(tytul, tresc, trasa)] = czekaj(powiadomienia, opis=f"powiadomienie {stop} ({jezyk})")
        assert tytul == f"Operator {jezyk} · Jarvo"
        assert f"PrzegladRaportu: {opis}" in tresc
        assert trasa == f"#/o/s:{klucz}"
        s.goto(prace.panel.adres + "/jarvo" + trasa)
        wpis = s.locator(".j-kp", has_text="PrzegladRaportu")
        expect(wpis).to_have_count(1)
        expect(wpis.locator(".j-kp-st")).to_contain_text(opis)
        if stop == "stop":
            wpis.locator(".j-kp-g").click()
            expect(wpis.locator(".j-kp-w")).to_contain_text("Raport 23.")
        if katalog_zrzutow := os.environ.get("JARVO_ZRZUT"):
            s.screenshot(path=Path(katalog_zrzutow) / f"powiadomienie-{jezyk}-{stop}.png")
        k.browser.close()


def test_konce_z_kilku_sekund_to_jedno_powiadomienie(prace):
    """Dwaj podagenci kończą, gdy właściciel patrzy na inną rozmowę: drugi koniec podmienia pierwszy (ten sam `tag`),
    a stuknięcie otwiera ekran rozmówcy."""
    katalog = prace.pliki["op-en"].with_suffix("")
    with sync_playwright() as pw:
        k = _kontekst(pw, prace, 'en', 1280, 850)
        k.add_init_script("""
          window.__pow = []; window.Notification = class { constructor(tytul, o) { Object.assign(this, { tytul, ...o }); __pow.push(this); } close() {} };
          Notification.permission = "granted"; Notification.requestPermission = async () => "granted";""")
        s = k.new_page()
        s.set_default_timeout(15000)
        s.goto(f"{prace.panel.adres}/jarvo#/o/f:jarvo")
        s.locator(".j-komp textarea").wait_for()
        s.wait_for_timeout(1500)                                  # strumień połączony
        for nazwa, tresc in (("PrzegladRaportu", "Two errors found."), ("SilnikiPamieci", "The third engine wins.")):
            t = time.time()
            dopisz(katalog / f"{nazwa}.jsonl",
                   wiadomosc("r11", "n11", t, "toolResult", [{"type": "text", "text": "wynik"}], toolCallId="c11", toolName="bash"),
                   wiadomosc("k", "r11", t, "assistant", [{"type": "text", "text": tresc}], stopReason="stop"))
            s.wait_for_function("(n) => __pow.some((p) => p.body.includes(n))", arg=nazwa)
        p = s.evaluate("__pow.map((p) => [p.tytul, p.body, p.tag])")
        assert [x[:2] for x in p] == [["Operator en · Jarvo", "PrzegladRaportu: finished. Two errors found."],
                                      ["Operator en · Jarvo", "2 jobs ended: PrzegladRaportu, SilnikiPamieci"]]
        assert p[0][2] == p[1][2]
        s.evaluate("__pow[1].onclick()")
        expect(s.locator(".j-kp", has_text="The third engine wins.")).to_have_count(1)
        assert s.url.endswith("#/o/s:op-en")
        k.browser.close()


@pytest.mark.parametrize("jezyk,opis", [("pl", "wynik niepotwierdzony"), ("en", "result unconfirmed")])
def test_koniec_bez_kodu_nie_oznacza_sukcesu(prace, monkeypatch, jezyk, opis):
    klucz = f"op-{jezyk}"
    with sync_playwright() as pw:
        k = _kontekst(pw, prace, jezyk, 390, 844)
        s = k.new_page()
        s.goto(f"{prace.panel.adres}/jarvo#/o/s:{klucz}")
        s.locator(".j-komp textarea").wait_for()
        # System bez pidfd. Proces naprawdę kończy się błędem bez transkryptu.
        monkeypatch.delattr(os, "pidfd_open", raising=False)
        with subprocess.Popen(["sh", "-c", "read x; exit 3"], stdin=subprocess.PIPE) as proces:
            plik = prace.dom / klucz / "skrzynka" / "w-tle" / f"{proces.pid}.json"
            plik.write_text(json.dumps({"pid": proces.pid, "od": time.time(), "pomocnik": {
                "nazwa": "RaportTest", "model": "test", "narzedzie": "agy"}}))
            belka = s.locator(".j-dok .j-po-g")
            belka.click(timeout=10000)
            expect(s.locator(".j-po-l")).to_contain_text("RaportTest", timeout=10000)
            belka.click()
            proces.communicate(b"done\n", timeout=5)
        wynik = s.locator('.j-kp[data-koniec-pracy="koniec"]', has_text="RaportTest")
        expect(wynik).to_contain_text(opis, timeout=10000)
        assert wynik.locator(".j-kp-n").evaluate("e => e.scrollWidth <= e.clientWidth && e.scrollHeight <= e.clientHeight")
        assert s.evaluate("document.documentElement.scrollWidth <= innerWidth")
        if os.environ.get("JARVO_ZRZUT"):
            wynik.screenshot(path=Path(os.environ["JARVO_ZRZUT"], f"bez-kodu-{jezyk}.png"))
        k.browser.close()
