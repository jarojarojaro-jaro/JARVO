"""Silnik rozmów aplikacji (hq/plugin/silnik.py, przebiegi.py, trasy_rozmow.py, brama.py, scalanie.py, obserwator.py)
z atrapą bramy Hermesa (tests/atrapa_bramy.py): prawdziwy wątek silnika, prawdziwe trasy FastAPI, state.db profili ze
schematem z obrazu. Pokrycie: przejścia stanów, kolejka członka, powtórka strumienia, restart silnika (odłączony),
wygaśnięcie zgody, dopisz (steer), stop i wstrzymane, oba warianty Ponów, limit globalny i 429, limit obrazów."""
from __future__ import annotations

import asyncio
import base64
import json
import secrets
import time
from types import SimpleNamespace

import pytest

pytest.importorskip("fastapi")
httpx = pytest.importorskip("httpx")

from fastapi import APIRouter, FastAPI  # noqa: E402
from fastapi.testclient import TestClient  # noqa: E402

import atrapa_bramy  # noqa: E402
from conftest import load_script  # noqa: E402
from jarvo import przenosne  # noqa: E402

M = SimpleNamespace(**{n: load_script(f"hq/plugin/{p}.py", f"jarvo_test_sr_{n}") for n, p in (
    ("hq_core", "hq_core"), ("ochrona", "ochrona"), ("agenci", "agenci"), ("rozmowy", "rozmowy"),
    ("czytnik", "czytnik"), ("kontekst", "kontekst"), ("wzmianki", "wzmianki"), ("budzenia", "budzenia"),
    ("scalanie", "scalanie"), ("brama", "brama"), ("strumien", "strumien"), ("przebiegi", "przebiegi"),
    ("prace", "prace"), ("karty", "karty"), ("obserwator", "obserwator"),
    ("omp_sesje", "omp_sesje"), ("rozmowcy", "rozmowcy"), ("silnik", "silnik"), ("komendy", "komendy"))})
trasy = load_script("hq/plugin/trasy_rozmow.py", "jarvo_test_sr_trasy")
M.odzyskaj_zgody = trasy.odzyskaj_zgody
P = "/api/plugins/jarvo-hq"
PNG = base64.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==")
AGENCI_TESTOWI = {"test-e2e-a": {"handle": "teste2ea", "nazwa": "Test A", "test": True},
                  "test-e2e-b": {"handle": "teste2eb", "nazwa": "Test B", "test": True}}


def czekaj(warunek, czas: float = 10.0, opis: str = ""):
    koniec = time.monotonic() + czas
    while time.monotonic() < koniec:
        wynik = warunek()
        if wynik:
            return wynik
        time.sleep(0.05)
    raise AssertionError(f"nie doczekałem się: {opis or warunek}")


def _liczone(cel, nazwa):
    """Liczy zakończone wywołania korutyny pętli (runda dyspozytora, cykl obserwatora): test czeka na pełne cykle,
    a nie śpi „na oko” (pod obciążeniem sen nie gwarantuje ani jednego cyklu)."""
    oryginal = getattr(cel, nazwa)
    licznik = [0]

    async def liczona(*a, **kw):
        try:
            return await oryginal(*a, **kw)
        finally:
            licznik[0] += 1

    setattr(cel, nazwa, liczona)
    return lambda: licznik[0]


def _po_cyklach(ile_teraz, n=2, opis="cykle", czas=15.0):
    """`n` pełnych cykli od teraz (cykl w toku się nie liczy: mógł zacząć się przed zmianą)."""
    start = ile_teraz()
    czekaj(lambda: ile_teraz() >= start + n + 1, czas, opis)


class Swiat:
    """Dom Hermesa w katalogu tymczasowym, atrapa bramy, silnik, trasy i klient HTTP."""

    def __init__(self, tmp, *, limit: int = 8, auto_dopisek: bool = False):
        self.home = tmp / "data"
        self.jarvo = self.home / "jarvo"
        (self.jarvo / "state").mkdir(parents=True)
        klucze = {}
        for a in ("jarvo", "test-e2e-a", "test-e2e-b"):
            klucze[a] = secrets.token_hex(8)
            (self.home / "profiles" / a).mkdir(parents=True)
            (self.home / "profiles" / a / ".env").write_text(f"API_SERVER_KEY={klucze[a]}\n", encoding="utf-8")
            atrapa_bramy.baza_profilu(self.home / "profiles" / a / "state.db")
        (self.home / "profiles" / "test-e2e-a" / "config.yaml").write_text(
            "model: x\napprovals:\n  mode: manual\n  timeout: 2\n", encoding="utf-8")
        fleet = tmp / "fleet.json"
        fleet.write_text(json.dumps({"agents": [{"name": "jarvo", "handle": "jarvo", "aliasy": ["jarvo"],
                                                 "short": "Jarvo"}]}), encoding="utf-8")
        (self.jarvo / "state" / "agenci.json").write_text(json.dumps(AGENCI_TESTOWI), encoding="utf-8")
        self.agenci = M.agenci.Agenci(fleet, self.jarvo / "state" / "agenci.json", e2e=lambda: True)
        self.brama = atrapa_bramy.AtrapaBramy(self.home, klucze)
        self.hub = M.strumien.Hub(zycie=1.5, ping=0.5)
        self.logi: list[str] = []
        self.limit = limit
        self.auto_dopisek = auto_dopisek
        self.sil = self._silnik()
        app = FastAPI()
        router = APIRouter(route_class=M.ochrona.Trasa)
        trasy.dolacz(router, m=M, silnik=lambda: self.sil, hub=self.hub, agenci=self.agenci,
                     inbox=self.jarvo / "inbox", log=self.logi.append)
        app.include_router(router, prefix=P)
        self.k = TestClient(app, headers={"X-Jarvo-Request": "1"})

    def _silnik(self):
        # testy kolejki sprawdzają jej mechanikę (zajety_agent, Stop, Wyślij teraz): dyspozytor sam nie dopisuje
        # (przed startem: pierwsza runda dyspozytora rusza od razu); samodopisywanie kolejki do trwającej tury:
        # test_kolejka_dopisuje_sie_sama_do_trwajacej_tury
        M.przebiegi.Rejestr.auto_dopisek = self.auto_dopisek
        s = M.silnik.Silnik(moduly=M, home=self.home, jarvo_dir=self.jarvo, api_base="http://brama.test",
                            agenci=self.agenci, hub=self.hub, log=self.logi.append, limit=self.limit,
                            http=httpx.AsyncClient(transport=self.brama.transport()), odstep_odpytania=0.2)
        s.start(czekaj=10)
        assert s.dziala(), s.blad
        return s

    def restart(self):
        self.sil.zamknij()
        self.sil = self._silnik()

    def zamknij(self):
        self.sil.zamknij()
        self.brama.zamknij()

    # ---- skróty
    def nowy(self, tekst: str, **kw) -> dict:
        r = self.k.post(f"{P}/rozmowy", json={"wiadomosc": {"tekst": tekst, "klucz": secrets.token_hex(6), **kw}})
        assert r.status_code == 201, r.text
        return r.json()

    def wyslij(self, wid: str, tekst: str, **kw):
        return self.k.post(f"{P}/rozmowy/{wid}/wiadomosci", json={"tekst": tekst, "klucz": secrets.token_hex(6), **kw})

    def p(self, pid: str) -> dict:
        return self.sil.db.przebieg(pid)

    def do_stanu(self, pid: str, *stany, czas: float = 10.0) -> dict:
        return czekaj(lambda: (lambda p: p if p["stan"] in stany else None)(self.p(pid)), czas,
                      f"{pid} → {stany} (jest {self.p(pid)['stan']}/{self.p(pid).get('powod')})")

    def ramki(self, typ: str | None = None) -> list[tuple[str, dict]]:
        out = []
        with self.hub._lock:
            bufor = list(self.hub._bufor)
        for _s, _t, _w, ramka in bufor:
            linie = ramka.decode().splitlines()
            t = linie[1].split(": ", 1)[1]
            d = json.loads(linie[2].split(": ", 1)[1])
            if typ is None or t == typ:
                out.append((t, d))
        return out

    def stany(self, pid: str) -> list[str]:
        out: list[str] = []
        for _t, d in self.ramki("przebieg.stan"):
            if d["przebieg"]["id"] == pid and (not out or out[-1] != d["przebieg"]["stan"]):
                out.append(d["przebieg"]["stan"])
        return out

    def delty(self, pid: str) -> str:
        return "".join(d["tekst"] for _t, d in self.ramki("przebieg.delta") if d["id"] == pid)


@pytest.fixture
def swiat(tmp_path):
    s = Swiat(tmp_path)
    yield s
    s.zamknij()


@pytest.fixture
def swiat_limit1(tmp_path):
    s = Swiat(tmp_path, limit=1)
    yield s
    s.zamknij()


@pytest.fixture
def swiat_auto(tmp_path):
    s = Swiat(tmp_path, auto_dopisek=True)
    yield s
    s.zamknij()


# ----------------------------------------------------------------------------------------------- przejścia

def test_rozmowa_od_wyslania_do_odpowiedzi(swiat):
    out = swiat.nowy("@teste2ea ala ma kota")
    wid, pid = out["watek"]["id"], out["przebiegi"][0]["id"]
    assert out["watek"]["tytul"] == "ala ma kota" and out["wpis"]["adresaci"] == ["test-e2e-a"]
    assert out["wpis"]["tryb"] == "bezposrednio" and out["przebiegi"][0]["stan"] == "kolejka"
    p = swiat.do_stanu(pid, "gotowe")
    assert swiat.stany(pid) == ["kolejka", "wysylanie", "przyjety", "pracuje", "gotowe"]
    assert swiat.delty(pid) == "Odpowiedź: ala ma kota"
    sid = f"jarvo_{wid}_test-e2e-a"
    assert p["sesja_id"] == sid
    assert swiat.sil.czytnik.nasz_wiersz("test-e2e-a", [sid], p["payload_sha"], p["wyslany_at"] - 2)
    sesja = swiat.brama.sesja("test-e2e-a", sid)
    assert sesja["pinned"] == 1 and sesja["title"] == "Jarvo · ala ma kota · Test A"
    # oś czasu: wpis właściciela i odpowiedź agenta; nasz wiersz użytkownika ukryty (payload_sha)
    os_ = swiat.k.get(f"{P}/rozmowy/{wid}/os").json()
    rodzaje = [(x["rodzaj"], x.get("agent")) for x in os_["pozycje"]]
    assert ("wlasciciel", None) in rodzaje and ("agent", "test-e2e-a") in rodzaje
    assert not any(x["rodzaj"] == "obca" for x in os_["pozycje"])
    agent = next(x for x in os_["pozycje"] if x["rodzaj"] == "agent")
    assert agent["tekst"] == "Odpowiedź: ala ma kota" and agent["id"].startswith("m:test-e2e-a:")
    w = swiat.k.get(f"{P}/rozmowy/{wid}").json()["watek"]
    assert w["podglad"].startswith("Test A: Odpowiedź") and w["status"] == "cisza"
    assert w["czlonkowie_pelni"][0]["sesja_id"] == sid
    # ten sam klucz = ta sama odpowiedź, bez drugiej wysyłki
    klucz = secrets.token_hex(6)
    r1 = swiat.k.post(f"{P}/rozmowy/{wid}/wiadomosci", json={"tekst": "@teste2ea raz", "klucz": klucz}).json()
    r2 = swiat.k.post(f"{P}/rozmowy/{wid}/wiadomosci", json={"tekst": "@teste2ea raz", "klucz": klucz}).json()
    assert r1["wpis"]["id"] == r2["wpis"]["id"] and [x["id"] for x in r1["przebiegi"]] == [x["id"] for x in r2["przebiegi"]]
    swiat.do_stanu(r1["przebiegi"][0]["id"], "gotowe")
    assert len(swiat.brama.runs("test-e2e-a")) == 2
    assert any("przebieg" in linia and "→gotowe" in linia for linia in swiat.logi)


def test_nieoczekiwany_wyjatek_wysylki_ponawia_sie_raz_sam(swiat, monkeypatch):
    """29.11: trzy wiadomości panelu padły na RuntimeError przy wysyłce („Wewnętrzny błąd aplikacji”), a ręczne
    ponowienie przeszło: pierwszy taki wyjątek trafia do dziennika z miejscem, a wysyłka ponawia się sama."""
    import sys
    rej, ile = swiat.sil.rejestr, []
    oryg = rej._wejscie
    monkeypatch.setattr(sys.modules[type(rej).__module__], "PONOW_WEWN_S", 0.05)

    def raz_pada(payload):
        ile.append(1)
        if len(ile) == 1:
            raise RuntimeError("chwilowy")
        return oryg(payload)

    monkeypatch.setattr(rej, "_wejscie", raz_pada)
    pid = swiat.nowy("@teste2ea po błędzie")["przebiegi"][0]["id"]
    p = swiat.do_stanu(pid, "gotowe")
    assert p["stan"] == "gotowe" and len(ile) == 2
    assert any("wysyłka RuntimeError: chwilowy @ " in linia for linia in swiat.logi)


def test_tura_konczaca_sie_zapowiedzia_kroku_dokancza_sie_sama(swiat):
    """29.11: specjalista skończył turę zdaniem „Przewijam w dół, gdzie powinien być status.” i stał 7 minut. Taka tura
    dostaje jeden przebieg z poleceniem dokończenia (bez nowej wiadomości właściciela); odpowiedź-wynik kończy łańcuch."""
    import sys
    prz = sys.modules[type(swiat.sil.rejestr).__module__]
    assert prz.zapowiedz_bez_kroku("Strona ma formularz. Przewijam w dół, gdzie powinien być status.")
    assert prz.zapowiedz_bez_kroku("Zarejestrowani. Przeładowuję stronę.")
    # 16.12 19:12: Jarvo skończył turę „Jeden już jest; lecę dalej szukać kolejnych w 500–1000 gwiazdek.”
    assert prz.zapowiedz_bez_kroku("PR jest otwarty. Jeden już jest; lecę dalej szukać kolejnych w 500–1000 gwiazdek.")
    assert prz.zapowiedz_bez_kroku("Zrobione, a teraz sprawdzam kolejne repo.")
    for koniec in ("Gotowe, zarejestrowani.", "Sprawdzam to jutro?", "Czekam na Twoją decyzję.", "Dziękuję.",
                   "PR jest OPEN, czeka na review.", "Test przechodzi; liczby w raporcie."):
        assert not prz.zapowiedz_bez_kroku(koniec), koniec
    out = swiat.nowy("@teste2ea [zapowiedz] sprawdź stronę")
    wid, pid = out["watek"]["id"], out["przebiegi"][0]["id"]
    swiat.do_stanu(pid, "gotowe")
    dalej = czekaj(lambda: next((q for q in swiat.sil.db.przebiegi_watku(wid) if q.get("ponowienie_z") == pid), None),
                   10, "przebieg dokończenia")
    assert (dalej.get("payload") or {}).get("prosba", "").startswith("(System) Twoja tura skończyła się zapowiedzią")
    assert "„Przewijam w dół, gdzie powinien być status.”" in dalej["payload"]["prosba"]
    swiat.do_stanu(dalej["id"], "gotowe")
    time.sleep(0.3)
    assert len(swiat.sil.db.przebiegi_watku(wid)) == 2
    wlasciciel = [x for x in swiat.k.get(f"{P}/rozmowy/{wid}/os").json()["pozycje"] if x["rodzaj"] == "wlasciciel"]
    assert len(wlasciciel) == 1


def test_zamowienie_listy_i_stempel_rozpoznane():
    """29.11: właściciel zamówił 30-40 opcji wielkimi literami, bez polskich znaków i z literówkami, częściowo
    w dopiskach; Jarvo oddał „37 pozycji” z jednego sklepu bez sprawdzenia skryptem `lista.py`."""
    prz = M.przebiegi
    for tekst, cytat in (
            ("masz znalesc conjamniej 30/40 opcji do wyboru - intersuja mnie tylko meskie l", "30/40 opcji"),
            ("MASZ ZNALESC CONJAMNIEJ 30/40 OPCJI DO WYBORU", "30/40 OPCJI"),
            ("Znajdź 30-40 ofert, męskie L, bawełna.", "30-40 ofert"),
            ("sprawdz zalando. 30 do 40 propozycji prosze", "30 do 40 propozycji"),
            ("ZNALAZLES MIN37 pozycji czyli kilka kolorow jednego longsleeva", "37 pozycji"),
            ("potrzebuję kilkadziesiąt różnych produktów z bawełny", "kilkadziesiąt różnych produktów"),
            ("daj mi 20 fajnych opcji koszulek", "20 fajnych opcji")):
        assert prz.zamowienie_listy(tekst) == cytat, tekst
    for tekst in ("NA CO MI 93 KOSZULKI", "WPIERW ZNAJDZ SKLEPY POZNIEJ ZNAJDZ FILTRY - ZAPLANUJ PRACE",
                  "TY MOZESZ SE WEJSC NA STRONE I SCROLLOWAC I PATRZEC, NIE MUSISZ MIEC JSONA W HTML",
                  "daj 3 opcje na prezent", "o 18:30 spotkanie w sprawie oferty", "kup 2 koszulki", "masz 40 minut",
                  "zrób 30 pompek", "30 adopcji", ""):
        assert not prz.zamowienie_listy(tekst), tekst
    jedna_marka = ("**37 pozycji z rozmiarem L dostępnym w magazynie.** Wszystko z Sinsay/House (LPP, Gdańsk).\n"
                   + "\n".join(f"{i}. Longsleeve {i}: https://www.sinsay.com/pl/pl/l-{i}" for i in range(1, 38)))
    assert prz.lista_w_odpowiedzi(jedna_marka) and not prz.stempel_listy(jedna_marka)
    wynik = "\n".join(f"{i}. **Model {i}** · https://s{i % 5}.example/p/{i}" for i in range(1, 33))
    stempel = "\nLista sprawdzona: 32 pozycji, 5 sklepów, kategorie: koszulka 8, bluza 8, spodnie 8, spodenki 8."
    assert prz.stempel_listy(wynik + stempel)
    assert not prz.stempel_listy("Lista sprawdzona: 32 pozycji, 5 sklepów, kategorie: koszulka 32.")  # stempel bez listy
    assert not prz.lista_w_odpowiedzi("Założyłem zadanie: lista ubrań, wynik w ciągu godziny.")
    bez_linkow = ("**Mam 18 pozycji, 3 grupy sklepowe, 2 kategorie.**\n**SINSAY (7):**\n- Koszulka basic: **11,99 zł** ×5\n"
                  "- Koszulka krótki rękaw: **12,99 zł**\n- Longsleeve raglanowy: **25,99 zł**\n**CROPP (7):**\n"
                  "- Koszulka relaxed: **35,99-49,99 zł**\n- Longsleeve raglan: **49,99-59,99 zł**")
    assert prz.lista_w_odpowiedzi(bez_linkow) and not prz.stempel_listy(bez_linkow)   # 29.11: lista bez linków
    assert not prz.lista_w_odpowiedzi("Kreatyna kosztuje 49,99 zł, białko 124,69 zł.")


def test_lista_bez_stempla_dostaje_jedno_polecenie_dokonczenia(swiat):
    """Lista do wyboru oddana bez stempla `lista.py wynik` dostaje od panelu jedno polecenie dokończenia skillem
    lista-wyboru (bez nowej wiadomości właściciela); drugie nie przychodzi w tym samym łańcuchu."""
    out = swiat.nowy("@teste2ea [lista] masz znalesc conjamniej 30/40 opcji do wyboru, meskie l")
    wid, pid = out["watek"]["id"], out["przebiegi"][0]["id"]
    swiat.do_stanu(pid, "gotowe")
    dalej = czekaj(lambda: next((q for q in swiat.sil.db.przebiegi_watku(wid) if q.get("ponowienie_z") == pid), None),
                   10, "przebieg dokończenia listy")
    prosba = (dalej.get("payload") or {}).get("prosba", "")
    assert prosba.startswith("(System) Zamówienie listy do wyboru („30/40 opcji”)") and "lista-wyboru" in prosba
    swiat.do_stanu(dalej["id"], "gotowe")
    time.sleep(0.3)
    assert len(swiat.sil.db.przebiegi_watku(wid)) == 2
    wlasciciel = [x for x in swiat.k.get(f"{P}/rozmowy/{wid}/os").json()["pozycje"] if x["rodzaj"] == "wlasciciel"]
    assert len(wlasciciel) == 1


def test_lista_zamowiona_wczesniej_i_lista_ze_stemplem(swiat):
    """Zamówienie z wcześniejszej wiadomości w wątku niesie się na poprawkę bez liczby („wejdź na stronę i przewijaj”);
    lista ze stemplem `lista.py wynik` kończy łańcuch bez polecenia."""
    out = swiat.nowy("@teste2ea masz znalezc conajmniej 30/40 opcji do wyboru")
    wid, pid = out["watek"]["id"], out["przebiegi"][0]["id"]
    swiat.do_stanu(pid, "gotowe")
    drugi = swiat.wyslij(wid, "@teste2ea [lista] wejdz na strone i scrolluj, nie musisz miec jsona").json()["przebiegi"][0]["id"]
    swiat.do_stanu(drugi, "gotowe")
    dalej = czekaj(lambda: next((q for q in swiat.sil.db.przebiegi_watku(wid) if q.get("ponowienie_z") == drugi), None),
                   10, "przebieg dokończenia listy z wcześniejszego zamówienia")
    assert "„30/40 opcji”" in dalej["payload"]["prosba"]
    swiat.do_stanu(dalej["id"], "gotowe")
    out = swiat.nowy("@teste2ea [lista-stempel] znajdz 30-40 ofert")
    wid2, pid2 = out["watek"]["id"], out["przebiegi"][0]["id"]
    swiat.do_stanu(pid2, "gotowe")
    time.sleep(0.3)
    assert len(swiat.sil.db.przebiegi_watku(wid2)) == 1


def test_rownolegle_i_kolejka_czlonka(swiat):
    out = swiat.nowy("@teste2ea @teste2eb [wolno:1] razem")
    wid = out["watek"]["id"]
    pa, pb = (x["id"] for x in out["przebiegi"])
    czekaj(lambda: swiat.p(pa)["stan"] == "pracuje" and swiat.p(pb)["stan"] == "pracuje", opis="obaj pracują naraz")
    assert "Ta sama wiadomość poszła też do: Test B" in swiat.brama.runs("test-e2e-a")[0]["cialo"]["input"]
    drugi = swiat.wyslij(wid, "@teste2ea potem").json()["przebiegi"][0]["id"]
    swiat.do_stanu(drugi, "kolejka")
    czekaj(lambda: swiat.p(drugi)["powod"] == "zajety_agent", opis="zajety_agent")
    swiat.do_stanu(pa, "gotowe")
    swiat.do_stanu(drugi, "gotowe")
    assert swiat.p(drugi)["wyslany_at"] >= swiat.p(pa)["zakonczony_at"]
    # blok kontekstu: b dostaje odpowiedź a i swoją prośbę z etykietą
    swiat.do_stanu(pb, "gotowe")
    trzeci = swiat.wyslij(wid, "@teste2eb a teraz ty").json()["przebiegi"][0]["id"]
    swiat.do_stanu(trzeci, "gotowe")
    wejscie = swiat.brama.runs("test-e2e-b")[-1]["cialo"]["input"]
    assert "Odpowiedź: potem" in wejscie and "[Wiadomość właściciela" in wejscie and wejscie.endswith("a teraz ty")
    # blok kontekstu ukryty na osi (cały wiersz użytkownika = nasz payload_sha)
    os_ = swiat.k.get(f"{P}/rozmowy/{wid}/os").json()["pozycje"]
    assert not any(x["rodzaj"] == "obca" for x in os_)
    assert [x["agent"] for x in os_ if x["rodzaj"] == "agent"].count("test-e2e-b") == 2


def test_strumien_powtorka_od_kursora(swiat):
    od = swiat.hub.kursor()
    out = swiat.nowy("@teste2ea [wolno:0.5] strumień")
    wid, pid = out["watek"]["id"], out["przebiegi"][0]["id"]
    swiat.do_stanu(pid, "gotowe")

    def czytaj(kursor: str) -> list[tuple[str | None, str, dict]]:
        r = swiat.k.get(f"{P}/strumien", params={"klient": "k_test0001", "watki": wid, "od": kursor})
        assert r.status_code == 200 and r.headers["cache-control"] == "no-store"
        assert r.headers["x-accel-buffering"] == "no"
        ramki = []
        for blok in r.text.split("\n\n"):
            pola = dict(linia.split(": ", 1) for linia in blok.splitlines() if ": " in linia and not linia.startswith(":"))
            if "event" in pola:
                ramki.append((pola.get("id"), pola["event"], json.loads(pola["data"])))
        return ramki

    ramki = czytaj(od)
    assert ramki[0][1] == "hello" and ramki[0][2]["epoka"] == swiat.hub.epoka
    tekst = "".join(d["tekst"] for _i, t, d in ramki if t == "przebieg.delta" and d["id"] == pid)
    assert tekst == "Odpowiedź: strumień"
    # wznowienie od środka: nic nie ginie i nic się nie powtarza
    srodek = next(i for i, t, d in ramki if t == "przebieg.delta")
    reszta = czytaj(srodek)
    pierwsza = "".join(d["tekst"] for i, t, d in ramki if t == "przebieg.delta" and i <= srodek)
    druga = "".join(d["tekst"] for _i, t, d in reszta if t == "przebieg.delta")
    assert pierwsza + druga == "Odpowiedź: strumień"
    # obca epoka = reset
    reset = czytaj("ffffff.3")
    assert ("reset", {"powod": "epoka"}) in [(t, d) for _i, t, d in reset]


def test_granica_tekstu_przed_narzedziem(swiat):
    """Tekst czekający na wspólną deltę idzie przed ramką narzędzia, a start narzędzia po tekście niesie
    `granica: [indeks, ts]` z indeksem = długość tekstu wysłanego do tej chwili; migawka (`widok`) ma te `granice`."""
    out = swiat.nowy("@teste2ea [wolno:3] granica")
    pid = out["przebiegi"][0]["id"]
    swiat.do_stanu(pid, "pracuje")
    r = swiat.sil.rejestr
    ts = time.time()

    async def wstrzyknij():
        r._zdarzenie(pid, {"event": "message.delta", "delta": "Przed narzędziem.", "timestamp": ts})
        r._zdarzenie(pid, {"event": "tool.started", "tool": "terminal", "preview": "ls", "timestamp": ts + 0.01})
        return r.widok(r.db.przebieg(pid))

    migawka = asyncio.run_coroutine_threadsafe(wstrzyknij(), swiat.sil.loop).result(5)
    ramki = [(t, d) for t, d in swiat.ramki() if d.get("id") == pid and t in ("przebieg.delta", "przebieg.narzedzie")]
    i = next(i for i, (t, d) in enumerate(ramki) if t == "przebieg.narzedzie" and d["krok"]["narzedzie"] == "terminal")
    przed = "".join(d["tekst"] for t, d in ramki[:i] if t == "przebieg.delta")
    assert przed.endswith("Przed narzędziem.")
    assert ramki[i][1]["granica"] == [len(przed), ts + 0.01]
    assert not any("Przed" in d["tekst"] for t, d in ramki[i + 1:] if t == "przebieg.delta")
    # pierwszy krok atrapy (read_file) przyszedł przed tekstem: bez granicy
    assert "granica" not in next(d for t, d in ramki if t == "przebieg.narzedzie" and d["krok"]["narzedzie"] == "read_file")
    assert migawka["granice"] == [[len(przed), ts + 0.01]] and migawka["tekst_dotad"] == przed
    swiat.do_stanu(pid, "gotowe")



def test_mysl_na_zywo_jednym_krokiem_bez_kopii_tekstu_hermesa(swiat):
    """28.11 „realtime jak w terminalu omp”: delty myśli z pliku tury (`mysl_d`) to jeden krok „myślę” (`kid`,
    `trwa`), który rośnie ramkami `przebieg.krokd`; cała myśl (`mysl` z tym samym `od`) kończy go ramką `zmiana`
    z tekstem po redakcji, a start narzędzia zamyka myśl bez linii końca. Migawka ma krok z tekstem do tej chwili.
    `reasoning.available` Hermesa to kopia widocznego tekstu modelu: nie robi kroku „myślę” (3.12 podwójny tekst)."""
    out = swiat.nowy("@teste2ea [wolno:3] mysl")
    pid = out["przebiegi"][0]["id"]
    swiat.do_stanu(pid, "pracuje")
    r = swiat.sil.rejestr
    ts = time.time()

    async def wstrzyknij():
        r._omp_zdarzenie(pid, {"typ": "mysl_d", "tekst": "Sprawdzam ", "od": ts})
        r._omp_zdarzenie(pid, {"typ": "mysl_d", "tekst": "logi.", "od": ts})
        w1 = json.loads(json.dumps(r.widok(r.db.przebieg(pid))))      # migawka jak w odpowiedzi trasy
        r._omp_zdarzenie(pid, {"typ": "mysl", "tekst": "Sprawdzam logi.", "od": ts, "t": ts + 1})
        r._omp_zdarzenie(pid, {"typ": "mysl_d", "tekst": "Teraz ", "od": ts + 2})
        r._zdarzenie(pid, {"event": "tool.started", "tool": "terminal", "preview": "ls", "timestamp": ts + 3})
        r._zdarzenie(pid, {"event": "reasoning.available", "text": "Myśl Hermesa", "timestamp": ts + 4})
        return w1

    w1 = asyncio.run_coroutine_threadsafe(wstrzyknij(), swiat.sil.loop).result(5)
    (m1,) = [k for k in w1["kroki_dotad"] if k.get("mysl")]
    assert (m1["komentarz"], m1["ts"], m1["trwa"]) == ("Sprawdzam logi.", ts, True)
    ramki = [(t, d) for t, d in swiat.ramki() if d.get("id") == pid and t in ("przebieg.krokd", "przebieg.narzedzie")]
    mysli = [(t, d.get("faza"), (d.get("krok") or {}).get("kid") or d.get("kid"), (d.get("krok") or {}).get("komentarz", d.get("tekst")))
             for t, d in ramki if t == "przebieg.krokd" or d["krok"].get("mysl")]
    kid1, kid2 = m1["kid"], *sorted({k for _, _, k, _ in mysli} - {m1["kid"]})
    assert mysli == [("przebieg.narzedzie", "start", kid1, ""), ("przebieg.krokd", None, kid1, "Sprawdzam "),
                     ("przebieg.krokd", None, kid1, "logi."), ("przebieg.narzedzie", "zmiana", kid1, "Sprawdzam logi."),
                     ("przebieg.narzedzie", "start", kid2, ""), ("przebieg.krokd", None, kid2, "Teraz "),
                     ("przebieg.narzedzie", "zmiana", kid2, "Teraz ")]
    assert not any(d["krok"].get("trwa") for t, d in ramki if t == "przebieg.narzedzie" and d["faza"] == "zmiana")
    swiat.do_stanu(pid, "gotowe")


# ----------------------------------------------------------------------------------------------- restart, Ponów

def test_restart_silnika_przebieg_odlaczony(swiat):
    out = swiat.nowy("@teste2ea [wolno:2] długa praca")
    wid, pid = out["watek"]["id"], out["przebiegi"][0]["id"]
    swiat.do_stanu(pid, "pracuje")
    drugi = swiat.wyslij(wid, "@teste2ea po restarcie").json()["przebiegi"][0]["id"]
    czekaj(lambda: swiat.p(drugi)["powod"] == "zajety_agent")
    swiat.restart()
    p = swiat.do_stanu(pid, "gotowe")
    assert p["odlaczony"] == 1
    assert swiat.sil.rejestr.widok(p)["tekst_dotad"].startswith("Odpowiedź: długa praca")
    swiat.do_stanu(drugi, "gotowe")                     # kolejka rusza sama po restarcie, bez otwartej karty
    assert len(swiat.brama.runs("test-e2e-a")) == 2


def test_przerwane_ponow_wysyla_krotka_kontynuacje(swiat):
    out = swiat.nowy("@teste2ea [przerwij] zadanie X")
    pid = out["przebiegi"][0]["id"]
    p = swiat.do_stanu(pid, "przerwane")
    czekaj(lambda: swiat.p(pid)["user_msg_id"] or True)
    r = swiat.k.post(f"{P}/przebiegi/{pid}/ponow")
    assert r.status_code == 202, r.text
    q = r.json()["przebieg"]
    assert q["ponowienie_z"] == pid
    swiat.do_stanu(q["id"], "gotowe")
    wejscia = [x["cialo"]["input"] for x in swiat.brama.runs("test-e2e-a")]
    assert sum("zadanie X" in w for w in wejscia) == 1          # treść właściciela raz w sumie
    assert wejscia[-1] == M.przebiegi.KONTYNUACJA.format(powod="praca przerwana")
    assert p["blad"] is None


def test_blad_z_przyczyna_szczegolami_i_karta_do_ponowienia(swiat):
    out = swiat.nowy("@teste2ea [blad] zadanie Z")
    wid, pid = out["watek"]["id"], out["przebiegi"][0]["id"]
    swiat.do_stanu(pid, "blad")
    b = swiat.p(pid)["blad"]
    # krótka przyczyna po polsku dla właściciela, surowy błąd Hermesa w „Szczegóły”
    assert b["komunikat"] == "Model przestał odpowiadać" and b["szczegoly"] == "model error"
    assert b["powod_hermesa"] == "model_error"
    # migawka wątku niesie nieudany przebieg: karta z „Ponów” przetrwa przeładowanie strony
    w = swiat.k.get(f"{P}/rozmowy/{wid}").json()["watek"]
    assert [x["id"] for x in w["przebiegi_do_ponowienia"]] == [pid]
    q = swiat.k.post(f"{P}/przebiegi/{pid}/ponow").json()["przebieg"]
    assert q["ponowienie_z"] == pid
    w = swiat.k.get(f"{P}/rozmowy/{wid}").json()["watek"]
    assert w["przebiegi_do_ponowienia"] == []           # ponowiony: karta „Ponów” znika po przeładowaniu


def test_blad_nieznanej_przyczyny_mowi_prosto(swiat):
    out = swiat.nowy("@teste2ea [czekaj] zadanie N")
    pid = out["przebiegi"][0]["id"]
    swiat.do_stanu(pid, "przyjety")
    swiat.sil.rejestr._koniec_ze_statusu(swiat.p(pid), {"status": "failed", "turn_exit_reason": "cos_nowego",
                                                          "error": "boom"})
    b = swiat.p(pid)["blad"]
    assert b["komunikat"] == "Praca się nie udała" and b["komunikat_en"] == "The work failed"
    assert b["szczegoly"] == "cos_nowego · boom" and b["powod_hermesa"] == "cos_nowego"


def test_limit_krokow_hermesa_z_liczbami_mowi_limit(swiat):
    out = swiat.nowy("@teste2ea [czekaj] zadanie L")
    pid = out["przebiegi"][0]["id"]
    swiat.do_stanu(pid, "przyjety")
    swiat.sil.rejestr._koniec_ze_statusu(swiat.p(pid), {"status": "failed",
                                                          "turn_exit_reason": "max_iterations_reached(200/200)"})
    assert swiat.p(pid)["blad"]["komunikat"] == "Skończył się limit kroków"


@pytest.mark.parametrize("status,powod,kroki", [
    ("failed", "unknown", 3), ("completed", "unknown", 3),
    ("failed", "max_iterations_reached(200/200)", 200),
])
def test_tura_bez_odpowiedzi_po_krokach_prosi_agenta_raz(swiat, status, powod, kroki):
    """16.12 17:46: tura Jarva po 200 wywołaniach modelu skończyła się z „unknown”, bez odpowiedzi, po 402 krokach.
    Panel mówi, po ilu krokach, i sam prosi agenta o odpowiedź krótką kontynuacją, raz (ponowienie już nie)."""
    rej = swiat.sil.rejestr
    w = swiat.k.post(f"{P}/rozmowy", json={"tytul": "Limit kroków"}).json()["watek"]["id"]
    na_petli = lambda coro: asyncio.run_coroutine_threadsafe(coro, swiat.sil.loop).result(5)  # noqa: E731
    wyslane = []
    zlec = rej.zlec

    def _zlec(**kw):
        wyslane.append(kw.get("tekst"))
        return zlec(**kw)

    async def _tura(lancuch, ponowienie_z=None):
        p = rej.zlec(watek_id=w, wpis_id=None, agent="jarvo", prosba="Zrób PR-y", lancuch_id=lancuch,
                     ponowienie_z=ponowienie_z)
        p = rej._przejdz(p, "wysylanie", sesja_id=f"s_{lancuch}", wyslany_at=rej.zegar(), payload_sha=lancuch)
        p = rej._przejdz(p, "pracuje", run_id=f"run_{lancuch}")
        for _ in range(kroki):
            rej._zdarzenie(p["id"], {"event": "tool.started", "tool": "terminal", "preview": "ls"})
        rej.zlec = _zlec
        try:
            rej._koniec_ze_statusu(p, {"status": status, "turn_exit_reason": powod})
            await asyncio.sleep(0.1)
        finally:
            rej.zlec = zlec
        return rej.db.przebieg(p["id"])

    p1 = na_petli(_tura("l_kroki_1"))
    b = p1["blad"]
    assert b["kroki"] == kroki and b["powod_hermesa"] == powod
    if powod == "unknown":
        assert b["komunikat"].startswith("Tura skończyła się po 3 krokach bez odpowiedzi")
    else:
        assert "limit kroków" in b["komunikat"] and "200" in b["komunikat"]
    assert wyslane == [M.przebiegi.KONTYNUACJA_BEZ_ODPOWIEDZI.format(kroki=kroki)]
    na_petli(_tura("l_kroki_2", ponowienie_z=p1["id"]))          # sama prośba też bez odpowiedzi: bez drugiej
    assert len(wyslane) == 1


@pytest.mark.parametrize("wynik", [
    {"status": "completed", "output": "Przewijam w dół, gdzie powinien być status."},
    {"status": "failed", "turn_exit_reason": "unknown"},
    {"status": "failed", "error": "deadlock detected by _ModuleLock"},
    {"status": "failed", "turn_exit_reason": "max_iterations_reached(200/200)"},
])
def test_spozniony_wynik_po_stop_nie_uruchamia_kolejnej_tury(swiat, wynik):
    rej = swiat.sil.rejestr
    wid = swiat.k.post(f"{P}/rozmowy", json={"tytul": "Stop"}).json()["watek"]["id"]

    async def zakoncz():
        p = rej.zlec(watek_id=wid, wpis_id=None, agent="jarvo", prosba="sprawdź status", lancuch_id="l_stop")
        p = rej._przejdz(p, "wysylanie", sesja_id="s_stop")
        p = rej._przejdz(p, "pracuje", run_id="run_stop")
        if not wynik.get("error"):
            rej._zdarzenie(p["id"], {"event": "tool.started", "tool": "terminal"})
        rej._przejdz(p, "zatrzymywanie", stop_lokalny=True)
        rej._koniec_ze_statusu(p, wynik)
        await asyncio.sleep(0)
        return rej.db.przebiegi_watku(wid)

    przebiegi = asyncio.run_coroutine_threadsafe(zakoncz(), swiat.sil.loop).result(5)
    assert len(przebiegi) == 1 and przebiegi[0]["stop_lokalny"]


def test_ponow_bez_zapisanej_tury_wysyla_calosc(swiat):
    out = swiat.nowy("@teste2ea [czekaj] zadanie Y")
    pid = out["przebiegi"][0]["id"]
    swiat.do_stanu(pid, "przyjety")
    r = swiat.k.post(f"{P}/przebiegi/{pid}/stop")
    assert r.status_code == 202
    swiat.do_stanu(pid, "zatrzymane")
    assert not swiat.p(pid)["user_msg_id"]
    q = swiat.k.post(f"{P}/przebiegi/{pid}/ponow").json()["przebieg"]
    swiat.do_stanu(q["id"], "przyjety", "pracuje", "gotowe")
    wejscia = [x["cialo"]["input"] for x in swiat.brama.runs("test-e2e-a")]
    assert len(wejscia) == 2 and all("zadanie Y" in w for w in wejscia)
    run2 = swiat.p(q["id"])["run_id"]
    swiat.brama.zwolnij(run2)
    swiat.do_stanu(q["id"], "gotowe")
    wiersze = [w for w in swiat.brama.wiersze("test-e2e-a") if w["role"] == "user" and "zadanie Y" in w["content"]]
    assert len(wiersze) == 1
    # Ponów działa tylko z blad/przerwane/zgubione/zatrzymane
    assert swiat.k.post(f"{P}/przebiegi/{q['id']}/ponow").json()["blad"]["kod"] == "nieaktywny"


# ----------------------------------------------------------------------------------------------- limity

def test_limit_globalny_i_429(swiat_limit1):
    s = swiat_limit1
    a = s.nowy("@teste2ea [wolno:1] pierwszy")["przebiegi"][0]["id"]
    s.do_stanu(a, "pracuje", "przyjety")
    b = s.nowy("@teste2eb drugi")["przebiegi"][0]["id"]
    czekaj(lambda: s.p(b)["stan"] == "kolejka" and s.p(b)["powod"] == "limit", opis="kolejka(limit)")
    s.do_stanu(a, "gotowe")
    s.do_stanu(b, "gotowe")
    s.brama.limit_429 = 1
    c = s.nowy("@teste2ea trzeci")["przebiegi"][0]["id"]
    czekaj(lambda: s.p(c)["powod"] == "limit" or s.p(c)["stan"] == "gotowe", opis="429 → kolejka(limit)")
    s.do_stanu(c, "gotowe", czas=15)
    assert s.p(c)["proby"] >= 2


def test_obrazy_i_limit_rozmiaru(swiat):
    dane = "data:image/png;base64," + base64.b64encode(PNG).decode()
    out = swiat.nowy("@teste2ea popatrz", obrazy=[{"nazwa": "zrzut.svg", "dane": dane}])
    wid, pid = out["watek"]["id"], out["przebiegi"][0]["id"]
    obraz = out["wpis"]["obrazy"][0]
    assert obraz["mime"] == "image/png" and obraz["path"].endswith(".png") and "dane" not in obraz
    swiat.do_stanu(pid, "gotowe")
    wejscie = swiat.brama.runs("test-e2e-a")[0]["cialo"]["input"]
    czesci = wejscie[0]["content"]
    assert czesci[1]["type"] == "image_url" and czesci[1]["image_url"]["url"].startswith("data:image/png;base64,")
    assert f"📎 {obraz['path']}" in czesci[0]["text"]
    wiersz = next(w for w in swiat.brama.wiersze("test-e2e-a") if w["role"] == "user")
    assert wiersz["content"].endswith("\n[screenshot]")
    assert not any(x["rodzaj"] == "obca" for x in swiat.k.get(f"{P}/rozmowy/{wid}/os").json()["pozycje"])
    # 7,5 MB zakodowanych obrazów: 413 za_duze, zanim cokolwiek pójdzie do bramy
    ile = len(swiat.brama.dziennik)
    duzy = "data:image/png;base64," + "A" * 7_500_000
    r = swiat.wyslij(wid, "@teste2ea duży", obrazy=[{"nazwa": "a.png", "dane": duzy}])
    assert r.status_code == 413 and r.json()["blad"]["kod"] == "za_duze"
    svg = "data:image/svg+xml;base64," + base64.b64encode(b"<svg xmlns='http://www.w3.org/2000/svg'/>").decode()
    r = swiat.wyslij(wid, "@teste2ea svg", obrazy=[{"nazwa": "a.svg", "dane": svg}])
    assert r.status_code == 415 and r.json()["blad"]["kod"] == "zly_obraz"
    assert len(swiat.brama.dziennik) == ile


# ----------------------------------------------------------------------------------------------- zgoda, stop, dopisz

def test_zgoda_odpowiedz_i_wygasniecie(swiat):
    out = swiat.nowy("@teste2ea [zgoda] usuń pliki")
    wid, pid = out["watek"]["id"], out["przebiegi"][0]["id"]
    swiat.do_stanu(pid, "czeka_na_zgode")
    z = swiat.k.get(f"{P}/przebiegi/{pid}").json()["przebieg"]["zgoda"]
    assert z["wybory"] == ["once", "session", "deny"] and z["ryzyko"] == "Agent chce usunąć pliki"
    # 29.11 właściciel: karta zgody = zdanie, co krok robi (ostatnie zdanie komentarza agenta przed krokiem) + polecenie
    assert z["co"] == "Usuwam katalog testowy." and z["polecenie"] == "rm -rf /tmp/jarvo-e2e-zgoda"
    assert swiat.k.get(f"{P}/rozmowy/{wid}").json()["watek"]["status"] == "czeka"
    r = swiat.k.post(f"{P}/przebiegi/{pid}/zgoda", json={"wybor": "zawsze", "request_id": z["request_id"]})
    assert r.status_code == 422 and r.json()["blad"]["kod"] == "zly_wybor"
    r = swiat.k.post(f"{P}/przebiegi/{pid}/zgoda", json={"wybor": "deny", "request_id": z["request_id"]})
    assert r.status_code == 200, r.text
    swiat.do_stanu(pid, "gotowe")
    assert swiat.sil.rejestr.widok(swiat.p(pid))["tekst_dotad"].endswith("zgoda:deny Odpowiedź: usuń pliki")
    # druga prośba bez odpowiedzi: po 2 s (approvals.timeout profilu) wygasa, przebieg wraca do pracuje
    drugi = swiat.wyslij(wid, "@teste2ea [zgoda] znowu").json()["przebiegi"][0]["id"]
    swiat.do_stanu(drugi, "czeka_na_zgode")
    rid = swiat.p(drugi)["zgoda"]["request_id"]
    p = czekaj(lambda: (lambda q: q if (q.get("zgoda") or {}).get("wygasla") else None)(swiat.p(drugi)), 8, "wygasła")
    assert p["stan"] == "pracuje"
    run = swiat.brama.przebiegi[p["run_id"]]
    assert run.status == "waiting_for_approval"                 # brama dalej czeka, aplikacja nie
    r = swiat.k.post(f"{P}/przebiegi/{drugi}/zgoda", json={"wybor": "once", "request_id": rid})
    assert r.status_code == 409 and r.json()["blad"]["kod"] == "zgoda_wygasla"
    assert swiat.k.post(f"{P}/przebiegi/{drugi}/stop").status_code == 202
    swiat.do_stanu(drugi, "zatrzymane")


def test_zgoda_numer_prosby_z_hermesa_1_0_8(swiat):
    """Hermes 1.0.8 podaje numer prośby jako `prompt_id`: karta zgody ma numer, a przycisk działa."""
    pid = swiat.nowy("@teste2ea [zgoda-1.0.8] usuń pliki")["przebiegi"][0]["id"]
    swiat.do_stanu(pid, "czeka_na_zgode")
    z = swiat.k.get(f"{P}/przebiegi/{pid}").json()["przebieg"]["zgoda"]
    assert z["request_id"].startswith("req_") and z["wybory"] == ["once", "deny", "session", "always"]
    r = swiat.k.post(f"{P}/przebiegi/{pid}/zgoda", json={"wybor": "once", "request_id": z["request_id"]})
    assert r.status_code == 200, r.text
    swiat.do_stanu(pid, "gotowe")
    assert swiat.sil.rejestr.widok(swiat.p(pid))["tekst_dotad"].endswith("zgoda:once Odpowiedź: usuń pliki")


def test_zgoda_brama_odmawia_pierwsza(swiat):
    # Hermes liczy ten sam approvals.timeout i zwykle odmawia przed kontrolą co 1 s (bez approval.responded):
    # zdarzenie pracy tuż przed wygasa_at to wygaśnięcie (zgoda.wygasla), a nie „pracuje” z wyczyszczoną zgodą
    swiat.brama.czas_zgody = 1.6
    out = swiat.nowy("@teste2ea [zgoda] usuń pliki")
    pid = out["przebiegi"][0]["id"]
    swiat.do_stanu(pid, "czeka_na_zgode")
    rid = swiat.p(pid)["zgoda"]["request_id"]
    p = swiat.do_stanu(pid, "gotowe", czas=15)
    assert [d["zgoda"]["wygasla"] for _t, d in swiat.ramki("przebieg.zgoda") if d["id"] == pid] == [False, True]
    assert p["zgoda"]["wygasla"] is True
    assert swiat.sil.rejestr.widok(p)["tekst_dotad"].endswith("zgoda:czas Odpowiedź: usuń pliki")
    r = swiat.k.post(f"{P}/przebiegi/{pid}/zgoda", json={"wybor": "once", "request_id": rid})
    assert r.status_code == 409 and r.json()["blad"]["kod"] == "zgoda_wygasla"
    assert any("czas na zgodę minął" in x for x in swiat.logi)

def test_dopisz_w_trakcie_pracy(swiat):
    out = swiat.nowy("@teste2ea [wolno:2] strona")
    wid, pid = out["watek"]["id"], out["przebiegi"][0]["id"]
    swiat.do_stanu(pid, "pracuje")
    r = swiat.k.post(f"{P}/przebiegi/{pid}/dopisz", json={"tekst": "dodaj NIP"})
    assert r.status_code == 200, r.text
    q = r.json()["przebieg"]
    assert q["stan"] == "dopisany" and q["dopisany_do"] == pid
    swiat.do_stanu(pid, "gotowe")
    swiat.do_stanu(q["id"], "wlaczony")
    assert "dopisane: dodaj NIP" in swiat.brama.przebiegi[swiat.p(pid)["run_id"]].odpowiedz
    wpis = swiat.sil.db.wpis(swiat.p(q["id"])["wpis_id"])
    assert wpis["dane"] == {"dopisane_do": pid}
    os_ = swiat.k.get(f"{P}/rozmowy/{wid}/os").json()["pozycje"]
    assert not any(x["rodzaj"] in ("obca", "dopisano") for x in os_)      # nasz steer pokazuje wpis, nie wiersz
    # dopisz, gdy agent nie pracuje: 409 (UI proponuje kolejkę)
    r = swiat.k.post(f"{P}/przebiegi/{pid}/dopisz", json={"tekst": "za późno"})
    assert r.status_code == 409 and r.json()["blad"]["kod"] == "nieaktywny"


def test_enter_w_trakcie_pracy_dopisuje(swiat):
    """Panel wysyła z `tryb_kolejki: "dopisz"` (Enter jak w terminalu): wiadomość do pracującego agenta idzie od razu do
    trwającej tury (`dopisany` → `wlaczony`, wpis z `dopisane_do`, bez kolejki); do agenta bez pracy normalnie, bez
    ostrzeżeń; tura czekająca na zgodę nie przyjmuje steera (brama: tylko `running`) = kolejka z powodem `zgoda`."""
    out = swiat.nowy("@teste2ea [wolno:2] strona")
    wid, pid = out["watek"]["id"], out["przebiegi"][0]["id"]
    swiat.do_stanu(pid, "pracuje")
    r = swiat.wyslij(wid, "@teste2ea dodaj NIP", tryb_kolejki="dopisz")
    assert r.status_code == 202, r.text
    d = r.json()
    (q,) = d["przebiegi"]
    assert q["stan"] == "dopisany" and q["dopisany_do"] == pid and not d["ostrzezenia"]
    assert d["wpis"]["dane"]["dopisane_do"] == pid and swiat.p(q["id"])["wpis_id"] == d["wpis"]["id"]
    # migawka tury niesie cięcie dymka w miejscu dopisku (przeładowany panel dzieli dymek tak samo, 25.11)
    m = swiat.k.get(f"{P}/przebiegi/{pid}").json()["przebieg"]
    assert [c["wpis"] for c in m["ciecia"]] == [d["wpis"]["id"]] and m["ciecia"][0]["tekst"] <= len(m["tekst_dotad"])
    swiat.do_stanu(pid, "gotowe")
    swiat.do_stanu(q["id"], "wlaczony")
    assert "dodaj NIP" in swiat.brama.przebiegi[swiat.p(pid)["run_id"]].odpowiedz
    r = swiat.wyslij(wid, "@teste2ea [zgoda] usuń pliki", tryb_kolejki="dopisz")       # nic nie pracuje: zwykła wysyłka
    (z,) = r.json()["przebiegi"]
    assert z["stan"] == "kolejka" and not r.json()["ostrzezenia"]
    swiat.do_stanu(z["id"], "czeka_na_zgode")
    r = swiat.wyslij(wid, "@teste2ea i jeszcze to", tryb_kolejki="dopisz")
    assert r.json()["ostrzezenia"] == ["dopisz_niemozliwe:zgoda"] and r.json()["przebiegi"][0]["stan"] == "kolejka"
    assert "dopisane_do" not in r.json()["wpis"]["dane"]


def test_kolejka_dopisuje_sie_sama_do_trwajacej_tury(swiat_auto):
    """Wiadomość, która czeka w kolejce (wysłana, zanim tura ruszyła, albo sprzed wdrożenia), dyspozytor sam dopisuje
    do tury członka, gdy tylko ta przyjmuje dopiski (`pracuje`), zamiast czekać na jej koniec."""
    s = swiat_auto
    out = s.nowy("@teste2ea [wolno:3] strona")
    wid, pid = out["watek"]["id"], out["przebiegi"][0]["id"]
    q = s.wyslij(wid, "@teste2ea dodaj NIP").json()["przebiegi"][0]["id"]     # domyślnie „czekaj”: najpierw kolejka
    s.do_stanu(q, "dopisany", "wlaczony")
    assert s.p(q)["dopisany_do"] == pid
    s.do_stanu(pid, "gotowe")
    s.do_stanu(q, "wlaczony")
    assert "dodaj NIP" in s.brama.przebiegi[s.p(pid)["run_id"]].odpowiedz
    assert any("dopisany sam" in linia for linia in s.logi)


def test_wyslij_teraz_do_trwajacej_pracy_z_kolejki(swiat):
    """„Wyślij teraz do trwającej pracy” przy wiadomości w kolejce (pusty tekst: bierze treść z kolejki), także
    `wstrzymane`; gdy nic nie pracuje, 409 z powodem dla właściciela; pusty dopisek do trwającej tury = 422."""
    out = swiat.nowy("@teste2ea [wolno:3] strona")
    wid, pid = out["watek"]["id"], out["przebiegi"][0]["id"]
    q = swiat.wyslij(wid, "@teste2ea dodaj REGON").json()["przebiegi"][0]["id"]
    swiat.do_stanu(pid, "pracuje")
    czekaj(lambda: swiat.p(q)["powod"] == "zajety_agent")
    assert swiat.k.post(f"{P}/przebiegi/{pid}/dopisz", json={}).status_code == 422
    r = swiat.k.post(f"{P}/przebiegi/{q}/dopisz", json={"klucz": "kW1"})
    assert r.status_code == 200, r.text
    assert r.json()["przebieg"]["stan"] == "dopisany" and r.json()["przebieg"]["dopisany_do"] == pid
    swiat.do_stanu(pid, "gotowe")
    swiat.do_stanu(q, "wlaczony")
    p2 = swiat.wyslij(wid, "@teste2ea [wolno:4] dalej").json()["przebiegi"][0]["id"]
    q2 = swiat.wyslij(wid, "@teste2ea po Stopie").json()["przebiegi"][0]["id"]
    swiat.do_stanu(p2, "pracuje")
    swiat.k.post(f"{P}/przebiegi/{p2}/stop")
    swiat.do_stanu(p2, "zatrzymane")
    czekaj(lambda: swiat.p(q2)["powod"] == "wstrzymane")
    r = swiat.k.post(f"{P}/przebiegi/{q2}/dopisz", json={})
    assert r.status_code == 409 and "nie pracuje" in r.json()["blad"]["komunikat"]
    assert swiat.p(q2)["stan"] == "kolejka" and swiat.p(q2)["powod"] == "wstrzymane"


def test_stop_wstrzymuje_kolejke_i_wyslij_teraz(swiat):
    out = swiat.nowy("@teste2ea [wolno:3] długie")
    wid, pid = out["watek"]["id"], out["przebiegi"][0]["id"]
    swiat.do_stanu(pid, "pracuje")
    drugi = swiat.wyslij(wid, "@teste2ea następne").json()["przebiegi"][0]["id"]
    czekaj(lambda: swiat.p(drugi)["powod"] == "zajety_agent")
    r = swiat.k.post(f"{P}/przebiegi/{pid}/zatrzymaj")
    assert r.status_code == 202 and r.json()["przebieg"]["stan"] in ("zatrzymywanie", "zatrzymane")
    swiat.do_stanu(pid, "zatrzymane")
    assert swiat.p(drugi)["stan"] == "kolejka" and swiat.p(drugi)["powod"] == "wstrzymane"
    M.przebiegi.ODPYTANIE_S, odpytanie = 0.3, M.przebiegi.ODPYTANIE_S     # częstsze rundy: szybszy test
    try:
        _po_cyklach(_liczone(swiat.sil.rejestr, "_runda"), 3, "trzy pełne rundy dyspozytora")   # nie rusza go
    finally:
        M.przebiegi.ODPYTANIE_S = odpytanie
    assert swiat.p(drugi)["stan"] == "kolejka" and not swiat.p(drugi).get("run_id")
    assert swiat.k.post(f"{P}/przebiegi/{pid}/stop").json()["blad"]["kod"] == "nieaktywny"
    r = swiat.k.post(f"{P}/przebiegi/{drugi}/wyslij")
    assert r.status_code == 200, r.text
    swiat.do_stanu(drugi, "gotowe")
    # anuluj działa tylko w kolejce
    assert swiat.k.post(f"{P}/przebiegi/{drugi}/anuluj").json()["blad"]["kod"] == "nieaktywny"


def test_czeka_na_dzierzawe_obcej_tury(swiat):
    out = swiat.nowy("@teste2ea pierwsza")
    wid, pid = out["watek"]["id"], out["przebiegi"][0]["id"]
    swiat.do_stanu(pid, "gotowe")
    sid = swiat.p(pid)["sesja_id"]
    swiat.brama.dzierzawa("test-e2e-a", sid)                 # budzenie kartą trzyma sesję
    drugi = swiat.wyslij(wid, "@teste2ea po budzeniu").json()["przebiegi"][0]["id"]
    czekaj(lambda: swiat.p(drugi)["powod"] == "tura", opis="kolejka(tura)")
    M.przebiegi.ODPYTANIE_S, odpytanie = 0.3, M.przebiegi.ODPYTANIE_S
    try:
        _po_cyklach(_liczone(swiat.sil.rejestr, "_runda"), 2, "dwie pełne rundy dyspozytora")
    finally:
        M.przebiegi.ODPYTANIE_S = odpytanie
    assert swiat.p(drugi)["stan"] == "kolejka"
    swiat.brama.zwolnij_dzierzawe("test-e2e-a", sid)
    swiat.sil.rejestr.zmiana_stanu("test-e2e-a")
    swiat.do_stanu(drugi, "gotowe")


def test_strumien_urwany_przechodzi_na_odpytywanie(swiat):
    pid = swiat.nowy("@teste2ea [urwij] krótko")["przebiegi"][0]["id"]
    p = swiat.do_stanu(pid, "gotowe")
    assert p["odlaczony"] == 1
    assert swiat.sil.rejestr.widok(p)["tekst_dotad"] == "…Odpowiedź: krótko"


# ----------------------------------------------------------------------------------------------- trasy i praca

def test_trasy_bledy_i_walidacja(swiat):
    k = swiat.k
    assert k.get(f"{P}/rozmowy/w_zly").json()["blad"]["kod"] == "brak"
    assert k.get(f"{P}/przebiegi/p_00000000000000000000a").status_code == 404
    r = k.post(f"{P}/rozmowy", json={"koordynator": "nieznany"})
    assert r.status_code == 422 and r.json()["blad"]["kod"] == "zly_koordynator"
    wid = k.post(f"{P}/rozmowy", json={"tytul": "Pusta"}).json()["watek"]["id"]
    assert swiat.wyslij(wid, "   ").json()["blad"]["kod"] == "pusta_tresc"
    r = swiat.wyslij(wid, "x", adresaci=["jarvo-nikt"])
    assert r.status_code == 422 and r.json()["blad"]["kod"] == "nieznany_agent"
    r = swiat.wyslij(wid, "x", zalaczniki=["/etc/passwd"])
    assert r.status_code == 422 and r.json()["blad"]["kod"] == "zla_sciezka"
    r = k.post(f"{P}/rozmowy/{wid}/wiadomosci", json={"tekst": "x" * 400_001, "klucz": "a"})
    assert r.status_code == 422 and r.json()["blad"]["kod"] == "zle_dane"
    r = k.post(f"{P}/rozmowy/{wid}/wiadomosci", content="x=1", headers={"Content-Type": "text/plain",
                                                                         "Sec-Fetch-Site": "cross-site"})
    assert r.status_code == 403 and r.json()["blad"]["kod"] == "csrf"
    # lista, zmiana, kosz, przywrócenie
    assert [w["id"] for w in k.get(f"{P}/rozmowy").json()["watki"]] == [wid]
    w = k.patch(f"{P}/rozmowy/{wid}", json={"tytul": "Nowy  tytuł", "przypiety": True}).json()["watek"]
    assert w["tytul"] == "Nowy tytuł" and w["przypiety"] == 1 and w["tytul_zrodlo"] == "wlasciciel"
    assert k.delete(f"{P}/rozmowy/{wid}").status_code == 204
    assert k.get(f"{P}/rozmowy").json()["watki"] == []
    assert [w["id"] for w in k.get(f"{P}/rozmowy", params={"filtr": "kosz"}).json()["watki"]] == [wid]
    assert swiat.wyslij(wid, "@teste2ea x").json()["blad"]["kod"] == "w_koszu"
    assert k.post(f"{P}/rozmowy/{wid}/przywroc").json()["watek"]["usuniety_at"] is None


def test_archiwum_z_praca_wymaga_wyboru_i_praca_json(swiat):
    out = swiat.nowy("@teste2ea [wolno:3] w toku")
    wid, pid = out["watek"]["id"], out["przebiegi"][0]["id"]
    swiat.do_stanu(pid, "pracuje")
    praca = swiat.jarvo / "state" / "praca.json"
    # czytaj_tekst: na Windows odczyt w chwili os.replace obserwatora to odmowa dostępu, choć plik jest cały
    dane = czekaj(lambda: praca.exists() and (lambda d: d if d["aktywne"] >= 1 else None)(
        json.loads(przenosne.czytaj_tekst(praca))), opis="praca.json z pracą")
    assert dane["opis"] == ["Test A: rozmowa"]
    r = swiat.k.patch(f"{P}/rozmowy/{wid}", json={"archiwum": True})
    assert r.status_code == 409 and r.json()["blad"]["kod"] == "praca_trwa"
    assert r.json()["blad"]["przebiegi"][0]["id"] == pid
    r = swiat.k.patch(f"{P}/rozmowy/{wid}", json={"archiwum": True, "praca": "zatrzymaj"})
    assert r.status_code == 200 and r.json()["watek"]["archiwum"] == 1
    swiat.do_stanu(pid, "zatrzymane")
    czekaj(lambda: json.loads(przenosne.czytaj_tekst(praca))["aktywne"] == 0, opis="praca.json bez pracy")
    zdrowie = swiat.sil.zdrowie()
    assert zdrowie["silnik"] == "ok" and zdrowie["obserwator"]["bledy"] == 0


def test_karty_pracy_z_tablicy(swiat):
    """GET /karty i /karty/{id} (karty.py): stan przekazania z tablicy kanbana dla żywej karty w wątku."""
    import sqlite3
    conn = sqlite3.connect(swiat.home / "kanban.db")
    conn.executescript("""
    CREATE TABLE tasks (id TEXT PRIMARY KEY, title TEXT, assignee TEXT, status TEXT, created_at INTEGER, started_at INTEGER,
      completed_at INTEGER, last_heartbeat_at INTEGER, current_run_id INTEGER, result TEXT);
    CREATE TABLE task_runs (id INTEGER PRIMARY KEY, task_id TEXT, profile TEXT, status TEXT, started_at INTEGER,
      ended_at INTEGER, outcome TEXT, summary TEXT, metadata TEXT);
    CREATE TABLE task_events (id INTEGER PRIMARY KEY AUTOINCREMENT, task_id TEXT, run_id INTEGER, kind TEXT, payload TEXT,
      created_at INTEGER);
    INSERT INTO tasks VALUES ('t_0000abcd', 'Audyt', 'jarvo', 'done', 1, 2, 9, 8, NULL, NULL);
    INSERT INTO task_runs VALUES (1, 't_0000abcd', 'test-e2e-a', 'review', 2, 5, 'review_requested', 'Raport z 5 problemami.',
      '{"artifacts": ["out/audyt.md"]}');
    INSERT INTO task_runs VALUES (2, 't_0000abcd', 'jarvo', 'done', 6, 9, 'completed', 'Zatwierdzam.', NULL);
    """)
    conn.commit()
    conn.close()
    k = swiat.k.get(f"{P}/karty", params={"id": "t_0000abcd,t_nieznana0,zle"}).json()["karty"]
    assert list(k) == ["t_0000abcd"]
    assert k["t_0000abcd"]["etap"] == "gotowe" and k["t_0000abcd"]["agent"] == "test-e2e-a"
    assert k["t_0000abcd"]["podsumowanie"] == "Raport z 5 problemami." and k["t_0000abcd"]["ocena"] == "Zatwierdzam."
    karta = swiat.k.get(f"{P}/karty/t_0000abcd").json()["karta"]
    assert [p["rola"] for p in karta["przebieg"]] == ["praca", "ocena"]
    assert swiat.k.get(f"{P}/karty/t_ffffffff").status_code == 404
    assert swiat.k.get(f"{P}/karty/zle-id").status_code == 404
    assert swiat.k.get(f"{P}/karty", headers={"Sec-Fetch-Site": "same-site"}).status_code == 403


def test_blad_braku_logowania_od_razu_bez_czeka_na_ture(swiat, monkeypatch):
    """8.12 B: tura na dostawcę bez logowania/klucza kończy się OD RAZU jednym zdaniem
    („ChatGPT nie jest zalogowany: zaloguj się w Ustawienia › Model albo wybierz inny model.”), bez wiszenia
    w `czeka_na_ture`. Testuje trzy ścieżki, które na starym kodzie gubiły błąd albo wieszały turę:
    1) błąd bramy `run.failed` z `_ProviderAuthResolutionError` / `no Codex OAuth token found` (bez `turn_exit_reason`),
    2) sprawdzenie przed wysłaniem w `Rejestr._wyslij` (np. config.yaml ręcznie zmieniony na wylogowanego dostawcę),
    3) cichy przebieg w `przyjety` z aktywną dzierżawą, gdy brama ma już `status: failed` (`kontrola` nie wiesza w `czeka_na_ture`)."""
    rej = swiat.sil.rejestr
    cel_kom = "ChatGPT nie jest zalogowany: zaloguj się w Ustawienia › Model albo wybierz inny model."

    # 1) Brama zwraca run.failed z tekstem _ProviderAuthResolutionError (bez turn_exit_reason) -> na starym kodzie
    #    _koniec_ze_statusu gubiło to jako ogólne „Praca się nie udała” (kod: model)
    w1 = swiat.k.post(f"{P}/rozmowy", json={"tytul": "Auth SSE"}).json()["watek"]["id"]
    na_petli = lambda coro: asyncio.run_coroutine_threadsafe(coro, swiat.sil.loop).result(5)  # noqa: E731

    async def _zlec_i_fail():
        p = rej.zlec(watek_id=w1, wpis_id=None, agent="jarvo", prosba="hej", lancuch_id="l_auth_1")
        p = rej._przejdz(p, "wysylanie")
        p = rej._przejdz(p, "przyjety", run_id="run_codex_fail", przyjety_at=rej.zegar())
        rej._zdarzenie(p["id"], {
            "event": "run.failed",
            "run_id": "run_codex_fail",
            "error": "⚠️ Provider authentication failed: resolve_provider_client: openai-codex requested but no Codex OAuth token found (run: hermes model)",
        })
        return rej.db.przebieg(p["id"])
    p1 = na_petli(_zlec_i_fail())
    assert p1["stan"] == "blad"
    assert p1["blad"]["kod"] == "brak_logowania"
    assert p1["blad"]["komunikat"] == cel_kom
    assert "—" not in p1["blad"]["komunikat"] and "–" not in p1["blad"]["komunikat"]

    # 2) Pre-flight w _wyslij: profil skonfigurowany ręcznie na wylogowanego ChatGPT -> błąd OD RAZU, zero POST /v1/runs
    przed = len(swiat.brama.runs("jarvo"))
    monkeypatch.setattr(rej, "dostawca_profilu", lambda _a: "openai-codex")
    monkeypatch.setattr(rej, "sprawdz_dostawce", lambda _a, slug: {"dziala": False, "sposob": "oauth", "zewnetrzny": False}
                        if slug == "openai-codex" else {"dziala": True, "sposob": "klucz", "zewnetrzny": False})
    out2 = swiat.nowy("sprawdź serwer")
    pid2 = out2["przebiegi"][0]["id"]
    p2 = swiat.do_stanu(pid2, "blad")
    assert p2["blad"]["kod"] == "brak_logowania" and p2["blad"]["komunikat"] == cel_kom
    assert len(swiat.brama.runs("jarvo")) == przed
    assert "czeka_na_ture" not in swiat.stany(pid2)

    # 3) Kontrola nie przerzuca w czeka_na_ture przebiegu, który w bramie już padł (stary kod nie pytał brama.stan przed 90 s)
    monkeypatch.setattr(rej, "sprawdz_dostawce", None)
    monkeypatch.setattr(swiat.sil.czytnik, "dzierzawa", lambda *_a, **_k: {"sesja_id": "s_x", "platforma": "api_server"})
    oryg_stan = swiat.sil.brama.stan
    async def _stan_failed(_agent, _run_id):
        return {"status": "failed", "error": "No Codex credentials stored. Run `hermes auth add openai-codex --type oauth`."}
    monkeypatch.setattr(swiat.sil.brama, "stan", _stan_failed)
    async def _kontrola_fail():
        p = rej.zlec(watek_id=w1, wpis_id=None, agent="jarvo", prosba="czeka", lancuch_id="l_auth_2")
        p = rej._przejdz(p, "wysylanie", sesja_id="s_x", wyslany_at=rej.zegar() - 10, payload_sha="abc")
        p = rej._przejdz(p, "przyjety", run_id="run_silent_fail", przyjety_at=rej.zegar() - 10)
        await rej.kontrola()
        return rej.db.przebieg(p["id"])
    p3 = na_petli(_kontrola_fail())
    monkeypatch.setattr(swiat.sil.brama, "stan", oryg_stan)
    assert p3["stan"] == "blad" and p3["blad"]["kod"] == "brak_logowania" and p3["blad"]["komunikat"] == cel_kom


OKNO_ZA_MALE = ("Model LFM3-1.7B-Uncensored-GGUF has a context window of 16,384 tokens, which is below the minimum 64,000 "
                "required by Hermes Agent.  Your local server is serving a 16,384-token window.  Start it with at least 64K "
                "context (llama.cpp: -c 64000; vLLM: --max-model-len; Ollama: OLLAMA_CONTEXT_LENGTH=64000")


def test_blad_modelu_na_tym_komputerze_mowi_prawdziwy_powod(swiat, monkeypatch):
    """9.12: tura przez model pobrany jednym kliknięciem kończyła się „Local AI nie jest zalogowany” (MacBook) albo
    „Praca się nie udała” z angielskim tekstem w szczegółach (Windows, okno 16 384). Serwer na tym komputerze nie ma
    logowania: błąd mówi po polsku, co naprawdę się stało (okno za małe, serwer nie odpowiada), i nigdy nie każe się
    logować."""
    rej = swiat.sil.rejestr
    monkeypatch.setattr(rej, "dostawca_profilu", lambda _a: "local-ai")
    monkeypatch.setattr(rej, "adres_lokalny", lambda: "http://127.0.0.1:8080/v1")
    w = swiat.k.post(f"{P}/rozmowy", json={"tytul": "Model lokalny"}).json()["watek"]["id"]
    na_petli = lambda coro: asyncio.run_coroutine_threadsafe(coro, swiat.sil.loop).result(5)  # noqa: E731

    def po_bledzie_bramy(tekst: str, lancuch: str) -> dict:
        async def _f():
            p = rej.zlec(watek_id=w, wpis_id=None, agent="jarvo", prosba="yo", lancuch_id=lancuch)
            p = rej._przejdz(p, "wysylanie")
            p = rej._przejdz(p, "przyjety", run_id="run_" + lancuch, przyjety_at=rej.zegar())
            rej._zdarzenie(p["id"], {"event": "run.failed", "run_id": "run_" + lancuch, "error": tekst})
            return rej.db.przebieg(p["id"])
        return na_petli(_f())["blad"]

    okno = po_bledzie_bramy(OKNO_ZA_MALE, "l_lok_1")                     # dosłowny tekst z ekranu znajomego, 9.12 15:03
    assert okno["kod"] == "lokalny_okno" and "16,384" in okno["komunikat"] and "64,000" in okno["komunikat"]
    assert "Zainstaluj model jeszcze raz" in okno["komunikat"] and okno["szczegoly"].startswith("Model LFM3")
    martwy = po_bledzie_bramy("Connection error.", "l_lok_2")
    assert martwy["kod"] == "lokalny_serwer" and "nie odpowiada pod http://127.0.0.1:8080/v1" in martwy["komunikat"]
    auth = po_bledzie_bramy("Provider authentication failed: no credentials for local-ai", "l_lok_3")
    for b in (okno, martwy, auth):
        assert b["kod"].startswith("lokalny_") and "zalogowany" not in b["komunikat"] and "zaloguj" not in b["komunikat"].lower()
        assert "—" not in b["komunikat"] and "–" not in b["komunikat"] and b["komunikat_en"]

    # sprawdzenie przed wysłaniem: serwer naprawdę nie odpowiada -> błąd od razu, bez zdania o logowaniu
    monkeypatch.setattr(rej, "sprawdz_dostawce", lambda _a, _slug: {"dziala": False, "sposob": "lokalny", "zewnetrzny": False})
    pid = swiat.nowy("jesteś?")["przebiegi"][0]["id"]
    przed = swiat.do_stanu(pid, "blad")["blad"]
    assert przed["kod"] == "lokalny_serwer" and "zalogowany" not in przed["komunikat"]


def test_nowa_rozmowa_odrzuca_wylogowanego_dostawce_i_brama_flushes_sse(swiat, monkeypatch):
    """8.12 B: POST /rozmowy z wylogowanym dostawcą modelu zwraca 409 `brak_logowania`; brama.zdarzenia nie gubi
    końcowej ramki `data:` bez pustej linii na końcu strumienia, a `_blad_z` czyta też `detail`."""
    monkeypatch.setattr(swiat.sil.rejestr, "sprawdz_dostawce",
                        lambda _a, slug: {"dziala": False, "sposob": "oauth", "zewnetrzny": False}
                        if slug == "openai-codex" else None)
    r = swiat.k.post(f"{P}/rozmowy", json={
        "wiadomosc": {"tekst": "hej", "klucz": secrets.token_hex(6)},
        "model": {"model": "gpt-5.4", "provider": "openai-codex"},
    })
    assert r.status_code == 409 and r.json()["blad"]["kod"] == "brak_logowania"
    assert r.json()["blad"]["komunikat"] == "ChatGPT nie jest zalogowany: zaloguj się w Ustawienia › Model albo wybierz inny model."

    # brama._blad_z czyta {"detail": ...} i brama.zdarzenia nie gubi końcowej ramki bez pustej linii
    import httpx
    resp = httpx.Response(500, json={"detail": "Provider authentication failed"})
    assert M.brama._blad_z(resp) == ("Provider authentication failed", "")
    class _Transport(httpx.AsyncBaseTransport):
        async def handle_async_request(self, request):
            return httpx.Response(200, content=b'data: {"event":"run.failed","error":"no Codex OAuth token found"}')
    async def _czytaj():
        async with httpx.AsyncClient(transport=_Transport()) as http:
            kb = M.brama.KlientBramy("http://brama", lambda _a: "k", http=http)
            return [ev async for ev in kb.zdarzenia("jarvo", "run_1")]
    evy = asyncio.run(_czytaj())
    assert evy == [{"event": "run.failed", "error": "no Codex OAuth token found"}]


def test_blad_logowania_glownego_dostawcy_przy_modelu_lokalnym_to_nie_blad_serwera():
    """9.12, Mac właściciela: tura z modelem lokalnym wróciła z bramy z „Provider authentication failed: No Codex
    credentials stored” (Hermes sprawdza głównego dostawcę przed każdą turą), a panel napisał „Serwer modelu na tym
    komputerze zwrócił błąd”. To błąd logowania głównego modelu: mówimy, który i co zrobić; prawdziwe błędy serwera
    lokalnego zostają błędami serwera."""
    surowy = ("⚠️ Provider authentication failed: No Codex credentials stored. Run `hermes -p jarvo auth add openai-codex "
              "--type oauth` to authenticate. Run `hermes -p jarvo model` to re-authenticate.")
    b = M.przebiegi.blad_uwierzytelnienia(surowy, "auth_error", "local-ai", model="MiniCPM5")
    assert b["kod"] == "brak_logowania" and "Główny model Jarva (" in b["komunikat"] and "main model" in b["komunikat_en"]
    assert "Serwer modelu na tym komputerze" not in b["komunikat"]
    lokalny = M.przebiegi.blad_uwierzytelnienia("APIConnectionError: Connection error. [Errno 61] Connection refused",
                                                "provider_error", "local-ai", model="MiniCPM5")
    assert lokalny["kod"].startswith("lokalny_")


def test_za_duza_rozmowa_dla_modelu_mowi_to_po_polsku_z_liczbami():
    """9.12 19:25: Hacker przełączony na model z oknem 272 tys. przy historii 476 tys. tokenów; Hermes streszczał ją
    2 minuty, tura skończyła się „Praca się nie udała” z angielskim tekstem w szczegółach. Błąd mówi, ile ma rozmowa,
    ile okno i co zrobić."""
    surowy = ("Context compression could not bring this session under the model's context window (~476,140 tokens vs "
              "272,000). The provider call was not sent. Start a new session with /new; this session is too large to "
              "compress further.")
    b = M.przebiegi.blad_za_duzej_rozmowy(surowy, "context_compression_timeout")
    assert b["kod"] == "rozmowa_za_duza" and "476 tys." in b["komunikat"] and "272 tys." in b["komunikat"]
    assert "większym oknem" in b["komunikat"] and "476k" in b["komunikat_en"] and b["szczegoly"] == surowy
    assert M.przebiegi.blad_za_duzej_rozmowy("", "context_compression_timeout")["kod"] == "rozmowa_za_duza"
    assert M.przebiegi.blad_za_duzej_rozmowy("HTTP 429 rate limited", "provider_error") is None


def test_tura_ktora_streszcza_historie_mowi_to_zamiast_konczy_poprzednie_zadanie(swiat, monkeypatch):
    """Ta sama sprawa: przez 2 minuty streszczania panel pisał „Kończy poprzednie zadanie” i właściciel nacisnął Stop.
    Gdy historia przekracza 0,8 okna modelu tury, przebieg czekający na turę ma powód `streszczanie`; mniejsza
    rozmowa czeka jak dotąd."""
    rej = swiat.sil.rejestr
    w = swiat.k.post(f"{P}/rozmowy", json={"tytul": "Długa rozmowa"}).json()["watek"]["id"]
    na_petli = lambda coro: asyncio.run_coroutine_threadsafe(coro, swiat.sil.loop).result(5)  # noqa: E731
    monkeypatch.setattr(swiat.sil.czytnik, "dzierzawa", lambda *_a, **_k: {"sesja_id": "s_x", "platforma": "api_server"})

    async def _zywa(_agent, _run_id):
        return {"status": "running"}
    monkeypatch.setattr(swiat.sil.brama, "stan", _zywa)
    pytane = []
    for n, (rozmiar, powod) in enumerate((({"kontekst": 476_140, "okno": 272_000}, "streszczanie"),
                                          ({"kontekst": 40_000, "okno": 272_000}, ""), (None, ""),
                                          ({"kontekst": 151_000, "okno": 1_050_000, "streszcza": True}, "streszczanie"))):
        monkeypatch.setattr(rej, "rozmiar_rozmowy", lambda agent, rodowod, wybrany, r=rozmiar: pytane.append(wybrany) or r)

        async def _kontrola(n=n):
            p = rej.zlec(watek_id=w, wpis_id=None, agent="jarvo", prosba="hej", lancuch_id=f"l_str_{n}")
            p = rej._przejdz(p, "wysylanie", sesja_id="s_x", wyslany_at=rej.zegar() - 10, payload_sha="abc")
            p = rej._przejdz(p, "przyjety", run_id=f"run_str_{n}", przyjety_at=rej.zegar() - 10)
            await rej.kontrola()
            p = rej.db.przebieg(p["id"])
            rej._koniec(p, "zatrzymane")
            return p
        p = na_petli(_kontrola())
        assert p["stan"] == "czeka_na_ture" and (p.get("powod") or "") == powod, (rozmiar, p["stan"], p.get("powod"))
    assert len(pytane) == 4


def test_streszczanie_w_logu_start_bez_konca(tmp_path):
    """10.12: Hacker na subskrypcji ChatGPT (okno 272 tys. zna tylko zalogowany Hermes, panel liczył 1,05 mln) streszczał
    163 s, a panel pisał „czeka na turę”. Fakt streszczania panel bierze z agent.log: start kompresji sesji bez końca."""
    from hq.plugin.silnik import streszczanie_w_logu
    log = tmp_path / "agent.log"
    start = "2026-12-10 16:36:51,685 INFO agent.conversation_compression: context compression started: session=s_a messages=1430"
    koniec = "2026-12-10 16:39:34,676 INFO agent.conversation_compression: context compression done: session=s_a messages=1430->73"
    przerwane = '2026-12-09 19:27:54,101 INFO x: context compression attempt telemetry: {"event":"compression_attempt","session_id":"s_a"}'
    log.write_text(start + "\n")
    assert streszczanie_w_logu(log, ["s_a"]) and not streszczanie_w_logu(log, ["s_ab"]) and not streszczanie_w_logu(log, [])
    log.write_text(start + "\n" + koniec + "\n")
    assert not streszczanie_w_logu(log, ["s_a"])
    log.write_text(start + "\n" + przerwane + "\n")
    assert not streszczanie_w_logu(log, ["s_a"])
    log.write_text(koniec + "\n" + "x Turn ended: reason=stop session=s_a\n" + start.replace("s_a", "s_b") + "\n")
    assert streszczanie_w_logu(log, ["s_a", "s_b"]) and not streszczanie_w_logu(log, ["s_a"])
    assert not streszczanie_w_logu(tmp_path / "brak.log", ["s_a"])


def test_przebiegi_osi_te_same_co_pelne_i_swieze_po_zmianie(tmp_path):
    """10.12: oś rozmowy dekodowała przy każdym zapytaniu JSON `kroki` wszystkich przebiegów wątku (3,3 MB, ok. 140 ms
    w głównej rozmowie Jarva). `przebiegi_osi` oddaje to samo co `przebiegi_watku` (payload tylko w dopiskach), z pamięci
    dopóki surowe wiersze są te same, i od razu widzi zmianę stanu oraz nowy krok."""
    from conftest import load_script
    db = load_script("hq/plugin/rozmowy.py", "jarvo_test_przebiegi_osi").Rozmowy(tmp_path / "rozmowy.db")
    db.migruj()
    w = db.utworz_watek(tytul="t", koordynator="jarvo")
    wpis = db.dodaj_wpis(w["id"], rodzaj="wlasciciel", tekst="hej")
    p = db.dodaj_przebieg(watek_id=w["id"], wpis_id=wpis["id"], agent="jarvo", lancuch_id=w["id"], payload={"prosba": "hej"})
    bez_payload = lambda lista: [{k: v for k, v in x.items() if k != "payload"} for x in lista]      # noqa: E731
    a = db.przebiegi_osi(w["id"])
    assert bez_payload(a) == bez_payload(db.przebiegi_watku(w["id"])) and a[0]["payload"] == {}
    a[0]["aktywny"] = True                                  # dopisek wołającego nie wraca w następnym odczycie
    assert "aktywny" not in db.przebiegi_osi(w["id"])[0]
    db.zmien_przebieg(p["id"], stan="pracuje", kroki=[{"n": 1, "narzedzie": "terminal"}])
    b = db.przebiegi_osi(w["id"])
    assert b[0]["stan"] == "pracuje" and b[0]["kroki"] == [{"n": 1, "narzedzie": "terminal"}]
    assert bez_payload(b) == bez_payload(db.przebiegi_watku(w["id"]))


def test_odbiorca_widzi_wykonawce_po_zmianie_dostawcy_i_restarcie(swiat, monkeypatch):
    koniec = swiat.brama._koniec

    def wynik(p, status, **pola):
        koniec(p, status, **pola, runtime={"provider": "custom:numes", "model": "deepseek/flash:free",
               "requested": {"provider": "commandcode", "model": "deepseek/flash"}, "inne": "prywatne"})

    monkeypatch.setattr(swiat.brama, "_koniec", wynik)
    out = swiat.nowy("@teste2ea oblicz")
    pid = out["przebiegi"][0]["id"]
    swiat.do_stanu(pid, "gotowe")
    swiat.restart()
    assert swiat.p(pid)["uzycie"]["input_tokens"] == 1
    os_ = swiat.k.get(f"{P}/rozmowy/{out['watek']['id']}/os").json()["pozycje"]
    odpowiedz = next(x for x in os_ if x["rodzaj"] == "agent" and x["przebieg_id"] == pid)
    assert odpowiedz["wykonawca"] == {"dostawca": "Numes", "model": "deepseek/flash:free",
                                       "wybrano": "Command Code · deepseek/flash"}
    assert all("wykonawca" not in x for x in os_ if x["rodzaj"] == "wlasciciel")


def test_pusta_odpowiedz_completed_zawsze_konczy_sie_bledem_na_osi(swiat, monkeypatch):
    """Zadanie A2: gdy Hermes kończy turę statusem `completed` bez żadnej odpowiedzi, kroków ani wpisu w `state.db`
    (np. świeża instalacja bez zalogowanego dostawcy), przebieg nigdy nie znika jako `gotowe`, tylko kończy się
    błędem z komunikatem i przyciskiem do Ustawienia › Model."""
    rej = swiat.sil.rejestr
    w = swiat.k.post(f"{P}/rozmowy", json={"tytul": "Pusta odpowiedź"}).json()["watek"]["id"]
    na_petli = lambda coro: asyncio.run_coroutine_threadsafe(coro, swiat.sil.loop).result(5)  # noqa: E731

    # 1) dostawca nie jest zalogowany -> kod brak_logowania
    monkeypatch.setattr(rej, "dostawca_profilu", lambda _a: "openai-codex")
    monkeypatch.setattr(rej, "sprawdz_dostawce", lambda _a, _d: {"dziala": False, "sposob": "oauth"})

    async def _pusta_auth():
        p = rej.zlec(watek_id=w, wpis_id=None, agent="jarvo", prosba="yo", lancuch_id="l_pusta_1")
        p = rej._przejdz(p, "wysylanie", sesja_id="s_p1", wyslany_at=rej.zegar(), payload_sha="s1")
        p = rej._przejdz(p, "pracuje", run_id="run_p1")
        rej._koniec_ze_statusu(p, {"status": "completed", "output": ""})
        return rej.db.przebieg(p["id"])

    p1 = na_petli(_pusta_auth())
    assert p1["stan"] == "blad" and p1["blad"]["kod"] == "brak_logowania"

    # 2) dostawca wygląda na OK, ale odpowiedź jest zupełnie pusta -> kod pusta_odpowiedz
    monkeypatch.setattr(rej, "sprawdz_dostawce", lambda _a, _d: {"dziala": True, "sposob": "oauth"})

    async def _pusta_ogolna():
        p = rej.zlec(watek_id=w, wpis_id=None, agent="jarvo", prosba="yo", lancuch_id="l_pusta_2")
        p = rej._przejdz(p, "wysylanie", sesja_id="s_p2", wyslany_at=rej.zegar(), payload_sha="s2")
        p = rej._przejdz(p, "pracuje", run_id="run_p2")
        rej._koniec_ze_statusu(p, {"status": "completed", "output": ""})
        return rej.db.przebieg(p["id"])

    p2 = na_petli(_pusta_ogolna())
    assert p2["stan"] == "blad" and p2["blad"]["kod"] == "pusta_odpowiedz"
    assert "Ustawienia › Model" in p2["blad"]["komunikat"]


def test_blad_startu_hermesa_bez_skutkow_ponawia_ture_raz(swiat, monkeypatch):
    """12.12: pierwsza tura po restarcie bramy padła w 9 s na „deadlock detected by _ModuleLock('openai.types.chat')”,
    zanim agent cokolwiek zrobił, i kliknięta zgoda na płatność przepadła po cichu. Taka tura ponawia się sama raz;
    ponowienie, które padnie tak samo, zostaje błędem, a tura z krokami nie ponawia się wcale."""
    rej = swiat.sil.rejestr
    w = swiat.k.post(f"{P}/rozmowy", json={"tytul": "Błąd startu"}).json()["watek"]["id"]
    na_petli = lambda coro: asyncio.run_coroutine_threadsafe(coro, swiat.sil.loop).result(5)  # noqa: E731
    blad = {"status": "failed", "error": "Failed to initialize OpenAI client: deadlock detected by "
                                         "_ModuleLock('openai.types.chat') at 134802852399440"}
    ponowione = []

    async def _ponow(pid):
        ponowione.append(pid)
        return {}
    monkeypatch.setattr(rej, "ponow", _ponow)

    async def _tura(lancuch, ponowienie_z=None, krok=False):
        p = rej.zlec(watek_id=w, wpis_id=None, agent="jarvo", prosba="Zgoda kliknięta", lancuch_id=lancuch,
                     ponowienie_z=ponowienie_z)
        p = rej._przejdz(p, "wysylanie", sesja_id=f"s_{lancuch}", wyslany_at=rej.zegar(), payload_sha=lancuch)
        p = rej._przejdz(p, "pracuje", run_id=f"run_{lancuch}")
        if krok:
            rej._zdarzenie(p["id"], {"event": "tool.started", "tool": "terminal", "preview": "ls"})
        rej._koniec_ze_statusu(p, blad)
        await asyncio.sleep(0.05)
        return rej.db.przebieg(p["id"])

    p1 = na_petli(_tura("l_start_1"))
    assert p1["stan"] == "blad" and ponowione == [p1["id"]]
    na_petli(_tura("l_start_2", ponowienie_z=p1["id"]))          # ponowienie padło tak samo: koniec
    na_petli(_tura("l_start_3", krok=True))                      # agent już działał: bez ponowienia
    assert ponowione == [p1["id"]]


@pytest.mark.parametrize("druga_zmiana", [False, True])
def test_powod_przelaczenia_tylko_dla_potwierdzonego_modelu(swiat, monkeypatch, druga_zmiana):
    rej = swiat.sil.rejestr
    monkeypatch.setattr(rej, "dostawca_profilu", lambda _a: "openai-codex")
    monkeypatch.setattr(rej, "sprawdz_dostawce", lambda _a, d: {"dziala": d == "local-ai"})
    lokalny = {"provider": "local-ai", "model": "qwen3-4b"}
    monkeypatch.setattr(rej, "model_lokalny", lambda _chciany="": lokalny)
    zakoncz = swiat.brama._koniec

    def wynik(p, status, **pola):
        runtime = {"provider": "custom:numes", "model": "deepseek/flash:free"} if druga_zmiana else lokalny
        zakoncz(p, status, **pola, runtime={**runtime, "requested": lokalny})

    monkeypatch.setattr(swiat.brama, "_koniec", wynik)
    out = swiat.nowy("@teste2ea oblicz")
    pid = out["przebiegi"][0]["id"]
    swiat.do_stanu(pid, "gotowe")
    swiat.restart()
    os_ = swiat.k.get(f"{P}/rozmowy/{out['watek']['id']}/os").json()["pozycje"]
    kto = next(x["wykonawca"] for x in os_ if x["rodzaj"] == "agent" and x["przebieg_id"] == pid)
    if druga_zmiana:
        assert kto["dostawca"] == "Numes" and "powod" not in kto
    else:
        assert kto["model"] == "qwen3-4b" and kto["powod"] == "dostawca_niedostepny"


def test_wysylka_kieruje_na_podlaczony_model_lokalny_gdy_glowny_nie_zalogowany(swiat, monkeypatch):
    """Zadanie A2: gdy główny dostawca profilu (`openai-codex`) nie jest zalogowany, a podpięty lokalny model działa
    i użytkownik nie wybrał innego dostawcy wprost, `_wyslij` kieruje turę na `local-ai` zamiast zrywać ją błędem."""
    rej = swiat.sil.rejestr
    w = swiat.k.post(f"{P}/rozmowy", json={"tytul": "Zapas lokalny"}).json()["watek"]["id"]
    na_petli = lambda coro: asyncio.run_coroutine_threadsafe(coro, swiat.sil.loop).result(5)  # noqa: E731

    wyslane = []
    monkeypatch.setattr(rej, "dostawca_profilu", lambda _a: "openai-codex")
    monkeypatch.setattr(rej, "sprawdz_dostawce", lambda _a, d: {"dziala": d == "local-ai", "sposob": "oauth"})
    monkeypatch.setattr(rej, "model_lokalny", lambda _chciany="": {"provider": "local-ai", "model": "qwen3-4b"})

    async def fake_start(agent, *, cialo_, idem):
        wyslane.append({"agent": agent, "cialo": cialo_})
        return {"run_id": "run_lok_1", "status": "running"}

    monkeypatch.setattr(swiat.sil.brama, "start", fake_start)

    async def _wyslij_zapas():
        p = rej.zlec(watek_id=w, wpis_id=None, agent="jarvo", prosba="yo", lancuch_id="l_lok_1")
        p = rej._przejdz(p, "wysylanie", sesja_id="s_lok_1")
        await rej._wyslij(p["id"])
        p_po = rej.db.przebieg(p["id"])
        rej._koniec(p_po, "zatrzymane")
        return p_po

    p_po = na_petli(_wyslij_zapas())
    assert wyslane and wyslane[0]["cialo"]["provider"] == "local-ai" and wyslane[0]["cialo"]["model"] == "qwen3-4b"
    assert (p_po.get("payload") or {}).get("model", {}).get("provider") == "local-ai"


def test_a2_blad_compute_error_local_ai_daje_komunikat_i_uruchamia_samonaprawe(swiat, monkeypatch):
    """Zadanie A2 pkt 4: błąd tury `Compute error.` od dostawcy `local-ai` kończy się kodem `lokalny_pamiec`,
    komunikatem PL/EN bez myślnika i wyzwala `samonapraw_lokalny`."""
    rej = swiat.sil.rejestr
    w = swiat.k.post(f"{P}/rozmowy", json={"tytul": "Metal OOM"}).json()["watek"]["id"]
    na_petli = lambda coro: asyncio.run_coroutine_threadsafe(coro, swiat.sil.loop).result(5)  # noqa: E731

    naprawy = []
    monkeypatch.setattr(rej, "dostawca_profilu", lambda _a: "local-ai")
    monkeypatch.setattr(rej, "samonapraw_lokalny", lambda powod: naprawy.append(powod))

    async def _fail_compute():
        p = rej.zlec(watek_id=w, wpis_id=None, agent="jarvo", prosba="cześć", lancuch_id="l_compute_1")
        p = rej._przejdz(p, "wysylanie", sesja_id="s_comp", wyslany_at=rej.zegar(), payload_sha="sc1")
        p = rej._przejdz(p, "pracuje", run_id="run_comp")
        rej._koniec_ze_statusu(p, {
            "status": "failed",
            "turn_exit_reason": "provider_error",
            "error": "Error code: 500 - {'error': {'message': 'Compute error.', 'type': 'server_error'}}",
        })
        return rej.db.przebieg(p["id"])

    p_po = na_petli(_fail_compute())
    assert p_po["stan"] == "blad"
    assert p_po["blad"]["kod"] == "lokalny_pamiec"
    assert p_po["blad"]["komunikat"] == (
        "Model na tym komputerze przestał liczyć (za mało pamięci karty). Uruchamiam go ponownie z mniejszym oknem."
    )
    assert "GPU memory" in p_po["blad"]["komunikat_en"]
    assert "—" not in p_po["blad"]["komunikat"] and "—" not in p_po["blad"]["komunikat_en"]
    assert len(naprawy) == 1 and "Compute error" in naprawy[0]


def test_przeglad_f_custom_local_ai_podmiana_i_stop_omp_wyscig(swiat, monkeypatch):
    """Przegląd F: rozmowa z `provider: custom:local-ai` i starym GGUF przechodzi na model z serwera (jak `local-ai`);
    `_stop_omp` zatrzymuje turę od razu, gdy `wycofaj` nie zdążyło, bo tura właśnie ruszyła."""
    rej = swiat.sil.rejestr
    w = swiat.k.post(f"{P}/rozmowy", json={"tytul": "Custom local-ai"}).json()["watek"]["id"]
    na_petli = lambda coro: asyncio.run_coroutine_threadsafe(coro, swiat.sil.loop).result(5)  # noqa: E731

    rej.db.ustaw_model_czlonka(w, "jarvo", {"provider": "custom:local-ai", "model": "stary.gguf"})
    wyslane = []
    monkeypatch.setattr(rej, "sprawdz_dostawce", lambda _a, _d: {"dziala": True, "sposob": "lokalny"})
    monkeypatch.setattr(rej, "model_lokalny", lambda _ch="": {"provider": "local-ai", "model": "/m/hf/o--MLX-4bit"})

    async def fake_start(agent, *, cialo_, idem):
        wyslane.append(cialo_)
        return {"run_id": "run_cust_1", "status": "running"}

    monkeypatch.setattr(swiat.sil.brama, "start", fake_start)

    async def _wyslij_custom():
        p = rej.zlec(watek_id=w, wpis_id=None, agent="jarvo", prosba="hej", lancuch_id="l_cust_1")
        p = rej._przejdz(p, "wysylanie", sesja_id="s_cust_1")
        await rej._wyslij(p["id"])
        p_po = rej.db.przebieg(p["id"])
        rej._koniec(p_po, "zatrzymane")
        return p_po

    na_petli(_wyslij_custom())
    assert wyslane and wyslane[0]["provider"] == "local-ai" and wyslane[0]["model"] == "/m/hf/o--MLX-4bit"
    assert rej.db.model_czlonka(w, "jarvo")["model"] == "/m/hf/o--MLX-4bit"

    # wyścig w _stop_omp: stan jeszcze `przyjety`, wycofaj=False, bo tura właśnie ruszyła (`pracuje`) -> zatrzymaj()
    zatrzymane = []

    class _FakeOmp:
        def wycofaj(self, _w, _id): return False
        def przebieg(self, _w, _id): return {"stan": "pracuje"}
        def zatrzymaj(self, _w, klucz): zatrzymane.append(klucz); return True

    monkeypatch.setattr(rej, "omp", _FakeOmp())
    monkeypatch.setattr(rej, "_wpis_omp", lambda _p: object())

    async def _stop_wyscig():
        p = rej.zlec(watek_id=w, wpis_id=None, agent="kernel", prosba="stoj", lancuch_id="l_omp_1")
        p = rej._przejdz(p, "wysylanie")
        p = rej._przejdz(p, "przyjety")
        po = await rej._stop_omp(p)
        rej._koniec(po, "zatrzymane")
        return po

    po = na_petli(_stop_wyscig())
    assert zatrzymane == [po["id"]] and po["stan"] == "zatrzymywanie"

    # _koniec_ze_statusu_async woła sprawdz_dostawce poza wątkiem pętli zdarzeń
    import threading
    watki_sprawdz: list[int] = []
    monkeypatch.setattr(rej, "dostawca_profilu", lambda _a: "copilot")
    monkeypatch.setattr(rej, "sprawdz_dostawce",
                        lambda _a, _d: (watki_sprawdz.append(threading.get_ident()),
                                        {"dziala": False, "sposob": "klucz"})[1])

    async def _koniec_off_loop():
        watek_petli = threading.get_ident()
        p = rej.zlec(watek_id=w, wpis_id=None, agent="jarvo", prosba="pusto", lancuch_id="l_off_1")
        p = rej._przejdz(p, "wysylanie", sesja_id="s_off_1", wyslany_at=rej.zegar(), payload_sha="so1")
        p = rej._przejdz(p, "pracuje", run_id="run_off_1")
        await rej._koniec_ze_statusu_async(p, {"status": "completed", "output": ""})
        return watek_petli, rej.db.przebieg(p["id"])

    watek_petli, p_off = na_petli(_koniec_off_loop())
    assert watki_sprawdz and watki_sprawdz[0] != watek_petli
    assert p_off["stan"] == "blad" and p_off["blad"]["kod"] == "brak_logowania"


def test_stop_tury_na_modelu_lokalnym_przerywa_czytanie_serwera(swiat, monkeypatch):
    """11.12 Mac M1: po Stopie `mlx_lm server` czytał dalej 37 908 tokenów; Stop tury na `local-ai` woła
    `przerwij_lokalny` (restart MLX w trakcie czytania), a tura na innym dostawcy nie."""
    rej = swiat.sil.rejestr
    w = swiat.k.post(f"{P}/rozmowy", json={"tytul": "Stop MLX"}).json()["watek"]["id"]
    na_petli = lambda coro: asyncio.run_coroutine_threadsafe(coro, swiat.sil.loop).result(5)  # noqa: E731
    przerwania, dostawca = [], ["local-ai"]
    monkeypatch.setattr(rej, "dostawca_profilu", lambda _a: dostawca[0])
    monkeypatch.setattr(rej, "przerwij_lokalny", lambda: przerwania.append(1))

    async def _stop(lid):
        p = rej.zlec(watek_id=w, wpis_id=None, agent="jarvo", prosba="siema", lancuch_id=lid)
        p = rej._przejdz(p, "wysylanie", sesja_id=f"s_{lid}", wyslany_at=rej.zegar(), payload_sha=lid)
        rej._przejdz(p, "pracuje", run_id=f"run_{lid}")
        await rej.stop(p["id"])

    na_petli(_stop("l_stop_lok"))
    assert przerwania == [1]
    dostawca[0] = "openai-codex"
    na_petli(_stop("l_stop_chm"))
    assert przerwania == [1]
