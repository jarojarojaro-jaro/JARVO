"""Testy lokalnego REACTOR-a (`hq/plugin/reaktor_lokalny.py`): parser dziennika llama-server, /slots i praca bez /proc."""
from __future__ import annotations

import http.server
import json
import pathlib
import socketserver
import threading

from conftest import load_script

REPO = pathlib.Path(__file__).resolve().parents[1]
RL = load_script("hq/plugin/reaktor_lokalny.py", "jarvo_test_reaktor_lokalny")


def test_reaktor_lokalny_nie_uzywa_proc():
    """Moduł lokalnego REACTOR-a musi działać przenośnie na Linuksie, macOS i Windows bez czytania `/proc`."""
    zrodlo = (REPO / "hq" / "plugin" / "reaktor_lokalny.py").read_text(encoding="utf-8")
    assert '"/proc' not in zrodlo and "'/proc" not in zrodlo


def test_llama_log_parsuje_prefill_decode_i_rotacje(tmp_path):
    """Parser dziennika `llama-server` b13077 wyciąga fazę, tokeny promptu, szacowaną pełną długość promptu,
    postęp, ETA oraz prędkość generowania i obsługuje rotację pliku."""
    zegar_t = [100.0]
    log_plik = tmp_path / "llama-server.log"
    ll = RL.LlamaLog(log_plik, zegar=lambda: zegar_t[0])

    log_plik.write_text(
        "srv  load_model: loading model '/models/Qwen3-4B-Q4_K_M.gguf'\n"
        "slot launch_slot_: id  0 | task 7 | processing task\n",
        encoding="utf-8",
    )
    ll.poll()
    assert ll.model == "Qwen3-4B-Q4_K_M"
    assert ll.phase == "prefill"

    # pierwsza linia postępu prefillu (jak w llama-server b13077)
    zegar_t[0] = 115.0
    with open(log_plik, "a", encoding="utf-8") as f:
        f.write("slot update_slots: id  0 | task 7 | prompt processing, n_tokens =  12400, progress = 0.27, t =  15.20 s / 815.79 tokens per second\n")
    ll.poll()
    n, tot, prog = ll.prefill_stan()
    assert ll.phase == "prefill"
    assert n == 12400 and prog == 0.27 and tot is not None and 45000 <= tot <= 47000
    assert ll.live_prefill() == 815.79
    assert ll.eta_left() is not None and ll.eta_left() > 0

    # druga linia postępu: szacunek całkowitej liczby tokenów i ETA ze zbocza
    zegar_t[0] = 130.0
    with open(log_plik, "a", encoding="utf-8") as f:
        f.write("slot update_slots: id  0 | task 7 | prompt processing, n_tokens =  24800, progress = 0.54, t =  30.40 s / 815.79 tokens per second\n")
    ll.poll()
    n2, tot2, prog2 = ll.prefill_stan()
    assert n2 == 24800 and prog2 == 0.54 and tot2 is not None and 45000 <= tot2 <= 47000

    # przejście w generowanie (decode) i zamknięcie slotu
    zegar_t[0] = 140.0
    with open(log_plik, "a", encoding="utf-8") as f:
        f.write("slot print_timing: id  0 | task 7 | n_gen =     42, tg =  12.50 t/s, tg_3s =  13.20 t/s\n")
    ll.poll()
    assert ll.phase == "decode" and ll.n_generated() == 42 and ll.live_rate() == 13.20

    zegar_t[0] = 145.0
    with open(log_plik, "a", encoding="utf-8") as f:
        f.write("slot print_timing: id  0 | task 7 | prompt eval time =  40000.00 ms / 46000 tokens ( 0.87 ms per token, 1150.00 tokens per second)\n")
        f.write("slot print_timing: id  0 | task 7 | eval time =  3200.00 ms / 42 tokens ( 76.19 ms per token, 13.12 tokens per second)\n")
        f.write("slot      release: id  0 | task 7 | stop processing\n")
    ll.poll()
    assert ll.phase == "idle" and ll.last_prompt == 1150.0 and ll.last_prompt_n == 46000 and ll.last_eval == 13.12

    # rotacja/ucięcie pliku: odczyt od początku bez błędu
    log_plik.write_text("srv  load_model: loading model '/models/Qwen3-1.7B-Q4_K_M.gguf'\n", encoding="utf-8")
    ll.poll()
    assert ll.model == "Qwen3-1.7B-Q4_K_M"


def test_reaktor_lokalny_z_prawdziwym_serwerem_slots_i_po_zatrzymaniu(tmp_path):
    """Zadanie A3/A4: `ReaktorLokalny.odczyt()` rozmawia z prawdziwym serwerem HTTP `/slots` na 127.0.0.1 i czyta
    `<stan>/logs/llama-server.log`; gdy serwer stanie, zwraca `ok: False, lokalny: True, moze_uruchomic: True`."""
    stan_dir = tmp_path / "stan"
    log_dir = stan_dir / "logs"
    log_dir.mkdir(parents=True)
    log_plik = log_dir / "llama-server.log"
    binarka = tmp_path / "llama-server"
    binarka.write_text("#!/bin/sh\n", encoding="utf-8")

    odpowiedz = {"slots": [{"id": 0, "id_task": 3, "is_processing": True, "next_token": [{"n_decoded": 0}]}]}

    class _Handler(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            if self.path == "/slots":
                b = json.dumps(odpowiedz["slots"]).encode("utf-8")
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.end_headers()
                self.wfile.write(b)
                return
            self.send_response(404)
            self.end_headers()

        def log_message(self, *_a):
            pass

    class _Srv(socketserver.ThreadingTCPServer):
        allow_reuse_address = True

    srv = _Srv(("127.0.0.1", 0), _Handler)
    port = srv.server_address[1]
    watek = threading.Thread(target=srv.serve_forever, daemon=True)
    watek.start()
    try:
        (stan_dir / "llama-server.json").write_text(json.dumps({
            "wlaczony": True, "host": "127.0.0.1", "port": port, "binarka": str(binarka),
            "argv": [str(binarka), "--port", str(port), "--log-file", str(log_plik)],
            "log_plik": str(log_plik), "model_id": "qwen3-4b", "nazwa": "Qwen3 4B",
        }), encoding="utf-8")
        log_plik.write_text(
            "slot launch_slot_: id  0 | task 3 | processing task\n"
            "slot update_slots: id  0 | task 3 | prompt processing, n_tokens =  12400, progress = 0.27, t =  15.20 s / 815.79 tokens per second\n",
            encoding="utf-8",
        )
        reaktor = RL.ReaktorLokalny(stan_dir=stan_dir, min_odstep=0.0)
        d1 = reaktor.odczyt()
        assert d1["ok"] is True and d1["lokalny"] is True
        assert d1["gpu"] == {} and d1["io"] == {}
        assert d1["llm"]["phase"] == "prefill"
        assert d1["llm"]["prefill_n"] == 12400
        assert d1["llm"]["prefill_total"] is not None and d1["llm"]["prefill_total"] > 40000
        assert d1["llm"]["swap"] == [{"id": "qwen3-4b", "name": "Qwen3 4B", "state": "ready"}]

        # przejście w decode na /slots
        odpowiedz["slots"] = [{"id": 0, "id_task": 3, "is_processing": True, "next_token": [{"n_decoded": 15}]}]
        d2 = reaktor.odczyt()
        assert d2["ok"] is True and d2["llm"]["phase"] == "decode" and d2["llm"]["n_gen"] == 15
        assert d2["llm"]["zapytania"] == 1
        # drugie zapytanie na tym samym serwerze (np. omp obok Jarva): panel wie, że postęp nie jest jednoznaczny
        odpowiedz["slots"] = odpowiedz["slots"] + [{"id": 1, "id_task": 4, "is_processing": True, "next_token": [{}]}]
        assert reaktor.odczyt()["llm"]["zapytania"] == 2
    finally:
        srv.shutdown()
        srv.server_close()

    # serwer zatrzymany: czytelny stan OFF z informacją o możliwości uruchomienia
    d_off = reaktor.odczyt()
    assert d_off["ok"] is False and d_off["lokalny"] is True
    assert d_off["moze_uruchomic"] is True and d_off["model"] == "Qwen3 4B"


_MAC_LOG_OOM_START = (
    "E ggml_metal_synchronize: error: command buffer 0 failed with status 5\n"
    "E error: Insufficient Memory (00000008:kIOGPUCommandBufferCallbackErrorOutOfMemory)\n"
    "load_model: initializing, n_slots = 1, n_ctx_slot = 262144\n"
    "main: model loaded\n"
)
_MAC_LOG_BACKEND_ERROR = (
    "E ggml_metal_graph_compute: backend is in error state from a previous command buffer failure - "
    "recreate the backend to recover\n"
    "decode: Compute error\n"
)


def test_a2_reaktor_stara_instalacja_bez_log_file_i_stan_bledu_backendu(tmp_path):
    """Zadanie A2 pkt 5: stara instalacja bez `--log-file` (log w `<logi>/llama.log`) i nowa (`--log-file`) obie dają
    odczyt, a `backend is in error state` / `Insufficient Memory` pokazuje fazę `error`, nigdy fałszywe `idle`."""
    stan_dir = tmp_path / "stan"
    logi_dir = tmp_path / "logi"
    stan_dir.mkdir()
    logi_dir.mkdir()
    binarka = tmp_path / "llama-server"
    binarka.write_text("#!/bin/sh\n", encoding="utf-8")

    # 1) stara instalacja z Maca: brak `--log-file` w argv, dziennik w `<logi>/llama.log`, /slots odpowiada idle
    (stan_dir / "llama-server.json").write_text(json.dumps({
        "wlaczony": True, "host": "127.0.0.1", "port": 8080, "binarka": str(binarka),
        "argv": [str(binarka), "--host", "127.0.0.1", "--port", "8080", "-m", "MiniCPM5-IQ3_XXS.gguf",
                 "-ngl", "99", "-fa", "on", "-np", "1", "--jinja", "-c", "262144", "--metrics"],
        "model_id": "MiniCPM5-15B-A2.5B-Uncensored-GGUF", "nazwa": "MiniCPM5-15B-A2.5B-Uncensored-GGUF",
    }), encoding="utf-8")
    llama_log = logi_dir / "llama.log"
    llama_log.write_text(
        "=== 2026-12-10 21:00:00 nadzorca: start llama ===\n"
        + _MAC_LOG_OOM_START
        + _MAC_LOG_BACKEND_ERROR,
        encoding="utf-8",
    )

    slots_idle = [{"id": 0, "id_task": 0, "is_processing": False, "next_token": [{"n_decoded": 0}]}]
    reaktor = RL.ReaktorLokalny(
        stan_dir=stan_dir, logi_dir=logi_dir, min_odstep=0.0,
        http_get=lambda _h, _p, sc, _t: (200, slots_idle) if sc == "/slots" else (404, None),
    )
    odczyt = reaktor.odczyt()
    assert odczyt["ok"] is True and odczyt["lokalny"] is True and odczyt["moze_uruchomic"] is True
    assert odczyt["llm"]["phase"] == "error"
    assert "backend is in error state" in odczyt["llm"]["error"] or "Compute error" in odczyt["llm"]["error"]
    assert odczyt["llm"]["swap"][0]["state"] == "error"

    # po restarcie nadzorcy i udanym dekodowaniu faza wraca z error do decode/idle
    with open(llama_log, "a", encoding="utf-8") as f:
        f.write(
            "=== 2026-12-10 21:05:00 nadzorca: start llama ===\n"
            "slot print_timing: id  0 | task 1 | n_gen =     12, tg =  18.50 t/s, tg_3s =  19.00 t/s\n"
        )
    odczyt_ok = reaktor.odczyt()
    assert odczyt_ok["ok"] is True and odczyt_ok["llm"]["phase"] != "error"
    assert "error" not in odczyt_ok["llm"]

    # 2) nowa instalacja z `--log-file`: błąd zapisany do `<stan>/logs/llama-server.log` albo stderr `<logi>/llama.log`
    nowy_log = stan_dir / "logs" / "llama-server.log"
    nowy_log.parent.mkdir(parents=True, exist_ok=True)
    nowy_log.write_text(_MAC_LOG_OOM_START, encoding="utf-8")
    (stan_dir / "llama-server.json").write_text(json.dumps({
        "wlaczony": True, "host": "127.0.0.1", "port": 8080, "binarka": str(binarka),
        "argv": [str(binarka), "--host", "127.0.0.1", "--port", "8080", "-m", "MiniCPM5-IQ3_XXS.gguf",
                 "--log-file", str(nowy_log), "-c", "131072", "-ctk", "q4_0", "-ctv", "q4_0"],
        "log_plik": str(nowy_log), "model_id": "MiniCPM5", "nazwa": "MiniCPM5",
    }), encoding="utf-8")
    reaktor2 = RL.ReaktorLokalny(
        stan_dir=stan_dir, logi_dir=logi_dir, min_odstep=0.0,
        http_get=lambda _h, _p, sc, _t: (200, slots_idle) if sc == "/slots" else (404, None),
    )
    odczyt2 = reaktor2.odczyt()
    assert odczyt2["ok"] is True and odczyt2["llm"]["phase"] == "error"
    assert "Insufficient Memory" in odczyt2["llm"]["error"] or "command buffer" in odczyt2["llm"]["error"]


def test_reaktor_mlx_bez_slots_prefill_decode_i_statystyki(tmp_path):
    """Punkt 5 (Zadanie B): REACTOR dla serwera MLX bez `/slots`, faza i postęp z `Prompt processing progress: a/b`,
    przejście do generowania, statystyki z `/v1/chat/completions` oraz wykrywanie błędu Metal."""
    stan = tmp_path / "stan"
    logi = tmp_path / "logi"
    stan.mkdir()
    logi.mkdir()
    log_mlx = stan / "logs" / "mlx-server.log"
    log_mlx.parent.mkdir(parents=True)
    log_mlx.write_text(
        "2026-12-10 22:00:00,100 - INFO - Starting httpd at 127.0.0.1 on port 8091...\n",
        encoding="utf-8",
    )
    py_fake = tmp_path / "python"
    py_fake.write_text("#!/bin/sh\n", encoding="utf-8")
    (stan / "llama-server.json").write_text(json.dumps({
        "wlaczony": True,
        "silnik": "mlx",
        "backend": "mlx",
        "binarka": str(py_fake),
        "argv": [str(py_fake), "-u", "-m", "mlx_lm", "server", "--model", "/models/qwen", "--port", "8091"],
        "host": "127.0.0.1",
        "port": 8091,
        "adres": "http://127.0.0.1:8091/v1",
        "log_plik": str(log_mlx),
        "model_id": "Qwen3-8B-4bit",
        "nazwa": "Qwen3-8B-4bit",
    }), encoding="utf-8")

    sciezki_http = []

    def fake_http(_host, _port, sciezka, _timeout):
        sciezki_http.append(sciezka)
        if sciezka == "/v1/models":
            return 200, {"object": "list", "data": [{"id": "/models/qwen", "object": "model"}]}
        return 404, None

    t = [100.0]
    r = RL.ReaktorLokalny(stan_dir=stan, logi_dir=logi, http_get=fake_http, zegar=lambda: t[0], min_odstep=0.0)
    o0 = r.odczyt()
    assert o0["ok"] is True and o0["llm"]["backend"] == "mlx-lm" and o0["llm"]["phase"] == "idle"
    assert "/slots" not in sciezki_http and "/v1/models" in sciezki_http

    # prefill z postępem (2048/24576 -> 4096/24576 w 2 s = 1024 tok/s)
    t[0] = 101.0
    with open(log_mlx, "a", encoding="utf-8") as f:
        f.write("2026-12-10 22:00:05,000 - INFO - Prompt Cache: 0 sequences, 0.00 GB\n")
        f.write("2026-12-10 22:00:07,000 - INFO - Prompt processing progress: 2048/24576\n")
    o1 = r.odczyt()
    assert o1["llm"]["phase"] == "prefill"
    assert o1["llm"]["prefill_n"] == 2048 and o1["llm"]["prefill_total"] == 24576
    assert o1["llm"]["pp"] == 1024.0 and o1["llm"]["eta"] == 22.0

    t[0] = 103.0
    with open(log_mlx, "a", encoding="utf-8") as f:
        f.write("2026-12-10 22:00:09,000 - INFO - Prompt processing progress: 4096/24576\n")
    o2 = r.odczyt()
    assert o2["llm"]["phase"] == "prefill" and o2["llm"]["prefill_n"] == 4096 and o2["llm"]["pp"] == 1024.0

    # linia 24/25 dokładnie jak z Maca właściciela (krótki prompt, bez daty)
    t[0] = 104.0
    with open(log_mlx, "a", encoding="utf-8") as f:
        f.write("INFO - Prompt processing progress: 24/25\n")
    o3 = r.odczyt()
    assert o3["llm"]["phase"] == "prefill" and o3["llm"]["prefill_n"] == 24 and o3["llm"]["prefill_total"] == 25

    # po 2 s bez kolejnych linii prefill (24/25 = ostatni token) przechodzi w decode
    t[0] = 106.0
    o4 = r.odczyt()
    assert o4["llm"]["phase"] == "decode"

    # statystyki z `/v1/chat/completions` uzupełniają last_eval i wracają do idle
    t[0] = 109.0
    r.zglos_odpowiedz(prompt_tokens=24576, completion_tokens=120, czas_s=3.0)
    o5 = r.odczyt()
    assert o5["llm"]["phase"] == "idle" and o5["llm"]["last_eval"] == 40.0 and o5["llm"]["n_gen"] == 120

    # awaria wątku generowania MLX / brak pamięci Metal -> faza error
    t[0] = 110.0
    with open(log_mlx, "a", encoding="utf-8") as f:
        f.write("2026-12-10 22:00:20,000 - ERROR - mlx_lm.server generation thread died: Insufficient Memory\n")
    o6 = r.odczyt()
    assert o6["llm"]["phase"] == "error" and "Insufficient Memory" in o6["llm"]["error"]
    assert "/slots" not in sciezki_http



def test_pisanie_mlx_z_tekstu_tury_lokalnej():
    """11.12 Mac: REACTOR przy MLX pokazywał IDLE i 0 t/s w trakcie pisania, bo mlx_lm server nie loguje tokenów;
    faza i tempo pisania biorą się z tekstu tury na modelu lokalnym (ok. 4 znaki na token)."""
    st = {}
    llm = {"backend": "mlx-lm", "phase": "idle", "tok": 0.0}
    RL.pisanie_z_tekstu(llm, st, 100.0, "p1", 40)
    assert llm["phase"] == "decode" and llm["n_gen"] == 10
    llm = {"backend": "mlx-lm", "phase": "idle", "tok": 0.0}
    RL.pisanie_z_tekstu(llm, st, 102.0, "p1", 240)
    assert llm["phase"] == "decode" and llm["n_gen"] == 60 and llm["tok"] == 25.0 and llm["tok_szacunek"]
    llm = {"backend": "mlx-lm", "phase": "idle", "tok": 0.0}          # tekst stoi: model skończył albo czeka
    RL.pisanie_z_tekstu(llm, st, 106.0, "p1", 240)
    assert llm["phase"] == "idle"
    llm = {"backend": "mlx-lm", "phase": "prefill"}                     # czytanie instrukcji zostaje czytaniem
    RL.pisanie_z_tekstu(llm, st, 107.0, "p1", 300)
    assert llm["phase"] == "prefill"
    llm = {"backend": "llama-server", "phase": "idle"}                  # llama-server ma własne liczby z /slots
    RL.pisanie_z_tekstu(llm, st, 108.0, "p1", 400)
    assert llm["phase"] == "idle"
    llm = {"backend": "mlx-lm", "phase": "idle"}
    RL.pisanie_z_tekstu(llm, st, 109.0, "", 0)
    assert llm["phase"] == "idle" and st["pid"] == ""


def test_mlx_dlugie_czytanie_nie_miga_idle():
    """11.12 Mac M1: pełny Jarvo (37 908 tokenów) logował postęp co 2048 tokenów co 21 do 137 s, a REACTOR po 10 s bez
    linii pokazywał IDLE; między wpisami czytanie trwa, więc faza zostaje PREFILL, a po 3 odstępach bez wpisu IDLE."""
    t = [0.0]
    ll = RL.LlamaLog(None, zegar=lambda: t[0])
    ll._line(b"2026-12-11 00:51:35,872 - INFO - Prompt processing progress: 0/37908", True)
    t[0] = 21.0
    ll._line(b"2026-12-11 00:51:57,169 - INFO - Prompt processing progress: 2048/37908", True)
    t[0] = 45.0
    ll._line(b"2026-12-11 00:52:21,185 - INFO - Prompt processing progress: 4096/37908", True)
    for t[0] in (56.0, 80.0, 110.0):
        assert ll.phase == "prefill" and ll.live_prefill() > 0
    t[0] = 45.0 + 61.0 + 3 * 24.0
    assert ll.phase == "idle"


def test_mlx_postep_czytania_plynny_miedzy_meldunkami():
    """11.12 właściciel: postęp skakał co 2048 tokenów (co ok. 25 s); między meldunkami liczba rośnie z tempa
    czytania, nigdy do końca promptu, a nowy meldunek ustawia ją na prawdziwą wartość."""
    t = [0.0]
    ll = RL.LlamaLog(None, zegar=lambda: t[0])
    ll._line(b"2026-12-11 12:00:00,000 - INFO - Prompt processing progress: 0/1000", True)
    t[0] = 2.0
    ll._line(b"2026-12-11 12:00:02,000 - INFO - Prompt processing progress: 200/1000", True)   # 100 t/s
    t[0] = 3.0
    assert ll.prefill_stan()[0] == 300
    t[0] = 4.5
    n, tot, p = ll.prefill_stan()
    assert (n, tot) == (450, 1000) and abs(p - 0.45) < 1e-9
    t[0] = 30.0
    assert ll.prefill_stan()[0] == 999                                  # bez meldunku końca nie pokazuje 100%
    t[0] = 6.0
    ll._line(b"2026-12-11 12:00:06,000 - INFO - Prompt processing progress: 600/1000", True)
    assert ll.prefill_stan()[0] == 600


def test_reaktor_rozpoznaje_nowy_uruchamiacz_mlx_serwer(tmp_path):
    """Zadanie D: `ReaktorLokalny` rozpoznaje serwer MLX uruchamiany przez `jarvo/mlx_serwer.py` nawet bez jawnego
    pola `silnik` w stanie usługi, nie pyta `/slots` i zgłasza backend `mlx-lm`."""
    stan = tmp_path / "stan"
    logi = tmp_path / "logi"
    stan.mkdir()
    logi.mkdir()
    py_fake = tmp_path / "python"
    py_fake.write_text("#!/bin/sh\n", encoding="utf-8")
    (stan / "llama-server.json").write_text(json.dumps({
        "wlaczony": True,
        "binarka": str(py_fake),
        "argv": [str(py_fake), "-u", "/app/jarvo/mlx_serwer.py", "--model", "/models/nanbeige",
                 "--host", "127.0.0.1", "--port", "8091", "--prompt-cache-size", "1", "--kv-bits", "4"],
        "host": "127.0.0.1",
        "port": 8091,
        "adres": "http://127.0.0.1:8091/v1",
        "model_id": "nanbeige",
    }), encoding="utf-8")
    sciezki_http: list[str] = []

    def fake_http(_host, _port, sciezka, _timeout):
        sciezki_http.append(sciezka)
        if sciezka == "/v1/models":
            return 200, {"object": "list", "data": [{"id": "/models/nanbeige", "object": "model"}]}
        return 404, None

    r = RL.ReaktorLokalny(stan_dir=stan, logi_dir=logi, http_get=fake_http, min_odstep=0.0)
    odp = r.odczyt()
    assert odp["ok"] is True and odp["llm"]["backend"] == "mlx-lm"
    assert "/slots" not in sciezki_http and "/v1/models" in sciezki_http


def test_prefill_zmierzony_do_decyzji_trybu(monkeypatch):
    """11.12 JARO: tryb auto bierze zmierzone czytanie modelu lokalnego; rozgrzewka (32 tokeny) nie jest pomiarem."""
    r = RL.ReaktorLokalny.__new__(RL.ReaktorLokalny)
    odczyt = {"llm": {"last_prompt": 1200.0, "last_prompt_n": 32}}
    monkeypatch.setattr(r, "odczyt", lambda: odczyt)
    assert r.prefill_zmierzony() is None
    odczyt["llm"]["last_prompt_n"] = 667
    assert r.prefill_zmierzony() == 1200.0
    odczyt["llm"] = {}
    assert r.prefill_zmierzony() is None
    # 12.12 audyt: pomiar należy do modelu i serwera tego komputera, nie do każdego modelu `local-ai`
    odczyt["llm"] = {"last_prompt": 900.0, "last_prompt_n": 4000, "model_id": "/Users/j/models/hf/barozp--Nanbeige4.3-3B-MLX",
                     "model": "Nanbeige"}
    r._ost_serwer = ("127.0.0.1", 8091)
    assert r.prefill_zmierzony("qwen4-sc117", "http://127.0.0.1:18080/v1") is None       # Qwen na GPU przez tunel
    assert r.prefill_zmierzony("nanbeige4.3-3b-mlx", "http://127.0.0.1:18080/v1") is None  # ten model, inna maszyna
    assert r.prefill_zmierzony("inna-nazwa", "http://localhost:8091/v1") is None          # ten serwer, inny model
    assert r.prefill_zmierzony("nanbeige4.3-3b-mlx", "http://localhost:8091/v1") == 900.0
    assert r.prefill_zmierzony("nanbeige4.3-3b-mlx") == 900.0 and r.prefill_zmierzony() == 900.0
    odczyt["llm"] = {"last_prompt": 900.0, "last_prompt_n": 4000}                          # log bez nazwy modelu
    assert r.prefill_zmierzony("nanbeige4.3-3b-mlx", "http://localhost:8091/v1") == 900.0


def test_reaktor_resetuje_mlx_mode_i_last_prompt_po_zmianie_silnika_oraz_wygasza_stary_log_mlx(tmp_path):
    """Regresja E: przełączenie z MLX na llama-server musi wyzerować `mlx_mode` i stare `last_prompt`, stary
    urwany log MLX nie może wisieć w `prefill`, a błąd Vulkan OOM daje fazę `error`."""
    import os
    import time
    stan = tmp_path / "stan"
    logi = tmp_path / "logi"
    stan.mkdir()
    logi.mkdir()
    py_fake = tmp_path / "python"
    py_fake.write_text("#!/bin/sh\n", encoding="utf-8")

    # 1. Stary log MLX (mtime sprzed godziny) z urwanym prefill nie może wisieć w `prefill`
    log_mlx = logi / "llama.log"
    log_mlx.write_text(
        "INFO - Prompt processing progress: 2048/37908\n",
        encoding="utf-8",
    )
    stary_czas = time.time() - 3600.0
    os.utime(log_mlx, (stary_czas, stary_czas))
    (stan / "llama-server.json").write_text(json.dumps({
        "wlaczony": True, "silnik": "mlx", "binarka": str(py_fake),
        "argv": [str(py_fake), "-u", "/app/jarvo/mlx_serwer.py", "--port", "8091"],
        "host": "127.0.0.1", "port": 8091, "log_plik": str(log_mlx), "model_id": "nanbeige",
    }), encoding="utf-8")

    def fake_http(_host, _port, sciezka, _timeout):
        if sciezka == "/v1/models":
            return 200, {"data": [{"id": "nanbeige"}]}
        if sciezka == "/slots":
            return 200, []
        return 404, None

    r = RL.ReaktorLokalny(stan_dir=stan, logi_dir=logi, http_get=fake_http, min_odstep=0.0)
    o_stary = r.odczyt()
    assert o_stary["llm"]["backend"] == "mlx-lm"
    assert o_stary["llm"]["phase"] == "idle"

    # zapisujemy pomiar prefill na MLX, a następnie przełączamy usługę na llama.cpp z innym plikiem logu
    r.log.last_prompt = 150.0
    r.log.last_prompt_n = 2000
    log_llama = stan / "logs" / "llama-server.log"
    log_llama.parent.mkdir(parents=True)
    log_llama.write_text("ggml_vulkan: ErrorOutOfDeviceMemory\n", encoding="utf-8")
    (stan / "llama-server.json").write_text(json.dumps({
        "wlaczony": True, "silnik": "llama", "binarka": str(py_fake),
        "argv": [str(py_fake), "--port", "8080", "--log-file", str(log_llama)],
        "host": "127.0.0.1", "port": 8080, "log_plik": str(log_llama), "model_id": "qwen3-4b",
    }), encoding="utf-8")
    o_llama = r.odczyt()
    assert o_llama["llm"]["backend"] == "llama-server"
    assert o_llama["llm"]["last_prompt"] is None
    assert o_llama["llm"]["phase"] == "error"


def test_pisanie_mlx_nie_mutuje_cache_i_ignoruje_zakonczone_dzienniki(monkeypatch):
    """Regresja E: `_pisanie_mlx` nie mutuje buforowanego słownika `odczyt()`, pomija zakończone dzienniki
    (`koniec_at != None`) i rozpoznaje dostawcę `custom:local-ai`."""
    import time
    import types
    kod = (REPO / "hq" / "plugin" / "plugin_api.py").read_text(encoding="utf-8")
    start = kod.index("_MLX_PISANIE:")
    koniec = kod.index("# --------------------------------------------------------------------------- czat")
    ns: dict[str, object] = {
        "Any": object, "Mapping": dict, "time": time,
        "roz": types.SimpleNamespace(reaktor_lokalny=RL),
    }
    dzienniki = {
        "p_koniec": types.SimpleNamespace(tekst="stary tekst po koncu", koniec_at=123.0),
        "p_aktywny": types.SimpleNamespace(tekst="nowa odpowiedz " * 10, koniec_at=None),
    }
    rej = types.SimpleNamespace(
        _dzienniki=dzienniki,
        db=types.SimpleNamespace(przebieg=lambda pid: {"id": pid}),
        _dostawca_przebiegu=lambda p: "custom:local-ai",
    )
    ns["_silnik"] = lambda: types.SimpleNamespace(rejestr=rej)
    exec(kod[start:koniec], ns)
    fn = ns["_pisanie_mlx"]

    oryg = {"ok": True, "llm": {"backend": "mlx-lm", "phase": "idle", "tok": 0.0}}
    wyn = fn(oryg)
    assert wyn["llm"]["phase"] == "decode"
    assert oryg["llm"]["phase"] == "idle", "nie wolno mutować buforowanego wyniku odczyt()"

    # po zakończeniu aktywnego dziennika zakończony wpis w _dzienniki nie podtrzymuje decode
    dzienniki["p_aktywny"].koniec_at = 456.0
    wyn2 = fn(oryg)
    assert wyn2["llm"]["phase"] == "idle"


def test_mlx_po_otwarciu_panelu_faza_z_daty_zdarzenia_a_lista_modeli_co_5_s(tmp_path):
    """12.12 Mac: po otwarciu panelu REACTOR pokazywał PREFILL czytania przerwanego o 08:27, bo wiek liczył z daty
    pliku, który rósł od zapytań GET /v1/models (166 na minutę). Faza po pierwszym odczycie liczy się z daty linii
    zdarzenia, a lista modeli idzie do serwera najwyżej co 5 s (co sekundę, gdy serwer nie odpowiada)."""
    import datetime as _dt
    import time
    stan, logi = tmp_path / "stan", tmp_path / "logi"
    stan.mkdir()
    logi.mkdir()
    log = logi / "llama.log"

    def data(sek_temu: float) -> str:
        return _dt.datetime.fromtimestamp(time.time() - sek_temu).strftime("%Y-%m-%d %H:%M:%S,000")

    get = '127.0.0.1 - - [12/Dec/2026 14:00:0{}] "GET /v1/models HTTP/1.1" 200 -\n'
    log.write_text(f"{data(20000)} - INFO - Prompt processing progress: 6144/35514\n"
                   f"{data(19980)} - INFO - Prompt processing progress: 8192/35514\n"
                   + "".join(get.format(i % 10) for i in range(500)), encoding="utf-8")
    (stan / "llama-server.json").write_text(json.dumps({
        "wlaczony": True, "silnik": "mlx", "host": "127.0.0.1", "port": 8091, "log_plik": str(log),
        "model_id": "nanbeige"}), encoding="utf-8")
    zegar = [1000.0]
    wolania: list[str] = []
    kod = [200]

    def http(_h, _p, sciezka, _t):
        wolania.append(sciezka)
        return kod[0], {"data": [{"id": "nanbeige"}]}

    r = RL.ReaktorLokalny(stan_dir=stan, logi_dir=logi, http_get=http, zegar=lambda: zegar[0], min_odstep=0.0)
    assert r.odczyt()["llm"]["phase"] == "idle"            # stare czytanie (5,5 h temu), mimo świeżej daty pliku

    # trwające czytanie: ostatni wpis 30 s temu, poprzedni 70 s temu (krok 40 s, okno 3 kroki): dalej PREFILL
    log2 = logi / "llama2.log"
    log2.write_text(f"{data(70)} - INFO - Prompt processing progress: 2048/35514\n"
                    f"{data(30)} - INFO - Prompt processing progress: 4096/35514\n", encoding="utf-8")
    (stan / "llama-server.json").write_text(json.dumps({
        "wlaczony": True, "silnik": "mlx", "host": "127.0.0.1", "port": 8091, "log_plik": str(log2),
        "model_id": "nanbeige"}), encoding="utf-8")
    zegar[0] += 0.5
    llm = r.odczyt()["llm"]
    assert llm["phase"] == "prefill" and llm["prefill_n"] >= 4096

    # 3 karty panelu odpytują co 0,3 s przez minutę: do serwera najwyżej co 5 s
    wolania.clear()
    for _ in range(200):
        zegar[0] += 0.3
        r.odczyt()
    assert wolania.count("/v1/models") <= 13
    kod[0] = 503                                            # wczytuje model: sprawdzane co sekundę
    wolania.clear()
    for _ in range(20):
        zegar[0] += 0.5
        r.odczyt()
    assert 9 <= wolania.count("/v1/models") <= 11
