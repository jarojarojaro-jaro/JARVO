"""Polecenie jarvo, instalator i skrypty jednego polecenia (docs/NATYWNIE.md: N01–N17, c3, c4, L01, L02, etap E3).

Bootstrapy: adresy i sumy uv i Pythona 3.13 w jarvo/bootstrap/install.ps1 i install.sh są te same co
w vendor/natywne.lock.json; install.ps1 ma samo ASCII bez BOM i parsuje się w PowerShellu; install.sh przechodzi
`bash -n` (na Windows Git Bash z conftest.bash()); suchy przebieg wybiera pliki platformy, Mac z Intelem dostaje
odmowę, JARVO_TOKEN nie pojawia się na ekranie ani w otoczeniu instalatora w Pythonie, a pobranie, suma
i rozpakowanie działają na plikach z serwera na 127.0.0.1 (porty 19100–19199). CLI i instalator biegną na atrapach
(instalator.Otoczenie, wirtualny zegar): nie dotykają PATH, rejestru, autostartu ani procesów właściciela, a drugi
przebieg instalatora niczego nie zmienia. Panel liczy się tylko nasz (/api/status z hermes_home = <dane>), current.json
przełącza się dopiero po udanym Hermesie, froncie i konfiguracji, a `jarvo down` zostawia znacznik zatrzymania.
"""
from __future__ import annotations

import argparse
import hashlib
import io
import json
import os
import re
import shutil
import socket
import stat
import subprocess
import sys
import tarfile
import threading
import zipfile
from functools import partial
from http.server import BaseHTTPRequestHandler, SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path, PurePosixPath

import pytest

import atrapy
from conftest import REPO, WINDOWS, uruchom_bash

sys.path.insert(0, str(REPO))

PS1 = REPO / "jarvo" / "bootstrap" / "install.ps1"
SH = REPO / "jarvo" / "bootstrap" / "install.sh"
LOCK = json.loads((REPO / "vendor" / "natywne.lock.json").read_text(encoding="utf-8"))
PIN = LOCK["hermes"]["commit"]
UV = LOCK["narzedzia"]["uv"]["wersja"]                     # wersja uv z manifestu (doctor porównuje z nią)
SHA_JARVA = "fb7e3ffa0e77b125f7f24457f8316026bbb3a07b"
PLATFORMY_PS1 = ("windows-x64", "windows-arm64")
PLATFORMY_SH = ("macos-arm64", "linux-x64", "linux-arm64")
ZMIENNE_PROCESU = ("NoDefaultCurrentDirectoryInExePath", "JARVO_ROOT", "JARVO_PANEL_PORT")


# ---------------------------------------------------------------- pomocnicze

class _Cichy(SimpleHTTPRequestHandler):
    def log_message(self, *_a):
        pass


class _Serwer(ThreadingHTTPServer):
    allow_reuse_address = os.name != "nt"       # na Windows SO_REUSEADDR pozwala zająć cudzy port
    daemon_threads = True


def _serwer_na_porcie(handler) -> tuple[ThreadingHTTPServer, int]:
    for port in range(19100, 19200):
        try:
            return _Serwer(("127.0.0.1", port), handler), port
        except OSError:
            continue
    pytest.skip("brak wolnego portu 19100–19199")


@pytest.fixture
def serwer(tmp_path):
    """Serwer plików na 127.0.0.1, port z zakresu prób 19100–19199."""
    katalog = tmp_path / "www"
    katalog.mkdir()
    httpd, port = _serwer_na_porcie(partial(_Cichy, directory=str(katalog)))
    threading.Thread(target=httpd.serve_forever, daemon=True).start()
    yield katalog, f"http://127.0.0.1:{port}"
    httpd.shutdown()
    httpd.server_close()


@pytest.fixture
def bez_zmian_procesu():
    """cli.main bez atrapy Otoczenia ustawia zmienne procesu (Windows: NoDefaultCurrentDirectoryInExePath,
    JARVO_ROOT, JARVO_PANEL_PORT): po teście wracają do stanu sprzed niego."""
    przed = {k: os.environ.get(k) for k in ZMIENNE_PROCESU}
    yield
    for k, v in przed.items():
        if v is None:
            os.environ.pop(k, None)
        else:
            os.environ[k] = v


def wolny_port() -> int:
    for port in range(19100, 19200):
        with socket.socket() as s:
            try:
                s.bind(("127.0.0.1", port))
                return port
            except OSError:
                continue
    pytest.skip("brak wolnego portu 19100–19199")


def _sha(b: bytes) -> str:
    return hashlib.sha256(b).hexdigest()


def _tar_gz(pliki: dict[str, bytes]) -> bytes:
    bufor = io.BytesIO()
    with tarfile.open(fileobj=bufor, mode="w:gz") as tf:
        for nazwa, dane in pliki.items():
            info = tarfile.TarInfo(nazwa)
            info.size = len(dane)
            info.mode = 0o755
            tf.addfile(info, io.BytesIO(dane))
    return bufor.getvalue()


def _msys(p: Path) -> str:
    """Ścieżka dla Git Bash: C:\\x\\y → /c/x/y (GNU tar bierze „C:” za nazwę zdalnego hosta)."""
    p = Path(p)
    if not WINDOWS:
        return str(p)
    return "/" + p.drive[0].lower() + p.as_posix()[2:]


def _powershell() -> str | None:
    return shutil.which("powershell") if WINDOWS else shutil.which("pwsh")


def _ps(polecenie: str, env: dict | None = None, program: str | None = None) -> subprocess.CompletedProcess:
    ps = shutil.which(program) if program else _powershell()
    if ps is None:
        pytest.skip(f"brak {program or 'PowerShella'}")
    return subprocess.run([ps, "-NoLogo", "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass",
                           "-Command", "[Console]::OutputEncoding = [Text.Encoding]::UTF8; " + polecenie],
                          env={**os.environ, **(env or {})}, capture_output=True, encoding="utf-8", errors="replace",
                          timeout=180)


def _ps_na_sucho(tmp_path: Path, **env) -> subprocess.CompletedProcess:
    ps = _powershell()
    if ps is None:
        pytest.skip("brak PowerShella")
    czyste = {k: v for k, v in os.environ.items() if not k.startswith("JARVO_")}
    czyste.update({"JARVO_DRY_RUN": "1", "JARVO_ROOT": str(tmp_path / "root"), **env})
    return subprocess.run([ps, "-NoLogo", "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass",
                           "-File", str(PS1)], env=czyste, capture_output=True, encoding="utf-8", errors="replace",
                          timeout=120)


def _sh(skrypt: str, **env) -> subprocess.CompletedProcess:
    # bez JARVO_* z otoczenia; bez MSYS_NO_PATHCONV, bo curl z Git Bash dostaje wtedy /c/... zamiast C:/...
    czyste = {k: v for k, v in os.environ.items()
              if not k.startswith("JARVO_") and k not in ("MSYS_NO_PATHCONV", "MSYS2_ARG_CONV_EXCL")}
    return uruchom_bash("-c", skrypt, env={**czyste, **env}, timeout=120)


ATRAPA_UNAME = ('uname() { case "${1:-}" in -m) echo "$FAKE_M" ;; *) echo "$FAKE_S" ;; esac; }\n'
                'sysctl() { echo "${FAKE_ARM64:-0}"; }\n')


def _sh_na_sucho(tmp_path: Path, system: str, maszyna: str, **env) -> subprocess.CompletedProcess:
    dom = tmp_path / "dom"
    dom.mkdir(exist_ok=True)
    return _sh(ATRAPA_UNAME + f'source "{_msys(SH)}"\nmain\n', FAKE_S=system, FAKE_M=maszyna, JARVO_DRY_RUN="1",
               JARVO_ROOT=_msys(tmp_path / "root"), HOME=_msys(dom), **env)


def _wpisy_ps1() -> dict[tuple[str, str], dict]:
    tekst = PS1.read_text(encoding="utf-8")
    wynik = {}
    for m in re.finditer(r"@\{ platforma = '([^']+)'; nazwa = '([^']+)'; katalog = '([^']+)'; format = '([^']+)'; "
                         r"poziom = (\d+); rozmiar = (\d+)\s+url = '([^']+)'\s+sha256 = '([0-9a-f]{64})' \}", tekst):
        wynik[(m[1], m[2])] = {"katalog": m[3], "format": m[4], "usun_poziom": int(m[5]), "rozmiar": int(m[6]),
                               "url": m[7], "sha256": m[8]}
    return wynik


def _wpisy_sh() -> dict[tuple[str, str], dict]:
    tekst = SH.read_text(encoding="utf-8")
    wynik = {}
    wzor = r"([a-z0-9-]+):([a-z0-9]+)\) K=([^;]+); P=(\d+); F=([^\s]+)\s+U='([^']+)'\s+S=([0-9a-f]{64}) ;;"
    for m in re.finditer(wzor, tekst):
        wynik[(m[1], m[2])] = {"katalog": m[3], "usun_poziom": int(m[4]), "format": m[5], "url": m[6],
                               "sha256": m[7]}
    return wynik


# ---------------------------------------------------------------- bootstrap: zgodność z manifestem i składnia

def test_bootstrap_ps1_tylko_ascii_bez_bom():
    dane = PS1.read_bytes()
    assert not dane.startswith(b"\xef\xbb\xbf"), "bez BOM: irm | iex w PowerShell 5.1 zostawia go w tekście"
    zle = [i for i, b in enumerate(dane) if b > 127]
    assert not zle, f"znak spoza ASCII w bajcie {zle[0]}: PowerShell 5.1 czyta plik bez BOM jako ANSI"
    tekst = dane.decode("ascii")
    assert "$ErrorActionPreference = 'Stop'" in tekst and "Tls12" in tekst
    assert "Get-FileHash" in tekst and "tar.exe" in tekst and "ZipFile]::ExtractToDirectory" in tekst
    # Expand-Archive tylko w komentarzu: funkcja modułu, którą PowerShell 5.1 z PSModulePath siódemki bierze z jej modułów
    assert not [w for w in tekst.splitlines() if "Expand-Archive" in w and not w.lstrip().startswith("#")]
    # wartość klucza tylko w nagłówku (i przechowana na czas instalatora, żeby wróciła do sesji); nigdy w napisie dla
    # człowieka ani w argv programu (nazwa zmiennej może być)
    for linia in tekst.splitlines():
        if "$env:JARVO_TOKEN" in linia and not linia.lstrip().startswith("#"):
            assert re.search(r"if \(\$env:JARVO_TOKEN\)|'Bearer ' \+ \$env:JARVO_TOKEN|"
                             r"^\s*\$klucz = \$env:JARVO_TOKEN$|\{ \$env:JARVO_TOKEN = \$klucz \}", linia), linia


@pytest.mark.parametrize("skrypt", [PS1, REPO / "install.ps1"], ids=["bootstrap", "stary-adres"])
def test_bootstrap_ps1_parsuje_sie(skrypt):
    r = _ps("$e = $null; [void][System.Management.Automation.Language.Parser]::ParseFile("
            f"'{skrypt}', [ref]$null, [ref]$e); $e | ForEach-Object {{ $_.ToString() }}; exit $e.Count")
    assert r.returncode == 0, r.stdout + r.stderr


def test_stary_adres_install_ps1_przekierowuje_na_bootstrap():
    """install.ps1 z katalogu głównego (stare linki, jarvo.pl przed wgraniem strony): ten sam bootstrap natywny
    z tego samego refu, bez WSL; ASCII bez BOM jak bootstrap; klucz tylko w nagłówku."""
    dane = (REPO / "install.ps1").read_bytes()
    assert dane.isascii() and not dane.startswith(b"\xef\xbb\xbf")
    tekst = dane.decode("ascii")
    assert "https://raw.githubusercontent.com/jarojarojaro-jaro/JARVO/$ref/jarvo/bootstrap/install.ps1" in tekst
    assert "$ref = $env:JARVO_REF" in tekst and "Invoke-Expression $skrypt" in tekst
    assert "wsl.exe" not in tekst and "wsl --" not in tekst and "Tls12" in tekst
    assert "\"Bearer $($env:JARVO_TOKEN)\"" in tekst and "Write-Host $env:JARVO_TOKEN" not in tekst


@pytest.mark.wymaga_bash
def test_bootstrap_sh_skladnia_bash():
    r = uruchom_bash("-n", _msys(SH))
    assert r.returncode == 0, r.stderr
    assert SH.read_text(encoding="utf-8").startswith("#!/usr/bin/env bash\n")
    kod = "\n".join(w for w in SH.read_text(encoding="utf-8").splitlines() if not w.lstrip().startswith("#"))
    for zakazane in ("declare -A", "mapfile", ",,}", "^^}", "readarray", "local -n"):     # bash 3.2 na macOS
        assert zakazane not in kod, zakazane


# ---------------------------------------------------------------- bootstrap Windows: suchy przebieg i pobieranie

@pytest.mark.windows_only
def test_bootstrap_ps1_na_sucho_x64_arm64_i_odmowa_x86(tmp_path):
    r = _ps_na_sucho(tmp_path, JARVO_REF=SHA_JARVA, JARVO_FAKE_ARCH="AMD64")
    assert r.returncode == 0, r.stdout + r.stderr
    x64 = {n: LOCK["narzedzia"][n]["pliki"]["windows-x64"] for n in ("uv", "python313")}
    assert x64["uv"]["url"] in r.stdout and x64["python313"]["url"] in r.stdout
    assert f"program\\narzedzia\\uv\\{UV}" in r.stdout and "program\\narzedzia\\python313\\3.13.17" in r.stdout
    assert f"codeload.github.com/jarojarojaro-jaro/JARVO/tar.gz/{SHA_JARVA}" in r.stdout
    assert re.search(r"python\.exe -I -X utf8 \S+app\\fb7e3ffa0e77\\jarvo\\start\.py instaluj", r.stdout)
    assert not (tmp_path / "root").exists(), "na sucho nic nie powstaje"
    r = _ps_na_sucho(tmp_path, JARVO_REF=SHA_JARVA, JARVO_FAKE_ARCH="ARM64", JARVO_NO_AUTOSTART="1")
    assert r.returncode == 0, r.stdout + r.stderr
    assert LOCK["narzedzia"]["uv"]["pliki"]["windows-arm64"]["url"] in r.stdout        # uv natywny ARM64
    assert "x86_64-pc-windows-msvc-install_only" in r.stdout                         # Python x64 (I27)
    assert "instaluj --bez-autostartu" in r.stdout
    r = _ps_na_sucho(tmp_path, JARVO_FAKE_ARCH="x86")
    assert r.returncode != 0 and "64-bitowego Windowsa" in r.stdout + r.stderr


@pytest.mark.windows_only
def test_bootstrap_ps1_przez_iex_nie_zostawia_sladow_w_sesji(tmp_path):
    """`irm … | iex` wykonuje tekst w sesji użytkownika: funkcje i ErrorActionPreference zostają w bloku `& { }`."""
    r = _ps(f"$env:JARVO_DRY_RUN = '1'; $env:JARVO_ROOT = '{tmp_path / 'root'}'; $env:JARVO_FAKE_ARCH = 'AMD64'; "
            f"$env:JARVO_REF = '{SHA_JARVA}'; Get-Content -Raw -LiteralPath '{PS1}' | Invoke-Expression; "
            "'EAP=' + $ErrorActionPreference; 'FUNKCJA=' + [bool](Get-Command JarvoKrok -ErrorAction SilentlyContinue)")
    assert r.returncode == 0, r.stdout + r.stderr
    assert LOCK["narzedzia"]["uv"]["pliki"]["windows-x64"]["url"] in r.stdout
    assert "EAP=Continue" in r.stdout and "FUNKCJA=False" in r.stdout


@pytest.mark.linux_only
def test_bootstrap_sh_pod_dash_odmawia_czytelnie():
    dash = shutil.which("dash")
    if dash is None:
        pytest.skip("brak dash")
    r = subprocess.run([dash, str(SH)], capture_output=True, text=True, encoding="utf-8", timeout=30)
    assert r.returncode == 1 and "przez bash" in r.stderr


@pytest.mark.windows_only
def test_bootstrap_ps1_klucz_nie_wycieka_i_stara_instalacja(tmp_path):
    r = _ps_na_sucho(tmp_path, JARVO_FAKE_ARCH="AMD64", JARVO_TOKEN="tajny-klucz-0123456789")
    assert r.returncode == 0, r.stdout + r.stderr
    assert "tajny-klucz" not in r.stdout + r.stderr and "<ukryty>" in r.stdout
    assert "api.github.com/repos/jarojarojaro-jaro/JARVO/commits/stabilna" in r.stdout
    assert "api.github.com/repos/jarojarojaro-jaro/JARVO/tarball/" in r.stdout      # prywatna kopia: przez API
    # stara instalacja z WSL w domyślnym katalogu: wersja natywna obok (Jarvo-natywnie), stary katalog nietknięty
    stary = tmp_path / "lad" / "Jarvo"
    (stary / "wsl").mkdir(parents=True)
    r = _ps_na_sucho(tmp_path, JARVO_FAKE_ARCH="AMD64", JARVO_ROOT="", LOCALAPPDATA=str(tmp_path / "lad"))
    assert r.returncode == 0, r.stdout + r.stderr
    assert f"katalog {stary}-natywnie" in r.stdout and f"{stary}-natywnie\\program" in r.stdout
    assert [p.name for p in stary.iterdir()] == ["wsl"]
    (stary / "wsl").rmdir()
    (stary / "bin").mkdir()
    (stary / "bin" / "jarvo.cmd").write_text('@wsl.exe -d Jarvo -u jarvo -- jarvo %*\r\n', encoding="utf-8")
    r = _ps_na_sucho(tmp_path, JARVO_FAKE_ARCH="AMD64", JARVO_ROOT="", LOCALAPPDATA=str(tmp_path / "lad"))
    assert f"katalog {stary}-natywnie" in r.stdout, r.stdout + r.stderr
    (stary / "bin" / "jarvo.cmd").write_text("@rem Jarvo natywnie (jarvo instaluj)\r\n", encoding="utf-8")
    r = _ps_na_sucho(tmp_path, JARVO_FAKE_ARCH="AMD64", JARVO_ROOT="", LOCALAPPDATA=str(tmp_path / "lad"))
    assert f"katalog {stary}\r" in r.stdout or f"katalog {stary}\n" in r.stdout, r.stdout + r.stderr


_PS_FUNKCJE = r"""
$ErrorActionPreference = 'Stop'
$e = $null
$ast = [System.Management.Automation.Language.Parser]::ParseFile('{skrypt}', [ref]$null, [ref]$e)
$typ = [System.Management.Automation.Language.FunctionDefinitionAst]
foreach ($f in $ast.FindAll({{ param($n) $n -is $typ }}, $true)) {{
  . ([scriptblock]::Create($f.Extent.Text))
}}
$JarvoNaSucho = $false
$JarvoRepo = 'jarojarojaro-jaro/JARVO'
"""


@pytest.mark.windows_only
def test_bootstrap_ps1_korzen_wzgledny_i_z_tylda_od_katalogu_powershella(tmp_path):
    """Względny JARVO_ROOT i `~` liczy się od katalogu PowerShella (nie procesu .NET), a pełna ścieżka wraca do
    $env:JARVO_ROOT, którą potem dostaje instalator w Pythonie, jarvo.cmd i autostart."""
    wstep = _PS_FUNKCJE.format(skrypt=PS1)
    r = _ps(wstep + f"Set-Location -LiteralPath '{tmp_path}'\n"
            "$env:JARVO_ROOT = 'wzgledny\\kat'; 'A=' + (JarvoKorzen); 'E=' + $env:JARVO_ROOT\n"
            "$env:JARVO_ROOT = '~\\jarvo-proba'; 'B=' + (JarvoKorzen)\n"
            "$env:JARVO_ROOT = 'C:\\JarvoProba\\'; 'C=' + (JarvoKorzen)\n"
            "$env:JARVO_ROOT = 'HKCU:\\Software'; try { JarvoKorzen } catch { 'D=' + $_.Exception.Message }\n"
            "Remove-Item Env:JARVO_ROOT; $env:LOCALAPPDATA = 'C:\\Lokalne'; 'F=' + (JarvoKorzen); "
            "'G=' + [bool]$env:JARVO_ROOT\n")
    assert r.returncode == 0, r.stdout + r.stderr
    wiersze = dict(w.split("=", 1) for w in r.stdout.splitlines() if re.match(r"^[A-G]=", w))
    assert wiersze["A"] == str(tmp_path / "wzgledny" / "kat") == wiersze["E"]
    assert wiersze["B"] == str(Path.home() / "jarvo-proba")
    assert wiersze["C"] == r"C:\JarvoProba"
    assert "nie sciezka katalogu na dysku" in wiersze["D"]
    assert wiersze["F"] == r"C:\Lokalne\Jarvo" and wiersze["G"] == "False"     # domyślny korzeń nie idzie do zmiennej


@pytest.mark.windows_only
def test_bootstrap_ps1_instalator_bez_jarvo_token(tmp_path):
    """Instalator w Pythonie (tu atrapa .cmd) nie dostaje JARVO_TOKEN, a sesja PowerShella odzyskuje go po
    zakończeniu, także po błędzie instalatora."""
    atrapa = tmp_path / "python.cmd"
    atrapa.write_text("@if defined JARVO_TOKEN (echo TOKEN-JEST) else (echo TOKEN-BRAK)\r\n@echo ARGV=%*\r\n"
                      "@if \"%1\"==\"blad\" exit /b 1\r\n@if \"%1\"==\"blad3\" exit /b 3\r\n", encoding="ascii",
                      newline="")
    wstep = _PS_FUNKCJE.format(skrypt=PS1)
    r = _ps(wstep + "$env:JARVO_TOKEN = 'tajny-klucz-0123456789'\n"
            f"JarvoUruchomInstalator '{atrapa}' @('instaluj', '--bez-path')\n"
            "'PO=' + $env:JARVO_TOKEN\n"
            f"try {{ JarvoUruchomInstalator '{atrapa}' @('blad') }} catch {{ 'BLAD=' + $_.Exception.Message }}\n"
            "'PO2=' + $env:JARVO_TOKEN\n"
            f"try {{ JarvoUruchomInstalator '{atrapa}' @('blad3') }} catch {{ 'BLAD3=' + $_.Exception.Message }}\n")
    assert r.returncode == 0, r.stdout + r.stderr
    assert "BLAD3=JARVO: instalator Jarva zakonczyl sie bledem" in r.stdout
    assert r.stdout.count("TOKEN-BRAK") == 3 and "TOKEN-JEST" not in r.stdout and "tajny" not in r.stdout.split("PO=")[0]
    assert "ARGV=instaluj --bez-path" in r.stdout
    assert "PO=tajny-klucz-0123456789" in r.stdout and "PO2=tajny-klucz-0123456789" in r.stdout
    assert "BLAD=JARVO: instalator Jarva zakonczyl sie bledem" in r.stdout


# ---------------------------------------------------------------- bootstrap macOS i Linux

@pytest.mark.wymaga_bash
@pytest.mark.parametrize("system,maszyna,arm64,platforma", [
    ("Darwin", "arm64", "1", "macos-arm64"),
    ("Darwin", "x86_64", "1", "macos-arm64"),          # Terminal pod Rosettą na Apple Silicon
    ("Linux", "x86_64", "0", "linux-x64"),
    ("Linux", "aarch64", "0", "linux-arm64"),
])
def test_bootstrap_sh_na_sucho_wybiera_pliki_platformy(tmp_path, system, maszyna, arm64, platforma):
    r = _sh_na_sucho(tmp_path, system, maszyna, FAKE_ARM64=arm64, JARVO_REF=SHA_JARVA, JARVO_WEB_LOKALNIE="1")
    assert r.returncode == 0, r.stdout + r.stderr
    assert f"platforma {platforma}" in r.stdout
    for nazwa in ("uv", "python313"):
        plik = LOCK["narzedzia"][nazwa]["pliki"][platforma]
        assert plik["url"] in r.stdout and plik["sha256"] in r.stdout
    assert "/program/narzedzia/python313/3.13.17" in r.stdout
    assert f"codeload.github.com/jarojarojaro-jaro/JARVO/tar.gz/{SHA_JARVA}" in r.stdout
    assert re.search(r"python313/3\.13\.17/bin/python3 -I -X utf8 \S+/app/fb7e3ffa0e77/jarvo/start\.py instaluj "
                     r"--web-lokalnie", r.stdout)
    assert not (tmp_path / "root").exists(), "na sucho nic nie powstaje"


@pytest.mark.wymaga_bash
def test_bootstrap_sh_odmawia_maca_z_intelem(tmp_path):
    r = _sh_na_sucho(tmp_path, "Darwin", "x86_64", FAKE_ARM64="0")
    assert r.returncode == 1 and "Intel" in r.stderr and "I06" in r.stderr
    assert "pobierz" not in r.stdout


@pytest.mark.wymaga_bash
def test_bootstrap_sh_instalator_bez_jarvo_token(tmp_path):
    """Instalator w Pythonie (tu atrapa python3) nie dostaje JARVO_TOKEN: klucz był potrzebny tylko do pobrania."""
    py_kat = tmp_path / "py"
    (py_kat / "bin").mkdir(parents=True)
    atrapa = py_kat / "bin" / "python3"
    atrapa.write_text('#!/usr/bin/env bash\necho "TOKEN=${JARVO_TOKEN:-BRAK} ARGV=$*"\n', encoding="utf-8",
                      newline="\n")
    atrapa.chmod(0o755)
    r = _sh(f'source "{_msys(SH)}"\nPY_KAT="{_msys(py_kat)}"; APP=/x/app; DRY=0\n'
            "JARVO_TOKEN=tajny-klucz-0123456789; export JARVO_TOKEN\ninstalator --bez-startu\n")
    assert r.returncode == 0, r.stdout + r.stderr
    assert "TOKEN=BRAK" in r.stdout and "tajny" not in r.stdout + r.stderr
    assert "ARGV=-I -X utf8 /x/app/jarvo/start.py instaluj --bez-startu" in r.stdout
    for kod in (3, 1):
        atrapa.write_text(f"#!/usr/bin/env bash\nexit {kod}\n", encoding="utf-8", newline="\n")
        r = _sh(f'source "{_msys(SH)}"\nPY_KAT="{_msys(py_kat)}"; APP=/x/app; DRY=0\n'
                'instalator\necho "KOD=$KOD"\n')
        assert r.returncode == 1, r.stdout + r.stderr
        assert "KOD=" not in r.stdout and "błędem" in r.stderr


@pytest.mark.wymaga_bash
def test_bootstrap_sh_pobiera_sprawdza_sume_i_rozpakowuje(tmp_path, serwer):
    www, adres = serwer
    tgz = _tar_gz({"uv-x/uv": b"atrapa-uv"})
    (www / "uv.tar.gz").write_bytes(tgz)
    program, pobrane = tmp_path / "program", tmp_path / "pobrane"

    def skrypt(sha: str) -> str:
        return (f'source "{_msys(SH)}"\n'
                f"plik() {{ K=1.0; P=1; F=tar.gz; U='{adres}/uv.tar.gz'; S={sha}; }}\n"
                f'PLATFORMA=linux-x64; PROGRAM="{_msys(program)}"; POBRANE="{_msys(pobrane)}"; DRY=0\n'
                "narzedzie uv\nnarzedzie uv\n")
    r = _sh(skrypt(_sha(tgz)))
    assert r.returncode == 0, r.stdout + r.stderr
    kat = program / "narzedzia" / "uv" / "1.0"
    assert (kat / "uv").read_bytes() == b"atrapa-uv"
    assert (kat / ".jarvo-suma").read_text(encoding="utf-8").strip() == _sha(tgz)
    assert "uv 1.0: już jest" in r.stdout
    shutil.rmtree(kat)
    r = _sh(skrypt("0" * 64))
    assert r.returncode == 1 and "Suma sha256" in r.stderr
    assert not kat.exists() and not list(pobrane.glob("*.czesc"))


NOTATKA_PL = "wiedza/bledy/płatność w sklepie, zażółć gęślą jaźń.md"     # jak notatki księgi błędów w repo


def _archiwum_kodu(sha: str, *, start: bool = True, dodatkowe: dict[str, bytes] | None = None) -> bytes:
    """Jak archiwum codeload (git archive): katalog JARVO-<sha>/ z kodem, nagłówki ustar z nazwami w UTF-8."""
    pliki = {f"JARVO-{sha}/README.md": b"readme", f"JARVO-{sha}/{NOTATKA_PL}": "treść".encode()}
    if start:
        pliki[f"JARVO-{sha}/jarvo/start.py"] = b"# start"
    pliki.update(dodatkowe or {})
    bufor = io.BytesIO()
    with tarfile.open(fileobj=bufor, mode="w:gz", format=tarfile.USTAR_FORMAT, encoding="utf-8") as tf:
        for nazwa, dane in pliki.items():
            info = tarfile.TarInfo(nazwa)
            info.size = len(dane)
            tf.addfile(info, io.BytesIO(dane))
    return bufor.getvalue()


def _kod_rozpakowania() -> str:
    """Kod Pythona z JarvoRozpakujKod: napis PowerShella w apostrofach, podwojony apostrof to apostrof."""
    m = re.search(r"function JarvoRozpakujKod\([^\n]*\n\s*\$kod = '((?:[^'\n]|'')*)'\n", PS1.read_text(encoding="ascii"))
    assert m, "install.ps1: JarvoRozpakujKod bez wiersza $kod = '…'"
    kod = m.group(1).replace("''", "'")
    # Windows PowerShell 5.1 nie zabezpiecza cudzysłowów w argumentach programów, a ukośnik na końcu zjada cudzysłów
    assert '"' not in kod and "\\" not in kod and "$" not in kod and "`" not in kod, kod
    return kod


def test_bootstrap_ps1_rozpakowuje_kod_z_polskimi_nazwami(tmp_path):
    """Kod, którym install.ps1 rozpakowuje archiwum Jarva, na każdym systemie: polskie nazwy plików zostają (tar.exe
    z Windows psuł je i świeży skarbiec miał martwe linki), katalog z archiwum znika, a wpis spoza celu to błąd."""
    kod = _kod_rozpakowania()
    archiwum, cel = tmp_path / "kod.tar.gz", tmp_path / "Michał Żółć" / "app.new"
    archiwum.write_bytes(_archiwum_kodu(SHA_JARVA))
    cel.mkdir(parents=True)
    r = subprocess.run([sys.executable, "-I", "-X", "utf8", "-c", kod, str(archiwum), str(cel)], capture_output=True,
                       encoding="utf-8", errors="replace", timeout=120)
    assert r.returncode == 0, r.stdout + r.stderr
    assert (cel / NOTATKA_PL).read_text(encoding="utf-8") == "treść"
    assert sorted(p.relative_to(cel).as_posix() for p in cel.rglob("*") if p.is_file()) == [
        "README.md", "jarvo/start.py", NOTATKA_PL]
    zly, cel2 = tmp_path / "zly.tar.gz", tmp_path / "cel2" / "app.new"
    zly.write_bytes(_archiwum_kodu(SHA_JARVA, dodatkowe={f"JARVO-{SHA_JARVA}/../../poza.txt": b"x"}))
    cel2.mkdir(parents=True)
    r = subprocess.run([sys.executable, "-I", "-X", "utf8", "-c", kod, str(zly), str(cel2)], capture_output=True,
                       encoding="utf-8", errors="replace", timeout=120)
    assert r.returncode != 0 and not (tmp_path / "poza.txt").exists() and not (tmp_path / "cel2" / "poza.txt").exists()


@pytest.mark.windows_only
def test_bootstrap_ps1_kod_jarva_z_archiwum(tmp_path, serwer):
    www, adres = serwer
    (www / "app.tar.gz").write_bytes(_archiwum_kodu(SHA_JARVA))
    (www / "zly.tar.gz").write_bytes(_archiwum_kodu(SHA_JARVA, start=False))
    cel, pobrane = tmp_path / "program" / "app" / SHA_JARVA[:12], tmp_path / "pobrane"
    (cel / "resztka").mkdir(parents=True)                        # przerwana próba: katalog bez jarvo\start.py
    wstep = _PS_FUNKCJE.format(skrypt=PS1)
    r = _ps(wstep + f"function JarvoAdresKodu([string]$Sha) {{ '{adres}/app.tar.gz' }}\n"
                    f"JarvoKod '{SHA_JARVA}' '{cel}' '{pobrane}' '{sys.executable}'\n"
                    f"JarvoKod '{SHA_JARVA}' '{cel}' '{pobrane}' '{sys.executable}'\n")
    assert r.returncode == 0, r.stdout + r.stderr
    assert (cel / "jarvo" / "start.py").read_bytes() == b"# start" and (cel / "README.md").is_file()
    assert (cel / NOTATKA_PL).read_text(encoding="utf-8") == "treść", "polskie litery w nazwie pliku z archiwum"
    assert (cel / ".jarvo-wersja").read_text(encoding="utf-8").strip() == SHA_JARVA
    assert not (cel / "resztka").exists(), "niepełny katalog zastąpiony, nie zagnieżdżony"
    assert "juz jest" in r.stdout and not list(pobrane.glob("*.tar.gz"))
    zly = tmp_path / "program" / "app" / "zly"
    r = _ps(wstep + f"function JarvoAdresKodu([string]$Sha) {{ '{adres}/zly.tar.gz' }}\n"
                    f"JarvoKod '{SHA_JARVA}' '{zly}' '{pobrane}' '{sys.executable}'\n")
    assert r.returncode != 0 and "nie ma jarvo" in r.stdout + r.stderr and not zly.exists()


@pytest.mark.wymaga_bash
def test_bootstrap_sh_kod_jarva_z_archiwum(tmp_path, serwer):
    www, adres = serwer
    (www / "app.tar.gz").write_bytes(_archiwum_kodu(SHA_JARVA))
    program, pobrane = tmp_path / "program", tmp_path / "pobrane"
    app = program / "app" / SHA_JARVA[:12]
    (app / "resztka").mkdir(parents=True)
    r = _sh(f'source "{_msys(SH)}"\n'
            f"adres_kodu() {{ printf '%s\\n' '{adres}/app.tar.gz'; }}\n"
            f'SHA={SHA_JARVA}; PROGRAM="{_msys(program)}"; POBRANE="{_msys(pobrane)}"; DRY=0\n'
            "kod\nkod\n")
    assert r.returncode == 0, r.stdout + r.stderr
    assert (app / "jarvo" / "start.py").read_bytes() == b"# start"
    assert (app / ".jarvo-wersja").read_text(encoding="utf-8").strip() == SHA_JARVA
    assert not (app / "resztka").exists() and "już jest" in r.stdout


# ---------------------------------------------------------------- launcher i parser

def test_start_py_w_trybie_izolowanym_ignoruje_cudzy_pythonpath(tmp_path):
    obcy = tmp_path / "obcy" / "jarvo"
    obcy.mkdir(parents=True)
    (obcy / "__init__.py").write_text("raise SystemExit('cudzy pakiet jarvo')\n", encoding="utf-8")
    env = {**os.environ, "PYTHONPATH": str(obcy.parent), "PYTHONUTF8": "1"}
    r = subprocess.run([sys.executable, "-I", "-X", "utf8", str(REPO / "jarvo" / "start.py"), "--help"],
                       cwd=tmp_path, env=env, capture_output=True, text=True, encoding="utf-8", timeout=60)
    assert r.returncode == 0, r.stderr
    assert "użycie: jarvo" in r.stdout and "pokaż tę pomoc" in r.stdout and "cudzy" not in r.stdout + r.stderr
    r = subprocess.run([sys.executable, "-m", "jarvo", "status", "--help"], cwd=REPO, capture_output=True, text=True,
                       encoding="utf-8", env={**os.environ, "PYTHONUTF8": "1"}, timeout=60)
    assert r.returncode == 0 and "--json" in r.stdout


def test_start_py_wylacza_szukanie_programow_w_katalogu_biezacym(tmp_path):
    """Windows: launcher ustawia NoDefaultCurrentDirectoryInExePath=1 przed importem CLI (shutil.which i cmd.exe
    nie biorą uv.exe ani git.cmd z katalogu, w którym wpisano polecenie); na POSIX niczego nie zmienia."""
    kod = ("import os, runpy, sys\n"
           "os.environ.pop('NoDefaultCurrentDirectoryInExePath', None)\n"
           f"sys.argv = [{str(REPO / 'jarvo' / 'start.py')!r}, '--help']\n"
           "try:\n    runpy.run_path(sys.argv[0], run_name='__main__')\nexcept SystemExit:\n    pass\n"
           "print('ZMIENNA=' + str(os.environ.get('NoDefaultCurrentDirectoryInExePath')))\n")
    r = subprocess.run([sys.executable, "-I", "-X", "utf8", "-c", kod], cwd=tmp_path, capture_output=True, text=True,
                       encoding="utf-8", timeout=60)
    assert r.returncode == 0, r.stderr
    assert ("ZMIENNA=1" if WINDOWS else "ZMIENNA=None") in r.stdout


class AtrapaNadzorcyBezZnacznika:
    """Jak jarvo/nadzorca.py sprzed znacznika trwałego zatrzymania: kanał (polacz, status, stop) i stan z pliku."""
    CZAS_ZATRZYMANIA = 110.0

    def __init__(self, dziala=False, *, panel="dziala", powod_panelu=None):
        self.dziala, self.zatrzymania, self.argv = dziala, 0, None
        self.panel, self.powod_panelu = panel, powod_panelu
        self.stopy: list[dict] = []
        self.restarty: list[str] = []            # restart(nazwa) z kanału: usługa wstaje z nowym PID-em

    def polacz(self, u):
        if not self.dziala:
            raise ConnectionRefusedError("Nadzorca Jarva nie działa (atrapa)")
        return self

    def status(self):
        def pid(nazwa: str, baza: int) -> int:
            return baza + 10 * self.restarty.count(nazwa)
        return {"nadzorca": {"pid": 100, "stan": "dziala"},
                "uslugi": {"brama": {"stan": "dziala", "pid": pid("brama", 101), "pidy": [111], "gotowa": True,
                                     "restarty": self.restarty.count("brama")},
                           "panel": {"stan": self.panel, "pid": pid("panel", 102), "pidy": [112],
                                     "gotowa": self.panel == "dziala", "restarty": 2 + self.restarty.count("panel"),
                                     "ostatni_kod": 78 if self.panel == "postoj" else None,
                                     "powod": self.powod_panelu}}}

    def stop(self, czekaj: float = 0.0):
        self.dziala = False
        self.zatrzymania += 1
        self.stopy.append({"czekaj": czekaj})
        return {"ok": True}

    def restart(self, nazwa):
        self.restarty.append(nazwa)
        return {"ok": True}

    def stan_z_pliku(self, u):
        return {"dziala": False, "uslugi": {"brama": {"stan": "postój", "ostatni_kod": 78,
                                                       "powod": "brak klucza modelu"}}}

    def main(self, argv):
        self.argv = list(argv)
        return 0


class AtrapaNadzorcy(AtrapaNadzorcyBezZnacznika):
    """Jak jarvo/nadzorca.py ze znacznikiem `<stan>/zatrzymany.json` (oznacz, zdejmij, zatrzymany; stop z powodem)."""

    def __init__(self, *a, **kw):
        super().__init__(*a, **kw)
        self.znaczniki: list[tuple] = []

    def stop(self, czekaj: float = 0.0, powod: str = ""):
        wynik = super().stop(czekaj)
        self.stopy[-1]["powod"] = powod
        return {**wynik, "trwale": True}

    def oznacz_zatrzymanie(self, u, powod=""):
        self.znaczniki.append(("oznacz", powod))
        (u.stan / "zatrzymany.json").write_text(json.dumps({"wersja": 1, "kiedy": "2026-10-25T10:00:00",
                                                            "powod": powod, "pid": 1}), encoding="utf-8")

    def zdejmij_zatrzymanie(self, u):
        self.znaczniki.append(("zdejmij",))
        (u.stan / "zatrzymany.json").unlink(missing_ok=True)
        return True

    def zatrzymany(self, u):
        return (u.stan / "zatrzymany.json").is_file()


class AtrapaAutostartu:
    """Jak jarvo/autostart.py: wlacz(start=True) od razu uruchamia nadzorcę mechanizmem systemu; `blad` = wlacz
    rzuca BladAutostartu (np. brak user busa systemd)."""

    class BladAutostartu(RuntimeError):
        pass

    def __init__(self, nadzorca: AtrapaNadzorcyBezZnacznika | None = None, *, mechanizm="harmonogram", blad=None):
        self.nadzorca, self.mechanizm, self.blad = nadzorca, mechanizm, blad
        self.wlaczony, self.argv, self.env, self.wywolania = False, None, None, []

    def wlacz(self, u, argv, wykonaj=None, *, start=True, log=print, env=None, **_kw):
        self.wywolania.append(("wlacz", start))
        if self.blad:
            raise self.BladAutostartu(self.blad)
        zmieniony = not self.wlaczony or self.argv != list(argv)
        self.wlaczony, self.argv, self.env = True, list(argv), env
        if start and self.nadzorca is not None:
            self.nadzorca.dziala = True
        return {"system": "atrapa", "mechanizm": self.mechanizm, "zmieniony": zmieniony, "uruchomiony": start,
                "uwagi": []}

    def wylacz(self, u, wykonaj=None, *, env=None, log=print, **_kw):
        self.wlaczony, self.argv = False, None
        self.wywolania.append(("wylacz",))
        return {"usuniety": True, "uwagi": []}

    def stan(self, u, wykonaj=None, *, env=None, **_kw):
        return {"wlaczony": self.wlaczony, "nasz": True, "mechanizm": self.mechanizm if self.wlaczony else None,
                "opis": "włączony (zadanie Harmonogramu Jarvo)" if self.wlaczony else "wyłączony"}


class RejestrAtrapa:
    """HKCU w pamięci, interfejs jarvo/zmiany_hosta.Rejestr (rejestru właściciela test nie dotyka)."""

    def __init__(self, path: str | None = r"C:\Narzedzia;%USERPROFILE%\bin;", typ: int = 2):
        self.wartosci = {} if path is None else {("Environment", "Path"): (path, typ)}
        self.zapisy, self.ogloszenia = [], 0

    def czytaj(self, klucz, nazwa):
        return self.wartosci.get((klucz, nazwa))

    def zapisz(self, klucz, nazwa, wartosc, typ):
        self.wartosci[(klucz, nazwa)] = (wartosc, typ)
        self.zapisy.append((klucz, nazwa, wartosc))

    def usun(self, klucz, nazwa):
        self.wartosci.pop((klucz, nazwa), None)

    def oglos(self):
        self.ogloszenia += 1


class AtrapaZmian:
    """Dziennik zmian hosta w pamięci z tymi samymi pomocnikami co jarvo/zmiany_hosta.py (plik, blok-rc,
    path-uzytkownika); pliki i bloki zapisuje naprawdę (w katalogu testu). `blad_pliku`: zapisz_plik rzuca OSError."""

    def __init__(self):
        self.lista = []
        self.blad_pliku: str | None = None

    def dopisz(self, u, rodzaj, **szczegoly):
        wpis = {"rodzaj": rodzaj, "szczegoly": {k: str(v) if isinstance(v, Path) else v for k, v in szczegoly.items()}}
        if wpis not in self.lista:
            self.lista.append(wpis)
        return wpis

    def wpisy(self, u):
        return [dict(w) for w in self.lista]

    def katalog_przed_zmiana(self, u, cel, dozwolone):
        if Path(cel).exists():
            return None
        self.dopisz(u, "katalog", sciezka=str(cel), dozwolone=sorted(dozwolone))
        return Path(cel)

    def zapisz_plik(self, u, sciezka, tresc, tryb=0o644):
        if self.blad_pliku:
            raise OSError(self.blad_pliku)
        dane = tresc.encode("utf-8") if isinstance(tresc, str) else tresc
        self.dopisz(u, "plik", sciezka=str(sciezka), sha256=hashlib.sha256(dane).hexdigest())
        if Path(sciezka).is_file() and Path(sciezka).read_bytes() == dane:
            return False
        Path(sciezka).parent.mkdir(parents=True, exist_ok=True)
        Path(sciezka).write_bytes(dane)
        if tryb is not None and not WINDOWS:
            os.chmod(sciezka, tryb)
        return True

    def dodaj_blok_rc(self, u, sciezka, tresc, znacznik="jarvo"):
        blok = f"# >>> {znacznik} >>>\n{tresc}\n# <<< {znacznik} <<<\n"
        self.dopisz(u, "blok-rc", sciezka=str(sciezka), znacznik=znacznik,
                    sha256=hashlib.sha256(blok.encode()).hexdigest())
        p = Path(sciezka)
        stary = p.read_text(encoding="utf-8") if p.exists() else ""
        if blok in stary:
            return False
        p.write_text(stary + ("\n" if stary and not stary.endswith("\n") else "") + blok, encoding="utf-8")
        return True

    def dodaj_do_path(self, u, katalog, *, rejestr=None):
        self.dopisz(u, "path-uzytkownika", wartosc=str(katalog))
        tekst, typ = rejestr.czytaj("Environment", "Path") or ("", 2)
        if any(c.strip().rstrip("\\").casefold() == str(katalog).rstrip("\\").casefold() for c in tekst.split(";")):
            return False
        nowa = f"{tekst.rstrip(';')};{katalog}" if tekst.strip(";") else str(katalog)
        rejestr.zapisz("Environment", "Path", nowa, typ)
        rejestr.oglos()
        return True


class _Status(BaseHTTPRequestHandler):
    tresc: dict = {}

    def do_GET(self):  # noqa: N802 - nazwa z http.server
        dane = json.dumps(self.tresc).encode("utf-8") if self.path == "/api/status" else b"nie ma"
        self.send_response(200 if self.path == "/api/status" else 404)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(dane)))
        self.end_headers()
        self.wfile.write(dane)

    def log_message(self, *_a):
        pass


# ---------------------------------------------------------------- instalator

HERMES_PIN = {"repo": "https://github.com/NousResearch/hermes-agent", "tag": "v2026.9.24", "commit": PIN,
              "wersja": "0.21.5", "dodatki": ["all"]}


def _migawka(katalog: Path) -> dict[str, bytes]:
    return {str(p.relative_to(katalog)): p.read_bytes() for p in sorted(katalog.rglob("*"))
            if p.is_file() and p.name != "instalacja.log"}


KROKI = ("Sprawdzenie komputera", "Katalogi", "uv", "Python 3.13", "Python 3.12", "Spis narzędzi", "Wersja Jarva",
         "Hermes", "Front panelu", "Bezpieczne ustawienia Hermesa", "Klucz API bramy", "Przełączenie wersji",
         "Programy floty", "Flota", "Środowisko procesów", "Polecenie jarvo", "Autostart", "Serwis", "Panel")


# ---------------------------------------------------------------- z prawdziwymi modułami (po scaleniu etapu E3)

