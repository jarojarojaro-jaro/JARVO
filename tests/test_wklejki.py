"""Wklejone wiadomości agentów (hq/plugin/wklejki.py): co jest cytatem, co napisał właściciel, tekst dla agenta, źródła
z ostatnich dni i czas przy długich, powtarzalnych wklejkach."""
from __future__ import annotations

import json
import random
import sqlite3
import time
from datetime import datetime, timedelta, timezone

import pytest

from conftest import load_script

wk = load_script("hq/plugin/wklejki.py", "jarvo_test_wklejki")
rz = load_script("hq/plugin/rozmowy.py", "jarvo_test_wklejki_rozmowy")

PL = ("**SEDNO:** znalazłem 11 nowych darmowych ofert, w tym 2 USD bez karty na Public AI i plan Munito z limitem 4 mln "
      "tokenów dziennie.\n\n## Co dalej\n1. Karta graficzna wraca do serwera jutro rano.\n2. [Raport](https://a.pl/r) czeka.")
EN = ("**Done:** the new bakery page is live, and every order form was tested on a phone.\n\n"
      "- Photos load twice as fast as before.\n- Kate still has to approve the prices.")
TORT = "wrzuć proszę tort bezowy z malinami na stronę główną sklepu jeszcze dziś"
NAZWY = ["Jarvo", "Operator"]


def zrodla(*dodatkowe):
    return wk.Zbior([wk.Zrodlo(None, 1.0, TORT), wk.Zrodlo("Jarvo", 2.0, PL), wk.Zrodlo("Operator", 3.0, EN),
                     wk.Zrodlo("Operator", 4.0, f"Napisałeś: {TORT}. Zrobione."), *dodatkowe])


def podzial(tekst, zbior=None, nazwy=NAZWY):
    c = wk.rozpoznaj_w(tekst, zbior or zrodla(), nazwy)
    return [(x.kto, tekst[x.od:x.do]) for x in c], wk.bez_cytatow(tekst, c)


def wlasne(tekst, zbior=None):
    return podzial(tekst, zbior)[1]


def test_wklejka_bez_formatowania_i_dopisek_w_tej_samej_linii():
    cytat = ("SEDNO: znalazłem 11 nowych darmowych ofert, w tym 2 USD bez karty na Public AI i plan Munito z limitem "
             "4 mln tokenów dziennie.")
    assert podzial(f"{cytat} jak coś jest darmowe to bierzemy od razu ok ?") == (
        [("Jarvo", cytat)], "jak coś jest darmowe to bierzemy od razu ok ?")
    c, w = podzial("Done: the new bakery page is live, and every order form was tested on a phone. great, ship it")
    assert ([k for k, _ in c], w) == (["Operator"], "great, ship it")


def test_krotkie_linie_lista_bez_numerow_i_zamieniona_karta():
    c, w = podzial("tak\n\nCo dalej\n\nZadanie graficzna wraca do serwera jutro rano.\n\nRaport czeka.\nsuper dzialamy")
    assert (len(c), w) == (1, "tak\nsuper dzialamy")
    assert wlasne("- Photos load twice as fast as before. nice\n- Kate still has to approve the prices. I will ask her") \
        == "nice\nI will ask her"


@pytest.mark.parametrize("tekst", [
    TORT, "nowych darmowych ofert szukaj dalej, ok", "tak",
    "sprawdź czy znalazłem 11 nowych darmowych ofert, w tym te bez karty, i daj znać",
    "https://a.pl/r?dlugi=adres&ktory=padl&u=obu&stron=tak"])
def test_slowa_wlasciciela_zostaja_jego(tekst):
    assert podzial(tekst) == ([], tekst)


@pytest.mark.parametrize("tekst", [TORT, "Photos load twice as fast as before"])
def test_caly_powtorzony_tekst_liczy_sie_pierwszy_autor(tekst):
    agent = wk.Zrodlo("Operator", 2, tekst)
    moje = wk.Zrodlo(None, 1, tekst.upper())
    assert podzial(tekst, wk.Zbior([agent, moje])) == ([], tekst)
    pozniej = wk.Zrodlo(None, 3, tekst.upper())
    assert podzial(tekst, wk.Zbior([pozniej, agent])) == ([("Operator", tekst)], "")


def test_dopisek_zaczety_slowem_agenta_nie_wchodzi_do_cytatu():
    assert wlasne("Photos load twice as fast as before. Kate knows about it already") == "Kate knows about it already"


@pytest.mark.parametrize("tekst", ["Photos load twice as fast as before.", "2. Photos load twice as fast as before."])
def test_sama_wklejka_slow_adresata_to_wybor_a_cudza_zostaje_cytatem(tekst):
    cytaty = lambda t=tekst: wk.rozpoznaj_w(t, zrodla(), NAZWY)                                   # noqa: E731
    assert len(cytaty()) == 1
    assert wk.bez_wyboru(tekst, cytaty(), "Operator") == []
    assert len(wk.bez_wyboru(tekst, cytaty(), "Jarvo")) == len(wk.bez_wyboru(tekst, cytaty(), None)) == 1
    z = f"{tekst} super"
    assert len(wk.bez_wyboru(z, cytaty(z), "Operator")) == 1


DYMEK = "Operator, 16:40\nDone: the new bakery page is live, and every order form was tested on a phone.\n"
DRUGI = "Jarvo, 16:45\nKarta graficzna wraca do serwera jutro rano.\n"


@pytest.mark.parametrize("tekst,moje", [
    ("Operator, 16:40\n3 kroki · 0:12\n" + DYMEK.split("\n", 1)[1] + "tu się zgadzam, cena 99 zł zostaje na stałe\n" + DRUGI
     + "a tu zamykamy o 14", "tu się zgadzam, cena 99 zł zostaje na stałe\na tu zamykamy o 14"),
    (DYMEK + "agreed, the price stays at 99 for good\nJarvo, 16:45\nPhotos load twice as fast as before.\nand here we close at two",
     "agreed, the price stays at 99 for good\nand here we close at two"),
    # dłuższy nierozpoznany kawałek w dymku (wynik narzędzia, cytowana strona) zostaje cytatem
    (DYMEK + "".join(f"wynik narzędzia linia {x} z trzech\n" for x in ("pierwsza", "druga", "trzecia")) + DRUGI + "co wy na to",
     "co wy na to"),
    (DYMEK + "fragment cytowanej strony bez źródła\nPhotos load twice as fast as before.\n" + DRUGI + "co wy na to", "co wy na to"),
    ("Ty, 16:3216:32\n" + TORT + "\nOperator, 16:40\nOperator\n16:40\n\n3 kroki · 0:12\n" + DYMEK.split("\n", 1)[1]
     + "co on gada", "co on gada"),
    # sama godzina albo sama nazwa agenta pod zdaniem właściciela nie rozciąga cytatu
    (DYMEK + "prześlij fakturę Kowalskiemu najpóźniej o\n14:30", "prześlij fakturę Kowalskiemu najpóźniej o\n14:30"),
    (DYMEK + "zapytaj o cenę\nOperator", "zapytaj o cenę\nOperator"),
    (DYMEK + "16:40\nco o tym sądzisz", "co o tym sądzisz"),
    ("Operator\nprześlij fakturę Kowalskiemu\n" + DYMEK.rstrip(), "Operator\nprześlij fakturę Kowalskiemu"),
    ("14:30\nprześlij fakturę Kowalskiemu\n" + DYMEK.rstrip(), "14:30\nprześlij fakturę Kowalskiemu"),
    (TORT + "\n, 14:30", TORT + "\n, 14:30"),
    (DYMEK + TORT + "\n, 14:30", ", 14:30"),
    (DYMEK.rstrip() + " prześlij fakturę najpóźniej o\n14:30", "prześlij fakturę najpóźniej o\n14:30"),
])
def test_skopiowane_dymki(tekst, moje):
    assert wlasne(tekst) == moje


def test_dopisek_zaczety_od_dawnych_slow_wlasciciela_zostaje_poleceniem():
    z = zrodla(wk.Zrodlo(None, 5.0, "tak"), wk.Zrodlo(None, 6.0, "wyślij to do Anny"))
    for polecenie in ("tak, cena 99 zł zostaje na stałe", "wyślij to do Anny, ale bez ceny"):
        assert wlasne(f"{DYMEK}{polecenie}\n{DRUGI}co wy na to", z) == f"{polecenie}\nco wy na to"


def test_sasiad_z_dopiskiem_nie_przenosi_cytatu_na_kolejna_linie():
    dluga = "Pierwsza bardzo długa linia raportu o sprzedaży za cały poprzedni kwartał."
    z = wk.Zbior([wk.Zrodlo("Jarvo", 1.0, f"{dluga}\nRaport gotowy")])
    assert wlasne(f"{dluga} moje dopiski tutaj\nRaport gotowy wysłałem do księgowości", z) \
        == "moje dopiski tutaj\nRaport gotowy wysłałem do księgowości"
    assert wlasne(f"Raport gotowy\nmoje słowa wcześniej {dluga}", z) == "Raport gotowy\nmoje słowa wcześniej"


def test_podwojnie_wklejony_wiersz_o_wspolnym_poczatku():
    wiersz = "Zamówienie ze sklepu internetowego numer 101 czeka na wpłatę od klientki z Poznania, która prosi o fakturę."
    drugi = "Zamówienie ze sklepu internetowego numer 102 jest spakowane i jedzie do Krakowa."
    z = wk.Zbior([wk.Zrodlo("Operator", 1.0, f"{wiersz}\n{drugi}")])
    assert wlasne(f"{wiersz}\n{wiersz}", z) == ""


@pytest.mark.parametrize("angielski,adresat,naglowek", [
    (False, "Operator", "> cytat Twojej wiadomości z 09:15:\n> Photos load"),
    (False, "Jarvo", "> cytat wiadomości, którą napisał Operator, 09:15:\n> Photos load"),
    (True, "Operator", "> quote of your message from 09:15:\n> Photos load"),
    (True, "Jarvo", "> quote of a message written by Operator, 09:15:\n> Photos load")])
def test_tekst_dla_agenta_wraca_do_slow_wlasciciela(monkeypatch, angielski, adresat, naglowek):
    monkeypatch.setattr(wk, "_chwila", lambda _: "09:15")
    w = "dwie rzeczy\nPhotos load twice as fast as before. super\n> a to moje\nKate still has to approve the prices. ok"
    t = wk.dla_agenta(w, wk.rozpoznaj_w(w, zrodla(), []), adresat, angielski)
    assert naglowek in t
    assert wk.slowa_wlasciciela(t).replace("\n\n", "\n") == "dwie rzeczy\nsuper\n > a to moje\nok"
    assert "approve the prices" in wk.tresc_cytatow(t)
    assert wk.slowa_wlasciciela("> zwykły cytat\nmoje") == "> zwykły cytat\nmoje" and wk.tresc_cytatow("> x\ny") == ""


def test_dluga_wklejka_skraca_sie_a_slowa_wlasciciela_zostaja():
    raport = "".join(f"> Linia raportu numer {i} z wynikiem pomiaru.\n" for i in range(200))
    tekst = (f"> cytat wiadomości, którą napisał Operator, 09:15:\n{raport}\nWłaściciel dopisał:\n"
             "bierzemy wariant drugi, start w poniedziałek")
    krotki = wk.z_krotszymi_cytatami(tekst, 300)
    assert len(krotki) < 600
    assert wk.slowa_wlasciciela(krotki) == "bierzemy wariant drugi, start w poniedziałek"
    assert wk.tresc_cytatow(krotki).startswith("Linia raportu numer 0")


@pytest.mark.parametrize("tekst,tresc", [
    ("@web nie wysyłaj\n" + PL, PL),
    ("@webinar starts today", "inar starts today"),
    ("@web " + EN + " @jarvo: wait", EN + " wait"),
    (PL, PL + "\n\n(Właściciel chce w tym udziału: Web.)"),
])
def test_wklejka_po_zmianie_tresci_wymaga_osobnego_dopasowania(tekst, tresc):
    assert wk.poczatek_tresci(tekst, tresc) is None


@pytest.mark.parametrize("poczatek", ["Dzisiaj zamykamy ostatnie", "Po sprawdzeniu wszystkich wyników zamykamy ostatnie"])
def test_cytat_konczy_sie_calym_zamienionym_slowem(poczatek):
    z = wk.Zbior([wk.Zrodlo("Web", 5.0, poczatek + " karty.")])
    cytat = poczatek + " zadania."
    assert podzial(cytat + " Poczekaj!", z) == ([("Web", cytat)], "Poczekaj!")


def test_miejsca_cytatow_liczone_jak_w_przegladarce():
    tekst = "zażółć 🎂 Tort bezowy z malinami czeka na zdjęcia do sklepu. ok"
    z = wk.Zbior([wk.Zrodlo("Web", 5.0, "Tort bezowy z malinami czeka na zdjęcia do sklepu.")])
    assert wk.do_danych(tekst, wk.rozpoznaj_w(tekst, z, [])) == {
        "cytaty": [{"od": 10, "do": 60, "kto": "Web", "kiedy": 5.0}], "wlasne": "zażółć 🎂\nok"}


def test_dowolna_mieszanina_nie_gubi_ani_znaku():
    """Cytaty idą od początku, nie nachodzą na siebie, a litery spoza nich to dokładnie słowa właściciela."""
    los = random.Random(324)
    kawalki = [PL, EN, TORT, "tak", "no to jedziemy dalej", "Operator, 10:30", "16:40", "Operator", "\n\n", " ", "🎂", "> a", "ok?"]
    for _ in range(400):
        t = "".join(x[los.randrange(len(x)):] if los.random() < .3 else x + los.choice(["\n", " ", ". "])
                    for x in los.choices(kawalki, k=los.randrange(1, 9)))
        c = wk.rozpoznaj_w(t, zrodla(wk.Zrodlo(None, 9.0, t[:40])), NAZWY)
        granice = [g for x in c for g in (x.od, x.do)]
        assert granice == sorted(granice) and all(0 <= x.od < x.do <= len(t) for x in c), t
        reszta, od = "", 0
        for x in c:
            reszta, od = reszta + t[od:x.od], x.do
        litery = lambda s: [z for z in s if z.isalnum()]                                          # noqa: E731
        assert litery(reszta + t[od:]) == litery(wk.bez_cytatow(t, c)), t


def _log(ile, co=lambda i: ""):
    return "\n".join(f"2026-12-29 10:{i // 60 % 60:02}:{i % 60:02} INFO serwer: zapytanie GET /api/stan zakończone kodem 200{co(i)}"
                     for i in range(ile))


@pytest.mark.parametrize("nazwa,tekst,zr", [
    ("ten sam log drugi raz", _log(4000), [(None, _log(4000))]),
    ("ten sam znak", "xxx " * 100_000 + "q", [(None, "xxx " * 100_000 + "q"), ("Web", "xxxxxxxxxxxxxxxq")]),
    ("log agenta z tymi samymi początkami linii", _log(4000), [("Web", _log(4000, lambda i: f" w {i * 7} ms")), (None, _log(300))]),
])
def test_dluga_powtarzalna_wklejka_nie_zatrzymuje_wysylki(nazwa, tekst, zr):
    zbior = wk.Zbior([wk.Zrodlo(kto, float(i), t) for i, (kto, t) in enumerate(zr)])
    start = time.process_time()
    wk.rozpoznaj_w(tekst, zbior, ["Web"])
    trwalo = time.process_time() - start
    print(nazwa, len(tekst), round(trwalo, 2))
    assert trwalo < 4


# ------------------------------------------------------------------------------------------------ źródła z ostatnich dni
@pytest.fixture
def swiat(tmp_path):
    db = rz.Rozmowy(tmp_path / "rozmowy.db")
    db.migruj()
    db.zsynchronizuj_rozmowcow([{"klucz": "f:jarvo", "zaplecze": "hermes", "profil": "jarvo", "nazwa": "Jarvo", "kolejnosc": 1},
                                {"klucz": "f:web", "zaplecze": "hermes", "profil": "jarvo-web", "nazwa": "Web", "kolejnosc": 2}])
    for p in ("jarvo", "jarvo-web"):
        (tmp_path / "profiles" / p).mkdir(parents=True)
        with sqlite3.connect(tmp_path / "profiles" / p / "state.db") as c:
            c.execute("CREATE TABLE messages (id INTEGER PRIMARY KEY, session_id TEXT, role TEXT, content TEXT, timestamp REAL)")
    yield tmp_path, db
    db.zamknij()


def napisz(dom, profil, tekst, *, sesja="s1", rola="assistant", at=None):
    with sqlite3.connect(dom / "profiles" / profil / "state.db") as c:
        c.execute("INSERT INTO messages (session_id, role, content, timestamp) VALUES (?, ?, ?, ?)",
                  (sesja, rola, tekst, at or time.time()))


def test_zrodla_przybywaja_a_stare_probne_i_cudze_nie(swiat):
    dom, db = swiat
    p = wk.Pamiec()
    odp = "Sklep ma nową stronę główną, a zamówienia przychodzą już na adres biura."
    r = lambda t, adresat=None: [(c.kto, t[c.od:c.do]) for c in wk.rozpoznaj(dom, db, t, adresat, pamiec=p)]      # noqa: E731
    assert r(f"{odp} super") == []
    napisz(dom, "jarvo-web", odp)
    assert r(f"{odp} super") == [("Web", odp)]
    assert r(odp, "Web") == [] and r(odp, "Jarvo") == [("Web", odp)]
    # treść listowa Hermesa, stara sprzed ośmiu dni, próbna i wiadomość użytkownika
    listowa = "Cennik na wiosnę jest gotowy i czeka w folderze na Twoją akceptację dzisiaj."
    napisz(dom, "jarvo", "\x00json:" + json.dumps([{"type": "text", "text": listowa}, {"type": "image_url"}]))
    stara = "Umowa z dostawcą mebli wygasa pod koniec miesiąca i trzeba ją przedłużyć pisemnie."
    napisz(dom, "jarvo", stara, at=time.time() - 8 * 86400)
    probna = "W rozmowie próbnej ustaliliśmy hasło kampanii o porannej kawie dla biegaczy."
    napisz(dom, "jarvo", probna, sesja="jarvo_wp_01_jarvo")
    pytanie = "Przygotuj zestawienie wydatków na paliwo za ostatnie trzy miesiące w tabeli."
    napisz(dom, "jarvo", pytanie, rola="user")
    assert r(f"{listowa} ok") == [("Jarvo", listowa)]
    assert [r(f"{t} ok") for t in (stara, probna, pytanie)] == [[], [], []]


def test_wpisy_panelu_bez_proby_i_bez_cudzych_slow_w_cytacie(swiat):
    dom, db = swiat
    w, proba = db.utworz_watek(tytul="A"), db.utworz_watek(tytul="P", probna=True)
    raport = "Rutyna poranna: trzy nowe zapytania od klientów i jedna faktura do zapłaty jutro."
    cudze = "Najlepiej zacząć od zdjęć wypieków, potem dodać ceny i godziny otwarcia piekarni."
    db.dodaj_wpis(w["id"], rodzaj="system", tekst=raport)
    db.dodaj_wpis(proba["id"], rodzaj="system", tekst="Próbny komunikat o planowanej wyprzedaży letnich sukienek w sklepie.")
    db.dodaj_wpis(w["id"], rodzaj="wlasciciel", tekst=f"{cudze} zrób tak", dane={"wlasne": "zrób tak"})
    p = wk.Pamiec()
    assert [c.kto for c in wk.rozpoznaj(dom, db, f"{raport} zajmij się tym", pamiec=p)] == ["Jarvo"]
    zbior, nazwy = p.odswiez(dom, db, teraz=time.time())
    assert nazwy == ["Jarvo", "Web"]
    assert sorted((z.kto or "") for z in zbior.zrodla) == ["", "Jarvo"]        # próby nie ma wśród źródeł
    # wkleił cudzy tekst wcześniej: to nie jego słowa, więc nie odbiera ich potem agentowi, który je napisał
    napisz(dom, "jarvo-web", cudze)
    assert [c.kto for c in wk.rozpoznaj(dom, db, f"{cudze} jeszcze raz", pamiec=p)] == ["Web"]


def _linia_omp(rola, czesci, *, dni=0):
    kiedy = (datetime.now(timezone.utc) - timedelta(days=dni)).isoformat().replace("+00:00", "Z")
    return json.dumps({"type": "message", "timestamp": kiedy, "message": {"role": rola, "content": czesci}},
                      separators=(",", ":")) + "\n"


def test_sesja_omp_czyta_tylko_nowe_cale_linie_agenta(tmp_path):
    plik = tmp_path / "s.jsonl"
    tekst = lambda t: [{"type": "text", "text": t}]                                                # noqa: E731
    druga = _linia_omp("assistant", [{"type": "toolCall", "name": "bash",
                                      "arguments": {"command": "jarvo oddaj <<'EOF'\nDruga odpowiedź.\nEOF"}}])
    plik.write_text(_linia_omp("user", tekst("zrób cennik")) + _linia_omp("assistant", tekst("Dawna."), dni=9)
                    + _linia_omp("assistant", tekst("Cennik gotowy.")) + druga[:40], encoding="utf-8")
    p, od = wk.Pamiec(), time.time() - wk.OKNO_S
    assert [t for _, t in p._sesja_omp(plik, od)] == ["Cennik gotowy."]
    with plik.open("a", encoding="utf-8") as f:
        f.write(druga[40:])
    assert [t for _, t in p._sesja_omp(plik, od)] == ["Druga odpowiedź."]
    assert p._sesja_omp(plik, od) == []


def test_blad_zrodel_nie_zatrzymuje_wysylki(tmp_path):
    class Db:
        def rozmowcy(self):
            raise sqlite3.OperationalError("database is locked")
    assert wk.rozpoznaj(tmp_path, Db(), "Sklep ma nową stronę główną, a zamówienia przychodzą na adres.", pamiec=wk.Pamiec()) == []
