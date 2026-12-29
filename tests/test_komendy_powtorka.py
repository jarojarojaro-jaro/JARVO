"""Komendy rozmowy po zerwanym połączeniu, powtórce i restarcie panelu (hq/plugin/komendy.py):
prawdziwe trasy, silnik i skrzynka sesji omp z atrapą programu (tests/test_centrum_silnik.py)."""
from __future__ import annotations

import asyncio
import json
import secrets
import threading
import time
from types import SimpleNamespace

import pytest

pytest.importorskip("fastapi")
httpx = pytest.importorskip("httpx")
pytest.importorskip("fcntl")

from fastapi import APIRouter, FastAPI  # noqa: E402
from fastapi.testclient import TestClient  # noqa: E402

from test_centrum_silnik import M, P, Centrum, czekaj, trasy  # noqa: E402

K = M.komendy


@pytest.fixture
def c(tmp_path, monkeypatch):
    swiat = Centrum(tmp_path, monkeypatch)
    plik = swiat.jarvo / "konfig" / "sesje.json"
    sesje = json.loads(plik.read_text(encoding="utf-8"))
    swiat.ile = tmp_path / "ile"
    sesje["op"]["panel"]["komendy"] = {"licz": {"opis": "liczy", "polecenie": [
        "sh", "-c", f"echo x >> '{swiat.ile}'; sleep 0.7; echo policzone"]}}
    plik.write_text(json.dumps(sesje), encoding="utf-8")
    czekaj(lambda: "licz" in swiat.sil.rejestr.omp.wpisy(swiat.home)["op"].komendy_wpisu)
    yield swiat
    swiat.zamknij()


def _panel(c, **kw):
    """Proces panelu: własny Wykonawca i trasy na tym samym silniku i bazie."""
    wyk = K.Wykonawca(m=M, rejestr=lambda: [], lista_omp=kw.pop("lista_omp", lambda env=None: []), czekaj_s=kw.pop("czekaj_s", 0.2),
                      odstep_s=0.05, **kw)
    app = FastAPI()
    router = APIRouter(route_class=M.ochrona.Trasa)
    K.dolacz(router, m=M, trasy=trasy, silnik=lambda: c.sil, agenci=c.agenci, hub=c.hub, log=c.logi.append, wykonawca=wyk)
    app.include_router(router, prefix=P)
    return SimpleNamespace(wyk=wyk, app=app, k=TestClient(app, headers={"X-Jarvo-Request": "1"}))


def _wpisy(c, wid):
    return [w for w in c.sil.db.wpisy(wid) if (w.get("dane") or {}).get("typ") == "komenda"]


def test_po_zerwaniu_polaczenia_komenda_konczy_sie_i_idzie_raz(c):
    """313/137: karta traci połączenie w środku komendy; komenda pracuje dalej, a to samo żądanie (także dwa naraz) dostaje
    jej wynik. Jedno wykonanie i jeden wpis w rozmowie."""
    p, wid = _panel(c), c.wid("s:op")
    cialo = {"tekst": "/licz", "watek": wid, "klucz": secrets.token_hex(6)}

    async def scenariusz():
        async with httpx.AsyncClient(transport=httpx.ASGITransport(app=p.app), base_url="http://t",
                                     headers={"X-Jarvo-Request": "1"}, timeout=20) as k:
            zerwane = asyncio.create_task(k.post(f"{P}/komendy", json=cialo))
            while not c.ile.exists():
                assert not zerwane.done()
                await asyncio.sleep(0.02)
            zerwane.cancel()
            return await asyncio.gather(*(k.post(f"{P}/komendy", json=cialo) for _ in range(2)))
    odp = asyncio.run(scenariusz())
    pozna = p.k.post(f"{P}/komendy", json=cialo)
    for r in (*odp, pozna):
        assert r.status_code == 200 and "policzone" in r.json()["wynik"]["wynik"], r.text
    assert c.ile.read_text() == "x\n" and len(_wpisy(c, wid)) == 1


def test_zerwane_compact_dostaje_wynik_w_tejsamej_pozycji(c, monkeypatch):
    c._stop.set()
    c._skrzynka.join(5)
    panel, wid = _panel(c), c.wid("s:op")
    cialo = {"tekst": "/compact", "watek": wid, "klucz": secrets.token_hex(6)}
    zapisane = threading.Event()
    komenda = M.omp_sesje.komenda

    def zapisz(*a):
        wynik = komenda(*a)
        zapisane.set()
        return wynik

    monkeypatch.setattr(M.omp_sesje, "komenda", zapisz)

    async def przerwij():
        async with httpx.AsyncClient(transport=httpx.ASGITransport(app=panel.app), base_url="http://t",
                                     headers={"X-Jarvo-Request": "1"}) as k:
            pierwsza = asyncio.create_task(k.post(f"{P}/komendy", json=cialo))
            assert await asyncio.to_thread(zapisane.wait, 5)
            pierwsza.cancel()
            await asyncio.gather(pierwsza, return_exceptions=True)
            return await k.post(f"{P}/komendy", json=cialo)

    w = asyncio.run(przerwij()).json()["wpis"]
    assert w["dane"]["trwa"]
    c._stop.clear()
    c._skrzynka = threading.Thread(target=c._petla_skrzynki, daemon=True)
    c._skrzynka.start()
    czekaj(lambda: not c.sil.db.wpis_po_kluczu(wid, cialo["klucz"])["dane"].get("trwa"))
    final = panel.k.post(f"{P}/komendy", json=cialo).json()["wpis"]
    assert final["id"] == w["id"] and final["dane"]["kompresja"]["po"] == 1200
    assert len(_wpisy(c, wid)) == 1
    rpc = [json.loads(x) for x in (c.atrapa_omp / "rpc.jsonl").read_text(encoding="utf-8").splitlines()]
    assert sum(x.get("type") == "compact" for x in rpc) == 1


def test_spozniona_powtorka_cichego_wyboru_nie_cofa_nowszego(c):
    """Wybór modelu nie zostawia wpisu, więc powtórkę rozpoznaje pamięć odpowiedzi: stary klik nie wraca po nowszym."""
    modele = [{"model": f"anthropic/{m}", "provider": "anthropic", "nazwa": m} for m in ("a", "b")]
    p, wid = _panel(c, lista_omp=lambda env=None: modele), c.wid("s:op")
    klucz = secrets.token_hex(6)

    def wybierz(m, kl):
        r = p.k.post(f"{P}/komendy", json={"tekst": f"/model anthropic/{m}", "watek": wid, "klucz": kl, "cicho": True})
        assert r.json()["wynik"]["ok"], r.text
    w = c.sil.rejestr.omp.wpisy(c.home)["op"]
    wybierz("a", klucz)
    wybierz("b", secrets.token_hex(6))
    wybierz("a", klucz)
    assert M.omp_sesje.model_skrzynki(w) == "anthropic/b" and not _wpisy(c, wid)


def test_compact_rozpoczety_przed_restartem_panelu_dostaje_wynik_raz(c, monkeypatch):
    """Panel zrestartowany w trakcie `/compact`: nowy proces dopisuje wynik do tego samego wpisu, bez drugiej kompresji.
    Komenda, której skrzynka już nie ma, mówi o przerwaniu zamiast kręcić się bez końca."""
    c._stop.set()
    c._skrzynka.join(5)                                     # skrzynka jeszcze nie wzięła komendy
    wid = c.wid("s:op")
    stary = _panel(c)

    async def zabity(*_a, **_k):
        return None
    monkeypatch.setattr(stary.wyk, "_dokoncz_omp", zabity)
    r = stary.k.post(f"{P}/komendy", json={"tekst": "/compact", "watek": wid, "klucz": secrets.token_hex(6)}).json()
    assert r["wynik"]["trwa"] is True
    c.sil.db.dodaj_wpis(wid, rodzaj="system", tekst="/compact", klucz="zgubiona1", dane={
        "typ": "komenda", "komenda": "compact", "polecenie": "/compact", "agent": "s:op", "ok": True, "trwa": True})
    nowy = _panel(c)
    c._stop.clear()
    c._skrzynka = threading.Thread(target=c._petla_skrzynki, daemon=True)
    c._skrzynka.start()
    # pierwszy odczyt bazy się nie udaje: rozmowa nie jest przez to uznana za sprawdzoną
    odczyt = c.sil.db.trwajace_komendy
    with monkeypatch.context() as mp:
        def blad(*_a, **_k):
            raise RuntimeError("baza zajęta")
        mp.setattr(c.sil.db, "trwajace_komendy", blad)
        try:
            assert nowy.k.get(f"{P}/rozmowy/{wid}/licznik").status_code >= 500
        except RuntimeError:
            pass
    assert c.sil.db.trwajace_komendy == odczyt
    for _ in range(2):                                      # drugie wejście nie dokańcza tych samych komend drugi raz
        assert nowy.k.get(f"{P}/rozmowy/{wid}/licznik").status_code == 200
    czekaj(lambda: not any(w["dane"].get("trwa") for w in _wpisy(c, wid)))
    assert sum("/compact" in x and "skończona" in x for x in c.logi) == 2 and not nowy.wyk._omp_trwa
    pierwszy, zgubiona = _wpisy(c, wid)
    assert pierwszy["id"] == r["wpis"]["id"] and pierwszy["dane"]["ok"] and pierwszy["dane"]["kompresja"]["przed"] == 5000
    assert not zgubiona["dane"]["ok"] and "restart" in zgubiona["dane"]["wynik"] and "restart" in zgubiona["dane"]["wynik_en"]
    rpc = [json.loads(x) for x in (c.atrapa_omp / "rpc.jsonl").read_text(encoding="utf-8").splitlines()]
    assert sum(x.get("type") == "compact" for x in rpc) == 1


def test_compact_po_restarcie_przed_licznikiem_nie_rusza_drugi_raz(c):
    c._stop.set()
    c._skrzynka.join(5)
    wid = c.wid("s:op")
    w = c.sil.rejestr.omp.wpisy(c.home)["op"]
    M.omp_sesje.komenda(w, "compact", "", "przedrestartem")
    c.sil.db.dodaj_wpis(wid, rodzaj="system", tekst="/compact", klucz="przedrestartem", dane={
        "typ": "komenda", "komenda": "compact", "polecenie": "/compact", "ok": True, "trwa": True})
    panel = _panel(c)
    r = panel.k.post(f"{P}/komendy", json={"tekst": "/compact", "watek": wid, "klucz": secrets.token_hex(6)})
    assert "już trwa" in r.json()["wynik"]["wynik"] and "already running" in r.json()["wynik"]["wynik_en"]
    assert [p.stem for p in M.omp_sesje.komendy_czekajace(w)] == ["przedrestartem"]
    c._stop.clear()
    c._skrzynka = threading.Thread(target=c._petla_skrzynki, daemon=True)
    c._skrzynka.start()
    czekaj(lambda: c.sil.db.wpis_po_kluczu(wid, "przedrestartem")["dane"].get("kompresja"))
    rpc = [json.loads(x) for x in (c.atrapa_omp / "rpc.jsonl").read_text(encoding="utf-8").splitlines()]
    assert sum(x.get("type") == "compact" for x in rpc) == 1


@pytest.mark.parametrize("awaria", ["odmowa", "urwany"])
def test_ponowienie_po_bledzie_odczytu_wyniku_po_restarcie(c, monkeypatch, awaria):
    wid = c.wid("s:op")
    w = c.sil.rejestr.omp.wpisy(c.home)["op"]
    w.katalogi()
    plik = w.komendy / "zrobione" / "odczyt1.json"
    M.omp_sesje.zapisz_atomowo(plik, {"stan": "gotowe", "wynik": "Zapisany wynik"})
    c.sil.db.dodaj_wpis(wid, rodzaj="system", tekst="/compact", klucz="odczyt1", dane={
        "typ": "komenda", "komenda": "compact", "polecenie": "/compact", "ok": True, "trwa": True})
    panel = _panel(c)
    czytaj = type(plik).read_text
    odmow = [True]

    def odczyt(p, *a, **kw):
        if p == plik and odmow:
            odmow.pop()
            if awaria == "odmowa":
                raise PermissionError()
            return '{"wynik":'
        return czytaj(p, *a, **kw)

    monkeypatch.setattr(type(plik), "read_text", odczyt)
    assert panel.k.get(f"{P}/rozmowy/{wid}/licznik").status_code == 200
    czekaj(lambda: not c.sil.db.wpis_po_kluczu(wid, "odczyt1")["dane"].get("trwa"))
    (wpis,) = _wpisy(c, wid)
    assert wpis["dane"]["ok"] and wpis["dane"]["wynik"] == "Zapisany wynik"


def test_komenda_po_restarcie_za_nowszymi_wpisami_nie_zostaje_na_trwa(c):
    wid, inny = c.wid("s:op"), c.wid("s:gpu")
    db = c.sil.db
    for w in (wid, inny):
        db.dodaj_wpis(w, rodzaj="system", tekst="/compact", klucz="czekajaca1", dane={
            "typ": "komenda", "komenda": "compact", "polecenie": "/compact", "ok": True, "trwa": True})
    for i in range(120):
        db.dodaj_wpis(wid, rodzaj="system", tekst=f"Raport {i}", klucz=f"raport{i}", dane={"typ": "raport"})
    panel = _panel(c)
    assert panel.k.get(f"{P}/rozmowy/{wid}/licznik").status_code == 200
    czekaj(lambda: not db.wpis_po_kluczu(wid, "czekajaca1")["dane"].get("trwa"))
    d = db.wpis_po_kluczu(wid, "czekajaca1")["dane"]
    assert not d["ok"] and "restart" in d["wynik"] and "restart" in d["wynik_en"]
    assert db.wpis_po_kluczu(inny, "czekajaca1")["dane"]["trwa"]
    assert db.wpis_po_kluczu(wid, "raport119")["dane"] == {"typ": "raport"}


def test_model_i_wysilek_naraz_zostaja_oba(c):
    """313/144: dwa wybory tuż po sobie (także z dwóch kart) piszą ten sam plik; żaden nie ginie."""
    p, w = _panel(c), c.sil.rejestr.omp.wpisy(c.home)["op"]
    k = K.Kontekst(sil=c.sil, watek={"id": c.wid("s:op")}, agent="s:op", nazwa="Operator", zaplecze="omp", wpis_omp=w)
    for i in range(150):
        model, wysilek = f"anthropic/m{i}", "high" if i % 2 else "low"
        watki = [threading.Thread(target=p.wyk._ustaw_model_omp, args=(w, model)),
                 threading.Thread(target=p.wyk._ustaw_opcje, args=(k,), kwargs={"wysilek": wysilek}),
                 threading.Thread(target=p.wyk._ustaw_opcje, args=(k,), kwargs={"fast": bool(i % 3)})]
        [t.start() for t in watki]
        [t.join() for t in watki]
        assert M.omp_sesje.model_skrzynki(w) == model
        assert M.omp_sesje.opcje_skrzynki(w) == {"myslenie": wysilek, "fast": bool(i % 3)}


def test_dwa_compact_naraz_z_dwoch_kart_to_jedna_kompresja(c, monkeypatch):
    """313/137: drugie wysłanie przychodzi, gdy pierwsze dopiero zapisuje się w skrzynce; ma inny klucz."""
    p, wid, prawdziwa = _panel(c, czekaj_s=8), c.wid("s:op"), M.omp_sesje.komenda

    def wolny_dysk(*a):
        time.sleep(0.3)
        return prawdziwa(*a)
    monkeypatch.setattr(M.omp_sesje, "komenda", wolny_dysk)

    async def oba():
        async with httpx.AsyncClient(transport=httpx.ASGITransport(app=p.app), base_url="http://t",
                                     headers={"X-Jarvo-Request": "1"}, timeout=20) as k:
            return await asyncio.gather(*(k.post(f"{P}/komendy", json={"tekst": "/compact", "watek": wid, "klucz": secrets.token_hex(6)})
                                          for _ in range(2)))
    teksty = sorted(r.json()["wynik"]["wynik"] for r in asyncio.run(oba()))
    assert sum("już trwa" in x for x in teksty) == 1, teksty
    rpc = [json.loads(x) for x in (c.atrapa_omp / "rpc.jsonl").read_text(encoding="utf-8").splitlines()]
    assert sum(x.get("type") == "compact" for x in rpc) == 1 and not p.wyk._omp_trwa


@pytest.mark.parametrize("rozmowca", ["s:op", "f:jarvo"])
def test_model_i_wysilek_z_dwoch_kart_przez_trase(c, rozmowca):
    """313/144: oba wybory naraz przez `POST /komendy`, w obu kolejnościach, u sesji omp i u Jarva."""
    modele = [{"model": f"anthropic/m{i}", "provider": "anthropic", "nazwa": f"m{i}", "myslenie": ["low", "high"]} for i in range(2)]
    p, wid = _panel(c, lista_omp=lambda env=None: modele, opcje_profilu=lambda _a: None), c.wid(rozmowca)
    w = c.sil.rejestr.omp.wpisy(c.home)["op"]
    nazwy = [m["model"] for m in modele] if rozmowca == "s:op" else ["claude-opus-5 --provider anthropic", "claude-sonnet-5 --provider anthropic"]

    async def para(teksty):
        async with httpx.AsyncClient(transport=httpx.ASGITransport(app=p.app), base_url="http://t",
                                     headers={"X-Jarvo-Request": "1"}, timeout=20) as k:
            return await asyncio.gather(*(k.post(f"{P}/komendy", json={"tekst": x, "watek": wid, "klucz": secrets.token_hex(6), "cicho": True})
                                          for x in teksty))
    if rozmowca == "f:jarvo":
        for teksty in (["/effort high", "/fast off"], ["/fast default", "/effort low"]):
            for r in asyncio.run(para(teksty)):
                assert r.json()["wynik"]["ok"], r.text
            d = M.przebiegi.opcje_czlonka(c.sil.db, wid, "jarvo")
            assert (d["wysilek"], d["fast"]) == (("high", False) if teksty[0] == "/effort high" else ("low", None))
    for i in range(6):
        model, wysilek = nazwy[i % 2], ("low", "high")[i % 2]
        teksty = [f"/model {model}", f"/effort {wysilek}"]
        for r in asyncio.run(para(teksty if i < 3 else teksty[::-1])):
            assert r.json()["wynik"]["ok"], r.text
        jest = (M.omp_sesje.model_skrzynki(w), M.omp_sesje.opcje_skrzynki(w)["myslenie"]) if rozmowca == "s:op" else (
            c.sil.db.model_czlonka(wid, "jarvo")["model"], M.przebiegi.opcje_czlonka(c.sil.db, wid, "jarvo")["wysilek"])
        assert jest == (model.split()[0], wysilek)
