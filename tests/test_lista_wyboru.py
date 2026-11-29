"""Lista do wyboru (skill lista-wyboru, lista.py): plan z zamówienia, model liczony raz na sklep (kolory to warianty),
sprawdzenie kategorii, źródeł, sklepów i linków, wynik ze stemplem tylko po udanym sprawdzeniu. Bez sieci: atrapa HTTP."""

from __future__ import annotations

import io
import json
import urllib.error

import pytest

from conftest import load_script

L = load_script("profiles/jarvo/skills/warsztat/lista-wyboru/scripts/lista.py")
KATEGORIE = "longsleeve,koszulka,bluza,spodenki,spodnie"
SKLEPY = ["Zalando", "Zalando Lounge", "Reserved", "Medicine", "Answear"]


@pytest.fixture
def plik(tmp_path):
    return tmp_path / "out" / "lista-wyboru.json"


@pytest.fixture
def linki_ok(monkeypatch):
    """Każdy link odpowiada 200, chyba że test wpisze inny stan do słownika."""
    stany: dict[str, tuple[str, str]] = {}
    monkeypatch.setattr(L, "status_linku", lambda url, timeout=L.TIMEOUT: stany.get(url, ("ok", "HTTP 200")))
    return stany


def cli(plik, *argv, capsys=None):
    kod = L.main(["--plik", str(plik), *argv])
    out = capsys.readouterr() if capsys else None
    return kod, (out.out if out else ""), (out.err if out else "")


def start(plik, capsys, *extra):
    kod, out, err = cli(plik, "start", "--zlecenie", "30/40 opcji, męskie L, basic z bawełny", "--ile", "10-12",
                        "--kategorie", KATEGORIE, "--zrodla", "Zalando,Zalando Lounge,inne", "--min-zrodel", "4",
                        *extra, capsys=capsys)
    assert kod == 0, err
    return out


def dodaj(plik, capsys, kategoria, sklep, model, link, kolor="", widziane=False):
    argv = ["dodaj", "--kategoria", kategoria, "--sklep", sklep, "--model", model, "--link", link, "--cena", "59,90 zł",
            "--sklad", "100% bawełna", "--rozmiar", "L"]
    argv += ["--kolor", kolor] if kolor else []
    argv += ["--widziane"] if widziane else []
    return cli(plik, *argv, capsys=capsys)


def pelna_lista(plik, capsys, ile=10):
    kat = KATEGORIE.split(",")
    for i in range(ile):
        sklep = SKLEPY[i % len(SKLEPY)]
        kod, _, err = dodaj(plik, capsys, kat[i % len(kat)], sklep, f"Model basic {i}",
                            f"https://{sklep.lower().replace(' ', '-')}.example/p/{i}")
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
                "cena": "199 zł", "sklad": "poliester", "rozmiar": "L"}]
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


def test_dodaj_odrzuca_kategorie_spoza_planu_link_i_model_bez_nazwy(plik, capsys):
    start(plik, capsys)
    kod, _, err = dodaj(plik, capsys, "kurtka", "Zalando", "Kurtka", "https://z.example/k")
    assert kod == 1 and "kategorie z zamówienia" in err
    kod, _, err = dodaj(plik, capsys, "koszulka", "Zalando", "T-shirt", "zalando.pl/t")
    assert kod == 1 and "http" in err
    kod, _, err = dodaj(plik, capsys, "koszulka", "Zalando", "czarny XL", "https://z.example/t")
    assert kod == 1 and "nazwę modelu" in err
    assert dodaj(plik, capsys, "koszulka", "Zalando", "T-shirt A", "https://z.example/t")[0] == 0
    kod, _, err = dodaj(plik, capsys, "koszulka", "Zalando", "T-shirt B", "https://z.example/t")
    assert kod == 1 and "jeden link to jeden model" in err


def test_sprawdz_wylapuje_liste_z_jednego_sklepu(plik, capsys, linki_ok):
    """Lista z jednego sklepu bez spodni i bez Zalando: braki w tabeli, wynik zablokowany."""
    start(plik, capsys)
    for i in range(11):
        assert dodaj(plik, capsys, ["longsleeve", "koszulka", "bluza"][i % 3], "Sinsay", f"Model {i}",
                     f"https://sinsay.example/p/{i}")[0] == 0
    kod, out, _ = cli(plik, "sprawdz", capsys=capsys)
    assert kod == 1 and "NIE PRZESZŁA" in out
    assert "| Każda kategoria z zamówienia | BRAK |" in out and "brak: spodenki, spodnie" in out
    assert "| Każde źródło z zamówienia | BRAK |" in out and "brak: Zalando, Zalando Lounge" in out
    assert "| Różne sklepy: co najmniej 4 | BRAK |" in out
    assert "| Jeden sklep najwyżej na połowie pozycji | BRAK | Sinsay 11 z 11 |" in out
    assert "| Różne modele: 10-12 | OK | 11 |" in out
    kod, _, err = cli(plik, "wynik", capsys=capsys)
    assert kod == 1 and "sprawdz" in err


def test_sprawdz_przechodzi_i_wynik_ma_stempel(plik, capsys, linki_ok):
    start(plik, capsys)
    pelna_lista(plik, capsys, 10)
    kod, out, _ = cli(plik, "sprawdz", capsys=capsys)
    assert kod == 0, out
    assert "PRZESZŁA" in out and "BRAK" not in out
    kod, out, _ = cli(plik, "wynik", capsys=capsys)
    assert kod == 0
    assert out.startswith("Zamówienie: 30/40 opcji, męskie L, basic z bawełny")
    assert "### longsleeve (2)" in out and "### spodnie (2)" in out
    assert out.strip().splitlines()[-1] == ("Lista sprawdzona: 10 pozycji, 5 sklepów, kategorie: longsleeve 2, "
                                            "koszulka 2, bluza 2, spodenki 2, spodnie 2.")
    # stempel, który rozpoznaje panel HQ (hq/plugin/przebiegi.py STEMPEL_LISTY_RE), i link każdej pozycji
    przebiegi = load_script("hq/plugin/przebiegi.py", "jarvo_test_lista_przebiegi")
    assert przebiegi.stempel_listy(out)
    # zmiana po sprawdzeniu: wynik znowu wymaga `sprawdz`
    assert dodaj(plik, capsys, "koszulka", "Answear", "Model basic 0", "https://answear.example/p/0", kolor="biały")[0] == 0
    assert cli(plik, "wynik", capsys=capsys)[0] == 1


def test_za_duzo_pozycji_i_za_malo(plik, capsys, linki_ok):
    start(plik, capsys)
    pelna_lista(plik, capsys, 9)
    kod, out, _ = cli(plik, "sprawdz", capsys=capsys)
    assert kod == 1 and "| Różne modele: 10-12 | BRAK | 9 (brakuje 1) |" in out
    pelna_lista(plik, capsys, 13)          # pierwsze 9 to te same modele: dochodzą 4
    kod, out, _ = cli(plik, "sprawdz", capsys=capsys)
    assert kod == 1 and "13 (o 1 za dużo)" in out


def test_martwy_link_i_sklep_blokujacy_skrypty(plik, capsys, linki_ok):
    start(plik, capsys)
    pelna_lista(plik, capsys, 10)
    linki_ok["https://reserved.example/p/2"] = ("martwy", "HTTP 404")
    linki_ok["https://zalando.example/p/0"] = ("blokuje", "HTTP 403 (sklep blokuje skrypty)")
    kod, out, _ = cli(plik, "sprawdz", capsys=capsys)
    assert kod == 1
    assert "nie działa: #3" in out and "brak `--widziane`: #1" in out
    assert "#3 Reserved: Model basic 2: HTTP 404: https://reserved.example/p/2" in out
    # pozycja oglądana w przeglądarce przechodzi mimo 403; martwy link trzeba wymienić
    assert dodaj(plik, capsys, "longsleeve", "Zalando", "Model basic 0", "https://zalando.example/p/0", widziane=True)[0] == 0
    linki_ok["https://reserved.example/p/2"] = ("ok", "HTTP 200")
    kod, out, _ = cli(plik, "sprawdz", capsys=capsys)
    assert kod == 0 and "(1 sprawdzone w przeglądarce)" in out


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
    sklepy = ["Zalando", "Reserved", "Medicine", "Answear"]
    for i in range(10):
        sklep = sklepy[i % 4]
        assert dodaj(plik, capsys, KATEGORIE.split(",")[i % 5], sklep, f"Model {i}", f"https://{sklep}.example/{i}")[0] == 0
    assert cli(plik, "sprawdz", capsys=capsys)[0] == 0
    kod, out, _ = cli(plik, "wynik", capsys=capsys)
    assert kod == 0 and "Pominięte źródła: Zalando Lounge: wymaga zaproszenia, konta nie ma." in out


def test_start_wymaga_zrodel_i_nie_nadpisuje_listy(plik, capsys):
    kod, _, err = cli(plik, "start", "--zlecenie", "lista", "--ile", "30-40", "--kategorie", "koszulka",
                      "--zrodla", "Zalando,Zalando Lounge,Reserved", "--min-zrodel", "2", capsys=capsys)
    assert kod == 1 and "mniej niż źródeł nazwanych" in err
    start(plik, capsys)
    assert dodaj(plik, capsys, "koszulka", "Zalando", "T-shirt", "https://z.example/t")[0] == 0
    kod, _, err = cli(plik, "start", "--zlecenie", "x", "--ile", "5", "--kategorie", "a", "--zrodla", "b", capsys=capsys)
    assert kod == 1 and "--od-nowa" in err
    assert start(plik, capsys, "--od-nowa").startswith("Plan zapisany")


class _Odp(io.BytesIO):
    def __init__(self, status, url):
        super().__init__(b"")
        self.status, self._url = status, url

    def geturl(self):
        return self._url

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        return False


def test_status_linku_jak_przegladarka(monkeypatch):
    """GET z nagłówkami przeglądarki; 403 to sklep blokujący skrypty, 404 i przekierowanie na stronę główną to brak
    produktu, brak odpowiedzi to martwy link."""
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
        return _Odp(200, url)

    monkeypatch.setattr(L.urllib.request, "urlopen", urlopen)
    assert L.status_linku("https://sklep.example/p/1") == ("ok", "HTTP 200")
    assert L.status_linku("https://sklep.example/p/403")[0] == "blokuje"
    assert L.status_linku("https://sklep.example/p/404") == ("martwy", "HTTP 404")
    assert L.status_linku("https://sklep.example/p/znikl")[0] == "martwy"
    assert L.status_linku("https://sklep.example/p/cisza") == ("martwy", "nie odpowiada (TimeoutError)")
    assert all("Chrome/" in ua and t == L.TIMEOUT for _, ua, t in zapytania)
