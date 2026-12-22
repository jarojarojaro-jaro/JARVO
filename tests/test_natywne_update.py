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
import json
import os
import sys
import threading
from functools import partial
from http.server import BaseHTTPRequestHandler, SimpleHTTPRequestHandler, ThreadingHTTPServer

import subprocess

import pytest

from conftest import WINDOWS

from conftest import REPO

sys.path.insert(0, str(REPO))

PORTY = range(19220, 19230)                  # porty prób obszaru update-uninstall


def _sha1(tekst: str) -> str:
    return hashlib.sha1(tekst.encode("utf-8")).hexdigest()


SHA_STARA, SHA_NOWA, SHA_INNA = _sha1("stara"), _sha1("nowa"), _sha1("inna")


# ---------------------------------------------------------------- instalacja na atrapach


# ---------------------------------------------------------------- serwer GitHuba na 127.0.0.1

class _Serwer(ThreadingHTTPServer):
    allow_reuse_address = os.name != "nt"
    daemon_threads = True


# ---------------------------------------------------------------- ref, wersja, klucz

# ---------------------------------------------------------------- GitHub: wersja i kod

# ---------------------------------------------------------------- jarvo update


# ---------------------------------------------------------------- pomocnik dla panelu (S09)

# Atrapa jarvo/start.py zainstalowanej wersji: `doctor --json` i `instaluj` udaje (instalator przełącza current.json na
# swój katalog, jak prawdziwy krok „Przełączenie wersji”), reszta poleceń idzie do prawdziwego jarvo/cli.py z repo:
# pomocnik pod nadzorcą i `jarvo update`, które ten uruchamia w tle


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


def _dowiazanie(link, cel):
    if WINDOWS:
        subprocess.run(["cmd", "/c", "mklink", "/J", str(link), str(cel)], check=True, capture_output=True)
    else:
        link.symlink_to(cel, target_is_directory=True)


def test_test_na_zywo_sprzatania_zna_stala_sciezke(tmp_path, monkeypatch):
    """`<program>/app/current` (dowiązanie albo junction do bieżącej wersji) nie jest starą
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
    _dowiazanie(app / "current", app / "aaa")
    assert zywo.wersje_kodu(u, app / "aaa") == (["aaa", "bbb"], None)
    wpisy, blad = zywo.wersje_kodu(u, app / "bbb")
    assert wpisy == ["aaa", "bbb"] and "current" in blad and "bbb" in blad, "stała ścieżka na starej wersji to błąd"
    # sama bieżąca wersja i stała ścieżka: nie ma na co czekać (procesów nawet nie czytamy)
    (app / "bbb").rmdir()
    monkeypatch.setattr(zywo.nw, "procesy", lambda: pytest.fail("czekanie na stałą ścieżkę app/current"))
    zywo.czekaj_na_stare_wersje(u, app / "aaa", czas=60)
    # zwykły katalog o tej nazwie to nie stała ścieżka: zostaje na liście
    inny = types.SimpleNamespace(program=tmp_path / "inny")
    (inny.program / "app" / "current").mkdir(parents=True)
    (inny.program / "app" / "aaa").mkdir()
    assert zywo.wersje_kodu(inny, inny.program / "app" / "aaa") == (["aaa", "current"], None)


# ---------------------------------------------------------------- nowy Python przy tym samym locku: katalogi obok

# ---------------------------------------------------------------- polecenie jarvo: update i uninstall


# ---------------------------------------------------------------- jarvo uninstall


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


