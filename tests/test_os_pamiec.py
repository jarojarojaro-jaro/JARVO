"""Pamięć pozycji członka na osi (scalanie._wydanie), umowa czytnika, na której stoi (Czytnik.linie_niezmienne),
i wąski odczyt przebiegów (rozmowy.przebiegi_osi). Atrapy jak w tests/test_scalanie.py."""
import json
import sqlite3
from pathlib import Path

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


def os_(db, czytnik, plik=None, etykieta=None):
    wynik = sc.os_watku(db, czytnik, WID, budzenia=bz, plik=plik, utajnij=str, etykieta=etykieta)
    return json.dumps(wynik, ensure_ascii=False)


@pytest.fixture
def liczba():
    """Dane mają jeden krok: wyliczenie jego etykiety oznacza ponowne przetworzenie sesji."""
    wolania = []

    def etykieta(nazwa, args):
        wolania.append(nazwa)
        return {}

    return etykieta, wolania


def z_pamiecia(liczba, db, staly, plik=None):
    """(odpowiedź z pamięcią, ile razy liczono pozycje); odpowiedź bez pamięci musi być znak w znak ta sama."""
    etykieta, wolania = liczba
    wolania.clear()
    wynik = os_(db, staly, plik, etykieta)
    liczone = len(wolania)
    wolania.clear()
    assert wynik == os_(db, Zwykly(staly.wiersze), plik, etykieta)
    assert wolania == ["terminal"]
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


def test_pliki_sprawdzane_tylko_dla_zwracanej_strony():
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


def test_losowy_os_z_pamiecia_zgodny_z_wynikiem_bez_pamieci(tmp_path):
    """Test losowy (300 kroków, stałe ziarno): nowy wpis, zmiana przebiegu, nowy wiersz sesji, zapis z drugiego
    połączenia do `rozmowy.db`, zmiana plików na dysku, strony `przed=` i `po=`, `pozycje_eksportu` i
    `pozycje_kontekstu`. Po każdym kroku wynik z pamięcią jest bajt w bajt równy wynikowi bez żadnej pamięci."""
    import heapq
    import random

    rz = load_script("hq/plugin/rozmowy.py", "jarvo_test_os_losowy_rozmowy")
    core = load_script("hq/plugin/hq_core.py", "jarvo_test_os_losowy_hq_core")
    sciezki = load_script("hq/plugin/sciezki.py", "jarvo_test_os_losowy_sciezki")
    ochrona = load_script("hq/plugin/ochrona.py", "jarvo_test_os_losowy_ochrona")

    class RozmowyBezPamieci(rz.Rozmowy):
        def wersja_danych(self):
            return None

    dom = tmp_path / "dom"
    jarvo_dir = dom / "jarvo"
    ws = jarvo_dir / "workspaces"
    ws.mkdir(parents=True)
    (jarvo_dir / "state").mkdir(parents=True)
    profile = dom / "profiles"
    (profile / "jarvo").mkdir(parents=True)

    state_db = profile / "jarvo" / "state.db"
    conn_s = sqlite3.connect(str(state_db))
    conn_s.execute("PRAGMA journal_mode = WAL")
    conn_s.executescript(stan_hermesa.SCHEMAT.read_text(encoding="utf-8"))
    conn_s.execute("INSERT INTO schema_version (version) VALUES (30)")
    conn_s.execute(
        "INSERT INTO sessions (id, source, title, started_at, last_activity_at) VALUES (?, 'api_server', 't', 100.0, 100.0)",
        ("s-los",),
    )
    conn_s.commit()
    conn_s.close()

    rozmowy_sciezka = jarvo_dir / "state" / "rozmowy.db"
    db = rz.Rozmowy(rozmowy_sciezka)
    db.migruj()
    db_ref = RozmowyBezPamieci(rozmowy_sciezka)
    czytnik = cz.Czytnik(profile, lambda: ["jarvo"], tryb="zapasowy")
    czytnik_ref = cz.Czytnik(profile, lambda: ["jarvo"], tryb="zapasowy")
    czytnik_ref.linie_niezmienne = False
    roots = core.Roots(jarvo_dir=jarvo_dir, korzen=dom)

    def plik_z_pamiecia(raw: str):
        p = core.safe_path(raw, roots)
        return core.file_entry(p) if p is not None else None

    def plik_bez_pamieci(raw: str):
        if not raw or "\x00" in raw:
            return None
        try:
            p = Path(sciezki.na_dysk(raw, dom)).resolve(strict=True)
        except (OSError, RuntimeError):
            return None
        dozw = [(jarvo_dir / r).resolve() for r in core.PREVIEW_ROOTS] + [
            jarvo_dir.parent.joinpath(*k).resolve() for k in core.PREVIEW_KANBAN
        ]
        for r in dozw:
            try:
                p.relative_to(r)
            except ValueError:
                continue
            if p.is_file() and not ochrona.poufny_krok(p.as_posix()):
                return core.file_entry(p)
            return None
        return None

    def os_ref(wid: str, *, przed=None, po=None, limit=8):
        """Referencyjne `os_watku` bez żadnej pamięci i z pełnym `heapq.merge`."""
        czytnik_ref._pamiec.clear()
        k = sc.dekoduj_kursor(przed or po)
        dane = sc.zrodla(db_ref, czytnik_ref, wid, budzenia=bz, utajnij=str)
        zr, info, g = dane["zrodla"], dane["info"], dane["g"]
        scalone = list(heapq.merge(*[[(ks, p) for p in v] for ks, v in zr.items()], key=lambda x: x[1]["ts"]))
        pelny = bool(k and k["g"] != g)
        if k and not pelny and przed:
            z = k["z"]
            strona = [x for x in scalone if x[0] in z and x[1]["_i"] < z[x[0]][0]][-limit:]
            nowe = {s: list(v) for s, v in z.items()}
        elif k and not pelny and po:
            z = k["z"]
            strona = [x for x in scalone if x[1]["_i"] >= (z[x[0]][1] if x[0] in z else 0)][:limit]
            nowe = {s: list(v) for s, v in z.items()}
        else:
            strona = scalone[-limit:]
            nowe = {s: [inf["koniec"], inf["koniec"]] for s, inf in info.items()}
        for s, p in strona:
            a, b = nowe.get(s, [p["_i"], p["_i"] + 1])
            nowe[s] = [min(a, p["_i"]), max(b, p["_i"] + 1)]
        for s, inf in info.items():
            if inf.get("od_ponownie") is not None and s in nowe:
                nowe[s][1] = max(nowe[s][0], min(nowe[s][1], inf["od_ponownie"]))
        ma_starsze = any(p["_i"] < nowe.get(s, [0, 0])[0] for s, p in scalone)
        kursor = sc.koduj_kursor(g, nowe)
        eksport = sc.pozycje_eksportu(db_ref, czytnik_ref, wid, limit=len(scalone) or 1,
                                     budzenia=bz, plik=plik_bez_pamieci, utajnij=str)
        assert [p["id"] for p in eksport] == [p["id"] for _, p in scalone]
        gotowe = {(s, p["_i"], p["id"]): e for (s, p), e in zip(scalone, eksport)}
        wynik = {"pozycje": [gotowe[s, p["_i"], p["id"]] for s, p in strona],
                 "przed": kursor if ma_starsze else None, "po": kursor}
        if pelny:
            wynik["pelny"] = True
        if dane["bledy"]:
            wynik["niedostepni"] = sorted({b["agent"] for b in dane["bledy"]})
        return wynik

    def rowny_json(a, b, opis):
        ja = json.dumps(a, ensure_ascii=False, sort_keys=True)
        jb = json.dumps(b, ensure_ascii=False, sort_keys=True)
        assert ja == jb, f"rozbieżność w {opis}"

    try:
        w = db.utworz_watek(tytul="Losowy")
        wid = w["id"]
        w_inny = db.utworz_watek(tytul="Inny")
        wid_inny = w_inny["id"]
        db.ustaw_sesje(wid, "jarvo", "s-los", rola="rozmowa")

        pliki_nazwy = [f"rap_{i}.md" for i in range(1, 5)]
        for nazwa in pliki_nazwy[:2]:
            (ws / nazwa).write_text(f"# {nazwa}\n", encoding="utf-8")

        rng = random.Random(20261214)
        wpisy_ids: list[str] = []
        przebiegi_ids: list[str] = []
        otwarte_wywolania: list[str] = []
        ts = 1_700_000_000.0
        msg_id = 0
        ost_przed: str | None = None
        ost_po: str | None = None

        def dopisz_wiersz_sesji(rola, tresc, *, tc=None, tcid=None, tname=None, ts_w=None, komp=0):
            nonlocal msg_id
            msg_id += 1
            t = ts if ts_w is None else ts_w
            ident = stan_hermesa._tozsamosc(rola, tresc, t, tcid, tc, tname)
            c = sqlite3.connect(str(state_db), timeout=5)
            try:
                with c:
                    c.execute(
                        "INSERT INTO messages (session_id, role, content, tool_call_id, tool_calls, tool_name, "
                        "timestamp, active, compacted, display_identity) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                        ("s-los", rola, tresc, tcid, tc, tname, t, 1 - komp, komp, ident),
                    )
            finally:
                c.close()
            return msg_id

        for krok in range(300):
            ts += rng.choice([0.0, 0.5, 1.0, 2.0])
            akcja = rng.choices(
                ["spoczynek", "wpis", "przebieg_nowy", "przebieg_zmiana", "sesja_wiersz",
                 "drugie_polaczenie", "plik_dysk", "inny_watek"],
                weights=[18, 16, 12, 12, 22, 10, 6, 4],
            )[0]

            if akcja == "wpis":
                nr = rng.randint(1, 4)
                zal = [{"path": f"/opt/data/jarvo/workspaces/rap_{nr}.md"}] if rng.random() < 0.3 else []
                e = db.dodaj_wpis(
                    wid, rodzaj="wlasciciel", tekst=f"Wpis krok {krok}", tryb=rng.choice(["jarvo", "bezposrednio"]),
                    zalaczniki=zal, klucz=f"k-{krok}", at=ts - (3.0 if rng.random() < 0.1 else 0.0),
                )
                wpisy_ids.append(e["id"])
            elif akcja == "przebieg_nowy" and wpisy_ids:
                eid = rng.choice(wpisy_ids)
                uid = dopisz_wiersz_sesji("user", f"Pytanie z kroku {krok}") if rng.random() < 0.7 else None
                p = db.dodaj_przebieg(
                    watek_id=wid, wpis_id=eid, lancuch_id=eid, agent="jarvo", rola="rozmowa", sesja_id="s-los",
                    stan=rng.choice(["pracuje", "gotowe"]), wyslany_at=ts, user_msg_id=uid,
                    kroki=[{"narzedzie": "terminal", "czas_ms": krok % 50}], utworzony_at=ts,
                )
                przebiegi_ids.append(p["id"])
            elif akcja == "przebieg_zmiana" and przebiegi_ids:
                pid = rng.choice(przebiegi_ids)
                db.zmien_przebieg(
                    pid,
                    stan=rng.choice(["pracuje", "gotowe", "blad"]),
                    kroki=[{"narzedzie": "terminal", "czas_ms": 10 + (krok % 30)}],
                )
            elif akcja == "sesja_wiersz":
                typ = rng.choice(["asystent", "krok", "wynik", "cofniety"])
                if typ == "krok":
                    cid = f"call_{krok}"
                    tc = json.dumps([{"id": cid, "type": "function",
                                      "function": {"name": "terminal", "arguments": '{"command": "ls"}'}}])
                    dopisz_wiersz_sesji("assistant", "", tc=tc)
                    otwarte_wywolania.append(cid)
                elif typ == "wynik" and otwarte_wywolania:
                    cid = otwarte_wywolania.pop(0)
                    wyn = "Error: nie wyszlo" if rng.random() < 0.3 else f"Wynik {krok}"
                    dopisz_wiersz_sesji("tool", wyn, tcid=cid, tname="terminal")
                elif typ == "cofniety":
                    dopisz_wiersz_sesji("assistant", f"Cofniety krok {krok}", ts_w=ts - 50.0)
                else:
                    nr = rng.randint(1, 4)
                    dopisz_wiersz_sesji("assistant", f"Odpowiedz {krok}: /opt/data/jarvo/workspaces/rap_{nr}.md")
            elif akcja == "drugie_polaczenie":
                obce = sqlite3.connect(str(rozmowy_sciezka), timeout=5)
                try:
                    with obce:
                        if przebiegi_ids and rng.random() < 0.5:
                            obce.execute("UPDATE przebiegi SET stan = ? WHERE id = ?",
                                         (rng.choice(["pracuje", "gotowe"]), rng.choice(przebiegi_ids)))
                        elif wpisy_ids:
                            obce.execute("UPDATE wpisy SET tekst = ? WHERE id = ?",
                                         (f"Zmieniony obcym {krok}", rng.choice(wpisy_ids)))
                finally:
                    obce.close()
            elif akcja == "plik_dysk":
                cel = ws / rng.choice(pliki_nazwy)
                if cel.exists() and rng.random() < 0.4:
                    cel.unlink()
                else:
                    cel.write_text(f"# wersja {krok}\n" + ("x" * (krok % 20)), encoding="utf-8")
            elif akcja == "inny_watek":
                db.dodaj_wpis(wid_inny, rodzaj="wlasciciel", tekst=f"Inny {krok}", klucz=f"inny-{krok}", at=ts)

            lim = rng.choice([3, 5, 8])
            got = sc.os_watku(db, czytnik, wid, limit=lim, budzenia=bz, plik=plik_z_pamiecia, utajnij=str)
            ref = os_ref(wid, limit=lim)
            rowny_json(got, ref, f"krok {krok} ({akcja}) najnowsza")

            if ost_przed is not None:
                got_p = sc.os_watku(db, czytnik, wid, przed=ost_przed, limit=lim, budzenia=bz,
                                    plik=plik_z_pamiecia, utajnij=str)
                ref_p = os_ref(wid, przed=ost_przed, limit=lim)
                rowny_json(got_p, ref_p, f"krok {krok} ({akcja}) przed")
            if ost_po is not None:
                got_o = sc.os_watku(db, czytnik, wid, po=ost_po, limit=lim, budzenia=bz,
                                    plik=plik_z_pamiecia, utajnij=str)
                ref_o = os_ref(wid, po=ost_po, limit=lim)
                rowny_json(got_o, ref_o, f"krok {krok} ({akcja}) po")

            if krok % 15 == 0:
                czytnik_ref._pamiec.clear()
                rowny_json(
                    sc.pozycje_eksportu(db, czytnik, wid, limit=lim * 2, budzenia=bz, plik=plik_z_pamiecia, utajnij=str),
                    sc.pozycje_eksportu(db_ref, czytnik_ref, wid, limit=lim * 2, budzenia=bz,
                                        plik=plik_bez_pamieci, utajnij=str),
                    f"krok {krok} eksport",
                )
                czytnik_ref._pamiec.clear()
                rowny_json(
                    sc.pozycje_kontekstu(db, czytnik, wid, budzenia=bz, utajnij=str),
                    sc.pozycje_kontekstu(db_ref, czytnik_ref, wid, budzenia=bz, utajnij=str),
                    f"krok {krok} kontekst",
                )

            if got["przed"] is not None:
                ost_przed = got["przed"]
            ost_po = got["po"]
    finally:
        czytnik.zamknij()
        czytnik_ref.zamknij()
        cz.zamknij_pule()
        db.zamknij()
        db_ref.zamknij()





