"""Aplikacje agentów w panelu (docs/HQ.md „Aplikacje agentów”, hq/plugin/aplikacje_agentow.py): manifest `app/app.json`
profilu sprawdzany jak w walidatorze, trasy `GET /aplikacje…` i `POST /aplikacje/{agent}/akcje/{akcja}`. Panel uruchamia
tylko polecenia z manifestu (prawdziwy Python w katalogu roboczym agenta, bez kluczy z otoczenia), z limitem czasu;
agent bez aplikacji = 404, akcja „rozmowa” nie idzie przez panel (409), tekst pola to jeden sprawdzony argument."""
from __future__ import annotations

import json
import re
from pathlib import Path

import pytest

pytest.importorskip("fastapi")
pytest.importorskip("httpx")

from fastapi import APIRouter, FastAPI  # noqa: E402
from fastapi.testclient import TestClient  # noqa: E402

from conftest import load_script  # noqa: E402

AA = load_script("hq/plugin/aplikacje_agentow.py", "jarvo_test_aa")
OCHRONA = load_script("hq/plugin/ochrona.py", "jarvo_test_aa_ochrona")
TRASY = load_script("hq/plugin/trasy_rozmow.py", "jarvo_test_aa_trasy")
PRZ = load_script("hq/plugin/przenosne.py", "jarvo_test_aa_przenosne")
P = "/api/plugins/jarvo-hq"
AGENT = "jarvo-gra"

# skrypt profilu: `dane` wypisuje JSON z katalogiem roboczym i nazwami zmiennych środowiska, `zapisz <tekst>` echo
# argumentów, `spij` czeka za długo, `blad` kończy się kodem 1 z komunikatem, `tekst` wypisuje nie-JSON
SKRYPT = r'''
import json, os, sys, time
cmd = sys.argv[1]
if cmd == "dane":
    print(json.dumps({"cwd": os.getcwd(), "env": sorted(os.environ), "postac": {"xp": float(open("xp").read()) if os.path.exists("xp") else 10.0}}))
elif cmd == "zapisz":
    open("xp", "w").write("35")
    print(json.dumps({"argv": sys.argv[2:], "wpisy": [{"rodzaj": "sauna", "opis": "sauna 15 min"}], "nierozpoznane": ["lody"]}))
elif cmd == "zapisz_stan":
    open("xp", "w").write("40")
    print(json.dumps({"wpisy": [{"opis": "sauna 20 min"}], "nierozpoznane": [], "stan": {"postac": {"xp": 40.0}, "jeden": True}}))
elif cmd == "cofnij":
    os.path.exists("xp") and os.remove("xp")
    print("cofnięto sauna #1")
elif cmd == "spij":
    time.sleep(10)
elif cmd == "blad":
    sys.exit("nic nie rozpoznano")
elif cmd == "tekst":
    print("to nie JSON")
'''


def manifest(**zmiany) -> dict:
    m = {
        "wersja": 1, "nazwa": "Gra", "ikona": "🔥", "akcent": "#FF6A2B",
        "zrodla": {"gra": {"polecenie": ["scripts/gra.py", "dane"], "odswiez_s": 60},
                   "wolne": {"polecenie": ["scripts/gra.py", "spij"], "limit_s": 1},
                   "zle": {"polecenie": ["scripts/gra.py", "tekst"]}},
        "akcje": {"szybko": {"etykieta": "Wpis", "rodzaj": "polecenie", "pole": True,
                             "polecenie": ["scripts/gra.py", "zapisz", "{tekst}", "--json"], "odswiez": ["gra"], "zapas": "rozmowa"},
                  "blad": {"etykieta": "Błąd", "rodzaj": "polecenie", "polecenie": ["scripts/gra.py", "blad"]},
                  "posilek": {"etykieta": "Posiłek", "rodzaj": "rozmowa", "pole": True, "szablon": "Posiłek: "},
                  "zdjecie": {"etykieta": "Zdjęcie", "rodzaj": "rozmowa", "zdjecie": True}},
        "naglowek": [{"typ": "poziom", "dane": "gra.postac"}],
        "swieta": "gra.zdarzenia", "przyrost": {"dane": "gra.postac.xp", "jednostka": "XP"},
        "widoki": [{"id": "postac", "tytul": "Postać", "sekcje": [{"typ": "poziom", "dane": "gra.postac", "szeroka": True}]},
                   {"id": "wpis", "tytul": "Wpis", "sekcje": [{"typ": "akcje", "akcje": ["szybko", "posilek", "zdjecie"]}]}],
    }
    m.update(zmiany)
    return m


class Swiat:
    def __init__(self, tmp: Path, monkeypatch):
        self.home = tmp / "dane"
        self.jarvo = self.home / "jarvo"
        self.profil = self.home / "profiles" / AGENT
        (self.profil / "scripts").mkdir(parents=True)
        (self.profil / "app").mkdir()
        (self.profil / "scripts" / "gra.py").write_text(SKRYPT, encoding="utf-8")
        (self.profil / "app" / "app.json").write_text(json.dumps(manifest(), ensure_ascii=False), encoding="utf-8")
        (self.home / "profiles" / "jarvo-bez").mkdir(parents=True)
        self.flota = [AGENT, "jarvo-bez"]
        self.logi: list[str] = []
        self.wywolania: list[dict] = []
        monkeypatch.setenv("OPENROUTER_API_KEY", "sk-or-tajne")         # klucz w procesie panelu nie idzie do skryptu

        async def uruchom(argv, **kw):
            self.wywolania.append({"argv": list(argv), **{k: v for k, v in kw.items() if k != "env"}, "env": dict(kw.get("env") or {})})
            return await PRZ.uruchom(argv, **kw)

        self.apl = AA.Aplikacje(self.home, self.jarvo, lambda: list(self.flota), uruchom=uruchom, log=self.logi.append)
        app = FastAPI()
        router = APIRouter(route_class=OCHRONA.Trasa)
        self.sciezki = AA.dolacz(router, trasy=TRASY, ochrona=OCHRONA, aplikacje=self.apl, log=self.logi.append)
        app.include_router(router, prefix=P)
        self.k = TestClient(app, headers={"X-Jarvo-Request": "1"})


@pytest.fixture
def swiat(tmp_path, monkeypatch):
    return Swiat(tmp_path, monkeypatch)


# ----------------------------------------------------------------------------------------------- manifest
def test_manifest_dobry_i_bledy(tmp_path):
    profil = tmp_path / "p"
    (profil / "scripts").mkdir(parents=True)
    (profil / "scripts" / "gra.py").write_text("", encoding="utf-8")
    assert AA.sprawdz(manifest(), profil) == []

    def bledy(**z):
        return " | ".join(AA.sprawdz(manifest(**z), profil))
    assert "nie ma scripts/inny.py" in bledy(zrodla={"gra": {"polecenie": ["scripts/inny.py"]}})
    assert "skrypt profilu" in bledy(zrodla={"gra": {"polecenie": ["../bin/sh", "-c", "id"]}})
    assert "skrypt profilu" in bledy(zrodla={"gra": {"polecenie": ["/usr/bin/python3", "x.py"]}})
    assert "{tekst} bez pola" in bledy(zrodla={"gra": {"polecenie": ["scripts/gra.py", "{tekst}"]}})
    assert "litery, cyfry, spacje w środku" in bledy(zrodla={"gra": {"polecenie": ["scripts/gra.py", "a;rm -rf"]}})
    assert "litery, cyfry, spacje w środku" in bledy(zrodla={"gra": {"polecenie": ["scripts/gra.py", " sauna"]}})
    # argument ze spacją i polskimi literami (szablon szybkiego wpisu do podglądu) idzie jako jeden argv
    assert bledy(zrodla={"gra": {"polecenie": ["scripts/gra.py", "dane", "--podglad", "rozciąganie 15 min"]}}) == ""
    assert bledy(podglad="gra.podglad", odpowiedzi="karta-wyniku") == ""
    assert "podglad: ścieżka danych" in bledy(podglad="obce.podglad")
    assert "odpowiedzi: jeden z karta-wyniku" in bledy(odpowiedzi="html")
    akcja = {"etykieta": "X", "rodzaj": "rozmowa", "pole": True, "polecenie": ["scripts/gra.py"]}
    assert "nie ma polecenia" in bledy(akcje={"x": akcja}, widoki=[{"id": "a", "tytul": "A", "sekcje": [{"typ": "akcje", "akcje": ["x"]}]}])
    assert "dokładnie jeden argument {tekst}" in bledy(akcje={"x": {"etykieta": "X", "rodzaj": "polecenie", "pole": True,
                                                                   "polecenie": ["scripts/gra.py", "zapisz"]}},
                                                       widoki=[{"id": "a", "tytul": "A", "sekcje": [{"typ": "akcje", "akcje": ["x"]}]}])
    assert "typ: jeden z" in bledy(widoki=[{"id": "a", "tytul": "A", "sekcje": [{"typ": "html", "dane": "gra.x"}]}])
    assert "ze źródła z manifestu" in bledy(widoki=[{"id": "a", "tytul": "A", "sekcje": [{"typ": "poziom", "dane": "obce.x"}]}])
    assert "kolor #RRGGBB" in bledy(akcent="red; background: url(x)")
    assert "nieznany klucz „modul”" in bledy(modul="app.js")
    assert AA.sprawdz([], profil) == ["manifest to obiekt JSON"]


def test_tekst_pola_jedno_zdanie():
    assert AA.tekst_pola("  sauna   15 min\n") == "sauna 15 min"
    for zly in ("", "   ", "-x", "--baza=/etc/passwd", "a" * 301, "a\x00b", None, 5):
        with pytest.raises(AA.BladAplikacji) as e:
            AA.tekst_pola(zly)
        assert e.value.status == 422


# ----------------------------------------------------------------------------------------------- trasy
def test_trasy_i_lista(swiat):
    assert set(swiat.sciezki) == {"GET /aplikacje", "GET /aplikacje/{agent}", "GET /aplikacje/{agent}/dane/{zrodlo}",
                                  "POST /aplikacje/{agent}/akcje/{akcja}", "GET /aplikacje/{agent}/strona",
                                  "GET /aplikacje/{agent}/most/stan", "POST /aplikacje/{agent}/most/wpis",
                                  "POST /aplikacje/{agent}/most/cofnij"}
    assert swiat.k.get(f"{P}/aplikacje").json() == {"aplikacje": [
        {"agent": AGENT, "nazwa": "Gra", "nazwa_en": "Gra", "ikona": "🔥", "akcent": "#FF6A2B", "strona": False}]}
    m = swiat.k.get(f"{P}/aplikacje/{AGENT}").json()["manifest"]
    assert m["zrodla"] == {"gra": {"odswiez_s": 60}, "wolne": {"odswiez_s": 0}, "zle": {"odswiez_s": 0}}
    assert "scripts/" not in json.dumps(m) and "polecenie" not in m["akcje"]["szybko"] and m["akcje"]["szybko"]["zapas"] == "rozmowa"
    # odczyt z obcej strony (port agenta na localhost)
    r = swiat.k.get(f"{P}/aplikacje/{AGENT}", headers={"Sec-Fetch-Site": "same-site"})
    assert r.status_code == 403 and r.json()["blad"]["kod"] == "csrf"


def test_brak_aplikacji_404(swiat):
    assert swiat.k.get(f"{P}/aplikacje/..%2Fjarvo-gra").status_code == 404
    for agent in ("jarvo-bez", "obcy", "JARVO", "jarvo-gra.."):
        r = swiat.k.get(f"{P}/aplikacje/{agent}")
        assert r.status_code == 404 and r.json()["blad"]["kod"] == "brak_aplikacji", agent
    assert swiat.k.get(f"{P}/aplikacje/jarvo-bez/dane/gra").status_code == 404
    assert swiat.k.post(f"{P}/aplikacje/jarvo-bez/akcje/szybko", json={"tekst": "x"}).status_code == 404
    # profil spoza floty z app/app.json też nie ma aplikacji
    swiat.flota.remove(AGENT)
    assert swiat.k.get(f"{P}/aplikacje/{AGENT}").status_code == 404 and swiat.k.get(f"{P}/aplikacje").json() == {"aplikacje": []}
    assert swiat.wywolania == []


def test_zly_manifest_pominiety_z_wpisem_w_dzienniku(swiat):
    (swiat.profil / "app" / "app.json").write_text(json.dumps(manifest(akcent="zly")), encoding="utf-8")
    assert swiat.k.get(f"{P}/aplikacje").json() == {"aplikacje": []}
    assert swiat.k.get(f"{P}/aplikacje/{AGENT}").status_code == 404
    assert any("zły manifest" in x for x in swiat.logi)


def test_dane_tylko_z_polecenia_manifestu_w_katalogu_agenta(swiat):
    r = swiat.k.get(f"{P}/aplikacje/{AGENT}/dane/gra")
    assert r.status_code == 200, r.text
    d = r.json()["dane"]
    assert Path(d["cwd"]) == swiat.jarvo / "workspaces" / AGENT
    assert "OPENROUTER_API_KEY" not in d["env"] and "JARVO_DATA_DIR" in d["env"]
    w = swiat.wywolania[-1]
    assert w["argv"][1:5] == ["-I", "-X", "utf8", str((swiat.profil / "scripts" / "gra.py").resolve())] and w["argv"][5:] == ["dane"]
    assert w["timeout"] == AA.LIMIT_S and w["env"]["JARVO_DATA_DIR"] == str(swiat.jarvo)
    # nieznane źródło i źródło spoza wzoru: bez uruchamiania czegokolwiek
    n = len(swiat.wywolania)
    for z in ("obce", "gra;id", "GRA"):
        r = swiat.k.get(f"{P}/aplikacje/{AGENT}/dane/{z}")
        assert r.status_code == 404 and r.json()["blad"]["kod"] == "brak_zrodla", z
    assert len(swiat.wywolania) == n


def test_limit_czasu_i_zle_wyjscie(swiat):
    r = swiat.k.get(f"{P}/aplikacje/{AGENT}/dane/wolne")
    assert r.status_code == 504 and r.json()["blad"]["kod"] == "za_dlugo"
    r = swiat.k.get(f"{P}/aplikacje/{AGENT}/dane/zle")
    assert r.status_code == 502 and r.json()["blad"]["kod"] == "zle_dane_zrodla"


def test_skrypt_podmieniony_na_symlink_poza_profil(swiat, tmp_path):
    obcy = tmp_path / "obcy.py"
    obcy.write_text("print('{}')", encoding="utf-8")
    (swiat.profil / "scripts" / "gra.py").unlink()
    try:
        (swiat.profil / "scripts" / "gra.py").symlink_to(obcy)
    except OSError:
        pytest.skip("system bez symlinków")
    r = swiat.k.get(f"{P}/aplikacje/{AGENT}/dane/gra")
    assert r.status_code == 404                     # manifest wskazuje skrypt spoza profilu: zły, pominięty
    assert swiat.wywolania == []


def test_akcja_polecenie_tekst_jako_jeden_argument(swiat):
    tekst = "sauna 15 min; rm -rf / && $(id)"
    r = swiat.k.post(f"{P}/aplikacje/{AGENT}/akcje/szybko", json={"tekst": tekst})
    assert r.status_code == 200, r.text
    d = r.json()
    assert d["wynik"]["argv"] == [tekst, "--json"] and d["odswiez"] == ["gra"]
    assert d["dane"]["gra"]["postac"]["xp"] == 35.0              # nowy stan w tej samej odpowiedzi (bez drugiego zapytania)
    assert swiat.k.get(f"{P}/aplikacje/{AGENT}/dane/gra").json()["dane"]["postac"]["xp"] == 35.0
    # tekst, który skrypt wziąłby za opcję, i pusty: 422 bez uruchamiania
    n = len(swiat.wywolania)
    for zly in ({"tekst": "--baza=/etc/passwd"}, {"tekst": "  "}, {}):
        r = swiat.k.post(f"{P}/aplikacje/{AGENT}/akcje/szybko", json=zly)
        assert r.status_code == 422 and r.json()["blad"]["kod"] == "zle_dane", zly
    assert len(swiat.wywolania) == n
    # błąd skryptu: jego komunikat dla właściciela
    r = swiat.k.post(f"{P}/aplikacje/{AGENT}/akcje/blad", json={})
    assert r.status_code == 502 and r.json()["blad"]["komunikat"] == "nic nie rozpoznano"


def test_akcja_rozmowa_nie_idzie_przez_panel_i_zapis_tylko_z_panelu(swiat):
    """Akcja „rozmowa” to wiadomość właściciela w rozmowie z agentem (przeglądarka: akcje.wyslij → POST
    /rozmowy/<wątek>/wiadomosci, tests/js/hq_front.test.cjs); trasa akcji jej nie wykonuje."""
    r = swiat.k.post(f"{P}/aplikacje/{AGENT}/akcje/posilek", json={"tekst": "Posiłek: owsianka"})
    assert r.status_code == 409 and r.json()["blad"]["kod"] == "w_rozmowie"
    assert swiat.k.post(f"{P}/aplikacje/{AGENT}/akcje/obca", json={"tekst": "x"}).json()["blad"]["kod"] == "brak_akcji"
    obcy = TestClient(swiat.k.app)                  # bez X-Jarvo-Request: formularz z innej strony
    assert obcy.post(f"{P}/aplikacje/{AGENT}/akcje/szybko", json={"tekst": "sauna 15 min"}).status_code == 403
    assert swiat.wywolania == []


# ----------------------------------------------------------------------------------------------- własna strona i most
STRONA = "<!DOCTYPE html><html lang=pl><head><title>Gra</title></head><body><script>parent.postMessage({})</script></body></html>"
MOST = {"stan": "gra", "wpis": "szybko", "cofnij": "cofnij", "zdjecie": "Zdjęcie ekranu: odczytaj i zapisz."}
COFNIJ = {"etykieta": "Cofnij", "rodzaj": "polecenie", "polecenie": ["scripts/gra.py", "cofnij"], "odswiez": ["gra"]}


def ze_strona(swiat, **zmiany):
    (swiat.profil / "app" / "index.html").write_text(STRONA, encoding="utf-8")
    m = manifest(**{"strona": "index.html", "most": MOST, "akcje": {**manifest()["akcje"], "cofnij": COFNIJ}, **zmiany})
    m.pop("widoki")                               # własna strona: zakładki z komponentów niepotrzebne
    (swiat.profil / "app" / "app.json").write_text(json.dumps(m, ensure_ascii=False), encoding="utf-8")
    return m


def test_manifest_strona_i_most(swiat):
    m = ze_strona(swiat)
    assert AA.sprawdz(m, swiat.profil) == []

    def bledy(**z):
        return " | ".join(AA.sprawdz({**m, **z}, swiat.profil))
    assert "strona i most idą razem" in bledy(most=None)
    assert "nazwa pliku" in bledy(strona="../scripts/gra.py")
    assert "nazwa pliku" in bledy(strona="sub/index.html")
    assert "nie ma app/inna.html" in bledy(strona="inna.html")
    (swiat.profil / "app" / "obca.html").symlink_to(swiat.profil / "scripts" / "gra.py")
    assert "nie ma app/obca.html" in bledy(strona="obca.html")              # dowiązanie poza app/
    assert "most.stan: źródło" in bledy(most={**MOST, "stan": "obce"})
    assert "most.wpis: akcja „polecenie”" in bledy(most={**MOST, "wpis": "posilek"})
    assert "most.wpis: akcja z polem" in bledy(most={**MOST, "wpis": "cofnij"})
    assert "most.cofnij: akcja bez pola" in bledy(most={**MOST, "cofnij": "szybko"})
    assert "obejmuje źródło most.stan" in bledy(most={**MOST, "stan": "zle"})
    assert "nieznany klucz „fetch”" in bledy(most={**MOST, "fetch": "https://x"})
    assert "most.zdjecie: tekst" in bledy(most={**MOST, "zdjecie": "a\nb"})
    # bez strony zakładki zostają wymagane (dotychczasowy tryb)
    assert "widoki: 1–12" in " | ".join(AA.sprawdz({k: v for k, v in m.items() if k not in ("strona", "most")}, swiat.profil))


def test_z_csp_przed_trescia_strony():
    """CSP jako pierwszy element dokumentu, po <!doctype> (bez niego strona weszłaby w tryb quirks)."""
    assert AA.z_csp(STRONA).startswith('<!DOCTYPE html><meta http-equiv="Content-Security-Policy"')
    assert AA.z_csp("\ufeff  <!doctype html>\n<p>x").startswith('  <!doctype html><meta http-equiv="Content-Security-Policy"')
    assert AA.z_csp("<p>bez doctype</p>").startswith('<!doctype html><meta http-equiv="Content-Security-Policy"')
    assert AA.STRONA_CSP in AA.z_csp("<p>x</p>") and "default-src 'none'" in AA.STRONA_CSP


def test_strona_do_ramki_i_lista(swiat):
    ze_strona(swiat)
    poz = swiat.k.get(f"{P}/aplikacje").json()["aplikacje"][0]
    assert poz["strona"] is True and re.fullmatch(r"[0-9a-f]{12}", poz["strona_wersja"])
    r = swiat.k.get(f"{P}/aplikacje/{AGENT}/strona")
    assert r.status_code == 200, r.text
    d = r.json()
    assert d["csp"] == AA.STRONA_CSP and "connect-src" not in d["csp"] and "default-src 'none'" in d["csp"]
    assert d["html"].startswith("<!DOCTYPE html><meta http-equiv=\"Content-Security-Policy\"") and "parent.postMessage" in d["html"]
    assert d["wersja"] == poz["strona_wersja"]                             # ta sama wersja w liście i w stronie
    m = swiat.k.get(f"{P}/aplikacje/{AGENT}").json()["manifest"]
    assert m["strona"] == "index.html" and m["most"] == MOST and "scripts/" not in json.dumps(m)
    # zmiana pliku strony = nowa wersja w liście i w stronie (panel nie weźmie starej treści z pamięci)
    (swiat.profil / "app" / "index.html").write_text(STRONA.replace("Gra", "Gra 2"), encoding="utf-8")
    nowa = swiat.k.get(f"{P}/aplikacje").json()["aplikacje"][0]["strona_wersja"]
    d2 = swiat.k.get(f"{P}/aplikacje/{AGENT}/strona").json()
    assert nowa != poz["strona_wersja"] and d2["wersja"] == nowa and "Gra 2" in d2["html"]
    # odczyt z obcej strony, strona podmieniona na dowiązanie poza app/ po wczytaniu manifestu (lista bez wersji)
    assert swiat.k.get(f"{P}/aplikacje/{AGENT}/strona", headers={"Sec-Fetch-Site": "cross-site"}).status_code == 403
    (swiat.profil / "app" / "index.html").unlink()
    (swiat.profil / "app" / "index.html").symlink_to(swiat.profil / "scripts" / "gra.py")
    r = swiat.k.get(f"{P}/aplikacje/{AGENT}/strona")
    assert r.status_code == 500 and r.json()["blad"]["kod"] == "zla_strona" and "import json" not in r.text
    assert "strona_wersja" not in swiat.k.get(f"{P}/aplikacje").json()["aplikacje"][0]


def test_most_stan_wpis_cofnij(swiat):
    ze_strona(swiat)
    assert swiat.k.get(f"{P}/aplikacje/{AGENT}/most/stan").json()["stan"]["postac"]["xp"] == 10.0
    tekst = "sauna 15 min, lody; $(id)"
    r = swiat.k.post(f"{P}/aplikacje/{AGENT}/most/wpis", json={"tekst": tekst})
    assert r.status_code == 200, r.text
    d = r.json()
    assert d == {"stan": d["stan"], "zapisane": ["sauna 15 min"], "nierozpoznane": ["lody"]}
    assert d["stan"]["postac"]["xp"] == 35.0                            # nowy stan w tej samej odpowiedzi
    assert [w["argv"][5:] for w in swiat.wywolania if "zapisz" in w["argv"]] == [["zapisz", tekst, "--json"]]
    r = swiat.k.post(f"{P}/aplikacje/{AGENT}/most/cofnij", json={})
    assert r.status_code == 200 and r.json() == {"stan": r.json()["stan"]} and r.json()["stan"]["postac"]["xp"] == 10.0
    # zły tekst bez uruchamiania, zapis tylko z panelu, aplikacja bez strony nie ma mostu
    n = len(swiat.wywolania)
    assert swiat.k.post(f"{P}/aplikacje/{AGENT}/most/wpis", json={"tekst": "--baza=/x"}).status_code == 422
    assert TestClient(swiat.k.app).post(f"{P}/aplikacje/{AGENT}/most/wpis", json={"tekst": "sauna 15 min"}).status_code == 403
    assert len(swiat.wywolania) == n
    (swiat.profil / "app" / "app.json").write_text(json.dumps(manifest(), ensure_ascii=False), encoding="utf-8")
    assert swiat.k.get(f"{P}/aplikacje/{AGENT}/most/stan").json()["blad"]["kod"] == "brak_strony"
    assert swiat.k.get(f"{P}/aplikacje/{AGENT}/strona").status_code == 404


def test_most_wpis_ze_stanem_w_wyniku_jednym_uruchomieniem(swiat):
    """Polecenie wpisu, które samo zwraca nowy stan (`{wpisy, nierozpoznane, stan}`, np. gra.py wpis) z `odswiez: []`:
    jedno uruchomienie skryptu na wpis zamiast zapisu i drugiego polecenia źródła."""
    akcja = {"etykieta": "Wpis", "rodzaj": "polecenie", "pole": True, "odswiez": [],
             "polecenie": ["scripts/gra.py", "zapisz_stan", "{tekst}"]}
    m = ze_strona(swiat, akcje={**manifest()["akcje"], "cofnij": COFNIJ, "szybko": akcja})
    assert AA.sprawdz(m, swiat.profil) == []
    n = len(swiat.wywolania)
    d = swiat.k.post(f"{P}/aplikacje/{AGENT}/most/wpis", json={"tekst": "sauna 20 min"}).json()
    assert d == {"stan": {"postac": {"xp": 40.0}, "jeden": True}, "zapisane": ["sauna 20 min"], "nierozpoznane": []}
    assert len(swiat.wywolania) == n + 1
    # odswiez bez źródła stanu (i niepuste) to zły most
    zle = {**akcja, "odswiez": ["zle"]}
    assert "obejmuje źródło most.stan" in " | ".join(AA.sprawdz({**m, "akcje": {**m["akcje"], "szybko": zle}}, swiat.profil))
