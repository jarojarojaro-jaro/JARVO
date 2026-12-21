"""Odczyt przyrostowy: czytnik (czytaj_przyrostowo, obie drogi) i wznowienie pozycji członka (scalanie._ogon).
Każdy wynik jest porównany z odczytem bez pamięci."""
from contextlib import contextmanager
from enum import Enum
import json
import random
import sqlite3

import pytest

import stan_hermesa
from conftest import load_script

cz = load_script("hq/plugin/czytnik.py", "jarvo_test_przyrost_czytnik")
sc = load_script("hq/plugin/scalanie.py", "jarvo_test_przyrost_scalanie")
bz = load_script("hq/plugin/budzenia.py", "jarvo_test_przyrost_budzenia")

WID = "w_" + "c" * 21


class AtrapaView(Enum):
    ACTIVE = "active"
    DISPLAY = "display"
    ALL = "all"


class AtrapaRead:
    def __init__(self, view=AtrapaView.ACTIVE):
        self.view = view


class AtrapaWiersz:
    def __init__(self, slownik):
        self._slownik = slownik

    def as_wire_row(self):
        return dict(self._slownik)


def atrapa_hermesa(czytaj_wiersze=None, *, po_odczycie=None):
    """Atrapa czwórki z `czytnik._hermes()` (interfejs `persistence_assembly.open_persistence_reader`)."""
    def domyslne_wiersze(sciezka, sid):
        with cz._odczyt(sciezka) as conn:
            return [cz._jak_hermes(r) for r in cz._wiersze_widoku(conn, sid)]

    fn = czytaj_wiersze or domyslne_wiersze

    class _Sessions:
        def __init__(self, sciezka):
            self._sciezka = sciezka

        def get(self, sid):
            with cz._odczyt(self._sciezka) as conn:
                r = conn.execute("SELECT id FROM sessions WHERE id = ?", (sid,)).fetchone()
            return {"id": r["id"]} if r is not None else None

    class _Messages:
        def __init__(self, sciezka):
            self._sciezka = sciezka

        def read_transcript(self, sid, request=None):
            assert request is not None and request.view is AtrapaView.DISPLAY
            if po_odczycie is not None:
                po_odczycie(sid)
            return tuple(AtrapaWiersz(w) for w in fn(self._sciezka, sid))

    class _Store:
        def __init__(self, sciezka):
            self.sessions = _Sessions(sciezka)
            self.messages = _Messages(sciezka)

    @contextmanager
    def open_reader(target, *, record_init_error=True):
        assert record_init_error is False
        yield _Store(target)

    return open_reader, AtrapaRead, AtrapaView, lambda rows, home=None: [cz.projektuj(m) for m in rows]


@pytest.fixture(params=["zapasowy", "hermes"])
def czytnik(request, tmp_path, monkeypatch):
    if request.param == "hermes":
        monkeypatch.setattr(cz, "_hermes", atrapa_hermesa)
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


def test_przyrost_nie_czyta_calych_starych_wierszy_z_sql(tmp_path, monkeypatch):
    """Po dopisaniu nowych wierszy czytnik nie wykonuje pełnego CTE `_wiersze_widoku` ani pełnego `get_messages`:
    czyta z bazy tylko wiersze o `id > max_id`, a dla niezmienionej sesji nie robi żadnego `SELECT *`."""
    (tmp_path / "web").mkdir()
    baza = stan_hermesa.zbuduj(tmp_path / "web" / "state.db")

    # 1. Tryb zapasowy: śledzenie SQL przez set_trace_callback na połączeniu z puli
    cz.zamknij_pule()
    c_zap = cz.Czytnik(tmp_path, lambda: ["web"], tryb="zapasowy")
    try:
        stare = c_zap.sesja("web", "s-indeks")
        zamknieta = c_zap.sesja("web", "s-stara")
        assert stare and zamknieta

        zapis(baza, "INSERT INTO messages (session_id, role, content, timestamp, active, compacted, display_identity) "
                    "VALUES ('s-indeks', 'assistant', 'nowa odpowiedź', 999.0, 1, 0, X'01020304')")

        zapytania: list[str] = []
        with cz._odczyt(baza) as conn:
            conn.set_trace_callback(zapytania.append)
        try:
            nowe = c_zap.sesja("web", "s-indeks")
            zap_dopisek = list(zapytania)
            assert len(nowe) == len(stare) + 1
            assert all(a is b for a, b in zip(stare, nowe))
            assert not any("WITH page AS" in sql for sql in zap_dopisek), zap_dopisek
            assert any("id > " in sql for sql in zap_dopisek), zap_dopisek

            zapytania.clear()
            ta_sama = c_zap.sesja("web", "s-stara")
            zap_bez_zmian = list(zapytania)
            assert ta_sama is zamknieta
            assert not any("SELECT *" in sql for sql in zap_bez_zmian), zap_bez_zmian
        finally:
            with cz._odczyt(baza) as conn:
                conn.set_trace_callback(None)
        assert nowe == cz.czytaj_zapasowo(baza, "s-indeks")
    finally:
        c_zap.zamknij()
        cz.zamknij_pule()

    # 2. Tryb hermes: przy dopisaniu i dla niezmienionej sesji nie wolno wywoływać pełnego read_transcript
    wywolania_get = [0]

    monkeypatch.setattr(cz, "_hermes", lambda: atrapa_hermesa(po_odczycie=lambda _sid: wywolania_get.__setitem__(0, wywolania_get[0] + 1)))
    c_her = cz.Czytnik(tmp_path, lambda: ["web"], tryb="hermes")
    try:
        stare_h = c_her.sesja("web", "s-indeks")
        zamknieta_h = c_her.sesja("web", "s-stara")
        assert wywolania_get[0] == 2

        zapis(baza, "INSERT INTO messages (session_id, role, content, timestamp, active, compacted, display_identity) "
                    "VALUES ('s-indeks', 'assistant', 'druga odpowiedź', 1000.0, 1, 0, X'05060708')")

        wywolania_get[0] = 0
        nowe_h = c_her.sesja("web", "s-indeks")
        assert nowe_h == cz.czytaj_zapasowo(baza, "s-indeks")
        assert len(nowe_h) == len(stare_h) + 1
        assert all(a is b for a, b in zip(stare_h, nowe_h))
        assert wywolania_get[0] == 0

        ta_sama_h = c_her.sesja("web", "s-stara")
        assert ta_sama_h is zamknieta_h
        assert wywolania_get[0] == 0

        # Dopisanie wiersza o wcześniejszym display_order (jak kopia ogona przy kompresji): bezpieczny pełny odczyt
        zapis(baza, "INSERT INTO messages (session_id, role, content, timestamp, active, compacted, display_identity, "
                    "display_order) VALUES ('s-indeks', 'user', 'podmieniony', 1001.0, 1, 0, X'090a0b0c', 1)")
        wywolania_get[0] = 0
        podmienione = c_her.sesja("web", "s-indeks")
        assert podmienione == cz.czytaj_zapasowo(baza, "s-indeks")
        assert wywolania_get[0] == 1
    finally:
        c_her.zamknij()
        cz.zamknij_pule()


def test_kontrprzyklad_podmiana_tresci_tej_samej_dlugosci_po_odbudowie_indeksu(czytnik):
    """Realna ścieżka Hermesa: set_user_message_content / resolve_and_repair_transcript_batch zmienia treść
    na tekst tej samej długości w bajtach, a _ensure_display_order odbudowuje display_order na to samo id."""
    c, baza = czytnik
    stare, _ = odczyt(c, baza, "s-indeks")
    conn = sqlite3.connect(baza)
    with conn:
        w = conn.execute(
            "SELECT id, role, timestamp, tool_call_id, tool_calls, tool_name FROM messages "
            "WHERE session_id = 's-indeks' AND content = 'dopisz NIP'"
        ).fetchone()
        assert w is not None
        nowa_tresc = "dopisz VAT"            # dokładnie 10 bajtów UTF-8, jak "dopisz NIP"
        conn.execute("UPDATE messages SET content = ? WHERE id = ?", (nowa_tresc, w[0]))
        nowa_ident = stan_hermesa._tozsamosc(w[1], nowa_tresc, w[2], w[3], w[4], w[5])
        # Odbudowa indeksu jak SessionDB._ensure_display_order: display_order wraca na to samo id
        conn.execute("UPDATE messages SET display_order = ?, display_identity = ? WHERE id = ?",
                     (w[0], nowa_ident, w[0]))
    conn.close()
    nowe, rodzaje = odczyt(c, baza, "s-indeks")
    assert rodzaje == ["pelny"] and nowe != stare
    assert any(p["tresc"] == "dopisz VAT" for p in nowe)


def test_kontrprzyklad_podmiana_tresci_tej_samej_dlugosci_bez_indeksu(czytnik):
    """Realna ścieżka Hermesa (transcript_repair.py:49, set_user_message_content:867) na starej sesji bez
    display_order: naprawa białoznakowego wiersza '   ' -> 'tak' (3 bajty -> 3 bajty)."""
    c, baza = czytnik
    conn = sqlite3.connect(baza)
    with conn:
        conn.execute("INSERT INTO messages (session_id, role, content, timestamp, active, compacted) "
                     "VALUES ('s-stara', 'assistant', '   ', 200.0, 1, 0)")
        conn.execute("UPDATE messages SET display_order = NULL WHERE session_id = 's-stara'")
    conn.close()
    stare, _ = odczyt(c, baza, "s-stara")
    zapis(baza, "UPDATE messages SET content = 'tak' WHERE session_id = 's-stara' AND content = '   '")
    nowe, rodzaje = odczyt(c, baza, "s-stara")
    assert rodzaje == ["pelny"] and nowe != stare and nowe[-1]["tresc"] == "tak"


def test_kontrprzyklad_tresc_null_na_pusty_w_starej_sesji(czytnik):
    """Zmiana content z NULL na '' w starej sesji bez indeksu zmienia klucz deduplikacji przy kolejnym dopisku."""
    c, baza = czytnik
    conn = sqlite3.connect(baza)
    with conn:
        conn.execute("INSERT INTO messages (session_id, role, content, timestamp, active, compacted) "
                     "VALUES ('s-stara', 'user', NULL, 250.0, 1, 0)")
        conn.execute("UPDATE messages SET display_order = NULL WHERE session_id = 's-stara'")
    conn.close()
    stare, _ = odczyt(c, baza, "s-stara")
    conn = sqlite3.connect(baza)
    with conn:
        conn.execute("UPDATE messages SET content = '' WHERE session_id = 's-stara' AND timestamp = 250.0")
        conn.execute("INSERT INTO messages (session_id, role, content, timestamp, active, compacted) "
                     "VALUES ('s-stara', 'user', '', 250.0, 1, 0)")
    conn.close()
    nowe, rodzaje = odczyt(c, baza, "s-stara")
    assert rodzaje == ["pelny"] and len(nowe) == len(stare)


def test_kontrprzyklad_backfill_display_identity_bez_zmiany_display_order(tmp_path):
    """_ensure_display_order na starej sesji bez duplikatów wypełnia display_identity bez zmiany display_order."""
    (tmp_path / "web").mkdir()
    baza = stan_hermesa.zbuduj(tmp_path / "web" / "state.db")
    conn = sqlite3.connect(baza)
    with conn:
        conn.execute("INSERT INTO sessions (id, source, title, started_at, last_activity_at) "
                     "VALUES ('s-unik', 'api_server', 'Unikalna', 100.0, 110.0)")
        conn.execute("INSERT INTO messages (session_id, role, content, timestamp, active, compacted) "
                     "VALUES ('s-unik', 'user', 'raz', 101.0, 1, 0)")
        conn.execute("INSERT INTO messages (session_id, role, content, timestamp, active, compacted) "
                     "VALUES ('s-unik', 'assistant', 'dwa', 102.0, 1, 0)")
    conn.close()
    try:
        poz1, stan1, rodzaj1 = cz.czytaj_przyrostowo(baza, "s-unik")
        assert rodzaj1 == "pelny" and stan1["indeks"] is False and len(poz1) == 2

        conn = sqlite3.connect(baza)
        with conn:
            for r in conn.execute("SELECT id, role, content, timestamp, tool_call_id, tool_calls, tool_name "
                                  "FROM messages WHERE session_id = 's-unik'").fetchall():
                ident = stan_hermesa._tozsamosc(r[1], r[2], r[3], r[4], r[5], r[6])
                conn.execute("UPDATE messages SET display_identity = ? WHERE id = ?", (ident, r[0]))
        conn.close()

        poz2, stan2, rodzaj2 = cz.czytaj_przyrostowo(baza, "s-unik", stan1)
        assert rodzaj2 == "pelny" and stan2["indeks"] is True and poz2 == poz1
    finally:
        cz.zamknij_pule()


def test_kontrprzyklad_dopisz_kopie_nosnika_kompresji_w_starej_sesji_hermes(tmp_path, monkeypatch):
    """W starej sesji bez indeksu `_display_dedupe_key` liczy tożsamość nośnika kompresji z rozpakowanej
    treści użytkownika; dopisanie zwykłej kopii tej treści musi wrócić do pełnego odczytu zamiast dublować wpis."""
    def wierne_wiersze(sciezka, sid):
        with cz._odczyt(sciezka) as conn:
            wybrane = {}
            for r in conn.execute(
                "SELECT * FROM messages WHERE session_id = ? AND (active = 1 OR compacted = 1) ORDER BY id ASC",
                (sid,),
            ):
                if (cz._meta(r["display_metadata"]) or {}).get("model_only"):
                    continue
                tresc = r["content"]
                if r["role"] == "user" and (r["_compressed_summary"] or cz.czy_streszczenie(tresc)):
                    widok = cz._bez_przekazania(tresc)
                    if widok is not None:
                        tresc = widok
                k = (r["role"], tresc, r["timestamp"], r["tool_call_id"], r["tool_calls"], r["tool_name"])
                jest = wybrane.get(k)
                if jest is None or (r["active"], r["id"]) > (jest["active"], jest["id"]):
                    wybrane[k] = r
            return [cz._jak_hermes(r) for r in wybrane.values()]

    monkeypatch.setattr(cz, "_hermes", lambda: atrapa_hermesa(wierne_wiersze))
    (tmp_path / "web").mkdir()
    baza = stan_hermesa.zbuduj(tmp_path / "web" / "state.db")
    c = cz.Czytnik(tmp_path, lambda: ["web"], tryb="hermes")
    try:
        stare = c.sesja("web", "s-stara")
        assert stare
        # W s-stara wiersz z timestamp=113.0 to nośnik streszczenia z żywą treścią "A teraz kolory?"
        zapis(baza, "INSERT INTO messages (session_id, role, content, timestamp, active, compacted) "
                    "VALUES ('s-stara', 'user', 'A teraz kolory?', 113.0, 1, 0)")
        po_dopisku = c.sesja("web", "s-stara")
        pelny = cz.czytaj_hermes(baza, "s-stara")
        assert po_dopisku == pelny
    finally:
        c.zamknij()
        cz.zamknij_pule()


def test_kontrprzyklad_nosnik_kompresji_listowy_bez_flagi_w_starej_sesji_hermes(tmp_path, monkeypatch):
    """W starej sesji bez indeksu listowy nośnik kompresji zapisany z prefiksem \\x00json: bez flagi
    _compressed_summary=1 musi być rozpoznany w _dopisz_nowe (pełny odczyt) i w _skroty_tozsamosci_wiersza
    (znacznik ts: w tozsamosci), żeby późniejsza kopia rozpakowanej treści użytkownika nie zdublowała pozycji."""
    def rozpakuj_liste(tresc):
        if not isinstance(tresc, list):
            return None
        for czesc in tresc:
            txt = czesc.get("text") if isinstance(czesc, dict) else None
            if isinstance(txt, str) and cz.KONIEC_STRESZCZENIA in txt:
                reszta = txt.split(cz.KONIEC_STRESZCZENIA, 1)[1].lstrip()
                return [{"type": "text", "text": reszta}] if reszta else None
            if isinstance(txt, str) and cz.GRANICA_SCALENIA in txt:
                przed = txt.split(cz.GRANICA_SCALENIA, 1)[0].strip()
                if przed.startswith(cz.NAGLOWEK_SCALENIA):
                    przed = przed[len(cz.NAGLOWEK_SCALENIA):].lstrip()
                return [{"type": "text", "text": przed}] if przed else None
        return None

    def wierne_listowe_wiersze(sciezka, sid):
        with cz._odczyt(sciezka) as conn:
            wybrane = {}
            for r in conn.execute(
                "SELECT * FROM messages WHERE session_id = ? AND (active = 1 OR compacted = 1) ORDER BY id ASC",
                (sid,),
            ):
                if (cz._meta(r["display_metadata"]) or {}).get("model_only"):
                    continue
                surowa = r["content"]
                dek = cz._dekoduj_tresc(surowa)
                tresc_klucz = surowa
                if r["role"] == "user" and (r["_compressed_summary"] or cz.czy_streszczenie(dek)):
                    widok = rozpakuj_liste(dek)
                    if widok is not None:
                        tresc_klucz = cz.PREFIKS_JSON + json.dumps(widok)
                k = (r["role"], tresc_klucz, r["timestamp"], r["tool_call_id"], r["tool_calls"], r["tool_name"])
                jest = wybrane.get(k)
                if jest is None or (r["active"], r["id"]) > (jest["active"], jest["id"]):
                    wybrane[k] = r
            return [cz._jak_hermes(r) for r in wybrane.values()]

    monkeypatch.setattr(cz, "_hermes", lambda: atrapa_hermesa(wierne_listowe_wiersze))
    (tmp_path / "web").mkdir()
    baza = stan_hermesa.zbuduj(tmp_path / "web" / "state.db")
    try:
        poz0, stan, r0 = cz.czytaj_przyrostowo(baza, "s-stara", None, hermes=True)
        assert r0 == "pelny" and poz0

        # 1. Dopisanie listowego nośnika z GRANICA_SCALENIA i _compressed_summary=0 -> musi być pełny odczyt
        nosnik_1 = cz.PREFIKS_JSON + json.dumps([
            {"type": "text", "text": f"{cz.NAGLOWEK_SCALENIA}\nPytanie MM\n{cz.GRANICA_SCALENIA}\n{stan_hermesa.STRESZCZENIE} 1"},
        ])
        zapis(baza, "INSERT INTO messages (session_id, role, content, timestamp, _compressed_summary, active, compacted) "
                    "VALUES ('s-stara', 'user', ?, 501.0, 0, 1, 0)", (nosnik_1,))
        poz1, stan, r1 = cz.czytaj_przyrostowo(baza, "s-stara", stan, hermes=True)
        assert r1 == "pelny" and poz1 == cz.czytaj_przyrostowo(baza, "s-stara", None, hermes=True)[0]

        # 2. Dopisanie rozpakowanej kopii z tym samym timestampem -> pełny odczyt, bez duplikatu
        kopia_1 = cz.PREFIKS_JSON + json.dumps([{"type": "text", "text": "Pytanie MM"}])
        zapis(baza, "INSERT INTO messages (session_id, role, content, timestamp, _compressed_summary, active, compacted) "
                    "VALUES ('s-stara', 'user', ?, 501.0, 0, 1, 0)", (kopia_1,))
        poz2, stan, r2 = cz.czytaj_przyrostowo(baza, "s-stara", stan, hermes=True)
        pelny2 = cz.czytaj_przyrostowo(baza, "s-stara", None, hermes=True)[0]
        assert r2 == "pelny" and poz2 == pelny2 and len(poz2) == len(poz1)

        # 3. Listowy nośnik z obrazem PRZED tekstem streszczenia (bez GRANICA_SCALENIA) i _compressed_summary=0
        nosnik_2 = cz.PREFIKS_JSON + json.dumps([
            {"type": "image_url", "image_url": {"url": "https://example.invalid/a.png"}},
            {"type": "text", "text": f"{stan_hermesa.STRESZCZENIE} 2\n{cz.KONIEC_STRESZCZENIA}\nPo obrazie"},
        ])
        assert cz.czy_streszczenie(cz._dekoduj_tresc(nosnik_2)) is True
        zapis(baza, "INSERT INTO messages (session_id, role, content, timestamp, _compressed_summary, active, compacted) "
                    "VALUES ('s-stara', 'user', ?, 502.0, 0, 1, 0)", (nosnik_2,))
        poz3, stan, r3 = cz.czytaj_przyrostowo(baza, "s-stara", stan, hermes=True)
        assert r3 == "pelny" and poz3 == cz.czytaj_przyrostowo(baza, "s-stara", None, hermes=True)[0]

        kopia_2 = cz.PREFIKS_JSON + json.dumps([{"type": "text", "text": "Po obrazie"}])
        zapis(baza, "INSERT INTO messages (session_id, role, content, timestamp, _compressed_summary, active, compacted) "
                    "VALUES ('s-stara', 'user', ?, 502.0, 0, 1, 0)", (kopia_2,))
        poz4, stan, r4 = cz.czytaj_przyrostowo(baza, "s-stara", stan, hermes=True)
        pelny4 = cz.czytaj_przyrostowo(baza, "s-stara", None, hermes=True)[0]
        assert r4 == "pelny" and poz4 == pelny4 and len(poz4) == len(poz3)
    finally:
        cz.zamknij_pule()


def test_kontrprzyklad_stan_innej_sesji_nie_jest_uzywany(tmp_path):
    """Przekazanie stanu z jednej sesji do drugiej w czytaj_przyrostowo nie może zwrócić 'bez_zmian'."""
    (tmp_path / "web").mkdir()
    baza = stan_hermesa.zbuduj(tmp_path / "web" / "state.db")
    zapis(baza, "INSERT INTO sessions (id, source, title, started_at, last_activity_at) "
                "VALUES ('s-pusta-2', 'api_server', 'Druga pusta', 95.0, 125.0)")
    try:
        _, stan1, rodzaj1 = cz.czytaj_przyrostowo(baza, "s-pusta")
        assert rodzaj1 == "pelny"
        _, _, rodzaj2 = cz.czytaj_przyrostowo(baza, "s-pusta-2", stan1)
        assert rodzaj2 == "pelny"
    finally:
        cz.zamknij_pule()


def _odbuduj_indeks(conn: sqlite3.Connection, sid: str) -> None:
    """Backfill jak SessionDB._ensure_display_order: ustawia display_identity i display_order."""
    pierwsze: dict[bytes, int] = {}
    for r in conn.execute(
        "SELECT id, role, content, timestamp, tool_call_id, tool_calls, tool_name "
        "FROM messages WHERE session_id = ? AND (active = 1 OR compacted = 1) ORDER BY id ASC",
        (sid,),
    ).fetchall():
        ident = stan_hermesa._tozsamosc(r[1], r[2], r[3], r[4], r[5], r[6])
        ord_ = pierwsze.setdefault(ident, r[0])
        conn.execute("UPDATE messages SET display_order = ?, display_identity = ? WHERE id = ?", (ord_, ident, r[0]))


def test_wlasnosc_losowe_mutacje_zgodne_z_pelnym_odczytem(tmp_path, monkeypatch):
    """Test własności (ustalone ziarno): kilkaset losowych operacji (dopisywanie, zmiana flag, podmiana treści
    także tej samej długości i po odbudowie indeksu, zmiana metadanych/myśli/narzędzi, kasowanie, kompresja)
    na sesjach z indeksem i bez indeksu; po każdym kroku czytaj_przyrostowo(stan) == pełny odczyt bez stanu."""
    monkeypatch.setattr(cz, "_hermes", atrapa_hermesa)
    (tmp_path / "web").mkdir()
    baza = stan_hermesa.zbuduj(tmp_path / "web" / "state.db")
    rng = random.Random(1312)
    stany: dict[tuple[str, bool], dict | None] = {}
    poprzednie: dict[tuple[str, bool], list[dict] | None] = {}
    liczniki: dict[str, int] = {}
    ts_seq = 500.0

    def wstaw_wiersz(conn: sqlite3.Connection, sid: str, z_indeksem: bool) -> None:
        nonlocal ts_seq
        ts_seq += 1.0
        typ = rng.choice(("user", "assistant", "assistant_tool", "tool", "model_only", "cofniety", "streszczenie", "kopia"))
        if typ == "kopia":
            stary_w = conn.execute(
                "SELECT role, content, timestamp, tool_call_id, tool_calls, tool_name, display_identity "
                "FROM messages WHERE session_id = ? AND (active = 1 OR compacted = 1) ORDER BY id DESC LIMIT 1",
                (sid,),
            ).fetchone()
            if stary_w is not None:
                conn.execute(
                    "INSERT INTO messages (session_id, role, content, timestamp, tool_call_id, tool_calls, tool_name, "
                    "active, compacted, display_identity) VALUES (?, ?, ?, ?, ?, ?, ?, 1, 0, ?)",
                    (sid, *stary_w[:6], stary_w[6] if z_indeksem else None),
                )
                return
            typ = "user"
        rola = "assistant" if typ in ("assistant", "assistant_tool", "cofniety") else ("tool" if typ == "tool" else "user")
        tresc = f"tekst-{rng.randint(100, 999)}"
        if typ == "streszczenie":
            tresc = f"{stan_hermesa.STRESZCZENIE} nr {rng.randint(1, 99)}"
        tc = json.dumps(stan_hermesa.WYWOLANIE) if typ == "assistant_tool" else None
        tcid = "call_1" if typ == "tool" else None
        tname = "terminal" if typ == "tool" else None
        mysl = f"mysl-{rng.randint(10, 99)}" if typ == "assistant_tool" and rng.random() < 0.5 else None
        meta = json.dumps({"model_only": True}) if typ == "model_only" else None
        kind = "steer" if typ == "user" and rng.random() < 0.2 else None
        aktywny = 0 if typ == "cofniety" else 1
        sum_flag = 1 if typ == "streszczenie" else 0
        ident = stan_hermesa._tozsamosc(rola, tresc, ts_seq, tcid, tc, tname) if z_indeksem else None
        conn.execute(
            "INSERT INTO messages (session_id, role, content, tool_call_id, tool_calls, tool_name, timestamp, "
            "reasoning, _compressed_summary, active, compacted, display_kind, display_metadata, display_identity) "
            "VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, ?, ?, ?)",
            (sid, rola, tresc, tcid, tc, tname, ts_seq, mysl, sum_flag, aktywny, kind, meta, ident),
        )

    try:
        for sid in ("s-indeks", "s-stara"):
            for hermes in (False, True):
                poz, stan, rodzaj = cz.czytaj_przyrostowo(baza, sid, None, hermes=hermes)
                assert rodzaj == "pelny"
                stany[(sid, hermes)] = stan
                poprzednie[(sid, hermes)] = poz

        for krok in range(300):
            sid = "s-indeks" if krok % 2 == 0 else "s-stara"
            z_indeksem = sid == "s-indeks"
            akcja = rng.choices(
                ("dopisz", "flaga", "tresc", "meta", "skasuj", "kompresja", "backfill", "bez_zmian"),
                weights=(32, 14, 16, 12, 8, 6, 4, 8),
            )[0]
            conn = sqlite3.connect(baza)
            with conn:
                wiersze = conn.execute(
                    "SELECT id, role, content, timestamp, tool_call_id, tool_calls, tool_name, active, compacted "
                    "FROM messages WHERE session_id = ? ORDER BY id ASC",
                    (sid,),
                ).fetchall()
                if akcja == "dopisz" or not wiersze:
                    for _ in range(rng.choice((1, 1, 2))):
                        wstaw_wiersz(conn, sid, z_indeksem)
                elif akcja == "flaga":
                    w = rng.choice(wiersze)
                    conn.execute(
                        "UPDATE messages SET active = ?, compacted = ?, _compressed_summary = ? WHERE id = ?",
                        (rng.choice((0, 1)), rng.choice((0, 1)), rng.choice((0, 1)), w[0]),
                    )
                elif akcja == "tresc":
                    w = rng.choice(wiersze)
                    stara = w[2] or ""
                    wariant = rng.choice(("ta_sama_dlugosc", "inna", "null", "pusty", "znak30"))
                    if wariant == "ta_sama_dlugosc" and stara:
                        nowa = ("X" if stara[0] != "X" else "Y") + stara[1:]
                    elif wariant == "null":
                        nowa = None
                    elif wariant == "pusty":
                        nowa = ""
                    elif wariant == "znak30":
                        nowa = f"a\x1eb-{rng.randint(1, 99)}"
                    else:
                        nowa = f"zmiana-{krok}"
                    conn.execute("UPDATE messages SET content = ? WHERE id = ?", (nowa, w[0]))
                    if z_indeksem and rng.random() < 0.6:
                        _odbuduj_indeks(conn, sid)
                elif akcja == "meta":
                    w = rng.choice(wiersze)
                    pole = rng.choice(("display_metadata", "display_kind", "reasoning", "tool_name", "display_order"))
                    if pole == "display_metadata":
                        val = rng.choice((None, json.dumps({"reactions": [f"r{krok}"]}), json.dumps({"model_only": True})))
                        conn.execute("UPDATE messages SET display_metadata = ? WHERE id = ?", (val, w[0]))
                    elif pole == "display_kind":
                        conn.execute("UPDATE messages SET display_kind = ? WHERE id = ?",
                                     (rng.choice((None, "steer", "failed_turn")), w[0]))
                    elif pole == "reasoning":
                        conn.execute("UPDATE messages SET reasoning = ? WHERE id = ?",
                                     (rng.choice((None, f"nowa-mysl-{krok}")), w[0]))
                    elif pole == "tool_name":
                        conn.execute("UPDATE messages SET tool_name = ? WHERE id = ?",
                                     (rng.choice((None, "terminal", "read_file")), w[0]))
                    elif len(wiersze) >= 2:
                        idx = rng.randint(0, len(wiersze) - 2)
                        a, b = wiersze[idx], wiersze[idx + 1]
                        oa = conn.execute("SELECT display_order FROM messages WHERE id = ?", (a[0],)).fetchone()[0]
                        ob = conn.execute("SELECT display_order FROM messages WHERE id = ?", (b[0],)).fetchone()[0]
                        conn.execute("UPDATE messages SET display_order = ? WHERE id = ?", (ob, a[0]))
                        conn.execute("UPDATE messages SET display_order = ? WHERE id = ?", (oa, b[0]))
                elif akcja == "skasuj":
                    w = rng.choice(wiersze)
                    conn.execute("DELETE FROM messages WHERE id = ?", (w[0],))
                elif akcja == "kompresja":
                    aktywne = [w for w in wiersze if w[7] == 1]
                    ogon = aktywne[-2:] if len(aktywne) >= 2 else aktywne
                    ogon_ids = [w[0] for w in ogon]
                    if ogon_ids:
                        ph = ",".join("?" * len(ogon_ids))
                        conn.execute(f"UPDATE messages SET active = 0, compacted = 0 WHERE id IN ({ph})", ogon_ids)
                        conn.execute(f"UPDATE messages SET active = 0, compacted = 1 "
                                     f"WHERE session_id = ? AND active = 1 AND id NOT IN ({ph})", (sid, *ogon_ids))
                    else:
                        conn.execute("UPDATE messages SET active = 0, compacted = 1 WHERE session_id = ? AND active = 1", (sid,))
                    ts_seq += 1.0
                    sum_tresc = f"{stan_hermesa.STRESZCZENIE} k{krok}"
                    ident_s = stan_hermesa._tozsamosc("user", sum_tresc, ts_seq, None, None, None) if z_indeksem else None
                    conn.execute(
                        "INSERT INTO messages (session_id, role, content, timestamp, _compressed_summary, "
                        "active, compacted, display_identity) VALUES (?, 'user', ?, ?, 1, 1, 0, ?)",
                        (sid, sum_tresc, ts_seq, ident_s),
                    )
                    for ow in ogon:
                        ident_o = stan_hermesa._tozsamosc(ow[1], ow[2], ow[3], ow[4], ow[5], ow[6]) if z_indeksem else None
                        conn.execute(
                            "INSERT INTO messages (session_id, role, content, timestamp, tool_call_id, tool_calls, "
                            "tool_name, active, compacted, display_identity) VALUES (?, ?, ?, ?, ?, ?, ?, 1, 0, ?)",
                            (sid, ow[1], ow[2], ow[3], ow[4], ow[5], ow[6], ident_o),
                        )
                elif akcja == "backfill":
                    _odbuduj_indeks(conn, sid)
            conn.close()

            for hermes in (False, True):
                klucz = (sid, hermes)
                poz, stan, rodzaj = cz.czytaj_przyrostowo(baza, sid, stany[klucz], hermes=hermes)
                pelny, _, _ = cz.czytaj_przyrostowo(baza, sid, None, hermes=hermes)
                assert poz == pelny, f"krok={krok} sid={sid} hermes={hermes} akcja={akcja} rodzaj={rodzaj}"
                if rodzaj == "bez_zmian":
                    assert poz is poprzednie[klucz]
                elif rodzaj == "przyrost":
                    assert all(a is b for a, b in zip(poprzednie[klucz], poz))
                stany[klucz] = stan
                poprzednie[klucz] = poz
                liczniki[rodzaj] = liczniki.get(rodzaj, 0) + 1

        assert {"pelny", "przyrost", "bez_zmian"} <= set(liczniki), liczniki
    finally:
        cz.zamknij_pule()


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
        "name": "terminal", "arguments": json.dumps({"command": f"echo {cid}"})}}])


def test_scalanie_liczy_tylko_ogon():
    wolania = []

    def etykieta(nazwa, args):
        wolania.append(args["command"])
        return {}

    def os_(db, czytnik):
        wynik = sc.os_watku(db, czytnik, WID, budzenia=bz, plik=None, utajnij=str, etykieta=etykieta)
        return json.dumps(wynik, ensure_ascii=False)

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

    assert liczone()[1] == ["echo c1"]                     # pierwszy raz: całość
    assert liczone()[1] == []                              # nic się nie zmieniło: z pamięci
    czyt.dopisz(wiersz(5, "user", "dalej"), kroki(6, "c2"))
    wynik, jak = liczone()
    assert jak == ["echo c2"] and "dalej" in wynik         # sam ogon, grupa kroków zostaje otwarta
    czyt.dopisz(wiersz(7, "tool", "y.txt", tool_call_id="c2"), wiersz(8, "assistant", "Koniec."))
    wynik, jak = liczone()
    assert jak == ["echo c2"] and '"podglad": "y.txt"' in wynik and "Koniec." in wynik
    czyt.dopisz(kroki(9, "c3", "Zamknięte."), wiersz(10, "tool", "Error: późny wynik", tool_call_id="c1"))
    wynik, jak = liczone()
    assert jak == ["echo c3", "echo c1", "echo c2", "echo c3"]  # późny wynik: po próbie ogona przelicz całość
    assert "Error: późny wynik" in wynik
    czyt.wiersze = [wiersz(1, "user", "zrób"), *czyt.wiersze[1:]]
    assert liczone()[1] == ["echo c1", "echo c2", "echo c3"]
    czyt.dopisz(wiersz(11, "assistant", "I jeszcze to."))
    wynik, jak = liczone()
    assert jak == [] and "I jeszcze to." in wynik           # nowy tekst, bez powtórki zamkniętych kroków


def test_hermes_108_powtorzony_message_uid_i_absorbed_wymuszaja_pelny_odczyt(tmp_path, monkeypatch):
    """W Hermesie 1.0.8 projekcja DISPLAY scala kopie o tym samym `message_uid` i pochłonięte wiersze
    (`absorbed_message_uids`); dopisanie wiersza z istniejącym `message_uid`, niepustym `absorbed_message_uids`
    albo zmiana tych kolumn w miejscu musi wymusić pełny odczyt przez `open_persistence_reader`."""
    wywolania = [0]
    monkeypatch.setattr(
        cz, "_hermes",
        lambda: atrapa_hermesa(po_odczycie=lambda _sid: wywolania.__setitem__(0, wywolania[0] + 1)),
    )
    (tmp_path / "web").mkdir()
    baza = stan_hermesa.zbuduj(tmp_path / "web" / "state.db")
    try:
        poz0, stan, r0 = cz.czytaj_przyrostowo(baza, "s-indeks", None, hermes=True)
        assert r0 == "pelny" and wywolania[0] == 1 and "uid-05" in stan["uids"]

        # 1. Czysty dopisek z nowym message_uid -> przyrost bez pełnego read_transcript
        wywolania[0] = 0
        zapis(baza, "INSERT INTO messages (session_id, role, content, timestamp, active, compacted, "
                    "display_identity, message_uid) VALUES ('s-indeks', 'assistant', 'świeży wpis', 200.0, 1, 0, "
                    "X'aa01', 'uid-nowy-1')")
        poz1, stan, r1 = cz.czytaj_przyrostowo(baza, "s-indeks", stan, hermes=True)
        assert r1 == "przyrost" and wywolania[0] == 0 and len(poz1) == len(poz0) + 1
        assert "uid-nowy-1" in stan["uids"]

        # 2. Dopisek z powtórzonym message_uid (nawet z nowym display_order > max_order) -> pełny odczyt
        wywolania[0] = 0
        zapis(baza, "INSERT INTO messages (session_id, role, content, timestamp, active, compacted, "
                    "display_identity, message_uid) VALUES ('s-indeks', 'assistant', 'kopia uid', 201.0, 1, 0, "
                    "X'aa02', 'uid-nowy-1')")
        poz2, stan, r2 = cz.czytaj_przyrostowo(baza, "s-indeks", stan, hermes=True)
        assert r2 == "pelny" and wywolania[0] == 1 and poz2

        # 3. Dopisek z niepustym absorbed_message_uids -> pełny odczyt
        wywolania[0] = 0
        zapis(baza, "INSERT INTO messages (session_id, role, content, timestamp, active, compacted, "
                    "display_identity, message_uid, absorbed_message_uids) "
                    "VALUES ('s-indeks', 'user', 'scalony', 202.0, 1, 0, X'aa03', 'uid-nowy-2', '[\"uid-01\"]')")
        poz3, stan, r3 = cz.czytaj_przyrostowo(baza, "s-indeks", stan, hermes=True)
        assert r3 == "pelny" and wywolania[0] == 1 and poz3

        # 4. Zmiana message_uid w miejscu -> wykryta przez _ODCISK_DODATKI, pełny odczyt
        wywolania[0] = 0
        zapis(baza, "UPDATE messages SET message_uid = 'uid-zmieniony' WHERE session_id = 's-indeks' "
                    "AND message_uid = 'uid-nowy-2'")
        poz4, stan, r4 = cz.czytaj_przyrostowo(baza, "s-indeks", stan, hermes=True)
        assert r4 == "pelny" and wywolania[0] == 1 and poz4
    finally:
        cz.zamknij_pule()
