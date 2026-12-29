"""Zgoda właściciela z karty kanbana (komputer/zgoda_karty.py, docs/KOMPUTER.md §6) i jej powiadomienie z bramki
(komputer/jarvo_cua.py)."""
from __future__ import annotations

import hashlib
import json
import sqlite3
import sys

import pytest

from conftest import REPO

sys.path.insert(0, str(REPO))
from komputer import jarvo_cua, zgoda_karty  # noqa: E402
from komputer.zgoda_karty import zgoda_z_tresci  # noqa: E402

WSZYSTKIE = frozenset({"wysylka", "publikacja", "usuniecie_konta", "konto"})       # linia w karcie nie daje płatności


@pytest.mark.parametrize("linia, zgody", [
    ("ZGODA WŁAŚCICIELA: platnosc — „kup domenę jarvo.pl” (2026-11-13)", set()),
    ("ZGODA WŁAŚCICIELA: Płatność, wysyłka — „kup i wyślij fakturę” (2026-11-13)", {"wysylka"}),
    ("ZGODA WŁAŚCICIELA: publikacja,usunięcie konta — „opublikuj i skasuj stare konto” (2026-11-13)",
     {"publikacja", "usuniecie_konta"}),
    ("zgoda właściciela: USUNIECIE_KONTA — „usuń konto testowe” (2026-11-13)", {"usuniecie_konta"}),
    ("ZGODA WLASCICIELA: konto — „załóż konto i zaakceptuj regulamin” (2026-11-13)", {"konto"}),
    ("ZGODA WŁAŚCICIELA: wszystko — „rób, co trzeba” (2026-11-13)", WSZYSTKIE),
    ("- ZGODA WŁAŚCICIELA: wysylka – \"wyślij formularz\" (2026-11-13)", {"wysylka"}),
])
def test_linia_zgody(linia, zgody):
    assert zgoda_z_tresci(f"Zlecenie: domena.\n\n{linia}\nDoD: domena kupiona.") == frozenset(zgody)


@pytest.mark.parametrize("tresc", [
    None, "", "Kup domenę jarvo.pl, płatność do 60 zł.",
    "ZGODA WŁAŚCICIELA: platnosc",                                              # bez cytatu i daty
    "ZGODA WŁAŚCICIELA: platnosc — „kup” ",                                     # bez daty
    "ZGODA WŁAŚCICIELA: platnosc — „kup” (2026-13-45)",                         # zła data
    "ZGODA WŁAŚCICIELA: platnosc — „” (2026-11-13)",                            # pusty cytat
    "ZGODA WŁAŚCICIELA: platnosc, przelewy — „kup” (2026-11-13)",               # nieznana kategoria
    "ZGODA WŁAŚCICIELA: — „kup” (2026-11-13)",                                  # bez kategorii
    "Właściciel pisze: ZGODA WŁAŚCICIELA: platnosc — „kup” (2026-11-13)",       # nie na początku linii
    "ZGODA WŁAŚCICIELA: platnosc — „kup” (2026-11-13) i coś jeszcze",           # coś po dacie
])
def test_bez_zgody(tresc):
    assert zgoda_z_tresci(tresc) == frozenset()


def test_kilka_linii_sie_sumuje_a_zla_nie_psuje_dobrej():
    tresc = ("ZGODA WŁAŚCICIELA: platnosc — „kup” (2026-11-13)\r\n"
             "ZGODA WŁAŚCICIELA: wysylka, coś — „wyślij” (2026-11-13)\r\n"
             "ZGODA WŁAŚCICIELA: publikacja — „opublikuj” (2026-11-14)\n")
    assert zgoda_z_tresci(tresc) == frozenset({"publikacja"})


def test_zgoda_na_platnosc_tylko_z_klikniecia_wlasciciela(tmp_path):
    """8.12: zgodę na zakup za 14,76 USD model wpisał do zadania sam (linia „ZGODA WŁAŚCICIELA: platnosc”), trzy razy,
    a zakup trwał 2 godziny. Płatność daje tylko zgoda zapisana po kliknięciu właściciela w panelu: na jeden sklep,
    jedną płatność i 30 minut; prośba agenta sama niczego nie daje."""
    prosba = zgoda_karty.prosba_platnosci("Kupuję plan Lite. [[zgoda-platnosc: 14,76  USD | www.Higgsfield.ai]]")
    assert prosba == {"kwota": "14,76 USD", "odbiorca": "higgsfield.ai"}
    for zla in ("[[zgoda-platnosc: dużo | higgsfield.ai]]", "[[zgoda-platnosc: 5 USD | sklep]]",
                "[[zgoda-platnosc: 5 USD | a.pl]] [[zgoda-platnosc: 5 USD | b.pl]]",
                "[[zgoda-platnosc: 5 USD | a.pl]] [[zgoda-platnosc: 5 USD | a.pl]]",
                "[[zgoda-platnosc: 5 USD]]", "zgoda-platnosc: 5 USD | a.pl", None):
        assert zgoda_karty.prosba_platnosci(zla) is None
    dane = tmp_path / "dane"
    assert zgoda_karty.zgoda_platnosci(dane) is None                                     # sama prośba: brak zgody
    z = zgoda_karty.zapisz_zgode_platnosci(dane, **prosba, zrodlo="w_1:m_1", teraz=1000.0)
    assert zgoda_karty.zgoda_platnosci(dane, "https://app.higgsfield.ai/pricing", teraz=1100.0)["id"] == z["id"]
    assert zgoda_karty.zgoda_platnosci(dane, "https://checkout.stripe.com/c/pay/cs_live", teraz=1100.0) is None
    for obca in ("https://higgsfield.ai.zly.example/pay", "https://zlyhiggsfield.ai/", "https://stripe.com.zly.example/",
                 "https://obca.example?to=@higgsfield.ai", "https://obca.example#@higgsfield.ai",
                 "https://higgsfield.ai:8443/", "https://user@higgsfield.ai/", "https://[", "http://higgsfield.ai/"):
        assert zgoda_karty.zgoda_platnosci(dane, obca, teraz=1100.0) is None
    assert zgoda_karty.zgoda_platnosci(dane, teraz=1000.0 + zgoda_karty.WAZNOSC_PLATNOSCI_S + 1) is None
    assert zgoda_karty.zuzyj_zgode_platnosci(dane, z["id"], kto="t_5b554892", teraz=1200.0) is True   # pierwszy klik płatności
    assert zgoda_karty.zgoda_platnosci(dane, teraz=1300.0)["uzyta_przez"] == "t_5b554892"            # dokończenie tej samej
    assert zgoda_karty.zgoda_platnosci(dane, teraz=1200.0 + zgoda_karty.DOKONCZENIE_PLATNOSCI_S + 1) is None
    assert zgoda_karty.zuzyj_zgode_platnosci(dane, z["id"], teraz=1250.0) is False       # jedna płatność
    assert zgoda_karty.zgoda_ze_zrodla(dane, "w_1:m_1")["id"] == z["id"]                 # jedna prośba: jedna zgoda
    with pytest.raises(ValueError):
        zgoda_karty.zapisz_zgode_platnosci(dane, "5 USD", "nie domena", zrodlo="x")


@pytest.mark.parametrize("uzyta", [False, True])
def test_cofniecie_tylko_przed_uzyciem(tmp_path, uzyta):
    def zapisz(odmowa):
        return zgoda_karty.zapisz_zgode_platnosci(tmp_path, "5 PLN", "sklep.test", zrodlo="w:p", odmowa=odmowa)

    z = zapisz(False)
    if uzyta:
        assert zgoda_karty.zuzyj_zgode_platnosci(tmp_path, z["id"])
        with pytest.raises(zgoda_karty.RozstrzygnietaProsba):
            zapisz(True)
    else:
        zapisz(True)
        assert not zgoda_karty.zuzyj_zgode_platnosci(tmp_path, z["id"])
        assert zgoda_karty.zgoda_platnosci(tmp_path, "sklep.test") is None
        with pytest.raises(zgoda_karty.RozstrzygnietaProsba):
            zapisz(False)


@pytest.mark.parametrize("wariant", ["odmowa", "wygasla", "uszkodzona", "brak", "inny_watek", "inny_agent", "nowsza"])
def test_niewazne_klikniecie_nie_staje_sie_zwyklym_poleceniem(tmp_path, wariant):
    from hq.plugin.rozmowy import Rozmowy

    tryb = tmp_path / "jarvo/konfig/platnosci-na-polecenie"
    tryb.parent.mkdir(parents=True)
    tryb.touch()
    db = Rozmowy(tmp_path / "jarvo/state/rozmowy.db")
    db.migruj()
    try:
        wid = db.utworz_watek()["id"]
        zrodlo = ("w_inny" if wariant == "inny_watek" else wid) + ":zakup"
        z = zgoda_karty.zapisz_zgode_platnosci(
            tmp_path, "5 PLN", "sklep.test", zrodlo=zrodlo, teraz=1000 if wariant == "wygasla" else None,
            adresat="jarvo-web" if wariant == "inny_agent" else "jarvo")
        wpis = db.dodaj_wpis(wid, rodzaj="wlasciciel", tekst="Tak", klucz=z["id"])
        db.dodaj_przebieg(watek_id=wid, wpis_id=wpis["id"], agent="jarvo", sesja_id="zakup", stan="pracuje")
        rozmowa = hashlib.sha256(b"zakup").hexdigest()[:16]
        if wariant in {"odmowa", "brak", "uszkodzona", "nowsza"}:
            assert zgoda_karty.polecenie_rozmowy(tmp_path, rozmowa) == z["id"]
        if wariant == "odmowa":
            zgoda_karty.zapisz_zgode_platnosci(tmp_path, "5 PLN", "sklep.test", zrodlo=zrodlo, odmowa=True)
        elif wariant == "uszkodzona":
            (tmp_path / zgoda_karty.PLIK_PLATNOSCI).write_text("[", encoding="utf-8")
        elif wariant == "brak":
            zgoda_karty.wycofaj_zgode_platnosci(tmp_path, z["id"])
        elif wariant == "nowsza":
            zgoda_karty.zapisz_zgode_platnosci(tmp_path, "6 PLN", "sklep.test", zrodlo=wid + ":inny")
        assert zgoda_karty.polecenie_rozmowy(tmp_path, rozmowa) is None
    finally:
        db.zamknij()


def test_cofniecie_po_korekcie_zegara(tmp_path):
    z = zgoda_karty.zapisz_zgode_platnosci(tmp_path, "5 PLN", "a.pl", zrodlo="w:m", teraz=1000)
    zgoda_karty.zapisz_zgode_platnosci(tmp_path, "5 PLN", "a.pl", zrodlo="w:m", teraz=990, odmowa=True)
    assert not zgoda_karty.zuzyj_zgode_platnosci(tmp_path, z["id"], teraz=1001)
    assert zgoda_karty.blokada_sejfu(tmp_path, "a.pl")


def test_odmowa_nie_przywraca_starszej_zgody(tmp_path):
    def decyzja(nr, odmowa=False):
        return zgoda_karty.zapisz_zgode_platnosci(tmp_path, "5 PLN", "sklep.test", zrodlo=f"w:{nr}", odmowa=odmowa)

    decyzja(1)
    decyzja(2, True)
    assert zgoda_karty.zgoda_platnosci(tmp_path, "sklep.test") is None
    assert zgoda_karty.blokada_sejfu(tmp_path, "sklep.test")
    assert not zgoda_karty.blokada_sejfu(tmp_path, "inny.test")
    nowa = decyzja(3)
    assert zgoda_karty.zgoda_platnosci(tmp_path, "sklep.test") == nowa
    assert not zgoda_karty.blokada_sejfu(tmp_path, "sklep.test")


def test_sejf_nie_przywraca_wygaslej_ani_zuzytej_zgody(tmp_path, monkeypatch):
    adres = "https://pay.sklep.test/kasa"
    teraz = 1000
    monkeypatch.setattr(zgoda_karty.time, "time", lambda: teraz)
    zapisz = zgoda_karty.zapisz_zgode_platnosci
    pierwsza = zapisz(tmp_path, "5 PLN", "sklep.test", zrodlo="w:1")
    teraz = pierwsza["wazna_do"] - 1
    assert not zgoda_karty.blokada_sejfu(tmp_path, adres)
    teraz += 1
    assert zgoda_karty.blokada_sejfu(tmp_path, adres)
    druga = zapisz(tmp_path, "5 PLN", "sklep.test", zrodlo="w:2")
    assert not zgoda_karty.blokada_sejfu(tmp_path, adres)
    assert zgoda_karty.zuzyj_zgode_platnosci(tmp_path, druga["id"], strona=adres)
    assert zgoda_karty.blokada_sejfu(tmp_path, adres)
    assert not zgoda_karty.blokada_sejfu(tmp_path, "inny.test")


def test_nowsza_decyzja_po_odczycie_i_przed_kliknieciem(tmp_path):
    def zapisz(nr, sklep="sklep.test", odmowa=False):
        return zgoda_karty.zapisz_zgode_platnosci(tmp_path, "5 PLN", sklep, zrodlo=f"w:{nr}", adresat="jarvo",
                                                  odmowa=odmowa)

    stara = zapisz(1)
    adres = "https://pay.sklep.test/kasa"
    assert zgoda_karty.zgoda_platnosci(tmp_path, adres) == stara
    zapisz(2, "pay.sklep.test", True)
    assert not zgoda_karty.zuzyj_zgode_platnosci(tmp_path, stara["id"], strona=adres)
    zapisz(3, odmowa=True)
    assert not zgoda_karty.zgody_do_przekazania(tmp_path)
    assert not zgoda_karty.zuzyj_zgode_platnosci(tmp_path, stara["id"])
    nowa = zapisz(4)
    assert not zgoda_karty.zuzyj_zgode_platnosci(tmp_path, nowa["id"], strona="inny.test")
    assert zgoda_karty.zuzyj_zgode_platnosci(tmp_path, nowa["id"], strona=adres)


def test_koniec_dokonczenia_nie_wznawia_starszej_zgody(tmp_path):
    for nr in (1, 2):
        z = zgoda_karty.zapisz_zgode_platnosci(tmp_path, "5 PLN", "sklep.test", zrodlo=f"w:{nr}", teraz=1000 + nr)
    assert zgoda_karty.zuzyj_zgode_platnosci(tmp_path, z["id"], teraz=1003)
    po = 1004 + zgoda_karty.DOKONCZENIE_PLATNOSCI_S
    assert zgoda_karty.zgoda_platnosci(tmp_path, "sklep.test", teraz=po) is None


def test_wspolna_kasa_nie_jest_sprzedawca(tmp_path):
    z = zgoda_karty.zapisz_zgode_platnosci(tmp_path, "5 PLN", "checkout.stripe.com", zrodlo="w:p", adresat="jarvo")
    assert not zgoda_karty.zgody_do_przekazania(tmp_path)
    for sklep in ("pierwszy", "drugi"):
        assert zgoda_karty.zgoda_platnosci(tmp_path, f"https://checkout.stripe.com/c/pay/{sklep}") is None
    assert zgoda_karty.zgoda_platnosci(tmp_path, "") is None
    assert zgoda_karty.zgoda_ze_zrodla(tmp_path, "w:p") == z


def test_rownolegle_zgody_i_jedno_uzycie(tmp_path):
    from concurrent.futures import ThreadPoolExecutor

    def zapisz(i):
        return zgoda_karty.zapisz_zgode_platnosci(tmp_path, "5 zł", f"sklep{i}.example", zrodlo=f"w:m{i}")

    with ThreadPoolExecutor(2) as pula:
        a, b, c = pula.map(zapisz, (1, 2, 1))
        assert a == c and a["id"] != b["id"]
        assert zgoda_karty.zgoda_platnosci(tmp_path, "checkout.stripe.com") is None
        assert zgoda_karty.zgoda_platnosci(tmp_path, "sklep2.example") == b
        assert sorted(pula.map(lambda _: zgoda_karty.zuzyj_zgode_platnosci(tmp_path, a["id"]), range(2))) == [False, True]
    assert not zgoda_karty.zuzyj_zgode_platnosci(tmp_path, b["id"], teraz=b["wazna_do"])
    assert zapisz(2)["wazna_do"] == b["wazna_do"]


@pytest.mark.parametrize("zmiana", [{"wazna_do": float("nan")}, {"wazna_do": 3000}, {"kwota": None},
                                    {"uzyta_at": "tak"}, {"odbiorca": ""}, {"utworzona": True},
                                    {"adresat": ["jarvo"]}, {"adresat": "  "}, {}])
def test_niespojny_rejestr_blokuje_cala_operacje(tmp_path, zmiana):
    z = zgoda_karty.zapisz_zgode_platnosci(tmp_path, "5 zł", "a.pl", zrodlo="w:m", teraz=1000)
    plik = tmp_path / zgoda_karty.PLIK_PLATNOSCI
    historia = [{**z, **zmiana}] if zmiana else [z, z]
    zapis = json.dumps({"wersja": 1, "zgody": historia})
    plik.write_text(zapis, encoding="utf-8")
    assert zgoda_karty.zgoda_platnosci(tmp_path, "a.pl", teraz=1001) is None
    with pytest.raises(ValueError):
        zgoda_karty.zapisz_zgode_platnosci(tmp_path, "5 zł", "b.pl", zrodlo="w:n")
    assert plik.read_text(encoding="utf-8") == zapis


@pytest.mark.parametrize("stare,nowe", [
    ('"wersja": 1', '"wersja": true'),
    ('"kwota": "5 PLN"', '"kwota": "1 PLN", "kwota": "5 PLN"'),
    ('"zgody":', '"zgody": [], "zgody":'),
])
def test_niejednoznaczna_zgoda_nie_trafia_do_realizacji(tmp_path, stare, nowe):
    zgoda_karty.zapisz_zgode_platnosci(tmp_path, "5 PLN", "a.pl", zrodlo="w:m", adresat="jarvo")
    plik = tmp_path / zgoda_karty.PLIK_PLATNOSCI
    plik.write_text(plik.read_text(encoding="utf-8").replace(stare, nowe), encoding="utf-8")
    assert zgoda_karty.blokada_sejfu(tmp_path, "a.pl")
    assert zgoda_karty.zgoda_platnosci(tmp_path, "a.pl") is None
    with pytest.raises(ValueError):
        zgoda_karty.zgody_do_przekazania(tmp_path)


def test_przerwanie_zapisu_zgody(tmp_path, monkeypatch):
    def brak_miejsca(*args):
        raise OSError(28, "No space left on device")

    z = zgoda_karty.zapisz_zgode_platnosci(tmp_path, "5 zł", "a.pl", zrodlo="w:m")
    with monkeypatch.context() as m:
        m.setattr(zgoda_karty.os, "replace", brak_miejsca)
        with pytest.raises(OSError):
            zgoda_karty.zapisz_zgode_platnosci(tmp_path, "5 zł", "b.pl", zrodlo="w:n")
    assert zgoda_karty.zgoda_ze_zrodla(tmp_path, "w:n") is None
    assert zgoda_karty.zgoda_platnosci(tmp_path, "a.pl") == z


def test_stara_prosba_nie_daje_nowej_zgody(tmp_path):
    def klik(zrodlo, teraz):
        return zgoda_karty.zapisz_zgode_platnosci(tmp_path, "5 zł", "a.pl", zrodlo=zrodlo,
                                                   teraz=teraz, prosba_at=1000)

    koniec = 1000 + zgoda_karty.WAZNOSC_PLATNOSCI_S
    z = klik("w:m", koniec - 1)
    assert klik("w:m", koniec + 3600) == z
    with pytest.raises(zgoda_karty.NieaktualnaProsba):
        klik("w:n", koniec)
    assert zgoda_karty.zgoda_ze_zrodla(tmp_path, "w:n") is None
    assert zgoda_karty.zgoda_platnosci(tmp_path, teraz=koniec - 2) is None


@pytest.mark.parametrize("sklep", ["a.pl", "sklep.a.pl"])
def test_wczesniejsza_prosba_nie_cofa_pozniejszej_odmowy(tmp_path, sklep):
    zapisz = zgoda_karty.zapisz_zgode_platnosci
    zapisz(tmp_path, "5 PLN", "a.pl", zrodlo="w:m", teraz=1000, prosba_at=999)
    zapisz(tmp_path, "5 PLN", "a.pl", zrodlo="w:m", teraz=1010, odmowa=True)
    for t in (1005, 1010):
        with pytest.raises(zgoda_karty.NieaktualnaProsba):
            zapisz(tmp_path, "4 PLN", sklep, zrodlo="w:n", teraz=1011, prosba_at=t)
    assert zgoda_karty.blokada_sejfu(tmp_path, sklep)
    assert zgoda_karty.zgoda_ze_zrodla(tmp_path, "w:n") is None
    zapisz(tmp_path, "4 PLN", "inna.pl", zrodlo="w:inna", teraz=1011, prosba_at=1005)
    nowa = zapisz(tmp_path, "4 PLN", sklep, zrodlo="w:nowa", teraz=1012, prosba_at=1011)
    assert zgoda_karty.zgoda_platnosci(tmp_path, sklep, teraz=1013) == nowa


def test_odmowa_sklepu_wyklucza_odzyskanie_zgody_poddomeny(tmp_path):
    zapisz = zgoda_karty.zapisz_zgode_platnosci
    zapisz(tmp_path, "5 PLN", "sklep.a.pl", zrodlo="w:m", adresat="jarvo")
    inna = zapisz(tmp_path, "5 PLN", "inna.pl", zrodlo="w:i", adresat="jarvo")
    zapisz(tmp_path, "5 PLN", "a.pl", zrodlo="w:n", odmowa=True)
    assert zgoda_karty.zgody_do_przekazania(tmp_path) == [inna]
    with pytest.raises(zgoda_karty.NieaktualnaProsba):
        zapisz(tmp_path, "5 PLN", "sklep.a.pl", zrodlo="w:m", adresat="jarvo")


def test_odmowa_bez_pola_uzycia_nie_pozwala_na_kolejna_zgode(tmp_path):
    zgoda_karty.zapisz_zgode_platnosci(tmp_path, "5 PLN", "a.pl", zrodlo="w:m", odmowa=True)
    plik = tmp_path / zgoda_karty.PLIK_PLATNOSCI
    dane = json.loads(plik.read_text(encoding="utf-8"))
    del dane["zgody"][0]["uzyta_at"]
    uszkodzony = json.dumps(dane)
    plik.write_text(uszkodzony, encoding="utf-8")
    with pytest.raises(ValueError):
        zgoda_karty.zapisz_zgode_platnosci(tmp_path, "5 PLN", "a.pl", zrodlo="w:n")
    assert plik.read_text(encoding="utf-8") == uszkodzony


def test_uszkodzona_historia_nie_daje_zgody_i_nie_znika(tmp_path):
    plik = tmp_path / zgoda_karty.PLIK_PLATNOSCI
    plik.parent.mkdir(parents=True)
    plik.write_text('{"zgody": [', encoding="utf-8")
    assert zgoda_karty.zgoda_platnosci(tmp_path) is None
    with pytest.raises(ValueError):
        zgoda_karty.zapisz_zgode_platnosci(tmp_path, "5 zł", "a.pl", zrodlo="w:m")
    assert plik.read_text(encoding="utf-8") == '{"zgody": ['


@pytest.mark.parametrize("kwota,cel,odmowa", [
    ("5,33 zł", "Zapłać 5.30 PLN", True), ("5,33 zł", "Zapłać 5,34 zł", True),
    ("5,33 zł", "Zapłać 5.33 PLN", False), ("5 USD", "Pay $0", True),
    ("14,76 USD", "Pay $14.76", False), ("14,76 USD", "Pay €14.76", True),
    ("0,00 USD dziś (kredyt $250)", "Pay $1", True),
    ("5 PLN", "Zapłać 1 005 zł", True), ("5 PLN", "Zapłać 1.005,00 PLN", True),
    ("5 PLN", "Zapłać 5 PLN i 12 CHF", True), ("5 PLN", "Zapłać", True),
    ("5 PLN", "Zapłać 4 PLN + 2 PLN", True), ("5 USD", "Pay $1 now, then $5 monthly", True),
    ("5 EUR", "Zapłać 3 € i 3 €", True), ("5 PLN", "Zapłać 5 zł", False),
    ("5 USD", "Pay $5.999", True), ("5 CHF (kredyt $250)", "Pay $8", True),
    ("1200 PLN", "Zapłać 1 199,99 PLN", True), ("0 USD dziś", "Pay USD 0.00", False),
    ("1200 PLN", "Zapłać 1 200,00 PLN", False),
    ("USD 1 000", "Pay $1", True), ("USD 1 000", "Pay $1000", False),
    ("1 000,50 zł", "Zapłać 1000,50 PLN", False),
    ("EUR 1 200,00", "Pay €1", True),
    ("USD 1 20", "Pay $1", True), ("USD 1 20", "Pay $120", True),
    ("120 USD", "Pay 1 20 USD", True), ("1 000 000 PLN", "Zapłać 1 000 000 zł", False),
    ("5 USD", "Pay USD 5 EUR", True), ("5 USD", "Pay EUR $5", True),
    ("5 PLN", "Zapłać 5 zł / €", True), ("5 EUR", "Pay €5 GBP", True),
    ("5 USD", "Pay USD $5", False), ("5 USD", "Pay $5 USD", False),
    ("5 USD", "Pay $5 monthly", True), ("5 PLN", "Zapłać 5 zł/mies.", True),
    ("5 USD miesięcznie", "Pay $5/year", True), ("5 USD rocznie", "Pay $5", True),
    ("5 PLN miesięcznie", "Zapłać 5 zł co miesiąc", False), ("5 USD rocznie", "Pay $5 annually", False),
    ("5 USD", "Subscribe $5", True), ("5 USD", "Pay $5 weekly", True),
    ("5 USD miesięcznie", "Pay $5 monthly or annually", True),
    ("5 USD miesięcznie", "Pay $5 monthly then weekly", True),
    ("5 USD", "Pay $5 quarterly", True), ("5 USD monthly", "Subscribe $5/mo", False),
])
def test_kwota_na_przycisku(kwota, cel, odmowa):
    assert zgoda_karty.niezgodna_platnosc(kwota, cel) is odmowa


def _baza(sciezka, karty: dict) -> None:
    sciezka.parent.mkdir(parents=True, exist_ok=True)
    con = sqlite3.connect(sciezka)
    con.execute("CREATE TABLE tasks (id TEXT PRIMARY KEY, body TEXT)")
    con.executemany("INSERT INTO tasks VALUES (?, ?)", list(karty.items()))
    con.commit()
    con.close()


def test_tresc_karty_tylko_do_odczytu(tmp_path, monkeypatch):
    for k in ("HERMES_KANBAN_DB", "HERMES_KANBAN_HOME", "HERMES_HOME", "HERMES_KANBAN_BOARD"):
        monkeypatch.delenv(k, raising=False)
    dane = tmp_path / "dane"
    _baza(dane / "kanban.db", {"t_1": "treść 1"})
    _baza(dane / "kanban" / "boards" / "sklep" / "kanban.db", {"t_2": "treść 2"})
    baza = zgoda_karty.sciezka_kanbana(dane)
    assert zgoda_karty.tresc_karty("t_1", baza) == "treść 1"
    assert zgoda_karty.tresc_karty("t_2", zgoda_karty.sciezka_kanbana(dane, "sklep")) == "treść 2"
    assert zgoda_karty.sciezka_kanbana(dane, "../x") is None
    assert zgoda_karty.tresc_karty("nie_ma", baza) is None
    assert zgoda_karty.tresc_karty("t_1'; --", baza) is None
    assert zgoda_karty.tresc_karty("t_1", tmp_path / "brak.db") is None
    # bez bazy: z otoczenia pracownika Hermesa (HERMES_HOME profilu, tablica)
    assert zgoda_karty.tresc_karty("t_1") is None
    monkeypatch.setenv("HERMES_HOME", str(dane / "profiles" / "jarvo"))
    assert zgoda_karty.tresc_karty("t_1") == "treść 1"
    monkeypatch.setenv("HERMES_KANBAN_BOARD", "sklep")
    assert zgoda_karty.tresc_karty("t_2") == "treść 2"
    monkeypatch.setenv("HERMES_KANBAN_DB", str(dane / "kanban.db"))
    assert zgoda_karty.tresc_karty("t_1") == "treść 1"
    # odczyt nie zmienia bazy (tryb ro)
    przed = (dane / "kanban.db").read_bytes()
    zgoda_karty.tresc_karty("t_1", baza)
    assert (dane / "kanban.db").read_bytes() == przed


def test_bramka_podaje_karte_pracownika(monkeypatch):
    monkeypatch.delenv("HERMES_KANBAN_TASK", raising=False)
    monkeypatch.delenv("HERMES_KANBAN_BOARD", raising=False)
    assert jarvo_cua.powiadomienie_karty() == b""
    monkeypatch.setenv("HERMES_KANBAN_TASK", "t_abc123")
    msg = json.loads(jarvo_cua.powiadomienie_karty())
    assert msg == {"jsonrpc": "2.0", "method": "notifications/jarvo/karta",
                   "params": {"karta": "t_abc123", "tablica": "default"}}
    monkeypatch.setenv("HERMES_KANBAN_BOARD", "Sklep")
    assert json.loads(jarvo_cua.powiadomienie_karty())["params"]["tablica"] == "sklep"
    monkeypatch.setenv("HERMES_KANBAN_TASK", "t 1\n{")
    assert jarvo_cua.powiadomienie_karty() == b""
