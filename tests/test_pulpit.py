"""Pulpit serwera (docs/PULPIT.md): zasady silnika, wynik dla modelu, zamek pulpitu, rozmowa z silnikiem i build.

Bez ekranu: części silnika, które potrzebują X11 (Gdk, Wnck, AT-SPI, XTEST), zastępują atrapy; prawdziwy ekran
sprawdza tests/test_pulpit_ekran.py.
"""
from __future__ import annotations

import base64
import importlib.util
import json
import os
import subprocess
import sys
import textwrap
import time

import pytest

from conftest import REPO

import build
import fleetlib as fl

sys.path.insert(0, str(REPO / "pulpit" / "plugin"))
import silnik  # noqa: E402


def _wtyczka():
    spec = importlib.util.spec_from_file_location("jarvo_pulpit_test", REPO / "pulpit" / "plugin" / "__init__.py")
    m = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(m)
    return m


@pytest.fixture
def wtyczka(tmp_path, monkeypatch):
    monkeypatch.setenv("JARVO_ROOT", str(tmp_path / "root"))
    monkeypatch.delenv("HERMES_KANBAN_TASK", raising=False)
    return _wtyczka()


# ------------------------------------------------------------------------------------------------ zasady silnika

def test_pulpit_nie_przenosi_zgody_z_innego_zamowienia(tmp_path, monkeypatch):
    from komputer import zgoda_karty
    monkeypatch.setenv("HERMES_HOME", str(tmp_path))
    zgoda_karty.zapisz_zgode_platnosci(tmp_path, "129 zł", "a.pl", zrodlo="w:m")
    for cel in ({"rola": "push button", "nazwa": "Kup teraz za 129 zł", "przodkowie": []},
                {"rola": "label", "nazwa": "129 zł", "przodkowie": [{"rola": "push button", "nazwa": "Zapłać"}]}):
        with pytest.raises(silnik.Odmowa, match="płatność"):
            silnik.sprawdz_klik(cel)
        with pytest.raises(silnik.Odmowa, match="płatność"):
            silnik.sprawdz_pisanie("tekst", cel)
    silnik.sprawdz_klik({"rola": "push button", "nazwa": "Eksportuj", "przodkowie": []})
    silnik.sprawdz_klik(None)


def test_pisanie_karty_i_sekretow():
    pole = {"rola": "text", "nazwa": "Numer karty", "atrybuty": {}}
    with pytest.raises(silnik.Odmowa, match="dane karty"):
        silnik.sprawdz_pisanie("1234", pole)
    with pytest.raises(silnik.Odmowa, match="numer karty"):
        silnik.sprawdz_pisanie("4111 1111 1111 1111", {"rola": "text", "nazwa": "Uwagi"})
    with pytest.raises(silnik.Odmowa, match="token"):
        silnik.sprawdz_pisanie("ghp_" + "a" * 36, None)
    silnik.sprawdz_pisanie("Zażółć gęślą jaźń 123", {"rola": "text", "nazwa": "Tytuł"})


@pytest.mark.parametrize("kombinacja", ["ctrl+alt+t", "Alt+F2", "super+l", "ctrl+alt+Delete", "alt+F3",
                                        "control+shift+Escape", "win+t", "ctrl+alt+BackSpace"])
def test_skroty_zakazane(kombinacja):
    with pytest.raises(silnik.Odmowa):
        silnik.skrot(kombinacja)


def test_skroty_dozwolone():
    assert silnik.skrot("ctrl+s") == (["Control_L"], ["s"])
    assert silnik.skrot("ctrl+shift+e") == (["Control_L", "Shift_L"], ["e"])
    assert silnik.skrot("alt+F4") == (["Alt_L"], ["F4"])
    assert silnik.skrot("Return") == ([], ["Return"])
    assert silnik.skrot("enter") == ([], ["Return"])
    assert silnik.skrot("ctrl++") == (["Control_L"], ["+"])
    with pytest.raises(silnik.Odmowa):
        silnik.skrot("ctrl+a+b")


def test_okna_zakazane_i_awarii():
    assert silnik.TERMINALE.search("Xfce4-terminal xfce4-terminal")
    assert silnik.TERMINALE.search("Xfrun4 xfrun4")
    assert not silnik.TERMINALE.search("Gimp-3.2 gimp")
    assert silnik.OKNA_AWARII.search("Apport-gtk apport-gtk")


def test_lista_elementow_i_zmiana():
    e = {"n": 3, "rola": "push button", "nazwa": "Zapisz", "wartosc": None, "stany": ["fokus"], "x": 640, "y": 360}
    assert silnik.linia_elementu(e) == "[3] przycisk „Zapisz” (fokus) @640,360"
    pole = {"n": 7, "rola": "text", "nazwa": "", "wartosc": "Zażółć", "stany": [], "x": 1, "y": 2}
    assert silnik.linia_elementu(pole) == "[7] pole tekstu = „Zażółć” @1,2"
    assert silnik.zmiana(b"\x00" * 100, b"\x00" * 100) == 0.0
    assert silnik.zmiana(b"\x00" * 100, b"\x00" * 90 + b"\xff" * 10) == pytest.approx(0.1)


def test_appimage_po_znaczniku(tmp_path):
    a = tmp_path / "kdenlive"
    a.write_bytes(b"\x7fELF\x02\x01\x01\x00AI\x02" + b"\x00" * 20)
    b = tmp_path / "zwykly"
    b.write_bytes(b"\x7fELF\x02\x01\x01\x00\x00\x00\x00" + b"\x00" * 20)
    assert silnik.appimage(str(a)) and not silnik.appimage(str(b)) and not silnik.appimage(str(tmp_path / "brak"))


class _AtrapaSilnika(silnik.Silnik):
    """Silnik bez ekranu: kroki wołają atrapy akcji."""

    def __init__(self):
        self.wolane = []

    def klik(self, a):
        self.wolane.append(("klik", a.get("numer")))
        if a.get("numer") == 99:
            raise silnik.Odmowa("płatność")
        return {"ok": True, "tekst": f"ok klik [{a.get('numer')}]"}

    def pisz(self, a):
        self.wolane.append(("pisz", a.get("tekst")))
        return {"ok": True, "tekst": "ok wpisane"}

    def czekaj(self, a):
        return {"ok": False, "blad": "czas minął"}


def test_kroki_paragon_i_stop_na_odmowie():
    s = _AtrapaSilnika()
    w = s.obsluz({"akcja": "kroki", "kroki": [{"akcja": "klik", "numer": 1}, {"akcja": "pisz", "tekst": "a"},
                                              {"akcja": "klik", "numer": 99}, {"akcja": "pisz", "tekst": "b"}]})
    assert w["ok"] and w["tekst"].splitlines() == ["1. ok klik [1]", "2. ok wpisane",
                                                   "3. ODMOWA klik: płatność; paczka stoi"]
    assert s.wolane == [("klik", 1), ("pisz", "a"), ("klik", 99)]
    w = _AtrapaSilnika().obsluz({"akcja": "kroki", "kroki": [{"akcja": "czekaj"}, {"akcja": "klik", "numer": 1}]})
    assert w["tekst"] == "1. BŁĄD czekaj: czas minął; paczka stoi"
    w = _AtrapaSilnika().obsluz({"akcja": "kroki", "kroki": [{"akcja": "zobacz"}]})
    assert "ODMOWA" in w["tekst"]
    assert _AtrapaSilnika().obsluz({"akcja": "kroki", "kroki": []})["odmowa"]
    assert not _AtrapaSilnika().obsluz({"akcja": "rm"})["ok"]


def test_blad_kroku_nie_gubi_paragonow_wczesniejszych():
    class Pada(_AtrapaSilnika):
        def pisz(self, a):
            raise OSError("X11 padł")

    w = Pada().obsluz({"akcja": "kroki", "kroki": [{"akcja": "klik", "numer": 1}, {"akcja": "pisz", "tekst": "a"},
                                                   {"akcja": "klik", "numer": 2}]})
    assert w["ok"] and w["tekst"].splitlines() == ["1. ok klik [1]", "2. BŁĄD pisz: OSError: X11 padł; paczka stoi"]


def test_paczka_krokow_ma_jeden_limit_czasu(monkeypatch):
    zegar = [100.0]
    monkeypatch.setattr(silnik.time, "monotonic", lambda: zegar[0])

    class Wolny(_AtrapaSilnika):
        def pisz(self, a):
            zegar[0] += 200
            return super().pisz(a)

    s = Wolny()
    w = s.obsluz({"akcja": "kroki", "kroki": [{"akcja": "pisz", "tekst": str(i)} for i in range(4)]})
    linie = w["tekst"].splitlines()
    assert [x[1] for x in s.wolane] == ["0", "1"] and len(linie) == 3
    assert linie[2].startswith("3. BŁĄD pisz: zabrakło czasu na paczkę") and "nie ruszyły" in linie[2]
    # czekanie nie wychodzi poza koniec paczki
    s.koniec = zegar[0] + 5
    assert (s._najdluzej(60), s._najdluzej(3)) == (5, 3)
    s.koniec = zegar[0] - 1
    assert s._najdluzej(60) == 0


# ------------------------------------------------------------------------------------------------ pisanie tekstu

UWAGI = {"rola": "text", "nazwa": "Uwagi"}
KUP = {"rola": "push button", "nazwa": "Kup teraz za 129 zł", "przodkowie": []}
KARTA = {"rola": "text", "nazwa": "Numer karty", "atrybuty": {}}


@pytest.mark.parametrize("tekst,pola,przechodzi,wyslane", [
    ("Dzień dobry", [], True, "Dzień dobry"),
    ("a\nb\r\tc", [UWAGI] * 4, True, "a<Return>b<Return><Tab>c"),
    ("a\r\nb\r\n\r\n", [UWAGI] * 4, True, "a<Return>b<Return><Return>"),      # koniec linii Windows to jeden Enter
    ("x\n", [KUP], False, "x"),                                              # Enter z fokusem na „Kup teraz”
    ("Jan\t1234", [KARTA], False, "Jan<Tab>"),                               # Tab do pola karty: reszta nie wychodzi
    ("Jan\t ", [KUP], False, "Jan<Tab>"),                                    # spacja też naciska przycisk
])
def test_enter_i_tab_w_tekscie_przechodza_kontrole_platnosci(tekst, pola, przechodzi, wyslane):
    kolejne, poszlo = iter(pola), []
    try:
        silnik.pisz_czesciami(tekst, lambda: next(kolejne), poszlo.append, lambda k, _ile: poszlo.append(f"<{k}>"))
        wynik = True
    except silnik.Odmowa:
        wynik = False
    assert (wynik, "".join(poszlo)) == (przechodzi, wyslane)


def _klawiatura(wolnych, zajete=""):
    """4 klawisze układu (a, A), potem wolne i klawisze z literami dopisanymi wcześniej."""
    return [[0x61, 0x41]] * 4 + [[0, 0]] * wolnych + [[silnik._keysym(z)] * 2 for z in zajete]


def _wpisz_do_spoznionego(tekst, mapa, kmin=8):
    """Tekst, który zobaczy program czytający mapę klawiszy najpóźniej, jak może: dopiero w przerwie przed zmianą
    znaczeń, a na końcu po całym tekście."""
    mapa, ekran, czekaja = [list(m) for m in mapa], [], []

    def odczytaj():
        for z, kod in czekaja:
            ks = mapa[kod - kmin][0] if kod else 0
            ekran.append(chr(ks - 0x01000000 if ks > 0x01000000 else ks) if ks else z)
        czekaja.clear()

    def zmien(przypisz, pisane, koniec):
        if pisane:
            odczytaj()
        for kod, ks in przypisz:
            mapa[kod - kmin] = [ks, ks]

    plan = silnik.Pisanie(tekst, mapa, kmin, time.monotonic() + 60, lambda z: (1, False))     # 1 = klawisz układu

    def klawisz(k, znakow):
        czekaja.append(("\t" if k == "Tab" else "\n", 0))
        plan.wyslano(znakow)

    def znaki(t):
        for z in t:
            kod = plan.znak(z, zmien)[0]
            czekaja.append((z, 0 if kod == 1 else kod))
            plan.wyslano()

    silnik.pisz_czesciami(tekst, lambda: None, znaki, klawisz)
    odczytaj()
    assert plan.wyszlo == plan.razem
    return "".join(ekran), mapa


@pytest.mark.parametrize("tekst,zajete", [
    ("może\n— tak", "ż"), ("może\n— tak", "żó"), ("żółw\n„gęś”\tłąka\r\nkoń", "żół"), ("ż\n\n—\nż\n—", "ż"),
    ("Zażółć\ngęślą\njaźń\n\nŻÓŁTĄ ŁÓDŹ\t„koniec”…", "ąćęł"), ("price: 5 €\n— café", "€"),
    ("bez polskich\nliter", "ż"), ("\n\tż\n", "—"),
    ("żó", "żż"), ("ół ż", "żżó"),                                           # ten sam znak na dwóch klawiszach
    ("ół", "R~"), ("ąć#", "[]"),                                             # znaki ASCII spoza układu też wracają do puli
])
def test_nastepny_wiersz_nie_zmienia_liter_poprzedniego(tekst, zajete):
    """Wszystkie wolne klawisze zajęte literami z wcześniejszego pisania."""
    ekran, mapa = _wpisz_do_spoznionego(tekst, _klawiatura(0, zajete))
    assert ekran == tekst.replace("\r\n", "\n") and mapa[:4] == _klawiatura(0)


def test_kazda_litera_ma_wlasny_klawisz_i_zostaje_na_nim():
    tekst = "Zażółć gęślą jaźń, listę zakupów i ŻÓŁTĄ ŁÓDŹ; ĄĆĘŃŚŹ „koniec”…"
    ekran, mapa = _wpisz_do_spoznionego(tekst, _klawiatura(30))
    assert ekran == tekst
    assert _wpisz_do_spoznionego(tekst, mapa) == (tekst, mapa)                  # drugi raz bez zmian w mapie
    for wolnych in range(1, 6):
        ekran, mapa = _wpisz_do_spoznionego(tekst, _klawiatura(wolnych))
        assert ekran == tekst and mapa[:4] == _klawiatura(0)


def test_klawisz_ukladu_z_jednym_znakiem_nie_jest_do_wziecia():
    """Pojedynczy „§” z układu właściciela to nie klawisz dopisany przez silnik (ten ma znak na obu poziomach)."""
    # spacja i klawisze specjalne (tu XF86AudioRaiseVolume) mają w wielu układach ten sam znak na obu poziomach
    mapa = [[0xA7, 0], [silnik._keysym("ż")] * 2, [0x20, 0x20], [0x1008FF13, 0x1008FF13]]
    for _ile, przypisz, kody in silnik.plan_pisania([silnik._keysym(z) for z in "ół"], mapa, 8):
        assert {k for k, _ in przypisz} == {9} and set(kody.values()) == {9}
    # „R” i „~” dopisane kiedyś przy układzie bez nich: oba klawisze wracają, więc dwie litery idą bez przerwy
    mapa = [[0x52, 0x52], [0x7E, 0x7E], [0x61, 0x41]]
    porcje = silnik.plan_pisania([silnik._keysym(z) for z in "ół"], mapa, 8)
    assert len(porcje) == 1 and set(porcje[0][2].values()) == {8, 9}


def test_pisanie_po_czasie_mowi_ile_weszlo():
    plan = silnik.Pisanie("ab\r\ncd", _klawiatura(2), 8, time.monotonic() + 60, lambda z: (1, False))
    assert plan.znak("a", lambda *_: pytest.fail("litera układu nie zmienia mapy")) == (1, False)
    assert plan.ile() == "wpisane 0 z 6 znaków"
    plan.wyslano()
    plan.koniec = time.monotonic()
    with pytest.raises(silnik.Przerwane, match="zabrakło czasu"):
        plan.znak("b", None)
    assert plan.ile() == "wpisane 1 z 6 znaków"
    plan = silnik.Pisanie("ż", _klawiatura(2), 8, time.monotonic(), lambda z: (1, False))
    with pytest.raises(silnik.Przerwane, match="zabrakło czasu"):
        plan.znak("ż", lambda *_: pytest.fail("zmiana mapy po czasie"))
    assert plan.ile() == "wpisane 0 z 1 znaków"


def test_za_malo_czasu_na_przelaczenie_mapy_nie_zmienia_klawiszy(monkeypatch):
    monkeypatch.setattr(silnik.time, "monotonic", lambda: 10.0)
    plan = silnik.Pisanie("ż", _klawiatura(2), 8, 10.1, lambda z: (1, False))
    with pytest.raises(silnik.Przerwane, match="zabrakło czasu"):
        plan.znak("ż", lambda *_: pytest.fail("nie wolno zmieniać mapy, gdy zabraknie czasu na wysłanie znaku"))
    assert plan.wyszlo == 0


@pytest.mark.parametrize("po", range(1, 9))
def test_liczba_wpisanych_wskazuje_reszte_tekstu(po):
    """Agent dopisuje `tekst[N:]`, więc koniec linii Windows liczy się jak w tekście, za dwa znaki."""
    tekst, wyszlo = "a\r\nb\t\r\nc\r\nd", []
    plan = silnik.Pisanie(tekst, _klawiatura(2), 8, time.monotonic() + 60, lambda z: (1, False))

    def dopisz(kawalek):
        if len(wyszlo) == po:
            raise silnik.Przerwane("zabrakło czasu")
        wyszlo.append(kawalek)

    def klawisz(k, znakow):
        dopisz("\t" if k == "Tab" else "\r\n")
        plan.wyslano(znakow)

    def znaki(t):
        for znak in t:
            plan.znak(znak, None)
            dopisz(znak)
            plan.wyslano()
    try:
        silnik.pisz_czesciami(tekst, lambda: None, znaki, klawisz)
    except silnik.Przerwane:
        pass
    assert len(wyszlo) == po and "".join(wyszlo) == tekst[:plan.wyszlo]
    assert f"wpisane {plan.wyszlo} z {len(tekst)} znaków" == plan.ile()


# ------------------------------------------------------------------------------------------------ wtyczka
# Wtyczka pulpitu steruje ekranem X11 serwera i trzyma zamek przez fcntl.flock; build włącza ją tylko na Linuksie
# (test_build_linux_wlacza_pulpit_tylko_z_flaga), a Windows nie ma modułu fcntl, więc jej testy biegną na POSIX.

@pytest.mark.posix_only
def test_wynik_obraz_jako_multimodal(wtyczka, tmp_path, monkeypatch):
    monkeypatch.setenv("HERMES_HOME", str(tmp_path / "hh"))
    b64 = base64.b64encode(b"\xff\xd8\xff jpeg").decode()
    w = wtyczka.wynik({"ok": True, "tekst": "lista", "obraz": b64, "szer": 1280, "wys": 720})
    assert w["_multimodal"] is True and w["content"][0]["type"] == "text"
    assert w["content"][1]["image_url"]["url"] == f"data:image/jpeg;base64,{b64}"
    assert "zrzut: " in w["text_summary"] and w["meta"]["szer"] == 1280
    zrzuty = list((tmp_path / "hh" / "cache" / "images").glob("pulpit_*.jpg"))
    assert len(zrzuty) == 1 and zrzuty[0].read_bytes() == b"\xff\xd8\xff jpeg"
    monkeypatch.setattr(wtyczka, "_obraz_natywnie", lambda: False)
    tekst = wtyczka.wynik({"ok": True, "tekst": "lista", "obraz": b64})
    assert isinstance(tekst, str) and "vision_analyze" in tekst
    assert wtyczka.wynik({"ok": False, "odmowa": True, "blad": "płatność"}) == "ODMOWA: płatność"
    assert wtyczka.wynik({"ok": True, "tekst": "ok klik"}) == "ok klik"


@pytest.mark.posix_only
def test_zamek_pulpitu(wtyczka, monkeypatch):
    monkeypatch.setenv("HERMES_HOME", "/x/profiles/jarvo-wideo")
    monkeypatch.setenv("HERMES_KANBAN_TASK", "t_9")
    assert wtyczka.zajmij("a", teraz=1000.0) is None
    assert wtyczka.zajmij("a", teraz=1010.0) is None                  # to samo zadanie działa dalej
    powod = wtyczka.zajmij("b", teraz=1050.0)
    assert powod and "jarvo-wideo (zadanie t_9)" in powod and "40 s temu" in powod and "80 s" in powod
    assert wtyczka.zajmij("b", teraz=1010.0 + wtyczka.ZAJETE_S + 1) is None    # po ciszy inne zadanie przejmuje


@pytest.mark.posix_only
def test_dluga_akcja_trzyma_pulpit_do_konca(wtyczka):
    """Paczka kroków trwa do 400 s: po 120 s od jej początku drugie zadanie nie może wejść w połowę pisania."""
    assert wtyczka.zajmij("a", teraz=1000.0, na=wtyczka.CZASY["kroki"]) is None
    assert "za 140 s" in wtyczka.zajmij("b", teraz=1300.0)
    # silnik wstaje do 30 s, dopiero potem liczy swój czas, więc rezerwacja obejmuje i start
    assert "pulpit zajęty" in wtyczka.zajmij("b", teraz=1000.0 + wtyczka.CZAS_STARTU + wtyczka.CZASY["kroki"])
    assert wtyczka.zajmij("a", teraz=1310.0) is None                           # koniec paczki: jeszcze ZAJETE_S s
    assert "za 119 s" in wtyczka.zajmij("b", teraz=1311.0)
    assert wtyczka.zajmij("b", teraz=1431.0) is None


@pytest.mark.posix_only
@pytest.mark.parametrize("tresc", ["", "{\"klucz\": \"1:s", "[]", "null", "{\"klucz\": \"x\"}", "{\"czas\": 5}",
                                   "{\"klucz\": \"x\", \"czas\": \"kiedyś\"}", "{\"klucz\": \"x\", \"czas\": NaN}",
                                   "{\"klucz\": \"x\", \"czas\": 1e309}", "{\"klucz\": \"x\", \"czas\": 5, \"do\": Infinity}",
                                   "{\"klucz\": \"x\", \"czas\": true}", "{\"klucz\": \"\", \"czas\": 5}"])
def test_uszkodzony_zamek_nie_oddaje_pulpitu(wtyczka, tresc):
    plik = wtyczka.katalog_stanu() / "zamek.json"
    plik.write_text(tresc, encoding="utf-8")
    teraz = plik.stat().st_mtime
    powod = wtyczka.zajmij("b", teraz=teraz + 200)
    assert "uszkodzony" in powod and "za 240 s" in powod and plik.read_text(encoding="utf-8") == tresc
    assert wtyczka.zajmij("b", teraz=teraz + wtyczka.NAJDLUZSZA_S + 1) is None              # potem od nowa
    assert json.loads(plik.read_text(encoding="utf-8"))["klucz"] == "b"


@pytest.mark.posix_only
def test_zamek_po_cofnieciu_zegara_i_po_martwym_procesie(wtyczka):
    assert wtyczka.zajmij("a", teraz=9000.0) is None
    assert "za 120 s" in wtyczka.zajmij("b", teraz=1000.0)                     # zegar cofnięty: zajęty, ale nie na godziny
    assert wtyczka.zajmij("b", teraz=1121.0) is None
    proces = subprocess.Popen([sys.executable, "-c", "pass"])
    proces.wait()
    assert wtyczka.zajmij(f"{proces.pid}:s", teraz=2000.0, na=400.0) is None
    assert wtyczka.zajmij("b", teraz=2001.0) is None                           # agent, który już nie działa, nie trzyma
    assert wtyczka.zajmij(f"{os.getpid()}:s", teraz=3000.0) is None
    assert "pulpit zajęty" in wtyczka.zajmij("b", teraz=3001.0)


@pytest.mark.posix_only
def test_po_cofnieciu_zegara_nie_ginie_aktywna_akcja_w_podgladzie(wtyczka):
    klucz = f"{os.getpid()}:sesja"
    assert wtyczka.zajmij(klucz, teraz=9000.0, na=300) is None
    assert "pulpit zajęty" in wtyczka.zajmij("inne", teraz=1000.0)
    plik = wtyczka.katalog_stanu() / "zamek.json"
    wpis = json.loads(plik.read_text(encoding="utf-8"))
    assert wpis["klucz"] == klucz and wpis["trwa"] == 1000 + 300 + wtyczka.ZAPAS_S
    assert "pulpit zajęty" in wtyczka.zajmij("inne", teraz=1250.0)
    assert wtyczka.zajmij("inne", teraz=wpis["trwa"] + 1) is None


@pytest.mark.posix_only
def test_bez_zapisu_rezerwacji_pulpit_nie_jest_wolny(wtyczka, monkeypatch):
    (wtyczka.katalog_stanu() / "zamek.lock").mkdir()
    monkeypatch.setattr(wtyczka, "_silnik", lambda: pytest.fail("bez rezerwacji nic nie idzie do silnika"))
    odp = wtyczka.obsluz({"akcja": "klik", "numer": 1}, session_id="s")
    assert odp.startswith("ODMOWA: nie udało się zarezerwować pulpitu (IsADirectoryError")


@pytest.mark.posix_only
def test_nieudane_pobranie_programu_nie_trzyma_pulpitu(wtyczka, monkeypatch):
    def nie_pobierze(_id):
        raise RuntimeError("pobieranie: brak sieci")
    monkeypatch.setattr(wtyczka, "program_z_manifestu", nie_pobierze)
    monkeypatch.setattr(wtyczka, "_silnik", lambda: pytest.fail("bez programu silnik nie rusza"))
    assert "brak sieci" in wtyczka.obsluz({"akcja": "uruchom", "program": sorted(wtyczka.Z_MANIFESTU)[0]}, session_id="s")
    do = json.loads((wtyczka.katalog_stanu() / "zamek.json").read_text(encoding="utf-8"))["do"]
    assert do - time.time() <= wtyczka.ZAJETE_S


@pytest.mark.posix_only
def test_podglad_nazywa_agenta_przez_cala_akcje(wtyczka, tmp_path, monkeypatch):
    """„Na żywo”: pisanie trwa minuty, a po akcji nazwa gaśnie, choć zamek trzyma pulpit dalej."""
    monkeypatch.setenv("HERMES_HOME", "/x/profiles/jarvo-wideo")
    spec = importlib.util.spec_from_file_location("podglad_zamka", REPO / "hq" / "plugin" / "podglad_zywo.py")
    pz = importlib.util.module_from_spec(spec)
    monkeypatch.setitem(sys.modules, "podglad_zamka", pz)
    spec.loader.exec_module(pz)
    plik = wtyczka.katalog_stanu() / "zamek.json"
    p = pz.Pulpit(python="", biblioteki="", ekran=":9", xauthority="", zamek=plik)
    ja = f"{os.getpid()}:s"
    assert wtyczka.zajmij(ja, teraz=1000.0, na=wtyczka.CZASY["pisz"]) is None
    assert "jarvo-wideo" in p.zajety(teraz=1200.0) and p.zajety(teraz=1400.0) is None
    assert wtyczka.zajmij(ja, teraz=1210.0) is None                            # koniec akcji
    assert "jarvo-wideo" in p.zajety(teraz=1215.0) and p.zajety(teraz=1235.0) is None
    proces = subprocess.Popen([sys.executable, "-c", "pass"])
    proces.wait()
    plik.write_text(json.dumps({"klucz": f"{proces.pid}:s", "kto": "x", "czas": 1000, "trwa": 1400}), encoding="utf-8")
    assert p.zajety(teraz=1200.0) is None                                      # proces akcji już nie działa
    plik.write_text(json.dumps({"klucz": "", "kto": "nieznane zadanie", "czas": 1000}), encoding="utf-8")
    assert p.zajety(teraz=1001.0) is None


@pytest.mark.posix_only
def test_obsluz_zajete_i_zla_akcja(wtyczka, monkeypatch):
    monkeypatch.setattr(wtyczka, "zajmij", lambda klucz, **_: "pulpit zajęty: test")
    assert wtyczka.obsluz({"akcja": "klik", "numer": 1}, session_id="s") == "ODMOWA: pulpit zajęty: test"
    assert wtyczka.obsluz({"akcja": "rm"}).startswith("BŁĄD pulpit: akcja")


@pytest.mark.linux_only
def test_sprawdzenie_bibliotek_raz_a_brak_od_nowa_po_minucie(wtyczka, tmp_path, monkeypatch):
    """Hermes pyta o widoczność często; prawdziwe biblioteki bada tests/test_pulpit_ekran.py."""
    slad, jest = tmp_path / "slad", tmp_path / "jest"
    program = tmp_path / "biblioteki.py"
    program.write_text(f"import os, sys\nopen({str(slad)!r}, 'a').write('x')\n"
                       f"sys.exit(None if os.path.exists({str(jest)!r}) else 'brak biblioteki')\n", encoding="utf-8")
    monkeypatch.setattr(wtyczka, "BIBLIOTEKI", program)
    monkeypatch.setenv("JARVO_PULPIT_DISPLAY", ":99")
    assert [wtyczka.dostepny() for _ in range(3)] == [False] * 3 and slad.read_text() == "x"
    jest.touch()
    monkeypatch.setattr(wtyczka, "PONOW_BIBLIOTEKI_S", 0.0)                    # minuta minęła
    assert [wtyczka.dostepny() for _ in range(3)] == [True] * 3 and slad.read_text() == "xx"
    monkeypatch.delenv("JARVO_PULPIT_DISPLAY")
    monkeypatch.delenv("DISPLAY", raising=False)
    assert wtyczka.dostepny() is os.path.exists("/tmp/.X11-unix/X0")


def test_limity_silnika_mieszcza_sie_w_limitach_wtyczki():
    """Inaczej wtyczka zamknęłaby silnik w połowie tekstu i nikt by nie wiedział, ile wszedł."""
    zrodlo = (REPO / "pulpit" / "plugin" / "__init__.py").read_text(encoding="utf-8")
    czasy = eval(next(x for x in zrodlo.splitlines() if x.startswith("CZASY = ")).partition("=")[2])
    assert min(czasy["pisz"], czasy["klawisz"]) >= silnik.CZAS_AKCJI + 30 and czasy["kroki"] >= silnik.CZAS_PACZKI + 30


@pytest.mark.posix_only
def test_rozmowa_z_silnikiem_atrapa(wtyczka, tmp_path, monkeypatch):
    """Wtyczka ↔ silnik: wiersz gotowości, polecenie z id i odpowiedź; zobacz wraca jako obraz."""
    atrapa = tmp_path / "silnik.py"
    atrapa.write_text(textwrap.dedent("""
        import json, sys
        print(json.dumps({"ok": True, "gotowy": True}), flush=True)
        for linia in sys.stdin:
            p = json.loads(linia)
            a = p["argumenty"]
            odp = {"ok": True, "tekst": "akcja " + a["akcja"], "id": p["id"]}
            if a["akcja"] == "zobacz":
                odp.update(obraz="QUJD", szer=1280, wys=720)
            print(json.dumps(odp, ensure_ascii=False), flush=True)
    """), encoding="utf-8")
    monkeypatch.setattr(wtyczka, "SILNIK", atrapa)
    monkeypatch.setenv("HERMES_HOME", str(tmp_path / "hh"))
    try:
        assert wtyczka.obsluz({"akcja": "okna"}) == "akcja okna"
        w = wtyczka.obsluz({"akcja": "zobacz"}, session_id="s1")
        assert w["_multimodal"] and w["content"][1]["image_url"]["url"].endswith("QUJD")
        assert wtyczka.obsluz({"akcja": "klik", "numer": 3}, session_id="s1") == "akcja klik"
    finally:
        wtyczka._koniec()


@pytest.mark.posix_only
def test_silnik_zamkniety_w_polowie_dzialania(wtyczka, tmp_path, monkeypatch):
    """Agent dowiaduje się, że działanie mogło się częściowo wykonać, a następne polecenie dostaje nowy silnik."""
    atrapa = tmp_path / "silnik.py"
    atrapa.write_text(textwrap.dedent("""
        import json, sys
        print(json.dumps({"ok": True, "gotowy": True}), flush=True)
        for linia in sys.stdin:
            p = json.loads(linia)
            if p["argumenty"]["akcja"] == "pisz":
                sys.exit(1)
            print(json.dumps({"ok": True, "tekst": "akcja " + p["argumenty"]["akcja"]}), flush=True)
    """), encoding="utf-8")
    monkeypatch.setattr(wtyczka, "SILNIK", atrapa)
    try:
        odp = wtyczka.obsluz({"akcja": "pisz", "tekst": "abc"}, session_id="s1")
        assert odp.startswith("BŁĄD pulpit: silnik pulpitu zakończył pracę") and "zrób zobacz, zanim" in odp
        assert "pulpit zajęty" in wtyczka.obsluz({"akcja": "klik", "numer": 1}, session_id="s2")
        assert wtyczka.obsluz({"akcja": "klik", "numer": 1}, session_id="s1") == "akcja klik"
    finally:
        wtyczka._koniec()


@pytest.mark.posix_only
def test_program_z_manifestu_bez_instalacji(wtyczka):
    with pytest.raises(RuntimeError, match="brak instalacji natywnej"):
        wtyczka.program_z_manifestu("kdenlive")


@pytest.mark.posix_only
def test_schemat_i_manifest_wtyczki(wtyczka):
    assert fl.load_yaml(REPO / "pulpit" / "plugin" / "plugin.yaml")["provides_tools"] == ["pulpit"]
    akcje = wtyczka.SCHEMAT["parameters"]["properties"]["akcja"]["enum"]
    assert set(akcje) == set(silnik.Silnik.AKCJE) | {"kroki"}
    assert wtyczka.DZIALANIA <= set(akcje) and "zobacz" not in wtyczka.DZIALANIA
    assert set(wtyczka.Z_MANIFESTU) == set(silnik.ZEWNETRZNE)
    natywne = fl.load_yaml(REPO / "vendor" / "natywne.yaml")["narzedzia"]
    for nazwa in silnik.ZEWNETRZNE:
        plik = natywne[nazwa]["pliki"]["linux-x64"]
        assert natywne[nazwa]["kiedy"] == "przy-uzyciu" and plik["nazwa_pliku"] == nazwa and plik["bin"] == ["."]


# ------------------------------------------------------------------------------------------------ flota i build

def test_kto_ma_pulpit():
    fleet = fl.load_fleet(nakladka=None)
    assert {a.name for a in fleet.active() if a.pulpit} == {"jarvo", "jarvo-studio", "jarvo-wideo"}


def test_build_linux_wlacza_pulpit_tylko_z_flaga(tmp_path):
    fleet = fl.load_fleet(nakladka=None)
    protocol = (fl.REPO_ROOT / fleet.raw["shared"]["protocol"]).read_text(encoding="utf-8")
    resolver = build.SourceResolver({"sources": {}, "agents": {}}, None, tmp_path / ".cache", {})
    dane, program = "/home/ola/.local/share/jarvo/dane", "/home/ola/.local/share/jarvo/program"
    env = {"TELEGRAM_OWNER_ID": "1", "TELEGRAM_HQ_CHAT_ID": "-100"}
    for system in ("linux", "windows"):
        u = build.Uklad(system=system, dane=dane, repo=program + "/app/1", build="/tmp/b",
                        narzedzia=program + "/narzedzia-floty", bin=program + "/bin-floty",
                        py=f"{program}/venvs/n/bin/python", dom="/home/ola",
                        node_modules=program + "/node-floty/node_modules", chrome=program + "/chrome")
        out = tmp_path / system
        out.mkdir()
        original = build.build_cron
        build.build_cron = lambda *a, **k: 0
        try:
            for name in ("jarvo-wideo", "jarvo-web"):
                build.build_agent(fleet, fleet.agent(name), out, {"sources": {}, "agents": {}}, resolver, protocol,
                                  u.build, env, None, [], uklad=u)
        finally:
            build.build_cron = original
        wideo, web = (fl.load_yaml(out / n / "config.yaml") for n in ("jarvo-wideo", "jarvo-web"))
        assert ("jarvo-pulpit" in wideo["plugins"]["enabled"]) == (system == "linux")
        assert "jarvo-pulpit" not in web["plugins"]["enabled"]
        for plat, ts in wideo["platform_toolsets"].items():
            assert ("pulpit" in ts) == (system == "linux" and plat != "cron"), (system, plat)
        assert not any("pulpit" in ts for ts in web["platform_toolsets"].values())
