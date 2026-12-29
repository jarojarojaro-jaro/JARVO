"""Karty zgody w prawdziwym panelu: zbudowana wtyczka, jej silnik i trasy, prośby w kształcie Hermesa 1.0.8, Chromium
i strona logowania za bramką sieci. Uruchamiany osobno: pytest tests/zgody_chromium.py z Playwright, uvicorn, `CHROME`
i react oraz react-dom 18 w `NODE_MODULES`. `JARVO_ZRZUT`: katalog na zrzuty."""
from __future__ import annotations

import os
from pathlib import Path

import pytest
from playwright.sync_api import expect, sync_playwright

import proba_chromium
import test_panel_siec as S
from proba_chromium import _serwer, panel  # noqa: F401
from test_zgody_panelu import ZAPLATA, BramaNaraz

OKNA = [("pl", 1280, 800), ("en", 390, 844)]
TEKSTY = {
    "pl": dict(raz="Zezwól raz", nie="Odmów", tytul="Agent chce zapłacić albo coś kupić", kwota="Kwota", odbiorca="Odbiorca",
               tak="Zgoda: Zezwól raz", nie_po="Odmówiono. Polecenie nie zostało wykonane.", karta="Tak, użyj karty", karta_nie="Nie", dlaczego="Dlaczego pyta",
               siec="Brak połączenia"),
    "en": dict(raz="Allow once", nie="Deny", tytul="The agent wants to pay or buy something", kwota="Amount", odbiorca="Recipient",
               tak="Approved: Allow once", nie_po="Denied. The command did not run.", karta="Yes, use the card", karta_nie="No", dlaczego="Why it asks",
               siec="Cannot reach Jarvo")}


class Brama(BramaNaraz):
    opis, polecenie = ZAPLATA, "<mcp__kasa__zaplac> (plugin approval rule)"


@pytest.fixture(scope="module", autouse=True)
def brama_108():
    stara, proba_chromium.Brama = proba_chromium.Brama, Brama
    yield
    proba_chromium.Brama = stara


@pytest.fixture(params=OKNA, ids=["pl-szeroki", "en-telefon"])
def okno(request):
    jezyk, szer, wys = request.param
    with sync_playwright() as pw:
        b = pw.chromium.launch(executable_path=os.environ.get("CHROME") or None)
        k = b.new_context(viewport={"width": szer, "height": wys}, has_touch=szer < 600, locale=jezyk)
        s = k.new_page()
        s.add_init_script(f"if (location.protocol === 'http:') {{ localStorage.setItem('hermes-locale', '{jezyk}');"
                          "localStorage.setItem('jarvo.poznanie.pominiete.v1', 'true'); }")
        bledy = []
        s.on("pageerror", lambda e: bledy.append(str(e)))
        yield s, jezyk, TEKSTY[jezyk]
        assert bledy == []
        b.close()


def zrzut(s, nazwa):
    if os.environ.get("JARVO_ZRZUT"):
        s.screenshot(path=Path(os.environ["JARVO_ZRZUT"], f"{nazwa}.png"))


def napisz(s, tekst):
    pole = s.locator("[data-kompozytor]:visible").first
    pole.fill(tekst)
    pole.press("Enter")


def test_karta_platnosci_ma_kwote_odbiorce_i_dwa_wybory(panel, okno):  # noqa: F811
    s, jezyk, t = okno
    s.goto(f"{panel.adres}/jarvo#/nowa")
    napisz(s, f"[zgoda] kup mąkę {jezyk}")
    karta = s.locator(".j-zgoda:not(.is-wygasla)")
    expect(karta.locator(".j-zgoda-q")).to_have_text(t["tytul"])
    expect(karta.locator("dl")).to_contain_text(t["kwota"] + "120 zł" + t["odbiorca"] + "Młyn Kaszuby")
    assert karta.locator(".j-zgoda-b button").all_inner_texts() == [t["raz"], t["nie"], t["dlaczego"]]
    assert "plugin approval rule" not in karta.inner_text() and karta.locator("dl").is_visible()
    assert s.evaluate("document.documentElement.scrollWidth <= innerWidth")
    zrzut(s, f"platnosc-{jezyk}")
    s.reload()                                                        # karta wraca po przeładowaniu z tą samą prośbą
    expect(karta.locator("dl")).to_contain_text("Młyn Kaszuby")
    karta.get_by_role("button", name=t["raz"]).click()
    expect(s.locator(".j-zgoda-po")).to_contain_text(t["tak"])
    expect(s.locator(".j-glowna")).to_contain_text(f"zgoda:once Odpowiedź: kup mąkę {jezyk}")
    napisz(s, "[zgoda] kup sól")                                      # następna płatność pyta osobno
    expect(karta.locator("dl")).to_contain_text("120 zł")
    karta.get_by_role("button", name=t["nie"]).click()
    expect(s.locator(".j-glowna")).to_contain_text("zgoda:deny Odpowiedź: kup sól")
    decyzje = [d["cialo"]["choice"] for d in panel.brama.dziennik if d["sciezka"].endswith("/approval")]
    assert decyzje[-2:] == ["once", "deny"]
    expect(karta).to_have_count(0)


def test_dwie_platnosci_naraz_to_dwie_karty(panel, okno):  # noqa: F811
    """Druga odpowiedziana pierwsza, przeładowanie, pierwsza odmówiona: każda karta rozlicza własną płatność."""
    s, jezyk, t = okno
    panel.brama.wykonane.clear()
    s.goto(f"{panel.adres}/jarvo#/nowa")
    napisz(s, f"[naraz] zapłać {jezyk}")
    karty = s.locator(".j-zgoda:not(.is-wygasla)")
    mlyn, piekarnia = (karty.filter(has_text=x) for x in ("Młyn Kaszuby", "Piekarnia Hel"))
    expect(karty).to_have_count(2)
    expect(mlyn.locator("dl")).to_contain_text(t["kwota"] + "120 zł")
    expect(piekarnia.locator("dl")).to_contain_text(t["kwota"] + "80 zł")
    assert s.evaluate("document.documentElement.scrollWidth <= innerWidth")
    zrzut(s, f"dwie-{jezyk}")
    piekarnia.get_by_role("button", name=t["raz"]).click()
    po = s.locator(".j-zgoda-po")
    expect(po).to_have_text([f"{t['tak']} · 80 zł, Piekarnia Hel"])
    expect(karty).to_have_count(1)
    expect(mlyn).to_be_visible()
    zrzut(s, f"dwie-po-pierwszej-{jezyk}")
    s.reload()
    expect(mlyn.locator("dl")).to_contain_text("120 zł")
    expect(karty).to_have_count(1)
    mlyn.get_by_role("button", name=t["nie"]).click()
    expect(po).to_contain_text(t["nie_po"])
    expect(karty).to_have_count(0)
    expect(s.locator(".j-glowna")).to_contain_text(f"Odpowiedź: [naraz] zapłać {jezyk}")
    decyzje = [d["cialo"] for d in panel.brama.dziennik if d["sciezka"].endswith("/approval")][-2:]
    assert [(d["choice"], d["request_id"][:6]) for d in decyzje] == [("once", "req_1_"), ("deny", "req_0_")]
    assert panel.brama.wykonane == ["80 zł, Piekarnia Hel"]


def test_odmowa_i_zgoda_bez_przeladowania(panel, okno):  # noqa: F811
    s, jezyk, t = okno
    panel.brama.wykonane.clear()
    s.goto(f"{panel.adres}/jarvo#/nowa")
    napisz(s, "[naraz] zapłać")
    karty = s.locator(".j-zgoda:not(.is-wygasla)")
    expect(karty).to_have_count(2)
    karty.filter(has_text="Młyn Kaszuby").get_by_role("button", name=t["nie"]).click()
    expect(karty).to_have_count(1)
    karty.filter(has_text="Piekarnia Hel").get_by_role("button", name=t["raz"]).click()
    expect(s.locator(".j-zgoda-po")).to_have_text([f"{t['nie_po']} · 120 zł, Młyn Kaszuby", f"{t['tak']} · 80 zł, Piekarnia Hel"])
    zrzut(s, f"dwie-obie-{jezyk}")
    assert panel.brama.wykonane == ["80 zł, Piekarnia Hel"]


def test_zakup_w_rozmowie_po_zerwanym_polaczeniu(panel, okno):  # noqa: F811
    """Zgoda nie doszła do panelu z powrotem, właściciel klika „Nie”: zostaje odmowa, bez drugiej zgody."""
    s, jezyk, t = okno
    sklep = f"mlyn-{jezyk}.test"
    s.goto(f"{panel.adres}/jarvo#/nowa")
    napisz(s, f"[[zgoda-platnosc: 49 zł | {sklep}]]")
    karta = s.locator("[data-zgoda-platnosci]")
    expect(karta.locator("dl")).to_contain_text("49 zł")
    expect(karta.locator("dl")).to_contain_text(sklep)
    assert karta.locator("button").all_inner_texts() == [t["karta"], t["karta_nie"]]
    zrzut(s, f"zakup-{jezyk}")
    s.route("**/zgoda-platnosci", lambda r: r.abort())
    karta.get_by_role("button", name=t["karta"]).click()
    expect(karta.locator("[role=alert]")).to_contain_text(t["siec"], ignore_case=True)
    karta.get_by_role("button", name=t["karta_nie"], exact=True).click()
    expect(karta).to_have_count(0)
    expect(s.locator(".j-glowna")).to_contain_text(f"Nie zgadzam się na płatność: 49 zł, {sklep}.")
    zk = panel.api.trasy_rozmow.zgoda_karty()
    assert zk.zgoda_platnosci(panel.home, sklep) is None and zk.blokada_sejfu(panel.home, sklep)
    s.reload()
    expect(s.locator(".j-glowna")).to_contain_text("Nie zgadzam się na płatność")
    expect(karta).to_have_count(0)


def test_spreparowany_link_do_logowania_zostawia_w_panelu(tmp_path, okno):
    """Prawdziwa strona logowania za prawdziwą bramką: po kluczu przeglądarka zostaje na adresie panelu."""
    s, _, _ = okno
    sc = S.s.Sciezki(tmp_path / "jarvo")
    S.s.nowy_sekret(sc)
    adres, stop = _serwer(S.s.Bramka(S.Aplikacja(), S.s.Sesje(sc), {"127.0.0.1"}, "127.0.0.1:9119"))
    try:
        for cel, dokad in (("%2F%5Czly.example", "/"), ("%2F%09%2Fzly.example", "/"), ("https%3A%2F%2Fzly.example", "/"),
                           ("%2Fjarvo%2Fza%C5%BC%C3%B3%C5%82%C4%87", "/jarvo/za%C5%BC%C3%B3%C5%82%C4%87")):
            kod, _ = S.s.wydaj_klucz(sc)
            s.context.clear_cookies()
            s.goto(f"{adres}/login?next={cel}")
            s.locator("input[name=password]").fill(kod)
            s.locator("form button").click()
            s.wait_for_url(adres + dokad)
    finally:
        stop()
