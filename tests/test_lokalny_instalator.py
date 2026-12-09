"""Testy instalacji jednym kliknięciem modelu lokalnego, doboru sprzętu, usług i wykrywania serwerów (bez pobierania GB)."""
from __future__ import annotations

import http.server
import json
import os
import pathlib
import socketserver
import struct
import sys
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
    usl = nadzorca.usluga_llama(u, {})                       # usługa jest zawsze, a bez modelu stoi za bramką
    assert usl is not None and usl.nazwa == nadzorca.LLAMA and usl.wlaczona() is False
    LI.zapisz_stan_uslugi(u, {"wlaczony": True, "argv": cmd, "katalog": str(binarka.parent), "nadzor": "nadzorca",
                              "binarka": str(binarka), "model_plik": str(gguf)})
    assert usl.wlaczona() is True                            # instalacja w trakcie pracy nadzorcy otwiera bramkę
    assert usl.przygotuj() == {"argv": cmd, "cwd": str(binarka.parent), "env": {"LD_LIBRARY_PATH": str(binarka.parent)}
                               if sys.platform == "linux" else {}}
    LI.zapisz_stan_uslugi(u, {**LI.wczytaj_stan_uslugi(u), "nadzor": "systemd"})
    assert usl.wlaczona() is False                           # serwer pod systemd: nadzorca nie startuje drugiego


# ----------------------------------------------------------------------------------------------- okno co najmniej 64 tys.
def _gguf(sciezka, pola: dict, *, arch: str = "lfm2") -> None:
    """Prawdziwy nagłówek GGUF v3: napis architektury, słownik tokenów (tablica napisów) przed liczbami architektury."""
    def napis(t: str) -> bytes:
        b_ = t.encode("utf-8")
        return struct.pack("<Q", len(b_)) + b_
    kv = [napis("general.architecture") + struct.pack("<I", 8) + napis(arch),
          napis("general.parameter_count") + struct.pack("<IQ", 10, 1_700_000_000),
          napis("tokenizer.ggml.tokens") + struct.pack("<IIQ", 9, 8, 3) + napis("<s>") + napis("ala") + napis("kot"),
          napis("tokenizer.ggml.scores") + struct.pack("<IIQ", 9, 6, 3) + struct.pack("<3f", 0.0, 1.0, 2.0)]
    kv += [napis(f"{arch}.{k}") + struct.pack("<II", 4, v) for k, v in pola.items()]
    sciezka.parent.mkdir(parents=True, exist_ok=True)
    sciezka.write_bytes(b"GGUF" + struct.pack("<IQQ", 3, 0, len(kv)) + b"".join(kv) + b"\0" * 64)


LFM = {"block_count": 16, "embedding_length": 2048, "attention.head_count": 32, "attention.head_count_kv": 8,
       "context_length": 128000}


def test_okno_dobrane_do_pamieci_nigdy_ponizej_minimum_jarva(tmp_path):
    """9.12, znajomy z GTX 1650 4 GB i modelem 2 GB: instalator ustawił okno 16 384, a Jarvo odrzuca model z oknem
    poniżej 64 000 („Praca się nie udała”). Okno jest największe, jakie mieści się w pamięci obok modelu, nie większe
    niż okno treningu i nigdy mniejsze niż KONTEKST_MIN."""
    plik = tmp_path / "m" / "LFM3-1.7B-Q8_0.gguf"
    _gguf(plik, LFM)
    meta = LI.metadane_gguf(plik)
    assert meta == {"architektura": "lfm2", "warstwy": 16, "wymiar": 2048, "glowy": 32, "glowy_kv": 8, "okno_treningu": 128000}
    assert LI.metadane_gguf(tmp_path / "brak.gguf") == {}
    (tmp_path / "smiec.gguf").write_bytes(b"GGUF" + b"\xff" * 40)
    assert LI.metadane_gguf(tmp_path / "smiec.gguf") == {}                  # uszkodzony nagłówek: szacunek z rozmiaru

    gtx = LI.Sprzet("windows", "x64", "windows-x64", 16.0, "nvidia", "GTX 1650", 4.0, "572.83")
    k = LI.kandydaci_okna(meta, 2 * 1024 ** 3, gtx)
    assert (k[0]["kontekst"], k[0]["kv"], k[0]["miesci_sie"]) == (128000, "q4_0", True)   # całe okno treningu na karcie
    assert k[0]["flagi"] == ["-c", "128000", "-ctk", "q4_0", "-ctv", "q4_0"]
    assert [x["kontekst"] for x in k] == sorted((x["kontekst"] for x in k), reverse=True) or k[-1]["flagi"][-1] == "-nkvo"
    assert all(x["kontekst"] >= LI.KONTEKST_MIN for x in k) and k[-1]["flagi"][-1] == "-nkvo"   # ostatnia deska: KV w RAM

    # mały model trenowany na 40 tys.: okno i tak 65 536, bo mniejszego Jarvo nie przyjmie
    cpu8 = LI.Sprzet("linux", "x64", "linux-x64", 8.0, "brak")
    k = LI.kandydaci_okna({**meta, "okno_treningu": 40960}, int(0.4 * 1024 ** 3), cpu8)
    assert {x["kontekst"] for x in k} == {LI.KONTEKST_MIN}
    assert [x["kv"] for x in k] == ["f16"] and "-ctk" not in k[0]["flagi"]   # na CPU skwantowana pamięć KV jest za wolna
    assert k[0]["flagi"][-2:] == ["--override-kv", "lfm2.context_length=int:65536"]    # serwer nie przytnie okna do 40 960
    assert "--override-kv" not in LI.kandydaci_okna(meta, 2 * 1024 ** 3, gtx)[0]["flagi"]
    # za mało pamięci nawet na najmniejsze okno: jedno ustawienie oznaczone jako niemieszczące się
    cpu4 = LI.Sprzet("linux", "x64", "linux-x64", 4.0, "brak")
    k = LI.kandydaci_okna({"warstwy": 36, "wymiar": 4096, "glowy": 32, "glowy_kv": 8}, 5 * 1024 ** 3, cpu4)
    assert len(k) == 1 and k[0]["kontekst"] == LI.KONTEKST_MIN and k[0]["miesci_sie"] is False
    # modele z katalogu i z linku nie niosą już sztywnego okna
    for mid in ("qwen3-8b", "qwen3-4b"):
        assert "-c" not in LI.parametry_modelu(mid, gtx) and LI.KATALOG_MODELI[mid]["kontekst"] == LI.KONTEKST_MIN
    flagi, okno = LI.parametry_ogolne(2 * 1024 ** 3, gtx)
    assert "-c" not in flagi and okno == LI.KONTEKST_MIN
    stare = ["x", "--port", "8080", "-m", "m.gguf", "-ngl", "99", "-c", "16384", "-ctk", "q8_0", "-ctv", "q8_0",
             "--override-kv", "a.context_length=int:1", "-nkvo", "--jinja"]
    assert LI.okno_z_argv(stare) == 16384 and LI.bez_flag_okna(stare) == ["x", "--port", "8080", "-m", "m.gguf", "-ngl", "99", "--jinja"]


def test_stara_instalacja_z_malym_oknem_dostaje_okno_przed_startem(tmp_path, monkeypatch):
    """Instalacja sprzed doboru okna (`-c 16384` w `<stan>/llama-server.json`) przy starcie usługi przez nadzorcę
    dostaje okno dobrane do pamięci, zapisane w stanie, bez ponownej instalacji."""
    u = _uklad(tmp_path)
    binarka = u.program / "narzedzia" / "llama-cpp" / "llama-server"
    binarka.parent.mkdir(parents=True)
    binarka.write_text("#!/bin/sh\n", encoding="utf-8")
    plik = u.dane / "modele" / "lfm" / "LFM3-1.7B-Q8_0.gguf"
    _gguf(plik, LFM)
    stare = LI.polecenie_serwera(binarka, plik, ["-ngl", "99", "-c", "16384", "-fa", "on", "-np", "1", "--jinja"], alias="LFM3")
    LI.zapisz_stan_uslugi(u, {"wlaczony": True, "argv": stare, "katalog": str(binarka.parent), "binarka": str(binarka),
                              "kontekst": 16384})
    monkeypatch.setattr(LI, "wykryj_sprzet", lambda **_k: LI.Sprzet("linux", "x64", "linux-x64", 16.0, "brak"))
    monkeypatch.setattr(LI, "_port_wolny", lambda *a, **k: True)          # port usługi wolny: nic do zatrzymania
    monkeypatch.setattr(LI.shutil, "which", lambda _n: None)              # bez systemctl na maszynie testów
    przed_startem = nadzorca.usluga_llama(u, {}).przygotuj()
    okno = LI.okno_z_argv(przed_startem["argv"])
    assert okno == 128000 and "16384" not in przed_startem["argv"] and przed_startem["argv"][:7] == stare[:7]
    zapisany = LI.wczytaj_stan_uslugi(u)
    assert zapisany["wlaczony"] is True and zapisany["kontekst"] == 128000 and zapisany["argv"] == przed_startem["argv"]
    assert nadzorca.usluga_llama(u, {}).przygotuj()["argv"] == przed_startem["argv"]     # drugi start: bez zmian


@pytest.mark.skipif(os.name == "nt", reason="atrapa serwera to skrypt z #!")
def test_serwer_ktory_pada_na_duzym_oknie_dostaje_mniejsze(tmp_path):
    """Prawdziwe procesy: „llama-server”, który kończy się przy oknie ponad 70 tys. (jak przy braku pamięci), wstaje
    z następnym, mniejszym ustawieniem; gdy pada na każdym, błąd mówi o pamięci, a nie o logowaniu."""
    if not LI._port_wolny():
        pytest.skip("port 8080 zajęty na maszynie testów")
    u = _uklad(tmp_path)
    serwer = tmp_path / "bin" / "llama-server"
    serwer.parent.mkdir()
    serwer.write_text(f"""#!{sys.executable}
import json, socketserver, sys
from http.server import BaseHTTPRequestHandler
a = sys.argv
if int(a[a.index("-c") + 1]) > int(a[a.index("--limit") + 1]):
    sys.exit(1)
class H(BaseHTTPRequestHandler):
    def do_GET(self):
        b = json.dumps({{"data": [{{"id": a[a.index("--alias") + 1]}}]}}).encode()
        self.send_response(200); self.send_header("Content-Type", "application/json"); self.end_headers(); self.wfile.write(b)
    def log_message(self, *x): pass
# TCPServer, nie HTTPServer: ten drugi przy starcie pyta o nazwę hosta (getfqdn), co na macOS trwa dziesiątki sekund
socketserver.TCPServer.allow_reuse_address = True
socketserver.TCPServer((a[a.index("--host") + 1], int(a[a.index("--port") + 1])), H).serve_forever()
""", encoding="utf-8")
    serwer.chmod(0o755)
    model = tmp_path / "m.gguf"
    model.write_bytes(b"x")
    kandydaci = [{"kontekst": o, "kv": "q8_0", "flagi": ["-c", str(o)]} for o in (262144, 131072, 65536)]
    proc, argv, ustawienie, lista = LI.uruchom_z_doborem_okna(u, serwer, model, ["--limit", "70000"], kandydaci,
                                                              alias="maly", limit_s=60)
    try:
        assert ustawienie["kontekst"] == 65536 and LI.okno_z_argv(argv) == 65536 and list(lista) == ["maly"]
        assert proc.poll() is None and not LI._port_wolny()
    finally:
        LI._zakoncz_proces(proc, 5)
    assert LI._port_wolny()
    with pytest.raises(LI.BladInstalacjiLokalnej) as e:
        LI.uruchom_z_doborem_okna(u, serwer, model, ["--limit", "1000"], kandydaci, alias="maly", limit_s=60)
    assert e.value.kod == "za_malo_pamieci" and "65536" in e.value.komunikat and LI._port_wolny()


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


# ----------------------------------------------------------------------------------------------- modele z Hugging Face (atrapa API)
_SHA_A = "a" * 64
_SHA_B = "b" * 64
_SHA_C = "c" * 64
_SHA_D = "d" * 64
_SHA_E = "e" * 64
_SHA_F = "f" * 64


def _wpis_hf(sciezka: str, rozmiar: int, sha256: str = _SHA_A) -> dict:
    w = {"type": "file", "path": sciezka, "size": rozmiar}
    if sha256:
        w["lfs"] = {"oid": sha256, "size": rozmiar, "pointerSize": 134}
    return w


def test_hf_parsowanie_linkow():
    # adres repo
    s1 = LI.parsuj_link_hf("https://huggingface.co/Qwen/Qwen3-8B-GGUF")
    assert (s1.org, s1.repo, s1.rewizja, s1.plik, s1.kwantyzacja) == ("Qwen", "Qwen3-8B-GGUF", "main", "", "")

    # adres repo z końcowym ukośnikiem i parametrami zapytania
    s1b = LI.parsuj_link_hf("https://huggingface.co/Qwen/Qwen3-8B-GGUF/?tab=files")
    assert s1b.repo_id == "Qwen/Qwen3-8B-GGUF"

    # adres pliku resolve i blob
    s2 = LI.parsuj_link_hf("https://huggingface.co/Qwen/Qwen3-8B-GGUF/resolve/main/Qwen3-8B-Q4_K_M.gguf?download=true")
    assert (s2.repo_id, s2.rewizja, s2.plik) == ("Qwen/Qwen3-8B-GGUF", "main", "Qwen3-8B-Q4_K_M.gguf")

    s3 = LI.parsuj_link_hf("https://huggingface.co/unsloth/Qwen3-30B-A3B-GGUF/blob/abc1234/Q4_K_M/model-00001-of-00002.gguf")
    assert (s3.repo_id, s3.rewizja, s3.plik) == ("unsloth/Qwen3-30B-A3B-GGUF", "abc1234", "Q4_K_M/model-00001-of-00002.gguf")

    # skrót org/repo i org/repo:kwantyzacja
    s4 = LI.parsuj_link_hf("Qwen/Qwen3-0.6B-GGUF")
    assert (s4.org, s4.repo, s4.kwantyzacja) == ("Qwen", "Qwen3-0.6B-GGUF", "")

    s5 = LI.parsuj_link_hf("unsloth/Qwen3-30B-A3B-GGUF:UD-Q4_K_XL")
    assert (s5.org, s5.repo, s5.kwantyzacja) == ("unsloth", "Qwen3-30B-A3B-GGUF", "UD-Q4_K_XL")

    # odrzucane: http (bez https), inne domeny, nie-gguf, datasets, path traversal
    for zly in (
        "http://huggingface.co/Qwen/Qwen3-8B-GGUF",
        "https://example.com/Qwen/Qwen3-8B-GGUF",
        "https://evil.huggingface.co/Qwen/Qwen3-8B-GGUF",
        "https://huggingface.co/datasets/org/dane",
        "https://huggingface.co/Qwen/Qwen3-8B-GGUF/resolve/main/README.md",
        "Qwen/../tajne",
        "Qwen/repo:",
        "",
    ):
        with pytest.raises(LI.BladInstalacjiLokalnej) as exc:
            LI.parsuj_link_hf(zly)
        assert "—" not in exc.value.komunikat and "–" not in exc.value.komunikat


def test_hf_wybor_kwantyzacji_do_pamieci():
    drzewo = [
        _wpis_hf("README.md", 1200, ""),
        _wpis_hf("Qwen3-8B-Q4_K_M.gguf", 5_000_000_000, _SHA_A),
        _wpis_hf("Qwen3-8B-Q6_K.gguf", 6_700_000_000, _SHA_B),
        _wpis_hf("Qwen3-8B-Q8_0.gguf", 8_700_000_000, _SHA_C),
        _wpis_hf("Qwen3-8B-F16.gguf", 16_400_000_000, _SHA_D),
    ]
    wywolania = []

    def atrapa_api(url):
        wywolania.append(url)
        return drzewo

    # Apple Silicon 16 GB (3/4 = 12 GB, z zapasem 9,6 GiB): największa z zapasem to Q8_0 (8,1 GiB), F16 za duży
    mac16 = LI.Sprzet("macos", "arm64", "macos-arm64", 16.0, "apple", "Apple Silicon", 12.0)
    info = LI.sprawdz_hf("https://huggingface.co/Qwen/Qwen3-8B-GGUF", sprzet=mac16, pobierz_json=atrapa_api)
    assert len(wywolania) == 1 and wywolania[0] == "https://huggingface.co/api/models/Qwen/Qwen3-8B-GGUF/tree/main?recursive=1"
    assert info["domyslna"] == "Q8_0" and info["wybrana"] == "Q8_0"
    po_id = {k["id"]: k for k in info["kwantyzacje"]}
    assert po_id["Q4_K_M"]["miesci_sie"] is True and po_id["Q4_K_M"]["z_zapasem"] is True
    assert po_id["Q8_0"]["polecana"] is True
    assert po_id["F16"]["miesci_sie"] is False and po_id["F16"]["tryb"] == "za_duzy"

    # Apple Silicon 8 GB (3/4 = 6 GB, z zapasem 4,8 GiB): Q4_K_M (4,66 GiB) mieści się z zapasem, reszta za duża
    mac8 = LI.Sprzet("macos", "arm64", "macos-arm64", 8.0, "apple", "Apple Silicon", 6.0)
    info8 = LI.sprawdz_hf("Qwen/Qwen3-8B-GGUF", sprzet=mac8, pobierz_json=lambda _u: drzewo)
    assert info8["domyslna"] == "Q4_K_M"
    assert {k["id"]: k["miesci_sie"] for k in info8["kwantyzacje"]} == {
        "Q4_K_M": True, "Q6_K": False, "Q8_0": False, "F16": False,
    }

    # Jawna kwantyzacja przez :Q4_K_M nadpisuje wybór domyślny
    info_q4 = LI.sprawdz_hf("Qwen/Qwen3-8B-GGUF:Q4_K_M", sprzet=mac16, pobierz_json=lambda _u: drzewo)
    assert info_q4["wybrana"] == "Q4_K_M" and info_q4["wymuszona"] is True


def test_hf_pliki_dzielone_i_moe_n_cpu_moe():
    drzewo = [
        _wpis_hf("Q4_K_M/Qwen3-30B-A3B-Q4_K_M-00001-of-00003.gguf", 6_500_000_000, _SHA_A),
        _wpis_hf("Q4_K_M/Qwen3-30B-A3B-Q4_K_M-00002-of-00003.gguf", 6_500_000_000, _SHA_B),
        _wpis_hf("Q4_K_M/Qwen3-30B-A3B-Q4_K_M-00003-of-00003.gguf", 5_600_000_000, _SHA_C),
        # niekompletny podział (brak części 2/2) musi zostać pominięty
        _wpis_hf("Q8_0/Qwen3-30B-A3B-Q8_0-00001-of-00002.gguf", 16_000_000_000, _SHA_D),
    ]
    rtx = LI.Sprzet("linux", "x64", "linux-x64", 32.0, "nvidia", "RTX 5070", 12.0, "572.83")
    plan = LI.plan_hf(
        REPO,
        "https://huggingface.co/Qwen/Qwen3-30B-A3B-GGUF/resolve/main/Q4_K_M/Qwen3-30B-A3B-Q4_K_M-00002-of-00003.gguf",
        sprzet=rtx,
        pobierz_json=lambda _u: drzewo,
    )
    assert len(plan["hf"]["kwantyzacje"]) == 1
    assert plan["wybrana_kwantyzacja"]["czesci"] == 3
    assert plan["model"]["glowny_plik"] == "Q4_K_M/Qwen3-30B-A3B-Q4_K_M-00001-of-00003.gguf"
    assert len(plan["pliki_modelu"]) == 3
    assert sum(p["rozmiar"] for p in plan["pliki_modelu"]) == 18_600_000_000
    assert plan["model"]["moe"] is True
    assert "-ngl" in plan["parametry"] and plan["parametry"][plan["parametry"].index("-ngl") + 1] == "99"
    assert "--n-cpu-moe" in plan["parametry"]
    assert plan["model"]["id"] == "Qwen3-30B-A3B-GGUF"
    assert "—" not in plan["zdanie"] and "–" not in plan["zdanie"]


def test_hf_mmproj_wizja_i_pomijanie():
    drzewo = [
        _wpis_hf("Qwen2.5-VL-7B-Q4_K_M.gguf", 4_600_000_000, _SHA_A),
        _wpis_hf("Qwen2.5-VL-7B-Q8_0.gguf", 7_900_000_000, _SHA_B),
        _wpis_hf("mmproj-BF16.gguf", 1_350_000_000, _SHA_C),
        _wpis_hf("mmproj-F16.gguf", 1_300_000_000, _SHA_D),
        _wpis_hf("imatrix.gguf", 5_000_000, _SHA_E),
    ]
    mac16 = LI.Sprzet("macos", "arm64", "macos-arm64", 16.0, "apple", "Apple Silicon", 12.0)
    plan = LI.plan_hf(REPO, "Qwen/Qwen2.5-VL-7B-Instruct-GGUF", sprzet=mac16, pobierz_json=lambda _u: drzewo)
    ids = [k["id"] for k in plan["hf"]["kwantyzacje"]]
    assert ids == ["Q4_K_M", "Q8_0"]          # bez mmproj i bez imatrix jako osobnych modeli
    assert plan["model"]["ma_wizje"] is True
    assert plan["model"]["mmproj_plik"] == "mmproj-F16.gguf"
    assert [p["cel"] for p in plan["pliki_modelu"]] == ["Qwen2.5-VL-7B-Q8_0.gguf", "mmproj-F16.gguf"]
    assert plan["wybrana_kwantyzacja"]["rozmiar"] == 7_900_000_000 + 1_300_000_000
    cmd = LI.polecenie_serwera("/bin/llama-server", "/m/Qwen2.5-VL-7B-Q8_0.gguf", plan["parametry"],
                               alias=plan["model"]["id"], mmproj="/m/mmproj-F16.gguf")
    assert "--mmproj" in cmd and cmd[cmd.index("--mmproj") + 1] == "/m/mmproj-F16.gguf"
    assert "--alias" in cmd and cmd[cmd.index("--alias") + 1] == "Qwen2.5-VL-7B-Instruct-GGUF"

    # Bezpośredni link do samego mmproj daje czytelny błąd
    with pytest.raises(LI.BladInstalacjiLokalnej) as exc:
        LI.sprawdz_hf("https://huggingface.co/Qwen/Qwen2.5-VL-7B-Instruct-GGUF/resolve/main/mmproj-F16.gguf",
                      sprzet=mac16, pobierz_json=lambda _u: drzewo)
    assert exc.value.kod == "hf_tylko_mmproj"


def test_hf_gated_i_404(monkeypatch):
    import urllib.error

    for kod_http, ocz_kod in ((401, "hf_wymaga_logowania"), (403, "hf_wymaga_logowania"), (404, "hf_nie_znaleziono")):
        class _Otw:
            def open(self, req, timeout=15.0):
                raise urllib.error.HTTPError(req.full_url, kod_http, "err", {}, None)

        monkeypatch.setattr(LI.urllib.request, "build_opener", lambda *_a, **_k: _Otw())
        with pytest.raises(LI.BladInstalacjiLokalnej) as exc:
            LI.pobierz_drzewo_hf(LI.SpecHF("meta-llama", "Llama-3-8B-GGUF"))
        assert exc.value.kod == ocz_kod
        assert "—" not in exc.value.komunikat and "–" not in exc.value.komunikat
        if ocz_kod == "hf_wymaga_logowania":
            assert "logowania" in exc.value.komunikat.lower() and "hugging face" in exc.value.komunikat.lower()


def test_hf_zainstaluj_i_cli_plan_na_atrapie(tmp_path, monkeypatch, capsys):
    from jarvo import local_ai, modele, pobieracz

    u = _uklad(tmp_path)
    drzewo = [
        _wpis_hf("Qwen2.5-VL-3B-Q4_K_M.gguf", 2_100_000_000, _SHA_A),
        _wpis_hf("mmproj-F16.gguf", 600_000_000, _SHA_B),
    ]
    mac16 = LI.Sprzet("macos", "arm64", "macos-arm64", 16.0, "apple", "Apple Silicon", 12.0)

    def fake_pobierz_narz(nazwa, wersja, plik, kat_narz, pobrane, **_kw):
        kat = kat_narz / nazwa / wersja
        kat.mkdir(parents=True, exist_ok=True)
        (kat / "llama-server").write_text("#!/bin/sh\n", encoding="utf-8")
        return kat

    pobrane_modele = []

    def fake_modele_zainstaluj(nazwa, model, kat_mod, **_kw):
        pobrane_modele.append((nazwa, model))
        kat = modele.katalog(kat_mod, model)
        kat.mkdir(parents=True, exist_ok=True)
        for p in model["pliki"]:
            cel = kat / p["cel"]
            cel.parent.mkdir(parents=True, exist_ok=True)
            cel.write_bytes(b"gguf")
        return {}, True

    wlaczone = []
    monkeypatch.setattr(pobieracz, "zainstaluj", fake_pobierz_narz)
    monkeypatch.setattr(modele, "zainstaluj", fake_modele_zainstaluj)
    monkeypatch.setattr(local_ai, "wlacz", lambda u_, adres, **kw: wlaczone.append((adres, kw)) or {"restart": None})

    wynik = LI.zainstaluj(
        u, REPO, sprzet=mac16, hf="https://huggingface.co/Qwen/Qwen2.5-VL-3B-GGUF",
        domyslny=True, pasek=False, uruchom_serwer=False, pobierz_json=lambda _u: drzewo,
    )
    assert wynik["ok"] is True and wynik["model_id"] == "Qwen2.5-VL-3B-GGUF"
    assert "--alias" in wynik["argv"] and wynik["argv"][wynik["argv"].index("--alias") + 1] == "Qwen2.5-VL-3B-GGUF"
    assert "--mmproj" in wynik["argv"] and wynik["argv"][wynik["argv"].index("--mmproj") + 1].endswith("mmproj-F16.gguf")
    assert len(pobrane_modele) == 1 and pobrane_modele[0][1]["pliki"][0]["sha256"] == _SHA_A
    assert len(wlaczone) == 1 and wlaczone[0][1]["domyslny"] is True

    # CLI `jarvo local-ai zainstaluj --hf ... --plan`
    monkeypatch.setattr(LI, "wykryj_sprzet", lambda: mac16)
    monkeypatch.setattr(LI, "pobierz_drzewo_hf", lambda _spec, **_kw: drzewo)
    import types
    args = types.SimpleNamespace(model="", hf="Qwen/Qwen2.5-VL-3B-GGUF", plan=True, domyslny=False)
    rc = local_ai.polecenie_zainstaluj(u, args, [], {})
    out = capsys.readouterr().out
    assert rc == 0 and "Qwen2.5-VL-3B-GGUF" in out and "mmproj-F16.gguf" in out and "Q4_K_M" in out


def test_hq_lokalne_sprawdz_hf_i_zainstaluj(tmp_path):
    from hq.plugin import lokalne as LOK

    u = _uklad(tmp_path)
    wywolania = []

    class _FakeInstHF:
        @staticmethod
        def parsuj_link_hf(link):
            return LI.parsuj_link_hf(link)

        @staticmethod
        def sprawdz_hf(link):
            return LI.sprawdz_hf(
                link,
                sprzet=LI.Sprzet("macos", "arm64", "macos-arm64", 16.0, "apple", "Apple Silicon", 12.0),
                pobierz_json=lambda _u: [
                    _wpis_hf("Qwen3-8B-Q4_K_M.gguf", 5_000_000_000, _SHA_A),
                    _wpis_hf("Qwen3-8B-Q8_0.gguf", 8_700_000_000, _SHA_B),
                ],
            )

        @staticmethod
        def zainstaluj(_u, _app, *, model_id="", hf="", kwantyzacja="", domyslny=False, pasek=False, postep=None):
            wywolania.append({"hf": hf, "kwantyzacja": kwantyzacja, "domyslny": domyslny})
            return {"ok": True, "adres": "http://127.0.0.1:8080/v1", "model": "Qwen3-8B-GGUF", "domyslny": domyslny}

    lok = LOK.Lokalne(porty=(), instalator=lambda: (_FakeInstHF, u, REPO))
    odp = lok.sprawdz_hf("Qwen/Qwen3-8B-GGUF")
    assert odp["repo_id"] == "Qwen/Qwen3-8B-GGUF" and odp["domyslna"] == "Q8_0"
    assert len(odp["kwantyzacje"]) == 2

    with pytest.raises(LI.BladInstalacjiLokalnej):
        lok.zacznij_instalacje(hf="http://evil.com/a/b")

    lok.zacznij_instalacje(hf="Qwen/Qwen3-8B-GGUF", kwantyzacja="Q4_K_M", domyslny=True)
    for _ in range(50):
        st = lok.stan_instalacji()
        if not st["trwa"]:
            break
        time.sleep(0.02)
    assert st["etap"] == "gotowe" and wywolania == [{"hf": "Qwen/Qwen3-8B-GGUF", "kwantyzacja": "Q4_K_M", "domyslny": True}]


def test_hq_lokalne_kroki_predkosc_i_kolejnosc_po_sukcesie(tmp_path):
    """Postęp instalacji przenosi etapy (silnik/model/uruchamianie/podpinanie), prędkość i ETA,
    a callback `po_sukcesie` wykonuje się ZANIM stan przejdzie w `gotowe`."""
    from hq.plugin import lokalne as LOK

    u = _uklad(tmp_path)
    zapisane_stany = []

    class _FakeInstKroki:
        @staticmethod
        def zainstaluj(_u, _app, *, model_id="", hf="", kwantyzacja="", domyslny=False, pasek=False, postep=None):
            if postep:
                postep({"etap": "model", "procent": 40, "opis": "Pobieram model…", "opis_en": "Downloading model…",
                        "pobrano": 2_400_000_000, "razem": 5_900_000_000, "predkosc_bps": 40_000_000, "eta_s": 88})
                zapisane_stany.append(lok.stan_instalacji())
            return {
                "ok": True, "adres": "http://127.0.0.1:8080/v1", "model": "MiniCPM5",
                "model_id": "MiniCPM5", "rozmiar": 5_900_000_000, "rozmiar_tekst": "5,9 GB",
                "rozmiar_tekst_en": "5.9 GB", "domyslny": domyslny,
            }

    lok = LOK.Lokalne(porty=(), instalator=lambda: (_FakeInstKroki, u, REPO))

    def _po(wynik):
        # w trakcie po_sukcesie etap jeszcze NIE jest „gotowe”, więc klient nie może wyprzedzić odświeżenia gotowości
        assert lok.stan_instalacji()["etap"] != "gotowe"
        wynik["gotowosc"] = {"model": {"dostawca": "local-ai", "polaczony": True}, "rutyny": True}

    lok.zacznij_instalacje(domyslny=True, po_sukcesie=_po)
    for _ in range(50):
        st = lok.stan_instalacji()
        if not st["trwa"]:
            break
        time.sleep(0.02)
    assert zapisane_stany and zapisane_stany[0]["etap"] == "model"
    assert zapisane_stany[0]["predkosc_bps"] == 40_000_000 and zapisane_stany[0]["eta_s"] == 88
    assert st["etap"] == "gotowe" and st["wynik"]["gotowosc"]["rutyny"] is True
    assert st["wynik"]["rozmiar_tekst"] == "5,9 GB"
