"""Odczyt przyrostowy: czytnik (czytaj_przyrostowo, obie drogi) i wznowienie pozycji członka (scalanie._ogon).
Każdy wynik jest porównany z odczytem bez pamięci."""
import json
import sqlite3

import pytest

import stan_hermesa
from conftest import load_script

cz = load_script("hq/plugin/czytnik.py", "jarvo_test_przyrost_czytnik")
sc = load_script("hq/plugin/scalanie.py", "jarvo_test_przyrost_scalanie")
bz = load_script("hq/plugin/budzenia.py", "jarvo_test_przyrost_budzenia")

WID = "w_" + "c" * 21


class AtrapaDB:
    """SessionDB do drogi Hermesa: wiersze jak droga zapasowa, projekcja = cz.projektuj."""

    def __init__(self, sciezka, read_only=False):
        self.sciezka = sciezka

    def get_messages(self, sid, include_compacted=False):
        with cz._odczyt(self.sciezka) as conn:
            return [cz._jak_hermes(r) for r in cz._wiersze_widoku(conn, sid)]

    def close(self):
        pass


@pytest.fixture(params=["zapasowy", "hermes"])
def czytnik(request, tmp_path, monkeypatch):
    if request.param == "hermes":
        monkeypatch.setattr(cz, "_hermes", lambda: (AtrapaDB, lambda rows, home=None: [cz.projektuj(m) for m in rows]))
    (tmp_path / "web").mkdir()
    baza = stan_hermesa.zbuduj(tmp_path / "web" / "state.db")
    c = cz.Czytnik(tmp_path, lambda: ["web"], tryb=request.param)
    assert c.tryb == request.param and c.wiersze_niezmienne is True
    yield c, baza
    assert c.tryb == request.param            # droga Hermesa nie spadła po cichu na zapasową
    cz.zamknij_pule()


def zapis(baza, sql, arg=()):
    conn = sqlite3.connect(baza)
    with conn:
        conn.execute(sql, arg)
    conn.close()


def odczyt(c, baza, sid="s-indeks"):
    """(wiersze, rodzaje odczytu); wiersze muszą być równe pełnemu odczytowi bez pamięci."""
    przed = dict(c.odczyty)
    wiersze = c.sesja("web", sid)
    assert wiersze == cz.czytaj_zapasowo(baza, sid)
    return wiersze, sorted(k for k in c.odczyty if c.odczyty[k] != przed.get(k, 0))


def test_dopisanie_wiersza_to_przyrost(czytnik):
    c, baza = czytnik
    stare, rodzaje = odczyt(c, baza, "s-stara")
    assert rodzaje == ["pelny"] and stare
    zamknieta, _ = odczyt(c, baza)
    zapis(baza, "INSERT INTO messages (session_id, role, content, timestamp) "
                "VALUES ('s-stara', 'assistant', 'dopisek na koniec', 999.0)")
    nowe, rodzaje = odczyt(c, baza, "s-stara")
    assert rodzaje == ["przyrost"] and nowe is not stare and len(nowe) == len(stare) + 1
    assert nowe[-1]["tresc"] == "dopisek na koniec" and all(a is b for a, b in zip(stare, nowe))
    ta_sama, rodzaje = odczyt(c, baza)                     # druga sesja: zapis jej nie dotknął
    assert rodzaje == ["bez_zmian"] and ta_sama is zamknieta


@pytest.mark.parametrize("sql, arg", [
    ("UPDATE messages SET timestamp = timestamp + 1 WHERE id = 4", ()),
    ("UPDATE messages SET display_metadata = ? WHERE id = 19", ('{"reactions": ["x"]}',)),   # ostatni wiersz
    ("DELETE FROM messages WHERE id = 4", ()),
    ("UPDATE messages SET display_order = 100000 WHERE id = 1", ()),
])
def test_zapis_w_miejscu_to_pelny_odczyt(czytnik, sql, arg):
    c, baza = czytnik
    stare, _ = odczyt(c, baza)
    obraz = json.dumps(stare)
    zapis(baza, sql, arg)
    nowe, rodzaje = odczyt(c, baza)
    assert rodzaje == ["pelny"] and nowe != stare and json.dumps(stare) == obraz


# ---------------------------------------------------------------------------------------------- scalanie

class Baza:
    def __init__(self, wpisy=(), przebiegi=(), sesje=None):
        self._wpisy, self._przebiegi, self._sesje = list(wpisy), list(przebiegi), sesje or {}

    def watek(self, wid):
        return {"id": wid, "rodzaj": "rozmowa"}

    def wpisy(self, wid, limit=80):
        return [dict(w) for w in self._wpisy][:limit]

    def przebiegi_watku(self, wid):
        return [dict(p) for p in self._przebiegi]

    def czlonkowie(self, wid):
        return [{"agent": a, "rola": "rozmowa"} for a in self._sesje]

    def sesje_watku(self, wid, agent=None, rola=None):
        return [{"sesja_id": s} for s in self._sesje.get(agent, [])]


class Wierny:
    """Atrapa z obiema umowami czytnika: zmiana = nowa lista, stare wiersze to te same obiekty."""
    linie_niezmienne = True
    wiersze_niezmienne = True
    tekst_steera = staticmethod(cz.tekst_steera)
    dopisek_w_steerze = staticmethod(cz.dopisek_w_steerze)

    def __init__(self, wiersze):
        self.wiersze = list(wiersze)

    def linia(self, agent, sesje):
        return [{"sesja_id": "s1", "stan": "ok", "wiersze": self.wiersze}]

    def dopisz(self, *nowe):
        self.wiersze = [*self.wiersze, *nowe]


class Zwykly(Wierny):
    linie_niezmienne = False
    wiersze_niezmienne = False


def wiersz(i, rola, tresc="", **kw):
    return {"id": i, "klucz": str(i), "ts": 100.0 + i, "rola": rola, "rodzaj": None, "tresc": tresc, **kw}


def kroki(i, cid, tresc=""):
    return wiersz(i, "assistant", tresc, tool_calls=[{"id": cid, "function": {
        "name": "terminal", "arguments": '{"command": "ls"}'}}])


def os_(db, czytnik):
    return json.dumps(sc.os_watku(db, czytnik, WID, budzenia=bz, plik=None, utajnij=str), ensure_ascii=False)


def test_scalanie_liczy_tylko_ogon(monkeypatch):
    sc._czlonkowie.clear()
    wolania = []
    prawdziwy = sc._czlonek

    def czlonek(*a, **k):
        wolania.append(k.get("wznow") is not None)
        return prawdziwy(*a, **k)

    monkeypatch.setattr(sc, "_czlonek", czlonek)
    w1 = {"id": "e_" + "0" * 21, "rodzaj": "wlasciciel", "utworzony_at": 100.0, "tekst": "zrób",
          "tryb": "bezposrednio", "zalaczniki": []}
    p1 = {"id": "p_1", "agent": "web", "rola": "rozmowa", "stan": "pracuje", "wyslany_at": 100.0, "user_msg_id": 1,
          "payload_sha": None, "payload": {}, "dopisany_do": None, "kroki": [], "wpis_id": w1["id"]}
    db = Baza([w1], [p1], {"web": ["s1"]})
    czyt = Wierny([wiersz(1, "user", "zrób"), kroki(2, "c1"), wiersz(3, "tool", "x.txt", tool_call_id="c1"),
                   wiersz(4, "assistant", "Gotowe.")])

    def liczone():
        del wolania[:]
        wynik = os_(db, czyt)
        jak = list(wolania)
        assert wynik == os_(db, Zwykly(czyt.wiersze))      # bez pamięci: znak w znak to samo
        return wynik, jak

    assert liczone()[1] == [False]                         # pierwszy raz: całość
    assert liczone()[1] == []                              # nic się nie zmieniło: z pamięci
    czyt.dopisz(wiersz(5, "user", "dalej"), kroki(6, "c2"))
    wynik, jak = liczone()
    assert jak == [True] and "dalej" in wynik              # dopisek: sam ogon, grupa kroków zostaje otwarta
    czyt.dopisz(wiersz(7, "tool", "y.txt", tool_call_id="c2"), wiersz(8, "assistant", "Koniec."))
    wynik, jak = liczone()
    assert jak == [True] and '"podglad": "y.txt"' in wynik and "Koniec." in wynik
    czyt.dopisz(wiersz(9, "tool", "Error: późny wynik", tool_call_id="c1"))
    assert liczone()[1] == [True, False]                   # wynik kroku sprzed granicy: wznowienie odrzucone, całość
    czyt.wiersze = [wiersz(1, "user", "zrób"), *czyt.wiersze[1:]]
    assert liczone()[1] == [False]                         # podmieniony wiersz (nowy obiekt): całość
    czyt.dopisz(wiersz(10, "assistant", "I jeszcze to."))
    wynik, jak = liczone()
    assert jak == [True] and "I jeszcze to." in wynik
