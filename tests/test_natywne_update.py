"""`jarvo update` i `jarvo uninstall` natywnie (docs/NATYWNIE.md: N09, N11, c4, S09, D07, D08, N15, etap E13).

Aktualizacja na atrapach (instalator nowej wersji, `jarvo doctor --json` i procesy podaje Zaplecze, GitHub to serwer
na 127.0.0.1 z portów prób 19220–19229): ref instalacji (--ref zapamiętany, nowszy `.jarvo-ref` z ponownej instalacji
wygrywa), klucz tylko w nagłówku do API (bez przeniesienia na codeload po przekierowaniu) i nigdy w wyjściu, w logu ani
w otoczeniu programów; ta sama wersja = nic; nowa wersja obok starej z opcjami tej instalacji; urwane pobieranie
(IncompleteRead) i uszkodzone archiwum pobierane jeszcze raz; powrót instalatorem poprzedniej wersji przy błędzie po
przełączeniu, przy regresji doctora i przy nieprzewidzianym wyjątku (stan „failed”, bez śladu stosu na ekranie);
awaryjny current.json; jedna aktualizacja naraz; sprzątanie starych wersji poza tymi, z których coś korzysta (także
wstrzymane przez proces, którego ścieżki nie widać); nowy Python przy tym samym pinie Hermesa i locku venvu = katalogi
obok (atrapy git i uv z testów Hermesa i instalatora). Pomocnik dla panelu (kontrakt update-request i update.json
z hq/plugin/plugin_api.py): pierwsze sprawdzenie, przerwana aktualizacja, błąd obiegu i sygnał końca; całość od
przycisku do końca: prawdziwy nadzorca z usługą `aktualizacje`, prawdziwy plugin_api (TestClient) i prawdziwe
`jarvo update` w tle na atrapie instalatora.

Odinstalowanie na atrapach: zgoda (bez terminala tylko z --yes, pytania na stderr), stop, procesy Jarva bez tego
procesu i jego przodków, autostart off, dziennik zmian hosta od końca (wpis pliku z korzenia zapomniany, nie usuwany),
klucz GitHuba z magazynu (atrapa: magazynu właściciela test nie dotyka), dane tylko z --all, obce pliki zostają, skan
śladów; na Windows proces sprzątający (PowerShell bez cudzysłowów, apostrofy typograficzne; prawdziwy przebieg na
katalogu testu, bez RunOnce) i polecenie RunOnce z warunkiem (prawdziwy cmd.exe na katalogu testu). Lista procesów,
usuwanie drzew (tylko do odczytu, junction, zablokowany plik) i dopasowanie ścieżek na prawdziwym systemie. Bootstrap
zapisuje `.jarvo-ref` dla `jarvo update`.
"""
from __future__ import annotations

import hashlib
import io
import json
import os
import re
import shutil
import signal
import stat
import subprocess
import sys
import tarfile
import threading
import time
import urllib.parse
from functools import partial
from http.server import BaseHTTPRequestHandler, SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

import pytest

import atrapy
from conftest import REPO, WINDOWS, uruchom_bash

sys.path.insert(0, str(REPO))

PORTY = range(19220, 19230)                  # porty prób obszaru update-uninstall
REPO_GH = "jarojarojaro-jaro/JARVO"
KLUCZ = "klucz-testowy-0123456789-abcdef"     # nie wygląda jak prawdziwy klucz GitHuba (validate.py)
PS1 = REPO / "jarvo" / "bootstrap" / "install.ps1"
SH = REPO / "jarvo" / "bootstrap" / "install.sh"


def _sha1(tekst: str) -> str:
    return hashlib.sha1(tekst.encode("utf-8")).hexdigest()


SHA_STARA, SHA_NOWA, SHA_INNA = _sha1("stara"), _sha1("nowa"), _sha1("inna")


# ---------------------------------------------------------------- instalacja na atrapach

def _kod(katalog: Path, sha: str | None, *, ref: str | None = None, sumy: tuple[str, ...] = ()) -> Path:
    """Katalog kodu Jarva: jarvo/start.py, manifest z podanymi sumami, `.jarvo-wersja` i `.jarvo-ref`."""
    (katalog / "jarvo").mkdir(parents=True, exist_ok=True)
    (katalog / "jarvo" / "start.py").write_text("# atrapa\n", encoding="utf-8")
    (katalog / "vendor").mkdir(exist_ok=True)
    narz = {f"n{i}": {"wersja": "1", "pliki": {"windows-x64": {"sha256": s}}} for i, s in enumerate(sumy)}
    (katalog / "vendor" / "natywne.lock.json").write_text(json.dumps({"version": 1, "hermes": {}, "narzedzia": narz}),
                                                          encoding="utf-8")
    if sha:
        (katalog / ".jarvo-wersja").write_text(sha + "\n", encoding="utf-8")
    if ref:
        (katalog / ".jarvo-ref").write_text(ref + "\n", encoding="utf-8")
    return katalog


class Nadzorca:
    """Jak jarvo/nadzorca.py: kanał (polacz, status, stop), znacznik zatrzymania i stan z pliku."""
    CZAS_ZATRZYMANIA = 1.0

    def __init__(self, dziala: bool = False):
        self.dziala, self.stopy, self.znaczniki = dziala, [], []

    def polacz(self, u):
        if not self.dziala:
            raise ConnectionRefusedError("atrapa: nadzorca nie działa")
        return self

    def status(self):
        return {"nadzorca": {"pid": 1, "stan": "dziala"}, "uslugi": {}}

    def stop(self, czekaj: float = 0.0, powod: str = ""):
        self.dziala = False
        self.stopy.append(powod)
        return {"ok": True, "trwale": True}

    def stan_z_pliku(self, u):
        return {"dziala": self.dziala}

    def oznacz_zatrzymanie(self, u, powod=""):
        self.znaczniki.append(("oznacz", powod))
        (u.stan / "zatrzymany.json").write_text("{}", encoding="utf-8")

    def zdejmij_zatrzymanie(self, u):
        self.znaczniki.append(("zdejmij",))
        (u.stan / "zatrzymany.json").unlink(missing_ok=True)
        return True


class Autostart:
    """Jak jarvo/autostart.py: stan i wylacz (tylko pamięć)."""

    class BladAutostartu(RuntimeError):
        pass

    def __init__(self, wlaczony: bool = False):
        self.wlaczony, self.wylaczenia = wlaczony, 0

    def stan(self, u, wykonaj=None, *, env=None, **_kw):
        return {"mechanizm": "harmonogram" if self.wlaczony else None, "wlaczony": self.wlaczony, "nasz": True,
                "nazwa": "Jarvo-test", "opis": "włączony (atrapa)" if self.wlaczony else "wyłączony"}

    def wylacz(self, u, wykonaj=None, *, env=None, log=None, **_kw):
        bylo, self.wlaczony = self.wlaczony, False
        self.wylaczenia += 1
        return {"nazwa": "Jarvo-test", "usuniety": bylo, "uwagi": []}


class Rejestr:
    """HKCU w pamięci (interfejs zmiany_hosta.Rejestr): rejestru właściciela test nie dotyka."""

    def __init__(self, path: str = r"C:\Narzedzia"):
        self.wartosci = {("Environment", "Path"): (path, 2)}

    def czytaj(self, klucz, nazwa):
        return self.wartosci.get((klucz, nazwa))

    def zapisz(self, klucz, nazwa, wartosc, typ):
        self.wartosci[(klucz, nazwa)] = (wartosc, typ)

    def usun(self, klucz, nazwa):
        self.wartosci.pop((klucz, nazwa), None)

    def oglos(self):
        pass


class Doctor:
    """Atrapa `Zaplecze.przechwyc` dla `jarvo doctor --json`: wyniki zależne od katalogu kodu (nazwa = sha12)."""

    def __init__(self, mapa: dict | None = None, domyslne=(("korzeń", "ok"), ("Hermes", "ok"))):
        self.mapa, self.domyslne, self.wywolania = dict(mapa or {}), list(domyslne), []

    def __call__(self, argv, *, env, cwd, czas=600):
        argv = [str(a) for a in argv]
        self.wywolania.append({"argv": argv, "env": dict(env)})
        app = Path(argv[5]).parent.parent.name
        wyniki = self.mapa.get(app, self.domyslne)
        if isinstance(wyniki, Exception):
            raise wyniki
        if wyniki is None:
            return 1, "Traceback: atrapa doctor nie działa"
        d = {"wyniki": [{"nazwa": n, "stan": s, "opis": "", "rada": ""} for n, s in wyniki],
             "bledy": sum(s == "blad" for _, s in wyniki), "uwagi": 0}
        return 0, "Uwaga przed JSON-em\n" + json.dumps(d, ensure_ascii=False)


# ---------------------------------------------------------------- serwer GitHuba na 127.0.0.1

class _Serwer(ThreadingHTTPServer):
    allow_reuse_address = os.name != "nt"
    daemon_threads = True


class _GitHub(BaseHTTPRequestHandler):
    """api.github.com (pod /api) i codeload.github.com (pod /codeload) dla jednego repo."""

    def log_message(self, *_a):
        pass

    def _odpowiedz(self, kod: int, tresc: bytes = b"", naglowki: dict | None = None) -> None:
        self.send_response(kod)
        for k, v in (naglowki or {}).items():
            self.send_header(k, v)
        self.send_header("Content-Length", str(len(tresc)))
        self.end_headers()
        self.wfile.write(tresc)

    def do_GET(self):
        s = self.server
        p = urllib.parse.urlsplit(self.path)
        s.zapytania.append({"sciezka": p.path, "zapytanie": p.query, "auth": self.headers.get("Authorization"),
                            "accept": self.headers.get("Accept")})
        api = f"/api/repos/{REPO_GH}"
        if p.path.startswith(f"{api}/commits/"):
            ref = urllib.parse.unquote(p.path.split("/commits/", 1)[1])
            if ref == "limit":
                return self._odpowiedz(403, b"{}", {"X-RateLimit-Remaining": "0"})
            if ref in s.prywatne and not self.headers.get("Authorization"):
                return self._odpowiedz(404, b"{}")
            sha = s.refy.get(ref)
            return self._odpowiedz(200, sha.encode()) if sha else self._odpowiedz(404, b"{}")
        if p.path.startswith(f"{api}/compare/"):
            baza, _, glowa = p.path.split("/compare/", 1)[1].partition("...")
            status = getattr(s, "porownania", {}).get((baza, glowa))
            return (self._odpowiedz(200, json.dumps({"status": status}).encode(), {"Content-Type": "application/json"})
                    if status else self._odpowiedz(404, b"{}"))
        if p.path == f"{api}/commits":
            return self._odpowiedz(200, json.dumps(s.lista).encode("utf-8"), {"Content-Type": "application/json"})
        if p.path.startswith(f"{api}/tarball/"):
            if "github" not in (self.headers.get("Accept") or ""):      # jak api.github.com: octet-stream = 415
                return self._odpowiedz(415, b"{}")
            sha = p.path.rsplit("/", 1)[1]
            return self._odpowiedz(302, b"", {"Location": f"/codeload/{REPO_GH}/tar.gz/{sha}?token=tymczasowy"})
        if p.path.startswith(f"/codeload/{REPO_GH}/tar.gz/"):
            sha = p.path.rsplit("/", 1)[1]
            if s.urwij.get(sha):                     # jak codeload: chunked zamknięte przed ostatnim kawałkiem
                s.urwij[sha] -= 1
                self.close_connection = True
                self.wfile.write(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n10\r\n" + b"x" * 16 + b"\r\n")
                return None
            kolejne = s.kolejne.get(sha)
            dane = kolejne.pop(0) if kolejne else s.archiwa.get(sha)
            return self._odpowiedz(200, dane) if dane else self._odpowiedz(404, b"")
        return self._odpowiedz(404, b"")


def _archiwum(sha: str, *, start: bool = True) -> bytes:
    bufor = io.BytesIO()
    pliki = {f"JARVO-{sha}/README.md": b"readme"}
    if start:
        pliki[f"JARVO-{sha}/jarvo/start.py"] = b"# start\n"
        pliki[f"JARVO-{sha}/vendor/natywne.lock.json"] = b'{"version": 1, "hermes": {}, "narzedzia": {}}'
    with tarfile.open(fileobj=bufor, mode="w:gz") as tf:
        for nazwa, dane in pliki.items():
            info = tarfile.TarInfo(nazwa)
            info.size = len(dane)
            tf.addfile(info, io.BytesIO(dane))
    return bufor.getvalue()


# ---------------------------------------------------------------- ref, wersja, klucz

# ---------------------------------------------------------------- GitHub: wersja i kod

# ---------------------------------------------------------------- jarvo update

def _kod_z_rdzeniem(katalog: Path, sha: str) -> Path:
    """Kod wersji z modułem natywnym: ma scripts/rdzen.py (rust/README.md)."""
    _kod(katalog, sha)
    (katalog / "scripts").mkdir()
    (katalog / "scripts" / "rdzen.py").write_text("# atrapa\n", encoding="utf-8")
    return katalog


# ---------------------------------------------------------------- pomocnik dla panelu (S09)

# Atrapa jarvo/start.py zainstalowanej wersji: `doctor --json` i `instaluj` udaje (instalator przełącza current.json na
# swój katalog, jak prawdziwy krok „Przełączenie wersji”), reszta poleceń idzie do prawdziwego jarvo/cli.py z repo:
# pomocnik pod nadzorcą i `jarvo update`, które ten uruchamia w tle
START_WERSJI = r'''
import json, os, sys
from pathlib import Path
sys.path.insert(0, os.environ["JARVO_TEST_REPO"])
APP = Path(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
argv = sys.argv[1:]
korzen = argv[1] if argv[:1] == ["--korzen"] else None
reszta = argv[2:] if korzen else argv
if reszta[:1] == ["doctor"]:
    print(json.dumps({"wyniki": [{"nazwa": "korzeń", "stan": "ok", "opis": "", "rada": ""}], "bledy": 0, "uwagi": 0}))
    sys.exit(0)
if reszta[:1] == ["instaluj"]:
    from jarvo import sciezki
    u = sciezki.uklad({**os.environ, **({"JARVO_ROOT": korzen} if korzen else {})})
    cur = u.program / "current.json"
    biez = json.loads(cur.read_text(encoding="utf-8"))
    if biez.get("app") != str(APP):
        (u.program / "current.poprzedni.json").write_text(json.dumps(biez), encoding="utf-8")
        cur.write_text(json.dumps({**biez, "app": str(APP), "wersja": APP.name}), encoding="utf-8")
    print("Gotowe. Zmiany w tym przebiegu: atrapa instalatora.", flush=True)
    sys.exit(0)
from jarvo.cli import main
sys.exit(main(argv))
'''


def _czekaj(warunek, limit: float, opis: str, logi: Path | None = None):
    koniec = time.monotonic() + limit
    while time.monotonic() < koniec:
        wynik = warunek()
        if wynik:
            return wynik
        time.sleep(0.2)
    tekst = ""
    if logi is not None and logi.is_dir():
        tekst = "\n".join(f"== {p.name}\n{p.read_text(encoding='utf-8', errors='replace')[-3000:]}"
                          for p in sorted(logi.glob("*.log")))
    raise AssertionError(f"{opis}: nie doczekałem się w {limit} s\n{tekst}")


def test_test_na_zywo_aktualizacji_gotowy_dla_ci(tmp_path, monkeypatch, capsys):
    """tests/live/natywnie_update.py: argumenty (podpolecenia, --limit, --bez-panelu, --migawka-przed), budżet czasu,
    trasa panelu z tokenem sesji z index.html i nagłówkiem ochrony zapisu, podsumowanie JSON na stdout z kodem 1, gdy
    punkt nie przeszedł, i kod 2 przy złych argumentach."""
    from conftest import load_script
    zywo = load_script("tests/live/natywnie_update.py", "natywnie_update_test")
    a = zywo.parser().parse_args(["aktualizacja", "--limit", "100", "--bez-panelu"])
    assert a.limit == 100 and a.bez_panelu and a.funkcja is zywo.polecenie_aktualizacja
    a = zywo.parser().parse_args(["wszystko", "--migawka-przed", "m.json"])
    assert a.migawka_przed == "m.json" and a.limit == zywo.LIMIT and a.funkcja is zywo.polecenie_wszystko
    with pytest.raises(SystemExit) as e:
        zywo.parser().parse_args(["odinstalowanie", "--limit", "5"])
    assert e.value.code == 2
    capsys.readouterr()
    assert 30 <= zywo.Budzet(40).czas(1000) <= 40 and not zywo.Budzet(40).koniec() and zywo.Budzet(10).koniec()

    widziane: list[dict] = []

    class Panel(BaseHTTPRequestHandler):
        def log_message(self, *_a):
            pass

        def _wyslij(self, kod: int, tresc: bytes) -> None:
            self.send_response(kod)
            self.send_header("Content-Length", str(len(tresc)))
            self.end_headers()
            self.wfile.write(tresc)

        def do_GET(self):
            self._wyslij(200, b'<script>window.__HERMES_SESSION_TOKEN__="tok-123";</script>')

        def do_POST(self):
            dane = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
            widziane.append({"token": self.headers.get("X-Hermes-Session-Token"), "dane": dane,
                             "jarvo": self.headers.get("X-Jarvo-Request"), "typ": self.headers.get("Content-Type")})
            self._wyslij(202, json.dumps({"ok": True, "action": dane["action"]}).encode())
    httpd = None
    for port in PORTY:
        try:
            httpd = _Serwer(("127.0.0.1", port), Panel)
            break
        except OSError:
            continue
    if httpd is None:
        pytest.skip("brak wolnego portu 19220–19229")
    threading.Thread(target=httpd.serve_forever, daemon=True).start()
    try:
        inst = type("I", (), {"port_panelu": lambda self: httpd.server_address[1]})()
        assert zywo.panel(inst, "POST", zywo.API_UPDATE, {"action": "check"}) == (202, {"ok": True, "action": "check"})
        assert widziane == [{"token": "tok-123", "dane": {"action": "check"}, "jarvo": "1", "typ": "application/json"}]
    finally:
        httpd.shutdown()
        httpd.server_close()
    assert zywo.panel(inst, "GET", zywo.API_UPDATE)[0] == 0                      # panel nie odpowiada: 0, bez wyjątku
    monkeypatch.setenv("JARVO_ROOT", str(tmp_path / "brak"))
    assert zywo.main(["aktualizacja", "--korzen", str(tmp_path / "brak"), "--artefakty", str(tmp_path / "art")]) == 1
    wyjscie = capsys.readouterr().out
    podsumowanie = json.loads(wyjscie[wyjscie.index("{\n"):])
    assert podsumowanie["kod"] == 1 and podsumowanie["polecenie"] == "aktualizacja"
    assert podsumowanie["punkty"][0]["id"] == "update-instalacja" and podsumowanie["punkty"][0]["ok"] is False


def test_test_na_zywo_sprzatania_zna_stala_sciezke(tmp_path, monkeypatch):
    """`<program>/app/current` (dowiązanie albo junction do bieżącej wersji, srodowisko.STALY_KOD) nie jest starą
    wersją kodu: test sprzątania nie liczy jej jako resztki (CI natywnie 20–30.11: „w app: <sha>, current” = błąd)
    i nie czeka na procesy, które z niej korzystają (każda usługa Jarva), ale pilnuje, że wskazuje bieżącą wersję."""
    import types
    from conftest import load_script
    zywo = load_script("tests/live/natywnie_update.py", "natywnie_update_test")
    u = types.SimpleNamespace(program=tmp_path / "program")
    app = u.program / "app"
    assert zywo.wersje_kodu(u, app / "aaa") == ([], None)
    (app / "aaa").mkdir(parents=True)
    (app / "bbb").mkdir()
    assert zywo.wersje_kodu(u, app / "aaa") == (["aaa", "bbb"], None), "system plików bez dowiązań: bez stałej ścieżki"
    zywo.przenosne.ustaw_dowiazanie(app / "current", app / "aaa")
    assert zywo.wersje_kodu(u, app / "aaa") == (["aaa", "bbb"], None)
    wpisy, blad = zywo.wersje_kodu(u, app / "bbb")
    assert wpisy == ["aaa", "bbb"] and "current" in blad and "bbb" in blad, "stała ścieżka na starej wersji to błąd"
    # sama bieżąca wersja i stała ścieżka: nie ma na co czekać (procesów nawet nie czytamy)
    (app / "bbb").rmdir()
    monkeypatch.setattr(zywo.odinstalowanie, "procesy", lambda: pytest.fail("czekanie na stałą ścieżkę app/current"))
    zywo.czekaj_na_stare_wersje(u, app / "aaa", czas=60)
    # zwykły katalog o tej nazwie to nie stała ścieżka: zostaje na liście
    inny = types.SimpleNamespace(program=tmp_path / "inny")
    (inny.program / "app" / "current").mkdir(parents=True)
    (inny.program / "app" / "aaa").mkdir()
    assert zywo.wersje_kodu(inny, inny.program / "app" / "aaa") == (["aaa", "current"], None)


# ---------------------------------------------------------------- nowy Python przy tym samym locku: katalogi obok

# ---------------------------------------------------------------- polecenie jarvo: update i uninstall

class _Modul:
    def __init__(self, kod: int = 0):
        self.kod, self.args = kod, []

    def polecenie(self, u, a, ot, **_kw):
        self.args.append(a)
        return self.kod


# ---------------------------------------------------------------- jarvo uninstall

@pytest.fixture
def dom(tmp_path, monkeypatch):
    d = tmp_path / "dom"
    d.mkdir()
    monkeypatch.setenv("HOME", str(d))
    monkeypatch.setenv("USERPROFILE", str(d))
    return d


# ---------------------------------------------------------------- procesy i pliki na prawdziwym systemie

# ---------------------------------------------------------------- bootstrap: .jarvo-ref dla jarvo update

class _Cichy(SimpleHTTPRequestHandler):
    def log_message(self, *_a):
        pass


@pytest.fixture
def pliki(tmp_path):
    katalog = tmp_path / "www"
    katalog.mkdir()
    httpd = None
    for port in PORTY:
        try:
            httpd = _Serwer(("127.0.0.1", port), partial(_Cichy, directory=str(katalog)))
            break
        except OSError:
            continue
    if httpd is None:
        pytest.skip("brak wolnego portu 19220–19229")
    threading.Thread(target=httpd.serve_forever, daemon=True).start()
    yield katalog, f"http://127.0.0.1:{httpd.server_address[1]}"
    httpd.shutdown()
    httpd.server_close()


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


