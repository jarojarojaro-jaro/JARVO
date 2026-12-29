"""Obserwator plików silnika (hq/plugin/obserwator.py) na atrapie bramy: rodowód po kompresji z rotacją (sesja
potomna = nowy `sesja_tip` i notka), ponowne przypięcie sesji z `przypieta = 0`, dobowe sprzątanie odpina sesje
wątków usuniętych na stałe, nowy wiersz spoza aplikacji = podpowiedź osi i nieprzeczytane."""
from __future__ import annotations

import asyncio
import time

import pytest

pytest.importorskip("fastapi")
pytest.importorskip("httpx")

import test_silnik_rozmow as T  # noqa: E402

P, czekaj = T.P, T.czekaj


@pytest.fixture
def swiat(tmp_path):
    s = T.Swiat(tmp_path)
    yield s
    s.zamknij()


def na_silniku(swiat, fn):
    async def _f():
        return fn()
    return asyncio.run_coroutine_threadsafe(_f(), swiat.sil.loop).result(10)


def _gotowy_watek(swiat, tekst="@teste2ea pierwsza"):
    out = swiat.nowy(tekst)
    wid, pid = out["watek"]["id"], out["przebiegi"][0]["id"]
    swiat.do_stanu(pid, "gotowe")
    return wid, swiat.p(pid)["sesja_id"]


def test_rodowod_po_kompresji(swiat):
    wid, sid = _gotowy_watek(swiat)
    dziecko = sid + "_k1"
    swiat.brama._zapisz("test-e2e-a", "UPDATE sessions SET end_reason = 'compression', ended_at = ? WHERE id = ?",
                        (time.time(), sid))
    swiat.brama._zapisz("test-e2e-a", "INSERT INTO sessions (id, source, parent_session_id, started_at) "
                        "VALUES (?, 'api_server', ?, ?)", (dziecko, sid, time.time()))
    czekaj(lambda: (swiat.sil.db.czlonek(wid, "test-e2e-a") or {}).get("sesja_tip") == dziecko, 10, "sesja_tip")
    rodowod = [s["sesja_id"] for s in swiat.sil.db.sesje_watku(wid, agent="test-e2e-a")]
    assert rodowod == [sid, dziecko]
    # wpis o kompresji obserwator zapisuje osobno, tuż po zmianie sesji_tip (Windows 10.12: asercja była szybsza)
    czekaj(lambda: any((w.get("dane") or {}).get("typ") == "kompresja" for w in swiat.sil.db.wpisy(wid)), 10, "wpis kompresji")
    # następna wiadomość idzie już do sesji potomnej
    q = swiat.wyslij(wid, "@teste2ea dalej").json()["przebiegi"][0]["id"]
    assert swiat.do_stanu(q, "gotowe")["sesja_id"] == dziecko


def test_ponowne_przypiecie_sesji(swiat):
    wid, sid = _gotowy_watek(swiat)
    assert swiat.brama.sesja("test-e2e-a", sid)["pinned"] == 1
    swiat.brama._zapisz("test-e2e-a", "UPDATE sessions SET pinned = 0 WHERE id = ?", (sid,))
    na_silniku(swiat, lambda: swiat.sil.db.ustaw_przypieta("test-e2e-a", sid, False))
    obs = swiat.sil.obserwator
    na_silniku(swiat, lambda: setattr(obs, "_przypinanie_at", 0.0))
    czekaj(lambda: swiat.brama.sesja("test-e2e-a", sid)["pinned"] == 1, 10, "ponownie przypięta w Hermesie")
    czekaj(lambda: not swiat.sil.db.sesje_czlonkow(nieprzypiete=True), 5, "przypieta = 1 w rozmowy.db")


def test_sprzatanie_odpina_sesje_usunietych_watkow(swiat):
    wid, sid = _gotowy_watek(swiat)
    assert swiat.k.delete(f"{P}/rozmowy/{wid}").status_code == 204            # do kosza

    def postarz():
        with swiat.sil.db._tx() as c:
            c.execute("UPDATE watki SET usuniety_at = ? WHERE id = ?", (time.time() - 31 * 86400, wid))
        swiat.sil.db.ustaw_meta("sprzatanie_at", "0")
        swiat.sil.obserwator._przypinanie_at = 0.0

    na_silniku(swiat, postarz)
    czekaj(lambda: swiat.brama.sesja("test-e2e-a", sid)["pinned"] == 0, 10, "odpięta w Hermesie")
    assert swiat.sil.db.watek(wid) is None
    # silnik odpina sesję w Hermesie i zaraz potem zapisuje to w rozmowy.db: drugi zapis chwilę po pierwszym
    czekaj(lambda: not any(s["przypieta"] for s in swiat.sil.db.sesje_czlonkow("test-e2e-a") if s["sesja_id"] == sid),
           5, "przypieta = 0 w rozmowy.db")
    nagrobki = [s for s in swiat.sil.db.sesje_czlonkow("test-e2e-a") if s["sesja_id"] == sid]
    assert nagrobki and nagrobki[0]["watek_id"] is None and not nagrobki[0]["przypieta"]
    assert swiat.sil.db.usun_nagrobki("test-e2e-a") == 1
    assert not swiat.sil.db.sesje_czlonkow("test-e2e-a")


def test_obcy_wiersz_daje_podpowiedz_i_nieprzeczytane(swiat):
    """Tura z Telegrama z dwudziestoma krokami narzędzi w kilku cyklach obserwatora: oś na żywo po każdym, licznik
    nieprzeczytanych +1 dopiero za odpowiedź (uwaga właściciela 18.11: „kropka z numerkiem 20, a przyszła jedna”)."""
    wid, sid = _gotowy_watek(swiat)
    ostatni = swiat.brama.wiersze("test-e2e-a", sid)[-1]["id"]          # nasza tura już przeczytana przez obserwator
    czekaj(lambda: int((swiat.sil.db.czlonek(wid, "test-e2e-a") or {}).get("odczyt_id") or 0) >= ostatni, 5, "nasza")
    przed = swiat.sil.db.watek(wid)["nieprzeczytane"]
    swiat.brama._wiersz("test-e2e-a", sid, "user", "pytanie z telegramu")
    czekaj(lambda: any(d["watek_id"] == wid for _t, d in swiat.ramki("watek.os")), 5, "watek.os")
    for k in range(20):
        tc = '[{"id": "c%d", "type": "function", "function": {"name": "terminal", "arguments": "{}"}}]' % k
        swiat.brama._wiersz("test-e2e-a", sid, "assistant", "Sprawdzam…" if k % 5 == 0 else "", tool_calls=tc)
        swiat.brama._wiersz("test-e2e-a", sid, "tool", "wynik", tool_call_id=f"c{k}")
        time.sleep(0.15)
    odczyt = swiat.brama.wiersze("test-e2e-a", sid)[-1]["id"]
    czekaj(lambda: int((swiat.sil.db.czlonek(wid, "test-e2e-a") or {}).get("odczyt_id") or 0) >= odczyt, 5, "kroki")
    assert swiat.sil.db.watek(wid)["nieprzeczytane"] == przed
    swiat.brama._wiersz("test-e2e-a", sid, "assistant", "odpowiedź po krokach")
    czekaj(lambda: swiat.sil.db.watek(wid)["nieprzeczytane"] == przed + 1, 5, "nieprzeczytane")
    time.sleep(1.5)
    assert swiat.sil.db.watek(wid)["nieprzeczytane"] == przed + 1


def _lekki_obserwator(tmp_path):
    """Obserwator z prawdziwym `Rozmowy` i `Czytnik` w tmp_path, bez uruchamiania wątku silnika ani HTTP."""
    from types import SimpleNamespace
    import stan_hermesa
    from conftest import load_script

    roz_mod = load_script("hq/plugin/rozmowy.py", "jarvo_test_obs_spocz_rozmowy")
    cz_mod = load_script("hq/plugin/czytnik.py", "jarvo_test_obs_spocz_czytnik")
    obs_mod = load_script("hq/plugin/obserwator.py", "jarvo_test_obs_spocz_obserwator")

    db = roz_mod.Rozmowy(tmp_path / "rozmowy.db")
    db.migruj()
    w = db.utworz_watek(tytul="Test")
    db.ustaw_sesje(w["id"], "jarvo", "s-pusta")
    db.ustaw_sesje(w["id"], "jarvo-web", "s-pusta")

    profile = tmp_path / "profiles"
    for p in ("jarvo", "jarvo-web", "jarvo-ads", "jarvo-lowca"):
        (profile / p).mkdir(parents=True, exist_ok=True)
        stan_hermesa.zbuduj(profile / p / "state.db")

    agenci_lista = ["jarvo", "jarvo-web", "jarvo-ads", "jarvo-lowca"]
    czyt = cz_mod.Czytnik(profile, lambda: list(agenci_lista), tryb="zapasowy")
    zegar = [1000.0]
    rejestr = SimpleNamespace(zmiana_stanu=lambda _a: None, aktywne_liczba=lambda: 0)
    hub = SimpleNamespace(nadaj=lambda *a, **k: None, subskrybowane_watki=lambda: set())
    agenci = SimpleNamespace(nazwy=lambda: list(agenci_lista), nazwy_wyswietlane=lambda: {a: a for a in agenci_lista})
    prace = SimpleNamespace(
        karty_w_toku=lambda _p: [],
        praca=lambda aktywne, karty, dzierzawy, nazwy=None, teraz=0: {"aktywne": 0, "opis": []},
        zapisz=lambda _p, _d: None,
    )
    obs = obs_mod.Obserwator(
        db=db, czytnik=czyt, rejestr=rejestr, hub=hub, agenci=agenci,
        home=tmp_path, jarvo_dir=tmp_path / "jarvo", prace=prace, zegar=lambda: zegar[0],
    )
    obs._przypinanie_at = zegar[0]
    return SimpleNamespace(obs=obs, db=db, czyt=czyt, cz_mod=cz_mod, watek_id=w["id"], zegar=zegar, profile=profile)


@pytest.fixture
def lekka(tmp_path):
    from conftest import load_script

    m = load_script("hq/plugin/przebiegi.py", "jarvo_test_obserwator_przebiegi")
    s = _lekki_obserwator(tmp_path)
    try:
        s.db.ustaw_sesje(s.watek_id, "jarvo-lekki", "s-lekka")
        s.obs.hub.kursor = lambda: 0
        s.obs.rejestr = m.Rejestr(s.db, None, s.obs.hub, czytnik=s.czyt, agenci=s.obs.agenci,
                                  kontekst=None, scalanie=None, cialo=None, cialo_sha=None, blad_bramy=RuntimeError,
                                  wybierz_tryb=lambda *_: {"tryb": "lekki"})
        yield s
    finally:
        s.db.zamknij()
        s.czyt.zamknij()
        s.cz_mod.zamknij_pule()


@pytest.mark.parametrize("nasza, obca", [("Moje pytanie", "Obce pytanie"), ("My question", "External question")])
def test_lekka_tura_liczy_tylko_obca_odpowiedz(lekka, nasza, obca, monkeypatch):
    import hashlib

    s = lekka
    p = s.obs.rejestr.zlec(watek_id=s.watek_id, wpis_id=None, lancuch_id="l1", agent="jarvo", prosba=nasza, po_zapisie=[])
    s.db.zmien_przebieg(p["id"], payload={"tryb": "lekki", "prosba": nasza},
                        payload_sha=hashlib.sha256(nasza.encode()).hexdigest())
    monkeypatch.setattr(s.czyt, "wiadomosci_po", lambda *_: [("assistant", "OK")])
    przed = s.db.watek(s.watek_id)["nieprzeczytane"]
    for nr, tekst in enumerate((nasza, obca), 1):
        monkeypatch.setattr(s.czyt, "ostatni_uzytkownika", lambda *_: (tekst, ""))
        asyncio.run(s.obs._czlonek("jarvo-lekki", s.watek_id, "rozmowa", ["s-lekka"],
                                   {"max_id": nr, "skompaktowane": 0}))
        assert s.db.watek(s.watek_id)["nieprzeczytane"] == przed + nr - 1


@pytest.mark.parametrize("zajety, sesja, stan", [("jarvo-lekki", "s-lekka", "kolejka"),
                                                ("jarvo", "s-pusta", "wysylanie")])
def test_lekka_kolejka_czeka_tylko_na_swoja_dzierzawe(lekka, zajety, sesja, stan, monkeypatch):
    s = lekka
    rej = s.obs.rejestr
    p = rej.zlec(watek_id=s.watek_id, wpis_id=None, lancuch_id="l1", agent="jarvo", prosba="Hello", po_zapisie=[])
    monkeypatch.setattr(s.czyt, "dzierzawa", lambda profil, ids, teraz: profil == zajety and sesja in ids)
    monkeypatch.setattr(rej, "_zadanie", lambda coro: coro.close())  # granica wysyłki do bramy
    asyncio.run(rej._runda())
    q = s.db.przebieg(p["id"])
    assert q["stan"] == stan
    if stan == "kolejka":
        assert q["powod"] == "tura"


def test_obserwator_w_spoczynku_nie_pyta_sesje_czlonkow_ani_resolve(tmp_path, monkeypatch):
    """N cykli `Obserwator.cykl()` bez zmian: zero wywołań `Path.resolve()` w `czytnik.state_db()` i zero
    zapytań `SELECT ... FROM sesje` z `sesje_czlonkow` (także przy odświeżaniu dzierżaw w `_praca_floty`)."""
    from pathlib import Path

    s = _lekki_obserwator(tmp_path)
    try:
        asyncio.run(s.obs.cykl())

        licznik = {"select_sesje": 0, "sesje_czlonkow": 0, "resolve": 0}
        s.db._conn.set_trace_callback(
            lambda sql: licznik.__setitem__("select_sesje", licznik["select_sesje"] + 1)
            if "FROM sesje" in sql else None
        )
        oryg_sesje = s.db.sesje_czlonkow
        oryg_resolve = Path.resolve

        monkeypatch.setattr(
            s.db, "sesje_czlonkow",
            lambda *a, **k: (licznik.__setitem__("sesje_czlonkow", licznik["sesje_czlonkow"] + 1), oryg_sesje(*a, **k))[1],
        )
        monkeypatch.setattr(
            Path, "resolve",
            lambda self_p, *a, **k: (licznik.__setitem__("resolve", licznik["resolve"] + 1), oryg_resolve(self_p, *a, **k))[1],
        )

        async def piec_cykli():
            for i in range(1, 6):
                s.zegar[0] = 1000.0 + i * 10.0                  # przekracza DZIERZAWY_S = 10 s w każdym cyklu
                await s.obs.cykl()

        asyncio.run(piec_cykli())
        assert licznik == {"select_sesje": 0, "sesje_czlonkow": 0, "resolve": 0}
    finally:
        s.db._conn.set_trace_callback(None)
        s.db.zamknij()
        s.czyt.zamknij()
        s.cz_mod.zamknij_pule()


def test_obserwator_odswieza_sesje_czlonkow_po_zmianie_rozmowy_db(tmp_path):
    """Zmiana w `rozmowy.db` (przez `Rozmowy._tx` oraz z osobnego połączenia SQLite) natychmiast odświeża
    `sesje_czlonkow` w kolejnym cyklu obserwatora."""
    import sqlite3

    s = _lekki_obserwator(tmp_path)
    try:
        asyncio.run(s.obs.cykl())
        asyncio.run(s.obs.cykl())
        assert set(s.obs._syg_profili) == {"jarvo", "jarvo-web"}

        # 1. Zapis przez ten sam obiekt Rozmowy (_tx)
        s.db.ustaw_sesje(s.watek_id, "jarvo-ads", "s-pusta")
        s.zegar[0] = 1010.0
        asyncio.run(s.obs.cykl())
        assert "jarvo-ads" in s.obs._syg_profili

        # 2. Zapis z osobnego połączenia SQLite (wykrywany przez PRAGMA data_version)
        obce = sqlite3.connect(s.db.sciezka)
        obce.execute("INSERT INTO czlonkowie (watek_id, agent, rola, sesja_id, dodany_at) "
                     "VALUES (?, 'jarvo-lowca', 'rozmowa', 's-pusta', ?)", (s.watek_id, 1020.0))
        obce.execute("INSERT INTO sesje (agent, sesja_id, watek_id, rola, powod, dodana_at) "
                     "VALUES ('jarvo-lowca', 's-pusta', ?, 'rozmowa', 'start', ?)", (s.watek_id, 1020.0))
        obce.commit()
        obce.close()
        s.zegar[0] = 1020.0
        asyncio.run(s.obs.cykl())
        assert "jarvo-lowca" in s.obs._syg_profili
    finally:
        s.db.zamknij()
        s.czyt.zamknij()
        s.cz_mod.zamknij_pule()
