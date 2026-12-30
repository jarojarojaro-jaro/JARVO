"""Dowód skutku kroku na stronie (komputer/dowod.py) bez przeglądarki: kiedy treść pola potwierdza wpis, kiedy to już
inna kwota, co zatrzymuje paczkę kroków i jak opisane są przyciski, których napis nie wskazuje. Na prawdziwej stronie:
test_komputer_cdp.py."""
from __future__ import annotations

import sys
import threading
import types
from collections import OrderedDict

import pytest

from conftest import REPO

sys.path.insert(0, str(REPO))
from komputer import dowod, sterownik_cdp  # noqa: E402


@pytest.mark.parametrize("chciane, jest, wynik", [
    ("Anna  Testowa", "Anna Testowa", dowod.TA),
    ("20.01.2027", "2027-01-20", dowod.INNY_ZAPIS),
    ("20.01.2027", "20012027", dowod.INNY_ZAPIS),
    ("jan@x.pl", "JAN@X.PL", dowod.INNY_ZAPIS),
    ("22.123.45.67", "221234567", dowod.INNY_ZAPIS),
    ("AB 123", "AB-123", dowod.INNY_ZAPIS),
    ("10:00 12:00", "10:00-12:00", dowod.INNY_ZAPIS),
    ("12.30", "12:30", dowod.INNY_ZAPIS),
    ("Cena, 5.00", "cena, 5,00", dowod.INNY_ZAPIS),
    ("telefon", "stary telefon", dowod.Z_RESZTA),
    ("60", "Lipowa 60", dowod.Z_RESZTA),
    ("50.00", "Rata - 50.00 zł", dowod.Z_RESZTA),
    ("100 200", "600 100 200", dowod.INNA),
    ("00123", "123", dowod.INNA),
    ("123", "00123", dowod.INNA),
    ("a.b@x.pl", "ab@x.pl", dowod.INNA),
    ("abc@x.pl", "abc@x.pl.invalid", dowod.INNA),
    ("60", "160", dowod.INNA),
    ("2027-01-20", "2027-01-19", dowod.INNA),
    ("01.02.2027", "02.01.2027", dowod.INNA),
    ("00-001 Warszawa", "00-0", dowod.INNA),
    ("Paczkomat", "", dowod.INNA),
])
def test_ta_sama_tresc_w_innym_zapisie_i_inna_tresc(chciane, jest, wynik):
    assert dowod.zgodnosc(chciane, jest) == wynik


@pytest.mark.parametrize("chciane, jest", [
    ("600 100 201", "+48 600-100-201"), ("600100201", "48600100201"), ("2222 3333", "+48 2222 3333"),
])
def test_kierunkowy_tylko_w_polu_telefonu(chciane, jest):
    assert dowod.zgodnosc(chciane, jest, telefon=True) == dowod.INNY_ZAPIS
    assert dowod.zgodnosc(chciane, jest) == dowod.INNA


@pytest.mark.parametrize("chciane, jest", [
    ("123456789", "1123456789"), ("123456789", "48 123456789"), ("123456789", "+48123456789"),
    ("1250.00", "125000"), ("1250.00", "1 250 00"), ("1250.00", "125 000 zł"), ("1250.00 zł", "125000 zł"),
    ("1250.00", "12.500,0"), ("1250.00", "1125000"), ("1 250,00", "125000"), ("1\u00a0250,00", "125.000"),
    ("1,250.00", "125,000"), ("12500.00", "112500.00"), ("12,50", "1250"), ("1250", "12,50"), ("0,50", "050"),
    (".50", "50"), ("2500000", "12500000"),
    # doklejone do cyfr, które już były w polu
    ("1250.00", "11250.00"), ("1250.00", "1 1250.00"), ("1 250,00", "31 250,00"), ("1,250.00", "1,250.009"),
    ("250.00", "1,250.00"),
    ("250", "1 250"), ("250", "1\u202f250 zł"), ("1", "1 250"), ("250", "1’250"), ("250", "1'250"),
    # inny znak to inna kwota
    ("-50.00", "50.00"), ("50.00", "-50.00"), ("50.00", "PLN -50.00"), ("50.00", "CHF-50.00"), ("50.00", "-PLN 50.00"),
    ("50.00", "€ −50,00"), ("50.00", "Kwota: -50.00"), ("50.00", "Rata 2: -50.00 zł"), ("50", "Saldo -50 zł"),
])
def test_inna_kwota_nigdy_nie_jest_potwierdzona(chciane, jest):
    assert dowod.zgodnosc(chciane, jest) == dowod.INNA


def test_ta_sama_kwota_w_kazdym_zapisie_jest_potwierdzona():
    zapisy = ["1250.00", "1 250,00", "1,250.00", "1.250,00", "1'250.00", "1250"]
    for chciane in zapisy:
        for jest in [*zapisy, "1 250,00 zł", "1250 PLN"]:
            assert dowod.zgodnosc(chciane, jest) in (dowod.TA, dowod.INNY_ZAPIS), (chciane, jest)
    assert dowod.zgodnosc(".50", "0.50") == dowod.zgodnosc("-50.00", "-50,00 zł") == dowod.INNY_ZAPIS


def _sterownik():
    s = sterownik_cdp.Sterownik.__new__(sterownik_cdp.Sterownik)
    s._wpisane_karty, s._wpisane_hasla = set(), set()
    s._lock, s._migawki = threading.Lock(), OrderedDict()
    okno = sterownik_cdp.Okno(1, "t1", "s1")
    s.b = types.SimpleNamespace(pid=7)
    s.okna, s.okno, s.aktywne_okno = lambda: [okno], lambda nr: okno if nr == 1 else None, lambda wl=None: 1
    return s


def test_haslo_porownane_znak_po_znaku_a_tajnej_tresci_dowod_nie_pokazuje():
    s = _sterownik()
    haslo = {"wartosc": "tajne-haslo-1", "haslo": True, "tajne": True}
    w = s._dowod_wpisu(haslo, "Tajne-Haslo-1", dopisek=True)
    assert w["confirmed"] is False and "tajne-haslo" not in w["text"]          # strona zmieniła wielkość liter
    assert s._dowod_wpisu(haslo, "tajne-haslo-1")["confirmed"] is True
    kod = s._dowod_wpisu({"wartosc": "123", "haslo": False, "tajne": True}, "987654")
    assert kod["confirmed"] is False and "123" not in kod["text"]
    w = s._dowod_wpisu({"wartosc": "125000", "haslo": False, "tajne": False}, "1250.00", dopisek=True)
    assert w == {"confirmed": False, "text": "pole ma „125000”, a nie to, co miało być wpisane", "exact": False}
    assert s._dowod_wpisu(None, "x") is None


ZLY_WPIS = {"effect": "suspected_noop", "message": "wpisano", "proof": {
    "confirmed": False, "text": "pole ma „125000”, a nie to, co miało być wpisane", "exact": False}}
BEZ_ZMIANY = {"effect": "suspected_noop", "message": "klik; brak widocznej zmiany"}
DOBRY_WPIS = {"effect": "confirmed", "message": "wpisano", "proof": {
    "confirmed": True, "text": "pole ma wpisaną treść", "exact": True}}


def _paczka(stop_on, *wyniki):
    kolejka = iter(wyniki)
    wykonane = []

    def wykonaj(nazwa, args):
        wykonane.append(nazwa)
        return {"content": [], "structuredContent": next(kolejka), "isError": False}
    w = _sterownik().wywolaj("run_steps", {"window_id": 1, "stop_on": stop_on, "steps": [
        {"click": {"element_index": 1}} for _ in wyniki]}, {}, wykonaj=wykonaj)
    return w, len(wykonane)


@pytest.mark.parametrize("stop_on", ["refusal", "error", "unconfirmed"])
def test_pole_z_inna_trescia_zatrzymuje_paczke_przed_nastepnym_krokiem(stop_on):
    w, wykonane = _paczka(stop_on, DOBRY_WPIS, ZLY_WPIS, DOBRY_WPIS)
    sc = w["structuredContent"]
    assert wykonane == 2 and w["isError"] and not sc["ok"] and sc["failed_step"] == 1 and sc["unconfirmed"] == [1], sc
    assert "niewykonane: 1" in sc["message"] and "NIEPOTWIERDZONE: pole ma „125000”" in w["content"][0]["text"]


def test_krok_bez_skutku_staje_tylko_przy_unconfirmed_a_brak_dowodu_jest_nazwany():
    w, wykonane = _paczka("error", BEZ_ZMIANY, {"effect": "unverifiable", "message": "klik"}, DOBRY_WPIS)
    sc = w["structuredContent"]
    assert wykonane == 3 and not w["isError"] and sc["unconfirmed"] == [0, 1]
    assert "bez potwierdzonego skutku: 1, 2" in sc["message"]
    assert "→ NIEPOTWIERDZONE" in w["content"][0]["text"] and "→ bez dowodu" in w["content"][0]["text"]
    w, wykonane = _paczka("unconfirmed", BEZ_ZMIANY, DOBRY_WPIS)
    assert wykonane == 1 and w["isError"] and w["structuredContent"]["code"] == "skutek_niepotwierdzony"


def _el(rola, napis, prost, rodzic=None, depth=1):
    return {"el": {"role": rola, "label": napis, "depth": depth}, "rodzic": rodzic, "prost": prost}


def test_przycisk_bez_nazwy_i_blizniaki_maja_polozenie():
    surowe = [
        _el("table row", "", (0, 100, 400, 20)), _el("table cell", "Kubek", (0, 100, 200, 20), 0, 2),
        _el("push button", "Dodaj", (300, 100, 60, 20), 0, 2),
        _el("table row", "", (0, 130, 400, 20)), _el("table cell", "Talerz", (0, 130, 200, 20), 3, 2),
        _el("push button", "Dodaj", (300, 130, 60, 20), 3, 2),
        _el("heading", "Rower", (0, 300, 200, 20)), _el("link", "Więcej", (0, 330, 60, 20)),
        _el("heading", "Kask", (0, 400, 200, 20)), _el("link", "Więcej", (0, 430, 60, 20)),
        _el("push button", "Zapisz", (500, 700, 80, 30)), _el("push button", "", (600, 700, 30, 30)),
        _el("paragraph", "Ukryty tekst", (631, 700, 30, 30))]
    dowod.opisz_polozenie(surowe, 1200, 800, {12})
    near = [s["el"].get("near") for s in surowe]
    assert (near[2], near[5]) == ("w wierszu „Kubek”", "w wierszu „Talerz”")
    assert (near[7], near[9]) == ("w części „Rower”", "w części „Kask”")
    assert near[10] is None                                                    # jedyny z nazwą nie potrzebuje opisu
    assert near[11] == "na prawo od „Zapisz”, u dołu na środku"                 # przykryty sąsiad się nie liczy
    assert dowod.opis_elementu(surowe[11]["el"]) == "push button bez nazwy (na prawo od „Zapisz”, u dołu na środku)"


@pytest.mark.parametrize("tekst, odmowa", [
    ("Login i/lub hasło są nieprawidłowe.", True), ("Błędny kod z SMS", True), ("Złe hasło", True),
    ("Zły login lub hasło", True), ("Incorrect username or password.", True), ("Invalid code", True),
    ("Your password does not match our records", True), ("Hasło zostało zapisane", False), ("Witaj, Jan", False),
    ("Zmień hasło. Podałeś nieprawidłową cenę", False), ("Incorrect amount", False),
])
def test_komunikat_o_zlym_logowaniu_po_polsku_i_angielsku(tekst, odmowa):
    assert bool(sterownik_cdp.ODMOWA_LOGOWANIA.search(tekst)) is odmowa
