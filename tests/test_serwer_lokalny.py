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
import re
import shutil
import socket
import sqlite3
import subprocess
import sys
import threading
import time
from functools import partial
from pathlib import Path, PurePosixPath
from types import SimpleNamespace

import pytest

from conftest import REPO, load_script

sys.path.insert(0, str(REPO))
from jarvo import agenci, angielski, local_ai, lokalny_instalator as LI, odinstalowanie, pobieracz, sciezki, telefon  # noqa: E402

LOK = load_script("hq/plugin/lokalne.py", "jarvo_test_serwer_lokalne")
PRACE = load_script("hq/plugin/prace.py", "jarvo_test_serwer_prace")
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
             "/metrics": "prompt_tokens_total 9000\nprompt_seconds_total 3\ntokens_predicted_total 500\n"
                         "tokens_predicted_seconds_total 10\n", "/slots": "[]"}.get(h.path)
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
        assert lok.metryki_generowania() == {"tokeny": 500.0, "sekundy": 10.0, "tempo": None}
        assert RL.ReaktorLokalny(stan_dir=u.stan, lokalne=lok).odczyt()["ok"]
        lok.podlacz(adres)
        assert local_ai.ustawienie(u)["z_kluczem"] is True and zapisane == ["dobry"]
        assert local_ai.klucze(u)["providers.local-ai"]["models"] == {"qwen-8b": {"context_length": 4096}}   # jarvo update
        with pytest.raises(LOK.BladLokalnego) as e:                                  # zły klucz: poprzedni zostaje
            lok.podlacz(adres, "zly")
        assert e.value.kod == "klucz" and zapisane == ["dobry"] and local_ai.ustawienie(u)["z_kluczem"] is True


@pytest.mark.parametrize("panel", [False, True])
def test_postep_czytania_tylko_dla_llama_cpp_i_bez_zmiany_trybu(u, panel, monkeypatch):
    from jarvo import lekki_profil
    monkeypatch.setattr(telefon, "ustaw_w_profilach", lambda *_: [])
    dane = {"data": [{"id": "qwen", "owned_by": "llamacpp", "context_length": 65536}]}
    with serwer(lambda h: odpowiedz(h, 200, json.dumps(dane))) as baza:
        adres = baza + "/v1"
        def podlacz():
            lista = LOK.sprawdz(adres) if panel else local_ai.modele(adres)
            local_ai.wlacz(u, adres, lista=lista)
            return local_ai.klucze(u)["providers.local-ai"]
        wpis = podlacz()
        assert wpis["extra_body"]["return_progress"] and wpis["models"]["qwen"]["context_length"] == 65536
        lekki = lekki_profil.wpis_local_ai(local_ai.ustawienie(u), {})
        assert lekki["extra_body"]["return_progress"] and not lekki["extra_body"]["chat_template_kwargs"]["enable_thinking"]
        dane["data"][0]["owned_by"] = "inny"
        assert "extra_body" not in podlacz()
        assert "return_progress" not in lekki_profil.wpis_local_ai(local_ai.ustawienie(u), {})["extra_body"]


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


POLSKIE = re.compile(r"[ąćęłńóśźż„]|rozmowa|karta|tura|modele:", re.I)


def praca_agentow(u, *opis: str) -> None:
    """`praca.json` z panelu w chwili pracy agentów."""
    plik = u.dane / "jarvo" / "state" / "praca.json"
    plik.parent.mkdir(parents=True, exist_ok=True)
    PRACE.zapisz(plik, {"aktywne": len(opis), "opis": list(opis), "at": time.time()})


@pytest.mark.skipif(not sys.platform.startswith("linux"), reason="język systemu z LC_ALL")
def test_polecenia_local_ai_w_jezyku_systemu_z_prawdziwa_praca_agentow(u, monkeypatch, capsys):
    """313/190: po angielsku także opis pracy, który panel zapisuje po polsku."""
    profil = u.dane / "profiles" / "jarvo" / "config.yaml"
    profil.parent.mkdir(parents=True)
    profil.write_text("model: {}\n", encoding="utf-8")
    monkeypatch.setattr(telefon, "ustaw_w_profilach", lambda _u, k: list(k))
    monkeypatch.setattr(telefon, "zrestartuj_brame", lambda _u: sytuacja)
    monkeypatch.delenv("JARVO_JEZYK", raising=False)
    monkeypatch.setattr(angielski, "_systemu", angielski._systemu.__wrapped__)       # bez pamięci z innych testów
    kanban = u.dane / "kanban.db"
    sytuacje = ["zepsuta", "karty", "praca", "zrestartowana", "nie_dziala", "bez_nadzorcy", "blad: Nie udało się."]
    sytuacja = ""

    def przygotuj() -> None:
        kanban.unlink(missing_ok=True)
        praca_agentow(u)
        if sytuacja == "zepsuta":
            kanban.write_bytes(b"to nie jest baza " * 100)
        elif sytuacja == "karty":
            with contextlib.closing(sqlite3.connect(kanban)) as b, b:
                b.execute("CREATE TABLE tasks (id, title, assignee, status, started_at)")
                b.execute("INSERT INTO tasks VALUES ('t1', 'Report', 'jarvo', 'running', 1)")
        elif sytuacja == "praca":
            praca_agentow(u, "Jarvo: rozmowa", "Web: karta „Report”", "Ads: tura (telegram)", "Ops: rozmowa", "s:x")

    def wyjscie(locale: str) -> list[str]:
        nonlocal sytuacja
        monkeypatch.setenv("LC_ALL", locale)
        (u.stan / local_ai.PLIK).unlink(missing_ok=True)
        local_ai.polecenie_status(u, None, [], None)
        for i, sytuacja in enumerate(sytuacje):
            przygotuj()
            if i % 2:
                local_ai.polecenie_off(u, None, [], None)
            else:
                local_ai.polecenie_on(u, SimpleNamespace(adres="http://127.0.0.1:9/v1", nazwa=None), [], None)
        assert local_ai.polecenie_on(u, SimpleNamespace(adres="x:1", nazwa=None), [], None) == 1
        local_ai.polecenie_status(u, None, [], None)
        w = capsys.readouterr()
        return (w.out + w.err).splitlines()

    pl, en = wyjscie("pl_PL.UTF-8"), wyjscie("en_US.UTF-8")
    assert any("zmienione profile 2 z 2" in w for w in pl), pl
    assert any("2 of 2 profiles changed" in w for w in en), en
    assert len(pl) == len(en) and all(a != b for a, b in zip(pl, en))
    assert not [w for w in en if POLSKIE.search(w)]
    assert any("(Jarvo: rozmowa, Web: karta „Report”, Ads: tura (telegram) +1)" in w for w in pl), pl
    assert any("(Jarvo: conversation, Web: task “Report”, Ads: turn (telegram) +1)" in w for w in en), en


def test_panel_mowi_po_angielsku_kto_wstrzymal_restart(u, monkeypatch):
    monkeypatch.setattr(telefon, "ustaw_w_profilach", lambda _u, k: list(k))
    praca_agentow(u, "Jarvo: rozmowa")
    with serwer(lambda h: odpowiedz(h, 200, '{"data": [{"id": "qwen"}]}')) as baza:
        w = LOK.Lokalne(env={}, porty=(), modul=lambda: (local_ai, u)).podlacz(baza + "/v1")
    assert w["restart"] == "praca" and "Jarvo: rozmowa" in w["uwaga"]
    assert "Jarvo: conversation" in w["uwaga_en"] and not POLSKIE.search(w["uwaga_en"])


def test_wdrozenie_mowi_po_angielsku_co_jest_nie_tak_z_lista_agentow(u, monkeypatch):
    """313/190: dziennik wdrożenia i `opis_en` dla panelu, bez odsyłania do logu."""
    plik = agenci.katalog(u) / "fleet.yaml"
    plik.parent.mkdir(parents=True)
    plik.write_text('{"agents": 5}', encoding="utf-8")
    for jezyk, poczatek in (("en", "ERROR: Cannot read the agent list"), ("pl", "BŁĄD: Nie czytam listy agentów")):
        monkeypatch.setenv("JARVO_JEZYK", jezyk)
        log = []
        assert agenci._wdroz(u, None, log=log.append, czekaj=lambda _s: None, zegar=lambda: 0.0) == 1
        assert len(log) == 1 and log[0].startswith(poczatek)
        stan = agenci.stan(u)
        assert stan["opis"].startswith("Nie czytam listy") and stan["opis_en"].startswith("Cannot read the agent list")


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


@pytest.mark.parametrize("plik, tresc", [
    ("jarvo/state/praca.json", '{"opis": 123, "at": TERAZ}'), ("jarvo/state/praca.json", '{"opis": null, "at": TERAZ}'),
    ("jarvo/state/praca.json", '{"opis": ["Jarvo: rozmowa"], "at": NaN}'), ("jarvo/state/praca.json", '[]'),
    ("kanban/boards", "plik zamiast katalogu")])
def test_dziwny_zapis_pracy_tez_wstrzymuje_restart(u, monkeypatch, plik, tresc):
    """313/33: katalog tablic, którego nie da się wymienić, i praca.json z polami innego rodzaju to nie brak pracy."""
    monkeypatch.setattr(telefon, "zrestartuj_brame", lambda _u: pytest.fail("restart bez wiedzy, czy ktoś pracuje"))
    (u.dane / plik).parent.mkdir(parents=True)
    (u.dane / plik).write_text(tresc.replace("TERAZ", str(time.time())), encoding="utf-8")
    assert telefon.restart_bramy_gdy_wolno(u)[0] == "nie_sprawdze"


def test_zwykly_plik_obok_tablic_nie_wstrzymuje_restartu(u, monkeypatch):
    monkeypatch.setattr(telefon, "zrestartuj_brame", lambda _u: "zrestartowana")
    (u.dane / "kanban" / "boards" / "pusta").mkdir(parents=True)
    (u.dane / "kanban" / "boards" / "notatka.txt").write_text("x", encoding="utf-8")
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


def test_stojace_pobieranie_nie_pokazuje_dawnej_predkosci(u, monkeypatch):
    """313/25: łącze stoi, instalator milczy: pasek zostaje, prędkość 0 i bez czasu do końca, aż bajty znów przyjdą."""
    zegar = [100.0]
    monkeypatch.setattr(LOK, "time", SimpleNamespace(monotonic=lambda: zegar[0]))
    widziane = []

    def praca(lok, postep):
        def stan(sekund=0.0, **pola):
            zegar[0] += sekund
            if pola:
                postep({"etap": "model", "razem": 10_000_000, "procent": 20, **pola})
            s = lok.stan_instalacji()
            widziane.append((s["trwa"], s["pobrano"], s["predkosc_bps"], s["eta_s"]))

        stan(pobrano=0)
        stan(1, pobrano=1_000_000)
        stan(5)
        stan(30)
        stan(1, pobrano=1_000_000, start=True)                    # ponowione połączenie, jeszcze bez bajtów
        stan(1, pobrano=2_000_000)
        stan(1, pobrano=3_000_000, predkosc_bps=0, eta_s=0)       # wartości wprost od instalatora, także zero
        return {"model": "Qwen"}

    zainstaluj(u, praca)
    assert widziane == [(True, 0, 0, None), (True, 1_000_000, 1_000_000, 9), (True, 1_000_000, 1_000_000, 9),
                        (True, 1_000_000, 0, None), (True, 1_000_000, 0, None), (True, 2_000_000, 1_000_000, 8),
                        (True, 3_000_000, 0, 0)]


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
        with pytest.raises(LOK.BladLokalnego) as podpiety:
            lok.podlacz("http://127.0.0.1:9/v1")
        assert podpiety.value.kod == "instalacja_trwa"
        return {"model": e.value.kod}

    lok = zainstaluj(u, praca)
    assert lok.stan_instalacji()["wynik"] == {"model": "instalacja_trwa"}
    assert lok.uruchom() == {"model": "x"}


@pytest.mark.parametrize("podaje_dlugosc", [True, False])
def test_duzy_model_na_lichym_laczu_pobiera_sie_do_konca(tmp_path, monkeypatch, podaje_dlugosc):
    """313/25: łącze zrywa się wiele razy bez błędu, więcej razy, niż wolno prób bez postępu. Nic nie zaczyna się od
    nowa, a prędkości nie zawyża część pobrana wcześniej."""
    dane = os.urandom(200_000)
    zakresy = []

    def rwie(h):
        od = int((h.headers.get("Range") or "bytes=0-")[6:-1])
        zakresy.append(od)
        h.send_response(206 if od else 200)
        if podaje_dlugosc:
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


def test_urwany_model_bez_dlugosci_czeka_na_wznowienie_zamiast_zastapic_dobry(tmp_path, monkeypatch):
    dane = b"pierwsza-druga"
    cel = tmp_path / "model.gguf"
    cel.write_bytes(b"poprzedni")
    czesc = tmp_path / "model.gguf.czesc"
    zakresy = []

    def pobranie(h):
        zakresy.append(h.headers.get("Range"))
        h.send_response(206 if zakresy[-1] else 200)
        h.end_headers()
        if len(zakresy) == 1:
            h.wfile.write(dane[:8])
        elif len(zakresy) == 3:
            h.wfile.write(dane[8:])

    monkeypatch.setattr(pobieracz.time, "sleep", lambda _s: None)
    with serwer(pobranie) as baza:
        args = (baza + "/model", cel, hashlib.sha256(dane).hexdigest(), len(dane))
        with pytest.raises(pobieracz.BladPobierania):
            pobieracz.pobierz(*args, proby=1, pasek=False)
        assert cel.read_bytes() == b"poprzedni" and czesc.read_bytes() == dane[:8]
        pobieracz.pobierz(*args, proby=1, pasek=False)
    assert zakresy == [None, "bytes=8-", "bytes=8-"]
    assert cel.read_bytes() == dane and not czesc.exists()


def test_mlx_bez_oid_i_dlugosci_nie_zapisuje_fragmentu_ani_znacznika(tmp_path):
    dane = b'{"model":"nowy"}'
    kat = tmp_path / "mlx"
    kat.mkdir()
    plik = kat / "config.json"
    plik.write_bytes(b'{"model":"poprzedni"}')
    zakresy = []

    def pobranie(h):
        zakresy.append(h.headers.get("Range"))
        h.send_response(206 if zakresy[-1] else 200)
        if zakresy[-1]:
            h.send_header("Content-Range", f"bytes 5-{len(dane) - 1}/{len(dane)}")
        h.end_headers()
        if not zakresy[-1]:
            h.wfile.write(dane[:5])
        elif len(zakresy) == 4:
            h.wfile.write(dane[5:])

    with serwer(pobranie) as baza:
        wpis = {"katalog": "mlx", "pliki": [{"cel": plik.name, "url": baza + "/config", "rozmiar": len(dane)}]}
        with pytest.raises(LI.BladInstalacjiLokalnej) as e:
            LI.pobierz_model_mlx("mlx", wpis, tmp_path, pasek=False)
        assert e.value.kod == "blad_pobierania"
        assert "rozmiar" in e.value.komunikat and "size" in e.value.komunikat_en
        assert plik.read_bytes() == b'{"model":"poprzedni"}' and not (kat / LI.modele.ZNACZNIK).exists()
        LI.pobierz_model_mlx("mlx", wpis, tmp_path, pasek=False)
    assert zakresy == [None, "bytes=5-"] * 2
    assert plik.read_bytes() == dane and LI.modele.gotowy(kat, wpis, mlx=True)
    inny = tmp_path / "zamiana.json"
    inny.write_bytes(b"!" * len(dane))
    inny.replace(plik)
    assert not LI.modele.gotowy(kat, wpis, mlx=True)


@pytest.mark.parametrize('zakres,etykieta', [('bytes 3-5/9', 'a'), ('bytes 3-4/6', 'a'), ('bytes 3-5/6', 'b')])
def test_mlx_zmiana_rewizji_lub_niespojny_zakres_nie_zastepuje_pliku(tmp_path, zakres, etykieta):
    cel = tmp_path / 'config.json'
    cel.write_bytes(b'stary!')
    zadania = []

    def pobranie(h):
        zadania.append(h.headers.get('If-Range'))
        wznowienie = h.headers.get('Range') is not None
        h.send_response(206 if wznowienie else 200)
        if wznowienie:
            h.send_header('Content-Range', zakres)
        h.send_header('ETag', f'"{etykieta}"' if wznowienie else '"a"')
        h.end_headers()
        h.wfile.write(b'123' if wznowienie else b'abc')

    with serwer(pobranie) as adres, pytest.raises(LI.BladInstalacjiLokalnej) as blad:
        LI._pobierz_git_blob_hf(adres + '/plik', cel, '', 6, nazwa='config')
    assert blad.value.kod == 'blad_pobierania' and cel.read_bytes() == b'stary!'
    assert zadania == [None, '"a"']


def test_pobieranie_bez_postepu_konczy_sie_bledem(tmp_path, monkeypatch):
    monkeypatch.setattr(pobieracz.time, "sleep", lambda _s: None)
    pytania = []
    with serwer(lambda h: pytania.append(1) or odpowiedz(h, 500, "")) as baza:
        with pytest.raises(pobieracz.BladPobierania):
            pobieracz.pobierz(baza + "/m", tmp_path / "m", "0" * 64, 10, proby=3, pasek=False)
    assert len(pytania) == 3


# ----------------------------------------------------------------------------------------------- port usługi
# po SIGTERM jak duży serwer: trzyma port jeszcze `zamyka_s`, ale system nie pokazuje już jego wiersza polecenia
SLUCHACZ = """
import ctypes, signal, socket, sys, time
g = socket.socket(); g.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
g.bind(("127.0.0.1", int(sys.argv[1]))); g.listen()
def koniec(*_):
    signal.signal(signal.SIGTERM, signal.SIG_IGN)
    if sys.platform == "linux":
        pola = open("/proc/self/stat").read().rpartition(")")[2].split()
        ctypes.memset(int(pola[45]), 0, int(pola[46]) - int(pola[45]))
    time.sleep(float(sys.argv[2])); sys.exit(0)
signal.signal(signal.SIGTERM, koniec)
print("gotowy", flush=True)
while True: time.sleep(1)
"""


def czekaj_na(warunek) -> None:
    koniec = time.monotonic() + 10
    while not warunek():
        assert time.monotonic() < koniec
        time.sleep(0.05)


@contextlib.contextmanager
def program(sciezka: Path, *, zamyka_s: float = 0.0):
    """Prawdziwy program o podanej ścieżce (kopia interpretera), który słucha na wolnym porcie."""
    sciezka.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(os.path.realpath(sys.executable), sciezka)
    with socket.socket() as g:
        g.bind(("127.0.0.1", 0))
        port = g.getsockname()[1]
    argv = [str(sciezka), "-c", SLUCHACZ, str(port), str(zamyka_s), "--log-file", str(sciezka.parent / "test.log")]
    p = subprocess.Popen(argv, stdout=subprocess.PIPE, text=True, env={**os.environ, "PYTHONHOME": sys.base_prefix})
    try:
        assert p.stdout.readline().strip() == "gotowy"
        yield p, port, argv
    finally:
        p.kill()
        p.wait()
        p.stdout.close()


linux = pytest.mark.skipif(not sys.platform.startswith("linux"), reason="procesy i gniazda w /proc")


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
@pytest.mark.parametrize("juz_sie_zamyka", [False, True])
def test_wlasny_serwer_ktory_sie_zamyka_to_nie_inny_program(u, bez_systemd, juz_sie_zamyka):
    """313/189: serwer z dużym modelem oddaje port dopiero po chwili, także gdy zatrzymał go wcześniej nadzorca."""
    with program(u.program / "llama-server", zamyka_s=3.5) as (proces, port, argv):
        LI.zapisz_stan_uslugi(u, {"argv": argv, "port": port, "wlaczony": True})
        if juz_sie_zamyka:
            proces.terminate()
        LI.zatrzymaj_poprzedni_serwer(u, limit_s=15)
        assert LI._port_wolny(port=port) and proces.wait(5) == 0


@linux
def test_program_innego_konta_na_porcie_jest_cudzy_choc_systemu_nie_widac(u, monkeypatch, bez_systemd):
    """313/114: usługa systemowa ollama działa na własnym koncie, więc lsof i ss nie pokazują jej procesu."""
    with serwer(lambda h: odpowiedz(h, 200, '{"data": [{"id": "cudzy"}]}')) as baza:
        port = int(baza.rsplit(":", 1)[1])
        nasz = u.program / "llama-server"
        nasz.write_text("", encoding="utf-8")
        LI.zapisz_stan_uslugi(u, {"argv": [str(nasz), "--port", str(port)], "binarka": str(nasz), "port": port,
                                  "adres": baza + "/v1"})
        with monkeypatch.context() as m:
            m.setattr(LI, "_wykonaj_cicho", lambda *_a, **_k: (1, ""))
            assert LI._procesy_na_porcie(port) == [(os.getpid(), Path("/proc/self/comm").read_text().strip())]
            uid = os.getuid()
            m.setattr(LI.os, "getuid", lambda: uid + 1)                 # gniazdo należy teraz do „innego konta”
            for proba in (lambda: LI.zatrzymaj_poprzedni_serwer(u, limit_s=4), lambda: LI.uruchom_zainstalowany(u),
                          lambda: LI.odmow_zajetego_portu(u, port)):
                with pytest.raises(LI.BladInstalacjiLokalnej) as e:
                    proba()
                assert e.value.kod == "port_zajety" and "program innego konta (" in e.value.komunikat
                assert "a program of another account (" in e.value.komunikat_en


def test_czyj_jest_program_na_porcie(monkeypatch):
    P = odinstalowanie.Proces
    argv = ["/jarvo/llama-server", "-m", "/m odel.gguf", "--port", "8080"]
    pelne = subprocess.list2cmdline(argv) if os.name == "nt" else " ".join(argv)
    lista = [P(1, 1, "/jarvo/llama-server", pelne), P(2, 1, "/usr/bin/ollama", "/usr/bin/ollama serve"),
             P(3, 1, "", ""), P(4, 1, "(llama-server)", "(llama-server)"),
             P(5, 1, "/usr/bin/python3", "/usr/bin/python3 /jarvo/llama-server -m /m odel.gguf --port 8080"),
             P(6, 1, "/moje/llama-server", "/moje/llama-server -m x"),
             P(7, 1, "/jarvo/llama-server-moj", "/jarvo/llama-server-moj -m x"),
             P(12, 1, "/usr/bin/python3", "/usr/bin/python3 /inna/usluga.py " + pelne),
             P(10, 1, argv[0], pelne.replace("m odel", "cudzy")),
             P(11, 1, "/moje/llama-server", pelne.replace("/jarvo/", "/moje/"))]
    monkeypatch.setattr(odinstalowanie, "procesy", lambda: lista)
    monkeypatch.setattr(odinstalowanie, "zyje", lambda pid: pid == 8)
    konczy = ([], "") if os.name != "nt" else ([], "cos")
    for pid, polecenie, zatrzymywane, wynik in (
            (1, argv, set(), ([1], "")), (5, argv, set(), ([5], "") if os.name != "nt" else ([], "python3")),
            (2, argv, set(), ([], "ollama")), (2, argv, {2}, ([], "ollama")),
            (10, argv, set(), ([], "llama-server")), (11, argv, set(), ([], "llama-server")),
            (12, argv, set(), ([], "python3")),
            (6, argv, set(), ([], "llama-server")), (7, argv, set(), ([], "llama-server-moj")),
            (3, argv, set(), konczy), (4, argv, set(), konczy if os.name != "nt" else ([], "(llama-server)")),
            (3, argv, {3}, ([], "")), (9, argv, set(), ([], "")),
            (8, argv, set(), ([], "cos")), (8, argv, {8}, ([], "")), (1, [], set(), ([], "llama-server"))):
        monkeypatch.setattr(LI, "_procesy_na_porcie", lambda _p, pid=pid: [(pid, "cos")])
        assert LI._kto_trzyma_port(8080, polecenie, zatrzymywane) == wynik, (pid, zatrzymywane)


def test_nieznany_wlasciciel_portu_nie_daje_sukcesu_ani_nie_zaczyna_pobierania(u, monkeypatch):
    stan = {"argv": [sys.executable, "-u", "mlx_serwer.py"], "wlaczony": True, "port": LI.PORT}
    LI.zapisz_stan_uslugi(u, stan)
    monkeypatch.setattr(LI, "_port_wolny", lambda *_a: False)
    monkeypatch.setattr(LI, "_procesy_na_porcie", lambda _p: [])
    monkeypatch.setattr(LI, "_cudze_konto_na_porcie", lambda _p: "")
    monkeypatch.setattr(local_ai, "modele", lambda *_a, **_k: pytest.fail("zapytanie do obcego serwera"))
    monkeypatch.setattr(pobieracz, "zainstaluj", lambda *_a, **_k: pytest.fail("pobieranie mimo zajętego portu"))
    for proba in (lambda: LI.uruchom_zainstalowany(u),
                  lambda: LI.zainstaluj(u, REPO, sprzet=LI.Sprzet("linux", "x64", "linux-x64", 16.0, "brak"))):
        with pytest.raises(LI.BladInstalacjiLokalnej) as e:
            proba()
        assert e.value.kod == "port_zajety"
        assert "potwierdzić" in e.value.komunikat and "verify" in e.value.komunikat_en
        assert LI.wczytaj_stan_uslugi(u) == stan


def test_obcy_serwer_zajal_port_podczas_startu(u, monkeypatch, bez_systemd):
    with serwer(lambda h: odpowiedz(h, 200, '{"data":[{"id":"model"}]}')) as baza:
        port = int(baza.rsplit(":", 1)[1])
        LI.zapisz_stan_uslugi(u, {"argv": [sys.executable, "-c", "import time; time.sleep(60)"],
                                  "port": port, "adres": baza + "/v1"})
        monkeypatch.setattr(LI, "_port_wolny", lambda *_a: True)   # w chwili pierwszego sprawdzenia jeszcze wolny
        monkeypatch.setattr(LI, "_procesy_na_porcie", lambda _p: [(os.getpid(), "obcy")])
        with pytest.raises(LI.BladInstalacjiLokalnej) as e:
            LI.uruchom_zainstalowany(u, limit_s=3)
        assert e.value.kod == "port_zajety"
        assert not LI.wczytaj_stan_uslugi(u).get("wlaczony")


def test_zajety_port_zatrzymuje_instalacje_przed_pobieraniem(u, monkeypatch):
    monkeypatch.setattr(LI, "_port_wolny", lambda *_a: False)
    monkeypatch.setattr(LI, "_kto_trzyma_port", lambda *_a: ([], "ollama"))
    monkeypatch.setattr(LI.pobieracz, "zainstaluj", lambda *_a, **_k: pytest.fail("pobieranie mimo zajętego portu"))
    with pytest.raises(LI.BladInstalacjiLokalnej) as e:
        LI.zainstaluj(u, REPO, sprzet=LI.Sprzet("linux", "x64", "linux-x64", 16.0, "brak"), pasek=False)
    assert e.value.kod == "port_zajety" and "ollama" in e.value.komunikat


@pytest.mark.parametrize("stary", [{}, {"wlaczony": False, "nazwa": "Stary"}])
def test_nieudana_proba_nie_wlacza_autostartu(u, monkeypatch, bez_systemd, stary):
    if stary:
        LI.zapisz_stan_uslugi(u, stary)

    def proba(_u, _app):
        LI.zapisz_stan_uslugi(_u, {"wlaczony": True, "nazwa": "Nowy"})
        raise LI.BladInstalacjiLokalnej("serwer_blad", "Niepoprawna odpowiedź.", "Invalid reply.")

    monkeypatch.setattr(LI, "_port_wolny", lambda *_a: True)
    monkeypatch.setattr(LI, "_zainstaluj", proba)
    with pytest.raises(LI.BladInstalacjiLokalnej) as e:
        LI.zainstaluj(u, REPO)
    assert e.value.kod == "serwer_blad" and LI.wczytaj_stan_uslugi(u) == stary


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
    assert pada(RuntimeError("config agenta"), podpiety=True) == "Nowy"            # nowy działa, nie wyszło podpięcie


@linux
@pytest.mark.parametrize("etap", ["przed_startem", "w_trakcie_zapisu", "po_zapisie", "uszkodzona_proba"])
def test_przerwana_instalacja_zatrzymuje_nowy_serwer_i_uruchamia_poprzedni(u, monkeypatch, bez_systemd, etap):
    """Przez publiczny instalator: prawdziwe procesy i HTTP, lokalny pakiet bez pobierania wag."""
    with socket.socket() as g:
        g.bind(('127.0.0.1', 0))
        port = g.getsockname()[1]
    adres = f'http://127.0.0.1:{port}/v1'
    monkeypatch.setattr(LI, 'PORT', port)
    monkeypatch.setattr(LI, 'ADRES', adres)
    sprawdz_port = LI.odmow_zajetego_portu
    monkeypatch.setattr(LI, 'odmow_zajetego_portu', lambda u, port=port: sprawdz_port(u, port))
    monkeypatch.setattr(LI, 'polecenie_serwera', partial(LI.polecenie_serwera, port=port))
    stara, nowa = (u.program / nazwa / 'llama-server' for nazwa in ('stara', 'nowa'))
    for binarka in (stara, nowa):
        binarka.parent.mkdir()
        binarka.write_text(f"""#!{sys.executable}
import json, sys
from http.server import BaseHTTPRequestHandler, HTTPServer
class H(BaseHTTPRequestHandler):
    def odp(self, wynik):
        self.send_response(200)
        self.end_headers()
        self.wfile.write(json.dumps(wynik).encode())
    def do_GET(self):
        self.odp({{'data':[{{'id':'{binarka.parent.name}'}}]}})
    def do_POST(self):
        self.rfile.read(int(self.headers['Content-Length']))
        self.odp({{'choices':[{{'text':'{binarka.parent.name}'}}]}})
HTTPServer(('127.0.0.1', int(sys.argv[sys.argv.index('--port')+1])), H).serve_forever()
""", encoding='utf-8')
        binarka.chmod(0o700)

    def model(_mid, wpis, baza, **_kw):
        kat = LI.modele.katalog(baza, wpis)
        kat.mkdir(parents=True, exist_ok=True)
        for plik in wpis['pliki']:
            (kat / plik['cel']).write_bytes(b'GGUF')

    monkeypatch.setattr(pobieracz, 'zainstaluj', lambda *_a, **_kw: nowa.parent)
    monkeypatch.setattr(LI.modele, 'zainstaluj', model)
    procesy = []
    start = LI._uruchom_proces_w_tle

    def uruchom(*a, **kw):
        p = start(*a, **kw)
        procesy.append(p)
        return p

    monkeypatch.setattr(LI, '_uruchom_proces_w_tle', uruchom)
    log = str(stara.parent / 'test.log')
    argv = [str(stara), '--port', str(port), '--log-file', log]
    stary = {'argv': argv, 'binarka': str(stara), 'port': port, 'adres': adres, 'wlaczony': True,
             'nazwa': 'Stary', 'log_plik': log}
    LI.zapisz_stan_uslugi(u, stary)
    zapisz = LI.zapisz_stan_uslugi

    def zapis(uklad, dane):
        if etap == 'w_trakcie_zapisu' and dane['wlaczony'] and dane['binarka'] == str(nowa):
            raise SystemExit
        zapisz(uklad, dane)

    def postep(dane):
        if etap == 'przed_startem' and dane['etap'] == 'uruchamianie':
            raise KeyboardInterrupt
        if dane['etap'] == 'podpinanie':
            assert 'nowa' in local_ai.modele(adres)
            if etap == 'uszkodzona_proba':
                raise LI.BladInstalacjiLokalnej('serwer_blad', 'Błąd', 'Error')
            raise KeyboardInterrupt

    monkeypatch.setattr(LI, 'zapisz_stan_uslugi', zapis)
    try:
        uruchom(u, argv, stara.parent)
        czekaj_na(lambda: 'stara' in local_ai.modele(adres))
        blad = {'w_trakcie_zapisu': SystemExit, 'uszkodzona_proba': LI.BladInstalacjiLokalnej}.get(etap, KeyboardInterrupt)
        with pytest.raises(blad):
            LI.zainstaluj(u, REPO, sprzet=LI.Sprzet('linux', 'x64', 'linux-x64', 7.8, 'brak'), postep=postep)
        czekaj_na(lambda: local_ai.modele(adres))
        assert LI.sprawdz_odpowiedz_serwera(adres)['choices'][0]['text'] == 'stara'
        assert procesy[0].wait(5) is not None
        assert all(p.wait(5) is not None for p in procesy[1:-1])
        assert LI.wczytaj_stan_uslugi(u) == stary
    finally:
        for p in procesy:
            LI._zakoncz_proces(p)


@pytest.mark.parametrize("mlx", [False, True])
def test_przerwana_proba_nie_zostawia_serwera(u, monkeypatch, mlx):
    """Ctrl+C w czasie wczytywania modelu: o serwerze z próby stan usługi jeszcze nie wie."""
    proces = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(60)"])

    def przerwij(*_a, **_k):
        raise KeyboardInterrupt

    monkeypatch.setattr(LI, "_uruchom_proces_w_tle", lambda *_a, **_k: proces)
    monkeypatch.setattr(LI, "_czekaj_na_serwer", przerwij)
    kandydat = [{"flagi": [], "kontekst": 4096, "kv": "f16"}]
    try:
        with pytest.raises(KeyboardInterrupt):
            if mlx:
                LI.uruchom_z_doborem_okna_mlx(u, Path(sys.executable), u.dane, kandydat)
            else:
                LI.uruchom_z_doborem_okna(u, Path(sys.executable), u.dane / "m.gguf", [], kandydat)
        assert proces.poll() is not None
    finally:
        proces.kill()
        proces.wait()


def test_usluga_systemd_startuje_z_folderu_ze_spacja_i_procentem(tmp_path):
    """313/115: treść jednostki i, gdy jest systemd, prawdziwe odczytanie jej przez systemd-analyze."""
    kat = tmp_path / "Mój folder 100%"
    kat.mkdir()
    prog = kat / "llama-server"
    prog.write_text("#!/bin/sh\n", encoding="utf-8")
    prog.chmod(0o755)
    # Uruchamiamy generator jednostki linuksowej również na Windows, więc podajemy ścieżki systemd.
    cel = PurePosixPath(kat.as_posix())
    unit = LI.tresc_jednostki_systemd([str(cel / prog.name), "-m", str(cel / "$x.gguf"), "--port", "8080"], cel, nazwa_modelu="M 50%")
    zapis = str(cel).replace("%", "%%")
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
            powrot = asyncio.create_task(k.post(f"{APL.P}/app/lokalne/uruchom", json={}))
            drugie = asyncio.create_task(k.post(f"{APL.P}/app/lokalne", json={"adres": "http://127.0.0.1:9/v1"}))
            await asyncio.sleep(0.2)
            assert not powrot.done() and not drugie.done() and slady == ["start uruchom"]
            wolno.set()
            assert (await powrot).json() == {"model": "x"}
            assert (await drugie).status_code == 200

    try:
        asyncio.run(scenariusz())
    finally:
        wolno.set()
        swiat.zamknij()
    assert slady == ["start uruchom", "koniec uruchom", "start podlacz"]
    assert any("lokalny serwer uruchomiony" in l for l in swiat.logi)
