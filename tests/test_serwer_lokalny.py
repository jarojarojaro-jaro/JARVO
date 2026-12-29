"""Serwer modelu na komputerze właściciela: klucz serwera, postęp instalacji, port zajęty przez cudzy program, usługa
systemd, zerwane żądania panelu i język poleceń. Serwery i programy na porcie to prawdziwe procesy na wolnych portach;
żaden model się nie pobiera."""
from __future__ import annotations

import asyncio
import contextlib
import hashlib
import http.server
import json
import os
import shutil
import socket
import subprocess
import sys
import threading
import time
from pathlib import Path
from types import SimpleNamespace

import pytest

from conftest import REPO, load_script

sys.path.insert(0, str(REPO))
from jarvo import agenci, local_ai, lokalny_instalator as LI, odinstalowanie, pobieracz, sciezki, telefon  # noqa: E402

LOK = load_script("hq/plugin/lokalne.py", "jarvo_test_serwer_lokalne")
RL = load_script("hq/plugin/reaktor_lokalny.py", "jarvo_test_serwer_reaktor")


@pytest.fixture
def u(tmp_path):
    u = sciezki.uklad({"JARVO_ROOT": str(tmp_path / "root")})
    for k in (u.stan, u.dane, u.program):
        k.mkdir(parents=True, exist_ok=True)
    return u


@contextlib.contextmanager
def serwer(obsluz):
    """Serwer HTTP na wolnym porcie; `obsluz(handler)` odpowiada na GET. Zwraca adres bez ścieżki."""
    class H(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            obsluz(self)

        def log_message(self, *_a):
            pass

    s = http.server.ThreadingHTTPServer(("127.0.0.1", 0), H)
    threading.Thread(target=s.serve_forever, daemon=True).start()
    try:
        yield f"http://127.0.0.1:{s.server_address[1]}"
    finally:
        s.shutdown()
        s.server_close()


def odpowiedz(h, kod: int, tresc: str, **naglowki) -> None:
    dane = tresc.encode()
    h.send_response(kod)
    for k, v in {"Content-Length": str(len(dane)), **naglowki}.items():
        h.send_header(k, v)
    h.end_headers()
    h.wfile.write(dane)


def z_kluczem(h) -> None:
    if h.headers.get("Authorization") != "Bearer dobry":
        return odpowiedz(h, 401, "{}")
    tresc = {"/v1/models": '{"data": [{"id": "qwen-8b", "context_length": 4096}]}',
             "/metrics": "prompt_tokens_total 9000\nprompt_seconds_total 3\n", "/slots": "[]"}.get(h.path)
    return odpowiedz(h, 200 if tresc else 404, tresc or "{}")


def ustaw(u, adres: str, klucz: str = "dobry", **pola) -> None:
    (u.dane / ".env").write_text(f"INNE=1\nLOCAL_AI_API_KEY={klucz}\n", encoding="utf-8")
    (u.stan / local_ai.PLIK).write_text(json.dumps(
        {"wlaczony": True, "adres": adres, "z_kluczem": True, "model": "qwen-8b", **pola}), encoding="utf-8")


# ----------------------------------------------------------------------------------------------- klucz serwera
def test_kazde_sprawdzenie_panelu_podaje_zapisany_klucz(u, monkeypatch):
    """313/31: także ponowne podpięcie tym samym adresem, bo menu modeli podaje sam adres."""
    monkeypatch.setattr(telefon, "ustaw_w_profilach", lambda _u, k: [])
    with serwer(z_kluczem) as baza:
        adres = baza + "/v1"
        port = int(baza.rsplit(":", 1)[1])
        ustaw(u, adres)
        zapisane = []
        lok = LOK.Lokalne(env={}, porty=((port, "llama-server"),), modul=lambda: (local_ai, u),
                          instalator=lambda: (LI, u, REPO), zapisz_klucz=zapisane.append)
        assert list(lok.sprawdz_adres(adres)) == ["qwen-8b"] == list(lok.sprawdz_podlaczony())
        assert "qwen-8b" in lok.rozmiary_podlaczonego(odswiez=True)
        assert lok.prefill_z_metryk("qwen-8b") == 3000.0
        assert [s["adres"] for s in lok.serwery(odswiez=True)] == [adres]
        assert lok.metryki_generowania() is None and RL.ReaktorLokalny(stan_dir=u.stan, lokalne=lok).odczyt()["ok"]
        lok.podlacz(adres)
        assert local_ai.ustawienie(u)["z_kluczem"] is True and zapisane == ["dobry"]
        assert local_ai.klucze(u)["providers.local-ai"]["models"] == {"qwen-8b": {"context_length": 4096}}   # jarvo update
        with pytest.raises(LOK.BladLokalnego) as e:                                  # zły klucz: poprzedni zostaje
            lok.podlacz(adres, "zly")
        assert e.value.kod == "klucz" and zapisane == ["dobry"] and local_ai.ustawienie(u)["z_kluczem"] is True


def test_klucz_idzie_tylko_do_serwera_do_ktorego_go_podano(u):
    obce = []

    def obcy(h):
        obce.append(h.headers.get("Authorization"))
        odpowiedz(h, 200, '{"data": [{"id": "x"}]}')

    with serwer(obcy) as cel, serwer(lambda h: odpowiedz(h, 302, "", Location=cel + "/v1/models")) as przekierowuje:
        ustaw(u, przekierowuje + "/v1/")
        assert local_ai.klucz_serwera(u, local_ai.ustawienie(u), przekierowuje + "/v1") == "dobry"
        assert local_ai.klucz_serwera(u, local_ai.ustawienie(u), cel + "/v1") == ""
        local_ai.zapytaj(przekierowuje + "/v1", klucz="dobry")
        LOK.Lokalne(env={}, porty=(), modul=lambda: (local_ai, u)).sprawdz_adres(cel + "/v1")
    assert obce == [None, None]


@pytest.mark.parametrize("jezyk, modele, odrzucony, cisza", [
    ("pl", "modele: qwen-8b (4096)", "odrzucił zapisany klucz", "serwer nie odpowiada"),
    ("en", "models: qwen-8b (4096)", "rejected the saved key", "not responding")])
def test_status_podaje_klucz_a_odrzucony_nazywa_po_imieniu(u, monkeypatch, capsys, jezyk, modele, odrzucony, cisza):
    """313/32 i 313/190."""
    monkeypatch.setenv("JARVO_JEZYK", jezyk)

    def status() -> str:
        assert local_ai.polecenie_status(u, None, [], None) == 0
        return capsys.readouterr().out

    with serwer(z_kluczem) as baza:
        ustaw(u, baza + "/v1")
        assert modele in status()
        ustaw(u, baza + "/v1", klucz="zly")
        wynik = status()
        assert odrzucony in wynik and cisza not in wynik
    assert cisza in status()


def test_polecenia_local_ai_po_angielsku_bez_polskich_slow(u, monkeypatch, capsys):
    profil = u.dane / "profiles" / "jarvo" / "config.yaml"
    profil.parent.mkdir(parents=True)
    profil.write_text("model: {}\n", encoding="utf-8")
    monkeypatch.setattr(telefon, "ustaw_w_profilach", lambda _u, k: list(k))
    wyniki = [("nie_sprawdze", "kanban.db"), ("karty", "x"), ("praca", "x"), ("zrestartowana", ""), ("nie_dziala", ""),
              ("bez_nadzorcy", ""), ("blad", "x")]
    kolejka = []
    monkeypatch.setattr(telefon, "restart_bramy_gdy_wolno", lambda _u: kolejka.pop())

    def wyjscie(jezyk: str) -> list[str]:
        monkeypatch.setenv("JARVO_JEZYK", jezyk)
        (u.stan / local_ai.PLIK).unlink(missing_ok=True)
        kolejka[:] = wyniki
        local_ai.polecenie_status(u, None, [], None)
        for i in range(len(wyniki)):
            if i % 2:
                local_ai.polecenie_off(u, None, [], None)
            else:
                local_ai.polecenie_on(u, SimpleNamespace(adres="http://127.0.0.1:9/v1", nazwa=None), [], None)
        assert local_ai.polecenie_on(u, SimpleNamespace(adres="x:1", nazwa=None), [], None) == 1
        local_ai.polecenie_status(u, None, [], None)
        w = capsys.readouterr()
        return (w.out + w.err).splitlines()

    pl, en = wyjscie("pl"), wyjscie("en")
    assert len(pl) == len(en) and all(a != b for a, b in zip(pl, en))
    assert all(w.isascii() for w in en), en


def test_blad_listy_wlasnych_agentow_po_angielsku(u, monkeypatch, capsys):
    plik = agenci.katalog(u) / "fleet.yaml"
    plik.parent.mkdir(parents=True)
    plik.write_text('{"agents": 5}', encoding="utf-8")
    nowy = SimpleNamespace(nazwa="Ala", rola="testy", instrukcja=None, teraz=False)
    for jezyk, lista, zmiana in (("en", "Cannot read the agent list", "Nothing changed."),
                                 ("pl", "Nie czytam listy agentów", "Nic nie zmieniłem.")):
        monkeypatch.setenv("JARVO_JEZYK", jezyk)
        assert agenci.polecenie_lista(u, SimpleNamespace(json=False), [], None) == 2
        assert lista in capsys.readouterr().err
        assert agenci.polecenie_nowy(u, nowy, [], None) == 2
        err = capsys.readouterr().err
        assert lista in err and zmiana in err
    assert plik.read_text(encoding="utf-8") == '{"agents": 5}'


# ----------------------------------------------------------------------------------------------- restart bramy
@pytest.mark.parametrize("zepsute", ["kanban.db", "kanban/boards/klient/kanban.db", "jarvo/state/praca.json"])
def test_nieczytelna_lista_zadan_wstrzymuje_restart_bramy(u, monkeypatch, zepsute):
    """313/33: nie wiadomo, czy ktoś pracuje, więc brama zostaje."""
    restarty = []
    monkeypatch.setattr(telefon, "zrestartuj_brame", lambda _u: restarty.append(1) or "zrestartowana")
    assert telefon.restart_bramy_gdy_wolno(u)[0] == "zrestartowana" and restarty == [1]      # nic nie ma: wolno
    plik = u.dane / zepsute
    plik.parent.mkdir(parents=True, exist_ok=True)
    plik.write_bytes(b"to nie jest baza ani json " * 100)
    wynik, opis = telefon.restart_bramy_gdy_wolno(u)
    assert wynik == "nie_sprawdze" and plik.name in opis and restarty == [1]
    plik.write_bytes(b"" if plik.suffix == ".db" else b'{"opis": [], "at": 1}')              # baza bez tabel: wolno
    assert telefon.restart_bramy_gdy_wolno(u)[0] == "zrestartowana"


# ----------------------------------------------------------------------------------------------- postęp instalacji
class Instalator:
    """lokalny_instalator z instalacją, którą prowadzi test."""

    def __init__(self, zainstaluj):
        self.zainstaluj = zainstaluj
        self.uruchom_zainstalowany = lambda _u: {"model": "x"}


def zainstaluj(u, praca):
    lok = LOK.Lokalne(env={}, porty=(), instalator=lambda: (Instalator(lambda _u, _a, **kw: praca(lok, kw["postep"])), u, REPO))
    lok.zacznij_instalacje()
    for _ in range(500):
        if not lok.stan_instalacji()["trwa"]:
            break
        time.sleep(0.01)
    return lok


def test_predkosc_i_czas_wracaja_przy_mniejszym_modelu_i_po_wznowieniu(u, monkeypatch):
    """313/25 i 313/182: duży model nie mieści się w pamięci, mniejszy pobiera się od zera i ma częściowy plik na dysku."""
    zegar = [100.0]
    monkeypatch.setattr(LOK, "time", SimpleNamespace(monotonic=lambda: zegar[0]))
    GB = 1_000_000_000
    widziane = {}

    def praca(lok, postep):
        def krok(nazwa, etap, gb, razem, *, sekund=0.0, **pola):
            zegar[0] += sekund
            postep({"etap": etap, "pobrano": int(gb * GB), "razem": razem * GB, "procent": 0, **pola})
            s = lok.stan_instalacji()
            widziane[nazwa] = (s["predkosc_bps"], s["eta_s"])

        krok("wznowiony", "model", 10, 14, sekund=5, start=True)
        krok("duży", "model", 12, 14, sekund=100)
        krok("start serwera", "uruchamianie", 14, 14, sekund=60)
        krok("mniejszy od zera", "model", 0, 7, sekund=60)
        krok("mniejszy", "model", 1, 7, sekund=100)
        krok("drugi plik był na dysku", "model", 4, 7, sekund=0.5, start=True)
        krok("dalej", "model", 5, 7, sekund=100)
        return {"model": "Qwen"}

    lok = zainstaluj(u, praca)
    assert widziane == {"wznowiony": (0, None), "duży": (20_000_000, 100), "start serwera": (0, None),
                        "mniejszy od zera": (0, None), "mniejszy": (10_000_000, 600),
                        "drugi plik był na dysku": (10_000_000, 300), "dalej": (10_000_000, 200)}
    s = lok.stan_instalacji()
    assert (s["etap"], s["procent"], s["eta_s"], s["opis_en"]) == ("gotowe", 100, None, "Ready: Qwen is running.")


@pytest.mark.parametrize("blad, pl, en", [
    (LI.BladInstalacjiLokalnej("za_slaby_sprzet", "Za mało pamięci.", "Not enough memory."), "Za mało pamięci.",
     "Not enough memory."),
    (RuntimeError("Aktualizacja się nie udała: brak."), "Aktualizacja się nie udała: brak.", None),
    (SystemExit(), "SystemExit", "SystemExit")])
def test_nieudana_instalacja_ma_obie_wersje_jezykowe_i_nie_blokuje_nastepnej(u, blad, pl, en):
    def praca(_lok, _postep):
        raise blad

    s = zainstaluj(u, praca).stan_instalacji()
    assert (s["trwa"], s["etap"], s["blad"]) == (False, "blad", pl)
    assert s["blad_en"] == en if en else s["blad_en"].isascii() and s["blad_en"]


def test_serwera_nie_da_sie_uruchomic_drugi_raz_w_trakcie_instalacji(u):
    def praca(lok, _postep):
        with pytest.raises(LOK.BladLokalnego) as e:
            lok.uruchom()
        return {"model": e.value.kod}

    lok = zainstaluj(u, praca)
    assert lok.stan_instalacji()["wynik"] == {"model": "instalacja_trwa"}
    assert lok.uruchom() == {"model": "x"}


def test_duzy_model_na_lichym_laczu_pobiera_sie_do_konca(tmp_path, monkeypatch):
    """313/25: łącze zrywa się wiele razy bez błędu, więcej razy, niż wolno prób bez postępu. Nic nie zaczyna się od
    nowa, a prędkości nie zawyża część pobrana wcześniej."""
    dane = os.urandom(200_000)
    zakresy = []

    def rwie(h):
        od = int((h.headers.get("Range") or "bytes=0-")[6:-1])
        zakresy.append(od)
        h.send_response(206 if od else 200)
        h.send_header("Content-Length", str(len(dane) - od))
        h.end_headers()
        h.wfile.write(dane[od:od + 20_000])                       # reszta nie przychodzi, połączenie się zamyka

    monkeypatch.setattr(pobieracz.time, "sleep", lambda _s: None)
    postepy = []
    cb = LI._pliki_z_postepem(lambda etap, pl, en, mam, razem, **kw: postepy.append((mam, kw["start"])), "model",
                              lambda _n: ("a", "b"), 0, len(dane))
    (tmp_path / "m.gguf.czesc").write_bytes(dane[:50_000])
    with serwer(rwie) as baza:
        cel = pobieracz.pobierz(baza + "/m", tmp_path / "m.gguf", hashlib.sha256(dane).hexdigest(), len(dane),
                                proby=2, pasek=False, postep=cb)
    assert cel.read_bytes() == dane and zakresy == list(range(50_000, 200_000, 20_000))
    assert postepy[0] == (50_000, True) and not any(start for _b, start in postepy[1:])


def test_pobieranie_bez_postepu_konczy_sie_bledem(tmp_path, monkeypatch):
    monkeypatch.setattr(pobieracz.time, "sleep", lambda _s: None)
    pytania = []
    with serwer(lambda h: pytania.append(1) or odpowiedz(h, 500, "")) as baza:
        with pytest.raises(pobieracz.BladPobierania):
            pobieracz.pobierz(baza + "/m", tmp_path / "m", "0" * 64, 10, proby=3, pasek=False)
    assert len(pytania) == 3


# ----------------------------------------------------------------------------------------------- port usługi
SLUCHACZ = """
import signal, socket, sys, time
g = socket.socket(); g.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
g.bind(("127.0.0.1", int(sys.argv[1]))); g.listen()
def koniec(*_):
    signal.signal(signal.SIGTERM, signal.SIG_IGN)
    time.sleep(float(sys.argv[2])); sys.exit(0)
signal.signal(signal.SIGTERM, koniec)
print("gotowy", flush=True)
while True: time.sleep(1)
"""


@contextlib.contextmanager
def program(sciezka: Path, *, zamyka_s: float = 0.0):
    """Prawdziwy program o podanej ścieżce (kopia interpretera), który słucha na wolnym porcie."""
    sciezka.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(os.path.realpath(sys.executable), sciezka)
    with socket.socket() as g:
        g.bind(("127.0.0.1", 0))
        port = g.getsockname()[1]
    argv = [str(sciezka), "-c", SLUCHACZ, str(port), str(zamyka_s)]
    p = subprocess.Popen(argv, stdout=subprocess.PIPE, text=True, env={**os.environ, "PYTHONHOME": sys.base_prefix})
    try:
        assert p.stdout.readline().strip() == "gotowy"
        yield p, port, argv
    finally:
        p.kill()
        p.wait()
        p.stdout.close()


linux = pytest.mark.skipif(not sys.platform.startswith("linux") or not (shutil.which("lsof") or shutil.which("ss")),
                           reason="właściciela portu pokazuje lsof albo ss")


@pytest.fixture
def bez_systemd(monkeypatch):
    prawdziwe = shutil.which
    monkeypatch.setattr(LI.shutil, "which", lambda n, *a, **k: None if n == "systemctl" else prawdziwe(n, *a, **k))


@linux
@pytest.mark.parametrize("nazwa", ["ollama", "llama-server"])
def test_cudzy_program_na_porcie_zostaje_a_jarvo_go_nazywa(u, tmp_path, bez_systemd, nazwa):
    """313/114: sama nazwa „llama” nie znaczy, że serwer jest nasz."""
    nasz = u.program / "narzedzia" / "llama-server"
    nasz.parent.mkdir(parents=True)
    nasz.write_text("", encoding="utf-8")
    with program(tmp_path / "moje" / nazwa) as (proces, port, _argv):
        stan = {"argv": [str(nasz), "-m", "m.gguf", "--port", str(port)], "binarka": str(nasz), "port": port,
                "adres": f"http://127.0.0.1:{port}/v1"}
        LI.zapisz_stan_uslugi(u, stan)
        for proba in (lambda: LI.zatrzymaj_poprzedni_serwer(u, limit_s=4), lambda: LI.uruchom_zainstalowany(u)):
            with pytest.raises(LI.BladInstalacjiLokalnej) as e:
                proba()
            assert e.value.kod == "port_zajety" and nazwa in e.value.komunikat and nazwa in e.value.komunikat_en
        assert proces.poll() is None and LI.wczytaj_stan_uslugi(u) == stan


@linux
def test_wlasny_serwer_ktory_sie_zamyka_to_nie_inny_program(u, bez_systemd):
    """313/189: serwer z dużym modelem oddaje port dopiero po chwili."""
    with program(u.program / "llama-server", zamyka_s=1.5) as (proces, port, argv):
        LI.zapisz_stan_uslugi(u, {"argv": argv, "port": port, "wlaczony": True})
        LI.zatrzymaj_poprzedni_serwer(u, limit_s=15)
        assert LI._port_wolny(port=port) and proces.wait(5) == 0


def test_czyj_jest_program_na_porcie(monkeypatch):
    P = odinstalowanie.Proces
    argv = ["/jarvo/llama-server", "-m", "/m odel.gguf", "--port", "8080"]
    lista = [P(1, 1, "/jarvo/llama-server", "/jarvo/llama-server -m x"), P(2, 1, "/usr/bin/ollama", "/usr/bin/ollama serve"),
             P(3, 1, "", ""), P(4, 1, "(llama-server)", "(llama-server)"),
             P(5, 1, "/usr/bin/python3", "/usr/bin/python3 /jarvo/llama-server -m /m odel.gguf --port 8080"),
             P(6, 1, "/moje/llama-server", "/moje/llama-server -m x"),
             P(7, 1, "/jarvo/llama-server-moj", "/jarvo/llama-server-moj -m x")]
    monkeypatch.setattr(odinstalowanie, "procesy", lambda: lista)
    monkeypatch.setattr(odinstalowanie, "zyje", lambda pid: pid == 8)
    konczy = ([], "") if os.name != "nt" else ([], "cos")
    for pid, polecenie, zatrzymywane, wynik in (
            (1, argv, set(), ([1], "")), (5, argv, set(), ([5], "")), (2, argv, set(), ([], "ollama")),
            (6, argv, set(), ([], "llama-server")), (7, argv, set(), ([], "llama-server-moj")),
            (3, argv, set(), konczy), (3, argv, {3}, ([3], "")), (9, argv, set(), ([], "")),
            (8, argv, set(), ([], "cos")), (8, argv, {8}, ([8], "")), (1, [], set(), ([], "llama-server"))):
        monkeypatch.setattr(LI, "_procesy_na_porcie", lambda _p, pid=pid: [(pid, "cos")])
        assert LI._kto_trzyma_port(8080, polecenie, zatrzymywane) == wynik, (pid, zatrzymywane)


def test_zajety_port_zatrzymuje_instalacje_przed_pobieraniem(u, monkeypatch):
    monkeypatch.setattr(LI, "_port_wolny", lambda *_a: False)
    monkeypatch.setattr(LI, "_kto_trzyma_port", lambda *_a: ([], "ollama"))
    monkeypatch.setattr(LI.pobieracz, "zainstaluj", lambda *_a, **_k: pytest.fail("pobieranie mimo zajętego portu"))
    with pytest.raises(LI.BladInstalacjiLokalnej) as e:
        LI.zainstaluj(u, REPO, sprzet=LI.Sprzet("linux", "x64", "linux-x64", 16.0, "brak"), pasek=False)
    assert e.value.kod == "port_zajety" and "ollama" in e.value.komunikat


def test_nieudana_instalacja_oddaje_poprzedni_model(u, monkeypatch):
    stary = {"argv": ["/x/llama-server"], "wlaczony": True, "nazwa": "Stary", "port": 1}
    LI.zapisz_stan_uslugi(u, stary)
    uruchomione = []
    monkeypatch.setattr(LI, "zatrzymaj_poprzedni_serwer", lambda _u: None)
    monkeypatch.setattr(LI, "uruchom_zainstalowany", lambda _u: uruchomione.append(LI.wczytaj_stan_uslugi(_u)["nazwa"]))

    def pada(blad, *, podpiety=False):
        def praca(_u, _app):
            LI.zapisz_stan_uslugi(_u, {**stary, "nazwa": "Nowy", "wlaczony": podpiety})
            if podpiety:
                (_u.stan / local_ai.PLIK).write_text('{"wlaczony": true}', encoding="utf-8")
            raise blad
        monkeypatch.setattr(LI, "_zainstaluj", praca)
        with pytest.raises(type(blad)):
            LI.zainstaluj(u, REPO)
        return LI.wczytaj_stan_uslugi(u)["nazwa"]

    assert pada(LI.BladInstalacjiLokalnej("za_malo_pamieci", "x")) == "Stary" and uruchomione == ["Stary"]
    assert pada(KeyboardInterrupt()) == "Stary" and uruchomione == ["Stary"]       # Ctrl+C: serwer podniesie nadzorca
    assert pada(RuntimeError("config agenta"), podpiety=True) == "Nowy"            # nowy działa, nie wyszło podpięcie


def test_usluga_systemd_startuje_z_folderu_ze_spacja_i_procentem(tmp_path):
    """313/115: treść jednostki i, gdy jest systemd, prawdziwe odczytanie jej przez systemd-analyze."""
    kat = tmp_path / "Mój folder 100%"
    kat.mkdir()
    prog = kat / "llama-server"
    prog.write_text("#!/bin/sh\n", encoding="utf-8")
    prog.chmod(0o755)
    unit = LI.tresc_jednostki_systemd([str(prog), "-m", str(kat / "$x.gguf"), "--port", "8080"], kat, nazwa_modelu="M 50%")
    zapis = str(kat).replace("%", "%%")
    for linia in ("Description=Jarvo llama-server (M 50%%)", f"WorkingDirectory={zapis}",
                  f'Environment="LD_LIBRARY_PATH={zapis}"',
                  f'ExecStart="{zapis}/llama-server" -m "{zapis}/$$x.gguf" --port 8080'):
        assert linia in unit.splitlines(), unit
    analyze = shutil.which("systemd-analyze")
    if analyze and sys.platform.startswith("linux"):
        plik = tmp_path / "jarvo-llama.service"
        plik.write_text(unit, encoding="utf-8")
        w = subprocess.run([analyze, "verify", "--user", "--man=no", str(plik)], capture_output=True, text=True, timeout=60)
        assert "jarvo-llama.service" not in w.stderr, w.stderr


# ----------------------------------------------------------------------------------------------- zerwane żądania
def test_odswiezona_strona_nie_przerywa_pracy_i_nie_wpuszcza_drugiej(tmp_path):
    """313/181: żądanie „Uruchom” zerwane w połowie, a zaraz potem „Podłącz” z odświeżonej strony."""
    import test_aplikacja as APL
    from fastapi import APIRouter, FastAPI

    slady, wolno = [], threading.Event()

    class Serwer:
        Blad = LOK.BladLokalnego

        def uruchom(self):
            slady.append("start uruchom")
            wolno.wait(5)
            slady.append("koniec uruchom")
            return {"model": "x"}

        def podlacz(self, adres, klucz="", *, domyslny=False):
            slady.append("start podlacz")
            return {"adres": adres, "modele": [], "restart": "bez_zmian"}

    swiat = APL.SwiatApl(tmp_path)
    router = APIRouter(route_class=APL.T.M.ochrona.Trasa)
    APL.TA.dolacz(router, m=swiat.m, trasy=APL.T.trasy, silnik=lambda: swiat.sil, agenci=swiat.agenci, gotowosc=swiat.got,
                  nawyki=swiat.nawyki, stan_aktualizacji=lambda: {}, hello=lambda: {}, lokalne=Serwer(),
                  log=swiat.logi.append)
    app = FastAPI()
    app.include_router(router, prefix=APL.P)

    async def scenariusz():
        async with APL.httpx.AsyncClient(transport=APL.httpx.ASGITransport(app=app), base_url="http://127.0.0.1",
                                         headers={"X-Jarvo-Request": "1"}) as k:
            pierwsze = asyncio.create_task(k.post(f"{APL.P}/app/lokalne/uruchom", json={}))
            while not slady:
                assert not pierwsze.done(), pierwsze.result().text
                await asyncio.sleep(0.01)
            pierwsze.cancel()
            with contextlib.suppress(asyncio.CancelledError):
                await pierwsze
            drugie = asyncio.create_task(k.post(f"{APL.P}/app/lokalne", json={"adres": "http://127.0.0.1:9/v1"}))
            await asyncio.sleep(0.2)
            assert slady == ["start uruchom"]
            wolno.set()
            assert (await drugie).status_code == 200

    try:
        asyncio.run(scenariusz())
    finally:
        wolno.set()
        swiat.zamknij()
    assert slady == ["start uruchom", "koniec uruchom", "start podlacz"]
    assert any("lokalny serwer uruchomiony" in l for l in swiat.logi)
