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
import http.client
import json
import math
import os
import platform
import re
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

from . import angielski, local_ai, manifest, modele, pobieracz, przenosne, sciezki, srodowisko, venvy
from .autostart import _slowo_systemd
from .mlx_serwer import KROK_PREFILLU as KROK_PREFILLU_MLX
from .sciezki import Uklad

PORT = 8080
PORT_MLX = 8091
HOST = "127.0.0.1"
ADRES = f"http://{HOST}:{PORT}/v1"
PLIK_USLUGI = "llama-server.json"
WERSJA_LLAMA = "b13077"
VENV_MLX = "mlx-lm"
WERSJA_MLX_LM = "0.32.2"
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
    vram_wolne_gb: float = 0.0   # NVIDIA: VRAM bez pamięci zajętej przez inne programy (pulpit, przeglądarki); 0 = nie znamy

    def slownik(self) -> dict[str, Any]:
        out: dict[str, Any] = {
            "system": self.system, "arch": self.arch, "platforma": self.platforma,
            "ram_gb": round(self.ram_gb, 1), "gpu_typ": self.gpu_typ,
            "gpu_nazwa": self.gpu_nazwa, "vram_gb": round(self.vram_gb, 1),
            "sterownik": self.sterownik,
        }
        if self.wired_limit_mb > 0:
            out["wired_limit_mb"] = int(self.wired_limit_mb)
        if self.vram_wolne_gb > 0:
            out["vram_wolne_gb"] = round(self.vram_wolne_gb, 1)
        return out


# 11.12 GTX 1650 4 GB u kolegi: pulpit Windows i przeglądarki trzymały 0,8 GB VRAM, a dobór liczył pełne 4 GB, więc model
# „mieszczący się” na karcie nie wchodził (95 MiB wolnego) i serwer liczył większość warstw na procesorze (5 t/s).
# Pamięć zajętą przez inne programy odejmujemy całą; pamięć naszego llama-server (lista procesów karty) nie jest zajęta,
# bo nowy dobór go zastępuje. Gdy karta nie podaje pamięci procesów (Windows WDDM: [N/A]), a nasz serwer na niej działa,
# odejmujemy najwyżej ZAJETE_MAKS_GB jak wcześniej (12.12 audyt: 3 GB innych programów dawało przeszacowanie o 1,5 GB).
ZAJETE_MAKS_GB = 1.5


def _pamiec_naszego_serwera(wykonaj: Callable[[list[str]], tuple[int, str]]) -> dict[str, float | None] | None:
    """{uuid karty: GB pamięci procesów llama-server na niej (None: proces jest, a karta nie podaje jego pamięci)}
    z `nvidia-smi --query-compute-apps`; pusty słownik, gdy nasz serwer nie liczy na żadnej karcie, None, gdy
    nvidia-smi nie umie podać listy procesów (wtedy nie wiadomo, czyja jest zajęta pamięć)."""
    kod, wyj = wykonaj(["nvidia-smi", "--query-compute-apps=gpu_uuid,process_name,used_memory",
                        "--format=csv,noheader,nounits"])
    if kod != 0:
        return None
    out: dict[str, float | None] = {}
    for linia in wyj.splitlines():
        uuid, _, reszta = linia.partition(",")          # nazwa procesu (ścieżka) może mieć przecinek: pierwsze
        nazwa, _, pamiec = reszta.rpartition(",")         # pole to karta, ostatnie to pamięć
        cz = [uuid.strip(), nazwa.strip(), pamiec.strip()]
        if not all(cz) or not cz[1].replace("\\", "/").rsplit("/", 1)[-1].lower().startswith("llama-server"):
            continue
        try:
            mb = float(cz[2])
        except ValueError:
            mb = float("nan")
        gb = mb / 1024.0 if math.isfinite(mb) and mb >= 0 else None
        stare = out.get(cz[0], 0.0)
        out[cz[0]] = None if gb is None or stare is None else stare + gb
    return out


# zmierzona wolna pamięć nigdy nie schodzi do 0 (0 w `Sprzet.vram_wolne_gb` znaczy „nie znamy”, a wtedy dobór brał
# całą kartę: 12.12 przegląd, karta zajęta w całości przez grę dostawała model na pusty VRAM)
WOLNE_ZMIERZONE_MIN_GB = 0.01


def vram_dla_modelu(sprzet: Sprzet) -> float:
    """VRAM do doboru kwantyzacji, warstw i okna: wolna pamięć karty, gdy ją znamy, inaczej cała."""
    return min(sprzet.vram_gb, sprzet.vram_wolne_gb) if sprzet.vram_wolne_gb > 0 else sprzet.vram_gb


# Jarvo (Hermes) odrzuca model z oknem poniżej 64 000 tokenów (agent/agent_init.py MINIMUM_CONTEXT_LENGTH), więc
# każdy model startuje z oknem co najmniej KONTEKST_MIN, a gdy pamięć pozwala, z większym (kandydaci_okna).
KONTEKST_MIN = 65536
LIMIT_STOPU_SERWERA = 20.0     # s: llama-server zwalnia pamięć przy zatrzymaniu
LIMIT_PROBY_ODPOWIEDZI_S = 60.0  # s: próbne `POST /v1/chat/completions` (max_tokens=1, „ok”), bezpieczne dla CPU
COOLDOWN_SAMONAPRAWY_S = 600.0   # s: samonaprawa serwera najwyżej raz na 10 min
OKNA = (262144, 131072, KONTEKST_MIN)
# typ pamięci KV -> udział rozmiaru f16; domyślnie q4_0 (z `-fa on` działa na każdym backendzie: Metal, CUDA,
# Vulkan i CPU), a q8_0 i f16 tylko jako rezerwa, gdy q4_0 nie wchodzi w grę (wymiar głowy niepodzielny przez 32,
# wyłączony `-fa` albo brak wsparcia backendu).
_TYPY_KV = (("q4_0", 4.5 / 16), ("q8_0", 8.5 / 16), ("f16", 1.0))
_RANGA_KV = {"f16": 2, "q8_0": 1, "q4_0": 0}
_UDZIAL_KV = dict(_TYPY_KV)
_FLAGI_OKNA = {"-c": 1, "-ctk": 1, "-ctv": 1, "-nkvo": 0, "--override-kv": 1, "--no-repack": 0}
# błędy braku pamięci / zepsutego backendu w logu `llama-server` (Metal/CUDA/Vulkan/CPU) i w odpowiedzi HTTP
_BLAD_PAMIECI_LOG_RE = re.compile(
    r"insufficient memory|kiogpucommandbuffercallbackerroroutofmemory|command buffer[^\n]*failed|"
    r"backend is in error state|compute error|failed to allocate|out of memory|"
    r"outofdevicememory|device memory allocation[^\n]*failed|"
    r"mlx_lm\.server generation thread died|metal[^\n]*memory|memory limit",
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
        "min_ram_gb": 30.0,
    },
    "qwen3-8b": {
        "nazwa": "Qwen3 8B",
        "nazwa_pelna": "Qwen3 8B (Q4_K_M)",
        "glowny_plik": "Qwen3-8B-Q4_K_M.gguf",
        "kontekst": KONTEKST_MIN,
        "min_ram_gb": 12.0,
        "rozmiar": 5027783488,
        "meta": {"architektura": "qwen3", "warstwy": 36, "wymiar": 4096, "glowy": 32, "glowy_kv": 8,
                 "wymiar_klucza": 128, "wymiar_wartosci": 128, "okno_treningu": 40960},
    },
    "qwen3-4b": {
        "nazwa": "Qwen3 4B",
        "nazwa_pelna": "Qwen3 4B (Q4_K_M)",
        "glowny_plik": "Qwen3-4B-Q4_K_M.gguf",
        "kontekst": KONTEKST_MIN,
        "min_ram_gb": 7.8,
        "rozmiar": 2497280256,
        "meta": {"architektura": "qwen3", "warstwy": 36, "wymiar": 2560, "glowy": 32, "glowy_kv": 8,
                 "wymiar_klucza": 128, "wymiar_wartosci": 128, "okno_treningu": 40960},
    },
    "qwen3-1-7b": {
        "nazwa": "Qwen3 1.7B",
        "nazwa_pelna": "Qwen3 1.7B (Q4_K_M)",
        "glowny_plik": "Qwen3-1.7B-Q4_K_M.gguf",
        "kontekst": KONTEKST_MIN,
        "min_ram_gb": 5.5,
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


def _wykryj_nvidia(wykonaj: Callable[[list[str]], tuple[int, str]]) -> tuple[str, float, str, float] | None:
    """(nazwa, vram_gb, sterownik, vram_wolne_gb) z `nvidia-smi` albo None; wolne 0, gdy karta nie podała zajętej."""
    kod, wyj = wykonaj(["nvidia-smi", "--query-gpu=name,memory.total,driver_version,memory.used,uuid",
                        "--format=csv,noheader,nounits"])
    if kod != 0 or not wyj:
        return None
    nasze = _pamiec_naszego_serwera(wykonaj)
    najlepsza: tuple[str, float, str, float] | None = None
    for linia in wyj.splitlines():
        cz = [x.strip() for x in linia.split(",")]
        if len(cz) < 2:
            continue
        try:
            vram_gb = float(cz[1]) / 1024.0
        except ValueError:
            continue
        if not math.isfinite(vram_gb) or vram_gb <= 0:
            continue
        ster = cz[2] if len(cz) >= 3 else ""
        wolne = 0.0
        if len(cz) >= 4:
            try:
                zajete_mb = float(cz[3])
                if math.isfinite(zajete_mb) and zajete_mb >= 0:
                    zajete = zajete_mb / 1024.0
                    uuid = cz[4] if len(cz) >= 5 else ""
                    if nasze is None:
                        nasz = None
                    elif uuid:
                        nasz = nasze.get(uuid, 0.0)
                    else:                            # sterownik bez uuid: nasz serwer przypisany, gdy jest jeden
                        nasz = next(iter(nasze.values())) if len(nasze) == 1 else 0.0
                    obce = min(zajete, ZAJETE_MAKS_GB) if nasz is None else max(zajete - nasz, 0.0)
                    wolne = max(vram_gb - obce, WOLNE_ZMIERZONE_MIN_GB)   # 0 znaczy „nie znamy”
            except ValueError:
                pass
        if najlepsza is None or (vram_gb, wolne) > (najlepsza[1], najlepsza[3]):
            najlepsza = (cz[0], vram_gb, ster, wolne)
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
        return Sprzet(sys_s, arch_s, plat, ram, "nvidia", nv[0], nv[1], nv[2], vram_wolne_gb=nv[3])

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
    vram = vram_dla_modelu(sprzet)
    if model_id == "qwen4-35b-a3b":
        if sprzet.gpu_typ == "apple":
            return ["-ngl", "99", "-c", "131072", "-fa", "on", "-ctk", "q4_0", "-ctv", "q4_0",
                    "-b", "2048", "-ub", "1024", "-np", "1", "--jinja", "--cache-ram", "0",
                    "--temp", "1.0", "--top-p", "0.95", "--top-k", "20", "--min-p", "0.0"]
        # 12 GB VRAM (np. RTX 5070): --n-cpu-moe 20; 16 GB+: 10; 24 GB+: bez offloadu MoE na CPU
        moe = "20" if vram < 15.5 else ("10" if vram < 23.0 else "0")
        args = ["-ot", "per_layer_token_embd=CPU", "-ngl", "99"]
        if moe != "0":
            args += ["--n-cpu-moe", moe]
        args += ["-c", "262144", "-fa", "on", "-ctk", "q4_0", "-ctv", "q4_0",
                 "-b", "2048", "-ub", "1024", "-np", "1", "--jinja", "--cache-ram", "0",
                 "--temp", "1.0", "--top-p", "0.95", "--top-k", "20", "--min-p", "0.0"]
        return args
    if model_id == "qwen3-8b":
        if sprzet.gpu_typ == "apple":
            ngl = "99"
        elif sprzet.gpu_typ != "brak" and sprzet.vram_gb >= 1.0:
            rozm_gib = int(KATALOG_MODELI["qwen3-8b"]["rozmiar"]) / (1024 ** 3)
            if rozm_gib <= vram * 0.90:
                ngl = "99"
            else:
                warstwy = int((KATALOG_MODELI["qwen3-8b"].get("meta") or {}).get("warstwy") or 36)
                udzial = max(0.0, min(0.95, (vram * 0.75) / max(rozm_gib, 0.1)))
                ngl = "0" if udzial < 0.08 else str(max(1, round(udzial * warstwy)))
        else:
            ngl = "0"
        return ["-ngl", ngl, "-fa", "on", "-np", "1", "--jinja",
                "--temp", "0.6", "--top-p", "0.95", "--top-k", "20", "--min-p", "0.0"]
    # qwen3-4b i qwen3-1-7b (mała karta albo CPU)
    if sprzet.gpu_typ == "apple":
        ngl = "99"
    elif sprzet.gpu_typ != "brak" and sprzet.vram_gb >= 1.0:
        wpis = KATALOG_MODELI.get(model_id) or {}
        rozm_gib = int(wpis.get("rozmiar") or 0) / (1024 ** 3)
        if rozm_gib > 0 and rozm_gib <= vram * 0.90:
            ngl = "99"
        elif rozm_gib > 0 and vram >= 2.0:
            warstwy = int((wpis.get("meta") or {}).get("warstwy") or 36)
            udzial = max(0.0, min(0.95, (vram * 0.75) / max(rozm_gib, 0.1)))
            ngl = "0" if udzial < 0.08 else str(max(1, round(udzial * warstwy)))
        else:
            ngl = "0"
    else:
        ngl = "0"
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
        if vram_dla_modelu(sprzet) >= 5.5 and sprzet.ram_gb >= 11.0:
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
_HF_GIT_OID_RE = re.compile(r"^[0-9a-f]{40}$")
_MLX_KWANT_RE = re.compile(r"(?:^|[-_. /])(\d+bit|bf16|fp16|f16)(?:$|[-_. /])", re.I)
_HF_MLX_PLIKI_ROZSZ = (".safetensors", ".json", ".txt", ".jinja", ".model", ".tiktoken", ".spm")
_HF_MLX_POMIN_NAZWY = frozenset({
    "readme.md", "license", "license.txt", "license.md", "notice", ".gitattributes", ".gitignore",
})
_TYPY_KV_MLX = (("q4_0", 0.25, ("--kv-bits", "4")), ("q8_0", 0.5, ("--kv-bits", "8")), ("f16", 1.0, ()))
_FLAGI_OKNA_MLX = {"--kv-bits": 1, "--kv-group-size": 1, "--prefill-step-size": 1, "--prompt-cache-size": 1}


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
            nazwa_p = plik.rsplit("/", 1)[-1].lower()
            if not (nazwa_p.endswith((".gguf", ".safetensors")) or nazwa_p == "config.json"):
                raise BladInstalacjiLokalnej(
                    "zly_link_hf",
                    "Ten link wskazuje plik bez rozszerzenia .gguf ani .safetensors.",
                    "This link points to a file without the .gguf or .safetensors extension.",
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


def _pobierz_json_hf(url: str, spec: SpecHF, *, timeout: float = 15.0,
                     pobierz_json: Callable[[str], Any] | None = None) -> Any:
    """Pobiera JSON z huggingface.co przez HTTPS (bez przekierowań poza huggingface.co)."""
    if pobierz_json is not None:
        return pobierz_json(url)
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
        return json.loads(surowe.decode("utf-8"))
    except (UnicodeDecodeError, ValueError):
        raise BladInstalacjiLokalnej(
            "hf_blad_polaczenia",
            "Hugging Face zwrócił nieczytelne dane.",
            "Hugging Face returned unreadable data.",
        ) from None


def pobierz_drzewo_hf(spec: SpecHF, *, timeout: float = 15.0,
                      pobierz_json: Callable[[str], Any] | None = None) -> list[dict[str, Any]]:
    """Jedno zapytanie do API HF `tree/<rev>?recursive=1` po listę plików, rozmiarów i sum sha256 (lfs.oid)."""
    url = (f"https://{HF_HOST}/api/models/{urllib.parse.quote(spec.org, safe='')}/"
           f"{urllib.parse.quote(spec.repo, safe='')}/tree/{urllib.parse.quote(spec.rewizja, safe='')}?recursive=1")
    dane = _pobierz_json_hf(url, spec, timeout=timeout, pobierz_json=pobierz_json)
    if not isinstance(dane, list):
        raise BladInstalacjiLokalnej(
            "hf_blad_polaczenia",
            "Nieoczekiwana odpowiedź API Hugging Face.",
            "Unexpected Hugging Face API response.",
        )
    return [w for w in dane if isinstance(w, dict)]


def pobierz_config_hf(spec: SpecHF, *, sciezka: str = "config.json", timeout: float = 15.0,
                      pobierz_json: Callable[[str], Any] | None = None) -> dict[str, Any]:
    """Pobiera `config.json` repozytorium HF (do rozpoznania MLX i policzenia pamięci KV). Pusty dict przy błędzie."""
    url = _url_pliku_hf(spec, sciezka)
    try:
        dane = _pobierz_json_hf(url, spec, timeout=timeout, pobierz_json=pobierz_json)
    except (BladInstalacjiLokalnej, Exception):
        return {}
    return dane if isinstance(dane, dict) else {}


def pobierz_meta_repo_hf(spec: SpecHF, *, timeout: float = 15.0,
                         pobierz_json: Callable[[str], Any] | None = None) -> dict[str, Any]:
    """Pobiera metadane repo `/api/models/<org>/<repo>` (tagi `mlx`, `library_name`). Pusty dict przy błędzie."""
    url = (f"https://{HF_HOST}/api/models/{urllib.parse.quote(spec.org, safe='')}/"
           f"{urllib.parse.quote(spec.repo, safe='')}")
    try:
        dane = _pobierz_json_hf(url, spec, timeout=timeout, pobierz_json=pobierz_json)
    except (BladInstalacjiLokalnej, Exception):
        return {}
    return dane if isinstance(dane, dict) else {}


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


def bity_kwantyzacji(nazwa: str) -> int:
    """Liczba bitów na wagę z nazwy kwantyzacji (`Q4_K_M` 4, `IQ3_XXS` 3, `Q8_0` 8, `4bit` 4, `BF16` 16), 0 = nieznana."""
    n = nazwa.upper()
    m = re.search(r"(?:^|[^A-Z])I?Q(\d+)", n) or re.search(r"(\d+)\s*BIT", n) or re.search(r"B?F(\d+)", n)
    return int(m.group(1)) if m else 0


def wybor_kwantyzacji(grupa: list[dict[str, Any]]) -> dict[str, Any]:
    """Polecana kwantyzacja z grupy mieszczących się: największa do 4 bitów (Q4_K_M, IQ4, MLX 4bit), inaczej największa.
    Pisanie zależy od przepustowości pamięci, więc Q8 jest ok. 1,7 raza wolniejsze przy podobnej jakości (11.12 Mac M1:
    Nanbeige 3B Q8_0 pisał 4 t/s)."""
    lekkie = [x for x in grupa if 0 < bity_kwantyzacji(str(x.get("kwantyzacja") or x.get("id") or "")) <= 4]
    return max(lekkie or grupa, key=lambda x: x["rozmiar"])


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
        gpu_gb = vram_dla_modelu(sprzet)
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
    domyslna = next((wybor_kwantyzacji(g) for g in grupy if g), ocenione[0])
    domyslna["polecana"] = True
    return ocenione, domyslna


def parametry_ogolne(rozmiar_bajty: int, sprzet: Sprzet, *, moe: bool = False) -> tuple[list[str], int]:
    """Ogólne flagi uruchomienia `llama-server` dobrane do rozmiaru modelu i pamięci (-ngl, przy MoE za dużym na
    kartę `--n-cpu-moe`). Zwraca (flagi, najmniejsze okno); właściwe okno dobiera `kandydaci_okna` po pobraniu pliku."""
    rozm_gib = rozmiar_bajty / (1024 ** 3)
    args: list[str] = []

    if sprzet.gpu_typ == "apple":
        args += ["-ngl", "99"]
    elif sprzet.gpu_typ != "brak" and sprzet.vram_gb >= 1.0:
        vram = vram_dla_modelu(sprzet)
        if rozm_gib <= vram * 0.90:
            args += ["-ngl", "99"]
        elif moe:
            nadmiar = max(0.0, (rozm_gib - vram * 0.70) / max(rozm_gib, 0.1))
            n_cpu_moe = max(8, min(48, round(nadmiar * 48)))
            args += ["-ngl", "99", "--n-cpu-moe", str(n_cpu_moe)]
        else:
            udzial = max(0.0, min(0.95, (vram * 0.75) / max(rozm_gib, 0.1)))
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
    "feed_forward_length": "ffn",
    "expert_count": "eksperci",
    "expert_used_count": "eksperci_aktywni",
    "expert_feed_forward_length": "ffn_eksperta",
    "expert_shared_feed_forward_length": "ffn_wspolny",
}


def metadane_gguf(sciezka: Path | str) -> dict[str, Any]:
    """Architektura z nagłówka pliku GGUF: {architektura, warstwy, wymiar, glowy, glowy_kv, okno_treningu,
    rozmiar_etykieta, eksperci, eksperci_aktywni, ffn, ...} (tylko to, co plik podaje). Pusty słownik, gdy to nie
    GGUF albo nagłówka nie da się przeczytać."""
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
                elif klucz == "general.size_label" and isinstance(w, str) and 1 <= len(w.strip()) <= 40:
                    wynik["rozmiar_etykieta"] = w.strip()
                pole = next((v for k, v in _GGUF_POLA.items()
                             if klucz.endswith("." + k) and not klucz.startswith(("tokenizer.", "general."))), None)
                if pole is None or pole in wynik:
                    continue
                if isinstance(w, list):                      # liczba głów podana na warstwę: bierzemy największą
                    w = max((x for x in w if isinstance(x, int) and not isinstance(x, bool)), default=0)
                if isinstance(w, int) and not isinstance(w, bool) and w > 0:
                    wynik[pole] = w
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


def _kv_kwant_dozwolony(meta: dict[str, Any], *, fa: bool = True) -> bool:
    """Czy llama.cpp umie kwantyzować pamięć KV (`q4_0`/`q8_0`): wymaga `-fa on` (skwantowane V bez Flash Attention
    jest odrzucane przez llama.cpp) oraz wymiarów głowy K i V podzielnych przez rozmiar bloku kwantyzacji (32)."""
    if not fa:
        return False
    wk, wv = meta.get("wymiar_klucza"), meta.get("wymiar_wartosci")
    d, g = meta.get("wymiar"), meta.get("glowy")
    dom = (d // g) if (d and g) else (wk or wv or 0)
    dk = wk or dom
    dv = wv or dk
    if dk and dk % 32 != 0:
        return False
    if dv and dv % 32 != 0:
        return False
    return True


def _fa_wlaczone(argv: list[str]) -> bool:
    """Czy polecenie `llama-server` ma włączony Flash Attention (domyślnie tak, chyba że jawnie `-fa off`/`0`)."""
    for flaga in ("-fa", "--flash-attn"):
        if flaga in argv:
            idx = argv.index(flaga)
            if idx + 1 < len(argv) and str(argv[idx + 1]).strip().lower() in ("off", "0", "false", "no"):
                return False
    return True


def kandydaci_okna(meta: dict[str, Any], rozmiar_bajty: int, sprzet: Sprzet, *, ub: int = 512,
                   fa: bool = True) -> list[dict[str, Any]]:
    """Ustawienia okna do prób, od najlepszego: [{kontekst, kv, flagi, pamiec_gib, miesci_sie}]. Domyślnie pamięć KV
    `q4_0` (`-ctk q4_0 -ctv q4_0` przy `-fa on`) z największym oknem, które mieści się w pamięci obok modelu (nie
    większym niż okno treningu i nie mniejszym niż KONTEKST_MIN); kolejne wpisy to mniejsze okna w `q4_0`, a potem
    rezerwa `q8_0` i `f16` na wypadek, gdy `q4_0` nie wchodzi w grę (wymiar głowy niepodzielny przez 32, `-fa off`
    albo brak obsługi w backendzie). Na Apple Silicon budżet liczy się z limitu GPU Metal (`iogpu.wired_limit_mb`,
    albo 2/3 RAM do 36 GB i 3/4 powyżej) minus wagi minus bufory obliczeń rosnące z oknem i `-ub`. Na karcie z
    modelem w całości w VRAM rezerwa to pamięć KV w RAM (`-nkvo`). Model trenowany na oknie poniżej KONTEKST_MIN
    dostaje `--override-kv <architektura>.context_length`."""
    rozm_gib = rozmiar_bajty / (1024 ** 3)
    w_ram = 0.0                                              # budżet na KV w RAM, gdy model siedzi cały na karcie
    typy = _TYPY_KV if _kv_kwant_dozwolony(meta, fa=fa) else (("f16", 1.0),)
    apple_limit = 0.0
    if sprzet.gpu_typ == "apple":
        apple_limit = limit_gpu_apple(sprzet.ram_gb, sprzet.wired_limit_mb)
        if apple_limit <= 0 and sprzet.vram_gb > 0:
            apple_limit = sprzet.vram_gb
        staly_zapas = 0.0
        staly_budzet = 0.0
    elif sprzet.gpu_typ != "brak" and sprzet.vram_gb >= 1.0 and rozm_gib <= vram_dla_modelu(sprzet) * 0.90:
        staly_zapas = 0.6
        staly_budzet = vram_dla_modelu(sprzet) - rozm_gib - staly_zapas
        w_ram = sprzet.ram_gb * 0.60 - 1.0
    elif sprzet.gpu_typ != "brak" and sprzet.vram_gb >= 1.0:
        staly_zapas = 1.0
        staly_budzet = vram_dla_modelu(sprzet) + sprzet.ram_gb * 0.65 - rozm_gib - staly_zapas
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
        budzet, zapas = budzet_dla(okno)
        pamiec = round(pamiec_kv_gib(meta, okno, udzial, rozm_gib), 2)
        # Repack na CPU to dodatkowa kopia wag poza mapowaniem GGUF. Na ciasnej maszynie wypiera model z RAM.
        bez_kopii = sprzet.gpu_typ == "brak" and rozm_gib > 0 and pamiec + rozm_gib > budzet
        return {"kontekst": okno, "kv": kv, "pamiec_gib": pamiec,
                "zapas_gib": round(zapas, 2), "miesci_sie": miesci,
                "flagi": ["-c", str(okno), *(["-ctk", kv, "-ctv", kv] if kv != "f16" else []), *szersze,
                          *(["-nkvo"] if nkvo else []), *(["--no-repack"] if bez_kopii else [])]}

    # najpierw domyślne q4_0 od największego okna (plus -nkvo na karcie); q8_0 i f16 tylko jako rezerwa
    najmniejsze = wpis(okna[-1], *typy[0])
    budzet_min, _ = budzet_dla(okna[-1])
    lista: list[dict[str, Any]] = []
    for kv, udzial in typy:
        dopasowane = [
            wpis(okno, kv, udzial)
            for okno in okna
            if round(pamiec_kv_gib(meta, okno, udzial, rozm_gib), 2) <= budzet_dla(okno)[0]
        ]
        if (not dopasowane and not lista and w_ram > 0 and kv == typy[0][0]
                and najmniejsze["pamiec_gib"] <= budzet_min + 0.3):                  # na styk: próba na karcie
            dopasowane = [najmniejsze]
        lista.extend(dopasowane)
        if w_ram > 0 and round(pamiec_kv_gib(meta, okna[-1], udzial, rozm_gib), 2) <= w_ram:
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
    """Polecenie bez ustawień okna i pamięci wyliczanych dla każdego kandydata."""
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


def metadane_mlx(config: dict[str, Any]) -> dict[str, Any]:
    """Architektura modelu MLX z `config.json`: `{architektura, warstwy, wymiar, glowy, glowy_kv,
    wymiar_klucza, wymiar_wartosci, okno_treningu, ma_wizje, kwant_bits}`."""
    if not isinstance(config, dict):
        return {}
    txt = config.get("text_config") if isinstance(config.get("text_config"), dict) else config
    wynik: dict[str, Any] = {}
    arch = str(txt.get("model_type") or config.get("model_type") or "").strip()
    if arch and re.fullmatch(r"[\w.-]{1,40}", arch):
        wynik["architektura"] = arch

    def _int_pos(slownik: dict[str, Any], *klucze: str) -> int:
        for k in klucze:
            v = slownik.get(k)
            if isinstance(v, int) and not isinstance(v, bool) and v > 0:
                return v
        return 0

    warstwy = _int_pos(txt, "num_hidden_layers", "n_layer", "num_layers")
    wymiar = _int_pos(txt, "hidden_size", "n_embd", "d_model")
    glowy = _int_pos(txt, "num_attention_heads", "n_head", "num_heads")
    glowy_kv = _int_pos(txt, "num_key_value_heads", "num_kv_heads", "n_kv_head")
    head_dim = _int_pos(txt, "head_dim", "qk_nope_head_dim")
    okno = _int_pos(txt, "max_position_embeddings", "max_sequence_length", "n_positions") or _int_pos(
        config, "max_position_embeddings", "max_sequence_length"
    )
    if warstwy:
        wynik["warstwy"] = warstwy
    if wymiar:
        wynik["wymiar"] = wymiar
    if glowy:
        wynik["glowy"] = glowy
    if glowy_kv:
        wynik["glowy_kv"] = glowy_kv
    elif glowy:
        wynik["glowy_kv"] = glowy
    if head_dim:
        wynik["wymiar_klucza"] = head_dim
        wynik["wymiar_wartosci"] = head_dim
    elif wymiar and glowy:
        wynik["wymiar_klucza"] = wymiar // glowy
        wynik["wymiar_wartosci"] = wymiar // glowy
    if okno:
        wynik["okno_treningu"] = okno
    if config.get("vision_config") or config.get("vision_tower"):
        wynik["ma_wizje"] = True
    q = config.get("quantization")
    if not isinstance(q, dict):
        qc = config.get("quantization_config")
        if isinstance(qc, dict) and not qc.get("quant_method") and ("bits" in qc or "group_size" in qc):
            q = qc
    if isinstance(q, dict):
        bits = q.get("bits")
        if isinstance(bits, int) and not isinstance(bits, bool) and bits > 0:
            wynik["kwant_bits"] = bits
    return wynik


def _config_jest_mlx(config: dict[str, Any]) -> bool:
    if not isinstance(config, dict):
        return False
    q = config.get("quantization")
    if isinstance(q, dict) and ("bits" in q or "group_size" in q):
        return True
    qc = config.get("quantization_config")
    if isinstance(qc, dict) and not qc.get("quant_method") and ("bits" in qc and "group_size" in qc):
        return True
    return False


def czy_repo_mlx(wpisy: list[dict[str, Any]], spec: SpecHF, *,
                 config: dict[str, Any] | None = None,
                 meta_repo: dict[str, Any] | None = None) -> bool:
    """Czy repozytorium HF jest w formacie MLX (`config.json` + `*.safetensors` oraz sygnał MLX:
    pole `quantization` w `config.json`, `mlx` w nazwie/organizacji albo tag/biblioteka `mlx`)."""
    katalogi_cfg: set[str] = set()
    katalogi_st: set[str] = set()
    for w in wpisy:
        if w.get("type") not in (None, "file"):
            continue
        sc = str(w.get("path") or "")
        if not _bezpieczna_sciezka_hf(sc):
            continue
        kat = sc.rsplit("/", 1)[0] if "/" in sc else ""
        nazwa = sc.rsplit("/", 1)[-1].lower()
        if nazwa == "config.json":
            katalogi_cfg.add(kat)
        elif nazwa.endswith(".safetensors"):
            katalogi_st.add(kat)
    if not (katalogi_cfg & katalogi_st):
        return False
    if _config_jest_mlx(config or {}):
        return True
    if "mlx" in spec.org.lower() or "mlx" in spec.repo.lower():
        return True
    if isinstance(meta_repo, dict):
        tagi = [str(t).lower() for t in (meta_repo.get("tags") or [])]
        if "mlx" in tagi or str(meta_repo.get("library_name") or "").lower() == "mlx":
            return True
    return False


def podpowiedz_gguf_dla_mlx(spec: SpecHF) -> str:
    """Prosta podpowiedź nazwy odpowiednika GGUF dla repozytorium MLX (bez zgadywania adresu)."""
    baza = re.sub(r"(?:[-_](?:mlx|\d+bit|bf16|fp16|f16|int\d+))+$", "", spec.repo, flags=re.I).strip("-_")
    return f"{baza or spec.repo}-GGUF"


def _kwant_mlx_etykieta(config: dict[str, Any], repo: str, podkatalog: str = "") -> str:
    meta = metadane_mlx(config)
    if meta.get("kwant_bits"):
        return f"{meta['kwant_bits']}bit"
    for zrodlo in (podkatalog, repo):
        if zrodlo:
            m = _MLX_KWANT_RE.search(zrodlo)
            if m:
                return m.group(1).lower()
    dtype = str((config.get("text_config") or config).get("torch_dtype") or "").lower()
    if dtype in ("bfloat16", "bf16"):
        return "bf16"
    if dtype in ("float16", "fp16", "f16"):
        return "fp16"
    return "MLX"


def _rekord_pliku_hf(w: dict[str, Any], spec: SpecHF) -> dict[str, Any] | None:
    sc = str(w.get("path") or "")
    if not _bezpieczna_sciezka_hf(sc):
        return None
    lfs = w.get("lfs") if isinstance(w.get("lfs"), dict) else {}
    sha = str(lfs.get("oid") or "").strip().lower()
    if not _HF_SHA256_RE.fullmatch(sha):
        sha = ""
    git_oid = str(w.get("oid") or "").strip().lower()
    if not _HF_GIT_OID_RE.fullmatch(git_oid):
        git_oid = ""
    rozm = int(lfs.get("size") or w.get("size") or 0)
    if rozm <= 0:
        return None
    return {
        "cel": sc,
        "url": _url_pliku_hf(spec, sc),
        "sha256": sha,
        "git_oid": git_oid,
        "rozmiar": rozm,
        "waga": sc.lower().endswith(".safetensors"),
    }


def _czy_plik_wspierajacy_mlx(sciezka: str) -> bool:
    nazwa = sciezka.rsplit("/", 1)[-1].lower()
    if not nazwa or nazwa.startswith(".") or nazwa in _HF_MLX_POMIN_NAZWY:
        return False
    return nazwa.endswith(_HF_MLX_PLIKI_ROZSZ)


def grupuj_pliki_mlx(wpisy: list[dict[str, Any]], spec: SpecHF, *,
                     pobierz_json: Callable[[str], Any] | None = None) -> tuple[list[dict[str, Any]], dict[str, Any]]:
    """Grupuje pliki repo MLX według katalogów z `config.json` + `*.safetensors`.
    Zwykle repo MLX ma jeden wariant (korzeń): wtedy zwraca jeden wariant bez zgadywania kolejnych."""
    po_kat: dict[str, list[dict[str, Any]]] = {}
    for w in wpisy:
        if w.get("type") not in (None, "file"):
            continue
        sc = str(w.get("path") or "")
        if not _bezpieczna_sciezka_hf(sc) or not _czy_plik_wspierajacy_mlx(sc):
            continue
        rek = _rekord_pliku_hf(w, spec)
        if rek is None:
            continue
        kat = sc.rsplit("/", 1)[0] if "/" in sc else ""
        po_kat.setdefault(kat, []).append(rek)

    kandydaci_kat = sorted(
        kat for kat, pliki in po_kat.items()
        if any(p["cel"].rsplit("/", 1)[-1].lower() == "config.json" for p in pliki)
        and any(p["waga"] for p in pliki)
    )
    if not kandydaci_kat:
        return [], {}

    # pliki tokenizera z korzenia dokładamy do podkatalogów, jeśli warianty siedzą w podkatalogach bez własnego tokenizera
    wspolne_korzen = [p for p in po_kat.get("", []) if not p["waga"] and p["cel"].lower() != "config.json"]
    warianty: list[dict[str, Any]] = []
    pierwszy_cfg: dict[str, Any] = {}
    for kat in kandydaci_kat:
        pliki_kat = list(po_kat[kat])
        wagi = sorted((p for p in pliki_kat if p["waga"]), key=lambda x: x["cel"])
        cfg_rel = f"{kat}/config.json" if kat else "config.json"
        cfg = pobierz_config_hf(spec, sciezka=cfg_rel, pobierz_json=pobierz_json)
        if not pierwszy_cfg and cfg:
            pierwszy_cfg = cfg
        meta = metadane_mlx(cfg)
        pliki_wsz = list(pliki_kat)
        if kat:
            nazwy_w_kat = {p["cel"].rsplit("/", 1)[-1].lower() for p in pliki_kat}
            for wk in wspolne_korzen:
                if wk["cel"].rsplit("/", 1)[-1].lower() not in nazwy_w_kat:
                    pliki_wsz.append(wk)
        pliki_wsz.sort(key=lambda x: (not x["waga"], x["cel"]))
        rozm_wag = sum(p["rozmiar"] for p in wagi)
        rozm_pobr = sum(p["rozmiar"] for p in pliki_wsz)
        kwant = _kwant_mlx_etykieta(cfg, spec.repo, kat)
        warianty.append({
            "baza": kat or spec.repo,
            "podkatalog": kat,
            "kwantyzacja": kwant,
            "pliki": pliki_wsz,
            "glowny_plik": wagi[0]["cel"],
            "mmproj_plik": "",
            "czesci": len(wagi),
            "ma_wizje": bool(meta.get("ma_wizje")),
            "moe": czy_moe(spec.repo, kat),
            "rozmiar_modelu": rozm_wag,
            "rozmiar_mmproj": 0,
            "rozmiar": rozm_wag,
            "rozmiar_pobrania": rozm_pobr,
            "meta": meta,
            "config": cfg,
            "format": "mlx",
        })

    warianty.sort(key=lambda w: (w["rozmiar"], w["kwantyzacja"], w["podkatalog"]))
    licznik: dict[str, int] = {}
    for w in warianty:
        k = w["kwantyzacja"]
        licznik[k] = licznik.get(k, 0) + 1
    for w in warianty:
        k = w["kwantyzacja"]
        w["id"] = k if licznik[k] == 1 else (w["podkatalog"] or k)
    return warianty, pierwszy_cfg


def kandydaci_okna_mlx(meta: dict[str, Any], rozmiar_wag_bajty: int, sprzet: Sprzet) -> list[dict[str, Any]]:
    """Ustawienia okna i kwantyzacji KV dla serwera MLX na Apple Silicon: domyślnie `q4_0` (`--kv-bits 4`), potem
    `q8_0` (`--kv-bits 8`), na końcu `f16`, w oknach od największego mieszczącego się w limicie GPU Apple z A2
    (`limit_gpu_apple` minus wagi minus bufory obliczeń `zapas_obliczen_apple` minus KV z `config.json`). Przy
    uruchamiaczu `jarvo/mlx_serwer.py` czytanie promptu używa jądra fused SDPA (bez macierzy wyników)."""
    rozm_gib = rozmiar_wag_bajty / (1024 ** 3)
    apple_limit = limit_gpu_apple(sprzet.ram_gb, sprzet.wired_limit_mb)
    if apple_limit <= 0 and sprzet.vram_gb > 0:
        apple_limit = sprzet.vram_gb
    sufit = max(int(meta.get("okno_treningu") or 0), KONTEKST_MIN)
    okna = sorted({min(o, sufit) for o in OKNA}, reverse=True)

    def wpis(okno: int, kv: str, udzial: float, kv_flagi: tuple[str, ...], *, miesci: bool = True) -> dict[str, Any]:
        kv_gib = pamiec_kv_gib(meta, okno, udzial, rozm_gib)
        zapas = zapas_obliczen_apple(okno, ub=512)
        lacznie = rozm_gib + kv_gib + zapas
        zapas_ok = apple_limit > 0 and lacznie <= apple_limit * 0.90
        return {
            "kontekst": okno,
            "kv": kv,
            "pamiec_gib": round(kv_gib, 2),
            "zapas_gib": round(zapas, 2),
            "lacznie_gib": round(lacznie, 2),
            "miesci_sie": miesci,
            "z_zapasem": miesci and zapas_ok,
            "flagi": ["--prompt-cache-size", "1", *kv_flagi],
        }

    lista: list[dict[str, Any]] = []
    for kv, udzial, kv_flagi in _TYPY_KV_MLX:
        for okno in okna:
            budzet_kv = apple_limit - rozm_gib - zapas_obliczen_apple(okno, ub=512)
            if apple_limit > 0 and round(pamiec_kv_gib(meta, okno, udzial, rozm_gib), 2) <= budzet_kv:
                lista.append(wpis(okno, kv, udzial, kv_flagi, miesci=True))
    if not lista:
        kv_min, udz_min, fl_min = _TYPY_KV_MLX[0]
        lista = [wpis(okna[-1], kv_min, udz_min, fl_min, miesci=False)]
    return lista


def ocen_kwantyzacje_mlx(warianty: list[dict[str, Any]], sprzet: Sprzet) -> tuple[list[dict[str, Any]], dict[str, Any]]:
    """Ocenia warianty MLX według limitu GPU Apple z A2 (na innych platformach oznacza jako tylko Apple Silicon)."""
    jest_apple = sprzet.system == "macos" and sprzet.arch == "arm64"
    ocenione: list[dict[str, Any]] = []
    for w in warianty:
        r_pl, r_en = _format_rozmiar(w["rozmiar"])
        if not jest_apple:
            miesci, zapas, tryb = False, False, "nieobslugiwany"
            et_pl, et_en = "Tylko Mac Apple Silicon", "Apple Silicon Mac only"
            kand = kandydaci_okna_mlx(w.get("meta") or {}, w["rozmiar_modelu"], sprzet)
        else:
            kand = kandydaci_okna_mlx(w.get("meta") or {}, w["rozmiar_modelu"], sprzet)
            k0 = kand[0]
            miesci = bool(k0["miesci_sie"])
            zapas = bool(k0["z_zapasem"])
            if miesci and zapas:
                tryb, et_pl, et_en = "gpu", "Mieści się", "Fits"
            elif miesci:
                tryb, et_pl, et_en = "gpu", "Na styk", "Tight fit"
            else:
                tryb, et_pl, et_en = "za_duzy", "Za duży", "Too large"
        ocenione.append({
            **w,
            "rozmiar_tekst": r_pl,
            "rozmiar_tekst_en": r_en,
            "miesci_sie": miesci,
            "z_zapasem": zapas,
            "tryb": tryb,
            "pamiec_tekst": et_pl,
            "pamiec_tekst_en": et_en,
            "kontekst_plan": int(kand[0]["kontekst"]),
            "kv_plan": str(kand[0]["kv"]),
            "polecana": False,
        })

    grupy = (
        [x for x in ocenione if x["miesci_sie"] and x["z_zapasem"]],
        [x for x in ocenione if x["miesci_sie"]],
    )
    domyslna = next((wybor_kwantyzacji(g) for g in grupy if g), ocenione[0])
    domyslna["polecana"] = True
    return ocenione, domyslna


def sprawdz_hf(link: str, sprzet: Sprzet | None = None, *,
               pobierz_json: Callable[[str], Any] | None = None) -> dict[str, Any]:
    """Sprawdza link Hugging Face (GGUF albo MLX), zwraca listę wariantów z rozmiarem i oceną pamięci."""
    spec = parsuj_link_hf(link)
    sprzet = sprzet or wykryj_sprzet()
    wpisy = pobierz_drzewo_hf(spec, pobierz_json=pobierz_json)

    ma_gguf = any(
        w.get("type") in (None, "file")
        and str(w.get("path") or "").lower().endswith(".gguf")
        and "imatrix" not in str(w.get("path") or "").rsplit("/", 1)[-1].lower()
        for w in wpisy
    )
    chce_mlx = bool(spec.plik and (spec.plik.lower().endswith(".safetensors")
                                   or spec.plik.rsplit("/", 1)[-1].lower() == "config.json"))
    if not ma_gguf or chce_mlx:
        warianty_mlx, cfg_mlx = grupuj_pliki_mlx(wpisy, spec, pobierz_json=pobierz_json)
        if warianty_mlx:
            meta_repo = None
            if not czy_repo_mlx(wpisy, spec, config=cfg_mlx):
                meta_repo = pobierz_meta_repo_hf(spec, pobierz_json=pobierz_json)
            if czy_repo_mlx(wpisy, spec, config=cfg_mlx, meta_repo=meta_repo):
                ocenione, domyslna = ocen_kwantyzacje_mlx(warianty_mlx, sprzet)
                wybrana = _dopasuj_wariant_hf(ocenione, spec) or domyslna
                obslugiwany = sprzet.system == "macos" and sprzet.arch == "arm64"
                gguf_podp = podpowiedz_gguf_dla_mlx(spec)
                if obslugiwany:
                    powod = powod_en = ""
                else:
                    powod = (
                        f"Modele MLX działają tylko na Macu z Apple Silicon (M1-M4). "
                        f"Na tym komputerze użyj wersji GGUF (szukaj np. {gguf_podp} na Hugging Face)."
                    )
                    powod_en = (
                        f"MLX models only work on Apple Silicon Macs (M1-M4). "
                        f"On this computer use a GGUF version (e.g. search for {gguf_podp} on Hugging Face)."
                    )
                return {
                    "repo_id": spec.repo_id,
                    "org": spec.org,
                    "repo": spec.repo,
                    "rewizja": spec.rewizja,
                    "format": "mlx",
                    "format_etykieta": "MLX (Apple Silicon)",
                    "obslugiwany": obslugiwany,
                    "powod": powod,
                    "powod_en": powod_en,
                    "podpowiedz_gguf": gguf_podp,
                    "ma_wizje": bool(wybrana.get("ma_wizje")),
                    "mmproj_plik": "",
                    "moe": bool(wybrana["moe"]),
                    "sprzet": sprzet.slownik(),
                    "sprzet_etykieta": _krotka_nazwa_gpu(sprzet),
                    "kwantyzacje": ocenione,
                    "domyslna": domyslna["id"],
                    "wybrana": wybrana["id"],
                    "wymuszona": bool(spec.plik or spec.kwantyzacja),
                }

    kwantyzacje, mmproj = grupuj_pliki_hf(wpisy, spec)
    ocenione, domyslna = ocen_kwantyzacje_hf(kwantyzacje, sprzet)
    wybrana = _dopasuj_wariant_hf(ocenione, spec) or domyslna
    return {
        "repo_id": spec.repo_id,
        "org": spec.org,
        "repo": spec.repo,
        "rewizja": spec.rewizja,
        "format": "gguf",
        "format_etykieta": "GGUF",
        "obslugiwany": True,
        "powod": "",
        "powod_en": "",
        "podpowiedz_gguf": "",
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


def _plan_hf_mlx(app: Path, spec: SpecHF, info: dict[str, Any], wybrana: dict[str, Any],
                 sprzet: Sprzet, *, u: Uklad | None = None) -> dict[str, Any]:
    if not info.get("obslugiwany"):
        return {
            "mozliwy": False,
            "zrodlo": "hf",
            "format": "mlx",
            "format_etykieta": "MLX (Apple Silicon)",
            "silnik": "mlx",
            "sprzet": sprzet.slownik(),
            "backend": "mlx",
            "powod": info["powod"],
            "powod_en": info["powod_en"],
            "zdanie": info["powod"],
            "zdanie_en": info["powod_en"],
            "podpowiedz_gguf": info.get("podpowiedz_gguf", ""),
            "hf": info,
            "wybrana_kwantyzacja": wybrana,
            "model": None,
            "pakiety": [],
            "pliki_modelu": [],
            "pobranie_bajty": 0,
            "pobranie_tekst": "",
            "pobranie_tekst_en": "",
            "zainstalowany": False,
        }

    meta = dict(wybrana.get("meta") or {})
    kand = kandydaci_okna_mlx(meta, int(wybrana["rozmiar_modelu"]), sprzet)
    k0 = kand[0]
    kontekst = int(k0["kontekst"])
    okno_treningu = int(meta.get("okno_treningu") or 0)
    pliki_mod = [
        {
            "cel": x["cel"], "url": x["url"], "sha256": x.get("sha256", ""),
            "git_oid": x.get("git_oid", ""), "rozmiar": int(x["rozmiar"]), "waga": bool(x.get("waga")),
        }
        for x in wybrana["pliki"]
    ]
    katalog_rel = f"hf/{spec.org}--{spec.repo}"
    m_wpis = {
        "katalog": katalog_rel,
        "podkatalog": wybrana.get("podkatalog") or "",
        "zrodlo": f"https://{HF_HOST}/{spec.repo_id}",
        "rewizja": spec.rewizja,
        "licencja": "Hugging Face",
        "rola": "model lokalny MLX (Hugging Face)",
        "pliki": pliki_mod,
    }
    venvy_man = manifest.venvy(app)
    venv_wpis = venvy_man.get(VENV_MLX) or {}
    venv_pob_mb = int((venv_wpis.get("pobranie_mb") or {}).get(sprzet.platforma) or 120)
    zainstalowany_venv = False
    zainstalowany_mod = False
    if u is not None:
        zainstalowany_venv = _znajdz_gotowy_python_mlx(u, app) is not None
        kat_mod = modele.katalog(u.jarvo_dane / "models", m_wpis)
        zainstalowany_mod = modele.gotowy(kat_mod, m_wpis, mlx=True)
    rozm_venv = 0 if zainstalowany_venv else venv_pob_mb * 1_000_000
    rozm_mod_pob = sum(int(x["rozmiar"]) for x in pliki_mod)
    razem_b = rozm_venv + rozm_mod_pob
    gb_pl, gb_en = _format_rozmiar(razem_b)
    sprzet_et = _krotka_nazwa_gpu(sprzet)
    port = wybierz_wolny_port(PORT_MLX)
    adres = f"http://{HOST}:{port}/v1"

    ostrzezenie = ""
    ostrzezenie_en = ""
    if not wybrana["miesci_sie"]:
        ostrzezenie = f"Ten wariant ({wybrana['rozmiar_tekst']}) może nie zmieścić się w pamięci tego Maca."
        ostrzezenie_en = f"This quantization ({wybrana['rozmiar_tekst_en']}) may not fit in this Mac's memory."

    return {
        "mozliwy": True,
        "zrodlo": "hf",
        "format": "mlx",
        "format_etykieta": "MLX (Apple Silicon)",
        "silnik": "mlx",
        "sprzet": sprzet.slownik(),
        "backend": "mlx",
        "model": {
            "id": spec.repo,
            "nazwa": spec.repo,
            "nazwa_pelna": f"{spec.repo} ({wybrana['kwantyzacja']}, MLX)",
            "repo_id": spec.repo_id,
            "kwantyzacja": wybrana["kwantyzacja"],
            "katalog": katalog_rel,
            "podkatalog": wybrana.get("podkatalog") or "",
            "glowny_plik": wybrana["glowny_plik"],
            "mmproj_plik": "",
            "ma_wizje": bool(wybrana["ma_wizje"]),
            "moe": bool(wybrana["moe"]),
            "kontekst": kontekst,
            "okno_treningu": okno_treningu,
            "meta": meta,
            "pliki": len(pliki_mod),
            "format": "mlx",
        },
        "hf": info,
        "wybrana_kwantyzacja": wybrana,
        "m_wpis": m_wpis,
        "pakiety": [],
        "venv": VENV_MLX,
        "pliki_modelu": pliki_mod,
        "pobranie_bajty": razem_b,
        "pobranie_tekst": gb_pl,
        "pobranie_tekst_en": gb_en,
        "zdanie": f"{sprzet_et}: {spec.repo} ({wybrana['kwantyzacja']}, MLX), pobiorę {gb_pl}",
        "zdanie_en": f"{sprzet_et}: {spec.repo} ({wybrana['kwantyzacja']}, MLX), I will download {gb_en}",
        "ostrzezenie": ostrzezenie,
        "ostrzezenie_en": ostrzezenie_en,
        "parametry": list(k0["flagi"]),
        "port": port,
        "adres": adres,
        "zainstalowany": zainstalowany_mod and zainstalowany_venv,
    }


def plan_hf(app: Path, link: str, sprzet: Sprzet | None = None, *, kwantyzacja: str = "",
            u: Uklad | None = None, pobierz_json: Callable[[str], Any] | None = None) -> dict[str, Any]:
    """Pełny plan pobrania i uruchomienia modelu z Hugging Face (GGUF albo MLX)."""
    sprzet = sprzet or wykryj_sprzet()
    info = sprawdz_hf(link, sprzet, pobierz_json=pobierz_json)
    spec = parsuj_link_hf(link)
    wybrana = (_dopasuj_wariant_hf(info["kwantyzacje"], spec, kwantyzacja) if kwantyzacja
               else next(w for w in info["kwantyzacje"] if w["id"] == info["wybrana"]))
    if info.get("format") == "mlx":
        return _plan_hf_mlx(app, spec, info, wybrana, sprzet, u=u)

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
        "format": "gguf",
        "format_etykieta": "GGUF",
        "silnik": "llama",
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
            "format": "gguf",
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


def sciezka_logu_serwera(u: Uklad, *, silnik: str = "llama") -> Path:
    """Stała ścieżka dziennika serwera lokalnego (dla diagnostyki i lokalnego REACTOR-a na każdym systemie)."""
    return u.stan / "logs" / ("mlx-server.log" if silnik == "mlx" else "llama-server.log")


def sciezka_serwera_mlx(app: Path | str | None = None) -> Path:
    """Ścieżka do uruchamiacza `jarvo/mlx_serwer.py` (szybkie czytanie promptu przy skwantowanym KV)."""
    if app is not None:
        kand = Path(app) / "jarvo" / "mlx_serwer.py"
        if kand.is_file():
            return kand
    return Path(__file__).resolve().with_name("mlx_serwer.py")


def polecenie_serwera_mlx(python_mlx: Path | str, katalog_modelu: Path | str, parametry: list[str] | None = None,
                          *, host: str = HOST, port: int = PORT_MLX, app: Path | str | None = None) -> list[str]:
    """Pełne polecenie uruchomienia `python -u <app>/jarvo/mlx_serwer.py --model <lokalny katalog> --host 127.0.0.1
    --port <port>`. Flaga `-u` wyłącza buforowanie stdout/stderr Pythona, więc linie `Prompt processing progress:`
    trafiają od razu do logu."""
    return [str(python_mlx), "-u", str(sciezka_serwera_mlx(app)), "--model", str(katalog_modelu),
            "--host", host, "--port", str(port), *(parametry or [])]


def wybierz_wolny_port(preferowany: int = PORT_MLX, host: str = HOST) -> int:
    """Zwraca `preferowany` port, jeśli jest wolny, inaczej kolejny wolny z zakresu `preferowany+1..+19` albo z OS."""
    for p in range(preferowany, preferowany + 20):
        if _port_wolny(host, p):
            return p
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as g:
        g.bind((host, 0))
        return int(g.getsockname()[1])


def _znajdz_program_narzedzia(u: Uklad, nazwa: str, exe: str) -> Path | None:
    narz = srodowisko.narzedzia(u)
    wpis = narz.get(nazwa)
    if isinstance(wpis, dict):
        for k in list(wpis.get("bin") or []) or [wpis.get("katalog") or ""]:
            p = Path(str(k)) / exe
            if str(k) and p.is_file():
                return p
    kat = u.program / "narzedzia" / nazwa
    if kat.is_dir():
        for p in sorted(kat.rglob(exe), reverse=True):
            if p.is_file():
                return p
    return None


def _zapewnij_narzedzie_manifestu(u: Uklad, app: Path, nazwa: str, exe: str, sprzet: Sprzet, *,
                                  pasek: bool = False) -> Path:
    ist = _znajdz_program_narzedzia(u, nazwa, exe)
    if ist is not None:
        return ist
    narz_man = manifest.wczytaj(app)
    plik_p = manifest.plik(narz_man, nazwa, sprzet.platforma)
    wersja_p = manifest.wersja(narz_man, nazwa)
    try:
        kat = pobieracz.zainstaluj(nazwa, wersja_p, plik_p, u.program / "narzedzia", u.cache / "pobrane",
                                   pasek=pasek, usun_archiwum=True)
    except pobieracz.BladPobierania as e:
        raise BladInstalacjiLokalnej("blad_pobierania", str(e), str(e)) from None
    for b in plik_p.get("bin") or [""]:
        p = (kat / b / exe) if b else (kat / exe)
        if p.is_file():
            return p
    for p in sorted(kat.rglob(exe)):
        if p.is_file():
            return p
    raise BladInstalacjiLokalnej("brak_narzedzia", f"Nie znalazłem {exe} w zainstalowanym narzędziu {nazwa}.",
                                 f"Could not find {exe} in installed tool {nazwa}.")


def _znajdz_gotowy_python_mlx(u: Uklad, app: Path) -> Path | None:
    """Zwraca Python z gotowego wspólnego venvu `mlx-lm`, jeśli już istnieje, albo None."""
    wpis = manifest.venvy(app).get(VENV_MLX)
    if not isinstance(wpis, dict):
        return None
    py_nazwa = str(wpis.get("python") or "python312")
    py_baz = _znajdz_program_narzedzia(u, py_nazwa, "python.exe" if os.name == "nt" else "python3")
    if py_baz is not None:
        kat = venvy.katalog_dla(u, VENV_MLX, wpis, py_baz)
        if venvy.gotowy(kat, wpis, py_baz):
            return venvy.python_venvu(kat)
    kat_baza = venvy.katalog(u, VENV_MLX, wpis)
    if venvy.zainstalowany(kat_baza, wpis):
        return venvy.python_venvu(kat_baza)
    return None


def _zapewnij_venv_mlx(u: Uklad, app: Path, sprzet: Sprzet, *, pasek: bool = False,
                       log: Callable[[str], None] = lambda _s: None) -> Path:
    """Buduje (albo zwraca gotowe) wspólne środowisko `mlx-lm` w `<program>/venvs/mlx-lm-<sha>`
    przez `uv` i Python z instalacji Jarva według przypiętego locka z `vendor/natywne.yaml`."""
    wpis = manifest.venvy(app).get(VENV_MLX)
    if not isinstance(wpis, dict):
        raise BladInstalacjiLokalnej(
            "brak_manifestu_mlx",
            "W manifeście tej wersji Jarva brak wpisu środowiska mlx-lm.",
            "This Jarvo version's manifest is missing the mlx-lm environment entry.",
        )
    py_nazwa = str(wpis.get("python") or "python312")
    uv = _zapewnij_narzedzie_manifestu(u, app, "uv", "uv.exe" if os.name == "nt" else "uv", sprzet, pasek=pasek)
    py = _zapewnij_narzedzie_manifestu(u, app, py_nazwa, "python.exe" if os.name == "nt" else "python3", sprzet,
                                       pasek=pasek)
    try:
        spis, _zmiana = venvy.zainstaluj(u, app, VENV_MLX, wpis, uv=uv, python=py, log=log)
    except Exception as e:
        raise BladInstalacjiLokalnej(
            "blad_venvu_mlx",
            f"Nie udało się przygotować środowiska MLX ({e}).",
            f"Could not prepare the MLX environment ({angielski.opis(str(e))}).",
        ) from None
    try:
        from . import przy_uzyciu
        if przy_uzyciu.natywnie(u):
            przy_uzyciu.zapisz_wpis(u, f"venv-{VENV_MLX}", spis)
    except Exception:
        pass
    return Path(spis["python"])


def _git_blob_sha1(sciezka: Path) -> str:
    dane = sciezka.read_bytes()
    h = hashlib.sha1()
    h.update(f"blob {len(dane)}\0".encode("ascii"))
    h.update(dane)
    return h.hexdigest()


def _pobierz_git_blob_hf(url: str, cel: Path, git_oid: str, rozmiar: int, *, nazwa: str,
                         postep: Callable[[int, int, str], None] | None = None) -> Path:
    cel = Path(cel)
    if not url.startswith(("https://", "http://127.0.0.1:", "http://localhost:")):
        raise BladInstalacjiLokalnej("blad_pobierania", f"{nazwa}: tylko adresy https.", f"{nazwa}: https only.")
    if cel.is_file():
        if git_oid and _git_blob_sha1(cel) == git_oid:
            if postep is not None:
                r = int(rozmiar or cel.stat().st_size)
                postep(r, r, nazwa)
            return cel
    cel.parent.mkdir(parents=True, exist_ok=True)
    prosba = urllib.request.Request(url, headers={"User-Agent": pobieracz.AGENT})
    otwieracz = (urllib.request.build_opener(_TylkoHFHttps) if url.startswith("https://")
                 else _BEZ_PROXY_OPENER)
    try:
        with otwieracz.open(prosba, timeout=60) as odp:
            etag = odp.headers.get("ETag", "")
            dane = odp.read(rozmiar + 1)
        # Małe pliki konfiguracyjne nie zawsze mają git-oid ani Content-Length.
        # Nie publikuj fragmentu ani znacznika instalacji, nawet gdy serwer milcząco kończy odpowiedź.
        if 0 < len(dane) < rozmiar:
            dane = bytearray(dane)
            if etag.startswith('"'):
                prosba.add_header("If-Range", etag)
            while len(dane) < rozmiar:
                prosba.add_header("Range", f"bytes={len(dane)}-")
                with otwieracz.open(prosba, timeout=60) as odp:
                    if odp.status == 200:                      # serwer nie obsługuje Range
                        dane = odp.read(rozmiar + 1)
                        break
                    zakres = re.fullmatch(r"bytes (\d+)-(\d+)/(\d+)", odp.headers.get("Content-Range", ""))
                    if (odp.status != 206 or not zakres or zakres[1] != str(len(dane)) or zakres[3] != str(rozmiar)
                            or etag and odp.headers.get("ETag", etag) != etag):
                        break
                    reszta = odp.read(rozmiar - len(dane) + 1)
                    if not reszta or zakres[2] != str(len(dane) + len(reszta) - 1):
                        break
                    dane.extend(reszta)
    except (OSError, http.client.HTTPException) as e:
        raise BladInstalacjiLokalnej("blad_pobierania", f"{nazwa}: nie udało się pobrać ({e}).",
                                     f"{nazwa}: download failed ({e}).") from None
    if len(dane) != rozmiar:
        raise BladInstalacjiLokalnej(
            "blad_pobierania", f"{nazwa}: nieprawidłowy rozmiar pliku ({len(dane)}/{rozmiar} B).",
            f"{nazwa}: unexpected file size ({len(dane)}/{rozmiar} B).")
    if git_oid:
        h = hashlib.sha1()
        h.update(f"blob {len(dane)}\0".encode("ascii"))
        h.update(dane)
        if h.hexdigest() != git_oid:
            raise BladInstalacjiLokalnej(
                "blad_pobierania",
                f"{nazwa}: suma pliku z Hugging Face się nie zgadza.",
                f"{nazwa}: Hugging Face file checksum mismatch.",
            )
    przenosne.zapisz_atomowo(cel, dane)
    if postep is not None:
        r = int(rozmiar or len(dane))
        postep(r, r, nazwa)
    return cel


def pobierz_model_mlx(nazwa: str, m_wpis: dict[str, Any], katalog_modeli: Path, *,
                      pasek: bool = True, postep: Callable[[int, int, str], None] | None = None) -> Path:
    """Pobiera wszystkie pliki modelu MLX (wagi LFS z sha256 przez `pobieracz.pobierz` i pliki config/tokenizer
    z weryfikacją git-oid) do `<katalog_modeli>/<katalog>`, raportując łączny postęp bajtów."""
    kat = modele.katalog(katalog_modeli, m_wpis)
    razem_wszystkie = sum(int(p.get("rozmiar") or 0) for p in m_wpis.get("pliki") or [])
    if modele.gotowy(kat, m_wpis, mlx=True):
        if postep is not None:
            postep(razem_wszystkie, razem_wszystkie, nazwa)
        return kat
    kat.mkdir(parents=True, exist_ok=True)
    baza = kat.resolve()
    przed = 0
    for p in m_wpis.get("pliki") or []:
        cel = pobieracz._w_srodku(baza, p["cel"])
        rozm = int(p.get("rozmiar") or 0)
        cb = ((lambda mam, r, nm, b=przed: postep(b + mam, razem_wszystkie or (b + r), nm))
              if postep is not None else None)
        sha = str(p.get("sha256") or "").strip().lower()
        if _HF_SHA256_RE.fullmatch(sha):
            try:
                pobieracz.pobierz(p["url"], cel, sha, rozm or None, nazwa=f"{nazwa}: {p['cel']}",
                                  pasek=pasek, postep=cb)
            except pobieracz.BladPobierania as e:
                raise _blad_pobierania(e) from None
        else:
            _pobierz_git_blob_hf(p["url"], cel, str(p.get("git_oid") or ""), rozm,
                                 nazwa=f"{nazwa}: {p['cel']}", postep=cb)
        przed += rozm or (cel.stat().st_size if cel.is_file() else 0)
    przenosne.zapisz_atomowo(kat / modele.ZRODLO, modele._opis(nazwa, m_wpis))
    przenosne.zapisz_atomowo(kat / modele.ZNACZNIK,
                             json.dumps(modele._znacznik(kat, m_wpis, mlx=True), ensure_ascii=False, indent=2) + "\n")
    return kat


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
    if "-ctv" in parametry and "-fa" not in parametry and "--flash-attn" not in parametry:
        dodatki += ["-fa", "on"]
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


_PROSTE_SLOWO = re.compile(r"[A-Za-z0-9_./:@+=,-]+")


def tresc_jednostki_systemd(argv: list[str], katalog: Path, *, nazwa_modelu: str = "") -> str:
    """Jednostka `systemd --user` z automatycznym restartem po awarii. Spacja, `%` i `$` w ścieżkach mają w systemd
    swoje znaczenie, więc takie słowa idą w cudzysłowie i z ucieczkami."""
    cmd = " ".join(a if _PROSTE_SLOWO.fullmatch(a) else _slowo_systemd(a) for a in map(str, argv))
    opis = f"Jarvo llama-server ({nazwa_modelu.replace('%', '%%')})" if nazwa_modelu else "Jarvo llama-server"
    return (
        "[Unit]\n"
        f"Description={opis}\n"
        "After=network.target\n\n"
        "[Service]\n"
        "Type=simple\n"
        f"WorkingDirectory={str(katalog).replace('%', '%%')}\n"
        f"Environment={_slowo_systemd(f'LD_LIBRARY_PATH={katalog}', dolar=False)}\n"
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
    from . import zmiany_hosta
    # wpis w dzienniku zmian hosta, potem zapis: odinstalowanie usuwa jednostkę, jeśli dalej ma naszą treść
    zmiany_hosta.zapisz_plik(u, plik, tresc_jednostki_systemd(argv, katalog, nazwa_modelu=nazwa_modelu))
    kod1, _ = _wykonaj_cicho(["systemctl", "--user", "daemon-reload"], timeout=10.0)
    if kod1 != 0:
        return False, "brak user busa systemd"
    kod2, wyj2 = _wykonaj_cicho(["systemctl", "--user", "enable", "--now", nazwa], timeout=15.0)
    if kod2 != 0:
        return False, wyj2 or "systemctl enable --now nie powiodło się"
    kod3, _ = _wykonaj_cicho(["systemctl", "--user", "restart", nazwa], timeout=15.0)
    return kod3 == 0, f"systemd --user ({nazwa})"


def _uruchom_proces_w_tle(u: Uklad, argv: list[str], katalog: Path, *,
                          silnik: str = "llama", log_plik: Path | None = None) -> subprocess.Popen:
    """Uruchamia serwer lokalny (`llama-server` albo `mlx_lm server`) w tle, z dziennikiem w `<stan>/logs`."""
    logi = u.stan / "logs"
    logi.mkdir(parents=True, exist_ok=True)
    if log_plik is not None:
        cel_logu = Path(log_plik)
        cel_logu.parent.mkdir(parents=True, exist_ok=True)
    elif silnik == "mlx":
        cel_logu = sciezka_logu_serwera(u, silnik="mlx")
    else:
        # gdy polecenie samo ma `--log-file`, stdout/stderr kierujemy do osobnego pliku błędów startu, bez dublowania linii
        cel_logu = logi / ("llama-server.err.log" if "--log-file" in argv else "llama-server.log")
    uchwyt_logu = open(cel_logu, "ab")
    env = dict(os.environ)
    if silnik == "mlx":
        env["HF_HOME"] = str(_katalog_hf_mlx(u))
        env["HF_HUB_OFFLINE"] = "1"
        env["PYTHONUNBUFFERED"] = "1"
    elif sys.platform.startswith("linux"):
        env["LD_LIBRARY_PATH"] = str(katalog) + (":" + env["LD_LIBRARY_PATH"] if env.get("LD_LIBRARY_PATH") else "")
    kw: dict[str, Any] = {"cwd": str(katalog), "env": env, "stdin": subprocess.DEVNULL,
                          "stdout": uchwyt_logu, "stderr": uchwyt_logu}
    if os.name == "nt":
        # CREATE_NO_WINDOW i DETACHED_PROCESS wzajemnie się wykluczają w CreateProcess; używamy flagi_tla()
        kw["creationflags"] = przenosne.flagi_tla()
    else:
        kw["start_new_session"] = True
    try:
        return subprocess.Popen(argv, **kw)
    except OSError as e:
        if blad_inteligentnej_kontroli(exc=e):
            raise BladInstalacjiLokalnej("smart_app_control", KOMUNIKAT_SMART_APP_CONTROL_PL,
                                         KOMUNIKAT_SMART_APP_CONTROL_EN) from None
        nazwa_s = "mlx_lm" if silnik == "mlx" else "llama-server"
        raise BladInstalacjiLokalnej("start_serwera", f"Nie udało się uruchomić {nazwa_s}: {e}",
                                     f"Could not start {nazwa_s}: {e}") from None
    finally:
        uchwyt_logu.close()


def _czekaj_na_serwer(adres: str, proc: subprocess.Popen | None = None, *, limit_s: float = 90.0,
                      argv: list[str] | None = None) -> dict[str, dict]:
    """Czeka, aż `GET <adres>/models` zwróci listę modeli; szybki błąd, gdy proces padnie (np. 0xc0e90002)."""
    port = urllib.parse.urlsplit(adres).port or PORT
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
        lista = local_ai.modele(adres, czas=2.0)
        if lista:
            # Między sprawdzeniem portu a startem mógł go zająć inny serwer.
            _potwierdz_serwer(port, argv or [], proc)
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


def _gniazda_linux(port: int) -> list[tuple[int, str]]:
    """[(uid, inode)] gniazd, które na Linuksie zajmują 127.0.0.1:`port`, z /proc/net (widać tam także cudze)."""
    wynik = []
    for plik, adresy in (("tcp", ("0100007F", "0" * 8)), ("tcp6", ("0" * 32, "0" * 16 + "FFFF00000100007F"))):
        try:
            wiersze = Path("/proc/net", plik).read_text(encoding="ascii").splitlines()[1:]
        except OSError:
            continue
        for pola in map(str.split, wiersze):
            adres, _, numer = pola[1].partition(":")
            if pola[3] == "0A" and int(numer, 16) == port and adres in adresy:      # 0A = nasłuch
                wynik.append((int(pola[7]), pola[9]))
    return wynik


def _procesy_z_proc(port: int) -> list[tuple[int, str]]:
    """Jak `_procesy_na_porcie`, bez programów lsof i ss: procesy tego konta, które mają gniazdo portu."""
    gniazda = {f"socket:[{inode}]" for uid, inode in _gniazda_linux(port) if uid == os.getuid()}
    wynik = []
    for kat in Path("/proc").glob("[0-9]*") if gniazda else ():
        try:
            if any(os.readlink(d.path) in gniazda for d in os.scandir(kat / "fd")):
                wynik.append((int(kat.name), (kat / "comm").read_text(encoding="utf-8", errors="replace").strip()))
        except OSError:
            continue
    return wynik


def _cudze_konto_na_porcie(port: int) -> str:
    """„@konto”, gdy port trzyma program innego konta (np. usługa systemowa ollama): system nie pokazuje wtedy procesu.
    „@”, gdy konta też nie widać; pusto, gdy nie wiadomo, czyj jest port."""
    if sys.platform == "linux":
        for uid, _inode in _gniazda_linux(port):
            if uid != os.getuid():
                import pwd
                try:
                    return "@" + pwd.getpwuid(uid).pw_name
                except KeyError:
                    return f"@{uid}"
        return ""
    # lsof pokazuje wszystkie procesy tego konta: skoro żadnego nie ma, a port dalej zajęty, trzyma go inne
    return "@" if os.name != "nt" and _lsof() and not _port_wolny(HOST, port) else ""


def _lsof() -> str | None:
    return shutil.which("lsof") or shutil.which("lsof", path="/usr/sbin:/usr/bin")


def _procesy_na_porcie(port: int = PORT) -> list[tuple[int, str]]:
    """[(pid, nazwa programu)] procesów słuchających na porcie; pusta lista, gdy system nie umie ich wskazać."""
    if os.name == "nt":
        _k, wyj = _wykonaj_cicho(["powershell", "-NoProfile", "-Command",
                                  f"Get-NetTCPConnection -LocalPort {port} -State Listen -ErrorAction SilentlyContinue | "
                                  "ForEach-Object { $p = Get-Process -Id $_.OwningProcess -ErrorAction SilentlyContinue; "
                                  "if ($p) { \"$($p.Id) $($p.ProcessName)\" } }"], timeout=15.0)
        pary = [l.split(None, 1) for l in wyj.splitlines() if l.strip()]
    else:
        _k, wyj = _wykonaj_cicho([_lsof() or "lsof", "-nP", f"-iTCP:{port}", "-sTCP:LISTEN", "-Fpc"], timeout=10.0)
        pary, pid = [], ""
        for l in wyj.splitlines():
            if l.startswith("p"):
                pid = l[1:]
            elif l.startswith("c") and pid:
                pary.append([pid, l[1:]])
        if not pary and sys.platform == "linux":
            _k, wyj = _wykonaj_cicho(["ss", "-ltnpH", f"sport = :{port}"], timeout=10.0)
            pary = [[m.group(2), m.group(1)] for m in re.finditer(r'users:\(\("([^"]+)",pid=(\d+)', wyj)]
            if not pary:
                return sorted(_procesy_z_proc(port))
    wynik = []
    for para in pary:
        if len(para) == 2 and para[0].isdigit():
            wynik.append((int(para[0]), para[1].strip()))
    return sorted(set(wynik))


def _nasze_polecenie(polecenie: str, argv: list[str], program: str) -> bool:
    """Sama binarka (np. Python MLX) lub same argumenty nie identyfikują naszej usługi.
    Na POSIX przed pełnym poleceniem skryptu system może dopisać jego interpreter."""
    if not isinstance(argv, list) or not argv or not argv[0] or not all(isinstance(a, str) for a in argv):
        return False
    if os.name == "nt":
        return polecenie == subprocess.list2cmdline(argv)
    pelne = " ".join(argv)
    if polecenie == pelne:
        return True
    interpreter, _, reszta = polecenie.rpartition(" " + pelne)
    if not interpreter or reszta:
        return False
    if interpreter == program:
        return True
    try:
        return os.path.samefile(interpreter, program)  # np. interpreter z venv i docelowa binarka
    except OSError:
        return False


def _kto_trzyma_port(port: int, argv: list[str], zatrzymywane: set[int]) -> tuple[list[int], str]:
    """(PID-y naszego serwera, nazwa obcego programu albo "") na porcie usługi z poleceniem `argv`; „@konto” to program
    innego konta (`_cudze_konto_na_porcie`). Sama nazwa `llama-server` nie wystarcza: właściciel może mieć własny.
    `zatrzymywane`: PID-y raz uznane za nasze. Kończący się proces traci wiersz polecenia, zanim zwolni port, więc nie
    jest wtedy ani nasz, ani obcy: czekamy na niego."""
    trzyma = _procesy_na_porcie(port)
    if not trzyma:
        return [], _cudze_konto_na_porcie(port)
    from .odinstalowanie import procesy, zyje
    uzytkownika = {p.pid: p for p in procesy()}
    nasze, obcy = [], ""
    for pid, nazwa in trzyma:
        p = uzytkownika.get(pid)
        if p is not None and _nasze_polecenie(p.polecenie, argv, p.program):
            nasze.append(pid)
        elif p is None and not zyje(pid):
            continue
        elif pid in zatrzymywane and (p is None or not p.polecenie):
            continue                         # PID bez polecenia nie wystarcza do ponownego wysłania sygnału
        # `ps` na macOS pisze o kończącym się procesie „(nazwa)”; na Windows brak wiersza znaczy tylko brak uprawnień
        elif p is not None and argv and os.name != "nt" and (not p.polecenie or p.polecenie.startswith("(")):
            continue
        else:
            obcy = obcy or (re.split(r"[\\/]", p.program)[-1] if p is not None else "") or nazwa
    return nasze, obcy


def _blad_obcy_na_porcie(port: int, program: str) -> BladInstalacjiLokalnej:
    pl, en = f"inny program ({program})", f"another program ({program})"
    if program.startswith("@"):
        konto = f" ({program[1:]})" if program[1:] else ""
        pl, en = f"program innego konta{konto}", f"a program of another account{konto}"
    return BladInstalacjiLokalnej(
        "port_zajety", f"Port {port} na tym komputerze zajmuje {pl}. Zamknij go i spróbuj jeszcze raz.",
        f"Port {port} on this computer is used by {en}. Close it and try again.")


def _potwierdz_serwer(port: int, argv: list[str], proc: subprocess.Popen | None = None) -> None:
    """Własne dziecko rozpoznajemy po PID, usługę nadzorcy po zapisanym poleceniu."""
    if proc is not None:
        sluchaja = _procesy_na_porcie(port)
        if sluchaja and all(pid == proc.pid for pid, _ in sluchaja) and proc.poll() is None:
            return
    else:
        nasze, obcy = _kto_trzyma_port(port, argv, set())
        if obcy:
            raise _blad_obcy_na_porcie(port, obcy)
        if nasze:
            return
    raise BladInstalacjiLokalnej(
        "port_zajety", f"Nie mogę potwierdzić, że port {port} zajmuje serwer Jarva. Sprawdź port i spróbuj ponownie.",
        f"I can't verify that Jarvo's server owns port {port}. Check the port and try again.")


def odmow_zajetego_portu(u: Uklad, port: int = PORT) -> bool:
    """False dla wolnego portu, True dla naszej usługi. Bez potwierdzenia nie pobieramy ani nie uznajemy sukcesu."""
    if _port_wolny(HOST, port):
        return False
    _potwierdz_serwer(port, wczytaj_stan_uslugi(u).get("argv") or [])
    return True


def zatrzymaj_poprzedni_serwer(u: Uklad, *, limit_s: float = 30.0, port: int | None = None,
                                poprzednie_argv: list[str] | None = None) -> None:
    """Zwalnia port usługi przed startem nowego serwera: wyłącza zapisaną usługę (nadzorca zatrzymuje swoją w sekundę,
    systemd na polecenie), a jej serwer, który potem jeszcze trzyma port, kończy. Cudzego programu, także cudzego
    `llama-server` albo ollamy, nie rusza: błąd mówi, co zajmuje port."""
    stan = wczytaj_stan_uslugi(u)
    argv = poprzednie_argv if poprzednie_argv is not None else stan.get("argv") or []
    zatrzymywane: set[int] = set()
    if stan.get("wlaczony"):
        zapisz_stan_uslugi(u, {**stan, "wlaczony": False})
    if sys.platform == "linux" and shutil.which("systemctl"):
        _wykonaj_cicho(["systemctl", "--user", "stop", _nazwa_jednostki_systemd(u)], timeout=LIMIT_STOPU_SERWERA + 5)
    port_cel = int(port if port is not None else (stan.get("port") or PORT))
    start = time.monotonic()
    while not _port_wolny(HOST, port_cel):
        minelo = time.monotonic() - start
        if minelo >= 2.0:                                    # nadzorca miał czas zatrzymać swoją usługę
            nasze, obcy = _kto_trzyma_port(port_cel, argv, zatrzymywane)
            if obcy:
                raise _blad_obcy_na_porcie(port_cel, obcy)
            zatrzymywane.update(nasze)
            for pid in nasze:
                try:
                    os.kill(pid, signal.SIGTERM if minelo < limit_s / 2 or os.name == "nt" else signal.SIGKILL)
                except OSError:
                    pass
        if minelo >= limit_s:
            raise BladInstalacjiLokalnej(
                "port_zajety", f"Port {port_cel} na tym komputerze jest zajęty i nie udało się go zwolnić.",
                f"Port {port_cel} on this computer is busy and could not be freed.")
        time.sleep(0.5)


def _zakoncz_proces(proc: subprocess.Popen | None, limit_s: float | None = None) -> None:
    if proc is None or proc.poll() is not None:
        return
    try:
        proc.terminate()
    except OSError:
        return
    try:
        proc.wait(LIMIT_STOPU_SERWERA if limit_s is None else limit_s)
    except subprocess.TimeoutExpired:
        try:
            proc.kill()
        except OSError:
            return
        try:
            proc.wait(10)
        except subprocess.TimeoutExpired:
            pass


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
    """Bieżące pozycje bajtowe plików dziennika serwera (przed startem) do wykrycia błędów od tego startu."""
    kandydaci = [
        log_plik,
        sciezka_logu_serwera(u, silnik="llama"),
        sciezka_logu_serwera(u, silnik="mlx"),
        u.stan / "logs" / "llama-server.err.log",
        u.logi / "llama.log",
    ]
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
    max_tokens: int = 1,
) -> dict[str, Any]:
    """Sprawdza, czy uruchomiony serwer naprawdę generuje odpowiedź (`POST /v1/chat/completions`, wiadomość „ok”)
    i czy w dzienniku od tego startu nie ma błędów pamięci ani uszkodzonego backendu GPU. Akceptuje odpowiedź modelu
    myślącego z `message.content: null` i niepustym `message.reasoning` / `reasoning_content`.
    Błąd pamięci albo `Compute error` podnosi `BladInstalacjiLokalnej("za_malo_pamieci", ...)`."""
    url = adres.rstrip("/") + "/chat/completions"
    cialo = json.dumps({
        "model": model or "local",
        "messages": [{"role": "user", "content": "ok"}],
        "max_tokens": max(1, int(max_tokens)),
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
        except (OSError, http.client.HTTPException) as e:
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
                "Serwer modelu nie zwrócił odpowiedzi na próbnej wiadomości.",
                "The model server returned no choices on the test message.",
            )
        wybor0 = dane["choices"][0]
        if not isinstance(wybor0, dict):
            wybor0 = {}
        wiad = wybor0.get("message")
        if not isinstance(wiad, dict):
            wiad = {}
        teksty = (wiad.get("content"), wiad.get("reasoning"), wiad.get("reasoning_content"), wybor0.get("text"))
        narzedzia = wiad.get("tool_calls")
        if not (any(isinstance(t, str) and t.strip() for t in teksty)
                or (isinstance(narzedzia, list) and narzedzia and all(
                    isinstance(n, dict) and isinstance(n.get("function"), dict)
                    and isinstance(n["function"].get("name"), str) and n["function"]["name"].strip() for n in narzedzia))):
            raise BladInstalacjiLokalnej(
                "serwer_blad",
                "Serwer modelu zwrócił pustą lub nieprawidłową odpowiedź na próbnej wiadomości.",
                "The model server returned an empty or invalid reply on the test message.",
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
        except BaseException as e:                     # także Ctrl+C: serwer z próby nie zostaje na porcie
            _zakoncz_proces(proc)
            if not isinstance(e, BladInstalacjiLokalnej) or e.kod not in ("serwer_padl", "za_malo_pamieci"):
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


def uruchom_z_doborem_okna_mlx(
    u: Uklad,
    python_mlx: Path,
    katalog_modelu: Path,
    kandydaci: list[dict[str, Any]],
    *,
    port: int = PORT_MLX,
    limit_s: float = 90.0,
    limit_proby_s: float = 120.0,
    app: Path | str | None = None,
) -> tuple[subprocess.Popen, list[str], dict[str, Any], dict[str, dict]]:
    """Startuje serwer MLX (`jarvo/mlx_serwer.py`) z kolejnymi ustawieniami KV (`--kv-bits 4` -> `--kv-bits 8` ->
    `f16`) i sprawdza prawdziwą odpowiedzią (`POST /v1/chat/completions`, `max_tokens=16`, akceptując `content: null`
    z `reasoning`), bo `mlx_lm` wczytuje wagi leniwie przy pierwszym żądaniu."""
    log_plik = sciezka_logu_serwera(u, silnik="mlx")
    log_plik.parent.mkdir(parents=True, exist_ok=True)
    adres = f"http://{HOST}:{port}/v1"
    unikalni: list[dict[str, Any]] = []
    widziane_flagi: set[tuple[str, ...]] = set()
    for k in kandydaci:
        klucz = tuple(str(x) for x in (k.get("flagi") or ()))
        if klucz not in widziane_flagi:
            widziane_flagi.add(klucz)
            unikalni.append(k)
    for i, k in enumerate(unikalni):
        argv = polecenie_serwera_mlx(
            python_mlx, katalog_modelu, list(k.get("flagi") or []), host=HOST, port=port, app=app,
        )
        logi_od = migawka_logow_serwera(u, log_plik)
        proc = _uruchom_proces_w_tle(u, argv, katalog_modelu, silnik="mlx", log_plik=log_plik)
        try:
            lista = _czekaj_na_serwer(adres, proc, limit_s=min(limit_s, 45.0))
            pierwszy = next(iter(lista), str(katalog_modelu.resolve()))
            sprawdz_odpowiedz_serwera(
                adres, pierwszy, timeout=max(limit_proby_s, limit_s), proc=proc, logi_od=logi_od, max_tokens=16,
            )
            return proc, argv, k, lista
        except BaseException as e:                     # także Ctrl+C: serwer z próby nie zostaje na porcie
            _zakoncz_proces(proc)
            if not isinstance(e, BladInstalacjiLokalnej) or e.kod not in ("serwer_padl", "za_malo_pamieci"):
                raise
            for _ in range(25):
                if _port_wolny(HOST, port):
                    break
                time.sleep(0.2)
            if i == len(unikalni) - 1:
                raise BladInstalacjiLokalnej(
                    "za_malo_pamieci",
                    f"Model MLX nie uruchomił się w pamięci tego Maca ({k['kontekst']} tokenów). "
                    "Wybierz mniejszy model albo niższą kwantyzację. Szczegóły w dzienniku mlx-server.log.",
                    f"The MLX model did not start in this Mac's memory ({k['kontekst']} tokens). "
                    "Pick a smaller model or lower quantization. Details in mlx-server.log.",
                ) from None
    raise BladInstalacjiLokalnej("start_serwera", "Brak ustawień MLX do próby.", "No MLX settings to try.")


def _zainstaluj_mlx(
    u: Uklad,
    app: Path,
    plan: dict[str, Any],
    sprzet: Sprzet,
    *,
    domyslny: bool,
    pasek: bool,
    zglos: Callable[..., None],
    uruchom_serwer: bool,
) -> dict[str, Any]:
    if not plan.get("mozliwy"):
        raise BladInstalacjiLokalnej("mlx_tylko_apple_silicon", plan["powod"], plan["powod_en"])

    m_wpis = plan["m_wpis"]
    mid = str(plan["model"]["id"])
    nazwa_mod = str(plan["model"]["nazwa"])
    razem_mod = sum(int(x["rozmiar"]) for x in plan["pliki_modelu"])
    razem_b = int(plan["pobranie_bajty"]) or razem_mod
    baza_b = max(0, razem_b - razem_mod)

    zglos("silnik", "Przygotowuję środowisko MLX (mlx-lm)…", "Preparing MLX runtime (mlx-lm)…", 0, razem_b)
    python_mlx = _zapewnij_venv_mlx(u, app, sprzet, pasek=pasek)
    zglos("model", f"Pobieram model {nazwa_mod}…", f"Downloading model {nazwa_mod}…", baza_b, razem_b)

    opis_mod = (f"Pobieram model {nazwa_mod}…", f"Downloading model {nazwa_mod}…")
    cb_mod = _pliki_z_postepem(zglos, "model", lambda _nm: opis_mod, baza_b, razem_b)
    kat_baza = pobierz_model_mlx(mid, m_wpis, u.jarvo_dane / "models", pasek=pasek, postep=cb_mod)
    podkat = str(plan["model"].get("podkatalog") or "")
    kat_modelu = (kat_baza / podkat) if podkat else kat_baza
    if not (kat_modelu / "config.json").is_file():
        raise BladInstalacjiLokalnej("brak_pliku_modelu", "Brak pliku config.json modelu MLX.",
                                     "Missing MLX model config.json file.")

    try:
        cfg_dysk = json.loads((kat_modelu / "config.json").read_text(encoding="utf-8"))
    except (OSError, ValueError):
        cfg_dysk = {}
    meta_dysk = metadane_mlx(cfg_dysk) or dict(plan["model"].get("meta") or {})
    rozm_wag = sum(f.stat().st_size for f in kat_modelu.glob("*.safetensors") if f.is_file())
    if rozm_wag <= 0:
        rozm_wag = int(plan["wybrana_kwantyzacja"]["rozmiar_modelu"])
    kandydaci = kandydaci_okna_mlx(meta_dysk, rozm_wag, sprzet)
    okno_treningu = int(meta_dysk.get("okno_treningu") or plan["model"].get("okno_treningu") or 0)

    log_plik = sciezka_logu_serwera(u, silnik="mlx")
    log_plik.parent.mkdir(parents=True, exist_ok=True)
    port = int(plan.get("port") or PORT_MLX)
    if uruchom_serwer:
        zatrzymaj_poprzedni_serwer(u)
        port = wybierz_wolny_port(PORT_MLX)
    adres = f"http://{HOST}:{port}/v1"

    stan_u: dict[str, Any] = {
        "wlaczony": False,
        "silnik": "mlx",
        "wersja": WERSJA_MLX_LM,
        "backend": "mlx",
        "binarka": str(python_mlx),
        "katalog": str(kat_modelu),
        "log_plik": str(log_plik),
        "argv": polecenie_serwera_mlx(
            python_mlx, kat_modelu, list(kandydaci[0]["flagi"]), host=HOST, port=port, app=app,
        ),
        "host": HOST,
        "port": port,
        "adres": adres,
        "model_id": mid,
        "model_api_id": str(kat_modelu.resolve()),
        "nazwa": nazwa_mod,
        "kontekst": int(kandydaci[0]["kontekst"]),
        "okno_treningu": okno_treningu,
        "kv": str(kandydaci[0]["kv"]),
        "hf": plan["model"].get("repo_id", ""),
        "kwantyzacja": plan["model"].get("kwantyzacja", ""),
    }

    lista: dict[str, dict] = {}
    usluga_opis = "zapisana"
    if not uruchom_serwer:
        zapisz_stan_uslugi(u, {**stan_u, "wlaczony": True, "nadzor": "nadzorca"})
    else:
        zglos("uruchamianie", f"Uruchamiam {nazwa_mod} (MLX) na porcie {port}…",
              f"Starting {nazwa_mod} (MLX) on port {port}…", razem_b, razem_b)
        limit = limit_startu_s(rozm_wag)
        proc, argv, ustawienie, lista = uruchom_z_doborem_okna_mlx(
            u, python_mlx, kat_modelu, kandydaci, port=port, limit_s=limit,
            limit_proby_s=max(LIMIT_PROBY_ODPOWIEDZI_S, limit), app=app,
        )
        model_api = next(iter(lista), str(kat_modelu.resolve()))
        stan_u.update({
            "argv": argv,
            "kontekst": int(ustawienie["kontekst"]),
            "kv": str(ustawienie["kv"]),
            "kv_rezerwa": str(ustawienie["kv"]) == "f16",
            "model_api_id": model_api,
            "wlaczony": True,
            "nadzor": "nadzorca",
        })
        usluga_opis = "nadzorca"
        przejmie_nadzorca = _nadzorca_pilnuje_llamy(u)
        if przejmie_nadzorca:
            _zakoncz_proces(proc)
            logi_od_przej = migawka_logow_serwera(u, log_plik)
            zapisz_stan_uslugi(u, stan_u)
            lista = _czekaj_na_serwer(adres, None, limit_s=min(limit, 45.0), argv=argv)
            sprawdz_odpowiedz_serwera(
                adres, next(iter(lista), model_api),
                timeout=max(LIMIT_PROBY_ODPOWIEDZI_S, limit), logi_od=logi_od_przej, max_tokens=16,
            )
        else:
            _zapisz_probe(u, stan_u, proc)

    zglos("podpinanie", "Podpinam model MLX do Jarva…", "Connecting the MLX model to Jarvo…", razem_b, razem_b)
    domyslny_id = stan_u["model_api_id"]
    lista = {m: {"context_length": int(stan_u["kontekst"])} for m in (lista or {domyslny_id: {}})}
    wynik_wlacz = local_ai.wlacz(u, adres, nazwa=nazwa_mod, lista=lista, domyslny=domyslny)
    zglos("gotowe", f"Gotowe: {nazwa_mod} działa.", f"Ready: {nazwa_mod} is running.", razem_b, razem_b)
    rm_pl, rm_en = _format_rozmiar(rozm_wag or razem_mod)
    return {
        "ok": True, "silnik": "mlx", "format": "mlx", "adres": adres,
        "model": nazwa_mod, "model_id": next(iter(lista), domyslny_id),
        "nazwa_pelna": plan["model"].get("nazwa_pelna") or nazwa_mod,
        "kwantyzacja": plan["model"].get("kwantyzacja", ""),
        "rozmiar": rozm_wag or razem_mod, "rozmiar_tekst": rm_pl, "rozmiar_tekst_en": rm_en,
        "kontekst": int(stan_u["kontekst"]), "okno_treningu": okno_treningu,
        "modele": list(lista), "usluga": usluga_opis, "restart": wynik_wlacz.get("restart"),
        "domyslny": domyslny, "argv": stan_u["argv"],
    }


def _scal_katalog(zrodlo: Path, cel: Path) -> None:
    """Kopiuje pliki bibliotek (np. `cudart`) obok binarki `llama-server`."""
    for p in zrodlo.rglob("*"):
        if not p.is_file() or p.name == ".jarvo-suma":
            continue
        dst = cel / p.name
        if not dst.exists() or dst.stat().st_size != p.stat().st_size:
            shutil.copy2(p, dst)


# ----------------------------------------------------------------------------------------------- pełna instalacja

def _blad_pobierania(e: Exception) -> BladInstalacjiLokalnej:
    return BladInstalacjiLokalnej("blad_pobierania", str(e), angielski.opis(str(e)))


def _pliki_z_postepem(zglos: Callable[..., None], etap: str, opis: Callable[[str], tuple[str, str]], baza: int,
                      razem: int) -> Callable[[int, int, str], None]:
    """Postęp pobieracza → `zglos`. Pierwsze zgłoszenie każdego pliku (`start`) mówi, ile było już na dysku: panel nie
    liczy tego do prędkości, więc wznowienie dużego modelu nie pokazuje gigabajtów na sekundę."""
    ostatni = ""

    def postep(mam: int, _razem_pliku: int, nazwa: str) -> None:
        nonlocal ostatni
        start, ostatni = nazwa != ostatni, nazwa
        zglos(etap, *opis(nazwa), baza + mam, razem, start=start)
    return postep


def _zapisz_probe(u: Uklad, stan: dict[str, Any], proc: subprocess.Popen) -> None:
    """Do zakończenia zapisu tylko instalator zna proces próby, a poprzedni stan może wskazywać inny port."""
    try:
        zapisz_stan_uslugi(u, stan)
    except BaseException:
        _zakoncz_proces(proc)
        raise


def _przywroc_poprzedni(u: Uklad, stary: dict[str, Any], *, uruchom: bool) -> None:
    """Nieudana instalacja nie zostawia właściciela bez modelu, który działał: nowy serwer się zatrzymuje, wraca
    zapisana usługa i jej serwer. `uruchom=False` (przerwanie): start zlecony bez czekania na wczytanie modelu."""
    obecny = wczytaj_stan_uslugi(u)
    if obecny == stary:
        return
    if not stary.get("wlaczony"):
        # Także przy pierwszej instalacji nie zostawiaj nieweryfikowanej próby w autostarcie.
        try:
            if obecny.get("wlaczony"):
                zatrzymaj_poprzedni_serwer(u)
        except (BladInstalacjiLokalnej, OSError):
            pass
        finally:
            if stary:
                zapisz_stan_uslugi(u, stary)
            else:
                sciezka_stanu_uslugi(u).unlink(missing_ok=True)
        return
    wrocil = False
    try:
        zatrzymaj_poprzedni_serwer(u)                    # stan mówi jeszcze o nowym, więc to on się zatrzymuje
        zapisz_stan_uslugi(u, stary)
        wrocil = True
        if uruchom:
            uruchom_zainstalowany(u)
        else:
            _zlec_start(u, stary)
    except (BladInstalacjiLokalnej, OSError):
        pass
    finally:                                             # także po drugim Ctrl+C
        if not wrocil or not wczytaj_stan_uslugi(u).get("wlaczony"):
            zapisz_stan_uslugi(u, stary)


def zainstaluj(u: Uklad, app: Path, **opcje: Any) -> dict[str, Any]:
    """Pełna instalacja modelu (`_zainstaluj`). Gdy się nie uda, a działał już inny model, wraca poprzedni; nowy zostaje
    tylko wtedy, gdy jego serwer działa, a nie wyszło dopiero podpięcie do agentów."""
    stary, podpiety = wczytaj_stan_uslugi(u), local_ai.ustawienie(u)
    try:
        return _zainstaluj(u, app, **opcje)
    except BaseException as e:
        teraz = local_ai.ustawienie(u)
        if not teraz or teraz == podpiety:
            _przywroc_poprzedni(u, stary, uruchom=isinstance(e, Exception))
        raise


def _zainstaluj(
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
        if plan.get("silnik") == "mlx":
            return _zainstaluj_mlx(
                u, app, plan, sprzet_eff,
                domyslny=domyslny, pasek=pasek, zglos=zglos, uruchom_serwer=uruchom_serwer,
            )
        m_wpis = plan["m_wpis"]
    else:
        plan = plan_instalacji(app, sprzet_eff, model_id=model_id, u=u)
        if not plan["mozliwy"]:
            raise BladInstalacjiLokalnej("za_slaby_sprzet", plan["powod"], plan["powod_en"])
        m_wpis = manifest.modele(app)[plan["model"]["id"]]
    if uruchom_serwer:
        odmow_zajetego_portu(u)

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
        cb = _pliki_z_postepem(zglos, "silnik",
                               lambda nm: (f"Pobieram silnik ({nm})…", f"Downloading engine ({nm})…"), baza_b, razem_b)
        try:
            kat = pobieracz.zainstaluj(nazwa_p, wersja_p, plik_p, u.program / "narzedzia", pobrane_kat,
                                       pasek=pasek, usun_archiwum=True, postep=cb)
        except pobieracz.BladPobierania as e:
            raise _blad_pobierania(e) from None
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
        opis_mod = (f"Pobieram model {b_plan['model']['nazwa']}…", f"Downloading model {b_plan['model']['nazwa']}…")
        cb_mod = _pliki_z_postepem(zglos, "model", lambda _nm: opis_mod, b_baza, b_razem)
        try:
            modele.zainstaluj(b_mid, b_wpis, u.jarvo_dane / "models", log=lambda _s: None, pasek=pasek, postep=cb_mod)
        except modele.BladModelu as e:
            raise _blad_pobierania(e) from None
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
        "wlaczony": False, "silnik": "llama", "wersja": WERSJA_LLAMA, "backend": plan["backend"],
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
        odmow_zajetego_portu(u)                 # pobieranie trwa godzinami: port mógł w tym czasie zająć ktoś inny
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
                    lista = _czekaj_na_serwer(ADRES, None, limit_s=limit, argv=argv)
                    sprawdz_odpowiedz_serwera(ADRES, next(iter(lista), mid), logi_od=logi_od_przej)
                else:                                        # bez szyny użytkownika: serwer w tle, nadzorca po restarcie
                    zapisz_stan_uslugi(u, stan_u)
                    proc = _uruchom_proces_w_tle(u, argv, binarka.parent)
                    lista = _czekaj_na_serwer(ADRES, proc, limit_s=limit)
                    sprawdz_odpowiedz_serwera(ADRES, next(iter(lista), mid), proc=proc, logi_od=logi_od_przej)
            else:
                zapisz_stan_uslugi(u, stan_u)               # bramka usługi `llama`: nadzorca startuje ją w sekundę
                lista = _czekaj_na_serwer(ADRES, None, limit_s=limit, argv=argv)
                sprawdz_odpowiedz_serwera(ADRES, next(iter(lista), mid), logi_od=logi_od_przej)
        else:
            _zapisz_probe(u, stan_u, proc)
    argv = stan_u["argv"]

    zglos("podpinanie", "Podpinam model do Jarva…", "Connecting the model to Jarvo…", razem_b, razem_b)
    # okno wpisane wprost w konfiguracji dostawcy: Jarvo nie zgaduje go ze starej pamięci podręcznej
    lista = {m: {"context_length": int(stan_u["kontekst"]), "owned_by": "llamacpp"} for m in (lista or {mid: {}})}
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
    fa = _fa_wlaczone(argv)
    kandydaci = kandydaci_okna(meta_eff, rozmiar, sprzet_eff, ub=ub, fa=fa)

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
    typy_siatki = _TYPY_KV if _kv_kwant_dozwolony(meta_eff, fa=fa) else (("f16", 1.0),)
    for okno in okna:
        for kv, udzial in typy_siatki:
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


def kv_z_argv_mlx(argv: list[str]) -> str:
    """Typ pamięci KV z polecenia `mlx_lm server` (`--kv-bits 4|8`); bez flagi domyślnie `f16`."""
    try:
        bits = int(argv[argv.index("--kv-bits") + 1])
    except (ValueError, IndexError):
        return "f16"
    if bits <= 4:
        return "q4_0"
    if bits <= 8:
        return "q8_0"
    return "f16"


def bez_flag_okna_mlx(parametry: list[str]) -> list[str]:
    """Polecenie `mlx_lm server` bez flag kwantyzacji KV / kroku prefillu."""
    wynik, i = [], 0
    while i < len(parametry):
        if parametry[i] in _FLAGI_OKNA_MLX:
            i += 1 + _FLAGI_OKNA_MLX[parametry[i]]
            continue
        wynik.append(parametry[i])
        i += 1
    return wynik


def _prefill_step_z_argv(argv: list[str], domyslny: int = 2048) -> int:
    for i, a in enumerate(argv):
        if a == "--prefill-step-size" and i + 1 < len(argv):
            try:
                v = int(argv[i + 1])
                return v if v > 0 else domyslny
            except ValueError:
                return domyslny
        if a.startswith("--prefill-step-size="):
            try:
                v = int(a.split("=", 1)[1])
                return v if v > 0 else domyslny
            except ValueError:
                return domyslny
    return domyslny


def nastepny_lzejszy_kandydat_mlx(
    argv: list[str],
    stan: dict[str, Any] | None = None,
    sprzet: Sprzet | None = None,
) -> dict[str, Any] | None:
    """Kolejne, lżejsze ustawienie KV / kroku prefillu / okna dla `mlx_lm server` (nigdy poniżej KONTEKST_MIN)."""
    stan = stan or {}
    akt_kv = kv_z_argv_mlx(argv)
    akt_okno = max(int(stan.get("kontekst") or KONTEKST_MIN), KONTEKST_MIN)
    akt_step = _prefill_step_z_argv(argv, KROK_PREFILLU_MLX)      # bez flagi: domyślny krok jarvo/mlx_serwer.py

    if akt_kv == "f16":
        return {"kontekst": akt_okno, "kv": "q8_0", "flagi": ["--prompt-cache-size", "1", "--kv-bits", "8"]}
    if akt_kv == "q8_0":
        return {"kontekst": akt_okno, "kv": "q4_0", "flagi": ["--prompt-cache-size", "1", "--kv-bits", "4"]}
    if akt_okno > KONTEKST_MIN:
        mniejsze = [o for o in OKNA if o < akt_okno]
        nowe_okno = mniejsze[0] if mniejsze else KONTEKST_MIN
        return {"kontekst": nowe_okno, "kv": "q4_0", "flagi": ["--prompt-cache-size", "1", "--kv-bits", "4"]}
    if akt_step > 512:
        nowy_step = 1024 if akt_step > 1024 else 512
        return {"kontekst": akt_okno, "kv": "q4_0",
                "flagi": ["--prompt-cache-size", "1", "--kv-bits", "4", "--prefill-step-size", str(nowy_step)]}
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
    najwyżej raz na `cooldown_s`, domyślnie 10 min, chyba że `wymus=True`). Obsługuje zarówno `llama`, jak i `mlx`."""
    d = wczytaj_stan_uslugi(u)
    argv = [str(x) for x in d.get("argv") or []]
    if not argv:
        return None
    now = float(time.time() if teraz is None else teraz)
    ost = float(d.get("ostatnia_samonaprawa_ts") or 0.0)
    if not wymus and ost > 0.0 and (now - ost) < cooldown_s:
        return None
    silnik = str(d.get("silnik") or "llama")
    if silnik == "mlx":
        k = nastepny_lzejszy_kandydat_mlx(argv, d, sprzet=sprzet)
        if k is None:
            return None
        log_plik = Path(str(d.get("log_plik") or sciezka_logu_serwera(u, silnik="mlx")))
        log_plik.parent.mkdir(parents=True, exist_ok=True)
        nowe_argv = [*bez_flag_okna_mlx(argv), *k["flagi"]]
    else:
        k = nastepny_lzejszy_kandydat(argv, sprzet=sprzet)
        if k is None:
            return None
        log_plik = Path(str(d.get("log_plik") or sciezka_logu_serwera(u)))
        log_plik.parent.mkdir(parents=True, exist_ok=True)
        nowe_argv = [*bez_flag_okna(argv), *k["flagi"]]
        if "-ctv" in nowe_argv and "-fa" not in nowe_argv and "--flash-attn" not in nowe_argv:
            nowe_argv += ["-fa", "on"]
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
        "kv_rezerwa": silnik == "mlx" and str(k["kv"]) == "f16",
        "log_plik": str(log_plik),
        "ostatnia_samonaprawa_ts": now,
        "ostatnia_samonaprawa_powod": str(powod or "")[:200],
    }
    zapisz_stan_uslugi(u, nowy_stan)
    klucz_modelu = str(d.get("model_api_id") or d.get("model_id") or "")
    if klucz_modelu:
        ust = local_ai.ustawienie(u)
        if ust.get("wlaczony"):
            try:
                local_ai._zapisz(u, ust, {klucz_modelu: {"context_length": int(k["kontekst"])}})
            except Exception:
                pass
    return {"argv": nowe_argv, "kontekst": int(k["kontekst"]), "kv": k["kv"], "kandydat": k, "stan": nowy_stan}


def _zlec_start(u: Uklad, stan: dict[str, Any], *, poprzednie_argv: list[str] | None = None) -> str:
    """Start serwera z zapisanego `stan` usługi od nowa, bez czekania na wczytanie modelu: systemd, nadzorca albo proces
    w tle. Zwraca, kto go prowadzi."""
    argv = [str(x) for x in stan.get("argv") or []]
    silnik = str(stan.get("silnik") or "llama")
    binarka = Path(str(stan.get("binarka") or (argv[0] if argv else "")))
    katalog = Path(str(stan.get("katalog") or binarka.parent))
    nazwa = str(stan.get("nazwa") or stan.get("model_id") or "model lokalny")
    if silnik != "mlx" and stan.get("nadzor") == "systemd" and sys.platform == "linux" and shutil.which("systemctl"):
        ok_sd, _opis = _uruchom_systemd(u, argv, katalog, nazwa)
        if ok_sd:
            return "systemd"
    if _nadzorca_pilnuje_llamy(u):
        try:
            from . import nadzorca
            nadzorca.polacz(u).restart(nadzorca.LLAMA)
            return "nadzorca"
        except Exception:
            pass
    if poprzednie_argv is not None:               # przywracanie już zatrzymało próbę; samonaprawa jeszcze nie
        try:
            zatrzymaj_poprzedni_serwer(u, poprzednie_argv=poprzednie_argv)
        finally:
            zapisz_stan_uslugi(u, {**stan, "wlaczony": True})
    log_p = Path(str(stan.get("log_plik"))) if stan.get("log_plik") else None
    _uruchom_proces_w_tle(u, argv, katalog, silnik=silnik, log_plik=log_p)
    return "proces"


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
    poprzednie_argv = wczytaj_stan_uslugi(u).get("argv")
    zmiana = obniz_kandydata_w_stanie(u, powod=powod, sprzet=sprzet, teraz=teraz, cooldown_s=cooldown_s)
    if zmiana is None:
        return None
    return {**zmiana, "usluga": _zlec_start(u, zmiana["stan"], poprzednie_argv=poprzednie_argv)}


def mlx_czyta(log_plik: Path, *, ogon_b: int = 65536) -> bool:
    """Czy `mlx_lm server` jest w trakcie czytania promptu: ostatni wpis postępu `a/b` ma `a < b` i po nim serwer
    nie startował od nowa."""
    try:
        with open(log_plik, "rb") as f:
            f.seek(max(0, f.seek(0, 2) - ogon_b))
            ogon = f.read()
    except OSError:
        return False
    ostatni = None
    for m in re.finditer(rb"Prompt processing progress:\s*(\d+)\s*/\s*(\d+)|Starting httpd", ogon):
        ostatni = m
    return bool(ostatni and ostatni.group(1) is not None and int(ostatni.group(1)) < int(ostatni.group(2)))


def _mtime_bezpiecznie(p: Path) -> float:
    try:
        return p.stat().st_mtime
    except OSError:
        return -1.0


def _aktywny_log_mlx(u: Uklad, stan: dict[str, Any]) -> Path | None:
    """Aktywny plik dziennika MLX: pod nadzorcą stdout/stderr idzie do `<logi>/llama.log`, poza nadzorcą do
    `stan['log_plik']` (`<stan>/logs/mlx-server.log`). Gdy istnieją oba, wygrywa świeższy."""
    kandydaci: list[Path] = [u.logi / "llama.log"]
    if stan.get("log_plik"):
        p = Path(str(stan["log_plik"]))
        if p not in kandydaci:
            kandydaci.append(p)
    istniejace = [p for p in kandydaci if p.is_file()]
    if not istniejace:
        return None
    if len(istniejace) == 1:
        return istniejace[0]
    return max(istniejace, key=_mtime_bezpiecznie)


def przerwij_czytanie_mlx(u: Uklad) -> bool:
    """Stop tury na modelu MLX w trakcie czytania promptu: `mlx_lm server` nie przerywa wczytywania po rozłączeniu
    klienta (11.12 Mac M1: po Stopie czytał dalej 37 908 tokenów, Mac w swapie), więc nadzorca restartuje usługę
    (ok. 5 s, wagi wracają przy następnym pytaniu). True = restart zlecony."""
    stan = wczytaj_stan_uslugi(u)
    if str(stan.get("silnik") or "") != "mlx":
        return False
    log_plik = _aktywny_log_mlx(u, stan)
    if log_plik is None or not mlx_czyta(log_plik):
        return False
    if not _nadzorca_pilnuje_llamy(u):
        return False
    from . import nadzorca
    nadzorca.polacz(u).restart(nadzorca.LLAMA)
    return True


def _katalog_hf_mlx(u: Uklad) -> Path:
    """`HF_HOME` serwera MLX z istniejącym `hub/`: `mlx_lm server` w `GET /v1/models` woła `scan_cache_dir()`, które bez
    tego katalogu rzuca `CacheNotFound` (10.12 na Macu: 500 na /v1/models i start „nie odpowiedział w 45 s”)."""
    k = u.cache / "hf"
    (k / "hub").mkdir(parents=True, exist_ok=True)
    return k


def _czy_stary_modul_mlx(argv: list[str]) -> bool:
    """Czy polecenie MLX używa starego `-m mlx_lm server` albo `-m mlx_lm.server`."""
    return "-m" in argv and ("mlx_lm" in argv or "mlx_lm.server" in argv)


def _czy_stare_polecenie_mlx(argv: list[str], *, app: Path | str | None = None) -> bool:
    """Czy polecenie serwera MLX używa starego `-m mlx_lm server` albo nieaktualnej ścieżki `mlx_serwer.py`."""
    if not argv:
        return False
    if _czy_stary_modul_mlx(argv):
        return True
    return str(sciezka_serwera_mlx(app)) not in argv


def _podmien_uruchamiacz_mlx(argv: list[str], *, app: Path | str | None = None) -> list[str]:
    """Zamienia stare `-m mlx_lm server`, `-m mlx_lm.server` albo starą ścieżkę `mlx_serwer.py` na bieżący uruchamiacz
    `python -u <app>/jarvo/mlx_serwer.py`, zachowując wszystkie flagi serwera."""
    if not argv:
        return []
    skrypt = str(sciezka_serwera_mlx(app))
    reszta: list[str] = []
    i = 1
    while i < len(argv):
        if argv[i] == "-u" and i <= 2 and not reszta:
            i += 1
            continue
        if argv[i] == "-m" and i + 2 < len(argv) and argv[i + 1] == "mlx_lm" and argv[i + 2] == "server":
            i += 3
            continue
        if argv[i] == "-m" and i + 1 < len(argv) and argv[i + 1] == "mlx_lm.server":
            i += 2
            continue
        if not reszta and Path(argv[i]).name == "mlx_serwer.py":
            i += 1
            continue
        reszta.append(argv[i])
        i += 1
    return [argv[0], "-u", skrypt, *reszta]


def _zachowac_dobrane_mlx(d: dict[str, Any], argv: list[str]) -> bool:
    """Czy ustawienie okna/KV/kroku w `argv` pochodzi z celowego fallbacku lub samonaprawy i nie wolno go resetować."""
    if _czy_stary_modul_mlx(argv):
        return False
    if _prefill_step_z_argv(argv) == 128:
        return False
    return bool(d.get("ostatnia_samonaprawa_ts") or d.get("kv_rezerwa"))


def _wymaga_przeliczenia_mlx(d: dict[str, Any], argv: list[str]) -> bool:
    """Czy zapisane ustawienie MLX wymaga przejścia na `jarvo/mlx_serwer.py` i domyślne KV q4 z największym oknem."""
    if not argv:
        return False
    if _czy_stare_polecenie_mlx(argv):
        return True
    if kv_z_argv_mlx(argv) == "f16" and not _zachowac_dobrane_mlx(d, argv):
        return True
    if "--prefill-step-size" in argv:
        # Krok 128 pochodzi z obejścia 2f43994c; krok 1024/512 po samonaprawie (ostatnia_samonaprawa_ts) zostawiamy.
        return _prefill_step_z_argv(argv) == 128 or not d.get("ostatnia_samonaprawa_ts")
    return False


def _przelicz_okno_mlx(u: Uklad, d: dict[str, Any], argv: list[str]) -> tuple[dict[str, Any], list[str]]:
    """Przelicza stare ustawienie MLX (`-m mlx_lm server`, KV f16 albo `--prefill-step-size`) na nowy uruchamiacz
    `jarvo/mlx_serwer.py` i wybór z `kandydaci_okna_mlx` (domyślnie KV q4 i największe mieszczące się okno); zapisuje
    stan w `<stan>/llama-server.json` oraz okno w dostawcy `local-ai`. Po aktualizacji aplikacji (`jarvo update`)
    zachowuje okno/KV/krok wybrane wcześniej przez samonaprawę lub fallback."""
    baza_argv = _podmien_uruchamiacz_mlx(argv)
    if _zachowac_dobrane_mlx(d, argv):
        if baza_argv != argv:
            d = {**d, "argv": baza_argv}
            zapisz_stan_uslugi(u, d)
        return d, baza_argv
    kat = Path(str(d.get("katalog") or ""))
    meta: dict[str, Any] = {}
    rozm = 0
    try:
        meta = metadane_mlx(json.loads((kat / "config.json").read_text(encoding="utf-8")))
        rozm = sum(f.stat().st_size for f in kat.glob("*.safetensors") if f.is_file())
    except (OSError, ValueError):
        meta, rozm = {}, 0
    if not meta or rozm <= 0:
        if baza_argv != argv:
            d = {**d, "argv": baza_argv}
            zapisz_stan_uslugi(u, d)
        return d, baza_argv
    k = kandydaci_okna_mlx(meta, rozm, wykryj_sprzet())[0]
    nowe_argv = [*bez_flag_okna_mlx(baza_argv), *k["flagi"]]
    nowy_stan = {**d, "argv": nowe_argv, "kontekst": int(k["kontekst"]), "kv": str(k["kv"]),
                 "kv_rezerwa": str(k["kv"]) == "f16"}
    zmiana = (
        nowe_argv != argv
        or int(d.get("kontekst") or 0) != int(k["kontekst"])
        or str(d.get("kv") or "") != str(k["kv"])
    )
    if zmiana:
        zapisz_stan_uslugi(u, nowy_stan)
        if nowy_stan.get("model_api_id") or nowy_stan.get("model_id"):
            ust = local_ai.ustawienie(u)
            if ust.get("wlaczony"):
                klucz = str(nowy_stan.get("model_api_id") or nowy_stan["model_id"])
                try:
                    local_ai._zapisz(u, ust, {klucz: {"context_length": int(k["kontekst"])}})
                except Exception:
                    pass
    return nowy_stan, nowe_argv


def _dopasuj_kopie_wag(d: dict, argv: list[str]) -> list[str]:
    """Także po aktualizacji: zachowaj wybrane okno i typ KV, również po wcześniejszej samonaprawie."""
    if d.get("wersja") != WERSJA_LLAMA or "-ngl" not in argv or any(
            x in argv for x in ("--no-repack", "-nr", "--repack")):
        return argv
    i = argv.index("-ngl") + 1
    if i >= len(argv) or argv[i] != "0":
        return argv
    okno, kv = okno_z_argv(argv), kv_z_argv(argv)
    model, rozmiar = _rozmiar_modelu_z_argv(argv)
    if not model or not rozmiar or not okno or kv not in _UDZIAL_KV:
        return argv
    ram = _ram_gb({"win32": "windows", "darwin": "macos"}.get(sys.platform, "linux"))
    gib = rozmiar / 1024 ** 3
    if ram and 2 * gib + pamiec_kv_gib(metadane_gguf(model), okno, _UDZIAL_KV[kv], gib) + 0.5 > ram * 0.70:
        return [*argv, "--no-repack"]
    return argv


def przygotuj_usluge(u: Uklad) -> dict[str, Any]:
    """Polecenie usługi `llama` tuż przed startem przez nadzorcę: `{argv, katalog, silnik, env}` z
    `<stan>/llama-server.json`. Dla `silnik == "mlx"` przechodzi ze starego uruchamiacza/ustawień na
    `jarvo/mlx_serwer.py` z KV q4 oraz ustawia `HF_HOME`, `HF_HUB_OFFLINE=1` i `PYTHONUNBUFFERED=1`;
    dla `llama` pilnuje okna `>= KONTEKST_MIN`."""
    d = wczytaj_stan_uslugi(u)
    argv = [str(x) for x in d.get("argv") or []]
    silnik = str(d.get("silnik") or "llama")
    if silnik == "mlx":
        if _wymaga_przeliczenia_mlx(d, argv):
            d, argv = _przelicz_okno_mlx(u, d, argv)
        return {
            "argv": argv,
            "katalog": str(d.get("katalog") or (Path(argv[0]).parent if argv else "")),
            "silnik": "mlx",
            "env": {"HF_HOME": str(_katalog_hf_mlx(u)), "HF_HUB_OFFLINE": "1", "PYTHONUNBUFFERED": "1"},
        }
    if 0 < okno_z_argv(argv) < KONTEKST_MIN and "-m" in argv:
        model, rozmiar = _rozmiar_modelu_z_argv(argv)
        meta = metadane_gguf(model) if model is not None else {}
        k = kandydaci_okna(meta, rozmiar, wykryj_sprzet(), ub=ub_z_argv(argv), fa=_fa_wlaczone(argv))[0]
        argv = [*bez_flag_okna(argv), *k["flagi"]]
        if "-ctv" in argv and "-fa" not in argv and "--flash-attn" not in argv:
            argv += ["-fa", "on"]
        if "--metrics" not in argv:
            argv.append("--metrics")
        if "-fit" not in argv and "--fit" not in argv:
            argv += ["-fit", "off"]
        log_plik = sciezka_logu_serwera(u)
        log_plik.parent.mkdir(parents=True, exist_ok=True)
        if "--log-file" not in argv:
            argv += ["--log-file", str(log_plik)]
        d = {**d, "argv": argv, "kontekst": k["kontekst"], "kv": k["kv"],
             "log_plik": str(log_plik), "nadzor": "nadzorca"}
        try:
            zatrzymaj_poprzedni_serwer(u)
        finally:
            zapisz_stan_uslugi(u, d)
        if d.get("model_id"):
            ust = local_ai.ustawienie(u)
            if ust.get("wlaczony"):
                try:
                    local_ai._zapisz(u, ust, {str(d["model_id"]): {"context_length": int(k["kontekst"])}})
                except Exception:
                    pass
    return {"argv": _dopasuj_kopie_wag(d, argv), "katalog": str(d.get("katalog") or (Path(argv[0]).parent if argv else "")),
            "silnik": "llama", "env": {}}


def uruchom_zainstalowany(u: Uklad, *, limit_s: float = 90.0,
                          limit_proby_s: float = LIMIT_PROBY_ODPOWIEDZI_S) -> dict[str, Any]:
    """Uruchamia zapisany w `<stan>/llama-server.json` lokalny serwer modelu (`llama` albo `mlx`), albo restartuje z
    lżejszym oknem/KV, gdy działający serwer nie przechodzi próbnej odpowiedzi `POST /v1/chat/completions`."""
    d = wczytaj_stan_uslugi(u)
    argv = [str(x) for x in d.get("argv") or []]
    silnik = str(d.get("silnik") or "llama")
    binarka = Path(str(d.get("binarka") or (argv[0] if argv else "")))
    if not argv or not binarka.is_file():
        raise BladInstalacjiLokalnej(
            "brak_instalacji",
            "Na tym komputerze nie ma jeszcze zainstalowanego modelu lokalnego.",
            "No local model is installed on this computer yet.",
        )
    port = int(d.get("port") or PORT)
    adres = f"http://{HOST}:{port}/v1"
    if d.get("adres") and str(d["adres"]).rstrip("/") != adres:
        raise BladInstalacjiLokalnej(
            "brak_instalacji", "Zapisany adres serwera nie zgadza się z portem usługi.",
            "The saved server address does not match the service port.")
    nazwa = str(d.get("nazwa") or d.get("model_id") or "model lokalny")
    log_plik = Path(str(d.get("log_plik") or sciezka_logu_serwera(u, silnik=silnik)))
    log_plik.parent.mkdir(parents=True, exist_ok=True)
    max_tok = 16 if silnik == "mlx" else 1
    # Nie pytamy nieznanego serwera nawet o listę modeli.
    juz = local_ai.modele(adres, czas=1.5) if odmow_zajetego_portu(u, port) else {}
    if juz:
        try:
            sprawdz_odpowiedz_serwera(adres, next(iter(juz)), timeout=limit_proby_s, max_tokens=max_tok)
            _potwierdz_serwer(port, argv)
            return {"ok": True, "juz_dzialal": True, "adres": adres, "silnik": silnik,
                    "model": d.get("nazwa") or d.get("model_id") or next(iter(juz))}
        except BladInstalacjiLokalnej as e:
            if e.kod != "za_malo_pamieci":
                raise
            zatrzymaj_poprzedni_serwer(u)
            obniz_kandydata_w_stanie(u, powod=e.komunikat, wymus=True)
            d = wczytaj_stan_uslugi(u)
            argv = [str(x) for x in d.get("argv") or []]

    byl_wlaczony = bool(d.get("wlaczony"))
    for _proba in range(10):
        if silnik != "mlx":
            argv = _dopasuj_kopie_wag(d, argv)
        if silnik != "mlx" and "--log-file" not in argv:
            argv = [*argv, "--log-file", str(log_plik)]
        katalog = Path(str(d.get("katalog") or binarka.parent))
        stan_u = {**d, "argv": argv, "log_plik": str(log_plik), "wlaczony": True}
        logi_od = migawka_logow_serwera(u, log_plik)
        proc: subprocess.Popen | None = None
        usluga_opis = "proces"
        try:
            if silnik != "mlx" and d.get("nadzor") == "systemd" and sys.platform == "linux" and shutil.which("systemctl"):
                ok_sd, opis = _uruchom_systemd(u, argv, katalog, nazwa)
                if ok_sd:
                    usluga_opis = opis
                    zapisz_stan_uslugi(u, stan_u)
                    lista = _czekaj_na_serwer(adres, None, limit_s=limit_s, argv=argv)
                    sprawdz_odpowiedz_serwera(adres, next(iter(lista), nazwa), timeout=limit_proby_s,
                                              logi_od=logi_od, max_tokens=max_tok)
                    return {"ok": True, "juz_dzialal": False, "adres": adres, "silnik": silnik,
                            "model": nazwa, "usluga": usluga_opis}
            if _nadzorca_pilnuje_llamy(u):
                usluga_opis = "nadzorca"
                stan_u["nadzor"] = "nadzorca"
                zapisz_stan_uslugi(u, stan_u)
                lista = _czekaj_na_serwer(adres, None, limit_s=limit_s, argv=argv)
                sprawdz_odpowiedz_serwera(adres, next(iter(lista), nazwa), timeout=limit_proby_s,
                                          logi_od=logi_od, max_tokens=max_tok)
                return {"ok": True, "juz_dzialal": False, "adres": adres, "silnik": silnik,
                        "model": nazwa, "usluga": usluga_opis}
            zapisz_stan_uslugi(u, stan_u)
            proc = _uruchom_proces_w_tle(u, argv, katalog, silnik=silnik,
                                         log_plik=log_plik if silnik == "mlx" else None)
            lista = _czekaj_na_serwer(adres, proc, limit_s=limit_s)
            sprawdz_odpowiedz_serwera(adres, next(iter(lista), nazwa), timeout=limit_proby_s, proc=proc,
                                      logi_od=logi_od, max_tokens=max_tok)
            return {"ok": True, "juz_dzialal": False, "adres": adres, "silnik": silnik,
                    "model": nazwa, "usluga": usluga_opis}
        except BaseException as e:
            _zakoncz_proces(proc)
            if usluga_opis != "proces":
                try:
                    zatrzymaj_poprzedni_serwer(u)
                except BladInstalacjiLokalnej:
                    pass
            elif not byl_wlaczony:
                zapisz_stan_uslugi(u, {**stan_u, "wlaczony": False})
            if not isinstance(e, BladInstalacjiLokalnej) or e.kod not in ("za_malo_pamieci", "serwer_padl"):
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
    silnik: str = "llama",
) -> tuple[bool, str]:
    """Sprawdza gotowość usługi `llama` nadzorcy (`llama-server` albo `mlx_lm`): `(gotowa, blad_pamieci)`.
    Gdy `sprawdz_odpowiedz=True` (pierwsze sprawdzenie po starcie), wysyła `POST /v1/chat/completions`
    i czyta dzienniki od startu; potem wystarcza `/v1/models` i skan logów."""
    blad_log = blad_pamieci_w_logach(logi_od)
    if blad_log:
        return False, blad_log
    lista = local_ai.modele(adres, czas=1.5)
    if not lista:
        return False, ""
    if not sprawdz_odpowiedz:
        return True, ""
    try:
        sprawdz_odpowiedz_serwera(
            adres, next(iter(lista)), timeout=timeout_proby, logi_od=logi_od,
            max_tokens=16 if silnik == "mlx" else 1,
        )
        return True, ""
    except BladInstalacjiLokalnej as e:
        if e.kod == "za_malo_pamieci":
            return False, e.komunikat
        return False, ""
