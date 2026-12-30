"""Redaktor Aktualizacji (hq/plugin/redaktor.py, redaktor_wyniki.py, sedzia.py): co kod przyjmuje od modelu, czego nie
pozwala mu zrobić i co sam rozpoznaje w słowach agentów oraz właściciela, po polsku i po angielsku. Prawdziwe reguły na
prawdziwych zdaniach z raportów; modelu tu nie ma, jego odpowiedzi są wpisane w testach."""
import datetime as dt
import json

import pytest

from conftest import load_script

red = load_script("hq/plugin/redaktor.py", "jarvo_hq_redaktor")
wyn = load_script("hq/plugin/redaktor_wyniki.py", "jarvo_hq_redaktor_wyniki")
sad = load_script("hq/plugin/sedzia.py", "jarvo_hq_sedzia")

TERAZ = dt.datetime(2026, 12, 24, 10, 20).timestamp()
DZIEN = 86400.0


def t(pl, en=None):
    return {"pl": pl, "en": pl if en is None else en}


def wpis(tekst, id="a", profil="jarvo-hacker", ts=TERAZ - 4000, nazwa=None, przypomnienie=False):
    return {"id": id, "profil": profil, "nazwa": nazwa or profil, "ts": ts, "tekst": tekst, "przypomnienie": przypomnienie}


def pyt(pl, en=None, **pola):
    return red.nowe_pytanie(t(pl, en), **pola)


def karta(*pytania, rodzaj="decyzja", tytul="Sprawa", zdania=(), **pola):
    return red.nowa_karta(rodzaj, tytul=t(tytul), pytania=list(pytania), zdania=[{**t(z), "z": ["a"]} for z in zdania], **pola)


def sprawa(k, id=1, stan="otwarta", zmieniona=TERAZ - 3600, **pola):
    return {"id": id, "stan": stan, "karta": k, "od": TERAZ - 3600, "zmieniona": zmieniona, "odlozona_do": None, **pola}


def dopisek(tekst, ts=TERAZ):
    return {"ts": ts, "do_kogo": "jarvo", "tekst": tekst}


def przyjmij(odpowiedz, wpisy, sprawy=(), dopiski=(), zasady=(), pelne=None):
    return red.przyjmij(odpowiedz if isinstance(odpowiedz, str) else json.dumps(odpowiedz), TERAZ, list(wpisy),
                        {**{w["id"]: w["tekst"] for w in wpisy}, **(pelne or {})}, list(sprawy), list(dopiski), zasady)


def polacz(nowa, stara, dokladaj=True):
    red._polacz(nowa, stara, dokladaj, TERAZ)
    return nowa


# ------------------------------------------------------------------------------------------------- co jest nowe
INNA_KWOTA = [
    ("5 zł", "5 tys. zł"), ("5 tys. zł", "5 zł"), ("49 EUR", "49 PLN"), ("5 tys. zł", "5 mln zł"),
    ("5 zł", "5 tysięcy złotych"), ("5 USD", "5k USD"), ("$5", "$5k"), ("$5k", "$5M"),
    ("$5 million", "$5 billion"), ("$49", "€49"), ("49 euro", "49 dolarów"), ("20 USD", "20 USDC"),
    ("20 USDC", "20 USDT"), ("0.005 BTC", "0.001 BTC"), ("0.5 SOL", "0.5 ETH"), ("1,5 tys. zł", "1,6 tys. zł"),
    ("49 funtów", "49 CHF"), ("49 PLN", "49 SEK"), ("49 AUD", "490 AUD"), ("49 AUD", "49 CAD"),
    ("49 zł", "49 franków"), ("49 zł", "49 chf"), ("49 franków", "490 franków"), ("JPY 500", "JPY 5000"),
    ("SEK 49", "NOK 49"), ("5 tys. UAH", "5 mln UAH"), ("5 zł", "5 tys"), ("5 tys", "6 tys"), ("$5-10k", "$5-20k"),
    ("$5-10k", "$10k"), ("5–10 tys. zł", "4–10 tys. zł"), ("2-5 zł", "2-5 EUR"),
]
TA_SAMA_KWOTA = [
    ("5 tys. zł", "5000 zł"), ("5 tys. zł", "5 000,00 PLN"), ("5,5 tysiąca złotych", "5500 zł"),
    ("1,2 mln zł", "1 200 000 zł"), ("$5k", "5,000 USD"), ("$5.50", "5,50 dolara"), ("€49", "49 euro"),
    ("EUR 49", "49.00 EUR"), ("$1,234.50", "1 234,50 USD"), ("20 usdc", "20 USDC"), ("SEK 49", "49 SEK"),
    ("49 AUD", "49,00 AUD"), ("5-10 tys. zł", "5000–10000 PLN"), ("co 49 sek", "co 50 sek"),
]
INNY_WARUNEK = [
    ("Saldo 300 zł, zapłacić fakturę?", "Saldo 1200 zł, zapłacić fakturę?"),
    ("Saldo 1 200 zł, zapłacić fakturę?", "Saldo 1 300 zł, zapłacić fakturę?"),
    ("Balance $49.00, pay the invoice?", "Balance $490.00, pay the invoice?"),
    ("Zapłacić fakturę hostingu do 24.12?", "Zapłacić fakturę hostingu do 28.12?"),
    ("Składamy wniosek PARP do 24 grudnia?", "Składamy wniosek PARP do 20 grudnia?"),
    ("Submit the PARP grant by Dec 24?", "Submit the PARP grant by Dec 20?"),
    ("Składamy wniosek PARP dziś do 18:00?", "Składamy wniosek PARP dziś do 16:00?"),
    ("Zapłacić fakturę hostingu do środy?", "Zapłacić fakturę hostingu do piątku?"),
]
TEN_SAM_WARUNEK = [
    ("Zapłacić fakturę hostingu do 24.12?", "Zapłacić fakturę hostingu do 24 grudnia?"),
    ("Saldo 1200 zł, zapłacić fakturę?", "Saldo 1 200,00 PLN, zapłacić fakturę?"),
    ("Zapłacić fakturę hostingu 49 zł? Czeka 3 dni.", "Zapłacić fakturę hostingu 49 zł? Czeka 4 dni."),
    ("Wysłać 276 zgłoszeń na konkursy (15 h)?", "Wysłać 274 zgłoszenia na konkursy (14 h)?"),
    ("Dzienny limit straty przekroczony: 2 zł", "Dzienny limit straty przekroczony: 5 zł"),
    ("[2026-12-13T01:00:03] Restartować bramę agentów?", "[2026-12-14T17:10:53] Restartować bramę agentów?"),
]


@pytest.mark.parametrize("zdanie", ["Zapłacić fakturę hostingu {}?", "Pay the hosting invoice {}?"])
def test_inna_kwota_albo_waluta_to_nowe_pytanie_a_inny_zapis_nie(zdanie):
    for wczoraj, dzis in INNA_KWOTA:
        assert red.nowe_linie(zdanie.format(dzis), [zdanie.format(wczoraj)]) == zdanie.format(dzis), (wczoraj, dzis)
    for wczoraj, dzis in TA_SAMA_KWOTA:
        assert red.nowe_linie(zdanie.format(dzis), [zdanie.format(wczoraj)]) is None, (wczoraj, dzis)


def test_zmieniony_termin_to_nowe_pytanie_a_zmieniony_licznik_nie():
    for wczoraj, dzis in INNY_WARUNEK:
        assert red.nowe_linie(dzis, [wczoraj]) == dzis, dzis
    for wczoraj, dzis in TEN_SAM_WARUNEK:
        assert red.nowe_linie(dzis, [wczoraj]) is None, dzis
    # liczy się ostatni raport: kwota, która wróciła, też jest zmianą
    saldo = "Saldo {} zł, zapłacić fakturę?".format
    assert red.nowe_linie(saldo(300), [saldo(1200), saldo(300)]) and red.nowe_linie(saldo(300), [saldo(300), saldo(1200)]) is None


def test_powtorzony_raport_nie_wchodzi_a_krotkie_pytanie_tak():
    wczoraj = "SEDNO: 276 okazji do wzięcia, najlepsza: Nebius.\n• enigma-labz: 137 do wzięcia, najlepsza ocena 9"
    dzis = wczoraj.replace("276 okazji", "274 okazje").replace("137", "136")
    pytanie = "Do decyzji:\n1. Nabór PARP kończy się jutro o 16:00, składamy wniosek?"
    assert red.nowe_linie(dzis, [wczoraj]) is None and red.nowe_linie(f"{dzis}\n{pytanie}", [wczoraj]) == pytanie
    stary = "SEDNO: jeden konkurs dziś.\nZapłacić 1200 zł?\nCo dalej?\n1. Nabór PARP kończy się jutro, składamy wniosek?"
    for x in ("Zapłacić 5 tys. zł?", "Zapłacić 1200 EUR?", "Pay $1200?", "OOBE: wchodzimy?", "20 zł?", "OK?"):
        assert red.nowe_linie(f"Do decyzji:\n{x}\nSEDNO: jeden konkurs dziś.", [stary]) == f"Do decyzji:\n{x}"
        assert red.nowe_linie(x, [x]) is None
    assert red.nowe_linie("Zapłacić 1 200 PLN?", [stary]) is None
    # długi raport: same nagłówki to nie zmiana, a nowa kwota nie może wypaść za limitem
    def dlugi(ile):
        return "SEDNO: Monitoring.\n" + "Wyniki:\n" * 400 + f"Sprzedaż: {ile} zł"
    assert red.nowe_linie(dlugi(500), [dlugi(500)]) is None
    assert "Sprzedaż: 0 zł" in red.skroc(red.nowe_linie(dlugi(0), [dlugi(500)]), red.WPIS_MAKS)


def test_ten_sam_alarm_co_kwadrans_wchodzi_raz():
    alarm = ('ALERT TRADER ({}): Strażnik ryzyka: przekroczono dzienny limit straty ({} USD <= -1.50 USD).\n'
             '{{"wakeAgent": true}}').format
    pierwszy = red.nowe_linie(alarm("2026-12-13T01:00:03", "-2.00"), [])
    assert "wakeAgent" not in pierwszy and red.nowe_linie(alarm("2026-12-13T17:30:53", "-5.93"), [pierwszy]) is None


# ------------------------------------------------------------------------------------------------- odpowiedź modelu
def odpowiedz(zdanie, pytanie="Wysłać maila do ALBERT?", **pola):
    k = {"sprawa": None, "rodzaj": "decyzja", "tytul": {"pl": "Zgłoszenie do ALBERT", "en": "ALBERT application"},
         "zdania": [{"pl": zdanie, "en": "The email is ready.", "z": ["W1"]}], "link": "https://zmyslony.pl",
         "pytania": [{"pl": pytanie, "en": "Send it?", "z": ["W1"], "powod": "nieodwracalne", "radzi": "tak"}], **pola}
    return {"karty": [k], "zamknij": []}


@pytest.mark.parametrize("zrodlo, kwota, dopusc", [
    ("Pula 100 tys. USD", "100,000 USD", True), ("Grant: 10 thousand EUR", "10 000 EUR", True),
    ("Pula 1,5 tys. zł", "1 500 zł", True), ("Pula 1,5 tys. zł", "15 000 zł", False),
    ("Wpisowe 2 tys. zł", "200 000 zł", False), ("Fee: 2k USD", "2000000 USD", False),
    ("12 osób, pula 2 tys. zł", "12 000 zł", False), ("Pula 2 tys. zł", "2 000 000 zł", False),
])
def test_brief_kwota_jest_zwiazana_z_wlasnym_mnoznikiem(zrodlo, kwota, dopusc):
    assert (red.Podstawa([zrodlo]).obca_liczba(kwota) is None) is dopusc


def test_brief_nazwa_autora_dotyczy_tylko_jego_wpisu():
    tekst = "Czy zapłacić 200 zł za reklamę?"
    autor = dict(wpis(tekst, nazwa="Reklama", profil="jarvo-sales"), autor="Marta")
    ktos = dict(wpis(tekst, "b", "jarvo-support", nazwa="Sprawy"), autor="Natalia")
    def sprawdz(imie):
        q = f"Czy {imie} ma zapłacić 200 zł za reklamę?"
        o = {"karty": [{"rodzaj": "decyzja", "tytul": t("Reklama"), "pytania": [dict(t(q), z=["W1"], powod="platnosc")]}]}
        return przyjmij(o, [autor, ktos]).karty
    assert sprawdz("Marta")[0][1]["profil"] == "jarvo-sales"
    assert not sprawdz("Natalia") and not sprawdz("Kamil")


@pytest.mark.parametrize("rodzaj", ["gotowe", "zepsute", "wiedz"])
def test_brief_aktualizacja_z_wynikiem_nie_chowa_platnosci(rodzaj):
    pytanie = pyt("Zapłacić fakturę 49 zł?", powod="platnosc", od=TERAZ)
    k = polacz(karta(rodzaj=rodzaj), karta(pytanie), dokladaj=False)
    s = sprawa(k)
    assert red.miejsce(s, TERAZ + 2 * DZIEN) in ("dawno", "wierzch")
    assert red.otwarte(k, TERAZ) == [pytanie] and red._porzadek(s, TERAZ)[0] == 0


@pytest.mark.parametrize("drugi", ["jarvo", "jarvo-hacker"])
@pytest.mark.parametrize("kolejnosc", [[1, 2], [2, 1], [2]])
def test_autor_pytania_dostaje_odpowiedz_niezaleznie_od_zdan_i_kolejnosci(drugi, kolejnosc):
    w = [wpis("Podaj swoje miasto.", "a", "jarvo-web"), wpis("What is your degree?", "b", drugi)]
    pytania = [dict(t(w[i - 1]["tekst"]), z=[f"W{i}"], powod="dane") for i in kolejnosc]
    o = odpowiedz("Formularz czeka.", pytania=pytania)
    wynik = przyjmij(o, w)
    assert {k["profil"]: (k["zrodla"], [p["pl"] for p in k["pytania"]]) for _, k in wynik.karty} == {
        w[i - 1]["profil"]: ([w[i - 1]["id"]], [w[i - 1]["tekst"]]) for i in kolejnosc}
    dopiski = [dopisek("Mieszkam w Warszawie"), dopisek("I have no degree")]
    assert [(z["profil"], z["slowa"]) for _, k in wynik.karty for z in red.znane_fakty(k, dopiski)] == [
        (w[i - 1]["profil"], i) for i in kolejnosc]


@pytest.mark.parametrize("z", [["W1", "W2"], ["W2", "W1"]])
def test_niejednoznaczne_pytanie_wraca_do_poprawy_zamiast_do_przypadkowego_agenta(z):
    q = "Should I fill out the Sarvam form?"
    w = [wpis(q), wpis(q, "b", "jarvo")]
    o = {"karty": [{"rodzaj": "decyzja", "pytania": [dict(t(q), z=z)]}],
         "zlecenia": [{"pytanie": q, "z": z, "zasada": "Z1"}]}
    for zasady in ([], TLO["zasady"]):
        wynik = przyjmij(o, w, zasady=zasady)
        assert not wynik.karty and not wynik.zlecenia
        assert any(q in uwaga for uwaga in red.uwagi(json.dumps(o), TERAZ, wynik, [], w))
    w[1]["profil"] = w[0]["profil"]
    assert przyjmij(o, w).karty[0][1]["profil"] == w[0]["profil"]


def test_obca_sprawa_nie_potwierdza_nazwy_ani_nie_przejmuje_pytania():
    q = "Czy wypełnić formularz Sarvam?"
    s = sprawa(karta(pyt(q, z=["a"]), profil="jarvo-web", zrodla=["a"]))
    w = [wpis("Czy wypełnić formularz Fireworks?", "b")]
    o = odpowiedz("Formularz czeka.", sprawa=1, pytanie=q)
    wynik = przyjmij(o, w, [s], pelne={"a": q}, zasady=TLO["zasady"])
    assert not wynik.karty and not wynik.zlecenia
    o["karty"][0]["pytania"][0].update(t(w[0]["tekst"]))
    [[nr, k]] = przyjmij(o, w, [s], pelne={"a": q}).karty
    assert nr is None and k["profil"] == "jarvo-hacker" and k["zrodla"] == ["b"]


@pytest.mark.parametrize("minelo", [True, False])
def test_brief_rozdzielone_pytanie_ma_ten_sam_termin_i_odpowiedz(minelo):
    a, b = "Czy opłacić hosting za 70 zł?", "Zapłacić fakturę za reklamę 49 zł?"
    pytania = [dict(t(s), z=[f"W{i}"], powod="platnosc") for i, s in enumerate((a, b), 1)]
    o = {"karty": [{"rodzaj": "decyzja", "tytul": t("Opłaty"), "pytania": pytania}]}
    if minelo:
        pytania[1]["termin"] = "2026-12-24 08:15"
    w = [wpis(a), wpis(b + (" Termin 24.12 08:15" if minelo else ""), "b", "jarvo-web")]
    obca = sprawa(karta(pyt(b, odp="tak"), profil="jarvo-ads"), 12, "zalatwiona")
    stara = sprawa(karta(pyt(b, odp="nie", z=["c"]), profil="jarvo-web"), 11, "zalatwiona")
    wynik = przyjmij(o, w, [obca, stara])
    nr, k = wynik.karty[0]
    assert nr is None and k["profil"] == "jarvo-hacker" and len(red.otwarte(k, TERAZ)) == 1
    if minelo:
        assert len(wynik.karty) == 1
    else:
        nr, k = wynik.karty[1]
        assert nr == 11 and k["pytania"][0]["odp"] == "nie" and red.stan_po_karcie(stara, k) == "zalatwiona"


@pytest.mark.parametrize("tekst, godzina", [
    ("Termin: do 24.12 09:59.", dt.datetime(2026, 12, 24, 9, 59)),
    ("Deadline: 2026-12-24 16:59.", dt.datetime(2026, 12, 24, 16, 59)),
    ("Submission closes Dec 24, 11:59 PM.", dt.datetime(2026, 12, 24, 23, 59)),
    ("Applications close by 24 December at 8pm PT.", dt.datetime(2026, 12, 25, 4, tzinfo=dt.timezone.utc)),
])
def test_brief_data_z_wyniku_wygasa_razem_z_godzina(tekst, godzina):
    termin = godzina.timestamp()
    assert not red.po_terminie(tekst, termin) and red.po_terminie(tekst, termin + 1)
    assert not red.po_terminie("Received 29.12.2026 at 10:00.", TERAZ + 6 * DZIEN)


@pytest.mark.parametrize("tekst, powod, dane", [
    ("Please provide your city and LinkedIn address.", "dane", True),
    ("Podaj miasto i adres LinkedIn.", "dane", True),
    ("Please plug in phone third to the charger?", "reka", False),
    ("Podłącz telefon do ładowarki?", "reka", False),
    ("Please provide the SMS verification code sent to your number?", "reka", False),
])
def test_brief_rodzaj_pytania_bez_redaktora(tekst, powod, dane):
    p, = wyn.karta_z_pytania(wpis(tekst), tekst, TERAZ)["pytania"]
    assert (p["powod"], p["dane"]) == (powod, dane)
    if powod == "reka":
        assert red.nie_do_pominiecia(red.nowy_wynik(), [], [wpis("1. " + tekst)])


@pytest.mark.parametrize("tekst, oddaj", [
    ("Should Hacker fill out the AI4Life form?", True), ("Should I assign the phone to Trader?", True),
    ("Should I approve the new agent skill rule?", True), ("Should I click confirm on the agent phone?", True),
    ("Should I click to pay for hosting?", False), ("Should I approve the contract?", False),
    ("Should I fill in your address?", False), ("Should I enter the SMS verification code?", False),
    ("Czy kliknąć i zapłacić za hosting?", False), ("Czy wypełnić formularz AI4Life?", True),
])
def test_brief_oddaje_zwykla_prace_nie_chronione_decyzje(tekst, oddaj):
    wynik = przyjmij({"karty": [], "zlecenia": [{"pytanie": tekst, "z": ["W1"], "zasada": "Z1"}]}, [wpis(tekst)], zasady=TLO["zasady"])
    assert [z["pytanie"] for z in wynik.zlecenia] == ([tekst] if oddaj else [])


def test_brief_rezygnacja_jest_dla_sprawy_do_jawnego_wznowienia():
    q = "Czy wpłacić 20 USDC do OOBE?"
    odloz = dopisek("Odpuszczamy OOBE.", TERAZ - 60)
    for t2 in ("Jednak robimy OOBE, zasil portfel", "Resume OOBE."):
        assert not red.odpuszczone(q, [dopisek(t2), odloz])
        assert red.odpuszczone(q, [odloz, dopisek(t2, TERAZ - 90)])
    for t2 in ("Czy wznawiamy OOBE?", "Resume Fireworks", "Let's not resume OOBE"):
        assert red.odpuszczone(q, [odloz, dopisek(t2)])
    k = karta(pyt(q), tytul="Konkursy OOBE i Fireworks")
    assert red.bez_odpuszczonych(k, [dopisek("Drop Fireworks")], [])["pytania"] == k["pytania"]
    tekst = "Horizon Bridge: fundujemy portfel na 20 USDC?"
    assert red.moze_wazne(wpis(""), [tekst], [], [], [], TERAZ)
    assert not red.moze_wazne(wpis(""), [tekst], [], [], [dopisek("Drop Horizon Bridge")], TERAZ)


def test_brief_dlugi_raport_nie_budzi_modelu_dla_licznika_ale_nowa_kwota_zostaje():
    stary = "SEDNO: 276 okazji do wzięcia, najlepsza: Nebius.\n" + "Wyniki audytu:\n" * 250 + "Sprzedaż: 500 zł"
    nowy = stary.replace("276 okazji", "274 okazje")
    assert red.nowe_linie(nowy, [stary]) is None
    assert "Sprzedaż: 0 zł" in red.nowe_linie(nowy.replace("500 zł", "0 zł"), [stary])
    assert red.nowe_linie(nowy, ["Zupełnie inny wpis", stary]) is None


def test_zmyslona_liczba_nazwa_i_adres_nie_wchodza_na_karte():
    w = [wpis("List do ALBERT gotowy, stawka 19 320 PLN. Wysłać?", profil="jarvo-stevejobs")]
    [[_, k]] = przyjmij(odpowiedz("Bez Twoich danych mail do ALBERT stoi, stawka 19320 PLN w notatkach Jarva."), w).karty
    assert (len(k["zdania"]), k["link"], k["profil"]) == (1, None, "jarvo-stevejobs")
    for zle in ("Stawka to 25 200 PLN.", "Mail do firmy Mistral jest gotowy."):
        r = przyjmij(odpowiedz(zle), w)
        assert not r.karty[0][1]["zdania"] and len(r.odrzucone) == 1, zle
    bez_zrodla = {"karty": [{"rodzaj": "gotowe", "tytul": t("Sekcja gotowa"), "zdania": [{**t("Sekcja gotowa."), "z": ["W9"]}]}]}
    assert not przyjmij(bez_zrodla, w).karty
    for zla in ("nie wiem", "[]", '{"karty": 5}', ""):
        with pytest.raises(ValueError):
            przyjmij(zla, w)


@pytest.mark.parametrize("smiec", [
    {"karty": [None, 5, "x", {"rodzaj": "decyzja", "zdania": 5, "pytania": "x", "tytul": [], "sprawa": True}], "zamknij": [None, 3]},
    {"karty": [{"rodzaj": "decyzja", "tytul": {"pl": 5}, "pytania": [{"pl": 1, "z": 7}, None], "zdania": [None, {"z": [None]}]}],
     "zlecenia": [None, {"z": "W1", "zasada": []}]}])
def test_smieci_od_modelu_nie_wywracaja_panelu(smiec):
    assert not przyjmij(smiec, [wpis("Zapłacić?")]).karty


def test_odpowiedziane_pytanie_nie_wraca_tylko_dlatego_ze_agent_pyta_znowu():
    w = [wpis("Mail do ALBERT dalej czeka. Wysłać maila do ALBERT?", "b", "jarvo-stevejobs")]
    s = sprawa(karta(pyt("Wysłać dziś maila do ALBERT?", "Send?", z=["a"], odp="nie"), zrodla=["a"]), 4, "zalatwiona")
    [[nr, k]] = przyjmij(odpowiedz("Mail do ALBERT dalej czeka."), w, [s]).karty
    assert (nr, k["zrodla"], red.stan_po_karcie(s, k)) == (4, ["a", "b"], "zalatwiona")


def test_zgoda_dotyczy_dokladnie_tych_warunkow():
    """Nowa kwota, waluta, liczba albo termin to nowa decyzja; brak terminu w powtórzonym pytaniu nią nie jest."""
    zgoda = dict(odp="tak", odp_at=TERAZ - 60)
    baza = pyt("Zasilić portfel agenta 20 USDC?", "Fund the agent wallet with 20 USDC?", termin=TERAZ + 3600, **zgoda)
    s = sprawa(karta(baza, tytul="Portfel agenta", profil="jarvo-hacker"), 4, "zalatwiona")
    for termin, stan in ((None, "zalatwiona"), (TERAZ + 7200, "otwarta")):
        r = red.nowy_wynik()
        red.dodaj_karte(r, karta(pyt(baza["pl"], baza["en"], termin=termin), tytul="Portfel agenta"), None, [s], TERAZ)
        assert red.stan_po_karcie(s, r.karty[0][1]) == stan and bool(r.karty[0][1]["dawne"]) == (stan == "otwarta")
    inne = [(("Zasilić portfel agenta 20 USDC?", "Fund the agent wallet with 20 USDC?"), n) for n in (
        ("Zasilić portfel agenta 200 USDC?", "Fund the agent wallet with 200 USDC?"),
        ("Zasilić portfel agenta 20 USDT?", "Fund the agent wallet with 20 USDT?"),
        ("Zasilić portfel agenta 20 USDC do 17:00?", "Fund the agent wallet with 20 USDC by 5pm?"),
        ("Zasilić portfel agenta 20 USDC?", "Fund the agent wallet with 200 USDC?"))]
    inne.append((("Przelać Annie 20 PLN i Ewie 200 PLN?", "Transfer 20 PLN to Anna and 200 PLN to Ewa?"),
                 ("Przelać Annie 200 PLN i Ewie 20 PLN?", "Transfer 200 PLN to Anna and 20 PLN to Ewa?")))
    for stare, nowe in inne + INNE_LICZBY:
        stara = karta(pyt(*stare, **zgoda))
        k = polacz(karta(pyt(*nowe)), stara)
        assert k["pytania"][0]["odp"] is None and k["dawne"] == stara["pytania"], nowe
    for stare, nowe in TE_SAME_LICZBY:
        k = polacz(karta(pyt(*nowe)), karta(pyt(*stare, **zgoda)))
        assert k["pytania"][0]["odp"] == "tak" and not k["dawne"], nowe
    # bez odpowiedzi zmiana licznika dalej daje jedno pytanie, a nie dwa
    assert len(polacz(karta(pyt("Wysłać 274 zgłoszenia na konkursy?")), karta(pyt("Wysłać 276 zgłoszeń na konkursy?")))["pytania"]) == 1


INNE_LICZBY = [
    (("Wysłać 2 zaproszenia do partnerów?", "Send 2 invitations to the partners?"), ("Wysłać 20 zaproszeń do partnerów?", "Send 20 invitations to the partners?")),
    (("Podnieść limit reklam do 5%?", "Raise the ad limit to 5%?"), ("Podnieść limit reklam do 50%?", "Raise the ad limit to 50%?")),
    (("Podnieść limit reklam do 0,5%?", "Raise the ad limit to 0.5%?"), ("Podnieść limit reklam do 0,7%?", "Raise the ad limit to 0.7%?")),
    (("Kupić 5 sztuk za 50 zł?", "Buy 5 seats for $50?"), ("Kupić 50 sztuk za 50 zł?", "Buy 50 seats for $50?")),
    (("Przydzielić Annie 20, Ewie 200 minut?", "Give Anna 20, Ewa 200 minutes?"), ("Przydzielić Annie 200, Ewie 20 minut?", "Give Anna 200, Ewa 20 minutes?")),
    (("Wysłać 2 zaproszenia do partnerów?", "Send 2 invitations to the partners?"), ("Wysłać 2 zaproszenia do partnerów?", "Send 20 invitations to the partners?")),
]
TE_SAME_LICZBY = [
    (("Wysłać 1 000 zaproszeń partnerom do 24.12?", "Send the partners 1,000 invitations by Dec 24?"), ("Wysłać 1000 zaproszeń partnerom do 24 grudnia?", "Send the partners 1000 invitations by 24 December?")),
    (("Z 5 miejsc zająć 2 na konkursie?", "Take 2 of 5 contest seats?"), ("Z 5 miejsc zająć 2 na konkursie?", "Z 5 miejsc zająć 2 na konkursie?")),
    (("Z 5 miejsc zająć 2 na konkursie?", "Z 5 miejsc zająć 2 na konkursie?"), ("Z 5 miejsc zająć 2 na konkursie?", "Take 2 of 5 contest seats?")),
]


# ------------------------------------------------------------------------------------------------- pytania o pieniądze
def test_otwarte_pytanie_o_pieniadze_nie_ginie_gdy_model_je_pominie():
    """Różnica wobec Native: karta zgubiła pytanie o fakturę, bo model go nie powtórzył albo miała już pięć innych."""
    faktura = pyt("Zapłacić fakturę hostingu 49 zł?", powod="platnosc", z=["a"], od=5.0)
    logo = pyt("Które logo wybrać?", powod="gust")
    stara = karta(faktura, logo)
    k = polacz(karta(pyt("Wysłać ofertę do Piekarni?")), stara, dokladaj=False)
    assert [p["pl"] for p in k["pytania"]] == ["Wysłać ofertę do Piekarni?", faktura["pl"]] and k["pytania"][1]["od"] == 5.0
    pelna = karta(*(pyt(f"{x} wybrać?") for x in ("Kolor", "Termin", "Miasto", "Nazwę", "Zdjęcie")))
    assert faktura["pl"] in [p["pl"] for p in polacz(pelna, stara)["pytania"]]
    # to samo pytanie z nową kwotą albo terminem zastępuje stare, a po odpowiedzi pytanie nie wraca
    for nowe in ("Zapłacić fakturę hostingu 59 zł?", "Zapłacić fakturę hostingu do 28.12?"):
        assert [p["pl"] for p in polacz(karta(pyt(nowe)), karta(faktura), dokladaj=False)["pytania"]] == [nowe]
    zaplacone = karta({**faktura, "odp": "tak", "odp_at": 1.0})
    k = polacz(karta(pyt("Wysłać ofertę do Piekarni?")), zaplacone, dokladaj=False)
    assert len(k["pytania"]) == 1 and k["dawne"][0]["odp"] == "tak"
    minelo = polacz(karta(logo), karta({**faktura, "termin": TERAZ - 60}), dokladaj=False)
    assert len(minelo["pytania"]) == 1 and minelo["dawne"][0]["pl"] == faktura["pl"]


PIENIADZE = [
    "Czy mam opłacić wpisowe 50 dolarów?", "Czy dopłacić do planu Pro?", "Czy wykupić abonament za 20 dolarów?",
    "Czy wejść do konkursu za $50?", "Czy pokryć opłatę startową?",
    "Czy dokupić drugi serwer na przyszły miesiąc?", "Czy zamówić 500 ulotek w drukarni na jutro?",
    "Czy odnowić plan Pro na kolejny rok?", "Czy przedłużyć licencję programu księgowego?",
    "Czy zarezerwować stoisko na targach w marcu?", "Czy wziąć domenę jarvo.app na dwa lata?",
    "Czy bierzemy większą maszynę?", "Czy uruchomić reklamy na Facebooku?", "Czy wysłać zamówienie do drukarni?",
    "Should we order 500 flyers for tomorrow?", "Should we renew the Pro plan for another year?",
    "Can I get a second server for next month?", "Should I send the payment to the printer?",
]
JEGO = [
    ("platnosc", "Czy mam wpłacić 20 USDC na portfel do OOBE?", True),
    ("reka", "Czy podłączysz telefon third do ładowarki?", True),
    ("dane", "Podaj miasto i adres LinkedIn do formularzy.", True),
    ("cel", "Czy startujemy z biznesem Jarodev?", True),
    ("cel", "Czy Jarodev ma ruszyć jako osobny biznes?", True),
    ("cel", "Czy Translator ma wysłać pierwsze próbki do YouTuberów?", True),
    ("cel", "Czy budujemy agenta na Terminal 3?", False),
    ("cel", "Czy Hacker ma zacząć budować projekt na Codegeist?", False),
    ("cel", "Czy przy ofertach z Recruitee mam najpierw szukać maila?", False),
    ("cel", "Czy zatwierdzasz wymóg dowodu w raportach agentów?", False),
    ("reka", "Czy wysłać szkic maila do ALBERT?", False),
    ("nieodwracalne", "Czy wysłać wiadomość na recruiting@albert.com?", False),
    ("gust", "Czy z konta X yero mam opublikować post?", False), ("cel", "Czy odpuścić Dis-Chem?", False),
    ("cel", "Czy wpisywać narodowość polską i brak wizy?", True),
    ("reka", "Czy potwierdzisz wysłanie aplikacji do GitLab na telefonie first?", False),
    ("reka", "Czy podasz kod SMS, który przyszedł na Twój numer?", True),
    ("dane", "Czy steveJOBS może zakładać konta bez potwierdzania maila?", False),
    ("dane", "Ile masz lat doświadczenia?", True),
    ("nieodwracalne", "Czy mam złożyć wniosek do rzecznika konsumentów?", True),
    ("nieodwracalne", "Czy wgrać sekcję z wynikami na enigmalabz.com?", True),
    ("nieodwracalne", "Czy wysłać aplikację do GDI?", False), ("zapis", "Czy zapisać nas na Sarvam?", False),
]


def test_pieniadze_zawsze_rozstrzyga_wlasciciel():
    for tresc in PIENIADZE:
        assert red.nalezy_do_niego("platnosc", tresc), tresc
        w = [wpis(tresc)]
        o = osad({"pytania": [{"p": "P2", "werdykt": "agent", "z": ["Z1"]}]}, tresc, powod="dane", tekst=tresc)
        assert (len(o["karta"]["pytania"]), o["zlecenia"]) == (2, []), tresc
        r = przyjmij({"karty": [], "zlecenia": [{"pytanie": tresc, "z": ["W1"], "zasada": "Z1"}]}, w, zasady=TLO["zasady"])
        assert not r.zlecenia, tresc
    for powod, tresc, jego in JEGO:
        assert red.nalezy_do_niego(powod, tresc) == jego, tresc
    w = [wpis("4. OOBE (do 24.12): fundujemy portfel agenta Steve Capital min. 20 USDC czy odpuszczamy?\n5. Terminal 3: budujemy?")]
    r = red.nowy_wynik()
    assert len(red.nie_do_pominiecia(r, [], w)) == len(red.nie_do_pominiecia(r, [], [wpis("Should we fund the wallet with 20 USDC?")])) == 1
    r.karty = [[None, karta(tytul="Czy wpłacisz 20 USDC na portfel agenta Steve Capital do OOBE?")]]
    assert not red.nie_do_pominiecia(r, [], w)
    assert len(red.nie_do_pominiecia(r, [], [wpis("Czas na leki", przypomnienie=True)])) == 1


def test_agent_dostaje_tylko_wlasne_pytanie_bez_wlasciciela():
    tresc = "Do Ciebie:\n1. Zapisać nas na Sarvam przez przeglądarkę?\n2. Założyć konto Pi z weryfikacją tożsamości?"

    def wolno(pytanie):
        return red.zlecenie_dozwolone({"profil": "jarvo-hacker", "pytanie": pytanie, "zrodla": ["a"], "zasada": 1, "slowa": None},
                                      {"a": tresc})
    assert wolno("Czy zapisać nas na Sarvam?")
    for zle in ("Hacker ma zapisać nas na Sarvam.", "Czy zakładać konta na każdej platformie konkursów?",
                "Czy założyć konto Pi z weryfikacją tożsamości?"):
        assert not wolno(zle), zle


# ------------------------------------------------------------------------------------------------- co odpuścił
NIE_ODPUSCIL = [
    "Drop the logo into the OOBE form and send it", "We're not going to miss OOBE, fund the wallet",
    "Cancel my meeting, OOBE comes first", "Cancel the OOBE call", "OOBE, cancel our call", "Skip the OOBE KYC",
    "Cancel the OOBE Zoom", "cancel the OOBE VPS", "OOBE results postponed", "We're off to OOBE",
    "Cancel OOBE. Fund the wallet?", "Wyniki OOBE odłożone",
    "Chcę, żebyś policzył koszt każdej z opcji, zanim cokolwiek ruszysz, bo nie wiem jeszcze, którą wybrać:\n1. Odpuszczamy OOBE.\n2. Zasilamy portfel kwotą 20 USD.",
    "Jeśli do piątku nie odpiszą na naszą wiadomość w sprawie zasad konkursu i terminu wypłaty nagrody, to:\nodpuszczamy OOBE",
    "Przeczytaj, co wczoraj napisał mi agent w sprawie konkursu, bo nie jestem pewien, czy ma rację w tej sprawie:\nOdpuszczamy OOBE.\nMoim zdaniem to błąd.",
    "Długo się nad tym zastanawiałem i liczyłem koszty wejścia razem z czasem całej floty na przygotowanie. Odpuszczamy OOBE. Albo nie, jednak zasil portfel.",
    "Skip OOBE_KYC", "Odpuść rozmowę z OOBE", "Odpuszczamy OOBE KYC", "odpuszczamy spotkanie OOBE",
    "Odpuszczamy OOBE. Zasil portfel?", "Skip the OOBE wallet", "Skip OOBE 2", "cancel the OOBE-call",
    "Cancel OOBE - call them first", "skip oobe.pdf", "Postpone the OOBE submission", "OOBE is cancelled",
    "OOBE is postponed", "Skip OOBE if they ask for money", "were not doing OOBE", "forget OOBE rules",
    "Cancel OOBE @call", "OOBE wstrzymane", "Odpuszczamy portfel OOBE", "Odpuszczamy OOBE do piątku",
    "Odpuszczamy logo na OOBE", "Nie robimy OOBE bez logo", "OOBE odpuszczamy dopiero po wyniku",
    "Olej OOBE i wyślij Fireworks", "Skip OOBE because it is too expensive", "Skip OOBE and Fireworks",
    "odpuszczamy OOBE bo za drogo", "Dwie sprawy: OOBE i Fireworks. Takie sprawy odpuszczamy, ale OOBE robimy",
    "Dwie sprawy z briefu: OOBE i Fireworks. Takie sprawy odpuszczamy, ale portfel zasil",
    "Two things from the brief: OOBE and Fireworks. Drop both intros and send it",
    "Dobra robota dziś, wszystko działa, raporty czytam rano i wieczorem, tak trzymaj dalej, jest coraz lepiej. Odpuszczamy OOBE. Portfel OOBE zasil jutro.",
    "Drop it into the OOBE folder", "Drop that to OOBE", "Drop OOBE off at the bank",
    "drop everything and finish OOBE", "Forget the meeting, do OOBE", "forget the cost and fund OOBE",
    "Send the form and forget about OOBE", "Skip the intro and send the OOBE application", "skip to OOBE",
    "Skip it and do OOBE", "Skip it and call OOBE", "call OOBE, never mind the hour", "skip it and start OOBE",
    "Let's not waste time, submit OOBE", "let's not lose OOBE", "Let's not forget OOBE",
    "We're not doing enough for OOBE", "We are not entering without a wallet, fund OOBE",
    "I'm not interested in excuses, submit OOBE", "Not interested in the refund, OOBE goes first",
    "Never mind the price, fund OOBE", "Never mind, OOBE is on", "Cancel the PDF for OOBE and send the new one",
    "Cancel it for OOBE", "Cancel OOBE and resubmit it", "Cancel OOBE. Fund the wallet.",
    "cancel the old OOBE subscription and buy the new one", "Call off the meeting, OOBE first",
    "Turn notifications off, finish OOBE", "I'm giving up my evening for OOBE", "Don't give up on OOBE",
    "Not worth waiting, submit OOBE", "The music is on hold, pay for OOBE", "OOBE isn't on hold",
    "OOBE is no longer on hold", "Postpone the call, OOBE has a deadline", "Postpone OOBE until we have the logo",
    "Submit and skip the OOBE intro", "CANCEL THE MEETING AND FUND OOBE", "should we skip OOBE",
    "is OOBE cancelled", "Drop us a line about OOBE", "OOBE: skip the logo and send it",
    "Cancel the OOBE invoice, pay by card", "we're going ahead with OOBE, skip the call",
    "Jebać koszty, fundujemy OOBE", "Jebać to spotkanie, OOBE ma pierwszeństwo", "Odpuść spotkanie, zrób OOBE",
    "odpuść wstęp i wyślij OOBE", "Olej formularz, wyślij OOBE mailem",
    "Daruj sobie wstęp i wyślij zgłoszenie do OOBE", "Nie robimy przerwy, kończymy OOBE",
    "Mam odłożone pieniądze na OOBE", "Wstrzymane płatności puść dla OOBE", "Dajmy spokój z testem, wyślij OOBE",
    "mam w dupie koszty, rób OOBE", "Rezygnuję z logo w OOBE", "OOBE odłożone do jutra",
    "Nie wchodzimy w szczegóły, wyślij OOBE", "Odpuszczamy Fireworks, OOBE robimy",
    "Odpuszczamy Fireworks i robimy OOBE", "Odpuszczamy OOBE, nie zapomnij wysłać loga",
    "OOBE odpuszczamy, ale portfel zasil", "Takie sprawy odpuszczamy, OOBE robimy",
    "OOBE robimy, a takie sprawy odpuszczamy", "czy odpuszczamy OOBE",
    "Długa wiadomość o wszystkim, co dziś zrobiłeś, i o tym, co jeszcze przed nami w tym tygodniu. Odpuszczamy OOBE? Nie wiem, daj znać.",
]
ODPUSCIL = [
    "drop OOBE", "Drop the whole OOBE thing.", "OOBE: drop it", "forget about OOBE", "Skip OOBE for now",
    "let's not enter OOBE", "We're not going for OOBE", "we are not going ahead with OOBE",
    "I'm not interested in OOBE", "OOBE is not worth it", "OOBE is on hold", "Call off OOBE", "call OOBE off",
    "put OOBE on hold", "postpone OOBE, no time", "giving up on OOBE", "Yes, cancel OOBE!",
    "Two things from the brief: OOBE and Fireworks. Drop both for now.", "odpuszczamy OOBE",
    "OOBE na razie odpuszczamy", "OOBE, jebać to", "OOBE. Jebać to.", "jebać OOBE", "olewamy OOBE",
    "nie wchodzimy w OOBE", "nie bierzemy udziału w OOBE", "wyjebane na OOBE", "daruj sobie OOBE",
    "dajmy spokój z OOBE", "Rezygnujemy z konkursu OOBE", "odpuszczamy OOBE, szkoda czasu",
    "[Operator] OOBE odłożone do jego słowa.",
    "Dwie sprawy z briefu: OOBE i Fireworks. Na razie takie sprawy odpuszczamy.",
    "Dobra robota dziś, wszystko działa, raporty czytam rano i wieczorem, tak trzymaj dalej, jest coraz lepiej. Odpuszczamy OOBE. Resztę omówimy jutro.",
]
O_SPRAWIE = [
    ("Czy fundujemy portfel w OOBE?", "Nie odpuszczamy OOBE, fundujemy portfel.", False),
    ("Czy zgłosić projekt do Fireworks?", "nie rezygnujemy z Fireworks, dokoncz zgloszenie", False),
    ("Czy opłacić serwer Jarodev za 40 zł?", "Jarodev nie jest wstrzymany, robimy dalej", False),
    ("Czy odnowić domenę piekarnia-tomka.pl?", "nie odpuszczaj piekarnia-tomka.pl, odnawiamy", False),
    ("Czy fundujemy portfel w OOBE?", "Nigdy nie mówiłem, żeby olać OOBE", False),
    ("Czy zgłosić projekt do Fireworks?", "don't skip Fireworks", False),
    ("Czy zgłosić projekt do Fireworks?", "Don’t forget Fireworks", False),
    ("Czy zgłosić projekt do Fireworks?", "I never said to drop it, Fireworks is on", False),
    ("Czy fundujemy portfel w OOBE?", "odpuszczamy OOBE", True),
    ("Czy fundujemy portfel w OOBE?", "OOBE nie robimy", True),
    ("Czy fundujemy portfel w OOBE?", "nie chce mi się, odpuszczamy OOBE", True),
    ("Czy fundujemy portfel w OOBE?", "rezygnuję z OOBE, nie chcę tego", True),
    ("Czy zgłosić projekt do Fireworks?", "skip Fireworks, not worth it", True),
    ("Zgłoszenie do OOBE contest", "let's not do the OOBE contest", True),
    ("Zgłoszenie do OOBE contest", "We’re not doing OOBE.", True),
    ("Zgłoszenie do OOBE contest", "OOBE is off, never mind", True),
    ("Zgłoszenie do OOBE contest", "cancel the OOBE thing", True),
    ("Zgłoszenie do OOBE contest", "go for OOBE", False),
]
PO_IMIENIU = [
    ("HAŁAS odmawia zwrotu 99,54 zł", "Dobra jebac ten halas juz ich w dupe", True),
    ("Start Jarodeva i Translatora", "start Jarodeva: narazie takie sprawy odpuszczamy", True),
    ("Wyniki na enigmalabz.com czekają", "wyniki na enigmalabz.com: narazie odpuszczamy", True),
    ("Portfel do OOBE", "Dobra jebac ten halas", False), ("HAŁAS odmawia zwrotu", "co tam z tym halasem?", False),
]


def test_rezygnacja_zamyka_sprawe_a_polecenie_przy_niej_nie():
    pytanie = "Czy fundujemy portfel w OOBE?"
    for slowa in NIE_ODPUSCIL:
        assert not red.odpuszczone(pytanie, [dopisek(slowa)]), slowa
    for slowa in ODPUSCIL:
        assert red.odpuszczone(pytanie, [dopisek(slowa)]), slowa
    for tresc, slowa, tak in O_SPRAWIE:
        assert red.odpuszczone(tresc, [dopisek(slowa)]) == tak, slowa
    for tytul, slowa, tak in PO_IMIENIU:
        assert (red.bez_odpuszczonych(karta(pyt(""), tytul=tytul), [dopisek(slowa)], []) is None) == tak, slowa


def test_odpuszczony_temat_schodzi_z_karty_o_kilku_a_podany_fakt_idzie_do_agenta():
    k = karta(pyt("Czy przejdziesz test na stronie Fireworks?"), pyt("Czy podasz, jakie masz wykształcenie?"),
              tytul="Konkursy Fireworks i Higgsfield", zdania=["Film na Higgsfield jest gotowy.", "Formularz Fireworks czeka."])
    dopiski = [dopisek("[Operator] Konkurs Higgsfield jest odłożony do jego słowa."),
               dopisek("Mam 23 lata bez studiow idealny angielski")]
    dopiski = red.pasujace_dopiski(dopiski, [], [sprawa(k)])
    z, = red.znane_fakty(k, dopiski)
    assert dopiski[z["slowa"] - 1]["tekst"] == "bez studiow"
    k = red.bez_odpuszczonych(k, dopiski, [])
    assert [p["pl"] for p in k["pytania"]] == ["Czy przejdziesz test na stronie Fireworks?"] and len(k["zdania"]) == 1


def test_podany_fakt_po_angielsku_odpowiada_tylko_na_swoje_pytanie():
    k = karta(pyt("Czy podasz, jakie masz wykształcenie?"), pyt("W jakim mieście mieszkasz?"))
    d = [dopisek("I have no degree")]
    assert len(red.znane_fakty(k, d)) == 1 and [x["pl"] for x in red.bez_odpuszczonych(k, d, [])["pytania"]] == ["W jakim mieście mieszkasz?"]
    for slowa in ("I'm 23 years old, no degree, fluent English", "i graduated in 2019 and i live in London"):
        dopiski = red.pasujace_dopiski([dopisek(slowa)], [], [sprawa(k)])
        assert red.znane_fakty(k, dopiski), slowa


@pytest.mark.parametrize("q", ["Podaj swoje miasto.", "W jakim mieście mieszkasz?", "What is your city?"])
def test_wlasciwy_fakt_zamyka_tylko_swoje_pytanie(q):
    d = [dopisek("Mam 23 lata, bez studiów", TERAZ - DZIEN), dopisek("Mieszkam w Warszawie")]
    k = karta(pyt(q), pyt("Jaki masz numer NIP?"), pyt("Should I publish in English?"), pyt("What is your degree?", odp="no"))
    assert [z["slowa"] for z in red.znane_fakty(k, d)] == [2]
    assert red.bez_odpuszczonych(k, d, [])["pytania"] == k["pytania"][1:]
    assert not red.znane_fakty(karta(*k["pytania"][1:]), [*d, dopisek("Fluent English"), dopisek("I have no degree")])
    for inne in ("Podaj swoje miasto i NIP.", "What is your city and phone number?"):
        assert red.bez_odpuszczonych(karta(pyt(inne)), d, [])["pytania"] == [pyt(inne)]


@pytest.mark.parametrize("pytanie, fakt", [
    ("How old are you?", "Mam 23 lata"), ("Ile masz lat doświadczenia?", "I have 5 years of experience"),
    ("Jakie masz obywatelstwo?", "I am a citizen of Poland"),
    ("What is your LinkedIn?", "https://linkedin.com/in/example"),
])
def test_agent_dostaje_tylko_zadana_dana(pytanie, fakt):
    k = karta(pyt(pytanie), pyt("Should I publish your degree?"), profil="jarvo-web")
    d = [dopisek("I have no degree"), dopisek("I live in London"), dopisek(fakt)]
    assert [z["slowa"] for z in red.znane_fakty(k, d)] == [3]
    assert red.bez_odpuszczonych(k, d, [])["pytania"] == k["pytania"][1:]


def test_kolejne_fakty_i_korekta_nie_sa_duplikatami_w_kolejce_agenta():
    k = karta(pyt("What is your degree?"), pyt("Where do you live?"), pyt("Jaki jest poziom twojego angielskiego?"),
              profil="jarvo-web")
    d = red.pasujace_dopiski([dopisek("I have no degree. I live in London.", TERAZ - DZIEN),
                              dopisek("Mieszkam w Gdańsku"), dopisek("My English is fluent")], [], [sprawa(k)])
    zlecenia = red.znane_fakty(k, d)
    zapisane = ["Fakty o właścicielu, które podał 2026-12-22"]
    cytaty = []
    for z in zlecenia + red.znane_fakty(k, d):
        if not wyn.juz_zlecone(z["pytanie"], zapisane, z["profil"], IMIONA):
            zapisane.append(z["pytanie"])
            cytaty.append(d[z["slowa"] - 1]["tekst"])
    assert cytaty == ["I have no degree", "I live in London", "Mieszkam w Gdańsku", "My English is fluent"]
    assert red.bez_odpuszczonych(k, d, []) is None


@pytest.mark.parametrize("zrodlo", ["W1", "J1"])
@pytest.mark.parametrize("powod", ["zalatwione", "odlozone"])
def test_zamkniecie_jednego_punktu_nie_chowa_innych_pytan(zrodlo, powod):
    s = sprawa(karta(pyt("Czy wysłać ofertę Piekarni?"), pyt("Czy odnowić hosting?", powod="platnosc"),
                      profil="jarvo-web", tytul="Oferta Piekarni"))
    o = {"karty": [], "zamknij": [{"sprawa": 1, "powod": powod, "z": [zrodlo]}]}
    r = przyjmij(o, [wpis("Oferta Piekarni wysłana.", profil="jarvo-web")], [s], [dopisek("Ofertę Piekarni odpuszczamy.")])
    assert not r.zamkniete


@pytest.mark.parametrize("tekst", ["Piekarnia: kupić serwer za 49 PLN?", "Piekarnia: buy a server for 49 PLN?"])
def test_raport_nie_zamyka_sprawy_do_ktorej_wlasnie_dodal_pytanie(tekst):
    s = sprawa(karta(rodzaj="zepsute", profil="jarvo-web", tytul="Piekarnia"))
    k = {"sprawa": 1, "rodzaj": "decyzja", "tytul": t("Piekarnia"),
         "pytania": [{**t(tekst), "z": ["W1"], "powod": "platnosc"}]}
    r = przyjmij({"karty": [k], "zamknij": [{"sprawa": 1, "powod": "zalatwione", "z": ["W1"]}]},
                 [wpis(tekst, profil="jarvo-web")], [s])
    assert [(nr, p["pl"]) for nr, c in r.karty for p in red.otwarte(c, TERAZ)] == [(1, tekst)]
    assert not r.zamkniete


def test_raport_zamyka_tylko_swoja_sprawe_bez_pytan():
    s = sprawa(karta(rodzaj="zepsute", profil="jarvo-web", tytul="Katalog Piekarni"))
    o = {"karty": [], "zamknij": [{"sprawa": 1, "powod": "zalatwione", "z": ["W1"]}]}
    for profil, tekst, wynik in [("jarvo-web", "Katalog Piekarni działa.", [(1, "zalatwiona")]),
                                 ("jarvo-ads", "Katalog Piekarni działa.", []), ("jarvo-web", "Newsletter działa.", [])]:
        assert przyjmij(o, [wpis(tekst, profil=profil)], [s]).zamkniete == wynik


def test_zamyka_tylko_slowo_wlasciciela_o_tej_sprawie():
    s = sprawa(karta(tytul="Konkurs OOBE: potrzebny portfel"), 3)
    d = [dopisek("oobe zrobimy w styczniu"), dopisek("Narazie takie sprawy odpuszczamy totalne")]
    for zrodlo, wynik in (("J1", [(3, "odlozona")]), ("J2", []), ("J3", []), ("K1", [])):
        r = przyjmij({"karty": [], "zamknij": [{"sprawa": 3, "powod": "odlozone", "z": [zrodlo]}]}, [], [s], d)
        assert r.zamkniete == wynik, zrodlo


# ------------------------------------------------------------------------------------------------- terminy
PO_TERMINIE = [
    "submisja 24.12 23:59", "dziś do 18:00", "do północy", "do końca dnia",
    "do 24 grudnia 16:59", "do 24.12", "termin 2026-12-24 23:59", "krok 24.12 17:00, submisja 24.12 23:59",
    "deadline Dec 24, 11:59 PM", "due by 5pm", "submission closes at 11:59 pm", "until 24 December", "by midnight",
    "zgłoszenie z 20 grudnia, dziś do 18:00",
]
JESZCZE_TRWA = [
    "submisja 28.12 23:59", "do jutra 23:59", "krok 24.12 17:00, submisja 27.12 23:59", "do piątku 16:00",
    "until Friday 4pm", "due tomorrow by 11:59 PM", "cena 24.12 USD",
    "do 18:00, 29 grudnia", "do 18:00 29.12", "by 5pm, Dec 29", "29 grudnia (do 18:00)",
    "do końca dnia 29 grudnia", "do wt 18:00", "do 18:00 w pt.", "zamykamy śr 18:00", "by Mon 5pm",
    "due Tue 11:59 PM", "until Thurs 4pm",
]


@pytest.mark.parametrize("termin, koniec_utc", [
    ("submisja 23:59 CET", "2026-12-24 22:59"),
    ("submission by 5pm PT", "2026-12-25 01:00"),
    ("submission by 11:59 PM PST", "2026-12-25 07:59"),
])
def test_pytanie_znika_po_terminie_w_podanej_strefie(termin, koniec_utc):
    w = wpis("", ts=dt.datetime(2026, 12, 24, 8, 47).timestamp())
    pytanie = f"OOBE ({termin}): fundujemy portfel agenta Steve Capital czy odpuszczamy?"
    koniec = dt.datetime.fromisoformat(koniec_utc).replace(tzinfo=dt.timezone.utc).timestamp()
    assert red.moze_wazne(w, [pytanie], [], [], [], koniec)
    assert not red.moze_wazne(w, [pytanie], [], [], [], koniec + 1)


def test_pytanie_z_minionym_terminem_schodzi_a_z_przyszlym_zostaje():
    dzis, jutro = dt.datetime(2026, 12, 24, 9).timestamp(), dt.datetime(2026, 12, 25, 8, 30).timestamp()

    def widac(termin, teraz):
        x = f"OOBE ({termin}): fundujemy portfel agenta Steve Capital czy odpuszczamy?"
        return bool(red.moze_wazne(wpis("", ts=dt.datetime(2026, 12, 24, 8, 47).timestamp()), [x], [], [], [], teraz))
    for termin in PO_TERMINIE:
        assert widac(termin, dzis) and not widac(termin, jutro), termin
    for termin in JESZCZE_TRWA:
        assert widac(termin, jutro), termin


def test_zdanie_z_terminem_znika_po_nim_a_data_zdarzenia_zostaje():
    for tekst, minal in (("Zgłoszenie do OpenClaw przyjmują do 24 grudnia 00:59.", True), ("Termin mija 13 grudnia.", True),
                         ("Zgłoszenie do OOBE przyjmują do 24 grudnia 23:59.", False),
                         ("Termin mija 13 grudnia, a drugi 2 stycznia.", False), ("Na konto wpłynęło 150 USD 22 grudnia.", False)):
        assert red.po_terminie(tekst, TERAZ) == minal, tekst
    k = karta(pyt("Czy przejdziesz test na stronie Fireworks?", termin=TERAZ - 60), pyt("Czy mam wpłacić 20 USDC do OOBE?"),
              tytul="Konkursy Hackera", zdania=["Pula w konkursie Fireworks to 100 000 USD.", "Konkurs OOBE wymaga portfela."])
    k = red.aktualna(k, TERAZ)
    assert [p["pl"] for p in k["pytania"]] == ["Czy mam wpłacić 20 USDC do OOBE?"]
    assert [z["pl"] for z in k["zdania"]] == ["Konkurs OOBE wymaga portfela."]
    assert red.aktualna(karta(pyt("Kupić?", termin=TERAZ - 60)), TERAZ) is None


def test_termin_na_przelomie_roku_ma_wlasciwy_rok():
    grudzien, styczen = dt.datetime(2026, 12, 28, 9).timestamp(), dt.datetime(2027, 1, 2, 9).timestamp()

    def termin(data):
        return red.termin_ze_zrodla("Czy złożyć wniosek o zwrot w sprawie HAŁAS?",
                                    red.z_data(grudzien, f"Reklamacja HAŁAS: odmowa zwrotu {data}, złożyć wniosek?"))
    assert termin("05.01 16:00") == dt.datetime(2027, 1, 5, 16).timestamp()
    assert termin("05.01.2026 10:00") is None and termin("15.07.2027 16:00") == dt.datetime(2027, 7, 15, 16).timestamp()
    assert red.po_terminie("Zgłoszenie do 30 grudnia 16:00.", styczen) and not red.po_terminie("Zgłoszenie do 5 stycznia.", grudzien)


# ------------------------------------------------------------------------------------------------- miejsce na liście
def test_miejsce_kolejnosc_i_limit_listy():
    m = lambda k, **p: red.miejsce(sprawa(k, **p), TERAZ)      # noqa: E731
    assert m(karta(pyt("Kupić?", termin=TERAZ + 60))) == "wierzch" and m(karta(pyt("Kupić?", termin=TERAZ - 60))) == "historia"
    assert m(karta(pyt("Kupić?", termin=TERAZ - 60), pyt("Wysłać?"))) == "wierzch"
    assert m(karta(pyt("Kupić?")), od=TERAZ - 6 * DZIEN) == "dawno"
    assert m(karta(pyt("Kupić?", termin=TERAZ + 3600)), od=TERAZ - 6 * DZIEN) == "wierzch"
    assert m(karta(pyt("Kupić?")), stan="odlozona") == "odlozone"
    assert m(karta(pyt("Kupić?")), stan="odlozona", odlozona_do=TERAZ - 1) == "wierzch"
    assert m(karta(rodzaj="gotowe")) == "wierzch" and m(karta(rodzaj="gotowe"), zmieniona=TERAZ - 2 * DZIEN) == "historia"
    praca = [{"klucz": "k", "at": TERAZ - 60}]
    odpowiedziana = karta(pyt("Kupić?", odp="tak"), praca=praca)
    assert m(odpowiedziana, stan="zalatwiona") == "w_toku" and m({**odpowiedziana, "odebrana": True}, stan="zalatwiona") == "historia"
    # decyzja przed awarią i wynikiem, także gdy wyniki są nowsze i nie wszystko się mieści
    sprawy = [sprawa(karta(*([pyt("Kupić?")] if r == "decyzja" else []), rodzaj=r), i, zmieniona=TERAZ - 60 + i)
              for i, r in enumerate(["decyzja", "gotowe", "wiedz", "zepsute", *["gotowe"] * 4])]
    lista, reszta = red.nadmiar(red.kolejnosc(sprawy, TERAZ), TERAZ)
    assert [s["id"] for s in lista] == [0, 3, 2, 7, 6, 5, 4] and [s["id"] for s in reszta] == [1]
    sprawy = [sprawa(karta(pyt("Kupić?", termin=TERAZ + 3600 if i == 0 else None)), i, zmieniona=TERAZ - 1000 + i) for i in range(9)]
    assert [s["id"] for s in red.nadmiar(sprawy, TERAZ)[1]] == [1, 2]      # 0 jest najstarsza, ale ma termin za godzinę


# ------------------------------------------------------------------------------------------------- wynik zlecenia
IMIONA = wyn.imiona_agentow(["Jarvo", "jarvo-hacker", "steveJOBS", "TRADER", "Translator", "Próba silników"])
TS = 1_798_263_860.0                    # 26.12.2026 06:44 w Warszawie


def los(wynik, nr=1, jedyne=True, pytanie="Czy iść?", agent="jarvo-hacker", ts=TS):
    return wyn.los_zlecenia(wynik, nr, jedyne, pytanie, agent, IMIONA, ts)


def kiedy(x):
    return x and dt.datetime.fromtimestamp(x).strftime("%d.%m.%Y %H:%M")


def test_linia_wyniku_agenta_po_polsku_i_angielsku():
    pl = ("Formularz zatrzymała reCAPTCHA.\n\nWYNIK 1: zrobione\n**WYNIK 2: nie udało się | logowanie odrzuca hasło | "
          "2027-01-04 18:00**\nWYNIK 3: czeka na właściciela | kliknij obrazki\nWYNIK 4: w toku | pół | 30.12")
    en = ("All handled.\n\nRESULT 1: done\n**RESULT 2: failed | the login rejects the password | 2027-01-04 18:00**\n"
          "RESULT 3: waiting for owner | click the images\nRESULT 4: in progress | half is built | 30.12")
    for w, powod in ((pl, "logowanie odrzuca hasło"), (en, "the login rejects the password")):
        stany = [los(w, n, False) for n in (1, 2, 3, 4)]
        assert [x["stan"] for x in stany] == ["zamkniete", "nie_wyszlo", "wlasciciel", "robi_dalej"]
        assert (stany[1]["co"], kiedy(stany[1]["termin"]), kiedy(stany[3]["termin"])) == ([powod], "04.01.2027 18:00", "30.12.2026 23:59")
        assert not any(x in wyn.bez_linii_wyniku(w) for x in ("WYNIK", "RESULT"))
    assert los("Gotowe.\nWYNIK: odpuszczone")["stan"] == "zamkniete"
    zdanie = "Zrobiłem szkic.\nWynik: formularz nie przeszedł, wymaga Twojego kliknięcia."
    assert wyn.bez_linii_wyniku(zdanie + "\nWYNIK 1: w toku") == zdanie and los(zdanie)["stan"] == "wlasciciel"


ZAPRZECZONE = [
    ("nie zrobione | brak konta", "nie_wyszlo"), ("niezrobione", "nie_wyszlo"), ("not done", "nie_wyszlo"),
    ("zrobione częściowo", "robi_dalej"), ("partially done", "robi_dalej"),
    ("zrobione, ale formularz nie został wysłany", "nie_wyszlo"),
    ("czeka na właściciela: kliknij obrazki", "wlasciciel"), ("Zrobione.", "zamkniete"),
]


def test_skonczona_tura_to_nie_zalatwiona_sprawa():
    for linia, stan in ZAPRZECZONE:
        assert los(f"Tyle na dziś.\n\nWYNIK 1: zrobione\nWYNIK 2: {linia}", 2, False)["stan"] == stan, linia
    for w in ("Dobra.", "Nie zrobiłem tego.", "Nie wysłałem listu.", "It is not done."):
        assert los(w)["stan"] == "bez_wyniku", w
    w = ("AI4Life: wypełniłem cały formularz Round 1, ale wysłanie zatrzymała obrazkowa reCAPTCHA.\n\n"
         "Wpis w bazie ma powód, termin 27.12 23:59 SGT = 17:59 CET, zostało ~40 h.\n\n"
         "Jutro mogę ponowić „Prześlij”, a jeśli dalej będzie obrazkowa: to jedyny krok, który wymaga Twojego kliknięcia.")
    x = los(w, pytanie="Czy Hacker ma wypełnić ręcznie 7 pytań planu AI4Life do 27 grudnia 17:59?")
    # 23:59 w Singapurze to 15:59 UTC, godzinę wcześniej, niż policzył agent
    assert (x["stan"], x["termin"]) == ("wlasciciel", 1_798_387_140.0) and "reCAPTCHA" in x["co"][0]
    k = wyn.karta_z_wyniku(wpis("1. AI4Life: wypełnisz (https://forms.gle/abc)?", "w"), w, x, "Czy zrobić AI4Life?",
                           "jarvo-hacker", [], TS)
    assert (k["rodzaj"], k["tytul"]["pl"], k["tytul"]["en"]) == ("decyzja", "AI4Life: jeszcze nieskończone", "AI4Life: not finished yet")
    assert (k["pytania"][0]["powod"], k["pytania"][0]["termin"], k["link"]) == ("reka", x["termin"], "https://forms.gle/abc")
    w = "FrontierOR: Turnstile nie przechodzi, spróbuję z telefonu. Rejestracja do 29.12 23:59."
    k = wyn.karta_z_wyniku(None, w, los(w, pytanie="Czy zapisać się na FrontierOR?"), "Czy zapisać się na FrontierOR?",
                           "jarvo-hacker", [], TS)
    assert (k["rodzaj"], k["pytania"], k["zrodla"], k["zdania"][1]["pl"]) == ("zepsute", [], [], "Termin: do 29.12 23:59.")


INNE_SPRAWY = [
    ("Czy Hacker ma zarejestrować się w FrontierOR Challenge?", "Czy Hacker ma odpuścić Sarvam Challenge?"),
    ("Should Hacker register for FrontierOR by December 29?", "Should Hacker drop Terminal 3 by December 27?"),
    ("Czy zgłosić FrontierOR przez GitHub?", "Czy wysłać Sarvam przez GitHub?"),
    ("Should we enter AlphaTeam Berlin?", "Should we enter BetaTeam Berlin?"),
    ("Czy wejść w AlphaTeam Winter?", "Czy wejść w Zoo Winter?"),
    ("Should we register by December 29?", "Should we register by December 27?"),
]
STREFY = [
    ("Sprawdziłem o 08:15 CET; rejestracja do 29.12 23:59 EST.", 1798606740.0),
    ("Checked at 08:15 CET; registration closes Dec 29, 11:59 PM EST.", 1798606740.0),
    ("Stan z 26.12 08:15 CET: oddanie do 27.12 23:59 SGT.", 1798387140.0),
    ("As of Dec 26, 08:15 CET: submit by Dec 27, 11:59 PM SGT.", 1798387140.0),
    ("Do 29.12 23:59 EST lub do 27.12 23:59 SGT = 17:59 CET.", 1798387140.0),
    ("Submit by Dec 27, 11:59 PM SGT; results Dec 29, 11:59 PM EST.", 1798387140.0),
    ("Sprawdziłem 26.12 08:15 UTC = 09:15 CET; rejestracja do 29.12 23:59 EST.", 1798606740.0),
    ("Sprawdziłem 26.12 08:15 UTC = 09:15 CET, rejestracja do 29.12 23:59 EST.", 1798606740.0),
    ("Checked Dec 26, 08:15 UTC = 09:15 CET. Submit by Dec 29, 11:59 PM PT.", 1798617540.0),
]


@pytest.mark.parametrize("data, utc", [
    ("2026-03-08 01:30 PT", "2026-03-08 09:30"),
    ("2026-03-08 03:30 PT", "2026-03-08 10:30"),
    ("2026-07-01 23:59 ET", "2026-07-02 03:59"),
    ("2026-07-01 23:59 MST", "2026-07-02 06:59"),
    ("2026-07-01 01:00 IST", "2026-06-30 19:30"),
    ("2026-07-01 01:00 JST", "2026-06-30 16:00"),
    ("2026-03-29 01:30 CET", "2026-03-29 00:30"),
    ("2026-10-25 01:30 CEST", "2026-10-24 23:30"),
])
@pytest.mark.parametrize("bez_bazy", [False, True])
def test_strefa_w_dniu_terminu(data, utc, bez_bazy, monkeypatch):
    if bez_bazy:
        def brak(nazwa):
            raise red.ZoneInfoNotFoundError(nazwa)
        monkeypatch.setattr(red, "ZoneInfo", brak)
    t = dt.datetime.fromisoformat(utc).replace(tzinfo=dt.timezone.utc).timestamp()
    assert los(f"RESULT 1: failed | blocked | {data}", ts=t - 86400)["termin"] == t
    assert wyn.termin_pytania(f"Submit by {data}?", t + 60) == t


def test_odpowiedz_na_kilka_pytan_rozlicza_kazde_osobno():
    for a, b in INNE_SPRAWY:
        assert not wyn.ta_sama_sprawa(a, b, "jarvo-hacker", IMIONA) and not wyn.ta_sama_sprawa(b, a, "jarvo-hacker", IMIONA), (a, b)
    assert wyn.ta_sama_sprawa("Should we enter FrontierOR Challenge?", "Should we submit FrontierOR by January 2?", "jarvo-hacker", IMIONA)
    w = ("FrontierOR: the form is filled in, but Turnstile blocked it. Registration closes Dec 29, 11:59 PM EST.\n\n"
         "AI4Life: submitted, the confirmation is in the mailbox.\n\nHugging Face Wild Card: everything is ready, it needs your "
         "click by Dec 31.\n\nZoo Winter: we are building it, I'll finish in the next run.\n\nSarvam: the application has not been sent yet.")
    koniec_est = dt.datetime(2026, 12, 30, 4, 59, tzinfo=dt.timezone.utc).timestamp()
    for pytanie, stan, termin in (("Should Hacker register for FrontierOR?", "nie_wyszlo", koniec_est),
                                  ("Should Hacker submit the AI4Life plan?", "zamkniete", None),
                                  ("Should Hacker send the Hugging Face form?", "wlasciciel", dt.datetime(2026, 12, 31, 23, 59).timestamp()),
                                  ("Should we build Zoo Winter over the holidays?", "robi_dalej", None),
                                  ("Should Hacker apply to Sarvam?", "nie_wyszlo", None)):
        x = los(w, jedyne=False, pytanie=pytanie)
        assert (x["stan"], x["termin"]) == (stan, termin), pytanie
    for opis, oczekiwany in STREFY:
        assert los(f"Turnstile: {opis}", pytanie="", ts=TS + 4 * 3600)["termin"] == oczekiwany, opis


PRZYCISKI = [
    ("OOBE: fundujemy portfel agenta Steve Capital (min. 20 USDC w SOL) czy odpuszczamy?", False, "platnosc"),
    ("Zoo: budujemy w święta czy odpuszczamy?", False, "cel"),
    ("Czy budować oba, czy skupić się na Solana?", True, "cel"),
    ("Higgsfield: z jakiego konta X publikować?", True, "dane"),
    ("Podaj lata doświadczenia i miasto. Bez tego nie ruszę.", True, "dane"),
    ("Czy wysłać szkic do ALBERT?", False, "cel"), ("Should we build both, or focus on Solana?", True, "cel"),
    ("Zoo: do we build it over Christmas or drop it?", False, "cel"),
    ("Fireworks: przejdziesz captchę, żeby zapis ruszył?", False, "reka"),
]
RADA = [
    ("Brand kit: approve it as final? I recommend yes, the agent needs it.", "tak"),
    ("Ads: raise the budget? Recommendation: no.", "nie"),
    ("Site: publish it? I recommend no changes before Monday.", None),
]


def test_pytanie_z_raportu_dostaje_wlasciwe_przyciski():
    for tresc, dane, powod in PRZYCISKI:
        p, = wyn.karta_z_pytania(wpis(tresc), tresc, 5.0)["pytania"]
        assert (p["dane"], p["powod"], p["od"]) == (dane, powod, 5.0), tresc
    for tresc, radzi in RADA:
        assert wyn.karta_z_pytania(wpis(tresc), tresc, 5.0)["pytania"][0]["radzi"] == radzi, tresc
    kit = "2. **Brand kit {}a**: zatwierdzić jako wiążący? Pliki leżą w /home/x/. Rekomenduję tak, bo bez tego {} traktuje kit jako szkic.".format
    k = wyn.karta_z_pytania(wpis(""), kit("Translator", "Translator"), 5.0)
    assert k["tytul"]["pl"] == "Brand kit Translatora" and [z["pl"] for z in k["zdania"]] == [
        "Rekomenduję tak, bo bez tego Translator traktuje kit jako szkic."]
    assert wyn.na_karcie(k, kit("Translator", "Translator"), IMIONA) == (0,)
    assert wyn.na_karcie(k, kit("Trader", "Trader"), IMIONA) is None
    # polecenie rozstrzyga swoje pytanie, a nie takie samo pytanie drugiego agenta
    zlecenie = "Czy mam zatwierdzić materiały marki Trader jako wiążące?"
    tresc = "Brand kit {}a: zatwierdzić jako wiążący? Rekomenduję tak, bo bez zatwierdzenia {} traktuje kit jako szkic.".format
    assert wyn.rozstrzyga(zlecenie, "jarvo", tresc("Trader", "Trader"), IMIONA)
    assert not wyn.rozstrzyga(zlecenie, "jarvo", tresc("Translator", "Translator"), IMIONA)


def test_dwa_konkursy_to_dwa_polecenia():
    """W Native drugie polecenie ginęło: „Zapisać nas na Fireworks?” różni się od „…na Sarvam?” tylko nazwą."""
    def juz(a, b):
        return wyn.juz_zlecone(a, [b], "jarvo-hacker", IMIONA)
    assert not juz("Czy zapisać nas na Fireworks?", "Czy zapisać nas na Sarvam?")
    assert not juz("Should we enter FrontierOR Challenge?", "Should we enter Sarvam Challenge?")
    assert juz("Czy zapisać nas na Sarvam?", "Czy zapisać nas na Sarvam teraz?") and not juz("Czy zapisać nas na Sarvam?", "Czy wysłać raport?")


def test_karta_nie_zamienia_tokenow_na_slowa():
    def tytul(zrodlo):
        k = karta(tytul="Limit 100 tys. słów, opis na 100 słów, razem 5 słów.")
        wyn.popraw_jednostki(k, [zrodlo])
        return k["tytul"]["pl"]
    for zrodlo in ("Limit 100 tys. tokenów dziennie.", "Limit 100 000 tokenów dziennie."):
        assert tytul(zrodlo) == "Limit 100 tys. tokenów, opis na 100 słów, razem 5 słów."
    assert tytul("Najwyżej 5 tokenów i 5 słów.") == tytul("bez liczb") == "Limit 100 tys. słów, opis na 100 słów, razem 5 słów."


# ------------------------------------------------------------------------------------------------- drugi model jako sędzia
TLO = {"agenci": [], "wlasciciel": "", "zasady": ["2026-12-01 · [wszyscy] Robisz bez pytania wszystko."], "zadania": []}


def osad(werdykt, drugie="Czy wpłacić 20 USDC?", odp=None, rodzaj="decyzja", utrzymane=(), powod="", tekst=""):
    k = karta(pyt("Czy przydzielić telefon?", z=["a"]), pyt(drugie, z=["a"], odp=odp, powod=powod), rodzaj=rodzaj,
              tytul="Trader i Translator",
              zdania=["Trader nie ma telefonu.", "Translator stoi."], profil="jarvo", zrodla=["a"])
    w = [wpis("Translator i Trader stoją.\n1. Przydzielić telefon?\n2. Wpłacić 20 USDC?\n" + tekst, profil="jarvo")]
    d = [dopisek("Translator i Trader poczekają, 20 USDC wpłacić w styczniu, telefonu nie przydzielać")]
    o, = sad.zastosuj(json.dumps({"karty": [{"k": "K1", "zostaje": True, "zdania": [1, 2], **werdykt}]}), [(k, False)], w, d, TLO,
                      set(utrzymane))
    return o


def zdejmij(p, werdykt="nieaktualne", z="W1"):
    return {"pytania": [{"p": p, "werdykt": werdykt, "z": [z]}]}


def test_sedzia_oddaje_prace_agentowi_i_nie_rusza_pieniedzy():
    o = osad({"zdania": [2], "pytania": [{"p": "P1", "werdykt": "agent", "z": ["Z1"]}, {"p": "P2", "werdykt": "jego"}]})
    assert [z["pl"] for z in o["karta"]["zdania"]] == ["Translator stoi."] and len(o["karta"]["pytania"]) == 1
    assert (o["zlecenia"][0]["pytanie"], o["zlecenia"][0]["zasada"]) == ("Czy przydzielić telefon?", 1)
    for werdykt, z in (("agent", "Z1"), ("rozstrzygniete", "J1"), ("nieaktualne", "W1"), ("bez_pokrycia", "W1")):
        o = osad(zdejmij("P2", werdykt, z))
        assert (len(o["karta"]["pytania"]), o["zlecenia"]) == (2, []), werdykt
    cala = {"zostaje": False, "powod": "nieprawda", "z": ["J1"], "zdania": [], "tytul": False,
            "pytania": zdejmij("P1")["pytania"] + zdejmij("P2")["pytania"]}
    for rodzaj in ("decyzja", "zepsute"):
        assert [p["pl"] for p in osad(cala, rodzaj=rodzaj)["karta"]["pytania"]] == ["Czy wpłacić 20 USDC?"]
    assert osad(cala, "Które logo wybrać?")["karta"] is None and osad(cala, odp="nie")["karta"] is None


@pytest.mark.parametrize("tekst", ["Który większy serwer bierzemy na przyszły miesiąc?", "Gdzie mieszkasz?",
                                   "Jaki masz numer NIP?", "Which server should we get next month?",
                                   "Where do you live?", "Should I enter Polish nationality and no visa?",
                                   "Should I create a Pi account with identity verification?",
                                   "Should I submit the official application to the tax office?"])
def test_werdykt_agenta_nie_zastepuje_decyzji_o_danych_i_zakupach(tekst):
    o = osad(zdejmij("P2", "agent", "Z1"), tekst, powod="dane", tekst=tekst)
    assert o["karta"]["pytania"][1]["pl"] == tekst and not o["zlecenia"]


def test_angielski_fakt_nie_zamyka_pytania_o_inne_dane():
    k = karta(pyt("What is your degree?"), pyt("What is your degree and how many years of experience do you have?"),
              pyt("Where do you live?"))
    slowa = [dopisek("I have no degree")]
    assert [z["slowa"] for z in red.znane_fakty(k, slowa)] == [1]
    assert red.bez_odpuszczonych(k, slowa, [])["pytania"] == k["pytania"][1:]


@pytest.mark.parametrize("wzor", ["Should Hacker register for {} Challenge?", "Should we enter {} by December 29?",
                                  "Czy Hacker ma zarejestrować się w {} Challenge?"])
def test_inny_konkurs_nie_dziedziczy_odpowiedzi_ani_rezygnacji(wzor):
    a, b = wzor.format("FrontierOR"), wzor.format("Sarvam")
    stara = karta(pyt(a, odp="nie"), tytul=a)
    assert wyn.na_karcie(stara, b, IMIONA) is None
    assert polacz(karta(pyt(b)), stara)["pytania"][0]["odp"] is None
    assert not red.odpuszczone(b, [dopisek("Drop the challenge")])
    assert red.odpuszczone(b, [dopisek("Drop Sarvam")])


def test_warunki_w_tresci_i_termin_obok_pytania_musza_sie_zgadzac():
    tekst = "Czy zapłacić 49 USD za dostęp do Orion?"
    koniec = dt.datetime(2026, 12, 25, 4, tzinfo=dt.timezone.utc).timestamp()
    k = karta(pyt(tekst, od=TERAZ, termin=koniec))
    q = "Zapłacić 49 USD za dostęp do Orion do 24.12 20:00 PT?"
    assert wyn.na_karcie(k, q, IMIONA) == (0,)
    for inne in (q.replace("49", "59"), q.replace("PT", "SGT"), q.replace("20:00", "21:00"),
                 q.replace("24.12", "23.12"), q.replace("PT", "PT lub 21:00 PT")):
        assert wyn.na_karcie(k, inne, IMIONA) is None


def test_przekazane_krotkie_pytanie_nie_wraca_chyba_ze_doszla_oplata():
    for t in ("Zapisać nas na Inka?", "Should I submit the application to Nelo?"):
        assert wyn.rozstrzyga(t, "jarvo-web", t, IMIONA)
        assert not wyn.rozstrzyga(t, "jarvo-web", t[:-1] + " (39 USD)?", IMIONA)


def test_dwie_rownie_podobne_sprawy_nie_dostaja_ostatniego_terminu():
    zrodlo = ("2026-12-24 24.12 08:30\n1. Zapłacić za dostęp do Orion do 24.12 18:00 PT?\n"
              "2. Zapłacić za dostęp do Orion do 24.12 20:00 PT?")
    assert red.termin_ze_zrodla("Czy zapłacić za dostęp do Orion?", zrodlo) is None


@pytest.mark.parametrize("tekst", ["Czy mam zarejestrować firmę?", "Should I register the company?",
                                    "Czy opublikować artykuł na Twojej stronie?", "Should I publish on your website?"])
def test_decyzja_o_firmie_lub_publikacji_nie_jest_zwyklym_zadaniem(tekst):
    z = {"pytanie": tekst, "z": ["W1"], "zasada": "Z1"}
    wynik = przyjmij({"karty": [], "zlecenia": [z]}, [wpis(tekst)], zasady=TLO["zasady"])
    assert not wynik.zlecenia and red.nalezy_do_niego("nieodwracalne", tekst)
    assert not osad(zdejmij("P2", "agent", "Z1"), tekst, tekst=tekst)["zlecenia"]


def test_widoczne_tlumaczenie_ma_zrodlo_i_trafia_do_sedziego():
    tekst = "Czy sprawdzić formularz Sarvam?"
    pytanie = dict(t(tekst, "Should I check Fireworks?"), z=["W1"], powod="cel")
    w = wpis(tekst)
    assert not przyjmij(odpowiedz(tekst, pytania=[pytanie]), [w]).karty
    k = karta(pyt(tekst, "Should I check Sarvam?"), zrodla=["a"])
    k["tytul"]["en"] = "Registration"
    k["zdania"] = [dict(t("Formularz otwarty.", "The form is open."), z=["a"])]
    proba = sad.pytanie(TERAZ, [(k, False)], [w], [], TLO)
    assert all(tekst in proba for tekst in ("Registration", "Should I check Sarvam?", "The form is open."))


def test_sedzia_nie_wysyla_cudzej_wiadomosci_ani_nie_uznaje_golego_numeru():
    k = karta(pyt("Czy wysłać ofertę Sarvam?", z=["a"]), zrodla=["a"], profil="jarvo-web")
    def sprawdz(z):
        decyzja = {"k": "K1", "pytania": [{"p": "P1", "werdykt": "rozstrzygniete", "z": z}]}
        return sad.zastosuj(json.dumps({"karty": [decyzja]}), [(k, False)], [wpis("Oferta Sarvam", profil="jarvo-web")],
                            [dopisek("Mieszkam w Gdańsku."), dopisek("Ofertę Sarvam wysyłamy jutro.")], TLO, set())[0]
    for z in ([1], ["1"], ["J1"], ["K1"]):
        wynik = sprawdz(z)
        assert wynik["karta"] and not wynik["zlecenia"]
    assert not sprawdz(["W1", "J1"])["zlecenia"]
    assert [z["slowa"] for z in sprawdz(["J1", "J2"])["zlecenia"]] == [2]


def test_sedziowie_nie_zdejmuja_obu_kopii_ani_nie_gubia_zlecenia():
    k = karta(pyt("Czy przydzielić telefon?", z=["a"]), zrodla=["a"], profil="jarvo")
    wpisy = [wpis("Czy przydzielić telefon?", profil="jarvo")]
    def osadz(karty):
        return sad.zastosuj(json.dumps({"karty": karty}), [(k, False)] * len(karty), wpisy, [], TLO, set())
    usun = {"k": "K1", "zostaje": False, "z": ["W1"]}
    para = osadz([{**usun, "z": ["K2"]}, {**usun, "k": "K2", "z": ["K1"]}])
    assert all(x["karta"] for x in para)
    calosc = osadz([usun])
    oddaj = osadz([{"k": "K1", **zdejmij("P1", "agent", "Z1")}])
    assert oddaj[0]["zlecenia"] and oddaj[0]["karta"] is None
    assert sad.niezgodne(calosc, oddaj) == {(1, 0)} and sad.niezgodne(oddaj, calosc) == {(1, 1)}


def test_sedzia_potrzebuje_istniejacego_dowodu_i_zgody_drugiego():
    logo = "Które logo wybrać?"
    assert osad({"zostaje": False, "z": ["J1"]}, logo)["karta"] is None and osad({"zostaje": False, "z": ["J7"]}, logo)["karta"]
    p1, p2, cala = osad(zdejmij("P1"), logo), osad(zdejmij("P2"), logo), osad({"zostaje": False, "z": ["J1"]}, logo)
    assert sad.niezgodne([p1], [p2]) == {(1, 1)} and not sad.niezgodne([p1], [p1]) and not sad.niezgodne([p1], [cala])
    oddaj = osad(zdejmij("P1", "agent", "Z1"), logo)
    assert oddaj["zlecenia"] and not sad.niezgodne([oddaj], [oddaj])
    assert sad.niezgodne([oddaj], [cala]) == sad.niezgodne([oddaj], [p1]) == {(1, 1)}
    assert sad.niezgodne([cala], [p1]) == {(1, 0)} and osad({"zostaje": False, "z": ["J1"]}, logo, utrzymane=[(1, 0)])["karta"]
    for zla in ("nie wiem", '{"karty": []}', '{"karty": [{"k": "X"}]}'):
        with pytest.raises(ValueError):
            sad.zastosuj(zla, [(karta(), False)], [], [], TLO, set())


def test_sedzia_widzi_koniec_dlugiego_wpisu():
    k = karta(tytul="Horizon Bridge czeka na wpis w CEIDG", zrodla=["a"])
    w = wpis("Grant dla studentów, nie dotyczy.\n" * 300 + "\nHorizon Bridge: BLOKADA, brak wpisu w CEIDG, wniosek do 15.12.")
    tresc = sad.pytanie(TERAZ, [(k, False)], [w], [], TLO)
    assert "brak wpisu w CEIDG" in tresc and len(tresc) < 6000


# ------------------------------------------------------------------------------------------------- główny brief
def test_glowny_brief_ma_tylko_to_co_jest_w_raporcie():
    zrodlo = "Gotowe od wczoraj: sklep Piekarni działa od 9:00. Hacker wysłał zgłoszenie do OOBE Protocol."

    def z(pl, cytat, en="It works."):
        return {"pl": pl, "en": en, "z": cytat}
    dobre = z("Sklep Piekarni działa od 9:00.", "sklep **Piekarni** działa od 9:00")
    odp = {"zdania": [dobre, z("Zarobiliśmy 500 zł.", "sklep Piekarni działa"), z("Wszystko gra.", "nie ma tego nigdzie"),
                      z("Trader odpoczywa.", "Hacker wysłał zgłoszenie do OOBE"), z("Zgłoszenie do OOBE poszło.", "Hacker wysłał zgłoszenie do OOBE Protocol")],
           "plan": [z("Hacker dopilnuje zgłoszenia.", "Hacker wysłał zgłoszenie")]}
    agenci = {"jarvo-trader": "Trader", "jarvo-hacker": "Hacker"}
    zdania, plan = red.glowny(json.dumps(odp), zrodlo, [dopisek("odpuszczamy OOBE")], agenci)
    assert [x["pl"] for x in zdania] == ["Sklep Piekarni działa od 9:00."] and len(plan) == 1
    assert red.glowny("nie wiem", zrodlo, [], agenci) is None and red.glowny('{"zdania": []}', zrodlo, [], agenci) is None


@pytest.mark.parametrize("sciezka", ["/home/anna/wyniki", "/Users/Ann/MyFiles", r"C:\Users\Ann\wyniki", "D:/dane/wyniki", r"\\biuro\dane\wyniki"])
def test_w_briefie_bez_sciezek_z_komputera(sciezka):
    tekst = f"Wysłać materiały? Pliki leżą w {sciezka}. Nakład jest przygotowany."
    k = wyn.karta_z_pytania(wpis(tekst), tekst, 5.0)
    assert [z["pl"] for z in k["zdania"]] == ["Nakład jest przygotowany."]
    cytat = "Nakład jest przygotowany"
    for pole in ("pl", "en"):
        zdanie = {"z": cytat, "pl": cytat, "en": "The material is ready."}
        zdanie[pole] += " " + sciezka
        assert red.glowny(json.dumps({"zdania": [zdanie]}), tekst, [], {}) is None


def test_brief_rozroznia_nazwe_profil_i_podobne_slowo_w_obu_jezykach():
    agenci = {"jarvo-sales": "Marta", "jarvo-web": "Web"}
    cytat = "jarvo-sales: kampania wystartowała rano"
    dobre = {"pl": "Marta rozpoczęła kampanię.", "en": "Marta started the campaign."}
    odp = {"zdania": [{"z": cytat, **dobre}, {"z": cytat, **dobre, "en": "Web started the campaign."},
                     {"z": cytat, **dobre, "pl": "Web rozpoczął kampanię."}],
           "plan": [{"z": cytat, "pl": "Marta poprowadzi webinar.", "en": "Marta will host a webinar."}]}
    zdania, plan = red.glowny(json.dumps(odp), cytat, [], agenci)
    assert zdania == [dobre] and len(plan) == 1
