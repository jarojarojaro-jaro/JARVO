"""Podgląd na żywo (hq/plugin/podglad_zywo.py, docs/HQ.md „Podgląd na żywo”): parser protokołu scrcpy-server 5.1
(wersja klienta = przypięcie w manifeście) i pamięć GOP na sztucznym strumieniu, nowy widz dostaje sesję,
konfigurację i klatkę kluczową jako pierwsze, widz w tyle czeka na klatkę kluczową, strumień gaśnie 10 s po
ostatnim widzu, WebSocket bez poświadczeń panelu = odmowa, telefon „w pracy” z plików PhoneUse .busy, klatki
Komputera i bezpieczne argumenty kroków (czytnik_omp).

Bez telefonu, adb i Hermesa: źródła to atrapy (async generatory), WebSocket przez TestClient Starlette, uwierzytelnienie
Hermesa z atrapą hermes_cli.web_server_chat. Próba na prawdziwym telefonie jest ręczna (notatki w opisie zmiany).
"""
from __future__ import annotations

import asyncio
import base64
import importlib.util
import json
import os
import shutil
import struct
import sys
import time
import types
from pathlib import Path

import atrapy
import pytest

from conftest import REPO

# Niedomknięte procesy zgłasza destruktor, czasem dopiero podczas kolejnego testu WebSocket.
pytestmark = pytest.mark.filterwarnings("error::pytest.PytestUnraisableExceptionWarning")


def zaladuj(nazwa: str, plik: str):
    spec = importlib.util.spec_from_file_location(nazwa, REPO / "hq" / "plugin" / plik)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


pz = zaladuj("jarvo_hq_podglad_zywo_test", "podglad_zywo.py")
czytnik_omp = zaladuj("jarvo_hq_czytnik_omp_test", "czytnik_omp.py")

SPS_PPS = b"\x00\x00\x00\x01\x67\x42\xc0\x1f\xaa" + b"\x00\x00\x00\x01\x68\xce\x3c\x80"
KLUCZOWA = b"\x00\x00\x00\x01\x65" + b"\x11" * 40
ZWYKLA = b"\x00\x00\x00\x01\x41" + b"\x22" * 12


def naglowek_urzadzenia(nazwa: str = "RMX3834") -> bytes:
    return b"\x00" + nazwa.encode().ljust(64, b"\0") + struct.pack(">I", 0x68323634)


def sesja(w: int, h: int) -> bytes:
    return struct.pack(">III", 0x80000000, w, h)


def pakiet(dane: bytes, *, konfig=False, klucz=False, pts=0) -> bytes:
    pierwsze = pz.FLAGA_KONFIG if konfig else (pts | (pz.FLAGA_KLUCZ if klucz else 0))
    return struct.pack(">QI", pierwsze, len(dane)) + dane


STRUMIEN = (naglowek_urzadzenia() + sesja(576, 1280) + pakiet(SPS_PPS, konfig=True)
            + pakiet(KLUCZOWA, klucz=True, pts=1000) + pakiet(ZWYKLA, pts=17666) + pakiet(ZWYKLA, pts=34333)
            + sesja(1280, 576) + pakiet(SPS_PPS, konfig=True) + pakiet(KLUCZOWA, klucz=True, pts=51000))


def rozbierz(ramka: bytes) -> tuple[int, float, int, bytes]:
    typ, czas, pts = struct.unpack(">Bdq", ramka[:17])
    return typ, czas, pts, ramka[17:]


# ---------------------------------------------------------------------------------------------- parser i GOP

def test_wersja_klienta_scrcpy_z_manifestu():
    """Serwer odrzuca klienta innej wersji („The server version … does not match the client”), więc stała podglądu
    idzie razem z przypięciem scrcpy-server w manifeście (natywne.lock.json z vendor/natywne.yaml)."""
    lock = json.loads((REPO / "vendor" / "natywne.lock.json").read_text(encoding="utf-8"))
    srv = lock["narzedzia"][pz.NARZEDZIE_SERWERA]
    assert srv["wersja"] == pz.SCRCPY_WERSJA
    for p in srv["pliki"].values():
        assert p["url"].endswith(f"/v{pz.SCRCPY_WERSJA}/scrcpy-server-v{pz.SCRCPY_WERSJA}"), p["url"]
        assert p["nazwa_pliku"] == pz.PLIK_SERWERA


@pytest.mark.parametrize("krok", [1, 7, 64, 4096])
def test_parser_scrcpy_51_dowolny_podzial(krok):
    p = pz.ParserScrcpy()
    zd = []
    for i in range(0, len(STRUMIEN), krok):
        zd += p.dodaj(STRUMIEN[i:i + krok])
    assert zd == [("urzadzenie", "RMX3834"), ("kodek", "h264"), ("sesja", 576, 1280),
                  ("pakiet", True, False, 0, SPS_PPS), ("pakiet", False, True, 1000, KLUCZOWA),
                  ("pakiet", False, False, 17666, ZWYKLA), ("pakiet", False, False, 34333, ZWYKLA),
                  ("sesja", 1280, 576), ("pakiet", True, False, 0, SPS_PPS), ("pakiet", False, True, 51000, KLUCZOWA)]
    assert not p.bufor


def test_parser_odmowa_telefonu_i_zly_pakiet():
    with pytest.raises(pz.BladProtokolu, match="wyłączył obraz"):
        pz.ParserScrcpy().dodaj(b"\x00" + b"x".ljust(64, b"\0") + b"\x00\x00\x00\x00")
    p = pz.ParserScrcpy(bajt_proby=False)
    p.dodaj(b"x".ljust(64, b"\0") + struct.pack(">I", 0x68323634))
    with pytest.raises(pz.BladProtokolu):
        p.dodaj(struct.pack(">QI", 5, pz.MAKS_PAKIET + 1))


def test_gop_od_ostatniej_kluczowej_i_limit():
    g = pz.Gop(maks=100)
    assert g.na_start() == []
    g.nowa_sesja("S1")
    g.dodaj(pz.DELTA, b"d0")                       # przed klatką kluczową: bez znaczenia dla nowego widza
    g.dodaj(pz.KONFIG, b"C")
    assert g.na_start() == ["S1", b"C"]
    g.dodaj(pz.KLUCZ, b"K1")
    g.dodaj(pz.DELTA, b"d1")
    assert g.na_start() == ["S1", b"C", b"K1", b"d1"]
    g.dodaj(pz.KLUCZ, b"K2")
    assert g.na_start() == ["S1", b"C", b"K2"]
    g.dodaj(pz.DELTA, b"x" * 200)                  # ponad limit: czekamy na następną kluczową
    assert g.na_start() == ["S1", b"C"]
    g.dodaj(pz.DELTA, b"d3")
    assert g.na_start() == ["S1", b"C"]
    g.nowa_sesja("S2")                             # obrót: nowa sesja kasuje starą konfigurację
    assert g.na_start() == ["S2"]


# ---------------------------------------------------------------------------------------------- telefon przez adb

ATRAPA_ADB_SCRCPY = r'''
import json, os, re, shutil, subprocess, sys, time
args = sys.argv[1:]
with open(os.environ["ATRAPA_LOG"], "a", encoding="utf-8") as f:
    f.write(json.dumps(args) + "\n")
args = args[2:] if args[:1] == ["-s"] else args


def na_telefonie(tekst):                            # /data/local/tmp telefonu = katalog testu
    return tekst.replace("/data/local/tmp", os.environ["ATRAPA_TMP"])


if args[:2] == ["forward", "tcp:0"]:
    print(os.environ["ATRAPA_PORT"])
elif args[:1] == ["push"]:
    shutil.copyfile(args[1], na_telefonie(args[2]))
elif args[:1] == ["shell"] and "app_process" in args[1]:
    plik, rozmiar = re.search(r'stat -c %s (\S+) 2>/dev/null\)" = "(\d+)"', args[1]).groups()
    plik = na_telefonie(plik)
    if not (os.path.isfile(plik) and os.path.getsize(plik) == int(rozmiar)):
        print(os.environ["ATRAPA_BRAK"], flush=True)
        time.sleep(0.3)                             # jak adb: najpierw wyjście, potem koniec połączenia
        sys.exit(0)
    open(os.environ["ATRAPA_WSTAL"], "w").close()   # serwer wstał: gniazdo testu wysyła strumień
    time.sleep(30)
elif args[:1] == ["shell"]:
    sys.exit(subprocess.run(["sh", "-c", na_telefonie(args[1])]).returncode)
'''


@pytest.mark.skipif(os.name == "nt" or shutil.which("sh") is None, reason="polecenia powłoki telefonu w sh (POSIX)")
def test_scrcpy_po_wgraniu_nowej_wersji_usuwa_starsze_pliki_serwera(tmp_path, monkeypatch):
    """Telefon bez pliku serwera tej wersji: push, po nim z /data/local/tmp znikają starsze jarvo-scrcpy-server-*.jar
    (tylko ten wzór nazwy, cudze pliki zostają), potem serwer wstaje i płynie obraz. Atrapa adb: katalog testu
    zamiast /data/local/tmp telefonu, polecenia powłoki telefonu w sh."""
    telefon = tmp_path / "telefon"
    telefon.mkdir()
    zostaja = ["apps.txt", "jarvo-scrcpy-server-5.0.1.jar.bak", "scrcpy-server.jar"]
    for nazwa in zostaja + ["jarvo-scrcpy-server-5.0.1.jar", "jarvo-scrcpy-server-4.0.jar"]:
        (telefon / nazwa).write_bytes(b"stary")
    serwer = tmp_path / pz.PLIK_SERWERA
    serwer.write_bytes(b"jar" * 1000)
    wstal, log = tmp_path / "wstal", tmp_path / "adb.log"
    adb = atrapy.program(tmp_path / "pt", "adb", ATRAPA_ADB_SCRCPY)
    for k, v in {"ATRAPA_LOG": log, "ATRAPA_TMP": telefon, "ATRAPA_WSTAL": wstal,
                 "ATRAPA_BRAK": pz.BRAK_SERWERA}.items():
        monkeypatch.setenv(k, str(v))

    async def proba() -> list:
        async def polaczenie(czytnik, pisarz):     # jak adb forward: bez serwera na telefonie połączenie od razu pada
            if wstal.exists():
                pisarz.write(STRUMIEN)
                await pisarz.drain()
                await czytnik.read()
            pisarz.close()

        gniazdo = await asyncio.start_server(polaczenie, "127.0.0.1", 0)
        monkeypatch.setenv("ATRAPA_PORT", str(gniazdo.sockets[0].getsockname()[1]))
        zdarzenia = []
        zrodlo = pz.zrodlo_scrcpy(str(adb), "100.70.0.2:5555", serwer)
        try:
            async for ev in zrodlo:
                zdarzenia.append(ev[:3])
                if ev[0] == "pakiet":
                    break
        finally:
            await zrodlo.aclose()
            gniazdo.close()
        return zdarzenia

    assert asyncio.run(asyncio.wait_for(proba(), 20)) == [("stan", "laczy", ""), ("sesja", 576, 1280),
                                                          ("pakiet", True, False)]
    wywolania = [json.loads(x)[2:] for x in log.read_text(encoding="utf-8").splitlines()]
    assert [w[0] if w[0] != "shell" else "start" if "app_process" in w[1] else "sprzatanie" for w in wywolania] == \
        ["forward", "start", "push", "sprzatanie", "start", "forward"]
    nowy = telefon / pz.NA_TELEFONIE.rsplit("/", 1)[1]
    assert sorted(p.name for p in telefon.iterdir()) == sorted(zostaja + [nowy.name])
    assert nowy.read_bytes() == serwer.read_bytes()


# ---------------------------------------------------------------------------------------------- strumień i widzowie

async def _zbierz(widz: pz.Widz, ile: int) -> list:
    return [await asyncio.wait_for(widz.wez(), 2) for _ in range(ile)]


def zrodlo_atrapa(zdarzenia: list, czekaj: asyncio.Event | None = None, licznik: dict | None = None):
    async def gen():
        if licznik is not None:
            licznik["starty"] = licznik.get("starty", 0) + 1
        try:
            for ev in zdarzenia:
                if ev == "czekaj":
                    await czekaj.wait()
                    continue
                yield ev
            await asyncio.Event().wait()
        finally:
            if licznik is not None:
                licznik["stopy"] = licznik.get("stopy", 0) + 1
    return gen


def zdarzenia_telefonu() -> list:
    return [e for e in pz.ParserScrcpy().dodaj(STRUMIEN[:-len(pakiet(KLUCZOWA)) - len(pakiet(SPS_PPS)) - 12])
            if e[0] in ("sesja", "pakiet")]


def test_nowy_widz_najpierw_sesja_konfiguracja_i_klatka_kluczowa():
    async def proba():
        dalej = asyncio.Event()
        ev = zdarzenia_telefonu()                     # sesja, konfig, kluczowa, 2 zwykłe
        s = pz.Strumien("second", zrodlo_atrapa(ev[:3] + ["czekaj"] + ev[3:], czekaj=dalej), wygaszenie=60)
        a = pz.Widz()
        s.dolacz(a)
        wa = await _zbierz(a, 5)                       # stan, sesja, konfig, kluczowa, stan „dziala”
        assert json.loads(wa[0])["stan"] == "laczy"
        assert json.loads(wa[1]) == {"typ": "sesja", "u": "second", "w": 576, "h": 1280, "kodek": "h264"}
        assert [rozbierz(x)[0] for x in wa[2:4]] == [pz.KONFIG, pz.KLUCZ]
        assert rozbierz(wa[2])[3] == SPS_PPS and rozbierz(wa[3])[2:] == (1000, KLUCZOWA)
        assert abs(rozbierz(wa[3])[1] - time.time() * 1000) < 5000      # czas odbioru na serwerze w ms
        dalej.set()
        await asyncio.sleep(0)
        # drugi widz w środku GOP: stan, sesja, konfiguracja, kluczowa i zwykłe od niej, a potem dalej na żywo
        b = pz.Widz()
        s.dolacz(b)
        wb = await _zbierz(b, 4)
        assert json.loads(wb[0])["stan"] == "dziala"
        assert json.loads(wb[1])["w"] == 576
        assert [rozbierz(x)[0] for x in wb[2:]] == [pz.KONFIG, pz.KLUCZ]
        s.odlacz(a)
        s.odlacz(b)
        s.zatrzymaj()
    asyncio.run(proba())


def test_widz_w_tyle_czeka_na_klatke_kluczowa_z_konfiguracja():
    w = pz.Widz(maks=100)
    w.wideo(pz.KLUCZ, b"K" * 60, b"C")
    w.wideo(pz.DELTA, b"d" * 60, b"C")                 # ponad limit: zaległości precz, czekamy na kluczową
    assert w.czeka_na_klucz and w.kolejka.empty() and w.bajty == 0
    w.wideo(pz.DELTA, b"d", b"C")
    assert w.kolejka.empty()
    w.wideo(pz.KLUCZ, b"K2", b"C")
    assert [w.kolejka.get_nowait() for _ in range(2)] == [b"C", b"K2"] and not w.czeka_na_klucz


def test_strumien_gasnie_10_s_po_ostatnim_widzu(monkeypatch):
    assert pz.WYGASZENIE == 10.0

    async def proba():
        licznik: dict = {}
        petla = asyncio.get_running_loop()
        opoznienia = []
        prawdziwe = petla.call_later

        def call_later(d, f, *a):
            opoznienia.append(d)
            return prawdziwe(0.5 if d == pz.WYGASZENIE else d, f, *a)   # zapas na zajętą maszynę testów (-n 4)
        monkeypatch.setattr(petla, "call_later", call_later)
        s = pz.Strumien("first", zrodlo_atrapa(zdarzenia_telefonu(), licznik=licznik))
        a = pz.Widz()
        s.dolacz(a)
        await asyncio.sleep(0.01)
        assert licznik == {"starty": 1} and s.dziala
        s.odlacz(a)
        assert [d for d in opoznienia if d >= 1] == [pz.WYGASZENIE]     # krótsze to asyncio.sleep testu
        s.dolacz(a)                                    # wrócił przed czasem: ten sam strumień, bez nowego startu
        await asyncio.sleep(0.1)
        assert s.dziala and licznik == {"starty": 1}
        b = pz.Widz()
        s.dolacz(b)
        s.odlacz(a)
        await asyncio.sleep(0.1)
        assert s.dziala                                # ktoś jeszcze patrzy
        s.odlacz(b)
        await asyncio.sleep(0.02)
        assert s.dziala                                # przed upływem wygaszenia dalej leci
        await asyncio.sleep(0.6)
        assert not s.dziala and licznik == {"starty": 1, "stopy": 1}
        assert s.gop.na_start() == []
    asyncio.run(proba())


def test_blad_zrodla_stan_dla_widzow_i_ponowienie(monkeypatch):
    async def proba():
        monkeypatch.setattr(pz.asyncio, "sleep", _szybki_sen)
        proby = {"n": 0}

        async def gen():
            proby["n"] += 1
            if proby["n"] == 1:
                raise pz.BladZrodla("adb: device offline")
            yield ("stan", "laczy", "")
            await asyncio.Event().wait()
        s = pz.Strumien("third", gen, wygaszenie=60)
        a = pz.Widz()
        s.dolacz(a)
        stany = [json.loads(x)["stan"] for x in await _zbierz(a, 3)]
        assert stany == ["laczy", "poza_siecia", "laczy"] and proby["n"] == 2
        s.odlacz(a)
        s.zatrzymaj()
    asyncio.run(proba())


_prawdziwy_sen = asyncio.sleep


async def _szybki_sen(t, *a):
    await _prawdziwy_sen(min(t, 0.001), *a)


def test_klatki_komputera_long_poll():
    pytanie = []
    odp = iter([{"ok": True, "klatka": {"nr": 3, "dane": base64.b64encode(b"\xff\xd8jpeg").decode(), "szer_css": 1280,
                                        "wys_css": 800, "tytul": "Strona", "url": "https://x.pl/"}},
                {"ok": True, "klatka": {"nr": 3, "bez_zmian": True}},
                {"ok": True, "klatka": {"nr": 4, "dane": base64.b64encode(b"\xff\xd8drugi").decode()}},
                {"ok": False, "blad": "przeglądarka Jarva właśnie startuje"}])

    def zapytaj(p):
        pytanie.append(dict(p))
        return next(odp)

    async def proba():
        out = []
        with pytest.raises(pz.BladZrodla, match="startuje"):
            async for ev in pz.zrodlo_komputera(zapytaj):
                out.append(ev)
        return out
    out = asyncio.run(proba())
    assert out[0] == ("stan", "laczy", "")
    assert out[1] == ("jpeg", b"\xff\xd8jpeg", {"nr": 3, "w_css": 1280, "h_css": 800, "tytul": "Strona", "url": "https://x.pl/",
                                               "przejete": False})
    assert out[2][1] == b"\xff\xd8drugi"
    assert [p["po"] for p in pytanie] == [None, 3, 3, 4] and all(p["polecenie"] == "klatka" and p["czekaj"] > 0 for p in pytanie)
    assert all(p["klatki"] == pz.KLATKI_KOMPUTERA for p in pytanie)     # limit klatek liczy sterownik Komputera


def _pomocnik(kod: str):
    """Proces pomocnika jak pulpit i zrzuty telefonu: ramki >IHH (rozmiar, szerokość, wysokość) i JPEG."""
    return pz._proces(sys.executable, "-c", kod, env=dict(os.environ))


def test_zamkniecie_podgladu_odbiera_proces_i_obie_rury(tmp_path, monkeypatch):
    (tmp_path / "body.py").write_text(BODY_ATRAPA)
    monkeypatch.setenv("ATRAPA_DOBRYCH", "100")
    t = pz.Telefony(tools=tmp_path, python=sys.executable, dom=str(tmp_path), stan_phoneuse=tmp_path)
    procesy = []
    start = pz._proces

    async def zapamietaj(*args, **kwargs):
        p = await start(*args, **kwargs)
        procesy.append(p)
        return p

    monkeypatch.setattr(pz, "_proces", zapamietaj)

    async def proba():
        zrodlo = pz.zrodlo_zrzutow_telefonu(t, "first", co_ile=0.1)
        assert (await anext(zrodlo))[0] == "stan"
        assert (await anext(zrodlo))[0] == "jpeg"
        proc, _, czytnik = procesy[0]
        await zrodlo.aclose()
        assert proc.returncode is not None and czytnik.done()
        assert proc.stdout.at_eof() and proc.stderr.at_eof()

    asyncio.run(proba())


def test_klatki_procesu_pomocnika_i_koniec_slowami():
    ramki = "import struct, sys\n" + "".join(
        f"sys.stdout.buffer.write(struct.pack('>IHH', 4, 1920, 1080) + b'jpg{i}')\n" for i in range(2))

    async def proba(kod_wyjscia: int):
        proc, ogon, czytnik = await _pomocnik(ramki + f"sys.stderr.write('nie ma dostępu do ekranu :0\\n'); sys.exit({kod_wyjscia})")
        out = []
        with pytest.raises((pz.Niedostepny, pz.BladZrodla)) as e:
            async for ev in pz._klatki_procesu(proc, pz._NAGLOWEK_ZRZUTU, lambda p: {"w_css": p[1], "h_css": p[2]},
                                               ogon, czytnik, (3, 4)):
                out.append(ev)
        return out, e.value
    out, blad = asyncio.run(proba(4))
    assert out == [("jpeg", b"jpg0", {"nr": 1, "w_css": 1920, "h_css": 1080}),
                   ("jpeg", b"jpg1", {"nr": 2, "w_css": 1920, "h_css": 1080})]
    assert type(blad) is pz.Niedostepny and "nie ma dostępu do ekranu" in str(blad)      # stała przyczyna: bez ponowień
    assert type(asyncio.run(proba(1))[1]) is pz.BladZrodla                             # inny koniec: ponowienie


def test_pulpit_z_otoczenia_zamek_i_srodowisko_bez_sekretow(tmp_path, monkeypatch):
    monkeypatch.setattr(pz.sys, "platform", "darwin")
    assert pz.Pulpit.z_otoczenia({"DISPLAY": ":0"}, tmp_path) is None              # macOS: pulpitu X11 nie ma
    monkeypatch.setattr(pz.sys, "platform", "linux")
    assert pz.Pulpit.z_otoczenia({"DISPLAY": ":0", "JARVO_PULPIT_PYTHON": str(tmp_path / "brak")}, tmp_path) is None
    xa = tmp_path / ".Xauthority"
    xa.write_text("x")
    p = pz.Pulpit.z_otoczenia({"DISPLAY": ":5", "JARVO_PULPIT_PYTHON": sys.executable, "HOME": str(tmp_path)}, tmp_path)
    assert (p.ekran, p.python, p.xauthority) == (":5", sys.executable, str(xa))
    monkeypatch.setenv("OPENROUTER_API_KEY", "sk-tajne")
    env = p.env()
    assert env["DISPLAY"] == ":5" and env["XAUTHORITY"] == str(xa) and "OPENROUTER_API_KEY" not in env
    assert p.zajety() is None                                                       # nikt nie zajął pulpitu
    (tmp_path / "stan" / "pulpit").mkdir(parents=True)
    teraz = time.time()
    (tmp_path / "stan" / "pulpit" / "zamek.json").write_text(json.dumps({"klucz": "1:s", "kto": "jarvo (zadanie t_1)",
                                                                       "czas": teraz - 3}))
    assert p.zajety(teraz) == "jarvo (zadanie t_1)" and p.zajety(teraz + 60) is None


@pytest.mark.linux_only
def test_podglad_pokazuje_dluga_akcje_ale_nie_zepsuta_rezerwacje(tmp_path):
    plik = tmp_path / "zamek.json"
    p = pz.Pulpit(python=sys.executable, ekran=":5", xauthority=None, zamek=plik, biblioteki=tmp_path)
    stan = {"klucz": f"{os.getpid()}:s", "kto": "Studio", "czas": 100, "trwa": 440, "do": 440}
    plik.write_text(json.dumps(stan), encoding="utf-8")
    assert p.zajety(400) == "Studio" and p.zajety(441) is None
    for pola in ({"trwa": float("inf")}, {"trwa": 10**400}, {"do": float("nan")}, {"klucz": ["s"]}):
        plik.write_text(json.dumps({**stan, **pola}), encoding="utf-8")
        assert p.zajety(110) is None


@pytest.mark.skipif(not (sys.platform.startswith("linux") and os.path.exists("/tmp/.X11-unix/X0")
                         and os.path.exists(os.path.expanduser("~/.Xauthority"))), reason="potrzebny pulpit X11 :0")
def test_pulpit_na_zywo_zrzut_ekranu_x11():
    """Prawdziwy ekran :0 (gdy jest): pierwsza klatka to JPEG całego ekranu z jego rozmiarem."""
    p = pz.Pulpit.z_otoczenia({"DISPLAY": ":0", "HOME": os.path.expanduser("~")}, None)

    async def proba():
        zr = pz.zrodlo_pulpitu(p, klatki=2, maks=640)
        try:
            assert await zr.__anext__() == ("stan", "laczy", "")
            return await asyncio.wait_for(zr.__anext__(), 20)
        except pz.Niedostepny as e:
            pytest.skip(f"pulpit niedostępny: {e}")
        finally:
            await zr.aclose()
    ev = asyncio.run(proba())
    assert ev[0] == "jpeg" and ev[1][:2] == b"\xff\xd8" and ev[2]["w_css"] >= 640 and ev[2]["h_css"] > 0


BODY_ATRAPA = '''
import base64, json, os
class Phone:
    kind, adb_serial = os.environ.get("ATRAPA_RODZAJ", "ios"), None
    n = 0
    @classmethod
    def load(cls, name):
        return cls()
    def send(self, path, timeout=None):
        Phone.n += 1
        if Phone.n > int(os.environ.get("ATRAPA_DOBRYCH", "99")):
            raise OSError("telefon poza siecią")
        obraz = b"\\xff\\xd8" + (b"A" if Phone.n < 3 else b"B")          # dwa razy ten sam, potem inny
        return 200, json.dumps({"jpeg_b64": base64.b64encode(obraz).decode(), "src_w": 1080, "src_h": 2400}).encode()
    def drop(self):
        pass
'''


def test_zrzuty_telefonu_bez_h264_tylko_zmiany_i_koniec_po_bledach(tmp_path, monkeypatch):
    (tmp_path / "body.py").write_text(BODY_ATRAPA)
    t = pz.Telefony(tools=tmp_path, python=sys.executable, dom=str(tmp_path), stan_phoneuse=tmp_path)
    monkeypatch.setenv("ATRAPA_DOBRYCH", "4")

    async def proba():
        out = []
        with pytest.raises(pz.BladZrodla, match="poza siecią"):
            async for ev in pz.zrodlo_zrzutow_telefonu(t, "first", co_ile=0.01):
                out.append(ev)
        return out
    out = asyncio.run(proba())
    assert out[0] == ("stan", "laczy", "")
    assert [(e[1], e[2]) for e in out[1:]] == [(b"\xff\xd8A", {"nr": 1, "w_css": 1080, "h_css": 2400}),
                                               (b"\xff\xd8B", {"nr": 2, "w_css": 1080, "h_css": 2400})]


def test_iphone_w_podgladzie_zrzutami(tmp_path, monkeypatch):
    """Telefon bez obrazu H.264 (tu iPhone z atrapy PhoneUse): strumień bierze zrzuty, nie scrcpy."""
    (tmp_path / "body.py").write_text(BODY_ATRAPA)
    monkeypatch.setenv("ATRAPA_RODZAJ", "ios")
    t = pz.Telefony(tools=tmp_path, python=sys.executable, dom=str(tmp_path), stan_phoneuse=tmp_path)
    procesy = []
    start = asyncio.create_subprocess_exec

    async def zapamietaj(*args, **kwargs):
        proc = await start(*args, **kwargs)
        procesy.append(proc)
        return proc

    monkeypatch.setattr(asyncio, "create_subprocess_exec", zapamietaj)
    p = pz.Podglad(telefony=t, narzedzia=lambda: (_ for _ in ()).throw(AssertionError("scrcpy dla iPhone")),
                   czujnik_ekranu=False, wygaszenie=60)

    async def proba():
        s = p.strumien("first")
        a = pz.Widz()
        s.dolacz(a)
        wiad = await _zbierz(a, 3)                     # stan, opis klatki, JPEG
        zadanie = s._zadanie
        s.odlacz(a)
        s.zatrzymaj()
        # asyncio.run anuluje wszystkie niedokończone zadania. Nie przerywaj drugi raz sprzątania rur.
        with pytest.raises(asyncio.CancelledError):
            await zadanie
        assert procesy and all(proc.returncode is not None and proc.stdout.at_eof() and proc.stderr.at_eof()
                               for proc in procesy)
        return wiad
    wiad = asyncio.run(proba())
    assert json.loads(wiad[0])["typ"] == "stan" and json.loads(wiad[1])["typ"] == "klatka"
    assert rozbierz(wiad[2])[0] == pz.JPEG and rozbierz(wiad[2])[3] == b"\xff\xd8A"


def test_websocket_pulpit_stop_i_przejmij_komputera():
    from fastapi.testclient import TestClient
    polecenia, licznik = [], {}

    def komputer(p):
        polecenia.append(p)
        if p["polecenie"] == "przejmij":
            return {"ok": True, "wstrzymane": True, "przejete": True}
        if p["polecenie"] == "wznow":
            return {"ok": True, "wstrzymane": False}
        return {"ok": False, "blad": "najpierw przejmij ekran"} if len(polecenia) == 1 else {"ok": True}

    jpeg = ("jpeg", b"\xff\xd8pulpit", {"nr": 1, "w_css": 1920, "h_css": 1080, "tytul": "jarvo (zadanie t_1)"})
    p = pz.Podglad(komputer=komputer, zrodlo_pulp=zrodlo_atrapa([("stan", "laczy", ""), jpeg], licznik=licznik),
                   wygaszenie=0.05)
    with TestClient(aplikacja(p, autoryzuj=lambda ws: True)).websocket_connect("/api/plugins/jarvo-hq/podglad/ws") as ws:
        witaj = json.loads(ws.receive_text())
        assert witaj["pulpit"] is True and witaj["komputer"] is True
        ws.send_text(json.dumps({"typ": "patrz", "u": "pulpit"}))
        wiad = [ws.receive() for _ in range(4)]
        klatka = next(json.loads(m["text"]) for m in wiad if m.get("text") and '"klatka"' in m["text"])
        assert klatka["u"] == "pulpit" and klatka["tytul"] == "jarvo (zadanie t_1)" and klatka["w_css"] == 1920
        assert any(m.get("bytes") and rozbierz(m["bytes"])[3] == b"\xff\xd8pulpit" for m in wiad)
        ws.send_text(json.dumps({"typ": "stop"}))                   # karta schowana: nikt nie patrzy
        ws.send_text(json.dumps({"typ": "wejscie", "z": {"typ": "klik", "x": 0.5, "y": 0.5}}))
        assert json.loads(ws.receive_text()) == {"typ": "ster", "co": "wejscie", "ok": False,
                                                 "blad": "najpierw przejmij ekran"}
        ws.send_text(json.dumps({"typ": "przejmij"}))
        assert json.loads(ws.receive_text())["przejete"] is True
        ws.send_text(json.dumps({"typ": "wejscie", "z": {"typ": "plik", "pliki": ["../x"]}}))     # nie z podglądu
        assert json.loads(ws.receive_text())["blad"] == "nieznane działanie"
        ws.send_text(json.dumps({"typ": "wejscie", "z": {"typ": "tekst", "tekst": "abc"}}))
        assert json.loads(ws.receive_text())["ok"] is True
        ws.send_text(json.dumps({"typ": "oddaj"}))
        odp = json.loads(ws.receive_text())
        assert odp["co"] == "oddaj" and odp["ok"] is True and odp["przejete"] is False
    assert [x["polecenie"] for x in polecenia] == ["wejscie", "przejmij", "wejscie", "wznow"]
    assert polecenia[2]["zdarzenie"] == {"typ": "tekst", "tekst": "abc"}
    assert licznik == {"starty": 1, "stopy": 1}                     # po „stop” strumień pulpitu zgasł


# ---------------------------------------------------------------------------------------------- WebSocket

def aplikacja(podglad, autoryzuj=None):
    from fastapi import APIRouter, FastAPI
    app, r = FastAPI(), APIRouter()
    if autoryzuj is None:
        pz.dolacz(r, podglad=podglad)
    else:
        pz.dolacz(r, podglad=podglad, autoryzuj=autoryzuj)
    app.include_router(r, prefix="/api/plugins/jarvo-hq")
    return app


def test_websocket_bez_poswiadczen_odmowa(monkeypatch):
    from fastapi.testclient import TestClient
    from starlette.websockets import WebSocketDisconnect
    adres = "/api/plugins/jarvo-hq/podglad/ws"
    # bez Hermesa (moduł niedostępny) każda próba jest odmową, zanim cokolwiek ruszy
    monkeypatch.setitem(sys.modules, "hermes_cli.web_server_chat", None)
    with pytest.raises(WebSocketDisconnect) as e, TestClient(aplikacja(pz.Podglad())).websocket_connect(adres + "?token=x"):
        pass
    assert e.value.code == 4401
    # z Hermesem: te same zasady co WebSockety dashboardu (token sesji w ?token= i Host/Origin/klient)
    hermes = types.ModuleType("hermes_cli.web_server_chat")
    hermes._ws_auth_ok = lambda ws: ws.query_params.get("token") == "sesja-panelu"
    hermes._ws_request_is_allowed = lambda ws: ws.headers.get("origin", "http://127.0.0.1:9119") == "http://127.0.0.1:9119"
    monkeypatch.setitem(sys.modules, "hermes_cli.web_server_chat", hermes)
    klient = TestClient(aplikacja(pz.Podglad()))
    for zly in (adres, adres + "?token=zly"):
        with pytest.raises(WebSocketDisconnect) as e, klient.websocket_connect(zly):
            pass
        assert e.value.code == 4401
    with pytest.raises(WebSocketDisconnect), klient.websocket_connect(adres + "?token=sesja-panelu",
                                                                      headers={"origin": "http://zly.example"}):
        pass
    with klient.websocket_connect(adres + "?token=sesja-panelu") as ws:
        assert json.loads(ws.receive_text())["typ"] == "witaj"


def test_websocket_patrz_ping_i_obraz_telefonu():
    from fastapi.testclient import TestClient
    zrodla = []

    def zrodlo_telefonu(uid):
        zrodla.append(uid)
        return zrodlo_atrapa(zdarzenia_telefonu())()

    p = pz.Podglad(zrodlo_telefonu=zrodlo_telefonu, wygaszenie=60)
    with TestClient(aplikacja(p, autoryzuj=lambda ws: True)).websocket_connect("/api/plugins/jarvo-hq/podglad/ws") as ws:
        witaj = json.loads(ws.receive_text())
        assert witaj["typ"] == "witaj" and witaj["telefony"] == [] and "czas" in witaj
        ws.send_text(json.dumps({"typ": "ping", "t": 123}))
        pong = json.loads(ws.receive_text())
        assert pong["typ"] == "pong" and pong["t"] == 123 and pong["s"] > 0
        ws.send_text(json.dumps({"typ": "patrz", "u": "second"}))
        tekstowe, binarne = [], []
        while len(binarne) < 4:
            m = ws.receive()
            if m.get("text") is not None:
                tekstowe.append(json.loads(m["text"]))
            else:
                binarne.append(rozbierz(m["bytes"]))
        assert [t["typ"] for t in tekstowe[:2]] == ["stan", "sesja"]
        assert [b[0] for b in binarne] == [pz.KONFIG, pz.KLUCZ, pz.DELTA, pz.DELTA]
        ws.send_text(json.dumps({"typ": "patrz", "u": "../zle"}))     # zła nazwa: bez zmian
        ws.send_text(json.dumps({"typ": "ping", "t": 1}))
        assert json.loads(ws.receive_text())["typ"] == "pong"
    assert zrodla == ["second"] and set(p.strumienie) == {"second"}


# ---------------------------------------------------------------------------------------------- PhoneUse i kroki

def test_telefon_w_pracy_z_plikow_busy(tmp_path):
    t = pz.Telefony(tools=tmp_path, python=sys.executable, dom=None, stan_phoneuse=tmp_path)
    assert t.zajety() is None
    teraz = time.time()
    for nazwa, wiek in (("first", 5), ("second", 1), ("third", 300)):
        f = tmp_path / f"{nazwa}.busy"
        f.touch()
        os.utime(f, (teraz - wiek, teraz - wiek))
    (tmp_path / "first.heal").touch()
    assert t.zajety(teraz) == "second"
    assert t.zajety(teraz + 3) == "second"
    assert t.zajety(teraz + 60) is None                # nikt nie działał od OKNO_AGENTA s


def test_telefony_z_konfiguracji_jarva(tmp_path):
    assert pz.Telefony.z_konfiguracji(tmp_path, {}) is None
    (tmp_path / "telefon.json").write_text(json.dumps({"wlaczony": True, "serwer": "/x/PHONEUSE/tools/phone_mcp.py",
                                                       "python": "/x/py", "dom": "/home/w",
                                                       "profile": {"jarvo-translator": "second", "zly": "../x"}}))
    t = pz.Telefony.z_konfiguracji(tmp_path, {})
    assert (t.tools, t.python, t.dom) == (Path("/x/PHONEUSE/tools"), "/x/py", "/home/w")
    assert t.stan_phoneuse == Path("/home/w/.phoneuse/state") and t.przydzialy == {"jarvo-translator": "second"}


def test_podglad_bez_instalacji_natywnej_mowi_niedostepny(monkeypatch):
    monkeypatch.setattr(pz.asyncio, "sleep", _szybki_sen)
    p = pz.Podglad.z_otoczenia({})

    async def proba():
        s = p.strumien("first")
        a = pz.Widz()
        s.dolacz(a)
        wiad = [json.loads(x) for x in await _zbierz(a, 2)]
        s.odlacz(a)
        s.zatrzymaj()
        return wiad
    assert [w["stan"] for w in asyncio.run(proba())] == ["laczy", "niedostepny"]


def test_argumenty_urzadzenia_tylko_bezpieczne_pola():
    a = czytnik_omp.argumenty_urzadzenia
    assert a("mcp__phone__act", {"phone": "second", "cmd": "tap", "args": {"x": 540, "y": 1200, "text": "hasło"}}) == \
        {"phone": "second", "cmd": "tap", "x": 540, "y": 1200}
    assert a("mcp__phone_act", json.dumps({"phone": "third", "cmd": "type", "args": {"text": "kod 1234", "index": 7}})) == \
        {"phone": "third", "cmd": "type", "index": 7}
    assert a("mcp__phone__batch", {"phone": "first", "steps": [{"cmd": "type", "text": "x"}, {"cmd": "tap", "x": 1, "y": 2}]}) == \
        {"cmd": "batch", "phone": "first", "x": 1, "y": 2}
    assert a("mcp__phone__screen", {}) == {"cmd": "screen"}
    assert a("mcp__phone__act", {"phone": "../x", "cmd": "Tap; rm"}) == {}
    assert a("computer_use", {"action": "click", "coordinate": [100, 200], "text": "sekret"}) == {"cmd": "click", "x": 100, "y": 200}
    assert a("komputer", {"action": "type", "text": "hasło"}) == {"cmd": "type"}
    assert a("terminal", {"command": "ls"}) is None
    assert a("mcp__phone__list_phones", {}) is None
    assert a("pulpit", {"akcja": "klik", "xy": [640, 360], "tekst": "hasło"}) == {"cmd": "klik", "x": 640, "y": 360}
    assert a("pulpit", {"akcja": "pisz", "numer": 4, "tekst": "sekret"}) == {"cmd": "pisz", "index": 4}
