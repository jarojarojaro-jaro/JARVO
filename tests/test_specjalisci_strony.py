"""Wiarygodność narzędzi Weba, Łowcy, Sherlocka i Ads oraz skryptów zgody, listy zakupów i pakietu misji: awaria źródła
to błąd z przyczyną, a nie pusty albo stary wynik. Bez internetu: serwer HTTP na tym komputerze i pliki lokalne."""

from __future__ import annotations

import http.server
import json
import os
import socket
import subprocess
import sys
import threading
import time
import zipfile
from pathlib import Path

import pytest

from conftest import REPO, load_script
from test_przegladarki_natywnie import AUDIT, npm, program, wywolania  # noqa: F401  (npm: atrapy narzędzi audytu)

for p in ("jarvo-ads", "jarvo-lowca"):
    sys.path.insert(0, str(REPO / "profiles" / p / "scripts"))

import eksport  # noqa: E402
import leady  # noqa: E402
import lowca_lib as ll  # noqa: E402
import przetargi  # noqa: E402
import strona  # noqa: E402

odcisk = load_script("scripts/odcisk.py")
pack = load_script("profiles/jarvo/scripts/pack.py")
lista = load_script("profiles/jarvo/skills/warsztat/lista-wyboru/scripts/lista.py")
seo = load_script("profiles/jarvo-web/scripts/seo_check.py")
ix = load_script("profiles/jarvo-web/scripts/indexnow.py")
SOURCES = REPO / "profiles/jarvo-sherlock/scripts/sources.py"


@pytest.fixture
def serwer():
    """`serwer(funkcja)` → adres; funkcja(ścieżka, numer żądania) → (kod, typ, treść)."""
    uruchomione = []

    def start(odpowiedz):
        class H(http.server.BaseHTTPRequestHandler):
            zadania: list[str] = []

            def do_GET(self):
                H.zadania.append(self.path)
                n = int(self.headers.get("Content-Length") or 0)
                self.rfile.read(n)
                kod, typ, tresc = odpowiedz(self.path, len(H.zadania))
                self.send_response(kod)
                self.send_header("Content-Type", typ)
                self.send_header("Content-Length", str(len(tresc)))
                self.end_headers()
                self.wfile.write(tresc)

            do_POST = do_GET

            def log_message(self, *a):
                pass

        srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), H)
        threading.Thread(target=srv.serve_forever, daemon=True).start()
        uruchomione.append(srv)
        return f"http://127.0.0.1:{srv.server_port}", H.zadania

    yield start
    for srv in uruchomione:
        srv.shutdown()
        srv.server_close()


# ------------------------------------------------------------------ zgoda na wdrożenie (odcisk.py)

def test_pusty_odcisk_ze_zgody_niczego_nie_potwierdza(tmp_path, capsys):
    (tmp_path / "strona.html").write_text("po zgodzie", encoding="utf-8")
    plik = str(tmp_path / "strona.html")
    for zgoda in ("", "   ", "000000000000"):
        assert odcisk.main([plik, "--sprawdz", zgoda]) == 1, repr(zgoda)
        assert "potrzebna nowa zgoda" in capsys.readouterr().out
    assert odcisk.main([plik, "--sprawdz", odcisk.odcisk([Path(plik)])[0]]) == 0


@pytest.mark.wymaga_symlinku
def test_odcisk_obejmuje_pliki_za_dowiazaniem_do_katalogu(tmp_path, capsys):
    paczka, wspolne = tmp_path / "dist", tmp_path / "wspolne"
    paczka.mkdir()
    wspolne.mkdir()
    (paczka / "index.html").write_text("a", encoding="utf-8")
    (wspolne / "koszyk.js").write_text("cena=10", encoding="utf-8")
    (paczka / "js").symlink_to(wspolne, target_is_directory=True)
    (paczka / "nic").symlink_to(tmp_path / "nie-ma")                      # donikąd: nie ma czego wdrożyć
    zgoda, n = odcisk.odcisk([paczka])
    assert n == 2 and odcisk.main([str(paczka), "--sprawdz", zgoda]) == 0
    (wspolne / "koszyk.js").write_text("cena=99", encoding="utf-8")
    assert odcisk.main([str(paczka), "--sprawdz", zgoda]) == 1            # zmiana za dowiązaniem = nowa zgoda
    (wspolne / "petla").symlink_to(paczka, target_is_directory=True)
    with pytest.raises(SystemExit, match="petla"):
        odcisk.odcisk([paczka])


@pytest.mark.posix_only
@pytest.mark.parametrize("prawa", [0o000, 0o444], ids=["nie-widac-nazw", "widac-nazwy-bez-plikow"])
def test_nieczytelny_katalog_nie_daje_odcisku(tmp_path, prawa):
    paczka = tmp_path / "dist"
    zamkniety = paczka / "zamkniety"
    zamkniety.mkdir(parents=True)
    (paczka / "index.html").write_text("a", encoding="utf-8")
    (zamkniety / "koszyk.js").write_text("b", encoding="utf-8")
    pelny = odcisk.odcisk([paczka])[0]
    zamkniety.chmod(prawa)
    try:
        if os.access(zamkniety / "koszyk.js", os.R_OK):
            pytest.skip("root czyta wszystko")
        r = subprocess.run([sys.executable, str(REPO / "scripts/odcisk.py"), str(paczka), "--sprawdz", pelny],
                           capture_output=True, text=True, encoding="utf-8")
    finally:
        zamkniety.chmod(0o755)
    assert r.returncode == 1 and "zamkniety" in r.stderr and "Traceback" not in r.stderr and not r.stdout


# ------------------------------------------------------------------ pakiet misji i lista zakupów

@pytest.mark.parametrize("data", [0, 315532800 - 86400 * 40], ids=["1970", "1979"])
def test_pakiet_misji_z_plikiem_sprzed_1980(tmp_path, capsys, data):
    out = tmp_path / "misja" / "rynek" / "out"
    out.mkdir(parents=True)
    (out / "RAPORT.md").write_text("# Raport", encoding="utf-8")
    (out / "nowy.txt").write_text("x", encoding="utf-8")
    os.utime(out / "RAPORT.md", (data, data))
    assert pack.main([str(tmp_path / "misja"), "--out", str(tmp_path / "wynik")]) == 0
    with zipfile.ZipFile(tmp_path / "wynik" / "pakiet.zip") as z:
        assert z.testzip() is None and z.read("pakiet/rynek/RAPORT.md") == b"# Raport"
        assert z.getinfo("pakiet/rynek/RAPORT.md").date_time[:3] == (1980, 1, 1)
        assert z.getinfo("pakiet/rynek/nowy.txt").date_time[0] >= 2026


def test_poprawiony_sklad_zastepuje_stary_i_wymaga_potwierdzenia(tmp_path, monkeypatch, capsys):
    plik = tmp_path / "lista.json"

    def cli(*a):
        kod = lista.main(["--plik", str(plik), *a])
        w = capsys.readouterr()
        return kod, w.out + w.err

    def dodaj(sklad, *flagi, kolor="czarny"):
        return cli("dodaj", "--kategoria", "koszulka", "--sklep", "Medicine", "--model", "Basic", "--link",
                   "https://m.example/p/1", "--cena", "59 zł", "--sklad", sklad, "--rozmiar", "L", "--kolor", kolor, *flagi)

    # sklep blokuje skrypt: skład potwierdza dopiero przeglądarka (--widziane)
    monkeypatch.setattr(lista, "status_linku", lambda url, timeout=0: ("blokuje", "HTTP 403", ""))
    assert cli("start", "--zlecenie", "koszulka z bawełny", "--ile", "1", "--kategorie", "koszulka", "--zrodla", "Medicine",
               "--min-zrodel", "1")[0] == 0
    assert dodaj("100% bawełna", "--widziane")[0] == 0
    kod, out = dodaj("96% bawełna, 4% elastan", kolor="biały")
    assert kod == 0 and "skład 96% bawełna, 4% elastan" in out and "kolor biały" in out
    poz = json.loads(plik.read_text(encoding="utf-8"))["pozycje"]
    assert len(poz) == 1 and poz[0]["sklad"] == "96% bawełna, 4% elastan" and poz[0]["widziane"] is False
    assert "niepotwierdzony: #1" in cli("sprawdz")[1]                      # stare „widziane” nie przechodzi na nowy skład
    assert dodaj("96% bawełna, 4% elastan", "--widziane")[0] == 0
    assert "nic nowego" in dodaj("96% bawełna, 4% elastan")[1]             # ten sam skład: potwierdzenie zostaje
    assert json.loads(plik.read_text(encoding="utf-8"))["pozycje"][0]["widziane"] is True
    assert "1 z przeglądarki" in cli("sprawdz")[1]


# ------------------------------------------------------------------ Ads: liczby z eksportu

def test_eksport_angielski_z_przecinkami_tysiecy(tmp_path, capsys):
    f = tmp_path / "ads.csv"
    f.write_text("Ad name,Impressions,Link clicks,Amount spent (USD),Results\n"
                 'A,"12,345","1,234","1,234",50\nB,"1,234,567","12,345","2,345.50","1,200"\n', encoding="utf-8")
    assert eksport.main([str(f), "--json"]) == 0
    a, b = json.loads(capsys.readouterr().out)["warianty"]
    assert (a["wyswietlenia"], a["klikniecia"], a["wydatek"]) == (12345, 1234, 1234)
    assert (b["wyswietlenia"], b["klikniecia"], b["wydatek"], b["konwersje"]) == (1234567, 12345, 2345.5, 1200)


@pytest.mark.parametrize("naglowek", ["Ad set name,Impr.,Cost,Conv. value", "Nazwa zestawu reklam,Wyświetlenia,Koszt,Wartość konwersji"])
def test_eksport_wartosci_zestawu(naglowek):
    (w,), mapa = eksport.czytaj(f'{naglowek}\nŁąka,"1,234",25,"12,345"\n')
    assert w["zestaw"] == w["nazwa"] == "Łąka" and "reklama" not in mapa
    assert w["wyswietlenia"] == 1234 and w["przychod"] == 12345 and eksport.wskazniki(w)["roas"] == 493.8


def test_eksport_reklama_i_zestaw_nie_sa_zamienne():
    (w,), _ = eksport.czytaj("Ad ID,Ad set name,Ad group ad,Impressions\n120,Lato,Kwiaty,1234\n")
    assert (w["nazwa"], w["zestaw"]) == ("Kwiaty", "Lato")


def test_pusty_eksport_odmawia_bez_wyniku(tmp_path, capsys):
    f = tmp_path / "pusty.csv"
    f.write_bytes(b"")
    assert eksport.main([str(f), "--json"]) == 2
    wy = capsys.readouterr()
    assert not wy.out and "nie rozpoznano kolumn" in wy.err


def test_eksport_z_przecinkiem_dziesietnym_bez_zmian():
    (a, b, c), _ = eksport.czytaj("Nazwa reklamy;Wyświetlenia;Wydana kwota (PLN);Wyniki\n"
                                  "A;12.345;1,234;3\nB;1 234 567;9,50 zł.;1.200\nC;--;1.234,56;—\n")
    assert (a["wyswietlenia"], a["wydatek"]) == (12345, 1.234)              # „9,50” przesądza: przecinek jest dziesiętny
    assert (b["wyswietlenia"], b["wydatek"], b["konwersje"]) == (1234567, 9.5, 1200)
    assert (c["wyswietlenia"], c["wydatek"], c["konwersje"]) == (0, 1234.56, 0)
    assert eksport.liczba("0,123") == 0.123 and eksport.liczba("12,34,567") == 1234567    # zapis indyjski z „en-IN”


# ------------------------------------------------------------------ Łowca: kontakt i przetargi

@pytest.fixture
def lowca(tmp_path, monkeypatch):
    monkeypatch.setattr(ll, "CACHE", tmp_path / "pamiec")
    monkeypatch.setattr(ll, "PAUZA_S", 0.0)
    monkeypatch.setattr(ll, "LICZNIK", {"zapytania": 0, "z_pamieci": 0, "bledy": 0})
    monkeypatch.setattr(przetargi, "PAUZA_FRAZY_S", 0.0)


def test_odmowa_na_podstronie_nie_zabiera_kontaktu(lowca, serwer, tmp_path, capsys):
    strony = {"/robots.txt": (200, "text/plain", b"User-agent: *\n"),
              "/": (200, "text/html", '<p>biuro@firma.pl, tel. 601 222 333</p><a href="/kontakt">Kontakt</a>'
                                      '<a href="/o-nas">O nas</a>'.encode()),
              "/kontakt": (403, "text/html", b"Access Denied"), "/o-nas": (200, "text/html", b"<p>szef@firma.pl</p>")}
    baza, zadania = serwer(lambda sciezka, _n: strony[sciezka])
    assert strona.main(["kontakt", baza + "/", "--json"]) == 0
    wy = capsys.readouterr()
    w = json.loads(wy.out)
    assert [e["email"] for e in w["emaile"]] == ["biuro@firma.pl"] and w["telefony"][0]["numer"] == "+48 601 222 333"
    assert w["blokada"].startswith(f"{baza}/kontakt: ") and "/kontakt" in wy.err and "/o-nas" not in zadania
    (tmp_path / "strona.json").write_text(wy.out, encoding="utf-8")          # dalej w liście leadów Łowcy
    assert leady.main(["kontakt", str(tmp_path / "projekt"), str(tmp_path / "strona.json")]) == 0
    zapis = json.loads((tmp_path / "projekt" / "kontakty.json").read_text(encoding="utf-8"))["www:127.0.0.1"]
    assert zapis["emaile"][0]["email"] == "biuro@firma.pl" and "403" in zapis["blokada"]
    strony["/"] = (403, "text/html", b"Access Denied")
    (tmp_path / "pamiec").rename(tmp_path / "stara-pamiec")
    assert strona.main(["kontakt", baza + "/"]) == 3                         # odmowa od razu: nie ma czego oddać


OGLOSZENIE = {"objectId": "a1", "publicationDate": "2026-10-22T08:00:00Z", "orderObject": "Strona WWW", "cpvCode": "72000000-5"}


@pytest.mark.parametrize("awaria", [(503, "text/html", b"Service Unavailable"), (404, "text/html", b"nie ma"),
                                    (200, "application/json", b'{"title": "Internal error"}'),
                                    (200, "application/json", b'[{"objectId": "uci'),
                                    (200, "application/json", b'[{"error":"brak"}]'),
                                    (200, "application/json", b'[null]'),
                                    (200, "application/json", json.dumps([OGLOSZENIE, {"error": "blad"}]).encode()),
                                    (200, "application/json", json.dumps([OGLOSZENIE | {"publicationDate": "2026-02-31"}]).encode()),
                                    (200, "application/json", json.dumps([OGLOSZENIE | {"contractors": [None]}]).encode())],
                         ids=["503", "404", "obiekt-bledu", "uciety-json", "blad-w-liscie", "null", "czesciowe", "data", "wykonawca"])
def test_awaria_bzp_to_blad_a_nie_pusta_lista(lowca, serwer, monkeypatch, tmp_path, capsys, awaria):
    dobra = (200, "application/json", json.dumps([OGLOSZENIE]).encode())
    baza, zadania = serwer(lambda _s, n: awaria if n == 1 else dobra)
    monkeypatch.setattr(przetargi, "BZP", baza)
    argv = ["bzp", "--od", "2026-10-22", "--do", "2026-10-22", "-o", str(tmp_path / "s.jsonl")]
    assert przetargi.main(argv) == 1
    err = capsys.readouterr().err
    assert "BZP nie oddało listy ogłoszeń z 2026-10-22" in err and "błędów 1" in err and "✓" not in err
    assert not (tmp_path / "s.jsonl").exists()
    assert przetargi.main(argv) == 0 and len(zadania) == 2                   # awaria nie została w pamięci
    assert len((tmp_path / "s.jsonl").read_text(encoding="utf-8").splitlines()) == 1


@pytest.mark.parametrize("zrodlo,odpowiedz", [("bzp", [None]), ("ted", {"notices": [{"error": "no results"}]}),
                                               ("ted", {"notices": [], "timedOut": True})])
def test_wadliwa_lista_nie_potwierdza_dzialania_zrodla(lowca, serwer, monkeypatch, capsys, zrodlo, odpowiedz):
    baza, _ = serwer(lambda _s, _n: (200, "application/json", json.dumps(odpowiedz).encode()))
    monkeypatch.setattr(przetargi, zrodlo.upper(), baza)
    assert przetargi.main(["sprawdz", zrodlo]) == 1
    wy = capsys.readouterr()
    assert not wy.out and "bez oczekiwanych danych" in wy.err


def test_bzp_bez_ogloszen_to_nadal_wynik(lowca, serwer, monkeypatch, capsys):
    monkeypatch.setattr(przetargi, "BZP", serwer(lambda _s, _n: (200, "application/json", b"[]"))[0])
    assert przetargi.main(["bzp", "--od", "2026-10-22", "--do", "2026-10-22"]) == 0
    assert "0 sygnałów" in capsys.readouterr().err


@pytest.mark.parametrize(("razem", "podaje_razem", "uwaga"), [
    (2600, True, "TED ma 2600 ogłoszeń, a pobrane są 2000"), (2600, False, "pełne 2000 ogłoszeń z TED"),
    (2000, True, None), (1990, True, None), (1990, False, None)])
def test_ted_uprzedza_o_ucietym_wyniku(lowca, serwer, monkeypatch, capsys, razem, podaje_razem, uwaga):
    def odpowiedz(_sciezka, n):
        ile = max(0, min(250, razem - 250 * (n - 1)))
        d = {"notices": [{"publication-number": f"{n}-{i}", "publication-date": "2026-10-01"} for i in range(ile)]}
        return 200, "application/json", json.dumps(d | ({"totalNoticeCount": razem} if podaje_razem else {})).encode()
    monkeypatch.setattr(przetargi, "TED", serwer(odpowiedz)[0])
    assert przetargi.main(["ted", "--od", "2026-09-01", "--do", "2026-10-01"]) == 0
    wy = capsys.readouterr()
    assert len(wy.out.splitlines()) == min(razem, 2000)
    uwagi = [x for x in wy.err.splitlines() if x.startswith("! ")]
    assert len(uwagi) == (uwaga is not None)
    if uwaga:
        assert uwaga in uwagi[0] and "zawęź okres" in uwagi[0] and "branżę" in uwagi[0]


def test_ted_przerwany_po_stronie_serwera_to_blad(lowca, serwer, monkeypatch, capsys):
    czesc = json.dumps({"notices": [], "totalNoticeCount": 900, "timedOut": True}).encode()
    monkeypatch.setattr(przetargi, "TED", serwer(lambda _s, _n: (200, "application/json", czesc))[0])
    assert przetargi.main(["ted", "--od", "2026-09-01", "--do", "2026-10-01"]) == 1
    assert "✗ ted" in capsys.readouterr().err


# ------------------------------------------------------------------ Web: IndexNow, SEO, audyt

KLUCZ = "0123456789abcdef0123456789abcdef"


def test_wadliwy_adres_nie_przerywa_zgloszenia(monkeypatch, capsys):
    zle = ["https://[::1", "https://nova.pl:port/x", "https://nova.pl/dwa słowa", ":::", "https://obca.pl/y"]
    pliki = {"https://nova.pl/robots.txt": b"Sitemap: https://[::1/mapa.xml\nSitemap: https://nova.pl/mapa.xml\n",
             "https://nova.pl/mapa.xml": ("<urlset>" + "".join(f"<loc>{a}</loc>" for a in [
                 "https://nova.pl/", *zle, "https://nova.pl/żółć", "https://nova.pl/a%20b"]) + "</urlset>").encode(),
             f"https://nova.pl/{KLUCZ}.txt": KLUCZ.encode()}
    monkeypatch.setattr(ix, "pobierz", lambda url, limit=0: (200, pliki[url]) if url in pliki else (404, b""))
    wyslane = []
    monkeypatch.setattr(ix, "wyslij", lambda host, klucz, adresy: wyslane.extend(adresy) or [
        {"adresy": len(adresy), "status": 200, "opis": "przyjęte"}])
    assert ix.main(["zglos", "https://nova.pl", "--klucz", KLUCZ, "--json"]) == 0
    w = json.loads(capsys.readouterr().out)
    assert wyslane == ["https://nova.pl/", "https://nova.pl/%C5%BC%C3%B3%C5%82%C4%87", "https://nova.pl/a%20b"]
    assert w["warnings"][0].startswith("5 adresów spoza nova.pl albo wadliwych pominiętych")
    assert ix.main(["zglos", "https://[::1", "--klucz", KLUCZ]) == 1        # wadliwa sama strona: zdanie, nie ślad stosu


def test_indexnow_pobierz_wadliwy_adres_to_brak_odpowiedzi(serwer):
    baza, zadania = serwer(lambda _s, _n: (200, "text/plain", b"ok"))
    assert ix.pobierz(baza + "/mapa ą.xml") == (0, b"") and ix.pobierz(baza + "/ok") == (200, b"ok")
    assert zadania == ["/ok"]


@pytest.mark.parametrize("adres", ["http://[bledny", "https://bad]/path"])
def test_seo_bledny_adres_zwraca_przyczyne_w_json(adres, capsys):
    assert seo.main([adres, "--json"]) == 1
    assert json.loads(capsys.readouterr().out)["error"].startswith("brak odpowiedzi: niepoprawny adres")


def test_seo_mowi_dlaczego_strona_nie_odpowiada(monkeypatch, capsys):
    monkeypatch.setattr(seo, "LIMIT_S", 0.3)
    with socket.create_server(("127.0.0.1", 0)) as milczy, socket.socket() as wolny:
        wolny.bind(("127.0.0.1", 0))                                        # port bez nasłuchu
        for adres, powod in ((f"http://127.0.0.1:{milczy.getsockname()[1]}/", "limit czasu 0.3 s"),
                             (f"http://127.0.0.1:{wolny.getsockname()[1]}/", "serwer odmówił połączenia"),
                             ("http://nie-ma-takiej-domeny.invalid/", "nie ma takiej domeny albo DNS nie działa"),
                             ("http://127.0.0.1:1/dwa słowa", "niepoprawny adres")):
            assert seo.main([adres, "--json"]) == 1
            blad = json.loads(capsys.readouterr().out)["error"]
            assert blad.startswith(f"brak odpowiedzi: {powod}"), blad


def test_seo_przyczyna_takze_przy_plikach_witryny():
    class Urwany(http.server.BaseHTTPRequestHandler):
        def do_GET(self):                                                   # rozłącza się bez odpowiedzi
            pass

        def log_message(self, *a):
            pass

    with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Urwany) as srv:
        threading.Thread(target=srv.serve_forever, daemon=True).start()
        c = {"errors": [], "warnings": [], "info": []}
        seo.crawl_siec(f"http://127.0.0.1:{srv.server_port}", c)
        srv.shutdown()
    assert any(b.startswith("brak robots.txt (brak odpowiedzi: serwer zerwał połączenie") for b in c["errors"]), c["errors"]


@pytest.fixture
def audyt(npm, tmp_path, monkeypatch):  # noqa: F811
    """Audyt na atrapach narzędzi; `audyt(seo_check=…)` podmienia wynik kontroli SEO i puszcza całość."""
    tu = tmp_path / "skrypty"
    tu.mkdir()
    for nazwa in ("a11y.cjs", "screenshots.cjs"):
        (tu / nazwa).write_text("//", encoding="utf-8")
    (tu / "security_check.py").write_text('print(\'{"podsumowanie": {"WYSOKIE": 0}}\')', encoding="utf-8")
    monkeypatch.setattr(AUDIT, "HERE", tu)
    out = tmp_path / "audyt"

    def start(wynik_seo='{"summary": {"errors": 0}}', kod=0):
        (tu / "seo_check.py").write_text(f"import sys\nprint({wynik_seo!r})\nsys.exit({kod})", encoding="utf-8")
        return AUDIT.main(["https://x.pl", str(out)]), json.loads((out / "summary.json").read_text(encoding="utf-8")), out
    return start


def test_audyt_nie_pokazuje_poprzednich_wynikow(audyt, npm, tmp_path, capsys):  # noqa: F811
    kod, dobre, out = audyt()
    assert kod == 0 and "nieudane" not in dobre and dobre["lighthouse"]["mobile"]["scores"] == {"performance": 91}
    (out / "screenshots" / "375.png").write_bytes(b"stary zrzut")
    (out / "notatki.md").write_text("moje", encoding="utf-8")
    program(tmp_path / "bin", "node", "import sys\nsys.exit(1)\n")            # wszystkie narzędzia Node padają
    kod, w, _ = audyt('{"error": "brak odpowiedzi: serwer odmówił połączenia"}', 1)
    assert kod == 1 and w["lighthouse"] == {}
    assert [w[k] for k in ("axe", "links", "seo", "screenshots")] == [None] * 4 and w["security"] == {"WYSOKIE": 0}
    assert set(w["nieudane"]) == {"lighthouse-mobile", "lighthouse-desktop", "axe", "links", "seo", "screenshots"}
    assert w["nieudane"]["seo"] == "błąd: brak odpowiedzi: serwer odmówił połączenia"
    assert "Audyt niepełny" in capsys.readouterr().err
    assert not (out / "screenshots" / "375.png").exists() and not (out / "seo.json").exists()
    assert (out / "notatki.md").read_text(encoding="utf-8") == "moje"


def test_audyt_raport_lighthouse_z_bledem_to_nie_zero_punktow(tmp_path):
    for ff, d in (("mobile", {"runtimeError": {"code": "NO_FCP"}, "categories": {"seo": {"score": None}}}),
                  ("desktop", {"categories": {"seo": {"score": 0}, "performance": {"score": None}}})):
        (tmp_path / f"lighthouse-{ff}.report.json").write_text(json.dumps(d), encoding="utf-8")
    lh = AUDIT.podsumowanie(tmp_path)["lighthouse"]
    assert set(lh) == {"desktop"} and lh["desktop"]["scores"] == {"seo": 0, "performance": None}


@pytest.mark.parametrize(("skrypt", "flaga", "dobry"), [("profiles/jarvo-web/scripts/hostile.cjs", "--only", "offline"),
                                                        ("profiles/jarvo-mobile/scripts/wrogie.cjs", "--tylko", "offline")])
def test_literowka_w_tescie_wrogim_strony_to_blad(tmp_path, skrypt, flaga, dobry):
    import shutil
    if not shutil.which("node"):
        pytest.skip("brak node")
    pw = tmp_path / "node_modules" / "playwright-core"
    pw.mkdir(parents=True)
    (pw / "index.js").write_text("exports.chromium = { launch: async () => { throw new Error('PRZEGLADARKA'); } };",
                                 encoding="utf-8")
    env = {**os.environ, "NODE_PATH": str(tmp_path / "node_modules"), "CHROME_PATH": sys.executable}

    def start(nazwy):
        return subprocess.run(["node", str(REPO / skrypt), "http://127.0.0.1:9", str(tmp_path / "out"), flaga, nazwy],
                              capture_output=True, text=True, encoding="utf-8", env=env, timeout=30)
    r = start(f"{dobry},oflajn")
    assert r.returncode == 2 and "oflajn" in r.stderr and dobry in r.stderr and not r.stdout
    assert "PRZEGLADARKA" in start(dobry).stderr                            # poprawna nazwa idzie dalej


# ------------------------------------------------------------------ Sherlock: wspólny rejestr źródeł

def _sources(rejestr: Path, *a: str, **kw) -> subprocess.Popen:
    return subprocess.Popen([sys.executable, str(SOURCES), "--rejestr", str(rejestr), *a], stdout=subprocess.PIPE,
                            stderr=subprocess.PIPE, text=True, encoding="utf-8", **kw)


def test_wielu_agentow_w_jednym_rejestrze(tmp_path):
    rejestr = tmp_path / "zrodla.json"
    dane = tmp_path / "wynik.json"
    procesy = []
    for agent in range(8):
        plik = dane.with_name(f"wynik-{agent}.json")
        plik.write_text(json.dumps([{"url": f"https://a{agent}.example/{i}", "title": f"{agent}/{i}"} for i in range(12)]
                                   + [{"url": "https://wspolne.example/x"}]), encoding="utf-8")
        procesy.append(_sources(rejestr, "ingest", str(plik)))
    numery = {}
    for p in procesy:
        out, err = p.communicate(timeout=60)
        assert p.returncode == 0, err
        for wiersz in out.splitlines():
            nr, url = wiersz[1:].split("] ")
            assert numery.setdefault(url, nr) == nr                          # wspólna strona ma u wszystkich ten sam numer
    zrodla = json.loads(rejestr.read_text(encoding="utf-8"))["sources"]
    assert sorted(s["id"] for s in zrodla) == list(range(1, 8 * 12 + 2))
    assert {s["url"]: str(s["id"]) for s in zrodla} == numery


TRZYMA = """import importlib.util, pathlib, sys, time
s = importlib.util.spec_from_file_location("s", sys.argv[1]); m = importlib.util.module_from_spec(s); s.loader.exec_module(m)
with m._zamek(pathlib.Path(sys.argv[2])):
    print("mam", flush=True)
    time.sleep(float(sys.argv[3]))
"""


@pytest.mark.parametrize("zabity", [False, True], ids=["dlugi-zapis", "zabity-proces"])
def test_rejestr_czeka_na_zamek_innego_agenta(tmp_path, zabity):
    """Dawny zamek po 5 s kasował cudzy plik i pisał bez zamka: źródło drugiego agenta ginęło."""
    rejestr = tmp_path / "zrodla.json"
    obcy = subprocess.Popen([sys.executable, "-c", TRZYMA, str(SOURCES), str(rejestr), "60" if zabity else "6"],
                            stdout=subprocess.PIPE, text=True)
    assert obcy.stdout.readline() == "mam\n"
    start = time.monotonic()
    p = _sources(rejestr, "add", "https://a.example/x")
    if zabity:
        obcy.kill()
    else:
        time.sleep(5.4)
        assert p.poll() is None and not rejestr.exists()
    out, err = p.communicate(timeout=20)
    assert p.returncode == 0 and out == "[1] https://a.example/x\n", err
    assert not zabity or time.monotonic() - start < 4                        # zamek po zabitym puszcza system
    obcy.wait(timeout=10)
    obcy.stdout.close()
