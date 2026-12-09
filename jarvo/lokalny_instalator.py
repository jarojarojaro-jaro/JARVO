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
4. Uruchamia `llama-server` zawsze z `--host 127.0.0.1 --port 8080` jako usługę Jarva (Linux: `systemd --user`
   z `Restart=on-failure`; Windows/macOS: nadzorca Jarva `jarvo/nadzorca.py` z restartem po awarii i startem
   przy logowaniu). Na Windows rozpoznaje blokadę Inteligentnej kontroli aplikacji (`0xc0e90002`, WinError 4551).
5. Podpina model przez `jarvo/local_ai.wlacz` (bez drugiego mechanizmu obok `providers.local-ai`).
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

    def slownik(self) -> dict[str, Any]:
        return {
            "system": self.system, "arch": self.arch, "platforma": self.platforma,
            "ram_gb": round(self.ram_gb, 1), "gpu_typ": self.gpu_typ,
            "gpu_nazwa": self.gpu_nazwa, "vram_gb": round(self.vram_gb, 1),
            "sterownik": self.sterownik,
        }


# Parametry modeli lokalnych (klucz = nazwa w `vendor/natywne.yaml` sekcji `modele`)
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
        "kontekst": 32768,
        "min_vram_gb": 6.0,
        "min_ram_gb": 12.0,
        "min_apple_ram_gb": 16.0,
    },
    "qwen3-4b": {
        "nazwa": "Qwen3 4B",
        "nazwa_pelna": "Qwen3 4B (Q4_K_M)",
        "glowny_plik": "Qwen3-4B-Q4_K_M.gguf",
        "kontekst": 16384,
        "min_vram_gb": 4.0,
        "min_ram_gb": 8.0,
        "min_apple_ram_gb": 8.0,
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
        return Sprzet(sys_s, arch_s, plat, ram, "apple", "Apple Silicon", round(ram * 0.75, 1))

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
    """Flagi uruchomienia `llama-server` dobrane do modelu i sprzętu."""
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
        return ["-ngl", "99", "-c", "32768", "-fa", "on", "-ctk", "q8_0", "-ctv", "q8_0",
                "-np", "1", "--jinja", "--temp", "0.6", "--top-p", "0.95", "--top-k", "20", "--min-p", "0.0"]
    # qwen3-4b (mała karta 4 GB albo CPU)
    ngl = "99" if (sprzet.gpu_typ != "brak" and sprzet.vram_gb >= 3.5) else "0"
    return ["-ngl", ngl, "-c", "16384", "-fa", "on", "-np", "1", "--jinja",
            "--temp", "0.6", "--top-p", "0.95", "--top-k", "20", "--min-p", "0.0"]


def dobierz_model(sprzet: Sprzet, wymuszony: str = "") -> str | None:
    """Identyfikator modelu z `KATALOG_MODELI` albo None, gdy sprzęt jest za słaby."""
    if wymuszony:
        if wymuszony not in KATALOG_MODELI:
            raise BladInstalacjiLokalnej("nieznany_model",
                                         f"Nie znam modelu lokalnego {wymuszony}. Dostępne: {', '.join(KATALOG_MODELI)}.")
        return wymuszony
    if sprzet.gpu_typ == "apple":
        # pliki Qwen4 35B mają 28 GB, a Metal daje karcie ok. 3/4 pamięci wspólnej: mieści się dopiero od 48 GB
        if sprzet.ram_gb >= 46.0:
            return "qwen4-35b-a3b"
        if sprzet.ram_gb >= 15.0:
            return "qwen3-8b"
        if sprzet.ram_gb >= 7.5:
            return "qwen3-4b"
        return None
    if sprzet.gpu_typ != "brak":
        if sprzet.vram_gb >= 11.0 and sprzet.ram_gb >= 30.0:
            return "qwen4-35b-a3b"
        if sprzet.vram_gb >= 5.5 and sprzet.ram_gb >= 11.0:
            return "qwen3-8b"
        if sprzet.vram_gb >= 3.5 and sprzet.ram_gb >= 7.5:
            return "qwen3-4b"
    if sprzet.ram_gb >= 7.5:
        return "qwen3-4b"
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
    """Ogólne flagi uruchomienia `llama-server` dobrane do rozmiaru modelu i pamięci (kontekst, -ngl,
    przy MoE za dużym na kartę `--n-cpu-moe`). Zwraca (flagi, okno_kontekstu)."""
    rozm_gib = rozmiar_bajty / (1024 ** 3)
    args: list[str] = []

    if sprzet.gpu_typ == "apple":
        gpu_gb = sprzet.vram_gb if sprzet.vram_gb > 0 else sprzet.ram_gb * 0.75
        args += ["-ngl", "99"]
        wolne_gb = max(0.0, gpu_gb - rozm_gib)
    elif sprzet.gpu_typ != "brak" and sprzet.vram_gb >= 1.0:
        if rozm_gib <= sprzet.vram_gb * 0.90:
            args += ["-ngl", "99"]
            wolne_gb = max(0.0, sprzet.vram_gb - rozm_gib)
        elif moe:
            nadmiar = max(0.0, (rozm_gib - sprzet.vram_gb * 0.70) / max(rozm_gib, 0.1))
            n_cpu_moe = max(8, min(48, round(nadmiar * 48)))
            args += ["-ngl", "99", "--n-cpu-moe", str(n_cpu_moe)]
            wolne_gb = max(0.0, (sprzet.vram_gb + sprzet.ram_gb * 0.65) - rozm_gib)
        else:
            udzial = max(0.0, min(0.95, (sprzet.vram_gb * 0.75) / max(rozm_gib, 0.1)))
            ngl = 0 if udzial < 0.08 else max(1, round(udzial * 40))
            args += ["-ngl", str(ngl)]
            wolne_gb = max(0.0, (sprzet.vram_gb + sprzet.ram_gb * 0.65) - rozm_gib)
    else:
        args += ["-ngl", "0"]
        wolne_gb = max(0.0, sprzet.ram_gb * 0.70 - rozm_gib)

    if wolne_gb >= 12.0 and rozm_gib >= 8.0:
        kontekst, kv = 65536, "q8_0"
    elif wolne_gb >= 4.0:
        kontekst, kv = 32768, "q8_0"
    elif wolne_gb >= 1.8:
        kontekst, kv = 16384, "q8_0"
    else:
        kontekst, kv = 8192, "q4_0"

    args += ["-c", str(kontekst), "-fa", "on", "-ctk", kv, "-ctv", kv, "-np", "1", "--jinja"]
    return args, kontekst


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


def polecenie_serwera(binarka: Path | str, sciezka_modelu: Path | str, parametry: list[str],
                      *, host: str = HOST, port: int = PORT, alias: str = "",
                      mmproj: Path | str | None = None) -> list[str]:
    """Pełne polecenie uruchomienia `llama-server` zawsze z jawnym `--host 127.0.0.1 --port 8080`; `--alias` daje
    w `/v1/models` krótką nazwę modelu zamiast pełnej ścieżki pliku, a `--mmproj` podpina projektor wizji."""
    return [str(binarka), "--host", host, "--port", str(port), "-m", str(sciezka_modelu),
            *(["--mmproj", str(mmproj)] if mmproj else []),
            *(["--alias", alias] if alias else []), *parametry]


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
    log_plik = open(logi / "llama-server.log", "ab")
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

    if hf:
        plan = plan_hf(app, hf, sprzet, kwantyzacja=kwantyzacja, u=u, pobierz_json=pobierz_json)
        m_wpis = plan["m_wpis"]
    else:
        plan = plan_instalacji(app, sprzet, model_id=model_id, u=u)
        if not plan["mozliwy"]:
            raise BladInstalacjiLokalnej("za_slaby_sprzet", plan["powod"], plan["powod_en"])
        m_wpis = manifest.modele(app)[plan["model"]["id"]]

    narz_man = manifest.wczytaj(app)
    razem_b = int(plan["pobranie_bajty"])
    baza_b = 0

    zglos("pobieranie", "Pobieram llama.cpp…", "Downloading llama.cpp…", 0, razem_b)
    pobrane_kat = u.cache / "pobrane"
    katalogi_narz: list[Path] = []
    for pak in plan["pakiety"]:
        nazwa_p = pak["nazwa"]
        wersja_p = pak["wersja"]
        plik_p = manifest.plik(narz_man, nazwa_p, plan["sprzet"]["platforma"])
        rozm_p = int(pak["rozmiar"])
        cb = (lambda mam, r, nm, b=baza_b: zglos("pobieranie", f"Pobieram {nm}…", f"Downloading {nm}…",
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

    mid = plan["model"]["id"]
    cb_mod = (lambda mam, r, nm, b=baza_b: zglos("pobieranie", f"Pobieram model {plan['model']['nazwa']}…",
                                                 f"Downloading model {plan['model']['nazwa']}…",
                                                 b + mam, razem_b))
    try:
        modele.zainstaluj(mid, m_wpis, u.jarvo_dane / "models", log=lambda _s: None, pasek=pasek, postep=cb_mod)
    except modele.BladModelu as e:
        raise BladInstalacjiLokalnej("blad_pobierania", str(e), str(e)) from None
    kat_modelu = modele.katalog(u.jarvo_dane / "models", m_wpis)
    sciezka_modelu = kat_modelu / plan["model"]["glowny_plik"]
    if not sciezka_modelu.is_file():
        raise BladInstalacjiLokalnej("brak_pliku_modelu", f"Brak pliku modelu {sciezka_modelu.name}.",
                                     f"Missing model file {sciezka_modelu.name}.")
    mmproj_rel = plan["model"].get("mmproj_plik") or ""
    sciezka_mmproj = (kat_modelu / mmproj_rel) if mmproj_rel else None
    if sciezka_mmproj is not None and not sciezka_mmproj.is_file():
        raise BladInstalacjiLokalnej("brak_pliku_modelu", f"Brak pliku wizji {sciezka_mmproj.name}.",
                                     f"Missing vision file {sciezka_mmproj.name}.")

    argv = polecenie_serwera(binarka, sciezka_modelu, plan["parametry"], alias=mid, mmproj=sciezka_mmproj)
    stan_u = {
        "wlaczony": True, "wersja": WERSJA_LLAMA, "backend": plan["backend"],
        "binarka": str(binarka), "katalog": str(binarka.parent), "argv": argv,
        "host": HOST, "port": PORT, "adres": ADRES,
        "model_id": mid, "nazwa": plan["model"]["nazwa"], "kontekst": plan["model"]["kontekst"],
    }
    if hf:
        stan_u["hf"] = plan["model"].get("repo_id", "")
        stan_u["kwantyzacja"] = plan["model"].get("kwantyzacja", "")
    zapisz_stan_uslugi(u, stan_u)

    lista: dict[str, dict] = {}
    usluga_opis = "zapisana"
    if uruchom_serwer:
        zglos("uruchamianie", f"Uruchamiam {plan['model']['nazwa']} na porcie {PORT}…",
              f"Starting {plan['model']['nazwa']} on port {PORT}…", razem_b, razem_b)
        proc: subprocess.Popen | None = None
        if sys.platform == "linux":
            ok_sd, opis_sd = _uruchom_systemd(u, argv, binarka.parent, plan["model"]["nazwa"])
            if ok_sd:
                usluga_opis = opis_sd
            else:
                proc = _uruchom_proces_w_tle(u, argv, binarka.parent)
                usluga_opis = "nadzorca"
        else:
            # Windows / macOS: nadzorca uruchomi usługę przy następnym starcie, a teraz startujemy od razu
            proc = _uruchom_proces_w_tle(u, argv, binarka.parent)
            usluga_opis = "nadzorca"
        lista = _czekaj_na_serwer(ADRES, proc)

    zglos("podpinanie", "Podpinam model do Jarva…", "Connecting the model to Jarvo…", razem_b, razem_b)
    if not lista:
        lista = {mid: {"context_length": plan["model"]["kontekst"]}}
    wynik_wlacz = local_ai.wlacz(u, ADRES, nazwa=plan["model"]["nazwa"], lista=lista, domyslny=domyslny)
    zglos("gotowe", f"Gotowe: {plan['model']['nazwa']} działa.", f"Ready: {plan['model']['nazwa']} is running.",
          razem_b, razem_b)
    return {
        "ok": True, "adres": ADRES, "model": plan["model"]["nazwa"], "model_id": mid,
        "modele": list(lista), "usluga": usluga_opis, "restart": wynik_wlacz.get("restart"),
        "domyslny": domyslny, "argv": argv,
    }


def usluga_nadzorcy_gotowa(adres: str = ADRES) -> bool:
    return bool(local_ai.modele(adres, czas=1.5))
