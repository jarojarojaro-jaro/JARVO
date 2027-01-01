"""Wektory skarbca (docs/WIEDZA.md §7, W4) na atrapie osadzania: wektory w state/wiedza.db przyrostowo i od nowa przy
zmianie modelu, szukanie wektorami z powrotem do słów (brak usługi, czas), aliasy z frontmattera, długie pytania
zdaniami, usługa HTTP z tokenem (wiedza/wektory.py z atrapą zamiast modelu) i jej ranking (/szukaj) zgodny z liczeniem
w procesie, CLI `indeksuj`, `szukaj`, `ocena`."""
import json
import os
import stat
import subprocess
import sys
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "wiedza"))
import wiedza as w  # noqa: E402
from atrapa_wektorow import MODEL, AtrapaWektorow, koder, modul_wektorow, usluga_atrapy, wektor, wolny_koder  # noqa: E402


def notatka(sk, rel, tytul, streszczenie, tresc="", typ="fakt", **fm):
    front = {"typ": typ, "tagi": [], "utworzono": "2026-11-01", "zmieniono": "2026-11-01", "status": "aktualna",
             "zrodlo": "test", **fm}
    sk.zapisz_plik(rel, w.sklej(front, f"# {tytul}\n\n**{streszczenie}**\n\n{tresc}\n"))


@pytest.fixture
def sk(tmp_path, monkeypatch):
    monkeypatch.setenv("WIEDZA_DZIS", "2026-11-08")
    sk = w.Skarbiec(tmp_path / "knowledge", tmp_path / "state")
    sk.root.mkdir(parents=True)
    notatka(sk, "agenci/jarvo-web/formularz bez spamu", "Formularz bez spamu",
            "Formularze kontaktowe chronimy ukrytym polem przed spamem.", "Limit pięć wiadomości na godzinę.")
    notatka(sk, "pojecia/szybkość strony", "Szybkość strony", "Strona ma się pokazać na telefonie w 2,5 sekundy.")
    notatka(sk, "pojecia/kopie stron", "Kopie stron", "Kopie stron klientów robimy co noc i trzymamy 30 dni.")
    notatka(sk, "user/ola wrona", "Ola Wrona", "Ola Wrona prowadzi pracownię projektową w Toruniu.", typ="podmiot",
            aliasy=["szefowa", "właścicielka"])
    notatka(sk, "fleet/skille/audyt", "Audyt", "Skill audytu strony.", typ="skill")
    (sk.root / "zrodla" / "rozmowy").mkdir(parents=True)
    (sk.root / "zrodla" / "rozmowy" / "surowe.md").write_text("# Surowe\nSpam i formularze w rozmowie.\n", encoding="utf-8")
    return sk


def _szukane(ix):
    return {r[0] for r in ix.db.execute("SELECT sciezka FROM pliki") if not r[0].startswith(w.POZA_WYSZUKIWANIEM)}


def test_wektory_przyrostowo_i_pelne_przeliczenie_przy_innym_modelu(sk, monkeypatch):
    ix = w.Indeks(sk)
    try:
        ix.odswiez()
        a = AtrapaWektorow()
        r = ix.odswiez_wektory(a)
        szukane = _szukane(ix)
        assert r["nowe"] == r["wektorow"] == r["notatek"] == len(szukane) and not r["przerwane"]
        wiersze = ix.db.execute("SELECT sciezka, model, length(wektor), hash FROM wektory").fetchall()
        assert {x[0] for x in wiersze} == szukane                              # bez zrodla/ i skrzynka/
        assert all(x[1] == MODEL and x[2] == 4 * 64 and len(x[3]) == 16 for x in wiersze)
        assert all(t.startswith("passage: ") for t in a.wywolania[0])
        a.wywolania.clear()
        assert ix.odswiez_wektory(a)["nowe"] == 0 and a.wywolania == []        # bez zmian: bez usługi
        p = sk.root / "pojecia" / "kopie stron.md"
        t = p.stat().st_mtime + 30
        os.utime(p, (t, t))                                                    # dotknięty plik, ta sama treść
        ix.odswiez()
        assert ix.odswiez_wektory(a)["nowe"] == 0 and a.wywolania == []
        assert ix.db.execute("SELECT mtime FROM wektory WHERE sciezka = 'pojecia/kopie stron'").fetchone()[0] == p.stat().st_mtime
        notatka(sk, "pojecia/kopie stron", "Kopie stron", "Kopie stron klientów robimy co noc i trzymamy 60 dni.")
        ix.odswiez()
        assert ix.odswiez_wektory(a)["nowe"] == 1 and [len(x) for x in a.wywolania] == [1]
        p.unlink()
        ix.odswiez()
        assert ix.odswiez_wektory(a)["wektorow"] == len(szukane) - 1
        r = ix.odswiez_wektory(AtrapaWektorow(model="atrapa-e5@2"))         # inny model: wszystko od nowa
        assert r["usuniete"] == len(szukane) - 1 and r["nowe"] == r["wektorow"] == len(szukane) - 1
        assert {x[0] for x in ix.db.execute("SELECT DISTINCT model FROM wektory")} == {"atrapa-e5@2"}
        monkeypatch.setattr(w, "WEKTORY_PACZKA", 2)
        r = ix.odswiez_wektory(AtrapaWektorow(model="atrapa-e5@3", padnij_po=1))   # usługa pada w trakcie
        assert r["przerwane"] and r["nowe"] == 2 and r["wektorow"] == 2
        assert ix.odswiez_wektory(None) == {"model": "", "nowe": 0, "usuniete": 0, "wektorow": 0, "notatek": 0,
                                            "przerwane": True}
        przerwy = []
        monkeypatch.setattr(w.time, "sleep", przerwy.append)
        r = ix.odswiez_wektory(AtrapaWektorow(model="atrapa-e5@4"), przerwa_s=0.2)    # nadrabianie w usłudze: z przerwami
        assert r["nowe"] == r["notatek"] and przerwy == [0.2] * (-(-r["notatek"] // 2) - 1)
    finally:
        ix.zamknij()


@pytest.mark.parametrize('tekst', ['Ładunek trafi na peron', 'The shipment goes to platform'])
def test_wyroznienie_nie_zmienia_wektora_ani_doslownych_oznaczen(sk, tekst):
    ix = w.Indeks(sk)
    try:
        model = AtrapaWektorow()
        for znak in ('', '**', '_'):
            sk.zapisz_plik('projekty/orion', f'# Orion\n\n{znak}{tekst} `QA_9`.{znak}\n\n3 * 5, `**kod**`, plik_a_b.\n')
            ix.odswiez()
            ix.odswiez_wektory(model)
            wejscia = [t for paczka in model.wywolania for t in paczka if 'Orion' in t]
            assert len(wejscia) == 1 and '3 * 5, `**kod**`, plik_a_b.' in wejscia[0]
    finally:
        ix.zamknij()


def test_stare_osadzenia_po_awarii_sa_nadrabiane_bez_powtarzania_reszty(sk):
    ix = w.Indeks(sk)
    try:
        model = AtrapaWektorow()
        ix.odswiez()
        liczba = ix.odswiez_wektory(model)['nowe']
        with ix.db:
            ix.db.execute("DELETE FROM meta WHERE klucz='tekst_wektora'")
            ix.db.execute("UPDATE wektory SET hash='dawny', wektor=? WHERE sciezka='pojecia/kopie stron'",
                          (w.wektor_do_bajtow(wektor('Inny temat')),))
        assert ix.odswiez_wektory(AtrapaWektorow(padnij=True))['przerwane']
        assert w.pokrycie_wektorow(ix.db, MODEL) == (liczba - 1, liczba)
        model.wywolania.clear()
        assert ix.odswiez_wektory(model)['nowe'] == 1
        assert ix.szukaj('kopie stron co noc', wektory=model, silnik='wektory')[0]['sciezka'] == 'pojecia/kopie stron'
        assert w.pokrycie_wektorow(ix.db, MODEL) == (liczba, liczba)
    finally:
        ix.zamknij()


@pytest.mark.parametrize('nazwa', ['Przewóz ładunku', 'Cargo dispatch'])
def test_przypomnienie_nie_dopelnia_listy_obcym_tematem(sk, nazwa):
    notatka(sk, 'projekty/orion', nazwa, nazwa + ' Orion.')
    ix = w.Indeks(sk)
    try:
        model = AtrapaWektorow()
        ix.odswiez()
        ix.odswiez_wektory(model)
        przyp = w.notatki_przypomnienia(ix, nazwa, wektory=model)
        assert [x['sciezka'] for x in przyp] == ['projekty/orion']
        assert 'pojecia/kopie stron' in {x['sciezka'] for x in ix.szukaj(nazwa, wektory=model)}
        synonim = w.notatki_przypomnienia(ix, 'jak odstraszyć automaty?', wektory=model)
        assert synonim[0]['sciezka'] == 'agenci/jarvo-web/formularz bez spamu'
    finally:
        ix.zamknij()


def test_sekcje_nie_maskuja_brakujacego_wektora(sk):
    ix = w.Indeks(sk)
    try:
        ix.odswiez()
        ix.odswiez_wektory(AtrapaWektorow())
        n = len(_szukane(ix))
        with ix.db:
            ix.db.execute("INSERT INTO sekcje(sciezka,rodzic,mtime,rozmiar) VALUES ('pojecia/kopie stron#termin','pojecia/kopie stron',1,10)")
            ix.db.execute("INSERT INTO wektory SELECT 'pojecia/kopie stron#termin',hash,model,wektor,1,10 FROM wektory LIMIT 1")
            ix.db.execute("DELETE FROM wektory WHERE sciezka='pojecia/kopie stron'")
        assert w.pokrycie_wektorow(ix.db, MODEL) == (n, n + 1)
        assert w.pokrycie_wektorow(ix.db, 'inny') == (0, n + 1)
    finally:
        ix.zamknij()


def test_szukanie_wektorami_i_powrot_do_slow(sk):
    ix = w.Indeks(sk)
    try:
        ix.odswiez()
        a = AtrapaWektorow()
        ix.odswiez_wektory(a)
        assert ix.szukaj("jak odstraszyć automaty?") == [] and ix.silnik == "slowa"      # słowa nic nie znajdą
        wyn = ix.szukaj("jak odstraszyć automaty?", wektory=a)
        assert wyn[0]["sciezka"] == "agenci/jarvo-web/formularz bez spamu" and ix.silnik == w.SILNIK == "hybryda"
        assert ix.szukaj("jak odstraszyć automaty?", wektory=a, silnik="wektory")[0]["sciezka"] == wyn[0]["sciezka"] and ix.silnik == "wektory"
        assert all(not r["sciezka"].startswith(("zrodla/", "fleet/")) for r in wyn)      # poza szukaniem i skille
        assert ix.szukaj("skill audytu", wektory=a, folder="fleet")[0]["sciezka"] == "fleet/skille/audyt"
        assert ix.szukaj("jak odstraszyć automaty?", wektory=a, silnik="slowa") == [] and ix.silnik == "slowa"
        hyb = ix.szukaj("kopie stron co noc", wektory=a, silnik="hybryda")
        assert hyb[0]["sciezka"] == "pojecia/kopie stron" and ix.silnik == "hybryda"
        slowa = [r["sciezka"] for r in ix.szukaj("kopie stron")]
        for zla in (AtrapaWektorow(padnij=True), AtrapaWektorow(model="")):              # usługa nie odpowiada
            assert [r["sciezka"] for r in ix.szukaj("kopie stron", wektory=zla)] == slowa and ix.silnik == "slowa"
        # notatka bez wektora (po ostatnim osadzaniu) wchodzi z miejscem z listy słów
        notatka(sk, "pojecia/kalendarz publikacji", "Kalendarz publikacji", "Posty planujemy w kalendarzu publikacji.")
        ix.odswiez()
        assert "pojecia/kalendarz publikacji" in [r["sciezka"] for r in ix.szukaj("kalendarz publikacji", wektory=a)]
        przyp = w.notatki_przypomnienia(ix, "jak odstraszyć automaty?", wektory=a)
        assert przyp[0]["sciezka"] == "agenci/jarvo-web/formularz bez spamu" and ix.silnik == "hybryda"
    finally:
        ix.zamknij()


def test_przypomnienie_odroznia_temat_od_wzmianki_po_zmianie_kluczy(sk):
    notatka(sk, "projekty/atlas", "Atlas", "Archiwum zdjęć.", "Atlas " * 20)
    notatka(sk, "projekty/katalog", "Katalog", "Spis zleceń.", "Atlas " * 40)
    ix = w.Indeks(sk)
    try:
        a = AtrapaWektorow()
        ix.odswiez()
        ix.odswiez_wektory(a)

        def pierwsza():
            return w.notatki_przypomnienia(ix, "Atlas wysylka paczkomat kurier", limit=1, wektory=a)[0]["sciezka"]

        assert pierwsza() == "projekty/atlas"
        w.zapisz_klucze(sk, {"projekty/katalog": {"pytania": ["Atlas wysyłka paczkomat kurier"], "slowa": []}})
        ix.odswiez()
        assert pierwsza() == "projekty/katalog"
        w.zapisz_klucze(sk, {"projekty/katalog": None})
        ix.odswiez()
        assert pierwsza() == "projekty/atlas"
    finally:
        ix.zamknij()


def test_aliasy_rozszerzaja_pytanie_takze_w_odmianie(sk):
    ix = w.Indeks(sk)
    try:
        ix.odswiez()
        assert ix.rozszerz("co lubi szefowa?") == "co lubi szefowa? Ola Wrona"
        assert ix.rozszerz("kto zastępuje szefową i właścicielce?").endswith(" Ola Wrona")
        assert ix.rozszerz("Ola Wrona to szefowa") == "Ola Wrona to szefowa"            # tytuł już jest
        assert ix.rozszerz("szef kuchni") == "szef kuchni"                              # inne słowo
        assert ix.szukaj("co lubi szefowa?")[0]["sciezka"] == "user/ola wrona"
        notatka(sk, "user/ola wrona", "Ola Wrona", "Ola Wrona prowadzi pracownię projektową w Toruniu.", typ="podmiot")
        ix.odswiez()
        assert ix.rozszerz("co lubi szefowa?") == "co lubi szefowa?"                    # aliasy idą za plikiem
        notatka(sk, "user/ola wrona", "Ola Wrona", "Ola Wrona prowadzi pracownię.", typ="podmiot", aliasy="Ola W., szefowa")
        ix.odswiez()
        assert ix.rozszerz("pytanie do szefowej") == "pytanie do szefowej Ola Wrona"
        assert w._ma_fraze(["ola", "w", "mowi"], ["ola", "w"]) and not w._ma_fraze(["ola"], ["ola", "w"])
    finally:
        ix.zamknij()
    # indeks sprzed aliasów (bez wersji w meta): jedno pełne odświeżenie odbudowuje aliasy
    ix = w.Indeks(sk)
    with ix.db:
        ix.db.execute("DELETE FROM aliasy")
        ix.db.execute("DELETE FROM meta WHERE klucz = 'wersja'")
    ix.zamknij()
    ix = w.Indeks(sk)
    try:
        assert ix.odswiez()["zmienione"] >= 4
        assert ix.rozszerz("szefowa") == "szefowa Ola Wrona"
        assert ix.odswiez()["zmienione"] == 0                                           # potem znów przyrostowo
    finally:
        ix.zamknij()


def test_alias_po_aktualizacji_z_innego_polaczenia(sk):
    czytelnik = w.Indeks(sk)
    pisarz = w.Indeks(sk)
    try:
        czytelnik.odswiez()
        pytanie = "co lubi szefowa?"
        assert czytelnik.rozszerz(pytanie) == pytanie + " Ola Wrona"
        notatka(sk, "user/ola wrona", "Ola Wrona", "Ola Wrona prowadzi pracownię.", typ="podmiot",
                aliasy="OW, szef pracowni")
        pisarz.odswiez()
        assert czytelnik.rozszerz(pytanie) == pytanie
        assert czytelnik.rozszerz("OW") == "OW Ola Wrona"
        assert czytelnik.rozszerz("szefa pracowni") == "szefa pracowni Ola Wrona"
        assert czytelnik.rozszerz("szefa kuchni") == "szefa kuchni"
    finally:
        pisarz.zamknij()
        czytelnik.zamknij()


def test_alias_ogolny_nie_rozszerza_pytania(sk):
    """9.12: osiem notatek o właścicielu miało alias „JARO”, więc każde pytanie ze słowem JARO dostawało pięć ich
    tytułów, a te notatki zajmowały pierwszą piątkę przypomnień niezależnie od pytania. Alias wpisany w więcej niż
    dwie notatki to słowo ogólne: nie rozszerza pytania; alias jednej notatki działa dalej."""
    ix = w.Indeks(sk)
    try:
        for i, tytul in enumerate(("Właściciel woli e-mail", "Właściciel nie znosi powtórek", "Właściciel pisze krótko")):
            notatka(sk, f"user/preferencja {i}", tytul, f"{tytul}: ustalenie z rozmowy numer {i}.", aliasy="Wojtek, właściciel")
        notatka(sk, "projekty/sklep z klockami", "Sklep z klockami", "Wojtek prowadzi sklep z klockami na Shopify.", typ="projekt")
        ix.odswiez()
        assert ix.rozszerz("jaki sklep prowadzi Wojtek?") == "jaki sklep prowadzi Wojtek?"
        assert ix.szukaj("jaki sklep prowadzi Wojtek?")[0]["sciezka"] == "projekty/sklep z klockami"
        assert ix.rozszerz("co lubi szefowa?") == "co lubi szefowa? Ola Wrona"          # alias jednej notatki działa
    finally:
        ix.zamknij()


def test_dlugie_pytanie_idzie_zdaniami(sk):
    krotkie = "jak chronić formularze przed spamem"
    assert w.zdania_zapytania(krotkie) == [krotkie]
    dlugie = ("Przygotuj dla klienta krótki raport o wynikach ostatniego miesiąca i wyślij go rano. "
              "Sprawdź też, czy strona pokazuje się na telefonie w 2,5 sekundy i bez błędów.\n"
              "To ważne dla kampanii jesiennej, którą zaczynamy w przyszłym tygodniu. Tak.")
    zdania = w.zdania_zapytania(dlugie)
    assert len(dlugie.split()) > w.DLUGIE_ZAPYTANIE and len(zdania) == 3 and "Tak." not in zdania
    assert len(w.zdania_zapytania(" ".join(f"Zdanie numer {i} ma kilka słów." for i in range(20)))) == w.MAX_ZDAN
    jedno = " ".join(["słowo"] * 40)
    assert w.zdania_zapytania(jedno) == [jedno]                                         # bez zdań: całe pytanie
    ix = w.Indeks(sk)
    try:
        ix.odswiez()
        a = AtrapaWektorow()
        ix.odswiez_wektory(a)
        a.wywolania.clear()
        wyn = ix.szukaj(dlugie, wektory=a)
        assert a.wywolania == [[f"query: {z}" for z in zdania]]                          # jeden wektor na zdanie
        assert wyn[0]["sciezka"] == "pojecia/szybkość strony"                              # najlepsze zdanie wygrywa
    finally:
        ix.zamknij()


@pytest.mark.parametrize("poczatek", ["Kiedy wyjeżdża przesyłka do", "When will the shipment leave for"])
def test_wycofanie_szkicu_w_trakcie_liczenia_nie_cofa_ostatniego_slowa(sk, poczatek):
    stare, nowe = poczatek + " Torunia?", poczatek + " Warszawy?"
    zaczeto, zwolnij = threading.Event(), threading.Event()
    wywolania = []

    def koduj(teksty):
        wywolania.extend(teksty)
        if not zaczeto.is_set():
            zaczeto.set()
            assert zwolnij.wait(5)
        return koder(teksty)

    with usluga_atrapy(sk.stan, koduj), ThreadPoolExecutor(max_workers=1) as pula:
        klient = w.KlientWektorow(sk.stan, 10)
        w_tle = pula.submit(klient.przygotuj_pytanie, "pole", 1, stare)
        try:
            assert zaczeto.wait(5)
            assert klient.przygotuj_pytanie("pole", 3, "")
            assert not klient.przygotuj_pytanie("pole", 2, stare)
            assert klient.osadz(["query: " + nowe]) == AtrapaWektorow().osadz(["query: " + nowe])
        finally:
            zwolnij.set()
        assert not w_tle.result()
        assert klient.przygotuj_pytanie("pole", 4, nowe)
        assert not klient.przygotuj_pytanie("pole", 3, "")
        for tekst in (nowe, stare):
            pytanie = ["query: " + tekst]
            assert klient.osadz(pytanie) == AtrapaWektorow().osadz(pytanie)
        assert wywolania == ["query: " + t for t in (stare, nowe, nowe, stare)]


def test_korekta_w_trakcie_osadzania_przygotowuje_nowe_pytanie(sk):
    zaczeto, zwolnij = threading.Event(), threading.Event()
    wywolania = []
    def koduj(teksty):
        wywolania.extend(teksty)
        if not zaczeto.is_set():
            zaczeto.set()
            assert zwolnij.wait(5)
        return koder(teksty)

    stare, nowe = ["query: Where is Orion?"], ["query: Where is Atlas?"]
    with usluga_atrapy(sk.stan, koduj) as serwer, ThreadPoolExecutor(2) as pula:
        pierwsze = pula.submit(serwer.szkic, "A", 1, stare)
        try:
            assert zaczeto.wait(3)
            drugie = pula.submit(serwer.szkic, "A", 2, nowe)
            koniec = time.monotonic() + 2
            while serwer._szkice["A"][0] != 2 and time.monotonic() < koniec:
                time.sleep(0.001)
        finally:
            zwolnij.set()
        assert not pierwsze.result()
        assert drugie.result()
        assert serwer.pytanie(nowe) == koder(nowe)
        assert not serwer.szkic("A", 3, ["query: Password is OnlyAnExample"])
        assert serwer.pytanie(nowe) == koder(nowe)
        assert wywolania == stare + nowe + nowe


def test_szkic_z_aliasem_przygotowuje_odczyt_i_poufna_zmiana_go_uniewaznia(sk):
    wywolania = []
    def koduj(teksty):
        wywolania.extend(teksty)
        return koder(teksty)
    ix = w.Indeks(sk)
    try:
        ix.odswiez()
        pytanie = 'Where is pracownia szefowej?'
        with usluga_atrapy(sk.stan, koduj):
            klient = w.KlientWektorow(sk.stan, 10)
            assert klient.przygotuj_pytanie('pole', 1, pytanie)
            tekst = 'query: ' + ix.rozszerz(pytanie)
            assert 'Ola Wrona' in tekst
            assert klient.osadz([tekst]) == AtrapaWektorow().osadz([tekst])
            assert wywolania == [tekst]
            assert klient.przygotuj_pytanie('pole', 2, '**Password**: SyntetycznyPrzyklad')
            assert not klient.przygotuj_pytanie('pole', 1, pytanie)
            assert klient.osadz([tekst]) == AtrapaWektorow().osadz([tekst])
            assert wywolania == [tekst, tekst]
    finally:
        ix.zamknij()


def test_usluga_http_token_czas_i_plik_stanu(tmp_path):
    stan = tmp_path / "state"
    plik = stan / w.WEKTORY_STAN
    with usluga_atrapy(stan) as serwer:
        d = json.loads(plik.read_text(encoding="utf-8"))
        assert set(d) == {"port", "token", "model", "wymiar", "pid", "od"} and d["pid"] == os.getpid()
        if os.name != "nt":
            assert stat.S_IMODE(plik.stat().st_mode) == 0o600                          # token: tylko właściciel
        k = w.KlientWektorow(stan, 2.0)
        assert k.dostepny and k.model == MODEL and k.zdrowie()["wymiar"] == 64
        v = k.osadz(["query: kopie stron", "passage: Formularz bez spamu"])
        assert len(v) == 2 and list(v[0]) == pytest.approx(wektor("query: kopie stron"), abs=1e-6)
        assert k.osadz([]) == []
        zly = w.KlientWektorow(stan, 2.0)
        zly.token = "zly"
        assert zly.osadz(["a"]) is None and "401" in zly.blad and zly.zdrowie() is None
        assert k._zapytaj("POST", "/osadz", {"teksty": "nie lista"}) is None and "400" in k.blad
        for zle in ({"teksty": ["a"]}, {"teksty": ["a"], "n": 0}, {"teksty": ["a"], "n": 5, "zakres": "brands/"}):
            assert k._zapytaj("POST", "/szukaj", zle) is None and "400" in k.blad, zle
        assert k._zapytaj("GET", "/inne") is None and "404" in k.blad
        serwer.koder = lambda _t: 1 / 0                                                  # błąd modelu: 500, usługa żyje
        assert k.osadz(["a"]) is None and "500" in k.blad and k.zdrowie() is not None
        serwer.koder = wolny_koder(0.6)
        wolny = w.KlientWektorow(stan, 0.15)
        start = time.perf_counter()
        assert wolny.osadz(["query: x"]) is None and "Timeout" in wolny.blad
        assert time.perf_counter() - start < 0.5                                         # nie czeka na model
        start = time.perf_counter()                                                      # zawieszona usługa: jeden czas
        assert not wolny.dostepny and wolny.osadz(["query: y"]) is None and time.perf_counter() - start < 0.05
        assert modul_wektorow()._Obsluga.timeout == 5 and modul_wektorow().WATKI == 2
        inny = w.KlientWektorow(stan, 2.0)
        inny.model = "inny@1"                                                            # usługa z innym modelem
        serwer.koder = wolny_koder(0)
        assert inny.osadz(["a"]) is None and "inny model" in inny.blad
    assert not plik.exists()                                                             # zatrzymana: bez pliku
    assert not w.KlientWektorow(stan).dostepny and "brak state/wektory.json" in w.KlientWektorow(stan).blad
    martwy = subprocess.run([sys.executable, "-c", "import os; print(os.getpid())"], capture_output=True, text=True)
    stan.mkdir(exist_ok=True)
    plik.write_text(json.dumps({"port": 1, "token": "t", "model": MODEL, "pid": int(martwy.stdout)}), encoding="utf-8")
    k = w.KlientWektorow(stan)
    assert not k.dostepny and k.model == "" and "nie działa (PID" in k.blad and k.osadz(["a"]) is None


def test_ranking_w_usludze_jak_w_procesie(sk):
    """Ranking wektorów w usłudze (POST /szukaj: macierz wektorów indeksu w pamięci usługi; numpy, a bez niego czysty
    Python) daje tę samą listę co liczenie w procesie: ścieżki i kolejność, także przy remisie (ten sam tekst wektora
    w dwóch notatkach: po ścieżce), z zakresem i dla długiego pytania (zdaniami). Indeks z innego katalogu stanu (mózg
    sesji omp z usługą instalacji) liczy ranking sam, bo usługa zna tylko swój indeks."""
    notatka(sk, "brands/acme/oferta", "Oferta", "Acme robi kopie stron co noc.")
    notatka(sk, "brands/acme/kopia oferty", "Oferta", "Acme robi kopie stron co noc.")
    dlugie = ("Przygotuj dla klienta Acme krótki raport o kopiach stron z ostatniego miesiąca i wyślij go rano. "
              "Sprawdź też, czy formularze kontaktowe nie przepuszczają spamu od automatów i botów.\n"
              "To ważne dla kampanii jesiennej, którą zaczynamy w przyszłym tygodniu.")
    ix = w.Indeks(sk)
    inny = w.Indeks(w.Skarbiec(sk.root, sk.stan.parent / "stan-sesji"))
    try:
        for i in (ix, inny):
            i.odswiez()
            i.odswiez_wektory(AtrapaWektorow())
        with usluga_atrapy(sk.stan):
            k = w.KlientWektorow(sk.stan, 5.0)
            z_uslugi = []
            k.najblizsze = lambda *a, _n=k.najblizsze: z_uslugi.append(a) or _n(*a)
            for q in ("jak odstraszyć automaty?", "kopie stron co noc", "oferta Acme", dlugie):
                for zakres in ((), ("brands/acme/", "pojecia/")):
                    wyn = ix.szukaj_wektorami(k, q, zakres=zakres)
                    wzor = ix.szukaj_wektorami(AtrapaWektorow(), q, zakres=zakres)
                    assert wyn and [s for s, _w in wyn] == [s for s, _w in wzor], (q, zakres)
                    assert [x for _s, x in wyn] == pytest.approx([x for _s, x in wzor], abs=1e-5)
                    assert all(w.w_zakresie(s, zakres) for s, _w in wyn)
            remis = ix.szukaj_wektorami(k, "oferta Acme")
            assert [s for s, _w in remis[:2]] == ["brands/acme/kopia oferty", "brands/acme/oferta"] and remis[0][1] == remis[1][1]
            assert len(z_uslugi) == 9 and len(z_uslugi[6][0]) == len(w.zdania_zapytania(dlugie)) > 1
            assert inny.szukaj_wektorami(k, "kopie stron co noc") == inny.szukaj_wektorami(AtrapaWektorow(), "kopie stron co noc")
            assert len(z_uslugi) == 9                                                    # inny indeks: bez /szukaj
    finally:
        ix.zamknij()
        inny.zamknij()


def test_macierz_uslugi_po_zmianie_wektorow(sk):
    """Usługa trzyma wektory indeksu w pamięci: dopisany i usunięty wektor widać w następnym rankingu, a zapis indeksu
    bez zmiany wektorów (znacznik odświeżenia) nie wczytuje ich od nowa. Indeks bez wektorów modelu: None (słowa)."""
    ix = w.Indeks(sk)
    try:
        ix.odswiez()
        with usluga_atrapy(sk.stan) as serwer:
            k = w.KlientWektorow(sk.stan, 5.0)
            assert k.najblizsze(["query: kopie stron"], 5) is None and "bez wektorów" in k.blad
            ix.odswiez_wektory(k)
            pytanie = ["query: kalendarz publikacji postów"]
            assert "pojecia/kalendarz publikacji" not in [s for s, _w in k.najblizsze(pytanie, 30)]
            wczytane = serwer.macierz._wektory
            ix.odswiez()
            assert k.najblizsze(pytanie, 30) and serwer.macierz._wektory is wczytane
            notatka(sk, "pojecia/kalendarz publikacji", "Kalendarz publikacji", "Posty planujemy w kalendarzu publikacji.")
            ix.odswiez()
            ix.odswiez_wektory(k)
            assert k.najblizsze(pytanie, 1)[0][0] == "pojecia/kalendarz publikacji"
            (sk.root / "pojecia" / "kalendarz publikacji.md").unlink()
            ix.odswiez()
            assert "pojecia/kalendarz publikacji" not in [s for s, _w in k.najblizsze(pytanie, 30)]
    finally:
        ix.zamknij()


def test_usluga_bez_trasy_szukaj_to_slowa(sk, monkeypatch):
    """Usługa sprzed trasy /szukaj (po aktualizacji, do restartu usługi) odpowiada na nią 404: ranking None, a szukanie
    idzie słowami jak bez usługi, bez błędu."""
    obsluga = modul_wektorow()._Obsluga
    post = obsluga.do_POST

    def stary_post(self):
        if self.path != "/szukaj":
            return post(self)
        self._odrzuc_tresc()
        self._odpowiedz(404, {"blad": "nieznana ścieżka"})

    monkeypatch.setattr(obsluga, "do_POST", stary_post)
    ix = w.Indeks(sk)
    try:
        ix.odswiez()
        ix.odswiez_wektory(AtrapaWektorow())
        slowa = [r["sciezka"] for r in ix.szukaj("kopie stron co noc")]
        with usluga_atrapy(sk.stan):
            k = w.KlientWektorow(sk.stan, 5.0)
            assert k.najblizsze(["query: kopie stron"], 5) is None and "404" in k.blad
            assert [r["sciezka"] for r in ix.szukaj("kopie stron co noc", wektory=w.KlientWektorow(sk.stan, 5.0))] == slowa
            assert ix.silnik == "slowa" and slowa
    finally:
        ix.zamknij()


def test_cli_indeksuj_szukaj_ocena_status_z_usluga_i_bez(sk, tmp_path, capsys):
    argv = ["--skarbiec", str(sk.root), "--stan", str(sk.stan)]
    assert w.main(argv + ["indeksuj"]) == 0
    assert "usługa wektorów nie działa" in capsys.readouterr().out
    zestaw = tmp_path / "zestaw.json"
    zestaw.write_text(json.dumps([{"pytanie": "jak odstraszyć automaty?", "wzor": ["agenci/jarvo-web/formularz bez spamu"]}],
                                 ensure_ascii=False), encoding="utf-8")
    with usluga_atrapy(sk.stan):
        assert w.main(argv + ["indeksuj"]) == 0
        n = len(_szukane(w.Indeks(sk)))
        assert f"✓ wektory: {n}/{n} notatek ({n} osadzonych" in capsys.readouterr().out
        assert w.main(argv + ["szukaj", "jak odstraszyć automaty?", "--json"]) == 0
        assert json.loads(capsys.readouterr().out)[0]["sciezka"] == "agenci/jarvo-web/formularz bez spamu"
        assert w.main(argv + ["ocena", str(zestaw), "--json"]) == 0
        r = json.loads(capsys.readouterr().out)
        assert r["trafione"] == 1 and r["silniki"] == {"hybryda": 1} and r["pytania"][0]["silnik"] == "hybryda"
        assert w.main(argv + ["ocena", str(zestaw), "--silnik", "slowa"]) == 0
        out = capsys.readouterr().out
        assert "hit@5: 0/1" in out and "silnik: slowa 1" in out
        assert w.main(argv + ["status", "--json"]) == 0
        st = json.loads(capsys.readouterr().out)["wektory"]
        assert st["usluga"] and st["model"] == MODEL and st["wektorow"] == st["notatek"] == n
    assert w.main(argv + ["ocena", str(zestaw), "--json"]) == 0                          # bez usługi: słowa, bez błędu
    assert json.loads(capsys.readouterr().out)["silniki"] == {"slowa": 1}
    assert w.main(argv + ["status"]) == 0
    assert f"wektory: {n}/{n} notatek · usługa: nie działa" in capsys.readouterr().out
