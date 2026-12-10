"""Instalacja lokalnego modelu jednym kliknięciem (`jarvo local-ai zainstaluj` i panel Jarva).

1. Wykrywa sprzęt: kartę NVIDIA (`nvidia-smi`: nazwa, VRAM, sterownik), RAM, system i architekturę
   (Windows/Linux/macOS), karty AMD/Intel (Vulkan), Apple Silicon (Metal) albo sam CPU.
2. Dobiera model GGUF i parametry startu z manifestu (`vendor/natywne.lock.json`, przez `jarvo/manifest.py`):
   - 12 GB+ VRAM i 32 GB+ RAM (albo Apple Silicon 32 GB+): Qwen4 35B A3B (IQ3_XXS + ngram IQ4_NL, 2 pliki);
   - 6-11 GB VRAM (albo Apple Silicon 16 GB+): Qwen3 8B (Q4_K_M);
   - 4 GB VRAM albo CPU z 8 GB+ RAM: Qwen3 4B (Q4_K_M);
   - słabszy sprzęt: jasna informacja i wybór modeli w chmurze.
3. Pobiera `llama.cpp` b13077 (+ `cudart` przy NVIDIA CUDA; Vulkan na AMD/Intel; Metal na macOS; CPU bez GPU)
   oraz pliki GGUF z sumami sha256 i wznawianiem przez `jarvo/pobieracz.py` i `jarvo/modele.py`.
4. Dobiera okno kontekstu z nagłówka pobranego pliku GGUF i z pamięci komputera: największe z 262 144, 131 072
   i 65 536 tokenów, które mieści się obok modelu (pamięć KV `q8_0` albo `q4_0`), nie większe niż okno treningu
   modelu i nigdy mniejsze niż 65 536, bo Jarvo odrzuca model z oknem poniżej 64 000. Serwer, który z dobranym
   oknem zamknie się przy starcie, dostaje następne, mniejsze ustawienie; model trenowany na mniejszym oknie startuje
   z `--override-kv <architektura>.context_length`.
5. Zatrzymuje poprzedni serwer modelu i uruchamia `llama-server` zawsze z `--host 127.0.0.1 --port 8080` jako usługę
   Jarva (Linux: `systemd --user` z `Restart=on-failure`; Windows/macOS: usługa `llama` nadzorcy Jarva
   `jarvo/nadzorca.py` z restartem po awarii i startem przy logowaniu; polecenie nadzorca czyta z
   `<stan>/llama-server.json` przed każdym startem). Na Windows rozpoznaje blokadę Inteligentnej kontroli aplikacji
   (`0xc0e90002`, WinError 4551).
6. Podpina model przez `jarvo/local_ai.wlacz` z oknem wpisanym w `providers.local-ai` (bez drugiego mechanizmu).
Sama biblioteka standardowa."""
from __future__ import annotations

import ctypes
import hashlib
import json
import os
import platform
import re
import shlex
import shutil
import signal
import socket
import struct
import subprocess
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
from dataclasses import dataclass
from pathlib import Path
from typing import Any, Callable

from . import local_ai, manifest, modele, pobieracz, przenosne, sciezki, srodowisko
from .sciezki import Uklad

PORT = 8080
HOST = "127.0.0.1"
ADRES = f"http://{HOST}:{PORT}/v1"
PLIK_USLUGI = "llama-server.json"
WERSJA_LLAMA = "b13077"
KOD_SMART_APP_CONTROL = (0xC0E90002, -1058439166, 4551)

KOMUNIKAT_SMART_APP_CONTROL_PL = (
    "Windows zablokował llama-server przez Inteligentną kontrolę aplikacji. "
    "Wyłącz ją w: Zabezpieczenia Windows › Kontrola aplikacji i przeglądarki › Inteligentna kontrola aplikacji."
)
KOMUNIKAT_SMART_APP_CONTROL_EN = (
    "Windows blocked llama-server with Smart App Control. "
    "Turn it off in: Windows Security › App & browser control › Smart App Control."
)


class BladInstalacjiLokalnej(RuntimeError):
    """Błąd instalacji albo uruchomienia lokalnego modelu (kod, tekst PL i EN)."""

    def __init__(self, kod: str, pl: str, en: str = ""):
        super().__init__(pl)
        self.kod = kod
        self.komunikat = pl
        self.komunikat_en = en or pl


@dataclass(frozen=True)
class Sprzet:
    system: str                  # windows | linux | macos
    arch: str                    # x64 | arm64
    platforma: str               # klucz manifestu: windows-x64, linux-x64, macos-arm64...
    ram_gb: float
    gpu_typ: str                 # nvidia | amd | intel | apple | brak
    gpu_nazwa: str = ""
    vram_gb: float = 0.0
    sterownik: str = ""          # wersja sterownika NVIDIA (np. "572.60")
    wired_limit_mb: int = 0      # macOS: sysctl iogpu.wired_limit_mb (0 = domyślny limit systemu)

    def slownik(self) -> dict[str, Any]:
        out: dict[str, Any] = {
            "system": self.system, "arch": self.arch, "platforma": self.platforma,
            "ram_gb": round(self.ram_gb, 1), "gpu_typ": self.gpu_typ,
            "gpu_nazwa": self.gpu_nazwa, "vram_gb": round(self.vram_gb, 1),
            "sterownik": self.sterownik,
        }
        if self.wired_limit_mb > 0:
            out["wired_limit_mb"] = int(self.wired_limit_mb)
        return out


# Jarvo (Hermes) odrzuca model z oknem poniżej 64 000 tokenów (agent/agent_init.py MINIMUM_CONTEXT_LENGTH), więc
# każdy model startuje z oknem co najmniej KONTEKST_MIN, a gdy pamięć pozwala, z większym (kandydaci_okna).
KONTEKST_MIN = 65536
LIMIT_STOPU_SERWERA = 20.0     # s: llama-server zwalnia pamięć przy zatrzymaniu
LIMIT_PROBY_ODPOWIEDZI_S = 60.0  # s: próbne `POST /v1/chat/completions` (max_tokens=1, „ok”), bezpieczne dla CPU
COOLDOWN_SAMONAPRAWY_S = 600.0   # s: samonaprawa serwera najwyżej raz na 10 min
OKNA = (262144, 131072, KONTEKST_MIN)
# typ pamięci KV → udział rozmiaru f16, od najlepszego. Z `-fa on` llama.cpp obsługuje kwantyzację KV także na CPU:
# gdy f16 mieści się w pamięci, wygrywa; gdy RAM jest ciasny (np. 8 GB bez GPU), q8_0/q4_0 pozwala zmieścić okno 65 536.
_TYPY_KV = (("f16", 1.0), ("q8_0", 8.5 / 16), ("q4_0", 4.5 / 16))
_RANGA_KV = {"f16": 2, "q8_0": 1, "q4_0": 0}
_UDZIAL_KV = dict(_TYPY_KV)
_FLAGI_OKNA = {"-c": 1, "-ctk": 1, "-ctv": 1, "-nkvo": 0, "--override-kv": 1}     # flaga → ile wartości po niej
# błędy braku pamięci / zepsutego backendu w logu `llama-server` (Metal/CUDA/Vulkan/CPU) i w odpowiedzi HTTP
_BLAD_PAMIECI_LOG_RE = re.compile(
    r"insufficient memory|kiogpucommandbuffercallbackerroroutofmemory|command buffer[^\n]*failed|"
    r"backend is in error state|compute error|failed to allocate|out of memory",
    re.I,
)
_BEZ_PROXY_OPENER = urllib.request.build_opener(urllib.request.ProxyHandler({}))

# Parametry modeli lokalnych (klucz = nazwa w `vendor/natywne.yaml` sekcji `modele`), od największego do najmniejszego
_KOLEJNOSC_MODELI = ("qwen4-35b-a3b", "qwen3-8b", "qwen3-4b", "qwen3-1-7b")
KATALOG_MODELI: dict[str, dict[str, Any]] = {
    "qwen4-35b-a3b": {
        "nazwa": "Qwen4 35B",
        "nazwa_pelna": "Qwen4 35B A3B (IQ3_XXS)",
        "glowny_plik": "Qwen4-35B-A3B-Uncensored-GSQ-RCO-IQ3_XXS-00001-of-00002.gguf",
        "kontekst": 262144,
        "min_vram_gb": 11.0,
        "min_ram_gb": 30.0,
        "min_apple_ram_gb": 46.0,
    },
    "qwen3-8b": {
        "nazwa": "Qwen3 8B",
        "nazwa_pelna": "Qwen3 8B (Q4_K_M)",
        "glowny_plik": "Qwen3-8B-Q4_K_M.gguf",
        "kontekst": KONTEKST_MIN,
        "min_vram_gb": 6.0,
        "min_ram_gb": 12.0,
        "min_apple_ram_gb": 16.0,
        "rozmiar": 5027783488,
        "meta": {"architektura": "qwen3", "warstwy": 36, "wymiar": 4096, "glowy": 32, "glowy_kv": 8,
                 "wymiar_klucza": 128, "wymiar_wartosci": 128, "okno_treningu": 40960},
    },
    "qwen3-4b": {
        "nazwa": "Qwen3 4B",
        "nazwa_pelna": "Qwen3 4B (Q4_K_M)",
        "glowny_plik": "Qwen3-4B-Q4_K_M.gguf",
        "kontekst": KONTEKST_MIN,
        "min_vram_gb": 4.0,
        "min_ram_gb": 7.8,
        "min_apple_ram_gb": 8.0,
        "rozmiar": 2497280256,
        "meta": {"architektura": "qwen3", "warstwy": 36, "wymiar": 2560, "glowy": 32, "glowy_kv": 8,
                 "wymiar_klucza": 128, "wymiar_wartosci": 128, "okno_treningu": 40960},
    },
    "qwen3-1-7b": {
        "nazwa": "Qwen3 1.7B",
        "nazwa_pelna": "Qwen3 1.7B (Q4_K_M)",
        "glowny_plik": "Qwen3-1.7B-Q4_K_M.gguf",
        "kontekst": KONTEKST_MIN,
        "min_vram_gb": 2.5,
        "min_ram_gb": 5.5,
        "min_apple_ram_gb": 6.0,
        "rozmiar": 1107409472,
        "meta": {"architektura": "qwen3", "warstwy": 28, "wymiar": 2048, "glowy": 16, "glowy_kv": 8,
                 "wymiar_klucza": 128, "wymiar_wartosci": 128, "okno_treningu": 40960},
    },
}


# ----------------------------------------------------------------------------------------------- wykrywanie sprzętu

def _wykonaj_cicho(argv: list[str], timeout: float = 5.0) -> tuple[int, str]:
    try:
        kw: dict[str, Any] = {"capture_output": True, "text": True, "encoding": "utf-8",
                              "errors": "replace", "timeout": timeout}
        if os.name == "nt":
            kw["creationflags"] = getattr(subprocess, "CREATE_NO_WINDOW", 0)
        r = subprocess.run(argv, **kw)
        return r.returncode, (r.stdout or "").strip()
    except (OSError, subprocess.SubprocessError):
        return -1, ""


def _ram_gb(system: str) -> float:
    if system == "linux":
        try:
            for linia in Path("/proc/meminfo").read_text(encoding="utf-8").splitlines():
                if linia.startswith("MemTotal:"):
                    kb = int(linia.split()[1])
                    return kb / (1024 * 1024)
        except (OSError, ValueError, IndexError):
            pass
    elif system == "macos":
        kod, wyj = _wykonaj_cicho(["sysctl", "-n", "hw.memsize"])
        if kod == 0 and wyj.isdigit():
            return int(wyj) / (1024 ** 3)
    elif system == "windows":
        try:
            class _MEM(ctypes.Structure):
                _fields_ = [("dwLength", ctypes.c_ulong), ("dwMemoryLoad", ctypes.c_ulong),
                            ("ullTotalPhys", ctypes.c_ulonglong), ("ullAvailPhys", ctypes.c_ulonglong),
                            ("ullTotalPageFile", ctypes.c_ulonglong), ("ullAvailPageFile", ctypes.c_ulonglong),
                            ("ullTotalVirtual", ctypes.c_ulonglong), ("ullAvailVirtual", ctypes.c_ulonglong),
                            ("ullAvailExtendedVirtual", ctypes.c_ulonglong)]
            m = _MEM()
            m.dwLength = ctypes.sizeof(_MEM)
            if ctypes.windll.kernel32.GlobalMemoryStatusEx(ctypes.byref(m)):
                return m.ullTotalPhys / (1024 ** 3)
        except Exception:
            pass
    return 0.0


def _wykryj_nvidia(wykonaj: Callable[[list[str]], tuple[int, str]]) -> tuple[str, float, str] | None:
    """(nazwa, vram_gb, sterownik) z `nvidia-smi` albo None."""
    kod, wyj = wykonaj(["nvidia-smi", "--query-gpu=name,memory.total,driver_version",
                        "--format=csv,noheader,nounits"])
    if kod != 0 or not wyj:
        return None
    najlepsza: tuple[str, float, str] | None = None
    for linia in wyj.splitlines():
        cz = [x.strip() for x in linia.split(",")]
        if len(cz) < 2:
            continue
        try:
            vram_gb = float(cz[1]) / 1024.0
        except ValueError:
            continue
        ster = cz[2] if len(cz) >= 3 else ""
        if najlepsza is None or vram_gb > najlepsza[1]:
            najlepsza = (cz[0], vram_gb, ster)
    return najlepsza


def _wykryj_inne_gpu(system: str, wykonaj: Callable[[list[str]], tuple[int, str]]) -> tuple[str, str, float] | None:
    """(typ: amd|intel, nazwa, vram_gb) poza NVIDIA albo None."""
    if system == "linux":
        drm = Path("/sys/class/drm")
        if drm.is_dir():
            for karta in sorted(drm.glob("card[0-9]*/device/vendor")):
                try:
                    vend = karta.read_text(encoding="utf-8").strip().lower()
                except OSError:
                    continue
                if vend == "0x1002":
                    vram = 0.0
                    p_vram = karta.parent / "mem_info_vram_total"
                    if p_vram.is_file():
                        try:
                            vram = int(p_vram.read_text(encoding="utf-8").strip()) / (1024 ** 3)
                        except (OSError, ValueError):
                            pass
                    return "amd", "AMD GPU", vram
                if vend == "0x8086":
                    return "intel", "Intel GPU", 0.0
    elif system == "windows":
        kod, wyj = wykonaj(["powershell", "-NoProfile", "-Command",
                            "Get-CimInstance Win32_VideoController | "
                            "ForEach-Object { \"$($_.Name)|$($_.AdapterRAM)\" }"])
        if kod == 0 and wyj:
            for linia in wyj.splitlines():
                nazwa, _, ram_s = linia.partition("|")
                n_low = nazwa.lower()
                if "amd" in n_low or "radeon" in n_low:
                    vram = int(ram_s) / (1024 ** 3) if ram_s.strip().isdigit() else 0.0
                    return "amd", nazwa.strip(), vram
                if "intel" in n_low and ("arc" in n_low or "iris" in n_low):
                    vram = int(ram_s) / (1024 ** 3) if ram_s.strip().isdigit() else 0.0
                    return "intel", nazwa.strip(), vram
    return None


def _apple_wired_limit_mb(wykonaj: Callable[[list[str]], tuple[int, str]]) -> int:
    """macOS: `sysctl -n iogpu.wired_limit_mb` w MiB (0 = domyślny limit systemu)."""
    kod, wyj = wykonaj(["sysctl", "-n", "iogpu.wired_limit_mb"])
    if kod == 0 and wyj.strip().isdigit():
        val = int(wyj.strip())
        if val > 0:
            return val
    return 0


def limit_gpu_apple(ram_gb: float, wired_limit_mb: int = 0) -> float:
    """Limit pamięci GPU Metal na Apple Silicon (GiB): `iogpu.wired_limit_mb`, gdy ustawione (> 0), inaczej
    domyślny limit `recommendedMaxWorkingSetSize` systemu macOS (2/3 RAM dla maszyn do 36 GB, 3/4 powyżej)."""
    if wired_limit_mb > 0:
        return wired_limit_mb / 1024.0
    if ram_gb <= 0:
        return 0.0
    return ram_gb * (2.0 / 3.0 if ram_gb <= 36.0 else 0.75)


def zapas_obliczen_apple(okno: int, ub: int = 512) -> float:
    """Zapas na bufory obliczeń Metal i narzut systemu macOS (GiB), rosnący z oknem kontekstu i `-ub`:
    1,0 GiB (runtime Metal, FFN/MoE, logity, zapas na kompozytor macOS) + 0,5 * (ub / 512) GiB (bufory aktywacji
    wsadu fizycznego `-ub`) + okno * ub * 5 B / 2^30 (maska KQ f16 2 B + bufory robocze FlashAttention i wyrównanie)."""
    ub_eff = max(64, int(ub or 512))
    return 1.0 + 0.5 * (ub_eff / 512.0) + (max(0, int(okno)) * ub_eff * 5.0) / (1024 ** 3)


def ub_z_argv(parametry: list[str], domyslne: int = 512) -> int:
    """Rozmiar wsadu fizycznego `-ub` / `--ubatch-size` z flag `llama-server` (domyślnie 512)."""
    for flaga in ("-ub", "--ubatch-size"):
        if flaga in parametry:
            idx = parametry.index(flaga)
            if idx + 1 < len(parametry):
                try:
                    val = int(parametry[idx + 1])
                    if val > 0:
                        return val
                except ValueError:
                    pass
    return domyslne


def wykryj_sprzet(*, system: str | None = None, arch: str | None = None,
                  wykonaj: Callable[[list[str]], tuple[int, str]] | None = None) -> Sprzet:
    """Wykrywa system, architekturę, RAM i kartę graficzną."""
    sys_s = system or {"win32": "windows", "darwin": "macos"}.get(sys.platform, "linux")
    m = (arch or platform.machine() or "x86_64").lower()
    arch_s = "arm64" if m in ("arm64", "aarch64") else "x64"
    plat = f"{sys_s}-{arch_s}"
    ram = _ram_gb(sys_s)
    fn = wykonaj or _wykonaj_cicho

    if sys_s == "macos" and arch_s == "arm64":
        wired_mb = _apple_wired_limit_mb(fn)
        limit_gb = limit_gpu_apple(ram, wired_mb)
        return Sprzet(sys_s, arch_s, plat, ram, "apple", "Apple Silicon", round(limit_gb, 1),
                      wired_limit_mb=wired_mb)

    nv = _wykryj_nvidia(fn)
    if nv is not None:
        return Sprzet(sys_s, arch_s, plat, ram, "nvidia", nv[0], nv[1], nv[2])

    inne = _wykryj_inne_gpu(sys_s, fn)
    if inne is not None:
        return Sprzet(sys_s, arch_s, plat, ram, inne[0], inne[1], inne[2])

    return Sprzet(sys_s, arch_s, plat, ram, "brak")


# ----------------------------------------------------------------------------------------------- dobór modelu i plan

def _wersja_sterownika(s: str) -> int:
    m = re.match(r"(\d+)", str(s or "").strip())
    return int(m.group(1)) if m else 0


def _krotka_nazwa_gpu(sprzet: Sprzet) -> str:
    if sprzet.gpu_typ == "brak":
        return f"CPU ({round(sprzet.ram_gb)} GB RAM)"
    nazwa = re.sub(r"^(?:NVIDIA\s+GeForce\s+|NVIDIA\s+|AMD\s+Radeon\s+)", "", sprzet.gpu_nazwa, flags=re.I).strip()
    if sprzet.gpu_typ == "apple":
        return f"Apple Silicon {round(sprzet.ram_gb)} GB"
    if sprzet.vram_gb >= 1.0:
        return f"{nazwa or sprzet.gpu_typ.upper()} {round(sprzet.vram_gb)} GB"
    return nazwa or sprzet.gpu_typ.upper()


def _format_gb(bajty: int) -> tuple[str, str]:
    gb = bajty / 1e9
    if gb >= 10:
        n = f"{round(gb)}"
        return f"{n} GB", f"{n} GB"
    return f"{gb:.1f}".replace(".", ",") + " GB", f"{gb:.1f} GB"


def _format_rozmiar(bajty: int) -> tuple[str, str]:
    if bajty >= 1_000_000_000:
        return _format_gb(bajty)
    if bajty >= 1_000_000:
        mb = f"{round(bajty / 1e6)} MB"
        return mb, mb
    kb = f"{max(1, round(bajty / 1e3))} KB"
    return kb, kb


def wybierz_pakiety_llama(sprzet: Sprzet, narzedzia: dict) -> tuple[str, list[str]]:
    """(backend: cuda|vulkan|metal|cpu, nazwy narzędzi z manifestu do pobrania)."""
    plat = sprzet.platforma
    if sprzet.gpu_typ == "apple" and plat == "macos-arm64":
        return "metal", ["llama-cpp"]
    if sprzet.gpu_typ == "nvidia":
        # CUDA 13.5 wymaga nowszego sterownika (>= 570, w tym RTX 50xx Blackwell); starszy bierze CUDA 12
        ster = _wersja_sterownika(sprzet.sterownik)
        uzyj_12 = 0 < ster < 570 and "brak" not in ((narzedzia.get("llama-cpp-cuda12") or {}).get("pliki") or {}).get(plat, {"brak": "1"})
        if uzyj_12:
            return "cuda", ["llama-cpp-cuda12", "llama-cpp-cudart12"]
        if "brak" not in ((narzedzia.get("llama-cpp-cuda") or {}).get("pliki") or {}).get(plat, {"brak": "1"}):
            return "cuda", ["llama-cpp-cuda", "llama-cpp-cudart"]
    if sprzet.gpu_typ in ("amd", "intel"):
        if "brak" not in ((narzedzia.get("llama-cpp-vulkan") or {}).get("pliki") or {}).get(plat, {"brak": "1"}):
            return "vulkan", ["llama-cpp-vulkan"]
    return "cpu", ["llama-cpp"]


def parametry_modelu(model_id: str, sprzet: Sprzet) -> list[str]:
    """Flagi uruchomienia `llama-server` dobrane do modelu i sprzętu. Qwen4 ma okno strojone ręcznie; pozostałym
    okno i pamięć KV dobiera `kandydaci_okna` po pobraniu pliku."""
    if model_id == "qwen4-35b-a3b":
        if sprzet.gpu_typ == "apple":
            return ["-ngl", "99", "-c", "131072", "-fa", "on", "-ctk", "q4_0", "-ctv", "q4_0",
                    "-b", "2048", "-ub", "1024", "-np", "1", "--jinja", "--cache-ram", "0",
                    "--temp", "1.0", "--top-p", "0.95", "--top-k", "20", "--min-p", "0.0"]
        # 12 GB VRAM (np. RTX 5070): --n-cpu-moe 20; 16 GB+: 10; 24 GB+: bez offloadu MoE na CPU
        moe = "20" if sprzet.vram_gb < 15.5 else ("10" if sprzet.vram_gb < 23.0 else "0")
        args = ["-ot", "per_layer_token_embd=CPU", "-ngl", "99"]
        if moe != "0":
            args += ["--n-cpu-moe", moe]
        args += ["-c", "262144", "-fa", "on", "-ctk", "q4_0", "-ctv", "q4_0",
                 "-b", "2048", "-ub", "1024", "-np", "1", "--jinja", "--cache-ram", "0",
                 "--temp", "1.0", "--top-p", "0.95", "--top-k", "20", "--min-p", "0.0"]
        return args
    if model_id == "qwen3-8b":
        return ["-ngl", "99", "-fa", "on", "-np", "1", "--jinja",
                "--temp", "0.6", "--top-p", "0.95", "--top-k", "20", "--min-p", "0.0"]
    # qwen3-4b i qwen3-1-7b (mała karta albo CPU)
    prog_vram = 2.0 if model_id == "qwen3-1-7b" else 3.5
    ngl = "99" if (sprzet.gpu_typ != "brak" and sprzet.vram_gb >= prog_vram) else "0"
    return ["-ngl", ngl, "-fa", "on", "-np", "1", "--jinja",
            "--temp", "0.6", "--top-p", "0.95", "--top-k", "20", "--min-p", "0.0"]


def _model_miesci_sie(model_id: str, sprzet: Sprzet) -> bool:
    """Czy model z katalogu mieści się na wykrytym sprzęcie z oknem co najmniej KONTEKST_MIN według `kandydaci_okna`."""
    m = KATALOG_MODELI.get(model_id)
    if not m:
        return False
    if model_id == "qwen4-35b-a3b":
        if sprzet.gpu_typ == "apple":
            return sprzet.ram_gb >= 46.0
        return sprzet.gpu_typ != "brak" and sprzet.vram_gb >= 11.0 and sprzet.ram_gb >= 30.0
    meta = m.get("meta")
    rozmiar = int(m.get("rozmiar") or 0)
    if meta and rozmiar > 0:
        return bool(kandydaci_okna(meta, rozmiar, sprzet)[0]["miesci_sie"])
    return sprzet.ram_gb >= float(m.get("min_ram_gb") or 8.0)


def _mniejsze_modele(model_id: str) -> list[str]:
    """Mniejsze modele katalogowe po `model_id` (w kolejności od największego do najmniejszego)."""
    if model_id not in _KOLEJNOSC_MODELI:
        return []
    return list(_KOLEJNOSC_MODELI[_KOLEJNOSC_MODELI.index(model_id) + 1:])


def dobierz_model(sprzet: Sprzet, wymuszony: str = "") -> str | None:
    """Identyfikator modelu z `KATALOG_MODELI` albo None, gdy sprzęt jest za słaby. Wybrany model ma gwarantowane
    dopasowanie okna `KONTEKST_MIN` według tego samego szacunku pamięci, którego używa `kandydaci_okna`."""
    if wymuszony:
        if wymuszony not in KATALOG_MODELI:
            raise BladInstalacjiLokalnej("nieznany_model",
                                         f"Nie znam modelu lokalnego {wymuszony}. Dostępne: {', '.join(KATALOG_MODELI)}.")
        return wymuszony
    if sprzet.gpu_typ == "apple":
        # pliki Qwen4 35B mają 28 GB, a Metal daje karcie ok. 3/4 pamięci wspólnej: mieści się dopiero od 48 GB
        if sprzet.ram_gb >= 46.0:
            return "qwen4-35b-a3b"
        kolejnosc = ("qwen3-8b", "qwen3-4b", "qwen3-1-7b") if sprzet.ram_gb >= 15.0 else ("qwen3-4b", "qwen3-1-7b")
    elif sprzet.gpu_typ != "brak":
        if sprzet.vram_gb >= 11.0 and sprzet.ram_gb >= 30.0:
            return "qwen4-35b-a3b"
        if sprzet.vram_gb >= 5.5 and sprzet.ram_gb >= 11.0:
            kolejnosc = ("qwen3-8b", "qwen3-4b", "qwen3-1-7b")
        else:
            kolejnosc = ("qwen3-4b", "qwen3-1-7b")
    else:
        kolejnosc = ("qwen3-4b", "qwen3-1-7b")

    for mid in kolejnosc:
        if _model_miesci_sie(mid, sprzet):
            return mid
    return None


def plan_instalacji(app: Path, sprzet: Sprzet | None = None, *, model_id: str = "",
                    u: Uklad | None = None) -> dict[str, Any]:
    """Pełny plan pobrania i uruchomienia: sprzęt, wybrany model, pliki z sumami z manifestu, rozmiar, zdanie."""
    sprzet = sprzet or wykryj_sprzet()
    narz = manifest.wczytaj(app)
    mod_all = manifest.modele(app)
    wybrany = dobierz_model(sprzet, model_id)
    if wybrany is None:
        ram_txt = f"{round(sprzet.ram_gb)} GB RAM" if sprzet.ram_gb > 0 else "za mało pamięci"
        return {
            "mozliwy": False,
            "sprzet": sprzet.slownik(),
            "powod": f"Ten komputer ma za mało pamięci ({ram_txt}) na sensowny model lokalny. Podłącz konto ChatGPT albo klucz API.",
            "powod_en": f"This computer has too little memory ({ram_txt}) for a local model. Connect ChatGPT or an API key.",
            "zdanie": f"Ten komputer ma za mało pamięci ({ram_txt}) na model lokalny. Wybierz ChatGPT albo klucz API.",
            "zdanie_en": f"This computer has too little memory ({ram_txt}) for a local model. Pick ChatGPT or an API key.",
            "model": None, "pobranie_bajty": 0, "pakiety": [], "pliki_modelu": [],
        }

    backend, nazwy_narz = wybierz_pakiety_llama(sprzet, narz)
    pakiety_plan = []
    for n in nazwy_narz:
        p = manifest.plik(narz, n, sprzet.platforma)
        pakiety_plan.append({"nazwa": n, "wersja": manifest.wersja(narz, n), "url": p["url"],
                             "sha256": p["sha256"], "rozmiar": int(p["rozmiar"]), "format": p["format"]})
    m_wpis = mod_all[wybrany]
    m_meta = KATALOG_MODELI[wybrany]
    pliki_mod = [{"cel": x["cel"], "url": x["url"], "sha256": x["sha256"], "rozmiar": int(x["rozmiar"])}
                 for x in m_wpis["pliki"]]
    razem_b = sum(x["rozmiar"] for x in pakiety_plan) + sum(x["rozmiar"] for x in pliki_mod)
    gb_pl, gb_en = _format_gb(razem_b)
    sprzet_et = _krotka_nazwa_gpu(sprzet)
    parametry = parametry_modelu(wybrany, sprzet)

    zainstalowany = False
    if u is not None:
        kat_mod = modele.katalog(u.jarvo_dane / "models", m_wpis)
        zainstalowany = modele.gotowy(kat_mod, m_wpis) and _znajdz_binarke_w(u.program / "narzedzia" / nazwy_narz[0]) is not None

    return {
        "mozliwy": True,
        "sprzet": sprzet.slownik(),
        "backend": backend,
        "model": {"id": wybrany, "nazwa": m_meta["nazwa"], "nazwa_pelna": m_meta["nazwa_pelna"],
                  "katalog": m_wpis["katalog"], "glowny_plik": m_meta["glowny_plik"],
                  "kontekst": m_meta["kontekst"], "pliki": len(pliki_mod)},
        "pakiety": pakiety_plan,
        "pliki_modelu": pliki_mod,
        "pobranie_bajty": razem_b,
        "pobranie_tekst": gb_pl,
        "pobranie_tekst_en": gb_en,
        "zdanie": f"{sprzet_et}: {m_meta['nazwa']}, pobiorę {gb_pl}",
        "zdanie_en": f"{sprzet_et}: {m_meta['nazwa']}, I will download {gb_en}",
        "parametry": parametry,
        "port": PORT,
        "adres": ADRES,
        "zainstalowany": zainstalowany,
    }


# ----------------------------------------------------------------------------------------------- modele z Hugging Face

HF_HOST = "huggingface.co"
HF_ODPOWIEDZ_MAKS = 10_000_000
_HF_NAZWA_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,127}$")
_HF_REW_RE = re.compile(r"^[A-Za-z0-9._-]{1,128}$")
_HF_KWANT_ARG_RE = re.compile(r"^[A-Za-z0-9._-]{1,64}$")
_HF_NIE_MODEL = frozenset({"datasets", "spaces", "models", "docs", "settings", "organizations", "api"})
_HF_PODZIAL_RE = re.compile(r"^(?P<baza>.+)-(?P<nr>\d{5})-of-(?P<ile>\d{5})\.gguf$", re.I)
_HF_KWANT_RE = re.compile(
    r"(?:^|[-_. /])("
    r"(?:UD-)?"
    r"(?:IQ[1-4]_(?:XXS|XS|S|M|NL)"
    r"|Q[2-8]_(?:K_(?:XXS|XS|S|M|L|XL)|K|0|1)"
    r"|TQ[12]_0"
    r"|MXFP4(?:_MOE)?"
    r"|BF16|F16|F32)"
    r")(?:$|[-_. /])",
    re.I,
)
_HF_MOE_RE = re.compile(
    r"(?:^|[-_./])(?:a\d+(?:\.\d+)?b|\d+x\d+(?:\.\d+)?b|\d+e|moe|mixtral|gpt-oss)(?:$|[-_./])",
    re.I,
)
_HF_SHA256_RE = re.compile(r"^[0-9a-f]{64}$")


@dataclass(frozen=True)
class SpecHF:
    org: str
    repo: str
    rewizja: str = "main"
    plik: str = ""
    kwantyzacja: str = ""

    @property
    def repo_id(self) -> str:
        return f"{self.org}/{self.repo}"


def _bezpieczna_sciezka_hf(sciezka: str) -> bool:
    s = str(sciezka or "")
    if not s or s.startswith("/") or "\\" in s or any(ord(c) < 32 for c in s):
        return False
    czesci = s.split("/")
    return all(c and c not in (".", "..") for c in czesci)


def _waliduj_czlon_hf(wartosc: str, wzor: re.Pattern[str]) -> bool:
    return bool(wartosc and wartosc not in (".", "..") and ".." not in wartosc and wzor.fullmatch(wartosc))


def parsuj_link_hf(tekst: str) -> SpecHF:
    """Parsuje link albo skrót Hugging Face:
    - https://huggingface.co/<org>/<repo>
    - https://huggingface.co/<org>/<repo>/resolve/<rev>/<plik>.gguf (albo /blob/)
    - <org>/<repo>
    - <org>/<repo>:<kwantyzacja>
    Akceptuje wyłącznie huggingface.co przez https."""
    blad_link = BladInstalacjiLokalnej(
        "zly_link_hf",
        "Podaj link https://huggingface.co/autor/repo, link do pliku .gguf albo skrót autor/repo (np. Qwen/Qwen3-8B-GGUF:Q4_K_M).",
        "Enter an https://huggingface.co/owner/repo link, a .gguf file link, or owner/repo (e.g. Qwen/Qwen3-8B-GGUF:Q4_K_M).",
    )
    t = (tekst or "").strip()
    if not t or len(t) > 300 or any(c.isspace() or ord(c) < 32 for c in t):
        raise blad_link

    org = repo = kwant = plik = ""
    rewizja = "main"

    if "://" in t:
        try:
            p = urllib.parse.urlsplit(t)
            port = p.port
        except ValueError:
            raise blad_link from None
        if (p.scheme.lower() != "https" or (p.hostname or "").lower() != HF_HOST
                or port not in (None, 443) or p.username or p.password):
            raise BladInstalacjiLokalnej(
                "tylko_hf_https",
                "Obsługuję tylko adresy z huggingface.co przez https (albo skrót autor/repo).",
                "Only https links from huggingface.co (or owner/repo) are supported.",
            )
        czesci = [urllib.parse.unquote(c) for c in p.path.split("/") if c]
        if len(czesci) < 2 or any(c in (".", "..") or "\\" in c or any(ord(x) < 32 for x in c) for c in czesci):
            raise blad_link
        if czesci[0].lower() in _HF_NIE_MODEL:
            raise BladInstalacjiLokalnej(
                "zly_link_hf",
                "To nie jest repozytorium modelu na Hugging Face. Wklej adres repozytorium albo pliku .gguf.",
                "This is not a Hugging Face model repository. Paste a model repository or .gguf file link.",
            )
        org, repo = czesci[0], czesci[1]
        if len(czesci) == 2:
            if ":" in repo:
                repo, kwant = repo.split(":", 1)
                if not kwant:
                    raise blad_link
        elif czesci[2] in ("resolve", "blob") and len(czesci) >= 5:
            rewizja = czesci[3]
            plik = "/".join(czesci[4:])
            if not plik.lower().endswith(".gguf"):
                raise BladInstalacjiLokalnej(
                    "zly_link_hf",
                    "Ten link wskazuje plik bez rozszerzenia .gguf.",
                    "This link points to a file without the .gguf extension.",
                )
        elif czesci[2] == "tree" and len(czesci) >= 4:
            rewizja = czesci[3]
            if len(czesci) > 4 and _waliduj_czlon_hf(czesci[-1], _HF_KWANT_ARG_RE):
                kwant = czesci[-1]
        else:
            raise blad_link
    else:
        if t.lower().startswith(("http:", "https:", "ftp:", "file:", "huggingface.co/", "www.")):
            raise BladInstalacjiLokalnej(
                "tylko_hf_https",
                "Obsługuję tylko adresy z huggingface.co przez https (albo skrót autor/repo).",
                "Only https links from huggingface.co (or owner/repo) are supported.",
            )
        if t.count("/") != 1:
            raise blad_link
        org, reszta = t.split("/", 1)
        if org.lower() in _HF_NIE_MODEL or ":" in org:
            raise blad_link
        if ":" in reszta:
            repo, kwant = reszta.split(":", 1)
            if not kwant:
                raise blad_link
        else:
            repo = reszta

    if not _waliduj_czlon_hf(org, _HF_NAZWA_RE) or not _waliduj_czlon_hf(repo, _HF_NAZWA_RE):
        raise blad_link
    if not _waliduj_czlon_hf(rewizja, _HF_REW_RE):
        raise blad_link
    if kwant and not _waliduj_czlon_hf(kwant, _HF_KWANT_ARG_RE):
        raise blad_link
    if plik and not _bezpieczna_sciezka_hf(plik):
        raise blad_link

    return SpecHF(org=org, repo=repo, rewizja=rewizja, plik=plik, kwantyzacja=kwant)


class _TylkoHFHttps(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        p = urllib.parse.urlsplit(newurl)
        if p.scheme.lower() != "https" or (p.hostname or "").lower() != HF_HOST or p.port not in (None, 443):
            return None
        return super().redirect_request(req, fp, code, msg, headers, newurl)


def pobierz_drzewo_hf(spec: SpecHF, *, timeout: float = 15.0,
                      pobierz_json: Callable[[str], Any] | None = None) -> list[dict[str, Any]]:
    """Jedno zapytanie do API HF `tree/<rev>?recursive=1` po listę plików, rozmiarów i sum sha256 (lfs.oid)."""
    url = (f"https://{HF_HOST}/api/models/{urllib.parse.quote(spec.org, safe='')}/"
           f"{urllib.parse.quote(spec.repo, safe='')}/tree/{urllib.parse.quote(spec.rewizja, safe='')}?recursive=1")
    if pobierz_json is not None:
        dane = pobierz_json(url)
    else:
        prosba = urllib.request.Request(url, headers={"User-Agent": pobieracz.AGENT, "Accept": "application/json"})
        otwieracz = urllib.request.build_opener(_TylkoHFHttps)
        try:
            with otwieracz.open(prosba, timeout=timeout) as r:
                surowe = r.read(HF_ODPOWIEDZ_MAKS + 1)
        except urllib.error.HTTPError as e:
            if e.code in (401, 403):
                raise BladInstalacjiLokalnej(
                    "hf_wymaga_logowania",
                    "To repozytorium wymaga logowania na Hugging Face (w tej wersji pobieram tylko publiczne modele).",
                    "This repository requires Hugging Face sign-in (this version downloads public models only).",
                ) from None
            if e.code == 404:
                raise BladInstalacjiLokalnej(
                    "hf_nie_znaleziono",
                    f"Nie znalazłem repozytorium {spec.repo_id} na Hugging Face.",
                    f"Repository {spec.repo_id} was not found on Hugging Face.",
                ) from None
            raise BladInstalacjiLokalnej(
                "hf_blad_polaczenia",
                f"Hugging Face zwrócił błąd HTTP {e.code}. Spróbuj za chwilę.",
                f"Hugging Face returned HTTP {e.code}. Try again in a moment.",
            ) from None
        except (urllib.error.URLError, OSError, TimeoutError) as e:
            szcz = str(getattr(e, "reason", e))[:120]
            raise BladInstalacjiLokalnej(
                "hf_blad_polaczenia",
                f"Nie udało się połączyć z Hugging Face ({szcz}).",
                f"Could not connect to Hugging Face ({szcz}).",
            ) from None
        if len(surowe) > HF_ODPOWIEDZ_MAKS:
            raise BladInstalacjiLokalnej(
                "hf_blad_polaczenia",
                "Odpowiedź z Hugging Face jest zbyt duża.",
                "Response from Hugging Face is too large.",
            )
        try:
            dane = json.loads(surowe.decode("utf-8"))
        except (UnicodeDecodeError, ValueError):
            raise BladInstalacjiLokalnej(
                "hf_blad_polaczenia",
                "Hugging Face zwrócił nieczytelne dane.",
                "Hugging Face returned unreadable data.",
            ) from None
    if not isinstance(dane, list):
        raise BladInstalacjiLokalnej(
            "hf_blad_polaczenia",
            "Nieoczekiwana odpowiedź API Hugging Face.",
            "Unexpected Hugging Face API response.",
        )
    return [w for w in dane if isinstance(w, dict)]


def czy_moe(nazwa_repo: str, nazwa_pliku: str = "") -> bool:
    """Czy nazwa repozytorium albo pliku wskazuje architekturę MoE (np. A3B, 8x7B, 16E, MoE)."""
    tekst = f"{nazwa_repo} {nazwa_pliku}"
    return bool(_HF_MOE_RE.search(tekst))


def wykryj_kwantyzacje(sciezka: str) -> str:
    """Wyciąga nazwę kwantyzacji z nazwy pliku GGUF (np. Q4_K_M, UD-Q4_K_XL, IQ3_XXS, Q8_0)."""
    nazwa = sciezka.rsplit("/", 1)[-1]
    rdzen = re.sub(r"\.gguf$", "", nazwa, flags=re.I)
    m = _HF_KWANT_RE.search(rdzen)
    if m:
        return m.group(1).upper()
    if "/" in sciezka:
        m_kat = _HF_KWANT_RE.search(sciezka.rsplit("/", 1)[0])
        if m_kat:
            return m_kat.group(1).upper()
    return rdzen


def _wybierz_mmproj(kandydaci: list[dict[str, Any]]) -> dict[str, Any] | None:
    if not kandydaci:
        return None

    def waga(p: dict[str, Any]) -> tuple[int, int]:
        n = p["cel"].rsplit("/", 1)[-1].lower()
        if "f16" in n and "bf16" not in n:
            prio = 0
        elif "bf16" in n:
            prio = 1
        elif "q8_0" in n or "q8" in n:
            prio = 2
        elif "f32" in n:
            prio = 3
        else:
            prio = 4
        return prio, int(p["rozmiar"])

    return min(kandydaci, key=waga)


def _url_pliku_hf(spec: SpecHF, sciezka: str) -> str:
    return (f"https://{HF_HOST}/{urllib.parse.quote(spec.org, safe='')}/"
            f"{urllib.parse.quote(spec.repo, safe='')}/resolve/"
            f"{urllib.parse.quote(spec.rewizja, safe='')}/{urllib.parse.quote(sciezka, safe='/')}")


def grupuj_pliki_hf(wpisy: list[dict[str, Any]], spec: SpecHF) -> tuple[list[dict[str, Any]], dict[str, Any] | None]:
    """Z listy plików API HF wybiera pliki .gguf z sumą sha256 (lfs.oid), grupuje pliki dzielone
    `-0000N-of-0000M` i oddziela projektor wizji `mmproj` (dołączany automatycznie, gdy model ma wizję)."""
    mmproj_kandydaci: list[dict[str, Any]] = []
    pojedyncze: list[dict[str, Any]] = []
    dzielone: dict[str, list[tuple[int, int, dict[str, Any]]]] = {}
    bylo_gguf_bez_sha = False

    for w in wpisy:
        if w.get("type") not in (None, "file"):
            continue
        sciezka = str(w.get("path") or "")
        if not sciezka.lower().endswith(".gguf") or not _bezpieczna_sciezka_hf(sciezka):
            continue
        nazwa_low = sciezka.rsplit("/", 1)[-1].lower()
        if "imatrix" in nazwa_low:
            continue
        lfs = w.get("lfs") if isinstance(w.get("lfs"), dict) else {}
        sha = str(lfs.get("oid") or "").strip().lower()
        if not _HF_SHA256_RE.fullmatch(sha):
            bylo_gguf_bez_sha = True
            continue
        rozm = int(lfs.get("size") or w.get("size") or 0)
        if rozm <= 0:
            continue
        rekord = {"cel": sciezka, "url": _url_pliku_hf(spec, sciezka), "sha256": sha, "rozmiar": rozm}
        if "mmproj" in nazwa_low:
            if spec.plik and sciezka == spec.plik:
                raise BladInstalacjiLokalnej(
                    "hf_tylko_mmproj",
                    "Ten link wskazuje plik mmproj (projektor obrazu), a nie sam model. Wklej adres repozytorium albo głównego pliku GGUF.",
                    "This link points to an mmproj vision file, not the model itself. Paste the repository or main GGUF link.",
                )
            mmproj_kandydaci.append(rekord)
            continue
        m_podz = _HF_PODZIAL_RE.match(sciezka)
        if m_podz:
            baza = m_podz.group("baza")
            dzielone.setdefault(baza, []).append((int(m_podz.group("nr")), int(m_podz.group("ile")), rekord))
        else:
            pojedyncze.append(rekord)

    mmproj = _wybierz_mmproj(mmproj_kandydaci)
    warianty: list[dict[str, Any]] = []

    def dodaj_wariant(baza_sciezki: str, czesci_pliki: list[dict[str, Any]]) -> None:
        glowny = czesci_pliki[0]["cel"]
        rozm_mod = sum(p["rozmiar"] for p in czesci_pliki)
        rozm_mm = mmproj["rozmiar"] if mmproj else 0
        pliki_wszystkie = [*czesci_pliki, *([mmproj] if mmproj else [])]
        kwant = wykryj_kwantyzacje(baza_sciezki)
        warianty.append({
            "baza": baza_sciezki,
            "kwantyzacja": kwant,
            "pliki": pliki_wszystkie,
            "glowny_plik": glowny,
            "mmproj_plik": mmproj["cel"] if mmproj else "",
            "czesci": len(czesci_pliki),
            "ma_wizje": bool(mmproj),
            "moe": czy_moe(spec.repo, glowny),
            "rozmiar_modelu": rozm_mod,
            "rozmiar_mmproj": rozm_mm,
            "rozmiar": rozm_mod + rozm_mm,
        })

    for rek in pojedyncze:
        dodaj_wariant(re.sub(r"\.gguf$", "", rek["cel"], flags=re.I), [rek])

    for baza, elementy in dzielone.items():
        elementy.sort(key=lambda x: x[0])
        ile = elementy[0][1]
        numery = [x[0] for x in elementy]
        if ile < 2 or any(x[1] != ile for x in elementy) or numery != list(range(1, ile + 1)):
            continue
        dodaj_wariant(baza, [x[2] for x in elementy])

    if not warianty:
        if bylo_gguf_bez_sha:
            raise BladInstalacjiLokalnej(
                "hf_brak_sha256",
                f"Pliki GGUF w repozytorium {spec.repo_id} nie mają sumy kontrolnej sha256 (LFS).",
                f"GGUF files in {spec.repo_id} have no sha256 (LFS) checksum.",
            )
        raise BladInstalacjiLokalnej(
            "hf_brak_gguf",
            f"W repozytorium {spec.repo_id} nie znalazłem żadnych plików GGUF.",
            f"No GGUF files were found in {spec.repo_id}.",
        )

    warianty.sort(key=lambda w: (w["rozmiar"], w["kwantyzacja"], w["glowny_plik"]))
    licznik: dict[str, int] = {}
    for w in warianty:
        k = w["kwantyzacja"]
        licznik[k] = licznik.get(k, 0) + 1
    for w in warianty:
        k = w["kwantyzacja"]
        if licznik[k] == 1:
            w["id"] = k
        else:
            w["id"] = w["baza"].rsplit("/", 1)[-1]
    return warianty, mmproj


def ocen_kwantyzacje_hf(kwantyzacje: list[dict[str, Any]], sprzet: Sprzet) -> tuple[list[dict[str, Any]], dict[str, Any]]:
    """Ocenia każdą kwantyzację pod pamięć tego komputera (ta sama logika co dobór w lokalny_instalator:
    VRAM/RAM, Apple ok. 3/4 pamięci) i wybiera domyślnie największą mieszczącą się z zapasem."""
    if sprzet.gpu_typ == "apple":
        gpu_gb = sprzet.vram_gb if sprzet.vram_gb > 0 else sprzet.ram_gb * 0.75
        glowny_zapas = gpu_gb * 0.80
        glowny_maks = gpu_gb * 0.92
        hybryda_zapas = 0.0
        hybryda_maks = 0.0
        glowny_tryb = "gpu"
    elif sprzet.gpu_typ != "brak" and sprzet.vram_gb >= 1.0:
        gpu_gb = sprzet.vram_gb
        glowny_zapas = gpu_gb * 0.80
        glowny_maks = gpu_gb * 0.92
        hybryda_zapas = (gpu_gb + sprzet.ram_gb * 0.65) * 0.85
        hybryda_maks = gpu_gb + sprzet.ram_gb * 0.70
        glowny_tryb = "gpu"
    else:
        glowny_zapas = sprzet.ram_gb * 0.65
        glowny_maks = sprzet.ram_gb * 0.78
        hybryda_zapas = 0.0
        hybryda_maks = 0.0
        glowny_tryb = "cpu"

    ocenione: list[dict[str, Any]] = []
    for w in kwantyzacje:
        rozm_gib = w["rozmiar"] / (1024 ** 3)
        r_pl, r_en = _format_rozmiar(w["rozmiar"])
        if glowny_zapas > 0 and rozm_gib <= glowny_zapas:
            miesci, zapas, tryb = True, True, glowny_tryb
            et_pl, et_en = ("Mieści się", "Fits") if glowny_tryb == "gpu" else ("Mieści się (CPU)", "Fits (CPU)")
        elif glowny_maks > 0 and rozm_gib <= glowny_maks:
            miesci, zapas, tryb = True, False, glowny_tryb
            et_pl, et_en = ("Na styk", "Tight fit") if glowny_tryb == "gpu" else ("Na styk (CPU)", "Tight fit (CPU)")
        elif hybryda_zapas > 0 and rozm_gib <= hybryda_zapas:
            miesci, zapas, tryb = True, True, "gpu+ram"
            et_pl, et_en = "GPU + RAM", "GPU + RAM"
        elif hybryda_maks > 0 and rozm_gib <= hybryda_maks:
            miesci, zapas, tryb = True, False, "gpu+ram"
            et_pl, et_en = "GPU + RAM (na styk)", "GPU + RAM (tight)"
        else:
            miesci, zapas, tryb = False, False, "za_duzy"
            et_pl, et_en = "Za duży", "Too large"
        ocenione.append({
            **w,
            "rozmiar_tekst": r_pl,
            "rozmiar_tekst_en": r_en,
            "miesci_sie": miesci,
            "z_zapasem": zapas,
            "tryb": tryb,
            "pamiec_tekst": et_pl,
            "pamiec_tekst_en": et_en,
            "polecana": False,
        })

    # Domyślny wybór: największa kwantyzacja mieszcząca się w głównej pamięci z zapasem, potem na styk,
    # potem hybrydowo GPU + RAM z zapasem / na styk, a gdy żadna się nie mieści: najmniejsza.
    grupy = (
        [x for x in ocenione if x["tryb"] == glowny_tryb and x["z_zapasem"]],
        [x for x in ocenione if x["tryb"] == glowny_tryb and x["miesci_sie"]],
        [x for x in ocenione if x["tryb"] == "gpu+ram" and x["z_zapasem"]],
        [x for x in ocenione if x["tryb"] == "gpu+ram" and x["miesci_sie"]],
    )
    domyslna = next((max(g, key=lambda x: x["rozmiar"]) for g in grupy if g), ocenione[0])
    domyslna["polecana"] = True
    return ocenione, domyslna


def parametry_ogolne(rozmiar_bajty: int, sprzet: Sprzet, *, moe: bool = False) -> tuple[list[str], int]:
    """Ogólne flagi uruchomienia `llama-server` dobrane do rozmiaru modelu i pamięci (-ngl, przy MoE za dużym na
    kartę `--n-cpu-moe`). Zwraca (flagi, najmniejsze okno); właściwe okno dobiera `kandydaci_okna` po pobraniu pliku."""
    rozm_gib = rozmiar_bajty / (1024 ** 3)
    args: list[str] = []

    if sprzet.gpu_typ == "apple":
        gpu_gb = sprzet.vram_gb if sprzet.vram_gb > 0 else sprzet.ram_gb * 0.75
        args += ["-ngl", "99"]
    elif sprzet.gpu_typ != "brak" and sprzet.vram_gb >= 1.0:
        if rozm_gib <= sprzet.vram_gb * 0.90:
            args += ["-ngl", "99"]
        elif moe:
            nadmiar = max(0.0, (rozm_gib - sprzet.vram_gb * 0.70) / max(rozm_gib, 0.1))
            n_cpu_moe = max(8, min(48, round(nadmiar * 48)))
            args += ["-ngl", "99", "--n-cpu-moe", str(n_cpu_moe)]
        else:
            udzial = max(0.0, min(0.95, (sprzet.vram_gb * 0.75) / max(rozm_gib, 0.1)))
            ngl = 0 if udzial < 0.08 else max(1, round(udzial * 40))
            args += ["-ngl", str(ngl)]
    else:
        args += ["-ngl", "0"]

    args += ["-fa", "on", "-np", "1", "--jinja"]
    return args, KONTEKST_MIN


_GGUF_SKALARY = {0: "B", 1: "b", 2: "H", 3: "h", 4: "I", 5: "i", 6: "f", 7: "?", 10: "Q", 11: "q", 12: "d"}
_GGUF_POLA = {
    "block_count": "warstwy",
    "embedding_length": "wymiar",
    "attention.head_count": "glowy",
    "attention.head_count_kv": "glowy_kv",
    "attention.key_length": "wymiar_klucza",
    "attention.value_length": "wymiar_wartosci",
    "context_length": "okno_treningu",
}


def metadane_gguf(sciezka: Path | str) -> dict[str, Any]:
    """Architektura z nagłówka pliku GGUF: {architektura, warstwy, wymiar, glowy, glowy_kv, okno_treningu} (tylko to,
    co plik podaje). Pusty słownik, gdy to nie GGUF albo nagłówka nie da się przeczytać."""
    wynik: dict[str, Any] = {}

    def napis(f) -> str:
        (n,) = struct.unpack("<Q", f.read(8))
        if n > 1 << 24:
            raise ValueError("napis GGUF za długi")
        return f.read(n).decode("utf-8", "replace")

    def wartosc(f, typ: int):
        if typ in _GGUF_SKALARY:
            fmt = "<" + _GGUF_SKALARY[typ]
            return struct.unpack(fmt, f.read(struct.calcsize(fmt)))[0]
        if typ == 8:
            return napis(f)
        if typ == 9:
            (typ_el,) = struct.unpack("<I", f.read(4))
            (ile,) = struct.unpack("<Q", f.read(8))
            if typ_el in _GGUF_SKALARY:
                rozm = struct.calcsize("<" + _GGUF_SKALARY[typ_el])
                pierwsze = [struct.unpack("<" + _GGUF_SKALARY[typ_el], f.read(rozm))[0] for _ in range(min(ile, 256))]
                f.seek(rozm * (ile - len(pierwsze)), 1)
                return pierwsze
            for _ in range(ile):
                wartosc(f, typ_el)
            return None
        raise ValueError(f"nieznany typ GGUF {typ}")

    try:
        with open(sciezka, "rb") as f:
            if f.read(4) != b"GGUF":
                return {}
            (wersja,) = struct.unpack("<I", f.read(4))
            if wersja < 2:
                return {}
            _tensory, ile = struct.unpack("<QQ", f.read(16))
            for _ in range(min(ile, 10_000)):
                klucz = napis(f)
                (typ,) = struct.unpack("<I", f.read(4))
                w = wartosc(f, typ)
                if klucz == "general.architecture" and isinstance(w, str) and re.fullmatch(r"[\w.-]{1,40}", w):
                    wynik["architektura"] = w
                pole = next((v for k, v in _GGUF_POLA.items()
                             if klucz.endswith("." + k) and not klucz.startswith(("tokenizer.", "general."))), None)
                if pole is None or pole in wynik:
                    continue
                if isinstance(w, list):                      # liczba głów podana na warstwę: bierzemy największą
                    w = max((x for x in w if isinstance(x, int) and not isinstance(x, bool)), default=0)
                if isinstance(w, int) and not isinstance(w, bool) and w > 0:
                    wynik[pole] = w
                if len(wynik) == len(_GGUF_POLA) + 1:
                    break
    except (OSError, ValueError, struct.error, UnicodeError, RecursionError):
        return {}
    return wynik


def pamiec_kv_gib(meta: dict[str, Any], kontekst: int, udzial: float, rozm_gib: float) -> float:
    """Pamięć KV (klucze i wartości wszystkich warstw) dla okna `kontekst`, w GiB; `udzial` to rozmiar typu KV względem
    f16. Korzysta z `attention.key_length` i `attention.value_length` z GGUF (w Qwen3 4B wymiar głowy to 128, nie
    `embedding_length // head_count = 80`); bez tych pól spada do `wymiar // glowy`, a bez nagłówka do szacunku."""
    w, d, g = meta.get("warstwy"), meta.get("wymiar"), meta.get("glowy")
    wk, wv = meta.get("wymiar_klucza"), meta.get("wymiar_wartosci")
    if w and (wk or wv or (d and g)):
        domyslny = (d // g) if (d and g) else (wk or wv)
        dk = wk or domyslny
        dv = wv or dk
        glowy_kv = meta.get("glowy_kv") or g or 1
        na_token = w * (dk + dv) * glowy_kv * 2
    else:
        na_token = (50 + 20 * rozm_gib) * 1024
    return na_token * kontekst * udzial / 1024 ** 3


def kandydaci_okna(meta: dict[str, Any], rozmiar_bajty: int, sprzet: Sprzet, *, ub: int = 512) -> list[dict[str, Any]]:
    """Ustawienia okna do prób, od najlepszego: [{kontekst, kv, flagi, pamiec_gib, miesci_sie}]. Pierwsze to największe
    okno, które według szacunku mieści się w pamięci obok modelu (okno nie większe niż to, na którym model trenowano,
    i nie mniejsze niż KONTEKST_MIN), z najlepszą pamięcią KV, jaka się przy nim mieści (f16, potem q8_0 i q4_0,
    z `-fa on` także na CPU); kolejne są lżejsze, na wypadek gdy serwer nie wstanie. Na Apple Silicon budżet liczy się
    z limitu GPU Metal (`iogpu.wired_limit_mb`, albo 2/3 RAM do 36 GB i 3/4 powyżej) minus wagi minus bufory obliczeń
    rosnące z oknem i `-ub`. Na karcie z modelem w całości w VRAM ostatnia deska to pamięć KV w RAM (`-nkvo`). Model
    trenowany na oknie poniżej KONTEKST_MIN dostaje `--override-kv <architektura>.context_length`."""
    rozm_gib = rozmiar_bajty / (1024 ** 3)
    w_ram = 0.0                                              # budżet na KV w RAM, gdy model siedzi cały na karcie
    typy = _TYPY_KV
    apple_limit = 0.0
    if sprzet.gpu_typ == "apple":
        apple_limit = limit_gpu_apple(sprzet.ram_gb, sprzet.wired_limit_mb)
        if apple_limit <= 0 and sprzet.vram_gb > 0:
            apple_limit = sprzet.vram_gb
        staly_zapas = 0.0
        staly_budzet = 0.0
    elif sprzet.gpu_typ != "brak" and sprzet.vram_gb >= 1.0 and rozm_gib <= sprzet.vram_gb * 0.90:
        staly_zapas = 0.6
        staly_budzet = sprzet.vram_gb - rozm_gib - staly_zapas
        w_ram = sprzet.ram_gb * 0.60 - 1.0
    elif sprzet.gpu_typ != "brak" and sprzet.vram_gb >= 1.0:
        staly_zapas = 1.0
        staly_budzet = sprzet.vram_gb + sprzet.ram_gb * 0.65 - rozm_gib - staly_zapas
    else:
        staly_zapas = 0.5
        staly_budzet = sprzet.ram_gb * 0.70 - rozm_gib - staly_zapas

    def budzet_dla(okno: int) -> tuple[float, float]:
        if sprzet.gpu_typ == "apple":
            zapas = zapas_obliczen_apple(okno, ub)
            return apple_limit - rozm_gib - zapas, zapas
        return staly_budzet, staly_zapas

    sufit = max(meta.get("okno_treningu") or KONTEKST_MIN, KONTEKST_MIN)
    okna = sorted({min(o, sufit) for o in OKNA}, reverse=True)

    def wpis(okno: int, kv: str, udzial: float, *, nkvo: bool = False, miesci: bool = True) -> dict[str, Any]:
        # model trenowany na mniejszym oknie: serwer przycina okno do liczby z pliku, więc dostaje ją nadpisaną
        szersze = (["--override-kv", f"{meta['architektura']}.context_length=int:{okno}"]
                   if meta.get("architektura") and 0 < (meta.get("okno_treningu") or 0) < okno else [])
        _b, zapas = budzet_dla(okno)
        return {"kontekst": okno, "kv": kv, "pamiec_gib": round(pamiec_kv_gib(meta, okno, udzial, rozm_gib), 2),
                "zapas_gib": round(zapas, 2), "miesci_sie": miesci,
                "flagi": ["-c", str(okno), *(["-ctk", kv, "-ctv", kv] if kv != "f16" else []), *szersze,
                          *(["-nkvo"] if nkvo else [])]}

    # największe okno najpierw, w nim najlepsza pamięć KV; próbujemy tylko ustawień mieszczących się w pamięci
    lista = [
        wpis(okno, kv, udzial)
        for okno in okna
        for kv, udzial in typy
        if round(pamiec_kv_gib(meta, okno, udzial, rozm_gib), 2) <= budzet_dla(okno)[0]
    ]
    najmniejsze = wpis(okna[-1], *typy[-1])
    budzet_min, _ = budzet_dla(okna[-1])
    if not lista and w_ram > 0 and najmniejsze["pamiec_gib"] <= budzet_min + 0.3:     # na styk: próba na karcie
        lista = [najmniejsze]
    if w_ram > 0:
        for kv, udzial in _TYPY_KV:
            if round(pamiec_kv_gib(meta, okna[-1], udzial, rozm_gib), 2) <= w_ram:
                lista.append(wpis(okna[-1], kv, udzial, nkvo=True))
    if not lista:
        lista = [{**najmniejsze, "miesci_sie": False}]
    return lista


def okno_z_argv(argv: list[str]) -> int:
    """Okno z polecenia `llama-server` (`-c N`); 0, gdy polecenie go nie podaje."""
    try:
        return int(argv[argv.index("-c") + 1])
    except (ValueError, IndexError):
        return 0


def kv_z_argv(argv: list[str]) -> str:
    """Typ pamięci KV z polecenia `llama-server` (`-ctk <typ>`); bez flagi domyślnie `f16`."""
    try:
        return str(argv[argv.index("-ctk") + 1]).strip().lower()
    except (ValueError, IndexError):
        return "f16"


def bez_flag_okna(parametry: list[str]) -> list[str]:
    """Polecenie albo lista flag bez `-c`, `-ctk`, `-ctv`, `-nkvo` i `--override-kv` (razem z ich wartościami)."""
    wynik, i = [], 0
    while i < len(parametry):
        if parametry[i] in _FLAGI_OKNA:
            i += 1 + _FLAGI_OKNA[parametry[i]]
            continue
        wynik.append(parametry[i])
        i += 1
    return wynik


def _dopasuj_wariant_hf(kwantyzacje: list[dict[str, Any]], spec: SpecHF,
                        wymuszona_kwant: str = "") -> dict[str, Any] | None:
    if wymuszona_kwant:
        szuk = wymuszona_kwant.strip().lower()
        for w in kwantyzacje:
            if w["id"].lower() == szuk or w["kwantyzacja"].lower() == szuk:
                return w
        for w in kwantyzacje:
            if szuk in w["glowny_plik"].lower():
                return w
        dost = ", ".join(w["id"] for w in kwantyzacje[:8])
        raise BladInstalacjiLokalnej(
            "brak_kwantyzacji_hf",
            f"Nie znalazłem wariantu {wymuszona_kwant} w {spec.repo_id}. Dostępne: {dost}.",
            f"Quantization {wymuszona_kwant} was not found in {spec.repo_id}. Available: {dost}.",
        )
    if spec.plik:
        for w in kwantyzacje:
            if any(p["cel"] == spec.plik for p in w["pliki"]):
                return w
        raise BladInstalacjiLokalnej(
            "brak_pliku_hf",
            f"Nie znalazłem pliku {spec.plik} w repozytorium {spec.repo_id}.",
            f"File {spec.plik} was not found in {spec.repo_id}.",
        )
    if spec.kwantyzacja:
        return _dopasuj_wariant_hf(kwantyzacje, spec, spec.kwantyzacja)
    return None


def sprawdz_hf(link: str, sprzet: Sprzet | None = None, *,
               pobierz_json: Callable[[str], Any] | None = None) -> dict[str, Any]:
    """Sprawdza link Hugging Face jednym zapytaniem do API, zwraca listę kwantyzacji z rozmiarem i oceną pamięci."""
    spec = parsuj_link_hf(link)
    sprzet = sprzet or wykryj_sprzet()
    wpisy = pobierz_drzewo_hf(spec, pobierz_json=pobierz_json)
    kwantyzacje, mmproj = grupuj_pliki_hf(wpisy, spec)
    ocenione, domyslna = ocen_kwantyzacje_hf(kwantyzacje, sprzet)
    wybrana = _dopasuj_wariant_hf(ocenione, spec) or domyslna
    return {
        "repo_id": spec.repo_id,
        "org": spec.org,
        "repo": spec.repo,
        "rewizja": spec.rewizja,
        "ma_wizje": bool(mmproj),
        "mmproj_plik": mmproj["cel"] if mmproj else "",
        "moe": bool(wybrana["moe"]),
        "sprzet": sprzet.slownik(),
        "sprzet_etykieta": _krotka_nazwa_gpu(sprzet),
        "kwantyzacje": ocenione,
        "domyslna": domyslna["id"],
        "wybrana": wybrana["id"],
        "wymuszona": bool(spec.plik or spec.kwantyzacja),
    }


def plan_hf(app: Path, link: str, sprzet: Sprzet | None = None, *, kwantyzacja: str = "",
            u: Uklad | None = None, pobierz_json: Callable[[str], Any] | None = None) -> dict[str, Any]:
    """Pełny plan pobrania i uruchomienia modelu z Hugging Face: sprzęt, pliki z sha256, parametry llama-server."""
    sprzet = sprzet or wykryj_sprzet()
    info = sprawdz_hf(link, sprzet, pobierz_json=pobierz_json)
    spec = parsuj_link_hf(link)
    wybrana = (_dopasuj_wariant_hf(info["kwantyzacje"], spec, kwantyzacja) if kwantyzacja
               else next(w for w in info["kwantyzacje"] if w["id"] == info["wybrana"]))

    narz = manifest.wczytaj(app)
    backend, nazwy_narz = wybierz_pakiety_llama(sprzet, narz)
    pakiety_plan = []
    for n in nazwy_narz:
        p = manifest.plik(narz, n, sprzet.platforma)
        pakiety_plan.append({"nazwa": n, "wersja": manifest.wersja(narz, n), "url": p["url"],
                             "sha256": p["sha256"], "rozmiar": int(p["rozmiar"]), "format": p["format"]})

    pliki_mod = [{"cel": x["cel"], "url": x["url"], "sha256": x["sha256"], "rozmiar": int(x["rozmiar"])}
                 for x in wybrana["pliki"]]
    katalog_rel = f"hf/{spec.org}--{spec.repo}"
    m_wpis = {
        "katalog": katalog_rel,
        "zrodlo": f"https://{HF_HOST}/{spec.repo_id}",
        "rewizja": spec.rewizja,
        "licencja": "Hugging Face",
        "rola": "model lokalny (Hugging Face)",
        "pliki": pliki_mod,
    }
    parametry, kontekst = parametry_ogolne(wybrana["rozmiar"], sprzet, moe=bool(wybrana["moe"]))
    razem_b = sum(x["rozmiar"] for x in pakiety_plan) + sum(x["rozmiar"] for x in pliki_mod)
    gb_pl, gb_en = _format_rozmiar(razem_b)
    sprzet_et = _krotka_nazwa_gpu(sprzet)

    zainstalowany = False
    if u is not None:
        kat_mod = modele.katalog(u.jarvo_dane / "models", m_wpis)
        zainstalowany = modele.gotowy(kat_mod, m_wpis) and _znajdz_binarke_w(u.program / "narzedzia" / nazwy_narz[0]) is not None

    ostrzezenie = ""
    ostrzezenie_en = ""
    if not wybrana["miesci_sie"]:
        ostrzezenie = f"Ten wariant ({wybrana['rozmiar_tekst']}) może nie zmieścić się w pamięci tego komputera."
        ostrzezenie_en = f"This quantization ({wybrana['rozmiar_tekst_en']}) may not fit in this computer's memory."

    return {
        "mozliwy": True,
        "zrodlo": "hf",
        "sprzet": sprzet.slownik(),
        "backend": backend,
        "model": {
            "id": spec.repo,
            "nazwa": spec.repo,
            "nazwa_pelna": f"{spec.repo} ({wybrana['kwantyzacja']})",
            "repo_id": spec.repo_id,
            "kwantyzacja": wybrana["kwantyzacja"],
            "katalog": katalog_rel,
            "glowny_plik": wybrana["glowny_plik"],
            "mmproj_plik": wybrana["mmproj_plik"],
            "ma_wizje": bool(wybrana["ma_wizje"]),
            "moe": bool(wybrana["moe"]),
            "kontekst": kontekst,
            "pliki": len(pliki_mod),
        },
        "hf": info,
        "wybrana_kwantyzacja": wybrana,
        "m_wpis": m_wpis,
        "pakiety": pakiety_plan,
        "pliki_modelu": pliki_mod,
        "pobranie_bajty": razem_b,
        "pobranie_tekst": gb_pl,
        "pobranie_tekst_en": gb_en,
        "zdanie": f"{sprzet_et}: {spec.repo} ({wybrana['kwantyzacja']}), pobiorę {gb_pl}",
        "zdanie_en": f"{sprzet_et}: {spec.repo} ({wybrana['kwantyzacja']}), I will download {gb_en}",
        "ostrzezenie": ostrzezenie,
        "ostrzezenie_en": ostrzezenie_en,
        "parametry": parametry,
        "port": PORT,
        "adres": ADRES,
        "zainstalowany": zainstalowany,
    }


# ----------------------------------------------------------------------------------------------- binarka i usługa

def _znajdz_binarke_w(katalog: Path) -> Path | None:
    """Szuka `llama-server.exe` / `llama-server` w katalogu narzędzia (płytko: do 3 poziomów)."""
    if not katalog.is_dir():
        return None
    nazwy = ("llama-server.exe", "llama-server") if os.name == "nt" else ("llama-server", "llama-server.exe")
    for nazwa in nazwy:
        bezp = katalog / nazwa
        if bezp.is_file():
            return bezp
        for p in sorted(katalog.rglob(nazwa)):
            if p.is_file():
                return p
    return None


def sciezka_logu_serwera(u: Uklad) -> Path:
    """Stała ścieżka dziennika `llama-server` (dla diagnostyki i lokalnego REACTOR-a na każdym systemie)."""
    return u.stan / "logs" / "llama-server.log"


def polecenie_serwera(binarka: Path | str, sciezka_modelu: Path | str, parametry: list[str],
                      *, host: str = HOST, port: int = PORT, alias: str = "",
                      mmproj: Path | str | None = None,
                      log_plik: Path | str | None = None) -> list[str]:
    """Pełne polecenie uruchomienia `llama-server` zawsze z jawnym `--host 127.0.0.1 --port 8080`; `--alias` daje
    w `/v1/models` krótką nazwę modelu zamiast pełnej ścieżki pliku, `--mmproj` podpina projektor wizji, `--metrics`
    włącza liczniki prędkości serwera, `-fit off` wyłącza autokorektę okna w llama.cpp (sama dobieramy okno i KV
    i nie pozwalamy serwerowi przyciąć `-c` poniżej KONTEKST_MIN), a `--log-file` kieruje dziennik postępu
    wczytywania promptu do jednego pliku niezależnie od tego, czy usługę uruchamia systemd, nadzorca czy instalator."""
    dodatki: list[str] = []
    if "-fit" not in parametry and "--fit" not in parametry:
        dodatki += ["-fit", "off"]
    if log_plik and "--log-file" not in parametry:
        dodatki += ["--log-file", str(log_plik)]
    return [str(binarka), "--host", host, "--port", str(port), "-m", str(sciezka_modelu),
            *(["--mmproj", str(mmproj)] if mmproj else []),
            *(["--alias", alias] if alias else []), "--metrics", *dodatki, *parametry]


def blad_inteligentnej_kontroli(kod: int | None = None, tekst: str = "", exc: BaseException | None = None) -> bool:
    """Czy błąd uruchomienia `llama-server` to blokada Inteligentnej kontroli aplikacji Windows
    (0xc0e90002 „Zły obraz” albo WinError 4551)."""
    if kod in KOD_SMART_APP_CONTROL:
        return True
    if exc is not None and getattr(exc, "winerror", None) == 4551:
        return True
    t = f"{tekst} {exc or ''}".lower()
    return any(w in t for w in ("4551", "0xc0e90002", "c0e90002", "zły obraz", "kontroli aplikacji",
                                "application control", "smart app control"))


def sciezka_stanu_uslugi(u: Uklad) -> Path:
    return u.stan / PLIK_USLUGI


def wczytaj_stan_uslugi(u: Uklad) -> dict:
    d = srodowisko.wczytaj_json(sciezka_stanu_uslugi(u)) or {}
    return d if isinstance(d, dict) else {}


def zapisz_stan_uslugi(u: Uklad, dane: dict) -> Path:
    u.stan.mkdir(parents=True, exist_ok=True)
    sciezka = sciezka_stanu_uslugi(u)
    przenosne.zapisz_atomowo(sciezka, json.dumps(dane, ensure_ascii=False, indent=2) + "\n")
    return sciezka


def _nazwa_jednostki_systemd(u: Uklad) -> str:
    domyslny = sciezki._korzen({k: v for k, v in os.environ.items() if k != "JARVO_ROOT"})
    try:
        ten_sam = u.root.resolve() == domyslny.resolve()
    except OSError:
        ten_sam = str(u.root) == str(domyslny)
    if ten_sam:
        return "jarvo-llama.service"
    skrot = hashlib.sha256(str(u.root.resolve()).encode("utf-8")).hexdigest()[:8]
    return f"jarvo-llama-{skrot}.service"


def tresc_jednostki_systemd(argv: list[str], katalog: Path, *, nazwa_modelu: str = "") -> str:
    """Jednostka `systemd --user` z automatycznym restartem po awarii."""
    cmd = " ".join(shlex.quote(str(a)) for a in argv)
    opis = f"Jarvo llama-server ({nazwa_modelu})" if nazwa_modelu else "Jarvo llama-server"
    return (
        "[Unit]\n"
        f"Description={opis}\n"
        "After=network.target\n\n"
        "[Service]\n"
        "Type=simple\n"
        f"WorkingDirectory={katalog}\n"
        f"Environment=LD_LIBRARY_PATH={katalog}\n"
        f"ExecStart={cmd}\n"
        "Restart=on-failure\n"
        "RestartSec=5\n"
        "TimeoutStopSec=30\n\n"
        "[Install]\n"
        "WantedBy=default.target\n"
    )


def _uruchom_systemd(u: Uklad, argv: list[str], katalog: Path, nazwa_modelu: str) -> tuple[bool, str]:
    """Linux: zapisuje i uruchamia `jarvo-llama.service` w `systemd --user`. Zwraca (udane, info)."""
    if sys.platform != "linux" or not shutil.which("systemctl"):
        return False, "brak systemctl"
    katalog_u = Path(os.environ.get("XDG_CONFIG_HOME") or (Path.home() / ".config")) / "systemd" / "user"
    katalog_u.mkdir(parents=True, exist_ok=True)
    nazwa = _nazwa_jednostki_systemd(u)
    plik = katalog_u / nazwa
    przenosne.zapisz_atomowo(plik, tresc_jednostki_systemd(argv, katalog, nazwa_modelu=nazwa_modelu))
    try:
        from . import zmiany_hosta
        zmiany_hosta.dopisz(u, "plik", str(plik), "usługa systemd --user dla llama-server (jarvo local-ai)")
    except Exception:
        pass
    kod1, _ = _wykonaj_cicho(["systemctl", "--user", "daemon-reload"], timeout=10.0)
    if kod1 != 0:
        return False, "brak user busa systemd"
    kod2, wyj2 = _wykonaj_cicho(["systemctl", "--user", "enable", "--now", nazwa], timeout=15.0)
    if kod2 != 0:
        return False, wyj2 or "systemctl enable --now nie powiodło się"
    kod3, _ = _wykonaj_cicho(["systemctl", "--user", "restart", nazwa], timeout=15.0)
    return kod3 == 0, f"systemd --user ({nazwa})"


def _uruchom_proces_w_tle(u: Uklad, argv: list[str], katalog: Path) -> subprocess.Popen:
    """Uruchamia `llama-server` w tle (Windows bez okna konsoli, POSIX w nowej sesji), dziennik w `<stan>/logs`."""
    logi = u.stan / "logs"
    logi.mkdir(parents=True, exist_ok=True)
    # gdy polecenie samo ma `--log-file`, stdout/stderr kierujemy do osobnego pliku błędów startu, bez dublowania linii
    nazwa_logu = "llama-server.err.log" if "--log-file" in argv else "llama-server.log"
    log_plik = open(logi / nazwa_logu, "ab")
    env = dict(os.environ)
    if sys.platform.startswith("linux"):
        env["LD_LIBRARY_PATH"] = str(katalog) + (":" + env["LD_LIBRARY_PATH"] if env.get("LD_LIBRARY_PATH") else "")
    kw: dict[str, Any] = {"cwd": str(katalog), "env": env, "stdin": subprocess.DEVNULL,
                          "stdout": log_plik, "stderr": log_plik}
    if os.name == "nt":
        kw["creationflags"] = (getattr(subprocess, "CREATE_NO_WINDOW", 0)
                               | getattr(subprocess, "DETACHED_PROCESS", 0)
                               | getattr(subprocess, "CREATE_NEW_PROCESS_GROUP", 0))
    else:
        kw["start_new_session"] = True
    try:
        return subprocess.Popen(argv, **kw)
    except OSError as e:
        log_plik.close()
        if blad_inteligentnej_kontroli(exc=e):
            raise BladInstalacjiLokalnej("smart_app_control", KOMUNIKAT_SMART_APP_CONTROL_PL,
                                         KOMUNIKAT_SMART_APP_CONTROL_EN) from None
        raise BladInstalacjiLokalnej("start_serwera", f"Nie udało się uruchomić llama-server: {e}",
                                     f"Could not start llama-server: {e}") from None


def _czekaj_na_serwer(adres: str, proc: subprocess.Popen | None = None, *, limit_s: float = 90.0,
                      sprawdz_fn: Callable[[str], dict] | None = None) -> dict[str, dict]:
    """Czeka, aż `GET <adres>/models` zwróci listę modeli; szybki błąd, gdy proces padnie (np. 0xc0e90002)."""
    sprawdz_fn = sprawdz_fn or (lambda a: local_ai.modele(a, czas=2.0))
    koniec = time.monotonic() + limit_s
    while time.monotonic() < koniec:
        if proc is not None:
            kod = proc.poll()
            if kod is not None:
                if blad_inteligentnej_kontroli(kod=kod):
                    raise BladInstalacjiLokalnej("smart_app_control", KOMUNIKAT_SMART_APP_CONTROL_PL,
                                                 KOMUNIKAT_SMART_APP_CONTROL_EN)
                raise BladInstalacjiLokalnej(
                    "serwer_padl",
                    f"llama-server zamknął się podczas startu (kod {kod}). Sprawdź dziennik llama-server.log.",
                    f"llama-server exited during startup (code {kod}). Check llama-server.log.",
                )
        lista = sprawdz_fn(adres)
        if lista:
            return lista
        time.sleep(1.0)
    raise BladInstalacjiLokalnej(
        "serwer_timeout",
        f"llama-server nie odpowiedział pod {adres} w {int(limit_s)} s. Model może się jeszcze wczytywać.",
        f"llama-server did not respond at {adres} within {int(limit_s)} s. The model may still be loading.",
    )


def _port_wolny(host: str = HOST, port: int = PORT) -> bool:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as g:
        if os.name != "nt":
            g.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        try:
            g.bind((host, port))
        except OSError:
            return False
    return True


def _procesy_na_porcie(port: int = PORT) -> list[tuple[int, str]]:
    """[(pid, nazwa programu)] procesów słuchających na porcie; pusta lista, gdy system nie umie ich wskazać."""
    if os.name == "nt":
        _k, wyj = _wykonaj_cicho(["powershell", "-NoProfile", "-Command",
                                  f"Get-NetTCPConnection -LocalPort {port} -State Listen -ErrorAction SilentlyContinue | "
                                  "ForEach-Object { $p = Get-Process -Id $_.OwningProcess -ErrorAction SilentlyContinue; "
                                  "if ($p) { \"$($p.Id) $($p.ProcessName)\" } }"], timeout=15.0)
        pary = [l.split(None, 1) for l in wyj.splitlines() if l.strip()]
    else:
        _k, wyj = _wykonaj_cicho(["lsof", "-nP", f"-iTCP:{port}", "-sTCP:LISTEN", "-Fpc"], timeout=10.0)
        pary, pid = [], ""
        for l in wyj.splitlines():
            if l.startswith("p"):
                pid = l[1:]
            elif l.startswith("c") and pid:
                pary.append([pid, l[1:]])
        if not pary and sys.platform == "linux":
            _k, wyj = _wykonaj_cicho(["ss", "-ltnpH", f"sport = :{port}"], timeout=10.0)
            pary = [[m.group(2), m.group(1)] for m in re.finditer(r'users:\(\("([^"]+)",pid=(\d+)', wyj)]
    wynik = []
    for para in pary:
        if len(para) == 2 and para[0].isdigit():
            wynik.append((int(para[0]), para[1].strip()))
    return sorted(set(wynik))


def zatrzymaj_poprzedni_serwer(u: Uklad, *, limit_s: float = 30.0) -> None:
    """Zwalnia port usługi przed startem nowego serwera: wyłącza zapisaną usługę (nadzorca zatrzymuje swoją w sekundę,
    systemd na polecenie), a `llama-server`, który potem jeszcze trzyma port (uruchomiony przez wcześniejszą
    instalację), kończy. Cudzego programu na porcie nie rusza."""
    stan = wczytaj_stan_uslugi(u)
    if stan.get("wlaczony"):
        zapisz_stan_uslugi(u, {**stan, "wlaczony": False})
    if sys.platform == "linux" and shutil.which("systemctl"):
        _wykonaj_cicho(["systemctl", "--user", "stop", _nazwa_jednostki_systemd(u)], timeout=LIMIT_STOPU_SERWERA + 5)
    start = time.monotonic()
    while not _port_wolny():
        minelo = time.monotonic() - start
        if minelo >= 2.0:                                    # nadzorca miał czas zatrzymać swoją usługę
            procesy = _procesy_na_porcie()
            obce = [n for _pid, n in procesy if "llama" not in n.lower()]
            if obce:
                raise BladInstalacjiLokalnej(
                    "port_zajety", f"Port {PORT} na tym komputerze zajmuje inny program ({obce[0]}). Zamknij go i "
                    "zainstaluj model jeszcze raz.",
                    f"Port {PORT} on this computer is used by another program ({obce[0]}). Close it and install the "
                    "model again.")
            for pid, _n in procesy:
                try:
                    os.kill(pid, signal.SIGTERM if minelo < limit_s / 2 or os.name == "nt" else signal.SIGKILL)
                except OSError:
                    pass
        if minelo >= limit_s:
            raise BladInstalacjiLokalnej(
                "port_zajety", f"Port {PORT} na tym komputerze jest zajęty i nie udało się go zwolnić.",
                f"Port {PORT} on this computer is busy and could not be freed.")
        time.sleep(0.5)


def _zakoncz_proces(proc: subprocess.Popen | None, limit_s: float | None = None) -> None:
    if proc is None or proc.poll() is not None:
        return
    proc.terminate()
    try:
        proc.wait(LIMIT_STOPU_SERWERA if limit_s is None else limit_s)
    except subprocess.TimeoutExpired:
        proc.kill()
        proc.wait(10)


def limit_startu_s(rozmiar_bajty: int) -> float:
    """Czas na wczytanie modelu do pamięci: 90 s plus 15 s na każdy GiB pliku."""
    return 90.0 + 15.0 * rozmiar_bajty / (1024 ** 3)


def wykryj_blad_pamieci_w_tekscie(tekst: str) -> str:
    """Pierwsza linia błędu pamięci albo uszkodzonego backendu GPU w tekście/logu `llama-server`, albo pusty napis."""
    for linia in str(tekst or "").splitlines():
        if _BLAD_PAMIECI_LOG_RE.search(linia):
            return " ".join(linia.split())[:200]
    return ""


def _rozmiar_pliku(sciezka: Path | None) -> int:
    if sciezka is None:
        return 0
    try:
        return sciezka.stat().st_size
    except OSError:
        return 0


def _czytaj_log_od(sciezka: Path | None, offset: int = 0, maks_bajtow: int = 512 * 1024) -> str:
    if sciezka is None:
        return ""
    try:
        st = sciezka.stat()
    except OSError:
        return ""
    start = offset if 0 <= offset <= st.st_size else max(0, st.st_size - maks_bajtow)
    if st.st_size - start > maks_bajtow:
        start = st.st_size - maks_bajtow
    if st.st_size <= start:
        return ""
    try:
        with open(sciezka, "rb") as f:
            f.seek(start)
            return f.read(maks_bajtow).decode("utf-8", "replace")
    except OSError:
        return ""


def migawka_logow_serwera(u: Uklad, log_plik: Path | None = None) -> dict[Path, int]:
    """Bieżące pozycje bajtowe plików dziennika `llama-server` (przed startem) do wykrycia błędów od tego startu."""
    kandydaci = [log_plik, sciezka_logu_serwera(u), u.stan / "logs" / "llama-server.err.log", u.logi / "llama.log"]
    wynik: dict[Path, int] = {}
    for p in kandydaci:
        if p is not None and p not in wynik:
            wynik[p] = _rozmiar_pliku(p)
    return wynik


def blad_pamieci_w_logach(logi_od: dict[Path, int] | None) -> str:
    """Sprawdza wszystkie dzienniki serwera od zapisanej pozycji startu; zwraca linię błędu albo pusty napis."""
    if not logi_od:
        return ""
    for sciezka, offset in logi_od.items():
        znal = wykryj_blad_pamieci_w_tekscie(_czytaj_log_od(sciezka, offset))
        if znal:
            return znal
    return ""


def _blad_za_malo_pamieci(szczegol: str = "") -> BladInstalacjiLokalnej:
    dop = f" ({szczegol})" if szczegol else ""
    return BladInstalacjiLokalnej(
        "za_malo_pamieci",
        f"Serwer modelu zgłosił brak pamięci karty albo błąd obliczeń podczas próby odpowiedzi{dop}.",
        f"The model server reported out of memory or a compute error during the response check{dop}.",
    )


def sprawdz_odpowiedz_serwera(
    adres: str,
    model: str = "",
    *,
    timeout: float = LIMIT_PROBY_ODPOWIEDZI_S,
    proc: subprocess.Popen | None = None,
    logi_od: dict[Path, int] | None = None,
) -> dict[str, Any]:
    """Sprawdza, czy uruchomiony serwer naprawdę generuje odpowiedź (`POST /v1/chat/completions`, `max_tokens: 1`,
    wiadomość „ok”) i czy w dzienniku od tego startu nie ma błędów pamięci ani uszkodzonego backendu GPU.
    Błąd pamięci albo `Compute error` podnosi `BladInstalacjiLokalnej("za_malo_pamieci", ...)`."""
    url = adres.rstrip("/") + "/chat/completions"
    cialo = json.dumps({
        "model": model or "local",
        "messages": [{"role": "user", "content": "ok"}],
        "max_tokens": 1,
        "stream": False,
    }).encode("utf-8")
    koniec = time.monotonic() + max(1.0, float(timeout))
    while True:
        zostalo = max(1.0, koniec - time.monotonic())
        prosba = urllib.request.Request(
            url, data=cialo, method="POST",
            headers={"Content-Type": "application/json", "Accept": "application/json"},
        )
        try:
            with _BEZ_PROXY_OPENER.open(prosba, timeout=zostalo) as r:
                surowe = r.read(256 * 1024).decode("utf-8", "replace")
        except urllib.error.HTTPError as e:
            tresc_bl = ""
            try:
                tresc_bl = e.read(65536).decode("utf-8", "replace")
            except Exception:
                pass
            blad_log = blad_pamieci_w_logach(logi_od)
            if blad_log:
                raise _blad_za_malo_pamieci(blad_log) from None
            blad_odp = wykryj_blad_pamieci_w_tekscie(tresc_bl)
            if blad_odp:
                raise _blad_za_malo_pamieci(blad_odp) from None
            if e.code == 503 and time.monotonic() < koniec:
                time.sleep(0.5)
                continue
            if proc is not None:
                kod_p = proc.poll()
                if kod_p is not None:
                    if blad_inteligentnej_kontroli(kod=kod_p):
                        raise BladInstalacjiLokalnej("smart_app_control", KOMUNIKAT_SMART_APP_CONTROL_PL,
                                                     KOMUNIKAT_SMART_APP_CONTROL_EN) from None
                    raise BladInstalacjiLokalnej(
                        "serwer_padl",
                        f"llama-server zamknął się podczas próby odpowiedzi (kod {kod_p}).",
                        f"llama-server exited during response check (code {kod_p}).",
                    ) from None
            raise BladInstalacjiLokalnej(
                "serwer_blad",
                f"llama-server zwrócił błąd HTTP {e.code} na próbnej wiadomości ({tresc_bl[:140]}).",
                f"llama-server returned HTTP {e.code} on the test message ({tresc_bl[:140]}).",
            ) from None
        except (urllib.error.URLError, OSError, TimeoutError) as e:
            blad_log = blad_pamieci_w_logach(logi_od)
            if blad_log:
                raise _blad_za_malo_pamieci(blad_log) from None
            if proc is not None:
                kod_p = proc.poll()
                if kod_p is not None:
                    if blad_inteligentnej_kontroli(kod=kod_p):
                        raise BladInstalacjiLokalnej("smart_app_control", KOMUNIKAT_SMART_APP_CONTROL_PL,
                                                     KOMUNIKAT_SMART_APP_CONTROL_EN) from None
                    raise BladInstalacjiLokalnej(
                        "serwer_padl",
                        f"llama-server zamknął się podczas próby odpowiedzi (kod {kod_p}).",
                        f"llama-server exited during response check (code {kod_p}).",
                    ) from None
            raise BladInstalacjiLokalnej(
                "serwer_timeout",
                f"llama-server nie wygenerował próbnej odpowiedzi w {int(timeout)} s ({e}).",
                f"llama-server did not generate a test reply within {int(timeout)} s ({e}).",
            ) from None

        blad_log = blad_pamieci_w_logach(logi_od)
        if blad_log:
            raise _blad_za_malo_pamieci(blad_log)
        blad_odp = wykryj_blad_pamieci_w_tekscie(surowe)
        if blad_odp:
            raise _blad_za_malo_pamieci(blad_odp)
        try:
            dane = json.loads(surowe)
        except ValueError:
            raise BladInstalacjiLokalnej(
                "serwer_blad",
                "llama-server zwrócił nieczytelny wynik na próbnej wiadomości.",
                "llama-server returned unreadable output on the test message.",
            ) from None
        if isinstance(dane, dict) and dane.get("error"):
            err_txt = str(dane["error"])
            if wykryj_blad_pamieci_w_tekscie(err_txt):
                raise _blad_za_malo_pamieci(err_txt[:160])
            raise BladInstalacjiLokalnej(
                "serwer_blad",
                f"llama-server zgłosił błąd na próbnej wiadomości: {err_txt[:140]}",
                f"llama-server reported an error on the test message: {err_txt[:140]}",
            )
        if not isinstance(dane, dict) or not isinstance(dane.get("choices"), list) or not dane["choices"]:
            raise BladInstalacjiLokalnej(
                "serwer_blad",
                "llama-server nie zwrócił odpowiedzi na próbnej wiadomości.",
                "llama-server returned no choices on the test message.",
            )
        return dane


def uruchom_z_doborem_okna(u: Uklad, binarka: Path, sciezka_modelu: Path, baza: list[str],
                           kandydaci: list[dict[str, Any]], *, alias: str = "", mmproj: Path | None = None,
                           limit_s: float = 90.0,
                           limit_proby_s: float = LIMIT_PROBY_ODPOWIEDZI_S) -> tuple[subprocess.Popen, list[str], dict[str, Any], dict[str, dict]]:
    """Startuje `llama-server` z kolejnymi ustawieniami okna i sprawdza prawdziwą odpowiedzią (`POST /v1/chat/completions`
    oraz skanem dziennika od startu). Gdy serwer zamknie się przy starcie albo zgłosi brak pamięci / `Compute error`,
    zabija go i próbuje następnego, lżejszego ustawienia; inne błędy przerywają od razu."""
    log_plik = sciezka_logu_serwera(u)
    log_plik.parent.mkdir(parents=True, exist_ok=True)
    for i, k in enumerate(kandydaci):
        argv = polecenie_serwera(binarka, sciezka_modelu, [*baza, *k["flagi"]], alias=alias, mmproj=mmproj,
                                 log_plik=log_plik)
        logi_od = migawka_logow_serwera(u, log_plik)
        proc = _uruchom_proces_w_tle(u, argv, binarka.parent)
        try:
            lista = _czekaj_na_serwer(ADRES, proc, limit_s=limit_s)
            pierwszy = next(iter(lista), alias or "local")
            sprawdz_odpowiedz_serwera(ADRES, pierwszy, timeout=limit_proby_s, proc=proc, logi_od=logi_od)
            return proc, argv, k, lista
        except BladInstalacjiLokalnej as e:
            _zakoncz_proces(proc)
            if e.kod not in ("serwer_padl", "za_malo_pamieci"):
                raise
            # chwila na zwolnienie portu zanim wystartuje kolejny kandydat
            for _ in range(25):
                if _port_wolny():
                    break
                time.sleep(0.2)
            if i == len(kandydaci) - 1:
                raise BladInstalacjiLokalnej(
                    "za_malo_pamieci",
                    f"Model nie uruchomił się nawet z najmniejszym oknem, z którym pracuje Jarvo ({k['kontekst']} "
                    "tokenów). Najczęściej brakuje pamięci: wybierz mniejszy model albo mniejszą kwantyzację. "
                    "Szczegóły w dzienniku llama-server.log.",
                    f"The model did not start even with the smallest window Jarvo works with ({k['kontekst']} tokens). "
                    "Usually memory is too small: pick a smaller model or quantization. Details in llama-server.log.",
                ) from None
    raise BladInstalacjiLokalnej("start_serwera", "Brak ustawień okna do próby.", "No window settings to try.")


def _scal_katalog(zrodlo: Path, cel: Path) -> None:
    """Kopiuje pliki bibliotek (np. `cudart`) obok binarki `llama-server`."""
    for p in zrodlo.rglob("*"):
        if not p.is_file() or p.name == ".jarvo-suma":
            continue
        dst = cel / p.name
        if not dst.exists() or dst.stat().st_size != p.stat().st_size:
            shutil.copy2(p, dst)


# ----------------------------------------------------------------------------------------------- pełna instalacja

def zainstaluj(
    u: Uklad,
    app: Path,
    *,
    sprzet: Sprzet | None = None,
    model_id: str = "",
    hf: str = "",
    kwantyzacja: str = "",
    domyslny: bool = False,
    pasek: bool = True,
    postep: Callable[[dict[str, Any]], None] | None = None,
    uruchom_serwer: bool = True,
    pobierz_json: Callable[[str], Any] | None = None,
) -> dict[str, Any]:
    """Jedno kliknięcie / `jarvo local-ai zainstaluj` (także `--hf <link>`):
    pobiera `llama.cpp` (+ `cudart`), pobiera model GGUF z sumami, zapisuje i uruchamia usługę na
    `127.0.0.1:8080`, podpina dostawcę `local-ai` w profilach Jarva (i ustawia jako domyślny mózg, gdy
    `domyslny=True`)."""
    def zglos(etap: str, opis: str, opis_en: str, pobrano: int = 0, razem: int = 0, **extra) -> None:
        if postep is not None:
            proc = min(100, int(pobrano * 100 / razem)) if razem > 0 else 0
            postep({"etap": etap, "opis": opis, "opis_en": opis_en, "pobrano": pobrano, "razem": razem,
                    "procent": proc, **extra})

    sprzet_eff = sprzet or wykryj_sprzet()
    if hf:
        plan = plan_hf(app, hf, sprzet_eff, kwantyzacja=kwantyzacja, u=u, pobierz_json=pobierz_json)
        m_wpis = plan["m_wpis"]
    else:
        plan = plan_instalacji(app, sprzet_eff, model_id=model_id, u=u)
        if not plan["mozliwy"]:
            raise BladInstalacjiLokalnej("za_slaby_sprzet", plan["powod"], plan["powod_en"])
        m_wpis = manifest.modele(app)[plan["model"]["id"]]

    narz_man = manifest.wczytaj(app)
    mod_man = manifest.modele(app)
    razem_b = int(plan["pobranie_bajty"])
    baza_b = 0

    zglos("silnik", "Pobieram silnik…", "Downloading engine…", 0, razem_b)
    pobrane_kat = u.cache / "pobrane"
    katalogi_narz: list[Path] = []
    for pak in plan["pakiety"]:
        nazwa_p = pak["nazwa"]
        wersja_p = pak["wersja"]
        plik_p = manifest.plik(narz_man, nazwa_p, plan["sprzet"]["platforma"])
        rozm_p = int(pak["rozmiar"])
        cb = (lambda mam, r, nm, b=baza_b: zglos("silnik", f"Pobieram silnik ({nm})…", f"Downloading engine ({nm})…",
                                                 b + mam, razem_b))
        try:
            kat = pobieracz.zainstaluj(nazwa_p, wersja_p, plik_p, u.program / "narzedzia", pobrane_kat,
                                       pasek=pasek, usun_archiwum=True, postep=cb)
        except pobieracz.BladPobierania as e:
            raise BladInstalacjiLokalnej("blad_pobierania", str(e), str(e)) from None
        katalogi_narz.append(kat)
        baza_b += rozm_p

    binarka = _znajdz_binarke_w(katalogi_narz[0])
    if binarka is None:
        raise BladInstalacjiLokalnej("brak_binarki", "W pobranym archiwum llama.cpp nie znalazłem llama-server.",
                                     "llama-server was not found in the downloaded llama.cpp archive.")
    # biblioteki cudart obok llama-server (Windows/Linux CUDA)
    for dodatkowy in katalogi_narz[1:]:
        _scal_katalog(dodatkowy, binarka.parent)

    log_plik = sciezka_logu_serwera(u)
    log_plik.parent.mkdir(parents=True, exist_ok=True)
    # w trybie automatycznym (bez --model i bez --hf) mamy w zapasie mniejsze modele z katalogu na wypadek OOM przy starcie;
    # przy --hf bez wymuszonej kwantyzacji mamy w zapasie mniejsze kwantyzacje z tego samego repozytorium
    kolejka_zapas = _mniejsze_modele(plan["model"]["id"]) if (uruchom_serwer and not hf and not model_id) else []
    kolejka_kwant_hf: list[str] = []
    if uruchom_serwer and hf and not kwantyzacja and not plan["hf"].get("wymuszona"):
        rozm_wyb = int(plan["wybrana_kwantyzacja"]["rozmiar"])
        mniejsze_k = [w for w in plan["hf"]["kwantyzacje"] if int(w["rozmiar"]) < rozm_wyb]
        mniejsze_k.sort(key=lambda w: int(w["rozmiar"]), reverse=True)
        kolejka_kwant_hf = [str(w["id"]) for w in mniejsze_k]

    def przygotuj_model(b_plan: dict[str, Any], b_wpis: dict[str, Any], b_baza: int, b_razem: int):
        b_mid = b_plan["model"]["id"]
        zglos("model", f"Pobieram model {b_plan['model']['nazwa']}…",
              f"Downloading model {b_plan['model']['nazwa']}…", b_baza, b_razem)
        cb_mod = (lambda mam, r, nm, b=b_baza, rz=b_razem, mn=b_plan["model"]["nazwa"]:
                  zglos("model", f"Pobieram model {mn}…", f"Downloading model {mn}…", b + mam, rz))
        try:
            modele.zainstaluj(b_mid, b_wpis, u.jarvo_dane / "models", log=lambda _s: None, pasek=pasek, postep=cb_mod)
        except modele.BladModelu as e:
            raise BladInstalacjiLokalnej("blad_pobierania", str(e), str(e)) from None
        kat_modelu = modele.katalog(u.jarvo_dane / "models", b_wpis)
        sciezka_modelu = kat_modelu / b_plan["model"]["glowny_plik"]
        if not sciezka_modelu.is_file():
            raise BladInstalacjiLokalnej("brak_pliku_modelu", f"Brak pliku modelu {sciezka_modelu.name}.",
                                         f"Missing model file {sciezka_modelu.name}.")
        mmproj_rel = b_plan["model"].get("mmproj_plik") or ""
        sciezka_mmproj = (kat_modelu / mmproj_rel) if mmproj_rel else None
        if sciezka_mmproj is not None and not sciezka_mmproj.is_file():
            raise BladInstalacjiLokalnej("brak_pliku_modelu", f"Brak pliku wizji {sciezka_mmproj.name}.",
                                         f"Missing vision file {sciezka_mmproj.name}.")
        rozm_modelu = sum(int(x["rozmiar"]) for x in b_plan["pliki_modelu"]) or sciezka_modelu.stat().st_size
        baza = bez_flag_okna(list(b_plan["parametry"]))
        if okno_z_argv(b_plan["parametry"]) >= KONTEKST_MIN:  # okno strojone ręcznie (Qwen4): jedno ustawienie
            kandydaci = [{"kontekst": okno_z_argv(b_plan["parametry"]), "kv": "", "miesci_sie": True, "flagi": []}]
            baza = list(b_plan["parametry"])
        else:
            meta_gguf = metadane_gguf(sciezka_modelu) or dict((KATALOG_MODELI.get(b_mid) or {}).get("meta") or {})
            kandydaci = kandydaci_okna(meta_gguf, rozm_modelu, sprzet_eff, ub=ub_z_argv(baza))
        return b_mid, sciezka_modelu, sciezka_mmproj, rozm_modelu, baza, kandydaci

    mid, sciezka_modelu, sciezka_mmproj, rozm_modelu, baza, kandydaci = przygotuj_model(plan, m_wpis, baza_b, razem_b)
    stan_u: dict[str, Any] = {
        "wlaczony": False, "wersja": WERSJA_LLAMA, "backend": plan["backend"],
        "binarka": str(binarka), "katalog": str(binarka.parent), "log_plik": str(log_plik),
        "argv": polecenie_serwera(binarka, sciezka_modelu, [*baza, *kandydaci[0]["flagi"]], alias=mid,
                                  mmproj=sciezka_mmproj, log_plik=log_plik),
        "host": HOST, "port": PORT, "adres": ADRES,
        "model_id": mid, "nazwa": plan["model"]["nazwa"], "kontekst": kandydaci[0]["kontekst"],
    }
    if hf:
        stan_u["hf"] = plan["model"].get("repo_id", "")
        stan_u["kwantyzacja"] = plan["model"].get("kwantyzacja", "")

    lista: dict[str, dict] = {}
    usluga_opis = "zapisana"
    if not uruchom_serwer:
        zapisz_stan_uslugi(u, {**stan_u, "wlaczony": True, "nadzor": "nadzorca"})
    else:
        zatrzymaj_poprzedni_serwer(u)
        while True:
            zglos("uruchamianie", f"Uruchamiam {plan['model']['nazwa']} na porcie {PORT}…",
                  f"Starting {plan['model']['nazwa']} on port {PORT}…", razem_b, razem_b)
            limit = limit_startu_s(rozm_modelu)
            try:
                proc, argv, ustawienie, lista = uruchom_z_doborem_okna(
                    u, binarka, sciezka_modelu, baza, kandydaci, alias=mid, mmproj=sciezka_mmproj, limit_s=limit,
                )
                break
            except BladInstalacjiLokalnej as e:
                if e.kod != "za_malo_pamieci":
                    raise
                if kolejka_kwant_hf:
                    lzejsza_k = kolejka_kwant_hf.pop(0)
                    plan = plan_hf(app, hf, sprzet_eff, kwantyzacja=lzejsza_k, u=u, pobierz_json=pobierz_json)
                    m_wpis = plan["m_wpis"]
                    razem_m = sum(int(x["rozmiar"]) for x in plan["pliki_modelu"])
                    razem_b = baza_b + razem_m
                    mid, sciezka_modelu, sciezka_mmproj, rozm_modelu, baza, kandydaci = przygotuj_model(
                        plan, m_wpis, baza_b, razem_b,
                    )
                    stan_u.update({"model_id": mid, "nazwa": plan["model"]["nazwa"],
                                   "kwantyzacja": plan["model"].get("kwantyzacja", "")})
                    continue
                if not kolejka_zapas:
                    raise
                mniejszy = kolejka_zapas.pop(0)
                if mniejszy not in mod_man:
                    raise
                plan = plan_instalacji(app, sprzet_eff, model_id=mniejszy, u=u)
                m_wpis = mod_man[mniejszy]
                razem_m = sum(int(x["rozmiar"]) for x in plan["pliki_modelu"])
                razem_b = baza_b + razem_m
                mid, sciezka_modelu, sciezka_mmproj, rozm_modelu, baza, kandydaci = przygotuj_model(
                    plan, m_wpis, baza_b, razem_b,
                )
                stan_u.update({"model_id": mid, "nazwa": plan["model"]["nazwa"]})
        stan_u.update({"argv": argv, "kontekst": ustawienie["kontekst"], "wlaczony": True, "nadzor": "nadzorca"})
        usluga_opis = "nadzorca"
        # serwer z próby zostaje, gdy nikt nie przejmie nadzoru; systemd i działający nadzorca startują własny
        przejmie_systemd = sys.platform == "linux" and bool(shutil.which("systemctl"))
        przejmie_nadzorca = not przejmie_systemd and _nadzorca_pilnuje_llamy(u)
        if przejmie_systemd or przejmie_nadzorca:
            _zakoncz_proces(proc)
            logi_od_przej = migawka_logow_serwera(u, log_plik)
            if przejmie_systemd:
                ok_sd, opis_sd = _uruchom_systemd(u, argv, binarka.parent, plan["model"]["nazwa"])
                if ok_sd:
                    stan_u["nadzor"], usluga_opis = "systemd", opis_sd
                    zapisz_stan_uslugi(u, stan_u)
                    lista = _czekaj_na_serwer(ADRES, None, limit_s=limit)
                    sprawdz_odpowiedz_serwera(ADRES, next(iter(lista), mid), logi_od=logi_od_przej)
                else:                                        # bez szyny użytkownika: serwer w tle, nadzorca po restarcie
                    zapisz_stan_uslugi(u, stan_u)
                    proc = _uruchom_proces_w_tle(u, argv, binarka.parent)
                    lista = _czekaj_na_serwer(ADRES, proc, limit_s=limit)
                    sprawdz_odpowiedz_serwera(ADRES, next(iter(lista), mid), proc=proc, logi_od=logi_od_przej)
            else:
                zapisz_stan_uslugi(u, stan_u)               # bramka usługi `llama`: nadzorca startuje ją w sekundę
                lista = _czekaj_na_serwer(ADRES, None, limit_s=limit)
                sprawdz_odpowiedz_serwera(ADRES, next(iter(lista), mid), logi_od=logi_od_przej)
        else:
            zapisz_stan_uslugi(u, stan_u)
    argv = stan_u["argv"]

    zglos("podpinanie", "Podpinam model do Jarva…", "Connecting the model to Jarvo…", razem_b, razem_b)
    # okno wpisane wprost w konfiguracji dostawcy: Jarvo nie zgaduje go ze starej pamięci podręcznej
    lista = {m: {"context_length": int(stan_u["kontekst"])} for m in (lista or {mid: {}})}
    wynik_wlacz = local_ai.wlacz(u, ADRES, nazwa=plan["model"]["nazwa"], lista=lista, domyslny=domyslny)
    zglos("gotowe", f"Gotowe: {plan['model']['nazwa']} działa.", f"Ready: {plan['model']['nazwa']} is running.",
          razem_b, razem_b)
    rozm_mod = sum(int(p["rozmiar"]) for p in plan["pliki_modelu"])
    rm_pl, rm_en = _format_rozmiar(rozm_mod or razem_b)
    return {
        "ok": True, "adres": ADRES, "model": plan["model"]["nazwa"], "model_id": mid,
        "nazwa_pelna": plan["model"].get("nazwa_pelna") or plan["model"]["nazwa"],
        "kwantyzacja": plan["model"].get("kwantyzacja", ""),
        "rozmiar": rozm_mod or razem_b, "rozmiar_tekst": rm_pl, "rozmiar_tekst_en": rm_en,
        "kontekst": int(stan_u["kontekst"]),
        "modele": list(lista), "usluga": usluga_opis, "restart": wynik_wlacz.get("restart"),
        "domyslny": domyslny, "argv": argv,
    }


def _nadzorca_pilnuje_llamy(u: Uklad) -> bool:
    """Czy działa nadzorca Jarva z usługą `llama` (wtedy serwer startuje i podnosi on, nie instalator)."""
    from . import nadzorca
    stan = nadzorca.stan_z_pliku(u)
    return bool(stan.get("dziala")) and nadzorca.LLAMA in (stan.get("uslugi") or {})


def pod_nadzorca(u: Uklad) -> bool:
    """Bramka usługi `llama` nadzorcy: serwer jest włączony, ma polecenie i binarkę, a nie pilnuje go systemd."""
    d = wczytaj_stan_uslugi(u)
    argv = d.get("argv")
    if not d.get("wlaczony") or not isinstance(argv, list) or not argv or not Path(str(d.get("binarka") or "")).is_file():
        return False
    if d.get("nadzor"):
        return d["nadzor"] != "systemd"
    jednostka = Path(os.environ.get("XDG_CONFIG_HOME") or (Path.home() / ".config")) / "systemd" / "user"
    return not (sys.platform == "linux" and (jednostka / _nazwa_jednostki_systemd(u)).is_file())


def _rozmiar_modelu_z_argv(argv: list[str]) -> tuple[Path | None, int]:
    if "-m" not in argv:
        return None, 0
    idx = argv.index("-m")
    if idx + 1 >= len(argv):
        return None, 0
    model = Path(argv[idx + 1])
    try:
        rozmiar = sum(f.stat().st_size for f in model.parent.glob("*.gguf") if "mmproj" not in f.name.lower())
        if rozmiar <= 0 and model.is_file():
            rozmiar = model.stat().st_size
    except OSError:
        rozmiar = 0
    return model, rozmiar


def nastepny_lzejszy_kandydat(
    argv: list[str],
    sprzet: Sprzet | None = None,
    *,
    meta: dict[str, Any] | None = None,
    rozmiar_bajty: int | None = None,
) -> dict[str, Any] | None:
    """Kolejne, lżejsze ustawienie okna/KV dla podanego `argv` (nigdy poniżej KONTEKST_MIN); None, gdy nie ma już
    lżejszego kandydata."""
    sprzet_eff = sprzet or wykryj_sprzet()
    model, rozm_z_dysku = _rozmiar_modelu_z_argv(argv)
    rozmiar = int(rozmiar_bajty) if rozmiar_bajty is not None else rozm_z_dysku
    meta_eff = dict(meta) if meta is not None else (metadane_gguf(model) if model is not None else {})
    ub = ub_z_argv(argv)
    kandydaci = kandydaci_okna(meta_eff, rozmiar, sprzet_eff, ub=ub)

    akt_okno = okno_z_argv(argv) or KONTEKST_MIN
    akt_kv = kv_z_argv(argv)
    akt_nkvo = "-nkvo" in argv
    akt_ranga = _RANGA_KV.get(akt_kv, 2)
    rozm_gib = rozmiar / (1024 ** 3)
    akt_zapas = zapas_obliczen_apple(akt_okno, ub) if sprzet_eff.gpu_typ == "apple" else 0.0
    akt_pam = (0.0 if akt_nkvo else pamiec_kv_gib(meta_eff, akt_okno, _UDZIAL_KV.get(akt_kv, 1.0), rozm_gib)) + akt_zapas

    def _lzejszy(k: dict[str, Any]) -> bool:
        k_nkvo = "-nkvo" in k["flagi"]
        k_okno = int(k["kontekst"])
        k_kv = str(k.get("kv") or "f16")
        if (k_okno, k_kv, k_nkvo) == (akt_okno, akt_kv, akt_nkvo):
            return False
        if not akt_nkvo and k_nkvo:
            return True
        if akt_nkvo and not k_nkvo:
            return False
        k_zapas = zapas_obliczen_apple(k_okno, ub) if sprzet_eff.gpu_typ == "apple" else 0.0
        k_pam = (0.0 if k_nkvo else pamiec_kv_gib(meta_eff, k_okno, _UDZIAL_KV.get(k_kv, 1.0), rozm_gib)) + k_zapas
        if k_pam < akt_pam - 0.01:
            return True
        return k_okno <= akt_okno and _RANGA_KV.get(k_kv, 2) < akt_ranga

    # najpierw kandydaci mieszczący się w budżecie, a gdyby bieżące ustawienie było już ponad budżetem: pełna siatka
    for k in kandydaci:
        if _lzejszy(k):
            return k

    sufit = max(meta_eff.get("okno_treningu") or KONTEKST_MIN, akt_okno, KONTEKST_MIN)
    okna = sorted({min(o, sufit) for o in OKNA if min(o, sufit) <= akt_okno}, reverse=True)
    for okno in okna:
        for kv, udzial in _TYPY_KV:
            szersze = (["--override-kv", f"{meta_eff['architektura']}.context_length=int:{okno}"]
                       if meta_eff.get("architektura") and 0 < (meta_eff.get("okno_treningu") or 0) < okno else [])
            k = {
                "kontekst": okno, "kv": kv,
                "pamiec_gib": round(pamiec_kv_gib(meta_eff, okno, udzial, rozm_gib), 2),
                "zapas_gib": round(zapas_obliczen_apple(okno, ub), 2) if sprzet_eff.gpu_typ == "apple" else 0.0,
                "miesci_sie": False,
                "flagi": ["-c", str(okno), *(["-ctk", kv, "-ctv", kv] if kv != "f16" else []), *szersze],
            }
            if _lzejszy(k):
                return k
    return None


def obniz_kandydata_w_stanie(
    u: Uklad,
    *,
    powod: str = "",
    wymus: bool = False,
    sprzet: Sprzet | None = None,
    teraz: float | None = None,
    cooldown_s: float = COOLDOWN_SAMONAPRAWY_S,
) -> dict[str, Any] | None:
    """Obniża ustawienie okna/KV w `<stan>/llama-server.json` do następnego, lżejszego kandydata (z blokadą pętli:
    najwyżej raz na `cooldown_s`, domyślnie 10 min, chyba że `wymus=True`). Zwraca nowe dane albo None."""
    d = wczytaj_stan_uslugi(u)
    argv = [str(x) for x in d.get("argv") or []]
    if not argv:
        return None
    now = float(time.time() if teraz is None else teraz)
    ost = float(d.get("ostatnia_samonaprawa_ts") or 0.0)
    if not wymus and ost > 0.0 and (now - ost) < cooldown_s:
        return None
    k = nastepny_lzejszy_kandydat(argv, sprzet=sprzet)
    if k is None:
        return None
    log_plik = Path(str(d.get("log_plik") or sciezka_logu_serwera(u)))
    log_plik.parent.mkdir(parents=True, exist_ok=True)
    nowe_argv = [*bez_flag_okna(argv), *k["flagi"]]
    if "--metrics" not in nowe_argv:
        nowe_argv.append("--metrics")
    if "-fit" not in nowe_argv and "--fit" not in nowe_argv:
        nowe_argv += ["-fit", "off"]
    if "--log-file" not in nowe_argv:
        nowe_argv += ["--log-file", str(log_plik)]
    nowy_stan = {
        **d,
        "argv": nowe_argv,
        "kontekst": int(k["kontekst"]),
        "kv": k["kv"],
        "log_plik": str(log_plik),
        "ostatnia_samonaprawa_ts": now,
        "ostatnia_samonaprawa_powod": str(powod or "")[:200],
    }
    zapisz_stan_uslugi(u, nowy_stan)
    if d.get("model_id"):
        ust = local_ai.ustawienie(u)
        if ust.get("wlaczony"):
            try:
                local_ai._zapisz(u, ust, {str(d["model_id"]): {"context_length": int(k["kontekst"])}})
            except Exception:
                pass
    return {"argv": nowe_argv, "kontekst": int(k["kontekst"]), "kv": k["kv"], "kandydat": k, "stan": nowy_stan}


def samonapraw_serwer(
    u: Uklad,
    *,
    powod: str = "",
    sprzet: Sprzet | None = None,
    teraz: float | None = None,
    cooldown_s: float = COOLDOWN_SAMONAPRAWY_S,
) -> dict[str, Any] | None:
    """Samonaprawa działającego serwera po `Compute error` / `backend is in error state`: obniża kandydata w
    `<stan>/llama-server.json` (najwyżej raz na 10 min) i zleca jeden restart przez systemd, nadzorcę albo proces."""
    zmiana = obniz_kandydata_w_stanie(u, powod=powod, sprzet=sprzet, teraz=teraz, cooldown_s=cooldown_s)
    if zmiana is None:
        return None
    stan = zmiana["stan"]
    argv = zmiana["argv"]
    binarka = Path(str(stan.get("binarka") or (argv[0] if argv else "")))
    katalog = Path(str(stan.get("katalog") or binarka.parent))
    nazwa = str(stan.get("nazwa") or stan.get("model_id") or "model lokalny")
    if stan.get("nadzor") == "systemd" and sys.platform == "linux" and shutil.which("systemctl"):
        ok_sd, _opis = _uruchom_systemd(u, argv, katalog, nazwa)
        if ok_sd:
            return {**zmiana, "usluga": "systemd"}
    if _nadzorca_pilnuje_llamy(u):
        try:
            from . import nadzorca
            nadzorca.polacz(u).restart(nadzorca.LLAMA)
            return {**zmiana, "usluga": "nadzorca"}
        except Exception:
            pass
    try:
        zatrzymaj_poprzedni_serwer(u)
        zapisz_stan_uslugi(u, {**stan, "wlaczony": True})
        _uruchom_proces_w_tle(u, argv, katalog)
    except Exception:
        pass
    return {**zmiana, "usluga": "proces"}


def przygotuj_usluge(u: Uklad) -> dict[str, Any]:
    """Polecenie usługi `llama` tuż przed startem przez nadzorcę: {argv, katalog} z `<stan>/llama-server.json`.
    Instalacja z oknem poniżej KONTEKST_MIN dostaje tu okno dobrane do pamięci (z nim Jarvo przyjmuje model), wpis
    okna w konfiguracji dostawcy, a jej stary serwer zwalnia port."""
    d = wczytaj_stan_uslugi(u)
    argv = [str(x) for x in d.get("argv") or []]
    if 0 < okno_z_argv(argv) < KONTEKST_MIN and "-m" in argv:
        model, rozmiar = _rozmiar_modelu_z_argv(argv)
        meta = metadane_gguf(model) if model is not None else {}
        k = kandydaci_okna(meta, rozmiar, wykryj_sprzet(), ub=ub_z_argv(argv))[0]
        argv = [*bez_flag_okna(argv), *k["flagi"]]
        if "--metrics" not in argv:
            argv.append("--metrics")
        if "-fit" not in argv and "--fit" not in argv:
            argv += ["-fit", "off"]
        log_plik = sciezka_logu_serwera(u)
        log_plik.parent.mkdir(parents=True, exist_ok=True)
        if "--log-file" not in argv:
            argv += ["--log-file", str(log_plik)]
        d = {**d, "argv": argv, "kontekst": k["kontekst"], "log_plik": str(log_plik), "nadzor": "nadzorca"}
        zapisz_stan_uslugi(u, {**d, "wlaczony": False})
        zatrzymaj_poprzedni_serwer(u)
        zapisz_stan_uslugi(u, d)
        if d.get("model_id"):
            ust = local_ai.ustawienie(u)
            if ust.get("wlaczony"):
                local_ai._zapisz(u, ust, {str(d["model_id"]): {"context_length": int(k["kontekst"])}})
    return {"argv": argv, "katalog": str(d.get("katalog") or (Path(argv[0]).parent if argv else ""))}


def uruchom_zainstalowany(u: Uklad, *, limit_s: float = 90.0,
                          limit_proby_s: float = LIMIT_PROBY_ODPOWIEDZI_S) -> dict[str, Any]:
    """Uruchamia zapisany w `<stan>/llama-server.json` lokalny serwer modelu (albo restartuje z lżejszym oknem, gdy
    działający serwer nie przechodzi próbnej odpowiedzi `POST /v1/chat/completions` / ma błąd pamięci w logu)."""
    d = wczytaj_stan_uslugi(u)
    argv = [str(x) for x in d.get("argv") or []]
    binarka = Path(str(d.get("binarka") or (argv[0] if argv else "")))
    if not argv or not binarka.is_file():
        raise BladInstalacjiLokalnej(
            "brak_instalacji",
            "Na tym komputerze nie ma jeszcze zainstalowanego modelu lokalnego.",
            "No local model is installed on this computer yet.",
        )
    adres = str(d.get("adres") or ADRES)
    nazwa = str(d.get("nazwa") or d.get("model_id") or "model lokalny")
    log_plik = Path(str(d.get("log_plik") or sciezka_logu_serwera(u)))
    log_plik.parent.mkdir(parents=True, exist_ok=True)

    # jeśli serwer już odpowiada na /v1/models, sprawdź prawdziwą odpowiedzią, czy backend liczy
    juz = local_ai.modele(adres, czas=1.5)
    if juz:
        try:
            sprawdz_odpowiedz_serwera(adres, next(iter(juz)), timeout=limit_proby_s)
            return {"ok": True, "juz_dzialal": True, "adres": adres,
                    "model": d.get("nazwa") or d.get("model_id") or next(iter(juz))}
        except BladInstalacjiLokalnej as e:
            if e.kod != "za_malo_pamieci":
                raise
            zatrzymaj_poprzedni_serwer(u)
            obniz_kandydata_w_stanie(u, powod=e.komunikat, wymus=True)
            d = wczytaj_stan_uslugi(u)
            argv = [str(x) for x in d.get("argv") or []]

    for _proba in range(10):
        if "--log-file" not in argv:
            argv = [*argv, "--log-file", str(log_plik)]
        katalog = Path(str(d.get("katalog") or binarka.parent))
        stan_u = {**d, "argv": argv, "log_plik": str(log_plik), "wlaczony": True}
        logi_od = migawka_logow_serwera(u, log_plik)
        proc: subprocess.Popen | None = None
        usluga_opis = "proces"
        try:
            if d.get("nadzor") == "systemd" and sys.platform == "linux" and shutil.which("systemctl"):
                ok_sd, opis = _uruchom_systemd(u, argv, katalog, nazwa)
                if ok_sd:
                    usluga_opis = opis
                    zapisz_stan_uslugi(u, stan_u)
                    lista = _czekaj_na_serwer(adres, None, limit_s=limit_s)
                    sprawdz_odpowiedz_serwera(adres, next(iter(lista), nazwa), timeout=limit_proby_s, logi_od=logi_od)
                    return {"ok": True, "juz_dzialal": False, "adres": adres, "model": nazwa, "usluga": usluga_opis}
            if _nadzorca_pilnuje_llamy(u):
                usluga_opis = "nadzorca"
                stan_u["nadzor"] = "nadzorca"
                zapisz_stan_uslugi(u, stan_u)
                lista = _czekaj_na_serwer(adres, None, limit_s=limit_s)
                sprawdz_odpowiedz_serwera(adres, next(iter(lista), nazwa), timeout=limit_proby_s, logi_od=logi_od)
                return {"ok": True, "juz_dzialal": False, "adres": adres, "model": nazwa, "usluga": usluga_opis}
            zapisz_stan_uslugi(u, stan_u)
            proc = _uruchom_proces_w_tle(u, argv, katalog)
            lista = _czekaj_na_serwer(adres, proc, limit_s=limit_s)
            sprawdz_odpowiedz_serwera(adres, next(iter(lista), nazwa), timeout=limit_proby_s, proc=proc, logi_od=logi_od)
            return {"ok": True, "juz_dzialal": False, "adres": adres, "model": nazwa, "usluga": usluga_opis}
        except BladInstalacjiLokalnej as e:
            _zakoncz_proces(proc)
            if usluga_opis != "proces":
                try:
                    zatrzymaj_poprzedni_serwer(u)
                except BladInstalacjiLokalnej:
                    pass
            if e.kod not in ("za_malo_pamieci", "serwer_padl"):
                raise
            lzejszy = obniz_kandydata_w_stanie(u, powod=e.komunikat, wymus=True)
            if lzejszy is None:
                raise BladInstalacjiLokalnej(
                    "za_malo_pamieci",
                    "Model nie przeszedł próby odpowiedzi nawet z najmniejszym oknem. Wybierz mniejszy model albo "
                    "mniejszą kwantyzację w Ustawienia › Model.",
                    "The model failed the response check even with the smallest context window. Pick a smaller model "
                    "or quantization in Settings › Model.",
                ) from None
            d = lzejszy["stan"]
            argv = lzejszy["argv"]
    raise _blad_za_malo_pamieci()


def usluga_nadzorcy_gotowa(
    adres: str = ADRES,
    *,
    logi_od: dict[Path, int] | None = None,
    sprawdz_odpowiedz: bool = True,
    timeout_proby: float = LIMIT_PROBY_ODPOWIEDZI_S,
) -> tuple[bool, str]:
    """Sprawdza gotowość usługi `llama` nadzorcy: `(gotowa, blad_pamieci)`.
    Gdy `sprawdz_odpowiedz=True` (pierwsze sprawdzenie po starcie), wysyła `POST /v1/chat/completions` (`max_tokens: 1`,
    „ok”) i czyta dzienniki od startu; potem wystarcza `/v1/models` i skan logów."""
    blad_log = blad_pamieci_w_logach(logi_od)
    if blad_log:
        return False, blad_log
    lista = local_ai.modele(adres, czas=1.5)
    if not lista:
        return False, ""
    if not sprawdz_odpowiedz:
        return True, ""
    try:
        sprawdz_odpowiedz_serwera(adres, next(iter(lista)), timeout=timeout_proby, logi_od=logi_od)
        return True, ""
    except BladInstalacjiLokalnej as e:
        if e.kod == "za_malo_pamieci":
            return False, e.komunikat
        return False, ""
