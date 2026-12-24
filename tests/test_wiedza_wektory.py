"""Wektory skarbca (docs/WIEDZA.md §7, W4) na atrapie osadzania: wektory w state/wiedza.db przyrostowo i od nowa przy
zmianie modelu, szukanie wektorami z powrotem do słów (brak usługi, czas), aliasy z frontmattera, długie pytania
zdaniami, usługa HTTP z tokenem (wiedza/wektory.py z atrapą zamiast modelu) i jej ranking (/szukaj) zgodny z liczeniem
w procesie, CLI `indeksuj`, `szukaj`, `ocena`."""
import os
import stat
import time

import pytest

import wiedza_lib as w  # noqa: E402
from sqlite_wiedzy import polaczenie  # noqa: E402
from atrapa_wektorow import MODEL, AtrapaWektorow, wektor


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


class _AtrapaZPomiarem(AtrapaWektorow):
    """Atrapa wektorów zapisująca czas każdego wywołania osadz (przerwy między paczkami)."""

    def __init__(self, *args, **kwargs):
        super().__init__(*args, **kwargs)
        self.czasy = []

    def osadz(self, teksty, czas_s=None):
        self.czasy.append(time.perf_counter())
        return super().osadz(teksty, czas_s=czas_s)


def _szukane(ix):
    with polaczenie(ix) as db:
        return {r[0] for r in db.execute("SELECT sciezka FROM pliki").fetchall()
                if not r[0].startswith(w.POZA_WYSZUKIWANIEM)}


def test_wektory_przyrostowo_i_pelne_przeliczenie_przy_innym_modelu(sk):
    ix = w.Indeks(sk)
    try:
        ix.odswiez()
        a = AtrapaWektorow()
        r = ix.odswiez_wektory(a)
        szukane = _szukane(ix)
        assert r["nowe"] == r["wektorow"] == r["notatek"] == len(szukane) and not r["przerwane"]
        with polaczenie(ix) as db:
            wiersze = db.execute("SELECT sciezka, model, length(wektor), hash FROM wektory").fetchall()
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
        with polaczenie(ix) as db:
            mtime = db.execute("SELECT mtime FROM wektory WHERE sciezka = 'pojecia/kopie stron'").fetchone()[0]
        assert mtime == p.stat().st_mtime
        notatka(sk, "pojecia/kopie stron", "Kopie stron", "Kopie stron klientów robimy co noc i trzymamy 60 dni.")
        ix.odswiez()
        assert ix.odswiez_wektory(a)["nowe"] == 1 and [len(x) for x in a.wywolania] == [1]
        p.unlink()
        ix.odswiez()
        assert ix.odswiez_wektory(a)["wektorow"] == len(szukane) - 1
        r = ix.odswiez_wektory(AtrapaWektorow(model="atrapa-e5@2"))         # inny model: wszystko od nowa
        assert r["usuniete"] == len(szukane) - 1 and r["nowe"] == r["wektorow"] == len(szukane) - 1
        with polaczenie(ix) as db:
            modele = {x[0] for x in db.execute("SELECT DISTINCT model FROM wektory").fetchall()}
        assert modele == {"atrapa-e5@2"}
        paczka = w.WEKTORY_PACZKA
        for i in range(2 * paczka - (len(szukane) - 1)):                        # dwie pełne paczki notatek
            notatka(sk, f"pojecia/paczka {i}", f"Paczka {i}", f"Notatka testowa paczki numer {i}.")
        ix.odswiez()
        assert len(_szukane(ix)) == 2 * paczka
        r = ix.odswiez_wektory(AtrapaWektorow(model="atrapa-e5@3", padnij_po=1))   # usługa pada w trakcie
        assert r["przerwane"] and r["nowe"] == paczka and r["wektorow"] == paczka and r["notatek"] == 2 * paczka
        assert ix.odswiez_wektory(None) == {"model": "", "nowe": 0, "usuniete": 0, "wektorow": 0, "notatek": 0,
                                            "przerwane": True}
        przerwa_s = 0.2
        mierz = _AtrapaZPomiarem(model="atrapa-e5@4")
        r = ix.odswiez_wektory(mierz, przerwa_s=przerwa_s)                     # nadrabianie w usłudze: z przerwami
        assert r["nowe"] == r["notatek"] == 2 * paczka
        assert [len(x) for x in mierz.wywolania] == [paczka, paczka]
        assert len(mierz.czasy) == 2 and mierz.czasy[1] - mierz.czasy[0] >= przerwa_s * 0.75
    finally:
        ix.zamknij()


def test_sekcje_nie_maskuja_brakujacego_wektora(sk):
    ix = w.Indeks(sk)
    try:
        ix.odswiez()
        ix.odswiez_wektory(AtrapaWektorow())
        n = len(_szukane(ix))
        with polaczenie(ix) as db:
            db.execute("INSERT INTO sekcje(sciezka,rodzic,mtime,rozmiar) VALUES ('pojecia/kopie stron#termin','pojecia/kopie stron',1,10)")
            db.execute("INSERT INTO wektory SELECT 'pojecia/kopie stron#termin',hash,model,wektor,1,10 FROM wektory LIMIT 1")
            db.execute("DELETE FROM wektory WHERE sciezka='pojecia/kopie stron'")
        assert w.pokrycie_wektorow(ix, MODEL) == (n, n + 1)
        assert w.pokrycie_wektorow(ix, 'inny') == (0, n + 1)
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


def test_przypomnienie_bez_uslugi_wektorow_stawia_temat_przed_wzmianka(sk):
    notatka(sk, "projekty/atlas zdjęć", "Atlas zdjęć", "Archiwum rodzinne.", "Skany i odbitki. " * 60)
    notatka(sk, "projekty/katalog", "Katalog", "Spis zleceń.", "atlas zdjęć " * 40)
    ix = w.Indeks(sk)
    try:
        ix.odswiez()
        przyp = w.notatki_przypomnienia(ix, "gdzie jest atlas zdjęć", wektory=AtrapaWektorow(padnij=True))
        assert ix.silnik == "slowa" and przyp[0]["sciezka"] == "projekty/atlas zdjęć"
    finally:
        ix.zamknij()


def test_ksiega_bledow_w_przypomnieniu_tylko_przy_mocnym_trafieniu(sk):
    blad = "bledy/limit zapytań api"
    notatka(sk, blad, "Limit zapytań API", "Limit zapytań API zatrzymuje serię: czekasz, zamiast ponawiać.", typ="blad")
    ix = w.Indeks(sk)
    try:
        ix.odswiez()
        a = AtrapaWektorow()
        ix.odswiez_wektory(a)

        def przypomniane(q):
            return [r["sciezka"] for r in w.notatki_przypomnienia(ix, q, limit=10, wektory=a)]

        assert blad in [r["sciezka"] for r in ix.szukaj("kopie stron", wektory=a, limit=10)]
        assert "pojecia/kopie stron" in przypomniane("kopie stron") and blad not in przypomniane("kopie stron")
        assert przypomniane("limit zapytań api")[0] == blad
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
    with polaczenie(ix) as db:
        db.execute("DELETE FROM aliasy")
        db.execute("DELETE FROM meta WHERE klucz = 'wersja'")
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
