"""Lista do wyboru (skill lista-wyboru, lista.py): plan z zamówienia, model liczony raz na sklep (kolory to warianty),
grupy sklepów (LPP, Inditex, H&M) jako jeden sklep, podłoga 15 sklepów przy „inne”, skład z procentami potwierdzony
stroną albo przeglądarką, sprawdzenie kategorii, źródeł i linków, wynik ze stemplem tylko po udanym sprawdzeniu.
Bez sieci: atrapa HTTP."""

from __future__ import annotations

import io
import json
import urllib.error

import pytest

from conftest import load_script

L = load_script("profiles/jarvo/skills/warsztat/lista-wyboru/scripts/lista.py")
KATEGORIE = "longsleeve,koszulka,bluza,spodenki,spodnie"
# 16 niezależnych sklepów albo grup (Reserved = LPP, Zara = Inditex, H&M = H&M)
SKLEPY = ["Zalando", "Zalando Lounge", "Reserved", "Zara", "H&M", "Medicine", "Answear", "Uniqlo", "Diverse", "4F",
          "Big Star", "Pako Lorente", "Vistula", "Bytom", "Lancerto", "Wolczanka"]
STRONA = "<ul><li>Skład: 100% bawełna</li></ul>"


@pytest.fixture
def plik(tmp_path):
    return tmp_path / "out" / "lista-wyboru.json"


@pytest.fixture
def linki_ok(monkeypatch):
    """Każdy link odpowiada 200 ze stroną „100% bawełna”, chyba że test wpisze inny stan do słownika."""
    stany: dict[str, tuple[str, str, str]] = {}
    monkeypatch.setattr(L, "status_linku", lambda url, timeout=L.TIMEOUT: stany.get(url, ("ok", "HTTP 200", STRONA)))
    return stany


def cli(plik, *argv, capsys=None):
    kod = L.main(["--plik", str(plik), *argv])
    out = capsys.readouterr() if capsys else None
    return kod, (out.out if out else ""), (out.err if out else "")


def start(plik, capsys, *extra, zrodla="Zalando,Zalando Lounge,inne", ile="16-20"):
    kod, out, err = cli(plik, "start", "--zlecenie", "30/40 opcji, męskie L, basic z bawełny", "--ile", ile,
                        "--kategorie", KATEGORIE, "--zrodla", zrodla, *extra, capsys=capsys)
    assert kod == 0, err
    return out


def link(sklep, i):
    return f"https://{''.join(c for c in sklep.lower() if c.isalnum())}.example/p/{i}"


def dodaj(plik, capsys, kategoria, sklep, model, url, kolor="", widziane=False, sklad="100% bawełna"):
    argv = ["dodaj", "--kategoria", kategoria, "--sklep", sklep, "--model", model, "--link", url, "--cena", "59,90 zł",
            "--sklad", sklad, "--rozmiar", "L"]
    argv += ["--kolor", kolor] if kolor else []
    argv += ["--widziane"] if widziane else []
    return cli(plik, *argv, capsys=capsys)


def pelna_lista(plik, capsys, ile=16, sklepy=SKLEPY):
    kat = KATEGORIE.split(",")
    for i in range(ile):
        sklep = sklepy[i % len(sklepy)]
        kod, _, err = dodaj(plik, capsys, kat[i % len(kat)], sklep, f"Model basic {i}", link(sklep, i))
        assert kod == 0, err


def test_kolory_jednego_modelu_to_jedna_pozycja(plik, capsys):
    """29.11: kilka kolorów jednego longsleeve'a z jednego sklepu Jarvo policzył jako osobne pozycje."""
    start(plik, capsys)
    assert dodaj(plik, capsys, "longsleeve", "Sinsay", "Longsleeve basic", "https://s.example/a", kolor="czarny")[0] == 0
    kod, out, _ = dodaj(plik, capsys, "longsleeve", "sinsay.com", "Longsleeve basic biały", "https://s.example/b", kolor="biały")
    assert kod == 0 and "Ten sam model co pozycja #1" in out and "kolor biały" in out
    kod, out, _ = dodaj(plik, capsys, "Longsleevy", "SINSAY", "Longsleeve Basic", "https://s.example/c", kolor="Szary melanż")
    assert kod == 0 and "#1" in out
    plan = json.loads(plik.read_text(encoding="utf-8"))
    assert len(plan["pozycje"]) == 1 and plan["pozycje"][0]["kolory"] == ["czarny", "biały", "Szary melanż"]
    # ten sam model w innym sklepie to osobna oferta
    assert dodaj(plik, capsys, "longsleeve", "Zalando", "Longsleeve basic", "https://z.example/a")[0] == 0
    assert len(json.loads(plik.read_text(encoding="utf-8"))["pozycje"]) == 2


def test_dodaj_wiele_z_pliku_jsonl(plik, capsys, tmp_path):
    """Podagenci zbierają pozycje sklepu do pliku JSONL, a Jarvo dodaje je jednym wywołaniem."""
    start(plik, capsys)
    wiersze = [{"kategoria": "koszulka", "sklep": "Zalando", "model": "Tee A", "link": "https://z.example/a",
                "cena": "49 zł", "sklad": "100% bawełna", "rozmiar": "L", "kolor": "czarny"},
               {"kategoria": "koszulka", "sklep": "Zalando", "model": "Tee A biały", "link": "https://z.example/a2",
                "cena": "49 zł", "sklad": "100% bawełna", "rozmiar": "L", "kolor": "biały", "widziane": True},
               {"kategoria": "kurtka", "sklep": "Zalando", "model": "Kurtka", "link": "https://z.example/k",
                "cena": "199 zł", "sklad": "100% bawełna", "rozmiar": "L"}]
    jsonl = tmp_path / "zalando.jsonl"
    jsonl.write_text("\n".join(json.dumps(w, ensure_ascii=False) for w in wiersze) + "\nto nie json\n", encoding="utf-8")
    kod, out, _ = cli(plik, "dodaj", "--z-pliku", str(jsonl), capsys=capsys)
    assert kod == 1
    assert "Pozycja #1" in out and "Ten sam model co pozycja #1" in out
    assert "Linia 3: błąd:" in out and "Linia 4: błąd:" in out
    plan = json.loads(plik.read_text(encoding="utf-8"))
    assert len(plan["pozycje"]) == 1 and plan["pozycje"][0]["kolory"] == ["czarny", "biały"]
    assert plan["pozycje"][0]["widziane"] is True
    kod, _, err = cli(plik, "dodaj", "--kategoria", "koszulka", capsys=capsys)
    assert kod == 1 and "--sklep" in err


def test_dodaj_odrzuca_kategorie_link_model_i_sklad(plik, capsys):
    start(plik, capsys)
    kod, _, err = dodaj(plik, capsys, "kurtka", "Zalando", "Kurtka", "https://z.example/k")
    assert kod == 1 and "kategorie z zamówienia" in err
    kod, _, err = dodaj(plik, capsys, "koszulka", "Zalando", "T-shirt", "zalando.pl/t")
    assert kod == 1 and "http" in err
    kod, _, err = dodaj(plik, capsys, "koszulka", "Zalando", "czarny XL", "https://z.example/t")
    assert kod == 1 and "nazwę modelu" in err
    # 29.11: skład wpisany z kategorii („bawełna”) zamiast z karty produktu
    kod, _, err = dodaj(plik, capsys, "koszulka", "Zalando", "T-shirt", "https://z.example/t", sklad="bawełna")
    assert kod == 1 and "bez procentów" in err
    kod, _, err = dodaj(plik, capsys, "koszulka", "Zalando", "T-shirt", "https://z.example/t",
                        sklad="60% bawełna, 40% poliester")
    assert kod == 1 and "60% bawełny" in err and "co najmniej 95% bawełny" in err
    assert dodaj(plik, capsys, "koszulka", "Zalando", "T-shirt A", "https://z.example/t",
                 sklad="Bawełna 96%, elastan 4%")[0] == 0
    kod, _, err = dodaj(plik, capsys, "koszulka", "Zalando", "T-shirt B", "https://z.example/t")
    assert kod == 1 and "jeden link to jeden model" in err


def test_sklad_procenty_w_obu_kierunkach():
    assert L.sklad_procenty("95% bawełna, 5% elastan") == {"bawelna": {95.0}, "elastan": {5.0}}
    assert L.sklad_procenty("Bawełna 60% Poliester 40%") == {"bawelna": {60.0}, "poliester": {40.0}}
    assert L.sklad_procenty("Materiał: 100 % Cotton") == {"bawelna": {100.0}}
    assert L.sklad_procenty("-30% taniej, darmowa dostawa") == {}
    strona = '<script>{"sklad":"60% bawe\\u0142na, 40% poliester"}</script>'
    assert L.sklad_procenty(L.tekst_strony(strona)) == {"bawelna": {60.0}, "poliester": {40.0}}


def test_sprawdz_wylapuje_liste_z_jednego_sklepu(plik, capsys, linki_ok):
    """Lista z jednego sklepu bez spodni i bez Zalando: braki w tabeli, wynik zablokowany."""
    start(plik, capsys)
    for i in range(17):
        assert dodaj(plik, capsys, ["longsleeve", "koszulka", "bluza"][i % 3], "Sinsay", f"Model {i}",
                     f"https://sinsay.example/p/{i}")[0] == 0
    kod, out, _ = cli(plik, "sprawdz", capsys=capsys)
    assert kod == 1 and "NIE PRZESZŁA" in out
    assert "| Każda kategoria z zamówienia | BRAK |" in out and "brak: spodenki, spodnie" in out
    assert "| Każde źródło z zamówienia | BRAK |" in out and "brak: Zalando, Zalando Lounge" in out
    assert "| Różne sklepy (grupa to jeden): co najmniej 15 | BRAK | 1: LPP (Sinsay) 17 |" in out
    assert "| Jedna grupa najwyżej na 25% pozycji | BRAK | LPP (Sinsay) 17 z 17 (limit 4) |" in out
    assert "| Różne modele: 16-20 | OK | 17 |" in out
    kod, _, err = cli(plik, "wynik", capsys=capsys)
    assert kod == 1 and "sprawdz" in err


def test_cztery_sklepy_lpp_to_jedna_grupa(plik, capsys, linki_ok):
    """19:45: lista przeszła z House, Reserved, Cropp i Sinsay, a to jedna grupa (LPP)."""
    start(plik, capsys, zrodla="Reserved,House,Cropp,Sinsay", ile="12")
    pelna_lista(plik, capsys, 12, sklepy=["Reserved", "House", "Cropp", "Sinsay"])
    kod, out, _ = cli(plik, "sprawdz", capsys=capsys)
    assert kod == 1
    assert "| Różne sklepy (grupa to jeden): co najmniej 4 | BRAK | 1: LPP (Reserved, House, Cropp, Sinsay) 12 |" in out
    assert "| Jedna grupa najwyżej na 25% pozycji | BRAK |" in out
    assert "| Każde źródło z zamówienia | OK |" in out
    assert L.grupa("Pull&Bear") == L.grupa("zara.com") == "Inditex" and L.grupa("H&M") == L.grupa("COS") == "H&M"
    assert L.grupa("Zalando") == "zalando"


def test_sprawdz_przechodzi_i_wynik_ma_stempel(plik, capsys, linki_ok):
    start(plik, capsys)
    pelna_lista(plik, capsys, 16)
    kod, out, _ = cli(plik, "sprawdz", capsys=capsys)
    assert kod == 0, out
    assert "PRZESZŁA" in out and "BRAK" not in out
    assert "| Skład: co najmniej 95% bawełny, potwierdzony | OK | 16 potwierdzone na stronie, 0 z przeglądarki |" in out
    kod, out, _ = cli(plik, "wynik", capsys=capsys)
    assert kod == 0
    assert out.startswith("Zamówienie: 30/40 opcji, męskie L, basic z bawełny")
    assert "### longsleeve (4)" in out and "### spodnie (3)" in out
    assert out.strip().splitlines()[-1] == ("Lista sprawdzona: 16 pozycji, 16 sklepów, kategorie: longsleeve 4, "
                                            "koszulka 3, bluza 3, spodenki 3, spodnie 3.")
    # stempel, który rozpoznaje panel HQ (hq/plugin/przebiegi.py STEMPEL_LISTY_RE), i link każdej pozycji
    przebiegi = load_script("hq/plugin/przebiegi.py", "jarvo_test_lista_przebiegi")
    assert przebiegi.stempel_listy(out)
    # zmiana po sprawdzeniu: wynik znowu wymaga `sprawdz`
    assert dodaj(plik, capsys, "longsleeve", "Zalando", "Model basic 0", link("Zalando", 0), kolor="biały")[0] == 0
    assert cli(plik, "wynik", capsys=capsys)[0] == 1


def test_za_duzo_pozycji_i_za_malo(plik, capsys, linki_ok):
    start(plik, capsys)
    pelna_lista(plik, capsys, 15)
    kod, out, _ = cli(plik, "sprawdz", capsys=capsys)
    assert kod == 1 and "| Różne modele: 16-20 | BRAK | 15 (brakuje 1) |" in out
    pelna_lista(plik, capsys, 21)          # pierwsze 15 to te same modele: dochodzi 6
    kod, out, _ = cli(plik, "sprawdz", capsys=capsys)
    assert kod == 1 and "21 (o 1 za dużo)" in out


def test_martwy_link_i_sklep_blokujacy_skrypty(plik, capsys, linki_ok):
    start(plik, capsys)
    pelna_lista(plik, capsys, 16)
    linki_ok[link("Reserved", 2)] = ("martwy", "HTTP 404", "")
    linki_ok[link("Zalando", 0)] = ("blokuje", "HTTP 403 (sklep blokuje skrypty)", "")
    kod, out, _ = cli(plik, "sprawdz", capsys=capsys)
    assert kod == 1
    assert "nie działa: #3" in out and "brak `--widziane`: #1" in out
    assert f"#3 Reserved: Model basic 2: HTTP 404: {link('Reserved', 2)}" in out
    assert "niepotwierdzony: #1, #3" in out
    # pozycja oglądana w przeglądarce przechodzi mimo 403 (link i skład z karty produktu); martwy link trzeba wymienić
    assert dodaj(plik, capsys, "longsleeve", "Zalando", "Model basic 0", link("Zalando", 0), widziane=True)[0] == 0
    linki_ok[link("Reserved", 2)] = ("ok", "HTTP 200", STRONA)
    kod, out, _ = cli(plik, "sprawdz", capsys=capsys)
    assert kod == 0 and "(1 sprawdzone w przeglądarce)" in out and "15 potwierdzone na stronie, 1 z przeglądarki" in out


def test_sklad_niezgodny_ze_strona(plik, capsys, linki_ok):
    """19:45: „100% bawełna” wpisane na ślepo, a na stronie produktu dużo poliestru."""
    start(plik, capsys)
    pelna_lista(plik, capsys, 16)
    linki_ok[link("Zara", 3)] = ("ok", "HTTP 200", "<p>Skład</p><p>60% bawełna, 40% poliester</p>")
    kod, out, _ = cli(plik, "sprawdz", capsys=capsys)
    assert kod == 1 and "skład nie zgadza się ze stroną: #4" in out
    assert "a strona pokazuje 60% bawelna, 40% poliester" in out
    # przeglądarka nie zmienia tego, co pokazuje strona
    assert dodaj(plik, capsys, "koszulka", "Zara", "Model basic 3", link("Zara", 3), widziane=True)[0] == 0
    assert cli(plik, "sprawdz", capsys=capsys)[0] == 1


def test_sklad_bez_strony_tylko_z_widziane(plik, capsys, linki_ok):
    start(plik, capsys)
    pelna_lista(plik, capsys, 16)
    linki_ok[link("H&M", 4)] = ("ok", "HTTP 200", "<div id='app'></div><script src='app.js'></script>")
    kod, out, _ = cli(plik, "sprawdz", capsys=capsys)
    assert kod == 1 and "niepotwierdzony: #5" in out and "składu nie ma w kodzie strony" in out
    assert dodaj(plik, capsys, "spodenki", "H&M", "Model basic 4", link("H&M", 4), widziane=True)[0] == 0
    assert cli(plik, "sprawdz", capsys=capsys)[0] == 0


def test_pomin_zrodlo_tylko_z_prawdziwym_powodem(plik, capsys, linki_ok):
    """„Zajęłoby dziesiątki kroków” (29.11) nie jest powodem pominięcia źródła."""
    start(plik, capsys)
    kod, _, err = cli(plik, "pomin", "--zrodlo", "Zalando", "--powod", "zajęłoby dziesiątki kroków w przeglądarce",
                      capsys=capsys)
    assert kod == 1 and "nie są powodem" in err
    kod, _, err = cli(plik, "pomin", "--zrodlo", "Reserved", "--powod", "sklep nie działa od rana, błąd 500", capsys=capsys)
    assert kod == 1 and "nie jest źródłem nazwanym" in err
    kod, out, _ = cli(plik, "pomin", "--zrodlo", "zalando lounge", "--powod", "wymaga zaproszenia, konta nie ma",
                      capsys=capsys)
    assert kod == 0 and "Zalando Lounge" in out
    pelna_lista(plik, capsys, 16, sklepy=[s for s in SKLEPY if s != "Zalando Lounge"])
    assert cli(plik, "sprawdz", capsys=capsys)[0] == 0
    kod, out, _ = cli(plik, "wynik", capsys=capsys)
    assert kod == 0 and "Pominięte źródła: Zalando Lounge: wymaga zaproszenia, konta nie ma." in out


def test_start_podloga_sklepow_i_material(plik, capsys):
    kod, _, err = cli(plik, "start", "--zlecenie", "lista", "--ile", "30-40", "--kategorie", "koszulka",
                      "--zrodla", "Zalando,Zalando Lounge,Reserved", "--min-zrodel", "2", capsys=capsys)
    assert kod == 1 and "mniej niż źródeł nazwanych" in err
    # „inne” w zamówieniu: co najmniej 15 sklepów albo grup
    kod, _, err = cli(plik, "start", "--zlecenie", "lista", "--ile", "30-40", "--kategorie", "koszulka",
                      "--zrodla", "Zalando,Zalando Lounge,inne", "--min-zrodel", "5", capsys=capsys)
    assert kod == 1 and "co najmniej 15 różnych sklepów" in err
    out = start(plik, capsys)
    assert "różnych sklepów co najmniej 15" in out and "Materiał: co najmniej 95% bawełny" in out
    plan = json.loads(plik.read_text(encoding="utf-8"))
    assert plan["min_zrodel"] == 15 and plan["material"] == {"wlokno": "bawelna", "min": 95.0}
    assert dodaj(plik, capsys, "koszulka", "Zalando", "T-shirt", "https://z.example/t")[0] == 0
    kod, _, err = cli(plik, "start", "--zlecenie", "x", "--ile", "5", "--kategorie", "a", "--zrodla", "b", capsys=capsys)
    assert kod == 1 and "--od-nowa" in err
    out = start(plik, capsys, "--od-nowa", "--min-procent", "90")
    assert "co najmniej 90% bawełny" in out
    # zamówienie bez materiału: skład bez wymogu procentów
    kod, _, _ = cli(plik, "start", "--od-nowa", "--zlecenie", "20 ofert butów", "--ile", "20", "--kategorie", "buty",
                    "--zrodla", "Zalando", capsys=capsys)
    assert kod == 0 and json.loads(plik.read_text(encoding="utf-8"))["material"] is None


class _Odp(io.BytesIO):
    def __init__(self, status, url, tresc=b""):
        super().__init__(tresc)
        self.status, self._url = status, url

    def geturl(self):
        return self._url

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        return False


def test_status_linku_jak_przegladarka(monkeypatch):
    """GET z nagłówkami przeglądarki i treścią strony; 403 to sklep blokujący skrypty, 404 i przekierowanie na stronę
    główną to brak produktu, brak odpowiedzi to martwy link."""
    zapytania = []

    def urlopen(req, timeout):
        zapytania.append((req.full_url, req.get_header("User-agent"), timeout))
        url = req.full_url
        if url.endswith("/403"):
            raise urllib.error.HTTPError(url, 403, "Forbidden", {}, None)
        if url.endswith("/404"):
            raise urllib.error.HTTPError(url, 404, "Not Found", {}, None)
        if url.endswith("/znikl"):
            return _Odp(200, "https://sklep.example/")
        if url.endswith("/cisza"):
            raise urllib.error.URLError(TimeoutError("timed out"))
        return _Odp(200, url, "<li>95% bawełna, 5% elastan</li>".encode())

    monkeypatch.setattr(L.urllib.request, "urlopen", urlopen)
    assert L.status_linku("https://sklep.example/p/1") == ("ok", "HTTP 200", "<li>95% bawełna, 5% elastan</li>")
    assert L.status_linku("https://sklep.example/p/403")[0] == "blokuje"
    assert L.status_linku("https://sklep.example/p/404")[:2] == ("martwy", "HTTP 404")
    assert L.status_linku("https://sklep.example/p/znikl")[0] == "martwy"
    assert L.status_linku("https://sklep.example/p/cisza")[:2] == ("martwy", "nie odpowiada (TimeoutError)")
    assert all("Chrome/" in ua and t == L.TIMEOUT for _, ua, t in zapytania)


def test_linia_na_duze_rozmiary_odrzucona_gdy_zamowienie_jej_nie_chce(plik, capsys):
    """29.11: „Men Plus BERMUDA … up to 8 XL” trafiło na listę jako zwykłe L."""
    start(plik, capsys)
    for model, url in (("Men Plus Spodnie dresowe", "https://www.zalando.pl/men-plus-spodnie-m8n22e01t-k11.html"),
                       ("Szorty BERMUDA", "https://www.zalando.pl/men-plus-bermuda-stomach-fit-up-to-8-xl-szorty.html"),
                       ("Koszulka Big & Tall", "https://sklep.example/p/1")):
        kod, _, err = dodaj(plik, capsys, "spodnie", "Zalando", model, url)
        assert kod == 1 and "duże rozmiary" in err, model
    kod, _, err = dodaj(plik, capsys, "spodnie", "Zalando", "Pier One Spodnie dresowe", "https://www.zalando.pl/pier-one-spodnie.html")
    assert kod == 0, err
