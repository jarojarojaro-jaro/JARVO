"""Testy regresji zadania C: lekki profil Jarva (`jarvo-lekki`), rozmiar modelu i reguła trybu,
ciągłość rozmowy, routing w `przebiegi.py`, komenda `/tryb` i blokada `@agent` w trybie lekkim."""
from __future__ import annotations

import asyncio
import http.server
import importlib.util
import json
import os
import sqlite3
import struct
import subprocess
import sys
import threading
import time
from pathlib import Path
from types import SimpleNamespace

import pytest
import yaml

REPO = Path(__file__).resolve().parent.parent
PLUGIN = REPO / "hq" / "plugin"
HERMES_DIR = Path("/home/jaro/.local/share/jarvo/program/hermes/f97608f178d1")


def _zaladuj_plugin(nazwa: str):
    klucz = f"jarvo_hq_{nazwa}"
    if klucz in sys.modules:
        return sys.modules[klucz]
    spec = importlib.util.spec_from_file_location(klucz, PLUGIN / f"{nazwa}.py")
    mod = importlib.util.module_from_spec(spec)
    sys.modules[klucz] = mod
    spec.loader.exec_module(mod)
    return mod


def _zapisz_gguf(sciezka: Path, pola: dict[str, object]) -> None:
    """Tworzy minimalny binarny nagłówek GGUF v3 do testu `metadane_gguf`."""
    buf = bytearray(b"GGUF")
    buf += struct.pack("<IQQ", 3, 0, len(pola))
    for k, v in pola.items():
        kb = k.encode("utf-8")
        buf += struct.pack("<Q", len(kb)) + kb
        if isinstance(v, str):
            vb = v.encode("utf-8")
            buf += struct.pack("<IQ", 8, len(vb)) + vb
        elif isinstance(v, int):
            buf += struct.pack("<II", 4, v)
        else:
            raise TypeError(type(v))
    sciezka.write_bytes(bytes(buf))


# ----------------------------------------------------------------------------------------------- 1. lekki_profil + GGUF

# ----------------------------------------------------------------------------------------------- 2. lokalne: rozmiary & tryb_dla

@pytest.mark.parametrize("nazwa,cal,akt", [
    ("qwen3-1-7b", 1.7, 1.7),
    ("qwen3-4b", 4.0, 4.0),
    ("qwen3-8b", 8.0, 8.0),
    ("Qwen3-0.6B-4bit", 0.6, 0.6),
    ("MiniCPM5-15B-A2.5B-Uncensored-IQ3_XXS", 15.0, 2.5),
    ("qwen4-35b-a3b", 35.0, 3.0),
    ("Qwen3-235B-A22B-Instruct", 235.0, 22.0),
    ("Mixtral-8x7B-Instruct", 56.0, 14.0),
    ("muse-glimmer-1.5-30b", 30.0, 30.0),
    ("moj-tajny-model", None, None),
])
def test_parsuj_parametry_z_nazwy(nazwa, cal, akt):
    lokalne = _zaladuj_plugin("lokalne")
    assert lokalne.parsuj_parametry_z_nazwy(nazwa) == (cal, akt)


def test_regula_tryb_dla():
    lokalne = _zaladuj_plugin("lokalne")
    # Chmura -> pełny
    assert lokalne.tryb_dla("gpt-5", "openai-codex")["tryb"] == "pelny"
    # Mały model lokalny -> lekki
    d_maly = lokalne.tryb_dla("qwen3-1-7b", "local-ai", "", {"parametry_mld": 1.7, "aktywne_mld": 1.7, "okno_uruchomione": 65536})
    assert d_maly["tryb"] == "lekki"
    assert "1,7 mld" in d_maly["powod"]
    # MoE z 2.5B aktywnych (MiniCPM5-15B-A2.5B) -> lekki
    d_moe = lokalne.tryb_dla("MiniCPM5-15B-A2.5B", "local-ai", "",
                             {"parametry_mld": 15.0, "aktywne_mld": 2.5, "okno_uruchomione": 262144})
    assert d_moe["tryb"] == "lekki"
    assert "2,5 mld aktywnych" in d_moe["powod"]
    # Duży MoE (22B aktywnych) -> pełny
    d_moe_duzy = lokalne.tryb_dla("Qwen3-235B-A22B", "local-ai", "",
                                  {"parametry_mld": 235.0, "aktywne_mld": 22.0, "okno_uruchomione": 131072})
    assert d_moe_duzy["tryb"] == "pelny"
    # Model 8B z oknem poniżej 64 000 -> lekki
    d_okno = lokalne.tryb_dla("qwen3-8b", "local-ai", "",
                              {"parametry_mld": 8.0, "aktywne_mld": 8.0, "okno_uruchomione": 32768})
    assert d_okno["tryb"] == "lekki"
    assert "32 768" in d_okno["powod"]
    # Nieznany rozmiar -> pełny + zdanie w panelu
    d_niezn = lokalne.tryb_dla("llama-swap-card", "local-ai", "", {"okno_uruchomione": 131072})
    assert d_niezn["tryb"] == "pelny"
    assert d_niezn["nieznany_rozmiar"] is True
    assert "Nie znam rozmiaru" in d_niezn["powod"]
    # Ręczny pełny na małym modelu -> wygrywa + ostrzeżenie
    d_reczny_p = lokalne.tryb_dla("qwen3-1-7b", "local-ai", "pelny",
                                  {"parametry_mld": 1.7, "aktywne_mld": 1.7, "okno_uruchomione": 65536})
    assert d_reczny_p["tryb"] == "pelny"
    assert d_reczny_p["zrodlo"] == "reczny"
    assert "47 tys." in d_reczny_p["ostrzezenie"]
    # 11.12 JARO: przy modelu w chmurze trybu nie ma (zawsze pełny, plakietka tylko przy modelu lokalnym)
    d_chmura = lokalne.tryb_dla("gpt-5", "openai-codex", "lekki")
    assert d_chmura["tryb"] == "pelny" and d_chmura["lokalny"] is False and d_chmura["zrodlo"] == "auto"
    assert d_maly["lokalny"] is True
    # Zmierzone czytanie decyduje przed rozmiarem: mały model czytający 1000 t/s -> pełny, duży czytający 90 t/s -> lekki
    d_szybki = lokalne.tryb_dla("qwen3-1-7b", "local-ai", "",
                                {"parametry_mld": 1.7, "aktywne_mld": 1.7, "okno_uruchomione": 65536, "prefill_ts": 1000})
    assert d_szybki["tryb"] == "pelny" and d_szybki["powod_kod"] == "szybki_prefill"
    d_wolny = lokalne.tryb_dla("qwen3-14b", "local-ai", "",
                               {"parametry_mld": 14.0, "aktywne_mld": 14.0, "okno_uruchomione": 131072, "prefill_ts": 90})
    assert d_wolny["tryb"] == "lekki" and d_wolny["powod_kod"] == "wolny_prefill" and "9 min" in d_wolny["powod"]


# ----------------------------------------------------------------------------------------------- 3. ciągłość kontekstu

def test_rozmowa_do_tej_pory_limity_i_tryby():
    kontekst = _zaladuj_plugin("kontekst")
    pozycje = [
        {"ts": 100.0, "rodzaj": "wlasciciel", "tekst": "Pierwsze pytanie " + "A" * 500, "wpis_id": "w1"},
        {"ts": 101.0, "rodzaj": "agent", "agent": "jarvo", "rola": "rozmowa", "tekst": "Pierwsza odpowiedź " + "B" * 500, "lekki": False},
        {"ts": 200.0, "rodzaj": "wlasciciel", "tekst": "Drugie pytanie w lekkim", "wpis_id": "w2"},
        {"ts": 201.0, "rodzaj": "agent", "agent": "jarvo", "rola": "rozmowa", "tekst": "Odpowiedź małego modelu", "lekki": True},
        {"ts": 300.0, "rodzaj": "wlasciciel", "tekst": "Bieżąca wiadomość", "wpis_id": "w3"},
    ]
    # Tryb lekki widzi całą dotychczasową rozmowę (bez w3)
    b_l = kontekst.rozmowa_do_tej_pory(pozycje, kod_bloku="abc123", tryb="lekki", od_ts=0.0, wpis_id="w3",
                                       nazwy={"jarvo": "Jarvo"}, teraz=300.0)
    assert "Rozmowa do tej pory" in b_l
    assert "Pierwsze pytanie" in b_l
    assert "Odpowiedź małego modelu" in b_l
    assert "Bieżąca wiadomość" not in b_l
    assert len(b_l) <= kontekst.LIMIT_CIAGLOSCI_LEKKI

    # Powrót na pełny (od_ts=150): dostaje pominiętą turę z trybu lekkiego
    b_p = kontekst.rozmowa_do_tej_pory(pozycje, kod_bloku="abc123", tryb="pelny", od_ts=150.0, wpis_id="w3",
                                       nazwy={"jarvo": "Jarvo"}, teraz=300.0)
    assert "pominięte tury z trybu lekkiego" in b_p
    assert "Drugie pytanie w lekkim" in b_p
    assert "Odpowiedź małego modelu" in b_p
    assert "Pierwsza odpowiedź" not in b_p

    # Przy bardzo długiej rozmowie w trybie lekkim najstarsze wiadomości odpadają pod limit ~1200 tok (4800 zn.)
    duzo = [{"ts": float(i), "rodzaj": "wlasciciel", "tekst": f"Wiadomość nr {i}: " + ("x" * 600), "wpis_id": f"w{i}"}
            for i in range(1, 30)]
    b_obc = kontekst.rozmowa_do_tej_pory(duzo, kod_bloku="ffffff", tryb="lekki", od_ts=0.0, wpis_id="w99",
                                         nazwy={"jarvo": "Jarvo"}, teraz=50.0)
    assert len(b_obc) <= kontekst.LIMIT_CIAGLOSCI_LEKKI
    assert "Wiadomość nr 29" in b_obc
    assert "Wiadomość nr 1:" not in b_obc
    assert "wcześniejszych pominięto" in b_obc


# ----------------------------------------------------------------------------------------------- 4. przebiegi + scalanie + /tryb + @web

def _utworz_state_db(sciezka: Path, sid: str, wiadomosci: list[tuple[str, str, float]]) -> None:
    sciezka.parent.mkdir(parents=True, exist_ok=True)
    c = sqlite3.connect(sciezka)
    c.executescript("""
        CREATE TABLE IF NOT EXISTS sessions (
            id TEXT PRIMARY KEY, source TEXT, title TEXT, parent_session_id TEXT,
            started_at REAL, last_activity_at REAL, end_reason TEXT,
            input_tokens INTEGER DEFAULT 0, output_tokens INTEGER DEFAULT 0,
            cache_read_tokens INTEGER DEFAULT 0, cache_write_tokens INTEGER DEFAULT 0,
            estimated_cost_usd REAL DEFAULT 0
        );
        CREATE TABLE IF NOT EXISTS messages (
            id INTEGER PRIMARY KEY AUTOINCREMENT, session_id TEXT, role TEXT, content TEXT,
            tool_calls TEXT, tool_call_id TEXT, tool_name TEXT, timestamp REAL,
            active INTEGER DEFAULT 1, compacted INTEGER DEFAULT 0, _compressed_summary INTEGER DEFAULT 0,
            display_kind TEXT, display_metadata TEXT, display_order INTEGER
        );
        CREATE TABLE IF NOT EXISTS session_turn_leases (
            conversation_id TEXT, holder TEXT, acquired_at REAL, expires_at REAL
        );
    """)
    c.execute("INSERT OR IGNORE INTO sessions (id, source, title, started_at, last_activity_at) VALUES (?, 'api_server', 'T', 1, 2)", (sid,))
    for i, (rola, tresc, ts) in enumerate(wiadomosci, 1):
        c.execute("INSERT INTO messages (session_id, role, content, timestamp, active, display_order) VALUES (?, ?, ?, ?, 1, ?)",
                  (sid, rola, tresc, ts, i))
    c.commit()
    c.close()


def test_przebiegi_tryb_lekki_sesja_ponowienie_i_scalanie(tmp_path):
    rozmowy = _zaladuj_plugin("rozmowy")
    czytnik_mod = _zaladuj_plugin("czytnik")
    kontekst = _zaladuj_plugin("kontekst")
    scalanie = _zaladuj_plugin("scalanie")
    budzenia = _zaladuj_plugin("budzenia")
    brama_mod = _zaladuj_plugin("brama")
    przebiegi = _zaladuj_plugin("przebiegi")

    db = rozmowy.Rozmowy(tmp_path / "rozmowy.db")
    db.migruj()
    prof_dir = tmp_path / "profiles"
    (prof_dir / "jarvo").mkdir(parents=True)
    (prof_dir / "jarvo-lekki").mkdir(parents=True)
    (prof_dir / "jarvo-web").mkdir(parents=True)

    czytnik = czytnik_mod.Czytnik(prof_dir, lambda: ["jarvo", "jarvo-web"], tryb="zapasowy")
    assert czytnik.state_db("jarvo-lekki").parent.name == "jarvo-lekki"

    wyslane = []
    utworzone_sesje = []

    class AtrapaBramy:
        async def utworz_sesje(self, agent, sid, tytul):
            utworzone_sesje.append((agent, sid))
            return sid
        async def zmien_sesje(self, agent, sid, **pola):
            return {"ok": True}
        async def start(self, agent, *, cialo_, idem):
            wyslane.append((agent, dict(cialo_), idem))
            return {"run_id": f"run_{len(wyslane)}", "status": "completed"}
        async def stan(self, agent, run_id):
            return {"status": "completed", "output": "Szybka odpowiedź!"}
        async def zdarzenia(self, agent, run_id):
            if False:
                yield {}

    class AtrapaHub:
        def __init__(self):
            self.ev = []
        def nadaj(self, typ, dane, **_k):
            self.ev.append((typ, dane))
        def kursor(self):
            return len(self.ev)
        def subskrybowane_watki(self):
            return set()

    class AtrapaAgentow:
        def nazwy_wyswietlane(self):
            return {"jarvo": "Jarvo", "jarvo-web": "Web"}

    hub = AtrapaHub()
    tryb_akt = {"tryb": "lekki", "powod": "Tryb lekki: krótka instrukcja (model 1,7 mld)", "powod_en": "Light mode"}
    rej = przebiegi.Rejestr(
        db, AtrapaBramy(), hub, czytnik=czytnik, agenci=AtrapaAgentow(), kontekst=kontekst,
        scalanie=scalanie, budzenia=budzenia, cialo=brama_mod.cialo, cialo_sha=brama_mod.cialo_sha,
        blad_bramy=brama_mod.BladBramy, utajnij=lambda s: s,
        wybierz_tryb=lambda _wid, _ag, _m: dict(tryb_akt),
    )

    async def _run():
        w = db.utworz_watek(tytul="Test lekki", koordynator="jarvo", czat=True)
        # 1. Tura koordynatora Jarvo -> idzie na profil `jarvo-lekki` bez `instructions` CZAT
        wp1 = db.dodaj_wpis(w["id"], rodzaj="wlasciciel", tekst="yo", tresc="yo", adresaci=["jarvo"])
        p1 = rej.zlec(watek_id=w["id"], wpis_id=wp1["id"], agent="jarvo", prosba="yo", czat=True)
        db.zmien_przebieg(p1["id"], stan="wysylanie")
        await rej._wyslij(p1["id"])
        assert wyslane[0][0] == "jarvo-lekki"
        assert wyslane[0][1]["session_id"].endswith("-lekki-v1")
        assert "instructions" not in wyslane[0][1]
        p1_po = db.przebieg(p1["id"])
        assert p1_po["payload"]["tryb"] == "lekki"
        assert p1_po["cialo_sha"]
        # Ponowienie z tym samym `cialo_sha` wysyła identyczne ciało do tego samego profilu
        db.zmien_przebieg(p1["id"], stan="wysylanie")
        await rej._wyslij(p1["id"])
        assert wyslane[1][0] == "jarvo-lekki"
        assert brama_mod.cialo_sha(wyslane[1][1]) == p1_po["cialo_sha"]

        # 2. Specjalista `jarvo-web` ZAWSZE idzie pełnym profilem (nigdy jarvo-lekki)
        wp2 = db.dodaj_wpis(w["id"], rodzaj="wlasciciel", tekst="@web szukaj", tresc="szukaj", adresaci=["jarvo-web"])
        p2 = rej.zlec(watek_id=w["id"], wpis_id=wp2["id"], agent="jarvo-web", prosba="szukaj")
        db.zmien_przebieg(p2["id"], stan="wysylanie")
        await rej._wyslij(p2["id"])
        assert wyslane[2][0] == "jarvo-web"
        assert db.przebieg(p2["id"])["payload"]["tryb"] == "pelny"

        # 3. Scalanie osi czasu łączy wiersze sesji `jarvo-lekki` jako odpowiedzi `agent="jarvo"` z `lekki=True`
        sid_l = p1_po["sesja_id"]
        _utworz_state_db(prof_dir / "jarvo-lekki" / "state.db", sid_l, [
            ("user", "yo", 10.0),
            ("assistant", "Cześć, jak mogę pomóc?", 11.0),
        ])
        os_ = scalanie.os_watku(db, czytnik, w["id"])
        odp_l = [x for x in os_["pozycje"] if x["rodzaj"] == "agent"]
        assert len(odp_l) == 1
        assert odp_l[0]["agent"] == "jarvo"
        assert odp_l[0]["lekki"] is True
        assert "Cześć" in odp_l[0]["tekst"]
        # Członkowie wątku nie zawierają `jarvo-lekki`
        assert "jarvo-lekki" not in (db.watek(w["id"])["czlonkowie"])

        # 4. Przełączenie na tryb pełny wysyła jedną linię systemową i przekazuje pominiętą turę lekką w kontekście
        tryb_akt.update(tryb="pelny", powod="Pełny Jarvo", powod_en="Full Jarvo")
        wp3 = db.dodaj_wpis(w["id"], rodzaj="wlasciciel", tekst="o czym rozmawialiśmy?", tresc="o czym rozmawialiśmy?",
                            adresaci=["jarvo"])
        p3 = rej.zlec(watek_id=w["id"], wpis_id=wp3["id"], agent="jarvo", prosba="o czym rozmawialiśmy?", czat=True)
        db.zmien_przebieg(p3["id"], stan="wysylanie")
        await rej._wyslij(p3["id"])
        assert wyslane[3][0] == "jarvo"
        assert "instructions" in wyslane[3][1]
        assert "Cześć, jak mogę pomóc?" in wyslane[3][1]["input"]
        sys_wpisy = [x for x in db.wpisy(w["id"]) if (x.get("dane") or {}).get("typ") == "tryb_zmiana"]
        assert len(sys_wpisy) == 1

    asyncio.run(_run())


def test_komenda_tryb_i_blokada_wzmianki_w_lekkim(tmp_path, monkeypatch):
    rozmowy = _zaladuj_plugin("rozmowy")
    przebiegi = _zaladuj_plugin("przebiegi")
    komendy = _zaladuj_plugin("komendy")
    lokalne = _zaladuj_plugin("lokalne")
    trasy_rozmow = _zaladuj_plugin("trasy_rozmow")
    hq_core = _zaladuj_plugin("hq_core")
    ochrona = _zaladuj_plugin("ochrona")
    wzmianki = _zaladuj_plugin("wzmianki")
    kontekst = _zaladuj_plugin("kontekst")
    brama_mod = _zaladuj_plugin("brama")

    db = rozmowy.Rozmowy(tmp_path / "rozmowy.db")
    db.migruj()
    w = db.utworz_watek(tytul="Rozmowa", koordynator="jarvo")

    class AtrapaSilnika:
        def __init__(self):
            self.db = db
            self.m = SimpleNamespace(przebiegi=przebiegi, lokalne=lokalne, brama=brama_mod)
            self.rejestr = SimpleNamespace(
                zlec=lambda **_k: (_ for _ in ()).throw(AssertionError("Nie wolno zlecać specjalisty w trybie lekkim")),
                widok=lambda p, **_k: p,
            )
            self.home = tmp_path
            self._dziala = True
        def dziala(self):
            return self._dziala
        async def wykonaj(self, coro):
            return await coro
        def tryb_watku(self, wid, agent="jarvo"):
            wyb = przebiegi.tryb_czlonka(db, wid, agent)
            return lokalne.tryb_dla("qwen3-1-7b", "local-ai", wyb,
                                    {"parametry_mld": 1.7, "aktywne_mld": 1.7, "okno_uruchomione": 65536})

    sil = AtrapaSilnika()
    wyk = komendy.Wykonawca(m=SimpleNamespace(przebiegi=przebiegi, brama=brama_mod))
    k = komendy.Kontekst(sil=sil, watek=w, agent="jarvo", nazwa="Jarvo", zaplecze="hermes")

    async def _run():
        # /tryb status (auto -> lekki na 1.7B)
        r0 = await wyk.wykonaj(k, "tryb", "")
        assert r0.ok is True
        assert "Tryb lekki" in r0.dane()["wynik"]

        # /tryb pelny na małym modelu -> zapis + ostrzeżenie o 47 tys. tokenów
        r1 = await wyk.wykonaj(k, "tryb", "pelny")
        assert r1.ok is True
        assert przebiegi.tryb_czlonka(db, w["id"], "jarvo") == "pelny"
        assert "47 tys." in r1.dane()["wynik"]

        # /tryb auto -> wraca do automatycznego (lekki)
        r2 = await wyk.wykonaj(k, "tryb", "auto")
        assert r2.ok is True
        assert przebiegi.tryb_czlonka(db, w["id"], "jarvo") == ""
        assert "Tryb lekki" in r2.dane()["wynik"]

        # /tryb zly -> błąd składni
        r3 = await wyk.wykonaj(k, "tryb", "kosmos")
        assert r3.ok is False

    asyncio.run(_run())

    # Wzmianka @web w trybie lekkim nie uruchamia specjalisty i odpowiada 1 zdaniem
    from fastapi import APIRouter
    from httpx import ASGITransport, AsyncClient
    from fastapi import FastAPI

    router = APIRouter()
    class AgenciAtrapa:
        def lista(self):
            return [{"name": "jarvo", "title": "Jarvo", "handle": "jarvo"},
                    {"name": "jarvo-web", "title": "Web", "handle": "web"}]
        def nazwy_wyswietlane(self):
            return {"jarvo": "Jarvo", "jarvo-web": "Web"}
        def agent(self, n):
            return next((a for a in self.lista() if a["name"] == n), None)
        def moze_koordynowac(self, n):
            return n == "jarvo"

    hub = SimpleNamespace(nadaj=lambda *_a, **_k: None, kursor=lambda: 0)
    moduly = SimpleNamespace(
        hq_core=hq_core, ochrona=ochrona, rozmowy=rozmowy, przebiegi=przebiegi,
        scalanie=_zaladuj_plugin("scalanie"), budzenia=_zaladuj_plugin("budzenia"),
        kontekst=kontekst, wzmianki=wzmianki, komendy=komendy, brama=brama_mod,
        silnik=SimpleNamespace(SilnikNiedostepny=RuntimeError),
    )
    trasy_rozmow.dolacz(router, m=moduly, silnik=lambda: sil, hub=hub, agenci=AgenciAtrapa(), inbox=tmp_path / "inbox")
    app = FastAPI()
    app.include_router(router)

    async def wzmianka():
        # Atrapa wykonuje korutynę bez przełączenia na wątek silnika, więc żądanie musi iść z wątku bazy.
        async with AsyncClient(transport=ASGITransport(app=app), base_url="http://test") as client:
            return await client.post(f"/rozmowy/{w['id']}/wiadomosci",
                                     json={"tekst": "@web sprawdź ceny", "klucz": "k_web_1", "tryb_kolejki": "czekaj"})

    dodaj = db.dodaj_wpis

    def brak_miejsca(*args, **kwargs):
        if kwargs["rodzaj"] == "system":
            raise sqlite3.OperationalError("database or disk is full")
        return dodaj(*args, **kwargs)

    with monkeypatch.context() as m:
        m.setattr(db, "dodaj_wpis", brak_miejsca)
        resp = asyncio.run(wzmianka())
    assert resp.status_code == 503 and resp.json()["blad"]["kod"] == "zapis_wysylki"
    assert not db.wpisy(w["id"])
    for _ in range(2):
        resp = asyncio.run(wzmianka())
        assert resp.status_code == 202, resp.text
        assert resp.json()["przebiegi"] == []
    wpisy = db.wpisy(w["id"])
    assert [x["rodzaj"] for x in wpisy] == ["wlasciciel", "system"]
    assert wpisy[1]["dane"]["typ"] == "tryb_flota" and "trybu pełnego" in wpisy[1]["tekst"]


def test_tryb_dla_rozpoznaje_custom_local_ai_i_czysci_cache_po_samonaprawie(tmp_path):
    """Regresja E: dostawca `custom:local-ai` z Hermesa jest traktowany jak `local-ai`, a samonaprawa czyści
    `_rozmiary_cache`, żeby nowe okno od razu wpływało na wybór trybu."""
    lokalne = _zaladuj_plugin("lokalne")
    w = lokalne.tryb_dla("qwen3-1-7b", "custom:local-ai")
    assert w["lokalny"] is True and w["tryb"] == "lekki" and w["powod_kod"] == "maly_model"

    lok = lokalne.Lokalne(env={"JARVO_ROOT": str(tmp_path), "JARVO_REPO": str(REPO)}, pamiec_s=60.0)
    lok._rozmiary_cache = {"qwen3-8b": {"parametry_mld": 8.0, "okno_uruchomione": 131072, "zrodlo": "gguf"}}
    lok._rozmiary_t = time.monotonic()
    w2 = lok.tryb_dla("qwen3-8b", "custom:local-ai", wybor="lekki")
    assert w2["lokalny"] is True and w2["tryb"] == "lekki" and w2["zrodlo"] == "reczny"

    # samonapraw czyści _rozmiary_cache
    lok._modul_instalatora = lambda: (
        SimpleNamespace(samonapraw_serwer=lambda _u, powod="": {"kontekst": 32768, "kv": "q4_0"}),
        SimpleNamespace(),
        tmp_path,
    )
    assert lok.samonapraw("OOM") is not None
    assert lok._rozmiary_cache is None


def test_przebiegi_custom_local_ai_vulkan_oom_i_stop_w_wysylaniu(tmp_path):
    """Regresja E: `custom:local-ai` jest rozpoznawany jako lokalny dostawca przy błędach Vulkan OOM i przy
    Stopie wciśniętym w stanie `wysylanie` (z przerywaniem MLX po `_przyjety`)."""
    przebiegi = _zaladuj_plugin("przebiegi")
    rozmowy = _zaladuj_plugin("rozmowy")
    brama_mod = _zaladuj_plugin("brama")

    assert przebiegi.czy_lokalny("custom:local-ai") is True
    b = przebiegi.blad_uwierzytelnienia("ggml_vulkan: ErrorOutOfDeviceMemory", dostawca="custom:local-ai")
    assert b is not None and b["kod"] == "lokalny_pamiec"

    db = rozmowy.Rozmowy(tmp_path / "rozmowy.db")
    db.migruj()
    w = db.utworz_watek(tytul="Test", koordynator="jarvo")
    wpis = db.dodaj_wpis(w["id"], rodzaj="wlasciciel", tekst="hej")
    stopy_bramy: list[tuple[str, str]] = []
    przerwane: list[bool] = []

    class BramaAtrapa:
        async def stop(self, agent, run_id):
            stopy_bramy.append((agent, run_id))
        async def zdarzenia(self, _agent, _run_id):
            if False:
                yield {}

    rej = przebiegi.Rejestr(
        db=db, brama=BramaAtrapa(),
        hub=SimpleNamespace(nadaj=lambda *_a, **_k: None),
        czytnik=SimpleNamespace(), scalanie=SimpleNamespace(), kontekst=SimpleNamespace(),
        agenci=SimpleNamespace(nazwy_wyswietlane=lambda: {"jarvo": "Jarvo"}),
        cialo=brama_mod.cialo, cialo_sha=brama_mod.cialo_sha, blad_bramy=brama_mod.BladBramy,
        przerwij_lokalny=lambda: przerwane.append(True),
    )
    p = db.dodaj_przebieg(
        watek_id=w["id"], wpis_id=wpis["id"], agent="jarvo", rola="rozmowa", zrodlo="wlasciciel",
        lancuch_id=wpis["id"], stan="wysylanie",
        payload={"prosba": "hej", "model": {"model": "nanbeige", "provider": "custom:local-ai"}},
    )

    async def _run():
        await rej.stop(p["id"])
        assert przerwane == []
        await rej._przyjety(p["id"], {"run_id": "run_1", "status": "started"}, agent="jarvo")
        assert stopy_bramy == [("jarvo", "run_1")]
        assert przerwane == [True]

    asyncio.run(_run())


def test_prefill_z_metryk_serwera_daje_pelny_dla_szybkiego_moe(monkeypatch):
    """12.12: Qwen4 SC117 (35B-A3B, id bez rozmiaru) czytał ok. 3 500 t/s, a panel pisał „nie znam rozmiaru”; nazwa
    z /models daje rozmiar, a liczniki /metrics serwera (silnik Kernela i llama-server) dają pomiar czytania."""
    L = _zaladuj_plugin("lokalne")
    metryki = ("# HELP x\namd_engine_prompt_tokens_total 91935\namd_engine_prompt_tokens_cached_total 849073\n"
               "amd_engine_prompt_seconds_total 25.0\n")

    class _Odp:
        def __init__(self, tekst):
            self.tekst = tekst.encode()

        def read(self, _n=-1):
            return self.tekst

        def __enter__(self):
            return self

        def __exit__(self, *_a):
            return False

    class _Otw:
        def open(self, url, timeout=None):
            if url.endswith("/upstream/qwen4-sc117/metrics"):
                return _Odp(metryki)
            raise OSError("brak")
    monkeypatch.setattr(L.urllib.request, "build_opener", lambda *_a: _Otw())
    lok = L.Lokalne.__new__(L.Lokalne)
    lok.ustawienie = lambda: {"wlaczony": True, "adres": "http://127.0.0.1:18080/v1"}
    assert lok.prefill_z_metryk("qwen4-sc117") == round(91935 / 25.0, 1) and lok.prefill_z_metryk("inny") is None
    assert L.parsuj_parametry_z_nazwy("Qwen4 35B-A3B SC117 Uncensored (Local AI, XTX)") == (35.0, 3.0)
    d = L.tryb_dla("qwen4-sc117", "local-ai", "", {"parametry_mld": 35.0, "aktywne_mld": 3.0, "okno_uruchomione": 450560,
                                                    "prefill_ts": lok.prefill_z_metryk("qwen4-sc117")})
    assert d["tryb"] == "pelny" and d["powod_kod"] == "szybki_prefill" and not d["nieznany_rozmiar"]


def test_metryki_generowania_czyta_liczniki_llama_i_kernela(monkeypatch):
    """Lokalne.metryki_generowania czyta liczniki generowania z `/upstream/<model>/metrics` (llama-swap / silnik
    Kernela) oraz z `/metrics` (llama-server); przy braku serwera zwraca None."""
    L = _zaladuj_plugin("lokalne")
    metryki_kernel = (
        "# HELP x\n"
        "amd_engine_tokens_predicted_total 42440\n"
        "amd_engine_generation_seconds_total 176.6\n"
    )
    metryki_llama = (
        "# HELP y\n"
        "llamacpp:tokens_predicted_total 1200\n"
        "llamacpp:tokens_predicted_seconds_total 25.0\n"
        "llamacpp:predicted_tokens_seconds 48.0\n"
    )

    class _Odp:
        def __init__(self, tekst):
            self.tekst = tekst.encode()

        def read(self, _n=-1):
            return self.tekst

        def __enter__(self):
            return self

        def __exit__(self, *_a):
            return False

    tryb = ["kernel"]

    class _Otw:
        def open(self, url, timeout=None):
            if tryb[0] == "kernel" and url.endswith("/upstream/qwen4-sc117/metrics"):
                return _Odp(metryki_kernel)
            if tryb[0] == "llama" and url.endswith("/metrics"):
                return _Odp(metryki_llama)
            raise OSError("brak")

    monkeypatch.setattr(L.urllib.request, "build_opener", lambda *_a: _Otw())
    lok = L.Lokalne.__new__(L.Lokalne)
    lok.ustawienie = lambda: {"wlaczony": True, "adres": "http://127.0.0.1:18080/v1"}
    assert lok.metryki_generowania("qwen4-sc117") == {"tokeny": 42440.0, "sekundy": 176.6, "tempo": None}
    tryb[0] = "llama"
    assert lok.metryki_generowania("qwen4-sc117") == {"tokeny": 1200.0, "sekundy": 25.0, "tempo": 48.0}
    tryb[0] = "brak"
    assert lok.metryki_generowania("qwen4-sc117") is None
