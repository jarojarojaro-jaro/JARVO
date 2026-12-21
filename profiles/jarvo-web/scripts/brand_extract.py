#!/usr/bin/env python3
"""Ekstrakcja systemu designu ze strony (dembrandt) do brand kitu.

    python3 brand_extract.py <url> <slug> [--pages 3] [--kit <ścieżka w skarbcu>]

Zapisuje do <skarbiec>/brands/<slug>/ (skarbiec: JARVO_KNOWLEDGE_DIR):
  DESIGN.md (format Google DESIGN.md), tokens.json (W3C DTCG), dembrandt.json (surowe dane),
  wcag.json (kontrast), screenshots/viewport.png
--kit zmienia katalog docelowy (względny w skarbcu), np. strona referencyjna skilla inspiracje-stron:
  --kit inspiracje/strony/nieruchomosci/example.pl  (bez katalogu logo/ i bez szablonu BRAND.md: to nie marka klienta)
Na końcu JSON: {"kit": <katalog z „/”>, "design_md": true|false, "tokens": true|false}.

Ta sama logika co dawny brand_extract.sh (docs/NATYWNIE.md F02). dembrandt uruchamia Node na skrypcie paczki
z NODE_PATH (audit.program_npm, bez .cmd). Sam otwiera tylko przeglądarkę Playwrighta (bez ścieżki programu, a tej
Jarvo nie pobiera), więc skrypt na czas każdego przebiegu uruchamia Google Chrome z systemu (CHROME_PATH,
jarvo/chrome.py) z `--headless=new`, własnym profilem w katalogu roboczym i portem DevTools od systemu na 127.0.0.1,
a dembrandt łączy się z nim przez BROWSER_CDP_ENDPOINT; `--no-sandbox` tylko tam, gdzie piaskownica Chromium nie
ruszy (audit.bez_piaskownicy). Bez Chrome kończy się zdaniem, jak go zainstalować: dembrandt pobrałby inaczej
przeglądarkę z sieci bez sumy.
"""
from __future__ import annotations

import contextlib
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from audit import bez_piaskownicy, brak_chrome, chrome_path, program_npm, utf8  # noqa: E402

UZYCIE = "Użycie: brand_extract.py <url> <slug> [--pages N] [--kit <ścieżka w skarbcu>]"
CZAS_STARTU_CHROME = 30.0


def blad(tekst: str, kod: int = 2) -> int:
    print(tekst, file=sys.stderr)
    return kod


@contextlib.contextmanager
def chrome_cdp(profil: Path):
    """Google Chrome z systemu w tle na czas jednego przebiegu dembrandt; daje adres BROWSER_CDP_ENDPOINT. Port
    DevTools wybiera system (`--remote-debugging-port=0`, Chrome zapisuje go w DevToolsActivePort profilu)."""
    chrome = chrome_path()
    if not chrome or not Path(chrome).is_file():
        raise RuntimeError(brak_chrome())
    argv = [chrome, "--headless=new", f"--user-data-dir={profil}", "--remote-debugging-port=0", "--no-first-run",
            "--no-default-browser-check", "--disable-extensions", "--disable-blink-features=AutomationControlled",
            *(["--no-sandbox"] if bez_piaskownicy() else []), "about:blank"]
    proc = subprocess.Popen(argv, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        plik, koniec = profil / "DevToolsActivePort", time.monotonic() + CZAS_STARTU_CHROME
        port = ""
        while not port and proc.poll() is None and time.monotonic() < koniec:
            with contextlib.suppress(OSError):
                port = plik.read_text(encoding="utf-8").split("\n", 1)[0].strip()
            if not port:
                time.sleep(0.1)
        if not port.isdigit():
            raise RuntimeError(f"Google Chrome ({chrome}) nie otworzył portu DevTools w {CZAS_STARTU_CHROME:g} s")
        yield f"http://127.0.0.1:{port}"
    finally:
        proc.terminate()
        try:
            proc.wait(10)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait()


def najnowszy(wzor: str, katalog: Path) -> Path | None:
    pliki = sorted(katalog.glob(wzor), key=lambda p: p.stat().st_mtime, reverse=True)
    return pliki[0] if pliki else None


def main(argv: list[str] | None = None) -> int:
    utf8()
    args = list(sys.argv[1:] if argv is None else argv)
    if len(args) < 2 or args[0] in ("-h", "--help"):
        return blad(UZYCIE)
    url, slug, reszta = args[0], args[1], args[2:]
    strony, kit_rel = "3", f"brands/{slug}"
    while reszta:
        if reszta[0] in ("--pages", "--kit") and len(reszta) > 1:
            if reszta[0] == "--pages":
                strony = reszta[1]
            else:
                kit_rel = reszta[1]
            reszta = reszta[2:]
        else:
            return blad(UZYCIE)
    if (not kit_rel or kit_rel.startswith("/") or ".." in kit_rel or "\\" in kit_rel
            or re.match(r"[A-Za-z]:", kit_rel)):
        return blad('--kit: ścieżka względna w skarbcu, bez ".."')
    dembrandt = program_npm("dembrandt")
    if not dembrandt:
        return blad("brak dembrandt (paczka npm floty w NODE_PATH, infra/node/package.json)", 1)

    if not os.environ.get("JARVO_KNOWLEDGE_DIR"):
        return blad("brak JARVO_KNOWLEDGE_DIR w otoczeniu (lub podaj --kit)")
    skarbiec = Path(os.environ["JARVO_KNOWLEDGE_DIR"])
    kit = skarbiec / kit_rel.rstrip("/")
    marka = kit_rel.startswith("brands/")
    (kit / "screenshots").mkdir(parents=True, exist_ok=True)
    if marka:
        (kit / "logo").mkdir(parents=True, exist_ok=True)

    praca = Path(tempfile.mkdtemp(prefix="brand_extract-"))
    try:
        wspolne = [*(["--no-sandbox"] if bez_piaskownicy() else []), "--crawl", strony, "--slow"]
        print("▶ dembrandt: surowe dane", file=sys.stderr, flush=True)
        with chrome_cdp(praca / "profil-1") as cdp, open(kit / "dembrandt.json", "wb") as f:
            kod = subprocess.run([*dembrandt, url, *wspolne, "--json-only"], cwd=praca,
                                 env={**os.environ, "BROWSER_CDP_ENDPOINT": cdp},
                                 stdin=subprocess.DEVNULL, stdout=f).returncode
        if kod:
            return blad(f"✗ dembrandt zakończył się kodem {kod}", kod)
        print("▶ dembrandt: DESIGN.md + tokeny DTCG + WCAG + zrzut", file=sys.stderr, flush=True)
        with chrome_cdp(praca / "profil-2") as cdp:
            subprocess.run([*dembrandt, url, *wspolne, "--design-md", "--dtcg", "--wcag", "--screenshot",
                            str(kit / "screenshots" / "viewport.png")], cwd=praca,
                           env={**os.environ, "BROWSER_CDP_ENDPOINT": cdp}, stdin=subprocess.DEVNULL,
                           stdout=subprocess.DEVNULL)

        # dembrandt zapisuje eksporty do output/<domena>/ w katalogu roboczym
        if design := najnowszy("output/*/DESIGN.md", praca):
            shutil.copyfile(design, kit / "DESIGN.md")
        if tokeny := najnowszy("output/*/*.tokens.json", praca):
            shutil.copyfile(tokeny, kit / "tokens.json")
    except RuntimeError as e:
        return blad(f"✗ {e}", 1)
    finally:
        shutil.rmtree(praca, ignore_errors=True)

    try:
        d = json.loads((kit / "dembrandt.json").read_text(encoding="utf-8"))
        wcag = (d.get("wcag") or d.get("contrast") or {}) if isinstance(d, dict) else {}
        (kit / "wcag.json").write_text(json.dumps(wcag, ensure_ascii=False, indent=1), encoding="utf-8")
    except (OSError, ValueError):
        pass
    szablon = skarbiec / "brands" / "_szablon" / "BRAND.md"
    if marka and not (kit / "BRAND.md").is_file() and szablon.is_file():
        shutil.copyfile(szablon, kit / "BRAND.md")

    print(json.dumps({"kit": kit.as_posix(), "design_md": (kit / "DESIGN.md").is_file(),
                      "tokens": (kit / "tokens.json").is_file()}, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    sys.exit(main())
