"""Google Chrome stable z systemu: jedyna przeglądarka Chromium Jarva natywnie (decyzja właściciela 29.11).

Komputer (okno albo `--headless=new`, własny profil, CDP po potoku), przeglądarka agentów (`browser_exec` Hermesa,
`browser.executable_path`) i cała praca na pikselach (zrzuty, PDF, HyperFrames, Puppeteer, Playwright, Lighthouse,
rendery 3D) biorą Chrome zainstalowany w systemie jak u człowieka: aktualizuje się sam (Linux: repo apt Google,
Windows i macOS: aktualizator Google), Jarvo go nie pobiera i nie przypina. Zapas po odmowie strony zostaje na
Camoufoksie.

Kolejność szukania (`kandydaci`):
  zmienna próby JARVO_CHROME_PROBA (testy i próby; plik, którego nie ma, znaczy „brak Chrome”, bez szukania dalej),
  Linux    `google-chrome-stable` i `google-chrome` z PATH, potem /opt/google/chrome/chrome,
  macOS    /Applications/Google Chrome.app/…/Google Chrome, potem to samo w ~/Applications,
  Windows  %ProgramFiles%, %ProgramFiles(x86)% i %LOCALAPPDATA% z Google\\Chrome\\Application\\chrome.exe.
Procesy Jarva dostają znalezioną ścieżkę w ZMIENNE_FLOTY (jarvo/srodowisko.py), a bez Chrome zdanie z poleceniem
instalacji w JARVO_CHROME_BRAK: skrypty floty wypisują je zamiast własnego komunikatu. Sama biblioteka standardowa,
bez importów pakietu: skrypty i nakładki ładują ten plik po ścieżce.
"""
from __future__ import annotations

import os
import platform
import re
import shutil
import subprocess
import sys
from pathlib import Path

ZMIENNA_PROBY = "JARVO_CHROME_PROBA"
ZMIENNA_BRAKU = "JARVO_CHROME_BRAK"
# zmienne, z których skrypty floty, Puppeteer, HyperFrames i Lighthouse (chrome-launcher) biorą przeglądarkę
ZMIENNE_FLOTY = ("CHROME_PATH", "PUPPETEER_EXECUTABLE_PATH", "HYPERFRAMES_BROWSER_PATH")
STRONA = "https://www.google.com/chrome"
DEB = "https://dl.google.com/linux/direct/google-chrome-stable_current_{arch}.deb"


def _system(system: str | None) -> str:
    s = (system or sys.platform).lower()
    return "windows" if s.startswith("win") or s == "nt" else "macos" if s == "darwin" else "linux"


def kandydaci(env: dict | None = None, *, system: str | None = None, which=shutil.which,
              dom: str | Path | None = None) -> list[str]:
    """Miejsca Google Chrome stable dla systemu, w kolejności szukania (bez zmiennej próby)."""
    env = os.environ if env is None else env
    s = _system(system)
    if s == "linux":
        z_path = [which(n, path=env.get("PATH")) for n in ("google-chrome-stable", "google-chrome")]
        return [*(p for p in z_path if p), "/opt/google/chrome/chrome"]
    if s == "macos":
        app = "Google Chrome.app/Contents/MacOS/Google Chrome"
        # napisem, jak ścieżki Windows niżej: lista dla macOS jest ta sama na każdym systemie, na którym biegnie kod
        return [f"/Applications/{app}", f"{str(dom or Path.home()).rstrip('/')}/Applications/{app}"]
    exe = "Google\\Chrome\\Application\\chrome.exe"
    katalogi = [env.get("ProgramFiles") or env.get("PROGRAMFILES") or "C:\\Program Files",
                env.get("ProgramFiles(x86)") or env.get("PROGRAMFILES(X86)") or "C:\\Program Files (x86)",
                env.get("LOCALAPPDATA") or env.get("LocalAppData") or ""]
    return [f"{k.rstrip(chr(92))}\\{exe}" for k in katalogi if k]


def znajdz(env: dict | None = None, *, system: str | None = None, which=shutil.which, istnieje=os.path.isfile,
           dom: str | Path | None = None) -> str | None:
    """Pierwszy istniejący Google Chrome z `kandydaci` albo None. Zmienna próby wygrywa zawsze."""
    env = os.environ if env is None else env
    proba = str(env.get(ZMIENNA_PROBY) or "").strip()
    if proba:
        return proba if istnieje(proba) else None
    return next((p for p in kandydaci(env, system=system, which=which, dom=dom) if istnieje(p)), None)


def brak(system: str | None = None, maszyna: str | None = None) -> str:
    """Jedno zdanie dla właściciela, gdy Google Chrome nie ma: polecenie instalacji (Linux) albo strona Google."""
    if _system(system) != "linux":
        return f"Brak Google Chrome: zainstaluj go ze strony {STRONA} i uruchom polecenie jeszcze raz."
    m = (maszyna or platform.machine() or "").lower()
    arch = "arm64" if m in ("arm64", "aarch64") or m.startswith("armv8") else "amd64"
    return (f"Brak Google Chrome: zainstaluj go poleceniem `wget -O /tmp/chrome.deb {DEB.format(arch=arch)} "
            "&& sudo apt install -y /tmp/chrome.deb` i uruchom polecenie jeszcze raz.")


def env_floty(program: str | None) -> dict[str, str]:
    """Zmienne przeglądarki dla procesów Jarva: ZMIENNE_FLOTY na `program`, a bez niego zdanie braku."""
    if program:
        return {z: str(program) for z in ZMIENNE_FLOTY}
    return {ZMIENNA_BRAKU: brak()}


def wersja(program: str | Path | None) -> str | None:
    """Pełna wersja Chrome (np. 158.0.8127.88): z katalogu wersji w ścieżce albo obok programu (Windows: Application/
    <wersja>/), z Info.plist (macOS), inaczej `<program> --version` (Linux, ok. 30 ms)."""
    if not program:
        return None
    sciezka = Path(program)
    w = re.search(r"[/\\](\d+\.\d+\.\d+\.\d+)[/\\]", str(program))
    if w:
        return w.group(1)
    try:
        if sciezka.suffix.lower() == ".exe":
            wersje = sorted((p.name for p in sciezka.parent.iterdir() if re.fullmatch(r"\d+\.\d+\.\d+\.\d+", p.name)),
                            key=lambda n: tuple(map(int, n.split("."))))
            return wersje[-1] if wersje else None
        plist = sciezka.parent.parent / "Info.plist"
        if plist.is_file():
            w = re.search(r"<key>CFBundleShortVersionString</key>\s*<string>([\d.]+)</string>",
                          plist.read_text(encoding="utf-8", errors="replace"))
            return w.group(1) if w else None
        wynik = subprocess.run([str(sciezka), "--version"], capture_output=True, text=True, timeout=15,
                               encoding="utf-8", errors="replace")
    except (OSError, subprocess.SubprocessError, ValueError):
        return None
    w = re.search(r"(\d+\.\d+\.\d+\.\d+)", wynik.stdout)
    return w.group(1) if w else None


def markowy(program: str | Path | None) -> bool:
    """Google Chrome z marką (navigator.userAgentData: „Google Chrome” obok „Chromium”), a nie Chromium bez marki
    (Chrome for Testing, chrome-headless-shell, Chromium dystrybucji) podany zmienną próby."""
    if not program:
        return False
    p = Path(os.path.realpath(program))
    tekst = str(p).replace("\\", "/")
    if "Google Chrome.app/" in tekst:
        return "for Testing" not in tekst
    if p.suffix.lower() == ".exe":
        return p.parent.name.lower() == "application" and p.parent.parent.name.lower() == "chrome" \
            and p.parent.parent.parent.name.lower() == "google"
    return (p.parent / "CHROME_VERSION_EXTRA").is_file()
