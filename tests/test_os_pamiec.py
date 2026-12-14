"""Pamięć pozycji członka na osi (scalanie._wydanie), umowa czytnika, na której stoi (Czytnik.linie_niezmienne),
i wąski odczyt przebiegów (rozmowy.przebiegi_osi). Atrapy jak w tests/test_scalanie.py."""
import json
import sqlite3

import pytest

import stan_hermesa
from conftest import load_script

sc = load_script("hq/plugin/scalanie.py", "jarvo_test_os_pamiec")
cz = load_script("hq/plugin/czytnik.py", "jarvo_test_os_pamiec_czytnik")
bz = load_script("hq/plugin/budzenia.py", "jarvo_test_os_pamiec_budzenia")

WID = "w_" + "b" * 21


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


class Staly:
    """Atrapa z umową prawdziwego Czytnika: lista wierszy sesji nie jest zmieniana w miejscu, zmiana = nowa lista."""
    linie_niezmienne = True
    tekst_steera = staticmethod(cz.tekst_steera)
    dopisek_w_steerze = staticmethod(cz.dopisek_w_steerze)

    def __init__(self, wiersze):
        self.wiersze = list(wiersze)

    def linia(self, agent, sesje):
        return [{"sesja_id": "s1", "stan": "ok", "wiersze": self.wiersze}]

    def dopisz(self, *nowe):
        self.wiersze = [*self.wiersze, *nowe]


class Zwykly(Staly):
    """Ten sam czytnik bez umowy: scalanie liczy pozycje od nowa (odpowiedź bez pamięci)."""
    linie_niezmienne = False


def wiersz(i, rola, tresc="", **kw):
    return {"id": i, "klucz": str(i), "ts": 100.0 + i, "rola": rola, "rodzaj": None, "tresc": tresc, **kw}


def wpis(i, tekst="", **kw):
    return {"id": f"e_{i:021x}", "rodzaj": "wlasciciel", "utworzony_at": 100.0 + i, "tekst": tekst,
            "tryb": kw.pop("tryb", None), "zalaczniki": [], **kw}


def przebieg(pid, stan="gotowe", **kw):
    return {"id": pid, "agent": "web", "rola": "rozmowa", "stan": stan, "wyslany_at": 100.0, "user_msg_id": None,
            "payload_sha": None, "payload": {}, "dopisany_do": None, "kroki": [], "wpis_id": None, **kw}


def dane():
    w1 = wpis(0, tekst="zrób", tryb="bezposrednio")
    p1 = przebieg("p_1", stan="pracuje", user_msg_id=1, wpis_id=w1["id"])
    wiersze = [wiersz(1, "user", "zrób"),
               wiersz(2, "assistant", "", tool_calls=[{"id": "c1", "function": {
                   "name": "terminal", "arguments": '{"command": "ls"}'}}]),
               wiersz(3, "tool", "x.txt", tool_call_id="c1"),
               wiersz(4, "assistant", "Gotowe: /opt/data/x.txt.")]
    return Baza([w1], [p1], {"web": ["s1"]}), Staly(wiersze)


def os_(db, czytnik, plik=None):
    return json.dumps(sc.os_watku(db, czytnik, WID, budzenia=bz, plik=plik, utajnij=str), ensure_ascii=False)


@pytest.fixture
def liczba(monkeypatch):
    """Lista wywołań prawdziwego _czlonek; pamięć pozycji pusta na starcie testu."""
    sc._czlonkowie.clear()
    wolania = []
    prawdziwy = sc._czlonek
    monkeypatch.setattr(sc, "_czlonek", lambda *a, **k: wolania.append(1) or prawdziwy(*a, **k))
    return wolania


def z_pamiecia(liczba, db, staly, plik=None):
    """(odpowiedź z pamięcią, ile razy liczono pozycje); odpowiedź bez pamięci musi być znak w znak ta sama."""
    przed = len(liczba)
    wynik = os_(db, staly, plik)
    liczone = len(liczba) - przed
    assert wynik == os_(db, Zwykly(staly.wiersze), plik)
    return wynik, liczone


def test_pozycje_czlonka_z_pamieci_te_same_co_bez_pamieci(liczba):
    db, staly = dane()
    sa = {"/opt/data/x.txt"}
    plik = lambda s: {"path": s} if s in sa else None                        # noqa: E731
    pierwsza, liczone = z_pamiecia(liczba, db, staly, plik)
    assert liczone == 1
    assert '"podglad": "x.txt"' in pierwsza and '"path": "/opt/data/x.txt"' in pierwsza
    druga, liczone = z_pamiecia(liczba, db, staly, plik)
    assert (druga, liczone) == (pierwsza, 0)               # z pamięci, a podgląd kroku nie zniknął z pamięci
    sa.clear()                                             # plik zniknął z dysku: karta pliku nie może zostać
    bez_pliku, liczone = z_pamiecia(liczba, db, staly, plik)
    assert liczone == 0 and bez_pliku != pierwsza and "/opt/data/x.txt\"}" not in bez_pliku


def test_pliki_sprawdzane_tylko_dla_zwracanej_strony(liczba):
    """Wywołanie `os_watku(..., limit=4)` nie może sprawdzać na dysku (`plik()`) ścieżek z pozycji spoza strony."""
    wpisy, przebiegi, wiersze = [], [], []
    for n in range(1, 21):
        ts = 100.0 + n * 10.0
        w = wpis(n, tekst=f"tura {n}", tryb="bezposrednio", zalaczniki=[{"path": f"/opt/data/zal_{n}.txt"}])
        w["utworzony_at"] = ts
        wpisy.append(w)
        przebiegi.append(przebieg(f"p_{n}", stan="gotowe", user_msg_id=2 * n - 1, wyslany_at=ts + 0.1, wpis_id=w["id"]))
        wiersze.append(wiersz(2 * n - 1, "user", f"tura {n}"))
        wiersze[-1]["ts"] = ts + 0.1
        wiersze.append(wiersz(2 * n, "assistant", f"Raport w /opt/data/odp_{n}.txt"))
        wiersze[-1]["ts"] = ts + 0.5
    db = Baza(wpisy, przebiegi, {"web": ["s1"]})
    staly = Staly(wiersze)
    sprawdzane: list[str] = []

    def plik(s):
        sprawdzane.append(s)
        return {"path": s}

    pierwsza = sc.os_watku(db, staly, WID, limit=4, budzenia=bz, plik=plik, utajnij=str)
    assert len(pierwsza["pozycje"]) == 4
    assert len(sprawdzane) == 4, f"sprawdzono {len(sprawdzane)} ścieżek zamiast 4 ze strony: {sprawdzane[:8]}"
    assert set(sprawdzane) == {"/opt/data/zal_19.txt", "/opt/data/odp_19.txt",
                               "/opt/data/zal_20.txt", "/opt/data/odp_20.txt"}
    sprawdzane.clear()
    druga = sc.os_watku(db, staly, WID, limit=4, budzenia=bz, plik=plik, utajnij=str)
    assert druga == pierwsza and len(sprawdzane) == 4
    # Porównanie z drogą bez pamięci: wynik bajt w bajt ten sam
    sprawdzane.clear()
    bez_pam = sc.os_watku(db, Zwykly(staly.wiersze), WID, limit=4, budzenia=bz, plik=plik, utajnij=str)
    assert json.dumps(pierwsza, ensure_ascii=False) == json.dumps(bez_pam, ensure_ascii=False)
    assert len(sprawdzane) == 4


def test_pamiec_pozycji_uniewaznia_kazda_zmiana_wejscia(liczba):
    db, staly = dane()
    w_toku, liczone = z_pamiecia(liczba, db, staly)
    assert liczone == 1 and '"w_toku": true' in w_toku
    assert z_pamiecia(liczba, db, staly) == (w_toku, 0)
    db._przebiegi[0]["stan"] = "gotowe"                    # zmiana stanu przebiegu
    gotowe, liczone = z_pamiecia(liczba, db, staly)
    assert liczone == 1 and gotowe != w_toku and '"w_toku": true' not in gotowe
    db._wpisy[0] = {**db._wpisy[0], "tryb": "narada"}      # zmiana wpisu, z którego odpowiedź bierze tryb
    narada, liczone = z_pamiecia(liczba, db, staly)
    assert liczone == 1 and narada != gotowe
    db._wpisy.append(wpis(9, tekst="i jeszcze jedno"))     # nowy wpis
    z_wpisem, liczone = z_pamiecia(liczba, db, staly)
    assert liczone == 1 and "i jeszcze jedno" in z_wpisem and z_wpisem != narada
    staly.dopisz(wiersz(15, "assistant", "Dopisane po chwili"))      # nowa wiadomość w sesji
    z_wiadomoscia, liczone = z_pamiecia(liczba, db, staly)
    assert liczone == 1 and "Dopisane po chwili" in z_wiadomoscia
    assert z_pamiecia(liczba, db, staly) == (z_wiadomoscia, 0)


def test_czytnik_oddaje_te_sama_liste_do_zapisu_w_state_db(tmp_path):
    """Umowa, na której stoi pamięć pozycji: ta sama wersja state.db = ten sam obiekt listy, zapis = nowa lista,
    a stara zostaje nietknięta."""
    (tmp_path / "web").mkdir()
    baza = stan_hermesa.zbuduj(tmp_path / "web" / "state.db")
    czytnik = cz.Czytnik(tmp_path, lambda: ["web"], tryb="zapasowy")
    assert czytnik.linie_niezmienne is True
    try:
        a = czytnik.linia("web", ["s-indeks"])[0]["wiersze"]
        obraz = json.dumps(a)
        assert a and czytnik.linia("web", ["s-indeks"])[0]["wiersze"] is a
        conn = sqlite3.connect(baza)
        with conn:
            conn.execute("UPDATE messages SET timestamp = timestamp + 1 WHERE session_id = 's-indeks'")
        conn.close()
        b = czytnik.linia("web", ["s-indeks"])[0]["wiersze"]
        assert b is not a and b != a and json.dumps(a) == obraz
    finally:
        cz.zamknij_pule()


def test_os_czyta_przebiegi_waskim_odczytem():
    class BazaWaska(Baza):
        def przebiegi_watku(self, wid):
            raise AssertionError("oś ma czytać przebiegi_osi")

        def przebiegi_osi(self, wid):
            return [dict(p) for p in self._przebiegi]

    db, staly = dane()
    waska = BazaWaska(db._wpisy, db._przebiegi, db._sesje)
    assert os_(waska, Zwykly(staly.wiersze)) == os_(db, Zwykly(staly.wiersze))


def test_sql_przebiegow_osi_zostawia_payload_tylko_dopiskom():
    rz = load_script("hq/plugin/rozmowy.py", "jarvo_test_os_pamiec_rozmowy")
    klasa = next(k for k in vars(rz).values() if isinstance(k, type) and hasattr(k, "_sql_przebiegow_osi"))
    conn = sqlite3.connect(":memory:")
    conn.execute("CREATE TABLE przebiegi (id TEXT, watek_id TEXT, utworzony_at REAL, dopisany_do TEXT, payload TEXT, "
                 "kroki TEXT)")
    conn.executemany("INSERT INTO przebiegi VALUES (?, ?, ?, ?, ?, ?)", [
        ("p2", "w1", 2.0, "p1", '{"prosba": "i logo"}', "[]"),
        ("p1", "w1", 1.0, None, '{"prosba": "' + "x" * 1000 + '"}', "[1]"),
        ("p3", "w2", 3.0, None, "{}", "[]")])
    kolumny = [r[1] for r in conn.execute("PRAGMA table_info(przebiegi)")]
    sql = klasa._sql_przebiegow_osi(kolumny)
    kursor = conn.execute(sql, ("w1",))
    assert [d[0] for d in kursor.description] == kolumny
    assert kursor.fetchall() == [("p1", "w1", 1.0, None, "{}", "[1]"),
                                 ("p2", "w1", 2.0, "p1", '{"prosba": "i logo"}', "[]")]
    assert klasa._sql_przebiegow_osi(["id", "watek_id", "utworzony_at"]) is None
    conn.close()


def test_przebiegi_osi_pamiec_i_zapis_drugiego_polaczenia(tmp_path, monkeypatch):
    """W spoczynku `przebiegi_osi` nie wykonuje SELECT; zapis własny i zapis z drugiego połączenia unieważniają pamięć."""
    rz = load_script("hq/plugin/rozmowy.py", "jarvo_test_os_pamiec_rozmowy_v")
    db = rz.Rozmowy(tmp_path / "rozmowy.db")
    try:
        db.migruj()
        w = db.utworz_watek(tytul="test")
        wid = w["id"]
        e = db.dodaj_wpis(wid, rodzaj="wlasciciel", tekst="hej", klucz="k1")
        p = db.dodaj_przebieg(watek_id=wid, wpis_id=e["id"], lancuch_id=e["id"], agent="jarvo",
                              stan="pracuje", kroki=[{"narzedzie": "terminal", "czas_ms": 12}])

        odczyty = []
        oryg_odczyt = db._odczyt

        def liczacy_odczyt():
            odczyty.append(1)
            return oryg_odczyt()

        monkeypatch.setattr(db, "_odczyt", liczacy_odczyt)

        p1 = db.przebiegi_osi(wid)
        assert len(odczyty) == 1 and len(p1) == 1 and p1[0]["stan"] == "pracuje"
        # Spoczynek: bez wywołania _odczyt (SQL), wynik identyczny
        p2 = db.przebiegi_osi(wid)
        assert len(odczyty) == 1 and p2 == p1
        # Zapis z drugiego połączenia SQLite (jak proces bramy) musi natychmiast unieważnić pamięć
        obce = sqlite3.connect(str(db.sciezka))
        try:
            obce.execute("UPDATE przebiegi SET stan = 'gotowe' WHERE id = ?", (p["id"],))
            obce.commit()
        finally:
            obce.close()
        p3 = db.przebiegi_osi(wid)
        assert len(odczyty) == 2 and p3[0]["stan"] == "gotowe"
        # Ponowny spoczynek: z pamięci
        p4 = db.przebiegi_osi(wid)
        assert len(odczyty) == 2 and p4 == p3
        # Zapis własny przez Rozmowy też unieważnia pamięć
        db.zmien_przebieg(p["id"], stan="blad")
        odczyty.clear()
        p5 = db.przebiegi_osi(wid)
        assert len(odczyty) == 1 and p5[0]["stan"] == "blad"
    finally:
        db.zamknij()


def test_wpisy_pamiec_i_zapis_drugiego_polaczenia(tmp_path, monkeypatch):
    """W spoczynku `wpisy(wid, limit=...)` nie wykonuje SELECT; zapis własny i z drugiego połączenia unieważniają pamięć."""
    rz = load_script("hq/plugin/rozmowy.py", "jarvo_test_os_pamiec_rozmowy_w")
    db = rz.Rozmowy(tmp_path / "rozmowy.db")
    try:
        db.migruj()
        w = db.utworz_watek(tytul="test")
        wid = w["id"]
        e1 = db.dodaj_wpis(wid, rodzaj="wlasciciel", tekst="raz", klucz="k1", at=10.0)
        e2 = db.dodaj_wpis(wid, rodzaj="wlasciciel", tekst="dwa", klucz="k2", at=20.0)

        odczyty = []
        oryg_odczyt = db._odczyt

        def liczacy_odczyt():
            odczyty.append(1)
            return oryg_odczyt()

        monkeypatch.setattr(db, "_odczyt", liczacy_odczyt)

        w1 = db.wpisy(wid, limit=10_000)
        assert len(odczyty) == 1 and [x["tekst"] for x in w1] == ["raz", "dwa"]
        # Spoczynek: bez SELECT, wynik identyczny
        w2 = db.wpisy(wid, limit=10_000)
        assert len(odczyty) == 1 and w2 == w1
        # Zapis z drugiego połączenia SQLite natychmiast unieważnia pamięć
        obce = sqlite3.connect(str(db.sciezka))
        try:
            obce.execute("UPDATE wpisy SET tekst = 'dwa-zmienione' WHERE id = ?", (e2["id"],))
            obce.commit()
        finally:
            obce.close()
        w3 = db.wpisy(wid, limit=10_000)
        assert len(odczyty) == 2 and [x["tekst"] for x in w3] == ["raz", "dwa-zmienione"]
        # Zapis własny i filtry przed_at / po_at działają dokładnie jak przed
        db.dodaj_wpis(wid, rodzaj="wlasciciel", tekst="trzy", klucz="k3", at=30.0)
        odczyty.clear()
        w4 = db.wpisy(wid, limit=10_000)
        assert len(odczyty) == 1 and [x["tekst"] for x in w4] == ["raz", "dwa-zmienione", "trzy"]
        assert [x["id"] for x in db.wpisy(wid, przed_at=20.0)] == [e1["id"]]
        assert [x["tekst"] for x in db.wpisy(wid, po_at=20.0)] == ["trzy"]
    finally:
        db.zamknij()




