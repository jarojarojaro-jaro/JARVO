"""Uruchamiany osobno przez pytest: Chromium, Playwright, uvicorn i pakiety react oraz react-dom 18 w NODE_MODULES.
Kompozytor panelu z prawdziwymi trasami, silnikiem, skrzynką sesji omp (atrapa programu) i serwerem listy modeli dostawcy:
wybór modelu i wysiłku bez czekania na odświeżanie, wycofany model, limit i reset konta, po polsku i angielsku."""
import json
import os
import re
import shutil
import socket
import threading
import time
from contextlib import contextmanager
from pathlib import Path
from types import SimpleNamespace

import pytest
import uvicorn
import yaml
from fastapi import APIRouter
from fastapi.responses import HTMLResponse, Response
from fastapi.staticfiles import StaticFiles
from playwright.sync_api import sync_playwright

from conftest import REPO, load_script
from hqbuild import pakiety_css
from test_centrum_silnik import M, P, Centrum, czekaj, trasy
from test_odswiezanie_omp import Dostawca

KO = load_script("hq/plugin/klucze_omp.py", "jarvo_test_mch_klucze")
OD = load_script("hq/plugin/odswiezanie_omp.py", "jarvo_test_mch_odswiezanie")
LI = load_script("hq/plugin/limity.py", "jarvo_test_mch_limity")
STARY, NOWY = "fortytwo-api/deepseek/deepseek-v4.1-flash-1017", "fortytwo-api/fortytwo/laser-blue"


def strona_js(zrodla: Path) -> str:
    web, node = REPO / "hq" / "web", Path(os.environ["NODE_MODULES"])
    js = "\n;".join(p.read_text(encoding="utf-8") for p in (
        web / "vendor/htm.umd.js", node / "react/umd/react.production.min.js", node / "react-dom/umd/react-dom.production.min.js"))
    js += "\n;window.__HERMES_PLUGIN_SDK__ = {React:window.React,hooks:window.React}; (function(){\n"
    js += "\n".join(p.read_text(encoding="utf-8") for p in sorted(zrodla.glob("*.js")))
    return js + """
function Widok() {
  const [w, setW] = useState(new URLSearchParams(location.search).get("w"));
  const [koord, setKoord] = useState("jarvo");
  window.pokaz = setW; window.koordynuj = setKoord;
  const [ust, setUst] = useState(false);
  window.ustawienia = setUst;
  window.zmienKonto = limityPoZapisie;
  return html`<div class="jarvo-app" style=${{ height: "100vh", display: "flex", flexDirection: "column", justifyContent: "flex-end" }}>
    <${Kompozytor} key=${w || "start"} watek=${w || null} start=${!w} staly=${!!w} koordynator=${koord}/>${ust && html`<${SekcjaUzycie}/>`}<${Toasty}/></div>`;
}
ReactDOM.createRoot(document.querySelector('main')).render(React.createElement(Widok));
})();"""


@pytest.fixture
def s(tmp_path, monkeypatch):
    c, d = Centrum(tmp_path, monkeypatch), Dostawca()
    kat = tmp_path / "omp-agent"
    kat.mkdir()
    monkeypatch.setenv("PI_CODING_AGENT_DIR", str(kat))
    monkeypatch.setenv("FORTYTWO_API_KEY", "proba-listy-1234")
    yml = kat / "models.yml"
    yml.write_text(f"providers:\n  fortytwo-api:\n    baseUrl: http://127.0.0.1:{d.port}/v1\n    api: openai-completions\n"
                   f"    apiKey: FORTYTWO_API_KEY\n    models:\n      - id: {STARY.split('/', 1)[1]}\n"
                   "      - id: qwen/qwen4-35b-a3b\n", encoding="utf-8")
    raport = tmp_path / "raport.json"
    program = tmp_path / "omp-usage"
    program.write_text(f"#!/bin/sh\necho \"$@\" >> {tmp_path}/wolane\n[ \"$2\" = invalidate ] && exit 0\n"
                       f"[ \"$2\" = --history ] && echo '{{\"entries\":[]}}' && exit 0\ncat {raport}\n", encoding="utf-8")
    program.chmod(0o700)

    def zuzycie(*okna, sprzed_s=0):
        raport.write_text(json.dumps({"accountsWithoutUsage": [], "reports": [
            {"provider": "fortytwo-api", "fetchedAt": (time.time() - sprzed_s) * 1000, "metadata": {"email": "wl@x.pl"}, "limits": [
                {"scope": {}, "window": {"id": i, **({"resetsAt": (time.time() + za) * 1000} if za else {})},
                 "amount": {"usedFraction": p / 100}} for i, p, za in okna]}]}), encoding="utf-8")
    zuzycie(("5h", 97, 9000), ("7d", 60, 90000))

    def lista_omp(env=None):
        modele = yaml.safe_load(yml.read_text(encoding="utf-8"))["providers"]["fortytwo-api"]["models"]
        return [{"model": f"fortytwo-api/{m['id']}", "provider": "fortytwo-api", "nazwa": m["id"], "okno": 1_048_576,
                 "myslenie": ["low", "medium", "high", "xhigh"]} for m in modele]
    odsw = OD.Odswiezanie(klucze=KO, wpisy=lambda: (), env=M.omp_sesje.env_sekretow, program=lambda: None)
    wyk = M.komendy.Wykonawca(m=M, lista_omp=lista_omp, rejestr=lambda: [], odswiezanie=odsw, opcje_profilu=lambda _a: None,
                              okno=lambda _p, w: {"model": (w or {}).get("model") or "gpt-5.4", "provider": "openai-codex", "okno": 100_000})
    app, router = c.k.app, APIRouter(route_class=M.ochrona.Trasa)
    M.komendy.dolacz(router, m=M, trasy=trasy, silnik=lambda: c.sil, agenci=c.agenci, hub=c.hub, log=c.logi.append, wykonawca=wyk)
    LI.dolacz(router, limity=LI.Limity(program=lambda: str(program), opcjonalne=(), dane=c.home))
    app.include_router(router, prefix=P)
    web = REPO / "hq" / "web"
    css = "\n".join(pakiety_css((web / "style.css").read_text(encoding="utf-8")).values())
    js = strona_js(web / "src")
    app.mount("/kroje", StaticFiles(directory=web / "fonts/tars"))
    app.get("/")(lambda: HTMLResponse('<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width">'
                                      '<link rel="icon" href="data:,"><link rel="stylesheet" href="/styl"><body style="margin:0"><main></main>'
                                      '<script src="/widok"></script>'))
    app.get("/widok")(lambda: Response(js, media_type="application/javascript"))
    app.get("/styl")(lambda: Response(css, media_type="text/css"))
    w = c.sil.rejestr.omp.wpisy(c.home)["op"]
    M.omp_sesje.ustaw_model_skrzynki(w, STARY)
    with socket.socket() as gniazdo:
        gniazdo.bind(("127.0.0.1", 0))
        gniazdo.listen()
        serwer = uvicorn.Server(uvicorn.Config(app, log_level="warning"))
        watek = threading.Thread(target=serwer.run, kwargs={"sockets": [gniazdo]})
        watek.start()
        try:
            yield SimpleNamespace(c=c, d=d, w=w, yml=yml, odsw=odsw, wyk=wyk, zuzycie=zuzycie, wolane=tmp_path / "wolane",
                                  url=f"http://127.0.0.1:{gniazdo.getsockname()[1]}/", op=c.wid("s:op"))
        finally:
            d.pusc.set()
            serwer.should_exit = True
            watek.join(timeout=5)
            c.zamknij()
            d.http.shutdown()


def _do(page, warunek, czas_s=15) -> None:
    """Czeka na warunek po stronie testu, a zdarzenia przeglądarki idą dalej."""
    koniec = time.monotonic() + czas_s
    while not warunek():
        assert time.monotonic() < koniec, "nie doczekałem się"
        page.wait_for_timeout(100)


@contextmanager
def _strona(s, w, **kw):
    with sync_playwright() as pw:
        przegladarka = pw.chromium.launch(executable_path=os.environ.get("CHROME") or shutil.which("chromium"))
        try:
            szer = kw.get("szerokosc", 1280)
            page = przegladarka.new_page(viewport={"width": szer, "height": 860}, timezone_id="Europe/Warsaw",
                                         has_touch=szer < 640, is_mobile=szer < 640)
            if "jezyk" in kw:
                page.add_init_script(f"localStorage.setItem('hermes-locale', {json.dumps(kw['jezyk'])})")
            page.set_default_timeout(8000)
            for wzor, trasa in kw.get("trasy", {}).items():
                page.route(wzor, trasa)
            page.goto(f"{s.url}?w={w}")
            yield page
        finally:
            przegladarka.close()


def _otworz_mierzac(page, przycisk, gotowe) -> dict:
    """Od kliknięcia pigułki do widocznego wyboru w ms i czy po drodze mignęło wczytywanie."""
    page.evaluate("""([gotowe]) => {
      window.__m = { wczytywanie: false, t: 0 };
      const patrz = () => {
        const okno = document.querySelector('.j-wys');
        if (okno && /Wczytuję|Loading|Nie udało|Could not/.test(okno.textContent)) window.__m.wczytywanie = true;
        const el = okno && okno.querySelector(gotowe);
        if (el && el.offsetParent && getComputedStyle(okno).visibility !== 'hidden') { window.__m.ms = performance.now() - window.__m.t; return; }
        requestAnimationFrame(patrz);
      };
      document.addEventListener('click', () => { window.__m.t = performance.now(); requestAnimationFrame(patrz); }, { once: true, capture: true });
    }""", [gotowe])
    przycisk.click()
    page.wait_for_function("window.__m.ms !== undefined")
    return page.evaluate("window.__m")


@pytest.mark.parametrize("jezyk,szerokosc", [("pl", 390), ("en", 1280)])
def test_modele_wysilek_i_limit(s, jezyk, szerokosc):
    L = lambda pl, en: pl if jezyk == "pl" else en          # noqa: E731
    s.d.pusc.clear()                                        # dostawca nie odpowiada na listę modeli
    s.d.odp = (200, {"data": [{"id": NOWY.split("/", 1)[1]}, {"id": "qwen/qwen4-35b-a3b"}]})
    with sync_playwright() as pw:
        przegladarka = pw.chromium.launch(executable_path=os.environ.get("CHROME") or shutil.which("chromium"))
        try:
            page = przegladarka.new_page(viewport={"width": szerokosc, "height": 860}, timezone_id="Europe/Warsaw",
                                         has_touch=szerokosc < 640)
            page.set_default_timeout(6000)
            bledy = []
            page.on("pageerror", lambda e: bledy.append(str(e)))
            page.add_init_script(f"localStorage.setItem('hermes-locale','{jezyk}')")
            page.goto(f"{s.url}?w={s.op}")
            pigulka = page.locator(".j-pig-w .j-pig").first
            pigulka.wait_for()
            assert "1017" in pigulka.inner_text()
            page.wait_for_timeout(1500)

            # wybór w 300 ms mimo dostawcy, który milczy; osiem otwarć, żadnego „Wczytuję…”
            wyniki = []
            for _ in range(4):
                wyniki.append(_otworz_mierzac(page, pigulka, ".j-wm-m"))
                page.keyboard.press("Escape")
                page.locator(".j-wys").wait_for(state="detached")
                wyniki.append(_otworz_mierzac(page, page.locator(".j-pig.is-zb").first, ".j-ww-zegar"))
                page.keyboard.press("Escape")
                page.locator(".j-wys").wait_for(state="detached")
            print(jezyk, szerokosc, [round(x["ms"]) for x in wyniki])
            assert all(x["ms"] < 300 and not x["wczytywanie"] for x in wyniki), wyniki
            assert not s.d.pusc.is_set()

            # lista w otwartym oknie zmienia się sama: nowy model, a model rozmowy z ostrzeżeniem
            pigulka.click()
            page.get_by_text(L("Odświeżam listę modeli…", "Refreshing the model list…")).wait_for()
            s.d.pusc.set()
            page.locator(".j-wm-m", has_text="laser-blue").wait_for(timeout=15000)
            ostrzezenie = L("Dostawca wycofał ten model. Wybierz inny.", "The provider retired this model. Choose another one.")
            page.locator(".j-wm-wybrany").get_by_text(ostrzezenie).wait_for()
            assert ostrzezenie in pigulka.get_attribute("title") and "is-uwaga" in pigulka.get_attribute("class")
            if os.environ.get("MODELE_ZRZUT") and jezyk == "pl":
                page.screenshot(path=os.environ["MODELE_ZRZUT"])

            # model i wysiłek tuż po sobie: zapisują się oba i zostają po przeładowaniu
            page.locator(".j-wm-m", has_text="laser-blue").click()
            page.locator(".j-pig.is-zb").first.click()
            suwak = page.locator(".j-ww-suwak")
            suwak.wait_for()
            suwak.focus()
            page.keyboard.press("End")
            page.keyboard.press("Enter")
            czekaj(lambda: M.omp_sesje.opcje_skrzynki(s.w)["myslenie"] == "xhigh")
            assert M.omp_sesje.model_skrzynki(s.w) == NOWY
            page.reload()
            page.get_by_role("button", name="Laser Blue").wait_for()
            page.locator(".j-pig.is-zb", has_text="xhigh").wait_for(state="attached")      # telefon: same słupki
            assert "is-uwaga" not in pigulka.get_attribute("class")

            # reset użyty u dostawcy, który dla pustych okien nie podaje godziny: stuknięcie pokazuje go od razu
            limit = page.locator(".j-pig-l")
            limit.get_by_text("97% · 60%").wait_for(state="attached")
            s.zuzycie(("5h", 0, None), ("7d", 0, None))
            limit.click()
            reset = page.locator("[data-reset]")
            reset.wait_for()
            assert re.fullmatch(L(r"reset wykorzystany \d{1,2} \S+, (ok\. )?\d\d:\d\d", r"reset used .*\d.*, (around )?\d.*\d\d.*"),
                                reset.inner_text()), reset.inner_text()
            limit.get_by_text("0% · 0%").wait_for(state="attached")
            assert "usage invalidate" in s.wolane.read_text()
            page.reload()
            limit.get_by_text("0% · 0%").wait_for(state="attached")
            limit.click()
            reset.wait_for()
            assert page.evaluate("document.documentElement.scrollWidth <= innerWidth")
            page.keyboard.press("Escape")

            # nowa rozmowa: domyślny model na pigułce, wybór czeka na pierwszą wiadomość
            page.evaluate("pokaz(null)")
            page.get_by_role("button", name="GPT 5.4").wait_for()
            page.wait_for_timeout(500)
            m = _otworz_mierzac(page, pigulka, ".j-wm-g")
            assert m["ms"] < 300 and not m["wczytywanie"], m
            page.locator(".j-wm-g", has_text="Claude").click()
            page.locator(".j-wm-m", has_text="claude-sonnet-5").click()
            page.get_by_role("button", name="Sonnet 5").wait_for()
            assert not bledy
        finally:
            przegladarka.close()


def test_awaria_listy_w_oknie_i_powrot(s):
    """Lista nie doszła: okno mówi to wprost i samo próbuje dalej; po powrocie serwera pokazuje modele bez zamykania."""
    with sync_playwright() as pw:
        przegladarka = pw.chromium.launch(executable_path=os.environ.get("CHROME") or shutil.which("chromium"))
        try:
            page = przegladarka.new_page(viewport={"width": 1280, "height": 860})
            page.set_default_timeout(8000)
            page.route("**/opcje", lambda r: r.abort())
            page.goto(f"{s.url}?w={s.op}")
            page.locator(".j-pig-w .j-pig").first.click()
            page.get_by_text("Nie udało się pobrać listy modeli. Próbuję ponownie…").wait_for()
            page.unroute("**/opcje")
            page.locator(".j-wm-m").first.wait_for()
        finally:
            przegladarka.close()


def test_komenda_po_zerwanym_polaczeniu_z_przegladarki(s, monkeypatch):
    """Odpowiedź na wybór modelu ginie w sieci: karta ponawia to samo żądanie, wybór zostaje, a właściciel nie widzi błędu."""
    with sync_playwright() as pw:
        przegladarka = pw.chromium.launch(executable_path=os.environ.get("CHROME") or shutil.which("chromium"))
        try:
            page = przegladarka.new_page(viewport={"width": 1280, "height": 860})
            page.set_default_timeout(8000)
            klucze, zapisy, ustaw = [], [], M.omp_sesje.ustaw_model_skrzynki
            monkeypatch.setattr(M.omp_sesje, "ustaw_model_skrzynki", lambda w, m: (zapisy.append(m), ustaw(w, m))[1])

            def zgub(r):
                klucze.append(r.request.post_data_json["klucz"])
                if len(klucze) == 1:
                    r.fetch()                               # serwer wykonał, odpowiedź przepada
                    r.abort("connectionreset")
                else:
                    r.continue_()
            page.route("**/komendy", zgub)
            page.goto(f"{s.url}?w={s.op}")
            page.locator(".j-pig-w .j-pig").first.click()
            page.locator(".j-wm-m", has_text="qwen4").click()
            _do(page, lambda: len(klucze) == 2)
            page.locator(".j-pig-w .j-pig", has_text="Qwen4").wait_for()
            assert klucze[0] == klucze[1] and M.omp_sesje.model_skrzynki(s.w) == "fortytwo-api/qwen/qwen4-35b-a3b"
            assert zapisy == ["fortytwo-api/qwen/qwen4-35b-a3b"] and not page.locator(".j-toast").count()

            # /compact z okna kontekstu, tak samo zerwany: jedna kompresja, jeden wpis z wynikiem w rozmowie
            klucze.clear()
            page.locator(".j-pig-k").click()
            page.get_by_role("button", name="Skompresuj teraz").click()
            wpisy = lambda: [w for w in s.c.sil.db.wpisy(s.op) if (w.get("dane") or {}).get("komenda") == "compact"]    # noqa: E731
            _do(page, lambda: len(klucze) == 2 and wpisy() and not wpisy()[0]["dane"].get("trwa"))
            rpc = [json.loads(x) for x in (s.c.atrapa_omp / "rpc.jsonl").read_text(encoding="utf-8").splitlines()]
            assert sum(x.get("type") == "compact" for x in rpc) == 1 and [w["dane"]["ok"] for w in wpisy()] == [True]
        finally:
            przegladarka.close()


def test_zimny_katalog_nie_podsuwa_wysilku_ktorego_model_nie_przyjmie(s):
    pusc = threading.Event()
    katalog = s.wyk.lista_omp

    def pierwszy_odczyt(*args):
        assert pusc.wait(12)
        return katalog(*args)

    s.wyk.lista_omp = pierwszy_odczyt
    try:
        with _strona(s, s.op) as page:
            page.locator(".j-pig.is-zb").first.click()
            page.locator(".j-wys.is-wysilek").wait_for()
            suwak = page.locator(".j-ww-suwak")
            assert not suwak.count()
            pusc.set()
            suwak.focus()
            page.keyboard.press("End")
            assert suwak.get_attribute("aria-valuetext") == "xhigh"
            page.keyboard.press("Enter")
            _do(page, lambda: M.omp_sesje.opcje_skrzynki(s.w)["myslenie"] == "xhigh")
    finally:
        pusc.set()


def test_wysilek_a_zaraz_po_nim_model_zanim_skonczy_sie_pierwszy_zapis(s):
    """313/144: odwrotna kolejność i zapisy, które się nakładają."""
    zadania = []
    with _strona(s, s.op, trasy={"**/komendy": zadania.append}) as page:
        page.locator(".j-pig.is-zb").first.click()
        suwak = page.locator(".j-ww-suwak")
        suwak.wait_for()
        suwak.focus()
        page.keyboard.press("End")
        page.keyboard.press("Enter")
        page.locator(".j-pig-w .j-pig").first.click()
        page.locator(".j-wm-m", has_text="qwen4").click()
        for i in range(2):                                  # pierwszy zapis kończy się dopiero po drugim wyborze
            _do(page, lambda n=i: len(zadania) > n)
            zadania[i].continue_()
        _do(page, lambda: M.omp_sesje.model_skrzynki(s.w) == "fortytwo-api/qwen/qwen4-35b-a3b")
        assert M.omp_sesje.opcje_skrzynki(s.w)["myslenie"] == "xhigh"


def test_limit_gdy_dostawca_milczy_i_po_kluczu_innego_konta(s):
    """316/1 i 318/12: godzina odczytu przy starych liczbach, a po zapisie klucza limit poprzedniego konta znika od razu."""
    s.zuzycie(("5h", 40, 9000), sprzed_s=400)
    with _strona(s, s.op) as page:
        limit = page.locator(".j-pig-l")
        limit.click()
        page.get_by_text(re.compile(r"stan z \d\d:\d\d, dostawca teraz nie odpowiada")).wait_for()
        page.keyboard.press("Escape")
        stoj = threading.Event()
        page.route("**/limity**", lambda _r: stoj.set())        # nowy odczyt jeszcze trwa
        page.route("**/omp/klucze", lambda r: r.fulfill(json={"wynik": {"sesja": "op", "nazwa": "Operator", "dostawca_omp": "openai",
                                                                        "zmienna": "OPENAI_API_KEY", "models_yml": False}}))
        page.locator(".j-pig-w .j-pig").first.click()
        page.get_by_text("Dodaj model").click()
        page.locator(".j-ko input[type=password], .j-ko textarea, .j-ko input").first.wait_for()
        for pole in page.locator(".j-ko input").all():
            if pole.is_visible() and pole.get_attribute("type") != "radio" and not pole.input_value():
                pole.fill("proba-klucz-1234567890")
        page.locator(".j-ko button[type=submit]").click()
        limit.wait_for(state="detached")
        assert stoj.is_set()


def _opcje_agenta(model, *modele):
    return {"zaplecze": "hermes", "model": model, "dostawca": "anthropic", "wysilek": "", "poziomy": [], "fast": None,
            "fast_dostepny": False, "sesja": None, "niepelne": False, "agent": "", "agent_nazwa": "", "agent_floty": True,
            "grupy": [{"slug": "anthropic", "nazwa": "Claude", "rodzaj": "subskrypcja"}],
            "modele": [{"model": m, "provider": "anthropic", "grupa": "anthropic", "nazwa": m, "okno": 0, "myslenie": False,
                        "biezacy": m == model} for m in modele]}


@pytest.mark.parametrize("jezyk", ["pl", "en"])
@pytest.mark.parametrize("szerokosc", [390, 1280])
def test_wysilek_przed_pierwsza_wiadomoscia_podczas_odswiezania(s, jezyk, szerokosc):
    """Wybór obu ustawień działa z poprzedniej listy, zanim dojdzie następna."""
    oczekuje = []
    opcje = _opcje_agenta("claude-opus-5", "claude-opus-5", "claude-sonnet-5")
    opcje.update(odswiezana=True, poziomy=["none", "low", "medium", "high"])

    def lista(r):
        if "tylko=model" in r.request.url:
            r.fulfill(json={"opcje": {k: opcje[k] for k in ("model", "dostawca", "poziomy")}})
        elif not oczekuje:
            oczekuje.append(None)
            r.fulfill(json={"opcje": opcje})
        else:
            oczekuje.append(r)

    with _strona(s, "", szerokosc=szerokosc, jezyk=jezyk, trasy={"**/opcje?agent=*": lista}) as page:
        model = page.locator(".j-pig-w .j-pig").first
        page.locator(".j-pig-w .is-zb").wait_for(state="attached")
        _do(page, lambda: len(oczekuje) > 1)
        pierwszy = _otworz_mierzac(page, model, ".j-wm-m")
        page.locator('.j-wm-m[title="claude-sonnet-5"]').click()
        page.locator('.j-pig-w button[title^="claude-sonnet-5:"]').wait_for()
        if szerokosc < 640:
            model.tap()
            wysilek = page.locator(".j-wm-wys")
        else:
            wysilek = page.locator(".j-pig-w .is-zb")
        drugi = _otworz_mierzac(page, wysilek, ".j-ww-zegar")
        print(jezyk, szerokosc, pierwszy, drugi)
        assert all(w["ms"] < 300 and not w["wczytywanie"] for w in (pierwszy, drugi))
        suwak = page.locator(".j-ww-suwak")
        suwak.press("End")
        page.locator('.j-ww-suwak[aria-valuetext="high"]').wait_for(state="attached")
        if os.environ.get("JARVO_ZRZUT"):
            page.screenshot(path=Path(os.environ["JARVO_ZRZUT"]) / f"wysilek-{jezyk}-{szerokosc}.png")
        suwak.press("Enter")
        page.locator(".j-wys").wait_for(state="detached")
        page.locator(".j-komp-pole").fill("Ile to dwa razy trzy?" if jezyk == "pl" else "What is two times three?")
        with page.expect_request(lambda r: r.method == "POST" and r.url.endswith("/rozmowy")) as wysylka:
            page.locator(".j-wyslij").click()
        dane = wysylka.value.post_data_json
        assert dane["model"] == {"model": "claude-sonnet-5", "provider": "anthropic"}
        assert dane["wysilek"] == "high"


def test_spozniona_odpowiedz_poprzedniego_agenta_nie_zawiesza_okna(s):
    """325/1: zmiana adresata przed końcem odczytu listy. Błąd nowego jest widoczny i ponawiany, a jego lista dochodzi."""
    czekaja, stan = [], {"blad": True}

    def trasa(r):
        u = r.request.url
        if "tylko=model" in u:
            r.fulfill(json={"opcje": {"model": "claude-opus-5", "dostawca": "anthropic"}})
        elif "agent=jarvo-web" in u:
            r.abort() if stan["blad"] else r.fulfill(json={"opcje": _opcje_agenta("claude-opus-5", "claude-opus-5", "claude-web")})
        else:
            czekaja.append(r)
    with _strona(s, "", trasy={"**/opcje?agent=*": trasa}) as page:
        _do(page, lambda: czekaja)
        page.evaluate("koordynuj('jarvo-web')")
        page.get_by_role("button", name="Opus 5").click()
        blad = page.get_by_text("Nie udało się pobrać listy modeli. Próbuję ponownie…")
        blad.wait_for()
        for r in czekaja:
            r.fulfill(json={"opcje": _opcje_agenta("claude-opus-5", "claude-opus-5", "claude-jarvo")})
        page.wait_for_timeout(300)
        assert blad.is_visible()
        stan["blad"] = False
        page.locator(".j-wm-m", has_text="claude-web").wait_for()


def test_domyslny_model_zmieniony_gdzie_indziej_da_sie_cofnac(s):
    """325/1: karta pamięta listę ze starym domyślnym modelem. Okno zaznacza ten z pigułki, a wybór starego działa."""
    domyslny, pytania = ["claude-opus-5"], []

    def trasa(r):
        tylko = "tylko=model" in r.request.url
        if not tylko:
            pytania.append(r)
            if len(pytania) > 1:
                return                                      # nowsza lista jeszcze nie doszła
        r.fulfill(json={"opcje": {"model": domyslny[0], "dostawca": "anthropic"} if tylko
                        else _opcje_agenta(domyslny[0], "claude-opus-5", "claude-sonnet-5")})
    with _strona(s, "", trasy={"**/opcje?agent=*": trasa}) as page:
        page.get_by_role("button", name="Opus 5").click()
        page.locator(".j-wm-m", has_text="claude-sonnet-5").wait_for()
        page.keyboard.press("Escape")
        domyslny[0] = "claude-sonnet-5"
        page.evaluate(f"pokaz('{s.op}')")
        page.get_by_role("button", name="1017").wait_for()
        page.evaluate("pokaz(null)")
        page.get_by_role("button", name="Sonnet 5").click()
        page.locator(".j-wm-wybrany", has_text="claude-sonnet-5").wait_for()
        page.locator(".j-wm-m", has_text="claude-opus-5").click()
        page.get_by_role("button", name="Opus 5").wait_for()
        _do(page, lambda: len(pytania) == 2)


def test_ten_sam_model_u_dwoch_dostawcow_wycofany_u_jednego(s):
    """326/1: ostrzeżenie na pigułce dotyczy dostawcy rozmowy, nie samej nazwy modelu."""
    def trasa(r):
        odp = r.fetch()
        d = odp.json()
        m = next(x for x in d["opcje"]["modele"] if x["biezacy"])
        d["opcje"]["modele"].append({**m, "grupa": "inny", "provider": "inny", "biezacy": False, "wycofany": True})
        r.fulfill(json=d)
    with _strona(s, s.op, trasy={"**/opcje": trasa}) as page:
        pigulka = page.locator(".j-pig-w .j-pig").first
        pigulka.click()
        page.locator(".j-wm-m").first.wait_for()
        assert "is-uwaga" not in pigulka.get_attribute("class")


@pytest.mark.parametrize("jezyk,szerokosc", [("pl", 390), ("en", 1366)])
def test_uzycie_w_ustawieniach_i_pasek_pokazuja_ten_sam_odczyt(s, jezyk, szerokosc):
    """Pasek i Użycie nie czekają na siebie, odświeżenie nie przesłania ostatniej próbki."""
    with _strona(s, s.op, jezyk=jezyk, szerokosc=szerokosc) as page:
        def pasek(etykieta, szerokosci):
            # Na telefonie widoczne są dwa paski, napis z liczbami tylko na komputerze.
            limit = page.locator(".j-pig-l", has_text=etykieta)
            limit.locator(".j-lim").wait_for()
            assert limit.locator(".j-lim i b").evaluate_all("bs => bs.map(b => b.style.width)") == szerokosci
            if szerokosc > 640:
                limit.get_by_text(etykieta).wait_for()

        pasek("97% · 60%", ["97%", "60%"])
        s.zuzycie(("5h", 0, 18000), ("7d", 5, 90000))
        page.evaluate("ustawienia(true)")
        konto = page.locator(".j-uz-k")
        pasek("0% · 5%", ["0%", "5%"])
        konto.get_by_text("5%", exact=True).first.wait_for()
        page.evaluate("ustawienia(false)")
        konto.first.wait_for(state="detached")
        pytania = []
        page.route("**/limity**", pytania.append)
        page.evaluate("ustawienia(true)")
        _do(page, lambda: pytania)
        konto.get_by_text("5%", exact=True).first.wait_for(timeout=1500)
        assert "swieze=2" in pytania[0].request.url
        page.evaluate("ustawienia(false)")
        konto.first.wait_for(state="detached")
        pytania[0].continue_()
        page.wait_for_timeout(1000)
        assert len(pytania) == 1


def test_zmiana_konta_przerywa_wyswietlanie_starego_odczytu_w_uzyciu(s):
    with _strona(s, s.op) as page:
        page.locator(".j-pig-l").get_by_text("97% · 60%").wait_for()
        pytania = []
        page.route("**/limity**", pytania.append)
        page.evaluate("ustawienia(true)")
        _do(page, lambda: pytania)
        poprzednie = pytania[0].fetch().json()
        konto = page.locator(".j-uz-k")
        konto.get_by_text("97%", exact=True).first.wait_for()
        page.evaluate("zmienKonto(null)")
        konto.first.wait_for(state="detached")
        page.evaluate("zmienKonto({konta: [{nazwa: 'Coral', okna: [{id: '5h', procent: 31}]}]})")
        konto.get_by_text("31%", exact=True).wait_for()
        with page.expect_event("requestfinished", predicate=lambda r: "/limity" in r.url):
            pytania[0].fulfill(json=poprzednie)
        page.evaluate("() => new Promise(ok => requestAnimationFrame(() => requestAnimationFrame(ok)))")
        assert konto.count() == 1 and "Coral" in konto.inner_text() and "31%" in konto.inner_text()
        assert "97%" not in page.locator("main").inner_text()
