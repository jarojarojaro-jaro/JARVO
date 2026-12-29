"""Komendy rozmowy po zerwanym połączeniu, powtórce i restarcie panelu oraz lista modeli bez czekania (hq/plugin/komendy.py):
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
    assert nowy.k.get(f"{P}/rozmowy/{wid}/licznik").status_code == 200
    czekaj(lambda: not any(w["dane"].get("trwa") for w in _wpisy(c, wid) if w["klucz"] != "zgubiona1"))
    # druga taka sama komenda (zgubiona) nie może być dokańczana naraz z pierwszą: podejmuje ją następne wejście
    _panel(c).k.get(f"{P}/rozmowy/{wid}/licznik")
    czekaj(lambda: not any(w["dane"].get("trwa") for w in _wpisy(c, wid)))
    pierwszy, zgubiona = _wpisy(c, wid)
    assert pierwszy["id"] == r["wpis"]["id"] and pierwszy["dane"]["ok"] and pierwszy["dane"]["kompresja"]["przed"] == 5000
    assert not zgubiona["dane"]["ok"] and "restart" in zgubiona["dane"]["wynik"] and "restart" in zgubiona["dane"]["wynik_en"]
    rpc = [json.loads(x) for x in (c.atrapa_omp / "rpc.jsonl").read_text(encoding="utf-8").splitlines()]
    assert sum(x.get("type") == "compact" for x in rpc) == 1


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


# ----------------------------------------------------------------------------------------------- lista Hermesa bez czekania

class Brama:
    def __init__(self):
        self.modele, self.zwloka, self.blad, self.wolane = ["a", "b"], 0.0, False, 0

    async def opcje_modeli(self, _agent, odswiez=False):
        if not odswiez:
            self.wolane += 1
        await asyncio.sleep(self.zwloka)
        if self.blad:
            raise M.brama.BladBramy("brama_niedostepna")
        return {"providers": [{"slug": "commandcode", "name": "Command Code", "authenticated": True, "models": list(self.modele)}],
                "model": "a", "provider": "commandcode"}


@pytest.fixture
def h(tmp_path, monkeypatch):
    profil = tmp_path / "profiles" / "jarvo"
    profil.mkdir(parents=True)
    (profil / "config.yaml").write_text("model: a\n", encoding="utf-8")
    zegar = SimpleNamespace(plus=0.0)
    prawdziwy = time.monotonic
    monkeypatch.setattr(K.time, "monotonic", lambda: prawdziwy() + zegar.plus)
    brama = Brama()
    x = SimpleNamespace(brama=brama, zegar=zegar, profil=profil, domyslny="a", okna=0)

    def okno(_p, _w):
        x.okna += 1
        return {"model": x.domyslny, "provider": "commandcode", "okno": 0}
    x.wyk = K.Wykonawca(m=M, okno=okno, opcje_profilu=lambda _a: None, rejestr=lambda: [])
    x.k = K.Kontekst(sil=SimpleNamespace(brama=brama, home=tmp_path), watek=None, agent="jarvo", nazwa="Jarvo")
    return x


def _nazwy(o):
    return [m["model"] for m in o["modele"]]


def test_stara_lista_idzie_od_razu_a_nowa_po_odswiezeniu_w_tle(h):
    """325/1: brama odpowiada 0,5 s. Pierwsze otwarcie czeka, następne nigdy; starsza lista jest od razu, a świeża
    przychodzi przy dopytaniu. Kilka kart naraz to jedno pytanie do bramy."""
    async def scenariusz():
        h.brama.zwloka = 0.5
        a, b = await asyncio.gather(h.wyk.opcje(h.k), h.wyk.opcje(h.k))
        assert _nazwy(a) == _nazwy(b) == ["a", "b"] and h.brama.wolane == 1 and "odswiezana" not in a
        h.brama.modele = ["a", "b", "nowy"]
        h.zegar.plus += K.OPCJE_SWIEZE_S + 1
        t0 = time.perf_counter()
        stara = await h.wyk.opcje(h.k)
        assert time.perf_counter() - t0 < 0.2 and _nazwy(stara) == ["a", "b"] and stara["odswiezana"] is True
        await asyncio.sleep(0.7)
        nowa = await h.wyk.opcje(h.k)
        assert _nazwy(nowa) == ["a", "b", "nowy"] and "odswiezana" not in nowa and h.brama.wolane == 2
    asyncio.run(scenariusz())


def test_awaria_bramy_zostawia_poprzednia_liste(h):
    async def scenariusz():
        await h.wyk.opcje(h.k)
        h.brama.blad = True
        h.zegar.plus += K.OPCJE_SWIEZE_S + 1
        for _ in range(2):
            o = await h.wyk.opcje(h.k)
            assert _nazwy(o) == ["a", "b"] and o["odswiezana"] is True and not o["niepelne"]
            await asyncio.sleep(0.05)
        h.brama.blad = False
        h.brama.modele = ["a", "c"]
        await h.wyk.opcje(h.k)
        await asyncio.sleep(0.05)
        assert _nazwy(await h.wyk.opcje(h.k)) == ["a", "c"]
    asyncio.run(scenariusz())


def test_zmiana_domyslnego_modelu_i_logowania_widoczna_od_razu(h):
    """Model zmieniony w Ustawieniach (config.yaml) albo nowe logowanie (auth.json): pigułka i lista nie czekają na wiek
    pamięci, a bez zmian nikt nie pyta Hermesa drugi raz."""
    async def scenariusz():
        await h.wyk.opcje(h.k)
        await h.wyk.opcje(h.k)
        assert (h.okna, h.brama.wolane) == (1, 1)
        h.domyslny = "b"
        (h.profil / "config.yaml").write_text("model: bbbb\n", encoding="utf-8")
        o = await h.wyk.opcje(h.k)
        assert o["model"] == "b" and [m["model"] for m in o["modele"] if m["biezacy"]] == ["b"]
        h.brama.modele = ["a", "b", "po-logowaniu"]
        (h.profil / "auth.json").write_text("{}", encoding="utf-8")
        o = await h.wyk.opcje(h.k)
        assert "po-logowaniu" in _nazwy(o) and "odswiezana" not in o
    asyncio.run(scenariusz())
