"""Testy instalacji jednym kliknięciem modelu lokalnego, doboru sprzętu, usług i wykrywania serwerów (bez pobierania GB)."""
from __future__ import annotations

import http.server
import json
import pathlib
import socketserver
import threading
import time

import pytest

from jarvo import lokalny_instalator as LI, manifest, nadzorca, sciezki

REPO = pathlib.Path(__file__).resolve().parents[1]


def _uklad(tmp_path):
    u = sciezki.uklad({"JARVO_ROOT": str(tmp_path / "root")})
    u.stan.mkdir(parents=True, exist_ok=True)
    u.dane.mkdir(parents=True, exist_ok=True)
    u.program.mkdir(parents=True, exist_ok=True)
    return u


# ----------------------------------------------------------------------------------------------- sprzęt i dobór modelu
def test_wykryj_sprzet_nvidia_z_nvidia_smi(monkeypatch):
    def fake_wykonaj(cmd):
        assert cmd[0] == "nvidia-smi"
        return 0, "NVIDIA GeForce RTX 5070, 12288, 572.83\n"

    monkeypatch.setattr(LI, "_ram_gb", lambda _s: 32.0)
    s = LI.wykryj_sprzet(system="windows", arch="x64", wykonaj=fake_wykonaj)
    assert s.gpu_typ == "nvidia"
    assert s.gpu_nazwa == "NVIDIA GeForce RTX 5070"
    assert s.vram_gb == 12.0
    assert s.sterownik == "572.83"
    assert s.ram_gb == 32.0
    assert s.platforma == "windows-x64"


def test_dobor_modelu_rtx_5070_12gb_i_inne_konfiguracje():
    narzedzia = manifest.wczytaj(REPO)

    # RTX 5070 12 GB + 32 GB RAM na Windows -> Qwen4 35B IQ3_XXS z --n-cpu-moe 20 i CUDA 13 + cudart
    rtx = LI.Sprzet("windows", "x64", "windows-x64", 32.0, "nvidia", "NVIDIA GeForce RTX 5070", 12.0, "572.83")
    mid = LI.dobierz_model(rtx)
    assert mid == "qwen4-35b-a3b"
    assert LI.wybierz_pakiety_llama(rtx, narzedzia) == ("cuda", ["llama-cpp-cuda", "llama-cpp-cudart"])
    param = LI.parametry_modelu(mid, rtx)
    assert param == [
        "-ot", "per_layer_token_embd=CPU", "-ngl", "99", "--n-cpu-moe", "20",
        "-c", "262144", "-fa", "on", "-ctk", "q4_0", "-ctv", "q4_0",
        "-b", "2048", "-ub", "1024", "-np", "1", "--jinja", "--cache-ram", "0",
        "--temp", "1.0", "--top-p", "0.95", "--top-k", "20", "--min-p", "0.0",
    ]

    # Starszy sterownik NVIDIA (< 570) na Windows -> CUDA 12 + cudart12
    rtx_stary = LI.Sprzet("windows", "x64", "windows-x64", 32.0, "nvidia", "RTX 4070", 12.0, "560.94")
    assert LI.wybierz_pakiety_llama(rtx_stary, narzedzia) == ("cuda", ["llama-cpp-cuda12", "llama-cpp-cudart12"])

    # 8 GB VRAM + 16 GB RAM -> Qwen3 8B
    gpu8 = LI.Sprzet("linux", "x64", "linux-x64", 16.0, "nvidia", "RTX 4060", 8.0, "570.0")
    m8 = LI.dobierz_model(gpu8)
    assert m8 == "qwen3-8b"
    assert "-ngl" in LI.parametry_modelu(m8, gpu8)

    # AMD 12 GB + 32 GB RAM -> Vulkan + Qwen4 35B
    amd = LI.Sprzet("linux", "x64", "linux-x64", 32.0, "amd", "Radeon RX 7700 XT", 12.0)
    assert LI.wybierz_pakiety_llama(amd, narzedzia) == ("vulkan", ["llama-cpp-vulkan"])
    assert LI.dobierz_model(amd) == "qwen4-35b-a3b"

    # Apple Silicon 48 GB -> Metal + Qwen4 35B (28 GB plików); 32 GB -> Qwen3 8B, bo 28 GB nie mieści się w 3/4 pamięci
    mac = LI.Sprzet("macos", "arm64", "macos-arm64", 48.0, "apple", "Apple Silicon", 36.0)
    assert LI.wybierz_pakiety_llama(mac, narzedzia) == ("metal", ["llama-cpp"])
    assert LI.dobierz_model(mac) == "qwen4-35b-a3b"
    mac32 = LI.Sprzet("macos", "arm64", "macos-arm64", 32.0, "apple", "Apple Silicon", 24.0)
    assert LI.dobierz_model(mac32) == "qwen3-8b"

    # Sam CPU 16 GB RAM -> Qwen3 4B z -ngl 0
    cpu16 = LI.Sprzet("linux", "x64", "linux-x64", 16.0, "brak")
    m_cpu = LI.dobierz_model(cpu16)
    assert m_cpu == "qwen3-4b"
    assert LI.wybierz_pakiety_llama(cpu16, narzedzia) == ("cpu", ["llama-cpp"])
    p_cpu = LI.parametry_modelu(m_cpu, cpu16)
    assert p_cpu[p_cpu.index("-ngl") + 1] == "0"

    # Za słaby sprzęt (CPU 4 GB RAM) -> None
    slaby = LI.Sprzet("windows", "x64", "windows-x64", 4.0, "brak")
    assert LI.dobierz_model(slaby) is None


# ----------------------------------------------------------------------------------------------- plan z manifestu (sumy sha256)
def test_plan_instalacji_ma_sumy_sha256_z_manifestu():
    rtx = LI.Sprzet("windows", "x64", "windows-x64", 32.0, "nvidia", "NVIDIA GeForce RTX 5070", 12.0, "572.83")
    plan = LI.plan_instalacji(REPO, sprzet=rtx)
    assert plan["mozliwy"] is True
    assert plan["model"]["id"] == "qwen4-35b-a3b"
    assert plan["backend"] == "cuda"
    assert plan["pobranie_bajty"] > 20_000_000_000
    assert "RTX 5070 12 GB" in plan["zdanie"] and "Qwen4 35B" in plan["zdanie"] and "pobiorę" in plan["zdanie"]
    assert "—" not in plan["zdanie"] and "–" not in plan["zdanie"]

    # 2 archiwa llama.cpp (cuda + cudart b13077) + 2 pliki GGUF, każdy z prawdziwym sha256 (64 znaki hex)
    narz = plan["pakiety"]
    gguf = plan["pliki_modelu"]
    assert len(narz) == 2 and all("b13077" in p["url"] for p in narz)
    assert len(gguf) == 2 and all("huggingface.co" in p["url"] for p in gguf)
    for p in [*narz, *gguf]:
        assert len(p["sha256"]) == 64 and all(c in "0123456789abcdef" for c in p["sha256"])
        assert p["rozmiar"] > 0

    # za słaby sprzęt zwraca mozliwy=False i czytelne jedno zdanie bez myślników
    slaby = LI.Sprzet("windows", "x64", "windows-x64", 4.0, "brak")
    plan_slaby = LI.plan_instalacji(REPO, sprzet=slaby)
    assert plan_slaby["mozliwy"] is False and plan_slaby["powod"]
    assert "—" not in plan_slaby["powod"] and "–" not in plan_slaby["powod"]


# ----------------------------------------------------------------------------------------------- polecenie serwera, usługi, SAC
def test_polecenie_serwera_systemd_i_nadzorca(tmp_path):
    u = _uklad(tmp_path)
    rtx = LI.Sprzet("linux", "x64", "linux-x64", 32.0, "nvidia", "RTX 5070", 12.0, "572.83")
    mid = LI.dobierz_model(rtx)
    param = LI.parametry_modelu(mid, rtx)
    binarka = u.program / "narzedzia" / "llama-cpp" / "llama-server"
    gguf = u.dane / "modele" / "qwen4-35b-a3b" / "Qwen4-35B-A3B-Uncensored-GSQ-RCO-IQ3_XXS-00001-of-00002.gguf"
    cmd = LI.polecenie_serwera(binarka, gguf, param, alias=mid)
    assert cmd[0] == str(binarka)
    assert cmd[1:9] == ["--host", "127.0.0.1", "--port", "8080", "-m", str(gguf), "--alias", "qwen4-35b-a3b"]
    assert "--n-cpu-moe" in cmd and cmd[cmd.index("--n-cpu-moe") + 1] == "20"
    assert "-c" in cmd and cmd[cmd.index("-c") + 1] == "262144"
    assert "--jinja" in cmd and "--cache-ram" in cmd

    # Jednostka systemd --user
    unit = LI.tresc_jednostki_systemd(cmd, binarka.parent, nazwa_modelu="Qwen4 35B")
    assert "Restart=on-failure" in unit and "--host 127.0.0.1 --port 8080" in unit and "[Install]" in unit

    # Nadzorca Jarva (Windows / macOS): czyta <stan>/llama-server.json
    binarka.parent.mkdir(parents=True)
    binarka.write_text("#!/bin/sh\n", encoding="utf-8")
    gguf.parent.mkdir(parents=True)
    gguf.write_text("gguf", encoding="utf-8")
    assert nadzorca.usluga_llama(u, {}) is None
    LI.zapisz_stan_uslugi(u, {"wlaczony": True, "argv": cmd, "katalog": str(binarka.parent),
                              "binarka": str(binarka), "model_plik": str(gguf)})
    usl = nadzorca.usluga_llama(u, {})
    assert usl is not None and usl.nazwa == nadzorca.LLAMA and usl.argv == cmd and usl.wlaczona() is True


def test_wykrywanie_inteligentnej_kontroli_aplikacji_windows():
    assert LI.blad_inteligentnej_kontroli(kod=0xC0E90002) is True
    assert LI.blad_inteligentnej_kontroli(kod=-1058439166) is True
    assert LI.blad_inteligentnej_kontroli(kod=4551) is True
    assert LI.blad_inteligentnej_kontroli(tekst="0xc0e90002 Zły obraz") is True
    assert LI.blad_inteligentnej_kontroli(exc=OSError(13, "[WinError 4551] Zasady kontroli aplikacji")) is True
    assert LI.blad_inteligentnej_kontroli(kod=1, tekst="connection refused") is False
    assert "Zabezpieczenia Windows" in LI.KOMUNIKAT_SMART_APP_CONTROL_PL
    assert "Kontrola aplikacji i przeglądarki" in LI.KOMUNIKAT_SMART_APP_CONTROL_PL
    assert "—" not in LI.KOMUNIKAT_SMART_APP_CONTROL_PL and "–" not in LI.KOMUNIKAT_SMART_APP_CONTROL_PL


# ----------------------------------------------------------------------------------------------- wykrywanie atrapy serwera i podpięcie
class _AtrapaOpenAI(http.server.BaseHTTPRequestHandler):
    modele_json = json.dumps({
        "data": [{"id": "Qwen4-35B-A3B-IQ3_XXS", "meta": {"n_ctx": 262144}}]
    }).encode("utf-8")

    def do_GET(self):
        if self.path == "/v1/models":
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(self.modele_json)))
            self.end_headers()
            self.wfile.write(self.modele_json)
            return
        self.send_response(404)
        self.end_headers()

    def log_message(self, *_a):
        pass


def test_lokalne_wykrywanie_atrapy_walidacja_adresu_i_podpiecie(tmp_path):
    from hq.plugin import lokalne as LOK

    # Walidacja adresu: localhost i sieć prywatna http OK, adres publiczny tylko https
    assert LOK.adres_serwera("127.0.0.1:8080") == "http://127.0.0.1:8080/v1"
    assert LOK.adres_serwera("http://192.168.1.50:11434") == "http://192.168.1.50:11434/v1"
    assert LOK.adres_serwera("https://ai.example.com/v1") == "https://ai.example.com/v1"
    with pytest.raises(LOK.BladLokalnego) as exc:
        LOK.adres_serwera("http://example.com/v1", rozwiaz=lambda h, _p: [(0, 0, 0, "", ("93.184.216.34", 0))])
    assert exc.value.kod == "adres_zewnetrzny"

    # Prawdziwy serwer HTTP na wolnym porcie 127.0.0.1
    u = _uklad(tmp_path)
    wlaczone = []

    class _FakeLocalAI:
        @staticmethod
        def ustawienie(_u):
            return {"wlaczony": bool(wlaczone), "adres": wlaczone[-1]["adres"] if wlaczone else ""}

        @staticmethod
        def wlacz(_u, adres, lista=None, z_kluczem=False, domyslny=False):
            wlaczone.append({"adres": adres, "lista": lista, "z_kluczem": z_kluczem, "domyslny": domyslny})
            return {"restart": ("bez_zmian", "")}

    with socketserver.TCPServer(("127.0.0.1", 0), _AtrapaOpenAI) as srv:
        port = srv.server_address[1]
        t = threading.Thread(target=srv.serve_forever, daemon=True)
        t.start()
        try:
            lok = LOK.Lokalne(porty=((port, "llama-server"),), modul=lambda: (_FakeLocalAI, u))
            znalezione = lok.serwery(odswiez=True)
            assert len(znalezione) == 1
            assert znalezione[0]["port"] == port
            assert znalezione[0]["modele"] == ["Qwen4-35B-A3B-IQ3_XXS"]
            assert znalezione[0]["okna"] == {"Qwen4-35B-A3B-IQ3_XXS": 262144}

            wynik = lok.podlacz(f"http://127.0.0.1:{port}/v1", domyslny=True)
            assert wynik["modele"] == ["Qwen4-35B-A3B-IQ3_XXS"]
            assert wlaczone[-1]["domyslny"] is True
            assert lok.stan()["podlaczony"] == f"http://127.0.0.1:{port}/v1"
        finally:
            srv.shutdown()


def test_lokalne_instalacja_w_tle_z_postepem(tmp_path):
    from hq.plugin import lokalne as LOK

    u = _uklad(tmp_path)
    po_wywolane = []

    class _FakeInst:
        @staticmethod
        def plan_instalacji(_app, u=None):
            return {
                "mozliwy": True, "sprzet": {"gpu_nazwa": "RTX 5070", "vram_gb": 12.0, "ram_gb": 32.0},
                "backend": "cuda", "model": {"id": "qwen4-35b-a3b", "nazwa": "Qwen4 35B"},
                "pobranie_bajty": 28_000_000_000, "pobranie_tekst": "28 GB", "pobranie_tekst_en": "28 GB",
                "zdanie": "RTX 5070 12 GB: Qwen4 35B, pobiorę 28 GB",
                "zdanie_en": "RTX 5070 12 GB: Qwen4 35B, I will download 28 GB",
                "powod": "", "powod_en": "", "zainstalowany": False,
            }

        @staticmethod
        def zainstaluj(_u, _app, *, model_id="", domyslny=False, pasek=False, postep=None):
            if postep:
                postep({"etap": "pobieranie", "procent": 50, "opis": "Pobieram Qwen4 35B...",
                        "opis_en": "Downloading Qwen4 35B...", "pobrano": 14_000_000_000, "razem": 28_000_000_000})
            return {"ok": True, "adres": "http://127.0.0.1:8080/v1", "model": "Qwen4 35B", "domyslny": domyslny}

    lok = LOK.Lokalne(porty=(), instalator=lambda: (_FakeInst, u, REPO))
    plan = lok.plan(odswiez=True)
    assert plan["mozliwy"] is True and "RTX 5070" in plan["zdanie"]
    lok.zacznij_instalacje(domyslny=True, po_sukcesie=lambda w: po_wywolane.append(w))
    for _ in range(50):
        st = lok.stan_instalacji()
        if not st["trwa"]:
            break
        time.sleep(0.02)
    st = lok.stan_instalacji()
    assert st["etap"] == "gotowe" and st["procent"] == 100 and len(po_wywolane) == 1


def test_aktualizacja_nie_sprzata_llama_cpp_modelu_lokalnego(tmp_path):
    """llama.cpp z instalacji jednym kliknięciem nie ma wpisu w narzedzia.json; sprzątanie po `jarvo update` zostawia
    wersję, na którą wskazuje usługa modelu lokalnego, a starą wersję obok usuwa."""
    from jarvo import aktualizacja
    u = _uklad(tmp_path)
    biezaca = u.program / "narzedzia" / "llama-cpp" / "b13077"
    stara = u.program / "narzedzia" / "llama-cpp" / "b13000"
    for k in (biezaca, stara):
        k.mkdir(parents=True)
    (biezaca / "llama-server").write_text("x")
    LI.zapisz_stan_uslugi(u, {"binarka": str(biezaca / "llama-server"), "katalog": str(biezaca)})
    do_usuniecia = aktualizacja.do_sprzatniecia(u)
    assert stara in do_usuniecia and biezaca not in do_usuniecia
