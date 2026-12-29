"""Lista modeli Hermesa bez czekania na bramę (hq/plugin/komendy.py `opcje`, `podgrzej`): prawdziwy Wykonawca, brama
i katalog omp z ustawianym opóźnieniem i awarią. Bez sesji omp, więc także na Windows."""
from __future__ import annotations

import asyncio
import threading
import time
from types import SimpleNamespace

import pytest

import test_silnik_rozmow as T

M = T.M
K = M.komendy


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


def test_zimna_lista_dwoch_rozmow_nie_dzieli_ustawien(h, monkeypatch):
    start = K.Kontekst(h.k.sil, None, "jarvo", "Start")
    rozmowa = K.Kontekst(h.k.sil, {"id": "w_druga"}, "jarvo", "Druga")
    domyslne = asyncio.run(h.wyk.licznik(start))

    async def licznik(k):
        if k.watek:
            return {**domyslne, "wysilek": "high", "fast": True, "fast_dostepny": True}
        return domyslne

    monkeypatch.setattr(h.wyk, "licznik", licznik)

    async def scenariusz():
        pierwszy, drugi = await asyncio.gather(h.wyk.opcje(start), h.wyk.opcje(rozmowa))
        assert _nazwy(pierwszy) == _nazwy(drugi) == ["a", "b"] and h.brama.wolane == 1
        assert (pierwszy["agent_nazwa"], pierwszy["wysilek"], pierwszy["fast"]) == ("Start", "", None)
        assert (drugi["agent_nazwa"], drugi["wysilek"], drugi["fast"], drugi["fast_dostepny"]) == ("Druga", "high", True, True)

    asyncio.run(scenariusz())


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


def _z_modelem(h, model, dostawca="commandcode"):
    """Rozmowa, w której właściciel wybrał `model`."""
    d = asyncio.run(h.wyk.licznik(h.k))

    async def licznik(_k):
        return {**d, "model": model, "dostawca": dostawca}
    h.wyk.licznik = licznik


def test_rozmowa_na_innym_modelu_nie_czeka_na_brame(h):
    """325/1: panel ma listę agenta z ekranu startu; rozmowa na innym modelu dostaje ją od razu, ze swoim modelem."""
    asyncio.run(h.wyk.opcje(h.k))
    _z_modelem(h, "b")

    async def scenariusz():
        h.brama.zwloka = 0.5
        h.brama.modele = ["a", "b", "nowy"]
        t0 = time.perf_counter()
        o = await h.wyk.opcje(h.k)
        assert time.perf_counter() - t0 < 0.2 and o["model"] == "b" and o["odswiezana"] is True
        assert [m["model"] for m in o["modele"] if m["biezacy"]] == ["b"]
        await asyncio.sleep(0.7)
        o = await h.wyk.opcje(h.k)
        assert _nazwy(o) == ["a", "b", "nowy"] and "odswiezana" not in o
    asyncio.run(scenariusz())


def test_ten_sam_model_u_innego_dostawcy_pyta_brame(h):
    asyncio.run(h.wyk.opcje(h.k))
    _z_modelem(h, "b", "openrouter")
    o = asyncio.run(h.wyk.opcje(h.k))
    assert h.brama.wolane == 2 and [(m["model"], m["provider"]) for m in o["modele"] if m["biezacy"]] != [("b", "commandcode")]


def test_logowanie_w_trakcie_odswiezania_nie_udaje_swiezej_listy(h):
    """Odczyt zaczęty przed nowym logowaniem kończy się po nim: karta ma zapytać jeszcze raz."""
    async def scenariusz():
        await h.wyk.opcje(h.k)
        h.zegar.plus += K.OPCJE_SWIEZE_S + 1
        h.brama.zwloka = 0.4
        assert (await h.wyk.opcje(h.k))["odswiezana"] is True
        (h.profil / "auth.json").write_text("{}", encoding="utf-8")
        o = await h.wyk.opcje(h.k)
        assert h.brama.wolane == 2 and o["odswiezana"] is True
        o = await h.wyk.opcje(h.k)
        assert h.brama.wolane == 3 and "odswiezana" not in o
    asyncio.run(scenariusz())


def test_zmiana_logowania_i_wyparcie_listy_przy_awarii_bramy(h, monkeypatch):
    """Inna rozmowa zajmuje ostatnie miejsce, gdy po zmianie konta brama nie zwraca pełnej listy."""
    monkeypatch.setattr(K, "OPCJE_ILE", 1)
    konto = 1
    monkeypatch.setattr(h.wyk, "_odcisk_logowan", lambda k: (konto,))
    asyncio.run(h.wyk.opcje(h.k))
    konto = 2
    brama = h.brama.opcje_modeli

    async def odczyt(agent, odswiez=False):
        if agent == "jarvo":
            inny = K.Kontekst(h.k.sil, None, "drugi", "Drugi")
            await h.wyk.opcje(inny)
            raise M.brama.BladBramy("brama_niedostepna")
        return await brama(agent, odswiez)

    with monkeypatch.context() as mp:
        mp.setattr(h.brama, "opcje_modeli", odczyt)
        o = asyncio.run(h.wyk.opcje(h.k))
        assert o["odswiezana"] and _nazwy(o) == ["a", "b"]
    h.brama.modele = ["a", "c"]
    o = asyncio.run(h.wyk.opcje(h.k))
    assert _nazwy(o) == ["a", "c"] and "odswiezana" not in o


def test_pamiec_list_nie_rosnie_bez_konca(h):
    for i in range(K.OPCJE_ILE + 10):
        _z_modelem(h, f"spoza-listy-{i}")
        asyncio.run(h.wyk.opcje(h.k))
    assert len(h.wyk._opcje) == K.OPCJE_ILE


def test_start_panelu_przygotowuje_liste_mimo_wolnego_omp_i_wstajacej_bramy(h, monkeypatch, tmp_path):
    """325/1: katalog omp trwa długo, brama wstaje po panelu; lista ekranu startu i tak jest gotowa sama."""
    monkeypatch.setattr(K, "PODGRZEJ_CO_S", 0.05)
    petla, pusc = asyncio.new_event_loop(), threading.Event()
    w_petli = threading.Thread(target=petla.run_forever, daemon=True)
    w_petli.start()
    wolny = threading.Thread(target=pusc.wait, args=(20,), daemon=True)
    wolny.start()
    monkeypatch.setattr(h.wyk, "_migawka_omp", lambda _w, _s: ({}, wolny))
    omp = SimpleNamespace(wpisy=lambda _d: {"op": SimpleNamespace(blad="")})
    sil = SimpleNamespace(brama=h.brama, home=tmp_path, loop=petla, dziala=lambda: True, rejestr=SimpleNamespace(omp=omp))
    try:
        h.brama.blad = True
        start = threading.Thread(target=h.wyk.podgrzej, args=(lambda: sil,), daemon=True)
        start.start()
        T.czekaj(lambda: h.brama.wolane >= 2)
        h.brama.blad = False
        T.czekaj(lambda: h.wyk._opcje)
        assert start.is_alive() and wolny.is_alive()
        h.wyk._opcje.clear()
        h.brama.blad = True
        pusc.set()
        start.join(5)
        assert not start.is_alive()
        start = threading.Thread(target=h.wyk.podgrzej, args=(lambda: sil,), daemon=True)
        start.start()
        time.sleep(0.3)
        assert start.is_alive() and not h.wyk._opcje
        h.brama.blad = False
        start.join(5)
        assert not start.is_alive() and len(h.wyk._opcje) == 1
    finally:
        pusc.set()
        petla.call_soon_threadsafe(petla.stop)
        w_petli.join(5)
        petla.close()
