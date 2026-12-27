"""Komputer: styk wtyczki z Hermesem i rzeczywistym procesem Rust."""
import importlib.util
import json
import os
import re
import socket
import subprocess
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor
from types import SimpleNamespace

import pytest

from conftest import REPO
from porownanie_komputera import zgoda as zgoda_karty


def test_cofniecie_po_korekcie_zegara(tmp_path):
    z = zgoda_karty.zapisz_zgode_platnosci(tmp_path, "5 PLN", "a.pl", zrodlo="w:m", teraz=1000)
    zgoda_karty.zapisz_zgode_platnosci(tmp_path, "5 PLN", "a.pl", zrodlo="w:m", teraz=990, odmowa=True)
    assert not zgoda_karty.zuzyj_zgode_platnosci(tmp_path, z["id"], teraz=1001)
    assert zgoda_karty.blokada_sejfu(tmp_path, "a.pl")


@pytest.fixture
def wtyczka(monkeypatch, tmp_path):
    monkeypatch.setenv("JARVO_KOMPUTER_BIN", os.environ["JARVO_KOMPUTER_PROBY"])
    monkeypatch.setenv("JARVO_ROOT", str(tmp_path))
    monkeypatch.delenv("HERMES_CUA_DRIVER_CMD", raising=False)
    monkeypatch.delenv("HERMES_KANBAN_TASK", raising=False)
    monkeypatch.setenv("JARVO_KOMPUTER_GRUPA", "g" * 32)
    monkeypatch.setenv("JARVO_KOMPUTER_KARTA", "t_cudza")
    spec = importlib.util.spec_from_file_location("jarvo_komputer_plugin", REPO / "komputer" / "plugin" / "__init__.py")
    m = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(m)
    try:
        yield m
    finally:
        m._na_wyjscie()


def test_computer_use_laczy_sie_od_nowa_po_zamknietym_polaczeniu(wtyczka, monkeypatch):
    """27.11 W3: po `jarvo komputer off/on` każdy `capture` dawał „Connection closed” (MCPError z nowszego `mcp`,
    którego Hermes nie uznawał za zamkniętą sesję); po owinięciu Hermes łączy się od nowa."""
    import types

    class MCPError(Exception):
        def __init__(self, code, message):
            super().__init__(code, message)
            self.error = types.SimpleNamespace(code=code, message=message)

    class _CuaDriverSession:
        @staticmethod
        def _is_closed_session_error(exc):
            return isinstance(exc, EOFError)

    wyj, typy, sesja = (types.ModuleType(n) for n in ("mcp.shared.exceptions", "mcp.types",
                                                      "tools.computer_use.cua_backend_session"))
    wyj.MCPError, typy.CONNECTION_CLOSED, sesja._CuaDriverSession = MCPError, -32000, _CuaDriverSession
    monkeypatch.setitem(sys.modules, "mcp.shared.exceptions", wyj)
    monkeypatch.setitem(sys.modules, "mcp.types", typy)
    monkeypatch.setitem(sys.modules, "tools.computer_use.cua_backend_session", sesja)
    m = wtyczka
    assert m.ponawiaj_po_zamknieciu() and m.ponawiaj_po_zamknieciu()          # drugi raz bez podwójnego owinięcia
    zamkniete = _CuaDriverSession._is_closed_session_error
    assert zamkniete(MCPError(-32000, "Connection closed")) and zamkniete(EOFError())
    assert not zamkniete(MCPError(-32603, "Internal error")) and not zamkniete(ValueError())


def test_pracownik_karty_ma_wlasny_klucz_grupy_ekranu(wtyczka):
    """Wtyczka trzyma klucz grupy ekranu w otoczeniu procesu, a proces potomny (pracownik karty z otoczeniem bramy
    Hermesa) dziedziczy go razem z resztą otoczenia: tam wtyczka bierze własny klucz z PID procesu, a obok kartę
    procesu (JARVO_KOMPUTER_KARTA), którą Hermes zostawia bramce computer_use."""
    brama = wtyczka.grupa_ekranu()
    assert brama.startswith(f"p{os.getpid()}-") and wtyczka.grupa_ekranu() == brama
    assert "JARVO_KOMPUTER_KARTA" not in os.environ                 # brama bez karty nie niesie cudzej
    kod = ("import importlib.util, os, sys; s = importlib.util.spec_from_file_location('w', sys.argv[1]); "
           "m = importlib.util.module_from_spec(s); s.loader.exec_module(m); "
           "print(os.getpid(), m.grupa_ekranu(), os.environ['JARVO_KOMPUTER_KARTA'])")
    pid, pracownik, karta = subprocess.run([sys.executable, "-I", "-c", kod, str(REPO / "komputer" / "plugin" /
                                                                                "__init__.py")],
                                           capture_output=True, text=True, timeout=30, check=True,
                                           env={**os.environ, "HERMES_KANBAN_TASK": "t_8a8a79ab"}).stdout.split()
    assert pracownik != brama and pracownik.startswith(f"p{pid}-") and karta == "t_8a8a79ab"
    assert re.fullmatch(r"p[0-9]+-[0-9a-f]{32}", pracownik) and os.environ["JARVO_KOMPUTER_GRUPA"] == brama


def test_wtyczka_natywnie_bez_uslugi(wtyczka, tmp_path, monkeypatch):
    monkeypatch.delenv("JARVO_KOMPUTER_GNIAZDO", raising=False)
    monkeypatch.setenv("JARVO_ROOT", str(tmp_path))
    stan = json.loads(wtyczka.obsluz({"akcja": "stan"}))
    assert stan["ok"] is False and "jarvo komputer on" in stan["blad"]


@pytest.mark.linux_only
def test_wtyczka_jarva_przez_ster(wtyczka, tmp_path, monkeypatch):
    pl = wtyczka
    narzedzia, haki = [], {}

    class Ctx:
        def register_tool(self, **kw):
            narzedzia.append(kw)

        def register_hook(self, nazwa, fn):
            haki[nazwa] = fn

    monkeypatch.setitem(sys.modules, "tools.computer_use", None)
    monkeypatch.setitem(sys.modules, "tools.computer_use.cua_backend_session", None)
    pl.register(Ctx())
    assert haki == {"pre_tool_call": pl._poczta_zamiast_telefonu}
    klucz = os.environ["JARVO_KOMPUTER_GRUPA"]
    assert klucz.startswith(f"p{os.getpid()}-") and pl.grupa_ekranu() == klucz
    assert [n["name"] for n in narzedzia] == ["komputer"] and narzedzia[0]["toolset"] == "komputer"
    assert narzedzia[0]["schema"] == pl.SCHEMAT
    obsluz = narzedzia[0]["handler"]
    assert obsluz({"acja": "idz", "adres": "https://sklep.jarvo.test/"}).startswith("BŁĄD pole: nie ma pola `acja`")
    with tempfile.TemporaryDirectory(dir="/tmp") as root, socket.socket(socket.AF_UNIX) as ster, ThreadPoolExecutor(1) as pula:
        monkeypatch.setenv("JARVO_ROOT", root)
        adres = pl.adres_natywny(root)
        assert adres == os.path.join(root, "stan", "komputer", "ster.sock")
        os.makedirs(os.path.dirname(adres))
        ster.bind(adres)
        ster.settimeout(5)
        ster.listen()
        odpowiedz = pula.submit(obsluz, {"akcja": "stan"}, session_id="zakup", task_id="film", ctx=Ctx())
        with ster.accept()[0] as gniazdo, gniazdo.makefile("rb") as wejscie:
            gniazdo.settimeout(5)
            assert json.loads(wejscie.readline()) == {"polecenie": "stan", "rozmowa": pl.rozmowa_sesji("zakup")}
            gniazdo.sendall(b'{"ok":true,"atspi":true}\n')
        stan = json.loads(odpowiedz.result())
        assert stan["ok"] and stan["dziala"] and stan["drzewo_dostepnosci"]
    bramka = str(tmp_path / "bramka")
    monkeypatch.setenv("HERMES_CUA_DRIVER_CMD", bramka)
    assert pl._wywolanie_bramki() == [bramka, "mcp"]


def test_dwie_rozmowy_panelu_jednej_bramy_w_osobnych_oknach(wtyczka, monkeypatch):
    """Jak w pracowniku Hermesa: osobna pętla bramki na rozmowę, także po powrocie z _get_backend."""
    klucz = "JARVO_KOMPUTER_ROZMOWA"
    cb = SimpleNamespace(cua_driver_child_env=lambda base_env=None: dict(base_env or {}))
    with ThreadPoolExecutor(1) as a, ThreadPoolExecutor(1) as b:
        petle = {"w_001a21b31b2d12bff7794": a, "w_001a21b41b7cdae1c91a6": b}

        def backend(session_id=""):
            return petle[session_id].submit(cb.cua_driver_child_env, {"CUA_DRIVER_RS_TELEMETRY_ENABLED": "0"}).result()

        tool = SimpleNamespace(_get_backend=backend)
        monkeypatch.setitem(sys.modules, "tools.computer_use", SimpleNamespace(cua_backend=cb, tool=tool))
        assert wtyczka.zwiaz_computer_use() and wtyczka.zwiaz_computer_use()
        for sesja in petle:
            env = tool._get_backend(session_id=sesja)
            assert env == {klucz: wtyczka.rozmowa_sesji(sesja), "CUA_DRIVER_RS_TELEMETRY_ENABLED": "0"}
        for sesja, petla in petle.items():
            assert petla.submit(cb.cua_driver_child_env).result()[klucz] == wtyczka.rozmowa_sesji(sesja)
        assert klucz not in cb.cua_driver_child_env({klucz: "obca"})


def test_zakup_na_polecenie_w_rozmowie(wtyczka):
    rozmowa = wtyczka.rozmowa_sesji("zakup")
    assert rozmowa and rozmowa != wtyczka.rozmowa_sesji("inna")
    assert wtyczka._stan({"ok": True, "platnosci_na_polecenie": True})["platnosci_na_polecenie"]
    proces = wtyczka._MOST._p
    wtyczka._na_wyjscie()
    assert proces.returncode == 0


def test_nieoplacony_zakup_wymaga_sprawdzenia_stanu(wtyczka):
    sc = {"warning": "Nie używaj starego linku. Sprawdź blokady środków."}
    assert sc["warning"] in wtyczka._opis_migawki(sc)


def test_okno_3ds_banku_w_ramce_ramki_platnosci_czytelne_i_klikalne(wtyczka):
    rada = "Bank wymaga 3-D Secure. Przy kodzie e-mail użyj przygotowanego okna Gmail w Komputerze, bez telefonu."
    assert rada in wtyczka._opis_migawki({"warning": rada})


def test_schemat_krokow_komputera_nazywa_kazde_dzialanie_paczki(wtyczka):
    krok = wtyczka.KROK_SCHEMAT
    assert krok["minProperties"] == 1 and krok["additionalProperties"] is True
    assert krok == wtyczka.SCHEMAT["parameters"]["properties"]["kroki"]["items"]


def test_migawka_ukrywa_wartosci_pol_karty(wtyczka):
    linie = wtyczka._drzewo([{"element_index": 1, "role": "entry", "label": "Numer karty", "value": "4242 4242 4242 4242"},
                        {"element_index": 2, "role": "entry", "label": "Kod bezpieczeństwa", "value": "091"},
                        {"element_index": 3, "role": "entry", "label": "Data ważności", "value": "12 / 31"},
                        {"element_index": 4, "role": "entry", "label": "Imię i nazwisko", "value": "JAREK JAROSZ"}])
    assert all("•••• (wpisane)" in x for x in linie[:3]) and not any(v in "".join(linie) for v in ("4242", "091", "12 / 31"))
    assert linie[3].endswith("= „JAREK JAROSZ”")
    assert "•••• (wpisane)" in wtyczka._drzewo([{"element_index": 5, "role": "entry", "label": "CID", "value": "1214"}])[0]
