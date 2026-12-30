"""311/17: lista rozmówców na żywo. Uruchomienie i zrzuty jak w prace_chromium.py."""
from __future__ import annotations

import json
import os
import re
import subprocess
import time
from pathlib import Path
from types import SimpleNamespace

import pytest
from playwright.sync_api import expect, sync_playwright

import atrapa_omp
from jarvo import sesje_omp
from prace_chromium import _kontekst, _sesja, panel_prac
from test_prace_w_centrum import dopisz, wiadomosc


@pytest.fixture
def rozmowcy(panel_prac, tmp_path, monkeypatch):
    dom = tmp_path / "dom"
    monkeypatch.setenv("HOME", str(dom))
    monkeypatch.setenv("USERPROFILE", str(dom))
    monkeypatch.setenv("JARVO_OMP", str(atrapa_omp.zrob(tmp_path / "atrapa")))
    monkeypatch.setenv("ATRAPA_OMP", str(tmp_path / "atrapa"))
    wpisy, pliki = {}, {}
    t = time.time()
    for i, (klucz, nazwa, imiona) in enumerate((("op", "Operator", ("Ada", "Jan")), ("kernel", "Kernel", ("Ewa",)))):
        sid = f"0a0b0c0d-{klucz}"
        pliki[klucz] = _sesja(dom, klucz, sid, t, imiona).with_suffix("")
        wpisy[klucz] = {"nazwa": nazwa, "skrzynka": f"~/{klucz}/skrzynka", "czat": "-1", "watek": str(i + 5),
                        "panel": {"zaplecze": "omp", "sesje": f"~/{klucz}/sesje", "sesja": sid,
                                  "cwd": str(tmp_path), "kolejnosc": i}}
    konfig = panel_prac.home / "jarvo" / "konfig"
    konfig.mkdir(exist_ok=True)
    tlo = dom / "op" / "skrzynka" / "w-tle"
    tlo.mkdir(parents=True)
    with subprocess.Popen(["sleep", "600"]) as proces:
        try:
            (tlo / "1.json").write_text(json.dumps({"pid": proces.pid, "opis": "Budowa paczki", "od": t - 90}))
            (konfig / "sesje.json").write_text(json.dumps(wpisy))
            panel_prac.api._silnik().rozmowcy.synchronizuj()
            yield SimpleNamespace(panel=panel_prac, pliki=pliki, proces=proces)
        finally:
            proces.terminate()


def _koniec(katalog, imie):
    t = time.time()
    dopisz(katalog / f"{imie}.jsonl",
           wiadomosc("r11", "n11", t, "toolResult", [{"type": "text", "text": "ok"}], toolCallId="c11", toolName="bash"),
           wiadomosc("k", "r11", t, "assistant", [{"type": "text", "text": "OK"}], stopReason="stop"))


def _zrzut(s, jezyk, etap):
    if katalog := os.environ.get("JARVO_ZRZUT"):
        s.screenshot(path=Path(katalog) / f"{jezyk}-{etap}.png")


IMIONA = re.compile(r"^(Ada, Jan|Jan, Ada)$")
OPIS = ".j-rozm-st > span:not(.j-po-licz)"


@pytest.mark.parametrize("jezyk,pracuje", [("pl", "pracuje"), ("en", "working")])
def test_operator_w_trakcie_wlasnej_tury(rozmowcy, jezyk, pracuje):
    panel = rozmowcy.panel
    w = sesje_omp.rdzen.wpisy(panel.home)["op"]
    w.katalogi()
    with sync_playwright() as pw:
        k = _kontekst(pw, rozmowcy, jezyk, 1366, 850)
        s = k.new_page()
        op = s.locator('.j-rozmowcy [data-rozmowca="s:op"]')
        try:
            s.goto(f"{panel.adres}/jarvo#/o/s:op")
            s.locator(".j-dok .j-po-g").click()
            for imie in ("Ada", "Jan"):
                expect(s.locator(".j-dok .j-po-l").get_by_text(imie, exact=True)).to_be_visible()
            expect(op.locator(OPIS)).to_have_text(IMIONA)
            t, pid = time.time(), os.getpid()
            sesje_omp.rdzen.zapisz_stan(w, rpc={"pid": pid, "skrzynka": pid, "od": t},
                                       tura={"id": "20261230-100000-abcdef", "pid": pid, "start": t, "klucze": []})
            expect(op.locator(".j-st")).to_have_text(pracuje)
            expect(op.locator(".j-po-licz")).to_have_text("2")
            expect(op.locator(OPIS)).to_have_text(IMIONA)
            expect(op.locator(OPIS)).to_be_visible()
            assert op.locator(OPIS).evaluate("e => e.clientWidth >= e.scrollWidth")
        finally:
            _zrzut(s, jezyk, "tura")
            sesje_omp.rdzen.zapisz_stan(w, tura=None)
            k.browser.close()


@pytest.mark.parametrize("jezyk,pracuje,obok,czeka,wolny", [
    ("pl", "pracuje", "w innej rozmowie", "czeka w tle", "wolny"),
    ("en", "working", "in another chat", "waiting in background", "idle"),
])
def test_imiona_i_praca_w_innej_rozmowie(rozmowcy, jezyk, pracuje, obok, czeka, wolny):
    panel = rozmowcy.panel
    with sync_playwright() as pw:
        k = _kontekst(pw, rozmowcy, jezyk, 1366, 850)
        s = k.new_page()
        s.set_default_timeout(10000)
        lista = s.get_by_role("listbox", name="Rozmówcy" if jezyk == "pl" else "Partners")
        op, kernel, jarvo = [lista.locator(f'[data-rozmowca="{x}"]') for x in ("s:op", "s:kernel", "f:jarvo")]
        obciete = []

        def stan(wiersz, etykieta, opis=None):
            expect(wiersz).to_be_in_viewport()
            expect(wiersz.locator(".j-st")).to_have_text(etykieta)
            if opis:
                tekst = wiersz.locator(OPIS)
                expect(tekst).to_have_text(opis)
                # Sam textContent przechodzi również wtedy, gdy zamiast imion widać wielokropek.
                szer, potrzeba = tekst.evaluate("e => [e.clientWidth, e.scrollWidth]")
                if szer < potrzeba:
                    obciete.append((tekst.all_inner_texts(), szer, potrzeba))

        def sprawdz_liste():
            stan(jarvo, pracuje, obok)
            stan(op, czeka, IMIONA)
            stan(kernel, czeka, "Ewa")

        def otworz(wiersz, klucz, imiona, obce):
            wiersz.click()
            s.wait_for_url(re.compile(f"#/o/s:{klucz}$"))
            expect(wiersz).to_have_attribute("aria-selected", "true")
            belka = s.locator(".j-dok .j-po-g")
            prace = s.locator(".j-dok .j-po-l")
            if not prace.is_visible():
                belka.click()
            for imie in imiona:
                expect(prace.get_by_text(imie, exact=True)).to_be_visible()
            expect(prace).not_to_contain_text(obce)

        try:
            s.goto(f"{panel.adres}/jarvo#/nowa")
            stan(jarvo, wolny)
            pole = s.locator("[data-kompozytor]:visible").first
            pole.fill("[czekaj] Sprawdź dane" if jezyk == "pl" else "[czekaj] Check the data")
            pole.press("Enter")
            s.wait_for_url(re.compile(r"#/r/w_[0-9a-f]+$"))
            sprawdz_liste()
            otworz(op, "op", ("Ada", "Jan"), "Ewa")
            procesy = s.locator(".j-dok .j-po-procesy")
            procesy.locator(":scope > button").click()
            expect(s.locator(".j-dok .j-po-l").get_by_text("Budowa paczki", exact=True)).to_be_visible()
            sprawdz_liste()
            _zrzut(s, jezyk, "1-operator")
            otworz(kernel, "kernel", ("Ewa",), re.compile("Ada|Jan|Budowa paczki"))
            sprawdz_liste()
            _zrzut(s, jezyk, "2-kernel")
            _koniec(rozmowcy.pliki["op"], "Ada")
            stan(op, czeka, "Jan")
            stan(kernel, czeka, "Ewa")
            otworz(op, "op", ("Jan",), re.compile("Ada|Ewa"))
            stan(op, czeka, "Jan")
            _zrzut(s, jezyk, "3-powrot")
            _koniec(rozmowcy.pliki["kernel"], "Ewa")
            _koniec(rozmowcy.pliki["op"], "Jan")
            expect(lista.locator(".j-po-licz")).to_have_count(0)
            rozmowcy.proces.terminate()
            rozmowcy.proces.wait(timeout=5)
            przebieg, = panel.brama.przebiegi
            panel.brama.zwolnij(przebieg)
            stan(jarvo, wolny)
            expect(jarvo).not_to_contain_text(obok)
            expect(s.locator(".j-dok .j-po-g")).to_have_count(0)
            # Po pracy imię może wrócić w podglądzie odpowiedzi „Ewa: skończył”, ale nie jako lista pracujących.
            stan(op, wolny)
            stan(kernel, "odpowiedź" if jezyk == "pl" else "new reply")
            expect(op).not_to_contain_text("Ewa")
            expect(kernel).not_to_contain_text(re.compile("Ada|Jan|Budowa paczki"))
            for wiersz in (op, kernel):
                expect(wiersz.locator(OPIS)).not_to_have_text(re.compile(r"^(Ada|Jan|Ewa)(, (Ada|Jan|Ewa))*$"))
            _zrzut(s, jezyk, "4-koniec")
            koniec = "skończył" if jezyk == "pl" else "finished"
            expect(op.locator(OPIS)).to_have_text(f"Jan: {koniec}. OK")
            expect(kernel.locator(OPIS)).to_have_text(f"Ewa: {koniec}. OK")
            s.reload()
            expect(op.locator(OPIS)).to_have_text(f"Jan: {koniec}. OK")
            expect(kernel.locator(OPIS)).to_have_text(f"Ewa: {koniec}. OK")
            _zrzut(s, jezyk, "5-po-odswiezeniu")
        except Exception:
            _zrzut(s, jezyk, "blad")
            raise
        finally:
            k.browser.close()
        assert not obciete, f"Ucięte na liście (napis, dostępne px, potrzebne px): {obciete}"
