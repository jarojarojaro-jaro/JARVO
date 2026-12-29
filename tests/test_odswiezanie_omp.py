"""Listy modeli dostawców omp odświeżane same (hq/plugin/odswiezanie_omp.py): prawdziwy serwer HTTP dostawcy, prawdziwy
models.yml w katalogu tymczasowym; nowe i wycofane modele, awarie bez utraty listy, klucze sesji, terminy, wybór modelu
bez czekania na sieć i ostrzeżenie w opcjach rozmowy. Dostawca Fortytwo podaje same identyfikatory."""
from __future__ import annotations

import asyncio
import json
import os
import subprocess
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from types import SimpleNamespace

import pytest
import yaml

import test_silnik_rozmow as T
from conftest import load_script
from test_komendy import _wpis_omp

M = T.M
KO = load_script("hq/plugin/klucze_omp.py", "jarvo_test_odsw_klucze")
O = load_script("hq/plugin/odswiezanie_omp.py", "jarvo_test_odswiezanie_omp")
KLUCZ = "-".join(["proba", "listy"]) + "Q7" * 6
RECZNY = """      - id: fortytwo/laser-blue
        name: Moja nazwa # ręcznie
        contextWindow: 32123
      - id: deepseek/stary
        reasoning: true # wróć
"""


class Dostawca:
    """Serwer `/v1/models`: `odp` = (kod, treść) albo funkcja klucza; zapamiętuje ścieżki i klucze."""

    def __init__(self):
        self.odp, self.zapytania, self.pusc = (200, {"data": []}), [], threading.Event()
        self.pusc.set()
        ja = self

        class H(BaseHTTPRequestHandler):
            def do_GET(self):
                klucz = self.headers.get("x-api-key") or (self.headers.get("authorization") or "").removeprefix("Bearer ")
                ja.zapytania.append((self.path, klucz, self.headers.get("user-agent")))
                ja.pusc.wait(10)
                kod, tresc = ja.odp(klucz) if callable(ja.odp) else ja.odp
                dane = tresc.encode() if isinstance(tresc, str) else json.dumps(tresc).encode()
                self.send_response(kod)
                if 300 <= kod < 400:
                    self.send_header("Location", f"http://127.0.0.1:{ja.port}/przejete")
                self.send_header("Content-Length", str(len(dane)))
                self.end_headers()
                self.wfile.write(dane)

            def log_message(self, *_a):
                pass
        self.http = ThreadingHTTPServer(("127.0.0.1", 0), H)
        self.port = self.http.server_address[1]
        threading.Thread(target=self.http.serve_forever, daemon=True).start()


@pytest.fixture
def s(tmp_path, monkeypatch):
    d = Dostawca()
    kat = tmp_path / "omp"
    kat.mkdir()
    monkeypatch.setenv("PI_CODING_AGENT_DIR", str(kat))
    monkeypatch.delenv("FORTYTWO_API_KEY", raising=False)
    x = SimpleNamespace(d=d, kat=kat, yml=kat / "models.yml", czas=1000.0, sesje={}, logi=[], programy=[], tmp=tmp_path)

    def plik(modele=RECZNY, dodatki="", api="openai-completions", slug="fortytwo-api", koniec="  inny:\n    api: inne # za\n"):
        x.yml.write_text(f"# przed\nproviders:\n  {slug}:\n    baseUrl: http://127.0.0.1:{d.port}/v1\n    api: {api}\n"
                         f"    apiKey: FORTYTWO_API_KEY\n{dodatki}" + (f"    models:\n{modele}" if modele else "")
                         + "  # komentarz innego\n" + koniec, encoding="utf-8")
    x.plik = plik
    plik()

    def sesja(nazwa, klucz):
        p = tmp_path / f"{nazwa}.txt"
        p.write_text(f"FORTYTWO_API_KEY={klucz}\n", encoding="utf-8")
        x.sesje[nazwa] = SimpleNamespace(blad="", sekrety={"FORTYTWO_API_KEY": p})
    x.sesja = sesja
    sesja("op", KLUCZ)
    x.o = O.Odswiezanie(klucze=KO, wpisy=lambda: x.sesje.values(), env=M.omp_sesje.env_sekretow, program=lambda: "false",
                        zegar=lambda: x.czas, log=x.logi.append)
    x.modele = lambda slug="fortytwo-api": yaml.safe_load(x.yml.read_text(encoding="utf-8"))["providers"][slug]["models"]
    yield x
    d.pusc.set()
    d.http.shutdown()
    d.http.server_close()


def _lista(*ids, **pola):
    return 200, {"object": "list", "data": [{"id": i, "object": "model", "created": 1, "owned_by": "x", **pola} for i in ids]}


def test_fortytwo_nowy_model_bez_zmyslonych_granic_a_wycofany_wraca_z_ustawieniami(s):
    """326/1: lista Fortytwo ma same `id`. Nowy model dochodzi bez zmyślonego okna i bez wyłączonego myślenia (omp bierze je
    ze swojego katalogu), wycofany zostaje komentarzem, a po powrocie ma ręczne ustawienia. Reszta pliku bez zmian."""
    przed = s.yml.read_text(encoding="utf-8")
    s.d.odp = _lista("fortytwo/laser-blue", "qwen/qwen4-35b-a3b")
    s.o.odswiez()
    tekst = s.yml.read_text(encoding="utf-8")
    assert s.modele() == [{"id": "fortytwo/laser-blue", "name": "Moja nazwa", "contextWindow": 32123},
                          {"id": "qwen/qwen4-35b-a3b", "name": "qwen/qwen4-35b-a3b"}]
    assert "name: Moja nazwa # ręcznie" in tekst and tekst.endswith("  # komentarz innego\n  inny:\n    api: inne # za\n")
    assert s.o.stan()["fortytwo-api"]["wycofane"] == ["deepseek/stary"]
    assert s.d.zapytania == [("/v1/models", KLUCZ, "jarvo-hq/modele")]
    s.czas += O.WYBOR_S
    s.d.odp = _lista("fortytwo/laser-blue", "deepseek/stary")
    s.o.odswiez()
    assert "        reasoning: true # wróć\n" in s.yml.read_text(encoding="utf-8")
    assert [m["id"] for m in s.modele()] == ["fortytwo/laser-blue", "deepseek/stary"]
    s.czas += O.WYBOR_S
    s.d.odp = _lista("fortytwo/laser-blue", "deepseek/stary", "qwen/qwen4-35b-a3b")
    s.o.odswiez()
    assert [m["id"] for m in s.modele()] == ["fortytwo/laser-blue", "deepseek/stary", "qwen/qwen4-35b-a3b"]
    assert przed.splitlines()[:8] == s.yml.read_text(encoding="utf-8").splitlines()[:8]


@pytest.mark.parametrize("odp,kod", [
    ((401, KLUCZ), "401"), ((402, ""), "402"), ((403, ""), "403"), ((412, ""), "412"), ((429, ""), "429"), ((503, ""), "503"),
    ((302, ""), "302"), ((200, "?"), "json"), ((200, []), "dane"), ((200, {"data": []}), "pusta"),
    ((200, {"data": [{"id": "fortytwo/laser-blue"}, {}]}), "id"), ((200, {"data": [{"id": KLUCZ}]}), "id"),
    ((200, {"data": [{"id": "x"}], "has_more": True}), "niepelna"), ((200, {"error": {}, "data": [{"id": "x"}], "next": "2"}), "niepelna"),
])
def test_awaria_i_niepelna_lista_zostawiaja_modele_i_nie_ujawniaja_klucza(s, odp, kod):
    przed = s.yml.read_bytes()
    s.d.odp = odp
    s.o.odswiez()
    assert s.yml.read_bytes() == przed and s.o.stan()["fortytwo-api"]["blad"] == kod
    assert len(s.d.zapytania) == 1                          # klucz nie poszedł za przekierowaniem
    assert KLUCZ not in (s.kat / O.PLIK_STANU).read_text(encoding="utf-8") + "".join(s.logi)
    grupy = [{"slug": "fortytwo-api"}, {"slug": "inny"}]
    s.o.oznacz([], grupy, False)
    assert ("blad_konta" in grupy[0]) == (kod in ("401", "402", "403", "412")) and "blad_konta" not in grupy[1]


def test_odmowa_jednej_sesji_nie_zatrzymuje_drugiej_a_powtorzony_klucz_idzie_raz(s):
    s.sesja("op", "wygasly123")
    s.sesja("druga", "wygasly123")
    s.sesja("trzecia", KLUCZ)
    s.d.odp = lambda k: _lista("fortytwo/laser-blue", "nowy") if k == KLUCZ else (401, "")
    s.o.odswiez()
    assert [k for _, k, _ in s.d.zapytania] == ["wygasly123", KLUCZ]
    assert "blad" not in s.o.stan()["fortytwo-api"] and s.modele()[-1]["id"] == "nowy"


@pytest.mark.parametrize("dziedziczy", [False, True])
def test_wspolny_dostawca_tylko_dla_sesji_z_dziedziczeniem(s, monkeypatch, dziedziczy):
    s.sesja("op", "wygasly123")
    if dziedziczy:
        s.sesje["gpu"] = SimpleNamespace(blad="", sekrety={})
    monkeypatch.setenv("FORTYTWO_API_KEY", KLUCZ)
    s.d.odp = lambda k: _lista("fortytwo/laser-blue", "nowy") if k == KLUCZ else (401, "")
    s.o.odswiez()
    assert len(s.d.zapytania) == (2 if dziedziczy else 1)
    assert any(m["id"] == "nowy" for m in s.modele()) is dziedziczy


def test_tylko_modele_rozmowy_a_wpisany_recznie_zostaje(s):
    s.plik("      - id: whisper-1\n")
    s.d.odp = (200, {"data": [{"id": "whisper-1"}, {"id": "p/audio-chat", "kind": "chat"}, {"id": "x", "type": "embedding"},
                              {"id": "text-embedding-3-small"}, {"id": "gpt-image-1"}, {"id": "dall-e-3"}, {"id": "p/tts-1"},
                              {"id": "abc", "architecture": {"output_modalities": ["image"]}}, {"id": "p/laser-blue"},
                              {"id": "p/laser-blue"}, {"id": "y", "supports_chat": False}]})
    s.o.odswiez()
    assert [m["id"] for m in s.modele()] == ["whisper-1", "p/audio-chat", "p/laser-blue"]


def test_anthropic_z_mozliwosciami_od_dostawcy(s):
    s.plik("      - id: claude-stary\n", api="anthropic-messages", slug="anthropic-klucz")
    s.d.odp = (200, {"has_more": False, "data": [{"id": "claude-nowy", "type": "model", "display_name": "Claude Nowy",
                     "max_input_tokens": 200000, "max_tokens": 16000,
                     "capabilities": {"image_input": {"supported": True}, "thinking": {"supported": True}}}]})
    s.o.odswiez()
    assert s.d.zapytania[0][:2] == ("/v1/models?limit=1000", KLUCZ)
    assert s.modele("anthropic-klucz") == [{"id": "claude-nowy", "name": "Claude Nowy (klucz API)", "contextWindow": 200000,
                                            "maxTokens": 16000, "input": ["text", "image"], "reasoning": True}]


def test_zmiana_pliku_w_trakcie_pytania_nie_ginie(s):
    s.d.pusc.clear()
    s.d.odp = _lista("nowy")
    assert s.o.zlec() is True
    T.czekaj(lambda: s.d.zapytania)
    reczna = s.yml.read_text(encoding="utf-8").replace("32123", "55555")
    s.yml.write_text(reczna, encoding="utf-8")
    s.d.pusc.set()
    T.czekaj(lambda: not s.o._watek.is_alive())
    assert s.yml.read_text(encoding="utf-8") == reczna
    s.o.odswiez()                                           # bez kary: następna okazja od razu pyta jeszcze raz
    assert "55555" in s.yml.read_text(encoding="utf-8") and s.modele()[-1]["id"] == "nowy"


def test_terminy_odstepy_po_bledzie_i_nowy_klucz(s):
    """Okno wyboru pyta najwyżej co godzinę, tło co 6 h, po błędach coraz rzadziej; nowy klucz zeruje odmowę."""
    def pyta(wybor=True):
        n = len(s.d.zapytania)
        if s.o.zlec(wybor):
            T.czekaj(lambda: not s.o._watek.is_alive())
        return len(s.d.zapytania) > n
    s.d.odp = _lista("fortytwo/laser-blue")
    assert pyta() and not pyta()
    s.czas += O.WYBOR_S
    assert not pyta(wybor=False) and pyta()
    s.czas += O.TLO_S
    s.d.odp = (401, "")
    assert pyta(wybor=False)
    s.czas += O.WYBOR_S
    assert pyta() and s.o.stan()["fortytwo-api"]["bledy"] == 2
    s.czas += O.WYBOR_S
    assert not pyta()                                       # druga odmowa: następna próba po dwóch godzinach
    s.o.po_zapisie("fortytwo-api")
    T.czekaj(lambda: "fortytwo-api" not in s.o.stan())
    s.d.odp = _lista("fortytwo/laser-blue")
    assert pyta() and "blad" not in s.o.stan()["fortytwo-api"]


def test_dwa_panele_naraz_to_jedno_pytanie(s):
    s.d.odp = _lista("fortytwo/laser-blue", "nowy")
    watki = [threading.Thread(target=s.o.odswiez) for _ in range(3)]
    [w.start() for w in watki]
    [w.join(10) for w in watki]
    assert len(s.d.zapytania) == 1 and [m["id"] for m in s.modele()] == ["fortytwo/laser-blue", "nowy"]


OSTRZEZENIE_OMP = b"Warning: x model discovery failed (cached): HTTP 503"          # omp 19.8.4 kończy się wtedy kodem 0


@pytest.mark.parametrize("wynik,odp,blad", [
    ((0, b""), _lista("x"), None), ((0, b""), (401, ""), "401"), ((0, b""), (503, ""), None), ((1, b""), (503, ""), "503"),
    ((0, OSTRZEZENIE_OMP), (503, ""), "503"),
    # dostawca odpowiada, ale omp nie zapisał jego listy: to nie jest świeża lista
    ((1, b""), _lista("x"), "omp"), ((0, OSTRZEZENIE_OMP), _lista("x"), "omp"), (OSError("brak programu"), _lista("x"), "omp"),
    (subprocess.TimeoutExpired("omp", 30), _lista("x"), "omp")])
def test_lista_z_serwera_przez_omp_z_kluczem_sesji(s, monkeypatch, wynik, odp, blad):
    """`discovery`: listę zapisuje omp, panel pyta dostawcę tylko o odmowę, której omp nie mówi (kod 0, stara lista).
    Po nieudanym odświeżeniu zostaje poprzedni stan, a model rozmowy nie jest ogłaszany wycofanym."""
    wolane = []

    def run(argv, **kw):
        wolane.append((argv[1:], kw["env"]["FORTYTWO_API_KEY"]))
        if isinstance(wynik, Exception):
            raise wynik
        return SimpleNamespace(returncode=wynik[0], stdout=b"", stderr=wynik[1])
    monkeypatch.setattr(O.subprocess, "run", run)
    s.o._zapisz_stan({"fortytwo-api": {"czas": 1.0, "wycofane": [], "discovery": True}})
    s.plik(modele="", dodatki="    discovery:\n      type: openai-models-list\n")
    przed = s.yml.read_bytes()
    s.d.odp = odp
    s.czas += O.TLO_S
    s.o.odswiez()
    h = s.o.stan()["fortytwo-api"]
    assert wolane == [(["models", "refresh", "fortytwo-api"], KLUCZ)] and s.d.zapytania[0][0] == "/v1/models"
    assert h.get("blad") == blad and h["czas"] == (1.0 if blad else s.czas) and s.yml.read_bytes() == przed
    m = {"model": "fortytwo-api/moj", "biezacy": True}
    s.o.oznacz([m], [], True)
    assert m.get("wycofany") is (None if blad else True)


@pytest.mark.parametrize("przed", [True, False])
def test_drugie_wycofanie_i_powrot_modelu_zachowuje_ostatnie_ustawienia(s, przed):
    stare = "# jarvo:retired       - id: x\n# jarvo:retired         name: poprzednia\n"
    moje = "      - id: x\n        name: nowa # moja\n        contextWindow: 12345\n"
    s.plik((stare + moje if przed else moje + stare) + "      - id: y\n")
    s.d.odp = _lista("y")
    s.o.odswiez()
    assert s.modele() == [{"id": "y"}]
    s.czas += O.TLO_S
    s.d.odp = _lista("x", "y")
    s.o.odswiez()
    assert s.modele() == [{"id": "x", "name": "nowa", "contextWindow": 12345}, {"id": "y"}]
    assert "name: nowa # moja" in s.yml.read_text(encoding="utf-8")


def test_reczny_wpis_wygrywa_z_archiwum_a_uszkodzony_plik_zostaje(s):
    archiwum = "# jarvo:retired       - id: x\n# jarvo:retired         name: poprzednia\n"
    s.plik(f"{archiwum}      - id: x\n        name: nowa # moja\n")
    s.d.odp = _lista("x", "y")
    s.o.odswiez()
    assert archiwum in s.yml.read_text(encoding="utf-8") and s.modele() == [{"id": "x", "name": "nowa"}, {"id": "y", "name": "y"}]
    s.yml.write_text("providers: [", encoding="utf-8")
    assert s.o.zlec() is False and s.yml.read_text(encoding="utf-8") == "providers: ["


# ----------------------------------------------------------------------------------------------- okno wyboru

def test_wybor_modelu_dziala_w_trakcie_odswiezania_i_ostrzega_o_wycofanym(s):
    """325/1 i 326/1: dostawca nie odpowiada, a opcje rozmowy i `/model` idą od razu z listy, którą panel ma; po odświeżeniu
    model rozmowy, którego dostawca już nie ma, niesie `wycofany`, a nowy jest do wyboru."""
    w = _wpis_omp(s.tmp)
    w.omp_arg = ["--model", "fortytwo-api/deepseek/stary"]
    M.omp_sesje.ustaw_model_skrzynki(w, "fortytwo-api/deepseek/stary")

    def lista_omp(env=None):
        return [{"model": f"fortytwo-api/{m['id']}", "provider": "fortytwo-api", "nazwa": m["id"], "okno": 0, "myslenie": ["low"]}
                for m in s.modele()]
    wyk = M.komendy.Wykonawca(m=M, lista_omp=lista_omp, rejestr=lambda: [], odswiezanie=s.o)
    k = M.komendy.Kontekst(sil=None, watek={"id": "w_x"}, agent="op", nazwa="Operator", zaplecze="omp", wpis_omp=w)
    opcje = lambda: asyncio.run(wyk.opcje(k))               # noqa: E731
    wyk.katalog_omp(w)
    T.czekaj(lambda: not wyk._stan_katalogu(w)["trwa"])
    s.d.pusc.clear()
    s.d.odp = _lista("fortytwo/laser-blue", "nowy")
    t0 = time.monotonic()
    o = opcje()
    assert o["niepelne"] is True and [m["model"] for m in o["modele"]] == ["fortytwo-api/fortytwo/laser-blue", "fortytwo-api/deepseek/stary"]
    assert asyncio.run(wyk.wykonaj(k, "model", "fortytwo-api/fortytwo/laser-blue")).ok
    assert M.omp_sesje.model_skrzynki(w) == "fortytwo-api/fortytwo/laser-blue"
    assert time.monotonic() - t0 < 2 and not s.d.pusc.is_set()
    M.omp_sesje.ustaw_model_skrzynki(w, "fortytwo-api/deepseek/stary")
    s.d.pusc.set()
    o = T.czekaj(lambda: (lambda x: x if not x["niepelne"] else None)(opcje()))
    assert [(m["model"], m["biezacy"], m.get("wycofany")) for m in o["modele"]] == [
        ("fortytwo-api/deepseek/stary", True, True), ("fortytwo-api/fortytwo/laser-blue", False, None), ("fortytwo-api/nowy", False, None)]
    assert KLUCZ not in json.dumps(o)
    r = asyncio.run(wyk.wykonaj(k, "model", "fortytwo-api/deepseek/stary"))
    assert not r.ok and M.omp_sesje.model_skrzynki(w) == "fortytwo-api/deepseek/stary"      # odmowa: wybór bez zmian


def test_brak_modelu_na_liscie_z_serwera_to_wycofanie_tylko_po_pelnym_odczycie(s):
    s.o._zapisz_stan({"fortytwo-api": {"czas": 1, "wycofane": [], "discovery": True}, "z-bledem": {"discovery": True, "blad": "siec"}})
    for model, brak, oczekiwane in (("fortytwo-api/x", True, True), ("fortytwo-api/x", False, None), ("z-bledem/x", True, None),
                                    ("anthropic/x", True, None)):
        m = {"model": model, "biezacy": True}
        s.o.oznacz([m], [], brak)
        assert m.get("wycofany") == oczekiwane, model
