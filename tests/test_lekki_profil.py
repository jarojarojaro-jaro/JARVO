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
HERMES_SRC = os.environ.get("JARVO_TEST_HERMES_SRC")
HERMES_PY = os.environ.get("JARVO_HERMES_PYTHON")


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


def _uklad(tmp_path: Path):
    from jarvo import sciezki
    return sciezki.uklad({"JARVO_ROOT": str(tmp_path)})


# ----------------------------------------------------------------------------------------------- 1. lekki_profil + GGUF

def test_lekki_profil_zapewnij_i_idempotentnosc(tmp_path):
    from jarvo import lekki_profil
    u = _uklad(tmp_path)
    u.dane.mkdir(parents=True, exist_ok=True)
    (u.dane / "plugins" / "jarvo-styl").mkdir(parents=True)
    u.stan.mkdir(parents=True, exist_ok=True)
    (u.dane / ".env").write_text("LOCAL_AI_API_KEY=tajny-klucz-123456\n", encoding="utf-8")
    d = {"wlaczony": True, "nazwa": "Local AI", "adres": "http://127.0.0.1:8080/v1", "z_kluczem": True}
    lista = {"qwen3-1-7b": {"context_length": 65536}}

    w1 = lekki_profil.zapewnij(u, d_local_ai=d, lista=lista)
    assert w1["utworzony"] is True
    assert w1["zmieniony"] is True
    kat = u.dane / "profiles" / "jarvo-lekki"
    cfg = yaml.safe_load((kat / "config.yaml").read_text(encoding="utf-8"))
    assert cfg["model"] == {"provider": "local-ai", "default": "qwen3-1-7b"}
    assert cfg["platform_toolsets"]["api_server"] == []
    assert cfg["memory"] == {"memory_enabled": False, "user_profile_enabled": False}
    assert "provider" not in cfg["memory"]
    assert cfg["plugins"] == {"enabled": ["jarvo-styl"], "load_timeout_seconds": lekki_profil.CZAS_LADOWANIA_WTYCZKI_S}
    assert cfg["agent"]["reasoning_effort"] == "none"
    assert cfg["agent"]["environment_probe"] is False
    assert cfg["agent"]["bot_mode_protocol"] is False
    eb = cfg["providers"]["local-ai"]["extra_body"]
    assert eb["max_tokens"] == lekki_profil.MAKS_TOKENOW_ODPOWIEDZI
    assert eb["chat_template_kwargs"] == {"enable_thinking": False}
    assert eb["reasoning_budget"] == 0
    assert cfg["terminal"]["cwd"] == kat.as_posix()
    wt = kat / "plugins" / "jarvo-styl"                            # dowiązanie do wtyczki z <dane>/plugins
    assert wt.is_dir() and wt.resolve() == (u.dane / "plugins" / "jarvo-styl").resolve()

    env1 = (kat / ".env").read_text(encoding="utf-8")
    assert "API_SERVER_KEY=" in env1
    assert "LOCAL_AI_API_KEY=tajny-klucz-123456" in env1
    klucz1 = [l for l in env1.splitlines() if l.startswith("API_SERVER_KEY=")][0]

    # Drugie wywołanie jest idempotentne i nie zmienia API_SERVER_KEY
    w2 = lekki_profil.zapewnij(u, d_local_ai=d, lista=lista)
    assert w2["utworzony"] is False
    assert w2["zmieniony"] is False
    assert klucz1 in (kat / ".env").read_text(encoding="utf-8")

    # Stare dowiązanie jarvo-wiedza z wgrania 223 znika, cel zostaje
    (u.dane / "plugins" / "jarvo-wiedza").mkdir()
    (kat / "plugins" / "jarvo-wiedza").symlink_to(u.dane / "plugins" / "jarvo-wiedza")
    assert lekki_profil.zapewnij(u, d_local_ai=d, lista=lista)["zmieniony"] is True
    assert sorted(p.name for p in (kat / "plugins").iterdir()) == ["jarvo-styl"]
    assert (u.dane / "plugins" / "jarvo-wiedza").is_dir()


def test_lekki_profil_ma_limit_ladowania_wtyczek_jak_build(tmp_path):
    """Profil lekki dostaje to samo `plugins.load_timeout_seconds` co profile z `scripts/build.py` (jedna stała)."""
    from jarvo import lekki_profil
    sys.path.insert(0, str(REPO / "scripts"))
    import build
    u = _uklad(tmp_path)
    cfg = lekki_profil.konfig_dict(u, d_local_ai={"wlaczony": True, "adres": "http://127.0.0.1:8080/v1"}, lista={})
    assert hasattr(lekki_profil, "CZAS_LADOWANIA_WTYCZKI_S")
    assert lekki_profil.CZAS_LADOWANIA_WTYCZKI_S == build.CZAS_LADOWANIA_WTYCZKI_S == 120
    assert cfg["plugins"]["load_timeout_seconds"] == build.CZAS_LADOWANIA_WTYCZKI_S


def test_local_ai_zapisz_chroni_extra_body_lekkiego_i_stan_pomija_lekki(tmp_path, monkeypatch):
    from jarvo import lekki_profil, local_ai, stan, telefon
    u = _uklad(tmp_path)
    (u.dane / "profiles" / "jarvo").mkdir(parents=True)
    (u.dane / "profiles" / "jarvo" / "config.yaml").write_text("model:\n  provider: openai-codex\n  default: gpt-5\n",
                                                               encoding="utf-8")
    lekki_profil.zapewnij(u, d_local_ai={"wlaczony": True, "adres": "http://127.0.0.1:8080/v1"}, lista={})

    wywolane = {}
    def _atrapa_ustaw(_u, klucze):
        wywolane.update(klucze)
        return list(klucze)

    monkeypatch.setattr(telefon, "ustaw_w_profilach", _atrapa_ustaw)
    w = local_ai._zapisz(u, {"wlaczony": True, "nazwa": "Local AI", "adres": "http://127.0.0.1:8080/v1"},
                         {"qwen3-1-7b": {"context_length": 65536}})
    assert "jarvo" in wywolane
    assert lekki_profil.PROFIL not in wywolane
    assert lekki_profil.PROFIL not in w["agenci"]
    cfg_l = yaml.safe_load((u.dane / "profiles" / lekki_profil.PROFIL / "config.yaml").read_text(encoding="utf-8"))
    assert cfg_l["providers"]["local-ai"]["extra_body"]["max_tokens"] == 1024
    assert cfg_l["model"]["default"] == "qwen3-1-7b"

    # stan.czesc_flota nie wymienia jarvo-lekki jako agenta floty
    linie = stan.czesc_flota(u, {}, lambda *_a, **_k: (0, ""), time.time())
    assert not any("jarvo-lekki" in l for l in linie)


def test_metadane_gguf_rozmiar_i_moe(tmp_path):
    from jarvo import lokalny_instalator
    p = tmp_path / "minicpm5.gguf"
    _zapisz_gguf(p, {
        "general.architecture": "minicpm5_moe",
        "general.size_label": "15B-A2.5B",
        "minicpm5_moe.block_count": 28,
        "minicpm5_moe.embedding_length": 2048,
        "minicpm5_moe.attention.head_count": 32,
        "minicpm5_moe.attention.head_count_kv": 2,
        "minicpm5_moe.attention.key_length": 128,
        "minicpm5_moe.attention.value_length": 128,
        "minicpm5_moe.context_length": 524288,
        "minicpm5_moe.expert_count": 160,
        "minicpm5_moe.expert_used_count": 16,
        "minicpm5_moe.expert_feed_forward_length": 1024,
    })
    meta = lokalny_instalator.metadane_gguf(p)
    assert meta["architektura"] == "minicpm5_moe"
    assert meta["rozmiar_etykieta"] == "15B-A2.5B"
    assert meta["eksperci"] == 160
    assert meta["eksperci_aktywni"] == 16
    assert meta["okno_treningu"] == 524288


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


def test_rozmiary_gguf_mlx_i_szacunek(tmp_path):
    from jarvo import lokalny_instalator
    lokalne = _zaladuj_plugin("lokalne")

    gguf_p = tmp_path / "MiniCPM5-15B-A2.5B.gguf"
    _zapisz_gguf(gguf_p, {
        "general.architecture": "minicpm5_moe",
        "general.size_label": "15B-A2.5B",
        "minicpm5_moe.context_length": 524288,
        "minicpm5_moe.expert_count": 160,
        "minicpm5_moe.expert_used_count": 16,
    })
    mlx_dir = tmp_path / "qwen3-1.7b-mlx"
    mlx_dir.mkdir()
    (mlx_dir / "config.json").write_text(json.dumps({
        "num_hidden_layers": 28, "hidden_size": 2048, "num_attention_heads": 16,
        "num_key_value_heads": 8, "head_dim": 128, "intermediate_size": 6144,
        "vocab_size": 151936, "tie_word_embeddings": True, "max_position_embeddings": 40960,
    }), encoding="utf-8")

    odpowiedz = {
        "data": [
            {"id": "minicpm5-alias", "context_length": 262144, "meta": {"n_ctx_train": 524288}},
            {"id": str(mlx_dir)},
            {"id": "custom-qwen-4b", "meta": {"n_ctx": 32768, "n_ctx_train": 131072}},
            {"id": "tajemniczy-serwer", "context_length": 131072},
        ]
    }

    class H(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            raw = json.dumps(odpowiedz).encode("utf-8")
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(raw)))
            self.end_headers()
            self.wfile.write(raw)
        def log_message(self, *_a):
            pass

    srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), H)
    t = threading.Thread(target=srv.serve_forever, daemon=True)
    t.start()
    try:
        port = srv.server_address[1]
        stan = {"argv": ["llama-server", "-m", str(gguf_p), "--alias", "minicpm5-alias"], "kontekst": 262144}
        wynik = lokalne.rozmiary(f"http://127.0.0.1:{port}/v1", stan_uslugi=stan,
                                 metadane_gguf_fn=lokalny_instalator.metadane_gguf)
    finally:
        srv.shutdown()
        srv.server_close()

    # 1. GGUF MoE
    m1 = wynik["minicpm5-alias"]
    assert m1["parametry_mld"] == 15.0
    assert m1["aktywne_mld"] == 2.5
    assert m1["zrodlo"] == "gguf"
    assert m1["szacunek"] is False
    assert m1["okno_uruchomione"] == 262144
    assert m1["okno_treningowe"] == 524288

    # 2. MLX config.json
    m2 = wynik[str(mlx_dir)]
    assert 1.5 <= m2["parametry_mld"] <= 2.0
    assert m2["zrodlo"] == "mlx"
    assert m2["szacunek"] is False
    assert m2["okno_treningowe"] == 40960

    # 3. Nazwa modelu (szacunek) + rozróżnienie n_ctx i n_ctx_train
    m3 = wynik["custom-qwen-4b"]
    assert m3["parametry_mld"] == 4.0
    assert m3["zrodlo"] == "szacunek"
    assert m3["szacunek"] is True
    assert m3["okno_uruchomione"] == 32768
    assert m3["okno_treningowe"] == 131072

    # 4. Nieznany rozmiar
    m4 = wynik["tajemniczy-serwer"]
    assert m4["parametry_mld"] is None
    assert m4["okno_uruchomione"] == 131072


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
    for wybor in ("", "pelny", "lekki"):
        d_okno = lokalne.tryb_dla("qwen3-8b", "custom:local-ai", wybor, {"okno_uruchomione": 32768})
        assert d_okno["powod_kod"] == "lokalny_okno"
        assert "32 768" in d_okno["powod"] and "64 000" in d_okno["powod"]
        assert "32,768" in d_okno["powod_en"] and "64,000" in d_okno["powod_en"]
    for info in ({"okno_treningowe": 40960}, {"okno_uruchomione": 64000, "okno_treningowe": 40960}):
        assert lokalne.tryb_dla("qwen3-8b", "local-ai", "", info)["powod_kod"] != "lokalny_okno"
    assert lokalne.tryb_dla("gpt", "openai", "", {"okno_uruchomione": 8192})["powod_kod"] == "chmura"
    # Nieznany rozmiar -> pełny + zdanie w panelu
    d_niezn = lokalne.tryb_dla("llama-swap-card", "local-ai", "", {"okno_uruchomione": 131072})
    assert d_niezn["tryb"] == "pelny"
    assert d_niezn["nieznany_rozmiar"] is True
    assert "Nie znam rozmiaru" in d_niezn["powod"]
    # Ręczny pełny na małym modelu -> wygrywa, bez ostrzeżenia (297/2)
    d_reczny_p = lokalne.tryb_dla("qwen3-1-7b", "local-ai", "pelny",
                                  {"parametry_mld": 1.7, "aktywne_mld": 1.7, "okno_uruchomione": 65536})
    assert d_reczny_p["tryb"] == "pelny"
    assert d_reczny_p["zrodlo"] == "reczny"
    assert "tokenów" not in d_reczny_p["powod"] and "ostrzezenie" not in d_reczny_p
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
        zly = db.utworz_watek(tytul="Za małe okno", koordynator="jarvo", czat=True)
        wpis = db.dodaj_wpis(zly["id"], rodzaj="wlasciciel", tekst="test", tresc="test", adresaci=["jarvo"])
        p = rej.zlec(watek_id=zly["id"], wpis_id=wpis["id"], agent="jarvo", prosba="test", czat=True)
        db.zmien_przebieg(p["id"], stan="wysylanie")
        dobry = tryb_akt.copy()
        tryb_akt.update(_zaladuj_plugin("lokalne").tryb_dla("qwen3", "local-ai", "lekki", {"okno_uruchomione": 8192}))
        await rej._wyslij(p["id"])
        wynik = db.przebieg(p["id"])
        assert wynik["stan"] == "blad" and wynik["blad"]["kod"] == "lokalny_okno"
        assert not utworzone_sesje and not wyslane
        tryb_akt.clear()
        tryb_akt.update(dobry)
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

        # /tryb pelny na małym modelu -> zapis bez ostrzeżenia
        r1 = await wyk.wykonaj(k, "tryb", "pelny")
        assert r1.ok is True
        assert przebiegi.tryb_czlonka(db, w["id"], "jarvo") == "pelny"
        assert r1.dane()["wynik"] == "Pełny Jarvo włączony od następnej wiadomości."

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


POMIAR_LEKKIEGO = r"""
import json
from hermes_cli.prompt_size import _build_inspection_agent
from hermes_cli.config import load_config
from tools.toolsets import _get_platform_tools
from agent.system_prompt import build_system_prompt_parts

agent = _build_inspection_agent("api_server")
czesci = build_system_prompt_parts(agent)
prompt = "\n\n".join(c for c in czesci.values() if c)
print("WYNIK " + json.dumps({"zestawy": sorted(_get_platform_tools(load_config(), "api_server")),
                             "narzedzia": len(agent.tools), "prompt": prompt}))
"""


@pytest.mark.skipif(not (HERMES_SRC and HERMES_PY), reason="ustaw JARVO_TEST_HERMES_SRC i JARVO_HERMES_PYTHON")
def test_pomiar_promptu_lekkiego_ponizej_2000_tokenow(tmp_path):
    """Osobny interpreter Hermesa, bez wtyczek i modułów wczytanych w innych próbach."""
    from jarvo import lekki_profil
    u = _uklad(tmp_path)
    lekki_profil.zapewnij(u, d_local_ai={"wlaczony": True, "adres": "http://127.0.0.1:8080/v1"},
                          lista={"qwen3-1-7b": {"context_length": 65536}})
    kat = lekki_profil.katalog(u)
    env = {k: v for k, v in os.environ.items() if not k.endswith(("_API_KEY", "_TOKEN"))}
    env.update(HERMES_HOME=str(kat), HOME=str(tmp_path), PYTHONPATH=str(Path(HERMES_SRC).resolve()), PYTHONUTF8="1")
    wyjscie = subprocess.run([HERMES_PY, "-c", POMIAR_LEKKIEGO], cwd=kat, env=env, capture_output=True,
                             text=True, encoding="utf-8", timeout=300, check=True).stdout
    wynik = json.loads(next(l for l in wyjscie.splitlines() if l.startswith("WYNIK "))[len("WYNIK "):])
    assert wynik["zestawy"] == [] and wynik["narzedzia"] == 0
    calosc = wynik["prompt"]
    assert lekki_profil.SOUL.strip() in calosc
    szac_tok = (len(calosc) + 3) // 4
    assert szac_tok < 1000
    assert "AGENTS.md" not in calosc


def test_lekki_profil_env_chroni_acl_na_windows(tmp_path, monkeypatch):
    """Regresja E (Windows): plik `profiles/jarvo-lekki/.env` dostaje ochronę `przenosne.chron` również na Windows,
    i to zanim trafi do niego klucz."""
    from jarvo import lekki_profil, przenosne
    katalog = tmp_path / "jarvo-lekki"
    katalog.mkdir(parents=True, exist_ok=True)
    plik = katalog / ".env"
    chronione: list[tuple[Path, bytes, bool | None]] = []
    monkeypatch.setattr(przenosne, "WINDOWS", True)
    monkeypatch.setattr(przenosne, "chron", lambda p, katalog=None: chronione.append((p.parent, p.read_bytes(), p.is_dir())))
    lekki_profil._zapisz_jesli_inny(plik, "API_SERVER_KEY=abc\n", tryb=0o600)
    assert chronione == [(katalog, b"", False)] and plik.read_text(encoding="utf-8") == "API_SERVER_KEY=abc\n"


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
