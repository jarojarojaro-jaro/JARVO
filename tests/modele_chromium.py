"""Uruchamiany osobno przez pytest: Chromium, Playwright, uvicorn i pakiety react oraz react-dom 18 w NODE_MODULES.
Kompozytor panelu z prawdziwymi trasami, silnikiem, skrzynką sesji omp (atrapa programu) i serwerem listy modeli dostawcy:
wybór modelu i wysiłku bez czekania na odświeżanie, wycofany model, limit i reset konta, po polsku i angielsku."""
import json
import os
import shutil
import socket
import threading
import time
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
  window.pokaz = setW;
  return html`<div class="jarvo-app" style=${{ height: "100vh", display: "flex", flexDirection: "column", justifyContent: "flex-end" }}>
    <${Kompozytor} key=${w || "start"} watek=${w || null} start=${!w} staly=${!!w} koordynator="jarvo"/><${Toasty}/></div>`;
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

    def zuzycie(*okna):
        raport.write_text(json.dumps({"accountsWithoutUsage": [], "reports": [
            {"provider": "fortytwo-api", "fetchedAt": time.time() * 1000, "metadata": {"email": "wl@x.pl"}, "limits": [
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
            assert reset.inner_text().startswith(L("reset wykorzystany ", "reset used "))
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


def test_komenda_po_zerwanym_polaczeniu_z_przegladarki(s):
    """Odpowiedź na wybór modelu ginie w sieci: karta ponawia to samo żądanie, wybór zostaje, a właściciel nie widzi błędu."""
    with sync_playwright() as pw:
        przegladarka = pw.chromium.launch(executable_path=os.environ.get("CHROME") or shutil.which("chromium"))
        try:
            page = przegladarka.new_page(viewport={"width": 1280, "height": 860})
            page.set_default_timeout(8000)
            klucze = []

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
            page.wait_for_timeout(200)
            while len(klucze) < 2:
                page.wait_for_timeout(200)
            page.locator(".j-pig-w .j-pig", has_text="Qwen4").wait_for()
            assert klucze[0] == klucze[1] and M.omp_sesje.model_skrzynki(s.w) == "fortytwo-api/qwen/qwen4-35b-a3b"
            assert not page.locator(".j-toast").count()
        finally:
            przegladarka.close()
