"""Testy instalacji jednym kliknięciem modelu lokalnego, doboru sprzętu, usług i wykrywania serwerów (bez pobierania GB)."""
from __future__ import annotations

import hashlib
import http.server
import json
import os
import pathlib
import socketserver
import struct
import sys
import threading
import types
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
def test_jednostka_systemd_trafia_do_dziennika_zmian_hosta(tmp_path, monkeypatch):
    """21.12: wpis do dziennika padał po cichu (argumenty pozycyjne zamiast szczegółów), więc odinstalowanie
    zostawiało jarvo-llama.service w ~/.config/systemd/user."""
    from jarvo import zmiany_hosta
    u = _uklad(tmp_path)
    monkeypatch.setattr(LI.sys, "platform", "linux")
    monkeypatch.setattr(LI.shutil, "which", lambda n: "/usr/bin/" + n)
    monkeypatch.setenv("XDG_CONFIG_HOME", str(tmp_path / "cfg"))
    monkeypatch.setattr(LI, "_wykonaj_cicho", lambda argv, timeout: (0, ""))
    assert LI._uruchom_systemd(u, ["/x/llama-server"], tmp_path, "M")[0]
    plik = tmp_path / "cfg" / "systemd" / "user" / LI._nazwa_jednostki_systemd(u)
    assert plik.is_file()
    assert [(w["rodzaj"], w["szczegoly"]["sciezka"]) for w in zmiany_hosta.wpisy(u)] == [("plik", str(plik))]
    assert zmiany_hosta.cofnij(u, log=lambda *_: None)[0]["wynik"] == "cofniete" and not plik.exists()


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

    # mały model trenowany na 40 tys.: okno i tak 65 536, bo mniejszego Jarvo nie przyjmie; domyślne KV to q4_0
    cpu8 = LI.Sprzet("linux", "x64", "linux-x64", 8.0, "brak")
    k = LI.kandydaci_okna({**meta, "okno_treningu": 40960}, int(0.4 * 1024 ** 3), cpu8)
    assert {x["kontekst"] for x in k} == {LI.KONTEKST_MIN}
    assert k[0]["kv"] == "q4_0" and [x["kv"] for x in k] == ["q4_0", "q8_0", "f16"]
    assert k[0]["flagi"][:6] == ["-c", "65536", "-ctk", "q4_0", "-ctv", "q4_0"]
    assert k[0]["flagi"][-2:] == ["--override-kv", "lfm2.context_length=int:65536"]    # serwer nie przytnie okna do 40 960
    assert "--override-kv" not in LI.kandydaci_okna(meta, 2 * 1024 ** 3, gtx)[0]["flagi"]
    # gdy q4 nie wchodzi w grę (wymiar głowy niepodzielny przez blok 32 albo wyłączony `-fa`): rezerwa f16
    k_niepodz = LI.kandydaci_okna({**meta, "wymiar_klucza": 80, "wymiar_wartosci": 80}, int(0.4 * 1024 ** 3), cpu8)
    assert [x["kv"] for x in k_niepodz] == ["f16"] * len(k_niepodz) and "-ctk" not in k_niepodz[0]["flagi"]
    k_bez_fa = LI.kandydaci_okna({**meta, "okno_treningu": 40960}, int(0.4 * 1024 ** 3), cpu8, fa=False)
    assert [x["kv"] for x in k_bez_fa] == ["f16"] and "-ctk" not in k_bez_fa[0]["flagi"]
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
    def do_POST(self):
        n = int(self.headers.get("Content-Length") or 0)
        if n > 0: self.rfile.read(n)
        b = json.dumps({{"choices": [{{"message": {{"role": "assistant", "content": "ok"}}}}]}}).encode()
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
    assert info["domyslna"] == "Q4_K_M" and info["wybrana"] == "Q4_K_M"   # polecana do 4 bitów
    po_id = {k["id"]: k for k in info["kwantyzacje"]}
    assert po_id["Q4_K_M"]["miesci_sie"] is True and po_id["Q4_K_M"]["z_zapasem"] is True
    assert po_id["Q4_K_M"]["polecana"] is True and po_id["Q8_0"]["polecana"] is False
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
    assert [p["cel"] for p in plan["pliki_modelu"]] == ["Qwen2.5-VL-7B-Q4_K_M.gguf", "mmproj-F16.gguf"]
    assert plan["wybrana_kwantyzacja"]["rozmiar"] == 4_600_000_000 + 1_300_000_000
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
    assert odp["repo_id"] == "Qwen/Qwen3-8B-GGUF" and odp["domyslna"] == "Q4_K_M"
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


def test_ponowny_start_cpu_nie_wypiera_wag_z_ram_i_nie_zmienia_okna(tmp_path, monkeypatch):
    u = _uklad(tmp_path)
    plik = tmp_path / "model" / "qwen.gguf"
    _gguf(plik, {"block_count": 36, "embedding_length": 2560, "attention.head_count": 32,
                 "attention.head_count_kv": 8, "attention.key_length": 128, "attention.value_length": 128},
          arch="qwen3")
    monkeypatch.setattr(LI, "_rozmiar_modelu_z_argv", lambda _a: (plik, LI.KATALOG_MODELI["qwen3-4b"]["rozmiar"]))
    monkeypatch.setattr(LI, "_ram_gb", lambda _s: 7.8)
    stary = ["llama-server", "-m", str(plik), "-ngl", "0", "-c", "65536", "-ctk", "q4_0", "-ctv", "q4_0"]
    for argv in (stary, [*stary, "--no-repack"], [*stary, "--repack"]):
        LI.zapisz_stan_uslugi(u, {"wersja": LI.WERSJA_LLAMA, "argv": argv, "wlaczony": True})
        nowy = LI.przygotuj_usluge(u)["argv"]
        assert nowy == (argv if "--repack" in argv else [*stary, "--no-repack"])


def test_qwen3_4b_i_1_7b_na_cpu_7_8gb_i_nizszym_ram(tmp_path):
    """Zadanie A1: Qwen3 4B ma `attention.key_length = 128` (nie `2560 // 32 = 80`), z KV q4_0 mieści się w 7,8 GB RAM
    bez GPU; przy niższym RAM dobór schodzi do katalogowego `qwen3-1-7b`, a polecenie zawiera `-fit off` i `--log-file`."""
    q4_pola = {
        "block_count": 36, "embedding_length": 2560, "attention.head_count": 32, "attention.head_count_kv": 8,
        "attention.key_length": 128, "attention.value_length": 128, "context_length": 40960,
    }
    plik = tmp_path / "Qwen3-4B-Q4_K_M.gguf"
    _gguf(plik, q4_pola, arch="qwen3")
    meta = LI.metadane_gguf(plik)
    assert meta["wymiar_klucza"] == 128 and meta["wymiar_wartosci"] == 128

    rozm_4b = LI.KATALOG_MODELI["qwen3-4b"]["rozmiar"]
    assert round(LI.pamiec_kv_gib(meta, LI.KONTEKST_MIN, 1.0, rozm_4b / 1024 ** 3), 2) == 9.00
    assert round(LI.pamiec_kv_gib(meta, LI.KONTEKST_MIN, 8.5 / 16, rozm_4b / 1024 ** 3), 2) == 4.78
    assert round(LI.pamiec_kv_gib(meta, LI.KONTEKST_MIN, 4.5 / 16, rozm_4b / 1024 ** 3), 2) == 2.53

    cpu78 = LI.Sprzet("linux", "x64", "linux-x64", 7.8, "brak")
    assert LI.dobierz_model(cpu78) == "qwen3-4b"
    plan78 = LI.plan_instalacji(REPO, sprzet=cpu78)
    assert plan78["mozliwy"] is True and plan78["model"]["id"] == "qwen3-4b"
    k78 = LI.kandydaci_okna(meta, rozm_4b, cpu78)
    assert k78[0]["miesci_sie"] is True and k78[0]["kontekst"] == LI.KONTEKST_MIN and k78[0]["kv"] == "q4_0"
    assert "--no-repack" in k78[0]["flagi"]
    for sprzet in (LI.Sprzet("linux", "x64", "linux-x64", 16, "brak"),
                   LI.Sprzet("windows", "x64", "windows-x64", 8, "nvidia", "RTX", 8)):
        assert "--no-repack" not in LI.kandydaci_okna(meta, rozm_4b, sprzet)[0]["flagi"]

    # 7.0 GB RAM bez GPU: Qwen3 4B nie mieści się z oknem 65 536 nawet w q4_0 -> dobór wybiera Qwen3 1.7B
    cpu70 = LI.Sprzet("linux", "x64", "linux-x64", 7.0, "brak")
    assert LI.dobierz_model(cpu70) == "qwen3-1-7b"
    plan70 = LI.plan_instalacji(REPO, sprzet=cpu70)
    assert plan70["mozliwy"] is True and plan70["model"]["id"] == "qwen3-1-7b"
    assert len(plan70["pliki_modelu"][0]["sha256"]) == 64
    k70 = LI.kandydaci_okna(LI.KATALOG_MODELI["qwen3-1-7b"]["meta"], LI.KATALOG_MODELI["qwen3-1-7b"]["rozmiar"], cpu70)
    assert k70[0]["miesci_sie"] is True and k70[0]["kontekst"] == LI.KONTEKST_MIN

    # polecenie serwera jawnie wyłącza `-fit` i kieruje dziennik do `--log-file`
    cmd = LI.polecenie_serwera("/bin/llama-server", plik, ["-ngl", "0", "-fa", "on"], alias="qwen3-4b",
                               log_plik=tmp_path / "llama-server.log")
    assert "-fit" in cmd and cmd[cmd.index("-fit") + 1] == "off"
    assert "--log-file" in cmd and cmd[cmd.index("--log-file") + 1] == str(tmp_path / "llama-server.log")


def test_zainstaluj_spada_na_mniejszy_model_przy_za_malo_pamieci(tmp_path, monkeypatch):
    """Zadanie A1: gdy start wybranego modelu mimo lżejszej pamięci KV kończy się `za_malo_pamieci`, instalator
    automatycznie pobiera i uruchamia kolejny mniejszy model z katalogu (`qwen3-4b` -> `qwen3-1-7b`)."""
    u = _uklad(tmp_path)
    bin_kat = u.program / "narzedzia" / "llama-cpp"
    bin_kat.mkdir(parents=True)
    binarka = bin_kat / "llama-server"
    binarka.write_text("#!/bin/sh\n", encoding="utf-8")

    monkeypatch.setattr(LI.pobieracz, "zainstaluj", lambda *_a, **_k: bin_kat)

    pobrane_modele: list[str] = []

    def fake_modele_zainstaluj(mid, m_wpis, baza, **_k):
        pobrane_modele.append(mid)
        kat = LI.modele.katalog(baza, m_wpis)
        kat.mkdir(parents=True, exist_ok=True)
        for p in m_wpis["pliki"]:
            cel = kat / p["cel"]
            meta = LI.KATALOG_MODELI[mid]["meta"]
            _gguf(cel, {"block_count": meta["warstwy"], "embedding_length": meta["wymiar"],
                        "attention.head_count": meta["glowy"], "attention.head_count_kv": meta["glowy_kv"],
                        "attention.key_length": meta["wymiar_klucza"], "attention.value_length": meta["wymiar_wartosci"],
                        "context_length": meta["okno_treningu"]}, arch="qwen3")

    monkeypatch.setattr(LI.modele, "zainstaluj", fake_modele_zainstaluj)
    monkeypatch.setattr(LI, "zatrzymaj_poprzedni_serwer", lambda *_a, **_k: None)
    monkeypatch.setattr(LI.shutil, "which", lambda _n: None)
    monkeypatch.setattr(LI, "_nadzorca_pilnuje_llamy", lambda _u: False)
    monkeypatch.setattr(LI.local_ai, "wlacz", lambda _u, _a, **kw: {"restart": ("bez_zmian", ""), "lista": kw.get("lista")})

    proby_startu: list[str] = []

    class _FakeProc:
        def poll(self):
            return None

    def fake_uruchom(u_, binarka_, sciezka_, baza_, kandydaci_, *, alias="", mmproj=None, limit_s=90.0):
        proby_startu.append(alias)
        if alias == "qwen3-4b":
            raise LI.BladInstalacjiLokalnej("za_malo_pamieci", "Brak pamięci")
        argv = LI.polecenie_serwera(binarka_, sciezka_, [*baza_, *kandydaci_[0]["flagi"]], alias=alias,
                                    log_plik=LI.sciezka_logu_serwera(u_))
        return _FakeProc(), argv, kandydaci_[0], {alias: {"context_length": kandydaci_[0]["kontekst"]}}

    monkeypatch.setattr(LI, "uruchom_z_doborem_okna", fake_uruchom)
    cpu78 = LI.Sprzet("linux", "x64", "linux-x64", 7.8, "brak")
    w = LI.zainstaluj(u, REPO, sprzet=cpu78, domyslny=True, pasek=False, uruchom_serwer=True)
    assert pobrane_modele == ["qwen3-4b", "qwen3-1-7b"]
    assert proby_startu == ["qwen3-4b", "qwen3-1-7b"]
    assert w["ok"] is True and w["model_id"] == "qwen3-1-7b" and w["kontekst"] >= LI.KONTEKST_MIN
    assert "-fit" in w["argv"] and "--log-file" in w["argv"]
    stan = LI.wczytaj_stan_uslugi(u)
    assert stan["model_id"] == "qwen3-1-7b" and stan["log_plik"] == str(LI.sciezka_logu_serwera(u))


# ----------------------------------------------------------------------------------------------- Zadanie A2 (Mac Metal)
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
_MINICPM5_META = {
    "architektura": "minicpm5_moe", "warstwy": 28, "wymiar": 2048, "glowy": 32,
    "glowy_kv": 2, "wymiar_klucza": 128, "wymiar_wartosci": 128, "okno_treningu": 524288,
}
_MINICPM5_ROZMIAR = 5_872_810_240  # AtomicChat/MiniCPM5-15B-A2.5B-Uncensored-IQ3_XXS.gguf (5,47 GiB)


def test_a2_budzet_apple_silicon_minicpm5_i_qwen3_8b(monkeypatch):
    """Zadanie A2 pkt 2: limit GPU Apple Silicon to 2/3 RAM do 36 GB, 3/4 powyżej albo `iogpu.wired_limit_mb`;
    zapas obliczeń rośnie z oknem i `-ub`. Dla MiniCPM5 IQ3_XXS i Qwen3 8B na M1 16 GB nie wybiera f16 na 262k."""
    monkeypatch.setattr(LI, "_ram_gb", lambda _s: 16.0)
    m1_dom = LI.wykryj_sprzet(system="macos", arch="arm64", wykonaj=lambda _cmd: (0, "0"))
    assert m1_dom.gpu_typ == "apple" and m1_dom.vram_gb == 10.7 and m1_dom.wired_limit_mb == 0
    assert abs(LI.limit_gpu_apple(16.0, 0) - (16.0 * 2.0 / 3.0)) < 1e-6
    assert abs(LI.limit_gpu_apple(48.0, 0) - 36.0) < 1e-6

    m1_wired = LI.wykryj_sprzet(system="macos", arch="arm64", wykonaj=lambda _cmd: (0, "12288"))
    assert m1_wired.wired_limit_mb == 12288 and m1_wired.vram_gb == 12.0
    assert LI.limit_gpu_apple(16.0, 12288) == 12.0

    # zapas rośnie z oknem oraz z -ub
    assert LI.zapas_obliczen_apple(65536, 512) < LI.zapas_obliczen_apple(131072, 512) < LI.zapas_obliczen_apple(262144, 512)
    assert LI.zapas_obliczen_apple(262144, 512) < LI.zapas_obliczen_apple(262144, 1024)

    # MiniCPM5-15B-A2.5B IQ3_XXS na M1 16 GB (10,67 GiB limit GPU, 5,47 GiB wag):
    # przy -ub 512 odrzuca 262k f16 (7,00 GiB KV) i q8_0 (3,72 GiB KV), wybiera 262 144 z q4_0 (1,97 GiB KV)
    k_mini = LI.kandydaci_okna(_MINICPM5_META, _MINICPM5_ROZMIAR, m1_dom, ub=512)
    assert k_mini[0]["miesci_sie"] is True
    assert (k_mini[0]["kontekst"], k_mini[0]["kv"]) == (262144, "q4_0")
    assert all(not (x["kontekst"] == 262144 and x["kv"] in ("f16", "q8_0")) for x in k_mini)
    assert "-ctk" in k_mini[0]["flagi"] and "q4_0" in k_mini[0]["flagi"]

    # przy większym -ub 1024 bufor obliczeń rośnie i plan schodzi z 262k na 131 072 q4_0
    k_mini_ub = LI.kandydaci_okna(_MINICPM5_META, _MINICPM5_ROZMIAR, m1_dom, ub=1024)
    assert (k_mini_ub[0]["kontekst"], k_mini_ub[0]["kv"]) == (131072, "q4_0")

    # Qwen3 8B Q4_K_M na M1 16 GB (4,68 GiB wag): odrzuca f16 (9,00 GiB) i q8_0 (4,78 GiB), wybiera 65 536 q4_0
    q8 = LI.KATALOG_MODELI["qwen3-8b"]
    k_q8 = LI.kandydaci_okna(q8["meta"], q8["rozmiar"], m1_dom, ub=512)
    assert k_q8[0]["miesci_sie"] is True
    assert (k_q8[0]["kontekst"], k_q8[0]["kv"]) == (LI.KONTEKST_MIN, "q4_0")
    assert "--override-kv" in k_q8[0]["flagi"]


@pytest.mark.skipif(os.name == "nt", reason="atrapa serwera to skrypt z #!")
def test_a2_start_sprawdzony_prawdziwa_odpowiedzia_i_logiem_metal_oom(tmp_path):
    """Zadanie A2 pkt 1: serwer, który odpowiada 200 na /health i /v1/models, ale loguje Metal Insufficient Memory
    i zwraca `Compute error.` na POST /v1/chat/completions, zostaje zabity z kodem `za_malo_pamieci` i zastąpiony
    lżejszym kandydatem; sukces dopiero po prawdziwej odpowiedzi."""
    if not LI._port_wolny():
        pytest.skip("port 8080 zajęty na maszynie testów")
    u = _uklad(tmp_path)
    proby_plik = tmp_path / "proby.jsonl"
    serwer = tmp_path / "bin" / "llama-server"
    serwer.parent.mkdir()
    serwer.write_text(f"""#!{sys.executable}
import json, pathlib, socketserver, sys
from http.server import BaseHTTPRequestHandler
a = sys.argv
okno = int(a[a.index("-c") + 1])
kv = a[a.index("-ctk") + 1] if "-ctk" in a else "f16"
log_p = pathlib.Path(a[a.index("--log-file") + 1]) if "--log-file" in a else None
zly = (okno >= 262144 and kv == "f16")
if log_p is not None and zly:
    with open(log_p, "a", encoding="utf-8") as f:
        f.write({repr(_MAC_LOG_OOM_START)})
class H(BaseHTTPRequestHandler):
    def do_GET(self):
        b = json.dumps({{"data": [{{"id": "MiniCPM5"}}]}}).encode()
        self.send_response(200); self.send_header("Content-Type", "application/json"); self.end_headers(); self.wfile.write(b)
    def do_POST(self):
        n = int(self.headers.get("Content-Length") or 0)
        body = json.loads(self.rfile.read(n).decode("utf-8")) if n > 0 else {{}}
        with open({repr(str(proby_plik))}, "a", encoding="utf-8") as f:
            f.write(json.dumps({{"okno": okno, "kv": kv, "body": body}}) + "\\n")
        if zly:
            if log_p is not None:
                with open(log_p, "a", encoding="utf-8") as f:
                    f.write({repr(_MAC_LOG_BACKEND_ERROR)})
            b = json.dumps({{"error": {{"message": "Compute error.", "type": "server_error"}}}}).encode()
            self.send_response(500); self.send_header("Content-Type", "application/json"); self.end_headers(); self.wfile.write(b)
            return
        b = json.dumps({{"choices": [{{"message": {{"role": "assistant", "content": "ok"}}}}]}}).encode()
        self.send_response(200); self.send_header("Content-Type", "application/json"); self.end_headers(); self.wfile.write(b)
    def log_message(self, *x): pass
socketserver.TCPServer.allow_reuse_address = True
socketserver.TCPServer((a[a.index("--host") + 1], int(a[a.index("--port") + 1])), H).serve_forever()
""", encoding="utf-8")
    serwer.chmod(0o755)
    model = tmp_path / "MiniCPM5.gguf"
    model.write_bytes(b"x")
    kandydaci = [
        {"kontekst": 262144, "kv": "f16", "flagi": ["-c", "262144"]},
        {"kontekst": 262144, "kv": "q4_0", "flagi": ["-c", "262144", "-ctk", "q4_0", "-ctv", "q4_0"]},
    ]
    proc, argv, ustawienie, lista = LI.uruchom_z_doborem_okna(
        u, serwer, model, ["-ngl", "99", "-fa", "on"], kandydaci, alias="MiniCPM5", limit_s=30, limit_proby_s=15,
    )
    try:
        assert ustawienie["kv"] == "q4_0" and "-ctk" in argv and "q4_0" in argv and "MiniCPM5" in lista
        proby = [json.loads(l) for l in proby_plik.read_text(encoding="utf-8").splitlines()]
        assert len(proby) == 2
        assert proby[0]["kv"] == "f16" and proby[1]["kv"] == "q4_0"
        assert proby[0]["body"]["max_tokens"] == 1 and proby[0]["body"]["messages"][0]["content"] == "ok"
    finally:
        LI._zakoncz_proces(proc, 5)


def test_a2_sprawdz_odpowiedz_wykrywa_oom_w_logu_mimo_http_200(tmp_path):
    """Nawet gdyby POST /v1/chat/completions oddał 200, wpis Insufficient Memory z tego startu w logu = za_malo_pamieci."""
    log_p = tmp_path / "llama.log"
    log_p.write_text("stara linia\n", encoding="utf-8")
    offset = log_p.stat().st_size

    class _Ok200(http.server.BaseHTTPRequestHandler):
        def do_POST(self):
            n = int(self.headers.get("Content-Length") or 0)
            if n > 0:
                self.rfile.read(n)
            with open(log_p, "a", encoding="utf-8") as f:
                f.write(_MAC_LOG_OOM_START)
            b = json.dumps({"choices": [{"message": {"role": "assistant", "content": "ok"}}]}).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.end_headers()
            self.wfile.write(b)

        def log_message(self, *_a):
            pass

    with socketserver.TCPServer(("127.0.0.1", 0), _Ok200) as srv:
        port = srv.server_address[1]
        t = threading.Thread(target=srv.serve_forever, daemon=True)
        t.start()
        try:
            with pytest.raises(LI.BladInstalacjiLokalnej) as exc:
                LI.sprawdz_odpowiedz_serwera(f"http://127.0.0.1:{port}/v1", "MiniCPM5", timeout=5.0,
                                             logi_od={log_p: offset})
            assert exc.value.kod == "za_malo_pamieci"
            assert "Insufficient Memory" in exc.value.komunikat or "command buffer" in exc.value.komunikat
        finally:
            srv.shutdown()


def test_a2_samonaprawa_obniza_kandydata_z_limitem_10_min_i_nadzorca_llama(tmp_path, monkeypatch):
    """Zadanie A2 pkt 3: samonaprawa obniża okno/KV w `<stan>/llama-server.json` (z prawdziwej konfiguracji Maca bez
    kwantyzacji KV), pilnuje limitu raz na 10 min, a `nadzorca.usluga_llama` wykrywa błąd backendu z `<logi>/llama.log`."""
    u = _uklad(tmp_path)
    binarka = u.program / "narzedzia" / "llama-cpp" / "llama-server"
    binarka.parent.mkdir(parents=True)
    binarka.write_text("#!/bin/sh\n", encoding="utf-8")
    gguf = u.dane / "models" / "hf" / "MiniCPM5-15B-A2.5B-Uncensored-IQ3_XXS.gguf"
    _gguf(gguf, {
        "block_count": 28, "embedding_length": 2048, "attention.head_count": 32, "attention.head_count_kv": 2,
        "attention.key_length": 128, "attention.value_length": 128, "context_length": 524288,
    }, arch="minicpm5_moe")
    m1_16 = LI.Sprzet("macos", "arm64", "macos-arm64", 16.0, "apple", "Apple Silicon", 10.7)
    monkeypatch.setattr(LI, "wykryj_sprzet", lambda **_k: m1_16)
    monkeypatch.setattr(LI, "_rozmiar_modelu_z_argv", lambda _a: (gguf, _MINICPM5_ROZMIAR))

    stare_argv = [
        str(binarka), "--host", "127.0.0.1", "--port", "8080", "-m", str(gguf),
        "--alias", "MiniCPM5-15B-A2.5B-Uncensored-GGUF", "-ngl", "99", "-fa", "on", "-np", "1",
        "--jinja", "-c", "262144", "--metrics",
    ]
    LI.zapisz_stan_uslugi(u, {
        "wlaczony": True, "argv": stare_argv, "binarka": str(binarka), "katalog": str(binarka.parent),
        "nadzor": "nadzorca", "model_id": "MiniCPM5-15B-A2.5B-Uncensored-GGUF",
        "nazwa": "MiniCPM5-15B-A2.5B-Uncensored-GGUF", "kontekst": 262144,
    })

    # 1. obniżenie z 262144 f16 -> 262144 q4_0 + dopisane -fit off i --log-file
    z1 = LI.obniz_kandydata_w_stanie(u, powod="backend is in error state", sprzet=m1_16, teraz=1000.0)
    assert z1 is not None and (z1["kontekst"], z1["kv"]) == (262144, "q4_0")
    assert "-ctk" in z1["argv"] and "q4_0" in z1["argv"] and "--log-file" in z1["argv"]

    # 2. ponowna próba przed upływem 10 min jest blokowana (brak pętli)
    assert LI.obniz_kandydata_w_stanie(u, powod="Compute error", sprzet=m1_16, teraz=1300.0) is None

    # 3. po 10 min kolejne obniżenie z 262144 q4_0 -> 131072 q4_0
    z2 = LI.obniz_kandydata_w_stanie(u, powod="Compute error", sprzet=m1_16, teraz=1601.0)
    assert z2 is not None and (z2["kontekst"], z2["kv"]) == (131072, "q4_0")

    # 4. usługa `llama` nadzorcy: przygotuj + wpis `backend is in error state` w `<logi>/llama.log` -> samonaprawa
    stan_przed = LI.wczytaj_stan_uslugi(u)
    LI.zapisz_stan_uslugi(u, {**stan_przed, "ostatnia_samonaprawa_ts": 0.0})
    usl = nadzorca.usluga_llama(u, {})
    assert usl is not None and usl.samonaprawa is not None
    usl.przygotuj()
    u.logi.mkdir(parents=True, exist_ok=True)
    with open(u.logi / "llama.log", "a", encoding="utf-8") as f:
        f.write(_MAC_LOG_BACKEND_ERROR)
    assert usl.gotowa([]) is False
    powod = usl.samonaprawa()
    assert powod is not None and "okno" in powod
    stan_po = LI.wczytaj_stan_uslugi(u)
    assert (stan_po["kontekst"], stan_po["kv"]) == (LI.KONTEKST_MIN, "q4_0")
    # druga samonaprawa od razu po pierwszej nie przechodzi
    with open(u.logi / "llama.log", "a", encoding="utf-8") as f:
        f.write(_MAC_LOG_BACKEND_ERROR)
    assert usl.gotowa([]) is False
    assert usl.samonaprawa() is None


def test_a2_uruchom_zainstalowany_naprawia_serwer_z_compute_error_i_hf_spada_na_mniejsza_kwantyzacje(tmp_path, monkeypatch):
    """Zadanie A2 pkt 1 i 3: `uruchom_zainstalowany` nie uznaje serwera z `Compute error.` za działający, tylko
    obniża kandydata i weryfikuje start prawdziwą odpowiedzią; `zainstaluj --hf` przy `za_malo_pamieci` schodzi na
    mniejszą kwantyzację z repozytorium i nigdy nie ogłasza sukcesu bez prawdziwej odpowiedzi."""
    u = _uklad(tmp_path)
    binarka = u.program / "narzedzia" / "llama-cpp" / "llama-server"
    binarka.parent.mkdir(parents=True)
    binarka.write_text("#!/bin/sh\n", encoding="utf-8")
    gguf = u.dane / "models" / "hf" / "MiniCPM5-IQ3_XXS.gguf"
    _gguf(gguf, {
        "block_count": 28, "embedding_length": 2048, "attention.head_count": 32, "attention.head_count_kv": 2,
        "attention.key_length": 128, "attention.value_length": 128, "context_length": 524288,
    }, arch="minicpm5_moe")
    m1_16 = LI.Sprzet("macos", "arm64", "macos-arm64", 16.0, "apple", "Apple Silicon", 10.7)
    monkeypatch.setattr(LI, "wykryj_sprzet", lambda **_k: m1_16)
    monkeypatch.setattr(LI, "_rozmiar_modelu_z_argv", lambda _a: (gguf, _MINICPM5_ROZMIAR))
    monkeypatch.setattr(LI, "zatrzymaj_poprzedni_serwer", lambda *_a, **_k: None)
    monkeypatch.setattr(LI, "_nadzorca_pilnuje_llamy", lambda _u: False)
    monkeypatch.setattr(LI.shutil, "which", lambda _n: None)

    LI.zapisz_stan_uslugi(u, {
        "wlaczony": True, "binarka": str(binarka), "katalog": str(binarka.parent),
        "argv": [str(binarka), "--host", "127.0.0.1", "--port", "8080", "-m", str(gguf), "-c", "262144"],
        "model_id": "MiniCPM5", "nazwa": "MiniCPM5", "kontekst": 262144,
    })

    class _FakeProc:
        def poll(self):
            return None

        def terminate(self):
            pass

        def wait(self, _t=None):
            return 0

    etapy_proby = []
    monkeypatch.setattr(LI, "_port_wolny", lambda *_a: bool(etapy_proby))
    monkeypatch.setattr(LI, "_kto_trzyma_port", lambda *_a: ([123], ""))
    monkeypatch.setattr(LI.local_ai, "modele", lambda _a, czas=1.5: {"MiniCPM5": {}})
    monkeypatch.setattr(LI, "_uruchom_proces_w_tle", lambda *_a, **_k: _FakeProc())
    monkeypatch.setattr(LI, "_czekaj_na_serwer", lambda *_a, **_k: {"MiniCPM5": {}})

    def fake_probe(_adres, _model="", **_kw):
        etapy_proby.append(LI.kv_z_argv(LI.wczytaj_stan_uslugi(u)["argv"]))
        if len(etapy_proby) == 1:
            raise LI.BladInstalacjiLokalnej("za_malo_pamieci", "Compute error.")
        return {"choices": [{"message": {"role": "assistant", "content": "ok"}}]}

    monkeypatch.setattr(LI, "sprawdz_odpowiedz_serwera", fake_probe)
    w = LI.uruchom_zainstalowany(u, limit_s=5.0, limit_proby_s=5.0)
    assert w["ok"] is True and w["juz_dzialal"] is False
    assert etapy_proby == ["f16", "q4_0"]

    # instalacja --hf bez wymuszonej kwantyzacji: spadek z większej kwantyzacji (Q6_K) na mniejszą (IQ3_XXS)
    u2 = _uklad(tmp_path / "hf")
    drzewo = [
        _wpis_hf("MiniCPM5-IQ3_XXS.gguf", _MINICPM5_ROZMIAR, _SHA_A),
        _wpis_hf("MiniCPM5-Q4_K_M.gguf", 9_301_334_272, _SHA_B),
    ]
    pobrane_kwanty = []

    def fake_mod_inst(mid, m_wpis, baza, **_k):
        pobrane_kwanty.append(m_wpis["pliki"][0]["cel"])
        kat = LI.modele.katalog(baza, m_wpis)
        kat.mkdir(parents=True, exist_ok=True)
        for p in m_wpis["pliki"]:
            _gguf(kat / p["cel"], {"block_count": 28, "embedding_length": 2048, "attention.head_count": 32,
                                   "attention.head_count_kv": 2, "attention.key_length": 128,
                                   "attention.value_length": 128, "context_length": 524288}, arch="minicpm5_moe")

    monkeypatch.setattr(LI.pobieracz, "zainstaluj", lambda *_a, **_k: binarka.parent)
    monkeypatch.setattr(LI.modele, "zainstaluj", fake_mod_inst)
    monkeypatch.setattr(LI.local_ai, "wlacz", lambda _u, _a, **kw: {"restart": ("bez_zmian", ""), "lista": kw.get("lista")})
    proby_hf = []

    def fake_uruchom_hf(u_, bin_, sc_, baza_, kand_, *, alias="", mmproj=None, limit_s=90.0):
        proby_hf.append(sc_.name)
        if "Q4_K_M" in sc_.name:
            raise LI.BladInstalacjiLokalnej("za_malo_pamieci", "Compute error.")
        argv_ = LI.polecenie_serwera(bin_, sc_, [*baza_, *kand_[0]["flagi"]], alias=alias,
                                     log_plik=LI.sciezka_logu_serwera(u_))
        return _FakeProc(), argv_, kand_[0], {alias: {"context_length": kand_[0]["kontekst"]}}

    monkeypatch.setattr(LI, "uruchom_z_doborem_okna", fake_uruchom_hf)
    mac_duzy = LI.Sprzet("macos", "arm64", "macos-arm64", 16.0, "apple", "Apple Silicon", 12.0)
    etapy_postepu = []
    w2 = LI.zainstaluj(
        u2, REPO, sprzet=mac_duzy, hf="AtomicChat/MiniCPM5-15B-A2.5B-Uncensored-GGUF",
        pasek=False, uruchom_serwer=True, pobierz_json=lambda _u: drzewo,
        postep=lambda ev: etapy_postepu.append(ev["etap"]),
    )
    assert pobrane_kwanty == ["MiniCPM5-Q4_K_M.gguf", "MiniCPM5-IQ3_XXS.gguf"]
    assert proby_hf == ["MiniCPM5-Q4_K_M.gguf", "MiniCPM5-IQ3_XXS.gguf"]
    assert w2["ok"] is True and w2["kwantyzacja"] == "IQ3_XXS" and "gotowe" in etapy_postepu


# ----------------------------------------------------------------------------------------------- Zadanie B: MLX (Apple Silicon)

_QWEN3_8B_MLX_CONFIG = {
    "architectures": ["Qwen3ForCausalLM"],
    "head_dim": 128,
    "hidden_size": 4096,
    "max_position_embeddings": 40960,
    "model_type": "qwen3",
    "num_attention_heads": 32,
    "num_hidden_layers": 36,
    "num_key_value_heads": 8,
    "quantization": {"group_size": 64, "bits": 4},
    "torch_dtype": "bfloat16",
}


def _git_oid_bajtow(dane: bytes) -> str:
    h = hashlib.sha1()
    h.update(f"blob {len(dane)}\0".encode("ascii"))
    h.update(dane)
    return h.hexdigest()


def _wpis_hf_git(sciezka: str, rozmiar: int, oid: str = "a" * 40) -> dict:
    return {"type": "file", "path": sciezka, "size": rozmiar, "oid": oid}


def test_mlx_rozpoznanie_rozmiar_i_limit_apple_z_a2():
    """Punkt 1 (Zadanie B): rozpoznanie repo MLX (`config.json` + `*.safetensors`), rozmiar = suma wag,
    KV z `config.json` (`head_dim` albo `hidden_size/num_attention_heads`) i limit GPU Apple z A2."""
    # parsuj_link_hf akceptuje repo MLX oraz linki do config.json i .safetensors
    s_repo = LI.parsuj_link_hf("https://huggingface.co/mlx-community/Qwen3-8B-4bit")
    assert (s_repo.org, s_repo.repo) == ("mlx-community", "Qwen3-8B-4bit")
    s_cfg = LI.parsuj_link_hf("https://huggingface.co/mlx-community/Qwen3-8B-4bit/blob/main/config.json")
    assert s_cfg.plik == "config.json"
    s_st = LI.parsuj_link_hf("https://huggingface.co/mlx-community/Qwen3-8B-4bit/resolve/main/model.safetensors")
    assert s_st.plik == "model.safetensors"

    drzewo = [
        _wpis_hf_git("README.md", 857),
        _wpis_hf_git(".gitattributes", 1570),
        _wpis_hf_git("config.json", 939),
        _wpis_hf_git("tokenizer_config.json", 9706),
        _wpis_hf_git("model.safetensors.index.json", 64065),
        _wpis_hf("tokenizer.json", 11_422_654, _SHA_B),
        _wpis_hf("model.safetensors", 4_607_835_174, _SHA_A),
    ]

    def atrapa_hf(url: str):
        if "/tree/" in url:
            return drzewo
        if url.endswith("/config.json"):
            return _QWEN3_8B_MLX_CONFIG
        return {}

    mac16 = LI.Sprzet("macos", "arm64", "macos-arm64", 16.0, "apple", "Apple Silicon", 10.7)
    info = LI.sprawdz_hf("https://huggingface.co/mlx-community/Qwen3-8B-4bit", sprzet=mac16, pobierz_json=atrapa_hf)
    assert info["format"] == "mlx" and info["format_etykieta"] == "MLX (Apple Silicon)"
    assert info["obslugiwany"] is True and info["powod"] == ""
    assert len(info["kwantyzacje"]) == 1  # jedno repo MLX = jeden wariant, bez zgadywania
    w0 = info["kwantyzacje"][0]
    assert w0["kwantyzacja"] == "4bit"
    assert w0["rozmiar"] == 4_607_835_174  # rozmiar = suma plików wag
    assert w0["miesci_sie"] is True and w0["tryb"] == "gpu"

    plan = LI.plan_hf(REPO, "https://huggingface.co/mlx-community/Qwen3-8B-4bit", sprzet=mac16, pobierz_json=atrapa_hf)
    assert plan["mozliwy"] is True and plan["silnik"] == "mlx" and plan["format"] == "mlx"
    assert plan["venv"] == "mlx-lm"
    assert plan["model"]["kontekst"] == LI.KONTEKST_MIN and plan["model"]["okno_treningu"] == 40960
    assert "--kv-bits" in plan["parametry"]

    # bez `head_dim`: fallback do `hidden_size // num_attention_heads`
    meta_bez_hd = LI.metadane_mlx({
        "num_hidden_layers": 32, "hidden_size": 4096, "num_attention_heads": 32,
        "num_key_value_heads": 8, "max_position_embeddings": 131072, "model_type": "llama",
    })
    assert meta_bez_hd["wymiar_klucza"] == 128 and meta_bez_hd["okno_treningu"] == 131072

    # zbyt ciężkie wagi MLX (12 GB) nie mieszczą się w limicie 10,67 GiB na M1 16 GB
    drzewo_duze = [_wpis_hf_git("config.json", 939), _wpis_hf("model.safetensors", 12_800_000_000, _SHA_A)]
    info_duze = LI.sprawdz_hf(
        "mlx-community/Qwen3-32B-4bit", sprzet=mac16,
        pobierz_json=lambda u: drzewo_duze if "/tree/" in u else _QWEN3_8B_MLX_CONFIG,
    )
    assert info_duze["kwantyzacje"][0]["miesci_sie"] is False and info_duze["kwantyzacje"][0]["tryb"] == "za_duzy"

    # zwykłe repo PyTorch (bez quantization, bez mlx w nazwie i bez tagu mlx) nie jest uznawane za MLX
    cfg_pt = {k: v for k, v in _QWEN3_8B_MLX_CONFIG.items() if k != "quantization"}
    with pytest.raises(LI.BladInstalacjiLokalnej) as exc_pt:
        LI.sprawdz_hf(
            "Qwen/Qwen3-8B", sprzet=mac16,
            pobierz_json=lambda u: drzewo if "/tree/" in u else (cfg_pt if u.endswith("config.json") else {"tags": ["transformers"]}),
        )
    assert exc_pt.value.kod == "hf_brak_gguf"

    # repo MLX z kilkoma podkatalogami kwantyzacji: pokazuje oba warianty
    drzewo_multi = [
        _wpis_hf_git("4bit/config.json", 900),
        _wpis_hf("4bit/model.safetensors", 4_200_000_000, _SHA_A),
        _wpis_hf_git("8bit/config.json", 900),
        _wpis_hf("8bit/model.safetensors", 8_200_000_000, _SHA_B),
    ]
    info_multi = LI.sprawdz_hf(
        "mlx-community/Test-Multi", sprzet=mac16,
        pobierz_json=lambda u: drzewo_multi if "/tree/" in u else {
            **_QWEN3_8B_MLX_CONFIG, "quantization": {"group_size": 64, "bits": 8 if "/8bit/" in u else 4},
        },
    )
    assert [k["kwantyzacja"] for k in info_multi["kwantyzacje"]] == ["4bit", "8bit"]


def test_mlx_na_nie_apple_silicon_mowi_wprost_i_podpowiada_gguf(tmp_path):
    """Punkt 1 (Zadanie B): na Linux/Windows/Intel plan wprost mówi, że MLX działa tylko na Apple Silicon,
    i podpowiada wersję GGUF; `zainstaluj` odmawia z jasnym kodem."""
    drzewo = [_wpis_hf_git("config.json", 939), _wpis_hf("model.safetensors", 4_607_835_174, _SHA_A)]
    atrapa = lambda u: drzewo if "/tree/" in u else _QWEN3_8B_MLX_CONFIG
    for sprz in (
        LI.Sprzet("linux", "x64", "linux-x64", 32.0, "nvidia", "RTX 4070", 12.0),
        LI.Sprzet("windows", "x64", "windows-x64", 16.0, "brak"),
        LI.Sprzet("macos", "x64", "macos-x64", 16.0, "brak"),
    ):
        info = LI.sprawdz_hf("https://huggingface.co/mlx-community/Qwen3-8B-4bit", sprzet=sprz, pobierz_json=atrapa)
        assert info["format"] == "mlx" and info["obslugiwany"] is False
        assert "Apple Silicon" in info["powod"] and "GGUF" in info["powod"] and "Qwen3-8B-GGUF" in info["powod"]
        assert "—" not in info["powod"] and "–" not in info["powod"]

        plan = LI.plan_hf(REPO, "https://huggingface.co/mlx-community/Qwen3-8B-4bit", sprzet=sprz, pobierz_json=atrapa)
        assert plan["mozliwy"] is False and "Apple Silicon" in plan["powod"] and "GGUF" in plan["powod"]

    u = _uklad(tmp_path / "lin")
    with pytest.raises(LI.BladInstalacjiLokalnej) as exc:
        LI.zainstaluj(
            u, REPO, sprzet=LI.Sprzet("linux", "x64", "linux-x64", 32.0, "brak"),
            hf="mlx-community/Qwen3-8B-4bit", pasek=False, pobierz_json=atrapa,
        )
    assert exc.value.kod == "mlx_tylko_apple_silicon"


def test_mlx_sprawdz_odpowiedz_reasoning_i_samonaprawa(tmp_path, monkeypatch):
    """Punkt 3 (Zadanie B): `sprawdz_odpowiedz_serwera` akceptuje `content: null` + `reasoning` modelu myślącego,
    odrzuca całkiem pustą odpowiedź; samonaprawa MLX schodzi po `--kv-bits` i kroku prefillu bez flag llama.cpp."""
    odpowiedzi = [
        {"choices": [{"message": {"role": "assistant", "content": None, "reasoning": "Hm, ok."}}]},
        {"choices": [{"message": {"role": "assistant", "content": None, "reasoning": None}}]},
        {"choices": [None]}, {"choices": [{}]}, {"choices": [{"message": []}]},
        {"choices": [{"message": {"content": 1}}]}, {"choices": [{"message": {"tool_calls": [{}]}}]},
        {"choices": [{"message": {"reasoning": " \n\t"}}]}, {"choices": [{"text": " "}]},
        {"choices": [{"message": {"tool_calls": [{"id": "bez funkcji"}]}}]},
        {"choices": [{"text": "OK"}]},
    ]
    zadania = []

    class _H(http.server.BaseHTTPRequestHandler):
        def do_POST(self):
            ln = int(self.headers.get("Content-Length") or 0)
            zadania.append(json.loads(self.rfile.read(ln).decode()))
            odp = odpowiedzi.pop(0)
            cialo = json.dumps(odp).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(cialo)))
            self.end_headers()
            self.wfile.write(cialo)

        def log_message(self, *_a):
            pass

    srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), _H)
    port = srv.server_address[1]
    t = threading.Thread(target=srv.serve_forever, daemon=True)
    t.start()
    try:
        adres = f"http://127.0.0.1:{port}/v1"
        res = LI.sprawdz_odpowiedz_serwera(adres, "mlx-model", timeout=5.0, max_tokens=16)
        assert res["choices"][0]["message"]["reasoning"] == "Hm, ok."
        assert zadania[0]["max_tokens"] == 16
        while len(odpowiedzi) > 1:
            with pytest.raises(LI.BladInstalacjiLokalnej) as exc_pusta:
                LI.sprawdz_odpowiedz_serwera(adres, "mlx-model", timeout=5.0, max_tokens=16)
            assert exc_pusta.value.kod == "serwer_blad"
            assert "nieprawidłową" in exc_pusta.value.komunikat and "invalid" in exc_pusta.value.komunikat_en
        assert LI.sprawdz_odpowiedz_serwera(adres, "mlx-model")["choices"][0]["text"] == "OK"
    finally:
        srv.shutdown()
        srv.server_close()

    # samonaprawa MLX w `<stan>/llama-server.json`: f16 -> --kv-bits 8 -> --kv-bits 4
    u = _uklad(tmp_path / "mlx_fix")
    py_mlx = tmp_path / "venv" / "bin" / "python"
    py_mlx.parent.mkdir(parents=True)
    py_mlx.write_text("#!/bin/sh\n", encoding="utf-8")
    kat_m = u.jarvo_dane / "models" / "hf" / "mlx-community--Qwen3-8B-4bit"
    kat_m.mkdir(parents=True)
    argv0 = LI.polecenie_serwera_mlx(py_mlx, kat_m, ["--prompt-cache-size", "1"], port=8091)
    LI.zapisz_stan_uslugi(u, {
        "wlaczony": True, "silnik": "mlx", "backend": "mlx", "binarka": str(py_mlx), "katalog": str(kat_m),
        "argv": argv0, "host": LI.HOST, "port": 8091, "adres": "http://127.0.0.1:8091/v1",
        "model_id": "Qwen3-8B-4bit", "model_api_id": str(kat_m.resolve()), "kontekst": LI.KONTEKST_MIN, "kv": "f16",
    })
    z1 = LI.obniz_kandydata_w_stanie(u, powod="Insufficient Memory", wymus=True)
    assert z1 is not None and z1["kv"] == "q8_0" and "--kv-bits" in z1["argv"] and "8" in z1["argv"]
    assert "--metrics" not in z1["argv"] and "-fit" not in z1["argv"] and "--log-file" not in z1["argv"]
    z2 = LI.obniz_kandydata_w_stanie(u, powod="Insufficient Memory", wymus=True)
    assert z2 is not None and z2["kv"] == "q4_0" and "4" in z2["argv"]
    # krok czytania jest już najmniejszy (256, jarvo/mlx_serwer.py), więc po q4 przy oknie minimalnym nic lżejszego
    assert LI.obniz_kandydata_w_stanie(u, powod="Insufficient Memory", wymus=True) is None
    assert LI._prefill_step_z_argv(["x", "--prefill-step-size=1024"], 256) == 1024

    # przygotuj_usluge dla MLX daje HF_HOME Jarva i HF_HUB_OFFLINE=1
    przyg = LI.przygotuj_usluge(u)
    assert przyg["silnik"] == "mlx" and przyg["env"]["HF_HOME"] == str(u.cache / "hf")
    assert przyg["env"]["HF_HUB_OFFLINE"] == "1" and przyg["env"]["PYTHONUNBUFFERED"] == "1"


@pytest.mark.skipif(sys.platform == "win32", reason="MLX działa tylko na macOS; atrapa serwera to skrypt powłoki")
def test_mlx_pelna_instalacja_pobranie_usluga_i_podpiecie(tmp_path, monkeypatch):
    """Punkty 2-4 (Zadanie B): pełna instalacja MLX z lokalnego serwera plików (sha256 dla LFS, git-oid dla config.json)
    do `<dane>/jarvo/models/hf/<org>--<repo>`, wspólny venv `mlx-lm`, zapis `<stan>/llama-server.json` z `silnik: mlx`,
    prawdziwy proces HTTP serwera i podpięcie dostawcy `local-ai`."""
    waga_bytes = b"SAFETENSORS-MOCK-WEIGHTS" * 1024
    waga_sha = hashlib.sha256(waga_bytes).hexdigest()
    cfg_bytes = json.dumps(_QWEN3_8B_MLX_CONFIG).encode("utf-8")
    cfg_oid = _git_oid_bajtow(cfg_bytes)
    tok_bytes = json.dumps({"tokenizer_class": "Qwen2Tokenizer"}).encode("utf-8")
    tok_oid = _git_oid_bajtow(tok_bytes)
    pliki_serwer = {
        "/model.safetensors": waga_bytes,
        "/config.json": cfg_bytes,
        "/tokenizer_config.json": tok_bytes,
    }

    class _PlikiH(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            dane = pliki_serwer.get(self.path)
            if dane is None:
                self.send_response(404)
                self.end_headers()
                return
            self.send_response(200)
            self.send_header("Content-Length", str(len(dane)))
            self.end_headers()
            self.wfile.write(dane)

        def log_message(self, *_a):
            pass

    fsrv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), _PlikiH)
    fport = fsrv.server_address[1]
    threading.Thread(target=fsrv.serve_forever, daemon=True).start()

    # prawdziwy lekki proces Pythona udający `python -u -m mlx_lm server --model ... --host ... --port ...`
    fake_py = tmp_path / "mlx_venv" / "bin" / "python"
    fake_py.parent.mkdir(parents=True)
    fake_py.write_text(
        f"#!{sys.executable}\n"
        "import http.server, json, pathlib, sys\n"
        "args = sys.argv[1:]\n"
        "model = pathlib.Path(args[args.index('--model') + 1]).resolve()\n"
        "host = args[args.index('--host') + 1]\n"
        "port = int(args[args.index('--port') + 1])\n"
        "class H(http.server.BaseHTTPRequestHandler):\n"
        "    def do_GET(self):\n"
        "        if self.path == '/v1/models':\n"
        "            b = json.dumps({'object': 'list', 'data': [{'id': str(model), 'object': 'model'}]}).encode()\n"
        "            self.send_response(200); self.send_header('Content-Type', 'application/json')\n"
        "            self.send_header('Content-Length', str(len(b))); self.end_headers(); self.wfile.write(b)\n"
        "        else:\n"
        "            self.send_response(404); self.end_headers()\n"
        "    def do_POST(self):\n"
        "        ln = int(self.headers.get('Content-Length') or 0); self.rfile.read(ln)\n"
        "        print('INFO - Prompt processing progress: 24/25', file=sys.stderr, flush=True)\n"
        "        b = json.dumps({'choices': [{'message': {'role': 'assistant', 'content': None, 'reasoning': 'ok'}}]}).encode()\n"
        "        self.send_response(200); self.send_header('Content-Type', 'application/json')\n"
        "        self.send_header('Content-Length', str(len(b))); self.end_headers(); self.wfile.write(b)\n"
        "    def log_message(self, *_a): pass\n"
        "print(f'INFO - Starting httpd at {host} on port {port}...', file=sys.stderr, flush=True)\n"
        "http.server.ThreadingHTTPServer((host, port), H).serve_forever()\n",
        encoding="utf-8",
    )
    fake_py.chmod(0o755)

    u = _uklad(tmp_path / "jarvo_mlx")
    drzewo = [
        _wpis_hf("model.safetensors", len(waga_bytes), waga_sha),
        _wpis_hf_git("config.json", len(cfg_bytes), cfg_oid),
        _wpis_hf_git("tokenizer_config.json", len(tok_bytes), tok_oid),
    ]
    monkeypatch.setattr(LI, "_url_pliku_hf", lambda _s, sc: f"http://127.0.0.1:{fport}/{sc}")
    monkeypatch.setattr(LI, "_zapewnij_venv_mlx", lambda *_a, **_k: fake_py)
    monkeypatch.setattr(LI, "_nadzorca_pilnuje_llamy", lambda _u: False)
    podpiete = {}
    monkeypatch.setattr(LI.local_ai, "wlacz", lambda _u, adres, **kw: (podpiete.update({"adres": adres, **kw}) or {"restart": ("bez_zmian", "")}))

    postepy = []
    mac16 = LI.Sprzet("macos", "arm64", "macos-arm64", 16.0, "apple", "Apple Silicon", 10.7)
    try:
        wynik = LI.zainstaluj(
            u, REPO, sprzet=mac16, hf="https://huggingface.co/mlx-community/Qwen3-8B-4bit",
            domyslny=True, pasek=False, uruchom_serwer=True,
            pobierz_json=lambda url: drzewo if "/tree/" in url else _QWEN3_8B_MLX_CONFIG,
            postep=lambda ev: postepy.append(ev),
        )
        assert wynik["ok"] is True and wynik["silnik"] == "mlx" and wynik["kontekst"] == LI.KONTEKST_MIN
        kat_mod = u.jarvo_dane / "models" / "hf" / "mlx-community--Qwen3-8B-4bit"
        assert (kat_mod / "model.safetensors").read_bytes() == waga_bytes
        assert (kat_mod / "config.json").is_file() and (kat_mod / LI.modele.ZNACZNIK).is_file()
        assert LI.modele.gotowy(kat_mod, {"rewizja": "main", "pliki": [
            {"cel": "model.safetensors", "sha256": waga_sha, "rozmiar": len(waga_bytes)},
            {"cel": "config.json", "git_oid": cfg_oid, "rozmiar": len(cfg_bytes)},
            {"cel": "tokenizer_config.json", "git_oid": tok_oid, "rozmiar": len(tok_bytes)},
        ]}, mlx=True)

        stan_u = LI.wczytaj_stan_uslugi(u)
        assert stan_u["silnik"] == "mlx" and stan_u["wlaczony"] is True
        assert str(LI.sciezka_serwera_mlx(REPO)) in stan_u["argv"] and "-m" not in stan_u["argv"]
        assert "--kv-bits" in stan_u["argv"] and stan_u["argv"][stan_u["argv"].index("--kv-bits") + 1] == "4"
        assert str(kat_mod) in stan_u["argv"]
        assert podpiete["adres"] == stan_u["adres"] and podpiete["domyslny"] is True
        assert podpiete["lista"][str(kat_mod.resolve())]["context_length"] == LI.KONTEKST_MIN
        assert any(ev["etap"] == "model" and ev["pobrano"] > 0 for ev in postepy)
        assert postepy[-1]["etap"] == "gotowe"

        # sprawdź też wykrywanie serwera MLX w `hq/plugin/lokalne.py` (port na liście, `/v1/models` bez pól llama.cpp)
        from hq.plugin import lokalne as lok_mod
        assert any(p == 8091 and n == "MLX" for p, n in lok_mod.PORTY)
        odp_mod = lok_mod.sprawdz(stan_u["adres"])
        assert str(kat_mod.resolve()) in odp_mod
        assert odp_mod[str(kat_mod.resolve())]["context_length"] == 40960
        lok = lok_mod.Lokalne(
            porty=((stan_u["port"], "MLX"),),
            instalator=lambda: (LI, u, REPO),
        )
        wyk = lok.serwery(odswiez=True)
        assert len(wyk) == 1 and wyk[0]["nazwa"] == "MLX" and str(kat_mod.resolve()) in wyk[0]["modele"]
    finally:
        # posprzątaj proces pomocniczy z portu MLX i serwer plików
        LI.zatrzymaj_poprzedni_serwer(u, limit_s=5.0)
        fsrv.shutdown()
        fsrv.server_close()


def test_katalog_hf_mlx_ma_hub(tmp_path):
    """mlx_lm server pada na /v1/models (CacheNotFound), gdy w HF_HOME nie ma katalogu hub/ (Mac 10.12)."""
    from types import SimpleNamespace
    from jarvo import lokalny_instalator as li
    k = li._katalog_hf_mlx(SimpleNamespace(cache=tmp_path / "cache"))
    assert k == tmp_path / "cache" / "hf" and (k / "hub").is_dir()


def test_polecana_kwantyzacja_do_4_bitow():
    """11.12 Mac M1: okno z linku poleciło Q8_0 (4,4 GB), które pisało 4 t/s; polecana ma być największa do 4 bitów."""
    from jarvo import lokalny_instalator as li
    assert [li.bity_kwantyzacji(x) for x in ("Q4_K_M", "IQ3_XXS", "Q8_0", "4bit", "8bit", "BF16", "UD-Q4_K_XL")] == \
        [4, 3, 8, 4, 8, 16, 4]
    grupa = [{"id": "IQ3_XXS", "rozmiar": 20}, {"id": "Q4_K_M", "rozmiar": 26}, {"id": "Q8_0", "rozmiar": 44}]
    assert li.wybor_kwantyzacji(grupa)["id"] == "Q4_K_M"
    assert li.wybor_kwantyzacji([{"id": "Q8_0", "rozmiar": 44}, {"id": "Q6_K", "rozmiar": 33}])["id"] == "Q8_0"


def test_stop_przerywa_czytanie_mlx(tmp_path, monkeypatch):
    """11.12 Mac M1: po Stopie `mlx_lm server` czytał dalej 37 908 tokenów i Mac wpadł w swap; Stop w trakcie czytania
    restartuje usługę przez nadzorcę, a po skończonym czytaniu albo przy llama-server nie rusza niczego."""
    from jarvo import lokalny_instalator as li, nadzorca, sciezki
    u = sciezki.uklad({"JARVO_ROOT": str(tmp_path / "j")})
    log = tmp_path / "mlx-server.log"
    restarty = []
    monkeypatch.setattr(li, "_nadzorca_pilnuje_llamy", lambda _u: True)
    monkeypatch.setattr(nadzorca, "polacz", lambda _u: types.SimpleNamespace(restart=restarty.append))
    li.zapisz_stan_uslugi(u, {"silnik": "mlx", "log_plik": str(log), "wlaczony": True})
    log.write_text("INFO - Prompt processing progress: 0/37908\nINFO - Prompt processing progress: 2048/37908\n")
    assert li.przerwij_czytanie_mlx(u) is True and restarty == [nadzorca.LLAMA]
    log.write_text(log.read_text() + "INFO - Starting httpd at 127.0.0.1 on port 8091...\n")      # już po restarcie
    assert li.przerwij_czytanie_mlx(u) is False
    log.write_text("INFO - Prompt processing progress: 0/667\nINFO - Prompt processing progress: 667/667\n")
    assert li.przerwij_czytanie_mlx(u) is False
    li.zapisz_stan_uslugi(u, {"silnik": "llama", "log_plik": str(log), "wlaczony": True})
    log.write_text("INFO - Prompt processing progress: 0/37908\n")
    assert li.przerwij_czytanie_mlx(u) is False and restarty == [nadzorca.LLAMA]


def test_zadanie_d_domyslnie_q4_i_najwieksze_okno_m1_mlx_oraz_linux_cpu_8gb():
    """Zadanie D: domyślnie KV q4 i największe mieszczące się okno na Macu M1 16 GB (MLX, Nanbeige 3B -> q4_0,
    262 144, bez `--prefill-step-size`) oraz na Linuksie CPU 8 GB (llama.cpp, Qwen3 4B -> q4_0, 65 536)."""
    nanbeige_meta = LI.metadane_mlx({
        "model_type": "llama", "num_hidden_layers": 22, "hidden_size": 3072, "num_attention_heads": 48,
        "num_key_value_heads": 8, "head_dim": 128, "max_position_embeddings": 524288,
    })
    m1 = LI.Sprzet("macos", "arm64", "macos-arm64", 16.0, "apple", "M1", 0.0)
    k_mlx = LI.kandydaci_okna_mlx(nanbeige_meta, 2_000_000_000, m1)
    assert k_mlx[0]["miesci_sie"] is True
    assert (k_mlx[0]["kontekst"], k_mlx[0]["kv"]) == (262144, "q4_0")
    assert k_mlx[0]["flagi"] == ["--prompt-cache-size", "1", "--kv-bits", "4"]
    assert "--prefill-step-size" not in k_mlx[0]["flagi"]
    # kolejność KV: q4_0 przed q8_0 przed f16, w ramach KV okna malejąco
    kolej = [x["kv"] for x in k_mlx]
    assert kolej.index("q4_0") < kolej.index("q8_0") < kolej.index("f16")
    q4_okna = [x["kontekst"] for x in k_mlx if x["kv"] == "q4_0"]
    assert q4_okna == [262144, 131072, 65536]

    # Linux CPU 8 GB z Qwen3 4B (llama.cpp): q4_0 i okno 65 536 z flagami `-ctk q4_0 -ctv q4_0`
    q4 = LI.KATALOG_MODELI["qwen3-4b"]
    cpu8 = LI.Sprzet("linux", "x64", "linux-x64", 8.0, "brak")
    k_cpu = LI.kandydaci_okna(q4["meta"], q4["rozmiar"], cpu8)
    assert k_cpu[0]["miesci_sie"] is True
    assert (k_cpu[0]["kontekst"], k_cpu[0]["kv"]) == (LI.KONTEKST_MIN, "q4_0")
    assert k_cpu[0]["flagi"][:6] == ["-c", "65536", "-ctk", "q4_0", "-ctv", "q4_0"]
    # nawet przy dużym RAM (32 GB CPU) i dużym oknie treningu domyślnie wygrywa q4_0 z największym oknem (262 144)
    cpu32 = LI.Sprzet("linux", "x64", "linux-x64", 32.0, "brak")
    k_cpu32 = LI.kandydaci_okna({**q4["meta"], "okno_treningu": 262144}, q4["rozmiar"], cpu32)
    assert (k_cpu32[0]["kontekst"], k_cpu32[0]["kv"]) == (262144, "q4_0")


def test_stare_ustawienie_mlx_przeliczone_przed_startem(tmp_path, monkeypatch):
    """Zadanie D pkt 3: stare polecenie MLX (`-m mlx_lm server`, f16 albo `--prefill-step-size`) przechodzi przy
    starcie usługi na `jarvo/mlx_serwer.py` i domyślne KV q4 z największym oknem (262 144), aktualizuje stan usługi
    oraz dostawcę `local-ai`, a drugi start nie zmienia już niczego (idempotentnie)."""
    from jarvo import lokalny_instalator as li, sciezki
    u = sciezki.uklad({"JARVO_ROOT": str(tmp_path / "j")})
    kat = tmp_path / "model"
    kat.mkdir()
    (kat / "config.json").write_text(json.dumps({
        "model_type": "llama", "num_hidden_layers": 22, "hidden_size": 3072, "num_attention_heads": 48,
        "num_key_value_heads": 8, "head_dim": 128, "max_position_embeddings": 524288}), encoding="utf-8")
    with open(kat / "model.safetensors", "wb") as f:
        f.truncate(2_000_000_000)
    monkeypatch.setattr(li, "wykryj_sprzet", lambda: li.Sprzet(
        system="macos", arch="arm64", platforma="macos-arm64", ram_gb=16, gpu_typ="apple", gpu_nazwa="M1",
        vram_gb=0, sterownik="", wired_limit_mb=0))
    zapisane_local_ai: list[dict] = []
    monkeypatch.setattr(li.local_ai, "ustawienie", lambda _u: {"wlaczony": True, "adres": "http://127.0.0.1:8091/v1"})
    monkeypatch.setattr(li.local_ai, "_zapisz", lambda _u, _ust, lista: zapisane_local_ai.append(lista))

    skrypt = str(li.sciezka_serwera_mlx())
    stare_warianty = [
        ["/py", "-u", "-m", "mlx_lm", "server", "--model", str(kat), "--host", "127.0.0.1", "--port", "8091",
         "--prompt-cache-size", "1", "--kv-bits", "4"],
        ["/py", "-u", "-m", "mlx_lm", "server", "--model", str(kat), "--host", "127.0.0.1", "--port", "8091",
         "--prompt-cache-size", "1"],
        ["/py", "-u", skrypt, "--model", str(kat), "--host", "127.0.0.1", "--port", "8091",
         "--prompt-cache-size", "1", "--kv-bits", "4", "--prefill-step-size", "128"],
    ]
    for stare in stare_warianty:
        zapisane_local_ai.clear()
        li.zapisz_stan_uslugi(u, {
            "silnik": "mlx", "katalog": str(kat), "argv": stare, "kontekst": 65536, "kv": "f16",
            "model_id": "nanbeige", "model_api_id": str(kat.resolve()),
        })
        pol = li.przygotuj_usluge(u)
        assert pol["argv"][:3] == ["/py", "-u", skrypt]
        assert "-m" not in pol["argv"] and "--prefill-step-size" not in pol["argv"]
        assert pol["argv"][-4:] == ["--prompt-cache-size", "1", "--kv-bits", "4"]
        stan_po = li.wczytaj_stan_uslugi(u)
        assert (stan_po["kontekst"], stan_po["kv"]) == (262144, "q4_0")
        assert zapisane_local_ai == [{str(kat.resolve()): {"context_length": 262144}}]
        # drugi start bez zmian i bez ponownego zapisu
        zapisane_local_ai.clear()
        assert li.przygotuj_usluge(u)["argv"] == pol["argv"]
        assert zapisane_local_ai == []

    # krok 1024 ustawiony przez samonaprawę na nowym uruchamiaczu nie jest cofany
    po_naprawie = ["/py", "-u", skrypt, "--model", str(kat), "--host", "127.0.0.1", "--port", "8091",
                   "--prompt-cache-size", "1", "--kv-bits", "4", "--prefill-step-size", "1024"]
    li.zapisz_stan_uslugi(u, {
        "silnik": "mlx", "katalog": str(kat), "argv": po_naprawie, "kontekst": 65536, "kv": "q4_0",
        "ostatnia_samonaprawa_ts": 1234.0,
    })
    assert li.przygotuj_usluge(u)["argv"] == po_naprawie


def test_przerwij_czytanie_mlx_czyta_log_nadzorcy(tmp_path, monkeypatch):
    """Regresja E: pod nadzorcą stdout/stderr `mlx_serwer.py` trafia do `<logi>/llama.log`, a nie do
    `stan['log_plik']` (`<stan>/logs/mlx-server.log`). Stop w trakcie czytania musi czytać aktywny log nadzorcy."""
    from jarvo import lokalny_instalator as li, nadzorca, sciezki
    u = sciezki.uklad({"JARVO_ROOT": str(tmp_path / "j")})
    u.logi.mkdir(parents=True, exist_ok=True)
    stary_log = u.stan / "logs" / "mlx-server.log"
    stary_log.parent.mkdir(parents=True, exist_ok=True)
    stary_log.write_text("INFO - Prompt processing progress: 25/25\n", encoding="utf-8")
    os.utime(stary_log, (1000.0, 1000.0))

    log_nadzorcy = u.logi / "llama.log"
    log_nadzorcy.write_text("INFO - Prompt processing progress: 2048/37908\n", encoding="utf-8")
    os.utime(log_nadzorcy, (2000.0, 2000.0))

    restarty: list[str] = []
    monkeypatch.setattr(li, "_nadzorca_pilnuje_llamy", lambda _u: True)
    monkeypatch.setattr(nadzorca, "polacz", lambda _u: types.SimpleNamespace(restart=restarty.append))
    li.zapisz_stan_uslugi(u, {"silnik": "mlx", "log_plik": str(stary_log), "wlaczony": True})
    assert li.przerwij_czytanie_mlx(u) is True and restarty == [nadzorca.LLAMA]

    # także gdy stan['log_plik'] w ogóle nie istnieje na dysku
    stary_log.unlink()
    restarty.clear()
    assert li.przerwij_czytanie_mlx(u) is True and restarty == [nadzorca.LLAMA]


def test_migracja_mlx_nie_cofa_fallbacku_f16_ani_samonaprawy_po_update(tmp_path, monkeypatch):
    """Regresja E: celowy fallback na `f16` (`kv_rezerwa: True`) oraz zmiana ścieżki `mlx_serwer.py` przy
    `jarvo update` po samonaprawie nie mogą cofać ustawień okna/KV/kroku i wpędzać usługi w pętlę restartów."""
    from jarvo import lokalny_instalator as li, sciezki
    u = sciezki.uklad({"JARVO_ROOT": str(tmp_path / "j")})
    kat = tmp_path / "model"
    kat.mkdir()
    (kat / "config.json").write_text(json.dumps({
        "model_type": "llama", "num_hidden_layers": 22, "hidden_size": 3072, "num_attention_heads": 48,
        "num_key_value_heads": 8, "head_dim": 128, "max_position_embeddings": 524288}), encoding="utf-8")
    with open(kat / "model.safetensors", "wb") as f:
        f.truncate(2_000_000_000)
    monkeypatch.setattr(li, "wykryj_sprzet", lambda: li.Sprzet(
        system="macos", arch="arm64", platforma="macos-arm64", ram_gb=16, gpu_typ="apple", gpu_nazwa="M1",
        vram_gb=0, sterownik="", wired_limit_mb=0))
    skrypt = str(li.sciezka_serwera_mlx())

    # 1. Celowy fallback na f16 zostaje w f16 (bez ponownego wymuszania --kv-bits 4)
    argv_f16 = ["/py", "-u", skrypt, "--model", str(kat), "--host", "127.0.0.1", "--port", "8091",
                "--prompt-cache-size", "1"]
    li.zapisz_stan_uslugi(u, {
        "silnik": "mlx", "katalog": str(kat), "argv": argv_f16, "kontekst": 65536, "kv": "f16", "kv_rezerwa": True,
    })
    assert li.przygotuj_usluge(u)["argv"] == argv_f16

    # 2. Po jarvo update zmienia się tylko ścieżka mlx_serwer.py, a parametry samonaprawy zostają nienaruszone
    stare_po_naprawie = ["/py", "-u", "/stara/wersja/jarvo/mlx_serwer.py", "--model", str(kat),
                         "--host", "127.0.0.1", "--port", "8091", "--prompt-cache-size", "1",
                         "--kv-bits", "8", "--prefill-step-size", "1024"]
    li.zapisz_stan_uslugi(u, {
        "silnik": "mlx", "katalog": str(kat), "argv": stare_po_naprawie, "kontekst": 65536, "kv": "q8_0",
        "ostatnia_samonaprawa_ts": 1234.0,
    })
    nowe = li.przygotuj_usluge(u)["argv"]
    assert nowe == ["/py", "-u", skrypt, "--model", str(kat), "--host", "127.0.0.1", "--port", "8091",
                    "--prompt-cache-size", "1", "--kv-bits", "8", "--prefill-step-size", "1024"]

    # 3. Stary wariant `-m mlx_lm.server` jest poprawnie podmieniany na `mlx_serwer.py`
    assert li._podmien_uruchamiacz_mlx(["/py", "-m", "mlx_lm.server", "--model", str(kat)]) == [
        "/py", "-u", skrypt, "--model", str(kat)
    ]


def test_polecenie_serwera_i_obniz_kandydata_dodaja_fa_on_dla_ctv(tmp_path, monkeypatch):
    """Regresja E: `-ctv q4_0`/`q8_0` w llama.cpp wymaga `-fa on` (inaczej CPU/stare instalacje odrzucają start)."""
    from jarvo import lokalny_instalator as li, sciezki
    argv = li.polecenie_serwera("/bin/llama-server", "/m.gguf", ["-c", "65536", "-ctk", "q4_0", "-ctv", "q4_0"])
    assert "-fa" in argv and argv[argv.index("-fa") + 1] == "on"

    # jawne -fa off nie dostaje -fa on
    argv_off = li.polecenie_serwera("/bin/llama-server", "/m.gguf", ["-fa", "off", "-c", "65536"])
    assert argv_off.count("-fa") == 1 and argv_off[argv_off.index("-fa") + 1] == "off"

    # obniz_kandydata_w_stanie dokłada -fa on do starego argv bez -fa
    u = sciezki.uklad({"JARVO_ROOT": str(tmp_path / "j")})
    m_plik = tmp_path / "m.gguf"
    m_plik.write_bytes(b"\x00" * 1024)
    stary_argv = ["/bin/llama-server", "-m", str(m_plik), "-c", "131072", "-ctk", "q4_0", "-ctv", "q4_0"]
    li.zapisz_stan_uslugi(u, {"silnik": "llama", "argv": stary_argv, "kontekst": 131072, "kv": "q4_0"})
    cpu = li.Sprzet("linux", "x64", "linux-x64", 16.0, "brak")
    zm = li.obniz_kandydata_w_stanie(u, powod="OOM", sprzet=cpu, teraz=5000.0, wymus=True)
    assert zm is not None
    assert "-ctv" in zm["argv"] and "-fa" in zm["argv"] and zm["argv"][zm["argv"].index("-fa") + 1] == "on"


def test_windows_uruchom_proces_bez_detached_zamyka_log_i_odporne_zakoncz(tmp_path, monkeypatch):
    """Regresja E (Windows): brak sprzecznej flagi DETACHED_PROCESS z CREATE_NO_WINDOW, zamknięcie uchwytu logu w
    rodzicu po Popen oraz odporność `_zakoncz_proces` na OSError."""
    from jarvo import lokalny_instalator as li, przenosne, sciezki
    u = sciezki.uklad({"JARVO_ROOT": str(tmp_path / "j")})
    zlapane: dict[str, object] = {}

    class FakePopen:
        def __init__(self, argv, **kw):
            zlapane["argv"] = argv
            zlapane["kw"] = kw

    monkeypatch.setattr(li.os, "name", "nt")
    monkeypatch.setattr(przenosne, "WINDOWS", True)
    monkeypatch.setattr(li.subprocess, "CREATE_NO_WINDOW", 0x08000000, raising=False)
    monkeypatch.setattr(li.subprocess, "DETACHED_PROCESS", 0x00000008, raising=False)
    monkeypatch.setattr(li.subprocess, "CREATE_NEW_PROCESS_GROUP", 0x00000200, raising=False)
    monkeypatch.setattr(li.subprocess, "Popen", FakePopen)

    li._uruchom_proces_w_tle(u, ["llama-server.exe"], tmp_path)
    flagi = int(zlapane["kw"]["creationflags"])
    assert flagi & 0x08000000
    assert flagi & 0x00000200
    assert not (flagi & 0x00000008)
    assert zlapane["kw"]["stdout"].closed is True

    class MartwyProc:
        def poll(self):
            return None
        def terminate(self):
            raise PermissionError("access denied")

    li._zakoncz_proces(MartwyProc())


def test_vulkan_oom_wykrywany_w_logu_instalatora():
    """Regresja E: błędy pamięci llama.cpp Vulkan (ErrorOutOfDeviceMemory / Device memory allocation failed)
    uruchamiają wykrywanie OOM i automatyczny spadek okna."""
    from jarvo import lokalny_instalator as li
    assert li.wykryj_blad_pamieci_w_tekscie("ggml_vulkan: ErrorOutOfDeviceMemory during alloc") != ""
    assert li.wykryj_blad_pamieci_w_tekscie("ggml_vulkan: Device memory allocation of size 4294967296 failed.") != ""


def test_przygotuj_usluge_llama_przywraca_wlaczony_po_bledzie_portu(tmp_path, monkeypatch):
    """Regresja E: błąd `zatrzymaj_poprzedni_serwer` w `przygotuj_usluge` nie może zostawiać `wlaczony: False`."""
    from jarvo import lokalny_instalator as li, sciezki
    u = sciezki.uklad({"JARVO_ROOT": str(tmp_path / "j")})
    m_plik = tmp_path / "m.gguf"
    m_plik.write_bytes(b"\x00" * 1024)
    li.zapisz_stan_uslugi(u, {
        "wlaczony": True, "silnik": "llama",
        "argv": ["/bin/llama-server", "-m", str(m_plik), "-c", "8192"],
    })
    monkeypatch.setattr(li, "wykryj_sprzet", lambda: li.Sprzet("linux", "x64", "linux-x64", 16.0, "brak"))
    monkeypatch.setattr(li, "zatrzymaj_poprzedni_serwer",
                        lambda _u: (_ for _ in ()).throw(li.BladInstalacjiLokalnej("port_zajety", "zajęty", "busy")))
    with pytest.raises(li.BladInstalacjiLokalnej):
        li.przygotuj_usluge(u)
    assert li.wczytaj_stan_uslugi(u)["wlaczony"] is True


def test_gtx_1650_z_pulpitem_bierze_q4_cale_na_karte(monkeypatch):
    """11.12 GTX 1650 4 GB u kolegi: pulpit Windows trzymał 0,8 GB VRAM, a dobór liczył pełne 4 GB, więc Nanbeige 3B
    Q8_0 (3,3 GB) „mieścił się” i serwer wstawał z 95 MiB wolnego, a potem z 6 warstwami na karcie (5 t/s).
    Zajętą pamięć odejmujemy: Q8_0 już się nie mieści, a Q4_K_M (2 GB) idzie cały na kartę."""
    monkeypatch.setattr(LI, "_ram_gb", lambda _s: 16.0)
    s = LI.wykryj_sprzet(system="windows", arch="x64",
                         wykonaj=lambda _c: (0, "NVIDIA GeForce GTX 1650, 4096, 581.42, 814\n"))
    assert s.vram_gb == 4.0 and round(s.vram_wolne_gb, 1) == 3.2 and s.slownik()["vram_wolne_gb"] == 3.2
    gib = 1024 ** 3
    ocenione, domyslna = LI.ocen_kwantyzacje_hf([{"kwantyzacja": "Q8_0", "rozmiar": int(3.3 * gib)},
                                                 {"kwantyzacja": "Q4_K_M", "rozmiar": int(2.0 * gib)}], s)
    tryb = {o["kwantyzacja"]: o for o in ocenione}
    assert tryb["Q8_0"]["tryb"] != "gpu" and tryb["Q4_K_M"]["tryb"] == "gpu" and domyslna["kwantyzacja"] == "Q4_K_M"
    assert LI.parametry_ogolne(int(2.0 * gib), s)[0][:2] == ["-ngl", "99"]
    zajety = LI.wykryj_sprzet(system="windows", arch="x64",               # nasz llama-server już stoi na karcie,
                              wykonaj=lambda c: (0, r"GPU-1, C:\j\llama-server.exe, [N/A]" "\n"   # Windows bez pamięci
                                                 if any("compute-apps" in x for x in c)          # procesów: limit 1,5 GB
                                                 else "NVIDIA GeForce GTX 1650, 4096, 581.42, 3900, GPU-1\n"))
    assert round(zajety.vram_wolne_gb, 1) == 2.5


def test_dobor_vram_typowe_karty_nvidia_i_mac_m1(monkeypatch):
    """Dobór modelu, warstw (-ngl) i okna (>= 65 536) dla typowych kart NVIDIA (GTX 1650 4 GB, RTX 3060 6 GB
    i 12 GB, RTX 4090 24 GB) oraz Apple M1 8 GB i 16 GB: model w całości na GPU, gdy się da, bez OOM."""
    gib = 1024 ** 3
    qwen3_4b_meta = LI.KATALOG_MODELI["qwen3-4b"]["meta"]
    qwen3_4b_rozm = LI.KATALOG_MODELI["qwen3-4b"]["rozmiar"]
    qwen3_8b_meta = LI.KATALOG_MODELI["qwen3-8b"]["meta"]
    qwen3_8b_rozm = LI.KATALOG_MODELI["qwen3-8b"]["rozmiar"]

    # 1. GTX 1650 4 GB z pulpitem (0,8 GB zajęte -> 3,2 GB wolne), 16 GB RAM
    monkeypatch.setattr(LI, "_ram_gb", lambda _s: 16.0)
    gtx = LI.wykryj_sprzet(system="windows", arch="x64",
                           wykonaj=lambda _c: (0, "NVIDIA GeForce GTX 1650, 4096, 581.42, 814\n"))
    assert LI.dobierz_model(gtx) == "qwen3-4b"
    assert LI.parametry_modelu("qwen3-4b", gtx)[:2] == ["-ngl", "99"]
    k_gtx = LI.kandydaci_okna(qwen3_4b_meta, qwen3_4b_rozm, gtx)
    assert k_gtx[0]["miesci_sie"] and k_gtx[0]["kontekst"] >= LI.KONTEKST_MIN and "-nkvo" in k_gtx[0]["flagi"]

    # 2. RTX 3060 6 GB bez zajętej pamięci -> Qwen3 8B w całości na GPU + KV w RAM
    rtx6_czysty = LI.wykryj_sprzet(system="linux", arch="x64",
                                   wykonaj=lambda _c: (0, "NVIDIA GeForce RTX 3060 Laptop GPU, 6144, 572.60, 0\n"))
    assert rtx6_czysty.vram_gb == 6.0 and rtx6_czysty.vram_wolne_gb == 6.0
    assert LI.dobierz_model(rtx6_czysty) == "qwen3-8b"
    assert LI.parametry_modelu("qwen3-8b", rtx6_czysty)[:2] == ["-ngl", "99"]
    k_rtx6_cz = LI.kandydaci_okna(qwen3_8b_meta, qwen3_8b_rozm, rtx6_czysty)
    assert k_rtx6_cz[0]["miesci_sie"] and k_rtx6_cz[0]["kontekst"] >= LI.KONTEKST_MIN and "-nkvo" in k_rtx6_cz[0]["flagi"]

    # 3. RTX 3060 6 GB z pulpitem Windows (0,9 GB zajęte -> 5,1 GB wolne): qwen3-8b nie wchodzi cały na kartę,
    #    więc dobór bierze qwen3-4b cały na kartę; a przy wymuszonym qwen3-8b daje częściowy -ngl zamiast -ngl 99 OOM
    rtx6_pulpit = LI.wykryj_sprzet(system="windows", arch="x64",
                                   wykonaj=lambda _c: (0, "NVIDIA GeForce RTX 3060 Laptop GPU, 6144, 572.60, 922\n"))
    assert round(rtx6_pulpit.vram_wolne_gb, 1) == 5.1
    assert LI.dobierz_model(rtx6_pulpit) == "qwen3-4b"
    assert LI.parametry_modelu("qwen3-4b", rtx6_pulpit)[:2] == ["-ngl", "99"]
    p_8b = LI.parametry_modelu("qwen3-8b", rtx6_pulpit)
    ngl_8b = int(p_8b[p_8b.index("-ngl") + 1])
    assert 1 <= ngl_8b < 36, f"wymuszony 8B na 5.1 GB wolnego powinien mieć częściowe -ngl, nie {ngl_8b}"

    # 4. RTX 3060 12 GB (16 GB RAM, 1 GB pulpit -> 11 GB wolne): Qwen3 8B cały na GPU i okno >= 65 536 na GPU
    rtx12 = LI.wykryj_sprzet(system="windows", arch="x64",
                             wykonaj=lambda _c: (0, "NVIDIA GeForce RTX 3060, 12288, 572.60, 1024\n"))
    assert rtx12.vram_gb == 12.0 and rtx12.vram_wolne_gb == 11.0
    assert LI.dobierz_model(rtx12) == "qwen3-8b"
    assert LI.parametry_modelu("qwen3-8b", rtx12)[:2] == ["-ngl", "99"]
    k_rtx12 = LI.kandydaci_okna(qwen3_8b_meta, qwen3_8b_rozm, rtx12)
    assert k_rtx12[0]["miesci_sie"] and k_rtx12[0]["kontekst"] >= LI.KONTEKST_MIN and "-nkvo" not in k_rtx12[0]["flagi"]

    # 5. RTX 4090 24 GB (32 GB RAM): bez zajętej pamięci Qwen4 35B cały na GPU (bez --n-cpu-moe);
    #    z pulpitem 1,2 GB (22,8 GB wolne) daje bezpieczne --n-cpu-moe 10; model 14B Q4 (8,5 GiB) cały na karcie
    monkeypatch.setattr(LI, "_ram_gb", lambda _s: 32.0)
    rtx4090_cz = LI.wykryj_sprzet(system="linux", arch="x64",
                                  wykonaj=lambda _c: (0, "NVIDIA GeForce RTX 4090, 24576, 572.60, 0\n"))
    assert LI.dobierz_model(rtx4090_cz) == "qwen4-35b-a3b"
    assert "--n-cpu-moe" not in LI.parametry_modelu("qwen4-35b-a3b", rtx4090_cz)
    rtx4090_pulp = LI.wykryj_sprzet(system="windows", arch="x64",
                                    wykonaj=lambda _c: (0, "NVIDIA GeForce RTX 4090, 24576, 572.60, 1229\n"))
    p_4090 = LI.parametry_modelu("qwen4-35b-a3b", rtx4090_pulp)
    assert "--n-cpu-moe" in p_4090 and p_4090[p_4090.index("--n-cpu-moe") + 1] == "10"
    assert LI.parametry_ogolne(int(8.5 * gib), rtx4090_pulp)[0][:2] == ["-ngl", "99"]
    k_4090 = LI.kandydaci_okna(qwen3_8b_meta, int(8.5 * gib), rtx4090_pulp)
    assert k_4090[0]["miesci_sie"] and k_4090[0]["kontekst"] >= LI.KONTEKST_MIN and "-nkvo" not in k_4090[0]["flagi"]

    # 6. Mac M1 8 GB i 16 GB: model na GPU (-ngl 99), okno >= 65 536 i mieści się w limicie Metal
    monkeypatch.setattr(LI, "_ram_gb", lambda _s: 8.0)
    m1_8 = LI.wykryj_sprzet(system="macos", arch="arm64", wykonaj=lambda _c: (0, "0\n"))
    mod_m1_8 = LI.dobierz_model(m1_8)
    assert mod_m1_8 == "qwen3-1-7b"
    assert LI.parametry_modelu(mod_m1_8, m1_8)[:2] == ["-ngl", "99"]
    k_m1_8 = LI.kandydaci_okna(LI.KATALOG_MODELI[mod_m1_8]["meta"], LI.KATALOG_MODELI[mod_m1_8]["rozmiar"], m1_8)
    assert k_m1_8[0]["miesci_sie"] and k_m1_8[0]["kontekst"] >= LI.KONTEKST_MIN

    monkeypatch.setattr(LI, "_ram_gb", lambda _s: 16.0)
    m1_16 = LI.wykryj_sprzet(system="macos", arch="arm64", wykonaj=lambda _c: (0, "0\n"))
    mod_m1_16 = LI.dobierz_model(m1_16)
    assert mod_m1_16 == "qwen3-8b"
    assert LI.parametry_modelu(mod_m1_16, m1_16)[:2] == ["-ngl", "99"]
    k_m1_16 = LI.kandydaci_okna(LI.KATALOG_MODELI[mod_m1_16]["meta"], LI.KATALOG_MODELI[mod_m1_16]["rozmiar"], m1_16)
    assert k_m1_16[0]["miesci_sie"] and k_m1_16[0]["kontekst"] >= LI.KONTEKST_MIN


def test_wykryj_nvidia_brzegowe_na_brak_kolumny_i_kilka_kart(monkeypatch):
    """nvidia-smi z [N/A], bez memory.used, z NaN/ujemną liczbą, zerem zajętej pamięci i kilkoma kartami."""
    monkeypatch.setattr(LI, "_ram_gb", lambda _s: 32.0)

    # [N/A] w memory.used -> vram_wolne_gb = 0, vram_dla_modelu wraca do pełnego vram_gb
    s_na = LI.wykryj_sprzet(system="linux", arch="x64",
                            wykonaj=lambda _c: (0, "NVIDIA GeForce RTX 3060, 12288, 572.60, [N/A]\n"))
    assert s_na.vram_gb == 12.0 and s_na.vram_wolne_gb == 0.0 and LI.vram_dla_modelu(s_na) == 12.0
    assert "vram_wolne_gb" not in s_na.slownik()

    # Brak kolumny memory.used (3 kolumny)
    s_3 = LI.wykryj_sprzet(system="linux", arch="x64",
                           wykonaj=lambda _c: (0, "NVIDIA GeForce RTX 3060, 12288, 572.60\n"))
    assert s_3.vram_gb == 12.0 and s_3.vram_wolne_gb == 0.0 and LI.vram_dla_modelu(s_3) == 12.0

    # NaN / ujemna memory.used nie psują obliczeń
    s_nan = LI.wykryj_sprzet(system="linux", arch="x64",
                             wykonaj=lambda _c: (0, "NVIDIA GeForce RTX 3060, 12288, 572.60, NaN\n"))
    assert s_nan.vram_wolne_gb == 0.0 and LI.vram_dla_modelu(s_nan) == 12.0
    s_neg = LI.wykryj_sprzet(system="linux", arch="x64",
                             wykonaj=lambda _c: (0, "NVIDIA GeForce RTX 3060, 12288, 572.60, -500\n"))
    assert s_neg.vram_wolne_gb == 0.0 and LI.vram_dla_modelu(s_neg) == 12.0

    # Kilka różnych kart: wygrywa największy VRAM
    s_multi = LI.wykryj_sprzet(
        system="linux", arch="x64",
        wykonaj=lambda _c: (0, "NVIDIA GeForce GTX 1650, 4096, 572.60, 800\n"
                               "NVIDIA GeForce RTX 4090, 24576, 572.60, 512\n"),
    )
    assert s_multi.gpu_nazwa == "NVIDIA GeForce RTX 4090" and s_multi.vram_gb == 24.0
    assert round(s_multi.vram_wolne_gb, 1) == 23.5

    # Dwie jednakowe karty: wygrywa ta z większą wolną pamięcią
    s_dwie = LI.wykryj_sprzet(
        system="linux", arch="x64",
        wykonaj=lambda _c: (0, "NVIDIA GeForce RTX 3060, 12288, 572.60, 1229\n"
                               "NVIDIA GeForce RTX 3060, 12288, 572.60, 0\n"),
    )
    assert s_dwie.vram_gb == 12.0 and s_dwie.vram_wolne_gb == 12.0


def test_wolny_vram_odejmuje_cudze_programy_w_calosci_a_nasz_serwer_pomija(monkeypatch):
    """12.12 audyt: inne programy z 3 GB na karcie liczyły się jako najwyżej 1,5 GB, więc dobór przeszacowywał wolną
    pamięć. Teraz cudze odejmujemy całe, nasz llama-server (lista procesów karty) nie jest zajęty, a bez pamięci
    procesów (Windows WDDM: [N/A]) przy działającym naszym serwerze zostaje dawny limit."""
    monkeypatch.setattr(LI, "_ram_gb", lambda _s: 32.0)

    def smi(karty: str, procesy: str):
        return lambda c: (0, procesy if any("compute-apps" in x for x in c) else karty)

    obce = LI.wykryj_sprzet(system="windows", arch="x64",
                            wykonaj=smi("NVIDIA GeForce RTX 3060, 12288, 572.60, 3072, GPU-a\n", ""))
    assert obce.vram_wolne_gb == 9.0 and LI.vram_dla_modelu(obce) == 9.0
    z_naszym = LI.wykryj_sprzet(system="linux", arch="x64", wykonaj=smi(
        "NVIDIA GeForce RTX 3060, 12288, 572.60, 9216, GPU-a\n",
        "GPU-a, /home/j/.local/share/jarvo/program/narzedzia/llama/llama-server, 7168\nGPU-a, /usr/bin/Xorg, 300\n"))
    assert z_naszym.vram_wolne_gb == 10.0                     # 9 GB zajęte, z tego 7 GB to nasz model
    bez_pamieci_procesow = LI.wykryj_sprzet(system="windows", arch="x64", wykonaj=smi(
        "NVIDIA GeForce RTX 3060, 12288, 572.60, 9216, GPU-a\n", r"GPU-a, C:\j\llama-server.exe, [N/A]" "\n"))
    assert bez_pamieci_procesow.vram_wolne_gb == 10.5         # dawny limit 1,5 GB, gdy nie wiadomo, ile jest nasze
    druga_karta = LI.wykryj_sprzet(system="linux", arch="x64", wykonaj=smi(
        "NVIDIA GeForce RTX 3060, 12288, 572.60, 9216, GPU-a\n", "GPU-b, /x/llama-server, 7168\n"))
    assert druga_karta.vram_wolne_gb == 3.0                   # nasz serwer liczy na innej karcie


def test_nvidia_karta_zajeta_w_calosci_nie_daje_modelu_na_pusty_vram_i_przecinek_w_sciezce():
    """12.12 przegląd: wolne 0 GB (gra zajęła całą kartę) było odczytane jako „nie znamy” i dobór brał cały VRAM;
    ścieżka procesu z przecinkiem przesuwała kolumny nvidia-smi i nasz llama-server liczył się jako obcy."""
    def wykonaj(argv):
        if "--query-compute-apps=gpu_uuid,process_name,used_memory" in argv:
            return 0, "GPU-1, C:\\Users\\Jan, Kowalski\\llama-server.exe, 2048\n"
        return 0, "NVIDIA GeForce RTX 4060, 8188, 560.1, 8188, GPU-1\n"
    nv = LI._wykryj_nvidia(wykonaj)
    assert nv is not None and round(nv[3], 1) == 2.0                 # 8 GB zajęte, w tym 2 GB nasze: wolne 2 GB
    def pelna(argv):
        if "--query-compute-apps=gpu_uuid,process_name,used_memory" in argv:
            return 0, ""
        return 0, "NVIDIA GeForce RTX 4060, 8188, 560.1, 8188, GPU-1\n"
    nv = LI._wykryj_nvidia(pelna)
    s = LI.Sprzet("linux", "x86_64", "linux", 32.0, "nvidia", nv[0], nv[1], nv[2], vram_wolne_gb=nv[3])
    assert 0 < LI.vram_dla_modelu(s) < 0.1
