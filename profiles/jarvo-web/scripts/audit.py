#!/usr/bin/env python3
"""Audyt strony: Lighthouse (mobile + desktop), axe-core, linkinator, seo_check, security_check, zrzuty.

    python3 audit.py <url> [outdir=out/audyt]

Każde narzędzie działa niezależnie: awaria jednego nie przerywa reszty i trafia do summary.json (na stdout), a status
każdego narzędzia na stderr. Raporty narzędzi leżą obok: lighthouse-{mobile,desktop}.report.{json,html}, axe.json,
links.json, seo.json, security.json, screenshots/ i <narzędzie>.log z wyjściem. `security_check.py url` tylko na podglądzie
na tym komputerze (localhost); każdy inny adres dostaje `security_check.py naglowki`: jedno żądanie na domenę.

Raporty poprzedniego audytu w tym samym katalogu znikają na starcie, więc pole narzędzia, które teraz padło, jest
w summary.json puste, a `nieudane` mówi, które to i dlaczego. Kod wyjścia: 0 = każde narzędzie oddało wynik (także ze
znaleziskami), 1 = któreś nie, 2 = brak adresu.

Ta sama logika co dawny audit.sh, ale w Pythonie (bash 3.2 na macOS nie zna tablic asocjacyjnych, a Windows nie ma
basha poza Git Bash; docs/NATYWNIE.md F02). Narzędzia npm (lighthouse, linkinator) uruchamia Node na skrypcie `bin`
z package.json paczki znalezionej w NODE_PATH, a nie przez nakładki z node_modules/.bin: na Windows to pliki .cmd,
a cmd.exe rozbija adres z „&” na dwa polecenia. Chrome: CHROME_PATH (Google Chrome z systemu, jarvo/chrome.py),
bez niego zdanie z JARVO_CHROME_BRAK (jak zainstalować).
`--no-sandbox` tylko tam, gdzie piaskownica Chromium nie ruszy: root, kontener, Linux
z apparmor_restrict_unprivileged_userns=1 (jak Hermes, browser/launcher.py).
"""
from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
import urllib.parse
from pathlib import Path

HERE = Path(__file__).resolve().parent


# ------------------------------------------------------------------ wspólne z brand_extract.py

def chrome_path() -> str | None:
    """Chrome skryptów: CHROME_PATH (Google Chrome z systemu)."""
    return os.environ.get("CHROME_PATH") or None


def brak_chrome() -> str:
    """Jedno zdanie bez Google Chrome: JARVO_CHROME_BRAK ze środowiska Jarva (jarvo/chrome.py, z poleceniem
    instalacji dla tego systemu), poza Jarvem strona Google."""
    return (os.environ.get("JARVO_CHROME_BRAK")
            or "Brak Google Chrome: zainstaluj go ze strony https://www.google.com/chrome.")


def bez_piaskownicy(platforma: str | None = None) -> bool:
    """Czy Chromium potrzebuje --no-sandbox: tylko Linux jako root, w kontenerze albo z zakazem przestrzeni nazw
    użytkownika bez profilu AppArmor (Ubuntu 23.10+). Windows i macOS: piaskownica zawsze działa."""
    if not (platforma or sys.platform).startswith("linux"):
        return False
    if os.geteuid() == 0 or Path("/.dockerenv").exists():
        return True
    try:
        if "docker" in Path("/proc/1/cgroup").read_text(encoding="utf-8", errors="replace"):
            return True
    except OSError:
        pass
    try:
        return Path("/proc/sys/kernel/apparmor_restrict_unprivileged_userns").read_text(encoding="utf-8").strip() == "1"
    except OSError:
        return False


def katalog_paczki(pakiet: str) -> Path | None:
    """Katalog paczki npm floty z NODE_PATH."""
    for katalog in filter(None, os.environ.get("NODE_PATH", "").split(os.pathsep)):
        if (Path(katalog) / pakiet / "package.json").is_file():
            return Path(katalog) / pakiet
    return None


def program_npm(pakiet: str, nazwa: str | None = None) -> list[str] | None:
    """Polecenie narzędzia npm: [node, skrypt `bin` z package.json paczki z NODE_PATH]; zapas: program z PATH."""
    nazwa = nazwa or pakiet
    node = shutil.which("node")
    katalog = katalog_paczki(pakiet)
    if node and katalog:
        try:
            bin_ = json.loads((katalog / "package.json").read_text(encoding="utf-8")).get("bin")
        except (OSError, ValueError):
            bin_ = None
        skrypt = bin_ if isinstance(bin_, str) else (bin_ or {}).get(nazwa)
        if skrypt and (katalog / skrypt).is_file():
            return [node, str(katalog / skrypt)]
    sciezka = shutil.which(nazwa)
    return [sciezka] if sciezka else None


# ------------------------------------------------------------------ audyt

NARZEDZIA = ("lighthouse-mobile", "lighthouse-desktop", "axe", "links", "seo", "security", "screenshots")


class Audyt:
    def __init__(self, url: str, out: Path):
        self.url, self.out = url, out
        self.status: dict[str, str] = {}

    def _start(self, nazwa: str, argv: list[str] | None) -> bool:
        print(f"▶ {nazwa}", file=sys.stderr, flush=True)
        if argv is None:
            self.status[nazwa] = "brak programu (NODE_PATH bez paczki npm albo brak node)"
        return argv is not None

    def run(self, nazwa: str, argv: list[str] | None) -> None:
        """Narzędzie z wyjściem i błędami w <nazwa>.log; kod różny od 0 = błąd."""
        if not self._start(nazwa, argv):
            return
        log = self.out / f"{nazwa}.log"
        try:
            with open(log, "wb") as f:
                kod = subprocess.run(argv, stdin=subprocess.DEVNULL, stdout=f, stderr=subprocess.STDOUT).returncode
        except OSError as e:
            log.write_text(f"{argv[0]}: {e}\n", encoding="utf-8")
            kod = 127
        self.status[nazwa] = "ok" if kod == 0 else f"błąd (zob. {log.as_posix()})"

    def run_findings(self, nazwa: str, argv: list[str] | None, kopia: str | None = None) -> None:
        """Jak run, ale kod 1 z poprawnym JSON-em na wyjściu = narzędzie działa i coś znalazło (seo, linki, security).
        Wyjście w <nazwa>.log (i w `kopia`), błędy w <nazwa>.err."""
        if not self._start(nazwa, argv):
            return
        log, err = self.out / f"{nazwa}.log", self.out / f"{nazwa}.err"
        try:
            with open(log, "wb") as f_out, open(err, "wb") as f_err:
                kod = subprocess.run(argv, stdin=subprocess.DEVNULL, stdout=f_out, stderr=f_err).returncode
        except OSError as e:
            err.write_text(f"{argv[0]}: {e}\n", encoding="utf-8")
            kod = 127
        wynik = _json(log)
        if isinstance(wynik, dict) and wynik.get("error"):         # seo_check: strona nie odpowiedziała, to nie znalezisko
            self.status[nazwa] = f"błąd: {wynik['error']}"
            return
        if kod == 0:
            self.status[nazwa] = "ok"
        elif kod == 1 and wynik is not None:
            self.status[nazwa] = "ok (są znaleziska)"
        else:
            self.status[nazwa] = f"błąd (zob. {log.as_posix()}, {err.as_posix()})"
            return
        if kopia:
            shutil.copyfile(log, self.out / kopia)

    def nieudane(self) -> dict[str, str]:
        """Narzędzia, które nie oddały wyniku, z przyczyną."""
        return {k: v for k, v in self.status.items() if not v.startswith("ok")}


def _json(p: Path):
    try:
        return json.loads(p.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None


# ------------------------------------------------------------------ druga próba linków
# linkinator pyta 10 adresów naraz, więc serwer z limitem żądań odpowiada 429 („zwolnij”), a linkinator wpisuje to
# jako BROKEN. Pierwsza sesja 26.10: 27 „martwych linków” enigmalabz.com, które w przeglądarce działały. Kody chwilowe
# sprawdzamy więc drugi raz po kolei, z przerwą, z uszanowaniem Retry-After; co dalej ogranicza, to `NIESPRAWDZONY`
# (nie błąd strony), a do raportu trafiają tylko linki z trwałym błędem.
KODY_CHWILOWE = {0, 408, 425, 429, 500, 502, 503, 504}
PONOWNIE_MAKS = 60              # linków w drugiej próbie
PONOWNIE_CZAS_S = 150.0         # cała druga próba, żeby audyt nie przekroczył limitu terminala agenta
UA = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36 Jarvo-audyt"


def _kod_http(url: str, timeout: float = 20.0) -> tuple[int, float]:
    """(kod HTTP, Retry-After w sekundach albo 0); 0 = brak odpowiedzi (sieć, czas)."""
    import urllib.error
    import urllib.request
    zadanie = urllib.request.Request(url, headers={"User-Agent": UA, "Accept": "text/html,*/*;q=0.8"})
    try:
        with urllib.request.urlopen(zadanie, timeout=timeout) as r:   # noqa: S310 (adres z audytowanej strony, http/https)
            return r.status, 0.0
    except urllib.error.HTTPError as e:
        try:
            po = float(e.headers.get("Retry-After") or 0)
        except (TypeError, ValueError):
            po = 0.0
        return e.code, po
    except (urllib.error.URLError, OSError, ValueError):
        return 0, 0.0


def sprawdz_ponownie(linki: list[dict], *, kod_http=_kod_http, czekaj=None, zegar=None, przerwa: float = 1.5,
                     proby: int = 3) -> int:
    """Linki BROKEN z kodem chwilowym pytane jeszcze raz, po jednym: odpowiedź < 400 = OK, trwały błąd = BROKEN,
    dalej chwilowy = NIESPRAWDZONY. Zapisuje `pierwszy_status` i `status` po drugiej próbie; zwraca liczbę zmienionych."""
    import time
    czekaj = czekaj or time.sleep
    zegar = zegar or time.monotonic
    do_sprawdzenia = [x for x in linki if x.get("state") == "BROKEN" and (x.get("status") or 0) in KODY_CHWILOWE
                      and str(x.get("url") or "").startswith(("http://", "https://"))][:PONOWNIE_MAKS]
    koniec = zegar() + PONOWNIE_CZAS_S
    for x in do_sprawdzenia:
        x["pierwszy_status"] = x.get("status") or 0
        if zegar() >= koniec:
            x["state"] = "NIESPRAWDZONY"
            continue
        kod = 0
        for proba in range(proby):
            kod, po = kod_http(x["url"])
            if kod not in KODY_CHWILOWE or zegar() >= koniec:
                break
            czekaj(min(max(po, przerwa * (proba + 2)), 10.0))
        x["status"] = kod
        x["state"] = "OK" if 0 < kod < 400 else ("NIESPRAWDZONY" if kod in KODY_CHWILOWE else "BROKEN")
        czekaj(przerwa)
    return len(do_sprawdzenia)


def flagi_chrome() -> str:
    return " ".join(["--headless=new", *(["--no-sandbox"] if bez_piaskownicy() else []), "--disable-gpu"])


def tryb_bezpieczenstwa(url: str) -> str:
    """`url` (HTML i skrypty) tylko na podglądzie na tym komputerze; produkcja: `naglowki`, jedno żądanie na domenę
    (SEOHost 18.11 zablokował IP po skanie 12 domen)."""
    return "url" if urllib.parse.urlsplit(url).hostname in ("localhost", "127.0.0.1", "::1") else "naglowki"


def usun_stare_raporty(out: Path) -> None:
    """Raporty poprzedniego audytu w tym samym katalogu: `podsumowanie` i oglądający zrzuty wzięliby je za wynik
    narzędzia, które teraz padło. Innych plików (notatki, wrogie/) nie rusza."""
    stare = [out / f"lighthouse-{ff}.report.{roz}" for ff in ("mobile", "desktop") for roz in ("json", "html")]
    stare += [out / n for n in ("axe.json", "links.json", "seo.json", "security.json", "summary.json",
                                "screenshots/screenshots.json")]
    stare += [out / f"{n}.{roz}" for n in NARZEDZIA for roz in ("log", "err")]
    stare += [p for p in (out / "screenshots").glob("*.png") if p.stem.isdigit()]       # <szerokość>.png
    for p in stare:
        p.unlink(missing_ok=True)


def podsumowanie(out: Path) -> dict:
    summary = {"lighthouse": {}, "axe": None, "links": None, "seo": None, "security": None, "screenshots": None}
    for ff in ("mobile", "desktop"):
        d = _json(out / f"lighthouse-{ff}.report.json")
        if not isinstance(d, dict) or (d.get("runtimeError") or {}).get("code"):       # raport z błędem ma same zera
            continue
        cats = {k: None if v.get("score") is None else round(v["score"] * 100) for k, v in d.get("categories", {}).items()}
        audits = d.get("audits", {})
        vit = {k: audits.get(k, {}).get("displayValue") for k in ("largest-contentful-paint", "cumulative-layout-shift",
                                                                   "total-blocking-time", "first-contentful-paint")}
        # skrypty i zasoby firm trzecich (analityka, czaty, piksele, fonty z CDN): waga i czas pracy na wątku głównym;
        # Lighthouse 13: `third-parties-insight` (mainThreadTime), starsze: `third-party-summary` (blockingTime)
        tpa = audits.get("third-parties-insight") or audits.get("third-party-summary") or {}
        tp = (tpa.get("details") or {}).get("items") or []

        def nazwa(e):
            return e.get("text") if isinstance(e, dict) else e
        firmy = sorted(({"firma": nazwa(i.get("entity")), "kb": round((i.get("transferSize") or 0) / 1024),
                         "watek_ms": round(i.get("mainThreadTime", i.get("blockingTime")) or 0)} for i in tp),
                       key=lambda x: (-x["watek_ms"], -x["kb"]))
        trzecie = {"kb": sum(x["kb"] for x in firmy), "watek_ms": sum(x["watek_ms"] for x in firmy), "firmy": firmy[:5]}
        summary["lighthouse"][ff] = {"scores": cats, "vitals": vit,
                                     "strona_kb": round((audits.get("total-byte-weight", {}).get("numericValue") or 0) / 1024),
                                     "firmy_trzecie": trzecie}
    wyciagi = {
        "axe": ("axe.json", lambda d: d.get("by_impact")),
        "seo": ("seo.json", lambda d: d.get("summary")),
        "security": ("security.json", lambda d: d.get("podsumowanie")),
        "screenshots": ("screenshots/screenshots.json",
                        lambda d: [{"width": r["width"], "horizontal_scroll": r["horizontal_scroll"]}
                                   for r in d.get("results", [])]),
    }
    for klucz, (plik, wyciag) in wyciagi.items():
        f = out / plik
        if f.exists():
            try:
                summary[klucz] = wyciag(json.loads(f.read_text(encoding="utf-8")))
            except Exception as exc:  # noqa: BLE001 (nieczytelny raport jednego narzędzia nie psuje reszty)
                summary[klucz] = f"nieczytelne: {exc}"
    f = out / "links.json"
    if f.exists():
        try:
            d = json.loads(f.read_text(encoding="utf-8"))
            linki = d.get("links", [])
            broken = [link for link in linki if link.get("state") == "BROKEN"]
            niesprawdzone = [link for link in linki if link.get("state") == "NIESPRAWDZONY"]
            summary["links"] = {"checked": len(linki), "broken": len(broken),
                                "examples": [f"{b.get('url')} ({b.get('status')})" for b in broken[:10]]}
            if niesprawdzone:
                summary["links"]["niesprawdzone"] = len(niesprawdzone)
                summary["links"]["uwaga"] = ("serwer ogranicza liczbę żądań (np. 429) także przy wolnej drugiej próbie: "
                                             "to nie są martwe linki, sprawdź je w przeglądarce, zanim cokolwiek zgłosisz")
                summary["links"]["niesprawdzone_przyklady"] = [n.get("url") for n in niesprawdzone[:5]]
        except Exception as exc:  # noqa: BLE001
            summary["links"] = f"nieczytelne: {exc}"
    return summary


def utf8() -> None:
    """Wyjście w UTF-8 także bez PYTHONUTF8 (Hermes czyta UTF-8; strona kodowa Windows nie zna „▶”)."""
    for strumien in (sys.stdout, sys.stderr):
        try:
            strumien.reconfigure(encoding="utf-8", errors="replace")
        except (AttributeError, ValueError, OSError):
            pass


def main(argv: list[str] | None = None) -> int:
    args = list(sys.argv[1:] if argv is None else argv)
    utf8()
    if not args or args[0] in ("-h", "--help"):
        print("Użycie: audit.py <url> [outdir]", file=sys.stderr)
        return 2
    url = args[0]
    out = Path(args[1] if len(args) > 1 else "out/audyt")
    out.mkdir(parents=True, exist_ok=True)
    usun_stare_raporty(out)
    chrome = chrome_path()
    if chrome:
        os.environ["CHROME_PATH"] = chrome             # Lighthouse (chrome-launcher) i skrypty .cjs biorą ją z env
    else:
        print(brak_chrome(), file=sys.stderr)          # Lighthouse, axe i zrzuty bez niego nie ruszą
    node = shutil.which("node")
    a = Audyt(url, out)
    lh = program_npm("lighthouse")
    wspolne = [url, "--quiet", f"--chrome-flags={flagi_chrome()}"]
    raporty = ["--output=json", "--output=html"]
    a.run("lighthouse-mobile", lh and [*lh, *wspolne, *raporty, f"--output-path={out / 'lighthouse-mobile'}",
                                       "--form-factor=mobile"])
    a.run("lighthouse-desktop", lh and [*lh, *wspolne, "--preset=desktop", *raporty,
                                        f"--output-path={out / 'lighthouse-desktop'}"])
    a.run("axe", node and [node, str(HERE / "a11y.cjs"), url, str(out / "axe.json")])
    linkinator = program_npm("linkinator")
    poczatek = url[:-1] if url.endswith("/") else url                 # tylko linki tej strony (jak ${URL%/})
    a.run_findings("links", linkinator and [*linkinator, url, "--recurse", "--format", "JSON", "--timeout", "15000",
                                            "--concurrency", "10", "--skip", f"^(?!{poczatek})"], kopia="links.json")
    linki = _json(out / "links.json")
    if isinstance(linki, dict) and isinstance(linki.get("links"), list) and sprawdz_ponownie(linki["links"]):
        (out / "links.json").write_text(json.dumps(linki, ensure_ascii=False, indent=1), encoding="utf-8")
    a.run_findings("seo", [sys.executable, str(HERE / "seo_check.py"), url, "--json"], kopia="seo.json")
    a.run_findings("security", [sys.executable, str(HERE / "security_check.py"), tryb_bezpieczenstwa(url), url, "--json"],
                   kopia="security.json")
    a.run("screenshots", node and [node, str(HERE / "screenshots.cjs"), url, str(out / "screenshots")])

    summary = podsumowanie(out)
    nieudane = a.nieudane()
    if nieudane:
        summary["nieudane"] = nieudane
    (out / "summary.json").write_text(json.dumps(summary, ensure_ascii=False, indent=1), encoding="utf-8")
    print(json.dumps(summary, ensure_ascii=False, indent=1))
    print("Status narzędzi:", file=sys.stderr)
    for k, v in a.status.items():
        print(f"  {k}: {v}", file=sys.stderr)
    if nieudane:
        print(f"✗ Audyt niepełny, bez wyniku: {', '.join(nieudane)}", file=sys.stderr)
    return 1 if nieudane else 0


if __name__ == "__main__":
    sys.exit(main())
